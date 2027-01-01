//! BitTorrent and magnet-link downloads for Prism, built on `librqbit`.
//!
//! The session persists its state (with fast-resume) in a folder owned by Prism, so
//! torrents survive restarts without re-hashing. Torrents are addressed by their
//! info-hash (hex), which the app core stores with the download item.

use anyhow::{Context, Result};
use librqbit::api::TorrentIdOrHash;
use librqbit::dht::DhtPersistenceConfig;
use librqbit::limits::LimitsConfig;
use librqbit::{
    AddTorrent, AddTorrentOptions, AddTorrentResponse, ConnectionOptions, DhtSessionConfig,
    ManagedTorrent, PeerConnectionOptions, Session, SessionOptions, SessionPersistenceConfig,
    TorrentStatsState, ValidatedTorrentMetaV1Info,
};
use librqbit::{ListenerMode, ListenerOptions};
use std::str::FromStr;
use std::time::{Duration, Instant};

/// How long a peer may say nothing before Prism hangs up. A seeder keeps most of its peers
/// choked and sends them only a keep-alive every two minutes (BEP 3); librqbit's 10 s default
/// dropped every one of them, and called it again only after 10 s, then a minute, then six,
/// so a torrent with few peers stopped after a minute or two until it was paused and resumed.
const PEER_SILENCE: Duration = Duration::from_secs(150);

/// What peers ask for at once.
const BLOCK: u64 = 16 << 10;

/// In the state folder while a session runs: the boot of the system it runs in.
const RUNNING: &str = "running";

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
use std::collections::HashMap;
use std::net::{Ipv6Addr, SocketAddr};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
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

/// How a session is set up. librqbit reads these only when it starts, so a change counts from the
/// next start of the session ([`Self::max_peers`] from the next torrent added).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionConfig {
    /// `socks5://[user:password@]host:port`: carries the connections to peers and the HTTP
    /// trackers' requests (#363). A session that won't start with it starts without.
    pub proxy: Option<String>,
    /// Where peers call, for a port opened in the router or by a VPN; 0 = Prism's own.
    pub port: u16,
    /// Most peers one torrent talks to at once; 0 = librqbit's own (128).
    pub max_peers: u32,
    /// The DHT: finds peers without a tracker. Off, a magnet link without trackers finds nobody.
    pub dht: bool,
    /// Asks the router to open the port (UPnP).
    pub upnp: bool,
    /// Calls out to peers on the local network (multicast).
    pub local_discovery: bool,
}

/// How the session finds peers by itself (DHT), the best way first. A torrent has other ways too,
/// so none of them may keep the session from starting.
#[derive(Debug, Clone, Copy, PartialEq)]
enum DhtTry {
    /// With what it knew the last time, on the same port.
    Saved,
    /// Another program has that port, or a second Prism.
    OtherPort,
    /// The file can't be read or written.
    Forgetful,
    Off,
}

impl DhtTry {
    const ALL: [Self; 4] = [Self::Saved, Self::OtherPort, Self::Forgetful, Self::Off];

    /// In a file of its own: librqbit's default is one for the whole user, so another program
    /// made with it had the port, and a phone has no folder for it at all.
    fn config(self, state_dir: &Path, bootstrap: Option<Vec<String>>) -> Option<DhtSessionConfig> {
        let file = DhtPersistenceConfig {
            config_filename: Some(state_dir.join("dht.json")),
            ..Default::default()
        };
        (self != Self::Off).then(|| DhtSessionConfig {
            bootstrap_addrs: bootstrap,
            port: (self != Self::Saved).then_some(0),
            persistence: (self != Self::Forgetful).then_some(file),
        })
    }
}

impl Default for SessionConfig {
    fn default() -> Self {
        Self {
            proxy: None,
            port: 0,
            max_peers: 0,
            dht: true,
            upnp: true,
            local_discovery: true,
        }
    }
}

/// A running BitTorrent session.
pub struct TorrentEngine {
    session: Arc<Session>,
    /// Metadata `inspect` resolved for URL sources (magnets, .torrent links), so `add` knows
    /// the torrent's layout without resolving it a second time.
    inspected: Mutex<HashMap<String, Inspected>>,
    /// Trackers added to every torrent next to its own (the user's list, #175).
    extra_trackers: Mutex<Vec<String>>,
    /// The number the next torrent gets in the session. librqbit picks "the highest saved one
    /// plus one" itself, then waits: torrents added at the same moment got the same number, and
    /// all but the first were answered with the first one's torrent (#434).
    next_id: AtomicUsize,
    /// Most peers for each torrent added from now on (0 = librqbit's own).
    max_peers: AtomicU32,
    /// A torrent is paused, resumed, changed or removed one after another: librqbit writes one
    /// down after pausing it, so one removed meanwhile was back among the saved ones.
    changes: Arc<tokio::sync::Mutex<()>>,
    /// Where the session notes that it runs (see [`note_running`]); `None` without saved state.
    state_dir: Option<PathBuf>,
}

impl TorrentEngine {
    /// Start the session. `state_dir` holds persistence; `default_output` is used when
    /// a torrent is added without an explicit folder. Saved torrents for which `keep` says no
    /// (finished or forgotten downloads) are dropped before the session loads them: loading one
    /// opens its files and creates the ones that were deleted, full size (#82).
    pub async fn start(
        state_dir: &Path,
        default_output: PathBuf,
        keep: &(dyn Fn(&str) -> bool + Send + Sync),
        config: &SessionConfig,
    ) -> Result<Self> {
        std::fs::create_dir_all(state_dir).context("create torrent state dir")?;
        prepare_saved(state_dir, keep);
        forget_unsure_pieces(state_dir, boot_id().as_deref());
        let mut engine = None;
        if config.proxy.is_some() {
            match Self::start_with(state_dir, default_output.clone(), config, None).await {
                Ok(e) => engine = Some(e),
                Err(e) => tracing::warn!("torrent session didn't start with the proxy: {e:#}"),
            }
        }
        let mut engine = match engine {
            Some(e) => e,
            None => {
                let direct = SessionConfig {
                    proxy: None,
                    ..config.clone()
                };
                Self::start_with(state_dir, default_output, &direct, None).await?
            }
        };
        engine.set_max_peers(config.max_peers);
        note_running(state_dir, boot_id().as_deref());
        engine.state_dir = Some(state_dir.to_path_buf());
        Ok(engine)
    }

    async fn start_with(
        state_dir: &Path,
        default_output: PathBuf,
        config: &SessionConfig,
        bootstrap: Option<Vec<String>>,
    ) -> Result<Self> {
        let opts = |listen, dht: DhtTry| SessionOptions {
            dht: dht.config(state_dir, bootstrap.clone()),
            disable_local_service_discovery: !config.local_discovery,
            peer_limit: (config.max_peers > 0).then_some(config.max_peers as usize),
            connect: config.proxy.clone().map(|url| ConnectionOptions {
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
            enable_upnp_port_forwarding: config.upnp,
            ..Default::default()
        };
        let port = if config.port == 0 {
            LISTEN_PORT
        } else {
            config.port
        };
        let dht = if config.dht {
            &DhtTry::ALL[..]
        } else {
            &[DhtTry::Off]
        };
        Self::listening(default_output, port, opts, listener, dht).await
    }

    /// A session that peers can call: without it, Prism reaches only the peers that accept
    /// calls themselves, and the port it gives the trackers leads nowhere. It listens on
    /// `port`, else on a port the system picks (another program has it), else not
    /// at all, rather than not starting.
    async fn listening(
        default_output: PathBuf,
        port: u16,
        opts: impl Fn(Option<ListenerOptions>, DhtTry) -> SessionOptions,
        listener: impl Fn(u16) -> ListenerOptions,
        dht: &[DhtTry],
    ) -> Result<Self> {
        let ports = [Some(port), Some(0), None];
        let (mut l, mut d) = (0, 0);
        loop {
            let (port, how) = (ports[l], dht[d]);
            let listen = port.map(&listener);
            let e = match Self::with_options(default_output.clone(), opts(listen, how)).await {
                Ok(engine) => return Ok(engine),
                Err(e) => e,
            };
            tracing::warn!("torrent session didn't start ({port:?}, DHT {how:?}): {e:#}");
            // The error says which of the two it was. When it doesn't, all are tried.
            let is_dht = e.chain().any(|c| c.to_string().contains("DHT"));
            if is_dht && d + 1 < dht.len() {
                d += 1;
            } else if l + 1 < ports.len() {
                l += 1;
            } else if d + 1 < dht.len() {
                (l, d) = (0, d + 1);
            } else {
                return Err(e);
            }
        }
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

    /// [`Self::start_offline`] that peers can call on this computer (and with its state in
    /// `state_dir`, when given): for tests of what goes between two sessions.
    #[doc(hidden)]
    pub async fn start_local(
        state_dir: Option<&Path>,
        default_output: PathBuf,
        keep: &(dyn Fn(&str) -> bool + Send + Sync),
    ) -> Result<Self> {
        if let Some(dir) = state_dir {
            std::fs::create_dir_all(dir).context("create torrent state dir")?;
            prepare_saved(dir, keep);
        }
        let opts = SessionOptions {
            dht: None,
            disable_trackers: true,
            disable_local_service_discovery: true,
            listen: Some(ListenerOptions {
                mode: ListenerMode::TcpOnly,
                listen_addr: (std::net::Ipv4Addr::LOCALHOST, 0).into(),
                enable_upnp_port_forwarding: false,
                ..Default::default()
            }),
            fastresume: state_dir.is_some(),
            persistence: state_dir.map(|d| SessionPersistenceConfig::Json {
                folder: Some(d.to_path_buf()),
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
            max_peers: AtomicU32::new(0),
            changes: Arc::default(),
            state_dir: None,
        })
    }

    /// Most peers each torrent added from now on talks to at once (0 = librqbit's own, 128).
    pub fn set_max_peers(&self, max: u32) {
        self.max_peers.store(max, Ordering::Relaxed);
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
        let (meta, pieces) = match resp {
            AddTorrentResponse::ListOnly(list) => (
                meta_from_info(list.info_hash.as_string(), &list.info),
                Some(Arc::new(Pieces::of(&list.info))),
            ),
            AddTorrentResponse::AlreadyManaged(_, handle)
            | AddTorrentResponse::Added(_, handle) => {
                let meta = meta_from_handle(&handle);
                (meta.context("torrent metadata not resolved yet")?, None)
            }
        };
        if let TorrentSource::Url(url) = source {
            let mut seen = self.inspected.lock().unwrap_or_else(|e| e.into_inner());
            if seen.len() >= 64 {
                seen.clear();
            }
            seen.insert(url.clone(), (meta.clone(), pieces));
        }
        Ok(meta)
    }

    /// The torrent's file layout: from `inspect`'s cache for URL sources, else resolved now
    /// (instant for `.torrent` bytes). A magnet asked about twice is fetched from peers once.
    pub async fn layout(&self, source: &TorrentSource) -> Result<TorrentMeta> {
        if let TorrentSource::Url(url) = source {
            let seen = self.inspected.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((meta, _)) = seen.get(url) {
                return Ok(meta.clone());
            }
        }
        self.inspect(source).await
    }

    /// Hashes of the pieces of a torrent, as far as they are known without asking anybody.
    fn pieces_of(&self, source: &TorrentSource, info_hash: &str) -> Option<Arc<Pieces>> {
        if let TorrentSource::File(b) = source {
            let info = librqbit::torrent_from_bytes(b).ok()?.info.data;
            return Some(Arc::new(Pieces::of(&info.validate().ok()?)));
        }
        if let Some(h) = self.handle(info_hash)
            && let Ok(pieces) = h.with_metadata(|m| Pieces::of(&m.info))
        {
            return Some(Arc::new(pieces));
        }
        let TorrentSource::Url(url) = source else {
            return None;
        };
        let seen = self.inspected.lock().unwrap_or_else(|e| e.into_inner());
        seen.get(url)?.1.clone()
    }

    /// A file in `output_folder` that the torrent `meta` would write over when it downloads
    /// `picked` (`None`: all its files) although it is somebody else's: it only has the name of
    /// one of them, or of one that shares a piece with them. Known by its size, which is another
    /// one, with nothing of the torrent in it. `own` (indexes) are there because of the torrent
    /// already.
    pub async fn somebody_elses(
        &self,
        source: &TorrentSource,
        meta: &TorrentMeta,
        output_folder: &Path,
        picked: Option<&[usize]>,
        own: &[usize],
        flat: bool,
    ) -> Option<PathBuf> {
        let pieces = self.pieces_of(source, &meta.info_hash)?;
        let root = files_root(output_folder, meta, flat);
        let (files, picked, own) = (
            meta.files.clone(),
            picked.map(<[usize]>::to_vec),
            own.to_vec(),
        );
        // It may have to read a part of them.
        tokio::task::spawn_blocking(move || {
            strange_file(&root, &files, &pieces, picked.as_deref(), &own)
        })
        .await
        .ok()?
    }

    /// Add (or re-attach to) a torrent and return its info-hash. A torrent with several
    /// files goes into its own folder inside `output_folder` (see [`content_path`]), like in
    /// other clients; a single file goes straight into `output_folder`. Dropped before it ends,
    /// it leaves nothing in the session.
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
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let opts = AddTorrentOptions {
            paused,
            only_files,
            output_folder: Some(folder.to_string_lossy().into_owned()),
            overwrite: true,
            trackers,
            initial_peers: peers,
            preferred_id: Some(id),
            peer_limit: match self.max_peers.load(Ordering::Relaxed) {
                0 => None,
                n => Some(n as usize),
            },
            ..Default::default()
        };
        let mut adding = Adding {
            session: self.session.clone(),
            runtime: tokio::runtime::Handle::current(),
            id: Some(id),
        };
        let resp = self.session.add_torrent(add, Some(opts)).await?;
        adding.id = None;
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
        Some(piece_map(total, runs, has))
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
        let _one = self.changes.lock().await;
        let handle = self.handle(info_hash).context("unknown torrent")?;
        let files = files.iter().copied().collect();
        self.session.update_only_files(&handle, &files).await
    }

    /// While the torrent's data is being checked, the check stops, and starts over with
    /// [`Self::resume`]; until then the torrent stays [`TorrentState::Initializing`].
    pub async fn pause(&self, info_hash: &str) -> Result<()> {
        let _one = self.changes.lock().await;
        let handle = self.handle(info_hash).context("unknown torrent")?;
        self.session.pause(&handle).await?;
        // librqbit forgets a pause asked for near the end of the check, and the torrent runs
        // then. A check that did stop looks the same from outside, so this gives up in the end.
        if checking(&handle) {
            let (session, changes) = (self.session.clone(), self.changes.clone());
            tokio::spawn(async move {
                let begun = Instant::now();
                while checking(&handle)
                    && handle.is_paused()
                    && !session.cancellation_token().is_cancelled()
                    && begun.elapsed() < Duration::from_secs(600)
                {
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
                let _one = changes.lock().await;
                if handle.is_paused()
                    && matches!(handle.stats().state, TorrentStatsState::Live)
                    && has(&session, &handle)
                    && let Err(e) = session.pause(&handle).await
                {
                    tracing::warn!("could not pause the torrent after its check: {e:#}");
                }
            });
        }
        Ok(())
    }

    pub async fn resume(&self, info_hash: &str) -> Result<()> {
        let _one = self.changes.lock().await;
        let handle = self.handle(info_hash).context("unknown torrent")?;
        self.session.unpause(&handle).await?;
        // librqbit drops an unpause asked for while it still checks the torrent's data (as it
        // does for every saved torrent right after the session starts): the check then ends
        // Paused. Ask again once it is over, unless the torrent was paused meanwhile (#280).
        if !matches!(handle.stats().state, TorrentStatsState::Live) {
            let (session, changes) = (self.session.clone(), self.changes.clone());
            tokio::spawn(async move {
                // Not past the session's end: a check it stopped would be waited for forever.
                let checked = tokio::select! {
                    r = handle.wait_until_initialized() => r.is_ok(),
                    _ = session.cancellation_token().cancelled() => false,
                };
                let _one = changes.lock().await;
                if checked
                    && !handle.is_paused()
                    && matches!(handle.stats().state, TorrentStatsState::Paused)
                    && has(&session, &handle)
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
        let _one = self.changes.lock().await;
        let handle = self.handle(info_hash).context("unknown torrent")?;
        self.session.pause(&handle).await?;
        self.session.unpause(&handle).await
    }

    /// Stop managing a torrent, optionally deleting its files. Without deleting, its files are
    /// closed and stay where they are, and the session no longer remembers it.
    pub async fn remove(&self, info_hash: &str, delete_files: bool) -> Result<()> {
        let id = librqbit::dht::Id20::from_str(info_hash)?;
        let _one = self.changes.lock().await;
        self.session
            .delete(TorrentIdOrHash::Hash(id), delete_files)
            .await
    }

    /// Limits of all torrents together in bytes/s (0 = unlimited), while downloading and while
    /// seeding. A limit is at least one block of data (16 KiB) a second: below that librqbit's
    /// limiter fails instead of waiting, and the torrent stops for good.
    pub fn set_limits(&self, download_bps: u64, upload_bps: u64) {
        let nz = |v: u64| {
            let v = if v == 0 {
                0
            } else {
                v.clamp(BLOCK, u32::MAX.into())
            };
            NonZeroU32::new(v as u32)
        };
        self.session.ratelimits.set_download_bps(nz(download_bps));
        self.session.ratelimits.set_upload_bps(nz(upload_bps));
    }

    /// The limits in use, `(download, upload)` in bytes/s (0 = unlimited).
    pub fn limits(&self) -> (u64, u64) {
        let get = |v: Option<NonZeroU32>| v.map_or(0, |v| u64::from(v.get()));
        let l = self.session.ratelimits.get_config();
        (get(l.download_bps), get(l.upload_bps))
    }

    pub async fn shutdown(&self) {
        self.session.stop().await;
        if let Some(dir) = &self.state_dir {
            let _ = std::fs::remove_file(dir.join(RUNNING));
        }
    }

    /// Default limits used by tests and as a template for the app.
    pub fn default_limits() -> LimitsConfig {
        LimitsConfig::default()
    }
}

/// A torrent on its way into the session. librqbit puts it in its list first, writes the list,
/// and only then begins to check the data: when whoever adds it goes away in between (a pause, a
/// lost connection), nobody would ever begin, and it would look like being checked forever.
struct Adding {
    session: Arc<Session>,
    runtime: tokio::runtime::Handle,
    /// Its number, which no other torrent gets; `None` once it is in.
    id: Option<usize>,
}

impl Drop for Adding {
    fn drop(&mut self) {
        let Some(id) = self.id.map(TorrentIdOrHash::Id) else {
            return;
        };
        if self.session.get(id).is_none() {
            return;
        }
        let session = self.session.clone();
        let mut leave = Box::pin(async move {
            if let Err(e) = session.delete(id, false).await {
                tracing::warn!("a torrent that wasn't added stays in the session: {e:#}");
            }
        });
        // The first step takes it off the list, so whoever adds it next doesn't find this one.
        let _in = self.runtime.enter();
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        if leave.as_mut().poll(&mut cx).is_pending() {
            self.runtime.spawn(leave);
        }
    }
}

/// Whether the session still has this torrent, and not another one of the same hash.
fn has(session: &Session, handle: &ManagedTorrentHandle) -> bool {
    let now = session.get(TorrentIdOrHash::Hash(handle.info_hash()));
    now.is_some_and(|h| Arc::ptr_eq(&h, handle))
}

fn checking(handle: &ManagedTorrentHandle) -> bool {
    matches!(handle.stats().state, TorrentStatsState::Initializing { .. })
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
    TorrentPieces { total, done, map }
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

/// Tells one run of the system from the next; `None` where it doesn't say.
fn boot_id() -> Option<String> {
    if !cfg!(any(target_os = "linux", target_os = "android")) {
        return None;
    }
    let id = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
    Some(id.trim().to_string()).filter(|id| !id.is_empty())
}

/// Notes that a session runs, until it is stopped properly.
fn note_running(state_dir: &Path, boot: Option<&str>) {
    if let Some(boot) = boot
        && let Err(e) = std::fs::write(state_dir.join(RUNNING), boot)
    {
        tracing::warn!("could not note that the torrent session runs: {e}");
    }
}

/// After the power went out under a running session, forgets which pieces the torrents have, so
/// they are checked again. librqbit syncs that list to the disk, but not the pieces: the last
/// ones may be missing, and it looks at a few at random only. When just the app was killed (the
/// same boot), the system wrote everything by itself.
fn forget_unsure_pieces(state_dir: &Path, boot: Option<&str>) {
    let Ok(ran_in) = std::fs::read_to_string(state_dir.join(RUNNING)) else {
        return;
    };
    if boot.is_none_or(|b| b == ran_in.trim()) {
        return;
    }
    tracing::info!("the power went out while torrents ran: checking their data again");
    for f in std::fs::read_dir(state_dir).into_iter().flatten().flatten() {
        if f.path().extension().is_some_and(|e| e == "bitv") {
            let _ = std::fs::remove_file(f.path());
        }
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

/// What [`TorrentEngine::inspect`] found out.
type Inspected = (TorrentMeta, Option<Arc<Pieces>>);

/// The hashes of a torrent's pieces.
struct Pieces {
    /// Bytes in each, but the last one.
    length: u64,
    /// 20 bytes for each.
    hashes: Vec<u8>,
}

impl Pieces {
    fn of<B: AsRef<[u8]>>(info: &ValidatedTorrentMetaV1Info<B>) -> Self {
        Pieces {
            length: info.info().piece_length.into(),
            hashes: info.info().pieces.as_ref().to_vec(),
        }
    }

    /// The first and the last piece with something of `size` bytes from `offset`.
    fn ends(&self, offset: u64, size: u64) -> Option<(u64, u64)> {
        let last = offset.checked_add(size)?.checked_sub(1)?;
        (size > 0 && self.length > 0).then(|| (offset / self.length, last / self.length))
    }

    /// Whether the piece `n` is on the disk whole and right. `files`: each with where it begins
    /// in the torrent.
    fn is_there(&self, n: u64, root: &Path, files: &[(u64, &TorrentFile)]) -> bool {
        use sha1::{Digest, Sha1};
        let total = files.last().map_or(0, |(at, f)| at.saturating_add(f.size));
        let from = n.saturating_mul(self.length);
        let to = from.saturating_add(self.length).min(total);
        let known = usize::try_from(n)
            .ok()
            .and_then(|n| self.hashes.as_chunks::<20>().0.get(n));
        let Some(hash) = known.filter(|_| from < to) else {
            return false;
        };
        let mut hasher = Sha1::new();
        let first = files.partition_point(|(at, f)| at.saturating_add(f.size) <= from);
        for (at, f) in &files[first..] {
            if *at >= to {
                break;
            }
            let (a, b) = (from.max(*at), to.min(at.saturating_add(f.size)));
            if a >= b {
                continue;
            }
            let add = |bytes: &[u8]| hasher.update(bytes);
            if !stays_inside(&f.path) || read_part(&root.join(&f.path), a - at, b - a, add).is_err()
            {
                return false;
            }
        }
        hasher.finalize().as_slice() == hash
    }
}

/// Gives `len` bytes of a file from `offset` to `take`; an error when it hasn't so many.
fn read_part(
    path: &Path,
    offset: u64,
    len: u64,
    mut take: impl FnMut(&[u8]),
) -> std::io::Result<()> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path)?;
    file.seek(SeekFrom::Start(offset))?;
    let mut buf = vec![0; 64 * 1024];
    let mut left = len;
    while left > 0 {
        let n = left.min(buf.len() as u64) as usize;
        file.read_exact(&mut buf[..n])?;
        take(&buf[..n]);
        left -= n as u64;
    }
    Ok(())
}

/// See [`TorrentEngine::somebody_elses`].
fn strange_file(
    root: &Path,
    files: &[TorrentFile],
    pieces: &Pieces,
    picked: Option<&[usize]>,
    own: &[usize],
) -> Option<PathBuf> {
    /// So much is read of one file at most, in pieces from all over it.
    const LOOK_AT: u64 = 256 * 1024 * 1024;
    const PIECES: u64 = 32;
    let mut at = 0u64;
    let mut begins = |f: &TorrentFile| {
        let here = at;
        at = at.saturating_add(f.size);
        here
    };
    let files: Vec<(u64, &TorrentFile)> = files.iter().map(|f| (begins(f), f)).collect();
    let is_picked = |f: &TorrentFile| picked.is_none_or(|p| p.contains(&f.index));
    // A piece is written whole, also the part that belongs to a neighbour: only the first and the
    // last one of a file have any.
    let shared: std::collections::HashSet<u64> = files
        .iter()
        .filter(|(_, f)| is_picked(f))
        .filter_map(|(at, f)| pieces.ends(*at, f.size))
        .flat_map(|(a, b)| [a, b])
        .collect();
    files.iter().find_map(|(at, f)| {
        let touched = is_picked(f)
            || pieces
                .ends(*at, f.size)
                .is_some_and(|(a, b)| shared.contains(&a) || shared.contains(&b));
        if !touched || own.contains(&f.index) || !stays_inside(&f.path) {
            return None;
        }
        let path = root.join(&f.path);
        let has = path.metadata().ok().filter(|m| m.is_file())?.len();
        // The session makes its files as long as they will be and checks what is in them.
        if has == 0 || has == f.size {
            return None;
        }
        let ours = has < f.size
            && pieces.ends(*at, has).is_some_and(|(a, b)| {
                let there = b - a;
                let looks = (LOOK_AT / pieces.length).clamp(2, PIECES).min(there + 1);
                let steps = (looks - 1).max(1);
                (0..looks).any(|n| pieces.is_there(a + there * n / steps, root, &files))
            });
        (!ours).then_some(path)
    })
}

/// Deletes the torrent's `files` (indexes) in `output_folder`, then the folders of the torrent
/// that are empty because of it. Nothing else in those folders is touched.
pub fn delete_files(output_folder: &Path, meta: &TorrentMeta, files: &[usize], flat: bool) {
    let left = delete_files_but(output_folder, meta, files, flat, &|_| false);
    if !left.is_empty() {
        tracing::warn!("{} of a torrent's files could not be deleted", left.len());
    }
}

/// [`delete_files`], except for those `keep` names. Returns what should be gone but is still
/// there: files, and folders that are empty.
pub fn delete_files_but(
    output_folder: &Path,
    meta: &TorrentMeta,
    files: &[usize],
    flat: bool,
    keep: &dyn Fn(&Path) -> bool,
) -> Vec<PathBuf> {
    let root = files_root(output_folder, meta, flat);
    let mut folders = std::collections::BTreeSet::new();
    let mut left = Vec::new();
    for f in &meta.files {
        if !files.contains(&f.index) || !stays_inside(&f.path) {
            continue;
        }
        let path = root.join(&f.path);
        if keep(&path) {
            continue;
        }
        let mut dir = path.parent();
        while let Some(d) = dir.filter(|d| d.starts_with(&root) && *d != output_folder) {
            folders.insert(d.to_path_buf());
            dir = d.parent();
        }
        if let Err(e) = std::fs::remove_file(&path)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!("a torrent's file is still there: {e}");
            left.push(path);
        }
    }
    // The deepest first; a folder with anything left in it stays.
    for d in folders.into_iter().rev() {
        let empty = |d: &Path| std::fs::read_dir(d).is_ok_and(|mut r| r.next().is_none());
        if std::fs::remove_dir(&d).is_err() && empty(&d) {
            left.push(d);
        }
    }
    left
}

/// Where one of the torrent's files is; `None` for a path that leaves the folder.
pub fn file_path(
    output_folder: &Path,
    meta: &TorrentMeta,
    file: &TorrentFile,
    flat: bool,
) -> Option<PathBuf> {
    stays_inside(&file.path).then(|| files_root(output_folder, meta, flat).join(&file.path))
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
        // Sizes that make no sense must not add up to one that does.
        total_size: files.iter().map(|f| f.size).fold(0, u64::saturating_add),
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
    fn a_power_cut_makes_the_pieces_be_checked_again() {
        let dir = tempfile::tempdir().unwrap();
        let bitv = dir.path().join("abc.bitv");
        let kept = |boot: Option<&str>| {
            std::fs::write(&bitv, b"x").unwrap();
            std::fs::write(dir.path().join("abc.torrent"), b"x").unwrap();
            forget_unsure_pieces(dir.path(), boot);
            assert!(dir.path().join("abc.torrent").exists());
            bitv.exists()
        };
        // Stopped properly, and a system that doesn't tell its boots apart.
        assert!(kept(Some("one")));
        note_running(dir.path(), None);
        assert!(kept(Some("one")));
        // Killed, in the same boot; then the power went out.
        note_running(dir.path(), Some("one"));
        assert!(kept(Some("one")));
        assert!(kept(None));
        assert!(!kept(Some("two")));
    }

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
        let opts = |listen, _| SessionOptions {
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
        let out = dir.path().to_path_buf();
        let engine = TorrentEngine::listening(out, LISTEN_PORT, opts, local, &[DhtTry::Off])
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

    /// Another program or a second Prism has the port the session had the last time; its file
    /// can't be read; or there is nowhere to keep it. Torrents start all the same.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn torrents_start_whatever_happens_to_dht() {
        let dir = tempfile::tempdir().unwrap();
        let config = SessionConfig {
            upnp: false,
            local_discovery: false,
            ..Default::default()
        };
        let state = |name: &str| dir.path().join(name);
        // Nobody else is asked for peers: only a port of this computer that answers nothing.
        let silent = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let nobody = silent.local_addr().unwrap().to_string();
        let start = async |state: &Path| {
            std::fs::create_dir_all(state).unwrap();
            let out = dir.path().join("dl");
            TorrentEngine::start_with(state, out, &config, Some(vec![nobody.clone()]))
                .await
                .unwrap()
        };
        let port = |e: &TorrentEngine| e.session.get_dht().map(|d| d.listen_addr().port());

        // What the library writes once a minute.
        let first = start(&state("one")).await;
        let dht = first.session.get_dht().unwrap();
        let had = dht.listen_addr();
        let file = state("one").join("dht.json");
        let saved = dht.with_routing_tables(|v4, v6| {
            serde_json::json!({"addr": had, "table": v4, "table_v6": v6, "peer_store": null})
        });
        std::fs::write(&file, saved.to_string()).unwrap();
        // It is kept in the session's own folder, so two of them don't meet.
        let second = start(&state("two")).await;
        assert_ne!(port(&second), port(&first));
        second.shutdown().await;

        // The first one still has its port: a second Prism with the same folder. Linux and Mac let two
        // sockets share it.
        let again = start(&state("one")).await;
        let other = port(&again);
        assert!(
            other.is_some_and(|p| p != 0 && (cfg!(unix) || p != had.port())),
            "{other:?} {had}"
        );
        again.shutdown().await;
        first.shutdown().await;

        // Something that isn't a file is in its place.
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        let odd = start(&state("one")).await;
        assert!(port(&odd).is_some());
        odd.shutdown().await;

        let off = SessionConfig {
            dht: false,
            ..config.clone()
        };
        let quiet = TorrentEngine::start_with(&state("one"), state("dl"), &off, None).await;
        assert!(quiet.unwrap().session.get_dht().is_none());
    }

    /// The last resort is a session without it.
    #[tokio::test]
    async fn a_session_starts_without_dht_when_nothing_else_works() {
        let dir = tempfile::tempdir().unwrap();
        let tried = std::sync::Mutex::new(Vec::new());
        // Text that is no address and a folder that can't be made fail everywhere.
        let in_the_way = dir.path().join("file");
        std::fs::write(&in_the_way, b"x").unwrap();
        let opts = |listen, dht: DhtTry| {
            tried.lock().unwrap().push(dht);
            SessionOptions {
                listen,
                dht: match dht {
                    DhtTry::Off => None,
                    _ => DhtTry::Saved.config(&in_the_way, Some(Vec::new())),
                },
                disable_trackers: true,
                disable_local_service_discovery: true,
                persistence: None,
                ..Default::default()
            }
        };
        let local = |port| ListenerOptions {
            mode: LISTENER_MODE,
            listen_addr: (std::net::Ipv4Addr::LOCALHOST, port).into(),
            ..Default::default()
        };
        let out = dir.path().to_path_buf();
        let engine = TorrentEngine::listening(out, 0, opts, local, &DhtTry::ALL).await;
        let engine = engine.unwrap();
        assert!(engine.session.get_dht().is_none() && engine.listen_addr().is_some());
        assert_eq!(*tried.lock().unwrap(), DhtTry::ALL, "each once");
        engine.shutdown().await;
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
