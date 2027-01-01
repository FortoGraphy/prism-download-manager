//! A download whose server doesn't answer says when it is tried again: only while it waits for
//! that.

mod common;

use common::*;
use prism_core::events::CoreEvent;
use prism_core::model::{Progress, Status};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

fn now_ms() -> i64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    now.as_millis() as i64
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_time_of_the_next_try_is_true() {
    // Takes a moment for each question and then hangs up.
    const THINKS: Duration = Duration::from_millis(700);
    let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = server.local_addr().unwrap().port();
    let asked = Arc::new(Mutex::new(Vec::<i64>::new()));
    let seen = asked.clone();
    tokio::spawn(async move {
        loop {
            let (socket, _) = server.accept().await.unwrap();
            seen.lock().unwrap().push(now_ms());
            tokio::time::sleep(THINKS).await;
            drop(socket);
        }
    });
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let mut rx = core.subscribe();
    let id = add(&core, link(format!("http://127.0.0.1:{port}/a.bin")));
    let mut told: Vec<(i64, Progress)> = Vec::new();
    let begun = Instant::now();
    while begun.elapsed() < Duration::from_secs(9) {
        let next = tokio::time::timeout(Duration::from_millis(200), rx.recv()).await;
        if let Ok(Ok(CoreEvent::Progress(list))) = next {
            told.extend(list.into_iter().map(|p| (now_ms(), p)));
        }
    }
    let asked = asked.lock().unwrap().clone();
    assert!(asked.len() >= 4, "{asked:?}");
    let mut times: Vec<i64> = Vec::new();
    for (at, p) in &told {
        let working = |t: &i64| at - t > 100 && at - t < THINKS.as_millis() as i64 - 100;
        if let Some(next) = p.next_try_at {
            assert_eq!(p.status, Status::Retrying);
            assert!(next > at - 100, "{next} was told at {at}");
            assert!(!asked.iter().any(working), "a try goes on at {at}");
            if times.last() != Some(&next) {
                times.push(next);
            }
        }
    }
    // Each is one time that doesn't move, and that is when the server is asked.
    assert!(
        (2..=asked.len()).contains(&times.len()),
        "{times:?} {asked:?}"
    );
    for t in times.iter().filter(|t| **t < asked[asked.len() - 1]) {
        assert!(asked.iter().any(|a| (a - t).abs() < 300), "{t} {asked:?}");
    }
    // Nothing of it stays with the download.
    core.pause_items(std::slice::from_ref(&id));
    until("it doesn't stop", || {
        at_rest(&core, &id) == Some(Status::Paused)
    })
    .await;
    let item = serde_json::to_value(core.item(&id).unwrap()).unwrap();
    assert!(item.get("nextTryAt").is_none());
    core.shutdown().await;
}
