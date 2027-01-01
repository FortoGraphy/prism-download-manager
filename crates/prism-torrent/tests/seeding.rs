//! What a finished torrent gives to others, between two sessions on this computer.

use prism_torrent::{TorrentEngine, TorrentSource, TorrentState};
use sha1::{Digest, Sha1};
use std::path::Path;
use std::time::{Duration, Instant};

const PIECE: usize = 32 * 1024;

/// A single-file `.torrent` for `data`.
fn torrent(name: &str, data: &[u8]) -> TorrentSource {
    let pieces: Vec<u8> = data
        .chunks(PIECE)
        .flat_map(|c| Sha1::digest(c).to_vec())
        .collect();
    let mut t = format!(
        "d4:infod6:lengthi{}e4:name{}:{name}12:piece lengthi{PIECE}e6:pieces{}:",
        data.len(),
        name.len(),
        pieces.len()
    )
    .into_bytes();
    t.extend_from_slice(&pieces);
    t.extend_from_slice(b"ee");
    TorrentSource::File(t)
}

fn data(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i * 31 + i / 977) as u8).collect()
}

async fn session(dir: &Path) -> TorrentEngine {
    TorrentEngine::start_local(None, dir.to_path_buf(), &|_: &str| true)
        .await
        .unwrap()
}

/// A session that has the whole file and gives it away.
async fn seeder(dir: &Path, source: &TorrentSource, content: &[u8]) -> (TorrentEngine, String) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join("f.bin"), content).unwrap();
    let engine = session(dir).await;
    let hash = engine.add(source, dir, None, false).await.unwrap();
    until(&engine, &hash, |e, h| {
        e.progress(h).unwrap().state == TorrentState::Seeding
    })
    .await;
    (engine, hash)
}

async fn until(engine: &TorrentEngine, hash: &str, ok: impl Fn(&TorrentEngine, &str) -> bool) {
    let t = Instant::now();
    while !ok(engine, hash) {
        assert!(
            t.elapsed() < Duration::from_secs(60),
            "timed out: {:?}",
            engine.progress(hash)
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn leech(engine: &TorrentEngine, source: &TorrentSource, dir: &Path, from: &TorrentEngine) {
    let peer = Some(vec![from.listen_addr().unwrap()]);
    engine
        .add_with_peers(source, dir, None, false, peer)
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_finished_torrent_uploads_within_its_limit() {
    let dir = tempfile::tempdir().unwrap();
    let content = data(3 << 20);
    let source = torrent("f.bin", &content);
    let (a, hash) = seeder(&dir.path().join("a"), &source, &content).await;
    a.set_limits(0, 1 << 20);
    assert_eq!(a.limits(), (0, 1 << 20));
    let b = session(dir.path()).await;
    let t = Instant::now();
    leech(&b, &source, &dir.path().join("b"), &a).await;
    until(&b, &hash, |e, h| e.progress(h).unwrap().finished).await;
    // 3 MiB at 1 MiB/s, of which one second's worth may go at once.
    assert!(
        t.elapsed() > Duration::from_millis(1700),
        "{:?}",
        t.elapsed()
    );
    assert!(std::fs::read(dir.path().join("b/f.bin")).unwrap() == content);
    let p = a.progress(&hash).unwrap();
    assert!(p.uploaded >= content.len() as u64, "{}", p.uploaded);
    a.shutdown().await;
    b.shutdown().await;
}

/// Below one block a second librqbit's limiter gave up, and the torrent stood still for good.
#[tokio::test(flavor = "multi_thread")]
async fn a_tiny_limit_slows_down_and_does_not_break() {
    let dir = tempfile::tempdir().unwrap();
    let content = data(4 * PIECE);
    let source = torrent("f.bin", &content);
    let (a, hash) = seeder(&dir.path().join("a"), &source, &content).await;
    a.set_limits(1000, 1000);
    let b = session(dir.path()).await;
    b.set_limits(1000, 1000);
    leech(&b, &source, &dir.path().join("b"), &a).await;
    until(&b, &hash, |e, h| e.progress(h).unwrap().finished).await;
    a.shutdown().await;
    b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn no_more_peers_than_allowed() {
    let dir = tempfile::tempdir().unwrap();
    let content = data(2 << 20);
    let source = torrent("f.bin", &content);
    let (a, hash) = seeder(&dir.path().join("a"), &source, &content).await;
    a.pause(&hash).await.unwrap();
    a.remove(&hash, false).await.unwrap();
    // The limit counts from the next torrent added.
    a.set_max_peers(1);
    a.set_limits(0, 256 << 10);
    a.add(&source, &dir.path().join("a"), None, false)
        .await
        .unwrap();
    until(&a, &hash, |e, h| {
        e.progress(h).unwrap().state == TorrentState::Seeding
    })
    .await;
    let mut others = Vec::new();
    for i in 0..3 {
        let e = session(dir.path()).await;
        leech(&e, &source, &dir.path().join(format!("b{i}")), &a).await;
        others.push(e);
    }
    let (t, mut most) = (Instant::now(), 0);
    while t.elapsed() < Duration::from_secs(3) {
        most = most.max(a.progress(&hash).unwrap().peers);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(most, 1);
    for e in others {
        e.shutdown().await;
    }
    a.shutdown().await;
}
