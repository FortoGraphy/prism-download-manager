//! Prism Send as one service: it runs while the Prism Send window is open (start/stop), keeps
//! the devices it found, the transfers in both directions and their history, and reports
//! everything as events.

use crate::fsutil;
use crate::history;
use crate::identity::Identity;
use crate::model::*;
use crate::names;
use crate::net;
use crate::proto::*;
use crate::unfinished::Unfinished;
use anyhow::Result;
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet, VecDeque};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};
use tokio::sync::{Notify, Semaphore, broadcast, oneshot};
use tokio::task::JoinHandle;
use tokio::time::MissedTickBehavior;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone)]
pub struct SendConfig {
    pub alias: String,
    pub port: u16,
    /// Where others reach this device when something in between forwards another port to it
    /// (tests: a network that can be broken).
    pub announced_port: Option<u16>,
    /// Prism's data folder: the certificate and the history live in `<data>/send`.
    pub data_dir: PathBuf,
    /// Where received files go.
    pub folder: PathBuf,
    /// Asked of senders when set.
    pub pin: Option<String>,
    /// Fingerprints whose files are accepted without asking, and which never leave a full list.
    pub favourites: Vec<String>,
    /// Phones: a favourite's files ask first too.
    pub always_ask: bool,
    /// Several connections per file to another Prism.
    pub fast: bool,
    /// Tests: listen on 127.0.0.1 only and don't announce or scan.
    pub loopback: bool,
    /// What others see under the name; `None` = this computer's system.
    pub device_model: Option<String>,
    pub device_type: DeviceType,
    /// A text asks first, like files do, and is kept only after a yes. Otherwise it's shown
    /// right away.
    pub ask_before_text: bool,
    /// Phones, where each wake-up costs battery: with nothing on the way it looks around less
    /// often, and it goes through all addresses of a network once in a while instead of after
    /// every start. See also [`SendService::set_looking`].
    pub calm: bool,
}

impl Default for SendConfig {
    fn default() -> Self {
        Self {
            alias: names::random_name().into(),
            port: DEFAULT_PORT,
            announced_port: None,
            data_dir: std::env::temp_dir().join("prism-send"),
            folder: std::env::temp_dir().join("Prism Send"),
            pin: None,
            favourites: Vec::new(),
            always_ask: false,
            fast: true,
            loopback: false,
            device_model: None,
            device_type: DeviceType::Desktop,
            ask_before_text: false,
            calm: false,
        }
    }
}

/// Something to send.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "camelCase")]
pub enum SendItem {
    /// A file or a folder (with everything in it).
    Path(PathBuf),
    Text(String),
}

pub(crate) enum Decision {
    /// Everything but the files with these ids.
    Accept(HashSet<String>),
    Decline,
}

pub(crate) struct InFile {
    pub rel: PathBuf,
    pub size: u64,
    pub file_type: String,
    pub token: Option<String>,
    /// Its name in the folder, once it was taken for it.
    pub place: Place,
    /// The uploads that are writing it.
    pub writers: Vec<Writer>,
    pub done: bool,
    pub failed: bool,
    pub ranges_done: Vec<(u64, u64)>,
    pub received: Arc<AtomicU64>,
}

pub(crate) type Place = Arc<tokio::sync::OnceCell<PathBuf>>;

/// One upload of a file, or of a part of it.
pub(crate) struct Writer {
    pub id: u64,
    pub range: (u64, u64),
    /// The whole file in one piece, written from its start.
    pub whole: bool,
    /// The sender began anew: this one is what is left of a broken connection.
    pub stop: CancellationToken,
    /// It wrote what it could and its end is being dealt with: a newer one waits for that.
    pub ending: bool,
}

impl InFile {
    /// Its name as the screens show it, with `/`.
    pub fn name(&self) -> String {
        self.rel.to_string_lossy().replace('\\', "/")
    }
}

pub(crate) struct Incoming {
    pub id: String,
    pub ip: IpAddr,
    pub peer: PeerRef,
    /// The sender's certificate proved who it is.
    pub verified: bool,
    /// See [`DeviceInfo::sends_again`].
    pub sends_again: bool,
    pub folder: PathBuf,
    /// Free space there when it was offered.
    pub free: Option<u64>,
    pub unfinished: Unfinished,
    pub files: HashMap<String, InFile>,
    /// A text that waits for a yes; then there are no files.
    pub text: Option<String>,
    pub accepted: bool,
    /// Accepted files that are still to come.
    pub left: usize,
    /// Nothing is arriving since then.
    pub quiet_since: Instant,
    /// How much had arrived, and when that last changed.
    pub arrived: (u64, Instant),
    pub decide: Option<oneshot::Sender<Decision>>,
    pub cancel: CancellationToken,
}

/// What arrived in a session that is over: its sender may have missed that and ask again.
pub(crate) struct Ended {
    pub id: String,
    pub ip: IpAddr,
    /// File id → token.
    pub done: HashMap<String, String>,
    pub at: Instant,
}

pub(crate) struct Transfer {
    pub info: TransferInfo,
    pub done: Arc<AtomicU64>,
    pub file_done: HashMap<String, Arc<AtomicU64>>,
    pub cancel: CancellationToken,
    pub last: (u64, Instant),
    pub ema: f64,
    /// Outgoing: the device and the session it gave us, to cancel it.
    pub remote: Option<(Device, String)>,
    /// Outgoing: the device, to withdraw the request before it answered.
    pub target: Option<Device>,
}

impl Transfer {
    /// Who has to hear that this one ended early, and the session there (`None`: its user is
    /// still being asked).
    fn to_tell(&self) -> Option<(Device, Option<String>)> {
        match (&self.remote, self.info.state) {
            (Some((device, session)), _) => Some((device.clone(), Some(session.clone()))),
            (None, TransferState::Waiting | TransferState::NeedPin) => {
                self.target.clone().map(|device| (device, None))
            }
            _ => None,
        }
    }
}

pub(crate) struct Run {
    pub cancel: CancellationToken,
    pub client: reqwest::Client,
    pub port: u16,
    pub scheme: Scheme,
    /// Asks the server, and the search for devices, to open their sockets again.
    pub reopen: [Arc<Notify>; 2],
    /// The server; it's over when its port is free again.
    pub server: Option<JoinHandle<()>>,
}

pub(crate) struct State {
    pub cfg: SendConfig,
    pub identity: Option<Identity>,
    pub status: Status,
    pub devices: HashMap<String, Device>,
    pub incoming: Option<Incoming>,
    pub ended: Vec<Ended>,
    pub transfers: HashMap<String, Transfer>,
    pub order: Vec<String>,
    pub pin_waiters: HashMap<String, oneshot::Sender<Option<String>>>,
    pub pin_failures: HashMap<IpAddr, (u32, Instant)>,
    /// Texts shown right away, by address, in the minute that began then.
    pub texts: HashMap<IpAddr, (u32, Instant)>,
    pub history: Vec<HistoryEntry>,
    pub saved: Saved,
    pub run: Option<Run>,
    /// Bumped whenever the scan should run again.
    pub scan_gen: u64,
    pub disc: crate::discovery::Disc,
    /// See [`SendService::set_looking`].
    pub looking: bool,
    /// Which addresses were all asked last.
    pub scanned: Option<crate::discovery::Scanned>,
    /// When the list of devices was last reported, and whether it changed since.
    pub devices_told: Option<Instant>,
    pub devices_changed: bool,
    /// The sockets are to be opened again once nothing is being sent.
    pub reopen: bool,
    /// How long an accepted transfer may stand still.
    pub patience: Duration,
}

/// How the file of the history stands to the list in memory.
#[derive(Default)]
pub(crate) struct Saved {
    /// It's there and couldn't be read yet: it isn't written over.
    pub unread: bool,
    /// The list couldn't be written; when that was tried.
    pub failed: Option<Instant>,
}

type OnReceived = Arc<dyn Fn(&Path, &str) + Send + Sync>;

pub(crate) struct Inner {
    pub events: broadcast::Sender<SendEvent>,
    pub st: Mutex<State>,
    on_received: Mutex<Option<OnReceived>>,
    /// Held while the history is written.
    saving: Mutex<()>,
    /// An upload ended: whoever waits for its file looks again.
    pub freed: Notify,
    /// Held while a long list of files is read: one at a time.
    pub long_offer: Arc<Semaphore>,
    /// Devices being asked who they are.
    pub asking: Arc<Semaphore>,
    /// There is something to follow: [`Inner::tick`] doesn't rest.
    stir: Notify,
    /// The search has to look at the network, or at [`State::looking`], again.
    pub look: Notify,
    /// The clock of [`Inner::tick`]: it stands still while the system keeps the app frozen.
    last_tick: AtomicI64,
    slept: AtomicBool,
    /// The server's socket fails from now on, until a new one is opened.
    #[cfg(test)]
    pub broken: AtomicBool,
    /// How many times a new one was opened.
    #[cfg(test)]
    pub reopened: AtomicU64,
    #[cfg(test)]
    pub announced: AtomicU64,
    /// How many times [`Inner::tick`] ran.
    #[cfg(test)]
    pub ticks: AtomicU64,
}

/// How long a request waits for the user before it's declined.
pub(crate) const DECIDE_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// Devices not heard from for this long leave the list.
const FORGET_AFTER: Duration = Duration::from_secs(75);
/// More than any network this is made for; somebody inventing devices ends here.
pub(crate) const MAX_DEVICES: usize = 200;
/// The list of devices is reported at most this often.
const DEVICES_EVERY: Duration = Duration::from_millis(250);
/// An accepted transfer with nothing arriving for this long is over.
const PATIENCE: Duration = Duration::from_secs(120);
/// The same when nothing is left but what broke off: another Prism tries for half a minute to
/// send it again.
const BROKEN_OFF: Duration = Duration::from_secs(40);
/// For this long an ended session is known to its sender.
const ENDED_KEPT: Duration = Duration::from_secs(120);
/// Transfers that are over and still in the list; older ones are in the history.
pub(crate) const OVER_KEPT: usize = 50;
/// The history is written again this long after it couldn't be.
const SAVE_AGAIN: Duration = Duration::from_secs(5);
/// Texts one address may show here in a minute; the next ones ask first.
pub(crate) const TEXTS_A_MINUTE: u32 = 10;
/// Between two [`Inner::tick`].
const TICK: Duration = Duration::from_millis(250);
/// The same with [`SendConfig::calm`] and nothing on the way. Well below [`FROZEN_MS`].
const TICK_AT_REST: Duration = Duration::from_secs(2);
/// The app didn't run for this long: the system had frozen it.
const FROZEN_MS: i64 = 5_000;
const HISTORY_FILE: &str = "history.json";
const HISTORY_MAX: usize = 100;

impl Inner {
    pub fn emit(&self, e: SendEvent) {
        if matches!(e, SendEvent::Transfer(_) | SendEvent::Request(_)) {
            self.stir.notify_one();
        }
        let _ = self.events.send(e);
    }

    /// Whether nothing is on the way that [`Self::tick`] has to follow.
    fn at_rest(&self) -> bool {
        let st = self.st.lock();
        st.cfg.calm
            && !st.devices_changed
            && !st.reopen
            && st.incoming.is_none()
            && st.pin_waiters.is_empty()
            && st.transfers.values().all(|t| t.info.state.is_over())
    }

    pub fn our_info(&self, announce: Option<bool>) -> DeviceInfo {
        let st = self.st.lock();
        our_info(&st, announce)
    }

    pub fn emit_status(&self) {
        let s = self.st.lock().status.clone();
        self.emit(SendEvent::Status(s));
    }

    /// Reports the devices now, or with the next tick when they were reported a moment ago.
    pub fn emit_devices(&self) {
        let mut st = self.st.lock();
        let now = Instant::now();
        st.devices_changed = st.run.is_some()
            && st
                .devices_told
                .is_some_and(|t| now.duration_since(t) < DEVICES_EVERY);
        if !st.devices_changed {
            st.devices_told = Some(now);
            self.emit(SendEvent::Devices(device_list(&st)));
        } else {
            self.stir.notify_one();
        }
    }

    pub fn devices(&self) -> Vec<Device> {
        device_list(&self.st.lock())
    }

    /// Adds or refreshes a device; reports the list when something visible changed.
    pub fn upsert_device(&self, mut d: Device) -> Device {
        let changed;
        {
            let mut st = self.st.lock();
            if st
                .identity
                .as_ref()
                .is_some_and(|i| i.fingerprint == d.fingerprint)
            {
                return d;
            }
            // The same device under a new address (or found again by fingerprint).
            let key = d.id.clone();
            let old = st.devices.get(&key).cloned();
            // Anyone on the network can say it has this fingerprint. Once a certificate proved
            // it, only another proof moves the device elsewhere (GHSA-65fm-7m56-7r96).
            if let Some(o) = &old
                && o.verified
                && !d.verified
                && (o.ip != d.ip || o.port != d.port || o.https != d.https)
            {
                return o.clone();
            }
            if let Some(o) = &old {
                d.manual |= o.manual;
                d.verified |= o.verified;
                if d.model.is_none() {
                    d.model = o.model.clone();
                }
            }
            d.favourite = is_favourite(&st.cfg, &d);
            // A device first added by address that now shows its fingerprint replaces the entry.
            let addr_key = format!("{}:{}", d.ip, d.port);
            if key != addr_key
                && let Some(o) = st.devices.remove(&addr_key)
            {
                d.manual |= o.manual;
            }
            changed = old.as_ref().is_none_or(|o| {
                o.alias != d.alias
                    || o.ip != d.ip
                    || o.port != d.port
                    || o.prism != d.prism
                    || o.https != d.https
                    || o.favourite != d.favourite
            });
            if old.is_none() && !make_room(&mut st, &d) {
                return d;
            }
            st.devices.insert(key, d.clone());
        }
        if changed {
            self.emit_devices();
        }
        d
    }

    /// Adds a device that only said who it is. Over HTTPS it's then asked to prove it: that is
    /// what moves a known device to its new address.
    pub fn heard_of(self: &Arc<Self>, d: Device) -> Device {
        let known = self.upsert_device(d.clone());
        let proven = known.verified && known.ip == d.ip && known.port == d.port;
        if d.https && !d.verified && !proven {
            crate::discovery::ask_for_proof(self, &d);
        }
        known
    }

    pub fn forget_stale_devices(&self) {
        let cutoff = now_ms() - FORGET_AFTER.as_millis() as i64;
        let removed = {
            let mut st = self.st.lock();
            let before = st.devices.len();
            st.devices.retain(|_, d| d.manual || d.last_seen >= cutoff);
            before != st.devices.len()
        };
        if removed {
            self.emit_devices();
        }
    }

    /// A transfer as the app sees it, with fresh numbers.
    pub fn transfer_info(t: &Transfer) -> TransferInfo {
        let mut info = t.info.clone();
        info.done = t
            .done
            .load(Ordering::Relaxed)
            .min(info.total.max(t.done.load(Ordering::Relaxed)));
        info.speed = if info.state == TransferState::Sending {
            t.ema as u64
        } else {
            0
        };
        for f in &mut info.files {
            if let Some(a) = t.file_done.get(&f.id) {
                f.done = a.load(Ordering::Relaxed).min(f.size);
            }
        }
        info
    }

    pub fn emit_transfer(&self, id: &str) {
        // Under the lock: "sending" never comes after "done".
        let st = self.st.lock();
        if let Some(t) = st.transfers.get(id) {
            self.emit(SendEvent::Transfer(Self::transfer_info(t)));
        }
    }

    fn emit_history(&self) {
        // Under the lock: an older list never comes after a newer one.
        let st = self.st.lock();
        self.emit(SendEvent::History(st.history.clone()));
    }

    pub fn set_transfer(&self, id: &str, f: impl FnOnce(&mut Transfer)) {
        {
            let mut st = self.st.lock();
            if let Some(t) = st.transfers.get_mut(id) {
                f(t);
            }
        }
        self.emit_transfer(id);
    }

    /// Moves a transfer on, unless it's over: one cancelled a moment ago would come back to life
    /// and never end. Returns whether it moved.
    pub fn go_on(&self, id: &str, f: impl FnOnce(&mut Transfer)) -> bool {
        let moved = {
            let mut st = self.st.lock();
            let t = st.transfers.get_mut(id);
            t.filter(|t| !t.info.state.is_over()).map(f).is_some()
        };
        if moved {
            self.emit_transfer(id);
        }
        moved
    }

    pub fn set_file_state(
        &self,
        transfer: &str,
        file: &str,
        state: FileState,
        path: Option<PathBuf>,
    ) {
        mark_file(&mut self.st.lock(), transfer, file, state, path);
    }

    /// Ends a transfer: its final state, the history line, the event.
    pub fn finish(&self, id: &str, state: TransferState, error: Option<String>) {
        let entry = {
            let mut st = self.st.lock();
            let Some(t) = st.transfers.get_mut(id) else {
                return;
            };
            if t.info.state.is_over() {
                return;
            }
            t.info.state = state;
            t.info.error = error;
            t.info.finished_at = Some(now_ms());
            let info = Self::transfer_info(t);
            // The counters of thousands of files aren't needed any more.
            t.info.files = info.files.clone();
            t.file_done = HashMap::new();
            let ok = matches!(state, TransferState::Done);
            let entry = HistoryEntry {
                id: info.id.clone(),
                direction: info.direction,
                device: info.device.alias.clone(),
                at: info.started_at,
                names: info.files.iter().take(5).map(|f| f.name.clone()).collect(),
                file_count: info.file_count,
                total: info.total,
                text: info.text.clone(),
                folder: info.folder.clone(),
                paths: info
                    .files
                    .iter()
                    .filter_map(|f| f.path.clone())
                    .take(50)
                    .collect(),
                ok,
            };
            // Declined, busy and cancelled-before-start attempts aren't worth a history line.
            let worth = !matches!(state, TransferState::Busy | TransferState::Declined)
                && (ok || info.done > 0 || info.text.is_some() || state == TransferState::Partial);
            if worth {
                st.history.insert(0, entry.clone());
                st.history.truncate(HISTORY_MAX);
            }
            forget_old_transfers(&mut st);
            worth.then_some(entry)
        };
        self.emit_transfer(id);
        if entry.is_some() {
            self.save_history();
            self.emit_history();
        }
    }

    /// Whether this address may show another text without asking.
    pub fn text_allowed(&self, ip: IpAddr) -> bool {
        let mut st = self.st.lock();
        let now = Instant::now();
        st.texts
            .retain(|_, t| now.duration_since(t.1) < Duration::from_secs(60));
        let n = &mut st.texts.entry(ip).or_insert((0, now)).0;
        *n += 1;
        *n <= TEXTS_A_MINUTE
    }

    /// Shows a text that came and keeps it in the history.
    pub fn message(&self, id: String, peer: &PeerRef, text: &str) {
        self.emit(SendEvent::Message(TextMessage {
            id: id.clone(),
            device: peer.clone(),
            text: text.to_string(),
            at: now_ms(),
        }));
        {
            let mut st = self.st.lock();
            st.history.insert(
                0,
                HistoryEntry {
                    id,
                    direction: Direction::In,
                    device: peer.alias.clone(),
                    at: now_ms(),
                    names: Vec::new(),
                    file_count: 0,
                    total: text.len() as u64,
                    // All of it (at most MESSAGE_MAX): the sender was told that it's here.
                    text: Some(text.to_string()),
                    folder: None,
                    paths: Vec::new(),
                    ok: true,
                },
            );
            st.history.truncate(HISTORY_MAX);
        }
        self.save_history();
        self.emit_history();
    }

    fn history_path(&self) -> PathBuf {
        self.st.lock().cfg.data_dir.join("send").join(HISTORY_FILE)
    }

    /// One at a time and always the newest list: two at once would mix in the file.
    pub fn save_history(&self) {
        let _one = self.saving.lock();
        let path = self.history_path();
        let mut found = false;
        if self.st.lock().saved.unread {
            let old = history::load(&path);
            let mut st = self.st.lock();
            // (Cleared meanwhile: then nobody wants the old lines.)
            match old {
                Ok(old) if st.saved.unread => {
                    add_old_lines(&mut st, old);
                    found = true;
                }
                Err(_) if st.saved.unread => {
                    st.saved.failed = Some(Instant::now());
                    return;
                }
                _ => {}
            }
        }
        let list = self.st.lock().history.clone();
        let saved = history::save(&path, &list);
        if let Err(e) = &saved {
            tracing::warn!("send: the history isn't saved: {e}");
        }
        self.st.lock().saved.failed = saved.err().map(|_| Instant::now());
        if found {
            self.emit_history();
        }
    }

    /// Whether the history should be written once more now.
    fn save_again(&self) -> bool {
        let failed = &mut self.st.lock().saved.failed;
        let now = failed.is_some_and(|t| t.elapsed() > SAVE_AGAIN);
        if now {
            *failed = Some(Instant::now());
        }
        now
    }

    pub fn running(&self) -> Option<(reqwest::Client, CancellationToken)> {
        let st = self.st.lock();
        st.run
            .as_ref()
            .map(|r| (r.client.clone(), r.cancel.clone()))
    }

    /// Hands a received file to whoever keeps the list; returns when it's written there.
    pub async fn received(&self, path: &Path, from: &str) {
        let Some(f) = self.on_received.lock().clone() else {
            return;
        };
        let (path, from) = (path.to_path_buf(), from.to_string());
        if let Err(e) = tokio::task::spawn_blocking(move || f(&path, &from)).await {
            tracing::error!("send: a received file wasn't passed on: {e}");
        }
    }

    /// As if the system had kept the app frozen for so long.
    #[cfg(test)]
    pub fn sleep_for_test(&self, ms: i64) {
        self.last_tick.fetch_sub(ms, Ordering::Relaxed);
    }

    /// Opens the sockets again if that was asked for and nothing is being sent.
    fn reopen_when_idle(&self) {
        let mut st = self.st.lock();
        let idle = st.incoming.is_none() && st.transfers.values().all(|t| t.info.state.is_over());
        if st.reopen
            && idle
            && let Some(run) = &st.run
        {
            for r in &run.reopen {
                r.notify_one();
            }
            st.reopen = false;
        }
    }

    /// Four times a second: speeds and moving transfers, and what waited for a while.
    pub fn tick(self: &Arc<Self>) {
        let (devices_changed, reopen, stuck) = {
            let mut st = self.st.lock();
            let now = now_ms();
            let frozen = now - self.last_tick.swap(now, Ordering::Relaxed) > FROZEN_MS;
            if frozen {
                self.slept.store(true, Ordering::Relaxed);
            }
            st.ended.retain(|e| e.at.elapsed() < ENDED_KEPT);
            let patience = st.patience;
            let State {
                incoming,
                transfers,
                ..
            } = &mut *st;
            let stuck = incoming.as_mut().filter(|i| i.accepted).and_then(|i| {
                // While the app was frozen nothing could arrive: the next file may be waiting.
                if frozen || i.files.values().any(|f| !f.writers.is_empty()) {
                    i.quiet_since = Instant::now();
                }
                let done = transfers
                    .get(&i.id)
                    .map_or(0, |t| t.done.load(Ordering::Relaxed));
                if frozen || done != i.arrived.0 {
                    i.arrived = (done, Instant::now());
                }
                let limit = match i.left {
                    0 => patience.min(BROKEN_OFF),
                    _ => patience,
                };
                (i.quiet_since.elapsed() > limit).then(|| i.id.clone())
            });
            (st.devices_changed, st.reopen, stuck)
        };
        if devices_changed {
            self.emit_devices();
        }
        if reopen {
            self.reopen_when_idle();
        }
        if let Some(id) = stuck {
            // The sender is gone, or it ended without saying so (older Prisms do when they can't
            // read a file). Everybody else would hear "busy" for good.
            tracing::info!("send: nothing arrives any more, the transfer is over");
            let me = self.clone();
            tokio::spawn(async move {
                crate::server::end_session(&me, &id, "connectionLost").await;
            });
        }
        let ids: Vec<String> = {
            let mut st = self.st.lock();
            let now = Instant::now();
            let mut ids = Vec::new();
            for (id, t) in st.transfers.iter_mut() {
                if t.info.state != TransferState::Sending {
                    continue;
                }
                let done = t.done.load(Ordering::Relaxed);
                let dt = now.duration_since(t.last.1).as_secs_f64();
                if dt >= 0.2 {
                    let rate = done.saturating_sub(t.last.0) as f64 / dt;
                    t.ema = if t.ema == 0.0 {
                        rate
                    } else {
                        t.ema * 0.7 + rate * 0.3
                    };
                    t.last = (done, now);
                    ids.push(id.clone());
                }
            }
            ids
        };
        for id in ids {
            self.emit_transfer(&id);
        }
    }
}

fn device_list(st: &State) -> Vec<Device> {
    let mut v: Vec<Device> = st.devices.values().cloned().collect();
    v.sort_by(|a, b| {
        b.favourite
            .cmp(&a.favourite)
            .then(a.alias.to_lowercase().cmp(&b.alias.to_lowercase()))
    });
    v
}

/// Makes room for a new device in a full list, if it proved who it is or the user added it. The
/// first to go is one that didn't prove it. Then one from the address that has the most of them:
/// anybody can make hundreds of certificates, but each of the others has an address of its own.
/// Those go only for a device the user wants.
fn make_room(st: &mut State, new: &Device) -> bool {
    if st.devices.len() < MAX_DEVICES {
        return true;
    }
    if !new.verified && !new.manual {
        return false;
    }
    let mut from: HashMap<&str, usize> = HashMap::from([(new.ip.as_str(), 1)]);
    for d in st.devices.values() {
        *from.entry(&d.ip).or_default() += 1;
    }
    let wanted = new.manual || is_favourite(&st.cfg, new);
    let out = st
        .devices
        .values()
        .filter(|d| !d.manual && !d.favourite)
        .map(|d| {
            let same = if d.verified { from[d.ip.as_str()] } else { 0 };
            ((d.verified, std::cmp::Reverse(same), d.last_seen), d)
        })
        .min_by_key(|(order, _)| *order)
        .filter(|((verified, same, _), _)| !verified || same.0 > 1 || wanted)
        .map(|(_, d)| d.id.clone());
    out.is_some_and(|id| st.devices.remove(&id).is_some())
}

pub(crate) fn mark_file(
    st: &mut State,
    transfer: &str,
    file: &str,
    state: FileState,
    path: Option<PathBuf>,
) {
    let Some(t) = st.transfers.get_mut(transfer) else {
        return;
    };
    let over = t.info.state.is_over();
    if let Some(f) = t.info.files.iter_mut().find(|f| f.id == file) {
        f.state = state;
        if over && state == FileState::Done {
            f.done = f.size;
        }
        if path.is_some() {
            f.path = path;
        }
    }
}

/// The history file could be read after all: its lines come after those of this run.
fn add_old_lines(st: &mut State, old: Vec<HistoryEntry>) {
    let new: HashSet<String> = st.history.iter().map(|h| h.id.clone()).collect();
    let old = old.into_iter().filter(|h| !new.contains(&h.id));
    st.history.extend(old);
    st.history.truncate(HISTORY_MAX);
    st.saved.unread = false;
}

/// Of the transfers that are over the last ones stay in memory; the history has the others.
fn forget_old_transfers(st: &mut State) {
    let over = st.transfers.iter().filter(|(_, t)| t.info.state.is_over());
    let mut over: Vec<_> = over
        .map(|(id, t)| (std::cmp::Reverse(t.info.finished_at), id.clone()))
        .collect();
    if over.len() <= OVER_KEPT {
        return;
    }
    over.sort();
    for (_, id) in over.drain(OVER_KEPT..) {
        st.transfers.remove(&id);
    }
    let State {
        order, transfers, ..
    } = st;
    order.retain(|id| transfers.contains_key(id));
}

pub(crate) fn our_info(st: &State, announce: Option<bool>) -> DeviceInfo {
    let (port, scheme) = st
        .run
        .as_ref()
        .map(|r| (r.port, r.scheme))
        .unwrap_or((st.cfg.port, Scheme::Https));
    DeviceInfo {
        alias: st.cfg.alias.clone(),
        version: PROTOCOL_VERSION.into(),
        device_model: Some(
            st.cfg
                .device_model
                .clone()
                .unwrap_or_else(|| DEVICE_MODEL.into()),
        ),
        device_type: Some(st.cfg.device_type),
        fingerprint: st
            .identity
            .as_ref()
            .map(|i| i.fingerprint.clone())
            .unwrap_or_default(),
        port: Some(st.cfg.announced_port.unwrap_or(port)),
        protocol: Some(scheme),
        download: false,
        announce,
        announcement: announce,
        prism: Some(PrismCaps {
            version: PRISM_EXTENSION,
            parts: true,
        }),
    }
}

/// A device from what it said about itself and where it was reached.
pub(crate) fn device_from(
    info: &DeviceInfo,
    ip: IpAddr,
    port: u16,
    https: bool,
    proven: Option<String>,
    manual: bool,
) -> Device {
    let verified = proven.is_some();
    // Real ones have 64 characters.
    let fingerprint = proven
        .or_else(|| Some(info.fingerprint.clone()).filter(|f| f.len() <= 128))
        .unwrap_or_default();
    let id = if fingerprint.is_empty() {
        format!("{ip}:{port}")
    } else {
        fingerprint.clone()
    };
    Device {
        id,
        alias: {
            let a = names::clean_alias(&info.alias);
            if a.is_empty() { ip.to_string() } else { a }
        },
        model: info
            .device_model
            .as_deref()
            .map(names::clean_alias)
            .filter(|m| !m.is_empty()),
        device_type: info.device_type.unwrap_or_default(),
        ip: ip.to_string(),
        port,
        https,
        fingerprint,
        verified,
        prism: info.prism.as_ref().is_some_and(|p| p.version >= 1),
        favourite: false,
        manual,
        last_seen: now_ms(),
    }
}

/// Whether the user lets this device's files in without asking. Only a device whose certificate
/// proved who it is: the fingerprint alone is no secret.
fn is_favourite(cfg: &SendConfig, d: &Device) -> bool {
    d.verified && !d.fingerprint.is_empty() && cfg.favourites.contains(&d.fingerprint)
}

pub(crate) fn peer_ref(d: &Device) -> PeerRef {
    PeerRef {
        id: d.id.clone(),
        alias: d.alias.clone(),
        device_type: d.device_type,
        prism: d.prism,
    }
}

pub struct SendService {
    pub(crate) inner: Arc<Inner>,
    /// One start or stop at a time.
    switching: tokio::sync::Mutex<()>,
}

impl Default for SendService {
    fn default() -> Self {
        Self::new()
    }
}

/// See [`SendService::events`].
pub struct Events {
    inner: Weak<Inner>,
    rx: broadcast::Receiver<SendEvent>,
    next: VecDeque<SendEvent>,
    /// The request last told about, until its end was.
    asked: Option<String>,
    /// Transfers whose end was told: the window may have put them away since.
    over: HashSet<String>,
}

impl Events {
    /// The next one; nothing when the service is gone.
    pub async fn next(&mut self) -> Option<SendEvent> {
        use broadcast::error::RecvError;
        let e = loop {
            if let Some(e) = self.next.pop_front() {
                break e;
            }
            match self.rx.recv().await {
                Ok(e) => break e,
                Err(RecvError::Lagged(_)) => self.next = self.missed()?,
                Err(RecvError::Closed) => return None,
            }
        };
        match &e {
            SendEvent::Request(r) => self.asked = Some(r.id.clone()),
            SendEvent::RequestClosed { id, .. } if self.asked.as_ref() == Some(id) => {
                self.asked = None;
            }
            SendEvent::Transfer(t) if t.state.is_over() => {
                self.over.insert(t.id.clone());
            }
            _ => {}
        }
        Some(e)
    }

    /// How everything is now.
    fn missed(&mut self) -> Option<VecDeque<SendEvent>> {
        let inner = self.inner.upgrade()?;
        let st = inner.st.lock();
        self.over.retain(|id| st.transfers.contains_key(id));
        let mut now = VecDeque::from([
            SendEvent::Status(st.status.clone()),
            SendEvent::Devices(device_list(&st)),
            SendEvent::History(st.history.clone()),
        ]);
        let transfers = st.order.iter().filter(|id| !self.over.contains(*id));
        let transfers = transfers.filter_map(|id| st.transfers.get(id));
        now.extend(transfers.map(|t| SendEvent::Transfer(Inner::transfer_info(t))));
        let asks = st.incoming.as_ref().filter(|i| !i.accepted);
        if let Some(id) = &self.asked
            && asks.is_none_or(|r| r.id != *id)
        {
            now.push_back(SendEvent::RequestClosed {
                id: id.clone(),
                reason: "missed".into(),
            });
        }
        now.extend(asks.map(|r| SendEvent::Request(request_of(r))));
        Some(now)
    }
}

impl SendService {
    pub fn new() -> Self {
        let (events, _) = broadcast::channel(1024);
        let cfg = SendConfig::default();
        let status = Status {
            running: false,
            alias: cfg.alias.clone(),
            fingerprint: String::new(),
            port: cfg.port,
            https: true,
            interfaces: Vec::new(),
            multicast: false,
            problem: None,
            detail: None,
            other_port: false,
            pin: false,
            presets: names::PRESETS.to_vec(),
            loopback: false,
            scanning: false,
        };
        Self {
            switching: Default::default(),
            inner: Arc::new(Inner {
                events,
                on_received: Default::default(),
                saving: Default::default(),
                freed: Notify::new(),
                long_offer: Arc::new(Semaphore::new(1)),
                asking: Arc::new(Semaphore::new(64)),
                stir: Notify::new(),
                look: Notify::new(),
                last_tick: AtomicI64::new(0),
                slept: AtomicBool::new(false),
                #[cfg(test)]
                broken: AtomicBool::new(false),
                #[cfg(test)]
                reopened: AtomicU64::new(0),
                #[cfg(test)]
                announced: AtomicU64::new(0),
                #[cfg(test)]
                ticks: AtomicU64::new(0),
                st: Mutex::new(State {
                    cfg,
                    identity: None,
                    status,
                    devices: HashMap::new(),
                    incoming: None,
                    ended: Vec::new(),
                    transfers: HashMap::new(),
                    order: Vec::new(),
                    pin_waiters: HashMap::new(),
                    pin_failures: HashMap::new(),
                    texts: HashMap::new(),
                    history: Vec::new(),
                    saved: Saved::default(),
                    run: None,
                    scan_gen: 0,
                    disc: Default::default(),
                    looking: true,
                    scanned: None,
                    devices_told: None,
                    devices_changed: false,
                    reopen: false,
                    patience: PATIENCE,
                }),
            }),
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<SendEvent> {
        self.inner.events.subscribe()
    }

    /// The events for a window that builds on every one of them: where some were missed (its
    /// computer was busy), the state they led to comes instead.
    pub fn events(&self) -> Events {
        Events {
            inner: Arc::downgrade(&self.inner),
            rx: self.subscribe(),
            next: VecDeque::new(),
            asked: None,
            over: HashSet::new(),
        }
    }

    /// `f` is called with every received file and its sender's name, on a thread where it may
    /// wait, before the sender hears that the file is here. Unlike events none is ever missed.
    pub fn on_received(&self, f: impl Fn(&Path, &str) + Send + Sync + 'static) {
        *self.inner.on_received.lock() = Some(Arc::new(f));
    }

    /// Removes the pieces of files that were arriving when the app was ended. `start` does it
    /// too; an app that may not start Prism Send for a long time does it when it opens.
    pub async fn clean_up(&self, data_dir: &Path, folder: &Path) {
        let _one = self.switching.lock().await;
        if !self.is_running() {
            let (data, folder) = (data_dir.to_path_buf(), folder.to_path_buf());
            let work = move || crate::unfinished::clean_up(&data, &folder);
            let _ = tokio::task::spawn_blocking(work).await;
        }
    }

    pub fn is_running(&self) -> bool {
        self.inner.st.lock().run.is_some()
    }

    /// The app is on the screen again. A system that froze it (`frozen`, or found out here) may
    /// have taken its sockets without a word: new ones are opened as soon as nothing is being
    /// sent, and this device announces itself.
    pub fn wake(&self, frozen: bool) {
        if !self.is_running() {
            return;
        }
        {
            // Under the lock, like the tick that may be finding out right now.
            let mut st = self.inner.st.lock();
            let gap = now_ms() - self.inner.last_tick.swap(now_ms(), Ordering::Relaxed);
            let slept = self.inner.slept.swap(false, Ordering::Relaxed);
            if !slept && gap <= FROZEN_MS && !frozen {
                return;
            }
            st.reopen = true;
        }
        self.inner.reopen_when_idle();
    }

    /// Starts listening and looking for devices. Starting again while running only applies `cfg`.
    pub async fn start(&self, mut cfg: SendConfig) -> Result<Status> {
        cfg.alias = names::clean_alias(&cfg.alias);
        if cfg.alias.is_empty() {
            cfg.alias = names::random_name().into();
        }
        let _one = self.switching.lock().await;
        if self.is_running() {
            self.set_config(cfg);
            return Ok(self.status());
        }
        let send_dir = cfg.data_dir.join("send");
        let identity = {
            let (dir, data, folder) = (send_dir.clone(), cfg.data_dir.clone(), cfg.folder.clone());
            tokio::task::spawn_blocking(move || {
                crate::unfinished::clean_up(&data, &folder);
                Identity::load_or_create(&dir)
            })
            .await??
        };
        let path = send_dir.join(HISTORY_FILE);
        let history = tokio::task::spawn_blocking(move || {
            // Another program may hold it for a moment.
            for wait in [100, 400] {
                if let Ok(h) = history::load(&path) {
                    return Ok(h);
                }
                std::thread::sleep(Duration::from_millis(wait));
            }
            history::load(&path)
        })
        .await?;
        let interfaces = if cfg.loopback {
            Vec::new()
        } else {
            net::interfaces()
        };
        let bind_ip = if cfg.loopback {
            Ipv4Addr::LOCALHOST
        } else {
            Ipv4Addr::UNSPECIFIED
        };
        let (listener, port) = match bind_port(bind_ip, cfg.port).await {
            Ok(v) => v,
            Err(e) => {
                let mut st = self.inner.st.lock();
                st.cfg = cfg;
                st.status.running = false;
                st.status.problem = Some(cannot_listen(&e).into());
                st.status.detail = Some(format!("{e}"));
                drop(st);
                self.inner.emit_status();
                return Ok(self.status());
            }
        };
        let acceptor = crate::server::tls_acceptor(&identity)?;
        let client = crate::client::build(&identity)?;
        let cancel = CancellationToken::new();
        let reopen = [Arc::new(Notify::new()), Arc::new(Notify::new())];
        self.inner.last_tick.store(now_ms(), Ordering::Relaxed);
        self.inner.slept.store(false, Ordering::Relaxed);
        {
            let mut st = self.inner.st.lock();
            st.reopen = false;
            st.status = Status {
                running: true,
                alias: cfg.alias.clone(),
                fingerprint: identity.fingerprint.clone(),
                port,
                https: true,
                interfaces: interfaces.clone(),
                multicast: false,
                problem: (!cfg.loopback && interfaces.is_empty()).then(|| "noNetwork".to_string()),
                detail: None,
                other_port: port != cfg.port,
                pin: cfg.pin.as_deref().is_some_and(|p| !p.is_empty()),
                presets: names::PRESETS.to_vec(),
                loopback: cfg.loopback,
                scanning: false,
            };
            st.identity = Some(identity);
            match history {
                Ok(old) if st.saved.unread => add_old_lines(&mut st, old),
                Ok(old) if st.saved.failed.is_none() => st.history = old,
                // The list in memory is the newer one.
                Ok(_) => {}
                Err(e) => {
                    tracing::warn!("send: the history can't be read now: {e}");
                    st.saved.unread = true;
                    st.saved.failed = Some(Instant::now());
                }
            }
            st.devices.clear();
            st.run = Some(Run {
                cancel: cancel.clone(),
                client,
                port,
                scheme: Scheme::Https,
                reopen: reopen.clone(),
                server: None,
            });
            st.cfg = cfg.clone();
        }
        let router = crate::server::router(self.inner.clone());
        let [reopen_server, reopen_search] = reopen;
        let server = tokio::spawn(crate::server::serve(
            self.inner.clone(),
            listener,
            acceptor,
            router,
            cancel.clone(),
            reopen_server,
        ));
        if let Some(run) = &mut self.inner.st.lock().run {
            run.server = Some(server);
        }
        {
            let inner = self.inner.clone();
            let cancel = cancel.clone();
            tokio::spawn(async move {
                let mut every = tokio::time::interval(TICK);
                every.set_missed_tick_behavior(MissedTickBehavior::Delay);
                loop {
                    let rest = inner.at_rest();
                    tokio::select! {
                        _ = cancel.cancelled() => break,
                        _ = every.tick(), if !rest => {}
                        _ = tokio::time::sleep(TICK_AT_REST), if rest => {}
                        _ = inner.stir.notified(), if rest => {}
                    }
                    #[cfg(test)]
                    inner.ticks.fetch_add(1, Ordering::Relaxed);
                    inner.tick();
                    if inner.save_again() {
                        let inner = inner.clone();
                        tokio::task::spawn_blocking(move || inner.save_history());
                    }
                }
            });
        }
        if !cfg.loopback {
            tokio::spawn(crate::discovery::run(
                self.inner.clone(),
                cancel.clone(),
                reopen_search,
            ));
        }
        tracing::info!("Prism Send listening on port {port}");
        self.inner.emit_status();
        self.inner.emit_devices();
        self.inner.emit_history();
        Ok(self.status())
    }

    /// Stops listening; running transfers are cancelled.
    pub async fn stop(&self) {
        let _one = self.switching.lock().await;
        let (run, going, incoming) = {
            let mut st = self.inner.st.lock();
            let run = st.run.take();
            let going: Vec<_> = st
                .transfers
                .iter()
                .filter(|(_, t)| !t.info.state.is_over())
                .map(|(id, t)| (id.clone(), t.cancel.clone(), t.to_tell()))
                .collect();
            let incoming = st.incoming.take();
            for w in st.pin_waiters.drain() {
                let _ = w.1.send(None);
            }
            st.status.running = false;
            st.status.multicast = false;
            st.devices.clear();
            (run, going, incoming)
        };
        let Some(run) = run else { return };
        if let Some(mut inc) = incoming {
            inc.cancel.cancel();
            if let Some(d) = inc.decide.take() {
                let _ = d.send(Decision::Decline);
            }
            if !inc.accepted {
                self.inner.emit(SendEvent::RequestClosed {
                    id: inc.id.clone(),
                    reason: "stopped".into(),
                });
            }
            remove_unfinished(inc).await;
        }
        for (id, _, _) in &going {
            self.inner.finish(id, TransferState::Cancelled, None);
        }
        // All of them at once: whoever is away would hold up the others.
        let told = going.iter().filter_map(|(_, _, tell)| tell.as_ref());
        let told = told.map(|(dev, session)| {
            crate::client::cancel(&run.client, dev, session.as_deref(), false)
        });
        let told = futures_util::future::join_all(told);
        let _ = tokio::time::timeout(Duration::from_secs(2), told).await;
        for (_, cancel, _) in &going {
            cancel.cancel();
        }
        run.cancel.cancel();
        // The next start gets the same port, where the others know this device.
        if let Some(server) = run.server {
            let _ = tokio::time::timeout(Duration::from_secs(2), server).await;
        }
        self.inner.emit_status();
        self.inner.emit_devices();
        if self.inner.st.lock().saved.failed.is_some() {
            let inner = self.inner.clone();
            let _ = tokio::task::spawn_blocking(move || inner.save_history()).await;
        }
    }

    pub fn status(&self) -> Status {
        self.inner.st.lock().status.clone()
    }

    pub fn devices(&self) -> Vec<Device> {
        self.inner.devices()
    }

    pub fn transfers(&self) -> Vec<TransferInfo> {
        let st = self.inner.st.lock();
        st.order
            .iter()
            .filter_map(|id| st.transfers.get(id))
            .map(Inner::transfer_info)
            .collect()
    }

    pub fn history(&self) -> Vec<HistoryEntry> {
        self.inner.st.lock().history.clone()
    }

    /// The request waiting for an answer, if any.
    pub fn pending_request(&self) -> Option<IncomingRequest> {
        let st = self.inner.st.lock();
        let inc = st.incoming.as_ref().filter(|i| !i.accepted)?;
        Some(request_of(inc))
    }

    pub fn clear_history(&self) {
        {
            let mut st = self.inner.st.lock();
            st.history.clear();
            // The lines that couldn't be read go as well.
            st.saved.unread = false;
        }
        history::forget_copy(&self.inner.history_path());
        self.inner.save_history();
        self.inner.emit_history();
    }

    /// Applies changed settings; a new name is announced right away.
    pub fn set_config(&self, mut cfg: SendConfig) {
        cfg.alias = names::clean_alias(&cfg.alias);
        let renamed;
        {
            let mut st = self.inner.st.lock();
            if cfg.alias.is_empty() {
                cfg.alias = st.cfg.alias.clone();
            }
            renamed = st.cfg.alias != cfg.alias;
            st.status.alias = cfg.alias.clone();
            st.status.pin = cfg.pin.as_deref().is_some_and(|p| !p.is_empty());
            for d in st.devices.values_mut() {
                d.favourite = is_favourite(&cfg, d);
            }
            // The port, the data folder and loopback only change with a restart.
            let keep = (st.cfg.port, st.cfg.data_dir.clone(), st.cfg.loopback);
            st.cfg = cfg;
            (st.cfg.port, st.cfg.data_dir, st.cfg.loopback) = keep;
        }
        self.inner.emit_status();
        self.inner.emit_devices();
        if renamed && self.is_running() {
            let inner = self.inner.clone();
            tokio::spawn(async move { crate::discovery::announce_now(&inner).await });
        }
    }

    /// Whether somebody wants to find a device here (`true` until said otherwise). Without it
    /// this one only listens and answers, so that others find it: it announces nothing and asks
    /// no addresses.
    pub fn set_looking(&self, on: bool) {
        let was = std::mem::replace(&mut self.inner.st.lock().looking, on);
        if was != on {
            self.inner.look.notify_one();
        }
    }

    pub fn is_looking(&self) -> bool {
        self.inner.st.lock().looking
    }

    /// The device is on another network: no need to wait until that is noticed.
    pub fn network_changed(&self) {
        self.inner.look.notify_one();
    }

    /// Announces again and scans the network.
    pub fn refresh(&self) {
        if !self.is_running() {
            return;
        }
        let inner = self.inner.clone();
        tokio::spawn(async move {
            inner.st.lock().scan_gen += 1;
            crate::discovery::refresh_interfaces(&inner);
            crate::discovery::announce_now(&inner).await;
            crate::discovery::scan(&inner).await;
        });
    }

    /// Adds a device by its address ("192.168.1.20" or "192.168.1.20:53317").
    pub async fn add_device(&self, address: &str) -> Result<Device, String> {
        let (client, _) = self.inner.running().ok_or("notRunning")?;
        let (ip, port) = parse_address(address).ok_or("badAddress")?;
        let our = self.inner.our_info(None);
        let mut last = String::from("unreachable");
        for scheme in [Scheme::Https, Scheme::Http] {
            match crate::client::register(&client, scheme, ip, port, &our).await {
                Ok((info, fp)) => {
                    let d = device_from(&info, ip, port, scheme == Scheme::Https, fp, true);
                    if self
                        .inner
                        .st
                        .lock()
                        .identity
                        .as_ref()
                        .is_some_and(|i| i.fingerprint == d.fingerprint)
                    {
                        return Err("itsMe".into());
                    }
                    return Ok(self.inner.upsert_device(d));
                }
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    /// Forgets a device added by its address.
    pub fn remove_device(&self, id: &str) {
        self.inner.st.lock().devices.remove(id);
        self.inner.emit_devices();
    }

    /// Sends to each device; returns one transfer per device.
    pub fn send(&self, device_ids: &[String], items: Vec<SendItem>) -> Result<Vec<String>, String> {
        if items.is_empty() {
            return Err("nothingToSend".into());
        }
        let devices: Vec<Device> = {
            let st = self.inner.st.lock();
            if st.run.is_none() {
                return Err("notRunning".into());
            }
            device_ids
                .iter()
                .filter_map(|id| st.devices.get(id).cloned())
                .collect()
        };
        if devices.is_empty() {
            return Err("noDevice".into());
        }
        let mut ids = Vec::new();
        for dev in devices {
            let id = crate::outgoing::start(self.inner.clone(), dev, items.clone());
            ids.push(id);
        }
        Ok(ids)
    }

    /// The PIN the other device asked for (`None` gives up).
    pub fn provide_pin(&self, transfer_id: &str, pin: Option<String>) {
        if let Some(w) = self.inner.st.lock().pin_waiters.remove(transfer_id) {
            let _ = w.send(pin);
        }
    }

    /// Cancels a transfer in either direction.
    pub async fn cancel(&self, transfer_id: &str) {
        let (tell, incoming) = {
            let mut st = self.inner.st.lock();
            let Some(t) = st.transfers.get(transfer_id) else {
                return;
            };
            if t.info.state.is_over() {
                return;
            }
            t.cancel.cancel();
            let tell = t.to_tell();
            let incoming = if t.info.direction == Direction::In
                && st.incoming.as_ref().is_some_and(|i| i.id == transfer_id)
            {
                st.incoming.take()
            } else {
                None
            };
            if let Some(w) = st.pin_waiters.remove(transfer_id) {
                let _ = w.send(None);
            }
            (tell, incoming)
        };
        // The screen doesn't wait for a device that may be gone.
        self.inner
            .finish(transfer_id, TransferState::Cancelled, None);
        if let Some(inc) = incoming {
            inc.cancel.cancel();
            remove_unfinished(inc).await;
        }
        if let (Some((client, _)), Some((dev, session))) = (self.inner.running(), tell) {
            // Three seconds at most. Without a session it closes the question it's showing.
            let _ = crate::client::cancel(&client, &dev, session.as_deref(), false).await;
        }
    }

    /// The user's answer to a request: accept all (`files` = None), some, or decline. `files`
    /// are chosen from those the request listed; the ones it only counted weren't up for
    /// choosing and come too.
    pub fn respond(&self, request_id: &str, accept: bool, files: Option<Vec<String>>) {
        let skip = match (files, self.pending_request()) {
            (Some(files), Some(r)) => {
                let files: HashSet<String> = files.into_iter().collect();
                r.files
                    .into_iter()
                    .map(|f| f.id)
                    .filter(|id| !files.contains(id))
                    .collect()
            }
            _ => Vec::new(),
        };
        self.answer(request_id, accept, skip);
    }

    /// The user's answer by what isn't wanted: everything offered comes except the files with
    /// these ids.
    pub fn answer(&self, request_id: &str, accept: bool, skip: Vec<String>) {
        let mut st = self.inner.st.lock();
        if let Some(inc) = st.incoming.as_mut().filter(|i| i.id == request_id)
            && let Some(tx) = inc.decide.take()
        {
            let _ = tx.send(if accept {
                Decision::Accept(skip.into_iter().collect())
            } else {
                Decision::Decline
            });
        }
    }
}

/// Opens the server's socket again, on the same port if it can, and doesn't give up.
pub(crate) async fn listen_again(inner: &Inner) -> tokio::net::TcpListener {
    loop {
        let (ip, port) = {
            let st = inner.st.lock();
            let ip = if st.cfg.loopback {
                Ipv4Addr::LOCALHOST
            } else {
                Ipv4Addr::UNSPECIFIED
            };
            (ip, st.run.as_ref().map_or(st.cfg.port, |r| r.port))
        };
        let bound = bind_port(ip, port).await;
        {
            let mut st = inner.st.lock();
            match &bound {
                Ok((_, port)) => {
                    if let Some(r) = &mut st.run {
                        r.port = *port;
                    }
                    st.status.port = *port;
                    st.status.other_port = *port != st.cfg.port;
                    if matches!(
                        st.status.problem.as_deref(),
                        Some("portBusy" | "startFailed")
                    ) {
                        st.status.problem = None;
                        st.status.detail = None;
                    }
                }
                Err(e) => {
                    st.status.problem = Some(cannot_listen(e).into());
                    st.status.detail = Some(format!("{e}"));
                }
            }
        }
        inner.emit_status();
        match bound {
            Ok((l, port)) => {
                tracing::info!("Prism Send listening again on port {port}");
                #[cfg(test)]
                {
                    inner.broken.store(false, Ordering::Relaxed);
                    inner.reopened.fetch_add(1, Ordering::Relaxed);
                }
                return l;
            }
            Err(e) => {
                tracing::warn!("Prism Send can't listen again: {e:#}");
                tokio::time::sleep(Duration::from_secs(3)).await;
            }
        }
    }
}

/// Binds the usual port, or one of the next ten when another app has it.
pub(crate) async fn bind_port(
    ip: Ipv4Addr,
    port: u16,
) -> std::io::Result<(tokio::net::TcpListener, u16)> {
    let mut last = std::io::Error::from(std::io::ErrorKind::AddrInUse);
    for p in port..=port.saturating_add(10) {
        match tokio::net::TcpListener::bind(SocketAddr::from((ip, p))).await {
            Ok(l) => {
                let real = l.local_addr().map(|a| a.port()).unwrap_or(p);
                return Ok((l, real));
            }
            Err(e) if port_taken(&e) => last = e,
            // The next port wouldn't help.
            Err(e) => return Err(e),
        }
    }
    Err(last)
}

/// Another app has the port. (Windows says "permission denied" when the system keeps it for one.)
fn port_taken(e: &std::io::Error) -> bool {
    use std::io::ErrorKind::{AddrInUse, PermissionDenied};
    matches!(e.kind(), AddrInUse | PermissionDenied)
}

/// The code for why nobody can connect to this device.
pub(crate) fn cannot_listen(e: &std::io::Error) -> &'static str {
    if port_taken(e) {
        "portBusy"
    } else {
        "startFailed"
    }
}

pub(crate) fn parse_address(s: &str) -> Option<(IpAddr, u16)> {
    let s = s
        .trim()
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_end_matches('/');
    if let Ok(sa) = s.parse::<SocketAddr>() {
        return Some((sa.ip(), sa.port()));
    }
    s.parse::<IpAddr>().ok().map(|ip| (ip, DEFAULT_PORT))
}

pub(crate) fn request_of(inc: &Incoming) -> IncomingRequest {
    let mut files: Vec<IncomingFile> = inc
        .files
        .iter()
        .map(|(id, f)| IncomingFile {
            id: id.clone(),
            name: f.name(),
            size: f.size,
            file_type: f.file_type.clone(),
        })
        .collect();
    // The same order every time: what the user unticks is what was shown.
    files.sort_by_cached_key(|f| (f.name.to_lowercase(), f.id.clone()));
    let total = match &inc.text {
        Some(t) => t.len() as u64,
        None => files.iter().fold(0u64, |a, f| a.saturating_add(f.size)),
    };
    let count = files.len();
    let more = files
        .split_off(count.min(500))
        .into_iter()
        .map(|f| f.id)
        .collect();
    IncomingRequest {
        id: inc.id.clone(),
        device: inc.peer.clone(),
        ip: inc.ip.to_string(),
        verified: inc.verified,
        files,
        more,
        file_count: count,
        total,
        text: inc.text.is_some(),
        folder: inc.folder.clone(),
        free_space: inc.free,
        at: now_ms(),
    }
}

/// Deletes the unfinished pieces of an incoming session.
pub(crate) async fn remove_unfinished(inc: Incoming) {
    let work = move || {
        let mut all_gone = true;
        for f in inc.files.values() {
            if !f.done
                && let Some(p) = f.place.get()
                && let Err(e) = std::fs::remove_file(fsutil::part_path(p))
            {
                all_gone &= e.kind() == std::io::ErrorKind::NotFound;
            }
        }
        if all_gone {
            inc.unfinished.clear();
        }
    };
    let _ = tokio::task::spawn_blocking(work).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_addresses() {
        assert_eq!(
            parse_address("192.168.1.5"),
            Some(("192.168.1.5".parse().unwrap(), DEFAULT_PORT))
        );
        assert_eq!(
            parse_address(" 10.0.0.2:53318 "),
            Some(("10.0.0.2".parse().unwrap(), 53318))
        );
        assert_eq!(
            parse_address("https://10.0.0.2:53318/"),
            Some(("10.0.0.2".parse().unwrap(), 53318))
        );
        assert_eq!(parse_address("phone"), None);
    }
}
