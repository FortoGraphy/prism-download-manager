//! `prism-native-host mcp`: an MCP server for AI agents (#232), over stdio (one JSON-RPC message
//! per line). Its tools add downloads to Prism and look after them; each call goes to the running
//! app's `/v1/control` (Prism starts in the background when it isn't running) and works once
//! Prism's Settings › MCP & CLI allows it.

use crate::control::{self, human_bytes};
use crate::ipc::AppClient;
use serde_json::{Value, json};
use std::io::{self, BufRead, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Protocol versions this server speaks, newest first.
const VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];
/// The longest `wait_for_download` waits in one call.
const WAIT_MAX: u64 = 1800;

const INSTRUCTIONS: &str = "Prism is a download manager on this computer. Use add_download to download files, \
videos from video sites (YouTube, Vimeo, ...) and magnet links into the user's download folder (or a folder you \
name), then wait_for_download or get_download to follow it; a finished download's `path` is the file on disk. \
list_downloads shows what is in Prism's list. Downloads keep running in Prism after a call returns.";

/// Runs the server until stdin closes. Returns the exit code.
pub fn run() -> i32 {
    let client = Arc::new(control::client());
    let out = Arc::new(Mutex::new(io::stdout()));
    let stdin = io::stdin();
    let mut calls: Vec<std::thread::JoinHandle<()>> = Vec::new();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                send(&out, &error(Value::Null, -32700, &format!("not JSON: {e}")));
                continue;
            }
        };
        // Calls run on their own threads: a wait doesn't hold up the others.
        let (client, out) = (client.clone(), out.clone());
        calls.retain(|c| !c.is_finished());
        calls.push(std::thread::spawn(move || {
            let reply = match msg {
                Value::Array(batch) => {
                    let replies: Vec<Value> = batch
                        .into_iter()
                        .filter_map(|m| handle(&client, m))
                        .collect();
                    (!replies.is_empty()).then_some(Value::Array(replies))
                }
                m => handle(&client, m),
            };
            if let Some(r) = reply {
                send(&out, &r);
            }
        }));
    }
    // The client closed its end: answers already on their way get a moment to go out
    // (a script that pipes its requests in), a long wait doesn't keep the process alive.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while calls.iter().any(|c| !c.is_finished()) && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    0
}

fn send(out: &Mutex<io::Stdout>, msg: &Value) {
    let mut out = out.lock().unwrap_or_else(|e| e.into_inner());
    let _ = writeln!(out, "{msg}");
    let _ = out.flush();
}

fn error(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

/// The answer to one message (`None` for a notification).
fn handle(client: &AppClient, msg: Value) -> Option<Value> {
    let id = msg.get("id").cloned();
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    let id = id?; // notifications (initialized, cancelled, ...) get no answer
    let result = match method {
        "initialize" => {
            let asked = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or("");
            let version = VERSIONS
                .iter()
                .find(|v| **v == asked)
                .unwrap_or(&VERSIONS[0]);
            json!({
                "protocolVersion": version,
                "capabilities": {"tools": {"listChanged": false}},
                "serverInfo": {"name": "prism", "title": "Prism download manager", "version": crate::VERSION},
                "instructions": INSTRUCTIONS,
            })
        }
        "ping" => json!({}),
        "tools/list" => json!({"tools": tools()}),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            match call_tool(client, name, &args) {
                Some(Ok((text, data))) => json!({
                    "content": [{"type": "text", "text": text}],
                    "structuredContent": data,
                    "isError": false,
                }),
                Some(Err(e)) => json!({"content": [{"type": "text", "text": e}], "isError": true}),
                None => return Some(error(id, -32602, &format!("unknown tool: {name}"))),
            }
        }
        "resources/list" => json!({"resources": []}),
        "prompts/list" => json!({"prompts": []}),
        _ => return Some(error(id, -32601, &format!("unknown method: {method}"))),
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

fn tool(
    name: &str,
    title: &str,
    description: &str,
    props: Value,
    required: &[&str],
    hints: Value,
) -> Value {
    let mut annotations = json!({"title": title, "openWorldHint": false});
    if let (Some(a), Some(h)) = (annotations.as_object_mut(), hints.as_object()) {
        a.extend(h.clone());
    }
    json!({
        "name": name,
        "title": title,
        "description": description,
        "inputSchema": {"type": "object", "properties": props, "required": required, "additionalProperties": false},
        "annotations": annotations,
    })
}

#[allow(non_snake_case)]
fn READ() -> Value {
    json!({"readOnlyHint": true})
}

#[allow(non_snake_case)]
fn CHANGE() -> Value {
    json!({"readOnlyHint": false, "destructiveHint": false})
}

fn ids_prop() -> Value {
    json!({"type": "array", "items": {"type": "string"}, "description": "Download ids (from add_download or list_downloads)."})
}

fn tools() -> Vec<Value> {
    vec![
        tool(
            "add_download",
            "Download with Prism",
            "Downloads links with Prism: files (http, https, ftp), pages of video sites such as YouTube or Vimeo \
             (the video in the quality asked for) and magnet links. Returns the new downloads with their ids. \
             Downloads run in Prism; follow them with wait_for_download or get_download.",
            json!({
                "urls": {"type": "array", "items": {"type": "string"}, "minItems": 1, "description": "The links to download."},
                "folder": {"type": "string", "description": "Full path of the folder to save into. Default: Prism's download folder for the file's category."},
                "file_name": {"type": "string", "description": "Name for the file (one link only). Default: the name the server gives."},
                "start": {"type": "string", "enum": ["now", "later"], "description": "Start now (default) or just add to the list."},
                "queue": {"type": "string", "description": "Add to this queue (name or id) instead; it starts when the queue runs."},
                "quality": {"type": "string", "description": "Video pages only: \"best\" (default), \"audio\" (sound only) or the largest height, like \"1080\" or \"720\"."},
            }),
            &["urls"],
            CHANGE(),
        ),
        tool(
            "list_downloads",
            "List downloads",
            "The downloads in Prism's list, newest first, with their state, progress, size and file path.",
            json!({
                "status": {"type": "string", "enum": ["all", "active", "unfinished", "finished", "failed", "paused", "queued", "trash"], "description": "Which ones (default: all but the Trash)."},
                "search": {"type": "string", "description": "Only those whose file name or address contains this."},
                "limit": {"type": "integer", "minimum": 1, "maximum": 500, "description": "At most this many (default 50)."},
            }),
            &[],
            READ(),
        ),
        tool(
            "get_download",
            "Get a download",
            "One download: its state (downloading, completed, failed, ...), progress, speed, time left, error and file path.",
            json!({"id": {"type": "string", "description": "The download's id."}}),
            &["id"],
            READ(),
        ),
        tool(
            "wait_for_download",
            "Wait for a download",
            "Waits until a download stops running (finished, failed or paused) or the time is up, then returns it. \
             `finished` is true when the file is complete; its `path` is the file.",
            json!({
                "id": {"type": "string", "description": "The download's id."},
                "timeout_seconds": {"type": "integer", "minimum": 1, "maximum": WAIT_MAX, "description": "How long to wait at most (default 120)."},
            }),
            &["id"],
            READ(),
        ),
        tool(
            "pause_downloads",
            "Pause downloads",
            "Pauses downloads (they can be resumed later), or all running ones.",
            json!({"ids": ids_prop(), "all": {"type": "boolean", "description": "Pause every running or queued download."}}),
            &[],
            CHANGE(),
        ),
        tool(
            "resume_downloads",
            "Resume downloads",
            "Starts or resumes downloads, or all paused, failed and not-yet-started ones.",
            json!({"ids": ids_prop(), "all": {"type": "boolean", "description": "Start every paused, failed or not-yet-started download."}}),
            &[],
            CHANGE(),
        ),
        tool(
            "remove_downloads",
            "Remove downloads from the list",
            "Takes downloads off Prism's list (into its Trash when that's on). Their files stay on disk; a running download stops.",
            json!({"ids": ids_prop()}),
            &["ids"],
            json!({"readOnlyHint": false, "destructiveHint": true, "idempotentHint": true}),
        ),
        tool(
            "get_statistics",
            "Download statistics",
            "How much Prism downloaded: by day, by site and by category, and in all.",
            json!({}),
            &[],
            READ(),
        ),
        tool(
            "list_queues",
            "List queues",
            "Prism's download queues: whether each runs and how many downloads wait in it.",
            json!({}),
            &[],
            READ(),
        ),
        tool(
            "start_queue",
            "Start a queue",
            "Starts a queue: its downloads run, as many at once as the queue allows.",
            json!({"queue": {"type": "string", "description": "The queue's name or id (default: the main queue)."}}),
            &[],
            CHANGE(),
        ),
        tool(
            "stop_queue",
            "Stop a queue",
            "Stops a queue: its running downloads pause.",
            json!({"queue": {"type": "string", "description": "The queue's name or id (default: the main queue)."}}),
            &[],
            CHANGE(),
        ),
        tool(
            "set_speed_limit",
            "Set the speed limit",
            "Limits how fast all downloads together may go, or lifts the limit.",
            json!({"megabytes_per_second": {"type": "number", "minimum": 0, "description": "The limit in MB/s; 0 lifts it."}}),
            &["megabytes_per_second"],
            CHANGE(),
        ),
        tool(
            "show_prism",
            "Show Prism",
            "Brings Prism's window to the front, for the user.",
            json!({}),
            &[],
            json!({"readOnlyHint": false, "destructiveHint": false, "idempotentHint": true}),
        ),
    ]
}

fn text_of(args: &Value, key: &str) -> Option<String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
}

fn ids_of(args: &Value) -> Vec<String> {
    match args.get("ids") {
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(|v| v.as_str().map(String::from))
            .collect(),
        Some(Value::String(s)) => vec![s.clone()],
        _ => Vec::new(),
    }
}

/// Runs tool `name`: `(text for the agent, the data)`; `None` for an unknown tool.
fn call_tool(
    client: &AppClient,
    name: &str,
    args: &Value,
) -> Option<Result<(String, Value), String>> {
    let request = match name {
        "add_download" => {
            let mut urls: Vec<Value> = args
                .get("urls")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            if let Some(u) = text_of(args, "url") {
                urls.insert(0, json!(u));
            }
            if urls.is_empty() {
                return Some(Err("give at least one link in urls".into()));
            }
            let mut r = json!({"type": "add", "urls": urls});
            for (from, to) in [
                ("folder", "folder"),
                ("file_name", "fileName"),
                ("start", "start"),
                ("queue", "queue"),
                ("quality", "quality"),
            ] {
                if let Some(v) = text_of(args, from) {
                    r[to] = json!(v);
                }
            }
            r
        }
        "list_downloads" => {
            let mut r = json!({"type": "list"});
            for key in ["status", "search"] {
                if let Some(v) = text_of(args, key) {
                    r[key] = json!(v);
                }
            }
            if let Some(n) = args.get("limit").and_then(Value::as_u64) {
                r["limit"] = json!(n);
            }
            r
        }
        "get_download" => json!({"type": "get", "id": text_of(args, "id").unwrap_or_default()}),
        "wait_for_download" => {
            let Some(id) = text_of(args, "id") else {
                return Some(Err("give the download's id".into()));
            };
            let secs = args
                .get("timeout_seconds")
                .and_then(Value::as_u64)
                .unwrap_or(120)
                .clamp(1, WAIT_MAX);
            return Some(
                control::wait(client, &id, Duration::from_secs(secs)).map(|r| (wait_text(&r), r)),
            );
        }
        "pause_downloads" | "resume_downloads" => {
            let ty = if name == "pause_downloads" {
                "pause"
            } else {
                "resume"
            };
            if args.get("all").and_then(Value::as_bool) == Some(true) {
                json!({"type": ty, "all": true})
            } else {
                json!({"type": ty, "ids": ids_of(args)})
            }
        }
        "remove_downloads" => json!({"type": "remove", "ids": ids_of(args)}),
        "get_statistics" => json!({"type": "stats"}),
        "list_queues" => json!({"type": "queues"}),
        "start_queue" | "stop_queue" => json!({
            "type": "queue",
            "action": if name == "start_queue" { "start" } else { "stop" },
            "queue": text_of(args, "queue").unwrap_or_else(|| "main".into()),
        }),
        "set_speed_limit" => {
            let Some(mb) = args
                .get("megabytes_per_second")
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite() && *v >= 0.0)
            else {
                return Some(Err("give megabytes_per_second (0 lifts the limit)".into()));
            };
            json!({"type": "limit", "bytesPerSecond": (mb * 1024.0 * 1024.0).round() as u64})
        }
        "show_prism" => json!({"type": "show"}),
        _ => return None,
    };
    Some(control::call(client, request).map(|r| (summary_text(name, &r), r)))
}

/// A line or two for the agent; the details are in the JSON after it.
fn summary_text(tool: &str, r: &Value) -> String {
    let head = match tool {
        "add_download" => {
            let n = r["added"].as_array().map_or(0, Vec::len);
            format!("Added {n} download(s) to Prism.")
        }
        "list_downloads" => format!("{} download(s).", r["total"]),
        "remove_downloads" => format!(
            "Took {} download(s) off the list; their files stay.",
            r["count"]
        ),
        "pause_downloads" => format!("Paused {} download(s).", r["count"]),
        "resume_downloads" => format!("Started {} download(s).", r["count"]),
        "set_speed_limit" if r["enabled"] == true => {
            format!(
                "Speed limit: {}/s.",
                human_bytes(r["bytesPerSecond"].as_f64().unwrap_or(0.0))
            )
        }
        "set_speed_limit" => "No speed limit.".into(),
        "show_prism" => "Prism's window is in front.".into(),
        _ => String::new(),
    };
    let body = serde_json::to_string_pretty(r).unwrap_or_default();
    if head.is_empty() {
        body
    } else {
        format!("{head}\n{body}")
    }
}

fn wait_text(r: &Value) -> String {
    let d = &r["download"];
    let status = d["status"].as_str().unwrap_or("?");
    let head = if r["finished"] == true {
        format!("Finished: {}", d["path"].as_str().unwrap_or(""))
    } else if r["timedOut"] == true {
        format!(
            "Still {status} after the time given ({}% done).",
            d["percent"]
        )
    } else {
        format!("Stopped: {status}.")
    };
    format!(
        "{head}\n{}",
        serde_json::to_string_pretty(r).unwrap_or_default()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client() -> AppClient {
        // Points nowhere: these tests never reach an app.
        AppClient::new(None, std::path::PathBuf::from("prism-does-not-exist"))
    }

    #[test]
    fn handshake_and_tool_list() {
        let c = client();
        let init = handle(&c, json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-03-26"}})).unwrap();
        assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(init["result"]["serverInfo"]["name"], "prism");
        let newer = handle(&c, json!({"jsonrpc": "2.0", "id": 2, "method": "initialize", "params": {"protocolVersion": "2099-01-01"}})).unwrap();
        assert_eq!(newer["result"]["protocolVersion"], VERSIONS[0]);
        assert!(
            handle(
                &c,
                json!({"jsonrpc": "2.0", "method": "notifications/initialized"})
            )
            .is_none()
        );
        let list = handle(
            &c,
            json!({"jsonrpc": "2.0", "id": "t", "method": "tools/list"}),
        )
        .unwrap();
        let tools = list["result"]["tools"].as_array().unwrap();
        assert!(tools.len() >= 10);
        for t in tools {
            assert_eq!(t["inputSchema"]["type"], "object", "{}", t["name"]);
            assert!(t["description"].as_str().unwrap().len() > 20);
        }
        assert_eq!(
            tools
                .iter()
                .filter(|t| t["annotations"]["destructiveHint"] == true)
                .count(),
            1
        );
        let unknown = handle(&c, json!({"jsonrpc": "2.0", "id": 3, "method": "nope"})).unwrap();
        assert_eq!(unknown["error"]["code"], -32601);
        let bad_tool = handle(
            &c,
            json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "fly"}}),
        )
        .unwrap();
        assert_eq!(bad_tool["error"]["code"], -32602);
    }

    #[test]
    fn bad_arguments_are_answered_without_asking_prism() {
        let c = client();
        let r = handle(&c, json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {"name": "set_speed_limit", "arguments": {"megabytes_per_second": -1}}})).unwrap();
        assert_eq!(r["result"]["isError"], true);
        let r = handle(&c, json!({"jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": {"name": "wait_for_download", "arguments": {}}})).unwrap();
        assert_eq!(r["result"]["isError"], true);
        let r = handle(&c, json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": {"name": "add_download", "arguments": {}}})).unwrap();
        assert_eq!(r["result"]["isError"], true);
    }
}
