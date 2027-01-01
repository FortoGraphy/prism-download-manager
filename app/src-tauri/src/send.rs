//! Prism Send in the app. The service runs while the Prism Send window is open (it starts when
//! the window's page asks, and stops when the window goes away); its events go to that window,
//! and received files join the download list.

use crate::windows;
use prism_core::manager::Core;
use prism_core::settings::SendFavourite;
use prism_send::{
    Device, Direction, HistoryEntry, IncomingRequest, SendConfig, SendEvent, SendItem, SendService,
    Status, TransferInfo, TransferState, names,
};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager, State};

type CmdResult<T> = Result<T, String>;

pub struct Send(pub Arc<SendService>);

/// Everything the window shows when it opens.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    status: Status,
    devices: Vec<Device>,
    transfers: Vec<TransferInfo>,
    history: Vec<HistoryEntry>,
    request: Option<IncomingRequest>,
    folder: PathBuf,
}

pub fn init(app: &AppHandle) {
    let svc = Arc::new(SendService::new());
    app.manage(Send(svc.clone()));
    let mut rx = svc.subscribe();
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        use tokio::sync::broadcast::error::RecvError;
        loop {
            match rx.recv().await {
                Ok(e) => on_event(&app, e),
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => break,
            }
        }
    });
}

/// The end of a transfer of files: the "Download complete" sound, and a notification when the
/// Prism Send window isn't the one in front. Each transfer once (its last state can come twice).
fn finished(app: &AppHandle, t: &TransferInfo) {
    use tauri_plugin_notification::NotificationExt;
    static SEEN: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    if !matches!(t.state, TransferState::Done | TransferState::Partial) || t.text.is_some() {
        return;
    }
    {
        let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
        if seen.contains(&t.id) {
            return;
        }
        if seen.len() > 200 {
            seen.clear();
        }
        seen.push(t.id.clone());
    }
    let core = app.state::<Core>();
    core.sound_complete();
    let in_front = app
        .get_webview_window("send")
        .is_some_and(|w| w.is_focused().unwrap_or(false));
    if in_front || !core.settings().general.notifications {
        return;
    }
    let _ = app
        .notification()
        .builder()
        .title("Prism Send")
        .body(summary(t))
        .show();
}

/// "video.mp4 (+2) → Blue Beam", or "← Blue Beam" for files that came in.
fn summary(t: &TransferInfo) -> String {
    let first = t.files.first().map(|f| f.name.as_str()).unwrap_or_default();
    let more = match t.file_count {
        0 | 1 => String::new(),
        n => format!(" (+{})", n - 1),
    };
    let arrow = match t.direction {
        Direction::Out => "→",
        Direction::In => "←",
    };
    format!("{first}{more} {arrow} {}", t.device.alias)
}

fn on_event(app: &AppHandle, e: SendEvent) {
    match &e {
        SendEvent::Received { path, from, .. } => {
            let core = app.state::<Core>();
            if core.settings().send.add_to_list
                && let Err(err) = core.add_received_file(path, from)
            {
                tracing::warn!(
                    "Prism Send: {} not added to the list: {err:#}",
                    path.display()
                );
            }
        }
        SendEvent::Transfer(t) => finished(app, t),
        // Someone wants to send something: the window asks for attention if it's in the back.
        SendEvent::Request(_) | SendEvent::Message(_) => {
            if let Some(w) = app.get_webview_window("send")
                && !w.is_focused().unwrap_or(false)
            {
                let _ = w.request_user_attention(Some(tauri::UserAttentionType::Informational));
            }
        }
        _ => {}
    }
    let _ = app.emit_to("send", "send-event", &e);
}

/// Tests (e2e): `PRISM_SEND_LOOPBACK=1` listens on 127.0.0.1 only and doesn't announce;
/// `PRISM_SEND_PORT` picks the port.
fn config(core: &Core) -> SendConfig {
    let s = core.settings();
    let loopback = std::env::var("PRISM_SEND_LOOPBACK").is_ok_and(|v| v == "1");
    let port = std::env::var("PRISM_SEND_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(prism_send::proto::DEFAULT_PORT);
    SendConfig {
        alias: s.send.alias.clone(),
        port,
        data_dir: core.data_dir().to_path_buf(),
        folder: s.send.receive_dir(&s.downloads),
        pin: Some(s.send.pin.trim().to_string()).filter(|p| !p.is_empty()),
        favourites: s
            .send
            .favourites
            .iter()
            .map(|f| f.fingerprint.clone())
            .collect(),
        fast: s.send.fast,
        loopback,
    }
}

/// The first time: one of the ready-made names, kept from then on.
fn ensure_alias(core: &Core) {
    if core.settings().send.alias.trim().is_empty() {
        let name = names::random_name();
        if let Err(e) = core.update_settings(&serde_json::json!({ "send": { "alias": name } })) {
            tracing::warn!("Prism Send: could not save the device name: {e:#}");
        }
    }
}

fn snapshot(core: &Core, svc: &SendService) -> Snapshot {
    let s = core.settings();
    Snapshot {
        status: svc.status(),
        devices: svc.devices(),
        transfers: svc.transfers(),
        history: svc.history(),
        request: svc.pending_request(),
        folder: s.send.receive_dir(&s.downloads),
    }
}

/// Starts listening (the window opened) and returns what to show.
#[tauri::command]
pub async fn send_start(core: State<'_, Core>, send: State<'_, Send>) -> CmdResult<Snapshot> {
    ensure_alias(&core);
    send.0
        .start(config(&core))
        .await
        .map_err(|e| format!("{e:#}"))?;
    Ok(snapshot(&core, &send.0))
}

/// Stops listening (also done when the window goes away).
#[tauri::command]
pub async fn send_stop(send: State<'_, Send>) -> CmdResult<()> {
    send.0.stop().await;
    Ok(())
}

/// The window was closed or destroyed.
pub fn window_gone(app: &AppHandle) {
    let Some(send) = app.try_state::<Send>() else {
        return;
    };
    let svc = send.0.clone();
    tauri::async_runtime::spawn(async move { svc.stop().await });
}

/// Changes Prism Send's settings (`{alias?, pin?, fast?, folder?, addToList?}`) and applies them.
#[tauri::command]
pub async fn send_update(
    core: State<'_, Core>,
    send: State<'_, Send>,
    patch: serde_json::Value,
) -> CmdResult<Snapshot> {
    let mut patch = patch;
    if let Some(alias) = patch.get("alias").and_then(|a| a.as_str()) {
        let clean = names::clean_alias(alias);
        if clean.is_empty() {
            return Err("emptyName".into());
        }
        patch["alias"] = serde_json::Value::String(clean);
    }
    if let Some(pin) = patch.get("pin").and_then(|p| p.as_str()) {
        let pin = pin.trim().to_string();
        if pin.chars().count() > 32 {
            return Err("pinTooLong".into());
        }
        patch["pin"] = serde_json::Value::String(pin);
    }
    core.update_settings(&serde_json::json!({ "send": patch }))
        .map_err(|e| format!("{e:#}"))?;
    if send.0.is_running() {
        send.0.set_config(config(&core));
    }
    Ok(snapshot(&core, &send.0))
}

/// A device's files come in without asking (or not any more).
#[tauri::command]
pub async fn send_set_favourite(
    core: State<'_, Core>,
    send: State<'_, Send>,
    fingerprint: String,
    alias: String,
    on: bool,
) -> CmdResult<Snapshot> {
    set_favourite(&core, &send.0, &fingerprint, &alias, on)?;
    Ok(snapshot(&core, &send.0))
}

fn set_favourite(
    core: &Core,
    svc: &SendService,
    fingerprint: &str,
    alias: &str,
    on: bool,
) -> CmdResult<()> {
    if fingerprint.trim().is_empty() || fingerprint.contains(':') {
        return Err("noFingerprint".into());
    }
    let mut list = core.settings().send.favourites;
    list.retain(|f| f.fingerprint != fingerprint);
    if on {
        list.push(SendFavourite {
            fingerprint: fingerprint.to_string(),
            alias: names::clean_alias(alias),
        });
    }
    core.update_settings(&serde_json::json!({ "send": { "favourites": list } }))
        .map_err(|e| format!("{e:#}"))?;
    if svc.is_running() {
        svc.set_config(config(core));
    }
    Ok(())
}

#[tauri::command]
pub async fn send_check_route(
    send: State<'_, Send>,
    id: String,
) -> CmdResult<prism_send::RouteStatus> {
    Ok(send.0.routes(&id).await)
}

#[tauri::command]
pub async fn send_refresh(send: State<'_, Send>) -> CmdResult<()> {
    send.0.refresh();
    Ok(())
}

/// Adds a device by its address; the error is a code the window explains.
#[tauri::command]
pub async fn send_add_device(send: State<'_, Send>, address: String) -> CmdResult<Device> {
    send.0.add_device(&address).await
}

#[tauri::command]
pub async fn send_remove_device(send: State<'_, Send>, id: String) -> CmdResult<()> {
    send.0.remove_device(&id);
    Ok(())
}

/// Sends files, folders or a text to the devices; one transfer per device.
#[tauri::command]
pub async fn send_items(
    send: State<'_, Send>,
    devices: Vec<String>,
    items: Vec<SendItem>,
    endpoints: Option<Vec<String>>,
) -> CmdResult<Vec<String>> {
    if let Some(ips) = endpoints {
        return send.0.send_selected(&devices, &ips, items);
    }
    send.0.send(&devices, items)
}

#[tauri::command]
pub async fn send_pin(
    send: State<'_, Send>,
    transfer: String,
    pin: Option<String>,
) -> CmdResult<()> {
    send.0.provide_pin(&transfer, pin);
    Ok(())
}

#[tauri::command]
pub async fn send_cancel(send: State<'_, Send>, transfer: String) -> CmdResult<()> {
    send.0.cancel(&transfer).await;
    Ok(())
}

/// The answer to a request: all files, some, or none; `remember` lets this device's files in
/// without asking from now on (only a device whose certificate proved who it is).
#[tauri::command]
pub async fn send_respond(
    core: State<'_, Core>,
    send: State<'_, Send>,
    request: String,
    accept: bool,
    files: Option<Vec<String>>,
    remember: bool,
) -> CmdResult<()> {
    if accept
        && remember
        && let Some(r) = send.0.pending_request().filter(|r| r.id == request)
        && r.verified
    {
        let _ = set_favourite(&core, &send.0, &r.device.id, &r.device.alias, true);
    }
    send.0.respond(&request, accept, files);
    Ok(())
}

#[tauri::command]
pub async fn send_clear_history(send: State<'_, Send>) -> CmdResult<()> {
    send.0.clear_history();
    Ok(())
}

/// A file or folder picked to send: its size (a folder's: everything in it).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PathInfo {
    path: PathBuf,
    name: String,
    size: u64,
    folder: bool,
    /// Files in a folder (1 for a file).
    files: u64,
    missing: bool,
}

fn inspect(path: PathBuf) -> PathInfo {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string_lossy().to_string());
    let Ok(meta) = std::fs::metadata(&path) else {
        return PathInfo {
            path,
            name,
            size: 0,
            folder: false,
            files: 0,
            missing: true,
        };
    };
    if !meta.is_dir() {
        return PathInfo {
            path,
            name,
            size: meta.len(),
            folder: false,
            files: 1,
            missing: false,
        };
    }
    let (mut size, mut files) = (0u64, 0u64);
    let mut todo = vec![path.clone()];
    // A huge folder is counted only so far: the numbers are a hint.
    while let Some(dir) = todo.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                todo.push(e.path());
            } else if let Ok(m) = e.metadata() {
                size += m.len();
                files += 1;
            }
            if files >= 100_000 {
                todo.clear();
                break;
            }
        }
    }
    PathInfo {
        path,
        name,
        size,
        folder: true,
        files,
        missing: false,
    }
}

#[tauri::command]
pub async fn send_inspect(paths: Vec<PathBuf>) -> CmdResult<Vec<PathInfo>> {
    tauri::async_runtime::spawn_blocking(move || paths.into_iter().map(inspect).collect())
        .await
        .map_err(|e| e.to_string())
}

/// Opens (or brings forward) the Prism Send window, with files to send if given.
#[tauri::command]
pub async fn open_send(app: AppHandle, paths: Option<Vec<PathBuf>>) -> CmdResult<()> {
    windows::open_send(&app, paths.unwrap_or_default()).map_err(|e| e.to_string())
}
