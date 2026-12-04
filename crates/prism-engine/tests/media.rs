//! HLS and DASH integration tests. Synthetic fixtures verify byte-exact output (no remux);
//! real streams generated with ffmpeg verify the remux path (skipped when ffmpeg is missing).

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use bytes::Bytes;
use common::*;
use prism_engine::{
    Attempt, DownloadState, EngineError, MediaKind, MediaRequest, ResumeKind, ResumeState,
    TryReport, Url, VariantProbeRequest, VariantSelection, try_manifest,
};
use prism_testserver::{DashFixture, DashRepresentation, HlsFixture, HlsVariant, ServerConfig};

fn media_request(url: &str, dir: &Path, remux: bool) -> MediaRequest {
    let mut r = MediaRequest::new(Url::parse(url).unwrap(), dir);
    r.remux = remux;
    r.connections = 4;
    r
}

fn ffmpeg_available() -> bool {
    Command::new("ffmpeg")
        .arg("-version")
        .output()
        .is_ok_and(|o| o.status.success())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hls_plain_variant_selection() {
    let fixture = HlsFixture::synthetic(3, 12, 64 * 1024 + 17, 1);
    let srv = server(ServerConfig {
        hls: Some(fixture.clone()),
        ..Default::default()
    })
    .await;
    for (sel, expected_variant) in [
        (VariantSelection::Best, 2),
        (VariantSelection::MaxHeight(400), 0),
        (VariantSelection::Index(1), 1),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut req = media_request(&srv.url("/hls/master.m3u8"), dir.path(), false);
        req.variant = sel;
        let h = engine().start_media(req, None, vec![]);
        let done = wait(&h, 60).await.unwrap();
        assert_eq!(done.path, dir.path().join("master.ts"));
        assert!(done.warning.is_some());
        assert_eq!(
            sha256_file(&done.path),
            sha256(&fixture.expected_variant_bytes(expected_variant)),
            "{sel:?}"
        );
        // The work directory is cleaned up.
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hls_aes128_byte_ranges_and_audio_rendition() {
    for (explicit_iv, byte_ranges) in [(None, false), (Some([9u8; 16]), true)] {
        let mut fixture = HlsFixture::synthetic(2, 10, 50_000, 2);
        fixture.key = Some(*b"0123456789abcdef");
        fixture.explicit_iv = explicit_iv;
        fixture.byte_ranges = byte_ranges;
        fixture.media_sequence = 5;
        fixture.audio = Some(
            (0..10)
                .map(|i| Bytes::from(vec![i as u8; 3000 + i]))
                .collect(),
        );
        let srv = server(ServerConfig {
            hls: Some(fixture.clone()),
            ..Default::default()
        })
        .await;
        let dir = tempfile::tempdir().unwrap();
        let h = engine().start_media(
            media_request(&srv.url("/hls/master.m3u8"), dir.path(), false),
            None,
            vec![],
        );
        let done = wait(&h, 60).await.unwrap();
        assert_eq!(
            sha256_file(&done.path),
            sha256(&fixture.expected_variant_bytes(1)),
            "iv {explicit_iv:?}"
        );
        assert_eq!(done.extra_files.len(), 1);
        assert_eq!(done.extra_files[0], dir.path().join("master.audio.aac"));
        assert_eq!(
            std::fs::read(&done.extra_files[0]).unwrap(),
            fixture.expected_audio_bytes()
        );
        // The key is fetched once, not per segment.
        assert_eq!(srv.stats().requests_to("/hls/key.bin"), 1);
    }
}

/// GHSA-p4jr-mgjh-7vfr: the stream's cookies and `Authorization` header go to every playlist,
/// key and segment on the stream's own server, and to none on a server its manifest points to.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hls_credentials_stay_with_the_streams_site() {
    let mut fixture = HlsFixture::synthetic(2, 6, 20_000, 3);
    fixture.key = Some(*b"0123456789abcdef");
    fixture.audio = Some((0..6).map(|i| Bytes::from(vec![i as u8; 2000])).collect());
    let with_credentials = |url: &str, dir: &Path| {
        let mut req = media_request(url, dir, false);
        req.cookies = Some("sid=secret".into());
        req.headers = vec![("Authorization".into(), "Bearer tok".into())];
        req
    };

    // Everything on the stream's own server: all of it carries both, as before.
    let own = server(ServerConfig {
        hls: Some(fixture.clone()),
        ..Default::default()
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let h = engine().start_media(
        with_credentials(&own.url("/hls/master.m3u8"), dir.path()),
        None,
        vec![],
    );
    let done = wait(&h, 60).await.unwrap();
    assert_eq!(
        sha256_file(&done.path),
        sha256(&fixture.expected_variant_bytes(1))
    );
    let requests = own.stats().requests;
    assert!(requests.iter().any(|r| r.uri == "/hls/key.bin"));
    for r in &requests {
        assert_eq!(r.cookie.as_deref(), Some("sid=secret"), "{}", r.uri);
        assert!(r.authorization, "{}", r.uri);
    }

    // The master playlist on one server sends the player to another (`localhost` is not
    // `127.0.0.1`): the stream still downloads, without the first server's credentials there.
    let other = server(ServerConfig {
        hls: Some(fixture.clone()),
        ..Default::default()
    })
    .await;
    let site = server(ServerConfig::default()).await;
    let master = format!(
        "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1000\nhttp://localhost:{}/hls/v0/media.m3u8\n",
        other.addr().port()
    );
    site.put_blob("master.m3u8", master, "application/vnd.apple.mpegurl");
    let dir = tempfile::tempdir().unwrap();
    let h = engine().start_media(
        with_credentials(&site.url("/blob/master.m3u8"), dir.path()),
        None,
        vec![],
    );
    let done = wait(&h, 60).await.unwrap();
    assert_eq!(
        sha256_file(&done.path),
        sha256(&fixture.expected_variant_bytes(0))
    );
    let first = site.stats().requests;
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].cookie.as_deref(), Some("sid=secret"));
    assert!(first[0].authorization);
    let elsewhere = other.stats().requests;
    assert!(elsewhere.iter().any(|r| r.uri == "/hls/key.bin"));
    for r in &elsewhere {
        assert_eq!(r.cookie, None, "{}", r.uri);
        assert!(!r.authorization, "{}", r.uri);
    }
}

/// Issue #80: with `EXT-X-KEY` before `EXT-X-MAP` the fMP4 init section is encrypted too.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hls_aes128_encrypted_init_section() {
    for (explicit_iv, byte_ranges, encrypt_init) in [
        (None, false, true),
        (Some([9u8; 16]), false, true),
        (None, true, true),
        // MAP before KEY: the init section is served plain and must be left alone.
        (None, false, false),
    ] {
        let mut fixture = HlsFixture::synthetic(1, 8, 20_000, 80);
        // Starts like a real init section; 733 bytes is not a multiple of the block size.
        let mut init = b"\0\0\0\x1cftypiso5\0\0\x02\0iso5iso6mp41".to_vec();
        init.resize(733, 0x5a);
        fixture.variants[0].init = Some(Bytes::from(init));
        fixture.key = Some(*b"fedcba9876543210");
        fixture.explicit_iv = explicit_iv;
        fixture.byte_ranges = byte_ranges;
        fixture.media_sequence = 3;
        fixture.encrypt_init = encrypt_init;
        let srv = server(ServerConfig {
            hls: Some(fixture.clone()),
            ..Default::default()
        })
        .await;
        let dir = tempfile::tempdir().unwrap();
        let h = engine().start_media(
            media_request(&srv.url("/hls/master.m3u8"), dir.path(), false),
            None,
            vec![],
        );
        let done = wait(&h, 60).await.unwrap();
        let case = format!("iv {explicit_iv:?} ranges {byte_ranges} encrypted {encrypt_init}");
        let got = std::fs::read(&done.path).unwrap();
        assert!(got.starts_with(b"\0\0\0\x1cftyp"), "{case}");
        assert!(got == fixture.expected_variant_bytes(0), "{case}");
        // The init section reuses the cached key.
        assert_eq!(srv.stats().requests_to("/hls/key.bin"), 1, "{case}");
        assert_eq!(srv.stats().requests_to("/hls/v0/init.mp4"), 1, "{case}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hls_pause_and_resume_skips_completed_segments() {
    let fixture = HlsFixture::synthetic(1, 30, 64 * 1024, 3);
    let srv = server(ServerConfig {
        hls: Some(fixture.clone()),
        ..Default::default()
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let mut req = media_request(&srv.url("/hls/master.m3u8"), dir.path(), false);
    req.speed_limit = 512 * 1024;
    let h = engine().start_media(req.clone(), None, vec![]);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let state = h.pause().await.expect("state");
    assert_eq!(h.state(), DownloadState::Paused);
    assert_eq!(state.kind, ResumeKind::Media);
    let media = state.media.clone().unwrap();
    assert!(
        !media.completed.is_empty() && media.completed.len() < 30,
        "{} completed",
        media.completed.len()
    );
    let state = ResumeState::from_json(&state.to_json()).unwrap();
    srv.reset_stats();
    req.speed_limit = 0;
    let done = wait(&engine().start_media(req, Some(state.clone()), vec![]), 60)
        .await
        .unwrap();
    assert_eq!(
        sha256_file(&done.path),
        sha256(&fixture.expected_variant_bytes(0))
    );
    let refetched = srv
        .stats()
        .requests
        .iter()
        .filter(|r| r.uri.contains("/seg"))
        .count();
    assert_eq!(
        refetched,
        30 - media.completed.len(),
        "completed segments must not be downloaded again"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dash_synthetic_template_and_timeline() {
    for timeline in [false, true] {
        let mut fixture = DashFixture::synthetic(2, 8, 40_000, 4);
        fixture.timeline = timeline;
        let srv = server(ServerConfig {
            dash: Some(fixture.clone()),
            ..Default::default()
        })
        .await;
        let dir = tempfile::tempdir().unwrap();
        let mut req = media_request(&srv.url("/dash/manifest.mpd"), dir.path(), false);
        req.kind = MediaKind::Auto;
        let done = wait(&engine().start_media(req, None, vec![]), 60)
            .await
            .unwrap();
        assert_eq!(done.path, dir.path().join("manifest.mp4"));
        assert_eq!(
            sha256_file(&done.path),
            sha256(&DashFixture::expected_bytes(&fixture.video[1])),
            "timeline {timeline}"
        );
        assert_eq!(done.extra_files.len(), 1);
        assert_eq!(
            std::fs::read(&done.extra_files[0]).unwrap(),
            DashFixture::expected_bytes(&fixture.audio[0])
        );
    }
}

/// A browser's User-Agent: what a stream sniffed in one comes with.
const BROWSER: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/141.0.0.0 Safari/537.36";

/// The `User-Agent`s of the requests the server saw, in order.
fn user_agents(srv: &prism_testserver::TestServer) -> Vec<Option<String>> {
    srv.stats()
        .requests
        .into_iter()
        .map(|r| r.user_agent)
        .collect()
}

/// The CDN refuses the browser's User-Agent the stream comes with (Cloudflare's rules in front
/// of video CDNs: a browser's name over Prism's connections): the master playlist is asked again
/// as Prism, and every playlist, key and segment after — the quality list of the page menu too.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hls_stream_with_a_refused_user_agent() {
    let own = format!("Prism/{}", env!("CARGO_PKG_VERSION"));
    let mut fixture = HlsFixture::synthetic(2, 8, 30_000, 3);
    fixture.key = Some(*b"0123456789abcdef");
    let srv = server(ServerConfig {
        hls: Some(fixture.clone()),
        refuse_user_agent: Some("Mozilla/".into()),
        ..Default::default()
    })
    .await;
    let url = srv.url("/hls/master.m3u8");
    let dir = tempfile::tempdir().unwrap();
    let mut req = media_request(&url, dir.path(), false);
    req.user_agent = Some(BROWSER.into());
    let done = wait(&engine().start_media(req, None, vec![]), 60)
        .await
        .unwrap();
    assert_eq!(
        sha256_file(&done.path),
        sha256(&fixture.expected_variant_bytes(1))
    );

    let probe = prism_engine::VariantProbeRequest {
        url: Url::parse(&url).unwrap(),
        kind: MediaKind::Auto,
        headers: Vec::new(),
        cookies: None,
        referer: None,
        user_agent: Some(BROWSER.into()),
        proxy: None,
    };
    let cfg = prism_engine::EngineConfig::default();
    let variants = prism_engine::list_variants(&cfg, &probe).await.unwrap();
    assert_eq!(variants.len(), fixture.variants.len());
    assert_eq!(variants[1].height, Some(720));

    // Under the browser's name, the master playlist of the download and of the quality list,
    // once each; everything else as Prism.
    let requests = srv.stats().requests;
    let refused: Vec<&str> = requests
        .iter()
        .filter(|r| r.user_agent.as_deref() == Some(BROWSER))
        .map(|r| r.uri.as_str())
        .collect();
    assert_eq!(refused, vec!["/hls/master.m3u8", "/hls/master.m3u8"]);
    assert!(
        requests
            .iter()
            .filter(|r| r.user_agent.as_deref() != Some(BROWSER))
            .all(|r| r.user_agent.as_deref() == Some(own.as_str())),
        "{requests:?}"
    );
    assert!(requests.iter().any(|r| r.uri == "/hls/key.bin"));
}

/// A resumed stream is asked for by a new run, which starts with the name given: refused under
/// it once more, then as Prism.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hls_stream_with_a_refused_user_agent_resumes() {
    let own = format!("Prism/{}", env!("CARGO_PKG_VERSION"));
    let fixture = HlsFixture::synthetic(1, 40, 64 * 1024, 5);
    let srv = server(ServerConfig {
        hls: Some(fixture.clone()),
        refuse_user_agent: Some("Mozilla/".into()),
        ..Default::default()
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let mut req = media_request(&srv.url("/hls/master.m3u8"), dir.path(), false);
    req.user_agent = Some(BROWSER.into());
    req.speed_limit = 256 * 1024;
    let h = engine().start_media(req.clone(), None, vec![]);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let state = h.pause().await.expect("state");
    assert_eq!(h.state(), DownloadState::Paused);
    let media = state.media.clone().unwrap();
    assert!(!media.completed.is_empty() && media.completed.len() < 40);
    let state = ResumeState::from_json(&state.to_json()).unwrap();
    req.speed_limit = 0;
    let done = wait(&engine().start_media(req, Some(state), vec![]), 60)
        .await
        .unwrap();
    assert_eq!(
        sha256_file(&done.path),
        sha256(&fixture.expected_variant_bytes(0))
    );
    let uas = user_agents(&srv);
    let requests = srv.stats().requests;
    let refused: Vec<&str> = requests
        .iter()
        .filter(|r| r.user_agent.as_deref() == Some(BROWSER))
        .map(|r| r.uri.as_str())
        .collect();
    assert_eq!(
        refused,
        vec!["/hls/master.m3u8", "/hls/master.m3u8"],
        "{uas:?}"
    );
    assert!(
        uas.iter()
            .all(|ua| { ua.as_deref() == Some(BROWSER) || ua.as_deref() == Some(own.as_str()) })
    );
}

/// The same for a DASH stream.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dash_stream_with_a_refused_user_agent() {
    let own = format!("Prism/{}", env!("CARGO_PKG_VERSION"));
    let fixture = DashFixture::synthetic(2, 8, 40_000, 4);
    let srv = server(ServerConfig {
        dash: Some(fixture.clone()),
        refuse_user_agent: Some("Mozilla/".into()),
        ..Default::default()
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let mut req = media_request(&srv.url("/dash/manifest.mpd"), dir.path(), false);
    req.kind = MediaKind::Auto;
    req.user_agent = Some(BROWSER.into());
    let done = wait(&engine().start_media(req, None, vec![]), 60)
        .await
        .unwrap();
    assert_eq!(done.path, dir.path().join("manifest.mp4"));
    assert_eq!(
        sha256_file(&done.path),
        sha256(&DashFixture::expected_bytes(&fixture.video[1]))
    );
    assert_eq!(done.extra_files.len(), 1);
    assert_eq!(
        std::fs::read(&done.extra_files[0]).unwrap(),
        DashFixture::expected_bytes(&fixture.audio[0])
    );
    let uas = user_agents(&srv);
    assert_eq!(
        uas.iter()
            .filter(|ua| ua.as_deref() == Some(BROWSER))
            .count(),
        1,
        "the manifest, once"
    );
    assert!(
        uas[1..]
            .iter()
            .all(|ua| ua.as_deref() == Some(own.as_str()))
    );
}

fn attempt(user_agent: &str, status: u16) -> Attempt {
    Attempt {
        user_agent: user_agent.into(),
        status,
    }
}

/// What the "test" of the Download File window sends for a stream.
fn probe(url: &str, user_agent: &str, referer: Option<&str>) -> VariantProbeRequest {
    VariantProbeRequest {
        url: Url::parse(url).unwrap(),
        kind: MediaKind::Auto,
        headers: Vec::new(),
        cookies: None,
        referer: referer.map(str::to_string),
        user_agent: Some(user_agent.into()),
        proxy: None,
    }
}

/// [`try_manifest`] goes as far as a download would start — the manifest, the playlist it
/// picks, the first segment's key and one byte of that segment — and puts each request on
/// record with its User-Agent and status.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn trying_a_manifest_goes_as_far_as_the_first_segment() {
    let own = format!("Prism/{}", env!("CARGO_PKG_VERSION"));
    let cfg = prism_engine::EngineConfig::default();
    let mut fixture = HlsFixture::synthetic(2, 8, 30_000, 3);
    fixture.key = Some(*b"0123456789abcdef");
    let protect = || ServerConfig {
        require_headers: vec![("referer".into(), "https://example.com/".into())],
        ..Default::default()
    };

    // The browser's name refused: the master is asked for twice, the rest as Prism.
    let srv = server(ServerConfig {
        hls: Some(fixture.clone()),
        refuse_user_agent: Some("Mozilla/".into()),
        ..Default::default()
    })
    .await;
    let r: TryReport<_> =
        try_manifest(&cfg, &probe(&srv.url("/hls/master.m3u8"), BROWSER, None)).await;
    let m = r.result.unwrap();
    assert_eq!(m.kind, MediaKind::Hls);
    assert_eq!(m.variants.len(), 2);
    assert_eq!(m.variants[1].height, Some(720));
    assert_eq!(
        r.attempts,
        vec![
            attempt(BROWSER, 403),
            attempt(&own, 200),
            attempt(&own, 200),
            attempt(&own, 200),
            attempt(&own, 206)
        ]
    );
    // One byte of the first segment, not the segment.
    let segments = srv.stats().requests;
    assert!(
        segments
            .iter()
            .filter(|r| r.uri.contains("/seg"))
            .all(|r| r.range.as_deref() == Some("bytes=0-0")),
        "{segments:?}"
    );

    // Hotlink protection on everything: without the page's address nothing is taken …
    let srv = server(ServerConfig {
        hls: Some(fixture.clone()),
        ..protect()
    })
    .await;
    let r = try_manifest(&cfg, &probe(&srv.url("/hls/master.m3u8"), BROWSER, None)).await;
    assert_eq!(r.result.unwrap_err(), EngineError::Http { status: 403 });
    assert_eq!(r.attempts, vec![attempt(BROWSER, 403), attempt(&own, 403)]);
    // … with it, everything at once.
    let r = try_manifest(
        &cfg,
        &probe(
            &srv.url("/hls/master.m3u8"),
            BROWSER,
            Some("https://example.com/watch"),
        ),
    )
    .await;
    assert_eq!(r.result.unwrap().variants.len(), 2);
    assert_eq!(
        r.attempts,
        vec![
            attempt(BROWSER, 200),
            attempt(BROWSER, 200),
            attempt(BROWSER, 200),
            attempt(BROWSER, 206)
        ]
    );

    // The manifest is free and the segments are not: found where a look at the manifest alone
    // would say the stream is fine.
    let segments = server(ServerConfig {
        hls: Some(fixture.clone()),
        ..protect()
    })
    .await;
    let site = server(ServerConfig::default()).await;
    let master = format!(
        "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1000\nhttp://localhost:{}/hls/v0/media.m3u8\n",
        segments.addr().port()
    );
    site.put_blob("master.m3u8", master, "application/vnd.apple.mpegurl");
    let r = try_manifest(&cfg, &probe(&site.url("/blob/master.m3u8"), BROWSER, None)).await;
    assert_eq!(r.result.unwrap_err(), EngineError::Http { status: 403 });
    assert_eq!(
        r.attempts,
        vec![
            attempt(BROWSER, 200),
            attempt(BROWSER, 403),
            attempt(&own, 403)
        ]
    );
    let r = try_manifest(
        &cfg,
        &probe(
            &site.url("/blob/master.m3u8"),
            BROWSER,
            Some("https://example.com/watch"),
        ),
    )
    .await;
    assert_eq!(r.result.unwrap().variants.len(), 1);

    // DASH the same way.
    let fixture = DashFixture::synthetic(2, 8, 40_000, 4);
    let srv = server(ServerConfig {
        dash: Some(fixture),
        refuse_user_agent: Some("Mozilla/".into()),
        ..Default::default()
    })
    .await;
    let r = try_manifest(&cfg, &probe(&srv.url("/dash/manifest.mpd"), BROWSER, None)).await;
    let m = r.result.unwrap();
    assert_eq!(m.kind, MediaKind::Dash);
    assert_eq!(m.variants.len(), 2);
    assert_eq!(
        r.attempts,
        vec![
            attempt(BROWSER, 403),
            attempt(&own, 200),
            attempt(&own, 206)
        ]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unsupported_streams_and_cancel() {
    let srv = default_server().await;
    let dir = tempfile::tempdir().unwrap();
    let h = engine().start_media(
        media_request(&srv.url("/file/x.bin?size=100"), dir.path(), false),
        None,
        vec![],
    );
    assert!(matches!(
        wait(&h, 30).await.unwrap_err(),
        EngineError::Unsupported { .. }
    ));
    let h = engine().start_media(
        media_request(&srv.url("/status/404"), dir.path(), false),
        None,
        vec![],
    );
    assert_eq!(
        wait(&h, 30).await.unwrap_err(),
        EngineError::Http { status: 404 }
    );

    let fixture = HlsFixture::synthetic(1, 20, 64 * 1024, 5);
    let srv = server(ServerConfig {
        hls: Some(fixture),
        ..Default::default()
    })
    .await;
    let mut req = media_request(&srv.url("/hls/master.m3u8"), dir.path(), false);
    req.speed_limit = 256 * 1024;
    let h = engine().start_media(req, None, vec![]);
    tokio::time::sleep(Duration::from_millis(600)).await;
    let work = h.snapshot().path.unwrap().with_extension("ts.prismpart.d");
    assert!(work.is_dir(), "{}", work.display());
    h.cancel(true);
    assert_eq!(wait(&h, 10).await.unwrap_err(), EngineError::Cancelled);
    assert!(!work.exists());
}

/// Runs ffmpeg with the given arguments in `dir`.
fn ffmpeg(dir: &Path, args: &[&str]) {
    let out = Command::new("ffmpeg")
        .current_dir(dir)
        .args(["-hide_banner", "-loglevel", "error", "-y"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "ffmpeg failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn ffprobe_streams(path: &Path) -> Vec<String> {
    let out = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=codec_type",
            "-of",
            "csv=p=0",
        ])
        .arg(path)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| l.split(',').next().unwrap_or("").trim().to_string())
        .filter(|l| !l.is_empty())
        .collect()
}

fn sorted_files(dir: &Path, prefix: &str) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.file_name().unwrap().to_string_lossy().starts_with(prefix))
        .collect();
    v.sort_by_key(|p| {
        let n: String = p
            .file_stem()
            .unwrap()
            .to_string_lossy()
            .chars()
            .filter(|c| c.is_ascii_digit())
            .collect();
        n.parse::<u64>().unwrap_or(0)
    });
    v
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hls_real_stream_encrypted_remux_with_ffmpeg() {
    if !ffmpeg_available() {
        eprintln!("SKIPPED: ffmpeg not found");
        return;
    }
    let src = tempfile::tempdir().unwrap();
    ffmpeg(
        src.path(),
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=6:size=320x240:rate=25",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=6",
            // mpeg2video is built into every ffmpeg (mpeg4 part 2 in TS lacks in-band dimensions).
            "-c:v",
            "mpeg2video",
            "-c:a",
            "aac",
            "-f",
            "hls",
            "-hls_time",
            "2",
            "-hls_list_size",
            "0",
            "-hls_segment_filename",
            "seg%d.ts",
            "index.m3u8",
        ],
    );
    let segments: Vec<Bytes> = sorted_files(src.path(), "seg")
        .iter()
        .map(|p| Bytes::from(std::fs::read(p).unwrap()))
        .collect();
    assert!(segments.len() >= 3);
    let fixture = HlsFixture {
        variants: vec![HlsVariant {
            bandwidth: 500_000,
            resolution: Some((320, 240)),
            segments,
            init: None,
        }],
        audio: None,
        segment_duration: 2.0,
        media_sequence: 0,
        key: Some([42u8; 16]),
        explicit_iv: None,
        byte_ranges: false,
        encrypt_init: false,
    };
    let srv = server(ServerConfig {
        hls: Some(fixture),
        ..Default::default()
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let h = engine().start_media(
        media_request(&srv.url("/hls/master.m3u8"), dir.path(), true),
        None,
        vec![],
    );
    let done = wait(&h, 120).await.unwrap();
    assert_eq!(done.path, dir.path().join("master.mp4"));
    assert!(done.warning.is_none());
    let streams = ffprobe_streams(&done.path);
    assert!(
        streams.contains(&"video".to_string()) && streams.contains(&"audio".to_string()),
        "{streams:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dash_real_stream_mux_with_ffmpeg() {
    if !ffmpeg_available() {
        eprintln!("SKIPPED: ffmpeg not found");
        return;
    }
    let src = tempfile::tempdir().unwrap();
    ffmpeg(
        src.path(),
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=6:size=320x240:rate=25",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=6",
            "-map",
            "0:v",
            "-map",
            "1:a",
            "-c:v",
            "mpeg4",
            "-c:a",
            "aac",
            "-f",
            "dash",
            "-seg_duration",
            "2",
            "-use_template",
            "1",
            "-use_timeline",
            "0",
            "-init_seg_name",
            "init-$RepresentationID$.m4s",
            "-media_seg_name",
            "chunk-$RepresentationID$-$Number%05d$.m4s",
            "out.mpd",
        ],
    );
    let rep = |id: &str, bandwidth: u64, height: Option<u32>| DashRepresentation {
        id: if id == "0" { "v0".into() } else { "a0".into() },
        bandwidth,
        width: height.map(|h| h * 4 / 3),
        height,
        init: Bytes::from(std::fs::read(src.path().join(format!("init-{id}.m4s"))).unwrap()),
        segments: sorted_files(src.path(), &format!("chunk-{id}-"))
            .iter()
            .map(|p| Bytes::from(std::fs::read(p).unwrap()))
            .collect(),
    };
    let video = rep("0", 500_000, Some(240));
    let audio = rep("1", 128_000, None);
    // Both representations must have the same number of segments for the fixture's manifest.
    let n = video.segments.len().min(audio.segments.len());
    let trim = |mut r: DashRepresentation| {
        r.segments.truncate(n);
        r
    };
    let fixture = DashFixture {
        video: vec![trim(video)],
        audio: vec![trim(audio)],
        segment_duration: 2,
        timeline: false,
    };
    let srv = server(ServerConfig {
        dash: Some(fixture),
        ..Default::default()
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let done = wait(
        &engine().start_media(
            media_request(&srv.url("/dash/manifest.mpd"), dir.path(), true),
            None,
            vec![],
        ),
        120,
    )
    .await
    .unwrap();
    assert!(done.warning.is_none());
    let streams = ffprobe_streams(&done.path);
    assert!(
        streams.contains(&"video".to_string()) && streams.contains(&"audio".to_string()),
        "{streams:?}"
    );
}
