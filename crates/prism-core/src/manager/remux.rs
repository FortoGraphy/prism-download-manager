//! Optional lossless post-processing of completed downloads (#437).
use super::{Core, ItemKind, Status, path_key};
use crate::events::CoreEvent;
use crate::settings::Video;
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::process::Command;

pub(super) fn format(path: &Path, video: &Video) -> Option<&'static str> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "ts" if video.remux_to_mp4 => Some("mpegts"),
        "mkv" if video.remux_to_mp4 => Some("matroska"),
        _ => None,
    }
}

/// Whether `item`, unfinished when Prism closed, is a whole file that was only being made into an
/// MP4. A download still being fetched has its data in a `.prismpart` file, not under its name.
pub(super) fn was_cut_short(item: &super::DownloadItem, video: &Video) -> bool {
    let path = item.path();
    item.resume.is_none()
        && item.kind != ItemKind::Torrent
        && format(&path, video).is_some()
        && item.size.is_some_and(|s| s > 0 && s == item.downloaded)
        && path.metadata().ok().map(|m| m.len()) == item.size
}

#[derive(Deserialize, PartialEq, Debug)]
struct Track {
    codec_type: String,
    codec_name: String,
    nb_read_packets: String,
}

#[derive(Deserialize)]
struct Probe {
    streams: Vec<Track>,
}

async fn run(mut command: Command) -> Result<Vec<u8>> {
    #[cfg(windows)]
    command.creation_flags(0x08000000);
    let output = tokio::time::timeout(
        Duration::from_secs(3600),
        command.stdin(Stdio::null()).kill_on_drop(true).output(),
    )
    .await??;
    ensure!(
        output.status.success() && output.stderr.is_empty(),
        "media tool reported an error"
    );
    Ok(output.stdout)
}

// Force the demuxer: a renamed playlist must never cause external fetches.
async fn tracks(probe: &Path, path: &Path, format: &str) -> Result<Vec<Track>> {
    let mut cmd = Command::new(probe);
    cmd.args([
        "-v",
        "error",
        "-protocol_whitelist",
        "file",
        "-f",
        format,
        "-count_packets",
        "-show_entries",
        "stream=codec_type,codec_name,nb_read_packets",
        "-of",
        "json",
        "-i",
    ])
    .arg(path);
    let data: Probe = serde_json::from_slice(&run(cmd).await?)?;
    ensure!(
        data.streams.iter().any(|s| s.codec_type == "video"),
        "no video"
    );
    for s in &data.streams {
        ensure!(
            matches!(s.codec_type.as_str(), "audio" | "video")
                && s.nb_read_packets.parse::<u64>()? > 0,
            "unsupported or empty track"
        );
    }
    Ok(data.streams)
}

fn unchanged(path: &Path, before: &fs::Metadata) -> bool {
    let Ok(now) = path.symlink_metadata() else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if before.dev() != now.dev() || before.ino() != now.ino() {
            return false;
        }
    }
    now.is_file()
        && now.len() == before.len()
        && now.modified().is_ok()
        && now.modified().ok() == before.modified().ok()
}

async fn prepare(
    input: &Path,
    format: &str,
    ffmpeg: &Path,
    probe: &Path,
) -> Result<tempfile::TempPath> {
    let parent = input.parent().context("missing folder")?;
    ensure!(
        !input.with_extension("mp4").try_exists()?,
        "MP4 already exists"
    );
    let original = tracks(probe, input, format).await?;
    let temp = tempfile::Builder::new()
        .prefix(".prism-")
        .suffix(".mp4")
        .tempfile_in(parent)?
        .into_temp_path();
    let mut cmd = Command::new(ffmpeg);
    cmd.args([
        "-nostdin",
        "-v",
        "error",
        "-xerror",
        "-protocol_whitelist",
        "file",
        "-f",
        format,
        "-i",
    ])
    .arg(input)
    .args(["-map", "0", "-c", "copy", "-f", "mp4", "-y"])
    .arg(&temp);
    run(cmd).await?;
    ensure!(
        tracks(probe, &temp, "mov").await? == original,
        "track or packet count changed"
    );
    Ok(temp)
}

pub(super) struct Remux {
    pub path: PathBuf,
    pub size: u64,
    delete_requested: bool,
    source: PathBuf,
    before: fs::Metadata,
    verified: fs::Metadata,
}

impl Remux {
    /// The MP4 is in place, whole. Not by its time: marking it as a download from the internet
    /// (Windows) changes that.
    fn result_is_there(&self) -> bool {
        self.path
            .symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.len() == self.verified.len())
    }

    pub fn remove_original(&self) -> Result<()> {
        ensure!(
            unchanged(&self.source, &self.before) && self.result_is_there(),
            "files changed"
        );
        fs::remove_file(&self.source)?;
        Ok(())
    }
}

impl Core {
    pub(super) async fn remux_download(&self, id: &str, path: &Path, size: u64) -> Option<Remux> {
        let video = self.settings().video;
        let format = format(path, &video)?;
        let item = self.item(id)?;
        if item.trashed
            || item.checksum.is_some()
            || item.grabber_project.is_some()
            || matches!(item.kind, ItemKind::Torrent | ItemKind::Received)
        {
            return None;
        }
        let before = path.symlink_metadata().ok()?;
        if !before.is_file() || before.len() != size || size == 0 {
            return None;
        }
        // Bound disk traffic when several downloads finish together.
        static SLOT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
        let _permit = SLOT.acquire().await.ok()?;
        if self.item(id)?.trashed || !unchanged(path, &before) {
            return None;
        }
        let tools = self.0.video.tool_status().await;
        let attempt = async {
            let ffmpeg = tools.ffmpeg.path.context("FFmpeg is unavailable")?;
            let probe = tools.ffprobe.path.context("FFprobe is unavailable")?;
            prepare(path, format, &ffmpeg, &probe).await
        }
        .await;
        let temp = match attempt {
            Ok(t) => t,
            Err(e) => {
                tracing::warn!("Keeping original for {id}: {e}");
                self.emit(CoreEvent::Notify {
                    title: "MP4 skipped. Original kept".into(),
                    body: item.file_name,
                });
                return None;
            }
        };
        let current = self.item(id)?;
        if current.trashed
            || current.status != Status::Processing
            || current.path() != path
            || current.last_try_at != item.last_try_at
            || !unchanged(path, &before)
        {
            return None;
        }
        let output = path.with_extension("mp4");
        let verified = temp.symlink_metadata().ok()?;
        if !verified.is_file() || verified.len() == 0 {
            return None;
        }
        tokio::fs::OpenOptions::new()
            .write(true)
            .open(&temp)
            .await
            .ok()?
            .sync_all()
            .await
            .ok()?;
        temp.persist_noclobber(&output).ok()?;
        Some(Remux {
            delete_requested: video.remove_after_remux,
            path: output,
            size: verified.len(),
            source: path.to_owned(),
            before,
            verified,
        })
    }

    pub(super) fn cleanup_remux(&self, id: &str, result: &Remux) {
        let st = self.0.state.lock();
        let Some(item) = st.items.get(id) else { return };
        if !result.delete_requested
            || !st.settings.video.remove_after_remux
            || format(&result.source, &st.settings.video).is_none()
            || item.trashed
            || item.status != Status::Completed
            || item.path() != result.path
            || st
                .items
                .values()
                .any(|i| i.id != id && path_key(&i.path()) == path_key(&result.source))
        {
            return;
        }
        // Never delete the source unless the new path was durably recorded.
        let removed = self.0.db.upsert_download(item).is_ok() && result.remove_original().is_ok();
        drop(st);
        if !removed {
            self.emit(CoreEvent::Notify {
                title: "MP4 saved. Could not remove original".into(),
                body: result
                    .source
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manager::{CoreOptions, JobOutcome, jobs::JobResult};
    use crate::model::DownloadItem;
    use serde_json::json;

    #[test]
    fn only_ts_and_mkv_and_disabled_for_old_settings() {
        let mut v: Video = serde_json::from_str("{}").unwrap();
        assert!(!v.remove_after_remux);
        for f in ["a.ts", "a.mkv"] {
            assert_eq!(format(Path::new(f), &v), None);
        }
        v.remux_to_mp4 = true;
        assert_eq!(format(Path::new("a.TS"), &v), Some("mpegts"));
        assert_eq!(format(Path::new("a.MKV"), &v), Some("matroska"));
        for f in ["a.ts.part", "a.mp4", "a.avi", "a.webm"] {
            assert_eq!(format(Path::new(f), &v), None);
        }
    }

    #[test]
    fn changed_output_never_causes_deletion() {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("clip.ts");
        let path = tmp.path().join("clip.mp4");
        fs::write(&source, b"original").unwrap();
        fs::write(&path, b"verified").unwrap();
        let r = Remux {
            size: 8,
            delete_requested: true,
            before: source.metadata().unwrap(),
            verified: path.metadata().unwrap(),
            source,
            path,
        };
        fs::write(&r.path, b"").unwrap();
        assert!(r.remove_original().is_err());
        assert!(r.source.exists());
    }

    /// Closed while a finished file was being made into an MP4: it isn't downloaded again.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn closing_while_an_mp4_is_made_keeps_the_file_finished() {
        let tmp = tempfile::tempdir().unwrap();
        let start = || {
            Core::start(CoreOptions {
                data_dir: tmp.path().join("data"),
                ipc: false,
                clipboard: false,
            })
        };
        let core = start().await.unwrap();
        core.update_settings(&json!({"video":{"remuxToMp4":true},"antivirus":{"enabled":false}}))
            .unwrap();
        fs::write(tmp.path().join("whole.ts"), b"12345678").unwrap();
        fs::write(tmp.path().join("half.ts"), b"1234").unwrap();
        fs::write(tmp.path().join("other.zip"), b"12345678").unwrap();
        for name in ["whole.ts", "half.ts", "other.zip"] {
            core.insert_items(vec![DownloadItem {
                id: name.into(),
                file_name: name.into(),
                url: "https://example.org/media".into(),
                save_dir: tmp.path().into(),
                status: Status::Processing,
                size: Some(8),
                downloaded: 8,
                ..Default::default()
            }])
            .unwrap();
        }
        core.shutdown().await;
        drop(core);
        let core = start().await.unwrap();
        let status = |id: &str| core.item(id).unwrap().status;
        assert_eq!(status("whole.ts"), Status::Completed);
        assert!(core.item("whole.ts").unwrap().finished_at.is_some());
        assert_eq!(status("half.ts"), Status::Paused);
        assert_eq!(status("other.zip"), Status::Paused);
        core.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn completion_with_local_media() {
        if ["ffmpeg", "ffprobe"].iter().any(|tool| {
            std::process::Command::new(tool)
                .arg("-version")
                .output()
                .is_err()
        }) {
            eprintln!("Skipping media integration test without FFmpeg and FFprobe");
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let core = Core::start(CoreOptions {
            data_dir: tmp.path().join("data"),
            ipc: false,
            clipboard: false,
        })
        .await
        .unwrap();
        for (name, remove, success) in [
            ("one.ts", true, true),
            ("two.mkv", false, true),
            ("collision.mkv", true, false),
            ("invalid.ts", true, false),
        ] {
            core.update_settings(&json!({"video":{"remuxToMp4":true,"removeAfterRemux":remove},"antivirus":{"enabled":false}})).unwrap();
            let path = tmp.path().join(name);
            let mp4 = path.with_extension("mp4");
            if name == "collision.mkv" {
                fs::write(&mp4, b"existing").unwrap();
            }
            if name == "invalid.ts" {
                fs::write(&path, b"not a video").unwrap();
            } else {
                let mut cmd = Command::new("ffmpeg");
                cmd.args([
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "color=black:size=64x64:rate=25",
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=frequency=440",
                    "-t",
                    "1",
                    "-c:v",
                    "mpeg2video",
                    "-c:a",
                    "aac",
                ])
                .arg(&path);
                run(cmd).await.unwrap();
            }
            let size = path.metadata().unwrap().len();
            core.insert_items(vec![DownloadItem {
                id: name.into(),
                file_name: name.into(),
                url: "https://example.org/media".into(),
                save_dir: tmp.path().into(),
                ..Default::default()
            }])
            .unwrap();
            core.handle_outcome(JobOutcome {
                id: name.into(),
                serial: 1,
                result: JobResult::Completed {
                    path: path.clone(),
                    size,
                },
            })
            .await;
            let item = core.item(name).unwrap();
            assert_eq!(item.status, Status::Completed);
            assert_eq!(
                item.path(),
                if success { mp4.clone() } else { path.clone() }
            );
            assert_eq!(item.size, Some(item.path().metadata().unwrap().len()));
            assert_eq!(path.exists(), !success || !remove);
            if name == "collision.mkv" {
                assert_eq!(fs::read(&mp4).unwrap(), b"existing");
            }
            if name == "invalid.ts" {
                assert!(!mp4.exists());
            }
        }
        core.shutdown().await;
    }
}
