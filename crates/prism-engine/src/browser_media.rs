//! One-shot, bounded browser media streams. No socket is opened for the reserved URL.
use base64::{Engine as _, engine::general_purpose::STANDARD};
use bytes::Bytes;
use reqwest::ResponseBuilderExt;
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::mpsc;
use url::Url;

const HOST: &str = "browser-media.invalid";
type Chunk = Option<Bytes>;
struct Session {
    tx: mpsc::Sender<Chunk>,
    rx: Option<mpsc::Receiver<Chunk>>,
    touched: Instant,
    size: Option<u64>,
    offset: u64,
    busy: bool,
    mime: String,
}
static SESSIONS: LazyLock<Mutex<HashMap<String, Session>>> = LazyLock::new(Default::default);
fn sessions() -> std::sync::MutexGuard<'static, HashMap<String, Session>> {
    let mut map = SESSIONS.lock().unwrap();
    map.retain(|_, s| !s.tx.is_closed() && s.touched.elapsed() < Duration::from_secs(180));
    map
}
/// Reserve an in-memory stream for one confirmed download.
pub fn start(mime: &str, size: Option<u64>) -> Option<String> {
    let mut map = sessions();
    if map.len() >= 16 || size == Some(0) {
        return None;
    }
    let id = uuid::Uuid::new_v4().to_string();
    let (tx, rx) = mpsc::channel(3);
    map.insert(
        id.clone(),
        Session {
            tx,
            rx: Some(rx),
            touched: Instant::now(),
            size,
            offset: 0,
            busy: false,
            mime: mime.into(),
        },
    );
    Some(id)
}
/// The URL only identifies the local job. The original signed link stays in the browser.
pub fn address(id: &str, ext: &str) -> String {
    format!("https://{HOST}/{id}/media.{ext}")
}
/// Release a pending transfer or signal unexpected EOF to its reader.
pub fn cancel(id: &str) {
    sessions().remove(id);
}
/// Discard a dismissed dialog.
pub fn dismiss(url: &str) {
    if let Some(id) = url
        .strip_prefix("https://browser-media.invalid/")
        .and_then(|s| s.split('/').next())
    {
        cancel(id)
    }
}
/// Whether Prism has opened the stream.
pub fn ready(id: &str) -> Option<bool> {
    Some(sessions().get(id)?.rx.is_none())
}
/// Accept one ordered block. A missing block is an explicit end marker.
pub async fn push(id: &str, offset: u64, data: Option<&str>) -> Option<()> {
    let chunk = match data {
        Some(s) if !s.is_empty() && s.len() <= 350_000 => {
            Some(Bytes::from(STANDARD.decode(s).ok()?))
        }
        Some(_) => return None,
        None => None,
    };
    let end = offset.checked_add(chunk.as_ref().map_or(0, |b| b.len() as u64))?;
    let tx = {
        let mut map = sessions();
        let s = map.get_mut(id)?;
        if s.busy
            || s.rx.is_some()
            || offset != s.offset
            || s.size.is_some_and(|n| end > n)
            || (chunk.is_none() && (end == 0 || s.size.is_some_and(|n| end != n)))
        {
            return None;
        }
        s.busy = true;
        s.tx.clone()
    };
    let sent = tokio::time::timeout(Duration::from_secs(12), tx.send(chunk)).await;
    let mut map = SESSIONS.lock().unwrap();
    if !matches!(sent, Ok(Ok(()))) {
        map.remove(id);
        return None;
    }
    if data.is_none() {
        map.remove(id);
    } else if let Some(s) = map.get_mut(id) {
        s.offset = end;
        s.busy = false;
        s.touched = Instant::now();
    }
    Some(())
}
pub(crate) fn matches(url: &Url) -> bool {
    url.host_str() == Some(HOST)
}
pub(crate) fn response(url: &Url) -> Option<reqwest::Response> {
    let id = url.path_segments()?.next()?;
    let (rx, mime, size) = {
        let mut map = sessions();
        let s = map.get_mut(id)?;
        s.touched = Instant::now();
        (s.rx.take()?, s.mime.clone(), s.size)
    };
    let stream = futures_util::stream::unfold(Some(rx), |state| async move {
        let mut rx = state?;
        match tokio::time::timeout(Duration::from_secs(90), rx.recv()).await {
            Ok(Some(Some(bytes))) => Some((Ok(bytes), Some(rx))),
            Ok(Some(None)) => None,
            _ => Some((
                Err(std::io::Error::other(
                    "Browser transfer interrupted. Retry from the extension popup.",
                )),
                None,
            )),
        }
    });
    let mut builder = http::Response::builder()
        .url(url.clone())
        .header("content-type", mime);
    if let Some(n) = size {
        builder = builder.header("content-length", n);
    }
    Some(
        builder
            .body(reqwest::Body::wrap_stream(stream))
            .ok()?
            .into(),
    )
}
