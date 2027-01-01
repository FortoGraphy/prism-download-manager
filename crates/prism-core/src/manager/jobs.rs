//! Running jobs: the glue between download items and the engines that execute them
//! (`prism-engine` for HTTP/FTP/HLS/DASH, `prism-video` for yt-dlp/ffmpeg, `prism-torrent`).

use super::Core;
use super::capture::NewItem;
use super::places::Waiting;
use crate::events::CoreEvent;
use crate::model::*;
use crate::settings::{self, ConflictAction, HttpVersion, ProxyMode, Settings};
use anyhow::{Context, Result, anyhow};
use futures_util::FutureExt;
use parking_lot::Mutex;
use prism_engine::{
    ConflictPolicy, Credentials, DownloadEvent, DownloadHandle, DownloadRequest, DownloadState,
    EngineConfig, EngineError, ExpectedChecksum, HttpMethod, HttpPreference, MediaKind,
    MediaRequest, ProxyConfig, ResumeState, SegmentStatus, Url, VariantSelection,
};
use prism_video::{
    AudioFormat, Choice, ChoiceKind, Container, OutputOptions, Plan, Probe, RequestContext,
    SponsorBlockMode, Stage, StreamRole, SubtitleFiles, VideoOptions, YtProgress,
};
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};
use tokio_util::sync::CancellationToken;

/// Details window payload.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemDetails {
    pub item: DownloadItem,
    pub segments: Vec<SegmentInfo>,
    pub progress: Option<Progress>,
    pub speed_history: Vec<u64>,
    /// A running torrent's pieces and peers, shown in place of segments and connections.
    pub torrent: Option<TorrentDetails>,
}

/// What the details show for a torrent: it has no segments, its pieces come from many peers at
/// once (#176).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TorrentDetails {
    /// None until the torrent's metadata is in and its data on disk checked.
    pub pieces: Option<prism_torrent::TorrentPieces>,
    /// The connected peers, the ones that sent the most first.
    pub peers: Vec<PeerInfo>,
    /// How many peers the torrent knows of, connected or not.
    pub known: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerInfo {
    pub address: String,
    pub client: Option<String>,
    pub downloaded: u64,
    /// Bytes per second, measured between two reads of the details.
    pub speed: u64,
}

/// Runs of pieces in a torrent's file map.
const PIECE_RUNS: usize = 160;

pub(crate) struct JobOutcome {
    pub id: String,
    /// Which job of the item ended ([`Job::serial`]).
    pub serial: u64,
    pub result: JobResult,
}

pub(crate) enum JobResult {
    Completed {
        path: PathBuf,
        size: u64,
    },
    Paused {
        resume: Option<serde_json::Value>,
    },
    Cancelled,
    Failed {
        error: String,
        resume: Option<serde_json::Value>,
        resumable: Option<bool>,
    },
}

/// A running job (cheap to clone).
#[derive(Clone)]
pub(crate) enum Job {
    Engine(Arc<EngineJob>),
    Video(Arc<VideoJob>),
    Torrent(Arc<TorrentJob>),
}

fn unix_ms(at: std::time::SystemTime) -> i64 {
    let since = at.duration_since(std::time::UNIX_EPOCH);
    since.map_or(0, |d| d.as_millis() as i64)
}

/// A number no other job has: an item started again has a new job while its old one still stops.
fn next_serial() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

pub(crate) struct EngineJob {
    serial: u64,
    handle: DownloadHandle,
    /// Status detail shown in the list ("Retrying in 4 s", "Server allows 4 connections").
    detail: Mutex<Option<String>>,
    /// The server gives the file once, to this request: it can't be stopped and asked again.
    one_request: bool,
}

impl Job {
    pub fn serial(&self) -> u64 {
        match self {
            Job::Engine(j) => j.serial,
            Job::Video(j) => j.serial,
            Job::Torrent(j) => j.serial,
        }
    }

    /// The unfinished file (or a stream's work folder) the job writes, once it has one.
    pub fn part_path(&self) -> Option<PathBuf> {
        match self {
            Job::Engine(j) => j.handle.part_path(),
            Job::Video(_) | Job::Torrent(_) => None,
        }
    }

    pub fn progress(&self, item: &DownloadItem) -> Progress {
        let mut p = self.progress_now(item);
        // Nothing comes: the engine's speed is an average and falls only slowly, and while a file
        // is being put together it stays at what it was.
        if matches!(p.status, Status::Retrying | Status::Processing) {
            p.speed = 0;
            p.eta_secs = None;
        }
        if p.status != Status::Retrying {
            p.next_try_at = None;
        }
        p
    }

    fn progress_now(&self, item: &DownloadItem) -> Progress {
        match self {
            Job::Engine(j) => {
                let s = j.handle.snapshot();
                let status = match s.state {
                    DownloadState::Probing if s.waiting.is_some() => Status::Retrying,
                    DownloadState::Probing => Status::Connecting,
                    DownloadState::Downloading if s.active_connections == 0 && s.downloaded > 0 => {
                        Status::Retrying
                    }
                    DownloadState::Downloading => Status::Downloading,
                    DownloadState::Finalizing | DownloadState::Merging => Status::Processing,
                    _ => Status::Downloading,
                };
                let detail = match s.state {
                    DownloadState::Merging => Some("Remuxing with ffmpeg".to_string()),
                    DownloadState::Finalizing => Some("Finishing".to_string()),
                    _ => j.detail.lock().clone(),
                };
                // Until the server answers, the engine hasn't looked at what is there already.
                let asking = !matches!(
                    s.state,
                    DownloadState::Downloading | DownloadState::Finalizing | DownloadState::Merging
                );
                let downloaded = match s.downloaded {
                    0 if asking && item.resume.is_some() => item.downloaded,
                    n => n,
                };
                Progress {
                    id: item.id.clone(),
                    status,
                    downloaded,
                    size: s.total.or(item.size),
                    speed: s.speed,
                    eta_secs: s.eta.map(|d| d.as_secs()),
                    connections: s.active_connections,
                    detail,
                    next_try_at: s.next_try.map(unix_ms),
                    fraction: None,
                }
            }
            Job::Video(j) => j.progress(item),
            Job::Torrent(j) => j.progress(item),
        }
    }

    /// How long its server has given nothing while the job tries again. `None`: it goes well, or
    /// the job can't be stopped and started again without asking for a new link.
    pub fn waiting(&self) -> Option<Waiting> {
        let one = |s: prism_engine::ProgressSnapshot| {
            Some(Waiting {
                since: s.waiting?,
                connected: s.active_connections > 0,
                sleeps: s.next_try.is_some(),
                runs: s.elapsed,
            })
        };
        match self {
            Job::Engine(j) => one(j.handle.snapshot()).filter(|_| !j.one_request),
            // Each of the streams that aren't here yet.
            Job::Video(j) => {
                let handles = j.handles.lock();
                let open = handles.iter().filter(|h| !h.is_finished());
                let all: Option<Vec<Waiting>> = open.map(|h| one(h.snapshot())).collect();
                all?.into_iter().reduce(|a, b| Waiting {
                    since: a.since.min(b.since),
                    connected: a.connected || b.connected,
                    sleeps: a.sleeps && b.sleeps,
                    runs: a.runs.max(b.runs),
                })
            }
            Job::Torrent(_) => None,
        }
    }

    /// Whether it runs and its server gives something, or hasn't failed to yet. One that has just
    /// given up, or only stops, isn't waiting any more either.
    pub fn goes_on(&self) -> bool {
        let on = |h: &DownloadHandle| {
            let s = h.snapshot();
            s.waiting.is_none() && !s.state.is_terminal()
        };
        !self.stopping()
            && match self {
                Job::Engine(j) => on(&j.handle),
                Job::Video(j) => j.handles.lock().iter().any(on),
                Job::Torrent(_) => true,
            }
    }

    /// Whether it has got nothing so far and can be stopped and started again.
    pub fn is_asking(&self) -> bool {
        let Job::Engine(j) = self else { return false };
        let s = j.handle.snapshot();
        !j.one_request && !self.stopping() && !s.state.is_terminal() && s.downloaded == 0
    }

    pub fn segments(&self) -> Vec<SegmentInfo> {
        match self {
            Job::Engine(j) => j
                .handle
                .snapshot()
                .segments
                .iter()
                .map(segment_info)
                .collect(),
            Job::Video(j) => j.segments(),
            Job::Torrent(_) => Vec::new(),
        }
    }

    /// What it has on the disk so far, of a plain download.
    pub fn resume_state(&self) -> Option<ResumeState> {
        match self {
            Job::Engine(j) => j.handle.resume_state(),
            _ => None,
        }
    }

    /// The running torrent, once it is in the session.
    pub fn torrent_hash(&self) -> Option<String> {
        match self {
            Job::Torrent(j) => j.hash.lock().clone(),
            _ => None,
        }
    }

    pub fn torrent_details(&self, core: &Core) -> Option<TorrentDetails> {
        match self {
            Job::Torrent(j) => j.details(core),
            _ => None,
        }
    }

    pub fn pause(&self) {
        match self {
            Job::Engine(j) => j.handle.request_pause(),
            Job::Video(j) => j.stop(StopKind::Pause),
            Job::Torrent(j) => j.stop(StopKind::Pause),
        }
    }

    /// Whether it was told to stop, and only ends what it was doing.
    pub fn stopping(&self) -> bool {
        match self {
            Job::Engine(j) => j.handle.is_stopping(),
            Job::Video(j) => j.cancel.is_cancelled(),
            Job::Torrent(j) => j.stop.is_cancelled(),
        }
    }

    /// The whole file in its place, when the job has just ended with it. After [`Self::cancel`]
    /// with the files: `None` means that the job itself leaves none behind.
    pub fn finished_file(&self) -> Option<PathBuf> {
        match self {
            Job::Engine(j) => {
                let s = j.handle.snapshot();
                (s.state == DownloadState::Completed).then_some(s.path)?
            }
            Job::Video(j) => j.made.lock().clone(),
            Job::Torrent(_) => None,
        }
    }

    pub fn cancel(&self, delete_files: bool) {
        match self {
            Job::Engine(j) => j.handle.cancel(delete_files),
            Job::Video(j) => j.stop(if delete_files {
                StopKind::CancelDelete
            } else {
                StopKind::Cancel
            }),
            Job::Torrent(j) => j.stop(StopKind::Cancel),
        }
    }

    pub fn set_speed_limit(&self, bps: u64) {
        match self {
            Job::Engine(j) => j.handle.set_speed_limit(bps),
            Job::Video(j) => {
                for h in j.handles.lock().iter() {
                    h.set_speed_limit(bps);
                }
            }
            Job::Torrent(_) => {}
        }
    }

    pub fn set_connections(&self, n: u8) {
        match self {
            Job::Engine(j) => j.handle.set_connections(n),
            Job::Video(j) => {
                for h in j.handles.lock().iter() {
                    h.set_connections(n);
                }
            }
            Job::Torrent(_) => {}
        }
    }

    pub fn change_url(&self, url: Url) {
        if let Job::Engine(j) = self {
            let handle = j.handle.clone();
            tokio::spawn(async move {
                if let Err(e) = handle.change_url(url).await {
                    tracing::warn!("change url: {}", e.user_message());
                }
            });
        }
    }

    /// Durable resume state (flushes and fsyncs data first).
    pub async fn checkpoint(&self) -> Option<serde_json::Value> {
        match self {
            Job::Engine(j) => j
                .handle
                .checkpoint()
                .await
                .and_then(|s| serde_json::to_value(s).ok()),
            Job::Video(j) => j.checkpoint().await,
            Job::Torrent(_) => None,
        }
    }
}

fn segment_info(s: &prism_engine::SegmentView) -> SegmentInfo {
    SegmentInfo {
        start: s.start,
        pos: s.pos,
        end: s.end,
        speed: s.speed,
        state: match s.status {
            SegmentStatus::Active => "active",
            SegmentStatus::Idle => "idle",
            SegmentStatus::Done => "done",
            SegmentStatus::Retrying => "retrying",
            SegmentStatus::Failed => "failed",
        }
        .into(),
    }
}

/// Segment layout of a paused item, from its stored resume state.
pub(crate) fn stored_segments(item: &DownloadItem) -> Vec<SegmentInfo> {
    let Some(state) = item
        .resume
        .as_ref()
        .and_then(|v| serde_json::from_value::<ResumeState>(v.clone()).ok())
    else {
        return Vec::new();
    };
    state
        .segments
        .iter()
        .map(|s| SegmentInfo {
            start: s.start,
            pos: s.pos,
            end: s.end,
            speed: 0,
            state: if s.pos >= s.end { "done" } else { "idle" }.into(),
        })
        .collect()
}

// ----- configuration mapping ----------------------------------------------------------------

pub(crate) fn proxy_config(s: &Settings) -> ProxyConfig {
    let p = &s.proxy;
    let creds = |v: &str| (!v.is_empty()).then(|| v.to_string());
    let with_scheme = |addr: &str, scheme: &str| {
        if addr.contains("://") {
            addr.to_string()
        } else {
            format!("{scheme}://{addr}")
        }
    };
    match p.mode {
        ProxyMode::None => ProxyConfig::None,
        ProxyMode::System => ProxyConfig::System,
        ProxyMode::Http if !p.address.trim().is_empty() => ProxyConfig::Http {
            url: with_scheme(p.address.trim(), "http"),
            username: creds(&p.username),
            password: creds(&p.password),
        },
        ProxyMode::Socks5 if !p.address.trim().is_empty() => ProxyConfig::Socks5 {
            url: with_scheme(p.address.trim(), "socks5h"),
            username: creds(&p.username),
            password: creds(&p.password),
        },
        _ => ProxyConfig::System,
    }
}

/// The proxy for a request to `url`: none for a host on the bypass list (#262), or one that isn't
/// among the only sites that use it (#486). The system proxy keeps its own exceptions.
pub(crate) fn proxy_for(s: &Settings, url: &Url) -> ProxyConfig {
    match proxy_config(s) {
        ProxyConfig::Http { .. } | ProxyConfig::Socks5 { .. }
            if url
                .host_str()
                .is_some_and(|h| prism_video::skips_proxy(h, &s.proxy.bypass, s.proxy.only())) =>
        {
            ProxyConfig::None
        }
        p => p,
    }
}

/// [`proxy_for`] for a file linked from `page` (its referer, or the page of a video): "Only listed
/// sites" goes by the page too. A site's files often come from servers with other names
/// (googlevideo.com for YouTube), some under addresses that work only from where the page was read.
pub(crate) fn proxy_for_linked(s: &Settings, url: &Url, page: Option<&str>) -> ProxyConfig {
    let only = s.proxy.only();
    let listed = page
        .and_then(|p| Url::parse(p).ok())
        .and_then(|p| Some(!prism_video::skips_proxy(p.host_str()?, &[], only)))
        .unwrap_or(false);
    match proxy_config(s) {
        p @ (ProxyConfig::Http { .. } | ProxyConfig::Socks5 { .. })
            if listed
                && url
                    .host_str()
                    .is_some_and(|h| !prism_video::proxy_bypassed(h, &s.proxy.bypass)) =>
        {
            p
        }
        _ => proxy_for(s, url),
    }
}

/// An HTTP or SOCKS5 proxy set in Settings › Proxy for a request to `url`, as one URL (#381:
/// the updater). The system proxy, no proxy and bypassed hosts give `None`.
pub(crate) fn explicit_proxy_url(s: &Settings, url: &Url) -> Option<String> {
    match proxy_for(s, url) {
        ProxyConfig::Http { .. } | ProxyConfig::Socks5 { .. } => proxy_url(s),
        _ => None,
    }
}

/// The proxy for the torrent session's connections to peers (#363): a SOCKS5 proxy when
/// Settings › Proxy says so, as the `socks5://` URL librqbit takes.
pub(crate) fn torrent_proxy_url(s: &Settings) -> Option<String> {
    if !s.proxy.torrents || !matches!(proxy_config(s), ProxyConfig::Socks5 { .. }) {
        return None;
    }
    let mut url = Url::parse(&proxy_url(s)?).ok()?;
    if url.scheme() == "socks5h" {
        url.set_scheme("socks5").ok()?;
    }
    (url.scheme() == "socks5" && url.host_str().is_some() && url.port().is_some())
        .then(|| url.to_string())
}

/// The proxy as one URL, for yt-dlp and the tool downloads: its user name and password go
/// inside, percent-encoded (#262: SOCKS5 with a password failed for videos without them).
fn proxy_url(s: &Settings) -> Option<String> {
    let (url, username, password) = match proxy_config(s) {
        ProxyConfig::Http {
            url,
            username,
            password,
        }
        | ProxyConfig::Socks5 {
            url,
            username,
            password,
        } => (url, username, password),
        _ => return None,
    };
    let Some(user) = username else {
        return Some(url);
    };
    let Ok(mut parsed) = Url::parse(&url) else {
        return Some(url);
    };
    if parsed.set_username(&user).is_err()
        || parsed
            .set_password(Some(password.as_deref().unwrap_or("")))
            .is_err()
    {
        return Some(url);
    }
    // `Url` adds a "/" path to http URLs; yt-dlp takes the proxy either way.
    Some(parsed.to_string())
}

/// Bytes of its disk a phone's downloads leave free: the system and the other apps live on it
/// too, and Android stops working properly well before the last byte.
pub(crate) const PHONE_RESERVE: u64 = 200 << 20;
/// How long received data may wait there for the thread that writes it: as long as it does anyway
/// before a piece that nothing follows is written.
const PHONE_WRITER_REST: Duration = Duration::from_millis(200);

pub(crate) fn engine_config(s: &Settings) -> EngineConfig {
    let user_agent = if s.connection.user_agent.trim().is_empty() {
        crate::DEFAULT_USER_AGENT.to_string()
    } else {
        s.connection.user_agent.clone()
    };
    EngineConfig {
        user_agent,
        max_connections_cap: s.downloads.max_connections.clamp(1, 32),
        default_connections: s.downloads.default_connections.clamp(1, 32),
        connect_timeout: Duration::from_secs(s.connection.connect_timeout_secs.max(3)),
        read_timeout: Duration::from_secs(s.connection.read_timeout_secs.max(5)),
        max_retries: s.downloads.max_retries.max(1),
        default_proxy: proxy_config(s),
        max_connections_per_host: (s.connection.max_connections_per_host > 0)
            .then(|| s.connection.max_connections_per_host.min(u16::MAX as u32) as u16),
        ffmpeg_path: (!s.video.ffmpeg_path.trim().is_empty())
            .then(|| PathBuf::from(s.video.ffmpeg_path.trim())),
        ..EngineConfig::default()
    }
}

pub(crate) fn video_options(s: &Settings) -> VideoOptions {
    let path = |p: &str| (!p.trim().is_empty()).then(|| PathBuf::from(p.trim()));
    VideoOptions {
        ytdlp_path: path(&s.video.ytdlp_path),
        ffmpeg_path: path(&s.video.ffmpeg_path),
        cookies_from_browser: (!s.video.cookies_from_browser.is_empty())
            .then(|| s.video.cookies_from_browser.clone()),
        proxy: proxy_url(s),
        proxy_bypass: s.proxy.bypass.clone(),
        proxy_only: s.proxy.only().to_vec(),
        preferred_codec: (!s.video.preferred_codec.is_empty())
            .then(|| s.video.preferred_codec.clone()),
        ..VideoOptions::default()
    }
}

pub(crate) fn http_preference(s: &Settings) -> HttpPreference {
    match s.connection.http_version {
        HttpVersion::Http1 => HttpPreference::Http1Only,
        HttpVersion::Auto => HttpPreference::Auto,
        HttpVersion::Http3 => HttpPreference::Http3Experimental,
    }
}

fn parse_checksum(s: &str) -> Option<ExpectedChecksum> {
    let (algo, hex) = s.split_once(':').unwrap_or_else(|| {
        // Bare hex: infer the algorithm from its length.
        match s.trim().len() {
            32 => ("md5", s),
            40 => ("sha1", s),
            _ => ("sha256", s),
        }
    });
    let algo = match algo.trim().to_ascii_lowercase().as_str() {
        "md5" => prism_engine::ChecksumAlgo::Md5,
        "sha1" | "sha-1" => prism_engine::ChecksumAlgo::Sha1,
        "sha256" | "sha-256" => prism_engine::ChecksumAlgo::Sha256,
        _ => return None,
    };
    let hex = hex.trim().to_ascii_lowercase();
    (!hex.is_empty() && hex.chars().all(|c| c.is_ascii_hexdigit()))
        .then_some(ExpectedChecksum { algo, hex })
}

/// Serialized `DownloadRequest` for a new item (destination is filled in at start).
pub(crate) fn request_json(n: &NewItem, _settings: &Settings) -> serde_json::Value {
    let Ok(url) = Url::parse(n.url.trim()) else {
        return serde_json::json!({"url": n.url});
    };
    let mut req = DownloadRequest::new(url, n.save_dir.clone().unwrap_or_default());
    req.mirrors = n
        .mirrors
        .iter()
        .filter_map(|m| Url::parse(m).ok())
        .collect();
    if n.method
        .as_deref()
        .is_some_and(|m| m.eq_ignore_ascii_case("POST"))
    {
        req.method = prism_engine::HttpMethod::Post;
        req.body = n.post_data.clone();
    }
    req.headers = n
        .headers
        .iter()
        .filter(|(k, _)| {
            // The engine manages these itself.
            !matches!(
                k.to_ascii_lowercase().as_str(),
                "range"
                    | "if-range"
                    | "host"
                    | "content-length"
                    | "accept-encoding"
                    | "connection"
                    | "cookie"
                    | "referer"
                    | "user-agent"
            )
        })
        .cloned()
        .collect();
    req.cookies = n.cookies.clone().filter(|c| !c.is_empty());
    req.referer = n.referer.clone();
    req.user_agent = n.user_agent.clone();
    if let Some(user) = n.username.clone().filter(|u| !u.is_empty()) {
        req.auth = Some(Credentials {
            username: user,
            password: n.password.clone().unwrap_or_default(),
            scheme: Default::default(),
        });
    }
    req.destination.file_name = n.file_name.clone();
    req.destination.untyped = n.untyped;
    req.destination.conflict = match n.conflict {
        Some(ConflictAction::Overwrite) => ConflictPolicy::Overwrite,
        _ => ConflictPolicy::Rename,
    };
    req.checksum = n.checksum.as_deref().and_then(parse_checksum);
    serde_json::to_value(&req).unwrap_or_default()
}

pub(crate) fn set_request_url(item: &mut DownloadItem, url: &str) {
    if let Some(req) = item.request.as_mut().and_then(|r| r.as_object_mut()) {
        req.insert("url".into(), serde_json::json!(url));
    }
    if let (Some(state), Ok(u)) = (item.resume.take(), Url::parse(url)) {
        item.resume = serde_json::from_value::<ResumeState>(state)
            .ok()
            .map(|s| s.with_url(u))
            .and_then(|s| serde_json::to_value(s).ok());
    }
}

/// A name the user has given. Without it a download that hasn't started yet takes the server's,
/// and one that goes on ends under the name it had when it stopped.
pub(crate) fn set_request_name(item: &mut DownloadItem) {
    let name = item.file_name.clone();
    if let Some(to) = item.resume.as_mut().and_then(|r| r.get_mut("final_path"))
        && let Some(path) = to.as_str().map(|p| Path::new(p).with_file_name(&name))
    {
        *to = serde_json::json!(path);
    }
    if let Some(to) = item
        .request
        .as_mut()
        .and_then(|r| r.get_mut("destination"))
        .and_then(|d| d.as_object_mut())
    {
        to.insert("file_name".into(), serde_json::json!(name));
        // One with an extension people know is meant as it is.
        if !crate::categories::says_nothing(&name) {
            to.remove("untyped");
        }
    }
}

/// See [`prism_engine::Destination::untyped`].
pub(crate) fn set_untyped(item: &mut DownloadItem) {
    if let Some(to) = (item.request.as_mut())
        .and_then(|r| r.get_mut("destination"))
        .and_then(|d| d.as_object_mut())
    {
        to.insert("untyped".into(), serde_json::json!(true));
    }
}

pub(crate) fn set_request_auth(item: &mut DownloadItem, username: String, password: String) {
    if let Some(req) = item.request.as_mut().and_then(|r| r.as_object_mut()) {
        let auth = if username.is_empty() {
            serde_json::Value::Null
        } else {
            serde_json::json!({"username": username, "password": password})
        };
        req.insert("auth".into(), auth);
    }
}

/// Where a torrent item's torrent comes from: the magnet or `.torrent` it was added with.
pub(crate) fn torrent_source(item: &DownloadItem) -> Result<prism_torrent::TorrentSource> {
    let spec = item.request.as_ref();
    match spec.and_then(|s| s.get("source")).filter(|s| !s.is_null()) {
        Some(s) => serde_json::from_value(s.clone()).context("unreadable torrent source"),
        // A link to a .torrent file added as a download had no torrent of its own (#20): the
        // torrent engine reads it from the link.
        None if super::capture::is_torrent_link(&item.url) => Ok(
            prism_torrent::TorrentSource::Url(item.url.trim().to_string()),
        ),
        None => anyhow::bail!("missing torrent source"),
    }
}

/// The files a torrent item downloads (indexes), when not all of them.
pub(crate) fn only_files(spec: &serde_json::Value) -> Option<Vec<usize>> {
    spec.get("onlyFiles")
        .cloned()
        .and_then(|v| serde_json::from_value(v).ok())
}

pub(crate) fn torrent_hash(item: &DownloadItem) -> Option<String> {
    item.request
        .as_ref()?
        .get("infoHash")?
        .as_str()
        .map(String::from)
}

/// Whether the torrent has ever been in the session. Until then nothing on the disk is its own,
/// also where files have its names.
pub(crate) fn torrent_began(item: &DownloadItem) -> bool {
    let noted = |key| item.request.as_ref().is_some_and(|r| r.get(key).is_some());
    item.status == Status::Completed || item.downloaded > 0 || noted("flat") || noted("infoHash")
}

/// The files (indexes) Prism made for a torrent without being asked for them: the session
/// creates every file of a torrent. They go once the torrent is finished.
pub(crate) fn placeholder_files(item: &DownloadItem) -> Vec<usize> {
    item.request
        .as_ref()
        .and_then(|r| r.get("placeholders"))
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default()
}

/// Whether the torrent's files go straight into its save folder (#487), as decided when it was
/// first added ([`Core::place_torrent`]).
pub(crate) fn torrent_flat(item: &DownloadItem) -> bool {
    item.request
        .as_ref()
        .and_then(|r| r.get("flat"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

/// The files of a torrent item that are on the disk because of it: those picked, and those the
/// session made next to them. `None` = all of the torrent's.
pub(crate) fn torrent_own_files(item: &DownloadItem) -> Option<Vec<usize>> {
    let mut files = item.request.as_ref().and_then(only_files)?;
    // Picked once, but no longer: what it has of them stays until the download is deleted.
    let had = item.request.as_ref().and_then(|r| r.get("hadFiles"));
    files.extend(
        had.and_then(|v| serde_json::from_value::<Vec<usize>>(v.clone()).ok())
            .unwrap_or_default(),
    );
    // Those are gone once it is finished; a file with such a name came later.
    if item.status != Status::Completed {
        files.extend(placeholder_files(item));
    }
    Some(files)
}

/// Where those files are; `None` when the torrent's files aren't known.
pub(crate) fn torrent_item_files(item: &DownloadItem) -> Option<Vec<PathBuf>> {
    let meta = torrent_layout(item)?;
    let (mine, flat) = (torrent_own_files(item), torrent_flat(item));
    let files = meta.files.iter();
    Some(
        files
            .filter(|f| mine.as_ref().is_none_or(|m| m.contains(&f.index)))
            .filter_map(|f| prism_torrent::file_path(&item.save_dir, &meta, f, flat))
            .collect(),
    )
}

/// The error of a torrent that would write over somebody else's file, as a download says it.
pub(crate) fn name_taken(path: &Path) -> String {
    let path = path.to_path_buf();
    prism_engine::EngineError::FileExists { path }.user_message()
}

/// Before a torrent goes into the session: notes which of its files the session makes without
/// being asked for them, and what they are called.
pub(crate) fn note_torrent_files(
    core: &Core,
    item: &DownloadItem,
    source: &prism_torrent::TorrentSource,
    meta: &prism_torrent::TorrentMeta,
    only: Option<&[usize]>,
    flat: bool,
) {
    let mut made = placeholder_files(item);
    if let Some(only) = only {
        made.extend(prism_torrent::unpicked_new_files(
            &item.save_dir,
            meta,
            only,
            flat,
        ));
        made.sort_unstable();
        made.dedup();
    }
    core.with_item(&item.id, |i| {
        if let Some(obj) = i.request.as_mut().and_then(|r| r.as_object_mut()) {
            if !made.is_empty() {
                obj.insert("placeholders".into(), serde_json::json!(made));
            }
            if matches!(source, prism_torrent::TorrentSource::Url(_)) {
                obj.insert("layout".into(), serde_json::json!(meta));
            }
        }
    });
}

/// Bytes of the disk the torrent's picked files still take. A file made for it is as long as it
/// will be, but on phones and Linux it takes only the space of what was written to it.
pub(crate) fn torrent_space_needed(
    item: &DownloadItem,
    meta: &prism_torrent::TorrentMeta,
    only: Option<&[usize]>,
) -> u64 {
    let (dir, flat) = (&item.save_dir, torrent_flat(item));
    let taken = |f: &prism_torrent::TorrentFile| {
        let path = prism_torrent::file_path(dir, meta, f, flat)?;
        let m = std::fs::metadata(path).ok()?;
        #[cfg(unix)]
        let on_disk = {
            use std::os::unix::fs::MetadataExt;
            m.blocks() * 512
        };
        #[cfg(not(unix))]
        let on_disk = m.len();
        Some(on_disk.min(f.size))
    };
    meta.files
        .iter()
        .filter(|f| only.is_none_or(|o| o.contains(&f.index)))
        .map(|f| f.size - taken(f).unwrap_or(0))
        // The sizes come from the torrent and may be nonsense.
        .fold(0, u64::saturating_add)
        // Some mounted drives say that no file takes any space.
        .min(match item.size {
            Some(size) if item.downloaded > 0 => size.saturating_sub(item.downloaded),
            _ => u64::MAX,
        })
}

/// What a torrent item's files are called, also when the session doesn't have the torrent (any
/// more): from its `.torrent` file, else (a magnet link, a link to a `.torrent`) as noted when
/// it was added.
pub(crate) fn torrent_layout(item: &DownloadItem) -> Option<prism_torrent::TorrentMeta> {
    if let Some(v) = item.request.as_ref().and_then(|r| r.get("layout")) {
        return serde_json::from_value(v.clone()).ok();
    }
    torrent_source(item).ok()?.file_layout()
}

pub(crate) fn video_temp_dir(item: &DownloadItem) -> PathBuf {
    item.save_dir
        .join(format!(".prism-{}", &item.id[..item.id.len().min(12)]))
}

/// yt-dlp puts its pieces and the cover next to the video. A phone ends apps without a word, and
/// then they stayed in the user's folder for good; in the video's work folder they go away with
/// it, and until then yt-dlp goes on from them.
fn keep_pieces_in(job: &mut prism_video::YtDlpJob, folder: &Path) {
    if job.section.is_none() {
        let temp = format!("temp:{}", folder.to_string_lossy());
        job.args.extend(["-P".into(), temp]);
    }
}

/// Whether yt-dlp has begun a video in this work folder.
fn has_ytdlp_pieces(folder: &Path) -> bool {
    std::fs::read_dir(folder).is_ok_and(|all| {
        all.flatten().any(|f| {
            let name = f.file_name().to_string_lossy().into_owned();
            // "Name.f134.mp4.part" and, of a stream in pieces, "Name.f134.mp4.part-Frag12.part".
            name.ends_with(".part") || name.ends_with(".ytdl")
        })
    })
}

/// Removes a video's work folder. Windows can hold a file in it for a moment after its stream
/// is done (an antivirus scan, the search indexer), and a folder that stays shows up next to the
/// video (#108): a few tries before giving up.
async fn remove_temp_dir(dir: &Path) {
    for attempt in 1..=5u64 {
        match tokio::fs::remove_dir_all(dir).await {
            Ok(()) => return,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
            Err(e) if attempt == 5 => {
                tracing::warn!("couldn't remove {}: {e}", dir.display());
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(250 * attempt)).await,
        }
    }
}

pub(crate) fn choice_is_audio(choice: &serde_json::Value) -> bool {
    choice.get("kind").and_then(|k| k.as_str()) == Some("audio")
}

/// Extension of the final file for a video choice.
pub(crate) fn video_ext(
    choice: &serde_json::Value,
    options: &serde_json::Value,
    settings: &Settings,
) -> String {
    if choice_is_audio(choice) {
        let fmt = choice
            .get("audioFormat")
            .and_then(|v| v.as_str())
            .or_else(|| options.get("audioFormat").and_then(|v| v.as_str()))
            .unwrap_or(&settings.video.audio_format);
        return fmt.to_string();
    }
    options
        .get("container")
        .and_then(|v| v.as_str())
        .or_else(|| choice.get("container").and_then(|v| v.as_str()))
        .unwrap_or(&settings.video.container)
        .to_string()
}

// ----- probing ------------------------------------------------------------------------------

#[derive(Clone)]
pub(crate) struct ProbeResult {
    pub final_url: String,
    pub file_name: String,
    pub size: Option<u64>,
    pub mime: Option<String>,
    pub resumable: bool,
}

pub(crate) struct ProbeFailure {
    pub message: String,
    pub needs_auth: bool,
    /// The site lets only a browser download it (a bot check, or a web page instead of the file).
    pub browser_only: bool,
    /// The server has nothing at this address (404, 410).
    pub not_found: bool,
    /// Nothing came back in time.
    pub no_answer: bool,
}

/// The request a capture's link is tried with (and its "What's inside" read): the link's own
/// headers, cookies, referer, user agent and credentials, with the proxy and HTTP version from
/// the settings. `None` for an address that isn't one.
pub(crate) fn capture_request(n: &NewItem, settings: &Settings) -> Option<DownloadRequest> {
    let mut req: DownloadRequest = serde_json::from_value(request_json(n, settings)).ok()?;
    req.proxy = Some(proxy_for_linked(settings, &req.url, req.referer.as_deref()));
    req.http = http_preference(settings);
    crate::huggingface::authorize(&mut req, settings);
    Some(req)
}

pub(crate) async fn probe(
    core: &Core,
    n: &NewItem,
    settings: &Settings,
) -> std::result::Result<ProbeResult, ProbeFailure> {
    open(core, n, settings).await.map(|(found, _)| found)
}

/// [`probe`] with the server's answer, for a download that begins at once.
pub(crate) async fn open(
    core: &Core,
    n: &NewItem,
    settings: &Settings,
) -> std::result::Result<(ProbeResult, Option<prism_engine::OpenAnswer>), ProbeFailure> {
    let mut req = capture_request(n, settings).ok_or_else(|| ProbeFailure {
        message: "Invalid address".into(),
        needs_auth: false,
        browser_only: false,
        not_found: false,
        no_answer: false,
    })?;
    req.expect_file = n
        .file_name
        .as_deref()
        .is_some_and(crate::categories::is_binary_file_name);
    match tokio::time::timeout(Duration::from_secs(20), core.0.engine.open(&req)).await {
        Ok(Ok((p, answer))) => Ok((
            ProbeResult {
                final_url: p.final_url.to_string(),
                file_name: p.file_name,
                size: p.size,
                mime: p.mime,
                resumable: p.resumable,
            },
            answer,
        )),
        Ok(Err(e)) => Err(ProbeFailure {
            needs_auth: matches!(e, EngineError::AuthRequired),
            // A 403 for a link the browser just downloaded means the server lets only the browser
            // in (a bot check by browser fingerprint, like Cloudflare's on softpedia.com).
            browser_only: matches!(
                e,
                EngineError::BrowserCheck
                    | EngineError::WebPage
                    | EngineError::Http { status: 403 }
            ),
            not_found: matches!(e, EngineError::Http { status: 404 | 410 }),
            no_answer: matches!(e, EngineError::Timeout),
            message: e.user_message(),
        }),
        Err(_) => Err(ProbeFailure {
            message: "The server did not answer in time".into(),
            needs_auth: false,
            browser_only: false,
            not_found: false,
            no_answer: true,
        }),
    }
}

/// Reads a stream's manifest: whether it is there, and the quality `variant` takes of it.
pub(crate) async fn probe_stream(
    n: &NewItem,
    kind: ItemKind,
    variant: VariantSelection,
    settings: &Settings,
) -> std::result::Result<(ProbeResult, Option<String>), ProbeFailure> {
    let failure = |message: String| ProbeFailure {
        message,
        needs_auth: false,
        browser_only: false,
        not_found: false,
    };
    let req = capture_request(n, settings).ok_or_else(|| failure("Invalid address".into()))?;
    let ask = prism_engine::VariantProbeRequest {
        url: req.url.clone(),
        kind: match kind {
            ItemKind::Dash => MediaKind::Dash,
            _ => MediaKind::Hls,
        },
        headers: req.headers,
        cookies: req.cookies,
        referer: req.referer,
        user_agent: req.user_agent,
        proxy: req.proxy,
    };
    let cfg = engine_config(settings);
    let list = prism_engine::list_variants(&cfg, &ask);
    let list = tokio::time::timeout(Duration::from_secs(20), list)
        .await
        .map_err(|_| failure("The server did not answer in time".into()))?
        .map_err(|e| failure(e.user_message()))?;
    let quality = prism_engine::chosen_variant(&list, variant)
        .and_then(|v| v.height)
        .map(|h| format!("{h}p"));
    let found = ProbeResult {
        final_url: req.url.to_string(),
        file_name: String::new(),
        size: None,
        mime: None,
        resumable: true,
    };
    Ok((found, quality))
}

// ----- spawning -----------------------------------------------------------------------------

/// What a download that hit a bug says.
pub(super) const CRASHED: &str = "Internal error: the download crashed.";

/// A job's work, to its end. When it panics (a bug met by odd data) it ends with an error like
/// any other: otherwise the download would be running forever, and nobody could stop it.
async fn caught<T>(work: impl Future<Output = Result<T>>) -> Result<T> {
    let ended = std::panic::AssertUnwindSafe(work).catch_unwind().await;
    ended.unwrap_or_else(|_| Err(anyhow!(CRASHED)))
}

pub(crate) fn spawn(core: &Core, item: &DownloadItem) -> Result<Job> {
    match item.kind {
        ItemKind::Http | ItemKind::Ftp => spawn_engine(core, item, false),
        ItemKind::Hls | ItemKind::Dash => spawn_engine(core, item, true),
        ItemKind::Video => Ok(VideoJob::spawn(core, item)),
        ItemKind::Torrent => Ok(TorrentJob::spawn(core, item)),
        ItemKind::Received => Err(anyhow!("A received file has nothing to download")),
    }
}

fn limiters_for(core: &Core, item: &DownloadItem) -> Vec<Arc<prism_engine::RateLimiter>> {
    item.queue_id
        .as_deref()
        .map(|q| vec![core.queue_limiter(q)])
        .unwrap_or_default()
}

pub(crate) fn build_request(item: &DownloadItem, settings: &Settings) -> Result<DownloadRequest> {
    let value = item
        .request
        .clone()
        .ok_or_else(|| anyhow!("missing request"))?;
    let mut req: DownloadRequest =
        serde_json::from_value(value).context("invalid stored request")?;
    req.destination.dir = item.save_dir.clone();
    // The file name is fixed once known (dialog, probe, or a previous run).
    if !item.file_name.is_empty()
        && (req.destination.file_name.is_some() || item.downloaded > 0 || item.final_url.is_some())
    {
        req.destination.file_name = Some(item.file_name.clone());
    }
    // The server has answered already, so it has its extension.
    req.destination.untyped &= item.final_url.is_none() && item.downloaded == 0;
    if super::replace::is_again(item) {
        // Only this one file, whatever name the server says now.
        req.destination.file_name = Some(item.file_name.clone());
        req.destination.conflict = ConflictPolicy::Overwrite;
    }
    req.expect_file = crate::categories::is_binary_file_name(&item.file_name);
    req.connections = item.connections.max(1);
    req.speed_limit = item.speed_limit;
    req.proxy = Some(proxy_for_linked(settings, &req.url, req.referer.as_deref()));
    req.http = http_preference(settings);
    req.max_retries = Some(settings.downloads.max_retries);
    req.use_server_timestamp = settings.downloads.use_server_timestamp;
    req.mark_of_the_web = settings.downloads.mark_of_the_web;
    if let Some(c) = item.checksum.as_deref().and_then(parse_checksum) {
        req.checksum = Some(c);
    }
    if !settings.downloads.verify_checksums {
        req.checksum = None;
    }
    // Gated and private Hugging Face models: the token is added now, not stored with the item.
    crate::huggingface::authorize(&mut req, settings);
    if req.user_agent.is_none() && !settings.connection.user_agent.is_empty() {
        req.user_agent = Some(settings.connection.user_agent.clone());
    }
    Ok(req)
}

/// Whether the server can be asked how big a download is without doing anything else to it: a plain
/// file whose link doesn't end with the first question.
pub(crate) fn may_ask_for_size(item: &DownloadItem) -> bool {
    let Ok(url) = Url::parse(item.url.trim()) else {
        return false;
    };
    let posts = item
        .request
        .as_ref()
        .and_then(|r| serde_json::from_value::<HttpMethod>(r.get("method")?.clone()).ok())
        .is_some_and(|m| m != HttpMethod::Get);
    matches!(item.kind, ItemKind::Http | ItemKind::Ftp)
        && !posts
        && !super::capture::is_torrent_link(&item.url)
        && !prism_engine::one_request_only(&url)
}

/// Whether a download has to start over: its unfinished file isn't there, or isn't the one its
/// state is about. One that only can't be read now (a missing permission) may still be fine.
fn data_is_gone(state: &ResumeState) -> bool {
    match state.verify_against_disk() {
        Ok(()) | Err(EngineError::Io { .. }) => false,
        Err(_) => true,
    }
}

fn spawn_engine(core: &Core, item: &DownloadItem, media: bool) -> Result<Job> {
    let settings = core.settings();
    let req = build_request(item, &settings)?;
    std::fs::create_dir_all(&item.save_dir)
        .with_context(|| format!("create {}", item.save_dir.display()))?;
    let resume = item
        .resume
        .clone()
        .and_then(|v| serde_json::from_value::<ResumeState>(v).ok());
    if resume.as_ref().is_some_and(data_is_gone) {
        core.forget_resume(&item.id);
    }
    let limiters = limiters_for(core, item);
    let one_request = req.method != HttpMethod::Get || prism_engine::one_request_only(&req.url);
    let handle = if media {
        let mut m = MediaRequest::new(req.url.clone(), req.destination.dir.clone());
        m.kind = if item.kind == ItemKind::Dash {
            MediaKind::Dash
        } else {
            MediaKind::Hls
        };
        m.headers = req.headers;
        m.cookies = req.cookies;
        m.referer = req.referer;
        m.user_agent = req.user_agent;
        m.proxy = req.proxy;
        m.destination = req.destination;
        m.connections = req.connections;
        m.speed_limit = req.speed_limit;
        m.max_retries = req.max_retries;
        // The quality picked from the page menu (`NewItem::variant`), stored next to the
        // request: `DownloadRequest` has no such field.
        if let Some(sel) = item
            .request
            .as_ref()
            .and_then(|r| r.get("variant"))
            .and_then(|v| serde_json::from_value::<VariantSelection>(v.clone()).ok())
        {
            m.variant = sel;
        }
        let core = core.clone();
        let engine = core.0.engine.clone();
        // Asked for only when the sound is in a track of its own and there's no ffmpeg (#447).
        let find = Box::pin(async move {
            if let Err(e) = core.ensure_ffmpeg().await {
                tracing::warn!("the sound stays in a file of its own, without ffmpeg: {e:#}");
                return None;
            }
            core.sync_ffmpeg_path().await;
            core.0.ffmpeg_path.lock().clone()
        });
        engine.start_media_with(m, resume, limiters, Some(find))
    } else {
        let answer = core.take_answer(&item.id);
        core.0.engine.start_opened(req, resume, limiters, answer)
    };
    let serial = next_serial();
    let job = Arc::new(EngineJob {
        serial,
        handle: handle.clone(),
        detail: Mutex::new(None),
        one_request,
    });

    // Event listener: keep the item in sync with what the engine learns.
    let mut events = handle.events();
    let core2 = core.clone();
    let id = item.id.clone();
    let job2 = job.clone();
    tokio::spawn(async move {
        while let Ok(ev) = events.recv().await {
            match ev {
                DownloadEvent::Probed(p) => {
                    core2.with_item(&id, |i| {
                        i.final_url = Some(p.final_url.to_string());
                        i.size = p.size.or(i.size);
                        i.resumable = Some(p.resumable);
                    });
                }
                DownloadEvent::Retrying { reason, delay, .. } => {
                    *job2.detail.lock() = Some(format!(
                        "{reason} — retrying in {} s",
                        delay.as_secs().max(1)
                    ));
                }
                DownloadEvent::ServerLimitDetected { connections } => {
                    *job2.detail.lock() = Some(format!("Server allows {connections} connections"));
                }
                DownloadEvent::LinkExpired => {
                    *job2.detail.lock() = Some("Link expired — use Refresh address".into());
                }
                DownloadEvent::StateChanged {
                    state: DownloadState::Downloading,
                } => {
                    *job2.detail.lock() = None;
                    // Its file is made: from now on a kill must not lose it.
                    core2.note_file(&id, &job2.handle);
                    core2.0.wake.checkpoint.notify_one();
                }
                _ => {}
            }
        }
    });

    // Outcome reporter.
    let core3 = core.clone();
    let id = item.id.clone();
    tokio::spawn(async move {
        let result = handle.wait().await;
        // Learn the real file name (Content-Disposition) before reporting.
        if let Some(name) = handle.snapshot().file_name {
            core3.with_item(&id, |i| {
                if i.file_name != name {
                    i.file_name = name.clone();
                }
            });
        }
        let resume = || {
            handle
                .resume_state()
                .and_then(|s| serde_json::to_value(s).ok())
        };
        let result = match result {
            Ok(done) => JobResult::Completed {
                path: done.path,
                size: done.size,
            },
            Err(EngineError::Paused) => JobResult::Paused { resume: resume() },
            Err(EngineError::Cancelled) => JobResult::Cancelled,
            Err(e) => JobResult::Failed {
                error: e.user_message(),
                resume: resume(),
                resumable: matches!(e, EngineError::RangeNotSupported).then_some(false),
            },
        };
        let _ = core3.0.outcomes.send(JobOutcome { id, serial, result });
    });
    Ok(Job::Engine(job))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StopKind {
    Pause,
    Cancel,
    CancelDelete,
}

// ----- video --------------------------------------------------------------------------------

#[derive(Default)]
struct VideoState {
    status: Status,
    detail: Option<String>,
    downloaded: u64,
    total: Option<u64>,
    /// Bytes of the streams an earlier run finished.
    earlier: u64,
    /// Share done while the total isn't known (a part of a video).
    fraction: Option<f64>,
    speed: u64,
    eta: Option<u64>,
}

pub(crate) struct VideoJob {
    serial: u64,
    state: Mutex<VideoState>,
    /// Engine handles of the accelerated streams currently downloading.
    handles: Mutex<Vec<DownloadHandle>>,
    cancel: CancellationToken,
    stop: Mutex<Option<StopKind>>,
    /// The whole video, once it is in its place.
    made: Mutex<Option<PathBuf>>,
}

impl VideoJob {
    fn spawn(core: &Core, item: &DownloadItem) -> Job {
        let job = Arc::new(VideoJob {
            serial: next_serial(),
            state: Mutex::new(VideoState {
                status: Status::Connecting,
                detail: Some("Resolving formats".into()),
                ..Default::default()
            }),
            handles: Mutex::new(Vec::new()),
            cancel: CancellationToken::new(),
            stop: Mutex::new(None),
            made: Mutex::new(None),
        });
        let core = core.clone();
        let item = item.clone();
        let j = job.clone();
        tokio::spawn(async move {
            let result = caught(j.run(&core, &item)).await;
            let stop = {
                let stop = j.stop.lock();
                // In one step with the look: whoever deletes it after this finds the file.
                if let Ok((path, _)) = &result
                    && matches!(*stop, None | Some(StopKind::Pause))
                {
                    *j.made.lock() = Some(path.clone());
                }
                *stop
            };
            let resume = j.resume_json();
            let result = match (result, stop) {
                // Paused when it was whole already: paused, it would be downloaded once more.
                (Ok((path, size)), None | Some(StopKind::Pause)) => {
                    JobResult::Completed { path, size }
                }
                (_, Some(StopKind::Pause)) => JobResult::Paused { resume },
                (made, Some(StopKind::Cancel | StopKind::CancelDelete)) => {
                    if stop == Some(StopKind::CancelDelete) {
                        if let Ok((path, _)) = made {
                            let _ = tokio::fs::remove_file(path).await;
                        }
                        // Started again meanwhile: the new job works in the same folder.
                        if !core.started_again(&item.id, j.serial) {
                            let _ = tokio::fs::remove_dir_all(video_temp_dir(&item)).await;
                        }
                    }
                    JobResult::Cancelled
                }
                (Err(e), None) => JobResult::Failed {
                    error: format!("{e:#}"),
                    resume,
                    resumable: None,
                },
            };
            let _ = core.0.outcomes.send(JobOutcome {
                id: item.id.clone(),
                serial: j.serial,
                result,
            });
        });
        Job::Video(job)
    }

    fn set(&self, f: impl FnOnce(&mut VideoState)) {
        f(&mut self.state.lock());
    }

    fn stop(&self, kind: StopKind) {
        *self.stop.lock() = Some(kind);
        for h in self.handles.lock().iter() {
            if kind == StopKind::Pause {
                h.request_pause()
            } else {
                h.cancel(kind == StopKind::CancelDelete)
            }
        }
        self.cancel.cancel();
    }

    fn progress(&self, item: &DownloadItem) -> Progress {
        let handles = self.handles.lock();
        let st = self.state.lock();
        // Accelerated: aggregate the engine handles; yt-dlp: use parsed progress.
        let mut silent = false;
        let mut next_try = None;
        // Until the page is read again and the servers answer, it is as far as it was.
        let mut asking = st.downloaded == 0;
        let (downloaded, total, speed, conns) = if handles.is_empty() {
            (st.downloaded, st.total, st.speed, 0)
        } else {
            let snaps: Vec<_> = handles.iter().map(|h| h.snapshot()).collect();
            let mut open = snaps.iter().filter(|s| !s.state.is_terminal()).peekable();
            silent = open.peek().is_some()
                && open.all(|s| s.waiting.is_some() && s.active_connections == 0);
            // As with one: not while any of them is being tried.
            let tries = snaps.iter().filter(|s| !s.state.is_terminal());
            let tries: Option<Vec<_>> = tries.map(|s| s.next_try).collect();
            next_try = tries.and_then(|all| all.into_iter().min());
            asking = snaps.iter().any(|s| s.state == DownloadState::Probing);
            let total = snaps.iter().map(|s| s.total).sum::<Option<u64>>();
            (
                st.earlier + snaps.iter().map(|s| s.downloaded).sum::<u64>(),
                total.map(|t| t.saturating_add(st.earlier)),
                snaps.iter().map(|s| s.speed).sum(),
                snaps.iter().map(|s| s.active_connections).sum(),
            )
        };
        let eta = if handles.is_empty() {
            st.eta
        } else {
            total
                .filter(|_| speed > 0)
                .map(|t| t.saturating_sub(downloaded) / speed.max(1))
        };
        let downloaded = match asking {
            true => downloaded.max(item.downloaded),
            false => downloaded,
        };
        // A part cut by ffmpeg has no size until it's done (not an earlier attempt's either).
        let fraction = st.fraction.filter(|_| handles.is_empty());
        Progress {
            id: item.id.clone(),
            status: if silent && st.status == Status::Downloading {
                Status::Retrying
            } else {
                st.status
            },
            downloaded,
            size: total.or(item.size).filter(|_| fraction.is_none()),
            speed,
            eta_secs: eta,
            connections: conns,
            detail: st.detail.clone(),
            next_try_at: next_try.map(unix_ms),
            fraction,
        }
    }

    fn segments(&self) -> Vec<SegmentInfo> {
        self.handles
            .lock()
            .iter()
            .flat_map(|h| {
                h.snapshot()
                    .segments
                    .iter()
                    .map(segment_info)
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    fn resume_json(&self) -> Option<serde_json::Value> {
        let handles = self.handles.lock();
        let states: HashMap<String, ResumeState> = handles
            .iter()
            .filter_map(|h| h.resume_state())
            .filter_map(|s| {
                s.final_path
                    .file_name()
                    .map(|n| (n.to_string_lossy().into_owned(), s.clone()))
            })
            .collect();
        (!states.is_empty()).then(|| serde_json::json!({ "streams": states }))
    }

    async fn checkpoint(&self) -> Option<serde_json::Value> {
        let handles: Vec<DownloadHandle> = self.handles.lock().clone();
        let mut states = serde_json::Map::new();
        for h in handles {
            if let Some(s) = h.checkpoint().await
                && let Some(name) = s.final_path.file_name()
            {
                states.insert(
                    name.to_string_lossy().into_owned(),
                    serde_json::to_value(&s).ok()?,
                );
            }
        }
        (!states.is_empty()).then(|| serde_json::json!({ "streams": states }))
    }

    /// Runs the job; a site that turned an outdated yt-dlp away gets a second try with a newer
    /// one, if there is one.
    async fn run(&self, core: &Core, item: &DownloadItem) -> Result<(PathBuf, u64)> {
        match self.run_once(core, item).await {
            Err(e)
                if self.stop.lock().is_none()
                    && outdated_ytdlp(&format!("{e:#}"))
                    && core.newer_ytdlp().await
                    && self.stop.lock().is_none() =>
            {
                tracing::info!("{e:#}; trying again with a newer yt-dlp");
                self.handles.lock().clear();
                // The name may have been filled in by the first try.
                let item = core.item(&item.id).unwrap_or_else(|| item.clone());
                self.run_once(core, &item).await
            }
            done => done,
        }
    }

    async fn run_once(&self, core: &Core, item: &DownloadItem) -> Result<(PathBuf, u64)> {
        let settings = core.settings();
        let spec = item.request.clone().unwrap_or_default();
        let mut page_url = spec
            .get("pageUrl")
            .and_then(|v| v.as_str())
            .unwrap_or(&item.url)
            .to_string();
        let ctx: RequestContext = spec
            .get("context")
            .cloned()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        let video = &core.0.video;

        // Tools first (downloads yt-dlp/deno on first use).
        self.set(|s| s.detail = Some("Preparing yt-dlp".into()));
        tokio::select! {
            r = prepare_video_tools(core) => r.context("installing yt-dlp")?,
            _ = self.cancel.cancelled() => {}
        }
        if self.cancel.is_cancelled() {
            return Err(anyhow!("stopped"));
        }

        self.set(|s| s.detail = Some("Resolving formats".into()));
        let probe = tokio::select! {
            r = video.probe(&page_url, &ctx) => r.map_err(|e| anyhow!("{e}"))?,
            _ = self.cancel.cancelled() => return Err(anyhow!("stopped")),
        };
        let mut info = match probe {
            Probe::Video(info) => info,
            Probe::Playlist(post) if is_post(&post) => {
                let (address, title) = core.split_post(item, &post)?;
                page_url = address;
                let first = tokio::select! {
                    r = video.probe(&page_url, &ctx) => r.map_err(|e| anyhow!("{e}"))?,
                    _ = self.cancel.cancelled() => return Err(anyhow!("stopped")),
                };
                let Probe::Video(mut info) = first else {
                    return Err(anyhow!(
                        "No downloadable format (DRM-protected or unsupported)"
                    ));
                };
                // With its place in the post, as the others have it.
                info.title = title.unwrap_or(info.title);
                info
            }
            Probe::Playlist(_) => {
                return Err(anyhow!(
                    "This address is a playlist; pick its videos in the video dialog"
                ));
            }
        };
        // The formats for the container asked for (the dialog's, else Settings › Video): the
        // choice's container is what the file is merged into.
        let stored_choice: Option<Choice> = spec
            .get("choice")
            .cloned()
            .and_then(|v| serde_json::from_value(v).ok());
        if let Some(lang) = stored_choice.as_ref().and_then(|c| c.audio_lang.as_deref()) {
            prism_video::choices::keep_audio_language(&mut info.formats, lang);
        }
        info.choices = video.choices(&info, wanted_container(spec.get("options"), &settings));
        let renamed = adopt_name(core, item, &info, &settings, &page_url);
        let item = &renamed;

        let opts = output_options(&spec, item, &settings);
        // The video got shorter since the part was picked: don't save the whole one under its name.
        if let (Some(s), Some(d)) = (opts.section, info.duration)
            && s.start + prism_video::section::MIN_LENGTH > d
        {
            return Err(anyhow!("The chosen part starts after the end of the video"));
        }
        let choice = pick_choice(&info.choices, stored_choice.as_ref(), &settings)
            .ok_or_else(|| anyhow!("No downloadable format (DRM-protected or unsupported)"))?;

        // yt-dlp takes a file that is already there for the video it was to download.
        let beside = super::replace::beside_the_old(item, &opts);
        let for_ytdlp = beside.as_ref().unwrap_or(&opts);

        // yt-dlp's own pieces from before the app ended: only it can go on from them.
        let plan = if settings.video.accelerate && !has_ytdlp_pieces(&video_temp_dir(item)) {
            video.plan(&info, &choice, &opts, &ctx)
        } else {
            Plan::YtDlp(video.plan_ytdlp_forced(&info, &choice, for_ytdlp, &ctx))
        };
        // It is known only now that yt-dlp is to do it.
        let plan = match plan {
            Plan::YtDlp(_) if beside.is_some() => {
                Plan::YtDlp(video.plan_ytdlp_forced(&info, &choice, for_ytdlp, &ctx))
            }
            plan => plan,
        };
        let done = match plan {
            Plan::Accelerated(plan) => match self.run_accelerated(core, item, plan).await {
                Ok(done) => Ok(done),
                // Not enough room to put the video together: yt-dlp would download it all again
                // and fill the disk (#49).
                Err(e)
                    if e.downcast_ref::<NotEnoughSpace>().is_some()
                        || e.downcast_ref::<NoRoom>().is_some() =>
                {
                    Err(e)
                }
                Err(e) if self.stop.lock().is_none() => {
                    tracing::warn!(
                        "accelerated video download failed ({e:#}); falling back to yt-dlp"
                    );
                    // Putting the video together needed no connection and went on without one.
                    // From here on it does: a hold that comes now stops it, one that came before
                    // is seen here, and the streams wait with the download.
                    self.set(|s| {
                        s.status = Status::Downloading;
                        (s.downloaded, s.total, s.earlier) = (0, None, 0);
                    });
                    if core.has_to_wait(&item.id) {
                        self.stop(StopKind::Pause);
                        return Err(anyhow!("stopped"));
                    }
                    self.handles.lock().clear();
                    let mut job = video.plan_ytdlp_forced(&info, &choice, for_ytdlp, &ctx);
                    if core.on_a_phone() {
                        keep_pieces_in(&mut job, &video_temp_dir(item));
                    }
                    let done = self.run_ytdlp(core, item, job).await;
                    // yt-dlp saved the video by itself: what the first try downloaded is of no
                    // use now, and its folder would stay next to the video (#108).
                    if done.is_ok() {
                        remove_temp_dir(&video_temp_dir(item)).await;
                    }
                    done
                }
                Err(e) => Err(e),
            },
            Plan::YtDlp(mut job) => {
                // It says how big the video is only roughly, and an earlier try may have some.
                // A computer lets it try.
                let size = choice
                    .est_size
                    .filter(|_| opts.section.is_none() && core.on_a_phone());
                let needed = (size.unwrap_or(0) / 10 * 9).saturating_sub(item.downloaded);
                let _space = take_space(core, &item.save_dir, needed)?;
                if core.on_a_phone() {
                    let temp = video_temp_dir(item);
                    keep_pieces_in(&mut job, &temp);
                    let done = self.run_ytdlp(core, item, job).await;
                    if done.is_ok() {
                        remove_temp_dir(&temp).await;
                    }
                    done
                } else {
                    self.run_ytdlp(core, item, job).await
                }
            }
        };
        let (made, size) = done?;
        Ok((super::replace::into_its_place(item, made)?, size))
    }

    async fn run_accelerated(
        &self,
        core: &Core,
        item: &DownloadItem,
        mut plan: prism_video::AcceleratedPlan,
    ) -> Result<(PathBuf, u64)> {
        let settings = core.settings();
        let temp = video_temp_dir(item);
        tokio::fs::create_dir_all(&temp).await?;
        hide_dir(&temp);
        let stored: HashMap<String, ResumeState> = item
            .resume
            .as_ref()
            .and_then(|v| v.get("streams").cloned())
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        // googlevideo throttles many parallel ranges per URL; stay polite there.
        let youtube = plan
            .streams
            .iter()
            .any(|s| s.url.contains("googlevideo.com"));
        let connections = if youtube {
            item.connections.clamp(1, 4)
        } else {
            item.connections.max(1)
        };

        // Only a part: each stream's pieces around it, found in the index at its start.
        let pieces = match plan.post.cut.clone() {
            Some(cut) => {
                self.set(|s| s.detail = Some("Finding the part".into()));
                let found = tokio::select! {
                    r = find_part(core, &item.url, &plan, &cut, &temp) => r?,
                    _ = self.cancel.cancelled() => return Err(anyhow!("stopped")),
                };
                let offset = |role: StreamRole| {
                    plan.streams
                        .iter()
                        .find(|s| s.role == role)
                        .and_then(|s| found.get(&s.file_name))
                        .map(|p| (cut.start - p.start).max(0.0))
                };
                let (video, audio, muxed) = (
                    offset(StreamRole::Video),
                    offset(StreamRole::Audio),
                    offset(StreamRole::Muxed),
                );
                let audio_only = plan.post.audio_conversion.is_some();
                if let Some(c) = plan.post.cut.as_mut() {
                    if audio_only {
                        c.main_offset = audio.or(muxed).or(video).unwrap_or(0.0);
                    } else {
                        c.main_offset = video.or(muxed).unwrap_or(0.0);
                        c.audio_offset = audio.unwrap_or(0.0);
                    }
                }
                found
            }
            None => HashMap::new(),
        };

        // A stream whose part file is gone starts over under the same name (see
        // `Core::forget_resume`), unless it is gone because the stream was finished.
        let finished = |key: &str| {
            let path = temp.join(key);
            match stored.get(key) {
                None => path.is_file(),
                Some(state) => {
                    !state.part_path.exists()
                        && std::fs::metadata(&path)
                            .is_ok_and(|m| m.is_file() && Some(m.len()) == state.total_size)
                }
            }
        };
        if stored.values().any(data_is_gone) {
            let kept: HashMap<&String, &ResumeState> =
                stored.iter().filter(|(_, s)| !data_is_gone(s)).collect();
            let kept = (!kept.is_empty()).then(|| serde_json::json!({ "streams": kept }));
            core.with_item(&item.id, |i| i.resume = kept);
            core.0.db.checkpoint();
        }

        // On a phone all of it has to fit, the streams and the video made of them next to them,
        // before the first byte is downloaded. A size that is only a guess counts for less. On a
        // computer there is time to make room: each stream is checked when it starts, and
        // putting them together before it begins (#49).
        // The sizes come from the site and may be nonsense.
        let mut missing = 0u64;
        let mut merged = 64u64 << 20;
        for s in &plan.streams {
            let piece = pieces.get(&s.file_name);
            let size = match (piece, s.size) {
                (Some(p), _) => p.to.saturating_sub(p.from).saturating_add(1),
                (None, Some(size)) if s.size_exact => size,
                (None, size) => size.unwrap_or(0) / 10 * 9,
            };
            let key = piece.map_or(&s.file_name, |p| &p.body);
            merged = merged.saturating_add(size);
            if !finished(key) {
                let state = stored.get(key).filter(|s| !data_is_gone(s));
                missing = missing.saturating_add(match state {
                    Some(s) if s.total_size.is_some() => s.space_needed(),
                    _ => size,
                });
            }
        }
        let space = if core.on_a_phone() {
            take_space(core, &item.save_dir, missing.saturating_add(merged))?
        } else {
            None
        };
        if let Some(space) = &space {
            // Each stream takes its own from here on.
            space.track(move || merged);
        }

        let mut handles = Vec::new();
        let mut optional = Vec::new();
        let mut earlier = 0;
        for s in &plan.streams {
            let Ok(url) = Url::parse(&s.url) else {
                continue;
            };
            let piece = pieces.get(&s.file_name);
            let mut req = DownloadRequest::new(url.clone(), temp.clone());
            req.headers = s.headers.clone();
            req.destination.file_name =
                Some(piece.map_or_else(|| s.file_name.clone(), |p| p.body.clone()));
            req.destination.conflict = ConflictPolicy::Overwrite;
            req.window = piece.map(|p| (p.from, p.to));
            req.connections = if matches!(s.role, StreamRole::Subtitle | StreamRole::Thumbnail) {
                1
            } else {
                connections
            };
            req.max_request_size = s.chunk_size;
            req.speed_limit = item.speed_limit;
            req.proxy = Some(proxy_for_linked(&settings, &req.url, Some(&item.url)));
            let key = piece.map_or(&s.file_name, |p| &p.body);
            // A stream an earlier run finished is in place: a finished download keeps no resume
            // state (or the last one before its end, when the app was killed), and starting it
            // again overwrote it from the first byte (#270).
            if finished(key) {
                earlier += std::fs::metadata(temp.join(key)).map_or(0, |m| m.len());
                continue;
            }
            let resume = stored.get(key).cloned().map(|st| st.with_url(url));
            let h = core.0.engine.start(req, resume, limiters_for(core, item));
            if s.optional {
                optional.push(h.clone());
            }
            handles.push((h, s.optional));
        }
        self.set(|s| s.earlier = earlier);
        *self.handles.lock() = handles.iter().map(|(h, _)| h.clone()).collect();
        // Stopped while they were being started: they didn't hear of it.
        let stopped = *self.stop.lock();
        if let Some(kind) = stopped {
            self.stop(kind);
        }
        self.set(|s| {
            s.status = Status::Downloading;
            s.detail = None;
        });
        for (h, is_optional) in &handles {
            match h.wait().await {
                Ok(_) => {}
                Err(e) if *is_optional => {
                    tracing::info!("optional stream skipped: {}", e.user_message())
                }
                Err(EngineError::Paused) | Err(EngineError::Cancelled) => {
                    // The resume state is read once this returns: let the other streams finish
                    // stopping first, or theirs is lost and they start over (#270).
                    for (other, _) in &handles {
                        let _ = other.wait().await;
                    }
                    return Err(anyhow!("stopped"));
                }
                Err(e) => {
                    for (other, _) in &handles {
                        other.cancel(false);
                    }
                    if matches!(e, EngineError::NoSpace { .. }) {
                        return Err(NoRoom(e).into());
                    }
                    return Err(anyhow!("{}", e.user_message()));
                }
            }
        }
        // Everything is here. What comes next adds no bytes, and an earlier share of them (the
        // last one written down) would be wrong about it.
        let all = {
            let mut handles = self.handles.lock();
            let snaps = handles.iter().map(|h| h.snapshot().downloaded);
            let all = snaps.sum::<u64>() + earlier;
            self.set(|s| {
                s.status = Status::Processing;
                s.detail = Some("Finishing".into());
                s.downloaded = all;
                s.total = Some(all);
                s.speed = 0;
            });
            handles.clear();
            all
        };
        tracing::debug!("{all} bytes of the video's streams are here");

        // Each part's stream file: the stream's header, then its pieces.
        for (name, p) in &pieces {
            join_piece(&temp, name, p)
                .await
                .with_context(|| format!("assembling {name}"))?;
        }

        self.set(|s| {
            s.status = Status::Processing;
            s.detail = Some(
                if pieces.is_empty() {
                    "Muxing with ffmpeg"
                } else {
                    "Cutting the part"
                }
                .into(),
            );
            s.speed = 0;
        });
        plan.post.set_input_dir(&temp);
        check_room_to_merge(&plan.post)?;
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<YtProgress>();
        let post = core
            .0
            .video
            .postprocess(&plan.post, Some(tx), self.cancel.clone());
        tokio::pin!(post);
        let out = loop {
            tokio::select! {
                r = &mut post => break r.map_err(|e| match e {
                    // A drive that lost some of it without a word. The streams stay.
                    prism_video::VideoError::Io(e)
                        if e.kind() == std::io::ErrorKind::StorageFull =>
                    {
                        no_room()
                    }
                    e => anyhow!("{e}"),
                })?,
                Some(p) = rx.recv() => {
                    let pct = p.percent.map(|v| format!(" {v:.0}%")).unwrap_or_default();
                    self.set(|s| s.detail = Some(format!("{}{pct}", stage_label(p.stage))));
                }
            }
        };
        // What it was made of goes only once it is on the disk itself.
        let made = out.clone();
        let written = tokio::task::spawn_blocking(move || {
            let file = std::fs::OpenOptions::new().write(true).open(made)?;
            file.sync_all()
        });
        if let Ok(Err(e)) = written.await {
            tracing::debug!("the video wasn't flushed to the disk: {e}");
        }
        drop(space);
        remove_temp_dir(&temp).await;
        let size = tokio::fs::metadata(&out)
            .await
            .map(|m| m.len())
            .unwrap_or(0);
        Ok((out, size))
    }

    async fn run_ytdlp(
        &self,
        core: &Core,
        item: &DownloadItem,
        job: prism_video::YtDlpJob,
    ) -> Result<(PathBuf, u64)> {
        let started = std::time::SystemTime::now();
        self.set(|s| {
            s.status = Status::Downloading;
            s.detail = Some(format!("yt-dlp: {}", job.reason));
        });
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<YtProgress>();
        let video = core.0.video.clone();
        let cancel = self.cancel.clone();
        let run = tokio::spawn(async move { video.run_ytdlp(&job, tx, cancel).await });
        while let Some(p) = rx.recv().await {
            self.apply_yt_progress(&p);
        }
        let out = run
            .await
            .map_err(|e| anyhow!("{e}"))?
            .map_err(|e| anyhow!("{e}"));
        if prism_engine::nothing_lost(&item.save_dir).is_err() {
            return Err(self.lost_by_ytdlp(item, started, out).await);
        }
        let out = out?;
        let size = tokio::fs::metadata(&out)
            .await
            .map(|m| m.len())
            .unwrap_or(0);
        Ok((out, size))
    }

    /// yt-dlp and its ffmpeg wrote on a full drive that loses bytes without a word: neither the
    /// video nor the pieces it would go on from can be trusted.
    async fn lost_by_ytdlp(
        &self,
        item: &DownloadItem,
        started: std::time::SystemTime,
        out: Result<PathBuf>,
    ) -> anyhow::Error {
        remove_temp_dir(&video_temp_dir(item)).await;
        match out {
            Err(e) if self.stop.lock().is_some() => return e,
            Err(e) => tracing::warn!("yt-dlp on a full storage: {e:#}"),
            Ok(video) => {
                // Not one that was there before: yt-dlp takes it for the video. Some file systems
                // count in steps of two seconds.
                let changed = tokio::fs::metadata(&video).await.and_then(|m| m.modified());
                if changed.is_ok_and(|t| t >= started - Duration::from_secs(2)) {
                    let _ = tokio::fs::remove_file(&video).await;
                }
            }
        }
        no_room()
    }

    fn apply_yt_progress(&self, p: &YtProgress) {
        self.set(|s| s.follow(p));
    }
}

impl VideoState {
    /// What yt-dlp says it does now.
    fn follow(&mut self, p: &YtProgress) {
        match p.stage {
            Stage::Downloading => {
                self.status = Status::Downloading;
                self.detail = p
                    .fragment_count
                    .map(|n| format!("Fragment {} of {n}", p.fragment_index.unwrap_or(0)));
                if let Some(d) = p.downloaded {
                    self.downloaded = d;
                }
                if p.total.is_some() {
                    self.total = p.total;
                }
                // Without a size (a part cut by ffmpeg) the reported share is the progress.
                self.fraction = match p.total {
                    Some(_) => None,
                    None => p.percent.map(|v| (v / 100.0).clamp(0.0, 1.0)),
                };
                self.speed = p.speed.unwrap_or(0.0).max(0.0) as u64;
                self.eta = p.eta;
            }
            Stage::Starting => self.detail = Some("Starting".into()),
            Stage::Finished => {}
            // Asking SponsorBlock, making the picture and the subtitles ready: yt-dlp does that
            // before it downloads anything as well, when there is nothing to process yet.
            Stage::SponsorBlock
            | Stage::EmbeddingThumbnail
            | Stage::EmbeddingSubtitles
            | Stage::EmbeddingMetadata
            | Stage::PostProcessing
                if self.status == Status::Connecting =>
            {
                self.detail = Some("Starting".into())
            }
            other => {
                self.status = Status::Processing;
                self.speed = 0;
                // The downloading is over: its last share isn't how far this is.
                self.fraction = None;
                if self.downloaded > 0 {
                    self.total = Some(self.downloaded);
                }
                self.detail = Some(stage_label(other).into());
            }
        }
    }
}

/// There isn't room on the disk to put a video together (#49). The downloaded streams stay, so a
/// retry after making room only puts them together.
#[derive(Debug)]
pub(crate) struct NotEnoughSpace {
    needed: u64,
    free: u64,
}

impl std::fmt::Display for NotEnoughSpace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let gb = |b: u64| b as f64 / 1e9;
        write!(
            f,
            "Not enough free disk space to put the video together: it needs about {:.1} GB, \
             {:.1} GB is free",
            gb(self.needed),
            gb(self.free)
        )
    }
}

impl std::error::Error for NotEnoughSpace {}

/// The disk is too full for a download, found out before its data flows. The same message for
/// every kind of download, with how much is needed and free.
#[derive(Debug)]
pub(crate) struct NoRoom(EngineError);

impl std::fmt::Display for NoRoom {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0.user_message())
    }
}

impl std::error::Error for NoRoom {}

/// The disk got full while something was written that the engine doesn't download.
fn no_room() -> anyhow::Error {
    NoRoom(EngineError::NoSpace {
        needed: 0,
        available: 0,
    })
    .into()
}

/// Room for `needed` more bytes in `dir`, for what the engine doesn't download as one file. On a
/// phone it is taken until the claim is dropped (see [`prism_engine::Engine::take_space`]).
fn take_space(
    core: &Core,
    dir: &Path,
    needed: u64,
) -> std::result::Result<Option<prism_engine::SpaceClaim>, NoRoom> {
    core.0.engine.take_space(dir, needed).map_err(NoRoom)
}

/// Putting a video's streams together writes a file about as big as they are, next to them;
/// with less room ffmpeg filled the disk to the last byte (#49). Checked before it starts.
fn check_room_to_merge(post: &prism_video::PostProcess) -> Result<()> {
    // Room for ffmpeg's own files and the file system; small streams always fit in it.
    const MARGIN: u64 = 64 << 20;
    let streams: u64 = post
        .inputs
        .iter()
        .filter_map(|i| i.path.as_ref())
        .filter_map(|p| std::fs::metadata(p).ok())
        .map(|m| m.len())
        .sum();
    let dir = post.output_path.parent().unwrap_or(Path::new("."));
    room_to_merge(streams + MARGIN, crate::platform::available_space(dir))?;
    Ok(())
}

/// `needed` bytes against what's `free` (unknown: assumed enough).
fn room_to_merge(needed: u64, free: Option<u64>) -> std::result::Result<(), NotEnoughSpace> {
    match free {
        Some(free) if free < needed => Err(NotEnoughSpace { needed, free }),
        _ => Ok(()),
    }
}

/// Whether yt-dlp failed in a way a newer one often fixes: YouTube refusing the file (its
/// addresses change every few weeks), or an error yt-dlp itself calls unexpected.
fn outdated_ytdlp(message: &str) -> bool {
    let m = message.to_ascii_lowercase();
    m.contains("yt-dlp failed")
        && (m.contains("http error 403") || m.contains("confirm you are on the latest version"))
}

/// Installs yt-dlp and deno on first use, and Prism's own yt-dlp when the system's is too old for
/// YouTube (#43). Offline, an old yt-dlp still works for other sites, so only a tool that is
/// still missing is an error.
async fn prepare_video_tools(core: &Core) -> Result<()> {
    let video = &core.0.video;
    if !video.needs_tools().await {
        return Ok(());
    }
    let c = core.clone();
    let installed = video
        .ensure_tools(move |p| {
            c.emit(CoreEvent::ToolsProgress {
                tool: format!("{:?}", p.tool).to_lowercase(),
                downloaded: p.downloaded,
                total: p.total,
            })
        })
        .await;
    if let Err(e) = installed {
        let status = video.tool_status().await;
        if status.yt_dlp.path.is_none() || status.deno.path.is_none() {
            return Err(anyhow!("{e}"));
        }
        tracing::warn!("{e}; using the yt-dlp that is there");
    }
    Ok(())
}

/// A part's piece of one stream: the bytes around the part, and the stream's header that makes
/// them a playable file.
struct PartPiece {
    /// The stream's header (see [`prism_video::index::MediaIndex::init`]).
    init: Vec<u8>,
    /// Bytes `[from, to)` of the stream.
    from: u64,
    to: u64,
    /// Seconds at which the pieces start (on a keyframe, at or before the part).
    start: f64,
    /// The temp file the bytes are downloaded to (named after the range, so a resumed download
    /// only continues the same bytes).
    body: String,
}

/// Where the part sits in each media stream of the plan, by the stream's file name. A stream
/// without an index at its start is an error: the caller goes back to yt-dlp.
async fn find_part(
    core: &Core,
    page: &str,
    plan: &prism_video::AcceleratedPlan,
    cut: &prism_video::Cut,
    temp: &Path,
) -> Result<HashMap<String, PartPiece>> {
    use prism_video::index::{self, IndexError};
    let settings = core.settings();
    let engine_err = |e: EngineError| anyhow!("{}", e.user_message());
    let mut out = HashMap::new();
    for s in &plan.streams {
        if !matches!(
            s.role,
            StreamRole::Video | StreamRole::Audio | StreamRole::Muxed
        ) {
            continue;
        }
        let url = Url::parse(&s.url).context("stream URL")?;
        let mut req = DownloadRequest::new(url, temp.to_path_buf());
        req.headers = s.headers.clone();
        req.proxy = Some(proxy_for_linked(&settings, &req.url, Some(page)));
        let mut file = core.0.engine.remote_file(&req).map_err(engine_err)?;
        let mut head = file.read(0, index::HEAD).await.map_err(engine_err)?;
        let ix = loop {
            match index::parse(&head, file.size()) {
                Ok(ix) => break ix,
                Err(IndexError::NeedMore(n)) if n <= index::MAX_HEAD && n > head.len() as u64 => {
                    let more = file
                        .read(head.len() as u64, n - head.len() as u64)
                        .await
                        .map_err(engine_err)?;
                    if more.is_empty() {
                        return Err(anyhow!("the stream ends before its index"));
                    }
                    head.extend_from_slice(&more);
                }
                Err(e) => return Err(anyhow!("{e}")),
            }
        };
        let span = ix
            .span(cut.start, cut.start + cut.length)
            .ok_or_else(|| anyhow!("the part is not in the stream's index"))?;
        tracing::info!(
            "part {:.2}-{:.2} s: {} bytes {}-{} ({:.1} of {:.1} MB), from {:.2} s",
            cut.start,
            cut.start + cut.length,
            s.file_name,
            span.from,
            span.to,
            (span.to - span.from) as f64 / 1e6,
            file.size().unwrap_or(0) as f64 / 1e6,
            span.start
        );
        out.insert(
            s.file_name.clone(),
            PartPiece {
                init: ix.init,
                from: span.from,
                to: span.to,
                start: span.start,
                body: format!("{}.{}-{}.piece", s.file_name, span.from, span.to),
            },
        );
    }
    if out.is_empty() {
        return Err(anyhow!("no stream to cut the part from"));
    }
    Ok(out)
}

/// Writes `temp/name`: the stream's header followed by its downloaded pieces.
async fn join_piece(temp: &Path, name: &str, p: &PartPiece) -> Result<()> {
    use tokio::io::AsyncWriteExt;
    let body = temp.join(&p.body);
    let mut out = tokio::fs::File::create(temp.join(name)).await?;
    out.write_all(&p.init).await?;
    let mut src = tokio::fs::File::open(&body).await?;
    tokio::io::copy(&mut src, &mut out).await?;
    out.flush().await?;
    drop((src, out));
    if prism_engine::nothing_lost(&temp.join(name)).is_err() {
        return Err(no_room());
    }
    let _ = tokio::fs::remove_file(&body).await;
    Ok(())
}

fn stage_label(stage: Stage) -> &'static str {
    match stage {
        Stage::Merging => "Merging video and audio",
        Stage::Cutting => "Cutting the part",
        Stage::ExtractingAudio => "Extracting audio",
        Stage::Converting => "Converting",
        Stage::EmbeddingSubtitles => "Embedding subtitles",
        Stage::EmbeddingThumbnail => "Embedding thumbnail",
        Stage::EmbeddingMetadata => "Writing metadata",
        Stage::SponsorBlock => "Applying SponsorBlock",
        Stage::Moving => "Moving file",
        _ => "Post-processing",
    }
}

/// Mark a temp folder hidden on Windows (dot-folders are hidden elsewhere already).
fn hide_dir(_path: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("attrib")
            .arg("+h")
            .arg(_path)
            .creation_flags(0x0800_0000)
            .status();
    }
}

fn output_options(
    spec: &serde_json::Value,
    item: &DownloadItem,
    settings: &Settings,
) -> OutputOptions {
    let v = &settings.video;
    let mut o = OutputOptions {
        container: match v.container.as_str() {
            "mkv" => Container::Mkv,
            "webm" => Container::Webm,
            _ => Container::Mp4,
        },
        audio_format: match v.audio_format.as_str() {
            "mp3" => AudioFormat::Mp3,
            "opus" => AudioFormat::Opus,
            "flac" => AudioFormat::Flac,
            "wav" => AudioFormat::Wav,
            _ => AudioFormat::M4a,
        },
        embed_subtitles: v.embed_subtitles,
        write_subtitles: v.write_subtitles,
        subtitle_format: if v.subtitle_format == "original" {
            SubtitleFiles::Original
        } else {
            SubtitleFiles::Srt
        },
        sub_langs: v
            .subtitle_langs
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect(),
        auto_subtitles: v.auto_subtitles,
        embed_thumbnail: v.embed_thumbnail,
        embed_metadata: v.embed_metadata,
        embed_chapters: v.embed_chapters,
        output_dir: item.save_dir.clone(),
        ..OutputOptions::default()
    };
    o.sponsorblock.mode = match v.sponsorblock {
        settings::SponsorBlock::Off => SponsorBlockMode::Off,
        settings::SponsorBlock::Mark => SponsorBlockMode::Mark,
        settings::SponsorBlock::Remove => SponsorBlockMode::Remove,
    };
    // Per-download overrides chosen in the video dialog.
    if let Some(overrides) = spec.get("options").filter(|o| o.is_object()) {
        let mut merged = serde_json::to_value(&o).unwrap_or_default();
        if let (Some(m), Some(over)) = (merged.as_object_mut(), overrides.as_object()) {
            for (k, val) in over {
                m.insert(k.clone(), val.clone());
            }
        }
        if let Ok(parsed) = serde_json::from_value::<OutputOptions>(merged) {
            o = parsed;
        }
        o.output_dir = item.save_dir.clone();
    }
    // Only a part of the video (picked in the video dialog; kept with the job for retries).
    o.section = spec
        .get("section")
        .cloned()
        .and_then(|v| serde_json::from_value(v).ok());
    // Name the output after the list entry so both stay in sync.
    let stem = Path::new(&item.file_name)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    if !stem.is_empty() {
        o.file_template = format!("{}.%(ext)s", stem.replace('%', "%%"));
    }
    o
}

/// The stored choice if its formats still exist, else the closest match by height/kind.
fn pick_choice(choices: &[Choice], stored: Option<&Choice>, settings: &Settings) -> Option<Choice> {
    if let Some(s) = stored {
        if let Some(c) = choices.iter().find(|c| c.id == s.id) {
            return Some(c.clone());
        }
        if s.kind == ChoiceKind::Audio {
            return choices
                .iter()
                .find(|c| c.kind == ChoiceKind::Audio && c.audio_format == s.audio_format)
                .or_else(|| choices.iter().find(|c| c.kind == ChoiceKind::Audio))
                .cloned()
                .or_else(|| Some(s.clone()));
        }
        let h = s.height.unwrap_or(u32::MAX);
        return choices
            .iter()
            .filter(|c| c.kind == ChoiceKind::Video && c.height.unwrap_or(0) <= h)
            .find(|c| c.hdr == s.hdr)
            .or_else(|| choices.iter().find(|c| c.kind == ChoiceKind::Video))
            .cloned()
            .or_else(|| Some(s.clone()));
    }
    let max = if settings.video.preferred_height == 0 {
        u32::MAX
    } else {
        settings.video.preferred_height
    };
    choices
        .iter()
        .filter(|c| c.kind == ChoiceKind::Video && !c.hdr && c.height.unwrap_or(0) <= max)
        .chain(choices.iter())
        .next()
        .cloned()
}

// ----- torrent ------------------------------------------------------------------------------

pub(crate) struct TorrentJob {
    serial: u64,
    hash: Mutex<Option<String>>,
    stop: CancellationToken,
    last: Mutex<Option<prism_torrent::TorrentProgress>>,
    rates: Mutex<PeerRates>,
}

/// Bytes each peer had sent at the last measurement, and the speeds it gave.
#[derive(Default)]
struct PeerRates {
    at: Option<Instant>,
    bytes: HashMap<String, u64>,
    speed: HashMap<String, u64>,
}

impl PeerRates {
    /// Measures again when the last measurement is old enough to give a steady speed (the
    /// details are read by several views), then returns each peer's speed.
    fn update(&mut self, now: Instant, peers: &[prism_torrent::TorrentPeer]) {
        let elapsed = self.at.map(|at| now.duration_since(at).as_secs_f64());
        if elapsed.is_some_and(|e| e < 0.4) {
            return;
        }
        self.speed = match elapsed {
            Some(e) => peers
                .iter()
                .filter_map(|p| {
                    let before = *self.bytes.get(&p.address)?;
                    Some((
                        p.address.clone(),
                        (p.downloaded.saturating_sub(before) as f64 / e) as u64,
                    ))
                })
                .collect(),
            None => HashMap::new(),
        };
        self.bytes = peers
            .iter()
            .map(|p| (p.address.clone(), p.downloaded))
            .collect();
        self.at = Some(now);
    }
}

impl TorrentJob {
    fn spawn(core: &Core, item: &DownloadItem) -> Job {
        let job = Arc::new(TorrentJob {
            serial: next_serial(),
            hash: Mutex::new(torrent_hash(item)),
            stop: CancellationToken::new(),
            last: Mutex::new(None),
            rates: Mutex::new(PeerRates::default()),
        });
        let j = job.clone();
        let core = core.clone();
        let item = item.clone();
        tokio::spawn(async move {
            let result = caught(j.run(&core, &item)).await;
            let result = match result {
                Ok(Some((path, size))) => JobResult::Completed { path, size },
                Ok(None) => JobResult::Paused { resume: None },
                Err(e) => JobResult::Failed {
                    error: format!("{e:#}"),
                    resume: None,
                    resumable: Some(true),
                },
            };
            let _ = core.0.outcomes.send(JobOutcome {
                id: item.id.clone(),
                serial: j.serial,
                result,
            });
        });
        Job::Torrent(job)
    }

    fn stop(&self, _kind: StopKind) {
        self.stop.cancel();
    }

    fn details(&self, core: &Core) -> Option<TorrentDetails> {
        let engine = core.0.torrent.get()?;
        let hash = self.hash.lock().clone()?;
        let peers = engine.peers(&hash);
        let mut rates = self.rates.lock();
        rates.update(Instant::now(), &peers);
        Some(TorrentDetails {
            known: engine.progress(&hash).map_or(0, |p| p.peers_known),
            pieces: engine.pieces(&hash, PIECE_RUNS),
            peers: peers
                .into_iter()
                .map(|p| PeerInfo {
                    speed: rates.speed.get(&p.address).copied().unwrap_or(0),
                    address: p.address,
                    client: p.client,
                    downloaded: p.downloaded,
                })
                .collect(),
        })
    }

    fn progress(&self, item: &DownloadItem) -> Progress {
        let last = self.last.lock().clone();
        match last {
            Some(p) => Progress {
                id: item.id.clone(),
                status: match p.state {
                    prism_torrent::TorrentState::Initializing => Status::Connecting,
                    _ => Status::Downloading,
                },
                downloaded: p.downloaded,
                size: Some(p.total).filter(|t| *t > 0).or(item.size),
                speed: p.download_speed,
                eta_secs: p.eta_secs,
                connections: p.peers,
                detail: Some(match p.state {
                    prism_torrent::TorrentState::Initializing => {
                        "Checking existing data".to_string()
                    }
                    _ => format!("{} peers", p.peers),
                }),
                next_try_at: None,
                fraction: None,
            },
            None => Progress {
                id: item.id.clone(),
                status: Status::Connecting,
                downloaded: item.downloaded,
                size: item.size,
                detail: Some("Fetching metadata".into()),
                ..Default::default()
            },
        }
    }

    /// The storage is full, and it is one that loses bytes without a word: pieces that were right
    /// when they came may have holes now, and the session would believe the list it keeps of them.
    /// Out of the session, all of them are read and checked when the download goes on.
    async fn check_again(
        &self,
        core: &Core,
        engine: &prism_torrent::TorrentEngine,
        hash: &str,
        item: &DownloadItem,
    ) -> anyhow::Error {
        if engine.is_managed(hash)
            && let Err(e) = engine.remove(hash, false).await
        {
            tracing::warn!(id = %item.id, "the torrent stays in the session: {e:#}");
        }
        *self.hash.lock() = None;
        let now = core.item(&item.id);
        let files = torrent_item_files(now.as_ref().unwrap_or(item)).unwrap_or_default();
        let read = move || {
            files
                .iter()
                .for_each(|f| prism_engine::read_from_the_disk(f))
        };
        let _ = tokio::task::spawn_blocking(read).await;
        no_room()
    }

    /// Returns `Ok(Some(..))` when finished, `Ok(None)` when paused by the user.
    async fn run(&self, core: &Core, item: &DownloadItem) -> Result<Option<(PathBuf, u64)>> {
        let engine = core.torrent_engine().await?;
        let spec = item.request.clone().unwrap_or_default();
        // Up to 1.4.1, torrents added at the same moment could all be noted as the first one of
        // them (#434): the source says which torrent this is.
        let own = torrent_source(item).ok().and_then(|s| s.info_hash());
        let existing = self
            .hash
            .lock()
            .clone()
            .filter(|h| own.as_ref().is_none_or(|o| o.eq_ignore_ascii_case(h)));
        for hash in existing.iter().chain(&own) {
            core.end_seeds_of(hash).await;
        }
        // The files the torrent downloads, as far as this job knows (`None`: not known, as
        // after a resume). A choice saved since (#314) is applied once the torrent runs.
        let mut applied: Option<Option<Vec<usize>>> = None;
        let mut space = None;
        let hash = match existing.filter(|h| engine.is_managed(h)) {
            Some(h) => {
                if let Some(meta) = engine.meta(&h) {
                    let only = only_files(&spec);
                    let needed = torrent_space_needed(item, &meta, only.as_deref());
                    space = take_space(core, &item.save_dir, needed)?;
                }
                engine.resume(&h).await?;
                h
            }
            None => {
                let source = torrent_source(item)?;
                let only = only_files(&spec);
                tokio::fs::create_dir_all(&item.save_dir).await?;
                let meta = tokio::select! {
                    r = engine.layout(&source) => r?,
                    _ = self.stop.cancelled() => return Ok(None),
                };
                core.end_seeds_of(&meta.info_hash).await;
                let needed = torrent_space_needed(item, &meta, only.as_deref());
                space = take_space(core, &item.save_dir, needed)?;
                // In the session already though this row didn't know it: it is paused, with the
                // files it was added with (#427). With no other row using it, it is this one's.
                let left = engine.is_managed(&meta.info_hash)
                    && !core.torrent_in_use(&meta.info_hash, &item.id);
                if left {
                    let _ = engine.remove(&meta.info_hash, false).await;
                }
                applied = Some(only.clone());
                // Its first time here: nothing with the names of its files is its own yet. The
                // session would cut such a file and write over it.
                let taken = if torrent_began(item) {
                    None
                } else {
                    let (dir, only) = (&item.save_dir, only.as_deref());
                    engine
                        .somebody_elses(&source, &meta, dir, only, &[], false)
                        .await
                };
                let flat = core.place_torrent(&item.id, &meta, taken)?;
                note_torrent_files(core, item, &source, &meta, only.as_deref(), flat);
                let h = tokio::select! {
                    r = engine.add_to(&source, &item.save_dir, only, false, flat) => r?,
                    _ = self.stop.cancelled() => return Ok(None),
                };
                core.with_item(&item.id, |i| {
                    if let Some(obj) = i.request.as_mut().and_then(|r| r.as_object_mut()) {
                        obj.insert("infoHash".into(), serde_json::json!(h));
                    }
                });
                h
            }
        };
        *self.hash.lock() = Some(hash.clone());
        // What it still has to write, for the other downloads of a phone.
        let missing = Arc::new(std::sync::atomic::AtomicU64::new(u64::MAX));
        if let Some((space, needed)) = space.as_ref().zip(item.size) {
            let missing = missing.clone();
            space.track(move || {
                let left = missing.load(std::sync::atomic::Ordering::Relaxed);
                left.min(needed)
            });
        }
        let started = Instant::now();
        let mut stall = prism_torrent::StallWatch::new(started);
        let mut files_checked = started;
        loop {
            if let Some(p) = engine.progress(&hash) {
                if p.state != prism_torrent::TorrentState::Initializing
                    && prism_engine::nothing_lost(&item.save_dir).is_err()
                {
                    return Err(self.check_again(core, &engine, &hash, item).await);
                }
                if matches!(
                    p.state,
                    prism_torrent::TorrentState::Downloading | prism_torrent::TorrentState::Seeding
                ) && files_checked.elapsed() >= Duration::from_secs(2)
                {
                    files_checked = Instant::now();
                    let wanted = core
                        .item(&item.id)
                        .and_then(|i| i.request.as_ref().and_then(only_files));
                    if applied.as_ref() != Some(&wanted) {
                        let files = match &wanted {
                            Some(f) => f.clone(),
                            None => engine
                                .meta(&hash)
                                .map(|m| m.files.iter().map(|f| f.index).collect())
                                .unwrap_or_default(),
                        };
                        if files.is_empty() {
                            applied = Some(wanted);
                        } else {
                            match engine.set_only_files(&hash, &files).await {
                                Ok(()) => applied = Some(wanted),
                                Err(e) => tracing::debug!(id = %item.id, "torrent files: {e:#}"),
                            }
                        }
                    }
                }
                // The torrent's name is the sender's: as the item's file name it must be one
                // name, not a path (GHSA-p4jr-mgjh-7vfr).
                if let Some(name) = p.name.as_deref().map(super::sanitize_name)
                    && (item.file_name.starts_with("magnet")
                        || item.file_name.is_empty()
                        // Added from outside by a link to a .torrent, named after that file.
                        || (item.url.starts_with("http") && item.file_name.ends_with(".torrent")))
                {
                    core.with_item(&item.id, |i| i.file_name = name.clone());
                }
                if p.finished {
                    let path = match engine.meta(&hash) {
                        Some(meta) => prism_torrent::content_path(&item.save_dir, &meta),
                        None => item.save_dir.join(super::sanitize_name(
                            p.name.as_deref().unwrap_or(&item.file_name),
                        )),
                    };
                    // Uploading ends with the download, unless the user wants it to go on
                    // (`Core::after_torrent`). The torrent leaves the session (its files stay):
                    // only pausing it kept the files open, and the session loaded it again at
                    // the next start and brought deleted files back (#82).
                    if !core.seeds_finished() {
                        core.leave_session(&engine, &hash, &item.id).await;
                        // Its last pieces reached the drive only now.
                        if prism_engine::nothing_lost(&item.save_dir).is_err() {
                            return Err(self.check_again(core, &engine, &hash, item).await);
                        }
                    }
                    *self.hash.lock() = None;
                    return Ok(Some((path, p.total)));
                }
                if p.state == prism_torrent::TorrentState::Error {
                    return Err(anyhow!(p.error.unwrap_or_else(|| "torrent error".into())));
                }
                if stall.check(Instant::now(), &p) {
                    tracing::info!(id = %item.id, "torrent stalled; connecting to its peers again");
                    if let Err(e) = engine.restart(&hash).await {
                        tracing::warn!(id = %item.id, "could not restart a stalled torrent: {e:#}");
                    }
                }
                if p.state != prism_torrent::TorrentState::Initializing {
                    missing.store(
                        p.total.saturating_sub(p.downloaded),
                        std::sync::atomic::Ordering::Relaxed,
                    );
                }
                *self.last.lock() = Some(p);
            } else if started.elapsed() > Duration::from_secs(5)
                && !self.stop.is_cancelled()
                && !engine.is_managed(&hash)
            {
                return Err(anyhow!("the torrent was removed"));
            }
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_millis(500)) => {}
                _ = self.stop.cancelled() => {
                    let _ = engine.pause(&hash).await;
                    return Ok(None);
                }
            }
        }
    }
}

// ----- video probing for the UI & tools -----------------------------------------------------

/// How long a page's probe answers new requests (the in-page menu opening again, the video
/// window); the download itself still probes fresh.
pub(crate) const PROBE_REUSE: Duration = Duration::from_secs(600);
/// How long a probe stays for a format picked later in the in-page menu.
pub(crate) const PROBE_KEEP: Duration = Duration::from_secs(1800);
/// Most probes kept at once. One YouTube probe holds every format and caption track (up to a
/// few MB), and resting the pointer on a video probes it, so browsing a feed kept adding them
/// (#186).
const PROBE_CACHE_MAX: usize = 16;

/// Keeps a page's probe for reuse, dropping expired ones and, past [`PROBE_CACHE_MAX`], the
/// oldest.
pub(crate) fn remember_probe(
    probes: &mut HashMap<String, (SystemTime, serde_json::Value)>,
    page_url: &str,
    probe: serde_json::Value,
) {
    probes.retain(|_, (at, _)| age(*at) < PROBE_KEEP);
    while probes.len() >= PROBE_CACHE_MAX && !probes.contains_key(page_url) {
        let Some(oldest) = probes
            .iter()
            .min_by_key(|(_, (at, _))| *at)
            .map(|(k, _)| k.clone())
        else {
            break;
        };
        probes.remove(&oldest);
    }
    probes.insert(page_url.to_string(), (SystemTime::now(), probe));
}

/// By the clock on the wall: the other one stands still while a phone sleeps, and after a night the
/// addresses in an answer are long dead. A clock that was set back says nothing.
pub(crate) fn age(at: SystemTime) -> Duration {
    at.elapsed().unwrap_or(Duration::MAX)
}

/// An answer to a question of `asked` that is still good. On a phone one about a live stream is
/// good only for those who asked while it was on its way: a player needs to know what the stream
/// does now.
fn recent_probe(core: &Core, page_url: &str, asked: SystemTime) -> Option<serde_json::Value> {
    let st = core.0.state.lock();
    let (at, probe) = st.video_probes.get(page_url)?;
    let live = st.conditions.reported && is_live(probe) && *at < asked;
    (age(*at) < PROBE_REUSE && !live).then(|| probe.clone())
}

/// Whether an answer is about a stream that is live, about to be, or just over.
fn is_live(probe: &serde_json::Value) -> bool {
    let status = probe.get("liveStatus").and_then(|s| s.as_str());
    probe.get("isLive").and_then(|l| l.as_bool()) == Some(true)
        || !matches!(status, None | Some("not_live" | "was_live"))
}

/// Probe a video page for the quality picker: a recent result is reused and a probe of the
/// same page that is already running is waited for. The qualities follow the settings as they
/// are now, also for a reused result (a container or codec picked meanwhile, #152).
pub(crate) async fn probe_video(
    core: &Core,
    page_url: &str,
    ctx: RequestContext,
) -> Result<serde_json::Value> {
    let probe = probe_video_cached(core, page_url, ctx).await?;
    Ok(current_choices(core, probe))
}

/// A video's quality list for Settings › Video's container and preferred codec; a playlist (or
/// anything that isn't a probe) is returned as it is.
pub(crate) fn current_choices(core: &Core, probe: serde_json::Value) -> serde_json::Value {
    match serde_json::from_value::<Probe>(probe.clone()) {
        Ok(Probe::Video(mut info)) => {
            // yt-dlp's result names its choices for MP4: list them for the container in Settings.
            info.choices = core
                .0
                .video
                .choices(&info, wanted_container(None, &core.settings()));
            serde_json::to_value(Probe::Video(info)).unwrap_or(probe)
        }
        _ => probe,
    }
}

async fn probe_video_cached(
    core: &Core,
    page_url: &str,
    ctx: RequestContext,
) -> Result<serde_json::Value> {
    let asked = SystemTime::now();
    if let Some(p) = recent_probe(core, page_url, asked) {
        return Ok(p);
    }
    let lock = core
        .0
        .probe_locks
        .lock()
        .entry(page_url.to_string())
        .or_default()
        .clone();
    let res = {
        let _same_page = lock.lock().await;
        match recent_probe(core, page_url, asked) {
            Some(p) => Ok(p),
            None => {
                let before = core.0.state.lock().probes_forgotten;
                let res = run_probe_video(core, page_url, ctx).await;
                if let Ok(p) = &res {
                    let mut st = core.0.state.lock();
                    if st.probes_forgotten == before {
                        remember_probe(&mut st.video_probes, page_url, p.clone());
                    }
                }
                res
            }
        }
    };
    let mut locks = core.0.probe_locks.lock();
    if locks
        .get(page_url)
        .is_some_and(|l| Arc::strong_count(l) <= 2)
    {
        locks.remove(page_url);
    }
    res
}

/// Resolve a page with yt-dlp for the quality picker (raw `prism_video::Probe` JSON). The
/// extension's cookies and User-Agent for the page come along in `ctx`.
async fn run_probe_video(
    core: &Core,
    page_url: &str,
    ctx: RequestContext,
) -> Result<serde_json::Value> {
    let video = &core.0.video;
    // Reading the formats needs yt-dlp and Deno, not ffmpeg: an ffmpeg download that broke off
    // made the window wait for all of ffmpeg again (#172). The download installs it.
    if video.needs_probe_tools().await {
        prepare_video_tools(core).await?;
    }
    // The qualities are listed by `current_choices`, for the settings at the time of asking.
    let probe = video
        .probe(page_url, &ctx)
        .await
        .map_err(|e| anyhow!("{e}"))?;
    Ok(serde_json::to_value(probe)?)
}

/// The container the user asked for: the video dialog's choice, else Settings › Video.
fn wanted_container(options: Option<&serde_json::Value>, settings: &Settings) -> Container {
    let name = options
        .and_then(|o| o.get("container"))
        .and_then(|v| v.as_str())
        .unwrap_or(&settings.video.container);
    match name {
        "mkv" => Container::Mkv,
        "webm" => Container::Webm,
        _ => Container::Mp4,
    }
}

/// A video is named from the name template when it is added, with what is known then (see
/// [`super::capture::known_fields`]): a playlist that didn't list its title gives "Video …", and
/// fields only its page has (`%(uploader)s`, `%(artist)s`, `%(upload_date)s`, …) are left out.
/// Now that the page is read, before anything is written, the name is made again with the
/// page's fields (#145) and its title when there was none. The title the item was added with
/// stays (it is what the list and the video window showed). A name typed or changed in the
/// meantime is kept; a playlist number in front and a part's range behind stay.
/// More videos than any site lets into one post.
const POST_LIMIT: usize = 40;

/// A post with several videos, not a list of pages.
fn is_post(p: &prism_video::PlaylistInfo) -> bool {
    let own = |e: &prism_video::PlaylistEntry| prism_video::post::split(&e.url).1.is_some();
    !p.entries.is_empty() && p.entries.len() <= POST_LIMIT && p.entries.iter().all(own)
}

impl Core {
    /// `item` was added for a post that has several videos: it goes on with the first of them and
    /// the others come into the list next to it. Returns the first one's address and title.
    fn split_post(
        &self,
        item: &DownloadItem,
        post: &prism_video::PlaylistInfo,
    ) -> Result<(String, Option<String>)> {
        let many = post.entries.len() > 1;
        let title = |i: usize| {
            let own = post.entries[i]
                .title
                .clone()
                .or_else(|| post.title.clone())?;
            // yt-dlp numbers the videos of an ordinary page itself.
            let place = format!(" ({})", i + 1);
            Some(if many && !own.ends_with(&place) {
                own + &place
            } else {
                own
            })
        };
        let first = post.entries[0].url.clone();
        // Written down before the others come: after a restart they must not come again.
        self.with_item(&item.id, |i| {
            if let Some(r) = i.request.as_mut().and_then(|r| r.as_object_mut()) {
                r.insert("pageUrl".into(), first.clone().into());
            }
        });
        let settings = self.settings();
        let spec = item.request.clone().unwrap_or_default();
        let part = |key: &str| spec.get(key).cloned().unwrap_or_default();
        let context = spec.get("context").filter(|c| !c.is_null()).cloned();
        let others: Vec<NewItem> = (1..post.entries.len())
            .map(|i| {
                let e = &post.entries[i];
                NewItem {
                    save_dir: Some(item.save_dir.clone()),
                    conflict: Some(ConflictAction::Rename),
                    wifi_only: super::holds::wifi_only(item).then_some(true),
                    ..self.video_item(
                        &settings,
                        e.url.clone(),
                        &part("choice"),
                        &part("options"),
                        context.clone(),
                        title(i),
                        e.thumbnail.clone(),
                        e.duration,
                        None,
                    )
                }
            })
            .collect();
        if !others.is_empty() {
            let mode = item.queue_id.clone().map_or(
                super::capture::StartMode::Now,
                super::capture::StartMode::Queue,
            );
            self.add_items(others, mode)?;
        }
        Ok((first, title(0)))
    }
}

fn adopt_name(
    core: &Core,
    item: &DownloadItem,
    info: &prism_video::VideoInfo,
    settings: &Settings,
    page_url: &str,
) -> DownloadItem {
    let media = item.media.clone().unwrap_or_default();
    let untitled = media.title.is_none() && !info.title.trim().is_empty();
    let template = &settings.video.file_template;
    // Only a title and an id: what the address already gave (the id from the page would name
    // other sites' videos differently than before).
    let from_page = prism_video::template::template_fields(template)
        .iter()
        .any(|f| !matches!(*f, "title" | "fulltitle" | "id" | "ext"));
    if (!untitled && !from_page) || item.downloaded > 0 {
        return item.clone();
    }
    let place = item
        .request
        .as_ref()
        .and_then(|r| r.get("playlist"))
        .and_then(|p| serde_json::from_value(p.clone()).ok())
        .unwrap_or(super::capture::PlaylistPlace {
            index: media.playlist_index,
            ..Default::default()
        });
    let shown = media.title.clone().unwrap_or_else(|| "Video".into());
    let known = super::capture::known_fields(&shown, page_url, Some(&place));
    let file = Path::new(&item.file_name);
    let ext = file
        .extension()
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_default();
    let stem = file
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let render = |fields: &prism_video::VideoInfo| {
        super::sanitize_name(&prism_video::template::render_name(template, fields, &ext))
    };
    // Still the name it was given: `[NN - ]<template>[ (1m23s–2m45s)]`.
    let given = render(&known);
    let parts = |stem: &str| {
        let range = media
            .section
            .map(|s| s.file_suffix())
            .filter(|r| stem.ends_with(r.as_str()))
            .unwrap_or_default();
        let prefix = stem[..stem.len() - range.len()].strip_suffix(given.as_str())?;
        Some((prefix.to_string(), range))
    };
    // The next one without a title got a number behind it: "Video (2)".
    let counted = || {
        let (name, n) = stem.strip_suffix(')')?.rsplit_once(" (")?;
        n.parse::<u32>().ok().filter(|_| untitled)?;
        parts(name)
    };
    let Some((prefix, range)) = parts(&stem).or_else(counted) else {
        return item.clone();
    };
    let numbered = prefix
        .strip_suffix(" - ")
        .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
    if !prefix.is_empty() && !numbered {
        return item.clone();
    }
    let title = media.title.clone().unwrap_or_else(|| info.title.clone());
    let fields = if from_page {
        prism_video::VideoInfo {
            title,
            id: if info.id.is_empty() {
                known.id
            } else {
                info.id.clone()
            },
            playlist_title: known.playlist_title,
            playlist_index: known.playlist_index,
            last_playlist_index: known.last_playlist_index,
            ..info.clone()
        }
    } else {
        prism_video::VideoInfo { title, ..known }
    };
    let named = render(&fields);
    let name = if ext.is_empty() {
        format!("{prefix}{named}{range}")
    } else {
        format!("{prefix}{named}{range}.{ext}")
    };
    if name == item.file_name && !untitled {
        return item.clone();
    }
    // Only now does the title show that another video is saved under it.
    let name = if name == item.file_name || super::replace::overwrites(item) {
        name
    } else {
        core.free_video_name(&item.save_dir, &name, &core.coming_videos(Some(&item.id)))
    };
    core.with_item(&item.id, |i| {
        i.file_name = name.clone();
        if let Some(m) = i.media.as_mut() {
            if untitled {
                m.title = Some(info.title.clone());
            }
            m.thumbnail = m.thumbnail.take().or_else(|| info.thumbnail.clone());
            m.duration = m.duration.or(info.duration);
        }
    });
    core.item(&item.id).unwrap_or_else(|| item.clone())
}

impl Core {
    pub async fn tool_status(&self) -> serde_json::Value {
        serde_json::to_value(self.0.video.tool_status().await).unwrap_or_default()
    }

    pub async fn ensure_tools(&self) -> Result<serde_json::Value> {
        let c = self.clone();
        let status = self
            .0
            .video
            .ensure_tools(move |p| {
                c.emit(CoreEvent::ToolsProgress {
                    tool: format!("{:?}", p.tool).to_lowercase(),
                    downloaded: p.downloaded,
                    total: p.total,
                })
            })
            .await
            .map_err(|e| anyhow!("{e}"))?;
        self.sync_ffmpeg_path().await;
        Ok(serde_json::to_value(status)?)
    }

    pub async fn update_ytdlp(&self) -> Result<serde_json::Value> {
        let outcome = self
            .0
            .video
            .update_ytdlp()
            .await
            .map_err(|e| anyhow!("{e}"))?;
        Ok(serde_json::to_value(outcome)?)
    }

    /// The button in Settings: also when Prism uses a yt-dlp installed on the computer.
    pub async fn update_ytdlp_now(&self) -> Result<serde_json::Value> {
        let outcome = self.0.video.update_or_get_ytdlp().await;
        Ok(serde_json::to_value(outcome.map_err(|e| anyhow!("{e}"))?)?)
    }

    /// Looks for a newer yt-dlp after a video failed; `true` when one was installed. At most once
    /// an hour: the daily check gets the rest, and a site that refuses everybody would ask for
    /// every video. Not when the user keeps yt-dlp as it is (Settings › Video).
    async fn newer_ytdlp(&self) -> bool {
        const PAUSE: Duration = Duration::from_secs(60 * 60);
        if !self.settings().video.auto_update {
            return false;
        }
        {
            let mut last = self.0.ytdlp_checked.lock();
            if last.is_some_and(|t| t.elapsed() < PAUSE) {
                return false;
            }
            *last = Some(Instant::now());
        }
        match self.0.video.update_or_get_ytdlp().await {
            Ok(prism_video::UpdateOutcome::Updated { .. }) => true,
            Ok(_) => false,
            Err(e) => {
                tracing::warn!("looking for a newer yt-dlp: {e}");
                false
            }
        }
    }

    /// Point the engine's HLS/DASH remuxer at the ffmpeg the video service resolved.
    pub async fn sync_ffmpeg_path(&self) {
        let status = self.0.video.tool_status().await;
        *self.0.ffmpeg_path.lock() = status.ffmpeg.path.clone();
        self.apply_engine_config();
    }

    /// Engine settings from the user's settings plus the resolved ffmpeg (kept across changes).
    pub(crate) fn apply_engine_config(&self) {
        let mut cfg = engine_config(&self.settings());
        if cfg.ffmpeg_path.is_none() {
            cfg.ffmpeg_path = self.0.ffmpeg_path.lock().clone();
        }
        let phone = self.on_a_phone();
        cfg.disk_reserve = phone.then_some(PHONE_RESERVE);
        cfg.writer_rest = phone.then_some(PHONE_WRITER_REST);
        self.0.engine.update_config(cfg);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pieces of a part of a video are deleted only when all of it is in the joined file.
    #[tokio::test]
    async fn a_piece_stays_when_it_cannot_be_joined() {
        let dir = tempfile::tempdir().unwrap();
        let piece = PartPiece {
            init: b"head ".to_vec(),
            from: 0,
            to: 3,
            start: 0.0,
            body: "v.piece".into(),
        };
        std::fs::write(dir.path().join("v.piece"), b"body").unwrap();
        prism_engine::pretend::full(dir.path(), true);
        let lost = join_piece(dir.path(), "v.mp4", &piece).await.unwrap_err();
        assert!(lost.downcast_ref::<NoRoom>().is_some(), "{lost:?}");
        assert!(dir.path().join("v.piece").exists());
        prism_engine::pretend::full(dir.path(), false);
        join_piece(dir.path(), "v.mp4", &piece).await.unwrap();
        let joined = std::fs::read(dir.path().join("v.mp4")).unwrap();
        assert_eq!(joined, b"head body");
        assert!(!dir.path().join("v.piece").exists());
    }

    #[test]
    fn the_video_window_chooses_subtitle_files_for_one_video() {
        // #108: Settings save none; the video window saves them, as SRT or as the site gives them.
        let settings = Settings::default();
        let item = DownloadItem::default();
        let o = output_options(&serde_json::json!({}), &item, &settings);
        assert!(!o.write_subtitles);
        assert_eq!(o.subtitle_format, SubtitleFiles::Srt);
        let spec =
            serde_json::json!({"options": {"writeSubtitles": true, "subtitleFormat": "original"}});
        let o = output_options(&spec, &item, &settings);
        assert!(o.write_subtitles);
        assert_eq!(o.subtitle_format, SubtitleFiles::Original);
    }

    #[test]
    fn only_errors_a_newer_ytdlp_fixes_ask_for_one() {
        for yes in [
            "yt-dlp failed (exit code 1): unable to download video data: HTTP Error 403: Forbidden",
            "yt-dlp failed (exit code 1): [youtube] x: Unable to extract; please report this issue \
             on https://github.com/yt-dlp/yt-dlp/issues . Confirm you are on the latest version",
        ] {
            assert!(outdated_ytdlp(yes), "{yes}");
        }
        for no in [
            "yt-dlp failed (exit code 1): [youtube] x: Video unavailable",
            "yt-dlp failed (exit code 1): HTTP Error 404: Not Found",
            "server answered HTTP error 403",
            "Not enough free disk space to put the video together",
        ] {
            assert!(!outdated_ytdlp(no), "{no}");
        }
    }

    #[test]
    fn auto_generated_subtitles_follow_the_setting_and_the_window() {
        // #257: YouTube's automatic captions were never asked for.
        let item = DownloadItem::default();
        let mut settings = Settings::default();
        assert!(!output_options(&serde_json::json!({}), &item, &settings).auto_subtitles);
        settings.video.auto_subtitles = true;
        assert!(output_options(&serde_json::json!({}), &item, &settings).auto_subtitles);
        let spec = serde_json::json!({"options": {"autoSubtitles": false}});
        assert!(!output_options(&spec, &item, &settings).auto_subtitles);
    }

    #[test]
    fn the_probe_cache_stays_small() {
        // #186: every probed page was kept for good.
        let mut probes = HashMap::new();
        for i in 0..100 {
            remember_probe(
                &mut probes,
                &format!("https://v/{i}"),
                serde_json::json!({ "i": i }),
            );
        }
        assert_eq!(probes.len(), PROBE_CACHE_MAX);
        assert!(probes.contains_key("https://v/99"), "the newest stays");
        assert!(!probes.contains_key("https://v/0"), "the oldest goes");
        // Probing a kept page again replaces it without evicting another.
        remember_probe(
            &mut probes,
            "https://v/99",
            serde_json::json!({ "i": "again" }),
        );
        assert_eq!(probes.len(), PROBE_CACHE_MAX);
        assert_eq!(probes["https://v/99"].1["i"], "again");
        // Expired ones go first.
        let old = SystemTime::now() - PROBE_KEEP - Duration::from_secs(1);
        probes.insert("https://old".into(), (old, serde_json::Value::Null));
        remember_probe(&mut probes, "https://new", serde_json::Value::Null);
        assert!(!probes.contains_key("https://old"));
    }

    #[test]
    fn a_playlist_quality_picks_that_height_or_the_closest_below() {
        // #99: playlists offer 480p and 360p too; each video gets the preset's height or less.
        let video = |id: &str, h: u32| Choice {
            id: id.into(),
            kind: ChoiceKind::Video,
            height: Some(h),
            ..Default::default()
        };
        let choices = [
            video("a", 1080),
            video("b", 720),
            video("c", 480),
            video("d", 240),
        ];
        let preset = |h: u32| video(&format!("v{h}"), h);
        let settings = Settings::default();
        let pick = |h: u32| {
            pick_choice(&choices, Some(&preset(h)), &settings)
                .unwrap()
                .id
        };
        assert_eq!(pick(1080), "a");
        assert_eq!(pick(720), "b");
        assert_eq!(pick(480), "c");
        assert_eq!(pick(360), "d");
    }

    #[tokio::test]
    async fn a_job_that_panics_ends_with_an_error() {
        assert_eq!(caught(async { Ok(1) }).await.unwrap(), 1);
        let bug = async {
            tokio::task::yield_now().await;
            let odd = "odd".parse::<u8>();
            Ok(odd.expect("a number"))
        };
        assert_eq!(caught(bug).await.unwrap_err().to_string(), CRASHED);
    }

    /// The sizes in a .torrent can be anything.
    #[test]
    fn nonsense_sizes_of_a_torrent_do_not_add_up_to_a_small_one() {
        let file = |index, size| prism_torrent::TorrentFile {
            index,
            path: format!("{index}.bin"),
            size,
        };
        let meta = prism_torrent::TorrentMeta {
            info_hash: "00".repeat(20),
            name: "t".into(),
            total_size: 2,
            files: vec![file(0, u64::MAX), file(1, 3)],
        };
        let dir = tempfile::tempdir().unwrap();
        let item = DownloadItem {
            save_dir: dir.path().to_path_buf(),
            ..Default::default()
        };
        assert_eq!(torrent_space_needed(&item, &meta, None), u64::MAX);
        assert_eq!(torrent_space_needed(&item, &meta, Some(&[1])), 3);
    }

    /// A download starts over only when its data is really gone.
    #[cfg(unix)]
    #[test]
    fn data_that_cannot_be_read_now_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let state = |part: &str| -> ResumeState {
            serde_json::from_value(serde_json::json!({
                "version": prism_engine::RESUME_STATE_VERSION,
                "kind": "http",
                "url": "http://site.example/a",
                "part_path": dir.path().join(part),
                "final_path": dir.path().join("a"),
                "total_size": 10,
                "resumable": true,
                "segments": [{"start": 0, "pos": 5, "end": 10}],
            }))
            .unwrap()
        };
        assert!(data_is_gone(&state("missing.prismpart")));
        // It leads only to itself: the system can't say what is there.
        let odd = dir.path().join("odd.prismpart");
        std::os::unix::fs::symlink(&odd, &odd).unwrap();
        assert!(!data_is_gone(&state("odd.prismpart")));
    }

    #[test]
    fn a_video_is_put_together_only_with_room_for_it() {
        // #49: 8 GB of streams on a disk with 5 GB free stop before ffmpeg fills it.
        let e = room_to_merge(8_000_000_000, Some(5_000_000_000)).unwrap_err();
        assert_eq!(
            e.to_string(),
            "Not enough free disk space to put the video together: it needs about 8.0 GB, 5.0 GB is free"
        );
        // …and that error doesn't send the download to yt-dlp (which would fetch it all again).
        let any: anyhow::Error = e.into();
        assert!(any.downcast_ref::<NotEnoughSpace>().is_some());
        assert!(room_to_merge(8_000_000_000, Some(9_000_000_000)).is_ok());
        assert!(room_to_merge(8_000_000_000, None).is_ok());
    }

    #[test]
    fn checksum_parsing() {
        assert!(matches!(
            parse_checksum("sha256:ABCDEF01").map(|c| c.algo),
            Some(prism_engine::ChecksumAlgo::Sha256)
        ));
        assert!(matches!(
            parse_checksum(&"a".repeat(32)).map(|c| c.algo),
            Some(prism_engine::ChecksumAlgo::Md5)
        ));
        assert!(parse_checksum("md5:not-hex").is_none());
    }

    #[test]
    fn request_json_roundtrips_into_engine_request() {
        let n = NewItem {
            url: "https://example.com/a.zip".into(),
            cookies: Some("a=b".into()),
            headers: vec![
                ("Range".into(), "bytes=0-".into()),
                ("X-Test".into(), "1".into()),
            ],
            username: Some("u".into()),
            password: Some("p".into()),
            checksum: Some("sha1:".to_string() + &"0".repeat(40)),
            ..Default::default()
        };
        let v = request_json(&n, &Settings::default());
        let req: DownloadRequest = serde_json::from_value(v).unwrap();
        assert_eq!(req.headers, vec![("X-Test".to_string(), "1".to_string())]);
        assert_eq!(req.cookies.as_deref(), Some("a=b"));
        assert!(req.auth.is_some());
        assert!(req.checksum.is_some());
    }

    #[test]
    fn proxy_mapping() {
        let mut s = Settings::default();
        s.proxy.mode = ProxyMode::Socks5;
        s.proxy.address = "127.0.0.1:1080".into();
        assert!(
            matches!(proxy_config(&s), ProxyConfig::Socks5 { url, .. } if url == "socks5h://127.0.0.1:1080")
        );
        s.proxy.mode = ProxyMode::None;
        assert_eq!(proxy_config(&s), ProxyConfig::None);
    }

    /// #381: the updater gets the proxy set in Settings › Proxy, except for bypassed hosts.
    #[test]
    fn updater_proxy_follows_settings() {
        let url = Url::parse("https://github.com/x/latest.json").unwrap();
        let mut s = Settings::default();
        assert_eq!(explicit_proxy_url(&s, &url), None);
        s.proxy.mode = ProxyMode::Http;
        s.proxy.address = "proxy.example:3128".into();
        s.proxy.username = "user".into();
        s.proxy.password = "p w".into();
        assert_eq!(
            explicit_proxy_url(&s, &url).as_deref(),
            Some("http://user:p%20w@proxy.example:3128/")
        );
        s.proxy.mode = ProxyMode::Socks5;
        assert_eq!(
            explicit_proxy_url(&s, &url).as_deref(),
            Some("socks5h://user:p%20w@proxy.example:3128")
        );
        s.proxy.bypass = vec!["github.com".into()];
        assert_eq!(explicit_proxy_url(&s, &url), None);
        s.proxy.bypass.clear();
        s.proxy.mode = ProxyMode::System;
        assert_eq!(explicit_proxy_url(&s, &url), None);
    }

    /// #363: the torrent session uses a SOCKS5 proxy only when asked, as `socks5://`.
    #[test]
    fn torrent_proxy_only_socks5_and_only_when_asked() {
        let mut s = Settings::default();
        s.proxy.mode = ProxyMode::Socks5;
        s.proxy.address = "proxy.example:1080".into();
        assert_eq!(torrent_proxy_url(&s), None);
        s.proxy.torrents = true;
        assert_eq!(
            torrent_proxy_url(&s).as_deref(),
            Some("socks5://proxy.example:1080")
        );
        s.proxy.username = "user".into();
        s.proxy.password = "secret".into();
        assert_eq!(
            torrent_proxy_url(&s).as_deref(),
            Some("socks5://user:secret@proxy.example:1080")
        );
        // No port: nothing librqbit could connect to.
        s.proxy.address = "proxy.example".into();
        assert_eq!(torrent_proxy_url(&s), None);
        // HTTP proxies don't carry BitTorrent.
        s.proxy.mode = ProxyMode::Http;
        s.proxy.address = "proxy.example:3128".into();
        assert_eq!(torrent_proxy_url(&s), None);
    }

    /// #262: yt-dlp gets the proxy's user name and password inside its URL, and a host on the
    /// bypass list connects directly (downloads and videos alike).
    #[test]
    fn proxy_login_and_bypass() {
        let mut s = Settings::default();
        s.proxy.mode = ProxyMode::Socks5;
        s.proxy.address = "proxy.example:1080".into();
        assert_eq!(
            video_options(&s).proxy.as_deref(),
            Some("socks5h://proxy.example:1080")
        );
        s.proxy.username = "user".into();
        s.proxy.password = "p@ss word".into();
        assert_eq!(
            video_options(&s).proxy.as_deref(),
            Some("socks5h://user:p%40ss%20word@proxy.example:1080")
        );
        s.proxy.mode = ProxyMode::Http;
        s.proxy.address = "http://proxy.example:3128".into();
        assert_eq!(
            video_options(&s).proxy.as_deref(),
            Some("http://user:p%40ss%20word@proxy.example:3128/")
        );

        s.proxy.bypass = vec!["*.lan".into(), "x.com".into()];
        assert_eq!(video_options(&s).proxy_bypass, s.proxy.bypass);
        let url = |u: &str| Url::parse(u).unwrap();
        assert_eq!(
            proxy_for(&s, &url("http://nas.lan/a.zip")),
            ProxyConfig::None
        );
        assert_eq!(
            proxy_for(&s, &url("https://video.x.com/v.mp4")),
            ProxyConfig::None
        );
        assert!(matches!(
            proxy_for(&s, &url("https://example.com/a.zip")),
            ProxyConfig::Http { .. }
        ));
        // Only the listed sites (#486), and what is linked from them. The bypass list still wins.
        s.proxy.only_for = vec!["example.com".into()];
        let through = |s: &Settings, u: &str, page: Option<&str>| {
            matches!(proxy_for_linked(s, &url(u), page), ProxyConfig::Http { .. })
        };
        assert!(
            through(&s, "https://other.org/a.zip", None),
            "not switched on"
        );
        s.proxy.only_listed = true;
        assert_eq!(video_options(&s).proxy_only, s.proxy.only_for);
        assert!(through(&s, "https://cdn.example.com/a.zip", None));
        assert!(!through(&s, "https://other.org/a.zip", None));
        let page = Some("https://example.com/watch");
        assert!(through(&s, "https://other.org/a.zip", page));
        assert!(!through(&s, "http://nas.lan/a.zip", page));
        assert!(!through(
            &s,
            "https://other.org/a.zip",
            Some("https://third.net/")
        ));
        s.proxy.only_for = vec![" ".into()];
        assert!(
            through(&s, "https://other.org/a.zip", None),
            "an empty list = all"
        );
        // The system proxy keeps its own exceptions.
        s.proxy.mode = ProxyMode::System;
        assert_eq!(
            proxy_for(&s, &url("http://nas.lan/a.zip")),
            ProxyConfig::System
        );
    }

    /// yt-dlp asks SponsorBlock before the download: the row said "Processing" with nothing there.
    #[test]
    fn a_video_is_processed_only_after_it_is_downloaded() {
        let mut state = VideoState {
            status: Status::Connecting,
            ..Default::default()
        };
        let mut after = |stage| {
            state.follow(&YtProgress {
                stage,
                ..Default::default()
            });
            state.status
        };
        assert_eq!(after(Stage::SponsorBlock), Status::Connecting);
        assert_eq!(after(Stage::EmbeddingThumbnail), Status::Connecting);
        assert_eq!(after(Stage::Downloading), Status::Downloading);
        assert_eq!(after(Stage::SponsorBlock), Status::Processing);
        assert_eq!(after(Stage::Merging), Status::Processing);
        assert_eq!(state.detail.as_deref(), Some("Merging video and audio"));
    }

    #[test]
    fn peer_speeds_come_from_two_measurements() {
        let peer = |address: &str, downloaded: u64| prism_torrent::TorrentPeer {
            address: address.into(),
            client: None,
            downloaded,
        };
        let t0 = Instant::now();
        let mut r = PeerRates::default();
        r.update(t0, &[peer("a:1", 1000)]);
        assert!(r.speed.is_empty());
        // Too soon after the last one: the speeds stay.
        r.update(t0 + Duration::from_millis(100), &[peer("a:1", 9000)]);
        assert!(r.speed.is_empty());
        r.update(
            t0 + Duration::from_secs(2),
            &[peer("a:1", 5000), peer("b:2", 700)],
        );
        assert_eq!(r.speed.get("a:1"), Some(&2000));
        // A peer seen for the first time has no speed yet.
        assert_eq!(r.speed.get("b:2"), None);
        r.update(
            t0 + Duration::from_secs(3),
            &[peer("a:1", 5000), peer("b:2", 1700)],
        );
        assert_eq!((r.speed["a:1"], r.speed["b:2"]), (0, 1000));
    }
}
