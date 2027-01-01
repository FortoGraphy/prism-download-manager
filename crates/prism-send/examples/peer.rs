//! Another Prism to try Prism Send with: it listens on 127.0.0.1 only, sends, receives, refuses,
//! asks for a PIN and breaks off when told to. See the README of this crate.
//!
//! ```text
//! cargo run -p prism-send --example peer -- [port] [folder] [name] [options]
//!   --pin <digits>      asks senders for it
//!   --control <port>    also takes commands by HTTP on this port
//! ```
//!
//! Every event is one JSON line; the commands are in [`command`].

#[path = "common/cable.rs"]
mod cable;
#[path = "common/control.rs"]
mod control;

use cable::{Net, Network};
use parking_lot::Mutex;
use prism_send::{SendConfig, SendEvent, SendItem, SendService};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq)]
enum Answer {
    Yes,
    No,
    /// Waits for `accept` or `decline`.
    Ask,
}

struct Peer {
    service: SendService,
    config: Mutex<SendConfig>,
    answer: Mutex<(Answer, Duration)>,
    /// Everything this peer sends and receives goes through it.
    network: Network,
    /// The cables to other devices, by address.
    cables: Mutex<HashMap<SocketAddr, u16>>,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let (mut port, mut folder, mut alias) = (53390, "peer-received".into(), "Test Beam".into());
    let (mut pin, mut control_port, mut place) = (None, 0, 0);
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match (a.as_str(), place) {
            ("--pin", _) => pin = args.next(),
            ("--control", _) => control_port = args.next().unwrap_or_default().parse()?,
            (_, 0) => (port, place) = (a.parse()?, 1),
            (_, 1) => (folder, place) = (PathBuf::from(a), 2),
            _ => alias = a,
        }
    }
    let config = SendConfig {
        alias,
        port: 0,
        announced_port: Some(port),
        data_dir: folder.join(".peer"),
        folder,
        pin,
        fast: true,
        loopback: true,
        ..SendConfig::default()
    };
    let peer = Arc::new(Peer {
        service: SendService::new(),
        config: Mutex::new(config.clone()),
        answer: Mutex::new((Answer::Yes, Duration::ZERO)),
        network: Network::default(),
        cables: Mutex::default(),
    });
    let mut events = peer.service.events();
    let mut status = peer.service.start(config).await?;
    let inside = SocketAddr::from((Ipv4Addr::LOCALHOST, status.port));
    status.port = peer.network.cable(port, inside).await?;
    let log = control::Log::default();
    let mut started = json!({ "type": "started", "payload": status });
    started["payload"]["control"] = json!(control_port);
    log.say(started);

    let (p, l) = (peer.clone(), log.clone());
    tokio::spawn(async move {
        while let Some(e) = events.next().await {
            if let SendEvent::Request(r) = &e {
                let (answer, after) = *p.answer.lock();
                let (p, id) = (p.clone(), r.id.clone());
                tokio::spawn(async move {
                    tokio::time::sleep(after).await;
                    if answer != Answer::Ask {
                        p.service.respond(&id, answer == Answer::Yes, None);
                    }
                });
            }
            if let Ok(e) = serde_json::to_value(&e) {
                l.say(e);
            }
        }
    });
    let p = peer.clone();
    let run = move |line: String| -> std::pin::Pin<Box<dyn Future<Output = _> + Send>> {
        let p = p.clone();
        Box::pin(async move { command(&p, &line).await })
    };
    control::run(log, control_port, Arc::new(run)).await?;
    peer.service.stop().await;
    Ok(())
}

/// ```text
/// send 127.0.0.1:53400 C:\a file or folder     sends it
/// text 127.0.0.1:53400 Hello there             sends a text
/// make 127.0.0.1:53400 3000 2K                 makes test files (1 = one film) and sends them
/// give-pin 1234                                the PIN the other device asks for
/// answer yes|no|ask [seconds]                  what happens to requests, and after how long
/// accept | decline                             the waiting request (after "answer ask")
/// pin 1234|off                                 the PIN asked of others
/// cancel                                       everything that is on its way
/// net ok|cut|hang|half-open|lose-answers       see `Net` in common/cable.rs
/// net cut after 5M                             the same once so much more got through
/// net slow 500K | net fast                     the speed of each connection
/// files                                        what was received, with SHA-256
/// state                                        devices, transfers and the waiting request
/// quit | vanish                                ends, with or without telling anybody
/// ```
async fn command(p: &Arc<Peer>, line: &str) -> Result<Value, String> {
    let words: Vec<&str> = line.split_whitespace().collect();
    // What follows the address, with its spaces.
    let rest = || line.trim().splitn(3, ' ').nth(2).unwrap_or("").to_string();
    match words.as_slice() {
        ["send", to, _, ..] => p.send(to, SendItem::Path(rest().into())).await,
        ["text", to, _, ..] => p.send(to, SendItem::Text(rest())).await,
        ["make", to, count, size] => {
            let count = count.parse().map_err(|_| "how many?")?;
            let size = control::size(size).ok_or("how big?")?;
            let dir = p.config.lock().data_dir.join("to send");
            let made = tokio::task::spawn_blocking(move || control::make_files(&dir, count, size));
            let what = made.await.map_err(|e| e.to_string())?;
            let what = what.map_err(|e| e.to_string())?;
            p.send(to, SendItem::Path(what)).await
        }
        ["give-pin", pin] => {
            for t in p.service.transfers() {
                p.service.provide_pin(&t.id, Some(pin.to_string()));
            }
            Ok(json!(true))
        }
        ["answer", how, after @ ..] => {
            let how = match *how {
                "yes" => Answer::Yes,
                "no" => Answer::No,
                "ask" => Answer::Ask,
                _ => return Err("yes, no or ask?".into()),
            };
            let after = after.first().map_or(Ok(0.0), |s| s.parse::<f64>());
            let after = after.map_err(|_| "seconds?")?;
            let after = Duration::try_from_secs_f64(after).map_err(|e| e.to_string())?;
            *p.answer.lock() = (how, after);
            Ok(json!(true))
        }
        ["accept" | "decline"] => {
            let r = p.service.pending_request().ok_or("nobody asks")?;
            p.service.respond(&r.id, words[0] == "accept", None);
            Ok(json!(true))
        }
        ["pin", pin] => {
            let mut c = p.config.lock();
            c.pin = (*pin != "off").then(|| pin.to_string());
            p.service.set_config(c.clone());
            Ok(json!(true))
        }
        ["cancel"] => {
            for t in p.service.transfers() {
                p.service.cancel(&t.id).await;
            }
            Ok(json!(true))
        }
        ["net", "slow", rate] => {
            p.network.slow(control::size(rate).ok_or("how fast?")?);
            Ok(json!(true))
        }
        ["net", "fast"] => {
            p.network.slow(0);
            Ok(json!(true))
        }
        ["net", net] => {
            p.network.set(Net::parse(net).ok_or("unknown state")?);
            Ok(json!(true))
        }
        ["net", net, "after", bytes] => {
            let net = Net::parse(net).ok_or("unknown state")?;
            let bytes = control::size(bytes).ok_or("how much?")?;
            p.network.set_after(bytes, net);
            Ok(json!(true))
        }
        ["files"] => {
            let folder = p.config.lock().folder.clone();
            let list = tokio::task::spawn_blocking(move || control::list_files(&folder));
            list.await.map_err(|e| e.to_string())
        }
        ["state"] => Ok(json!({
            "status": p.service.status(),
            "devices": p.service.devices(),
            "transfers": p.service.transfers(),
            "request": p.service.pending_request(),
        })),
        ["vanish"] => std::process::exit(0),
        _ => Err("unknown command".into()),
    }
}

impl Peer {
    async fn send(&self, to: &str, item: SendItem) -> Result<Value, String> {
        let to = match to.parse::<SocketAddr>() {
            Ok(a) => a,
            Err(_) => SocketAddr::new(
                to.parse().map_err(|_| "badAddress")?,
                prism_send::proto::DEFAULT_PORT,
            ),
        };
        let known = self.cables.lock().get(&to).copied();
        let port = match known {
            Some(port) => port,
            None => {
                let port = self.network.cable(0, to).await.map_err(|e| e.to_string())?;
                self.cables.lock().insert(to, port);
                port
            }
        };
        let device = self
            .service
            .add_device(&format!("127.0.0.1:{port}"))
            .await?;
        let ids = self.service.send(&[device.id], vec![item])?;
        Ok(json!({ "type": "sending", "payload": ids.join(",") }))
    }
}
