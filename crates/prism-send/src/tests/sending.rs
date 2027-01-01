//! Sending to devices that vanish, stand still or drop off for a moment, and cancelling at a bad
//! time: a transfer always ends, soon, and what can arrive arrives.

use super::*;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Instant;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// What another device answers to a request with this path.
#[derive(Clone)]
enum Reply {
    Ok(String),
    Status(u16),
    Says(u16, &'static str),
    /// The same without reading what is sent.
    Refuses(u16, &'static str),
    /// Takes the request and says nothing more.
    Silence,
    /// Takes it, and the connection ends.
    Broken,
    /// Doesn't even read what is sent.
    Deaf,
}

/// Another app in the network, over plain HTTP; one request per connection.
struct Other {
    port: u16,
    door: Arc<Door>,
    task: tokio::task::JoinHandle<()>,
}

#[derive(Default)]
struct Door {
    /// How many came in.
    came: AtomicUsize,
    /// Nobody is to listen on the port.
    away: AtomicBool,
    /// Nobody does.
    shut: AtomicBool,
}

impl Drop for Other {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn other(reply: impl Fn(&str) -> Reply + Send + Sync + 'static) -> Other {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let door = Arc::new(Door::default());
    let (d, reply) = (door.clone(), Arc::new(reply));
    let task = tokio::spawn(async move {
        let mut l = Some(l);
        loop {
            let Some(open) = &l else {
                if d.away.load(Ordering::SeqCst) {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                } else {
                    l = tokio::net::TcpListener::bind(("127.0.0.1", port))
                        .await
                        .ok();
                    d.shut.store(l.is_none(), Ordering::SeqCst);
                }
                continue;
            };
            let accept = tokio::time::timeout(Duration::from_millis(100), open.accept()).await;
            if let Ok(Ok((s, _))) = accept {
                d.came.fetch_add(1, Ordering::SeqCst);
                let (d, reply) = (d.clone(), reply.clone());
                tokio::spawn(async move { answer(s, &d, &*reply).await });
            } else if d.away.load(Ordering::SeqCst) {
                // Nobody is left on the way in, or their files would break off.
                l = None;
                d.shut.store(true, Ordering::SeqCst);
            }
        }
    });
    Other { port, door, task }
}

async fn answer(
    mut s: tokio::net::TcpStream,
    door: &Door,
    reply: &(dyn Fn(&str) -> Reply + Send + Sync),
) {
    let mut got = Vec::new();
    let mut buf = vec![0u8; 64 * 1024];
    let head = loop {
        let n = s.read(&mut buf).await.unwrap_or(0);
        got.extend_from_slice(&buf[..n]);
        if n == 0 || !b"POST".iter().zip(&got).all(|(a, b)| a == b) {
            return; // The try over HTTPS.
        }
        if let Some(end) = got.windows(4).position(|w| w == b"\r\n\r\n") {
            break end + 4;
        }
    };
    let text = String::from_utf8_lossy(&got[..head]).to_lowercase();
    let path = text.split(' ').nth(1).unwrap_or_default().to_string();
    let len = text
        .lines()
        .find_map(|l| l.strip_prefix("content-length: "));
    let len = len.and_then(|l| l.parse::<usize>().ok()).unwrap_or(0);
    let reply = if path.contains("/register") {
        Reply::Ok(r#"{"alias":"Other","fingerprint":"OTHER"}"#.into())
    } else {
        reply(&path)
    };
    if let Reply::Deaf = reply {
        return std::future::pending().await;
    }
    if let Reply::Refuses(code, what) = reply {
        let body = format!(r#"{{"message":"{what}"}}"#);
        let head = format!(
            "HTTP/1.1 {code} X\r\ncontent-length: {}\r\n\r\n",
            body.len()
        );
        // What has come by now stays unread, and that breaks the connection.
        tokio::time::sleep(Duration::from_millis(100)).await;
        let _ = s.write_all((head + &body).as_bytes()).await;
        return;
    }
    let mut left = len - (got.len() - head).min(len);
    while left > 0 {
        match s.read(&mut buf).await {
            Ok(n) if n > 0 => left -= n.min(left),
            _ => return,
        }
    }
    let (code, body) = match reply {
        Reply::Ok(body) => (200, body),
        Reply::Status(code) => (code, "{}".into()),
        Reply::Says(code, what) => (code, format!(r#"{{"message":"{what}"}}"#)),
        Reply::Broken => return,
        Reply::Silence | Reply::Deaf | Reply::Refuses(..) => {
            return std::future::pending().await;
        }
    };
    while door.away.load(Ordering::SeqCst) && !door.shut.load(Ordering::SeqCst) {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let head = format!(
        "HTTP/1.1 {code} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = s.write_all(head.as_bytes()).await;
    let _ = s.shutdown().await;
}

impl Node {
    async fn add_other(&self, o: &Other) -> String {
        let address = format!("127.0.0.1:{}", o.port);
        loop {
            // A busy computer may not make it in four seconds.
            match self.svc.add_device(&address).await {
                Ok(d) => return d.id,
                Err(e) => assert!(e == "unreachable" || e == "timeout", "{e}"),
            }
        }
    }
    async fn until(&self, what: &str, f: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(30);
        while !f() {
            assert!(Instant::now() < end, "{what}: {:?}", self.svc.transfers());
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }
    fn send(&self, to: &str, items: Vec<SendItem>) -> String {
        self.svc.send(&[to.to_string()], items).unwrap().remove(0)
    }
    fn state(&self, id: &str) -> TransferState {
        let t = self.svc.transfers();
        t.iter().find(|t| t.id == id).unwrap().state
    }
    async fn is(&self, id: &str, state: TransferState) {
        let until = Instant::now() + Duration::from_secs(30);
        while self.state(id) != state {
            assert!(Instant::now() < until, "{:?}", self.state(id));
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
}

fn folder(dir: &Path, n: usize) -> PathBuf {
    let dir = dir.join("Many");
    for n in 0..n {
        write(&dir.join(format!("{n:04}.txt")), b"x");
    }
    dir
}

/// Tokens for the files this sender just offered.
fn accept_all(a: &crate::service::Inner) -> Reply {
    let st = a.st.lock();
    let files: BTreeMap<_, _> = st
        .transfers
        .values()
        .filter(|t| !t.info.state.is_over())
        .flat_map(|t| t.file_done.keys())
        .map(|id| (id.clone(), "token".to_string()))
        .collect();
    let answer = PrepareUploadResponse {
        session_id: "s".into(),
        files,
    };
    Reply::Ok(serde_json::to_string(&answer).unwrap())
}

/// This Prism and another app that accepts every file and answers uploads with `upload`.
async fn accepting(
    upload: impl Fn(&str) -> Reply + Send + Sync + 'static,
) -> (Node, Other, String) {
    let a = node("Pink Beam", |_| {}).await;
    let sender = a.svc.inner.clone();
    let o = other(move |path| match path {
        p if p.contains("/prepare-upload") => accept_all(&sender),
        p if p.contains("/upload") => upload(p),
        _ => Reply::Ok("{}".into()),
    })
    .await;
    let to = a.add_other(&o).await;
    (a, o, to)
}

/// The other device left after a few of many files. Trying each of the others for seconds would
/// take hours, and keep a phone awake for as long.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_device_that_is_gone_ends_the_transfer_soon() {
    let came = Arc::new(AtomicUsize::new(0));
    let (n, src) = (came.clone(), tempfile::tempdir().unwrap());
    let (mut a, o, to) = accepting(move |_| {
        n.fetch_add(1, Ordering::SeqCst);
        Reply::Ok("{}".into())
    })
    .await;
    let id = a.send(&to, vec![SendItem::Path(folder(src.path(), 1_000))]);
    a.until("no file came", || came.load(Ordering::SeqCst) >= 5)
        .await;
    o.door.away.store(true, Ordering::SeqCst);
    let clock = Instant::now();
    let t = a.transfer_over(&id).await;
    assert!(
        clock.elapsed() < Duration::from_secs(25),
        "{:?}",
        clock.elapsed()
    );
    assert_eq!(
        (t.state, t.error.as_deref()),
        (TransferState::Partial, Some("unreachable"))
    );
    assert_eq!(t.done as usize, came.load(Ordering::SeqCst));
}

/// The Wi-Fi drops for a moment in the middle: everything still arrives.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_short_break_of_the_network_costs_no_file() {
    let came = Arc::new(AtomicUsize::new(0));
    let (n, src) = (came.clone(), tempfile::tempdir().unwrap());
    let (mut a, o, to) = accepting(move |_| {
        n.fetch_add(1, Ordering::SeqCst);
        Reply::Ok("{}".into())
    })
    .await;
    let id = a.send(&to, vec![SendItem::Path(folder(src.path(), 300))]);
    a.until("no file came", || came.load(Ordering::SeqCst) >= 5)
        .await;
    o.door.away.store(true, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(1_200)).await;
    o.door.away.store(false, Ordering::SeqCst);
    let t = a.transfer_over(&id).await;
    assert_eq!(
        (t.state, t.done),
        (TransferState::Done, 300),
        "{:?}",
        t.error
    );
    assert_eq!(came.load(Ordering::SeqCst), 300);
}

/// The files that were just on the way break off; they are sent again, not left out.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_file_that_breaks_off_is_sent_again() {
    let tries = Arc::new(AtomicUsize::new(0));
    let (n, src) = (tries.clone(), tempfile::tempdir().unwrap());
    let (mut a, _o, to) = accepting(move |_| match n.fetch_add(1, Ordering::SeqCst) {
        3 | 4 => Reply::Broken,
        _ => Reply::Ok("{}".into()),
    })
    .await;
    let id = a.send(&to, vec![SendItem::Path(folder(src.path(), 20))]);
    let t = a.transfer_over(&id).await;
    assert_eq!(
        (t.state, t.done),
        (TransferState::Done, 20),
        "{:?}",
        t.error
    );
    assert_eq!(tries.load(Ordering::SeqCst), 22);
}

/// What a Prism up to 1.4.4 answers when the first try broke off: it has the file already, or it
/// still waits for the rest of that try.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_older_prism_that_has_the_file_is_believed() {
    const HERE: Reply = Reply::Says(409, "Already received");
    const HELD: Reply = Reply::Says(409, "Already receiving");
    let src = tempfile::tempdir().unwrap();
    let one = src.path().join("one.txt");
    write(&one, b"12345");
    let (done, failed) = (TransferState::Done, TransferState::Failed);
    let cases: [(bool, &[Reply], TransferState, Option<&str>); 6] = [
        (true, &[Reply::Broken, HERE], done, None),
        (true, &[Reply::Broken, HELD, HELD, HERE], done, None),
        (true, &[Reply::Broken, HELD, Reply::Status(200)], done, None),
        // Nothing of it was sent before: this is no yes.
        (true, &[HERE], failed, Some("otherDeviceError")),
        // It says nothing about the file, so it's the break that is told.
        (
            true,
            &[Reply::Broken, Reply::Status(403)],
            failed,
            Some("connectionLost"),
        ),
        // Another app may mean anything by it.
        (
            false,
            &[Reply::Broken, HERE],
            failed,
            Some("connectionLost"),
        ),
    ];
    for (n, (prism, replies, state, error)) in cases.into_iter().enumerate() {
        let tried = Arc::new(AtomicUsize::new(0));
        let t = tried.clone();
        let replies: &'static [Reply] = replies.to_vec().leak();
        let (mut a, _o, to) =
            accepting(move |_| replies[t.fetch_add(1, Ordering::SeqCst)].clone()).await;
        a.svc.inner.st.lock().devices.get_mut(&to).unwrap().prism = prism;
        let id = a.send(&to, vec![SendItem::Path(one.clone())]);
        let t = a.transfer_over(&id).await;
        assert_eq!((t.state, t.error.as_deref()), (state, error), "{n}");
        assert_eq!(t.done, if state == done { 5 } else { 0 }, "{n}");
        assert_eq!(tried.load(Ordering::SeqCst), replies.len(), "{n}");
    }
}

/// An older Prism says so without reading the file, and the connection breaks under it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_repeated_file_listens_before_it_is_sent() {
    let src = tempfile::tempdir().unwrap();
    let film = src.path().join("film.mkv");
    write(&film, &noise(20 << 20, 1));
    let tried = Arc::new(AtomicUsize::new(0));
    let n = tried.clone();
    let (mut a, _o, to) = accepting(move |_| match n.fetch_add(1, Ordering::SeqCst) {
        0 => Reply::Broken,
        1 => Reply::Refuses(409, "Already receiving"),
        _ => Reply::Refuses(409, "Already received"),
    })
    .await;
    a.svc.inner.st.lock().devices.get_mut(&to).unwrap().prism = true;
    let id = a.send(&to, vec![SendItem::Path(film)]);
    let t = a.transfer_over(&id).await;
    assert_eq!(
        (t.state, t.done),
        (TransferState::Done, 20 << 20),
        "{:?}",
        t.error
    );
    assert_eq!(tried.load(Ordering::SeqCst), 3);
}

/// The other app is frozen: it's connected, but takes nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_device_that_takes_nothing_ends_the_transfer() {
    let (mut a, _o, to) = accepting(|_| Reply::Deaf).await;
    a.svc.inner.st.lock().patience = Duration::from_millis(1_000);
    let src = tempfile::tempdir().unwrap();
    let film = src.path().join("film.mkv");
    std::fs::File::create(&film)
        .unwrap()
        .set_len(1 << 30)
        .unwrap();
    let id = a.send(&to, vec![SendItem::Path(film)]);
    let t = a.transfer_over(&id).await;
    assert_eq!(
        (t.state, t.error.as_deref(), t.done),
        (TransferState::Failed, Some("connectionLost"), 0)
    );
}

/// What a device does with a whole file (into its gallery) may take longer than it may stand
/// still.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_device_that_is_still_saving_is_waited_for() {
    let (a, _o, to) = accepting(|_| Reply::Silence).await;
    a.svc.inner.st.lock().patience = Duration::from_millis(200);
    let src = tempfile::tempdir().unwrap();
    let id = a.send(&to, vec![SendItem::Path(folder(src.path(), 1))]);
    a.is(&id, TransferState::Sending).await;
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    assert_eq!(a.state(&id), TransferState::Sending);
    a.svc.cancel(&id).await;
}

/// Its user cancelled: the other files aren't offered to it one by one.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_transfer_ended_there_ends_here() {
    let tried = Arc::new(AtomicUsize::new(0));
    let (n, src) = (tried.clone(), tempfile::tempdir().unwrap());
    let (mut a, _o, to) = accepting(move |_| {
        n.fetch_add(1, Ordering::SeqCst);
        Reply::Status(403)
    })
    .await;
    let id = a.send(&to, vec![SendItem::Path(folder(src.path(), 200))]);
    let t = a.transfer_over(&id).await;
    assert_eq!(
        (t.state, t.error.as_deref()),
        (TransferState::Failed, Some("otherDeviceError"))
    );
    assert!(tried.load(Ordering::SeqCst) <= 3);
}

/// Older Prisms keep the question of a sender that vanished and are busy for everybody until
/// they are started again: stopping withdraws it, like cancelling does.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stopping_withdraws_what_nobody_answered_yet() {
    let withdrawn = Arc::new(AtomicUsize::new(0));
    let n = withdrawn.clone();
    let o = other(move |path| {
        if path.contains("/cancel") {
            n.fetch_add(1, Ordering::SeqCst);
        }
        Reply::Silence
    })
    .await;
    let a = node("Pink Beam", |_| {}).await;
    let to = a.add_other(&o).await;
    let ids: Vec<String> = (0..5)
        .map(|n| a.send(&to, vec![SendItem::Text(n.to_string())]))
        .collect();
    for id in &ids {
        a.is(id, TransferState::Waiting).await;
    }
    // It doesn't answer that either; the five wait together.
    let clock = Instant::now();
    a.svc.stop().await;
    assert!(
        clock.elapsed() < Duration::from_secs(6),
        "{:?}",
        clock.elapsed()
    );
    assert_eq!(withdrawn.load(Ordering::SeqCst), 5);
    for id in &ids {
        assert_eq!(a.state(id), TransferState::Cancelled);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancelling_shows_at_once() {
    let o = other(|_| Reply::Silence).await;
    let a = node("Pink Beam", |_| {}).await;
    let to = a.add_other(&o).await;
    let id = a.send(&to, vec![SendItem::Text("x".into())]);
    a.is(&id, TransferState::Waiting).await;
    let clock = Instant::now();
    let (_, seen) = tokio::join!(a.svc.cancel(&id), async {
        a.is(&id, TransferState::Cancelled).await;
        clock.elapsed()
    });
    assert!(seen < Duration::from_millis(1_500), "{seen:?}");
}

/// The yes was on its way when the user cancelled: the other device would wait for the files.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_yes_after_the_cancel_is_taken_back() {
    let told = Arc::new(parking_lot::Mutex::new(Vec::<String>::new()));
    let t = told.clone();
    let o = other(move |path| {
        if path.contains("/cancel") {
            t.lock().push(path.to_string());
        } else if path.contains("/prepare-upload") {
            tokio::task::block_in_place(|| {
                let end = Instant::now() + Duration::from_secs(20);
                while t.lock().is_empty() && Instant::now() < end {
                    std::thread::sleep(Duration::from_millis(10));
                }
            });
            return Reply::Ok(r#"{"sessionId":"late","files":{}}"#.into());
        }
        Reply::Ok("{}".into())
    })
    .await;
    let a = node("Pink Beam", |_| {}).await;
    let to = a.add_other(&o).await;
    let id = a.send(&to, vec![SendItem::Text("x".into())]);
    a.is(&id, TransferState::Waiting).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    a.svc.cancel(&id).await;
    let late = || told.lock().iter().any(|p| p.contains("sessionid=late"));
    a.until("it still waits", late).await;
    assert_eq!(a.state(&id), TransferState::Cancelled);
}

/// Every file left would connect to the other device once more, just to break off.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nothing_more_is_sent_after_a_cancel() {
    let (a, o, to) = accepting(|_| Reply::Silence).await;
    let src = tempfile::tempdir().unwrap();
    let id = a.send(&to, vec![SendItem::Path(folder(src.path(), 500))]);
    a.is(&id, TransferState::Sending).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let before = o.door.came.load(Ordering::SeqCst);
    a.svc.cancel(&id).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let after = o.door.came.load(Ordering::SeqCst);
    assert!(after - before <= 4, "{} connections", after - before);
}

/// Cancelled at every possible moment, also just when the other side says yes: it stays
/// cancelled, and nobody waits for anything.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cancelled_transfer_never_comes_back() {
    let a = node("Pink Beam", |_| {}).await;
    let b = node("Blue Beam", |c| c.favourites = vec![a.fingerprint()]).await;
    let to = a.add(&b).await.id;
    let src = tempfile::tempdir().unwrap();
    let dir = folder(src.path(), 400);
    for n in 0..150u64 {
        let id = a.send(&to, vec![SendItem::Path(dir.clone())]);
        tokio::time::sleep(Duration::from_micros(n * 400)).await;
        a.svc.cancel(&id).await;
        let state = a.state(&id);
        assert!(state.is_over(), "{n}: {state:?}");
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    let alive = |s: &SendService| s.transfers().iter().filter(|t| !t.state.is_over()).count();
    assert_eq!(alive(&a.svc), 0);
    let until = Instant::now() + Duration::from_secs(10);
    while alive(&b.svc) > 0 || b.svc.inner.st.lock().incoming.is_some() {
        assert!(Instant::now() < until, "the receiver still waits");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(leftovers(&b.folder).is_empty());
}

/// Others know this device by its port: leaving the screen and coming back keeps it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_port_stays_after_a_restart() {
    let free = |p: u16| std::net::TcpListener::bind(("127.0.0.1", p)).is_ok();
    // The one above it is held all the time: another run of this test takes other ports, also
    // while this one is stopped.
    let (_ours, port) = (30_010..40_000)
        .step_by(20)
        .filter_map(|p| Some((std::net::TcpListener::bind(("127.0.0.1", p + 15)).ok()?, p)))
        .find(|(_, p)| free(*p))
        .unwrap();
    let a = node("Pink Beam", |c| c.port = port).await;
    for n in 0..40 {
        // Somebody is connected.
        let c = tokio::net::TcpStream::connect(("127.0.0.1", port)).await;
        a.svc.stop().await;
        assert!(free(port), "stop {n}");
        let s = a.svc.start(a.cfg.clone()).await.unwrap();
        assert_eq!((s.port, s.other_port), (port, false), "start {n}");
        drop(c);
    }
}

/// Texts from several devices at once: the file has them all and can be read again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_saved_history_is_the_one_on_the_screen() {
    let mut a = node("Pink Beam", |_| {}).await;
    let peer = PeerRef {
        id: "p".into(),
        alias: "Blue Beam".into(),
        device_type: DeviceType::Mobile,
        prism: true,
    };
    let path = a.cfg.data_dir.join("send").join("history.json");
    for round in 0..15 {
        std::thread::scope(|s| {
            for n in 0..6usize {
                let (inner, peer) = (&a.svc.inner, &peer);
                s.spawn(move || {
                    let text = "x".repeat(20_000 / (n + 1));
                    inner.message(format!("{round}-{n}"), peer, &text);
                });
            }
        });
        let saved: Vec<HistoryEntry> = serde_json::from_slice(&std::fs::read(&path).unwrap())
            .unwrap_or_else(|e| panic!("round {round}: {e}"));
        assert!(saved == a.svc.history(), "round {round}: an older list");
        let mut shown = None;
        while let Ok(e) = a.rx.try_recv() {
            if let SendEvent::History(h) = e {
                shown = Some(h);
            }
        }
        assert!(
            shown == Some(saved),
            "round {round}: an older list is shown"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_long_text_is_kept_whole() {
    let mut a = node("Pink Beam", |_| {}).await;
    let b = node("Blue Beam", |_| {}).await;
    let to = a.add(&b).await.id;
    let text = "word ".repeat(12_000);
    let id = a.send(&to, vec![SendItem::Text(text.clone())]);
    assert_eq!(a.transfer_over(&id).await.state, TransferState::Done);
    assert!(b.svc.history()[0].text.as_deref() == Some(text.as_str()));
}

/// A line written by a newer Prism is left out; the others stay.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_line_from_a_newer_prism_does_not_empty_the_history() {
    let a = node("Pink Beam", |_| {}).await;
    let peer = PeerRef {
        id: "p".into(),
        alias: "Blue Beam".into(),
        device_type: DeviceType::Mobile,
        prism: true,
    };
    a.svc.inner.message("1".into(), &peer, "kept");
    a.svc.stop().await;
    let path = a.cfg.data_dir.join("send").join("history.json");
    let mut list: Vec<serde_json::Value> =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let mut newer = list[0].clone();
    newer["direction"] = "relayed".into();
    newer["added"] = "later".into();
    list.insert(0, newer);
    std::fs::write(&path, serde_json::to_vec(&list).unwrap()).unwrap();
    a.svc.start(a.cfg.clone()).await.unwrap();
    let h = a.svc.history();
    assert_eq!((h.len(), h[0].text.as_deref()), (1, Some("kept")));
}
