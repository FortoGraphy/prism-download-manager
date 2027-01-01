//! How the examples are driven: commands typed on stdin or sent to a port on this computer, and
//! events as JSON lines on stdout, which that port also gives back. So a test on a phone can
//! tell its other device what to do.

use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};
use std::future::Future;
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex};

type Answer = Pin<Box<dyn Future<Output = Result<Value, String>> + Send>>;
type Run = Arc<dyn Fn(String) -> Answer + Send + Sync>;

/// What happened so far, numbered from 1.
#[derive(Clone, Default)]
pub struct Log(Arc<Mutex<Vec<Value>>>);

impl Log {
    /// Prints an event as a line and keeps it.
    pub fn say(&self, mut event: Value) {
        println!("{event}");
        let mut all = self.0.lock().unwrap();
        event["n"] = json!(all.len() + 1);
        all.push(event);
    }
}

#[derive(serde::Deserialize)]
struct After {
    #[serde(default)]
    after: usize,
}

/// Runs commands until "quit". `port` 0: from stdin only. The end of stdin ends only a program
/// without a port.
pub async fn run(log: Log, port: u16, run: Run) -> anyhow::Result<()> {
    let (quit, mut over) = tokio::sync::mpsc::unbounded_channel::<()>();
    if port > 0 {
        let l = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
        let (l_log, l_run, l_quit) = (log.clone(), run.clone(), quit.clone());
        let command = move |headers: HeaderMap, body: String| {
            let (run, quit) = (l_run.clone(), l_quit.clone());
            async move {
                if !ours(&headers) {
                    return StatusCode::FORBIDDEN.into_response();
                }
                let line = body.trim().to_string();
                if line == "quit" {
                    let _ = quit.send(());
                    return StatusCode::OK.into_response();
                }
                match run(line).await {
                    Ok(v) => axum::Json(v).into_response(),
                    Err(e) => {
                        (StatusCode::BAD_REQUEST, axum::Json(json!({ "error": e }))).into_response()
                    }
                }
            }
        };
        let events = |State(log): State<Log>, headers: HeaderMap, Query(q): Query<After>| async move {
            let list = || {
                log.0
                    .lock()
                    .unwrap()
                    .iter()
                    .skip(q.after)
                    .cloned()
                    .collect::<Vec<_>>()
            };
            let r: Response = match ours(&headers) {
                true => axum::Json(list()).into_response(),
                false => StatusCode::FORBIDDEN.into_response(),
            };
            r
        };
        let app = axum::Router::new()
            .route("/", axum::routing::post(command).get(events))
            .with_state(l_log);
        tokio::spawn(async move { axum::serve(l, app).await });
    }
    let (tx, mut lines) = tokio::sync::mpsc::unbounded_channel::<String>();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    let mut typed = true;
    loop {
        let line = tokio::select! {
            _ = over.recv() => return Ok(()),
            l = lines.recv(), if typed => match l {
                Some(l) => l.trim().to_string(),
                None if port > 0 => {
                    typed = false;
                    continue;
                }
                None => return Ok(()),
            },
        };
        match line.as_str() {
            "" => {}
            "quit" => return Ok(()),
            _ => match run(line).await {
                Ok(v) if v.get("type").is_some() => log.say(v),
                Ok(v) => log.say(json!({ "type": "ok", "payload": v })),
                Err(e) => log.say(json!({ "type": "error", "payload": e })),
            },
        }
    }
}

/// Not a page in this computer's browser: it can't add a header of its own to a request for
/// another address, and one that pretends to be this address comes under its own name.
fn ours(h: &HeaderMap) -> bool {
    let host = h.get("host").and_then(|v| v.to_str().ok()).unwrap_or("");
    let host = host.rsplit_once(':').map_or(host, |(name, _)| name);
    h.contains_key("x-peer") && matches!(host, "127.0.0.1" | "localhost" | "10.0.2.2")
}

/// "20", "500K", "5M", "1G" (binary).
pub fn size(s: &str) -> Option<u64> {
    let (n, unit) = match s.find(|c: char| !c.is_ascii_digit()) {
        Some(at) => s.split_at(at),
        None => (s, ""),
    };
    let shift = match unit.to_ascii_uppercase().as_str() {
        "" | "B" => 0,
        "K" | "KB" => 10,
        "M" | "MB" => 20,
        "G" | "GB" => 30,
        _ => return None,
    };
    n.parse::<u64>().ok()?.checked_mul(1 << shift)
}

/// `count` files of `size` bytes: one alone, more in a folder. Returns what to send.
pub fn make_files(dir: &Path, count: usize, size: u64) -> std::io::Result<PathBuf> {
    use std::io::Write;
    let write = |path: &Path, seed: u64| -> std::io::Result<()> {
        // Different in every file and at every place, so a mixed-up one is seen.
        let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut f = std::io::BufWriter::new(std::fs::File::create(path)?);
        let mut left = size;
        while left > 0 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let n = left.min(8);
            f.write_all(&x.to_le_bytes()[..n as usize])?;
            left -= n;
        }
        f.flush()
    };
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir)?;
    if count == 1 {
        let path = dir.join("Test film.mp4");
        write(&path, 1)?;
        return Ok(path);
    }
    let folder = dir.join("Test folder");
    for n in 0..count {
        let sub = folder.join(format!("Part {}", n / 100 + 1));
        if n % 100 == 0 {
            std::fs::create_dir_all(&sub)?;
        }
        write(&sub.join(format!("Picture {:05}.jpg", n + 1)), n as u64 + 1)?;
    }
    Ok(folder)
}

/// Every file in `dir` with its size and SHA-256, by its path there.
pub fn list_files(dir: &Path) -> Value {
    use sha2::{Digest, Sha256};
    fn walk(root: &Path, dir: &Path, out: &mut Vec<Value>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = e.path();
            let hidden = e.file_name().to_string_lossy().starts_with('.');
            if path.is_dir() && !hidden {
                walk(root, &path, out);
            } else if path.is_file()
                && let Ok(mut f) = std::fs::File::open(&path)
            {
                let mut sha = Sha256::new();
                let mut buf = vec![0u8; 1 << 16];
                let mut size = 0;
                while let Ok(n @ 1..) = std::io::Read::read(&mut f, &mut buf) {
                    sha.update(&buf[..n]);
                    size += n;
                }
                let name = path.strip_prefix(root).unwrap_or(&path);
                out.push(json!({
                    "name": name.to_string_lossy().replace('\\', "/"),
                    "size": size,
                    "sha256": hex::encode(sha.finalize()),
                }));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort_by_key(|f| f["name"].as_str().unwrap_or_default().to_string());
    Value::Array(out)
}
