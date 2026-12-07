//! The HTTP side: the interface's files, its commands, the core's events and finished files.
//!
//! | Route | |
//! |---|---|
//! | `GET /` and the interface's files | from the built interface (`app/dist`) |
//! | `GET /api/auth/state`, `POST /api/auth/{setup,login,logout,password}` | the account (see `auth.rs`) |
//! | `POST /api/invoke/<command>` | a command with its arguments as a JSON object (see `commands.rs`) |
//! | `GET /api/events` | the core's events, as server-sent events (`data: <CoreEvent JSON>`) |
//! | `GET /api/items/<id>/file` | a finished download's file (ranges, for video players) |
//! | `GET /api/file?path=` | a file in one of the download folders (a Tools result) |
//! | `GET /api/health` | `{ok, version}`, without signing in |
//!
//! The interface's files are public (the page shows "Sign in" itself); every other `/api/` request
//! needs a session cookie. Every POST must carry an `X-Prism-Request` header: a web page
//! elsewhere can't add one to a request here without the server's leave (CORS), so it can't send
//! commands (or sign-ins) in the user's name.

use crate::auth::{self, Auth, AuthError, NewSession};
use crate::commands::{self, CmdError};
use crate::config::Config;
use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{ConnectInfo, Path, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use futures_util::StreamExt;
use prism_core::events::CoreEvent;
use prism_core::manager::Core;
use serde::Deserialize;
use std::convert::Infallible;
use std::net::SocketAddr;
use std::path::{Component, PathBuf};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio_util::sync::CancellationToken;

/// The header every POST must carry (see the module docs).
pub const REQUEST_HEADER: &str = "x-prism-request";

/// The app's icon, for the browser tab.
const FAVICON: &[u8] = include_bytes!("../../../app/src-tauri/icons/128x128.png");
/// For an iPhone's home screen: square and opaque (iOS rounds it, and fills see-through
/// corners with black). The website's.
const TOUCH_ICON: &[u8] = include_bytes!("../assets/apple-touch-icon.png");
/// For the web app manifest (Android and desktop browsers).
const APP_ICON: &[u8] = include_bytes!("../../../app/src-tauri/icons/icon.png");

/// "Add to Home Screen" opens Prism as an app of its own, without the browser's bars.
const MANIFEST: &str = r##"{
  "name": "Prism",
  "short_name": "Prism",
  "start_url": "/",
  "scope": "/",
  "display": "standalone",
  "background_color": "#0b0c10",
  "theme_color": "#0b0c10",
  "icons": [
    { "src": "/apple-touch-icon.png", "sizes": "180x180", "type": "image/png" },
    { "src": "/icon-512.png", "sizes": "512x512", "type": "image/png" }
  ]
}
"##;

#[derive(Clone)]
pub struct AppState {
    pub core: Core,
    pub web: Option<Arc<WebRoot>>,
    pub auth: Arc<Auth>,
    shutdown: CancellationToken,
    started_ms: u64,
}

impl AppState {
    pub fn new(core: Core, cfg: &Config, auth: Arc<Auth>, shutdown: CancellationToken) -> Self {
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
            auth,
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

/// Tells the interface it talks to a server (`app/src/lib/server.ts`), gives the tab an icon,
/// and makes the page a phone's: the whole screen (under the notch too, the page keeps clear of
/// it), no zooming in when a field is tapped, an app of its own on the home screen.
fn inject(html: &str) -> String {
    const VIEWPORT: &str =
        "width=device-width, initial-scale=1, maximum-scale=1, viewport-fit=cover";
    let marker = format!(
        concat!(
            "<script>window.__PRISM_SERVER__={};</script>",
            "<link rel=\"icon\" type=\"image/png\" href=\"/favicon.png\">",
            "<link rel=\"apple-touch-icon\" href=\"/apple-touch-icon.png\">",
            "<link rel=\"manifest\" href=\"/manifest.webmanifest\">",
            "<meta name=\"apple-mobile-web-app-capable\" content=\"yes\">",
            "<meta name=\"mobile-web-app-capable\" content=\"yes\">",
            "<meta name=\"apple-mobile-web-app-status-bar-style\" content=\"black-translucent\">",
            "<meta name=\"apple-mobile-web-app-title\" content=\"Prism\">",
            "<meta name=\"theme-color\" content=\"#f3f1ec\" media=\"(prefers-color-scheme: light)\">",
            "<meta name=\"theme-color\" content=\"#0b0c10\" media=\"(prefers-color-scheme: dark)\">",
        ),
        serde_json::json!({ "version": prism_core::APP_VERSION })
    );
    let html = match html.find("name=\"viewport\"") {
        Some(_) => {
            let re = |h: &str| -> Option<String> {
                let at = h.find("name=\"viewport\"")?;
                let start = h[at..].find("content=\"")? + at + 9;
                let end = h[start..].find('"')? + start;
                Some(format!("{}{VIEWPORT}{}", &h[..start], &h[end..]))
            };
            re(html).unwrap_or_else(|| html.to_string())
        }
        None => html.replacen(
            "<head>",
            &format!("<head><meta name=\"viewport\" content=\"{VIEWPORT}\">"),
            1,
        ),
    };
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
        .route("/api/auth/state", get(auth_state))
        .route("/api/auth/setup", post(auth_setup))
        .route("/api/auth/login", post(auth_login))
        .route("/api/auth/logout", post(auth_logout))
        .route("/api/auth/password", post(auth_password))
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

/// `{"error": code}` with a status, as the interface reads errors.
fn error(status: StatusCode, code: impl Into<String>) -> Response {
    (
        status,
        axum::Json(serde_json::json!({ "error": code.into() })),
    )
        .into_response()
}

// ----- who may ask -------------------------------------------------------------------------

fn session_token(headers: &HeaderMap) -> Option<&str> {
    auth::token_from_cookies(headers.get(header::COOKIE).and_then(|v| v.to_str().ok()))
}

async fn guard(State(s): State<AppState>, req: Request, next: Next) -> Response {
    let headers = req.headers();
    let path = req.uri().path();
    // The interface's files and the account's own routes are open: the page signs in itself.
    let open =
        !path.starts_with("/api/") || path == "/api/health" || path.starts_with("/api/auth/");
    if !open && s.auth.check(session_token(headers)).is_none() {
        return error(StatusCode::UNAUTHORIZED, "auth");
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

// ----- the account ---------------------------------------------------------------------------

/// Behind a proxy that speaks HTTPS, the cookie goes over HTTPS only.
fn over_https(headers: &HeaderMap) -> bool {
    headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("https"))
}

fn auth_error(e: AuthError) -> Response {
    let status = match e {
        AuthError::Wrong | AuthError::Code | AuthError::SignedOut => StatusCode::UNAUTHORIZED,
        AuthError::Taken | AuthError::NoAccount => StatusCode::CONFLICT,
        AuthError::Name | AuthError::Short => StatusCode::BAD_REQUEST,
        AuthError::Wait(_) => StatusCode::TOO_MANY_REQUESTS,
        AuthError::Io(_) => StatusCode::INTERNAL_SERVER_ERROR,
    };
    error(status, e.code())
}

fn signed_in(result: Result<NewSession, AuthError>, headers: &HeaderMap) -> Response {
    match result {
        Ok(session) => (
            [(
                header::SET_COOKIE,
                auth::session_cookie(&session, over_https(headers)),
            )],
            axum::Json(serde_json::json!({ "ok": true })),
        )
            .into_response(),
        Err(e) => auth_error(e),
    }
}

fn yes() -> bool {
    true
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SetupBody {
    user: String,
    password: String,
    code: String,
    #[serde(default = "yes")]
    remember: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LoginBody {
    user: String,
    password: String,
    #[serde(default = "yes")]
    remember: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PasswordBody {
    current: String,
    password: String,
}

/// Whether there is an account, and who is signed in.
async fn auth_state(State(s): State<AppState>, headers: HeaderMap) -> Response {
    let user = s.auth.check(session_token(&headers));
    axum::Json(serde_json::json!({
        "account": s.auth.has_account(),
        "signedIn": user.is_some(),
        "user": user.filter(|u| !u.is_empty()),
        "noAuth": s.auth.disabled(),
    }))
    .into_response()
}

async fn auth_setup(
    State(s): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    axum::Json(b): axum::Json<SetupBody>,
) -> Response {
    let auth = s.auth.clone();
    // Hashing takes a moment: not on the runtime's threads.
    let result = tokio::task::spawn_blocking(move || {
        auth.create(peer.ip(), &b.user, &b.password, &b.code, b.remember)
    })
    .await
    .unwrap_or_else(|e| Err(AuthError::Io(e.to_string())));
    signed_in(result, &headers)
}

async fn auth_login(
    State(s): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    axum::Json(b): axum::Json<LoginBody>,
) -> Response {
    let auth = s.auth.clone();
    let result = tokio::task::spawn_blocking(move || {
        auth.login(peer.ip(), &b.user, &b.password, b.remember)
    })
    .await
    .unwrap_or_else(|e| Err(AuthError::Io(e.to_string())));
    signed_in(result, &headers)
}

async fn auth_logout(State(s): State<AppState>, headers: HeaderMap) -> Response {
    s.auth.logout(session_token(&headers));
    (
        [(header::SET_COOKIE, auth::cleared_cookie())],
        axum::Json(serde_json::json!({ "ok": true })),
    )
        .into_response()
}

async fn auth_password(
    State(s): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    axum::Json(b): axum::Json<PasswordBody>,
) -> Response {
    let auth = s.auth.clone();
    let token = session_token(&headers).map(str::to_string);
    let result = tokio::task::spawn_blocking(move || {
        auth.change_password(peer.ip(), token.as_deref(), &b.current, &b.password)
    })
    .await
    .unwrap_or_else(|e| Err(AuthError::Io(e.to_string())));
    match result {
        Ok(()) => axum::Json(serde_json::json!({ "ok": true })).into_response(),
        Err(e) => auth_error(e),
    }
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
    if path == "/apple-touch-icon.png" || path == "/icon-512.png" {
        return (
            [
                (header::CONTENT_TYPE, "image/png"),
                (header::CACHE_CONTROL, "public, max-age=86400"),
            ],
            if path == "/icon-512.png" {
                APP_ICON
            } else {
                TOUCH_ICON
            },
        )
            .into_response();
    }
    if path == "/manifest.webmanifest" {
        return (
            [
                (header::CONTENT_TYPE, "application/manifest+json"),
                (header::CACHE_CONTROL, "no-cache"),
            ],
            MANIFEST,
        )
            .into_response();
    }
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
    fn the_page_learns_it_talks_to_a_server() {
        let html = inject(
            "<!doctype html><html><head><meta name=\"viewport\" content=\"width=device-width, initial-scale=1.0\" /><title>Prism</title></head></html>",
        );
        assert!(html.contains("<head><script>window.__PRISM_SERVER__={\"version\":"));
        assert!(html.contains("</script><link rel=\"icon\""));
        assert!(html.contains("rel=\"apple-touch-icon\""));
        // A phone's page: the whole screen, no zooming in on fields.
        assert!(html.contains(
            "content=\"width=device-width, initial-scale=1, maximum-scale=1, viewport-fit=cover\" />"
        ));
        assert_eq!(html.matches("name=\"viewport\"").count(), 1);
    }

    /// The whole way: a core, the router on a port, a browser that creates the account, signs
    /// out and in again, sends commands and follows the events.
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
        let data = dir.path().join("data");
        let core = Core::start(CoreOptions {
            data_dir: data.clone(),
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
            no_auth: false,
            torrents: None,
        };
        let auth = Arc::new(Auth::load(&data, false));
        let code = auth.setup_code().unwrap();
        let shutdown = CancellationToken::new();
        let listener = tokio::net::TcpListener::bind(cfg.listen).await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let app = router(AppState::new(core.clone(), &cfg, auth, shutdown.clone()));
        let server = tokio::spawn(
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .with_graceful_shutdown(shutdown.clone().cancelled_owned())
            .into_future(),
        );
        let http = reqwest::Client::builder()
            .cookie_store(true)
            .build()
            .unwrap();
        let post = |path: &str, body: serde_json::Value| {
            http.post(format!("{base}{path}"))
                .header(REQUEST_HEADER, "1")
                .json(&body)
        };
        let json =
            |r: reqwest::Response| async move { r.json::<serde_json::Value>().await.unwrap() };

        // The page and its files are open; it signs in itself.
        let r = http.get(format!("{base}/")).send().await.unwrap();
        assert!(r.text().await.unwrap().contains("__PRISM_SERVER__"));
        let r = http
            .get(format!("{base}/assets/app-1.js"))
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
        let r = http
            .get(format!("{base}/manifest.webmanifest"))
            .send()
            .await
            .unwrap();
        assert!(r.text().await.unwrap().contains("standalone"));

        // Nothing else before the account exists.
        let r = post("/api/invoke/bootstrap", serde_json::json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 401);
        let r = http.get(format!("{base}/api/events")).send().await.unwrap();
        assert_eq!(r.status(), 401);
        let state = json(
            http.get(format!("{base}/api/auth/state"))
                .send()
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(state["account"], false);
        assert_eq!(state["signedIn"], false);

        // Creating it: only from Prism's page, only with the setup code.
        let account =
            serde_json::json!({ "user": "me", "password": "a long password", "code": code });
        let r = http
            .post(format!("{base}/api/auth/setup"))
            .json(&account)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 403);
        let mut wrong = account.clone();
        wrong["code"] = "AAAA-AAAA".into();
        let r = post("/api/auth/setup", wrong).send().await.unwrap();
        assert_eq!(r.status(), 401);
        assert_eq!(json(r).await["error"], "auth:code");
        let r = post("/api/auth/setup", account.clone())
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        let cookie = r.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .to_string();
        assert!(
            cookie.contains("HttpOnly") && cookie.contains("SameSite=Strict"),
            "{cookie}"
        );
        let state = json(
            http.get(format!("{base}/api/auth/state"))
                .send()
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(state["signedIn"], true);
        assert_eq!(state["user"], "me");
        let r = post("/api/auth/setup", account).send().await.unwrap();
        assert_eq!(r.status(), 409);

        // Commands, with the app's errors.
        let boot = json(
            post("/api/invoke/bootstrap", serde_json::json!({}))
                .send()
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(boot["version"], prism_core::APP_VERSION);
        let r = post(
            "/api/invoke/add_url",
            serde_json::json!({ "args": { "url": "nonsense" } }),
        )
        .send()
        .await
        .unwrap();
        assert_eq!(r.status(), 422);
        assert!(
            json(r).await["error"]
                .as_str()
                .unwrap()
                .contains("must start with")
        );
        let r = post("/api/invoke/no_such_command", serde_json::json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 404);

        // Signing out and in again.
        post("/api/auth/logout", serde_json::json!({}))
            .send()
            .await
            .unwrap();
        let r = post("/api/invoke/bootstrap", serde_json::json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 401);
        let r = post(
            "/api/auth/login",
            serde_json::json!({ "user": "me", "password": "wrong one" }),
        )
        .send()
        .await
        .unwrap();
        assert_eq!(json(r).await["error"], "auth:wrong");
        let r = post(
            "/api/auth/login",
            serde_json::json!({ "user": "Me", "password": "a long password" }),
        )
        .send()
        .await
        .unwrap();
        assert_eq!(r.status(), 200);

        // Events: a settings change arrives on the stream.
        let mut events = http.get(format!("{base}/api/events")).send().await.unwrap();
        assert_eq!(
            events.headers()[header::CONTENT_TYPE].to_str().unwrap(),
            "text/event-stream"
        );
        post(
            "/api/invoke/update_settings",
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
