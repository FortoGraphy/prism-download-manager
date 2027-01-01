//! The core starts also when the disk is full: everything it has can be read, and what it wanted
//! to write is written once there is room. And it can be started again after a start that failed.

mod common;

use common::*;
use prism_core::db::Db;
use prism_core::events::{BatchEntry, CaptureSource};
use prism_core::manager::{
    BatchDecision, CaptureDecision, Core, CoreOptions, NewItem, StartMode, VideoDecision,
};
use prism_core::model::{DownloadItem, Status};
use prism_testserver::{ServerConfig, TestServer};
use std::path::Path;
use std::time::Duration;

fn options(data: &Path) -> CoreOptions {
    CoreOptions {
        data_dir: data.to_path_buf(),
        ipc: false,
        clipboard: false,
    }
}

fn row(id: &str, status: Status) -> DownloadItem {
    DownloadItem {
        id: id.into(),
        url: format!("https://example.invalid/{id}.zip"),
        file_name: format!("{id}.zip"),
        save_dir: "/downloads".into(),
        status,
        ..Default::default()
    }
}

/// What is in the row: the status, and whether it is kept in the list.
fn saved(data: &Path, id: &str) -> Option<(String, bool)> {
    let db = rusqlite::Connection::open(data.join("prism.db")).unwrap();
    let mut row = db
        .prepare("SELECT status, pinned FROM downloads WHERE id = ?1")
        .unwrap();
    let mut rows = row.query([id]).unwrap();
    let row = rows.next().unwrap()?;
    Some((row.get(0).unwrap(), row.get(1).unwrap()))
}

const TABLES: [&str; 6] = [
    "meta",
    "settings",
    "categories",
    "queues",
    "downloads",
    "stats",
];

/// From now on every write fails as on a full disk, or no longer.
fn fill(db: &rusqlite::Connection, full: bool) {
    for table in TABLES {
        for (n, what) in ["INSERT", "UPDATE", "DELETE"].iter().enumerate() {
            let sql = if full {
                format!(
                    "CREATE TRIGGER full_{table}_{n} BEFORE {what} ON {table}
                     BEGIN SELECT RAISE(FAIL, 'database or disk is full'); END;"
                )
            } else {
                format!("DROP TRIGGER full_{table}_{n};")
            };
            db.execute_batch(&sql).unwrap();
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn it_starts_with_nothing_written_and_writes_it_later() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    {
        // An older version, killed while it downloaded; its lists are still empty.
        let db = Db::open(&data.join("prism.db")).unwrap();
        for item in [row("a", Status::Downloading), row("b", Status::Completed)] {
            db.upsert_download(&item).unwrap();
        }
        // The limit is turned off at the start (#478), which can't be saved either.
        let limiter = r#"{"downloads":{"speedLimiterEnabled":true,"limiterOffOnStart":true}}"#;
        db.set_setting("settings", limiter).unwrap();
    }
    let db = rusqlite::Connection::open(data.join("prism.db")).unwrap();
    db.execute_batch("UPDATE meta SET value='1' WHERE key='schema_version';")
        .unwrap();
    fill(&db, true);

    let core = Core::start(options(&data)).await.unwrap();
    assert!(!core.settings().downloads.speed_limiter_enabled);
    assert_eq!(core.item("a").unwrap().status, Status::Paused);
    assert_eq!(core.item("b").unwrap().status, Status::Completed);
    let lists = core.bootstrap();
    assert_eq!(lists.queues.len(), 1);
    assert!(!lists.categories.is_empty());
    // A setting counts, although the answer says that it isn't saved.
    let patch = serde_json::json!({"downloads": {"speedLimit": 77, "speedLimiterEnabled": true}});
    assert!(core.update_settings(&patch).is_err());
    assert_eq!(core.settings().downloads.speed_limit, 77);
    // A download that can't be added isn't there.
    let new = link("https://example.invalid/c.zip".into());
    assert!(core.add_items(vec![new], StartMode::Later).is_err());
    assert_eq!(core.bootstrap_items().len(), 2);
    // What is taken from the list doesn't come back.
    core.delete_items(&["b".into()], false, true).await.unwrap();
    assert!(core.item("b").is_none());
    core.checkpoint().await;
    assert_eq!(saved(&data, "a").unwrap().0, "downloading");
    assert!(saved(&data, "b").is_some());

    fill(&db, false);
    core.checkpoint().await;
    assert_eq!(saved(&data, "a").unwrap().0, "paused");
    assert!(saved(&data, "b").is_none());
    core.shutdown().await;
}

/// An older version left the browser's session with every finished video. On a phone it goes out
/// of the file at the next start; a video that isn't finished still needs it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn finished_videos_lose_the_browsers_session() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    {
        let db = Db::open(&data.join("prism.db")).unwrap();
        for (id, status) in [("done", Status::Completed), ("half", Status::Paused)] {
            let mut item = row(id, status);
            item.request = Some(serde_json::json!({
                "pageUrl": "https://v.example/1",
                "context": {"cookies": "sid=secret", "userAgent": "UA"},
            }));
            db.upsert_download(&item).unwrap();
        }
    }
    let core = Core::start(options(&data)).await.unwrap();
    core.forget_video_sign_ins();
    let context = |id: &str| core.item(id).unwrap().request.unwrap()["context"].clone();
    let agent = serde_json::json!({"userAgent": "UA"});
    assert_eq!(context("done"), agent);
    assert_eq!(context("half")["cookies"], "sid=secret");
    core.shutdown().await;
    let db = rusqlite::Connection::open(data.join("prism.db")).unwrap();
    let request = |id: &str| -> String {
        let row = "SELECT request FROM downloads WHERE id=?1";
        db.query_row(row, [id], |r| r.get(0)).unwrap()
    };
    assert!(!request("done").contains("secret"));
    assert!(request("half").contains("secret"));
}

/// Without anyone asking for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_was_not_written_is_tried_again_by_itself() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    let core = core_at(&data, &tmp.path().join("dl")).await;
    let new = link("https://example.invalid/a.zip".into());
    let id = core.add_items(vec![new], StartMode::Later).unwrap()[0]
        .id
        .clone();
    let db = rusqlite::Connection::open(data.join("prism.db")).unwrap();
    fill(&db, true);
    core.set_pinned(std::slice::from_ref(&id), true);
    assert!(!saved(&data, &id).unwrap().1);
    fill(&db, false);
    until("not written", || saved(&data, &id).unwrap().1).await;
    core.shutdown().await;
}

/// A question answered while the disk is full stays: the same answer works once there is room,
/// and only once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_answer_that_could_not_be_carried_out_can_be_given_again() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    let core = core_at(&data, &tmp.path().join("dl")).await;
    let db = rusqlite::Connection::open(data.join("prism.db")).unwrap();
    let one = core.capture(
        link("https://example.invalid/a.zip".into()),
        CaptureSource::Browser,
    );
    let entry = |name: &str| BatchEntry {
        url: format!("https://example.invalid/{name}"),
        ..Default::default()
    };
    let batch = core.open_batch("Links".into(), None, vec![entry("b.zip"), entry("c.zip")]);
    let page = "https://example.invalid/watch".to_string();
    let video = core.open_video(page, None, Vec::new(), None);
    let answers = || {
        let capture = core.confirm_capture(CaptureDecision {
            id: one.id.clone(),
            file_name: Some("typed.zip".into()),
            mode: StartMode::Later,
            ..Default::default()
        });
        let links = core.confirm_batch(BatchDecision {
            id: batch.id.clone(),
            urls: batch.entries.iter().map(|e| e.url.clone()).collect(),
            mode: StartMode::Later,
            ..Default::default()
        });
        let page = core.confirm_video(VideoDecision {
            capture_id: video.id.clone(),
            page_url: video.page_url.clone(),
            mode: StartMode::Later,
            ..Default::default()
        });
        (capture, links, page)
    };

    fill(&db, true);
    let (a, b, v) = answers();
    for e in [a.err(), b.err(), v.err()] {
        let e = e.expect("the disk is full").to_string();
        assert!(e.contains("full"), "{e}");
    }
    assert!(core.pending_capture(&one.id).is_some() && core.pending_batch(&batch.id).is_some());
    assert!(core.pending_video(&video.id).is_some());
    assert!(core.bootstrap_items().is_empty());

    fill(&db, false);
    let (a, b, v) = answers();
    assert_eq!(a.unwrap().file_name, "typed.zip");
    assert_eq!((b.unwrap().len(), v.unwrap().len()), (2, 1));
    assert!(core.pending_capture(&one.id).is_none() && core.pending_batch(&batch.id).is_none());
    assert!(core.pending_video(&video.id).is_none());
    let (a, b, _) = answers();
    assert_eq!(a.unwrap_err().to_string(), "capture expired");
    assert_eq!(b.unwrap_err().to_string(), "batch expired");
    core.shutdown().await;
}

/// The same on a disk that is really full. Run by hand, in an empty folder on a small one:
/// `mount -t tmpfs -o size=8m none /mnt/small`, then `PRISM_SMALL_DISK=/mnt/small cargo test -p
/// prism-core --test start -- --ignored`.
#[test]
#[ignore = "needs a small disk in PRISM_SMALL_DISK"]
fn it_starts_on_a_full_disk() {
    let small = std::env::var_os("PRISM_SMALL_DISK").expect("PRISM_SMALL_DISK");
    let small = Path::new(&small);
    let data = small.join("data");
    std::fs::create_dir_all(&data).unwrap();
    {
        let db = Db::open(&data.join("prism.db")).unwrap();
        db.upsert_download(&row("a", Status::Downloading)).unwrap();
    }
    assert!(!data.join("prism.db-shm").exists());
    let ballast = small.join("ballast");
    {
        use std::io::Write;
        let mut file = std::fs::File::create(&ballast).unwrap();
        for part in [1 << 16, 1 << 12, 1] {
            while file.write_all(&vec![1u8; part]).is_ok() {}
        }
    }
    let runtime = runtime();
    runtime.block_on(async {
        let core = Core::start(options(&data)).await.unwrap();
        assert_eq!(core.item("a").unwrap().status, Status::Paused);
        assert!(!core.bootstrap().categories.is_empty());
        core.checkpoint().await;
        std::fs::remove_file(&ballast).unwrap();
        core.checkpoint().await;
        core.shutdown().await;
    });
    // The database was opened for this core alone. It is closed with its last task.
    drop(runtime);
    assert_eq!(saved(&data, "a").unwrap().0, "paused");
    let db = Db::open(&data.join("prism.db")).unwrap();
    assert_eq!(db.downloads().unwrap().len(), 1);
}

fn runtime() -> tokio::runtime::Runtime {
    let mut b = tokio::runtime::Builder::new_multi_thread();
    b.worker_threads(4).enable_all().build().unwrap()
}

/// Everything that is called from outside of a runtime (a menu, another thread of the app) works
/// after a start that failed, whose runtime is gone, and with two cores in one program.
#[test]
fn a_second_start_does_not_use_the_first_ones_runtime() {
    let tmp = tempfile::tempdir().unwrap();
    let first = runtime();
    let in_the_way = tmp.path().join("file");
    std::fs::write(&in_the_way, b"x").unwrap();
    assert!(
        first
            .block_on(Core::start(options(&in_the_way.join("data"))))
            .is_err()
    );
    drop(first);

    let servers = runtime();
    let server = servers
        .block_on(TestServer::start(ServerConfig::default()))
        .unwrap();
    let start = |name: &str| {
        let rt = runtime();
        let dir = tmp.path().join(name);
        let core = rt.block_on(core_in(&dir));
        (rt, core)
    };
    let (rt_a, a) = start("a");
    let (rt_b, b) = start("b");
    // Outside of all of them, and one more is gone.
    let download = |core: &Core, name: &str| {
        let item = NewItem {
            url: server.url(&format!("/file/{name}.bin?size=100000&seed=1")),
            ..Default::default()
        };
        add(core, item)
    };
    let id = download(&b, "b");
    servers.block_on(completed(&b, &id));
    rt_b.block_on(b.shutdown());
    drop(b);
    drop(rt_b);
    let id = download(&a, "a");
    servers.block_on(completed(&a, &id));
    rt_a.block_on(a.shutdown());
}

/// A damaged list is repaired at the start. What it tells stays until the user has seen it, and
/// no file goes away because its row did.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_damaged_list_is_repaired_and_told_until_it_is_seen() {
    let tmp = tempfile::tempdir().unwrap();
    let (data, dl) = (tmp.path().join("data"), tmp.path().join("dl"));
    std::fs::create_dir_all(&data).unwrap();
    std::fs::create_dir_all(&dl).unwrap();
    let path = data.join("prism.db");
    {
        let db = Db::open(&path).unwrap();
        let rows: Vec<DownloadItem> = (0..200)
            .map(|n| DownloadItem {
                save_dir: dl.clone(),
                // Killed while they downloaded, before they noted where they were.
                ..row(&format!("d{n:03}"), Status::Downloading)
            })
            .collect();
        for r in &rows {
            std::fs::write(dl.join(format!("{}.prismpart", r.file_name)), b"part").unwrap();
        }
        db.upsert_downloads(&rows).unwrap();
        db.set_setting("settings", r#"{"downloads":{"maxSimultaneous":7}}"#)
            .unwrap();
        db.checkpoint();
    }
    // One page in the middle of the rows.
    let leaf: i64 = {
        let c = rusqlite::Connection::open(&path).unwrap();
        let sql = "SELECT pageno FROM dbstat WHERE name='downloads' AND pagetype='leaf'
                   ORDER BY pageno LIMIT 1 OFFSET 2";
        c.query_row(sql, [], |r| r.get(0)).unwrap()
    };
    let mut bytes = std::fs::read(&path).unwrap();
    bytes[(leaf as usize - 1) * 4096..leaf as usize * 4096].fill(0);
    std::fs::write(&path, &bytes).unwrap();

    let core = Core::start(options(&data)).await.unwrap();
    let repair = core.repaired().expect("told");
    let lost = repair.lost.unwrap();
    assert!(lost > 0 && lost < 60 && repair.downloads == 200 - lost);
    assert_eq!(core.bootstrap_items().len(), repair.downloads as usize);
    assert!(repair.settings && core.settings().downloads.max_simultaneous == 7);
    let kept = repair.kept.clone().unwrap();
    assert!(std::fs::read(&kept).unwrap() == bytes);
    let parts = || std::fs::read_dir(&dl).unwrap().count();
    assert_eq!(parts(), 200);
    core.shutdown().await;
    drop(core);

    let core = Core::start(options(&data)).await.unwrap();
    assert_eq!(core.repaired(), Some(repair));
    core.repair_seen();
    assert_eq!(core.repaired(), None);
    core.shutdown().await;
    drop(core);
    let core = Core::start(options(&data)).await.unwrap();
    assert_eq!(core.repaired(), None);
    assert!(kept.exists());
    core.shutdown().await;
}

/// The settings of a newer Prism, or damaged ones: what this one doesn't know takes nothing else
/// with it, and the next change doesn't write over it for good.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn settings_that_are_not_understood_are_kept() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    let theirs = r#"{"downloads":{"maxSimultaneous":7,"speedLimit":"like the wind"}}"#;
    let setting = |key: &str| Db::open(&data.join("prism.db")).unwrap().get_setting(key);
    Db::open(&data.join("prism.db"))
        .unwrap()
        .set_setting("settings", theirs)
        .unwrap();
    let core = Core::start(options(&data)).await.unwrap();
    assert_eq!(core.settings().downloads.max_simultaneous, 7);
    let patch = serde_json::json!({"downloads": {"maxSimultaneous": 5}});
    core.update_settings(&patch).unwrap();
    core.shutdown().await;
    drop(core);
    let core = Core::start(options(&data)).await.unwrap();
    assert_eq!(core.settings().downloads.max_simultaneous, 5);
    assert!(core.repaired().is_none());
    core.shutdown().await;
    let kept = setting("settings-not-understood").unwrap();
    assert_eq!(kept.as_deref(), Some(theirs));
}

/// Added, waiting for Wi-Fi or failed before its server answered, a download has a name but no
/// file. The one that is called so is the user's own, and deleting the download "with its file"
/// or downloading it again deleted it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_download_that_never_began_deletes_nobodys_file() {
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    core.set_network(OFFLINE);
    let mine = tmp.path().join("dl").join("report.pdf");
    std::fs::create_dir_all(mine.parent().unwrap()).unwrap();
    std::fs::write(&mine, b"mine").unwrap();
    let id = add(&core, link("http://127.0.0.1:9/report.pdf".into()));
    assert_eq!(core.item(&id).unwrap().path(), mine);
    core.redownload(&id).unwrap();
    assert!(mine.exists(), "downloaded again");
    for permanent in [false, true] {
        let ids = std::slice::from_ref(&id);
        core.delete_items(ids, true, permanent).await.unwrap();
        assert!(mine.exists(), "deleted for good: {permanent}");
    }
    assert!(core.item(&id).is_none());
    core.shutdown().await;
}

/// A download that is running has its part file, and the finished file is its own from the moment
/// it is in its place.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn deleting_takes_what_the_download_made() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let dl = tmp.path().join("dl");
    for n in 0..20 {
        let id = add(
            &core,
            link(server.url(&format!("/file/f{n}.bin?size=200000&seed={n}"))),
        );
        // At any moment: before it begins, while it runs, and right at its end.
        tokio::time::sleep(Duration::from_millis(n * 4)).await;
        core.delete_items(&[id], true, true).await.unwrap();
    }
    let begun = std::time::Instant::now();
    while !files_in(&dl).is_empty() {
        assert!(
            begun.elapsed() < Duration::from_secs(20),
            "stays: {:?}",
            files_in(&dl)
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    core.shutdown().await;
}
