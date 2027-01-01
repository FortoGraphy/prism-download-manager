//! Adding downloads: the "Download File" capture flow, batches, browser IPC messages,
//! video captures and torrents.

use super::{Core, jobs};
use crate::categories;
use crate::events::*;
use crate::ipc::{BoxFuture, IpcHandler};
use crate::model::*;
use crate::settings::{ConflictAction, SessionSharing, Settings};
use anyhow::{Result, anyhow};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::PathBuf;

/// How a newly added download should begin.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq, Default)]
#[serde(tag = "type", content = "queueId", rename_all = "camelCase")]
pub enum StartMode {
    /// Start immediately.
    #[default]
    Now,
    /// Add to the list without starting ("Download later").
    Later,
    /// Add to a queue (starts when the queue runs).
    Queue(String),
}

/// Network context of a download as captured from the browser or typed by the user.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NewItem {
    /// The id it gets in the list, when whoever adds it has shown it already.
    pub id: Option<String>,
    pub url: String,
    pub kind: Option<ItemKind>,
    pub file_name: Option<String>,
    pub save_dir: Option<PathBuf>,
    pub category: Option<String>,
    pub description: String,
    pub referer: Option<String>,
    pub cookies: Option<String>,
    pub user_agent: Option<String>,
    pub headers: Vec<(String, String)>,
    pub method: Option<String>,
    pub post_data: Option<String>,
    pub size: Option<u64>,
    pub mirrors: Vec<String>,
    pub checksum: Option<String>,
    pub username: Option<String>,
    pub password: Option<String>,
    pub conflict: Option<ConflictAction>,
    pub media: Option<MediaInfo>,
    /// Pre-built job spec (video / torrent jobs).
    pub request: Option<serde_json::Value>,
    pub grabber_project: Option<String>,
    /// The HLS/DASH quality picked from the page menu's list (`None`: the best one).
    pub variant: Option<prism_engine::VariantSelection>,
    /// "Open when finished" ticked or unticked in the window (`None`: as Settings › Downloads
    /// says, #391).
    pub open_when_finished: Option<bool>,
    /// Extract its archive once finished (`None`: as Settings › Downloads › Archives says).
    pub extract: Option<bool>,
    /// Never over mobile data (see [`super::holds`]).
    pub wifi_only: Option<bool>,
    /// The user chose mobile data for it already (see [`Core::choose_metered`]).
    pub over_mobile: bool,
    /// See [`CaptureDecision::untyped`].
    pub untyped: bool,
}

pub(crate) struct PendingCapture {
    pub info: CaptureInfo,
    pub item: NewItem,
    /// "What's inside" a ZIP: its files once listed, and the files downloaded on their own,
    /// which stop when the capture goes away.
    pub peek: super::peek::PeekSlot,
    /// The name unless the server names the file (a stream named after its page, #59).
    pub fallback_name: Option<String>,
    /// When its dialog opened (the same download handed over twice opens it once, #196).
    pub opened: std::time::Instant,
    /// See [`Core::capture_at_once`].
    pub at_once: bool,
}

/// A confirmed download whose server hasn't answered yet (see [`Core::answered_late`]).
pub(crate) enum Confirmed {
    /// On its way to the list, with the answer that came meanwhile.
    Adding(Option<jobs::ProbeResult>),
    /// The item in the list.
    Added(String),
}

/// How long the same link handed over by the browser again brings its open dialog forward
/// instead of opening a second one (#196: two copies of the extension, or a site that starts
/// the same download twice).
const SAME_CAPTURE_WINDOW: std::time::Duration = std::time::Duration::from_secs(30);
/// How long the server's answer is kept open for a download that begins at once.
const KEEP_ANSWER: std::time::Duration = std::time::Duration::from_secs(10);

/// The user's answer in the "Download File" dialog.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct CaptureDecision {
    pub id: String,
    /// See [`NewItem::id`].
    #[serde(skip)]
    pub item_id: Option<String>,
    pub file_name: Option<String>,
    pub save_dir: Option<PathBuf>,
    pub category: Option<String>,
    pub description: Option<String>,
    pub mode: StartMode,
    pub username: Option<String>,
    pub password: Option<String>,
    /// Remember `save_dir` as the category's folder.
    pub remember_dir: bool,
    /// Resolution when the file already exists.
    pub conflict: Option<ConflictAction>,
    /// "Open when finished", when the user changed it (#391).
    pub open_when_finished: Option<bool>,
    /// Extract its archive once finished, when the user chose it for this download.
    pub extract: Option<bool>,
    /// Never over mobile data, when the user chose it.
    pub wifi_only: Option<bool>,
    /// See [`NewItem::over_mobile`].
    #[serde(skip)]
    pub over_mobile: bool,
    /// `file_name` was chosen before anybody knew the file's type: it gets its extension, and the
    /// file is sorted, when the server answers.
    #[serde(skip)]
    pub untyped: bool,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct BatchDecision {
    pub id: String,
    pub urls: Vec<String>,
    pub save_dir: Option<PathBuf>,
    pub mode: StartMode,
    /// Names typed in the window, by link address (#144).
    pub names: std::collections::HashMap<String, String>,
    /// Never over mobile data, when the user chose it.
    pub wifi_only: Option<bool>,
    /// See [`NewItem::over_mobile`].
    #[serde(skip)]
    pub over_mobile: bool,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct VideoDecision {
    /// A single video: see [`NewItem::id`].
    #[serde(skip)]
    pub item_id: Option<String>,
    /// Video capture id (when it came from the browser), or empty for a pasted URL.
    pub capture_id: String,
    pub page_url: String,
    /// The `Choice` returned by `probe_video`, echoed back.
    pub choice: serde_json::Value,
    /// Output options (container, audio format, embeds, ...); missing fields use settings.
    pub options: serde_json::Value,
    pub save_dir: Option<PathBuf>,
    pub title: Option<String>,
    pub thumbnail: Option<String>,
    pub duration: Option<f64>,
    /// For playlists: the entries to download with the same choice.
    pub entries: Vec<VideoEntry>,
    pub mode: StartMode,
    /// Browser context (cookies, user agent, referer) for sites that need a session.
    pub context: Option<serde_json::Value>,
    /// Playlists: download the entries one after another (the "One at a time" queue).
    pub one_at_a_time: bool,
    /// Playlists: in a folder named after the playlist (#375). `None` = as Settings › Video says.
    pub playlist_folder: Option<bool>,
    /// A single video: only this part of it ("from 1:23 to 2:45").
    pub section: Option<prism_video::Section>,
    /// A single video: the name typed in the window (#94). The format decides the extension.
    pub file_name: Option<String>,
    /// When a file of that name is already in the folder: keep both (the default) or replace it.
    pub conflict: Option<ConflictAction>,
    /// A single video: "Open when finished", when the user changed it (#391).
    pub open_when_finished: Option<bool>,
    /// Never over mobile data, when the user chose it.
    pub wifi_only: Option<bool>,
    /// See [`NewItem::over_mobile`].
    #[serde(skip)]
    pub over_mobile: bool,
    /// A single video: the download whose place it takes ([`Core::replace_video`]).
    #[serde(skip)]
    pub replaces: Option<String>,
}

/// One playlist entry picked in the video dialog. A plain URL string is accepted too.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(from = "VideoEntryIn")]
pub struct VideoEntry {
    pub url: String,
    pub title: Option<String>,
    /// 1-based position in the playlist.
    pub index: Option<u32>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum VideoEntryIn {
    Url(String),
    Entry {
        url: String,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        index: Option<u32>,
    },
}

impl From<VideoEntryIn> for VideoEntry {
    fn from(e: VideoEntryIn) -> Self {
        match e {
            VideoEntryIn::Url(url) => VideoEntry {
                url,
                ..Default::default()
            },
            VideoEntryIn::Entry { url, title, index } => VideoEntry {
                url,
                title: title.filter(|t| !t.trim().is_empty()),
                index,
            },
        }
    }
}

/// The queue the video dialog's "One at a time" puts a playlist into.
pub const ONE_AT_A_TIME_QUEUE: &str = "one-at-a-time";

fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// Largest `.torrent` file Prism reads from a link (big torrents list a lot of pieces).
const MAX_TORRENT_FILE: usize = 16 << 20;

/// A magnet link, or an http(s) link to a `.torrent` file.
pub(crate) fn is_torrent_link(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    ItemKind::from_url(&lower) == ItemKind::Torrent
        && (lower.starts_with("magnet:")
            || lower.starts_with("http://")
            || lower.starts_with("https://"))
}

/// A plain GET (what a link click is), as opposed to a form the browser posted.
fn is_get(n: &NewItem) -> bool {
    n.method
        .as_deref()
        .is_none_or(|m| m.eq_ignore_ascii_case("GET"))
}

/// Whether [`Core::try_link`] asks for this link: nothing but a plain web request.
fn can_be_tried(n: &NewItem) -> bool {
    is_get(n) && (n.url.starts_with("https://") || n.url.starts_with("http://"))
}

/// The bencoded dictionary of a `.torrent` file (not a web page or an error message).
fn looks_like_torrent(bytes: &[u8]) -> bool {
    bytes.first() == Some(&b'd') && bytes.windows(6).any(|w| w == b"4:info")
}

/// Whether a server's answer is a `.torrent` file: by its type, by its name, or by how it begins,
/// as many sites call any file "octet-stream" or even a page.
async fn gives_torrent(found: &jobs::ProbeResult, answer: &mut prism_engine::OpenAnswer) -> bool {
    /// The first bytes come with the answer, or the server is making the file only now.
    const LIMIT: std::time::Duration = std::time::Duration::from_secs(2);
    let mime = found.mime.as_deref().unwrap_or("").to_ascii_lowercase();
    if found.size.is_some_and(|s| s > MAX_TORRENT_FILE as u64) {
        return false;
    }
    if mime == "application/x-bittorrent"
        || found.file_name.to_ascii_lowercase().ends_with(".torrent")
    {
        return true;
    }
    let media = ["video/", "audio/", "image/", "font/"];
    !media.iter().any(|m| mime.starts_with(m)) && begins_as_torrent(answer.beginning(LIMIT).await)
}

/// A dictionary (`d`) whose first key is one a torrent can begin with ("8:announce").
fn begins_as_torrent(bytes: &[u8]) -> bool {
    let keys = [
        "8:announce",
        "13:announce-list",
        "7:comment",
        "10:created by",
        "13:creation date",
        "8:encoding",
        "9:httpseeds",
        "4:info",
        "5:nodes",
        "9:publisher",
        "8:url-list",
    ];
    bytes
        .strip_prefix(b"d")
        .is_some_and(|b| keys.iter().any(|k| b.starts_with(k.as_bytes())))
}

/// Keeps a fetched `.torrent` file where the "Add torrent" window reads it from.
fn save_torrent_file(name: &str, bytes: &[u8]) -> std::io::Result<PathBuf> {
    let dir = std::env::temp_dir().join("prism-torrents");
    std::fs::create_dir_all(&dir)?;
    let mut name = super::sanitize_name(name);
    if !name.to_ascii_lowercase().ends_with(".torrent") {
        name.push_str(".torrent");
    }
    let path = dir.join(format!("{}-{name}", &new_id()[..8]));
    std::fs::write(&path, bytes)?;
    Ok(path)
}

/// File name guessed from a URL before the server tells us better.
pub fn name_from_url(url: &str) -> String {
    let parsed = url::Url::parse(url).ok();
    let last = parsed
        .as_ref()
        .and_then(|u| {
            u.path_segments()
                .and_then(|mut s| s.next_back())
                .map(String::from)
        })
        .unwrap_or_default();
    let decoded = percent_encoding::percent_decode_str(&last)
        .decode_utf8_lossy()
        .to_string();
    if decoded.trim().is_empty() {
        parsed
            .and_then(|u| u.host_str().map(String::from))
            .unwrap_or_else(|| "download".into())
    } else {
        super::sanitize_name(&decoded)
    }
}

/// The stream kind of a link added as a plain file whose server sent a playlist's type.
fn stream_kind(kind: ItemKind, mime: Option<&str>) -> Option<ItemKind> {
    if kind != ItemKind::Http {
        return None;
    }
    match prism_engine::filename::extension_for_mime(mime?)?.as_str() {
        "m3u8" => Some(ItemKind::Hls),
        "mpd" => Some(ItemKind::Dash),
        _ => None,
    }
}

/// `name` of a download of this kind. A stream is saved as its video, never as the playlist its
/// address names: `master.m3u8` → `master.mp4`.
fn saved_name(kind: ItemKind, name: String) -> String {
    let stream = matches!(kind, ItemKind::Hls | ItemKind::Dash);
    match name.rsplit_once('.') {
        Some((stem, ext))
            if stream
                && !stem.is_empty()
                && ["m3u8", "m3u", "mpd"].contains(&ext.to_ascii_lowercase().as_str()) =>
        {
            format!("{stem}.mp4")
        }
        _ => name,
    }
}

/// Extensions of the media files pages play and the video window saves.
const MEDIA_EXTS: &[&str] = &[
    "mp4", "m4v", "webm", "mkv", "mov", "avi", "flv", "ts", "3gp", "ogv", "mp3", "m4a", "aac",
    "ogg", "oga", "opus", "flac", "wav", "weba",
];

/// `name` without a media extension: `Clip.mp4` → `Clip`.
fn without_media_ext(name: &str) -> &str {
    match name.rsplit_once('.') {
        Some((stem, ext)) if MEDIA_EXTS.contains(&ext.to_ascii_lowercase().as_str()) => stem,
        _ => name,
    }
}

/// A file name stem from a title or typed text (`None` if empty). Slashes become `_` instead
/// of cutting the name to its last part.
fn name_stem(text: &str) -> Option<String> {
    let stem = without_media_ext(text.trim()).trim();
    (!stem.is_empty()).then(|| super::sanitize_name(&stem.replace(['/', '\\'], "_")))
}

/// The name typed in the video window, with the chosen format's extension (a typed media
/// extension is replaced by it).
pub(crate) fn typed_video_name(typed: &str, ext: &str) -> Option<String> {
    name_stem(typed).map(|stem| format!("{stem}.{ext}"))
}

/// The extension of a media file: from its address when that names a media file, else from
/// the MIME type, else mp4.
fn media_ext(url: &str, mime: Option<&str>) -> String {
    let from_url = std::path::Path::new(&name_from_url(url))
        .extension()
        .map(|e| e.to_string_lossy().into_owned());
    from_url
        .into_iter()
        .chain(mime.and_then(prism_engine::filename::extension_for_mime))
        .map(|e| e.to_ascii_lowercase())
        .find(|e| MEDIA_EXTS.contains(&e.as_str()))
        .unwrap_or_else(|| "mp4".into())
}

/// `Page title.webm`: a direct media file a page plays, named after the page and keeping its
/// own type (#59).
pub(crate) fn direct_stream_name(title: &str, url: &str, mime: Option<&str>) -> Option<String> {
    name_stem(title).map(|stem| format!("{stem}.{}", media_ext(url, mime)))
}

/// Whether the server named the file (Content-Disposition), not Prism from its address.
fn server_named(probe: &jobs::ProbeResult, url: &str) -> bool {
    let from_address = |u: &str| {
        prism_engine::Url::parse(u)
            .ok()
            .map(|u| prism_engine::filename::derive_file_name(None, &u, probe.mime.as_deref()))
    };
    !probe.file_name.is_empty()
        && from_address(&probe.final_url).as_deref() != Some(probe.file_name.as_str())
        && from_address(url).as_deref() != Some(probe.file_name.as_str())
}

impl Core {
    pub(crate) fn resolve_save_dir(&self, settings: &Settings, category: &str) -> PathBuf {
        let st = self.0.state.lock();
        let cat = st.categories.iter().find(|c| c.id == category);
        categories::save_dir_for(
            cat,
            &settings.downloads.default_dir,
            settings.downloads.use_category_folders,
        )
    }

    /// `coming`: the names of videos on their way, once somebody has asked. The ones that come
    /// into the list together with it are there too.
    pub(super) fn build_item(
        &self,
        n: NewItem,
        settings: &Settings,
        coming: &mut Option<HashSet<PathBuf>>,
    ) -> DownloadItem {
        let kind = n.kind.unwrap_or_else(|| ItemKind::from_url(&n.url));
        let nobody_chose =
            (n.file_name.is_none() || n.untyped) && n.category.is_none() && n.save_dir.is_none();
        let file_name = n
            .file_name
            .clone()
            .map(|f| super::sanitize_name(&f))
            .unwrap_or_else(|| name_from_url(&n.url));
        let file_name = saved_name(kind, file_name);
        let category = n.category.clone().unwrap_or_else(|| {
            let st = self.0.state.lock();
            categories::classify(&st.categories, &file_name)
        });
        let save_dir = n
            .save_dir
            .clone()
            .unwrap_or_else(|| self.resolve_save_dir(settings, &category));
        // A video saved again: keep both files, as downloads do, unless asked to replace it
        // (#108: the earlier one was overwritten without a word).
        let overwrite = n.conflict.map_or(
            settings.downloads.conflict == ConflictAction::Overwrite,
            |c| c == ConflictAction::Overwrite,
        );
        let file_name = match kind {
            ItemKind::Video if !overwrite => {
                let instead_of = super::replace::replaces(&n.request);
                let coming = coming.get_or_insert_with(|| self.coming_videos(instead_of));
                let name = self.free_video_name(&save_dir, &file_name, coming);
                coming.insert(prism_engine::without_case(&save_dir.join(&name)));
                name
            }
            _ => file_name,
        };
        let mut request = n.request.clone().or_else(|| {
            let mut req = jobs::request_json(&n, settings);
            // Read back by `jobs::spawn_engine` for HLS/DASH items.
            let variant = n.variant.or_else(|| self.usual_variant(kind, settings));
            if let (Some(v), Some(obj)) = (variant, req.as_object_mut()) {
                obj.insert("variant".into(), serde_json::json!(v));
            }
            Some(req)
        });
        super::extract::set_open_choice(&mut request, n.open_when_finished);
        super::extract::set_extract_choice(&mut request, n.extract);
        super::holds::set_wifi_only(&mut request, n.wifi_only);
        if n.over_mobile {
            super::holds::set_metered_chosen(&mut request, self.is_abroad());
        }
        if overwrite {
            super::replace::set_overwrites(&mut request);
        }
        // A torrent link added without its torrent (a batch, quiet copied links): the torrent
        // engine reads it from the link itself (#20).
        if kind == ItemKind::Torrent
            && is_torrent_link(&n.url)
            && let Some(obj) = request.as_mut().and_then(|r| r.as_object_mut())
            && obj.get("source").is_none_or(|s| s.is_null())
        {
            obj.insert(
                "source".into(),
                serde_json::json!(prism_torrent::TorrentSource::Url(n.url.trim().to_string())),
            );
        }
        let mut item = DownloadItem {
            id: n.id.clone().unwrap_or_else(new_id),
            kind,
            url: n.url.clone(),
            final_url: None,
            file_name,
            save_dir,
            size: n.size,
            downloaded: 0,
            status: Status::Idle,
            error: None,
            category,
            queue_id: None,
            description: n.description.clone(),
            referer: n.referer.clone(),
            added_at: now_ms(),
            last_try_at: None,
            finished_at: None,
            // yt-dlp's ffmpeg doesn't continue a cut: a paused part of a video starts over.
            resumable: n.media.as_ref().and_then(|m| m.section).map(|_| false),
            connections: settings.downloads.default_connections,
            speed_limit: 0,
            checksum: n.checksum.clone(),
            trashed: false,
            position: 0,
            mirrors: n.mirrors.clone(),
            grabber_project: n.grabber_project.clone(),
            request,
            resume: None,
            media: n.media.clone(),
            pinned: false,
        };
        if nobody_chose {
            super::sorting::wait_for_the_name(&mut item);
        }
        item
    }

    /// Add items directly (no dialog).
    pub fn add_items(&self, entries: Vec<NewItem>, mode: StartMode) -> Result<Vec<DownloadItem>> {
        let _rt = self.enter();
        let settings = self.settings();
        let mut items = Vec::with_capacity(entries.len());
        let queue = match &mode {
            StartMode::Queue(q) => Some(q.clone()),
            _ => None,
        };
        let picked: Vec<PathBuf> = entries.iter().filter_map(|n| n.save_dir.clone()).collect();
        self.remember_dirs(&picked);
        let first = self.next_position(queue.as_deref());
        let mut coming = None;
        for (position, n) in (first..).zip(entries) {
            let mut item = self.build_item(n, &settings, &mut coming);
            item.queue_id = queue.clone();
            item.position = position;
            items.push(item);
        }
        self.insert_items(items.clone())?;
        if !items.is_empty() && settings.sounds.enabled && settings.sounds.on_added {
            self.emit(CoreEvent::PlaySound {
                kind: "added".into(),
            });
        }
        match mode {
            StartMode::Now => {
                self.start_items(&items.iter().map(|i| i.id.clone()).collect::<Vec<_>>())
            }
            StartMode::Queue(q) => {
                // Joining a running queue means waiting for a slot.
                if self.queue_running(&q) {
                    for i in &items {
                        self.with_item(&i.id, |it| it.status = Status::Queued);
                    }
                }
            }
            StartMode::Later => {}
        }
        Ok(items)
    }

    /// Open the "Download File" flow for a URL. The server is probed in the background
    /// and the dialog updates when the real name/size arrive.
    pub fn capture(&self, n: NewItem, source: CaptureSource) -> CaptureInfo {
        self.capture_probed(n, source, None, None)
    }

    /// [`Self::capture`] with the link already tried (`probed`), so the dialog doesn't ask the
    /// server again. `fallback_name` is the name unless the server names the file.
    fn capture_probed(
        &self,
        mut n: NewItem,
        source: CaptureSource,
        mut probed: Option<std::result::Result<jobs::ProbeResult, jobs::ProbeFailure>>,
        fallback_name: Option<String>,
    ) -> CaptureInfo {
        let _rt = self.enter();
        // A link to a model on Hugging Face opens the model window, where its files are picked
        // (#29); a link to a file's page there downloads the file instead of the page.
        if n.kind.is_none() && is_get(&n) {
            let server = crate::huggingface::endpoint(&self.settings().hugging_face);
            match crate::huggingface::parse(&n.url, &server) {
                Some(crate::huggingface::Link::Repo(_)) if n.url.contains("://") => {
                    let url = n.url.clone();
                    self.emit(CoreEvent::OpenModel {
                        source: url.clone(),
                    });
                    return CaptureInfo {
                        id: new_id(),
                        source,
                        url,
                        ..Default::default()
                    };
                }
                Some(crate::huggingface::Link::FilePage(file)) => {
                    n.url = file;
                    probed = None;
                }
                _ => {}
            }
        }
        // A typed or copied link to a video page (YouTube, Vimeo, ...) gets the quality
        // picker instead of the plain file dialog, like IDM's video panel.
        if source != CaptureSource::Browser && is_video_page(&n.url) {
            let v = self.open_video(n.url.clone(), None, Vec::new(), None);
            return CaptureInfo {
                id: v.id,
                source,
                kind: ItemKind::Video,
                url: n.url,
                ..Default::default()
            };
        }
        // A torrent link (a magnet, or a link to a .torrent file) opens "Add torrent", where
        // its files are picked, instead of downloading the link as a file (#20).
        if n.kind.is_none() && is_get(&n) && is_torrent_link(&n.url) {
            let url = n.url.clone();
            self.open_torrent_link(n, source, None);
            return CaptureInfo {
                id: new_id(),
                source,
                kind: ItemKind::Torrent,
                url,
                ..Default::default()
            };
        }
        let settings = self.settings();
        let kind = n.kind.unwrap_or_else(|| ItemKind::from_url(&n.url));
        let file_name = n
            .file_name
            .clone()
            .map(|f| super::sanitize_name(&f))
            .or_else(|| fallback_name.clone())
            .unwrap_or_else(|| name_from_url(&n.url));
        let file_name = saved_name(kind, file_name);
        let category = {
            let st = self.0.state.lock();
            categories::classify(&st.categories, &file_name)
        };
        let save_dir = self.resolve_save_dir(&settings, &category);
        let info = CaptureInfo {
            id: new_id(),
            source,
            kind,
            url: n.url.clone(),
            final_url: None,
            exists: save_dir.join(&file_name).exists(),
            file_name,
            size: n.size,
            mime: None,
            resumable: None,
            category,
            save_dir,
            referer: n.referer.clone(),
            page_url: None,
            description: n.description.clone(),
            // A phone's question about a stream says which quality comes.
            probing: matches!(kind, ItemKind::Http | ItemKind::Ftp)
                || (matches!(kind, ItemKind::Hls | ItemKind::Dash) && self.on_a_phone()),
            probe_error: None,
            needs_auth: false,
            already: self.already_listed(&n.url),
            quality: None,
            torrent: false,
        };
        {
            let mut st = self.0.state.lock();
            let same = (source == CaptureSource::Browser)
                .then(|| {
                    st.captures.values().find(|c| {
                        c.info.source == CaptureSource::Browser
                            && c.item.url == n.url
                            && c.item.file_name == n.file_name
                            && c.opened.elapsed() < SAME_CAPTURE_WINDOW
                    })
                })
                .flatten()
                .map(|c| c.info.clone());
            if let Some(open) = same {
                drop(st);
                tracing::info!("the same download came again; its dialog is brought forward");
                self.emit(CoreEvent::CaptureRequested(open.clone()));
                return open;
            }
            st.captures.insert(
                info.id.clone(),
                PendingCapture {
                    info: info.clone(),
                    item: n,
                    peek: Default::default(),
                    fallback_name,
                    opened: std::time::Instant::now(),
                    at_once: false,
                },
            );
        }
        self.emit(CoreEvent::CaptureRequested(info.clone()));
        if info.probing {
            match probed {
                Some(result) => {
                    let settings = self.settings();
                    self.apply_probe(&info.id, result, &settings);
                }
                None => {
                    let core = self.clone();
                    let id = info.id.clone();
                    tokio::spawn(async move { core.probe_capture(&id).await });
                }
            }
        }
        info
    }

    async fn probe_capture(&self, id: &str) {
        let (n, settings) = {
            let st = self.0.state.lock();
            let Some(p) = st.captures.get(id) else { return };
            (p.item.clone(), st.settings.clone())
        };
        let kind = n.kind.unwrap_or_else(|| ItemKind::from_url(&n.url));
        if matches!(kind, ItemKind::Hls | ItemKind::Dash) {
            let variant = n.variant.or_else(|| self.usual_variant(kind, &settings));
            let found = jobs::probe_stream(&n, kind, variant.unwrap_or_default(), &settings).await;
            let (result, quality) = match found {
                Ok((found, quality)) => (Ok(found), quality),
                Err(e) => (Err(e), None),
            };
            if let Some(p) = self.0.state.lock().captures.get_mut(id) {
                p.info.quality = quality;
            }
            return self.apply_probe(id, result, &settings);
        }
        let result = match jobs::open(self, &n, &settings).await {
            Ok((found, Some(mut answer))) => {
                // Only a phone asks for it.
                let torrent =
                    self.on_a_phone() && is_get(&n) && gives_torrent(&found, &mut answer).await;
                if let Some(p) = self.0.state.lock().captures.get_mut(id) {
                    p.info.torrent = torrent;
                }
                self.keep_answer(id, answer);
                Ok(found)
            }
            other => other.map(|(found, _)| found),
        };
        self.apply_probe(id, result, &settings);
    }

    /// Whether the server answered with a `.torrent` file, whatever the link's address says
    /// ("download.php?id=5"). [`Self::torrent_behind`] reads it. Known only on a phone, once the
    /// capture doesn't probe any more.
    pub fn capture_is_torrent(&self, id: &str) -> bool {
        self.0
            .state
            .lock()
            .captures
            .get(id)
            .is_some_and(|c| c.info.torrent)
    }

    /// The quality of a stream nobody picked one for. On a phone it is the one from Settings, as
    /// for every video; `None`: the best there is.
    fn usual_variant(
        &self,
        kind: ItemKind,
        settings: &Settings,
    ) -> Option<prism_engine::VariantSelection> {
        let height = settings.video.preferred_height;
        (matches!(kind, ItemKind::Hls | ItemKind::Dash) && height > 0 && self.on_a_phone())
            .then_some(prism_engine::VariantSelection::MaxHeight(height))
    }

    /// The download of this capture begins at once, without a dialog: the server's answer to the
    /// first question is the beginning of the file, and it isn't asked again.
    pub fn capture_at_once(&self, id: &str) {
        let mut st = self.0.state.lock();
        if let Some(p) = st.captures.get_mut(id) {
            p.at_once = true;
        }
    }

    fn keep_answer(&self, id: &str, answer: prism_engine::OpenAnswer) {
        let mut st = self.0.state.lock();
        if !st.captures.get(id).is_some_and(|p| p.at_once) {
            return;
        }
        st.answers
            .insert(id.into(), (std::time::Instant::now(), answer));
        drop(st);
        // It holds a connection. A download that waits for its place asks again later.
        let core = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(KEEP_ANSWER).await;
            let old = {
                let mut st = core.0.state.lock();
                let old = |(at, _): &(std::time::Instant, _)| at.elapsed() >= KEEP_ANSWER;
                let gone: Vec<String> = st
                    .answers
                    .iter()
                    .filter(|(_, a)| old(a))
                    .map(|(id, _)| id.clone())
                    .collect();
                gone.iter()
                    .filter_map(|id| st.answers.remove(id))
                    .collect::<Vec<_>>()
            };
            drop(old);
        });
    }

    /// The answer this download may begin with.
    pub(crate) fn take_answer(&self, id: &str) -> Option<prism_engine::OpenAnswer> {
        let (at, answer) = self.0.state.lock().answers.remove(id)?;
        (at.elapsed() < KEEP_ANSWER).then_some(answer)
    }

    /// Fills the Download File dialog with what the server said.
    fn apply_probe(
        &self,
        id: &str,
        result: std::result::Result<jobs::ProbeResult, jobs::ProbeFailure>,
        settings: &Settings,
    ) {
        let info = {
            let mut st = self.0.state.lock();
            let categories_list = st.categories.clone();
            if !st.captures.contains_key(id) {
                drop(st);
                self.answered_late(id, result.ok());
                return;
            }
            // Just being added: the download gets it too. The question stays when that fails.
            if let Ok(answer) = &result
                && let Some(adding @ Confirmed::Adding(_)) = st.confirmed.get_mut(id)
            {
                *adding = Confirmed::Adding(Some(answer.clone()));
            }
            let Some(p) = st.captures.get_mut(id) else {
                return;
            };
            p.info.probing = false;
            match result {
                Ok(probe) => {
                    let user_named = p.item.file_name.is_some();
                    let renamed = if !user_named && !probe.file_name.is_empty() {
                        p.info.file_name = match &p.fallback_name {
                            Some(name) if !server_named(&probe, &p.item.url) => name.clone(),
                            _ => super::sanitize_name(&probe.file_name),
                        };
                        true
                    } else if let Some(name) = prism_engine::filename::with_mime_extension(
                        &p.info.file_name,
                        probe.mime.as_deref(),
                    ) {
                        // A name without an extension (the browser's, from the address) gets
                        // the type the server sent (#121).
                        p.info.file_name = name;
                        true
                    } else {
                        false
                    };
                    // A playlist whose address doesn't end in .m3u8 or .mpd (#313): the server's
                    // type says it is a stream, so it is downloaded as one instead of saving the
                    // playlist's text.
                    if let Some(kind) = stream_kind(p.info.kind, probe.mime.as_deref()) {
                        p.info.kind = kind;
                        p.item.kind = Some(kind);
                        if !user_named {
                            p.info.file_name = std::path::Path::new(&p.info.file_name)
                                .with_extension("mp4")
                                .to_string_lossy()
                                .into_owned();
                        }
                    }
                    if renamed {
                        let cat = categories::classify(&categories_list, &p.info.file_name);
                        if cat != p.info.category {
                            p.info.category = cat.clone();
                            let c = categories_list.iter().find(|c| c.id == cat);
                            p.info.save_dir = categories::save_dir_for(
                                c,
                                &settings.downloads.default_dir,
                                settings.downloads.use_category_folders,
                            );
                        }
                    }
                    p.info.size = probe.size.or(p.info.size);
                    p.info.mime = probe.mime;
                    p.info.resumable = Some(probe.resumable);
                    p.info.final_url = Some(probe.final_url);
                }
                Err(e) => {
                    p.info.needs_auth = e.needs_auth;
                    p.info.probe_error = Some(e.message);
                }
            }
            p.info.exists = p.info.save_dir.join(&p.info.file_name).exists();
            p.info.clone()
        };
        self.emit(CoreEvent::CaptureUpdated(info));
    }

    /// The server answered a link that was confirmed meanwhile: a download that waits in the list
    /// gets its size now, not only once it runs.
    fn answered_late(&self, capture: &str, answer: Option<jobs::ProbeResult>) {
        let item = {
            let mut st = self.0.state.lock();
            match st.confirmed.remove(capture) {
                // Not on the list yet: `confirm_capture` takes the answer with it.
                Some(Confirmed::Adding(_)) => {
                    let adding = Confirmed::Adding(answer);
                    st.confirmed.insert(capture.to_string(), adding);
                    return;
                }
                Some(Confirmed::Added(item)) => item,
                None => return,
            }
        };
        if let Some(answer) = answer {
            self.note_answer(&item, answer);
        }
    }

    fn note_answer(&self, id: &str, probe: jobs::ProbeResult) {
        // Running, or run before: it knows better itself.
        let waits = {
            let st = self.0.state.lock();
            !st.jobs.contains_key(id)
                && !st.starting.contains_key(id)
                && st.items.get(id).is_some_and(|i| {
                    matches!(i.kind, ItemKind::Http | ItemKind::Ftp)
                        && i.size.is_none()
                        && i.downloaded == 0
                        && i.status != Status::Completed
                })
        };
        if waits {
            self.with_item(id, |i| {
                i.size = probe.size;
                i.resumable = Some(probe.resumable);
                i.final_url = Some(probe.final_url);
            });
        }
    }

    /// Retry the probe (e.g. after the user entered credentials in the dialog).
    pub fn reprobe_capture(&self, id: &str, username: Option<String>, password: Option<String>) {
        let _rt = self.enter();
        {
            let mut st = self.0.state.lock();
            let Some(p) = st.captures.get_mut(id) else {
                return;
            };
            if username.is_some() {
                p.item.username = username;
                p.item.password = password;
                // Listed again with the new credentials.
                p.peek.forget_listing();
            }
            p.info.probing = true;
            p.info.probe_error = None;
        }
        let core = self.clone();
        let id = id.to_string();
        tokio::spawn(async move { core.probe_capture(&id).await });
    }

    /// A skipped dialog (#183) still has to ask about an existing file (#340).
    async fn show_browser_dialog(
        &self,
        settings: &Settings,
        n: &NewItem,
        probe: Option<&jobs::ProbeResult>,
    ) -> bool {
        let show = settings.general.show_capture_dialog;
        let ask = settings.downloads.conflict == ConflictAction::Ask;
        if show && !settings.general.skip_dialog_for_categorized {
            return true;
        }
        if !show && !ask {
            return false;
        }
        // Use the browser's name first, then the server's, then the address, as in the dialog.
        let name = match (&n.file_name, probe) {
            (Some(name), _) => {
                let name = super::sanitize_name(name);
                prism_engine::filename::with_mime_extension(
                    &name,
                    probe.and_then(|p| p.mime.as_deref()),
                )
                .unwrap_or(name)
            }
            (None, Some(p)) if !p.file_name.is_empty() => super::sanitize_name(&p.file_name),
            _ => name_from_url(&n.url),
        };
        let kind = n.kind.unwrap_or_else(|| ItemKind::from_url(&n.url));
        let name = saved_name(kind, name);
        let category = categories::classify(&self.0.state.lock().categories, &name);
        if show && category == categories::OTHER {
            return true;
        }
        ask && tokio::fs::try_exists(self.resolve_save_dir(settings, &category).join(name))
            .await
            .unwrap_or(false)
    }

    pub fn pending_capture(&self, id: &str) -> Option<CaptureInfo> {
        self.0.state.lock().captures.get(id).map(|p| p.info.clone())
    }

    pub fn cancel_capture(&self, id: &str) {
        let mut st = self.0.state.lock();
        let answer = st.answers.remove(id);
        st.captures.remove(id);
        drop(st);
        drop(answer);
    }

    /// Accepts a pending capture with its suggested name and folder and starts it (used when
    /// the dialog cannot be shown). Returns the file name.
    pub fn confirm_capture_default(&self, id: &str) -> Result<String> {
        let item = self.confirm_capture(CaptureDecision {
            id: id.to_string(),
            mode: StartMode::Now,
            conflict: Some(ConflictAction::Rename),
            ..Default::default()
        })?;
        Ok(item.file_name)
    }

    /// Answers a question once: a second answer finds it gone. When nothing comes of the answer
    /// (the list can't be written, the disk is full), the question stays, and so does what the
    /// person typed in its window.
    fn answer<Q, T>(
        &self,
        id: &str,
        question: impl FnOnce(&super::State) -> Option<Q>,
        act: impl FnOnce(Q) -> Result<T>,
    ) -> Option<Result<T>> {
        let question = {
            let mut st = self.0.state.lock();
            let question = question(&st)?;
            if !st.answering.insert(id.to_string()) {
                return None;
            }
            question
        };
        let done = act(question);
        let mut st = self.0.state.lock();
        st.answering.remove(id);
        let gone = done.is_ok().then(|| {
            st.batches.remove(id);
            st.videos.remove(id);
            st.captures.remove(id)
        });
        drop(st);
        // What was open of an archive's files is closed without the lock.
        drop(gone);
        Some(done)
    }

    pub fn confirm_capture(&self, d: CaptureDecision) -> Result<DownloadItem> {
        let id = d.id.clone();
        let question = |st: &super::State| {
            let pending = st.captures.get(&id)?;
            Some((pending.item.clone(), pending.info.clone()))
        };
        self.answer(&id, question, |(n, info)| self.add_captured(n, info, d))
            .unwrap_or_else(|| Err(anyhow!("capture expired")))
    }

    fn add_captured(
        &self,
        mut n: NewItem,
        mut info: CaptureInfo,
        d: CaptureDecision,
    ) -> Result<DownloadItem> {
        if info.probing {
            let mut st = self.0.state.lock();
            match st.captures.get(&info.id).filter(|p| !p.info.probing) {
                // Answered since the question was read.
                Some(p) => info = p.info.clone(),
                None => {
                    let adding = Confirmed::Adding(None);
                    st.confirmed.insert(info.id.clone(), adding);
                }
            }
        }
        let save_dir = d.save_dir.clone().unwrap_or(info.save_dir.clone());
        let category = d.category.clone().unwrap_or(info.category.clone());
        if d.remember_dir {
            let mut cat = self
                .0
                .state
                .lock()
                .categories
                .iter()
                .find(|c| c.id == category)
                .cloned();
            if let Some(c) = cat.as_mut() {
                c.save_dir = Some(save_dir.clone());
                self.upsert_category(c.clone())?;
            }
        }
        if let Some(id) = &d.item_id {
            let mut st = self.0.state.lock();
            let same = d.username.is_none() && matches!(info.kind, ItemKind::Http);
            if let Some(answer) = st.answers.remove(&info.id).filter(|_| same) {
                st.answers.insert(id.clone(), answer);
            }
        }
        n.id = d.item_id;
        // The server hasn't said its name, and nobody else has: the one in the question was read
        // from the address. It isn't kept, so the file is named and sorted when the server answers.
        let guessed = (info.probing || info.probe_error.is_some())
            && matches!(info.kind, ItemKind::Http | ItemKind::Ftp)
            && n.file_name.is_none()
            && info.file_name == saved_name(info.kind, name_from_url(&n.url));
        let nobody_chose = d.save_dir.is_none() && d.category.is_none();
        n.untyped = d.untyped && d.file_name.is_some();
        n.file_name = d.file_name.or((!guessed).then_some(info.file_name));
        if n.file_name.is_some() && !n.untyped || !nobody_chose {
            n.save_dir = Some(save_dir);
            n.category = Some(category);
        }
        n.size = info.size;
        if let Some(desc) = d.description {
            n.description = desc;
        }
        if d.username.is_some() {
            n.username = d.username;
            n.password = d.password;
        }
        n.conflict = d.conflict.or(Some(ConflictAction::Rename));
        n.open_when_finished = d.open_when_finished;
        n.extract = d.extract;
        n.wifi_only = d.wifi_only.or(n.wifi_only);
        n.over_mobile |= d.over_mobile;
        let added = self
            .add_items(vec![n], d.mode)
            .and_then(|mut items| items.pop().ok_or_else(|| anyhow!("nothing added")));
        let answer = {
            let mut st = self.0.state.lock();
            match (st.confirmed.remove(&info.id), &added) {
                (Some(Confirmed::Adding(None)), Ok(item)) => {
                    let item = item.id.clone();
                    st.confirmed.insert(info.id.clone(), Confirmed::Added(item));
                    None
                }
                (Some(Confirmed::Adding(answer)), _) => answer,
                _ => None,
            }
        };
        let item = added?;
        if let Some(answer) = answer {
            self.note_answer(&item.id, answer);
        }
        if let Some(final_url) = info.final_url {
            self.with_item(&item.id, |i| {
                i.final_url = Some(final_url);
                i.resumable = info.resumable;
            });
        }
        Ok(self.item(&item.id).unwrap_or(item))
    }

    // ----- batch -------------------------------------------------------------------------------

    /// Expand a pattern like `https://x/file[001-100].zip` into a batch selection.
    pub fn batch_from_pattern(&self, pattern: &str) -> Result<BatchInfo> {
        let urls = prism_engine::util::expand_batch_pattern(pattern).map_err(|e| anyhow!("{e}"))?;
        Ok(self.open_batch(
            "Batch download".into(),
            None,
            urls.into_iter()
                .map(|url| BatchEntry {
                    url,
                    ..Default::default()
                })
                .collect(),
        ))
    }

    /// Open the batch selection dialog for a list of links.
    pub fn open_batch(
        &self,
        title: String,
        page_url: Option<String>,
        mut entries: Vec<BatchEntry>,
    ) -> BatchInfo {
        {
            let st = self.0.state.lock();
            for e in &mut entries {
                let video = is_video_page(&e.url);
                if e.file_name.is_empty() {
                    e.file_name = if video {
                        video_page_label(&e.url)
                    } else {
                        name_from_url(&e.url)
                    };
                }
                let name = std::mem::take(&mut e.file_name);
                e.file_name = saved_name(ItemKind::from_url(&e.url), name);
                if video {
                    e.category = "video".into();
                }
                if e.category.is_empty() {
                    e.category = categories::classify(&st.categories, &e.file_name);
                }
            }
        }
        let mut seen = std::collections::HashSet::new();
        entries.retain(|e| seen.insert(e.url.clone()));
        let info = BatchInfo {
            id: new_id(),
            title,
            page_url,
            entries,
        };
        self.0
            .state
            .lock()
            .batches
            .insert(info.id.clone(), info.clone());
        self.emit(CoreEvent::BatchRequested(info.clone()));
        info
    }

    pub fn pending_batch(&self, id: &str) -> Option<BatchInfo> {
        self.0.state.lock().batches.get(id).cloned()
    }

    /// The size of one link of an open batch, asked from its server when the page didn't say it
    /// (#440). `None` when the server doesn't tell, or when asking could do harm or say nothing:
    /// links good for one request, video pages, streams and torrents.
    pub async fn batch_link_size(&self, id: &str, url: &str) -> Option<u64> {
        let (entry, page_url) = {
            let st = self.0.state.lock();
            let batch = st.batches.get(id)?;
            let entry = batch.entries.iter().find(|e| e.url == url)?.clone();
            (entry, batch.page_url.clone())
        };
        if entry.size.is_some() {
            return entry.size;
        }
        let parsed = url::Url::parse(url).ok()?;
        let path = parsed.path().to_ascii_lowercase();
        if is_video_page(url)
            || is_torrent_link(url)
            || path.ends_with(".m3u8")
            || path.ends_with(".mpd")
            || prism_engine::one_request_only(&parsed)
        {
            return None;
        }
        let settings = self.settings();
        let n = NewItem {
            url: entry.url,
            file_name: Some(entry.file_name),
            referer: entry.referer.or(page_url),
            cookies: entry.browser.as_ref().and_then(|b| b.cookies.clone()),
            user_agent: entry.browser.and_then(|b| b.user_agent),
            ..Default::default()
        };
        let found = jobs::probe(self, &n, &settings).await.ok()?;
        if stream_kind(ItemKind::Http, found.mime.as_deref()).is_some() {
            return None;
        }
        let size = found.size.filter(|s| *s > 0)?;
        if let Some(batch) = self.0.state.lock().batches.get_mut(id) {
            for e in batch.entries.iter_mut().filter(|e| e.url == url) {
                e.size = Some(size);
            }
        }
        Some(size)
    }

    /// Asks the server for the size of a plain file in the list and keeps it there: whoever is
    /// asked about it can hear how much it is. `None` for what [`Self::batch_link_size`] doesn't
    /// ask about either, and when the server doesn't tell. Nothing is downloaded.
    pub async fn learn_size(&self, id: &str) -> Option<u64> {
        let item = self.item(id)?;
        if item.size.is_some() {
            return item.size;
        }
        if !jobs::may_ask_for_size(&item) {
            return None;
        }
        let req = jobs::build_request(&item, &self.settings()).ok()?;
        let found = self.0.engine.probe(&req).await.ok()?;
        let mime = found.mime.as_deref();
        // A page isn't what the download is going to be: it may be a sign-in, or just an error.
        let page = mime.is_some_and(|m| m.starts_with("text/html"));
        if page || stream_kind(ItemKind::Http, mime).is_some() {
            return None;
        }
        let size = found.size.filter(|s| *s > 0)?;
        self.with_item(id, |i| {
            i.size = i.size.or(Some(size));
            i.size
        })?
    }

    pub fn confirm_batch(&self, d: BatchDecision) -> Result<Vec<DownloadItem>> {
        let id = d.id.clone();
        let question = |st: &super::State| st.batches.get(&id).cloned();
        self.answer(&id, question, |batch| self.add_batch(batch, d))
            .unwrap_or_else(|| Err(anyhow!("batch expired")))
    }

    fn add_batch(&self, batch: BatchInfo, d: BatchDecision) -> Result<Vec<DownloadItem>> {
        let wanted: std::collections::HashSet<&String> = d.urls.iter().collect();
        let categories = self.0.state.lock().categories.clone();
        let settings = self.settings();
        let entries: Vec<NewItem> = batch
            .entries
            .iter()
            .filter(|e| wanted.contains(&e.url))
            .map(|e| {
                let typed = d
                    .names
                    .get(&e.url)
                    .map(|n| n.trim())
                    .filter(|n| *n != e.file_name)
                    .map(super::sanitize_name)
                    .filter(|n| !n.is_empty() && *n != e.file_name);
                // A new name with another extension can belong to another category.
                let category = match &typed {
                    Some(n) => categories::classify(&categories, n),
                    None => e.category.clone(),
                };
                // A name Prism only guessed from the address gives way to the server's, as for a
                // single link (#264: short links name the file only in their answer).
                let file_name = match typed {
                    Some(n) => Some(n),
                    None if e.file_name == saved_name(ItemKind::from_url(&e.url), name_from_url(&e.url)) => {
                        None
                    }
                    None => Some(e.file_name.clone()),
                };
                (e, file_name, category)
            })
            .map(|(e, file_name, category)| {
                // A video's page: the video in the usual quality (Settings › Video), not the
                // page's HTML (#430). Its title comes once the page is read.
                if is_video_page(&e.url) {
                    let (choice, options) = (serde_json::Value::Null, serde_json::json!({}));
                    let url = e.url.clone();
                    let context = e.browser.as_ref().map(|b| {
                        serde_json::json!({"cookies": b.cookies, "userAgent": b.user_agent, "referer": e.referer})
                    });
                    let mut n = self.video_item(
                        &settings, url, &choice, &options, context, None, None, None, None,
                    );
                    let ext = jobs::video_ext(&choice, &options, &settings);
                    if let Some(name) = file_name
                        .filter(|n| *n != e.file_name)
                        .and_then(|f| typed_video_name(&f, &ext))
                    {
                        n.file_name = Some(name);
                    }
                    n.save_dir = d.save_dir.clone();
                    n.conflict = Some(ConflictAction::Rename);
                    return n;
                }
                // Its server names it, and only then is it known what it is.
                let unknown = file_name.is_none() && category == categories::OTHER;
                NewItem {
                    url: e.url.clone(),
                    file_name,
                    save_dir: d.save_dir.clone(),
                    category: (!unknown).then_some(category),
                    referer: e.referer.clone().or(batch.page_url.clone()),
                    cookies: e.browser.as_ref().and_then(|b| b.cookies.clone()),
                    user_agent: e.browser.as_ref().and_then(|b| b.user_agent.clone()),
                    size: e.size,
                    conflict: Some(ConflictAction::Rename),
                    ..Default::default()
                }
            })
            .map(|n| NewItem {
                wifi_only: d.wifi_only,
                over_mobile: d.over_mobile,
                ..n
            })
            .collect();
        self.add_items(entries, d.mode)
    }

    pub fn cancel_batch(&self, id: &str) {
        self.0.state.lock().batches.remove(id);
    }

    // ----- video -------------------------------------------------------------------------------

    pub fn open_video(
        &self,
        page_url: String,
        title: Option<String>,
        streams: Vec<SniffedStream>,
        preselected: Option<String>,
    ) -> VideoCapture {
        self.open_video_with(page_url, title, streams, preselected, None)
    }

    /// [`Self::open_video`] for a request from a browser tab, with its session.
    fn open_video_with(
        &self,
        page_url: String,
        title: Option<String>,
        streams: Vec<SniffedStream>,
        preselected: Option<String>,
        browser: Option<BrowserSession>,
    ) -> VideoCapture {
        let v = VideoCapture {
            id: new_id(),
            page_url,
            title,
            streams,
            preselected,
            browser,
        };
        self.0.state.lock().videos.insert(v.id.clone(), v.clone());
        self.emit(CoreEvent::VideoRequested(v.clone()));
        v
    }

    pub fn pending_video(&self, id: &str) -> Option<VideoCapture> {
        self.0.state.lock().videos.get(id).cloned()
    }

    pub fn cancel_video(&self, id: &str) {
        self.0.state.lock().videos.remove(id);
    }

    /// Formats of a video page for the Download video window: with the browser tab's session
    /// when the window was opened from it (age-restricted and members' videos), otherwise none
    /// (yt-dlp still reads the "Cookies from browser" setting itself).
    pub async fn probe_video_for_window(&self, page_url: &str) -> Result<serde_json::Value> {
        let browser = self
            .0
            .state
            .lock()
            .videos
            .values()
            .find(|v| v.page_url == page_url && v.browser.is_some())
            .and_then(|v| v.browser.clone());
        let ctx = match browser {
            Some(b) => prism_video::RequestContext {
                cookies: b.cookies,
                user_agent: b.user_agent,
                referer: Some(page_url.to_string()),
                ..Default::default()
            },
            None => Default::default(),
        };
        self.probe_video(page_url, ctx).await
    }

    /// The address didn't work: what Prism keeps of the page's answer (see
    /// [`Self::probe_video`]) is forgotten, and the page is read again the next time. For a
    /// player that got a 403, or found out that its addresses have expired. `None`: every page,
    /// as [`Self::network_changed`] does. An answer that is on its way still comes.
    pub fn forget_video_page(&self, page_url: Option<&str>) {
        {
            let mut st = self.0.state.lock();
            st.probes_forgotten += 1;
            match page_url {
                Some(url) => {
                    st.video_probes.remove(url);
                }
                None => st.video_probes.clear(),
            }
        }
        self.0.video.forget_page(page_url);
    }

    /// Resolve formats of a video page (yt-dlp).
    pub async fn probe_video(
        &self,
        page_url: &str,
        ctx: prism_video::RequestContext,
    ) -> Result<serde_json::Value> {
        jobs::probe_video(self, page_url, ctx).await
    }

    /// Builds the `NewItem` for one video URL/format choice — shared by `confirm_video`'s
    /// immediate-start path and the "video" IPC handler's dialog-confirmed path, so a chosen
    /// quality is always named/categorized the same way regardless of which one starts it.
    /// The name comes from the name template with what is known now (see [`known_fields`]);
    /// the job completes it once the video's page is read.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn video_item(
        &self,
        settings: &Settings,
        url: String,
        choice: &serde_json::Value,
        options: &serde_json::Value,
        context: Option<serde_json::Value>,
        title: Option<String>,
        thumbnail: Option<String>,
        duration: Option<f64>,
        playlist: Option<&PlaylistPlace>,
    ) -> NewItem {
        let media = MediaInfo {
            title: title.clone(),
            thumbnail,
            duration,
            quality: choice
                .get("label")
                .and_then(|v| v.as_str())
                .map(String::from),
            site: url::Url::parse(&url)
                .ok()
                .and_then(|u| u.host_str().map(String::from)),
            page_url: Some(url.clone()),
            playlist_index: playlist.and_then(|p| p.index),
            section: None,
        };
        let title = media.title.clone().unwrap_or_else(|| "Video".into());
        let ext = jobs::video_ext(choice, options, settings);
        let stem = prism_video::template::render_name(
            &settings.video.file_template,
            &known_fields(&title, &url, playlist),
            &ext,
        );
        let file_name = format!("{}.{ext}", super::sanitize_name(&stem));
        let mut request = serde_json::json!({
            "pageUrl": url, "choice": choice, "options": options, "context": context,
        });
        // For the job, which names the video again once its page is read.
        if let (Some(p), Some(obj)) = (playlist, request.as_object_mut()) {
            obj.insert("playlist".into(), serde_json::json!(p));
        }
        NewItem {
            url: url.clone(),
            kind: Some(ItemKind::Video),
            file_name: Some(file_name),
            category: Some(if jobs::choice_is_audio(choice) {
                "music".into()
            } else {
                "video".into()
            }),
            media: Some(media),
            request: Some(request),
            ..Default::default()
        }
    }

    /// Starts a video download right away, without a "Download File" confirmation dialog
    /// (used for playlist/batch entries, where showing one dialog per entry would be
    /// impractical). The single-video "video" IPC handler goes through `capture()` instead,
    /// so the user can still rename/relocate before it starts.
    pub fn confirm_video(&self, d: VideoDecision) -> Result<Vec<DownloadItem>> {
        let id = d.capture_id.clone();
        let mut d = Some(d);
        let question = |st: &super::State| st.videos.get(&id).cloned();
        let answered = self.answer(&id, question, |pending| match d.take() {
            Some(d) => self.add_chosen_video(Some(pending), d),
            None => Err(anyhow!("video expired")),
        });
        // Without a window's question (a playlist's entry, a window from before a restart).
        match (answered, d) {
            (Some(done), _) => done,
            (None, Some(d)) if !self.0.state.lock().answering.contains(&id) => {
                self.add_chosen_video(None, d)
            }
            // The first of two answers is just being carried out.
            _ => Err(anyhow!("video expired")),
        }
    }

    fn add_chosen_video(
        &self,
        pending: Option<VideoCapture>,
        mut d: VideoDecision,
    ) -> Result<Vec<DownloadItem>> {
        // Opened from the in-page button: download with that tab's session.
        if d.context.is_none()
            && let Some(VideoCapture {
                page_url,
                browser: Some(b),
                ..
            }) = pending
        {
            d.context = Some(serde_json::json!({
                "cookies": b.cookies, "userAgent": b.user_agent, "referer": page_url,
            }));
        }
        let settings = self.settings();
        let playlist = !d.entries.is_empty();
        let last_index = d.entries.iter().filter_map(|e| e.index).max();
        // Numbers as wide as the last position: 01..99, 001..120.
        let width = last_index.map_or(2, |m| m.to_string().len().max(2));
        // #375: the playlist's videos in a folder named after it, inside the chosen folder.
        let playlist_dir = (playlist
            && d.playlist_folder.unwrap_or(settings.video.playlist_folder))
        .then(|| {
            // The whole title as one folder name: its slashes too (`⧸`, like yt-dlp).
            d.title
                .as_deref()
                .map(|t| super::sanitize_name(&prism_video::template::sanitize_component(t.trim())))
        })
        .flatten()
        .filter(|name| !name.is_empty() && name != "." && name != "..");
        let playlist_dir = playlist_dir.map(|name| {
            let audio = jobs::choice_is_audio(&d.choice);
            d.save_dir
                .clone()
                .filter(|dir| !dir.as_os_str().is_empty())
                .unwrap_or_else(|| {
                    self.resolve_save_dir(&settings, if audio { "music" } else { "video" })
                })
                .join(name)
        });
        let mut entries: Vec<NewItem> = if playlist {
            d.entries
                .iter()
                .map(|e| {
                    // Each entry by its own title (the playlist's title is not the video's; the
                    // name template has it as `%(playlist_title)s`).
                    let place = PlaylistPlace {
                        title: d.title.clone(),
                        index: e.index,
                        last_index,
                    };
                    let mut n = self.video_item(
                        &settings,
                        e.url.clone(),
                        &d.choice,
                        &d.options,
                        d.context.clone(),
                        e.title.clone(),
                        None,
                        None,
                        Some(&place),
                    );
                    if settings.video.number_playlist_videos
                        && let (Some(i), Some(name)) = (e.index, n.file_name.as_mut())
                    {
                        *name = numbered_name(name, i, width);
                    }
                    n.save_dir = playlist_dir.clone().or_else(|| d.save_dir.clone());
                    n.conflict = d.conflict;
                    n
                })
                .collect()
        } else {
            let mut n = self.video_item(
                &settings,
                d.page_url.clone(),
                &d.choice,
                &d.options,
                d.context.clone(),
                d.title.clone(),
                d.thumbnail.clone(),
                d.duration,
                None,
            );
            if let Some(part) = d.section.and_then(|s| s.part_of(d.duration)) {
                only_part(&mut n, part);
            }
            // A name typed in the window, as typed (a part gets no range added to it).
            let ext = jobs::video_ext(&d.choice, &d.options, &settings);
            if let Some(name) = d
                .file_name
                .as_deref()
                .and_then(|f| typed_video_name(f, &ext))
            {
                n.file_name = Some(name);
            }
            super::replace::set_replaces(&mut n.request, d.replaces);
            n.id = d.item_id;
            n.save_dir = d.save_dir.clone();
            n.conflict = d.conflict;
            n.open_when_finished = d.open_when_finished;
            vec![n]
        };
        for n in &mut entries {
            n.wifi_only = d.wifi_only;
            n.over_mobile = d.over_mobile;
        }
        if playlist && d.one_at_a_time && matches!(d.mode, StartMode::Now | StartMode::Later) {
            let queue = self.one_at_a_time_queue()?;
            let items = self.add_items(entries, StartMode::Queue(queue.clone()))?;
            if d.mode == StartMode::Now {
                self.start_queue(&queue);
            }
            return Ok(items);
        }
        self.add_items(entries, d.mode)
    }

    /// The newest download in the list (not in Trash) for this address, as given or after its
    /// redirects, so the dialog can point to it before a second copy starts (#221).
    pub fn already_listed(&self, url: &str) -> Option<String> {
        let url = url.trim();
        if url.is_empty() {
            return None;
        }
        // One video of a post is the same one under an older way of writing it, too.
        let asked = prism_video::clips::split_clip(url);
        let same = |u: &str| prism_video::clips::split_clip(u) == asked;
        let st = self.0.state.lock();
        st.items
            .values()
            .filter(|i| !i.trashed && (same(&i.url) || i.final_url.as_deref().is_some_and(same)))
            .max_by_key(|i| i.added_at)
            .map(|i| i.id.clone())
    }

    /// The folders picked lately, newest first, for the save-folder menus (#212).
    pub(super) fn remember_dirs(&self, dirs: &[PathBuf]) {
        const KEEP: usize = 8;
        let before = self.settings().downloads.recent_dirs;
        let mut recent = before.clone();
        for d in dirs {
            let d = d.to_string_lossy().into_owned();
            if d.trim().is_empty() {
                continue;
            }
            recent.retain(|r| r != &d);
            recent.insert(0, d);
        }
        recent.truncate(KEEP);
        if recent != before {
            let _ = self.update_settings(&serde_json::json!({"downloads": {"recentDirs": recent}}));
        }
    }

    /// Whether the video window's file is already in its folder, so the window can ask before
    /// replacing it (#108). No folder means the Video (or Music) category's.
    pub fn video_file_exists(
        &self,
        save_dir: Option<PathBuf>,
        file_name: &str,
        audio: bool,
    ) -> bool {
        let settings = self.settings();
        let dir = save_dir
            .filter(|d| !d.as_os_str().is_empty())
            .unwrap_or_else(|| {
                self.resolve_save_dir(&settings, if audio { "music" } else { "video" })
            });
        !file_name.trim().is_empty() && dir.join(super::sanitize_name(file_name)).exists()
    }

    /// The "One at a time" queue (one download at a time), created on first use.
    fn one_at_a_time_queue(&self) -> Result<String> {
        let existing = self
            .queues()
            .into_iter()
            .find(|q| q.id == ONE_AT_A_TIME_QUEUE);
        match existing {
            Some(q) if q.max_concurrent == 1 => {}
            Some(mut q) => {
                q.max_concurrent = 1;
                self.upsert_queue(q)?;
            }
            None => {
                let position = self.queues().len() as i64;
                self.upsert_queue(crate::model::Queue {
                    id: ONE_AT_A_TIME_QUEUE.into(),
                    name: "One at a time".into(),
                    max_concurrent: 1,
                    position,
                    ..Default::default()
                })?;
            }
        }
        Ok(ONE_AT_A_TIME_QUEUE.into())
    }

    /// Download a sniffed HLS/DASH/direct stream (no yt-dlp involved).
    pub fn add_stream(
        &self,
        stream: SniffedStream,
        page_url: Option<String>,
        title: Option<String>,
        mode: StartMode,
    ) -> Result<DownloadItem> {
        let kind = match stream.kind.as_str() {
            "hls" => ItemKind::Hls,
            "dash" => ItemKind::Dash,
            _ => ItemKind::from_url(&stream.url),
        };
        let base = title.clone().unwrap_or_else(|| name_from_url(&stream.url));
        let file_name = match kind {
            ItemKind::Hls | ItemKind::Dash => format!(
                "{}.mp4",
                super::sanitize_name(base.trim_end_matches(".m3u8").trim_end_matches(".mpd"))
            ),
            // A direct file named after its page keeps its own type (#59).
            _ => title
                .as_deref()
                .and_then(|t| direct_stream_name(t, &stream.url, stream.mime.as_deref()))
                .unwrap_or_else(|| name_from_url(&stream.url)),
        };
        let n = NewItem {
            url: stream.url,
            kind: Some(kind),
            file_name: Some(file_name),
            referer: page_url.clone(),
            size: stream.size,
            media: Some(MediaInfo {
                title,
                page_url,
                quality: stream.label,
                ..Default::default()
            }),
            ..Default::default()
        };
        self.add_items(vec![n], mode)?
            .pop()
            .ok_or_else(|| anyhow!("nothing added"))
    }

    /// Copied links with "Ask before adding copied links" off: straight into the list as
    /// "Download later" items (like JDownloader's link list), no window. Video pages still get
    /// the quality picker, since they need a choice. Returns what went into the list.
    pub fn add_copied_links(&self, urls: &[String]) -> Result<Vec<DownloadItem>> {
        let (pages, files): (Vec<&String>, Vec<&String>) =
            urls.iter().partition(|u| is_video_page(u));
        for url in pages {
            self.capture(
                NewItem {
                    url: url.clone(),
                    ..Default::default()
                },
                CaptureSource::Clipboard,
            );
        }
        if files.is_empty() {
            return Ok(Vec::new());
        }
        let entries = files
            .into_iter()
            .map(|url| NewItem {
                url: url.clone(),
                ..Default::default()
            })
            .collect();
        self.add_items(entries, StartMode::Later)
    }

    // ----- torrent -----------------------------------------------------------------------------

    /// Inspect a magnet / .torrent (resolving metadata) for the file-selection dialog.
    pub async fn inspect_torrent(
        &self,
        source: prism_torrent::TorrentSource,
    ) -> Result<prism_torrent::TorrentMeta> {
        let engine = self.torrent_engine().await?;
        engine.inspect(&source).await
    }

    /// An added torrent's files and the indexes of the ones it downloads (#314).
    pub async fn torrent_files(
        &self,
        id: &str,
    ) -> Result<(prism_torrent::TorrentMeta, Vec<usize>)> {
        let item = self.item(id).ok_or_else(|| anyhow!("unknown download"))?;
        if item.kind != ItemKind::Torrent {
            return Err(anyhow!("not a torrent"));
        }
        let engine = self.torrent_engine().await?;
        let meta = match jobs::torrent_hash(&item).and_then(|h| engine.meta(&h)) {
            Some(meta) => meta,
            None => match jobs::torrent_layout(&item) {
                Some(meta) => meta,
                None => engine.layout(&jobs::torrent_source(&item)?).await?,
            },
        };
        let selected = item
            .request
            .as_ref()
            .and_then(|r| r.get("onlyFiles"))
            .cloned()
            .and_then(|v| serde_json::from_value::<Vec<usize>>(v).ok())
            .unwrap_or_else(|| meta.files.iter().map(|f| f.index).collect());
        Ok((meta, selected))
    }

    /// Downloads `files` of an added torrent from now on. A finished torrent given more files
    /// starts again for them; the ones it has are checked, not downloaded again.
    pub async fn set_torrent_files(&self, id: &str, mut files: Vec<usize>) -> Result<()> {
        files.sort_unstable();
        files.dedup();
        if files.is_empty() {
            return Err(anyhow!("Pick at least one file"));
        }
        let (meta, before) = self.torrent_files(id).await?;
        if files
            .iter()
            .any(|f| !meta.files.iter().any(|m| m.index == *f))
        {
            return Err(anyhow!("not a file of this torrent"));
        }
        let size = meta
            .files
            .iter()
            .filter(|f| files.contains(&f.index))
            .map(|f| f.size)
            .fold(0, u64::saturating_add);
        let item = self.item(id).ok_or_else(|| anyhow!("unknown download"))?;
        let engine = self.torrent_engine().await?;
        // A file that is picked only now can have been there before the torrent.
        if jobs::torrent_began(&item) {
            let own = jobs::torrent_own_files(&item).unwrap_or_else(|| before.clone());
            let new: Vec<usize> = (files.iter().copied())
                .filter(|f| !own.contains(f))
                .collect();
            let (source, flat) = (jobs::torrent_source(&item)?, jobs::torrent_flat(&item));
            if !new.is_empty()
                && let Some(taken) = engine
                    .somebody_elses(&source, &meta, &item.save_dir, Some(&new), &own, flat)
                    .await
            {
                return Err(anyhow!("{}", jobs::name_taken(&taken)));
            }
        }
        if let Some(hash) = jobs::torrent_hash(&item).filter(|h| engine.is_managed(h))
            && let Err(e) = engine.set_only_files(&hash, &files).await
        {
            // Still checking its data, say: the running job applies the saved choice.
            tracing::info!(id, "torrent files saved, applied when it runs: {e:#}");
        }
        let again = item.status == Status::Completed && files.iter().any(|f| !before.contains(f));
        // Without a folder of its own (#487), a file it didn't have can be somebody else's by now.
        if again && jobs::torrent_flat(&item) {
            let mut new = meta.clone();
            new.files
                .retain(|f| files.contains(&f.index) && !before.contains(&f.index));
            if let Some(taken) = prism_torrent::file_paths(&item.save_dir, &new, true)
                .into_iter()
                .find(|p| p.exists())
            {
                return Err(anyhow!("{} already exists", taken.display()));
            }
        }
        let only = (files.len() < meta.files.len()).then_some(files);
        self.with_item(id, |i| {
            if let Some(r) = i.request.as_mut().and_then(|r| r.as_object_mut()) {
                // Asked for now, so no longer one to clean up at the end.
                if let Some(made) = r.get_mut("placeholders").and_then(|m| m.as_array_mut()) {
                    made.retain(|f| {
                        f.as_u64().is_none_or(|f| {
                            only.as_ref().is_some_and(|o| !o.contains(&(f as usize)))
                        })
                    });
                }
                if let Some(only) = &only {
                    let had = r.get("hadFiles").cloned();
                    let mut had: Vec<usize> = had
                        .and_then(|v| serde_json::from_value(v).ok())
                        .unwrap_or_default();
                    had.extend(before.iter().filter(|f| !only.contains(f)));
                    had.sort_unstable();
                    had.dedup();
                    r.insert("hadFiles".into(), serde_json::json!(had));
                }
                r.insert("onlyFiles".into(), serde_json::json!(only));
            }
            i.size = Some(size);
            i.downloaded = i.downloaded.min(size);
            if again {
                i.status = Status::Idle;
                i.finished_at = None;
            }
        });
        if again {
            self.start_items(&[id.to_string()]);
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn add_torrent(
        &self,
        source: prism_torrent::TorrentSource,
        name: String,
        size: Option<u64>,
        only_files: Option<Vec<usize>>,
        save_dir: Option<PathBuf>,
        category: Option<String>,
        mode: StartMode,
    ) -> Result<DownloadItem> {
        let category = category
            .filter(|c| self.0.state.lock().categories.iter().any(|k| &k.id == c))
            .unwrap_or_else(|| "other".into());
        let save_dir = save_dir.or_else(|| {
            let own = self.settings().connection.torrent_folder;
            (!own.trim().is_empty()).then(|| PathBuf::from(own.trim()))
        });
        let url = match &source {
            prism_torrent::TorrentSource::Url(u) => u.clone(),
            prism_torrent::TorrentSource::File(_) => format!("torrent:{name}"),
        };
        let n = NewItem {
            url,
            kind: Some(ItemKind::Torrent),
            file_name: Some(name),
            save_dir,
            category: Some(category),
            size,
            request: Some(serde_json::json!({"source": source, "onlyFiles": only_files})),
            ..Default::default()
        };
        self.add_items(vec![n], mode)?
            .pop()
            .ok_or_else(|| anyhow!("nothing added"))
    }

    /// A torrent link captured like a download (#20): shown in "Add torrent" (`mode: None`), or
    /// with the Download File dialog off added right away. A `.torrent` file is fetched here,
    /// with the browser's cookies and referer, which the torrent engine wouldn't send; a link
    /// that doesn't give a torrent (a web page, an error) is downloaded as a plain file instead.
    fn open_torrent_link(&self, n: NewItem, source: CaptureSource, mode: Option<StartMode>) {
        let _rt = self.enter();
        let core = self.clone();
        tokio::spawn(async move {
            let link = n.url.trim().to_string();
            if link.to_ascii_lowercase().starts_with("magnet:") {
                match mode {
                    None => core.emit(CoreEvent::OpenTorrent { source: link }),
                    // Named "magnet…" until the metadata brings the torrent's own name.
                    Some(mode) => {
                        let src = prism_torrent::TorrentSource::Url(link);
                        let added =
                            core.add_torrent(src, "magnet".into(), None, None, None, None, mode);
                        if let Err(e) = added {
                            tracing::error!("could not add the magnet link: {e:#}");
                        }
                    }
                }
                return;
            }
            let name = n.file_name.clone().unwrap_or_else(|| name_from_url(&n.url));
            match core.fetch_torrent_file(&n).await {
                Ok(bytes) => match mode {
                    None => match save_torrent_file(&name, &bytes) {
                        Ok(path) => core.emit(CoreEvent::OpenTorrent {
                            source: path.to_string_lossy().into_owned(),
                        }),
                        Err(e) => tracing::error!("could not keep the .torrent file: {e}"),
                    },
                    Some(mode) => {
                        let name = super::sanitize_name(&name);
                        let name = name
                            .strip_suffix(".torrent")
                            .or_else(|| name.strip_suffix(".TORRENT"))
                            .unwrap_or(&name)
                            .to_string();
                        let src = prism_torrent::TorrentSource::File(bytes);
                        if let Err(e) = core.add_torrent(src, name, None, None, None, None, mode) {
                            tracing::error!("could not add the torrent: {e:#}");
                        }
                    }
                },
                Err(e) => {
                    tracing::info!("no torrent behind the link, downloading it as a file: {e:#}");
                    let n = NewItem {
                        kind: Some(ItemKind::Http),
                        ..n
                    };
                    match mode {
                        None => {
                            core.capture_probed(n, source, None, None);
                        }
                        Some(mode) => {
                            let n = NewItem {
                                conflict: Some(ConflictAction::Rename),
                                ..n
                            };
                            if let Err(e) = core.add_items(vec![n], mode) {
                                tracing::error!("could not add the download: {e:#}");
                            }
                        }
                    }
                }
            }
        });
    }

    /// The `.torrent` file behind a link, read with the download's headers and cookies. `None`:
    /// the link gives something else, such as a page to sign in.
    pub async fn torrent_behind(&self, n: &NewItem) -> Result<Option<Vec<u8>>> {
        let file = self.read_torrent_link(n).await?;
        Ok(looks_like_torrent(&file.bytes).then_some(file.bytes))
    }

    /// [`Self::torrent_behind`], where nothing but a torrent will do.
    async fn fetch_torrent_file(&self, n: &NewItem) -> Result<Vec<u8>> {
        let file = self.read_torrent_link(n).await?;
        anyhow::ensure!(
            looks_like_torrent(&file.bytes),
            "the link gave {} instead of a torrent",
            file.mime.as_deref().unwrap_or("something else")
        );
        Ok(file.bytes)
    }

    async fn read_torrent_link(&self, n: &NewItem) -> Result<prism_engine::SmallFile> {
        let settings = self.settings();
        let mut req: prism_engine::DownloadRequest =
            serde_json::from_value(jobs::request_json(n, &settings))?;
        req.proxy = Some(jobs::proxy_for_linked(
            &settings,
            &req.url,
            req.referer.as_deref(),
        ));
        req.http = jobs::http_preference(&settings);
        let cfg = jobs::engine_config(&settings);
        let fetch = prism_engine::fetch_small_file(&cfg, &req, MAX_TORRENT_FILE);
        let file = tokio::time::timeout(std::time::Duration::from_secs(30), fetch)
            .await
            .map_err(|_| anyhow!("the server did not answer in time"))??;
        Ok(file)
    }

    // ----- browser messages --------------------------------------------------------------------

    /// Tries a browser download's link before Prism takes it over (`None`: not tried, or no
    /// answer within `wait`, so the extension's hand-off still answers in time).
    async fn try_link(
        &self,
        n: &NewItem,
        settings: &Settings,
        wait: std::time::Duration,
    ) -> Option<std::result::Result<jobs::ProbeResult, jobs::ProbeFailure>> {
        if !can_be_tried(n) {
            return None;
        }
        if works_only_in_the_browser(&n.url) {
            return Some(Err(jobs::ProbeFailure {
                message: "a link made for the browser that asked for it".into(),
                needs_auth: false,
                browser_only: true,
                not_found: false,
                no_answer: false,
            }));
        }
        let tried = tokio::time::timeout(wait, jobs::probe(self, n, settings))
            .await
            .ok();
        match &tried {
            Some(Ok(p)) => tracing::info!(
                "link tried: {} bytes, {}",
                p.size.map_or("?".into(), |s| s.to_string()),
                p.mime.as_deref().unwrap_or("no type")
            ),
            Some(Err(f)) => tracing::info!("link tried: {}", f.message),
            None => tracing::info!("link tried: no answer in time"),
        }
        tried
    }

    /// Capture rules handed to the extension (protocol v1 `hello` reply `settings`).
    pub fn capture_rules(&self) -> serde_json::Value {
        let s = self.settings();
        serde_json::json!({
            "captureEnabled": s.capture.enabled,
            "extensions": s.capture.extensions.iter().map(|e| e.trim_start_matches('.').to_ascii_uppercase()).collect::<Vec<_>>(),
            "mimeTypes": s.capture.mime_types,
            "excludedSites": s.capture.excluded_sites,
            "minSize": s.capture.min_size_kb * 1024,
            "bypassKey": s.capture.bypass_key,
            "holdToCapture": s.capture.hold_to_capture,
            "showVideoButton": s.capture.video_button,
            "videoButtonStyle": s.capture.video_button_style,
            "videoSites": VIDEO_SITES,
        })
    }

    /// Whether the browser's session may come along for a download from these addresses (#268).
    pub fn session_allowed(&self, urls: &[Option<String>]) -> bool {
        let c = self.settings().capture;
        match c.browser_session {
            SessionSharing::All => true,
            SessionSharing::Off => false,
            SessionSharing::Sites => urls
                .iter()
                .flatten()
                .any(|u| c.session_sites.iter().any(|p| site_matches(u, p))),
        }
    }

    /// Whether one of these addresses is on "Never capture on these sites".
    pub fn excluded_site(&self, urls: &[Option<&str>]) -> bool {
        let patterns = self.settings().capture.excluded_sites;
        urls.iter()
            .flatten()
            .any(|u| patterns.iter().any(|p| site_matches(u, p)))
    }

    /// Answer one browser message (protocol v1, see `extension/README.md`). Replies are
    /// immediate: dialogs open asynchronously so a captured browser download never waits.
    async fn handle_message(&self, mut msg: serde_json::Value) -> serde_json::Value {
        // The browser's session (#268): a site without leave keeps its cookies and sign-in
        // headers out of everything below.
        let urls = ["url", "finalUrl", "pageUrl", "referrer"]
            .map(|k| msg.get(k).and_then(|v| v.as_str()).map(String::from));
        if !self.session_allowed(&urls) {
            drop_session(&mut msg);
        }
        let now = now_ms();
        let before = self
            .0
            .ext_seen
            .swap(now, std::sync::atomic::Ordering::Relaxed);
        // Remember it across restarts (at most once a minute), so the app doesn't claim the
        // browser is disconnected until the extension's next hello.
        if now - before > 60_000 {
            let _ = std::fs::write(self.0.data_dir.join("extension-seen"), now.to_string());
        }
        let ty = msg.get("type").and_then(|v| v.as_str()).unwrap_or("");
        let s = |key: &str| {
            msg.get(key)
                .and_then(|v| v.as_str())
                .filter(|v| !v.is_empty())
                .map(String::from)
        };
        let fail = |code: &str, message: String| serde_json::json!({"ok": false, "error": {"code": code, "message": message}});
        let app = serde_json::json!({"name": "Prism", "version": crate::APP_VERSION});
        match ty {
            "hello" => {
                if let Some(v) = s("version") {
                    let kind = s("installType");
                    let mut cur = self.0.ext_version.lock();
                    let mut cur_kind = self.0.ext_install_type.lock();
                    if cur.as_deref() != Some(v.as_str()) || *cur_kind != kind {
                        let text = format!("{v}\n{}", kind.as_deref().unwrap_or(""));
                        let _ = std::fs::write(self.0.data_dir.join("extension-version"), text);
                        *cur = Some(v);
                        *cur_kind = kind;
                    }
                }
                serde_json::json!({
                    "ok": true,
                    "app": app,
                    "protocol": 1,
                    "language": self.settings().general.language,
                    "settings": self.capture_rules(),
                })
            }
            "status" | "ping" => {
                serde_json::json!({"ok": true, "app": app, "captureEnabled": self.settings().capture.enabled})
            }
            "open" | "show" => {
                self.emit(CoreEvent::ShowMain);
                serde_json::json!({"ok": true})
            }
            "download" => {
                tracing::info!(
                    "browser download request from {}",
                    s("url")
                        .as_deref()
                        .and_then(|u| url::Url::parse(u).ok())
                        .and_then(|u| u.host_str().map(str::to_string))
                        .unwrap_or_default()
                );
                // "Capture only with the key" (#191): an extension older than 1.4.0 doesn't know
                // the setting and hands over every download it catches. Those stay in the
                // browser, as the setting says; a newer extension tells how it decided.
                if s("source").as_deref() == Some("capture")
                    && msg.get("holdToCapture").is_none()
                    && self.settings().capture.holds_to_capture()
                {
                    tracing::info!("left to the browser: capture only with the key held");
                    return serde_json::json!({"ok": true, "accepted": false, "reason": "holdToCapture"});
                }
                let Some(url) = s("url").or_else(|| s("finalUrl")) else {
                    return fail("bad_request", "missing url".into());
                };
                // When the browser followed a cross-origin redirect, use the final URL with its cookies.
                let (url, cookies) = match (s("finalUrl"), s("finalUrlCookies")) {
                    (Some(final_url), Some(c)) => (final_url, Some(c)),
                    _ => (url, s("cookies")),
                };
                // A name the browser gave without an extension gets the type's (#121).
                let mime = s("mime");
                let n = NewItem {
                    url,
                    file_name: s("filename")
                        .map(|f| f.rsplit(['/', '\\']).next().unwrap_or(&f).to_string())
                        .map(|f| {
                            prism_engine::filename::with_mime_extension(&f, mime.as_deref())
                                .unwrap_or(f)
                        }),
                    referer: s("referrer").or_else(|| s("pageUrl")),
                    cookies,
                    user_agent: s("userAgent"),
                    headers: header_list(msg.get("headers")),
                    method: s("method"),
                    post_data: s("postData"),
                    size: msg
                        .get("fileSize")
                        .and_then(|v| v.as_u64())
                        .filter(|v| *v > 0),
                    ..Default::default()
                };
                let settings = self.settings();
                // "Download with Prism" on a link to a model on Hugging Face: the model window.
                if is_get(&n)
                    && let Some(crate::huggingface::Link::Repo(_)) = crate::huggingface::parse(
                        &n.url,
                        &crate::huggingface::endpoint(&settings.hugging_face),
                    )
                {
                    self.emit(CoreEvent::OpenModel {
                        source: n.url.clone(),
                    });
                    return serde_json::json!({"ok": true, "accepted": true});
                }
                // Sites behind a bot check (Cloudflare's "Just a moment...", e.g. softpedia.com)
                // answer Prism with a page only the browser gets past. Try the link first, briefly
                // so the browser's download isn't held up, and leave such downloads to the browser.
                // A 404 or 410 for a download the browser is already getting: the file exists only
                // in the browser (a page's service worker makes it, as wormhole.app does with the
                // files it decrypts in the tab) or the link was good for one download. "Download
                // with Prism" has no browser download to keep, so its dialog still explains it.
                let captured = s("source").as_deref() == Some("capture");
                let deadline = msg.get("deadline").and_then(|v| v.as_i64());
                let wait = if captured {
                    captured_try_time(deadline)
                } else {
                    TRY_LINK_TIME
                };
                let probed = self.try_link(&n, &settings, wait).await;
                if let Some(Err(f)) = &probed
                    && (f.browser_only || (captured && f.not_found))
                {
                    tracing::info!("left to the browser: {}", f.message);
                    let host = url::Url::parse(&n.url)
                        .ok()
                        .and_then(|u| u.host_str().map(str::to_string))
                        .unwrap_or_default();
                    self.emit(CoreEvent::LeftToBrowser { host });
                    return serde_json::json!({"ok": true, "accepted": false, "reason": "browserOnly"});
                }
                // The site answered the browser, which has the download running, but not Prism:
                // taking it over would cancel the one that works.
                let no_answer = match &probed {
                    None => can_be_tried(&n),
                    Some(tried) => tried.as_ref().is_err_and(|f| f.no_answer),
                };
                if captured && no_answer {
                    tracing::info!("left to the browser: the site doesn't answer Prism");
                    return serde_json::json!({"ok": true, "accepted": false, "reason": "noAnswer"});
                }
                // Check the destination before the deadline check: a network folder can be slow.
                let torrent = is_get(&n) && is_torrent_link(&n.url);
                let probe = probed.as_ref().and_then(|p| p.as_ref().ok());
                // "Minimum size" (#426): the extension can't tell when the browser doesn't know
                // the size yet (Firefox often doesn't), or hasn't heard of the setting so far.
                let size = probe.and_then(|p| p.size).or(n.size).filter(|s| *s > 0);
                let min = settings.capture.min_size_kb * 1024;
                if captured && !torrent && size.is_some_and(|s| s < min) {
                    tracing::info!("left to the browser: smaller than the minimum size");
                    return serde_json::json!({"ok": true, "accepted": false, "reason": "minSize"});
                }
                let show_dialog = !torrent && self.show_browser_dialog(&settings, &n, probe).await;
                // The extension stops waiting at its deadline and lets the browser download the
                // file: past it, a dialog would start the same download a second time (#130, #98).
                if deadline.is_some_and(|d| crate::model::now_ms() > d) {
                    tracing::info!("the browser stopped waiting; the download is left to it");
                    return serde_json::json!({"ok": true, "accepted": false, "reason": "late"});
                }
                // A link to a .torrent file: "Add torrent" opens (with the dialog off, the torrent
                // goes straight into the list) instead of downloading the .torrent file (#20).
                if torrent {
                    let start = if settings.downloads.auto_start {
                        StartMode::Now
                    } else {
                        StartMode::Later
                    };
                    let mode = (!settings.general.show_capture_dialog).then_some(start);
                    self.open_torrent_link(n, CaptureSource::Browser, mode);
                    return serde_json::json!({"ok": true, "accepted": true});
                }
                if show_dialog {
                    let info = self.capture_probed(n, CaptureSource::Browser, probed, None);
                    serde_json::json!({"ok": true, "accepted": true, "downloadId": info.id})
                } else {
                    let mode = if settings.downloads.auto_start {
                        StartMode::Now
                    } else {
                        StartMode::Later
                    };
                    match self.add_items(
                        vec![NewItem {
                            conflict: Some(ConflictAction::Rename),
                            ..n
                        }],
                        mode,
                    ) {
                        Ok(items) => {
                            serde_json::json!({"ok": true, "accepted": true, "downloadId": items.first().map(|i| i.id.clone())})
                        }
                        Err(e) => fail("app_error", e.to_string()),
                    }
                }
            }
            "batch" => {
                let entries: Vec<BatchEntry> = msg
                    .get("items")
                    .and_then(|v| v.as_array())
                    .map(|a| {
                        a.iter()
                            .filter_map(|e| {
                                let url = e.get("url")?.as_str()?.to_string();
                                let str_of = |k: &str| {
                                    e.get(k)
                                        .and_then(|v| v.as_str())
                                        .filter(|v| !v.is_empty())
                                        .map(String::from)
                                };
                                Some(BatchEntry {
                                    file_name: str_of("filename").unwrap_or_default(),
                                    size: e.get("fileSize").and_then(|v| v.as_u64()),
                                    mime: str_of("mime"),
                                    referer: str_of("referrer"),
                                    text: str_of("text"),
                                    category: String::new(),
                                    url,
                                    browser: None,
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let count = entries.len();
                if count == 0 {
                    return serde_json::json!({"ok": true, "accepted": false, "count": 0});
                }
                let title = s("title").unwrap_or_else(|| "Links from page".into());
                self.open_batch(title, s("pageUrl"), entries);
                serde_json::json!({"ok": true, "accepted": true, "count": count})
            }
            "probeVideo" => {
                let Some(page_url) = s("pageUrl") else {
                    return fail("bad_request", "missing pageUrl".into());
                };
                if let Some(why) = not_a_single_video(&page_url) {
                    return fail("not_a_video_page", why.into());
                }
                // "Never capture on these sites" covers the video button too (GHSA-45cq).
                if self.excluded_site(&[Some(&page_url)]) {
                    return fail(
                        "excluded_site",
                        "Prism is set to leave this site alone".into(),
                    );
                }
                // The extension sends the page's cookies + User-Agent: pass them on to the
                // probe (the native YouTube resolver needs the session; yt-dlp gets better
                // cookie coverage on the very first click). Not to sites that lock accounts:
                // this probe runs before any click.
                let ctx = prism_video::RequestContext {
                    cookies: s("cookies").filter(|_| !on_sites(&page_url, ACCOUNT_LOCK_SITES)),
                    user_agent: s("userAgent"),
                    referer: Some(page_url.clone()),
                    ..Default::default()
                };
                // `probe_video` keeps the result for the "video" request (the chosen format).
                match self.probe_video(&page_url, ctx).await {
                    Ok(probe) => video_formats_reply(&probe),
                    Err(e) => {
                        let raw = format!("{e:#}");
                        tracing::info!("probeVideo {page_url}: {raw}");
                        fail("app_error", readable_probe_error(&raw))
                    }
                }
            }
            "probeStream" => {
                // A sniffed HLS/DASH manifest: list its declared variants (no download) so the
                // page menu can show the real quality breakdown instead of one generic entry.
                let Some(url) = s("url") else {
                    return fail("bad_request", "missing url".into());
                };
                let Ok(parsed) = prism_engine::Url::parse(&url) else {
                    return fail("bad_request", "invalid url".into());
                };
                let kind = match s("kind").as_deref() {
                    Some("hls") => prism_engine::MediaKind::Hls,
                    Some("dash") => prism_engine::MediaKind::Dash,
                    _ => prism_engine::MediaKind::Auto,
                };
                let headers = header_list(msg.get("headers"));
                let referer = headers
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case("referer"))
                    .map(|(_, v)| v.clone())
                    .or_else(|| s("pageUrl"));
                // Like `probeVideo`: an excluded site is left alone, and a site that locks
                // accounts gets no cookies from a probe made before any click (GHSA-45cq).
                let page = s("pageUrl");
                if self.excluded_site(&[Some(&url), page.as_deref(), referer.as_deref()]) {
                    return fail(
                        "excluded_site",
                        "Prism is set to leave this site alone".into(),
                    );
                }
                let locks = [Some(url.as_str()), page.as_deref(), referer.as_deref()]
                    .into_iter()
                    .flatten()
                    .any(|u| on_sites(u, ACCOUNT_LOCK_SITES));
                let proxy = jobs::proxy_for_linked(
                    &self.settings(),
                    &parsed,
                    page.as_deref().or(referer.as_deref()),
                );
                let probe = prism_engine::VariantProbeRequest {
                    url: parsed,
                    kind,
                    headers: headers
                        .into_iter()
                        .filter(|(k, _)| !k.eq_ignore_ascii_case("referer"))
                        .filter(|(k, _)| {
                            !(locks
                                && (k.eq_ignore_ascii_case("cookie")
                                    || k.eq_ignore_ascii_case("authorization")))
                        })
                        .collect(),
                    cookies: s("cookies").filter(|_| !locks),
                    referer,
                    user_agent: s("userAgent"),
                    proxy: Some(proxy),
                };
                let cfg = jobs::engine_config(&self.settings());
                match prism_engine::list_variants(&cfg, &probe).await {
                    Ok(variants) => serde_json::json!({"ok": true, "variants": variants}),
                    Err(e) => fail("app_error", e.to_string()),
                }
            }
            "video" => {
                let Some(page_url) = s("pageUrl") else {
                    return fail("bad_request", "missing pageUrl".into());
                };
                let streams: Vec<serde_json::Value> = msg
                    .get("streams")
                    .and_then(|v| v.as_array())
                    .cloned()
                    .unwrap_or_default();
                // A format picked in the in-page menu: start right away using the cached probe.
                if let Some(format_id) = s("formatId") {
                    let cached = {
                        let mut st = self.0.state.lock();
                        st.video_probes
                            .retain(|_, (t, _)| jobs::age(*t) < jobs::PROBE_KEEP);
                        st.video_probes.get(&page_url).map(|(_, p)| p.clone())
                    }
                    .map(|p| jobs::current_choices(self, p));
                    let choice = cached
                        .as_ref()
                        .and_then(|p| p.get("choices"))
                        .and_then(|c| c.as_array())
                        .and_then(|c| {
                            c.iter()
                                .find(|c| {
                                    c.get("id").and_then(|v| v.as_str()) == Some(format_id.as_str())
                                })
                                .cloned()
                        })
                        .unwrap_or_else(|| serde_json::json!({"id": format_id}));
                    let info = cached.unwrap_or_default();
                    let title = s("title")
                        .or_else(|| info.get("title").and_then(|v| v.as_str()).map(String::from));
                    let thumbnail = info
                        .get("thumbnail")
                        .and_then(|v| v.as_str())
                        .map(String::from);
                    let duration = info.get("duration").and_then(|v| v.as_f64());
                    let context = serde_json::json!({"cookies": s("cookies"), "userAgent": s("userAgent"), "referer": page_url});
                    let settings = self.settings();
                    // With the confirmation on: the Download video window with this quality
                    // picked — "Only a part", the folder and the other options are there, and
                    // the qualities show at once (the menu's probe is kept). It brings the tab's
                    // session along for its probe and the download.
                    if settings.general.show_capture_dialog {
                        let v = self.open_video_with(
                            page_url,
                            title,
                            Vec::new(),
                            Some(format_id),
                            Some(BrowserSession {
                                cookies: s("cookies"),
                                user_agent: s("userAgent"),
                            }),
                        );
                        return serde_json::json!({"ok": true, "accepted": true, "downloadId": v.id});
                    }
                    let n = self.video_item(
                        &settings,
                        page_url.clone(),
                        &choice,
                        &serde_json::Value::Null,
                        Some(context),
                        title,
                        thumbnail,
                        duration,
                        None,
                    );
                    // The confirmation is off: it starts right away.
                    let mode = if settings.downloads.auto_start {
                        StartMode::Now
                    } else {
                        StartMode::Later
                    };
                    return match self.add_items(vec![n], mode) {
                        Ok(items) => {
                            serde_json::json!({"ok": true, "accepted": true, "downloadId": items.first().map(|i| i.id.clone())})
                        }
                        Err(e) => fail("app_error", e.to_string()),
                    };
                }
                // One sniffed stream (HLS/DASH/direct) chosen in the page menu or popup.
                if let Some(stream) = streams.first() {
                    let url = stream
                        .get("url")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_string();
                    let kind = stream
                        .get("kind")
                        .and_then(|v| v.as_str())
                        .unwrap_or("direct")
                        .to_string();
                    let headers = header_list(stream.get("headers"));
                    let referer = headers
                        .iter()
                        .find(|(k, _)| k.eq_ignore_ascii_case("referer"))
                        .map(|(_, v)| v.clone())
                        .or(Some(page_url.clone()));
                    let variant_index = stream
                        .get("variantIndex")
                        .and_then(|v| v.as_u64())
                        .map(|v| v as usize);
                    let settings = self.settings();
                    // Named after the page: a manifest's video as mp4, a direct file with its own
                    // type, unless the server names that file itself (#59).
                    let direct = kind == "direct";
                    let mime = stream.get("mime").and_then(|v| v.as_str());
                    let titled = s("title").and_then(|t| {
                        if direct {
                            direct_stream_name(&t, &url, mime)
                        } else {
                            Some(format!("{}.mp4", super::sanitize_name(&t)))
                        }
                    });
                    let mut n = NewItem {
                        url,
                        kind: Some(match kind.as_str() {
                            "hls" => ItemKind::Hls,
                            "dash" => ItemKind::Dash,
                            _ => ItemKind::Http,
                        }),
                        file_name: titled.clone().filter(|_| !direct),
                        referer,
                        headers: headers
                            .into_iter()
                            .filter(|(k, _)| !k.eq_ignore_ascii_case("referer"))
                            .collect(),
                        cookies: s("cookies"),
                        user_agent: s("userAgent"),
                        size: stream.get("size").and_then(|v| v.as_u64()),
                        media: Some(MediaInfo {
                            title: s("title"),
                            page_url: Some(page_url.clone()),
                            quality: stream
                                .get("quality")
                                .and_then(|v| v.as_str())
                                .map(String::from),
                            ..Default::default()
                        }),
                        conflict: Some(ConflictAction::Rename),
                        // A quality from the probeStream list instead of the best one. The
                        // request is built when the item is added, after the dialog's name,
                        // folder and overwrite choice.
                        variant: variant_index.map(prism_engine::VariantSelection::Index),
                        ..Default::default()
                    };
                    // Same "Download File" dialog / `showCaptureDialog` setting as the formatId
                    // path above, instead of always starting right away.
                    let fallback = titled.filter(|_| direct);
                    return if settings.general.show_capture_dialog {
                        let info = self.capture_probed(n, CaptureSource::Browser, None, fallback);
                        serde_json::json!({"ok": true, "accepted": true, "downloadId": info.id})
                    } else {
                        // No dialog to show the server's name in: ask the server first.
                        if let Some(name) = fallback {
                            n.file_name =
                                Some(match self.try_link(&n, &settings, TRY_LINK_TIME).await {
                                    Some(Ok(p)) if server_named(&p, &n.url) => {
                                        super::sanitize_name(&p.file_name)
                                    }
                                    _ => name,
                                });
                        }
                        let mode = if settings.downloads.auto_start {
                            StartMode::Now
                        } else {
                            StartMode::Later
                        };
                        match self.add_items(vec![n], mode) {
                            Ok(items) => {
                                serde_json::json!({"ok": true, "accepted": true, "downloadId": items.first().map(|i| i.id.clone())})
                            }
                            Err(e) => fail("app_error", e.to_string()),
                        }
                    };
                }
                self.open_video_with(
                    page_url,
                    s("title"),
                    Vec::new(),
                    None,
                    Some(BrowserSession {
                        cookies: s("cookies"),
                        user_agent: s("userAgent"),
                    }),
                );
                serde_json::json!({"ok": true, "accepted": true})
            }
            _ => fail("bad_request", format!("unknown message type '{ty}'")),
        }
    }
}

/// How long a link is tried before Prism takes it over: well inside the 5 s the extension waits
/// after a click on "Download with Prism" or the video button.
const TRY_LINK_TIME: std::time::Duration = std::time::Duration::from_millis(2500);

/// The same for a download the browser already has: without an answer it stays there, so a slow
/// site gets longer.
const CAPTURED_TRY_TIME: std::time::Duration = std::time::Duration::from_secs(10);

/// [`CAPTURED_TRY_TIME`], cut short by the time the extension stops waiting (an older one
/// doesn't say when: then as long as any other link).
fn captured_try_time(deadline: Option<i64>) -> std::time::Duration {
    let left = deadline.map_or(0, |d| d.saturating_sub(crate::model::now_ms()));
    std::time::Duration::from_millis(left.max(0) as u64).clamp(TRY_LINK_TIME, CAPTURED_TRY_TIME)
}

/// Links that give their file only to the browser that asked for it. Albums from Google Photos
/// ("Download all") answer Prism with a sign-in page (#553). The files of Telegram Web exist only
/// inside its page, which puts them together from encrypted messages; its server answers 302 with
/// no address.
fn works_only_in_the_browser(url: &str) -> bool {
    const TELEGRAM_WEB: [&str; 4] = ["web", "weba", "webk", "webz"];
    url::Url::parse(url).is_ok_and(|u| {
        u.host_str().is_some_and(|h| {
            let h = h.to_ascii_lowercase();
            h.ends_with("-photos-data-export.googleusercontent.com")
                || h.strip_suffix(".telegram.org")
                    .is_some_and(|name| TELEGRAM_WEB.contains(&name))
        })
    })
}

/// Sites where the in-page button asks the app for formats (yt-dlp) instead of only
/// offering sniffed streams. The extension uses this list once connected (`capture_rules`), and
/// ships the same one as its default (`DEFAULT_VIDEO_SITES`, kept equal by a test there).
const VIDEO_SITES: &[&str] = &[
    "youtube.com",
    "youtu.be",
    "youtube-nocookie.com",
    "vimeo.com",
    "twitch.tv",
    "x.com",
    "twitter.com",
    "instagram.com",
    "tiktok.com",
    "douyin.com",
    "facebook.com",
    "fb.watch",
    "reddit.com",
    "dailymotion.com",
    "soundcloud.com",
    "bilibili.com",
    "rumble.com",
    "streamable.com",
    "bandcamp.com",
    "ted.com",
    "nicovideo.jp",
    "odysee.com",
    "vk.com",
    "vk.ru",
    "vkvideo.ru",
    "ok.ru",
    "linkedin.com",
    "kick.com",
];

/// Pages of sites whose yt-dlp extractor only reads single posts (LinkedIn, Instagram): a
/// feed, profile or Explore page has nothing to read, and yt-dlp's answer (an "Unsupported URL"
/// or a redirect to the sign-in page) only confuses. `None` = probe it.
pub(crate) fn not_a_single_video(url: &str) -> Option<&'static str> {
    let u = url::Url::parse(url).ok()?;
    let host = u
        .host_str()?
        .trim_start_matches("www.")
        .trim_start_matches("m.");
    let path = u.path();
    let site = |s: &str| host == s || host.ends_with(&format!(".{s}"));
    // LinkedIn's listings (feed, company pages, profiles, search...). Other pages are read as
    // before: posts, learning, events, but also embeds and articles the generic reader may get.
    let first = path.trim_start_matches('/').split('/').next().unwrap_or("");
    if site("linkedin.com")
        && !path.starts_with("/feed/update/")
        && matches!(
            first,
            "" | "feed"
                | "company"
                | "in"
                | "school"
                | "showcase"
                | "groups"
                | "search"
                | "mynetwork"
                | "jobs"
                | "notifications"
                | "messaging"
                | "my-items"
        )
    {
        // Also what a post without its own id gets (LinkedIn's newer pages name a post only in
        // its text block, so a post without text has none).
        return Some(
            "Prism can't tell which LinkedIn post this video belongs to here. Open the post itself (··· › Copy link to post) and try there.",
        );
    }
    if site("instagram.com")
        && !path
            .split('/')
            .any(|seg| matches!(seg, "p" | "reel" | "reels" | "tv" | "stories"))
    {
        return Some(
            "This Instagram page lists posts. Point at the video inside a post, or open the post.",
        );
    }
    None
}

/// yt-dlp's errors for the in-page menu: what to do, not its raw output ("please report this
/// issue on ..."). The raw text goes to the log.
pub(crate) fn readable_probe_error(raw: &str) -> String {
    let m = raw.to_ascii_lowercase();
    if m.contains("couldn't read the cookies") {
        // prism-video's own explanation (see its error.rs), already readable.
        return raw.trim().to_string();
    }
    let login = [
        "/login",
        "authwall",
        "signin",
        "sign in",
        "log in",
        "logged-in",
        "login required",
    ];
    if login.iter().any(|w| m.contains(w)) {
        return "The site wants you to sign in to show this video. Sign in in your browser and try again.".into();
    }
    if m.contains("unsupported url") {
        return "This page doesn't show a single video Prism can read. Point at the video in a post, or open the video's own page.".into();
    }
    let gone = [
        "private",
        "video unavailable",
        "video is unavailable",
        "video is not available",
        "not available in your",
        "no longer available",
        "has been removed",
    ];
    if gone.iter().any(|w| m.contains(w)) {
        return "This video is private or not available.".into();
    }
    if m.contains("unable to extract") || m.contains("unable to download") {
        return "Prism couldn't find the video on this page (the site may have changed; Prism updates its video tool by itself).".into();
    }
    let first = raw
        .split(['\n', ';'])
        .next()
        .unwrap_or(raw)
        .split("please report")
        .next()
        .unwrap_or(raw)
        .trim()
        .trim_end_matches([',', '.', ' ']);
    let short: String = first.chars().take(160).collect();
    format!("Prism couldn't read this page: {short}.")
}

/// `a` is an older version than `b` (dotted numbers; anything unparsable compares as 0).
pub(crate) fn version_older(a: &str, b: &str) -> bool {
    let parse = |v: &str| -> Vec<u64> {
        v.trim()
            .trim_start_matches('v')
            .split(['.', '-', '+'])
            .take(3)
            .map(|p| p.parse().unwrap_or(0))
            .collect()
    };
    let (mut a, mut b) = (parse(a), parse(b));
    a.resize(3, 0);
    b.resize(3, 0);
    a < b
}

/// Sites that lock an account when its session shows up from another program at the same
/// moment (GHSA-45cq: Instagram and JioHotstar locked a user's accounts after Prism's probes).
/// The video button reads a page's qualities as soon as the pointer rests on a video, before any
/// click; those probes reach these sites without the browser's cookies. A download the user
/// starts still brings the session, as before.
const ACCOUNT_LOCK_SITES: &[&str] = &[
    "instagram.com",
    "threads.com",
    "threads.net",
    "facebook.com",
    "fb.watch",
    "linkedin.com",
    "hotstar.com",
    "jiocinema.com",
    "netflix.com",
    "primevideo.com",
];

/// Whether the URL's host is one of `sites` or a subdomain of one.
fn on_sites(url: &str, sites: &[&str]) -> bool {
    let Some(host) = url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
    else {
        return false;
    };
    sites
        .iter()
        .any(|s| host == *s || host.ends_with(&format!(".{s}")))
}

/// A `*` / `?` wildcard match, ignoring case (the extension's `globToRegExp`).
pub(crate) fn wildcard(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let (mut pi, mut ti) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some((pi, ti));
            pi += 1;
        } else if let Some((sp, st)) = star {
            pi = sp + 1;
            ti = st + 1;
            star = Some((sp, st + 1));
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|c| *c == '*')
}

/// One entry of "Never capture on these sites", matched like the extension's `siteMatches`:
/// `example.com` is that host and its subdomains, `*.example.com` the same, and anything with
/// `/` or `://` a pattern for the whole address.
pub(crate) fn site_matches(url: &str, pattern: &str) -> bool {
    let p = pattern.trim().to_lowercase();
    if p.is_empty() {
        return false;
    }
    if p.contains("://") || p.contains('/') {
        let glob = if p.contains("://") {
            p
        } else {
            format!("*://{p}")
        };
        let glob = if glob.ends_with('*') {
            glob
        } else {
            format!("{glob}*")
        };
        return wildcard(&glob, url);
    }
    let Some(host) = url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
    else {
        return false;
    };
    let bare = p.trim_start_matches("*.");
    if bare.contains(['*', '?']) {
        return wildcard(bare, &host);
    }
    host == bare || host.ends_with(&format!(".{bare}"))
}

/// What the Download links window calls a video's page before its title is known: the end of its
/// address, with the id YouTube keeps in the query (`watch?v=aqz-KE-bpKQ`).
fn video_page_label(url: &str) -> String {
    let Ok(u) = url::Url::parse(url) else {
        return name_from_url(url);
    };
    let last = u
        .path_segments()
        .and_then(|mut s| s.rfind(|p| !p.is_empty()));
    let last = last.map_or_else(|| u.host_str().unwrap_or(url).to_string(), str::to_string);
    match u.query_pairs().find(|(k, _)| k == "v" || k == "list") {
        Some((k, v)) => format!("{last}?{k}={v}"),
        None => last,
    }
}

/// Is this a page on a known video site (as opposed to a direct media file)?
pub fn is_video_page(url: &str) -> bool {
    let Ok(u) = url::Url::parse(url) else {
        return false;
    };
    let Some(host) = u.host_str() else {
        return false;
    };
    let host = host.trim_start_matches("www.").trim_start_matches("m.");
    let direct = matches!(
        ItemKind::from_url(url),
        ItemKind::Hls | ItemKind::Dash | ItemKind::Torrent
    ) || crate::categories::extension_of(u.path())
        .is_some_and(|e| e.len() <= 4 && e != "html" && e != "php");
    !direct
        && VIDEO_SITES
            .iter()
            .any(|s| host == *s || host.ends_with(&format!(".{s}")))
}

/// Map a `prism_video::Probe` to the `probeVideo` reply the extension renders.
fn video_formats_reply(probe: &serde_json::Value) -> serde_json::Value {
    let formats: Vec<serde_json::Value> = probe
        .get("choices")
        .and_then(|c| c.as_array())
        .map(|choices| {
            // Same simple model as the app dialog: MP4 qualities (one per height/fps/HDR) and MP3.
            let mut seen = std::collections::HashSet::new();
            choices
                .iter()
                .filter(|c| match c.get("kind").and_then(|v| v.as_str()) {
                    Some("audio") => c.get("audioFormat").and_then(|v| v.as_str()) == Some("mp3"),
                    _ => seen.insert((
                        c.get("height").and_then(|v| v.as_u64()),
                        c.get("fps").and_then(|v| v.as_f64()).map(|f| f.round() as u64),
                        c.get("hdr").and_then(|v| v.as_bool()),
                    )),
                })
                .map(|c| {
                    let kind = c.get("kind").and_then(|v| v.as_str()).unwrap_or("video");
                    let (label, ext) = if kind == "audio" {
                        (serde_json::json!("MP3 · audio only"), serde_json::json!("mp3"))
                    } else {
                        let quality = c.get("label").and_then(|v| v.as_str()).and_then(|l| l.split(" · ").next()).unwrap_or("Video");
                        (serde_json::json!(format!("{quality} · MP4")), serde_json::json!("mp4"))
                    };
                    serde_json::json!({
                        "id": c.get("id"), "label": label, "kind": kind, "ext": ext,
                        "height": c.get("height"), "fps": c.get("fps"), "size": c.get("estSize"), "note": c.get("subLabel"),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    serde_json::json!({
        "ok": true,
        "title": probe.get("title"),
        "thumbnail": probe.get("thumbnail"),
        "duration": probe.get("duration"),
        "formats": formats,
    })
}

/// Takes the browser's session out of a message from the extension: its cookies, and the
/// `Cookie` and `Authorization` headers.
fn drop_session(msg: &mut serde_json::Value) {
    let Some(m) = msg.as_object_mut() else {
        return;
    };
    m.remove("cookies");
    m.remove("finalUrlCookies");
    let secret = |name: &str| {
        name.eq_ignore_ascii_case("cookie") || name.eq_ignore_ascii_case("authorization")
    };
    match m.get_mut("headers") {
        Some(serde_json::Value::Object(h)) => h.retain(|k, _| !secret(k)),
        Some(serde_json::Value::Array(h)) => {
            h.retain(|e| !e.get("name").and_then(|n| n.as_str()).is_some_and(secret))
        }
        _ => {}
    }
}

fn header_list(v: Option<&serde_json::Value>) -> Vec<(String, String)> {
    match v {
        Some(serde_json::Value::Object(map)) => map
            .iter()
            .filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_string())))
            .collect(),
        Some(serde_json::Value::Array(arr)) => arr
            .iter()
            .filter_map(|h| {
                let name = h.get("name")?.as_str()?;
                let value = h.get("value")?.as_str()?;
                Some((name.to_string(), value.to_string()))
            })
            .collect(),
        _ => Vec::new(),
    }
}

impl IpcHandler for Core {
    fn handle(&self, message: serde_json::Value) -> BoxFuture<serde_json::Value> {
        let core = self.clone();
        Box::pin(async move { core.handle_message(message).await })
    }

    fn control(&self, message: serde_json::Value) -> BoxFuture<serde_json::Value> {
        let core = self.clone();
        Box::pin(async move { core.handle_control(message).await })
    }
}

#[cfg(test)]
mod tests {
    use super::is_video_page;

    #[test]
    fn video_pages_are_detected() {
        assert!(is_video_page("https://www.youtube.com/watch?v=aqz-KE-bpKQ"));
        assert!(is_video_page("https://youtu.be/aqz-KE-bpKQ"));
        assert!(is_video_page("https://vimeo.com/76979871"));
        assert!(is_video_page("https://m.youtube.com/shorts/abc"));
        // #385: Kick's videos and clips.
        assert!(is_video_page(
            "https://kick.com/xqc/videos/01a2819f-75e8-7a5f-aa76-bbb6d787dd5f"
        ));
        assert!(is_video_page(
            "https://kick.com/xqc/clips/clip_01M9Y51WGSHZ3Z1Z9NB7YA7HE0"
        ));
        // #25: VK serves videos on vk.ru and vkvideo.ru too.
        assert!(is_video_page("https://vk.ru/video-12345_67890"));
        assert!(is_video_page("https://vkvideo.ru/video-12345_67890"));
        assert!(is_video_page("https://ok.ru/video/1234567890"));
        // Privacy-enhanced embeds (the extension's video button inside the embed's frame).
        assert!(is_video_page(
            "https://www.youtube-nocookie.com/embed/aqz-KE-bpKQ"
        ));
        assert!(is_video_page(
            "https://www.linkedin.com/feed/update/urn:li:activity:7151241570371948544/"
        ));
        assert!(!is_video_page("https://example.com/video.mp4"));
        assert!(!is_video_page("https://cdn.vimeo.com/file.mp4"));
        assert!(!is_video_page("https://notyoutube.com/watch"));
    }
}

/// `01 - Name.mkv`: a playlist video's file name with its position, `width` digits at least.
pub(crate) fn numbered_name(name: &str, index: u32, width: usize) -> String {
    format!("{index:0width$} - {name}")
}

/// Makes a video item download only `part`: the job keeps the range (retries and resumes cut the
/// same part), the list shows it, and the file is named apart from the whole video:
/// `Title [id] (1m23s–2m45s).mp4`.
pub(crate) fn only_part(n: &mut NewItem, part: prism_video::Section) {
    if let Some(name) = n.file_name.as_mut() {
        let path = std::path::Path::new(name.as_str());
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        *name = match path.extension() {
            Some(ext) => format!("{stem}{}.{}", part.file_suffix(), ext.to_string_lossy()),
            None => format!("{stem}{}", part.file_suffix()),
        };
    }
    if let Some(req) = n.request.as_mut().and_then(|r| r.as_object_mut()) {
        req.insert("section".into(), serde_json::json!(part));
    }
    if let Some(m) = n.media.as_mut() {
        m.section = Some(part);
    }
}

/// Where a playlist's video is: the playlist's title, the video's 1-based place and the last
/// place picked (how wide `%(playlist_index)s` is). Kept with the job as `playlist`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct PlaylistPlace {
    pub title: Option<String>,
    pub index: Option<u32>,
    pub last_index: Option<u32>,
}

/// What the name template (Settings › Video) has of a video before its page is read: the
/// title, the id in its address and, for a playlist's video, the playlist and its place there.
/// Fields only the page has (uploader, artist, date, …) are left out of the name until the job
/// reads the page (#145).
pub(crate) fn known_fields(
    title: &str,
    page_url: &str,
    playlist: Option<&PlaylistPlace>,
) -> prism_video::VideoInfo {
    let place = playlist.cloned().unwrap_or_default();
    prism_video::VideoInfo {
        title: title.to_string(),
        id: video_id(page_url).unwrap_or_default(),
        playlist_title: place.title,
        playlist_index: place.index,
        last_playlist_index: place.last_index,
        ..Default::default()
    }
}

/// The user's yt-dlp style name template (`%(title)s [%(id)s].%(ext)s`) with only a title and
/// an id: fields without a value are left out with the brackets and separators around them.
#[cfg(test)]
pub(crate) fn render_name_template(template: &str, title: &str, id: Option<&str>) -> String {
    let known = prism_video::VideoInfo {
        title: title.to_string(),
        id: id.unwrap_or_default().to_string(),
        ..Default::default()
    };
    prism_video::template::render_name(template, &known, "")
}

/// The site's video id where it is in the URL (YouTube watch/shorts/youtu.be links).
pub(crate) fn video_id(page_url: &str) -> Option<String> {
    let u = url::Url::parse(page_url).ok()?;
    let host = u
        .host_str()?
        .trim_start_matches("www.")
        .trim_start_matches("m.");
    match host {
        "youtube.com" | "music.youtube.com" => u
            .query_pairs()
            .find(|(k, _)| k == "v")
            .map(|(_, v)| v.into_owned())
            .or_else(|| {
                let mut seg = u.path_segments()?;
                matches!(seg.next(), Some("shorts" | "live" | "embed"))
                    .then(|| seg.next().map(String::from))?
            }),
        "youtu.be" => u.path_segments()?.next().map(String::from),
        _ => None,
    }
    .filter(|id| !id.is_empty())
}

#[cfg(test)]
mod name_template_tests {
    use super::*;

    #[test]
    fn renders_title_and_id() {
        let t = "%(title)s [%(id)s].%(ext)s";
        assert_eq!(
            render_name_template(t, "Gearbox", Some("OcP-mCFhMZg")),
            "Gearbox [OcP-mCFhMZg]"
        );
        assert_eq!(render_name_template(t, "Gearbox", None), "Gearbox");
        assert_eq!(
            render_name_template("%(uploader)s - %(title)s.%(ext)s", "Clip", None),
            "Clip"
        );
        assert_eq!(render_name_template("", "Clip", None), "Clip");
        assert_eq!(
            video_id("https://www.youtube.com/watch?v=OcP-mCFhMZg&t=3").as_deref(),
            Some("OcP-mCFhMZg")
        );
        assert_eq!(
            video_id("https://youtu.be/abc123").as_deref(),
            Some("abc123")
        );
        assert_eq!(
            video_id("https://www.youtube.com/shorts/xyz").as_deref(),
            Some("xyz")
        );
        assert_eq!(video_id("https://vimeo.com/123"), None);
    }
}

#[cfg(test)]
mod probe_message_tests {
    use super::{not_a_single_video, readable_probe_error, version_older};

    #[test]
    fn feed_and_profile_pages_of_post_only_sites_are_not_probed() {
        for url in [
            "https://www.linkedin.com/feed/",
            "https://www.linkedin.com/company/nerostech/posts/",
            "https://www.linkedin.com/in/someone/recent-activity/all/",
            "https://www.linkedin.com/",
            "https://www.linkedin.com/search/results/content/?keywords=prism",
            "https://www.instagram.com/explore/",
            "https://www.instagram.com/someone/",
        ] {
            assert!(not_a_single_video(url).is_some(), "{url}");
        }
        for url in [
            "https://www.linkedin.com/feed/update/urn:li:activity:7151241570371948544/",
            "https://www.linkedin.com/posts/the-mathworks_2_what-is-mathworks-cloud-center-activity-7151241570371948544-4Gu7",
            "https://www.linkedin.com/learning/some-course/intro",
            "https://www.linkedin.com/embed/feed/update/urn:li:share:7151241569537282048",
            "https://www.linkedin.com/pulse/some-article-someone/",
            "https://www.instagram.com/p/DBx1yZ2abc/",
            "https://www.instagram.com/reel/DBx1yZ2abc/",
            "https://www.youtube.com/watch?v=aqz-KE-bpKQ",
            "https://x.com/home",
        ] {
            assert!(not_a_single_video(url).is_none(), "{url}");
        }
    }

    #[test]
    fn yt_dlp_errors_become_readable() {
        // The company-page report: LinkedIn sent yt-dlp to its sign-in page.
        let login = "yt-dlp failed (exit code 1): Unsupported URL: https://www.linkedin.com/uas/login?session_redirect=https%3A%2F%2Fwww.linkedin.com%2Fcompany%2Fnerostech%2Fposts%2F\n\nTip: sign in to the site in your browser, then choose that browser under Settings";
        assert!(readable_probe_error(login).starts_with("The site wants you to sign in"));
        let unsupported =
            "yt-dlp failed (exit code 1): Unsupported URL: https://www.reddit.com/r/videos/";
        assert!(
            readable_probe_error(unsupported).starts_with("This page doesn't show a single video")
        );
        let extract = "yt-dlp failed (exit code 1): [instagram:user] explore: Unable to extract data; please report this issue on https://github.com/yt-dlp/yt-dlp/issues?q= , filling out the appropriate issue template. Confirm you are on the latest version using yt-dlp -U";
        let r = readable_probe_error(extract);
        assert!(
            r.starts_with("Prism couldn't find the video") && !r.contains("report"),
            "{r}"
        );
        let other = "yt-dlp failed (exit code 1): HTTP Error 500: Internal Server Error; please report this issue on https://github.com/yt-dlp/yt-dlp";
        assert_eq!(
            readable_probe_error(other),
            "Prism couldn't read this page: yt-dlp failed (exit code 1): HTTP Error 500: Internal Server Error."
        );
        let gone =
            "yt-dlp failed (exit code 1): [youtube] abc: Video unavailable. This video is private";
        assert_eq!(
            readable_probe_error(gone),
            "This video is private or not available."
        );
        let busy = "yt-dlp failed (exit code 1): HTTP Error 503: Service Unavailable";
        assert!(readable_probe_error(busy).starts_with("Prism couldn't read this page: "));
        let cookies = "yt-dlp failed (exit code 1): Could not copy Chrome cookie database\n\nTip: Prism couldn't read the cookies of the browser chosen under Settings";
        assert!(readable_probe_error(cookies).contains("couldn't read the cookies"));
    }

    #[test]
    fn versions_compare_by_number() {
        assert!(version_older("1.0.0", "1.0.6"));
        assert!(version_older("1.0.5", "1.0.10"));
        assert!(version_older("0.9", "1.0.0"));
        assert!(!version_older("1.0.6", "1.0.6"));
        assert!(!version_older("1.0.7", "1.0.6"));
        assert!(!version_older("v1.0.6", "1.0.6"));
    }
}

#[cfg(test)]
mod file_name_tests {
    use super::*;
    use crate::manager::CoreOptions;
    use serde_json::json;
    use std::path::Path;
    use std::time::Duration;

    #[test]
    fn a_name_typed_for_a_video_gets_the_formats_extension() {
        let name = |typed: &str, ext: &str| typed_video_name(typed, ext);
        assert_eq!(name("My clip", "mp4").as_deref(), Some("My clip.mp4"));
        // A typed media extension is replaced by the format's.
        assert_eq!(name(" My clip.MKV ", "mp4").as_deref(), Some("My clip.mp4"));
        assert_eq!(name("My clip.mp3", "mp3").as_deref(), Some("My clip.mp3"));
        // Other dots stay.
        assert_eq!(
            name("Episode 1.5", "m4a").as_deref(),
            Some("Episode 1.5.m4a")
        );
        assert_eq!(
            name("AC/DC: Live?", "mp3").as_deref(),
            Some("AC_DC_ Live_.mp3")
        );
        for empty in ["", "   ", ".mp4"] {
            assert_eq!(name(empty, "mp4"), None, "{empty:?}");
        }
    }

    /// An address of a playlist gave its name to the video: an MP4 file called `master.m3u8`.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_stream_is_named_as_the_video_it_is_saved_as() {
        let tmp = tempfile::tempdir().unwrap();
        let core = crate::manager::Core::start(crate::manager::CoreOptions {
            data_dir: tmp.path().join("data"),
            ipc: false,
            clipboard: false,
        })
        .await
        .unwrap();
        let named = |i: &DownloadItem| (i.file_name.clone(), i.category.clone());
        let is = |name: &str| (name.to_string(), "video".to_string());
        let link = |url: &str| NewItem {
            url: url.into(),
            ..Default::default()
        };
        let urls = [
            "https://a.test/1/Film.M3U8?t=1",
            "https://a.test/2/show.mpd",
        ];
        let added = core
            .add_items(urls.map(link).to_vec(), StartMode::Later)
            .unwrap();
        assert_eq!(named(&added[0]), is("Film.mp4"));
        assert_eq!(named(&added[1]), is("show.mp4"));
        assert!(added[0].save_dir.ends_with("Video"));
        // The browser hands the playlist's own name over.
        let from_browser = NewItem {
            file_name: Some("master.m3u8".into()),
            ..link("https://a.test/3/master.m3u8")
        };
        let asked = core.capture(from_browser, CaptureSource::Browser);
        assert_eq!((asked.file_name, asked.category), is("master.mp4"));
        // On a computer the dialog is as it was: the stream isn't asked about.
        assert!(!asked.probing);
        let url = "https://a.test/4/master.m3u8";
        let entry = BatchEntry {
            url: url.into(),
            ..Default::default()
        };
        let batch = core.open_batch(String::new(), None, vec![entry]);
        assert_eq!(batch.entries[0].file_name, "master.mp4");
        let many = BatchDecision {
            id: batch.id,
            urls: vec![url.into()],
            mode: StartMode::Later,
            ..Default::default()
        };
        assert_eq!(
            named(&core.confirm_batch(many).unwrap()[0]),
            is("master.mp4")
        );
        // Nobody else's file changes its name.
        assert_eq!(saved_name(ItemKind::Http, "list.m3u8".into()), "list.m3u8");
        core.shutdown().await;
    }

    #[test]
    fn a_direct_stream_is_named_after_its_page_with_its_own_type() {
        let name =
            |title: &str, url: &str, mime: Option<&str>| direct_stream_name(title, url, mime);
        let cdn = "https://cdn.example.com/v";
        assert_eq!(
            name("Big Buck Bunny", &format!("{cdn}/1080p.mp4"), None).as_deref(),
            Some("Big Buck Bunny.mp4")
        );
        assert_eq!(
            name("Clip", &format!("{cdn}/720p.WEBM?sig=1"), Some("video/mp4")).as_deref(),
            Some("Clip.webm")
        );
        assert_eq!(
            name("Song", &format!("{cdn}/track.mp3"), None).as_deref(),
            Some("Song.mp3")
        );
        // No extension in the address: the MIME type's.
        assert_eq!(
            name(
                "Clip",
                &format!("{cdn}/videoplayback?id=3"),
                Some("video/webm")
            )
            .as_deref(),
            Some("Clip.webm")
        );
        assert_eq!(
            name(
                "Song",
                &format!("{cdn}/stream"),
                Some("audio/mp4; codecs=mp4a")
            )
            .as_deref(),
            Some("Song.m4a")
        );
        // Neither tells: mp4.
        assert_eq!(
            name(
                "Clip",
                &format!("{cdn}/get.php?id=3"),
                Some("application/octet-stream")
            )
            .as_deref(),
            Some("Clip.mp4")
        );
        // A tab showing the file itself is titled with the file's name.
        assert_eq!(
            name("1080p.mp4", &format!("{cdn}/1080p.mp4"), None).as_deref(),
            Some("1080p.mp4")
        );
        assert_eq!(
            name("Live 24/7", &format!("{cdn}/a.mp4"), None).as_deref(),
            Some("Live 24_7.mp4")
        );
        assert_eq!(name("  ", &format!("{cdn}/1080p.mp4"), None), None);
    }

    #[test]
    fn a_name_from_the_server_is_told_from_one_read_from_the_address() {
        let probe = |name: &str, final_url: &str, mime: Option<&str>| jobs::ProbeResult {
            final_url: final_url.into(),
            file_name: name.into(),
            size: None,
            mime: mime.map(String::from),
            resumable: true,
        };
        let url = "https://cdn.example.com/v/1080p.mp4";
        assert!(!server_named(
            &probe("1080p.mp4", url, Some("video/mp4")),
            url
        ));
        assert!(server_named(
            &probe("Trailer (2026).mp4", url, Some("video/mp4")),
            url
        ));
        // Redirected: the name of the address it ended at isn't the server's either.
        let edge = "https://edge.example.com/abc.mp4";
        assert!(!server_named(&probe("abc.mp4", edge, None), url));
        // An extension added for the MIME type.
        let bare = "https://cdn.example.com/videoplayback";
        assert!(!server_named(
            &probe("videoplayback.webm", bare, Some("video/webm")),
            bare
        ));
    }

    // #313: a playlist at an address without .m3u8 was saved as the playlist's text.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_link_the_server_calls_a_playlist_is_downloaded_as_a_stream() {
        let tmp = tempfile::tempdir().unwrap();
        let core = core_in(tmp.path()).await;
        let url = "https://cdn.example.invalid/playlist/803491?token=t&lang=it";
        let probe = |mime: &str| {
            Ok(jobs::ProbeResult {
                final_url: url.into(),
                file_name: "803491.m3u8".into(),
                size: Some(3380),
                mime: Some(mime.into()),
                resumable: false,
            })
        };
        let add = |mime: &str| {
            let info = core.capture(
                NewItem {
                    url: url.into(),
                    ..Default::default()
                },
                CaptureSource::Browser,
            );
            core.apply_probe(&info.id, probe(mime), &core.settings());
            core.confirm_capture(CaptureDecision {
                id: info.id,
                mode: StartMode::Later,
                ..Default::default()
            })
            .unwrap()
        };
        let hls = add("application/vnd.apple.mpegurl");
        assert_eq!(hls.kind, ItemKind::Hls);
        assert_eq!(hls.file_name, "803491.mp4");
        let dash = add("application/dash+xml; charset=utf-8");
        assert_eq!(dash.kind, ItemKind::Dash);
        // Any other type stays a file.
        let text = add("text/plain");
        assert_eq!(text.kind, ItemKind::Http);
        assert_eq!(text.file_name, "803491.m3u8");
        core.shutdown().await;
    }

    /// "Download later" clicked before the server answered: the size comes when it does.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_late_answer_still_gives_the_size() {
        let tmp = tempfile::tempdir().unwrap();
        let core = core_in(tmp.path()).await;
        let capture = |name: &str| {
            let url = format!("https://cdn.example.invalid/{name}");
            let new = NewItem {
                url: url.clone(),
                ..Default::default()
            };
            (core.capture(new, CaptureSource::Browser), url)
        };
        let answer = |url: &str| jobs::ProbeResult {
            final_url: url.into(),
            file_name: "other.bin".into(),
            size: Some(4096),
            mime: None,
            resumable: true,
        };
        let later = |id: &str| CaptureDecision {
            id: id.into(),
            mode: StartMode::Later,
            ..Default::default()
        };
        let (info, url) = capture("a.bin");
        assert!(info.probing);
        let item = core.confirm_capture(later(&info.id)).unwrap();
        assert_eq!(item.size, None);
        core.apply_probe(&info.id, Ok(answer(&url)), &core.settings());
        let item = core.item(&item.id).unwrap();
        assert_eq!((item.size, item.resumable), (Some(4096), Some(true)));
        // The name is the one that was confirmed.
        assert_eq!(item.file_name, "a.bin");
        // An answer for a dialog that was closed belongs to nothing.
        let (closed, url) = capture("b.bin");
        core.cancel_capture(&closed.id);
        core.apply_probe(&closed.id, Ok(answer(&url)), &core.settings());
        assert_eq!(core.bootstrap().items.len(), 1);
        core.shutdown().await;
    }

    /// #553: Prism got a sign-in page instead of an album from Google Photos.
    #[test]
    fn files_only_a_browser_gets_stay_there() {
        let only = works_only_in_the_browser;
        assert!(only(
            "https://doc-3g-7k-photos-data-export.googleusercontent.com/export/x?authuser=0"
        ));
        assert!(!only("https://lh3.googleusercontent.com/pw/photo.jpg"));
        assert!(only("https://web.telegram.org/a/progressive/document1"));
        assert!(only(
            "https://webk.telegram.org/k/stream/%7B%22dcId%22%3A2%7D"
        ));
        assert!(!only("https://telegram.org/dl/desktop/win64"));
        assert!(!only("https://web.telegram.org.example.com/a/1"));
        assert!(!only("https://drive.usercontent.google.com/download?id=1"));
        assert!(!only(
            "https://a-photos-data-export.googleusercontent.com.example.com/x"
        ));
    }

    /// A text file with links opens them to be picked (#510, #549); an exported list goes in.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_text_file_with_links_opens_them_to_be_picked() {
        let tmp = tempfile::tempdir().unwrap();
        let core = core_in(tmp.path()).await;
        let text = "\u{feff}https://e.com/1.zip\r\n\r\nmy notes\r\nhttps://e.com/2.zip\r\nhttps://e.com/1.zip";
        assert_eq!(core.import_list(text).unwrap(), None);
        {
            let st = core.0.state.lock();
            let batch = st.batches.values().next().unwrap();
            let urls: Vec<&str> = batch.entries.iter().map(|e| e.url.as_str()).collect();
            assert_eq!(urls, ["https://e.com/1.zip", "https://e.com/2.zip"]);
            assert!(st.items.is_empty());
        }
        assert!(core.import_list("nothing here").is_err());
        let list = r#"{"items":[{"url":"https://e.com/3.zip","fileName":"three.zip"}]}"#;
        assert_eq!(core.import_list(list).unwrap(), Some(1));
        assert_eq!(core.bootstrap().items[0].file_name, "three.zip");
        // And out again as text: each address once, and only what is an address.
        let more = r#"{"items":[{"url":"https://e.com/3.zip","fileName":"again.zip"},{"url":"magnet:?xt=urn:btih:1","fileName":"m"}]}"#;
        assert_eq!(core.import_list(more).unwrap(), Some(2));
        let links = core.export_links();
        let mut lines: Vec<&str> = links.lines().collect();
        lines.sort_unstable();
        assert_eq!(lines, ["https://e.com/3.zip", "magnet:?xt=urn:btih:1"]);
        core.shutdown().await;
    }

    async fn core_in(dir: &Path) -> Core {
        let core = Core::start(CoreOptions {
            data_dir: dir.join("data"),
            ipc: false,
            clipboard: false,
        })
        .await
        .unwrap();
        core.update_settings(&json!({
            "downloads": {"defaultDir": dir.join("dl"), "useCategoryFolders": false, "autoStart": false},
            "general": {"showCaptureDialog": false},
            "antivirus": {"enabled": false},
        }))
        .unwrap();
        core
    }

    #[tokio::test]
    async fn secondary_queue_preference_persists_and_uses_normal_queue_admission() {
        let tmp = tempfile::tempdir().unwrap();
        let core = core_in(tmp.path()).await;
        let main = core.queues().into_iter().find(|q| q.builtin).unwrap();
        let mut custom = main.clone();
        custom.id = "night".into();
        custom.name = "Night downloads".into();
        custom.builtin = false;
        core.upsert_queue(custom.clone()).unwrap();

        for (id, running) in [(&main.id, false), (&custom.id, true)] {
            core.0
                .state
                .lock()
                .queues
                .iter_mut()
                .find(|q| &q.id == id)
                .unwrap()
                .running = running;
            core.update_settings(&json!({
                "downloads": {"secondaryAction": {"type": "queue", "queueId": id}},
            }))
            .unwrap();
            let db = crate::db::Db::open(&tmp.path().join("data/prism.db")).unwrap();
            let stored: Settings =
                serde_json::from_str(&db.get_setting("settings").unwrap().unwrap()).unwrap();
            let crate::settings::SecondaryDownloadAction::Queue {
                queue_id: preferred,
            } = stored.downloads.secondary_action
            else {
                panic!("expected a persisted queue preference");
            };
            assert_eq!(&preferred, id);
            let item = core
                .add_items(
                    vec![NewItem {
                        url: "https://example.test/file.bin".into(),
                        ..Default::default()
                    }],
                    StartMode::Queue(preferred),
                )
                .unwrap()
                .remove(0);
            let item = core.item(&item.id).unwrap();
            assert_eq!(item.queue_id.as_ref(), Some(id));
            assert_eq!(
                item.status,
                if running {
                    Status::Queued
                } else {
                    Status::Idle
                }
            );
            assert_eq!(core.queue_running(id), running);
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_video_is_saved_under_the_name_typed_in_the_window() {
        let tmp = tempfile::tempdir().unwrap();
        let core = core_in(tmp.path()).await;
        let decide = |extra: serde_json::Value| -> VideoDecision {
            let mut d = json!({
                "pageUrl": "https://www.youtube.com/watch?v=aqz-KE-bpKQ",
                "title": "Big Buck Bunny",
                "duration": 635,
                "choice": {"id": "v1080", "kind": "video", "label": "1080p", "subLabel": "", "container": "mp4", "height": 1080},
                "options": {"container": "mp4"},
                "mode": {"type": "later"},
            });
            d.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            serde_json::from_value(d).unwrap()
        };
        let add = |extra| core.confirm_video(decide(extra)).unwrap();
        // Each alone in the list: two that aren't finished get two names.
        let name = |extra| {
            let item = add(extra).remove(0);
            core.0.state.lock().items.remove(&item.id);
            item.file_name
        };
        // Nothing typed (or an older window): named after the title, as before.
        assert_eq!(name(json!({})), "Big Buck Bunny [aqz-KE-bpKQ].mp4");
        assert_eq!(
            name(json!({"fileName": "  "})),
            "Big Buck Bunny [aqz-KE-bpKQ].mp4"
        );
        assert_eq!(name(json!({"fileName": "Bunny"})), "Bunny.mp4");
        assert_eq!(
            name(json!({"fileName": "Bunny.mp4", "options": {"container": "mkv"}})),
            "Bunny.mkv"
        );
        let mp3 = json!({
            "fileName": "Bunny theme",
            "choice": {"id": "a-mp3", "kind": "audio", "label": "MP3", "subLabel": "", "container": "mp4", "audioFormat": "mp3"},
            "options": {"container": "mp4", "audioFormat": "mp3"},
        });
        assert_eq!(name(mp3), "Bunny theme.mp3");
        // Only a part: the typed name, and the job keeps the range.
        let part = add(json!({"fileName": "Intro", "section": {"start": 83, "end": 165}}));
        assert_eq!(part[0].file_name, "Intro.mp4");
        assert_eq!(
            part[0].media.as_ref().unwrap().section,
            Some(prism_video::Section::new(83.0, 165.0))
        );
        assert_eq!(
            part[0].request.as_ref().unwrap()["section"],
            json!({"start": 83.0, "end": 165.0})
        );
        // The same part once more, before the first one is there: not into the same file.
        let again = add(json!({"fileName": "intro"}));
        assert_eq!(again[0].file_name, "intro (1).mp4");
        // Playlist entries keep their own titles.
        let list = add(json!({
            "fileName": "Bunny",
            "entries": [{"url": "https://www.youtube.com/watch?v=aaaaaaaaaaa", "title": "First", "index": 1}],
        }));
        assert_eq!(list[0].file_name, "First [aaaaaaaaaaa].mp4");

        // #108: the same video saved again keeps the earlier file, unless asked to replace it.
        let dl = tmp.path().join("dl");
        std::fs::create_dir_all(&dl).unwrap();
        std::fs::write(dl.join("Saved.mp4"), b"earlier").unwrap();
        assert!(core.video_file_exists(None, "Saved.mp4", false));
        assert!(!core.video_file_exists(None, "Other.mp4", false));
        assert_eq!(name(json!({"fileName": "Saved"})), "Saved (1).mp4");
        assert_eq!(
            name(json!({"fileName": "Saved", "conflict": "rename"})),
            "Saved (1).mp4"
        );
        assert_eq!(
            name(json!({"fileName": "Saved", "conflict": "overwrite"})),
            "Saved.mp4"
        );
        core.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_dialog_points_to_the_same_address_in_the_list() {
        // #221: a second copy of an address already in the list.
        let tmp = tempfile::tempdir().unwrap();
        let core = core_in(tmp.path()).await;
        let url = "https://example.invalid/big.iso";
        assert_eq!(core.already_listed(url), None);
        let first = core
            .add_items(
                vec![NewItem {
                    url: url.into(),
                    ..Default::default()
                }],
                StartMode::Later,
            )
            .unwrap();
        assert_eq!(core.already_listed(url), Some(first[0].id.clone()));
        assert_eq!(
            core.already_listed("https://example.invalid/other.iso"),
            None
        );
        core.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn names_typed_in_the_batch_window_are_kept() {
        // #144: a link renamed before downloading keeps its new name (and its category follows
        // the new extension); the others keep theirs.
        let tmp = tempfile::tempdir().unwrap();
        let core = core_in(tmp.path()).await;
        let b = core.open_batch(
            "Links".into(),
            None,
            ["https://example.com/a.zip", "https://example.com/b.zip"]
                .into_iter()
                .map(|u| BatchEntry {
                    url: u.into(),
                    ..Default::default()
                })
                .collect(),
        );
        let items = core
            .confirm_batch(BatchDecision {
                id: b.id,
                urls: vec![
                    "https://example.com/a.zip".into(),
                    "https://example.com/b.zip".into(),
                ],
                mode: StartMode::Later,
                names: [(
                    "https://example.com/a.zip".to_string(),
                    " clip.mp4 ".to_string(),
                )]
                .into(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(items[0].file_name, "clip.mp4");
        assert_eq!(items[0].category, "video");
        assert_eq!(items[1].file_name, "b.zip");
        assert_eq!(items[1].category, "compressed");
        core.shutdown().await;
    }

    /// #430: YouTube links in "Download links" were saved as the pages' HTML. They are videos in
    /// the usual quality, like the ones of a playlist.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn video_pages_in_a_batch_are_videos() {
        let tmp = tempfile::tempdir().unwrap();
        let core = core_in(tmp.path()).await;
        let (a, b, file) = (
            "https://www.youtube.com/watch?v=aqz-KE-bpKQ&t=3",
            "https://youtu.be/dQw4w9WgXcQ",
            "https://example.com/a.zip",
        );
        let batch = core.open_batch(
            "Links".into(),
            None,
            [a, b, file]
                .into_iter()
                .map(|u| BatchEntry {
                    url: u.into(),
                    ..Default::default()
                })
                .collect(),
        );
        assert_eq!(batch.entries[0].file_name, "watch?v=aqz-KE-bpKQ");
        assert_eq!(batch.entries[1].file_name, "dQw4w9WgXcQ");
        assert_eq!(batch.entries[0].category, "video");
        let items = core
            .confirm_batch(BatchDecision {
                id: batch.id,
                urls: vec![a.into(), b.into(), file.into()],
                mode: StartMode::Later,
                // Left as it was shown (clicked into, not changed), and one typed.
                names: [
                    (a.to_string(), "watch?v=aqz-KE-bpKQ".to_string()),
                    (b.to_string(), "My clip".to_string()),
                ]
                .into(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(items[0].kind, ItemKind::Video);
        assert_eq!(items[0].url, a);
        assert_eq!(items[0].category, "video");
        // As a playlist's video without a title: the job names it once the page is read.
        assert!(items[0].media.as_ref().unwrap().title.is_none());
        assert!(
            items[0].file_name.starts_with("Video"),
            "{}",
            items[0].file_name
        );
        assert_eq!(items[1].kind, ItemKind::Video);
        assert_eq!(items[1].file_name, "My clip.mp4");
        assert_eq!(items[2].kind, ItemKind::Http);
        assert_eq!(items[2].file_name, "a.zip");
        core.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_batch_takes_the_name_the_server_gives() {
        // #264: a short link's file kept the name guessed from its address; the server names
        // it only in its answer (Content-Disposition). A typed name still wins.
        let server = prism_testserver::TestServer::start(Default::default())
            .await
            .unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let core = core_in(tmp.path()).await;
        let dl = tmp.path().join("dl");
        let cd = "attachment%3B%20filename%3D%22Real%20name.mkv%22";
        let short = server.url(&format!("/file/a1b2c3d4?size=2000&cd={cd}"));
        let typed = server.url(&format!("/file/e5f6?size=2000&cd={cd}"));
        let b = core.open_batch(
            "Links".into(),
            None,
            [&short, &typed]
                .into_iter()
                .map(|u| BatchEntry {
                    url: u.to_string(),
                    ..Default::default()
                })
                .collect(),
        );
        let items = core
            .confirm_batch(BatchDecision {
                id: b.id,
                urls: vec![short.to_string(), typed.to_string()],
                save_dir: Some(dl.clone()),
                mode: StartMode::Now,
                names: [(typed.to_string(), "Mine.mkv".to_string())].into(),
                ..Default::default()
            })
            .unwrap();
        let ids: Vec<String> = items.iter().map(|i| i.id.clone()).collect();
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        loop {
            let done: Vec<_> = ids
                .iter()
                .filter_map(|id| core.item(id))
                .filter(|i| i.status == Status::Completed)
                .collect();
            if done.len() == ids.len() {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the batch didn't finish"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(core.item(&ids[0]).unwrap().file_name, "Real name.mkv");
        assert!(dl.join("Real name.mkv").exists());
        assert_eq!(core.item(&ids[1]).unwrap().file_name, "Mine.mkv");
        assert!(dl.join("Mine.mkv").exists());
        core.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn files_with_a_category_can_skip_the_dialog() {
        // #183: a video or a ZIP starts at once; a file of no category still asks.
        let server = prism_testserver::TestServer::start(Default::default())
            .await
            .unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let core = core_in(tmp.path()).await;
        core.update_settings(&json!({
            "general": {"showCaptureDialog": true, "skipDialogForCategorized": true},
            "downloads": {"autoStart": false, "defaultDir": tmp.path().join("dl")},
        }))
        .unwrap();
        let zip = core
            .handle_message(json!({"type": "download", "url": server.url("/file/a.zip?size=1000")}))
            .await;
        assert_eq!(zip["accepted"], true, "{zip}");
        assert!(
            core.0.state.lock().captures.is_empty(),
            "no dialog for a ZIP"
        );
        let item = core.item(zip["downloadId"].as_str().unwrap()).unwrap();
        assert_eq!(item.category, "compressed");
        let other = core
            .handle_message(json!({"type": "download", "url": server.url("/file/a.xyz?size=1000")}))
            .await;
        assert_eq!(other["accepted"], true, "{other}");
        assert_eq!(
            core.0.state.lock().captures.len(),
            1,
            "a dialog for the rest"
        );
        // Off: every file asks, as before.
        core.update_settings(&json!({"general": {"skipDialogForCategorized": false}}))
            .unwrap();
        core.handle_message(
            json!({"type": "download", "url": server.url("/file/b.zip?size=1000")}),
        )
        .await;
        assert_eq!(core.0.state.lock().captures.len(), 2);
        core.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn skipped_browser_dialog_still_asks_about_existing_files() {
        let server = prism_testserver::TestServer::start(Default::default())
            .await
            .unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let core = core_in(tmp.path()).await;
        core.update_settings(&json!({
            "downloads": {"conflict": "ask", "useCategoryFolders": true},
        }))
        .unwrap();
        let dir = core.resolve_save_dir(&core.settings(), "compressed");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("saved.zip"), b"original").unwrap();
        let download = |name: &str| {
            core.handle_message(json!({
                "type": "download", "url": server.url("/file/a.zip?size=1000"), "filename": name,
            }))
        };
        // The dialog is off entirely, or skipped only for files with a category (#340).
        for show in [false, true] {
            core.update_settings(&json!({
                "general": {"showCaptureDialog": show, "skipDialogForCategorized": true},
            }))
            .unwrap();
            let reply = download("saved.zip").await;
            let id = reply["downloadId"].as_str().unwrap();
            let info = core.pending_capture(id).expect("ask before renaming");
            assert!(info.exists);
            assert_eq!(info.save_dir, dir);
            assert_eq!(info.file_name, "saved.zip");
            assert!(core.item(id).is_none());
            core.cancel_capture(id);
        }
        // Without a browser filename, check the name from Content-Disposition.
        let url = server.url("/file/a.zip?size=1000&cd=attachment%3B%20filename%3Dsaved.zip");
        let reply = core
            .handle_message(json!({"type": "download", "url": url}))
            .await;
        let id = reply["downloadId"].as_str().unwrap();
        let info = core
            .pending_capture(id)
            .expect("ask about the server's name");
        assert_eq!(info.file_name, "saved.zip");
        assert!(info.exists);
        core.cancel_capture(id);

        let fresh = download("new.zip").await;
        assert!(core.item(fresh["downloadId"].as_str().unwrap()).is_some());
        core.update_settings(&json!({"downloads": {"conflict": "rename"}}))
            .unwrap();
        let rename = download("saved.zip").await;
        assert!(core.item(rename["downloadId"].as_str().unwrap()).is_some());
        core.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_same_download_handed_over_twice_opens_one_dialog() {
        // #196: the dialog came up twice for the same file (two copies of the extension, or a
        // site that starts the download twice).
        let server = prism_testserver::TestServer::start(Default::default())
            .await
            .unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let core = core_in(tmp.path()).await;
        core.update_settings(&json!({"general": {"showCaptureDialog": true}}))
            .unwrap();
        let url = server.url("/file/twice.zip?size=1000");
        let first = core
            .handle_message(json!({"type": "download", "url": url}))
            .await;
        let second = core
            .handle_message(json!({"type": "download", "url": url}))
            .await;
        assert_eq!(first["accepted"], true, "{first}");
        assert_eq!(second["accepted"], true, "{second}");
        assert_eq!(first["downloadId"], second["downloadId"]);
        assert_eq!(core.0.state.lock().captures.len(), 1);
        // Another file still gets its own dialog.
        core.handle_message(
            json!({"type": "download", "url": server.url("/file/other.zip?size=1000")}),
        )
        .await;
        assert_eq!(core.0.state.lock().captures.len(), 2);
        core.shutdown().await;
    }

    #[test]
    fn excluded_sites_match_like_the_extension() {
        let m = site_matches;
        assert!(m("https://www.instagram.com/p/1", "instagram.com"));
        assert!(m("https://instagram.com/p/1", "*.instagram.com"));
        assert!(!m("https://notinstagram.com/p/1", "instagram.com"));
        assert!(m("https://example.org/a", "example.*"));
        assert!(!m("https://cdn.example.com/a", "example.*"));
        assert!(m("https://example.com/files/a.zip", "example.com/files/"));
        assert!(m(
            "https://example.com/files/a.zip",
            "https://example.com/files/*"
        ));
        assert!(!m("https://example.com/other/a.zip", "example.com/files/"));
        assert!(!m("https://example.com/", "  "));
        assert!(on_sites(
            "https://www.instagram.com/reel/1",
            ACCOUNT_LOCK_SITES
        ));
        assert!(on_sites(
            "https://HSPROD.hotstar.com/x.mpd",
            ACCOUNT_LOCK_SITES
        ));
        assert!(!on_sites(
            "https://www.youtube.com/watch?v=1",
            ACCOUNT_LOCK_SITES
        ));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_video_button_leaves_excluded_sites_alone() {
        // GHSA-45cq: "Never capture on these sites" didn't cover the video button's probes.
        let tmp = tempfile::tempdir().unwrap();
        let core = core_in(tmp.path()).await;
        core.update_settings(&json!({"capture": {"excludedSites": ["example.com"]}}))
            .unwrap();
        let video = core
            .handle_message(json!({"type": "probeVideo", "pageUrl": "https://www.example.com/watch?v=1", "cookies": "sid=1"}))
            .await;
        assert_eq!(video["error"]["code"], "excluded_site", "{video}");
        let stream = core
            .handle_message(json!({"type": "probeStream", "url": "https://cdn.other.net/a.m3u8", "pageUrl": "https://example.com/live", "cookies": "sid=1"}))
            .await;
        assert_eq!(stream["error"]["code"], "excluded_site", "{stream}");
        core.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_download_the_browser_stopped_waiting_for_opens_no_dialog() {
        // #130, #98: the extension let the browser download the file when the app took too
        // long, and the app then showed its dialog anyway: the file was downloaded twice.
        let server = prism_testserver::TestServer::start(Default::default())
            .await
            .unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let core = core_in(tmp.path()).await;
        core.update_settings(&json!({"general": {"showCaptureDialog": true}}))
            .unwrap();
        let url = server.url("/file/late.zip?size=1000");
        let late = core
            .handle_message(
                json!({"type": "download", "url": url, "deadline": crate::model::now_ms() - 1}),
            )
            .await;
        assert_eq!(late["accepted"], false, "{late}");
        assert_eq!(late["reason"], "late");
        assert!(core.0.state.lock().captures.is_empty(), "no dialog");
        let in_time = core
            .handle_message(json!({"type": "download", "url": url, "deadline": crate::model::now_ms() + 60_000}))
            .await;
        assert_eq!(in_time["accepted"], true, "{in_time}");
        // An older extension sends no deadline: as before.
        let old = core
            .handle_message(json!({"type": "download", "url": url}))
            .await;
        assert_eq!(old["accepted"], true, "{old}");
        core.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_name_without_an_extension_gets_the_type_of_the_file() {
        // #121: a .webp the browser named after its address came without an extension.
        let server = prism_testserver::TestServer::start(Default::default())
            .await
            .unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let core = core_in(tmp.path()).await;
        let url = server.url("/file/photo?size=1000&type=image/webp");
        let send = |mime: Option<&str>| {
            let mut msg = json!({"type": "download", "url": url, "filename": "photo"});
            if let Some(m) = mime {
                msg["mime"] = json!(m);
            }
            core.handle_message(msg)
        };
        // Without the dialog: the type the browser saw.
        let reply = send(Some("image/webp")).await;
        let id = reply["downloadId"].as_str().expect("added").to_string();
        assert_eq!(core.item(&id).unwrap().file_name, "photo.webp");
        // In the Download File dialog: the type the server sends, once it answered.
        core.update_settings(&json!({"general": {"showCaptureDialog": true}}))
            .unwrap();
        let reply = send(None).await;
        let id = reply["downloadId"].as_str().expect("shown").to_string();
        let info = tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                let info = core.pending_capture(&id).unwrap();
                if !info.probing {
                    return info;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("the server was not asked");
        assert_eq!(info.probe_error, None);
        assert_eq!(info.file_name, "photo.webp");
        // A name with an extension stays as the browser gave it.
        let reply = core
            .handle_message(json!({"type": "download", "url": url, "filename": "photo.png", "mime": "image/webp"}))
            .await;
        let id = reply["downloadId"].as_str().expect("shown").to_string();
        assert_eq!(core.pending_capture(&id).unwrap().file_name, "photo.png");
        core.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_direct_stream_from_the_page_menu_is_named_after_the_page() {
        let server = prism_testserver::TestServer::start(Default::default())
            .await
            .unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let core = core_in(tmp.path()).await;
        let send = |url: String| {
            core.handle_message(json!({
                "type": "video",
                "pageUrl": "https://example.com/watch/42",
                "title": "Big Buck Bunny",
                "streams": [{"url": url, "kind": "direct", "mime": "video/mp4"}],
            }))
        };
        let cd = "&cd=attachment%3B%20filename%3D%22Bunny%20(2008).mp4%22";
        let mp4 = server.url("/file/1080p.mp4?size=1000&type=video/mp4");
        let webm = server.url("/file/1080p.webm?size=1000&type=video/webm");
        let named = format!("{mp4}{cd}");
        let cases = [
            (&mp4, "Big Buck Bunny.mp4"),
            (&webm, "Big Buck Bunny.webm"),
            (&named, "Bunny (2008).mp4"),
        ];

        // Started without the dialog: the name is settled before it is added.
        for (url, expected) in cases {
            let reply = send(url.clone()).await;
            let id = reply["downloadId"].as_str().expect("added").to_string();
            assert_eq!(core.item(&id).unwrap().file_name, expected, "{url}");
        }

        // The Download File dialog shows the same names once the server answered.
        core.update_settings(&json!({"general": {"showCaptureDialog": true}}))
            .unwrap();
        for (url, expected) in cases {
            let reply = send(url.clone()).await;
            let id = reply["downloadId"].as_str().expect("shown").to_string();
            let info = tokio::time::timeout(Duration::from_secs(20), async {
                loop {
                    let info = core.pending_capture(&id).unwrap();
                    if !info.probing {
                        return info;
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            })
            .await
            .expect("the server was not asked");
            assert_eq!(info.probe_error, None, "{url}");
            assert_eq!(info.file_name, expected, "{url}");
        }

        // A stream added in the Download video window.
        let stream = |url: &str| SniffedStream {
            url: url.into(),
            kind: "direct".into(),
            mime: None,
            size: None,
            label: None,
        };
        let page = Some("https://example.com/watch/42".to_string());
        let title = Some("Big Buck Bunny".to_string());
        let added = core
            .add_stream(stream(&webm), page.clone(), title, StartMode::Later)
            .unwrap();
        assert_eq!(added.file_name, "Big Buck Bunny.webm");
        let untitled = core
            .add_stream(stream(&webm), page, None, StartMode::Later)
            .unwrap();
        assert_eq!(untitled.file_name, "1080p.webm");
        core.shutdown().await;
    }

    // #268: a site without leave sends no cookies and no sign-in headers.
    #[tokio::test]
    async fn browser_session_only_for_the_sites_allowed() {
        let mut msg = json!({
            "type": "download", "url": "https://a.example/f", "cookies": "sid=1",
            "finalUrlCookies": "sid=2",
            "headers": {"Cookie": "sid=1", "authorization": "Bearer x", "Accept": "*/*"},
        });
        drop_session(&mut msg);
        assert_eq!(msg["cookies"], serde_json::Value::Null);
        assert_eq!(msg["finalUrlCookies"], serde_json::Value::Null);
        assert_eq!(msg["headers"], json!({"Accept": "*/*"}));
        let mut list = json!({"headers": [{"name": "COOKIE", "value": "s"}, {"name": "Range", "value": "bytes=0-"}]});
        drop_session(&mut list);
        assert_eq!(
            list["headers"],
            json!([{"name": "Range", "value": "bytes=0-"}])
        );

        let tmp = tempfile::tempdir().unwrap();
        let core = core_in(tmp.path()).await;
        let at = |u: &str| [Some(u.to_string()), None];
        assert!(core.session_allowed(&at("https://any.example/f")));
        core.update_settings(
            &json!({"capture": {"browserSession": "sites", "sessionSites": ["example.com"]}}),
        )
        .unwrap();
        assert!(core.session_allowed(&at("https://cdn.example.com/f")));
        assert!(!core.session_allowed(&at("https://other.org/f")));
        core.update_settings(&json!({"capture": {"browserSession": "off"}}))
            .unwrap();
        assert!(!core.session_allowed(&at("https://cdn.example.com/f")));
        core.shutdown().await;
    }
}
