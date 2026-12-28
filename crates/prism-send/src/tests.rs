//! Two (or three) Prism Sends on this computer, over 127.0.0.1, sending each other everything.

use crate::model::*;
use crate::proto::*;
use crate::service::{SendConfig, SendItem, SendService};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::sync::broadcast;

struct Node {
    svc: SendService,
    cfg: SendConfig,
    rx: broadcast::Receiver<SendEvent>,
    folder: PathBuf,
    _dir: tempfile::TempDir,
}

fn cfg(dir: &Path, alias: &str) -> SendConfig {
    SendConfig {
        alias: alias.into(),
        port: 0,
        data_dir: dir.join("data"),
        folder: dir.join("Prism Send"),
        pin: None,
        favourites: Vec::new(),
        fast: true,
        loopback: true,
    }
}

async fn node(alias: &str, tweak: impl FnOnce(&mut SendConfig)) -> Node {
    let dir = tempfile::tempdir().unwrap();
    let mut c = cfg(dir.path(), alias);
    tweak(&mut c);
    let svc = SendService::new();
    let rx = svc.subscribe();
    let st = svc.start(c.clone()).await.unwrap();
    assert!(st.running, "{st:?}");
    assert!(st.problem.is_none(), "{st:?}");
    Node {
        svc,
        rx,
        folder: c.folder.clone(),
        cfg: c,
        _dir: dir,
    }
}

impl Node {
    fn port(&self) -> u16 {
        self.svc.status().port
    }
    fn fingerprint(&self) -> String {
        self.svc.status().fingerprint
    }
    async fn add(&self, other: &Node) -> Device {
        self.svc
            .add_device(&format!("127.0.0.1:{}", other.port()))
            .await
            .unwrap()
    }
    async fn wait<T>(&mut self, what: &str, mut f: impl FnMut(&SendEvent) -> Option<T>) -> T {
        let rx = &mut self.rx;
        tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                match rx.recv().await {
                    Ok(e) => {
                        if let Some(v) = f(&e) {
                            return v;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(e) => panic!("{e}"),
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {what}"))
    }
    async fn request(&mut self) -> IncomingRequest {
        self.wait("a request", |e| match e {
            SendEvent::Request(r) => Some(r.clone()),
            _ => None,
        })
        .await
    }
    async fn transfer_over(&mut self, id: &str) -> TransferInfo {
        let id = id.to_string();
        self.wait("the transfer to end", move |e| match e {
            SendEvent::Transfer(t) if t.id == id && t.state.is_over() => Some(t.clone()),
            _ => None,
        })
        .await
    }
}

fn sha(path: &Path) -> String {
    hex::encode(Sha256::digest(std::fs::read(path).unwrap()))
}

fn write(path: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

/// Pseudo-random bytes (so a wrong offset shows up).
fn noise(len: usize, seed: u32) -> Vec<u8> {
    let mut x = seed.wrapping_mul(2_654_435_761).max(1);
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as u8
        })
        .collect()
}

fn leftovers(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return out;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            out.extend(leftovers(&p));
        } else if p.extension().is_some_and(|x| x == "prismpart") {
            out.push(p);
        }
    }
    out
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn files_folders_and_text_arrive() {
    let a = node("Pink Beam", |_| {}).await;
    let mut b = node("Blue Beam", |_| {}).await;
    let dev = a.add(&b).await;
    assert_eq!(dev.alias, "Blue Beam");
    assert_eq!(dev.fingerprint, b.fingerprint());
    assert!(dev.verified && dev.prism && dev.manual);
    // B learned about A from the introduction, with A's proven certificate.
    let seen = b.svc.devices();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].alias, "Pink Beam");
    assert_eq!(seen[0].fingerprint, a.fingerprint());
    assert!(seen[0].verified);

    let src = tempfile::tempdir().unwrap();
    let single = src.path().join("report.pdf");
    write(&single, &noise(300_000, 1));
    let trip = src.path().join("Trip");
    write(&trip.join("a.jpg"), &noise(1000, 2));
    write(&trip.join("day 2").join("b.txt"), b"second day");
    write(&trip.join("empty.bin"), b"");

    let mut a = a;
    let ids = a
        .svc
        .send(
            std::slice::from_ref(&dev.id),
            vec![SendItem::Path(single.clone()), SendItem::Path(trip.clone())],
        )
        .unwrap();
    let req = b.request().await;
    assert_eq!(req.device.alias, "Pink Beam");
    assert_eq!(req.file_count, 4);
    assert!(req.verified);
    let names: Vec<&str> = req.files.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "report.pdf",
            "Trip/a.jpg",
            "Trip/day 2/b.txt",
            "Trip/empty.bin"
        ]
    );
    b.svc.respond(&req.id, true, None);
    let out = a.transfer_over(&ids[0]).await;
    assert_eq!(out.state, TransferState::Done, "{out:?}");
    assert_eq!(out.done, out.total);
    let inc = b.transfer_over(&req.id).await;
    assert_eq!(inc.state, TransferState::Done, "{inc:?}");
    assert_eq!(sha(&b.folder.join("report.pdf")), sha(&single));
    assert_eq!(
        sha(&b.folder.join("Trip").join("a.jpg")),
        sha(&trip.join("a.jpg"))
    );
    assert_eq!(
        std::fs::read(b.folder.join("Trip").join("day 2").join("b.txt")).unwrap(),
        b"second day"
    );
    assert_eq!(
        std::fs::metadata(b.folder.join("Trip").join("empty.bin"))
            .unwrap()
            .len(),
        0
    );
    assert!(leftovers(&b.folder).is_empty());

    // The same again: nothing is overwritten.
    let ids = a
        .svc
        .send(
            std::slice::from_ref(&dev.id),
            vec![SendItem::Path(single.clone())],
        )
        .unwrap();
    let req = b.request().await;
    b.svc.respond(&req.id, true, None);
    assert_eq!(a.transfer_over(&ids[0]).await.state, TransferState::Done);
    assert!(b.folder.join("report (1).pdf").exists());

    // Text shows up as a message, no files.
    let ids = a
        .svc
        .send(
            std::slice::from_ref(&dev.id),
            vec![SendItem::Text(
                "https://example.com/file.zip ahoj 👋".into(),
            )],
        )
        .unwrap();
    let msg = b
        .wait("the message", |e| match e {
            SendEvent::Message(m) => Some(m.clone()),
            _ => None,
        })
        .await;
    assert_eq!(msg.text, "https://example.com/file.zip ahoj 👋");
    assert_eq!(msg.device.alias, "Pink Beam");
    assert_eq!(a.transfer_over(&ids[0]).await.state, TransferState::Done);
    assert!(
        b.svc
            .history()
            .iter()
            .any(|h| h.text.as_deref() == Some("https://example.com/file.zip ahoj 👋"))
    );
    assert_eq!(a.svc.history().len(), 3);

    a.svc.stop().await;
    b.svc.stop().await;
    assert!(!a.svc.is_running());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn declined_busy_and_withdrawn_requests() {
    let mut a = node("Pink Beam", |_| {}).await;
    let mut b = node("Blue Beam", |_| {}).await;
    let mut c = node("Gold Beam", |_| {}).await;
    let to_b = a.add(&b).await;
    let c_to_b = c.add(&b).await;
    let src = tempfile::tempdir().unwrap();
    let f = src.path().join("x.bin");
    write(&f, b"x");

    // Declined.
    let ids = a
        .svc
        .send(
            std::slice::from_ref(&to_b.id),
            vec![SendItem::Path(f.clone())],
        )
        .unwrap();
    let req = b.request().await;
    b.svc.respond(&req.id, false, None);
    let t = a.transfer_over(&ids[0]).await;
    assert_eq!(t.state, TransferState::Declined);
    assert_eq!(t.error.as_deref(), Some("declined"));

    // While B decides about A's files, C is told B is busy.
    let ids = a
        .svc
        .send(
            std::slice::from_ref(&to_b.id),
            vec![SendItem::Path(f.clone())],
        )
        .unwrap();
    let req = b.request().await;
    let cid = c
        .svc
        .send(
            std::slice::from_ref(&c_to_b.id),
            vec![SendItem::Path(f.clone())],
        )
        .unwrap();
    assert_eq!(c.transfer_over(&cid[0]).await.state, TransferState::Busy);
    // A changes its mind: B's request closes.
    a.svc.cancel(&ids[0]).await;
    let id = req.id.clone();
    let reason = b
        .wait("the request to close", move |e| match e {
            SendEvent::RequestClosed { id: rid, reason } if *rid == id => Some(reason.clone()),
            _ => None,
        })
        .await;
    assert_eq!(reason, "cancelled");
    assert!(b.svc.pending_request().is_none());
    assert_eq!(
        a.svc
            .transfers()
            .iter()
            .find(|t| t.id == ids[0])
            .unwrap()
            .state,
        TransferState::Cancelled
    );

    // Only some files.
    let g = src.path().join("y.bin");
    write(&g, b"yy");
    let ids = a
        .svc
        .send(
            std::slice::from_ref(&to_b.id),
            vec![SendItem::Path(f.clone()), SendItem::Path(g.clone())],
        )
        .unwrap();
    let req = b.request().await;
    let only = req
        .files
        .iter()
        .find(|x| x.name == "y.bin")
        .unwrap()
        .id
        .clone();
    b.svc.respond(&req.id, true, Some(vec![only]));
    let t = a.transfer_over(&ids[0]).await;
    assert_eq!(t.state, TransferState::Done);
    assert!(
        t.files
            .iter()
            .any(|x| x.name == "x.bin" && x.state == FileState::Skipped)
    );
    assert!(b.folder.join("y.bin").exists());
    assert!(!b.folder.join("x.bin").exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pin_and_favourites() {
    let mut a = node("Pink Beam", |_| {}).await;
    let mut b = node("Blue Beam", |c| c.pin = Some("4821".into())).await;
    let to_b = a.add(&b).await;
    let src = tempfile::tempdir().unwrap();
    let f = src.path().join("secret.txt");
    write(&f, b"psst");

    let ids = a
        .svc
        .send(
            std::slice::from_ref(&to_b.id),
            vec![SendItem::Path(f.clone())],
        )
        .unwrap();
    let wrong = a
        .wait("a PIN request", |e| match e {
            SendEvent::NeedPin { wrong, .. } => Some(*wrong),
            _ => None,
        })
        .await;
    assert!(!wrong);
    a.svc.provide_pin(&ids[0], Some("0000".into()));
    let wrong = a
        .wait("a PIN request again", |e| match e {
            SendEvent::NeedPin { wrong, .. } => Some(*wrong),
            _ => None,
        })
        .await;
    assert!(wrong);
    a.svc.provide_pin(&ids[0], Some("4821".into()));
    let req = b.request().await;
    b.svc.respond(&req.id, true, None);
    assert_eq!(a.transfer_over(&ids[0]).await.state, TransferState::Done);

    // A favourite's files come in without asking.
    let mut c = b.cfg.clone();
    c.favourites = vec![a.fingerprint()];
    c.pin = None;
    b.svc.set_config(c);
    let ids = a
        .svc
        .send(
            std::slice::from_ref(&to_b.id),
            vec![SendItem::Path(f.clone())],
        )
        .unwrap();
    assert_eq!(a.transfer_over(&ids[0]).await.state, TransferState::Done);
    assert!(b.folder.join("secret (1).txt").exists());
    assert!(
        b.svc
            .devices()
            .iter()
            .any(|d| d.favourite && d.fingerprint == a.fingerprint())
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn big_files_go_over_several_connections() {
    let mut a = node("Pink Beam", |_| {}).await;
    let mut b = node("Blue Beam", |_| {}).await;
    let to_b = a.add(&b).await;
    let src = tempfile::tempdir().unwrap();
    let big = src.path().join("movie.mkv");
    write(&big, &noise(40 * 1024 * 1024 + 12_345, 7));
    let small = src.path().join("notes.txt");
    write(&small, b"notes");
    let ids = a
        .svc
        .send(
            std::slice::from_ref(&to_b.id),
            vec![SendItem::Path(big.clone()), SendItem::Path(small.clone())],
        )
        .unwrap();
    let req = b.request().await;
    b.svc.respond(&req.id, true, None);
    let t = a.transfer_over(&ids[0]).await;
    assert_eq!(t.state, TransferState::Done, "{t:?}");
    assert!(t.fast);
    assert_eq!(t.done, t.total);
    let got = b.transfer_over(&req.id).await;
    assert_eq!(got.state, TransferState::Done);
    // The receiving side shows the several connections too.
    assert!(got.fast);
    assert_eq!(sha(&b.folder.join("movie.mkv")), sha(&big));
    assert_eq!(std::fs::read(b.folder.join("notes.txt")).unwrap(), b"notes");
    assert!(leftovers(&b.folder).is_empty());

    // With several connections turned off, the same file goes in one piece.
    let mut c = a.cfg.clone();
    c.fast = false;
    a.svc.set_config(c);
    let ids = a
        .svc
        .send(
            std::slice::from_ref(&to_b.id),
            vec![SendItem::Path(big.clone())],
        )
        .unwrap();
    let req = b.request().await;
    b.svc.respond(&req.id, true, None);
    let t = a.transfer_over(&ids[0]).await;
    assert_eq!(t.state, TransferState::Done);
    assert!(!t.fast);
    assert!(!b.transfer_over(&req.id).await.fast);
    assert_eq!(sha(&b.folder.join("movie (1).mkv")), sha(&big));
}

/// What another app sends (no client certificate, its own field values), including names that
/// try to leave the folder.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn other_apps_and_hostile_names() {
    let mut b = node("Blue Beam", |c| c.favourites = vec!["CLAIMED".into()]).await;
    let http = reqwest::Client::builder()
        .danger_accept_invalid_certs(true)
        .no_proxy()
        .build()
        .unwrap();
    let base = format!("https://127.0.0.1:{}{API}", b.port());

    let info = http
        .get(format!("{base}/info"))
        .send()
        .await
        .unwrap()
        .json::<serde_json::Value>()
        .await
        .unwrap();
    assert_eq!(info["alias"], "Blue Beam");
    assert_eq!(info["deviceModel"], "Prism");
    assert_eq!(info["fingerprint"], b.fingerprint());

    let body = serde_json::json!({
        "info": {"alias": "Phone", "version": "2.1", "deviceModel": "Pixel", "deviceType": "mobile",
                 "fingerprint": "CLAIMED", "port": 53317, "protocol": "https", "download": false},
        "files": {
            "f1": {"id": "f1", "fileName": "../../evil.txt", "size": 4, "fileType": "text/plain", "sha256": null, "preview": null,
                   "metadata": {"modified": "2026-01-01T10:00:00Z", "accessed": null}},
            "f2": {"id": "f2", "fileName": "C:\\Windows\\win.ini", "size": 2, "fileType": "application/octet-stream", "sha256": null, "preview": null},
            "f3": {"id": "f3", "fileName": "ok/CON.txt", "size": 3, "fileType": "text/plain"}
        }
    });
    let post = http
        .post(format!("{base}/prepare-upload"))
        .json(&body)
        .send();
    // Claiming a favourite's fingerprint without its certificate still asks.
    let (resp, req) = tokio::join!(post, async {
        let r = b.request().await;
        assert!(!r.verified);
        b.svc.respond(&r.id, true, None);
        r
    });
    let resp = resp.unwrap();
    assert_eq!(resp.status(), 200);
    let p: PrepareUploadResponse = resp.json().await.unwrap();
    assert_eq!(p.session_id, req.id);
    // A wrong token is refused.
    let bad = http
        .post(format!("{base}/upload"))
        .query(&[
            ("sessionId", p.session_id.as_str()),
            ("fileId", "f1"),
            ("token", "nope"),
        ])
        .body("evil")
        .send()
        .await
        .unwrap();
    assert_eq!(bad.status(), 403);
    for (id, data) in [("f1", "evil"), ("f2", "ww"), ("f3", "con")] {
        let r = http
            .post(format!("{base}/upload"))
            .query(&[
                ("sessionId", p.session_id.as_str()),
                ("fileId", id),
                ("token", p.files[id].as_str()),
            ])
            .body(data)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200, "{id}");
    }
    assert_eq!(b.transfer_over(&req.id).await.state, TransferState::Done);
    assert_eq!(
        std::fs::read_to_string(b.folder.join("evil.txt")).unwrap(),
        "evil"
    );
    assert_eq!(
        std::fs::read_to_string(b.folder.join("win.ini")).unwrap(),
        "ww"
    );
    assert_eq!(
        std::fs::read_to_string(b.folder.join("ok").join("_CON.txt")).unwrap(),
        "con"
    );
    assert!(!b.folder.parent().unwrap().join("evil.txt").exists());

    // Too much data for the announced size is refused.
    let body = serde_json::json!({
        "info": {"alias": "Phone", "version": "2.1", "fingerprint": "X2"},
        "files": {"g": {"id": "g", "fileName": "small.bin", "size": 2, "fileType": "application/octet-stream"}}
    });
    let post = http
        .post(format!("{base}/prepare-upload"))
        .json(&body)
        .send();
    let (resp, _) = tokio::join!(post, async {
        let r = b.request().await;
        b.svc.respond(&r.id, true, None);
    });
    let p: PrepareUploadResponse = resp.unwrap().json().await.unwrap();
    let r = http
        .post(format!("{base}/upload"))
        .query(&[
            ("sessionId", p.session_id.as_str()),
            ("fileId", "g"),
            ("token", p.files["g"].as_str()),
        ])
        .body("too long")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 400);
    let t = b.transfer_over(&p.session_id).await;
    assert_eq!(t.state, TransferState::Failed);
    assert!(!b.folder.join("small.bin").exists());
    assert!(leftovers(&b.folder).is_empty());

    // A text from another app.
    let body = serde_json::json!({
        "info": {"alias": "Phone", "version": "2.0", "fingerprint": "X3"},
        "files": {"t": {"id": "t", "fileName": "abc.txt", "size": 5, "fileType": "text/plain", "preview": "hello"}}
    });
    let r = http
        .post(format!("{base}/prepare-upload"))
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 204);
    let m = b
        .wait("the message", |e| match e {
            SendEvent::Message(m) => Some(m.clone()),
            _ => None,
        })
        .await;
    assert_eq!(m.text, "hello");

    // The sender gives up halfway: the half file goes away.
    let body = serde_json::json!({
        "info": {"alias": "Phone", "version": "2.1", "fingerprint": "X4"},
        "files": {"h": {"id": "h", "fileName": "half.bin", "size": 10, "fileType": "application/octet-stream"}}
    });
    let post = http
        .post(format!("{base}/prepare-upload"))
        .json(&body)
        .send();
    let (resp, _) = tokio::join!(post, async {
        let r = b.request().await;
        b.svc.respond(&r.id, true, None);
    });
    let p: PrepareUploadResponse = resp.unwrap().json().await.unwrap();
    let r = http
        .post(format!("{base}/cancel"))
        .query(&[("sessionId", p.session_id.as_str())])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let t = b.transfer_over(&p.session_id).await;
    assert_eq!(t.state, TransferState::Cancelled);
    assert_eq!(t.error.as_deref(), Some("cancelledByOther"));
    assert!(leftovers(&b.folder).is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_taken_port_is_reported_or_avoided() {
    let a = node("Pink Beam", |_| {}).await;
    let taken = a.port();
    let dir = tempfile::tempdir().unwrap();
    let mut c = cfg(dir.path(), "Red Beam");
    c.port = taken;
    let svc = SendService::new();
    let st = svc.start(c).await.unwrap();
    assert!(st.running);
    assert_ne!(st.port, taken);
    assert!(st.other_port);
    svc.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn bad_addresses_say_why() {
    let a = node("Pink Beam", |_| {}).await;
    assert_eq!(
        a.svc.add_device("not an address").await.unwrap_err(),
        "badAddress"
    );
    // Nothing listens there.
    let free = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    assert_eq!(
        a.svc
            .add_device(&format!("127.0.0.1:{free}"))
            .await
            .unwrap_err(),
        "unreachable"
    );
    // Ourselves.
    assert_eq!(
        a.svc
            .add_device(&format!("127.0.0.1:{}", a.port()))
            .await
            .unwrap_err(),
        "itsMe"
    );
    assert!(
        a.svc
            .send(&["nobody".into()], vec![SendItem::Text("x".into())])
            .is_err()
    );
}

/// Says over HTTPS, without a certificate, that the device with this fingerprint is at `port`
/// (GHSA-65fm-7m56-7r96).
async fn claim(victim: &Node, fingerprint: &str, port: u16) {
    let plain = reqwest::Client::builder()
        .danger_accept_invalid_certs(true)
        .no_proxy()
        .build()
        .unwrap();
    let r = plain
        .post(format!("https://127.0.0.1:{}{API}/register", victim.port()))
        .json(&serde_json::json!({
            "alias": "Trusted", "version": "2.1", "deviceModel": "Prism", "deviceType": "desktop",
            "fingerprint": fingerprint, "port": port, "protocol": "https", "download": false
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
}

fn entry(n: &Node, fingerprint: &str) -> Option<Device> {
    n.svc
        .devices()
        .into_iter()
        .find(|d| d.fingerprint == fingerprint)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_known_device_cannot_be_taken_over_by_its_fingerprint() {
    let mut v = node("Victim", |_| {}).await;
    let mut t = node("Trusted", |_| {}).await;
    let mut x = node("Attacker", |_| {}).await;
    let to_t = v.add(&t).await;
    assert!(to_t.verified);

    claim(&v, &t.fingerprint(), x.port()).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    let d = entry(&v, &t.fingerprint()).unwrap();
    assert_eq!((d.port, d.verified), (t.port(), true));

    let ids = v
        .svc
        .send(
            std::slice::from_ref(&to_t.id),
            vec![SendItem::Text("for the trusted device".into())],
        )
        .unwrap();
    let text = t
        .wait("the text", |e| match e {
            SendEvent::Message(m) => Some(m.text.clone()),
            _ => None,
        })
        .await;
    assert_eq!(text, "for the trusted device");
    assert_eq!(v.transfer_over(&ids[0]).await.state, TransferState::Done);
    while let Ok(e) = x.rx.try_recv() {
        assert!(!matches!(e, SendEvent::Message(_) | SendEvent::Request(_)));
    }
}

/// Someone else answers at a known device's address: they get nothing, not even file names.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nothing_is_sent_to_another_certificate() {
    let mut v = node("Victim", |_| {}).await;
    let t = node("Trusted", |_| {}).await;
    let mut x = node("Attacker", |_| {}).await;
    let mut d = v.add(&t).await;
    d.port = x.port();
    v.svc
        .inner
        .st
        .lock()
        .devices
        .insert(d.id.clone(), d.clone());
    let ids = v
        .svc
        .send(
            std::slice::from_ref(&d.id),
            vec![SendItem::Text("not for you".into())],
        )
        .unwrap();
    let end = v.transfer_over(&ids[0]).await;
    assert_eq!(
        (end.state, end.error.as_deref()),
        (TransferState::Failed, Some("identityChanged"))
    );
    while let Ok(e) = x.rx.try_recv() {
        assert!(!matches!(e, SendEvent::Message(_) | SendEvent::Request(_)));
    }
}

/// A favourite's fingerprint claimed by a device never seen before isn't shown as the favourite;
/// the favourite itself is found at its new address, because it proves who it is.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn only_a_proof_makes_a_favourite_and_moves_it() {
    let t = node("Trusted", |_| {}).await;
    let x = node("Attacker", |_| {}).await;
    let fp = t.fingerprint();
    let v = node("Victim", |c| c.favourites = vec![t.fingerprint()]).await;
    claim(&v, &fp, x.port()).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    let d = entry(&v, &fp).unwrap();
    assert!(!d.favourite && !d.verified, "{d:?}");

    // (One question in 2 s for an address.)
    tokio::time::sleep(Duration::from_millis(1600)).await;
    claim(&v, &fp, t.port()).await;
    for _ in 0..50 {
        if entry(&v, &fp).is_some_and(|d| d.verified) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let d = entry(&v, &fp).unwrap();
    assert!(d.favourite && d.verified && d.port == t.port(), "{d:?}");

    // It moves (an old address in the list): the claim alone is enough to look, the proof to move.
    let mut old = d.clone();
    old.port = 9;
    v.svc.inner.st.lock().devices.insert(old.id.clone(), old);
    tokio::time::sleep(Duration::from_millis(2100)).await;
    claim(&v, &fp, t.port()).await;
    for _ in 0..50 {
        if entry(&v, &fp).is_some_and(|d| d.port == t.port()) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let d = entry(&v, &fp).unwrap();
    assert!(d.favourite && d.verified && d.port == t.port(), "{d:?}");
}

#[tokio::test]
async fn chosen_path_is_checked_in_both_directions_and_carries_the_file() {
    let mut a = node("A", |_| {}).await;
    let mut b = node("B", |_| {}).await;
    let peer = a.add(&b).await;
    let ids = [peer.id.clone()];
    let urls = a.svc.routes(&peer.id).await;
    assert_eq!(urls.network.as_deref(), Some(peer.ip.as_str()));
    assert!(urls.ethernet.is_none());
    assert_eq!(
        b.svc
            .routes(&a.fingerprint())
            .await
            .incoming_network
            .as_deref(),
        Some("127.0.0.1")
    );
    let bad = a.svc.send_selected(
        &ids,
        &["169.254.20.7".into()],
        vec![SendItem::Text("test".into())],
    );
    assert_eq!(bad.unwrap_err(), "routeChanged");
    assert!(a.svc.transfers().is_empty());
    let src = tempfile::tempdir().unwrap();
    let path = src.path().join("test.bin");
    write(&path, &noise(100_000, 1));
    let sent = a
        .svc
        .send_selected(
            &ids,
            std::slice::from_ref(&peer.ip),
            vec![SendItem::Path(path.clone())],
        )
        .unwrap();
    let req = b.request().await;
    b.svc.respond(&req.id, true, None);
    let out = a.transfer_over(&sent[0]).await;
    assert_eq!(out.state, TransferState::Done);
    assert_eq!(out.peer_ip, peer.ip);
    assert_eq!(b.transfer_over(&req.id).await.state, TransferState::Done);
    assert_eq!(sha(&path), sha(&b.folder.join("test.bin")));
    a.svc.stop().await;
    b.svc.stop().await;
}

#[tokio::test]
async fn direct_heartbeat_proves_identity_and_never_sends_files() {
    let a = node("Sender", |_| {}).await;
    let b = node("Receiver", |_| {}).await;
    let (client, _) = a.svc.inner.running().unwrap();
    let result = crate::client::cable_info(&client, "127.0.0.1".parse().unwrap(), b.port())
        .await
        .unwrap();
    assert_eq!(result.fingerprint, b.fingerprint());
    assert!(b.svc.devices().is_empty());
    let peer = a.add(&b).await;
    assert!(a.svc.check_route(&peer.id, &peer.ip).await);
    assert!(!a.svc.check_route(&peer.id, "169.254.20.1").await);
    assert!(!a.svc.check_route("other", &peer.ip).await);
    assert!(a.svc.transfers().is_empty());
    assert!(b.svc.transfers().is_empty());
    a.svc.stop().await;
    b.svc.stop().await;
}

// Only the desktop can dial. The laptop never learns the desktop's listening
// port, so its file must travel on the authenticated receive session.
async fn one_way(laptop: &mut Node, desktop: &Node) -> Device {
    let ip = std::net::Ipv4Addr::LOCALHOST;
    let (client, _) = desktop.svc.inner.running().unwrap();
    let info = crate::client::cable_info(&client, ip.into(), laptop.port())
        .await
        .unwrap();
    let peer = crate::service::device_from(
        &info,
        ip.into(),
        laptop.port(),
        true,
        Some(info.fingerprint.clone()),
        false,
    );
    desktop.svc.inner.upsert_device(peer.clone());
    crate::duplex::offer(&desktop.svc.inner, ip, &peer);
    let id = desktop.fingerprint();
    tokio::time::timeout(Duration::from_secs(6), async {
        loop {
            if let Some(d) = laptop.svc.devices().into_iter().find(|d| {
                d.id == id
                    && laptop
                        .svc
                        .inner
                        .st
                        .lock()
                        .disc
                        .links
                        .for_device(d)
                        .is_some()
            }) {
                assert_ne!(d.port, desktop.port());
                return d;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the desktop did not offer its receiver")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn duplex_both_pcs_send_and_receive_with_only_one_dialer() {
    let mut a = node("Laptop", |_| {}).await;
    let mut b = node("Desktop", |_| {}).await;
    let peer = one_way(&mut a, &b).await;
    let addr = vec![peer.ip.clone()];
    let mut wrong = peer.clone();
    wrong.ip = "169.254.1.23".into();
    assert!(
        a.svc
            .inner
            .st
            .lock()
            .disc
            .links
            .for_device(&wrong)
            .is_none()
    );
    wrong = peer.clone();
    wrong.fingerprint = "someone else".into();
    assert!(
        a.svc
            .inner
            .st
            .lock()
            .disc
            .links
            .for_device(&wrong)
            .is_none()
    );
    assert_eq!(
        a.svc.routes(&b.fingerprint()).await.network.as_ref(),
        Some(&peer.ip)
    );
    assert_eq!(
        b.svc.routes(&a.fingerprint()).await.network.as_ref(),
        Some(&peer.ip)
    );
    let source = tempfile::tempdir().unwrap();
    let file = source.path().join("from-laptop.bin");
    let back = source.path().join("from-desktop.bin");
    write(&file, &noise(33 * 1024 * 1024, 123));
    write(&back, &noise(144444, 56));
    let out = a
        .svc
        .send_selected(
            &[b.fingerprint()],
            &addr,
            vec![SendItem::Path(file.clone())],
        )
        .unwrap();
    let rev = b
        .svc
        .send_selected(
            &[a.fingerprint()],
            &addr,
            vec![SendItem::Path(back.clone())],
        )
        .unwrap();
    let request = b.request().await;
    let reverse = a.request().await;
    assert!(!b.folder.join("from-laptop.bin").exists());
    b.svc.respond(&request.id, true, None);
    a.svc.respond(&reverse.id, true, None);
    let sent = a.transfer_over(&out[0]).await;
    assert_eq!(sent.state, TransferState::Done, "{sent:?}");
    assert!(sent.fast);
    assert_eq!(b.transfer_over(&rev[0]).await.state, TransferState::Done);
    assert_eq!(sha(&file), sha(&b.folder.join("from-laptop.bin")));
    assert_eq!(sha(&back), sha(&a.folder.join("from-desktop.bin")));
    b.svc.stop().await;
    tokio::time::timeout(Duration::from_secs(3), async {
        while a.svc.inner.st.lock().disc.links.for_device(&peer).is_some() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    a.svc.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn duplex_preserves_pin_decline_and_withdrawal() {
    let mut a = node("Laptop", |_| {}).await;
    let mut b = node("Desktop", |c| c.pin = Some("1234".into())).await;
    let peer = one_way(&mut a, &b).await;
    let tmp = tempfile::tempdir().unwrap();
    let f = tmp.path().join("private.txt");
    write(&f, b"must not arrive");
    for withdraw in [false, true] {
        let out = a
            .svc
            .send_selected(
                std::slice::from_ref(&peer.id),
                std::slice::from_ref(&peer.ip),
                vec![SendItem::Path(f.clone())],
            )
            .unwrap();
        a.wait("PIN", |e| {
            matches!(e, SendEvent::NeedPin { wrong: false, .. }).then_some(())
        })
        .await;
        a.svc.provide_pin(&out[0], Some("1234".into()));
        let req = b.request().await;
        if withdraw {
            a.svc.cancel(&out[0]).await;
            b.wait("withdrawal", |e| {
                matches!(e, SendEvent::RequestClosed { id, .. } if id==&req.id).then_some(())
            })
            .await;
            assert_eq!(
                a.transfer_over(&out[0]).await.state,
                TransferState::Cancelled
            );
        } else {
            b.svc.respond(&req.id, false, None);
            assert_eq!(
                a.transfer_over(&out[0]).await.state,
                TransferState::Declined
            );
        }
        assert!(!b.folder.join("private.txt").exists());
    }
    a.svc.stop().await;
    b.svc.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn duplex_disconnect_closes_the_prompt_and_can_reconnect() {
    let mut a = node("Laptop", |_| {}).await;
    let mut b = node("Desktop", |_| {}).await;
    let peer = one_way(&mut a, &b).await;
    let tmp = tempfile::tempdir().unwrap();
    let f = tmp.path().join("again.txt");
    write(&f, b"reconnected");
    let send = |svc: &SendService| {
        svc.send_selected(
            std::slice::from_ref(&peer.id),
            std::slice::from_ref(&peer.ip),
            vec![SendItem::Path(f.clone())],
        )
        .unwrap()
    };
    let first = send(&a.svc);
    let req = b.request().await;
    a.svc.inner.st.lock().disc.links = Default::default();
    tokio::time::timeout(
        Duration::from_secs(5),
        b.wait("closed", |e| {
            matches!(e, SendEvent::RequestClosed { id, .. } if id==&req.id).then_some(())
        }),
    )
    .await
    .unwrap();
    assert_eq!(
        a.transfer_over(&first[0]).await.state,
        TransferState::Failed
    );
    assert!(!b.folder.join("again.txt").exists());
    one_way(&mut a, &b).await;
    let next = send(&a.svc);
    let req = b.request().await;
    b.svc.respond(&req.id, true, None);
    assert_eq!(a.transfer_over(&next[0]).await.state, TransferState::Done);
    assert_eq!(sha(&f), sha(&b.folder.join("again.txt")));
    a.svc.stop().await;
    b.svc.stop().await;
}
