//! Loopback IPC server used by the native messaging host.
//!
//! Binds `127.0.0.1:<random port>`, authenticates with a 256-bit bearer token and
//! publishes `{port, token, pid, version, challenge}` in `ipc.json` (owner-only readable on
//! Unix). The host forwards every browser message as `POST /v1/message`; its MCP server and
//! commands for agents and scripts (#232) send theirs as `POST /v1/control`, kept apart so they
//! never count as the browser extension.
//!
//! Before it sends anything, the host makes sure the server on that port is this app and not
//! another program that took the port after Prism quit without removing `ipc.json`
//! (GHSA-p4jr-mgjh-7vfr): `GET /v1/health` with an `X-Prism-Challenge` header is answered with
//! a `proof`, an HMAC of the challenge under the token, which only a holder of the token can
//! compute. `challenge: true` in `ipc.json` tells the host to ask; without it (an older app)
//! the host goes on as before.

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
#[cfg(target_os = "linux")]
use axum::http::{HeaderValue, header};
#[cfg(target_os = "linux")]
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;

pub type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// How a browser extension reached the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum IpcTransport {
    /// Through `prism-native-host` (native messaging stdio relay).
    #[default]
    Native,
    /// Through the Linux-only local loopback bridge (for Snap/Flatpak Chromium browsers).
    Bridge,
}

/// Something that answers browser messages (implemented by the manager).
pub trait IpcHandler: Send + Sync + 'static {
    fn handle(&self, message: serde_json::Value) -> BoxFuture<serde_json::Value>;

    /// Like [`Self::handle`], carrying which transport delivered the message.
    fn handle_with_transport(
        &self,
        message: serde_json::Value,
        _transport: IpcTransport,
    ) -> BoxFuture<serde_json::Value> {
        self.handle(message)
    }

    /// Requests from agents and scripts (`/v1/control`, #232).
    fn control(&self, _message: serde_json::Value) -> BoxFuture<serde_json::Value> {
        Box::pin(async {
            serde_json::json!({"ok": false, "error": {"code": "unsupported", "message": "not supported"}})
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct IpcInfo {
    pub port: u16,
    pub token: String,
    pub pid: u32,
    pub version: String,
    /// `/v1/health` answers an `X-Prism-Challenge` with a `proof` (see the module docs).
    #[serde(default)]
    pub challenge: bool,
}

/// Header of a health check that asks the app to prove it holds the token.
pub const CHALLENGE_HEADER: &str = "x-prism-challenge";

/// Longest challenge answered (the host sends 64 hex digits).
const MAX_CHALLENGE: usize = 128;

/// The answer to a health challenge: HMAC-SHA256 over `prism-ipc-health-v1:<challenge>` keyed
/// with the token, in lower-case hex. The native host computes the same to check it.
pub fn health_proof(token: &str, challenge: &str) -> String {
    let mac = hmac_sha256(
        token.as_bytes(),
        format!("prism-ipc-health-v1:{challenge}").as_bytes(),
    );
    hex::encode(mac)
}

/// HMAC-SHA256 (RFC 2104).
fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut block = [0u8; 64];
    if key.len() > block.len() {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(block.map(|b| b ^ 0x36));
    inner.update(message);
    let inner = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(block.map(|b| b ^ 0x5c));
    outer.update(inner);
    let mut out = [0u8; 32];
    out.copy_from_slice(&outer.finalize());
    out
}

#[derive(Clone)]
struct AppState {
    token: Arc<String>,
    handler: Arc<dyn IpcHandler>,
}

pub struct IpcServer {
    pub info: IpcInfo,
    file: PathBuf,
    shutdown: Option<tokio::sync::oneshot::Sender<()>>,
}

impl IpcServer {
    /// Start serving and write `ipc_file`. Returns once the socket is bound.
    pub async fn start(
        handler: Arc<dyn IpcHandler>,
        ipc_file: &Path,
        version: &str,
    ) -> std::io::Result<Self> {
        let token = random_token();
        let listener = tokio::net::TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0))).await?;
        let port = listener.local_addr()?.port();
        let state = AppState {
            token: Arc::new(token.clone()),
            handler,
        };
        let app = Router::new()
            .route("/v1/health", get(health))
            .route("/v1/message", post(message))
            .route("/v1/control", post(control))
            .with_state(state);
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        tokio::spawn(async move {
            let server = axum::serve(listener, app).with_graceful_shutdown(async {
                let _ = rx.await;
            });
            if let Err(e) = server.await {
                tracing::error!("ipc server stopped: {e}");
            }
        });
        let info = IpcInfo {
            port,
            token,
            pid: std::process::id(),
            version: version.to_string(),
            challenge: true,
        };
        write_info(ipc_file, &info)?;
        tracing::info!(port, "ipc server listening");
        Ok(Self {
            info,
            file: ipc_file.to_path_buf(),
            shutdown: Some(tx),
        })
    }
}

impl Drop for IpcServer {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        // Only remove the file if it is still ours (another instance may have replaced it).
        if let Ok(text) = std::fs::read_to_string(&self.file)
            && serde_json::from_str::<IpcInfo>(&text).is_ok_and(|i| i.token == self.info.token)
        {
            let _ = std::fs::remove_file(&self.file);
        }
    }
}

fn random_token() -> String {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).expect("OS random source");
    hex::encode(bytes)
}

fn write_info(path: &Path, info: &IpcInfo) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    let data = serde_json::to_vec_pretty(info)?;
    #[cfg(unix)]
    {
        // Owner-only from the start: written first and restricted after, the token could be
        // read in between (GHSA-p4jr-mgjh-7vfr). A file left by a crash keeps its mode on
        // open, hence the set_permissions as well.
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
        f.write_all(&data)?;
    }
    #[cfg(not(unix))]
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, path)
}

async fn health(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> (StatusCode, Json<serde_json::Value>) {
    // Health is unauthenticated on purpose (the host polls it while launching the app),
    // but only reveals that Prism runs; the version is shown to authenticated callers.
    let authed = authorized(&state, &headers);
    let mut body = if authed {
        serde_json::json!({"ok": true, "app": "prism", "version": env!("CARGO_PKG_VERSION")})
    } else {
        serde_json::json!({"ok": true, "app": "prism"})
    };
    // The proof that this is the app that wrote ipc.json. It reveals nothing of the token, and
    // the host asks with a new random challenge each time, so answers collected now are no use
    // to a program that takes the port later.
    if let Some(challenge) = headers
        .get(CHALLENGE_HEADER)
        .and_then(|v| v.to_str().ok())
        .filter(|c| !c.is_empty() && c.len() <= MAX_CHALLENGE)
    {
        body["proof"] = serde_json::Value::String(health_proof(&state.token, challenge));
    }
    (StatusCode::OK, Json(body))
}

fn authorized(state: &AppState, headers: &HeaderMap) -> bool {
    let Some(value) = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    else {
        return false;
    };
    let Some(token) = value.strip_prefix("Bearer ") else {
        return false;
    };
    constant_time_eq(token.trim().as_bytes(), state.token.as_bytes())
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

async fn message(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> (StatusCode, Json<serde_json::Value>) {
    if !authorized(&state, &headers) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"ok": false, "error": "unauthorized"})),
        );
    }
    let id = body.get("id").cloned();
    let mut reply = state
        .handler
        .handle_with_transport(body, IpcTransport::Native)
        .await;
    if let (Some(id), Some(obj)) = (id, reply.as_object_mut()) {
        obj.entry("id").or_insert(id);
    }
    (StatusCode::OK, Json(reply))
}

/// `POST /v1/control`: a request from an agent or a script (#232), same token as `message`.
async fn control(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> (StatusCode, Json<serde_json::Value>) {
    if !authorized(&state, &headers) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({"ok": false, "error": "unauthorized"})),
        );
    }
    (StatusCode::OK, Json(state.handler.control(body).await))
}

// ---------------------------------------------------------------------------
// Linux-only local loopback bridge for sandboxed (Snap/Flatpak) Chromium browsers

/// Stable Chromium extension ID allowed to use the Linux local bridge (matches
/// `prism_native_host::CHROME_EXTENSION_ID`).
#[cfg(target_os = "linux")]
pub const BRIDGE_CHROME_EXTENSION_ID: &str = "mmcdeiglkbfbicdjboocmhehodogilfl";

/// Deterministic loopback ports tried in order by [`LocalBridgeServer`].
#[cfg(target_os = "linux")]
pub const BRIDGE_PORTS: std::ops::RangeInclusive<u16> = 47291..=47295;

/// File name inside Prism's data dir holding the persistent 256-bit bridge pairing token.
#[cfg(target_os = "linux")]
pub const BRIDGE_TOKEN_FILE: &str = "bridge-token";

/// Whether `origin` belongs to Prism's browser extension (or an extra ID listed in
/// `PRISM_EXTENSION_IDS`). Web pages (`http://`, `https://`), `null`, and unknown extensions
/// are rejected.
#[cfg(target_os = "linux")]
pub fn is_allowed_extension_origin(origin: &str, extra_ids: &[String]) -> bool {
    let origin = origin.trim().trim_end_matches('/');
    if let Some(id) = origin.strip_prefix("chrome-extension://") {
        if id.is_empty() || id.contains('/') {
            return false;
        }
        return id == BRIDGE_CHROME_EXTENSION_ID
            || extra_ids.iter().any(|e| {
                let e = e
                    .trim()
                    .strip_prefix("chrome-extension://")
                    .unwrap_or(e.trim())
                    .trim_end_matches('/');
                !e.is_empty() && e == id
            });
    }
    if let Some(rest) = origin.strip_prefix("moz-extension://") {
        return !rest.is_empty() && !rest.contains('/');
    }
    false
}

#[cfg(target_os = "linux")]
fn extra_extension_ids() -> Vec<String> {
    std::env::var("PRISM_EXTENSION_IDS")
        .unwrap_or_default()
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Reads `<data_dir>/bridge-token`, creating a new owner-only (`0600`) 256-bit token if missing
/// or invalid.
#[cfg(target_os = "linux")]
pub fn load_or_create_bridge_token(path: &Path) -> std::io::Result<String> {
    if let Ok(text) = std::fs::read_to_string(path) {
        let tok = text.trim();
        if tok.len() == 64 && tok.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Ok(tok.to_ascii_lowercase());
        }
    }
    rotate_bridge_token_file(path)
}

/// Generates a fresh 256-bit bridge token and writes it atomically with mode `0600`.
#[cfg(target_os = "linux")]
pub fn rotate_bridge_token_file(path: &Path) -> std::io::Result<String> {
    let token = random_token();
    write_secret_file(path, token.as_bytes())?;
    Ok(token)
}

#[cfg(target_os = "linux")]
fn write_secret_file(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    f.write_all(data)?;
    std::fs::rename(&tmp, path)
}

#[cfg(target_os = "linux")]
#[derive(Clone)]
struct BridgeState {
    token: Arc<String>,
    extra_ids: Arc<Vec<String>>,
    handler: Arc<dyn IpcHandler>,
}

/// Dedicated Linux-only loopback HTTP server for sandboxed (Snap/Flatpak) Chromium extensions.
///
/// Bound strictly to `127.0.0.1`, verifies `Origin`, enforces `X-Prism-Challenge` HMAC proof on
/// `/v1/health`, authenticates `/v1/message` with a 256-bit Bearer token, and never exposes
/// `/v1/control`.
#[cfg(target_os = "linux")]
pub struct LocalBridgeServer {
    pub port: u16,
    pub token: String,
    shutdown: Option<tokio::sync::oneshot::Sender<()>>,
}

#[cfg(target_os = "linux")]
impl LocalBridgeServer {
    pub async fn start(
        handler: Arc<dyn IpcHandler>,
        token: String,
        ports: std::ops::RangeInclusive<u16>,
    ) -> std::io::Result<Self> {
        let mut listener = None;
        let mut last_err = None;
        for port in ports {
            match tokio::net::TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], port))).await {
                Ok(l) => {
                    listener = Some(l);
                    break;
                }
                Err(e) => last_err = Some(e),
            }
        }
        let listener = listener.ok_or_else(|| {
            last_err.unwrap_or_else(|| std::io::Error::other("no bridge port available"))
        })?;
        let port = listener.local_addr()?.port();
        let state = BridgeState {
            token: Arc::new(token.clone()),
            extra_ids: Arc::new(extra_extension_ids()),
            handler,
        };
        let app = Router::new()
            .route("/v1/health", get(bridge_health).options(bridge_preflight))
            .route("/v1/message", post(bridge_message).options(bridge_preflight))
            .with_state(state);
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        tokio::spawn(async move {
            let server = axum::serve(listener, app).with_graceful_shutdown(async {
                let _ = rx.await;
            });
            if let Err(e) = server.await {
                tracing::error!("local bridge server stopped: {e}");
            }
        });
        tracing::info!(port, "local bridge server listening");
        Ok(Self {
            port,
            token,
            shutdown: Some(tx),
        })
    }

    pub fn pairing_code(&self) -> String {
        format!("prism1:{}:{}", self.port, self.token)
    }
}

#[cfg(target_os = "linux")]
impl Drop for LocalBridgeServer {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
    }
}

#[cfg(target_os = "linux")]
fn check_bridge_origin(
    state: &BridgeState,
    headers: &HeaderMap,
    require_origin: bool,
) -> Result<Option<HeaderValue>, ()> {
    if let Some(raw_hdr) = headers.get(header::ORIGIN) {
        let raw = raw_hdr.to_str().map_err(|_| ())?.trim();
        if !is_allowed_extension_origin(raw, &state.extra_ids) {
            tracing::warn!(origin = raw, "local bridge rejected origin");
            return Err(());
        }
        return HeaderValue::from_str(raw).map(Some).map_err(|_| ());
    }
    if require_origin {
        return Err(());
    }
    // Chromium/Brave MV3 extensions with `host_permissions` omit `Origin` on GET requests (and
    // sometimes POST). Block cross-site / web-page fetch metadata and HTTP(S) referers; responses
    // without an `Origin` header omit `Access-Control-Allow-Origin` so web pages remain blocked
    // by SOP, and `/v1/message` still enforces the 256-bit Bearer token.
    if let Some(site) = headers
        .get("sec-fetch-site")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_ascii_lowercase())
        && matches!(site.as_str(), "cross-site" | "same-site")
    {
        tracing::warn!(sec_fetch_site = %site, "local bridge rejected missing-origin request");
        return Err(());
    }
    if let Some(referer) = headers.get(header::REFERER).and_then(|v| v.to_str().ok()) {
        let r = referer.trim().to_ascii_lowercase();
        if r.starts_with("http://") || r.starts_with("https://") {
            tracing::warn!(referer = %referer, "local bridge rejected missing-origin web referer");
            return Err(());
        }
    }
    Ok(None)
}

#[cfg(target_os = "linux")]
fn cors_headers(origin: HeaderValue) -> HeaderMap {
    let mut h = HeaderMap::new();
    h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
    h.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("GET, POST, OPTIONS"),
    );
    h.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("Authorization, Content-Type, X-Prism-Challenge"),
    );
    h.insert(
        header::ACCESS_CONTROL_MAX_AGE,
        HeaderValue::from_static("600"),
    );
    h.insert(header::VARY, HeaderValue::from_static("Origin"));
    h
}

#[cfg(target_os = "linux")]
fn bridge_authorized(token: &str, headers: &HeaderMap) -> bool {
    let Some(value) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    else {
        return false;
    };
    let Some(supplied) = value.strip_prefix("Bearer ") else {
        return false;
    };
    constant_time_eq(supplied.trim().as_bytes(), token.as_bytes())
}

#[cfg(target_os = "linux")]
async fn bridge_preflight(
    State(state): State<BridgeState>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let Ok(Some(origin)) = check_bridge_origin(&state, &headers, true) else {
        return (
            StatusCode::FORBIDDEN,
            HeaderMap::new(),
            Json(serde_json::json!({"ok": false, "error": "forbidden origin"})),
        )
            .into_response();
    };
    (StatusCode::NO_CONTENT, cors_headers(origin)).into_response()
}

#[cfg(target_os = "linux")]
async fn bridge_health(State(state): State<BridgeState>, headers: HeaderMap) -> impl IntoResponse {
    let Ok(origin) = check_bridge_origin(&state, &headers, false) else {
        return (
            StatusCode::FORBIDDEN,
            HeaderMap::new(),
            Json(serde_json::json!({"ok": false, "error": "forbidden origin"})),
        );
    };
    let authed = bridge_authorized(&state.token, &headers);
    let mut body = if authed {
        serde_json::json!({"ok": true, "app": "prism", "version": env!("CARGO_PKG_VERSION")})
    } else {
        serde_json::json!({"ok": true, "app": "prism"})
    };
    if let Some(challenge) = headers
        .get(CHALLENGE_HEADER)
        .and_then(|v| v.to_str().ok())
        .filter(|c| !c.is_empty() && c.len() <= MAX_CHALLENGE)
    {
        body["proof"] = serde_json::Value::String(health_proof(&state.token, challenge));
    }
    let resp_headers = origin.map(cors_headers).unwrap_or_default();
    (StatusCode::OK, resp_headers, Json(body))
}

#[cfg(target_os = "linux")]
async fn bridge_message(
    State(state): State<BridgeState>,
    headers: HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> impl IntoResponse {
    let Ok(origin) = check_bridge_origin(&state, &headers, false) else {
        return (
            StatusCode::FORBIDDEN,
            HeaderMap::new(),
            Json(serde_json::json!({"ok": false, "error": "forbidden origin"})),
        );
    };
    let cors = origin.map(cors_headers).unwrap_or_default();
    if !bridge_authorized(&state.token, &headers) {
        return (
            StatusCode::UNAUTHORIZED,
            cors,
            Json(serde_json::json!({"ok": false, "error": "unauthorized"})),
        );
    }
    let id = body.get("id").cloned();
    let mut reply = state
        .handler
        .handle_with_transport(body, IpcTransport::Bridge)
        .await;
    if let (Some(id), Some(obj)) = (id, reply.as_object_mut()) {
        obj.entry("id").or_insert(id);
    }
    (StatusCode::OK, cors, Json(reply))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Echo;
    impl IpcHandler for Echo {
        fn handle(&self, message: serde_json::Value) -> BoxFuture<serde_json::Value> {
            Box::pin(async move { serde_json::json!({"ok": true, "echo": message["type"]}) })
        }
    }

    #[tokio::test]
    async fn authenticates_and_dispatches() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("ipc.json");
        let server = IpcServer::start(Arc::new(Echo), &file, "1.0.0")
            .await
            .unwrap();
        let info: IpcInfo = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(info, server.info);
        let url = format!("http://127.0.0.1:{}/v1/message", info.port);
        let client = reqwest::Client::new();
        let denied = client
            .post(&url)
            .json(&serde_json::json!({"type": "hello"}))
            .send()
            .await
            .unwrap();
        assert_eq!(denied.status(), 401);
        let ok: serde_json::Value = client
            .post(&url)
            .bearer_auth(&info.token)
            .json(&serde_json::json!({"id": 7, "type": "hello"}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(ok["echo"], "hello");
        assert_eq!(ok["id"], 7);
        drop(server);
        assert!(!file.exists());
    }

    /// RFC 4231 test case 2, and the value the native host's copy is checked against.
    #[test]
    fn health_proof_is_an_hmac_of_the_challenge() {
        assert_eq!(
            hex::encode(hmac_sha256(b"Jefe", b"what do ya want for nothing?")),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        // A key longer than the block is hashed first (RFC 4231 test case 6).
        assert_eq!(
            hex::encode(hmac_sha256(
                &[0xaa; 131],
                b"Test Using Larger Than Block-Size Key - Hash Key First"
            )),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
        // The native host's test expects the same string (prism_native_host::ipc).
        assert_eq!(
            health_proof("0123456789abcdef0123456789abcdef", "00ff"),
            "5676cfddd7e1b564e6a4853e0942105cf0290fa105d1ab6fa5b3c01efdc08b5a"
        );
    }

    #[tokio::test]
    async fn health_proves_the_token_without_revealing_it() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("ipc.json");
        let server = IpcServer::start(Arc::new(Echo), &file, "1.0.0")
            .await
            .unwrap();
        let info: IpcInfo = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert!(info.challenge);
        let url = format!("http://127.0.0.1:{}/v1/health", info.port);
        let client = reqwest::Client::new();
        let get = |challenge: Option<&str>| {
            let mut rb = client.get(&url);
            if let Some(c) = challenge {
                rb = rb.header(CHALLENGE_HEADER, c);
            }
            async move {
                rb.send()
                    .await
                    .unwrap()
                    .json::<serde_json::Value>()
                    .await
                    .unwrap()
            }
        };
        // Without a challenge, as before (and no version without the token).
        let plain = get(None).await;
        assert_eq!(plain, serde_json::json!({"ok": true, "app": "prism"}));
        let challenge = "a".repeat(64);
        let proven = get(Some(&challenge)).await;
        assert_eq!(proven["app"], "prism");
        assert_eq!(
            proven["proof"].as_str().unwrap(),
            health_proof(&info.token, &challenge)
        );
        assert!(!proven.to_string().contains(&info.token));
        // An oversized challenge gets no proof.
        assert!(
            get(Some(&"a".repeat(MAX_CHALLENGE + 1)))
                .await
                .get("proof")
                .is_none()
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&file).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "{mode:o}");
        }
        drop(server);
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn local_bridge_enforces_origin_hmac_and_bearer_without_control() {
        use std::sync::atomic::{AtomicU8, Ordering};
        struct TrackTransport(Arc<AtomicU8>);
        impl IpcHandler for TrackTransport {
            fn handle(&self, message: serde_json::Value) -> BoxFuture<serde_json::Value> {
                self.handle_with_transport(message, IpcTransport::Native)
            }
            fn handle_with_transport(
                &self,
                message: serde_json::Value,
                transport: IpcTransport,
            ) -> BoxFuture<serde_json::Value> {
                let seen = self.0.clone();
                Box::pin(async move {
                    seen.store(
                        if transport == IpcTransport::Bridge { 2 } else { 1 },
                        Ordering::Relaxed,
                    );
                    serde_json::json!({"ok": true, "echo": message["type"]})
                })
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let token_path = dir.path().join(BRIDGE_TOKEN_FILE);
        let token = load_or_create_bridge_token(&token_path).unwrap();
        assert_eq!(token.len(), 64);
        assert_eq!(load_or_create_bridge_token(&token_path).unwrap(), token);
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&token_path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "{mode:o}");
        }

        let seen = Arc::new(AtomicU8::new(0));
        let server = LocalBridgeServer::start(Arc::new(TrackTransport(seen.clone())), token.clone(), 0..=0)
            .await
            .unwrap();
        assert_eq!(
            server.pairing_code(),
            format!("prism1:{}:{}", server.port, token)
        );
        let client = reqwest::Client::new();
        let base = format!("http://127.0.0.1:{}", server.port);
        let ext_origin = format!("chrome-extension://{BRIDGE_CHROME_EXTENSION_ID}");

        // Web origin, wrong extension ID, and cross-site missing-origin requests are forbidden.
        assert_eq!(
            client
                .get(format!("{base}/v1/health"))
                .header("Origin", "https://evil.example")
                .send()
                .await
                .unwrap()
                .status(),
            403
        );
        assert_eq!(
            client
                .get(format!("{base}/v1/health"))
                .header("Sec-Fetch-Site", "cross-site")
                .send()
                .await
                .unwrap()
                .status(),
            403
        );
        assert_eq!(
            client
                .get(format!("{base}/v1/health"))
                .header("Origin", "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
                .send()
                .await
                .unwrap()
                .status(),
            403
        );
        // Preflight requires an explicit allowed Origin.
        assert_eq!(
            client
                .request(reqwest::Method::OPTIONS, format!("{base}/v1/message"))
                .send()
                .await
                .unwrap()
                .status(),
            403
        );

        // MV3 extensions with host_permissions omit Origin on GET /v1/health: allowed with HMAC
        // proof, and no Access-Control-Allow-Origin header is emitted.
        let mv3_challenge = "c".repeat(64);
        let mv3_resp = client
            .get(format!("{base}/v1/health"))
            .header(CHALLENGE_HEADER, &mv3_challenge)
            .send()
            .await
            .unwrap();
        assert_eq!(mv3_resp.status(), 200);
        assert!(mv3_resp.headers().get("access-control-allow-origin").is_none());
        let mv3_health: serde_json::Value = mv3_resp.json().await.unwrap();
        assert_eq!(
            mv3_health["proof"].as_str(),
            Some(health_proof(&token, &mv3_challenge).as_str())
        );

        // Allowed extension origin gets CORS preflight + HMAC challenge proof.
        let pre = client
            .request(reqwest::Method::OPTIONS, format!("{base}/v1/message"))
            .header("Origin", &ext_origin)
            .send()
            .await
            .unwrap();
        assert_eq!(pre.status(), 204);
        assert_eq!(
            pre.headers()
                .get("access-control-allow-origin")
                .and_then(|v| v.to_str().ok()),
            Some(ext_origin.as_str())
        );

        let challenge = "b".repeat(64);
        let health: serde_json::Value = client
            .get(format!("{base}/v1/health"))
            .header("Origin", &ext_origin)
            .header(CHALLENGE_HEADER, &challenge)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(
            health["proof"].as_str(),
            Some(health_proof(&token, &challenge).as_str())
        );

        // Wrong token rejected even with valid extension origin.
        assert_eq!(
            client
                .post(format!("{base}/v1/message"))
                .header("Origin", &ext_origin)
                .bearer_auth("0".repeat(64))
                .json(&serde_json::json!({"type": "hello"}))
                .send()
                .await
                .unwrap()
                .status(),
            401
        );

        // Valid origin + token reaches handler tagged with IpcTransport::Bridge.
        let ok: serde_json::Value = client
            .post(format!("{base}/v1/message"))
            .header("Origin", &ext_origin)
            .bearer_auth(&token)
            .json(&serde_json::json!({"id": "1", "type": "hello"}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(ok["echo"], "hello");
        assert_eq!(ok["id"], "1");
        assert_eq!(seen.load(Ordering::Relaxed), 2);

        // /v1/control is never exposed on the bridge listener.
        assert_eq!(
            client
                .post(format!("{base}/v1/control"))
                .header("Origin", &ext_origin)
                .bearer_auth(&token)
                .json(&serde_json::json!({"type": "list"}))
                .send()
                .await
                .unwrap()
                .status(),
            404
        );
        drop(server);
    }
}
