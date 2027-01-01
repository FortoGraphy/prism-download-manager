//! Sending to one device: collect the files, ask, wait for the answer (and a PIN), upload.

use crate::client::{self, Prepared};
use crate::model::*;
use crate::proto::*;
use crate::service::{Inner, SendItem, Transfer, our_info, peer_ref};
use futures_util::{StreamExt, TryStreamExt};
use std::collections::{BTreeMap, HashMap};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio_util::sync::CancellationToken;

/// Files at least this big go over several connections to another Prism.
const PARTS_FROM: u64 = 32 << 20;
const PARTS: u64 = 4;
const MAX_FILES: usize = 50_000;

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
        peer_ip: dev.ip.clone(),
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
    inner.set_transfer(&id, |t| {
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
    let Some((mut http, _)) = inner.running() else {
        return inner.finish(&id, TransferState::Cancelled, None);
    };
    // A device we know by its certificate: nothing goes to anybody else at its address.
    if dev.https && dev.verified {
        let identity = inner.st.lock().identity.clone();
        match identity.map(|i| client::pinned(&i, &dev.fingerprint)) {
            Some(Ok(c)) => http = c,
            other => {
                tracing::warn!("send: no connection for this device only: {other:?}");
                return inner.finish(&id, TransferState::Failed, Some("connectionLost".into()));
            }
        }
    }

    let http = client::TransferClient::new(&inner, http, &dev);
    // Ask; a PIN may be needed (and may be wrong).
    let mut pin: Option<String> = None;
    let accepted = loop {
        let answer = tokio::select! {
            _ = cancel.cancelled() => return,
            a = client::prepare(&http, &dev, &request, pin.as_deref()) => a,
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
                inner.set_transfer(&id, |t| t.info.state = TransferState::NeedPin);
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
                        inner.set_transfer(&id, |t| t.info.state = TransferState::Waiting);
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
    let total_done = {
        let mut st = inner.st.lock();
        let Some(t) = st.transfers.get_mut(&id) else {
            return;
        };
        t.remote = Some((dev.clone(), accepted.session_id.clone()));
        t.info.state = TransferState::Sending;
        t.info.fast = fast;
        t.info.total = chosen.iter().map(|f| f.size).sum();
        t.last = (0, Instant::now());
        t.done.clone()
    };
    inner.emit_transfer(&id);

    let session = accepted.session_id.clone();
    let parallel = if fast { 3 } else { 2 };
    let results: Vec<(String, Result<(), String>)> =
        futures_util::stream::iter(chosen.iter().cloned())
            .map(|f| {
                let http = http.clone();
                let dev = dev.clone();
                let session = session.clone();
                let token = accepted.files.get(&f.id).cloned().unwrap_or_default();
                let file_progress = progress[&f.id].clone();
                let total_done = total_done.clone();
                let cancel = cancel.clone();
                let inner = inner.clone();
                let id = id.clone();
                async move {
                    inner.set_file_state(&id, &f.id, FileState::Moving, None);
                    let r = send_file(
                        &http,
                        &dev,
                        &session,
                        &f,
                        &token,
                        fast,
                        file_progress,
                        total_done,
                        cancel,
                    )
                    .await;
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
                    inner.emit_transfer(&id);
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
    if failed.is_empty() {
        inner.finish(&id, TransferState::Done, None);
    } else if failed.len() < results.len() {
        inner.finish(&id, TransferState::Partial, Some(failed[0].clone()));
    } else {
        let _ = client::cancel(&http, &dev, Some(&session)).await;
        inner.finish(&id, TransferState::Failed, Some(failed[0].clone()));
    }
}

#[allow(clippy::too_many_arguments)]
async fn send_file(
    http: &client::TransferClient,
    dev: &Device,
    session: &str,
    f: &OutFile,
    token: &str,
    fast: bool,
    progress: Arc<AtomicU64>,
    total: Arc<AtomicU64>,
    cancel: CancellationToken,
) -> Result<(), String> {
    if fast && f.size >= PARTS_FROM && f.path.is_some() {
        let step = f.size.div_ceil(PARTS).div_ceil(1 << 20) << 20;
        let ranges: Vec<(u64, u64)> = (0..f.size)
            .step_by(step as usize)
            .map(|s| (s, step.min(f.size - s)))
            .collect();
        let tasks = ranges.into_iter().map(|(offset, len)| {
            let (progress, total, cancel) = (progress.clone(), total.clone(), cancel.clone());
            async move {
                let mut last = String::new();
                // A part that breaks off is sent again (twice at most).
                for attempt in 0..3 {
                    if attempt > 0 {
                        tokio::time::sleep(Duration::from_millis(500 * attempt)).await;
                    }
                    match upload(
                        http,
                        dev,
                        session,
                        f,
                        token,
                        Some((offset, len)),
                        progress.clone(),
                        total.clone(),
                        cancel.clone(),
                    )
                    .await
                    {
                        Ok(()) => return Ok(()),
                        Err(e) if cancel.is_cancelled() => return Err(e),
                        Err(e) if e == "otherDeviceError" || e == "otherDiskFull" => return Err(e),
                        Err(e) => last = e,
                    }
                }
                Err(last)
            }
        });
        futures_util::stream::iter(tasks)
            .buffer_unordered(PARTS as usize)
            .try_collect::<Vec<()>>()
            .await
            .map(|_| ())
    } else {
        upload(http, dev, session, f, token, None, progress, total, cancel).await
    }
}

#[allow(clippy::too_many_arguments)]
async fn upload(
    http: &client::TransferClient,
    dev: &Device,
    session: &str,
    f: &OutFile,
    token: &str,
    range: Option<(u64, u64)>,
    progress: Arc<AtomicU64>,
    total: Arc<AtomicU64>,
    cancel: CancellationToken,
) -> Result<(), String> {
    let (offset, len) = range.unwrap_or((0, f.size));
    let attempt = Arc::new(AtomicU64::new(0));
    let body = match (&f.text, &f.path) {
        (Some(text), _) => {
            progress.fetch_add(len, Ordering::Relaxed);
            total.fetch_add(len, Ordering::Relaxed);
            attempt.fetch_add(len, Ordering::Relaxed);
            reqwest::Body::from(text.clone().into_bytes())
        }
        (None, Some(path)) => file_body(
            path,
            offset,
            len,
            progress.clone(),
            total.clone(),
            attempt.clone(),
            cancel.clone(),
        )
        .await
        .map_err(|e| {
            if e.kind() == io::ErrorKind::NotFound {
                "fileMissing".to_string()
            } else {
                "readFailed".to_string()
            }
        })?,
        (None, None) => return Err("fileMissing".into()),
    };
    let path = if range.is_some() {
        "/api/prism/v1/upload-part".to_string()
    } else {
        format!("{API}/upload")
    };
    let mut q: Vec<(&str, String)> = vec![
        ("sessionId", session.into()),
        ("fileId", f.id.clone()),
        ("token", token.into()),
    ];
    if range.is_some() {
        q.push(("offset", offset.to_string()));
        q.push(("length", len.to_string()));
    }
    let mut rb = http
        .http
        .post(client::url(dev, &path))
        .query(&q)
        .header(reqwest::header::CONTENT_TYPE, "application/octet-stream");
    if f.text.is_none() {
        rb = rb.header(reqwest::header::CONTENT_LENGTH, len);
    }
    let send = http.send(rb.body(body));
    let result = tokio::select! {
        _ = cancel.cancelled() => Err("cancelled".to_string()),
        r = send => match r {
            Ok(r) if r.status().is_success() => Ok(()),
            Ok(r) => Err(match r.status().as_u16() {
                507 => "otherDiskFull",
                403 | 409 => "otherDeviceError",
                _ => "otherDeviceError",
            }.to_string()),
            Err(e) => Err(e),
        },
    };
    if result.is_err() {
        // What this attempt counted doesn't count any more.
        let n = attempt.load(Ordering::Relaxed);
        progress.fetch_sub(n.min(progress.load(Ordering::Relaxed)), Ordering::Relaxed);
        total.fetch_sub(n.min(total.load(Ordering::Relaxed)), Ordering::Relaxed);
    }
    result
}

async fn file_body(
    path: &Path,
    offset: u64,
    len: u64,
    progress: Arc<AtomicU64>,
    total: Arc<AtomicU64>,
    attempt: Arc<AtomicU64>,
    cancel: CancellationToken,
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
                let n = b.len() as u64;
                progress.fetch_add(n, Ordering::Relaxed);
                total.fetch_add(n, Ordering::Relaxed);
                attempt.fetch_add(n, Ordering::Relaxed);
            }
            chunk
        });
    Ok(reqwest::Body::wrap_stream(stream))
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
