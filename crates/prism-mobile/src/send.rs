//! Prism Send on a phone: runs while its screen is open or something is being sent.

use crate::types::*;
use crate::{Event, Prism, error_of, fail};
use prism_core::manager::Core;
use prism_core::settings::SendFavourite;
use prism_send as ps;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum DeviceKind {
    Phone,
    Computer,
    Other,
}

impl From<ps::proto::DeviceType> for DeviceKind {
    fn from(d: ps::proto::DeviceType) -> Self {
        use ps::proto::DeviceType as D;
        match d {
            D::Mobile => Self::Phone,
            D::Desktop => Self::Computer,
            _ => Self::Other,
        }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub model: Option<String>,
    pub kind: DeviceKind,
    pub address: String,
    pub prism: bool,
    pub favourite: bool,
    pub manual: bool,
}

impl From<ps::Device> for Device {
    fn from(d: ps::Device) -> Self {
        Self {
            address: if d.port == ps::proto::DEFAULT_PORT {
                d.ip
            } else {
                format!("{}:{}", d.ip, d.port)
            },
            id: d.id,
            name: d.alias,
            model: d.model,
            kind: d.device_type.into(),
            prism: d.prism,
            favourite: d.favourite,
            manual: d.manual,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SendState {
    Preparing,
    Waiting,
    NeedPin,
    Sending,
    Done,
    Partial,
    Declined,
    Busy,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SendFile {
    pub name: String,
    pub size: u64,
    pub done: u64,
    pub path: Option<String>,
    pub icon: String,
    pub tint: String,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Transfer {
    pub id: String,
    pub incoming: bool,
    pub device: String,
    pub device_kind: DeviceKind,
    pub state: SendState,
    pub over: bool,
    /// The first ones; `file_count` has them all.
    pub files: Vec<SendFile>,
    pub file_count: u32,
    pub total: u64,
    pub done: u64,
    pub speed: u64,
    pub problem: Option<Text>,
    pub started_at: i64,
    pub text: Option<String>,
}

fn file(name: String, size: u64, done: u64, path: Option<PathBuf>) -> SendFile {
    let (icon, tint) = crate::texts::file_visual(&name, prism_core::model::ItemKind::Http, "other");
    SendFile {
        name,
        size,
        done,
        path: path.as_deref().map(path_text),
        icon: icon.into(),
        tint: tint.into(),
    }
}

impl From<ps::TransferInfo> for Transfer {
    fn from(t: ps::TransferInfo) -> Self {
        use ps::TransferState as S;
        Self {
            incoming: t.direction == ps::Direction::In,
            over: t.state.is_over(),
            state: match t.state {
                S::Preparing => SendState::Preparing,
                S::Waiting => SendState::Waiting,
                S::NeedPin => SendState::NeedPin,
                S::Sending => SendState::Sending,
                S::Done => SendState::Done,
                S::Partial => SendState::Partial,
                S::Declined => SendState::Declined,
                S::Busy => SendState::Busy,
                S::Failed => SendState::Failed,
                S::Cancelled => SendState::Cancelled,
            },
            problem: t.error.as_deref().map(|e| problem(e, &t.device.alias)),
            device: t.device.alias,
            device_kind: t.device.device_type.into(),
            files: t
                .files
                .into_iter()
                .map(|f| file(f.name, f.size, f.done, f.path))
                .collect(),
            file_count: t.file_count as u32,
            total: t.total,
            done: t.done,
            speed: t.speed,
            started_at: t.started_at,
            text: t.text,
            id: t.id,
        }
    }
}

/// Someone wants to send something. Nothing is saved before the user says yes.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SendRequest {
    pub id: String,
    pub device: String,
    pub device_kind: DeviceKind,
    pub address: String,
    /// A text, not files: `files` is empty and `total` is its length. What it says comes as
    /// [`SendUpdate::Message`] after a yes; until then it's neither shown nor kept.
    pub text: bool,
    /// The first 500; `file_count` has them all.
    pub files: Vec<SendFile>,
    /// The ids of all offered files, those of [`Self::files`] first and in their order.
    pub file_ids: Vec<String>,
    pub file_count: u32,
    pub total: u64,
    pub folder: String,
    pub fits: bool,
}

impl From<ps::IncomingRequest> for SendRequest {
    fn from(r: ps::IncomingRequest) -> Self {
        Self {
            id: r.id,
            device: r.device.alias,
            device_kind: r.device.device_type.into(),
            address: r.ip,
            text: r.text,
            file_ids: r.files.iter().map(|f| f.id.clone()).chain(r.more).collect(),
            files: r
                .files
                .into_iter()
                .map(|f| file(f.name, f.size, 0, None))
                .collect(),
            file_count: r.file_count as u32,
            total: r.total,
            folder: path_text(&r.folder),
            fits: r.free_space.is_none_or(|f| f > r.total),
        }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SendStatus {
    pub running: bool,
    pub name: String,
    /// This device's addresses, for typing them on the other one.
    pub addresses: Vec<String>,
    /// Looking through the network right now.
    pub scanning: bool,
    pub pin: bool,
    pub problem: Option<Text>,
}

impl From<ps::Status> for SendStatus {
    fn from(s: ps::Status) -> Self {
        Self {
            addresses: s
                .interfaces
                .iter()
                .map(|i| {
                    if s.port == ps::proto::DEFAULT_PORT {
                        i.ip.to_string()
                    } else {
                        format!("{}:{}", i.ip, s.port)
                    }
                })
                .collect(),
            running: s.running,
            name: s.alias,
            scanning: s.scanning,
            pin: s.pin,
            problem: s.problem.as_deref().map(|p| problem(p, "")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SendHistory {
    pub id: String,
    pub incoming: bool,
    pub device: String,
    pub at: i64,
    pub names: Vec<String>,
    pub file_count: u32,
    pub total: u64,
    pub text: Option<String>,
    pub paths: Vec<String>,
    pub ok: bool,
}

impl From<ps::HistoryEntry> for SendHistory {
    fn from(h: ps::HistoryEntry) -> Self {
        Self {
            id: h.id,
            incoming: h.direction == ps::Direction::In,
            device: h.device,
            at: h.at,
            names: h.names,
            file_count: h.file_count as u32,
            total: h.total,
            text: h.text,
            paths: h.paths.iter().map(|p| path_text(p)).collect(),
            ok: h.ok,
        }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SendSnapshot {
    pub status: SendStatus,
    pub devices: Vec<Device>,
    pub transfers: Vec<Transfer>,
    pub history: Vec<SendHistory>,
    pub request: Option<SendRequest>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum SendUpdate {
    /// Updates were missed (thousands of small files at once): this replaces everything.
    Snapshot {
        snapshot: SendSnapshot,
    },
    Status {
        status: SendStatus,
    },
    Devices {
        devices: Vec<Device>,
    },
    Request {
        request: SendRequest,
    },
    /// The other side gave up, nobody answered in time, or Prism Send stopped.
    RequestClosed {
        id: String,
    },
    /// The text of an accepted request (`id` is the request's). It's in the history too.
    Message {
        id: String,
        device: String,
        text: String,
    },
    Transfer {
        transfer: Transfer,
    },
    Received {
        path: String,
        device: String,
    },
    NeedPin {
        transfer: String,
        device: String,
        wrong: bool,
    },
    History {
        history: Vec<SendHistory>,
    },
}

/// Something to send.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum Sending {
    /// A file or a folder.
    Path {
        path: String,
    },
    Text {
        text: String,
    },
}

/// The core's codes as sentences (as `sendProblem` on the desktop).
fn problem(code: &str, device: &str) -> Text {
    let key = match code {
        "noNetwork" => "Connect to Wi-Fi first. Devices nearby then show up here.",
        "portBusy" => "Prism Send couldn’t start: another app is using its network port.",
        "startFailed" => "Prism Send couldn’t start. Try again in a moment.",
        "declined" => "{device} declined.",
        "busy" => "{device} is busy with another transfer. Try again in a moment.",
        "pinRequired" | "wrongPin" => "The PIN wasn’t right.",
        "tooManyRequests" => "Too many wrong PINs. Wait a minute, then try again.",
        "unreachable" => "{device} can’t be reached. Is it on the same network, with its app open?",
        "timeout" => "{device} didn’t answer in time.",
        "connectionLost" => "The connection to {device} broke off.",
        "identityChanged" => {
            "{device} isn’t the device it was before, so nothing was sent. Refresh the list and try again."
        }
        "otherDiskFull" => "{device} has no room left for the files.",
        "diskFull" => "There isn't enough space on this device.",
        "cannotSave" => "Couldn’t save the file in this folder.",
        "fileMissing" => "A file to send isn’t there any more.",
        "readFailed" => "A file to send couldn’t be read.",
        "tooManyFiles" => "Too many files at once: 50,000 at most.",
        "otherDeviceError" => "{device} stopped the transfer.",
        "cancelledByOther" => "{device} cancelled.",
        "someFailed" => "Some files didn’t arrive.",
        "notCompatible" => "{device} answered in a way Prism doesn’t understand.",
        "noDevice" => "That device isn’t in the list any more.",
        "notRunning" => "Prism Send isn’t running.",
        "nothingToSend" => "There’s nothing to send.",
        "badAddress" => "That isn’t an address. Type it like 192.168.1.20.",
        "itsMe" => "That’s this device.",
        "noFingerprint" => "This device can’t be remembered: it didn’t prove who it is.",
        _ => "Something went wrong.",
    };
    let t = Text::new(key);
    if key.contains("{device}") {
        let name = if device.is_empty() { "?" } else { device };
        t.arg("device", name)
    } else {
        t
    }
}

/// What solves a problem, and its codes.
const FIXES: [(Fix, &[&str]); 4] = [
    (Fix::NetworkSettings, &["noNetwork"]),
    (Fix::FreeSpace, &["diskFull"]),
    (Fix::ChooseFolder, &["cannotSave"]),
    (
        Fix::Retry,
        &[
            "portBusy",
            "startFailed",
            "busy",
            "unreachable",
            "timeout",
            "connectionLost",
            "identityChanged",
            "otherDeviceError",
            "readFailed",
        ],
    ),
];

fn fix_when(is: impl Fn(&str) -> bool) -> Fix {
    let known = FIXES.iter().find(|(_, codes)| codes.iter().any(|c| is(c)));
    known.map_or(Fix::None, |(fix, _)| *fix)
}

fn send_error(code: String) -> PrismError {
    PrismError::Failed {
        text: problem(&code, ""),
        fix: fix_when(|c| c == code),
        detail: Some(code),
    }
}

/// Changes of the favourites that aren't in the settings yet, in their order: the disk is written
/// on another thread.
#[derive(Default)]
pub(crate) struct Favourites {
    waiting: parking_lot::Mutex<Vec<(SendFavourite, bool)>>,
    writing: parking_lot::Mutex<()>,
}

impl Favourites {
    /// The favourites as the user wants them.
    fn of(&self, core: &Core) -> Vec<SendFavourite> {
        // In this order: a change leaves the waiting ones only when the settings have it.
        let waiting = self.waiting.lock().clone();
        let mut list = core.settings().send.favourites;
        for (f, on) in waiting {
            list.retain(|x| x.fingerprint != f.fingerprint);
            if on {
                list.push(f);
            }
        }
        list
    }

    /// Writes everything that waits; two changes at once don't lose each other.
    fn write(&self, core: &Core) -> anyhow::Result<()> {
        let _one = self.writing.lock();
        let count = self.waiting.lock().len();
        if count == 0 {
            return Ok(());
        }
        let list = self.of(core);
        let saved = core.update_settings(&serde_json::json!({"send": {"favourites": list}}));
        self.waiting.lock().drain(..count);
        saved.map(|_| ())
    }
}

/// The screen of Prism Send. Only while it is open, and a while after, the phone looks for others.
#[derive(Default)]
pub(crate) struct Screen {
    open: bool,
    /// Counts the changes: a wait that began before the last one is over.
    changes: u64,
}

/// For how long the phone goes on looking for devices after their screen was left.
const LOOK_ON: Duration = Duration::from_secs(120);

impl Prism {
    fn screen_changed(self: &Arc<Self>, open: bool, look_on: Duration) {
        let change = {
            let mut screen = self.send_screen.lock();
            screen.open = open;
            screen.changes += 1;
            if open {
                self.send.set_looking(true);
            }
            screen.changes
        };
        if open {
            return;
        }
        let me = Arc::downgrade(self);
        self.handle.spawn(async move {
            loop {
                tokio::time::sleep(look_on).await;
                let Some(me) = me.upgrade() else { return };
                let screen = me.send_screen.lock();
                if screen.changes != change {
                    return;
                }
                // After a transfer the same while again.
                if !me.send_is_busy() {
                    me.send.set_looking(false);
                    return;
                }
            }
        });
    }

    /// The app went to the background, or came back.
    pub(crate) fn look_for_devices_hidden(&self, hidden: bool) {
        let screen = self.send_screen.lock();
        if hidden {
            if !self.send_is_busy() {
                self.send.set_looking(false);
            }
        } else if screen.open {
            self.send.set_looking(true);
        }
    }

    fn send_is_busy(&self) -> bool {
        self.send.transfers().iter().any(|t| !t.state.is_over())
    }

    fn send_config(&self) -> ps::SendConfig {
        let s = self.core.settings();
        ps::SendConfig {
            alias: s.send.alias.clone(),
            // Tests stay on this computer.
            port: if cfg!(test) {
                0
            } else {
                ps::proto::DEFAULT_PORT
            },
            loopback: cfg!(test),
            data_dir: self.data_dir.clone(),
            folder: s.send.receive_dir(&s.downloads),
            pin: Some(s.send.pin.trim().to_string()).filter(|p| !p.is_empty()),
            // A phone always asks: a favourite only comes first in the list, and stays in it.
            favourites: s
                .send
                .favourites
                .iter()
                .map(|f| f.fingerprint.clone())
                .collect(),
            always_ask: true,
            fast: s.send.fast,
            device_model: Some(self.config.device_model.clone()).filter(|m| !m.is_empty()),
            device_type: ps::proto::DeviceType::Mobile,
            ask_before_text: true,
            calm: true,
            ..Default::default()
        }
    }

    pub(crate) fn apply_send_settings(&self) {
        if self.send.is_running() {
            self.send.set_config(self.send_config());
        }
    }

    pub(crate) fn start_send_events(self: &Arc<Self>) {
        // Half a film from the last time, when the system ended the app in the middle.
        let (send, config) = (self.send.clone(), self.send_config());
        tokio::spawn(async move { send.clean_up(&config.data_dir, &config.folder).await });
        // Not with the events: those of thousands of small files don't fit, and some are missed.
        let me = Arc::downgrade(self);
        self.send.on_received(move |path, from| {
            if let Some(me) = me.upgrade() {
                me.list_received(path, from);
            }
        });
        let mut rx = self.send.subscribe();
        let me = Arc::downgrade(self);
        tokio::spawn(async move {
            use tokio::sync::broadcast::error::RecvError;
            loop {
                let e = match rx.recv().await {
                    Ok(e) => Some(e),
                    Err(RecvError::Lagged(_)) => None,
                    Err(RecvError::Closed) => return,
                };
                let Some(me) = me.upgrade() else { return };
                // A broken event must not end all the later ones.
                let work = std::panic::AssertUnwindSafe(|| match e {
                    Some(e) => me.send_event(e),
                    None => me.send_missed(),
                });
                if std::panic::catch_unwind(work).is_err() {
                    tracing::error!("an event of Prism Send could not be passed to the app");
                }
            }
        });
    }

    /// The app is on the screen again; `frozen` = the system had stopped it meanwhile.
    pub(crate) async fn send_foreground(&self, frozen: bool) {
        self.send.wake(frozen);
    }

    /// Puts a received file into the list. The sender waits until it's there.
    fn list_received(&self, path: &Path, from: &str) {
        if !self.core.settings().send.add_to_list {
            return;
        }
        // The database may be busy for a moment.
        for wait in [200, 1000, 0] {
            match self.core.add_received_file(path, from) {
                Ok(_) => return,
                Err(e) => tracing::warn!("a received file isn't in the list yet: {e:#}"),
            }
            std::thread::sleep(Duration::from_millis(wait));
        }
        tracing::error!("a received file is in its folder, but not in the list");
    }

    fn send_missed(&self) {
        self.emit(Event::Send {
            update: SendUpdate::Snapshot {
                snapshot: self.send_snapshot(),
            },
        });
        self.update_activity();
    }

    fn send_event(&self, e: ps::SendEvent) {
        use ps::SendEvent as E;
        let update = match e {
            E::Status(s) => SendUpdate::Status { status: s.into() },
            E::Devices(d) => SendUpdate::Devices {
                devices: self.device_list(d),
            },
            E::Request(r) => SendUpdate::Request { request: r.into() },
            E::RequestClosed { id, .. } => SendUpdate::RequestClosed { id },
            E::Message(m) => SendUpdate::Message {
                id: m.id,
                device: m.device.alias,
                text: m.text,
            },
            E::Transfer(t) => {
                let over = t.state.is_over();
                if self.may_wait(&t.id, format!("{:?} {:?}", t.state, t.error)) {
                    return;
                }
                self.emit(Event::Send {
                    update: SendUpdate::Transfer { transfer: t.into() },
                });
                // From the first moment of a transfer the app must be kept alive.
                if over || !self.live.lock().activity.needs_background {
                    self.update_activity();
                }
                return;
            }
            E::Received { path, from, .. } => SendUpdate::Received {
                path: path_text(&path),
                device: from,
            },
            E::NeedPin {
                transfer_id,
                device,
                wrong,
            } => SendUpdate::NeedPin {
                transfer: transfer_id,
                device,
                wrong,
            },
            E::History(h) => SendUpdate::History {
                history: h.into_iter().map(Into::into).collect(),
            },
        };
        self.emit(Event::Send { update });
    }

    fn device_list(&self, list: Vec<ps::Device>) -> Vec<Device> {
        let favourites = self.favourites.of(&self.core);
        let mut out: Vec<Device> = list
            .into_iter()
            .map(|d| {
                let favourite =
                    d.verified && favourites.iter().any(|f| f.fingerprint == d.fingerprint);
                Device {
                    favourite,
                    ..d.into()
                }
            })
            .collect();
        out.sort_by_key(|d| (!d.favourite, d.name.to_lowercase()));
        out
    }
}

#[uniffi::export]
impl Prism {
    /// Starts looking for devices and listening. Called when the Devices screen opens.
    pub async fn send_start(self: Arc<Self>) -> Result<SendSnapshot, PrismError> {
        let me = self.clone();
        self.change(async move {
            if me.core.settings().send.alias.trim().is_empty() {
                let own = ps::names::clean_alias(&me.config.device_name);
                let name = if own.is_empty() {
                    ps::names::random_name().to_string()
                } else {
                    own
                };
                me.core
                    .update_settings(&serde_json::json!({"send": {"alias": name}}))
                    .map_err(error_of)?;
            }
            me.screen_changed(true, LOOK_ON);
            me.send.start(me.send_config()).await.map_err(error_of)?;
            me.send.wake(false);
            Ok(me.send_snapshot())
        })
        .await
    }

    /// The screen of Prism Send was opened (`true`, also done by [`Self::send_start`]) or left.
    /// Two minutes after it was left and the last transfer ended, the phone stops looking for
    /// others: it asks and announces nothing, it only listens, so that others still find it.
    /// Nothing else has to be done for that, and opening the screen again needs only this call.
    pub fn send_screen(self: Arc<Self>, open: bool) {
        self.screen_changed(open, LOOK_ON);
    }

    /// Stops it; running transfers are cancelled.
    pub async fn send_stop(self: Arc<Self>) {
        let me = self.clone();
        let _ = self
            .change(async move {
                me.send.stop().await;
                Ok(())
            })
            .await;
    }

    pub fn send_snapshot(&self) -> SendSnapshot {
        SendSnapshot {
            status: self.send.status().into(),
            devices: self.device_list(self.send.devices()),
            transfers: self.send.transfers().into_iter().map(Into::into).collect(),
            history: self.send.history().into_iter().map(Into::into).collect(),
            request: self.send.pending_request().map(Into::into),
        }
    }

    /// Looks through the network again.
    pub fn send_refresh(&self) {
        let _in = self.enter();
        self.send.refresh();
    }

    /// A device the phone's own search found (iOS: Bonjour), or typed or scanned by the user.
    pub async fn send_add_device(self: Arc<Self>, address: String) -> Result<Device, PrismError> {
        let me = self.clone();
        self.run(async move {
            me.send
                .add_device(address.trim())
                .await
                .map(Into::into)
                .map_err(send_error)
        })
        .await
    }

    pub fn send_forget_device(&self, id: String) {
        self.send.remove_device(&id);
    }

    /// A favourite is first in the list. It still has to be accepted every time.
    pub fn send_set_favourite(self: Arc<Self>, id: String, on: bool) -> Result<(), PrismError> {
        let device = self
            .send
            .devices()
            .into_iter()
            .find(|d| d.id == id)
            .ok_or_else(|| send_error("noDevice".into()))?;
        if on && (!device.verified || device.fingerprint.is_empty()) {
            return Err(send_error("noFingerprint".into()));
        }
        let change = SendFavourite {
            fingerprint: device.fingerprint,
            alias: device.alias,
        };
        self.favourites.waiting.lock().push((change, on));
        // The screen doesn't wait for the disk; what it shows comes as an event.
        let me = self.clone();
        self.handle.spawn_blocking(move || {
            if let Err(e) = me.favourites.write(&me.core) {
                // They count in this run; the next look at the settings writes them again.
                tracing::error!("the favourites aren't saved yet: {e:#}");
                me.unsaved.store(true, Ordering::Relaxed);
            }
            me.emit(Event::Send {
                update: SendUpdate::Devices {
                    devices: me.device_list(me.send.devices()),
                },
            });
        });
        Ok(())
    }

    /// What solves a [`Transfer::problem`] or [`SendStatus::problem`]: the button next to it.
    pub fn send_fix(&self, problem: Text) -> Fix {
        fix_when(|code| self::problem(code, "").key == problem.key)
    }

    /// Sends to each of the devices; the transfers' ids.
    pub fn send_items(
        &self,
        devices: Vec<String>,
        items: Vec<Sending>,
    ) -> Result<Vec<String>, PrismError> {
        let _in = self.enter();
        let items = items
            .into_iter()
            .map(|i| match i {
                Sending::Path { path } => ps::SendItem::Path(PathBuf::from(path)),
                Sending::Text { text } => ps::SendItem::Text(text),
            })
            .collect();
        let ids = self.send.send(&devices, items).map_err(send_error)?;
        self.update_activity();
        Ok(ids)
    }

    /// The PIN the other device asks for; `None` gives up.
    pub fn send_pin(&self, transfer: String, pin: Option<String>) {
        self.send.provide_pin(&transfer, pin);
    }

    pub async fn send_cancel(self: Arc<Self>, transfer: String) {
        let me = self.clone();
        let _ = self
            .change(async move {
                me.send.cancel(&transfer).await;
                Ok(())
            })
            .await;
    }

    /// The user's answer to [`SendUpdate::Request`]. `skip`: the ids from
    /// [`SendRequest::file_ids`] the user doesn't want; everything else comes.
    pub fn send_answer(&self, id: String, accept: bool, skip: Vec<String>) {
        self.send.answer(&id, accept, skip);
    }

    pub fn send_clear_history(&self) {
        let send = self.send.clone();
        // The screen doesn't wait for the disk; the empty list comes as an event.
        self.handle.spawn_blocking(move || send.clear_history());
    }

    /// What the QR code on this screen says: the other phone's camera or Prism reads it.
    pub fn send_link(&self) -> Option<String> {
        let s = self.send_snapshot().status;
        let a = s.addresses.first()?;
        Some(format!("prism://send/{a}"))
    }

    /// The address in a scanned QR code.
    pub fn send_address_of(&self, scanned: String) -> Result<String, PrismError> {
        let a = scanned
            .trim()
            .strip_prefix("prism://send/")
            .unwrap_or(scanned.trim())
            .to_string();
        let host = a.split(':').next().unwrap_or("");
        if host.parse::<std::net::Ipv4Addr>().is_ok() {
            Ok(a)
        } else {
            Err(fail("This code isn't from Prism Send.", Fix::None))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Hook = Box<dyn Fn(&Event) + Send + Sync>;

    struct Screen {
        seen: parking_lot::Mutex<Vec<Event>>,
        hook: Hook,
    }

    impl crate::Listener for Screen {
        fn on_event(&self, event: Event) {
            (self.hook)(&event);
            self.seen.lock().push(event);
        }
    }

    impl Screen {
        async fn wait<T>(&self, what: &str, f: impl Fn(&Event) -> Option<T>) -> T {
            let until = std::time::Instant::now() + Duration::from_secs(60);
            loop {
                if let Some(v) = self.seen.lock().iter().find_map(&f) {
                    return v;
                }
                assert!(std::time::Instant::now() < until, "no {what}");
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
        async fn request(&self) -> SendRequest {
            self.wait("request", |e| match e {
                Event::Send {
                    update: SendUpdate::Request { request },
                } => Some(request.clone()),
                _ => None,
            })
            .await
        }
    }

    struct Phone {
        prism: Arc<Prism>,
        screen: Arc<Screen>,
        dir: tempfile::TempDir,
    }

    fn phone(hook: Hook) -> Phone {
        phone_with(tempfile::tempdir().unwrap(), hook)
    }

    fn phone_with(dir: tempfile::TempDir, hook: Hook) -> Phone {
        let p = |n: &str| path_text(&dir.path().join(n));
        let screen = Arc::new(Screen {
            seen: Default::default(),
            hook,
        });
        let prism = crate::start_prism(
            crate::StartConfig {
                data_dir: p("data"),
                cache_dir: p("cache"),
                download_dir: p("Prism"),
                tools_dir: String::new(),
                os: crate::Os::Any,
                os_version: "test".into(),
                device_model: "Test".into(),
                device_name: "Phone".into(),
                tablet: false,
                app_version: "0.0.0".into(),
                locale: "en-US".into(),
                app_build: String::new(),
            },
            screen.clone(),
        )
        .unwrap();
        // Nothing from the internet in a test.
        prism.set_connection(crate::Connection {
            online: false,
            ..Default::default()
        });
        Phone { prism, screen, dir }
    }

    impl Phone {
        /// Another Prism that has this phone in its list.
        async fn other(&self) -> (ps::SendService, String) {
            self.prism.clone().send_start().await.unwrap();
            let other = ps::SendService::new();
            let dir = self.dir.path().join("other");
            other
                .start(ps::SendConfig {
                    alias: "Blue Beam".into(),
                    port: 0,
                    data_dir: dir.clone(),
                    folder: dir,
                    loopback: true,
                    ..Default::default()
                })
                .await
                .unwrap();
            let port = self.prism.send.status().port;
            let d = other.add_device(&format!("127.0.0.1:{port}")).await;
            (other, d.unwrap().id)
        }
    }

    fn block<T>(f: impl Future<Output = T>) -> T {
        tokio::runtime::Runtime::new().unwrap().block_on(f)
    }

    /// The app was ended in the middle of a film: its half goes when the app opens, also when
    /// Prism Send itself isn't.
    #[test]
    fn half_a_film_goes_when_the_app_opens() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("Prism").join("Prism Send");
        let half = folder.join("film.mp4.prismpart");
        let list = dir.path().join("data").join("send").join("unfinished.txt");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::create_dir_all(list.parent().unwrap()).unwrap();
        std::fs::write(&half, "x").unwrap();
        let line = serde_json::to_string(&(&folder, "film.mp4.prismpart")).unwrap();
        std::fs::write(&list, line + "\n").unwrap();
        let a = phone_with(dir, Box::new(|_| {}));
        let until = std::time::Instant::now() + Duration::from_secs(30);
        while half.exists() || list.exists() {
            assert!(std::time::Instant::now() < until, "it's still there");
            std::thread::sleep(Duration::from_millis(20));
        }
        a.prism.shutdown();
    }

    /// The app is kept alive from the first moment of an incoming transfer, not only at its end.
    #[test]
    fn receiving_keeps_the_app_alive() {
        let a = phone(Box::new(|_| {}));
        block(async {
            a.prism.clone().send_start().await.unwrap();
            let c = reqwest::Client::builder()
                .danger_accept_invalid_certs(true)
                .no_proxy()
                .build()
                .unwrap();
            let url = |p: &str| {
                let port = a.prism.send.status().port;
                format!("https://127.0.0.1:{port}/api/localsend/v2/{p}")
            };
            let offer = serde_json::json!({
                "info": {"alias": "Other", "fingerprint": "X", "protocol": "http"},
                "files": {"f": {"id": "f", "fileName": "a.bin", "size": 2, "fileType": "other"}}
            });
            let post = tokio::spawn(c.post(url("prepare-upload")).json(&offer).send());
            let r = a.screen.request().await;
            assert_eq!(
                (r.file_ids.as_slice(), r.text),
                (&["f".to_string()][..], false)
            );
            assert!(!a.prism.snapshot().activity.needs_background);
            a.prism.send_answer(r.id, true, Vec::new());
            let p: serde_json::Value = post.await.unwrap().unwrap().json().await.unwrap();
            // Nothing arrived yet, but it may any moment.
            let kept = |e: &Event| match e {
                Event::Activity { activity } => activity.needs_background.then_some(()),
                _ => None,
            };
            a.screen.wait("sign of work", kept).await;
            let q = [
                ("sessionId", p["sessionId"].as_str().unwrap()),
                ("fileId", "f"),
                ("token", p["files"]["f"].as_str().unwrap()),
            ];
            let sent = c.post(url("upload")).query(&q).body("ok").send().await;
            assert_eq!(sent.unwrap().status(), 200);
            let until = std::time::Instant::now() + Duration::from_secs(20);
            while a.prism.snapshot().activity.needs_background {
                assert!(std::time::Instant::now() < until, "kept alive for nothing");
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            assert_eq!(a.prism.snapshot().items[0].file_name, "a.bin");
        });
        a.prism.shutdown();
    }

    /// The screen stands still while more files come than events fit: they are all in the list,
    /// and the screen then gets everything anew.
    #[test]
    fn a_slow_screen_misses_no_file() {
        const N: usize = 1_100;
        let go = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let g = go.clone();
        let a = phone(Box::new(move |e| {
            let received = matches!(
                e,
                Event::Send {
                    update: SendUpdate::Received { .. }
                }
            );
            while received && !g.load(std::sync::atomic::Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(10));
            }
        }));
        let src = a.dir.path().join("Many");
        std::fs::create_dir_all(&src).unwrap();
        for n in 0..N {
            std::fs::write(src.join(format!("{n}.txt")), "x").unwrap();
        }
        block(async {
            let (other, to) = a.other().await;
            let sent = other.send(&[to], vec![ps::SendItem::Path(src)]).unwrap();
            let r = a.screen.request().await;
            assert_eq!((r.files.len(), r.file_ids.len()), (500, N));
            a.prism
                .send_answer(r.id, true, vec![r.file_ids[N - 1].clone()]);
            let until = std::time::Instant::now() + Duration::from_secs(120);
            while !other
                .transfers()
                .iter()
                .any(|t| t.id == sent[0] && t.state == ps::TransferState::Done)
            {
                assert!(std::time::Instant::now() < until, "{:?}", other.transfers());
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            assert_eq!(a.prism.snapshot().items.len(), N - 1);
            go.store(true, std::sync::atomic::Ordering::SeqCst);
            let over = |e: &Event| match e {
                Event::Send {
                    update: SendUpdate::Snapshot { snapshot },
                } => Some(snapshot.transfers[0].over),
                _ => None,
            };
            assert!(a.screen.wait("snapshot", over).await);
            other.stop().await;
        });
        a.prism.shutdown();
    }

    /// The phone looks for others while the screen for it is open, and a while after. In the
    /// background it stops at once.
    #[test]
    fn it_looks_for_others_only_on_their_screen() {
        let dir = tempfile::tempdir().unwrap();
        let prism = crate::started(dir.path());
        let looks = || prism.send.is_looking();
        let ms = Duration::from_millis;
        prism.clone().send_screen(true);
        assert!(looks());
        prism.screen_changed(false, ms(300));
        assert!(looks(), "a while longer");
        std::thread::sleep(ms(600));
        assert!(!looks());
        // Opened again before the while is over.
        prism.screen_changed(true, ms(0));
        prism.screen_changed(false, ms(300));
        prism.screen_changed(true, ms(0));
        std::thread::sleep(ms(600));
        assert!(looks());
        prism.look_for_devices_hidden(true);
        assert!(!looks());
        prism.look_for_devices_hidden(false);
        assert!(looks(), "its screen is still open");
        prism.screen_changed(false, ms(300));
        prism.look_for_devices_hidden(true);
        prism.look_for_devices_hidden(false);
        assert!(!looks(), "another screen is open");
        prism.shutdown();
    }

    #[test]
    fn a_text_is_a_question() {
        let a = phone(Box::new(|_| {}));
        block(async {
            let (other, to) = a.other().await;
            let text = vec![ps::SendItem::Text("https://example.com".into())];
            other.send(&[to], text).unwrap();
            let r = a.screen.request().await;
            assert!(r.text && r.fits && r.files.is_empty());
            let s = a.prism.send_snapshot();
            assert!(s.history.is_empty() && s.request.is_some_and(|q| q.id == r.id));
            a.prism.send_answer(r.id.clone(), true, Vec::new());
            let shown = |e: &Event| match e {
                Event::Send {
                    update: SendUpdate::Message { id, text, .. },
                } => Some((id.clone(), text.clone())),
                _ => None,
            };
            let m = a.screen.wait("text", shown).await;
            assert_eq!(m, (r.id, "https://example.com".into()));
            assert_eq!(a.prism.send_snapshot().history.len(), 1);
            a.screen.seen.lock().clear();
            a.prism.send_clear_history();
            let empty = |e: &Event| match e {
                Event::Send {
                    update: SendUpdate::History { history },
                } => history.is_empty().then_some(()),
                _ => None,
            };
            a.screen.wait("empty history", empty).await;
            assert!(a.prism.send_snapshot().history.is_empty());
            other.stop().await;
        });
        a.prism.shutdown();
    }

    #[test]
    fn problems_name_the_device() {
        let t = problem("declined", "Blue Beam");
        assert_eq!(t.args["device"], "Blue Beam");
        assert!(problem("diskFull", "Blue Beam").args.is_empty());
        assert_eq!(problem("whatever", "").key, "Something went wrong.");
    }

    #[test]
    fn problems_are_translated() {
        let catalogs = crate::schema::tests::catalogs();
        for code in [
            "noNetwork",
            "portBusy",
            "startFailed",
            "cannotSave",
            "declined",
            "busy",
            "tooManyRequests",
            "unreachable",
            "timeout",
            "connectionLost",
            "identityChanged",
            "otherDiskFull",
            "diskFull",
            "fileMissing",
            "readFailed",
            "tooManyFiles",
            "otherDeviceError",
            "cancelledByOther",
            "someFailed",
            "notCompatible",
            "noDevice",
            "notRunning",
            "nothingToSend",
            "badAddress",
            "itsMe",
            "noFingerprint",
        ] {
            let key = problem(code, "").key;
            assert_ne!(key, "Something went wrong.", "{code}");
            for (language, texts) in &catalogs {
                assert!(texts.get(&key).is_some(), "{language}: {code}: {key}");
            }
        }
    }

    #[test]
    fn problems_have_a_button() {
        let a = phone(Box::new(|_| {}));
        let fix = |code: &str| a.prism.send_fix(problem(code, "Blue Beam"));
        assert_eq!(fix("cannotSave"), Fix::ChooseFolder);
        assert_eq!(fix("connectionLost"), Fix::Retry);
        assert_eq!(fix("declined"), Fix::None);
        a.prism.shutdown();
    }

    /// The disk is slow, the finger isn't: nothing waits, nothing is lost, the last one counts.
    #[test]
    fn quick_changes_of_favourites_all_count() {
        const N: usize = 24;
        let a = phone(Box::new(|_| {}));
        block(async {
            a.prism.clone().send_start().await.unwrap();
            let port = a.prism.send.status().port;
            let mut others = Vec::new();
            for n in 0..N {
                let other = ps::SendService::new();
                let dir = a.dir.path().join(format!("other {n}"));
                let config = ps::SendConfig {
                    alias: format!("Beam {n}"),
                    port: 0,
                    data_dir: dir.clone(),
                    folder: dir,
                    loopback: true,
                    ..Default::default()
                };
                other.start(config).await.unwrap();
                let phone = format!("127.0.0.1:{port}");
                while other.add_device(&phone).await.is_err() {}
                others.push(other);
            }
            let ids: Vec<String> = others.iter().map(|o| o.status().fingerprint).collect();
            // Somebody writes the settings all the time, so the disk is busy.
            let core = a.prism.core.clone();
            let busy = std::thread::spawn(move || {
                for n in 0..200 {
                    core.update_settings(&serde_json::json!({"send": {"pin": n.to_string()}}))
                        .unwrap();
                }
            });
            std::thread::scope(|s| {
                for id in &ids {
                    let prism = &a.prism;
                    s.spawn(move || {
                        for on in [true, false, true] {
                            prism.clone().send_set_favourite(id.clone(), on).unwrap();
                        }
                    });
                }
            });
            // Also the moment after, when nothing is written yet.
            let shown = a.prism.send_snapshot().devices;
            assert_eq!(shown.iter().filter(|d| d.favourite).count(), N);
            a.prism
                .clone()
                .send_set_favourite(ids[0].clone(), false)
                .unwrap();
            busy.join().unwrap();
            let until = std::time::Instant::now() + Duration::from_secs(30);
            while !a.prism.favourites.waiting.lock().is_empty() {
                assert!(std::time::Instant::now() < until);
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            let mut saved = a.prism.core.settings().send.favourites;
            saved.sort_by(|a, b| a.fingerprint.cmp(&b.fingerprint));
            let mut expected = ids[1..].to_vec();
            expected.sort();
            let saved: Vec<String> = saved.into_iter().map(|f| f.fingerprint).collect();
            assert_eq!(saved, expected);
            let error = a.prism.clone().send_set_favourite("nobody".into(), true);
            assert!(error.is_err());
            for o in others {
                o.stop().await;
            }
        });
        a.prism.shutdown();
    }

    /// Pressing the star doesn't wait for the disk.
    #[test]
    fn a_favourite_is_not_written_on_the_screens_thread() {
        let a = phone(Box::new(|_| {}));
        block(async {
            let (other, _) = a.other().await;
            let id = other.status().fingerprint;
            let writing = a.prism.favourites.writing.lock();
            a.prism
                .clone()
                .send_set_favourite(id.clone(), true)
                .unwrap();
            assert!(a.prism.core.settings().send.favourites.is_empty());
            assert!(a.prism.send_snapshot().devices[0].favourite);
            a.screen.seen.lock().clear();
            drop(writing);
            let star = |e: &Event| match e {
                Event::Send {
                    update: SendUpdate::Devices { devices },
                } => devices[0].favourite.then_some(()),
                _ => None,
            };
            a.screen.wait("the star", star).await;
            assert_eq!(a.prism.core.settings().send.favourites[0].fingerprint, id);
            // It stays in a full list, and its files still ask.
            assert_eq!(a.prism.send_config().favourites, [id]);
            assert!(a.prism.send_config().always_ask);
            other.stop().await;
        });
        a.prism.shutdown();
    }
}
