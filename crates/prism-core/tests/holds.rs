//! Downloads that wait for the connection or the charger, as the app on a phone reports them.

mod common;

use axum::extract::Path as UrlPath;
use axum::routing::get;
use common::*;
use prism_core::events::CoreEvent;
use prism_core::manager::{
    Core, HoldReason, ItemPatch, MeteredRules, NewItem, metered_declined, metered_let_through,
    wifi_only,
};
use prism_core::model::Status;
use prism_testserver::{ServerConfig, TestServer, expected_sha256, sha256_hex};
use std::time::{Duration, Instant};

const SIZE: u64 = 6 << 20;

/// A file that takes a few seconds: 512 KiB/s for each connection.
fn slow(server: &TestServer, name: &str, seed: u32) -> String {
    server.url(&format!(
        "/file/{name}?size={SIZE}&seed={seed}&throttle=524288"
    ))
}

/// Waits for a held download to stop and says how long it took.
async fn held(core: &Core, id: &str, why: HoldReason) -> Duration {
    let begun = Instant::now();
    until("still running", || {
        at_rest(core, id) == Some(Status::Queued)
    })
    .await;
    let took = begun.elapsed();
    assert_eq!(core.holds().get(id).map(|h| h.reason), Some(why));
    assert_eq!(core.item(id).unwrap().error, None);
    took
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_download_waits_for_the_connection_and_goes_on_by_itself() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let id = add(&core, link(slow(&server, "a.bin", 21)));
    downloaded(&core, &id, 512 << 10).await;
    assert!(core.holds().is_empty());

    let mut rx = core.subscribe();
    core.set_network(OFFLINE);
    let took = held(&core, &id, HoldReason::Offline).await;
    assert!(took < Duration::from_secs(2), "{took:?}");
    let before = core.item(&id).unwrap();
    assert!(before.downloaded >= 512 << 10 && before.resume.is_some());
    let hold = core.holds()[&id];
    assert_eq!(
        (hold.size, hold.downloaded),
        (Some(SIZE), before.downloaded)
    );
    assert!(!hold.needs_permission);
    let changed = |ev| matches!(ev, CoreEvent::HoldsChanged | CoreEvent::Failed(_)).then_some(ev);
    let mut news = Vec::new();
    until("nobody was told", || {
        news.extend(events(&mut rx, changed));
        !news.is_empty()
    })
    .await;
    assert!(
        news.iter().all(|e| matches!(e, CoreEvent::HoldsChanged)),
        "waiting isn't a failure"
    );

    // Nothing asks the server meanwhile, whatever the user starts.
    server.reset_stats();
    core.start_items(std::slice::from_ref(&id));
    core.resume_all();
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert_eq!(at_rest(&core, &id), Some(Status::Queued));
    assert_eq!(server.stats().total_requests(), 0);

    core.set_network(WIFI);
    let path = completed(&core, &id).await;
    assert_eq!(sha256_file(&path), expected_sha256(21, SIZE));
    assert!(core.holds().is_empty());
    assert!(!events(&mut rx, changed).is_empty());
    let again = sent(&server);
    assert!(again < SIZE - before.downloaded / 2, "resent {again}");
    core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mobile_data_needs_a_permission() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    core.set_metered_allowed(false);
    core.set_network(MOBILE);
    let small = |n: u32| server.url(&format!("/file/{n}.bin?size=200000&seed={n}"));
    let (a, b) = (add(&core, link(small(1))), add(&core, link(small(2))));
    let home = add(
        &core,
        NewItem {
            wifi_only: Some(true),
            ..link(small(3))
        },
    );
    for (id, ask) in [(&a, true), (&b, true), (&home, false)] {
        held(&core, id, HoldReason::Wifi).await;
        assert_eq!(core.holds()[id].needs_permission, ask);
        assert_eq!(wifi_only(&core.item(id).unwrap()), !ask);
    }
    assert_eq!(server.stats().total_requests(), 0);

    // Once, for this one.
    core.allow_metered(std::slice::from_ref(&a));
    let path = completed(&core, &a).await;
    assert_eq!(sha256_file(&path), expected_sha256(1, 200_000));
    assert_eq!(core.holds().len(), 2);
    core.redownload(&a).unwrap();
    held(&core, &a, HoldReason::Wifi).await;
    assert!(core.holds()[&a].needs_permission, "not for the next time");
    core.delete_items(std::slice::from_ref(&a), true, true)
        .await
        .unwrap();

    // For all but the ones kept to Wi-Fi.
    core.set_metered_allowed(true);
    completed(&core, &b).await;
    held(&core, &home, HoldReason::Wifi).await;
    core.update_item(
        &home,
        ItemPatch {
            wifi_only: Some(false),
            ..Default::default()
        },
    )
    .unwrap();
    completed(&core, &home).await;
    core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn keeping_a_running_download_to_wifi_stops_it() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    core.update_settings(&serde_json::json!({"downloads": {"maxSimultaneous": 1}}))
        .unwrap();
    core.set_network(MOBILE);
    let a = add(&core, link(slow(&server, "a.bin", 4)));
    downloaded(&core, &a, 256 << 10).await;
    let next = add(&core, link(server.url("/file/b.bin?size=100000&seed=5")));
    assert_eq!(core.item(&next).unwrap().status, Status::Queued);
    assert!(core.holds().is_empty(), "it waits for its turn only");
    let keep = |on| ItemPatch {
        wifi_only: Some(on),
        ..Default::default()
    };
    core.update_item(&a, keep(true)).unwrap();
    held(&core, &a, HoldReason::Wifi).await;
    // A waiting download doesn't keep the only place from the others.
    completed(&core, &next).await;
    assert_eq!(at_rest(&core, &a), Some(Status::Queued));
    core.update_item(&a, keep(false)).unwrap();
    let path = completed(&core, &a).await;
    assert_eq!(sha256_file(&path), expected_sha256(4, SIZE));
    core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_the_user_does_with_a_waiting_download_counts() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let [a, b, c] = [31, 32, 33].map(|n| add(&core, link(slow(&server, &format!("{n}.bin"), n))));
    for id in [&a, &b, &c] {
        downloaded(&core, id, 128 << 10).await;
    }
    core.set_power_hold(true);
    // Paused while it still stops for the hold, and once it waits.
    core.pause_items(std::slice::from_ref(&a));
    held(&core, &b, HoldReason::Power).await;
    core.pause_items(std::slice::from_ref(&b));
    for id in [&a, &b] {
        until("not paused", || at_rest(&core, id) == Some(Status::Paused)).await;
    }
    held(&core, &c, HoldReason::Power).await;
    core.delete_items(std::slice::from_ref(&c), true, true)
        .await
        .unwrap();
    assert!(core.item(&c).is_none());
    assert!(core.holds().is_empty());
    // Started: it waits again.
    core.start_items(std::slice::from_ref(&a));
    held(&core, &a, HoldReason::Power).await;

    core.set_power_hold(false);
    let path = completed(&core, &a).await;
    assert_eq!(sha256_file(&path), expected_sha256(31, SIZE));
    assert_eq!(at_rest(&core, &b), Some(Status::Paused));
    assert_eq!(files_in(&tmp.path().join("dl")).len(), 2, "a and b's part");
    core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_waiting_download_still_waits_after_a_restart() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let (a, b) = {
        let core = core_in(tmp.path()).await;
        core.set_metered_allowed(false);
        core.set_network(WIFI);
        let a = add(&core, link(slow(&server, "a.bin", 41)));
        downloaded(&core, &a, 512 << 10).await;
        core.set_network(MOBILE);
        held(&core, &a, HoldReason::Wifi).await;
        let b = add(&core, link(server.url("/file/b.bin?size=100000&seed=42")));
        core.shutdown().await;
        (a, b)
    };
    server.reset_stats();
    let core = core_in(tmp.path()).await;
    // Before the app says anything about the connection: it may still cost money.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    for id in [&a, &b] {
        assert_eq!(at_rest(&core, id), Some(Status::Queued));
        assert_eq!(core.holds()[id].reason, HoldReason::Wifi);
    }
    assert_eq!(server.stats().total_requests(), 0);
    core.set_network(WIFI);
    assert_eq!(
        sha256_file(&completed(&core, &a).await),
        expected_sha256(41, SIZE)
    );
    completed(&core, &b).await;
    core.shutdown().await;
}

/// The downloads hear of a lost connection before the app does: what failed in that moment waits
/// too, instead of asking the user to start it again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_failed_just_before_the_connection_went_waits_for_it() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    core.set_network(WIFI);
    let id = add(&core, link(server.url("/blob/late.bin")));
    until("not failed", || at_rest(&core, &id) == Some(Status::Failed)).await;
    assert!(core.holds().is_empty());
    core.set_network(OFFLINE);
    held(&core, &id, HoldReason::Offline).await;
    server.put_blob("late.bin", vec![5u8; 1000], "application/octet-stream");
    core.set_network(WIFI);
    let path = completed(&core, &id).await;
    assert_eq!(std::fs::read(path).unwrap(), vec![5u8; 1000]);
    core.shutdown().await;
}

/// What was allowed in the last run was for its connection: the phone may be abroad by now.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nothing_starts_before_the_connection_of_this_run_is_known() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let allowed = MeteredRules {
        downloads: true,
        permitted: true,
        torrents: true,
        abroad: false,
    };
    let next = {
        let core = core_in(tmp.path()).await;
        core.update_settings(
            &serde_json::json!({"downloads": {"maxSimultaneous": 1, "continueOnStart": true}}),
        )
        .unwrap();
        core.set_metered_rules(allowed);
        core.set_network(WIFI);
        let first = add(&core, link(slow(&server, "a.bin", 61)));
        downloaded(&core, &first, 128 << 10).await;
        let next = add(&core, link(server.url("/file/b.bin?size=100000&seed=62")));
        assert_eq!(core.item(&next).unwrap().status, Status::Queued);
        core.shutdown().await;
        next
    };
    server.reset_stats();
    let core = core_in(tmp.path()).await;
    // The news about the battery say nothing about the connection.
    core.set_power_hold(false);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(server.stats().total_requests(), 0);
    let hold = core.holds()[&next];
    assert_eq!(hold.reason, HoldReason::Wifi);
    assert!(!hold.needs_permission, "nobody knows what to ask for yet");
    core.set_metered_rules(allowed);
    core.set_network(MOBILE);
    let path = completed(&core, &next).await;
    assert_eq!(sha256_file(&path), expected_sha256(62, 100_000));
    core.shutdown().await;
}

/// A stream whose pieces take a while: 40 pieces of 50 KB, each after 100 ms.
async fn slow_stream() -> (String, Vec<u8>) {
    let piece = |n: usize| -> Vec<u8> {
        (0..50_000usize)
            .map(|i| {
                if i % 188 == 0 {
                    0x47
                } else {
                    (i * 7 + n) as u8
                }
            })
            .collect()
    };
    let list = async || {
        let mut m = String::from("#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:4\n");
        for n in 0..40 {
            m += &format!("#EXTINF:4.0,\n{n}.ts\n");
        }
        m + "#EXT-X-ENDLIST\n"
    };
    let app = axum::Router::new().route("/list.m3u8", get(list)).route(
        "/{piece}",
        get(async move |UrlPath(name): UrlPath<String>| {
            tokio::time::sleep(Duration::from_millis(100)).await;
            piece(name.trim_end_matches(".ts").parse().unwrap())
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/list.m3u8", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url, (0..40).flat_map(piece).collect())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stream_waits_too() {
    let (url, bytes) = slow_stream().await;
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    // The pieces are not real video: kept as downloaded (no ffmpeg remux).
    core.update_settings(&serde_json::json!({
        "video": {"ffmpegPath": tmp.path().join("no-ffmpeg.exe")},
        "downloads": {"defaultConnections": 2},
    }))
    .unwrap();
    let id = add(&core, link(url));
    downloaded(&core, &id, 200_000).await;
    core.set_network(OFFLINE);
    let took = held(&core, &id, HoldReason::Offline).await;
    assert!(took < Duration::from_secs(2), "{took:?}");
    core.set_network(WIFI);
    let path = completed(&core, &id).await;
    assert_eq!(sha256_file(&path), sha256_hex(&bytes));
    core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn moving_to_another_network_costs_a_download_nothing() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let mut rx = core.subscribe();
    let id = add(&core, link(slow(&server, "a.bin", 51)));
    for step in 1..=3 {
        downloaded(&core, &id, step * (512 << 10)).await;
        let before = server.stats().total_connections();
        core.network_changed();
        until("no new connection", || {
            server.stats().total_connections() > before
        })
        .await;
    }
    let path = completed(&core, &id).await;
    assert_eq!(sha256_file(&path), expected_sha256(51, SIZE));
    let failed = events(&mut rx, |e| matches!(e, CoreEvent::Failed(_)).then_some(()));
    assert!(failed.is_empty());
    let total = sent(&server);
    assert!(total < SIZE + SIZE / 2, "sent {total}");
    core.shutdown().await;
}

/// The desktop never says anything about the connection.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nothing_waits_when_no_app_reports_the_connection() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let mut rx = core.subscribe();
    let id = add(
        &core,
        NewItem {
            wifi_only: Some(true),
            ..link(server.url("/file/a.bin?size=300000&seed=6"))
        },
    );
    completed(&core, &id).await;
    assert!(core.holds().is_empty());
    assert!(core.seeding().is_empty());
    let phone =
        |e: CoreEvent| matches!(e, CoreEvent::HoldsChanged | CoreEvent::Seeding(_)).then_some(());
    assert!(events(&mut rx, phone).is_empty());
    assert!(core.free_space(tmp.path()).unwrap() > 0);
    // A folder that will be made counts as where it will be.
    assert!(core.free_space(&tmp.path().join("new/folder")).is_some());
    assert_eq!(core.bootstrap_items().len(), 1);
    core.shutdown().await;
}

/// The server is gone. The engine's speed is an average that falls only slowly, so a download that
/// got nothing any more still had megabytes a second and a time left.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_that_tries_again_has_no_speed() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let id = add(&core, link(slow(&server, "a.bin", 24)));
    downloaded(&core, &id, 1 << 20).await;
    let now = || core.item_details(&id).and_then(|d| d.progress).unwrap();
    until("no speed", || now().speed > 0).await;
    let mut rx = core.subscribe();
    drop(server);
    until("it doesn't notice", || {
        let p = now();
        if p.status == Status::Retrying {
            assert_eq!((p.speed, p.eta_secs), (0, None));
        }
        p.status == Status::Retrying
    })
    .await;
    // Nor in what the list hears four times a second.
    let mut told = 0;
    until("nobody was told", || {
        let news = events(&mut rx, |e| match e {
            CoreEvent::Progress(all) => Some(all),
            _ => None,
        });
        for p in news.into_iter().flatten() {
            if p.status == Status::Retrying {
                assert_eq!((p.speed, p.eta_secs), (0, None));
                told += 1;
            }
        }
        told >= 3
    })
    .await;
    core.shutdown().await;
}

/// Abroad, or with downloads on mobile data turned off, a permission given before doesn't count.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_permission_counts_only_where_the_rules_let_it() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let rules = |downloads, permitted| MeteredRules {
        downloads,
        permitted,
        torrents: true,
        abroad: false,
    };
    core.set_metered_rules(rules(false, true));
    core.set_network(MOBILE);
    let id = add(&core, link(slow(&server, "a.bin", 23)));
    held(&core, &id, HoldReason::Wifi).await;
    assert!(core.holds()[&id].needs_permission);
    core.allow_metered(std::slice::from_ref(&id));
    downloaded(&core, &id, 256 << 10).await;
    core.set_metered_rules(rules(false, false));
    held(&core, &id, HoldReason::Wifi).await;
    assert!(!core.holds()[&id].needs_permission, "nothing to ask for");
    core.set_metered_rules(rules(false, true));
    let path = completed(&core, &id).await;
    assert_eq!(sha256_file(&path), expected_sha256(23, SIZE));
    core.shutdown().await;
}

/// From Wi-Fi straight to mobile data the connection is never lost, but what went over it is.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_failed_while_the_network_changed_goes_on_over_the_new_one() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    core.set_network(WIFI);
    let failed = |id: &str| at_rest(&core, id) == Some(Status::Failed);
    let missing = |name: &str| link(server.url(&format!("/blob/{name}")));
    // It hears of it before the app does…
    let before = add(&core, missing("a.bin"));
    until("not failed", || failed(&before)).await;
    server.put_blob("a.bin", vec![5u8; 1000], "application/octet-stream");
    core.set_network(MOBILE);
    completed(&core, &before).await;
    // …or after it. Once: an address that really is wrong fails.
    server.reset_stats();
    let after = add(&core, missing("b.bin"));
    until("not failed", || failed(&after)).await;
    let asked = server.stats().total_requests();
    assert!((2..=6).contains(&asked), "{asked}");
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(failed(&after));
    // Another Wi-Fi counts too.
    server.put_blob("b.bin", vec![6u8; 1000], "application/octet-stream");
    core.network_changed();
    completed(&core, &after).await;
    core.shutdown().await;
}

/// "Wait for Wi-Fi" said of one download is above whatever is allowed later, and lasts as long as
/// the download does.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_refused_download_waits_for_wifi_whatever_is_allowed() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    core.set_metered_allowed(false);
    core.set_network(MOBILE);
    let id = add(&core, link(slow(&server, "a.bin", 31)));
    let ids = std::slice::from_ref(&id);
    held(&core, &id, HoldReason::Wifi).await;
    // The last word counts, also about one that runs.
    core.choose_metered(ids);
    downloaded(&core, &id, 256 << 10).await;
    core.decline_metered(ids);
    held(&core, &id, HoldReason::Wifi).await;
    core.set_metered_allowed(true);
    core.start_items(ids);
    tokio::time::sleep(Duration::from_millis(600)).await;
    held(&core, &id, HoldReason::Wifi).await;

    core.set_network(WIFI);
    downloaded(&core, &id, 1 << 20).await;
    core.set_network(MOBILE);
    held(&core, &id, HoldReason::Wifi).await;
    // The switch "Only on Wi-Fi" on and off again is a word about it too.
    let only = |on| ItemPatch {
        wifi_only: Some(on),
        ..Default::default()
    };
    core.update_item(&id, only(false)).unwrap();
    assert!(metered_declined(&core.item(&id).unwrap()), "it was off");
    core.update_item(&id, only(true)).unwrap();
    core.update_item(&id, only(false)).unwrap();
    assert!(!metered_declined(&core.item(&id).unwrap()));
    core.decline_metered(ids);
    held(&core, &id, HoldReason::Wifi).await;
    // The user starts it himself.
    core.undecline_metered(ids);
    core.start_items(ids);
    downloaded(&core, &id, 2 << 20).await;
    core.decline_metered(ids);
    core.set_network(WIFI);
    completed(&core, &id).await;
    assert!(
        !metered_declined(&core.item(&id).unwrap()),
        "not for the next time"
    );
    core.shutdown().await;
}

/// The server says how big a file is before anybody decides about it; not a byte is saved.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_waiting_file_learns_its_size() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    core.set_metered_allowed(false);
    core.set_network(MOBILE);
    let file = |rest: &str| add(&core, link(server.url(&format!("/file/a.bin?{rest}"))));
    let known = file("size=300000&seed=1");
    let silent = file("size=300000&seed=2&chunked=1");
    // A sign-in page instead of the file isn't its size.
    let page = file("size=300000&seed=3&type=text/html");
    let gone = add(&core, link(server.url("/status/404")));
    assert_eq!(core.learn_size(&known).await, Some(300_000));
    let item = core.item(&known).unwrap();
    assert_eq!(
        (item.size, item.downloaded, item.status),
        (Some(300_000), 0, Status::Queued)
    );
    for id in [&silent, &page, &gone] {
        assert_eq!(core.learn_size(id).await, None);
        assert_eq!(core.item(id).unwrap().size, None);
        held(&core, id, HoldReason::Wifi).await;
    }
    // What may be asked only once, or does something by being asked, isn't.
    server.reset_stats();
    let post = NewItem {
        method: Some("POST".into()),
        post_data: Some("a=1".into()),
        ..link(server.url("/file/a.bin?size=1000"))
    };
    let post = add(&core, post);
    assert_eq!(core.learn_size(&post).await, None);
    assert_eq!(core.learn_size("nobody").await, None);
    assert_eq!(server.stats().total_requests(), 0);
    core.shutdown().await;
}

/// How much of a download is on the disk's list right now, as an app started from it would see it.
async fn saved(dir: &std::path::Path, name: &str) -> u64 {
    let to = dir.join(name);
    std::fs::create_dir(&to).unwrap();
    for e in std::fs::read_dir(dir.join("data")).unwrap().flatten() {
        if e.file_type().unwrap().is_file() {
            std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
        }
    }
    let core = core_at(&to, &dir.join("dl")).await;
    let item = core.bootstrap_items().remove(0);
    core.shutdown().await;
    assert!(item.resume.is_some(), "it can go on from there");
    item.downloaded
}

/// A slow download: its state is saved every ten seconds, not every two, but at once when the
/// network changes, when the app goes to the background and when it is paused.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_phone_saves_a_slow_download_seldom_and_before_it_may_die() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let core = core_in(dir).await;
    core.set_network(WIFI);
    let url = server.url("/file/a.bin?size=50M&throttle=20000");
    let id = add(&core, link(url));
    let now = || core.item(&id).unwrap().downloaded;
    // The first state comes as soon as there is one.
    tokio::time::sleep(Duration::from_secs(5)).await;
    let first = saved(dir, "s1").await;
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert_eq!(saved(dir, "s2").await, first, "it isn't saved every time");
    tokio::time::sleep(Duration::from_secs(8)).await;
    let later = saved(dir, "s3").await;
    assert!(later > first, "{later}");

    let there = now();
    core.checkpoint().await;
    let kept = saved(dir, "s4").await;
    assert!(kept >= there, "to the background: {kept} of {there}");
    tokio::time::sleep(Duration::from_millis(2500)).await;
    let there = now();
    assert!(there > kept);
    core.set_network(MOBILE);
    core.network_changed();
    tokio::time::sleep(Duration::from_millis(700)).await;
    let kept = saved(dir, "s5").await;
    assert!(kept >= there, "another network: {kept} of {there}");
    tokio::time::sleep(Duration::from_millis(2500)).await;
    let there = now();
    core.pause_items(std::slice::from_ref(&id));
    until("not paused", || at_rest(&core, &id) == Some(Status::Paused)).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let kept = saved(dir, "s6").await;
    assert!(kept >= there, "paused: {kept} of {there}");
    core.shutdown().await;
}

/// The app says how often it wants to hear of what moves. The PC says nothing and hears it four
/// times a second.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn progress_comes_as_often_as_the_app_wants() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let url = server.url("/file/a.bin?size=50M&throttle=64K");
    let id = add(&core, link(url));
    downloaded(&core, &id, 256 << 10).await;
    let mut rx = core.subscribe();
    let mut heard = async |ms: u64| {
        events(&mut rx, Some);
        tokio::time::sleep(Duration::from_millis(ms)).await;
        events(&mut rx, |e| {
            matches!(e, CoreEvent::Progress(_)).then_some(())
        })
        .len()
    };
    let n = heard(2000).await;
    assert!((6..=9).contains(&n), "{n}");
    core.set_progress_every(Duration::from_millis(500));
    let n = heard(2000).await;
    assert!((3..=6).contains(&n), "{n}");
    core.set_progress_every(Duration::from_secs(1));
    let n = heard(3000).await;
    assert!((2..=5).contains(&n), "{n}");
    // Faster again: the first one at once.
    core.set_progress_every(Duration::from_millis(500));
    let n = heard(200).await;
    // A busy computer may take longer than that, and hear the next one too.
    assert!((1..=2).contains(&n), "{n}");
    core.shutdown().await;
}

/// A yes at home isn't one abroad, also for what runs already. One given abroad counts there, and
/// at home as well.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_permission_from_home_does_not_count_abroad() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let rules = |abroad| MeteredRules {
        downloads: false,
        permitted: true,
        torrents: true,
        abroad,
    };
    core.set_metered_rules(rules(false));
    core.set_network(MOBILE);
    let (a, b) = (
        add(&core, link(slow(&server, "a.bin", 41))),
        add(&core, link(slow(&server, "b.bin", 42))),
    );
    core.allow_metered(std::slice::from_ref(&a));
    core.choose_metered(std::slice::from_ref(&b));
    for id in [&a, &b] {
        downloaded(&core, id, 256 << 10).await;
    }
    core.set_metered_rules(rules(true));
    for id in [&a, &b] {
        held(&core, id, HoldReason::Wifi).await;
        assert!(core.holds()[id].needs_permission);
    }
    core.choose_metered(std::slice::from_ref(&b));
    let there = core.item(&b).unwrap().downloaded;
    downloaded(&core, &b, there + (256 << 10)).await;
    held(&core, &a, HoldReason::Wifi).await;
    // The app's own permission there doesn't become the user's by what he said at home.
    let c = add(&core, link(slow(&server, "c.bin", 44)));
    core.set_metered_rules(rules(false));
    core.choose_metered(std::slice::from_ref(&c));
    core.set_metered_rules(rules(true));
    assert!(!metered_let_through(&core.item(&c).unwrap()));
    core.allow_metered(std::slice::from_ref(&c));
    assert!(metered_let_through(&core.item(&c).unwrap()));
    // At home both go on.
    core.set_metered_rules(rules(false));
    for (id, seed) in [(&a, 41), (&b, 42)] {
        let path = completed(&core, id).await;
        assert_eq!(sha256_file(&path), expected_sha256(seed, SIZE));
        let request = core.item(id).unwrap().request.unwrap_or_default();
        for key in ["meteredOnce", "meteredChosen", "meteredAbroad"] {
            assert!(
                request.get(key).is_none(),
                "{key} is over with the download"
            );
        }
    }
    core.shutdown().await;
}

/// What the app allowed by itself was for what it knew then. The user's own yes is for the file.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn only_the_app_s_own_permission_is_taken_back() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    core.set_metered_allowed(false);
    core.set_network(MOBILE);
    let id = add(&core, link(slow(&server, "a.bin", 43)));
    let ids = std::slice::from_ref(&id);
    core.allow_metered(ids);
    downloaded(&core, &id, 256 << 10).await;
    core.withdraw_metered(ids);
    held(&core, &id, HoldReason::Wifi).await;
    core.allow_metered(ids);
    downloaded(&core, &id, 512 << 10).await;
    core.redownload(&id).unwrap();
    held(&core, &id, HoldReason::Wifi).await;
    assert_eq!(core.item(&id).unwrap().downloaded, 0);

    core.choose_metered(ids);
    downloaded(&core, &id, 256 << 10).await;
    core.withdraw_metered(ids);
    core.redownload(&id).unwrap();
    let path = completed(&core, &id).await;
    assert_eq!(sha256_file(&path), expected_sha256(43, SIZE));
    core.shutdown().await;
}

/// On a phone a free place is taken at once, not at the next look a second later: a hundred
/// pictures kept it awake mostly for waiting. No more run at once than may.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_next_download_takes_a_free_place_at_once() {
    for at_once in [1, 3] {
        many_small_ones(at_once).await;
    }
}

async fn many_small_ones(at_once: usize) {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    core.update_settings(&serde_json::json!({"downloads": {"maxSimultaneous": at_once}}))
        .unwrap();
    core.set_network(OFFLINE);
    const FILES: u32 = 30;
    let url = |n: u32| server.url(&format!("/file/{n}.bin?size=3000&seed={n}&ttfb_ms=40"));
    let ids: Vec<String> = (0..FILES).map(|n| add(&core, link(url(n)))).collect();
    let begun = Instant::now();
    core.set_network(WIFI);
    let mut most = 0;
    loop {
        // All in one moment: asked one by one, the one that ends and the next one both seem to run.
        let (mut active, mut done) = (0, 0);
        core.each_item(|i| match i.status {
            Status::Connecting | Status::Downloading => active += 1,
            Status::Completed => done += 1,
            _ => {}
        });
        most = most.max(active);
        if done == ids.len() {
            break;
        }
        assert!(begun.elapsed() < Duration::from_secs(60), "too slow");
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    let took = begun.elapsed();
    // A second for each of them before, or for each three.
    assert!(took < Duration::from_secs(8), "{at_once}: {took:?}");
    assert_eq!(most, at_once);
    for (n, id) in (0..).zip(&ids) {
        let path = completed(&core, id).await;
        assert_eq!(sha256_file(&path), expected_sha256(n, 3000));
    }
    core.shutdown().await;
}
