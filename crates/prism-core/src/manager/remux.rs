//! Optional lossless post-processing of completed downloads (#437).
use super::{Core, ItemKind, Status};
use crate::db::Db;
use crate::events::CoreEvent;
use crate::model::Progress;
use crate::settings::Video;
use anyhow::{Context, Result, bail, ensure};
use prism_engine::toolhost;
use serde::Deserialize;
use std::{
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
    process::{ExitStatus, Stdio},
    sync::atomic::Ordering,
    time::Duration,
};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::{Child, Command};
use tokio_util::sync::CancellationToken;

/// Title of the [`CoreEvent::Notify`] when no MP4 was made; its text is the file's name.
pub const MP4_SKIPPED: &str = "MP4 skipped. Original kept";
/// The same when the disk hasn't room for both files.
pub const MP4_NO_SPACE: &str = "Not enough space for an MP4. Original kept";
/// Title of the [`CoreEvent::Notify`] when the original stayed next to its MP4.
pub const ORIGINAL_STAYED: &str = "MP4 saved. Could not remove original";

/// Where the MP4s being made are noted, before they exist (a JSON list of paths). After a crash
/// only these are removed: a file that merely looks like one of ours may be anyone's.
const UNFINISHED: &str = "unfinished-mp4";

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

/// The most an answer of ffprobe may have.
const MAX_ANSWER: u64 = 8 << 20;

/// A running tool: a program, or the one inside the app (iPhone).
enum Running {
    Program(Box<Child>),
    InApp(toolhost::InAppRun),
}

type Output = Box<dyn AsyncRead + Send + Unpin>;

impl Running {
    /// The tool, its output and its errors.
    fn start(tool: &Path, args: &[&OsStr]) -> Result<(Running, Output, Output)> {
        if toolhost::is_in_app(tool) {
            let args = args.iter().map(|a| a.to_string_lossy().into_owned());
            let mut run = toolhost::InAppRun::start(tool, args.collect())?;
            let out = Box::new(run.stdout.take().context("no output")?);
            let err = Box::new(run.stderr.take().context("no errors")?);
            return Ok((Running::InApp(run), out, err));
        }
        let mut command = Command::new(tool);
        #[cfg(windows)]
        command.creation_flags(0x08000000);
        // From the AppImage: with the system's libraries, not the AppImage's (#343).
        prism_engine::util::use_system_env_async(&mut command);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = command.spawn()?;
        let out = Box::new(child.stdout.take().context("no output")?);
        let err = Box::new(child.stderr.take().context("no errors")?);
        Ok((Running::Program(Box::new(child)), out, err))
    }

    async fn wait(&mut self) -> std::io::Result<ExitStatus> {
        match self {
            Running::Program(child) => child.wait().await,
            Running::InApp(run) => run.wait().await,
        }
    }

    /// Ends it. After that it holds no file (one inside the app is given a moment).
    async fn stop(&mut self) {
        match self {
            Running::Program(child) => {
                let _ = child.kill().await;
            }
            Running::InApp(run) => run.stop().await,
        }
    }
}

/// Runs a media tool to its end and returns what it wrote. Stopped by `cancel`, by the first
/// thing it has to complain about, and after an hour.
async fn run(tool: &Path, args: &[&OsStr], cancel: &CancellationToken) -> Result<Vec<u8>> {
    let (mut tool, out, mut err) = Running::start(tool, args)?;
    let mut answer = Vec::new();
    let work = async {
        let quiet = async {
            match err.read(&mut [0; 512]).await {
                Ok(0) => Ok(()),
                _ => bail!("media tool reported an error"),
            }
        };
        let read = async {
            let n = out.take(MAX_ANSWER + 1).read_to_end(&mut answer).await?;
            ensure!(n as u64 <= MAX_ANSWER, "media tool said too much");
            anyhow::Ok(())
        };
        tokio::try_join!(quiet, read)?;
        ensure!(tool.wait().await?.success(), "media tool failed");
        anyhow::Ok(())
    };
    let end = tokio::select! {
        r = tokio::time::timeout(Duration::from_secs(3600), work) => {
            r.unwrap_or_else(|_| Err(anyhow::anyhow!("media tool took too long")))
        }
        _ = cancel.cancelled() => Err(anyhow::anyhow!("stopped")),
    };
    if let Err(e) = end {
        tool.stop().await;
        return Err(e);
    }
    Ok(answer)
}

// Force the demuxer: a renamed playlist must never cause external fetches.
async fn tracks(
    probe: &Path,
    path: &Path,
    format: &str,
    cancel: &CancellationToken,
) -> Result<Vec<Track>> {
    let mut args = [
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
    ]
    .map(OsStr::new)
    .to_vec();
    args.push(path.as_os_str());
    let data: Probe = serde_json::from_slice(&run(probe, &args, cancel).await?)?;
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

/// Space an MP4 of a file of `size` bytes needs: the pictures and the sound stay as they are,
/// what is around them can take a little more.
fn space_for(size: u64) -> u64 {
    size + size / 50 + (4 << 20)
}

/// The MP4s noted as unfinished.
fn noted(db: &Db) -> Vec<PathBuf> {
    let saved = db.get_setting(UNFINISHED).ok().flatten();
    saved
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn note(db: &Db, list: &[PathBuf]) -> Result<()> {
    db.set_setting(UNFINISHED, &serde_json::to_string(list)?)?;
    Ok(())
}

/// Whether the name is one [`Unfinished`] gives.
fn is_ours(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_prefix(".prism-")?.strip_suffix(".mp4"))
        .is_some_and(|id| uuid::Uuid::try_parse(id).is_ok())
}

/// Removes the MP4s Prism was making when it was killed. One on a disk that isn't there now
/// stays noted.
pub(super) fn remove_unfinished(db: &Db) {
    let list = noted(db);
    if list.is_empty() {
        return;
    }
    let mut left = list.clone();
    left.retain(|path| {
        let ours = is_ours(path);
        if ours && path.symlink_metadata().is_ok_and(|m| m.is_file()) {
            match fs::remove_file(path) {
                Ok(()) => tracing::info!("removed an MP4 that wasn't finished"),
                Err(e) => tracing::warn!("an unfinished MP4 stays: {e}"),
            }
        }
        let away = !path.parent().is_some_and(Path::is_dir);
        ours && (away || path.symlink_metadata().is_ok())
    });
    if left != list
        && let Err(e) = note(db, &left)
    {
        tracing::warn!("unfinished MP4s: {e:#}");
    }
}

/// The MP4 being made, under a name of its own until it is whole. Removed unless it was moved to
/// its real name.
struct Unfinished {
    core: Core,
    path: PathBuf,
}

impl Unfinished {
    fn new(core: &Core, dir: &Path) -> Result<Self> {
        let path = dir.join(format!(".prism-{}.mp4", uuid::Uuid::new_v4().simple()));
        // Noted for good before it is there.
        let mut list = noted(&core.0.db);
        list.push(path.clone());
        note(&core.0.db, &list)?;
        core.0.db.checkpoint();
        let core = core.clone();
        let one = Unfinished { core, path };
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&one.path)?;
        Ok(one)
    }
}

impl Drop for Unfinished {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
        if self.path.symlink_metadata().is_ok() {
            // Someone looks at it just now. Still noted: the next start tries again too.
            let left = super::remove::Left::new(&self.path);
            self.core.remove_again(vec![left]);
            return;
        }
        let mut list = noted(&self.core.0.db);
        list.retain(|p| *p != self.path);
        if let Err(e) = note(&self.core.0.db, &list) {
            tracing::warn!("unfinished MP4s: {e:#}");
        }
    }
}

/// Why there is no MP4.
#[derive(Debug)]
struct NoSpace;

impl std::fmt::Display for NoSpace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("not enough space")
    }
}

impl std::error::Error for NoSpace {}

/// The title of the message about it.
fn why_not(e: &anyhow::Error) -> &'static str {
    if e.is::<NoSpace>() {
        MP4_NO_SPACE
    } else {
        MP4_SKIPPED
    }
}

fn check_space(dir: &Path, needed: u64) -> Result<()> {
    match crate::platform::available_space(dir) {
        Some(free) if free < needed => Err(NoSpace.into()),
        _ => Ok(()),
    }
}

/// `show` is told how much is done (0–1) while the MP4 is written.
async fn prepare(
    core: &Core,
    input: &Path,
    size: u64,
    format: &str,
    cancel: &CancellationToken,
    show: &(dyn Fn(f64) + Send + Sync),
) -> Result<Unfinished> {
    let parent = input.parent().context("missing folder")?;
    ensure!(
        !input.with_extension("mp4").try_exists()?,
        "MP4 already exists"
    );
    check_space(parent, space_for(size))?;
    let tools = tokio::select! {
        tools = core.0.video.tool_status() => tools,
        _ = cancel.cancelled() => bail!("stopped"),
    };
    let ffmpeg = tools.ffmpeg.path.context("FFmpeg is unavailable")?;
    let probe = tools.ffprobe.path.context("FFprobe is unavailable")?;
    let original = tracks(&probe, input, format, cancel).await?;
    let temp = Unfinished::new(core, parent)?;
    let made = || temp.path.metadata().map_or(0, |m| m.len());
    let mut args = [
        "-nostdin",
        "-v",
        "error",
        "-xerror",
        "-protocol_whitelist",
        "file",
        "-f",
        format,
        "-i",
    ]
    .map(OsStr::new)
    .to_vec();
    args.push(input.as_os_str());
    args.extend(["-map", "0", "-c", "copy", "-f", "mp4", "-y"].map(OsStr::new));
    args.push(temp.path.as_os_str());
    let watch = async {
        loop {
            show((made() as f64 / size as f64).min(0.99));
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    };
    let copied = tokio::select! {
        r = run(&ffmpeg, &args, cancel) => r,
        () = watch => unreachable!("it has no end"),
    };
    if let Err(e) = copied {
        // Others may have filled the disk meanwhile.
        if !cancel.is_cancelled() {
            check_space(parent, space_for(size).saturating_sub(made()).min(16 << 20))?;
        }
        return Err(e);
    }
    ensure!(
        tracks(&probe, &temp.path, "mov", cancel).await? == original,
        "track or packet count changed"
    );
    Ok(temp)
}

/// A download whose MP4 is being made, or waits for another one to be ready. Gone from the list
/// with this.
struct Converting<'a> {
    core: &'a Core,
    id: &'a str,
}

impl Drop for Converting<'_> {
    fn drop(&mut self) {
        self.core.0.state.lock().converting.remove(self.id);
    }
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
        let cancel = CancellationToken::new();
        {
            let mut st = self.0.state.lock();
            if self.0.closing.load(Ordering::Acquire) {
                return None;
            }
            st.converting.insert(id.to_string(), cancel.clone());
        }
        let _converting = Converting { core: self, id };
        // Bound disk traffic when several downloads finish together.
        static SLOT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
        let _permit = tokio::select! {
            permit = SLOT.acquire() => permit.ok()?,
            _ = cancel.cancelled() => return None,
        };
        if self.item(id)?.trashed || !unchanged(path, &before) {
            return None;
        }
        let show = |done| self.show_converted(id, done);
        let temp = match prepare(self, path, size, format, &cancel, &show).await {
            Ok(t) => t,
            // Paused, deleted, or the app closes: the original is what was downloaded.
            Err(_) if cancel.is_cancelled() => return None,
            Err(e) => {
                return self.no_mp4(id, why_not(&e), &item.file_name, &e);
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
        let put = || -> Result<fs::Metadata> {
            let verified = temp.path.symlink_metadata()?;
            ensure!(verified.is_file() && verified.len() > 0, "empty MP4");
            fs::OpenOptions::new()
                .write(true)
                .open(&temp.path)?
                .sync_all()?;
            // ffprobe counted its pieces, but nobody looked into them.
            prism_engine::nothing_lost(&temp.path).map_err(|_| NoSpace)?;
            ensure!(
                prism_engine::rename_no_replace(&temp.path, &output)?,
                "MP4 already exists"
            );
            Ok(verified)
        };
        let verified = match tokio::task::block_in_place(put) {
            Ok(v) => v,
            Err(e) => return self.no_mp4(id, why_not(&e), &item.file_name, &e),
        };
        Some(Remux {
            delete_requested: video.remove_after_remux,
            path: output,
            size: verified.len(),
            source: path.to_owned(),
            before,
            verified,
        })
    }

    fn no_mp4(&self, id: &str, title: &str, name: &str, why: &anyhow::Error) -> Option<Remux> {
        tracing::warn!("Keeping original for {id}: {why:#}");
        self.emit(CoreEvent::Notify {
            title: title.into(),
            body: name.into(),
        });
        None
    }

    /// The download is "Processing"; `done` (0–1) is how far its MP4 is.
    fn show_converted(&self, id: &str, done: f64) {
        // Sent while the state is locked, as in `progress_tick`: never after its end.
        let st = self.0.state.lock();
        let item = st.items.get(id);
        let Some(i) = item.filter(|i| i.status == Status::Processing && !i.trashed) else {
            return;
        };
        self.emit(CoreEvent::Progress(vec![Progress {
            id: id.into(),
            status: i.status,
            downloaded: i.downloaded,
            size: i.size,
            speed: 0,
            eta_secs: None,
            connections: 0,
            detail: None,
            next_try_at: None,
            fraction: Some(done),
        }]));
    }

    /// Stops making these downloads into MP4s: they stay as they were downloaded. Returns the
    /// ones it was so with.
    pub(super) fn stop_converting(&self, ids: Option<&[String]>) -> Vec<String> {
        let st = self.0.state.lock();
        let mut stopped = Vec::new();
        for (id, cancel) in &st.converting {
            if ids.is_none_or(|ids| ids.contains(id)) {
                cancel.cancel();
                stopped.push(id.clone());
            }
        }
        stopped
    }

    /// Waits until the MP4s of these downloads aren't being made any more: their files are let go.
    pub(super) async fn converting_ended(&self, ids: &[String]) {
        for _ in 0..600 {
            if !ids
                .iter()
                .any(|id| self.0.state.lock().converting.contains_key(id))
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    pub(super) fn cleanup_remux(&self, id: &str, result: &Remux) {
        // No older row of it may be written after this one.
        let _order = self.0.saving.lock();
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
                .any(|i| i.id != id && prism_engine::same_place(&i.path(), &result.source))
        {
            return;
        }
        // Never delete the source unless the new path was durably recorded.
        let removed = self.0.db.upsert_download(item).is_ok() && result.remove_original().is_ok();
        drop(st);
        if !removed {
            self.emit(CoreEvent::Notify {
                title: ORIGINAL_STAYED.into(),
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
        // Whole as well, and no MP4 is made of it: finished in a moment, as after any crash.
        for _ in 0..500 {
            if status("other.zip") == Status::Completed {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(status("other.zip"), Status::Completed);
        core.shutdown().await;
    }

    /// Only what was noted is removed after a crash, and only under a name Prism gives.
    #[test]
    fn a_left_mp4_is_removed_only_when_it_is_ours() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Db::open(&tmp.path().join("prism.db")).unwrap();
        let file = |name: &str| {
            let path = tmp.path().join(name);
            fs::write(&path, b"x").unwrap();
            path
        };
        let id = || uuid::Uuid::new_v4().simple().to_string();
        let ours = file(&format!(".prism-{}.mp4", id()));
        let not_noted = file(&format!(".prism-{}.mp4", id()));
        let other = file("holiday.mp4");
        let away = tmp
            .path()
            .join("unplugged")
            .join(format!(".prism-{}.mp4", id()));
        note(&db, &[ours.clone(), other.clone(), away.clone()]).unwrap();
        remove_unfinished(&db);
        assert!(!ours.exists() && not_noted.exists() && other.exists());
        assert_eq!(noted(&db), [away]);
        // What is written there can't be anything else than a list of paths.
        db.set_setting(UNFINISHED, "{").unwrap();
        remove_unfinished(&db);
        assert!(not_noted.exists());
    }

    /// A file larger than the free space: said so, before any tool is started.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn without_room_for_an_mp4_the_original_stays() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("huge.ts");
        let file = fs::File::create(&path).unwrap();
        #[cfg(windows)]
        let _ = std::process::Command::new("fsutil")
            .args(["sparse", "setflag"])
            .arg(&path)
            .output();
        let size = crate::platform::available_space(tmp.path()).unwrap() + (1 << 30);
        if file.set_len(size).is_err() {
            eprintln!("Skipping: no sparse files here");
            return;
        }
        drop(file);
        let core = Core::start(CoreOptions {
            data_dir: tmp.path().join("data"),
            ipc: false,
            clipboard: false,
        })
        .await
        .unwrap();
        core.update_settings(&json!({"video":{"remuxToMp4":true},"antivirus":{"enabled":false}}))
            .unwrap();
        core.insert_items(vec![DownloadItem {
            id: "huge".into(),
            file_name: "huge.ts".into(),
            url: "https://example.org/huge.ts".into(),
            save_dir: tmp.path().into(),
            ..Default::default()
        }])
        .unwrap();
        let mut events = core.subscribe();
        core.handle_outcome(JobOutcome {
            id: "huge".into(),
            serial: 1,
            result: JobResult::Completed {
                path: path.clone(),
                size,
            },
        })
        .await;
        let mut told = Vec::new();
        while let Ok(e) = events.try_recv() {
            if let CoreEvent::Notify { title, body } = e {
                told.push((title, body));
            }
        }
        assert_eq!(told, [(MP4_NO_SPACE.to_string(), "huge.ts".to_string())]);
        assert_eq!(core.item("huge").unwrap().status, Status::Completed);
        assert_eq!(path.metadata().unwrap().len(), size);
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
                let mut args = [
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
                ]
                .map(OsStr::new)
                .to_vec();
                args.push(path.as_os_str());
                let never = CancellationToken::new();
                run(Path::new("ffmpeg"), &args, &never).await.unwrap();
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
