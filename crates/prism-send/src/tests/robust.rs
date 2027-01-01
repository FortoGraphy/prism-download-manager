//! Senders that vanish, lie or flood, an app that is ended or frozen in the middle: receiving
//! goes on, nothing is lost and nothing fills the memory.

use super::*;
use crate::service::{MAX_DEVICES, TEXTS_A_MINUTE};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::Instant;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Another app on the network, without a certificate.
fn stranger() -> reqwest::Client {
    reqwest::Client::builder()
        .danger_accept_invalid_certs(true)
        .no_proxy()
        .http1_only()
        .build()
        .unwrap()
}

impl Node {
    fn url(&self, path: &str) -> String {
        format!("https://127.0.0.1:{}{path}", self.port())
    }
    fn offer(
        &self,
        c: &reqwest::Client,
        files: serde_json::Value,
    ) -> tokio::task::JoinHandle<reqwest::Result<reqwest::Response>> {
        tokio::spawn(
            c.post(self.url("/api/localsend/v2/prepare-upload"))
                .json(&serde_json::json!({
                    "info": {"alias": "Phone", "version": "2.1", "fingerprint": "F1",
                             "protocol": "http"},
                    "files": files,
                }))
                .send(),
        )
    }
    /// The files offered by a stranger and accepted here.
    async fn accepted(
        &mut self,
        c: &reqwest::Client,
        files: serde_json::Value,
    ) -> PrepareUploadResponse {
        let post = self.offer(c, files);
        let r = self.request().await;
        self.svc.respond(&r.id, true, None);
        let p: PrepareUploadResponse = post.await.unwrap().unwrap().json().await.unwrap();
        assert_eq!(p.session_id, r.id);
        p
    }
    fn upload(
        &self,
        c: &reqwest::Client,
        p: &PrepareUploadResponse,
        id: &str,
    ) -> reqwest::RequestBuilder {
        c.post(self.url("/api/localsend/v2/upload")).query(&[
            ("sessionId", p.session_id.as_str()),
            ("fileId", id),
            ("token", p.files[id].as_str()),
        ])
    }
    fn patience(&self, ms: u64) {
        self.svc.inner.st.lock().patience = Duration::from_millis(ms);
    }
    /// Somebody else can send now.
    async fn is_free(&mut self) {
        let c = stranger();
        let p = self
            .accepted(&c, serde_json::json!({"z": file("z", "after.txt", 2)}))
            .await;
        let r = self.upload(&c, &p, "z").body("ok").send().await.unwrap();
        assert_eq!(r.status(), 200);
        assert_eq!(
            self.transfer_over(&p.session_id).await.state,
            TransferState::Done
        );
    }
    /// Whether anything is noted as unfinished.
    fn notes_left(&self) -> bool {
        let dir = std::fs::read_dir(self.cfg.data_dir.join("send")).unwrap();
        let mut names = dir.flatten().map(|e| e.file_name());
        names.any(|n| n.to_string_lossy().starts_with("unfinished"))
    }
}

fn file(id: &str, name: &str, size: u64) -> serde_json::Value {
    serde_json::json!({"id": id, "fileName": name, "size": size,
                       "fileType": "application/octet-stream"})
}

fn text(t: &str) -> serde_json::Value {
    serde_json::json!({"t": {"id": "t", "fileName": "a.txt", "size": t.len(),
                             "fileType": "text/plain", "preview": t}})
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_question_closes_when_its_sender_vanishes() {
    let mut b = node("Blue Beam", |_| {}).await;
    let post = b.offer(&stranger(), serde_json::json!({"f": file("f", "a.bin", 5)}));
    let r = b.request().await;
    // The app was closed: no word, the connection just ends.
    post.abort();
    let id = r.id.clone();
    let reason = b
        .wait("the question to close", move |e| match e {
            SendEvent::RequestClosed { id: i, reason } if *i == id => Some(reason.clone()),
            _ => None,
        })
        .await;
    assert_eq!(reason, "cancelled");
    assert!(b.svc.pending_request().is_none());
    // A late answer does nothing.
    b.svc.respond(&r.id, true, None);
    b.is_free().await;
}

/// A phone's full storage takes what doesn't fit and loses it without a word: the sender hears
/// that the file isn't here, and the person why.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_file_on_a_full_drive_is_not_received() {
    let mut a = node("Pink Beam", |_| {}).await;
    let mut b = node("Blue Beam", |_| {}).await;
    let to_b = a.add(&b).await;
    let src = tempfile::tempdir().unwrap();
    // One goes in one piece, the other over several connections.
    let paths = [src.path().join("small.bin"), src.path().join("big.bin")];
    write(&paths[0], b"data");
    write(&paths[1], &noise(40 << 20, 5));
    let all: Vec<SendItem> = paths.iter().cloned().map(SendItem::Path).collect();
    for full in [true, false] {
        prism_engine::pretend::full(&b.folder, full);
        let ids = a.svc.send(std::slice::from_ref(&to_b.id), all.clone());
        let r = b.request().await;
        b.svc.respond(&r.id, true, None);
        let sent = a.transfer_over(&ids.unwrap()[0]).await;
        let inc = b.transfer_over(&r.id).await;
        assert!(leftovers(&b.folder).is_empty());
        if full {
            assert_eq!(inc.state, TransferState::Failed, "{inc:?}");
            assert_eq!(sent.state, TransferState::Failed, "{sent:?}");
            assert_eq!(inc.error.as_deref(), Some("diskFull"));
            assert!(
                paths
                    .iter()
                    .all(|p| !b.folder.join(p.file_name().unwrap()).exists())
            );
        } else {
            assert_eq!(inc.state, TransferState::Done, "{inc:?}");
            for p in &paths {
                assert_eq!(sha(&b.folder.join(p.file_name().unwrap())), sha(p));
            }
        }
    }
}

/// One of three files is gone before its turn: the sender says so, and nobody waits for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_file_that_cannot_be_sent_does_not_block_the_receiver() {
    let mut a = node("Pink Beam", |_| {}).await;
    let mut b = node("Blue Beam", |_| {}).await;
    let to_b = a.add(&b).await;
    let src = tempfile::tempdir().unwrap();
    let paths: Vec<PathBuf> = ["1.bin", "2.bin", "3.bin"]
        .iter()
        .map(|n| src.path().join(n))
        .collect();
    for p in &paths {
        write(p, b"data");
    }
    let ids = a
        .svc
        .send(
            std::slice::from_ref(&to_b.id),
            paths.iter().cloned().map(SendItem::Path).collect(),
        )
        .unwrap();
    let r = b.request().await;
    assert!(r.verified);
    assert!(b.svc.pending_request().unwrap().verified);
    std::fs::remove_file(&paths[1]).unwrap();
    b.svc.respond(&r.id, true, None);
    let out = a.transfer_over(&ids[0]).await;
    assert_eq!(
        (out.state, out.error.as_deref()),
        (TransferState::Partial, Some("fileMissing"))
    );
    let inc = b.transfer_over(&r.id).await;
    assert_eq!(
        (inc.state, inc.error.as_deref()),
        (TransferState::Partial, Some("someFailed"))
    );
    let state = |n: &str| inc.files.iter().find(|f| f.name == n).unwrap().state;
    assert_eq!(state("1.bin"), FileState::Done);
    assert_eq!(state("2.bin"), FileState::Failed);
    assert_eq!(std::fs::read(b.folder.join("3.bin")).unwrap(), b"data");
    assert!(leftovers(&b.folder).is_empty());
    assert!(!b.notes_left());
    b.is_free().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_transfer_that_stands_still_ends() {
    // Short only once the sender did its part: a busy computer may need a while for that.
    const LONG: u64 = 60_000;
    let mut b = node("Blue Beam", |_| {}).await;
    let c = stranger();
    // Nothing came at all.
    let p = b
        .accepted(&c, serde_json::json!({"f": file("f", "a.bin", 5)}))
        .await;
    b.patience(500);
    let t = b.transfer_over(&p.session_id).await;
    assert_eq!(
        (t.state, t.error.as_deref()),
        (TransferState::Failed, Some("connectionLost"))
    );

    // One of two came.
    b.patience(LONG);
    let two = serde_json::json!({"f": file("f", "one.bin", 5), "g": file("g", "two.bin", 5)});
    let p = b.accepted(&c, two).await;
    let r = b.upload(&c, &p, "f").body("12345").send().await.unwrap();
    assert_eq!(r.status(), 200);
    b.patience(500);
    let t = b.transfer_over(&p.session_id).await;
    assert_eq!(t.state, TransferState::Partial);
    assert!(b.folder.join("one.bin").exists());
    // Too late for the rest.
    let r = b.upload(&c, &p, "g").body("12345").send().await.unwrap();
    assert_eq!(r.status(), 403);

    // A slow file isn't a file that stands still.
    b.patience(LONG);
    let p = b
        .accepted(&c, serde_json::json!({"f": file("f", "slow.bin", 6)}))
        .await;
    let slow = futures_util::stream::unfold(0u32, |n| async move {
        tokio::time::sleep(Duration::from_millis(400)).await;
        (n < 3).then_some((Ok::<_, std::io::Error>("ab"), n + 1))
    });
    let send = tokio::spawn(
        b.upload(&c, &p, "f")
            .body(reqwest::Body::wrap_stream(slow))
            .send(),
    );
    let begun = |t: &TransferInfo| t.id == p.session_id && t.done > 0;
    while !send.is_finished() && !b.svc.transfers().iter().any(begun) {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    b.patience(100);
    assert_eq!(send.await.unwrap().unwrap().status(), 200);
    let t = b.transfer_over(&p.session_id).await;
    assert_eq!((t.state, t.done), (TransferState::Done, 6));

    // A part of a big file, then nothing: its piece goes away.
    b.patience(LONG);
    let p = b
        .accepted(&c, serde_json::json!({"f": file("f", "big.bin", 1000)}))
        .await;
    let r = c
        .post(b.url("/api/prism/v1/upload-part"))
        .query(&[
            ("sessionId", p.session_id.as_str()),
            ("fileId", "f"),
            ("token", p.files["f"].as_str()),
            ("offset", "0"),
            ("length", "5"),
        ])
        .body("12345")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(leftovers(&b.folder).len(), 1);
    b.patience(500);
    assert_eq!(
        b.transfer_over(&p.session_id).await.state,
        TransferState::Failed
    );
    assert!(leftovers(&b.folder).is_empty());
    assert!(!b.notes_left());
    b.patience(LONG);
    b.is_free().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_upload_that_breaks_off_is_given_up() {
    let mut b = node("Blue Beam", |_| {}).await;
    let c = stranger();
    let two = serde_json::json!({"f": file("f", "half.bin", 1000), "g": file("g", "g.bin", 2)});
    let p = b.accepted(&c, two).await;
    let half = futures_util::stream::unfold(0u32, |n| async move {
        if n > 0 {
            std::future::pending::<()>().await;
        }
        Some((Ok::<_, std::io::Error>(vec![1u8; 100]), n + 1))
    });
    let send = tokio::spawn(
        b.upload(&c, &p, "f")
            .header("content-length", 1000)
            .body(reqwest::Body::wrap_stream(half))
            .send(),
    );
    let moving = |b: &Node| b.svc.transfers()[0].done;
    let until = Instant::now() + Duration::from_secs(20);
    while moving(&b) != 100 {
        assert!(Instant::now() < until);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    send.abort();
    while !leftovers(&b.folder).is_empty() || moving(&b) != 0 {
        assert!(Instant::now() < until, "the broken file stays");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // It can be sent again, and the transfer is complete then.
    let r = b
        .upload(&c, &p, "f")
        .body(vec![7u8; 1000])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let r = b.upload(&c, &p, "g").body("ok").send().await.unwrap();
    assert_eq!(r.status(), 200);
    let t = b.transfer_over(&p.session_id).await;
    assert_eq!(
        (t.state, t.done, t.error),
        (TransferState::Done, 1002, None)
    );
    assert_eq!(
        std::fs::read(b.folder.join("half.bin")).unwrap(),
        [7u8; 1000]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn texts_have_a_size_and_a_pace() {
    let mut b = node("Blue Beam", |_| {}).await;
    let c = stranger();
    for n in 0..TEXTS_A_MINUTE {
        let r = b.offer(&c, text(&format!("text {n}"))).await;
        assert_eq!(r.unwrap().unwrap().status(), 204);
    }
    assert_eq!(b.svc.history().len(), TEXTS_A_MINUTE as usize);
    // One more in the same minute asks like a file does, and nothing is lost.
    let post = b.offer(&c, text("one more"));
    let r = b.request().await;
    assert_eq!((r.file_count, r.text), (1, false));
    b.svc.respond(&r.id, false, None);
    assert_eq!(post.await.unwrap().unwrap().status(), 403);
    assert_eq!(b.svc.history().len(), TEXTS_A_MINUTE as usize);

    // A whole book is a file from the start.
    let mut d = node("Red Beam", |_| {}).await;
    let mut a = node("Pink Beam", |_| {}).await;
    let to_d = a.add(&d).await;
    let book = "ahoj ".repeat(20_000);
    let ids = a
        .svc
        .send(
            std::slice::from_ref(&to_d.id),
            vec![SendItem::Text(book.clone())],
        )
        .unwrap();
    let r = d.request().await;
    assert_eq!(r.files[0].name, "Text.txt");
    d.svc.respond(&r.id, true, None);
    assert_eq!(a.transfer_over(&ids[0]).await.state, TransferState::Done);
    assert_eq!(
        std::fs::read_to_string(d.folder.join("Text.txt")).unwrap(),
        book
    );
}

/// The phone: a text is a question, and nothing of it is kept or shown before the answer.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_text_asks_first_on_a_phone() {
    let mut a = node("Pink Beam", |_| {}).await;
    let mut b = node("Blue Beam", |c| c.ask_before_text = true).await;
    let to_b = a.add(&b).await;
    let send = |a: &Node| {
        a.svc
            .send(
                std::slice::from_ref(&to_b.id),
                vec![SendItem::Text("tajné".into())],
            )
            .unwrap()
            .remove(0)
    };
    let id = send(&a);
    let r = loop {
        match b.rx.recv().await.unwrap() {
            SendEvent::Request(r) => break r,
            SendEvent::Message(m) => panic!("shown without asking: {m:?}"),
            _ => {}
        }
    };
    assert!(r.text && r.files.is_empty());
    assert_eq!((r.total, r.file_count), (6, 0));
    assert_eq!(b.svc.pending_request().unwrap().id, r.id);
    assert!(b.svc.history().is_empty());
    b.svc.respond(&r.id, false, None);
    assert_eq!(a.transfer_over(&id).await.state, TransferState::Declined);
    assert!(b.svc.history().is_empty());

    let id = send(&a);
    let r = b.request().await;
    b.svc.answer(&r.id, true, Vec::new());
    let m = b
        .wait("the text", |e| match e {
            SendEvent::Message(m) => Some(m.clone()),
            _ => None,
        })
        .await;
    assert_eq!((m.id, m.text.as_str()), (r.id, "tajné"));
    assert_eq!(a.transfer_over(&id).await.state, TransferState::Done);
    assert_eq!(b.svc.history().len(), 1);
    assert!(b.svc.pending_request().is_none());
    b.is_free().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_answer_without_an_end_is_not_read() {
    let a = node("Pink Beam", |_| {}).await;
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let sent = Arc::new(AtomicU64::new(0));
    let count = sent.clone();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            let count = count.clone();
            tokio::spawn(async move {
                let mut b = [0u8; 4096];
                let n = s.read(&mut b).await.unwrap_or(0);
                if !b[..n].starts_with(b"POST") {
                    return; // The try over HTTPS.
                }
                let head = "HTTP/1.1 200 OK\r\ncontent-length: 99999999999\r\n\r\n{\"alias\":\"";
                let _ = s.write_all(head.as_bytes()).await;
                while s.write_all(&[b'a'; 65536]).await.is_ok() {
                    count.fetch_add(65536, Ordering::Relaxed);
                }
            });
        }
    });
    let t = Instant::now();
    let r = a.svc.add_device(&format!("127.0.0.1:{port}")).await;
    assert_eq!(r.unwrap_err(), "notCompatible");
    assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
    // What fits into the sockets on the way, not what comes in four seconds.
    assert!(sent.load(Ordering::Relaxed) < 16 << 20);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn long_lists_pass_and_long_nonsense_does_not() {
    let mut b = node("Blue Beam", |_| {}).await;
    let c = stranger();
    let r = c
        .post(b.url("/api/localsend/v2/register"))
        .body(format!(
            r#"{{"alias":"A","fingerprint":"{}"}}"#,
            "a".repeat(100_000)
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 413);

    // Thousands of files: megabytes, and all of them arrive in the question.
    let many: serde_json::Map<String, serde_json::Value> = (0..12_000)
        .map(|n| {
            let id = format!("{:032}", n);
            let f = file(
                &id,
                &format!("Holiday 2026/day {}/IMG_{n:05}.jpg", n % 9),
                1,
            );
            (id, f)
        })
        .collect();
    let many = serde_json::Value::Object(many);
    assert!(many.to_string().len() > 1 << 20);
    let first = b.offer(&c, many.clone());
    let r = b.request().await;
    assert_eq!((r.file_count, r.files.len()), (12_000, 500));
    assert_eq!(r.more.len(), 11_500);
    // A second list meanwhile is refused with the usual answer, not with a broken connection.
    let second = b.offer(&stranger(), many.clone()).await.unwrap().unwrap();
    assert_eq!(second.status(), 409);
    b.svc.respond(&r.id, true, None);
    let p: PrepareUploadResponse = first.await.unwrap().unwrap().json().await.unwrap();
    assert_eq!(p.files.len(), 12_000);
    c.post(b.url("/api/localsend/v2/cancel"))
        .query(&[("sessionId", p.session_id.as_str())])
        .send()
        .await
        .unwrap();
    assert_eq!(
        b.transfer_over(&p.session_id).await.state,
        TransferState::Cancelled
    );

    // A PIN is asked for by an answer the sender gets to read.
    let mut with_pin = b.cfg.clone();
    with_pin.pin = Some("1234".into());
    b.svc.set_config(with_pin);
    let r = b.offer(&stranger(), many).await.unwrap().unwrap();
    assert_eq!(r.status(), 401);
    b.svc.set_config(b.cfg.clone());
    b.is_free().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_address_cannot_take_every_connection() {
    let mut b = node("Blue Beam", |_| {}).await;
    let connect = || tokio::net::TcpStream::connect(("127.0.0.1", b.port()));
    let mut held = Vec::new();
    for _ in 0..32 {
        held.push(connect().await.unwrap());
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    let mut one_more = connect().await.unwrap();
    let closed = tokio::time::timeout(Duration::from_secs(5), one_more.read(&mut [0u8; 16])).await;
    assert!(matches!(closed, Ok(Ok(0) | Err(_))), "{closed:?}");
    drop(held);
    tokio::time::sleep(Duration::from_millis(300)).await;
    b.is_free().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn invented_devices_do_not_flood_the_list() {
    let mut b = node("Blue Beam", |_| {}).await;
    while b.rx.try_recv().is_ok() {}
    let mut d = Device {
        id: String::new(),
        alias: "Nobody".into(),
        model: None,
        device_type: DeviceType::Mobile,
        ip: "10.0.0.1".into(),
        port: 1,
        https: true,
        fingerprint: String::new(),
        verified: false,
        prism: false,
        favourite: false,
        manual: false,
        last_seen: now_ms(),
    };
    let t = Instant::now();
    for n in 0..5_000 {
        d.id = format!("INVENTED{n}");
        d.fingerprint = d.id.clone();
        b.svc.inner.upsert_device(d.clone());
    }
    let took = t.elapsed();
    assert_eq!(b.svc.devices().len(), MAX_DEVICES);
    tokio::time::sleep(Duration::from_millis(700)).await;
    let mut lists = Vec::new();
    while let Ok(e) = b.rx.try_recv() {
        if let SendEvent::Devices(l) = e {
            lists.push(l.len());
        }
    }
    // A few times a second, and the last one is up to date.
    assert!(
        lists.len() as u128 <= 4 + took.as_millis() / 250,
        "{} lists in {took:?}",
        lists.len()
    );
    assert_eq!(lists.last(), Some(&MAX_DEVICES));

    // A real one, proven by its certificate, still gets in.
    let a = node("Pink Beam", |_| {}).await;
    a.add(&b).await;
    assert!(b.svc.devices().iter().any(|d| d.alias == "Pink Beam"));
    assert_eq!(b.svc.devices().len(), MAX_DEVICES);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_dead_socket_is_replaced() {
    let mut a = node("Pink Beam", |_| {}).await;
    let mut b = node("Blue Beam", |_| {}).await;
    let to_b = a.add(&b).await;
    let port = b.port();
    b.svc.inner.broken.store(true, Ordering::Relaxed);
    // The waiting `accept` is still the good one; the next one fails.
    drop(tokio::net::TcpStream::connect(("127.0.0.1", port)).await);
    let until = Instant::now() + Duration::from_secs(20);
    while b.svc.inner.broken.load(Ordering::Relaxed) {
        assert!(Instant::now() < until, "nobody opened a new socket");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(b.port(), port);
    let ids = a
        .svc
        .send(
            std::slice::from_ref(&to_b.id),
            vec![SendItem::Text("still here".into())],
        )
        .unwrap();
    assert_eq!(a.transfer_over(&ids[0]).await.state, TransferState::Done);
    b.is_free().await;
}

/// The phone woke up: new sockets, but never under a running transfer.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn waking_up_opens_new_sockets_between_transfers() {
    let mut b = node("Blue Beam", |_| {}).await;
    let port = b.port();
    async fn opened(b: &Node, times: u64) {
        let until = Instant::now() + Duration::from_secs(20);
        while b.svc.inner.reopened.load(Ordering::Relaxed) < times {
            assert!(Instant::now() < until, "nobody opened a new socket");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        // Once is enough.
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert_eq!(b.svc.inner.reopened.load(Ordering::Relaxed), times);
    }
    let c = stranger();
    // Not frozen: nothing happens.
    b.svc.wake(false);
    opened(&b, 0).await;

    let p = b
        .accepted(&c, serde_json::json!({"f": file("f", "a.bin", 5)}))
        .await;
    b.svc.wake(true);
    opened(&b, 0).await;
    let r = b.upload(&c, &p, "f").body("12345").send().await.unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(
        b.transfer_over(&p.session_id).await.state,
        TransferState::Done
    );
    opened(&b, 1).await;
    assert_eq!(b.port(), port);
    b.is_free().await;

    // Found out without being told: the clock stood still.
    b.svc.inner.sleep_for_test(600_000);
    b.svc.wake(false);
    opened(&b, 2).await;
    assert_eq!(b.port(), port);
    b.is_free().await;
    b.svc.wake(false);
    opened(&b, 2).await;
}

/// The phone was frozen between two files for longer than a transfer may stand still.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_frozen_app_does_not_give_up_the_transfer() {
    let mut b = node("Blue Beam", |_| {}).await;
    b.patience(30_000);
    let c = stranger();
    let p = b
        .accepted(&c, serde_json::json!({"f": file("f", "a.bin", 5)}))
        .await;
    {
        let mut st = b.svc.inner.st.lock();
        let i = st.incoming.as_mut().unwrap();
        i.quiet_since = Instant::now().checked_sub(Duration::from_secs(60)).unwrap();
        b.svc.inner.sleep_for_test(60_000);
    }
    tokio::time::sleep(Duration::from_millis(600)).await;
    let r = b.upload(&c, &p, "f").body("12345").send().await.unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(
        b.transfer_over(&p.session_id).await.state,
        TransferState::Done
    );
}

/// More files than events fit, a slow list, and a screen that isn't reading at all.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_received_file_reaches_the_list() {
    const N: usize = 1_500;
    let mut a = node("Pink Beam", |_| {}).await;
    let mut b = node("Blue Beam", |_| {}).await;
    let listed = Arc::new(std::sync::Mutex::new(Vec::new()));
    let list = listed.clone();
    b.svc.on_received(move |path, from| {
        std::thread::sleep(Duration::from_millis(1));
        assert_eq!(from, "Pink Beam");
        assert!(path.exists());
        list.lock().unwrap().push(path.to_path_buf());
        // A list that breaks once doesn't stop the rest.
        assert!(!path.ends_with("7.txt"), "broken on purpose");
    });
    let to_b = a.add(&b).await;
    let mut window = b.svc.events();
    let src = tempfile::tempdir().unwrap();
    let dir = src.path().join("Many");
    for n in 0..N {
        write(&dir.join(format!("{n}.txt")), n.to_string().as_bytes());
    }
    let ids = a
        .svc
        .send(std::slice::from_ref(&to_b.id), vec![SendItem::Path(dir)])
        .unwrap();
    let r = b.request().await;
    loop {
        if let Some(SendEvent::Request(seen)) = window.next().await {
            assert_eq!(seen.id, r.id);
            break;
        }
    }
    b.svc.respond(&r.id, true, None);
    let t = a.transfer_over(&ids[0]).await;
    assert_eq!(t.state, TransferState::Done, "{:?}", t.error);
    let mut got = listed.lock().unwrap().clone();
    got.sort();
    got.dedup();
    assert_eq!(got.len(), N);
    // The events alone would have missed some.
    let mut missed = false;
    loop {
        match b.rx.try_recv() {
            Ok(_) => {}
            Err(broadcast::error::TryRecvError::Lagged(_)) => missed = true,
            Err(_) => break,
        }
    }
    assert!(missed);
    assert!(!b.notes_left());

    // A window that slept through it: the question is closed, the end of the transfer comes.
    let (mut closed, mut last) = (false, None);
    b.svc.clear_history();
    loop {
        match window.next().await.unwrap() {
            SendEvent::RequestClosed { id, .. } => closed |= id == r.id,
            SendEvent::Transfer(t) => last = Some((t.id, t.state)),
            SendEvent::History(h) if h.is_empty() && last.is_some() => break,
            _ => {}
        }
    }
    assert!(closed);
    assert_eq!(last, Some((r.id.clone(), TransferState::Done)));
    // What it has seen the end of doesn't come back after the next gap, a new question does.
    for _ in 0..1_100 {
        b.svc.inner.emit_status();
    }
    let one = src.path().join("Many").join("1.txt");
    a.svc.send(&[to_b.id], vec![SendItem::Path(one)]).unwrap();
    b.request().await;
    loop {
        match window.next().await.unwrap() {
            SendEvent::Request(seen) => break assert_ne!(seen.id, r.id),
            SendEvent::Transfer(t) => assert_ne!(t.id, r.id),
            _ => {}
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn files_past_the_shown_ones_are_not_declined_silently() {
    let mut a = node("Pink Beam", |_| {}).await;
    let mut b = node("Blue Beam", |_| {}).await;
    let to_b = a.add(&b).await;
    let src = tempfile::tempdir().unwrap();
    let dir = src.path().join("Many");
    for n in 0..620 {
        write(&dir.join(format!("{n:03}.txt")), b"x");
    }
    let send = |a: &Node| {
        a.svc
            .send(
                std::slice::from_ref(&to_b.id),
                vec![SendItem::Path(dir.clone())],
            )
            .unwrap()
            .remove(0)
    };
    // The desktop's answer: the ticked ones of those it showed.
    let id = send(&a);
    let r = b.request().await;
    assert_eq!((r.files.len(), r.file_count, r.more.len()), (500, 620, 120));
    let ticked = r.files.iter().skip(1).map(|f| f.id.clone()).collect();
    b.svc.respond(&r.id, true, Some(ticked));
    assert_eq!(a.transfer_over(&id).await.state, TransferState::Done);
    let t = b.transfer_over(&r.id).await;
    assert_eq!((t.state, t.file_count), (TransferState::Done, 619));
    assert!(!b.folder.join("Many").join("000.txt").exists());
    assert!(b.folder.join("Many").join("619.txt").exists());

    // The phone's: what isn't wanted, also from the rest.
    std::fs::remove_dir_all(&b.folder).unwrap();
    let id = send(&a);
    let r = b.request().await;
    let mut skip = r.more.clone();
    skip.push(r.files[2].id.clone());
    b.svc.answer(&r.id, true, skip);
    assert_eq!(a.transfer_over(&id).await.state, TransferState::Done);
    assert_eq!(b.transfer_over(&r.id).await.file_count, 499);
    assert!(!b.folder.join("Many").join("002.txt").exists());
    assert!(!b.folder.join("Many").join("500.txt").exists());
}

/// The system ended the app in the middle of a big file.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_next_start_removes_half_a_file() {
    let mut b = node("Blue Beam", |_| {}).await;
    let c = stranger();
    let p = b
        .accepted(
            &c,
            serde_json::json!({"f": file("f", "film.mp4", 5_000_000)}),
        )
        .await;
    let part = c
        .post(b.url("/api/prism/v1/upload-part"))
        .query(&[
            ("sessionId", p.session_id.as_str()),
            ("fileId", "f"),
            ("token", p.files["f"].as_str()),
            ("offset", "0"),
            ("length", "3"),
        ])
        .body("abc")
        .send()
        .await
        .unwrap();
    assert_eq!(part.status(), 200);
    let half = b.folder.join("film.mp4.prismpart");
    assert_eq!(std::fs::metadata(&half).unwrap().len(), 5_000_000);
    write(&b.folder.join("not ours.prismpart"), b"x");

    let again = SendService::new();
    again.start(b.cfg.clone()).await.unwrap();
    assert!(!half.exists());
    assert!(b.folder.join("not ours.prismpart").exists());
    assert!(!b.notes_left());
    again.stop().await;
}

/// The whole file is here and only the answer is missing when the sender's app is closed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_whole_file_counts_although_its_sender_is_gone() {
    let mut b = node("Blue Beam", |_| {}).await;
    let (inside, go) = (
        Arc::new(AtomicUsize::new(0)),
        Arc::new(AtomicBool::new(false)),
    );
    let (i, g) = (inside.clone(), go.clone());
    b.svc.on_received(move |_, _| {
        i.fetch_add(1, Ordering::SeqCst);
        while !g.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(5));
        }
    });
    let c = stranger();
    let p = b
        .accepted(&c, serde_json::json!({"f": file("f", "a.bin", 5)}))
        .await;
    let send = tokio::spawn(b.upload(&c, &p, "f").body("12345").send());
    let until = Instant::now() + Duration::from_secs(20);
    while inside.load(Ordering::SeqCst) == 0 {
        assert!(Instant::now() < until);
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    send.abort();
    tokio::time::sleep(Duration::from_millis(300)).await;
    go.store(true, Ordering::SeqCst);
    let t = b.transfer_over(&p.session_id).await;
    assert_eq!((t.state, t.done), (TransferState::Done, 5));
    b.is_free().await;
}

/// A file of a cancelled transfer finishes just when another device's transfer begins, and both
/// call their file the same.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_late_file_stays_out_of_the_next_transfer() {
    let mut b = node("Blue Beam", |_| {}).await;
    let (inside, go) = (
        Arc::new(AtomicUsize::new(0)),
        Arc::new(AtomicBool::new(false)),
    );
    let (i, g) = (inside.clone(), go.clone());
    b.svc.on_received(move |_, _| {
        i.fetch_add(1, Ordering::SeqCst);
        while !g.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(5));
        }
    });
    let c = stranger();
    let p1 = b
        .accepted(&c, serde_json::json!({"f": file("f", "first.bin", 5)}))
        .await;
    let late = tokio::spawn(b.upload(&c, &p1, "f").body("11111").send());
    let until = Instant::now() + Duration::from_secs(20);
    while inside.load(Ordering::SeqCst) == 0 {
        assert!(Instant::now() < until);
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    b.svc.cancel(&p1.session_id).await;
    let p2 = b
        .accepted(&c, serde_json::json!({"f": file("f", "second.bin", 5)}))
        .await;
    go.store(true, Ordering::SeqCst);
    assert_eq!(late.await.unwrap().unwrap().status(), 200);
    // The ended transfer shows that this file made it.
    b.wait("the late file", |e| match e {
        SendEvent::Transfer(t) if t.id == p1.session_id => {
            (t.state.is_over() && t.files[0].state == FileState::Done).then_some(())
        }
        _ => None,
    })
    .await;
    let r = b.upload(&c, &p2, "f").body("22222").send().await.unwrap();
    assert_eq!(r.status(), 200, "taken by the first transfer's file");
    let t = b.transfer_over(&p2.session_id).await;
    assert_eq!(t.state, TransferState::Done);
    // The whole file of the cancelled transfer isn't lost either.
    assert_eq!(std::fs::read(b.folder.join("first.bin")).unwrap(), b"11111");
    assert_eq!(
        std::fs::read(b.folder.join("second.bin")).unwrap(),
        b"22222"
    );
    assert_eq!(inside.load(Ordering::SeqCst), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_nameless_file_with_a_hostile_id_stays_in_the_folder() {
    let mut b = node("Blue Beam", |_| {}).await;
    let c = stranger();
    let id = "/../../e";
    let p = b
        .accepted(
            &c,
            serde_json::json!({id: file(id, "..", 3), "big": file("big", "x", 0)}),
        )
        .await;
    let r = b.upload(&c, &p, id).body("bad").send().await.unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(std::fs::read(b.folder.join("file-e")).unwrap(), b"bad");
    assert!(!b.folder.parent().unwrap().join("e").exists());

    // Sizes that don't fit into a number together.
    b.svc.cancel(&p.session_id).await;
    let post = b.offer(
        &c,
        serde_json::json!({"a": file("a", "a", u64::MAX), "b": file("b", "b", u64::MAX)}),
    );
    let r = b.request().await;
    assert_eq!(r.total, u64::MAX);
    b.svc.respond(&r.id, false, None);
    assert_eq!(post.await.unwrap().unwrap().status(), 403);
}

/// Stopping closes the question on the screen too.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stopping_closes_the_question() {
    let mut b = node("Blue Beam", |_| {}).await;
    let post = b.offer(&stranger(), serde_json::json!({"f": file("f", "a.bin", 5)}));
    let r = b.request().await;
    b.svc.stop().await;
    let id = b
        .wait("the question to close", |e| match e {
            SendEvent::RequestClosed { id, .. } => Some(id.clone()),
            _ => None,
        })
        .await;
    assert_eq!(id, r.id);
    let _ = post.await;
}

/// Another Prism like this one, as a stranger: it may send again what broke off.
const PRISM: Option<u32> = Some(PRISM_EXTENSION);
/// A released one, up to 1.4.4: it sends only parts of big files again, and says nothing about a
/// file it lost.
const EARLY: Option<u32> = Some(1);
/// Any other app of the protocol: what broke off is lost for it.
const OTHER: Option<u32> = None;

impl Node {
    /// `f` ("half.bin", 1000 bytes) and `g` ("g.bin", 2 bytes) from a Prism with this version of
    /// its additions, or from another app.
    async fn offered_by(
        &mut self,
        c: &reqwest::Client,
        prism: Option<u32>,
    ) -> PrepareUploadResponse {
        let mut info = serde_json::json!({"alias": "Pink Beam", "version": "2.1",
                                          "fingerprint": "F1", "protocol": "http"});
        if let Some(version) = prism {
            info["prism"] = serde_json::json!({"version": version, "parts": true});
        }
        let post = tokio::spawn(
            c.post(self.url("/api/localsend/v2/prepare-upload"))
                .json(&serde_json::json!({
                    "info": info,
                    "files": {"f": file("f", "half.bin", 1000), "g": file("g", "g.bin", 2)},
                }))
                .send(),
        );
        let r = self.request().await;
        assert_eq!(r.device.prism, prism.is_some());
        self.svc.respond(&r.id, true, None);
        post.await.unwrap().unwrap().json().await.unwrap()
    }
    /// The connection of this upload breaks after 100 bytes.
    async fn breaks_off(&self, p: &PrepareUploadResponse, upload: reqwest::RequestBuilder) {
        let before = self.last(p).done;
        let some = futures_util::stream::unfold(0u32, |n| async move {
            if n > 0 {
                std::future::pending::<()>().await;
            }
            Some((Ok::<_, std::io::Error>(vec![1u8; 100]), n + 1))
        });
        let send = tokio::spawn(upload.body(reqwest::Body::wrap_stream(some)).send());
        let until = Instant::now() + Duration::from_secs(20);
        while self.last(p).done != before + 100 {
            assert!(Instant::now() < until);
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        send.abort();
        while self.last(p).done != before {
            assert!(Instant::now() < until, "nobody noticed the break");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
    /// `f` breaks off in the middle, `g` is still to come.
    async fn one_breaks_off(
        &mut self,
        c: &reqwest::Client,
        prism: Option<u32>,
    ) -> PrepareUploadResponse {
        let p = self.offered_by(c, prism).await;
        let upload = self.upload(c, &p, "f").header("content-length", 1000);
        self.breaks_off(&p, upload).await;
        let until = Instant::now() + Duration::from_secs(20);
        while self.state_of(&p, "half.bin") != FileState::Failed {
            assert!(Instant::now() < until, "the file still counts");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(leftovers(&self.folder).is_empty());
        p
    }
    async fn sends(
        &self,
        c: &reqwest::Client,
        p: &PrepareUploadResponse,
        id: &str,
        body: Vec<u8>,
    ) -> u16 {
        let r = self.upload(c, p, id).body(body).send().await;
        r.unwrap().status().as_u16()
    }
    async fn says_cancel(&self, c: &reqwest::Client, p: &PrepareUploadResponse, unsent: bool) {
        let mut q = vec![("sessionId", p.session_id.as_str())];
        if unsent {
            q.push(("unsent", "true"));
        }
        let r = c.post(self.url("/api/localsend/v2/cancel")).query(&q);
        assert_eq!(r.send().await.unwrap().status(), 200);
    }
    /// The transfer as the screen shows it now.
    fn last(&self, p: &PrepareUploadResponse) -> TransferInfo {
        let all = self.svc.transfers();
        all.into_iter().find(|t| t.id == p.session_id).unwrap()
    }
    fn state_of(&self, p: &PrepareUploadResponse, name: &str) -> FileState {
        let t = self.last(p);
        t.files.iter().find(|f| f.name == name).unwrap().state
    }
    /// Whether another device would hear "busy".
    fn is_busy(&self) -> bool {
        self.svc.inner.st.lock().incoming.is_some()
    }
    /// How the transfer ended, as the screen shows it without waiting for anything.
    fn ended(&self, p: &PrepareUploadResponse) -> (TransferState, Option<String>) {
        assert!(!self.is_busy());
        let t = self.last(p);
        (t.state, t.error)
    }
}

/// The connection of one file breaks and the others arrive before it is sent again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_broken_file_may_come_after_the_others() {
    let mut b = node("Blue Beam", |_| {}).await;
    let c = stranger();
    let p = b.one_breaks_off(&c, PRISM).await;
    assert_eq!(b.sends(&c, &p, "g", b"ok".into()).await, 200);
    // The answer to that one may get lost too, and it changes nothing.
    assert_eq!(b.sends(&c, &p, "g", b"ok".into()).await, 200);
    let t = b.last(&p);
    assert_eq!((t.state, t.done), (TransferState::Sending, 2));
    assert_eq!(b.sends(&c, &p, "f", vec![7; 1000]).await, 200);
    // Nothing is waited for any more.
    assert_eq!(b.ended(&p), (TransferState::Done, None));
    let t = b.transfer_over(&p.session_id).await;
    assert_eq!((t.state, t.done), (TransferState::Done, 1002));
    let states: Vec<_> = t.files.iter().map(|f| (f.state, f.done)).collect();
    assert_eq!(states, [(FileState::Done, 2), (FileState::Done, 1000)]);
    let half = std::fs::read(b.folder.join("half.bin")).unwrap();
    assert_eq!(half, [7; 1000]);
    b.is_free().await;
}

/// The same when the last of the others can't be taken: that one won't come again, the broken
/// one does.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_refused_file_does_not_take_the_broken_one_with_it() {
    let mut b = node("Blue Beam", |_| {}).await;
    let c = stranger();
    let p = b.one_breaks_off(&c, PRISM).await;
    // More than was offered.
    assert_eq!(b.sends(&c, &p, "g", b"too much".into()).await, 400);
    assert_eq!(b.last(&p).state, TransferState::Sending);
    assert_eq!(b.sends(&c, &p, "f", vec![7; 1000]).await, 200);
    let partial = (TransferState::Partial, Some("someFailed".to_string()));
    assert_eq!(b.ended(&p), partial);
    assert_eq!(b.state_of(&p, "half.bin"), FileState::Done);
    assert_eq!(b.state_of(&p, "g.bin"), FileState::Failed);

    // The other way round nobody waits for what was refused, unless it comes after all.
    for comes in [false, true] {
        let p = b.one_breaks_off(&c, PRISM).await;
        assert_eq!(b.sends(&c, &p, "f", vec![7; 1001]).await, 400);
        if comes {
            assert_eq!(b.sends(&c, &p, "f", vec![7; 1000]).await, 200);
            assert!(b.is_busy(), "the other file is still to come");
        }
        assert_eq!(b.sends(&c, &p, "g", b"ok".into()).await, 200);
        let whole = (TransferState::Done, None);
        assert_eq!(b.ended(&p), if comes { whole } else { partial.clone() });
        let came: u64 = b.last(&p).files.iter().map(|f| f.done).sum();
        assert_eq!(came, if comes { 1002 } else { 2 });
    }
    assert!(leftovers(&b.folder).is_empty());
    b.is_free().await;
}

/// Another app sends nothing twice, and a released Prism no whole file: with the last one the
/// transfer is over, the screen says that something is missing, and the next offer gets in.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nobody_waits_for_an_app_that_sends_nothing_again() {
    let mut b = node("Blue Beam", |_| {}).await;
    let c = stranger();
    for (n, app) in [OTHER, EARLY].into_iter().enumerate() {
        let p = b.one_breaks_off(&c, app).await;
        // The rest isn't lost with it.
        assert!(b.is_busy());
        assert_eq!(b.sends(&c, &p, "g", b"ok".into()).await, 200);
        let partial = (TransferState::Partial, Some("someFailed".to_string()));
        assert_eq!(b.ended(&p), partial, "{app:?}");
        assert_eq!(b.state_of(&p, "half.bin"), FileState::Failed);
        assert_eq!(b.state_of(&p, "g.bin"), FileState::Done);
        let name = ["g.bin", "g (1).bin"][n];
        assert_eq!(std::fs::read(b.folder.join(name)).unwrap(), b"ok");
    }
    b.is_free().await;
}

/// A released Prism does send a part of a big file again: that one is waited for.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_broken_part_may_come_after_the_others() {
    let mut b = node("Blue Beam", |_| {}).await;
    let c = stranger();
    for app in [EARLY, PRISM] {
        let p = b.offered_by(&c, app).await;
        let part = |offset: u32, body: Vec<u8>| {
            let to = c.post(b.url("/api/prism/v1/upload-part")).query(&[
                ("sessionId", p.session_id.as_str()),
                ("fileId", "f"),
                ("token", p.files["f"].as_str()),
                ("offset", &offset.to_string()),
                ("length", "500"),
            ]);
            to.header("content-length", 500).body(body)
        };
        let sent = async |r: reqwest::RequestBuilder| r.send().await.unwrap().status();
        assert_eq!(sent(part(0, vec![7; 500])).await, 200);
        b.breaks_off(&p, part(500, Vec::new())).await;
        assert_eq!(b.sends(&c, &p, "g", b"ok".into()).await, 200);
        assert_eq!(b.last(&p).state, TransferState::Sending, "{app:?}");
        assert_eq!(sent(part(500, vec![8; 500])).await, 200);
        assert_eq!(b.ended(&p), (TransferState::Done, None), "{app:?}");
        let shown = b.last(&p).files;
        let half = shown.iter().find(|f| f.name.starts_with("half")).unwrap();
        let half = std::fs::read(half.path.as_ref().unwrap()).unwrap();
        assert_eq!(half, [[7; 500], [8; 500]].concat());
    }
    b.is_free().await;
}

/// This Prism sends a broken file again, so it has to say so, and the released ones have to take
/// it for a Prism with parts still.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn this_prism_says_that_it_sends_again() {
    let b = node("Blue Beam", |_| {}).await;
    let info = b.svc.inner.our_info(None);
    assert!(info.sends_again());
    let said = serde_json::to_value(&info).unwrap();
    assert!(said["prism"]["version"].as_u64() >= Some(1));
    assert_eq!(said["prism"]["parts"], true);
}

/// The Prism that would send the broken file again is gone: others can send after forty seconds.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_broken_file_is_not_waited_for_without_end() {
    let mut b = node("Blue Beam", |_| {}).await;
    let c = stranger();
    let p = b.one_breaks_off(&c, PRISM).await;
    assert_eq!(b.sends(&c, &p, "g", b"ok".into()).await, 200);
    let quiet_for = |b: &Node, secs| {
        let mut st = b.svc.inner.st.lock();
        let i = st.incoming.as_mut().unwrap();
        i.quiet_since = Instant::now()
            .checked_sub(Duration::from_secs(secs))
            .unwrap();
    };
    // Its next try may come until then.
    quiet_for(&b, 30);
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(b.last(&p).state, TransferState::Sending);
    quiet_for(&b, 41);
    let t = b.transfer_over(&p.session_id).await;
    let why = t.error.as_deref();
    assert_eq!(
        (t.state, why),
        (TransferState::Partial, Some("connectionLost"))
    );
    assert_eq!(b.state_of(&p, "half.bin"), FileState::Failed);
    assert_eq!(b.sends(&c, &p, "f", vec![7; 1000]).await, 403);
    b.is_free().await;
}

/// Nothing is left but the broken file, and somebody has had enough: that's the end at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn waiting_for_a_broken_file_can_be_cancelled() {
    let mut b = node("Blue Beam", |_| {}).await;
    let c = stranger();
    let cancelled = TransferState::Cancelled;
    for who in ["the receiver", "the sender", "the sender can't send it"] {
        let p = b.one_breaks_off(&c, PRISM).await;
        assert_eq!(b.sends(&c, &p, "g", b"ok".into()).await, 200);
        assert!(b.is_busy(), "{who}");
        let end = match who {
            "the receiver" => {
                b.svc.cancel(&p.session_id).await;
                (cancelled, None)
            }
            "the sender" => {
                b.says_cancel(&c, &p, false).await;
                (cancelled, Some("cancelledByOther".to_string()))
            }
            _ => {
                b.says_cancel(&c, &p, true).await;
                (TransferState::Partial, Some("someFailed".to_string()))
            }
        };
        assert_eq!(b.ended(&p), end, "{who}");
        assert_eq!(b.sends(&c, &p, "f", vec![7; 1000]).await, 403, "{who}");
        assert_eq!(b.state_of(&p, "g.bin"), FileState::Done, "{who}");
        assert!(leftovers(&b.folder).is_empty());
        b.is_free().await;
    }
}
