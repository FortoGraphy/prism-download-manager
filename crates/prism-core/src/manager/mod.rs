//! The download manager: owns every item, runs jobs, enforces queues and schedules,
//! persists state and publishes [`CoreEvent`]s.
//!
//! Concurrency model: one `parking_lot::Mutex<State>` protects all mutable state and
//! is never held across an `.await`. Jobs run as independent tokio tasks and report
//! back through an outcome channel; a few periodic tasks drive progress events
//! (250 ms), resume checkpoints (2 s) and queue/schedule evaluation (1 s). Each of them
//! sleeps while there is nothing for it to do ([`Wakes`]).

mod adopt;
mod capture;
mod control;
mod crash;
pub mod extract;
mod grab;
mod handoff;
mod holds;
mod jobs;
mod move_files;
mod peek;
mod places;
mod queues;
mod received;
mod remove;
mod remux;
mod replace;
mod seeding;
mod sorting;
mod torrents;
mod unfinished;
mod watch;

pub(crate) use capture::wildcard;
pub use capture::{
    BatchDecision, CaptureDecision, NewItem, ONE_AT_A_TIME_QUEUE, StartMode, VideoDecision,
    VideoEntry, is_video_page, name_from_url,
};
pub use extract::{
    ArchiveNote, ArchiveState, ExtractOutcome, archive_note, is_extractable, open_choice,
    opens_when_finished,
};
pub use handoff::{Handoff, HandoffRange};
pub use holds::{
    Hold, HoldReason, MeteredRules, Network, metered_chosen, metered_declined, metered_let_through,
    wifi_only,
};
pub use jobs::ItemDetails;
pub(crate) use jobs::{engine_config, http_preference, proxy_for};
pub use move_files::MovedFiles;
pub use peek::{PeekProblem, ZipFile};
pub use remove::NOT_DELETED;
pub use remux::{MP4_NO_SPACE, MP4_SKIPPED, ORIGINAL_STAYED};
pub use replace::to_be_replaced;
pub use seeding::Seeding;
pub use unfinished::Unfinished;

use crate::categories;
use crate::db::Db;
use crate::events::*;
use crate::model::*;
use crate::paths;
use crate::settings::Settings;
use anyhow::{Context, Result, anyhow};
use futures_util::FutureExt;
use jobs::{Job, JobOutcome};
use parking_lot::Mutex;
use prism_engine::without_case;
use remove::{remove_item_files, remove_partial_files};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tokio::sync::{Notify, broadcast, mpsc};

/// Number of speed samples kept per item for the details graph (1 sample / 500 ms).
const SPEED_HISTORY: usize = 240;
/// Between two of its samples.
const HISTORY_EVERY: Duration = Duration::from_millis(500);
/// Between two [`CoreEvent::Progress`], unless the app wants fewer.
const PROGRESS_EVERY: Duration = Duration::from_millis(250);
/// A phone saves the state of a running download when this much more of it is there, or this long
/// after the last time: each save keeps its storage awake.
const SAVE_BYTES: u64 = 4 << 20;
const SAVE_EVERY: Duration = Duration::from_secs(10);
/// How long after a row couldn't be written, and with nothing running, it is tried again.
const SAVE_AGAIN: Duration = Duration::from_secs(15);
const NAME_TAKEN: &str = "A file with this name is already here.";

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
    /// Never over mobile data (`true`), or as the app's setting says.
    pub wifi_only: Option<bool>,
}

pub(crate) struct State {
    pub settings: Settings,
    pub items: HashMap<String, DownloadItem>,
    pub categories: Vec<Category>,
    pub queues: Vec<Queue>,
    pub jobs: HashMap<String, Job>,
    /// Items whose job is being made (see [`Core::start_item`]), and whether they were paused
    /// meanwhile.
    pub starting: HashMap<String, bool>,
    pub captures: HashMap<String, capture::PendingCapture>,
    /// Captures confirmed before their server answered.
    pub confirmed: HashMap<String, capture::Confirmed>,
    pub batches: HashMap<String, BatchInfo>,
    pub videos: HashMap<String, VideoCapture>,
    /// Captures, batches and videos whose answer is being carried out.
    answering: HashSet<String>,
    /// Recent yt-dlp probes by page URL (the in-page menu probes, then picks a format).
    pub video_probes: HashMap<String, (std::time::SystemTime, serde_json::Value)>,
    /// Counts [`Core::forget_video_page`]: an answer asked for before it isn't kept.
    pub probes_forgotten: u64,
    pub grabbers: HashMap<String, crate::grabber::CancelFlag>,
    pub speed_history: HashMap<String, VecDeque<u64>>,
    /// The speed shown for each running item (see [`ShownSpeed`]).
    pub shown_speed: HashMap<String, ShownSpeed>,
    /// Items whose row must be persisted at the next checkpoint: written, or deleted when the
    /// item is gone.
    pub dirty: HashSet<String>,
    /// Queues that were running in the previous tick (to detect "queue finished").
    pub queue_was_busy: HashSet<String>,
    /// Queues that downloads are on their way to (see [`Core::expect_in_queues`]).
    pub expected_in: HashSet<String>,
    pub last_schedule_tick: chrono::NaiveDateTime,
    /// The connection and the battery, as the app reports them (see `holds.rs`).
    pub conditions: holds::Conditions,
    /// The ones written down for the next start.
    pub conditions_saved: holds::Conditions,
    /// Jobs that stop because their download may not run now: it waits instead of being paused.
    pub holding: HashSet<String>,
    /// Jobs whose server is silent: they only try again now and then (see `places.rs`).
    pub quiet: HashSet<String>,
    /// Downloads whose server answered again when their place was taken.
    pub answered_late: HashSet<String>,
    /// The servers that were asked in place of a silent one and said nothing either, since
    /// anything came last, and when that was.
    pub in_vain: HashMap<places::Server, places::InVain>,
    /// Servers' answers that a download is about to begin with, by its capture and then by its
    /// own id.
    pub answers: HashMap<String, (std::time::Instant, prism_engine::OpenAnswer)>,
    /// Jobs that have ended, but what became of their download isn't on the list yet: the
    /// download, and the number of its last such job.
    pub ending: HashMap<String, u64>,
    /// The numbers of finished jobs whose files were deleted before their end was told.
    pub dropped: HashSet<u64>,
    /// Finished downloads that are being made into an MP4, and what stops that (`remux.rs`).
    pub converting: HashMap<String, tokio_util::sync::CancellationToken>,
    /// When downloads failed lately (only while the app reports the connection).
    pub failed_at: HashMap<String, Instant>,
    /// When the device last moved to another network.
    pub moved_at: Option<Instant>,
    /// The waiting downloads the app knows of.
    pub reported_holds: HashMap<String, Hold>,
    /// A download was handed over to the system's downloader, now or in an earlier run.
    pub handed_off: bool,
    /// Between two [`CoreEvent::Progress`], see [`Core::set_progress_every`].
    pub progress_every: Duration,
    /// Phones: how much of each running download was there when its state was saved last, and when
    /// that was. See [`Core::checkpoint_due`].
    pub saved_at: HashMap<String, (u64, Instant)>,
}

/// What wakes the background tasks when there is something to do again. A wake that comes while
/// its task is busy counts for its next sleep, so none is lost.
#[derive(Default)]
pub(crate) struct Wakes {
    pub progress: Notify,
    pub rhythm: Notify,
    pub checkpoint: Notify,
    pub queues: Notify,
    /// A download has ended, so another one can have its place.
    pub places: Notify,
    pub seeds: Notify,
    pub session: Notify,
    pub watch: Notify,
}

pub(crate) struct Inner {
    /// The runtime this core was started on, see [`Core::enter`].
    pub runtime: tokio::runtime::Handle,
    pub db: Db,
    pub state: Mutex<State>,
    /// Held from reading a download to writing its row, so an older copy of it never overwrites
    /// a newer one or brings a deleted one back. Taken before `state`.
    pub saving: Mutex<()>,
    /// Held from a change of the settings until it is written and applied, so an older one is
    /// never the last to be. Taken before `state`.
    pub settings_change: Mutex<()>,
    pub events: broadcast::Sender<CoreEvent>,
    pub engine: prism_engine::Engine,
    pub video: prism_video::VideoService,
    pub torrent: torrents::Session,
    /// Finished torrents that go on uploading, by download.
    pub seeds: Mutex<HashMap<String, seeding::Seed>>,
    /// Held while one of them ends: a download of the same torrent waits for it.
    pub seed_ending: tokio::sync::Mutex<()>,
    /// One hand-off to the system's downloader at a time.
    pub handoff: tokio::sync::Mutex<()>,
    pub wake: Arc<Wakes>,
    /// The app ends: no waiting download may take the place of one that stops for it.
    pub closing: std::sync::atomic::AtomicBool,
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
    /// See [`Core::repaired`].
    repair: Mutex<Option<crate::repair::Repair>>,
}

/// Cheap, cloneable handle to the application core.
#[derive(Clone)]
pub struct Core(pub(crate) Arc<Inner>);

impl Core {
    /// The list of downloads was damaged and has been repaired at this start or an earlier one,
    /// and the user doesn't know yet ([`Self::repair_seen`]).
    pub fn repaired(&self) -> Option<crate::repair::Repair> {
        self.0.repair.lock().clone()
    }

    /// The user was told about the repair.
    pub fn repair_seen(&self) {
        if self.0.repair.lock().take().is_some()
            && let Err(e) = crate::repair::forget(&self.0.db)
        {
            tracing::error!("the repair will be told again: {e}");
        }
    }

    /// Open storage, restore state and start background services.
    pub async fn start(opts: CoreOptions) -> Result<Self> {
        Self::begin(opts, HashSet::new(), false).await
    }

    /// [`Self::start`] for an app that still has something on its way to these queues
    /// ([`Self::expect_in_queues`]): one that was running goes on.
    /// For phones, where the system ends the app at any time: schedules missed meanwhile are caught
    /// up with.
    pub async fn start_expecting(opts: CoreOptions, expected_in: HashSet<String>) -> Result<Self> {
        Self::begin(opts, expected_in, true).await
    }

    async fn begin(
        opts: CoreOptions,
        expected_in: HashSet<String>,
        catches_up: bool,
    ) -> Result<Self> {
        std::fs::create_dir_all(&opts.data_dir).context("create data dir")?;
        std::fs::create_dir_all(opts.data_dir.join("logs")).ok();
        let saved =
            crate::repair::open(&opts.data_dir.join("prism.db")).context("open database")?;
        let db = saved.db;
        restrict_permissions(&opts.data_dir);

        let mut settings = Settings::default();
        if let Some(text) = &saved.settings {
            settings = Settings::from_saved(text);
            // The next change writes over what isn't understood: a newer Prism, or a person,
            // may still want it.
            if serde_json::from_str::<Settings>(text).is_err()
                && let Err(e) = db.set_setting("settings-not-understood", text)
            {
                tracing::error!("keep the settings as they were: {e}");
            }
        }
        // A limit left on when Prism closed doesn't slow down the next start (#478).
        if settings.downloads.limiter_off_on_start && settings.downloads.speed_limiter_enabled {
            settings.downloads.speed_limiter_enabled = false;
            if let Err(e) = db.set_setting("settings", &serde_json::to_string(&settings)?) {
                tracing::error!("save settings: {e}");
            }
        }

        // Nothing is lost when something can't be written now: the disk is full, and only an app
        // that starts can help with that. It is written later.
        let mut categories = saved.categories;
        if categories.is_empty() {
            categories = categories::builtin_categories();
            for c in &categories {
                if let Err(e) = db.upsert_category(c) {
                    tracing::error!("save category {}: {e}", c.id);
                }
            }
        }
        remux::remove_unfinished(&db);
        let mut queues = saved.queues;
        if queues.is_empty() {
            let main = Queue::main();
            if let Err(e) = db.upsert_queue(&main) {
                tracing::error!("save queue {}: {e}", main.id);
            }
            queues = vec![main];
        }

        let mut items: HashMap<String, DownloadItem> = HashMap::new();
        // What was running when the app died, to start again with "Continue downloads" (#213).
        let mut interrupted: Vec<(String, bool)> = Vec::new();
        let mut finished = Vec::new();
        let mut unsaved = HashSet::new();
        let conditions = holds::Conditions::load(&db);
        let mut handed_off = false;
        for mut item in saved.downloads {
            let mut changed = handoff::interrupted(&mut item);
            // Anything that was running when the app died is resumable from its checkpoint.
            if item.status.is_active() || item.status == Status::Queued {
                let queued = item.status == Status::Queued;
                // Closed while a whole file was being made into an MP4 (#437): it is finished,
                // there is nothing to download again. It isn't tried once more: the conversion
                // may be what ended the app.
                if !settings.antivirus.enabled && remux::was_cut_short(&item, &settings.video) {
                    item.status = Status::Completed;
                    item.finished_at = Some(now_ms());
                } else {
                    if !queued {
                        finished.extend(crash::finished_file(&item));
                    }
                    handed_off |= handoff::is_handed_off(&item);
                    if !item.trashed && conditions.hold(&item).is_some() {
                        // It waited for the connection, not for the user, and still does.
                        item.status = Status::Queued;
                    } else {
                        if !item.trashed {
                            interrupted.push((item.id.clone(), queued));
                        }
                        item.status = Status::Paused;
                    }
                    crash::claim_only_what_is_saved(&mut item);
                }
                changed = true;
            }
            changed |= extract::interrupted(&mut item);
            if changed && let Err(e) = db.upsert_download(&item) {
                tracing::error!("persist {}: {e}", item.id);
                unsaved.insert(item.id.clone());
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

        let now = chrono::Local::now().naive_local();
        let last_schedule_tick = match catches_up {
            true => queues::last_look(&db, now),
            false => now,
        };
        let state = State {
            settings,
            items,
            categories,
            queues,
            jobs: HashMap::new(),
            captures: HashMap::new(),
            confirmed: HashMap::new(),
            batches: HashMap::new(),
            videos: HashMap::new(),
            answering: HashSet::new(),
            video_probes: HashMap::new(),
            probes_forgotten: 0,
            grabbers: HashMap::new(),
            speed_history: HashMap::new(),
            shown_speed: HashMap::new(),
            dirty: unsaved,
            queue_was_busy: HashSet::new(),
            expected_in,
            starting: HashMap::new(),
            last_schedule_tick,
            conditions: conditions.until_reported(),
            conditions_saved: conditions,
            holding: HashSet::new(),
            quiet: HashSet::new(),
            answered_late: HashSet::new(),
            in_vain: HashMap::new(),
            answers: HashMap::new(),
            ending: HashMap::new(),
            dropped: HashSet::new(),
            converting: HashMap::new(),
            failed_at: HashMap::new(),
            moved_at: None,
            reported_holds: HashMap::new(),
            handed_off,
            progress_every: PROGRESS_EVERY,
            saved_at: HashMap::new(),
        };
        let core = Core(Arc::new(Inner {
            runtime: tokio::runtime::Handle::current(),
            db,
            state: Mutex::new(state),
            saving: Mutex::new(()),
            settings_change: Mutex::new(()),
            events,
            engine,
            video,
            torrent: Default::default(),
            seeds: Default::default(),
            seed_ending: Default::default(),
            handoff: Default::default(),
            wake: Default::default(),
            closing: Default::default(),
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
            repair: Mutex::new(saved.repair),
        }));
        core.apply_runtime_settings();
        interrupted.retain(|(id, _)| !finished.iter().any(|(f, ..)| f == id));
        // After a repair a row can have lost where its part file is up to: that isn't rubbish.
        if !saved.now {
            core.remove_unclaimed_parts(&interrupted);
        }
        core.restore_seeds();
        core.report_finished(&finished);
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
        core.start_seed_loop();
        core.start_session_rest();
        // Torrents that were active need the session; start it lazily in the background. On a
        // phone the first one that may run starts it.
        if !conditions.reported
            && core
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
        core.restore_queues();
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

    /// Enters the core's runtime when the thread is in none. Some callers live outside of any
    /// (the UI thread for tray menus, single-instance callbacks, the shell's other code), and
    /// what they call may start tasks, here and in the engine.
    pub(crate) fn enter(&self) -> Option<tokio::runtime::EnterGuard<'_>> {
        let inside = tokio::runtime::Handle::try_current().is_ok();
        (!inside).then(|| self.0.runtime.enter())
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

    /// Every download of the list, the oldest first.
    pub fn bootstrap_items(&self) -> Vec<DownloadItem> {
        let mut items: Vec<DownloadItem> = self.0.state.lock().items.values().cloned().collect();
        items.sort_by_key(|i| i.added_at);
        items
    }

    pub fn settings(&self) -> Settings {
        self.0.state.lock().settings.clone()
    }

    /// Bytes free on the disk of `path`, which needn't exist yet (`None`: the disk doesn't
    /// tell). A phone's downloads leave some of it free, see [`jobs::PHONE_RESERVE`].
    pub fn free_space(&self, path: &Path) -> Option<u64> {
        platform::available_space(path)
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
        let _one = self.0.settings_change.lock();
        let settings = {
            let mut st = self.0.state.lock();
            let mut s = st.settings.clone();
            s.apply_patch(patch).context("invalid settings")?;
            st.settings = s.clone();
            s
        };
        let json = serde_json::to_string(&settings)?;
        let saved = self.0.db.set_setting("settings", &json);
        // They count until the app ends also when the disk has no room for them.
        self.apply_runtime_settings();
        self.emit(CoreEvent::SettingsChanged(Box::new(settings.clone())));
        saved.context("settings not saved")?;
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
        self.apply_torrent_settings();
        self.0.wake.seeds.notify_one();
        self.0.wake.queues.notify_one();
        self.0.wake.watch.notify_one();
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
        let (r, item, ended) = {
            let _order = self.0.saving.lock();
            let (r, item, ended) = {
                let mut st = self.0.state.lock();
                let item = st.items.get_mut(id)?;
                let was_active = item.status.is_active();
                let r = f(item);
                (r, item.clone(), was_active && !item.status.is_active())
            };
            if let Err(e) = self.0.db.upsert_download(&item) {
                self.save_later(id, &e);
            }
            (r, item, ended)
        };
        self.emit(CoreEvent::ItemUpdated(item));
        self.report_hold_of(id);
        self.0.wake.queues.notify_one();
        if ended {
            self.0.wake.places.notify_one();
        }
        Some(r)
    }

    /// A row that couldn't be written, most likely because the disk is full: the checkpoints try
    /// again until it can.
    pub(super) fn save_later(&self, id: &str, e: &rusqlite::Error) {
        tracing::error!("persist {id}: {e}");
        crate::repair::note_failure(&self.0.data_dir, e);
        self.0.state.lock().dirty.insert(id.to_string());
        self.0.wake.checkpoint.notify_one();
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
    /// downloads not started yet just get the new folder. A file whose name is taken there gets
    /// a number. Running, partly downloaded and torrent downloads stay where they are (their
    /// partial files and seeding are tied to the folder).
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

    /// Moves a finished download's file to `name` in `dir` and returns the name it has there.
    /// Another file with that name stays as it is: a file that only changes its folder gets a
    /// number then, and a new name is refused.
    fn move_finished(
        &self,
        from: &Path,
        dir: &Path,
        name: String,
        renamed: bool,
    ) -> Result<String> {
        let engine = &self.0.engine;
        let suffix = &engine.config().temp_suffix;
        // Another program may take a free name first.
        for _ in 0..64 {
            let mut to = dir.join(&name);
            if !renamed && !prism_engine::same_file(from, &to) {
                match prism_engine::filename::unique_path(dir, &name, suffix, false) {
                    Some(free) => to = free,
                    None => break,
                }
            }
            let moved = engine.move_file(from, &to);
            if moved.map_err(|e| anyhow!("{}", e.user_message()))? {
                let name = to.file_name().map(|n| n.to_string_lossy().into_owned());
                return Ok(name.unwrap_or_default());
            }
            if renamed {
                break;
            }
        }
        Err(anyhow!(NAME_TAKEN))
    }

    /// Whether `path` is the finished file of a download other than `id`.
    fn is_anothers(&self, id: &str, path: &Path) -> bool {
        let others: Vec<PathBuf> = {
            let st = self.0.state.lock();
            st.items
                .values()
                .filter(|o| o.id != id && o.status == Status::Completed && !o.file_name.is_empty())
                .map(DownloadItem::path)
                .collect()
        };
        let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_lowercase());
        others
            .iter()
            .any(|o| name(o) == name(path) && prism_engine::same_file(o, path))
    }

    pub fn update_item(&self, id: &str, mut patch: ItemPatch) -> Result<DownloadItem> {
        let _rt = self.enter();
        let running = self.0.state.lock().jobs.contains_key(id);
        let moves = patch.file_name.is_some() || patch.save_dir.is_some();
        if running && moves {
            return Err(anyhow!("Pause the download before renaming or moving it"));
        }
        let current = self.item(id).ok_or_else(|| anyhow!("unknown item"))?;
        if moves && self.is_seeding(id) {
            return Err(anyhow!("Stop uploading the torrent before moving it"));
        }
        if (moves || patch.url.is_some()) && handoff::is_handed_off(&current) {
            return Err(anyhow!("The system is downloading it right now"));
        }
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
        if current.status == Status::Completed && moves {
            let from = current.path();
            let to_dir = patch.save_dir.as_ref().unwrap_or(&current.save_dir);
            let to_name = sanitize_name(patch.file_name.as_ref().unwrap_or(&current.file_name));
            let to = to_dir.join(&to_name);
            if jobs::torrent_flat(&current) {
                if *to_dir != current.save_dir {
                    move_torrent_files(&self.0.engine, &current, to_dir)?;
                }
            } else if from == to {
                // Nothing moves.
            } else if from.exists() {
                std::fs::create_dir_all(to_dir)?;
                let renamed = to_name != current.file_name;
                patch.file_name = Some(self.move_finished(&from, to_dir, to_name, renamed)?);
            } else if to.exists() && self.is_anothers(id, &to) {
                // Its own file is gone; deleting it would delete the other download's.
                return Err(anyhow!(NAME_TAKEN));
            }
        }
        let limit = patch.speed_limit;
        let connections = patch.connections;
        let wifi = patch.wifi_only;
        let updated = self
            .with_item(id, |item| {
                let was = item.path();
                sorting::chosen(item, &patch);
                if let Some(v) = patch.file_name.map(|v| sanitize_name(&v))
                    && item.file_name != v
                {
                    item.file_name = v;
                    jobs::set_request_name(item);
                }
                if let Some(v) = patch.save_dir {
                    item.save_dir = v;
                }
                if item.path() != was {
                    replace::goes_elsewhere(item);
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
                    jobs::set_request_url(item, &url);
                }
                if patch.username.is_some() || patch.password.is_some() {
                    jobs::set_request_auth(
                        item,
                        patch.username.unwrap_or_default(),
                        patch.password.unwrap_or_default(),
                    );
                }
                holds::set_wifi_only(&mut item.request, wifi);
                item.clone()
            })
            .ok_or_else(|| anyhow!("unknown item"))?;
        if wifi.is_some() {
            self.apply_conditions();
        }
        // Live adjustments of a running job.
        let st = self.0.state.lock();
        if let Some(job) = st.jobs.get(id) {
            if let Some(l) = limit {
                job.set_speed_limit(l);
            }
            if let Some(c) = connections {
                job.set_connections(c);
            }
            if let Some(url) = updated
                .url
                .parse()
                .ok()
                .filter(|_| updated.final_url.is_none())
            {
                job.change_url(url);
            }
        }
        Ok(updated)
    }

    /// Looks at every download without copying the list. `f` must not call the core.
    pub fn each_item(&self, f: impl FnMut(&DownloadItem)) {
        self.0.state.lock().items.values().for_each(f);
    }

    /// The user renamed a download nobody knows the type of yet: the server gives the name its
    /// extension when the download starts.
    pub fn type_later(&self, id: &str) {
        self.with_item(id, |i| {
            let new = i.final_url.is_none() && i.downloaded == 0;
            if new && crate::categories::says_nothing(&i.file_name) {
                jobs::set_untyped(i);
            }
        });
    }

    /// Calls a video what the user called its file. A list that shows titles would go on with the
    /// one from the web, as if the renaming had done nothing.
    pub fn set_title(&self, id: &str, title: &str) -> Option<DownloadItem> {
        self.with_item(id, |i| {
            if let Some(media) = &mut i.media {
                media.title = Some(title.into());
            }
            i.clone()
        })
    }

    /// For a download from a private tab: the page it came from goes out of the list, and with the
    /// finished file also what only the server had to hear (`referer`, cookies). Call it when the
    /// download is added and again when it's finished ([`Self::is_private`]).
    pub fn forget_page(&self, id: &str) {
        self.with_item(id, |i| {
            i.referer = None;
            if let Some(m) = &mut i.media {
                m.page_url = None;
            }
            let done = i.status == Status::Completed;
            if let Some(r) = i.request.as_mut().and_then(|r| r.as_object_mut()) {
                r.insert("private".into(), true.into());
                if done {
                    for key in ["referer", "cookies", "context"] {
                        r.remove(key);
                    }
                }
            }
        });
    }

    /// A finished video keeps nothing of the browser's session (see `forget_credentials`). The
    /// ones that finished before that lose theirs here.
    pub fn forget_video_sign_ins(&self) {
        for mut item in self.bootstrap_items() {
            if item.status == Status::Completed && forget_video_sign_in(&mut item) {
                self.with_item(&item.id, forget_video_sign_in);
            }
        }
    }

    /// The browser's cookies for the next try of a download.
    pub fn set_sign_in(&self, id: &str, cookies: &str) {
        self.with_item(id, |i| {
            let video = i.kind == ItemKind::Video;
            let Some(request) = i.request.as_mut().and_then(|r| r.as_object_mut()) else {
                return;
            };
            if !video {
                request.insert("cookies".into(), cookies.into());
                return;
            }
            let context = request.entry("context").or_insert_with(|| ().into());
            if context.is_null() {
                *context = serde_json::json!({});
            }
            if let Some(context) = context.as_object_mut() {
                context.insert("cookies".into(), cookies.into());
            }
        });
    }

    /// See [`Self::forget_page`].
    pub fn is_private(item: &DownloadItem) -> bool {
        (item.request.as_ref()).is_some_and(|r| r.get("private") == Some(&true.into()))
    }

    // ----- start / pause / delete --------------------------------------------------------------

    /// Start items immediately (bypassing queue limits), like IDM's "Resume". With a limit of
    /// downloads at once (Settings › Downloads) those past it wait as queued, and `admit`
    /// starts them as slots free up (#112).
    pub fn start_items(&self, ids: &[String]) {
        let _rt = self.enter();
        self.ask_servers_of(ids);
        for id in ids {
            self.start_or_fail(id, false);
        }
    }

    /// Starts the ones waiting for their turn, as far as there are places for them.
    pub(super) fn start_waiting(&self, ids: &[String]) {
        let _rt = self.enter();
        for id in ids {
            // Nobody after this one gets a place either.
            if self.0.state.lock().is_full() {
                return;
            }
            self.start_or_fail(id, true);
        }
    }

    fn start_or_fail(&self, id: &str, its_turn: bool) {
        if let Err(e) = self.start_one(id, its_turn) {
            tracing::warn!("start {id}: {e:#}");
            self.with_item(id, |i| {
                i.status = Status::Failed;
                i.error = Some(format!("{e:#}"));
            });
        }
    }

    pub(crate) fn start_item(&self, id: &str) -> Result<()> {
        self.start_one(id, false)
    }

    /// Starts a download, or leaves it waiting when every place is taken. `its_turn`: nobody asked
    /// for it now, it waited, and keeps to the limit of its queue too.
    fn start_one(&self, id: &str, its_turn: bool) -> Result<()> {
        if self.hold_new(id) {
            return Ok(());
        }
        let item = {
            let mut guard = self.0.state.lock();
            let st = &mut *guard;
            // Two callers at once (a click and the queue) must not make two jobs for one file.
            if st.starting.contains_key(id) {
                return Ok(());
            }
            if let Some(job) = st.jobs.get(id) {
                // Paused a moment ago and still stopping: it goes on once it has stopped.
                let wanted = |i: &DownloadItem| {
                    !i.trashed && job.stopping() && job.progress(i).status != Status::Processing
                };
                if !its_turn && st.items.get(id).is_some_and(wanted) {
                    st.holding.insert(id.to_string());
                }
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
            // It is all here and only being checked.
            if item.status == Status::Processing && st.ending.contains_key(id) {
                return Ok(());
            }
            // Paused since its turn came.
            if its_turn && item.status != Status::Queued {
                return Ok(());
            }
            // The place is taken here, in one step with the counting: whoever counts next, a
            // click, the queues or a server that answers again, counts this one too.
            if st.is_full() || (its_turn && st.queue_is_full(&item)) {
                if item.status == Status::Queued || item.status.is_active() {
                    return Ok(());
                }
                if let Some(i) = st.items.get_mut(id) {
                    i.status = Status::Queued;
                    i.error = None;
                }
                drop(guard);
                self.with_item(id, |_| ());
                return Ok(());
            }
            // Whatever the server of its last job did.
            st.quiet.remove(id);
            st.starting.insert(id.to_string(), false);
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
            let paused = st.starting.remove(id).unwrap_or(false);
            let job = job?;
            // What happened while the job was made: the download was deleted, paused, or its
            // connection went away.
            let Some(i) = st.items.get(id) else {
                job.cancel(true);
                return Ok(());
            };
            if paused || i.trashed {
                job.pause();
            } else if st.conditions.hold(i).is_some() {
                job.pause();
                st.holding.insert(id.to_string());
            }
            st.jobs.insert(id.to_string(), job);
        }
        self.0.wake.progress.notify_one();
        self.0.wake.checkpoint.notify_one();
        self.0.wake.queues.notify_one();
        platform_keep_awake(self);
        Ok(())
    }

    /// Whether the item has a newer job than `serial`.
    pub(crate) fn started_again(&self, id: &str, serial: u64) -> bool {
        has_newer_job(&self.0.state.lock(), id, serial)
    }

    pub fn pause_items(&self, ids: &[String]) {
        self.stop_converting(Some(ids));
        for id in ids {
            let job_exists = {
                let mut st = self.0.state.lock();
                // Also one that stops for the connection already: paused, it stays paused.
                st.holding.remove(id);
                if let Some(paused) = st.starting.get_mut(id) {
                    *paused = true;
                    true
                } else if let Some(job) = st.jobs.get(id) {
                    job.pause();
                    true
                } else {
                    // Queued/idle items simply leave the queue's waiting list, in one step with
                    // the look above: the queue may be about to start it.
                    if let Some(i) = st.items.get_mut(id)
                        && i.status == Status::Queued
                        && !handoff::is_handed_off(i)
                    {
                        i.status = Status::Paused;
                    }
                    false
                }
            };
            if !job_exists {
                self.with_item(id, |_| ());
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
        let _rt = self.enter();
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

    /// Whether [`Self::remove_just_finished`] has anything to wait for: that setting is on, and a
    /// finished download is in the list that would go.
    pub fn finished_leave(&self, shown: impl Fn(&str) -> bool) -> bool {
        let may = |i: &DownloadItem| {
            i.status == Status::Completed && !i.trashed && !i.pinned && i.finished_at.is_some()
        };
        self.settings().general.remove_finished_at_once
            && self
                .0
                .state
                .lock()
                .items
                .values()
                .any(|i| may(i) && !shown(&i.id))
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
        // One that still uploads isn't done with yet; it goes once that ends.
        let uploading: HashSet<String> = self.0.seeds.lock().keys().cloned().collect();
        let old: Vec<String> = {
            let st = self.0.state.lock();
            st.items
                .values()
                .filter(|i| {
                    i.status == Status::Completed
                        && !i.trashed
                        && !i.pinned
                        && !uploading.contains(&i.id)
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
        let mut torrents = remove::TorrentFiles::default();
        for id in ids {
            let Some(item) = self.item(id) else { continue };
            // Bytes the system brought may just be going into its part file.
            let (item, _taken) = if handoff::is_handed_off(&item) {
                let one = self.0.handoff.lock().await;
                let Some(item) = self.item(id) else { continue };
                (item, Some(one))
            } else {
                (item, None)
            };
            let leaving_list = !use_trash || item.trashed;
            self.end_seed(id).await;
            // An MP4 made of it isn't wanted any more, and its files must be let go.
            let converting = self.stop_converting(Some(std::slice::from_ref(id)));
            self.converting_ended(&converting).await;
            // Read before anything is deleted: what is gone can't be compared any more.
            let others = delete_files.then(|| self.all_files_of_others(&item, &mut torrents));
            let torrent = item.kind == ItemKind::Torrent;
            let mut item = item;
            if leaving_list || delete_files {
                item = self.drop_job(id, delete_files).unwrap_or(item);
            } else {
                // Into the trash: pause (not cancel) so the resume point is saved and the
                // download continues where it stopped once it is restored.
                {
                    let mut st = self.0.state.lock();
                    st.holding.remove(id);
                    if let Some(job) = st.jobs.get(id) {
                        job.pause();
                    }
                }
            }
            let left = match others {
                // A torrent leaves the session, or it keeps its files open and the next start
                // loads it again (#428). Restored, it is added again and its data checked.
                others if torrent => self.forget_torrent(&item, others).await,
                Some(others) => remove_item_files(&item, &others),
                // A partial file can't be resumed once its item is gone: don't leave it behind.
                None if leaving_list && item.status != Status::Completed => {
                    remove_partial_files(&item, &self.files_of_others(&item))
                }
                None => Vec::new(),
            };
            self.remove_again(left);
            if !leaving_list {
                self.with_item(id, |i| {
                    i.trashed = true;
                    handoff::clear(i);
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
                {
                    let _order = self.0.saving.lock();
                    {
                        let mut st = self.0.state.lock();
                        st.items.remove(id);
                        st.holding.remove(id);
                    }
                    if let Err(e) = self.0.db.delete_download(id) {
                        self.save_later(id, &e);
                    }
                }
                removed.push(id.clone());
            }
        }
        if !removed.is_empty() {
            self.emit(CoreEvent::ItemsRemoved(removed));
            self.report_holds();
            self.0.wake.queues.notify_one();
        }
        Ok(())
    }

    /// Whether the files of the torrent `id`, about to be added, go straight into its save folder
    /// (Settings › Connection, #487), noted with the item so a later start, "Download again" and
    /// deleting it find them. A torrent gets its own folder all the same when a file there, or
    /// one of another such torrent that is still downloading, has a name of its files: the
    /// session would write over it. `taken` is somebody else's file it would write over where
    /// torrents go otherwise: then it can't be added, and nothing is noted.
    pub(crate) fn place_torrent(
        &self,
        id: &str,
        meta: &prism_torrent::TorrentMeta,
        taken: Option<PathBuf>,
    ) -> Result<bool> {
        let mut st = self.0.state.lock();
        let wanted = st.settings.connection.torrent_no_folder && meta.files.len() > 1;
        let Some(item) = st.items.get(id) else {
            return Ok(false);
        };
        // Decided before, or added by a Prism that always made a folder.
        let request = item.request.as_ref();
        if request.is_some_and(|r| r.get("flat").is_some() || r.get("infoHash").is_some()) {
            return Ok(jobs::torrent_flat(item));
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
                .map(|p| without_case(&p))
                .collect();
            !mine.is_empty()
                && !mine
                    .iter()
                    .any(|p| taken(p) || others.contains(&without_case(p)))
        };
        if let Some(path) = taken.filter(|_| !flat) {
            return Err(anyhow!("{}", jobs::name_taken(&path)));
        }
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
        Ok(flat)
    }

    /// Whether another download in the list (not in the trash) has this torrent in the session:
    /// one that isn't finished, or a finished one that uploads it.
    pub(crate) fn torrent_in_use(&self, hash: &str, but: &str) -> bool {
        self.seeded_by_another(hash, but)
            || self
                .0
                .state
                .lock()
                .items
                .values()
                .any(|i| i.id != but && i.status != Status::Completed && has_torrent(i, hash))
    }

    /// The download in the list (not in the trash) that has this torrent.
    pub fn listed_torrent(&self, info_hash: &str) -> Option<String> {
        let st = self.0.state.lock();
        let mut same: Vec<&DownloadItem> = st
            .items
            .values()
            .filter(|i| has_torrent(i, info_hash))
            .collect();
        same.sort_by_key(|i| std::cmp::Reverse(i.added_at));
        same.first().map(|i| i.id.clone())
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

    /// Download again from scratch (keeps settings, discards data). A finished file stays until the
    /// new one is whole, also when that never happens.
    pub fn redownload(&self, id: &str) -> Result<()> {
        let _rt = self.enter();
        // As in `delete_items`, but this can't wait.
        let _taken = match self.item(id) {
            Some(i) if handoff::is_handed_off(&i) => {
                let one = self.0.handoff.try_lock();
                Some(one.map_err(|_| anyhow!("The download is busy. Try again in a moment."))?)
            }
            _ => None,
        };
        self.stop_converting(Some(&[id.to_string()]));
        let item = self.drop_job(id, true);
        let item = item.ok_or_else(|| anyhow!("unknown item"))?;
        // Received from another device: there's no address to fetch it from again, and its file
        // must stay.
        if item.kind == ItemKind::Received {
            return Err(anyhow!("A received file can't be downloaded again"));
        }
        let others = self.all_files_of_others(&item, &mut Default::default());
        let path = item.path();
        // A torrent writes into its files themselves.
        let keeps = replace::is_again(&item)
            || item.status == Status::Completed
                && item.kind != ItemKind::Torrent
                && remove::file_name_stays_inside(&item)
                && !others.has(&path)
                && path.symlink_metadata().is_ok_and(|m| m.is_file());
        self.remove_again(if keeps {
            remove_partial_files(&item, &others)
        } else {
            remove_item_files(&item, &others)
        });
        self.with_item(id, |i| {
            if keeps {
                replace::keep_until_whole(i);
            }
            i.downloaded = 0;
            i.resume = None;
            i.status = Status::Idle;
            i.error = None;
            i.finished_at = None;
            i.trashed = false;
            extract::clear_note(i);
            handoff::clear(i);
            holds::forget_let_through(i);
        });
        // Its new part file may get the old one's name: what the old one had must not come back
        // when the power goes out now (see `crash.rs`).
        self.0.db.checkpoint();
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
            progress: st.progress_of(&item).map(|mut p| {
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
                let id = outcome.id.clone();
                // Making a large file into an MP4 must not delay what other downloads report.
                let long = matches!(&outcome.result, jobs::JobResult::Completed { path, .. }
                    if remux::format(path, &core.0.state.lock().settings.video).is_some());
                let worker = core.clone();
                let work = async move {
                    let work = std::panic::AssertUnwindSafe(worker.handle_outcome(outcome));
                    if work.catch_unwind().await.is_err() {
                        // A bug one download met: the others still need this task to end.
                        worker.0.state.lock().ending.remove(&id);
                        worker.with_item(&id, |i| {
                            if i.status.is_active() {
                                i.status = Status::Failed;
                                i.error = Some(jobs::CRASHED.into());
                            }
                        });
                    }
                };
                if long {
                    tokio::spawn(work);
                } else {
                    work.await;
                }
            }
        });
        // Live progress at 4 Hz (or slower, on a phone), speed history at 2 Hz, while something
        // runs.
        let core = self.clone();
        tokio::spawn(async move {
            let mut every = core.0.state.lock().progress_every;
            let mut tick = tokio::time::interval(every);
            let mut unsampled = Duration::ZERO;
            loop {
                while core.0.state.lock().jobs.is_empty() {
                    core.0.wake.progress.notified().await;
                    tick.reset();
                }
                tokio::select! {
                    _ = tick.tick() => {}
                    // Another rhythm. It begins now.
                    _ = core.0.wake.rhythm.notified() => {
                        every = core.0.state.lock().progress_every;
                        tick = tokio::time::interval(every);
                        // A phone may stop the app for an hour.
                        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                        tick.tick().await;
                    }
                }
                unsampled += every;
                let samples = unsampled.as_millis() / HISTORY_EVERY.as_millis();
                unsampled -= HISTORY_EVERY * samples as u32;
                core.answered_again();
                core.progress_tick(samples as usize);
            }
        });
        // Checkpoints every 2 s while something runs, and at once when a download's file has
        // been made: without a resume state nothing on the disk belongs to it.
        let core = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(2));
            loop {
                let (running, unsaved) = {
                    let st = core.0.state.lock();
                    (!st.jobs.is_empty(), !st.dirty.is_empty())
                };
                if !running && !unsaved {
                    core.0.wake.checkpoint.notified().await;
                    tick.reset();
                    continue;
                }
                tokio::select! {
                    _ = tick.tick(), if running => {}
                    // Only what the disk had no room for, or a last bit of progress.
                    _ = tokio::time::sleep(SAVE_AGAIN), if !running => {}
                    _ = core.0.wake.checkpoint.notified() => {}
                }
                if core.on_a_phone() {
                    core.checkpoint_due().await;
                } else {
                    core.checkpoint().await;
                }
            }
        });
        // Queue admission and schedules every second while something runs or waits for its turn,
        // else when the next schedule is due.
        let core = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(1));
            loop {
                match core.queue_rest() {
                    // Its processor is awake now. Nothing else wakes this: a second is short, and
                    // what starts wakes the queues too.
                    None if core.on_a_phone() => {
                        tokio::select! {
                            _ = tick.tick() => {}
                            _ = core.0.wake.places.notified() => {}
                        }
                    }
                    None => {
                        tick.tick().await;
                    }
                    Some(rest) => {
                        tokio::select! {
                            _ = core.0.wake.queues.notified() => {}
                            _ = tokio::time::sleep(rest) => {}
                        }
                        tick.reset();
                    }
                }
                core.queue_tick();
            }
        });
    }

    /// How often [`CoreEvent::Progress`] comes while something runs: four times a second, unless
    /// the app says otherwise. For phones, where each one costs a wake-up and a redrawn screen.
    /// The next one comes at once. Speeds are averages over time, so they stay the same.
    pub fn set_progress_every(&self, every: Duration) {
        let every = every.clamp(Duration::from_millis(100), Duration::from_secs(5));
        if std::mem::replace(&mut self.0.state.lock().progress_every, every) != every {
            self.0.wake.rhythm.notify_one();
        }
    }

    /// `samples`: how many belong into the speed history for the time since the last one.
    fn progress_tick(&self, samples: usize) {
        // Sent while the state is locked: a job that finishes meanwhile (handle_outcome takes the
        // same lock to remove it) announces its end only after this progress, never before it
        // (#41: late progress kept a finished row "downloading").
        let mut st = self.0.state.lock();
        // A row is written again only when there is something new to write.
        let phone = st.conditions.reported;
        let progress: Vec<Progress> = {
            let mut out = Vec::new();
            let ids: Vec<String> = st.jobs.keys().cloned().collect();
            for id in ids {
                let Some(mut p) = st.items.get(&id).and_then(|item| st.progress_of(item)) else {
                    continue;
                };
                if samples > 0 {
                    let h = st.speed_history.entry(id.clone()).or_default();
                    h.extend(std::iter::repeat_n(p.speed, samples));
                    while h.len() > SPEED_HISTORY {
                        h.pop_front();
                    }
                }
                st.shown_speed
                    .entry(id.clone())
                    .or_default()
                    .apply(&mut p, std::time::Instant::now());
                let mut changed = !phone;
                if let Some(item) = st.items.get_mut(&id) {
                    changed |= item.downloaded != p.downloaded;
                    item.downloaded = p.downloaded;
                    if p.size.is_some() {
                        changed |= item.size != p.size;
                        item.size = p.size;
                    }
                    if item.status != p.status && p.status.is_active() {
                        changed = true;
                        item.status = p.status;
                    }
                }
                if changed {
                    st.dirty.insert(id.clone());
                }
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
        self.checkpoint_of(jobs).await;
        self.save_dirty(|_, _| true);
    }

    /// [`Self::checkpoint`] on a phone, every two seconds: only the downloads that have no state
    /// yet, and those that got [`SAVE_BYTES`] since their last one, or anything at all in
    /// [`SAVE_EVERY`]. Everything is saved at once when the app goes to the background, when the
    /// network changes, and each download when it stops.
    async fn checkpoint_due(&self) {
        let jobs: Vec<(String, Job)> = {
            let mut guard = self.0.state.lock();
            let st = &mut *guard;
            st.saved_at.retain(|id, _| st.jobs.contains_key(id));
            let due = |id: &String| {
                let now = st.items.get(id).map_or(0, |i| i.downloaded);
                st.saved_at.get(id).is_none_or(|(then, at)| {
                    // Started over: less than there was.
                    now < *then
                        || now - then >= SAVE_BYTES
                        || (now > *then && at.elapsed() >= SAVE_EVERY)
                })
            };
            st.jobs
                .iter()
                .filter(|(id, _)| due(id))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect()
        };
        let due: HashSet<String> = jobs.iter().map(|(id, _)| id.clone()).collect();
        self.checkpoint_of(jobs).await;
        self.save_dirty(|st, id| due.contains(id) || !st.jobs.contains_key(id));
    }

    async fn checkpoint_of(&self, jobs: Vec<(String, Job)>) {
        for (id, job) in jobs {
            let there = self.item(&id).map_or(0, |i| i.downloaded);
            let state = job.checkpoint().await;
            // One without a state (its file isn't made yet) is asked again. A torrent keeps its
            // own, and so does a video that yt-dlp downloads: only the row is written.
            let has_none = match &job {
                Job::Engine(_) => false,
                Job::Video(_) => there > 0,
                Job::Torrent(_) => true,
            };
            if state.is_some() || has_none {
                let mut st = self.0.state.lock();
                st.saved_at.insert(id.clone(), (there, Instant::now()));
            }
            if let Some(resume) = state {
                self.keep_resume(&id, &job, resume);
            }
        }
    }

    /// Writes the rows that changed since they were written, as far as `which` picks them.
    fn save_dirty(&self, which: impl Fn(&State, &String) -> bool) {
        let _order = self.0.saving.lock();
        let (ids, dirty, gone) = {
            let mut guard = self.0.state.lock();
            let st = &mut *guard;
            let all = std::mem::take(&mut st.dirty);
            let (ids, later): (HashSet<String>, HashSet<String>) =
                all.into_iter().partition(|id| which(st, id));
            st.dirty = later;
            let (dirty, gone): (Vec<&String>, Vec<&String>) =
                ids.iter().partition(|id| st.items.contains_key(*id));
            let dirty: Vec<DownloadItem> =
                dirty.into_iter().map(|id| st.items[id].clone()).collect();
            let gone: Vec<String> = gone.into_iter().cloned().collect();
            (ids, dirty, gone)
        };
        if !ids.is_empty()
            && let Err(e) = self.0.db.save_downloads(&dirty, &gone)
        {
            tracing::error!("checkpoint failed: {e}");
            crate::repair::note_failure(&self.0.data_dir, &e);
            self.0.state.lock().dirty.extend(ids);
        }
    }

    /// What `job` has on the disk, unless it is no longer the download's job: started again from
    /// zero meanwhile, the download has a new part file, where the old state would claim bytes
    /// that were never written.
    fn keep_resume(&self, id: &str, job: &Job, resume: serde_json::Value) {
        let mut st = self.0.state.lock();
        if st.jobs.get(id).is_some_and(|j| j.serial() == job.serial())
            && let Some(item) = st.items.get_mut(id)
            && item.resume.as_ref() != Some(&resume)
        {
            item.resume = Some(resume);
            st.dirty.insert(id.to_string());
        }
    }

    /// A download's file is in its place: the antivirus looks at it, then the download is
    /// completed and what follows is done (statistics, sounds, extracting, opening).
    pub(super) async fn finish_item(&self, id: &str, path: PathBuf, size: u64) {
        // Downloaded again meanwhile (or waiting for that): this file is gone, and what happens
        // to the download is another job's to say. In the trash it still is what it was.
        let begun = self.item(id).map(|i| i.last_try_at);
        let still = |i: &DownloadItem| {
            Some(i.last_try_at) == begun && (i.status == Status::Processing || i.trashed)
        };
        let path = self.sort_named(id, path).await;
        let file_name = path.file_name().map(|n| n.to_string_lossy().into_owned());
        let ours = self.with_item(id, |i| {
            // Looked at in one step with the change: "Download again" that has cleared it and is
            // about to start it would find it finished, and never start.
            if !still(i) {
                return false;
            }
            if let Some(name) = file_name {
                i.file_name = name;
            }
            if let Some(dir) = path.parent() {
                i.save_dir = dir.to_path_buf();
            }
            i.size = Some(size);
            i.downloaded = size;
            i.resume = None;
            replace::has_its_file(i);
            true
        });
        if ours == Some(false) {
            return;
        }
        let again = || {
            let st = self.0.state.lock();
            st.jobs.contains_key(id)
                || st.starting.contains_key(id)
                || st.items.get(id).is_some_and(|i| !still(i))
        };
        let av = self.settings().antivirus;
        // A torrent without a folder of its own: its files are scanned and marked one by one,
        // there's nothing else to point at (#487).
        let flat = self
            .item(id)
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
        if again() {
            return;
        }
        let clean = matches!(
            scan,
            crate::antivirus::ScanResult::Clean | crate::antivirus::ScanResult::Skipped
        );
        let converted = if clean {
            self.remux_download(id, &path, size).await
        } else {
            None
        };
        if again() {
            return;
        }
        // Into the trash together with its file meanwhile: it is as that left it.
        if self.item(id).is_some_and(|i| i.trashed) && converted.is_none() && !path.exists() {
            return;
        }
        let path = converted.as_ref().map_or(path, |r| r.path.clone());
        let error = match &scan {
            crate::antivirus::ScanResult::Infected { detail } => {
                Some(format!("Antivirus: threat detected\n{detail}"))
            }
            _ => None,
        };
        let item = self.with_item(id, |i| {
            if !still(i) {
                return None;
            }
            if let Some(remux) = &converted {
                if let Some(name) = path.file_name() {
                    i.file_name = name.to_string_lossy().into_owned();
                }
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
                holds::forget_answer(i);
                #[cfg(unix)]
                if i.kind == ItemKind::Video {
                    // Tools can leave the output executable; a video never should be.
                    use std::os::unix::fs::PermissionsExt;
                    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644));
                }
            }
            Some(i.clone())
        });
        if let Some(item) = item.flatten() {
            if item.kind == ItemKind::Torrent {
                self.after_torrent(&item).await;
            }
            if item.status == Status::Completed {
                self.takes_its_place(id).await;
            }
            let s = self.settings();
            if item.status == Status::Completed
                && s.downloads.mark_of_the_web
                && (converted.is_some() || !matches!(item.kind, ItemKind::Http | ItemKind::Ftp))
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
                    self.cleanup_remux(id, result);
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
    }

    async fn handle_outcome(&self, mut outcome: JobOutcome) {
        let id = outcome.id.clone();
        // A job can end before `start_item` has put it on the list.
        while self.0.state.lock().starting.contains_key(&id) {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        // It was finished, but its files were deleted before that was told here.
        if self.0.state.lock().dropped.remove(&outcome.serial) {
            outcome.result = jobs::JobResult::Cancelled;
        }
        let failed = matches!(outcome.result, jobs::JobResult::Failed { .. });
        // It stopped because it may not run now, not because someone paused it; or its
        // connection was gone with the old network.
        let (held, item) = {
            let mut st = self.0.state.lock();
            if has_newer_job(&st, &id, outcome.serial) {
                // "Download again" while it ran: the old job's end says nothing about the new one.
                return;
            }
            st.jobs.remove(&id);
            st.quiet.remove(&id);
            st.ending.insert(id.clone(), outcome.serial);
            let held = st.holding.remove(&id);
            let held = held || (failed && holds::failed_by_a_move(&mut st, &id));
            if !held {
                st.answered_late.remove(&id);
            }
            // In one step: whoever starts it from now on goes on from what it has, and nothing
            // is written over what the new job says.
            let item = st.items.get_mut(&id).map(|i| {
                note_end(i, &outcome.result, held);
                i.clone()
            });
            (held, item)
        };
        // Not when a newer job of it has ended meanwhile, whose file is still being checked.
        let ended = || {
            let mut st = self.0.state.lock();
            if st.ending.get(&id) == Some(&outcome.serial) {
                st.ending.remove(&id);
            }
        };
        self.0.wake.queues.notify_one();
        self.0.wake.places.notify_one();
        self.0.wake.session.notify_one();
        platform_keep_awake(self);
        match outcome.result {
            jobs::JobResult::Completed { path, size } => {
                self.finish_item(&id, path, size).await;
                self.note_ended(true);
            }
            jobs::JobResult::Cancelled => self.note_ended(false),
            _ => {
                self.with_item(&id, |_| ());
                if !held {
                    self.note_ended(failed);
                }
                if held || !failed {
                    ended();
                    if held {
                        // Perhaps it may run again by now.
                        self.admit();
                    }
                } else if let Some(item) = item {
                    let s = self.settings();
                    if s.sounds.enabled && s.sounds.on_failed {
                        self.emit(CoreEvent::PlaySound {
                            kind: "failed".into(),
                        });
                    }
                    self.emit(CoreEvent::Failed(item));
                }
            }
        }
        // Persist immediately: completion/failure must survive a crash right after.
        {
            let _order = self.0.saving.lock();
            if let Some(item) = self.item(&id)
                && let Err(e) = self.0.db.upsert_download(&item)
            {
                self.save_later(&id, &e);
            }
        }
        ended();
    }

    /// Waits until a download's job has ended and the list says what became of it. False when
    /// that takes longer than `limit`.
    pub(super) async fn job_ended(&self, id: &str, limit: Duration) -> bool {
        let begun = Instant::now();
        loop {
            {
                let st = self.0.state.lock();
                if !st.jobs.contains_key(id) && !st.ending.contains_key(id) {
                    return true;
                }
            }
            if begun.elapsed() > limit {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    // ----- torrent & clipboard ------------------------------------------------------------------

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
        self.0.closing.store(true, Ordering::Release);
        let ids: Vec<String> = self.0.state.lock().jobs.keys().cloned().collect();
        self.checkpoint().await;
        self.pause_items(&ids);
        // An MP4 being made isn't waited for either: the original stays.
        let converting = self.stop_converting(None);
        // Give jobs a moment to flush and report, and their ends to be written down (not to the
        // antivirus, that can take minutes).
        let stopped = || {
            let st = self.0.state.lock();
            let checked = |id: &String| {
                st.items.get(id).map(|i| i.status) == Some(Status::Processing)
                    && !converting.contains(id)
            };
            st.jobs.is_empty() && st.converting.is_empty() && st.ending.keys().all(checked)
        };
        for _ in 0..20 {
            if stopped() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        self.checkpoint().await;
        self.close_seeds();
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
    st.starting.contains_key(id) || st.jobs.get(id).is_some_and(|j| j.serial() != serial)
}

/// What a job that ended leaves in its item. `held`: it only waits until it may go on.
fn note_end(i: &mut DownloadItem, result: &jobs::JobResult, held: bool) {
    let resume = match result {
        jobs::JobResult::Completed { path, .. } => {
            i.status = Status::Processing;
            // At once: whoever deletes it now has to find its own file, not another one.
            if let (Some(dir), Some(name)) = (path.parent(), path.file_name()) {
                i.save_dir = dir.to_path_buf();
                i.file_name = name.to_string_lossy().into_owned();
            }
            return;
        }
        jobs::JobResult::Cancelled => return,
        jobs::JobResult::Paused { resume } => resume,
        jobs::JobResult::Failed { resume, .. } => resume,
    };
    if resume.is_some() {
        i.resume = resume.clone();
    }
    match result {
        jobs::JobResult::Failed {
            error, resumable, ..
        } if !held => {
            i.status = Status::Failed;
            i.error = Some(error.clone());
            i.resumable = resumable.or(i.resumable);
        }
        _ if i.status == Status::Completed => {}
        _ if held && !i.trashed => i.status = Status::Queued,
        _ => i.status = Status::Paused,
    }
}

fn platform_keep_awake(core: &Core) {
    let busy = !core.0.state.lock().jobs.is_empty();
    platform::set_keep_awake(busy);
}

use crate::platform;

/// Whether the item is this torrent, and not in the trash.
fn has_torrent(item: &DownloadItem, hash: &str) -> bool {
    item.kind == ItemKind::Torrent
        && !item.trashed
        && jobs::torrent_hash(item).is_some_and(|h| h.eq_ignore_ascii_case(hash))
}

/// Make a user-typed file name safe for every supported file system.
pub fn sanitize_name(name: &str) -> String {
    prism_engine::filename::sanitize(name)
}

/// Moves the files of a finished torrent without a folder of its own (#487) to `to`, one by one,
/// or none of them when something there has the name of one.
fn move_torrent_files(engine: &prism_engine::Engine, item: &DownloadItem, to: &Path) -> Result<()> {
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
    for (n, (a, b)) in files.iter().enumerate() {
        let folder = b.parent().map_or(Ok(()), std::fs::create_dir_all);
        let error = match folder.map(|()| engine.move_file(a, b)) {
            Ok(Ok(true)) => continue,
            Ok(Ok(false)) => anyhow!("{} already exists", b.display()),
            Ok(Err(e)) => anyhow!("{}", e.user_message()),
            Err(e) => {
                let message = e.to_string();
                anyhow!(
                    "{}",
                    prism_engine::EngineError::Io { message }.user_message()
                )
            }
        };
        // All of them or none: the others go back.
        for (a, b) in files[..n].iter().rev() {
            if !engine.move_file(b, a).unwrap_or(false) {
                tracing::error!("{} stays where it was moved", b.display());
            }
        }
        remove_empty_folders(files[..=n].iter().map(|(_, b)| b), to);
        return Err(error);
    }
    remove_empty_folders(files.iter().map(|(a, _)| a), &item.save_dir);
    Ok(())
}

/// The folders between `top` and the files that are empty now (`remove_dir` leaves the others
/// alone).
fn remove_empty_folders<'a>(files: impl Iterator<Item = &'a PathBuf>, top: &Path) {
    for file in files {
        for dir in file.ancestors().skip(1).take_while(|d| *d != top) {
            let _ = std::fs::remove_dir(dir);
        }
    }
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

    /// Puts the shown speed, and the time left that goes with it, into `p`. One that only tries
    /// again or puts its file together has neither: what came a moment ago is still in the average.
    fn show(&self, p: &mut Progress) {
        if matches!(p.status, Status::Retrying | Status::Processing) {
            return;
        }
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

/// The browser's session that a video was added with. Whether there was one.
fn forget_video_sign_in(item: &mut DownloadItem) -> bool {
    let request = item.request.as_mut();
    let context = request.and_then(|r| r.get_mut("context")?.as_object_mut());
    context.is_some_and(|c| c.remove("cookies").is_some_and(|v| !v.is_null()))
}

/// Build the report link from the bytes on disk, never the expected checksum.
/// Reads the file synchronously, so call from a blocking worker.
pub fn virustotal_report_url(item: &DownloadItem) -> Result<String> {
    anyhow::ensure!(
        item.status.is_finished() && !item.trashed && remove::file_name_stays_inside(item),
        "Choose a finished download"
    );
    if item.kind == ItemKind::Torrent {
        anyhow::ensure!(
            jobs::torrent_layout(item).is_some_and(|meta| meta.files.len() == 1),
            "Choose a single file"
        );
    }
    let path = item.path();
    let before = path.symlink_metadata()?;
    anyhow::ensure!(before.is_file(), "Choose a regular file");
    let hash = prism_video::tools::sha256_file(&path)?;
    let after = path.symlink_metadata()?;
    anyhow::ensure!(
        after.is_file()
            && before.len() == after.len()
            && before.modified().ok() == after.modified().ok(),
        "The file changed while it was being read"
    );
    Ok(format!("https://www.virustotal.com/gui/file/{hash}"))
}

#[cfg(test)]
mod torrent_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virustotal_uses_only_the_finished_files_actual_sha256() {
        let dir = tempfile::tempdir().unwrap();
        let mut item = DownloadItem {
            save_dir: dir.path().into(),
            file_name: "private name.zip".into(),
            status: Status::Completed,
            checksum: Some(format!("sha256:{}", "0".repeat(64))),
            ..Default::default()
        };
        assert!(virustotal_report_url(&item).is_err());
        std::fs::write(item.path(), b"abc").unwrap();
        let url = "https://www.virustotal.com/gui/file/ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(virustotal_report_url(&item).unwrap(), url);
        item.status = Status::Processing;
        assert!(virustotal_report_url(&item).is_err());
        item.status = Status::Completed;
        item.trashed = true;
        assert!(virustotal_report_url(&item).is_err());
        item.trashed = false;
        item.file_name = "folder".into();
        std::fs::create_dir(item.path()).unwrap();
        assert!(virustotal_report_url(&item).is_err());
    }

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

    /// Videos finished before Prism forgot their sign-in: a phone forgets those too, and
    /// the browser gives the present one for "Download again".
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn sign_ins_of_videos_finished_before_are_forgotten() {
        let tmp = tempfile::tempdir().unwrap();
        let start = || {
            Core::start(CoreOptions {
                data_dir: tmp.path().join("data"),
                ipc: false,
                clipboard: false,
            })
        };
        let core = start().await.unwrap();
        let video = crate::model::DownloadItem {
            id: "v".into(),
            kind: ItemKind::Video,
            url: "https://v.example/1".into(),
            file_name: "v.mp4".into(),
            save_dir: tmp.path().join("dl"),
            status: Status::Completed,
            request: Some(serde_json::json!({
                "pageUrl": "https://v.example/1",
                "context": {"cookies": "sid=1", "userAgent": "UA"},
            })),
            ..Default::default()
        };
        core.insert_items(vec![video]).unwrap();
        core.shutdown().await;
        let kept = |core: &Core| {
            let request = core.item("v").unwrap().request.unwrap();
            request["context"]["cookies"].as_str().map(str::to_string)
        };
        let core = start().await.unwrap();
        assert_eq!(kept(&core).as_deref(), Some("sid=1"));
        core.forget_video_sign_ins();
        assert_eq!(kept(&core), None);
        core.set_sign_in("v", "sid=2");
        assert_eq!(kept(&core).as_deref(), Some("sid=2"));
        core.shutdown().await;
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

    /// A pause and a deletion that come while a download is just being started count too.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn what_happens_while_a_download_starts_counts() {
        use prism_testserver::{ServerConfig, TestServer};
        let server = TestServer::start(ServerConfig::default()).await.unwrap();
        let dir = tempfile::tempdir().unwrap();
        let core = Core::start(CoreOptions {
            data_dir: dir.path().join("data"),
            ipc: false,
            clipboard: false,
        })
        .await
        .unwrap();
        let dl = dir.path().join("dl");
        core.update_settings(&serde_json::json!({
            "downloads": {"defaultDir": dl, "useCategoryFolders": false},
        }))
        .unwrap();
        let new = |n: u32| NewItem {
            url: server.url(&format!("/file/{n}.bin?size=8000000&throttle=200000")),
            ..Default::default()
        };
        let items = core
            .add_items(vec![new(1), new(2)], StartMode::Later)
            .unwrap();
        for (deleted, item) in items.iter().enumerate() {
            let id = item.id.clone();
            {
                // The start waits for the row, before it makes a job.
                let row = core.0.saving.lock();
                let (core2, ids) = (core.clone(), vec![id.clone()]);
                let start = std::thread::spawn(move || core2.start_items(&ids));
                while !core.0.state.lock().starting.contains_key(&id) {
                    std::thread::sleep(Duration::from_millis(1));
                }
                if deleted == 1 {
                    core.0.state.lock().items.remove(&id);
                } else {
                    core.pause_items(std::slice::from_ref(&id));
                }
                drop(row);
                start.join().unwrap();
            }
            assert!(core.job_ended(&id, Duration::from_secs(10)).await);
            let status = core.item(&id).map(|i| i.status);
            assert_eq!(status, [Some(Status::Paused), None][deleted]);
        }
        // Nothing of the deleted one is left behind.
        tokio::time::sleep(Duration::from_millis(500)).await;
        let left = std::fs::read_dir(&dl).map(|d| {
            d.flatten()
                .filter(|f| f.file_name().to_string_lossy().starts_with('2'))
                .count()
        });
        assert_eq!(left.unwrap_or(0), 0);
        core.shutdown().await;
    }

    /// A core with downloads into `dir`/dl, for the tests below.
    async fn core_for(dir: &std::path::Path, settings: serde_json::Value) -> Core {
        let core = Core::start(CoreOptions {
            data_dir: dir.join("data"),
            ipc: false,
            clipboard: false,
        })
        .await
        .unwrap();
        core.update_settings(&serde_json::json!({
            "downloads": {"defaultDir": dir.join("dl"), "useCategoryFolders": false},
        }))
        .unwrap();
        core.update_settings(&settings).unwrap();
        core
    }

    /// The moment a job is off the list, its item says what it had: a start that comes before
    /// the end is written down doesn't begin from an older state, or a second time.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_start_right_after_the_end_goes_on_from_there() {
        let dir = tempfile::tempdir().unwrap();
        let core = core_for(dir.path(), serde_json::json!({})).await;
        let new = |n: u32| NewItem {
            url: format!("http://127.0.0.1:9/{n}.bin"),
            ..Default::default()
        };
        let items = core
            .add_items(vec![new(1), new(2)], StartMode::Later)
            .unwrap();
        let file = dir.path().join("dl/2.bin");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, b"done").unwrap();
        let had = serde_json::json!({"had": "a lot"});
        let ends = [
            jobs::JobResult::Paused {
                resume: Some(had.clone()),
            },
            jobs::JobResult::Completed {
                path: file,
                size: 4,
            },
        ];
        for (item, result) in items.iter().zip(ends) {
            let id = item.id.clone();
            core.0.state.lock().items.get_mut(&id).unwrap().status = Status::Downloading;
            let paused = matches!(result, jobs::JobResult::Paused { .. });
            let end = {
                // Its row can't be written yet.
                let _row = core.0.saving.lock();
                let (core2, id2) = (core.clone(), id.clone());
                let end = tokio::spawn(async move {
                    let outcome = JobOutcome {
                        id: id2,
                        serial: 0,
                        result,
                    };
                    core2.handle_outcome(outcome).await
                });
                while !core.0.state.lock().ending.contains_key(&id) {
                    std::thread::sleep(Duration::from_millis(1));
                }
                let now = core.item(&id).unwrap();
                if paused {
                    assert_eq!(
                        (now.status, now.resume),
                        (Status::Paused, Some(had.clone()))
                    );
                } else {
                    assert_eq!(now.status, Status::Processing);
                    core.start_item(&id).unwrap();
                    assert!(core.0.state.lock().starting.is_empty());
                }
                end
            };
            end.await.unwrap();
            let status = core.item(&id).unwrap().status;
            assert_eq!(
                status,
                if paused {
                    Status::Paused
                } else {
                    Status::Completed
                }
            );
        }
        assert!(core.0.state.lock().ending.is_empty());
        // The app doesn't quit before such an end is written down.
        let id = items[0].id.clone();
        core.0.state.lock().ending.insert(id.clone(), 0);
        let begun = Instant::now();
        let quit = async {
            core.shutdown().await;
            begun.elapsed()
        };
        let written = async {
            tokio::time::sleep(Duration::from_millis(500)).await;
            core.0.state.lock().ending.remove(&id);
        };
        let (took, ()) = tokio::join!(quit, written);
        assert!(took >= Duration::from_millis(500), "{took:?}");
    }

    /// Settings with a virus check that takes two seconds.
    fn slow_check() -> serde_json::Value {
        let (command, args) = if cfg!(windows) {
            ("ping", "-n 3 127.0.0.1")
        } else {
            ("sleep", "2")
        };
        serde_json::json!({
            "downloads": {"defaultConnections": 1},
            "antivirus": {"enabled": true, "kind": "custom", "command": command, "args": args},
        })
    }

    /// A download whose file is on the disk.
    fn finished_file(core: &Core, dir: &Path) -> (String, PathBuf) {
        let path = dir.join("a.bin");
        std::fs::write(&path, b"whole").unwrap();
        let item = DownloadItem {
            id: "one".into(),
            url: "http://127.0.0.1:9/a.bin".into(),
            file_name: "a.bin".into(),
            save_dir: dir.into(),
            ..Default::default()
        };
        core.insert_items(vec![item]).unwrap();
        ("one".into(), path)
    }

    impl Core {
        /// The end of a job that brought `path`, to the end of its check.
        fn checked(self, id: &str, path: &Path, serial: u64) -> impl Future<Output = ()> + use<> {
            let outcome = JobOutcome {
                id: id.into(),
                serial,
                result: jobs::JobResult::Completed {
                    path: path.into(),
                    size: 5,
                },
            };
            async move { self.handle_outcome(outcome).await }
        }
    }

    /// "Download again" while the antivirus still looks at the first file.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_download_started_again_during_its_check_is_not_finished_by_it() {
        use prism_testserver::{ServerConfig, TestServer};
        let server = TestServer::start(ServerConfig::default()).await.unwrap();
        let dir = tempfile::tempdir().unwrap();
        let core = core_for(dir.path(), slow_check()).await;
        let url = server.url("/file/a.bin?size=800000&throttle=200000");
        let new = NewItem {
            url,
            ..Default::default()
        };
        let id = core.add_items(vec![new], StartMode::Now).unwrap()[0]
            .id
            .clone();
        let status = || core.item(&id).unwrap().status;
        let begun = Instant::now();
        let wait = |what: Status| {
            let (core, id) = (core.clone(), id.clone());
            async move {
                while core.item(&id).unwrap().status != what {
                    assert!(begun.elapsed() < Duration::from_secs(60), "never {what:?}");
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            }
        };
        wait(Status::Processing).await;
        while !core.0.state.lock().ending.contains_key(&id) {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        // The second one takes long enough for the first check to end, however busy the computer.
        let slowly = |limit| ItemPatch {
            speed_limit: Some(limit),
            ..Default::default()
        };
        core.update_item(&id, slowly(20_000)).unwrap();
        core.redownload(&id).unwrap();
        // The check of the first file ends while the second one is on its way.
        while core.0.state.lock().ending.contains_key(&id) {
            assert_ne!(status(), Status::Completed);
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(core.0.state.lock().jobs.contains_key(&id));
        assert!(status().is_active(), "{:?}", status());
        core.update_item(&id, slowly(0)).unwrap();
        wait(Status::Completed).await;
        assert_eq!(core.item(&id).unwrap().downloaded, 800_000);
        assert_eq!(
            std::fs::metadata(dir.path().join("dl/a.bin"))
                .unwrap()
                .len(),
            800_000
        );
        core.shutdown().await;
    }

    /// "Download again" has just cleared the download and is about to start it when the end of the
    /// first one is written down. It said "being checked" then, so the second one never started,
    /// and in the end the download was finished without a file.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn the_end_of_a_download_leaves_one_that_is_about_to_start_again() {
        let dir = tempfile::tempdir().unwrap();
        let off = serde_json::json!({"antivirus": {"enabled": false}});
        let core = core_for(dir.path(), off).await;
        // Without a connection nobody starts the one that waits.
        core.set_network(Network {
            online: false,
            metered: false,
        });
        let (id, path) = finished_file(&core, dir.path());
        for status in [Status::Idle, Status::Queued] {
            core.with_item(&id, |i| i.status = status);
            core.finish_item(&id, path.clone(), 5).await;
            let i = core.item(&id).unwrap();
            assert_eq!((i.status, i.downloaded), (status, 0));
        }
        // Nobody asked for it again: it is finished.
        core.with_item(&id, |i| i.status = Status::Processing);
        core.finish_item(&id, path, 5).await;
        let i = core.item(&id).unwrap();
        assert_eq!((i.status, i.downloaded), (Status::Completed, 5));
        core.shutdown().await;
    }

    /// The same, but the second one waits for a connection: the check of a file that is gone by
    /// then doesn't make it finished.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_download_that_waits_to_start_again_is_not_finished_by_the_old_check() {
        let dir = tempfile::tempdir().unwrap();
        let core = core_for(dir.path(), slow_check()).await;
        let (id, path) = finished_file(&core, dir.path());
        let core2 = core.clone();
        let check = tokio::spawn(core2.checked(&id, &path, 7));
        while !core.0.state.lock().ending.contains_key(&id) {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        core.set_network(Network {
            online: false,
            metered: false,
        });
        core.redownload(&id).unwrap();
        assert_eq!(core.item(&id).unwrap().status, Status::Queued);
        check.await.unwrap();
        assert_eq!(core.item(&id).unwrap().status, Status::Queued);
        assert!(core.0.state.lock().ending.is_empty());
        core.shutdown().await;
    }

    /// The second one is here before the first one is checked: it is finished once, by its own
    /// check.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn of_two_checks_of_a_download_the_last_one_counts() {
        let dir = tempfile::tempdir().unwrap();
        let core = core_for(dir.path(), slow_check()).await;
        let (id, path) = finished_file(&core, dir.path());
        let mut events = core.subscribe();
        let first = tokio::spawn(core.clone().checked(&id, &path, 7));
        tokio::time::sleep(Duration::from_millis(700)).await;
        assert!(core.0.state.lock().ending.contains_key(&id));
        // What `start_item` notes of a new try.
        core.with_item(&id, |i| i.last_try_at = Some(now_ms() + 1));
        let second = tokio::spawn(core.clone().checked(&id, &path, 8));
        first.await.unwrap();
        // The second check still runs, unless this computer was asleep for a while.
        if !second.is_finished() {
            assert_eq!(core.item(&id).unwrap().status, Status::Processing);
            assert!(core.0.state.lock().ending.contains_key(&id));
        }
        second.await.unwrap();
        assert_eq!(core.item(&id).unwrap().status, Status::Completed);
        assert!(core.0.state.lock().ending.is_empty());
        let mut finished = 0;
        while let Ok(e) = events.try_recv() {
            finished += usize::from(matches!(e, CoreEvent::Completed(_)));
        }
        assert_eq!(finished, 1);
        core.shutdown().await;
    }

    /// Two changes of the settings at once: the older one is written and used before the newer one
    /// is made, so it can't be the last.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn settings_changed_at_once_are_saved_in_their_order() {
        let dir = tempfile::tempdir().unwrap();
        let core = Core::start(CoreOptions {
            data_dir: dir.path().to_path_buf(),
            ipc: false,
            clipboard: false,
        })
        .await
        .unwrap();
        let change = |limit: u64| {
            let core = core.clone();
            std::thread::spawn(move || {
                let patch = serde_json::json!({
                    "downloads": {"speedLimit": limit, "speedLimiterEnabled": true}
                });
                core.update_settings(&patch).unwrap();
            })
        };
        let limit = || core.settings().downloads.speed_limit;
        // Someone else writes: the first change can't be saved for a while.
        let db = rusqlite::Connection::open(dir.path().join("prism.db")).unwrap();
        db.execute_batch("BEGIN IMMEDIATE").unwrap();
        let first = change(1001);
        while limit() != 1001 {
            std::thread::sleep(Duration::from_millis(1));
        }
        let second = change(1002);
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(limit(), 1001);
        db.execute_batch("COMMIT").unwrap();
        first.join().unwrap();
        second.join().unwrap();
        assert_eq!(
            (limit(), core.0.engine.global_limiter().rate()),
            (1002, 1002)
        );
        let saved = core.0.db.get_setting("settings").unwrap().unwrap();
        assert_eq!(Settings::from_saved(&saved), core.settings());
        core.shutdown().await;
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
            assert!(!remove::file_name_stays_inside(&item(name)), "{name}");
            remove_item_files(&item(name), &remove::FilesOfOthers::default());
            assert!(outside.exists(), "{name} removed a file outside the folder");
        }
        // The item's own file still goes.
        let own = save_dir.join("file.zip");
        std::fs::write(&own, "x").unwrap();
        assert!(remove::file_name_stays_inside(&item("file.zip")));
        remove_item_files(&item("file.zip"), &remove::FilesOfOthers::default());
        assert!(!own.exists());
        // So does its partial file.
        let part = save_dir.join("next.zip.prismpart");
        std::fs::write(&part, "x").unwrap();
        remove_item_files(&item("next.zip"), &remove::FilesOfOthers::default());
        assert!(!part.exists());
    }
}
