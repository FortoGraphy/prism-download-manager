//! The engine: shared configuration, limiters and host table; entry points for jobs.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::Duration;

use futures_util::FutureExt;
use tokio::sync::{Semaphore, watch};

use crate::config::EngineConfig;
use crate::error::EngineError;
use crate::hostlimits::{HostLimit, HostLimits};
use crate::http::remote::RemoteFile;
use crate::job::{DownloadHandle, JobShared};
use crate::limiter::RateLimiter;
use crate::progress::{Completed, ProbeInfo};
use crate::request::{DownloadRequest, MediaRequest};
use crate::resume::{ResumeKind, ResumeState};
use crate::space::{Book, SpaceClaim};
use crate::{ftp, http, media};

/// Engine internals shared by all jobs.
pub(crate) struct EngineInner {
    config: RwLock<Arc<EngineConfig>>,
    /// Serializes `update_config` (budget resizing).
    update: Mutex<()>,
    pub global: Arc<RateLimiter>,
    pub host_limits: Arc<HostLimits>,
    /// Engine-wide budget for received-but-unwritten bytes.
    pub budget: Arc<Semaphore>,
    /// Permits the budget semaphore currently represents.
    budget_total: AtomicUsize,
    tls: OnceLock<Result<rustls::ClientConfig, String>>,
    /// Counts [`Engine::network_changed`]: running connections wait for the next number.
    pub network: Arc<watch::Sender<u64>>,
    /// What running downloads still have to write.
    pub space: Arc<Book>,
}

/// Ends when the network changes (see [`Engine::network_changed`]); never, when the engine is
/// gone.
pub(crate) async fn network_change(rx: &mut watch::Receiver<u64>) {
    if rx.changed().await.is_err() {
        std::future::pending::<()>().await;
    }
}

/// A download's work, to its end. When it panics (a bug met by an odd answer) it ends with an
/// error like any other: otherwise nobody would hear of its end, and it would be running forever.
async fn to_the_end(
    work: impl Future<Output = (Result<Completed, EngineError>, Option<ResumeState>)>,
) -> (Result<Completed, EngineError>, Option<ResumeState>) {
    let ended = std::panic::AssertUnwindSafe(work).catch_unwind().await;
    ended.unwrap_or_else(|_| (Err(EngineError::internal("the download crashed")), None))
}

impl EngineInner {
    /// Snapshot of the current configuration (jobs take one when they start).
    pub(crate) fn config(&self) -> Arc<EngineConfig> {
        self.config.read().expect("config lock").clone()
    }

    /// Current size of the write-memory budget.
    pub(crate) fn budget_total(&self) -> usize {
        self.budget_total.load(Ordering::Acquire)
    }

    /// The shared rustls configuration (built once, on first use).
    pub(crate) fn tls(&self) -> Result<rustls::ClientConfig, EngineError> {
        self.tls
            .get_or_init(http::client::base_tls_config)
            .clone()
            .map_err(|e| EngineError::Network {
                message: format!("TLS setup failed: {e}"),
            })
    }

    /// Effective connection count for a request value (0 = default).
    pub(crate) fn connections(&self, requested: u8) -> usize {
        let cfg = self.config();
        let n = if requested == 0 {
            cfg.default_connections
        } else {
            requested
        };
        usize::from(n.clamp(1, cfg.max_connections_cap))
    }

    /// Whether `needed` more bytes fit into `dir` (see [`EngineConfig::disk_reserve`]). They
    /// count as taken while the claim lives.
    pub fn take_space(&self, dir: &Path, needed: u64) -> Result<Option<SpaceClaim>, EngineError> {
        self.space.take(dir, needed, self.config().disk_reserve)
    }

    /// `(min, max)` bounded request sizes, honouring a per-request cap.
    pub(crate) fn request_sizes(&self, cap: Option<u64>) -> (u64, u64) {
        let cfg = self.config();
        let max = cap.map_or(cfg.max_request_size, |c| {
            c.clamp(64 * 1024, cfg.max_request_size)
        });
        (cfg.min_request_size.min(max), max)
    }
}

/// The server's answer to a download's first request, with the file's beginning still to be read.
/// It holds a connection: to be used, or dropped, soon.
pub struct OpenAnswer {
    pub(crate) ctx: Arc<http::HttpCtx>,
    pub(crate) fetcher: http::fetcher::HttpFetcher,
    pub(crate) probe: http::fetcher::Probe,
}

impl OpenAnswer {
    /// The first bytes of the file, as many as came at once (none when they take longer than
    /// `limit`). A download that begins with this answer still gets all of it.
    pub async fn beginning(&mut self, limit: Duration) -> &[u8] {
        let Some(stream) = &mut self.probe.stream else {
            return &[];
        };
        let read = tokio::time::timeout(limit, stream.beginning()).await;
        read.unwrap_or_default()
    }
}

/// The download engine. Cheap to clone (all clones share limiters and the host table).
///
/// Jobs run on the Tokio runtime that calls [`Engine::start`] / [`Engine::start_media`];
/// those methods must be called from within a runtime.
#[derive(Clone)]
pub struct Engine {
    pub(crate) inner: Arc<EngineInner>,
}

impl std::fmt::Debug for Engine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Engine")
            .field("config", &self.inner.config())
            .finish()
    }
}

impl Default for Engine {
    fn default() -> Self {
        Self::new(EngineConfig::default())
    }
}

impl Engine {
    /// Creates an engine. Configuration values are clamped into sane ranges.
    pub fn new(config: EngineConfig) -> Engine {
        let config = config.normalized();
        Engine {
            inner: Arc::new(EngineInner {
                global: Arc::new(RateLimiter::unlimited()),
                host_limits: Arc::new(HostLimits::new(
                    config.max_connections_per_host,
                    config.host_limit_ttl,
                )),
                budget: Arc::new(Semaphore::new(config.memory_budget)),
                budget_total: AtomicUsize::new(config.memory_budget),
                tls: OnceLock::new(),
                config: RwLock::new(Arc::new(config)),
                update: Mutex::new(()),
                network: Arc::new(watch::Sender::new(0)),
                space: Arc::default(),
            }),
        }
    }

    /// The current (normalized) configuration. Returns a shared snapshot; later
    /// [`Engine::update_config`] calls do not change an already returned value.
    pub fn config(&self) -> Arc<EngineConfig> {
        self.inner.config()
    }

    /// Atomically replaces the configuration. Jobs started afterwards use the new values
    /// (user agent, connections, timeouts, retries, proxy, sizes, ffmpeg path, …); running
    /// jobs keep the values they started with. The per-host cap and limit TTL apply
    /// immediately to new connections. The write-memory budget grows immediately and shrinks
    /// as far as currently unused memory allows.
    pub fn update_config(&self, config: EngineConfig) {
        let config = config.normalized();
        let _guard = self.inner.update.lock().expect("update lock");
        self.inner
            .host_limits
            .set_policy(config.max_connections_per_host, config.host_limit_ttl);
        let old = self.inner.budget_total();
        let new = config.memory_budget;
        let total = if new >= old {
            self.inner.budget.add_permits(new - old);
            new
        } else {
            old - self.inner.budget.forget_permits(old - new)
        };
        self.inner.budget_total.store(total, Ordering::Release);
        *self.inner.config.write().expect("config lock") = Arc::new(config);
    }

    /// The device moved to another network (Wi-Fi to mobile data, another Wi-Fi): connections
    /// made over the old one are dead, but nothing says so until they time out. Every running
    /// download opens its connections again at once, from where each stopped. It doesn't count as
    /// a failure. A download the server can't resume keeps its connection: opening it again would
    /// start it over.
    pub fn network_changed(&self) {
        self.inner.network.send_modify(|n| *n += 1);
    }

    /// Whether `needed` more bytes fit on the disk of `dir` (it needn't exist yet), as every
    /// download is checked before its data starts to flow; [`EngineError::NoSpace`] says how much
    /// is needed and free. With [`EngineConfig::disk_reserve`] they count as taken for the other
    /// downloads until the claim is dropped; for downloads the engine doesn't run (torrents).
    pub fn take_space(&self, dir: &Path, needed: u64) -> Result<Option<SpaceClaim>, EngineError> {
        self.inner.take_space(dir, needed)
    }

    /// How another downloader (the system's own, on a phone) asks for the rest of a stopped
    /// download; `None` when only the engine can fetch it. See [`ResumeState::missing_ranges`]
    /// for what to ask for and [`ResumeState::apply_file`] for taking it back.
    pub fn direct_request(
        &self,
        req: &DownloadRequest,
        state: &ResumeState,
    ) -> Option<crate::DirectRequest> {
        crate::handoff::direct_request(&self.inner, req, state)
    }

    /// Finishes a download with `file`, which another downloader fetched whole: checks its
    /// checksum, moves it (copies it, from another volume) to where `req` saves, under a free
    /// name, and returns that path and the size. Nothing is replaced, and after an error `file`
    /// is where it was. `unfinished` is what the engine itself has of the download: its name is
    /// free for the file. `placing` is told the path and the size before each try to put it
    /// there (the first one nearly always works). Blocks.
    pub fn adopt(
        &self,
        req: &DownloadRequest,
        unfinished: Option<&ResumeState>,
        file: &Path,
        placing: &mut dyn FnMut(&Path, u64),
    ) -> Result<(PathBuf, u64), EngineError> {
        crate::adopt::adopt(&self.inner, req, unfinished, file, placing)
    }

    /// Moves a finished file (or a folder, on the same volume) to `to`, never over another one:
    /// `Ok(false)` when that name is taken, and nothing has changed then. A name that is the file
    /// itself, written in other letter case, isn't. After an error the file is where it was.
    /// Blocks.
    pub fn move_file(&self, from: &Path, to: &Path) -> Result<bool, EngineError> {
        crate::adopt::move_file(&self.inner, from, to)
    }

    /// The global speed limiter shared by every download (0 = unlimited; adjust live with
    /// [`RateLimiter::set_rate`]).
    pub fn global_limiter(&self) -> Arc<RateLimiter> {
        self.inner.global.clone()
    }

    /// Learned per-host connection limits (persist them to start below a server's limit next
    /// time; import with [`Engine::set_host_limit`]).
    pub fn host_limits(&self) -> Vec<HostLimit> {
        self.inner.host_limits.learned()
    }

    /// Sets (or with `None` forgets) a learned connection limit for `host` (`host[:port]`).
    pub fn set_host_limit(&self, host: &str, connections: Option<u32>) {
        self.inner
            .host_limits
            .set(host, connections.map(|c| c as usize));
    }

    /// Sends the first request of `req` (HTTP: `GET Range: bytes=0-…`; FTP: `SIZE`) and
    /// returns what the server reports, without creating any file.
    pub async fn probe(&self, req: &DownloadRequest) -> Result<ProbeInfo, EngineError> {
        self.open(req).await.map(|(info, _)| info)
    }

    /// [`Engine::probe`] that keeps the server's answer: a download that begins with it
    /// ([`Engine::start_opened`]) has its first bytes without another question.
    pub async fn open(
        &self,
        req: &DownloadRequest,
    ) -> Result<(ProbeInfo, Option<OpenAnswer>), EngineError> {
        match req.url.scheme() {
            "http" | "https" => {
                let ctx = http::download::build_ctx(&self.inner, req, req.url.clone(), None)?;
                let mut f = http::fetcher::HttpFetcher::new(ctx.clone(), 0);
                let (min_request, _) = self.inner.request_sizes(req.max_request_size);
                // A link for one request is asked for the whole file: the download goes on with
                // this answer, and nothing gives the rest of it later (#199, #336).
                let first = (!http::one_request_only(&req.url)).then_some(min_request);
                let probe = f
                    .probe(first, req.method == crate::request::HttpMethod::Get)
                    .await
                    .map_err(|e| e.error)?;
                let mut info = probe.info.clone();
                if let Some(name) = req
                    .destination
                    .file_name
                    .as_deref()
                    .filter(|n| !n.trim().is_empty())
                {
                    info.file_name = crate::filename::sanitize(name);
                }
                let answer = OpenAnswer {
                    ctx,
                    fetcher: f,
                    probe,
                };
                Ok((info, Some(answer)))
            }
            "ftp" | "ftps" => ftp::probe(&self.inner, req).await.map(|info| (info, None)),
            s => Err(EngineError::InvalidUrl {
                message: format!("unsupported scheme {s}"),
            }),
        }
    }

    /// Opens `req` for reading parts of it with range requests, with the download's own
    /// cookies, headers, authentication and proxy (see [`RemoteFile`]). Nothing is sent yet.
    /// Only `GET` links over HTTP(S) can be read in parts.
    pub fn remote_file(&self, req: &DownloadRequest) -> Result<RemoteFile, EngineError> {
        RemoteFile::new(&self.inner, req)
    }

    /// Starts (or with `resume`, continues) an HTTP(S)/FTP(S) download. `extra_limiters` are
    /// applied between the download's own limiter and the global one (e.g. a queue limit).
    pub fn start(
        &self,
        req: DownloadRequest,
        resume: Option<ResumeState>,
        extra_limiters: Vec<Arc<RateLimiter>>,
    ) -> DownloadHandle {
        self.start_opened(req, resume, extra_limiters, None)
    }

    /// [`Engine::start`] with the answer the same request got a moment ago ([`Engine::open`]).
    pub fn start_opened(
        &self,
        req: DownloadRequest,
        resume: Option<ResumeState>,
        extra_limiters: Vec<Arc<RateLimiter>>,
        answer: Option<OpenAnswer>,
    ) -> DownloadHandle {
        let scheme = req.url.scheme().to_string();
        let kind = if scheme.starts_with("ftp") {
            ResumeKind::Ftp
        } else {
            ResumeKind::Http
        };
        let (job, cmd_rx) = JobShared::new(req.url.clone(), kind, req.speed_limit);
        let handle = DownloadHandle {
            shared: job.clone(),
        };
        let engine = self.inner.clone();
        tokio::spawn(async move {
            let shared = job.clone();
            let work = async move {
                match scheme.as_str() {
                    "http" | "https" => {
                        http::download::run(
                            engine,
                            shared,
                            req,
                            resume,
                            answer,
                            extra_limiters,
                            cmd_rx,
                        )
                        .await
                    }
                    "ftp" | "ftps" => {
                        ftp::run(engine, shared, req, resume, extra_limiters, cmd_rx).await
                    }
                    s => (
                        Err(EngineError::InvalidUrl {
                            message: format!("unsupported scheme {s}"),
                        }),
                        None,
                    ),
                }
            };
            let (result, state) = to_the_end(work).await;
            job.finish(result, state);
        });
        handle
    }

    /// Starts (or resumes) an HLS/DASH download. Snapshot segments are media segments.
    pub fn start_media(
        &self,
        req: MediaRequest,
        resume: Option<ResumeState>,
        extra_limiters: Vec<Arc<RateLimiter>>,
    ) -> DownloadHandle {
        self.start_media_with(req, resume, extra_limiters, None)
    }

    /// [`Engine::start_media`]; `find_ffmpeg` runs when the stream's sound is in a track of its
    /// own and the configured ffmpeg isn't there.
    pub fn start_media_with(
        &self,
        req: MediaRequest,
        resume: Option<ResumeState>,
        extra_limiters: Vec<Arc<RateLimiter>>,
        find_ffmpeg: Option<media::FindFfmpeg>,
    ) -> DownloadHandle {
        let (job, cmd_rx) = JobShared::new(req.url.clone(), ResumeKind::Media, req.speed_limit);
        let handle = DownloadHandle {
            shared: job.clone(),
        };
        let engine = self.inner.clone();
        tokio::spawn(async move {
            let shared = job.clone();
            let work = async move {
                if matches!(req.url.scheme(), "http" | "https") {
                    media::run(
                        engine,
                        shared,
                        req,
                        resume,
                        extra_limiters,
                        find_ffmpeg,
                        cmd_rx,
                    )
                    .await
                } else {
                    (
                        Err(EngineError::InvalidUrl {
                            message: format!("unsupported scheme {}", req.url.scheme()),
                        }),
                        None,
                    )
                }
            };
            let (result, state) = to_the_end(work).await;
            job.finish(result, state);
        });
        handle
    }
}
