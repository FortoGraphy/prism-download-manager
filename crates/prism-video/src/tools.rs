//! Locating, installing (SHA-256 verified) and updating yt-dlp, ffmpeg/ffprobe and deno.
//!
//! Resolution order per tool: custom path → managed copy in `tools_dir` → system `PATH` → missing.
//! On a phone ([`VideoOptions::phone`]) only the custom path counts: the tools come with the app
//! and are never installed or updated.
//!
//! Sources:
//! * yt-dlp — GitHub releases of `yt-dlp/yt-dlp` (stable) or `yt-dlp/yt-dlp-nightly-builds`
//!   (nightly), verified against that same release's `SHA2-256SUMS`.
//! * deno — `denoland/deno` latest release `deno-<triple>.zip`, verified with `<asset>.sha256sum`.
//! * ffmpeg + ffprobe — Windows/Linux: BtbN `FFmpeg-Builds` `latest` (`checksums.sha256`);
//!   macOS: static builds from `ffmpeg.martin-riedl.de` (per-file `.sha256`).

use std::collections::HashMap;
use std::fmt;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use crate::error::{Result, VideoError};
use crate::model::{UpdateChannel, VideoOptions};
use crate::process;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Tool {
    YtDlp,
    Ffmpeg,
    Ffprobe,
    Deno,
}

impl Tool {
    pub const ALL: [Tool; 4] = [Tool::YtDlp, Tool::Ffmpeg, Tool::Ffprobe, Tool::Deno];

    pub fn name(self) -> &'static str {
        match self {
            Tool::YtDlp => "yt-dlp",
            Tool::Ffmpeg => "ffmpeg",
            Tool::Ffprobe => "ffprobe",
            Tool::Deno => "deno",
        }
    }

    /// File name of the executable on this OS (`yt-dlp.exe`, `ffmpeg` ...).
    pub fn exe_name(self) -> String {
        format!("{}{}", self.name(), std::env::consts::EXE_SUFFIX)
    }
}

impl fmt::Display for Tool {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ToolSource {
    /// Downloaded and verified by Prism into the tools directory.
    Managed,
    /// Found on `PATH`.
    System,
    /// Path configured by the user.
    Custom,
    Missing,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolInfo {
    pub tool: Tool,
    pub path: Option<PathBuf>,
    pub version: Option<String>,
    pub source: ToolSource,
    /// Hint for the UI (why missing, how to install, custom path invalid ...).
    pub message: Option<String>,
}

impl ToolInfo {
    pub fn is_available(&self) -> bool {
        self.source != ToolSource::Missing && self.path.is_some()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolStatus {
    pub yt_dlp: ToolInfo,
    pub ffmpeg: ToolInfo,
    pub ffprobe: ToolInfo,
    pub deno: ToolInfo,
}

impl ToolStatus {
    pub fn get(&self, tool: Tool) -> &ToolInfo {
        match tool {
            Tool::YtDlp => &self.yt_dlp,
            Tool::Ffmpeg => &self.ffmpeg,
            Tool::Ffprobe => &self.ffprobe,
            Tool::Deno => &self.deno,
        }
    }

    /// yt-dlp and ffmpeg are present (deno is optional but recommended for YouTube).
    pub fn ready(&self) -> bool {
        self.yt_dlp.is_available() && self.ffmpeg.is_available()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ToolPhase {
    Resolving,
    Downloading,
    Verifying,
    Extracting,
    Installed,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolProgress {
    pub tool: Tool,
    pub phase: ToolPhase,
    pub downloaded: u64,
    pub total: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum UpdateOutcome {
    UpToDate {
        version: Option<String>,
    },
    Updated {
        from: Option<String>,
        to: Option<String>,
    },
    /// yt-dlp comes from PATH or a custom location; Prism does not touch it.
    #[serde(rename_all = "camelCase")]
    NotManaged {
        source: ToolSource,
        path: Option<PathBuf>,
    },
}

pub(crate) type ProgressFn<'a> = &'a (dyn Fn(ToolProgress) + Send + Sync);

// ---------------------------------------------------------------------------
// Resolution
// ---------------------------------------------------------------------------

pub(crate) fn managed_path(tools_dir: &Path, tool: Tool) -> PathBuf {
    if tool == Tool::YtDlp
        && let Some(exe) = ytdlp_unpacked_exe(tools_dir)
    {
        return exe;
    }
    legacy_path(tools_dir, tool)
}

/// The single-file location (`tools/yt-dlp.exe`, `tools/deno`, ...).
fn legacy_path(tools_dir: &Path, tool: Tool) -> PathBuf {
    tools_dir.join(tool.exe_name())
}

/// `tools/yt-dlp.json`: the unpacked yt-dlp build in use (see [`install_ytdlp_unpacked`]).
const YTDLP_MARKER: &str = "yt-dlp.json";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct YtDlpInstall {
    /// Folder inside `tools/` (`yt-dlp-<tag>`).
    pub dir: String,
    /// Executable inside it (`yt-dlp.exe`, `yt-dlp_macos`, `yt-dlp_linux`).
    pub exe: String,
    /// SHA-256 of the release archive it came from (what updates compare).
    pub sha256: String,
    pub tag: String,
}

/// A plain file / folder name: no separators, `..` or drive prefixes.
fn plain_name(s: &str) -> bool {
    !s.is_empty() && s != "." && s != ".." && !s.contains(['/', '\\', ':'])
}

pub(crate) fn ytdlp_install(tools_dir: &Path) -> Option<YtDlpInstall> {
    let text = std::fs::read_to_string(tools_dir.join(YTDLP_MARKER)).ok()?;
    let m: YtDlpInstall = serde_json::from_str(&text).ok()?;
    (plain_name(&m.dir) && plain_name(&m.exe)).then_some(m)
}

fn ytdlp_unpacked_exe(tools_dir: &Path) -> Option<PathBuf> {
    let m = ytdlp_install(tools_dir)?;
    let exe = tools_dir.join(&m.dir).join(&m.exe);
    exe.is_file().then_some(exe)
}

/// Search `PATH` for an executable.
pub fn which(exe_name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(exe_name))
        .find(|p| p.is_file())
}

/// The name of QuickJS's program.
pub(crate) const QUICKJS: &str = "qjs";

/// Whether `path` is QuickJS (in Deno's place).
pub(crate) fn is_quickjs(path: &Path) -> bool {
    path.file_stem().is_some_and(|s| s == QUICKJS)
}

fn custom_path(tool: Tool, opts: &VideoOptions) -> Option<PathBuf> {
    let p = match tool {
        Tool::YtDlp => opts.ytdlp_path.clone(),
        Tool::Ffmpeg => opts.ffmpeg_path.clone(),
        Tool::Ffprobe => opts.ffmpeg_path.as_ref().map(|p| {
            if p.is_dir() {
                p.join(Tool::Ffprobe.exe_name())
            } else {
                p.with_file_name(Tool::Ffprobe.exe_name())
            }
        }),
        // A phone app has QuickJS in Deno's place, next to its yt-dlp.
        Tool::Deno => opts.deno_path.clone().or_else(|| {
            let ytdlp = opts.ytdlp_path.as_ref().filter(|_| opts.phone)?;
            Some(ytdlp.with_file_name(format!("{QUICKJS}{}", std::env::consts::EXE_SUFFIX)))
        }),
    }?;
    if p.as_os_str().is_empty() {
        return None;
    }
    Some(if p.is_dir() {
        p.join(tool.exe_name())
    } else {
        p
    })
}

/// A phone app carries its tools inside and never downloads anything that runs.
pub(crate) fn may_install(phone: bool) -> Result<()> {
    if phone || crate::model::PHONE {
        return Err(VideoError::Unsupported(
            "the tools come with the app and can't be downloaded".into(),
        ));
    }
    Ok(())
}

/// Resolve a tool without running it.
pub(crate) fn resolve(
    tool: Tool,
    tools_dir: &Path,
    opts: &VideoOptions,
) -> (Option<PathBuf>, ToolSource, Option<String>) {
    let mut message = None;
    if let Some(p) = custom_path(tool, opts) {
        if p.is_file() || prism_engine::toolhost::is_in_app(&p) {
            return (Some(p), ToolSource::Custom, None);
        }
        if opts.phone {
            let message = format!("missing from the app: {}", p.display());
            return (None, ToolSource::Missing, Some(message));
        }
        message = Some(format!(
            "custom path {} not found; using fallback",
            p.display()
        ));
    }
    if opts.phone {
        let message = "missing from the app".to_string();
        return (None, ToolSource::Missing, Some(message));
    }
    let managed = managed_path(tools_dir, tool);
    if managed.is_file() {
        return (Some(managed), ToolSource::Managed, message);
    }
    if let Some(p) = which(&tool.exe_name()) {
        return (Some(p), ToolSource::System, message);
    }
    let hint = match tool {
        Tool::Deno => "not installed — needed by yt-dlp for full YouTube support",
        Tool::Ffmpeg | Tool::Ffprobe if cfg!(target_os = "macos") => {
            "not installed — click Install, or run `brew install ffmpeg`"
        }
        _ => "not installed",
    };
    (
        None,
        ToolSource::Missing,
        Some(
            message
                .map(|m| format!("{m}; {hint}"))
                .unwrap_or_else(|| hint.to_string()),
        ),
    )
}

pub fn parse_version(tool: Tool, stdout: &str) -> Option<String> {
    let first = stdout.lines().map(str::trim).find(|l| !l.is_empty())?;
    match tool {
        Tool::YtDlp => Some(first.to_string()),
        // "ffmpeg version 9.0.1-full_build-www.gyan.dev Copyright (c) ..."
        Tool::Ffmpeg | Tool::Ffprobe => {
            let mut it = first.split_whitespace();
            while let Some(w) = it.next() {
                if w == "version" {
                    return it.next().map(str::to_string);
                }
            }
            Some(first.to_string())
        }
        // "deno 2.9.7 (stable, release, x86_64-pc-windows-msvc)", or "QuickJS-ng version 0.18.0"
        Tool::Deno => first
            .split_whitespace()
            .skip(1)
            .find(|w| *w != "version")
            .map(str::to_string),
    }
}

/// Cache of `(path) -> (mtime, len, version)` so repeated status queries don't spawn processes.
type VersionKey = (Option<SystemTime>, u64, String);

/// What tells one build of a tool from another. A tool inside the app never changes while it runs.
fn file_key(path: &Path) -> Option<(Option<SystemTime>, u64)> {
    if prism_engine::toolhost::is_in_app(path) {
        return Some((None, 0));
    }
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok(), meta.len()))
}

#[derive(Default)]
pub(crate) struct VersionCache(
    std::sync::Mutex<HashMap<PathBuf, VersionKey>>,
    Option<SavedVersions>,
);

/// The versions of a phone app's tools, kept between its starts: asking yt-dlp takes seconds
/// there, and the answer only changes when the app is updated.
struct SavedVersions(PathBuf);

/// Held while [`SavedVersions`] reads or writes its file, and while a new service tidies up the
/// tools folder: it would take the half-written file for a leftover, and of two services that
/// save at once the second would write the file without what the first one added.
static SAVING: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn saving() -> std::sync::MutexGuard<'static, ()> {
    SAVING.lock().unwrap_or_else(|e| e.into_inner())
}

impl SavedVersions {
    /// What tells this copy of a tool from another version's: where it really is (Android's
    /// library folder has a new name after every update, and its files no useful date), its date
    /// and its size. For a tool inside the app, those of the app's own program.
    fn id(path: &Path) -> Option<String> {
        let real = if prism_engine::toolhost::is_in_app(path) {
            std::env::current_exe().ok()?
        } else {
            path.to_path_buf()
        };
        let real = std::fs::canonicalize(real).ok()?;
        let meta = std::fs::metadata(&real).ok()?;
        let changed = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_millis());
        Some(format!("{}|{changed}|{}", real.display(), meta.len()))
    }

    /// Tool → (id, version).
    fn read(&self) -> HashMap<String, (String, String)> {
        std::fs::read(&self.0)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    fn get(&self, tool: Tool, path: &Path) -> Option<String> {
        let id = Self::id(path)?;
        let _one = saving();
        let (saved, version) = self.read().remove(tool.name())?;
        (saved == id).then_some(version)
    }

    fn set(&self, tool: Tool, path: &Path, version: &str) {
        let Some(id) = Self::id(path) else { return };
        let _one = saving();
        let mut all = self.read();
        all.insert(tool.name().into(), (id, version.into()));
        let write = || {
            let dir = self.0.parent()?;
            std::fs::create_dir_all(dir).ok()?;
            let tmp = temp_path(dir, "versions");
            std::fs::write(&tmp, serde_json::to_vec(&all).ok()?).ok()?;
            std::fs::rename(&tmp, &self.0).ok()
        };
        if write().is_none() {
            tracing::debug!("the tools' versions weren't saved");
        }
    }
}

impl VersionCache {
    /// For a phone app: the versions are also kept in `tools_dir` for its next start.
    pub fn saved_in(tools_dir: &Path) -> VersionCache {
        VersionCache(
            Default::default(),
            Some(SavedVersions(tools_dir.join("versions.json"))),
        )
    }

    fn remember(&self, path: &Path, key: (Option<SystemTime>, u64), version: &str) {
        if let Ok(mut map) = self.0.lock() {
            map.insert(path.to_path_buf(), (key.0, key.1, version.to_string()));
        }
    }

    /// The version found earlier for this file, if it hasn't changed since.
    pub fn known(&self, path: &Path) -> Option<String> {
        let key = file_key(path)?;
        let map = self.0.lock().ok()?;
        let (m, l, v) = map.get(path)?;
        ((*m, *l) == key).then(|| v.clone())
    }

    pub async fn version(&self, tool: Tool, path: &Path) -> Option<String> {
        let key = file_key(path)?;
        if let Some((m, l, v)) = self.0.lock().ok()?.get(path)
            && (*m, *l) == key
        {
            return Some(v.clone());
        }
        if let Some(v) = self.1.as_ref().and_then(|s| s.get(tool, path)) {
            self.remember(path, key, &v);
            return Some(v);
        }
        let quickjs = tool == Tool::Deno && is_quickjs(path);
        if quickjs && prism_engine::toolhost::is_in_app(path) {
            // A part of yt-dlp there, not a tool that can be asked.
            return None;
        }
        let flag = match tool {
            Tool::Ffmpeg | Tool::Ffprobe => "-version",
            // It says its version above its help, and ends with an error code.
            Tool::Deno if quickjs => "--help",
            _ => "--version",
        };
        let out = process::run_capture(tool, path, [flag], Duration::from_secs(60))
            .await
            .ok()?;
        if !out.status.success() && !quickjs {
            return None;
        }
        let v = parse_version(tool, &String::from_utf8_lossy(&out.stdout))?;
        self.remember(path, key, &v);
        if let Some(saved) = &self.1 {
            saved.set(tool, path, &v);
        }
        Some(v)
    }
}

/// The first yt-dlp with `--js-runtimes` (and the external JavaScript runtime YouTube has
/// needed since).
pub const JS_RUNTIMES_SINCE: &str = "2025.11.12";

/// Whether a yt-dlp of this version knows `--js-runtimes`. An older one, like a Linux
/// distribution's package, stops on that option (#43). An unknown version counts as yes.
pub fn version_knows_js_runtimes(version: Option<&str>) -> bool {
    let Some(v) = version.map(str::trim) else {
        return true;
    };
    let date = v.get(..10).unwrap_or("");
    let is_date = date.len() == 10
        && date.bytes().enumerate().all(|(i, b)| {
            if i == 4 || i == 7 {
                b == b'.'
            } else {
                b.is_ascii_digit()
            }
        });
    !is_date || date >= JS_RUNTIMES_SINCE
}

pub(crate) async fn tool_info(
    tool: Tool,
    tools_dir: &Path,
    opts: &VideoOptions,
    cache: &VersionCache,
) -> ToolInfo {
    let (path, source, message) = resolve(tool, tools_dir, opts);
    let version = match &path {
        Some(p) => cache.version(tool, p).await,
        None => None,
    };
    ToolInfo {
        tool,
        path,
        version,
        source,
        message,
    }
}

// ---------------------------------------------------------------------------
// Checksums
// ---------------------------------------------------------------------------

fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Parse a GNU-style checksum list (`<hex>  <name>` or `<hex> *<name>`) into `name -> lowercase hex`.
pub fn parse_checksums(text: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        let Some((hash, rest)) = line.split_once(char::is_whitespace) else {
            continue;
        };
        if !is_sha256_hex(hash) {
            continue;
        }
        let name = rest.trim().trim_start_matches('*').trim();
        // Accept paths ("./bin/x") by keeping the last component as well.
        let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
        map.insert(name.to_string(), hash.to_ascii_lowercase());
        map.entry(base.to_string())
            .or_insert_with(|| hash.to_ascii_lowercase());
    }
    map
}

/// Extract the hash from a single-file checksum (`<hex>  name`, a bare hex string, or
/// PowerShell `Get-FileHash` list output with `Hash : <HEX>` as deno publishes for Windows).
pub fn parse_single_checksum(text: &str) -> Option<String> {
    text.split(|c: char| c.is_whitespace() || c == ':' || c == '*')
        .find(|t| is_sha256_hex(t))
        .map(|t| t.to_ascii_lowercase())
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(s, "{b:02x}");
    }
    s
}

/// SHA-256 of a file (blocking; call from `spawn_blocking`).
pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex(&h.finalize()))
}

// ---------------------------------------------------------------------------
// Release assets per platform
// ---------------------------------------------------------------------------

pub(crate) fn ytdlp_repo(channel: UpdateChannel) -> &'static str {
    match channel {
        UpdateChannel::Stable => "yt-dlp/yt-dlp",
        UpdateChannel::Nightly => "yt-dlp/yt-dlp-nightly-builds",
    }
}

pub fn ytdlp_asset() -> Option<&'static str> {
    use std::env::consts::{ARCH, OS};
    Some(match (OS, ARCH) {
        ("windows", "x86_64") => "yt-dlp.exe",
        ("windows", "aarch64") => "yt-dlp_arm64.exe",
        ("windows", "x86") => "yt-dlp_x86.exe",
        ("linux", "x86_64") => "yt-dlp_linux",
        ("linux", "aarch64") => "yt-dlp_linux_aarch64",
        ("macos", _) => "yt-dlp_macos",
        _ => return None,
    })
}

/// Unpacked ("onedir") yt-dlp build for this platform. It starts without first unpacking
/// itself into a temp folder on every run: ~0.4 s instead of ~1.1 s on Windows, and much less
/// than the single file on macOS, which checks each unpacked library again on every run.
pub fn ytdlp_unpacked_asset() -> Option<&'static str> {
    use std::env::consts::{ARCH, OS};
    Some(match (OS, ARCH) {
        ("windows", "x86_64") => "yt-dlp_win.zip",
        ("windows", "aarch64") => "yt-dlp_win_arm64.zip",
        ("windows", "x86") => "yt-dlp_win_x86.zip",
        ("linux", "x86_64") => "yt-dlp_linux.zip",
        ("linux", "aarch64") => "yt-dlp_linux_aarch64.zip",
        ("macos", _) => "yt-dlp_macos.zip",
        _ => return None,
    })
}

pub fn deno_asset() -> Option<String> {
    use std::env::consts::{ARCH, OS};
    let triple = match (OS, ARCH) {
        ("windows", "x86_64") => "x86_64-pc-windows-msvc",
        ("windows", "aarch64") => "aarch64-pc-windows-msvc",
        ("linux", "x86_64") => "x86_64-unknown-linux-gnu",
        ("linux", "aarch64") => "aarch64-unknown-linux-gnu",
        ("macos", "x86_64") => "x86_64-apple-darwin",
        ("macos", "aarch64") => "aarch64-apple-darwin",
        _ => return None,
    };
    Some(format!("deno-{triple}.zip"))
}

/// BtbN FFmpeg-Builds asset for this platform (Windows/Linux only).
pub fn btbn_asset() -> Option<&'static str> {
    use std::env::consts::{ARCH, OS};
    Some(match (OS, ARCH) {
        ("windows", "x86_64") => "ffmpeg-master-latest-win64-gpl.zip",
        ("windows", "aarch64") => "ffmpeg-master-latest-winarm64-gpl.zip",
        ("linux", "x86_64") => "ffmpeg-master-latest-linux64-gpl.tar.xz",
        ("linux", "aarch64") => "ffmpeg-master-latest-linuxarm64-gpl.tar.xz",
        _ => return None,
    })
}

const GITHUB: &str = "https://github.com";
const MARTIN_RIEDL: &str = "https://ffmpeg.martin-riedl.de";

fn release_url(repo: &str, tag: &str, asset: &str) -> String {
    format!("{GITHUB}/{repo}/releases/download/{tag}/{asset}")
}

/// Extract the tag from a `.../releases/tag/<tag>` URL.
pub fn tag_from_location(location: &str) -> Option<String> {
    let idx = location.find("/releases/tag/")?;
    let tag = &location[idx + "/releases/tag/".len()..];
    let tag = tag.split(['?', '#']).next()?.trim_end_matches('/');
    (!tag.is_empty()).then(|| tag.to_string())
}

// ---------------------------------------------------------------------------
// HTTP
// ---------------------------------------------------------------------------

/// A client for what a video needs besides its streams (subtitles, thumbnails): any address.
pub(crate) fn http_client(opts: &VideoOptions, follow_redirects: bool) -> Result<reqwest::Client> {
    build_http_client(opts, follow_redirects, false)
}

fn build_http_client(
    opts: &VideoOptions,
    follow_redirects: bool,
    https_only: bool,
) -> Result<reqwest::Client> {
    let mut b = reqwest::Client::builder()
        .user_agent(concat!(
            "Prism/",
            env!("CARGO_PKG_VERSION"),
            " (prism-video)"
        ))
        .https_only(https_only)
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(60));
    if !follow_redirects {
        b = b.redirect(reqwest::redirect::Policy::none());
    }
    if let Some(p) = &opts.proxy {
        b = b.proxy(reqwest::Proxy::all(p.as_str())?);
    }
    Ok(b.build()?)
}

/// A redirect followed by hand on the way to a tool (a release's tag, a build's address), as an
/// absolute address. Like every request for a tool, it stays on https (GHSA-p4jr-mgjh-7vfr):
/// the checksum comes from the same place as the program, so a plain http hop would let anyone
/// on the way hand over both. It also stays on the site it was asked on (GitHub's tag pages are
/// on github.com, ffmpeg.martin-riedl.de sends to its own /download/). The site, not the host,
/// so a source that moves its files to another of its own hosts keeps working.
pub(crate) fn checked_redirect(from: &str, location: &str) -> Result<url::Url> {
    let base = url::Url::parse(from).map_err(|e| VideoError::Other(e.to_string()))?;
    let to = base
        .join(location)
        .map_err(|e| VideoError::Other(e.to_string()))?;
    if to.scheme() != "https" {
        return Err(VideoError::Other(format!(
            "{from}: refusing to follow a redirect to {to} (not https)"
        )));
    }
    if !crate::site::same_site(base.as_str(), to.as_str()) {
        return Err(VideoError::Other(format!(
            "{from}: refusing to follow a redirect to another site ({to})"
        )));
    }
    Ok(to)
}

/// The client for Prism's own tools (yt-dlp, deno, ffmpeg): https only, redirects included
/// (GitHub's to its asset host are https).
pub(crate) struct Http {
    pub client: reqwest::Client,
    pub no_redirect: reqwest::Client,
}

impl Http {
    pub fn new(opts: &VideoOptions) -> Result<Http> {
        Ok(Http {
            client: build_http_client(opts, true, true)?,
            no_redirect: build_http_client(opts, false, true)?,
        })
    }

    /// Resolve `releases/latest` to a concrete tag so the checksum file and the
    /// asset are guaranteed to come from the same release.
    pub async fn latest_tag(&self, repo: &str) -> Result<String> {
        let url = format!("{GITHUB}/{repo}/releases/latest");
        let resp = self.no_redirect.get(&url).send().await?;
        let loc = resp
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string)
            .ok_or_else(|| {
                VideoError::Other(format!(
                    "{url}: no redirect to a release tag (status {})",
                    resp.status()
                ))
            })?;
        let to = checked_redirect(&url, &loc)?;
        tag_from_location(to.as_str())
            .ok_or_else(|| VideoError::Other(format!("cannot parse release tag from {loc}")))
    }

    /// Follow one redirect manually and return the absolute target URL.
    pub async fn redirect_target(&self, url: &str) -> Result<String> {
        let resp = self.no_redirect.get(url).send().await?;
        let status = resp.status();
        let loc = resp
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| VideoError::HttpStatus {
                status: status.as_u16(),
                url: url.to_string(),
            })?;
        Ok(checked_redirect(url, loc)?.to_string())
    }

    pub async fn text(&self, url: &str) -> Result<String> {
        let resp = self.client.get(url).send().await?;
        if !resp.status().is_success() {
            return Err(VideoError::HttpStatus {
                status: resp.status().as_u16(),
                url: url.to_string(),
            });
        }
        Ok(resp.text().await?)
    }

    /// Stream `url` into `dest`, hashing on the fly; verify against `expected_sha256`.
    pub async fn download_verified(
        &self,
        tool: Tool,
        url: &str,
        dest: &Path,
        expected_sha256: &str,
        progress: ProgressFn<'_>,
    ) -> Result<()> {
        let resp = self.client.get(url).send().await?;
        if !resp.status().is_success() {
            return Err(VideoError::HttpStatus {
                status: resp.status().as_u16(),
                url: url.to_string(),
            });
        }
        let total = resp.content_length();
        let mut file = tokio::fs::File::create(dest).await?;
        let mut hasher = Sha256::new();
        let mut downloaded = 0u64;
        let mut last_report = 0u64;
        progress(ToolProgress {
            tool,
            phase: ToolPhase::Downloading,
            downloaded: 0,
            total,
        });
        let mut stream = resp.bytes_stream();
        let res: Result<()> = async {
            while let Some(chunk) = stream.next().await {
                let chunk = chunk?;
                file.write_all(&chunk).await?;
                hasher.update(&chunk);
                downloaded += chunk.len() as u64;
                if downloaded - last_report >= 256 * 1024 {
                    last_report = downloaded;
                    progress(ToolProgress {
                        tool,
                        phase: ToolPhase::Downloading,
                        downloaded,
                        total,
                    });
                }
            }
            file.flush().await?;
            file.sync_all().await?;
            Ok(())
        }
        .await;
        drop(file);
        if let Err(e) = res {
            let _ = tokio::fs::remove_file(dest).await;
            return Err(e);
        }
        progress(ToolProgress {
            tool,
            phase: ToolPhase::Verifying,
            downloaded,
            total,
        });
        let actual = hex(&hasher.finalize());
        if !actual.eq_ignore_ascii_case(expected_sha256) {
            let _ = tokio::fs::remove_file(dest).await;
            return Err(VideoError::ChecksumMismatch {
                file: url.rsplit('/').next().unwrap_or(url).to_string(),
                expected: expected_sha256.to_string(),
                actual,
            });
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Filesystem helpers
// ---------------------------------------------------------------------------

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Unique temp path inside `dir` (same volume as the final file → atomic rename).
pub(crate) fn temp_path(dir: &Path, stem: &str) -> PathBuf {
    let n = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    dir.join(format!(".{stem}.{}-{nanos}-{n}.part", std::process::id()))
}

fn make_executable(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))?;
    }
    #[cfg(target_os = "macos")]
    {
        // Best effort: files we download ourselves are normally not quarantined.
        let _ = std::process::Command::new("xattr")
            .args(["-d", "com.apple.quarantine"])
            .arg(path)
            .output();
    }
    let _ = path;
    Ok(())
}

/// Atomically move `tmp` over `dest`. On Windows a running executable cannot be
/// replaced but can be renamed, so fall back to moving the old file aside.
pub(crate) fn atomic_replace(tmp: &Path, dest: &Path) -> std::io::Result<()> {
    make_executable(tmp)?;
    match std::fs::rename(tmp, dest) {
        Ok(()) => Ok(()),
        Err(e) if dest.exists() => {
            let old = dest.with_extension(format!(
                "old-{}",
                TMP_COUNTER.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::rename(dest, &old).map_err(|_| e)?;
            std::fs::rename(tmp, dest)?;
            let _ = std::fs::remove_file(&old);
            Ok(())
        }
        Err(e) => Err(e),
    }
}

/// Remove leftovers (`.old-*` from replaced executables, stale `.part` files and folders,
/// yt-dlp builds no longer in use).
pub(crate) fn cleanup_tools_dir(dir: &Path) {
    let _one = saving();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name.contains(".old-") || (name.starts_with('.') && name.ends_with(".part")) {
            if e.path().is_dir() {
                let _ = std::fs::remove_dir_all(e.path());
            } else {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    remove_unused_ytdlp(dir);
}

// ---------------------------------------------------------------------------
// Archive extraction (blocking)
// ---------------------------------------------------------------------------

/// Extract the entries whose file name is in `wanted` from a zip into `out_dir`
/// (as temp files). Returns `name -> temp path`.
pub(crate) fn extract_zip(
    archive: &Path,
    wanted: &[String],
    out_dir: &Path,
) -> Result<HashMap<String, PathBuf>> {
    let file = std::fs::File::open(archive)?;
    let mut zip = zip::ZipArchive::new(std::io::BufReader::new(file))
        .map_err(|e| VideoError::Archive(e.to_string()))?;
    let mut found = HashMap::new();
    for i in 0..zip.len() {
        let mut entry = zip
            .by_index(i)
            .map_err(|e| VideoError::Archive(e.to_string()))?;
        if entry.is_dir() {
            continue;
        }
        let Some(path) = entry.enclosed_name() else {
            continue;
        };
        let Some(base) = path.file_name().map(|s| s.to_string_lossy().to_string()) else {
            continue;
        };
        if !wanted.contains(&base) || found.contains_key(&base) {
            continue;
        }
        let tmp = temp_path(out_dir, &base);
        let mut out = std::fs::File::create(&tmp)?;
        std::io::copy(&mut entry, &mut out)?;
        out.sync_all()?;
        found.insert(base, tmp);
    }
    Ok(found)
}

/// Same as [`extract_zip`] for `.tar.xz`.
pub(crate) fn extract_tar_xz(
    archive: &Path,
    wanted: &[String],
    out_dir: &Path,
) -> Result<HashMap<String, PathBuf>> {
    let file = std::fs::File::open(archive)?;
    let xz = lzma_rust2::XzReader::new(std::io::BufReader::with_capacity(1 << 20, file), true);
    let mut tar = tar::Archive::new(xz);
    let mut found = HashMap::new();
    for entry in tar
        .entries()
        .map_err(|e| VideoError::Archive(e.to_string()))?
    {
        let mut entry = entry.map_err(|e| VideoError::Archive(e.to_string()))?;
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let path = entry
            .path()
            .map_err(|e| VideoError::Archive(e.to_string()))?
            .into_owned();
        let Some(base) = path.file_name().map(|s| s.to_string_lossy().to_string()) else {
            continue;
        };
        if !wanted.contains(&base) || found.contains_key(&base) {
            continue;
        }
        let tmp = temp_path(out_dir, &base);
        let mut out = std::fs::File::create(&tmp)?;
        std::io::copy(&mut entry, &mut out)?;
        out.sync_all()?;
        found.insert(base, tmp);
        if found.len() == wanted.len() {
            break;
        }
    }
    Ok(found)
}

fn install_extracted(
    found: HashMap<String, PathBuf>,
    wanted: &[String],
    tools_dir: &Path,
) -> Result<()> {
    for name in wanted {
        if !found.contains_key(name) {
            for p in found.values() {
                let _ = std::fs::remove_file(p);
            }
            return Err(VideoError::Archive(format!("{name} not found in archive")));
        }
    }
    for (name, tmp) in found {
        atomic_replace(&tmp, &tools_dir.join(&name))?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Installers
// ---------------------------------------------------------------------------

/// A yt-dlp release asset with its published SHA-256.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReleaseAsset {
    pub url: String,
    pub sha256: String,
}

/// Latest yt-dlp release of a channel: the unpacked build when the release has one for this
/// platform, and the single file (fallback, and the build used where there is no unpacked one).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct YtDlpRelease {
    pub tag: String,
    pub unpacked: Option<ReleaseAsset>,
    pub single: Option<ReleaseAsset>,
}

impl YtDlpRelease {
    /// SHA-256 of the asset Prism installs (what an update compares with the installed one).
    pub fn preferred_sha256(&self) -> Option<&str> {
        self.unpacked
            .as_ref()
            .or(self.single.as_ref())
            .map(|a| a.sha256.as_str())
    }
}

pub(crate) async fn ytdlp_latest(http: &Http, channel: UpdateChannel) -> Result<YtDlpRelease> {
    let repo = ytdlp_repo(channel);
    let tag = http.latest_tag(repo).await?;
    let sums = parse_checksums(&http.text(&release_url(repo, &tag, "SHA2-256SUMS")).await?);
    let asset = |name: Option<&str>| {
        let name = name?;
        sums.get(name).map(|sha| ReleaseAsset {
            url: release_url(repo, &tag, name),
            sha256: sha.clone(),
        })
    };
    let rel = YtDlpRelease {
        unpacked: asset(ytdlp_unpacked_asset()),
        single: asset(ytdlp_asset()),
        tag: tag.clone(),
    };
    if rel.unpacked.is_none() && rel.single.is_none() {
        return Err(match ytdlp_asset() {
            Some(a) => VideoError::ChecksumMissing(a.into()),
            None => VideoError::Unsupported("no yt-dlp build for this platform".into()),
        });
    }
    Ok(rel)
}

/// SHA-256 of the installed managed yt-dlp's release asset (the archive for an unpacked build,
/// the file itself for a single-file one), to compare with [`YtDlpRelease::preferred_sha256`].
pub(crate) fn installed_ytdlp_sha256(tools_dir: &Path) -> Option<String> {
    if let Some(m) = ytdlp_install(tools_dir)
        && tools_dir.join(&m.dir).join(&m.exe).is_file()
    {
        return Some(m.sha256);
    }
    sha256_file(&legacy_path(tools_dir, Tool::YtDlp)).ok()
}

pub(crate) async fn install_ytdlp(
    http: &Http,
    tools_dir: &Path,
    channel: UpdateChannel,
    progress: ProgressFn<'_>,
) -> Result<PathBuf> {
    may_install(false)?;
    progress(ToolProgress {
        tool: Tool::YtDlp,
        phase: ToolPhase::Resolving,
        downloaded: 0,
        total: None,
    });
    let rel = ytdlp_latest(http, channel).await?;
    install_ytdlp_release(http, tools_dir, &rel, progress).await
}

/// Install a resolved release: the unpacked build, else (or when that fails) the single file.
pub(crate) async fn install_ytdlp_release(
    http: &Http,
    tools_dir: &Path,
    rel: &YtDlpRelease,
    progress: ProgressFn<'_>,
) -> Result<PathBuf> {
    may_install(false)?;
    if let Some(a) = &rel.unpacked {
        tracing::info!(tag = %rel.tag, url = %a.url, "installing yt-dlp (unpacked build)");
        match install_ytdlp_unpacked(http, tools_dir, &rel.tag, a, progress).await {
            Ok(p) => return Ok(p),
            Err(e) if rel.single.is_some() => {
                tracing::warn!(
                    "unpacked yt-dlp failed to install ({e}); using the single-file build"
                );
            }
            Err(e) => return Err(e),
        }
    }
    let a = rel
        .single
        .as_ref()
        .ok_or_else(|| VideoError::Unsupported("no yt-dlp build for this platform".into()))?;
    tracing::info!(tag = %rel.tag, url = %a.url, "installing yt-dlp");
    let p =
        install_single_binary(http, Tool::YtDlp, &a.url, &a.sha256, tools_dir, progress).await?;
    // The single file is the one in use now.
    let _ = std::fs::remove_file(tools_dir.join(YTDLP_MARKER));
    Ok(p)
}

/// Download, verify and unpack an unpacked yt-dlp build into `tools/yt-dlp-<tag>/`, then
/// switch `tools/yt-dlp.json` to it in one rename. A running yt-dlp keeps its old folder (it is
/// never renamed or deleted while in use; [`cleanup_tools_dir`] removes it on a later start).
async fn install_ytdlp_unpacked(
    http: &Http,
    tools_dir: &Path,
    tag: &str,
    asset: &ReleaseAsset,
    progress: ProgressFn<'_>,
) -> Result<PathBuf> {
    tokio::fs::create_dir_all(tools_dir).await?;
    let archive = temp_path(tools_dir, "yt-dlp-archive");
    http.download_verified(Tool::YtDlp, &asset.url, &archive, &asset.sha256, progress)
        .await?;
    progress(ToolProgress {
        tool: Tool::YtDlp,
        phase: ToolPhase::Extracting,
        downloaded: 0,
        total: None,
    });
    let (a, d, t, sha) = (
        archive.clone(),
        tools_dir.to_path_buf(),
        tag.to_string(),
        asset.sha256.clone(),
    );
    let res = tokio::task::spawn_blocking(move || unpack_ytdlp(&a, &d, &t, &sha))
        .await
        .map_err(|e| VideoError::Other(e.to_string()));
    let _ = tokio::fs::remove_file(&archive).await;
    let exe = res??;
    progress(ToolProgress {
        tool: Tool::YtDlp,
        phase: ToolPhase::Installed,
        downloaded: 0,
        total: None,
    });
    Ok(exe)
}

/// Blocking part of [`install_ytdlp_unpacked`] (also used by tests).
pub(crate) fn unpack_ytdlp(
    archive: &Path,
    tools_dir: &Path,
    tag: &str,
    sha256: &str,
) -> Result<PathBuf> {
    let base: String = format!("yt-dlp-{tag}")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    // A folder of that name may be in use (same tag reinstalled): pick a fresh one.
    let mut dir = base.clone();
    let mut n = 1;
    while tools_dir.join(&dir).exists() {
        dir = format!("{base}-{n}");
        n += 1;
    }
    let staging = temp_path(tools_dir, &dir);
    let res = (|| {
        let top_files = extract_zip_tree(archive, &staging)?;
        // The build is one executable next to `_internal/`.
        let exe = match top_files.as_slice() {
            [exe] if exe.starts_with("yt-dlp") => exe.clone(),
            other => {
                return Err(VideoError::Archive(format!(
                    "unexpected yt-dlp archive layout: {other:?}"
                )));
            }
        };
        make_executable(&staging.join(&exe))?;
        #[cfg(target_os = "macos")]
        {
            // Best effort, as for the single file: archives we fetch ourselves are normally
            // not quarantined, but a quarantined library would not load.
            let _ = std::process::Command::new("xattr")
                .args(["-dr", "com.apple.quarantine"])
                .arg(&staging)
                .output();
        }
        std::fs::rename(&staging, tools_dir.join(&dir))?;
        Ok(exe)
    })();
    let exe = match res {
        Ok(exe) => exe,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(e);
        }
    };
    let marker = YtDlpInstall {
        dir: dir.clone(),
        exe: exe.clone(),
        sha256: sha256.to_ascii_lowercase(),
        tag: tag.to_string(),
    };
    let json = serde_json::to_vec_pretty(&marker).map_err(|e| VideoError::Other(e.to_string()))?;
    let tmp = temp_path(tools_dir, YTDLP_MARKER);
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, tools_dir.join(YTDLP_MARKER))?;
    remove_unused_ytdlp(tools_dir);
    Ok(tools_dir.join(dir).join(exe))
}

/// Remove yt-dlp builds that are no longer in use: older `yt-dlp-*` folders and the single
/// file, once an unpacked build is installed. Best effort: something still running is kept.
fn remove_unused_ytdlp(tools_dir: &Path) {
    let Some(current) = ytdlp_install(tools_dir) else {
        return;
    };
    if !tools_dir.join(&current.dir).join(&current.exe).is_file() {
        return;
    }
    let _ = std::fs::remove_file(legacy_path(tools_dir, Tool::YtDlp));
    let Ok(rd) = std::fs::read_dir(tools_dir) else {
        return;
    };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with("yt-dlp-") && name != current.dir && e.path().is_dir() {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// Unpack every entry of a zip below `out_dir` (keeping Unix permissions), refusing paths that
/// leave it and symbolic links. Returns the names of the files at the top level.
pub(crate) fn extract_zip_tree(archive: &Path, out_dir: &Path) -> Result<Vec<String>> {
    let file = std::fs::File::open(archive)?;
    let mut zip = zip::ZipArchive::new(std::io::BufReader::new(file))
        .map_err(|e| VideoError::Archive(e.to_string()))?;
    std::fs::create_dir_all(out_dir)?;
    let mut top = Vec::new();
    for i in 0..zip.len() {
        let mut entry = zip
            .by_index(i)
            .map_err(|e| VideoError::Archive(e.to_string()))?;
        let rel = entry.enclosed_name().ok_or_else(|| {
            VideoError::Archive(format!(
                "unsafe path in archive: {}",
                String::from_utf8_lossy(entry.name_raw())
            ))
        })?;
        let mode = entry.unix_mode();
        if mode.is_some_and(|m| m & 0o170000 == 0o120000) {
            return Err(VideoError::Archive(format!(
                "symbolic link in archive: {}",
                String::from_utf8_lossy(entry.name_raw())
            )));
        }
        let dest = out_dir.join(&rel);
        if entry.is_dir() {
            std::fs::create_dir_all(&dest)?;
            continue;
        }
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut out = std::fs::File::create(&dest)?;
        std::io::copy(&mut entry, &mut out)?;
        out.sync_all()?;
        drop(out);
        #[cfg(unix)]
        if let Some(m) = mode {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(m & 0o777))?;
        }
        if rel.components().count() == 1 {
            top.push(rel.to_string_lossy().to_string());
        }
    }
    Ok(top)
}

async fn install_single_binary(
    http: &Http,
    tool: Tool,
    url: &str,
    expected: &str,
    tools_dir: &Path,
    progress: ProgressFn<'_>,
) -> Result<PathBuf> {
    tokio::fs::create_dir_all(tools_dir).await?;
    let dest = legacy_path(tools_dir, tool);
    let tmp = temp_path(tools_dir, tool.name());
    http.download_verified(tool, url, &tmp, expected, progress)
        .await?;
    let (t, d) = (tmp.clone(), dest.clone());
    tokio::task::spawn_blocking(move || atomic_replace(&t, &d))
        .await
        .map_err(|e| VideoError::Other(e.to_string()))?
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })?;
    progress(ToolProgress {
        tool,
        phase: ToolPhase::Installed,
        downloaded: 0,
        total: None,
    });
    Ok(dest)
}

pub(crate) async fn install_deno(
    http: &Http,
    tools_dir: &Path,
    progress: ProgressFn<'_>,
) -> Result<PathBuf> {
    may_install(false)?;
    let asset = deno_asset()
        .ok_or_else(|| VideoError::Unsupported("no deno build for this platform".into()))?;
    progress(ToolProgress {
        tool: Tool::Deno,
        phase: ToolPhase::Resolving,
        downloaded: 0,
        total: None,
    });
    let repo = "denoland/deno";
    let tag = http.latest_tag(repo).await?;
    let sum_text = http
        .text(&release_url(repo, &tag, &format!("{asset}.sha256sum")))
        .await?;
    let expected = parse_single_checksum(&sum_text)
        .ok_or_else(|| VideoError::ChecksumMissing(asset.clone()))?;
    tracing::info!(%tag, %asset, "installing deno");
    let wanted = vec![Tool::Deno.exe_name()];
    install_archive(
        http,
        Tool::Deno,
        &release_url(repo, &tag, &asset),
        &expected,
        false,
        &wanted,
        tools_dir,
        progress,
    )
    .await?;
    Ok(managed_path(tools_dir, Tool::Deno))
}

#[allow(clippy::too_many_arguments)]
async fn install_archive(
    http: &Http,
    tool: Tool,
    url: &str,
    expected: &str,
    tar_xz: bool,
    wanted: &[String],
    tools_dir: &Path,
    progress: ProgressFn<'_>,
) -> Result<()> {
    tokio::fs::create_dir_all(tools_dir).await?;
    let archive = temp_path(tools_dir, &format!("{}-archive", tool.name()));
    http.download_verified(tool, url, &archive, expected, progress)
        .await?;
    progress(ToolProgress {
        tool,
        phase: ToolPhase::Extracting,
        downloaded: 0,
        total: None,
    });
    let (a, w, d) = (archive.clone(), wanted.to_vec(), tools_dir.to_path_buf());
    let res = tokio::task::spawn_blocking(move || {
        let found = if tar_xz {
            extract_tar_xz(&a, &w, &d)?
        } else {
            extract_zip(&a, &w, &d)?
        };
        install_extracted(found, &w, &d)
    })
    .await
    .map_err(|e| VideoError::Other(e.to_string()));
    let _ = tokio::fs::remove_file(&archive).await;
    res??;
    progress(ToolProgress {
        tool,
        phase: ToolPhase::Installed,
        downloaded: 0,
        total: None,
    });
    Ok(())
}

/// macOS static builds from ffmpeg.martin-riedl.de: resolve the `latest` redirect to a
/// concrete build URL, verify against that build's `.sha256`, extract the binary.
async fn install_martin_riedl(
    http: &Http,
    tools_dir: &Path,
    arch: &str,
    tools: &[Tool],
    progress: ProgressFn<'_>,
) -> Result<()> {
    for &tool in tools {
        let redirect = format!(
            "{MARTIN_RIEDL}/redirect/latest/macos/{arch}/release/{}.zip",
            tool.name()
        );
        let url = http.redirect_target(&redirect).await?;
        let expected = parse_single_checksum(&http.text(&format!("{url}.sha256")).await?)
            .ok_or_else(|| VideoError::ChecksumMissing(format!("{}.zip", tool.name())))?;
        tracing::info!(%url, "installing {}", tool);
        // Archive entries are the bare macOS binary names (`ffmpeg`, `ffprobe`).
        install_archive(
            http,
            tool,
            &url,
            &expected,
            false,
            &[tool.name().to_string()],
            tools_dir,
            progress,
        )
        .await?;
    }
    Ok(())
}

/// Install managed ffmpeg + ffprobe.
pub(crate) async fn install_ffmpeg(
    http: &Http,
    tools_dir: &Path,
    progress: ProgressFn<'_>,
) -> Result<()> {
    may_install(false)?;
    let wanted = vec![Tool::Ffmpeg.exe_name(), Tool::Ffprobe.exe_name()];
    progress(ToolProgress {
        tool: Tool::Ffmpeg,
        phase: ToolPhase::Resolving,
        downloaded: 0,
        total: None,
    });
    if cfg!(target_os = "macos") {
        let arch = if std::env::consts::ARCH == "aarch64" {
            "arm64"
        } else {
            "amd64"
        };
        return install_martin_riedl(
            http,
            tools_dir,
            arch,
            &[Tool::Ffmpeg, Tool::Ffprobe],
            progress,
        )
        .await;
    }
    let asset = btbn_asset().ok_or_else(|| {
        VideoError::Unsupported(
            "no managed ffmpeg build for this platform; install ffmpeg and set its path".into(),
        )
    })?;
    let repo = "BtbN/FFmpeg-Builds";
    let tag = http
        .latest_tag(repo)
        .await
        .unwrap_or_else(|_| "latest".into());
    let sums = http
        .text(&release_url(repo, &tag, "checksums.sha256"))
        .await?;
    let expected = parse_checksums(&sums)
        .remove(asset)
        .ok_or_else(|| VideoError::ChecksumMissing(asset.into()))?;
    tracing::info!(%tag, %asset, "installing ffmpeg");
    install_archive(
        http,
        Tool::Ffmpeg,
        &release_url(repo, &tag, asset),
        &expected,
        asset.ends_with(".tar.xz"),
        &wanted,
        tools_dir,
        progress,
    )
    .await
}

#[cfg(test)]
mod tests {

    #[test]
    fn ytdlp_versions_with_and_without_js_runtimes() {
        // #43: Debian/Ubuntu ship yt-dlp releases from before the option existed.
        for old in ["2024.04.09", "2025.09.26", "2025.11.03.212345"] {
            assert!(!version_knows_js_runtimes(Some(old)), "{old}");
        }
        for new in [
            "2025.11.12",
            "2025.11.12.234401",
            "2026.10.29",
            " 2026.01.01\n",
        ] {
            assert!(version_knows_js_runtimes(Some(new)), "{new}");
        }
        // Unknown or odd versions change nothing.
        assert!(version_knows_js_runtimes(None));
        assert!(version_knows_js_runtimes(Some("master")));
    }

    use super::*;
    use std::io::Write;

    fn names() -> Vec<String> {
        vec![Tool::Ffmpeg.exe_name(), Tool::Ffprobe.exe_name()]
    }

    #[test]
    fn extracts_wanted_files_from_tar_xz() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("ffmpeg-test-linux64-gpl.tar.xz");
        {
            let f = std::fs::File::create(&archive).unwrap();
            let xz = lzma_rust2::XzWriter::new(f, lzma_rust2::XzOptions::with_preset(1)).unwrap();
            let mut tar = tar::Builder::new(xz);
            for (path, body) in [
                ("ffmpeg-test/bin/ffplay", b"ffplay".as_slice()),
                ("ffmpeg-test/LICENSE.txt", b"GPL".as_slice()),
                (
                    &*format!("ffmpeg-test/bin/{}", Tool::Ffmpeg.exe_name()),
                    b"ffmpeg-bin".as_slice(),
                ),
                (
                    &*format!("ffmpeg-test/bin/{}", Tool::Ffprobe.exe_name()),
                    b"ffprobe-bin".as_slice(),
                ),
            ] {
                let mut h = tar::Header::new_gnu();
                h.set_size(body.len() as u64);
                h.set_mode(0o755);
                h.set_cksum();
                tar.append_data(&mut h, path, body).unwrap();
            }
            tar.into_inner().unwrap().finish().unwrap().flush().unwrap();
        }
        let out = dir.path().join("tools");
        std::fs::create_dir_all(&out).unwrap();
        let found = extract_tar_xz(&archive, &names(), &out).unwrap();
        assert_eq!(found.len(), 2);
        install_extracted(found, &names(), &out).unwrap();
        assert_eq!(
            std::fs::read(out.join(Tool::Ffmpeg.exe_name())).unwrap(),
            b"ffmpeg-bin"
        );
        assert_eq!(
            std::fs::read(out.join(Tool::Ffprobe.exe_name())).unwrap(),
            b"ffprobe-bin"
        );
        assert!(!out.join("ffplay").exists());
        // No temp leftovers.
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 2);
    }

    #[test]
    fn extracts_wanted_files_from_zip_and_reports_missing() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("deno.zip");
        {
            let f = std::fs::File::create(&archive).unwrap();
            let mut z = zip::ZipWriter::new(f);
            let o = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            z.start_file(Tool::Deno.exe_name(), o).unwrap();
            z.write_all(b"deno-bin").unwrap();
            z.finish().unwrap();
        }
        let out = dir.path().join("tools");
        std::fs::create_dir_all(&out).unwrap();
        let wanted = vec![Tool::Deno.exe_name()];
        let found = extract_zip(&archive, &wanted, &out).unwrap();
        install_extracted(found, &wanted, &out).unwrap();
        assert_eq!(
            std::fs::read(out.join(Tool::Deno.exe_name())).unwrap(),
            b"deno-bin"
        );
        // ffmpeg is not inside -> error, and no temp files remain.
        let found = extract_zip(&archive, &names(), &out).unwrap();
        assert!(install_extracted(found, &names(), &out).is_err());
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 1);
    }

    /// A zip shaped like yt-dlp's unpacked builds: one executable next to `_internal/`.
    fn unpacked_zip(path: &Path, files: &[(&str, &[u8], u32)]) {
        let f = std::fs::File::create(path).unwrap();
        let mut z = zip::ZipWriter::new(f);
        for (name, data, mode) in files {
            let o = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated)
                .unix_permissions(*mode);
            z.start_file(*name, o).unwrap();
            z.write_all(data).unwrap();
        }
        z.finish().unwrap();
    }

    #[test]
    fn unpacked_ytdlp_install_switches_and_cleans_up() {
        let dir = tempfile::tempdir().unwrap();
        let tools = dir.path().join("tools");
        std::fs::create_dir_all(&tools).unwrap();
        // An existing single-file install is what resolution uses until the switch.
        std::fs::write(tools.join(Tool::YtDlp.exe_name()), b"single").unwrap();
        assert_eq!(
            managed_path(&tools, Tool::YtDlp),
            tools.join(Tool::YtDlp.exe_name())
        );
        assert_eq!(
            installed_ytdlp_sha256(&tools).unwrap(),
            sha256_hex(b"single")
        );

        let a1 = dir.path().join("a1.zip");
        unpacked_zip(
            &a1,
            &[
                ("yt-dlp_linux", b"exe-1", 0o755),
                ("_internal/libpython3.so", b"lib", 0o755),
                ("_internal/yt_dlp/__init__.pyc", b"pyc", 0o644),
            ],
        );
        let exe = unpack_ytdlp(&a1, &tools, "2026.10.10.233141", "ABC123").unwrap();
        assert_eq!(
            exe,
            tools.join("yt-dlp-2026.10.10.233141").join("yt-dlp_linux")
        );
        assert_eq!(managed_path(&tools, Tool::YtDlp), exe);
        assert_eq!(std::fs::read(&exe).unwrap(), b"exe-1");
        assert!(
            tools
                .join("yt-dlp-2026.10.10.233141/_internal/yt_dlp/__init__.pyc")
                .is_file()
        );
        assert_eq!(installed_ytdlp_sha256(&tools).unwrap(), "abc123");
        // The single file is gone, no staging folder is left behind.
        assert!(!tools.join(Tool::YtDlp.exe_name()).exists());
        assert!(
            std::fs::read_dir(&tools)
                .unwrap()
                .flatten()
                .all(|e| !e.file_name().to_string_lossy().ends_with(".part"))
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&exe).unwrap().permissions().mode();
            assert_eq!(mode & 0o111, 0o111);
        }

        // An update unpacks next to it, switches, and removes the old build.
        let a2 = dir.path().join("a2.zip");
        unpacked_zip(
            &a2,
            &[
                ("yt-dlp_linux", b"exe-2", 0o755),
                ("_internal/x", b"x", 0o644),
            ],
        );
        let exe2 = unpack_ytdlp(&a2, &tools, "2026.10.17", "def").unwrap();
        assert_eq!(managed_path(&tools, Tool::YtDlp), exe2);
        assert_eq!(std::fs::read(&exe2).unwrap(), b"exe-2");
        assert!(!tools.join("yt-dlp-2026.10.10.233141").exists());
        let (path, source, _) = resolve(Tool::YtDlp, &tools, &on_a_computer());
        assert_eq!((path.unwrap(), source), (exe2.clone(), ToolSource::Managed));

        // The same tag again (reinstall) gets a fresh folder instead of touching the one in use.
        let exe3 = unpack_ytdlp(&a2, &tools, "2026.10.17", "def").unwrap();
        assert_eq!(exe3, tools.join("yt-dlp-2026.10.17-1").join("yt-dlp_linux"));
        assert_eq!(managed_path(&tools, Tool::YtDlp), exe3);
    }

    #[test]
    fn unpacked_ytdlp_rejects_bad_archives_and_keeps_the_current_build() {
        let dir = tempfile::tempdir().unwrap();
        let tools = dir.path().join("tools");
        std::fs::create_dir_all(&tools).unwrap();
        let good = dir.path().join("good.zip");
        unpacked_zip(
            &good,
            &[("yt-dlp.exe", b"ok", 0o755), ("_internal/a", b"a", 0o644)],
        );
        let exe = unpack_ytdlp(&good, &tools, "1", "s1").unwrap();

        // Leaves the folder, has a symlink, or is not one executable next to `_internal/`.
        let evil = dir.path().join("evil.zip");
        unpacked_zip(
            &evil,
            &[("yt-dlp.exe", b"x", 0o755), ("../evil.txt", b"x", 0o644)],
        );
        let link = dir.path().join("link.zip");
        {
            let mut z = zip::ZipWriter::new(std::fs::File::create(&link).unwrap());
            let o = zip::write::SimpleFileOptions::default();
            z.start_file("yt-dlp.exe", o).unwrap();
            z.write_all(b"x").unwrap();
            z.add_symlink("_internal/l", "/etc/passwd", o).unwrap();
            z.finish().unwrap();
        }
        let two = dir.path().join("two.zip");
        unpacked_zip(
            &two,
            &[("yt-dlp.exe", b"x", 0o755), ("other.exe", b"x", 0o755)],
        );
        for bad in [&evil, &link, &two] {
            assert!(
                unpack_ytdlp(bad, &tools, "2", "s2").is_err(),
                "{}",
                bad.display()
            );
        }
        assert!(!dir.path().join("evil.txt").exists());
        assert_eq!(managed_path(&tools, Tool::YtDlp), exe);
        assert_eq!(installed_ytdlp_sha256(&tools).unwrap(), "s1");
        let names: Vec<String> = std::fs::read_dir(&tools)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(names.len(), 2, "{names:?}"); // yt-dlp-1 and yt-dlp.json
    }

    #[test]
    fn ytdlp_marker_is_ignored_when_broken_and_cleanup_removes_leftovers() {
        let dir = tempfile::tempdir().unwrap();
        let tools = dir.path();
        std::fs::write(tools.join(Tool::YtDlp.exe_name()), b"single").unwrap();
        // Points outside the tools folder / at nothing: the single file stays in use.
        for marker in [
            r#"{"dir":"..","exe":"yt-dlp","sha256":"x","tag":"t"}"#,
            r#"{"dir":"yt-dlp-x","exe":"../../bin/sh","sha256":"x","tag":"t"}"#,
            r#"{"dir":"yt-dlp-missing","exe":"yt-dlp","sha256":"x","tag":"t"}"#,
            "not json",
        ] {
            std::fs::write(tools.join(YTDLP_MARKER), marker).unwrap();
            assert_eq!(
                managed_path(tools, Tool::YtDlp),
                tools.join(Tool::YtDlp.exe_name()),
                "{marker}"
            );
            cleanup_tools_dir(tools);
            assert!(tools.join(Tool::YtDlp.exe_name()).exists(), "{marker}");
        }
        // Interrupted install (staging folder) and an old build: removed on start.
        let archive = tools.join("a.zip");
        unpacked_zip(
            &archive,
            &[("yt-dlp", b"new", 0o755), ("_internal/a", b"a", 0o644)],
        );
        std::fs::create_dir_all(tools.join(".yt-dlp-9.123-4-5.part/_internal")).unwrap();
        std::fs::create_dir_all(tools.join("yt-dlp-0.9/_internal")).unwrap();
        let exe = unpack_ytdlp(&archive, tools, "1.0", "s").unwrap();
        std::fs::create_dir_all(tools.join("yt-dlp-0.8")).unwrap();
        cleanup_tools_dir(tools);
        assert!(exe.is_file());
        assert!(!tools.join(".yt-dlp-9.123-4-5.part").exists());
        assert!(!tools.join("yt-dlp-0.9").exists() && !tools.join("yt-dlp-0.8").exists());
    }

    /// Services with the same folder: each one finds what any of them saved, also when another
    /// one just starts and tidies the folder up.
    #[test]
    fn saved_versions_survive_other_services() {
        let (dir, app) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let program = |tool: Tool| app.path().join(tool.name());
        for tool in Tool::ALL {
            std::fs::write(program(tool), "x").unwrap();
        }
        let file = dir.path().join("versions.json");
        for round in 0..40 {
            let _ = std::fs::remove_file(&file);
            let together = std::sync::Barrier::new(Tool::ALL.len() + 2);
            std::thread::scope(|s| {
                for tool in Tool::ALL {
                    let (together, file, path) = (&together, file.clone(), program(tool));
                    s.spawn(move || {
                        together.wait();
                        SavedVersions(file).set(tool, &path, "1.2");
                    });
                }
                for _ in 0..2 {
                    s.spawn(|| {
                        together.wait();
                        for _ in 0..20 {
                            cleanup_tools_dir(dir.path());
                        }
                    });
                }
            });
            for tool in Tool::ALL {
                let known = SavedVersions(file.clone()).get(tool, &program(tool));
                assert_eq!(known.as_deref(), Some("1.2"), "{tool} in round {round}");
            }
        }
        // What a crash left is still tidied up.
        let left = temp_path(dir.path(), "versions");
        std::fs::write(&left, "{").unwrap();
        cleanup_tools_dir(dir.path());
        assert!(!left.exists() && file.exists());
    }

    #[test]
    fn unpacked_asset_exists_where_the_single_file_does() {
        assert_eq!(ytdlp_unpacked_asset().is_some(), ytdlp_asset().is_some());
    }

    #[test]
    fn atomic_replace_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("tool.exe");
        std::fs::write(&dest, b"old").unwrap();
        let tmp = temp_path(dir.path(), "tool");
        std::fs::write(&tmp, b"new").unwrap();
        atomic_replace(&tmp, &dest).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"new");
        assert!(!tmp.exists());
    }

    /// The default options, also when the tests run on a phone.
    fn on_a_computer() -> VideoOptions {
        VideoOptions {
            phone: false,
            ..Default::default()
        }
    }

    #[test]
    fn resolution_order() {
        let dir = tempfile::tempdir().unwrap();
        let opts = on_a_computer();
        // Nothing managed: falls through to PATH or Missing.
        let (_, src, _) = resolve(Tool::Deno, dir.path(), &opts);
        assert!(matches!(src, ToolSource::System | ToolSource::Missing));
        // Managed copy wins over PATH.
        std::fs::write(managed_path(dir.path(), Tool::Deno), b"x").unwrap();
        let (p, src, _) = resolve(Tool::Deno, dir.path(), &opts);
        assert_eq!(src, ToolSource::Managed);
        assert_eq!(p.unwrap(), managed_path(dir.path(), Tool::Deno));
        // Custom path wins over managed; a directory is accepted for ffmpeg (ffprobe next to it).
        let custom = dir.path().join("custom");
        std::fs::create_dir_all(&custom).unwrap();
        std::fs::write(custom.join(Tool::Ffmpeg.exe_name()), b"x").unwrap();
        std::fs::write(custom.join(Tool::Ffprobe.exe_name()), b"x").unwrap();
        let o = VideoOptions {
            ffmpeg_path: Some(custom.clone()),
            ..on_a_computer()
        };
        assert_eq!(resolve(Tool::Ffmpeg, dir.path(), &o).1, ToolSource::Custom);
        let (p, src, _) = resolve(Tool::Ffprobe, dir.path(), &o);
        assert_eq!(src, ToolSource::Custom);
        assert_eq!(p.unwrap(), custom.join(Tool::Ffprobe.exe_name()));
        // A bad custom path falls back but says so.
        let o = VideoOptions {
            deno_path: Some(dir.path().join("nope.exe")),
            ..on_a_computer()
        };
        let (_, src, msg) = resolve(Tool::Deno, dir.path(), &o);
        assert_eq!(src, ToolSource::Managed);
        assert!(msg.unwrap().contains("not found"));
    }

    #[test]
    fn options_treat_empty_strings_as_unset() {
        let o: VideoOptions = serde_json::from_str(
            r#"{"ytdlpPath":"","ffmpegPath":"  ","proxy":"http://p:8080","channel":"stable"}"#,
        )
        .unwrap();
        assert_eq!(o.ytdlp_path, None);
        assert_eq!(o.ffmpeg_path, None);
        assert_eq!(o.proxy.as_deref(), Some("http://p:8080"));
        assert_eq!(o.channel, UpdateChannel::Stable);
        assert_eq!(o.concurrent_fragments, 8);
        assert!(o.prefer_system_ffmpeg);
    }

    #[test]
    fn tool_redirects_stay_on_https_and_the_site() {
        let ok = |from: &str, loc: &str| checked_redirect(from, loc).map(|u| u.to_string());
        // What the real sources answer (2026-11): ffmpeg.martin-riedl.de to its own /download/,
        // GitHub's releases/latest to the tag page, BtbN's renamed repository on github.com.
        let mr = "https://ffmpeg.martin-riedl.de/redirect/latest/macos/arm64/release/ffmpeg.zip";
        assert_eq!(
            ok(
                mr,
                "https://ffmpeg.martin-riedl.de/download/macos/arm64/1795207104_9.1/ffmpeg.zip"
            )
            .unwrap(),
            "https://ffmpeg.martin-riedl.de/download/macos/arm64/1795207104_9.1/ffmpeg.zip"
        );
        assert_eq!(
            ok(mr, "/download/macos/arm64/1_9.1/ffmpeg.zip").unwrap(),
            "https://ffmpeg.martin-riedl.de/download/macos/arm64/1_9.1/ffmpeg.zip"
        );
        let gh = "https://github.com/yt-dlp/yt-dlp/releases/latest";
        assert!(
            ok(
                gh,
                "https://github.com/yt-dlp/yt-dlp/releases/tag/2026.11.23"
            )
            .is_ok()
        );
        assert!(
            ok(
                "https://github.com/BtbN/FFmpeg-Builds/releases/latest",
                "https://github.com/FFmpeg-Builds/FFmpeg-Builds/releases/latest"
            )
            .is_ok()
        );
        // Another host of the same site is fine.
        assert!(ok(mr, "https://cdn.martin-riedl.de/ffmpeg.zip").is_ok());
        // Down to http, or to another site: refused.
        assert!(ok(mr, "http://ffmpeg.martin-riedl.de/download/x/ffmpeg.zip").is_err());
        assert!(ok(mr, "https://evil.example/ffmpeg.zip").is_err());
        assert!(ok(gh, "https://github.com.evil.example/x/releases/tag/1").is_err());
        assert!(ok(gh, "http://github.com/yt-dlp/yt-dlp/releases/tag/1").is_err());
    }

    #[tokio::test]
    async fn the_tools_client_refuses_plain_http() {
        let http = Http::new(&VideoOptions::default()).unwrap();
        for c in [&http.client, &http.no_redirect] {
            let e = c.get("http://127.0.0.1:9/tool").send().await.unwrap_err();
            // Refused before connecting, not a failed connection.
            assert!(e.is_builder(), "{e:?}");
        }
        // The other client (subtitles, thumbnails) still takes any address.
        let any = http_client(&VideoOptions::default(), true).unwrap();
        let e = any
            .get("http://127.0.0.1:9/sub.vtt")
            .send()
            .await
            .unwrap_err();
        assert!(!e.is_builder(), "{e:?}");
    }

    /// Real sources: every redirect Prism follows by hand passes [`checked_redirect`], and the
    /// checksums behind them come over the https-only client (small requests, no tool download).
    #[tokio::test]
    #[ignore]
    async fn real_tool_sources_pass_the_redirect_rules() {
        let http = Http::new(&VideoOptions::default()).unwrap();
        for repo in [
            "yt-dlp/yt-dlp",
            "yt-dlp/yt-dlp-nightly-builds",
            "denoland/deno",
        ] {
            let tag = http.latest_tag(repo).await.unwrap();
            eprintln!("{repo}: {tag}");
        }
        let tag = http.latest_tag("yt-dlp/yt-dlp").await.unwrap();
        let sums = http
            .text(&release_url("yt-dlp/yt-dlp", &tag, "SHA2-256SUMS"))
            .await
            .unwrap();
        assert!(!parse_checksums(&sums).is_empty());
        // BtbN's repository moved: no tag, so the install asks for "latest" (as before).
        let sums = http
            .text(&release_url(
                "BtbN/FFmpeg-Builds",
                "latest",
                "checksums.sha256",
            ))
            .await
            .unwrap();
        assert!(parse_checksums(&sums).contains_key("ffmpeg-master-latest-win64-gpl.zip"));
        for arch in ["arm64", "amd64"] {
            for tool in ["ffmpeg", "ffprobe"] {
                let url = http
                    .redirect_target(&format!(
                        "{MARTIN_RIEDL}/redirect/latest/macos/{arch}/release/{tool}.zip"
                    ))
                    .await
                    .unwrap();
                let sum = http.text(&format!("{url}.sha256")).await.unwrap();
                assert!(parse_single_checksum(&sum).is_some(), "{url}");
            }
        }
    }

    /// Real macOS source (any host OS): redirect + per-build checksum + zip extraction (~28 MB).
    #[tokio::test]
    #[ignore]
    async fn martin_riedl_macos_ffprobe_download_and_extract() {
        let dir = tempfile::tempdir().unwrap();
        let http = Http::new(&VideoOptions::default()).unwrap();
        install_martin_riedl(&http, dir.path(), "arm64", &[Tool::Ffprobe], &|_| {})
            .await
            .unwrap();
        let bin = std::fs::read(dir.path().join("ffprobe")).unwrap();
        // Mach-O 64-bit magic (little endian CF FA ED FE).
        assert_eq!(&bin[..4], &[0xcf, 0xfa, 0xed, 0xfe]);
        eprintln!("ffprobe (macOS arm64) {} bytes", bin.len());
    }

    /// Real BtbN Linux asset: checksum-verified download + pure-Rust xz/tar extraction (~156 MB).
    #[tokio::test]
    #[ignore]
    async fn btbn_linux_tar_xz_download_and_extract() {
        let dir = tempfile::tempdir().unwrap();
        let http = Http::new(&VideoOptions::default()).unwrap();
        let asset = "ffmpeg-master-latest-linux64-gpl.tar.xz";
        let repo = "BtbN/FFmpeg-Builds";
        let tag = http.latest_tag(repo).await.unwrap();
        let sums = http
            .text(&release_url(repo, &tag, "checksums.sha256"))
            .await
            .unwrap();
        let expected = parse_checksums(&sums).remove(asset).unwrap();
        let archive = dir.path().join(asset);
        http.download_verified(
            Tool::Ffmpeg,
            &release_url(repo, &tag, asset),
            &archive,
            &expected,
            &|_| {},
        )
        .await
        .unwrap();
        let t0 = std::time::Instant::now();
        let wanted = vec!["ffmpeg".to_string(), "ffprobe".to_string()];
        let found = extract_tar_xz(&archive, &wanted, dir.path()).unwrap();
        eprintln!("extracted in {:?}", t0.elapsed());
        assert_eq!(found.len(), 2);
        for p in found.values() {
            let head = std::fs::read(p).unwrap();
            assert_eq!(&head[..4], b"\x7fELF");
        }
    }
}
