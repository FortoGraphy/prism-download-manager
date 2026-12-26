//! Requests from AI agents and scripts (#232). `prism-native-host mcp` (an MCP server) and its
//! commands (`add`, `list`, ...) send them to `/v1/control` as `{"type": ..., ...}`; the reply is
//! `{"ok": true, ...}` or `{"ok": false, "error": {"code", "message"}}`.
//!
//! They work only while Settings › MCP & CLI allows it. `info` answers either way,
//! so the tools can say it's off. Nothing here deletes files: `remove` takes downloads off the
//! list (into the Trash when it's on) and leaves their files where they are.

use super::capture::{is_torrent_link, is_video_page, name_from_url};
use super::{Core, NewItem, StartMode, VideoDecision};
use crate::events::CoreEvent;
use crate::model::{DownloadItem, Status};
use serde_json::{Value, json};
use std::path::PathBuf;

/// The most downloads `list` returns at once.
const LIST_MAX: usize = 500;
/// The most links one `add` takes.
const ADD_MAX: usize = 200;
/// The most active/paused items the extension's status reply carries.
const PROGRESS_ACTIVE_MAX: usize = 8;
/// The most recently finished items it carries alongside the active ones (so a full active list
/// never pushes a just-finished download, and its toast, out of the reply).
const PROGRESS_FINISHED_MAX: usize = 8;
/// Finished downloads stay in the extension's progress list this long.
const PROGRESS_RECENT_MS: i64 = 15_000;
/// The public fields of a progress item (subset of `summary`; no URLs or local paths).
const PROGRESS_FIELDS: [&str; 12] = [
    "id",
    "fileName",
    "status",
    "percent",
    "downloaded",
    "size",
    "speed",
    "etaSeconds",
    "detail",
    "queue",
    "error",
    "finishedAt",
];

fn progress_rank(s: Status) -> u8 {
    match s {
        Status::Connecting | Status::Downloading | Status::Retrying | Status::Processing => 0,
        Status::Queued => 1,
        Status::Paused => 2,
        _ => 3,
    }
}

type Reply = Result<Value, (&'static str, String)>;

fn fail(code: &'static str, message: impl Into<String>) -> (&'static str, String) {
    (code, message.into())
}

impl Core {
    /// Answers one request from an agent or a script.
    pub(crate) async fn handle_control(&self, msg: Value) -> Value {
        let ty = msg
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let app = json!({"name": "Prism", "version": crate::APP_VERSION});
        let enabled = self.settings().automation.enabled;
        if ty == "info" {
            return json!({"ok": true, "app": app, "enabled": enabled});
        }
        if !enabled {
            return json!({"ok": false, "error": {"code": "disabled", "message":
                "Prism doesn't let agents and scripts control it: turn it on in Prism › Settings › MCP & CLI."}});
        }
        tracing::info!("agent/command line: {ty}");
        let reply = match ty.as_str() {
            "add" => self.control_add(&msg).await,
            "list" => self.control_list(&msg),
            "get" => self.control_get(&msg),
            "pause" => self.control_pause_resume(&msg, false),
            "resume" => self.control_pause_resume(&msg, true),
            "remove" => self.control_remove(&msg).await,
            "stats" => self
                .statistics()
                .map(|s| json!({"statistics": s}))
                .map_err(|e| fail("failed", format!("{e:#}"))),
            "queues" => Ok(self.control_queues()),
            "queue" => self.control_queue(&msg),
            "limit" => self.control_limit(&msg),
            "show" => {
                self.emit(CoreEvent::ShowMain);
                Ok(json!({}))
            }
            "" => Err(fail("bad_request", "missing \"type\"")),
            other => Err(fail("bad_request", format!("unknown request \"{other}\""))),
        };
        match reply {
            Ok(mut v) => {
                if let Some(o) = v.as_object_mut() {
                    o.insert("ok".into(), Value::Bool(true));
                }
                v
            }
            Err((code, message)) => {
                json!({"ok": false, "error": {"code": code, "message": message}})
            }
        }
    }

    /// One download as agents, scripts and the browser extension see it, with live progress while
    /// it runs (the same shown speed/ETA as the app windows, see `live_progress`).
    fn summary(&self, item: &DownloadItem) -> Value {
        let (live, queue) = {
            let st = self.0.state.lock();
            let live = super::live_progress(&st, item);
            let queue = item.queue_id.as_ref().and_then(|q| {
                st.queues
                    .iter()
                    .find(|x| &x.id == q)
                    .map(|x| x.name.clone())
            });
            (live, queue)
        };
        let status = live.as_ref().map_or(item.status, |p| p.status);
        let downloaded = live.as_ref().map_or(item.downloaded, |p| p.downloaded);
        let size = live.as_ref().and_then(|p| p.size).or(item.size);
        let percent = if status == Status::Completed {
            Some(100.0)
        } else {
            live.as_ref()
                .and_then(|p| p.fraction)
                .map(|f| f * 100.0)
                .or_else(|| {
                    size.filter(|s| *s > 0)
                        .map(|s| downloaded as f64 * 100.0 / s as f64)
                })
                .map(|p| (p.min(100.0) * 10.0).round() / 10.0)
        };
        json!({
            "id": item.id,
            "fileName": item.file_name,
            "url": item.url,
            "kind": item.kind,
            "status": status.as_str(),
            "percent": percent,
            "downloaded": downloaded,
            "size": size,
            "speed": live.as_ref().map(|p| p.speed),
            "etaSeconds": live.as_ref().and_then(|p| p.eta_secs),
            "detail": live.as_ref().and_then(|p| p.detail.clone()),
            "folder": item.save_dir,
            "path": item.path(),
            "category": item.category,
            "queue": queue,
            "error": item.error,
            "addedAt": item.added_at,
            "finishedAt": item.finished_at,
            "inTrash": item.trashed,
        })
    }

    /// Progress for the browser extension's popup and finished-download toast: the downloads that
    /// are still going or paused, plus the ones that finished in the last few seconds, as the
    /// public part of [`Self::summary`]. Same source as the app windows, so numbers cannot drift.
    pub(crate) fn progress_items(&self) -> Value {
        let now = crate::model::now_ms();
        let items: Vec<DownloadItem> = {
            let st = self.0.state.lock();
            let (mut active, mut finished): (Vec<DownloadItem>, Vec<DownloadItem>) = st
                .items
                .values()
                .filter(|i| !i.trashed)
                .filter(|i| {
                    matches!(
                        i.status,
                        Status::Queued
                            | Status::Connecting
                            | Status::Downloading
                            | Status::Retrying
                            | Status::Paused
                            | Status::Processing
                    ) || (matches!(i.status, Status::Completed | Status::Failed)
                        && i.finished_at
                            .is_some_and(|t| t >= now.saturating_sub(PROGRESS_RECENT_MS)))
                })
                .cloned()
                .partition(|i| progress_rank(i.status) < 3);
            active.sort_by_key(|i| (progress_rank(i.status), std::cmp::Reverse(i.added_at)));
            active.truncate(PROGRESS_ACTIVE_MAX);
            finished.sort_by_key(|i| {
                (
                    std::cmp::Reverse(i.finished_at.unwrap_or_default()),
                    std::cmp::Reverse(i.added_at),
                )
            });
            finished.truncate(PROGRESS_FINISHED_MAX);
            active.extend(finished);
            active
        };
        Value::Array(
            items
                .iter()
                .map(|item| {
                    let s = self.summary(item);
                    let mut public = serde_json::Map::new();
                    if let Some(obj) = s.as_object() {
                        for key in PROGRESS_FIELDS {
                            if let Some(v) = obj.get(key) {
                                public.insert((*key).into(), v.clone());
                            }
                        }
                    }
                    Value::Object(public)
                })
                .collect(),
        )
    }

    fn ids_of(msg: &Value) -> Vec<String> {
        match msg.get("ids") {
            Some(Value::Array(a)) => a
                .iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect(),
            Some(Value::String(s)) => vec![s.clone()],
            _ => msg
                .get("id")
                .and_then(Value::as_str)
                .map(|s| vec![s.to_string()])
                .unwrap_or_default(),
        }
    }

    /// The queue named `q` (its id or its name, any case).
    fn queue_named(&self, q: &str) -> Option<crate::model::Queue> {
        let queues = self.queues();
        queues
            .iter()
            .find(|x| x.id == q)
            .or_else(|| queues.iter().find(|x| x.name.eq_ignore_ascii_case(q)))
            .cloned()
    }

    async fn control_add(&self, msg: &Value) -> Reply {
        let mut urls: Vec<String> = match msg.get("urls") {
            Some(Value::Array(a)) => a
                .iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect(),
            _ => Vec::new(),
        };
        if let Some(u) = msg.get("url").and_then(Value::as_str) {
            urls.insert(0, u.to_string());
        }
        let urls: Vec<String> = urls
            .into_iter()
            .map(|u| u.trim().to_string())
            .filter(|u| !u.is_empty())
            .collect();
        if urls.is_empty() {
            return Err(fail(
                "bad_request",
                "give the address to download (\"url\")",
            ));
        }
        if urls.len() > ADD_MAX {
            return Err(fail(
                "bad_request",
                format!("at most {ADD_MAX} addresses at once"),
            ));
        }
        let text = |key: &str| {
            msg.get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from)
        };
        let folder = match text("folder") {
            Some(f) => {
                let path = PathBuf::from(&f);
                if !path.is_absolute() {
                    return Err(fail(
                        "bad_request",
                        format!("the folder must be a full path: {f}"),
                    ));
                }
                Some(path)
            }
            None => None,
        };
        let file_name = text("fileName").map(|f| super::sanitize_name(&f));
        if file_name.is_some() && urls.len() > 1 {
            return Err(fail(
                "bad_request",
                "a file name goes with one address only",
            ));
        }
        let mode = match (text("queue"), text("start").as_deref()) {
            (Some(q), _) => match self.queue_named(&q) {
                Some(queue) => StartMode::Queue(queue.id),
                None => return Err(fail("not_found", format!("no queue called \"{q}\""))),
            },
            (None, None | Some("now")) => StartMode::Now,
            (None, Some("later")) => StartMode::Later,
            (None, Some(other)) => {
                return Err(fail(
                    "bad_request",
                    format!("\"start\" is \"now\" or \"later\", not \"{other}\""),
                ));
            }
        };
        let quality = text("quality").unwrap_or_else(|| "best".into());

        let server = crate::huggingface::endpoint(&self.settings().hugging_face);
        let mut added = Vec::new();
        let mut files = Vec::new();
        for url in urls {
            let lower = url.to_ascii_lowercase();
            if let Some(path) = torrent_file_path(&url) {
                let bytes = read_torrent_file(&path).await.map_err(|e| {
                    fail(
                        "not_found",
                        format!("couldn't read {}: {e}", path.display()),
                    )
                })?;
                let source = prism_torrent::TorrentSource::File(bytes);
                // Read at once: it has the name and size, and a file that isn't a torrent is
                // refused here instead of failing in the list.
                let meta = self.inspect_torrent(source.clone()).await.map_err(|e| {
                    fail("failed", format!("couldn't open {}: {e:#}", path.display()))
                })?;
                let item = self
                    .add_torrent(
                        source,
                        super::sanitize_name(&meta.name),
                        Some(meta.total_size),
                        None,
                        folder.clone(),
                        None,
                        mode.clone(),
                    )
                    .map_err(|e| fail("failed", format!("{e:#}")))?;
                added.push(item);
                continue;
            }
            if !(lower.starts_with("magnet:")
                || ["http://", "https://", "ftp://", "ftps://"]
                    .iter()
                    .any(|s| lower.starts_with(s)))
            {
                return Err(fail(
                    "bad_request",
                    format!(
                        "not a download address (http, https, ftp, magnet or a .torrent file's full path): {url}"
                    ),
                ));
            }
            if let Some(crate::huggingface::Link::Repo(_)) =
                crate::huggingface::parse(&url, &server)
            {
                return Err(fail(
                    "unsupported",
                    format!(
                        "{url} is a Hugging Face model page: give the address of one of its files, or download the model in Prism's model window"
                    ),
                ));
            }
            if lower.starts_with("magnet:") || is_torrent_link(&url) {
                let name = torrent_name(&url);
                let item = self
                    .add_torrent(
                        prism_torrent::TorrentSource::Url(url),
                        name,
                        None,
                        None,
                        folder.clone(),
                        None,
                        mode.clone(),
                    )
                    .map_err(|e| fail("failed", format!("{e:#}")))?;
                added.push(item);
            } else if is_video_page(&url) {
                added.extend(
                    self.add_video(
                        url,
                        &quality,
                        folder.clone(),
                        file_name.clone(),
                        mode.clone(),
                    )
                    .await?,
                );
            } else {
                files.push(NewItem {
                    url,
                    file_name: file_name.clone(),
                    save_dir: folder.clone(),
                    ..Default::default()
                });
            }
        }
        if !files.is_empty() {
            added.extend(
                self.add_items(files, mode)
                    .map_err(|e| fail("failed", format!("{e:#}")))?,
            );
        }
        let added: Vec<Value> = added.iter().map(|i| self.summary(i)).collect();
        Ok(json!({"added": added}))
    }

    /// A video page (YouTube, Vimeo, ...): its qualities are read like the Download video window
    /// does, and `quality` picks one: "best", "audio", or the most a height allows ("720").
    async fn add_video(
        &self,
        url: String,
        quality: &str,
        folder: Option<PathBuf>,
        file_name: Option<String>,
        mode: StartMode,
    ) -> Result<Vec<DownloadItem>, (&'static str, String)> {
        let probe = self
            .probe_video(&url, Default::default())
            .await
            .map_err(|e| fail("failed", format!("couldn't read the video page: {e:#}")))?;
        if probe.get("kind").and_then(Value::as_str) == Some("playlist") {
            return Err(fail(
                "unsupported",
                format!(
                    "{url} is a playlist: give the address of one of its videos, or download it in Prism's Download video window"
                ),
            ));
        }
        let choices: Vec<Value> = probe
            .get("choices")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let choice = pick_choice(&choices, quality).ok_or_else(|| {
            fail(
                "not_found",
                format!("no \"{quality}\" quality for {url} (try \"best\" or \"audio\")"),
            )
        })?;
        let text = |key: &str| probe.get(key).and_then(Value::as_str).map(String::from);
        self.confirm_video(VideoDecision {
            page_url: url,
            choice,
            options: json!({}),
            save_dir: folder,
            title: text("title"),
            thumbnail: text("thumbnail"),
            duration: probe.get("duration").and_then(Value::as_f64),
            mode,
            file_name,
            ..Default::default()
        })
        .map_err(|e| fail("failed", format!("{e:#}")))
    }

    fn control_list(&self, msg: &Value) -> Reply {
        let status = msg.get("status").and_then(Value::as_str).unwrap_or("all");
        let search = msg
            .get("search")
            .and_then(Value::as_str)
            .map(|s| s.trim().to_lowercase())
            .filter(|s| !s.is_empty());
        let limit = msg
            .get("limit")
            .and_then(Value::as_u64)
            .map_or(50, |n| (n as usize).clamp(1, LIST_MAX));
        let wanted = |s: Status, trashed: bool| -> Option<bool> {
            Some(match status {
                "all" => !trashed,
                "active" => {
                    !trashed
                        && matches!(
                            s,
                            Status::Connecting
                                | Status::Downloading
                                | Status::Retrying
                                | Status::Processing
                        )
                }
                "unfinished" => !trashed && s != Status::Completed,
                "finished" | "completed" => !trashed && s == Status::Completed,
                "failed" => !trashed && s == Status::Failed,
                "paused" => !trashed && matches!(s, Status::Paused | Status::Idle),
                "queued" => !trashed && s == Status::Queued,
                "trash" => trashed,
                _ => return None,
            })
        };
        if wanted(Status::Idle, false).is_none() {
            return Err(fail(
                "bad_request",
                format!(
                    "unknown status \"{status}\" (all, active, unfinished, finished, failed, paused, queued, trash)"
                ),
            ));
        }
        let mut items: Vec<DownloadItem> = {
            let st = self.0.state.lock();
            st.items.values().cloned().collect()
        };
        items.sort_by_key(|i| std::cmp::Reverse(i.added_at));
        let mut picked = Vec::new();
        let mut total = 0usize;
        for item in &items {
            let s = self.summary(item);
            let live = s
                .get("status")
                .and_then(Value::as_str)
                .and_then(status_from)
                .unwrap_or(item.status);
            if wanted(live, item.trashed) != Some(true) {
                continue;
            }
            if let Some(q) = &search
                && !item.file_name.to_lowercase().contains(q)
                && !item.url.to_lowercase().contains(q)
            {
                continue;
            }
            total += 1;
            if picked.len() < limit {
                picked.push(s);
            }
        }
        Ok(json!({"total": total, "downloads": picked}))
    }

    fn control_get(&self, msg: &Value) -> Reply {
        let ids = Self::ids_of(msg);
        let Some(id) = ids.first() else {
            return Err(fail("bad_request", "give the download's \"id\""));
        };
        let item = self
            .item(id)
            .ok_or_else(|| fail("not_found", format!("no download with id {id}")))?;
        Ok(json!({"download": self.summary(&item)}))
    }

    fn control_pause_resume(&self, msg: &Value, resume: bool) -> Reply {
        let all = msg.get("all").and_then(Value::as_bool).unwrap_or(false);
        if all {
            let before = self.count_where(|s| {
                if resume {
                    matches!(s, Status::Paused | Status::Failed | Status::Idle)
                } else {
                    s.is_active() || s == Status::Queued
                }
            });
            if resume {
                self.resume_all();
            } else {
                self.pause_all();
            }
            return Ok(json!({"count": before}));
        }
        let ids = self.known_ids(msg)?;
        if resume {
            self.start_items(&ids);
        } else {
            self.pause_items(&ids);
        }
        Ok(json!({"count": ids.len()}))
    }

    async fn control_remove(&self, msg: &Value) -> Reply {
        let ids = self.known_ids(msg)?;
        // Off the list only (into the Trash when it's on): files stay where they are.
        self.delete_items(&ids, false, false)
            .await
            .map_err(|e| fail("failed", format!("{e:#}")))?;
        Ok(json!({"count": ids.len()}))
    }

    /// The ids in `msg`, all of them downloads in the list.
    fn known_ids(&self, msg: &Value) -> Result<Vec<String>, (&'static str, String)> {
        let ids = Self::ids_of(msg);
        if ids.is_empty() {
            return Err(fail("bad_request", "give the downloads' \"ids\""));
        }
        let st = self.0.state.lock();
        if let Some(missing) = ids.iter().find(|id| !st.items.contains_key(*id)) {
            return Err(fail("not_found", format!("no download with id {missing}")));
        }
        Ok(ids)
    }

    fn count_where(&self, f: impl Fn(Status) -> bool) -> usize {
        self.0
            .state
            .lock()
            .items
            .values()
            .filter(|i| !i.trashed && f(i.status))
            .count()
    }

    fn control_queues(&self) -> Value {
        let counts: std::collections::HashMap<String, usize> = {
            let st = self.0.state.lock();
            let mut m = std::collections::HashMap::new();
            for i in st
                .items
                .values()
                .filter(|i| !i.trashed && i.status != Status::Completed)
            {
                if let Some(q) = &i.queue_id {
                    *m.entry(q.clone()).or_insert(0) += 1;
                }
            }
            m
        };
        let queues: Vec<Value> = self
            .queues()
            .iter()
            .map(|q| json!({"id": q.id, "name": q.name, "running": q.running, "waiting": counts.get(&q.id).copied().unwrap_or(0), "atOnce": q.max_concurrent}))
            .collect();
        json!({"queues": queues})
    }

    fn control_queue(&self, msg: &Value) -> Reply {
        let name = msg.get("queue").and_then(Value::as_str).unwrap_or("main");
        let queue = self
            .queue_named(name)
            .ok_or_else(|| fail("not_found", format!("no queue called \"{name}\"")))?;
        match msg.get("action").and_then(Value::as_str) {
            Some("start") => self.start_queue(&queue.id),
            Some("stop") => self.stop_queue(&queue.id),
            _ => return Err(fail("bad_request", "\"action\" is \"start\" or \"stop\"")),
        }
        Ok(json!({"queue": queue.name}))
    }

    /// The global speed limit: `bytesPerSecond` (0 = no limit).
    fn control_limit(&self, msg: &Value) -> Reply {
        let Some(bps) = msg.get("bytesPerSecond").and_then(Value::as_u64) else {
            return Err(fail(
                "bad_request",
                "give \"bytesPerSecond\" (0 = no limit)",
            ));
        };
        let patch = if bps == 0 {
            json!({"downloads": {"speedLimiterEnabled": false}})
        } else {
            json!({"downloads": {"speedLimiterEnabled": true, "speedLimit": bps}})
        };
        let s = self
            .update_settings(&patch)
            .map_err(|e| fail("failed", format!("{e:#}")))?;
        Ok(
            json!({"enabled": s.downloads.speed_limiter_enabled, "bytesPerSecond": s.downloads.speed_limit}),
        )
    }
}

fn status_from(s: &str) -> Option<Status> {
    serde_json::from_value(Value::String(s.to_string())).ok()
}

/// A magnet's own name (`dn`), else the link's file name.
/// Biggest `.torrent` file read from disk: even ones with a million pieces are smaller.
const TORRENT_FILE_MAX: u64 = 64 << 20;

/// The file on this computer `url` names, when it is a `.torrent` by its full path or a `file:`
/// address (#407). Not one on another computer (`\\server\share`): an AI agent's links come
/// through here too, and opening such a path signs in to that server as the user.
fn torrent_file_path(url: &str) -> Option<PathBuf> {
    let path = if url
        .get(..5)
        .is_some_and(|s| s.eq_ignore_ascii_case("file:"))
    {
        url::Url::parse(url).ok()?.to_file_path().ok()?
    } else {
        PathBuf::from(url)
    };
    (path.is_absolute()
        && on_a_local_drive(&path)
        && path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("torrent")))
    .then_some(path)
}

#[cfg(windows)]
fn on_a_local_drive(path: &std::path::Path) -> bool {
    use std::path::{Component, Prefix};
    matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)))
}

#[cfg(not(windows))]
fn on_a_local_drive(_: &std::path::Path) -> bool {
    true
}

async fn read_torrent_file(path: &std::path::Path) -> std::io::Result<Vec<u8>> {
    let meta = tokio::fs::metadata(path).await?;
    if !meta.is_file() || meta.len() > TORRENT_FILE_MAX {
        return Err(std::io::Error::other("not a torrent file"));
    }
    tokio::fs::read(path).await
}

fn torrent_name(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .filter(|u| u.scheme() == "magnet")
        .and_then(|u| {
            u.query_pairs()
                .find(|(k, _)| k == "dn")
                .map(|(_, v)| v.into_owned())
        })
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| {
            if url.to_ascii_lowercase().starts_with("magnet:") {
                "Torrent".into()
            } else {
                name_from_url(url)
            }
        })
}

/// The video quality `quality` asks for among the Download video window's `choices` (best first):
/// "best" the first video one, "audio" the first sound-only one, a number the best that's at most
/// that tall.
fn pick_choice(choices: &[Value], quality: &str) -> Option<Value> {
    let kind = |c: &Value| {
        c.get("kind")
            .and_then(Value::as_str)
            .unwrap_or("video")
            .to_string()
    };
    let q = quality.trim().to_ascii_lowercase();
    let q = q.trim_end_matches('p');
    match q {
        "best" | "" => choices
            .iter()
            .find(|c| kind(c) == "video")
            .or(choices.first())
            .cloned(),
        "audio" => choices.iter().find(|c| kind(c) == "audio").cloned(),
        _ => {
            let max: u64 = q.parse().ok()?;
            choices
                .iter()
                .filter(|c| kind(c) == "video")
                .filter_map(|c| c.get("height").and_then(Value::as_u64).map(|h| (h, c)))
                .filter(|(h, _)| *h <= max)
                .max_by_key(|(h, _)| *h)
                .map(|(_, c)| c.clone())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn torrent_files_are_taken_by_their_full_path() {
        let full = if cfg!(windows) {
            r"C:\Files\My Linux.torrent"
        } else {
            "/files/My Linux.torrent"
        };
        assert_eq!(torrent_file_path(full), Some(PathBuf::from(full)));
        let address = if cfg!(windows) {
            "file:///C:/Files/My%20Linux.torrent"
        } else {
            "file:///files/My%20Linux.torrent"
        };
        assert_eq!(torrent_file_path(address), Some(PathBuf::from(full)));
        for other in [
            "x.torrent",
            "folder/x.torrent",
            "https://example.com/x.torrent",
            "magnet:?xt=urn:btih:00&dn=x.torrent",
            if cfg!(windows) {
                r"C:\Files\secret.txt"
            } else {
                "/etc/passwd"
            },
            "",
        ] {
            assert_eq!(torrent_file_path(other), None, "{other}");
        }
        #[cfg(windows)]
        for elsewhere in [
            r"\\server\share\x.torrent",
            "//server/share/x.torrent",
            "file://server/share/x.torrent",
            r"\\?\UNC\server\share\x.torrent",
            r"\\.\pipe\x.torrent",
        ] {
            assert_eq!(torrent_file_path(elsewhere), None, "{elsewhere}");
        }
    }

    #[test]
    fn qualities_are_picked_from_the_windows_choices() {
        let choices = vec![
            json!({"id": "v2160p", "kind": "video", "height": 2160}),
            json!({"id": "v1080p", "kind": "video", "height": 1080}),
            json!({"id": "v720p", "kind": "video", "height": 720}),
            json!({"id": "a-m4a", "kind": "audio"}),
        ];
        let id = |q: &str| pick_choice(&choices, q).map(|c| c["id"].as_str().unwrap().to_string());
        assert_eq!(id("best").as_deref(), Some("v2160p"));
        assert_eq!(id("audio").as_deref(), Some("a-m4a"));
        assert_eq!(id("1080").as_deref(), Some("v1080p"));
        assert_eq!(id("1000p").as_deref(), Some("v720p"));
        assert_eq!(id("360"), None);
        assert_eq!(id("tall"), None);
    }

    #[test]
    fn torrents_are_named_by_their_magnet() {
        assert_eq!(
            torrent_name("magnet:?xt=urn:btih:abc&dn=Big%20Buck%20Bunny"),
            "Big Buck Bunny"
        );
        assert_eq!(torrent_name("magnet:?xt=urn:btih:abc"), "Torrent");
        assert_eq!(
            torrent_name("https://example.com/files/ubuntu.iso.torrent"),
            "ubuntu.iso.torrent"
        );
    }
}
