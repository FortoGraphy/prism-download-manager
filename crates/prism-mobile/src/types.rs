//! What crosses into the apps. The core's own types carry job specs, engine state and paths in
//! `PathBuf`; these carry only what a screen shows, so a list update stays cheap.

use prism_core::events as ev;
use prism_core::manager as extract;
use prism_core::model as m;
use std::collections::HashMap;
use std::path::Path;

pub(crate) fn path_text(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// A text for the UI: `key` is the English text (the translation key), `args` fill its `{name}`
/// placeholders and `count` picks the plural form.
#[derive(Debug, Clone, PartialEq, Default, uniffi::Record)]
pub struct Text {
    pub key: String,
    pub args: HashMap<String, String>,
    pub count: Option<i64>,
}

impl Text {
    pub fn new(key: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            ..Default::default()
        }
    }

    pub fn arg(mut self, name: &str, value: impl ToString) -> Self {
        self.args.insert(name.into(), value.to_string());
        self
    }
}

/// What a failed call says. `text` is ready to be shown (after translation); `detail` is the
/// technical reason for "Details", never shown on its own.
#[derive(Debug, Clone, thiserror::Error, uniffi::Error)]
pub enum PrismError {
    #[error("{}", text.key)]
    Failed {
        text: Text,
        detail: Option<String>,
        fix: Fix,
    },
}

/// The one button that helps with an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, uniffi::Enum)]
pub enum Fix {
    #[default]
    None,
    /// "Try again".
    Retry,
    /// "Free up space": the storage screen.
    FreeSpace,
    /// "Enter user name and password".
    SignIn,
    /// "Open in Prism Browser": the page needs a person or a fresh link.
    OpenBrowser,
    /// "Change address".
    ChangeAddress,
    /// "Download again" from the start.
    Restart,
    /// "Choose another folder".
    ChooseFolder,
    /// "Choose quality" again.
    ChooseQuality,
    /// "Network settings" of the system.
    NetworkSettings,
    /// "Enter password" of an archive.
    ArchivePassword,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum ItemKind {
    Http,
    Ftp,
    Hls,
    Dash,
    Video,
    Torrent,
    Received,
}

impl From<m::ItemKind> for ItemKind {
    fn from(k: m::ItemKind) -> Self {
        match k {
            m::ItemKind::Http => Self::Http,
            m::ItemKind::Ftp => Self::Ftp,
            m::ItemKind::Hls => Self::Hls,
            m::ItemKind::Dash => Self::Dash,
            m::ItemKind::Video => Self::Video,
            m::ItemKind::Torrent => Self::Torrent,
            m::ItemKind::Received => Self::Received,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum Status {
    Idle,
    Queued,
    Connecting,
    Downloading,
    Retrying,
    Paused,
    Processing,
    Completed,
    Failed,
}

impl From<m::Status> for Status {
    fn from(s: m::Status) -> Self {
        match s {
            m::Status::Idle => Self::Idle,
            m::Status::Queued => Self::Queued,
            m::Status::Connecting => Self::Connecting,
            m::Status::Downloading => Self::Downloading,
            m::Status::Retrying => Self::Retrying,
            m::Status::Paused => Self::Paused,
            m::Status::Processing => Self::Processing,
            m::Status::Completed => Self::Completed,
            m::Status::Failed => Self::Failed,
        }
    }
}

/// Why a download waits although nobody paused it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum Hold {
    Offline,
    Wifi,
    Power,
    /// iOS: the system downloads it while Prism is closed.
    System,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Media {
    pub title: Option<String>,
    pub thumbnail: Option<String>,
    pub duration: Option<f64>,
    pub quality: Option<String>,
    pub site: Option<String>,
    pub page_url: Option<String>,
    pub playlist_index: Option<u32>,
    pub part_start: Option<f64>,
    pub part_end: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ArchiveState {
    Extracting,
    Extracted,
    NeedsPassword,
    Waiting,
    Failed,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Archive {
    pub state: ArchiveState,
    pub folder: Option<String>,
    pub problem: Option<Text>,
    pub skipped: u64,
    pub deleted: bool,
}

/// One row of the download list.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Item {
    pub id: String,
    pub kind: ItemKind,
    pub url: String,
    /// The site it comes from ("youtube.com", "BitTorrent").
    pub host: String,
    pub file_name: String,
    pub path: String,
    pub save_dir: String,
    pub size: Option<u64>,
    pub downloaded: u64,
    pub status: Status,
    pub hold: Option<Hold>,
    pub error: Option<Text>,
    pub error_detail: Option<String>,
    pub fix: Fix,
    pub category: String,
    pub queue_id: Option<String>,
    pub description: String,
    pub referer: Option<String>,
    pub added_at: i64,
    pub finished_at: Option<i64>,
    pub resumable: Option<bool>,
    pub connections: u8,
    pub speed_limit: u64,
    pub checksum: Option<String>,
    pub trashed: bool,
    pub position: i64,
    pub pinned: bool,
    pub wifi_only: bool,
    pub media: Option<Media>,
    pub archive: Option<Archive>,
    /// "Extract" makes sense for it.
    pub extractable: bool,
    /// Icon of Prism's own set, and the design token of its tint ("type-video").
    pub icon: String,
    pub tint: String,
    /// When it was last started, in milliseconds.
    #[uniffi(default = None)]
    pub last_try_at: Option<i64>,
    /// From a private tab: the sign-in of ordinary tabs never goes with it.
    #[uniffi(default = false)]
    pub private: bool,
    /// Settings keep it to Wi-Fi ("Torrents only on Wi-Fi", or only Wi-Fi for everything),
    /// whatever [`Self::wifi_only`] says: its switch is on, and that is why. A yes in
    /// [`crate::Prism::answer_mobile_data`] lifts it for one torrent, not when it is for everything.
    #[uniffi(default = false)]
    pub wifi_by_settings: bool,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Progress {
    pub id: String,
    pub status: Status,
    pub downloaded: u64,
    pub size: Option<u64>,
    /// Bytes per second.
    pub speed: u64,
    pub eta_secs: Option<u64>,
    pub connections: u32,
    pub detail: Option<Text>,
    /// 0–1 when the size isn't known (a part of a video, processing).
    pub fraction: Option<f64>,
    /// When a retrying one is tried again, in milliseconds since 1970: for a countdown of the
    /// app's own. `None`, or a time that has passed: it is being tried now, and nothing says when
    /// that ends. The core doesn't tell when a known time only passes.
    #[uniffi(default = None)]
    pub next_try_at: Option<i64>,
}

impl Progress {
    /// Whether the app has to hear of it after `was`.
    pub(crate) fn is_news(&self, was: &Self) -> bool {
        let mut same = self.clone();
        same.next_try_at = same.next_try_at.or(was.next_try_at);
        same != *was
    }

    /// The download is over and its file is being finished: no bytes come any more. Returns what
    /// is new about it, `None` when it said so already.
    pub(crate) fn stands(&mut self) -> Option<Self> {
        if self.status == Status::Processing && self.speed == 0 && self.eta_secs.is_none() {
            return None;
        }
        self.status = Status::Processing;
        (self.speed, self.eta_secs, self.connections) = (0, None, 0);
        (self.detail, self.fraction, self.next_try_at) = (None, None, None);
        Some(self.clone())
    }
}

impl From<m::Progress> for Progress {
    fn from(p: m::Progress) -> Self {
        Self {
            id: p.id,
            status: p.status.into(),
            downloaded: p.downloaded,
            size: p.size,
            speed: p.speed,
            eta_secs: p.eta_secs,
            connections: p.connections,
            detail: p.detail.as_deref().map(crate::texts::detail),
            fraction: p.fraction,
            next_try_at: p.next_try_at,
        }
    }
}

pub(crate) fn host_of(url: &str) -> String {
    if url.starts_with("magnet:") {
        return "BitTorrent".into();
    }
    url::Url::parse(url)
        .ok()
        .and_then(|u| {
            u.host_str()
                .map(|h| h.trim_start_matches("www.").to_string())
        })
        .unwrap_or_default()
}

/// A row for a link nobody knows anything about yet. See [`crate::share::Seat`].
pub(crate) fn waiting_item(
    id: &str,
    url: &str,
    title: Option<&str>,
    settings: prism_core::settings::Settings,
) -> Item {
    let host = host_of(url);
    let named = prism_core::manager::name_from_url(url);
    // "photo.zip" says more than the site, "watch" doesn't.
    let named = url::Url::parse(url)
        .is_ok_and(|u| {
            u.path_segments()
                .and_then(|mut s| s.next_back())
                .is_some_and(|last| last.contains('.') && !last.ends_with(".html"))
        })
        .then_some(named);
    let title = title.map(str::trim).filter(|t| !t.is_empty());
    let name = title
        .map(String::from)
        .or(named)
        .unwrap_or_else(|| crate::social::site_name(&host));
    let now = chrono::Utc::now().timestamp_millis();
    let (icon, tint) = crate::texts::file_visual(&name, m::ItemKind::Http, "other");
    Item {
        id: id.into(),
        kind: ItemKind::Http,
        url: url.into(),
        host,
        file_name: name,
        path: String::new(),
        save_dir: path_text(&settings.downloads.default_dir),
        size: None,
        downloaded: 0,
        status: Status::Connecting,
        hold: None,
        error: None,
        error_detail: None,
        fix: Fix::None,
        category: "other".into(),
        queue_id: None,
        description: String::new(),
        referer: None,
        added_at: now,
        finished_at: None,
        resumable: None,
        connections: 0,
        speed_limit: 0,
        checksum: None,
        trashed: false,
        position: i64::MAX,
        pinned: false,
        wifi_only: false,
        media: None,
        archive: None,
        extractable: false,
        icon: icon.into(),
        tint: tint.into(),
        last_try_at: Some(now),
        private: false,
        wifi_by_settings: false,
    }
}

/// An address as the site has it: Prism's own mark, which video of a post it is, stays inside.
pub(crate) fn plain(url: &str) -> String {
    prism_video::post::split(url).0.to_string()
}

/// What the list calls a download: a video whose page hasn't been read has only its site.
fn shown_name(i: &m::DownloadItem) -> String {
    let unread = i.kind == m::ItemKind::Video
        && i.status != m::Status::Completed
        && i.downloaded == 0
        && i.media.as_ref().is_some_and(|m| m.title.is_none())
        && i.file_name.starts_with("Video");
    if unread {
        crate::social::site_name(&host_of(&i.url))
    } else {
        i.file_name.clone()
    }
}

/// `wifi_by_settings`: see there.
pub(crate) fn item(i: &m::DownloadItem, hold: Option<Hold>, wifi_by_settings: bool) -> Item {
    let archive = extract::archive_note(i).map(|n| Archive {
        state: match n.state {
            extract::ArchiveState::Extracting => ArchiveState::Extracting,
            extract::ArchiveState::Extracted => ArchiveState::Extracted,
            extract::ArchiveState::NeedsPassword => ArchiveState::NeedsPassword,
            extract::ArchiveState::Waiting => ArchiveState::Waiting,
            extract::ArchiveState::Failed => ArchiveState::Failed,
        },
        folder: n.folder.as_deref().map(path_text),
        problem: n.reason.as_deref().map(crate::texts::archive_problem),
        skipped: n.skipped,
        deleted: n.deleted,
    });
    let (error, fix) = match (&i.error, i.status) {
        (Some(e), m::Status::Failed) => {
            let (t, f) = crate::texts::error(e);
            // Without a connection it would wait. A server that was never found is a mistyped address.
            let typo = f == Fix::NetworkSettings
                && matches!(i.kind, m::ItemKind::Http | m::ItemKind::Ftp)
                && i.downloaded == 0
                && i.final_url.is_none();
            (Some(t), if typo { Fix::ChangeAddress } else { f })
        }
        _ => (None, Fix::None),
    };
    let (icon, tint) = crate::texts::file_visual(&i.file_name, i.kind, &i.category);
    Item {
        id: i.id.clone(),
        kind: i.kind.into(),
        host: i
            .media
            .as_ref()
            .and_then(|m| m.site.clone())
            .map(|s| s.trim_start_matches("www.").to_string())
            .unwrap_or_else(|| host_of(i.final_url.as_deref().unwrap_or(&i.url))),
        url: plain(&i.url),
        file_name: shown_name(i),
        path: path_text(&i.path()),
        save_dir: path_text(&i.save_dir),
        size: i.size,
        downloaded: i.downloaded,
        status: i.status.into(),
        hold,
        error,
        error_detail: i
            .error
            .as_deref()
            .filter(|_| i.status == m::Status::Failed)
            .map(crate::texts::details),
        fix,
        category: i.category.clone(),
        queue_id: i.queue_id.clone(),
        description: i.description.clone(),
        referer: i.referer.clone(),
        added_at: i.added_at,
        last_try_at: i.last_try_at,
        private: prism_core::manager::Core::is_private(i),
        wifi_by_settings,
        finished_at: i.finished_at,
        resumable: i.resumable,
        connections: i.connections,
        speed_limit: i.speed_limit,
        checksum: i.checksum.clone(),
        trashed: i.trashed,
        position: i.position,
        pinned: i.pinned,
        wifi_only: prism_core::manager::wifi_only(i),
        media: i.media.as_ref().map(|m| Media {
            title: m.title.clone(),
            thumbnail: m.thumbnail.clone(),
            duration: m.duration,
            quality: m.quality.clone(),
            site: m.site.clone(),
            page_url: m.page_url.as_deref().map(plain),
            playlist_index: m.playlist_index,
            part_start: m.section.map(|s| s.start),
            part_end: m.section.map(|s| s.end),
        }),
        archive,
        extractable: i.status == m::Status::Completed && extract::is_extractable(i),
        icon: icon.into(),
        tint: tint.into(),
    }
}

// ----- lists ---------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Category {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub extensions: Vec<String>,
    /// Empty: a folder with the category's name in the download folder.
    pub save_dir: Option<String>,
    pub builtin: bool,
    pub position: i64,
}

impl From<m::Category> for Category {
    fn from(c: m::Category) -> Self {
        let builtin_icon = |id: &str| {
            [
                "video",
                "music",
                "documents",
                "programs",
                "compressed",
                "images",
                "other",
            ]
            .contains(&id)
        };
        // The core stores the built-in icons as "cat-…"; those aren't picks (see present.ts).
        let icon = if c.icon.is_empty() || c.icon.starts_with("cat-") || c.icon == "custom-folder" {
            if builtin_icon(&c.id) {
                c.id.clone()
            } else {
                "custom-folder".into()
            }
        } else {
            c.icon.clone()
        };
        Self {
            id: c.id,
            name: c.name,
            icon,
            extensions: c.extensions,
            save_dir: c.save_dir.as_deref().map(path_text),
            builtin: c.builtin,
            position: c.position,
        }
    }
}

impl From<Category> for m::Category {
    fn from(c: Category) -> Self {
        Self {
            id: c.id,
            name: c.name,
            icon: c.icon,
            extensions: c.extensions,
            save_dir: c.save_dir.filter(|d| !d.trim().is_empty()).map(Into::into),
            builtin: c.builtin,
            position: c.position,
        }
    }
}

/// What happens when a queue finishes. The desktop's power actions don't exist on a phone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum AfterQueue {
    Nothing,
    Sound,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Schedule {
    pub enabled: bool,
    /// "HH:MM", local time.
    pub start_time: Option<String>,
    pub stop_time: Option<String>,
    /// 1 = Monday … 7 = Sunday; empty = every day.
    pub days: Vec<u8>,
    /// "YYYY-MM-DD": once, on that day.
    pub once_date: Option<String>,
    pub retry_failed: bool,
    pub after: AfterQueue,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Queue {
    pub id: String,
    pub name: String,
    pub max_concurrent: u32,
    pub speed_limit: u64,
    pub position: i64,
    pub builtin: bool,
    pub running: bool,
    pub schedule: Schedule,
}

impl From<m::Queue> for Queue {
    fn from(q: m::Queue) -> Self {
        Self {
            id: q.id,
            name: q.name,
            max_concurrent: q.max_concurrent,
            speed_limit: q.speed_limit,
            position: q.position,
            builtin: q.builtin,
            running: q.running,
            schedule: Schedule {
                enabled: q.schedule.enabled,
                start_time: q.schedule.start_time,
                stop_time: q.schedule.stop_time,
                days: q.schedule.days,
                once_date: q.schedule.once_date,
                retry_failed: q.schedule.retry_failed,
                after: if q.schedule.on_complete == m::PostAction::Sound {
                    AfterQueue::Sound
                } else {
                    AfterQueue::Nothing
                },
            },
        }
    }
}

impl From<Queue> for m::Queue {
    fn from(q: Queue) -> Self {
        Self {
            id: q.id,
            name: q.name,
            max_concurrent: q.max_concurrent,
            speed_limit: q.speed_limit,
            position: q.position,
            builtin: q.builtin,
            running: q.running,
            schedule: m::Schedule {
                enabled: q.schedule.enabled,
                start_time: q.schedule.start_time,
                stop_time: q.schedule.stop_time,
                days: q.schedule.days,
                once_date: q.schedule.once_date,
                retry_failed: q.schedule.retry_failed,
                on_complete: match q.schedule.after {
                    AfterQueue::Nothing => m::PostAction::None,
                    AfterQueue::Sound => m::PostAction::Sound,
                },
                wake: false,
            },
        }
    }
}

// ----- the "Download file" sheet ----------------------------------------------------------------

/// How a new download begins.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum Start {
    Now,
    Later,
    Queue { id: String },
}

impl From<Start> for prism_core::manager::StartMode {
    fn from(s: Start) -> Self {
        match s {
            Start::Now => Self::Now,
            Start::Later => Self::Later,
            Start::Queue { id } => Self::Queue(id),
        }
    }
}

/// When a file of that name is already there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Conflict {
    Rename,
    Overwrite,
}

impl From<Conflict> for prism_core::settings::ConflictAction {
    fn from(c: Conflict) -> Self {
        match c {
            Conflict::Rename => Self::Rename,
            Conflict::Overwrite => Self::Overwrite,
        }
    }
}

/// A file waiting for the user's decision ("Download file").
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Capture {
    pub id: String,
    pub kind: ItemKind,
    pub url: String,
    pub host: String,
    pub file_name: String,
    pub size: Option<u64>,
    pub mime: Option<String>,
    pub resumable: Option<bool>,
    pub category: String,
    pub save_dir: String,
    /// The server is still being asked; name and size may change.
    pub probing: bool,
    pub problem: Option<Text>,
    pub exists: bool,
    pub needs_auth: bool,
    /// The same address is already in the list.
    pub already: Option<String>,
    /// A ZIP whose contents can be listed ("What's inside").
    pub zip: bool,
    pub icon: String,
    pub tint: String,
    /// A stream (an address of a `.m3u8` or `.mpd`): the quality that will be saved ("720p"), the
    /// best one up to the preferred quality in Settings. Unknown while `probing`, and when the
    /// stream has only one and doesn't say which.
    #[uniffi(default = None)]
    pub quality: Option<String>,
    /// The server answers with a `.torrent` file, however the address and the type look. Known
    /// once it isn't `probing` any more. To download what is in it: [`crate::Prism::open_from_page`]
    /// with the same address and session, and [`crate::Prism::capture_cancel`] for this one.
    #[uniffi(default = false)]
    pub is_torrent: bool,
}

impl From<ev::CaptureInfo> for Capture {
    fn from(c: ev::CaptureInfo) -> Self {
        let (icon, tint) = crate::texts::file_visual(&c.file_name, c.kind, &c.category);
        Self {
            host: crate::types::host_of(c.final_url.as_deref().unwrap_or(&c.url)),
            zip: c.file_name.to_ascii_lowercase().ends_with(".zip")
                && c.kind == m::ItemKind::Http
                && c.resumable != Some(false),
            id: c.id,
            quality: c.quality,
            is_torrent: c.torrent,
            kind: c.kind.into(),
            url: c.url,
            file_name: c.file_name,
            size: c.size,
            mime: c.mime,
            resumable: c.resumable,
            category: c.category,
            save_dir: path_text(&c.save_dir),
            probing: c.probing,
            problem: c.probe_error.as_deref().map(|e| crate::texts::error(e).0),
            exists: c.exists,
            needs_auth: c.needs_auth,
            already: c.already,
            icon: icon.into(),
            tint: tint.into(),
        }
    }
}

/// The answer to [`Capture`]; `None` keeps what the sheet offered.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct CaptureAnswer {
    pub id: String,
    pub file_name: Option<String>,
    pub save_dir: Option<String>,
    pub category: Option<String>,
    pub description: Option<String>,
    pub start: Start,
    pub username: Option<String>,
    pub password: Option<String>,
    /// Remember the folder for the category.
    pub remember_dir: bool,
    pub conflict: Option<Conflict>,
    pub wifi_only: Option<bool>,
    pub extract: Option<bool>,
    /// The panel said "over mobile data" ([`crate::MobileDataNeed::OverMobile`]) and its button was
    /// tapped: nothing asks about it again. Not when the panel didn't say so. "Wait for Wi-Fi" is
    /// `wifi_only = true`.
    #[uniffi(default = false)]
    pub over_mobile: bool,
}

/// Whether the panel's button was a yes to mobile data. "Wait for Wi-Fi" counts more.
pub(crate) fn by_panel(over_mobile: bool, wifi_only: Option<bool>) -> bool {
    over_mobile && wifi_only != Some(true)
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ZipEntry {
    pub index: u32,
    pub path: String,
    pub size: u64,
    pub encrypted: bool,
    pub extractable: bool,
}

/// What is in an archive on the disk, see `Prism.archive_contents`.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ArchiveContents {
    /// The first files in the archive's own order, as many as were asked for.
    pub files: Vec<ArchiveFile>,
    /// How many files there are, and their unpacked size together.
    pub count: u32,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ArchiveFile {
    /// Its path in the archive, folders separated by `/`.
    pub path: String,
    pub size: u64,
    /// It needs a password to be extracted.
    pub encrypted: bool,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Link {
    pub url: String,
    pub file_name: String,
    pub size: Option<u64>,
    pub category: String,
    pub text: Option<String>,
    pub icon: String,
    pub tint: String,
}

/// Many links at once ("Download links").
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Batch {
    pub id: String,
    pub page_url: Option<String>,
    pub links: Vec<Link>,
}

impl From<ev::BatchInfo> for Batch {
    fn from(b: ev::BatchInfo) -> Self {
        Self {
            id: b.id,
            page_url: b.page_url,
            links: b
                .entries
                .into_iter()
                .map(|e| {
                    let kind = m::ItemKind::from_url(&e.url);
                    let (icon, tint) = crate::texts::file_visual(&e.file_name, kind, &e.category);
                    Link {
                        url: e.url,
                        file_name: e.file_name,
                        size: e.size,
                        category: e.category,
                        text: e.text,
                        icon: icon.into(),
                        tint: tint.into(),
                    }
                })
                .collect(),
        }
    }
}

// ----- videos -----------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum AudioFormat {
    Mp3,
    M4a,
    Opus,
    Flac,
    Wav,
}

impl AudioFormat {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::Mp3 => "mp3",
            Self::M4a => "m4a",
            Self::Opus => "opus",
            Self::Flac => "flac",
            Self::Wav => "wav",
        }
    }
}

/// A quality to pick. `json` goes back unchanged when it is chosen.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Quality {
    pub id: String,
    pub audio: bool,
    /// "1080p60 · MP4".
    pub label: String,
    pub sub_label: String,
    pub height: Option<u32>,
    pub fps: Option<f64>,
    pub hdr: bool,
    pub size: Option<u64>,
    pub audio_format: Option<String>,
    pub audio_lang: Option<String>,
    pub json: String,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SubtitleOffer {
    pub lang: String,
    pub name: Option<String>,
    pub auto: bool,
    pub url: Option<String>,
    pub ext: Option<String>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Chapter {
    pub start: f64,
    pub end: f64,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PlaylistVideo {
    pub url: String,
    pub title: Option<String>,
    pub duration: Option<f64>,
    pub thumbnail: Option<String>,
    pub index: u32,
}

/// What a video page offers.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct VideoOffer {
    pub page_url: String,
    pub title: String,
    pub author: Option<String>,
    pub thumbnail: Option<String>,
    pub duration: Option<f64>,
    pub live: bool,
    pub drm: bool,
    pub qualities: Vec<Quality>,
    /// The quality the settings would pick.
    pub preferred: Option<String>,
    pub subtitles: Vec<SubtitleOffer>,
    pub chapters: Vec<Chapter>,
    pub audio_languages: Vec<String>,
    /// Filled for a playlist; then there are no qualities, one is picked for all.
    pub playlist: Vec<PlaylistVideo>,
}

/// What to download from a [`VideoOffer`]. `None` follows the settings.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct VideoAnswer {
    pub page_url: String,
    pub title: Option<String>,
    pub thumbnail: Option<String>,
    pub duration: Option<f64>,
    /// [`Quality::json`]; `None` picks by `height` / `audio`, else by the settings.
    pub quality: Option<String>,
    pub height: Option<u32>,
    pub audio: bool,
    pub audio_format: Option<AudioFormat>,
    pub container: Option<String>,
    pub embed_subtitles: Option<bool>,
    pub write_subtitles: Option<bool>,
    pub auto_subtitles: Option<bool>,
    pub subtitle_langs: Vec<String>,
    pub part_start: Option<f64>,
    pub part_end: Option<f64>,
    pub file_name: Option<String>,
    pub save_dir: Option<String>,
    pub conflict: Option<Conflict>,
    /// The picked videos of a playlist.
    pub playlist: Vec<PlaylistVideo>,
    pub one_at_a_time: bool,
    pub playlist_folder: Option<bool>,
    pub start: Start,
    pub wifi_only: Option<bool>,
    /// The page's session from Prism Browser.
    pub session: Option<WebSession>,
    /// What to do with sponsored parts in this video.
    #[uniffi(default = None)]
    pub sponsorblock: Option<SponsorParts>,
    /// "Change quality": the video in the list whose place this one takes, with its name, folder
    /// and queue. An unfinished one goes away in the same step. A finished one stays with its
    /// file until the new one is whole. On an error everything stays as it was.
    #[uniffi(default = None)]
    pub replaces: Option<String>,
    /// As [`CaptureAnswer::over_mobile`].
    #[uniffi(default = false)]
    pub over_mobile: bool,
}

/// Sponsored parts of a YouTube video, as people marked them for SponsorBlock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SponsorParts {
    Keep,
    /// Chapters of their own.
    Mark,
    Remove,
}

/// Cookies and user agent of a tab, for a download that needs its sign-in.
#[derive(Debug, Clone, PartialEq, Default, uniffi::Record)]
pub struct WebSession {
    pub cookies: Option<String>,
    pub user_agent: Option<String>,
    pub referer: Option<String>,
    /// From a private tab: the list doesn't keep the page, and what the server needs to hear of
    /// it is forgotten with the finished file.
    #[uniffi(default = false)]
    pub private: bool,
}

// ----- torrents ---------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct TorrentFile {
    pub index: u32,
    pub path: String,
    pub size: u64,
    pub picked: bool,
    pub icon: String,
    pub tint: String,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct TorrentOffer {
    /// Goes back to `torrent_add`.
    pub id: String,
    pub name: String,
    pub size: u64,
    pub files: Vec<TorrentFile>,
    pub already: Option<String>,
    pub free_space: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Peer {
    pub address: String,
    pub client: Option<String>,
    pub downloaded: u64,
    pub speed: u64,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Seed {
    pub id: String,
    pub uploaded: u64,
    pub speed: u64,
    pub ratio: f64,
    pub peers: u32,
    /// It waits: for a connection it may use, or for the charger.
    #[uniffi(default = None)]
    pub held: Option<Hold>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Segment {
    pub start: u64,
    pub pos: u64,
    pub end: u64,
    pub speed: u64,
    pub state: String,
}

/// The detail screen.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Details {
    pub item: Item,
    pub progress: Option<Progress>,
    pub segments: Vec<Segment>,
    /// Two samples a second, oldest first.
    pub speed_history: Vec<u64>,
    /// Torrents: runs of pieces, each 0–1 done.
    pub pieces: Vec<f32>,
    pub pieces_done: u32,
    pub pieces_total: u32,
    pub peers: Vec<Peer>,
    pub peers_known: u32,
    pub seed: Option<Seed>,
}

/// Changed properties of a download; `None` = as it is.
#[derive(Debug, Clone, PartialEq, Default, uniffi::Record)]
pub struct ItemChange {
    pub file_name: Option<String>,
    pub save_dir: Option<String>,
    pub description: Option<String>,
    pub category: Option<String>,
    pub url: Option<String>,
    pub connections: Option<u8>,
    pub speed_limit: Option<u64>,
    /// "" removes it.
    pub checksum: Option<String>,
    pub username: Option<String>,
    pub password: Option<String>,
    pub wifi_only: Option<bool>,
}

impl From<prism_core::manager::Seeding> for Seed {
    fn from(s: prism_core::manager::Seeding) -> Self {
        Self {
            id: s.id,
            uploaded: s.uploaded,
            speed: s.speed,
            ratio: s.ratio,
            peers: s.peers,
            held: s.held.map(crate::network::hold_of),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A mistyped address offered the phone's network settings.
    #[test]
    fn a_server_that_was_never_found_is_a_mistyped_address() {
        let failed = |change: fn(&mut m::DownloadItem)| {
            let mut i = m::DownloadItem {
                url: "https://exmaple.test/a.zip".into(),
                status: m::Status::Failed,
                error: Some("dns error: no such host is known".into()),
                ..Default::default()
            };
            change(&mut i);
            item(&i, None, false).fix
        };
        assert_eq!(failed(|_| ()), Fix::ChangeAddress);
        assert_eq!(failed(|i| i.downloaded = 1), Fix::NetworkSettings);
        let known = |i: &mut m::DownloadItem| i.final_url = Some(i.url.clone());
        assert_eq!(failed(known), Fix::NetworkSettings);
        assert_eq!(
            failed(|i| i.kind = m::ItemKind::Video),
            Fix::NetworkSettings
        );
    }

    /// Prism's own mark on a video of a post went out with "Copy link".
    #[test]
    fn a_video_of_a_post_shows_the_posts_address() {
        let page = "https://www.instagram.com/reel/BQ0eAlwhDrw/";
        let marked = prism_video::post::address(page, 2);
        let seen = item(
            &m::DownloadItem {
                kind: m::ItemKind::Video,
                url: marked.clone(),
                media: Some(m::MediaInfo {
                    page_url: Some(marked),
                    ..Default::default()
                }),
                ..Default::default()
            },
            None,
            false,
        );
        assert_eq!(seen.url, page);
        assert_eq!(seen.media.unwrap().page_url.as_deref(), Some(page));
        assert_eq!(plain("https://a.test/#t=2"), "https://a.test/#t=2");
    }
}
