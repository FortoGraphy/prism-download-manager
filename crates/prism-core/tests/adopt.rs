//! Files the system's downloader fetched whole while Prism didn't run (the iOS Share sheet).

mod common;

use common::*;
use prism_core::events::CoreEvent;
use prism_core::manager::{Core, NewItem, StartMode};
use prism_core::model::{ItemKind, Status};
use prism_testserver::{ServerConfig, TestServer, expected_sha256, sha256_hex};
use std::path::{Path, PathBuf};

fn fetched(dir: &Path, data: &[u8]) -> PathBuf {
    let file = dir.join("CFNetworkDownload_x1.tmp");
    std::fs::write(&file, data).unwrap();
    file
}

fn finished(core: &Core, id: &str) -> bool {
    core.item(id).unwrap().status == Status::Completed
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_fetched_file_completes_the_last_matching_link_in_a_batch() {
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let url = "https://example.com/report.pdf";
    let entries = (1..=8)
        .map(|n| NewItem {
            save_dir: Some(tmp.path().join(format!("copy-{n}"))),
            ..link(url.into())
        })
        .collect();
    let items = core.add_items(entries, StartMode::Later).unwrap();
    let last = items.last().unwrap();
    assert_eq!(core.already_listed(url).as_ref(), Some(&last.id));
    let file = fetched(tmp.path(), b"report");
    let item = core.adopt_file(link(url.into()), &file).await.unwrap();
    assert_eq!(item.id, last.id);
    assert_eq!(item.path(), last.path());
    assert!(!finished(&core, &items[0].id));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_fetched_file_joins_the_list_like_a_finished_download() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let mut rx = core.subscribe();
    let dl = tmp.path().join("dl");
    let url = server.url("/file/report.pdf?size=5000&seed=9");
    let file = fetched(tmp.path(), b"first");
    let item = core.adopt_file(link(url.clone()), &file).await.unwrap();
    assert!(finished(&core, &item.id));
    assert_eq!(item.path(), dl.join("report.pdf"));
    assert_eq!((item.size, item.downloaded), (Some(5), 5));
    assert_eq!(
        (item.kind, item.category.as_str()),
        (ItemKind::Http, "documents")
    );
    assert!(item.finished_at.is_some());
    assert_eq!(std::fs::read(item.path()).unwrap(), b"first");
    assert!(!file.exists(), "moved");
    let done = events(&mut rx, |e| match e {
        CoreEvent::Completed(i) => Some(i.id),
        _ => None,
    });
    assert_eq!(done, std::slice::from_ref(&item.id));

    // The same address once more: a second download, under a name of its own.
    let file = fetched(tmp.path(), b"second");
    let again = core.adopt_file(link(url), &file).await.unwrap();
    assert_ne!(again.id, item.id);
    assert_eq!(again.file_name, "report (1).pdf");
    assert_eq!(std::fs::read(again.path()).unwrap(), b"second");
    assert_eq!(std::fs::read(item.path()).unwrap(), b"first");

    // It survives a restart, and "Download again" works.
    core.shutdown().await;
    drop(core);
    let core = core_in(tmp.path()).await;
    assert!(finished(&core, &item.id));
    core.redownload(&item.id).unwrap();
    let path = completed(&core, &item.id).await;
    assert_eq!(sha256_file(&path), expected_sha256(9, 5000));
    core.shutdown().await;
}

/// "Download again" that the system finishes: one file, the new one, where the old one was.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn downloaded_again_by_the_system_it_takes_the_old_ones_place() {
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let url = "http://127.0.0.1:9/report.pdf".to_string();
    let file = fetched(tmp.path(), b"first");
    let item = core.adopt_file(link(url.clone()), &file).await.unwrap();
    core.redownload(&item.id).unwrap();
    assert_eq!(std::fs::read(item.path()).unwrap(), b"first");
    let file = fetched(tmp.path(), b"second");
    let again = core.adopt_file(link(url), &file).await.unwrap();
    assert_eq!((&again.id, again.path()), (&item.id, item.path()));
    assert_eq!(std::fs::read(item.path()).unwrap(), b"second");
    let files = std::fs::read_dir(&item.save_dir).unwrap().count();
    assert_eq!(files, 1);
    assert!(finished(&core, &item.id));
    core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn names_come_from_the_app_the_address_then_the_file() {
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    for (name, url, expected) in [
        (
            Some("Holiday: 1.zip"),
            "https://site.example/get/7.zip",
            None,
        ),
        (
            None,
            "https://site.example/get/a%20b.zip?x=1",
            Some("a b.zip"),
        ),
        (Some("  "), "https://site.example/c.zip", Some("c.zip")),
        (
            None,
            "https://site.example/",
            Some("CFNetworkDownload_x1.tmp"),
        ),
        (
            None,
            "https://site.example",
            Some("CFNetworkDownload_x1 (1).tmp"),
        ),
    ] {
        let new = NewItem {
            file_name: name.map(String::from),
            // A page's address says nothing about what the system brought.
            ..link(url.into())
        };
        let file = fetched(tmp.path(), url.as_bytes());
        let item = core.adopt_file(new, &file).await.unwrap();
        assert_eq!(item.kind, ItemKind::Http);
        match expected {
            Some(e) => assert_eq!(item.file_name, e, "{url}"),
            None => assert!(item.file_name.ends_with("1.zip"), "{}", item.file_name),
        }
        assert_eq!(std::fs::read(item.path()).unwrap(), url.as_bytes());
    }
    core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_file_that_cannot_be_taken_leaves_everything_as_it_was() {
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let url = "https://site.example/a.zip";
    let gone = tmp.path().join("gone.tmp");
    assert!(core.adopt_file(link(url.into()), &gone).await.is_err());
    let file = fetched(tmp.path(), b"abc");
    let wrong = NewItem {
        checksum: Some("00".repeat(32)),
        ..link(url.into())
    };
    let e = core.adopt_file(wrong, &file).await.unwrap_err();
    assert!(e.to_string().contains("checksum"), "{e}");
    assert_eq!(std::fs::read(&file).unwrap(), b"abc");
    assert!(core.bootstrap_items().is_empty());
    assert!(files_in(&tmp.path().join("dl")).is_empty());
    let right = NewItem {
        checksum: Some(sha256_hex(b"abc")),
        ..link(url.into())
    };
    core.adopt_file(right, &file).await.unwrap();
    assert_eq!(files_in(&tmp.path().join("dl")), ["a.zip"]);
    core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_unfinished_download_of_the_address_gets_the_file() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let dl = tmp.path().join("dl");
    // Failed, never started, running with a part file, and given to the system.
    let failed = add(&core, link(server.url("/nothing/a.bin")));
    until("not failed", || {
        core.item(&failed).unwrap().status == Status::Failed
    })
    .await;
    let later = core
        .add_items(
            vec![link("https://site.example/b.bin".into())],
            StartMode::Later,
        )
        .unwrap()[0]
        .id
        .clone();
    let slow = |n: &str| server.url(&format!("/file/{n}?size=20000000&seed=5&throttle=256K"));
    let running = add(&core, link(slow("c.bin")));
    let system = add(&core, link(slow("d.bin")));
    for id in [&running, &system] {
        downloaded(&core, id, 128 << 10).await;
    }
    core.handoff(&system).await.unwrap().unwrap();

    // A file that isn't there doesn't even stop the running one.
    let url = core.item(&running).unwrap().url;
    let gone = tmp.path().join("gone.tmp");
    assert!(core.adopt_file(link(url), &gone).await.is_err());
    assert!(core.item(&running).unwrap().status.is_active());

    for (id, name) in [
        (&failed, "a.bin"),
        (&later, "b.bin"),
        (&running, "c.bin"),
        (&system, "d.bin"),
    ] {
        let url = core.item(id).unwrap().url;
        let file = fetched(tmp.path(), name.as_bytes());
        let item = core.adopt_file(link(url), &file).await.unwrap();
        assert_eq!(&item.id, id);
        assert!(finished(&core, id));
        assert_eq!((&item.error, &item.resume), (&None, &None));
        assert_eq!(item.path(), dl.join(name));
        assert_eq!(std::fs::read(item.path()).unwrap(), name.as_bytes());
    }
    assert_eq!(core.bootstrap_items().len(), 4);
    assert_eq!(files_in(&dl), ["a.bin", "b.bin", "c.bin", "d.bin"]);
    assert!(core.handoffs().is_empty() && core.holds().is_empty());
    core.shutdown().await;
}
