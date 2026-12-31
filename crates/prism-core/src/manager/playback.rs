//! Whether a finished video plays: it is opened, and its start and its end are decoded.
use super::{Core, ItemKind};
use crate::settings::Video;
use std::{
    path::Path,
    process::{Output, Stdio},
    time::Duration,
};
use tokio::process::Command;

/// FFmpeg's name for the container, for files that are checked.
pub(super) fn format(path: &Path, video: &Video) -> Option<&'static str> {
    if !video.check_playback {
        return None;
    }
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "mp4" | "m4v" | "mov" => Some("mov"),
        "webm" | "mkv" => Some("matroska"),
        "ts" => Some("mpegts"),
        _ => None,
    }
}

/// `None` when the tool didn't run or took too long: that says nothing about the file.
async fn run(
    tool: &Path,
    path: &Path,
    format: &str,
    before: &[&str],
    after: &[&str],
) -> Option<Output> {
    let mut cmd = Command::new(tool);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    // Force the demuxer: a renamed playlist must never cause external fetches.
    cmd.args(["-v", "error", "-protocol_whitelist", "file", "-f", format])
        .args(before)
        .arg("-i")
        .arg(path)
        .args(after)
        .stdin(Stdio::null())
        .kill_on_drop(true);
    tokio::time::timeout(Duration::from_secs(60), cmd.output())
        .await
        .ok()?
        .ok()
}

/// What is wrong with the file, or `None` when it plays or can't be checked. Only clear signs
/// count: many good files make FFmpeg complain about details.
async fn problem(ffmpeg: &Path, ffprobe: &Path, path: &Path, format: &str) -> Option<&'static str> {
    let info = run(
        ffprobe,
        path,
        format,
        &[
            "-show_entries",
            "format=duration:stream=codec_type",
            "-of",
            "json",
        ],
        &[],
    )
    .await?;
    if !info.status.success() {
        let said = String::from_utf8_lossy(&info.stderr);
        return ["Invalid data", "moov atom not found", "End of file"]
            .iter()
            .any(|s| said.contains(s))
            .then_some("it can't be opened");
    }
    let info: serde_json::Value = serde_json::from_slice(&info.stdout).ok()?;
    let streams = info["streams"].as_array()?;
    if streams.is_empty() {
        return Some("it has no video or sound");
    }
    if !streams.iter().any(|s| s["codec_type"] == "video") {
        return None;
    }
    let decode = [
        "-map",
        "0:v:0",
        "-t",
        "3",
        "-f",
        "null",
        "-progress",
        "pipe:1",
        "-",
    ];
    let start = run(ffmpeg, path, format, &[], &decode).await?;
    let said = String::from_utf8_lossy(&start.stderr);
    // A codec this FFmpeg can't decode may play well elsewhere.
    if said.contains("ecoder") && said.contains("not found") {
        return None;
    }
    let frames = String::from_utf8_lossy(&start.stdout)
        .lines()
        .filter_map(|l| l.strip_prefix("frame=")?.trim().parse::<u64>().ok())
        .max()?;
    if frames == 0 {
        return Some("its picture can't be read");
    }
    if format == "mpegts" {
        return None;
    }
    // Whatever the length the file claims, its last seconds hold something.
    let duration: f64 = info["format"]["duration"].as_str()?.parse().ok()?;
    let from = format!("{:.3}%", (duration - 5.0).max(0.0));
    let end = run(
        ffprobe,
        path,
        format,
        &[
            "-read_intervals",
            &from,
            "-show_entries",
            "packet=stream_index",
            "-of",
            "csv=p=0",
        ],
        &[],
    )
    .await?;
    let said = String::from_utf8_lossy(&end.stderr);
    let cut = ["partial file", "ended prematurely"]
        .iter()
        .any(|s| said.contains(s));
    (cut || (end.status.success() && end.stdout.trim_ascii().is_empty()))
        .then_some("its end is missing")
}

/// Whether a `.ts` file is a video at all: TypeScript has the same extension.
fn is_transport_stream(path: &Path) -> bool {
    use std::io::Read;
    let mut head = [0; 189];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut head))
        .is_ok()
        && head[0] == 0x47
        && head[188] == 0x47
}

impl Core {
    /// The error for a download whose video can't be played.
    pub(super) async fn check_playback(&self, id: &str, path: &Path) -> Option<String> {
        let format = format(path, &self.settings().video)?;
        if !matches!(
            self.item(id)?.kind,
            ItemKind::Http | ItemKind::Ftp | ItemKind::Video
        ) {
            return None;
        }
        if format == "mpegts" && !is_transport_stream(path) {
            return None;
        }
        // Only with tools that are there: a check never installs anything.
        let tools = self.0.video.tool_status().await;
        let (ffmpeg, ffprobe) = (tools.ffmpeg.path?, tools.ffprobe.path?);
        let what = problem(&ffmpeg, &ffprobe, path, format).await?;
        tracing::warn!("finished video {id} doesn't play: {what}");
        Some(format!("The video is damaged: {what}. Download it again."))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_broken_videos_are_reported() {
        let (Ok(ffmpeg), Ok(ffprobe)) = (which("ffmpeg"), which("ffprobe")) else {
            eprintln!("skipped: no FFmpeg");
            return;
        };
        let tmp = tempfile::tempdir().unwrap();
        for (name, format, codec) in [
            ("a.mp4", "mov", "mpeg4"),
            ("a.webm", "matroska", "libvpx"),
            ("a.ts", "mpegts", "mpeg2video"),
        ] {
            let path = tmp.path().join(name);
            let made = std::process::Command::new(&ffmpeg)
                .args([
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "testsrc2=s=320x180:r=15:d=20",
                ])
                .args(["-c:v", codec, "-b:v", "800k", "-movflags", "+faststart"])
                .arg(&path)
                .status()
                .unwrap();
            assert!(made.success());
            let check = async || problem(&ffmpeg, &ffprobe, &path, format).await;
            assert_eq!(check().await, None, "{name}");
            let whole = std::fs::read(&path).unwrap();
            if format != "mpegts" {
                std::fs::write(&path, &whole[..whole.len() * 2 / 3]).unwrap();
                assert_eq!(check().await, Some("its end is missing"), "{name}");
            }
            std::fs::write(&path, b"<html>not a video</html>".repeat(500)).unwrap();
            assert!(check().await.is_some(), "{name}");
        }
    }

    fn which(tool: &str) -> Result<std::path::PathBuf, ()> {
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .map(|d| d.join(tool))
            .find(|p| p.is_file())
            .ok_or(())
    }
}
