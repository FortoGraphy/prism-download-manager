//! A peer that chokes Prism and has nothing to say for a while stays connected.
//!
//! Seeders in a busy swarm unchoke only a few peers at a time; the others hear nothing from
//! them until their turn, apart from a keep-alive every two minutes (BEP 3). Prism dropped
//! such a peer after 10 seconds of silence and waited ever longer before calling it again,
//! so a torrent with few peers stopped after a minute or two until it was paused and resumed.
//!
//! The test plays a seeder that has every piece, keeps Prism choked and stays silent, and
//! checks that Prism doesn't hang up on it.

use prism_torrent::{TorrentEngine, TorrentSource};
use sha1::{Digest, Sha1};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const PIECE: usize = 16 * 1024;
/// Longer than the 10 s after which Prism used to hang up.
const SILENCE: Duration = Duration::from_secs(14);

fn bstr(out: &mut Vec<u8>, s: &[u8]) {
    out.extend_from_slice(format!("{}:", s.len()).as_bytes());
    out.extend_from_slice(s);
}

/// A single-file `.torrent` for `data` and its info-hash.
fn torrent(name: &str, data: &[u8]) -> (Vec<u8>, [u8; 20]) {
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
    let hash: [u8; 20] = Sha1::digest(&info).into();
    let mut t = b"d".to_vec();
    bstr(&mut t, b"info");
    t.extend_from_slice(&info);
    t.push(b'e');
    (t, hash)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_peer_that_chokes_and_stays_silent_is_kept() {
    let data: Vec<u8> = (0..4 * PIECE).map(|i| (i * 7 % 251) as u8).collect();
    let (bytes, hash) = torrent("quiet.bin", &data);
    let pieces = data.len().div_ceil(PIECE);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seeder = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        let mut theirs = [0u8; 68];
        sock.read_exact(&mut theirs).await.unwrap();
        assert_eq!(&theirs[28..48], &hash, "handshake for another torrent");
        let mut ours = vec![19u8];
        ours.extend_from_slice(b"BitTorrent protocol");
        ours.extend_from_slice(&[0; 8]);
        ours.extend_from_slice(&hash);
        ours.extend_from_slice(b"-QT0000-quietseeder1");
        sock.write_all(&ours).await.unwrap();
        // Every piece, high bit first; the peer stays choked: no unchoke is ever sent.
        let mut bits = vec![0u8; pieces.div_ceil(8)];
        for i in 0..pieces {
            bits[i / 8] |= 0x80 >> (i % 8);
        }
        let mut bitfield = ((1 + bits.len()) as u32).to_be_bytes().to_vec();
        bitfield.push(5);
        bitfield.extend_from_slice(&bits);
        sock.write_all(&bitfield).await.unwrap();
        // Read what Prism sends (interested, keep-alives) without answering, until it hangs
        // up or the silence is over.
        let started = Instant::now();
        let mut buf = [0u8; 1024];
        loop {
            let left = SILENCE.saturating_sub(started.elapsed());
            if left.is_zero() {
                return None;
            }
            match tokio::time::timeout(left, sock.read(&mut buf)).await {
                Err(_) => return None,
                Ok(Ok(0)) | Ok(Err(_)) => return Some(started.elapsed()),
                Ok(Ok(_)) => {}
            }
        }
    });

    let dir = tempfile::tempdir().unwrap();
    let engine = TorrentEngine::start_offline(dir.path().to_path_buf())
        .await
        .unwrap();
    engine
        .add_with_peers(
            &TorrentSource::File(bytes),
            dir.path(),
            None,
            false,
            Some(vec![addr]),
        )
        .await
        .unwrap();

    let hung_up = tokio::time::timeout(SILENCE + Duration::from_secs(30), seeder)
        .await
        .expect("Prism never connected to the seeder")
        .unwrap();
    engine.shutdown().await;
    if let Some(after) = hung_up {
        panic!("Prism hung up on a quiet, choking seeder after {after:.1?}");
    }
}

/// Restarting a torrent calls its peers again at once, without the wait librqbit puts
/// between calls to a peer that failed.
#[tokio::test(flavor = "multi_thread")]
async fn restart_connects_to_the_peers_again() {
    let data: Vec<u8> = (0..2 * PIECE).map(|i| (i % 13) as u8).collect();
    let (bytes, hash) = torrent("restart.bin", &data);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (calls_tx, mut calls) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        loop {
            let (mut sock, _) = listener.accept().await.unwrap();
            let calls_tx = calls_tx.clone();
            tokio::spawn(async move {
                let mut theirs = [0u8; 68];
                if sock.read_exact(&mut theirs).await.is_ok() {
                    let _ = calls_tx.send(theirs[28..48] == hash);
                }
                // Hang up at once: an error for Prism, which then waits before calling again.
            });
        }
    });

    let dir = tempfile::tempdir().unwrap();
    let engine = TorrentEngine::start_offline(dir.path().to_path_buf())
        .await
        .unwrap();
    let hash = engine
        .add_with_peers(
            &TorrentSource::File(bytes),
            dir.path(),
            None,
            false,
            Some(vec![addr]),
        )
        .await
        .unwrap();
    assert_eq!(next_call(&mut calls, 10).await, Some(true), "no first call");
    // The second call comes only after librqbit's back-off; drain it if it is quick.
    while next_call(&mut calls, 1).await.is_some() {}
    engine.restart(&hash).await.unwrap();
    assert_eq!(
        next_call(&mut calls, 5).await,
        Some(true),
        "the restarted torrent didn't call its peer again"
    );
    engine.shutdown().await;
}

/// Whether the next call (if one comes within `secs`) was for the right torrent.
async fn next_call(
    calls: &mut tokio::sync::mpsc::UnboundedReceiver<bool>,
    secs: u64,
) -> Option<bool> {
    tokio::time::timeout(Duration::from_secs(secs), calls.recv())
        .await
        .ok()
        .flatten()
}
