//! Prism for Android: a small shell over the desktop app's download engine.

use prism_core::manager::{Core, CoreOptions, NewItem, StartMode};
use tauri::{Manager, State};

const DOWNLOAD_DIR: &str = "/storage/emulated/0/Download/Prism";

#[tauri::command]
fn list(core: State<Core>) -> serde_json::Value {
    let mut items = core.bootstrap().items;
    items.retain(|i| !i.trashed);
    items.reverse();
    serde_json::json!(items)
}

#[tauri::command]
fn add(core: State<Core>, url: String) -> Result<(), String> {
    let url = url.trim().to_string();
    if !["http://", "https://", "ftp://", "ftps://"].iter().any(|p| url.starts_with(p)) {
        return Err("Enter an http(s) or ftp link".into());
    }
    let item = NewItem { url, ..Default::default() };
    core.add_items(vec![item], StartMode::Now)
        .map(|_| ())
        .map_err(|e| format!("{e:#}"))
}

#[tauri::command]
fn start(core: State<Core>, id: String) {
    core.start_items(&[id]);
}

#[tauri::command]
fn pause(core: State<Core>, id: String) {
    core.pause_items(&[id]);
}

/// Removes the entry from the list; the downloaded file stays.
#[tauri::command]
async fn remove(core: State<'_, Core>, id: String) -> Result<(), String> {
    core.delete_items(&[id], false, true)
        .await
        .map_err(|e| format!("{e:#}"))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            let core = tauri::async_runtime::block_on(Core::start(CoreOptions {
                data_dir,
                ipc: false,
                clipboard: false,
            }))
            .map_err(|e| format!("Prism failed to start: {e:#}"))?;
            core.update_settings(&serde_json::json!({
                "downloads": { "defaultDir": DOWNLOAD_DIR }
            }))
            .map_err(|e| format!("{e:#}"))?;
            app.manage(core);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![list, add, start, pause, remove])
        .run(tauri::generate_context!())
        .expect("error while running Prism");
}

/// HTTPS certificate checks go through Android's verifier, which needs the app context.
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_prism_manager_MainActivity_initTls<'l>(
    mut env: jni::EnvUnowned<'l>,
    _activity: jni::objects::JObject<'l>,
    context: jni::objects::JObject<'l>,
) {
    env.with_env(|env| rustls_platform_verifier::android::init_with_env(env, context))
        .resolve::<jni::errors::ThrowRuntimeExAndDefault>();
}
