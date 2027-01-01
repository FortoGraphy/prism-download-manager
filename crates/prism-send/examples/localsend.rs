//! A stand-in for the LocalSend app, to try Prism Send with. See the README of this crate.
//!
//! ```text
//! cargo run -p prism-send --example localsend -- [port] [folder] [name] [options]
//!   --http              encryption turned off
//!   --certificate       shows its certificate when it sends, like newer versions
//!   --control <port>    also takes commands by HTTP on this port
//! ```

#[path = "common/control.rs"]
mod control;
#[path = "common/localsend.rs"]
mod localsend;

use localsend::{Answer, LocalSend, Options};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::time::Duration;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let mut o = Options {
        alias: "LocalSend stand-in".into(),
        port: 53392,
        folder: "localsend-received".into(),
        https: true,
        shows_certificate: false,
    };
    let (mut control_port, mut place) = (0, 0);
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match (a.as_str(), place) {
            ("--http", _) => o.https = false,
            ("--certificate", _) => o.shows_certificate = true,
            ("--control", _) => control_port = args.next().unwrap_or_default().parse()?,
            (_, 0) => (o.port, place) = (a.parse()?, 1),
            (_, 1) => (o.folder, place) = (a.into(), 2),
            _ => o.alias = a,
        }
    }
    let log = control::Log::default();
    let folder = o.folder.clone();
    let say = log.clone();
    let app = LocalSend::start(o, move |e| say.say(e)).await?;
    log.say(json!({ "type": "started", "payload": {
        "port": app.port(), "fingerprint": app.fingerprint(), "control": control_port,
    }}));
    let run = move |line: String| -> std::pin::Pin<Box<dyn Future<Output = _> + Send>> {
        let (app, folder) = (app.clone(), folder.clone());
        Box::pin(async move { command(&app, &folder, &line).await })
    };
    control::run(log, control_port, std::sync::Arc::new(run)).await
}

async fn command(app: &LocalSend, folder: &std::path::Path, line: &str) -> Result<Value, String> {
    let words: Vec<&str> = line.split_whitespace().collect();
    let rest = |n: usize| -> &str {
        // Everything after the first n words, with its spaces.
        words[..n]
            .iter()
            .fold(line.trim_start(), |l, w| l[w.len()..].trim_start())
    };
    let seconds = |s: Option<&&str>| -> Result<Duration, String> {
        s.map_or(Ok(Duration::ZERO), |s| {
            let s = s.parse::<f64>().map_err(|_| "seconds?")?;
            Duration::try_from_secs_f64(s).map_err(|e| e.to_string())
        })
    };
    match words.as_slice() {
        ["send", to, _, ..] => app.send(to, &[PathBuf::from(rest(2))], None).await,
        ["send-pin", pin, to, _, ..] => app.send(to, &[PathBuf::from(rest(3))], Some(pin)).await,
        ["text", to, _, ..] => app.text(to, rest(2), None).await,
        ["make", to, count, size] => {
            let count = count.parse().map_err(|_| "how many?")?;
            let size = control::size(size).ok_or("how big?")?;
            let dir = folder.join(".localsend").join("to send");
            let made = tokio::task::spawn_blocking(move || control::make_files(&dir, count, size));
            let what = made.await.unwrap().map_err(|e| e.to_string())?;
            app.send(to, &[what], None).await
        }
        ["answer", how, after @ ..] => {
            let how = match *how {
                "yes" => Answer::Yes,
                "no" => Answer::No,
                "some" => Answer::Some,
                "never" => Answer::Never,
                _ => return Err("yes, no, some or never?".into()),
            };
            app.answer(how, seconds(after.first())?);
            Ok(json!(true))
        }
        ["pin", pin] => {
            app.pin((*pin != "off").then(|| pin.to_string()));
            Ok(json!(true))
        }
        ["files"] => {
            let folder = folder.to_path_buf();
            let list = tokio::task::spawn_blocking(move || control::list_files(&folder));
            list.await.map_err(|e| e.to_string())
        }
        _ => Err("unknown command".into()),
    }
}
