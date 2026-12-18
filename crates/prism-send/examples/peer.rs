//! A second Prism Send device for tests: listens on 127.0.0.1 only, accepts whatever comes, and
//! prints every event as one JSON line. Lines typed on stdin send to a device by address:
//!
//! ```text
//! cargo run -p prism-send --example peer -- <port> <folder> [alias]
//! send 127.0.0.1:53390 C:\path\to\file-or-folder
//! text 127.0.0.1:53390 Hello there
//! quit
//! ```

use prism_send::{SendConfig, SendEvent, SendItem, SendService};
use std::io::BufRead;
use std::path::PathBuf;
use std::sync::Arc;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let port: u16 = args.next().unwrap_or_else(|| "53390".into()).parse()?;
    let folder = PathBuf::from(args.next().unwrap_or_else(|| "peer-received".into()));
    let alias = args.next().unwrap_or_else(|| "Test Beam".into());
    let service = Arc::new(SendService::new());
    let mut events = service.subscribe();
    let status = service
        .start(SendConfig {
            alias,
            port,
            data_dir: folder.join(".peer"),
            folder: folder.clone(),
            fast: true,
            loopback: true,
            ..SendConfig::default()
        })
        .await?;
    println!(
        "{}",
        serde_json::json!({ "type": "started", "payload": status })
    );

    let answer = service.clone();
    tokio::spawn(async move {
        while let Ok(e) = events.recv().await {
            if let SendEvent::Request(r) = &e {
                answer.respond(&r.id, true, None);
            }
            if let Ok(line) = serde_json::to_string(&e) {
                println!("{line}");
            }
        }
    });

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    while let Some(line) = rx.recv().await {
        let mut parts = line.trim().splitn(3, ' ');
        match (parts.next(), parts.next(), parts.next()) {
            (Some("quit"), _, _) => break,
            (Some(cmd @ ("send" | "text")), Some(address), Some(what)) => {
                let result = match service.add_device(address).await {
                    Ok(device) => {
                        let item = if cmd == "send" {
                            SendItem::Path(PathBuf::from(what))
                        } else {
                            SendItem::Text(what.to_string())
                        };
                        service
                            .send(&[device.id], vec![item])
                            .map(|ids| ids.join(","))
                    }
                    Err(e) => Err(e),
                };
                println!(
                    "{}",
                    match result {
                        Ok(ids) => serde_json::json!({ "type": "sending", "payload": ids }),
                        Err(e) => serde_json::json!({ "type": "error", "payload": e }),
                    }
                );
            }
            _ => println!(
                "{}",
                serde_json::json!({ "type": "error", "payload": "unknown command" })
            ),
        }
    }
    service.stop().await;
    Ok(())
}
