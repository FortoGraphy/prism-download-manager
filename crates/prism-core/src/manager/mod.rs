//! The download manager: owns every item, runs jobs, enforces queues and schedules,
//! persists state and publishes [`CoreEvent`]s.
//!
//! Concurrency model: one `parking_lot::Mutex<State>` protects all mutable state and
//! is never held across an `.await`. Jobs run as independent tokio tasks and report
//! back through an outcome channel; a few periodic tasks drive progress events
//! (250 ms), resume checkpoints (2 s) and queue/schedule evaluation (1 s).

mod address_refresh;
mod capture;
mod control;
mod extract;
mod grab;
mod jobs;
mod peek;
mod queues;
mod received;
mod remux;
mod watch;

pub(crate) use capture::wildcard;
pub use capture::{
    BatchDecision, CaptureDecision, NewItem, ONE_AT_A_TIME_QUEUE, StartMode, VideoDecision,
    VideoEntry,
};
pub use extract::{
    ArchiveNote, ArchiveState, ExtractOutcome, archive_note, is_extractable, open_choice,
    opens_when_finished,
};
pub use jobs::ItemDetails;
pub(crate) use jobs::{engine_config, http_preference, proxy_for};
pub use peek::{PeekProblem, ZipFile};

use crate::categories;
use crate::db::Db;
use crate::events::*;
use crate::model::*;
use crate::paths;
use crate::settings::Settings;
use anyhow::{Context, Result, anyhow};
use jobs::{Job, JobOutcome};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, mpsc};

/// Number of speed samples kept per item for the details graph (1 sample / 500 ms).
const SPEED_HISTORY: usize = 240;

pub struct CoreOptions {
    pub data_dir: PathBuf,
    /// Start the browser IPC server (disabled in tests).
    pub ipc: bool,
    pub clipboard: bool,
}

impl Default for CoreOptions {
    fn default() -> Self {
        Self {
            data_dir: paths::data_dir(),
            ipc: true,
            clipboard: true,
        }
    }
}

/// Everything the UI needs on startup.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Bootstrap {
    pub version: String,
    pub items: Vec<DownloadItem>,
    pub categories: Vec<Category>,
    pub queues: Vec<Queue>,
    pub settings: Settings,
    pub grabber_projects: Vec<GrabberProject>,
    pub data_dir: PathBuf,
    pub captures: Vec<CaptureInfo>,
}

/// Fields the user may edit on an existing item (Properties dialog).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ItemPatch {
    pub file_name: Option<String>,
    pub save_dir: Option<PathBuf>,
    pub description: Option<String>,
    pub category: Option<String>,
    /// `Some(None)` removes the item from its queue.
    pub queue_id: Option<Option<String>>,
    /// New address ("Refresh download address").
    pub url: Option<String>,
    pub connections: Option<u8>,
    pub speed_limit: Option<u64>,
    pub checksum: Option<Option<String>>,
    pub username: Option<String>,
    pub password: Option<String>,
}

pub(crate) struct State {
    address_refresh: Option<address_refresh::Session>,
    pub settings: Settings,
    pub items: HashMap<String, DownloadItem>,
    pub categories: Vec<Category>,
    pub queues: Vec<Queue>,
    pub jobs: HashMap<String, Job>,
    /// Items whose job is being made (see [`Core::start_item`]).
    pub starting: HashSet<String>,
    /// The numbers of finished jobs whose files were deleted before their end was told.
    pub dropped: HashSet<u64>,
    pub captures: HashMap<String, capture::PendingCapture>,
    /// Captures confirmed before their server answered.
    pub confirmed: HashMap<String, capture::Confirmed>,
    pub batches: HashMap<String, BatchInfo>,
    pub videos: HashMap<String, VideoCapture>,
    /// Recent yt-dlp probes by page URL (the in-page menu probes, then picks a format).
    pub video_probes: HashMap<String, (std::time::Instant, serde_json::Value)>,
    pub grabbers: HashMap<String, crate::grabber::CancelFlag>,
    pub speed_history: HashMap<String, VecDeque<u64>>,
    /// The speed shown for each running item (see [`ShownSpeed`]).
    pub shown_speed: HashMap<String, ShownSpeed>,
    /// Items whose row must be persisted at the next checkpoint.
    pub dirty: HashSet<String>,
    /// Queues that were running in the previous tick (to detect "queue finished").
    pub queue_was_busy: HashSet<String>,
    pub last_schedule_tick: chrono::NaiveDateTime,
}

pub(crate) struct Inner {
    pub db: Db,
    pub state: Mutex<State>,
    pub events: broadcast::Sender<CoreEvent>,
    pub engine: prism_engine::Engine,
    pub video: prism_video::VideoService,
    pub torrent: tokio::sync::OnceCell<prism_torrent::TorrentEngine>,
    pub queue_limiters: Mutex<HashMap<String, Arc<prism_engine::RateLimiter>>>,
    /// Held while queue admission counts free slots and starts items (see `admit`).
    pub admission: Mutex<()>,
    pub outcomes: mpsc::UnboundedSender<JobOutcome>,
    pub data_dir: PathBuf,
    pub ipc: Mutex<Option<crate::ipc::IpcServer>>,
    pub clipboard: Mutex<Option<crate::clipboard::ClipboardMonitor>>,
    /// Power requests of a test, instead of the operating system.
    #[cfg(test)]
    pub power_requests: Mutex<Vec<crate::platform::PowerAction>>,
    pub post_action_cancel: Mutex<Option<tokio_util::sync::CancellationToken>>,
    /// What happens once every download is done (#467); see `queues.rs`.
    pub when_done: Mutex<queues::WhenDone>,
    /// Last time the browser extension talked to us (ms since epoch, 0 = never).
    pub ext_seen: std::sync::atomic::AtomicI64,
    /// ffmpeg resolved by the video service (managed or system), for the engine's remuxer.
    pub ffmpeg_path: Mutex<Option<PathBuf>>,
    /// When a failed video last made Prism look for a newer yt-dlp.
    pub ytdlp_checked: Mutex<Option<std::time::Instant>>,
    /// One `probe_video` per page at a time: a second request waits for the first's result.
    pub probe_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// Version the browser extension reported in its last hello, and how the browser installed
    /// it (`management.getSelf().installType`, sent since 1.0.7); kept across restarts in
    /// `extension-version` (version, then install type on a second line).
    pub ext_version: Mutex<Option<String>>,
    pub ext_install_type: Mutex<Option<String>>,
    /// The Tools' jobs (convert, make smaller, ZIP).
    pub media: crate::media::MediaJobs,
}

/// Cheap, cloneable handle to the application core.
#[derive(Clone)]
pub struct Core(pub(crate) Arc<Inner>);

impl Core {
    /// Open storage, restore state and start background services.
    pub async fn start(opts: CoreOptions) -> Result<Self> {
        crate::rt::init();
        std::fs::create_dir_all(&opts.data_dir).context("create data dir")?;
        std::fs::create_dir_all(opts.data_dir.join("logs")).ok();
        let db = Db::open(&opts.data_dir.join("prism.db")).context("open database")?;
        restrict_permissions(&opts.data_dir);

        let mut settings: Settings = db
            .get_setting("settings")?
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        // A limit left on when Prism closed doesn't slow down the next start (#478).
        if settings.downloads.limiter_off_on_start && settings.downloads.speed_limiter_enabled {
            settings.downloads.speed_limiter_enabled = false;
            db.set_setting("settings", &serde_json::to_string(&settings)?)?;
        }

        let mut categories = db.categories()?;
        if categories.is_empty() {
            for c in categories::builtin_categories() {
                db.upsert_category(&c)?;
            }
            categories = db.categories()?;
        }
        let mut queues = db.queues()?;
        if queues.is_empty() {
            let main = Queue {
                id: "main".into(),
                name: "Main queue".into(),
                max_concurrent: 3,
                builtin: true,
                ..Default::default()
            };
            db.upsert_queue(&main)?;
            queues = vec![main];
        }

        let mut items: HashMap<String, DownloadItem> = HashMap::new();
        // What was running when the app died, to start again with "Continue downloads" (#213).
        let mut interrupted: Vec<(String, bool)> = Vec::new();
        for mut item in db.downloads()? {
            // Anything that was running when the app died is resumable from its checkpoint.
            if item.status.is_active() || item.status == Status::Queued {
                if !item.trashed {
                    interrupted.push((item.id.clone(), item.status == Status::Queued));
                }
                item.status = Status::Paused;
                // Closed while a whole file was being made into an MP4 (#437): it is finished,
                // there is nothing to download again.
                if !settings.antivirus.enabled && remux::was_cut_short(&item, &settings.video) {
                    interrupted.retain(|(id, _)| *id != item.id);
                    item.status = Status::Completed;
                    item.finished_at = Some(now_ms());
                }
                db.upsert_download(&item)?;
            }
            if extract::interrupted(&mut item) {
                db.upsert_download(&item)?;
            }
            items.insert(item.id.clone(), item);
        }

        let engine = prism_engine::Engine::new(jobs::engine_config(&settings));
        let video = prism_video::VideoService::new(
            opts.data_dir.join("tools"),
            jobs::video_options(&settings),
        );
        let (outcome_tx, outcome_rx) = mpsc::unbounded_channel();
        let (events, _) = broadcast::channel(1024);
        let ext_seen =
            std::fs::read_to_string(opts.data_dir.join("extension-version")).unwrap_or_default();
        let mut ext_seen = ext_seen
            .lines()
            .map(|l| Some(l.trim().to_string()).filter(|l| !l.is_empty()));
        let (ext_version, ext_install_type) =
            (ext_seen.next().flatten(), ext_seen.next().flatten());

        let state = State {
            address_refresh: None,
            settings,
            items,
            categories,
            queues,
            jobs: HashMap::new(),
            captures: HashMap::new(),
            confirmed: HashMap::new(),
            batches: HashMap::new(),
            videos: HashMap::new(),
            video_probes: HashMap::new(),
            grabbers: HashMap::new(),
            speed_history: HashMap::new(),
            shown_speed: HashMap::new(),
            dirty: HashSet::new(),
            queue_was_busy: HashSet::new(),
            starting: HashSet::new(),
            dropped: HashSet::new(),
            last_schedule_tick: chrono::Local::now().naive_local(),
        };
        let core = Core(Arc::new(Inner {
            db,
            state: Mutex::new(state),
            events,
            engine,
            video,
            torrent: tokio::sync::OnceCell::new(),
            queue_limiters: Mutex::new(HashMap::new()),
            admission: Mutex::new(()),
            outcomes: outcome_tx,
            data_dir: opts.data_dir.clone(),
            ipc: Mutex::new(None),
            clipboard: Mutex::new(None),
            #[cfg(test)]
            power_requests: Mutex::new(Vec::new()),
            post_action_cancel: Mutex::new(None),
            when_done: Default::default(),
            ext_seen: std::sync::atomic::AtomicI64::new(
                std::fs::read_to_string(opts.data_dir.join("extension-seen"))
                    .ok()
                    .and_then(|t| t.trim().parse().ok())
                    .unwrap_or(0),
            ),
            ffmpeg_path: Mutex::new(None),
            ytdlp_checked: Mutex::new(None),
            probe_locks: Mutex::new(HashMap::new()),
            ext_version: Mutex::new(ext_version),
            ext_install_type: Mutex::new(ext_install_type),
            media: Default::default(),
        }));
        core.apply_runtime_settings();
        core.spawn_background(outcome_rx);

        if opts.ipc {
            let handler: Arc<dyn crate::ipc::IpcHandler> = Arc::new(core.clone());
            match crate::ipc::IpcServer::start(
                handler,
                &opts.data_dir.join("ipc.json"),
                crate::APP_VERSION,
            )
            .await
            {
                Ok(server) => *core.0.ipc.lock() = Some(server),
                Err(e) => tracing::error!("browser IPC unavailable: {e}"),
            }
        }
        if opts.clipboard {
            core.start_clipboard_monitor();
        }
        core.start_torrent_watch();
        // Torrents that were active need the session; start it lazily in the background.
        if core
            .0
            .state
            .lock()
            .items
            .values()
            .any(|i| i.kind == ItemKind::Torrent && !i.trashed)
        {
            let c = core.clone();
            tokio::spawn(async move {
                if let Err(e) = c.torrent_engine().await {
                    tracing::warn!("torrent session failed to start: {e:#}");
                }
            });
        }
        // After an in-app update: continue what was running before the restart.
        core.resume_after_restart();
        // Closed with downloads running and "Continue downloads when Prism starts" on (#213).
        if core.settings().downloads.continue_on_start {
            core.continue_items(interrupted);
        }
        // HLS/DASH need ffmpeg to join video and audio: find it now, not only after an update.
        let c = core.clone();
        tokio::spawn(async move { c.sync_ffmpeg_path().await });
        let c = core.clone();
        tokio::spawn(async move { c.remove_deleted_files().await });
        // "Remove finished downloads from the list after…" (#224): a minute after start (the
        // window and the list come first), then every hour. Changing the setting runs it at once.
        let weak = Arc::downgrade(&core.0);
        tokio::spawn(async move {
            let mut wait = Duration::from_secs(60);
            loop {
                tokio::time::sleep(wait).await;
                let Some(inner) = weak.upgrade() else { break };
                Core(inner).remove_old_finished().await;
                wait = Duration::from_secs(3600);
            }
        });
        Ok(core)
    }

    pub fn subscribe(&self) -> broadcast::Receiver<CoreEvent> {
        self.0.events.subscribe()
    }

    pub(crate) fn emit(&self, event: CoreEvent) {
        let _ = self.0.events.send(event);
    }

    /// The "Download complete" sound for something the shell finished by itself: a Prism Send
    /// transfer. Off when that sound is off.
    pub fn sound_complete(&self) {
        let s = self.settings().sounds;
        if s.enabled && s.on_complete {
            self.emit(CoreEvent::PlaySound {
                kind: "complete".into(),
            });
        }
    }

    pub fn data_dir(&self) -> &Path {
        &self.0.data_dir
    }

    /// When the browser extension last contacted the app (ms since epoch).
    pub fn extension_last_seen(&self) -> Option<i64> {
        let v = self.0.ext_seen.load(std::sync::atomic::Ordering::Relaxed);
        (v > 0).then_some(v)
    }

    /// Version of the browser extension that last said hello.
    pub fn extension_version(&self) -> Option<String> {
        self.0.ext_version.lock().clone()
    }

    /// How the browser installed the extension that last said hello: "development" (loaded
    /// unpacked), "normal" (from a store), "admin" (by policy)... `None` before 1.0.7.
    pub fn extension_install_type(&self) -> Option<String> {
        self.0.ext_install_type.lock().clone()
    }

    /// The browser runs an extension older than the one this app ships: browsers don't reload
    /// an unpacked extension's files by themselves after an update. One installed from a store
    /// or by policy is updated by the browser (and may well lag behind the app for a while).
    pub fn extension_outdated(&self) -> bool {
        let managed = matches!(
            self.extension_install_type().as_deref(),
            Some("normal" | "admin")
        );
        !managed
            && self
                .extension_version()
                .is_some_and(|v| capture::version_older(&v, crate::APP_VERSION))
    }

    pub fn ipc_port(&self) -> Option<u16> {
        self.0.ipc.lock().as_ref().map(|s| s.info.port)
    }

    pub fn bootstrap(&self) -> Bootstrap {
        let st = self.0.state.lock();
        let mut items: Vec<DownloadItem> = st.items.values().cloned().collect();
        items.sort_by_key(|i| i.added_at);
        Bootstrap {
            version: crate::APP_VERSION.into(),
            items,
            categories: st.categories.clone(),
            queues: st.queues.clone(),
            settings: st.settings.clone(),
            grabber_projects: self.0.db.grabber_projects().unwrap_or_default(),
            data_dir: self.0.data_dir.clone(),
            captures: st.captures.values().map(|c| c.info.clone()).collect(),
        }
    }

    pub fn settings(&self) -> Settings {
        self.0.state.lock().settings.clone()
    }

    /// The proxy Settings › Proxy names for a request to `url` made outside the download
    /// engine (the in-app updater, #381), as one URL with its user name and password inside.
    /// `None` = no proxy of Prism's own: the system's, or none, or a host on the bypass list.
    pub fn proxy_url_for(&self, url: &str) -> Option<String> {
        jobs::explicit_proxy_url(&self.settings(), &url::Url::parse(url).ok()?)
    }

    /// Number of running jobs.
    pub fn active_count(&self) -> usize {
        self.0.state.lock().jobs.len()
    }

    pub fn item(&self, id: &str) -> Option<DownloadItem> {
        self.0.state.lock().items.get(id).cloned()
    }

    // ----- settings -----------------------------------------------------------------------

    pub fn update_settings(&self, patch: &serde_json::Value) -> Result<Settings> {
        let settings = {
            let mut st = self.0.state.lock();
            let mut s = st.settings.clone();
            s.apply_patch(patch).context("invalid settings")?;
            st.settings = s.clone();
            s
        };
        self.0
            .db
            .set_setting("settings", &serde_json::to_string(&settings)?)?;
        self.apply_runtime_settings();
        self.emit(CoreEvent::SettingsChanged(Box::new(settings.clone())));
        Ok(settings)
    }

    pub fn replace_settings(&self, settings: Settings) -> Result<Settings> {
        let value = serde_json::to_value(&settings)?;
        self.update_settings(&value)
    }

    /// Push settings that affect running components (limiters, engine, clipboard, video).
    fn apply_runtime_settings(&self) {
        let s = self.settings();
        let global = if s.downloads.speed_limiter_enabled {
            s.downloads.speed_limit
        } else {
            0
        };
        self.0.engine.global_limiter().set_rate(global);
        self.apply_engine_config();
        self.0.video.set_options(jobs::video_options(&s));
        if let Some(t) = self.0.torrent.get() {
            t.set_limits(global, global);
            t.set_extra_trackers(s.connection.extra_trackers());
        }
    }

    pub fn toggle_speed_limiter(&self) -> Result<bool> {
        let on = !self.settings().downloads.speed_limiter_enabled;
        self.update_settings(&serde_json::json!({"downloads": {"speedLimiterEnabled": on}}))?;
        Ok(on)
    }

    // ----- item mutation helpers -------------------------------------------------------------

    /// Mutate an item, persist it and broadcast the change.
    pub(crate) fn with_item<R>(
        &self,
        id: &str,
        f: impl FnOnce(&mut DownloadItem) -> R,
    ) -> Option<R> {
        let (r, item) = {
            let mut st = self.0.state.lock();
            let item = st.items.get_mut(id)?;
            let r = f(item);
            (r, item.clone())
        };
        if let Err(e) = self.0.db.upsert_download(&item) {
            tracing::error!("persist {id}: {e}");
        }
        self.emit(CoreEvent::ItemUpdated(item));
        Some(r)
    }

    pub(crate) fn insert_items(&self, new_items: Vec<DownloadItem>) -> Result<()> {
        if new_items.is_empty() {
            return Ok(());
        }
        self.0.db.upsert_downloads(&new_items)?;
        {
            let mut st = self.0.state.lock();
            for item in &new_items {
                st.items.insert(item.id.clone(), item.clone());
            }
        }
        self.emit(CoreEvent::ItemsAdded(new_items));
        Ok(())
    }

    /// Next free position at the end of a queue.
    pub(crate) fn next_position(&self, queue_id: Option<&str>) -> i64 {
        let st = self.0.state.lock();
        st.items
            .values()
            .filter(|i| i.queue_id.as_deref() == queue_id)
            .map(|i| i.position)
            .max()
            .unwrap_or(0)
            + 1
    }

    /// "Move to folder…" for several downloads at once (#163): finished files move on disk, and
    /// downloads not started yet just get the new folder. Running, partly downloaded and torrent
    /// downloads stay where they are (their partial files and seeding are tied to the folder).
    /// Returns how many moved and how many stayed.
    pub fn move_to_folder(&self, ids: &[String], dir: &Path) -> (usize, usize) {
        let (mut moved, mut kept) = (0, 0);
        for id in ids {
            let Some(item) = self.item(id) else { continue };
            if item.save_dir == dir {
                moved += 1;
                continue;
            }
            let running = self.0.state.lock().jobs.contains_key(id);
            let untouched = item.downloaded == 0 && item.resume.is_none();
            let movable = !running
                && item.kind != ItemKind::Torrent
                && !item.trashed
                && (item.status == Status::Completed || (untouched && !item.status.is_active()));
            if !movable {
                kept += 1;
                continue;
            }
            let patch = ItemPatch {
                save_dir: Some(dir.to_path_buf()),
                ..Default::default()
            };
            match self.update_item(id, patch) {
                Ok(_) => moved += 1,
                Err(e) => {
                    tracing::warn!("move {id} to {}: {e:#}", dir.display());
                    kept += 1;
                }
            }
        }
        (moved, kept)
    }

    pub fn update_item(&self, id: &str, patch: ItemPatch) -> Result<DownloadItem> {
        let _rt = crate::rt::enter();
        let new_url = patch
            .url
            .as_deref()
            .map(url::Url::parse)
            .transpose()
            .map_err(|error| anyhow!("Invalid download address: {error}"))?;
        let running = self.0.state.lock().jobs.contains_key(id);
        if running && (patch.file_name.is_some() || patch.save_dir.is_some()) {
            return Err(anyhow!("Pause the download before renaming or moving it"));
        }
        let current = self.item(id).ok_or_else(|| anyhow!("unknown item"))?;
        // Its files are in the folder next to others (#487), and the session knows them there.
        if current.status != Status::Completed
            && jobs::torrent_flat(&current)
            && patch
                .save_dir
                .as_ref()
                .is_some_and(|d| *d != current.save_dir)
        {
            return Err(anyhow!("A torrent that has started stays in its folder"));
        }
        // Moving/renaming a finished file moves it on disk too.
        if current.status == Status::Completed
            && (patch.file_name.is_some() || patch.save_dir.is_some())
        {
            let from = current.path();
            let to_dir = patch.save_dir.clone().unwrap_or(current.save_dir.clone());
            let to_name = patch.file_name.clone().unwrap_or(current.file_name.clone());
            let to = to_dir.join(sanitize_name(&to_name));
            if jobs::torrent_flat(&current) {
                if to_dir != current.save_dir {
                    move_torrent_files(&current, &to_dir)?;
                }
            } else if from.exists() && from != to {
                std::fs::create_dir_all(&to_dir)?;
                move_file(&from, &to)?;
            }
        }
        let limit = patch.speed_limit;
        let connections = patch.connections;
        let mut state = self.0.state.lock();
        let job = state.jobs.get(id).cloned();
        let updated = {
            let mut item = state
                .items
                .get(id)
                .cloned()
                .ok_or_else(|| anyhow!("unknown item"))?;
            if (job.is_some() || state.starting.contains(id) || item.status.is_active())
                && item.kind == ItemKind::Http
                && let Some(next) = &new_url
            {
                let previous = item.url.parse::<url::Url>().ok();
                let refreshed = item
                    .request
                    .as_ref()
                    .and_then(|req| req.get("strict_resume"))
                    .and_then(|value| value.as_bool())
                    == Some(true);
                if refreshed || previous.is_none_or(|url| url.origin() != next.origin()) {
                    return Err(anyhow!("Pause the download before changing its address"));
                }
            }
            if let Some(v) = patch.file_name {
                item.file_name = sanitize_name(&v);
            }
            if let Some(v) = patch.save_dir {
                item.save_dir = v;
            }
            if let Some(v) = patch.description {
                item.description = v;
            }
            if let Some(v) = patch.category {
                item.category = v;
            }
            if let Some(v) = patch.queue_id {
                item.queue_id = v;
            }
            if let Some(v) = patch.connections {
                item.connections = v.clamp(1, 32);
            }
            if let Some(v) = patch.speed_limit {
                item.speed_limit = v;
            }
            if let Some(v) = patch.checksum {
                item.checksum = v.filter(|s| !s.trim().is_empty());
            }
            if let Some(url) = patch.url {
                item.url = url.clone();
                item.final_url = None;
                jobs::set_request_url(&mut item, &url);
            }
            if patch.username.is_some() || patch.password.is_some() {
                jobs::set_request_auth(
                    &mut item,
                    patch.username.unwrap_or_default(),
                    patch.password.unwrap_or_default(),
                );
            }
            self.0.db.upsert_download(&item)?;
            state.items.insert(id.to_owned(), item.clone());
            item
        };
        drop(state);
        self.emit(CoreEvent::ItemUpdated(updated.clone()));
        // Live adjustments of a running job.
        if let Some(job) = job {
            if let Some(l) = limit {
                job.set_speed_limit(l);
            }
            if let Some(c) = connections {
                job.set_connections(c);
            }
            if let Some(url) = new_url {
                job.change_url(url);
            }
        }
        Ok(updated)
    }

    // ----- start / pause / delete --------------------------------------------------------------

    /// Start items immediately (bypassing queue limits), like IDM's "Resume". With a limit of
    /// downloads at once (Settings › Downloads) those past it wait as queued, and `admit`
    /// starts them as slots free up (#112).
    pub fn start_items(&self, ids: &[String]) {
        let _rt = crate::rt::enter();
        let limit = self.settings().downloads.max_simultaneous as usize;
        for id in ids {
            if limit > 0 && self.running_count() >= limit {
                let wait = self.item(id).is_some_and(|i| {
                    !i.trashed
                        && !i.status.is_active()
                        && !matches!(i.status, Status::Completed | Status::Queued)
                });
                if wait {
                    self.with_item(id, |i| {
                        i.status = Status::Queued;
                        i.error = None;
                    });
                }
                continue;
            }
            if let Err(e) = self.start_item(id) {
                tracing::warn!("start {id}: {e:#}");
                self.with_item(id, |i| {
                    i.status = Status::Failed;
                    i.error = Some(format!("{e:#}"));
                });
            }
        }
    }

    /// Downloads running now (each holds a slot of the limit of downloads at once).
    pub(crate) fn running_count(&self) -> usize {
        let st = self.0.state.lock();
        st.items
            .values()
            .filter(|i| i.status.is_active() || st.jobs.contains_key(&i.id))
            .count()
    }

    pub(crate) fn start_item(&self, id: &str) -> Result<()> {
        let item = {
            let mut st = self.0.state.lock();
            // Two callers at once (a click and the queue) must not make two jobs for one file.
            if st.jobs.contains_key(id) || st.starting.contains(id) {
                return Ok(());
            }
            let item = st
                .items
                .get(id)
                .cloned()
                .ok_or_else(|| anyhow!("unknown item"))?;
            // A received file (Prism Send) has nothing to download.
            if item.trashed || item.status == Status::Completed || item.kind == ItemKind::Received {
                return Ok(());
            }
            st.starting.insert(id.to_string());
            item
        };
        self.with_item(id, |i| {
            i.status = Status::Connecting;
            i.error = None;
            i.last_try_at = Some(now_ms());
        });
        let job = jobs::spawn(self, &item);
        {
            let mut st = self.0.state.lock();
            st.starting.remove(id);
            st.jobs.insert(id.to_string(), job?);
        }
        platform_keep_awake(self);
        Ok(())
    }

    /// Whether the item has a newer job than `serial`.
    pub(crate) fn started_again(&self, id: &str, serial: u64) -> bool {
        has_newer_job(&self.0.state.lock(), id, serial)
    }

    pub fn pause_items(&self, ids: &[String]) {
        for id in ids {
            let job_exists = {
                let st = self.0.state.lock();
                if let Some(job) = st.jobs.get(id) {
                    job.pause();
                    true
                } else {
                    false
                }
            };
            if !job_exists {
                // Queued/idle items simply leave the queue's waiting list.
                self.with_item(id, |i| {
                    if i.status == Status::Queued {
                        i.status = Status::Paused;
                    }
                });
            }
        }
    }

    pub fn pause_all(&self) {
        let ids: Vec<String> = {
            let st = self.0.state.lock();
            st.items
                .values()
                .filter(|i| i.status.is_active() || i.status == Status::Queued)
                .map(|i| i.id.clone())
                .collect()
        };
        self.pause_items(&ids);
    }

    pub fn resume_all(&self) {
        let _rt = crate::rt::enter();
        let ids: Vec<String> = {
            let st = self.0.state.lock();
            st.items
                .values()
                .filter(|i| {
                    !i.trashed && matches!(i.status, Status::Paused | Status::Failed | Status::Idle)
                })
                .map(|i| i.id.clone())
                .collect()
        };
        self.start_items(&ids);
    }

    /// "Remove downloads whose files were deleted" (Settings › General): finished downloads whose
    /// file is gone from a folder that's still there leave the list. A missing folder (an
    /// unplugged drive) keeps them, and so do torrents, whose folder can be named differently.
    /// Returns how many were removed.
    pub async fn remove_deleted_files(&self) -> usize {
        if !self.settings().general.remove_deleted_files {
            return 0;
        }
        let gone = self.missing_files();
        if gone.is_empty() {
            return 0;
        }
        match self.delete_items(&gone, false, true).await {
            Ok(()) => {
                tracing::info!("removed {} downloads whose files were deleted", gone.len());
                gone.len()
            }
            Err(e) => {
                tracing::warn!("could not remove downloads whose files were deleted: {e:#}");
                0
            }
        }
    }

    /// "Remove finished downloads from the list after…" (#224): finished downloads that finished
    /// longer ago leave the list. Their files stay, and so do downloads kept with "Keep in list".
    /// Returns how many left.
    pub async fn remove_old_finished(&self) -> usize {
        let general = self.settings().general;
        let days = general.remove_finished_after_days;
        // "As soon as they finish" knows the open windows: `remove_just_finished`.
        if days == 0 || general.remove_finished_at_once {
            return 0;
        }
        self.remove_finished(now_ms() - i64::from(days) * 86_400_000, |_| false)
            .await
    }

    /// "Remove finished downloads from the list: as soon as they finish" (#492). The app calls it
    /// every few seconds and names the downloads one of its windows still shows. A download stays
    /// for [`JUST_FINISHED_MS`]: its notification can be clicked meanwhile.
    pub async fn remove_just_finished(&self, shown: impl Fn(&str) -> bool) -> usize {
        if !self.settings().general.remove_finished_at_once {
            return 0;
        }
        self.remove_finished(now_ms() - JUST_FINISHED_MS, shown)
            .await
    }

    /// Takes the downloads that finished before `cutoff` off the list, except for those kept with
    /// "Keep in list", those being extracted and those `keep` names. Returns how many left.
    async fn remove_finished(&self, cutoff: i64, keep: impl Fn(&str) -> bool) -> usize {
        let old: Vec<String> = {
            let st = self.0.state.lock();
            st.items
                .values()
                .filter(|i| {
                    i.status == Status::Completed
                        && !i.trashed
                        && !i.pinned
                        && i.finished_at.is_some_and(|f| f < cutoff)
                        && !extract::is_extracting(i)
                        && !keep(&i.id)
                })
                .map(|i| i.id.clone())
                .collect()
        };
        if old.is_empty() {
            return 0;
        }
        match self.delete_items(&old, false, true).await {
            Ok(()) => {
                tracing::info!("removed {} finished downloads from the list", old.len());
                old.len()
            }
            Err(e) => {
                tracing::warn!("could not remove old finished downloads: {e:#}");
                0
            }
        }
    }

    /// Finished downloads whose file is no longer where Prism saved it: moved, renamed or
    /// deleted outside Prism (#225). Only where the folder itself is there, so an unplugged drive
    /// or a network share that's away doesn't count as missing. Torrents (folders of files) aren't
    /// checked.
    pub fn missing_files(&self) -> Vec<String> {
        let finished: Vec<(String, PathBuf, PathBuf)> = {
            let st = self.0.state.lock();
            st.items
                .values()
                .filter(|i| {
                    i.status == Status::Completed
                        && !i.trashed
                        && i.kind != ItemKind::Torrent
                        && !i.file_name.is_empty()
                })
                .map(|i| (i.id.clone(), i.save_dir.clone(), i.path()))
                .collect()
        };
        finished
            .into_iter()
            .filter(|(_, dir, path)| dir.is_dir() && !path.exists())
            .map(|(id, _, _)| id)
            .collect()
    }

    /// Delete items. With `use_trash` (and not `permanent`) they move to Trash and can be
    /// restored; otherwise they are forgotten. `delete_files` also removes data on disk.
    pub async fn delete_items(
        &self,
        ids: &[String],
        delete_files: bool,
        permanent: bool,
    ) -> Result<()> {
        let use_trash = self.settings().general.use_trash && !permanent;
        let mut removed = Vec::new();
        for id in ids {
            let Some(mut item) = self.item(id) else {
                continue;
            };
            let leaving_list = !use_trash || item.trashed;
            if leaving_list || delete_files {
                item = self.drop_job(id, delete_files).unwrap_or(item);
                if item.kind == ItemKind::Torrent {
                    self.forget_torrent(&item, delete_files).await;
                }
            } else {
                // Into the trash: pause (not cancel) so the resume point is saved and the
                // download continues where it stopped once it is restored.
                if let Some(job) = self.0.state.lock().jobs.get(id) {
                    job.pause();
                }
                // A torrent leaves the session, or it keeps its files open and the next start
                // loads it again (#428). Restored, it is added again and its data checked.
                if item.kind == ItemKind::Torrent {
                    self.forget_torrent(&item, false).await;
                }
            }
            if delete_files {
                remove_item_files(&item, &self.files_of_others(&item));
            } else if leaving_list && item.status != Status::Completed {
                // A partial file can't be resumed once its item is gone: don't leave it behind.
                remove_partial_files(&item, &self.files_of_others(&item));
            }
            if !leaving_list {
                self.with_item(id, |i| {
                    i.trashed = true;
                    if i.status.is_active() || i.status == Status::Queued {
                        i.status = Status::Paused;
                    }
                    if delete_files {
                        i.downloaded = 0;
                        i.resume = None;
                        if i.status == Status::Completed {
                            i.status = Status::Idle;
                        }
                    }
                });
            } else {
                self.0.state.lock().items.remove(id);
                self.0.db.delete_download(id)?;
                removed.push(id.clone());
            }
        }
        if !removed.is_empty() {
            self.emit(CoreEvent::ItemsRemoved(removed));
        }
        Ok(())
    }

    /// Ends a download's job, whose files are not wanted any more, and returns the download as
    /// the job left it. One that had just put the whole file into its place has it, although the
    /// list doesn't say so yet; any other has none, whatever it was doing.
    ///
    /// The job is asked after it was cancelled: either it sees that and leaves nothing, or its
    /// file is here. All in one step with the list, see [`Self::handle_outcome`].
    fn drop_job(&self, id: &str, delete_files: bool) -> Option<DownloadItem> {
        let mut st = self.0.state.lock();
        let job = st.jobs.remove(id);
        if let Some(job) = &job {
            job.cancel(delete_files);
        }
        let mut item = st.items.get(id).cloned()?;
        let Some(job) = job else { return Some(item) };
        item.status = Status::Paused;
        if let Some(path) = job.finished_file()
            && let (Some(dir), Some(name)) = (path.parent(), path.file_name())
        {
            item.save_dir = dir.to_path_buf();
            item.file_name = name.to_string_lossy().into_owned();
            item.status = Status::Completed;
            st.dropped.insert(job.serial());
        }
        Some(item)
    }

    /// The files on disk that belong to the list's other items. Two items can have the same name
    /// (one failed or its file was moved away, then the other came): deleting one used to delete
    /// the file the other was still writing (#392, #433).
    fn files_of_others(&self, item: &DownloadItem) -> FilesOfOthers {
        let st = self.0.state.lock();
        let mut files = FilesOfOthers::default();
        for other in st.items.values().filter(|o| o.id != item.id) {
            let running = st.jobs.get(&other.id).and_then(Job::part_path);
            files.0.extend(
                running
                    .or_else(|| resume_part_path(other))
                    .map(|p| path_key(&p)),
            );
            let newer = item.status != Status::Completed || other.finished_at > item.finished_at;
            if other.status == Status::Completed && newer && !other.file_name.is_empty() {
                files.0.insert(path_key(&other.path()));
            }
        }
        files
    }

    /// Takes an item's torrent out of the session and, when asked, deletes its files. Another
    /// item with the same torrent keeps it.
    async fn forget_torrent(&self, item: &DownloadItem, delete_files: bool) {
        let hash = jobs::torrent_hash(item);
        if hash
            .as_ref()
            .is_some_and(|h| self.torrent_in_use(h, &item.id))
        {
            return;
        }
        let removed = match (self.0.torrent.get(), hash) {
            (Some(t), Some(hash)) => t.remove(&hash, delete_files).await.is_ok(),
            _ => false,
        };
        // Finished, trashed before, or Prism just started: the session doesn't know it, and a
        // torrent with several files is a folder, not one file. One that never was in the session
        // has nothing: files of its names were there before it.
        if delete_files
            && !removed
            && jobs::torrent_began(item)
            && let Some(meta) = jobs::torrent_layout(item)
        {
            let dir = item.save_dir.clone();
            let flat = jobs::torrent_flat(item);
            let mine = jobs::torrent_own_files(item);
            let _ = tokio::task::spawn_blocking(move || {
                let mut all: Vec<usize> = meta.files.iter().map(|f| f.index).collect();
                // In a folder shared with other files, one it never downloaded isn't its own.
                if let (true, Some(mine)) = (flat, mine) {
                    all.retain(|i| mine.contains(i));
                }
                prism_torrent::delete_files(&dir, &meta, &all, flat);
            })
            .await;
        }
    }

    /// Whether the files of the torrent `id`, about to be added, go straight into its save folder
    /// (Settings › Connection, #487), noted with the item so a later start, "Download again" and
    /// deleting it find them. A torrent gets its own folder all the same when a file there, or
    /// one of another such torrent that is still downloading, has a name of its files: the
    /// session would write over it.
    pub(crate) fn place_torrent(&self, id: &str, meta: &prism_torrent::TorrentMeta) -> bool {
        let mut st = self.0.state.lock();
        let wanted = st.settings.connection.torrent_no_folder && meta.files.len() > 1;
        let Some(item) = st.items.get(id) else {
            return false;
        };
        // Decided before, or added by a Prism that always made a folder.
        let request = item.request.as_ref();
        if request.is_some_and(|r| r.get("flat").is_some() || r.get("infoHash").is_some()) {
            return jobs::torrent_flat(item);
        }
        let flat = wanted && {
            let dir = item.save_dir.clone();
            let mine = prism_torrent::file_paths(&dir, meta, true);
            let taken = |p: &Path| {
                p.symlink_metadata().is_ok()
                    || p.ancestors()
                        .skip(1)
                        .take_while(|a| *a != dir)
                        .any(|a| a.is_file())
            };
            let others: HashSet<_> = st
                .items
                .values()
                .filter(|o| o.id != id && o.status != Status::Completed && jobs::torrent_flat(o))
                .filter_map(|o| Some((o, jobs::torrent_layout(o)?)))
                .flat_map(|(o, m)| prism_torrent::file_paths(&o.save_dir, &m, true))
                .map(|p| path_key(&p))
                .collect();
            !mine.is_empty()
                && !mine
                    .iter()
                    .any(|p| taken(p) || others.contains(&path_key(p)))
        };
        if let Some(r) = st.items.get_mut(id).and_then(|i| i.request.as_mut())
            && let Some(obj) = r.as_object_mut()
        {
            obj.insert("flat".into(), serde_json::json!(flat));
            // A magnet link's file names, for the torrents added right after this one.
            if flat {
                obj.insert("layout".into(), serde_json::json!(meta));
            }
        }
        st.dirty.insert(id.to_string());
        flat
    }

    /// Whether another download in the list (not finished, not in the trash) has this torrent.
    pub(crate) fn torrent_in_use(&self, hash: &str, but: &str) -> bool {
        self.0.state.lock().items.values().any(|i| {
            i.id != but
                && i.kind == ItemKind::Torrent
                && !i.trashed
                && i.status != Status::Completed
                && jobs::torrent_hash(i).is_some_and(|h| h.eq_ignore_ascii_case(hash))
        })
    }

    pub fn restore_items(&self, ids: &[String]) {
        for id in ids {
            self.with_item(id, |i| i.trashed = false);
        }
    }

    pub async fn empty_trash(&self) -> Result<()> {
        let ids: Vec<String> = self
            .0
            .state
            .lock()
            .items
            .values()
            .filter(|i| i.trashed)
            .map(|i| i.id.clone())
            .collect();
        self.delete_items(&ids, false, true).await
    }

    /// Remove finished items from the list (files stay on disk).
    pub async fn remove_completed(&self) -> Result<()> {
        let ids: Vec<String> = self
            .0
            .state
            .lock()
            .items
            .values()
            .filter(|i| i.status == Status::Completed && !i.trashed && !i.pinned)
            .map(|i| i.id.clone())
            .collect();
        self.delete_items(&ids, false, false).await
    }

    /// Keep downloads in the list when "Remove completed" clears the others (#217), or stop.
    pub fn set_pinned(&self, ids: &[String], pinned: bool) {
        for id in ids {
            self.with_item(id, |i| i.pinned = pinned);
        }
    }

    /// Settings › Statistics: totals of the downloads finished so far.
    pub fn statistics(&self) -> Result<crate::stats::Statistics> {
        // Without the sites hidden from them (PR #380), for the page and for agents alike.
        let hidden = self.0.state.lock().settings.hidden_statistics_sites.clone();
        Ok(self.0.db.statistics_excluding(&hidden)?)
    }

    /// Settings › Statistics › Clear.
    pub fn clear_statistics(&self) -> Result<()> {
        Ok(self.0.db.clear_stats()?)
    }

    /// Download again from scratch (keeps settings, discards data).
    pub fn redownload(&self, id: &str) -> Result<()> {
        let _rt = crate::rt::enter();
        let item = self.drop_job(id, true);
        let item = item.ok_or_else(|| anyhow!("unknown item"))?;
        // Received from another device: there's no address to fetch it from again, and its file
        // must stay.
        if item.kind == ItemKind::Received {
            return Err(anyhow!("A received file can't be downloaded again"));
        }
        remove_item_files(&item, &self.files_of_others(&item));
        self.with_item(id, |i| {
            i.downloaded = 0;
            i.resume = None;
            if let Some(request) = i.request.as_mut().and_then(|r| r.as_object_mut()) {
                request.remove("strict_resume");
            }
            i.status = Status::Idle;
            i.error = None;
            i.finished_at = None;
            i.trashed = false;
            extract::clear_note(i);
        });
        self.start_item(id)
    }

    pub fn item_details(&self, id: &str) -> Option<ItemDetails> {
        let st = self.0.state.lock();
        let item = st.items.get(id)?.clone();
        let job = st.jobs.get(id);
        Some(ItemDetails {
            segments: job
                .map(|j| j.segments())
                .unwrap_or_else(|| jobs::stored_segments(&item)),
            progress: job.map(|j| {
                let mut p = j.progress(&item);
                if let Some(shown) = st.shown_speed.get(id) {
                    shown.show(&mut p);
                }
                p
            }),
            speed_history: st
                .speed_history
                .get(id)
                .map(|h| h.iter().copied().collect())
                .unwrap_or_default(),
            torrent: job.and_then(|j| j.torrent_details(self)),
            item,
        })
    }

    // ----- background loops -------------------------------------------------------------------

    fn spawn_background(&self, mut outcomes: mpsc::UnboundedReceiver<JobOutcome>) {
        // Job outcomes.
        let core = self.clone();
        tokio::spawn(async move {
            while let Some(outcome) = outcomes.recv().await {
                // A large remux must not delay unrelated job outcomes.
                if let jobs::JobResult::Completed { path, .. } = &outcome.result
                    && remux::format(path, &core.0.state.lock().settings.video).is_some()
                {
                    let worker = core.clone();
                    tokio::spawn(async move { worker.handle_outcome(outcome).await });
                } else {
                    core.handle_outcome(outcome).await;
                }
            }
        });
        // Live progress at 4 Hz, speed history at 2 Hz.
        let core = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_millis(250));
            let mut n: u64 = 0;
            loop {
                tick.tick().await;
                n += 1;
                core.progress_tick(n.is_multiple_of(2));
            }
        });
        // Checkpoints every 2 s.
        let core = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(2));
            loop {
                tick.tick().await;
                core.checkpoint().await;
            }
        });
        // Queue admission and schedules every second.
        let core = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(1));
            loop {
                tick.tick().await;
                core.queue_tick();
            }
        });
    }

    fn progress_tick(&self, sample_history: bool) {
        // Sent while the state is locked: a job that finishes meanwhile (handle_outcome takes the
        // same lock to remove it) announces its end only after this progress, never before it
        // (#41: late progress kept a finished row "downloading").
        let mut st = self.0.state.lock();
        let progress: Vec<Progress> = {
            let mut out = Vec::new();
            let ids: Vec<String> = st.jobs.keys().cloned().collect();
            for id in ids {
                let Some(item) = st.items.get(&id).cloned() else {
                    continue;
                };
                let mut p = st.jobs[&id].progress(&item);
                if sample_history {
                    let h = st.speed_history.entry(id.clone()).or_default();
                    h.push_back(p.speed);
                    while h.len() > SPEED_HISTORY {
                        h.pop_front();
                    }
                }
                st.shown_speed
                    .entry(id.clone())
                    .or_default()
                    .apply(&mut p, std::time::Instant::now());
                if let Some(item) = st.items.get_mut(&id) {
                    item.downloaded = p.downloaded;
                    if p.size.is_some() {
                        item.size = p.size;
                    }
                    if item.status != p.status && p.status.is_active() {
                        item.status = p.status;
                    }
                }
                st.dirty.insert(id.clone());
                out.push(p);
            }
            let st = &mut *st;
            st.shown_speed.retain(|id, _| st.jobs.contains_key(id));
            out
        };
        if !progress.is_empty() {
            self.emit(CoreEvent::Progress(progress));
        }
        drop(st);
    }

    /// Persist resume state of running jobs. Each job's checkpoint flushes and fsyncs its
    /// data first, so the stored state never claims bytes that are not on disk.
    pub async fn checkpoint(&self) {
        let jobs: Vec<(String, Job)> = {
            let st = self.0.state.lock();
            st.jobs
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect()
        };
        for (id, job) in jobs {
            if let Some(resume) = job.checkpoint().await {
                let mut st = self.0.state.lock();
                if let Some(item) = st.items.get_mut(&id) {
                    item.resume = Some(resume);
                }
            }
        }
        let dirty: Vec<DownloadItem> = {
            let mut st = self.0.state.lock();
            let ids: Vec<String> = st.dirty.drain().collect();
            ids.iter()
                .filter_map(|id| st.items.get(id).cloned())
                .collect()
        };
        if !dirty.is_empty()
            && let Err(e) = self.0.db.upsert_downloads(&dirty)
        {
            tracing::error!("checkpoint failed: {e}");
        }
    }

    async fn handle_outcome(&self, mut outcome: JobOutcome) {
        let id = outcome.id.clone();
        // A job can end before `start_item` has put it on the list.
        while self.0.state.lock().starting.contains(&id) {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        {
            let mut st = self.0.state.lock();
            // It was finished, but its files were deleted before that was told here.
            if st.dropped.remove(&outcome.serial) {
                outcome.result = jobs::JobResult::Cancelled;
            }
            if has_newer_job(&st, &id, outcome.serial) {
                // "Download again" while it ran: the old job's end says nothing about the new one.
                return;
            }
            st.jobs.remove(&id);
            // In one step with that: whoever deletes it from now on finds no job, and has to know
            // whether it has a file, and which one.
            if let Some(i) = st.items.get_mut(&id) {
                note_end(i, &outcome.result);
            }
        }
        platform_keep_awake(self);
        match outcome.result {
            jobs::JobResult::Completed { path, size } => {
                self.with_item(&id, |_| ());
                let av = self.settings().antivirus;
                // A torrent without a folder of its own: its files are scanned and marked one by
                // one, there's nothing else to point at (#487).
                let flat = self
                    .item(&id)
                    .filter(jobs::torrent_flat)
                    .and_then(|i| Some((jobs::torrent_layout(&i)?, i.save_dir)))
                    .map(|(meta, dir)| {
                        let mut files = prism_torrent::file_paths(&dir, &meta, true);
                        files.retain(|f| f.is_file());
                        (dir, files)
                    });
                // Folders in the torrent are scanned whole.
                let mut to_scan = match &flat {
                    Some((dir, files)) => files
                        .iter()
                        .filter_map(|f| f.strip_prefix(dir).ok()?.components().next())
                        .map(|first| dir.join(first))
                        .collect(),
                    None => vec![path.clone()],
                };
                to_scan.dedup();
                let mut scan = crate::antivirus::ScanResult::Skipped;
                for part in &to_scan {
                    scan = crate::antivirus::scan(&av, part).await;
                    if matches!(scan, crate::antivirus::ScanResult::Infected { .. }) {
                        break;
                    }
                }
                let error = match &scan {
                    crate::antivirus::ScanResult::Infected { detail } => {
                        Some(format!("Antivirus: threat detected\n{detail}"))
                    }
                    _ => None,
                };
                let converted = if matches!(
                    scan,
                    crate::antivirus::ScanResult::Clean | crate::antivirus::ScanResult::Skipped
                ) {
                    self.remux_download(&id, &path, size).await
                } else {
                    None
                };
                if self.started_again(&id, outcome.serial) {
                    return;
                }
                let path = converted.as_ref().map_or(path, |r| r.path.clone());
                let item = self.with_item(&id, |i| {
                    if let Some(remux) = &converted {
                        i.file_name = path.file_name().unwrap().to_string_lossy().into_owned();
                        i.size = Some(remux.size);
                        i.downloaded = remux.size;
                    }
                    i.finished_at = Some(now_ms());
                    if let Some(e) = &error {
                        i.status = Status::Failed;
                        i.error = Some(e.clone());
                    } else {
                        i.status = Status::Completed;
                        i.error = None;
                        // Browser cookies and passwords were only needed to fetch the file.
                        forget_credentials(i);
                        #[cfg(unix)]
                        if i.kind == ItemKind::Video {
                            // Tools can leave the output executable; a video never should be.
                            use std::os::unix::fs::PermissionsExt;
                            let _ = std::fs::set_permissions(
                                &path,
                                std::fs::Permissions::from_mode(0o644),
                            );
                        }
                    }
                    i.clone()
                });
                if let Some(item) = item {
                    let s = self.settings();
                    if item.status == Status::Completed
                        && s.downloads.mark_of_the_web
                        && (converted.is_some()
                            || !matches!(item.kind, ItemKind::Http | ItemKind::Ftp))
                    {
                        // The Mark of the Web, as the engine gives what it fetches itself.
                        let (url, referer) = (item.url.clone(), item.referer.clone());
                        let files = flat.map_or_else(|| vec![path], |(_, files)| files);
                        let _ = tokio::task::spawn_blocking(move || {
                            for f in &files {
                                prism_engine::zone::mark_all(f, &url, referer.as_deref());
                            }
                        })
                        .await;
                    }
                    if item.status == Status::Completed {
                        if let Some(result) = &converted {
                            self.cleanup_remux(&id, result);
                        }
                        // Settings › Statistics.
                        if let Err(e) = self.0.db.add_stats(&[crate::stats::StatEntry::of(&item)]) {
                            tracing::warn!("statistics: {e}");
                        }
                        if s.sounds.enabled && s.sounds.on_complete {
                            self.emit(CoreEvent::PlaySound {
                                kind: "complete".into(),
                            });
                        }
                        self.emit(CoreEvent::Completed(item.clone()));
                        // Extract it, open it (Settings › Downloads, #339, #391).
                        self.after_completion(&item);
                    } else {
                        self.emit(CoreEvent::Failed(item));
                    }
                }
                self.note_ended(true);
            }
            jobs::JobResult::Paused { .. } => {
                self.note_ended(false);
                self.with_item(&id, |_| ());
            }
            jobs::JobResult::Cancelled => self.note_ended(false),
            jobs::JobResult::Failed { .. } => {
                let item = self.with_item(&id, |i| i.clone());
                if let Some(item) = item {
                    let s = self.settings();
                    if s.sounds.enabled && s.sounds.on_failed {
                        self.emit(CoreEvent::PlaySound {
                            kind: "failed".into(),
                        });
                    }
                    self.emit(CoreEvent::Failed(item));
                }
                self.note_ended(true);
            }
        }
        // Persist immediately: completion/failure must survive a crash right after.
        let item = self.item(&id);
        if let Some(item) = item {
            let _ = self.0.db.upsert_download(&item);
        }
    }

    // ----- torrent & clipboard ------------------------------------------------------------------

    pub(crate) async fn torrent_engine(&self) -> Result<&prism_torrent::TorrentEngine> {
        let data_dir = self.0.data_dir.clone();
        let settings = self.settings();
        let default_dir = settings.downloads.default_dir.clone();
        let proxy = jobs::torrent_proxy_url(&settings);
        let port = settings.connection.torrent_port;
        let keep = self.torrents_to_keep();
        let engine = self
            .0
            .torrent
            .get_or_try_init(|| async move {
                prism_torrent::TorrentEngine::start(
                    &data_dir.join("torrent-session"),
                    default_dir,
                    &|hash| keep(hash),
                    proxy,
                    port,
                )
                .await
            })
            .await?;
        let s = self.settings();
        let global = if s.downloads.speed_limiter_enabled {
            s.downloads.speed_limit
        } else {
            0
        };
        engine.set_limits(global, global);
        engine.set_extra_trackers(s.connection.extra_trackers());
        Ok(engine)
    }

    /// Which saved torrents the session should load again: the ones of downloads that aren't
    /// finished or in the trash (#428). Such a torrent loaded again holds its files open and
    /// brings deleted ones back (#82). Torrents no download knows are dropped too, unless an unfinished torrent's
    /// hash isn't known yet (it might be that one).
    fn torrents_to_keep(&self) -> impl Fn(&str) -> bool + Send + Sync + 'static {
        let mut active = std::collections::HashSet::new();
        let mut finished = std::collections::HashSet::new();
        let mut unknown = false;
        for i in self.0.state.lock().items.values() {
            if i.kind != ItemKind::Torrent {
                continue;
            }
            match (
                jobs::torrent_hash(i),
                i.status == Status::Completed || i.trashed,
            ) {
                (Some(h), false) => {
                    active.insert(h.to_ascii_lowercase());
                }
                (Some(h), true) => {
                    finished.insert(h.to_ascii_lowercase());
                }
                (None, false) => unknown = true,
                (None, true) => {}
            }
        }
        move |hash: &str| active.contains(hash) || (unknown && !finished.contains(hash))
    }

    fn start_clipboard_monitor(&self) {
        let weak = Arc::downgrade(&self.0);
        let weak2 = weak.clone();
        let monitor = crate::clipboard::ClipboardMonitor::spawn(
            move || {
                let inner = weak.upgrade()?;
                let st = inner.state.lock();
                st.settings
                    .clipboard
                    .monitor
                    .then(|| st.settings.capture.extensions.clone())
            },
            move |urls| {
                if let Some(inner) = weak2.upgrade() {
                    let _ = inner.events.send(CoreEvent::ClipboardUrls(urls));
                }
            },
        );
        *self.0.clipboard.lock() = Some(monitor);
    }

    /// Flush everything before exit.
    /// Shut down for an app restart (in-app update): remember what was downloading or waiting
    /// in a queue, so [`Core::start`] continues it in the new version.
    pub async fn shutdown_for_restart(&self) {
        let running: Vec<(String, bool)> = {
            let st = self.0.state.lock();
            st.items
                .values()
                .filter(|i| !i.trashed && (i.status.is_active() || i.status == Status::Queued))
                .map(|i| (i.id.clone(), i.status == Status::Queued))
                .collect()
        };
        if let Ok(json) = serde_json::to_vec(&running) {
            let _ = std::fs::write(self.0.data_dir.join(RESUME_FILE), json);
        }
        self.shutdown().await;
    }

    fn resume_after_restart(&self) {
        let path = self.0.data_dir.join(RESUME_FILE);
        let Ok(data) = std::fs::read(&path) else {
            return;
        };
        let _ = std::fs::remove_file(&path);
        let Ok(list) = serde_json::from_slice::<Vec<(String, bool)>>(&data) else {
            return;
        };
        self.continue_items(list);
    }

    /// Starts again downloads that were running (`false`) or waiting in a queue (`true`).
    fn continue_items(&self, list: Vec<(String, bool)>) {
        let mut start = Vec::new();
        for (id, queued) in list {
            let Some(item) = self.item(&id) else { continue };
            if item.trashed || item.status == Status::Completed {
                continue;
            }
            if queued {
                // Waiting items go back to their queue, which admits them as before.
                self.with_item(&id, |i| i.status = Status::Queued);
            } else {
                start.push(id);
            }
        }
        if !start.is_empty() {
            tracing::info!("continuing {} download(s) after restart", start.len());
            self.start_items(&start);
        }
    }

    pub async fn shutdown(&self) {
        let ids: Vec<String> = self.0.state.lock().jobs.keys().cloned().collect();
        self.checkpoint().await;
        self.pause_items(&ids);
        // Give jobs a moment to flush and report.
        for _ in 0..20 {
            if self.0.state.lock().jobs.is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        self.checkpoint().await;
        if let Some(t) = self.0.torrent.get() {
            t.shutdown().await;
        }
        self.0.ipc.lock().take();
        platform::set_keep_awake(false);
        // Fold the write-ahead log back into prism.db so the file on disk is complete.
        self.0.db.checkpoint();
    }

    // ----- import / export -----------------------------------------------------------------------

    /// Export the download list (without resume data) as JSON.
    pub fn export_list(&self) -> Result<String> {
        let st = self.0.state.lock();
        let mut items: Vec<&DownloadItem> = st.items.values().filter(|i| !i.trashed).collect();
        items.sort_by_key(|i| i.added_at);
        let list: Vec<serde_json::Value> = items
            .iter()
            .map(|i| {
                serde_json::json!({
                    "url": i.url, "fileName": i.file_name, "saveDir": i.save_dir, "category": i.category,
                    "description": i.description, "referer": i.referer, "status": i.status, "size": i.size,
                    "checksum": i.checksum, "kind": i.kind,
                })
            })
            .collect();
        Ok(serde_json::to_string_pretty(
            &serde_json::json!({"app": "prism", "version": 1, "items": list}),
        )?)
    }

    /// Only the addresses, one on a line, as [`Self::import_list`] and other programs read them
    /// (#510). A download without one (a torrent from a file) isn't in it.
    pub fn export_links(&self) -> String {
        let st = self.0.state.lock();
        let mut items: Vec<&DownloadItem> = st.items.values().filter(|i| !i.trashed).collect();
        items.sort_by_key(|i| i.added_at);
        let mut seen = HashSet::new();
        let mut out = String::new();
        for i in items {
            let link = i.url.trim();
            if (link.contains("://") || link.starts_with("magnet:")) && seen.insert(link) {
                out.push_str(link);
                out.push('\n');
            }
        }
        out
    }

    /// Import a list exported by [`export_list`] or a plain text file with one URL per line.
    /// An exported list goes into the list as it is. Any other text is read for its links, one on
    /// a line, and those open in "Download links", where they are picked and get their folder
    /// (#510, #549); `None` says so.
    pub fn import_list(&self, text: &str) -> Result<Option<usize>> {
        let text = text.trim_start_matches('\u{feff}');
        let Ok(v) = serde_json::from_str::<serde_json::Value>(text) else {
            let links: Vec<BatchEntry> = text
                .lines()
                .map(str::trim)
                .filter(|l| l.contains("://") || l.starts_with("magnet:"))
                .map(|l| BatchEntry {
                    url: l.to_string(),
                    ..Default::default()
                })
                .collect();
            anyhow::ensure!(!links.is_empty(), "no links in this file");
            self.open_batch("Batch download".into(), None, links);
            return Ok(None);
        };
        let entries: Vec<capture::NewItem> = v["items"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|i| {
                        Some(capture::NewItem {
                            url: i["url"].as_str()?.to_string(),
                            file_name: i["fileName"].as_str().map(String::from),
                            save_dir: i["saveDir"].as_str().map(PathBuf::from),
                            description: i["description"].as_str().unwrap_or_default().into(),
                            ..Default::default()
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let count = entries.len();
        self.add_items(entries, StartMode::Later)?;
        Ok(Some(count))
    }

    pub fn export_settings(&self) -> Result<String> {
        Ok(serde_json::to_string_pretty(&self.settings())?)
    }

    /// Settings from an exported file. A file can come from anyone, so it doesn't choose which
    /// programs Prism runs (GHSA-p4jr-mgjh-7vfr): the custom virus scanner's command and its
    /// arguments, and the yt-dlp and ffmpeg paths stay this computer's. A file that asks for the
    /// custom scanner keeps the scanner set here; the built-in ones (Auto, Defender, ClamAV) and
    /// everything else come from the file.
    pub fn import_settings(&self, text: &str) -> Result<Settings> {
        let mut s: Settings = serde_json::from_str(text).context("not a Prism settings file")?;
        let current = self.settings();
        s.antivirus.command = current.antivirus.command;
        s.antivirus.args = current.antivirus.args;
        if s.antivirus.kind == crate::settings::AntivirusKind::Custom {
            s.antivirus.kind = current.antivirus.kind;
        }
        s.video.ytdlp_path = current.video.ytdlp_path;
        s.video.ffmpeg_path = current.video.ffmpeg_path;
        // Imported preferences must never silently enable permanent deletion.
        s.video.remove_after_remux = false;
        // Nor whether agents and scripts may control Prism (#232).
        s.automation = current.automation;
        self.replace_settings(s)
    }

    /// Zip logs, settings (without proxy password) and a redacted item summary.
    pub fn export_diagnostics(&self, target: &Path) -> Result<()> {
        use std::io::Write;
        let file = std::fs::File::create(target)?;
        let mut zip = zip::ZipWriter::new(file);
        let opts: zip::write::SimpleFileOptions = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        let mut settings = self.settings();
        settings.proxy.password = String::new();
        // Which sites someone keeps out of their statistics is nobody else's business.
        settings.hidden_statistics_sites.clear();
        if !settings.hugging_face.token.is_empty() {
            settings.hugging_face.token = "(set)".into();
        }
        for p in &mut settings.archives.passwords {
            *p = "(set)".into();
        }
        zip.start_file("settings.json", opts)?;
        zip.write_all(serde_json::to_string_pretty(&settings)?.as_bytes())?;
        let summary: Vec<serde_json::Value> = {
            let st = self.0.state.lock();
            st.items
                .values()
                .map(|i| {
                    let host = url::Url::parse(&i.url).ok().and_then(|u| u.host_str().map(String::from));
                    serde_json::json!({"id": i.id, "kind": i.kind, "host": host, "status": i.status,
                        "error": i.error, "size": i.size, "downloaded": i.downloaded, "resumable": i.resumable})
                })
                .collect()
        };
        zip.start_file("items.json", opts)?;
        zip.write_all(serde_json::to_string_pretty(&summary)?.as_bytes())?;
        let mut info = serde_json::json!({
            "version": crate::APP_VERSION, "os": std::env::consts::OS, "arch": std::env::consts::ARCH,
            "ipcPort": self.ipc_port(),
        });
        if let Some(session) = crate::platform::desktop_session() {
            info["desktop"] = session;
        }
        zip.start_file("system.json", opts)?;
        zip.write_all(serde_json::to_string_pretty(&info)?.as_bytes())?;
        if let Ok(dir) = std::fs::read_dir(self.0.data_dir.join("logs")) {
            for entry in dir.flatten() {
                let path = entry.path();
                if path.is_file()
                    && let Ok(bytes) = std::fs::read(&path)
                {
                    zip.start_file(
                        format!("logs/{}", entry.file_name().to_string_lossy()),
                        opts,
                    )?;
                    zip.write_all(&bytes)?;
                }
            }
        }
        zip.finish()?;
        Ok(())
    }
}

/// See [`Core::started_again`].
fn has_newer_job(st: &State, id: &str, serial: u64) -> bool {
    st.starting.contains(id) || st.jobs.get(id).is_some_and(|j| j.serial() != serial)
}

/// What a job that ended leaves in its item.
fn note_end(i: &mut DownloadItem, result: &jobs::JobResult) {
    match result {
        jobs::JobResult::Completed { path, size } => {
            i.status = Status::Processing;
            if let (Some(dir), Some(name)) = (path.parent(), path.file_name()) {
                i.save_dir = dir.to_path_buf();
                i.file_name = name.to_string_lossy().into_owned();
            }
            i.size = Some(*size);
            i.downloaded = *size;
            i.resume = None;
        }
        jobs::JobResult::Cancelled => {}
        jobs::JobResult::Paused { resume } => {
            if resume.is_some() {
                i.resume = resume.clone();
            }
            if i.status != Status::Completed {
                i.status = Status::Paused;
            }
        }
        jobs::JobResult::Failed {
            error,
            resume,
            resumable,
        } => {
            i.status = Status::Failed;
            i.error = Some(error.clone());
            if resume.is_some() {
                i.resume = resume.clone();
            }
            i.resumable = resumable.or(i.resumable);
        }
    }
}

fn platform_keep_awake(core: &Core) {
    let busy = !core.0.state.lock().jobs.is_empty();
    platform::set_keep_awake(busy);
}

use crate::platform;

/// Make a user-typed file name safe for every supported file system.
pub fn sanitize_name(name: &str) -> String {
    prism_engine::filename::sanitize(name)
}

fn move_file(from: &Path, to: &Path) -> std::io::Result<()> {
    match std::fs::rename(from, to) {
        Ok(()) => Ok(()),
        // Different volume: copy + delete.
        Err(_) => {
            std::fs::copy(from, to)?;
            std::fs::remove_file(from)
        }
    }
}

/// See [`Core::files_of_others`].
#[derive(Default)]
struct FilesOfOthers(HashSet<PathBuf>);

impl FilesOfOthers {
    fn has(&self, path: &Path) -> bool {
        self.0.contains(&path_key(path))
    }
}

/// The path as the file systems of Windows and macOS compare it.
fn path_key(path: &Path) -> PathBuf {
    if cfg!(any(windows, target_os = "macos")) {
        PathBuf::from(path.to_string_lossy().to_lowercase())
    } else {
        path.to_path_buf()
    }
}

/// Moves the files of a finished torrent without a folder of its own (#487) to `to`, one by one,
/// or none of them when something there has the name of one.
fn move_torrent_files(item: &DownloadItem, to: &Path) -> Result<()> {
    let Some(meta) = jobs::torrent_layout(item) else {
        return Err(anyhow!("the torrent's files aren't known"));
    };
    let mine = jobs::torrent_own_files(item);
    let mut part = meta.clone();
    part.files
        .retain(|f| mine.as_ref().is_none_or(|m| m.contains(&f.index)));
    let from = prism_torrent::file_paths(&item.save_dir, &part, true);
    let files: Vec<(PathBuf, PathBuf)> = from
        .into_iter()
        .zip(prism_torrent::file_paths(to, &part, true))
        .filter(|(a, _)| a.is_file())
        .collect();
    if let Some((_, taken)) = files.iter().find(|(_, b)| b.symlink_metadata().is_ok()) {
        return Err(anyhow!("{} already exists", taken.display()));
    }
    for (a, b) in &files {
        if let Some(dir) = b.parent() {
            std::fs::create_dir_all(dir)?;
        }
        move_file(a, b)?;
    }
    // Folders of the torrent that are empty now (`remove_dir` leaves the others alone).
    for (a, _) in &files {
        for dir in a.ancestors().skip(1).take_while(|d| *d != item.save_dir) {
            let _ = std::fs::remove_dir(dir);
        }
    }
    Ok(())
}

fn remove_item_files(item: &DownloadItem, others: &FilesOfOthers) {
    // A torrent without a folder of its own has no file or folder of that name (#487).
    if file_name_stays_inside(item)
        && !jobs::torrent_flat(item)
        && has_its_file(item)
        && !others.has(&item.path())
    {
        let _ = std::fs::remove_file(item.path());
    }
    remove_partial_files(item, others);
}

/// Whether the file under the download's name is its own. Until it is finished it writes into a
/// part file, and one that hasn't begun has only a name for the list: a file that is called so is
/// the user's, or the one it is to replace.
fn has_its_file(item: &DownloadItem) -> bool {
    match item.status {
        _ if item.kind == ItemKind::Torrent => jobs::torrent_began(item),
        // The second one without its job (`Core::drop_job`): its file is only being checked.
        Status::Completed | Status::Processing => true,
        // The check found something in it.
        _ => {
            item.finished_at.is_some()
                && item.resume.is_none()
                && item.size == Some(item.downloaded)
        }
    }
}

/// Whether the item's file name, joined to its folder, stays in that folder. A name can come
/// from outside (a torrent's, an imported list's): `..`, a root or a drive in it would make a
/// delete with files remove something else (GHSA-p4jr-mgjh-7vfr).
fn file_name_stays_inside(item: &DownloadItem) -> bool {
    use std::path::Component;
    !item.file_name.is_empty()
        && Path::new(&item.file_name)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
}

/// How long a finished download stays in the list with "as soon as they finish" (#492).
const JUST_FINISHED_MS: i64 = 15_000;

/// The speed people see: an average over a few seconds that changes once a second. What the jobs
/// report moves four times a second, too much to read. The speed graph keeps the jobs' numbers.
#[derive(Debug, Default)]
pub(crate) struct ShownSpeed {
    average: f64,
    shown: u64,
    last: Option<std::time::Instant>,
    changed: Option<std::time::Instant>,
}

impl ShownSpeed {
    /// How far back the average looks (its time constant, in seconds).
    const TAU: f64 = 3.0;

    fn apply(&mut self, p: &mut Progress, now: std::time::Instant) {
        let speed = p.speed as f64;
        match self.last {
            Some(last) if self.average > 0.0 => {
                let dt = now.saturating_duration_since(last).as_secs_f64();
                self.average += (speed - self.average) * (1.0 - (-dt / Self::TAU).exp());
            }
            _ => self.average = speed,
        }
        self.last = Some(now);
        let due = self
            .changed
            .is_none_or(|t| now.saturating_duration_since(t) >= Duration::from_millis(990));
        // The first speed shows right away, and so does a stop.
        if due || self.shown == 0 || p.speed == 0 {
            if p.speed == 0 {
                self.average = 0.0;
            }
            self.shown = self.average as u64;
            self.changed = Some(now);
        }
        self.show(p);
    }

    /// Puts the shown speed, and the time left that goes with it, into `p`.
    fn show(&self, p: &mut Progress) {
        p.speed = self.shown;
        if let (Some(_), Some(size)) = (p.eta_secs, p.size)
            && self.shown > 0
            && size > p.downloaded
        {
            p.eta_secs = Some((size - p.downloaded).div_ceil(self.shown));
        }
    }
}

/// What was running before a restart for an update (see [`Core::shutdown_for_restart`]).
const RESUME_FILE: &str = "resume-after-restart.json";

/// Data folder 0700 and database files 0600 (they hold download history and settings).
fn restrict_permissions(data_dir: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(data_dir, std::fs::Permissions::from_mode(0o700));
        for f in ["prism.db", "prism.db-wal", "prism.db-shm", "settings.json"] {
            let p = data_dir.join(f);
            if p.exists() {
                let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600));
            }
        }
    }
    #[cfg(not(unix))]
    let _ = data_dir;
}

/// Drops session cookies, passwords and auth headers from a finished item's saved request.
fn forget_credentials(item: &mut DownloadItem) {
    let Some(req) = item.request.as_mut().and_then(|r| r.as_object_mut()) else {
        return;
    };
    // A video keeps its page's session in `context`.
    if let Some(context) = req.get_mut("context").and_then(|c| c.as_object_mut()) {
        drop_credentials(context);
    }
    drop_credentials(req);
}

fn drop_credentials(req: &mut serde_json::Map<String, serde_json::Value>) {
    for key in ["cookies", "auth"] {
        req.remove(key);
    }
    if let Some(headers) = req.get_mut("headers").and_then(|h| h.as_array_mut()) {
        headers.retain(|h| {
            let name = h.get(0).and_then(|n| n.as_str()).unwrap_or_default();
            !name.eq_ignore_ascii_case("cookie") && !name.eq_ignore_ascii_case("authorization")
        });
    }
}

/// Where the engine keeps the in-progress file (may differ from the item's current name).
fn resume_part_path(item: &DownloadItem) -> Option<PathBuf> {
    let r = item.resume.as_ref()?;
    r.get("part_path")
        .or_else(|| r.get("partPath"))
        .and_then(|v| v.as_str())
        .map(PathBuf::from)
}

/// The in-progress file, its sidecar directory and a video's temp folder.
fn remove_partial_files(item: &DownloadItem, others: &FilesOfOthers) {
    if let Some(part) = resume_part_path(item).filter(|p| !others.has(p)) {
        // Only Prism's own partial files/folders (the path may come from an imported list).
        let name = part
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if name.ends_with(".prismpart.d") && part.is_dir() {
            let _ = std::fs::remove_dir_all(&part);
        } else if name.ends_with(".prismpart") {
            prism_engine::remove_part_file(&part);
        }
    }
    if file_name_stays_inside(item) {
        let mut part = item.path().into_os_string();
        part.push(".prismpart");
        let part = PathBuf::from(part);
        if !others.has(&part) {
            prism_engine::remove_part_file(&part);
        }
        let mut side = part.into_os_string();
        side.push(".d");
        let side = PathBuf::from(side);
        if !others.has(&side) {
            let _ = std::fs::remove_dir_all(side);
        }
    }
    if item.kind == ItemKind::Video {
        let _ = std::fs::remove_dir_all(jobs::video_temp_dir(item));
    }
}

#[cfg(test)]
mod torrent_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// Also a video's, which keeps its page's session in `context`.
    #[test]
    fn a_finished_download_keeps_no_credentials() {
        let mut item = DownloadItem {
            request: Some(serde_json::json!({
                "cookies": "sid=1", "auth": {"username": "u", "password": "p"},
                "headers": [["Authorization", "Bearer x"], ["Accept", "*/*"]],
                "pageUrl": "https://e.com/v",
                "context": {"cookies": "sid=1", "userAgent": "Test", "headers": [["Cookie", "sid=1"]]},
            })),
            ..Default::default()
        };
        forget_credentials(&mut item);
        assert_eq!(
            item.request.unwrap(),
            serde_json::json!({
                "headers": [["Accept", "*/*"]],
                "pageUrl": "https://e.com/v",
                "context": {"userAgent": "Test", "headers": []},
            })
        );
    }

    /// The shown speed changes once a second and doesn't jump, but starts and stops at once.
    #[test]
    fn the_shown_speed_is_calm() {
        let mut shown = ShownSpeed::default();
        let start = std::time::Instant::now();
        let mut at = |ms: u64, speed: u64| {
            let mut p = Progress {
                speed,
                downloaded: 0,
                size: Some(10_000_000),
                eta_secs: Some(1),
                ..Default::default()
            };
            shown.apply(&mut p, start + Duration::from_millis(ms));
            (p.speed, p.eta_secs)
        };
        assert_eq!(at(0, 0), (0, Some(1)));
        assert_eq!(at(250, 1_000_000), (1_000_000, Some(10)));
        let mut seen = Vec::new();
        for i in 2..42u64 {
            seen.push(at(i * 250, if i % 2 == 0 { 1_500_000 } else { 500_000 }).0);
        }
        let changes = seen.windows(2).filter(|w| w[0] != w[1]).count();
        assert!(changes <= 10, "{changes} changes in 10 s");
        assert!(
            seen.iter().all(|v| (800_000..1_250_000).contains(v)),
            "{seen:?}"
        );
        // A lasting change shows within a few seconds.
        let mut last = 0;
        for i in 42..82u64 {
            last = at(i * 250, 4_000_000).0;
        }
        assert!(last > 3_800_000, "{last}");
        assert_eq!(at(20_600, 0).0, 0, "a stop shows right away");
    }

    /// #224: finished downloads leave the list after the chosen days; newer ones, unfinished ones
    /// and kept ones ("Keep in list") stay.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn old_finished_downloads_leave_the_list_when_asked() {
        let dir = tempfile::tempdir().unwrap();
        let core = Core::start(CoreOptions {
            data_dir: dir.path().join("data"),
            ipc: false,
            clipboard: false,
        })
        .await
        .unwrap();
        let ids: Vec<String> = core
            .add_items(
                (0..4)
                    .map(|i| NewItem {
                        url: format!("https://example.invalid/f{i}.zip"),
                        save_dir: Some(dir.path().join("dl")),
                        ..Default::default()
                    })
                    .collect(),
                StartMode::Later,
            )
            .unwrap()
            .into_iter()
            .map(|i| i.id)
            .collect();
        let day = 86_400_000;
        let set = |id: &str, finished: Option<i64>, pinned: bool| {
            core.with_item(id, |i| {
                i.status = if finished.is_some() {
                    Status::Completed
                } else {
                    Status::Paused
                };
                i.finished_at = finished;
                i.pinned = pinned;
            });
        };
        set(&ids[0], Some(now_ms() - 10 * day), false); // old: goes
        set(&ids[1], Some(now_ms() - day / 2), false); // today: stays
        set(&ids[2], Some(now_ms() - 10 * day), true); // kept: stays
        set(&ids[3], None, false); // unfinished: stays
        assert_eq!(core.remove_old_finished().await, 0, "off by default");
        core.update_settings(&serde_json::json!({"general": {"removeFinishedAfterDays": 7}}))
            .unwrap();
        assert_eq!(core.remove_old_finished().await, 1);
        assert!(core.item(&ids[0]).is_none());
        assert!(ids[1..].iter().all(|id| core.item(id).is_some()));
        core.shutdown().await;
    }

    /// The antivirus found something in the finished file: it failed, but the file is there and
    /// "Delete with the file" has to take it.
    #[test]
    fn a_file_with_a_virus_is_the_downloads_own() {
        let mut item = DownloadItem {
            status: Status::Failed,
            size: Some(5),
            downloaded: 5,
            ..Default::default()
        };
        assert!(!has_its_file(&item));
        item.finished_at = Some(1);
        assert!(has_its_file(&item));
        // Its file was deleted with it, and it was taken out of the trash.
        item.downloaded = 0;
        assert!(!has_its_file(&item));
    }

    /// GHSA-p4jr-mgjh-7vfr: deleting a download with its files removes only what is in its
    /// folder, whatever its name says.
    #[test]
    fn deleting_with_files_stays_in_the_items_folder() {
        let dir = tempfile::tempdir().unwrap();
        let save_dir = dir.path().join("dl");
        std::fs::create_dir_all(&save_dir).unwrap();
        let outside = dir.path().join("precious.txt");
        std::fs::write(&outside, "keep").unwrap();
        let item = |name: &str| DownloadItem {
            file_name: name.into(),
            save_dir: save_dir.clone(),
            status: Status::Completed,
            ..Default::default()
        };
        let mut hostile = vec!["../precious.txt".to_string()];
        hostile.push(outside.to_string_lossy().into_owned());
        for name in &hostile {
            assert!(!file_name_stays_inside(&item(name)), "{name}");
            remove_item_files(&item(name), &FilesOfOthers::default());
            assert!(outside.exists(), "{name} removed a file outside the folder");
        }
        // The item's own file still goes.
        let own = save_dir.join("file.zip");
        std::fs::write(&own, "x").unwrap();
        assert!(file_name_stays_inside(&item("file.zip")));
        remove_item_files(&item("file.zip"), &FilesOfOthers::default());
        assert!(!own.exists());
        // So does its partial file.
        let part = save_dir.join("next.zip.prismpart");
        std::fs::write(&part, "x").unwrap();
        remove_item_files(&item("next.zip"), &FilesOfOthers::default());
        assert!(!part.exists());
    }
}
