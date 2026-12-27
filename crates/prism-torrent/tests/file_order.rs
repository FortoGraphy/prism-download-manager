//! The priorities of a torrent's files: which one is asked for first, and how much of each is in.
//!
//! The test plays a seeder that has every piece and notes the pieces Prism asks for.

use prism_torrent::{TorrentEngine, TorrentSource};
use sha1::{Digest, Sha1};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const PIECE: usize = 16 * 1024;
/// Pieces in each file of the test torrent.
const EACH: usize = 6;

fn bstr(out: &mut Vec<u8>, s: &[u8]) {
    out.extend_from_slice(format!("{}:", s.len()).as_bytes());
    out.extend_from_slice(s);
}

fn contents(seed: u8, len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| (i % 251) as u8 ^ seed ^ (i / PIECE) as u8)
        .collect()
}

/// A `.torrent` with `a.bin`, `b.bin` and `c.bin`, its data and its info-hash.
fn torrent() -> (Vec<u8>, Vec<u8>, [u8; 20]) {
    let data: Vec<u8> = (0..3u8)
        .flat_map(|i| contents(i * 40, EACH * PIECE))
        .collect();
    let mut info = b"d5:filesl".to_vec();
    for name in ["a.bin", "b.bin", "c.bin"] {
        info.extend_from_slice(format!("d6:lengthi{}e4:pathl", EACH * PIECE).as_bytes());
        bstr(&mut info, name.as_bytes());
        info.extend_from_slice(b"ee");
    }
    info.extend_from_slice(b"e4:name4:pack");
    info.extend_from_slice(format!("12:piece lengthi{PIECE}e6:pieces").as_bytes());
    let pieces: Vec<u8> = data
        .chunks(PIECE)
        .flat_map(|c| Sha1::digest(c).to_vec())
        .collect();
    bstr(&mut info, &pieces);
    info.push(b'e');
    let hash: [u8; 20] = Sha1::digest(&info).into();
    let mut t = b"d4:info".to_vec();
    t.extend_from_slice(&info);
    t.push(b'e');
    (t, data, hash)
}

/// Seeds `data` to one peer and notes the file of every piece asked for.
async fn seed(listener: TcpListener, data: Vec<u8>, hash: [u8; 20], asked: Arc<Mutex<Vec<usize>>>) {
    let (mut sock, _) = listener.accept().await.unwrap();
    let mut theirs = [0u8; 68];
    sock.read_exact(&mut theirs).await.unwrap();
    let mut out = vec![19u8];
    out.extend_from_slice(b"BitTorrent protocol");
    out.extend_from_slice(&[0; 8]);
    out.extend_from_slice(&hash);
    out.extend_from_slice(b"-QT0000-orderseeder1");
    let mut bits = vec![0u8; (3 * EACH).div_ceil(8)];
    for i in 0..3 * EACH {
        bits[i / 8] |= 0x80 >> (i % 8);
    }
    out.extend_from_slice(&((1 + bits.len()) as u32).to_be_bytes());
    out.push(5); // bitfield
    out.extend_from_slice(&bits);
    out.extend_from_slice(&[0, 0, 0, 1, 1]); // unchoke
    sock.write_all(&out).await.unwrap();
    loop {
        let Ok(len) = sock.read_u32().await else {
            return;
        };
        let mut msg = vec![0u8; len as usize];
        if sock.read_exact(&mut msg).await.is_err() {
            return;
        }
        if msg.first() != Some(&6) {
            continue;
        }
        let n = |at: usize| u32::from_be_bytes(msg[at..at + 4].try_into().unwrap()) as usize;
        let (piece, begin, length) = (n(1), n(5), n(9));
        asked.lock().unwrap().push(piece / EACH);
        let from = piece * PIECE + begin;
        let mut block = ((9 + length) as u32).to_be_bytes().to_vec();
        block.push(7); // piece
        block.extend_from_slice(&msg[1..9]);
        block.extend_from_slice(&data[from..from + length]);
        if sock.write_all(&block).await.is_err() {
            return;
        }
    }
}

/// The files in the order they were first asked for, with these priorities.
async fn order(high: &[usize], low: &[usize]) -> Vec<usize> {
    let (bytes, data, hash) = torrent();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seeder = tokio::spawn(seed(listener, data, hash, asked.clone()));
    let dir = tempfile::tempdir().unwrap();
    let engine = TorrentEngine::start_offline(dir.path().to_path_buf())
        .await
        .unwrap();
    // Paused first, so the priorities are there before the first request.
    let hash = engine
        .add_with_peers(
            &TorrentSource::File(bytes),
            dir.path(),
            None,
            true,
            Some(vec![addr]),
        )
        .await
        .unwrap();
    engine.set_priorities(&hash, high, low).unwrap();
    engine.resume(&hash).await.unwrap();
    for _ in 0..300 {
        if engine.progress(&hash).is_some_and(|p| p.finished) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(engine.progress(&hash).unwrap().finished, "not downloaded");
    engine.shutdown().await;
    seeder.abort();
    let mut files = asked.lock().unwrap().clone();
    // One block per piece: every piece of a file is asked for before the next file's.
    assert_eq!(files.len(), 3 * EACH);
    files.dedup();
    files
}

#[tokio::test(flavor = "multi_thread")]
async fn files_are_asked_for_by_priority() {
    assert_eq!(order(&[2], &[0]).await, [2, 1, 0]);
}

#[tokio::test(flavor = "multi_thread")]
async fn without_priorities_files_go_by_name() {
    assert_eq!(order(&[], &[]).await, [0, 1, 2]);
}

fn write(path: &Path, data: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, data).unwrap();
}

#[tokio::test]
async fn each_file_says_how_much_of_it_is_in() {
    let (bytes, data, _) = torrent();
    let dir = tempfile::tempdir().unwrap();
    let size = EACH * PIECE;
    // b.bin whole, c.bin its first piece.
    write(&dir.path().join("pack/b.bin"), &data[size..2 * size]);
    write(
        &dir.path().join("pack/c.bin"),
        &data[2 * size..2 * size + PIECE],
    );
    let engine = TorrentEngine::start_offline(dir.path().to_path_buf())
        .await
        .unwrap();
    let hash = engine
        .add(&TorrentSource::File(bytes), dir.path(), None, false)
        .await
        .unwrap();
    let want = Some(vec![0, size as u64, PIECE as u64]);
    for _ in 0..200 {
        if engine.file_progress(&hash) == want {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(engine.file_progress(&hash), want);
    assert_eq!(engine.pieces(&hash, 100).unwrap().piece_size, PIECE as u32);
    assert!(engine.set_priorities(&hash, &[3], &[]).is_err());
    assert!(engine.set_priorities("0123", &[0], &[]).is_err());
    assert!(engine.file_progress("0123").is_none());
    engine.shutdown().await;
}
