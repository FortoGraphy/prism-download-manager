//! A device that moves to another network, and downloads another downloader finishes.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use common::*;
use prism_engine::{
    DownloadEvent, Engine, EngineConfig, EngineError, MediaRequest, ProxyConfig, Url,
};
use prism_testserver::{HlsFixture, ServerConfig, expected_bytes, expected_sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// A way to the server that dies like a Wi-Fi out of reach: connections made before
/// [`Relay::switch`] stay open and carry nothing more, new ones work.
struct Relay {
    addr: std::net::SocketAddr,
    network: Arc<AtomicU64>,
    connections: Arc<AtomicU64>,
}

impl Relay {
    async fn start(to: &str) -> Self {
        let to = Url::parse(to).unwrap();
        let to = format!("{}:{}", to.host_str().unwrap(), to.port().unwrap());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let relay = Relay {
            addr: listener.local_addr().unwrap(),
            network: Arc::default(),
            connections: Arc::default(),
        };
        let (network, connections) = (relay.network.clone(), relay.connections.clone());
        tokio::spawn(async move {
            while let Ok((client, _)) = listener.accept().await {
                connections.fetch_add(1, Ordering::SeqCst);
                let server = TcpStream::connect(&to).await.unwrap();
                let born = network.load(Ordering::SeqCst);
                let (cr, cw) = client.into_split();
                let (sr, sw) = server.into_split();
                for (mut from, mut into) in [(cr, sw), (sr, cw)] {
                    let network = network.clone();
                    tokio::spawn(async move {
                        let mut buf = vec![0u8; 16 << 10];
                        while let Ok(n @ 1..) = from.read(&mut buf).await {
                            while network.load(Ordering::SeqCst) != born {
                                tokio::time::sleep(Duration::from_secs(3600)).await;
                            }
                            if into.write_all(&buf[..n]).await.is_err() {
                                return;
                            }
                        }
                    });
                }
            }
        });
        relay
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }

    fn switch(&self) {
        self.network.fetch_add(1, Ordering::SeqCst);
    }
}

/// Dead connections are noticed only after a long time.
fn patient_engine() -> Engine {
    Engine::new(EngineConfig {
        read_timeout: Duration::from_secs(120),
        ..EngineConfig::default()
    })
}

fn retried(events: &std::sync::Mutex<Vec<DownloadEvent>>) -> bool {
    let events = events.lock().unwrap();
    events
        .iter()
        .any(|e| matches!(e, DownloadEvent::Retrying { .. }))
}

/// Of an `http://` address the proxy itself answers, and its 407 was taken for the site's 401: the
/// user was asked for a password of the site.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_proxy_that_wants_a_password_is_not_the_site() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut c, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = vec![0u8; 16 << 10];
                while let Ok(1..) = c.read(&mut buf).await {
                    let no = "HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: Basic realm=\"x\"\r\nContent-Length: 0\r\n\r\n";
                    if c.write_all(no.as_bytes()).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    let engine = Engine::new(EngineConfig {
        default_proxy: ProxyConfig::Http {
            url: format!("http://{addr}"),
            username: Some("me".into()),
            password: Some("wrong".into()),
        },
        ..EngineConfig::default()
    });
    let dir = tempfile::tempdir().unwrap();
    let ask = || request("http://files.test/a.bin", dir.path(), 4);
    let refused = EngineError::Http { status: 407 };
    assert_eq!(engine.probe(&ask()).await.unwrap_err(), refused);
    let h = engine.start(ask(), None, vec![]);
    assert_eq!(h.wait().await.unwrap_err(), refused);
    assert!(refused.user_message().starts_with("Your proxy"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_new_network_reconnects_at_once() {
    let srv = default_server().await;
    let relay = Relay::start(&srv.url("/")).await;
    let engine = patient_engine();
    let dir = tempfile::tempdir().unwrap();
    let size = 24 * MIB;
    let h = engine.start(
        request(
            &relay.url(&format!("/file/a.bin?size={size}&seed=5&throttle=1M")),
            dir.path(),
            6,
        ),
        None,
        vec![],
    );
    let events = collect_events(&h);
    wait_for_progress(&h, 3 * MIB).await;
    relay.switch();
    // Nothing comes any more.
    tokio::time::sleep(Duration::from_millis(700)).await;
    let stuck = h.snapshot().downloaded;
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(h.snapshot().downloaded, stuck);
    engine.network_changed();
    let t = Instant::now();
    wait_until(&h, "data over the new network", |s| {
        s.downloaded > stuck + MIB
    })
    .await;
    assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
    let done = wait(&h, 60).await.unwrap();
    assert_eq!(sha256_file(&done.path), expected_sha256(5, size));
    assert!(!retried(&events), "it isn't a failure");
    // From where each connection was, not from the start.
    assert!(done.transferred < size + MIB, "{}", done.transferred);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_new_network_while_the_first_request_waits() {
    let srv = default_server().await;
    let relay = Relay::start(&srv.url("/")).await;
    let engine = patient_engine();
    let dir = tempfile::tempdir().unwrap();
    let h = engine.start(
        request(
            &relay.url("/file/a.bin?size=300000&seed=6&ttfb_ms=400"),
            dir.path(),
            4,
        ),
        None,
        vec![],
    );
    while relay.connections.load(Ordering::SeqCst) == 0 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    relay.switch();
    tokio::time::sleep(Duration::from_millis(100)).await;
    engine.network_changed();
    let done = wait(&h, 10).await.unwrap();
    assert_eq!(sha256_file(&done.path), expected_sha256(6, 300_000));
}

/// A server without ranges would start over from zero, and a link for one request would refuse
/// another, so their connection is left alone: after a change between two networks both usually
/// work for a while.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_download_that_cannot_ask_again_keeps_its_connection() {
    for how in ["ranges=0", "X-Amz-Expires=60"] {
        let srv = default_server().await;
        let engine = patient_engine();
        let dir = tempfile::tempdir().unwrap();
        let size = 4 * MIB;
        let h = engine.start(
            request(
                &srv.url(&format!("/file/a.bin?size={size}&seed=7&throttle=3M&{how}")),
                dir.path(),
                4,
            ),
            None,
            vec![],
        );
        wait_for_progress(&h, MIB).await;
        engine.network_changed();
        let done = wait(&h, 30).await.unwrap();
        assert_eq!(sha256_file(&done.path), expected_sha256(7, size));
        assert_eq!(done.transferred, size);
        assert_eq!(srv.stats().requests.len(), 1, "{how}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stream_goes_on_over_the_new_network() {
    let fixture = HlsFixture::synthetic(1, 30, 300_000, 3);
    let srv = server(ServerConfig {
        hls: Some(fixture.clone()),
        ..Default::default()
    })
    .await;
    let relay = Relay::start(&srv.url("/")).await;
    let engine = patient_engine();
    engine.global_limiter().set_rate(3 << 20);
    let dir = tempfile::tempdir().unwrap();
    let mut req = MediaRequest::new(
        Url::parse(&relay.url("/hls/master.m3u8")).unwrap(),
        dir.path(),
    );
    req.remux = false;
    req.connections = 4;
    let h = engine.start_media(req, None, vec![]);
    let events = collect_events(&h);
    wait_for_progress(&h, 2_000_000).await;
    relay.switch();
    tokio::time::sleep(Duration::from_millis(500)).await;
    engine.network_changed();
    let done = wait(&h, 30).await.unwrap();
    let bytes = fixture.expected_variant_bytes(0);
    assert_eq!(sha256_file(&done.path), sha256(&bytes));
    assert!(!retried(&events));
    // Segments given up halfway aren't counted twice.
    assert_eq!(h.snapshot().downloaded, bytes.len() as u64);
}

/// What the system's downloader brings, taken over range by range, then finished by the engine.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn another_downloader_brings_the_rest() {
    let srv = default_server().await;
    let engine = engine();
    let dir = tempfile::tempdir().unwrap();
    let size = 20 * MIB + 321;
    let req = request(
        &srv.url(&format!("/file/a.bin?size={size}&seed=8&throttle=2M")),
        dir.path(),
        6,
    );
    let h = engine.start(req.clone(), None, vec![]);
    wait_for_progress(&h, 4 * MIB).await;
    let mut state = h.pause().await.unwrap();
    let direct = engine.direct_request(&req, &state).unwrap();
    assert_eq!(direct.url, req.url);
    let ranges = state.missing_ranges(4);
    assert!((1..=4).contains(&ranges.len()), "{ranges:?}");
    let had = state.downloaded();

    let file = dir.path().join("system.tmp");
    let bytes = expected_bytes(8, 0..size);
    for (i, r) in ranges.iter().enumerate() {
        // The last one arrives only in part.
        let len = (r.end - r.start) / if i + 1 == ranges.len() { 2 } else { 1 };
        let part = &bytes[r.start as usize..(r.start + len) as usize];
        std::fs::write(&file, part).unwrap();
        state.apply_file(r.clone(), r.start, &file).unwrap();
    }
    assert!(state.downloaded() > had);
    let missing = size - state.downloaded();
    let before = srv.stats().requests.len();
    let h = engine.start(req, Some(state), vec![]);
    let done = wait(&h, 60).await.unwrap();
    assert_eq!(sha256_file(&done.path), expected_sha256(8, size));
    assert_eq!(done.transferred, missing);
    assert!(srv.stats().requests.len() > before);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_download_that_does_not_fit_says_so_before_it_starts() {
    let srv = default_server().await;
    let engine = engine();
    let dir = tempfile::tempdir().unwrap();
    let huge = 1u64 << 52;
    for ranges in [true, false] {
        let h = engine.start(
            request(
                &srv.url(&format!(
                    "/file/a.bin?size={huge}&seed=8&ranges={}",
                    u8::from(ranges)
                )),
                dir.path(),
                4,
            ),
            None,
            vec![],
        );
        let e = wait(&h, 20).await.unwrap_err();
        let EngineError::NoSpace { needed, available } = e else {
            panic!("{e:?}")
        };
        assert!(needed == huge && available < huge);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
    // On a phone what runs already counts, and some space stays free. Sizes well above what
    // other programs write to the disk meanwhile; little of them is downloaded.
    let free = fs4::available_space(dir.path()).unwrap();
    engine.update_config(EngineConfig {
        disk_reserve: Some(free.saturating_sub(1536 * MIB)),
        ..EngineConfig::default()
    });
    let start = |name: &str, size: u64| {
        engine.start(
            request(
                &srv.url(&format!("/file/{name}?size={size}&seed=8&throttle=1M")),
                dir.path(),
                1,
            ),
            None,
            vec![],
        )
    };
    let first = start("b.bin", 1024 * MIB);
    wait_for_progress(&first, 100_000).await;
    let second = start("c.bin", 1024 * MIB);
    assert!(matches!(
        wait(&second, 20).await,
        Err(EngineError::NoSpace { .. })
    ));
    first.cancel(true);
    let _ = wait(&first, 20).await;
    wait(&start("d.bin", 1000), 20).await.unwrap();
}
