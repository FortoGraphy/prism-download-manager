//! The one door between Prism's core and the phone apps.
//!
//! Android (Compose) and iOS (SwiftUI) only draw. Everything that can be decided without the
//! system is decided here, so both apps behave the same: what a shared link is, when mobile data
//! may be used, what an error means and which button helps.
//!
//! Rules of the door:
//! - calls that may take a while are `async` and run on the core's own threads; the plain ones
//!   answer from memory. Nothing here may be called with a lock of the UI held.
//! - a call that changes something always finishes once it began, also when the screen that asked
//!   for it is gone ([`Prism::change`]); one that only reads stops with its caller
//!   ([`Prism::run`]).
//! - the app reads [`Prism::snapshot`] once and then follows [`Event`]s ([`Event::Reload`] says
//!   to read it again).
//! - texts are never sentences in one language: [`Text`] is a translation key with arguments.
//! - everything from outside (links, names, archives, devices) is checked on this side.

mod browser;
mod diag;
mod downloads;
mod files;
mod handoff;
mod hls;
mod lists;
mod network;
mod play;
mod rest;
mod schema;
mod send;
mod settings;
mod share;
mod sites;
mod social;
mod texts;
mod tools;
mod tube;
mod types;
mod video;

#[cfg(target_os = "android")]
mod android;

pub use browser::*;
pub use diag::*;
pub use files::*;
pub use handoff::*;
pub use hls::*;
pub use lists::*;
pub use network::{Connection, MobileDataNeed, MobileDataQuestion, Power};
pub use play::*;
pub use schema::*;
pub use send::*;
pub use settings::*;
pub use share::{Ask, ShareState, ShareUpdate};
pub use tube::*;
pub use types::*;

use prism_core::events::CoreEvent;
use prism_core::manager::{Core, CoreOptions};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

uniffi::setup_scaffolding!();

/// What the app knows about itself and the phone when it starts.
#[derive(Debug, Clone, uniffi::Record)]
pub struct StartConfig {
    /// Private to the app and backed up: the database and settings.
    pub data_dir: String,
    /// The system may empty it.
    pub cache_dir: String,
    /// Where files go unless the user picks another folder.
    pub download_dir: String,
    /// Android: the folder with ffmpeg, ffprobe, yt-dlp and qjs. iOS: the app bundle.
    pub tools_dir: String,
    pub os: Os,
    pub os_version: String,
    pub device_model: String,
    pub device_name: String,
    pub tablet: bool,
    /// As people read it: "0.1.0 beta". It goes into Diagnostics and the report as it is.
    pub app_version: String,
    /// The system's language ("cs-CZ"), or all that the user reads, the favourite one first
    /// ("sk-SK,cs-CZ,en-US"): the authors' news are in the first one Prism has.
    pub locale: String,
    /// The number that grows with every build, also when the version stays: Android's
    /// `versionCode` ("7"), iOS's `CFBundleVersion` ("20261225.1143"). News for older builds only
    /// go by it.
    #[uniffi(default = "")]
    pub app_build: String,
}

/// Everything a freshly opened app shows.
#[derive(Debug, Clone, uniffi::Record)]
pub struct Snapshot {
    pub items: Vec<Item>,
    pub categories: Vec<Category>,
    pub queues: Vec<Queue>,
    pub settings: AppSettings,
    pub progress: Vec<Progress>,
    pub seeding: Vec<Seed>,
    pub media_jobs: Vec<MediaJob>,
    pub activity: Activity,
    /// What was shared and isn't over, oldest first: still being read, waiting for an answer,
    /// failed, or a page without a download. [`Event::SharesChanged`] replaces it.
    #[uniffi(default = [])]
    pub shares: Vec<ShareUpdate>,
    /// The question of [`Event::MobileDataQuestion`] nobody answered yet.
    #[uniffi(default = None)]
    pub mobile_data_question: Option<MobileDataQuestion>,
}

/// What runs right now: for the notification, the lock screen and for knowing whether the app
/// must be kept alive.
#[derive(Debug, Clone, PartialEq, Default, uniffi::Record)]
pub struct Activity {
    pub downloading: u32,
    /// In a queue or behind "Downloads at once".
    pub queued: u32,
    /// Held back: no connection, Wi-Fi, battery.
    pub waiting: u32,
    /// Uploading now, without the ones that wait.
    pub seeding: u32,
    pub speed: u64,
    pub upload_speed: u64,
    /// Bytes of the running downloads; `total` only when every size is known.
    pub done: u64,
    pub total: Option<u64>,
    pub eta_secs: Option<u64>,
    /// The only running download, for a notification with its name.
    pub single: Option<String>,
    /// Something would stop if the system froze the app.
    pub needs_background: bool,
}

#[derive(Debug, Clone, uniffi::Enum)]
pub enum Event {
    /// Events were lost: read the snapshot again.
    Reload,
    ItemsAdded {
        items: Vec<Item>,
    },
    ItemsChanged {
        items: Vec<Item>,
    },
    ItemsRemoved {
        ids: Vec<String>,
    },
    /// What has moved since the last one: at most twice a second while the app is on the screen,
    /// once a second in the background, and not at all when nothing moves. `items` are only the
    /// downloads with something new; what was told about the others still holds. `activity`: the
    /// whole new summary, when it changed. After the app comes back to the screen the first one
    /// has everything that runs.
    Progress {
        items: Vec<Progress>,
        #[uniffi(default = None)]
        activity: Option<Activity>,
    },
    /// The new summary, at once when more than its speeds and bytes changed: something started,
    /// ended or waits. Those numbers alone come with [`Event::Progress`].
    Activity {
        activity: Activity,
    },
    HoldsChanged {
        holds: HashMap<String, Hold>,
    },
    QueuesChanged {
        queues: Vec<Queue>,
    },
    CategoriesChanged {
        categories: Vec<Category>,
    },
    SettingsChanged {
        settings: AppSettings,
    },
    /// The open "Download file" sheet learned the name or the size.
    CaptureUpdated {
        capture: Capture,
    },
    ZipProgress {
        capture_id: String,
        index: u32,
        done: u64,
        total: u64,
    },
    Completed {
        item: Item,
    },
    Failed {
        item: Item,
    },
    /// "Open finished files".
    OpenFile {
        id: String,
        path: String,
    },
    QueueFinished {
        name: String,
    },
    /// "complete", "failed", "queue", "added".
    PlaySound {
        kind: String,
    },
    /// Big files wait for a yes to mobile data. Always all that wait, so it replaces the question
    /// before it; an empty one takes it back (abroad a yes doesn't help). `size`: together, when
    /// known. It's over when none of them waits for Wi-Fi any more ([`Event::HoldsChanged`]).
    MobileDataQuestion {
        ids: Vec<String>,
        size: Option<u64>,
    },
    Share {
        update: ShareUpdate,
    },
    /// The whole new [`Snapshot::shares`].
    SharesChanged {
        shares: Vec<ShareUpdate>,
    },
    Seeding {
        list: Vec<Seed>,
    },
    MediaJob {
        job: MediaJob,
    },
    Grab {
        project: String,
        update: GrabUpdate,
    },
    Send {
        update: SendUpdate,
    },
    /// Subscriptions, playlists or the history of Prism Tube changed.
    TubeChanged,
    /// New news from Prism's authors.
    Announcement {
        announcement: Announcement,
    },
    /// Something the user should know that no button solves, said once: a file that can't be
    /// deleted, a video that stayed as it was. `detail`: the names of the files, a line each.
    Message {
        text: Text,
        detail: Option<String>,
    },
}

/// The app's side: gets every [`Event`], on a background thread. It must only hand it over.
#[uniffi::export(with_foreign)]
pub trait Listener: Send + Sync {
    fn on_event(&self, event: Event);
}

#[derive(uniffi::Object)]
pub struct Prism {
    /// For work that goes on by itself and tells the door what came of it.
    pub(crate) me: Weak<Prism>,
    pub(crate) core: Core,
    /// `None` only while shutting down.
    rt: parking_lot::Mutex<Option<tokio::runtime::Runtime>>,
    handle: tokio::runtime::Handle,
    listener: Arc<dyn Listener>,
    pub(crate) config: StartConfig,
    pub(crate) data_dir: PathBuf,
    pub(crate) cache_dir: PathBuf,
    pub(crate) mobile: settings::Store,
    pub(crate) network: parking_lot::Mutex<network::State>,
    /// See [`Prism::apply_network`] and [`Prism::review_holds`]. Taken in this order.
    pub(crate) applying: parking_lot::Mutex<()>,
    pub(crate) reviewing: parking_lot::Mutex<()>,
    /// See [`Prism::settings_changed`].
    telling_settings: parking_lot::Mutex<()>,
    /// While the app is in the background with something running.
    away: parking_lot::Mutex<Option<network::Heartbeat>>,
    /// The app is in the background.
    hidden: AtomicBool,
    pub(crate) inbox: parking_lot::Mutex<share::Inbox>,
    /// See [`Prism::tell_shares`].
    pub(crate) telling: parking_lot::Mutex<()>,
    pub(crate) opening: share::Opening,
    /// See [`share::Seat`].
    pub(crate) seats: parking_lot::Mutex<Vec<Item>>,
    /// The links from Prism Browser being opened now. See [`share::Tapped`].
    pub(crate) tapped: parking_lot::Mutex<HashMap<String, share::Tapped>>,
    /// One move or rename of files at a time, so two can't pick the same free name.
    pub(crate) moving: parking_lot::Mutex<()>,
    /// See [`Prism::show_item`].
    shown: parking_lot::Mutex<HashSet<String>>,
    /// What was running or queued when it was deleted: Undo starts it again.
    pub(crate) deleted_running: parking_lot::Mutex<HashSet<String>>,
    pub(crate) deleted_links: parking_lot::Mutex<share::Deleted>,
    pub(crate) offers: parking_lot::Mutex<video::Offers>,
    pub(crate) send: Arc<prism_send::SendService>,
    pub(crate) browser: browser::Store,
    pub(crate) tube_library: Arc<prism_tube::Library>,
    pub(crate) tube_online: tube::Online,
    /// One completing of an import at a time.
    pub(crate) tube_completing: tokio::sync::Mutex<()>,
    pub(crate) live: parking_lot::Mutex<Live>,
    /// See [`Prism::update_activity`].
    counting: parking_lot::Mutex<()>,
    /// How long the core's threads rest while downloads run.
    rest: Arc<rest::Rest>,
    /// Questions and links being read, which nothing may slow down.
    asking: AtomicBool,
    /// A download finished, or the setting changed: see [`tidy`].
    untidy: Arc<tokio::sync::Notify>,
    /// See [`Prism::save_settings_again`].
    unsaved: AtomicBool,
    /// Open questions about files and links from private tabs.
    pub(crate) secret: parking_lot::Mutex<HashSet<String>>,
    favourites: send::Favourites,
    pub(crate) send_screen: parking_lot::Mutex<send::Screen>,
    /// See [`Prism::may_wait`].
    told: parking_lot::Mutex<HashMap<String, (String, std::time::Instant)>>,
}

/// Between two [`Event::Progress`] while the app is on the screen, and in the background.
const PROGRESS_SHOWN: Duration = Duration::from_millis(500);
const PROGRESS_HIDDEN: Duration = Duration::from_secs(1);

/// The last known progress, for the snapshot and [`Activity`].
#[derive(Default)]
pub(crate) struct Live {
    progress: HashMap<String, Progress>,
    /// The ones of it with something the app hasn't heard yet, and when it heard anything last.
    news: HashSet<String>,
    told_at: Option<std::time::Instant>,
    seeding: Vec<Seed>,
    activity: Activity,
    /// Links being looked at: the app must live until they are in the list.
    pub sharing: u32,
}

impl Live {
    pub(crate) fn seeding(&self) -> &[Seed] {
        &self.seeding
    }

    /// Keeps the newest progress. Returns the downloads that turned to something else with it.
    fn take(&mut self, list: impl Iterator<Item = Progress>) -> Vec<String> {
        let mut turned = Vec::new();
        for p in list {
            let was = self.progress.get(&p.id);
            if was.is_some_and(|was| !p.is_news(was)) {
                self.progress.insert(p.id.clone(), p);
                continue;
            }
            if was.is_none_or(|was| was.status != p.status) {
                turned.push(p.id.clone());
            }
            self.news.insert(p.id.clone());
            self.progress.insert(p.id.clone(), p);
        }
        turned
    }
}

impl Activity {
    /// The part of it that changes only when something starts, ends or waits.
    fn without_numbers(&self) -> Self {
        Self {
            speed: 0,
            upload_speed: 0,
            done: 0,
            total: None,
            eta_secs: None,
            ..self.clone()
        }
    }
}

pub(crate) fn fail(key: &str, fix: Fix) -> PrismError {
    PrismError::Failed {
        text: Text::new(key),
        detail: None,
        fix,
    }
}

/// The result of a task, which may have broken.
fn ended<T>(r: Result<Result<T, PrismError>, tokio::task::JoinError>) -> Result<T, PrismError> {
    r.unwrap_or_else(|e| {
        tracing::error!("a call ended early: {e}");
        Err(fail("Something went wrong. Try it again.", Fix::Retry))
    })
}

/// A core error as the user should read it.
/// The number in "15 (API 35)".
fn api_level(version: &str) -> Option<u32> {
    let digits = version.split_once("API ")?.1;
    let end = digits.find(|c: char| !c.is_ascii_digit());
    digits[..end.unwrap_or(digits.len())].parse().ok()
}

pub(crate) fn error_of(e: impl std::fmt::Display) -> PrismError {
    let raw = format!("{e:#}");
    let (text, fix) = texts::error(&raw);
    PrismError::Failed {
        text,
        detail: Some(texts::details(&raw)),
        fix,
    }
}

/// Why the core didn't start. A damaged list isn't replaced by an empty one, nor is a part of it
/// passed for all of it.
fn not_started(e: anyhow::Error) -> PrismError {
    let raw = format!("{e:#}");
    if !raw.contains("database disk image is malformed") && !raw.contains("file is not a database")
    {
        return error_of(e);
    }
    PrismError::Failed {
        text: Text::new(
            "The list of downloads is damaged and can't be opened. The files you downloaded are still on the device.",
        ),
        detail: Some(diag::redact(&raw)),
        fix: Fix::Retry,
    }
}

/// Something the app can do without for now didn't work at the start.
fn go_on<E: std::fmt::Display>(what: &str, r: Result<(), E>) {
    if let Err(e) = r {
        tracing::error!("starting without {what}: {e:#}");
    }
}

/// A store of its own that can't be opened doesn't end the start: this run works with an empty
/// one, and the real one stays as it is.
fn open_or_spare<T, E: std::fmt::Display>(
    what: &str,
    data_dir: &Path,
    cache_dir: &Path,
    open: impl Fn(&Path) -> Result<T, E>,
) -> Result<T, PrismError> {
    open(data_dir).or_else(|e| {
        tracing::error!("starting without {what}: {e:#}");
        let spare = cache_dir.join(files::SPARE);
        std::fs::create_dir_all(&spare).map_err(error_of)?;
        open(&spare).map_err(error_of)
    })
}

/// Starts the core. One per process; call it off the main thread. Only the core itself can fail
/// here: with a full disk the user still gets to the list and can delete something.
#[uniffi::export]
pub fn start_prism(
    config: StartConfig,
    listener: Arc<dyn Listener>,
) -> Result<Arc<Prism>, PrismError> {
    let data_dir = PathBuf::from(&config.data_dir);
    let cache_dir = PathBuf::from(&config.cache_dir);
    let made = std::fs::create_dir_all(&data_dir);
    let mobile = settings::Store::open(&data_dir);
    diag::init(&data_dir, mobile.get().verbose_log);
    diag::note_start(&config);
    go_on("the data folder", made);
    go_on("the cache folder", std::fs::create_dir_all(&cache_dir));
    let made = std::fs::create_dir_all(&config.download_dir);
    go_on("the download folder", made);
    // Left from a run that couldn't open its stores.
    let _ = std::fs::remove_dir_all(cache_dir.join(files::SPARE));
    // Few threads that take much work at once: with six, each packet of a download woke another.
    let rest = Arc::new(rest::Rest::default());
    let (woke, parks) = (rest.clone(), rest.clone());
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(std::thread::available_parallelism().map_or(2, |n| n.get().clamp(2, 3)))
        .thread_name("prism")
        .on_thread_unpark(move || woke.woke())
        .on_thread_park(move || parks.before_sleep())
        .enable_all()
        .build()
        .map_err(error_of)?;
    tools::set_runtime(rt.handle().clone());
    let tools = tools::install(&config);
    // iOS gives the app another folder with an update: the saved paths follow it.
    files::follow_folder(&data_dir, &config.download_dir);
    // Before the core makes the database.
    let first = settings::never_used(&data_dir.join("prism.db"));
    let options = CoreOptions {
        data_dir: data_dir.clone(),
        ipc: false,
        clipboard: false,
    };
    let core = rt
        .block_on(Core::start_expecting(
            options,
            share::expected_in(&data_dir),
        ))
        .map_err(|e| {
            tracing::error!("the core didn't start: {e:#}");
            not_started(e)
        })?;
    core.expect_the_connection();
    core.forget_video_sign_ins();
    let browser = open_or_spare("Prism Browser's data", &data_dir, &cache_dir, |d| {
        browser::Store::open(d)
    })?;
    let tube_library = open_or_spare("Prism Tube's data", &data_dir, &cache_dir, |d| {
        tube::open_library(d)
    })?;
    let network = network::State::new(&mobile.get(), &core);
    let prism = Arc::new_cyclic(|me| Prism {
        me: me.clone(),
        handle: rt.handle().clone(),
        rt: parking_lot::Mutex::new(Some(rt)),
        core,
        listener,
        data_dir,
        cache_dir,
        mobile,
        network: parking_lot::Mutex::new(network),
        applying: Default::default(),
        reviewing: Default::default(),
        telling_settings: Default::default(),
        away: Default::default(),
        hidden: AtomicBool::new(false),
        inbox: Default::default(),
        telling: Default::default(),
        opening: Default::default(),
        seats: Default::default(),
        tapped: Default::default(),
        moving: Default::default(),
        shown: Default::default(),
        deleted_running: Default::default(),
        deleted_links: Default::default(),
        offers: Default::default(),
        send: Arc::new(prism_send::SendService::new()),
        browser,
        tube_library: Arc::new(tube_library),
        tube_online: Default::default(),
        tube_completing: Default::default(),
        live: Default::default(),
        counting: Default::default(),
        rest,
        asking: AtomicBool::new(false),
        untidy: Default::default(),
        send_screen: Default::default(),
        told: Default::default(),
        unsaved: AtomicBool::new(false),
        secret: Default::default(),
        favourites: Default::default(),
        config,
    });
    let _in = prism.handle.enter();
    prism.core.set_progress_every(PROGRESS_SHOWN);
    prism.prepare(first, &tools);
    prism.forget_finished_pages();
    // Subscribed before anything is started, so no change is missed.
    let events = prism.core.subscribe();
    prism.handle.spawn(pump(Arc::downgrade(&prism), events));
    prism.start_send_events();
    prism.apply_network();
    prism.update_activity();
    prism.resume_inbox();
    prism.handle.spawn(chores(Arc::downgrade(&prism)));
    let untidy = prism.untidy.clone();
    prism
        .handle
        .spawn(tidy(Arc::downgrade(&prism), untidy.clone()));
    untidy.notify_one();
    prism.warm_tools();
    Ok(prism)
}

/// Things done now and then while the app lives. Each in its own task: a broken one doesn't end
/// the others, nor the next rounds.
async fn chores(me: Weak<Prism>) {
    async fn one(what: &str, work: impl Future<Output = ()> + Send + 'static) {
        if let Err(e) = tokio::spawn(work).await {
            tracing::error!("{what} ended early: {e}");
        }
    }
    tokio::time::sleep(Duration::from_secs(8)).await;
    loop {
        let Some(p) = me.upgrade() else { return };
        p.save_settings_again();
        // Before anything is written into a file with a broken place, which could break more.
        let files = p.clone();
        one("the look after the files", async move {
            let handle = files.handle.clone();
            let look = handle.spawn_blocking(move || {
                files.mend_library();
                if let Err(e) = files.browser.mend() {
                    tracing::error!("browser.db isn't repaired: {e}");
                }
            });
            if let Err(e) = look.await {
                tracing::error!("the look after the files broke: {e}");
            }
        })
        .await;
        let news = p.clone();
        one("the news", async move { news.fetch_announcements().await }).await;
        // What an import couldn't know and what didn't finish the last time.
        p.complete_library();
        let halves = p.clone();
        one(
            "half conversions",
            async move { halves.clear_half_made().await },
        )
        .await;
        one("the cache", async move { p.trim_cache().await }).await;
        tokio::time::sleep(Duration::from_secs(6 * 3600)).await;
    }
}

/// "Remove finished downloads from the list right away": the core leaves it to the app, which
/// knows what is open. Without a finished download that should go nothing wakes it.
async fn tidy(me: Weak<Prism>, untidy: Arc<tokio::sync::Notify>) {
    loop {
        untidy.notified().await;
        let some = |p: Arc<Prism>| {
            let shown = p.shown.lock().clone();
            p.core.finished_leave(|id| shown.contains(id))
        };
        while me.upgrade().is_some_and(some) {
            tokio::time::sleep(Duration::from_secs(5)).await;
            let Some(p) = me.upgrade() else { return };
            let shown = p.shown.lock().clone();
            p.core.remove_just_finished(|id| shown.contains(id)).await;
        }
    }
}

/// Carries the core's events to the app, several changes of the same download as one.
async fn pump(me: Weak<Prism>, mut events: tokio::sync::broadcast::Receiver<CoreEvent>) {
    use tokio::sync::broadcast::error::{RecvError, TryRecvError};
    loop {
        let mut lost = false;
        let mut batch = Vec::new();
        match events.recv().await {
            Ok(e) => batch.push(e),
            Err(RecvError::Lagged(_)) => lost = true,
            Err(RecvError::Closed) => return,
        }
        while batch.len() < 500 {
            match events.try_recv() {
                Ok(e) => batch.push(e),
                Err(TryRecvError::Lagged(_)) => lost = true,
                Err(_) => break,
            }
        }
        let Some(p) = me.upgrade() else { return };
        // A broken event must not end all the later ones.
        let work = std::panic::AssertUnwindSafe(|| p.forward(batch, lost));
        if std::panic::catch_unwind(work).is_err() {
            tracing::error!("an event could not be passed to the app");
        }
    }
}

impl Prism {
    /// An exception in the app's code comes back from here as a panic. It costs the app that one
    /// event, not the work that wanted to tell it.
    pub(crate) fn emit(&self, event: Event) {
        let tell = std::panic::AssertUnwindSafe(|| self.listener.on_event(event));
        if std::panic::catch_unwind(tell).is_err() {
            tracing::error!("the app couldn't take an event");
        }
    }

    /// For calls that only read: runs `f` on the core's threads and stops when the caller is gone
    /// (the user left the screen).
    pub(crate) async fn run<T, F>(&self, f: F) -> Result<T, PrismError>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, PrismError>> + Send + 'static,
    {
        self.hurry();
        ended(tokio_util::task::AbortOnDropHandle::new(self.handle.spawn(f)).await)
    }

    /// For calls that change something: once begun they finish, also when the caller is gone.
    /// Stopped halfway, a deleted download would stay on the screen and a confirmed one would
    /// never get into the list.
    pub(crate) async fn change<T, F>(&self, f: F) -> Result<T, PrismError>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, PrismError>> + Send + 'static,
    {
        self.hurry();
        ended(self.handle.spawn(f).await)
    }

    /// Work with files or the database, off the async threads. Finishes like [`Self::change`].
    pub(crate) async fn blocking<T, F>(&self, f: F) -> Result<T, PrismError>
    where
        T: Send + 'static,
        F: FnOnce() -> Result<T, PrismError> + Send + 'static,
    {
        self.hurry();
        ended(self.handle.spawn_blocking(f).await)
    }

    /// The core's runtime, for a call of the app that doesn't wait.
    pub(crate) fn enter(&self) -> tokio::runtime::EnterGuard<'_> {
        self.hurry();
        self.handle.enter()
    }

    /// The user asked for something. In the background nobody looks at the clock.
    fn hurry(&self) {
        if !self.hidden.load(Ordering::Relaxed) {
            self.rest.hurry();
        }
    }

    pub(crate) fn item_view(&self, id: &str) -> Option<Item> {
        self.core.item(id).map(|i| self.view(&i, self.hold_of(id)))
    }

    /// A download as the app sees it.
    pub(crate) fn view(
        &self,
        i: &prism_core::model::DownloadItem,
        hold: Option<types::Hold>,
    ) -> Item {
        let kept = network::KeptToWifi::of(&self.mobile.get()).keeps(i);
        types::item(i, hold, kept)
    }

    pub(crate) fn app_settings(&self) -> AppSettings {
        AppSettings::of(&self.core.settings(), &self.mobile.get())
    }

    fn forward(self: &Arc<Self>, batch: Vec<CoreEvent>, lost: bool) {
        if lost {
            self.emit(Event::Reload);
        }
        // Changes of downloads wait for the next event of another kind, so the order holds.
        let mut changed: Vec<prism_core::model::DownloadItem> = Vec::new();
        let mut review = false;
        for e in batch {
            if let CoreEvent::ItemUpdated(i) = e {
                review = true;
                let over = {
                    let mut live = self.live.lock();
                    if !i.status.is_active() {
                        live.progress.remove(&i.id);
                    }
                    let of = live.progress.get_mut(&i.id);
                    of.filter(|_| i.status == prism_core::model::Status::Processing)
                        .and_then(Progress::stands)
                };
                if let Some(p) = over {
                    self.live.lock().news.remove(&p.id);
                    self.emit(Event::Progress {
                        items: vec![p],
                        activity: None,
                    });
                }
                if i.status == prism_core::model::Status::Completed {
                    // "Keep in list" may be off again.
                    self.untidy.notify_one();
                }
                match changed.iter_mut().find(|c| c.id == i.id) {
                    Some(c) => *c = i,
                    None => changed.push(i),
                }
                continue;
            }
            if !changed.is_empty() && !matches!(e, CoreEvent::Progress(_)) {
                let items = std::mem::take(&mut changed);
                self.tell_items(&items, |items| Event::ItemsChanged { items });
            }
            match e {
                CoreEvent::ItemsAdded(items) => {
                    review = true;
                    // The list shows some of them since they were shared.
                    let (known, new): (Vec<_>, Vec<_>) =
                        items.into_iter().partition(|i| self.seat_taken(&i.id));
                    if !known.is_empty() {
                        self.tell_items(&known, |items| Event::ItemsChanged { items });
                    }
                    if !new.is_empty() {
                        self.tell_items(&new, |items| Event::ItemsAdded { items });
                    }
                }
                CoreEvent::ItemsRemoved(ids) => {
                    review = true;
                    {
                        let mut live = self.live.lock();
                        for id in &ids {
                            live.progress.remove(id);
                        }
                    }
                    self.emit(Event::ItemsRemoved { ids });
                }
                CoreEvent::Progress(list) => {
                    self.sizes_seen(list.iter().filter_map(|p| {
                        Some((p.id.as_str(), p.size?.saturating_sub(p.downloaded)))
                    }));
                    // A download that goes over from connecting to downloading, or to putting its
                    // video together, says so only here. The list has to show the same.
                    let turned = self.live.lock().take(list.into_iter().map(Progress::from));
                    self.tell_moves(!turned.is_empty());
                    for i in turned.iter().filter_map(|id| self.core.item(id)) {
                        match changed.iter_mut().find(|c| c.id == i.id) {
                            Some(c) => *c = i,
                            None => changed.push(i),
                        }
                    }
                }
                CoreEvent::Seeding(list) => {
                    let list: Vec<Seed> = list.into_iter().map(Seed::from).collect();
                    let was = std::mem::replace(&mut self.live.lock().seeding, list.clone());
                    if was != list {
                        self.emit(Event::Seeding { list });
                    }
                    self.update_activity();
                    self.tell_moves(false);
                }
                CoreEvent::HoldsChanged => review = true,
                CoreEvent::QueuesChanged(q) => {
                    self.emit(Event::QueuesChanged {
                        queues: q.into_iter().map(Queue::from).collect(),
                    });
                    review = true;
                }
                CoreEvent::CategoriesChanged(c) => self.emit(Event::CategoriesChanged {
                    categories: c.into_iter().map(Category::from).collect(),
                }),
                CoreEvent::SettingsChanged(_) => self.settings_changed(),
                CoreEvent::CaptureUpdated(c) => {
                    self.emit(Event::CaptureUpdated { capture: c.into() })
                }
                CoreEvent::ZipProgress(z) => self.emit(Event::ZipProgress {
                    capture_id: z.capture_id,
                    index: z.index,
                    done: z.done,
                    total: z.total,
                }),
                CoreEvent::Completed(i) => {
                    if Core::is_private(&i) {
                        self.core.forget_page(&i.id);
                    }
                    self.untidy.notify_one();
                    self.emit(Event::Completed {
                        item: self.view(&i, None),
                    });
                }
                CoreEvent::Failed(i) => {
                    diag::problem(&i);
                    self.emit(Event::Failed {
                        item: self.view(&i, None),
                    });
                }
                CoreEvent::OpenFile { id, path } => self.emit(Event::OpenFile {
                    id,
                    path: path_text(&path),
                }),
                CoreEvent::QueueFinished { name, .. } => self.emit(Event::QueueFinished { name }),
                CoreEvent::PlaySound { kind } => self.emit(Event::PlaySound { kind }),
                CoreEvent::MediaJob(j) => {
                    let state = format!("{:?} {} {:?}", j.state, j.attempt, j.output);
                    if self.may_wait(&j.id, state) {
                        continue;
                    }
                    self.emit(Event::MediaJob { job: j.into() });
                    self.update_activity();
                }
                CoreEvent::Grabber { project_id, event } => {
                    if let Some(update) = lists::grab_update(event) {
                        self.emit(Event::Grab {
                            project: project_id,
                            update,
                        });
                    }
                }
                CoreEvent::Notify { title, body } => self.emit(Event::Message {
                    text: texts::message(&title),
                    detail: (!body.is_empty()).then_some(body),
                }),
                // The desktop's windows and the browser extension. Here the calls that would
                // open them return what to show.
                _ => {}
            }
        }
        if !changed.is_empty() {
            self.tell_items(&changed, |items| Event::ItemsChanged { items });
        }
        if review || lost {
            self.review_holds();
            self.update_activity();
        }
    }

    /// Under the lock of [`Self::review_holds`]: why a download waits, read before a review, would
    /// be told after it and stay on the screen.
    pub(crate) fn tell_items(
        &self,
        items: &[prism_core::model::DownloadItem],
        event: impl FnOnce(Vec<Item>) -> Event,
    ) {
        let _one = self.reviewing.lock();
        let views = items.iter().map(|i| self.view(i, self.hold_of(&i.id)));
        self.emit(event(views.collect()));
    }

    /// Recounts what runs and tells the app when more than numbers changed. One count at a time,
    /// or an older one could be the last the app hears.
    pub(crate) fn update_activity(&self) {
        let _one = self.counting.lock();
        let now = self.count();
        let mut live = self.live.lock();
        if now.without_numbers() == live.activity.without_numbers() {
            return;
        }
        live.activity = now.clone();
        drop(live);
        self.emit(Event::Activity { activity: now });
    }

    /// The news of everything that moves, as one message, no more often than [`Event::Progress`]
    /// promises. `at_once`: a download has turned to something else.
    fn tell_moves(&self, at_once: bool) {
        let _one = self.counting.lock();
        let every = if self.hidden.load(Ordering::Relaxed) {
            PROGRESS_HIDDEN
        } else {
            PROGRESS_SHOWN
        };
        // The core has the same rhythm, and is a moment early now and then.
        let soon = |at: std::time::Instant| at.elapsed() < every.mul_f64(0.8);
        if !at_once && self.live.lock().told_at.is_some_and(soon) {
            return;
        }
        let now = self.count();
        let (items, activity) = {
            let mut live = self.live.lock();
            let first = live.told_at.replace(std::time::Instant::now()).is_none();
            let activity = (first || now != live.activity).then(|| now.clone());
            live.activity = now;
            let news = std::mem::take(&mut live.news);
            let items: Vec<Progress> = news
                .iter()
                .filter_map(|id| live.progress.get(id).cloned())
                .collect();
            (items, activity)
        };
        if !items.is_empty() || activity.is_some() {
            self.emit(Event::Progress { items, activity });
        }
    }

    /// Whether the app doesn't need this news of a transfer or a conversion: it is in the
    /// background, heard of it less than a second ago, and only a number has moved since. The
    /// next one follows, and the last one always has another `state`.
    pub(crate) fn may_wait(&self, id: &str, state: String) -> bool {
        let mut told = self.told.lock();
        let recent = |at: &std::time::Instant| at.elapsed() < PROGRESS_HIDDEN.mul_f64(0.9);
        if self.hidden.load(Ordering::Relaxed)
            && let Some((was, at)) = told.get(id)
            && *was == state
            && recent(at)
        {
            return true;
        }
        told.retain(|_, (_, at)| recent(at));
        told.insert(id.to_string(), (state, std::time::Instant::now()));
        false
    }

    /// Whether the user waits for a link, or has a question open: nothing rests then.
    pub(crate) fn asked(&self, on: bool) {
        self.asking.store(on, Ordering::Relaxed);
        if on && !self.hidden.load(Ordering::Relaxed) {
            self.rest.set(Duration::ZERO);
        }
    }

    /// What runs, and how much the core's threads may rest with that.
    fn count(&self) -> Activity {
        let running_queues: Vec<String> = self
            .core
            .queues()
            .into_iter()
            .filter(|q| q.running)
            .map(|q| q.id)
            .collect();
        let media = self.core.media_jobs().iter().any(|j| !j.state.finished());
        let sending = self.send.transfers().iter().any(|t| !t.state.is_over());
        let unread = self.unread_links();
        let network = self.network.lock();
        let live = self.live.lock();
        let mut a = Activity {
            waiting: unread,
            ..Default::default()
        };
        let (mut plain, mut torrents) = (false, false);
        let mut sizes_known = true;
        let mut left = 0u64;
        // Several times a second, so the list isn't copied.
        self.core.each_item(|i| {
            use prism_core::model::Status as S;
            if i.trashed {
                return;
            }
            if network.holds.contains_key(&i.id) {
                a.waiting += 1;
                return;
            }
            match i.status {
                S::Connecting | S::Downloading | S::Retrying | S::Processing => {
                    a.downloading += 1;
                    match i.kind {
                        prism_core::model::ItemKind::Torrent => torrents = true,
                        _ => plain = true,
                    }
                    let p = live.progress.get(&i.id);
                    let done = p.map_or(i.downloaded, |p| p.downloaded);
                    a.speed = a.speed.saturating_add(p.map_or(0, |p| p.speed));
                    a.done = a.done.saturating_add(done);
                    // Servers claim any size they like.
                    match p.and_then(|p| p.size).or(i.size) {
                        Some(s) => {
                            a.total = Some(a.total.unwrap_or(0).saturating_add(s));
                            left = left.saturating_add(s.saturating_sub(done));
                        }
                        None => sizes_known = false,
                    }
                    a.single = (a.downloading == 1).then(|| i.id.clone());
                }
                S::Queued
                    if i.queue_id
                        .as_ref()
                        .is_none_or(|q| running_queues.contains(q)) =>
                {
                    a.queued += 1;
                }
                _ => {}
            }
        });
        drop(network);
        if !sizes_known {
            a.total = None;
        } else {
            // Unknown while nothing moves.
            a.eta_secs = left.checked_div(a.speed);
        }
        a.seeding = live.seeding.iter().filter(|s| s.held.is_none()).count() as u32;
        a.upload_speed = live
            .seeding
            .iter()
            .fold(0, |sum, s| sum.saturating_add(s.speed));
        a.needs_background =
            a.downloading + a.queued + a.seeding > 0 || media || sending || live.sharing > 0;
        let sharing = live.sharing > 0;
        drop(live);
        // Under this lock: an app that comes back takes the heartbeat along right after it says so.
        let mut away = self.away.lock();
        let hidden = self.hidden.load(Ordering::Relaxed);
        // Only downloads from ordinary servers were found to be as fast with it. Everything else,
        // and whatever the user waits for, is served at once.
        let others = torrents || a.seeding > 0 || sending || sharing;
        let asked = !hidden && self.asking.load(Ordering::Relaxed);
        self.rest.set(if plain && !others && !asked {
            rest::for_downloads(hidden, a.speed)
        } else {
            Duration::ZERO
        });
        // It tells whether the system stopped the app, which matters only to what runs.
        if hidden && !a.needs_background {
            *away = None;
        } else if hidden && away.is_none() {
            *away = Some(network::Heartbeat::start(&self.handle));
        }
        a
    }

    /// Writes the phone's defaults (at the first start) and the way to the tools into the core's
    /// settings.
    fn prepare(&self, first: bool, tools: &serde_json::Value) {
        let dir = &self.config.download_dir;
        let now = self.core.settings();
        let mut patch = if first {
            settings::first_start(dir, &settings::language_of(&self.config.locale))
        } else if now.downloads.default_dir.as_os_str().is_empty() {
            serde_json::json!({"downloads": {"defaultDir": dir}})
        } else {
            serde_json::json!({})
        };
        settings::merge(&mut patch, tools);
        // Mostly everything is there already and nothing has to be written.
        let mut next = now.clone();
        if !first && next.apply_patch(&patch).is_ok() && next == now {
            return;
        }
        if let Err(e) = self.core.update_settings(&patch) {
            // They count in this run; only the disk doesn't have them.
            tracing::error!("the phone's settings aren't saved yet: {e:#}");
            self.unsaved.store(true, Ordering::Relaxed);
        }
    }

    /// Saves the settings that couldn't be saved at the start (a full disk).
    fn save_settings_again(&self) {
        if self.unsaved.swap(false, Ordering::Relaxed)
            && let Err(e) = self.core.update_settings(&serde_json::json!({}))
        {
            tracing::warn!("the settings still aren't saved: {e:#}");
            self.unsaved.store(true, Ordering::Relaxed);
        }
    }

    /// Gets the video tools ready once the first screen is up, not in an app the system woke for a
    /// moment in the background.
    fn warm_tools(self: &Arc<Self>) {
        if self.config.os != Os::Ios {
            return;
        }
        let me = Arc::downgrade(self);
        self.handle.spawn(async move {
            tokio::time::sleep(Duration::from_secs(2)).await;
            let visible = |p: Arc<Self>| !p.hidden.load(Ordering::Relaxed);
            if me.upgrade().is_some_and(visible) {
                let _ = tokio::task::spawn_blocking(tools::warm).await;
            }
        });
    }

    fn settings_changed(&self) {
        {
            // The app keeps what it hears last, so that has to be what was read last.
            let _one = self.telling_settings.lock();
            self.emit(Event::SettingsChanged {
                settings: self.app_settings(),
            });
        }
        self.untidy.notify_one();
        self.kept_to_wifi_changed();
        self.apply_network();
        self.apply_send_settings();
        self.browser_settings_changed();
    }
}

impl Drop for Prism {
    fn drop(&mut self) {
        // The last reference may go away on one of the runtime's own threads, where waiting
        // for it isn't allowed.
        if let Some(rt) = self.rt.lock().take() {
            rt.shutdown_background();
        }
    }
}

#[uniffi::export]
impl Prism {
    pub fn snapshot(&self) -> Snapshot {
        let b = self.core.bootstrap();
        let shares = self.open_shares();
        let (holds, question) = {
            let st = self.network.lock();
            (st.holds.clone(), st.question.clone())
        };
        let listed: HashSet<&str> = b.items.iter().map(|i| i.id.as_str()).collect();
        // Those that are downloads by now are still there until their event is told.
        let mut seats = self.seats.lock().clone();
        seats.retain(|s| !listed.contains(s.id.as_str()));
        let kept = network::KeptToWifi::of(&self.mobile.get());
        let live = self.live.lock();
        Snapshot {
            items: b
                .items
                .iter()
                .map(|i| types::item(i, holds.get(&i.id).copied(), kept.keeps(i)))
                .chain(seats)
                .collect(),
            categories: b.categories.into_iter().map(Category::from).collect(),
            queues: b.queues.into_iter().map(Queue::from).collect(),
            settings: AppSettings::of(&b.settings, &self.mobile.get()),
            progress: live.progress.values().cloned().collect(),
            seeding: live.seeding.clone(),
            media_jobs: self
                .core
                .media_jobs()
                .into_iter()
                .map(MediaJob::from)
                .collect(),
            activity: live.activity.clone(),
            shares,
            mobile_data_question: question,
        }
    }

    pub fn settings(&self) -> AppSettings {
        self.app_settings()
    }

    /// A screen about this download is open (its details, the player, "Finished"), or it closed.
    /// While one is open the download stays in the list, also with "Remove finished downloads
    /// from the list right away".
    pub fn show_item(&self, id: String, open: bool) {
        let mut shown = self.shown.lock();
        if open {
            shown.insert(id);
        } else {
            shown.remove(&id);
            self.untidy.notify_one();
        }
    }

    /// The Settings screen for this system.
    pub fn settings_schema(&self) -> Vec<Section> {
        let mut all = schema::schema(self.config.os);
        // From Android 11 the media store sees the files by itself, so the row did nothing.
        if self.config.os == Os::Android && api_level(&self.config.os_version) >= Some(30) {
            for group in all.iter_mut().flat_map(|s| &mut s.groups) {
                group.rows.retain(|r| r.path != "mobile.saveToGallery");
            }
        }
        all
    }

    /// Changes one setting: `path` from the schema, `value` as JSON. The new settings also come
    /// as [`Event::SettingsChanged`].
    pub fn set_setting(&self, path: String, value: String) -> Result<AppSettings, PrismError> {
        // A value of the wrong type is one thing, a full disk another.
        let refused = |e: anyhow::Error| {
            tracing::warn!("{path} not saved: {e:#}");
            if e.chain().any(|c| c.is::<serde_json::Error>()) {
                fail("This value can't be used here.", Fix::None)
            } else {
                error_of(e)
            }
        };
        let value: serde_json::Value =
            serde_json::from_str(&value).map_err(|e| refused(e.into()))?;
        let _in = self.enter();
        if let Some(own) = path.strip_prefix("mobile.") {
            self.mobile
                .patch(&settings::nested(own, value))
                .map_err(refused)?;
            if path == "mobile.verboseLog" {
                diag::set_verbose(self.mobile.get().verbose_log);
            }
            self.settings_changed();
        } else {
            self.core
                .update_settings(&settings::whole_patch(&path, value))
                .map_err(refused)?;
        }
        Ok(self.app_settings())
    }

    /// The system's news about the connection.
    pub fn set_connection(&self, connection: Connection) {
        let _in = self.handle.enter();
        let ((changed, moved), was_offline) = {
            let mut st = self.network.lock();
            let was_offline = st.connection_known && !st.connection.online;
            let news = st.connect(connection);
            st.keep_yes(&self.core);
            (news, was_offline)
        };
        if changed {
            tracing::info!(
                "connection: online {}, metered {}, roaming {}",
                connection.online,
                connection.metered,
                connection.roaming
            );
            self.apply_network();
            match connection.online {
                true if was_offline => self.connection_back(),
                true => self.read_what_waited(),
                false => {}
            }
        }
        if moved {
            // Its connections went with the old network. One being made this moment is new.
            if let Some(mut client) = self.tube_online.client.try_lock() {
                client.take();
            }
            self.core.network_changed();
            self.send.network_changed();
        }
    }

    /// The system's news about the battery.
    pub fn set_power(&self, power: Power) {
        let _in = self.handle.enter();
        let changed = self.network.lock().charge(power);
        if changed {
            self.apply_network();
        }
    }

    /// The answer to [`Event::MobileDataQuestion`]: `true` downloads them on mobile data,
    /// `false` leaves them waiting for Wi-Fi.
    pub fn answer_mobile_data(&self, ids: Vec<String>, yes: bool) {
        let _in = self.enter();
        self.mobile_data_answered(ids, yes);
        self.update_activity();
    }

    /// The app is no longer on the screen: everything is written down now, because the system may
    /// end the app without another word.
    pub async fn entered_background(self: Arc<Self>) {
        let me = self.clone();
        self.hidden.store(true, Ordering::Relaxed);
        self.core.set_progress_every(PROGRESS_HIDDEN);
        self.look_for_devices_hidden(true);
        // Without anything running there are no connections to lose.
        let runs = me.live.lock().activity.needs_background;
        {
            // Told more than once before the app is back: the first one knows whether the system
            // stopped the app since then.
            let mut away = self.away.lock();
            if !runs {
                *away = None;
            } else if away.is_none() {
                *away = Some(network::Heartbeat::start(&self.handle));
            }
        }
        let _ = self
            .change(async move {
                me.core.checkpoint().await;
                me.browser.flush();
                diag::flush();
                Ok(())
            })
            .await;
    }

    pub async fn entered_foreground(self: Arc<Self>) {
        let me = self.clone();
        self.hidden.store(false, Ordering::Relaxed);
        {
            let mut live = self.live.lock();
            live.news = live.progress.keys().cloned().collect();
            live.told_at = None;
        }
        self.core.set_progress_every(PROGRESS_SHOWN);
        self.look_for_devices_hidden(false);
        self.warm_tools();
        let frozen = self.away.lock().take().is_some_and(|h| h.missed());
        let _ = self
            .change(async move {
                if frozen {
                    me.core.network_changed();
                }
                me.core.ask_silent_servers_again();
                me.save_settings_again();
                me.resume_inbox();
                me.review_holds();
                me.send_foreground(frozen).await;
                me.core.remove_deleted_files().await;
                me.update_activity();
                Ok(())
            })
            .await;
    }

    /// Everything stops and is saved. Only for tests and "Close Prism".
    pub fn shutdown(&self) {
        let Some(rt) = self.rt.lock().take() else {
            return;
        };
        rt.block_on(async {
            let _ = tokio::time::timeout(Duration::from_secs(6), async {
                self.send.stop().await;
                self.core.shutdown().await;
            })
            .await;
        });
        self.browser.flush();
        diag::flush();
        rt.shutdown_timeout(Duration::from_secs(2));
    }
}

/// The whole door in `dir`, for tests of its insides.
#[cfg(test)]
pub(crate) fn started(dir: &std::path::Path) -> Arc<Prism> {
    struct Quiet;
    impl Listener for Quiet {
        fn on_event(&self, _: Event) {}
    }
    started_with(dir, Arc::new(Quiet))
}

#[cfg(test)]
pub(crate) fn started_with(dir: &std::path::Path, listener: Arc<dyn Listener>) -> Arc<Prism> {
    let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
    start_prism(
        StartConfig {
            data_dir: p("data"),
            cache_dir: p("cache"),
            download_dir: p("Prism"),
            tools_dir: p("tools"),
            os: Os::Any,
            os_version: String::new(),
            device_model: String::new(),
            device_name: String::new(),
            tablet: false,
            app_version: String::new(),
            locale: "en".into(),
            app_build: String::new(),
        },
        listener,
    )
    .unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The connection is back while the news about a download is still on its way: "Waiting for
    /// Wi-Fi" read before must not be the last the app hears.
    #[test]
    fn a_download_is_not_told_with_an_old_hold() {
        use std::sync::mpsc;
        struct Slow {
            here: mpsc::Sender<()>,
            go: parking_lot::Mutex<mpsc::Receiver<()>>,
            holds: parking_lot::Mutex<HashMap<String, Option<Hold>>>,
        }
        impl Listener for Slow {
            fn on_event(&self, event: Event) {
                match event {
                    Event::ItemsChanged { items } => {
                        // The news stops on its way. The review has to wait for it, or it would
                        // be the first to arrive.
                        self.here.send(()).unwrap();
                        let _ = self.go.lock().recv_timeout(Duration::from_millis(500));
                        let new = items.into_iter().map(|i| (i.id, i.hold));
                        self.holds.lock().extend(new);
                    }
                    Event::HoldsChanged { holds } => {
                        for (id, hold) in self.holds.lock().iter_mut() {
                            *hold = holds.get(id).copied();
                        }
                    }
                    _ => {}
                }
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let (here, there) = mpsc::channel();
        let (come, go) = mpsc::channel();
        let app = Arc::new(Slow {
            here,
            go: parking_lot::Mutex::new(go),
            holds: Default::default(),
        });
        let prism = started_with(dir.path(), app.clone());
        let item = prism_core::model::DownloadItem {
            id: "a".into(),
            ..Default::default()
        };
        let id = item.id.clone();
        prism.network.lock().holds.insert(id.clone(), Hold::Wifi);
        std::thread::scope(|s| {
            s.spawn(|| prism.forward(vec![CoreEvent::ItemUpdated(item)], false));
            there.recv().unwrap();
            {
                let _one = prism.reviewing.lock();
                prism.network.lock().holds.clear();
                let holds = HashMap::new();
                prism.emit(Event::HoldsChanged { holds });
            }
            come.send(()).unwrap();
        });
        assert_eq!(app.holds.lock().get(&id), Some(&None));
        prism.shutdown();
    }

    /// The row said "Connecting" while its video was being put together: only the progress knew.
    #[test]
    fn a_new_state_is_told_with_the_download_too() {
        #[derive(Default)]
        struct Told(parking_lot::Mutex<Vec<Vec<String>>>);
        impl Listener for Told {
            fn on_event(&self, event: Event) {
                if let Event::ItemsChanged { items } = event {
                    let ids = items.into_iter().map(|i| i.id);
                    self.0.lock().push(ids.collect());
                }
            }
        }
        use prism_core::model::Status as S;
        let dir = tempfile::tempdir().unwrap();
        let told = Arc::new(Told::default());
        let prism = started_with(dir.path(), told.clone());
        let link = prism_core::manager::NewItem {
            url: "https://a.test/a.mp4".into(),
            ..Default::default()
        };
        let later = prism_core::manager::StartMode::Later;
        let id = prism.core.add_items(vec![link], later).unwrap()[0]
            .id
            .clone();
        let progress = |status| {
            let p = prism_core::model::Progress {
                id: id.clone(),
                status,
                ..Default::default()
            };
            told.0.lock().clear();
            prism.forward(vec![CoreEvent::Progress(vec![p])], false);
            told.0.lock().iter().flatten().filter(|i| **i == id).count()
        };
        assert_eq!(progress(S::Downloading), 1);
        assert_eq!(progress(S::Downloading), 0, "nothing new");
        assert_eq!(progress(S::Processing), 1);
        prism.shutdown();
    }

    /// The app counts down to the next try by itself. It hears of a new time, not of one that has
    /// only passed.
    #[test]
    fn the_next_try_is_told_once() {
        let p = |next_try_at: Option<i64>, detail: &str| {
            Progress::from(prism_core::model::Progress {
                id: "a".into(),
                status: prism_core::model::Status::Retrying,
                detail: Some(format!("network error: reset — retrying in {detail} s")),
                next_try_at,
                ..Default::default()
            })
        };
        let mut live = Live::default();
        let mut told = |p: Progress| {
            live.take(std::iter::once(p));
            live.news.drain().count()
        };
        assert_eq!(told(p(Some(1000), "20")), 1);
        assert_eq!(told(p(Some(1000), "20")), 0);
        assert_eq!(told(p(None, "20")), 0, "it is being tried now");
        // The same wait again is another time.
        assert_eq!(told(p(Some(26_000), "20")), 1);
        assert_eq!(live.progress["a"].next_try_at, Some(26_000));
        live.take(std::iter::once(p(None, "20")));
        assert_eq!(live.progress["a"].next_try_at, None);
    }

    /// Its download is over and only its file is being finished: the last speed it had stayed on
    /// the screen and in the sum of all.
    #[test]
    fn a_file_being_finished_brings_nothing() {
        #[derive(Default)]
        struct Told(parking_lot::Mutex<Vec<Progress>>);
        impl Listener for Told {
            fn on_event(&self, event: Event) {
                if let Event::Progress { items, .. } = event {
                    self.0.lock().extend(items);
                }
            }
        }
        use prism_core::model::Status as S;
        let dir = tempfile::tempdir().unwrap();
        let told = Arc::new(Told::default());
        let prism = started_with(dir.path(), told.clone());
        let link = prism_core::manager::NewItem {
            url: "https://a.test/a.mp4".into(),
            ..Default::default()
        };
        let later = prism_core::manager::StartMode::Later;
        let mut item = prism.core.add_items(vec![link], later).unwrap().remove(0);
        let p = prism_core::model::Progress {
            id: item.id.clone(),
            status: S::Downloading,
            downloaded: 900,
            size: Some(1000),
            speed: 3_500_000,
            eta_secs: Some(1),
            ..Default::default()
        };
        prism.forward(vec![CoreEvent::Progress(vec![p])], false);
        let shown = || prism.snapshot().progress.remove(0);
        assert_eq!((shown().speed, shown().eta_secs), (3_500_000, Some(1)));
        item.status = S::Processing;
        told.0.lock().clear();
        for _ in 0..2 {
            prism.forward(vec![CoreEvent::ItemUpdated(item.clone())], false);
        }
        let all = std::mem::take(&mut *told.0.lock());
        assert_eq!(all, [shown()], "said once");
        assert_eq!((all[0].speed, all[0].eta_secs), (0, None));
        assert_eq!(all[0].status, Status::Processing);
        assert_eq!((all[0].downloaded, all[0].size), (900, Some(1000)));
        prism.shutdown();
    }

    /// The user sees the post's address of each of its videos. What works with one video of it goes
    /// on having its place.
    #[test]
    fn a_video_of_a_post_keeps_its_place_inside() {
        let dir = tempfile::tempdir().unwrap();
        let prism = started(dir.path());
        let page = "https://www.instagram.com/p/abc/";
        let marked = prism_video::post::address(page, 2);
        let video = prism_core::manager::NewItem {
            url: marked.clone(),
            kind: Some(prism_core::model::ItemKind::Video),
            ..Default::default()
        };
        let later = prism_core::manager::StartMode::Later;
        let id = prism.core.add_items(vec![video], later).unwrap()[0]
            .id
            .clone();
        assert_eq!(prism.item_view(&id).unwrap().url, page);
        let again = prism.ask_again(id.clone());
        assert_eq!(
            again,
            Some(Ask::Video {
                page_url: marked.clone()
            })
        );
        // The form of its properties sends back the address it shows.
        let change = |url: &str| {
            let change = crate::types::ItemChange {
                url: Some(url.into()),
                ..Default::default()
            };
            let done = prism.clone().change_item(id.clone(), change);
            prism.handle.block_on(done).unwrap();
            prism.core.item(&id).unwrap().url
        };
        assert_eq!(change(page), marked);
        let other = "https://www.instagram.com/p/def/";
        assert_eq!(change(other), other);
        prism.shutdown();
    }

    /// It counts four times a second while something runs, so the list isn't copied for it.
    #[test]
    fn counting_costs_much_less_than_a_copy_of_the_list() {
        let dir = tempfile::tempdir().unwrap();
        let prism = started(dir.path());
        let link = |n| prism_core::manager::NewItem {
            url: format!("https://a.test/{n}.bin"),
            ..Default::default()
        };
        let later = prism_core::manager::StartMode::Later;
        prism
            .core
            .add_items((0..5000).map(link).collect(), later)
            .unwrap();
        let best = |f: &dyn Fn()| {
            let run = |_| {
                let start = std::time::Instant::now();
                f();
                start.elapsed()
            };
            (0..15).map(run).min().unwrap()
        };
        let copy = best(&|| drop(prism.core.bootstrap_items()));
        let count = best(&|| prism.update_activity());
        assert!(count * 2 < copy, "{count:?}, a copy {copy:?}");
        prism.shutdown();
    }

    /// The core's threads rest only while downloads from ordinary servers run, never while the
    /// user waits for something or a device sends. In the background there is a heartbeat only
    /// while something would stop.
    #[test]
    fn threads_rest_only_with_plain_downloads() {
        let dir = tempfile::tempdir().unwrap();
        let prism = started(dir.path());
        // Nothing downloads before the phone says what it is connected to.
        prism.set_connection(Connection::default());
        let server = prism
            .handle
            .block_on(prism_testserver::TestServer::start(Default::default()))
            .unwrap();
        let link = prism_core::manager::NewItem {
            url: server.url("/file/a.bin?size=50M&throttle=256K"),
            ..Default::default()
        };
        let ms = Duration::from_millis;
        let until = |what: &str, done: &dyn Fn() -> bool| {
            let limit = std::time::Instant::now() + Duration::from_secs(30);
            while !done() {
                assert!(std::time::Instant::now() < limit, "too slow: {what}");
                std::thread::sleep(ms(20));
            }
        };
        assert_eq!(prism.rest.get(), Duration::ZERO);
        let now = prism_core::manager::StartMode::Now;
        let ids = {
            let _in = prism.enter();
            prism.core.add_items(vec![link], now).unwrap()
        };
        until("it rests", &|| prism.rest.get() == ms(8));
        // A question is open, and then answered.
        prism.asked(true);
        assert_eq!(prism.rest.get(), Duration::ZERO);
        prism.update_activity();
        assert_eq!(prism.rest.get(), Duration::ZERO);
        prism.asked(false);
        prism.update_activity();
        assert_eq!(prism.rest.get(), ms(8));
        // Something is being read for the share sheet.
        prism.live.lock().sharing = 1;
        prism.update_activity();
        assert_eq!(prism.rest.get(), Duration::ZERO);
        prism.live.lock().sharing = 0;

        prism.handle.block_on(prism.clone().entered_background());
        prism.update_activity();
        assert_eq!(prism.rest.get(), ms(20));
        assert!(prism.away.lock().is_some());
        prism.core.pause_items(&[ids[0].id.clone()]);
        until("nothing runs", &|| {
            prism.rest.get().is_zero() && prism.away.lock().is_none()
        });
        prism.core.start_items(&[ids[0].id.clone()]);
        until("it runs again", &|| {
            prism.rest.get() == ms(20) && prism.away.lock().is_some()
        });
        prism.handle.block_on(prism.clone().entered_foreground());
        assert!(prism.away.lock().is_none());
        prism.update_activity();
        assert_eq!(prism.rest.get(), Duration::ZERO, "the user is here");
        until("it rests again", &|| prism.rest.get() == ms(8));
        prism.set_power(Power {
            percent: 50,
            charging: false,
            saver: false,
        });
        assert_eq!(prism.rest.get(), ms(8), "that wasn't the user");
        prism.start_items(vec![ids[0].id.clone()]);
        assert_eq!(prism.rest.get(), Duration::ZERO);
        prism.shutdown();
    }

    /// In the background a transfer or a conversion is told once a second, its end at once.
    #[test]
    fn numbers_wait_in_the_background_and_ends_do_not() {
        let dir = tempfile::tempdir().unwrap();
        let prism = started(dir.path());
        let wait = |state: &str| prism.may_wait("t", state.into());
        assert!(!wait("runs") && !wait("runs"), "on the screen everything");
        prism.hidden.store(true, Ordering::Relaxed);
        assert!(wait("runs"));
        assert!(!prism.may_wait("another", "runs".into()));
        assert!(!wait("done") && wait("done"));
        std::thread::sleep(Duration::from_millis(950));
        assert!(!wait("done"));
        prism.shutdown();
    }

    /// The system wakes a frozen app in the background, and it says again that it is there: that
    /// it was frozen isn't forgotten, or its dead connections would stay after it is back.
    #[test]
    fn a_freeze_is_remembered_until_the_app_is_back() {
        let dir = tempfile::tempdir().unwrap();
        let prism = started(dir.path());
        let runs = |yes| prism.live.lock().activity.needs_background = yes;
        let leave = || prism.handle.block_on(prism.clone().entered_background());
        let missed = || prism.away.lock().as_ref().map(|h| h.missed());
        runs(true);
        leave();
        assert_eq!(missed(), Some(false));
        prism.away.lock().as_ref().unwrap().freeze();
        leave();
        assert_eq!(missed(), Some(true));
        runs(false);
        leave();
        assert_eq!(missed(), None, "nothing to lose");
        prism.shutdown();
    }

    /// The screen that asked is gone: a reading is of no use any more, a change goes on.
    #[test]
    fn a_change_outlives_its_caller_and_a_reading_does_not() {
        let dir = tempfile::tempdir().unwrap();
        let prism = started(dir.path());
        for change in [true, false] {
            let go = Arc::new(tokio::sync::Notify::new());
            let (tell, told) = std::sync::mpsc::channel();
            let may = go.clone();
            let work = async move {
                may.notified().await;
                tell.send(()).unwrap();
                Ok(())
            };
            prism.handle.block_on(async {
                let gone = if change {
                    tokio::time::timeout(Duration::ZERO, prism.change(work)).await
                } else {
                    tokio::time::timeout(Duration::ZERO, prism.run(work)).await
                };
                assert!(gone.is_err());
            });
            go.notify_one();
            let done = told.recv_timeout(Duration::from_secs(20));
            assert_eq!(done.is_ok(), change);
        }
        prism.shutdown();
    }
}
