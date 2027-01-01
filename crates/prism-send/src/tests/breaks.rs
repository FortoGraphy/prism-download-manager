//! Networks that break at a bad moment: a connection only one side knows is over, an answer that
//! gets lost. What arrived counts, what broke off is sent again, and nobody waits a minute.

use super::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Instant;

#[path = "../../examples/common/cable.rs"]
#[allow(dead_code)]
mod cable;
use cable::{Net, Network};

const MB: usize = 1 << 20;

/// `b` as others reach it from now on: over a network that can be broken.
async fn over(net: &Network, b: &Node) -> String {
    let real = std::net::SocketAddr::from(([127, 0, 0, 1], b.port()));
    let port = net.cable(0, real).await.unwrap();
    let mut c = b.cfg.clone();
    c.announced_port = Some(port);
    b.svc.set_config(c);
    format!("127.0.0.1:{port}")
}

struct Pair {
    a: Node,
    b: Node,
    net: Network,
    to: String,
    src: tempfile::TempDir,
}

/// Pink Beam sends to Blue Beam, who takes everything.
async fn pair() -> Pair {
    let a = node("Pink Beam", |_| {}).await;
    let b = node("Blue Beam", |c| c.favourites = vec![a.fingerprint()]).await;
    let net = Network::default();
    let address = over(&net, &b).await;
    let to = a.svc.add_device(&address).await.unwrap().id;
    let src = tempfile::tempdir().unwrap();
    Pair { a, b, net, to, src }
}

impl Pair {
    fn file(&self, name: &str, size: usize) -> PathBuf {
        let p = self.src.path().join(name);
        write(&p, &noise(size, size as u32));
        p
    }
    fn send(&self, paths: &[PathBuf]) -> String {
        let items = paths.iter().cloned().map(SendItem::Path).collect();
        self.a
            .svc
            .send(std::slice::from_ref(&self.to), items)
            .unwrap()
            .remove(0)
    }
    /// Sends a film, and the network is gone in the middle of it.
    async fn breaks_off(&mut self) -> String {
        let film = self.file("film.mkv", 12 * MB);
        // All of it would take a minute: the break never comes too late.
        self.net.slow(200_000);
        let id = self.send(&[film]);
        self.b.comes("film.mkv").await;
        self.net.set(Net::Cut);
        self.b.lost("film.mkv").await;
        self.net.slow(0);
        id
    }
    /// Both ends say it's done, and Blue Beam has every file once and whole.
    async fn arrives(&mut self, id: &str, paths: &[PathBuf]) {
        let out = self.a.transfer_over(id).await;
        assert_eq!((out.state, out.error), (TransferState::Done, None));
        assert_eq!(out.done, out.total);
        let inc = self.b.over().await;
        assert_eq!((inc.state, inc.error), (TransferState::Done, None));
        assert_eq!(inc.done, inc.total);
        let there = std::fs::read_dir(&self.b.folder).unwrap().count();
        assert_eq!(there, paths.len(), "a file came twice, or a piece stayed");
        for p in paths {
            let came = self.b.folder.join(p.file_name().unwrap());
            assert!(sha(&came) == sha(p), "{} is damaged", came.display());
        }
        assert!(self.b.svc.inner.st.lock().incoming.is_none());
    }
}

impl Node {
    async fn over(&mut self) -> TransferInfo {
        self.wait("its transfer to end", |e| match e {
            SendEvent::Transfer(t) if t.state.is_over() => Some(t.clone()),
            _ => None,
        })
        .await
    }
    async fn sees(&mut self, what: &str, f: impl Fn(&FileProgress) -> bool) {
        self.wait(what, |e| match e {
            SendEvent::Transfer(t) => t.files.iter().any(&f).then_some(()),
            _ => None,
        })
        .await
    }
    async fn comes(&mut self, name: &str) {
        let begun = |f: &FileProgress| f.name == name && f.done > 0;
        self.sees("the beginning", begun).await;
    }
    async fn lost(&mut self, name: &str) {
        let failed = |f: &FileProgress| f.name == name && f.state == FileState::Failed;
        self.sees("the break", failed).await;
    }
    /// Does something once a file is here, before the sender hears of it.
    fn when_received(&self, n: usize, f: impl Fn() + Send + Sync + 'static) -> Arc<AtomicUsize> {
        let came = Arc::new(AtomicUsize::new(0));
        let c = came.clone();
        self.svc.on_received(move |_, _| {
            if c.fetch_add(1, Ordering::SeqCst) + 1 == n {
                f();
            }
        });
        came
    }
}

/// Everything is here and only the answer got lost, also when that ended the whole transfer.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_lost_answer_is_not_a_lost_file() {
    // The only file, the first one of more, and the last part of a big one.
    for sizes in [&[5][..], &[5, 6, 7, 8], &[33 * MB]] {
        let mut p = pair().await;
        let net = p.net.clone();
        let came = p.b.when_received(1, move || net.set(Net::LoseAnswers));
        let paths: Vec<_> = sizes
            .iter()
            .map(|s| p.file(&format!("{s}.bin"), *s))
            .collect();
        let clock = Instant::now();
        let id = p.send(&paths);
        p.arrives(&id, &paths).await;
        assert_eq!(came.load(Ordering::SeqCst), paths.len());
        assert!(
            clock.elapsed() < Duration::from_secs(20),
            "{:?}",
            clock.elapsed()
        );
    }
}

/// The sender's end of the connection is gone and the receiver still waits for the rest of it:
/// the file goes on over a new one at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_new_try_takes_over_from_a_half_open_one() {
    // In one piece, and in parts.
    for size in [12 * MB, 40 * MB] {
        let mut p = pair().await;
        let film = p.file("film.mkv", size);
        p.net.set_after(size as u64 / 3, Net::HalfOpen);
        let clock = Instant::now();
        let id = p.send(std::slice::from_ref(&film));
        p.arrives(&id, &[film]).await;
        assert!(
            clock.elapsed() < Duration::from_secs(20),
            "{:?}",
            clock.elapsed()
        );
    }
}

/// The Wi-Fi is gone for two seconds in the middle of the only file.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_only_file_survives_a_break() {
    for size in [12 * MB, 40 * MB] {
        let mut p = pair().await;
        let film = p.file("film.mkv", size);
        let third = p.net.passed() + size as u64 / 3;
        let id = p.send(std::slice::from_ref(&film));
        while p.net.passed() < third {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        p.net.set(Net::Cut);
        tokio::time::sleep(Duration::from_secs(2)).await;
        p.net.set(Net::Ok);
        p.arrives(&id, &[film]).await;
    }
}

/// The network breaks one of two files, and the other one gets its place before the first can be
/// sent again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_file_that_broke_off_comes_after_the_others() {
    let mut p = pair().await;
    let (here, go) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    let (h, g) = (here.clone(), go.clone());
    p.b.svc.on_received(move |path, _| {
        if path.ends_with("small.txt") {
            h.store(true, Ordering::SeqCst);
            let clock = Instant::now();
            while !g.load(Ordering::SeqCst) && clock.elapsed() < Duration::from_secs(90) {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    });
    let paths = [p.file("film.mkv", 12 * MB), p.file("small.txt", 3)];
    p.net.slow(200_000);
    let id = p.send(&paths);
    p.b.comes("film.mkv").await;
    while !here.load(Ordering::SeqCst) {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    p.net.set(Net::Cut);
    p.b.lost("film.mkv").await;
    go.store(true, Ordering::SeqCst);
    let whole = |f: &FileProgress| f.name == "small.txt" && f.state == FileState::Done;
    p.b.sees("the small file", whole).await;
    p.net.slow(0);
    p.net.set(Net::Ok);
    p.arrives(&id, &paths).await;
}

/// The network broke until the sender gave up, and broke its word about that too. It is said again:
/// the receiver doesn't stay busy for a file that never comes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_lost_goodbye_is_said_again() {
    let mut p = pair().await;
    let film = p.file("film.mkv", 12 * MB);
    p.net.slow(200_000);
    let id = p.send(&[film]);
    let given_up = || {
        let all = p.a.svc.transfers();
        all.iter().any(|t| t.id == id && t.state.is_over())
    };
    let clock = Instant::now();
    while !given_up() {
        assert!(
            clock.elapsed() < Duration::from_secs(25),
            "it tries for ever"
        );
        p.net.set(Net::Ok);
        let some = p.net.passed() + 100_000;
        while p.net.passed() < some && clock.elapsed() < Duration::from_secs(25) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        p.net.set(Net::Cut);
        tokio::time::sleep(Duration::from_millis(400)).await;
    }
    // Nobody told the receiver.
    assert!(p.b.svc.inner.st.lock().incoming.is_some());
    p.net.set(Net::Ok);
    let clock = Instant::now();
    let inc = p.b.over().await;
    let took = clock.elapsed();
    assert_ne!(inc.state, TransferState::Done);
    assert!(took < Duration::from_secs(15), "{took:?}");
    assert!(p.b.svc.inner.st.lock().incoming.is_none());
}

/// The sender never comes back: the receiver waits for a while and is free then.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_sender_that_stays_away_is_given_up() {
    let mut p = pair().await;
    let id = p.breaks_off().await;
    // It isn't over yet: the sender may be about to try again.
    assert!(p.b.svc.inner.st.lock().incoming.is_some());
    assert!(leftovers(&p.b.folder).is_empty());
    let cancelled = p.a.svc.cancel(&id);
    p.b.svc.inner.st.lock().patience = Duration::from_millis(300);
    let t = p.b.over().await;
    assert_eq!(
        (t.state, t.error.as_deref(), t.done),
        (TransferState::Failed, Some("connectionLost"), 0)
    );
    assert!(p.b.svc.inner.st.lock().incoming.is_none());
    cancelled.await;
}

/// The network was gone when the user cancelled, so the receiver doesn't know. When the same
/// device offers something again, it isn't "busy" with what nobody sends any more.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_new_offer_replaces_what_its_sender_gave_up() {
    let mut p = pair().await;
    let id = p.breaks_off().await;
    p.a.svc.cancel(&id).await;
    p.net.set(Net::Ok);
    let small = p.file("small.txt", 3);
    // Just now it could still be on its way.
    let id = p.send(std::slice::from_ref(&small));
    assert_eq!(p.a.transfer_over(&id).await.state, TransferState::Busy);
    if let Some(i) = p.b.svc.inner.st.lock().incoming.as_mut() {
        let then = Instant::now().checked_sub(Duration::from_secs(9)).unwrap();
        // With what is there now: a change would count as something that arrived.
        i.arrived = (0, then);
    }
    let id = p.send(std::slice::from_ref(&small));
    assert_eq!(p.b.over().await.state, TransferState::Failed);
    p.arrives(&id, &[small]).await;
}

/// Two uploads of one file at once, both alive: one of them writes it, whole.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_uploads_never_mix_in_one_file() {
    let mut b = node("Blue Beam", |_| {}).await;
    let c = reqwest::Client::builder()
        .danger_accept_invalid_certs(true)
        .no_proxy()
        .build()
        .unwrap();
    let url = format!("https://127.0.0.1:{}/api/", b.port());
    let size = 6 * MB;
    let post = tokio::spawn(
        c.post(format!("{url}localsend/v2/prepare-upload"))
            .json(&serde_json::json!({
                "info": {"alias": "Phone", "version": "2.1", "fingerprint": "F1"},
                "files": {"f": {"id": "f", "fileName": "a.bin", "size": size,
                                "fileType": "application/octet-stream"}},
            }))
            .send(),
    );
    let r = b.request().await;
    b.svc.respond(&r.id, true, None);
    let p: PrepareUploadResponse = post.await.unwrap().unwrap().json().await.unwrap();
    let upload = |byte: u8, part: bool| {
        let mut q = vec![
            ("sessionId", p.session_id.clone()),
            ("fileId", "f".into()),
            ("token", p.files["f"].clone()),
        ];
        if part {
            q.extend([("offset", "0".into()), ("length", size.to_string())]);
        }
        let path = if part {
            "prism/v1/upload-part"
        } else {
            "localsend/v2/upload"
        };
        // Slowly, so all of them are on their way together.
        let chunks = futures_util::stream::unfold(0, move |n| async move {
            tokio::time::sleep(Duration::from_millis(2)).await;
            let chunk = vec![byte; size / 96];
            (n < 96).then_some((Ok::<_, std::io::Error>(chunk), n + 1))
        });
        let body = reqwest::Body::wrap_stream(chunks);
        tokio::spawn(c.post(format!("{url}{path}")).query(&q).body(body).send())
    };
    let mut all = Vec::new();
    for n in 1..=8 {
        all.push(upload(n, n % 2 == 0));
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    for u in all {
        let _ = u.await.unwrap();
    }
    let t = b.transfer_over(&p.session_id).await;
    assert_eq!((t.state, t.done), (TransferState::Done, size as u64));
    let got = std::fs::read(b.folder.join("a.bin")).unwrap();
    assert_eq!(got.len(), size);
    assert!(got.iter().all(|x| *x == got[0]), "two uploads mixed");
    assert_eq!(std::fs::read_dir(&b.folder).unwrap().count(), 1);
}

/// Nothing gets through for two seconds and nobody is told, just when an answer is on its way.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_pause_of_the_network_is_only_a_pause() {
    let mut p = pair().await;
    let hung = Arc::new(AtomicBool::new(false));
    let (net, h) = (p.net.clone(), hung.clone());
    p.b.when_received(2, move || {
        net.set(Net::Hang);
        h.store(true, Ordering::SeqCst);
    });
    let paths: Vec<_> = (1..6).map(|s| p.file(&format!("{s}.bin"), s)).collect();
    let id = p.send(&paths);
    while !hung.load(Ordering::SeqCst) {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    tokio::time::sleep(Duration::from_secs(2)).await;
    p.net.set(Net::Ok);
    p.arrives(&id, &paths).await;
}
