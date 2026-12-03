//! Agents and scripts (#232): requests to the running app's `/v1/control`, shared by the
//! command line ([`crate::cli`]) and the MCP server ([`crate::mcp`]). Prism is started (in the
//! background) when it isn't running, like the browser extension does.

use crate::ipc::AppClient;
use crate::paths;
use crate::protocol::codes;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

/// The client to the app this host belongs to.
pub fn client() -> AppClient {
    let host_exe =
        std::env::current_exe().unwrap_or_else(|_| PathBuf::from(crate::HOST_BINARY_NAME));
    AppClient::new(paths::ipc_file(), paths::app_executable(&host_exe))
}

/// How long a request may take: adding a video page reads the page first (yt-dlp).
fn timeout_for(ty: &str) -> Duration {
    match ty {
        "add" => Duration::from_secs(150),
        _ => Duration::from_secs(20),
    }
}

/// Sends one request. `Ok` is Prism's answer without its `ok`; `Err` says what went wrong.
pub fn call(client: &AppClient, request: Value) -> Result<Value, String> {
    let ty = request.get("type").and_then(Value::as_str).unwrap_or("");
    let body = serde_json::to_vec(&request).map_err(|e| e.to_string())?;
    let reply = client
        .send_to("control", &body, timeout_for(ty), true)
        .map_err(|(code, message)| describe(code, &message))?;
    if reply.get("ok").and_then(Value::as_bool) == Some(true) {
        let mut reply = reply;
        if let Some(o) = reply.as_object_mut() {
            o.remove("ok");
            o.remove("id");
        }
        return Ok(reply);
    }
    Err(reply
        .pointer("/error/message")
        .and_then(Value::as_str)
        .or_else(|| reply.get("error").and_then(Value::as_str))
        .unwrap_or("Prism refused the request")
        .to_string())
}

fn describe(code: &str, message: &str) -> String {
    match code {
        // An app from before 1.3.0 has no /v1/control.
        codes::APP_ERROR if message.contains("404") => {
            "This version of Prism can't be controlled by agents and scripts yet: update Prism."
                .into()
        }
        codes::APP_UNREACHABLE => format!("Prism didn't start: {message}"),
        codes::UNAUTHORIZED => {
            "Prism didn't accept the request (restart Prism and try again).".into()
        }
        codes::TIMEOUT => "Prism didn't answer in time.".into(),
        _ => message.to_string(),
    }
}

/// Whether a download in this state is still on its way.
pub fn running(status: &str) -> bool {
    matches!(
        status,
        "queued" | "connecting" | "downloading" | "retrying" | "processing"
    )
}

/// Waits until download `id` stops running (finished, failed, paused) or `timeout` passes.
/// The answer is `{"download": ..., "finished": bool, "timedOut": bool}`.
pub fn wait(client: &AppClient, id: &str, timeout: Duration) -> Result<Value, String> {
    let start = Instant::now();
    loop {
        let got = call(client, json!({"type": "get", "id": id}))?;
        let download = got.get("download").cloned().unwrap_or(Value::Null);
        let status = download.get("status").and_then(Value::as_str).unwrap_or("");
        let timed_out = start.elapsed() >= timeout;
        if !running(status) || timed_out {
            return Ok(json!({
                "download": download,
                "finished": status == "completed",
                "timedOut": timed_out && running(status),
            }));
        }
        thread::sleep(Duration::from_millis(800));
    }
}

/// `1.5 MB`, like the app shows sizes (1024-based).
pub fn human_bytes(n: f64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    if n < 1024.0 {
        return format!("{} B", n.round());
    }
    let mut v = n;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if v >= 100.0 {
        format!("{v:.0} {}", UNITS[i])
    } else {
        format!("{v:.1} {}", UNITS[i])
    }
}

/// A speed limit typed by a person: `2M`, `500K`, `1.5 MB/s`, `750000`, or `off` / `0`.
/// Returns bytes per second (0 = no limit).
pub fn parse_rate(text: &str) -> Option<u64> {
    let t = text.trim().to_ascii_lowercase();
    if matches!(t.as_str(), "off" | "none" | "0" | "unlimited") {
        return Some(0);
    }
    let t = t.trim_end_matches("/s").trim_end_matches("ps");
    let t = t.trim_end_matches('b').trim_end_matches('i').trim();
    let (num, mult) = match t.chars().last()? {
        'k' => (&t[..t.len() - 1], 1024.0),
        'm' => (&t[..t.len() - 1], 1024.0 * 1024.0),
        'g' => (&t[..t.len() - 1], 1024.0 * 1024.0 * 1024.0),
        _ => (t, 1.0),
    };
    let v: f64 = num.trim().parse().ok()?;
    (v.is_finite() && v >= 0.0).then(|| (v * mult).round() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates_and_sizes_read_and_print_like_the_app() {
        assert_eq!(parse_rate("2M"), Some(2 * 1024 * 1024));
        assert_eq!(parse_rate("500k"), Some(500 * 1024));
        assert_eq!(parse_rate("1.5 MB/s"), Some(1_572_864));
        assert_eq!(parse_rate("2MiB"), Some(2 * 1024 * 1024));
        assert_eq!(parse_rate("750000"), Some(750_000));
        assert_eq!(parse_rate("off"), Some(0));
        assert_eq!(parse_rate("fast"), None);
        assert_eq!(parse_rate("-1M"), None);
        assert_eq!(human_bytes(512.0), "512 B");
        assert_eq!(human_bytes(1536.0), "1.5 KB");
        assert_eq!(human_bytes(300.0 * 1024.0 * 1024.0), "300 MB");
        assert!(running("downloading") && !running("completed") && !running("paused"));
    }
}
