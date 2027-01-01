//! The torrent session. It starts with the first torrent that needs it and stays for the app's
//! life; on a phone it ends when nothing uses it: the DHT and the port it listens on keep
//! talking to the network, and waking the phone, also when no torrent moves.

use super::*;
use prism_torrent::{SessionConfig, TorrentEngine};

/// How long a phone keeps a session nothing uses: another torrent may come.
const REST_AFTER: Duration = Duration::from_secs(30);

#[derive(Default)]
pub(crate) struct Session {
    engine: Mutex<Option<Arc<TorrentEngine>>>,
    /// Held while the session starts or ends.
    changing: tokio::sync::Mutex<()>,
}

impl Session {
    pub fn get(&self) -> Option<Arc<TorrentEngine>> {
        self.engine.lock().clone()
    }

    /// A test's own session, if there is none yet.
    #[cfg(test)]
    pub fn set(&self, engine: TorrentEngine) -> bool {
        let mut slot = self.engine.lock();
        let free = slot.is_none();
        if free {
            *slot = Some(Arc::new(engine));
        }
        free
    }

    /// Takes the session away unless someone has it: a job, a window reading a magnet link.
    fn take_unused(&self) -> Option<Arc<TorrentEngine>> {
        let mut slot = self.engine.lock();
        slot.take_if(|e| Arc::strong_count(e) == 1)
    }
}

/// The smaller of two limits, where 0 is none.
fn least(a: u64, b: u64) -> u64 {
    match (a, b) {
        (0, l) | (l, 0) => l,
        _ => a.min(b),
    }
}

impl Core {
    pub(crate) async fn torrent_engine(&self) -> Result<Arc<TorrentEngine>> {
        let engine = match self.0.torrent.get() {
            Some(engine) => engine,
            None => {
                let _one = self.0.torrent.changing.lock().await;
                match self.0.torrent.get() {
                    Some(engine) => engine,
                    None => {
                        let engine = Arc::new(self.start_session().await?);
                        *self.0.torrent.engine.lock() = Some(engine.clone());
                        engine
                    }
                }
            }
        };
        self.apply_torrent_settings();
        // A phone looks later whether it is still needed.
        self.0.wake.session.notify_one();
        Ok(engine)
    }

    async fn start_session(&self) -> Result<TorrentEngine> {
        let s = self.settings();
        let keep = self.torrents_to_keep();
        let config = SessionConfig {
            proxy: jobs::torrent_proxy_url(&s),
            port: s.connection.torrent_port,
            max_peers: s.torrents.max_peers,
            dht: s.torrents.dht,
            upnp: s.torrents.upnp,
            local_discovery: s.torrents.local_discovery,
        };
        TorrentEngine::start(
            &self.0.data_dir.join("torrent-session"),
            s.downloads.default_dir.clone(),
            &|hash| keep(hash),
            &config,
        )
        .await
    }

    /// The settings a running session takes on at once.
    pub(crate) fn apply_torrent_settings(&self) {
        let Some(engine) = self.0.torrent.get() else {
            return;
        };
        let s = self.settings();
        engine.set_extra_trackers(s.connection.extra_trackers());
        engine.set_max_peers(s.torrents.max_peers);
        self.apply_torrent_limits();
    }

    /// The speed limits of the session: the limiter of all downloads counts for both ways, as
    /// ever, and uploading has its own. Finished torrents give way to running downloads: an
    /// upload that fills the line slows down everything that comes in over it.
    pub(crate) fn apply_torrent_limits(&self) {
        let Some(engine) = self.0.torrent.get() else {
            return;
        };
        let (global, upload, downloading) = {
            let st = self.0.state.lock();
            let d = &st.settings.downloads;
            let global = if d.speed_limiter_enabled {
                d.speed_limit
            } else {
                0
            };
            let upload = st.settings.torrents.upload_limit;
            (global, upload, !st.jobs.is_empty())
        };
        let mut up = least(global, upload);
        if downloading && self.uploads_now() {
            up = least(up, seeding::NEXT_TO_DOWNLOADS);
        }
        engine.set_limits(global, up);
    }

    /// Which saved torrents the session should load again: the ones of downloads that aren't
    /// finished or in the trash (#428), and the finished ones that go on uploading. Any other
    /// torrent loaded again holds its files open and brings deleted ones back (#82). Torrents no
    /// download knows are dropped too, unless an unfinished torrent's hash isn't known yet (it
    /// might be that one).
    pub(crate) fn torrents_to_keep(&self) -> impl Fn(&str) -> bool + Send + Sync + 'static {
        let mut active: HashSet<String> = self.seeded_hashes().into_iter().collect();
        let mut finished = HashSet::new();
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

    /// Ends a phone's session once nothing has used it for a while, at once when nothing may use
    /// the connection. The next torrent starts it again.
    pub(super) fn start_session_rest(&self) {
        let weak = Arc::downgrade(&self.0);
        let wake = self.0.wake.clone();
        tokio::spawn(async move {
            loop {
                wake.session.notified().await;
                loop {
                    let Some(inner) = weak.upgrade() else { return };
                    let core = Core(inner);
                    if !core.on_a_phone() || core.0.torrent.get().is_none() || core.session_busy() {
                        // The end of what uses it wakes this again.
                        break;
                    }
                    let wait = if core.no_torrent_may_run() {
                        Duration::ZERO
                    } else {
                        REST_AFTER
                    };
                    drop(core);
                    tokio::select! {
                        _ = tokio::time::sleep(wait) => {}
                        _ = wake.session.notified() => continue,
                    }
                    let Some(inner) = weak.upgrade() else { return };
                    if Core(inner).rest_session().await {
                        break;
                    }
                    // Someone reads a torrent's files right now.
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }
            }
        });
    }

    /// A torrent downloads or uploads.
    fn session_busy(&self) -> bool {
        let downloading = {
            let st = self.0.state.lock();
            st.jobs.keys().chain(st.starting.keys()).any(|id| {
                st.items
                    .get(id)
                    .is_some_and(|i| i.kind == ItemKind::Torrent)
            })
        };
        downloading || self.uploads_now()
    }

    /// False: someone has the session right now.
    pub(super) async fn rest_session(&self) -> bool {
        let _one = self.0.torrent.changing.lock().await;
        if self.session_busy() || self.0.torrent.get().is_none() {
            return true;
        }
        let Some(engine) = self.0.torrent.take_unused() else {
            return false;
        };
        tracing::info!("no torrent runs: the session rests");
        engine.shutdown().await;
        true
    }
}
