//! The request headers of a download as the "Download File" window handles them: typed, tested
//! against the server, and remembered per site.

use prism_core::events::{CaptureInfo, CaptureSource, CoreEvent};
use prism_core::headers::HeaderSet;
use prism_core::manager::{CaptureDecision, Core, CoreOptions, NewItem, StartMode};
use prism_core::model::Status;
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
    sha256_hex(&std::fs::read(path).unwrap())
}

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

/// Waits until the window is told the capture changed, and what it was told.
async fn updated(rx: &mut broadcast::Receiver<CoreEvent>, id: &str) -> CaptureInfo {
    wait_event(rx, 20, |ev| match ev {
        CoreEvent::CaptureUpdated(c) if c.id == id => Some(c.clone()),
        _ => None,
    })
    .await
}

/// A server that answers only requests coming from `https://example.com/` (hotlink protection),
/// and, with `browser_refused`, only to downloaders (the browser's name is refused).
fn protected(browser_refused: bool) -> ServerConfig {
    ServerConfig {
        require_headers: vec![("referer".into(), "https://example.com/".into())],
        refuse_user_agent: browser_refused.then(|| "Mozilla/".into()),
        ..Default::default()
    }
}

fn page() -> HeaderSet {
    HeaderSet {
        referer: Some("https://example.com/watch".into()),
        ..Default::default()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn testing_headers_reports_each_request_and_updates_the_window() {
    let server = TestServer::start(protected(true)).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let mut rx = core.subscribe();
    let url = server.url("/file/a.bin?size=300000&seed=3");

    // A link pasted by hand: nothing to say where it came from, so the server refuses it.
    let info = core.capture(
        NewItem {
            url: url.clone(),
            ..Default::default()
        },
        CaptureSource::Manual,
    );
    assert_eq!(info.referer, None, "nothing remembered for this site yet");
    let shown = updated(&mut rx, &info.id).await;
    assert!(
        shown
            .probe_error
            .as_deref()
            .is_some_and(|e| e.contains("403"))
    );

    // The page it came from: refused as the browser the app poses as, taken as Prism.
    let test = core.test_capture_headers(&info.id, page()).await.unwrap();
    assert_eq!(test.attempts.len(), 2, "{:?}", test.attempts);
    assert_eq!(test.attempts[0].user_agent, prism_core::DEFAULT_USER_AGENT);
    assert_eq!(test.attempts[0].status, 403);
    assert_eq!(
        test.attempts[1].user_agent,
        format!("Prism/{}", env!("CARGO_PKG_VERSION"))
    );
    assert_eq!(test.attempts[1].status, 206);
    assert!(test.error.is_none(), "{:?}", test.error);
    let file = test.file.unwrap();
    assert_eq!(file.size, Some(300_000));
    assert!(file.resumable);
    // The window learns it, and keeps the headers for when the download starts.
    let shown = updated(&mut rx, &info.id).await;
    assert_eq!(shown.probe_error, None);
    assert_eq!(shown.size, Some(300_000));
    assert_eq!(shown.referer.as_deref(), Some("https://example.com/watch"));

    // Started without typing anything more: it goes out with the tested headers.
    server.reset_stats();
    let item = core
        .confirm_capture(CaptureDecision {
            id: info.id.clone(),
            mode: StartMode::Now,
            ..Default::default()
        })
        .unwrap();
    let path = wait_completed(&mut rx, &item.id).await;
    assert_eq!(sha256_file(&path), expected_sha256(3, 300_000));
    assert!(
        server
            .stats()
            .requests
            .iter()
            .filter(|r| r.uri.starts_with("/file/a.bin"))
            .all(|r| r.referer.as_deref() == Some("https://example.com/watch")),
        "every request of the download came from the page"
    );

    // Headers that can't be sent are refused, and the capture stays to be fixed.
    let info = core.capture(
        NewItem {
            url: url.clone(),
            ..Default::default()
        },
        CaptureSource::Manual,
    );
    let bad = HeaderSet {
        headers: vec![("X-Bad Name".into(), "1".into())],
        ..Default::default()
    };
    assert!(
        core.test_capture_headers(&info.id, bad.clone())
            .await
            .is_err()
    );
    let decision = CaptureDecision {
        id: info.id.clone(),
        headers: Some(bad),
        ..Default::default()
    };
    assert!(core.confirm_capture(decision).is_err());
    assert!(core.pending_capture(&info.id).is_some(), "still pending");
    core.cancel_capture(&info.id);

    // A window that was closed already.
    assert!(core.test_capture_headers("gone", page()).await.is_err());
    core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn testing_a_streams_headers_goes_as_far_as_its_first_segment() {
    let server = TestServer::start(ServerConfig {
        hls: Some(HlsFixture::synthetic(2, 6, 20_000, 3)),
        ..protected(false)
    })
    .await
    .unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let mut rx = core.subscribe();
    let info = core.capture(
        NewItem {
            url: server.url("/hls/master.m3u8"),
            ..Default::default()
        },
        CaptureSource::Manual,
    );

    // Without the page: the manifest is refused under both names.
    let test = core
        .test_capture_headers(&info.id, HeaderSet::default())
        .await
        .unwrap();
    assert!(test.file.is_none() && test.stream.is_none());
    assert!(test.error.as_deref().is_some_and(|e| e.contains("403")));
    assert_eq!(test.attempts.len(), 2, "{:?}", test.attempts);
    assert_eq!(test.attempts[0].status, 403);
    let shown = updated(&mut rx, &info.id).await;
    assert!(shown.probe_error.is_some());

    // With it: the stream and its variants, every request taken at once.
    let test = core.test_capture_headers(&info.id, page()).await.unwrap();
    assert!(test.error.is_none(), "{:?}", test.error);
    let stream = test.stream.unwrap();
    assert_eq!(stream.kind, "hls");
    assert_eq!(stream.variants.len(), 2);
    assert!(
        test.attempts.iter().all(|a| a.status < 300),
        "{:?}",
        test.attempts
    );
    let shown = updated(&mut rx, &info.id).await;
    assert_eq!(shown.probe_error, None);
    core.cancel_capture(&info.id);
    core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_remembered_site_fills_the_headers_of_the_next_link() {
    let server = TestServer::start(protected(false)).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let mut rx = core.subscribe();
    let url = server.url("/file/a.bin?size=300000&seed=3");

    // Saved from the window with "always use for this site".
    let typed = HeaderSet {
        referer: Some("https://example.com/watch".into()),
        headers: vec![("X-Site".into(), "1".into())],
        ..Default::default()
    };
    let info = core.capture(
        NewItem {
            url: url.clone(),
            ..Default::default()
        },
        CaptureSource::Manual,
    );
    let item = core
        .confirm_capture(CaptureDecision {
            id: info.id.clone(),
            mode: StartMode::Later,
            headers: Some(typed.clone()),
            remember_headers: true,
            ..Default::default()
        })
        .unwrap();
    let rules = &core.settings().sites.header_rules;
    assert_eq!(rules.len(), 1, "{rules:?}");
    assert_eq!(rules[0].host, server.addr().ip().to_string());
    assert_eq!(rules[0].headers, typed);
    let request = core.item(&item.id).unwrap().request.unwrap();
    assert_eq!(request["referer"], "https://example.com/watch");
    assert_eq!(request["headers"][0][0], "X-Site");

    // The next link pasted for the site opens with them, and its probe uses them.
    let info = core.capture(
        NewItem {
            url: url.clone(),
            ..Default::default()
        },
        CaptureSource::Manual,
    );
    assert_eq!(info.referer.as_deref(), Some("https://example.com/watch"));
    assert_eq!(info.headers, vec![("X-Site".to_string(), "1".to_string())]);
    let shown = updated(&mut rx, &info.id).await;
    assert_eq!(shown.probe_error, None, "asked for with the page");
    assert_eq!(shown.size, Some(300_000));

    // Saving again for the same site replaces the rule.
    core.confirm_capture(CaptureDecision {
        id: info.id.clone(),
        mode: StartMode::Later,
        headers: Some(HeaderSet {
            referer: Some("https://example.com/second".into()),
            ..Default::default()
        }),
        remember_headers: true,
        ..Default::default()
    })
    .unwrap();
    let rules = &core.settings().sites.header_rules;
    assert_eq!(rules.len(), 1);
    assert_eq!(
        rules[0].headers.referer.as_deref(),
        Some("https://example.com/second")
    );
    assert!(core.remember_headers("not an address", page()).is_err());

    // Downloads added without the window (a batch, a quiet capture) get them too.
    let items = core
        .add_items(
            vec![NewItem {
                url: url.clone(),
                ..Default::default()
            }],
            StartMode::Now,
        )
        .unwrap();
    let path = wait_completed(&mut rx, &items[0].id).await;
    assert_eq!(sha256_file(&path), expected_sha256(3, 300_000));
    assert_eq!(
        core.item(&items[0].id).unwrap().referer.as_deref(),
        Some("https://example.com/second")
    );
    core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_the_browser_sent_stays_and_a_cleared_field_stays_empty() {
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    core.remember_headers(
        &server.url("/file/x"),
        HeaderSet {
            referer: Some("https://example.com/rule".into()),
            user_agent: Some("Rule/1".into()),
            cookies: Some("sid=rule".into()),
            headers: vec![("X-Site".into(), "1".into())],
        },
    )
    .unwrap();

    // The browser's own Referer and a header of its own stay; the rule fills the rest.
    let info = core.capture(
        NewItem {
            url: server.url("/file/a.bin?size=1000&seed=1"),
            referer: Some("https://example.com/player".into()),
            headers: vec![("x-site".into(), "browser".into())],
            ..Default::default()
        },
        CaptureSource::Browser,
    );
    assert_eq!(info.referer.as_deref(), Some("https://example.com/player"));
    assert_eq!(info.user_agent.as_deref(), Some("Rule/1"));
    assert_eq!(info.cookies.as_deref(), Some("sid=rule"));
    assert_eq!(
        info.headers,
        vec![("x-site".to_string(), "browser".to_string())]
    );

    // Cleared in the window: the download goes out without, whatever the rule says.
    let item = core
        .confirm_capture(CaptureDecision {
            id: info.id.clone(),
            mode: StartMode::Later,
            headers: Some(HeaderSet {
                referer: Some("  ".into()),
                ..Default::default()
            }),
            ..Default::default()
        })
        .unwrap();
    let request = core.item(&item.id).unwrap().request.unwrap();
    assert!(request["referer"].is_null(), "{request}");
    assert!(request["cookies"].is_null(), "{request}");
    assert!(request["user_agent"].is_null(), "{request}");
    assert!(
        request["headers"].as_array().unwrap().is_empty(),
        "{request}"
    );
    assert_eq!(core.item(&item.id).unwrap().status, Status::Idle);
    core.shutdown().await;
}
