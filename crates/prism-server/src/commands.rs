//! The interface's commands (`POST /api/invoke/<command>`), as the desktop app's
//! `app/src-tauri/src/commands.rs` answers them: the same names and arguments (camelCase, as the
//! interface sends them), the same results. Commands about the desktop (windows, the tray, the
//! browser extension, opening files on this computer) are answered in the browser or not at all.

use prism_core::events::{BatchEntry, CaptureSource};
use prism_core::manager::{Core, NewItem, StartMode};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::path::PathBuf;

pub enum CmdError {
    /// No such command (or one only the desktop app has).
    Unknown,
    /// The command failed; the interface shows the message (or reads it as a code like `hf:gated`).
    Failed(String),
}

impl<E: std::fmt::Display> From<E> for CmdError {
    fn from(e: E) -> Self {
        CmdError::Failed(e.to_string())
    }
}

type CmdResult = Result<Value, CmdError>;

/// Said by commands that need a desktop.
pub const NOT_ON_SERVER: &str = "Not available when Prism runs on a server";

fn fail(msg: impl Into<String>) -> CmdError {
    CmdError::Failed(msg.into())
}

/// The argument `name` of a command (the interface leaves out empty optional ones).
fn arg<T: DeserializeOwned>(args: &Value, name: &str) -> Result<T, CmdError> {
    serde_json::from_value(args.get(name).cloned().unwrap_or(Value::Null))
        .map_err(|e| fail(format!("invalid argument `{name}`: {e}")))
}

fn ok(v: impl serde::Serialize) -> CmdResult {
    serde_json::to_value(v).map_err(|e| fail(e.to_string()))
}

/// Errors of `anyhow` with their causes, as the app shows them.
fn chain(e: anyhow::Error) -> CmdError {
    fail(format!("{e:#}"))
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
) -> Result<T, CmdError> {
    tokio::task::spawn_blocking(f).await.map_err(CmdError::from)
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct AddUrlArgs {
    url: String,
    referer: Option<String>,
    username: Option<String>,
    password: Option<String>,
    file_name: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct StreamArgs {
    stream: prism_core::events::SniffedStream,
    page_url: Option<String>,
    title: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct AddTorrentArgs {
    source: prism_torrent::TorrentSource,
    name: String,
    size: Option<u64>,
    only_files: Option<Vec<usize>>,
    save_dir: Option<PathBuf>,
    category: Option<String>,
    mode: Option<StartMode>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct HfPresentArgs {
    kind: prism_core::huggingface::RepoKind,
    id: String,
    sha: String,
    folder: PathBuf,
    files: Vec<prism_core::huggingface::RepoFile>,
}

/// Runs `cmd` with `args` (an object of the arguments by name).
pub async fn run(core: &Core, cmd: &str, args: Value, started_ms: u64) -> CmdResult {
    let a = &args;
    match cmd {
        "bootstrap" => ok(core.bootstrap()),
        "update_settings" => ok(core.update_settings(&arg::<Value>(a, "patch")?)?),
        "toggle_speed_limiter" => ok(core.toggle_speed_limiter()?),

        // ----- adding downloads -----
        "add_url" => {
            let args: AddUrlArgs = arg(a, "args")?;
            let url = args.url.trim().to_string();
            if url.is_empty() {
                return Err(fail("Enter an address"));
            }
            let torrents = core.torrents_enabled();
            if !torrents && url.to_ascii_lowercase().starts_with("magnet:") {
                return Err(fail(prism_core::manager::TORRENTS_OFF));
            }
            if !(url.contains("://") || (torrents && url.starts_with("magnet:"))) {
                return Err(fail(if torrents {
                    "The address must start with http://, https://, ftp:// or magnet:"
                } else {
                    "The address must start with http://, https:// or ftp://"
                }));
            }
            let n = NewItem {
                url,
                referer: args.referer,
                username: args.username.filter(|u| !u.is_empty()),
                password: args.password,
                file_name: args.file_name.filter(|f| !f.is_empty()),
                ..Default::default()
            };
            ok(core.capture(n, CaptureSource::Manual))
        }
        "get_capture" => ok(core.pending_capture(&arg::<String>(a, "id")?)),
        "confirm_capture" => ok(core.confirm_capture(arg(a, "decision")?)?),
        "cancel_capture" => {
            core.cancel_capture(&arg::<String>(a, "id")?);
            ok(())
        }
        "reprobe_capture" => {
            core.reprobe_capture(
                &arg::<String>(a, "id")?,
                arg(a, "username")?,
                arg(a, "password")?,
            );
            ok(())
        }
        "zip_contents" => ok(core.zip_contents(&arg::<String>(a, "id")?).await?),
        "extract_zip_file" => {
            let dir: PathBuf = arg(a, "dir")?;
            ok(core
                .extract_zip_file(&arg::<String>(a, "id")?, arg(a, "index")?, &dir)
                .await?)
        }
        "cancel_zip_file" => {
            core.cancel_zip_file(&arg::<String>(a, "id")?, arg(a, "index")?);
            ok(())
        }
        "batch_from_pattern" => ok(core.batch_from_pattern(&arg::<String>(a, "pattern")?)?),
        "batch_from_text" => {
            let text: String = arg(a, "text")?;
            let torrents = core.torrents_enabled();
            let entries: Vec<BatchEntry> = text
                .split_whitespace()
                .filter(|t| t.contains("://") || (torrents && t.starts_with("magnet:")))
                .map(|u| BatchEntry {
                    url: u.to_string(),
                    ..Default::default()
                })
                .collect();
            if entries.is_empty() {
                return Err(fail("No addresses found"));
            }
            ok(core.open_batch("Links from text".into(), None, entries))
        }
        "get_batch" => ok(core.pending_batch(&arg::<String>(a, "id")?)),
        "confirm_batch" => ok(core.confirm_batch(arg(a, "decision")?)?.len()),
        "cancel_batch" => {
            core.cancel_batch(&arg::<String>(a, "id")?);
            ok(())
        }
        "get_video" => ok(core.pending_video(&arg::<String>(a, "id")?)),
        "open_video_url" => ok(core.open_video(arg(a, "url")?, None, Vec::new(), None)),
        "probe_video" => ok(core
            .probe_video_for_window(&arg::<String>(a, "url")?)
            .await
            .map_err(chain)?),
        "confirm_video" => ok(core.confirm_video(arg(a, "decision")?)?.len()),
        "video_file_exists" => ok(core.video_file_exists(
            arg(a, "saveDir")?,
            &arg::<String>(a, "fileName")?,
            arg(a, "audio")?,
        )),
        "cancel_video" => {
            core.cancel_video(&arg::<String>(a, "id")?);
            ok(())
        }
        "add_stream" => {
            let s: StreamArgs = arg(a, "args")?;
            ok(core.add_stream(s.stream, s.page_url, s.title, StartMode::Now)?)
        }
        "inspect_torrent" => ok(core
            .inspect_torrent(arg(a, "source")?)
            .await
            .map_err(chain)?),
        "read_torrent_file" => {
            if !core.torrents_enabled() {
                return Err(fail(prism_core::manager::TORRENTS_OFF));
            }
            let path: PathBuf = arg(a, "path")?;
            let bytes = tokio::fs::read(&path).await?;
            ok(prism_torrent::TorrentSource::File(bytes))
        }
        "add_torrent" => {
            let t: AddTorrentArgs = arg(a, "args")?;
            ok(core.add_torrent(
                t.source,
                t.name,
                t.size,
                t.only_files,
                t.save_dir,
                t.category,
                t.mode.unwrap_or_default(),
            )?)
        }

        // ----- Hugging Face -----
        "hf_context" => ok(core.hf_context()),
        "hf_repo" => ok(core.hf_repo(&arg::<String>(a, "input")?).await?),
        "hf_search" => ok(core.hf_search(&arg::<String>(a, "query")?).await?),
        "hf_present" => {
            let p: HfPresentArgs = arg(a, "args")?;
            let core = core.clone();
            ok(
                blocking(move || core.hf_present(p.kind, &p.id, &p.sha, &p.folder, &p.files))
                    .await?,
            )
        }
        "hf_add" => ok(core.hf_add(arg(a, "args")?)?),

        // ----- Tools: convert, make smaller, ZIP -----
        "media_inspect" => ok(core.media_inspect(arg(a, "paths")?).await),
        "media_plan" => {
            let files: Vec<prism_core::media::MediaInfo> = arg(a, "files")?;
            ok(core.media_plan(&files, arg(a, "targetBytes")?))
        }
        "media_start" => ok(core.media_start(arg(a, "request")?)?),
        "media_cancel" => {
            core.media_cancel(&arg::<String>(a, "id")?);
            ok(())
        }
        "media_jobs" => ok(core.media_jobs()),
        "media_clear" => ok(core.media_clear()),

        // ----- the list -----
        "start_items" => {
            core.start_items(&arg::<Vec<String>>(a, "ids")?);
            ok(())
        }
        "pause_items" => {
            core.pause_items(&arg::<Vec<String>>(a, "ids")?);
            ok(())
        }
        "pause_all" => {
            core.pause_all();
            ok(())
        }
        "resume_all" => {
            core.resume_all();
            ok(())
        }
        "delete_items" => {
            let ids: Vec<String> = arg(a, "ids")?;
            core.delete_items(&ids, arg(a, "deleteFiles")?, arg(a, "permanent")?)
                .await?;
            ok(())
        }
        "restore_items" => {
            core.restore_items(&arg::<Vec<String>>(a, "ids")?);
            ok(())
        }
        "empty_trash" => {
            core.empty_trash().await?;
            ok(())
        }
        "remove_completed" => {
            core.remove_completed().await?;
            ok(())
        }
        "set_pinned" => {
            core.set_pinned(&arg::<Vec<String>>(a, "ids")?, arg(a, "pinned")?);
            ok(())
        }
        "missing_files" => {
            let core = core.clone();
            ok(blocking(move || core.missing_files()).await?)
        }
        "statistics" => ok(core.statistics()?),
        "clear_statistics" => {
            core.clear_statistics()?;
            ok(())
        }
        "redownload" => {
            core.redownload(&arg::<String>(a, "id")?)?;
            ok(())
        }
        "update_item" => ok(core.update_item(&arg::<String>(a, "id")?, arg(a, "patch")?)?),
        "item_details" => ok(core.item_details(&arg::<String>(a, "id")?)),
        // "Extract" in the Download complete window (#56): into a folder beside the ZIP (which
        // the desktop app then opens).
        "extract_item" => {
            let item = core
                .item(&arg::<String>(a, "id")?)
                .ok_or_else(|| fail("unknown item"))?;
            let path = item.path();
            if item.status != prism_core::model::Status::Completed
                || !path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
            {
                return Err(fail("not a finished ZIP"));
            }
            let dir = blocking(move || prism_core::unzip::extract_zip(&path))
                .await?
                .map_err(chain)?;
            ok(dir)
        }
        "remove_deleted_files" => ok(core.remove_deleted_files().await),
        "remove_old_finished" => ok(core.remove_old_finished().await),

        // ----- queues & categories -----
        "assign_to_queue" => {
            core.assign_to_queue(&arg::<Vec<String>>(a, "ids")?, arg(a, "queueId")?);
            ok(())
        }
        "move_to_folder" => {
            let ids: Vec<String> = arg(a, "ids")?;
            let dir: PathBuf = arg(a, "dir")?;
            let core = core.clone();
            ok(blocking(move || core.move_to_folder(&ids, &dir)).await?)
        }
        "move_in_queue" => {
            core.move_in_queue(&arg::<Vec<String>>(a, "ids")?, arg(a, "delta")?);
            ok(())
        }
        "upsert_queue" => {
            let r = core.upsert_queue(arg(a, "queue")?).map_err(chain);
            core.arm_wake_timers();
            ok(r?)
        }
        "delete_queue" => ok(core.delete_queue(&arg::<String>(a, "id")?)?),
        "start_queue" => {
            core.start_queue(&arg::<String>(a, "id")?);
            ok(())
        }
        "stop_queue" => {
            core.stop_queue(&arg::<String>(a, "id")?);
            ok(())
        }
        "next_schedule_runs" => ok(core.next_schedule_runs()),
        "cancel_post_action" => {
            core.cancel_post_action();
            ok(())
        }
        "upsert_category" => ok(core.upsert_category(arg(a, "category")?)?),
        "delete_category" => ok(core.delete_category(&arg::<String>(a, "id")?)?),

        // ----- site grabber -----
        "grabber_projects" => ok(core.grabber_projects()),
        "start_grabber" => {
            ok(core.start_grabber(arg(a, "projectId")?, arg(a, "name")?, arg(a, "config")?)?)
        }
        "stop_grabber" => {
            core.stop_grabber(&arg::<String>(a, "projectId")?);
            ok(())
        }
        "delete_grabber_project" => {
            core.delete_grabber_project(&arg::<String>(a, "projectId")?)?;
            ok(())
        }
        "download_grabbed" => {
            let urls: Vec<String> = arg(a, "urls")?;
            let mode: Option<StartMode> = arg(a, "mode")?;
            ok(core
                .download_grabbed(
                    &arg::<String>(a, "projectId")?,
                    &urls,
                    arg(a, "saveDir")?,
                    arg(a, "keepStructure")?,
                    mode.unwrap_or(StartMode::Now),
                )?
                .len())
        }

        // ----- import / export (paths on the server) -----
        "export_list" => {
            let path: PathBuf = arg(a, "path")?;
            std::fs::write(path, core.export_list()?)?;
            ok(())
        }
        "import_list" => {
            let text = std::fs::read_to_string(arg::<PathBuf>(a, "path")?)?;
            ok(core.import_list(&text)?)
        }
        "export_settings" => {
            let path: PathBuf = arg(a, "path")?;
            std::fs::write(path, core.export_settings()?)?;
            ok(())
        }
        "import_settings" => {
            let text = std::fs::read_to_string(arg::<PathBuf>(a, "path")?)?;
            ok(core.import_settings(&text)?)
        }
        "export_diagnostics" => {
            core.export_diagnostics(&arg::<PathBuf>(a, "path")?)?;
            ok(())
        }

        // ----- video tools -----
        "tool_status" => ok(core.tool_status().await),
        "ensure_tools" => ok(core.ensure_tools().await.map_err(chain)?),
        "update_ytdlp" => ok(core.update_ytdlp().await.map_err(chain)?),

        // ----- about this computer -----
        "free_space" => ok(prism_core::platform::available_space(&arg::<PathBuf>(
            a, "path",
        )?)),
        "data_dir" => ok(core.data_dir()),

        // ----- the desktop's, answered for a browser -----
        // A server is updated with its package or image, not from inside.
        "check_update" => ok(Value::Null),
        "native_material" => ok(false),
        "main_window_starts_visible" => ok(true),
        "app_run_id" => ok(started_ms),
        "set_ui_language" => ok(()),
        "set_autostart" => ok(false),
        // The browser plays sounds itself.
        "play_sound" => ok(()),
        "integration_status"
        | "repair_integration"
        | "extension_dir"
        | "extension_folder"
        | "open_browser"
        | "open_extension_store"
        | "open_item"
        | "reveal_item"
        | "open_path"
        | "open_file"
        | "reveal_path"
        | "start_file_drag"
        | "start_files_drag"
        | "install_update"
        | "read_sound_file"
        | "clipboard_read"
        | "clipboard_write" => Err(fail(NOT_ON_SERVER)),
        _ => Err(CmdError::Unknown),
    }
}

/// What `/api/health` says.
pub fn health() -> Value {
    json!({ "ok": true, "version": prism_core::APP_VERSION })
}
