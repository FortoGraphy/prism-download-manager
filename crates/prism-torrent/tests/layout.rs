//! Where torrents put their files: a torrent with several files gets its own folder (named
//! after the torrent) inside the chosen download folder; a single file goes straight in.
//!
//! Each test builds a small `.torrent` in memory and places its complete data where Prism
//! should look for it. A session that never touches the network then reports the torrent
//! as finished only if it found the data there.

use prism_torrent::{TorrentEngine, TorrentMeta, TorrentSource, content_path};
use sha1::{Digest, Sha1};
use std::path::Path;
use std::time::{Duration, Instant};

const PIECE: usize = 16 * 1024;

fn bstr(out: &mut Vec<u8>, s: &[u8]) {
    out.extend_from_slice(format!("{}:", s.len()).as_bytes());
    out.extend_from_slice(s);
}

fn bint(out: &mut Vec<u8>, n: usize) {
    out.extend_from_slice(format!("i{n}e").as_bytes());
}

/// A bencoded `.torrent` for `files` (relative path parts, contents); one entry = a
/// single-file torrent named `name`.
fn torrent(name: &str, files: &[(&[&str], Vec<u8>)]) -> Vec<u8> {
    let data: Vec<u8> = files.iter().flat_map(|(_, d)| d.clone()).collect();
    let pieces: Vec<u8> = data
        .chunks(PIECE)
        .flat_map(|c| Sha1::digest(c).to_vec())
        .collect();
    // Keys of a bencoded dictionary must be sorted.
    let mut info = b"d".to_vec();
    if files.len() == 1 {
        bstr(&mut info, b"length");
        bint(&mut info, files[0].1.len());
    } else {
        bstr(&mut info, b"files");
        info.push(b'l');
        for (path, contents) in files {
            info.push(b'd');
            bstr(&mut info, b"length");
            bint(&mut info, contents.len());
            bstr(&mut info, b"path");
            info.push(b'l');
            for part in *path {
                bstr(&mut info, part.as_bytes());
            }
            info.extend_from_slice(b"ee");
        }
        info.push(b'e');
    }
    bstr(&mut info, b"name");
    bstr(&mut info, name.as_bytes());
    bstr(&mut info, b"piece length");
    bint(&mut info, PIECE);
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

/// Adds the torrent and waits until the session has checked the data on disk.
async fn finished(engine: &TorrentEngine, source: &TorrentSource, out: &Path) -> bool {
    added(engine, source, out).await.0
}

/// [`finished`], with the torrent's hash.
async fn added(engine: &TorrentEngine, source: &TorrentSource, out: &Path) -> (bool, String) {
    let hash = engine.add(source, out, None, false).await.unwrap();
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(30) {
        if let Some(p) = engine.progress(&hash)
            && p.state != prism_torrent::TorrentState::Initializing
        {
            return (p.finished, hash);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the torrent was still being checked after 30 s");
}

#[tokio::test]
async fn several_files_go_into_their_own_folder() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("Downloads");
    // A name Windows can't use as is: the folder gets a safe version of it.
    let name = "My Show: Season 1?";
    let a = contents(1, 3 * PIECE + 100);
    let b = contents(2, PIECE / 2);
    let bytes = torrent(
        name,
        &[(&["a.bin"], a.clone()), (&["sub", "b.bin"], b.clone())],
    );
    let folder = out.join("My Show_ Season 1_");
    write(&folder.join("a.bin"), &a);
    write(&folder.join("sub").join("b.bin"), &b);

    let engine = TorrentEngine::start_offline(dir.path().join("default"))
        .await
        .unwrap();
    let source = TorrentSource::File(bytes);
    assert!(
        finished(&engine, &source, &out).await,
        "Prism didn't find the data in the torrent's own folder"
    );
    let meta = engine.inspect(&source).await.unwrap();
    assert_eq!(content_path(&out, &meta), folder);
    assert!(
        !out.join("a.bin").exists(),
        "nothing may land straight in the download folder"
    );
    engine.shutdown().await;
}

#[tokio::test]
async fn a_single_file_goes_straight_into_the_download_folder() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("Downloads");
    let data = contents(3, 2 * PIECE + 7);
    let bytes = torrent("movie.mkv", &[(&["movie.mkv"], data.clone())]);
    write(&out.join("movie.mkv"), &data);

    let engine = TorrentEngine::start_offline(dir.path().join("default"))
        .await
        .unwrap();
    let source = TorrentSource::File(bytes);
    assert!(finished(&engine, &source, &out).await);
    let meta = engine.inspect(&source).await.unwrap();
    assert_eq!(content_path(&out, &meta), out.join("movie.mkv"));
    engine.shutdown().await;
}

#[test]
fn folder_names_are_safe_everywhere() {
    let meta = |name: &str| TorrentMeta {
        info_hash: String::new(),
        name: name.into(),
        total_size: 2,
        files: vec![
            prism_torrent::TorrentFile {
                index: 0,
                path: "a".into(),
                size: 1,
            },
            prism_torrent::TorrentFile {
                index: 1,
                path: "b".into(),
                size: 1,
            },
        ],
    };
    let out = Path::new("dl");
    for (name, folder) in [
        ("Album (2024)", "Album (2024)"),
        ("a/b\\c", "a_b_c"),
        ("CON", "CON_"),
        ("com1.txt", "com1.txt_"),
        ("trailing. ", "trailing"),
        ("..", "torrent"),
        ("", "torrent"),
    ] {
        assert_eq!(content_path(out, &meta(name)), out.join(folder), "{name:?}");
    }
}

/// GHSA-p4jr-mgjh-7vfr: on Windows `C:x` in a torrent's file path is a drive, and the session
/// would create that file outside the download folder. Such a torrent is not added; elsewhere
/// it is an ordinary name.
#[tokio::test]
async fn a_file_outside_the_torrents_folder_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("Downloads");
    let a = contents(4, PIECE);
    let b = contents(5, PIECE / 3);
    let bytes = torrent(
        "pack",
        &[(&["a.bin"], a), (&["C:prism-escape-test.bin"], b)],
    );
    let engine = TorrentEngine::start_offline(dir.path().join("default"))
        .await
        .unwrap();
    let source = TorrentSource::File(bytes);
    let added = engine.add(&source, &out, None, true).await;
    if cfg!(windows) {
        let e = added.unwrap_err().to_string();
        assert!(e.contains("outside its folder"), "{e}");
        let escaped = Path::new("C:prism-escape-test.bin");
        let leaked = escaped.exists();
        let _ = std::fs::remove_file(escaped);
        assert!(!leaked, "a file was created outside the download folder");
    } else {
        added.unwrap();
    }
    engine.shutdown().await;
}

/// Waits up to 10 s for the session to know (or not know) a torrent.
async fn managed(engine: &TorrentEngine, hash: &str, want: bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        if engine.is_managed(hash) == want {
            return want;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    !want
}

/// #82: a finished torrent leaves the session with its file closed and kept, and a saved
/// finished torrent isn't loaded again at the next start, so a deleted file stays deleted.
#[tokio::test]
async fn a_finished_torrent_lets_go_of_its_files() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("Downloads");
    let state = dir.path().join("state");
    let data = contents(4, 3 * PIECE + 11);
    let bytes = torrent("song.flac", &[(&["song.flac"], data.clone())]);
    let file = out.join("song.flac");
    write(&file, &data);
    let source = TorrentSource::File(bytes);
    let keep_all = |_: &str| true;

    // Finished and removed without deleting: the data stays and nothing holds the file.
    let engine = TorrentEngine::start_offline_saved(&state, dir.path().join("d"), &keep_all)
        .await
        .unwrap();
    let (done, hash) = added(&engine, &source, &out).await;
    assert!(done);
    engine.remove(&hash, false).await.unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), data, "the file stays");
    let moved = out.join("moved.flac");
    std::fs::rename(&file, &moved).expect("nothing holds the file open");
    std::fs::rename(&moved, &file).unwrap();
    engine.shutdown().await;
    let engine = TorrentEngine::start_offline_saved(&state, dir.path().join("d"), &keep_all)
        .await
        .unwrap();
    assert!(
        !managed(&engine, &hash, false).await,
        "a removed torrent stays removed"
    );
    engine.shutdown().await;

    // A finished torrent saved by an older Prism (only paused): loaded again while kept...
    let engine = TorrentEngine::start_offline_saved(&state, dir.path().join("d"), &keep_all)
        .await
        .unwrap();
    assert!(finished(&engine, &source, &out).await);
    engine.pause(&hash).await.unwrap();
    engine.shutdown().await;
    let engine = TorrentEngine::start_offline_saved(&state, dir.path().join("d"), &keep_all)
        .await
        .unwrap();
    assert!(
        managed(&engine, &hash, true).await,
        "the saved state was read"
    );
    engine.shutdown().await;

    // ...and forgotten when it isn't: its deleted file doesn't come back.
    std::fs::remove_file(&file).unwrap();
    let engine =
        TorrentEngine::start_offline_saved(&state, dir.path().join("d"), &|h: &str| h != hash)
            .await
            .unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(
        !engine.is_managed(&hash),
        "the finished torrent was forgotten"
    );
    assert!(!file.exists(), "the deleted file stays deleted");
    assert!(!state.join(format!("{hash}.torrent")).exists());
    engine.shutdown().await;
}

/// A torrent still running when Prism stopped without pausing it (killed, or closed by an
/// installer) comes back paused, and resuming it works: it used to come back running, unseen,
/// and resuming failed with "torrent is already live".
#[tokio::test]
async fn a_torrent_left_running_comes_back_paused_and_resumes() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("Downloads");
    let state = dir.path().join("state");
    let data = contents(5, 4 * PIECE);
    let source = TorrentSource::File(torrent("show.mkv", &[(&["show.mkv"], data.clone())]));
    write(&out.join("show.mkv"), &data[..2 * PIECE]);
    let keep_all = |_: &str| true;

    let engine = TorrentEngine::start_offline_saved(&state, dir.path().join("d"), &keep_all)
        .await
        .unwrap();
    let (done, hash) = added(&engine, &source, &out).await;
    assert!(!done, "half the data: still downloading");
    engine.shutdown().await;

    let engine = TorrentEngine::start_offline_saved(&state, dir.path().join("d"), &keep_all)
        .await
        .unwrap();
    assert!(
        managed(&engine, &hash, true).await,
        "the saved state was read"
    );
    let start = Instant::now();
    while engine.progress(&hash).map(|p| p.state) != Some(prism_torrent::TorrentState::Paused) {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "it came back paused: {:?}",
            engine.progress(&hash).map(|p| p.state)
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    engine.resume(&hash).await.unwrap();
    engine.shutdown().await;
}

/// The file map shows which pieces are downloaded (#176): with the data of pieces 1 and 3 of 4
/// on disk, the session's check finds those two, and the map says so in order.
#[tokio::test]
async fn the_piece_map_shows_the_pieces_on_disk() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out");
    let data = contents(7, PIECE * 4);
    let source = TorrentSource::File(torrent("map.bin", &[(&["map.bin"], data.clone())]));
    let mut partial = vec![0u8; data.len()];
    for piece in [1, 3] {
        let r = piece * PIECE..(piece + 1) * PIECE;
        partial[r.clone()].copy_from_slice(&data[r]);
    }
    write(&out.join("map.bin"), &partial);
    let engine = TorrentEngine::start_offline(out.clone()).await.unwrap();
    let (done, hash) = added(&engine, &source, &out).await;
    assert!(!done);
    let pieces = engine
        .pieces(&hash, 100)
        .expect("pieces of a checked torrent");
    assert_eq!((pieces.total, pieces.done), (4, 2));
    assert_eq!(pieces.map, vec![0.0, 1.0, 0.0, 1.0]);
    let pieces = engine.pieces(&hash, 2).unwrap();
    assert_eq!(pieces.map, vec![0.5, 0.5]);
    // No network: nobody to download from.
    assert!(engine.peers(&hash).is_empty());
    assert!(engine.pieces("0123", 10).is_none());
    engine.shutdown().await;
}

fn with_web_seeds(mut torrent: Vec<u8>, urls: &[String]) -> Vec<u8> {
    assert_eq!(torrent.pop(), Some(b'e'));
    bstr(&mut torrent, b"url-list");
    if let [url] = urls {
        bstr(&mut torrent, url.as_bytes());
    } else {
        torrent.push(b'l');
        for url in urls {
            bstr(&mut torrent, url.as_bytes());
        }
        torrent.push(b'e');
    }
    torrent.push(b'e');
    torrent
}

async fn wait_for_web_seed(engine: &TorrentEngine, hash: &str) {
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let progress = engine.progress(hash).unwrap();
            assert!(progress.error.is_none(), "{progress:?}");
            if progress.finished {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("web seed did not finish: {:?}", engine.progress(hash)));
}

#[tokio::test]
async fn remote_torrent_uses_next_web_seed_when_the_first_sends_corrupt_bytes() {
    let server = prism_testserver::TestServer::start(Default::default())
        .await
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let data = contents(8, 2 * PIECE + 13);
    server.put_blob("bad", vec![0; data.len()], "application/octet-stream");
    server.put_blob("good", data.clone(), "application/octet-stream");
    let bytes = with_web_seeds(
        torrent("web.bin", &[(&["web.bin"], data.clone())]),
        &[server.url("/blob/bad"), server.url("/blob/good")],
    );
    server.put_blob("web.torrent", bytes, "application/x-bittorrent");
    let source = TorrentSource::Url(server.url("/blob/web.torrent"));
    let engine = TorrentEngine::start_offline(dir.path().to_path_buf())
        .await
        .unwrap();
    let hash = engine.add(&source, dir.path(), None, false).await.unwrap();
    wait_for_web_seed(&engine, &hash).await;
    assert_eq!(std::fs::read(dir.path().join("web.bin")).unwrap(), data);

    let requests = server.stats();
    assert_eq!(requests.requests_to("/blob/bad"), 1);
    assert!(requests.requests_to("/blob/good") >= 3);
    assert!(
        requests
            .requests
            .iter()
            .any(|r| { r.uri == "/blob/good" && r.range.as_deref() == Some("bytes=32768-32780") })
    );
    engine.shutdown().await;
}

#[tokio::test]
async fn paused_web_seed_resumes_after_restart_and_downloads_a_shared_piece() {
    let server = prism_testserver::TestServer::start(Default::default())
        .await
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("downloads");
    let state = dir.path().join("state");
    let a = contents(9, PIECE + 303);
    let b = contents(10, PIECE - 23);
    server.put_blob("My%20Pack/a.bin", a.clone(), "application/octet-stream");
    server.put_blob(
        "My%20Pack/nested/b%20%23.bin",
        b.clone(),
        "application/octet-stream",
    );
    let source = TorrentSource::File(with_web_seeds(
        torrent(
            "My Pack",
            &[(&["a.bin"], a), (&["nested", "b #.bin"], b.clone())],
        ),
        &[server.url("/blob/?token=X")],
    ));
    let keep_all = |_: &str| true;
    let engine = TorrentEngine::start_offline_saved(&state, out.clone(), &keep_all)
        .await
        .unwrap();
    let hash = engine
        .add(&source, &out, Some(vec![1]), true)
        .await
        .unwrap();
    assert!(managed(&engine, &hash, true).await);
    engine.shutdown().await;
    assert_eq!(server.stats().total_requests(), 0);

    let engine = TorrentEngine::start_offline_saved(&state, out.clone(), &keep_all)
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while engine.progress(&hash).unwrap().state != prism_torrent::TorrentState::Paused {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();
    engine.resume(&hash).await.unwrap();
    wait_for_web_seed(&engine, &hash).await;
    assert_eq!(
        std::fs::read(out.join("My Pack/nested/b #.bin")).unwrap(),
        b
    );
    let requests = server.stats().requests;
    let a_ranges: Vec<_> = requests
        .iter()
        .filter(|r| r.uri == "/blob/My%20Pack/a.bin?token=X")
        .map(|r| r.range.as_deref().unwrap())
        .collect();
    // File a is unselected. Only the end of it, which shares a piece with b, is needed.
    assert_eq!(a_ranges, ["bytes=16384-16686"]);
    engine.shutdown().await;
}

#[tokio::test]
async fn a_file_changed_on_the_mirror_leaves_the_other_pieces_to_it() {
    // The Internet Archive regenerates small files (thumbnails) after making a torrent: the
    // mirror then has that file at another size. Its pieces can't be had; the rest still can.
    let server = prism_testserver::TestServer::start(Default::default())
        .await
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let a = contents(11, 100);
    let b = contents(12, 2 * PIECE + 50);
    server.put_blob("Item/a.jpg", contents(13, 106), "image/jpeg");
    server.put_blob("Item/b.bin", b.clone(), "application/octet-stream");
    let source = TorrentSource::File(with_web_seeds(
        torrent("Item", &[(&["a.jpg"], a), (&["b.bin"], b)]),
        &[server.url("/blob/")],
    ));
    let engine = TorrentEngine::start_offline(dir.path().to_path_buf())
        .await
        .unwrap();
    let hash = engine.add(&source, dir.path(), None, false).await.unwrap();
    // Piece 0 holds a.jpg and the start of b.bin; pieces 1 and 2 hold only b.bin.
    let rest = (PIECE + 150) as u64;
    tokio::time::timeout(Duration::from_secs(15), async {
        while engine.progress(&hash).unwrap().downloaded < rest {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the other pieces didn't come: {:?}", engine.progress(&hash)));
    assert!(!engine.progress(&hash).unwrap().finished);
    engine.shutdown().await;
}

#[tokio::test]
async fn a_same_size_file_changed_on_the_mirror_leaves_the_other_pieces_to_it() {
    let server = prism_testserver::TestServer::start(Default::default())
        .await
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let a = contents(11, 100);
    let b = contents(12, 2 * PIECE + 50);
    // Piece 0 spans a.jpg and the start of b.bin. Only a.jpg has different bytes.
    let rest = (a.len() + b.len() - PIECE) as u64;
    server.put_blob("Item/a.jpg", contents(13, a.len()), "image/jpeg");
    server.put_blob("Item/b.bin", b.clone(), "application/octet-stream");
    let source = TorrentSource::File(with_web_seeds(
        torrent("Item", &[(&["a.jpg"], a), (&["b.bin"], b)]),
        &[server.url("/blob/")],
    ));
    let engine = TorrentEngine::start_offline(dir.path().to_path_buf())
        .await
        .unwrap();
    let hash = engine.add(&source, dir.path(), None, false).await.unwrap();
    tokio::time::timeout(Duration::from_secs(15), async {
        while engine.progress(&hash).unwrap().downloaded < rest {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the other pieces didn't come: {:?}", engine.progress(&hash)));
    let progress = engine.progress(&hash).unwrap();
    assert_eq!(progress.downloaded, rest);
    assert!(!progress.finished);
    engine.shutdown().await;
}
