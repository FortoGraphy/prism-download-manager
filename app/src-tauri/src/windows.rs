//! Secondary windows: capture dialogs, details, completion, mini mode, drop zone.
//!
//! Every window loads the same SPA; the hash route (`#/capture/<id>`) selects the view.

use prism_core::manager::Core;
use prism_core::model::{DownloadItem, Progress};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
};

struct Spec {
    width: f64,
    height: f64,
    always_on_top: bool,
    resizable: bool,
    title: &'static str,
    /// Smallest the user can resize to. `None` falls back to the generic
    /// `width.min(420) × height.min(240)` — fine for simple forms, but windows with a fixed
    /// footer (buttons that must not get squeezed against its own edges) or a multi-section
    /// layout (content that can overlap the footer if the window gets too short) need a real
    /// floor instead.
    min_size: Option<(f64, f64)>,
}

fn spec(kind: &str) -> Spec {
    let s = |width, height, always_on_top, resizable, title| Spec {
        width,
        height,
        always_on_top,
        resizable,
        title,
        min_size: None,
    };
    match kind {
        "capture" => s(600.0, 440.0, true, false, "Download File"),
        "batch" => s(820.0, 600.0, true, true, "Download Links"),
        "video" => s(680.0, 640.0, true, true, "Download Video"),
        "complete" => s(500.0, 300.0, true, false, "Download Complete"),
        "details" => Spec {
            min_size: Some((640.0, 480.0)),
            ..s(760.0, 600.0, false, true, "Download Details")
        },
        // The auto-opened progress popup: header + connections only, no speed chart/stats —
        // matches IDM's simpler always-on progress dialog, so it's shorter than "details".
        "progress" => Spec {
            min_size: Some((640.0, 340.0)),
            ..s(700.0, 420.0, false, true, "Downloading")
        },
        "torrent" => s(680.0, 600.0, true, true, "Add Torrent"),
        "torrentfiles" => s(680.0, 560.0, true, true, "Choose Files"),
        "model" => Spec {
            min_size: Some((600.0, 520.0)),
            ..s(760.0, 680.0, false, true, "Download Model")
        },
        // Convert / Make smaller: file cards, the choices and the jobs below.
        "tools" => Spec {
            min_size: Some((560.0, 540.0)),
            ..s(640.0, 600.0, false, true, "Tools")
        },
        // Prism Send: this device, the devices nearby, what to send, transfers.
        "send" => Spec {
            min_size: Some((760.0, 540.0)),
            ..s(920.0, 660.0, false, true, "Prism Send")
        },
        "addurl" => s(600.0, 300.0, true, false, "Add URL"),
        // With few rows it keeps this height (`useFitHeight` in MiniWindow.tsx only adds to it).
        // On Windows that has always come out lower: the page used to load into a window that
        // still counted a title bar.
        "mini" => s(
            360.0,
            if cfg!(windows) { 184.0 } else { 220.0 },
            true,
            false,
            "Prism Mini",
        ),
        "dropzone" => s(112.0, 112.0, true, false, "Prism Drop Zone"),
        _ => s(720.0, 560.0, false, true, "Prism"),
    }
}

/// Dialogs that open on top of every window (so one opened from the browser isn't hidden
/// behind it), and stop staying there once they have been active: then they can go behind the
/// window the links are copied from (#143).
const TOP_UNTIL_FOCUSED: &[&str] = &["addurl", "batch"];

/// Windows (#92): dialogs that open where they were last closed instead of in the middle of the
/// screen. Only their position comes back (and the size of those in `REMEMBER_SIZE`): their size
/// is the app's. Elsewhere they open centered as before (shown at once, they would jump).
pub const REMEMBER_POSITION: &[&str] = if cfg!(windows) {
    &[
        "capture", "batch", "video", "complete", "progress", "torrent", "model", "tools", "addurl",
        "send",
    ]
} else {
    &[]
};

/// Windows (#102): of those, the ones that also come back at their last size.
const REMEMBER_SIZE: &[&str] = &["progress"];

/// The window-state plugin keeps one entry per kind of window: `capture-<id>` → `capture`.
/// (Before, every Download Details window kept its own entry, forever.)
pub fn state_label(label: &str) -> &str {
    match label.split_once('-') {
        Some((kind, _)) if kind == "details" || REMEMBER_POSITION.contains(&kind) => kind,
        _ => label,
    }
}

/// Windows are shown as soon as they are created, not after the page's first paint:
/// * macOS: WKWebView doesn't render into a hidden window.
/// * Linux (#30): a WebKitGTK window that goes from hidden to shown sometimes stays blank on KDE
///   Plasma (#18 was the same for a window shown again from the tray). The windows are
///   transparent, so one shown before its page paints has nothing to flash.
///
/// Windows (WebView2) keeps them hidden until the first paint, so no white frame shows.
pub const SHOW_ON_CREATE: bool = cfg!(any(target_os = "macos", target_os = "linux"));

/// Labels of windows that are being built right now. Tauri checks a label before it creates the
/// window but registers it only afterwards, so two requests at the same moment both built one
/// (#37: the core's `BatchRequested` and the page's `open_window`); the second one replaced the
/// first in Tauri's list, and the first stayed on screen frozen and impossible to close.
static OPENING: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Takes a label off `OPENING` when the build is over, whether it worked or not.
struct Opening(String);

impl Drop for Opening {
    fn drop(&mut self) {
        let mut opening = OPENING.lock().unwrap_or_else(|e| e.into_inner());
        opening.retain(|l| l != &self.0);
    }
}

/// Kinds of window that show one download the same way: the progress window, which opens by
/// itself when the download starts, and the details window, opened from the list. A download has
/// one of them at a time (#374): asking for either brings forward the one that is open.
const ONE_PER_DOWNLOAD: &[&str] = &["progress", "details"];

/// The labels of the windows that count as the window `kind` opens for `id`: its own label first
/// (the one a new window gets), then, for a download's progress or details window, the other.
fn same_window(kind: &str, id: Option<&str>) -> Vec<String> {
    let Some(id) = id else {
        return vec![kind.to_string()];
    };
    let mut labels = vec![format!("{kind}-{id}")];
    if ONE_PER_DOWNLOAD.contains(&kind) {
        labels.extend(
            ONE_PER_DOWNLOAD
                .iter()
                .filter(|k| **k != kind)
                .map(|k| format!("{k}-{id}")),
        );
    }
    labels
}

/// The file name of the download a details or progress window (`label`) is for.
fn download_name(app: &AppHandle, kind: &str, label: &str) -> Option<String> {
    let id = ONE_PER_DOWNLOAD
        .contains(&kind)
        .then(|| label.strip_prefix(kind)?.strip_prefix('-'))??;
    let name = app.try_state::<Core>()?.item(id)?.file_name;
    (!name.is_empty()).then_some(name)
}

/// The names of the details and progress windows on the taskbar (#420): "3% file.zip" while the
/// file downloads, so the progress shows without opening the window. Set here, not by the page:
/// a minimized window's page is put to sleep (#396).
#[derive(Default)]
pub struct DownloadTitles(std::collections::HashMap<String, String>);

impl DownloadTitles {
    pub fn progress(&mut self, app: &AppHandle, core: &Core, list: &[Progress]) {
        let windows = app.webview_windows();
        self.0.retain(|label, _| windows.contains_key(label));
        for (label, window) in &windows {
            let Some(p) = ONE_PER_DOWNLOAD.iter().find_map(|kind| {
                let id = label.strip_prefix(kind)?.strip_prefix('-')?;
                list.iter().find(|p| p.id == id)
            }) else {
                continue;
            };
            let Some(item) = core.item(&p.id) else {
                continue;
            };
            self.set(window, label, download_title(&item.file_name, percent(p)));
        }
    }

    /// A download that stopped or finished: its name alone again.
    pub fn item(&mut self, app: &AppHandle, item: &DownloadItem) {
        if item.status.is_active() {
            return;
        }
        for kind in ONE_PER_DOWNLOAD {
            let label = format!("{kind}-{}", item.id);
            if let Some(window) = app.get_webview_window(&label) {
                self.set(&window, &label, download_title(&item.file_name, None));
            }
        }
    }

    fn set(&mut self, window: &WebviewWindow, label: &str, title: String) {
        if title.is_empty() || self.0.get(label) == Some(&title) {
            return;
        }
        let _ = window.set_title(&title);
        self.0.insert(label.to_string(), title);
    }
}

fn percent(p: &Progress) -> Option<u64> {
    let share = match (p.fraction, p.size) {
        (Some(f), _) => f,
        (None, Some(size)) if size > 0 => p.downloaded as f64 / size as f64,
        _ => return None,
    };
    share
        .is_finite()
        .then(|| (share.clamp(0.0, 1.0) * 100.0).floor() as u64)
}

fn download_title(name: &str, percent: Option<u64>) -> String {
    match percent {
        Some(p) => format!("{p}% {name}"),
        None => name.to_string(),
    }
}

/// What a request for a window does, given the windows that are open and being built.
#[derive(Debug, PartialEq, Eq)]
enum Claim {
    /// One of them is open: bring it forward.
    Show(String),
    /// Another request is building one of them right now (that one shows and focuses it).
    Busy,
    /// None is there: build the first label.
    Build,
}

fn decide(labels: &[String], is_open: impl Fn(&str) -> bool, opening: &[String]) -> Claim {
    if let Some(label) = labels.iter().find(|l| is_open(l)) {
        return Claim::Show(label.clone());
    }
    if labels.iter().any(|l| opening.contains(l)) {
        return Claim::Busy;
    }
    Claim::Build
}

/// Open (or focus) a window for `kind` with an optional entity id.
pub fn open(app: &AppHandle, kind: &str, id: Option<&str>) -> tauri::Result<()> {
    let labels = same_window(kind, id);
    let Some(_opening) = claim(app, kind, &labels) else {
        return Ok(());
    };
    let label = &labels[0];
    // A `#` inside WebviewUrl::App is percent-encoded into the path, so the page is loaded
    // plainly and the hash route is set before any app script runs.
    let route = match id {
        Some(id) => format!("/{kind}/{id}"),
        None => format!("/{kind}"),
    };
    create(app, kind, label, &route)
}

/// How many windows of a per-download `kind` ("complete", "progress": labelled `{kind}-{id}`)
/// are open or being built.
pub fn count(app: &AppHandle, kind: &str) -> usize {
    let prefix = format!("{kind}-");
    let building: Vec<String> = OPENING
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter(|l| l.starts_with(&prefix))
        .cloned()
        .collect();
    let open: Vec<String> = app
        .webview_windows()
        .into_keys()
        .filter(|l| l.starts_with(&prefix))
        .collect();
    open.len() + building.iter().filter(|l| !open.contains(l)).count()
}

/// Brings forward the window of `labels` that exists; otherwise the right to build the first, or
/// `None` when another request is building one of them right now (that one shows and focuses it).
/// The open windows and those being built are checked under one lock, so two requests at the same
/// moment can't both build one.
fn claim(app: &AppHandle, kind: &str, labels: &[String]) -> Option<Opening> {
    let mut opening = OPENING.lock().unwrap_or_else(|e| e.into_inner());
    match decide(labels, |l| app.get_webview_window(l).is_some(), &opening) {
        Claim::Show(label) => {
            drop(opening);
            if let Some(w) = app.get_webview_window(&label) {
                bring_app_forward(app, kind);
                let _ = w.unminimize();
                let _ = w.show();
                let _ = w.set_focus();
            }
            None
        }
        Claim::Busy => None,
        Claim::Build => {
            opening.push(labels[0].clone());
            Some(Opening(labels[0].clone()))
        }
    }
}

/// The Tools window (one, whatever it was opened for): an open one gets the request as a
/// `tools-request` event and comes forward; a new one reads it from its route.
pub fn open_tools(app: &AppHandle, request: &serde_json::Value) -> tauri::Result<()> {
    if let Some(w) = app.get_webview_window("tools") {
        let _ = app.emit_to("tools", "tools-request", request);
        bring_app_forward(app, "tools");
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        return Ok(());
    }
    let tab = match request.get("tab").and_then(|t| t.as_str()) {
        Some("shrink") => "shrink",
        _ => "convert",
    };
    let has_files = request
        .get("paths")
        .and_then(|p| p.as_array())
        .is_some_and(|p| !p.is_empty());
    let route = if has_files {
        let hex: String = request
            .to_string()
            .bytes()
            .map(|b| format!("{b:02x}"))
            .collect();
        format!("/tools/{tab}/{hex}")
    } else {
        format!("/tools/{tab}")
    };
    let Some(_opening) = claim(app, "tools", &["tools".to_string()]) else {
        return Ok(());
    };
    create(app, "tools", "tools", &route)
}

/// The Prism Send window: an open one gets the files as a `send-request` event and comes
/// forward; a new one reads them from its route.
pub fn open_send(app: &AppHandle, paths: Vec<std::path::PathBuf>) -> tauri::Result<()> {
    let request = serde_json::json!({ "paths": paths });
    if let Some(w) = app.get_webview_window("send") {
        if !paths.is_empty() {
            let _ = app.emit_to("send", "send-request", &request);
        }
        bring_app_forward(app, "send");
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        return Ok(());
    }
    let route = if paths.is_empty() {
        "/send".to_string()
    } else {
        let hex: String = request
            .to_string()
            .bytes()
            .map(|b| format!("{b:02x}"))
            .collect();
        format!("/send/{hex}")
    };
    let Some(_opening) = claim(app, "send", &["send".to_string()]) else {
        return Ok(());
    };
    create(app, "send", "send", &route)
}

/// Interface size (#86): the zoom every window's page has now, as `f64` bits.
static ZOOM: AtomicU64 = AtomicU64::new(1.0f64.to_bits());

fn zoom() -> f64 {
    f64::from_bits(ZOOM.load(Ordering::SeqCst))
}

/// Windows' own "Text size" (Settings › Accessibility): WebView2 shows every page bigger by as
/// much, on top of the screen's scaling, so windows have to grow with it. Without that, dialogs
/// were cut off and their fields squeezed (#410). 1.0 when it isn't set, and on other systems.
fn text_scale() -> f64 {
    #[cfg(windows)]
    {
        // `PRISM_TEXT_SIZE` stands in for the setting, so tests don't have to change Windows.
        let percent = std::env::var("PRISM_TEXT_SIZE")
            .ok()
            .and_then(|v| v.parse().ok())
            .or_else(|| {
                winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
                    .open_subkey(r"Software\Microsoft\Accessibility")
                    .and_then(|k| k.get_value::<u32, _>("TextScaleFactor"))
                    .ok()
            });
        text_factor(percent)
    }
    #[cfg(not(windows))]
    1.0
}

/// Windows offers 100 to 225 %.
#[cfg_attr(not(windows), allow(dead_code))]
fn text_factor(percent: Option<u32>) -> f64 {
    f64::from(percent.unwrap_or(100).clamp(100, 225)) / 100.0
}

/// The smallest a kind of window can be resized to, at 100 %.
fn min_size(sp: &Spec) -> (f64, f64) {
    sp.min_size
        .unwrap_or((sp.width.min(420.0), sp.height.min(240.0)))
}

/// A window's size at the interface size (#86): bigger by as much as its page is zoomed, but not
/// past the screen (its content scrolls then).
fn zoomed(app: &AppHandle, (width, height): (f64, f64), zoom: f64) -> (f64, f64) {
    let (w, h) = (width * zoom, height * zoom);
    if zoom <= 1.0 {
        return (w, h);
    }
    match app.primary_monitor() {
        Ok(Some(m)) => {
            let area = m.work_area().size.to_logical::<f64>(m.scale_factor());
            (
                w.min(area.width - 40.0).max(width),
                h.min(area.height - 40.0).max(height),
            )
        }
        _ => (w, h),
    }
}

/// Settings › Appearance › Interface size (#86): zooms every window's page, as Ctrl+plus does in
/// a browser. Dialogs open bigger by as much (see `create`), and those open now grow or shrink
/// with it; the main window keeps its size, its layout fits whatever it has.
pub fn apply_zoom(app: &AppHandle, zoom: f64) {
    let before = f64::from_bits(ZOOM.swap(zoom.to_bits(), Ordering::SeqCst));
    if (zoom - before).abs() < 1e-6 {
        return;
    }
    for (label, w) in app.webview_windows() {
        let _ = w.set_zoom(zoom);
        // Prism Mini fits itself to its rows (MiniWindow.tsx).
        if label == "main" || label == "mini" {
            continue;
        }
        let kind = label
            .split_once('-')
            .map_or(label.as_str(), |(kind, _)| kind);
        let (min_w, min_h) = min_size(&spec(kind));
        let full = zoom * text_scale();
        let _ = w.set_min_size(Some(tauri::LogicalSize::new(min_w * full, min_h * full)));
        if let (Ok(size), Ok(pos)) = (w.inner_size(), w.outer_position()) {
            let k = zoom / before;
            let (width, height) = (f64::from(size.width) * k, f64::from(size.height) * k);
            let _ = w.set_size(tauri::PhysicalSize::new(
                width.round() as u32,
                height.round() as u32,
            ));
            // Around its middle, so it stays where it was.
            let _ = w.set_position(PhysicalPosition::new(
                pos.x - ((width - f64::from(size.width)) / 2.0).round() as i32,
                pos.y - ((height - f64::from(size.height)) / 2.0).round() as i32,
            ));
        }
    }
}

/// A dialog that comes back maximized, or as big as its screen, opens at its own size again: the
/// progress window, once maximized, opened full screen every time after (#224).
fn back_to_own_size(w: &WebviewWindow, width: f64, height: f64) {
    if w.is_maximized().unwrap_or(false) {
        let _ = w.unmaximize();
    }
    let (Ok(size), Ok(Some(monitor))) = (w.outer_size(), w.current_monitor()) else {
        return;
    };
    let area = monitor.work_area().size;
    if size.width >= area.width / 10 * 9 && size.height >= area.height / 10 * 9 {
        let _ = w.set_size(tauri::LogicalSize::new(width, height));
        let _ = w.center();
    }
}

/// The system's shadow around an undecorated window, like the main window's: without one, a light
/// window blended into the light window behind it. macOS gives it when the window is made; on
/// Linux there's none (the frame's own edge has to do).
///
/// On Windows it comes last, on the main thread, once the window has its size and place: a window
/// made with one still counts a title bar into its frame, and a size set before that settles (the
/// remembered one) came out that much taller, more on every opening. The shadow's frame is
/// taken from the inside, so the content gets its size back.
#[cfg(windows)]
fn add_shadow(window: &WebviewWindow) {
    if window.is_decorated().unwrap_or(false) {
        return;
    }
    crate::round_corners(window);
    // Still without a frame: the outer size is the content's.
    let Ok(size) = window.outer_size() else {
        return;
    };
    if window.set_shadow(true).is_ok() && !window.is_maximized().unwrap_or(false) {
        let _ = window.set_size(size);
    }
}

/// What each open window shows (its kind and route), to make it again (see `open_again`).
#[cfg(windows)]
static SHOWN: std::sync::Mutex<Vec<(String, String, String)>> = std::sync::Mutex::new(Vec::new());

#[cfg(windows)]
fn remember_route(app: &AppHandle, kind: &str, label: &str, route: &str) {
    let mut shown = SHOWN.lock().unwrap_or_else(|e| e.into_inner());
    shown.retain(|(l, ..)| l != label && app.get_webview_window(l).is_some());
    shown.push((label.into(), kind.into(), route.into()));
}

/// The web view behind a window ended for good (WebView2's browser process crashed or was ended):
/// nothing can be loaded into the empty window any more, so it is made again. A main window that
/// waits in the tray is only closed; opening Prism makes a new one. `just_made`: it may not have
/// been shown yet, so being hidden says nothing.
#[cfg(windows)]
pub fn open_again(app: &AppHandle, label: &str, just_made: bool) {
    static AGAIN: std::sync::LazyLock<crate::drawing::Limiter> =
        std::sync::LazyLock::new(|| crate::drawing::Limiter::new(3, Duration::from_secs(300)));
    if crate::QUITTING.load(Ordering::SeqCst) || AGAIN.again(label).is_none() {
        return;
    }
    let (app, label) = (app.clone(), label.to_string());
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(500));
        let Some(w) = app.get_webview_window(&label) else {
            return;
        };
        let visible = w.is_visible().unwrap_or(false);
        tracing::info!("making window {label} again");
        if label == "main" {
            remember_main(&w);
            let _ = w.destroy();
            if visible || (just_made && main_starts_visible(&app)) {
                MAIN_WANTED.store(true, Ordering::SeqCst);
                create_main(&app, true);
            }
            return;
        }
        let route = {
            let shown = SHOWN.lock().unwrap_or_else(|e| e.into_inner());
            shown.iter().find(|(l, ..)| *l == label).cloned()
        };
        let _ = w.destroy();
        let Some((_, kind, route)) = route.filter(|_| visible || just_made) else {
            return;
        };
        for _ in 0..60 {
            if app.get_webview_window(&label).is_none() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let Some(_opening) = claim(&app, &kind, std::slice::from_ref(&label)) else {
            return;
        };
        if let Err(e) = create(&app, &kind, &label, &route) {
            tracing::warn!("could not make window {label} again: {e}");
        }
    });
}

fn create(app: &AppHandle, kind: &str, label: &str, route: &str) -> tauri::Result<()> {
    #[cfg(windows)]
    remember_route(app, kind, label, route);
    let sp = spec(kind);
    // Interface size (#86): the page is zoomed, so the window is bigger by as much.
    let zoom = zoom();
    let text = text_scale();
    let (width, height) = zoomed(app, (sp.width, sp.height), zoom * text);
    let (min_w, min_h) = min_size(&sp);
    let full = zoom * text;
    let (min_w, min_h) = ((min_w * full).min(width), (min_h * full).min(height));
    // `__PRISM_TEXT_SCALE__`: for windows that fit themselves to their content (lib/zoom.ts).
    let init = format!(
        "if (!location.hash) history.replaceState(null, '', '#{route}'); window.__PRISM_TEXT_SCALE__ = {text};"
    );
    let builder = WebviewWindowBuilder::new(app, label, WebviewUrl::App("index.html".into()))
        .initialization_script(&init)
        .title(
            download_name(app, kind, label)
                .as_deref()
                .unwrap_or(sp.title),
        )
        .inner_size(width, height)
        .min_inner_size(min_w, min_h)
        .resizable(sp.resizable)
        .decorations(
            app.state::<Core>().settings().appearance.system_title_bar
                && !matches!(kind, "mini" | "dropzone"),
        )
        .transparent(true)
        // See `add_shadow`. The drop zone is a circle, and a square shadow wouldn't fit it.
        .shadow(cfg!(target_os = "macos") && kind != "dropzone")
        .always_on_top(sp.always_on_top)
        .skip_taskbar(matches!(kind, "mini" | "dropzone"))
        // Windows: hidden until the page has painted (no white flash). macOS and Linux: shown
        // right away (see `SHOW_ON_CREATE`). Corner windows are positioned first and shown below.
        .visible(SHOW_ON_CREATE && !matches!(kind, "mini" | "dropzone"))
        .focused(!matches!(kind, "mini" | "dropzone"));
    // HTML5 drag & drop (links from the browser) instead of Tauri's file-only handler, except in
    // the Tools and Prism Send windows: files dropped there need their paths, which only Tauri's
    // handler gives.
    let builder = if kind == "tools" || kind == "send" {
        builder
    } else {
        builder.disable_drag_drop_handler()
    };
    let builder = if matches!(kind, "mini" | "dropzone") {
        builder
    } else {
        builder.center()
    };
    let window = builder.build()?;
    if zoom != 1.0 {
        let _ = window.set_zoom(zoom);
    }
    if TOP_UNTIL_FOCUSED.contains(&kind) {
        let w = window.clone();
        window.on_window_event(move |e| {
            if let tauri::WindowEvent::Focused(true) = e {
                let _ = w.set_always_on_top(false);
            }
        });
    }
    if REMEMBER_POSITION.contains(&kind) {
        // Where this kind of dialog was last closed, if that monitor is still there. On the main
        // thread: the plugin holds its state's lock while it moves the window, and its own event
        // handlers take that lock on the main thread, so from here the two waited on each other.
        let w = window.clone();
        let size = REMEMBER_SIZE.contains(&kind);
        let _ = app.run_on_main_thread(move || {
            use tauri_plugin_window_state::{StateFlags, WindowExt};
            let flags = if size {
                StateFlags::POSITION | StateFlags::SIZE
            } else {
                StateFlags::POSITION
            };
            let _ = w.restore_state(flags);
            back_to_own_size(&w, width, height);
        });
    }
    #[cfg(windows)]
    if kind != "dropzone" {
        let w = window.clone();
        let _ = app.run_on_main_thread(move || add_shadow(&w));
    }
    if matches!(kind, "mini" | "dropzone") {
        place_bottom_right(&window, kind == "dropzone");
        if SHOW_ON_CREATE {
            let _ = window.show();
        }
    }
    bring_app_forward(app, kind);
    // The page calls `show()` itself once it has rendered (no white flash). A webview that
    // never paints while hidden (WKWebView can pause animation frames for invisible windows)
    // must not leave the dialog invisible, so show it anyway after a moment.
    let fallback = window.clone();
    let what = label.to_string();
    std::thread::spawn(move || {
        // One that has been there and hid itself again (the finished window while Windows asks
        // about the file, #466) stays hidden.
        for _ in 0..30 {
            std::thread::sleep(Duration::from_millis(50));
            if fallback.is_visible().unwrap_or(true) {
                return;
            }
        }
        tracing::warn!("window {what} did not show itself; showing it");
        let _ = fallback.show();
        let _ = fallback.set_focus();
    });
    tracing::info!("opened window {label}");
    Ok(())
}

/// On macOS a background app's new window opens behind the browser; activate the app so
/// dialogs (Download File, video picker, …) come to the front.
fn bring_app_forward(app: &AppHandle, kind: &str) {
    #[cfg(target_os = "macos")]
    if !matches!(kind, "mini" | "dropzone") {
        let _ = app.show();
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (app, kind);
}

fn place_bottom_right(window: &WebviewWindow, higher: bool) {
    if let (Ok(Some(monitor)), Ok(size)) = (window.current_monitor(), window.outer_size()) {
        let area = monitor.work_area();
        let margin = (24.0 * monitor.scale_factor()) as i32;
        let x = area.position.x + area.size.width as i32 - size.width as i32 - margin;
        let lift = if higher {
            (260.0 * monitor.scale_factor()) as i32
        } else {
            0
        };
        let y = area.position.y + area.size.height as i32 - size.height as i32 - margin - lift;
        let _ = window.set_position(PhysicalPosition::new(x, y));
    }
}

pub fn open_details(app: &AppHandle, id: &str) -> tauri::Result<()> {
    open(app, "details", Some(id))
}

/// The auto-opened progress popup: a simpler window than `open_details`, but the same download's
/// window all the same. With its details window open there is no second one (#374), and the
/// details asked for while it is open bring it forward (see `ONE_PER_DOWNLOAD`).
pub fn open_progress(app: &AppHandle, id: &str) -> tauri::Result<()> {
    open(app, "progress", Some(id))
}

/// Closes the auto-opened progress popup for `id`, if one is open (used when the download
/// finishes — the completion dialog takes over, so the simpler popup doesn't need to linger).
pub fn close_progress(app: &AppHandle, id: &str) {
    if let Some(w) = app.get_webview_window(&format!("progress-{id}")) {
        dispose(&w);
    }
}

/// How long a closed window stays hidden on macOS before it's destroyed (#233).
const DISPOSE_AFTER: Duration = Duration::from_millis(800);

/// Closes a window other than the main one for good. macOS (#233): WebKit could still refresh
/// the layers of a page it had just torn down and crash the whole app (a short-lived "Download
/// complete" window), so there the window is hidden first and destroyed once nothing draws it.
/// One opened again meanwhile (same label, shown again by `claim`) is kept.
pub fn dispose(window: &WebviewWindow) {
    // Windows: the next window of its kind opens where this one was last; a maximized one left
    // the screen's top left corner, and the next one opened there, small.
    if cfg!(windows) && window.is_maximized().unwrap_or(false) {
        let _ = window.hide();
        let _ = window.unmaximize();
    }
    if cfg!(target_os = "macos") {
        let _ = window.hide();
        let w = window.clone();
        std::thread::spawn(move || {
            std::thread::sleep(DISPOSE_AFTER);
            if !w.is_visible().unwrap_or(false) {
                let _ = w.destroy();
            }
        });
    } else {
        let _ = window.destroy();
    }
}

fn toggle(app: &AppHandle, kind: &str) -> tauri::Result<bool> {
    if let Some(w) = app.get_webview_window(kind) {
        dispose(&w);
        Ok(false)
    } else {
        open(app, kind, None)?;
        Ok(true)
    }
}

pub fn toggle_mini(app: &AppHandle) -> tauri::Result<bool> {
    toggle(app, "mini")
}

pub fn toggle_dropzone(app: &AppHandle) -> tauri::Result<bool> {
    toggle(app, "dropzone")
}

/// How long the main window waits hidden in the tray before it is closed to free its web view's
/// memory (#11: WebView2 keeps 100+ MB that downloads don't need). Opening Prism creates a new
/// one; a quick close and reopen keeps the same window.
#[cfg(not(target_os = "macos"))]
const RELEASE_HIDDEN_MAIN_AFTER: Duration = Duration::from_secs(60);

/// Set once the user opens the main window, so a newly created one shows itself after its first
/// paint (see `commands::main_window_starts_visible`).
pub static MAIN_WANTED: AtomicBool = AtomicBool::new(false);

/// The main window is created hidden and the page shows it after its first paint, unless Prism
/// started in the background (autostart) or "Start minimized" is on: then it stays in the tray
/// until the user opens it. A main window created again (after it was closed in the tray, see
/// `release_main_later`) is one the user asked for.
pub fn main_starts_visible(app: &AppHandle) -> bool {
    let background = crate::STARTED_IN_BACKGROUND.load(Ordering::Relaxed);
    MAIN_WANTED.load(Ordering::SeqCst)
        || app
            .state::<Core>()
            .settings()
            .general
            .starts_with_main_window(background)
}

/// A new main window is on its way; another "Open Prism" meanwhile has nothing to do.
static CREATING_MAIN: AtomicBool = AtomicBool::new(false);
/// Counts trips to the tray and reopenings: only the latest trip's timer may close the window.
#[cfg(not(target_os = "macos"))]
static TRAY_TRIP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn show_main(app: &AppHandle) {
    MAIN_WANTED.store(true, Ordering::SeqCst);
    update_dock(app, true);
    #[cfg(not(target_os = "macos"))]
    TRAY_TRIP.fetch_add(1, Ordering::SeqCst);
    if CREATING_MAIN.load(Ordering::SeqCst) {
        return;
    }
    match app.get_webview_window("main") {
        // Linux (#18): a transparent WebKitGTK window that was hidden can come back without
        // painting anything — invisible, though the desktop shows it as open (KDE Plasma). A new
        // window always paints, so a hidden main window is replaced instead of shown again.
        Some(w) if cfg!(target_os = "linux") && !w.is_visible().unwrap_or(true) => {
            let _ = w.destroy();
            create_main(app, true);
        }
        Some(w) => {
            let _ = w.unminimize();
            let _ = w.show();
            let _ = w.set_focus();
        }
        None => create_main(app, true),
    }
}

/// Linux (#236): whether the main window gets the system's title bar. GTK gives a window one, or
/// not, when it is created: added to a window created without one (the setting switched on while
/// Prism runs), it left the window with no buttons at all on KDE Plasma Wayland. So on Linux the
/// main window is created with the setting (see `main.rs` for the first one) and a change makes a
/// new window instead of switching the frame of the one that is open.
fn main_title_bar(app: &AppHandle) -> bool {
    app.state::<Core>().settings().appearance.system_title_bar
}

/// Linux (#236): a main window whose title bar is not what the setting asks for is replaced by
/// a new one created with it; a hidden one is only closed (opening Prism creates the new one).
/// `show`: whether the new window is shown. Returns whether the window was replaced.
pub fn match_main_title_bar(app: &AppHandle, show: bool) -> bool {
    let Some(w) = app.get_webview_window("main") else {
        return false;
    };
    let wanted = main_title_bar(app);
    if w.is_decorated().unwrap_or(wanted) == wanted || CREATING_MAIN.load(Ordering::SeqCst) {
        return false;
    }
    tracing::info!(
        "the main window opens again {} the system's title bar",
        if wanted { "with" } else { "without" }
    );
    let _ = w.destroy();
    if show {
        MAIN_WANTED.store(true, Ordering::SeqCst);
        create_main(app, true);
    }
    true
}

/// A window's rectangle in physical pixels (only Windows fits windows into the work area).
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Rect {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl Rect {
    fn overlap(&self, other: &Rect) -> u64 {
        let w =
            (self.x + self.width as i32).min(other.x + other.width as i32) - self.x.max(other.x);
        let h =
            (self.y + self.height as i32).min(other.y + other.height as i32) - self.y.max(other.y);
        if w > 0 && h > 0 {
            w as u64 * h as u64
        } else {
            0
        }
    }
}

/// Shrinks `window` until it fits `work` and moves it inside, so its bottom edge can't end up
/// under the taskbar, nor its top above the screen.
#[cfg_attr(not(windows), allow(dead_code))]
fn fit_into_work_area(window: Rect, work: Rect) -> Rect {
    let width = window.width.min(work.width);
    let height = window.height.min(work.height);
    let right = work.x + (work.width - width) as i32;
    let bottom = work.y + (work.height - height) as i32;
    Rect {
        x: window.x.clamp(work.x, right.max(work.x)),
        y: window.y.clamp(work.y, bottom.max(work.y)),
        width,
        height,
    }
}

/// Windows (#53): where the main window was just before it was closed to free memory, so the
/// window created in its place comes back as it was (see [`restore_main`]).
#[cfg(windows)]
static MAIN_RECT: Mutex<Option<Rect>> = Mutex::new(None);

/// Windows (#53): the window-state plugin gives the main window its saved size before the
/// window's frame is final. The size then counts a title bar's frame, the window ends up with a
/// shadow's, and it came back 30 px taller (at 100 %) on every start or reopening from the tray.
/// The frame has settled by now, so the saved rectangle is applied again, inside the work area
/// of the monitor it's mostly on. A maximized window is left alone. Idea and measurements from
/// PR #61 by karayelxyz.
pub fn restore_main(app: &AppHandle, main: &WebviewWindow) {
    #[cfg(windows)]
    {
        if main.is_maximized().unwrap_or(false) || main.is_fullscreen().unwrap_or(false) {
            return;
        }
        let remembered = MAIN_RECT.lock().unwrap_or_else(|e| e.into_inner()).take();
        let Some(saved) = remembered.or_else(|| saved_main_rect(app)) else {
            return;
        };
        // The saved position is the outer corner and the shadow sits around the content: the
        // content is what has to stay inside the work area.
        let (left, top) = match (main.outer_position(), main.inner_position()) {
            (Ok(outer), Ok(inner)) => (inner.x - outer.x, inner.y - outer.y),
            _ => (0, 0),
        };
        let content = Rect {
            x: saved.x + left,
            y: saved.y + top,
            ..saved
        };
        let Some(work) = main.available_monitors().ok().and_then(|monitors| {
            monitors
                .iter()
                .map(|m| {
                    let a = m.work_area();
                    Rect {
                        x: a.position.x,
                        y: a.position.y,
                        width: a.size.width,
                        height: a.size.height,
                    }
                })
                .max_by_key(|work| content.overlap(work))
                .filter(|work| content.overlap(work) > 0)
        }) else {
            return;
        };
        let fitted = fit_into_work_area(content, work);
        let _ = main.set_position(PhysicalPosition::new(fitted.x - left, fitted.y - top));
        let _ = main.set_size(tauri::PhysicalSize::new(fitted.width, fitted.height));
    }
    #[cfg(not(windows))]
    let _ = (app, main);
}

/// Windows (#53): remembers the main window before it's closed to free memory.
#[cfg(not(target_os = "macos"))]
fn remember_main(window: &WebviewWindow) {
    #[cfg(windows)]
    {
        if window.is_maximized().unwrap_or(false) || window.is_fullscreen().unwrap_or(false) {
            return;
        }
        if let (Ok(position), Ok(size)) = (window.outer_position(), window.inner_size()) {
            *MAIN_RECT.lock().unwrap_or_else(|e| e.into_inner()) = Some(Rect {
                x: position.x,
                y: position.y,
                width: size.width,
                height: size.height,
            });
        }
    }
    #[cfg(not(windows))]
    let _ = window;
}

/// The main window's size and position as the plugin last saved them (its cache is private, so
/// from the file it writes, in its own format). Nothing when there's none or it looks wrong.
#[cfg(windows)]
fn saved_main_rect(app: &AppHandle) -> Option<Rect> {
    let path = app
        .path()
        .app_config_dir()
        .ok()?
        .join(tauri_plugin_window_state::DEFAULT_FILENAME);
    let state: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    let main = state.get("main")?;
    if main.get("maximized").and_then(|v| v.as_bool()) == Some(true) {
        return None;
    }
    let number = |key: &str| main.get(key).and_then(|v| v.as_i64());
    let (width, height) = (number("width")?, number("height")?);
    if width <= 0 || height <= 0 {
        return None;
    }
    Some(Rect {
        x: i32::try_from(number("x")?).ok()?,
        y: i32::try_from(number("y")?).ok()?,
        width: u32::try_from(width).ok()?,
        height: u32::try_from(height).ok()?,
    })
}

/// Creates the main window again from its configuration (it was closed while in the tray, or, on
/// Linux, its title bar changed). macOS and Linux show it at once when `show` is set; elsewhere
/// the page shows it after its first paint.
fn create_main(app: &AppHandle, show: bool) {
    if CREATING_MAIN.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    // Off the caller's thread: building a window inside an event handler can deadlock WebView2.
    std::thread::spawn(move || {
        // A window that is being destroyed keeps its label for a moment.
        for _ in 0..60 {
            if app.get_webview_window("main").is_none() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let built = (|| -> tauri::Result<WebviewWindow> {
            let config = app
                .config()
                .app
                .windows
                .iter()
                .find(|c| c.label == "main")
                .cloned()
                .ok_or(tauri::Error::WindowNotFound)?;
            let builder = WebviewWindowBuilder::from_config(&app, &config)?;
            // Linux (#236): with the title bar the setting asks for, from the start.
            let builder = if cfg!(target_os = "linux") {
                builder.decorations(main_title_bar(&app))
            } else {
                builder
            };
            builder.build()
        })();
        CREATING_MAIN.store(false, Ordering::SeqCst);
        match built {
            Ok(window) => {
                tracing::info!("opened the main window again");
                crate::apply_window_material(&window, &app.state::<Core>().settings());
                if zoom() != 1.0 {
                    let _ = window.set_zoom(zoom());
                }
                restore_main(&app, &window);
                // macOS and Linux show it now (see `SHOW_ON_CREATE`).
                if SHOW_ON_CREATE && show {
                    let _ = window.show();
                    let _ = window.set_focus();
                }
                // The page shows the window after its first paint; this is only a fallback.
                std::thread::sleep(Duration::from_millis(1500));
                if show && !window.is_visible().unwrap_or(true) {
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            }
            Err(e) => tracing::error!("could not open the main window: {e}"),
        }
    });
}

/// macOS (#34): the Dock icon as last set — 0 shown (the default), 1 hidden.
#[cfg(target_os = "macos")]
static DOCK_HIDDEN: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// macOS (#34): with "Hide the Dock icon" on, Prism has no Dock icon while it waits in the menu
/// bar; while the main window is open the icon is there, so Cmd+Tab and the menu bar work.
pub fn update_dock(app: &AppHandle, main_open: bool) {
    #[cfg(target_os = "macos")]
    {
        let hide = !main_open && app.state::<Core>().settings().general.hide_dock_icon;
        if hide {
            DOCK_HIDDEN.store(1, Ordering::SeqCst);
            let _ = app.set_dock_visibility(false);
            // macOS ignores hiding within a second of showing (it would leave a stray icon), so
            // a window closed right after it opened is checked again.
            let app = app.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(1200));
                if DOCK_HIDDEN.load(Ordering::SeqCst) == 1 && !main_is_open(&app) {
                    let _ = app.set_dock_visibility(false);
                }
            });
        } else if DOCK_HIDDEN.swap(0, Ordering::SeqCst) == 1 {
            let _ = app.set_dock_visibility(true);
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (app, main_open);
}

/// Whether the main window is on screen.
pub fn main_is_open(app: &AppHandle) -> bool {
    app.get_webview_window("main")
        .is_some_and(|w| w.is_visible().unwrap_or(false))
}

/// The main window went to the tray, or Prism started there: after a while the hidden window is
/// closed to free its memory (#11), and `show_main` creates it again. macOS keeps it.
pub fn release_main_later(app: &AppHandle) {
    #[cfg(not(target_os = "macos"))]
    {
        let trip = TRAY_TRIP.fetch_add(1, Ordering::SeqCst) + 1;
        let app = app.clone();
        std::thread::spawn(move || {
            std::thread::sleep(RELEASE_HIDDEN_MAIN_AFTER);
            if TRAY_TRIP.load(Ordering::SeqCst) != trip || CREATING_MAIN.load(Ordering::SeqCst) {
                return;
            }
            if let Some(w) = app.get_webview_window("main")
                && !w.is_visible().unwrap_or(true)
            {
                tracing::info!("closed the hidden main window to free its memory");
                remember_main(&w);
                let _ = w.destroy();
            }
        });
    }
    #[cfg(target_os = "macos")]
    let _ = app;
}

#[cfg(test)]
mod tests {
    use super::{Rect, fit_into_work_area};

    const WORK: Rect = Rect {
        x: 0,
        y: 0,
        width: 2560,
        height: 1392,
    };

    #[test]
    fn a_download_window_is_named_after_its_progress() {
        use super::{download_title, percent};
        use prism_core::model::Progress;
        let p = |downloaded, size, fraction| Progress {
            downloaded,
            size,
            fraction,
            ..Default::default()
        };
        assert_eq!(percent(&p(39, Some(1000), None)), Some(3));
        assert_eq!(percent(&p(1000, Some(1000), None)), Some(100));
        assert_eq!(percent(&p(39, None, None)), None);
        assert_eq!(percent(&p(39, Some(0), None)), None);
        assert_eq!(percent(&p(0, None, Some(0.5))), Some(50));
        assert_eq!(download_title("ubuntu.iso", Some(3)), "3% ubuntu.iso");
        assert_eq!(download_title("ubuntu.iso", None), "ubuntu.iso");
    }

    #[test]
    fn text_size_makes_windows_bigger_within_what_windows_offers() {
        use super::text_factor;
        assert_eq!(text_factor(None), 1.0);
        assert_eq!(text_factor(Some(148)), 1.48);
        assert_eq!(text_factor(Some(0)), 1.0);
        assert_eq!(text_factor(Some(900)), 2.25);
    }

    #[test]
    fn a_window_that_fits_is_left_alone() {
        let window = Rect {
            x: 100,
            y: 100,
            width: 1320,
            height: 1000,
        };
        assert_eq!(fit_into_work_area(window, WORK), window);
    }

    #[test]
    fn a_window_that_grew_is_pulled_back_inside() {
        // Taller than the work area (#53): shrunk, its bottom edge on the taskbar line.
        let grown = Rect {
            x: 290,
            y: 149,
            width: 1980,
            height: 1703,
        };
        assert_eq!(
            fit_into_work_area(grown, WORK),
            Rect {
                x: 290,
                y: 0,
                width: 1980,
                height: 1392
            }
        );
        // Fits, but hangs under the taskbar: moved up.
        let low = Rect {
            x: 100,
            y: 900,
            width: 1320,
            height: 1000,
        };
        assert_eq!(fit_into_work_area(low, WORK).y, 392);
        // Wider than the work area and left of it.
        let wide = Rect {
            x: -500,
            y: -40,
            width: 3000,
            height: 700,
        };
        assert_eq!(
            fit_into_work_area(wide, WORK),
            Rect {
                x: 0,
                y: 0,
                width: 2560,
                height: 700
            }
        );
    }

    #[test]
    fn one_saved_state_per_kind_of_window() {
        use super::state_label;
        assert_eq!(state_label("main"), "main");
        assert_eq!(state_label("details-82a9a65b"), "details");
        assert_eq!(state_label("mini"), "mini");
        if cfg!(windows) {
            assert_eq!(state_label("capture-1f2e"), "capture");
            assert_eq!(state_label("video-1f2e"), "video");
            assert_eq!(state_label("addurl"), "addurl");
        } else {
            assert_eq!(state_label("capture-1f2e"), "capture-1f2e");
        }
    }

    #[test]
    fn a_download_has_one_window_whichever_kind_is_asked_for() {
        use super::{Claim, decide, same_window};
        let labels = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            same_window("progress", Some("ab12")),
            labels(&["progress-ab12", "details-ab12"])
        );
        assert_eq!(
            same_window("details", Some("ab12")),
            labels(&["details-ab12", "progress-ab12"])
        );
        // Other windows stand only for themselves.
        assert_eq!(
            same_window("complete", Some("ab12")),
            labels(&["complete-ab12"])
        );
        assert_eq!(same_window("addurl", None), labels(&["addurl"]));

        // #374: the download's progress window is open; its details (a double click in the list
        // after reopening the main window) bring that one forward instead of a second window.
        let open = ["progress-ab12".to_string()];
        let is_open = |l: &str| open.iter().any(|o| o == l);
        assert_eq!(
            decide(&same_window("details", Some("ab12")), is_open, &[]),
            Claim::Show("progress-ab12".into())
        );
        // …and the download starting again doesn't open one beside its details window.
        let open = ["details-ab12".to_string()];
        let is_open = |l: &str| open.iter().any(|o| o == l);
        assert_eq!(
            decide(&same_window("progress", Some("ab12")), is_open, &[]),
            Claim::Show("details-ab12".into())
        );
        // One being built (not registered yet) is waited for, whichever kind it is.
        assert_eq!(
            decide(
                &same_window("details", Some("ab12")),
                |_| false,
                &labels(&["progress-ab12"])
            ),
            Claim::Busy
        );
        // Another download's windows don't count.
        assert_eq!(
            decide(
                &same_window("progress", Some("ab12")),
                |l| l == "details-cd34",
                &labels(&["progress-cd34"])
            ),
            Claim::Build
        );
    }

    #[test]
    fn the_monitor_a_window_is_mostly_on_wins() {
        let left = Rect {
            x: -1920,
            y: 0,
            width: 1920,
            height: 1040,
        };
        // Mostly on the right monitor, a little on the left one.
        let window = Rect {
            x: -100,
            y: 50,
            width: 1300,
            height: 800,
        };
        assert!(window.overlap(&WORK) > window.overlap(&left));
        assert_eq!(window.overlap(&Rect { x: 5000, ..WORK }), 0);
    }
}
