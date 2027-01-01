//! How the windows are drawn, and what happens when the web process behind one ends.
//!
//! A window whose page can't be drawn is an empty frame with nothing to click (#566), so there
//! must be a way out that needs no window: "Draw without the graphics card" is a setting, but
//! `prism --software-rendering` turns it on too. It also helps where the graphics driver alone
//! takes hundreds of MB (#568). What went wrong is written to the log, for the diagnostics.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use prism_core::manager::Core;
use tauri::{AppHandle, Manager};

/// Turns the setting on or off from the command line, also in a Prism that is running already.
const ON: &str = "--software-rendering";
const OFF: &str = "--hardware-rendering";
/// Set for a Prism that draws without the graphics card: one that restarts itself passes its
/// environment on, and must not keep drawing that way after the setting was turned off.
const OWN_ENV: &str = "PRISM_SOFTWARE_RENDERING";
/// Set for a Prism that restarted to draw differently: it waits for the old one's web view.
const RESTARTED_ENV: &str = "PRISM_DRAWING_CHANGED";

/// What the command line asks for.
fn asked(args: &[String]) -> Option<bool> {
    args.iter().skip(1).rev().find_map(|a| match a.as_str() {
        ON => Some(true),
        OFF => Some(false),
        _ => None,
    })
}

/// Before the first window: the web view reads all this when it starts. `folder` is the name of
/// Prism's local data folder, where WebView2 keeps its own.
pub fn prepare(args: &[String], folder: &str) {
    let on = asked(args).unwrap_or_else(|| {
        let db = prism_core::paths::data_dir().join("prism.db");
        prism_core::db::saved_settings(&db).is_some_and(|s| s.appearance.software_rendering)
    });
    let inherited = std::env::var_os(OWN_ENV).is_some();
    for (name, value) in changes(on, inherited, |n| std::env::var(n).ok()) {
        // SAFETY: called at the start of `main`, before any other thread exists.
        unsafe {
            match value {
                Some(v) => std::env::set_var(name, v),
                None => std::env::remove_var(name),
            }
        }
    }
    let restarted = std::env::var_os(RESTARTED_ENV).is_some();
    // SAFETY: as above.
    unsafe { std::env::remove_var(RESTARTED_ENV) };
    if restarted {
        wait_for_old_web_view(folder);
    }
}

/// The environment the web view needs: its own switches, kept apart from what the user set.
fn changes(
    on: bool,
    inherited: bool,
    get: impl Fn(&str) -> Option<String>,
) -> Vec<(&'static str, Option<String>)> {
    if !on && !inherited {
        return Vec::new();
    }
    let mut out = vec![(OWN_ENV, on.then(|| "1".to_string()))];
    if cfg!(windows) {
        const ARGS: &str = "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS";
        const NO_GPU: &str = "--disable-gpu";
        let current = get(ARGS).unwrap_or_default();
        let mut args: Vec<&str> = current
            .split_whitespace()
            .filter(|a| !(inherited && *a == NO_GPU))
            .collect();
        if on && !args.contains(&NO_GPU) {
            args.push(NO_GPU);
        }
        out.push((ARGS, (!args.is_empty()).then(|| args.join(" "))));
    } else if cfg!(target_os = "linux") {
        for name in [
            "WEBKIT_DISABLE_DMABUF_RENDERER",
            "WEBKIT_DISABLE_COMPOSITING_MODE",
        ] {
            if on && get(name).is_none() {
                out.push((name, Some("1".into())));
            } else if !on {
                out.push((name, None));
            }
        }
    }
    out
}

/// WebView2 refuses to start with other switches than a web view of the same folder that is still
/// closing. Its browser process holds `lockfile` as long as it runs.
fn wait_for_old_web_view(folder: &str) {
    #[cfg(windows)]
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let lock = std::path::Path::new(&local)
            .join(folder)
            .join("EBWebView")
            .join("lockfile");
        let started = Instant::now();
        while lock.exists() && started.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    #[cfg(not(windows))]
    let _ = folder;
}

/// Whether this Prism draws without the graphics card.
pub fn software() -> bool {
    std::env::var_os(OWN_ENV).is_some()
}

/// For the log: the web view's version and how it draws.
pub fn describe() -> String {
    let version = tauri::webview_version().unwrap_or_else(|e| format!("unknown version ({e})"));
    let how = if software() {
        "without the graphics card"
    } else {
        "with the graphics card"
    };
    format!("web view {version}, drawing {how}")
}

/// The command line asked for one way of drawing: it becomes the setting. In a Prism that is
/// running already (`restart`) that means starting again, as the web view can't switch.
pub fn follow_args(app: &AppHandle, args: &[String], restart: bool) {
    let Some(on) = asked(args) else {
        return;
    };
    let core = app.state::<Core>().inner().clone();
    if core.settings().appearance.software_rendering != on
        && let Err(e) = core.update_settings(&serde_json::json!({
            "appearance": { "softwareRendering": on }
        }))
    {
        tracing::warn!("could not save how windows are drawn: {e:#}");
        return;
    }
    if restart && software() != on {
        restart_to_apply(app);
    }
}

/// Starts Prism again so that the setting applies; downloads continue.
pub fn restart_to_apply(app: &AppHandle) {
    // Once: a second one would find the downloads paused already, and forget what was running.
    static RESTARTING: AtomicBool = AtomicBool::new(false);
    if crate::QUITTING.load(Ordering::SeqCst) || RESTARTING.swap(true, Ordering::SeqCst) {
        return;
    }
    tracing::info!("restarting Prism to draw its windows differently");
    let app = app.clone();
    std::thread::spawn(move || {
        tauri::async_runtime::block_on(crate::updates::shutdown_for_restart(&app));
        // SAFETY: only read by the new process, which gets a copy of this environment.
        unsafe { std::env::set_var(RESTARTED_ENV, "1") };
        crate::updates::restart_with_window(&app, |a| a != ON && a != OFF);
    });
}

/// Something that must not repeat for ever: at most `max` times within `span`.
pub(crate) struct Limiter {
    max: usize,
    span: Duration,
    times: Mutex<HashMap<String, Vec<Instant>>>,
}

impl Limiter {
    pub(crate) fn new(max: usize, span: Duration) -> Self {
        Self {
            max,
            span,
            times: Mutex::new(HashMap::new()),
        }
    }

    /// How many times within the span, with this one; `None` when that's too many.
    pub(crate) fn again(&self, key: &str) -> Option<usize> {
        let mut all = self.times.lock().unwrap_or_else(|e| e.into_inner());
        let times = all.entry(key.to_string()).or_default();
        times.retain(|t| t.elapsed() < self.span);
        if times.len() >= self.max {
            return None;
        }
        times.push(Instant::now());
        Some(times.len())
    }
}

/// Watches the web process of every window: one that ends leaves the window empty until its page
/// is loaded again. (On macOS Tauri does this itself.)
pub fn watch_web_processes() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    let plugin = tauri::plugin::Builder::new("watch-web-processes");
    #[cfg(windows)]
    let plugin = plugin.on_webview_ready(|webview| {
        let app = webview.app_handle().clone();
        let label = webview.label().to_string();
        let hooked = webview.with_webview(move |platform| {
            if let Err(e) = webview2::watch(&platform.controller(), app, label) {
                tracing::warn!("a window's web process is not watched: {e}");
            }
        });
        if let Err(e) = hooked {
            tracing::warn!("a window's web process is not watched: {e}");
        }
    });
    #[cfg(target_os = "linux")]
    let plugin = plugin.on_webview_ready(|webview| {
        use webkit2gtk::{WebProcessTerminationReason, WebViewExt};
        let app = webview.app_handle().clone();
        let label = webview.label().to_string();
        let hooked = webview.with_webview(move |platform| {
            platform
                .inner()
                .connect_web_process_terminated(move |_, reason| {
                    // Prism ends it itself when the window closes (main.rs).
                    if reason != WebProcessTerminationReason::TerminatedByApi {
                        tracing::warn!("the web process of window {label} ended: {reason:?}");
                        load_again(&app, &label);
                    }
                });
        });
        if let Err(e) = hooked {
            tracing::warn!("a window's web process is not watched: {e}");
        }
    });
    plugin.build()
}

/// Loads the page of a window whose web process ended, unless that keeps happening.
#[cfg(not(target_os = "macos"))]
fn load_again(app: &AppHandle, label: &str) {
    static RELOADS: std::sync::LazyLock<Limiter> =
        std::sync::LazyLock::new(|| Limiter::new(3, Duration::from_secs(120)));
    if RELOADS.again(label).is_none() {
        tracing::error!("window {label} keeps losing its web process; leaving it");
        return;
    }
    let (app, label) = (app.clone(), label.to_string());
    // Not from inside the web view's own event.
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        if let Some(w) = app.get_webview_window(&label)
            && let Err(e) = w.reload()
        {
            tracing::warn!("could not load window {label} again: {e}");
        }
    });
}

#[cfg(windows)]
mod webview2 {
    use std::sync::LazyLock;
    use std::time::{Duration, Instant};

    use tauri::AppHandle;
    use webview2_com::Microsoft::Web::WebView2::Win32::*;
    use webview2_com::ProcessFailedEventHandler;
    use windows::core::Interface;

    use super::{Limiter, load_again};

    /// The graphics process ending this often in a short time: the driver doesn't get better.
    const GPU_FAILURES: usize = 3;

    /// A window that isn't on screen this soon after it was made is still on its way there.
    const JUST_MADE: Duration = Duration::from_secs(3);

    pub fn watch(
        controller: &ICoreWebView2Controller,
        app: AppHandle,
        label: String,
    ) -> windows::core::Result<()> {
        let made = Instant::now();
        let handler = ProcessFailedEventHandler::create(Box::new(move |_, args| {
            if let Some(args) = args {
                failed(&app, &label, made.elapsed() < JUST_MADE, &args);
            }
            Ok(())
        }));
        let mut token = 0;
        // SAFETY: plain COM calls on the thread that owns the web view (`with_webview`).
        unsafe {
            controller
                .CoreWebView2()?
                .add_ProcessFailed(&handler, &mut token)
        }
    }

    fn failed(
        app: &AppHandle,
        label: &str,
        just_made: bool,
        args: &ICoreWebView2ProcessFailedEventArgs,
    ) {
        let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND(-1);
        let mut reason = COREWEBVIEW2_PROCESS_FAILED_REASON(-1);
        let mut code = 0;
        // SAFETY: the arguments live as long as the call; the out values are plain integers.
        unsafe {
            let _ = args.ProcessFailedKind(&mut kind);
            if let Ok(more) = args.cast::<ICoreWebView2ProcessFailedEventArgs2>() {
                let _ = more.Reason(&mut reason);
                let _ = more.ExitCode(&mut code);
            }
        }
        let what = match kind {
            COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED => "the web view itself",
            COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED => "its page",
            COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE => "its page (hangs)",
            COREWEBVIEW2_PROCESS_FAILED_KIND_GPU_PROCESS_EXITED => "the graphics process",
            _ => "a helper process",
        };
        // Every window hears of the processes they share, and a hanging page is told every few
        // seconds: a few lines say it all.
        static LINES: LazyLock<Limiter> =
            LazyLock::new(|| Limiter::new(2, Duration::from_secs(60)));
        if LINES.again(&format!("{label} {}", kind.0)).is_some() {
            tracing::warn!(
                "window {label}: {what} failed (kind {}, reason {}, code {code:#x})",
                kind.0,
                reason.0
            );
        }
        match kind {
            COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED => load_again(app, label),
            COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED => {
                crate::windows::open_again(app, label, just_made);
            }
            // Once per failure: the main window, or whichever is open, hears of each.
            COREWEBVIEW2_PROCESS_FAILED_KIND_GPU_PROCESS_EXITED => {
                static GPU: LazyLock<Limiter> =
                    LazyLock::new(|| Limiter::new(GPU_FAILURES, Duration::from_secs(60)));
                if GPU.again(label) == Some(GPU_FAILURES) {
                    super::give_up_on_the_graphics_card(app);
                }
            }
            _ => {}
        }
    }
}

/// The graphics process keeps ending: from the next start the windows are drawn without it. The
/// web view gives up on it the same way, but only until it is closed, so every start of Prism
/// went through all the failures again.
#[cfg(windows)]
fn give_up_on_the_graphics_card(app: &AppHandle) {
    if software() {
        return;
    }
    tracing::warn!("the graphics process keeps failing: drawing without it from the next start");
    let core = app.state::<Core>().inner().clone();
    std::thread::spawn(move || {
        if let Err(e) = core.update_settings(&serde_json::json!({
            "appearance": { "softwareRendering": true }
        })) {
            tracing::warn!("could not save how windows are drawn: {e:#}");
        }
    });
}

/// A page that failed says why (`lib/problems.ts`), so that the diagnostics do too.
#[tauri::command]
pub fn ui_problem(window: tauri::WebviewWindow, message: String) {
    static LINES: std::sync::LazyLock<Limiter> =
        std::sync::LazyLock::new(|| Limiter::new(10, Duration::from_secs(600)));
    if LINES.again(window.label()).is_some() {
        tracing::warn!("window {}: {}", window.label(), one_line(&message));
    }
}

/// The main window's page runs and is drawn: the first thing to know about an empty window.
#[tauri::command]
pub fn ui_ready(window: tauri::WebviewWindow, ready: u32, drawn: u32) {
    tracing::info!(
        "window {}: page ready after {ready} ms, drawn after {drawn} ms",
        window.label()
    );
}

/// Text from a page as one line of the log, at most 1500 characters.
fn one_line(text: &str) -> String {
    text.chars()
        .take(1500)
        .map(|c| match c {
            '\n' => '⏎',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect()
}

/// Settings › Appearance › "Restart now" beside the switch.
#[tauri::command]
pub fn restart_drawing(app: AppHandle) {
    restart_to_apply(&app);
}

/// Whether this Prism draws without the graphics card (the setting may already say otherwise).
#[tauri::command]
pub fn drawing_in_software() -> bool {
    software()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_command_line_decides_only_when_it_says_so() {
        assert_eq!(asked(&args(&["prism.exe"])), None);
        assert_eq!(asked(&args(&["prism.exe", "--background"])), None);
        assert_eq!(asked(&args(&["prism.exe", ON])), Some(true));
        assert_eq!(
            asked(&args(&["prism.exe", OFF, "--background"])),
            Some(false)
        );
        assert_eq!(asked(&args(&["prism.exe", ON, OFF])), Some(false));
        // The program's own path is no argument.
        assert_eq!(asked(&args(&[ON])), None);
    }

    #[test]
    fn nothing_changes_while_the_graphics_card_draws() {
        assert!(changes(false, false, |_| Some("--mine".into())).is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn the_users_own_switches_stay() {
        let find = |list: Vec<(&'static str, Option<String>)>| {
            list.into_iter()
                .find(|(n, _)| *n == "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS")
                .unwrap()
                .1
        };
        let mine = |_: &str| Some("--mine --other=1".to_string());
        assert_eq!(
            find(changes(true, false, mine)).as_deref(),
            Some("--mine --other=1 --disable-gpu")
        );
        assert_eq!(
            find(changes(true, false, |_| None)).as_deref(),
            Some("--disable-gpu")
        );
        // Passed on by a Prism that restarted itself: kept once, or taken away again.
        let passed_on = |_: &str| Some("--mine --disable-gpu".to_string());
        assert_eq!(
            find(changes(true, true, passed_on)).as_deref(),
            Some("--mine --disable-gpu")
        );
        assert_eq!(
            find(changes(false, true, passed_on)).as_deref(),
            Some("--mine")
        );
        assert_eq!(
            find(changes(false, true, |_| Some("--disable-gpu".into()))),
            None
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn webkit_draws_in_software_only_while_asked_to() {
        let on = changes(true, false, |_| None);
        assert!(on.contains(&("WEBKIT_DISABLE_DMABUF_RENDERER", Some("1".into()))));
        assert!(on.contains(&("WEBKIT_DISABLE_COMPOSITING_MODE", Some("1".into()))));
        // The user's own value wins.
        let own = changes(true, false, |_| Some("0".into()));
        assert!(!own.iter().any(|(n, _)| n.starts_with("WEBKIT")));
        let off = changes(false, true, |_| Some("1".into()));
        assert!(off.contains(&("WEBKIT_DISABLE_DMABUF_RENDERER", None)));
        assert!(off.contains(&(OWN_ENV, None)));
    }

    #[test]
    fn repeating_stops_after_the_limit() {
        let l = Limiter::new(2, Duration::from_millis(80));
        assert_eq!(l.again("main"), Some(1));
        assert_eq!(l.again("main"), Some(2));
        assert_eq!(l.again("main"), None);
        assert_eq!(l.again("send"), Some(1), "each window for itself");
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(l.again("main"), Some(1));
    }

    #[test]
    fn a_problem_is_one_short_line() {
        assert_eq!(one_line("Error: x\n    at y\t(z)"), "Error: x⏎    at y (z)");
        assert_eq!(one_line(&"ž".repeat(5000)).chars().count(), 1500);
    }
}
