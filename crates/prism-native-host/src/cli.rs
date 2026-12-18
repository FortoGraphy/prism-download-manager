//! Prism from the command line (#232): `prism-native-host add <url>`, `list`, `wait`, ... talk
//! to the running app (started in the background when needed). They work once Prism's Settings ›
//! MCP & CLI allows it. `--json` prints Prism's answer as JSON for scripts.

use crate::control::{self, human_bytes, parse_rate};
use serde_json::{Value, json};
use std::time::Duration;

pub const USAGE: &str = "\
Prism from the command line (turn it on in Prism › Settings › MCP & CLI)

  add <url>... [--folder <dir>] [--name <file name>] [--later | --queue <queue>]
               [--quality best|audio|<height>] [--wait]
                                 Download links (files, video pages, magnet links) and
                                 .torrent files
  list [--status all|active|unfinished|finished|failed|paused|queued|trash]
       [--search <text>] [--limit <n>]
                                 The downloads in Prism's list, newest first
  get <id>                       One download: its state, progress and file
  wait <id>... [--timeout <seconds>]
                                 Wait until downloads finish (exit code 0 when all did)
  pause <id>... | --all          Pause downloads
  resume <id>... | --all         Start or resume downloads
  remove <id>...                 Take downloads off the list (their files stay)
  stats                          How much Prism downloaded
  limit <rate> | off             Speed limit for all downloads, e.g. 2M or 500K (per second)
  queues                         The queues
  queue start|stop <queue>       Start or stop a queue
  open                           Show Prism's window
  mcp                            Run as an MCP server for AI agents (stdio)

Add --json to any command for Prism's answer as JSON.";

struct Args {
    words: Vec<String>,
    flags: Vec<(String, Option<String>)>,
}

const VALUE_FLAGS: &[&str] = &[
    "--folder",
    "--name",
    "--queue",
    "--quality",
    "--status",
    "--search",
    "--limit",
    "--timeout",
];

fn parse(args: &[String]) -> Result<Args, String> {
    let mut words = Vec::new();
    let mut flags = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if let Some(stripped) = a.strip_prefix("--") {
            let (key, inline) = match stripped.split_once('=') {
                Some((k, v)) => (format!("--{k}"), Some(v.to_string())),
                None => (a.clone(), None),
            };
            if VALUE_FLAGS.contains(&key.as_str()) {
                let v = inline
                    .or_else(|| it.next().cloned())
                    .ok_or_else(|| format!("{key} needs a value"))?;
                flags.push((key, Some(v)));
            } else if matches!(key.as_str(), "--json" | "--all" | "--later" | "--wait") {
                flags.push((key, None));
            } else {
                return Err(format!("unknown option {key}"));
            }
        } else {
            words.push(a.clone());
        }
    }
    Ok(Args { words, flags })
}

impl Args {
    fn has(&self, flag: &str) -> bool {
        self.flags.iter().any(|(k, _)| k == flag)
    }
    fn value(&self, flag: &str) -> Option<String> {
        self.flags
            .iter()
            .rev()
            .find(|(k, _)| k == flag)
            .and_then(|(_, v)| v.clone())
    }
}

/// Runs `args` (the command and what follows it). Returns the exit code.
pub fn run(args: &[String]) -> i32 {
    let Some((command, rest)) = args.split_first() else {
        println!("{USAGE}");
        return 0;
    };
    let a = match parse(rest) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("error: {e}\n\n{USAGE}");
            return 2;
        }
    };
    let request = match request_for(command, &a) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("error: {e}\n\n{USAGE}");
            return 2;
        }
    };
    let client = control::client();
    if command == "wait" {
        return wait_all(&client, &a.words, &a);
    }
    match control::call(&client, request) {
        Ok(reply) => {
            if command == "add" && a.has("--wait") {
                let ids: Vec<String> = reply["added"]
                    .as_array()
                    .map(|v| {
                        v.iter()
                            .filter_map(|d| d["id"].as_str().map(String::from))
                            .collect()
                    })
                    .unwrap_or_default();
                if !a.has("--json") {
                    print_reply(command, &reply);
                }
                return wait_all(&client, &ids, &a);
            }
            if a.has("--json") {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&reply).unwrap_or_default()
                );
            } else {
                print_reply(command, &reply);
            }
            0
        }
        Err(e) => {
            eprintln!("Prism: {e}");
            1
        }
    }
}

/// A `.torrent` file's full path (Prism runs in another folder); anything else as it is.
fn full_torrent_path(word: &str) -> String {
    let link = word.contains("://") || word.to_ascii_lowercase().starts_with("magnet:");
    if link || !word.to_ascii_lowercase().ends_with(".torrent") {
        return word.to_string();
    }
    match std::path::absolute(word) {
        Ok(p) => p.to_string_lossy().into_owned(),
        Err(_) => word.to_string(),
    }
}

/// The request for `command`, checked before Prism is asked anything.
fn request_for(command: &str, a: &Args) -> Result<Value, String> {
    let ids = || -> Result<Value, String> {
        if a.words.is_empty() {
            return Err(format!("{command} needs the downloads' ids (see `list`)"));
        }
        Ok(json!(a.words))
    };
    Ok(match command {
        "add" => {
            if a.words.is_empty() {
                return Err("add needs at least one link".into());
            }
            let links: Vec<String> = a.words.iter().map(|w| full_torrent_path(w)).collect();
            let mut r = json!({"type": "add", "urls": links});
            if let Some(f) = a.value("--folder") {
                let path = std::path::absolute(&f).map_err(|e| format!("{f}: {e}"))?;
                r["folder"] = json!(path);
            }
            if let Some(n) = a.value("--name") {
                r["fileName"] = json!(n);
            }
            if a.has("--later") {
                r["start"] = json!("later");
            }
            if let Some(q) = a.value("--queue") {
                r["queue"] = json!(q);
            }
            if let Some(q) = a.value("--quality") {
                r["quality"] = json!(q);
            }
            r
        }
        "list" => {
            let mut r = json!({"type": "list"});
            if let Some(s) = a.value("--status") {
                r["status"] = json!(s);
            }
            if let Some(s) = a.value("--search") {
                r["search"] = json!(s);
            }
            if let Some(n) = a.value("--limit") {
                r["limit"] = json!(n.parse::<u64>().map_err(|_| "--limit is a number")?);
            }
            r
        }
        "get" => json!({"type": "get", "id": a.words.first().ok_or("get needs a download's id")?}),
        "wait" => {
            ids()?;
            json!({"type": "wait"})
        }
        "pause" | "resume" => {
            if a.has("--all") {
                json!({"type": command, "all": true})
            } else {
                json!({"type": command, "ids": ids()?})
            }
        }
        "remove" => json!({"type": "remove", "ids": ids()?}),
        "stats" => json!({"type": "stats"}),
        "limit" => {
            let text = a
                .words
                .first()
                .ok_or("limit needs a rate, like 2M, or off")?;
            let bps = parse_rate(text)
                .ok_or_else(|| format!("not a rate: {text} (try 2M, 500K or off)"))?;
            json!({"type": "limit", "bytesPerSecond": bps})
        }
        "queues" => json!({"type": "queues"}),
        "queue" => match a.words.as_slice() {
            [action, queue] if action == "start" || action == "stop" => {
                json!({"type": "queue", "action": action, "queue": queue})
            }
            _ => return Err("queue start <queue> or queue stop <queue>".into()),
        },
        "open" => json!({"type": "show"}),
        other => return Err(format!("unknown command {other}")),
    })
}

/// Waits for each download; exit code 0 when all of them finished.
fn wait_all(client: &crate::ipc::AppClient, ids: &[String], a: &Args) -> i32 {
    let timeout = a
        .value("--timeout")
        .and_then(|t| t.parse::<u64>().ok())
        .map_or(Duration::from_secs(24 * 3600), Duration::from_secs);
    let mut code = 0;
    for id in ids {
        match control::wait(client, id, timeout) {
            Ok(r) => {
                if a.has("--json") {
                    println!("{}", serde_json::to_string_pretty(&r).unwrap_or_default());
                } else {
                    let d = &r["download"];
                    let status = d["status"].as_str().unwrap_or("?");
                    match status {
                        "completed" => println!("Finished: {}", d["path"].as_str().unwrap_or("")),
                        _ if r["timedOut"] == true => println!("Still {status}: {}", name(d)),
                        "failed" => println!(
                            "Failed: {} ({})",
                            name(d),
                            d["error"].as_str().unwrap_or("")
                        ),
                        _ => println!("Stopped ({status}): {}", name(d)),
                    }
                }
                if r["finished"] != true {
                    code = 1;
                }
            }
            Err(e) => {
                eprintln!("Prism: {e}");
                code = 1;
            }
        }
    }
    code
}

fn name(d: &Value) -> &str {
    d["fileName"].as_str().unwrap_or("")
}

fn progress(d: &Value) -> String {
    let size = d["size"].as_f64();
    let pct = d["percent"]
        .as_f64()
        .map(|p| format!("{p:>5.1} %"))
        .unwrap_or_else(|| "    – ".into());
    let size = size.map(human_bytes).unwrap_or_else(|| "?".into());
    format!("{pct}  {size:>9}")
}

fn print_reply(command: &str, r: &Value) {
    let empty = Vec::new();
    match command {
        "add" => {
            for d in r["added"].as_array().unwrap_or(&empty) {
                println!(
                    "Added {}  ({})  id {}",
                    name(d),
                    d["status"].as_str().unwrap_or(""),
                    d["id"].as_str().unwrap_or("")
                );
            }
        }
        "list" => {
            let list = r["downloads"].as_array().unwrap_or(&empty);
            for d in list {
                println!(
                    "{}  {:<11}  {}  {}",
                    d["id"].as_str().unwrap_or(""),
                    d["status"].as_str().unwrap_or(""),
                    progress(d),
                    name(d)
                );
            }
            let total = r["total"].as_u64().unwrap_or(0);
            if total as usize > list.len() {
                println!("({} of {total}; --limit shows more)", list.len());
            } else if total == 0 {
                println!("No downloads.");
            }
        }
        "get" => {
            let d = &r["download"];
            println!("{}", name(d));
            for (label, key) in [
                ("Status", "status"),
                ("Address", "url"),
                ("File", "path"),
                ("Queue", "queue"),
                ("Error", "error"),
                ("Id", "id"),
            ] {
                if let Some(v) = d[key].as_str().filter(|v| !v.is_empty()) {
                    println!("  {label:<9}{v}");
                }
            }
            println!("  {:<9}{}", "Progress", progress(d).trim());
            if let Some(s) = d["speed"].as_f64().filter(|s| *s > 0.0) {
                println!("  {:<9}{}/s", "Speed", human_bytes(s));
            }
        }
        "pause" => println!("Paused {} download(s).", r["count"]),
        "resume" => println!("Started {} download(s).", r["count"]),
        "remove" => println!("Took {} download(s) off the list.", r["count"]),
        "stats" => {
            let s = &r["statistics"];
            let total = &s["total"];
            println!(
                "All time: {}, {}",
                files(&total["files"]),
                human_bytes(total["bytes"].as_f64().unwrap_or(0.0))
            );
            for (title, key) in [("Top sites", "hosts"), ("By category", "categories")] {
                let rows = s[key].as_array().unwrap_or(&empty);
                if rows.is_empty() {
                    continue;
                }
                println!("{title}:");
                for row in rows {
                    let label = row["key"]
                        .as_str()
                        .filter(|k| !k.is_empty())
                        .unwrap_or("(other)");
                    println!(
                        "  {label:<28}{:>10}  {}",
                        human_bytes(row["bytes"].as_f64().unwrap_or(0.0)),
                        files(&row["files"])
                    );
                }
            }
        }
        "limit" => {
            if r["enabled"] == true {
                println!(
                    "Speed limit: {}/s",
                    human_bytes(r["bytesPerSecond"].as_f64().unwrap_or(0.0))
                );
            } else {
                println!("No speed limit.");
            }
        }
        "queues" => {
            for q in r["queues"].as_array().unwrap_or(&empty) {
                println!(
                    "{:<24}{:<9}{} waiting  (id {})",
                    q["name"].as_str().unwrap_or(""),
                    if q["running"] == true {
                        "running"
                    } else {
                        "stopped"
                    },
                    q["waiting"],
                    q["id"].as_str().unwrap_or("")
                );
            }
        }
        "queue" => println!("Done: {}", r["queue"].as_str().unwrap_or("")),
        "open" => {}
        _ => println!("{}", serde_json::to_string_pretty(r).unwrap_or_default()),
    }
}

/// "1 file", "3 files".
fn files(n: &Value) -> String {
    let n = n.as_u64().unwrap_or(0);
    format!("{n} {}", if n == 1 { "file" } else { "files" })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(args: &[&str]) -> Result<Value, String> {
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let a = parse(&args[1..])?;
        request_for(&args[0], &a)
    }

    #[test]
    fn a_torrent_file_is_sent_by_its_full_path() {
        let here = std::env::current_dir().unwrap().join("x.Torrent");
        assert_eq!(full_torrent_path("x.Torrent"), here.to_string_lossy());
        for same in [
            "https://a/x.torrent",
            "magnet:?xt=urn:btih:00&dn=x.torrent",
            "x.zip",
        ] {
            assert_eq!(full_torrent_path(same), same);
        }
    }

    #[test]
    fn commands_become_requests() {
        let r = req(&[
            "add",
            "https://a/x.zip",
            "https://a/y.zip",
            "--later",
            "--quality=720",
        ])
        .unwrap();
        assert_eq!(
            r,
            json!({"type": "add", "urls": ["https://a/x.zip", "https://a/y.zip"], "start": "later", "quality": "720"})
        );
        let r = req(&["list", "--status", "failed", "--limit", "5"]).unwrap();
        assert_eq!(r, json!({"type": "list", "status": "failed", "limit": 5}));
        assert_eq!(
            req(&["pause", "--all"]).unwrap(),
            json!({"type": "pause", "all": true})
        );
        assert_eq!(
            req(&["remove", "a", "b"]).unwrap(),
            json!({"type": "remove", "ids": ["a", "b"]})
        );
        assert_eq!(
            req(&["limit", "2M"]).unwrap()["bytesPerSecond"],
            2 * 1024 * 1024
        );
        assert_eq!(
            req(&["queue", "stop", "Main queue"]).unwrap(),
            json!({"type": "queue", "action": "stop", "queue": "Main queue"})
        );
        assert_eq!(req(&["open"]).unwrap(), json!({"type": "show"}));
        let folder = req(&["add", "https://a/x", "--folder", "rel"]).unwrap();
        assert!(std::path::Path::new(folder["folder"].as_str().unwrap()).is_absolute());
        for bad in [
            &["add"][..],
            &["remove"],
            &["limit", "fast"],
            &["queue", "go", "x"],
            &["list", "--limit", "x"],
            &["fly"],
            &["list", "--colour"],
        ] {
            assert!(req(bad).is_err(), "{bad:?}");
        }
    }
}
