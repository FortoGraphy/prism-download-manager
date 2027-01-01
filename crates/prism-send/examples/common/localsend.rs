//! A stand-in for another app of the LocalSend protocol, written after its public description
//! (https://github.com/localsend/protocol) and not after Prism's own code: what the two disagree
//! about shows up here. It listens on 127.0.0.1 and doesn't look for devices.

use axum::extract::{Extension, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use futures_util::StreamExt;
use prism_send::identity::{Identity, fingerprint};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::AsyncWriteExt;

const API: &str = "/api/localsend/v2";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Yes,
    No,
    /// Only every second file.
    Some,
    /// Nobody looks at the screen.
    Never,
}

pub struct Options {
    pub alias: String,
    pub port: u16,
    pub folder: PathBuf,
    /// Encryption can be turned off in LocalSend.
    pub https: bool,
    /// Newer versions show their certificate when they send, older ones don't.
    pub shows_certificate: bool,
}

struct Session {
    id: String,
    ip: IpAddr,
    /// id → name, size, token, SHA-256, arrived
    files: HashMap<String, (String, u64, String, Option<String>, bool)>,
}

struct Inner {
    alias: String,
    port: u16,
    https: bool,
    folder: PathBuf,
    fingerprint: String,
    http: reqwest::Client,
    pin: Mutex<Option<String>>,
    wrong_pins: Mutex<HashMap<IpAddr, u32>>,
    answer: Mutex<(Answer, Duration)>,
    session: Mutex<Option<Session>>,
    say: Box<dyn Fn(Value) + Send + Sync>,
}

/// The running app.
#[derive(Clone)]
pub struct LocalSend(Arc<Inner>);

type Files = Vec<(String, Source, Value)>;

#[derive(Clone)]
enum Source {
    Path(PathBuf),
    Text(String),
}

impl LocalSend {
    /// `say` hears everything that happens.
    pub async fn start(
        o: Options,
        say: impl Fn(Value) + Send + Sync + 'static,
    ) -> anyhow::Result<Self> {
        std::fs::create_dir_all(&o.folder)?;
        let identity = Identity::load_or_create(&o.folder.join(".localsend"))?;
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", o.port)).await?;
        let mut http = reqwest::Client::builder()
            .danger_accept_invalid_certs(true)
            .no_proxy()
            .tls_info(true)
            .http1_only()
            .connect_timeout(Duration::from_secs(5));
        if o.shows_certificate {
            http = http.identity(reqwest::Identity::from_pem(
                identity.pem_bundle().as_bytes(),
            )?);
        }
        let app = Self(Arc::new(Inner {
            alias: o.alias,
            port: listener.local_addr()?.port(),
            https: o.https,
            folder: o.folder,
            fingerprint: match o.https {
                true => identity.fingerprint.clone(),
                false => uuid::Uuid::new_v4().to_string(),
            },
            http: http.build()?,
            pin: Mutex::default(),
            wrong_pins: Mutex::default(),
            answer: Mutex::new((Answer::Yes, Duration::ZERO)),
            session: Mutex::default(),
            say: Box::new(say),
        }));
        let router = axum::Router::new()
            .route(&format!("{API}/info"), get(info))
            .route(&format!("{API}/register"), post(register))
            .route(&format!("{API}/prepare-upload"), post(prepare_upload))
            .route(&format!("{API}/upload"), post(upload))
            .route(&format!("{API}/cancel"), post(cancel))
            .layer(axum::extract::DefaultBodyLimit::disable())
            .with_state(app.clone());
        let tls = o.https.then(|| tls(&identity)).transpose()?;
        tokio::spawn(serve(listener, tls, router));
        Ok(app)
    }

    pub fn port(&self) -> u16 {
        self.0.port
    }

    /// As the protocol names it: the hash of the certificate, or random without one.
    pub fn fingerprint(&self) -> String {
        self.0.fingerprint.clone()
    }

    pub fn pin(&self, pin: Option<String>) {
        *self.0.pin.lock().unwrap() = pin;
    }

    pub fn answer(&self, answer: Answer, after: Duration) {
        *self.0.answer.lock().unwrap() = (answer, after);
    }

    /// What it says about itself; the port only when it introduces itself.
    fn about(&self, introduces: bool) -> Value {
        let mut v = json!({
            "alias": self.0.alias,
            "version": "2.0",
            "deviceModel": "Pixel 9",
            "deviceType": "mobile",
            "fingerprint": self.0.fingerprint,
            "download": false,
        });
        if introduces {
            v["port"] = json!(self.0.port);
            v["protocol"] = json!(if self.0.https { "https" } else { "http" });
        }
        v
    }

    fn say(&self, kind: &str, payload: Value) {
        (self.0.say)(json!({ "type": kind, "payload": payload }));
    }

    /// Sends files and folders to a device ("127.0.0.1:53317"); returns how it ended.
    pub async fn send(
        &self,
        to: &str,
        paths: &[PathBuf],
        pin: Option<&str>,
    ) -> Result<Value, String> {
        let mut files = Files::new();
        for p in paths {
            let name = p.file_name().unwrap_or_default().to_string_lossy();
            collect(p, &name, &mut files).map_err(|e| format!("{}: {e}", p.display()))?;
        }
        self.offer(to, files, pin).await
    }

    /// A message: the text travels in `preview`.
    pub async fn text(&self, to: &str, text: &str, pin: Option<&str>) -> Result<Value, String> {
        let id = uuid::Uuid::new_v4().to_string();
        let dto = json!({
            "id": id, "fileName": format!("{id}.txt"), "size": text.len(),
            "fileType": "text/plain", "preview": text,
        });
        self.offer(to, vec![(id, Source::Text(text.into()), dto)], pin)
            .await
    }

    async fn offer(&self, to: &str, files: Files, pin: Option<&str>) -> Result<Value, String> {
        let http = &self.0.http;
        // Encrypted first, as devices are by default.
        let mut base = String::new();
        let mut device = Value::Null;
        for scheme in ["https", "http"] {
            base = format!("{scheme}://{to}{API}");
            let r = http
                .post(format!("{base}/register"))
                .json(&self.about(true))
                .timeout(Duration::from_secs(5))
                .send()
                .await;
            if let Ok(r) = r {
                let shown = r.extensions().get::<reqwest::tls::TlsInfo>();
                let shown = shown.and_then(|t| t.peer_certificate()).map(fingerprint);
                device = r.json().await.map_err(|e| format!("register: {e}"))?;
                if let Some(shown) = shown
                    && device["fingerprint"] != shown
                {
                    return Err("the fingerprint isn't its certificate's".into());
                }
                break;
            }
        }
        if device.is_null() {
            return Err("unreachable".into());
        }
        let list: serde_json::Map<String, Value> = files
            .iter()
            .map(|(id, _, dto)| (id.clone(), dto.clone()))
            .collect();
        let mut ask = http
            .post(format!("{base}/prepare-upload"))
            .json(&json!({ "info": self.about(true), "files": list }));
        if let Some(pin) = pin {
            ask = ask.query(&[("pin", pin)]);
        }
        let r = ask.send().await.map_err(|e| format!("asking: {e}"))?;
        let code = r.status().as_u16();
        let ended = match code {
            200 => None,
            204 => Some("finished"),
            400 => Some("invalidBody"),
            401 => Some("pinRequired"),
            403 => Some("declined"),
            409 => Some("busy"),
            429 => Some("tooManyRequests"),
            _ => Some("unknownError"),
        };
        if let Some(ended) = ended {
            return Ok(json!({ "device": device["alias"], "ended": ended }));
        }
        let yes: Value = r.json().await.map_err(|e| format!("the answer: {e}"))?;
        let session = yes["sessionId"].as_str().ok_or("no sessionId")?.to_string();
        let tokens = yes["files"].as_object().ok_or("no files")?.clone();
        let wanted: Vec<(String, Source, String)> = files
            .into_iter()
            .filter_map(|(id, source, _)| {
                let token = tokens.get(&id)?.as_str()?.to_string();
                Some((id, source, token))
            })
            .collect();
        let sent: Vec<Result<(), String>> = futures_util::stream::iter(wanted)
            .map(|(id, source, token)| {
                let to = http.post(format!("{base}/upload")).query(&[
                    ("sessionId", &session),
                    ("fileId", &id),
                    ("token", &token),
                ]);
                async move {
                    let to = match source {
                        Source::Text(t) => to.body(t),
                        Source::Path(p) => {
                            let f = tokio::fs::File::open(&p).await.map_err(|e| e.to_string())?;
                            let len = f.metadata().await.map_err(|e| e.to_string())?.len();
                            let body = tokio_util::io::ReaderStream::new(f);
                            to.header("content-length", len)
                                .body(reqwest::Body::wrap_stream(body))
                        }
                    };
                    let r = to.send().await.map_err(|e| format!("upload: {e}"))?;
                    match r.status().is_success() {
                        true => Ok(()),
                        false => Err(format!("upload: {}", r.status().as_u16())),
                    }
                }
            })
            .buffer_unordered(2)
            .collect()
            .await;
        let failed: Vec<&String> = sent.iter().filter_map(|r| r.as_ref().err()).collect();
        Ok(json!({
            "device": device["alias"],
            "ended": if failed.is_empty() { "done" } else { "failed" },
            "sent": sent.len() - failed.len(),
            "errors": failed.iter().take(5).collect::<Vec<_>>(),
        }))
    }
}

fn collect(path: &Path, name: &str, out: &mut Files) -> std::io::Result<()> {
    let meta = std::fs::metadata(path)?;
    if meta.is_dir() {
        for e in std::fs::read_dir(path)? {
            let e = e?;
            let inside = format!("{name}/{}", e.file_name().to_string_lossy());
            collect(&e.path(), &inside, out)?;
        }
        return Ok(());
    }
    let id = uuid::Uuid::new_v4().to_string();
    let sha256 = (meta.len() < 64 << 20)
        .then(|| std::fs::read(path).map(|b| hex::encode(Sha256::digest(b))))
        .transpose()?;
    let dto = json!({
        "id": id, "fileName": name, "size": meta.len(),
        "fileType": mime_guess::from_path(path).first_or_octet_stream().essence_str(),
        "sha256": sha256, "preview": null,
        "metadata": { "modified": "2026-12-24T18:00:00Z", "accessed": null },
    });
    out.push((id, Source::Path(path.into()), dto));
    Ok(())
}

fn tls(id: &Identity) -> anyhow::Result<tokio_rustls::TlsAcceptor> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let cert = rustls::pki_types::CertificateDer::from(id.cert_der.clone());
    let key = rustls::pki_types::PrivateKeyDer::Pkcs8(id.key_der.clone().into());
    let cfg = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(vec![cert], key)?;
    Ok(Arc::new(cfg).into())
}

async fn serve(
    l: tokio::net::TcpListener,
    tls: Option<tokio_rustls::TlsAcceptor>,
    router: axum::Router,
) {
    loop {
        let Ok((tcp, from)) = l.accept().await else {
            tokio::time::sleep(Duration::from_millis(50)).await;
            continue;
        };
        let (tls, router) = (tls.clone(), router.clone().layer(Extension(from.ip())));
        tokio::spawn(async move {
            let service = hyper_util::service::TowerToHyperService::new(router);
            let http = hyper::server::conn::http1::Builder::new();
            match tls {
                Some(tls) => {
                    if let Ok(s) = tls.accept(tcp).await {
                        let io = hyper_util::rt::TokioIo::new(s);
                        let _ = http.serve_connection(io, service).await;
                    }
                }
                None => {
                    let io = hyper_util::rt::TokioIo::new(tcp);
                    let _ = http.serve_connection(io, service).await;
                }
            }
        });
    }
}

fn no(code: u16, why: &str) -> Response {
    let code = StatusCode::from_u16(code).unwrap();
    (code, axum::Json(json!({ "message": why }))).into_response()
}

async fn info(State(me): State<LocalSend>) -> Response {
    axum::Json(me.about(false)).into_response()
}

async fn register(State(me): State<LocalSend>, axum::Json(who): axum::Json<Value>) -> Response {
    me.say("device", who);
    axum::Json(me.about(false)).into_response()
}

type Asked = Query<HashMap<String, String>>;

async fn prepare_upload(
    State(me): State<LocalSend>,
    Extension(ip): Extension<IpAddr>,
    Query(q): Asked,
    body: axum::body::Bytes,
) -> Response {
    let pin = me.0.pin.lock().unwrap().clone();
    if let Some(pin) = pin {
        let mut wrong = me.0.wrong_pins.lock().unwrap();
        let wrong = wrong.entry(ip).or_default();
        if *wrong >= 3 {
            return no(429, "Too many requests");
        }
        match q.get("pin") {
            Some(p) if *p == pin => *wrong = 0,
            Some(_) => {
                *wrong += 1;
                return no(401, "Invalid pin");
            }
            None => return no(401, "Pin required"),
        }
    }
    let Ok(offer) = serde_json::from_slice::<Value>(&body) else {
        return no(400, "Request body malformed");
    };
    let (Some(from), Some(list)) = (offer["info"]["alias"].as_str(), offer["files"].as_object())
    else {
        return no(400, "Request body malformed");
    };
    if list.is_empty() {
        return no(400, "Request must contain at least one file");
    }
    if me.0.session.lock().unwrap().is_some() {
        return no(409, "Blocked by another session");
    }
    me.say("request", json!({ "from": from, "files": list.len() }));
    let (answer, after) = *me.0.answer.lock().unwrap();
    tokio::time::sleep(after).await;
    if answer == Answer::Never {
        std::future::pending::<()>().await;
    }
    if answer == Answer::No {
        return no(403, "File request declined by recipient");
    }
    // One text that comes with its content is a message; there is nothing left to send.
    let only = list.values().next().filter(|_| list.len() == 1);
    if let Some(f) = only
        && f["fileType"]
            .as_str()
            .is_some_and(|t| t.starts_with("text"))
        && let Some(text) = f["preview"].as_str()
    {
        me.say("message", json!({ "from": from, "text": text }));
        return StatusCode::NO_CONTENT.into_response();
    }
    let mut files = HashMap::new();
    for (n, (id, f)) in list.iter().enumerate() {
        let (Some(name), Some(size)) = (f["fileName"].as_str(), f["size"].as_u64()) else {
            return no(400, "Request body malformed");
        };
        if answer == Answer::Yes || n % 2 == 0 {
            let token = uuid::Uuid::new_v4().to_string();
            let sha = f["sha256"].as_str().map(str::to_string);
            files.insert(id.clone(), (name.to_string(), size, token, sha, false));
        }
    }
    let session = Session {
        id: uuid::Uuid::new_v4().to_string(),
        ip,
        files,
    };
    let tokens: serde_json::Map<String, Value> = session
        .files
        .iter()
        .map(|(id, f)| (id.clone(), json!(f.2)))
        .collect();
    let answer = json!({ "sessionId": session.id, "files": tokens });
    *me.0.session.lock().unwrap() = Some(session);
    axum::Json(answer).into_response()
}

async fn upload(
    State(me): State<LocalSend>,
    Extension(ip): Extension<IpAddr>,
    Query(q): Asked,
    body: axum::body::Body,
) -> Response {
    let (Some(session), Some(id), Some(token)) =
        (q.get("sessionId"), q.get("fileId"), q.get("token"))
    else {
        return no(400, "Missing parameters");
    };
    let (name, size, sha) = {
        let open = me.0.session.lock().unwrap();
        let Some(s) = open.as_ref().filter(|s| s.id == *session) else {
            return no(409, "No session");
        };
        match s.files.get(id).filter(|f| f.2 == *token && s.ip == ip) {
            Some(f) => (f.0.clone(), f.1, f.3.clone()),
            None => return no(403, "Invalid token or IP address"),
        }
    };
    let Some(inside) = prism_send::fsutil::safe_relative(&name) else {
        return no(500, "Unknown error by receiver");
    };
    let to = me.0.folder.join(&inside);
    let dir = to.parent().unwrap_or(&me.0.folder).to_path_buf();
    let to = prism_send::fsutil::unique_path(&dir, &inside.file_name().unwrap().to_string_lossy());
    let write = async {
        std::fs::create_dir_all(&dir)?;
        let mut f = tokio::fs::File::create(&to).await?;
        let (mut hash, mut got) = (Sha256::new(), 0);
        let mut body = body.into_data_stream();
        while let Some(chunk) = body.next().await {
            let chunk = chunk.map_err(std::io::Error::other)?;
            hash.update(&chunk);
            got += chunk.len() as u64;
            f.write_all(&chunk).await?;
        }
        f.flush().await?;
        Ok::<_, std::io::Error>((got, hex::encode(hash.finalize())))
    };
    match write.await {
        Ok((got, hash)) if got == size && sha.as_ref().is_none_or(|s| *s == hash) => {
            me.say(
                "received",
                json!({ "path": to, "size": got, "sha256": hash }),
            );
        }
        Ok(_) => {
            let _ = std::fs::remove_file(&to);
            me.say(
                "broken",
                json!({ "name": name, "error": "size or checksum" }),
            );
            return no(422, "Checksum mismatch");
        }
        Err(e) => {
            let _ = std::fs::remove_file(&to);
            me.say("broken", json!({ "name": name, "error": e.to_string() }));
            return no(500, "Unknown error by receiver");
        }
    }
    let mut open = me.0.session.lock().unwrap();
    if let Some(s) = open.as_mut().filter(|s| s.id == *session) {
        s.files.entry(id.clone()).and_modify(|f| f.4 = true);
        if s.files.values().all(|f| f.4) {
            me.say("done", json!({ "files": s.files.len() }));
            *open = None;
        }
    }
    StatusCode::OK.into_response()
}

async fn cancel(State(me): State<LocalSend>, Extension(ip): Extension<IpAddr>) -> Response {
    let ended = me.0.session.lock().unwrap().take_if(|s| s.ip == ip);
    if ended.is_some() {
        me.say("cancelled", Value::Null);
    }
    StatusCode::OK.into_response()
}
