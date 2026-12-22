//! Native messaging host registration for every supported browser.
//!
//! Reused by the app core ("repair browser integration") — keep the API small:
//! [`register`], [`unregister`], [`status`]. All functions are idempotent and
//! fast (files/registry values are only written when they differ), so the app
//! can call [`register`] on every start to self-heal.
//!
//! Where things go:
//!
//! * **Windows** — two manifest files in `<data dir>/native-messaging/`
//!   (`dev.prism.host.chromium.json` with `allowed_origins`,
//!   `dev.prism.host.firefox.json` with `allowed_extensions`), and per-user
//!   registry keys `HKCU\Software\<vendor>\NativeMessagingHosts\dev.prism.host`
//!   whose default value is the manifest path:
//!   Chrome/Brave/Vivaldi/Opera → `Google\Chrome`, Chromium and Chrome for Testing →
//!   `Chromium`, Edge → `Microsoft\Edge`, Firefox → `Mozilla`.
//! * **Linux** — `dev.prism.host.json` in each browser's `NativeMessagingHosts`
//!   dir under `$XDG_CONFIG_HOME` (default `~/.config`), Firefox in
//!   `~/.mozilla/native-messaging-hosts`, Waterfox in `~/.waterfox/native-messaging-hosts`
//!   (and Firefox's). Flatpak browsers are detected and
//!   reported as unsupported.
//! * **macOS** — `~/Library/Application Support/<browser>/NativeMessagingHosts`,
//!   Firefox in `~/Library/Application Support/Mozilla/NativeMessagingHosts`.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use crate::{CHROME_EXTENSION_ID, HOST_DESCRIPTION, HOST_NAME, paths};

/// Brave and Brave Origin channel directory names under `BraveSoftware/`.
const BRAVE_CHANNELS: &[&str] = &[
    "Brave-Browser",
    "Brave-Browser-Beta",
    "Brave-Browser-Dev",
    "Brave-Browser-Nightly",
    "Brave-Origin",
    "Brave-Origin-Beta",
    "Brave-Origin-Dev",
    "Brave-Origin-Nightly",
];

/// A browser (family member) we can register the host for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Browser {
    Chrome,
    ChromeForTesting,
    Chromium,
    Edge,
    Brave,
    Vivaldi,
    Opera,
    /// Helium (imput), Chromium-based.
    Helium,
    /// Thorium (Alex313031), Chromium-based, in its own "Thorium" folders (#219).
    Thorium,
    Firefox,
    /// Zen Browser, Firefox-based: Firefox's extension and Firefox's native messaging locations.
    Zen,
    /// Waterfox, Firefox-based: Firefox's extension, its own profile dir, and its own native
    /// messaging dir (`~/.waterfox/native-messaging-hosts` on Linux) next to Firefox's.
    Waterfox,
}

impl Browser {
    pub const ALL: [Browser; 12] = [
        Browser::Chrome,
        Browser::Edge,
        Browser::Brave,
        Browser::Vivaldi,
        Browser::Opera,
        Browser::Helium,
        Browser::Thorium,
        Browser::Chromium,
        Browser::ChromeForTesting,
        Browser::Firefox,
        Browser::Zen,
        Browser::Waterfox,
    ];

    /// Stable lowercase id (`chrome`, `chrome-for-testing`, ...).
    pub fn id(self) -> &'static str {
        match self {
            Browser::Chrome => "chrome",
            Browser::ChromeForTesting => "chrome-for-testing",
            Browser::Chromium => "chromium",
            Browser::Edge => "edge",
            Browser::Brave => "brave",
            Browser::Vivaldi => "vivaldi",
            Browser::Opera => "opera",
            Browser::Helium => "helium",
            Browser::Thorium => "thorium",
            Browser::Firefox => "firefox",
            Browser::Zen => "zen",
            Browser::Waterfox => "waterfox",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Browser::Chrome => "Google Chrome",
            Browser::ChromeForTesting => "Chrome for Testing",
            Browser::Chromium => "Chromium",
            Browser::Edge => "Microsoft Edge",
            Browser::Brave => "Brave",
            Browser::Vivaldi => "Vivaldi",
            Browser::Opera => "Opera",
            Browser::Helium => "Helium",
            Browser::Thorium => "Thorium",
            Browser::Firefox => "Mozilla Firefox",
            Browser::Zen => "Zen Browser",
            Browser::Waterfox => "Waterfox",
        }
    }

    /// Firefox-family: Firefox's manifest format and extension ID.
    pub fn is_firefox(self) -> bool {
        matches!(self, Browser::Firefox | Browser::Zen | Browser::Waterfox)
    }
}

impl fmt::Display for Browser {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

impl FromStr for Browser {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let s = s.trim().to_ascii_lowercase();
        Ok(match s.as_str() {
            "chrome" | "google-chrome" => Browser::Chrome,
            "chrome-for-testing" | "cft" => Browser::ChromeForTesting,
            "chromium" => Browser::Chromium,
            "edge" | "msedge" | "microsoft-edge" => Browser::Edge,
            "brave" => Browser::Brave,
            "vivaldi" => Browser::Vivaldi,
            "opera" => Browser::Opera,
            "helium" => Browser::Helium,
            "thorium" => Browser::Thorium,
            "firefox" | "mozilla" => Browser::Firefox,
            "zen" | "zen-browser" => Browser::Zen,
            "waterfox" | "waterfox-g" => Browser::Waterfox,
            _ => return Err(format!("unknown browser: {s}")),
        })
    }
}

/// Where registration reads/writes. `Default` = the real per-user locations.
#[derive(Debug, Clone, Default)]
pub struct Locations {
    /// Windows: directory for the manifest files (default `<data dir>/native-messaging`).
    pub manifest_dir: Option<PathBuf>,
    /// Testing: replaces the home directory used for Linux/macOS browser dirs.
    pub home: Option<PathBuf>,
    /// Testing (Windows): replaces `Software` as the HKCU root of all keys,
    /// e.g. `Software\PrismTest`, so tests never touch real browser keys.
    pub registry_root: Option<String>,
}

/// Options for [`register`].
#[derive(Debug, Clone)]
pub struct RegisterOptions {
    /// Browsers to register; empty = all supported (see [`Browser::ALL`]).
    pub browsers: Vec<Browser>,
    /// Absolute path of the `prism-native-host` executable the manifest points to.
    pub host_path: PathBuf,
    /// Chromium extension IDs allowed to connect (default: [`CHROME_EXTENSION_ID`]).
    pub chrome_extension_ids: Vec<String>,
    /// Firefox extension IDs allowed to connect (default: [`crate::firefox_extension_ids`]).
    pub firefox_extension_ids: Vec<String>,
    pub locations: Locations,
}

impl RegisterOptions {
    /// All browsers, default extension IDs, real locations.
    pub fn new(host_path: impl Into<PathBuf>) -> Self {
        RegisterOptions {
            browsers: Vec::new(),
            host_path: host_path.into(),
            chrome_extension_ids: vec![CHROME_EXTENSION_ID.to_string()],
            firefox_extension_ids: crate::firefox_extension_ids(),
            locations: Locations::default(),
        }
    }
}

/// Sandboxed packaging format detected for a browser on Linux.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SandboxKind {
    Snap,
    Flatpak,
}

/// Per-browser registration state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserStatus {
    pub browser: Browser,
    pub name: String,
    /// The browser (its profile dir or native executable) was detected for this user.
    pub installed: bool,
    /// `false` for setups native messaging can't reach (e.g. Flatpak/Snap Chromium browsers).
    pub supported: bool,
    /// Sandboxed package kind (`snap` or `flatpak`) when detected on Linux.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<SandboxKind>,
    /// A valid `dev.prism.host` manifest is registered for this browser.
    pub registered: bool,
    pub manifest_path: Option<PathBuf>,
    /// The registered manifest's `path` is the host executable we compared against.
    pub points_to_this_host: bool,
    /// Origins (Chromium) or extension IDs (Firefox) the manifest allows.
    pub allowed: Vec<String>,
    /// Registry key (Windows) or directory (Linux/macOS) consulted.
    pub location: String,
    pub note: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum RegistrationError {
    #[error("cannot determine the {0} directory")]
    NoDir(&'static str),
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("registry key {key}: {source}")]
    Registry { key: String, source: std::io::Error },
}

fn io_err(path: &Path) -> impl FnOnce(std::io::Error) -> RegistrationError + '_ {
    move |source| RegistrationError::Io {
        path: path.to_path_buf(),
        source,
    }
}

// ---------------------------------------------------------------------------
// Manifest generation (pure)

/// Chromium-family manifest JSON.
pub fn chromium_manifest(host_path: &Path, extension_ids: &[String]) -> Value {
    let origins: Vec<String> = extension_ids.iter().map(|id| chrome_origin(id)).collect();
    json!({
        "name": HOST_NAME,
        "description": HOST_DESCRIPTION,
        "path": host_path.to_string_lossy(),
        "type": "stdio",
        "allowed_origins": origins,
    })
}

/// Firefox manifest JSON.
pub fn firefox_manifest(host_path: &Path, extension_ids: &[String]) -> Value {
    json!({
        "name": HOST_NAME,
        "description": HOST_DESCRIPTION,
        "path": host_path.to_string_lossy(),
        "type": "stdio",
        "allowed_extensions": extension_ids,
    })
}

/// `abc` → `chrome-extension://abc/` (already-formed origins are kept).
pub fn chrome_origin(id: &str) -> String {
    if id.starts_with("chrome-extension://") {
        if id.ends_with('/') {
            id.to_string()
        } else {
            format!("{id}/")
        }
    } else {
        format!("chrome-extension://{id}/")
    }
}

fn manifest_for(browser: Browser, opts: &RegisterOptions) -> Value {
    if browser.is_firefox() {
        firefox_manifest(&opts.host_path, &opts.firefox_extension_ids)
    } else {
        chromium_manifest(&opts.host_path, &opts.chrome_extension_ids)
    }
}

fn manifest_bytes(v: &Value) -> Vec<u8> {
    let mut s = serde_json::to_string_pretty(v).expect("manifest serializes");
    s.push('\n');
    s.into_bytes()
}

/// Writes `bytes` to `path` unless it already has exactly that content.
fn write_if_changed(path: &Path, bytes: &[u8]) -> Result<(), RegistrationError> {
    if fs::read(path).map(|cur| cur == bytes).unwrap_or(false) {
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(io_err(dir))?;
    }
    fs::write(path, bytes).map_err(io_err(path))
}

/// Parsed view of an existing manifest.
#[derive(Debug, Default)]
struct ManifestInfo {
    valid: bool,
    host_path: Option<PathBuf>,
    allowed: Vec<String>,
}

fn read_manifest(path: &Path) -> ManifestInfo {
    let Ok(bytes) = fs::read(path) else {
        return ManifestInfo::default();
    };
    let Ok(v) = serde_json::from_slice::<Value>(&bytes) else {
        return ManifestInfo::default();
    };
    let name_ok = v.get("name").and_then(Value::as_str) == Some(HOST_NAME);
    let type_ok = v.get("type").and_then(Value::as_str) == Some("stdio");
    let mut host = v.get("path").and_then(Value::as_str).map(PathBuf::from);
    // Windows allows a path relative to the manifest.
    if let (Some(h), Some(dir)) = (&host, path.parent())
        && h.is_relative()
    {
        host = Some(dir.join(h));
    }
    let allowed = v
        .get("allowed_origins")
        .or_else(|| v.get("allowed_extensions"))
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    ManifestInfo {
        valid: name_ok && type_ok && host.is_some(),
        host_path: host,
        allowed,
    }
}

/// Compares two executable paths (canonicalized when possible; case-insensitive on Windows).
pub fn same_path(a: &Path, b: &Path) -> bool {
    let canon = |p: &Path| fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let (a, b) = (canon(a), canon(b));
    if cfg!(windows) {
        a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
    } else {
        a == b
    }
}

fn selected(browsers: &[Browser]) -> Vec<Browser> {
    if browsers.is_empty() {
        Browser::ALL.to_vec()
    } else {
        browsers.to_vec()
    }
}

/// Returns `true` when `root` holds real browser profile data rather than a bare folder left
/// behind by another app's native-messaging installer (e.g. only `NativeMessagingHosts/` or
/// `Crash Reports/`).
pub(crate) fn has_real_profile(b: Browser, root: &Path) -> bool {
    if !root.is_dir() {
        return false;
    }
    if b.is_firefox() {
        if root.join("profiles.ini").is_file() || root.join("installs.ini").is_file() {
            return true;
        }
        if let Ok(entries) = fs::read_dir(root) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir()
                    && (p.join("prefs.js").is_file() || p.join("compatibility.ini").is_file())
                {
                    return true;
                }
            }
        }
        return false;
    }
    // Chromium-family user data markers (Opera stores Preferences directly in its root).
    if root.join("Local State").is_file()
        || root.join("First Run").is_file()
        || root.join("Preferences").is_file()
    {
        return true;
    }
    let default_dir = root.join("Default");
    if default_dir.join("Preferences").is_file()
        || default_dir.join("History").is_file()
        || default_dir.join("Extensions").is_dir()
    {
        return true;
    }
    if let Ok(entries) = fs::read_dir(root) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            if name.to_string_lossy().starts_with("Profile ")
                && entry.path().join("Preferences").is_file()
            {
                return true;
            }
        }
    }
    false
}

// ---------------------------------------------------------------------------
// Windows

#[cfg(windows)]
mod platform {
    use super::*;
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ};

    /// Vendor sub-paths (below the root) whose NativeMessagingHosts key the browser reads.
    pub fn vendor_keys(b: Browser) -> &'static [&'static str] {
        match b {
            // Brave, Vivaldi and Opera read Chrome's key on Windows.
            Browser::Chrome | Browser::Brave | Browser::Vivaldi | Browser::Opera => {
                &["Google\\Chrome"]
            }
            // Verified with Chrome for Testing 156 (Playwright's build): it reads the Chromium key.
            Browser::ChromeForTesting => &["Chromium"],
            Browser::Chromium => &["Chromium"],
            Browser::Edge => &["Microsoft\\Edge"],
            // Chromium's key under Helium's company and product name ("imput", "Helium"), from
            // imputnet/helium-windows patches/helium/windows/change-branding.patch.
            Browser::Helium => &["imput\\Helium"],
            // Thorium's product path is "Thorium" (its profile is %LOCALAPPDATA%\Thorium\User Data),
            // and Chromium names the key after it.
            Browser::Thorium => &["Thorium"],
            // Gecko reads `Software\Mozilla\NativeMessagingHosts` (NativeManifests.sys.mjs); Zen
            // doesn't change it (zen-browser/desktop#10622: it uses Firefox's locations).
            // Waterfox keeps Gecko's REGPATH "Software\Mozilla" (BrowserWorks/waterfox
            // NativeManifests.sys.mjs).
            Browser::Firefox | Browser::Zen | Browser::Waterfox => &["Mozilla"],
        }
    }

    fn key_path(loc: &Locations, vendor: &str) -> String {
        let root = loc.registry_root.as_deref().unwrap_or("Software");
        format!("{root}\\{vendor}\\NativeMessagingHosts\\{HOST_NAME}")
    }

    fn manifest_dir(loc: &Locations) -> Result<PathBuf, RegistrationError> {
        loc.manifest_dir
            .clone()
            .or_else(paths::manifests_dir)
            .ok_or(RegistrationError::NoDir("app data"))
    }

    pub fn manifest_file(loc: &Locations, b: Browser) -> Result<PathBuf, RegistrationError> {
        let name = if b.is_firefox() {
            format!("{HOST_NAME}.firefox.json")
        } else {
            format!("{HOST_NAME}.chromium.json")
        };
        Ok(manifest_dir(loc)?.join(name))
    }

    fn app_path_exists(exe: &str) -> bool {
        let key = format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\{exe}");
        [
            HKEY_CURRENT_USER,
            winreg::enums::HKEY_LOCAL_MACHINE,
        ]
        .into_iter()
        .any(|root| {
            RegKey::predef(root)
                .open_subkey_with_flags(&key, KEY_READ)
                .ok()
                .and_then(|k| k.get_value::<String, _>("").ok())
                .is_some_and(|v| PathBuf::from(v.trim_matches('"')).exists())
        })
    }

    fn has_native_executable(b: Browser) -> bool {
        let under = |var: &str, rel: &str| {
            std::env::var_os(var)
                .map(|d| PathBuf::from(d).join(rel))
                .is_some_and(|p| p.exists())
        };
        match b {
            Browser::Chrome => app_path_exists("chrome.exe"),
            Browser::ChromeForTesting => false,
            Browser::Chromium => app_path_exists("chromium.exe"),
            Browser::Edge => app_path_exists("msedge.exe"),
            Browser::Brave => app_path_exists("brave.exe"),
            Browser::Vivaldi => app_path_exists("vivaldi.exe"),
            Browser::Opera => app_path_exists("opera.exe"),
            Browser::Helium => {
                under("LOCALAPPDATA", r"imput\Helium\Application\chrome.exe")
                    || under("ProgramFiles", r"imput\Helium\Application\chrome.exe")
            }
            Browser::Thorium => app_path_exists("thorium.exe"),
            Browser::Firefox => app_path_exists("firefox.exe"),
            Browser::Zen => {
                app_path_exists("zen.exe") || under("ProgramFiles", r"Zen Browser\zen.exe")
            }
            Browser::Waterfox => {
                app_path_exists("waterfox.exe") || under("ProgramFiles", r"Waterfox\waterfox.exe")
            }
        }
    }

    fn installed(b: Browser, loc: &Locations) -> bool {
        let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
        let roaming = std::env::var_os("APPDATA").map(PathBuf::from);
        let profile_found = match b {
            Browser::Chrome => local
                .as_ref()
                .is_some_and(|d| has_real_profile(b, &d.join("Google\\Chrome\\User Data"))),
            Browser::ChromeForTesting => local.as_ref().is_some_and(|d| {
                has_real_profile(b, &d.join("Google\\Chrome for Testing\\User Data"))
            }),
            Browser::Chromium => local
                .as_ref()
                .is_some_and(|d| has_real_profile(b, &d.join("Chromium\\User Data"))),
            Browser::Edge => local
                .as_ref()
                .is_some_and(|d| has_real_profile(b, &d.join("Microsoft\\Edge\\User Data"))),
            // Brave and Brave Origin (all channels) read Google Chrome's registry key on Windows.
            Browser::Brave => BRAVE_CHANNELS.iter().any(|p| {
                local.as_ref().is_some_and(|d| {
                    has_real_profile(b, &d.join("BraveSoftware").join(p).join("User Data"))
                })
            }),
            Browser::Vivaldi => local
                .as_ref()
                .is_some_and(|d| has_real_profile(b, &d.join("Vivaldi\\User Data"))),
            Browser::Opera => roaming
                .as_ref()
                .is_some_and(|d| has_real_profile(b, &d.join("Opera Software\\Opera Stable"))),
            Browser::Helium => local
                .as_ref()
                .is_some_and(|d| has_real_profile(b, &d.join("imput\\Helium\\User Data"))),
            Browser::Thorium => local
                .as_ref()
                .is_some_and(|d| has_real_profile(b, &d.join("Thorium\\User Data"))),
            Browser::Firefox => roaming
                .as_ref()
                .is_some_and(|d| has_real_profile(b, &d.join("Mozilla\\Firefox"))),
            Browser::Zen => roaming
                .as_ref()
                .is_some_and(|d| has_real_profile(b, &d.join("zen"))),
            Browser::Waterfox => roaming
                .as_ref()
                .is_some_and(|d| has_real_profile(b, &d.join("Waterfox"))),
        };
        profile_found || (loc.registry_root.is_none() && has_native_executable(b))
    }

    fn reg_err(key: &str) -> impl FnOnce(std::io::Error) -> RegistrationError + '_ {
        move |source| RegistrationError::Registry {
            key: key.to_string(),
            source,
        }
    }

    fn read_default(key: &str) -> Option<String> {
        RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags(key, KEY_READ)
            .ok()?
            .get_value::<String, _>("")
            .ok()
    }

    pub fn register_one(b: Browser, opts: &RegisterOptions) -> Result<(), RegistrationError> {
        let file = manifest_file(&opts.locations, b)?;
        write_if_changed(&file, &manifest_bytes(&manifest_for(b, opts)))?;
        let value = file.to_string_lossy().to_string();
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        for vendor in vendor_keys(b) {
            let key = key_path(&opts.locations, vendor);
            if read_default(&key).as_deref() == Some(value.as_str()) {
                continue;
            }
            let (k, _) = hkcu.create_subkey(&key).map_err(reg_err(&key))?;
            k.set_value("", &value).map_err(reg_err(&key))?;
        }
        Ok(())
    }

    /// Removes the keys of `browsers`. A key shared with a browser that is not
    /// being unregistered (e.g. Chrome's key, also used by Brave) is kept.
    pub fn unregister(browsers: &[Browser], loc: &Locations) -> Result<(), RegistrationError> {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let mut keys: Vec<&str> = Vec::new();
        for b in browsers {
            for v in vendor_keys(*b) {
                let shared_with_kept = Browser::ALL
                    .iter()
                    .any(|o| !browsers.contains(o) && vendor_keys(*o).contains(v));
                if !shared_with_kept && !keys.contains(v) {
                    keys.push(v);
                }
            }
        }
        for v in keys {
            let key = key_path(loc, v);
            match hkcu.delete_subkey_all(&key) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(reg_err(&key)(e)),
            }
        }
        // Remove manifest files nobody references any more.
        let chromium_left = Browser::ALL
            .iter()
            .any(|o| !o.is_firefox() && !browsers.contains(o));
        let firefox_left = Browser::ALL
            .iter()
            .any(|o| o.is_firefox() && !browsers.contains(o));
        for (b, keep) in [
            (Browser::Chrome, chromium_left),
            (Browser::Firefox, firefox_left),
        ] {
            if !keep && let Ok(f) = manifest_file(loc, b) {
                let _ = fs::remove_file(f);
            }
        }
        Ok(())
    }

    pub fn status_one(b: Browser, host: &Path, loc: &Locations) -> BrowserStatus {
        let mut st = BrowserStatus {
            browser: b,
            name: b.display_name().into(),
            installed: installed(b, loc),
            supported: true,
            sandbox: None,
            registered: false,
            manifest_path: None,
            points_to_this_host: false,
            allowed: Vec::new(),
            location: format!("HKCU\\{}", key_path(loc, vendor_keys(b)[0])),
            note: None,
        };
        for vendor in vendor_keys(b) {
            let key = key_path(loc, vendor);
            let Some(path) = read_default(&key) else {
                continue;
            };
            let path = PathBuf::from(path);
            let info = read_manifest(&path);
            st.location = format!("HKCU\\{key}");
            st.manifest_path = Some(path);
            if info.valid {
                st.registered = true;
                st.points_to_this_host = info
                    .host_path
                    .as_deref()
                    .is_some_and(|h| same_path(h, host));
                st.allowed = info.allowed;
                break;
            }
        }
        if matches!(b, Browser::Brave | Browser::Vivaldi | Browser::Opera) {
            st.note = Some("uses Google Chrome's registry key on Windows".into());
        }
        if matches!(b, Browser::Zen | Browser::Waterfox) {
            st.note = Some("uses Firefox's registry key".into());
        }
        st
    }
}

// ---------------------------------------------------------------------------
// Linux / macOS

#[cfg(not(windows))]
mod platform {
    use super::*;

    fn home(loc: &Locations) -> Result<PathBuf, RegistrationError> {
        loc.home
            .clone()
            .or_else(paths::home_dir)
            .ok_or(RegistrationError::NoDir("home"))
    }

    /// Browser profile root (for detection) and the NativeMessagingHosts dirs it reads.
    fn dirs(b: Browser, loc: &Locations) -> Result<(PathBuf, Vec<PathBuf>), RegistrationError> {
        let home = home(loc)?;
        if cfg!(target_os = "macos") {
            let base = home.join("Library").join("Application Support");
            let nmh = |p: &str| base.join(p).join("NativeMessagingHosts");
            Ok(match b {
                // Every Chrome channel reads native messaging manifests from its own profile
                // dir, so Chrome Dev/Beta/Canary need their own copy.
                Browser::Chrome => {
                    let google = base.join("Google");
                    channel_dirs(
                        b,
                        vec![
                            google.join("Chrome"),
                            google.join("Chrome Dev"),
                            google.join("Chrome Beta"),
                            google.join("Chrome Canary"),
                        ],
                    )
                }
                Browser::ChromeForTesting => (
                    base.join("Google/Chrome for Testing"),
                    vec![nmh("Google/Chrome for Testing")],
                ),
                Browser::Chromium => (base.join("Chromium"), vec![nmh("Chromium")]),
                Browser::Edge => (base.join("Microsoft Edge"), vec![nmh("Microsoft Edge")]),
                Browser::Brave => brave(&base),
                Browser::Vivaldi => (base.join("Vivaldi"), vec![nmh("Vivaldi")]),
                // Opera reportedly only works with Chrome's directory on macOS.
                Browser::Opera => (
                    base.join("com.operasoftware.Opera"),
                    vec![nmh("Google/Chrome"), nmh("Opera")],
                ),
                // Helium's product dir (helium-macos change-product-dir-name.patch); it also
                // falls back to Chrome's directory (helium scan-chrome-native-messaging-hosts.patch).
                Browser::Helium => (base.join("net.imput.helium"), vec![nmh("net.imput.helium")]),
                Browser::Thorium => (base.join("Thorium"), vec![nmh("Thorium")]),
                Browser::Firefox => (base.join("Firefox"), vec![nmh("Mozilla")]),
                // Zen keeps its profiles in "zen" but reads Firefox's NativeMessagingHosts.
                Browser::Zen => (base.join("zen"), vec![nmh("Mozilla")]),
                // Waterfox keeps its profiles in "Waterfox" (nsXREDirProvider.cpp) and reads its
                // own NativeMessagingHosts and Firefox's (NativeManifests.sys.mjs).
                Browser::Waterfox => (base.join("Waterfox"), vec![nmh("Waterfox"), nmh("Mozilla")]),
            })
        } else {
            let config = config_home(loc, &home);
            let nmh = |p: &str| config.join(p).join("NativeMessagingHosts");
            Ok(match b {
                // Chrome channels: stable, beta, dev (`google-chrome-unstable`) and canary
                // (Chromium's docs/user_data_dir.md).
                Browser::Chrome => channel_dirs(
                    b,
                    vec![
                        config.join("google-chrome"),
                        config.join("google-chrome-beta"),
                        config.join("google-chrome-unstable"),
                        config.join("google-chrome-canary"),
                    ],
                ),
                Browser::ChromeForTesting => (
                    config.join("google-chrome-for-testing"),
                    vec![nmh("google-chrome-for-testing")],
                ),
                Browser::Chromium => (config.join("chromium"), vec![nmh("chromium")]),
                Browser::Edge => (config.join("microsoft-edge"), vec![nmh("microsoft-edge")]),
                Browser::Brave => brave(&config),
                Browser::Vivaldi => (config.join("vivaldi"), vec![nmh("vivaldi")]),
                // Some Opera builds read Chrome's directory: write both.
                Browser::Opera => (
                    config.join("opera"),
                    vec![nmh("opera"), nmh("google-chrome")],
                ),
                // Helium's config dir (helium-linux change-chromium-branding.patch).
                Browser::Helium => (
                    config.join("net.imput.helium"),
                    vec![nmh("net.imput.helium")],
                ),
                // ~/.config/thorium, as the report in #219 found (and its workaround used).
                Browser::Thorium => (config.join("thorium"), vec![nmh("thorium")]),
                Browser::Firefox => (
                    home.join(".mozilla/firefox"),
                    vec![home.join(".mozilla/native-messaging-hosts")],
                ),
                // zen-browser/desktop#10622: Zen reads ~/.mozilla/native-messaging-hosts.
                Browser::Zen => (
                    home.join(".zen"),
                    vec![home.join(".mozilla/native-messaging-hosts")],
                ),
                // Waterfox's dot-dir holds both its profiles and its own native-messaging-hosts
                // (nsXREDirProvider.cpp); it reads Firefox's dir as well (NativeManifests.sys.mjs),
                // where Firefox's copy is the same file.
                Browser::Waterfox => (
                    home.join(".waterfox"),
                    vec![
                        home.join(".waterfox/native-messaging-hosts"),
                        home.join(".mozilla/native-messaging-hosts"),
                    ],
                ),
            })
        }
    }

    /// Brave and Brave Origin across all channels (stable, Beta, Dev, Nightly), each with its
    /// own folder that reads native messaging manifests from there.
    fn brave(base: &Path) -> (PathBuf, Vec<PathBuf>) {
        let vendor = base.join("BraveSoftware");
        channel_dirs(
            Browser::Brave,
            BRAVE_CHANNELS.iter().map(|c| vendor.join(c)).collect(),
        )
    }

    /// Every possible `NativeMessagingHosts` dir for `b` (including all channels), used when
    /// cleaning up stale manifests for browsers that are not installed.
    fn all_candidate_nmh_dirs(b: Browser, loc: &Locations) -> Result<Vec<PathBuf>, RegistrationError> {
        let home = home(loc)?;
        if cfg!(target_os = "macos") {
            let base = home.join("Library").join("Application Support");
            match b {
                Browser::Chrome => {
                    let google = base.join("Google");
                    Ok(["Chrome", "Chrome Dev", "Chrome Beta", "Chrome Canary"]
                        .iter()
                        .map(|c| google.join(c).join("NativeMessagingHosts"))
                        .collect())
                }
                Browser::Brave => {
                    let vendor = base.join("BraveSoftware");
                    Ok(BRAVE_CHANNELS
                        .iter()
                        .map(|c| vendor.join(c).join("NativeMessagingHosts"))
                        .collect())
                }
                _ => Ok(dirs(b, loc)?.1),
            }
        } else {
            let config = config_home(loc, &home);
            match b {
                Browser::Chrome => Ok([
                    "google-chrome",
                    "google-chrome-beta",
                    "google-chrome-unstable",
                    "google-chrome-canary",
                ]
                .iter()
                .map(|c| config.join(c).join("NativeMessagingHosts"))
                .collect()),
                Browser::Brave => {
                    let vendor = config.join("BraveSoftware");
                    Ok(BRAVE_CHANNELS
                        .iter()
                        .map(|c| vendor.join(c).join("NativeMessagingHosts"))
                        .collect())
                }
                _ => Ok(dirs(b, loc)?.1),
            }
        }
    }

    /// Browsers with one profile dir per channel or build (Chrome stable, Dev, Beta, Canary;
    /// Brave and Brave Origin), each reading native messaging manifests only from its own dir:
    /// every one with real profile data, or the first when none does, so `status` still has a
    /// path and nothing is created for a browser that isn't there.
    fn channel_dirs(b: Browser, roots: Vec<PathBuf>) -> (PathBuf, Vec<PathBuf>) {
        let mut found: Vec<PathBuf> = roots
            .iter()
            .filter(|r| has_real_profile(b, r))
            .cloned()
            .collect();
        if found.is_empty() {
            found.push(roots[0].clone());
        }
        let nmh = found
            .iter()
            .map(|r| r.join("NativeMessagingHosts"))
            .collect();
        (found.remove(0), nmh)
    }

    /// Whether `path` (or its canonical target) is a Snap or Flatpak shim/binary rather than a
    /// native system install. Also checks small shell wrappers (such as Ubuntu's transitional
    /// `/usr/bin/firefox` and `/usr/bin/chromium-browser`) that delegate to `snap run`.
    #[cfg(not(target_os = "macos"))]
    pub(crate) fn is_sandboxed_exec(path: &Path) -> bool {
        let check_path = |p: &Path| {
            let s = p.to_string_lossy();
            s.starts_with("/snap/")
                || s.starts_with("/var/lib/snapd/")
                || s.starts_with("/var/lib/flatpak/")
                || s.contains("/.local/share/flatpak/")
                || p.file_name().and_then(|n| n.to_str()) == Some("snap")
        };
        if check_path(path) {
            return true;
        }
        if let Ok(canon) = fs::canonicalize(path)
            && check_path(&canon)
        {
            return true;
        }
        // Small shell wrapper (e.g. Ubuntu's transitional deb calling `snap run` or `/snap/bin/`).
        if let Ok(meta) = fs::metadata(path)
            && meta.len() < 8192
            && let Ok(bytes) = fs::read(path)
            && bytes.starts_with(b"#!")
        {
            let text = String::from_utf8_lossy(&bytes);
            if text.contains("/snap/bin/") || text.contains("snap run") || text.contains("flatpak run") {
                return true;
            }
        }
        false
    }

    #[cfg(not(target_os = "macos"))]
    fn is_executable_file(path: &Path) -> bool {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(path).is_ok_and(|m| m.is_file() && (m.permissions().mode() & 0o111 != 0))
    }

    #[cfg(not(target_os = "macos"))]
    fn has_native_executable(b: Browser, _home: &Path) -> bool {
        let (names, extras): (&[&str], &[&str]) = match b {
            Browser::Chrome => (
                &[
                    "google-chrome",
                    "google-chrome-stable",
                    "google-chrome-beta",
                    "google-chrome-unstable",
                    "google-chrome-canary",
                ],
                &[
                    "/opt/google/chrome/chrome",
                    "/opt/google/chrome-beta/chrome",
                    "/opt/google/chrome-unstable/chrome",
                ],
            ),
            Browser::ChromeForTesting => (&["chrome-for-testing", "google-chrome-for-testing"], &[]),
            Browser::Chromium => (&["chromium", "chromium-browser"], &[]),
            Browser::Edge => (
                &[
                    "microsoft-edge",
                    "microsoft-edge-stable",
                    "microsoft-edge-beta",
                    "microsoft-edge-dev",
                ],
                &["/opt/microsoft/msedge/msedge"],
            ),
            Browser::Brave => (
                &[
                    "brave-browser",
                    "brave-browser-stable",
                    "brave-browser-beta",
                    "brave-browser-nightly",
                    "brave-origin",
                    "brave",
                ],
                &[
                    "/opt/brave.com/brave/brave-browser",
                    "/opt/brave.com/brave-beta/brave-browser",
                    "/opt/brave.com/brave-nightly/brave-browser",
                ],
            ),
            Browser::Vivaldi => (
                &["vivaldi", "vivaldi-stable", "vivaldi-snapshot"],
                &["/opt/vivaldi/vivaldi"],
            ),
            Browser::Opera => (&["opera", "opera-beta", "opera-developer"], &[]),
            Browser::Helium => (&["helium", "helium-browser"], &[]),
            Browser::Thorium => (&["thorium-browser", "thorium"], &[]),
            Browser::Firefox => (
                &["firefox", "firefox-esr", "firefox-developer-edition"],
                &[],
            ),
            Browser::Zen => (&["zen-browser", "zen"], &[]),
            Browser::Waterfox => (&["waterfox", "waterfox-g"], &[]),
        };
        for p in extras.iter().map(Path::new) {
            if is_executable_file(p) && !is_sandboxed_exec(p) {
                return true;
            }
        }
        if let Some(path_var) = std::env::var_os("PATH") {
            for dir in std::env::split_paths(&path_var) {
                for name in names {
                    let cand = dir.join(name);
                    if is_executable_file(&cand) && !is_sandboxed_exec(&cand) {
                        return true;
                    }
                }
            }
        }
        false
    }

    #[cfg(target_os = "macos")]
    fn has_native_executable(b: Browser, home: &Path) -> bool {
        let bundles: &[&str] = match b {
            Browser::Chrome => &[
                "Google Chrome.app",
                "Google Chrome Dev.app",
                "Google Chrome Beta.app",
                "Google Chrome Canary.app",
            ],
            Browser::ChromeForTesting => &["Google Chrome for Testing.app"],
            Browser::Chromium => &["Chromium.app"],
            Browser::Edge => &["Microsoft Edge.app"],
            Browser::Brave => &[
                "Brave Browser.app",
                "Brave Browser Beta.app",
                "Brave Browser Nightly.app",
                "Brave Origin.app",
            ],
            Browser::Vivaldi => &["Vivaldi.app"],
            Browser::Opera => &["Opera.app"],
            Browser::Helium => &["Helium.app"],
            Browser::Thorium => &["Thorium.app"],
            Browser::Firefox => &["Firefox.app"],
            Browser::Zen => &["Zen.app", "Zen Browser.app"],
            Browser::Waterfox => &["Waterfox.app"],
        };
        let roots = [PathBuf::from("/Applications"), home.join("Applications")];
        roots
            .iter()
            .any(|r| bundles.iter().any(|app| r.join(app).exists()))
    }

    /// `$XDG_CONFIG_HOME` when set and absolute, else `~/.config` (always the latter in tests,
    /// which set `loc.home`).
    fn config_home(loc: &Locations, home: &Path) -> PathBuf {
        std::env::var_os("XDG_CONFIG_HOME")
            .filter(|v| loc.home.is_none() && v.to_string_lossy().starts_with('/'))
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config"))
    }

    /// Other profile roots that also mean "installed" (detection only, Linux). Firefox 147+ and
    /// Zen 1.18.6b+ put new profiles under XDG config (`mozilla/firefox`, `zen`) when the old
    /// dot-dir doesn't exist, yet both still read native messaging manifests from
    /// `~/.mozilla/native-messaging-hosts` (Firefox forces the legacy path for
    /// `XRE_USER_NATIVE_MANIFESTS` in nsXREDirProvider.cpp).
    fn other_profiles(b: Browser, loc: &Locations) -> Vec<PathBuf> {
        if cfg!(target_os = "macos") {
            return Vec::new();
        }
        let Ok(home) = home(loc) else {
            return Vec::new();
        };
        let config = config_home(loc, &home);
        match b {
            Browser::Firefox => vec![config.join("mozilla/firefox")],
            Browser::Zen => vec![config.join("zen")],
            _ => Vec::new(),
        }
    }

    /// Flatpak app id, used to detect sandboxed installs we can't serve.
    fn flatpak_id(b: Browser) -> Option<&'static str> {
        if cfg!(target_os = "macos") {
            return None;
        }
        Some(match b {
            Browser::Chrome => "com.google.Chrome",
            Browser::Chromium => "org.chromium.Chromium",
            Browser::Edge => "com.microsoft.Edge",
            Browser::Brave => "com.brave.Browser",
            Browser::Vivaldi => "com.vivaldi.Vivaldi",
            Browser::Opera => "com.opera.Opera",
            Browser::Firefox => "org.mozilla.firefox",
            Browser::Zen => "app.zen_browser.zen",
            Browser::Waterfox => "net.waterfox.waterfox",
            Browser::ChromeForTesting | Browser::Helium | Browser::Thorium => return None,
        })
    }

    /// Snap name of a Chromium-based browser, to detect confined installs we can't serve (#170).
    /// Snap Firefox is handled apart: it reaches the host through the WebExtensions portal.
    fn snap_name(b: Browser) -> Option<&'static str> {
        if cfg!(target_os = "macos") {
            return None;
        }
        match b {
            Browser::Chromium => Some("chromium"),
            Browser::Brave => Some("brave"),
            Browser::Opera => Some("opera"),
            Browser::Vivaldi => Some("vivaldi"),
            _ => None,
        }
    }

    fn manifest_name() -> String {
        format!("{HOST_NAME}.json")
    }

    pub fn register_one(b: Browser, opts: &RegisterOptions) -> Result<(), RegistrationError> {
        let (_, nmh_dirs) = dirs(b, &opts.locations)?;
        let bytes = manifest_bytes(&manifest_for(b, opts));
        for d in nmh_dirs {
            write_if_changed(&d.join(manifest_name()), &bytes)?;
        }
        Ok(())
    }

    pub fn unregister(browsers: &[Browser], loc: &Locations) -> Result<(), RegistrationError> {
        // Dirs still needed by browsers that stay registered (Opera shares Chrome's).
        let mut keep = Vec::new();
        for o in Browser::ALL.iter().filter(|o| !browsers.contains(o)) {
            keep.extend(dirs(*o, loc)?.1);
        }
        for b in browsers {
            for d in all_candidate_nmh_dirs(*b, loc)? {
                if keep.contains(&d) {
                    continue;
                }
                let f = d.join(manifest_name());
                match fs::remove_file(&f) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(io_err(&f)(e)),
                }
            }
        }
        Ok(())
    }

    /// Removes stale `dev.prism.host.json` files from non-installed browser directories while
    /// preserving every directory shared by an active (installed & supported) browser.
    pub fn cleanup_stale(active: &[Browser], loc: &Locations) {
        let mut keep = Vec::new();
        for b in active {
            if let Ok((_, nmh_dirs)) = dirs(*b, loc) {
                keep.extend(nmh_dirs);
            }
        }
        for b in Browser::ALL {
            if active.contains(&b) {
                continue;
            }
            let Ok(candidates) = all_candidate_nmh_dirs(b, loc) else {
                continue;
            };
            for d in candidates {
                if keep.contains(&d) {
                    continue;
                }
                let f = d.join(manifest_name());
                if f.is_file() {
                    let _ = fs::remove_file(f);
                }
            }
        }
    }

    fn has_snap_install(name: &str, home: &Path, check_system: bool) -> bool {
        home.join("snap").join(name).exists()
            || (check_system && Path::new("/snap").join(name).join("current").exists())
    }

    fn has_flatpak_install(id: &str, home: &Path, check_system: bool) -> bool {
        home.join(".var/app").join(id).exists()
            || (check_system
                && (Path::new("/var/lib/flatpak/app").join(id).exists()
                    || home.join(".local/share/flatpak/app").join(id).exists()))
    }

    pub fn status_one(b: Browser, host: &Path, loc: &Locations) -> BrowserStatus {
        let mut st = BrowserStatus {
            browser: b,
            name: b.display_name().into(),
            installed: false,
            supported: true,
            sandbox: None,
            registered: false,
            manifest_path: None,
            points_to_this_host: false,
            allowed: Vec::new(),
            location: String::new(),
            note: None,
        };
        let Ok(h) = home(loc) else {
            st.note = Some("home directory not found".into());
            return st;
        };
        let Ok((profile, nmh_dirs)) = dirs(b, loc) else {
            st.note = Some("home directory not found".into());
            return st;
        };
        let check_system = loc.home.is_none();
        let profile_installed = has_real_profile(b, &profile)
            || other_profiles(b, loc)
                .iter()
                .any(|p| has_real_profile(b, p));
        let native_installed =
            profile_installed || (check_system && has_native_executable(b, &h));
        st.installed = native_installed;
        st.location = nmh_dirs[0].to_string_lossy().into();
        for d in &nmh_dirs {
            let f = d.join(manifest_name());
            let info = read_manifest(&f);
            if f.exists() && st.manifest_path.is_none() {
                st.manifest_path = Some(f.clone());
            }
            if info.valid {
                st.registered = true;
                st.manifest_path = Some(f);
                st.location = d.to_string_lossy().into();
                st.points_to_this_host = info
                    .host_path
                    .as_deref()
                    .is_some_and(|h| same_path(h, host));
                st.allowed = info.allowed;
                break;
            }
        }
        if let Some(id) = flatpak_id(b)
            && !st.installed
            && has_flatpak_install(id, &h, check_system)
        {
            st.installed = true;
            st.supported = false;
            st.sandbox = Some(SandboxKind::Flatpak);
            st.note = Some(format!(
                "Flatpak browser ({id}): native messaging is not supported inside the Flatpak sandbox"
            ));
        }
        if let Some(name) = snap_name(b)
            && !st.installed
            && has_snap_install(name, &h, check_system)
        {
            st.installed = true;
            st.supported = false;
            st.sandbox = Some(SandboxKind::Snap);
            st.note = Some(format!(
                "Snap browser ({name}): native messaging is not supported inside the Snap sandbox; install the .deb or .rpm package"
            ));
        }
        if b == Browser::Firefox
            && !cfg!(target_os = "macos")
            && has_snap_install("firefox", &h, check_system)
        {
            st.installed = true;
            if !native_installed {
                st.sandbox = Some(SandboxKind::Snap);
            }
            st.note = Some(
                "Snap Firefox: works through the WebExtensions portal (a consent prompt is shown)"
                    .into(),
            );
        }
        st
    }
}

// ---------------------------------------------------------------------------
// Public API

/// Registers the host for `opts.browsers` (empty = all) and returns the
/// resulting status. Idempotent; unchanged files/keys are not rewritten.
///
/// On Linux/macOS, browsers that are not installed are skipped unless they
/// were named explicitly (so we don't create config dirs for absent browsers).
/// On Windows every requested browser is registered (registry only).
pub fn register(opts: &RegisterOptions) -> Result<Vec<BrowserStatus>, RegistrationError> {
    let explicit = !opts.browsers.is_empty();
    let list = selected(&opts.browsers);
    let mut active = Vec::new();
    for b in &list {
        if !cfg!(windows) && !explicit {
            let st = platform::status_one(*b, &opts.host_path, &opts.locations);
            if !st.installed || !st.supported {
                continue;
            }
            active.push(*b);
        }
        platform::register_one(*b, opts)?;
    }
    #[cfg(not(windows))]
    if !explicit {
        platform::cleanup_stale(&active, &opts.locations);
    }
    #[cfg(windows)]
    let _ = &active;
    Ok(status(&list, &opts.host_path, &opts.locations))
}

/// Removes the registration for `browsers` (empty = all).
pub fn unregister(
    browsers: &[Browser],
    loc: &Locations,
) -> Result<Vec<BrowserStatus>, RegistrationError> {
    let list = selected(browsers);
    platform::unregister(&list, loc)?;
    Ok(status(&list, Path::new(""), loc))
}

/// Inspects the registration of `browsers` (empty = all). `host_path` is the
/// executable `points_to_this_host` is compared against.
pub fn status(browsers: &[Browser], host_path: &Path, loc: &Locations) -> Vec<BrowserStatus> {
    selected(browsers)
        .into_iter()
        .map(|b| platform::status_one(b, host_path, loc))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifests() {
        let host = PathBuf::from(if cfg!(windows) {
            r"C:\Prism\prism-native-host.exe"
        } else {
            "/opt/prism/prism-native-host"
        });
        let m = chromium_manifest(&host, &["abc".into(), "chrome-extension://def".into()]);
        assert_eq!(m["name"], HOST_NAME);
        assert_eq!(m["type"], "stdio");
        assert_eq!(m["path"], host.to_string_lossy().as_ref());
        assert_eq!(
            m["allowed_origins"],
            json!(["chrome-extension://abc/", "chrome-extension://def/"])
        );
        assert!(m.get("allowed_extensions").is_none());
        let f = firefox_manifest(&host, &["me@example.org".into()]);
        assert_eq!(f["allowed_extensions"], json!(["me@example.org"]));
        assert!(f.get("allowed_origins").is_none());
        // round trip through the reader
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("m.json");
        fs::write(&p, manifest_bytes(&m)).unwrap();
        let info = read_manifest(&p);
        assert!(info.valid);
        assert_eq!(info.host_path.unwrap(), host);
        assert_eq!(info.allowed.len(), 2);
    }

    #[test]
    fn default_options_use_stable_ids() {
        let o = RegisterOptions::new("x");
        assert_eq!(
            o.chrome_extension_ids,
            vec![CHROME_EXTENSION_ID.to_string()]
        );
        assert_eq!(
            o.firefox_extension_ids,
            vec![crate::FIREFOX_EXTENSION_ID.to_string()],
            "only the Firefox Add-ons ID: the one used before 1.1.6 belongs to someone else there              (GHSA-v59w-jfj8-7pf6)"
        );
        assert!(o.browsers.is_empty());
    }

    #[test]
    fn the_linux_packages_allow_the_same_extensions() {
        // GHSA-v59w-jfj8-7pf6: postinst.sh wrote the old Firefox ID into the system-wide
        // manifests for years after the app had moved on. Both must name the same extensions.
        let script = fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/linux/postinst.sh"),
        )
        .unwrap();
        let value = |key: &str| {
            script
                .lines()
                .find_map(|l| l.trim().strip_prefix(&format!("{key}=")))
                .map(|v| v.trim().trim_matches('"').to_string())
        };
        assert_eq!(value("CHROME_ID").as_deref(), Some(CHROME_EXTENSION_ID));
        assert_eq!(
            value("FIREFOX_ID").as_deref(),
            Some(crate::FIREFOX_EXTENSION_ID)
        );
    }

    #[test]
    fn browser_parse_roundtrip() {
        for b in Browser::ALL {
            assert_eq!(b.id().parse::<Browser>().unwrap(), b);
        }
        let s = serde_json::to_string(&Browser::ChromeForTesting).unwrap();
        assert_eq!(s, "\"chrome-for-testing\"");
    }

    /// Full register → status → unregister cycle against a sandboxed location
    /// (temp manifest dir + `HKCU\Software\PrismTest\...` on Windows, temp home elsewhere).
    #[test]
    fn register_status_unregister_sandboxed() {
        let dir = tempfile::tempdir().unwrap();
        let host = dir.path().join(crate::HOST_BINARY_NAME);
        fs::write(&host, b"").unwrap();
        let unique = format!("Software\\PrismTest{}", std::process::id());
        let loc = Locations {
            manifest_dir: Some(dir.path().join("nm")),
            home: Some(dir.path().join("home")),
            registry_root: Some(unique.clone()),
        };
        let mut opts = RegisterOptions::new(&host);
        opts.browsers = vec![
            Browser::Chrome,
            Browser::Edge,
            Browser::Firefox,
            Browser::Brave,
        ];
        opts.locations = loc.clone();
        let st = register(&opts).unwrap();
        assert_eq!(st.len(), 4);
        for s in &st {
            assert!(s.registered, "{s:?}");
            assert!(s.points_to_this_host, "{s:?}");
        }
        let ff = st.iter().find(|s| s.browser == Browser::Firefox).unwrap();
        assert_eq!(ff.allowed, crate::firefox_extension_ids());
        // idempotent
        assert_eq!(register(&opts).unwrap(), st);
        // status against a different host path
        let other = status(&[Browser::Chrome], Path::new("Z:/nope/other.exe"), &loc);
        assert!(other[0].registered && !other[0].points_to_this_host);

        // Brave shares Chrome's key on Windows: unregistering only Brave keeps it.
        unregister(&[Browser::Brave], &loc).unwrap();
        if cfg!(windows) {
            assert!(status(&[Browser::Chrome], &host, &loc)[0].registered);
        }
        let st = unregister(&[], &loc).unwrap();
        assert!(st.iter().all(|s| !s.registered), "{st:?}");
        #[cfg(windows)]
        {
            let _ =
                winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER).delete_subkey_all(&unique);
        }
    }

    /// A Chromium-based browser installed only as a snap (#170) shows as installed but not
    /// supported, with a note, instead of "not installed"; nothing is registered for it.
    #[cfg(target_os = "linux")]
    #[test]
    fn snap_chromium_browsers_are_reported_unsupported() {
        let dir = tempfile::tempdir().unwrap();
        let host = dir.path().join(crate::HOST_BINARY_NAME);
        fs::write(&host, b"").unwrap();
        let home = dir.path().join("home");
        let loc = Locations {
            manifest_dir: None,
            home: Some(home.clone()),
            registry_root: None,
        };
        fs::create_dir_all(home.join("snap/brave/current")).unwrap();
        let st = &status(&[Browser::Brave], &host, &loc)[0];
        assert!(st.installed && !st.supported, "{st:?}");
        assert_eq!(st.sandbox, Some(SandboxKind::Snap));
        assert!(
            st.note
                .as_deref()
                .unwrap_or("")
                .starts_with("Snap browser (brave)")
        );
        let mut opts = RegisterOptions::new(&host);
        opts.locations = loc.clone();
        register(&opts).unwrap();
        assert!(!home.join(".config/BraveSoftware").exists());
        // A regular install next to the snap is served as usual.
        let native_brave = home.join(".config/BraveSoftware/Brave-Browser");
        fs::create_dir_all(&native_brave).unwrap();
        fs::write(native_brave.join("Local State"), "{}").unwrap();
        let st = &status(&[Browser::Brave], &host, &loc)[0];
        assert!(
            st.installed && st.supported && st.sandbox.is_none() && st.note.is_none(),
            "{st:?}"
        );
        // Chrome has no snap: nothing changes for it.
        fs::create_dir_all(home.join("snap/google-chrome")).unwrap();
        assert!(!status(&[Browser::Chrome], &host, &loc)[0].installed);
    }

    /// Waterfox gets the Firefox manifest (and Firefox's extension IDs) in its own dir on
    /// Linux; unregistering it alone keeps the shared Firefox registration.
    #[cfg(target_os = "linux")]
    #[test]
    fn waterfox_registers_in_its_own_dir_and_keeps_firefox() {
        let dir = tempfile::tempdir().unwrap();
        let host = dir.path().join(crate::HOST_BINARY_NAME);
        fs::write(&host, b"").unwrap();
        let home = dir.path().join("home");
        fs::create_dir_all(home.join(".waterfox")).unwrap();
        fs::write(home.join(".waterfox/profiles.ini"), "[General]\n").unwrap();
        let loc = Locations {
            home: Some(home.clone()),
            ..Default::default()
        };
        let mut opts = RegisterOptions::new(&host);
        opts.browsers = vec![Browser::Waterfox, Browser::Firefox];
        opts.locations = loc.clone();
        let st = register(&opts).unwrap();
        let wf = st.iter().find(|s| s.browser == Browser::Waterfox).unwrap();
        assert!(
            wf.installed && wf.registered && wf.points_to_this_host,
            "{wf:?}"
        );
        assert_eq!(wf.allowed, crate::firefox_extension_ids());
        assert!(
            home.join(".waterfox/native-messaging-hosts/dev.prism.host.json")
                .exists()
        );
        assert_eq!("waterfox".parse::<Browser>().unwrap(), Browser::Waterfox);

        unregister(&[Browser::Waterfox], &loc).unwrap();
        assert!(
            !home
                .join(".waterfox/native-messaging-hosts/dev.prism.host.json")
                .exists()
        );
        assert!(status(&[Browser::Firefox], &host, &loc)[0].registered);
    }

    /// Helium gets the Chromium manifest in its own place; Zen gets Firefox's manifest where
    /// Firefox reads it, and unregistering Zen alone keeps Firefox's registration.
    #[test]
    fn helium_and_zen_register_where_they_read() {
        let dir = tempfile::tempdir().unwrap();
        let host = dir.path().join(crate::HOST_BINARY_NAME);
        fs::write(&host, b"").unwrap();
        let unique = format!("Software\\PrismTestHZ{}", std::process::id());
        let loc = Locations {
            manifest_dir: Some(dir.path().join("nm")),
            home: Some(dir.path().join("home")),
            registry_root: Some(unique.clone()),
        };
        let mut opts = RegisterOptions::new(&host);
        opts.browsers = vec![Browser::Helium, Browser::Zen, Browser::Firefox];
        opts.locations = loc.clone();
        let st = register(&opts).unwrap();
        let get = |b: Browser| st.iter().find(|s| s.browser == b).unwrap().clone();
        let (helium, zen, firefox) = (
            get(Browser::Helium),
            get(Browser::Zen),
            get(Browser::Firefox),
        );
        for s in [&helium, &zen, &firefox] {
            assert!(s.registered && s.points_to_this_host, "{s:?}");
        }
        assert_eq!(helium.allowed, vec![chrome_origin(CHROME_EXTENSION_ID)]);
        assert_eq!(zen.allowed, crate::firefox_extension_ids());
        assert_eq!(
            zen.location, firefox.location,
            "Zen reads Firefox's location"
        );
        let helium_place = if cfg!(windows) {
            "imput\\Helium\\NativeMessagingHosts"
        } else {
            "net.imput.helium"
        };
        assert!(
            helium.location.contains(helium_place),
            "{}",
            helium.location
        );
        assert_eq!("zen-browser".parse::<Browser>().unwrap(), Browser::Zen);

        unregister(&[Browser::Zen], &loc).unwrap();
        assert!(status(&[Browser::Firefox], &host, &loc)[0].registered);
        let st = unregister(&[], &loc).unwrap();
        assert!(st.iter().all(|s| !s.registered), "{st:?}");
        #[cfg(windows)]
        {
            let _ =
                winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER).delete_subkey_all(&unique);
        }
    }

    /// #219: Thorium reads its own folder (`~/.config/thorium` on Linux), not Chrome's or Brave's.
    #[test]
    fn thorium_registers_where_it_reads() {
        let dir = tempfile::tempdir().unwrap();
        let host = dir.path().join(crate::HOST_BINARY_NAME);
        fs::write(&host, b"").unwrap();
        let unique = format!("Software\\PrismTestTh{}", std::process::id());
        let loc = Locations {
            manifest_dir: Some(dir.path().join("nm")),
            home: Some(dir.path().join("home")),
            registry_root: Some(unique.clone()),
        };
        let mut opts = RegisterOptions::new(&host);
        opts.browsers = vec![Browser::Thorium];
        opts.locations = loc.clone();
        let st = register(&opts).unwrap();
        assert!(st[0].registered && st[0].points_to_this_host, "{:?}", st[0]);
        assert_eq!(st[0].allowed, vec![chrome_origin(CHROME_EXTENSION_ID)]);
        let place = if cfg!(windows) {
            "Thorium\\NativeMessagingHosts"
        } else if cfg!(target_os = "macos") {
            "Thorium/NativeMessagingHosts"
        } else {
            "thorium/NativeMessagingHosts"
        };
        assert!(st[0].location.contains(place), "{}", st[0].location);
        assert_eq!("Thorium".parse::<Browser>().unwrap(), Browser::Thorium);
        let st = unregister(&[Browser::Thorium], &loc).unwrap();
        assert!(!st[0].registered, "{st:?}");
        #[cfg(windows)]
        {
            let _ =
                winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER).delete_subkey_all(&unique);
        }
    }

    /// Zen 1.18.6b+ and Firefox 147+ keep fresh profiles in `~/.config/zen` and
    /// `~/.config/mozilla/firefox` (no `~/.zen` / `~/.mozilla/firefox`). They still count as
    /// installed, so Repair (no explicit browsers) writes the manifest they read in
    /// `~/.mozilla/native-messaging-hosts`.
    #[cfg(target_os = "linux")]
    #[test]
    fn xdg_only_zen_and_firefox_are_detected_and_registered() {
        let dir = tempfile::tempdir().unwrap();
        let host = dir.path().join(crate::HOST_BINARY_NAME);
        fs::write(&host, b"").unwrap();
        let home = dir.path().join("home");
        let loc = Locations {
            manifest_dir: None,
            home: Some(home.clone()),
            registry_root: None,
        };
        let manifest = home
            .join(".mozilla/native-messaging-hosts")
            .join(format!("{HOST_NAME}.json"));
        let mut opts = RegisterOptions::new(&host);
        opts.locations = loc.clone();
        for profile in [".config/zen", ".config/mozilla/firefox"] {
            let _ = fs::remove_dir_all(&home);
            fs::create_dir_all(home.join(profile)).unwrap();
            fs::write(home.join(profile).join("profiles.ini"), "[General]\n").unwrap();
            register(&opts).unwrap();
            assert!(manifest.is_file(), "{profile}: manifest not written");
            let b = if profile.ends_with("zen") {
                Browser::Zen
            } else {
                Browser::Firefox
            };
            let st = &status(&[b], &host, &loc)[0];
            assert!(
                st.installed && st.registered && st.points_to_this_host,
                "{st:?}"
            );
        }
    }

    /// Brave Origin keeps its own folder (`~/.config/BraveSoftware/Brave-Origin`) and reads its
    /// NativeMessagingHosts from there; plain Brave's registration is unchanged.
    #[cfg(target_os = "linux")]
    #[test]
    fn brave_origin_is_detected_and_registered() {
        let dir = tempfile::tempdir().unwrap();
        let host = dir.path().join(crate::HOST_BINARY_NAME);
        fs::write(&host, b"").unwrap();
        let home = dir.path().join("home");
        let loc = Locations {
            manifest_dir: None,
            home: Some(home.clone()),
            registry_root: None,
        };
        let mut opts = RegisterOptions::new(&host);
        opts.locations = loc.clone();
        let brave = home.join(".config/BraveSoftware/Brave-Browser");
        let origin = home.join(".config/BraveSoftware/Brave-Origin");
        let manifest = |root: &Path| {
            root.join("NativeMessagingHosts")
                .join(format!("{HOST_NAME}.json"))
        };

        // Only Brave Origin: registered there, no Brave folder created.
        fs::create_dir_all(&origin).unwrap();
        fs::write(origin.join("Local State"), "{}").unwrap();
        register(&opts).unwrap();
        assert!(manifest(&origin).is_file());
        assert!(!brave.exists(), "nothing created for plain Brave");
        let st = &status(&[Browser::Brave], &host, &loc)[0];
        assert!(
            st.installed && st.registered && st.points_to_this_host,
            "{st:?}"
        );

        // Both: both folders get the manifest; unregistering removes both.
        fs::create_dir_all(&brave).unwrap();
        fs::write(brave.join("Local State"), "{}").unwrap();
        register(&opts).unwrap();
        assert!(manifest(&brave).is_file() && manifest(&origin).is_file());
        unregister(&[Browser::Brave], &loc).unwrap();
        assert!(!manifest(&brave).exists() && !manifest(&origin).exists());

        // Only plain Brave: as before, no Brave Origin folder.
        fs::remove_dir_all(&origin).unwrap();
        register(&opts).unwrap();
        assert!(manifest(&brave).is_file());
        assert!(!origin.exists());
    }

    /// Chrome Dev (and Beta/Canary) read native messaging manifests from their own profile
    /// dir, so a Dev-only install must be detected and get the manifest there.
    #[cfg(not(windows))]
    #[test]
    fn chrome_dev_channel_is_detected_and_registered() {
        let dir = tempfile::tempdir().unwrap();
        let host = dir.path().join(crate::HOST_BINARY_NAME);
        fs::write(&host, b"").unwrap();
        let home = dir.path().join("home");
        let loc = Locations {
            manifest_dir: None,
            home: Some(home.clone()),
            registry_root: None,
        };
        let (stable, dev) = if cfg!(target_os = "macos") {
            let google = home.join("Library/Application Support/Google");
            (google.join("Chrome"), google.join("Chrome Dev"))
        } else {
            (
                home.join(".config/google-chrome"),
                home.join(".config/google-chrome-unstable"),
            )
        };
        let manifest = |root: &Path| {
            root.join("NativeMessagingHosts")
                .join(format!("{HOST_NAME}.json"))
        };
        fs::create_dir_all(&dev).unwrap();
        fs::write(dev.join("Local State"), "{}").unwrap();
        let mut opts = RegisterOptions::new(&host);
        opts.locations = loc.clone();
        register(&opts).unwrap();
        assert!(manifest(&dev).is_file(), "Dev channel not registered");
        assert!(!stable.exists(), "nothing created for absent stable Chrome");
        let st = &status(&[Browser::Chrome], &host, &loc)[0];
        assert!(
            st.installed && st.registered && st.points_to_this_host,
            "{st:?}"
        );
        unregister(&[Browser::Chrome], &loc).unwrap();
        assert!(!manifest(&dev).exists());
    }

    /// Brave and Brave Origin Beta/Dev/Nightly channels each keep their own profile directory
    /// under `BraveSoftware/` and read native messaging manifests only from there.
    #[cfg(not(windows))]
    #[test]
    fn brave_origin_nightly_channel_is_detected_and_registered() {
        let dir = tempfile::tempdir().unwrap();
        let host = dir.path().join(crate::HOST_BINARY_NAME);
        fs::write(&host, b"").unwrap();
        let home = dir.path().join("home");
        let loc = Locations {
            manifest_dir: None,
            home: Some(home.clone()),
            registry_root: None,
        };
        let vendor = if cfg!(target_os = "macos") {
            home.join("Library/Application Support/BraveSoftware")
        } else {
            home.join(".config/BraveSoftware")
        };
        let stable = vendor.join("Brave-Browser");
        let origin_nightly = vendor.join("Brave-Origin-Nightly");
        let browser_nightly = vendor.join("Brave-Browser-Nightly");
        let manifest = |root: &Path| {
            root.join("NativeMessagingHosts")
                .join(format!("{HOST_NAME}.json"))
        };

        // Only Brave Origin Nightly installed: registered there without creating other dirs.
        fs::create_dir_all(&origin_nightly).unwrap();
        fs::write(origin_nightly.join("Local State"), "{}").unwrap();
        let mut opts = RegisterOptions::new(&host);
        opts.locations = loc.clone();
        register(&opts).unwrap();
        assert!(
            manifest(&origin_nightly).is_file(),
            "Brave Origin Nightly not registered"
        );
        assert!(!stable.exists(), "nothing created for absent stable Brave");
        let st = &status(&[Browser::Brave], &host, &loc)[0];
        assert!(
            st.installed && st.registered && st.points_to_this_host,
            "{st:?}"
        );

        // Both Nightly channels installed: both get manifests, unregister removes both.
        fs::create_dir_all(&browser_nightly).unwrap();
        fs::write(browser_nightly.join("Local State"), "{}").unwrap();
        register(&opts).unwrap();
        assert!(manifest(&origin_nightly).is_file() && manifest(&browser_nightly).is_file());
        unregister(&[Browser::Brave], &loc).unwrap();
        assert!(!manifest(&origin_nightly).exists() && !manifest(&browser_nightly).exists());
    }

    /// Ghost directories containing only `NativeMessagingHosts/` (created by other apps such as
    /// FDM) or `Crash Reports/` must never count as installed browsers or mask Snap installs.
    #[cfg(target_os = "linux")]
    #[test]
    fn ghost_native_messaging_dirs_are_not_detected_as_installed() {
        let dir = tempfile::tempdir().unwrap();
        let host = dir.path().join(crate::HOST_BINARY_NAME);
        fs::write(&host, b"").unwrap();
        let home = dir.path().join("home");
        let loc = Locations {
            manifest_dir: None,
            home: Some(home.clone()),
            registry_root: None,
        };
        // Simulate FDM creating NativeMessagingHosts for Chrome & Brave, plus CFT Crash Reports.
        let chrome_nmh = home.join(".config/google-chrome/NativeMessagingHosts");
        let brave_nmh = home.join(".config/BraveSoftware/Brave-Browser/NativeMessagingHosts");
        let cft_crash = home.join(".config/google-chrome-for-testing/Crash Reports");
        fs::create_dir_all(&chrome_nmh).unwrap();
        fs::create_dir_all(&brave_nmh).unwrap();
        fs::create_dir_all(&cft_crash).unwrap();
        fs::write(chrome_nmh.join("org.example.other.json"), "{}").unwrap();
        fs::write(brave_nmh.join("org.example.other.json"), "{}").unwrap();
        // Actual Snap Brave install.
        fs::create_dir_all(home.join("snap/brave/current")).unwrap();

        let chrome = &status(&[Browser::Chrome], &host, &loc)[0];
        assert!(!chrome.installed, "{chrome:?}");
        let cft = &status(&[Browser::ChromeForTesting], &host, &loc)[0];
        assert!(!cft.installed, "{cft:?}");
        let brave = &status(&[Browser::Brave], &host, &loc)[0];
        assert!(brave.installed && !brave.supported, "{brave:?}");
        assert_eq!(brave.sandbox, Some(SandboxKind::Snap));
    }

    /// Repair (`register` with empty browser list) cleans up stale `dev.prism.host.json` files
    /// from ghost non-installed browser dirs without touching third-party manifests or dirs
    /// shared by installed browsers.
    #[cfg(target_os = "linux")]
    #[test]
    fn repair_removes_stale_prism_manifests_from_ghost_dirs_without_touching_others() {
        let dir = tempfile::tempdir().unwrap();
        let host = dir.path().join(crate::HOST_BINARY_NAME);
        fs::write(&host, b"").unwrap();
        let home = dir.path().join("home");
        let loc = Locations {
            manifest_dir: None,
            home: Some(home.clone()),
            registry_root: None,
        };
        let chrome_nmh = home.join(".config/google-chrome/NativeMessagingHosts");
        let brave_nmh = home.join(".config/BraveSoftware/Brave-Browser/NativeMessagingHosts");
        fs::create_dir_all(&chrome_nmh).unwrap();
        fs::create_dir_all(&brave_nmh).unwrap();
        let fdm_chrome = chrome_nmh.join("org.freedownloadmanager.fdm5.cnh.json");
        let stale_chrome = chrome_nmh.join(format!("{HOST_NAME}.json"));
        let stale_brave = brave_nmh.join(format!("{HOST_NAME}.json"));
        fs::write(&fdm_chrome, "{}").unwrap();
        fs::write(&stale_chrome, "{}").unwrap();
        fs::write(&stale_brave, "{}").unwrap();
        // Snap Brave + Snap Firefox installed.
        fs::create_dir_all(home.join("snap/brave/current")).unwrap();
        fs::create_dir_all(home.join("snap/firefox/current")).unwrap();

        let mut opts = RegisterOptions::new(&host);
        opts.locations = loc.clone();
        let st = register(&opts).unwrap();
        assert!(!stale_chrome.exists(), "stale Chrome manifest not cleaned");
        assert!(!stale_brave.exists(), "stale Brave manifest not cleaned");
        assert!(fdm_chrome.exists(), "third-party manifest must be untouched");
        assert!(
            home.join(format!(".mozilla/native-messaging-hosts/{HOST_NAME}.json"))
                .is_file(),
            "Snap Firefox manifest must be preserved"
        );
        let chrome = st.iter().find(|s| s.browser == Browser::Chrome).unwrap();
        assert!(!chrome.installed && !chrome.registered, "{chrome:?}");
        let brave = st.iter().find(|s| s.browser == Browser::Brave).unwrap();
        assert!(
            brave.installed && !brave.supported && brave.sandbox == Some(SandboxKind::Snap),
            "{brave:?}"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn snap_binary_and_wrapper_are_excluded_from_native_detection() {
        assert!(platform::is_sandboxed_exec(Path::new("/snap/bin/brave")));
        assert!(platform::is_sandboxed_exec(Path::new(
            "/var/lib/flatpak/exports/bin/com.brave.Browser"
        )));
        let dir = tempfile::tempdir().unwrap();
        let wrapper = dir.path().join("chromium-browser");
        fs::write(&wrapper, "#!/bin/sh\nexec /snap/bin/chromium \"$@\"\n").unwrap();
        assert!(platform::is_sandboxed_exec(&wrapper));
        let real = dir.path().join("brave-browser");
        fs::write(&real, "#!/bin/sh\nexec /opt/brave.com/brave/brave \"$@\"\n").unwrap();
        assert!(!platform::is_sandboxed_exec(&real));
    }
}
