//! HTTP integration tests against prism-testserver. Every downloaded file is verified by
//! SHA-256 against the server's deterministic content.

mod common;

use std::time::{Duration, Instant};

use common::*;
use prism_engine::{
    AuthScheme, ChecksumAlgo, ConflictPolicy, Credentials, DownloadEvent, DownloadState,
    EngineError, ExpectedChecksum, HttpMethod, ResumeState, SegmentStatus, Url,
};
use prism_testserver::{LimitMode, ServerConfig, expected_bytes, expected_sha256, versioned_seed};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn multi_segment_8_connections_with_keepalive_reuse() {
    init_tracing();
    let srv = default_server().await;
    let dir = tempfile::tempdir().unwrap();
    let size = 64 * MIB;
    // Throttled so the transfer lasts long enough to observe all connections.
    let h = engine().start(
        request(
            &srv.url(&format!("/file/a.bin?size={size}&seed=11&throttle=6M")),
            dir.path(),
            8,
        ),
        None,
        vec![],
    );
    let done = wait(&h, 120).await.unwrap();
    assert_eq!(done.size, size);
    assert_eq!(done.path, dir.path().join("a.bin"));
    assert_eq!(sha256_file(&done.path), expected_sha256(11, size));
    assert!(!dir.path().join("a.bin.prismpart").exists());
    let stats = srv.stats();
    assert!(
        stats.max_concurrent >= 6,
        "used {} connections at most",
        stats.max_concurrent
    );
    assert!(
        stats.total_connections() <= 24,
        "too many connections: {}",
        stats.total_connections()
    );
    assert!(
        stats.max_requests_per_connection() >= 2,
        "bounded ranges should reuse keep-alive connections: {:?}",
        stats
            .connections
            .iter()
            .map(|c| c.requests)
            .collect::<Vec<_>>()
    );
    // Accept-Encoding: identity on every request.
    assert!(
        stats
            .requests
            .iter()
            .all(|r| r.accept_encoding.as_deref() == Some("identity"))
    );
    let snap = h.snapshot();
    assert_eq!(snap.state, DownloadState::Completed);
    assert!(
        snap.segments
            .iter()
            .all(|s| s.status == SegmentStatus::Done)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn multi_segment_32_connections() {
    let srv = default_server().await;
    let dir = tempfile::tempdir().unwrap();
    let size = 64 * MIB + 12_345;
    let h = engine().start(
        request(
            &srv.url(&format!("/file/b.bin?size={size}&seed=12&throttle=2M")),
            dir.path(),
            32,
        ),
        None,
        vec![],
    );
    let done = wait(&h, 120).await.unwrap();
    assert_eq!(sha256_file(&done.path), expected_sha256(12, size));
    assert!(
        srv.stats().max_concurrent >= 16,
        "max concurrent {}",
        srv.stats().max_concurrent
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn throttled_server_benefits_from_connections() {
    let srv = default_server().await;
    let size = 16 * MIB;
    let url = srv.url(&format!("/file/t.bin?size={size}&seed=3&throttle=2M"));
    let dir1 = tempfile::tempdir().unwrap();
    let t = Instant::now();
    let h1 = engine().start(request(&url, dir1.path(), 1), None, vec![]);
    let single = transfer_time(&h1, t, 60).await;
    let d1 = wait(&h1, 60).await.unwrap();
    assert_eq!(sha256_file(&d1.path), expected_sha256(3, size));
    srv.reset_stats();
    let dir8 = tempfile::tempdir().unwrap();
    let t = Instant::now();
    let h8 = engine().start(request(&url, dir8.path(), 8), None, vec![]);
    let multi = transfer_time(&h8, t, 60).await;
    let d8 = wait(&h8, 60).await.unwrap();
    assert_eq!(sha256_file(&d8.path), expected_sha256(3, size));
    assert!(
        srv.stats().max_concurrent >= 6,
        "max concurrent {}",
        srv.stats().max_concurrent
    );
    assert!(
        single.as_secs_f64() / multi.as_secs_f64() >= 3.0,
        "speed-up too small: 1 conn {single:?}, 8 conns {multi:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn slow_connection_tail_is_split_and_raced() {
    let srv = default_server().await;
    let dir = tempfile::tempdir().unwrap();
    let size = 16 * MIB;
    // Connection #1 (the first worker after the probe) crawls at 32 KiB/s; alone it would need
    // minutes for its piece.
    let url = srv.url(&format!(
        "/file/s.bin?size={size}&seed=5&throttle=8M&slow_conn=1&slow_rate=32K"
    ));
    let h = engine().start(request(&url, dir.path(), 4), None, vec![]);
    let events = collect_events(&h);
    let t = Instant::now();
    let done = wait(&h, 60).await.unwrap();
    assert_eq!(sha256_file(&done.path), expected_sha256(5, size));
    assert!(
        t.elapsed() < Duration::from_secs(30),
        "tail not taken over: {:?}",
        t.elapsed()
    );
    let splits = events
        .lock()
        .unwrap()
        .iter()
        .filter(|e| matches!(e, DownloadEvent::SegmentSplit { .. }))
        .count();
    assert!(splits >= 3, "expected dynamic splits, got {splits}");
}

/// Connections that take a while to begin, as on mobile data: none is slow, so nothing is
/// downloaded twice.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn connections_that_only_begin_are_not_raced() {
    let srv = default_server().await;
    let dir = tempfile::tempdir().unwrap();
    let size = 6 * MIB;
    let url = srv.url(&format!(
        "/file/b.bin?size={size}&seed=6&throttle=512K&ttfb_ms=700"
    ));
    let h = engine().start(request(&url, dir.path(), 8), None, vec![]);
    let events = collect_events(&h);
    let done = wait(&h, 60).await.unwrap();
    assert_eq!(sha256_file(&done.path), expected_sha256(6, size));
    let raced = events
        .lock()
        .unwrap()
        .iter()
        .filter(|e| matches!(e, DownloadEvent::SegmentSplit { race: true, .. }))
        .count();
    assert_eq!(raced, 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn no_range_server_uses_single_connection() {
    let srv = default_server().await;
    let dir = tempfile::tempdir().unwrap();
    let size = 5 * MIB + 7;
    let h = engine().start(
        request(
            &srv.url(&format!("/file/n.bin?size={size}&seed=6&ranges=0")),
            dir.path(),
            8,
        ),
        None,
        vec![],
    );
    let events = collect_events(&h);
    let done = wait(&h, 60).await.unwrap();
    assert_eq!(sha256_file(&done.path), expected_sha256(6, size));
    assert_eq!(srv.stats().total_requests(), 1);
    assert!(!h.snapshot().resumable);
    let probed = events.lock().unwrap().iter().find_map(|e| match e {
        DownloadEvent::Probed(p) => Some(p.clone()),
        _ => None,
    });
    let p = probed.expect("probed event");
    assert!(!p.resumable && !p.accept_ranges);
    assert_eq!(p.size, Some(size));
}

/// #336: a server that honours a range only from byte 0 (Bandcamp) answers every later part
/// with the whole file. The download used to retry those parts forever; it now starts over
/// once with one connection and finishes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn server_ranging_only_from_the_start_finishes_in_one_piece() {
    let srv = default_server().await;
    let dir = tempfile::tempdir().unwrap();
    let size = 20 * MIB + 3;
    let h = engine().start(
        request(
            &srv.url(&format!(
                "/file/bc.zip?size={size}&seed=12&ranges_from_zero=1"
            )),
            dir.path(),
            8,
        ),
        None,
        vec![],
    );
    let events = collect_events(&h);
    let done = wait(&h, 90).await.unwrap();
    assert_eq!(sha256_file(&done.path), expected_sha256(12, size));
    assert_eq!(done.path.file_name().unwrap(), "bc.zip");
    assert!(!h.snapshot().resumable);
    assert!(
        events
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, DownloadEvent::Restarted { .. }))
    );
    // No part file is left behind.
    let left: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(left, vec![std::ffi::OsString::from("bc.zip")]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn no_range_server_restarts_after_drop() {
    let srv = default_server().await;
    let dir = tempfile::tempdir().unwrap();
    let size = 3 * MIB;
    // Random drops (1% per 64 KiB block): an attempt fails ~40% of the time and the
    // non-resumable stream must restart from zero.
    let url = srv.url(&format!(
        "/file/nd.bin?size={size}&seed=9&ranges=0&drop_prob=0.01"
    ));
    let h = engine().start(request(&url, dir.path(), 1), None, vec![]);
    let done = wait(&h, 120).await.unwrap();
    assert_eq!(sha256_file(&done.path), expected_sha256(9, size));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn redirect_chain_is_followed_and_final_url_reused() {
    let srv = default_server().await;
    let dir = tempfile::tempdir().unwrap();
    let size = 9 * MIB;
    let target = format!("/file/r.bin?size={size}&seed=7");
    let enc: String = url::form_urlencoded::byte_serialize(target.as_bytes()).collect();
    let h = engine().start(
        request(
            &srv.url(&format!("/redirect/3?code=307&to={enc}")),
            dir.path(),
            4,
        ),
        None,
        vec![],
    );
    let done = wait(&h, 60).await.unwrap();
    assert_eq!(done.path.file_name().unwrap(), "r.bin");
    assert_eq!(sha256_file(&done.path), expected_sha256(7, size));
    // Only the probe went through the redirect chain; workers used the final URL directly.
    assert_eq!(srv.stats().requests_to("/redirect/3"), 1);
    assert!(
        h.snapshot()
            .final_url
            .unwrap()
            .path()
            .ends_with("/file/r.bin")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_byte_window_is_saved_as_the_whole_file() {
    let srv = default_server().await;
    let dir = tempfile::tempdir().unwrap();
    let size = 6 * MIB;
    let (from, to) = (MIB + 12_345, 5 * MIB + 777);
    let mut req = request(
        &srv.url(&format!("/file/w.bin?size={size}&seed=41")),
        dir.path(),
        4,
    );
    // Small requests (like YouTube's 10 MiB chunks), so the window is fetched in many ranges.
    req.max_request_size = Some(256 * 1024);
    req.window = Some((from, to));
    let h = engine().start(req, None, vec![]);
    let done = wait(&h, 60).await.unwrap();
    assert_eq!(done.size, to - from);
    assert!(
        std::fs::read(&done.path).unwrap() == expected_bytes(41, from..to),
        "the saved file is not the window's bytes"
    );
    // Every request asked for bytes inside the window, over several connections.
    let ranges: Vec<(u64, u64)> = srv
        .stats()
        .requests
        .iter()
        .filter(|r| r.uri.starts_with("/file/w.bin"))
        .map(|r| {
            let v = r.range.as_deref().expect("a range request");
            let (a, b) = v.trim_start_matches("bytes=").split_once('-').unwrap();
            (a.parse().unwrap(), b.parse().unwrap())
        })
        .collect();
    assert!(ranges.len() > 4, "{ranges:?}");
    assert!(
        ranges.iter().all(|&(a, b)| a >= from && b < to),
        "{ranges:?}"
    );

    // A server that ignores ranges would send the whole file: that's an error, not a file.
    let mut req = request(
        &srv.url(&format!("/file/w2.bin?size={size}&seed=42&ranges=0")),
        dir.path(),
        4,
    );
    req.window = Some((from, to));
    let h = engine().start(req, None, vec![]);
    assert!(matches!(
        wait(&h, 60).await,
        Err(EngineError::RangeNotSupported)
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn expired_signed_redirect_target_falls_back_to_original_url() {
    let srv = default_server().await;
    let dir = tempfile::tempdir().unwrap();
    let size = 8 * MIB;
    // Each pass through /redirect yields a fresh /expiring/k{n} URL valid for 700 ms.
    let target = format!("/expiring/k{{n}}?size={size}&seed=8&throttle=2M&ttl_ms=700");
    let enc: String = url::form_urlencoded::byte_serialize(target.as_bytes()).collect();
    let mut req = request(&srv.url(&format!("/redirect/1?to={enc}")), dir.path(), 4);
    // Small requests (like YouTube's 10 MiB chunks) so workers keep issuing new ones.
    req.max_request_size = Some(512 * 1024);
    let h = engine().start(req, None, vec![]);
    let done = wait(&h, 60).await.unwrap();
    assert_eq!(sha256_file(&done.path), expected_sha256(8, size));
    assert!(
        srv.stats().requests_to("/redirect/1") >= 2,
        "should have re-resolved the redirect"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_expired_link_teaches_no_connection_limit() {
    // Its refusals come one connection after the other, as those of a server with a limit do.
    let srv = default_server().await;
    let dir = tempfile::tempdir().unwrap();
    let mut req = request(
        &srv.url("/expiring/a.mp4?size=32M&seed=3&throttle=1M&ttl_ms=900&ttl_status=403"),
        dir.path(),
        8,
    );
    req.max_request_size = Some(512 * 1024);
    let e = engine();
    let err = wait(&e.start(req, None, vec![]), 60).await.unwrap_err();
    assert_eq!(err, EngineError::LinkExpired);
    assert!(e.host_limits().is_empty(), "{:?}", e.host_limits());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_link_that_expires_in_minutes_is_read_in_one_request() {
    // #199: itch.io's signed links expire a minute after the click. The extra connections (and
    // the next requests of the first one) were refused, and the download stopped at 15%. Here
    // the link refuses every request after 400 ms; the file takes a few seconds.
    let srv = default_server().await;
    let dir = tempfile::tempdir().unwrap();
    let size = 4 * MIB;
    let path = "/expiring/itch.zip";
    let mut req = request(
        &srv.url(&format!(
            "{path}?size={size}&seed=21&throttle=1M&ttl_ms=400&X-Amz-Expires=60&X-Amz-Signature=ab"
        )),
        dir.path(),
        8,
    );
    req.max_request_size = Some(512 * 1024);
    let done = wait(&engine().start(req, None, vec![]), 60).await.unwrap();
    assert_eq!(sha256_file(&done.path), expected_sha256(21, size));
    assert_eq!(
        srv.stats().requests_to(path),
        1,
        "one request, like a browser"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_uploads_of_the_same_file_are_one_file() {
    // #201: Microsoft's CDN serves the .NET installers from two uploads of them, with their own
    // ETags; each answer carries the same hash of the whole file, so it's the same file.
    let srv = default_server().await;
    let size = 8 * MIB;
    let dir = tempfile::tempdir().unwrap();
    let url = srv.url(&format!(
        "/file/dotnet.exe?size={size}&seed=23&copies=2&md5=1&throttle=8M"
    ));
    let done = wait(
        &engine().start(request(&url, dir.path(), 4), None, vec![]),
        60,
    )
    .await
    .unwrap();
    assert_eq!(sha256_file(&done.path), expected_sha256(23, size));

    // Without that hash, a different ETag still means the file changed.
    let dir = tempfile::tempdir().unwrap();
    let url = srv.url(&format!(
        "/file/other.exe?size={size}&seed=23&copies=2&throttle=8M"
    ));
    assert_eq!(
        wait(
            &engine().start(request(&url, dir.path(), 4), None, vec![]),
            60
        )
        .await
        .unwrap_err(),
        EngineError::ValidatorMismatch
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn basic_and_digest_auth() {
    let srv = default_server().await;
    let size = 3 * MIB;
    for (mode, scheme) in [
        ("basic", AuthScheme::Basic),
        ("basic", AuthScheme::Auto),
        ("digest", AuthScheme::Auto),
        ("digest", AuthScheme::Digest),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut req = request(
            &srv.url(&format!("/file/auth.bin?size={size}&seed=13&auth={mode}")),
            dir.path(),
            4,
        );
        req.auth = Some(Credentials {
            username: "user".into(),
            password: "pass".into(),
            scheme,
        });
        let done = wait(&engine().start(req, None, vec![]), 60)
            .await
            .unwrap_or_else(|e| panic!("{mode}/{scheme:?}: {e}"));
        assert_eq!(sha256_file(&done.path), expected_sha256(13, size), "{mode}");
    }
    // Wrong or missing credentials fail fast with AuthRequired.
    for creds in [
        None,
        Some(Credentials {
            username: "user".into(),
            password: "nope".into(),
            scheme: AuthScheme::Auto,
        }),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut req = request(
            &srv.url("/file/auth.bin?size=1000&auth=digest"),
            dir.path(),
            4,
        );
        req.auth = creds;
        assert_eq!(
            wait(&engine().start(req, None, vec![]), 30)
                .await
                .unwrap_err(),
            EngineError::AuthRequired
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn server_connection_limit_is_detected() {
    for mode in [LimitMode::Status503, LimitMode::Reset] {
        let srv = server(ServerConfig {
            max_connections: Some(4),
            limit_mode: mode,
            ..Default::default()
        })
        .await;
        let dir = tempfile::tempdir().unwrap();
        let size = 24 * MIB;
        let eng = engine();
        let h = eng.start(
            request(
                &srv.url(&format!("/file/l.bin?size={size}&seed=14&throttle=4M")),
                dir.path(),
                16,
            ),
            None,
            vec![],
        );
        let events = collect_events(&h);
        let done = wait(&h, 120)
            .await
            .unwrap_or_else(|e| panic!("{mode:?}: {e}"));
        assert_eq!(sha256_file(&done.path), expected_sha256(14, size));
        let limit = events.lock().unwrap().iter().find_map(|e| match e {
            DownloadEvent::ServerLimitDetected { connections } => Some(*connections),
            _ => None,
        });
        let limit = limit.unwrap_or_else(|| panic!("{mode:?}: no limit detected"));
        // A connection that worked and is being asked for again counts too (#550).
        assert!((1..=5).contains(&limit), "{mode:?}: limit {limit}");
        let learned = eng.host_limits();
        assert_eq!(learned.len(), 1);
        assert!(learned[0].connections <= 5, "{learned:?}");
        assert!(srv.stats().max_concurrent <= 4);
    }
}

/// A server that takes `max` connections at once and still counts a lost one for `lingers`. All
/// connections but two go silent together once `stall_at` bytes were sent, as when a network
/// drops. Returns its address and how many it refused.
async fn stalling_server(
    size: u64,
    seed: u64,
    max: usize,
    stall_at: u64,
    lingers: Duration,
) -> (
    std::net::SocketAddr,
    std::sync::Arc<std::sync::atomic::AtomicUsize>,
) {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::SeqCst};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let counted = Arc::new(AtomicUsize::new(0));
    let refused = Arc::new(AtomicUsize::new(0));
    let sent = Arc::new(AtomicU64::new(0));
    let refusals = refused.clone();
    tokio::spawn(async move {
        let mut index = 0;
        while let Ok((mut c, _)) = listener.accept().await {
            index += 1;
            let (counted, refused, sent, no) =
                (counted.clone(), refused.clone(), sent.clone(), index);
            tokio::spawn(async move {
                let over = counted.fetch_add(1, SeqCst) >= max;
                let stalls = no > 2 && no <= max;
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                'open: loop {
                    let head = loop {
                        if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            let head = String::from_utf8_lossy(&buf[..p]).to_ascii_lowercase();
                            buf.drain(..p + 4);
                            break head;
                        }
                        match c.read(&mut chunk).await {
                            Ok(n) if n > 0 => buf.extend_from_slice(&chunk[..n]),
                            _ => break 'open,
                        }
                    };
                    if over {
                        refused.fetch_add(1, SeqCst);
                        let _ = c
                            .write_all(b"HTTP/1.1 503 Busy\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
                            .await;
                        break;
                    }
                    let (a, b) = head
                        .lines()
                        .find_map(|l| l.strip_prefix("range: bytes="))
                        .and_then(|r| r.split_once('-'))
                        .map_or((0, size - 1), |(a, b)| {
                            (a.parse().unwrap(), b.trim().parse().unwrap_or(size - 1))
                        });
                    let headers = format!(
                        "HTTP/1.1 206 Partial Content\r\ncontent-length: {}\r\ncontent-range: bytes {a}-{b}/{size}\r\naccept-ranges: bytes\r\netag: \"s\"\r\n\r\n",
                        b + 1 - a
                    );
                    if c.write_all(headers.as_bytes()).await.is_err() {
                        break;
                    }
                    let mut at = a;
                    while at <= b {
                        if stalls && sent.load(SeqCst) >= stall_at {
                            // Silent until the other side gives up.
                            while matches!(c.read(&mut chunk).await, Ok(n) if n > 0) {}
                            break 'open;
                        }
                        let end = (at + 32 * 1024).min(b + 1);
                        if c.write_all(&expected_bytes(seed, at..end)).await.is_err() {
                            break 'open;
                        }
                        sent.fetch_add(end - at, SeqCst);
                        at = end;
                        // About 3 MiB/s.
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                }
                if !over {
                    tokio::time::sleep(lingers).await;
                }
                counted.fetch_sub(1, SeqCst);
            });
        }
    });
    (addr, refusals)
}

/// Most connections go silent at once and the server still counts them when they are asked for
/// again: that is no limit of the server, and the download gets all of them back (#550: 12 of 32
/// were left for good, at a tenth of the speed).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn lost_connections_are_no_server_limit() {
    let size = 96 * MIB;
    let (addr, refusals) =
        stalling_server(size, 57, 12, 12 * MIB, Duration::from_millis(900)).await;
    let eng = prism_engine::Engine::new(prism_engine::EngineConfig {
        read_timeout: Duration::from_millis(800),
        ..Default::default()
    });
    let dir = tempfile::tempdir().unwrap();
    let h = eng.start(
        request(&format!("http://{addr}/s.bin"), dir.path(), 12),
        None,
        vec![],
    );
    let events = collect_events(&h);
    let done = wait(&h, 120).await.unwrap();
    assert_eq!(sha256_file(&done.path), expected_sha256(57, size));
    assert!(
        refusals.load(std::sync::atomic::Ordering::SeqCst) > 0,
        "the server refused nobody, the test tests nothing"
    );
    let lowest = events
        .lock()
        .unwrap()
        .iter()
        .filter_map(|e| match e {
            DownloadEvent::ServerLimitDetected { connections } => Some(*connections),
            _ => None,
        })
        .min();
    assert!(lowest.is_none_or(|l| l >= 10), "limit {lowest:?} of 12");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn random_connection_drops_are_survived() {
    let srv = default_server().await;
    let dir = tempfile::tempdir().unwrap();
    let size = 32 * MIB;
    let h = engine().start(
        request(
            &srv.url(&format!("/file/d.bin?size={size}&seed=15&drop_prob=0.01")),
            dir.path(),
            8,
        ),
        None,
        vec![],
    );
    let events = collect_events(&h);
    let done = wait(&h, 120).await.unwrap();
    assert_eq!(sha256_file(&done.path), expected_sha256(15, size));
    assert!(
        events
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, DownloadEvent::Retrying { .. })),
        "drops should cause retries"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn frequent_drops_keep_throughput_and_connections() {
    let srv = default_server().await;
    let dir = tempfile::tempdir().unwrap();
    let size = 96 * MIB;
    // 16 connections × 3 MiB/s = 48 MiB/s nominal; 2% of the 16 KiB blocks drop the connection.
    let url = srv.url(&format!(
        "/file/fd.bin?size={size}&seed=28&throttle=3M&drop_prob=0.02"
    ));
    let h = engine().start(request(&url, dir.path(), 16), None, vec![]);
    let events = collect_events(&h);
    let t = Instant::now();
    let done = wait(&h, 120).await.unwrap();
    let secs = t.elapsed().as_secs_f64();
    assert_eq!(sha256_file(&done.path), expected_sha256(28, size));
    let rate = size as f64 / secs / MIB as f64;
    // Shared CI runners are often CPU-starved; locally the bar is 40% of nominal.
    let bar = if std::env::var_os("CI").is_some() {
        0.15
    } else {
        0.4
    };
    assert!(
        rate >= bar * 48.0,
        "throughput {rate:.1} MiB/s (< {:.0}% of 48 MiB/s) in {secs:.1}s",
        bar * 100.0
    );
    assert!(
        !events
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, DownloadEvent::ServerLimitDetected { .. })),
        "dropped connections must not be mistaken for a connection limit"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pause_and_resume_in_new_engine() {
    let srv = default_server().await;
    let dir = tempfile::tempdir().unwrap();
    let size = 32 * MIB;
    let url = srv.url(&format!("/file/p.bin?size={size}&seed=16&throttle=4M"));
    let h = engine().start(request(&url, dir.path(), 4), None, vec![]);
    wait_for_progress(&h, 6 * MIB).await;
    let state = h.pause().await.expect("resume state");
    assert_eq!(wait(&h, 5).await.unwrap_err(), EngineError::Paused);
    assert_eq!(h.state(), DownloadState::Paused);
    assert!(state.resumable);
    assert!(
        state.downloaded() >= 6 * MIB,
        "state claims {}",
        state.downloaded()
    );
    assert!(state.part_path.exists());
    // Persist as JSON like the app does, then "restart the app".
    let json = state.to_json();
    drop(h);
    let state = ResumeState::from_json(&json).unwrap();
    state.verify_against_disk().unwrap();
    srv.reset_stats();
    let h2 = engine().start(request(&url, dir.path(), 4), Some(state.clone()), vec![]);
    let done = wait(&h2, 120).await.unwrap();
    assert_eq!(done.path, state.final_path);
    assert_eq!(sha256_file(&done.path), expected_sha256(16, size));
    assert!(
        done.transferred <= size - state.downloaded() + 2 * MIB,
        "re-downloaded too much: {}",
        done.transferred
    );
    let first = srv.stats().requests.into_iter().next().unwrap();
    assert!(first.if_range.is_some(), "resume must send If-Range");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn resume_after_resource_change_is_rejected() {
    for (query, name) in [("", "v.bin"), ("&etag=0&lm=0", "w.bin")] {
        let srv = default_server().await;
        let dir = tempfile::tempdir().unwrap();
        let size = 16 * MIB;
        let url = srv.url(&format!(
            "/file/{name}?size={size}&seed=17&throttle=4M{query}"
        ));
        let h = engine().start(request(&url, dir.path(), 4), None, vec![]);
        wait_for_progress(&h, 3 * MIB).await;
        let state = h.pause().await.unwrap();
        // Same resource: resumes fine (validators or overlap check pass) — tested elsewhere;
        // here the content changes on the server.
        srv.set_version(name, 1);
        let h2 = engine().start(request(&url, dir.path(), 4), Some(state), vec![]);
        assert_eq!(
            wait(&h2, 60).await.unwrap_err(),
            EngineError::ValidatorMismatch,
            "{query}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn resume_without_validators_uses_overlap_check() {
    let srv = default_server().await;
    let dir = tempfile::tempdir().unwrap();
    let size = 16 * MIB;
    let url = srv.url(&format!(
        "/file/nv.bin?size={size}&seed=18&throttle=4M&etag=0&lm=0"
    ));
    let h = engine().start(request(&url, dir.path(), 4), None, vec![]);
    wait_for_progress(&h, 3 * MIB).await;
    let state = h.pause().await.unwrap();
    assert!(state.etag.is_none() && state.last_modified.is_none());
    srv.reset_stats();
    let done = wait(
        &engine().start(request(&url, dir.path(), 4), Some(state), vec![]),
        60,
    )
    .await
    .unwrap();
    assert_eq!(sha256_file(&done.path), expected_sha256(18, size));
    let first = &srv.stats().requests[0];
    assert!(first.if_range.is_none());
}

#[test]
fn crash_and_resume_from_checkpoint() {
    let srv_rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let srv = srv_rt.block_on(default_server());
    let dir = tempfile::tempdir().unwrap();
    let size = 24 * MIB;
    let url = srv.url(&format!("/file/c.bin?size={size}&seed=19&throttle=3M"));

    // "Process" 1: download, checkpoint periodically, then die without pausing.
    let crash_rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let checkpoint = crash_rt.block_on(async {
        let h = engine().start(request(&url, dir.path(), 4), None, vec![]);
        // There is nothing to checkpoint until the job has probed and created its file, which
        // can take a while on a busy runner; from then on every checkpoint must succeed.
        tokio::time::timeout(Duration::from_secs(60), async {
            let mut taken = 0;
            loop {
                tokio::time::sleep(Duration::from_millis(250)).await;
                match h.checkpoint().await {
                    Some(c) => {
                        taken += 1;
                        if taken >= 3 && c.downloaded() > 0 {
                            assert!(!h.is_finished(), "finished before the crash");
                            return c;
                        }
                    }
                    None => assert_eq!(taken, 0, "checkpoint failed mid-download"),
                }
            }
        })
        .await
        .expect("no checkpoint with data")
    });
    crash_rt.shutdown_background();
    assert!(checkpoint.downloaded() > 0);
    // The durable state must describe bytes that really are on disk.
    let on_disk = std::fs::read(&checkpoint.part_path).unwrap();
    for s in &checkpoint.segments {
        let want = prism_testserver::expected_bytes(19, s.start..s.pos);
        assert_eq!(
            &on_disk[s.start as usize..s.pos as usize],
            &want[..],
            "segment {s:?} not on disk"
        );
    }

    // "Process" 2: resume from the persisted checkpoint.
    let json = checkpoint.to_json();
    let done = srv_rt.block_on(async {
        let state = ResumeState::from_json(&json).unwrap();
        wait(
            &engine().start(request(&url, dir.path(), 4), Some(state), vec![]),
            120,
        )
        .await
    });
    let done = done.unwrap();
    assert_eq!(sha256_file(&done.path), expected_sha256(19, size));
    drop(srv);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn change_url_mid_download() {
    let srv = default_server().await;
    let dir = tempfile::tempdir().unwrap();
    let size = 16 * MIB;
    let q = format!("size={size}&seed=20&throttle=3M");
    let h = engine().start(
        request(&srv.url(&format!("/file/old.bin?{q}")), dir.path(), 4),
        None,
        vec![],
    );
    let events = collect_events(&h);
    wait_for_progress(&h, 2 * MIB).await;
    // A different size is rejected...
    let bad = Url::parse(&srv.url(&format!("/file/x.bin?size={}&seed=20", size + 1))).unwrap();
    assert_eq!(
        h.change_url(bad).await.unwrap_err(),
        EngineError::ValidatorMismatch
    );
    // ...the same file elsewhere is accepted. Connections reopen on it at once, possibly
    // before `change_url` has returned here.
    let new = Url::parse(&srv.url(&format!("/file/new.bin?{q}"))).unwrap();
    let before = srv.stats().requests.len();
    h.change_url(new.clone()).await.unwrap();
    let mark = srv.stats().requests.len();
    let done = wait(&h, 60).await.unwrap();
    assert_eq!(sha256_file(&done.path), expected_sha256(20, size));
    let requests = srv.stats().requests;
    let after: Vec<_> = requests[mark..].iter().map(|r| r.uri.clone()).collect();
    assert!(
        after.iter().all(|u| !u.starts_with("/file/old.bin")),
        "old URL used after change: {after:?}"
    );
    // Data requests, not the validation probe of the first byte.
    assert!(
        requests[before..]
            .iter()
            .any(|r| r.uri.starts_with("/file/new.bin") && r.range.as_deref() != Some("bytes=0-0")),
        "new URL not used"
    );
    assert!(
        events
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, DownloadEvent::UrlChanged { .. }))
    );
    assert_eq!(h.resume_state().map(|s| s.url), Some(new));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mirrors_are_validated_and_used() {
    let srv = default_server().await;
    let dir = tempfile::tempdir().unwrap();
    let size = 32 * MIB;
    let q = format!("size={size}&seed=21&throttle=4M");
    let mut req = request(&srv.url(&format!("/file/primary.bin?{q}")), dir.path(), 8);
    // Mirrors are validated in the background and join the rotation when a worker issues its
    // next request. Small requests make every worker pick a source many times; with whole
    // segments a late validation (busy machine) would leave the mirror unused.
    req.max_request_size = Some(512 * 1024);
    req.mirrors = vec![
        Url::parse(&srv.url(&format!("/file/mirror.bin?{q}"))).unwrap(),
        Url::parse(&srv.url(&format!("/file/wrong.bin?size={}&seed=21", size / 2))).unwrap(),
    ];
    let done = wait(&engine().start(req, None, vec![]), 60).await.unwrap();
    assert_eq!(done.path.file_name().unwrap(), "primary.bin");
    assert_eq!(sha256_file(&done.path), expected_sha256(21, size));
    let stats = srv.stats();
    let ranged = |p: &str| {
        stats
            .requests
            .iter()
            .filter(|r| r.uri.starts_with(p) && r.range.as_deref() != Some("bytes=0-0"))
            .count()
    };
    assert!(ranged("/file/mirror.bin") >= 1, "mirror unused");
    assert!(ranged("/file/primary.bin") >= 1);
    assert_eq!(ranged("/file/wrong.bin"), 0, "invalid mirror used");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn speed_limit_is_respected_and_live_adjustable() {
    let srv = default_server().await;
    let dir = tempfile::tempdir().unwrap();
    let size = 6 * MIB;
    let mut req = request(
        &srv.url(&format!("/file/sl.bin?size={size}&seed=22")),
        dir.path(),
        8,
    );
    req.speed_limit = 2 * MIB;
    let t = Instant::now();
    let h = engine().start(req, None, vec![]);
    // Measure the transfer only (finalizing fsyncs, which is slow on some CI file systems).
    let mut events = h.events();
    let (transfer, races) = tokio::time::timeout(Duration::from_secs(60), async {
        let mut races = 0;
        loop {
            match events.recv().await {
                Ok(DownloadEvent::StateChanged {
                    state: DownloadState::Finalizing,
                }) => return (t.elapsed(), races),
                Ok(DownloadEvent::SegmentSplit { race: true, .. }) => races += 1,
                _ => {}
            }
        }
    })
    .await
    .unwrap();
    let done = wait(&h, 60).await.unwrap();
    let secs = transfer.as_secs_f64();
    assert_eq!(sha256_file(&done.path), expected_sha256(22, size));
    // Racing a tail duplicates bytes, which under a cap only burns the shared budget.
    assert_eq!(races, 0, "tail races while rate-limited");
    // 3 s nominal minus the 250 ms burst allowance, plus CI jitter.
    assert!(
        (2.4..=3.9).contains(&secs),
        "6 MiB at 2 MiB/s took {secs:.2}s"
    );

    // Live change: start at 1 MiB/s, lift the limit after 1 s.
    let dir = tempfile::tempdir().unwrap();
    let mut req = request(
        &srv.url(&format!("/file/sl2.bin?size={}&seed=22", 16 * MIB)),
        dir.path(),
        4,
    );
    req.speed_limit = MIB;
    let t = Instant::now();
    let h = engine().start(req, None, vec![]);
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(h.snapshot().downloaded < 2 * MIB);
    h.set_speed_limit(0);
    wait(&h, 60).await.unwrap();
    assert!(
        t.elapsed() < Duration::from_secs(6),
        "limit not lifted: {:?}",
        t.elapsed()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn global_and_queue_limiters_apply() {
    let srv = default_server().await;
    let dir = tempfile::tempdir().unwrap();
    let eng = engine();
    eng.global_limiter().set_rate(4 * MIB);
    let queue = std::sync::Arc::new(prism_engine::RateLimiter::new(2 * MIB));
    let t = Instant::now();
    let h = eng.start(
        request(
            &srv.url(&format!("/file/q.bin?size={}&seed=1", 4 * MIB)),
            dir.path(),
            4,
        ),
        None,
        vec![queue],
    );
    let secs = transfer_time(&h, t, 60).await.as_secs_f64();
    wait(&h, 60).await.unwrap();
    assert!(
        (1.7..=2.6).contains(&secs),
        "queue limit (2 MiB/s) not applied: {secs:.2}s"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_body_gzipped_against_identity_is_saved_decoded() {
    // #290: S3 sends a stored-gzipped installer with `Content-Encoding: gzip` though the engine
    // asks for `identity`. The ranges count the gzipped bytes; the saved file is the installer.
    use std::io::Write;
    let srv = default_server().await;
    let original = expected_bytes(31, 0..4 * MIB);
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    gz.write_all(&original).unwrap();
    let gzipped = gz.finish().unwrap();
    assert!(
        gzipped.len() as u64 > 2 * MIB,
        "big enough for several connections"
    );
    srv.put_blob(
        "OverwolfInstaller.exe",
        gzipped.clone(),
        "application/octet-stream",
    );
    srv.put_blob("kernel.tar.gz", gzipped.clone(), "application/x-gzip");

    let dir = tempfile::tempdir().unwrap();
    let mut req = request(
        &srv.url("/blob/OverwolfInstaller.exe?encoding=gzip"),
        dir.path(),
        4,
    );
    req.checksum = Some(ExpectedChecksum {
        algo: ChecksumAlgo::Sha256,
        hex: prism_testserver::sha256_hex(&original),
    });
    let h = engine().start(req, None, vec![]);
    let done = wait(&h, 60).await.unwrap();
    assert_eq!(done.size, original.len() as u64);
    assert_eq!(done.checksum_ok, Some(true));
    assert_eq!(std::fs::read(&done.path).unwrap(), original);
    assert!(
        srv.stats()
            .requests
            .iter()
            .filter(|r| r.range.is_some())
            .count()
            >= 2,
        "the gzipped bytes still came over ranges"
    );
    let names: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        names,
        ["OverwolfInstaller.exe"],
        "no part or temporary file left"
    );

    // A .gz archive stays an archive, as in a browser.
    let dir = tempfile::tempdir().unwrap();
    let done = wait(
        &engine().start(
            request(&srv.url("/blob/kernel.tar.gz?encoding=gzip"), dir.path(), 4),
            None,
            vec![],
        ),
        60,
    )
    .await
    .unwrap();
    assert_eq!(std::fs::read(&done.path).unwrap(), gzipped);

    // A server that says gzip but sends plain bytes: kept as sent.
    srv.put_blob("plain.exe", original.clone(), "application/octet-stream");
    let dir = tempfile::tempdir().unwrap();
    let done = wait(
        &engine().start(
            request(&srv.url("/blob/plain.exe?encoding=gzip"), dir.path(), 4),
            None,
            vec![],
        ),
        60,
    )
    .await
    .unwrap();
    assert_eq!(std::fs::read(&done.path).unwrap(), original);

    // The gzip mark, but cut off: the download fails instead of saving a broken file.
    let mut broken = gzipped.clone();
    broken.truncate(gzipped.len() / 2);
    srv.put_blob("broken.exe", broken, "application/octet-stream");
    let dir = tempfile::tempdir().unwrap();
    let err = wait(
        &engine().start(
            request(&srv.url("/blob/broken.exe?encoding=gzip"), dir.path(), 4),
            None,
            vec![],
        ),
        60,
    )
    .await
    .unwrap_err();
    assert!(err.user_message().contains("gzip"), "{err}");
    assert!(!dir.path().join("broken.exe").exists());
    let names: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        names.iter().all(|n| !n.ends_with(".decoded")),
        "no decoded copy left: {names:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn checksum_verification() {
    let srv = default_server().await;
    let size = 2 * MIB;
    let url = srv.url(&format!("/file/sum.bin?size={size}&seed=23"));
    let dir = tempfile::tempdir().unwrap();
    let mut req = request(&url, dir.path(), 4);
    req.checksum = Some(ExpectedChecksum {
        algo: ChecksumAlgo::Sha256,
        hex: expected_sha256(23, size).to_uppercase(),
    });
    let done = wait(&engine().start(req, None, vec![]), 60).await.unwrap();
    assert_eq!(done.checksum_ok, Some(true));

    let dir = tempfile::tempdir().unwrap();
    let mut req = request(&url, dir.path(), 4);
    req.checksum = Some(ExpectedChecksum {
        algo: ChecksumAlgo::Md5,
        hex: "00".repeat(16),
    });
    match wait(&engine().start(req, None, vec![]), 60)
        .await
        .unwrap_err()
    {
        EngineError::ChecksumMismatch {
            expected,
            actual,
            path,
        } => {
            assert_eq!(expected, "00".repeat(16));
            assert_eq!(actual.len(), 32);
            assert!(path.exists(), "file is kept for inspection");
        }
        other => panic!("unexpected {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn bad_checksum_cannot_replace_an_existing_file() {
    let srv = default_server().await;
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("keep.bin");
    std::fs::write(&target, b"previous verified file").unwrap();
    let mut req = request(&srv.url("/file/keep.bin?size=1024&seed=23"), dir.path(), 2);
    req.destination.conflict = ConflictPolicy::Overwrite;
    req.checksum = Some(ExpectedChecksum {
        algo: ChecksumAlgo::Sha256,
        hex: "00".repeat(32),
    });
    let error = wait(&engine().start(req, None, vec![]), 10)
        .await
        .unwrap_err();
    assert_eq!(std::fs::read(&target).unwrap(), b"previous verified file");
    match error {
        EngineError::ChecksumMismatch { path, .. } => {
            assert_ne!(path, target);
            assert!(path.exists(), "unverified bytes are kept for inspection");
        }
        other => panic!("unexpected {other:?}"),
    }
}

#[tokio::test]
async fn malformed_partial_answers_fail_after_one_plain_request() {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let requests = Arc::new(AtomicUsize::new(0));
    let seen = requests.clone();
    let server = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut request = [0u8; 4096];
            let _ = stream.read(&mut request).await;
            seen.fetch_add(1, Ordering::Relaxed);
            let _ = stream
                .write_all(
                    b"HTTP/1.1 206 Partial Content
Content-Range: bytes nonsense
Content-Length: 1
Connection: close

x",
                )
                .await;
        }
    });
    let dir = tempfile::tempdir().unwrap();
    let req = request(&format!("http://{address}/bad.bin"), dir.path(), 1);
    let result = tokio::time::timeout(Duration::from_secs(5), engine().probe(&req)).await;
    server.abort();
    assert_eq!(
        result
            .expect("the probe must not loop forever")
            .unwrap_err(),
        EngineError::RangeNotSupported
    );
    assert_eq!(requests.load(Ordering::Relaxed), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn file_name_from_content_disposition_and_conflict_rename() {
    let srv = default_server().await;
    let dir = tempfile::tempdir().unwrap();
    let cd = "attachment; filename=\"fallback.bin\"; filename*=UTF-8''r%C3%A9sum%C3%A9%20v2.pdf";
    let enc: String = url::form_urlencoded::byte_serialize(cd.as_bytes()).collect();
    let url = srv.url(&format!("/file/download?size=1000&seed=24&cd={enc}"));
    let first = wait(
        &engine().start(request(&url, dir.path(), 2), None, vec![]),
        30,
    )
    .await
    .unwrap();
    assert_eq!(first.path, dir.path().join("résumé v2.pdf"));
    let second = wait(
        &engine().start(request(&url, dir.path(), 2), None, vec![]),
        30,
    )
    .await
    .unwrap();
    assert_eq!(second.path, dir.path().join("résumé v2 (1).pdf"));
    assert_eq!(sha256_file(&second.path), expected_sha256(24, 1000));
    // Overwrite and Fail policies.
    let mut req = request(&url, dir.path(), 2);
    req.destination.conflict = ConflictPolicy::Overwrite;
    assert_eq!(
        wait(&engine().start(req, None, vec![]), 30)
            .await
            .unwrap()
            .path,
        first.path
    );
    let mut req = request(&url, dir.path(), 2);
    req.destination.conflict = ConflictPolicy::Fail;
    assert!(matches!(
        wait(&engine().start(req, None, vec![]), 30)
            .await
            .unwrap_err(),
        EngineError::FileExists { .. }
    ));
    // MIME-derived extension and explicit names.
    let u2 = srv.url("/file/getfile?size=10&type=application/zip");
    assert_eq!(
        wait(
            &engine().start(request(&u2, dir.path(), 1), None, vec![]),
            30
        )
        .await
        .unwrap()
        .path,
        dir.path().join("getfile.zip")
    );
    let mut req = request(&u2, dir.path(), 1);
    req.destination.file_name = Some("my:name?.zip".into());
    assert_eq!(
        wait(&engine().start(req, None, vec![]), 30)
            .await
            .unwrap()
            .path,
        dir.path().join("my_name_.zip")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn not_found_is_fatal_and_fast() {
    let srv = default_server().await;
    let dir = tempfile::tempdir().unwrap();
    let t = Instant::now();
    let h = engine().start(
        request(&srv.url("/status/404"), dir.path(), 8),
        None,
        vec![],
    );
    assert_eq!(
        wait(&h, 30).await.unwrap_err(),
        EngineError::Http { status: 404 }
    );
    assert!(t.elapsed() < Duration::from_secs(3));
    assert_eq!(h.state(), DownloadState::Failed);
    assert!(
        std::fs::read_dir(dir.path()).unwrap().next().is_none(),
        "no file created"
    );
    let h = engine().start(
        request(&srv.url("/status/410"), dir.path(), 8),
        None,
        vec![],
    );
    assert_eq!(
        wait(&h, 30).await.unwrap_err(),
        EngineError::Http { status: 410 }
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn chunked_response_without_length() {
    let srv = default_server().await;
    let dir = tempfile::tempdir().unwrap();
    let size = 3 * MIB + 333;
    let h = engine().start(
        request(
            &srv.url(&format!("/file/ch.bin?size={size}&seed=25&chunked=1")),
            dir.path(),
            8,
        ),
        None,
        vec![],
    );
    let done = wait(&h, 60).await.unwrap();
    assert_eq!(done.size, size);
    assert_eq!(sha256_file(&done.path), expected_sha256(25, size));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn empty_file_post_and_headers() {
    let srv = default_server().await;
    let dir = tempfile::tempdir().unwrap();
    let done = wait(
        &engine().start(
            request(&srv.url("/file/empty.txt?size=0"), dir.path(), 4),
            None,
            vec![],
        ),
        30,
    )
    .await
    .unwrap();
    assert_eq!(done.size, 0);
    assert!(done.path.exists());

    let size = 2 * MIB;
    let mut req = request(
        &srv.url(&format!("/file/post.bin?size={size}&seed=26")),
        dir.path(),
        8,
    );
    req.method = HttpMethod::Post;
    req.body = Some("a=1&b=2".into());
    req.cookies = Some("sid=abc".into());
    req.referer = Some("https://example.com/page".into());
    req.user_agent = Some("PrismTest/1".into());
    req.headers = vec![("X-Custom".into(), "1".into())];
    let done = wait(&engine().start(req, None, vec![]), 30).await.unwrap();
    assert_eq!(sha256_file(&done.path), expected_sha256(26, size));
    let stats = srv.stats();
    let posts: Vec<_> = stats
        .requests
        .iter()
        .filter(|r| r.method == "POST")
        .collect();
    assert_eq!(posts.len(), 1, "POST downloads use a single connection");
    assert_eq!(posts[0].cookie.as_deref(), Some("sid=abc"));
    assert_eq!(
        posts[0].referer.as_deref(),
        Some("https://example.com/page")
    );
    assert_eq!(posts[0].user_agent.as_deref(), Some("PrismTest/1"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn set_connections_and_cancel() {
    let srv = default_server().await;
    let dir = tempfile::tempdir().unwrap();
    let size = 32 * MIB;
    let mut req = request(
        &srv.url(&format!("/file/sc.bin?size={size}&seed=27&throttle=1M")),
        dir.path(),
        2,
    );
    // Surplus workers retire between requests; at 1 MiB/s a default (≥ 4 MiB) request would
    // keep all 8 connections busy long enough to finish the file before they are lowered.
    req.max_request_size = Some(512 * 1024);
    let h = engine().start(req, None, vec![]);
    wait_for_progress(&h, 256 * 1024).await;
    h.set_connections(8);
    let snap = wait_until(&h, "connections raised to 6+", |s| {
        s.active_connections >= 6
    })
    .await;
    assert_eq!(snap.target_connections, 8);
    h.set_connections(2);
    wait_until(&h, "connections lowered to 3-", |s| {
        s.active_connections <= 3
    })
    .await;
    assert!(
        !h.is_finished(),
        "finished before the connections were lowered"
    );
    let part = h.snapshot().path.unwrap().with_extension("bin.prismpart");
    assert!(part.exists());
    h.cancel(true);
    assert_eq!(wait(&h, 10).await.unwrap_err(), EngineError::Cancelled);
    assert!(!part.exists(), "part file deleted on cancel");
    assert_eq!(h.state(), DownloadState::Cancelled);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn probe_reports_metadata() {
    let srv = default_server().await;
    let dir = tempfile::tempdir().unwrap();
    let info = engine()
        .probe(&request(
            &srv.url("/file/pr.bin?size=12345&type=application/pdf"),
            dir.path(),
            1,
        ))
        .await
        .unwrap();
    assert_eq!(info.size, Some(12345));
    assert!(info.resumable && info.accept_ranges);
    assert_eq!(info.file_name, "pr.bin");
    assert_eq!(info.mime.as_deref(), Some("application/pdf"));
    assert!(info.etag.is_some() && info.last_modified.is_some());
    assert!(std::fs::read_dir(dir.path()).unwrap().next().is_none());
    let _ = versioned_seed(1, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn engine_config_is_live_updatable() {
    let srv = default_server().await;
    let dir = tempfile::tempdir().unwrap();
    let eng = engine();
    let mut cfg = (*eng.config()).clone();
    cfg.user_agent = "Updated/2".into();
    cfg.default_connections = 3;
    eng.update_config(cfg);
    assert_eq!(eng.config().user_agent, "Updated/2");
    wait(
        &eng.start(
            request(&srv.url("/file/u.bin?size=100"), dir.path(), 0),
            None,
            vec![],
        ),
        30,
    )
    .await
    .unwrap();
    assert!(
        srv.stats()
            .requests
            .iter()
            .all(|r| r.user_agent.as_deref() == Some("Updated/2"))
    );
}

/// Cloudflare's bot check (#14, softpedia.com): it fails at once with `BrowserCheck` (no retries,
/// nothing written), since only the browser can pass it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn browser_check_fails_at_once_without_a_file() {
    init_tracing();
    let srv = default_server().await;
    let dir = tempfile::tempdir().unwrap();
    let t = Instant::now();
    let h = engine().start(request(&srv.url("/challenge"), dir.path(), 8), None, vec![]);
    assert_eq!(wait(&h, 30).await.unwrap_err(), EngineError::BrowserCheck);
    assert!(t.elapsed() < Duration::from_secs(3));
    assert!(
        std::fs::read_dir(dir.path()).unwrap().next().is_none(),
        "no file created"
    );
    let probe = engine()
        .probe(&request(&srv.url("/challenge"), dir.path(), 8))
        .await;
    assert_eq!(probe.unwrap_err(), EngineError::BrowserCheck);
}

/// A small web page where a file (`setup.exe`) was expected fails with `WebPage` instead of being
/// saved as `setup.exe`; without that expectation, and for big files with a wrong `text/html`
/// type, nothing changes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn web_page_instead_of_the_file_is_an_error() {
    init_tracing();
    let srv = default_server().await;
    let dir = tempfile::tempdir().unwrap();
    let page = srv.url("/file/setup.exe?size=11389&seed=3&type=text/html");

    let mut req = request(&page, dir.path(), 8);
    req.expect_file = true;
    let h = engine().start(req, None, vec![]);
    assert_eq!(wait(&h, 30).await.unwrap_err(), EngineError::WebPage);
    assert!(!dir.path().join("setup.exe").exists());

    // Same answer, but nothing said it must be a file: downloaded as before.
    let done = wait(
        &engine().start(request(&page, dir.path(), 8), None, vec![]),
        30,
    )
    .await
    .unwrap();
    assert_eq!(sha256_file(&done.path), expected_sha256(3, 11389));
    std::fs::remove_file(&done.path).unwrap();

    // A big file sent as text/html is still the file.
    let size = 3 * MIB;
    let mut req = request(
        &srv.url(&format!("/file/big.iso?size={size}&seed=4&type=text/html")),
        dir.path(),
        8,
    );
    req.expect_file = true;
    let done = wait(&engine().start(req, None, vec![]), 60).await.unwrap();
    assert_eq!(sha256_file(&done.path), expected_sha256(4, size));
}

/// Parts of a file read with range requests: the first read learns the size, a transfer cut off
/// on the way continues where it stopped, a server without ranges is told apart, and a file
/// that changes between two reads is an error, not mixed bytes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn remote_file_reads_parts_and_continues_where_it_stopped() {
    init_tracing();
    let srv = default_server().await;
    let dir = tempfile::tempdir().unwrap();
    let open = |path: &str| {
        engine()
            .remote_file(&request(&srv.url(path), dir.path(), 1))
            .unwrap()
    };
    let size = 4 * MIB;
    // Throttled, so the client has read most of a response when the server drops it (a reset
    // throws away whatever the client hasn't read yet).
    let mut file = open(&format!(
        "/file/r.bin?size={size}&seed=21&drop_after=300K&throttle=4M"
    ));
    assert_eq!(file.size(), None);
    let tail = file.read(size - 1000, 1000).await.unwrap();
    assert_eq!(tail, expected_bytes(21, size - 1000..size));
    assert_eq!(file.size(), Some(size));
    // 1 MiB from a server that drops every response after 300 KiB.
    let part = file.new_reader().read(1000, MIB).await.unwrap();
    assert_eq!(part, expected_bytes(21, 1000..1000 + MIB));
    assert!(srv.stats().requests_to("/file/r.bin") >= 5);

    let mut whole = open("/file/w.bin?size=100000&ranges=0");
    assert_eq!(
        whole.read(0, 10).await.unwrap_err(),
        EngineError::RangeNotSupported
    );

    let mut changing = open("/file/v.bin?size=200000");
    changing.read(0, 10).await.unwrap();
    srv.set_version("v.bin", 1);
    assert_eq!(
        changing.read(10, 10).await.unwrap_err(),
        EngineError::ValidatorMismatch
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cross_origin_redirect_strips_cookie_and_auth() {
    init_tracing();
    let origin = default_server().await;
    let cdn = default_server().await;
    let dir = tempfile::tempdir().unwrap();
    let size = 2 * MIB;
    let target = cdn.url(&format!("/file/cdn.bin?size={size}&seed=31"));
    let enc: String = url::form_urlencoded::byte_serialize(target.as_bytes()).collect();
    let mut req = request(
        &origin.url(&format!("/redirect/1?code=302&to={enc}")),
        dir.path(),
        4,
    );
    req.cookies = Some("sid=secret".into());
    req.auth = Some(Credentials {
        username: "u".into(),
        password: "p".into(),
        scheme: AuthScheme::Basic,
    });
    let done = wait(&engine().start(req, None, vec![]), 60).await.unwrap();
    assert_eq!(sha256_file(&done.path), expected_sha256(31, size));

    let cdn_stats = cdn.stats();
    assert!(!cdn_stats.requests.is_empty());
    for r in &cdn_stats.requests {
        assert_eq!(r.cookie, None, "cross-origin redirect leaked Cookie: {r:?}");
        assert!(
            !r.authorization,
            "cross-origin redirect leaked Authorization: {r:?}"
        );
    }
}

/// A finished download carries the Mark of the Web, with the URL it finally came from after the
/// redirect and the page that linked it, so Windows checks it like a browser download.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn finished_download_carries_the_mark_of_the_web() {
    let origin = default_server().await;
    let cdn = default_server().await;
    let dir = tempfile::tempdir().unwrap();
    let size = 256 * 1024;
    let target = cdn.url(&format!("/file/setup.exe?size={size}&seed=41"));
    let enc: String = url::form_urlencoded::byte_serialize(target.as_bytes()).collect();
    let mut req = request(
        &origin.url(&format!("/redirect/1?code=302&to={enc}")),
        dir.path(),
        2,
    );
    req.referer = Some("https://example.com/downloads".into());
    let done = wait(&engine().start(req, None, vec![]), 60).await.unwrap();
    assert_eq!(sha256_file(&done.path), expected_sha256(41, size));

    let mut stream = done.path.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    let mark = std::fs::read_to_string(&stream).expect("Zone.Identifier stream");
    assert_eq!(
        mark,
        format!(
            "[ZoneTransfer]\r\nZoneId=3\r\nReferrerUrl=https://example.com/downloads\r\nHostUrl={target}\r\n"
        )
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn request_size_falls_back_after_a_reset() {
    init_tracing();
    let srv = default_server().await;
    let dir = tempfile::tempdir().unwrap();
    // Every response is cut after 6 MiB: a request sized past that is reset mid-way.
    let size = 40 * MIB;
    let h = engine().start(
        request(
            &srv.url(&format!("/file/d.bin?size={size}&seed=7&drop_after=6M")),
            dir.path(),
            1,
        ),
        None,
        vec![],
    );
    let done = wait(&h, 60).await.unwrap();
    assert_eq!(
        std::fs::read(&done.path).unwrap(),
        expected_bytes(7, 0..size)
    );
    let lens: Vec<u64> = srv
        .stats()
        .requests
        .iter()
        .filter_map(|r| r.range.as_deref())
        .filter(|r| *r != "bytes=0-0")
        .map(|v| {
            let (a, b) = v.trim_start_matches("bytes=").split_once('-').unwrap();
            let b: u64 = if b.is_empty() {
                size - 1
            } else {
                b.parse().unwrap()
            };
            b + 1 - a.parse::<u64>().unwrap()
        })
        .collect();
    // After each request that was reset, the next one starts over from the minimum.
    let resets: Vec<_> = lens.windows(2).filter(|w| w[0] > 6 * MIB).collect();
    assert!(!resets.is_empty(), "{lens:?}");
    assert!(resets.iter().all(|w| w[1] <= 4 * MIB), "{lens:?}");
}

/// A server that hangs up on anything that calls itself Chrome (#402): the download goes on under
/// Prism's own name, for every request.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_server_that_hangs_up_on_a_browser_name_is_asked_as_prism() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    init_tracing();
    let size = 3 * MIB;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let refused = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = refused.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = listener.accept().await else {
                return;
            };
            let count = count.clone();
            tokio::spawn(async move {
                loop {
                    let mut head = Vec::new();
                    while !head.ends_with(b"\r\n\r\n") {
                        let mut b = [0u8; 1];
                        if s.read_exact(&mut b).await.is_err() {
                            return;
                        }
                        head.push(b[0]);
                    }
                    let head = String::from_utf8_lossy(&head).to_ascii_lowercase();
                    if head.contains("chrome/") {
                        count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        return;
                    }
                    assert!(head.contains("user-agent: prism/"), "{head}");
                    let range = head
                        .lines()
                        .find_map(|l| l.strip_prefix("range: bytes="))
                        .and_then(|r| r.split_once('-'))
                        .map(|(a, b)| {
                            (
                                a.parse::<u64>().unwrap(),
                                b.trim().parse::<u64>().map_or(size, |b| (b + 1).min(size)),
                            )
                        });
                    let (a, b) = range.unwrap_or((0, size));
                    let status = match range {
                        Some(_) => format!(
                            "206 Partial Content\r\nContent-Range: bytes {a}-{}/{size}",
                            b - 1
                        ),
                        None => "200 OK".to_string(),
                    };
                    let reply = format!(
                        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nETag: \"x\"\r\nAccept-Ranges: bytes\r\n\r\n",
                        b - a
                    );
                    if s.write_all(reply.as_bytes()).await.is_err()
                        || s.write_all(&expected_bytes(5, a..b)).await.is_err()
                    {
                        return;
                    }
                }
            });
        }
    });
    let dir = tempfile::tempdir().unwrap();
    let mut req = request(&format!("http://{addr}/font.zip"), dir.path(), 4);
    req.user_agent =
        Some("Mozilla/5.0 (X11) AppleWebKit/537.36 Chrome/141.0.0.0 Safari/537.36".into());
    let h = engine().start(req, None, vec![]);
    let done = wait(&h, 30).await.unwrap();
    assert_eq!(
        std::fs::read(&done.path).unwrap(),
        expected_bytes(5, 0..size)
    );
    assert_eq!(refused.load(std::sync::atomic::Ordering::SeqCst), 1);
}

/// #392, #433: another program (a cleaner, an antivirus) deleted the unfinished file while it
/// downloaded, and at 100% everything was lost: "The system cannot find the file specified".
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_download_survives_its_part_file_being_deleted() {
    let srv = default_server().await;
    let dir = tempfile::tempdir().unwrap();
    let size = 12 * MIB + 7;
    let url = srv.url(&format!("/file/big.iso?size={size}&seed=31&throttle=2M"));
    let h = engine().start(request(&url, dir.path(), 4), None, vec![]);
    wait_for_progress(&h, MIB).await;
    let part = h.part_path().unwrap();
    std::fs::remove_file(&part).unwrap();
    assert!(!h.is_finished() && !part.exists());
    let done = wait(&h, 60).await.unwrap();
    assert_eq!(done.path, dir.path().join("big.iso"));
    assert_eq!(sha256_file(&done.path), expected_sha256(31, size));
    let left = std::fs::read_dir(dir.path()).unwrap().count();
    assert_eq!(left, 1, "only the finished file");
}

/// A cancelled download deletes its part file late, once its connections stopped. The same file
/// started again meanwhile has the same name: it keeps its part file (#433).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cancelled_download_leaves_the_next_ones_file_alone() {
    let srv = default_server().await;
    let dir = tempfile::tempdir().unwrap();
    let size = 8 * MIB;
    let url = srv.url(&format!("/file/again.iso?size={size}&seed=32&throttle=2M"));
    let engine = engine();
    for _ in 0..3 {
        let old = engine.start(request(&url, dir.path(), 16), None, vec![]);
        wait_for_progress(&old, MIB / 2).await;
        // What deleting it from the list does.
        let part = old.part_path().unwrap();
        old.cancel(true);
        prism_engine::remove_part_file(&part).unwrap();
        let new = engine.start(request(&url, dir.path(), 16), None, vec![]);
        let done = wait(&new, 60).await.unwrap();
        assert_eq!(wait(&old, 10).await.unwrap_err(), EngineError::Cancelled);
        assert_eq!(done.path, dir.path().join("again.iso"));
        assert_eq!(sha256_file(&done.path), expected_sha256(32, size));
        std::fs::remove_file(&done.path).unwrap();
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}

/// A paused download whose part file is gone must not continue in the file of another download
/// that has the same name by now.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_resume_never_shares_another_downloads_part_file() {
    let srv = default_server().await;
    let dir = tempfile::tempdir().unwrap();
    let size = 8 * MIB;
    let url = srv.url(&format!("/file/twin.iso?size={size}&seed=33&throttle=1M"));
    let engine = engine();
    let first = engine.start(request(&url, dir.path(), 2), None, vec![]);
    wait_for_progress(&first, MIB / 2).await;
    let state = first.pause().await.unwrap();
    prism_engine::remove_part_file(&state.part_path).unwrap();
    let second = engine.start(request(&url, dir.path(), 4), None, vec![]);
    wait_for_progress(&second, MIB / 2).await;
    assert_eq!(second.part_path().unwrap(), state.part_path);
    let first = engine.start(request(&url, dir.path(), 4), Some(state), vec![]);
    let (a, b) = (
        wait(&first, 60).await.unwrap(),
        wait(&second, 60).await.unwrap(),
    );
    assert_ne!(a.path, b.path);
    for done in [a, b] {
        assert_eq!(sha256_file(&done.path), expected_sha256(33, size));
    }
}

/// A server that tells the second connection, or everyone, to come back in
/// 500 billion years.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_server_that_asks_to_wait_forever_does_not_stop_a_download() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    const SIZE: u64 = 3 << 20;
    let body: Arc<Vec<u8>> = Arc::new((0..SIZE).map(|i| (i % 251) as u8).collect());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let closed = Arc::new(AtomicBool::new(false));
    let refused = Arc::new(AtomicUsize::new(0));
    let (data, nobody, count) = (body.clone(), closed.clone(), refused.clone());
    tokio::spawn(async move {
        let mut n = 0;
        while let Ok((mut s, _)) = listener.accept().await {
            n += 1;
            let (data, nobody, count) = (data.clone(), nobody.clone(), count.clone());
            tokio::spawn(async move {
                let mut head = Vec::new();
                let mut b = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") {
                    if s.read_exact(&mut b).await.is_err() {
                        return;
                    }
                    head.push(b[0]);
                }
                if nobody.load(Ordering::SeqCst) || n == 2 {
                    count.fetch_add(1, Ordering::SeqCst);
                    let no = format!(
                        "HTTP/1.1 429 No\r\nRetry-After: {}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        u64::MAX
                    );
                    let _ = s.write_all(no.as_bytes()).await;
                    return;
                }
                let head = String::from_utf8_lossy(&head).to_ascii_lowercase();
                let (from, to) = head
                    .lines()
                    .find_map(|l| l.strip_prefix("range: bytes="))
                    .and_then(|r| r.trim().split_once('-'))
                    .map(|(a, b)| (a.parse().unwrap(), b.parse().unwrap_or(SIZE - 1)))
                    .unwrap_or((0, SIZE - 1));
                let to: u64 = to.min(SIZE - 1);
                let head = format!(
                    "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {from}-{to}/{SIZE}\r\nContent-Length: {}\r\nETag: \"v1\"\r\nConnection: close\r\n\r\n",
                    to - from + 1
                );
                let _ = s.write_all(head.as_bytes()).await;
                for part in data[from as usize..=to as usize].chunks(64 << 10) {
                    if s.write_all(part).await.is_err() {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            });
        }
    });
    let dir = tempfile::tempdir().unwrap();
    let engine = engine();
    let start = |name: &str| {
        let url = format!("http://{addr}/{name}");
        engine.start(request(&url, dir.path(), 4), None, vec![])
    };
    // A connection that is refused while it is the only one comes back after a minute.
    let done = wait(&start("a.bin"), 150).await.unwrap();
    assert_eq!(sha256_file(&done.path), sha256(&body));
    assert!(refused.load(Ordering::SeqCst) > 0);

    // Nobody gets in: the first request waits, but not longer than a few minutes.
    closed.store(true, Ordering::SeqCst);
    let h = start("b.bin");
    let events = collect_events(&h);
    let wait_for = || {
        events.lock().unwrap().iter().find_map(|e| match e {
            DownloadEvent::Retrying { delay, .. } => Some(*delay),
            _ => None,
        })
    };
    let begun = Instant::now();
    while wait_for().is_none() {
        assert!(begun.elapsed() < Duration::from_secs(20));
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(wait_for(), Some(Duration::from_secs(300)));
    h.cancel(true);
    assert!(wait(&h, 10).await.is_err());
}

/// #463: a file host that cuts every connection after a while and answers the next request with
/// a made-up code (HTTP 468). Resume went on every time, so the download goes on by itself.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_made_up_status_in_the_middle_is_asked_again() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    const SIZE: u64 = 3 << 20;
    const CUT: u64 = 512 << 10;
    let body: Arc<Vec<u8>> = Arc::new((0..SIZE).map(|i| (i % 251) as u8).collect());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let refused = Arc::new(AtomicUsize::new(0));
    let (data, count) = (body.clone(), refused.clone());
    let server = tokio::spawn(async move {
        let mut n = 0usize;
        while let Ok((mut s, _)) = listener.accept().await {
            n += 1;
            let mut head = Vec::new();
            let mut b = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") {
                if s.read_exact(&mut b).await.is_err() {
                    break;
                }
                head.push(b[0]);
            }
            let head = String::from_utf8_lossy(&head).to_ascii_lowercase();
            if n.is_multiple_of(2) {
                count.fetch_add(1, Ordering::Relaxed);
                let _ = s
                    .write_all(
                        b"HTTP/1.1 468 Whatever\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    )
                    .await;
                continue;
            }
            let (from, to) = head
                .lines()
                .find_map(|l| l.strip_prefix("range: bytes="))
                .and_then(|r| r.trim().split_once('-'))
                .map(|(a, b)| (a.parse().unwrap(), b.parse().unwrap_or(SIZE - 1)))
                .unwrap_or((0, SIZE - 1));
            let to: u64 = to.min(SIZE - 1);
            let head = format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {from}-{to}/{SIZE}\r\nContent-Length: {}\r\nETag: \"v1\"\r\nConnection: close\r\n\r\n",
                to - from + 1
            );
            let _ = s.write_all(head.as_bytes()).await;
            let end = (to + 1).min(from + CUT);
            let _ = s.write_all(&data[from as usize..end as usize]).await;
        }
    });
    let dir = tempfile::tempdir().unwrap();
    let h = engine().start(
        request(&format!("http://{addr}/big.bin"), dir.path(), 1),
        None,
        vec![],
    );
    let done = wait(&h, 60).await.unwrap();
    server.abort();
    assert_eq!(std::fs::read(&done.path).unwrap(), *body);
    assert!(refused.load(Ordering::Relaxed) >= 2);
}

/// #463: the made-up code comes from the address the link redirected to, and that address never
/// works again; the link itself redirects to a new one. The download asks the link again, as
/// Resume does.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_made_up_status_sends_the_download_back_to_its_own_link() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    const SIZE: u64 = 3 << 20;
    const CUT: u64 = 1 << 20;
    let body: Arc<Vec<u8>> = Arc::new((0..SIZE).map(|i| (i % 251) as u8).collect());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let tickets = Arc::new(AtomicUsize::new(0));
    let refused = Arc::new(AtomicUsize::new(0));
    let (data, given, count) = (body.clone(), tickets.clone(), refused.clone());
    let server = tokio::spawn(async move {
        // Every address works for one request.
        let mut used = std::collections::HashSet::new();
        while let Ok((mut s, _)) = listener.accept().await {
            let mut head = Vec::new();
            let mut b = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") && s.read_exact(&mut b).await.is_ok() {
                head.push(b[0]);
            }
            let head = String::from_utf8_lossy(&head).to_ascii_lowercase();
            let path = head.split(' ').nth(1).unwrap_or_default().to_string();
            if path == "/link" {
                let n = given.fetch_add(1, Ordering::Relaxed);
                let answer = format!(
                    "HTTP/1.1 302 Found\r\nLocation: http://{addr}/ticket{n}/big.bin\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                let _ = s.write_all(answer.as_bytes()).await;
                continue;
            }
            if !used.insert(path) {
                count.fetch_add(1, Ordering::Relaxed);
                let _ = s
                    .write_all(
                        b"HTTP/1.1 468 Whatever\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    )
                    .await;
                continue;
            }
            let (from, to) = head
                .lines()
                .find_map(|l| l.strip_prefix("range: bytes="))
                .and_then(|r| r.trim().split_once('-'))
                .map(|(a, b)| (a.parse().unwrap(), b.parse().unwrap_or(SIZE - 1)))
                .unwrap_or((0, SIZE - 1));
            let to: u64 = to.min(SIZE - 1);
            let head = format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {from}-{to}/{SIZE}\r\nContent-Length: {}\r\nETag: \"v1\"\r\nConnection: close\r\n\r\n",
                to - from + 1
            );
            let _ = s.write_all(head.as_bytes()).await;
            let end = (to + 1).min(from + CUT);
            let _ = s.write_all(&data[from as usize..end as usize]).await;
        }
    });
    let dir = tempfile::tempdir().unwrap();
    let h = engine().start(
        request(&format!("http://{addr}/link"), dir.path(), 1),
        None,
        vec![],
    );
    let done = wait(&h, 60).await.unwrap();
    server.abort();
    assert_eq!(std::fs::read(&done.path).unwrap(), *body);
    assert!(refused.load(Ordering::Relaxed) >= 1);
    assert!(tickets.load(Ordering::Relaxed) >= 2);
}

/// Settings for a server that says nothing: waits of 0.4 s, given up after 1 s.
fn impatient() -> prism_engine::Engine {
    prism_engine::Engine::new(prism_engine::EngineConfig {
        read_timeout: Duration::from_millis(400),
        answer_limit: Duration::from_secs(1),
        max_retries: 6,
        ..Default::default()
    })
}

/// Takes connections; answers each request with `answer` after `wait` (`None`: never). Returns
/// its port and how many connections came.
async fn slow_server(
    wait: Option<Duration>,
    greets: bool,
) -> (u16, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let seen = count.clone();
    tokio::spawn(async move {
        loop {
            let (mut s, _) = listener.accept().await.unwrap();
            seen.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            tokio::spawn(async move {
                if greets {
                    s.write_all(b"220 hello\r\n").await.unwrap();
                }
                let mut buf = [0u8; 4096];
                while let Ok(n) = s.read(&mut buf).await {
                    if n == 0 {
                        break;
                    }
                    let Some(wait) = wait else { continue };
                    tokio::time::sleep(wait).await;
                    let answer = b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello";
                    let _ = s.write_all(answer).await;
                }
            });
        }
    });
    (port, count)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_never_answers_ends_a_new_download_in_time() {
    let (http, asked) = slow_server(None, false).await;
    let (ftp, _) = slow_server(None, false).await;
    let (ftp_greets, _) = slow_server(None, true).await;
    for url in [
        format!("http://127.0.0.1:{http}/a.zip"),
        format!("ftp://127.0.0.1:{ftp}/a.zip"),
        format!("ftp://127.0.0.1:{ftp_greets}/a.zip"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let started = Instant::now();
        let h = impatient().start(request(&url, dir.path(), 4), None, vec![]);
        let error = wait(&h, 30).await.unwrap_err();
        let took = started.elapsed();
        assert_eq!(error, EngineError::Timeout, "{url}");
        // 0.4 s, a short wait, 0.8 s: asked twice, not seven times.
        assert!(
            took >= Duration::from_secs(1) && took < Duration::from_secs(8),
            "{took:?}"
        );
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
    assert!((2..=3).contains(&asked.load(std::sync::atomic::Ordering::Relaxed)));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_answers_late_is_waited_for() {
    // Longer than the usual wait, less than the second one (with room for a busy computer).
    let (port, _) = slow_server(Some(Duration::from_millis(1200)), false).await;
    let engine = prism_engine::Engine::new(prism_engine::EngineConfig {
        read_timeout: Duration::from_secs(1),
        answer_limit: Duration::from_secs(20),
        max_retries: 6,
        ..Default::default()
    });
    let dir = tempfile::tempdir().unwrap();
    let url = format!("http://127.0.0.1:{port}/a.txt");
    let h = engine.start(request(&url, dir.path(), 4), None, vec![]);
    let done = wait(&h, 30).await.unwrap();
    assert_eq!(std::fs::read(done.path).unwrap(), b"hello");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_resumed_download_does_not_give_up_on_a_silent_server_that_soon() {
    let srv = default_server().await;
    let dir = tempfile::tempdir().unwrap();
    let url = srv.url(&format!("/file/a.bin?size={}&seed=3&throttle=2M", 16 * MIB));
    let h = engine().start(request(&url, dir.path(), 2), None, vec![]);
    wait_for_progress(&h, MIB).await;
    let mut state = h.pause().await.expect("state");
    let had = state.downloaded();
    let part = state.part_path.clone();
    assert!(had >= MIB);

    let (port, asked) = slow_server(None, false).await;
    state.url = Url::parse(&format!("http://127.0.0.1:{port}/a.bin")).unwrap();
    state.final_url = None;
    let h = impatient().start(request(&url, dir.path(), 2), Some(state), vec![]);
    // Three times the limit of a new one, and longer when the computer is busy.
    tokio::time::sleep(Duration::from_secs(3)).await;
    let until = Instant::now() + Duration::from_secs(30);
    while asked.load(std::sync::atomic::Ordering::Relaxed) < 3 {
        assert!(Instant::now() < until, "it gave up");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // It was still trying, and what is downloaded stays (the caller keeps the state it gave).
    let _ = h.pause().await;
    assert_eq!(wait(&h, 5).await.unwrap_err(), EngineError::Paused);
    assert!(part.metadata().unwrap().len() >= had);
}

/// A download that begins with the answer to an earlier question is the same file: with ranges,
/// without them, and when the server gave up on that answer meanwhile.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_download_begins_with_the_answer_it_already_has() {
    let srv = default_server().await;
    let size = 12 * MIB + 7;
    for (name, more) in [
        ("ranges", ""),
        ("plain", "&ranges=0"),
        ("chunked", "&ranges=0&chunked=1"),
        ("cut", "&drop_after=900000"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        srv.reset_stats();
        let engine = engine();
        let url = srv.url(&format!("/file/{name}.bin?size={size}&seed=21{more}"));
        let req = request(&url, dir.path(), 8);
        let (info, answer) = engine.open(&req).await.unwrap();
        assert_eq!(info.file_name, format!("{name}.bin"));
        assert_eq!(srv.stats().requests.len(), 1);
        // The list, the folder and a question about the size take a moment.
        tokio::time::sleep(Duration::from_millis(300)).await;
        let h = engine.start_opened(req, None, vec![], answer);
        let done = wait(&h, 60).await.unwrap();
        assert_eq!(done.size, size, "{name}");
        assert_eq!(sha256_file(&done.path), expected_sha256(21, size), "{name}");
        let first = |r: &&prism_testserver::RequestLog| {
            r.range.as_deref().is_none_or(|r| r.starts_with("bytes=0-"))
        };
        let asked = srv.stats().requests.iter().filter(first).count();
        assert_eq!(asked, 1, "{name}: the beginning is asked for once");
    }
}

/// A link that lives for a minute is asked once, also when the first answer is kept (#199).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_kept_answer_of_a_short_lived_link_is_the_whole_file() {
    let srv = default_server().await;
    let dir = tempfile::tempdir().unwrap();
    let size = 4 * MIB;
    let path = "/expiring/itch.zip";
    let mut req = request(
        &srv.url(&format!(
            "{path}?size={size}&seed=21&throttle=2M&ttl_ms=100&X-Amz-Expires=60&X-Amz-Signature=ab"
        )),
        dir.path(),
        8,
    );
    req.max_request_size = Some(512 * 1024);
    let engine = engine();
    let (info, answer) = engine.open(&req).await.unwrap();
    assert_eq!(info.size, Some(size));
    let h = engine.start_opened(req, None, vec![], answer);
    let done = wait(&h, 60).await.unwrap();
    assert_eq!(sha256_file(&done.path), expected_sha256(21, size));
    assert_eq!(srv.stats().requests_to(path), 1);
}

#[tokio::test]
async fn forbidden_range_falls_back_to_full_get() {
    let srv = default_server().await;
    let dir = tempfile::tempdir().unwrap();
    let req = request(
        &srv.url("/full-only/a.bin?size=65536&seed=11"),
        dir.path(),
        8,
    );
    let engine = engine();
    assert!(!engine.probe(&req).await.unwrap().resumable);
    let h = engine.start(req, None, vec![]);
    let done = wait(&h, 15).await.unwrap();
    assert_eq!(sha256_file(&done.path), expected_sha256(11, 65536));
    let requests = srv.stats().requests;
    assert_eq!(requests.len(), 4);
    for pair in requests.as_chunks::<2>().0 {
        assert!(pair[0].range.is_some());
        assert!(pair[1].range.is_none());
    }
}

#[tokio::test]
async fn forbidden_full_get_still_fails() {
    let srv = default_server().await;
    let dir = tempfile::tempdir().unwrap();
    let req = request(&srv.url("/status/403"), dir.path(), 8);
    assert!(matches!(
        engine().probe(&req).await,
        Err(EngineError::Http { status: 403 })
    ));
    // In parts, whole, and both again asking the way Chrome does.
    assert_eq!(srv.stats().requests.len(), 4);
}

/// #575: a server that refuses `Accept-Encoding: identity` and nothing else.
#[tokio::test]
async fn a_server_that_wants_a_browsers_encoding_gets_it() {
    let srv = default_server().await;
    let dir = tempfile::tempdir().unwrap();
    let req = request(
        &srv.url("/browser-encoding/a.bin?size=2000000&seed=12"),
        dir.path(),
        8,
    );
    let engine = engine();
    assert!(engine.probe(&req).await.unwrap().resumable);
    let h = engine.start(req, None, vec![]);
    let done = wait(&h, 15).await.unwrap();
    assert_eq!(sha256_file(&done.path), expected_sha256(12, 2_000_000));
}
