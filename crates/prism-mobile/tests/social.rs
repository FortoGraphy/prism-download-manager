//! What comes of links as the social apps share them, on the real sites. Run by hand, and rarely:
//! `PRISM_TOOLS=<folder with yt-dlp and ffmpeg> PRISM_LINKS=<file> cargo test -p prism-mobile
//! --test social -- --ignored --nocapture`. The file has a name, a tab and the shared text on
//! every line.

use prism_mobile::*;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Default)]
struct Log(Mutex<Vec<(Instant, Event)>>);

impl Listener for Log {
    fn on_event(&self, event: Event) {
        self.0.lock().unwrap().push((Instant::now(), event));
    }
}

/// Prism as on a phone, with the tools from `PRISM_TOOLS`.
fn start(dir: &Path, log: Arc<Log>) -> Arc<Prism> {
    let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
    let tools = PathBuf::from(std::env::var("PRISM_TOOLS").expect("PRISM_TOOLS"));
    let own = dir.join("data/tools");
    std::fs::create_dir_all(&own).unwrap();
    let _ = std::fs::hard_link(tools.join("deno.exe"), own.join("deno.exe"));
    let prism = start_prism(
        StartConfig {
            data_dir: p("data"),
            cache_dir: p("cache"),
            download_dir: p("Prism"),
            tools_dir: tools.to_string_lossy().into_owned(),
            os: Os::Any,
            os_version: "test".into(),
            device_model: "PC".into(),
            device_name: "Test".into(),
            tablet: false,
            app_version: "0.0.0".into(),
            locale: "cs-CZ".into(),
            app_build: String::new(),
        },
        log,
    )
    .unwrap();
    prism.set_connection(Connection {
        online: true,
        metered: false,
        roaming: false,
        link: 0,
    });
    prism
}

/// Every file below `dir` with its size.
fn files(dir: &Path) -> Vec<(String, u64)> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = e.path();
        if path.is_dir() {
            out.extend(files(&path));
        } else {
            out.push((
                path.to_string_lossy().into_owned(),
                e.metadata().unwrap().len(),
            ));
        }
    }
    out
}

/// The app ends in the middle of a video that yt-dlp downloads: it goes on where it was, and
/// nothing of it stays next to the video. The server is on this computer, the tools are real.
#[test]
#[ignore = "needs PRISM_TOOLS"]
fn a_video_goes_on_after_the_app_was_killed() {
    const SIZE: u64 = 12 << 20;
    if let Ok(dir) = std::env::var("PRISM_KILLED") {
        let log = Arc::new(Log::default());
        let prism = start(Path::new(&dir), log);
        let page = std::env::var("PRISM_PAGE").unwrap();
        if page.is_empty() {
            return std::thread::sleep(Duration::from_secs(3600));
        }
        // The film is made of random bytes: nothing may want to look into it.
        for path in [
            "accelerate",
            "embedMetadata",
            "embedChapters",
            "embedThumbnail",
        ] {
            prism
                .set_setting(format!("video.{path}"), "false".into())
                .unwrap();
        }
        let rt = tokio::runtime::Runtime::new().unwrap();
        let answer = rt.block_on(prism.clone().open_from_page(page, None, None, false));
        println!("{answer:?}");
        std::thread::sleep(Duration::from_secs(3600));
    }
    let dir = tempfile::tempdir().unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let server = rt
        .block_on(prism_testserver::TestServer::start(Default::default()))
        .unwrap();
    let film = server.url(&format!(
        "/file/film.mp4?size={SIZE}&throttle=1500000&type=video/mp4"
    ));
    server.put_blob(
        "page.html",
        format!("<html><title>Film</title><video src=\"{film}\"></video></html>"),
        "text/html",
    );
    let page = server.url("/blob/page.html");
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--ignored",
            "--nocapture",
            "a_video_goes_on_after_the_app_was_killed",
        ])
        .env("PRISM_KILLED", dir.path())
        .env("PRISM_PAGE", &page)
        .spawn()
        .unwrap();
    let pieces = || {
        let all = files(&dir.path().join("Prism"));
        all.into_iter()
            .filter(|f| f.0.contains(".part"))
            .map(|f| f.1)
            .sum::<u64>()
    };
    let began = Instant::now();
    while pieces() < SIZE / 3 {
        assert!(
            began.elapsed() < Duration::from_secs(120),
            "{:?}",
            files(dir.path())
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    // yt-dlp dies with the app on a phone.
    let _ = std::process::Command::new("taskkill")
        .args(["/F", "/T", "/PID", &child.id().to_string()])
        .output();
    let _ = child.wait();
    let had = pieces();
    println!(
        "killed with {had} bytes: {:?}",
        files(&dir.path().join("Prism"))
    );
    server.reset_stats();

    let prism = start(dir.path(), Arc::new(Log::default()));
    let began = Instant::now();
    loop {
        let items = prism.snapshot().items;
        assert_eq!(items.len(), 1);
        match items[0].status {
            Status::Completed => break,
            Status::Failed => panic!("{:?} {:?}", items[0].error, items[0].error_detail),
            Status::Paused => prism.start_items(vec![items[0].id.clone()]),
            _ => {}
        }
        assert!(began.elapsed() < Duration::from_secs(120));
        std::thread::sleep(Duration::from_millis(100));
    }
    for r in server.stats().requests {
        println!("{} {:?}", r.uri, r.range);
    }
    let left = files(&dir.path().join("Prism"));
    println!("finished: {left:?}");
    assert_eq!(left.len(), 1, "something of ours stayed");
    assert_eq!(left[0].1, SIZE);
    prism.shutdown();
}

#[test]
#[ignore = "needs the internet"]
fn links_from_social_apps() {
    let dir = tempfile::tempdir().unwrap();
    let log = Arc::new(Log::default());
    let prism = start(dir.path(), log.clone());
    let links =
        std::fs::read_to_string(std::env::var("PRISM_LINKS").expect("PRISM_LINKS")).unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    for (name, text) in links.lines().filter_map(|l| l.split_once('\t')) {
        println!("\n## {name}: {text}");
        log.0.lock().unwrap().clear();
        let before = prism.snapshot().items.len();
        let start = Instant::now();
        let shared = rt
            .block_on(prism.clone().share(text.into(), Some("Watch this".into())))
            .unwrap();
        println!("share() ended after {:?}", start.elapsed());
        match &shared.state {
            ShareState::Started { items } => {
                for i in items {
                    println!("  in the list: {} [{:?}]", i.file_name, i.status);
                }
            }
            other => println!("  {other:?}"),
        }
        let until = Instant::now() + Duration::from_secs(240);
        let over = |i: &Item| matches!(i.status, Status::Completed | Status::Failed);
        loop {
            let items = prism.snapshot().items;
            if items.iter().all(over) || Instant::now() > until {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let events = std::mem::take(&mut *log.0.lock().unwrap());
        let first = |f: &dyn Fn(&Event) -> bool| {
            events
                .iter()
                .find(|(_, e)| f(e))
                .map(|(at, _)| at.duration_since(start))
        };
        println!(
            "row in the list {:?}, first bytes {:?}, finished {:?}",
            first(&|e| matches!(e, Event::ItemsAdded { .. })),
            first(
                &|e| matches!(e, Event::Progress { items, .. } if items.iter().any(|i| i.downloaded > 0))
            ),
            first(&|e| matches!(e, Event::Completed { .. } | Event::Failed { .. })),
        );
        for (_, e) in &events {
            if let Event::ItemsAdded { items } = e {
                let names: Vec<_> = items.iter().map(|i| (&i.file_name, i.status)).collect();
                println!("  added: {names:?}");
            }
        }
        let mut items = prism.snapshot().items;
        items.sort_by_key(|i| i.added_at);
        for i in items.iter().skip(before) {
            println!(
                "  {:?} {} {:?} | {:?} [{:?}] {:?}",
                i.status,
                i.file_name,
                i.size,
                i.error.as_ref().map(|e| &e.key),
                i.fix,
                i.error_detail
            );
        }
        let ids = items.iter().map(|i| i.id.clone()).collect();
        let _ = rt.block_on(prism.clone().delete_items(ids, true, true));
    }
    prism.shutdown();
}
