//! The places for downloads at once: a server that says nothing doesn't keep one from others.

mod common;

use common::*;
use prism_core::events::CoreEvent;
use prism_core::manager::{Core, StartMode};
use prism_core::model::Status;
use prism_testserver::{ServerConfig, TestServer, expected_sha256};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// A port nobody listens on (for now). None of those the system gives to connections: one of
/// them could take it before the server is back.
fn silent_port() -> u16 {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let own = std::process::id() as usize * 97;
    loop {
        let at = 20_000 + (own + NEXT.fetch_add(1, Ordering::Relaxed)) % 12_000;
        if std::net::TcpListener::bind(("127.0.0.1", at as u16)).is_ok() {
            return at as u16;
        }
    }
}

async fn server_on(port: u16) -> TestServer {
    let config = || ServerConfig {
        port,
        ..Default::default()
    };
    // The port may still be held by the one before for a moment.
    for _ in 0..100 {
        if let Ok(server) = TestServer::start(config()).await {
            return server;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    TestServer::start(config()).await.unwrap()
}

fn at_once(core: &Core, limit: u32) {
    let limit =
        serde_json::json!({"downloads": {"maxSimultaneous": limit, "defaultConnections": 1}});
    core.update_settings(&limit).unwrap();
}

/// The most downloads that got data at the same time, as the list was told.
fn most_running(core: &Core) -> Arc<AtomicUsize> {
    let most = Arc::new(AtomicUsize::new(0));
    let (mut rx, seen) = (core.subscribe(), most.clone());
    tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(CoreEvent::Progress(list)) => {
                    let running = list.iter().filter(|p| p.status == Status::Downloading);
                    let now = running.count();
                    seen.fetch_max(now, Ordering::Relaxed);
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                _ => {}
            }
        }
    });
    most
}

fn status(core: &Core, id: &str) -> Status {
    core.item(id).unwrap().status
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn silent_servers_do_not_block_the_others() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    at_once(&core, 3);
    let port = silent_port();
    let silent: Vec<String> = (0..3)
        .map(|n| add(&core, link(format!("http://127.0.0.1:{port}/{n}.bin"))))
        .collect();
    let good = add(&core, link(server.url("/file/good.bin?size=300000&seed=3")));
    assert_eq!(status(&core, &good), Status::Queued);
    until("the others still wait", || {
        status(&core, &good) == Status::Completed
    })
    .await;
    // They didn't fail, and say what they do.
    for id in &silent {
        assert_eq!(status(&core, id), Status::Retrying);
    }
    core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_queue_with_a_silent_server_keeps_its_order_and_limit() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let mut queue = (core.queues().into_iter())
        .find(|q| q.id == "main")
        .unwrap();
    queue.max_concurrent = 1;
    core.upsert_queue(queue).unwrap();
    let port = silent_port();
    let mut links = vec![link(format!("http://127.0.0.1:{port}/silent.bin"))];
    links.extend((1..4).map(|n| {
        link(server.url(&format!(
            "/file/{n}.bin?size=1500000&seed={n}&throttle=1048576"
        )))
    }));
    let items: Vec<String> = (core.add_items(links, StartMode::Queue("main".into())))
        .unwrap()
        .into_iter()
        .map(|i| i.id)
        .collect();
    let most = most_running(&core);
    core.start_queue("main");
    until("the queue stands", || {
        items[1..]
            .iter()
            .all(|id| status(&core, id) == Status::Completed)
    })
    .await;
    let begun: Vec<i64> = (items.iter())
        .map(|id| core.item(id).unwrap().last_try_at.unwrap())
        .collect();
    assert!(begun.is_sorted(), "{begun:?}");
    assert_eq!(most.load(Ordering::Relaxed), 1);
    assert_eq!(status(&core, &items[0]), Status::Retrying);
    // It is still the queue's: the queue isn't finished while one tries.
    assert!(core.queues().iter().any(|q| q.id == "main" && q.running));
    core.shutdown().await;
}

/// Its server went away in the middle and is back while another has its place: it waits for the
/// other one's end, and goes on from what it has.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_server_that_answers_again_does_not_break_the_limit() {
    const SIZE: u64 = 3_000_000;
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let port = silent_port();
    let shaky = server_on(port).await;
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    at_once(&core, 1);
    let first = shaky.url(&format!(
        "/file/first.bin?size={SIZE}&seed=1&throttle=1000000"
    ));
    let first = add(&core, link(first));
    downloaded(&core, &first, 500_000).await;
    let most = most_running(&core);
    let second = server.url("/file/second.bin?size=6000000&seed=2&throttle=600000");
    let second = add(&core, link(second));
    shaky.shutdown().await;
    until("the second waits", || {
        status(&core, &second) == Status::Downloading
    })
    .await;
    let had = core.item(&first).unwrap().downloaded;
    assert!(had >= 500_000);
    let shaky = server_on(port).await;
    until("the first doesn't step back", || {
        status(&core, &first) == Status::Queued
    })
    .await;
    assert_eq!(status(&core, &second), Status::Downloading);
    until("the first didn't finish", || {
        status(&core, &first) == Status::Completed
    })
    .await;
    assert_eq!(status(&core, &second), Status::Completed);
    assert_eq!(most.load(Ordering::Relaxed), 1);
    let path = core.item(&first).unwrap().path();
    assert_eq!(sha256_file(&path), expected_sha256(1, SIZE));
    let sent: u64 = (shaky.stats().connections.iter())
        .map(|c| c.bytes_sent)
        .sum();
    assert!(sent < SIZE - had / 2, "sent {sent}, had {had}");
    core.shutdown().await;
}

fn began(core: &Core, id: &str) -> Option<i64> {
    core.item(id).unwrap().last_try_at
}

/// The connection drops for a while, or the server does: what runs goes on afterwards, and
/// nothing else of the list begins meanwhile.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_outage_starts_nobody_else() {
    const SIZE: u64 = 3_000_000;
    let port = silent_port();
    let server = server_on(port).await;
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    at_once(&core, 3);
    let ids: Vec<String> = (0..10)
        .map(|n| {
            let file = format!("/file/{n}.bin?size={SIZE}&seed={n}&throttle=400000");
            add(&core, link(server.url(&file)))
        })
        .collect();
    for id in &ids[..3] {
        downloaded(&core, id, 200_000).await;
    }
    let before: Vec<_> = ids.iter().map(|id| began(&core, id)).collect();
    server.shutdown().await;
    tokio::time::sleep(Duration::from_secs(8)).await;
    let during: Vec<_> = ids.iter().map(|id| began(&core, id)).collect();
    assert_eq!(during, before);
    for id in &ids[..3] {
        assert_eq!(status(&core, id), Status::Retrying);
    }
    let _server = server_on(port).await;
    until("they don't go on", || {
        let done = |id: &String| status(&core, id) == Status::Completed;
        // None of them was sent back to wait.
        assert!(
            ids[..3]
                .iter()
                .all(|id| status(&core, id) != Status::Queued)
        );
        ids[..3].iter().all(done)
    })
    .await;
    let after: Vec<_> = ids[..3].iter().map(|id| began(&core, id)).collect();
    assert_eq!(after, before[..3]);
    core.shutdown().await;
}

/// The same with a server for each: one more at a time is tried, in case only those servers are
/// gone, and it waits again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_outage_of_many_servers_ends_no_download() {
    const SIZE: u64 = 3_000_000;
    let ports = [silent_port(), silent_port()];
    let servers = [server_on(ports[0]).await, server_on(ports[1]).await];
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    at_once(&core, 2);
    let mut ids: Vec<String> = Vec::new();
    for (n, server) in servers.iter().enumerate() {
        let file = format!("/file/{n}.bin?size={SIZE}&seed={n}&throttle=400000");
        ids.push(add(&core, link(server.url(&file))));
    }
    for id in &ids {
        downloaded(&core, id, 200_000).await;
    }
    ids.extend((0..6).map(|n| {
        let port = silent_port();
        add(&core, link(format!("http://127.0.0.1:{port}/{n}.bin")))
    }));
    let running = [began(&core, &ids[0]), began(&core, &ids[1])];
    for server in servers {
        server.shutdown().await;
    }
    let since = std::time::Instant::now();
    let mut tried = std::collections::HashSet::new();
    while since.elapsed() < Duration::from_secs(12) {
        let waits = |id: &&String| status(&core, id) == Status::Queued;
        tried.extend(ids[2..].iter().filter(|id| !waits(id)));
        // One more, and one that is just going back.
        assert!(ids[2..].iter().filter(waits).count() >= 4);
        assert!(!ids[..2].iter().any(|id| waits(&id)));
        assert!(!ids.iter().any(|id| status(&core, id) == Status::Failed));
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(tried.len() > 1, "only {}", tried.len());
    let _servers = [server_on(ports[0]).await, server_on(ports[1]).await];
    until("they don't go on", || {
        ids[..2]
            .iter()
            .all(|id| status(&core, id) == Status::Completed)
    })
    .await;
    assert_eq!([began(&core, &ids[0]), began(&core, &ids[1])], running);
    core.shutdown().await;
}

/// One broken server at the top of the list doesn't keep its other files from the free places.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_silent_servers_other_files_use_free_places_only() {
    let port = silent_port();
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    at_once(&core, 2);
    let silent: Vec<String> = (0..4)
        .map(|n| add(&core, link(format!("http://127.0.0.1:{port}/{n}.bin"))))
        .collect();
    let good: Vec<String> = (0..4)
        .map(|n| {
            let file = format!("/file/{n}.bin?size=300000&seed={n}");
            add(&core, link(server.url(&file)))
        })
        .collect();
    until("the others still wait", || {
        good.iter().all(|id| status(&core, id) == Status::Completed)
    })
    .await;
    for id in &silent[2..] {
        assert_eq!(began(&core, id), None);
    }
    core.shutdown().await;
}

/// Links to servers that are gone, with places left: nobody waits because of them, so they don't
/// go back and forth between the list and their tries.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn silent_ones_within_the_limit_keep_trying() {
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    at_once(&core, 3);
    let mut ids = Vec::new();
    for n in 0..3 {
        let port = silent_port();
        ids.push(add(&core, link(format!("http://127.0.0.1:{port}/{n}.bin"))));
        tokio::time::sleep(Duration::from_millis(1500)).await;
    }
    let first: Vec<_> = ids.iter().map(|id| began(&core, id)).collect();
    let since = std::time::Instant::now();
    while since.elapsed() < Duration::from_secs(10) {
        assert!(!ids.iter().any(|id| status(&core, id) == Status::Queued));
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let now: Vec<_> = ids.iter().map(|id| began(&core, id)).collect();
    assert_eq!(now, first);
    core.shutdown().await;
}

fn dead(port: u16, file: &str) -> prism_core::manager::NewItem {
    link(format!("http://127.0.0.1:{port}/file/{file}"))
}

/// Waits until `id` was asked in place of a dead one, heard nothing and waits again.
async fn asked_in_vain(core: &Core, id: &str) {
    until("nobody asked its server", || {
        began(core, id).is_some() && status(core, id) == Status::Queued
    })
    .await;
}

/// Every place is held by a dead server that is tried again and again, and the server of the next
/// one was dead too when it was asked. It is back: the download doesn't wait until the others give
/// up, which takes minutes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_server_that_is_back_has_its_turn_among_dead_ones() {
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    at_once(&core, 3);
    for n in 0..3 {
        add(&core, dead(silent_port(), &format!("{n}.bin")));
    }
    let port = silent_port();
    let fourth = add(&core, dead(port, "fourth.bin?size=300000&seed=4"));
    assert_eq!(status(&core, &fourth), Status::Queued);
    asked_in_vain(&core, &fourth).await;
    let _server = server_on(port).await;
    let back = std::time::Instant::now();
    until("it still waits", || {
        status(&core, &fourth) == Status::Completed
    })
    .await;
    assert!(back.elapsed() < Duration::from_secs(35));
    core.shutdown().await;
}

/// One file its server doesn't give, before another that it would: the second has its turn too.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_file_waits_behind_a_bad_one_of_the_same_server() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    at_once(&core, 1);
    add(&core, dead(silent_port(), "dead.bin"));
    let bad = add(&core, link(server.url("/status/503")));
    let good = add(&core, link(server.url("/file/good.bin?size=300000&seed=6")));
    asked_in_vain(&core, &bad).await;
    until("it's always the bad one", || {
        status(&core, &good) == Status::Completed
    })
    .await;
    core.shutdown().await;
}

/// The same in a queue with a limit of its own, when the last one that has gone silent isn't in
/// it: its place would be of no use to the queue.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_queue_of_dead_servers_asks_its_next_one_too() {
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let mut queue = (core.queues().into_iter())
        .find(|q| q.id == "main")
        .unwrap();
    queue.max_concurrent = 1;
    core.upsert_queue(queue).unwrap();
    let port = silent_port();
    let links = vec![
        dead(silent_port(), "first.bin"),
        dead(port, "second.bin?size=300000&seed=2"),
    ];
    let items = core.add_items(links, StartMode::Queue("main".into()));
    let second = items.unwrap()[1].id.clone();
    core.start_queue("main");
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let outside = add(&core, dead(silent_port(), "outside.bin"));
    asked_in_vain(&core, &second).await;
    let _server = server_on(port).await;
    let back = std::time::Instant::now();
    until("the queue stands", || {
        status(&core, &second) == Status::Completed
    })
    .await;
    assert!(back.elapsed() < Duration::from_secs(35));
    assert_eq!(status(&core, &outside), Status::Retrying);
    core.shutdown().await;
}

/// Several wait and nothing answers: each has its turn again, one at a time and not one right
/// after the other. The last one in the list isn't left out.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dead_servers_are_asked_again_in_turn() {
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    at_once(&core, 1);
    let ports = [silent_port(), silent_port(), silent_port()];
    add(&core, dead(silent_port(), "dead.bin"));
    let waiting: Vec<String> = (ports.iter())
        .map(|port| add(&core, dead(*port, "a.bin?size=300000&seed=5")))
        .collect();
    let last = waiting[2].clone();
    asked_in_vain(&core, &last).await;
    let since = std::time::Instant::now();
    let mut seen: Vec<_> = waiting.iter().map(|id| began(&core, id)).collect();
    let mut turns = Vec::new();
    // Each once more.
    while turns.len() < 3 {
        assert!(since.elapsed() < Duration::from_secs(60), "{turns:?}");
        let tried = |id: &&String| status(&core, id) != Status::Queued;
        assert!(waiting.iter().filter(tried).count() <= 1);
        for (n, id) in waiting.iter().enumerate() {
            let now = began(&core, id);
            if std::mem::replace(&mut seen[n], now) != now {
                turns.push(n);
            }
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    turns.sort();
    assert_eq!(turns, [0, 1, 2]);
    // Three tries and the rests between them, not one after the other.
    assert!(since.elapsed() > Duration::from_secs(18));
    let _server = server_on(ports[2]).await;
    until("the last one has no turn", || {
        status(&core, &last) == Status::Completed
    })
    .await;
    core.shutdown().await;
}
