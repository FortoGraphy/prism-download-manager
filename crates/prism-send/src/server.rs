//! The receiving side: an HTTPS server other devices register with and upload to.

use crate::fsutil;
use crate::identity::{Identity, fingerprint};
use crate::model::*;
use crate::proto::*;
use crate::service::{
    DECIDE_TIMEOUT, Decision, Ended, InFile, Incoming, Inner, Place, State as Now, Writer,
    device_from, mark_file, peer_ref, remove_unfinished, request_of,
};
use crate::unfinished::Unfinished;
use axum::body::{Body, BodyDataStream};
use axum::extract::{Extension, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use bytes::BytesMut;
use futures_util::StreamExt;
use std::collections::{HashMap, HashSet};
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::io::{AsyncSeekExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Notify, OwnedSemaphorePermit};
use tokio_rustls::TlsAcceptor;
use tokio_util::sync::CancellationToken;

type Svc = Arc<Inner>;

/// Who is on the other end of a connection.
#[derive(Clone, Debug)]
pub(crate) struct Conn {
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
    cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(TlsAcceptor::from(Arc::new(cfg)))
}

/// What everybody in the network together, and one address, may hold open here. Another Prism
/// sends over 12 connections at once.
const MAX_CONNECTIONS: usize = 64;
const MAX_PER_ADDRESS: usize = 32;
/// Failures in a row after which a socket is taken as dead (a phone's system may take it away
/// while the app sleeps) and a new one is opened.
pub(crate) const DEAD_AFTER: u32 = 20;

/// Serves connections until `cancel`; then every open connection is dropped.
pub(crate) async fn serve(
    svc: Svc,
    listener: TcpListener,
    tls: TlsAcceptor,
    router: Router,
    cancel: CancellationToken,
    reopen: Arc<Notify>,
) {
    let mut listener = Some(listener);
    let mut failures = 0;
    let mut conns = tokio::task::JoinSet::new();
    let mut from: HashMap<tokio::task::Id, IpAddr> = HashMap::new();
    loop {
        if listener.is_none() {
            listener = tokio::select! {
                _ = cancel.cancelled() => break,
                l = crate::service::listen_again(&svc) => Some(l),
            };
            failures = 0;
        }
        let Some(l) = &listener else { continue };
        let (tcp, peer) = tokio::select! {
            _ = cancel.cancelled() => break,
            _ = reopen.notified() => {
                listener = None;
                continue;
            }
            r = accept(&svc, l) => match r {
                Ok(v) => v,
                Err(e) => {
                    tracing::debug!("send accept: {e}");
                    failures += 1;
                    if failures >= DEAD_AFTER {
                        listener = None;
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    continue;
                }
            },
            Some(ended) = conns.join_next_with_id(), if !conns.is_empty() => {
                match ended {
                    Ok((id, ())) => from.remove(&id),
                    Err(e) => from.remove(&e.id()),
                };
                continue;
            }
        };
        failures = 0;
        let ip = canonical(peer.ip());
        if from.len() >= MAX_CONNECTIONS
            || from.values().filter(|a| **a == ip).count() >= MAX_PER_ADDRESS
        {
            tracing::debug!("send: too many connections, one from {ip} refused");
            continue;
        }
        let _ = tcp.set_nodelay(true);
        // A phone that left the network says nothing: without this its question would stay here.
        let _ = socket2::SockRef::from(&tcp).set_tcp_keepalive(
            &socket2::TcpKeepalive::new()
                .with_time(Duration::from_secs(20))
                .with_interval(Duration::from_secs(10)),
        );
        let tls = tls.clone();
        let router = router.clone();
        let task = conns.spawn(async move {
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
                ip,
                fingerprint: fp,
            };
            let svc = hyper_util::service::TowerToHyperService::new(router.layer(Extension(conn)));
            let io = hyper_util::rt::TokioIo::new(stream);
            if let Err(e) = hyper::server::conn::http1::Builder::new()
                .keep_alive(true)
                .timer(hyper_util::rt::TokioTimer::new())
                // A connection nobody uses gives its place to others.
                .header_read_timeout(Duration::from_secs(60))
                .serve_connection(io, svc)
                .await
            {
                tracing::debug!("send connection: {e}");
            }
        });
        from.insert(task.id(), ip);
    }
    conns.abort_all();
}

async fn accept(_svc: &Svc, l: &TcpListener) -> std::io::Result<(TcpStream, SocketAddr)> {
    #[cfg(test)]
    if _svc.broken.load(Ordering::Relaxed) {
        return Err(std::io::Error::other("the socket is dead"));
    }
    l.accept().await
}

/// IPv4 addresses seen as `::ffff:a.b.c.d` become plain `a.b.c.d`.
fn canonical(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(ip),
        v4 => v4,
    }
}

pub(crate) fn router(svc: Svc) -> Router {
    Router::new()
        .route("/api/localsend/v2/register", post(register))
        .route("/api/localsend/v1/register", post(register))
        .route("/api/localsend/v2/info", get(info))
        .route("/api/localsend/v1/info", get(info))
        .route("/api/localsend/v2/prepare-upload", post(prepare_upload))
        .route("/api/localsend/v2/upload", post(upload))
        .route("/api/localsend/v2/cancel", post(cancel))
        .route("/api/prism/v1/upload-part", post(upload_part))
        .with_state(svc)
}

fn status(code: StatusCode, msg: &str) -> Response {
    (code, Json(serde_json::json!({ "message": msg }))).into_response()
}

/// The list of thousands of files makes megabytes.
const OFFER_MAX: usize = 32 * 1024 * 1024;
/// This much is read from anybody; longer lists come one at a time.
const OFFER_FREE: usize = 256 * 1024;
/// How long a request may take to arrive.
const BODY_TIME: Duration = Duration::from_secs(120);

/// Reads the list of offered files. The permit comes with a long one: nobody fills the memory by
/// sending many of them at once.
#[allow(clippy::result_large_err)]
async fn read_offer(
    svc: &Svc,
    body: Body,
) -> Result<(BytesMut, Option<OwnedSemaphorePermit>), Response> {
    let mut stream = body.into_data_stream();
    let mut got = BytesMut::new();
    let mut permit = None;
    while let Some(chunk) = stream.next().await {
        let Ok(chunk) = chunk else {
            return Err(status(StatusCode::BAD_REQUEST, "Invalid body"));
        };
        let len = got.len() + chunk.len();
        if len > OFFER_MAX {
            return Err(status(StatusCode::PAYLOAD_TOO_LARGE, "Too many files"));
        }
        if len > OFFER_FREE && permit.is_none() {
            let busy = svc.st.lock().incoming.is_some();
            permit = svc
                .long_offer
                .clone()
                .try_acquire_owned()
                .ok()
                .filter(|_| !busy);
            if permit.is_none() {
                drop(got);
                read_away(&mut stream).await;
                return Err(blocked());
            }
        }
        got.extend_from_slice(&chunk);
    }
    Ok((got, permit))
}

/// Reads the rest without keeping it: an answer in the middle of a request would break the
/// connection, and the other device wouldn't see why it was refused.
async fn read_away(stream: &mut BodyDataStream) {
    let mut seen = 0;
    while let Some(Ok(chunk)) = stream.next().await {
        seen += chunk.len();
        if seen > OFFER_MAX {
            return;
        }
    }
}

/// The answer comes before all of the file did, and the rest isn't wanted. It's still read until
/// the sender heard that, for the same reason.
fn early(mut body: BodyDataStream, answer: Response) -> Response {
    tokio::spawn(async move {
        let rest = async { while let Some(Ok(_)) = body.next().await {} };
        let _ = tokio::time::timeout(Duration::from_secs(20), rest).await;
    });
    answer
}

fn blocked() -> Response {
    status(StatusCode::CONFLICT, "Blocked by another session")
}

async fn register(
    State(svc): State<Svc>,
    Extension(conn): Extension<Conn>,
    body: Body,
) -> Response {
    let body = tokio::time::timeout(BODY_TIME, axum::body::to_bytes(body, INTRODUCTION_MAX)).await;
    let Ok(Ok(body)) = body else {
        return status(StatusCode::PAYLOAD_TOO_LARGE, "Invalid body");
    };
    let Ok(info) = serde_json::from_slice::<DeviceInfo>(&body) else {
        return status(StatusCode::BAD_REQUEST, "Invalid body");
    };
    let port = info.port.unwrap_or(DEFAULT_PORT);
    let https = info.protocol.unwrap_or_default() == Scheme::Https;
    let d = device_from(&info, conn.ip, port, https, conn.fingerprint.clone(), false);
    svc.heard_of(d);
    let mut ours = svc.our_info(None);
    ours.port = None;
    ours.protocol = None;
    Json(ours).into_response()
}

async fn info(State(svc): State<Svc>) -> Response {
    let mut ours = svc.our_info(None);
    ours.port = None;
    ours.protocol = None;
    Json(ours).into_response()
}

#[derive(serde::Deserialize)]
struct PinQuery {
    pin: Option<String>,
}

/// The PIN, with a short lockout after repeated wrong ones.
#[allow(clippy::result_large_err)]
fn check_pin(svc: &Svc, ip: IpAddr, given: Option<&str>) -> Result<(), Response> {
    let mut st = svc.st.lock();
    let Some(pin) = st.cfg.pin.clone().filter(|p| !p.is_empty()) else {
        return Ok(());
    };
    let now = Instant::now();
    let entry = st.pin_failures.entry(ip).or_insert((0, now));
    if now.duration_since(entry.1) > Duration::from_secs(60) {
        *entry = (0, now);
    }
    if entry.0 >= 5 {
        return Err(status(StatusCode::TOO_MANY_REQUESTS, "Too many requests"));
    }
    if given != Some(pin.as_str()) {
        if given.is_some() {
            entry.0 += 1;
        }
        return Err(status(StatusCode::UNAUTHORIZED, "PIN required"));
    }
    st.pin_failures.remove(&ip);
    Ok(())
}

/// Closes the question when its sender goes away while it waits: the connection ends then, and
/// the handler with it. Does nothing once the question was answered.
struct Question<'a> {
    svc: &'a Svc,
    id: &'a str,
}

impl Drop for Question<'_> {
    fn drop(&mut self) {
        close_request(self.svc, self.id, "cancelled");
    }
}

async fn prepare_upload(
    State(svc): State<Svc>,
    Extension(conn): Extension<Conn>,
    Query(q): Query<PinQuery>,
    body: Body,
) -> Response {
    let read = async {
        // Who isn't let in doesn't get to fill the memory either.
        if let Err(refused) = check_pin(&svc, conn.ip, q.pin.as_deref()) {
            read_away(&mut body.into_data_stream()).await;
            return Err(refused);
        }
        read_offer(&svc, body).await
    };
    let (req, permit) = match tokio::time::timeout(BODY_TIME, read).await {
        Ok(Ok((body, permit))) => (
            serde_json::from_slice::<PrepareUploadRequest>(&body),
            permit,
        ),
        Ok(Err(refused)) => return refused,
        Err(_) => return status(StatusCode::REQUEST_TIMEOUT, "Too slow"),
    };
    let Ok(req) = req else {
        return status(StatusCode::BAD_REQUEST, "Invalid body");
    };
    if req.files.is_empty() {
        return status(
            StatusCode::BAD_REQUEST,
            "Request must contain at least one file",
        );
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

    let mut text = req.message().map(str::to_string);
    if let Some(t) = &text
        && !svc.st.lock().cfg.ask_before_text
    {
        if dev.favourite || svc.text_allowed(conn.ip) {
            svc.message(uuid::Uuid::new_v4().to_string(), &peer, t);
            return StatusCode::NO_CONTENT.into_response();
        }
        // One text after another: the next one asks, like a file.
        text = None;
    }

    let id = uuid::Uuid::new_v4().to_string();
    let _question = Question { svc: &svc, id: &id };
    end_abandoned(&svc, conn.ip, &peer).await;
    // Asking the disk may take a while: not while everybody waits for the lock.
    let folder = svc.st.lock().cfg.folder.clone();
    let at = folder.clone();
    let free = tokio::task::spawn_blocking(move || fsutil::free_space(&at)).await;
    let free = free.unwrap_or_default();
    let (rx, auto, cancel, request) = {
        let mut st = svc.st.lock();
        if st.run.is_none() {
            return status(StatusCode::INTERNAL_SERVER_ERROR, "Not running");
        }
        if st.incoming.is_some() {
            return blocked();
        }
        let total = req
            .files
            .values()
            .fold(0u64, |a, f| a.saturating_add(f.size));
        let files = if text.is_some() {
            HashMap::new()
        } else {
            req.files
                .into_iter()
                .map(|(id, f)| {
                    let f = in_file(&id, f);
                    (id, f)
                })
                .collect()
        };
        let (tx, rx) = tokio::sync::oneshot::channel();
        let enough = free.is_none_or(|free| free >= total);
        let trusted = verified && dev.favourite && !st.cfg.always_ask;
        let auto = trusted && enough && text.is_none();
        let cancel = CancellationToken::new();
        let inc = Incoming {
            id: id.clone(),
            ip: conn.ip,
            peer: peer.clone(),
            verified,
            sends_again: req.info.sends_again(),
            unfinished: Unfinished::new(&st.cfg.data_dir, &folder, &id),
            folder: folder.clone(),
            free,
            files,
            text: text.clone(),
            accepted: false,
            left: 0,
            quiet_since: Instant::now(),
            arrived: (0, Instant::now()),
            decide: Some(tx),
            cancel: cancel.clone(),
        };
        let request = request_of(&inc);
        st.incoming = Some(inc);
        (rx, auto, cancel, request)
    };
    drop(permit);
    let decision = if auto {
        Decision::Accept(HashSet::new())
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
    let skip = match decision {
        Decision::Decline => {
            close_request(&svc, &id, "declined");
            return status(StatusCode::FORBIDDEN, "Rejected");
        }
        Decision::Accept(skip) => skip,
    };
    if let Some(text) = text {
        if svc.st.lock().incoming.take_if(|i| i.id == id).is_none() {
            return status(StatusCode::FORBIDDEN, "Rejected");
        }
        svc.message(id.clone(), &peer, &text);
        return StatusCode::NO_CONTENT.into_response();
    }

    // The folder can be opened from the first moment. Files that don't get in say why.
    let at = folder.clone();
    let _ = tokio::task::spawn_blocking(move || std::fs::create_dir_all(at)).await;
    // Accepted: tokens for the chosen files, a transfer to show.
    let mut st = svc.st.lock();
    let Some(inc) = st.incoming.as_mut().filter(|i| i.id == id) else {
        return status(StatusCode::FORBIDDEN, "Rejected");
    };
    let mut tokens = std::collections::BTreeMap::new();
    for (key, f) in inc.files.iter_mut().filter(|(key, _)| !skip.contains(*key)) {
        let t = uuid::Uuid::new_v4().simple().to_string();
        f.token = Some(t.clone());
        tokens.insert(key.clone(), t);
    }
    if tokens.is_empty() {
        st.incoming = None;
        return StatusCode::NO_CONTENT.into_response();
    }
    inc.accepted = true;
    inc.left = tokens.len();
    inc.quiet_since = Instant::now();
    inc.arrived.1 = Instant::now();
    let mut files: Vec<FileProgress> = inc
        .files
        .iter()
        .filter(|(_, f)| f.token.is_some())
        .map(|(k, f)| FileProgress {
            id: k.clone(),
            name: f.name(),
            size: f.size,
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
    let total = files.iter().fold(0u64, |a, f| a.saturating_add(f.size));
    let count = files.len();
    files.truncate(300);
    let info = TransferInfo {
        id: id.clone(),
        direction: Direction::In,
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
        session_id: id.clone(),
        files: tokens,
    })
    .into_response()
}

/// An offered file under a name that is safe here.
fn in_file(key: &str, f: FileDto) -> InFile {
    let rel = fsutil::safe_relative(&f.file_name)
        .or_else(|| {
            f.file_name
                .rsplit(['/', '\\'])
                .next()
                .and_then(fsutil::safe_component)
                .map(PathBuf::from)
        })
        .unwrap_or_else(|| {
            let id: String = key.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
            PathBuf::from(format!("file-{}", id.get(..8).unwrap_or(&id)))
        });
    InFile {
        rel,
        size: f.size,
        // Real ones are short ("image/jpeg"), and the screen gets them all.
        file_type: f.file_type.chars().take(128).collect(),
        token: None,
        place: Place::default(),
        writers: Vec::new(),
        done: false,
        failed: false,
        ranges_done: Vec::new(),
        received: Arc::new(AtomicU64::new(0)),
    }
}

/// A device that offers something new while nothing has come of its last transfer for a while
/// gave that one up; its word about it got lost with the network.
async fn end_abandoned(svc: &Svc, ip: IpAddr, peer: &PeerRef) {
    // Nothing is connected for it, though this offer shows that the network works.
    const STILL: Duration = Duration::from_secs(8);
    // Longer than the sender itself waits for the network.
    const STILL_CONNECTED: Duration = Duration::from_secs(35);
    let old = {
        let st = svc.st.lock();
        st.incoming
            .as_ref()
            .filter(|i| i.accepted && i.ip == ip && i.peer.id == peer.id)
            .filter(|i| {
                let mut writers = i.files.values().flat_map(|f| &f.writers).peekable();
                let limit = match writers.peek() {
                    None => STILL,
                    Some(_) => STILL_CONNECTED,
                };
                // What came whole is only being put in its place.
                i.arrived.1.elapsed() > limit && !writers.any(|w| w.ending)
            })
            .map(|i| i.id.clone())
    };
    if let Some(id) = old {
        tracing::info!("send: a new transfer takes the place of one that stands still");
        end_session(svc, &id, "connectionLost").await;
    }
}

/// Takes back a question that wasn't answered yet.
fn close_request(svc: &Svc, id: &str, reason: &str) {
    let open = svc
        .st
        .lock()
        .incoming
        .take_if(|i| i.id == id && !i.accepted);
    if open.is_some() {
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

/// One upload: where it goes and what it counts into.
#[derive(Clone)]
struct Target {
    /// Among the writers of its file.
    writer: u64,
    session: String,
    file_id: String,
    /// The sending device's name.
    from: String,
    /// The bytes of the file it brings.
    range: (u64, u64),
    /// All of them in one piece, written from the start.
    whole: bool,
    size: u64,
    folder: PathBuf,
    rel: PathBuf,
    unfinished: Unfinished,
    place: Place,
    received: Arc<AtomicU64>,
    total: Arc<AtomicU64>,
    /// The session is over.
    cancel: CancellationToken,
    /// The sender began this one anew.
    stop: CancellationToken,
}

/// Why an upload didn't work out.
struct Fail {
    code: StatusCode,
    /// The code this device's user sees; nothing when the sender is the one to say something.
    why: Option<&'static str>,
    /// The connection broke, so the sender may be about to try again.
    broke: bool,
}

impl Fail {
    fn answer(code: StatusCode) -> Self {
        Self {
            code,
            why: None,
            broke: false,
        }
    }

    fn broken(code: StatusCode) -> Self {
        Self {
            broke: true,
            ..Self::answer(code)
        }
    }

    /// The file can't be made or written here.
    fn disk(e: &io::Error) -> Self {
        let full = e.kind() == io::ErrorKind::StorageFull
            || e.kind() == io::ErrorKind::QuotaExceeded
            || e.raw_os_error().is_some_and(is_disk_full);
        let (code, why) = match full {
            true => (StatusCode::INSUFFICIENT_STORAGE, "diskFull"),
            false => (StatusCode::INTERNAL_SERVER_ERROR, "cannotSave"),
        };
        Self {
            why: Some(why),
            ..Self::answer(code)
        }
    }
}

fn is_disk_full(code: i32) -> bool {
    // ENOSPC (Linux 28, macOS 28), ERROR_DISK_FULL (112) and ERROR_HANDLE_DISK_FULL (39) on Windows.
    if cfg!(windows) {
        code == 112 || code == 39
    } else {
        code == 28
    }
}

/// Checks an upload against the session and makes it a writer of its file. The error is the
/// answer when there is nothing to write, also "it's here already": the sender asks again when
/// it didn't hear that the first time.
///
/// While an older upload has the same bytes, its connection is dead or the sender wouldn't send
/// them again: it's told to stop, and this one waits until it did.
#[allow(clippy::result_large_err)]
async fn claim(
    svc: &Svc,
    conn: &Conn,
    q: &UploadQuery,
    range: Option<(u64, u64)>,
) -> Result<Target, Response> {
    let (Some(session), Some(file_id), Some(token)) = (&q.session_id, &q.file_id, &q.token) else {
        return Err(status(StatusCode::BAD_REQUEST, "Missing parameters"));
    };
    let over = || status(StatusCode::FORBIDDEN, "Invalid session");
    let refused = || status(StatusCode::FORBIDDEN, "Invalid token or IP address");
    let here = || status(StatusCode::OK, "Already received");
    loop {
        // Before looking: an upload that ends right after that is heard too.
        let mut freed = std::pin::pin!(svc.freed.notified());
        freed.as_mut().enable();
        let cancel = {
            let mut st = svc.st.lock();
            if let Some(e) = st.ended.iter().find(|e| e.id == *session) {
                let known = e.ip == conn.ip && e.done.get(file_id) == Some(token);
                return Err(if known { here() } else { over() });
            }
            let Now {
                incoming,
                transfers,
                ..
            } = &mut *st;
            let transfer = transfers.get_mut(session);
            let Some(transfer) = transfer.filter(|t| !t.info.state.is_over()) else {
                return Err(over());
            };
            let total = transfer.done.clone();
            let Some(inc) = incoming.as_mut().filter(|i| &i.id == session && i.accepted) else {
                return Err(over());
            };
            if inc.ip != conn.ip {
                return Err(refused());
            }
            let Some(f) = inc
                .files
                .get_mut(file_id)
                .filter(|f| f.token.as_deref() == Some(token.as_str()))
            else {
                return Err(refused());
            };
            let (start, end) = match range {
                None => (0, f.size),
                Some((start, len)) => {
                    match start.checked_add(len).filter(|e| *e <= f.size && len > 0) {
                        Some(end) => (start, end),
                        None => {
                            return Err(status(StatusCode::BAD_REQUEST, "Range outside the file"));
                        }
                    }
                }
            };
            if f.done {
                return Err(here());
            }
            let whole = range.is_none();
            let overlaps = |r: &(u64, u64)| start < r.1 && r.0 < end;
            if !whole {
                if f.ranges_done.iter().any(|r| r.0 <= start && end <= r.1) {
                    return Err(here());
                }
                if f.ranges_done.iter().any(overlaps) {
                    return Err(status(StatusCode::CONFLICT, "Range taken"));
                }
            }
            let mut free = true;
            for w in &f.writers {
                if whole || w.whole || overlaps(&w.range) {
                    free = false;
                    if !w.ending {
                        w.stop.cancel();
                    }
                }
            }
            if free {
                static WRITERS: AtomicU64 = AtomicU64::new(0);
                let writer = WRITERS.fetch_add(1, Ordering::Relaxed);
                let stop = CancellationToken::new();
                f.writers.push(Writer {
                    id: writer,
                    range: (start, end),
                    whole,
                    stop: stop.clone(),
                    ending: false,
                });
                if whole {
                    // Written from its start: the parts that came don't count any more.
                    f.ranges_done.clear();
                    take_back(&total, f.received.swap(0, Ordering::Relaxed));
                }
                // A file that broke off is sent again.
                if std::mem::take(&mut f.failed) {
                    inc.left += 1;
                    let counters = &mut transfer.file_done;
                    counters.insert(file_id.clone(), f.received.clone());
                }
                let t = Target {
                    writer,
                    session: session.clone(),
                    file_id: file_id.clone(),
                    from: inc.peer.alias.clone(),
                    range: (start, end),
                    whole,
                    size: f.size,
                    folder: inc.folder.clone(),
                    rel: f.rel.clone(),
                    unfinished: inc.unfinished.clone(),
                    place: f.place.clone(),
                    received: f.received.clone(),
                    total,
                    cancel: inc.cancel.clone(),
                    stop,
                };
                mark_file(&mut st, session, file_id, FileState::Moving, None);
                return Ok(t);
            }
            inc.cancel.clone()
        };
        tokio::select! {
            _ = freed => {}
            _ = cancel.cancelled() => return Err(over()),
        }
    }
}

/// Makes the file's folder and takes a free name in it, also from other files that arrive at the
/// same moment.
fn take_place(folder: &Path, rel: &Path, unfinished: &Unfinished) -> io::Result<PathBuf> {
    let dir = match rel.parent() {
        Some(p) if !p.as_os_str().is_empty() => folder.join(p),
        _ => folder.to_path_buf(),
    };
    std::fs::create_dir_all(&dir)?;
    let name = rel.file_name().unwrap_or(rel.as_os_str());
    loop {
        let path = fsutil::unique_path(&dir, &name.to_string_lossy());
        let part = fsutil::part_path(&path);
        unfinished.note(&part);
        let mut new = std::fs::OpenOptions::new();
        match new.write(true).create_new(true).open(&part) {
            Ok(_) => return Ok(path),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && part.exists() => {}
            Err(e) => return Err(e),
        }
    }
}

/// Writes what comes and deals with its end. On its own: when the connection breaks, the handler
/// ends with it, but the file must still be given up (or finished) properly.
async fn receive(svc: Svc, t: Target, mut body: BodyDataStream) -> Response {
    let (s, u) = (svc.clone(), t.clone());
    let work = tokio::spawn(async move {
        let r = write_stream(&mut body, &u).await;
        let failed = r.is_err();
        let answer = match u.whole {
            true => match r {
                Ok(()) => finish_file(&s, &u).await,
                Err(fail) => fail_file(&s, &u, fail).await,
            },
            false => part_over(&s, &u, r).await,
        };
        match failed {
            true => early(body, answer),
            false => answer,
        }
    });
    match work.await {
        Ok(r) => r,
        Err(e) => {
            tracing::error!("send: an upload ended early: {e}");
            fail_file(&svc, &t, Fail::answer(StatusCode::INTERNAL_SERVER_ERROR)).await
        }
    }
}

/// The whole file in one request (what every app sends).
async fn upload(
    State(svc): State<Svc>,
    Extension(conn): Extension<Conn>,
    Query(q): Query<UploadQuery>,
    body: Body,
) -> Response {
    let body = body.into_data_stream();
    match claim(&svc, &conn, &q, None).await {
        Ok(t) => receive(svc, t, body).await,
        Err(r) => early(body, r),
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
    let body = body.into_data_stream();
    let t = match claim(&svc, &conn, &q, Some((offset, length))).await {
        Ok(t) => t,
        Err(r) => return early(body, r),
    };
    // Parts come from a Prism sending over several connections: this side says so too.
    if let Some(tr) = svc.st.lock().transfers.get_mut(&t.session) {
        tr.info.fast = true;
    }
    receive(svc, t, body).await
}

/// The end of a part. The last one makes the file whole; one that broke off may be sent again
/// and doesn't cost the file.
async fn part_over(svc: &Svc, t: &Target, r: Result<(), Fail>) -> Response {
    enum Next {
        Whole,
        More,
        Gone,
    }
    let next = {
        let mut st = svc.st.lock();
        // Not a file that was begun anew meanwhile.
        match session_file(&mut st, t).filter(|f| Arc::ptr_eq(&f.place, &t.place)) {
            None => Next::Gone,
            Some(f) => {
                if r.is_ok() {
                    f.ranges_done.push(t.range);
                }
                let got: u64 = f.ranges_done.iter().map(|r| r.1 - r.0).sum();
                if r.is_ok() && got == f.size {
                    for w in f.writers.iter_mut().filter(|w| w.id == t.writer) {
                        w.ending = true;
                    }
                    Next::Whole
                } else {
                    f.writers.retain(|w| w.id != t.writer);
                    Next::More
                }
            }
        }
    };
    match next {
        Next::Whole => return finish_file(svc, t).await,
        Next::Gone => {
            remove_part(svc, t).await;
            return status(StatusCode::FORBIDDEN, "Invalid session");
        }
        Next::More => svc.freed.notify_waiters(),
    }
    match r {
        Ok(()) => StatusCode::OK.into_response(),
        Err(fail) => {
            if let Some(why) = fail.why {
                svc.set_transfer(&t.session, |tr| tr.info.error = Some(why.into()));
            }
            status(fail.code, "Upload failed")
        }
    }
}

/// The file in its session, unless that is over: another one may be running meanwhile, with
/// another file under the same id.
fn session_file<'a>(st: &'a mut Now, t: &Target) -> Option<&'a mut InFile> {
    st.incoming
        .as_mut()
        .filter(|i| i.id == t.session)?
        .files
        .get_mut(&t.file_id)
}

/// Writes the body to its place in the file. When it fails, what it counted doesn't count any
/// more, and nothing of it is written later.
async fn write_stream(body: &mut BodyDataStream, t: &Target) -> Result<(), Fail> {
    let mut written = 0;
    let r = write_body(body, t, &mut written).await;
    if r.is_err() {
        take_back(&t.received, written);
        take_back(&t.total, written);
    }
    r
}

fn take_back(counter: &AtomicU64, bytes: u64) {
    let mut now = counter.load(Ordering::Relaxed);
    let (ok, no) = (Ordering::Relaxed, Ordering::Relaxed);
    while let Err(n) = counter.compare_exchange(now, now.saturating_sub(bytes), ok, no) {
        now = n;
    }
}

async fn write_body(body: &mut BodyDataStream, t: &Target, written: &mut u64) -> Result<(), Fail> {
    let place = t.place.get_or_try_init(|| async {
        let (folder, rel, unfinished) = (t.folder.clone(), t.rel.clone(), t.unfinished.clone());
        tokio::task::spawn_blocking(move || take_place(&folder, &rel, &unfinished))
            .await
            .map_err(io::Error::other)?
    });
    let failed = |what: &str, e: &io::Error| {
        tracing::warn!("send: {what} {}: {e}", t.folder.join(&t.rel).display());
        Fail::disk(e)
    };
    let place = place.await.map_err(|e| failed("make", &e))?;
    let part = fsutil::part_path(place);
    let mut opts = tokio::fs::OpenOptions::new();
    let mut file = opts
        .write(true)
        .create(true)
        .truncate(false)
        .open(&part)
        .await
        .map_err(|e| failed("open", &e))?;
    // Before anything is changed: a session that is over lost its names, and the next one may
    // have taken this one.
    if t.cancel.is_cancelled() {
        return Err(Fail::answer(StatusCode::FORBIDDEN));
    }
    let (start, end) = t.range;
    if t.whole {
        file.set_len(0).await.map_err(|e| failed("write", &e))?;
    } else {
        // Grow the file to its size once, so parts can land anywhere.
        let current = file.metadata().await.map_or(0, |m| m.len());
        if current < t.size {
            let grown = file.set_len(t.size).await;
            grown.map_err(|e| failed("write", &e))?;
        }
        let there = file.seek(io::SeekFrom::Start(start)).await;
        there.map_err(|e| failed("write", &e))?;
    }
    let mut w = tokio::io::BufWriter::with_capacity(1 << 20, file);
    let r = async {
        loop {
            let next = tokio::select! {
                biased;
                _ = t.cancel.cancelled() => return Err(Fail::answer(StatusCode::FORBIDDEN)),
                _ = t.stop.cancelled() => return Err(Fail::answer(StatusCode::CONFLICT)),
                n = tokio::time::timeout(Duration::from_secs(60), body.next()) => n,
            };
            let chunk = match next {
                Err(_) => return Err(Fail::broken(StatusCode::REQUEST_TIMEOUT)),
                Ok(None) => break,
                Ok(Some(Err(_))) => return Err(Fail::broken(StatusCode::BAD_REQUEST)),
                Ok(Some(Ok(c))) => c,
            };
            if *written + chunk.len() as u64 > end - start {
                return Err(Fail::answer(StatusCode::BAD_REQUEST));
            }
            w.write_all(&chunk).await.map_err(|e| failed("write", &e))?;
            *written += chunk.len() as u64;
            t.received.fetch_add(chunk.len() as u64, Ordering::Relaxed);
            t.total.fetch_add(chunk.len() as u64, Ordering::Relaxed);
        }
        if *written != end - start {
            return Err(Fail::answer(StatusCode::BAD_REQUEST));
        }
        w.flush().await.map_err(|e| failed("write", &e))
    }
    .await;
    if r.is_err() {
        // The last piece may still be on its way to the disk: the next upload of the file waits.
        let _ = w.get_mut().flush().await;
    }
    drop(w);
    // A phone's full storage takes what doesn't fit and loses it without a word.
    r.and_then(|()| prism_engine::nothing_lost(&part).map_err(|e| failed("write", &e)))
}

/// Everything is here: the file gets its name.
async fn finish_file(svc: &Svc, t: &Target) -> Response {
    let moved = {
        if let Some(f) = session_file(&mut svc.st.lock(), t) {
            for w in f.writers.iter_mut().filter(|w| w.id == t.writer) {
                w.ending = true;
            }
        }
        let place = t.place.get().cloned().unwrap_or_default();
        let name = move || fsutil::give_name(&fsutil::part_path(&place), &place);
        tokio::task::spawn_blocking(name).await
    };
    let target = match moved.unwrap_or_else(|e| Err(io::Error::other(e))) {
        Ok(target) => target,
        Err(e) => {
            tracing::warn!("send: a whole file can't get its name: {e}");
            return fail_file(svc, t, Fail::disk(&e)).await;
        }
    };
    // Before the sender hears that it's here: a list slower than the network slows the sender
    // down, and no file is missed. Also when the transfer was cancelled just now: the file is whole.
    svc.received(&target, &t.from).await;
    let all_over = {
        let mut st = svc.st.lock();
        let known = session_file(&mut st, t).map(|f| {
            f.done = true;
            f.writers.retain(|w| w.id != t.writer);
        });
        mark_file(
            &mut st,
            &t.session,
            &t.file_id,
            FileState::Done,
            Some(target.clone()),
        );
        known.map(|()| one_less(&mut st))
    };
    svc.freed.notify_waiters();
    svc.emit(SendEvent::Received {
        transfer_id: t.session.clone(),
        path: target,
        from: t.from.clone(),
    });
    match all_over {
        Some(true) => end_session(svc, &t.session, "someFailed").await,
        // The next tick reports it.
        Some(false) => {}
        None => svc.emit_transfer(&t.session),
    }
    StatusCode::OK.into_response()
}

/// One accepted file is over; `true` when nothing is to come any more. What only broke off may
/// come again and still has its counter ([`fail_file`]): when nothing else is left, the session
/// waits for it a while longer (`Inner::tick`).
fn one_less(st: &mut Now) -> bool {
    let Some(i) = &mut st.incoming else {
        return false;
    };
    i.quiet_since = Instant::now();
    i.left = i.left.saturating_sub(1);
    let transfer = st.transfers.get(&i.id);
    let counted = |id| transfer.is_some_and(|t| t.file_done.contains_key(id));
    i.left == 0 && !i.files.iter().any(|(id, f)| f.failed && counted(id))
}

/// Removes an upload's piece, unless the running session took its name over.
async fn remove_part(svc: &Svc, t: &Target) {
    let Some(place) = t.place.get().cloned() else {
        return;
    };
    let taken = svc.st.lock().incoming.as_ref().is_some_and(|i| {
        i.id != t.session
            && i.files
                .values()
                .any(|f| !f.done && f.place.get() == Some(&place))
    });
    if !taken {
        let gone = move || std::fs::remove_file(fsutil::part_path(&place));
        let _ = tokio::task::spawn_blocking(gone).await;
    }
}

/// The file isn't here, and what there is of it goes. Its session ends when it was the last one,
/// but not at once when only its connection broke and the sender tries again. A file that isn't
/// waited for loses its counter.
async fn fail_file(svc: &Svc, t: &Target, fail: Fail) -> Response {
    let answer = status(fail.code, "Upload failed");
    let begun_anew = {
        let mut st = svc.st.lock();
        let writer =
            session_file(&mut st, t).and_then(|f| f.writers.iter_mut().find(|w| w.id == t.writer));
        writer.is_some_and(|w| {
            // From here on a newer upload waits for the end of this one.
            w.ending = true;
            w.stop.is_cancelled()
        })
    };
    if !begun_anew {
        remove_part(svc, t).await;
    }
    let all_over = {
        let mut st = svc.st.lock();
        let Some(f) = session_file(&mut st, t) else {
            return answer;
        };
        let before = f.writers.len();
        f.writers.retain(|w| w.id != t.writer);
        if f.writers.len() == before || begun_anew {
            // Its end was dealt with, or a newer one writes the same file now.
            false
        } else {
            f.failed = true;
            // What came is gone, and so is its hold on the name.
            f.ranges_done.clear();
            f.place = Place::default();
            take_back(&t.total, f.received.swap(0, Ordering::Relaxed));
            let again = fail.broke && st.incoming.as_ref().is_some_and(|i| i.sends_again);
            if let Some(tr) = st.transfers.get_mut(&t.session) {
                if !again {
                    tr.file_done.remove(&t.file_id);
                }
                if let Some(why) = fail.why {
                    tr.info.error = Some(why.into());
                }
            }
            mark_file(&mut st, &t.session, &t.file_id, FileState::Failed, None);
            one_less(&mut st)
        }
    };
    svc.freed.notify_waiters();
    if all_over && !t.cancel.is_cancelled() {
        end_session(svc, &t.session, "someFailed").await;
    }
    answer
}

/// Ends a session: what isn't here now won't come any more. `why`: said when something is missing
/// and nothing better is known.
pub(crate) async fn end_session(svc: &Inner, id: &str, why: &str) {
    let inc = {
        let mut st = svc.st.lock();
        let Some(inc) = st.incoming.take_if(|i| i.id == id) else {
            return;
        };
        let done = inc.files.iter().filter(|(_, f)| f.done);
        let done = done.filter_map(|(id, f)| Some((id.clone(), f.token.clone()?)));
        let ended = Ended {
            id: inc.id.clone(),
            ip: inc.ip,
            done: done.collect(),
            at: Instant::now(),
        };
        st.ended.insert(0, ended);
        st.ended.truncate(4);
        inc
    };
    inc.cancel.cancel();
    let accepted = || inc.files.values().filter(|f| f.token.is_some());
    let missing = accepted().any(|f| !f.done);
    let some_done = accepted().any(|f| f.done);
    remove_unfinished(inc).await;
    let mut error = None;
    if let Some(t) = svc.st.lock().transfers.get_mut(id) {
        for f in &mut t.info.files {
            if f.state != FileState::Done {
                f.state = FileState::Failed;
            }
        }
        error = t.info.error.clone();
    }
    let state = match (missing, some_done) {
        (false, _) => TransferState::Done,
        (true, true) => TransferState::Partial,
        (true, false) => TransferState::Failed,
    };
    let error = missing.then(|| error.unwrap_or_else(|| why.into()));
    svc.finish(id, state, error);
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct CancelQuery {
    session_id: Option<String>,
    /// From a Prism: nobody cancelled, the rest just couldn't be sent.
    unsent: Option<bool>,
}

/// The sender gave up.
async fn cancel(
    State(svc): State<Svc>,
    Extension(conn): Extension<Conn>,
    Query(q): Query<CancelQuery>,
) -> Response {
    // Older apps cancel without a session id.
    let theirs = |i: &Incoming| i.ip == conn.ip && q.session_id.as_ref().is_none_or(|s| *s == i.id);
    if q.unsent == Some(true) {
        let id = {
            let st = svc.st.lock();
            let inc = st.incoming.as_ref().filter(|i| i.accepted && theirs(i));
            inc.map(|i| i.id.clone())
        };
        if let Some(id) = id {
            end_session(&svc, &id, "someFailed").await;
            return StatusCode::OK.into_response();
        }
    }
    let inc = svc.st.lock().incoming.take_if(|i| theirs(i));
    if let Some(mut inc) = inc {
        inc.cancel.cancel();
        if let Some(d) = inc.decide.take() {
            let _ = d.send(Decision::Decline);
            svc.emit(SendEvent::RequestClosed {
                id: inc.id.clone(),
                reason: "cancelled".into(),
            });
        }
        let (id, accepted) = (inc.id.clone(), inc.accepted);
        remove_unfinished(inc).await;
        if accepted {
            svc.set_transfer(&id, |t| t.cancel.cancel());
            svc.finish(
                &id,
                TransferState::Cancelled,
                Some("cancelledByOther".into()),
            );
        }
    }
    StatusCode::OK.into_response()
}

#[cfg(test)]
mod place_tests {
    use super::*;

    /// A phone keeps the name of a file that is gone, and gives it to nobody.
    #[test]
    fn a_name_nobody_can_have_gets_a_number() {
        let dir = tempfile::tempdir().unwrap();
        for kind in [
            io::ErrorKind::PermissionDenied,
            io::ErrorKind::AlreadyExists,
        ] {
            let place = dir.path().join(format!("{kind:?}.txt"));
            prism_engine::pretend::held(&place, kind);
            std::fs::write(fsutil::part_path(&place), b"received").unwrap();
            let got = fsutil::give_name(&fsutil::part_path(&place), &place).unwrap();
            assert_eq!(got, dir.path().join(format!("{kind:?} (1).txt")));
            assert_eq!(std::fs::read(&got).unwrap(), b"received");
        }
    }

    /// Another program saves a file of the same name at the very moment a received one gets it.
    #[test]
    fn a_file_made_at_the_same_moment_is_not_written_over() {
        let dir = tempfile::tempdir().unwrap();
        for n in 0..400 {
            let place = dir.path().join(format!("{n}.txt"));
            std::fs::write(fsutil::part_path(&place), b"received").unwrap();
            let both = std::sync::Barrier::new(2);
            let theirs = std::thread::scope(|s| {
                let other = s.spawn(|| {
                    both.wait();
                    (0..n % 40).for_each(|_| std::hint::spin_loop());
                    let mut new = std::fs::OpenOptions::new();
                    new.write(true).create_new(true).open(&place).is_ok()
                });
                both.wait();
                let got = fsutil::give_name(&fsutil::part_path(&place), &place).unwrap();
                assert_eq!(std::fs::read(&got).unwrap(), b"received");
                other.join().unwrap().then_some(got)
            });
            if let Some(got) = theirs {
                assert_ne!(got, place, "try {n}");
                assert_eq!(std::fs::read(&place).unwrap(), b"", "try {n}");
            }
        }
    }
}
