//! #280: a torrent resumed right after the session starts (while librqbit still checks its
//! data) ended up Paused, and only a second resume made it live.

use prism_torrent::{TorrentEngine, TorrentSource, TorrentState};
use sha1::{Digest, Sha1};
use std::path::Path;
use std::time::{Duration, Instant};

const PIECE: usize = 16 * 1024;

fn bstr(out: &mut Vec<u8>, s: &[u8]) {
    out.extend_from_slice(format!("{}:", s.len()).as_bytes());
    out.extend_from_slice(s);
}

fn torrent(name: &str, data: &[u8]) -> Vec<u8> {
    let pieces: Vec<u8> = data
        .chunks(PIECE)
        .flat_map(|c| Sha1::digest(c).to_vec())
        .collect();
    let mut info = b"d".to_vec();
    bstr(&mut info, b"length");
    info.extend_from_slice(format!("i{}e", data.len()).as_bytes());
    bstr(&mut info, b"name");
    bstr(&mut info, name.as_bytes());
    bstr(&mut info, b"piece length");
    info.extend_from_slice(format!("i{PIECE}e").as_bytes());
    bstr(&mut info, b"pieces");
    bstr(&mut info, &pieces);
    info.push(b'e');
    let mut t = b"d".to_vec();
    bstr(&mut t, b"info");
    t.extend_from_slice(&info);
    t.push(b'e');
    t
}

fn contents(seed: u8, len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| (i as u8).wrapping_mul(31) ^ seed)
        .collect()
}

fn write(path: &Path, data: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, data).unwrap();
}

fn state(e: &TorrentEngine, h: &str) -> Option<TorrentState> {
    e.progress(h).map(|p| p.state)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_resume_during_the_check_at_start_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("Downloads");
    let state_dir = dir.path().join("state");
    let keep_all = |_: &str| true;
    const N: u8 = 5;
    let mut sources = Vec::new();
    for i in 0..N {
        let name = format!("t{i}.bin");
        let data = contents(i, 256 * PIECE);
        write(&out.join(&name), &data[..128 * PIECE]);
        sources.push(TorrentSource::File(torrent(&name, &data)));
    }

    // Session 1: add every torrent running, let it check, then stop (saved state).
    let engine = TorrentEngine::start_offline_saved(&state_dir, dir.path().join("d"), &keep_all)
        .await
        .unwrap();
    let mut hashes = Vec::new();
    for s in &sources {
        let h = engine.add(s, &out, None, false).await.unwrap();
        let t = Instant::now();
        while state(&engine, &h) == Some(TorrentState::Initializing) {
            assert!(t.elapsed() < Duration::from_secs(30));
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        hashes.push(h);
    }
    engine.shutdown().await;
    drop(engine);

    // Session 2: what TorrentJob::run does at app start: resume as soon as the session is up.
    let engine = TorrentEngine::start_offline_saved(&state_dir, dir.path().join("d"), &keep_all)
        .await
        .unwrap();
    for h in &hashes {
        let before = state(&engine, h);
        let r = engine.resume(h).await;
        eprintln!("resume {h:.8}: state before = {before:?}, result = {r:?}");
    }
    tokio::time::sleep(Duration::from_secs(5)).await;
    let mut stuck = Vec::new();
    for h in &hashes {
        let s = state(&engine, h);
        eprintln!("5 s later {h:.8}: {s:?}");
        if s == Some(TorrentState::Paused) {
            stuck.push(h.clone());
        }
    }
    eprintln!(
        "stuck paused after a resume: {} of {}",
        stuck.len(),
        hashes.len()
    );

    engine.shutdown().await;
    assert!(
        stuck.is_empty(),
        "{} torrent(s) stayed Paused after resume (#280)",
        stuck.len()
    );
}

/// A torrent of `files` files of one piece each.
fn many_files(name: &str, files: usize) -> (Vec<u8>, Vec<u8>) {
    let data = contents(7, files * PIECE);
    let mut info = b"d".to_vec();
    bstr(&mut info, b"files");
    info.push(b'l');
    for i in 0..files {
        info.extend_from_slice(format!("d6:lengthi{PIECE}e4:pathl").as_bytes());
        bstr(&mut info, format!("{i}.bin").as_bytes());
        info.extend_from_slice(b"ee");
    }
    info.push(b'e');
    bstr(&mut info, b"name");
    bstr(&mut info, name.as_bytes());
    bstr(&mut info, b"piece length");
    info.extend_from_slice(format!("i{PIECE}e").as_bytes());
    bstr(&mut info, b"pieces");
    let hashes: Vec<u8> = data
        .chunks(PIECE)
        .flat_map(|c| Sha1::digest(c).to_vec())
        .collect();
    bstr(&mut info, &hashes);
    info.push(b'e');
    let mut t = b"d".to_vec();
    bstr(&mut t, b"info");
    t.extend_from_slice(&info);
    t.push(b'e');
    (t, data)
}

/// A pause that comes when all the data has been read, but the check isn't quite over, was
/// forgotten: the torrent ran without anybody looking after it.
#[tokio::test(flavor = "multi_thread")]
async fn a_pause_at_the_end_of_the_check_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let engine = TorrentEngine::start_offline(dir.path().to_path_buf())
        .await
        .unwrap();
    const FILES: usize = 400;
    let (t, data) = many_files("pack", FILES);
    for (i, piece) in data.chunks(PIECE).enumerate() {
        write(&dir.path().join(format!("pack/{i}.bin")), piece);
    }
    let source = TorrentSource::File(t);
    let hash = engine.add(&source, dir.path(), None, false).await.unwrap();
    loop {
        let p = engine.progress(&hash).unwrap();
        if p.state != TorrentState::Initializing || p.downloaded >= data.len() as u64 {
            break;
        }
        std::hint::spin_loop();
    }
    let at = state(&engine, &hash);
    engine.pause(&hash).await.unwrap();
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_ne!(state(&engine, &hash), Some(TorrentState::Seeding), "{at:?}");
    // Asked to, it goes on.
    engine.resume(&hash).await.unwrap();
    let t = Instant::now();
    while state(&engine, &hash) != Some(TorrentState::Seeding) {
        assert!(t.elapsed() < Duration::from_secs(30));
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    engine.shutdown().await;
}

/// Whoever adds a torrent goes away (a pause, a lost connection) after the session has it in its
/// list and before it began to check the data: it stayed there "checking" forever.
#[tokio::test(flavor = "multi_thread")]
async fn a_torrent_given_up_while_it_is_added_can_be_added_again() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("Downloads");
    let data = contents(9, 8 * PIECE);
    write(&out.join("f.bin"), &data);
    let source = TorrentSource::File(torrent("f.bin", &data));
    let hash = source.info_hash().unwrap();
    let state_dir = dir.path().join("state");
    let engine = TorrentEngine::start_offline_saved(&state_dir, dir.path().join("d"), &|_| true)
        .await
        .unwrap();
    {
        let mut add = Box::pin(engine.add(&source, &out, None, true));
        while !engine.is_managed(&hash) {
            let step = std::future::poll_fn(|cx| std::task::Poll::Ready(add.as_mut().poll(cx)));
            assert!(step.await.is_pending(), "nothing to give up any more");
            tokio::task::yield_now().await;
        }
    }
    assert!(!engine.is_managed(&hash));
    assert_eq!(engine.add(&source, &out, None, true).await.unwrap(), hash);
    let t = Instant::now();
    while state(&engine, &hash) != Some(TorrentState::Paused) {
        assert!(t.elapsed() < Duration::from_secs(30), "not checked");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(engine.progress(&hash).unwrap().finished);
    engine.shutdown().await;
}
