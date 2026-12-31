//! In-app updates: GitHub's `latest.json` → download the signed package → checkpoint every
//! download → install → restart into the new version.

use std::sync::atomic::Ordering;

use prism_core::manager::Core;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::UpdaterExt;

use crate::commands::CmdResult;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub version: String,
    pub current: String,
    pub notes: Option<String>,
    /// `false` where the app can't replace itself (deb/rpm, portable): offer the website instead.
    pub can_install: bool,
}

/// Only installs the updater can replace in place: the per-user setup (NSIS), the macOS app
/// and the AppImage. MSI (per-machine) would get a second, per-user copy, deb/rpm belong to the
/// package manager and the portable zip must stay portable — those get the website instead.
fn can_self_update() -> bool {
    use tauri::utils::config::BundleType;
    // Microsoft Store installs are updated by the Store.
    if crate::packaged::is_packaged() {
        return false;
    }
    let portable = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join("portable.txt").exists()))
        .unwrap_or(false);
    if portable {
        return false;
    }
    match tauri::utils::platform::bundle_type() {
        Some(BundleType::Nsis | BundleType::App) => true,
        Some(BundleType::AppImage) => std::env::var_os("APPIMAGE").is_some(),
        _ => false,
    }
}

/// Translated by the update banner (`UpdateBanner.tsx`).
const READ_ONLY: &str = "Prism runs from a place where it can't be replaced. Move it to the Applications folder, open it from there and update again.";

/// The same for a Prism that already is in Applications: macOS still runs it from a read-only
/// copy while it carries the mark of a downloaded file (#450).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const QUARANTINED: &str = "macOS runs Prism from a read-only copy, although it is in the Applications folder. Quit Prism, run this in Terminal, then open Prism and update again: xattr -dr com.apple.quarantine /Applications/Prism.app";

/// What to say when Prism can't replace itself on a Mac.
fn read_only() -> &'static str {
    if cfg!(target_os = "macos") && std::path::Path::new("/Applications/Prism.app").exists() {
        QUARANTINED
    } else {
        READ_ONLY
    }
}

/// Why an update couldn't be put in place: "Read-only file system" (Prism opened from the disk
/// image or from Downloads) gets words that help.
#[cfg_attr(windows, allow(dead_code))]
fn install_error(e: &str) -> String {
    if e.contains("os error 30") || e.contains("Read-only file system") {
        return read_only().into();
    }
    format!("Install failed: {e}")
}

/// Where the updater looks for `latest.json` (tauri.conf.json); its host decides whether the
/// bypass list applies.
const UPDATE_ENDPOINT: &str =
    "https://github.com/FortoGraphy/prism-download-manager/releases/latest/download/latest.json";

/// The updater, through the proxy set in Settings › Proxy (#381). Without one it keeps its
/// own behaviour: the system proxy.
fn updater(app: &AppHandle) -> Result<tauri_plugin_updater::Updater, String> {
    let mut builder = app.updater_builder();
    if let Some(core) = app.try_state::<Core>()
        && let Some(proxy) = core.proxy_url_for(UPDATE_ENDPOINT)
    {
        match url::Url::parse(&proxy) {
            Ok(url) => builder = builder.proxy(url),
            Err(e) => tracing::warn!("update check: proxy ignored: {e}"),
        }
    }
    builder.build().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn check_update(app: AppHandle) -> CmdResult<Option<UpdateInfo>> {
    // The Store installs updates itself: never offer a download from GitHub there.
    if crate::packaged::is_packaged() {
        return Ok(None);
    }
    let update = updater(&app)?.check().await.map_err(|e| {
        tracing::info!("update check failed: {e}");
        e.to_string()
    })?;
    Ok(update.map(|u| UpdateInfo {
        version: u.version.clone(),
        current: u.current_version.clone(),
        notes: u.body.clone(),
        can_install: can_self_update(),
    }))
}

#[tauri::command]
pub async fn install_update(app: AppHandle) -> CmdResult<()> {
    if !can_self_update() {
        return Err("This installation is updated by your package manager or by hand.".into());
    }
    // macOS runs an app opened right from Downloads from a read-only copy (App Translocation):
    // nothing can be replaced there, so don't download the update first.
    if std::env::current_exe().is_ok_and(|p| p.to_string_lossy().contains("/AppTranslocation/")) {
        return Err(read_only().into());
    }
    let update = updater(&app)?
        .check()
        .await
        .map_err(|e| e.to_string())?
        .ok_or("Prism is up to date.")?;
    tracing::info!("downloading update {}", update.version);
    let mut received = 0u64;
    let bytes = update
        .download(
            |chunk, total| {
                received += chunk as u64;
                let _ = app.emit("update-progress", (received, total));
            },
            || {},
        )
        .await
        .map_err(|e| format!("Download failed: {e}"))?;
    install_and_restart(&app, update, bytes).await
}

/// Windows: the installer replaces the running app and exits it, so everything is saved
/// first (and the app restarts itself if the installer can't be started). macOS/Linux: the
/// bundle is replaced in place first, so a failure leaves the app fully working.
async fn install_and_restart(
    app: &AppHandle,
    update: tauri_plugin_updater::Update,
    bytes: Vec<u8>,
) -> CmdResult<()> {
    #[cfg(windows)]
    {
        shutdown_for_restart(app).await;
        tracing::info!("installing update {}", update.version);
        if let Err(e) = update.install(bytes) {
            tracing::error!("installing the update failed: {e}");
        }
        restart_with_window(app, |_| true);
    }
    #[cfg(not(windows))]
    {
        tracing::info!("installing update {}", update.version);
        update
            .install(bytes)
            .map_err(|e| install_error(&e.to_string()))?;
        #[cfg(target_os = "macos")]
        clear_quarantine().await;
        shutdown_for_restart(app).await;
        restart_with_window(app, |_| true);
    }
}

/// macOS: an update installed over an app that was downloaded by a browser could come out
/// quarantined, and Gatekeeper then refused to open it (#406). The user already allowed Prism
/// and the updater has checked the update's signature, so its own bundle is let go, as other
/// Mac updaters do.
#[cfg(target_os = "macos")]
async fn clear_quarantine() {
    let Some(bundle) = std::env::current_exe().ok().and_then(|exe| {
        exe.ancestors()
            .find(|p| p.extension().is_some_and(|e| e == "app"))
            .map(std::path::Path::to_path_buf)
    }) else {
        return;
    };
    let done = tokio::process::Command::new("/usr/bin/xattr")
        .args(["-dr", "com.apple.quarantine"])
        .arg(&bundle)
        .output()
        .await;
    match done {
        Ok(o) if o.status.success() => tracing::info!("the update can open right away"),
        Ok(o) => tracing::info!("xattr: {}", String::from_utf8_lossy(&o.stderr).trim()),
        Err(e) => tracing::warn!("xattr: {e}"),
    }
}

/// Starts the new version with its window open. The update was installed from the window, but a
/// restart passes on this run's arguments, and a Prism that started at login has `--background`:
/// on a Mac the new version then came up with only its Dock icon. Done on the main thread, as
/// Tauri's own restart does (its tray icons must be dropped there). `keep`: which of the other
/// arguments are passed on.
pub(crate) fn restart_with_window(app: &AppHandle, keep: fn(&std::ffi::OsStr) -> bool) -> ! {
    let mut env = app.env();
    env.args_os
        .retain(|a| a != "--background" && a != "--minimized" && keep(a));
    let handle = app.clone();
    let on_main = app.run_on_main_thread(move || {
        handle.cleanup_before_exit();
        tauri::process::restart(&env);
    });
    if on_main.is_err() {
        // No event loop to run it: Tauri's own restart, with the arguments as they are.
        app.restart();
    }
    loop {
        std::thread::sleep(std::time::Duration::from_secs(60));
    }
}

/// Checkpoint every download and remember what was running, so it continues after the restart.
pub(crate) async fn shutdown_for_restart(app: &AppHandle) {
    crate::QUITTING.store(true, Ordering::SeqCst);
    if let Some(core) = app.try_state::<Core>() {
        core.shutdown_for_restart().await;
    }
}
