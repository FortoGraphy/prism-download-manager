//! What comes along with a video or a song: its cover and its subtitles. They come from the site
//! as they are (a page that says "not found" under a picture's name, half a file, nothing), and
//! must never be the reason why the video or the song isn't saved.
//!
//! * What can't be a picture or subtitles is seen in the first bytes, before any tool runs.
//! * ffmpeg refuses the rest before it makes anything: [`leave_out`] says what to go on without.
//! * yt-dlp says which step failed: [`Extra::of_step`], [`leave_out_of_job`].

use std::fs::File;
use std::io::{BufReader, ErrorKind, Read, Seek, SeekFrom};
use std::path::Path;
use std::time::{Duration, SystemTime};

use crate::error::VideoError;
use crate::ffmpeg::FfmpegInputs;
use crate::media::MediaProblem;
use crate::tools::Tool;

// ---------------------------------------------------------------------------
// The first look
// ---------------------------------------------------------------------------

/// What a picture is, by its contents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Picture {
    Jpeg,
    Png,
    /// Another format that ffmpeg may read (WebP, AVIF, GIF …).
    Other,
}

impl Picture {
    /// The picture in this file. `None`: there is none that could be shown.
    pub fn of(path: &Path) -> Option<Picture> {
        let mut f = BufReader::new(File::open(path).ok()?);
        let mut head = Vec::new();
        f.by_ref().take(16).read_to_end(&mut head).ok()?;
        let at = |i: usize, what: &[u8]| head.get(i..).is_some_and(|h| h.starts_with(what));
        if at(0, b"\xff\xd8\xff") {
            f.seek(SeekFrom::Start(2)).ok()?;
            return jpeg_is_there(&mut f).unwrap_or(false).then_some(Self::Jpeg);
        }
        if at(0, b"\x89PNG\r\n\x1a\n") {
            f.seek(SeekFrom::Start(8)).ok()?;
            return png_is_there(&mut f).unwrap_or(false).then_some(Self::Png);
        }
        let other = at(0, b"RIFF") && at(8, b"WEBP")
            || at(0, b"GIF8")
            // AVIF and HEIC.
            || at(4, b"ftyp")
            || at(0, b"BM") && at(6, &[0; 4])
            || at(0, b"II*\0")
            || at(0, b"MM\0*")
            // JPEG XL and JPEG 2000.
            || at(0, b"\xff\x0a")
            || at(0, b"\0\0\0\x0cJXL ")
            || at(0, b"\0\0\0\x0cjP  ");
        other.then_some(Self::Other)
    }

    /// Whether this ending is the picture's own.
    pub fn is_named(self, ext: &str) -> bool {
        match self {
            Picture::Jpeg => ext.eq_ignore_ascii_case("jpg") || ext.eq_ignore_ascii_case("jpeg"),
            Picture::Png => ext.eq_ignore_ascii_case("png"),
            Picture::Other => false,
        }
    }
}

fn bytes<const N: usize>(f: &mut impl Read) -> std::io::Result<[u8; N]> {
    let mut b = [0; N];
    f.read_exact(&mut b)?;
    Ok(b)
}

/// Whether a JPEG has a size and a picture after it. Goes from mark to mark, so only a few bytes
/// are read however big the file is.
fn jpeg_is_there(f: &mut (impl Read + Seek)) -> std::io::Result<bool> {
    let mut sized = false;
    loop {
        // There may be anything between two parts.
        while bytes::<1>(f)? != [0xff] {}
        let mut mark = 0xff;
        while mark == 0xff {
            [mark] = bytes(f)?;
        }
        match mark {
            // Marks without contents.
            0x00 | 0x01 | 0xd0..=0xd8 => continue,
            0xd9 => return Ok(false),
            _ => {}
        }
        let len = u16::from_be_bytes(bytes(f)?);
        let Some(mut rest) = len.checked_sub(2) else {
            return Ok(false);
        };
        if matches!(mark, 0xc0..=0xcf) && !matches!(mark, 0xc4 | 0xc8 | 0xcc) && rest >= 5 {
            let [_, h1, h2, w1, w2] = bytes(f)?;
            sized = [h1, h2] != [0, 0] && [w1, w2] != [0, 0];
            rest -= 5;
        }
        f.seek(SeekFrom::Current(rest.into()))?;
        if mark == 0xda {
            // The picture itself.
            bytes::<1>(f)?;
            return Ok(sized);
        }
    }
}

/// Whether a PNG has a size and a picture, and no part of it is cut off.
fn png_is_there(f: &mut (impl Read + Seek)) -> std::io::Result<bool> {
    let start = f.stream_position()?;
    let end = f.seek(SeekFrom::End(0))?;
    f.seek(SeekFrom::Start(start))?;
    let (mut at, mut sized, mut picture) = (start, false, false);
    // Only the end mark is missing: the picture can still be shown.
    while at < end {
        let [l1, l2, l3, l4, name @ ..] = bytes::<8>(f)?;
        let len = u32::from_be_bytes([l1, l2, l3, l4]);
        // Its contents and a checksum.
        at += 8 + u64::from(len) + 4;
        if at > end {
            return Ok(false);
        }
        match &name {
            b"IHDR" => {
                let size: [u8; 8] = bytes(f)?;
                sized = size[..4] != [0; 4] && size[4..] != [0; 4];
            }
            b"IDAT" => picture = true,
            b"IEND" => break,
            _ => {}
        }
        f.seek(SeekFrom::Start(at))?;
    }
    Ok(sized && picture)
}

/// Whether there can be subtitles in this file (WebVTT, SubRip or ASS).
pub(crate) fn has_subtitles(path: &Path) -> bool {
    let mut head = Vec::new();
    let read = File::open(path).and_then(|f| f.take(4096).read_to_end(&mut head));
    if read.is_err() {
        return false;
    }
    // UTF-16, which ffmpeg reads too.
    if head.starts_with(b"\xff\xfe") || head.starts_with(b"\xfe\xff") {
        return true;
    }
    let text = String::from_utf8_lossy(&head);
    let text = text.trim_start_matches('\u{feff}').trim_start();
    text.starts_with("WEBVTT")
        || text.starts_with("[Script Info]")
        // A page's comments end with the same arrow.
        || (text.contains("-->") && !text.starts_with('<'))
}

// ---------------------------------------------------------------------------
// ffmpeg
// ---------------------------------------------------------------------------

/// Whether ffmpeg stopped before it made anything of `out`, and not because of an encoder, the
/// disk or one of the `media` files. Something else that went in, or would go into the file, is
/// the reason then, and a run without it costs nothing that was done already.
pub(crate) fn stopped_at_start(e: &VideoError, media: &[&Path], out: &Path) -> bool {
    let VideoError::ToolFailed {
        tool: Tool::Ffmpeg,
        message,
        ..
    } = e
    else {
        return false;
    };
    let encoder = ["opening encoder", "open encoder"];
    matches!(
        MediaProblem::of(e, ""),
        MediaProblem::Failed | MediaProblem::Unreadable
    ) && !encoder.iter().any(|w| message.contains(w))
        && !media.iter().chain([&out]).any(|p| names(message, p))
        && !std::fs::metadata(out).is_ok_and(|m| m.len() > 0)
}

fn names(message: &str, path: &Path) -> bool {
    message.contains(&*path.to_string_lossy())
}

/// Takes what `e` came from out of `inputs`, when it is the cover or the subtitles: `true` says
/// that the run (with these `args`) is worth another try. `e` stays the answer otherwise.
pub(crate) fn leave_out(
    e: &VideoError,
    args: &[String],
    inputs: &mut FfmpegInputs,
    out: &Path,
) -> bool {
    let VideoError::ToolFailed {
        tool: Tool::Ffmpeg,
        code,
        message,
    } = e
    else {
        return false;
    };
    if MediaProblem::of(e, "") == MediaProblem::NoSpace {
        return false;
    }
    let used = |p: &Path| args.iter().any(|a| Path::new(a) == p);
    let cover = inputs.thumbnail.as_deref().filter(|t| used(t));
    let subtitles = inputs.subtitles.iter().any(|(p, ..)| used(p));

    // The usual case: it can't open the file, and says which one.
    if cover.is_some_and(|t| names(message, t)) {
        inputs.thumbnail = None;
        return true;
    }
    let named = |p: &Path| used(p) && names(message, p);
    if let Some(i) = inputs.subtitles.iter().position(|(p, ..)| named(p)) {
        inputs.subtitles.remove(i);
        return true;
    }
    // Most of the lines can't be read (written in a code page of their own). Nothing but the
    // subtitles is read that closely when a video is only put together.
    if subtitles && inputs.video_encoder.is_empty() && too_many_unreadable(*code, message) {
        let first = 1 + usize::from(inputs.audio.is_some());
        let blamed = |i: usize| {
            let (new, old) = (format!("[sist#{i}:"), format!("stream #{i}:"));
            message
                .lines()
                .any(|l| l.contains(&new) && l.contains("Decode error rate") || l.contains(&old))
        };
        let before = inputs.subtitles.len();
        let mut i = first;
        inputs.subtitles.retain(|_| {
            i += 1;
            !blamed(i - 1)
        });
        if inputs.subtitles.len() == before {
            inputs.subtitles.clear();
        }
        return true;
    }
    let mut media = vec![inputs.main.as_path()];
    media.extend(inputs.audio.as_deref());
    if !stopped_at_start(e, &media, out) {
        return false;
    }
    if cover.is_some() {
        inputs.thumbnail = None;
    } else if subtitles {
        inputs.subtitles.clear();
    } else {
        return false;
    }
    true
}

/// ffmpeg's own limit: more than two thirds of something couldn't be read.
fn too_many_unreadable(code: Option<i32>, message: &str) -> bool {
    code == Some(69) || message.contains("Decode error rate")
}

// ---------------------------------------------------------------------------
// yt-dlp
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Extra {
    Cover,
    Subtitles,
}

impl Extra {
    /// What a step of yt-dlp has to do with. `None`: with the video or the song itself.
    pub fn of_step(name: &str) -> Option<Extra> {
        match name.strip_prefix("FFmpeg").unwrap_or(name) {
            "EmbedThumbnail" | "ThumbnailsConvertor" => Some(Extra::Cover),
            "EmbedSubtitle" | "SubtitlesConvertor" => Some(Extra::Subtitles),
            _ => None,
        }
    }
}

/// Takes `name` and the `values` after it out of `args`.
pub(crate) fn remove(args: &mut Vec<String>, name: &str, values: usize) {
    if let Some(i) = args.iter().position(|a| a == name) {
        args.drain(i..=(i + values).min(args.len() - 1));
    }
}

fn asks(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name)
}

/// Takes the embedding of `extras` out of yt-dlp's `args`; `false` when it wasn't asked for.
/// Files that were wanted next to the video stay.
pub(crate) fn leave_out_of_job(args: &mut Vec<String>, extras: &[Extra]) -> bool {
    let before = args.len();
    for extra in extras {
        match extra {
            Extra::Cover => {
                remove(args, "--embed-thumbnail", 0);
                remove(args, "--convert-thumbnails", 1);
            }
            Extra::Subtitles => {
                remove(args, "--embed-subs", 0);
                if !asks(args, "--write-subs") {
                    remove(args, "--write-auto-subs", 0);
                    remove(args, "--sub-langs", 1);
                }
            }
        }
    }
    args.len() < before
}

/// Removes what a run of yt-dlp that failed at `extras` left next to the `video` that the next
/// one finished: it tidies up only when everything worked. `args` are the first run's, which
/// began at `since`; older files are somebody else's.
pub(crate) fn tidy_up(video: &Path, since: SystemTime, args: &[String], extras: &[Extra]) {
    const COVERS: [&str; 7] = ["jpg", "jpeg", "png", "webp", "gif", "avif", "image"];
    const SUBTITLES: [&str; 6] = ["vtt", "srt", "ass", "ssa", "ttml", "lrc"];
    let cover = extras.contains(&Extra::Cover) && !asks(args, "--write-thumbnail");
    let subtitles = extras.contains(&Extra::Subtitles) && !asks(args, "--write-subs");
    let (Some(stem), Some(ext), Some(folder)) = (
        video.file_stem().map(|s| s.to_string_lossy()),
        video.extension().map(|e| e.to_string_lossy()),
        video.parent(),
    ) else {
        return;
    };
    // Some file systems count in steps of two seconds.
    let since = since - Duration::from_secs(2);
    for file in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = file.file_name().to_string_lossy().into_owned();
        let rest = name.strip_prefix(&*stem).and_then(|r| r.strip_prefix('.'));
        let ours = match rest.map(|r| r.split('.').collect::<Vec<_>>()).as_deref() {
            Some(["temp", e]) => *e == ext,
            Some([e]) => cover && COVERS.contains(e),
            Some([_, e]) => subtitles && SUBTITLES.contains(e),
            _ => false,
        };
        let new = || {
            let changed = file.metadata().and_then(|m| m.modified());
            changed.is_ok_and(|t| t >= since)
        };
        if ours && new() {
            match std::fs::remove_file(file.path()) {
                Err(e) if e.kind() != ErrorKind::NotFound => {
                    tracing::debug!("{name} stays: {e}")
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn file(contents: &[u8]) -> tempfile::NamedTempFile {
        let f = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(f.path(), contents).unwrap();
        f
    }

    fn picture(contents: &[u8]) -> Option<Picture> {
        Picture::of(file(contents).path())
    }

    fn subtitles(contents: &[u8]) -> bool {
        has_subtitles(file(contents).path())
    }

    /// A PNG's part, with a checksum that nobody looks at.
    fn part(name: &[u8; 4], contents: &[u8]) -> Vec<u8> {
        let len = (contents.len() as u32).to_be_bytes();
        [&len[..], name, contents, b"crc!"].concat()
    }

    #[test]
    fn pictures_are_known_by_their_contents() {
        // A comment, the size, the picture.
        let comment = b"\xff\xfe\x00\x06four";
        let size = b"\xff\xc0\x00\x0b\x08\x00\x10\x00\x20\x01\x01\x11\x00";
        let scan = b"\xff\xda\x00\x08\x01\x01\x00\x00\x3f\x00";
        let jpeg = [&b"\xff\xd8"[..], comment, size, scan, b"pixels"].concat();
        assert_eq!(picture(&jpeg), Some(Picture::Jpeg));
        // With bytes that belong to nothing between its parts, as some cameras write it.
        let odd = [
            &b"\xff\xd8"[..],
            comment,
            b"\0\0",
            size,
            b"\xff\xff",
            scan,
            b"x",
        ]
        .concat();
        assert_eq!(picture(&odd), Some(Picture::Jpeg));
        // Cut off anywhere before the picture there is nothing to show.
        for len in 0..jpeg.len() - 6 {
            assert_eq!(picture(&jpeg[..len]), None, "{len}");
        }
        let no_size = [&b"\xff\xd8"[..], comment, scan, b"pixels"].concat();
        assert_eq!(picture(&no_size), None);
        let flat = b"\xff\xc0\x00\x0b\x08\x00\x00\x00\x20\x01\x01\x11\x00";
        let flat = [&b"\xff\xd8"[..], flat, scan, b"pixels"].concat();
        assert_eq!(picture(&flat), None);

        let sign = b"\x89PNG\r\n\x1a\n";
        let header = part(b"IHDR", &[0, 0, 0, 9, 0, 0, 0, 9, 8, 2, 0, 0, 0]);
        let pixels = part(b"IDAT", &[7; 90]);
        let png = [&sign[..], &header, &pixels, &part(b"IEND", b"")].concat();
        assert_eq!(picture(&png), Some(Picture::Png));
        let no_end = png.len() - 12;
        for len in 0..png.len() {
            let there = len == no_end;
            assert_eq!(picture(&png[..len]).is_some(), there, "{len}");
        }
        let nothing = part(b"IHDR", &[0, 0, 0, 0, 0, 0, 0, 9, 8, 2, 0, 0, 0]);
        assert_eq!(picture(&[&sign[..], &nothing, &pixels].concat()), None);
        // A length that goes round.
        let long = [&sign[..], &header, b"\xff\xff\xff\xffIDAT", &[1; 40]].concat();
        assert_eq!(picture(&long), None);

        for other in [
            &b"RIFF\x24\x12\0\0WEBPVP8 "[..],
            b"GIF89a\x01\0\x01\0\0\0\0",
            b"\0\0\0\x20ftypavif\0\0\0\0",
            b"BM\x36\x10\0\0\0\0\0\0\x36\0",
        ] {
            assert_eq!(picture(other), Some(Picture::Other), "{other:?}");
        }
        for none in [
            &b""[..],
            b"\xff",
            b"<!DOCTYPE html><html></html>",
            b"{\"error\": 404}",
            b"BMW is a car maker",
            b"RIFF\x24\x12\0\0WAVEfmt ",
            b"#EXTM3U\nhttp://192.168.1.1/",
        ] {
            assert_eq!(picture(none), None, "{none:?}");
        }
        assert_eq!(Picture::of(Path::new("not/there.jpg")), None);
        assert!(Picture::Jpeg.is_named("JPG") && Picture::Jpeg.is_named("jpeg"));
        assert!(!Picture::Png.is_named("jpg") && !Picture::Other.is_named("webp"));
    }

    #[test]
    fn subtitles_are_known_by_their_contents() {
        for good in [
            &b"WEBVTT\n\n00:00.500 --> 00:02.000\nHello\n"[..],
            b"\xef\xbb\xbfWEBVTT",
            b"1\n00:00:00,000 --> 00:00:02,000\n\xe8\xb9\n",
            b"\r\n\r\n1\r\n00:00:00,000 --> 00:00:02,000\r\nHi",
            b"\xff\xfe1\0\n\0",
            b"\xef\xbb\xbf[Script Info]\nTitle: x\n",
        ] {
            assert!(subtitles(good), "{good:?}");
        }
        for bad in [
            &b""[..],
            b"\n\n",
            b"<!DOCTYPE html><!-- nothing here -->",
            b"\n <html><!-- nothing here --></html>",
            b"{\"error\": 404}",
            b"#EXTM3U\n#EXTINF:4,\nsub0.vtt\n",
        ] {
            assert!(!subtitles(bad), "{bad:?}");
        }
        assert!(!has_subtitles(Path::new("not/there.srt")));
    }

    fn failed(code: i32, message: &str) -> VideoError {
        VideoError::ToolFailed {
            tool: Tool::Ffmpeg,
            code: Some(code),
            message: message.into(),
        }
    }

    /// What is left of a cover and two subtitles after this error.
    fn left(e: &VideoError, change: impl Fn(&mut FfmpegInputs)) -> Option<(bool, Vec<PathBuf>)> {
        let mut inputs = FfmpegInputs {
            main: "/t/v.mp4".into(),
            audio: Some("/t/a.m4a".into()),
            subtitles: ["/t/v.en.srt", "/t/v.cs.srt"]
                .map(|p| (p.into(), None, None))
                .into(),
            thumbnail: Some("/t/v.jpg".into()),
            ..Default::default()
        };
        change(&mut inputs);
        let mut args: Vec<String> = ["/t/v.mp4", "/t/a.m4a"].map(String::from).into();
        let text = |p: &PathBuf| p.to_string_lossy().into_owned();
        args.extend(inputs.subtitles.iter().map(|(p, ..)| text(p)));
        args.extend(inputs.thumbnail.iter().map(text));
        let out = Path::new("/t/not-there/v.prismtmp.mp4");
        leave_out(e, &args, &mut inputs, out).then(|| {
            let subtitles = inputs.subtitles.into_iter().map(|(p, ..)| p).collect();
            (inputs.thumbnail.is_some(), subtitles)
        })
    }

    #[test]
    fn only_what_ffmpeg_stopped_at_is_left_out() {
        let (en, cs) = (PathBuf::from("/t/v.en.srt"), PathBuf::from("/t/v.cs.srt"));
        let both = || vec![en.clone(), cs.clone()];
        let same = |_: &mut FfmpegInputs| {};
        let ask = |code, message: &str| left(&failed(code, message), same);

        // It names the file, in the words of ffmpeg 9 and of older ones.
        for m in [
            "[in#4 @ 0x1] Error opening input: Invalid data found when processing input\nError opening input file /t/v.jpg.",
            "/t/v.jpg: Permission denied",
            "[out#0/matroska @ 0x1] Could not get size of the attachment /t/v.jpg.\nError opening output file /t/not-there/v.prismtmp.mp4.",
        ] {
            assert_eq!(ask(1, m), Some((false, both())), "{m}");
        }
        assert_eq!(
            ask(1, "/t/v.cs.srt: Invalid data found when processing input"),
            Some((true, vec![en.clone()]))
        );
        // It doesn't, but nothing was made yet: the cover goes first, then the subtitles.
        let header = "[mp4 @ 0x1] dimensions not set\n[out#0/mp4 @ 0x1] Could not write header (incorrect codec parameters ?): Invalid argument";
        assert_eq!(ask(1, header), Some((false, both())));
        let no_cover = |i: &mut FfmpegInputs| i.thumbnail = None;
        assert_eq!(left(&failed(1, header), no_cover), Some((false, vec![])));
        let nothing = |i: &mut FfmpegInputs| {
            i.thumbnail = None;
            i.subtitles.clear();
        };
        assert_eq!(left(&failed(1, header), nothing), None);

        // Subtitles whose text can't be read: those that the message is about, or all.
        let rate = "[srt @ 0x1] Invalid UTF-8 in decoded subtitles text\n[sist#2:0/subrip @ 0x1] [dec:srt @ 0x1] Error decoding subtitles: Invalid data found when processing input\n[sist#3:0/subrip @ 0x1] [dec:srt @ 0x1] Decode error rate 1 exceeds maximum 0.666667";
        assert_eq!(ask(69, rate), Some((true, vec![en.clone()])));
        let old = "Error while decoding stream #2:0: Invalid data found when processing input";
        assert_eq!(ask(69, old), Some((true, vec![cs.clone()])));
        assert_eq!(ask(69, "Conversion failed!"), Some((true, vec![])));
        // The sound or the picture of a part can't be read: that isn't about them.
        let sound = "[aist#0:0/aac @ 0x1] Decode error rate 1 exceeds maximum 0.666667";
        let part = |i: &mut FfmpegInputs| {
            nothing(i);
            i.video_encoder = vec!["-c:v:0".into(), "libx264".into()];
        };
        assert_eq!(left(&failed(69, sound), part), None);

        // Everything else is a real error.
        for m in [
            "av_interleaved_write_frame(): No space left on device",
            "Error opening input file /t/v.jpg.\nNo space left on device",
            "/t/v.mp4: Invalid data found when processing input",
            "Error opening input file /t/a.m4a.",
            "Unknown encoder 'libx264'",
            "[enc:h264_mediacodec @ 0x1] Error while opening encoder - maybe incorrect parameters",
            "[enc:aac @ 0x1] Could not open encoder before EOF",
            "/t/not-there/v.prismtmp.mp4: Invalid argument",
            "Error opening output files: Permission denied",
        ] {
            assert_eq!(ask(1, m), None, "{m}");
        }
        assert_eq!(left(&VideoError::Cancelled, same), None);
        let io = std::io::Error::from(ErrorKind::NotFound);
        assert_eq!(left(&VideoError::Io(io), same), None);
    }

    #[test]
    fn nothing_is_made_twice() {
        let made = file(b"half of the video");
        let e = failed(1, "Conversion failed!");
        assert!(!stopped_at_start(&e, &[], made.path()));
        std::fs::write(made.path(), b"").unwrap();
        assert!(stopped_at_start(&e, &[], made.path()));
    }

    #[test]
    fn a_job_keeps_what_works() {
        let job = |line: &str| line.split(' ').map(String::from).collect::<Vec<_>>();
        let all = "-f b --sub-langs en --write-auto-subs --embed-subs --embed-thumbnail --convert-thumbnails jpg --embed-metadata";
        let without = |line: &str, extras: &[Extra]| {
            let mut args = job(line);
            leave_out_of_job(&mut args, extras).then(|| args.join(" "))
        };
        assert_eq!(
            without(all, &[Extra::Cover]).unwrap(),
            "-f b --sub-langs en --write-auto-subs --embed-subs --embed-metadata"
        );
        assert_eq!(
            without(all, &[Extra::Subtitles]).unwrap(),
            "-f b --embed-thumbnail --convert-thumbnails jpg --embed-metadata"
        );
        // Subtitles that were wanted as files too.
        let files = "--sub-langs en --write-subs --write-auto-subs --embed-subs --convert-subs srt";
        assert_eq!(
            without(files, &[Extra::Subtitles]).unwrap(),
            "--sub-langs en --write-subs --write-auto-subs --convert-subs srt"
        );
        // Nothing to leave out: no second run.
        assert_eq!(without("-f b --write-thumbnail", &[Extra::Cover]), None);
        assert_eq!(without(all, &[]), None);
        assert_eq!(
            Extra::of_step("FFmpegThumbnailsConvertor"),
            Some(Extra::Cover)
        );
        assert_eq!(Extra::of_step("Merger"), None);
    }
}
