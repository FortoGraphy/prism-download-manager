//! The HTTP side: the interface's files, its commands, the core's events and finished files.
//!
//! | Route | |
//! |---|---|
//! | `GET /` and the interface's files | from the built interface (`app/dist`) |
//! | `POST /api/invoke/<command>` | a command with its arguments as a JSON object (see `commands.rs`) |
//! | `GET /api/events` | the core's events, as server-sent events (`data: <CoreEvent JSON>`) |
//! | `GET /api/items/<id>/file` | a finished download's file (ranges, for video players) |
//! | `GET /api/file?path=` | a file in one of the download folders (a Tools result) |
//! | `GET /api/health` | `{ok, version}`, without a password |
//!
//! Every request but the health check needs the password when one is set (HTTP Basic, so the
//! browser asks once and sends it with every request, the event stream included). Commands
//! must carry an `X-Prism-Request` header: a web page elsewhere can't add one to a request
//! here without the server's leave (CORS), so it can't send commands in the user's name.

use crate::commands::{self, CmdError};
use crate::config::{Config, Credentials};
use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use futures_util::StreamExt;
use prism_core::events::CoreEvent;
use prism_core::manager::Core;
use std::convert::Infallible;
use std::path::{Component, PathBuf};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio_util::sync::CancellationToken;

/// The header every command must carry (see the module docs).
pub const REQUEST_HEADER: &str = "x-prism-request";

/// The app's icon, for the browser tab.
const FAVICON: &[u8] = include_bytes!("../../../app/src-tauri/icons/128x128.png");

#[derive(Clone)]
pub struct AppState {
    pub core: Core,
    pub web: Option<Arc<WebRoot>>,
    auth: Option<Arc<Credentials>>,
    local_host_only: bool,
    shutdown: CancellationToken,
    started_ms: u64,
}

impl AppState {
    pub fn new(core: Core, cfg: &Config, shutdown: CancellationToken) -> Self {
        let web = cfg
            .web_dir
            .as_ref()
            .and_then(|dir| match WebRoot::open(dir.clone()) {
                Ok(w) => Some(Arc::new(w)),
                Err(e) => {
                    tracing::error!("could not read the interface in {}: {e}", dir.display());
                    None
                }
            });
        Self {
            core,
            web,
            auth: cfg.auth.clone().map(Arc::new),
            local_host_only: cfg.local_host_only(),
            shutdown,
            started_ms: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(1),
        }
    }
}

/// The built interface, with its `index.html` read once and marked as served by a server.
pub struct WebRoot {
    root: PathBuf,
    index: String,
}

impl WebRoot {
    pub fn open(root: PathBuf) -> std::io::Result<Self> {
        let html = std::fs::read_to_string(root.join("index.html"))?;
        Ok(Self {
            index: inject(&html),
            root,
        })
    }

    pub fn root(&self) -> &std::path::Path {
        &self.root
    }
}

/// Tells the interface it talks to a server (`app/src/lib/server.ts`), and gives the tab an icon.
fn inject(html: &str) -> String {
    let marker = format!(
        "<script>window.__PRISM_SERVER__={};</script><link rel=\"icon\" type=\"image/png\" href=\"/favicon.png\">",
        serde_json::json!({ "version": prism_core::APP_VERSION })
    );
    match html.find("<head>") {
        Some(i) => format!("{}{}{}", &html[..i + 6], marker, &html[i + 6..]),
        None => format!("{marker}{html}"),
    }
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route(
            "/api/health",
            get(|| async { axum::Json(commands::health()) }),
        )
        .route("/api/invoke/{cmd}", post(invoke))
        .route("/api/events", get(events))
        .route("/api/items/{id}/file", get(item_file))
        .route("/api/file", get(path_file))
        .fallback(static_file)
        .layer(middleware::from_fn_with_state(state.clone(), guard))
        .with_state(state)
}

fn text(status: StatusCode, msg: impl Into<String>) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        msg.into(),
    )
        .into_response()
}

// ----- who may ask -------------------------------------------------------------------------

async fn guard(State(s): State<AppState>, req: Request, next: Next) -> Response {
    let headers = req.headers();
    if s.local_host_only && !host_is_local(headers) {
        return text(
            StatusCode::FORBIDDEN,
            "Prism answers only to this computer's own address (set a password to let others in).",
        );
    }
    let health = req.uri().path() == "/api/health";
    if let Some(c) = &s.auth
        && !health
        && !authorized(headers, c)
    {
        let mut r = text(StatusCode::UNAUTHORIZED, "Prism needs its password.");
        r.headers_mut().insert(
            header::WWW_AUTHENTICATE,
            HeaderValue::from_static("Basic realm=\"Prism\", charset=\"UTF-8\""),
        );
        return r;
    }
    if req.method() == Method::POST && !headers.contains_key(REQUEST_HEADER) {
        return text(
            StatusCode::FORBIDDEN,
            "Not a request from Prism's interface.",
        );
    }
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    // The interface frames its own pages (its dialogs); nobody else may.
    h.insert(
        header::X_FRAME_OPTIONS,
        HeaderValue::from_static("SAMEORIGIN"),
    );
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    res
}

/// The request's `Host` is this computer (`localhost`, `127.x.x.x`, `[::1]`), with any port.
fn host_is_local(headers: &HeaderMap) -> bool {
    let Some(host) = headers.get(header::HOST).and_then(|h| h.to_str().ok()) else {
        return false;
    };
    let name = if let Some(rest) = host.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        host.rsplit_once(':').map_or(host, |(n, _)| n)
    };
    let name = name.to_ascii_lowercase();
    name == "localhost"
        || name.ends_with(".localhost")
        || name == "::1"
        || name
            .parse::<std::net::Ipv4Addr>()
            .is_ok_and(|ip| ip.is_loopback())
}

fn authorized(headers: &HeaderMap, c: &Credentials) -> bool {
    use base64::Engine;
    let Some(given) = headers
        .get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .and_then(|h| {
            let (scheme, rest) = h.trim().split_once(' ')?;
            scheme.eq_ignore_ascii_case("basic").then_some(rest.trim())
        })
        .and_then(|b64| base64::engine::general_purpose::STANDARD.decode(b64).ok())
    else {
        return false;
    };
    let expected = format!("{}:{}", c.user, c.password);
    constant_time_eq(&given, expected.as_bytes())
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

// ----- commands and events -----------------------------------------------------------------

async fn invoke(State(s): State<AppState>, Path(cmd): Path<String>, body: Bytes) -> Response {
    let args: serde_json::Value = if body.is_empty() {
        serde_json::Value::Object(Default::default())
    } else {
        match serde_json::from_slice(&body) {
            Ok(v) => v,
            Err(e) => return text(StatusCode::BAD_REQUEST, format!("not JSON: {e}")),
        }
    };
    match commands::run(&s.core, &cmd, args, s.started_ms).await {
        Ok(v) => axum::Json(v).into_response(),
        Err(CmdError::Unknown) => text(StatusCode::NOT_FOUND, format!("unknown command `{cmd}`")),
        // The interface shows the message (or reads it as a code), as the app's errors.
        Err(CmdError::Failed(msg)) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            axum::Json(serde_json::json!({ "error": msg })),
        )
            .into_response(),
    }
}

/// The core's events, each as one `data:` line of its JSON (as the app's windows get them).
async fn events(State(s): State<AppState>) -> Response {
    let rx = s.core.subscribe();
    let stream = futures_util::stream::unfold((rx, s.core.clone()), |(mut rx, core)| async move {
        let event = match rx.recv().await {
            Ok(e) => e,
            Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                // Missed events, perhaps a finished download (#41): the whole list again.
                tracing::debug!("a browser missed {n} events; sending it the list again");
                CoreEvent::ItemsAdded(core.bootstrap().items)
            }
            Err(tokio::sync::broadcast::error::RecvError::Closed) => return None,
        };
        let data = serde_json::to_string(&event).unwrap_or_default();
        Some((Ok::<_, Infallible>(Event::default().data(data)), (rx, core)))
    })
    // Ends when the server stops, or it would wait for the browsers to go.
    .take_until(s.shutdown.clone().cancelled_owned());
    (
        // Proxies (nginx) must pass the events on at once.
        [("x-accel-buffering", "no")],
        Sse::new(stream).keep_alive(KeepAlive::default()),
    )
        .into_response()
}

// ----- files ---------------------------------------------------------------------------------

async fn item_file(
    State(s): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let Some(item) = s.core.item(&id) else {
        return text(StatusCode::NOT_FOUND, "No such download.");
    };
    serve_file(item.path(), &headers, true).await
}

#[derive(serde::Deserialize)]
struct PathQuery {
    path: PathBuf,
}

/// A file in one of the download folders (the default one, a category's or a download's).
async fn path_file(
    State(s): State<AppState>,
    Query(q): Query<PathQuery>,
    headers: HeaderMap,
) -> Response {
    let core = s.core.clone();
    let path = q.path.clone();
    let allowed = tokio::task::spawn_blocking(move || in_download_folders(&core, &path))
        .await
        .unwrap_or(false);
    if !allowed {
        return text(StatusCode::FORBIDDEN, "Only files in the download folders.");
    }
    serve_file(q.path, &headers, true).await
}

fn in_download_folders(core: &Core, path: &std::path::Path) -> bool {
    let Ok(file) = path.canonicalize() else {
        return false;
    };
    let boot = core.bootstrap();
    let mut roots: Vec<PathBuf> = vec![boot.settings.downloads.default_dir.clone()];
    roots.extend(boot.categories.iter().filter_map(|c| c.save_dir.clone()));
    roots.extend(boot.items.iter().map(|i| i.save_dir.clone()));
    roots.sort();
    roots.dedup();
    roots
        .iter()
        .filter_map(|r| r.canonicalize().ok())
        .any(|root| file.starts_with(root))
}

/// Media and documents a browser shows itself open in the tab; anything else is saved. Either
/// way the file is sandboxed: a downloaded web page can't act as the interface.
fn shows_inline(mime: &str) -> bool {
    (mime.starts_with("video/") || mime.starts_with("audio/") || mime.starts_with("image/"))
        && mime != "image/svg+xml"
        || mime == "application/pdf"
        || mime == "text/plain"
}

async fn serve_file(path: PathBuf, headers: &HeaderMap, download: bool) -> Response {
    let meta = match tokio::fs::metadata(&path).await {
        Ok(m) => m,
        Err(_) => return text(StatusCode::NOT_FOUND, "The file isn’t there any more."),
    };
    if meta.is_dir() {
        return text(StatusCode::BAD_REQUEST, "That’s a folder, not a file.");
    }
    let len = meta.len();
    let mime = mime_guess::from_path(&path)
        .first_or_octet_stream()
        .essence_str()
        .to_string();
    let range = match headers.get(header::RANGE).and_then(|r| r.to_str().ok()) {
        Some(r) => match parse_range(r, len) {
            Some(range) => Some(range),
            None => {
                return (
                    StatusCode::RANGE_NOT_SATISFIABLE,
                    [(header::CONTENT_RANGE, format!("bytes */{len}"))],
                )
                    .into_response();
            }
        },
        None => None,
    };
    let mut file = match tokio::fs::File::open(&path).await {
        Ok(f) => f,
        Err(e) => {
            return text(
                StatusCode::FORBIDDEN,
                format!("Could not read the file: {e}"),
            );
        }
    };
    let (start, end) = range.unwrap_or((0, len.saturating_sub(1)));
    let count = if len == 0 { 0 } else { end - start + 1 };
    if start > 0 && file.seek(std::io::SeekFrom::Start(start)).await.is_err() {
        return text(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not read the file.",
        );
    }
    let body = Body::from_stream(tokio_util::io::ReaderStream::with_capacity(
        file.take(count),
        256 * 1024,
    ));
    let mut res = Response::new(body);
    if range.is_some() {
        *res.status_mut() = StatusCode::PARTIAL_CONTENT;
        res.headers_mut().insert(
            header::CONTENT_RANGE,
            header_value(&format!("bytes {start}-{end}/{len}")),
        );
    }
    let h = res.headers_mut();
    h.insert(header::CONTENT_TYPE, header_value(&mime));
    h.insert(header::CONTENT_LENGTH, header_value(&count.to_string()));
    h.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("sandbox"),
    );
    if download {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "download".into());
        let kind = if shows_inline(&mime) {
            "inline"
        } else {
            "attachment"
        };
        h.insert(
            header::CONTENT_DISPOSITION,
            header_value(&disposition(kind, &name)),
        );
    }
    res
}

fn header_value(s: &str) -> HeaderValue {
    HeaderValue::from_str(s).unwrap_or_else(|_| HeaderValue::from_static(""))
}

/// `inline; filename="..."; filename*=UTF-8''...` (RFC 6266), for any file name.
fn disposition(kind: &str, name: &str) -> String {
    use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
    const KEEP: &AsciiSet = &NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'.')
        .remove(b'_')
        .remove(b'~');
    let ascii: String = name
        .chars()
        .map(|c| {
            if c.is_ascii() && !c.is_ascii_control() && c != '"' && c != '\\' {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!(
        "{kind}; filename=\"{ascii}\"; filename*=UTF-8''{}",
        utf8_percent_encode(name, KEEP)
    )
}

/// One range of `bytes=a-b`, `bytes=a-` or `bytes=-n` within a file of `len` bytes (inclusive
/// ends). None when it can't be served; several ranges get the first.
fn parse_range(header: &str, len: u64) -> Option<(u64, u64)> {
    let spec = header.trim().strip_prefix("bytes=")?;
    let first = spec.split(',').next()?.trim();
    let (a, b) = first.split_once('-')?;
    let (start, end) = if a.is_empty() {
        let n: u64 = b.parse().ok()?;
        if n == 0 {
            return None;
        }
        (len.saturating_sub(n), len.checked_sub(1)?)
    } else {
        let start: u64 = a.parse().ok()?;
        let end = if b.is_empty() {
            len.checked_sub(1)?
        } else {
            b.parse::<u64>().ok()?.min(len.checked_sub(1)?)
        };
        (start, end)
    };
    (start <= end && start < len).then_some((start, end))
}

// ----- the interface -------------------------------------------------------------------------

async fn static_file(State(s): State<AppState>, uri: Uri, headers: HeaderMap) -> Response {
    let path = uri.path();
    if path == "/favicon.png" || path == "/favicon.ico" {
        return (
            [
                (header::CONTENT_TYPE, "image/png"),
                (header::CACHE_CONTROL, "public, max-age=86400"),
            ],
            FAVICON,
        )
            .into_response();
    }
    let Some(web) = &s.web else {
        return text(
            StatusCode::NOT_FOUND,
            "Prism is running, but its interface wasn't found: build it with `npm run build --prefix app` and start prism-server with --web-dir app/dist.",
        );
    };
    if path == "/" || path == "/index.html" {
        return (
            [
                (header::CONTENT_TYPE, "text/html; charset=utf-8"),
                (header::CACHE_CONTROL, "no-cache"),
            ],
            web.index.clone(),
        )
            .into_response();
    }
    let Some(file) = safe_join(&web.root, path) else {
        return text(StatusCode::NOT_FOUND, "Not found.");
    };
    if !file.is_file() {
        return text(StatusCode::NOT_FOUND, "Not found.");
    }
    let mut res = serve_file(file, &headers, false).await;
    // Vite names the built files after their contents.
    let cache = if path.starts_with("/assets/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    let h = res.headers_mut();
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    h.remove(header::CONTENT_SECURITY_POLICY);
    res
}

/// `root` + the request's path, only when the path stays inside `root`.
fn safe_join(root: &std::path::Path, url_path: &str) -> Option<PathBuf> {
    let decoded = percent_encoding::percent_decode_str(url_path)
        .decode_utf8()
        .ok()?;
    let mut out = root.to_path_buf();
    for part in decoded.split('/').filter(|p| !p.is_empty()) {
        if part.contains('\\') || part.contains('\0') {
            return None;
        }
        match std::path::Path::new(part).components().next() {
            Some(Component::Normal(_)) if part != "." && part != ".." => out.push(part),
            _ => return None,
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges() {
        assert_eq!(parse_range("bytes=0-99", 1000), Some((0, 99)));
        assert_eq!(parse_range("bytes=500-", 1000), Some((500, 999)));
        assert_eq!(parse_range("bytes=-100", 1000), Some((900, 999)));
        assert_eq!(parse_range("bytes=990-2000", 1000), Some((990, 999)));
        assert_eq!(parse_range("bytes=0-1,5-9", 1000), Some((0, 1)));
        assert_eq!(parse_range("bytes=1000-", 1000), None);
        assert_eq!(parse_range("bytes=5-1", 1000), None);
        assert_eq!(parse_range("bytes=-0", 1000), None);
        assert_eq!(parse_range("bytes=0-", 0), None);
        assert_eq!(parse_range("items=0-1", 1000), None);
    }

    #[test]
    fn paths_stay_inside_the_interface() {
        let root = std::path::Path::new("/srv/web");
        assert_eq!(
            safe_join(root, "/assets/index-abc.js"),
            Some(PathBuf::from("/srv/web/assets/index-abc.js"))
        );
        assert_eq!(
            safe_join(root, "/sounds/a%20b.wav"),
            Some(PathBuf::from("/srv/web/sounds/a b.wav"))
        );
        assert_eq!(safe_join(root, "/../etc/passwd"), None);
        assert_eq!(safe_join(root, "/assets/%2e%2e/%2e%2e/etc/passwd"), None);
        assert_eq!(safe_join(root, "/a\\..\\b"), None);
    }

    #[test]
    fn local_hosts() {
        let h = |v: &str| {
            let mut m = HeaderMap::new();
            m.insert(header::HOST, HeaderValue::from_str(v).unwrap());
            host_is_local(&m)
        };
        assert!(h("localhost:8800"));
        assert!(h("127.0.0.1:8800"));
        assert!(h("[::1]:8800"));
        assert!(h("localhost"));
        assert!(!h("evil.example:8800"));
        assert!(!h("192.168.1.5:8800"));
        assert!(!host_is_local(&HeaderMap::new()));
    }

    #[test]
    fn basic_auth() {
        use base64::Engine;
        let c = Credentials {
            user: "prism".into(),
            password: "pä ss:word".into(),
        };
        let with = |v: String| {
            let mut m = HeaderMap::new();
            m.insert(header::AUTHORIZATION, HeaderValue::from_str(&v).unwrap());
            m
        };
        let enc = |s: &str| base64::engine::general_purpose::STANDARD.encode(s);
        assert!(authorized(
            &with(format!("Basic {}", enc("prism:pä ss:word"))),
            &c
        ));
        assert!(authorized(
            &with(format!("basic  {}", enc("prism:pä ss:word"))),
            &c
        ));
        assert!(!authorized(
            &with(format!("Basic {}", enc("prism:wrong"))),
            &c
        ));
        assert!(!authorized(
            &with(format!("Basic {}", enc("other:pä ss:word"))),
            &c
        ));
        assert!(!authorized(&with("Bearer x".into()), &c));
        assert!(!authorized(&HeaderMap::new(), &c));
    }

    #[test]
    fn the_page_learns_it_talks_to_a_server() {
        let html = inject("<!doctype html><html><head><title>Prism</title></head></html>");
        assert!(html.contains("<head><script>window.__PRISM_SERVER__={\"version\":"));
        assert!(html.contains("</script><link rel=\"icon\""));
    }

    /// The whole way: a core, the router on a port, a client with and without the password.
    #[tokio::test(flavor = "multi_thread")]
    async fn serves_commands_events_and_the_interface() {
        use prism_core::manager::CoreOptions;
        let dir = tempfile::tempdir().unwrap();
        let web = dir.path().join("web");
        std::fs::create_dir_all(web.join("assets")).unwrap();
        std::fs::write(
            web.join("index.html"),
            "<html><head></head><body></body></html>",
        )
        .unwrap();
        std::fs::write(web.join("assets/app-1.js"), "console.log(1)").unwrap();
        let core = Core::start(CoreOptions {
            data_dir: dir.path().join("data"),
            ipc: false,
            clipboard: false,
        })
        .await
        .unwrap();
        let cfg = Config {
            listen: "127.0.0.1:0".parse().unwrap(),
            data_dir: None,
            download_dir: None,
            web_dir: Some(web),
            auth: Some(Credentials {
                user: "prism".into(),
                password: "pw".into(),
            }),
            no_auth: false,
        };
        let shutdown = CancellationToken::new();
        let listener = tokio::net::TcpListener::bind(cfg.listen).await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let app = router(AppState::new(core.clone(), &cfg, shutdown.clone()));
        let server = tokio::spawn(
            axum::serve(listener, app)
                .with_graceful_shutdown(shutdown.clone().cancelled_owned())
                .into_future(),
        );
        let http = reqwest::Client::new();
        let invoke = |cmd: &str, body: serde_json::Value| {
            http.post(format!("{base}/api/invoke/{cmd}"))
                .basic_auth("prism", Some("pw"))
                .header(REQUEST_HEADER, "1")
                .json(&body)
        };

        // The password, and the header that keeps other sites' pages out.
        let r = http.get(format!("{base}/")).send().await.unwrap();
        assert_eq!(r.status(), 401);
        let r = http.get(format!("{base}/api/health")).send().await.unwrap();
        assert_eq!(r.status(), 200);
        let r = http
            .post(format!("{base}/api/invoke/bootstrap"))
            .basic_auth("prism", Some("pw"))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 403);

        // The interface, marked as served by a server.
        let r = http
            .get(format!("{base}/"))
            .basic_auth("prism", Some("pw"))
            .send()
            .await
            .unwrap();
        assert!(r.text().await.unwrap().contains("__PRISM_SERVER__"));
        let r = http
            .get(format!("{base}/assets/app-1.js"))
            .basic_auth("prism", Some("pw"))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        assert!(
            r.headers()[header::CACHE_CONTROL]
                .to_str()
                .unwrap()
                .contains("immutable")
        );

        // Commands, with the app's errors.
        let boot: serde_json::Value = invoke("bootstrap", serde_json::json!({}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(boot["version"], prism_core::APP_VERSION);
        let r = invoke(
            "add_url",
            serde_json::json!({ "args": { "url": "nonsense" } }),
        )
        .send()
        .await
        .unwrap();
        assert_eq!(r.status(), 422);
        let err: serde_json::Value = r.json().await.unwrap();
        assert!(err["error"].as_str().unwrap().contains("must start with"));
        let r = invoke("no_such_command", serde_json::json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 404);

        // Events: a settings change arrives on the stream.
        let mut events = http
            .get(format!("{base}/api/events"))
            .basic_auth("prism", Some("pw"))
            .send()
            .await
            .unwrap();
        assert_eq!(
            events.headers()[header::CONTENT_TYPE].to_str().unwrap(),
            "text/event-stream"
        );
        invoke(
            "update_settings",
            serde_json::json!({ "patch": { "general": { "confirmDelete": false } } }),
        )
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
        let mut seen = String::new();
        let found = tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while let Some(chunk) = events.chunk().await.unwrap() {
                seen.push_str(&String::from_utf8_lossy(&chunk));
                if seen.contains("\"settingsChanged\"") {
                    return true;
                }
            }
            false
        })
        .await;
        assert_eq!(found, Ok(true), "{seen}");

        // Stopping ends the event stream too, so the server can finish.
        shutdown.cancel();
        tokio::time::timeout(std::time::Duration::from_secs(10), server)
            .await
            .expect("the server stops with a browser still connected")
            .unwrap()
            .unwrap();
        core.shutdown().await;
    }

    #[test]
    fn file_names_in_headers() {
        assert_eq!(
            disposition("attachment", "Prism ü \"1\".zip"),
            "attachment; filename=\"Prism _ _1_.zip\"; filename*=UTF-8''Prism%20%C3%BC%20%221%22.zip"
        );
        assert!(shows_inline("video/mp4"));
        assert!(shows_inline("application/pdf"));
        assert!(!shows_inline("image/svg+xml"));
        assert!(!shows_inline("text/html"));
        assert!(!shows_inline("application/octet-stream"));
    }
}
