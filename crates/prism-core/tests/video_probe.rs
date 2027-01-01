//! The quality picker's probe: a page probed a moment ago answers from memory, and two requests
//! for the same page while it is being probed run yt-dlp once. The qualities follow the settings
//! at the time of asking, also from memory (#152).

use std::path::{Path, PathBuf};

use prism_core::manager::{Core, CoreOptions, Network};

/// A stand-in yt-dlp that appends a line to `runs.txt` for every probe (not `--version`), takes
/// ~1 s, and prints a probe result.
fn fake_ytdlp(dir: &Path, fixture: &str) -> PathBuf {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../prism-video/tests/fixtures")
        .join(fixture);
    let json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(fixture).unwrap()).unwrap();
    std::fs::write(dir.join("probe.json"), json.to_string()).unwrap();
    #[cfg(windows)]
    {
        let exe = dir.join("yt-dlp.cmd");
        std::fs::write(
            &exe,
            "@echo off\r\n\
             if \"%1\"==\"--version\" (echo 2026.10.10& exit /b 0)\r\n\
             echo run>>\"%~dp0runs.txt\"\r\n\
             ping -n 2 127.0.0.1 >nul\r\n\
             type \"%~dp0probe.json\"\r\n",
        )
        .unwrap();
        exe
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let exe = dir.join("yt-dlp");
        std::fs::write(
            &exe,
            "#!/bin/sh\n[ \"$1\" = --version ] && echo 2026.10.10 && exit 0\nd=$(dirname \"$0\")\necho run >> \"$d/runs.txt\"\nsleep 1\ncat \"$d/probe.json\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        exe
    }
}

fn runs(dir: &Path) -> usize {
    std::fs::read_to_string(dir.join("runs.txt"))
        .map(|t| t.lines().count())
        .unwrap_or(0)
}

/// A core whose yt-dlp is the stand-in printing `fixture`, with video tools that need no install.
async fn core_with(tmp: &Path, fixture: &str) -> (Core, PathBuf) {
    let bin = tmp.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let ytdlp = fake_ytdlp(&bin, fixture);
    let data = tmp.join("data");
    // A managed deno and ffmpeg so the probe doesn't go and install the video tools.
    let tools = data.join("tools");
    std::fs::create_dir_all(&tools).unwrap();
    for tool in ["deno", "ffmpeg", "ffprobe"] {
        std::fs::write(
            tools.join(format!("{tool}{}", std::env::consts::EXE_SUFFIX)),
            b"",
        )
        .unwrap();
    }
    let core = Core::start(CoreOptions {
        data_dir: data,
        ipc: false,
        clipboard: false,
    })
    .await
    .unwrap();
    core.update_settings(&serde_json::json!({"video": {"ytdlpPath": ytdlp, "autoUpdate": false}}))
        .unwrap();
    (core, bin)
}

#[tokio::test]
async fn probe_is_shared_while_running_and_reused_afterwards() {
    let tmp = tempfile::tempdir().unwrap();
    let (core, bin) = core_with(tmp.path(), "generic_direct.json").await;

    let url = "https://example.com/watch/1";
    let (a, b) = tokio::join!(
        core.probe_video(url, Default::default()),
        core.probe_video(url, Default::default())
    );
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_eq!(a, b);
    assert_eq!(a["title"], "Big_Buck_Bunny_360_10s_1MB", "{a}");
    assert_eq!(runs(&bin), 1, "two requests at once ran yt-dlp once");

    let t = std::time::Instant::now();
    core.probe_video(url, Default::default()).await.unwrap();
    assert!(
        t.elapsed() < std::time::Duration::from_millis(500),
        "{:?}",
        t.elapsed()
    );
    assert_eq!(runs(&bin), 1, "a recent probe answers from memory");

    core.probe_video("https://example.com/watch/2", Default::default())
        .await
        .unwrap();
    assert_eq!(runs(&bin), 2, "another page is probed");
}

/// A player got a 403, or the phone is in another network: the addresses are asked for again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_forgotten_page_is_read_again() {
    let tmp = tempfile::tempdir().unwrap();
    let (core, bin) = core_with(tmp.path(), "generic_direct.json").await;
    let page = |n: u32| format!("https://example.com/watch/{n}");
    let ask = async |n: u32, expected: usize| {
        core.probe_video(&page(n), Default::default())
            .await
            .unwrap();
        assert_eq!(runs(&bin), expected, "page {n}");
    };
    ask(1, 1).await;
    ask(2, 2).await;
    core.forget_video_page(Some(&page(1)));
    ask(2, 2).await;
    ask(1, 3).await;
    core.network_changed();
    ask(1, 4).await;
    ask(2, 5).await;
    core.set_network(Network {
        online: true,
        metered: true,
    });
    ask(1, 6).await;
    // An answer that was on its way meanwhile is given, but not kept.
    let slow = {
        let (core, url) = (core.clone(), page(3));
        tokio::spawn(async move { core.probe_video(&url, Default::default()).await })
    };
    let begun = std::time::Instant::now();
    while runs(&bin) < 7 {
        assert!(begun.elapsed() < std::time::Duration::from_secs(30));
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    core.forget_video_page(None);
    slow.await.unwrap().unwrap();
    ask(3, 8).await;
    ask(3, 8).await;
}

/// What a live stream does now is asked every time on a phone, but once for two who ask at once.
#[tokio::test]
async fn a_live_stream_is_not_answered_from_memory_on_a_phone() {
    let tmp = tempfile::tempdir().unwrap();
    let (core, bin) = core_with(tmp.path(), "generic_direct.json").await;
    let file = bin.join("probe.json");
    let text = std::fs::read_to_string(&file).unwrap();
    let mut json: serde_json::Value = serde_json::from_str(&text).unwrap();
    json["is_live"] = true.into();
    std::fs::write(&file, json.to_string()).unwrap();
    let url = "https://example.com/live/1";
    let ask = || core.probe_video(url, Default::default());
    assert_eq!(ask().await.unwrap()["isLive"], true);
    ask().await.unwrap();
    assert_eq!(runs(&bin), 1, "a computer keeps it as before");
    core.set_network(Network::default());
    let (a, b) = tokio::join!(ask(), ask());
    assert_eq!(a.unwrap(), b.unwrap());
    assert_eq!(runs(&bin), 2);
    ask().await.unwrap();
    assert_eq!(runs(&bin), 3);
}

#[tokio::test]
async fn a_probe_from_memory_follows_the_codec_and_container_picked_since() {
    let tmp = tempfile::tempdir().unwrap();
    let (core, bin) = core_with(tmp.path(), "youtube_bbb.json").await;
    let url = "https://www.youtube.com/watch?v=aqz-KE-bpKQ";
    let label_1080 = |p: &serde_json::Value| {
        p["choices"]
            .as_array()
            .and_then(|c| c.iter().find(|c| c["id"] == "v1080p60"))
            .map(|c| c["label"].as_str().unwrap_or_default().to_string())
            .unwrap_or_default()
    };
    let p = core.probe_video(url, Default::default()).await.unwrap();
    assert_eq!(label_1080(&p), "1080p60 · H.264");

    core.update_settings(&serde_json::json!({"video": {"preferredCodec": "av1"}}))
        .unwrap();
    let p = core.probe_video(url, Default::default()).await.unwrap();
    assert_eq!(label_1080(&p), "1080p60 · AV1", "the codec picked since");

    core.update_settings(
        &serde_json::json!({"video": {"preferredCodec": "", "container": "webm"}}),
    )
    .unwrap();
    let p = core.probe_video(url, Default::default()).await.unwrap();
    assert_eq!(
        label_1080(&p),
        "1080p60 · VP9",
        "the container picked since"
    );
    assert_eq!(runs(&bin), 1, "all from memory");
}
