//! The app killed in the middle of a download, as Android does it: no warning, nothing saved on
//! the way out. A copy of this test program is the app.

mod common;

use common::*;
use prism_core::model::Status;
use prism_testserver::{ServerConfig, TestServer, expected_sha256};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

const SIZE: u64 = 24 << 20;
const DIR: &str = "PRISM_TEST_CRASH_DIR";
const URL: &str = "PRISM_TEST_CRASH_URL";
/// Set: it is a phone, which saves less often and lets the writing threads rest.
const PHONE: &str = "PRISM_TEST_CRASH_PHONE";

/// Not a test of its own: the app that gets killed. It downloads the address, or goes on with
/// it, and writes down how far it is.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_app_that_is_killed() {
    let (Ok(dir), Ok(url)) = (std::env::var(DIR), std::env::var(URL)) else {
        return;
    };
    let dir = Path::new(&dir);
    let core = core_in(dir).await;
    if std::env::var(PHONE).is_ok() {
        core.set_network(WIFI);
        core.set_progress_every(Duration::from_secs(1));
    }
    let id = match core.bootstrap_items().first() {
        Some(item) => {
            core.start_items(std::slice::from_ref(&item.id));
            item.id.clone()
        }
        None => add(&core, link(url)),
    };
    loop {
        let item = core.item(&id).unwrap();
        let line = format!("{} {:?}", item.downloaded, item.status);
        std::fs::write(dir.join("now.tmp"), line).unwrap();
        let _ = std::fs::rename(dir.join("now.tmp"), dir.join("now"));
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

struct App(Child);

impl App {
    fn start(dir: &Path, url: &str) -> Self {
        Self::start_as(dir, url, false)
    }

    fn start_as(dir: &Path, url: &str, phone: bool) -> Self {
        let _ = std::fs::remove_file(dir.join("now"));
        let mut command = Command::new(std::env::current_exe().unwrap());
        if phone {
            command.env(PHONE, "1");
        }
        let child = command
            .args(["--exact", "the_app_that_is_killed"])
            .env(DIR, dir)
            .env(URL, url)
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        Self(child)
    }

    /// Waits until it says that it has `bytes`.
    async fn reached(&mut self, dir: &Path, bytes: u64) {
        until("the app got nowhere", || {
            assert!(self.0.try_wait().unwrap().is_none(), "it ended by itself");
            let now = std::fs::read_to_string(dir.join("now")).unwrap_or_default();
            assert!(!now.contains("Failed"), "{now}");
            now.split(' ')
                .next()
                .and_then(|n| n.parse::<u64>().ok())
                .is_some_and(|n| n >= bytes)
        })
        .await;
    }
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_download_survives_being_killed_again_and_again() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let url = server.url(&format!("/file/a.bin?size={SIZE}&seed=71&throttle=1M"));
    // Right after the start, before the first save, and at moments that don't fit any timer.
    for (at, then) in [
        (1, 0),
        (1 << 20, 40),
        (4 << 20, 333),
        (8 << 20, 5),
        (12 << 20, 777),
    ] {
        let mut app = App::start(dir, &url);
        app.reached(dir, at).await;
        tokio::time::sleep(Duration::from_millis(then)).await;
        drop(app);
    }
    let before = sent(&server);
    let core = core_in(dir).await;
    let item = core.bootstrap_items().remove(0);
    assert_eq!(item.status, Status::Paused);
    assert!(item.downloaded > 4 << 20, "{}", item.downloaded);
    core.start_items(std::slice::from_ref(&item.id));
    let path = completed(&core, &item.id).await;
    assert_eq!(sha256_file(&path), expected_sha256(71, SIZE));
    assert_eq!(files_in(&dir.join("dl")), ["a.bin"], "nothing left behind");
    // What a kill costs: what came since the last save, twice a connection's buffer.
    let last = sent(&server) - before;
    assert!(last <= SIZE - item.downloaded + (2 << 20), "{last}");
    core.shutdown().await;
}

/// Killed around the very end: the file is finished once, whichever step was the last.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn killed_while_it_finishes_there_is_still_one_file() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let size: u64 = 6 << 20;
    for (round, wait) in [0u64, 5, 15, 30, 60, 120].into_iter().enumerate() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let seed = 80 + round as u64;
        let url = server.url(&format!("/file/b.bin?size={size}&seed={seed}&throttle=4M"));
        let mut app = App::start(dir, &url);
        app.reached(dir, size).await;
        tokio::time::sleep(Duration::from_millis(wait)).await;
        drop(app);
        let core = core_in(dir).await;
        let id = core.bootstrap_items().remove(0).id;
        tokio::time::sleep(Duration::from_millis(200)).await;
        if core.item(&id).unwrap().status != Status::Completed {
            core.start_items(std::slice::from_ref(&id));
        }
        let path = completed(&core, &id).await;
        assert_eq!(sha256_file(&path), expected_sha256(seed, size));
        assert_eq!(files_in(&dir.join("dl")), ["b.bin"], "round {round}");
        core.shutdown().await;
    }
}

/// A phone saves the state after every 4 MB or ten seconds, not every two seconds. That is all a
/// kill costs, and no byte is ever wrong.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_phones_download_survives_being_killed_at_any_moment() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let size: u64 = 64 << 20;
    // Eight connections, 4 MB/s together.
    let url = server.url(&format!("/file/a.bin?size={size}&seed=72&throttle=512K"));
    let mut had = 0;
    for (more, then) in [
        (1, 0),
        (3 << 20, 40),
        (9 << 20, 333),
        (6 << 20, 5),
        (11 << 20, 777),
    ] {
        let mut app = App::start_as(dir, &url, true);
        app.reached(dir, had + more).await;
        tokio::time::sleep(Duration::from_millis(then)).await;
        let now = std::fs::read_to_string(dir.join("now")).unwrap();
        drop(app);
        let there: u64 = now.split(' ').next().unwrap().parse().unwrap();
        // What the next start knows of.
        let kept = tmp.path().join(format!("kept-{more}"));
        std::fs::create_dir(&kept).unwrap();
        for e in std::fs::read_dir(dir.join("data")).unwrap().flatten() {
            if e.file_type().unwrap().is_file() {
                std::fs::copy(e.path(), kept.join(e.file_name())).unwrap();
            }
        }
        let core = core_at(&kept, &dir.join("dl")).await;
        let before = had;
        had = core.bootstrap_items().first().map_or(0, |i| i.downloaded);
        core.shutdown().await;
        // 4 MB, what comes in the two seconds until it is noticed, and in the second of a number.
        let lost = there.saturating_sub(had);
        assert!(lost <= 17 << 20, "{lost} of {there}");
        assert!(had >= before, "{had} after {before}");
    }
    // How much there is depends on when in those two seconds each kill came (8 to 20 MB seen). The
    // last start alone ran for more than two.
    assert!(had >= 4 << 20, "{had}");
    let before = sent(&server);
    let core = core_in(dir).await;
    core.set_network(WIFI);
    let item = core.bootstrap_items().remove(0);
    core.start_items(std::slice::from_ref(&item.id));
    let path = completed(&core, &item.id).await;
    assert_eq!(sha256_file(&path), expected_sha256(72, size));
    assert_eq!(files_in(&dir.join("dl")), ["a.bin"], "nothing left behind");
    let last = sent(&server) - before;
    assert!(last <= size - item.downloaded + (4 << 20), "{last}");
    core.shutdown().await;
}
