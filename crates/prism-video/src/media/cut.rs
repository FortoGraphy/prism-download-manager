//! A part of a video or a song as a file of its own. The streams are copied, never made again:
//! it takes seconds and loses nothing. An MP4 plays from exactly the start (its edit list hides
//! what a video needs before it); other formats play from the whole picture before the start.

use std::path::{Path, PathBuf};

use tokio_util::sync::CancellationToken;

use super::{
    MediaInfo, MediaKind, MediaProblem, ProgressFn, base_args, discard, finish_output, path_arg,
    run_mapped, s, temp_output,
};
use crate::error::{Result, VideoError};
use crate::extras::stopped_at_start;
use crate::ffmpeg::mov_flags;

/// The part's extension and ffmpeg's name for that format. What an app's own ffmpeg can't write
/// (it reads more formats than it makes) goes into Matroska, which takes any stream.
pub fn container(info: &MediaInfo) -> (&str, &'static str) {
    let muxer = match info.ext.as_str() {
        "mp4" | "m4v" => "mp4",
        "mov" => "mov",
        "m4a" | "m4b" => "ipod",
        "mkv" => "matroska",
        "webm" => "webm",
        "ts" | "mts" | "m2ts" => "mpegts",
        "mp3" => "mp3",
        "flac" => "flac",
        "wav" => "wav",
        "aac" => "adts",
        "ogg" | "oga" | "ogv" | "opus" => "ogg",
        _ if info.kind == MediaKind::Video => return ("mkv", "matroska"),
        _ => return ("mka", "matroska"),
    };
    (&info.ext, muxer)
}

/// `1.05` or `1.02.05`: a clock time a file's name can have.
fn clock(seconds: f64) -> String {
    let t = seconds as u64;
    let (h, m, s) = (t / 3600, t / 60 % 60, t % 60);
    match h {
        0 => format!("{m}.{s:02}"),
        _ => format!("{h}.{m:02}.{s:02}"),
    }
}

/// Where a part goes: `clip (1.05-2.10).mp4` next to the original.
pub fn cut_path(info: &MediaInfo, start: f64, end: f64) -> PathBuf {
    let label = format!("{}-{}", clock(start), clock(end));
    super::output_path(&info.path, container(info).0, Some(&label))
}

/// Where a GIF of a part goes: `clip (1.05-1.12).gif`, or `clip.gif` for all of it.
pub fn gif_path(info: &MediaInfo, start: f64, end: f64) -> PathBuf {
    let all = start < 0.05 && info.duration.is_some_and(|d| end > d - 0.05);
    let label = (!all).then(|| format!("{}-{}", clock(start), clock(end)));
    super::output_path(&info.path, "gif", label.as_deref())
}

/// The part that is really there: `end` past the file's end means up to its end.
pub fn part_of(info: &MediaInfo, start: f64, end: f64) -> Result<(f64, f64)> {
    let end = info.duration.map_or(end, |d| end.min(d));
    let there = matches!(info.kind, MediaKind::Video | MediaKind::Audio)
        && start.is_finite()
        && end.is_finite()
        && start >= 0.0
        && end - start >= 0.01;
    if !there {
        return Err(VideoError::Media(MediaProblem::NothingThere));
    }
    Ok((start, end))
}

/// ffmpeg's arguments; `plain` leaves out covers and subtitles. Pure.
fn cut_args(info: &MediaInfo, start: f64, end: f64, plain: bool, out: &Path) -> Vec<String> {
    let (_, muxer) = container(info);
    let mut a = base_args();
    a.extend([s("-ss"), format!("{start:.3}")]);
    a.extend([s("-t"), format!("{:.3}", end - start)]);
    a.extend([s("-i"), path_arg(&info.path)]);
    let streams: &[&str] = if plain {
        &["0:V?", "0:a?"]
    } else {
        &["0:v?", "0:a?", "0:s?"]
    };
    for stream in streams {
        a.extend([s("-map"), s(*stream)]);
    }
    // MP4 has some codecs only as "experimental" (FLAC, Dolby Vision's notes).
    a.extend([s("-c"), s("copy"), s("-strict"), s("-2")]);
    if matches!(muxer, "mp4" | "mov" | "ipod") {
        a.extend(mov_flags());
    }
    a.extend([s("-f"), s(muxer), path_arg(out)]);
    a
}

/// Writes the part of `info` from `start` to `end` seconds into `out` (through a temp file next
/// to it); returns where it went.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn cut(
    ffmpeg: &Path,
    ffprobe: Option<&Path>,
    info: &MediaInfo,
    (start, end): (f64, f64),
    out: &Path,
    progress: ProgressFn<'_>,
    cancel: &CancellationToken,
) -> Result<PathBuf> {
    let (start, end) = part_of(info, start, end)?;
    let tmp = temp_output(out);
    let run = async |plain: bool| {
        let args = cut_args(info, start, end, plain, &tmp);
        let length = Some(end - start);
        run_mapped(ffmpeg, &args, length, (0.0, 1.0), false, progress, cancel).await
    };
    let mut res = run(false).await;
    if let Err(e) = &res
        && stopped_at_start(e, &[&info.path], &tmp)
    {
        // A cover or subtitles this format can't have.
        tracing::warn!("cutting without the cover and the subtitles: {e}");
        res = run(true).await;
    }
    if let Err(e) = res {
        discard(&tmp).await;
        return Err(e);
    }
    // A file that doesn't tell its length may have ended before the part.
    if info.duration.is_none()
        && let Some(ffprobe) = ffprobe
        && super::probe::inspect(ffprobe, &tmp)
            .await
            .map_or(true, |i| i.duration.is_none_or(|d| d <= 0.0))
    {
        discard(&tmp).await;
        return Err(VideoError::Media(MediaProblem::NothingThere));
    }
    if !tmp.is_file() {
        return Err(super::ffmpeg_failed("ffmpeg wrote no file"));
    }
    finish_output(&tmp, out).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(name: &str, duration: Option<f64>) -> MediaInfo {
        MediaInfo {
            kind: super::super::kind_by_name(Path::new(name)),
            duration,
            ..MediaInfo::other(&Path::new("/d").join(name), 1)
        }
    }

    #[test]
    fn a_part_gets_its_own_name() {
        let at = |name: &str, start, end| {
            let path = cut_path(&info(name, None), start, end);
            path.file_name().unwrap().to_string_lossy().into_owned()
        };
        assert_eq!(at("clip.mp4", 65.4, 130.0), "clip (1.05-2.10).mp4");
        assert_eq!(at("film.MKV", 0.0, 3725.0), "film (0.00-1.02.05).mkv");
        // What a phone's ffmpeg can't write.
        assert_eq!(at("old.avi", 1.0, 2.0), "old (0.01-0.02).mkv");
        assert_eq!(at("song.wma", 1.0, 2.0), "song (0.01-0.02).mka");
    }

    #[test]
    fn only_a_part_that_is_there() {
        let clip = info("clip.mp4", Some(10.0));
        assert_eq!(part_of(&clip, 2.0, 5.0).unwrap(), (2.0, 5.0));
        assert_eq!(part_of(&clip, 2.0, 99.0).unwrap(), (2.0, 10.0));
        for (start, end) in [
            (10.0, 12.0),
            (5.0, 5.0),
            (5.0, 2.0),
            (-1.0, 2.0),
            (f64::NAN, 2.0),
            (1.0, f64::INFINITY),
        ] {
            let ok = part_of(&clip, start, end).is_ok();
            // Up to the end, however far away that is said to be.
            assert_eq!(ok, end == f64::INFINITY, "{start} {end}");
        }
        assert!(part_of(&info("photo.jpg", None), 0.0, 1.0).is_err());
    }

    #[test]
    fn streams_are_copied() {
        let a = cut_args(
            &info("clip.mp4", Some(10.0)),
            1.5,
            4.0,
            false,
            Path::new("/d/x"),
        );
        let line = a.join(" ");
        assert!(line.contains("-ss 1.500 -t 2.500 -i "), "{line}");
        assert!(line.contains("-map 0:s? -c copy"), "{line}");
        assert!(line.contains("+faststart -f mp4 "), "{line}");
    }
}
