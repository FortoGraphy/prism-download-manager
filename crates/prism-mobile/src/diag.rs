//! Diagnostics: a log that stays in the phone, and what the user can share from it. Passwords,
//! cookies, tokens and full private links never get in: every line goes through [`redact`]
//! before it's written.

use crate::types::*;
use crate::{Os, Prism, StartConfig, error_of};
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// One log file; the one before it is kept too.
const FILE_LIMIT: u64 = 1 << 20;
/// Problems shown in Diagnostics.
const PROBLEMS: usize = 100;

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Problem {
    pub at: i64,
    /// "download", "crash", "app".
    pub kind: String,
    pub text: String,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Diagnostics {
    pub app_version: String,
    pub core_version: String,
    pub ytdlp: Option<String>,
    pub ffmpeg: Option<String>,
    pub system: String,
    pub device: String,
    pub problems: Vec<Problem>,
    pub log_bytes: u64,
    /// `false`: the video tools haven't said their versions yet, `ytdlp` and `ffmpeg` are empty
    /// only for that. Ask again in a while.
    #[uniffi(default = true)]
    pub tools_known: bool,
}

struct Log {
    dir: PathBuf,
    file: Mutex<Option<std::fs::File>>,
    problems: Mutex<VecDeque<Problem>>,
}

static LOG: OnceLock<Log> = OnceLock::new();
static VERBOSE: AtomicBool = AtomicBool::new(false);

impl Log {
    fn path(&self) -> PathBuf {
        self.dir.join("prism.log")
    }

    fn write(&self, line: &str) {
        let mut slot = self.file.lock();
        if slot
            .as_ref()
            .and_then(|f| f.metadata().ok())
            .is_some_and(|m| m.len() > FILE_LIMIT)
        {
            *slot = None;
            let _ = std::fs::rename(self.path(), self.dir.join("prism-before.log"));
        }
        if slot.is_none() {
            *slot = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(self.path())
                .ok();
        }
        if let Some(f) = slot.as_mut() {
            let _ = f.write_all(line.as_bytes());
        }
    }

    fn add(&self, p: Problem) {
        let mut list = self.problems.lock();
        list.push_front(p);
        list.truncate(PROBLEMS);
        let json = serde_json::json!(
            list.iter()
                .map(|p| serde_json::json!({
                    "at": p.at, "kind": p.kind, "text": p.text, "detail": p.detail
                }))
                .collect::<Vec<_>>()
        );
        let _ = crate::settings::write_atomic(
            &self.dir.join("problems.json"),
            json.to_string().as_bytes(),
        );
    }
}

struct Lines;

impl std::io::Write for Lines {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        if let Some(log) = LOG.get() {
            log.write(&redact(&String::from_utf8_lossy(b)));
        }
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

pub(crate) fn init(data_dir: &Path, verbose: bool) {
    let dir = data_dir.join("logs");
    let _ = std::fs::create_dir_all(&dir);
    VERBOSE.store(verbose, Ordering::Relaxed);
    let problems = std::fs::read(dir.join("problems.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<Vec<serde_json::Value>>(&b).ok())
        .unwrap_or_default()
        .into_iter()
        .map(|v| Problem {
            at: v["at"].as_i64().unwrap_or(0),
            kind: v["kind"].as_str().unwrap_or("app").into(),
            text: v["text"].as_str().unwrap_or("").into(),
            detail: v["detail"].as_str().map(String::from),
        })
        .collect();
    let first = LOG
        .set(Log {
            dir,
            file: Mutex::new(None),
            problems: Mutex::new(problems),
        })
        .is_ok();
    if !first {
        return;
    }
    use tracing_subscriber::prelude::*;
    let layer = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_target(true)
        .with_writer(|| Lines);
    // Read again for every line: "Detailed log" works without a restart.
    let filter = tracing_subscriber::filter::filter_fn(|m| {
        let ours = m.target().starts_with("prism");
        let most = if ours && VERBOSE.load(Ordering::Relaxed) {
            tracing::Level::DEBUG
        } else if ours {
            tracing::Level::INFO
        } else {
            tracing::Level::WARN
        };
        *m.level() <= most
    });
    let _ = tracing_subscriber::registry()
        .with(layer.with_filter(filter))
        .try_init();
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let what = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_default();
        let place = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_default();
        tracing::error!("panic at {place}: {what}");
        record("crash", &format!("panic at {place}"), Some(what));
        before(info);
    }));
}

pub(crate) fn set_verbose(on: bool) {
    VERBOSE.store(on, Ordering::Relaxed);
}

/// "iOS 27.3.1", "Android 16 (API 36)".
fn system(c: &StartConfig) -> String {
    let name = match c.os {
        Os::Android => "Android",
        Os::Ios => "iOS",
        Os::Any => "",
    };
    format!("{name} {}", c.os_version).trim().to_string()
}

/// The report form on GitHub, with what it asks about the phone filled in: the model, the
/// system and Prism's version, and nothing else.
fn report_address(c: &StartConfig) -> String {
    const FORM: &str = "https://github.com/FortoGraphy/prism-download-manager/issues/new?template=mobile_report.yml";
    // A form field for a line of text; nobody's model is longer.
    let short = |s: &str| s.trim().chars().take(100).collect::<String>();
    let mut out = FORM.to_string();
    // The names are the ids of the fields in mobile_report.yml.
    for (field, value) in [
        ("device", short(&c.device_model)),
        ("system", short(&system(c))),
        ("version", short(&c.app_version)),
    ] {
        let value: String = url::form_urlencoded::byte_serialize(value.as_bytes()).collect();
        // A form's own space; a real plus is "%2B" by now.
        out.push_str(&format!("&{field}={}", value.replace('+', "%20")));
    }
    out
}

pub(crate) fn note_start(c: &StartConfig) {
    tracing::info!(
        "Prism {} ({}) starts: {}, {}, {}",
        c.app_version,
        c.app_build,
        system(c),
        c.device_model,
        c.locale.split(',').next().unwrap_or_default()
    );
}

pub(crate) fn flush() {
    if let Some(log) = LOG.get()
        && let Some(f) = log.file.lock().as_ref()
    {
        let _ = f.sync_data();
    }
}

fn record(kind: &str, text: &str, detail: Option<String>) {
    if let Some(log) = LOG.get() {
        log.add(Problem {
            at: chrono::Utc::now().timestamp_millis(),
            kind: kind.into(),
            text: redact(text),
            detail: detail.map(|d| redact(&d)),
        });
    }
}

/// A download failed.
pub(crate) fn problem(i: &prism_core::model::DownloadItem) {
    let raw = i.error.clone().unwrap_or_default();
    // From a private tab not even the site.
    let (site, raw) = if prism_core::manager::Core::is_private(i) {
        ("…".into(), crate::texts::error(&raw).0.key)
    } else {
        (host_of(&i.url), raw)
    };
    record("download", &format!("{:?} · {site}", i.kind), Some(raw));
}

/// Takes out everything private: a link keeps only its site, and values of cookies, passwords,
/// keys and PINs go away.
pub(crate) fn redact(text: &str) -> String {
    static RULES: OnceLock<Vec<(regex::Regex, &'static str)>> = OnceLock::new();
    let rules = RULES.get_or_init(|| {
        [
            // user:password@ first, then the path and the query.
            (r#"(?i)\b([a-z][a-z0-9+.-]*://)[^\s/@"'<>]+@"#, "$1"),
            // A slash in the password: where the server's name begins can't be told, so nothing
            // of the address stays.
            (
                r#"(?i)\b([a-z][a-z0-9+.-]*://)[^\s/@:"'<>]*:[^\s/@"'<>]*/[^\s@"'<>]*@[^\s"'<>]*"#,
                "$1…",
            ),
            (
                r#"(?i)\b([a-z][a-z0-9+.-]*://[^\s/?#"'<>\\]+)[/?#][^\s"'<>\\]*"#,
                "$1/…",
            ),
            (r#"(?i)magnet:\?[^\s"'<>]+"#, "magnet:…"),
            // Cookies have commas and semicolons inside: the whole rest of the line goes.
            (
                r#"(?i)\b([a-z0-9_-]*(?:cookies?|authorization|x-api-key))(["']?\s*[:=]\s*)("(?:[^"\\]|\\.)*"|[^\r\n]+)"#,
                "$1$2…",
            ),
            // Also as a part of a longer name: accessToken, csrf_token, userPassword.
            (
                r#"(?i)\b([a-z0-9_-]*(?:password|passwd|passphrase|passkey|pwd|token|secret|api[_-]?key|session[_-]?id|heslo)|pin|sid)(["']?\s*[:=]\s*)("(?:[^"\\]|\\.)*"|'[^'\r\n]*'|[^\s&}]+)"#,
                "$1$2…",
            ),
            (r"(?i)\b(bearer|basic)\s+[a-z0-9._~+/=-]{8,}", "$1 …"),
            (r"\bhf_[A-Za-z0-9]{8,}", "hf_…"),
            (r"(?i)\b[a-z0-9._%+-]+@[a-z0-9-]+(?:\.[a-z0-9-]+)+\b", "…@…"),
        ]
        .into_iter()
        .filter_map(|(r, to)| Some((regex::Regex::new(r).ok()?, to)))
        .collect()
    });
    let mut out = text.to_string();
    for (r, to) in rules {
        if r.is_match(&out) {
            out = r.replace_all(&out, *to).into_owned();
        }
    }
    out
}

fn log_text(dir: &Path) -> String {
    let mut out = String::new();
    for f in ["prism-before.log", "prism.log"] {
        if let Ok(t) = std::fs::read(dir.join(f)) {
            out.push_str(&String::from_utf8_lossy(&t));
        }
    }
    out
}

/// A line from the app itself. `level`: "error", "warn", "info", "debug".
#[uniffi::export]
pub fn app_log(level: String, message: String) {
    match level.as_str() {
        "error" => tracing::error!(target: "prism_app", "{message}"),
        "warn" => tracing::warn!(target: "prism_app", "{message}"),
        "debug" => tracing::debug!(target: "prism_app", "{message}"),
        _ => tracing::info!(target: "prism_app", "{message}"),
    }
}

/// A crash or another problem of the app itself, for Diagnostics.
#[uniffi::export]
pub fn app_problem(kind: String, text: String, detail: Option<String>) {
    tracing::error!(target: "prism_app", "{kind}: {text}");
    record(&kind, &text, detail);
}

/// How long the page waits for the versions of the tools: right after a start it takes them much
/// longer, and what went wrong is to be read at once.
const TOOLS_WAIT: Duration = Duration::from_secs(4);

/// The answer of `ask`, when it comes soon. The question itself goes on: the versions are kept,
/// and the next time they are there at once.
async fn soon<T: Send + 'static>(
    limit: Duration,
    ask: impl Future<Output = T> + Send + 'static,
) -> Option<T> {
    // One after another: the page opened again and again doesn't start them all again.
    static ASKING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let asked = tokio::spawn(async move {
        let _one = ASKING.lock().await;
        ask.await
    });
    tokio::time::timeout(limit, asked).await.ok()?.ok()
}

#[uniffi::export]
impl Prism {
    /// "Report a problem": the form on GitHub, opened in a browser. The user sees all of it and
    /// sends it on their own.
    pub fn report_link(&self) -> String {
        report_address(&self.config)
    }

    /// Answers within a few seconds, see [`Diagnostics::tools_known`].
    pub async fn diagnostics(self: Arc<Self>) -> Result<Diagnostics, PrismError> {
        let me = self.clone();
        self.run(async move {
            let core = me.core.clone();
            let tools = soon(TOOLS_WAIT, async move { core.tool_status().await }).await;
            let tools_known = tools.is_some();
            let tools = tools.unwrap_or_default();
            let version = |tool: &str| {
                tools
                    .pointer(&format!("/{tool}/version"))
                    .and_then(|v| v.as_str())
                    .map(String::from)
            };
            let log = LOG.get();
            Ok(Diagnostics {
                app_version: me.config.app_version.clone(),
                core_version: prism_core::APP_VERSION.into(),
                ytdlp: version("ytDlp"),
                ffmpeg: version("ffmpeg"),
                system: system(&me.config),
                device: me.config.device_model.clone(),
                problems: log
                    .map(|l| l.problems.lock().iter().cloned().collect())
                    .unwrap_or_default(),
                log_bytes: log
                    .map(|l| {
                        ["prism.log", "prism-before.log"]
                            .iter()
                            .filter_map(|f| std::fs::metadata(l.dir.join(f)).ok())
                            .map(|m| m.len())
                            .sum()
                    })
                    .unwrap_or(0),
                tools_known,
            })
        })
        .await
    }

    /// Writes everything worth sharing into one text file in the cache folder; its path.
    pub async fn diagnostics_file(self: Arc<Self>) -> Result<String, PrismError> {
        let d = self.clone().diagnostics().await?;
        let me = self.clone();
        self.blocking(move || {
            use std::fmt::Write;
            let mut t = String::new();
            let time = |ms: i64| {
                chrono::DateTime::from_timestamp_millis(ms)
                    .map(|t| {
                        t.with_timezone(&chrono::Local)
                            .format("%Y-%m-%d %H:%M:%S")
                            .to_string()
                    })
                    .unwrap_or_default()
            };
            let _ = writeln!(t, "Prism {} (core {})", d.app_version, d.core_version);
            if !me.config.app_build.is_empty() {
                let _ = writeln!(t, "build {}", me.config.app_build);
            }
            let _ = writeln!(t, "{} · {}", d.system, d.device);
            let none = if d.tools_known { "—" } else { "?" };
            let _ = writeln!(
                t,
                "yt-dlp {} · ffmpeg {}",
                d.ytdlp.as_deref().unwrap_or(none),
                d.ffmpeg.as_deref().unwrap_or(none)
            );
            let a = me.live.lock().activity.clone();
            let _ = writeln!(t, "{a:?}");
            let n = me.network.lock();
            let _ = writeln!(t, "{:?} · {:?}", n.connection, n.power);
            drop(n);
            let _ = writeln!(t, "\n== Problems ==");
            for p in &d.problems {
                let _ = writeln!(
                    t,
                    "{} [{}] {}{}",
                    time(p.at),
                    p.kind,
                    p.text,
                    p.detail
                        .as_ref()
                        .map(|d| format!("\n    {d}"))
                        .unwrap_or_default()
                );
            }
            let _ = writeln!(t, "\n== Settings ==");
            let mut s = crate::settings::full_json(&me.core.settings(), &me.mobile.get());
            hide_secrets(&mut s);
            t.push_str(&serde_json::to_string_pretty(&s).unwrap_or_default());
            let _ = writeln!(t, "\n\n== Log ==");
            if let Some(l) = LOG.get() {
                t.push_str(&log_text(&l.dir));
            }
            let dir = me.cache_dir.join("share");
            std::fs::create_dir_all(&dir).map_err(error_of)?;
            let path = dir.join(format!(
                "prism-diagnostics-{}.txt",
                chrono::Local::now().format("%Y%m%d-%H%M")
            ));
            // Once more, whatever slipped through.
            std::fs::write(&path, redact(&t)).map_err(error_of)?;
            Ok(path_text(&path))
        })
        .await
    }

    /// The end of the log, newest last, for reading in the app.
    pub async fn log_tail(self: Arc<Self>, lines: u32) -> Vec<String> {
        self.blocking(move || {
            let text = LOG.get().map(|l| log_text(&l.dir)).unwrap_or_default();
            let all: Vec<&str> = text.lines().collect();
            Ok(all[all.len().saturating_sub(lines as usize)..]
                .iter()
                .map(|l| l.to_string())
                .collect())
        })
        .await
        .unwrap_or_default()
    }

    pub fn clear_log(&self) {
        let Some(l) = LOG.get() else { return };
        *l.file.lock() = None;
        l.problems.lock().clear();
        for f in ["prism.log", "prism-before.log", "problems.json"] {
            let _ = std::fs::remove_file(l.dir.join(f));
        }
    }
}

/// Settings that are nobody's business: passwords, tokens, PINs, names, and the lists of sites.
const HIDE: &[&str] = &[
    "password",
    "passwords",
    "token",
    "pin",
    "username",
    "address",
    "excludedSites",
    "sessionSites",
    "favourites",
    // Whose phone it is, and folders of a computer with its user's name.
    "alias",
    "recentDirs",
    "bypass",
    "onlyFor",
    "hiddenStatisticsSites",
    "customSearch",
    "home",
    "endpoint",
    "cookiesFromBrowser",
    // Trackers may have the user's key in their address.
    "torrentTrackers",
    // More folders and files of a computer, from its backup.
    "torrentFolder",
    "torrentWatch",
    "folder",
    "command",
    "args",
    "customComplete",
    "customFailed",
    "customQueue",
    "customAdded",
];

fn hide_secrets(v: &mut serde_json::Value) {
    match v {
        serde_json::Value::Object(m) => {
            for (k, v) in m {
                let empty = match v {
                    serde_json::Value::String(s) => s.is_empty(),
                    serde_json::Value::Array(a) => a.is_empty(),
                    _ => false,
                };
                if HIDE.contains(&k.as_str()) && !empty && !v.is_object() {
                    *v = "…".into();
                } else {
                    hide_secrets(v);
                }
            }
        }
        serde_json::Value::Array(a) => a.iter_mut().for_each(hide_secrets),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Diagnostics waits only so long for the tools, whose answer still comes and is kept.
    #[tokio::test]
    async fn slow_tools_do_not_hold_the_page() {
        let answers = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let ask = |takes: u64| {
            let answers = answers.clone();
            async move {
                tokio::time::sleep(Duration::from_millis(takes)).await;
                answers.fetch_add(1, Ordering::Relaxed);
                "2026.12.01"
            }
        };
        let begun = std::time::Instant::now();
        assert_eq!(soon(Duration::from_millis(50), ask(400)).await, None);
        assert!(begun.elapsed() < Duration::from_millis(350));
        // Opened again: it is told as soon as the first question is answered.
        assert_eq!(
            soon(Duration::from_secs(20), ask(0)).await,
            Some("2026.12.01")
        );
        assert_eq!(answers.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn nothing_private_stays() {
        for (raw, clean) in [
            (
                "GET https://jan:tajne@example.com/a/b.zip?token=abc failed",
                "GET https://example.com/… failed",
            ),
            ("magnet:?xt=urn:btih:123&dn=film x", "magnet:… x"),
            ("Cookie: SID=abc; HSID=def\nnext", "Cookie: …\nnext"),
            (r#"{"password":"p w","x":1}"#, r#"{"password":…,"x":1}"#),
            ("Authorization: Bearer abcdefghijk", "Authorization: …"),
            ("pin=1234", "pin=…"),
            ("mail jan.novak@example.com", "mail …@…"),
            ("https://example.com", "https://example.com"),
            ("Cookie: a=b,c=SECRET; d=e, f", "Cookie: …"),
            ("accessToken: xyz", "accessToken: …"),
            ("csrf_token=xyz&a=1", "csrf_token=…&a=1"),
            ("userPassword='x y' next", "userPassword=… next"),
            ("password=a,b;c next", "password=… next"),
            (
                "udp://tracker.example:1337/announce?passkey=SECRET",
                "udp://tracker.example:1337/…",
            ),
            ("announce passkey=SECRET", "announce passkey=…"),
            ("ftp://jan:taj/ne@example.com/a", "ftp://…"),
            ("https://example.com:8080/@jan/video", "https://…"),
            ("https://example.com/@jan/video", "https://example.com/…"),
            ("tokens: 5, step 2", "tokens: 5, step 2"),
            ("hf_ABCDEFGHIJKL", "hf_…"),
        ] {
            assert_eq!(redact(raw), clean);
        }
    }

    #[test]
    fn redacting_twice_changes_nothing() {
        let once = redact("https://a.cz/b?c=d Cookie: x=y password=z");
        assert_eq!(redact(&once), once);
    }

    /// Every setting somebody can type into is either hidden or known to be harmless, so a new
    /// one can't be forgotten.
    #[test]
    fn no_setting_with_a_text_is_forgotten() {
        const HARMLESS: &[&str] = &[
            "announcements.seen",
            "antivirus.extensions",
            "antivirus.kind",
            "appearance.accent",
            "appearance.customAccent",
            "appearance.density",
            "appearance.hiddenSidebar",
            "appearance.hiddenTools",
            "appearance.motion",
            "appearance.savedColors",
            "appearance.startView",
            "appearance.theme",
            "appearance.uiFont",
            "appearance.visibleColumns",
            "capture.browserSession",
            "capture.bypassKey",
            "capture.extensions",
            "capture.mimeTypes",
            "capture.videoButtonStyle",
            "connection.httpVersion",
            "connection.userAgent",
            "downloads.conflict",
            // Needed to understand most of the troubles with files.
            "downloads.defaultDir",
            "downloads.openTypes",
            "downloads.secondaryAction.type",
            "downloads.speedPresets",
            "general.calendar",
            "general.language",
            "lastSeenVersion",
            "mobile.background.mode",
            "mobile.battery.saver",
            "mobile.browser.searchEngine",
            "mobile.network.policy",
            "mobile.saveToGallery",
            "mobile.tube.captionsLanguage",
            "mobile.tube.language",
            "mobile.tube.region",
            "proxy.mode",
            "sounds.completeSound",
            "video.audioFormat",
            "video.container",
            "video.ffmpegPath",
            "video.fileTemplate",
            "video.preferredCodec",
            "video.sponsorblock",
            "video.subtitleFormat",
            "video.subtitleLangs",
            "video.ytdlpPath",
        ];
        fn look(v: &serde_json::Value, path: &str, found: &mut Vec<String>) {
            match v {
                serde_json::Value::Object(m) => {
                    for (k, v) in m {
                        if !HIDE.contains(&k.as_str()) {
                            look(v, &format!("{path}.{k}"), found);
                        }
                    }
                }
                serde_json::Value::String(_) | serde_json::Value::Array(_) => {
                    found.push(path.trim_start_matches('.').to_string());
                }
                _ => {}
            }
        }
        let all = crate::settings::full_json(&Default::default(), &Default::default());
        let mut found = Vec::new();
        look(&all, "", &mut found);
        found.retain(|p| !HARMLESS.contains(&p.as_str()));
        assert!(found.is_empty(), "hide or list these: {found:#?}");
    }

    fn phone(os: Os, version: &str, model: &str) -> StartConfig {
        StartConfig {
            data_dir: "/data/secret".into(),
            cache_dir: "/cache/secret".into(),
            download_dir: "/sdcard/secret".into(),
            tools_dir: String::new(),
            os,
            os_version: version.into(),
            device_model: model.into(),
            device_name: "Jan's secret phone".into(),
            tablet: false,
            app_version: "0.1.0 beta".into(),
            locale: "cs-CZ".into(),
            app_build: "7".into(),
        }
    }

    #[test]
    fn a_report_says_the_phone_and_nothing_else() {
        const FORM: &str = "https://github.com/FortoGraphy/prism-download-manager/issues/new";
        let link = report_address(&phone(Os::Ios, "27.3.1", "iPhone17,1"));
        assert_eq!(
            link,
            format!(
                "{FORM}?template=mobile_report.yml&device=iPhone17%2C1&system=iOS%2027.3.1&version=0.1.0%20beta"
            )
        );
        // Whatever a maker calls its phone stays one field.
        let model = "Čínský & spol. A+ #1 (50%)?";
        let link = report_address(&phone(Os::Android, "16 (API 36)", model));
        assert!(link.is_ascii() && !link.contains(' ') && !link.contains('+'));
        let url = url::Url::parse(&link).unwrap();
        assert_eq!(url.fragment(), None);
        let fields: Vec<(String, String)> = url.query_pairs().into_owned().collect();
        let field = |k: &str, v: &str| (k.to_string(), v.to_string());
        assert_eq!(
            fields,
            [
                field("template", "mobile_report.yml"),
                field("device", model),
                field("system", "Android 16 (API 36)"),
                field("version", "0.1.0 beta"),
            ]
        );
        assert!(!link.contains("secret"));
        let long = report_address(&phone(Os::Android, "16", &"ž".repeat(5000)));
        assert!(long.len() < 1000, "{}", long.len());
    }

    #[test]
    fn settings_hide_their_secrets() {
        let mut v = serde_json::json!({
            "proxy": {"password": "x", "address": "a:1", "mode": "http"},
            "archives": {"passwords": ["a"]},
            "send": {"pin": "", "alias": "Jan's phone"},
            "downloads": {"recentDirs": ["C:\\Users\\jan"]},
        });
        hide_secrets(&mut v);
        assert!(!v.to_string().to_lowercase().contains("jan"));
        assert_eq!(v["proxy"]["password"], "…");
        assert_eq!(v["archives"]["passwords"], "…");
        assert_eq!(v["proxy"]["mode"], "http");
        assert_eq!(v["send"]["pin"], "");
    }
}
