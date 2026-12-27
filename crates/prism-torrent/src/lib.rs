//! BitTorrent and magnet-link downloads for Prism, built on `librqbit`.
//!
//! The session persists its state (with fast-resume) in a folder owned by Prism, so
//! torrents survive restarts without re-hashing. Torrents are addressed by their
//! info-hash (hex), which the app core stores with the download item.

use anyhow::{Context, Result};
use librqbit::api::TorrentIdOrHash;
use librqbit::limits::LimitsConfig;
use librqbit::{
    AddTorrent, AddTorrentOptions, AddTorrentResponse, ConnectionOptions, ManagedTorrent,
    PeerConnectionOptions, Session, SessionOptions, SessionPersistenceConfig, TorrentStatsState,
    ValidatedTorrentMetaV1Info,
};
use librqbit::{ListenerMode, ListenerOptions};
use std::str::FromStr;
use std::time::{Duration, Instant};

/// How long a peer may say nothing before Prism hangs up. A seeder keeps most of its peers
/// choked and sends them only a keep-alive every two minutes (BEP 3); librqbit's 10 s default
/// dropped every one of them, and called it again only after 10 s, then a minute, then six,
/// so a torrent with few peers stopped after a minute or two until it was paused and resumed.
const PEER_SILENCE: Duration = Duration::from_secs(150);

/// The port Prism listens on for peers when it is free (librqbit's own default).
const LISTEN_PORT: u16 = 4240;

/// uTP (over UDP) next to TCP: many peers prefer it, and some speak nothing else; librqbit calls
/// peers over uTP only while it listens for it. Not on Windows: there an ICMP "port unreachable"
/// for an earlier send makes the next receive fail (WSAECONNRESET), and librqbit-utp 0.7 then
/// stops its dispatcher for good, logging "dispatcher dead" every 10 s.
const LISTENER_MODE: ListenerMode = if cfg!(windows) {
    ListenerMode::TcpOnly
} else {
    ListenerMode::TcpAndUtp
};

type ManagedTorrentHandle = Arc<ManagedTorrent>;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::net::{Ipv6Addr, SocketAddr};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// Where a torrent comes from.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", content = "value", rename_all = "camelCase")]
pub enum TorrentSource {
    /// `magnet:?xt=...` link or an `http(s)://.../x.torrent` URL.
    Url(String),
    /// Raw `.torrent` file contents.
    #[serde(with = "serde_bytes_b64")]
    File(Vec<u8>),
}

impl TorrentSource {
    /// What librqbit is given, with `extra` trackers next to the torrent's own: written into a
    /// magnet link (librqbit reads custom trackers only for torrent files), else returned for
    /// [`AddTorrentOptions::trackers`].
    fn to_add(&self, extra: &[String]) -> (AddTorrent<'static>, Option<Vec<String>>) {
        let extra = (!extra.is_empty()).then(|| extra.to_vec());
        match self {
            TorrentSource::Url(u) if is_magnet(u) => (
                AddTorrent::from_url(magnet_with_trackers(u, extra.as_deref().unwrap_or(&[]))),
                None,
            ),
            TorrentSource::Url(u) => (AddTorrent::from_url(u.clone()), extra),
            TorrentSource::File(b) => (AddTorrent::from_bytes(b.clone()), extra),
        }
    }

    /// The torrent's info-hash, when the source itself says it (a `.torrent` file, a magnet
    /// link); `None` for a link to a `.torrent` file.
    pub fn info_hash(&self) -> Option<String> {
        match self {
            TorrentSource::Url(u) if is_magnet(u) => librqbit::Magnet::parse(u.trim())
                .ok()?
                .as_id20()
                .map(|id| id.as_string()),
            TorrentSource::Url(_) => None,
            TorrentSource::File(b) => librqbit::torrent_from_bytes(b)
                .ok()
                .map(|t| t.info_hash.as_string()),
        }
    }

    /// A `.torrent` file's layout, read without a session.
    pub fn file_layout(&self) -> Option<TorrentMeta> {
        let TorrentSource::File(b) = self else {
            return None;
        };
        let t = librqbit::torrent_from_bytes(b).ok()?;
        let info = t.info.data.validate().ok()?;
        Some(meta_from_info(t.info_hash.as_string(), &info))
    }
}

fn is_magnet(url: &str) -> bool {
    url.trim_start()
        .get(..7)
        .is_some_and(|s| s.eq_ignore_ascii_case("magnet:"))
}

/// The magnet link with a `tr` parameter for each tracker of `extra` it doesn't name yet.
fn magnet_with_trackers(magnet: &str, extra: &[String]) -> String {
    let mut out = magnet.trim().to_string();
    for tracker in extra {
        let tr = format!("tr={}", encode_component(tracker));
        if out.contains(&tr) || out.contains(&format!("tr={tracker}")) {
            continue;
        }
        out.push(if out.contains('?') { '&' } else { '?' });
        out.push_str(&tr);
    }
    out
}

/// Percent-encodes everything but the unreserved characters (RFC 3986), for a query value.
fn encode_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TorrentFile {
    pub index: usize,
    pub path: String,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TorrentMeta {
    pub info_hash: String,
    pub name: String,
    pub total_size: u64,
    pub files: Vec<TorrentFile>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TorrentState {
    Initializing,
    Downloading,
    Seeding,
    Paused,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TorrentProgress {
    pub state: TorrentState,
    pub downloaded: u64,
    pub uploaded: u64,
    pub total: u64,
    /// Bytes per second.
    pub download_speed: u64,
    pub upload_speed: u64,
    /// Peers connected now.
    pub peers: u32,
    /// Peers the torrent knows of (from trackers, the DHT and other peers): the connected
    /// ones, the ones being called or waiting to be called again, and the ones not needed now.
    /// The number in brackets other clients show next to the connected peers.
    pub peers_known: u32,
    pub eta_secs: Option<u64>,
    pub finished: bool,
    pub error: Option<String>,
    pub name: Option<String>,
}

/// Which pieces of a torrent are downloaded, for the file map (#176).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct TorrentPieces {
    pub total: u32,
    pub done: u32,
    /// Bytes per piece (the last one can be shorter).
    pub piece_size: u32,
    /// The pieces in equal runs, in order: the share (0..=1) of each run already downloaded.
    pub map: Vec<f32>,
}

/// A peer the torrent is connected to.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct TorrentPeer {
    /// `ip:port`.
    pub address: String,
    /// The client it announced (`qBittorrent 5.1.2`), when it did.
    pub client: Option<String>,
    /// Bytes received from it so far.
    pub downloaded: u64,
}

/// A running BitTorrent session.
pub struct TorrentEngine {
    session: Arc<Session>,
    /// Metadata `inspect` resolved for URL sources (magnets, .torrent links), so `add` knows
    /// the torrent's layout without resolving it a second time.
    inspected: Mutex<HashMap<String, TorrentMeta>>,
    /// Trackers added to every torrent next to its own (the user's list, #175).
    extra_trackers: Mutex<Vec<String>>,
    /// The number the next torrent gets in the session. librqbit picks "the highest saved one
    /// plus one" itself, then waits: torrents added at the same moment got the same number, and
    /// all but the first were answered with the first one's torrent (#434).
    next_id: AtomicUsize,
}

impl TorrentEngine {
    /// Start the session. `state_dir` holds persistence; `default_output` is used when
    /// a torrent is added without an explicit folder. Saved torrents for which `keep` says no
    /// (finished or forgotten downloads) are dropped before the session loads them: loading one
    /// opens its files and creates the ones that were deleted, full size (#82).
    ///
    /// `proxy` (`socks5://[user:password@]host:port`) carries the connections to peers and the
    /// HTTP trackers' requests (#363). A session that won't start with it starts without.
    ///
    /// `port`: where peers call, for a port opened in the router or by a VPN; 0 = Prism's own.
    pub async fn start(
        state_dir: &Path,
        default_output: PathBuf,
        keep: &(dyn Fn(&str) -> bool + Send + Sync),
        proxy: Option<String>,
        port: u16,
    ) -> Result<Self> {
        std::fs::create_dir_all(state_dir).context("create torrent state dir")?;
        prepare_saved(state_dir, keep);
        if let Some(url) = proxy {
            match Self::start_with(state_dir, default_output.clone(), Some(url), port).await {
                Ok(engine) => return Ok(engine),
                Err(e) => tracing::warn!("torrent session didn't start with the proxy: {e:#}"),
            }
        }
        Self::start_with(state_dir, default_output, None, port).await
    }

    async fn start_with(
        state_dir: &Path,
        default_output: PathBuf,
        proxy: Option<String>,
        port: u16,
    ) -> Result<Self> {
        let opts = |listen| SessionOptions {
            connect: proxy.clone().map(|url| ConnectionOptions {
                proxy_url: Some(url),
                ..Default::default()
            }),
            listen,
            fastresume: true,
            persistence: Some(SessionPersistenceConfig::Json {
                folder: Some(state_dir.to_path_buf()),
            }),
            client_name_and_version: Some(format!("Prism/{}", env!("CARGO_PKG_VERSION"))),
            ..Default::default()
        };
        let listener = |port| ListenerOptions {
            mode: LISTENER_MODE,
            listen_addr: (Ipv6Addr::UNSPECIFIED, port).into(),
            enable_upnp_port_forwarding: true,
            ..Default::default()
        };
        let port = if port == 0 { LISTEN_PORT } else { port };
        Self::listening(default_output, port, opts, listener).await
    }

    /// A session that peers can call: without it, Prism reaches only the peers that accept
    /// calls themselves, and the port it gives the trackers leads nowhere. It listens on
    /// `port`, else on a port the system picks (another program has it), else not
    /// at all, rather than not starting.
    async fn listening(
        default_output: PathBuf,
        port: u16,
        opts: impl Fn(Option<ListenerOptions>) -> SessionOptions,
        listener: impl Fn(u16) -> ListenerOptions,
    ) -> Result<Self> {
        let mut failed = None;
        for port in [Some(port), Some(0), None] {
            match Self::with_options(default_output.clone(), opts(port.map(&listener))).await {
                Ok(engine) => return Ok(engine),
                Err(e) => {
                    tracing::warn!("torrent session didn't start, listening on {port:?}: {e:#}");
                    failed = Some(e);
                }
            }
        }
        Err(failed.expect("tried to start"))
    }

    /// Where peers can call this session, if it listens.
    pub fn listen_addr(&self) -> Option<SocketAddr> {
        self.session.listen_addr()
    }

    /// A session that never touches the network (no DHT, trackers, listening or local
    /// discovery) and keeps no state: for tests.
    #[doc(hidden)]
    pub async fn start_offline(default_output: PathBuf) -> Result<Self> {
        let opts = SessionOptions {
            dht: None,
            disable_trackers: true,
            disable_local_service_discovery: true,
            listen: None,
            persistence: None,
            ..Default::default()
        };
        Self::with_options(default_output, opts).await
    }

    /// [`Self::start_offline`] with the state kept in `state_dir`, as [`Self::start`] does: for
    /// tests of what survives a restart.
    #[doc(hidden)]
    pub async fn start_offline_saved(
        state_dir: &Path,
        default_output: PathBuf,
        keep: &(dyn Fn(&str) -> bool + Send + Sync),
    ) -> Result<Self> {
        std::fs::create_dir_all(state_dir).context("create torrent state dir")?;
        prepare_saved(state_dir, keep);
        let opts = SessionOptions {
            dht: None,
            disable_trackers: true,
            disable_local_service_discovery: true,
            listen: None,
            fastresume: true,
            persistence: Some(SessionPersistenceConfig::Json {
                folder: Some(state_dir.to_path_buf()),
            }),
            ..Default::default()
        };
        Self::with_options(default_output, opts).await
    }

    async fn with_options(default_output: PathBuf, mut opts: SessionOptions) -> Result<Self> {
        let next_id = match &opts.persistence {
            Some(SessionPersistenceConfig::Json { folder: Some(dir) }) => first_free_id(dir),
            _ => 0,
        };
        let proxy_url = opts.connect.take().and_then(|c| c.proxy_url);
        opts.connect = Some(ConnectionOptions {
            proxy_url,
            peer_opts: Some(PeerConnectionOptions {
                read_write_timeout: Some(PEER_SILENCE),
                ..Default::default()
            }),
            ..Default::default()
        });
        let session = Session::new_with_opts(default_output, opts)
            .await
            .context("start torrent session")?;
        Ok(Self {
            session,
            inspected: Mutex::new(HashMap::new()),
            extra_trackers: Mutex::new(Vec::new()),
            next_id: AtomicUsize::new(next_id),
        })
    }

    /// Trackers to add to the torrents added from now on, next to their own. A private torrent
    /// keeps only its own tracker: librqbit drops the others for it.
    pub fn set_extra_trackers(&self, trackers: Vec<String>) {
        *self
            .extra_trackers
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = trackers;
    }

    fn extra_trackers(&self) -> Vec<String> {
        self.extra_trackers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Read a torrent's metadata (resolving a magnet via DHT/trackers) without downloading.
    pub async fn inspect(&self, source: &TorrentSource) -> Result<TorrentMeta> {
        let (add, trackers) = source.to_add(&self.extra_trackers());
        let opts = AddTorrentOptions {
            list_only: true,
            trackers,
            ..Default::default()
        };
        let resp = self.session.add_torrent(add, Some(opts)).await?;
        let meta = match resp {
            AddTorrentResponse::ListOnly(list) => {
                meta_from_info(list.info_hash.as_string(), &list.info)
            }
            AddTorrentResponse::AlreadyManaged(_, handle)
            | AddTorrentResponse::Added(_, handle) => {
                meta_from_handle(&handle).context("torrent metadata not resolved yet")?
            }
        };
        if let TorrentSource::Url(url) = source {
            let mut seen = self.inspected.lock().unwrap_or_else(|e| e.into_inner());
            if seen.len() >= 64 {
                seen.clear();
            }
            seen.insert(url.clone(), meta.clone());
        }
        Ok(meta)
    }

    /// The torrent's file layout: from `inspect`'s cache for URL sources, else resolved now
    /// (instant for `.torrent` bytes). A magnet asked about twice is fetched from peers once.
    pub async fn layout(&self, source: &TorrentSource) -> Result<TorrentMeta> {
        if let TorrentSource::Url(url) = source {
            let seen = self.inspected.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(meta) = seen.get(url) {
                return Ok(meta.clone());
            }
        }
        self.inspect(source).await
    }

    /// Add (or re-attach to) a torrent and return its info-hash. A torrent with several
    /// files goes into its own folder inside `output_folder` (see [`content_path`]), like in
    /// other clients; a single file goes straight into `output_folder`.
    pub async fn add(
        &self,
        source: &TorrentSource,
        output_folder: &Path,
        only_files: Option<Vec<usize>>,
        paused: bool,
    ) -> Result<String> {
        self.add_inner(source, output_folder, only_files, paused, None, false)
            .await
    }

    /// [`Self::add`], straight into `output_folder` when `flat` (#487): a torrent with several
    /// files gets no folder of its own. The caller makes sure nothing there has their names.
    pub async fn add_to(
        &self,
        source: &TorrentSource,
        output_folder: &Path,
        only_files: Option<Vec<usize>>,
        paused: bool,
        flat: bool,
    ) -> Result<String> {
        self.add_inner(source, output_folder, only_files, paused, None, flat)
            .await
    }

    /// [`Self::add`] with peers to connect to next to the ones the trackers and the DHT name:
    /// for tests, whose sessions find no peers by themselves.
    #[doc(hidden)]
    pub async fn add_with_peers(
        &self,
        source: &TorrentSource,
        output_folder: &Path,
        only_files: Option<Vec<usize>>,
        paused: bool,
        peers: Option<Vec<SocketAddr>>,
    ) -> Result<String> {
        self.add_inner(source, output_folder, only_files, paused, peers, false)
            .await
    }

    async fn add_inner(
        &self,
        source: &TorrentSource,
        output_folder: &Path,
        only_files: Option<Vec<usize>>,
        paused: bool,
        peers: Option<Vec<SocketAddr>>,
        flat: bool,
    ) -> Result<String> {
        let meta = self.layout(source).await?;
        // The session writes every file of the torrent (picked or not) at the folder joined
        // with its path. librqbit refuses `..` and separators in a path, but on Windows a part
        // such as `C:x` is a drive and the joined path leaves the folder (GHSA-p4jr-mgjh-7vfr).
        if let Some(f) = meta.files.iter().find(|f| !stays_inside(&f.path)) {
            anyhow::bail!(
                "the torrent names a file outside its folder ({}); it was not added",
                f.path
            );
        }
        let folder = files_root(output_folder, &meta, flat);
        let (add, trackers) = source.to_add(&self.extra_trackers());
        let opts = AddTorrentOptions {
            paused,
            only_files,
            output_folder: Some(folder.to_string_lossy().into_owned()),
            overwrite: true,
            trackers,
            initial_peers: peers,
            preferred_id: Some(self.next_id.fetch_add(1, Ordering::Relaxed)),
            ..Default::default()
        };
        let resp = self.session.add_torrent(add, Some(opts)).await?;
        let handle = resp.into_handle().context("torrent was not added")?;
        let hash = handle.info_hash().as_string();
        // Never tie a download to a torrent that isn't its own.
        if hash != meta.info_hash {
            anyhow::bail!("the torrent could not be added; try again");
        }
        Ok(hash)
    }

    fn handle(&self, info_hash: &str) -> Option<ManagedTorrentHandle> {
        let id = librqbit::dht::Id20::from_str(info_hash).ok()?;
        self.session.get(TorrentIdOrHash::Hash(id))
    }

    pub fn is_managed(&self, info_hash: &str) -> bool {
        self.handle(info_hash).is_some()
    }

    pub fn meta(&self, info_hash: &str) -> Option<TorrentMeta> {
        self.handle(info_hash).and_then(|h| meta_from_handle(&h))
    }

    pub fn progress(&self, info_hash: &str) -> Option<TorrentProgress> {
        let handle = self.handle(info_hash)?;
        let stats = handle.stats();
        let live = stats.live.as_ref();
        let mib = |mbps: f64| (mbps * 1024.0 * 1024.0).max(0.0) as u64;
        let state = match stats.state {
            TorrentStatsState::Initializing { .. } => TorrentState::Initializing,
            TorrentStatsState::Paused => TorrentState::Paused,
            TorrentStatsState::Error => TorrentState::Error,
            TorrentStatsState::Live if stats.finished => TorrentState::Seeding,
            TorrentStatsState::Live => TorrentState::Downloading,
        };
        let download_speed = live.map(|l| mib(l.download_speed.mbps)).unwrap_or(0);
        let remaining = stats.total_bytes.saturating_sub(stats.progress_bytes);
        Some(TorrentProgress {
            state,
            downloaded: stats.progress_bytes,
            uploaded: stats.uploaded_bytes,
            total: stats.total_bytes,
            download_speed,
            upload_speed: live.map(|l| mib(l.upload_speed.mbps)).unwrap_or(0),
            peers: live.map(|l| l.snapshot.peer_stats.live).unwrap_or(0),
            peers_known: live
                .map(|l| {
                    let p = &l.snapshot.peer_stats;
                    p.queued + p.connecting + p.live + p.dead + p.not_needed
                })
                .unwrap_or(0),
            eta_secs: (download_speed > 0 && !stats.finished).then(|| remaining / download_speed),
            finished: stats.finished,
            error: stats.error.clone(),
            name: handle.name(),
        })
    }

    /// Which pieces are downloaded, in at most `runs` runs. None while the torrent is starting
    /// (its metadata or the check of existing data isn't done yet).
    pub fn pieces(&self, info_hash: &str, runs: usize) -> Option<TorrentPieces> {
        let id = librqbit::dht::Id20::from_str(info_hash).ok()?;
        let api = librqbit::api::Api::new(self.session.clone(), None);
        let (have, total) = api.api_dump_haves(TorrentIdOrHash::Hash(id)).ok()?;
        let bytes = have.as_raw_slice();
        // Most significant bit first: piece 0 is the top bit of the first byte.
        let has = |i: u32| {
            bytes
                .get((i / 8) as usize)
                .is_some_and(|b| (b >> (7 - i % 8)) & 1 == 1)
        };
        let piece_size = self
            .handle(info_hash)?
            .with_metadata(|m| m.info.lengths().default_piece_length())
            .ok()?;
        Some(TorrentPieces {
            piece_size,
            ..piece_map(total, runs, has)
        })
    }

    /// How many bytes of each file (by index) are in. None while the torrent is starting.
    pub fn file_progress(&self, info_hash: &str) -> Option<Vec<u64>> {
        let files = self.handle(info_hash)?.stats().file_progress;
        (!files.is_empty()).then_some(files)
    }

    /// The peers the torrent is connected to, the ones that sent the most first.
    pub fn peers(&self, info_hash: &str) -> Vec<TorrentPeer> {
        let Some(live) = self.handle(info_hash).and_then(|h| h.live()) else {
            return Vec::new();
        };
        let mut peers: Vec<TorrentPeer> = live
            .per_peer_stats_snapshot(Default::default())
            .peers
            .into_iter()
            .map(|(address, p)| TorrentPeer {
                address,
                client: p.client_name.filter(|c| !c.trim().is_empty()),
                downloaded: p.counters.fetched_bytes,
            })
            .collect();
        peers.sort_by(|a, b| {
            b.downloaded
                .cmp(&a.downloaded)
                .then_with(|| a.address.cmp(&b.address))
        });
        peers
    }

    /// Downloads only `files` (indexes) of a torrent the session has, from now on (#314).
    pub async fn set_only_files(&self, info_hash: &str, files: &[usize]) -> Result<()> {
        let handle = self.handle(info_hash).context("unknown torrent")?;
        let files = files.iter().copied().collect();
        self.session.update_only_files(&handle, &files).await
    }

    /// The order set by [`Self::set_priorities`], if any.
    pub fn file_order(&self, info_hash: &str) -> Option<Vec<usize>> {
        self.handle(info_hash)?.file_order()
    }

    /// Downloads the files `high` (indexes) before the others and `low` after them, from now on;
    /// files at the same priority go by name. The session doesn't remember it after a restart.
    pub fn set_priorities(&self, info_hash: &str, high: &[usize], low: &[usize]) -> Result<()> {
        let handle = self.handle(info_hash).context("unknown torrent")?;
        let meta = meta_from_handle(&handle).context("the torrent has no metadata yet")?;
        if let Some(f) = high.iter().chain(low).find(|f| **f >= meta.files.len()) {
            anyhow::bail!("not a file of this torrent: {f}");
        }
        if high.is_empty() && low.is_empty() {
            return handle.update_file_order(None);
        }
        let (high, low): (HashSet<_>, HashSet<_>) = (high.iter().collect(), low.iter().collect());
        let rank = |f: &TorrentFile| {
            if high.contains(&f.index) {
                0
            } else if low.contains(&f.index) {
                2
            } else {
                1
            }
        };
        let mut files: Vec<_> = meta
            .files
            .iter()
            .map(|f| (rank(f), Path::new(&f.path), f.index))
            .collect();
        files.sort_unstable();
        handle.update_file_order(Some(files.into_iter().map(|(.., index)| index).collect()))
    }

    pub async fn pause(&self, info_hash: &str) -> Result<()> {
        let handle = self.handle(info_hash).context("unknown torrent")?;
        self.session.pause(&handle).await
    }

    pub async fn resume(&self, info_hash: &str) -> Result<()> {
        let handle = self.handle(info_hash).context("unknown torrent")?;
        self.session.unpause(&handle).await?;
        // librqbit drops an unpause asked for while it still checks the torrent's data (as it
        // does for every saved torrent right after the session starts): the check then ends
        // Paused. Ask again once it is over, unless the torrent was paused meanwhile (#280).
        if !matches!(handle.stats().state, TorrentStatsState::Live) {
            let session = self.session.clone();
            tokio::spawn(async move {
                // Not past the session's end: a check it stopped would be waited for forever.
                let checked = tokio::select! {
                    r = handle.wait_until_initialized() => r.is_ok(),
                    _ = session.cancellation_token().cancelled() => false,
                };
                if checked
                    && !handle.is_paused()
                    && matches!(handle.stats().state, TorrentStatsState::Paused)
                    && let Err(e) = session.unpause(&handle).await
                {
                    tracing::warn!("could not resume the torrent after its check: {e:#}");
                }
            });
        }
        Ok(())
    }

    /// Pause and resume a torrent at once: it connects again to every peer it knows (also the
    /// ones it waits minutes to call again after an error) and asks the trackers and the DHT
    /// for more. What a user did by hand when a download stood still; see [`StallWatch`].
    pub async fn restart(&self, info_hash: &str) -> Result<()> {
        let handle = self.handle(info_hash).context("unknown torrent")?;
        self.session.pause(&handle).await?;
        self.session.unpause(&handle).await
    }

    /// Stop managing a torrent, optionally deleting its files. Without deleting, its files are
    /// closed and stay where they are, and the session no longer remembers it.
    pub async fn remove(&self, info_hash: &str, delete_files: bool) -> Result<()> {
        let id = librqbit::dht::Id20::from_str(info_hash)?;
        self.session
            .delete(TorrentIdOrHash::Hash(id), delete_files)
            .await
    }

    /// Global download limit in bytes/s (0 = unlimited). Upload is limited to the same
    /// value to keep the link usable while seeding.
    pub fn set_limits(&self, download_bps: u64, upload_bps: u64) {
        let nz = |v: u64| NonZeroU32::new(v.min(u32::MAX as u64) as u32);
        self.session.ratelimits.set_download_bps(nz(download_bps));
        self.session.ratelimits.set_upload_bps(nz(upload_bps));
    }

    pub async fn shutdown(&self) {
        self.session.stop().await;
    }

    /// Default limits used by tests and as a template for the app.
    pub fn default_limits() -> LimitsConfig {
        LimitsConfig::default()
    }
}

/// Tells when a downloading torrent has stood still long enough to [restart] it. The wait
/// doubles after each restart that didn't help (up to [`StallWatch::LONGEST`]), so a torrent
/// that nobody seeds isn't restarted every minute, and is back to [`StallWatch::FIRST`] once
/// data comes in again.
///
/// [restart]: TorrentEngine::restart
#[derive(Debug, Clone)]
pub struct StallWatch {
    downloaded: u64,
    since: Instant,
    wait: Duration,
}

impl StallWatch {
    pub const FIRST: Duration = Duration::from_secs(60);
    pub const LONGEST: Duration = Duration::from_secs(15 * 60);

    pub fn new(now: Instant) -> Self {
        Self {
            downloaded: 0,
            since: now,
            wait: Self::FIRST,
        }
    }

    /// Takes a progress reading; true when the torrent should be restarted now. Only a
    /// torrent that is downloading counts: one starting, checking its data, paused or done
    /// isn't stalled. Data counts as coming in while the speed isn't zero, as a piece is
    /// counted only once it is complete and checked.
    pub fn check(&mut self, now: Instant, p: &TorrentProgress) -> bool {
        let moving = p.downloaded > self.downloaded || p.download_speed > 0;
        self.downloaded = self.downloaded.max(p.downloaded);
        if p.state != TorrentState::Downloading || p.finished {
            self.since = now;
            return false;
        }
        if moving {
            self.since = now;
            self.wait = Self::FIRST;
            return false;
        }
        if now.duration_since(self.since) < self.wait {
            return false;
        }
        self.since = now;
        self.wait = (self.wait * 2).min(Self::LONGEST);
        true
    }
}

/// `total` pieces in `runs` (at most one per piece) runs of nearly equal length, each the share
/// of its pieces that `has` says are downloaded.
fn piece_map(total: u32, runs: usize, has: impl Fn(u32) -> bool) -> TorrentPieces {
    let n = runs.clamp(1, total.max(1) as usize) as u64;
    let mut map = Vec::with_capacity(n as usize);
    let mut done = 0;
    for r in 0..n {
        let from = (r * total as u64 / n) as u32;
        let to = ((r + 1) * total as u64 / n) as u32;
        let got = (from..to).filter(|&i| has(i)).count() as u32;
        done += got;
        map.push(if to > from {
            got as f32 / (to - from) as f32
        } else {
            0.0
        });
    }
    TorrentPieces {
        total,
        done,
        map,
        ..Default::default()
    }
}

/// Drops the torrents `keep` says no to from the session's saved state (librqbit's
/// `session.json` and its `<hash>.torrent` / `<hash>.bitv` files), and marks the others paused.
/// Best effort: a state it can't read is left as it is.
fn prepare_saved(state_dir: &Path, keep: &dyn Fn(&str) -> bool) {
    let db = state_dir.join("session.json");
    let Ok(text) = std::fs::read_to_string(&db) else {
        return;
    };
    let Ok(mut doc) = serde_json::from_str::<serde_json::Value>(&text) else {
        tracing::warn!("unreadable torrent session state; left as it is");
        return;
    };
    let Some(torrents) = doc.get_mut("torrents").and_then(|t| t.as_object_mut()) else {
        return;
    };
    let gone: Vec<(String, String)> = torrents
        .iter()
        .filter_map(|(id, t)| {
            let hash = t.get("info_hash")?.as_str()?.to_ascii_lowercase();
            (!keep(&hash)).then(|| (id.clone(), hash))
        })
        .collect();
    for (id, _) in &gone {
        torrents.remove(id);
    }
    // Saved as running when Prism stopped without pausing them (killed, or closed by an
    // installer), the session would start them itself: they downloaded unseen while their rows
    // said paused, and resuming one failed with "torrent is already live". Prism decides what
    // runs: a download's job resumes its own torrent. (Pausing them once loaded doesn't hold:
    // librqbit drops a pause asked for while it checks the data.)
    let mut paused = 0;
    for t in torrents.values_mut() {
        if let Some(p) = t
            .get_mut("is_paused")
            .filter(|p| p.as_bool() == Some(false))
        {
            *p = serde_json::Value::Bool(true);
            paused += 1;
        }
    }
    if gone.is_empty() && paused == 0 {
        return;
    }
    let tmp = state_dir.join("session.json.prism-tmp");
    let written = serde_json::to_vec(&doc)
        .map_err(std::io::Error::other)
        .and_then(|bytes| std::fs::write(&tmp, bytes))
        .and_then(|()| std::fs::rename(&tmp, &db));
    if let Err(e) = written {
        tracing::warn!("could not update the torrent session state: {e}");
        let _ = std::fs::remove_file(&tmp);
        return;
    }
    for (_, hash) in &gone {
        for ext in ["torrent", "bitv"] {
            let _ = std::fs::remove_file(state_dir.join(format!("{hash}.{ext}")));
        }
    }
    if !gone.is_empty() {
        tracing::info!("forgot {} finished torrents", gone.len());
    }
}

/// One more than the highest number a saved torrent has in the session.
fn first_free_id(state_dir: &Path) -> usize {
    let saved = std::fs::read_to_string(state_dir.join("session.json")).unwrap_or_default();
    serde_json::from_str::<serde_json::Value>(&saved)
        .ok()
        .and_then(|doc| {
            doc.get("torrents")?
                .as_object()?
                .keys()
                .filter_map(|id| id.parse::<usize>().ok())
                .max()
        })
        .map_or(0, |id| id + 1)
}

/// The files of `meta` (indexes) that aren't in `picked` and don't exist in `output_folder`
/// yet: the session creates every file of a torrent, the ones not asked for too.
pub fn unpicked_new_files(
    output_folder: &Path,
    meta: &TorrentMeta,
    picked: &[usize],
    flat: bool,
) -> Vec<usize> {
    let root = files_root(output_folder, meta, flat);
    meta.files
        .iter()
        .filter(|f| !picked.contains(&f.index))
        .filter(|f| stays_inside(&f.path) && !root.join(&f.path).exists())
        .map(|f| f.index)
        .collect()
}

/// Deletes the torrent's `files` (indexes) in `output_folder`, then the folders of the torrent
/// that are empty because of it. Nothing else in those folders is touched.
pub fn delete_files(output_folder: &Path, meta: &TorrentMeta, files: &[usize], flat: bool) {
    let root = files_root(output_folder, meta, flat);
    let mut folders = std::collections::BTreeSet::new();
    for f in &meta.files {
        if !files.contains(&f.index) || !stays_inside(&f.path) {
            continue;
        }
        let path = root.join(&f.path);
        if let Err(e) = std::fs::remove_file(&path)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!("could not delete a torrent's file: {e}");
        }
        let mut dir = path.parent();
        while let Some(d) = dir.filter(|d| d.starts_with(&root) && *d != output_folder) {
            folders.insert(d.to_path_buf());
            dir = d.parent();
        }
    }
    // The deepest first; a folder with anything left in it stays.
    for d in folders.iter().rev() {
        let _ = std::fs::remove_dir(d);
    }
}

/// The torrent's files in `output_folder`, those whose names stay inside it.
pub fn file_paths(output_folder: &Path, meta: &TorrentMeta, flat: bool) -> Vec<PathBuf> {
    let root = files_root(output_folder, meta, flat);
    meta.files
        .iter()
        .filter(|f| stays_inside(&f.path))
        .map(|f| root.join(&f.path))
        .collect()
}

/// The folder the paths of the torrent's files start from: `output_folder` for a single file and
/// for a torrent added without a folder of its own (`flat`).
fn files_root(output_folder: &Path, meta: &TorrentMeta, flat: bool) -> PathBuf {
    if meta.files.len() >= 2 && !flat {
        content_path(output_folder, meta)
    } else {
        output_folder.to_path_buf()
    }
}

/// Where a torrent's content ends up inside `output_folder`: its own folder (named after the
/// torrent) when it has several files, else the single file.
pub fn content_path(output_folder: &Path, meta: &TorrentMeta) -> PathBuf {
    match meta.files.as_slice() {
        // The file's name as the session writes it (a `:` is fine on Linux and macOS). A name
        // that would leave the folder (a drive on Windows, a root, `..`) is never used as is:
        // Prism deletes this path when the download is deleted with its files.
        [single] if stays_inside(&single.path) => output_folder.join(&single.path),
        [single] => output_folder.join(folder_name(&single.path)),
        _ => output_folder.join(folder_name(&meta.name)),
    }
}

/// Whether `path`, joined to a folder, names something inside it: no root, drive or `..` (on
/// this system's terms: `C:x` is a drive on Windows only), and a name, not just `.`.
fn stays_inside(path: &str) -> bool {
    use std::path::Component;
    let parts = || Path::new(path).components();
    parts().any(|c| matches!(c, Component::Normal(_)))
        && parts().all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

/// The torrent's name as a single folder name that works on every system: no path
/// separators or characters Windows refuses, no trailing dots or spaces, no device names.
fn folder_name(name: &str) -> String {
    let mut s: String = name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    while s.ends_with(['.', ' ']) {
        s.pop();
    }
    let s = s.trim_start().to_string();
    let stem = s.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit());
    match s.as_str() {
        "" | "." | ".." => "torrent".to_string(),
        _ if reserved => format!("{s}_"),
        _ => s,
    }
}

fn meta_from_handle(handle: &ManagedTorrentHandle) -> Option<TorrentMeta> {
    let hash = handle.info_hash().as_string();
    handle
        .with_metadata(|m| meta_from_info(hash.clone(), &m.info))
        .ok()
}

fn meta_from_info<B: AsRef<[u8]>>(
    info_hash: String,
    info: &ValidatedTorrentMetaV1Info<B>,
) -> TorrentMeta {
    let files = info
        .iter_file_details()
        .enumerate()
        .map(|(index, fd)| TorrentFile {
            index,
            path: fd.filename.to_pathbuf().to_string_lossy().into_owned(),
            size: fd.len,
        })
        .collect::<Vec<_>>();
    TorrentMeta {
        info_hash,
        name: info
            .name()
            .map(|n| n.to_string())
            .unwrap_or_else(|| "torrent".into()),
        total_size: files.iter().map(|f| f.size).sum(),
        files,
    }
}

/// Serialize `.torrent` bytes as base64 so sources fit in JSON columns.
mod serde_bytes_b64 {
    use serde::{Deserialize, Deserializer, Serializer};

    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

    pub fn serialize<S: Serializer>(bytes: &[u8], s: S) -> Result<S::Ok, S::Error> {
        let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
        for chunk in bytes.chunks(3) {
            let b = [
                chunk[0],
                *chunk.get(1).unwrap_or(&0),
                *chunk.get(2).unwrap_or(&0),
            ];
            let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
            for i in 0..4 {
                if i <= chunk.len() {
                    out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
                } else {
                    out.push('=');
                }
            }
        }
        s.serialize_str(&out)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        let s = String::deserialize(d)?;
        let mut out = Vec::with_capacity(s.len() / 4 * 3);
        let mut buf = 0u32;
        let mut bits = 0;
        for c in s.bytes().filter(|c| *c != b'=') {
            let v = ALPHABET
                .iter()
                .position(|a| *a == c)
                .ok_or_else(|| serde::de::Error::custom("invalid base64"))?
                as u32;
            buf = buf << 6 | v;
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                out.push((buf >> bits) as u8);
                buf &= (1 << bits) - 1;
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn piece_map_folds_pieces_into_runs() {
        let have = [0u32, 1, 2, 3, 9];
        let m = piece_map(10, 5, |i| have.contains(&i));
        assert_eq!((m.total, m.done), (10, 5));
        assert_eq!(m.map, vec![1.0, 1.0, 0.0, 0.0, 0.5]);
        // Fewer pieces than runs: one run per piece.
        let m = piece_map(3, 100, |i| i == 1);
        assert_eq!(m.map, vec![0.0, 1.0, 0.0]);
        // Uneven runs still cover every piece once.
        let m = piece_map(7, 3, |_| true);
        assert_eq!((m.done, m.map.len()), (7, 3));
        assert!(m.map.iter().all(|f| *f == 1.0));
        assert_eq!(piece_map(0, 10, |_| true).done, 0);
    }

    fn reading(state: TorrentState, downloaded: u64, speed: u64) -> TorrentProgress {
        TorrentProgress {
            state,
            downloaded,
            uploaded: 0,
            total: 1 << 30,
            download_speed: speed,
            upload_speed: 0,
            peers: 2,
            peers_known: 40,
            eta_secs: None,
            finished: false,
            error: None,
            name: None,
        }
    }

    #[test]
    fn stall_watch_restarts_a_torrent_that_stands_still() {
        use TorrentState::*;
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let mut w = StallWatch::new(t0);
        assert!(!w.check(at(0), &reading(Downloading, 100, 50_000)));
        // Speed alone counts as progress: a piece is counted once it is complete.
        assert!(!w.check(at(50), &reading(Downloading, 100, 10)));
        assert!(!w.check(at(100), &reading(Downloading, 100, 0)));
        assert!(w.check(at(110), &reading(Downloading, 100, 0)));
        // Didn't help: the next restart waits twice as long.
        assert!(!w.check(at(200), &reading(Downloading, 100, 0)));
        assert!(w.check(at(230), &reading(Downloading, 100, 0)));
        assert!(!w.check(at(400), &reading(Downloading, 100, 0)));
        assert!(w.check(at(470), &reading(Downloading, 100, 0)));
        // Data again: back to the first wait.
        assert!(!w.check(at(480), &reading(Downloading, 200, 0)));
        assert!(!w.check(at(530), &reading(Downloading, 200, 0)));
        assert!(w.check(at(540), &reading(Downloading, 200, 0)));
    }

    #[test]
    fn stall_watch_ignores_torrents_that_are_not_downloading() {
        use TorrentState::*;
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let mut w = StallWatch::new(t0);
        for (i, state) in [Initializing, Paused, Seeding, Error]
            .into_iter()
            .enumerate()
        {
            assert!(!w.check(at(100 * (i as u64 + 1)), &reading(state, 0, 0)));
        }
        // Checking existing data took long: the wait starts once it downloads.
        assert!(!w.check(at(450), &reading(Downloading, 0, 0)));
        assert!(w.check(at(510), &reading(Downloading, 0, 0)));
        let mut done = reading(Downloading, 1 << 30, 0);
        done.finished = true;
        let mut w = StallWatch::new(t0);
        assert!(!w.check(at(3600), &done));
        // The wait never grows past the longest.
        let mut w = StallWatch::new(t0);
        let mut t = 0;
        for _ in 0..10 {
            t += 3600;
            assert!(w.check(at(t), &reading(Downloading, 0, 0)));
        }
        assert_eq!(w.wait, StallWatch::LONGEST);
    }

    #[tokio::test]
    async fn listens_on_another_port_when_its_own_is_taken() {
        let dir = tempfile::tempdir().unwrap();
        let opts = |listen| SessionOptions {
            listen,
            dht: None,
            disable_trackers: true,
            disable_local_service_discovery: true,
            persistence: None,
            ..Default::default()
        };
        let local = |port| ListenerOptions {
            mode: LISTENER_MODE,
            listen_addr: (std::net::Ipv4Addr::LOCALHOST, port).into(),
            ..Default::default()
        };
        // Whoever has the port, it is taken while the session starts.
        let taken = std::net::TcpListener::bind(("127.0.0.1", LISTEN_PORT));
        let engine = TorrentEngine::listening(dir.path().to_path_buf(), LISTEN_PORT, opts, local)
            .await
            .unwrap();
        let addr = engine.listen_addr().expect("the session listens");
        assert_ne!(addr.port(), LISTEN_PORT);
        assert_ne!(addr.port(), 0);
        // Peers can call it, over TCP and (but on Windows) over uTP (UDP, on the same port).
        std::net::TcpStream::connect(addr).unwrap();
        if !cfg!(windows) {
            assert!(std::net::UdpSocket::bind(addr).is_err(), "no uTP listener");
        }
        engine.shutdown().await;
        drop(taken);
    }

    #[test]
    fn extra_trackers_go_into_a_magnet_once() {
        let hash = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=x";
        let own = format!("{hash}&tr=udp%3A%2F%2Fa.example%3A80%2Fannounce");
        let extra = vec![
            "udp://a.example:80/announce".to_string(),
            "https://b.example/announce?k=1&x=2".to_string(),
        ];
        let out = magnet_with_trackers(&own, &extra);
        let m = librqbit::Magnet::parse(&out).unwrap();
        assert_eq!(
            m.trackers,
            vec![
                "udp://a.example:80/announce".to_string(),
                "https://b.example/announce?k=1&x=2".to_string(),
            ]
        );
        assert_eq!(magnet_with_trackers(hash, &[]), hash);
        assert!(is_magnet("  MAGNET:?xt=urn:btih:00"));
        assert!(!is_magnet("https://example.com/a.torrent"));
        // Other sources hand the list to librqbit as it is.
        let (_, t) = TorrentSource::Url("https://example.com/a.torrent".into()).to_add(&extra);
        assert_eq!(t, Some(extra.clone()));
        let (_, t) = TorrentSource::Url(own).to_add(&extra);
        assert_eq!(t, None);
        let (_, t) = TorrentSource::File(vec![]).to_add(&[]);
        assert_eq!(t, None);
    }

    #[test]
    fn source_roundtrip_base64() {
        for data in [
            vec![],
            vec![1u8],
            vec![1, 2],
            vec![1, 2, 3],
            (0..=255u8).collect(),
        ] {
            let src = TorrentSource::File(data.clone());
            let json = serde_json::to_string(&src).unwrap();
            assert_eq!(serde_json::from_str::<TorrentSource>(&json).unwrap(), src);
        }
    }

    fn single(path: &str) -> TorrentMeta {
        TorrentMeta {
            info_hash: "0".repeat(40),
            name: "pack".into(),
            total_size: 1,
            files: vec![TorrentFile {
                index: 0,
                path: path.into(),
                size: 1,
            }],
        }
    }

    #[test]
    fn content_path_neutralizes_traversal_in_single_file_meta() {
        let base = Path::new("downloads");
        let mut hostile = vec!["../../evil.txt", "/etc/passwd", "..", ".", ""];
        if cfg!(windows) {
            hostile.extend([r"..\..\Windows\System32\x", "C:evil.exe", r"C:\evil.exe"]);
        }
        for raw in hostile {
            assert!(!stays_inside(raw), "{raw:?}");
            let resolved = content_path(base, &single(raw));
            assert!(resolved.starts_with(base), "{raw:?} -> {resolved:?}");
            assert_eq!(resolved.parent(), Some(base), "{raw:?} -> {resolved:?}");
        }
        // A name the session writes as it is keeps it, characters Windows refuses included
        // (they are fine on Linux and macOS, where such a torrent downloads under that name).
        for name in [
            "movie.mkv",
            "Movie: The Sequel.mkv",
            "a?b.txt",
            "CON.txt",
            "trailing.",
        ] {
            assert!(stays_inside(name), "{name:?}");
            assert_eq!(content_path(base, &single(name)), base.join(name));
        }
        assert!(stays_inside("sub/dir/file.bin"));
    }
}
