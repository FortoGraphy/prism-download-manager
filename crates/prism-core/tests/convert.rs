//! Making TS and MKV into MP4 with tools that live inside the app, as on an iPhone: a stand-in
//! takes ffmpeg's and ffprobe's place, so every start, stop and crash can be made to happen.

mod common;

use common::*;
use prism_core::events::CoreEvent;
use prism_core::manager::Core;
use prism_core::model::{Progress, Status};
use prism_engine::toolhost::{ToolHost, ToolRun, in_app_path, set_tool_host};
use prism_testserver::{HlsFixture, ServerConfig, TestServer};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Once};
use std::time::{Duration, Instant};

const SIZE: usize = 300_000;

/// How many stand-ins run just now. The tests here take turns: the conversions do too.
static RUNNING: AtomicUsize = AtomicUsize::new(0);
static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

struct App;

impl ToolHost for App {
    fn run(&self, run: ToolRun) -> i32 {
        RUNNING.fetch_add(1, SeqCst);
        let code = tool(&run);
        RUNNING.fetch_sub(1, SeqCst);
        code
    }
}

fn tool(run: &ToolRun) -> i32 {
    let name = run.tool.trim_end_matches(".exe");
    if run.args.iter().any(|a| a.contains("version") || a == "-h") {
        run.stdout.write(format!("{name} version 9.0").as_bytes());
        return 0;
    }
    let after_i = run.args.iter().skip_while(|a| *a != "-i").nth(1);
    let input = PathBuf::from(after_i.expect("an input"));
    let data = std::fs::read(&input).expect("the input is there");
    if name == "ffprobe" {
        // One picture track; the packets are counted from what is in the file.
        let packets = data.len().to_string();
        let said = serde_json::json!({"streams": [
            {"codec_type": "video", "codec_name": "h264", "nb_read_packets": packets},
        ]});
        run.stdout.write(said.to_string().as_bytes());
        return 0;
    }
    assert!(run.args.iter().any(|a| a == "copy"), "{:?}", run.args);
    let output = PathBuf::from(run.args.last().unwrap());
    let input = input.file_name().unwrap().to_string_lossy().into_owned();
    if input.starts_with("broken") {
        run.stderr
            .write(b"Invalid data found when processing input");
        // Like a tool that goes on complaining.
        while !run.cancel.is_cancelled() {
            run.stderr.write(&[b'!'; 4096]);
        }
        return 1;
    }
    std::fs::write(&output, &data[..data.len() / 2]).unwrap();
    if input.starts_with("slow") {
        while !run.cancel.is_cancelled() {
            std::thread::sleep(Duration::from_millis(5));
        }
        return 255;
    }
    std::thread::sleep(Duration::from_millis(1200));
    std::fs::write(&output, &data).unwrap();
    0
}

async fn app(dir: &Path) -> Core {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| set_tool_host(Arc::new(App)));
    let core = core_in(dir).await;
    convert(&core);
    core
}

fn convert(core: &Core) {
    core.update_settings(&serde_json::json!({"video": {
        "remuxToMp4": true, "removeAfterRemux": true, "ffmpegPath": in_app_path("ffmpeg"),
    }}))
    .unwrap();
}

async fn server() -> TestServer {
    TestServer::start(ServerConfig::default()).await.unwrap()
}

fn unfinished(dir: &Path) -> Option<PathBuf> {
    let name = files_in(dir)
        .into_iter()
        .find(|n| n.starts_with(".prism-"))?;
    Some(dir.join(name))
}

/// Adds the file and waits until half of its MP4 is made.
async fn half_made(core: &Core, srv: &TestServer, dl: &Path, name: &str) -> String {
    let id = add(core, link(srv.url(&format!("/file/{name}?size={SIZE}"))));
    until("it is being made", || {
        unfinished(dl).is_some_and(|p| p.metadata().is_ok_and(|m| m.len() as usize == SIZE / 2))
    })
    .await;
    assert_eq!(core.item(&id).unwrap().status, Status::Processing);
    id
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_tool_inside_the_app_makes_the_mp4_and_says_how_far_it_is() {
    let _turn = TURN.lock().await;
    let tmp = tempfile::tempdir().unwrap();
    let (core, srv, dl) = (app(tmp.path()).await, server().await, tmp.path().join("dl"));
    let mut events = core.subscribe();
    let id = add(&core, link(srv.url(&format!("/file/good.ts?size={SIZE}"))));
    until("it is finished", || {
        core.item(&id).unwrap().status == Status::Completed
    })
    .await;
    let item = core.item(&id).unwrap();
    assert_eq!(
        (item.file_name.as_str(), item.size),
        ("good.mp4", Some(SIZE as u64))
    );
    until("the original leaves", || files_in(&dl) == ["good.mp4"]).await;
    let (mut shown, mut ended) = (Vec::new(), false);
    while let Ok(e) = events.try_recv() {
        match e {
            CoreEvent::Progress(all) => {
                let one = all.into_iter().filter(|p| p.fraction.is_some());
                for p in one {
                    assert!(!ended, "progress after the end");
                    assert_eq!((p.status, p.size), (Status::Processing, Some(SIZE as u64)));
                    shown.push(p.fraction.unwrap());
                }
            }
            CoreEvent::Completed(_) => ended = true,
            CoreEvent::Notify { title, .. } => panic!("{title}"),
            _ => {}
        }
    }
    assert!(ended && shown.contains(&0.5), "{shown:?}");

    // One it can't read: the first complaint ends it, the original stays and that is said.
    let id = add(
        &core,
        link(srv.url(&format!("/file/broken.mkv?size={SIZE}"))),
    );
    until("it is finished", || {
        core.item(&id).unwrap().status == Status::Completed
    })
    .await;
    assert_eq!(core.item(&id).unwrap().file_name, "broken.mkv");
    assert_eq!(files_in(&dl), ["broken.mkv", "good.mp4"]);
    until("the tool ended", || RUNNING.load(SeqCst) == 0).await;
    let mut told = Vec::new();
    while let Ok(e) = events.try_recv() {
        if let CoreEvent::Notify { title, body } = e {
            told.push((title, body));
        }
    }
    let skipped = prism_core::manager::MP4_SKIPPED.to_string();
    assert_eq!(told, [(skipped, "broken.mkv".to_string())]);
    core.shutdown().await;
}

/// While a stream is being put together nothing comes any more. The last speed of its download
/// stayed there, and in the sum of all downloads.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stream_being_put_together_has_no_speed() {
    let _turn = TURN.lock().await;
    let tmp = tempfile::tempdir().unwrap();
    let core = app(tmp.path()).await;
    let srv = TestServer::start(ServerConfig {
        hls: Some(HlsFixture::synthetic(1, 10, 100_000, 3)),
        ..Default::default()
    })
    .await
    .unwrap();
    core.update_settings(&serde_json::json!({
        "downloads": {"speedLimiterEnabled": true, "speedLimit": 400_000},
    }))
    .unwrap();
    let mut rx = core.subscribe();
    let id = add(&core, link(srv.url("/hls/master.m3u8")));
    let now = || core.item_details(&id).and_then(|d| d.progress);
    let mut put = None;
    until("it is being put together", || {
        put = now().filter(|p| p.status == Status::Processing);
        put.is_some()
    })
    .await;
    let put = put.unwrap();
    assert_eq!((put.speed, put.eta_secs), (0, None), "at once");
    completed(&core, &id).await;
    let mut told = events(&mut rx, |e| match e {
        CoreEvent::Progress(all) => Some(all),
        _ => None,
    })
    .concat();
    let after = told.split_off(
        told.iter()
            .position(|p| p.status == Status::Processing)
            .expect("told"),
    );
    assert!(told.iter().any(|p| p.speed > 100_000), "{told:?}");
    let still = |p: &Progress| (p.speed, p.eta_secs) == (0, None);
    assert!(after.iter().all(still), "{after:?}");
    core.shutdown().await;
}

/// A phone's full storage loses a part of what the tool writes, and the tool hears nothing: the
/// original must stay, it is the only whole one.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_mp4_on_a_full_drive_does_not_take_the_place_of_the_original() {
    let _turn = TURN.lock().await;
    let tmp = tempfile::tempdir().unwrap();
    let (core, srv, dl) = (app(tmp.path()).await, server().await, tmp.path().join("dl"));
    let mut events = core.subscribe();
    prism_engine::pretend::full(&dl, true);
    let id = add(&core, link(srv.url(&format!("/file/good.ts?size={SIZE}"))));
    until("it is finished", || {
        core.item(&id).unwrap().status == Status::Completed
    })
    .await;
    prism_engine::pretend::full(&dl, false);
    assert_eq!(core.item(&id).unwrap().file_name, "good.ts");
    until("what was made leaves", || files_in(&dl) == ["good.ts"]).await;
    let mut told = Vec::new();
    while let Ok(e) = events.try_recv() {
        if let CoreEvent::Notify { title, .. } = e {
            told.push(title);
        }
    }
    assert_eq!(told, [prism_core::manager::MP4_NO_SPACE]);
    core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_mp4_stops_being_made_when_it_is_paused_deleted_or_the_app_closes() {
    let _turn = TURN.lock().await;
    let tmp = tempfile::tempdir().unwrap();
    let (core, srv, dl) = (app(tmp.path()).await, server().await, tmp.path().join("dl"));

    // Paused: the file is whole, so it is finished as it was downloaded.
    let id = half_made(&core, &srv, &dl, "slow1.ts").await;
    core.pause_items(std::slice::from_ref(&id));
    until("it is finished", || {
        core.item(&id).unwrap().status == Status::Completed
    })
    .await;
    assert_eq!(files_in(&dl), ["slow1.ts"]);
    assert_eq!(RUNNING.load(SeqCst), 0);

    // Deleted with its file, while another one waits for its turn.
    let id = half_made(&core, &srv, &dl, "slow2.ts").await;
    let next = add(&core, link(srv.url(&format!("/file/slow3.ts?size={SIZE}"))));
    until("the next one is here", || {
        core.item(&next).unwrap().status == Status::Processing
    })
    .await;
    core.delete_items(std::slice::from_ref(&next), true, true)
        .await
        .unwrap();
    core.delete_items(std::slice::from_ref(&id), true, true)
        .await
        .unwrap();
    // Deleted while its file was just getting its place: the engine removes it a moment later.
    until("their files are gone", || files_in(&dl) == ["slow1.ts"]).await;
    assert_eq!(RUNNING.load(SeqCst), 0);
    assert!(core.item(&id).is_none() && core.item(&next).is_none());

    // The app closes: at once, and the download is finished in the next run too.
    let id = half_made(&core, &srv, &dl, "slow4.ts").await;
    let begun = Instant::now();
    core.shutdown().await;
    assert!(
        begun.elapsed() < Duration::from_secs(5),
        "{:?}",
        begun.elapsed()
    );
    assert_eq!(files_in(&dl), ["slow1.ts", "slow4.ts"]);
    assert_eq!(RUNNING.load(SeqCst), 0);
    drop(core);
    let core = app(tmp.path()).await;
    let item = core.item(&id).unwrap();
    assert_eq!(
        (item.status, item.file_name.as_str()),
        (Status::Completed, "slow4.ts")
    );
    core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_a_killed_app_left_of_an_mp4_is_removed_at_the_next_start() {
    let _turn = TURN.lock().await;
    let tmp = tempfile::tempdir().unwrap();
    let (core, srv, dl) = (app(tmp.path()).await, server().await, tmp.path().join("dl"));
    let id = half_made(&core, &srv, &dl, "slow.ts").await;
    // The disk as it is at this moment: what an app killed now leaves behind.
    let killed = tmp.path().join("killed");
    std::fs::create_dir(&killed).unwrap();
    for name in ["prism.db", "prism.db-wal"] {
        std::fs::copy(tmp.path().join("data").join(name), killed.join(name)).unwrap();
    }
    let left = unfinished(&dl).unwrap();
    let half = std::fs::read(&left).unwrap();
    // The one that goes on here cleans up after itself; put back what the killed one couldn't.
    core.shutdown().await;
    assert!(!left.exists());
    std::fs::write(&left, half).unwrap();
    let not_ours = dl.join(".prism-abc123.mp4");
    std::fs::write(&not_ours, b"someone's").unwrap();

    let core = core_at(&killed, &dl).await;
    assert!(!left.exists());
    assert!(not_ours.exists());
    let item = core.item(&id).unwrap();
    assert_eq!(
        (item.status, item.file_name.as_str()),
        (Status::Completed, "slow.ts")
    );
    assert_eq!(files_in(&dl), [".prism-abc123.mp4", "slow.ts"]);
    core.shutdown().await;
}
