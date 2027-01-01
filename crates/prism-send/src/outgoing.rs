//! Sending to one device: collect the files, ask, wait for the answer (and a PIN), upload.

use crate::client::{self, Prepared};
use crate::model::*;
use crate::proto::*;
use crate::service::{Inner, SendItem, Transfer, our_info, peer_ref};
use futures_util::{StreamExt, TryStreamExt};
use parking_lot::Mutex;
use std::collections::{BTreeMap, HashMap};
use std::io;
use std::path::{Path, PathBuf};
use std::pin::{Pin, pin};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio_util::sync::CancellationToken;

/// Files at least this big go over several connections to another Prism.
const PARTS_FROM: u64 = 32 << 20;
const PARTS: u64 = 4;

/// The network may drop for a moment (a phone changes its Wi-Fi): this long a file waits for the
/// other device to be reachable again. Then the device is gone, and the rest isn't tried, or
/// thousands of files would each wait for their own failure.
const COME_BACK: Duration = Duration::from_secs(30);
/// The same when the device is there and nobody listens: its app was closed.
const COME_BACK_REFUSED: Duration = Duration::from_secs(3);
/// So many times a file that breaks off on its way is sent; other apps give a transfer up sooner.
const TRIES: u32 = 3;
const TRIES_OTHERS: u32 = 2;
/// Up to 1.4.4 a Prism waits a minute for the rest of a broken try, and takes no other one until
/// then.
const HELD: Duration = Duration::from_secs(75);
/// What is sent again waits this long for an answer before its first byte: a device that has it
/// already (or doesn't take it yet) says so at once, and an older Prism then ends the
/// connection, which would cost the answer if the file was already on its way.
const LISTEN: Duration = Duration::from_millis(700);

#[derive(Debug, Clone)]
pub(crate) struct OutFile {
    pub id: String,
    /// Relative name with `/` ("Folder/sub/file.txt").
    pub name: String,
    pub path: Option<PathBuf>,
    pub size: u64,
    pub mime: String,
    pub text: Option<String>,
    pub modified: Option<String>,
}

pub(crate) fn start(inner: Arc<Inner>, dev: Device, items: Vec<SendItem>) -> String {
    let id = uuid::Uuid::new_v4().to_string();
    let cancel = CancellationToken::new();
    let text = match items.as_slice() {
        [SendItem::Text(t)] => Some(t.clone()),
        _ => None,
    };
    let info = TransferInfo {
        id: id.clone(),
        direction: Direction::Out,
        device: peer_ref(&dev),
        state: TransferState::Preparing,
        files: Vec::new(),
        file_count: 0,
        total: 0,
        done: 0,
        speed: 0,
        error: None,
        started_at: now_ms(),
        finished_at: None,
        fast: false,
        folder: None,
        text,
    };
    {
        let mut st = inner.st.lock();
        st.transfers.insert(
            id.clone(),
            Transfer {
                info,
                done: Arc::new(AtomicU64::new(0)),
                file_done: HashMap::new(),
                cancel: cancel.clone(),
                last: (0, Instant::now()),
                ema: 0.0,
                remote: None,
                target: Some(dev.clone()),
            },
        );
        st.order.push(id.clone());
    }
    inner.emit_transfer(&id);
    let tid = id.clone();
    tokio::spawn(async move { run(inner, tid, dev, items, cancel).await });
    id
}

async fn run(
    inner: Arc<Inner>,
    id: String,
    dev: Device,
    items: Vec<SendItem>,
    cancel: CancellationToken,
) {
    let files = match tokio::task::spawn_blocking(move || collect(items)).await {
        Ok(Ok(f)) => f,
        Ok(Err(code)) => return inner.finish(&id, TransferState::Failed, Some(code)),
        Err(_) => return inner.finish(&id, TransferState::Failed, Some("failed".into())),
    };
    if cancel.is_cancelled() {
        return;
    }
    let only_text = files.len() == 1 && files[0].text.is_some();
    let progress: HashMap<String, Arc<AtomicU64>> = files
        .iter()
        .map(|f| (f.id.clone(), Arc::new(AtomicU64::new(0))))
        .collect();
    let goes_on = inner.go_on(&id, |t| {
        let mut list: Vec<FileProgress> = files
            .iter()
            .map(|f| FileProgress {
                id: f.id.clone(),
                name: f.name.clone(),
                size: f.size,
                done: 0,
                state: FileState::Waiting,
                path: f.path.clone(),
            })
            .collect();
        t.info.file_count = list.len();
        t.info.total = files.iter().map(|f| f.size).sum();
        list.truncate(300);
        t.info.files = list;
        t.info.state = TransferState::Waiting;
        t.file_done = progress.clone();
    });
    if !goes_on {
        return;
    }

    let request = {
        let st = inner.st.lock();
        let mut map = BTreeMap::new();
        for f in &files {
            map.insert(
                f.id.clone(),
                FileDto {
                    id: f.id.clone(),
                    file_name: f.name.clone(),
                    size: f.size,
                    file_type: f.mime.clone(),
                    sha256: None,
                    preview: if only_text { f.text.clone() } else { None },
                    metadata: f.modified.clone().map(|m| FileMetadata {
                        modified: Some(m),
                        accessed: None,
                    }),
                },
            );
        }
        PrepareUploadRequest {
            info: our_info(&st, None),
            files: map,
        }
    };
    if inner.running().is_none() {
        return inner.finish(&id, TransferState::Cancelled, None);
    }
    let identity = inner.st.lock().identity.clone();
    let clients = identity.map(|i| anyhow::Ok((client::to(&i, &dev)?, client::to_anew(&i, &dev)?)));
    let (http, http_anew) = match clients {
        Some(Ok(both)) => both,
        other => {
            tracing::warn!("send: no connection for this device: {other:?}");
            return inner.finish(&id, TransferState::Failed, Some("connectionLost".into()));
        }
    };

    // Ask; a PIN may be needed (and may be wrong).
    let mut pin: Option<String> = None;
    let accepted = loop {
        let answer = {
            let mut asking = pin!(client::prepare(&http, &dev, &request, pin.as_deref()));
            tokio::select! {
                biased;
                _ = cancel.cancelled() => return withdraw(&http, &dev, asking).await,
                a = &mut asking => a,
            }
        };
        match answer {
            Prepared::Accepted(r) => break r,
            Prepared::Finished => {
                for f in &files {
                    progress[&f.id].store(f.size, Ordering::Relaxed);
                    inner.set_file_state(&id, &f.id, FileState::Done, None);
                }
                inner.set_transfer(&id, |t| t.done.store(t.info.total, Ordering::Relaxed));
                return inner.finish(&id, TransferState::Done, None);
            }
            Prepared::PinRequired => {
                let wrong = pin.is_some();
                let (tx, rx) = tokio::sync::oneshot::channel();
                inner.st.lock().pin_waiters.insert(id.clone(), tx);
                if !inner.go_on(&id, |t| t.info.state = TransferState::NeedPin) {
                    inner.st.lock().pin_waiters.remove(&id);
                    return;
                }
                inner.emit(SendEvent::NeedPin {
                    transfer_id: id.clone(),
                    device: dev.alias.clone(),
                    wrong,
                });
                let given = tokio::select! {
                    _ = cancel.cancelled() => return,
                    p = rx => p.ok().flatten(),
                    _ = tokio::time::sleep(Duration::from_secs(5 * 60)) => None,
                };
                inner.st.lock().pin_waiters.remove(&id);
                match given {
                    Some(p) if !p.trim().is_empty() => {
                        pin = Some(p.trim().to_string());
                        if !inner.go_on(&id, |t| t.info.state = TransferState::Waiting) {
                            return;
                        }
                    }
                    _ => return inner.finish(&id, TransferState::Cancelled, None),
                }
            }
            Prepared::Declined => {
                return inner.finish(&id, TransferState::Declined, Some("declined".into()));
            }
            Prepared::Busy => return inner.finish(&id, TransferState::Busy, Some("busy".into())),
            Prepared::TooMany => {
                return inner.finish(&id, TransferState::Failed, Some("tooManyRequests".into()));
            }
            Prepared::Failed(code) => return inner.finish(&id, TransferState::Failed, Some(code)),
        }
    };

    let fast = dev.prism && inner.st.lock().cfg.fast;
    let chosen: Vec<OutFile> = files
        .iter()
        .filter(|f| accepted.files.contains_key(&f.id))
        .cloned()
        .collect();
    for f in files.iter().filter(|f| !accepted.files.contains_key(&f.id)) {
        inner.set_file_state(&id, &f.id, FileState::Skipped, None);
    }
    let mut total = Arc::default();
    let goes_on = inner.go_on(&id, |t| {
        t.remote = Some((dev.clone(), accepted.session_id.clone()));
        t.info.state = TransferState::Sending;
        t.info.fast = fast;
        t.info.total = chosen.iter().map(|f| f.size).sum();
        t.last = (0, Instant::now());
        total = t.done.clone();
    });
    let session = accepted.session_id;
    if !goes_on {
        // Cancelled just when the yes came: the other device would wait for the files.
        goodbye(&http, &dev, &session, false).await;
        return;
    }

    let going = Arc::new(Going {
        http: http.clone(),
        http_anew,
        dev: dev.clone(),
        session: session.clone(),
        fast,
        total,
        cancel: cancel.clone(),
        patience: inner.st.lock().patience,
        moved: Arc::new(Mutex::new(Instant::now())),
        gone: OnceLock::new(),
    });
    let parallel = if fast { 3 } else { 2 };
    let results: Vec<(String, Result<(), String>)> =
        futures_util::stream::iter(chosen.iter().cloned())
            .map(|f| {
                let going = going.clone();
                let token = accepted.files.get(&f.id).cloned().unwrap_or_default();
                let progress = progress[&f.id].clone();
                let inner = inner.clone();
                let id = id.clone();
                async move {
                    inner.set_file_state(&id, &f.id, FileState::Moving, None);
                    let r = send_file(&going, &f, &token, &progress).await;
                    inner.set_file_state(
                        &id,
                        &f.id,
                        if r.is_ok() {
                            FileState::Done
                        } else {
                            FileState::Failed
                        },
                        None,
                    );
                    (f.id.clone(), r)
                }
            })
            .buffer_unordered(parallel)
            .collect()
            .await;
    if cancel.is_cancelled() {
        return;
    }
    let failed: Vec<&String> = results
        .iter()
        .filter_map(|(_, r)| r.as_ref().err())
        .collect();
    let Some(first) = failed.first() else {
        return inner.finish(&id, TransferState::Done, None);
    };
    // The other device would wait for the rest and be busy for everybody else.
    goodbye(&http, &dev, &session, true).await;
    let state = if failed.len() < results.len() {
        TransferState::Partial
    } else {
        TransferState::Failed
    };
    inner.finish(&id, state, Some(first.to_string()));
}

/// Tells the other device that nothing more comes ([`client::cancel`]). The network that broke the
/// files may break this word too: then it is said a few times more, and nobody here waits for it.
/// It names its session, so it can't end a newer one.
async fn goodbye(http: &reqwest::Client, dev: &Device, session: &str, unsent: bool) {
    if client::cancel(http, dev, Some(session), unsent)
        .await
        .is_ok()
    {
        return;
    }
    let (http, dev, session) = (http.clone(), dev.clone(), session.to_owned());
    tokio::spawn(async move {
        for wait in [500, 1_000, 2_000, 4_000] {
            tokio::time::sleep(Duration::from_millis(wait)).await;
            let said = client::cancel(&http, &dev, Some(&session), unsent).await;
            if said.is_ok() {
                return;
            }
        }
    });
}

/// The user cancelled while the other device was being asked, and it was told so. That may have
/// come there before the question itself: then it would show the question, or wait for files it
/// said yes to, and be busy for everybody else.
async fn withdraw(
    http: &reqwest::Client,
    dev: &Device,
    mut asking: Pin<&mut impl Future<Output = Prepared>>,
) {
    for wait in [300, 1_000, 2_000] {
        match tokio::time::timeout(Duration::from_millis(wait), &mut asking).await {
            Ok(Prepared::Accepted(r)) => {
                let _ = client::cancel(http, dev, Some(&r.session_id), false).await;
                return;
            }
            Ok(_) => return,
            Err(_) => {
                let _ = client::cancel(http, dev, None, false).await;
            }
        }
    }
}

/// An accepted transfer on its way.
struct Going {
    http: reqwest::Client,
    /// For what broke off.
    http_anew: reqwest::Client,
    dev: Device,
    session: String,
    fast: bool,
    total: Arc<AtomicU64>,
    cancel: CancellationToken,
    /// How long the other device may take nothing.
    patience: Duration,
    /// When something last got through.
    moved: Arc<Mutex<Instant>>,
    /// The other device is gone or ended the transfer, and why: the rest isn't tried.
    gone: OnceLock<String>,
}

/// Why an upload didn't end well.
enum Broken {
    /// The device wasn't reached, so it knows nothing of this try.
    Unreached {
        code: String,
        refused: bool,
    },
    /// It was on its way. The device may even have all of it, and only its answer got lost.
    Lost(String),
    /// The device has it already.
    Here,
    /// The device still waits for the rest of an earlier try.
    Held,
    Other(String),
}

impl Going {
    /// Sends a file or a part of it, also over a break of the network: again from its start when
    /// it was on its way.
    async fn upload(
        &self,
        f: &OutFile,
        token: &str,
        range: Option<(u64, u64)>,
        progress: &Arc<AtomicU64>,
    ) -> Result<(), String> {
        let tries = if self.dev.prism { TRIES } else { TRIES_OTHERS };
        let mut tried = 0;
        let mut lost: Option<String> = None;
        let mut held: Option<Instant> = None;
        loop {
            if let Some(code) = self.gone.get() {
                return Err(code.clone());
            }
            // Thousands of files may be left: none of them is opened, or connected for, any more.
            if self.cancel.is_cancelled() {
                return Err("cancelled".into());
            }
            let pause = match upload(self, f, token, range, progress, tried > 0).await {
                Ok(()) => return Ok(()),
                // The answer to an earlier try got lost, not the file.
                Err(Broken::Here) if lost.is_some() => {
                    let len = range.map_or(f.size, |r| r.1);
                    progress.fetch_add(len, Ordering::Relaxed);
                    self.total.fetch_add(len, Ordering::Relaxed);
                    return Ok(());
                }
                Err(Broken::Held)
                    if lost.is_some() && held.get_or_insert_with(Instant::now).elapsed() < HELD =>
                {
                    Duration::from_secs(1)
                }
                Err(Broken::Here | Broken::Held) => {
                    return Err(lost.unwrap_or_else(|| "otherDeviceError".into()));
                }
                Err(Broken::Lost(code)) => {
                    tried += 1;
                    if tried == tries {
                        return Err(code);
                    }
                    lost = Some(code);
                    Duration::from_millis(500) * tried
                }
                // An app that gave the transfer up after the break: the break is why.
                Err(Broken::Other(code)) if code == "otherDeviceError" => {
                    return Err(lost.unwrap_or(code));
                }
                Err(Broken::Other(code)) => return Err(code),
                Err(Broken::Unreached { code, refused }) => {
                    let limit = if refused {
                        COME_BACK_REFUSED
                    } else {
                        COME_BACK
                    };
                    if self.moved.lock().elapsed() > limit {
                        let _ = self.gone.set(code.clone());
                        return Err(code);
                    }
                    Duration::from_secs(1)
                }
            };
            tokio::select! {
                _ = self.cancel.cancelled() => return Err("cancelled".into()),
                _ = tokio::time::sleep(pause) => {}
            }
        }
    }
}

async fn send_file(
    going: &Going,
    f: &OutFile,
    token: &str,
    progress: &Arc<AtomicU64>,
) -> Result<(), String> {
    if !(going.fast && f.size >= PARTS_FROM && f.path.is_some()) {
        return going.upload(f, token, None, progress).await;
    }
    let step = f.size.div_ceil(PARTS).div_ceil(1 << 20) << 20;
    let ranges: Vec<(u64, u64)> = (0..f.size)
        .step_by(step as usize)
        .map(|s| (s, step.min(f.size - s)))
        .collect();
    let parts = ranges
        .into_iter()
        .map(|range| going.upload(f, token, Some(range), progress));
    futures_util::stream::iter(parts)
        .buffer_unordered(PARTS as usize)
        .try_collect::<Vec<()>>()
        .await
        .map(|_| ())
}

async fn upload(
    going: &Going,
    f: &OutFile,
    token: &str,
    range: Option<(u64, u64)>,
    progress: &Arc<AtomicU64>,
    again: bool,
) -> Result<(), Broken> {
    let (offset, len) = range.unwrap_or((0, f.size));
    let count = Arc::new(Count {
        taken: Mutex::new(Some(0)),
        file: progress.clone(),
        total: going.total.clone(),
        moved: going.moved.clone(),
    });
    let _end = Uncounted(count.clone());
    let body = match (&f.text, &f.path) {
        (Some(text), _) => {
            count.add(len);
            reqwest::Body::from(text.clone().into_bytes())
        }
        (None, Some(path)) => file_body(
            path,
            offset,
            len,
            count.clone(),
            going.cancel.clone(),
            if again { LISTEN } else { Duration::ZERO },
        )
        .await
        .map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => Broken::Other("fileMissing".into()),
            // Another program may hold it for a moment.
            _ => Broken::Lost("readFailed".into()),
        })?,
        (None, None) => return Err(Broken::Other("fileMissing".into())),
    };
    let path = if range.is_some() {
        "/api/prism/v1/upload-part".to_string()
    } else {
        format!("{API}/upload")
    };
    let mut q: Vec<(&str, String)> = vec![
        ("sessionId", going.session.clone()),
        ("fileId", f.id.clone()),
        ("token", token.into()),
    ];
    if range.is_some() {
        q.push(("offset", offset.to_string()));
        q.push(("length", len.to_string()));
    }
    let http = if again { &going.http_anew } else { &going.http };
    let mut rb = http
        .post(client::url(&going.dev, &path))
        .query(&q)
        .header(reqwest::header::CONTENT_TYPE, "application/octet-stream");
    if f.text.is_none() {
        rb = rb.header(reqwest::header::CONTENT_LENGTH, len);
    }
    let send = rb.body(body).send();
    let result = tokio::select! {
        _ = going.cancel.cancelled() => Err(Broken::Other("cancelled".into())),
        _ = stands_still(going, &count, len) => {
            let _ = going.gone.set("connectionLost".into());
            Err(Broken::Other("connectionLost".into()))
        }
        r = send => match r {
            Ok(r) => {
                *going.moved.lock() = Instant::now();
                answered(going, r).await
            }
            Err(e) => {
                let code = client::net_error(&e);
                if code == client::IDENTITY_CHANGED {
                    let _ = going.gone.set(code.clone());
                }
                if e.is_connect() {
                    let refused = client::refused(&e);
                    Err(Broken::Unreached { code, refused })
                } else {
                    Err(Broken::Lost(code))
                }
            }
        },
    };
    count.over(result.is_ok().then_some(len));
    result
}

/// How much of one upload is on its way.
struct Count {
    /// Nothing once it's over: what still reads the file a moment longer doesn't count.
    taken: Mutex<Option<u64>>,
    file: Arc<AtomicU64>,
    total: Arc<AtomicU64>,
    /// When something last got through.
    moved: Arc<Mutex<Instant>>,
}

impl Count {
    fn add(&self, bytes: u64) {
        if let Some(n) = &mut *self.taken.lock() {
            *n += bytes;
            for counter in [&self.file, &self.total] {
                counter.fetch_add(bytes, Ordering::Relaxed);
            }
            *self.moved.lock() = Instant::now();
        }
    }
    fn now(&self) -> u64 {
        self.taken.lock().unwrap_or_default()
    }
    /// `len` when all of it arrived (the device may know that before it read everything);
    /// otherwise what was counted doesn't count.
    fn over(&self, len: Option<u64>) {
        let n = self.taken.lock().take().unwrap_or_default();
        for counter in [&self.file, &self.total] {
            counter.fetch_add(len.unwrap_or_default(), Ordering::Relaxed);
            counter.fetch_sub(n, Ordering::Relaxed);
        }
    }
}

/// An upload that is left in the middle doesn't count either.
struct Uncounted(Arc<Count>);

impl Drop for Uncounted {
    fn drop(&mut self) {
        self.0.over(None);
    }
}

/// What the device said to an upload.
async fn answered(going: &Going, r: reqwest::Response) -> Result<(), Broken> {
    let code = match r.status().as_u16() {
        200..300 => return Ok(()),
        // It heard nothing for a minute.
        408 => return Err(Broken::Lost("connectionLost".into())),
        409 if going.dev.prism => {
            return Err(match client::message(r).await.as_deref() {
                Some("Already received") => Broken::Here,
                Some("Already receiving" | "Range taken") => Broken::Held,
                _ => Broken::Other("otherDeviceError".into()),
            });
        }
        507 => "otherDiskFull",
        403 => {
            // Its user cancelled, or it gave up waiting: it won't take the other files either.
            let _ = going.gone.set("otherDeviceError".into());
            "otherDeviceError"
        }
        _ => "otherDeviceError",
    };
    Err(Broken::Other(code.into()))
}

/// Ends when the other device takes nothing for too long although there is more: its app is
/// frozen, and the connection alone never ends. What it does after the last byte (putting a film
/// into its gallery) may take its time.
async fn stands_still(going: &Going, count: &Count, len: u64) {
    // Counted in steps: while this app itself was frozen, only one of them passed.
    const STEPS: u32 = 20;
    let (mut last, mut quiet) = (0, 0);
    while quiet < STEPS {
        tokio::time::sleep(going.patience / STEPS).await;
        let now = count.now();
        quiet = if now == last && now < len {
            quiet + 1
        } else {
            0
        };
        last = now;
    }
}

async fn file_body(
    path: &Path,
    offset: u64,
    len: u64,
    count: Arc<Count>,
    cancel: CancellationToken,
    listen: Duration,
) -> io::Result<reqwest::Body> {
    let mut file = tokio::fs::File::open(path).await?;
    if offset > 0 {
        file.seek(io::SeekFrom::Start(offset)).await?;
    }
    let stream =
        tokio_util::io::ReaderStream::with_capacity(file.take(len), 256 * 1024).map(move |chunk| {
            if cancel.is_cancelled() {
                return Err(io::Error::other("cancelled"));
            }
            if let Ok(b) = &chunk {
                count.add(b.len() as u64);
            }
            chunk
        });
    let stream = futures_util::stream::once(async move {
        tokio::time::sleep(listen).await;
        stream
    });
    Ok(reqwest::Body::wrap_stream(stream.flatten()))
}

/// Everything to send, folders opened up.
pub(crate) fn collect(items: Vec<SendItem>) -> Result<Vec<OutFile>, String> {
    let mut out = Vec::new();
    for item in items {
        match item {
            SendItem::Text(text) => {
                let size = text.len() as u64;
                out.push(OutFile {
                    id: uuid::Uuid::new_v4().to_string(),
                    name: "Text.txt".into(),
                    path: None,
                    size,
                    mime: "text/plain".into(),
                    text: Some(text),
                    modified: None,
                });
            }
            SendItem::Path(p) => {
                let meta = std::fs::metadata(&p).map_err(|_| "fileMissing".to_string())?;
                let name = p
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| "file".into());
                if meta.is_dir() {
                    walk(&p, &name, &mut out)?;
                } else {
                    out.push(out_file(&p, name, &meta));
                }
            }
        }
        if out.len() > MAX_FILES {
            return Err("tooManyFiles".into());
        }
    }
    if out.is_empty() {
        return Err("nothingToSend".into());
    }
    Ok(out)
}

fn out_file(path: &Path, name: String, meta: &std::fs::Metadata) -> OutFile {
    OutFile {
        id: uuid::Uuid::new_v4().to_string(),
        mime: mime_guess::from_path(path)
            .first_or_octet_stream()
            .essence_str()
            .to_string(),
        name,
        path: Some(path.to_path_buf()),
        size: meta.len(),
        text: None,
        modified: meta.modified().ok().map(|m| {
            chrono::DateTime::<chrono::Utc>::from(m)
                .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
        }),
    }
}

fn walk(dir: &Path, rel: &str, out: &mut Vec<OutFile>) -> Result<(), String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Ok(());
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        let name = format!("{rel}/{}", e.file_name().to_string_lossy());
        if ft.is_dir() {
            walk(&e.path(), &name, out)?;
        } else if let Ok(meta) = e.metadata() {
            out.push(out_file(&e.path(), name, &meta));
        }
        if out.len() > MAX_FILES {
            return Err("tooManyFiles".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_folders_up() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Trip");
        std::fs::create_dir_all(root.join("day 1")).unwrap();
        std::fs::write(root.join("a.jpg"), b"aa").unwrap();
        std::fs::write(root.join("day 1").join("b.txt"), b"bbb").unwrap();
        let single = dir.path().join("single.pdf");
        std::fs::write(&single, b"p").unwrap();
        let files = collect(vec![
            SendItem::Path(root),
            SendItem::Path(single),
            SendItem::Text("hi".into()),
        ])
        .unwrap();
        let names: Vec<&str> = files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            ["Trip/a.jpg", "Trip/day 1/b.txt", "single.pdf", "Text.txt"]
        );
        assert_eq!(files[0].mime, "image/jpeg");
        assert_eq!(files[3].size, 2);
        assert!(files[0].modified.is_some());
    }

    #[test]
    fn says_when_a_file_is_gone() {
        assert_eq!(
            collect(vec![SendItem::Path("Z:/nope/missing.bin".into())]).unwrap_err(),
            "fileMissing"
        );
        assert_eq!(collect(vec![]).unwrap_err(), "nothingToSend");
    }
}
