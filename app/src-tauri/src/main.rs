//! Prism desktop shell (Tauri 2).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod announcements;
#[cfg(any(target_os = "linux", test))]
mod appimage;
mod commands;
#[cfg(windows)]
mod cpu_env;
#[cfg(windows)]
mod dragged;
mod drawing;
mod i18n;
mod integration;
mod packaged;
mod send;
mod sound;
mod tray;
mod updates;
mod windows;

use prism_core::events::{CaptureSource, CoreEvent};
use prism_core::manager::{Core, CoreOptions, NewItem};
use prism_core::model::PostAction;
use prism_core::settings::Settings;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{AppHandle, Emitter, Manager, RunEvent, WindowEvent};
use tauri_plugin_notification::NotificationExt;

pub(crate) static QUITTING: AtomicBool = AtomicBool::new(false);
/// Started with `--background` / `--minimized` (autostart at login passes `--background`).
pub(crate) static STARTED_IN_BACKGROUND: AtomicBool = AtomicBool::new(false);

/// Started at sign-in, Windows gives Prism `C:\Windows\System32` as its working folder, and
/// every tool it runs inherits it. yt-dlp (Python) then failed with "Permission denied:
/// 'C:\Windows\system32\tmp….tmp'" (#386). Prism's own data folder is always writable.
#[cfg(windows)]
fn leave_windows_folder() {
    let (Ok(cwd), Some(windows)) = (std::env::current_dir(), std::env::var_os("SystemRoot")) else {
        return;
    };
    let cwd_text = cwd.to_string_lossy().to_lowercase();
    let windows = windows.to_string_lossy().to_lowercase();
    let windows = windows.trim_end_matches('\\');
    if cwd_text != windows && !cwd_text.starts_with(&format!("{windows}\\")) {
        return;
    }
    let dir = prism_core::paths::data_dir();
    if std::fs::create_dir_all(&dir).is_ok() && std::env::set_current_dir(&dir).is_ok() {
        tracing::info!("working folder: {} (was {})", dir.display(), cwd.display());
    }
}

fn main() {
    #[cfg(windows)]
    cpu_env::restore();
    // Linux: WebKitGTK picks its renderer itself (#36, #41, #44). Prism 1.1.8–1.2.2 forced the
    // previous one (WEBKIT_DISABLE_DMABUF_RENDERER=1) for less memory, which left windows empty,
    // half drawn or no longer redrawn on KDE Plasma (Intel), Hyprland (AMD) and XWayland. A
    // WEBKIT_DISABLE_DMABUF_RENDERER set by the user still applies, as for any WebKitGTK app.
    limit_malloc_arenas();
    let args: Vec<String> = std::env::args().collect();
    // Microsoft Store installs start at sign-in through their startup task, without arguments.
    let background = args
        .iter()
        .any(|a| a == "--background" || a == "--minimized")
        || (args.len() == 1 && packaged::started_by_startup_task());
    STARTED_IN_BACKGROUND.store(background, std::sync::atomic::Ordering::Relaxed);
    let context = main_window_title_bar(tauri::generate_context!());
    drawing::prepare(&args, &context.config().identifier);
    let mut log_guard = init_logging();
    #[cfg(unix)]
    raise_open_file_limit();
    #[cfg(windows)]
    {
        leave_windows_folder();
        std::thread::spawn(keep_explorerframe_loaded);
    }
    match prism_core::platform::desktop_session() {
        Some(session) => tracing::info!(%session, "Prism {} starting", prism_core::APP_VERSION),
        None => tracing::info!("Prism {} starting", prism_core::APP_VERSION),
    }
    tracing::info!("{}", drawing::describe());
    // Release builds have no console: make sure a panic always reaches the log file.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        tracing::error!(
            "panic: {info}
{}",
            std::backtrace::Backtrace::force_capture()
        );
        default_hook(info);
    }));

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            let background = argv.iter().any(|a| a == "--background");
            handle_args(app, &argv);
            drawing::follow_args(app, &argv, true);
            if !background && open_targets(&argv).is_empty() {
                windows::show_main(app);
            }
        }))
        .plugin(end_closed_web_processes())
        .plugin(drawing::watch_web_processes())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec!["--background"]),
        ))
        .plugin({
            use tauri_plugin_window_state::StateFlags;
            // Position, size and maximized only: restoring "visible" would show the main window
            // at login or with Start minimized whenever it was open when Prism last quit, and
            // "decorated" would put back a frame an older version saved (#79).
            let mut state = tauri_plugin_window_state::Builder::default()
                .with_state_flags(StateFlags::all() - StateFlags::VISIBLE - StateFlags::DECORATIONS)
                .map_label(windows::state_label)
                .with_filter(|label| {
                    label == "main"
                        || label == "details"
                        || windows::REMEMBER_POSITION.contains(&label)
                });
            // Dialogs get only their position back, from `windows::create` (#92).
            for kind in windows::REMEMBER_POSITION {
                state = state.skip_initial_state(kind);
            }
            state.build()
        })
        .setup(move |app| {
            let handle = app.handle().clone();
            let core = tauri::async_runtime::block_on(Core::start(CoreOptions::default()))
                .map_err(|e| format!("Prism failed to start: {e:#}"))?;
            app.manage(core.clone());
            drawing::follow_args(&handle, &std::env::args().collect::<Vec<_>>(), false);
            send::init(&handle);
            announcements::init(&handle);
            tray::create(&handle)?;
            #[cfg(target_os = "macos")]
            mac_menu(&handle)?;
            #[cfg(windows)]
            register_completion_taps(&handle)?;
            spawn_event_forwarder(handle.clone(), core.clone());
            tell_of_repair(handle.clone(), core.clone());

            // Startup turned off in Windows (Task Manager, Settings › Apps › Startup) is the
            // user's choice: the setting follows it instead of turning it back on (#247).
            if core.settings().general.launch_at_startup
                && packaged::autostart_enabled().is_none()
                && startup_turned_off_in_windows(&handle)
                && let Err(e) = core.update_settings(&serde_json::json!({
                    "general": { "launchAtStartup": false }
                }))
            {
                tracing::warn!("could not record that startup is off: {e:#}");
            }
            // An entry written by an earlier version may still skip AppRun (#256).
            #[cfg(target_os = "linux")]
            if core.settings().general.launch_at_startup {
                appimage::fix_autostart_entry(&handle.package_info().name);
            }

            let settings = core.settings();
            // Linux (#236): the main window was created with the title bar the saved settings
            // asked for (see `main_window_title_bar`). If they couldn't be read then, it's made
            // again now, before it's shown.
            let replaced = cfg!(target_os = "linux")
                && windows::match_main_title_bar(
                    &handle,
                    settings.general.starts_with_main_window(background),
                );
            if let Some(main) = app.get_webview_window("main").filter(|_| !replaced) {
                apply_window_material(&main, &settings);
                windows::apply_zoom(&handle, settings.appearance.ui_zoom());
                windows::restore_main(&handle, &main);
                // "Start minimized" and autostart keep the window closed, hidden tray icon or
                // not: starting Prism again brings the window back (single instance).
                let show = settings.general.starts_with_main_window(background);
                if show && windows::SHOW_ON_CREATE {
                    // macOS: WKWebView doesn't paint into a hidden window. Linux (#30): a hidden
                    // WebKitGTK window sometimes stays blank when shown. The transparent window is
                    // shown now and paints itself in.
                    let _ = main.show();
                }
                if show {
                    // The UI shows the window after its first paint; this is only a fallback.
                    let w = main.clone();
                    tauri::async_runtime::spawn(async move {
                        tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
                        if !w.is_visible().unwrap_or(true) {
                            let _ = w.show();
                        }
                    });
                } else {
                    // Waiting in the tray: no need to keep the window's web view in memory.
                    windows::update_dock(&handle, false);
                    windows::release_main_later(&handle);
                }
            }
            // Self-heal browser integration on every start (cheap, idempotent).
            std::thread::spawn(|| {
                if let Err(e) = integration::register() {
                    tracing::warn!("native messaging registration failed: {e}");
                }
            });
            // macOS and AppImage: bring the extension copy the browser loads up to this version.
            let h = handle.clone();
            std::thread::spawn(move || integration::refresh_extension_copies(&h));
            handle_args(&handle, &std::env::args().collect::<Vec<_>>());
            core.arm_wake_timers();
            // Fetch yt-dlp/deno (and ffmpeg if there is no system copy) in the background so the
            // first "Download video" click doesn't wait for a tool download. yt-dlp is then
            // brought up to date once a day while Prism runs: sites change faster than Prism
            // restarts (#324).
            if settings.video.auto_update {
                let c = core.clone();
                tauri::async_runtime::spawn(async move {
                    if let Err(e) = c.ensure_tools().await {
                        tracing::warn!("video tools not ready: {e:#}");
                    }
                    loop {
                        if c.settings().video.auto_update
                            && let Err(e) = c.update_ytdlp().await
                        {
                            tracing::warn!("yt-dlp update: {e:#}");
                        }
                        tokio::time::sleep(std::time::Duration::from_secs(24 * 60 * 60)).await;
                    }
                });
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // Prism Send listens only while its window is open.
            if window.label() == "send" && matches!(event, WindowEvent::Destroyed) {
                send::window_gone(window.app_handle());
            }
            // The main window's theme changed (Windows switched between light and dark, or
            // Prism's theme now follows it): the Mica behind it switches too (it was picked only
            // when the window opened).
            if window.label() == "main"
                && let WindowEvent::ThemeChanged(_) = event
                && let Some(main) = window.app_handle().get_webview_window("main")
            {
                apply_window_material(&main, &window.state::<Core>().settings());
            }
            if window.label() == "main"
                && let WindowEvent::CloseRequested { api, .. } = event
                && !QUITTING.load(Ordering::SeqCst)
            {
                api.prevent_close();
                if window.state::<Core>().settings().general.close_to_tray {
                    tracing::info!("main window closed, Prism stays in the tray");
                    let _ = window.hide();
                    windows::update_dock(window.app_handle(), false);
                    windows::release_main_later(window.app_handle());
                } else {
                    // "Close button hides to the tray" is off: the close button quits Prism (it
                    // used to close just the window and leave Prism running with no way back).
                    let app = window.app_handle().clone();
                    tauri::async_runtime::spawn(async move { quit(&app).await });
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::bootstrap,
            commands::update_settings,
            drawing::ui_problem,
            drawing::ui_ready,
            drawing::restart_drawing,
            drawing::drawing_in_software,
            commands::toggle_speed_limiter,
            commands::add_url,
            commands::get_capture,
            commands::confirm_capture,
            commands::cancel_capture,
            commands::reprobe_capture,
            commands::zip_contents,
            commands::extract_zip_file,
            commands::cancel_zip_file,
            commands::batch_from_pattern,
            commands::batch_from_text,
            commands::get_batch,
            commands::batch_link_size,
            commands::confirm_batch,
            commands::cancel_batch,
            commands::get_video,
            commands::open_video_url,
            commands::probe_video,
            commands::confirm_video,
            commands::add_subtitles,
            commands::video_file_exists,
            commands::set_pinned,
            commands::statistics,
            commands::clear_statistics,
            commands::missing_files,
            commands::remove_old_finished,
            commands::cancel_video,
            commands::add_stream,
            commands::inspect_torrent,
            commands::torrent_files,
            commands::set_torrent_files,
            commands::read_torrent_file,
            commands::add_torrent,
            commands::hf_context,
            commands::hf_repo,
            commands::hf_search,
            commands::hf_present,
            commands::hf_add,
            commands::media_inspect,
            commands::media_plan,
            commands::media_start,
            commands::media_cancel,
            commands::media_jobs,
            commands::media_clear,
            commands::open_tools,
            commands::open_file,
            commands::reveal_path,
            commands::start_items,
            commands::pause_items,
            commands::pause_all,
            commands::resume_all,
            commands::delete_items,
            commands::restore_items,
            commands::empty_trash,
            commands::remove_completed,
            commands::redownload,
            commands::update_item,
            commands::item_details,
            commands::open_item,
            commands::reveal_item,
            commands::start_file_drag,
            commands::start_files_drag,
            commands::open_path,
            commands::assign_to_queue,
            commands::move_to_folder,
            commands::move_in_queue,
            commands::upsert_queue,
            commands::delete_queue,
            commands::start_queue,
            commands::stop_queue,
            commands::next_schedule_runs,
            commands::cancel_post_action,
            commands::when_done,
            commands::set_when_done,
            commands::upsert_category,
            commands::delete_category,
            commands::grabber_projects,
            commands::start_grabber,
            commands::stop_grabber,
            commands::delete_grabber_project,
            commands::download_grabbed,
            commands::export_list,
            commands::import_list,
            commands::export_settings,
            commands::import_settings,
            commands::export_diagnostics,
            commands::tool_status,
            commands::ensure_tools,
            commands::update_ytdlp,
            commands::integration_status,
            commands::repair_integration,
            commands::setup_flatpak_browser,
            commands::extension_dir,
            commands::extension_folder,
            commands::open_browser,
            commands::open_extension_store,
            commands::play_sound,
            commands::extract_item,
            commands::read_sound_file,
            commands::open_details,
            commands::open_window,
            commands::toggle_mini,
            commands::dispose_window,
            commands::toggle_dropzone,
            commands::show_main,
            commands::main_window_starts_visible,
            commands::native_material,
            commands::app_run_id,
            commands::set_ui_language,
            commands::remove_deleted_files,
            commands::set_autostart,
            commands::quit_app,
            commands::free_space,
            commands::data_dir,
            commands::clipboard_read,
            commands::clipboard_write,
            updates::check_update,
            updates::install_update,
            announcements::announcements_feed,
            announcements::announcements_check,
            send::send_start,
            send::send_stop,
            send::send_update,
            send::send_set_favourite,
            send::send_refresh,
            send::send_add_device,
            send::send_remove_device,
            send::send_items,
            send::send_pin,
            send::send_cancel,
            send::send_respond,
            send::send_clear_history,
            send::send_inspect,
            send::open_send,
        ])
        .build(context)
        .expect("error while building Prism");

    app.run(move |app, event| {
        // Prism lives in the tray: closing the last window must not exit.
        if let RunEvent::ExitRequested { api, code, .. } = &event
            && code.is_none()
            && !QUITTING.load(Ordering::SeqCst)
        {
            api.prevent_exit();
        }
        // macOS: clicking the Dock icon (or `open -a Prism`) brings back the hidden main window.
        #[cfg(target_os = "macos")]
        if let RunEvent::Reopen { .. } = &event {
            windows::show_main(app);
        }
        if let RunEvent::Exit = &event {
            if !QUITTING.swap(true, Ordering::SeqCst) {
                save_before_system_exit(app);
            }
            // The process ends without returning from here: write out the last log lines.
            drop(log_guard.take());
        }
    });
}

/// How long Prism may take to save when the system ends it: Windows calls a program that takes
/// 5 seconds unresponsive, and ends it.
const SYSTEM_EXIT_TIME: std::time::Duration = std::time::Duration::from_secs(4);

/// Prism is ending without [`quit`]: ⌘Q, the Dock or another program on macOS (#399), logging out
/// or shutting down Windows. The event loop is already over and the process ends when this
/// returns, so the downloads are saved here, as `quit` saves them.
fn save_before_system_exit(app: &AppHandle) {
    tracing::info!("asked to quit by the system or another program, saving the downloads");
    let Some(core) = app.try_state::<Core>() else {
        return;
    };
    let saved = tauri::async_runtime::block_on(async {
        tokio::time::timeout(SYSTEM_EXIT_TIME, save_downloads(&core)).await
    });
    match saved {
        Ok(()) => tracing::info!("downloads saved, quitting"),
        Err(_) => tracing::warn!("saving the downloads took too long, quitting"),
    }
}

/// Linux (#236): the main window, which Tauri creates from the configuration before the core
/// starts, gets the system's title bar from the start when the saved settings ask for it. GTK
/// can't add one to a window created without it: on KDE Plasma Wayland the window was left with
/// no buttons at all. Windows and macOS switch the frame of the open window, as before.
fn main_window_title_bar<R: tauri::Runtime>(mut context: tauri::Context<R>) -> tauri::Context<R> {
    if cfg!(target_os = "linux") {
        let db = prism_core::paths::data_dir().join("prism.db");
        let system_title_bar = prism_core::db::saved_settings(&db)
            .is_some_and(|settings| settings.appearance.system_title_bar);
        for window in context
            .config_mut()
            .app
            .windows
            .iter_mut()
            .filter(|w| w.label == "main")
        {
            window.decorations = system_title_bar;
        }
    }
    context
}

/// macOS app menu: the standard menu plus "Show Prism" (⌘0), so the main window can always be
/// reached even when the menu-bar icon is hidden.
#[cfg(target_os = "macos")]
fn mac_menu(app: &AppHandle) -> tauri::Result<()> {
    use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
    let menu = Menu::default(app)?;
    if let Some(first) = menu.items()?.into_iter().next()
        && let Some(sub) = first.as_submenu()
    {
        let show = MenuItem::with_id(app, "show-main", "Show Prism", true, Some("CmdOrCtrl+0"))?;
        sub.insert(&show, 1)?;
        sub.insert(&PredefinedMenuItem::separator(app)?, 2)?;
    }
    // The system's "Close Window" does nothing in a window without the system title bar, and
    // closes the whole window under an open Settings sheet (#453). Prism's own asks the window,
    // which closes what is on top.
    let mut has_shortcut = false;
    for item in menu.items()? {
        let Some(sub) = item.as_submenu() else {
            continue;
        };
        for (i, entry) in sub.items()?.iter().enumerate() {
            let Some(old) = entry.as_predefined_menuitem() else {
                continue;
            };
            if old.text()?.replace('&', "") != "Close Window" {
                continue;
            }
            sub.remove(old)?;
            if !has_shortcut {
                let close = MenuItem::with_id(
                    app,
                    "close-window",
                    "Close Window",
                    true,
                    Some("CmdOrCtrl+W"),
                )?;
                sub.insert(&close, i)?;
                has_shortcut = true;
            }
        }
    }
    app.set_menu(menu)?;
    app.on_menu_event(|app, event| {
        if event.id() == "show-main" {
            windows::show_main(app);
        } else if event.id() == "close-window"
            && let Some((label, _)) = app
                .webview_windows()
                .into_iter()
                .find(|(_, w)| w.is_focused().unwrap_or(false))
        {
            // Every window hears it, so it says which one is meant.
            let _ = app.emit("close-shortcut", label);
        }
    });
    Ok(())
}

/// Graceful exit: checkpoint every download, then quit.
pub async fn quit(app: &AppHandle) {
    if QUITTING.swap(true, Ordering::SeqCst) {
        return;
    }
    tracing::info!("quitting Prism");
    if let Some(core) = app.try_state::<Core>() {
        save_downloads(&core).await;
    }
    app.exit(0);
}

/// Checkpoints and stops every download.
async fn save_downloads(core: &Core) {
    // "Continue downloads when Prism starts" (#213): remember what is running, as an update does.
    if core.settings().downloads.continue_on_start {
        core.shutdown_for_restart().await;
    } else {
        core.shutdown().await;
    }
}

/// Apply settings that live in the shell (autostart, window material).
pub fn apply_shell_settings(app: &AppHandle, settings: &Settings) {
    use tauri_plugin_autostart::ManagerExt;
    let al = app.autolaunch();
    if let Some(enabled) = packaged::autostart_enabled() {
        // Microsoft Store install: the manifest's startup task.
        if settings.general.launch_at_startup != enabled
            && let Some(Err(e)) = packaged::set_autostart(settings.general.launch_at_startup)
        {
            tracing::warn!("startup task: {e}");
        }
    } else {
        let on = al.is_enabled().unwrap_or(false);
        if settings.general.launch_at_startup && !on {
            // Not when the user turned it off in Windows: every settings change (after an
            // update, What's new saves one) used to turn it back on (#247).
            if !startup_turned_off_in_windows(app) {
                let _ = al.enable();
            }
        } else if !settings.general.launch_at_startup && on {
            let _ = al.disable();
        }
        #[cfg(target_os = "linux")]
        if settings.general.launch_at_startup {
            appimage::fix_autostart_entry(&app.package_info().name);
        }
    }
    if let Some(main) = app.get_webview_window("main") {
        apply_window_material(&main, settings);
    }
    // Linux (#236): System title bar switched: the main window opens again with or without it.
    if cfg!(target_os = "linux") {
        windows::match_main_title_bar(app, windows::main_is_open(app));
    }
    windows::apply_zoom(app, settings.appearance.ui_zoom());
    windows::update_dock(app, windows::main_is_open(app));
    tray::refresh(app);
    tray::sync_visibility(app, settings.general.hide_tray_icon);
}

/// Whether Prism's startup entry is turned off in Task Manager or Settings › Apps › Startup.
/// Windows keeps that choice beside the Run entry; the first byte is odd when it's off.
#[cfg(windows)]
fn startup_turned_off_in_windows(app: &AppHandle) -> bool {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
    let name = &app.package_info().name;
    [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
        .into_iter()
        .any(|root| {
            RegKey::predef(root)
                .open_subkey(KEY)
                .and_then(|k| k.get_raw_value(name))
                .is_ok_and(|v| v.bytes.first().is_some_and(|b| b & 1 == 1))
        })
}

#[cfg(not(windows))]
fn startup_turned_off_in_windows(_app: &AppHandle) -> bool {
    false
}

/// Whether the OS puts a material behind the window: Mica on Windows 11, vibrancy on macOS. On
/// Linux and Windows 10 there is none, and the window keeps its own background.
pub(crate) fn native_material_supported() -> bool {
    #[cfg(target_os = "windows")]
    {
        // Mica needs Windows 11 (build 22000). Unknown: assume it's there, as before.
        windows_build().is_none_or(|b| b >= 22000)
    }
    #[cfg(target_os = "macos")]
    {
        true
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        false
    }
}

#[cfg(target_os = "windows")]
fn windows_build() -> Option<u32> {
    let key = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE)
        .open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")
        .ok()?;
    key.get_value::<String, _>("CurrentBuildNumber")
        .ok()?
        .trim()
        .parse()
        .ok()
}

/// Dark or light Mica behind the window. With the theme following the system, it follows what
/// Windows uses (#21: a light Windows used to get the dark Mica under the light theme).
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn mica_dark(theme: prism_core::settings::Theme, system: Option<tauri::Theme>) -> bool {
    match theme {
        prism_core::settings::Theme::Light => false,
        prism_core::settings::Theme::Dark => true,
        prism_core::settings::Theme::System => !matches!(system, Some(tauri::Theme::Light)),
    }
}

/// The theme a window is told to keep: Prism's own, or none to follow the system.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn window_theme(theme: prism_core::settings::Theme) -> Option<tauri::Theme> {
    match theme {
        prism_core::settings::Theme::Light => Some(tauri::Theme::Light),
        prism_core::settings::Theme::Dark => Some(tauri::Theme::Dark),
        prism_core::settings::Theme::System => None,
    }
}

/// The system's folder and file pickers live in explorerframe.dll. Windows 11 unloads it some time
/// after a picker closes while a part of it is still called, and the whole app goes down with it
/// ("explorerframe.dll_unloaded", #411; other apps with such pickers too). A reference that is never
/// given back keeps it in memory.
#[cfg(windows)]
fn keep_explorerframe_loaded() {
    use windows_sys::Win32::System::LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
    let name: Vec<u16> = "explorerframe.dll\0".encode_utf16().collect();
    // SAFETY: a NUL-terminated name that outlives the call; the library comes from System32 only.
    let library = unsafe {
        LoadLibraryExW(
            name.as_ptr(),
            std::ptr::null_mut(),
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
    };
    if library.is_null() {
        tracing::warn!("explorerframe.dll: {}", std::io::Error::last_os_error());
    }
}

/// macOS gives an app 256 open files and sockets, Linux usually 1024. Twenty torrents with their
/// peers and files need more, and nothing in Prism works once they run out (#408).
#[cfg(unix)]
fn raise_open_file_limit() {
    // What macOS allows at most (OPEN_MAX), and plenty.
    const WANTED: libc::rlim_t = 10_240;
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: both calls get a valid, initialized struct.
    unsafe {
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) != 0 {
            return;
        }
        let before = limit.rlim_cur;
        let wanted = WANTED.min(limit.rlim_max);
        if before >= wanted {
            return;
        }
        limit.rlim_cur = wanted;
        if libc::setrlimit(libc::RLIMIT_NOFILE, &limit) == 0 {
            tracing::info!("open files: up to {wanted} (was {before})");
        } else {
            tracing::warn!("open files: still up to {before}");
        }
    }
}

/// Windows 11 rounds undecorated windows (and their shadow) only when asked to.
#[cfg(target_os = "windows")]
pub(crate) fn round_corners(window: &tauri::WebviewWindow) {
    if let Ok(hwnd) = window.hwnd() {
        use windows_sys::Win32::Graphics::Dwm::{
            DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute,
        };
        let pref = DWMWCP_ROUND;
        // SAFETY: valid window handle; the attribute value is a 4-byte enum.
        unsafe {
            DwmSetWindowAttribute(
                hwnd.0 as _,
                DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                &pref as *const _ as *const core::ffi::c_void,
                std::mem::size_of_val(&pref) as u32,
            );
        }
    }
}

pub(crate) fn apply_window_material(window: &tauri::WebviewWindow, settings: &Settings) {
    // Linux (#236): the title bar comes with the window when it's created (see
    // `windows::match_main_title_bar`); switched later, GTK left the window without buttons.
    if !cfg!(target_os = "linux") {
        let _ = window.set_decorations(settings.appearance.system_title_bar);
    }
    #[cfg(target_os = "windows")]
    {
        round_corners(window);
        // The window keeps Prism's theme. Left to follow Windows, it took the system's back on
        // every settings broadcast (one comes after waking from sleep), which turned the Mica
        // light under Prism's dark theme, or dark under the light one (#174).
        let _ = window.set_theme(window_theme(settings.appearance.theme));
        // Lightweight mode (#396) leaves the material out as well.
        if settings.appearance.material() {
            let dark = mica_dark(settings.appearance.theme, window.theme().ok());
            let _ = window_vibrancy::apply_mica(window, Some(dark));
        } else {
            let _ = window_vibrancy::clear_mica(window);
        }
    }
    #[cfg(target_os = "macos")]
    {
        use window_vibrancy::{NSVisualEffectMaterial, apply_vibrancy, clear_vibrancy};
        if settings.appearance.material() {
            let _ = apply_vibrancy(
                window,
                NSVisualEffectMaterial::UnderWindowBackground,
                None,
                Some(12.0),
            );
        } else if settings.appearance.lightweight {
            let _ = clear_vibrancy(window);
        }
    }
    #[cfg(target_os = "linux")]
    {
        let _ = (window, settings);
    }
}

/// URLs / files passed on the command line (file associations, magnet handler, "Open with").
fn open_targets(argv: &[String]) -> Vec<String> {
    argv.iter()
        .skip(1)
        .filter(|a| !a.starts_with("--"))
        .filter(|a| {
            a.starts_with("magnet:")
                || a.contains("://")
                || a.to_ascii_lowercase().ends_with(".torrent")
        })
        .map(|a| local_path(a).unwrap_or_else(|| a.clone()))
        .collect()
}

/// Linux desktops may hand a file over as a `file://` URL (the launcher's `Exec=prism %U`).
fn local_path(arg: &str) -> Option<String> {
    if !arg.starts_with("file://") {
        return None;
    }
    let path = tauri::Url::parse(arg).ok()?.to_file_path().ok()?;
    Some(path.to_string_lossy().into_owned())
}

fn handle_args(app: &AppHandle, argv: &[String]) {
    let core = app.state::<Core>().inner().clone();
    for target in open_targets(argv) {
        let is_torrent_file = target.to_ascii_lowercase().ends_with(".torrent")
            && std::path::Path::new(&target).exists();
        if is_torrent_file || target.starts_with("magnet:") {
            let _ = windows::open(app, "torrent", Some(&encode_path(&target)));
        } else {
            core.capture(
                NewItem {
                    url: target,
                    ..Default::default()
                },
                CaptureSource::Manual,
            );
        }
    }
}

/// Linux (#40): glibc gives threads that allocate their own memory arenas, and memory freed in
/// them rarely goes back to the system, so a download with 32 connections left Prism holding a
/// few times what it used. Two arenas are plenty (measured: same speed, half the peak).
fn limit_malloc_arenas() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: mallopt only changes an allocator setting; it runs before any thread starts.
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 2);
    }
}

/// Linux: the web process of a closed window stayed until Prism quit, with 100 MB or more and its
/// GPU context, so every download window and every trip to the tray added one. End it together
/// with its window.
fn end_closed_web_processes() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    let plugin = tauri::plugin::Builder::new("end-closed-web-processes");
    #[cfg(target_os = "linux")]
    let plugin = plugin.on_webview_ready(|webview| {
        use gtk::prelude::WidgetExt;
        use webkit2gtk::WebViewExt;
        let hooked = webview.with_webview(|platform| {
            platform
                .inner()
                .connect_destroy(|view| view.terminate_web_process());
        });
        if let Err(e) = hooked {
            tracing::warn!("a closed window's web process will stay: {e}");
        }
    });
    plugin.build()
}

/// Linux (#40): when the last download stops, hand the memory it freed back to the system. On a
/// thread of its own: the windows' events don't wait for it.
fn release_free_memory() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    std::thread::spawn(|| {
        // SAFETY: malloc_trim only returns free heap pages to the system.
        unsafe {
            libc::malloc_trim(0);
        }
    });
}

/// Hex-encode an argument so it can travel inside a window label/route.
fn encode_path(s: &str) -> String {
    s.bytes().map(|b| format!("{b:02x}")).collect()
}

/// The list was damaged and Prism repaired it: a notification, once the window is there and with
/// it the language.
fn tell_of_repair(app: AppHandle, core: Core) {
    if core.repaired().is_none() {
        return;
    }
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(10)).await;
        if !core.settings().general.notifications {
            return;
        }
        let title = i18n::tr("The list of downloads was repaired", &[]);
        let body = i18n::tr(REPAIRED, &[]);
        let note = app.notification().builder().title(title).body(body);
        if note.show().is_ok() {
            core.repair_seen();
        }
    });
}

const REPAIRED: &str = "Its file was damaged. Prism saved what could be read and kept the old file. Your downloaded files were not touched.";

fn spawn_event_forwarder(app: AppHandle, core: Core) {
    let mut rx = core.subscribe();
    // "Remove finished downloads from the list: as soon as they finish" (#492), but not while a
    // window still shows one (its buttons need it in the list).
    let (handle, list) = (app.clone(), core.clone());
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            let open: Vec<String> = handle.webview_windows().into_keys().collect();
            list.remove_just_finished(|id| open.iter().any(|label| label.ends_with(id)))
                .await;
        }
    });
    tauri::async_runtime::spawn(async move {
        let mut was_active = None::<bool>;
        let mut last_tooltip = std::time::Instant::now();
        // Ids an auto-opened progress window already covers for their current active run.
        // Lives here (not in the frontend) because every open window would otherwise react
        // to the same event independently and race to open duplicate windows.
        let mut opened_progress = std::collections::HashSet::<String>::new();
        let mut bursts = Bursts::default();
        let mut titles = windows::DownloadTitles::default();
        loop {
            let event = match rx.recv().await {
                Ok(e) => e,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                    // The windows missed events, perhaps a download that finished (#41): they get
                    // the whole list again (stopped downloads drop their live progress).
                    tracing::warn!("the windows missed {n} events; sending them the list again");
                    let _ = app.emit("core", &CoreEvent::ItemsAdded(core.bootstrap().items));
                    continue;
                }
                Err(_) => break,
            };
            side_effects(
                &app,
                &core,
                &event,
                &mut was_active,
                &mut last_tooltip,
                &mut opened_progress,
                &mut bursts,
            );
            match &event {
                CoreEvent::Progress(list) => titles.progress(&app, &core, list),
                CoreEvent::ItemUpdated(item) => titles.item(&app, item),
                _ => {}
            }
            let _ = app.emit("core", &event);
        }
    });
}

/// A file of a Hugging Face model downloading in its queue (no window per file).
fn in_model_queue(item: &prism_core::model::DownloadItem) -> bool {
    item.queue_id.as_deref() == Some(prism_core::huggingface::QUEUE_ID)
}

/// At most this many completion dialogs, and as many progress windows, are open at once. Site
/// Grabber or a long list of links can finish hundreds of files within seconds; a window for
/// each made the desktop unresponsive (#153). The rest show in the list (and a notification).
const MAX_DOWNLOAD_WINDOWS: usize = 3;

/// Counts what a burst of finished downloads sends to the desktop, so hundreds of them don't
/// turn into hundreds of notifications or sounds (#153).
#[derive(Default)]
struct Bursts {
    notes: Burst,
    /// "Open when finished" (#391): a list of files finishing at once opens a few, not a
    /// window for each.
    opens: Burst,
    sound: Burst,
}

#[derive(Default)]
struct Burst {
    since: Option<std::time::Instant>,
    count: u32,
}

impl Burst {
    /// Whether one more may go out: at most `max` within `window` of the first.
    fn allow(&mut self, max: u32, window: std::time::Duration) -> bool {
        self.allow_at(std::time::Instant::now(), max, window)
    }

    fn allow_at(&mut self, now: std::time::Instant, max: u32, window: std::time::Duration) -> bool {
        match self.since {
            Some(t) if now.saturating_duration_since(t) < window => {
                if self.count >= max {
                    return false;
                }
                self.count += 1;
            }
            _ => {
                self.since = Some(now);
                self.count = 1;
            }
        }
        true
    }
}

/// At most three "Download complete" / "Download failed" notifications in ten seconds.
const NOTES_PER_BURST: u32 = 3;
const NOTE_BURST: std::time::Duration = std::time::Duration::from_secs(10);
/// "Open when finished" opens at most three files in ten seconds.
const OPENS_PER_BURST: u32 = 3;

/// The main window is on screen and not minimized.
fn main_in_view(app: &AppHandle) -> bool {
    windows::main_is_open(app)
        && !app
            .get_webview_window("main")
            .is_some_and(|w| w.is_minimized().unwrap_or(false))
}

/// Opens the item's progress window the first time it's seen active, when the setting is on.
/// `opened_progress` records "already handled", so a window the user closed stays closed; a
/// download that found all the windows taken gets its own once one of them closes.
fn maybe_open_progress_window(
    app: &AppHandle,
    settings: &Settings,
    opened_progress: &mut std::collections::HashSet<String>,
    item: &prism_core::model::DownloadItem,
) {
    if item.status.is_active() {
        if settings.general.show_progress_window
            && (!settings.general.progress_window_in_background_only || !main_in_view(app))
            && !in_model_queue(item)
            && !opened_progress.contains(&item.id)
            && windows::count(app, "progress") < MAX_DOWNLOAD_WINDOWS
        {
            opened_progress.insert(item.id.clone());
            if let Err(e) = windows::open_progress(app, &item.id) {
                tracing::error!("could not open the progress window: {e}");
            }
        }
    } else if opened_progress.remove(&item.id)
        && item.status == prism_core::model::Status::Completed
    {
        // The completion dialog takes over; no reason to leave the popup open too.
        windows::close_progress(app, &item.id);
    }
}

/// The download a "Download complete" notification belongs to.
const COMPLETED_DOWNLOAD_ID: &str = "completedDownloadId";

/// Windows: a click on a "Download complete" notification opens the file (#124). Windows reports
/// the click only while the notification is on screen, not from the Action Center.
#[cfg(windows)]
fn register_completion_taps(app: &AppHandle) -> tauri_plugin_notification::Result<()> {
    let handle = app.clone();
    app.notification().on_action(move |action| {
        if action.action_id() != "tap" {
            return;
        }
        let Some(id) = action
            .notification()
            .and_then(|note| note.extra().get(COMPLETED_DOWNLOAD_ID))
            .and_then(|value| value.as_str())
        else {
            return;
        };
        let app = handle.clone();
        let id = id.to_owned();
        tauri::async_runtime::spawn(async move {
            if let Err(e) = commands::open_item(app.state::<Core>(), app.clone(), id).await {
                tracing::warn!("could not open the finished download: {e}");
            }
        });
    })
}

fn side_effects(
    app: &AppHandle,
    core: &Core,
    event: &CoreEvent,
    was_active: &mut Option<bool>,
    last_tooltip: &mut std::time::Instant,
    opened_progress: &mut std::collections::HashSet<String>,
    bursts: &mut Bursts,
) {
    let settings = core.settings();
    // `item`: the download the notification opens when it's clicked (Windows, #124).
    let notify_about = |title: &str, body: &str, item: Option<&str>| {
        if settings.general.notifications {
            let title = i18n::tr(title, &[]);
            let mut note = app.notification().builder().title(title).body(body);
            if let Some(id) = item {
                note = note.extra(COMPLETED_DOWNLOAD_ID, id);
            }
            let _ = note.show();
        }
    };
    let notify = |title: &str, body: &str| notify_about(title, body, None);
    match event {
        CoreEvent::ItemsAdded(items) => {
            for item in items {
                maybe_open_progress_window(app, &settings, opened_progress, item);
            }
        }
        CoreEvent::ItemUpdated(item) => {
            maybe_open_progress_window(app, &settings, opened_progress, item);
        }
        CoreEvent::CaptureRequested(info) => {
            if let Err(e) = windows::open(app, "capture", Some(&info.id)) {
                // Never lose a download because its dialog could not open: start it directly.
                tracing::error!("could not open the Download File window: {e}");
                match core.confirm_capture_default(&info.id) {
                    Ok(name) => notify("Download added", &name),
                    Err(e) => tracing::error!("could not start captured download: {e:#}"),
                }
            }
        }
        CoreEvent::BatchRequested(info) => {
            if let Err(e) = windows::open(app, "batch", Some(&info.id)) {
                tracing::error!("could not open the Download Links window: {e}");
            }
        }
        CoreEvent::VideoRequested(info) => {
            if let Err(e) = windows::open(app, "video", Some(&info.id)) {
                tracing::error!("could not open the Download Video window: {e}");
            }
        }
        CoreEvent::Completed(item) => {
            if in_model_queue(item) {
                // A model's files finish one after another: one notification when the queue is
                // done instead of a dialog for every config file and weights part.
            } else if settings.general.show_completion_dialog
                && !(settings.general.completion_window_in_background_only && main_in_view(app))
                && !(settings.general.no_completion_window_for_queues && item.queue_id.is_some())
                && windows::count(app, "complete") < MAX_DOWNLOAD_WINDOWS
            {
                let _ = windows::open(app, "complete", Some(&item.id));
            } else if bursts.notes.allow(NOTES_PER_BURST, NOTE_BURST) {
                notify_about("Download complete", &item.file_name, Some(&item.id));
            }
        }
        CoreEvent::OpenFile { path, .. } => {
            // Checked again here: what opens is a finished file of a type that isn't run (a
            // program, a script), or the folder an archive was extracted into.
            let fits = match std::fs::metadata(path) {
                Ok(m) if m.is_dir() => true,
                Ok(m) if m.is_file() => path
                    .file_name()
                    .is_some_and(|n| !prism_core::settings::never_opens(&n.to_string_lossy())),
                _ => false,
            };
            if fits && bursts.opens.allow(OPENS_PER_BURST, NOTE_BURST) {
                use tauri_plugin_opener::OpenerExt;
                if let Err(e) = app.opener().open_path(path.to_string_lossy(), None::<&str>) {
                    tracing::warn!("could not open the finished download: {e}");
                }
            }
        }
        CoreEvent::Failed(item) => {
            if bursts.notes.allow(NOTES_PER_BURST, NOTE_BURST) {
                notify(
                    "Download failed",
                    &format!(
                        "{}\n{}",
                        item.file_name,
                        item.error.clone().unwrap_or_default()
                    ),
                );
            }
        }
        CoreEvent::QueueFinished { name, .. } => notify(
            "Queue finished",
            &i18n::tr("{name} has no more downloads.", &[("name", name)]),
        ),
        // The countdown shows in the main window; with that one closed, a notification says it.
        CoreEvent::PostActionPending { action, seconds } if !main_in_view(app) => {
            let text = match action {
                PostAction::Sleep => "The computer will sleep in {secs} s",
                PostAction::Hibernate => "The computer will hibernate in {secs} s",
                PostAction::Shutdown => "The computer will shut down in {secs} s",
                _ => return,
            };
            let title = i18n::tr(text, &[("secs", &seconds.to_string())]);
            notify(&title, &i18n::tr("Open Prism to cancel it.", &[]));
        }
        CoreEvent::Notify { title, body } => notify(title, body),
        CoreEvent::LeftToBrowser { host } => notify(
            "Downloading in the browser",
            &i18n::tr(
                "{host} lets only a web browser download this file, so the browser is downloading it.",
                &[("host", host)],
            ),
        ),
        CoreEvent::OpenTorrent { source } => {
            if let Err(e) = windows::open(app, "torrent", Some(&encode_path(source))) {
                tracing::error!("could not open the Add torrent window: {e}");
            }
        }
        CoreEvent::OpenModel { source } => {
            let id = (!source.is_empty()).then(|| encode_path(source));
            if let Err(e) = windows::open(app, "model", id.as_deref()) {
                tracing::error!("could not open the model window: {e}");
            }
        }
        CoreEvent::MediaJob(job) => {
            // A long conversion that finished while nobody was looking at Prism.
            use prism_core::media::{JobState, MediaOp};
            let took = job.finished_at.zip(job.started_at).map(|(b, a)| b - a);
            let looking = app
                .webview_windows()
                .values()
                .any(|w| w.is_focused().unwrap_or(false));
            if took.is_some_and(|ms| ms >= 10_000) && !looking {
                let output = job
                    .output
                    .as_ref()
                    .and_then(|p| p.file_name())
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| job.name.clone());
                match (job.state, &job.op) {
                    (JobState::Done, MediaOp::Shrink { .. }) => {
                        notify("Smaller file ready", &output)
                    }
                    (JobState::Done, MediaOp::Zip) => notify("ZIP file ready", &output),
                    (JobState::Done, _) => notify("Conversion finished", &output),
                    (JobState::Failed, _) => notify("Conversion failed", &job.name),
                    _ => {}
                }
            }
        }
        // Linux plays sounds here instead of in the main window (#41), and so does every system
        // while the main window isn't there: some time after Prism went to the tray it's closed
        // to free memory (#11). Each sound starts a player, so a burst of finished downloads
        // plays one a second at most (#153).
        CoreEvent::PlaySound { kind }
            if settings.sounds.enabled
                && (cfg!(target_os = "linux") || app.get_webview_window("main").is_none()) =>
        {
            if bursts.sound.allow(1, std::time::Duration::from_secs(1)) {
                sound::play(
                    kind,
                    &settings.sounds.complete_sound,
                    settings.sounds.volume,
                    settings
                        .sounds
                        .custom_file(kind, &settings.sounds.complete_sound)
                        .map(std::path::PathBuf::from),
                )
            }
        }
        CoreEvent::ShowMain => windows::show_main(app),
        CoreEvent::ExitRequested => {
            let app = app.clone();
            tauri::async_runtime::spawn(async move { quit(&app).await });
        }
        CoreEvent::ClipboardUrls(urls) if settings.clipboard.monitor => {
            if !settings.clipboard.ask {
                // Quietly into the list ("Download later"), with a notification instead of a window.
                match core.add_copied_links(urls) {
                    Ok(items) if !items.is_empty() => {
                        let mut names: Vec<&str> =
                            items.iter().take(3).map(|i| i.file_name.as_str()).collect();
                        if items.len() > 3 {
                            names.push("…");
                        }
                        notify("Added to the list", &names.join("\n"));
                    }
                    Ok(_) => {}
                    Err(e) => tracing::error!("could not add the copied links: {e:#}"),
                }
            } else if urls.len() == 1 {
                core.capture(
                    NewItem {
                        url: urls[0].clone(),
                        ..Default::default()
                    },
                    CaptureSource::Clipboard,
                );
            } else {
                let entries = urls
                    .iter()
                    .map(|u| prism_core::events::BatchEntry {
                        url: u.clone(),
                        ..Default::default()
                    })
                    .collect();
                core.open_batch("Links from clipboard".into(), None, entries);
            }
        }
        CoreEvent::Progress(list) => {
            let active = list.len();
            let speed: u64 = list.iter().map(|p| p.speed).sum();
            let is_active = active > 0;
            if *was_active != Some(is_active) || last_tooltip.elapsed().as_secs() >= 1 {
                if *was_active == Some(true) && !is_active {
                    release_free_memory();
                }
                tray::update(app, active, speed, *was_active != Some(is_active));
                *was_active = Some(is_active);
                *last_tooltip = std::time::Instant::now();
            }
        }
        _ => {}
    }
    // When nothing runs any more the progress stream stops; reset the tray.
    if matches!(
        event,
        CoreEvent::Completed(_)
            | CoreEvent::Failed(_)
            | CoreEvent::ItemUpdated(_)
            | CoreEvent::ItemsRemoved(_)
    ) {
        let active = core.active_count();
        if active == 0 && *was_active == Some(true) {
            release_free_memory();
            tray::update(app, 0, 0, true);
            *was_active = Some(false);
        }
    }
}

fn init_logging() -> Option<tracing_appender::non_blocking::WorkerGuard> {
    use tracing_subscriber::{EnvFilter, fmt, prelude::*};
    let dir = prism_core::paths::logs_dir();
    std::fs::create_dir_all(&dir).ok()?;
    let appender = tracing_appender::rolling::Builder::new()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        .filename_prefix("prism")
        .filename_suffix("log")
        .max_log_files(7)
        .build(&dir)
        .ok()?;
    let (writer, guard) = tracing_appender::non_blocking(appender);
    // The UDP tracker client's only warning is a failed recv_from, which it skips and carries on.
    // On Windows that is every ICMP port unreachable from a tracker that is down (os error
    // 10054): several lines a minute for one dead tracker.
    let filter = EnvFilter::try_from_env("PRISM_LOG").unwrap_or_else(|_| {
        EnvFilter::new(
            "info,prism_core=info,prism_engine=info,hyper=warn,reqwest=warn,librqbit=warn,\
             librqbit_tracker_comms::tracker_comms_udp=error",
        )
    });
    tracing_subscriber::registry()
        .with(filter)
        .with(fmt::layer().with_writer(writer).with_ansi(false))
        .with(cfg!(debug_assertions).then(|| fmt::layer().with_writer(std::io::stderr)))
        .init();
    Some(guard)
}

#[cfg(test)]
mod tests {
    use super::{Burst, mica_dark, open_targets};
    use prism_core::settings::Theme;
    use std::time::{Duration, Instant};

    #[test]
    fn a_burst_lets_out_only_the_first_few() {
        let mut b = Burst::default();
        let t = Instant::now();
        let w = Duration::from_secs(10);
        // Hundreds of downloads finishing at once (#153): three notifications, not hundreds.
        let sent = (0..500)
            .filter(|i| b.allow_at(t + Duration::from_millis(*i), 3, w))
            .count();
        assert_eq!(sent, 3);
        // Once the burst is over, the next one goes out again.
        assert!(b.allow_at(t + Duration::from_secs(11), 3, w));
        assert!(b.allow_at(t + Duration::from_secs(12), 3, w));
    }

    #[test]
    fn mica_follows_the_theme() {
        assert!(!mica_dark(Theme::Light, Some(tauri::Theme::Dark)));
        assert!(mica_dark(Theme::Dark, Some(tauri::Theme::Light)));
        // #21: following a light Windows gives the light Mica (it was always dark).
        assert!(!mica_dark(Theme::System, Some(tauri::Theme::Light)));
        assert!(mica_dark(Theme::System, Some(tauri::Theme::Dark)));
        assert!(mica_dark(Theme::System, None), "unknown: dark, as before");
    }

    fn args(list: &[&str]) -> Vec<String> {
        std::iter::once("prism")
            .chain(list.iter().copied())
            .map(String::from)
            .collect()
    }

    #[test]
    fn links_and_torrent_files_from_the_command_line() {
        assert_eq!(
            open_targets(&args(&[
                "--background",
                "magnet:?xt=urn:btih:abc",
                "https://example.com/a.zip",
                "notes.txt"
            ])),
            ["magnet:?xt=urn:btih:abc", "https://example.com/a.zip"]
        );
        assert_eq!(
            open_targets(&args(&["Linux ISO.torrent"])),
            ["Linux ISO.torrent"]
        );
    }

    #[test]
    fn a_file_url_becomes_a_path() {
        let (url, path) = if cfg!(windows) {
            (
                "file:///C:/Users/me/Linux%20ISO.torrent",
                r"C:\Users\me\Linux ISO.torrent",
            )
        } else {
            (
                "file:///home/me/Linux%20ISO.torrent",
                "/home/me/Linux ISO.torrent",
            )
        };
        assert_eq!(open_targets(&args(&[url])), [path]);
    }
}
