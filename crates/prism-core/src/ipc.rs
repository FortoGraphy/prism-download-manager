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
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;

pub type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// Something that answers browser messages (implemented by the manager).
pub trait IpcHandler: Send + Sync + 'static {
    fn handle(&self, message: serde_json::Value) -> BoxFuture<serde_json::Value>;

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
            .route("/v1/address-refresh", get(|| async {
                ([ ("cache-control", "no-store"), ("referrer-policy", "no-referrer") ],
                 "Prism is waiting for the browser extension. Return to Prism to paste a new address if this tab does not open the source page.")
            }))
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
    let mut reply = state.handler.handle(body).await;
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
}
