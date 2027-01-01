//! Converting a file into another format: which formats make sense for it, and ffmpeg's
//! arguments for each (sensible defaults, a stream copy when the streams already fit).

use std::path::Path;

use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use super::h264::{H264, Look, ToTheEnd, Way, kbps_for};
use super::{
    MediaInfo, MediaKind, MediaProblem, ProgressFn, base_args, discard, finish_output, path_arg,
    run_mapped, s, temp_output,
};
use crate::error::{Result, VideoError};
use crate::extras::stopped_at_start;
use crate::ffmpeg::mov_flags;
use crate::progress::PICTURE_AT;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Target {
    Mp3,
    M4a,
    Wav,
    Flac,
    Ogg,
    Jpg,
    Png,
    Webp,
    Mp4,
    Webm,
    Gif,
}

impl Target {
    pub fn ext(self) -> &'static str {
        match self {
            Target::Mp3 => "mp3",
            Target::M4a => "m4a",
            Target::Wav => "wav",
            Target::Flac => "flac",
            Target::Ogg => "ogg",
            Target::Jpg => "jpg",
            Target::Png => "png",
            Target::Webp => "webp",
            Target::Mp4 => "mp4",
            Target::Webm => "webm",
            Target::Gif => "gif",
        }
    }

    /// The format a file of this extension already is.
    pub fn of_ext(ext: &str) -> Option<Target> {
        Some(match ext {
            "mp3" => Target::Mp3,
            "m4a" | "m4b" => Target::M4a,
            "wav" => Target::Wav,
            "flac" => Target::Flac,
            "ogg" | "oga" => Target::Ogg,
            "jpg" | "jpeg" | "jfif" => Target::Jpg,
            "png" => Target::Png,
            "webp" => Target::Webp,
            "mp4" | "m4v" => Target::Mp4,
            "webm" => Target::Webm,
            "gif" => Target::Gif,
            _ => return None,
        })
    }

    pub fn is_audio(self) -> bool {
        matches!(
            self,
            Target::Mp3 | Target::M4a | Target::Wav | Target::Flac | Target::Ogg
        )
    }

    pub fn is_image(self) -> bool {
        matches!(self, Target::Jpg | Target::Png | Target::Webp)
    }
}

/// GIFs are for short clips: longer videos aren't offered as one.
pub const GIF_MAX_SECONDS: f64 = 60.0;

/// Pictures in a second and the long side of a GIF.
fn gif_look(quality: Quality) -> (u32, u32) {
    match quality {
        Quality::High => (15, 640),
        Quality::Standard => (12, 480),
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Quality {
    #[default]
    Standard,
    High,
}

/// The formats a file can become, most useful first. Its own format is left out, except an
/// MP4 that isn't H.264 (it becomes one that plays everywhere).
pub fn targets_for(info: &MediaInfo) -> Vec<Target> {
    if info.problem.is_some() {
        return Vec::new();
    }
    let own = Target::of_ext(&info.ext);
    let all: &[Target] = match info.kind {
        MediaKind::Image => &[Target::Jpg, Target::Png, Target::Webp],
        MediaKind::Audio => &[
            Target::Mp3,
            Target::M4a,
            Target::Wav,
            Target::Flac,
            Target::Ogg,
        ],
        MediaKind::Video => &[Target::Mp4, Target::Webm, Target::Gif, Target::Mp3],
        MediaKind::Other => &[],
    };
    all.iter()
        .copied()
        .filter(|t| {
            Some(*t) != own || (*t == Target::Mp4 && info.video_codec.as_deref() != Some("h264"))
        })
        .filter(|t| *t != Target::Mp3 || info.kind != MediaKind::Video || info.has_audio)
        .collect()
}

/// Whether the song's cover goes into the new file.
fn takes_cover(target: Target, info: &MediaInfo) -> bool {
    info.has_cover && matches!(target, Target::Mp3 | Target::M4a | Target::Flac)
}

/// The video stream can go into an MP4 / WebM unchanged.
fn copies_into(target: Target, info: &MediaInfo) -> bool {
    let v = info.video_codec.as_deref().unwrap_or("");
    let a = info.audio_codec.as_deref();
    match target {
        Target::Mp4 => {
            v == "h264"
                && info
                    .pix_fmt
                    .as_deref()
                    .is_none_or(|p| p == "yuv420p" || p == "yuvj420p")
                && a.is_none_or(|a| matches!(a, "aac" | "mp3"))
        }
        Target::Webm => {
            matches!(v, "vp8" | "vp9" | "av1") && a.is_none_or(|a| matches!(a, "opus" | "vorbis"))
        }
        _ => false,
    }
}

/// Long side at most `max` px, never bigger, even sizes (works whichever way the picture is
/// turned, also when ffmpeg turns it by its rotation).
pub(crate) fn fit_long_side(max: u32) -> String {
    format!("scale=w='if(gte(iw,ih),min({max},iw),-2)':h='if(gte(iw,ih),-2,min({max},ih))'")
}

/// Short side at most `max` px (720p, …), never bigger, even sizes.
pub(crate) fn fit_short_side(max: u32) -> String {
    format!("scale=w='if(gte(iw,ih),-2,min({max},iw))':h='if(gte(iw,ih),min({max},ih),-2)'")
}

/// Even sizes, which every video codec needs.
pub(crate) const EVEN: &str = "scale=trunc(iw/2)*2:trunc(ih/2)*2";

/// Transparent parts become white (JPEG has no transparency): over white is
/// `255 - (255 - c) · alpha`, i.e. negate, premultiply, negate.
pub(crate) const FLATTEN_ON_WHITE: &str = "format=rgba,negate,premultiply=inplace=1,negate";

/// ffmpeg's arguments for converting `info` into `target`, writing `out`. Pure.
pub fn convert_args(
    info: &MediaInfo,
    target: Target,
    quality: Quality,
    out: &Path,
) -> Result<Vec<String>> {
    convert_args_with(info, target, quality, out, Way::default())
}

/// [`convert_args`] with H.264 made this way.
pub fn convert_args_with(
    info: &MediaInfo,
    target: Target,
    quality: Quality,
    out: &Path,
    way: Way,
) -> Result<Vec<String>> {
    let high = quality == Quality::High;
    let mut a = base_args();
    a.extend([s("-i"), path_arg(&info.path)]);
    let vf = |a: &mut Vec<String>, filters: Vec<String>| {
        let f: Vec<String> = filters.into_iter().filter(|f| !f.is_empty()).collect();
        if !f.is_empty() {
            a.extend([s("-vf"), f.join(",")]);
        }
    };
    if target.is_audio() {
        if !info.has_audio {
            return Err(VideoError::Media(MediaProblem::NoAudio));
        }
        a.extend([s("-map"), s("0:a:0")]);
        if takes_cover(target, info) {
            a.extend([
                s("-map"),
                s("0:v:0"),
                s("-c:v"),
                s("copy"),
                s("-disposition:v:0"),
                s("attached_pic"),
            ]);
        } else {
            a.push(s("-vn"));
        }
        a.extend([s("-sn"), s("-dn")]);
        let src = info.audio_codec.as_deref();
        match target {
            Target::Mp3 => {
                if src == Some("mp3") && !high {
                    a.extend([s("-c:a"), s("copy")]);
                } else if high {
                    a.extend([s("-c:a"), s("libmp3lame"), s("-b:a"), s("320k")]);
                } else {
                    // VBR around 190 kbps.
                    a.extend([s("-c:a"), s("libmp3lame"), s("-q:a"), s("2")]);
                }
                a.extend([s("-id3v2_version"), s("3"), s("-f"), s("mp3")]);
            }
            Target::M4a => {
                if src == Some("aac") {
                    a.extend([s("-c:a"), s("copy")]);
                } else {
                    let b = if high { "256k" } else { "192k" };
                    a.extend([s("-c:a"), s("aac"), s("-b:a"), s(b)]);
                }
                a.extend(mov_flags());
                a.extend([s("-f"), s("ipod")]);
            }
            Target::Wav => a.extend([s("-c:a"), s("pcm_s16le"), s("-f"), s("wav")]),
            Target::Flac => a.extend([s("-c:a"), s("flac"), s("-f"), s("flac")]),
            Target::Ogg => {
                let q = if high { "7" } else { "5" };
                a.extend([
                    s("-c:a"),
                    s("libvorbis"),
                    s("-q:a"),
                    s(q),
                    s("-f"),
                    s("ogg"),
                ]);
            }
            _ => unreachable!("audio targets"),
        }
    } else if target.is_image() {
        let mut f = Vec::new();
        match target {
            Target::Jpg => {
                if info.has_alpha {
                    f.push(s(FLATTEN_ON_WHITE));
                }
                f.push(s("format=yuvj420p"));
                vf(&mut a, f);
                let q = if high { "2" } else { "3" };
                a.extend([s("-frames:v"), s("1"), s("-update"), s("1")]);
                a.extend([s("-c:v"), s("mjpeg"), s("-q:v"), s(q), s("-f"), s("image2")]);
            }
            Target::Png => {
                a.extend([s("-frames:v"), s("1"), s("-update"), s("1")]);
                a.extend([s("-c:v"), s("png"), s("-f"), s("image2")]);
            }
            Target::Webp => {
                let q = if high { "92" } else { "85" };
                a.extend([s("-frames:v"), s("1")]);
                a.extend([
                    s("-c:v"),
                    s("libwebp"),
                    s("-quality"),
                    s(q),
                    s("-f"),
                    s("webp"),
                ]);
            }
            _ => unreachable!("image targets"),
        }
        a.extend([s("-map_metadata"), s("-1")]);
    } else {
        match target {
            Target::Mp4 if copies_into(Target::Mp4, info) => {
                a.extend([
                    s("-map"),
                    s("0:v:0"),
                    s("-map"),
                    s("0:a:0?"),
                    s("-c"),
                    s("copy"),
                ]);
                a.extend(mov_flags());
                a.extend([s("-f"), s("mp4")]);
            }
            Target::Webm if copies_into(Target::Webm, info) => {
                a.extend([
                    s("-map"),
                    s("0:v:0"),
                    s("-map"),
                    s("0:a:0?"),
                    s("-c"),
                    s("copy"),
                ]);
                a.extend([s("-f"), s("webm")]);
            }
            Target::Mp4 => {
                a.extend([s("-map"), s("0:v:0"), s("-map"), s("0:a:0?")]);
                let size = info.width.zip(info.height);
                vf(
                    &mut a,
                    vec![match way.longest.filter(|_| way.too_big(size)) {
                        Some(max) => fit_long_side(max),
                        None => s(EVEN),
                    }],
                );
                if way.is_x264() {
                    let (preset, crf) = if high {
                        ("medium", "20")
                    } else {
                        ("fast", "23")
                    };
                    a.extend([
                        s("-c:v"),
                        s("libx264"),
                        s("-preset"),
                        s(preset),
                        s("-crf"),
                        s(crf),
                    ]);
                    a.extend([s("-pix_fmt"), s("yuv420p")]);
                } else {
                    let look = if high { Look::High } else { Look::Standard };
                    let kbps = kbps_for(look, way.fitted(size), info.fps, info);
                    a.extend(way.args("v", kbps, info.fps));
                }
                if info.audio_codec.as_deref() == Some("aac") {
                    a.extend([s("-c:a"), s("copy")]);
                } else {
                    let b = if high { "192k" } else { "160k" };
                    a.extend([s("-c:a"), s("aac"), s("-b:a"), s(b), s("-ac"), s("2")]);
                }
                a.extend(mov_flags());
                a.extend([s("-f"), s("mp4")]);
            }
            Target::Webm => {
                a.extend([s("-map"), s("0:v:0"), s("-map"), s("0:a:0?")]);
                vf(&mut a, vec![s(EVEN)]);
                let (crf, speed) = if high { ("28", "3") } else { ("32", "5") };
                a.extend([
                    s("-c:v"),
                    s("libvpx-vp9"),
                    s("-b:v"),
                    s("0"),
                    s("-crf"),
                    s(crf),
                ]);
                a.extend([s("-deadline"), s("good"), s("-cpu-used"), s(speed)]);
                a.extend([s("-row-mt"), s("1"), s("-pix_fmt"), s("yuv420p")]);
                if info.audio_codec.as_deref() == Some("opus") {
                    a.extend([s("-c:a"), s("copy")]);
                } else {
                    a.extend([s("-c:a"), s("libopus"), s("-b:a"), s("128k")]);
                }
                a.extend([s("-f"), s("webm")]);
            }
            Target::Gif => {
                if info.duration.is_some_and(|d| d > GIF_MAX_SECONDS) {
                    return Err(VideoError::Media(MediaProblem::TooLong));
                }
                let (fps, size) = gif_look(quality);
                let graph = format!(
                    "[0:v:0]fps={fps},{}:flags=lanczos,split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=bayer:bayer_scale=4[out]",
                    fit_long_side(size)
                );
                a.extend([s("-filter_complex"), graph, s("-map"), s("[out]")]);
                a.extend([s("-loop"), s("0"), s("-an"), s("-f"), s("gif")]);
            }
            _ => unreachable!("video targets"),
        }
        a.extend([s("-sn"), s("-dn")]);
    }
    a.push(path_arg(out));
    Ok(a)
}

/// The part a GIF is made of: really in the video, and at most [`GIF_MAX_SECONDS`] long.
pub fn gif_part(info: &MediaInfo, start: f64, end: f64) -> Result<(f64, f64)> {
    if info.kind != MediaKind::Video {
        return Err(VideoError::Media(MediaProblem::NothingThere));
    }
    let (start, end) = super::cut::part_of(info, start, end)?;
    // A finger's or a float's hair over a minute is a minute.
    if end - start > GIF_MAX_SECONDS + 0.5 {
        return Err(VideoError::Media(MediaProblem::TooLong));
    }
    Ok((start, end.min(start + GIF_MAX_SECONDS)))
}

/// How much of the work the colours of a GIF are: measured, they take a little longer than the GIF.
const COLOURS: f64 = 0.6;

/// ffmpeg's arguments for the colours of a GIF, and for the GIF with them. In two rounds, so
/// that the pictures of a whole minute never wait in the memory of a phone. `tells`: the first
/// one says how far it is. Its picture of the colours comes only at the end, so two pictures a
/// second go nowhere beside it, a point of each, and ffmpeg writes down when they do. Pure.
fn gif_args(
    info: &MediaInfo,
    (start, end): (f64, f64),
    quality: Quality,
    colours: &Path,
    out: &Path,
    tells: bool,
) -> [Vec<String>; 2] {
    let (fps, size) = gif_look(quality);
    let picture = format!("fps={fps},{}:flags=lanczos", fit_long_side(size));
    let part = || {
        let mut a = base_args();
        a.extend([s("-ss"), format!("{start:.3}")]);
        a.extend([s("-t"), format!("{:.3}", end - start)]);
        a.extend([s("-i"), path_arg(&info.path)]);
        a
    };
    let mut first = part();
    if tells {
        first.extend([
            s("-filter_complex"),
            format!(
                "[0:v:0]{picture},split[a][b];[a]fps=2,crop=2:2:0:0[t];[b]palettegen=stats_mode=diff[p]"
            ),
        ]);
        first.extend(["-map", "[t]", "-c:v", "png"].map(s));
        first.extend(["-stats_enc_post:v:0", "pipe:1", "-stats_enc_post_fmt:v:0"].map(s));
        first.extend([format!("{PICTURE_AT}={{t}}"), s("-f"), s("null"), s("-")]);
        first.extend(["-map", "[p]"].map(s));
    } else {
        first.extend(["-map", "0:v:0", "-vf"].map(s));
        first.push(format!("{picture},palettegen=stats_mode=diff"));
    }
    first.extend([
        s("-frames:v"),
        s("1"),
        s("-update"),
        s("1"),
        s("-f"),
        s("image2"),
        path_arg(colours),
    ]);
    let mut second = part();
    second.extend([s("-i"), path_arg(colours)]);
    second.extend([
        s("-filter_complex"),
        format!("[0:v:0]{picture}[b];[b][1:v:0]paletteuse=dither=bayer:bayer_scale=4[out]"),
        s("-map"),
        s("[out]"),
    ]);
    second.extend([s("-loop"), s("0"), s("-an"), s("-sn"), s("-dn")]);
    second.extend([s("-f"), s("gif"), path_arg(out)]);
    [first, second]
}

/// A GIF of the part from `start` to `end` seconds, written to `out` (through a temp file next
/// to it); returns where it went.
pub(crate) async fn gif(
    ffmpeg: &Path,
    info: &MediaInfo,
    (start, end): (f64, f64),
    quality: Quality,
    out: &Path,
    progress: ProgressFn<'_>,
    cancel: &CancellationToken,
) -> Result<std::path::PathBuf> {
    let part = gif_part(info, start, end)?;
    let tmp = temp_output(out);
    let colours = tempfile::Builder::new()
        .prefix("prism-gif-")
        .suffix(".png")
        .tempfile_in(crate::probe::temp_dir())?
        .into_temp_path();
    let args = |tells| gif_args(info, part, quality, &colours, &tmp, tells);
    let [first, second] = args(true);
    let length = Some(part.1 - part.0);
    let empty = |p: &Path| !std::fs::metadata(p).is_ok_and(|m| m.len() > 0);
    let made = async {
        let run = async |a: &[String], span| {
            run_mapped(ffmpeg, a, length, span, false, progress, cancel).await
        };
        // An ffmpeg before 6.0 can't say how far it is, and whatever else goes wrong with that:
        // the GIF matters more than its bar.
        let told = run(&first, (0.0, COLOURS)).await;
        let failed = matches!(&told, Err(VideoError::ToolFailed { .. }));
        if failed || (told.is_ok() && empty(&colours)) {
            tracing::warn!("no colours from the run that says how far it is: {told:?}");
            run(&args(false)[0], (0.0, COLOURS)).await?;
        } else {
            told?;
        }
        // Not a picture in that part (the sound goes on longer): ffmpeg is content with nothing.
        if empty(&colours) {
            return Err(VideoError::Media(MediaProblem::NothingThere));
        }
        run(&second, (COLOURS, 1.0)).await?;
        if empty(&tmp) {
            return Err(VideoError::Media(MediaProblem::NothingThere));
        }
        Ok(())
    };
    match made.await {
        Ok(()) => finish_output(&tmp, out).await,
        Err(e) => {
            discard(&tmp).await;
            Err(e)
        }
    }
}

/// Convert into `out` (through a temp file next to it); returns where the result went.
/// `ffprobe` checks what a phone's encoder made.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn convert(
    ffmpeg: &Path,
    ffprobe: Option<&Path>,
    info: &MediaInfo,
    target: Target,
    quality: Quality,
    out: &Path,
    progress: ProgressFn<'_>,
    cancel: &CancellationToken,
) -> Result<std::path::PathBuf> {
    let tmp = temp_output(out);
    let duration = if target.is_image() {
        None
    } else {
        info.duration
    };
    let ways = if target == Target::Mp4 && !copies_into(target, info) {
        H264::of(super::encoders(ffmpeg).await.as_deref()).ways()
    } else {
        vec![Way::default()]
    };
    let phone = ways.iter().any(|w| !w.is_x264());
    let mut end = ToTheEnd::new(ffprobe.filter(|_| phone), &info.path, None).await;
    for way in ways {
        let mut args = convert_args_with(info, target, quality, &tmp, way)?;
        if target == Target::Ogg
            && super::encoders(ffmpeg)
                .await
                .is_some_and(|list| !super::has_encoder(&list, "libvorbis"))
        {
            use_builtin_vorbis(&mut args);
        }
        let mut res =
            run_mapped(ffmpeg, &args, duration, (0.0, 1.0), false, progress, cancel).await;
        if let Err(e) = &res
            && takes_cover(target, info)
            && stopped_at_start(e, &[&info.path], &tmp)
        {
            // A cover that is damaged, or that this format can't have.
            tracing::warn!("converting the song without its cover: {e}");
            let bare = MediaInfo {
                has_cover: false,
                ..info.clone()
            };
            args = convert_args_with(&bare, target, quality, &tmp, way)?;
            res = run_mapped(ffmpeg, &args, duration, (0.0, 1.0), false, progress, cancel).await;
        }
        return match res {
            Ok(()) if !end.reached(way, &tmp).await => {
                discard(&tmp).await;
                continue;
            }
            Ok(()) if tmp.is_file() => finish_output(&tmp, out).await,
            Ok(()) => Err(super::ffmpeg_failed("ffmpeg wrote no file")),
            Err(e) => {
                discard(&tmp).await;
                if way.refused(&e) {
                    tracing::warn!("{way:?} didn't make the video: {e}");
                    continue;
                }
                Err(e)
            }
        };
    }
    // Every encoder this phone has was asked.
    Err(VideoError::Media(MediaProblem::Encoder))
}

/// An ffmpeg without libvorbis (Homebrew's, since 2026) still has its own Vorbis encoder: marked
/// experimental and stereo only, but the result is the usual Ogg Vorbis.
fn use_builtin_vorbis(args: &mut Vec<String>) {
    if let Some(i) = args.iter().position(|a| a == "libvorbis") {
        args[i] = s("vorbis");
        args.splice(i + 1..i + 1, [s("-strict"), s("-2"), s("-ac"), s("2")]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn ogg_without_libvorbis_uses_ffmpegs_own_vorbis() {
        let mut a = vec![
            s("-c:a"),
            s("libvorbis"),
            s("-q:a"),
            s("5"),
            s("-f"),
            s("ogg"),
        ];
        use_builtin_vorbis(&mut a);
        assert_eq!(
            a,
            [
                "-c:a", "vorbis", "-strict", "-2", "-ac", "2", "-q:a", "5", "-f", "ogg"
            ]
        );
    }

    #[test]
    fn mp4_with_a_phones_encoder() {
        let out = Path::new("/d/out.mp4");
        let ways = H264::MediaCodec.ways();
        let args = |info: &MediaInfo, q, way| {
            convert_args_with(info, Target::Mp4, q, out, way)
                .unwrap()
                .join(" ")
        };
        let mut v = video("hevc", Some("aac"));
        v.video_kbps = Some(20_000);
        v.fps = Some(30.0);
        // Only the encoder's part differs from what a computer does.
        assert_eq!(
            args(&v, Quality::Standard, ways[0]),
            "-hide_banner -nostdin -y -loglevel error -nostats -progress pipe:1 -i /d/in.mkv \
             -map 0:v:0 -map 0:a:0? -vf scale=trunc(iw/2)*2:trunc(ih/2)*2 \
             -c:v h264_mediacodec -profile:v high -b:v 6500k -g:v 120 -fpsmax:v 60 -pix_fmt:v nv12 \
             -c:a copy -movie_timescale 1000 -movflags +faststart -f mp4 -sn -dn /d/out.mp4"
        );
        assert!(args(&v, Quality::High, ways[0]).contains("-b:v 10500k"));
        // 4K on a chip that takes only Full HD: smaller, with a Full HD bitrate.
        (v.width, v.height) = (Some(2160), Some(3840));
        let a = args(&v, Quality::Standard, ways[1]);
        assert!(a.contains(&format!("-vf {} ", fit_long_side(1920))), "{a}");
        assert!(a.contains("-b:v 6500k"), "{a}");
        // An odd small picture (a GIF) goes to an even size.
        let a = args(&video("gif", None), Quality::Standard, ways[2]);
        assert!(a.contains("trunc(iw/2)*2") && a.contains("c2.android.avc.encoder"));
        // A video that fits already is still only copied.
        let a = args(&video("h264", Some("aac")), Quality::Standard, ways[0]);
        assert!(a.contains("-c copy") && !a.contains("mediacodec"));
    }

    fn video(codec: &str, audio: Option<&str>) -> MediaInfo {
        MediaInfo {
            path: PathBuf::from("/d/in.mkv"),
            ext: "mkv".into(),
            kind: MediaKind::Video,
            width: Some(1920),
            height: Some(1080),
            duration: Some(30.0),
            video_codec: Some(codec.into()),
            audio_codec: audio.map(str::to_string),
            has_audio: audio.is_some(),
            pix_fmt: Some("yuv420p".into()),
            ..Default::default()
        }
    }

    fn has(a: &[String], pair: &[&str]) -> bool {
        a.windows(pair.len())
            .any(|w| w.iter().zip(pair).all(|(x, y)| x == y))
    }

    #[test]
    fn targets_leave_out_the_own_format() {
        let mut mp4 = video("h264", Some("aac"));
        mp4.ext = "mp4".into();
        assert_eq!(
            targets_for(&mp4),
            vec![Target::Webm, Target::Gif, Target::Mp3]
        );
        // An HEVC phone video can become an MP4 that plays everywhere.
        mp4.video_codec = Some("hevc".into());
        assert_eq!(
            targets_for(&mp4),
            vec![Target::Mp4, Target::Webm, Target::Gif, Target::Mp3]
        );
        // No sound, no MP3.
        let silent = video("vp9", None);
        assert_eq!(
            targets_for(&silent),
            vec![Target::Mp4, Target::Webm, Target::Gif]
        );
        let mut broken = video("h264", None);
        broken.problem = Some(MediaProblem::Unreadable);
        assert!(targets_for(&broken).is_empty());
    }

    #[test]
    fn mp4_copies_when_it_can() {
        let out = Path::new("/d/out.mp4");
        let a = convert_args(
            &video("h264", Some("aac")),
            Target::Mp4,
            Quality::Standard,
            out,
        )
        .unwrap();
        assert!(has(&a, &["-c", "copy"]));
        assert!(!a.contains(&s("libx264")));
        assert_eq!(a.last().unwrap(), "/d/out.mp4");
        assert!(has(
            &a,
            &[
                "-movie_timescale",
                "1000",
                "-movflags",
                "+faststart",
                "-f",
                "mp4"
            ]
        ));
        let a = convert_args(
            &video("hevc", Some("opus")),
            Target::Mp4,
            Quality::Standard,
            out,
        )
        .unwrap();
        assert!(has(
            &a,
            &["-c:v", "libx264", "-preset", "fast", "-crf", "23"]
        ));
        assert!(has(&a, &["-c:a", "aac", "-b:a", "160k"]));
        assert!(has(&a, &["-pix_fmt", "yuv420p"]));
        assert!(has(
            &a,
            &[
                "-movie_timescale",
                "1000",
                "-movflags",
                "+faststart",
                "-f",
                "mp4"
            ]
        ));
        let a = convert_args(&video("hevc", Some("aac")), Target::Mp4, Quality::High, out).unwrap();
        assert!(has(&a, &["-preset", "medium", "-crf", "20"]));
        assert!(has(&a, &["-c:a", "copy"]));
    }

    #[test]
    fn webm_and_gif() {
        let out = Path::new("/d/out.webm");
        let a = convert_args(
            &video("h264", Some("aac")),
            Target::Webm,
            Quality::Standard,
            out,
        )
        .unwrap();
        assert!(has(&a, &["-c:v", "libvpx-vp9", "-b:v", "0", "-crf", "32"]));
        assert!(has(&a, &["-c:a", "libopus"]));
        let a = convert_args(
            &video("vp9", Some("opus")),
            Target::Webm,
            Quality::Standard,
            out,
        )
        .unwrap();
        assert!(has(&a, &["-c", "copy"]));
        let a = convert_args(
            &video("h264", None),
            Target::Gif,
            Quality::Standard,
            Path::new("o.gif"),
        )
        .unwrap();
        let graph = a.iter().find(|x| x.contains("palettegen")).unwrap();
        assert!(graph.starts_with("[0:v:0]fps=12,scale=w='if(gte(iw,ih),min(480,iw),-2)':h='if(gte(iw,ih),-2,min(480,ih))':flags=lanczos,split"), "{graph}");
        assert!(has(&a, &["-loop", "0", "-an", "-f", "gif"]));
        let mut long = video("h264", None);
        long.duration = Some(600.0);
        assert!(matches!(
            convert_args(&long, Target::Gif, Quality::Standard, Path::new("o.gif")),
            Err(VideoError::Media(MediaProblem::TooLong))
        ));
    }

    #[test]
    fn a_gif_of_a_part() {
        let mut film = video("h264", Some("aac"));
        film.duration = Some(3.0 * 3600.0);
        assert_eq!(gif_part(&film, 245.0, 252.0).unwrap(), (245.0, 252.0));
        // To the very end, a hair over a minute, and more than that.
        let (start, end) = gif_part(&film, 10_795.0, 10_900.0).unwrap();
        assert_eq!((start, end), (10_795.0, 10_800.0));
        assert_eq!(gif_part(&film, 5.2, 65.300_01).unwrap(), (5.2, 65.2));
        let problem = |i: &MediaInfo, a, b| match gif_part(i, a, b) {
            Err(VideoError::Media(p)) => p,
            r => panic!("{r:?}"),
        };
        assert_eq!(problem(&film, 0.0, 61.0), MediaProblem::TooLong);
        for (a, b) in [(7.0, 7.0), (9.0, 3.0), (-1.0, 3.0), (11_000.0, 11_005.0)] {
            assert_eq!(problem(&film, a, b), MediaProblem::NothingThere);
        }
        assert_eq!(problem(&film, f64::NAN, 3.0), MediaProblem::NothingThere);
        let mut song = film.clone();
        song.kind = MediaKind::Audio;
        assert_eq!(problem(&song, 0.0, 3.0), MediaProblem::NothingThere);
        // How long isn't known: the part is taken as it was asked for.
        film.duration = None;
        assert_eq!(gif_part(&film, 0.0, 10.0).unwrap(), (0.0, 10.0));

        let (colours, out) = (Path::new("p.png"), Path::new("o.gif"));
        let args = |tells| gif_args(&film, (245.0, 252.5), Quality::High, colours, out, tells);
        let [first, second] = args(true);
        let [silent, same] = args(false);
        assert_eq!(second, same);
        for a in [&first, &silent, &second] {
            assert!(has(a, &["-ss", "245.000", "-t", "7.500", "-i"]), "{a:?}");
        }
        assert!(silent.iter().any(|x| x.starts_with("fps=15,scale=")
            && x.ends_with(":flags=lanczos,palettegen=stats_mode=diff")));
        assert!(first.iter().any(|x| x.starts_with("[0:v:0]fps=15,scale=")
            && x.ends_with("[b]palettegen=stats_mode=diff[p]")));
        for a in [&first, &silent] {
            assert_eq!(a.last().unwrap(), "p.png");
        }
        assert!(second.iter().any(|x| x.starts_with("[0:v:0]fps=15,scale=")
            && x.ends_with("[b];[b][1:v:0]paletteuse=dither=bayer:bayer_scale=4[out]")));
        assert!(has(&second, &["-f", "gif", "o.gif"]));
        // Nothing waits in memory for the end of the part.
        assert!(!second.iter().any(|x| x.contains("split")));
    }

    #[test]
    fn audio_targets() {
        let out = Path::new("/d/out.mp3");
        let a = convert_args(
            &video("h264", Some("aac")),
            Target::Mp3,
            Quality::Standard,
            out,
        )
        .unwrap();
        assert!(has(&a, &["-map", "0:a:0", "-vn"]));
        assert!(has(&a, &["-c:a", "libmp3lame", "-q:a", "2"]));
        let a = convert_args(&video("h264", Some("aac")), Target::Mp3, Quality::High, out).unwrap();
        assert!(has(&a, &["-b:a", "320k"]));
        assert!(matches!(
            convert_args(&video("h264", None), Target::Mp3, Quality::Standard, out),
            Err(VideoError::Media(MediaProblem::NoAudio))
        ));
        let song = MediaInfo {
            path: PathBuf::from("/d/song.flac"),
            ext: "flac".into(),
            kind: MediaKind::Audio,
            has_audio: true,
            has_cover: true,
            audio_codec: Some("flac".into()),
            ..Default::default()
        };
        let a = convert_args(&song, Target::Mp3, Quality::Standard, out).unwrap();
        // The cover picture comes along.
        assert!(has(
            &a,
            &[
                "-map",
                "0:v:0",
                "-c:v",
                "copy",
                "-disposition:v:0",
                "attached_pic"
            ]
        ));
        let a = convert_args(&song, Target::Ogg, Quality::Standard, Path::new("o.ogg")).unwrap();
        assert!(has(&a, &["-vn"]));
        assert!(has(&a, &["-c:a", "libvorbis", "-q:a", "5", "-f", "ogg"]));
        let a = convert_args(&song, Target::Wav, Quality::Standard, Path::new("o.wav")).unwrap();
        assert!(has(&a, &["-c:a", "pcm_s16le", "-f", "wav"]));
        let a = convert_args(&song, Target::M4a, Quality::Standard, Path::new("o.m4a")).unwrap();
        assert!(has(&a, &["-c:a", "aac", "-b:a", "192k"]));
        assert!(has(
            &a,
            &[
                "-movie_timescale",
                "1000",
                "-movflags",
                "+faststart",
                "-f",
                "ipod"
            ]
        ));
    }

    #[test]
    fn image_targets() {
        let png = MediaInfo {
            path: PathBuf::from("/d/logo.png"),
            ext: "png".into(),
            kind: MediaKind::Image,
            width: Some(800),
            height: Some(600),
            has_alpha: true,
            ..Default::default()
        };
        let a = convert_args(&png, Target::Jpg, Quality::Standard, Path::new("o.jpg")).unwrap();
        assert!(has(
            &a,
            &["-vf", &format!("{FLATTEN_ON_WHITE},format=yuvj420p")]
        ));
        assert!(has(&a, &["-c:v", "mjpeg", "-q:v", "3", "-f", "image2"]));
        let a = convert_args(&png, Target::Webp, Quality::Standard, Path::new("o.webp")).unwrap();
        assert!(has(
            &a,
            &["-c:v", "libwebp", "-quality", "85", "-f", "webp"]
        ));
        let a = convert_args(&png, Target::Png, Quality::Standard, Path::new("o.png")).unwrap();
        assert!(has(&a, &["-c:v", "png"]));
    }
}
