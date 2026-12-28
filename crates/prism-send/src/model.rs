//! What the app sees: devices, transfers, requests and messages, and the events that report them.

use crate::names::Preset;
use crate::net::Interface;
use crate::proto::DeviceType;
use serde::Serialize;
use std::path::PathBuf;

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

#[derive(Debug, Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteStatus {
    pub ethernet: Option<String>,
    pub network: Option<String>,
    pub incoming: bool,
    pub incoming_network: Option<String>,
}

/// Another device on the network.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    /// Its fingerprint, or `ip:port` for a device without one.
    pub id: String,
    pub alias: String,
    pub model: Option<String>,
    pub device_type: DeviceType,
    pub ip: String,
    pub port: u16,
    pub https: bool,
    pub fingerprint: String,
    /// The fingerprint was proven by its certificate (not only claimed).
    pub verified: bool,
    /// Another Prism: files can go over several connections.
    pub prism: bool,
    pub favourite: bool,
    /// Added by its address rather than found.
    pub manual: bool,
    pub last_seen: i64,
}

#[derive(Debug, Clone, Copy, Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Direction {
    In,
    Out,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum TransferState {
    /// Reading the files to send.
    Preparing,
    /// Asking the other device; it hasn't answered yet.
    Waiting,
    /// The other device wants a PIN.
    NeedPin,
    Sending,
    Done,
    /// Some files arrived, some didn't.
    Partial,
    Declined,
    Busy,
    Failed,
    Cancelled,
}

impl TransferState {
    pub fn is_over(self) -> bool {
        matches!(
            self,
            Self::Done
                | Self::Partial
                | Self::Declined
                | Self::Busy
                | Self::Failed
                | Self::Cancelled
        )
    }
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum FileState {
    Waiting,
    Moving,
    Done,
    Skipped,
    Failed,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FileProgress {
    pub id: String,
    pub name: String,
    pub size: u64,
    pub done: u64,
    pub state: FileState,
    /// Where a received file was saved.
    pub path: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PeerRef {
    pub id: String,
    pub alias: String,
    pub device_type: DeviceType,
    pub prism: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TransferInfo {
    /// The endpoint of this transfer, independent of later discovery updates.
    pub peer_ip: String,
    pub id: String,
    pub direction: Direction,
    pub device: PeerRef,
    pub state: TransferState,
    /// The first files (at most 300); `file_count` has them all.
    pub files: Vec<FileProgress>,
    pub file_count: usize,
    pub total: u64,
    pub done: u64,
    /// Bytes per second, smoothed.
    pub speed: u64,
    /// A code the app turns into words (see `problem` in the UI).
    pub error: Option<String>,
    pub started_at: i64,
    pub finished_at: Option<i64>,
    /// Over several connections at once (Prism to Prism).
    pub fast: bool,
    /// Received files: the folder they went to.
    pub folder: Option<PathBuf>,
    /// A sent text.
    pub text: Option<String>,
}

/// Someone wants to send files; the user accepts or declines.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct IncomingRequest {
    pub id: String,
    pub device: PeerRef,
    pub ip: String,
    pub verified: bool,
    pub files: Vec<IncomingFile>,
    pub file_count: usize,
    pub total: u64,
    pub folder: PathBuf,
    pub free_space: Option<u64>,
    pub at: i64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct IncomingFile {
    pub id: String,
    pub name: String,
    pub size: u64,
    pub file_type: String,
}

/// A text someone sent.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TextMessage {
    pub id: String,
    pub device: PeerRef,
    pub text: String,
    pub at: i64,
}

/// One line of the history (kept between sessions).
#[derive(Debug, Clone, Serialize, serde::Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub id: String,
    pub direction: Direction,
    pub device: String,
    pub at: i64,
    /// File names (the first few) or the text.
    pub names: Vec<String>,
    pub file_count: usize,
    pub total: u64,
    pub text: Option<String>,
    pub folder: Option<PathBuf>,
    pub paths: Vec<PathBuf>,
    pub ok: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub running: bool,
    pub alias: String,
    pub fingerprint: String,
    pub port: u16,
    pub https: bool,
    pub interfaces: Vec<Interface>,
    /// Hearing other devices' announcements works.
    pub multicast: bool,
    /// "noNetwork", "portBusy", "startFailed" (with `detail`).
    pub problem: Option<String>,
    pub detail: Option<String>,
    /// The usual port was taken by another app, so this one is used.
    pub other_port: bool,
    pub pin: bool,
    pub presets: Vec<Preset>,
    pub loopback: bool,
    /// Asking every address of the network right now.
    pub scanning: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(
    tag = "type",
    content = "payload",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum SendEvent {
    Status(Status),
    Devices(Vec<Device>),
    /// A new direction became reachable without changing the visible peer address.
    RouteChanged(String),
    Request(IncomingRequest),
    /// A request ended before the user answered ("cancelled", "timeout").
    RequestClosed {
        id: String,
        reason: String,
    },
    Message(TextMessage),
    Transfer(TransferInfo),
    /// A file arrived completely.
    Received {
        transfer_id: String,
        path: PathBuf,
        from: String,
    },
    /// Sending needs the other device's PIN.
    NeedPin {
        transfer_id: String,
        device: String,
        wrong: bool,
    },
    History(Vec<HistoryEntry>),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_read_as_the_window_expects() {
        let e = SendEvent::NeedPin {
            transfer_id: "t".into(),
            device: "Blue Beam".into(),
            wrong: true,
        };
        assert_eq!(
            serde_json::to_value(&e).unwrap(),
            serde_json::json!({"type": "needPin", "payload": {"transferId": "t", "device": "Blue Beam", "wrong": true}})
        );
        let e = SendEvent::RequestClosed {
            id: "r".into(),
            reason: "timeout".into(),
        };
        assert_eq!(serde_json::to_value(&e).unwrap()["type"], "requestClosed");
    }
}
