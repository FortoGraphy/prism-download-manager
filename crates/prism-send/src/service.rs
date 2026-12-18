//! Prism Send as one service: it runs while the Prism Send window is open (start/stop), keeps
//! the devices it found, the transfers in both directions and their history, and reports
//! everything as events.

use crate::fsutil;
use crate::identity::Identity;
use crate::model::*;
use crate::names;
use crate::net;
use crate::proto::*;
use anyhow::{Context, Result};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, oneshot};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone)]
pub struct SendConfig {
    pub alias: String,
    pub port: u16,
    /// Prism's data folder: the certificate and the history live in `<data>/send`.
    pub data_dir: PathBuf,
    /// Where received files go.
    pub folder: PathBuf,
    /// Asked of senders when set.
    pub pin: Option<String>,
    /// Fingerprints whose files are accepted without asking.
    pub favourites: Vec<String>,
    /// Several connections per file to another Prism.
    pub fast: bool,
    /// Tests: listen on 127.0.0.1 only and don't announce or scan.
    pub loopback: bool,
}

impl Default for SendConfig {
    fn default() -> Self {
        Self {
            alias: names::random_name().into(),
            port: DEFAULT_PORT,
            data_dir: std::env::temp_dir().join("prism-send"),
            folder: std::env::temp_dir().join("Prism Send"),
            pin: None,
            favourites: Vec::new(),
            fast: true,
            loopback: false,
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
    Accept(Option<Vec<String>>),
    Decline,
}

pub(crate) struct InFile {
    pub dto: FileDto,
    pub rel: PathBuf,
    pub token: Option<String>,
    pub final_path: Option<PathBuf>,
    pub busy: bool,
    pub done: bool,
    pub failed: bool,
    pub ranges_done: Vec<(u64, u64)>,
    pub ranges_busy: Vec<(u64, u64)>,
    pub received: Arc<AtomicU64>,
}

pub(crate) struct Incoming {
    pub id: String,
    pub ip: IpAddr,
    pub peer: PeerRef,
    pub folder: PathBuf,
    pub files: HashMap<String, InFile>,
    pub accepted: bool,
    pub decide: Option<oneshot::Sender<Decision>>,
    pub cancel: CancellationToken,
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

pub(crate) struct Run {
    pub cancel: CancellationToken,
    pub client: reqwest::Client,
    pub port: u16,
    pub scheme: Scheme,
}

pub(crate) struct State {
    pub cfg: SendConfig,
    pub identity: Option<Identity>,
    pub status: Status,
    pub devices: HashMap<String, Device>,
    pub incoming: Option<Incoming>,
    pub transfers: HashMap<String, Transfer>,
    pub order: Vec<String>,
    pub pin_waiters: HashMap<String, oneshot::Sender<Option<String>>>,
    pub pin_failures: HashMap<IpAddr, (u32, Instant)>,
    pub history: Vec<HistoryEntry>,
    pub run: Option<Run>,
    /// Bumped whenever the scan should run again.
    pub scan_gen: u64,
    pub disc: crate::discovery::Disc,
}

pub(crate) struct Inner {
    pub events: broadcast::Sender<SendEvent>,
    pub st: Mutex<State>,
}

/// How long a request waits for the user before it's declined.
pub(crate) const DECIDE_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// Devices not heard from for this long leave the list.
const FORGET_AFTER: Duration = Duration::from_secs(75);
const HISTORY_FILE: &str = "history.json";
const HISTORY_MAX: usize = 100;

impl Inner {
    pub fn emit(&self, e: SendEvent) {
        let _ = self.events.send(e);
    }

    pub fn our_info(&self, announce: Option<bool>) -> DeviceInfo {
        let st = self.st.lock();
        our_info(&st, announce)
    }

    pub fn emit_status(&self) {
        let s = self.st.lock().status.clone();
        self.emit(SendEvent::Status(s));
    }

    pub fn emit_devices(&self) {
        let list = self.devices();
        self.emit(SendEvent::Devices(list));
    }

    pub fn devices(&self) -> Vec<Device> {
        let st = self.st.lock();
        let mut v: Vec<Device> = st.devices.values().cloned().collect();
        v.sort_by(|a, b| {
            b.favourite
                .cmp(&a.favourite)
                .then(a.alias.to_lowercase().cmp(&b.alias.to_lowercase()))
        });
        v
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
        let info = {
            let st = self.st.lock();
            st.transfers.get(id).map(Self::transfer_info)
        };
        if let Some(i) = info {
            self.emit(SendEvent::Transfer(i));
        }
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

    pub fn set_file_state(
        &self,
        transfer: &str,
        file: &str,
        state: FileState,
        path: Option<PathBuf>,
    ) {
        let mut st = self.st.lock();
        if let Some(t) = st.transfers.get_mut(transfer)
            && let Some(f) = t.info.files.iter_mut().find(|f| f.id == file)
        {
            f.state = state;
            if path.is_some() {
                f.path = path;
            }
        }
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
            worth.then_some(entry)
        };
        self.emit_transfer(id);
        if entry.is_some() {
            self.save_history();
            let h = self.st.lock().history.clone();
            self.emit(SendEvent::History(h));
        }
    }

    pub fn add_message_history(&self, peer: &PeerRef, text: &str, direction: Direction) {
        {
            let mut st = self.st.lock();
            st.history.insert(
                0,
                HistoryEntry {
                    id: uuid::Uuid::new_v4().to_string(),
                    direction,
                    device: peer.alias.clone(),
                    at: now_ms(),
                    names: Vec::new(),
                    file_count: 0,
                    total: text.len() as u64,
                    text: Some(text.chars().take(20_000).collect()),
                    folder: None,
                    paths: Vec::new(),
                    ok: true,
                },
            );
            st.history.truncate(HISTORY_MAX);
        }
        self.save_history();
        let h = self.st.lock().history.clone();
        self.emit(SendEvent::History(h));
    }

    fn history_path(&self) -> PathBuf {
        self.st.lock().cfg.data_dir.join("send").join(HISTORY_FILE)
    }

    pub fn save_history(&self) {
        let (path, list) = (self.history_path(), self.st.lock().history.clone());
        if let Ok(json) = serde_json::to_vec_pretty(&list) {
            let tmp = path.with_extension("json.tmp");
            if std::fs::write(&tmp, json).is_ok() {
                let _ = std::fs::rename(&tmp, &path);
            }
        }
    }

    pub fn running(&self) -> Option<(reqwest::Client, CancellationToken)> {
        let st = self.st.lock();
        st.run
            .as_ref()
            .map(|r| (r.client.clone(), r.cancel.clone()))
    }

    /// Updates speeds and reports moving transfers (4 times a second).
    pub fn tick(&self) {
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

pub(crate) fn our_info(st: &State, announce: Option<bool>) -> DeviceInfo {
    let (port, scheme) = st
        .run
        .as_ref()
        .map(|r| (r.port, r.scheme))
        .unwrap_or((st.cfg.port, Scheme::Https));
    DeviceInfo {
        alias: st.cfg.alias.clone(),
        version: PROTOCOL_VERSION.into(),
        device_model: Some(DEVICE_MODEL.into()),
        device_type: Some(DeviceType::Desktop),
        fingerprint: st
            .identity
            .as_ref()
            .map(|i| i.fingerprint.clone())
            .unwrap_or_default(),
        port: Some(port),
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
    let fingerprint = proven.unwrap_or_else(|| info.fingerprint.clone());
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
        model: info.device_model.clone().filter(|m| !m.trim().is_empty()),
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
}

impl Default for SendService {
    fn default() -> Self {
        Self::new()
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
            inner: Arc::new(Inner {
                events,
                st: Mutex::new(State {
                    cfg,
                    identity: None,
                    status,
                    devices: HashMap::new(),
                    incoming: None,
                    transfers: HashMap::new(),
                    order: Vec::new(),
                    pin_waiters: HashMap::new(),
                    pin_failures: HashMap::new(),
                    history: Vec::new(),
                    run: None,
                    scan_gen: 0,
                    disc: Default::default(),
                }),
            }),
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<SendEvent> {
        self.inner.events.subscribe()
    }

    pub fn is_running(&self) -> bool {
        self.inner.st.lock().run.is_some()
    }

    /// Starts listening and looking for devices. Starting again while running only applies `cfg`.
    pub async fn start(&self, mut cfg: SendConfig) -> Result<Status> {
        cfg.alias = names::clean_alias(&cfg.alias);
        if cfg.alias.is_empty() {
            cfg.alias = names::random_name().into();
        }
        if self.is_running() {
            self.set_config(cfg);
            return Ok(self.status());
        }
        let send_dir = cfg.data_dir.join("send");
        let identity = {
            let dir = send_dir.clone();
            tokio::task::spawn_blocking(move || Identity::load_or_create(&dir)).await??
        };
        let history: Vec<HistoryEntry> = std::fs::read(send_dir.join(HISTORY_FILE))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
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
                st.status.problem = Some("portBusy".into());
                st.status.detail = Some(format!("{e:#}"));
                drop(st);
                self.inner.emit_status();
                return Ok(self.status());
            }
        };
        let acceptor = crate::server::tls_acceptor(&identity)?;
        let client = crate::client::build(&identity)?;
        let cancel = CancellationToken::new();
        {
            let mut st = self.inner.st.lock();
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
            st.history = history;
            st.devices.clear();
            st.run = Some(Run {
                cancel: cancel.clone(),
                client,
                port,
                scheme: Scheme::Https,
            });
            st.cfg = cfg.clone();
        }
        let router = crate::server::router(self.inner.clone());
        tokio::spawn(crate::server::serve(
            listener,
            acceptor,
            router,
            cancel.clone(),
        ));
        {
            let inner = self.inner.clone();
            let cancel = cancel.clone();
            tokio::spawn(async move {
                let mut every = tokio::time::interval(Duration::from_millis(250));
                loop {
                    tokio::select! {
                        _ = cancel.cancelled() => break,
                        _ = every.tick() => inner.tick(),
                    }
                }
            });
        }
        if !cfg.loopback {
            tokio::spawn(crate::discovery::run(self.inner.clone(), cancel.clone()));
        }
        tracing::info!("Prism Send listening on port {port}");
        self.inner.emit_status();
        self.inner.emit_devices();
        let h = self.inner.st.lock().history.clone();
        self.inner.emit(SendEvent::History(h));
        Ok(self.status())
    }

    /// Stops listening; running transfers are cancelled.
    pub async fn stop(&self) {
        let (run, outgoing, incoming) = {
            let mut st = self.inner.st.lock();
            let run = st.run.take();
            let outgoing: Vec<(String, Option<(Device, String)>)> = st
                .transfers
                .iter()
                .filter(|(_, t)| !t.info.state.is_over())
                .map(|(id, t)| (id.clone(), t.remote.clone()))
                .collect();
            let incoming = st.incoming.take();
            for w in st.pin_waiters.drain() {
                let _ = w.1.send(None);
            }
            st.status.running = false;
            st.status.multicast = false;
            st.devices.clear();
            (run, outgoing, incoming)
        };
        let Some(run) = run else { return };
        if let Some(mut inc) = incoming {
            inc.cancel.cancel();
            if let Some(d) = inc.decide.take() {
                let _ = d.send(Decision::Decline);
            }
            remove_unfinished(&inc);
        }
        for (id, remote) in outgoing {
            if let Some((dev, session)) = remote {
                let _ = tokio::time::timeout(
                    Duration::from_secs(2),
                    crate::client::cancel(&run.client, &dev, Some(&session)),
                )
                .await;
            }
            {
                let st = self.inner.st.lock();
                if let Some(t) = st.transfers.get(&id) {
                    t.cancel.cancel();
                }
            }
            self.inner.finish(&id, TransferState::Cancelled, None);
        }
        run.cancel.cancel();
        self.inner.emit_status();
        self.inner.emit_devices();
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
        self.inner.st.lock().history.clear();
        self.inner.save_history();
        self.inner.emit(SendEvent::History(Vec::new()));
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
        let (remote, waiting_at, incoming) = {
            let mut st = self.inner.st.lock();
            let Some(t) = st.transfers.get(transfer_id) else {
                return;
            };
            if t.info.state.is_over() {
                return;
            }
            t.cancel.cancel();
            let remote = t.remote.clone();
            let waiting_at = if remote.is_none()
                && matches!(
                    t.info.state,
                    TransferState::Waiting | TransferState::NeedPin
                ) {
                t.target.clone()
            } else {
                None
            };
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
            (remote, waiting_at, incoming)
        };
        if let Some(inc) = incoming {
            inc.cancel.cancel();
            remove_unfinished(&inc);
        }
        if let Some((client, _)) = self.inner.running() {
            if let Some((dev, session)) = remote {
                let _ = tokio::time::timeout(
                    Duration::from_secs(3),
                    crate::client::cancel(&client, &dev, Some(&session)),
                )
                .await;
            } else if let Some(dev) = waiting_at {
                // Still asking: the other device closes its question.
                let _ = tokio::time::timeout(
                    Duration::from_secs(3),
                    crate::client::cancel(&client, &dev, None),
                )
                .await;
            }
        }
        self.inner
            .finish(transfer_id, TransferState::Cancelled, None);
    }

    /// The user's answer to a request: accept all (`files` = None), some, or decline.
    pub fn respond(&self, request_id: &str, accept: bool, files: Option<Vec<String>>) {
        let mut st = self.inner.st.lock();
        if let Some(inc) = st.incoming.as_mut().filter(|i| i.id == request_id)
            && let Some(tx) = inc.decide.take()
        {
            let _ = tx.send(if accept {
                Decision::Accept(files)
            } else {
                Decision::Decline
            });
        }
    }
}

/// Binds the usual port, or one of the next ten when another app has it.
async fn bind_port(ip: Ipv4Addr, port: u16) -> Result<(tokio::net::TcpListener, u16)> {
    let mut last = None;
    for p in port..port.saturating_add(11) {
        match tokio::net::TcpListener::bind(SocketAddr::from((ip, p))).await {
            Ok(l) => {
                let real = l.local_addr().map(|a| a.port()).unwrap_or(p);
                return Ok((l, real));
            }
            Err(e) => last = Some(e),
        }
    }
    Err(last
        .map(anyhow::Error::from)
        .unwrap_or_else(|| anyhow::anyhow!("no port")))
    .context("ports in use")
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
            name: f.rel.to_string_lossy().replace('\\', "/"),
            size: f.dto.size,
            file_type: f.dto.file_type.clone(),
        })
        .collect();
    files.sort_by_key(|f| f.name.to_lowercase());
    let total = files.iter().map(|f| f.size).sum();
    let count = files.len();
    files.truncate(500);
    IncomingRequest {
        id: inc.id.clone(),
        device: inc.peer.clone(),
        ip: inc.ip.to_string(),
        verified: false,
        files,
        file_count: count,
        total,
        folder: inc.folder.clone(),
        free_space: fsutil::free_space(&inc.folder),
        at: now_ms(),
    }
}

/// Deletes the unfinished pieces of an incoming session.
pub(crate) fn remove_unfinished(inc: &Incoming) {
    for f in inc.files.values() {
        if !f.done
            && let Some(p) = &f.final_path
        {
            let _ = std::fs::remove_file(fsutil::part_path(p));
        }
    }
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
