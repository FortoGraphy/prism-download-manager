//! Downloads given to the system's own downloader (iOS) and taken back, with real bytes.

mod common;

use common::*;
use prism_core::manager::{Core, Handoff, HandoffRange, HoldReason};
use prism_core::model::Status;
use prism_testserver::{ServerConfig, TestServer, expected_sha256};
use std::path::{Path, PathBuf};
use std::time::Duration;

const SIZE: u64 = 12 << 20;

/// What the system's downloader does with a range: the bytes land in a file of their own.
/// Returns the answer's status too.
async fn fetch(h: &Handoff, r: &HandoffRange, to: &Path) -> (u16, PathBuf) {
    let mut req = reqwest::Client::new()
        .get(&r.url)
        .header("Range", format!("bytes={}-{}", r.start, r.end));
    if let Some(v) = &h.if_range {
        req = req.header("If-Range", v);
    }
    for (k, v) in &r.headers {
        req = req.header(k, v);
    }
    let answer = req.send().await.unwrap();
    let status = answer.status().as_u16();
    let file = to.join(format!("CFNetwork{}.tmp", r.index));
    std::fs::write(&file, answer.bytes().await.unwrap()).unwrap();
    (status, file)
}

/// A server, and a download handed over with a part of it done.
async fn handed_over(dir: &Path, seed: u32) -> (TestServer, Core, Handoff) {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let core = core_in(dir).await;
    let url = server.url(&format!("/file/a.bin?size={SIZE}&seed={seed}&throttle=1M"));
    let id = add(&core, link(url));
    downloaded(&core, &id, 2 << 20).await;
    let h = core.handoff(&id).await.unwrap().expect("a plain file");
    server.reset_stats();
    (server, core, h)
}

/// A copy of the app's data as it is on the disk now: what a killed app leaves behind.
fn copy_data(dir: &Path, name: &str) -> PathBuf {
    let to = dir.join(name);
    std::fs::create_dir_all(&to).unwrap();
    for e in std::fs::read_dir(dir.join("data")).unwrap().flatten() {
        if e.file_type().unwrap().is_file() {
            // Windows doesn't let a file be read while the database holds a lock on it.
            let mut tries = 0;
            while let Err(err) = std::fs::copy(e.path(), to.join(e.file_name())) {
                tries += 1;
                assert!(tries < 100, "{:?}: {err}", e.path());
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
    to
}

/// It goes on after a pause, or in another network, and the app leaves the screen before the
/// server has answered: the system gets it all the same. It was left to Prism, whose downloads
/// stop with the app.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_that_still_connects_is_handed_over() {
    let tmp = tempfile::tempdir().unwrap();
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let core = core_in(tmp.path()).await;
    let slow = format!("/file/a.bin?size={SIZE}&seed=66&throttle=1M&ttfb_ms=2000");
    let id = add(&core, link(server.url(&slow)));
    assert!(!core.handoff_possible(&id), "nobody knows its size yet");
    downloaded(&core, &id, 2 << 20).await;
    core.pause_items(std::slice::from_ref(&id));
    until("not paused", || at_rest(&core, &id) == Some(Status::Paused)).await;
    let had = core.item(&id).unwrap().downloaded;
    core.start_items(std::slice::from_ref(&id));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(core.item(&id).unwrap().status, Status::Connecting);
    assert!(core.handoff_possible(&id));
    let h = core.handoff(&id).await.unwrap().expect("a plain file");
    assert!(h.downloaded >= had && h.total_size == SIZE, "{had}: {h:?}");

    // Taken back at once it goes on from there, and is whole.
    core.handoff_finish(&id).await.unwrap();
    let path = completed(&core, &id).await;
    assert_eq!(sha256_file(&path), expected_sha256(66, SIZE));
    core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_system_brings_the_rest_across_a_restart() {
    let tmp = tempfile::tempdir().unwrap();
    let (server, core, h) = handed_over(tmp.path(), 61).await;
    let id = h.id.clone();
    assert!((1..=4).contains(&h.ranges.len()), "{:?}", h.ranges);
    assert_eq!(h.total_size, SIZE);
    assert!(h.if_range.is_some() && h.downloaded >= 2 << 20);
    let asked: u64 = h.ranges.iter().map(|r| r.end + 1 - r.start).sum();
    assert!(asked >= SIZE - h.downloaded && asked < SIZE, "{asked}");

    // It is the system's now.
    assert_eq!(core.item(&id).unwrap().status, Status::Queued);
    assert_eq!(core.holds()[&id].reason, HoldReason::System);
    core.start_items(std::slice::from_ref(&id));
    core.pause_items(std::slice::from_ref(&id));
    core.pause_all();
    core.resume_all();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(at_rest(&core, &id), Some(Status::Queued));
    assert_eq!(server.stats().total_requests(), 0);
    assert_eq!(core.handoff(&id).await.unwrap().as_ref(), Some(&h));
    core.shutdown().await;
    drop(core);

    let core = core_in(tmp.path()).await;
    assert_eq!(core.handoffs(), std::slice::from_ref(&h));
    assert_eq!(core.holds()[&id].reason, HoldReason::System);
    assert_eq!(core.item(&id).unwrap().status, Status::Queued);
    let mut missing = SIZE - h.downloaded;
    for r in &h.ranges {
        let before = missing;
        // In two goes: the beginning, then the rest of it.
        let half = HandoffRange {
            end: r.start + (r.end - r.start) / 2,
            ..r.clone()
        };
        let rest = HandoffRange {
            start: half.end + 1,
            ..r.clone()
        };
        for piece in [half, rest] {
            let (status, file) = fetch(&h, &piece, tmp.path()).await;
            assert_eq!(status, 206);
            let now = core.handoff_apply(&id, piece.start, &file).await.unwrap();
            // A range begins with a bit that is here already; the half of a short one is only that.
            assert!(now <= missing, "{now} {missing}");
            missing = now;
            assert_eq!(core.item(&id).unwrap().downloaded, SIZE - missing);
        }
        assert!(missing < before, "{missing} {before}");
    }
    assert_eq!(missing, 0);
    let asked = server.stats().total_requests();
    core.handoff_finish(&id).await.unwrap();
    let path = completed(&core, &id).await;
    assert_eq!(sha256_file(&path), expected_sha256(61, SIZE));
    assert_eq!(files_in(&tmp.path().join("dl")), ["a.bin"]);
    assert!(sent(&server) < SIZE);
    assert!(
        server.stats().total_requests() <= asked + 1,
        "nothing left to download"
    );
    assert!(core.handoffs().is_empty() && core.holds().is_empty());
    core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn prism_downloads_what_the_system_left_out() {
    let tmp = tempfile::tempdir().unwrap();
    let (server, core, h) = handed_over(tmp.path(), 62).await;
    // The first third of one range only.
    let r = &h.ranges[0];
    let piece = HandoffRange {
        end: r.start + (r.end - r.start) / 3,
        ..r.clone()
    };
    let (_, file) = fetch(&h, &piece, tmp.path()).await;
    let missing = core.handoff_apply(&h.id, r.start, &file).await.unwrap();
    assert!(missing > 0);
    server.reset_stats();
    core.handoff_finish(&h.id).await.unwrap();
    let path = completed(&core, &h.id).await;
    assert_eq!(sha256_file(&path), expected_sha256(62, SIZE));
    let resent = sent(&server);
    assert!(resent >= missing && resent < missing + SIZE / 4, "{resent}");
    core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_piece_that_does_not_fit_changes_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let (_server, core, h) = handed_over(tmp.path(), 63).await;
    let id = h.id.as_str();
    let before = core.item(id).unwrap();
    let r = &h.ranges[0];
    let (_, good) = fetch(&h, r, tmp.path()).await;
    let mut long = std::fs::read(&good).unwrap();
    long.push(0);
    let bad = tmp.path().join("bad.tmp");
    std::fs::write(&bad, &long).unwrap();
    assert!(core.handoff_apply(id, r.start, &bad).await.is_err());
    std::fs::write(&bad, b"").unwrap();
    assert!(core.handoff_apply(id, r.start, &bad).await.is_err());
    assert!(core.handoff_apply(id, SIZE, &good).await.is_err());
    // One byte later, the same bytes reach past the range's end.
    assert!(core.handoff_apply(id, r.start + 1, &good).await.is_err());
    let gone = tmp.path().join("gone.tmp");
    assert!(core.handoff_apply(id, r.start, &gone).await.is_err());
    assert!(core.handoff_apply("nobody", 0, &good).await.is_err());
    let after = core.item(id).unwrap();
    assert_eq!(
        (after.downloaded, after.resume),
        (before.downloaded, before.resume)
    );

    // Given back, it is paused and goes on when asked.
    core.handoff_cancel(id).await.unwrap();
    assert_eq!(at_rest(&core, id), Some(Status::Paused));
    assert!(core.handoff_apply(id, r.start, &good).await.is_err());
    assert!(core.handoff_cancel(id).await.is_err());
    assert!(core.handoff_finish(id).await.is_err());
    core.start_items(&[id.to_string()]);
    let path = completed(&core, id).await;
    assert_eq!(sha256_file(&path), expected_sha256(63, SIZE));
    core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_file_changed_on_the_server_is_never_mixed() {
    let tmp = tempfile::tempdir().unwrap();
    let (server, core, h) = handed_over(tmp.path(), 64).await;
    server.set_version("a.bin", 2);
    let r = h.ranges.last().unwrap();
    // With If-Range the server sends the whole new file: it can't be taken for the range.
    let (status, file) = fetch(&h, r, tmp.path()).await;
    assert_eq!(status, 200);
    assert!(core.handoff_apply(&h.id, r.start, &file).await.is_err());
    // Prism finds out too, and says so as for any download.
    core.handoff_finish(&h.id).await.unwrap();
    until("not noticed", || {
        at_rest(&core, &h.id) == Some(Status::Failed)
    })
    .await;
    let error = core.item(&h.id).unwrap().error.unwrap();
    assert!(error.contains("has changed"), "{error}");
    core.redownload(&h.id).unwrap();
    let path = completed(&core, &h.id).await;
    let whole = std::fs::read(&file).unwrap();
    assert_eq!(whole.len() as u64, SIZE);
    assert!(std::fs::read(&path).unwrap() == whole, "the new version");
    core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn killed_between_two_pieces_nothing_is_lost_or_counted_twice() {
    let tmp = tempfile::tempdir().unwrap();
    let (_server, core, h) = handed_over(tmp.path(), 65).await;
    let id = h.id.as_str();
    let r = &h.ranges[0];
    let cut = r.start + (r.end - r.start) / 2;
    let first = HandoffRange {
        end: cut - 1,
        ..r.clone()
    };
    let (_, a) = fetch(&h, &first, tmp.path()).await;
    let missing = core.handoff_apply(id, r.start, &a).await.unwrap();
    // Killed right after: another app starts with what is on the disk.
    let data = copy_data(tmp.path(), "killed");
    core.shutdown().await;
    drop(core);
    let core = core_at(&data, &tmp.path().join("dl")).await;
    assert_eq!(core.handoffs(), std::slice::from_ref(&h));
    assert_eq!(core.item(id).unwrap().downloaded, SIZE - missing);
    // The app doesn't know that the first piece was taken and gives it once more.
    assert_eq!(core.handoff_apply(id, r.start, &a).await.unwrap(), missing);
    let second = HandoffRange {
        start: cut,
        ..r.clone()
    };
    let mut left = missing;
    for piece in std::iter::once(&second).chain(&h.ranges[1..]) {
        let (_, file) = fetch(&h, piece, tmp.path()).await;
        left = core.handoff_apply(id, piece.start, &file).await.unwrap();
    }
    assert_eq!(left, 0);
    core.handoff_finish(id).await.unwrap();
    let path = completed(&core, id).await;
    assert_eq!(sha256_file(&path), expected_sha256(65, SIZE));
    core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn only_plain_files_that_can_continue_are_handed_over() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let size = 3 << 20;
    for (n, how) in ["ranges=0", "chunked=1", "auth=digest"].iter().enumerate() {
        let mut item = link(server.url(&format!(
            "/file/{n}.bin?size={size}&seed={n}&throttle=1M&{how}"
        )));
        if how.starts_with("auth") {
            (item.username, item.password) = (Some("user".into()), Some("pass".into()));
        }
        let id = add(&core, item);
        downloaded(&core, &id, 256 << 10).await;
        assert_eq!(core.handoff(&id).await.unwrap(), None, "{how}");
        // It never noticed.
        let path = completed(&core, &id).await;
        assert_eq!(sha256_file(&path), expected_sha256(n as u64, size), "{how}");
        assert_eq!(core.handoff(&id).await.unwrap(), None, "finished");
    }
    assert!(core.handoff("nobody").await.is_err());
    core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn deleting_and_downloading_again_end_a_handoff() {
    let tmp = tempfile::tempdir().unwrap();
    let (server, core, h) = handed_over(tmp.path(), 66).await;
    core.redownload(&h.id).unwrap();
    let path = completed(&core, &h.id).await;
    assert_eq!(sha256_file(&path), expected_sha256(66, SIZE));
    assert!(core.handoffs().is_empty());

    let url = server.url(&format!("/file/b.bin?size={SIZE}&seed=67&throttle=1M"));
    let id = add(&core, link(url));
    downloaded(&core, &id, 1 << 20).await;
    core.handoff(&id).await.unwrap().unwrap();
    core.delete_items(std::slice::from_ref(&id), true, true)
        .await
        .unwrap();
    assert!(core.handoffs().is_empty() && core.holds().is_empty());
    assert_eq!(files_in(&tmp.path().join("dl")), ["a.bin"]);
    core.shutdown().await;
}
