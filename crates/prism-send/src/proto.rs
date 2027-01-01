//! The wire format: the open LocalSend protocol, version 2 (https://github.com/localsend/protocol),
//! so phones and computers running a compatible app see Prism and can exchange files with it.
//! Prism adds one optional field (`prism`) that other apps ignore; two Prisms use it to split big
//! files over several connections.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::net::Ipv4Addr;

/// Default port, for both the HTTP(S) server and multicast discovery.
pub const DEFAULT_PORT: u16 = 53317;
/// Default multicast group (224.0.0.0/24: some Android devices reject other groups).
pub const MULTICAST_GROUP: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 167);
/// Protocol version announced (major.minor).
pub const PROTOCOL_VERSION: &str = "2.1";
/// Shown under the name on other devices.
pub const DEVICE_MODEL: &str = "Prism";
/// Version of Prism's own additions.
pub const PRISM_EXTENSION: u32 = 1;

pub const API: &str = "/api/localsend/v2";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum DeviceType {
    Mobile,
    #[default]
    Desktop,
    Web,
    Headless,
    Server,
    /// Anything newer: shown like a desktop.
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Scheme {
    Http,
    #[default]
    Https,
}

impl Scheme {
    pub fn as_str(self) -> &'static str {
        match self {
            Scheme::Http => "http",
            Scheme::Https => "https",
        }
    }
}

/// What Prism adds to the protocol's device info.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PrismCaps {
    /// Version of Prism's additions.
    pub version: u32,
    /// Accepts `POST /api/prism/v1/upload-part` (one file over several connections).
    #[serde(default)]
    pub parts: bool,
    /// Can receive Prism uploads on a cable session it initiates.
    #[serde(default)]
    pub duplex: bool,
}

/// A device as it introduces itself (multicast announcement, `/register`, `prepare-upload`'s `info`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DeviceInfo {
    pub alias: String,
    #[serde(default = "default_version")]
    pub version: String,
    #[serde(default)]
    pub device_model: Option<String>,
    #[serde(default)]
    pub device_type: Option<DeviceType>,
    /// SHA-256 of the HTTPS certificate (upper-case hex), or a random string over plain HTTP.
    #[serde(default)]
    pub fingerprint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol: Option<Scheme>,
    /// Whether the reverse "download" API is on (Prism doesn't offer it).
    #[serde(default)]
    pub download: bool,
    /// Multicast only: `true` asks everyone to answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub announce: Option<bool>,
    /// Multicast, protocol v1 name of `announce`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub announcement: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prism: Option<PrismCaps>,
}

fn default_version() -> String {
    "1.0".into()
}

impl DeviceInfo {
    /// Whether a multicast message asks for answers.
    pub fn wants_answer(&self) -> bool {
        self.announce.or(self.announcement).unwrap_or(false)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct FileMetadata {
    #[serde(default)]
    pub modified: Option<String>,
    #[serde(default)]
    pub accessed: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FileDto {
    pub id: String,
    /// May hold a relative path ("Folder/sub/file.txt") when a folder is sent.
    pub file_name: String,
    pub size: u64,
    /// A MIME type, or (older apps) one of image/video/pdf/text/apk/other.
    pub file_type: String,
    #[serde(default)]
    pub sha256: Option<String>,
    /// For a text message: the text itself.
    #[serde(default)]
    pub preview: Option<String>,
    #[serde(default)]
    pub metadata: Option<FileMetadata>,
}

impl FileDto {
    pub fn is_text(&self) -> bool {
        self.file_type == "text" || self.file_type.starts_with("text/")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PrepareUploadRequest {
    pub info: DeviceInfo,
    pub files: BTreeMap<String, FileDto>,
}

impl PrepareUploadRequest {
    /// A single text with its content in `preview`: shown as a message, no transfer needed.
    pub fn message(&self) -> Option<&str> {
        if self.files.len() != 1 {
            return None;
        }
        let f = self.files.values().next()?;
        let text = f.preview.as_deref()?;
        (f.is_text() && text.len() as u64 >= f.size).then_some(text)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PrepareUploadResponse {
    pub session_id: String,
    /// File id → token, for the files the receiver accepted.
    pub files: BTreeMap<String, String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_an_announcement_from_another_app() {
        let raw = r#"{"alias":"Nice Orange","version":"2.0","deviceModel":"Samsung","deviceType":"mobile",
            "fingerprint":"abc","port":53317,"protocol":"https","download":true,"announce":true}"#;
        let d: DeviceInfo = serde_json::from_str(raw).unwrap();
        assert_eq!(d.alias, "Nice Orange");
        assert_eq!(d.device_type, Some(DeviceType::Mobile));
        assert_eq!(d.protocol, Some(Scheme::Https));
        assert!(d.wants_answer());
        assert!(d.prism.is_none());
    }

    #[test]
    fn tolerates_old_and_unknown_values() {
        let raw = r#"{"alias":"Old","fingerprint":"x","deviceType":"fridge","announcement":true,"extra":1}"#;
        let d: DeviceInfo = serde_json::from_str(raw).unwrap();
        assert_eq!(d.device_type, Some(DeviceType::Other));
        assert_eq!(d.version, "1.0");
        assert!(d.wants_answer());
        let nulls = r#"{"alias":"N","version":"2.0","deviceModel":null,"deviceType":null,"fingerprint":"f"}"#;
        let d: DeviceInfo = serde_json::from_str(nulls).unwrap();
        assert_eq!(d.device_type, None);
    }

    #[test]
    fn a_single_text_with_its_preview_is_a_message() {
        let mut files = BTreeMap::new();
        files.insert(
            "1".into(),
            FileDto {
                id: "1".into(),
                file_name: "a.txt".into(),
                size: 5,
                file_type: "text/plain".into(),
                sha256: None,
                preview: Some("hello".into()),
                metadata: None,
            },
        );
        let info: DeviceInfo = serde_json::from_str(r#"{"alias":"A","fingerprint":"f"}"#).unwrap();
        let mut req = PrepareUploadRequest { info, files };
        assert_eq!(req.message(), Some("hello"));
        // A shortened preview of a longer text is a file, not a message.
        req.files.get_mut("1").unwrap().size = 50;
        assert_eq!(req.message(), None);
    }

    #[test]
    fn writes_nulls_the_other_apps_expect() {
        let f = FileDto {
            id: "i".into(),
            file_name: "n".into(),
            size: 1,
            file_type: "application/octet-stream".into(),
            sha256: None,
            preview: None,
            metadata: None,
        };
        let v = serde_json::to_value(&f).unwrap();
        assert!(v.get("sha256").unwrap().is_null());
        assert_eq!(v["fileName"], "n");
        assert_eq!(v["fileType"], "application/octet-stream");
    }
}
