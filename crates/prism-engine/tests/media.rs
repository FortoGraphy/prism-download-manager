//! HLS and DASH integration tests. Synthetic fixtures verify byte-exact output (no remux);
//! real streams generated with ffmpeg verify the remux path (skipped when ffmpeg is missing).

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use bytes::Bytes;
use common::*;
use prism_engine::toolhost::{ToolHost, ToolRun};
use prism_engine::{
    DownloadState, EngineError, MediaKind, MediaRequest, ResumeKind, ResumeState, Url,
    VariantSelection,
};
use prism_testserver::{DashFixture, DashRepresentation, HlsFixture, HlsVariant, ServerConfig};

fn media_request(url: &str, dir: &Path, remux: bool) -> MediaRequest {
    let mut r = MediaRequest::new(Url::parse(url).unwrap(), dir);
    r.remux = remux;
    r.connections = 4;
    r
}

/// A bug that a download meets ends it with an error: it isn't running forever, and nobody waits
/// for it in vain.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_download_that_panics_ends_with_an_error() {
    let mut fixture = HlsFixture::synthetic(1, 2, 1000, 1);
    fixture.audio = Some(vec![Bytes::from_static(b"a"), Bytes::from_static(b"b")]);
    let srv = server(ServerConfig {
        hls: Some(fixture),
        ..Default::default()
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let engine = prism_engine::Engine::new(prism_engine::EngineConfig {
        ffmpeg_path: Some(dir.path().join("no-ffmpeg-here")),
        ..Default::default()
    });
    let h = engine.start_media_with(
        media_request(&srv.url("/hls/master.m3u8"), dir.path(), true),
        None,
        vec![],
        Some(Box::pin(async { panic!("a bug") })),
    );
    let end = wait(&h, 20).await.unwrap_err();
    assert!(matches!(end, EngineError::Internal { .. }), "{end:?}");
    assert_eq!(h.state(), DownloadState::Failed);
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

/// A phone's full storage takes what doesn't fit and loses it without a word: no piece of a stream
/// written there counts, and with room again nothing of it is missing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stream_on_a_full_drive_is_not_finished() {
    let fixture = HlsFixture::synthetic(1, 12, 64 * 1024 + 17, 1);
    let srv = server(ServerConfig {
        hls: Some(fixture.clone()),
        ..Default::default()
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let req = media_request(&srv.url("/hls/master.m3u8"), dir.path(), false);
    prism_engine::pretend::full(dir.path(), true);
    let h = engine().start_media(req.clone(), None, vec![]);
    let end = wait(&h, 60).await.unwrap_err();
    assert!(matches!(end, EngineError::NoSpace { .. }), "{end:?}");
    assert!(!dir.path().join("master.ts").exists());
    let state = h.resume_state().unwrap();
    let claimed = &state.media.as_ref().unwrap().completed;
    assert!(claimed.is_empty(), "{claimed:?}");
    prism_engine::pretend::full(dir.path(), false);
    let h = engine().start_media(req, Some(state), vec![]);
    let done = wait(&h, 60).await.unwrap();
    assert_eq!(
        sha256_file(&done.path),
        sha256(&fixture.expected_variant_bytes(0))
    );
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

/// #447: the picture and the sound are two streams, and there was no ffmpeg yet: the video came
/// out silent, its sound in a file next to it. ffmpeg is fetched first now; and a stream whose
/// sound track turns out to be empty keeps whatever sound the video has.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hls_with_separate_sound_gets_an_ffmpeg() {
    if !ffmpeg_available() {
        eprintln!("SKIPPED: ffmpeg not found");
        return;
    }
    let src = tempfile::tempdir().unwrap();
    let picture = [
        "-f",
        "lavfi",
        "-i",
        "testsrc=duration=4:size=320x240:rate=25",
    ];
    let sound = ["-f", "lavfi", "-i", "sine=frequency=440:duration=4"];
    let cut = ["-f", "segment", "-segment_time", "2"];
    let run = |args: &[&[&str]]| ffmpeg(src.path(), &args.concat());
    run(&[&picture, &["-c:v", "mpeg2video"], &cut, &["v%d.ts"]]);
    run(&[&sound, &["-c:a", "aac"], &cut, &["a%d.aac"]]);
    run(&[
        &picture,
        &sound,
        &["-c:v", "mpeg2video", "-c:a", "aac"],
        &cut,
        &["both%d.ts"],
    ]);
    let read = |prefix: &str| -> Vec<Bytes> {
        sorted_files(src.path(), prefix)
            .iter()
            .map(|p| Bytes::from(std::fs::read(p).unwrap()))
            .collect()
    };
    // The sound track of the second stream holds only the picture.
    for (video, audio) in [(read("v"), read("a")), (read("both"), read("v"))] {
        let fixture = HlsFixture {
            variants: vec![HlsVariant {
                bandwidth: 500_000,
                resolution: Some((320, 240)),
                segments: video,
                init: None,
            }],
            audio: Some(audio),
            segment_duration: 2.0,
            media_sequence: 0,
            key: None,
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
        let no_ffmpeg = prism_engine::Engine::new(prism_engine::EngineConfig {
            ffmpeg_path: Some(dir.path().join("no-ffmpeg-here")),
            ..Default::default()
        });
        let h = no_ffmpeg.start_media_with(
            media_request(&srv.url("/hls/master.m3u8"), dir.path(), true),
            None,
            vec![],
            Some(Box::pin(async { Some("ffmpeg".into()) })),
        );
        let done = wait(&h, 60).await.unwrap();
        assert_eq!(done.path, dir.path().join("master.mp4"));
        assert!(done.warning.is_none() && done.extra_files.is_empty());
        let streams = ffprobe_streams(&done.path);
        assert!(streams.contains(&"video".to_string()), "{streams:?}");
        assert!(streams.contains(&"audio".to_string()), "{streams:?}");
    }
}

/// The app is killed after the finished video got its place and before the list knew: the next
/// start finds it there instead of making "name (1)".
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stream_finished_just_before_a_crash_is_not_made_twice() {
    let fixture = HlsFixture::synthetic(1, 8, 40_000, 9);
    let srv = server(ServerConfig {
        hls: Some(fixture.clone()),
        ..Default::default()
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let engine = engine();
    engine.global_limiter().set_rate(200_000);
    let req = media_request(&srv.url("/hls/master.m3u8"), dir.path(), false);
    let h = engine.start_media(req.clone(), None, vec![]);
    wait_for_progress(&h, 80_000).await;
    let state = h.pause().await.unwrap();
    let work_dir = state.media.as_ref().unwrap().work_dir.clone();
    engine.global_limiter().set_rate(0);
    let done = wait(
        &engine.start_media(req.clone(), Some(state.clone()), vec![]),
        30,
    )
    .await
    .unwrap();
    // As it was between the two steps.
    std::fs::create_dir_all(&work_dir).unwrap();
    let source = work_dir.join("track0.ts");
    let note = |size: u64| {
        let text = format!("{size}\n{}", source.display());
        std::fs::write(work_dir.join("placing"), text).unwrap();
    };
    note(done.size);
    let before = srv.stats().requests.len();
    let again = wait(
        &engine.start_media(req.clone(), Some(state.clone()), vec![]),
        30,
    )
    .await
    .unwrap();
    assert_eq!((&again.path, again.size), (&done.path, done.size));
    assert_eq!(srv.stats().requests.len(), before, "nothing was asked for");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    // Another file of that name isn't it.
    std::fs::create_dir_all(&work_dir).unwrap();
    note(done.size + 1);
    let other = wait(&engine.start_media(req, Some(state), vec![]), 30)
        .await
        .unwrap();
    assert_ne!(other.path, done.path);
}

/// An "ffmpeg" inside the app that writes the beginning of the file, then fails or goes on until
/// it is stopped.
#[derive(Default)]
struct HalfFfmpeg {
    fails: AtomicBool,
    merging: AtomicBool,
}

impl ToolHost for HalfFfmpeg {
    fn run(&self, run: ToolRun) -> i32 {
        let Some(out) = run.args.last().filter(|a| a.ends_with(".mp4")) else {
            return 0;
        };
        std::fs::write(out, b"half").unwrap();
        self.merging.store(true, Ordering::SeqCst);
        while !self.fails.load(Ordering::SeqCst) && !run.cancel.is_cancelled() {
            std::thread::sleep(Duration::from_millis(5));
        }
        1
    }
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// Merging that fails (a full disk) or is stopped leaves only the segments, where the download
/// can go on from: nothing next to the video, and no second copy of it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn merging_that_ends_early_leaves_only_the_segments() {
    let tool = Arc::new(HalfFfmpeg::default());
    prism_engine::toolhost::set_tool_host(tool.clone());
    let srv = server(ServerConfig {
        hls: Some(HlsFixture::synthetic(1, 6, 20_000, 4)),
        ..Default::default()
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let engine = prism_engine::Engine::new(prism_engine::EngineConfig {
        ffmpeg_path: Some(prism_engine::toolhost::in_app_path("ffmpeg")),
        ..Default::default()
    });
    let req = media_request(&srv.url("/hls/master.m3u8"), dir.path(), true);
    let h = engine.start_media(req.clone(), None, vec![]);
    let begun = std::time::Instant::now();
    while !tool.merging.load(Ordering::SeqCst) {
        assert!(begun.elapsed() < Duration::from_secs(30));
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let only_segments = || {
        assert_eq!(names(dir.path()), ["master.mp4.prismpart.d"]);
        let work = names(&dir.path().join("master.mp4.prismpart.d"));
        assert_eq!(work.len(), 6, "{work:?}");
        assert!(work.iter().all(|n| n.starts_with("seg")), "{work:?}");
    };
    let state = h.pause().await.unwrap();
    // The tool notices on a thread of its own.
    tokio::time::sleep(Duration::from_millis(200)).await;
    only_segments();

    tool.fails.store(true, Ordering::SeqCst);
    let asked = srv.stats().requests.len();
    let e = wait(&engine.start_media(req, Some(state), vec![]), 30).await;
    assert!(matches!(e, Err(EngineError::Remux { .. })), "{e:?}");
    only_segments();
    // Only the playlists again.
    assert!(srv.stats().requests.len() <= asked + 2);
}

/// On a phone a stream that won't fit says so once its size is about known, not when the disk is
/// full, and goes on from what it has when there is room.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stream_that_does_not_fit_on_a_phone_stops_early() {
    let fixture = HlsFixture::synthetic(1, 30, 300_000, 3);
    let srv = server(ServerConfig {
        hls: Some(fixture.clone()),
        ..Default::default()
    })
    .await;
    let dir = tempfile::tempdir().unwrap();
    let free = fs4::available_space(dir.path()).unwrap();
    let engine = prism_engine::Engine::new(prism_engine::EngineConfig {
        disk_reserve: Some(free + (1 << 30)),
        ..Default::default()
    });
    engine.global_limiter().set_rate(2_000_000);
    let req = media_request(&srv.url("/hls/master.m3u8"), dir.path(), false);
    let h = engine.start_media(req.clone(), None, vec![]);
    let e = wait(&h, 30).await.unwrap_err();
    assert!(matches!(e, EngineError::NoSpace { .. }), "{e:?}");
    let whole = fixture.expected_variant_bytes(0);
    let had = h.snapshot().downloaded;
    assert!(had > 0 && had < whole.len() as u64 / 2, "{had}");

    engine.global_limiter().set_rate(0);
    engine.update_config(prism_engine::EngineConfig {
        disk_reserve: Some(0),
        ..Default::default()
    });
    let state = h.resume_state();
    assert!(state.is_some());
    let done = wait(&engine.start_media(req, state, vec![]), 30)
        .await
        .unwrap();
    assert_eq!(sha256_file(&done.path), sha256(&whole));
    assert!(done.transferred <= whole.len() as u64 - had);
}
