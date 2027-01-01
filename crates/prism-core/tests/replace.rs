//! "Change quality": the new video takes the place of the one in the list, and what was there
//! stays until the new one is whole. Needs ffmpeg on the PATH; without it nothing is tested.

mod common;

use common::*;
use prism_core::manager::{Core, StartMode, VideoDecision, metered_chosen, wifi_only};
use prism_core::model::{DownloadItem, Status};
use prism_testserver::{ServerConfig, TestServer};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::Duration;

const PAGE: &str = "https://video.example/watch/1";

fn ffmpeg() -> Option<(PathBuf, PathBuf)> {
    let exe = std::env::consts::EXE_SUFFIX;
    let find = |name: &str| prism_video::tools::which(&format!("{name}{exe}"));
    Some((find("ffmpeg")?, find("ffprobe")?))
}

/// A yt-dlp that prints `probe.json` next to it, and "downloads" the video of 360 lines when
/// `made.txt` next to it says where it is then.
fn fake_ytdlp(dir: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        let exe = dir.join("yt-dlp.cmd");
        let script = "@echo off\r\n\
                      if \"%1\"==\"--version\" (echo 2026.10.10& exit /b 0)\r\n\
                      echo %* | findstr /C:\"after_move\" >nul\r\n\
                      if errorlevel 1 (type \"%~dp0probe.json\"& exit /b 0)\r\n\
                      if not exist \"%~dp0made.txt\" exit /b 1\r\n\
                      copy /y \"%~dp0360.mp4\" \"%~dp0..\\dl\\Film.mp4\" >nul\r\n\
                      type \"%~dp0made.txt\"\r\n";
        std::fs::write(&exe, script).unwrap();
        exe
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let exe = dir.join("yt-dlp");
        let script = "#!/bin/sh\n[ \"$1\" = --version ] && echo 2026.10.10 && exit 0\n\
                      d=$(dirname \"$0\")\n\
                      case \"$*\" in *after_move*) ;; *) cat \"$d/probe.json\"; exit 0;; esac\n\
                      [ -f \"$d/made.txt\" ] || exit 1\n\
                      cat \"$d/360.mp4\" > \"$d/../dl/Film.mp4\"\n\
                      cat \"$d/made.txt\"\n";
        std::fs::write(&exe, script).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        exe
    }
}

struct Site {
    dir: tempfile::TempDir,
    server: TestServer,
    core: Core,
    ffprobe: PathBuf,
}

/// A page with one video in two qualities. The better one is slow.
async fn site() -> Option<Site> {
    let (ffmpeg, ffprobe) = ffmpeg()?;
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let mut formats = Vec::new();
    for height in [360, 720] {
        let width = height * 16 / 9;
        let file = bin.join(format!("{height}.mp4"));
        let made = std::process::Command::new(&ffmpeg)
            .args(["-v", "error", "-f", "lavfi", "-i"])
            .arg(format!("testsrc=size={width}x{height}:rate=10:duration=3"))
            .args(["-f", "lavfi", "-i", "sine=duration=3", "-shortest"])
            .args(["-c:v", "mpeg4", "-b:v", "900k", "-c:a", "aac"])
            .arg(&file)
            .status()
            .unwrap();
        assert!(made.success());
        let bytes = std::fs::read(&file).unwrap();
        let size = bytes.len();
        server.put_blob(&format!("{height}.mp4"), bytes, "video/mp4");
        formats.push(json!({
            "format_id": height.to_string(), "ext": "mp4", "protocol": "http",
            "url": server.url(&format!("/blob/{height}.mp4")), "filesize": size,
            "vcodec": "avc1.64001e", "acodec": "mp4a.40.2", "width": width, "height": height,
        }));
    }
    let page = json!({
        "id": "1", "title": "Film", "webpage_url": PAGE, "extractor": "example",
        "duration": 3.0, "formats": formats,
    });
    std::fs::write(bin.join("probe.json"), page.to_string()).unwrap();
    let ytdlp = fake_ytdlp(&bin);
    let tools = dir.path().join("data").join("tools");
    std::fs::create_dir_all(&tools).unwrap();
    let deno = format!("deno{}", std::env::consts::EXE_SUFFIX);
    std::fs::write(tools.join(deno), b"").unwrap();
    let core = core_in(dir.path()).await;
    core.update_settings(&json!({"video": {
        "ytdlpPath": ytdlp, "ffmpegPath": ffmpeg, "autoUpdate": false,
        "embedThumbnail": false, "embedMetadata": false, "embedChapters": false,
    }}))
    .unwrap();
    Some(Site {
        dir,
        server,
        core,
        ffprobe,
    })
}

fn decision(height: u32, mode: StartMode) -> VideoDecision {
    VideoDecision {
        page_url: PAGE.into(),
        title: Some("Film".into()),
        choice: json!({
            "id": format!("v{height}p"), "kind": "video", "label": format!("{height}p"),
            "subLabel": "", "container": "mp4", "height": height, "hdr": false,
            "formatId": height.to_string(), "accelerable": true,
        }),
        options: json!({"container": "mp4"}),
        mode,
        ..Default::default()
    }
}

impl Site {
    async fn whole(&self, id: &str) -> DownloadItem {
        until("the video doesn't finish", || {
            let i = self.core.item(id).unwrap();
            assert!(i.status != Status::Failed, "{:?}", i.error);
            i.status == Status::Completed
        })
        .await;
        self.core.item(id).unwrap()
    }

    fn height(&self, file: &Path) -> String {
        let out = std::process::Command::new(&self.ffprobe)
            .args(["-v", "error", "-select_streams", "v", "-of", "csv=p=0"])
            .args(["-show_entries", "stream=height"])
            .arg(file)
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn list(&self) -> Vec<String> {
        let items = self.core.bootstrap_items();
        items.into_iter().map(|i| i.id).collect()
    }

    fn files(&self) -> Vec<String> {
        let dir = std::fs::read_dir(self.dir.path().join("dl")).unwrap();
        let names = dir.map(|f| f.unwrap().file_name().to_string_lossy().into_owned());
        let mut names: Vec<String> = names.collect();
        names.sort();
        names
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_finished_video_stays_until_the_better_one_is_whole() {
    let Some(site) = site().await else { return };
    let core = &site.core;
    let old = core.confirm_video(decision(360, StartMode::Now)).unwrap()[0].clone();
    let old = site.whole(&old.id).await;
    // Somebody gave it another name.
    let named = old.save_dir.join("My film.mp4");
    let name = json!({"fileName": "My film.mp4"});
    // Windows may still hold it for a moment, for the mark of files from the internet.
    until("it can't be renamed", || {
        let name = serde_json::from_value(name.clone()).unwrap();
        core.update_item(&old.id, name).is_ok()
    })
    .await;
    let old = core.item(&old.id).unwrap();
    assert_eq!(
        (old.file_name.as_str(), site.height(&named).as_str()),
        ("My film.mp4", "360")
    );

    // Taken back in the middle: the old one is whole, in the list and on the disk.
    let later = core.replace_video(&old.id, decision(720, StartMode::Later));
    let new = later.await.unwrap()[0].clone();
    assert_eq!(new.file_name, "My film.mp4");
    assert_eq!(site.list().len(), 2);
    core.delete_items(std::slice::from_ref(&new.id), true, true)
        .await
        .unwrap();
    assert_eq!(site.height(&named), "360");

    // An unreachable server: nothing is lost either.
    site.server.put_blob("720.mp4", Vec::new(), "video/mp4");
    let good = std::fs::read(site.dir.path().join("bin/720.mp4")).unwrap();
    let now = core.replace_video(&old.id, decision(720, StartMode::Now));
    let new = now.await.unwrap()[0].id.clone();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(site.height(&named), "360");
    assert_eq!(core.item(&old.id).unwrap().status, Status::Completed);
    core.delete_items(&[new], true, true).await.unwrap();
    assert_eq!(site.height(&named), "360");

    site.server.put_blob("720.mp4", good, "video/mp4");
    let now = core.replace_video(&old.id, decision(720, StartMode::Now));
    let new = now.await.unwrap()[0].id.clone();
    let new = site.whole(&new).await;
    assert_eq!(new.path(), named);
    until("the old one stays in the list", || {
        site.list() == [new.id.clone()]
    })
    .await;
    assert_eq!(site.height(&named), "720");
    assert_eq!(site.files(), ["My film.mp4"]);
    // It is its own file now.
    core.delete_items(&[new.id], true, true).await.unwrap();
    assert!(site.files().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_unfinished_video_gives_way_at_once() {
    let Some(site) = site().await else { return };
    let core = &site.core;
    let mut first = decision(720, StartMode::Queue("main".into()));
    first.context = Some(json!({"cookies": "sid=1", "userAgent": "UA"}));
    let old = core.confirm_video(first).unwrap()[0].clone();
    let others = core.confirm_video(decision(360, StartMode::Later)).unwrap();
    // Two that aren't finished can't both be "Film": the second would write over the first.
    assert_eq!(old.file_name, "Film.mp4");
    assert_eq!(others[0].file_name, "Film (1).mp4");

    let mut stream = core.subscribe();
    let now = core.replace_video(&old.id, decision(360, StartMode::Now));
    let new = now.await.unwrap()[0].clone();
    assert!(core.item(&old.id).is_none(), "it went in the same step");
    assert_eq!(new.file_name, old.file_name);
    assert_eq!(new.added_at, old.added_at);
    assert_eq!(new.queue_id, old.queue_id);
    assert_eq!(new.request.as_ref().unwrap()["context"]["cookies"], "sid=1");
    // The new one was in the list before the old one went.
    let mut events = Vec::new();
    while let Ok(e) = stream.try_recv() {
        match e {
            prism_core::events::CoreEvent::ItemsAdded(_) => events.push("added"),
            prism_core::events::CoreEvent::ItemsRemoved(_) => events.push("removed"),
            _ => {}
        }
    }
    assert_eq!(events, ["added", "removed"]);
    let new = site.whole(&new.id).await;
    assert_eq!(site.height(&new.path()), "360");

    // One that is gone meanwhile: the new one comes anyway.
    let gone = core.replace_video("nobody", decision(720, StartMode::Later));
    assert_eq!(gone.await.unwrap().len(), 1);
}

/// What a post is called shows only its page, and one author's posts are often called the same.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_videos_of_one_title_are_two_files() {
    let Some(site) = site().await else { return };
    let core = &site.core;
    let shared = |page: &str, height| VideoDecision {
        page_url: page.into(),
        title: None,
        ..decision(height, StartMode::Now)
    };
    let first = core.confirm_video(shared(PAGE, 360)).unwrap()[0].id.clone();
    let first = site.whole(&first).await;
    assert_eq!(first.file_name, "Film.mp4");
    let second = shared("https://video.example/watch/2", 720);
    let second = core.confirm_video(second).unwrap()[0].id.clone();
    let second = site.whole(&second).await;
    assert_ne!(first.path(), second.path());
    assert_eq!(site.height(&first.path()), "360");
    assert_eq!(site.height(&second.path()), "720");
}

/// yt-dlp takes a file that is there for the one it was to download. The real one
/// (`PRISM_YTDLP=<path to yt-dlp>`), reading a page of this computer.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a yt-dlp in PRISM_YTDLP"]
async fn yt_dlp_itself_replaces_a_video() {
    let ytdlp = std::env::var("PRISM_YTDLP").expect("PRISM_YTDLP");
    let site = site().await.expect("ffmpeg");
    let core = &site.core;
    let video = json!({"video": {"ytdlpPath": ytdlp, "accelerate": false}});
    core.update_settings(&video).unwrap();
    let of = |height: u32| {
        let mut d = decision(height, StartMode::Now);
        d.page_url = site.server.url(&format!("/blob/{height}.mp4"));
        d.choice["formatId"] = "mp4".into();
        d
    };
    let old = core.confirm_video(of(360)).unwrap()[0].id.clone();
    let old = site.whole(&old).await;
    assert_eq!(site.height(&old.path()), "360");
    let new = core.replace_video(&old.id, of(720)).await.unwrap();
    let new = site.whole(&new[0].id).await;
    assert_eq!(new.path(), old.path());
    until("the old one stays", || site.list() == [new.id.clone()]).await;
    assert_eq!(site.height(&new.path()), "720");
    assert_eq!(site.files(), [new.file_name]);
}

/// yt-dlp and its ffmpeg know nothing about a storage that loses bytes without a word.
#[cfg(debug_assertions)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_video_from_yt_dlp_on_a_full_drive_is_not_finished() {
    let Some(site) = site().await else { return };
    let core = &site.core;
    core.update_settings(&json!({"video": {"accelerate": false}}))
        .unwrap();
    let dl = site.dir.path().join("dl");
    std::fs::create_dir_all(&dl).unwrap();
    let film = dl.join("Film.mp4");
    let made = format!("PRISMFILE {}\n", json!(film));
    std::fs::write(site.dir.path().join("bin/made.txt"), made).unwrap();

    prism_engine::pretend::full(&dl, true);
    let id = core.confirm_video(decision(360, StartMode::Now)).unwrap()[0]
        .id
        .clone();
    until("it doesn't end", || {
        let i = core.item(&id).unwrap();
        assert_ne!(i.status, Status::Completed);
        i.error.is_some()
    })
    .await;
    let error = core.item(&id).unwrap().error.unwrap();
    assert!(error.to_lowercase().contains("space"), "{error}");
    assert!(site.files().is_empty(), "{:?}", site.files());

    prism_engine::pretend::full(&dl, false);
    core.start_items(std::slice::from_ref(&id));
    let whole = site.whole(&id).await;
    assert_eq!(site.height(&whole.path()), "360");
}

/// "Overwrite" is a promise about the end: a download taken back leaves the file that was there.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_overwriting_download_taken_back_leaves_the_old_file() {
    let dir = tempfile::tempdir().unwrap();
    let core = core_in(dir.path()).await;
    let file = dir.path().join("dl").join("a.bin");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, b"precious").unwrap();
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let mut item = link(server.url("/file/a.bin?size=4M&throttle=200K"));
    item.file_name = Some("a.bin".into());
    item.conflict = Some(prism_core::settings::ConflictAction::Overwrite);
    let id = add(&core, item.clone());
    downloaded(&core, &id, 1000).await;
    core.delete_items(&[id], true, true).await.unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), b"precious");

    item.url = server.url("/file/a.bin?size=1M");
    let id = add(&core, item);
    until("it doesn't finish", || {
        core.item(&id).unwrap().status == Status::Completed
    })
    .await;
    assert_eq!(std::fs::metadata(&file).unwrap().len(), 1 << 20);
    core.delete_items(&[id], true, true).await.unwrap();
    assert!(!file.exists());
}

/// What was said about mobile data was said about this video: another quality doesn't ask again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_quality_keeps_the_permission_for_mobile_data() {
    let dir = tempfile::tempdir().unwrap();
    let core = core_in(dir.path()).await;
    let old = core.confirm_video(decision(360, StartMode::Later)).unwrap();
    let mut id = old[0].id.clone();
    let mut change = async |d: VideoDecision| {
        id = core.replace_video(&id, d).await.unwrap()[0].id.clone();
        core.item(&id).unwrap()
    };
    let new = change(decision(720, StartMode::Later)).await;
    assert!(!metered_chosen(&new), "nobody said yes");
    // What only the settings let through is looked at again: it may be much bigger now.
    core.allow_metered(std::slice::from_ref(&new.id));
    let new = change(decision(360, StartMode::Later)).await;
    assert!(new.request.unwrap().get("meteredOnce").is_none());
    core.choose_metered(&[new.id]);
    let new = change(decision(720, StartMode::Later)).await;
    assert!(metered_chosen(&new) && !wifi_only(&new));
    // Not when the user says otherwise with the new quality.
    let mut home = decision(360, StartMode::Later);
    home.wifi_only = Some(true);
    let new = change(home).await;
    assert!(!metered_chosen(&new) && wifi_only(&new));
    core.shutdown().await;
}
