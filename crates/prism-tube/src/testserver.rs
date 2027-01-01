//! A server that plays YouTube in tests.

use crate::client::{Client, ClientConfig};
use parking_lot::Mutex;
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

pub(crate) enum Answer {
    Json(Value),
    Text(String),
    Status(u16),
    /// The connection stays open and nothing comes.
    Silence,
}

/// What was asked for: the address without `https://`, and the body.
pub(crate) type Asked = Arc<Mutex<Vec<(String, Value)>>>;

pub(crate) async fn client(
    language: &str,
    wait: Duration,
    answer: impl Fn(&str, &Value) -> Answer + Send + Sync + 'static,
) -> (Client, Asked) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = format!("http://{}", listener.local_addr().unwrap());
    let asked = Asked::default();
    let (log, answer) = (asked.clone(), Arc::new(answer));
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let (log, answer) = (log.clone(), answer.clone());
            tokio::spawn(async move { serve(socket, log, &*answer).await });
        }
    });
    let http = crate::http_builder().no_proxy().build().unwrap();
    let config = ClientConfig {
        language: language.into(),
        region: "CZ".into(),
    };
    let mut client = Client::new(http, config);
    client.stand_in = Some((server, wait));
    (client, asked)
}

/// Answers on one connection until the client closes it, like YouTube does. A new one for each
/// question used up all ports of the computer when the tests ran several times in a row.
async fn serve(
    mut socket: TcpStream,
    log: Asked,
    answer: &(dyn Fn(&str, &Value) -> Answer + Sync),
) {
    let mut data = Vec::new();
    while let Some((path, body)) = question(&mut socket, &mut data).await {
        log.lock().push((path.clone(), body.clone()));
        let (status, body) = match answer(&path, &body) {
            Answer::Json(v) => (200, v.to_string()),
            Answer::Text(t) => (200, t),
            Answer::Status(status) => (status, String::new()),
            Answer::Silence => return tokio::time::sleep(Duration::from_secs(60)).await,
        };
        let answer = format!(
            "HTTP/1.1 {status} X\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        if socket.write_all(answer.as_bytes()).await.is_err() {
            return;
        }
    }
}

/// The address and the body. What came behind them stays in `data`.
async fn question(socket: &mut TcpStream, data: &mut Vec<u8>) -> Option<(String, Value)> {
    let head = loop {
        if let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            break end + 4;
        }
        more(socket, data).await?;
    };
    let text = String::from_utf8_lossy(&data[..head]).into_owned();
    let length: usize = text
        .lines()
        .find_map(|l| {
            l.to_lowercase()
                .strip_prefix("content-length:")?
                .trim()
                .parse()
                .ok()
        })
        .unwrap_or(0);
    while data.len() < head + length {
        more(socket, data).await?;
    }
    let path = text.split(' ').nth(1).unwrap_or_default();
    let body = serde_json::from_slice(&data[head..head + length]).unwrap_or(Value::Null);
    data.drain(..head + length);
    Some((path.trim_start_matches('/').to_string(), body))
}

async fn more(socket: &mut TcpStream, data: &mut Vec<u8>) -> Option<()> {
    let mut part = [0u8; 4096];
    let n = socket.read(&mut part).await.ok().filter(|n| *n > 0)?;
    data.extend_from_slice(&part[..n]);
    Some(())
}
