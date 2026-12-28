//! The receiving side: an HTTPS server other devices register with and upload to.

use crate::fsutil;
use crate::identity::{Identity, fingerprint};
use crate::model::*;
use crate::proto::*;
use crate::service::{
    DECIDE_TIMEOUT, Decision, InFile, Incoming, Inner, device_from, peer_ref, request_of,
};
use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Extension, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use bytes::Bytes;
use futures_util::StreamExt;
use std::collections::HashMap;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::io::{AsyncSeekExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;
use tokio_util::sync::CancellationToken;

type Svc = Arc<Inner>;

/// Who is on the other end of a connection.
#[derive(Clone, Debug)]
pub(crate) struct Conn {
    pub receiver: Option<uuid::Uuid>,
    pub ip: IpAddr,
    /// Fingerprint of the certificate the other device showed, if it showed one.
    pub fingerprint: Option<String>,
}

/// Accepts any client certificate: there are no authorities on a home network. A certificate is
/// only used to know a device again by its fingerprint.
#[derive(Debug)]
struct AnyClientCert(Arc<rustls::crypto::CryptoProvider>);

impl rustls::server::danger::ClientCertVerifier for AnyClientCert {
    fn offer_client_auth(&self) -> bool {
        true
    }
    fn client_auth_mandatory(&self) -> bool {
        false
    }
    fn root_hint_subjects(&self) -> &[rustls::DistinguishedName] {
        &[]
    }
    fn verify_client_cert(
        &self,
        _end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::server::danger::ClientCertVerified, rustls::Error> {
        Ok(rustls::server::danger::ClientCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

pub(crate) fn tls_acceptor(id: &Identity) -> anyhow::Result<TlsAcceptor> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let cert = rustls::pki_types::CertificateDer::from(id.cert_der.clone());
    let key = rustls::pki_types::PrivateKeyDer::Pkcs8(id.key_der.clone().into());
    let mut cfg = rustls::ServerConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()?
        .with_client_cert_verifier(Arc::new(AnyClientCert(provider)))
        .with_single_cert(vec![cert], key)?;
    cfg.alpn_protocols = vec![b"http/1.1".to_vec(), crate::duplex::PROTOCOL.to_vec()];
    Ok(TlsAcceptor::from(Arc::new(cfg)))
}

/// Serves connections until `cancel`; then every open connection is dropped.
pub(crate) async fn serve(
    listener: TcpListener,
    tls: TlsAcceptor,
    inner: Svc,
    cancel: CancellationToken,
) {
    let router = router(inner.clone());
    let mut conns = tokio::task::JoinSet::new();
    loop {
        let (tcp, peer) = tokio::select! {
            _ = cancel.cancelled() => break,
            r = listener.accept() => match r {
                Ok(v) => v,
                Err(e) => {
                    tracing::debug!("send accept: {e}");
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    continue;
                }
            },
            Some(_) = conns.join_next(), if !conns.is_empty() => continue,
        };
        let _ = tcp.set_nodelay(true);
        let tls = tls.clone();
        let router = router.clone();
        let inner = inner.clone();
        conns.spawn(async move {
            let stream = match tokio::time::timeout(Duration::from_secs(10), tls.accept(tcp)).await
            {
                Ok(Ok(s)) => s,
                _ => return,
            };
            let fp = stream
                .get_ref()
                .1
                .peer_certificates()
                .and_then(|c| c.first())
                .map(|c| fingerprint(c.as_ref()));
            let conn = Conn {
                receiver: None,
                ip: canonical(peer.ip()),
                fingerprint: fp,
            };
            if stream.get_ref().1.alpn_protocol() == Some(crate::duplex::PROTOCOL) {
                if let Some(fp) = conn.fingerprint {
                    let _ = crate::duplex::accept(inner, stream, fp).await;
                }
                return;
            }
            let svc = hyper_util::service::TowerToHyperService::new(router.layer(Extension(conn)));
            let io = hyper_util::rt::TokioIo::new(stream);
            if let Err(e) = hyper::server::conn::http1::Builder::new()
                .keep_alive(true)
                .serve_connection(io, svc)
                .await
            {
                tracing::debug!("send connection: {e}");
            }
        });
    }
    conns.abort_all();
}

/// IPv4 addresses seen as `::ffff:a.b.c.d` become plain `a.b.c.d`.
fn canonical(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(ip),
        v4 => v4,
    }
}

pub(crate) fn router(svc: Svc) -> Router {
    transfers()
        .route("/api/localsend/v2/register", post(register))
        .route("/api/localsend/v1/register", post(register))
        .route("/api/localsend/v1/info", get(info))
        .with_state(svc)
}

/// Only the Send protocol is available on the peer's receive session.
pub(crate) fn transfers() -> Router<Svc> {
    Router::new()
        .route("/api/localsend/v2/info", get(info))
        .route("/api/localsend/v2/prepare-upload", post(prepare_upload))
        .route("/api/localsend/v2/upload", post(upload))
        .route("/api/localsend/v2/cancel", post(cancel))
        .route("/api/prism/v1/upload-part", post(upload_part))
        .layer(DefaultBodyLimit::max(32 * 1024 * 1024))
}

fn status(code: StatusCode, msg: &str) -> Response {
    (code, Json(serde_json::json!({ "message": msg }))).into_response()
}

async fn register(
    State(svc): State<Svc>,
    Extension(conn): Extension<Conn>,
    body: Bytes,
) -> Response {
    let Ok(info) = serde_json::from_slice::<DeviceInfo>(&body) else {
        return status(StatusCode::BAD_REQUEST, "Invalid body");
    };
    let port = info.port.unwrap_or(DEFAULT_PORT);
    let https = info.protocol.unwrap_or_default() == Scheme::Https;
    let d = device_from(&info, conn.ip, port, https, conn.fingerprint.clone(), false);
    if let Some(fp) = conn.fingerprint {
        svc.note_request(fp, conn.ip);
    }
    svc.heard_of(d);
    let mut ours = svc.our_info(None);
    ours.port = None;
    ours.protocol = None;
    Json(ours).into_response()
}

async fn info(State(svc): State<Svc>, Extension(conn): Extension<Conn>) -> Response {
    if let Some(fp) = conn.fingerprint {
        svc.note_request(fp, conn.ip);
    }
    let mut ours = svc.our_info(None);
    ours.port = None;
    ours.protocol = None;
    Json(ours).into_response()
}

#[derive(serde::Deserialize)]
struct PinQuery {
    pin: Option<String>,
}

async fn prepare_upload(
    State(svc): State<Svc>,
    Extension(conn): Extension<Conn>,
    Query(q): Query<PinQuery>,
    body: Bytes,
) -> Response {
    let Ok(req) = serde_json::from_slice::<PrepareUploadRequest>(&body) else {
        return status(StatusCode::BAD_REQUEST, "Invalid body");
    };
    if req.files.is_empty() {
        return status(
            StatusCode::BAD_REQUEST,
            "Request must contain at least one file",
        );
    }
    // PIN, with a short lockout after repeated wrong ones.
    {
        let mut st = svc.st.lock();
        if let Some(pin) = st.cfg.pin.clone().filter(|p| !p.is_empty()) {
            let now = Instant::now();
            let entry = st.pin_failures.entry(conn.ip).or_insert((0, now));
            if now.duration_since(entry.1) > Duration::from_secs(60) {
                *entry = (0, now);
            }
            if entry.0 >= 5 {
                return status(StatusCode::TOO_MANY_REQUESTS, "Too many requests");
            }
            if q.pin.as_deref() != Some(pin.as_str()) {
                if q.pin.is_some() {
                    entry.0 += 1;
                }
                return status(StatusCode::UNAUTHORIZED, "PIN required");
            }
            st.pin_failures.remove(&conn.ip);
        }
    }
    let port = req.info.port.unwrap_or(DEFAULT_PORT);
    let https = req.info.protocol.unwrap_or_default() == Scheme::Https;
    let verified = conn.fingerprint.is_some();
    let dev = device_from(
        &req.info,
        conn.ip,
        port,
        https,
        conn.fingerprint.clone(),
        false,
    );
    let dev = svc.upsert_device(dev);
    let peer = peer_ref(&dev);

    if let Some(text) = req.message() {
        let msg = TextMessage {
            id: uuid::Uuid::new_v4().to_string(),
            device: peer.clone(),
            text: text.to_string(),
            at: now_ms(),
        };
        svc.emit(SendEvent::Message(msg));
        svc.add_message_history(&peer, text, Direction::In);
        return StatusCode::NO_CONTENT.into_response();
    }

    let (rx, id, auto, cancel) = {
        let mut st = svc.st.lock();
        if st.run.is_none() {
            return status(StatusCode::INTERNAL_SERVER_ERROR, "Not running");
        }
        if st.incoming.is_some() {
            return status(StatusCode::CONFLICT, "Blocked by another session");
        }
        let folder = st.cfg.folder.clone();
        let mut files = HashMap::new();
        for (key, f) in &req.files {
            let rel = fsutil::safe_relative(&f.file_name)
                .or_else(|| {
                    f.file_name
                        .rsplit(['/', '\\'])
                        .next()
                        .and_then(fsutil::safe_component)
                        .map(PathBuf::from)
                })
                .unwrap_or_else(|| {
                    PathBuf::from(format!("file-{}", key.chars().take(8).collect::<String>()))
                });
            files.insert(
                key.clone(),
                InFile {
                    dto: f.clone(),
                    rel,
                    token: None,
                    final_path: None,
                    busy: false,
                    done: false,
                    failed: false,
                    ranges_done: Vec::new(),
                    ranges_busy: Vec::new(),
                    received: Arc::new(AtomicU64::new(0)),
                },
            );
        }
        let (tx, rx) = tokio::sync::oneshot::channel();
        let id = uuid::Uuid::new_v4().to_string();
        let total: u64 = req.files.values().map(|f| f.size).sum();
        let enough = fsutil::free_space(&folder).is_none_or(|free| free >= total);
        let auto = verified && dev.favourite && enough;
        let cancel = CancellationToken::new();
        st.incoming = Some(Incoming {
            receiver: conn.receiver,
            id: id.clone(),
            ip: conn.ip,
            peer: peer.clone(),
            folder,
            files,
            accepted: false,
            decide: Some(tx),
            cancel: cancel.clone(),
        });
        (rx, id, auto, cancel)
    };
    let request = {
        let st = svc.st.lock();
        let Some(inc) = st.incoming.as_ref().filter(|inc| inc.id == id) else {
            return status(StatusCode::FORBIDDEN, "Request closed");
        };
        let mut r = request_of(inc);
        r.verified = verified;
        r
    };
    let decision = if auto {
        Decision::Accept(None)
    } else {
        svc.emit(SendEvent::Request(request));
        let stopped = svc.running().map(|(_, c)| c).unwrap_or_default();
        tokio::select! {
            d = rx => d.unwrap_or(Decision::Decline),
            _ = tokio::time::sleep(DECIDE_TIMEOUT) => {
                close_request(&svc, &id, "timeout");
                return status(StatusCode::FORBIDDEN, "Rejected");
            }
            _ = cancel.cancelled() => return status(StatusCode::FORBIDDEN, "Rejected"),
            _ = stopped.cancelled() => return status(StatusCode::FORBIDDEN, "Rejected"),
        }
    };
    let accepted: Option<Vec<String>> = match decision {
        Decision::Decline => {
            close_request(&svc, &id, "declined");
            return status(StatusCode::FORBIDDEN, "Rejected");
        }
        Decision::Accept(files) => files,
    };

    // Accepted: tokens for the chosen files, a transfer to show.
    let mut st = svc.st.lock();
    let Some(inc) = st.incoming.as_mut().filter(|i| i.id == id) else {
        return status(StatusCode::FORBIDDEN, "Rejected");
    };
    let mut tokens = std::collections::BTreeMap::new();
    for (key, f) in inc.files.iter_mut() {
        if accepted.as_ref().is_none_or(|list| list.contains(key)) {
            let t = uuid::Uuid::new_v4().simple().to_string();
            f.token = Some(t.clone());
            tokens.insert(key.clone(), t);
        }
    }
    if tokens.is_empty() {
        st.incoming = None;
        drop(st);
        return StatusCode::NO_CONTENT.into_response();
    }
    inc.accepted = true;
    let folder = inc.folder.clone();
    let _ = std::fs::create_dir_all(&folder);
    let mut files: Vec<FileProgress> = inc
        .files
        .iter()
        .filter(|(_, f)| f.token.is_some())
        .map(|(k, f)| FileProgress {
            id: k.clone(),
            name: f.rel.to_string_lossy().replace('\\', "/"),
            size: f.dto.size,
            done: 0,
            state: FileState::Waiting,
            path: None,
        })
        .collect();
    files.sort_by_key(|f| f.name.to_lowercase());
    let file_done: HashMap<String, Arc<AtomicU64>> = inc
        .files
        .iter()
        .filter(|(_, f)| f.token.is_some())
        .map(|(k, f)| (k.clone(), f.received.clone()))
        .collect();
    let total = files.iter().map(|f| f.size).sum();
    let count = files.len();
    files.truncate(300);
    let info = TransferInfo {
        id: id.clone(),
        direction: Direction::In,
        peer_ip: conn.ip.to_string(),
        device: peer,
        state: TransferState::Sending,
        files,
        file_count: count,
        total,
        done: 0,
        speed: 0,
        error: None,
        started_at: now_ms(),
        finished_at: None,
        fast: false,
        folder: Some(folder),
        text: None,
    };
    st.transfers.insert(
        id.clone(),
        crate::service::Transfer {
            info,
            done: Arc::new(AtomicU64::new(0)),
            file_done,
            cancel: cancel.clone(),
            last: (0, Instant::now()),
            ema: 0.0,
            remote: None,
            target: None,
        },
    );
    st.order.push(id.clone());
    drop(st);
    svc.emit_transfer(&id);
    Json(PrepareUploadResponse {
        session_id: id,
        files: tokens,
    })
    .into_response()
}

fn close_request(svc: &Svc, id: &str, reason: &str) {
    let removed = {
        let mut st = svc.st.lock();
        if st.incoming.as_ref().is_some_and(|i| i.id == id) {
            st.incoming.take()
        } else {
            None
        }
    };
    if removed.is_some() {
        svc.emit(SendEvent::RequestClosed {
            id: id.into(),
            reason: reason.into(),
        });
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct UploadQuery {
    session_id: Option<String>,
    file_id: Option<String>,
    token: Option<String>,
    offset: Option<u64>,
    length: Option<u64>,
}

/// Checks an upload against the session and returns what's needed to write it.
struct Target {
    session: String,
    file_id: String,
    final_path: PathBuf,
    size: u64,
    received: Arc<AtomicU64>,
    total: Arc<AtomicU64>,
    cancel: CancellationToken,
}

#[allow(clippy::result_large_err)]
fn claim(
    svc: &Svc,
    conn: &Conn,
    q: &UploadQuery,
    range: Option<(u64, u64)>,
) -> Result<Target, Response> {
    let (Some(session), Some(file_id), Some(token)) = (&q.session_id, &q.file_id, &q.token) else {
        return Err(status(StatusCode::BAD_REQUEST, "Missing parameters"));
    };
    let mut st = svc.st.lock();
    let total = match st.transfers.get(session) {
        Some(t) if !t.info.state.is_over() => t.done.clone(),
        _ => return Err(status(StatusCode::FORBIDDEN, "Invalid session")),
    };
    let Some(inc) = st
        .incoming
        .as_mut()
        .filter(|i| &i.id == session && i.accepted)
    else {
        return Err(status(StatusCode::FORBIDDEN, "Invalid session"));
    };
    if inc.ip != conn.ip || inc.receiver != conn.receiver {
        return Err(status(StatusCode::FORBIDDEN, "Invalid token or IP address"));
    }
    let folder = inc.folder.clone();
    let cancel = inc.cancel.clone();
    let Some(f) = inc
        .files
        .get_mut(file_id)
        .filter(|f| f.token.as_deref() == Some(token.as_str()))
    else {
        return Err(status(StatusCode::FORBIDDEN, "Invalid token or IP address"));
    };
    if f.done {
        return Err(status(StatusCode::CONFLICT, "Already received"));
    }
    match range {
        None => {
            if f.busy || !f.ranges_busy.is_empty() {
                return Err(status(StatusCode::CONFLICT, "Already receiving"));
            }
            f.busy = true;
        }
        Some((start, len)) => {
            let end = start
                .checked_add(len)
                .filter(|e| *e <= f.dto.size && len > 0);
            let Some(end) = end else {
                return Err(status(StatusCode::BAD_REQUEST, "Range outside the file"));
            };
            let overlaps = |r: &(u64, u64)| start < r.1 && r.0 < end;
            if f.busy || f.ranges_done.iter().any(overlaps) || f.ranges_busy.iter().any(overlaps) {
                return Err(status(StatusCode::CONFLICT, "Range taken"));
            }
            f.ranges_busy.push((start, end));
        }
    }
    let final_path = match &f.final_path {
        Some(p) => p.clone(),
        None => {
            let dir = match f.rel.parent() {
                Some(p) if !p.as_os_str().is_empty() => folder.join(p),
                _ => folder.clone(),
            };
            if let Err(e) = std::fs::create_dir_all(&dir) {
                tracing::warn!("send: create {}: {e}", dir.display());
                f.busy = false;
                f.ranges_busy
                    .retain(|r| Some(*r) != range.map(|(s, l)| (s, s + l)));
                return Err(status(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Cannot create the folder",
                ));
            }
            let name = f
                .rel
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "file".into());
            let p = fsutil::unique_path(&dir, &name);
            // Reserve the name at once, so two files with the same name don't pick it both.
            let _ = std::fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(fsutil::part_path(&p));
            f.final_path = Some(p.clone());
            p
        }
    };
    let size = f.dto.size;
    let received = f.received.clone();
    drop(st);
    svc.set_file_state(session, file_id, FileState::Moving, None);
    Ok(Target {
        session: session.clone(),
        file_id: file_id.clone(),
        final_path,
        size,
        received,
        total,
        cancel,
    })
}

/// The whole file in one request (what every app sends).
async fn upload(
    State(svc): State<Svc>,
    Extension(conn): Extension<Conn>,
    Query(q): Query<UploadQuery>,
    body: Body,
) -> Response {
    let t = match claim(&svc, &conn, &q, None) {
        Ok(t) => t,
        Err(r) => return r,
    };
    let part = fsutil::part_path(&t.final_path);
    let result = write_stream(&part, 0, t.size, true, body, &t).await;
    match result {
        Ok(()) => {
            {
                let mut st = svc.st.lock();
                if let Some(f) = st
                    .incoming
                    .as_mut()
                    .and_then(|i| i.files.get_mut(&t.file_id))
                {
                    f.busy = false;
                    f.ranges_done = vec![(0, t.size)];
                }
            }
            finish_file(&svc, &t).await
        }
        Err(code) => {
            fail_file(&svc, &t, code);
            status(code, "Upload failed")
        }
    }
}

/// Part of a file (Prism to Prism: several connections per file).
async fn upload_part(
    State(svc): State<Svc>,
    Extension(conn): Extension<Conn>,
    Query(q): Query<UploadQuery>,
    body: Body,
) -> Response {
    let (Some(offset), Some(length)) = (q.offset, q.length) else {
        return status(StatusCode::BAD_REQUEST, "Missing parameters");
    };
    let t = match claim(&svc, &conn, &q, Some((offset, length))) {
        Ok(t) => t,
        Err(r) => return r,
    };
    // Parts come from a Prism sending over several connections: this side says so too.
    if let Some(tr) = svc.st.lock().transfers.get_mut(&t.session) {
        tr.info.fast = true;
    }
    let part = fsutil::part_path(&t.final_path);
    let result = write_stream(&part, offset, length, false, body, &t).await;
    let range = (offset, offset + length);
    let complete = {
        let mut st = svc.st.lock();
        let Some(f) = st
            .incoming
            .as_mut()
            .and_then(|i| i.files.get_mut(&t.file_id))
        else {
            return status(StatusCode::FORBIDDEN, "Invalid session");
        };
        f.ranges_busy.retain(|r| *r != range);
        if result.is_ok() {
            f.ranges_done.push(range);
        }
        let got: u64 = f.ranges_done.iter().map(|r| r.1 - r.0).sum();
        result.is_ok() && got == f.dto.size
    };
    match result {
        Ok(()) if complete => finish_file(&svc, &t).await,
        Ok(()) => StatusCode::OK.into_response(),
        // A failed part may be sent again; the file isn't given up.
        Err(code) => {
            let got: u64 = {
                let st = svc.st.lock();
                st.incoming
                    .as_ref()
                    .and_then(|i| i.files.get(&t.file_id))
                    .map(|f| f.ranges_done.iter().map(|r| r.1 - r.0).sum())
                    .unwrap_or(0)
            };
            let before = t.received.swap(got, Ordering::Relaxed);
            t.total
                .fetch_sub(before.saturating_sub(got), Ordering::Relaxed);
            status(code, "Upload failed")
        }
    }
}

/// Writes `len` bytes of `body` at `offset`. `whole`: the file is (re)written from scratch.
async fn write_stream(
    part: &PathBuf,
    offset: u64,
    len: u64,
    whole: bool,
    body: Body,
    t: &Target,
) -> Result<(), StatusCode> {
    let mut opts = tokio::fs::OpenOptions::new();
    opts.write(true).create(true);
    if whole {
        opts.truncate(true);
    }
    let mut file = opts.open(part).await.map_err(|e| {
        tracing::warn!("send: open {}: {e}", part.display());
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    if !whole {
        // Grow the file to its size once, so parts can land anywhere.
        let current = file.metadata().await.map(|m| m.len()).unwrap_or(0);
        if current < t.size {
            file.set_len(t.size)
                .await
                .map_err(|_| StatusCode::INSUFFICIENT_STORAGE)?;
        }
        file.seek(std::io::SeekFrom::Start(offset))
            .await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    }
    let mut w = tokio::io::BufWriter::with_capacity(1 << 20, file);
    let mut stream = body.into_data_stream();
    let mut written: u64 = 0;
    loop {
        let next = tokio::select! {
            _ = t.cancel.cancelled() => return Err(StatusCode::CONFLICT),
            n = tokio::time::timeout(Duration::from_secs(60), stream.next()) => n,
        };
        let chunk = match next {
            Err(_) => return Err(StatusCode::REQUEST_TIMEOUT),
            Ok(None) => break,
            Ok(Some(Err(_))) => return Err(StatusCode::BAD_REQUEST),
            Ok(Some(Ok(c))) => c,
        };
        if written + chunk.len() as u64 > len {
            return Err(StatusCode::BAD_REQUEST);
        }
        w.write_all(&chunk).await.map_err(|e| {
            tracing::warn!("send: write {}: {e}", part.display());
            if e.raw_os_error().is_some_and(is_disk_full) {
                StatusCode::INSUFFICIENT_STORAGE
            } else {
                StatusCode::INTERNAL_SERVER_ERROR
            }
        })?;
        written += chunk.len() as u64;
        t.received.fetch_add(chunk.len() as u64, Ordering::Relaxed);
        t.total.fetch_add(chunk.len() as u64, Ordering::Relaxed);
    }
    if written != len {
        return Err(StatusCode::BAD_REQUEST);
    }
    w.flush()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(())
}

fn is_disk_full(code: i32) -> bool {
    // ENOSPC (Linux 28, macOS 28), ERROR_DISK_FULL (112) and ERROR_HANDLE_DISK_FULL (39) on Windows.
    if cfg!(windows) {
        code == 112 || code == 39
    } else {
        code == 28
    }
}

async fn finish_file(svc: &Svc, t: &Target) -> Response {
    let part = fsutil::part_path(&t.final_path);
    // The reserved name may have been taken meanwhile by something else: never overwrite.
    let mut target = t.final_path.clone();
    if target.exists() {
        let dir = target.parent().map(|p| p.to_path_buf()).unwrap_or_default();
        let name = target
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        target = fsutil::unique_path(&dir, &name);
    }
    if let Err(e) = tokio::fs::rename(&part, &target).await {
        tracing::warn!("send: rename {}: {e}", part.display());
        fail_file(svc, t, StatusCode::INTERNAL_SERVER_ERROR);
        return status(StatusCode::INTERNAL_SERVER_ERROR, "Cannot save the file");
    }
    let (from, all_over, any_failed) = {
        let mut st = svc.st.lock();
        let Some(inc) = st.incoming.as_mut() else {
            return StatusCode::OK.into_response();
        };
        if let Some(f) = inc.files.get_mut(&t.file_id) {
            f.done = true;
            f.busy = false;
            f.final_path = Some(target.clone());
        }
        let from = inc.peer.alias.clone();
        let accepted: Vec<&InFile> = inc.files.values().filter(|f| f.token.is_some()).collect();
        let all_over = accepted.iter().all(|f| f.done || f.failed);
        let any_failed = accepted.iter().any(|f| f.failed);
        (from, all_over, any_failed)
    };
    svc.set_file_state(
        &t.session,
        &t.file_id,
        FileState::Done,
        Some(target.clone()),
    );
    svc.emit(SendEvent::Received {
        transfer_id: t.session.clone(),
        path: target,
        from,
    });
    if all_over {
        end_session(svc, &t.session, any_failed);
    } else {
        svc.emit_transfer(&t.session);
    }
    StatusCode::OK.into_response()
}

fn fail_file(svc: &Svc, t: &Target, code: StatusCode) {
    let part = fsutil::part_path(&t.final_path);
    let _ = std::fs::remove_file(&part);
    let all_over = {
        let mut st = svc.st.lock();
        let Some(inc) = st.incoming.as_mut().filter(|i| i.id == t.session) else {
            return;
        };
        if let Some(f) = inc.files.get_mut(&t.file_id) {
            f.failed = true;
            f.busy = false;
            let got = f.received.swap(0, Ordering::Relaxed);
            t.total
                .fetch_sub(got.min(t.total.load(Ordering::Relaxed)), Ordering::Relaxed);
        }
        inc.files
            .values()
            .filter(|f| f.token.is_some())
            .all(|f| f.done || f.failed)
    };
    svc.set_file_state(&t.session, &t.file_id, FileState::Failed, None);
    if code == StatusCode::INSUFFICIENT_STORAGE {
        svc.set_transfer(&t.session, |tr| tr.info.error = Some("diskFull".into()));
    }
    if all_over && !t.cancel.is_cancelled() {
        end_session(svc, &t.session, true);
    } else {
        svc.emit_transfer(&t.session);
    }
}

fn end_session(svc: &Svc, id: &str, failures: bool) {
    let some_done = {
        let mut st = svc.st.lock();
        let inc = st.incoming.take_if(|i| i.id == id);
        inc.map(|i| i.files.values().any(|f| f.done))
            .unwrap_or(false)
    };
    let state = match (failures, some_done) {
        (false, _) => TransferState::Done,
        (true, true) => TransferState::Partial,
        (true, false) => TransferState::Failed,
    };
    let error = if failures {
        svc.st
            .lock()
            .transfers
            .get(id)
            .and_then(|t| t.info.error.clone())
            .or(Some("someFailed".into()))
    } else {
        None
    };
    svc.finish(id, state, error);
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct CancelQuery {
    session_id: Option<String>,
}

/// The sender gave up.
async fn cancel(
    State(svc): State<Svc>,
    Extension(conn): Extension<Conn>,
    Query(q): Query<CancelQuery>,
) -> Response {
    let inc = {
        let mut st = svc.st.lock();
        match (
            &q.session_id,
            st.incoming
                .as_ref()
                .filter(|inc| inc.receiver == conn.receiver),
        ) {
            (Some(s), Some(i)) if &i.id == s && i.ip == conn.ip => st.incoming.take(),
            // Older apps cancel without a session id.
            (None, Some(i)) if i.ip == conn.ip => st.incoming.take(),
            _ => None,
        }
    };
    if let Some(inc) = inc {
        withdraw(&svc, inc);
    }
    StatusCode::OK.into_response()
}

/// A closed receive session must not leave a pending dialog or a busy slot.
/// Ordinary connections and a newer session for the same IP are independent.
pub(crate) fn receive_ended(svc: &Svc, receiver: uuid::Uuid) {
    let inc = {
        let mut st = svc.st.lock();
        if st
            .incoming
            .as_ref()
            .is_some_and(|i| i.receiver == Some(receiver))
        {
            st.incoming.take()
        } else {
            None
        }
    };
    if let Some(inc) = inc {
        withdraw(svc, inc);
    }
}

fn withdraw(svc: &Svc, mut inc: Incoming) {
    inc.cancel.cancel();
    if let Some(d) = inc.decide.take() {
        let _ = d.send(Decision::Decline);
        svc.emit(SendEvent::RequestClosed {
            id: inc.id.clone(),
            reason: "cancelled".into(),
        });
    }
    crate::service::remove_unfinished(&inc);
    if inc.accepted {
        svc.set_transfer(&inc.id, |t| t.cancel.cancel());
        svc.finish(
            &inc.id,
            TransferState::Cancelled,
            Some("cancelledByOther".into()),
        );
    }
}
