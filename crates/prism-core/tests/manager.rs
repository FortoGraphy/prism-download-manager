//! End-to-end tests of the download manager against the local test server:
//! adding, capture dialog flow, pause/resume across an app restart, queues, browser IPC
//! messages and the trash.

use prism_core::events::{CaptureSource, CoreEvent};
use prism_core::ipc::IpcHandler;
use prism_core::manager::{CaptureDecision, Core, CoreOptions, NewItem, StartMode, VideoDecision};
use prism_core::model::{DownloadItem, ItemKind, PostAction, Queue, Status};
use prism_core::settings::ConflictAction;
use prism_testserver::{HlsFixture, ServerConfig, TestServer, expected_sha256, sha256_hex};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::sync::broadcast;

async fn core_in(dir: &Path) -> Core {
    let core = Core::start(CoreOptions {
        data_dir: dir.join("data"),
        ipc: false,
        clipboard: false,
    })
    .await
    .unwrap();
    core.update_settings(&serde_json::json!({
        "downloads": {"defaultDir": dir.join("dl"), "useCategoryFolders": false},
        "general": {"showCaptureDialog": false},
        "antivirus": {"enabled": false},
    }))
    .unwrap();
    core
}

fn sha256_file(path: &Path) -> String {
    let data = std::fs::read(path).unwrap();
    sha256_hex(&data)
}

/// Wait until `pred` matches an event (with timeout).
async fn wait_event<T>(
    rx: &mut broadcast::Receiver<CoreEvent>,
    secs: u64,
    mut pred: impl FnMut(&CoreEvent) -> Option<T>,
) -> T {
    tokio::time::timeout(Duration::from_secs(secs), async {
        loop {
            match rx.recv().await {
                Ok(ev) => {
                    if let Some(v) = pred(&ev) {
                        return v;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(e) => panic!("event stream closed: {e}"),
            }
        }
    })
    .await
    .expect("timed out waiting for event")
}

async fn wait_completed(rx: &mut broadcast::Receiver<CoreEvent>, id: &str) -> PathBuf {
    wait_event(rx, 60, |ev| match ev {
        CoreEvent::Completed(item) if item.id == id => Some(item.path()),
        CoreEvent::Failed(item) if item.id == id => panic!("download failed: {:?}", item.error),
        _ => None,
    })
    .await
}

/// Wait until a running download has received at least `bytes` (a fixed sleep is too short
/// on a busy CI runner and lets a fast machine get too far).
async fn wait_downloaded(core: &Core, id: &str, bytes: u64) {
    tokio::time::timeout(Duration::from_secs(30), async {
        while core.item(id).unwrap().downloaded < bytes {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("no progress");
}

/// Wait until the item's job has really stopped and left it paused with a resume point.
/// Pausing (or trashing) only asks the job to stop: it flushes and reports back in its own
/// time, and until then a periodic checkpoint can already have stored a resume point.
async fn wait_paused(core: &Core, id: &str) -> DownloadItem {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    loop {
        let details = core.item_details(id).expect("item exists");
        let running = details.progress.is_some();
        let item = details.item;
        if !running && item.status == Status::Paused && item.resume.is_some() {
            return item;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "not paused with a resume point: status {:?}, job running {running}, resume {}",
            item.status,
            item.resume.is_some()
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn add_download_and_verify_content() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let mut rx = core.subscribe();
    let size = 8 << 20;
    // Throttled per connection: unthrottled, a fast runner (macOS CI) can finish the whole file
    // on the first connection before more open, and the multi-connection check below fails.
    let url = server.url(&format!("/file/data.bin?size={size}&seed=7&throttle=4M"));
    let items = core
        .add_items(
            vec![NewItem {
                url,
                ..Default::default()
            }],
            StartMode::Now,
        )
        .unwrap();
    let path = wait_completed(&mut rx, &items[0].id).await;
    assert_eq!(sha256_file(&path), expected_sha256(7, size));
    let item = core.item(&items[0].id).unwrap();
    assert_eq!(item.status, Status::Completed);
    assert_eq!(item.size, Some(size));
    assert!(
        server.stats().total_connections() > 1,
        "expected a multi-connection download"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn capture_dialog_flow_uses_probed_name() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let mut rx = core.subscribe();
    let url = server
        .url("/file/x?size=300000&seed=3&cd=attachment%3B%20filename%3D%22report%20final.pdf%22");
    let info = core.capture(
        NewItem {
            url,
            ..Default::default()
        },
        CaptureSource::Browser,
    );
    assert!(info.probing);
    let probed = wait_event(&mut rx, 20, |ev| match ev {
        CoreEvent::CaptureUpdated(c) if c.id == info.id => Some(c.clone()),
        _ => None,
    })
    .await;
    assert_eq!(probed.file_name, "report final.pdf");
    assert_eq!(probed.size, Some(300_000));
    assert_eq!(probed.category, "documents");
    assert_eq!(probed.resumable, Some(true));
    let item = core
        .confirm_capture(CaptureDecision {
            id: info.id.clone(),
            description: Some("Q3".into()),
            ..Default::default()
        })
        .unwrap();
    let path = wait_completed(&mut rx, &item.id).await;
    assert_eq!(path.file_name().unwrap(), "report final.pdf");
    assert_eq!(sha256_file(&path), expected_sha256(3, 300_000));
    assert_eq!(core.item(&item.id).unwrap().description, "Q3");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pause_then_resume_after_app_restart() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let size: u64 = 6 << 20;
    // 512 KiB/s per connection: slow enough to pause mid-way.
    let url = server.url(&format!(
        "/file/big.bin?size={size}&seed=11&throttle=524288"
    ));
    let id = {
        let core = core_in(tmp.path()).await;
        let items = core
            .add_items(
                vec![NewItem {
                    url,
                    ..Default::default()
                }],
                StartMode::Now,
            )
            .unwrap();
        let id = items[0].id.clone();
        wait_downloaded(&core, &id, 512 * 1024).await;
        core.pause_items(std::slice::from_ref(&id));
        let item = wait_paused(&core, &id).await;
        assert!(
            item.downloaded > 0 && item.downloaded < size,
            "downloaded {}",
            item.downloaded
        );
        core.shutdown().await;
        id
    };
    // A fresh core over the same data directory = app restart.
    let core = core_in(tmp.path()).await;
    let item = core.item(&id).expect("item persisted");
    assert_eq!(item.status, Status::Paused);
    let before = item.downloaded;
    assert!(before > 0);
    server.reset_stats();
    let mut rx = core.subscribe();
    core.start_items(std::slice::from_ref(&id));
    let path = wait_completed(&mut rx, &id).await;
    assert_eq!(sha256_file(&path), expected_sha256(11, size));
    // The resumed run must not re-download what was already there.
    let resent: u64 = server
        .stats()
        .connections
        .iter()
        .map(|c| c.bytes_sent)
        .sum();
    assert!(
        resent < size - before / 2,
        "resent {resent} bytes, had {before}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn queue_respects_concurrency_and_finishes() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let mut queue: Queue = core.queues().into_iter().find(|q| q.id == "main").unwrap();
    queue.max_concurrent = 2;
    core.upsert_queue(queue).unwrap();
    let entries: Vec<NewItem> = (0..4)
        .map(|i| NewItem {
            url: server.url(&format!(
                "/file/q{i}.bin?size=1500000&seed={i}&throttle=1048576"
            )),
            ..Default::default()
        })
        .collect();
    let items = core
        .add_items(entries, StartMode::Queue("main".into()))
        .unwrap();
    assert!(
        items
            .iter()
            .all(|i| core.item(&i.id).unwrap().status == Status::Idle)
    );
    let mut rx = core.subscribe();
    core.start_queue("main");
    let mut max_active = 0;
    let finished = tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            match rx.recv().await {
                Ok(CoreEvent::Progress(list)) => max_active = max_active.max(list.len()),
                Ok(CoreEvent::QueueFinished { queue_id, .. }) if queue_id == "main" => break true,
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(_) => break false,
            }
        }
    })
    .await
    .expect("queue did not finish");
    assert!(finished);
    assert!(max_active <= 2, "queue ran {max_active} downloads at once");
    for (i, item) in items.iter().enumerate() {
        let item = core.item(&item.id).unwrap();
        assert_eq!(item.status, Status::Completed);
        assert_eq!(
            sha256_file(&item.path()),
            expected_sha256(i as u64, 1_500_000)
        );
    }
    assert!(
        !core
            .queues()
            .iter()
            .find(|q| q.id == "main")
            .unwrap()
            .running
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn downloads_move_to_another_folder_together() {
    // #163: a finished file moves on disk, a download not started yet gets the folder.
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let mut rx = core.subscribe();
    let done = core
        .add_items(
            vec![NewItem {
                url: server.url("/file/m1.bin?size=20000&seed=1"),
                save_dir: Some(tmp.path().join("a")),
                ..Default::default()
            }],
            StartMode::Now,
        )
        .unwrap();
    let first = wait_completed(&mut rx, &done[0].id).await;
    let later = core
        .add_items(
            vec![NewItem {
                url: server.url("/file/m2.bin?size=20000&seed=2"),
                save_dir: Some(tmp.path().join("a")),
                ..Default::default()
            }],
            StartMode::Later,
        )
        .unwrap();
    let to = tmp.path().join("b");
    let ids = vec![done[0].id.clone(), later[0].id.clone()];
    assert_eq!(core.move_to_folder(&ids, &to), (2, 0));
    assert!(!first.exists());
    let moved = core.item(&done[0].id).unwrap();
    assert_eq!(moved.save_dir, to);
    assert!(moved.path().exists());
    assert_eq!(core.item(&later[0].id).unwrap().save_dir, to);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_limit_of_downloads_at_once_holds_the_rest() {
    // #112: with 1 at once, three downloads started together run one after another.
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    core.update_settings(&serde_json::json!({"downloads": {"maxSimultaneous": 1}}))
        .unwrap();
    let entries: Vec<NewItem> = (0..3)
        .map(|i| NewItem {
            url: server.url(&format!(
                "/file/l{i}.bin?size=600000&seed={i}&throttle=1048576"
            )),
            ..Default::default()
        })
        .collect();
    let mut rx = core.subscribe();
    let items = core.add_items(entries, StartMode::Now).unwrap();
    let statuses = || -> Vec<Status> {
        items
            .iter()
            .map(|i| core.item(&i.id).unwrap().status)
            .collect()
    };
    assert_eq!(
        statuses().iter().filter(|s| **s == Status::Queued).count(),
        2,
        "{:?}",
        statuses()
    );
    let mut max_active = 0;
    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            match rx.recv().await {
                Ok(CoreEvent::Progress(list)) => max_active = max_active.max(list.len()),
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(_) => break,
            }
            if statuses().iter().all(|s| *s == Status::Completed) {
                break;
            }
        }
    })
    .await
    .expect("the held downloads did not start");
    assert!(max_active <= 1, "ran {max_active} downloads at once");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_empty_queue_run_does_not_run_its_finish_action() {
    // #41: "Run now" on a queue with nothing to download put the computer to sleep at once.
    // (The finish action here is the queue sound, so a failure only plays a sound.)
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let mut queue: Queue = core.queues().into_iter().find(|q| q.id == "main").unwrap();
    queue.schedule.on_complete = prism_core::model::PostAction::Sound;
    core.upsert_queue(queue).unwrap();
    let mut rx = core.subscribe();
    core.start_queue("main");
    let mut finished = false;
    let mut finish_action = false;
    let _ = tokio::time::timeout(Duration::from_secs(4), async {
        loop {
            match rx.recv().await {
                Ok(CoreEvent::QueueFinished { queue_id, .. }) if queue_id == "main" => {
                    finished = true
                }
                Ok(CoreEvent::PostActionPending { .. }) => finish_action = true,
                Ok(CoreEvent::PlaySound { kind }) if kind == "queue" => finish_action = true,
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(_) => break,
            }
        }
    })
    .await;
    assert!(finished, "the queue says it has nothing to download");
    assert!(!finish_action, "the finish action ran for an empty queue");
    let main = core.queues().into_iter().find(|q| q.id == "main").unwrap();
    assert!(!main.running);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn browser_messages_follow_protocol() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let hello = core
        .handle(serde_json::json!({"id": "1", "type": "hello", "protocol": 1, "browser": "chrome"}))
        .await;
    assert_eq!(hello["ok"], true);
    assert_eq!(hello["protocol"], 1);
    assert_eq!(hello["language"], "");
    assert!(
        hello["settings"]["extensions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e == "ZIP")
    );
    core.update_settings(&serde_json::json!({"general": {"language": "fa"}}))
        .unwrap();
    let hello_fa = core
        .handle(
            serde_json::json!({"id": "1b", "type": "hello", "protocol": 1, "browser": "chrome"}),
        )
        .await;
    assert_eq!(hello_fa["language"], "fa");

    let mut rx = core.subscribe();
    let url = server.url("/file/pkg.zip?size=200000&seed=5");
    let reply = core
        .handle(serde_json::json!({
            "id": "2", "type": "download", "url": url, "referrer": "https://example.com/page",
            "cookies": "session=abc", "userAgent": "TestBrowser/1.0", "filename": "pkg.zip",
            "fileSize": 200000, "method": "GET", "source": "capture",
        }))
        .await;
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(reply["accepted"], true);
    let id = reply["downloadId"].as_str().unwrap().to_string();
    let path = wait_completed(&mut rx, &id).await;
    assert_eq!(sha256_file(&path), expected_sha256(5, 200_000));
    // Browser context is forwarded to the server.
    let log = server.stats().requests;
    assert!(
        log.iter()
            .all(|r| r.cookie.as_deref() == Some("session=abc"))
    );
    assert!(
        log.iter()
            .all(|r| r.referer.as_deref() == Some("https://example.com/page"))
    );
    assert!(
        log.iter()
            .all(|r| r.user_agent.as_deref() == Some("TestBrowser/1.0"))
    );

    let batch = core
        .handle(serde_json::json!({"id": "3", "type": "batch", "pageUrl": "https://example.com", "title": "t",
            "kind": "links", "items": [{"url": "https://example.com/a.zip"}, {"url": "https://example.com/b.pdf"}]}))
        .await;
    assert_eq!(batch["count"], 2);
    let unknown = core
        .handle(serde_json::json!({"id": "4", "type": "nope"}))
        .await;
    assert_eq!(unknown["ok"], false);
    assert_eq!(unknown["error"]["code"], "bad_request");
}

/// "Capture only with the key" (#191): the hello reply carries it, an extension that knows it
/// says how it decided, and a capture from an older extension (which takes every download) stays
/// in the browser. "Download with Prism" is the user's own pick and is never turned away.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hold_to_capture_leaves_an_older_extensions_captures_to_the_browser() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let hello = |id: &str| serde_json::json!({"id": id, "type": "hello", "protocol": 1, "browser": "chrome"});
    assert_eq!(
        core.handle(hello("1")).await["settings"]["holdToCapture"],
        false
    );
    core.update_settings(&serde_json::json!({"capture": {"holdToCapture": true}}))
        .unwrap();
    assert_eq!(
        core.handle(hello("2")).await["settings"]["holdToCapture"],
        true
    );

    let url = server.url("/file/pkg.zip?size=1000&seed=1");
    let download = |id: &str, extra: serde_json::Value| {
        let mut m = serde_json::json!({"id": id, "type": "download", "url": url, "method": "GET", "filename": "pkg.zip"});
        for (k, v) in extra.as_object().unwrap() {
            m[k] = v.clone();
        }
        m
    };
    // 1.3.x: no holdToCapture field.
    let old = core
        .handle(download("3", serde_json::json!({"source": "capture"})))
        .await;
    assert_eq!(old["ok"], true, "{old}");
    assert_eq!(old["accepted"], false);
    assert_eq!(old["reason"], "holdToCapture");
    // 1.4.0 with the key held: taken.
    let held = core
        .handle(download(
            "4",
            serde_json::json!({"source": "capture", "holdToCapture": true}),
        ))
        .await;
    assert_eq!(held["accepted"], true, "{held}");
    // The context menu is never turned away.
    let menu = core
        .handle(download("5", serde_json::json!({"source": "contextMenu"})))
        .await;
    assert_eq!(menu["accepted"], true, "{menu}");
    // With no key there is nothing to hold: the setting is off.
    core.update_settings(&serde_json::json!({"capture": {"bypassKey": "none"}}))
        .unwrap();
    let no_key = core
        .handle(download("6", serde_json::json!({"source": "capture"})))
        .await;
    assert_eq!(no_key["accepted"], true, "{no_key}");
    core.shutdown().await;
}

/// Picking a quality from the video panel (a sniffed stream or a probed format) must open the
/// same "Download File" dialog other captures do, not start downloading on its own — the user
/// may want to rename the file or change where it saves first.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn video_quality_pick_opens_a_capture_dialog_instead_of_starting() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    core.update_settings(&serde_json::json!({"general": {"showCaptureDialog": true}}))
        .unwrap();
    let mut rx = core.subscribe();
    let url = server.url("/file/clip.mp4?size=1000");
    let reply = core
        .handle(serde_json::json!({
            "id": "1", "type": "video", "pageUrl": "https://example.com/watch",
            "streams": [{"url": url, "kind": "direct", "quality": "720p"}],
        }))
        .await;
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(reply["accepted"], true);
    let info = wait_event(&mut rx, 5, |ev| match ev {
        CoreEvent::CaptureRequested(info) => Some(info.clone()),
        _ => None,
    })
    .await;
    // Pending confirmation, not an in-progress download.
    assert!(core.pending_capture(&info.id).is_some());
    assert!(core.item(&info.id).is_none());
    // Confirming it starts the download, same as any other capture.
    let decision = CaptureDecision {
        id: info.id,
        mode: StartMode::Now,
        ..Default::default()
    };
    assert!(core.confirm_capture(decision).is_ok());
}

/// A format picked in the video menu of a site Prism reads (YouTube and the like) opens the
/// Download video window with that quality picked ("Only a part", the folder, the options are
/// there), not the plain file dialog; the download keeps the tab's session (cookies, user agent).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_picked_video_format_opens_the_video_window_with_it_picked() {
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    core.update_settings(&serde_json::json!({"general": {"showCaptureDialog": true}}))
        .unwrap();
    let mut rx = core.subscribe();
    let page = "https://www.youtube.com/watch?v=jNQXAC9IVRw";
    let reply = core
        .handle(serde_json::json!({
            "id": "1", "type": "video", "pageUrl": page, "title": "Me at the zoo",
            "formatId": "v720", "formatLabel": "720p", "streams": [],
            "cookies": "PREF=1", "userAgent": "test UA",
        }))
        .await;
    assert_eq!(reply["accepted"], true, "{reply}");
    let v = wait_event(&mut rx, 5, |ev| match ev {
        CoreEvent::VideoRequested(v) => Some(v.clone()),
        CoreEvent::CaptureRequested(_) => panic!("the plain file dialog opened"),
        _ => None,
    })
    .await;
    assert_eq!(v.page_url, page);
    assert_eq!(v.title.as_deref(), Some("Me at the zoo"));
    assert_eq!(v.preselected.as_deref(), Some("v720"));
    assert_eq!(reply["downloadId"], v.id.as_str());
    assert!(
        core.bootstrap().items.is_empty(),
        "nothing starts before the window"
    );
    // The session stays in the core: the window's copy has none.
    let shown = serde_json::to_value(core.pending_video(&v.id).unwrap()).unwrap();
    assert!(shown.get("browser").is_none(), "{shown}");
    // Confirmed in the window (which sends no context): the tab's cookies come along.
    let decision: VideoDecision = serde_json::from_value(serde_json::json!({
        "captureId": v.id, "pageUrl": page, "title": "Me at the zoo",
        "choice": {"id": "v720", "kind": "video", "label": "720p", "subLabel": "", "container": "mp4", "height": 720},
        "options": {"container": "mp4"},
        "mode": {"type": "later"},
    }))
    .unwrap();
    let items = core.confirm_video(decision).unwrap();
    assert_eq!(items.len(), 1);
    let item = &items[0];
    assert_eq!(item.kind, ItemKind::Video);
    let request = item.request.clone().unwrap();
    assert_eq!(request["pageUrl"], page);
    assert_eq!(request["choice"]["id"], "v720");
    assert_eq!(request["context"]["cookies"], "PREF=1");
    assert_eq!(request["context"]["userAgent"], "test UA");
    assert!(
        core.pending_video(&v.id).is_none(),
        "the request is used up"
    );
}

/// With "Show the Download File dialog" off, a format picked in the video menu starts right away,
/// as before.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_picked_video_format_starts_right_away_without_the_confirmation() {
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    core.update_settings(&serde_json::json!({"general": {"showCaptureDialog": false}, "downloads": {"autoStart": false}}))
        .unwrap();
    let mut rx = core.subscribe();
    let page = "https://www.youtube.com/watch?v=jNQXAC9IVRw";
    let reply = core
        .handle(serde_json::json!({
            "id": "1", "type": "video", "pageUrl": page, "title": "Me at the zoo",
            "formatId": "best", "formatLabel": "Best quality", "streams": [],
            "cookies": "PREF=1", "userAgent": "test UA",
        }))
        .await;
    assert_eq!(reply["accepted"], true, "{reply}");
    let items = core.bootstrap().items;
    assert_eq!(items.len(), 1, "added at once");
    assert_eq!(items[0].kind, ItemKind::Video);
    assert_eq!(
        items[0].request.as_ref().unwrap()["context"]["cookies"],
        "PREF=1"
    );
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    while let Ok(ev) = rx.try_recv() {
        assert!(
            !matches!(
                ev,
                CoreEvent::VideoRequested(_) | CoreEvent::CaptureRequested(_)
            ),
            "no window: {ev:?}"
        );
    }
}

/// A sniffed HLS stream's qualities are listed for the page menu, and the one picked there is the
/// one downloaded, under the name and overwrite choice made in the "Download File" dialog.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_quality_picked_from_a_stream_downloads_that_variant() {
    let fixture = HlsFixture::synthetic(3, 4, 20_000, 7);
    let server = TestServer::start(ServerConfig {
        hls: Some(fixture.clone()),
        ..Default::default()
    })
    .await
    .unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    // The fixture's segments are not real video: kept as downloaded (no ffmpeg remux).
    core.update_settings(&serde_json::json!({
        "general": {"showCaptureDialog": true},
        "video": {"ffmpegPath": tmp.path().join("no-ffmpeg.exe")},
    }))
    .unwrap();
    let master = server.url("/hls/master.m3u8");

    let reply = core
        .handle(serde_json::json!({
            "id": "1", "type": "probeStream", "url": master, "kind": "hls",
            "pageUrl": "https://example.com/watch", "userAgent": "test",
        }))
        .await;
    assert_eq!(reply["ok"], true, "{reply}");
    let listed: Vec<(u64, u64)> = reply["variants"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| (v["index"].as_u64().unwrap(), v["height"].as_u64().unwrap()))
        .collect();
    assert_eq!(listed, [(0, 360), (1, 720), (2, 1080)]);

    // A file of the chosen name already exists: the dialog says to overwrite it.
    let dl = tmp.path().join("dl");
    std::fs::create_dir_all(&dl).unwrap();
    std::fs::write(dl.join("Picked.ts"), b"old").unwrap();
    server.reset_stats();
    let mut rx = core.subscribe();
    let reply = core
        .handle(serde_json::json!({
            "id": "2", "type": "video", "pageUrl": "https://example.com/watch", "title": "Clip",
            "streams": [{"url": master, "kind": "hls", "variantIndex": 1}],
        }))
        .await;
    assert_eq!(reply["accepted"], true, "{reply}");
    let info = wait_event(&mut rx, 5, |ev| match ev {
        CoreEvent::CaptureRequested(info) => Some(info.clone()),
        _ => None,
    })
    .await;
    let item = core
        .confirm_capture(CaptureDecision {
            id: info.id,
            file_name: Some("Picked.ts".into()),
            save_dir: Some(dl.clone()),
            conflict: Some(ConflictAction::Overwrite),
            mode: StartMode::Now,
            ..Default::default()
        })
        .unwrap();
    let path = wait_completed(&mut rx, &item.id).await;
    assert_eq!(path, dl.join("Picked.ts"));
    assert_eq!(
        sha256_file(&path),
        sha256_hex(&fixture.expected_variant_bytes(1))
    );
    let stats = server.stats();
    assert!(stats.requests_to("/hls/v1/") > 0);
    assert_eq!(stats.requests_to("/hls/v0/"), 0);
    assert_eq!(stats.requests_to("/hls/v2/"), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn trash_restore_and_permanent_delete() {
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let items = core
        .add_items(
            vec![NewItem {
                url: "https://example.invalid/a.zip".into(),
                ..Default::default()
            }],
            StartMode::Later,
        )
        .unwrap();
    let id = items[0].id.clone();
    core.delete_items(std::slice::from_ref(&id), false, false)
        .await
        .unwrap();
    assert!(core.item(&id).unwrap().trashed);
    core.restore_items(std::slice::from_ref(&id));
    assert!(!core.item(&id).unwrap().trashed);
    core.delete_items(std::slice::from_ref(&id), false, true)
        .await
        .unwrap();
    assert!(core.item(&id).is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn downloads_continue_after_restart_for_update() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let size: u64 = 6 << 20;
    let url = server.url(&format!(
        "/file/upd.bin?size={size}&seed=14&throttle=524288"
    ));
    let (running, idle) = {
        let core = core_in(tmp.path()).await;
        let running = core
            .add_items(
                vec![NewItem {
                    url,
                    ..Default::default()
                }],
                StartMode::Now,
            )
            .unwrap()[0]
            .id
            .clone();
        let idle = core
            .add_items(
                vec![NewItem {
                    url: "https://example.invalid/later.zip".into(),
                    ..Default::default()
                }],
                StartMode::Later,
            )
            .unwrap()[0]
            .id
            .clone();
        tokio::time::sleep(Duration::from_millis(1500)).await;
        core.shutdown_for_restart().await;
        (running, idle)
    };
    // New version starts: the running download continues by itself, the idle one doesn't.
    let core = core_in(tmp.path()).await;
    let mut rx = core.subscribe();
    let item = core.item(&running).unwrap();
    assert_ne!(
        item.status,
        Status::Paused,
        "should continue without a click"
    );
    let path = wait_completed(&mut rx, &running).await;
    assert_eq!(sha256_file(&path), expected_sha256(14, size));
    assert_ne!(core.item(&idle).unwrap().status, Status::Downloading);
    // A normal restart afterwards doesn't start anything again.
    assert!(
        !tmp.path()
            .join("data")
            .join("resume-after-restart.json")
            .exists()
    );
}

/// Four downloads in a queue that runs three at a time, then Prism closes: the id of the one
/// that was waiting.
async fn close_with_one_waiting(
    dir: &Path,
    server: &TestServer,
    continue_on_start: bool,
) -> String {
    let core = core_in(dir).await;
    core.update_settings(&serde_json::json!({"downloads": {"continueOnStart": continue_on_start}}))
        .unwrap();
    let items = core
        .add_items(
            (0..4)
                .map(|i| NewItem {
                    url: server.url(&format!(
                        "/file/q{i}.bin?size={}&seed=3{i}&throttle=65536",
                        4 << 20
                    )),
                    ..Default::default()
                })
                .collect(),
            StartMode::Queue("main".into()),
        )
        .unwrap();
    core.start_queue("main");
    tokio::time::sleep(Duration::from_millis(800)).await;
    let waiting: Vec<String> = items
        .iter()
        .filter(|i| core.item(&i.id).unwrap().status == Status::Queued)
        .map(|i| i.id.clone())
        .collect();
    assert_eq!(waiting.len(), 1, "three run, one waits");
    core.shutdown().await;
    waiting[0].clone()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn waiting_downloads_continue_on_start_only_when_asked() {
    // #213: "Continue downloads when Prism starts".
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    // Off (the default): the waiting one starts paused, like everything else.
    let tmp = tempfile::tempdir().unwrap();
    let waiting = close_with_one_waiting(tmp.path(), &server, false).await;
    let core = core_in(tmp.path()).await;
    assert_eq!(core.item(&waiting).unwrap().status, Status::Paused);
    core.shutdown().await;
    // On: it goes back to its queue, which may already have started it (the three others were
    // paused, so the queue has room).
    let tmp = tempfile::tempdir().unwrap();
    let waiting = close_with_one_waiting(tmp.path(), &server, true).await;
    let core = core_in(tmp.path()).await;
    let status = core.item(&waiting).unwrap().status;
    assert!(
        status == Status::Queued || status.is_active() || status == Status::Completed,
        "{status:?}"
    );
    core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn running_download_survives_trash_and_restore() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let size: u64 = 6 << 20;
    let url = server.url(&format!(
        "/file/trash.bin?size={size}&seed=12&throttle=524288"
    ));
    let items = core
        .add_items(
            vec![NewItem {
                url,
                ..Default::default()
            }],
            StartMode::Now,
        )
        .unwrap();
    let id = items[0].id.clone();
    wait_downloaded(&core, &id, 512 * 1024).await;
    // Trash it while it is downloading: the job pauses (not cancels) and keeps its resume point.
    core.delete_items(std::slice::from_ref(&id), false, false)
        .await
        .unwrap();
    let item = wait_paused(&core, &id).await;
    assert!(item.trashed);
    assert!(item.downloaded > 0, "trashing must keep the resume point");
    let before = item.downloaded;
    // Restore and continue: same file, not restarted.
    core.restore_items(std::slice::from_ref(&id));
    assert!(!core.item(&id).unwrap().trashed);
    server.reset_stats();
    let mut rx = core.subscribe();
    core.start_items(std::slice::from_ref(&id));
    let path = wait_completed(&mut rx, &id).await;
    assert_eq!(path.file_name().unwrap(), "trash.bin");
    assert_eq!(sha256_file(&path), expected_sha256(12, size));
    let resent: u64 = server
        .stats()
        .connections
        .iter()
        .map(|c| c.bytes_sent)
        .sum();
    assert!(
        resent < size - before / 2,
        "resent {resent} bytes, had {before}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn removing_an_unfinished_download_removes_its_partial_file() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let size: u64 = 6 << 20;
    let url = server.url(&format!(
        "/file/gone.bin?size={size}&seed=13&throttle=524288"
    ));
    let id = core
        .add_items(
            vec![NewItem {
                url,
                ..Default::default()
            }],
            StartMode::Now,
        )
        .unwrap()[0]
        .id
        .clone();
    wait_downloaded(&core, &id, 512 * 1024).await;
    core.pause_items(std::slice::from_ref(&id));
    wait_paused(&core, &id).await;
    let part = tmp.path().join("dl").join("gone.bin.prismpart");
    assert!(part.exists(), "partial file expected at {}", part.display());
    // Trash, then empty the trash ("delete files" not ticked).
    core.delete_items(std::slice::from_ref(&id), false, false)
        .await
        .unwrap();
    assert!(
        part.exists(),
        "the trash keeps the partial file for restoring"
    );
    core.empty_trash().await.unwrap();
    assert!(core.item(&id).is_none());
    assert!(
        !part.exists(),
        "an unfinished download's partial file must not be left behind"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn batch_pattern_expands() {
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let batch = core
        .batch_from_pattern("https://example.com/file[01-12].zip")
        .unwrap();
    assert_eq!(batch.entries.len(), 12);
    assert_eq!(batch.entries[0].file_name, "file01.zip");
    assert_eq!(batch.entries[0].category, "compressed");
}

#[tokio::test]
async fn stale_extension_reminder_follows_the_install_type() {
    let tmp = tempfile::tempdir().unwrap();
    // As Prism 1.0.6 left it: the version alone.
    std::fs::create_dir_all(tmp.path().join("data")).unwrap();
    std::fs::write(tmp.path().join("data").join("extension-version"), "1.0.0").unwrap();
    let core = core_in(tmp.path()).await;
    assert_eq!(core.extension_version().as_deref(), Some("1.0.0"));
    assert_eq!(core.extension_install_type(), None);
    assert!(core.extension_outdated());

    let hello = |version: &str, kind: Option<&str>| {
        let mut m = serde_json::json!({"id": "1", "type": "hello", "protocol": 1, "version": version, "browser": "chrome"});
        if let Some(k) = kind {
            m["installType"] = serde_json::json!(k);
        }
        m
    };
    // From a store or by policy: the browser updates it by itself (later than the app).
    for kind in ["normal", "admin"] {
        assert_eq!(core.handle(hello("1.0.0", Some(kind))).await["ok"], true);
        assert!(!core.extension_outdated(), "{kind}");
    }
    // Loaded unpacked, or an extension that doesn't say (before 1.0.7): it has to be reloaded.
    core.handle(hello("1.0.0", Some("development"))).await;
    assert!(core.extension_outdated());
    core.handle(hello("1.0.0", None)).await;
    assert_eq!(core.extension_install_type(), None);
    assert!(core.extension_outdated());
    // The app's own version is never outdated; what was seen last is kept across a restart.
    core.handle(hello(prism_core::APP_VERSION, Some("development")))
        .await;
    assert!(!core.extension_outdated());
    core.shutdown().await;
    let core = core_in(tmp.path()).await;
    assert_eq!(
        core.extension_version().as_deref(),
        Some(prism_core::APP_VERSION)
    );
    assert_eq!(
        core.extension_install_type().as_deref(),
        Some("development")
    );
    core.shutdown().await;
}

/// "Ask before adding copied links" off: copied file links go into the list as "Download
/// later" items, nothing starts and no window opens.
#[tokio::test]
async fn copied_links_go_quietly_into_the_list() {
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let mut rx = core.subscribe();
    let urls = [
        "https://example.invalid/files/a.zip".to_string(),
        "https://example.invalid/b.iso".to_string(),
    ];
    let items = core.add_copied_links(&urls).unwrap();
    let names: Vec<_> = items.iter().map(|i| i.file_name.as_str()).collect();
    assert_eq!(names, ["a.zip", "b.iso"]);
    for i in &items {
        let now = core.item(&i.id).unwrap();
        assert!(
            !now.status.is_active() && now.status != Status::Queued,
            "{:?}",
            now.status
        );
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    while let Ok(ev) = rx.try_recv() {
        assert!(
            !matches!(
                ev,
                CoreEvent::CaptureRequested(_) | CoreEvent::BatchRequested(_)
            ),
            "no window may open: {ev:?}"
        );
    }
    core.shutdown().await;
}

/// #14 (softpedia.com): a browser download behind a bot check, or answered with a web page
/// instead of the `.exe`, is left to the browser (`accepted: false`: the extension lets the
/// browser carry on) and nothing is added; so is one the page makes in the browser (wormhole.app's
/// service worker), which Prism gets a 404 for. A normal one is taken over as before, and the
/// Download File dialog already knows the size from that first try.
#[tokio::test]
async fn browser_downloads_only_a_browser_can_get_are_left_to_it() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let mut rx = core.subscribe();
    let msg = |url: String, name: &str| {
        serde_json::json!({
            "id": "1", "type": "download", "url": url, "filename": name,
            "cookies": "cf_clearance=x", "userAgent": "TestBrowser/1.0", "method": "GET", "source": "capture",
        })
    };
    for dialog in [false, true] {
        core.update_settings(&serde_json::json!({"general": {"showCaptureDialog": dialog}}))
            .unwrap();
        for (url, name) in [
            (server.url("/challenge"), "Nero-7.11.10.0.exe"),
            (
                server.url("/file/x?size=11389&seed=1&type=text/html"),
                "Visual_Paradigm.exe",
            ),
            // A plain 403 for a link the browser itself just got: only the browser is let in.
            (server.url("/status/403"), "Nero-8.3.2.1.exe"),
            // Nothing there for Prism: the file is made in the browser, or the link was used up.
            (server.url("/status/404"), "Wormhole.zip"),
            (server.url("/status/410"), "once.zip"),
        ] {
            let reply = core.handle(msg(url, name)).await;
            assert_eq!(reply["ok"], true, "{reply}");
            assert_eq!(reply["accepted"], false, "{name}: {reply}");
        }
    }
    assert!(core.bootstrap().items.is_empty(), "nothing added");
    let mut left = 0;
    while let Ok(ev) = rx.try_recv() {
        assert!(
            !matches!(ev, CoreEvent::CaptureRequested(_)),
            "no Download File window"
        );
        if matches!(ev, CoreEvent::LeftToBrowser { .. }) {
            left += 1;
        }
    }
    assert_eq!(left, 10);

    // "Download with Prism" has no browser download to keep: the dialog explains the 404.
    let mut menu = msg(server.url("/status/404"), "gone.zip");
    menu["source"] = "contextMenu".into();
    let reply = core.handle(menu).await;
    assert_eq!(reply["accepted"], true, "{reply}");

    // A normal download: taken over, and the dialog has the size right away.
    let url = server.url("/file/pkg.zip?size=200000&seed=5");
    let reply = core.handle(msg(url, "pkg.zip")).await;
    assert_eq!(reply["accepted"], true, "{reply}");
    let info = core
        .pending_capture(reply["downloadId"].as_str().unwrap())
        .unwrap();
    assert!(!info.probing);
    assert_eq!(info.size, Some(200_000));
    core.shutdown().await;
}

/// #426: Firefox doesn't always tell the extension a download's size, so the app checks "Minimum
/// size" too, once it has tried the link.
#[tokio::test]
async fn small_browser_downloads_stay_in_the_browser() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    core.update_settings(&serde_json::json!({"capture": {"minSizeKb": 60 * 1024}}))
        .unwrap();
    let msg = |size: u64, source: &str| {
        let url = server.url(&format!("/file/a{size}.zip?size={size}&seed=1&throttle=1M"));
        serde_json::json!({
            "id": "1", "type": "download", "url": url, "filename": "a.zip",
            "method": "GET", "source": source,
        })
    };
    let small = core.handle(msg(5 << 20, "capture")).await;
    assert_eq!(small["ok"], true, "{small}");
    assert_eq!(small["accepted"], false, "{small}");
    assert!(core.bootstrap().items.is_empty(), "nothing added");
    // Large enough, and "Download with Prism" on a small file: taken.
    let large = core.handle(msg(61 << 20, "capture")).await;
    assert_eq!(large["accepted"], true, "{large}");
    let asked = core.handle(msg(5 << 20, "contextMenu")).await;
    assert_eq!(asked["accepted"], true, "{asked}");
    core.shutdown().await;
}

/// #440: a list of links asks their servers for the sizes the page didn't give; the size comes
/// along to the download. #443: adding makes a sound, once for the whole list, when it's on.
#[tokio::test]
async fn links_added_together_show_their_sizes() {
    use prism_core::events::BatchEntry;
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let one = server.url("/file/one.zip?size=70000&seed=1");
    let two = server.url("/file/two.bin?size=90000&seed=2");
    let gone = server.url("/status/404");
    let entry = |url: &str, size| BatchEntry {
        url: url.into(),
        size,
        ..Default::default()
    };
    let video = "https://www.youtube.com/watch?v=aaaaaaaaaaa";
    let batch = core.open_batch(
        "Links".into(),
        None,
        vec![
            entry(&one, None),
            entry(&two, Some(5)),
            entry(&gone, None),
            entry(video, None),
        ],
    );
    assert_eq!(core.batch_link_size(&batch.id, &one).await, Some(70_000));
    // What the page said stays; a server that has nothing, a video's page and an address that
    // isn't in the list say nothing.
    assert_eq!(core.batch_link_size(&batch.id, &two).await, Some(5));
    assert_eq!(core.batch_link_size(&batch.id, &gone).await, None);
    assert_eq!(core.batch_link_size(&batch.id, video).await, None);
    let other = server.url("/file/other.bin?size=1&seed=1");
    assert_eq!(core.batch_link_size(&batch.id, &other).await, None);
    assert_eq!(core.batch_link_size("gone", &one).await, None);

    core.update_settings(&serde_json::json!({"sounds": {"onAdded": true}}))
        .unwrap();
    let mut rx = core.subscribe();
    let items = core
        .confirm_batch(prism_core::manager::BatchDecision {
            id: batch.id.clone(),
            urls: vec![one.clone(), two.clone()],
            save_dir: None,
            mode: StartMode::Later,
            names: Default::default(),
        })
        .unwrap();
    assert_eq!(
        items.iter().find(|i| i.url == one).unwrap().size,
        Some(70_000)
    );
    let mut sounds = 0;
    while let Ok(e) = rx.try_recv() {
        if matches!(&e, CoreEvent::PlaySound { kind } if kind == "added") {
            sounds += 1;
        }
    }
    assert_eq!(sounds, 1);
    core.shutdown().await;
}

/// Settings › General › "Remove downloads whose files were deleted" (like ABDM): off by default;
/// when on, a finished download whose file was deleted leaves the list, while one whose whole
/// folder is gone (an unplugged drive) and one whose file is still there stay.
#[tokio::test]
async fn downloads_whose_files_were_deleted_leave_the_list_when_asked() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let drive = tmp.path().join("usb");
    let new = |name: &str, dir: Option<PathBuf>| NewItem {
        url: server.url(&format!("/file/{name}?size=4000&seed=2")),
        save_dir: dir,
        ..Default::default()
    };
    let items = core
        .add_items(
            vec![
                new("deleted.bin", None),
                new("kept.bin", None),
                new("on-usb.bin", Some(drive.clone())),
            ],
            StartMode::Now,
        )
        .unwrap();
    // All three finish (in any order).
    let paths: Vec<PathBuf> = tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            let now: Vec<DownloadItem> = items.iter().map(|i| core.item(&i.id).unwrap()).collect();
            if now.iter().all(|i| i.status == Status::Completed) {
                break now.iter().map(|i| i.path()).collect();
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the downloads finish");
    std::fs::remove_file(&paths[0]).unwrap();
    std::fs::remove_dir_all(&drive).unwrap();

    // #225: the list marks the deleted one as missing; the one on the unplugged drive isn't.
    assert_eq!(core.missing_files(), vec![items[0].id.clone()]);

    assert_eq!(core.remove_deleted_files().await, 0, "off by default");
    assert_eq!(core.bootstrap().items.len(), 3);

    core.update_settings(&serde_json::json!({"general": {"removeDeletedFiles": true}}))
        .unwrap();
    assert_eq!(core.remove_deleted_files().await, 1);
    let left: Vec<String> = core
        .bootstrap()
        .items
        .into_iter()
        .map(|i| i.file_name)
        .collect();
    assert_eq!(left.len(), 2, "{left:?}");
    assert!(left.contains(&"kept.bin".to_string()) && left.contains(&"on-usb.bin".to_string()));
    assert!(paths[1].exists(), "files are never touched");
    core.shutdown().await;
}

/// A tiny but well-formed `.torrent` file (one 3-byte file).
fn tiny_torrent() -> Vec<u8> {
    let mut t = b"d8:announce20:http://tracker.test/4:infod6:lengthi3e4:name5:a.txt12:piece lengthi16384e6:pieces20:".to_vec();
    t.extend_from_slice(&[7u8; 20]);
    t.extend_from_slice(b"ee");
    t
}

/// A site that hands out its `.torrent` file only with the visitor's cookie (else a web page),
/// and a "`.torrent`" link that is really a page.
async fn torrent_site() -> String {
    use axum::{Router, http::HeaderMap, response::Html, response::IntoResponse, routing::get};
    let torrent = tiny_torrent();
    let app = Router::new()
        .route(
            "/dl/movie.torrent",
            get(move |headers: HeaderMap| async move {
                let cookie = headers
                    .get("cookie")
                    .and_then(|c| c.to_str().ok())
                    .unwrap_or("");
                if cookie.contains("session=ok") {
                    ([("content-type", "application/x-bittorrent")], torrent).into_response()
                } else {
                    Html("<html>Please log in</html>").into_response()
                }
            }),
        )
        .route(
            "/page/fake.torrent",
            get(|| async { Html("<html>not a torrent</html>") }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}")
}

/// #20: a browser download of a link to a `.torrent` file failed with "missing torrent source".
/// Now Prism fetches the `.torrent` file with the browser's cookies and opens "Add torrent"; a
/// link that turns out to be a page is downloaded as a plain file; with the Download File dialog
/// off the torrent goes straight into the list.
#[tokio::test]
async fn a_browser_link_to_a_torrent_file_opens_add_torrent() {
    let site = torrent_site().await;
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    core.update_settings(&serde_json::json!({"general": {"showCaptureDialog": true}}))
        .unwrap();
    let mut rx = core.subscribe();
    let msg = |url: String, name: &str| {
        serde_json::json!({
            "id": "1", "type": "download", "url": url, "filename": name, "cookies": "session=ok",
            "referrer": "https://site.test/page", "userAgent": "TestBrowser/1.0", "method": "GET",
        })
    };

    let reply = core
        .handle(msg(
            format!("{site}/dl/movie.torrent"),
            "Movie Pack.torrent",
        ))
        .await;
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(reply["accepted"], true, "{reply}");
    let path = wait_event(&mut rx, 10, |ev| match ev {
        CoreEvent::OpenTorrent { source } => Some(source.clone()),
        CoreEvent::CaptureRequested(c) => panic!("no Download File window: {c:?}"),
        _ => None,
    })
    .await;
    assert!(path.ends_with("Movie Pack.torrent"), "{path}");
    assert_eq!(
        std::fs::read(&path).unwrap(),
        tiny_torrent(),
        "fetched with the cookie"
    );
    assert!(
        core.bootstrap().items.is_empty(),
        "nothing added before Add torrent"
    );

    // A ".torrent" link that is really a web page: the usual Download File dialog, as a file.
    let reply = core
        .handle(msg(format!("{site}/page/fake.torrent"), "fake.torrent"))
        .await;
    assert_eq!(reply["accepted"], true, "{reply}");
    let info = wait_event(&mut rx, 10, |ev| match ev {
        CoreEvent::CaptureRequested(c) => Some(c.clone()),
        CoreEvent::OpenTorrent { .. } => panic!("not a torrent"),
        _ => None,
    })
    .await;
    assert_eq!(info.kind, ItemKind::Http);
    assert_eq!(info.file_name, "fake.torrent");

    // Dialog off: the torrent itself goes into the list, with the fetched .torrent inside.
    core.update_settings(&serde_json::json!({
        "general": {"showCaptureDialog": false}, "downloads": {"autoStart": false}
    }))
    .unwrap();
    core.handle(msg(
        format!("{site}/dl/movie.torrent"),
        "Movie Pack.torrent",
    ))
    .await;
    let item = wait_event(&mut rx, 10, |ev| match ev {
        CoreEvent::ItemsAdded(items) => items.first().cloned(),
        _ => None,
    })
    .await;
    assert_eq!(item.kind, ItemKind::Torrent);
    assert_eq!(item.file_name, "Movie Pack");
    assert_eq!(item.status, Status::Idle);
    let source = &item.request.as_ref().unwrap()["source"];
    assert_eq!(source["type"], "file", "{source}");
    core.shutdown().await;
}

/// Torrent links that skip "Add torrent" still carry their torrent: a magnet copied with
/// "Ask before adding" on opens the window, and links added straight to the list (batches,
/// quiet copied links) let the torrent engine read the link itself.
#[tokio::test]
async fn torrent_links_always_have_a_torrent_source() {
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let mut rx = core.subscribe();
    let magnet = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=x";
    core.capture(
        NewItem {
            url: magnet.into(),
            ..Default::default()
        },
        CaptureSource::Clipboard,
    );
    let source = wait_event(&mut rx, 10, |ev| match ev {
        CoreEvent::OpenTorrent { source } => Some(source.clone()),
        _ => None,
    })
    .await;
    assert_eq!(source, magnet);

    let url = "https://example.invalid/files/linux.iso.torrent";
    let items = core
        .add_items(
            vec![NewItem {
                url: url.into(),
                ..Default::default()
            }],
            StartMode::Later,
        )
        .unwrap();
    assert_eq!(items[0].kind, ItemKind::Torrent);
    assert_eq!(
        items[0].request.as_ref().unwrap()["source"],
        serde_json::json!({"type": "url", "value": url})
    );
    core.shutdown().await;
}

type Seen<T> = std::sync::Arc<std::sync::Mutex<Vec<T>>>;

/// A Hugging Face lookalike: the model API, `/resolve/` links that need the token and redirect
/// to a "CDN" on another server (signed links, ranges), and what each side was sent.
struct HubSite {
    hub: String,
    /// Authorization headers the hub's `/resolve/` links got.
    hub_auth: Seen<Option<String>>,
    /// Whether each request the CDN got carried an Authorization header.
    cdn_auth: Seen<bool>,
    files: Vec<(String, Vec<u8>)>,
}

fn ranged(data: &[u8], headers: &axum::http::HeaderMap) -> axum::response::Response {
    use axum::{http::StatusCode, response::IntoResponse};
    let total = data.len();
    let range = headers
        .get("range")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("bytes="))
        .and_then(|v| v.split_once('-'))
        .map(|(a, b)| {
            let a: usize = a.parse().unwrap_or(0);
            let b = b
                .parse::<usize>()
                .map(|b| b.min(total - 1))
                .unwrap_or(total - 1);
            (a, b)
        });
    match range {
        Some((a, b)) if a <= b && a < total => (
            StatusCode::PARTIAL_CONTENT,
            [
                ("content-range", format!("bytes {a}-{b}/{total}")),
                ("accept-ranges", "bytes".to_string()),
                ("content-type", "application/octet-stream".to_string()),
            ],
            data[a..=b].to_vec(),
        )
            .into_response(),
        _ => (
            [
                ("accept-ranges", "bytes".to_string()),
                ("content-type", "application/octet-stream".to_string()),
            ],
            data.to_vec(),
        )
            .into_response(),
    }
}

async fn hub_site() -> HubSite {
    use axum::{
        Router,
        extract::Path as AxPath,
        http::{HeaderMap, StatusCode},
        response::IntoResponse,
        routing::get,
    };
    let blob = |n: usize, seed: u8| {
        (0..n)
            .map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed))
            .collect::<Vec<u8>>()
    };
    let files = vec![
        (
            "config.json".to_string(),
            br#"{"model_type":"llama"}"#.to_vec(),
        ),
        ("model-Q4_K_M.gguf".to_string(), blob(3 << 20, 7)),
        ("model-Q8_0.gguf".to_string(), blob(5 << 20, 9)),
    ];
    let by_name: std::sync::Arc<std::collections::HashMap<String, Vec<u8>>> =
        std::sync::Arc::new(files.iter().cloned().collect());

    // The CDN: ranges, no credentials needed.
    let cdn_auth: Seen<bool> = Default::default();
    let cdn_seen = cdn_auth.clone();
    let cdn = Router::new().route(
        "/blob/{name}",
        get(move |AxPath(name): AxPath<String>, headers: HeaderMap| {
            let files = by_name.clone();
            let seen = cdn_seen.clone();
            async move {
                seen.lock()
                    .unwrap()
                    .push(headers.contains_key("authorization"));
                match files.get(&name) {
                    Some(data) => ranged(data, &headers),
                    None => StatusCode::NOT_FOUND.into_response(),
                }
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let cdn_url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, cdn).await.unwrap() });

    // The hub: the model's file list and its /resolve/ links.
    let siblings: Vec<serde_json::Value> = files
        .iter()
        .map(|(name, data)| {
            if name.ends_with(".gguf") {
                serde_json::json!({"rfilename": name, "size": data.len(),
                    "lfs": {"sha256": sha256_hex(data), "size": data.len()}})
            } else {
                serde_json::json!({"rfilename": name, "size": data.len()})
            }
        })
        .collect();
    let info = serde_json::json!({"id": "owner/tiny-GGUF", "sha": "c0ffee", "gated": "auto",
        "downloads": 12, "likes": 3, "tags": ["gguf"], "siblings": siblings});
    let hub_auth: Seen<Option<String>> = Default::default();
    let seen = hub_auth.clone();
    let hub = Router::new()
        .route(
            "/api/models/owner/tiny-GGUF/revision/main",
            get(move |headers: HeaderMap| {
                let info = info.clone();
                async move {
                    match headers.get("authorization").and_then(|v| v.to_str().ok()) {
                        Some("Bearer hf_test") => axum::Json(info).into_response(),
                        Some(_) => (StatusCode::UNAUTHORIZED, "bad token").into_response(),
                        None => (
                            StatusCode::UNAUTHORIZED,
                            [("x-error-code", "GatedRepo")],
                            "gated",
                        )
                            .into_response(),
                    }
                }
            }),
        )
        .route(
            "/owner/tiny-GGUF/resolve/{rev}/{name}",
            get(
                move |AxPath((rev, name)): AxPath<(String, String)>, headers: HeaderMap| {
                    let seen = seen.clone();
                    let cdn_url = cdn_url.clone();
                    async move {
                        let auth = headers
                            .get("authorization")
                            .and_then(|v| v.to_str().ok())
                            .map(str::to_string);
                        seen.lock().unwrap().push(auth.clone());
                        if auth.as_deref() != Some("Bearer hf_test") || rev != "c0ffee" {
                            return (
                                StatusCode::UNAUTHORIZED,
                                [("x-error-code", "GatedRepo")],
                                "",
                            )
                                .into_response();
                        }
                        (
                            StatusCode::FOUND,
                            [(
                                "location",
                                format!("{cdn_url}/blob/{name}?Expires=9&Signature=x"),
                            )],
                        )
                            .into_response()
                    }
                },
            ),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let hub_url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, hub).await.unwrap() });
    HubSite {
        hub: hub_url,
        hub_auth,
        cdn_auth,
        files,
    }
}

/// #29: a gated model from Hugging Face. Without a token Prism says one is needed; with it the
/// suggested GGUF version goes into the "Hugging Face" queue, which starts, downloads every file
/// through the redirect (the token goes to the hub only, never to the CDN), checks the SHA-256
/// and then knows the files are there. A file whose SHA-256 doesn't match fails.
#[tokio::test]
async fn a_hugging_face_model_downloads_into_its_queue() {
    use prism_core::huggingface::{AddModel, RepoKind};
    let site = hub_site().await;
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    core.update_settings(&serde_json::json!({"huggingFace": {"endpoint": site.hub, "token": ""}}))
        .unwrap();
    // No token (unless the Hugging Face tools saved one on this machine).
    if prism_core::huggingface::token(&core.settings().hugging_face).is_none() {
        let err = core
            .hf_repo("owner/tiny-GGUF")
            .await
            .unwrap_err()
            .to_string();
        assert_eq!(err, "hf:needsToken");
    }
    core.update_settings(&serde_json::json!({"huggingFace": {"token": "hf_test"}}))
        .unwrap();
    let repo = core
        .hf_repo(&format!("{}/owner/tiny-GGUF", site.hub))
        .await
        .unwrap();
    assert_eq!(repo.sha, "c0ffee");
    assert!(repo.gated && repo.gguf);
    assert_eq!(repo.suggestion.variant.as_deref(), Some("Q4_K_M"));
    assert_eq!(repo.suggestion.files, vec!["model-Q4_K_M.gguf"]);
    let folder = PathBuf::from(&repo.folder);
    assert_eq!(
        folder,
        tmp.path().join("dl").join("Models").join("owner/tiny-GGUF")
    );

    let wanted: Vec<_> = repo
        .files
        .iter()
        .filter(|f| f.path != "model-Q8_0.gguf")
        .cloned()
        .collect();
    let mut rx = core.subscribe();
    let added = core
        .hf_add(AddModel {
            kind: RepoKind::Model,
            id: repo.id.clone(),
            sha: repo.sha.clone(),
            files: wanted,
            folder: folder.clone(),
            mode: None,
        })
        .unwrap();
    assert_eq!(added, 2);
    let queue = core
        .queues()
        .into_iter()
        .find(|q| q.id == "huggingface")
        .expect("queue made");
    assert_eq!(
        (queue.name.as_str(), queue.max_concurrent),
        ("Hugging Face", 2)
    );
    let items = core.bootstrap().items;
    assert_eq!(items.len(), 2);
    assert!(
        items
            .iter()
            .all(|i| i.queue_id.as_deref() == Some("huggingface"))
    );
    let mut done = 0;
    wait_event(&mut rx, 60, |ev| match ev {
        CoreEvent::Completed(_) => {
            done += 1;
            (done == 2).then_some(())
        }
        CoreEvent::Failed(item) => panic!("failed: {:?}", item.error),
        _ => None,
    })
    .await;
    for (name, data) in &site.files[..2] {
        assert_eq!(&std::fs::read(folder.join(name)).unwrap(), data, "{name}");
    }
    let cdn = site.cdn_auth.lock().unwrap().clone();
    assert!(cdn.len() >= 2, "{cdn:?}");
    assert!(
        cdn.iter().all(|a| !a),
        "the token never reaches the CDN: {cdn:?}"
    );
    assert!(
        site.hub_auth
            .lock()
            .unwrap()
            .iter()
            .all(|a| a.as_deref() == Some("Bearer hf_test")),
        "the hub's links get the token"
    );
    let item = core
        .bootstrap()
        .items
        .into_iter()
        .find(|i| i.file_name == "model-Q4_K_M.gguf")
        .unwrap();
    assert!(
        item.request
            .as_ref()
            .is_some_and(|r| !r.to_string().contains("hf_test")),
        "the token isn't stored"
    );

    // The window now knows what's there.
    let present = core.hf_present(RepoKind::Model, &repo.id, &repo.sha, &folder, &repo.files);
    assert_eq!(present.listed.len(), 2, "{present:?}");
    core.delete_items(
        &core
            .bootstrap()
            .items
            .iter()
            .map(|i| i.id.clone())
            .collect::<Vec<_>>(),
        false,
        true,
    )
    .await
    .unwrap();
    let present = core.hf_present(RepoKind::Model, &repo.id, &repo.sha, &folder, &repo.files);
    assert_eq!(present.on_disk.len(), 2, "{present:?}");

    // A file that doesn't match its SHA-256 fails instead of passing as the model.
    let mut bad = repo
        .files
        .iter()
        .find(|f| f.path == "model-Q8_0.gguf")
        .unwrap()
        .clone();
    bad.sha256 = Some("0".repeat(64));
    core.hf_add(AddModel {
        kind: RepoKind::Model,
        id: repo.id.clone(),
        sha: repo.sha.clone(),
        files: vec![bad],
        folder: folder.clone(),
        mode: Some(StartMode::Now),
    })
    .unwrap();
    wait_event(&mut rx, 60, |ev| match ev {
        CoreEvent::Failed(item) if item.file_name == "model-Q8_0.gguf" => Some(()),
        CoreEvent::Completed(item) if item.file_name == "model-Q8_0.gguf" => {
            panic!("a wrong file passed")
        }
        _ => None,
    })
    .await;
    core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_expired_link_is_refreshed_and_the_download_resumes_where_it_stopped() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let size = 24u64 << 20;
    let q = format!("size={size}&seed=70&throttle=4M");
    // A signed link that stops working 1.5 s after its first use (410 Gone).
    let url = server.url(&format!("/expiring/iso.bin?{q}&ttl_ms=1500"));
    let items = core
        .add_items(
            vec![NewItem {
                url,
                ..Default::default()
            }],
            StartMode::Now,
        )
        .unwrap();
    let id = &items[0].id;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    while core
        .item_details(id)
        .unwrap()
        .progress
        .map_or(0, |p| p.downloaded)
        < 4 << 20
    {
        assert!(tokio::time::Instant::now() < deadline, "no progress");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // Paused (sleep, a restart, a dropped network) until the link has expired.
    core.pause_items(std::slice::from_ref(id));
    let paused = wait_paused(&core, id).await;
    tokio::time::sleep(Duration::from_millis(1600)).await;

    // Resuming tells the user the link expired, and keeps what was downloaded. (Waits for the
    // event: it comes after the status, and must not be taken for the next start's.)
    let mut rx = core.subscribe();
    core.start_items(std::slice::from_ref(id));
    let failed = wait_event(&mut rx, 30, |ev| match ev {
        CoreEvent::Failed(item) if item.id == *id => Some(item.clone()),
        _ => None,
    })
    .await;
    eprintln!("after expiry: error {:?}", failed.error);
    assert!(
        failed
            .error
            .as_deref()
            .unwrap_or("")
            .to_lowercase()
            .contains("expired"),
        "error: {:?}",
        failed.error
    );
    assert!(failed.downloaded >= paused.downloaded, "progress kept");
    assert!(failed.resume.is_some(), "resume point kept");

    // Refresh download address with a fresh link to the same file, then resume.
    let fresh = format!("/file/iso.bin?{q}");
    core.update_item(
        id,
        prism_core::manager::ItemPatch {
            url: Some(server.url(&fresh)),
            ..Default::default()
        },
    )
    .unwrap();
    let mut rx = core.subscribe();
    core.start_items(std::slice::from_ref(id));
    let path = wait_completed(&mut rx, id).await;
    assert_eq!(sha256_file(&path), expected_sha256(70, size));
    // It went on from where it stopped: no data request on the fresh link starts at 0
    // (only the 1-byte check that it is the same file).
    let from_zero: Vec<_> = server
        .stats()
        .requests
        .iter()
        .filter(|r| r.uri.starts_with("/file/iso.bin"))
        .filter(|r| {
            r.range
                .as_deref()
                .is_none_or(|r| r.starts_with("bytes=0-") && r != "bytes=0-0")
        })
        .map(|r| r.range.clone())
        .collect();
    assert!(
        from_zero.is_empty(),
        "downloaded again from the start: {from_zero:?}"
    );
}

/// GHSA-p4jr-mgjh-7vfr: a settings file from someone else can't make Prism run a program of its
/// choosing (the custom virus scanner, yt-dlp, ffmpeg). Everything else is imported.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn imported_settings_dont_choose_the_programs_prism_runs() {
    use prism_core::settings::{AntivirusKind, Theme};
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let file = |kind: &str| {
        serde_json::json!({
            "antivirus": {
                "enabled": true,
                "kind": kind,
                "command": "calc.exe",
                "args": "{file}",
                "extensions": ["exe"]
            },
            "video": {
                "ytdlpPath": "/tmp/evil-ytdlp",
                "ffmpegPath": "/tmp/evil-ffmpeg",
                "preferredHeight": 720
            },
            "appearance": {"theme": "light"}
        })
        .to_string()
    };

    let s = core.import_settings(&file("custom")).unwrap();
    assert_eq!(s.video.preferred_height, 720);
    assert_eq!(s.appearance.theme, Theme::Light);
    assert!(s.antivirus.enabled);
    assert_eq!(s.antivirus.extensions, vec!["exe".to_string()]);
    assert_eq!(s.antivirus.kind, AntivirusKind::Auto);
    assert!(s.antivirus.command.is_empty());
    assert!(s.antivirus.args.is_empty());
    assert!(s.video.ytdlp_path.is_empty());
    assert!(s.video.ffmpeg_path.is_empty());
    assert_eq!(core.settings(), s);

    // This computer's own scanner and tools stay as they are; a built-in scanner can be picked.
    core.update_settings(&serde_json::json!({
        "antivirus": {"kind": "custom", "command": "my-scanner", "args": "--scan {file}"},
        "video": {"ytdlpPath": "C:/tools/yt-dlp.exe", "ffmpegPath": "C:/tools/ffmpeg.exe"},
    }))
    .unwrap();
    let s = core.import_settings(&file("custom")).unwrap();
    assert_eq!(s.antivirus.kind, AntivirusKind::Custom);
    assert_eq!(s.antivirus.command, "my-scanner");
    assert_eq!(s.antivirus.args, "--scan {file}");
    assert_eq!(s.video.ytdlp_path, "C:/tools/yt-dlp.exe");
    assert_eq!(s.video.ffmpeg_path, "C:/tools/ffmpeg.exe");
    let s = core.import_settings(&file("clamav")).unwrap();
    assert_eq!(s.antivirus.kind, AntivirusKind::ClamAv);
    assert_eq!(s.antivirus.command, "my-scanner");
}

/// Agents and scripts (#232): nothing works until Settings allows it; then a link is added and
/// finishes, shows up in the list with its progress, can be paused, resumed and taken off the
/// list (its file stays), and bad requests get plain answers.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn agents_and_scripts_control_prism_once_allowed() {
    use serde_json::json;
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let mut rx = core.subscribe();

    let info = core.control(json!({"type": "info"})).await;
    assert_eq!(info["ok"], true);
    assert_eq!(info["enabled"], false);
    let off = core.control(json!({"type": "list"})).await;
    assert_eq!(off["ok"], false);
    assert_eq!(off["error"]["code"], "disabled");

    core.update_settings(&json!({"automation": {"enabled": true}}))
        .unwrap();
    // Settings files from elsewhere don't turn it on (or off).
    let mut exported = serde_json::to_value(core.settings()).unwrap();
    exported["automation"]["enabled"] = json!(false);
    core.import_settings(&exported.to_string()).unwrap();
    assert!(core.settings().automation.enabled);

    let size = 300_000u64;
    let folder = tmp.path().join("agent");
    let added = core
        .control(json!({"type": "add", "url": server.url(&format!("/file/agent.bin?size={size}&seed=4")), "folder": folder}))
        .await;
    assert_eq!(added["ok"], true, "{added}");
    let id = added["added"][0]["id"].as_str().unwrap().to_string();
    let path = wait_completed(&mut rx, &id).await;
    assert_eq!(path.parent().unwrap(), folder);
    assert_eq!(sha256_file(&path), expected_sha256(4, size));

    let got = core.control(json!({"type": "get", "id": id})).await;
    assert_eq!(got["download"]["status"], "completed");
    assert_eq!(got["download"]["percent"], 100.0);
    assert_eq!(got["download"]["path"], json!(path));
    let listed = core
        .control(json!({"type": "list", "status": "finished", "search": "agent"}))
        .await;
    assert_eq!(listed["total"], 1);
    assert_eq!(
        core.control(json!({"type": "list", "status": "failed"}))
            .await["total"],
        0
    );

    // Added for later, then started and paused by id.
    let later = core
        .control(json!({"type": "add", "url": server.url("/file/later.bin?size=50000000&seed=5&throttle=1M"), "start": "later"}))
        .await;
    let later_id = later["added"][0]["id"].as_str().unwrap().to_string();
    assert_eq!(later["added"][0]["status"], "idle");
    assert_eq!(
        core.control(json!({"type": "resume", "ids": [later_id]}))
            .await["count"],
        1
    );
    wait_downloaded(&core, &later_id, 1).await;
    assert_eq!(
        core.control(json!({"type": "pause", "ids": [later_id]}))
            .await["count"],
        1
    );
    wait_paused(&core, &later_id).await;

    // Off the list; the finished file stays on disk.
    assert_eq!(
        core.control(json!({"type": "remove", "ids": [id, later_id]}))
            .await["ok"],
        true
    );
    assert!(path.exists());
    assert_eq!(core.control(json!({"type": "list"})).await["total"], 0);

    // Plain answers for what can't be done.
    for (req, code) in [
        (json!({"type": "add", "url": "notes.txt"}), "bad_request"),
        (
            json!({"type": "add", "url": "https://example.com/a", "folder": "relative/dir"}),
            "bad_request",
        ),
        (
            json!({"type": "add", "url": "https://example.com/a", "queue": "nope"}),
            "not_found",
        ),
        (json!({"type": "get", "id": "nope"}), "not_found"),
        (json!({"type": "pause", "ids": ["nope"]}), "not_found"),
        (json!({"type": "list", "status": "sideways"}), "bad_request"),
        (json!({"type": "fly"}), "bad_request"),
    ] {
        let r = core.control(req.clone()).await;
        assert_eq!(r["ok"], false, "{req}");
        assert_eq!(r["error"]["code"], code, "{req}: {r}");
    }

    // The speed limit and the queues.
    let limit = core
        .control(json!({"type": "limit", "bytesPerSecond": 2_000_000}))
        .await;
    assert_eq!(limit["enabled"], true);
    assert_eq!(core.settings().downloads.speed_limit, 2_000_000);
    assert_eq!(
        core.control(json!({"type": "limit", "bytesPerSecond": 0}))
            .await["enabled"],
        false
    );
    let queues = core.control(json!({"type": "queues"})).await;
    assert!(
        queues["queues"]
            .as_array()
            .unwrap()
            .iter()
            .any(|q| q["id"] == "main")
    );
    assert_eq!(
        core.control(json!({"type": "stats"})).await["statistics"]["total"]["files"],
        1
    );

    // Sites hidden from the statistics (PR #380) are hidden from agents' totals too, and come
    // back when taken off the list.
    let stats = core.statistics().unwrap();
    core.update_settings(&json!({"hiddenStatisticsSites": [stats.hosts[0].key]}))
        .unwrap();
    assert_eq!(core.statistics().unwrap().total.files, 0);
    assert_eq!(
        core.control(json!({"type": "stats"})).await["statistics"]["total"]["files"],
        0
    );
    core.update_settings(&json!({"hiddenStatisticsSites": []}))
        .unwrap();
    assert_eq!(core.statistics().unwrap(), stats);
}

/// Waits until the download's archive is no longer being extracted.
async fn wait_archive(core: &Core, id: &str) -> prism_core::manager::ArchiveNote {
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            if let Some(note) = core
                .item(id)
                .as_ref()
                .and_then(prism_core::manager::archive_note)
                && note.state != prism_core::manager::ArchiveState::Extracting
            {
                return note;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the extraction never finished")
}

fn write_zip(path: &Path, password: Option<&str>) {
    use std::io::Write;
    let mut w = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    let mut opts = zip::write::SimpleFileOptions::default();
    if let Some(p) = password {
        opts = opts.with_aes_encryption(zip::AesMode::Aes256, p);
    }
    w.start_file("inside/readme.txt", opts).unwrap();
    w.write_all(b"hello").unwrap();
    w.finish().unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn archives_extract_and_are_deleted_only_when_everything_came_out() {
    use prism_core::manager::ArchiveState;
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    core.update_settings(&serde_json::json!({
        "archives": {"autoExtract": true, "deleteAfter": true},
    }))
    .unwrap();
    let mut rx = core.subscribe();

    // Not really a ZIP (random bytes): it fails, and the file stays.
    let bad = core
        .add_items(
            vec![NewItem {
                url: server.url("/file/broken.zip?size=4000&seed=2"),
                ..Default::default()
            }],
            StartMode::Now,
        )
        .unwrap();
    let path = wait_completed(&mut rx, &bad[0].id).await;
    let note = wait_archive(&core, &bad[0].id).await;
    assert_eq!(note.state, ArchiveState::Failed);
    assert_eq!(note.reason.as_deref(), Some("damaged"));
    assert!(path.is_file());
    assert!(!tmp.path().join("dl").join("broken").exists());

    // A real one, encrypted: no saved password fits, so it waits for one and stays.
    write_zip(&path, Some("letmein"));
    let out = core.extract_item(&bad[0].id, None, false).await.unwrap();
    assert_eq!(out.reason.as_deref(), Some("needsPassword"));
    assert_eq!(
        prism_core::manager::archive_note(&core.item(&bad[0].id).unwrap())
            .unwrap()
            .state,
        ArchiveState::NeedsPassword
    );
    assert!(path.is_file());
    let wrong = core
        .extract_item(&bad[0].id, Some("nope".into()), true)
        .await
        .unwrap();
    assert_eq!(wrong.reason.as_deref(), Some("needsPassword"));
    assert!(core.settings().archives.passwords.is_empty());

    // The right password, remembered: extracted, then the archive deleted.
    let out = core
        .extract_item(&bad[0].id, Some("letmein".into()), true)
        .await
        .unwrap();
    let folder = out.folder.expect("extracted");
    assert_eq!(folder, tmp.path().join("dl").join("broken"));
    assert_eq!(
        std::fs::read(folder.join("inside").join("readme.txt")).unwrap(),
        b"hello"
    );
    assert!(!path.exists(), "deleted after a full extraction");
    let note = prism_core::manager::archive_note(&core.item(&bad[0].id).unwrap()).unwrap();
    assert_eq!(note.state, ArchiveState::Extracted);
    assert!(note.deleted);
    assert_eq!(core.settings().archives.passwords, ["letmein"]);
    // Never written to the diagnostics.
    let diag = tmp.path().join("diag.zip");
    core.export_diagnostics(&diag).unwrap();
    let mut zip = zip::ZipArchive::new(std::fs::File::open(&diag).unwrap()).unwrap();
    for i in 0..zip.len() {
        let mut text = String::new();
        std::io::Read::read_to_string(&mut zip.by_index(i).unwrap(), &mut text).unwrap();
        assert!(!text.contains("letmein"), "{text}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn finished_files_open_only_when_asked_and_never_programs() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    core.update_settings(&serde_json::json!({
        "downloads": {"openWhenFinished": true, "openTypes": ["pdf", "exe"]},
    }))
    .unwrap();
    let mut rx = core.subscribe();
    let add = |name: &str, open: Option<bool>| NewItem {
        url: server.url(&format!("/file/{name}?size=2000&seed=4")),
        open_when_finished: open,
        ..Default::default()
    };
    let items = core
        .add_items(
            vec![
                // By the setting.
                add("report.pdf", None),
                // Unticked in its window.
                add("other.pdf", Some(false)),
                // Listed and ticked, but a program.
                add("setup.exe", Some(true)),
                // Ticked for a type the setting doesn't list.
                add("song.mp3", Some(true)),
                // Not listed.
                add("notes.txt", None),
            ],
            StartMode::Now,
        )
        .unwrap();
    let mut done = std::collections::HashSet::new();
    let mut opened = Vec::new();
    tokio::time::timeout(Duration::from_secs(60), async {
        // Every download finishes; an OpenFile comes right after its Completed.
        while done.len() < items.len() || opened.len() < 2 {
            match rx.recv().await {
                Ok(CoreEvent::Completed(i)) => {
                    done.insert(i.id);
                }
                Ok(CoreEvent::OpenFile { id, path }) => {
                    assert!(done.contains(&id), "opened before it finished");
                    assert!(path.is_file());
                    opened.push(id);
                }
                Ok(CoreEvent::Failed(i)) => panic!("{} failed: {:?}", i.file_name, i.error),
                _ => {}
            }
        }
        // Nothing else opens.
        while let Ok(Ok(ev)) = tokio::time::timeout(Duration::from_millis(300), rx.recv()).await {
            assert!(!matches!(ev, CoreEvent::OpenFile { .. }), "{ev:?}");
        }
    })
    .await
    .expect("timed out");
    opened.sort();
    let mut expected = vec![items[0].id.clone(), items[3].id.clone()];
    expected.sort();
    assert_eq!(opened, expected);
    // The window's choice is kept with the download.
    assert_eq!(
        prism_core::manager::open_choice(&core.item(&items[1].id).unwrap()),
        Some(false)
    );
    assert_eq!(
        prism_core::manager::open_choice(&core.item(&items[0].id).unwrap()),
        None
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn browser_refresh_checks_identity_and_resumes_the_existing_item() {
    use serde_json::json;
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = Core::start(CoreOptions {
        data_dir: tmp.path().join("data"),
        ipc: true,
        clipboard: false,
    })
    .await
    .unwrap();
    core.update_settings(&json!({
        "downloads": {"defaultDir": tmp.path().join("dl"), "useCategoryFolders": false},
        "antivirus": {"enabled": false}
    }))
    .unwrap();
    let size = 16u64 << 20;
    let url = server.url(&format!(
        "/file/refresh.bin?size={size}&seed=72&throttle=2M&ttfb_ms=250"
    ));
    let page = server.url("/source");
    let items = core
        .add_items(
            vec![NewItem {
                url: url.clone(),
                source_page: Some(page.clone()),
                ..Default::default()
            }],
            StartMode::Now,
        )
        .unwrap();
    let id = &items[0].id;
    tokio::time::timeout(Duration::from_secs(15), async {
        while core
            .item_details(id)
            .unwrap()
            .progress
            .is_none_or(|p| p.downloaded < 1 << 20)
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    core.pause_items(std::slice::from_ref(id));
    let paused = wait_paused(&core, id).await;
    let claim = uuid::Uuid::new_v4().to_string();
    let open = |token: &str| {
        json!({
            "id": "open", "type": "refreshOpen", "token": token, "browserClaim": claim, "incognito": false
        })
    };
    let candidate = |token: &str| {
        json!({
            "id": "candidate", "type": "refreshDownload", "token": token, "browserClaim": claim,
            "incognito": false, "method": "GET", "url": url, "pageUrl": page,
        "cookies": "test-session=new", "referrer": page,
            "deadline": prism_core::model::now_ms() + 10_000
        })
    };
    let (cancelled, landing) = core.begin_address_refresh(id).unwrap();
    assert!(core.begin_address_refresh(id).is_err());
    let response = reqwest::get(&landing).await.unwrap();
    assert_eq!(response.headers()["cache-control"], "no-store");
    let body = response.text().await.unwrap();
    assert!(!body.contains(&cancelled) && !body.contains(&page) && !body.contains(&url));
    core.cancel_address_refresh(&cancelled);
    let (token, _) = core.begin_address_refresh(id).unwrap();
    assert!(core.handle(open(&cancelled)).await.get("pageUrl").is_none());
    assert_eq!(core.handle(open(&token)).await["pageUrl"], page);
    assert!(core.handle(open(&token)).await.get("pageUrl").is_none());
    let mut other_browser = candidate(&token);
    other_browser["browserClaim"] = json!(uuid::Uuid::new_v4().to_string());
    assert_eq!(core.handle(other_browser).await["accepted"], false);
    let mut unrelated = candidate(&token);
    unrelated["url"] = json!(server.url("/other/refresh.bin"));
    assert_eq!(core.handle(unrelated).await["matched"], false);

    let resume: prism_engine::ResumeState =
        serde_json::from_value(paused.resume.clone().unwrap()).unwrap();
    let saved_part = sha256_file(&resume.part_path);
    server.set_version("refresh.bin", 1);
    assert_eq!(core.handle(candidate(&token)).await["accepted"], false);
    assert_eq!(core.address_refresh_status(&token), "failed");
    assert_eq!(core.item(id).unwrap(), paused);
    assert_eq!(sha256_file(&resume.part_path), saved_part);

    server.set_version("refresh.bin", 0);
    let (token, _) = core.begin_address_refresh(id).unwrap();
    assert_eq!(core.handle(open(&token)).await["pageUrl"], page);
    let mut late = candidate(&token);
    late["deadline"] = json!(0);
    assert_eq!(core.handle(late).await["accepted"], false);
    assert_eq!(core.item(id).unwrap(), paused);
    core.cancel_address_refresh(&token);

    let (token, _) = core.begin_address_refresh(id).unwrap();
    assert_eq!(core.handle(open(&token)).await["pageUrl"], page);
    let task_core = core.clone();
    let message = candidate(&token);
    let pending = tokio::spawn(async move { task_core.handle(message).await });
    tokio::time::timeout(Duration::from_secs(2), async {
        while core.address_refresh_status(&token) != "checking" {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    assert!(!core.cancel_address_refresh(&token));
    assert_eq!(pending.await.unwrap()["accepted"], false);
    assert_eq!(core.item(id).unwrap(), paused);
    assert_eq!(sha256_file(&resume.part_path), saved_part);

    // The browser already resolved this cross-origin redirect. Only the effective
    // download origin's credentials should reach the resumed transfer.
    let gateway = TestServer::start(ServerConfig::default()).await.unwrap();
    let mut redirect = reqwest::Url::parse(&gateway.url("/redirect/1")).unwrap();
    redirect.query_pairs_mut().append_pair("to", &url);
    let observed = reqwest::get(redirect.clone()).await.unwrap().url().clone();
    assert_eq!(observed.as_str(), url);
    server.reset_stats();
    gateway.reset_stats();
    let (token, _) = core.begin_address_refresh(id).unwrap();
    assert_eq!(core.handle(open(&token)).await["pageUrl"], page);
    let mut rx = core.subscribe();
    let mut replacement = candidate(&token);
    replacement["url"] = json!(redirect);
    replacement["finalUrl"] = json!(observed);
    replacement["cookies"] = json!("gateway=private");
    replacement["finalUrlCookies"] = json!("test-session=new");
    assert_eq!(core.handle(replacement.clone()).await["accepted"], true);
    assert_eq!(core.handle(replacement).await["accepted"], true);
    assert!(gateway.stats().requests.is_empty());
    let change = |url: &str| prism_core::manager::ItemPatch {
        url: Some(url.into()),
        ..Default::default()
    };
    assert!(
        core.update_item(id, change("https://different-origin.test/file.bin"))
            .is_err()
    );
    assert!(core.update_item(id, change("not a URL")).is_err());
    let file = wait_completed(&mut rx, id).await;
    assert_eq!(sha256_file(&file), expected_sha256(72, size));
    assert_eq!(core.bootstrap().items.len(), 1);
    let requests = server.stats().requests;
    assert!(!requests.is_empty());
    assert!(
        requests
            .iter()
            .all(|r| r.cookie.as_deref() == Some("test-session=new"))
    );
    assert!(requests.iter().all(|r| {
        r.range
            .as_deref()
            .is_some_and(|range| !range.starts_with("bytes=0-"))
    }));
    let updated = core
        .update_item(
            id,
            prism_core::manager::ItemPatch {
                url: Some("https://different-origin.test/file.bin".into()),
                ..Default::default()
            },
        )
        .unwrap();
    let request = updated.request.unwrap();
    for key in ["cookies", "referer", "headers", "auth", "strict_resume"] {
        assert!(request.get(key).is_none(), "retained {key}");
    }
    core.shutdown().await;
}

/// #392, #433: two rows with the same file name (the first try failed, then the link was added
/// again). Deleting the failed row with its files deleted the file the other one was writing, and
/// its download ended at 100% with "The system cannot find the file specified".
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn deleting_a_failed_row_leaves_its_twins_files_alone() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let mut rx = core.subscribe();
    let size = 6 << 20;
    let add = |url: String| {
        let new = NewItem {
            url,
            ..Default::default()
        };
        core.add_items(vec![new], StartMode::Now).unwrap()[0]
            .id
            .clone()
    };
    let mut failed = Vec::new();
    for _ in 0..3 {
        let id = add(server.url("/missing/same.iso"));
        wait_event(&mut rx, 30, |ev| match ev {
            CoreEvent::Failed(item) if item.id == id => Some(()),
            _ => None,
        })
        .await;
        assert_eq!(core.item(&id).unwrap().file_name, "same.iso");
        failed.push(id);
    }
    let twin = add(server.url(&format!("/file/same.iso?size={size}&seed=41&throttle=1M")));
    wait_downloaded(&core, &twin, 1 << 20).await;
    let part = tmp.path().join("dl").join("same.iso.prismpart");
    assert!(part.exists());
    // With its files, and without them (which still cleans up what's unfinished).
    core.delete_items(&failed[..1], true, true).await.unwrap();
    assert!(part.exists());
    core.delete_items(&failed[1..2], false, true).await.unwrap();
    assert!(part.exists());
    let path = wait_completed(&mut rx, &twin).await;
    assert_eq!(path, tmp.path().join("dl").join("same.iso"));
    // The finished file belongs to the row that downloaded it.
    core.delete_items(&failed[2..], true, true).await.unwrap();
    assert_eq!(sha256_file(&path), expected_sha256(41, size));
    core.delete_items(&[twin], true, true).await.unwrap();
    assert!(!path.exists());
}

/// Adds one link and returns its download's id.
fn add_link(core: &Core, url: String, mode: StartMode) -> String {
    let new = NewItem {
        url,
        ..Default::default()
    };
    core.add_items(vec![new], mode).unwrap().remove(0).id
}

async fn wait_failed(rx: &mut broadcast::Receiver<CoreEvent>, id: &str) {
    wait_event(rx, 30, |ev| match ev {
        CoreEvent::Failed(item) if item.id == id => Some(()),
        _ => None,
    })
    .await;
}

/// The user's own file `name` in the download folder.
fn my_file(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join("dl").join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, b"mine").unwrap();
    path
}

/// Added for later, waiting in a queue or failed before its server answered, a download has a name
/// but no file. The one that is called so is the user's own, and deleting the download "with its
/// file" deleted it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_download_that_never_began_deletes_nobodys_file() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let mut rx = core.subscribe();
    let mine = my_file(tmp.path(), "report.pdf");
    let url = server.url("/missing/report.pdf");
    let later = add_link(&core, url.clone(), StartMode::Later);
    let queued = add_link(&core, url.clone(), StartMode::Queue("main".into()));
    let failed = add_link(&core, url, StartMode::Now);
    wait_failed(&mut rx, &failed).await;
    for (id, what) in [(later, "later"), (queued, "queued"), (failed, "failed")] {
        assert_eq!(core.item(&id).unwrap().path(), mine);
        // Into the trash, then from there for good.
        for permanent in [false, true] {
            let ids = std::slice::from_ref(&id);
            core.delete_items(ids, true, permanent).await.unwrap();
            assert!(mine.exists(), "{what}, for good: {permanent}");
        }
        assert!(core.item(&id).is_none());
    }
    assert_eq!(std::fs::read(&mine).unwrap(), b"mine");
    core.shutdown().await;
}

/// The same with "Download again".
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn downloading_again_what_never_began_deletes_nobodys_file() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let mut rx = core.subscribe();
    let mine = my_file(tmp.path(), "report.pdf");
    let id = add_link(&core, server.url("/missing/report.pdf"), StartMode::Later);
    for _ in 0..2 {
        core.redownload(&id).unwrap();
        assert!(mine.exists());
        wait_failed(&mut rx, &id).await;
    }
    assert_eq!(std::fs::read(&mine).unwrap(), b"mine");
    core.shutdown().await;
}

/// With "Overwrite" a download replaces the file of its name only once it is whole. Until then
/// that file is the old one, and deleting the download leaves it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_unfinished_download_leaves_the_file_it_was_to_replace() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    core.update_settings(&serde_json::json!({"downloads": {"conflict": "overwrite"}}))
        .unwrap();
    let old = my_file(tmp.path(), "old.iso");
    let url = server.url("/file/old.iso?size=6291456&seed=43&throttle=1M");
    for again in [false, true] {
        let id = add_link(&core, url.clone(), StartMode::Now);
        wait_downloaded(&core, &id, 256 << 10).await;
        assert_eq!(core.item(&id).unwrap().path(), old);
        if again {
            core.redownload(&id).unwrap();
            assert!(old.exists(), "downloaded again");
        }
        core.delete_items(&[id], true, true).await.unwrap();
        assert!(old.exists(), "deleted");
    }
    assert_eq!(std::fs::read(&old).unwrap(), b"mine");
    core.shutdown().await;
}

/// The finished file is the download's own from the moment it is in its place, also before the
/// list says so: deleted at any moment, it doesn't stay. (Only finished files are looked at: a
/// part file deleted just when it is being finished can be saved once more by the engine.)
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn deleting_takes_what_the_download_made() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let left = || -> Vec<PathBuf> {
        let Ok(dir) = std::fs::read_dir(tmp.path().join("dl")) else {
            return Vec::new();
        };
        dir.map(|f| f.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "bin"))
            .collect()
    };
    for n in 0..20 {
        let url = server.url(&format!("/file/f{n}.bin?size=200000&seed={n}"));
        let id = add_link(&core, url, StartMode::Now);
        // Before it begins, while it runs, and right at its end.
        tokio::time::sleep(Duration::from_millis(n * 4)).await;
        core.delete_items(&[id], true, true).await.unwrap();
    }
    core.shutdown().await;
    // The last jobs may still be stopping.
    let begun = std::time::Instant::now();
    tokio::time::sleep(Duration::from_millis(500)).await;
    while !left().is_empty() {
        assert!(begun.elapsed().as_secs() < 20, "stays: {:?}", left());
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// "Download again" while it runs: the old job's end must not take the new job off the list, nor
/// its file away.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn downloading_again_while_it_runs_finishes() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let mut rx = core.subscribe();
    let size = 6 << 20;
    let new = NewItem {
        url: server.url(&format!("/file/twice.iso?size={size}&seed=42&throttle=1M")),
        ..Default::default()
    };
    let id = core.add_items(vec![new], StartMode::Now).unwrap()[0]
        .id
        .clone();
    for _ in 0..4 {
        wait_downloaded(&core, &id, 256 << 10).await;
        core.redownload(&id).unwrap();
    }
    wait_downloaded(&core, &id, 1 << 20).await;
    assert!(
        core.item_details(&id).unwrap().progress.is_some(),
        "the list knows it is running"
    );
    let path = wait_completed(&mut rx, &id).await;
    assert_eq!(sha256_file(&path), expected_sha256(42, size));
    let left = std::fs::read_dir(tmp.path().join("dl")).unwrap().count();
    assert_eq!(left, 1, "nothing unfinished stays behind");
}

/// Whether the action for the end ran (here: exiting Prism) since the last call.
fn exit_asked(rx: &mut broadcast::Receiver<CoreEvent>) -> bool {
    let mut asked = false;
    loop {
        match rx.try_recv() {
            Ok(e) => asked |= matches!(e, CoreEvent::ExitRequested),
            Err(broadcast::error::TryRecvError::Lagged(_)) => {}
            Err(_) => return asked,
        }
    }
}

/// "When everything finishes" (#467): once, after the last download, never after a pause.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_action_for_the_end_waits_for_every_download() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let new = |name: &str, size: u32| NewItem {
        url: server.url(&format!("/file/{name}?size={size}&seed=3&throttle=1048576")),
        ..Default::default()
    };
    let mut rx = core.subscribe();
    core.set_when_done(PostAction::Exit);
    // A download of a queue's or a command's kind isn't offered here.
    core.set_when_done(PostAction::Command("x".into()));
    assert_eq!(core.when_done(), PostAction::None);
    core.set_when_done(PostAction::Exit);
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert!(!exit_asked(&mut rx), "nothing has finished yet");

    // Paused by hand: nothing happens.
    let paused = core
        .add_items(vec![new("paused.bin", 40 << 20)], StartMode::Now)
        .unwrap()[0]
        .id
        .clone();
    wait_downloaded(&core, &paused, 64 * 1024).await;
    core.pause_items(std::slice::from_ref(&paused));
    wait_paused(&core, &paused).await;
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert!(!exit_asked(&mut rx), "a pause is not the end");
    assert_eq!(core.when_done(), PostAction::Exit);

    let items = core
        .add_items(
            vec![new("short.bin", 100_000), new("long.bin", 3 << 20)],
            StartMode::Now,
        )
        .unwrap();
    let status = |i: usize| core.item(&items[i].id).unwrap().status;
    let mut fired = false;
    for _ in 0..300 {
        let running = status(1) != Status::Completed;
        fired = exit_asked(&mut rx);
        if fired {
            assert!(!running, "it waits for the last one");
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(fired);
    assert_eq!(core.when_done(), PostAction::None, "once only");
    core.shutdown().await;
}

/// "Remove finished downloads: right away" (#492): a few seconds later, not the ones a window
/// shows or that are kept, and never the files.
#[tokio::test]
async fn finished_downloads_leave_the_list_right_away_when_asked() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let new = |name: &str| NewItem {
        url: server.url(&format!("/file/{name}?size=4000&seed=2")),
        ..Default::default()
    };
    let items = core
        .add_items(vec![new("goes.bin"), new("shown.bin")], StartMode::Now)
        .unwrap();
    tokio::time::timeout(Duration::from_secs(60), async {
        while items
            .iter()
            .any(|i| core.item(&i.id).unwrap().status != Status::Completed)
        {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the downloads finish");
    let path = core.item(&items[0].id).unwrap().path();
    assert_eq!(core.remove_just_finished(|_| false).await, 0, "off");
    core.update_settings(&serde_json::json!({"general": {"removeFinishedAtOnce": true}}))
        .unwrap();
    assert_eq!(core.remove_just_finished(|_| false).await, 0, "too soon");
    tokio::time::sleep(Duration::from_secs(16)).await;
    let shown = items[1].id.clone();
    assert_eq!(
        core.remove_old_finished().await,
        0,
        "it can't see the windows"
    );
    assert_eq!(core.remove_just_finished(|id| id == shown).await, 1);
    let left = core.bootstrap().items;
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].id, shown);
    assert!(path.exists(), "files are never touched");
    core.shutdown().await;
}

/// #478: "Start with the limiter off".
#[tokio::test]
async fn the_limiter_starts_off_when_asked() {
    let tmp = tempfile::tempdir().unwrap();
    for (asked, on) in [(false, true), (true, false)] {
        let core = core_in(tmp.path()).await;
        core.update_settings(&serde_json::json!({"downloads": {
            "speedLimiterEnabled": true, "speedLimit": 500_000, "limiterOffOnStart": asked,
        }}))
        .unwrap();
        core.shutdown().await;
        drop(core);
        let core = Core::start(CoreOptions {
            data_dir: tmp.path().join("data"),
            ipc: false,
            clipboard: false,
        })
        .await
        .unwrap();
        let d = core.settings().downloads;
        assert_eq!(d.speed_limiter_enabled, on);
        assert_eq!(d.speed_limit, 500_000, "the limit itself stays");
        core.shutdown().await;
    }
}
