//! The door on its own, against a server on this computer: nothing that was shared, answered,
//! moved or deleted may get lost, whatever happens in between.

use prism_mobile::*;
use prism_testserver::{ServerConfig, TestServer};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Default)]
struct Log(Mutex<Vec<Event>>);

impl Listener for Log {
    fn on_event(&self, event: Event) {
        self.0.lock().unwrap().push(event);
    }
}

/// A phone whose app can be started again and again.
struct Phone {
    dir: tempfile::TempDir,
    rt: tokio::runtime::Runtime,
    server: TestServer,
}

struct App {
    prism: Arc<Prism>,
    log: Arc<Log>,
}

const WIFI: Connection = Connection {
    online: true,
    metered: false,
    roaming: false,
    link: 1,
};
const MOBILE: Connection = Connection {
    online: true,
    metered: true,
    roaming: false,
    link: 2,
};
const ABROAD: Connection = Connection {
    roaming: true,
    link: 3,
    ..MOBILE
};
const NOWHERE: Connection = Connection {
    online: false,
    metered: false,
    roaming: false,
    link: 0,
};

impl Phone {
    fn new() -> Self {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let server = rt
            .block_on(TestServer::start(ServerConfig::default()))
            .unwrap();
        Self {
            dir: tempfile::tempdir().unwrap(),
            rt,
            server,
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn text(&self, name: &str) -> String {
        self.path(name).to_string_lossy().into_owned()
    }

    /// The app before the system said anything.
    fn start_silent(&self) -> App {
        let log = Arc::new(Log::default());
        let prism = self.start_with(log.clone());
        App { prism, log }
    }

    fn start_with(&self, listener: Arc<dyn Listener>) -> Arc<Prism> {
        self.try_start(listener).unwrap()
    }

    fn try_start(&self, listener: Arc<dyn Listener>) -> Result<Arc<Prism>, PrismError> {
        start_prism(
            StartConfig {
                data_dir: self.text("data"),
                cache_dir: self.text("cache"),
                download_dir: self.text("Prism"),
                tools_dir: self.text("tools"),
                os: Os::Any,
                os_version: "test".into(),
                device_model: "PC".into(),
                device_name: "Test".into(),
                tablet: false,
                app_version: "0.0.0".into(),
                locale: "cs-CZ".into(),
                app_build: String::new(),
            },
            listener,
        )
    }

    fn start(&self) -> App {
        let app = self.start_silent();
        app.prism.set_connection(WIFI);
        app.prism.set_power(CHARGING);
        app
    }

    fn block<T>(&self, f: impl Future<Output = T>) -> T {
        self.rt.block_on(f)
    }

    /// Calls and forgets, as a screen that closes right after the tap.
    fn poke<T>(&self, f: impl Future<Output = T>) {
        self.block(async {
            let _ = tokio::time::timeout(Duration::ZERO, f).await;
        });
    }

    /// The link of a small torrent's file on this phone.
    fn torrent(&self) -> String {
        let mut torrent =
            b"d4:infod6:lengthi5e4:name5:a.txt12:piece lengthi16384e6:pieces20:".to_vec();
        torrent.extend([7u8; 20]);
        torrent.extend(b"ee");
        let file = self.path("a.torrent");
        std::fs::write(&file, torrent).unwrap();
        format!("file://{}", file.display())
    }

    fn inbox(&self) -> serde_json::Value {
        let file = std::fs::read(self.path("data/inbox.json")).unwrap_or_else(|_| b"[]".into());
        serde_json::from_slice(&file).unwrap()
    }

    fn write_inbox(&self, lines: serde_json::Value) {
        std::fs::create_dir_all(self.path("data")).unwrap();
        std::fs::write(self.path("data/inbox.json"), lines.to_string()).unwrap();
    }

    fn db(&self) -> rusqlite::Connection {
        let db = rusqlite::Connection::open(self.path("data/prism.db")).unwrap();
        db.busy_timeout(Duration::from_secs(5)).unwrap();
        db
    }

    /// The database answers as on a full disk.
    fn fill_disk(&self) {
        for table in ["settings", "downloads"] {
            for when in ["INSERT", "UPDATE"] {
                let sql = format!(
                    "CREATE TRIGGER full_{table}_{when} BEFORE {when} ON {table}
                     BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END"
                );
                self.db().execute_batch(&sql).unwrap();
            }
        }
    }

    fn free_disk(&self) {
        for table in ["settings", "downloads"] {
            for when in ["INSERT", "UPDATE"] {
                let sql = format!("DROP TRIGGER full_{table}_{when}");
                self.db().execute_batch(&sql).unwrap();
            }
        }
    }

    fn asked_for(&self, path: &str) -> usize {
        let log = self.server.stats().requests;
        log.iter().filter(|r| r.uri.contains(path)).count()
    }
}

const CHARGING: Power = Power {
    percent: 90,
    charging: true,
    saver: false,
};

impl App {
    fn set(&self, path: &str, value: serde_json::Value) {
        self.prism
            .set_setting(path.into(), value.to_string())
            .unwrap();
    }

    /// Torrents without the network. DHT also keeps one port for all of this user's programs,
    /// so two tests at once couldn't both have it.
    fn torrents_offline(&self) {
        for key in ["dht", "upnp", "localDiscovery"] {
            self.set(&format!("torrents.{key}"), false.into());
        }
    }

    fn items(&self) -> Vec<Item> {
        self.prism.snapshot().items
    }

    fn item(&self, id: &str) -> Item {
        self.items().into_iter().find(|i| i.id == id).unwrap()
    }

    fn shares(&self) -> Vec<ShareUpdate> {
        self.prism.snapshot().shares
    }

    fn events<T>(&self, pick: impl Fn(&Event) -> Option<T>) -> Vec<T> {
        self.log.0.lock().unwrap().iter().filter_map(pick).collect()
    }

    /// Adds a link the way "Download later" does; its id.
    fn add_later(&self, phone: &Phone, url: &str, dir: Option<&Path>) -> String {
        let batch = self.prism.batch_open(vec![url.into()], None, false, None);
        let dir = dir.map(|d| d.to_string_lossy().into_owned());
        let added = phone
            .block(self.prism.clone().batch_confirm(
                batch.id,
                vec![url.into()],
                dir,
                Start::Later,
                None,
                None,
                false,
            ))
            .unwrap();
        added[0].id.clone()
    }

    /// A finished download of `url` in `dir`.
    fn finished(&self, phone: &Phone, url: &str, dir: &Path) -> Item {
        let id = self.add_later(phone, url, Some(dir));
        self.prism.start_items(vec![id.clone()]);
        until("finished", || self.item(&id).status == Status::Completed);
        self.item(&id)
    }

    fn end(self) {
        self.prism.shutdown();
    }
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let limit = Instant::now() + Duration::from_secs(40);
    while !done() {
        assert!(Instant::now() < limit, "too slow: {what}");
        std::thread::sleep(Duration::from_millis(40));
    }
}

fn key(e: &PrismError) -> &str {
    let PrismError::Failed { text, .. } = e;
    &text.key
}

fn question(s: &ShareUpdate) -> Option<&Capture> {
    match &s.state {
        ShareState::Asking {
            ask: Ask::File { capture },
        } => Some(capture),
        _ => None,
    }
}

fn answer(id: &str) -> CaptureAnswer {
    CaptureAnswer {
        id: id.into(),
        file_name: None,
        save_dir: None,
        category: None,
        description: None,
        start: Start::Later,
        username: None,
        password: None,
        remember_dir: false,
        conflict: None,
        wifi_only: None,
        extract: None,
        over_mobile: false,
    }
}

// ----- private tabs --------------------------------------------------------------------------

/// All three ways out of a private tab: a tap on a file, the "Download file" sheet, many links.
#[test]
fn a_private_tab_leaves_no_page_behind() {
    const PAGE: &str = "https://secret-page.cz/diary/7";
    let phone = Phone::new();
    let app = phone.start();
    let session = || {
        Some(WebSession {
            cookies: Some("night=owl".into()),
            referer: Some(PAGE.into()),
            private: true,
            ..Default::default()
        })
    };
    let url = |name: &str| phone.server.url(&format!("/file/{name}?size=200K"));
    let kept = || -> String {
        let db = phone.db();
        let sql = "SELECT concat(referer, request, resume, media) FROM downloads";
        let mut q = db.prepare(sql).unwrap();
        let rows = q.query_map([], |r| r.get::<_, String>(0)).unwrap();
        rows.map(Result::unwrap).collect()
    };
    let core = app.prism.clone();
    // Kept only for the server, and nowhere the list shows it.
    let sheet = core.capture_open(url("sheet.bin"), session()).unwrap();
    let later = phone.block(core.clone().capture_confirm(answer(&sheet.id)));
    let later = later.unwrap();
    assert_eq!(app.item(&later.id).referer, None);
    assert!(kept().contains("secret-page"));

    let opened = core
        .clone()
        .open_from_page(url("tap.bin"), None, session(), false);
    let state = phone.block(opened).unwrap();
    assert!(matches!(state, ShareState::Started { .. }), "{state:?}");
    let batch = core.batch_open(vec![url("one.bin")], Some(PAGE.into()), true, None);
    let links = vec![url("one.bin")];
    let added = core
        .clone()
        .batch_confirm(batch.id, links, None, Start::Now, None, None, false);
    phone.block(added).unwrap();
    app.prism.start_items(vec![later.id]);
    until("all finished", || {
        app.items().len() == 3 && app.items().iter().all(|i| i.status == Status::Completed)
    });
    let heard = |r: &prism_testserver::RequestLog| r.referer.as_deref() == Some(PAGE);
    for name in ["sheet.bin", "tap.bin", "one.bin"] {
        let log = phone.server.stats().requests;
        let mut asked = log.iter().filter(|r| r.uri.contains(name));
        assert!(asked.any(heard), "{name} is asked for with the page");
    }
    until("it's forgotten", || {
        !kept().contains("secret-page") && !kept().contains("owl")
    });
    assert!(app.items().iter().all(|i| i.referer.is_none()));
    app.end();
    for f in std::fs::read_dir(phone.path("data/logs"))
        .unwrap()
        .flatten()
    {
        let text = std::fs::read_to_string(f.path()).unwrap_or_default();
        assert!(!text.contains("secret-page"), "{:?}", f.path());
    }
    // An app killed right after a download ended: the next start forgets the rest.
    phone
        .db()
        .execute(
            "UPDATE downloads SET request = json_set(request, '$.referer', ?1)",
            [PAGE],
        )
        .unwrap();
    assert!(kept().contains("secret-page"));
    let app = phone.start();
    until("forgotten at the start", || !kept().contains("secret-page"));
    app.end();
}

/// A download tapped on itch.io: its link is refused a moment after the first request, so the
/// whole file has to come with that one.
#[test]
fn a_link_that_may_be_asked_once_is_asked_once() {
    let phone = Phone::new();
    let app = phone.start();
    let file = "/expiring/game.zip";
    let url = phone.server.url(&format!(
        "{file}?size=10M&throttle=5M&ttl_ms=300&X-Amz-Expires=60&X-Amz-Signature=ab"
    ));
    let open = app.prism.clone().open_from_page(url, None, None, false);
    let ShareState::Started { items } = phone.block(open).unwrap() else {
        panic!("it didn't start");
    };
    until("the whole file", || {
        let item = app.item(&items[0].id);
        assert_ne!(item.status, Status::Failed, "{:?}", item.error);
        item.status == Status::Completed
    });
    assert_eq!(app.item(&items[0].id).size, Some(10 << 20));
    assert_eq!(phone.asked_for(file), 1);
    app.end();
}

/// A front page or a feed only leads to videos: the browser offers none there.
#[test]
fn a_page_with_many_videos_offers_none() {
    let phone = Phone::new();
    let app = phone.start();
    let finds = |url: &str| app.prism.page_finds(url.into(), "Page".into(), Vec::new());
    for one in [
        "https://m.youtube.com/watch?v=aqz-KE-bpKQ",
        "https://www.youtube.com/playlist?list=PL1",
        "https://www.youtube.com/@blender",
        "https://x.com/NASA/status/2045196611173671319",
    ] {
        assert_eq!(finds(one).len(), 1, "{one}");
    }
    for list in ["https://m.youtube.com/", "https://x.com/home"] {
        assert!(finds(list).is_empty(), "{list}");
        assert!(app.prism.is_video_page(list.into()), "{list}");
    }
}

/// A link to a stream: its video is saved, in the quality from Settings, and named so.
#[test]
fn a_link_to_a_stream_is_a_video() {
    let film = prism_testserver::HlsFixture::synthetic(3, 4, 20_000, 9);
    let mut phone = Phone::new();
    phone.server = phone
        .block(TestServer::start(ServerConfig {
            hls: Some(film.clone()),
            ..Default::default()
        }))
        .unwrap();
    let app = phone.start();
    // The pieces are no real video: kept as they come.
    app.set("video.ffmpegPath", phone.text("no-ffmpeg").into());
    app.set("video.preferredHeight", 720.into());
    let link = phone.server.url("/hls/master.m3u8");
    let share = |link: &str| {
        let share = app.prism.clone().share(link.into(), None);
        phone.block(share).unwrap()
    };
    app.set("general.showCaptureDialog", true.into());
    let asked = share(&link);
    let q = question(&asked).expect("a question");
    assert_eq!(
        (q.file_name.as_str(), q.category.as_str()),
        ("master.mp4", "video")
    );
    assert!(q.save_dir.ends_with("Video"), "{}", q.save_dir);
    assert_eq!((q.quality.as_deref(), q.probing), (Some("720p"), false));
    assert_eq!(q.problem, None);
    let gone = share(&phone.server.url("/blob/gone.m3u8"));
    assert!(question(&gone).unwrap().problem.is_some(), "{gone:?}");
    app.set("general.showCaptureDialog", false.into());
    phone.server.reset_stats();
    let ShareState::Started { items } = share(&format!("{link}?again=1")).state else {
        panic!("it didn't start");
    };
    assert_eq!(items[0].file_name, "master.mp4");
    assert_eq!(items[0].category, "video");
    until("the stream", || {
        let item = app.item(&items[0].id);
        assert_ne!(item.status, Status::Failed, "{:?}", item.error);
        item.status == Status::Completed
    });
    assert!(phone.asked_for("/hls/v1/") > 0);
    assert_eq!(phone.asked_for("/hls/v0/") + phone.asked_for("/hls/v2/"), 0);
    // Without ffmpeg it stays an MPEG-TS file, and says so.
    let item = app.item(&items[0].id);
    assert!(item.path.ends_with("master.ts"), "{}", item.path);
    assert_eq!(
        std::fs::read(&item.path).unwrap(),
        film.expected_variant_bytes(1)
    );
    // From a page it has the page's name.
    let session = Some(WebSession::default());
    let open = app.prism.clone().open_from_page(
        format!("{link}?page=1"),
        Some("Trip 1/2".into()),
        session,
        false,
    );
    let ShareState::Started { items } = phone.block(open).unwrap() else {
        panic!("it didn't start");
    };
    assert_eq!(items[0].file_name, "Trip 1_2.mp4");
    app.end();
}

/// Only the user knows which files of a torrent are wanted, so a page's torrent asks. Its file is
/// read with the page's sign-in.
#[test]
fn a_torrent_of_a_page_asks_which_files() {
    let phone = Phone::new();
    let app = phone.start();
    app.torrents_offline();
    let file = phone.torrent();
    let bytes = std::fs::read(file.trim_start_matches("file://")).unwrap();
    phone
        .server
        .put_blob("t.torrent", bytes, "application/x-bittorrent");
    phone
        .server
        .put_blob("login.torrent", "<html>Sign in</html>", "text/html");
    let session = || {
        Some(WebSession {
            cookies: Some("sid=1".into()),
            ..Default::default()
        })
    };
    let open = |url: &str, torrents_ask: bool| {
        let open = (app.prism.clone()).open_from_page(url.into(), None, session(), torrents_ask);
        phone.block(open).unwrap()
    };
    let source = |state: ShareState| match state {
        ShareState::Asking {
            ask: Ask::Torrent { source },
        } => source,
        other => panic!("{other:?}"),
    };
    let magnet = format!("magnet:?xt=urn:btih:{:040x}&dn=Film", 5);
    assert_eq!(source(open(&magnet, true)), magnet);
    let link = phone.server.url("/blob/t.torrent");
    let kept = source(open(&link, true));
    assert!(app.items().is_empty());
    let asked = phone.server.stats().requests;
    assert_eq!(asked.last().unwrap().cookie.as_deref(), Some("sid=1"));
    let offer = phone.block(app.prism.clone().torrent_open(kept)).unwrap();
    assert_eq!(offer.name, "a.txt");
    assert_eq!(offer.files.len(), 1);
    let login = phone.server.url("/blob/login.torrent");
    assert_eq!(open(&login, true), ShareState::Page { url: login });
    // One that can't be read: the sheet tries it again and says why.
    let gone = phone.server.url("/blob/gone.torrent");
    assert_eq!(source(open(&gone, true)), gone);
    assert!(app.items().is_empty());
    // More links at once start as the settings say.
    let state = open(&magnet, false);
    assert!(matches!(state, ShareState::Started { .. }), "{state:?}");
    assert!(matches!(open(&magnet, true), ShareState::Already { .. }));
    app.end();
}

/// "download.php?id=5" is a torrent when the server says so, or when it is one: many sites call
/// every file "octet-stream". It is read with the page's sign-in, and what only begins with the
/// same letter stays a file with all of its bytes.
#[test]
fn a_torrent_behind_any_address_is_a_torrent() {
    let phone = Phone::new();
    let app = phone.start();
    app.torrents_offline();
    let file = phone.torrent();
    let bytes = std::fs::read(file.trim_start_matches("file://")).unwrap();
    let put = |name: &str, data: Vec<u8>, mime: &str| {
        phone.server.put_blob(name, data, mime);
        phone.server.url(&format!("/blob/{name}"))
    };
    let said = put("download.php", bytes.clone(), "application/x-bittorrent");
    let silent = put("get.php", bytes.clone(), "application/octet-stream");
    let wrong = put("file.php", bytes.clone(), "text/html");
    let open = |url: &str, session: Option<WebSession>, torrents_ask: bool| {
        let open = (app.prism.clone()).open_from_page(url.into(), None, session, torrents_ask);
        phone.block(open).unwrap()
    };
    let member = || {
        Some(WebSession {
            cookies: Some("sid=1".into()),
            ..Default::default()
        })
    };
    for ask in [false, true] {
        app.set("general.showCaptureDialog", ask.into());
        for url in [&said, &silent, &wrong] {
            phone.server.reset_stats();
            let state = open(url, member(), true);
            let ShareState::Asking {
                ask: Ask::Torrent { source },
            } = state
            else {
                panic!("{url}: {state:?}");
            };
            let asked = phone.server.stats().requests;
            assert!(asked.iter().all(|r| r.cookie.as_deref() == Some("sid=1")));
            // What the sheet opens needs no sign-in any more.
            phone.server.reset_stats();
            let offer = phone.block(app.prism.clone().torrent_open(source)).unwrap();
            assert_eq!(offer.name, "a.txt");
            assert!(phone.server.stats().requests.is_empty());
        }
        assert!(app.items().is_empty());
    }
    // A tap on a link asks through a capture, and that one says it, too.
    for (url, torrent) in [
        (silent.clone(), true),
        (phone.server.url("/file/get.php?size=5K"), false),
    ] {
        let c = app.prism.capture_open(url, member()).unwrap();
        assert!(!c.is_torrent, "nobody was asked yet");
        let known = || {
            let of = |e: &Event| match e {
                Event::CaptureUpdated { capture: k } if k.id == c.id && !k.probing => {
                    Some(k.is_torrent)
                }
                _ => None,
            };
            app.events(of).pop()
        };
        until("the server's answer", || known().is_some());
        assert_eq!(known(), Some(torrent));
        app.prism.capture_cancel(c.id.clone());
    }
    // Shared from another app: asked about by its address, as any other torrent.
    let shared = phone.block(app.prism.clone().share(said.clone(), None));
    let asking = ShareState::Asking {
        ask: Ask::Torrent {
            source: said.clone(),
        },
    };
    assert_eq!(shared.unwrap().state, asking);
    // Where nobody asks it starts with everything in it, once.
    app.set("general.showCaptureDialog", false.into());
    let ShareState::Started { items } = open(&said, member(), false) else {
        panic!("it didn't start");
    };
    assert_eq!(items[0].kind, ItemKind::Torrent);
    assert_eq!(
        (items[0].file_name.as_str(), items[0].size),
        ("a.txt", Some(5))
    );
    for again in [&said, &silent] {
        let state = open(again, member(), true);
        assert!(matches!(state, ShareState::Already { .. }), "{state:?}");
    }
    // No torrents, whatever their first bytes or their type look like.
    let odd = b"d8:announce, but not at all a torrent ".repeat(2000);
    let plain = b"delivery note ".repeat(5000);
    for (name, data, mime) in [
        ("odd.php", odd, "application/octet-stream"),
        ("plain.php", plain, "application/octet-stream"),
        (
            "named.php",
            b"not found".to_vec(),
            "application/x-bittorrent",
        ),
    ] {
        let url = put(name, data.clone(), mime);
        let state = open(&url, member(), true);
        let ShareState::Started { items } = state else {
            panic!("{url}: {state:?}");
        };
        let id = items[0].id.clone();
        until("the file", || app.item(&id).status == Status::Completed);
        let item = app.item(&id);
        assert_ne!(item.kind, ItemKind::Torrent, "{url}");
        assert!(std::fs::read(&item.path).unwrap() == data, "{url}");
    }
    app.end();
}

/// A phone's index of media can still have a file that is gone, and gives its name to nobody:
/// "Prism can't write to this folder" was wrong, and trying again never helped.
#[test]
fn a_name_the_phone_still_holds_gets_a_number() {
    let film = prism_testserver::HlsFixture::synthetic(1, 3, 20_000, 9);
    let mut phone = Phone::new();
    phone.server = phone
        .block(TestServer::start(ServerConfig {
            hls: Some(film.clone()),
            ..Default::default()
        }))
        .unwrap();
    let app = phone.start();
    app.set("video.ffmpegPath", phone.text("no-ffmpeg").into());
    app.set("downloads.useCategoryFolders", false.into());
    let dir = phone.path("Prism");
    use std::io::ErrorKind::{AlreadyExists, PermissionDenied};
    for (name, error) in [("a.bin", PermissionDenied), ("b.bin", AlreadyExists)] {
        prism_engine::pretend::held(&dir.join(name), error);
        let url = phone.server.url(&format!("/file/{name}?size=300K"));
        let item = app.finished(&phone, &url, &dir);
        assert_eq!(item.file_name, name.replace('.', " (1)."));
        assert_eq!(std::fs::metadata(&item.path).unwrap().len(), 300 << 10);
    }
    prism_engine::pretend::held(&dir.join("master.ts"), PermissionDenied);
    let item = app.finished(&phone, &phone.server.url("/hls/master.m3u8"), &dir);
    assert_eq!(item.file_name, "master (1).ts");
    assert_eq!(
        std::fs::read(&item.path).unwrap(),
        film.expected_variant_bytes(0)
    );
    app.end();
}

/// A finished file keeps nobody's sign-in; downloaded again it takes the one the browser has now.
#[test]
fn downloading_again_takes_the_present_sign_in() {
    let phone = Phone::new();
    let app = phone.start();
    let url = phone.server.url("/file/members.bin?size=20K");
    let with = |cookies: &str, private: bool| WebSession {
        cookies: Some(cookies.into()),
        private,
        ..Default::default()
    };
    let open = (app.prism.clone()).open_from_page(url, None, Some(with("sid=1", false)), false);
    let ShareState::Started { items } = phone.block(open).unwrap() else {
        panic!("it didn't start");
    };
    let id = items[0].id.clone();
    let sent = |what: &str| {
        until(what, || app.item(&id).status == Status::Completed);
        let asked = phone.server.stats().requests;
        phone.server.reset_stats();
        assert!(!asked.is_empty(), "{what}");
        asked.last().unwrap().cookie.clone()
    };
    assert_eq!(sent("first").as_deref(), Some("sid=1"));
    let again = |s| app.prism.download_again_with(id.clone(), s).unwrap();
    again(with("sid=2", false));
    assert_eq!(sent("signed in").as_deref(), Some("sid=2"));
    app.prism.download_again(id.clone()).unwrap();
    assert_eq!(sent("without it"), None);
    // What a private tab knows stays there.
    again(with("sid=3", true));
    assert_eq!(sent("a private tab"), None);
    app.end();
}

/// "Download links" of a page that wants an account, one of the files renamed.
#[test]
fn many_links_keep_the_sign_in_and_the_new_names() {
    let phone = Phone::new();
    let app = phone.start();
    let core = app.prism.clone();
    let page = phone.server.url("/members");
    let url = |name: &str| phone.server.url(&format!("/file/{name}?size=20K"));
    let links = vec![url("one.bin"), url("two.bin")];
    let session = WebSession {
        cookies: Some("member=yes".into()),
        user_agent: Some("Prism test".into()),
        ..Default::default()
    };
    let batch = core.batch_open(links.clone(), Some(page.clone()), false, Some(session));
    let names = [(links[1].clone(), "renamed.bin".to_string())].into();
    let add = core.batch_confirm(batch.id, links, None, Start::Now, None, Some(names), false);
    phone.block(add).unwrap();
    until("both finished", || {
        app.items().len() == 2 && app.items().iter().all(|i| i.status == Status::Completed)
    });
    let mut names: Vec<_> = app.items().into_iter().map(|i| i.file_name).collect();
    names.sort();
    assert_eq!(names, ["one.bin", "renamed.bin"]);
    for r in phone.server.stats().requests {
        assert_eq!(r.cookie.as_deref(), Some("member=yes"), "{}", r.uri);
        assert_eq!(r.referer.as_deref(), Some(&*page));
    }
    app.end();
}

// ----- what was shared --------------------------------------------------------------------------

#[test]
fn an_unanswered_question_is_asked_again_after_a_restart() {
    let phone = Phone::new();
    let url = phone.server.url("/file/a.bin?size=200K");
    let app = phone.start();
    app.set("general.showCaptureDialog", true.into());
    app.set("general.skipDialogForCategorized", false.into());
    let asked = phone
        .block(app.prism.clone().share(url.clone(), None))
        .unwrap();
    let old = question(&asked).expect("a question").id.clone();
    assert_eq!(app.shares(), std::slice::from_ref(&asked));
    // Closing the sheet is no answer.
    app.prism.capture_cancel(old.clone());
    assert_eq!(app.shares().len(), 1);
    app.end();

    let app = phone.start();
    until("the question", || {
        app.shares().iter().any(|s| question(s).is_some())
    });
    let again = app.shares().remove(0);
    let new = question(&again).unwrap().id.clone();
    assert_eq!(again.id, asked.id);
    assert_ne!(new, old, "the old offer died with the app");
    let item = phone
        .block(app.prism.clone().capture_confirm(answer(&new)))
        .unwrap();
    assert_eq!(item.url, url);
    assert_eq!(app.shares(), []);
    assert_eq!(phone.inbox(), serde_json::json!([]));
    let last = app.events(|e| match e {
        Event::SharesChanged { shares } => Some(shares.len()),
        _ => None,
    });
    assert_eq!(last.last(), Some(&0));
    app.end();
}

#[test]
fn a_question_stays_when_its_answer_could_not_be_saved() {
    let phone = Phone::new();
    let app = phone.start();
    app.set("general.showCaptureDialog", true.into());
    app.set("general.skipDialogForCategorized", false.into());
    let url = phone.server.url("/file/a.bin?size=200K");
    let asked = phone.block(app.prism.clone().share(url, None)).unwrap();
    let old = question(&asked).unwrap().id.clone();
    phone.fill_disk();
    let confirm = |id: &str| phone.block(app.prism.clone().capture_confirm(answer(id)));
    let PrismError::Failed { fix, .. } = confirm(&old).unwrap_err();
    assert_eq!(fix, Fix::FreeSpace);
    phone.free_disk();
    // The same one, so what was typed in its sheet is still right.
    let open = app.shares();
    assert_eq!(question(&open[0]).map(|c| &c.id), Some(&old));
    confirm(&old).unwrap();
    assert_eq!(app.shares(), []);
    assert_eq!(app.items().len(), 1);
    app.end();
}

#[test]
fn a_share_put_away_is_over() {
    let phone = Phone::new();
    let app = phone.start();
    app.set("general.showCaptureDialog", true.into());
    app.set("general.skipDialogForCategorized", false.into());
    let url = phone.server.url("/file/a.bin?size=200K");
    let asked = phone.block(app.prism.clone().share(url, None)).unwrap();
    let capture = question(&asked).unwrap().id.clone();
    app.prism.share_done(asked.id);
    assert_eq!(app.shares(), []);
    assert_eq!(phone.inbox(), serde_json::json!([]));
    let e = phone
        .block(app.prism.clone().capture_confirm(answer(&capture)))
        .unwrap_err();
    assert_eq!(
        key(&e),
        "This question is out of date. Open the link again."
    );
    // A text without a link has nothing to come back to.
    let nothing = phone
        .block(app.prism.clone().share("nic tu není".into(), None))
        .unwrap();
    assert!(matches!(nothing.state, ShareState::Failed { .. }));
    assert_eq!(app.shares(), []);
    app.end();
}

/// The app may be ended before a slow server answers. What was put away stays away.
#[test]
fn a_share_put_away_while_it_is_read_stays_away() {
    let phone = Phone::new();
    let app = phone.start();
    app.set("general.showCaptureDialog", true.into());
    app.set("general.skipDialogForCategorized", false.into());
    let slow = phone.server.url("/file/a.bin?size=200K&ttfb_ms=5000");
    phone.poke(app.prism.clone().share(slow, None));
    // It is in the list a moment before; put away then, it is simply gone.
    until("the reading", || phone.inbox()[0]["tries"] == 1);
    app.prism.share_done(app.shares().remove(0).id);
    assert_eq!(app.shares(), []);
    assert_eq!(phone.inbox()[0]["dismissed"], true);
    app.end();
    let app = phone.start();
    until("read to its end", || phone.inbox() == serde_json::json!([]));
    let told = app.events(|e| match e {
        Event::Share { update } => Some(update.clone()),
        Event::SharesChanged { shares } => shares.first().cloned(),
        _ => None,
    });
    assert_eq!(told, []);
    app.end();
    // One that ended the app every time isn't kept either.
    phone.write_inbox(serde_json::json!([
        {"id": "1", "text": "https://a.test/1", "at": 5, "tries": 3, "dismissed": true},
        {"id": "2", "text": "https://a.test/2", "at": 5, "tries": 3},
    ]));
    let app = phone.start();
    until("only the other one", || {
        phone.inbox().as_array().unwrap().len() == 1
    });
    assert_eq!(app.shares()[0].id, "2");
    app.end();
}

#[test]
fn many_shared_links_are_over_once_they_are_added() {
    let phone = Phone::new();
    let app = phone.start();
    let (a, b) = (
        phone.server.url("/file/a.bin?size=1K"),
        phone.server.url("/file/b.bin?size=1K"),
    );
    let asked = phone
        .block(app.prism.clone().share(format!("{a} {b}"), None))
        .unwrap();
    let ShareState::Asking {
        ask: Ask::Links { batch },
    } = asked.state
    else {
        panic!("{asked:?}");
    };
    app.prism.batch_cancel(batch.id.clone());
    assert_eq!(app.shares().len(), 1);
    // One of the two is an answer too.
    phone
        .block(app.prism.clone().batch_confirm(
            batch.id,
            vec![b],
            None,
            Start::Later,
            None,
            None,
            false,
        ))
        .unwrap();
    assert_eq!(app.shares(), []);
    app.end();
}

#[test]
fn a_link_that_ends_the_app_does_not_take_the_others_along() {
    let phone = Phone::new();
    let now = chrono_now();
    let line = |n: u32, at: i64, tries: u32| {
        serde_json::json!({
            "id": n.to_string(), "at": at, "tries": tries,
            "text": phone.server.url(&format!("/file/{n}.bin?size=1K")),
        })
    };
    let month = 30 * 24 * 3600 * 1000;
    phone.write_inbox(serde_json::json!([
        line(1, now, 3),
        line(2, now - month, 0),
        line(3, now, 2),
        line(4, now, 0),
    ]));
    let app = phone.start();
    until("both good ones", || app.items().len() == 2);
    until("their lines are gone", || app.shares().len() == 2);
    for (s, id, why) in [
        (
            &app.shares()[0],
            "1",
            "Prism was closed several times while it was reading this link.",
        ),
        (
            &app.shares()[1],
            "2",
            "This link has been waiting for more than a week.",
        ),
    ] {
        assert_eq!(s.id, id);
        let ShareState::Failed { text, fix, url } = &s.state else {
            panic!("{s:?}");
        };
        assert_eq!((text.key.as_str(), *fix), (why, Fix::Retry));
        assert!(
            url.as_ref()
                .is_some_and(|u| u.contains(&format!("/{id}.bin")))
        );
    }
    assert_eq!(phone.inbox().as_array().unwrap().len(), 2);
    // The user can still have them.
    let again = phone
        .block(app.prism.clone().share_retry("1".into()))
        .unwrap();
    assert!(
        matches!(again.state, ShareState::Started { .. }),
        "{again:?}"
    );
    assert_eq!(app.shares().len(), 1);
    assert!(
        phone
            .block(app.prism.clone().share_retry("1".into()))
            .is_none()
    );
    app.end();
}

/// Twice the app ended while these were read: only the one to blame may use up its last try.
#[test]
fn links_that_may_end_the_app_are_read_alone() {
    let phone = Phone::new();
    let line = |n: u32, tries: u32, opts: &str| {
        serde_json::json!({
            "id": n.to_string(), "at": chrono_now(), "tries": tries,
            "text": phone.server.url(&format!("/file/{n}.bin?size=1K{opts}")),
        })
    };
    phone.write_inbox(serde_json::json!([
        line(1, 2, "&ttfb_ms=20000"),
        line(2, 2, ""),
        line(3, 0, ""),
    ]));
    let app = phone.start();
    until("the first is read", || phone.asked_for("/1.bin") > 0);
    // The healthy one went before them.
    assert_eq!(downloads(&app).len(), 1);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(phone.asked_for("/2.bin"), 0);
    let saved = phone.inbox();
    let tries = saved
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["tries"].as_u64());
    assert_eq!(tries.collect::<Vec<_>>(), [Some(3), Some(2)]);
    app.end();
}

/// Without the rows of links that are still being read: those have no file yet.
fn downloads(app: &App) -> Vec<Item> {
    let mut items = app.items();
    items.retain(|i| !i.path.is_empty());
    items
}

fn chrono_now() -> i64 {
    std::time::UNIX_EPOCH.elapsed().unwrap().as_millis() as i64
}

#[test]
fn slow_links_do_not_stop_a_healthy_one_after_a_start() {
    let phone = Phone::new();
    let now = chrono_now();
    let line = |n: u32, opts: &str| {
        serde_json::json!({
            "id": n.to_string(), "at": now, "tries": 0,
            "text": phone.server.url(&format!("/file/{n}.bin?size=1K{opts}")),
        })
    };
    let slow = "&ttfb_ms=20000";
    phone.write_inbox(serde_json::json!([
        line(1, slow),
        line(2, slow),
        line(3, ""),
        line(4, slow),
        line(5, slow),
    ]));
    let app = phone.start();
    until("the healthy one", || downloads(&app).len() == 1);
    // On a busy computer the fourth can begin before the first two.
    for n in [1, 2, 4] {
        until("three are read", || {
            phone.asked_for(&format!("/{n}.bin")) > 0
        });
    }
    // Only the ones being read used up a try.
    let tries: Vec<_> = phone
        .inbox()
        .as_array()
        .unwrap()
        .iter()
        .map(|l| (l["id"].as_str().unwrap().to_string(), l["tries"].as_u64()))
        .collect();
    let want = [("1", 1), ("2", 1), ("4", 1), ("5", 0)];
    let shares = app.prism.snapshot().shares;
    assert_eq!(
        tries,
        want.map(|(id, n)| (id.to_string(), Some(n))),
        "{shares:?}"
    );
    app.end();
}

#[test]
fn one_link_shared_twice_at_once_is_one_download() {
    let phone = Phone::new();
    let app = phone.start();
    let url = phone.server.url("/file/a.bin?size=1K&ttfb_ms=600");
    let share = |t: String| app.prism.clone().share(t, None);
    let (a, b, c) = phone.block(async {
        tokio::join!(
            share(url.clone()),
            share(url.clone()),
            share(format!("Look at this: {url}"))
        )
    });
    assert_eq!(app.items().len(), 1);
    let (a, b, c) = (a.unwrap(), b.unwrap(), c.unwrap());
    assert_eq!(a, b, "the second one joined the first");
    // Either of the two texts may come first.
    let new = |s: &ShareUpdate| matches!(s.state, ShareState::Started { .. });
    let listed = |s: &ShareUpdate| matches!(s.state, ShareState::Already { .. });
    assert!(
        (new(&a) && listed(&c)) || (listed(&a) && new(&c)),
        "{a:?} {c:?}"
    );
    assert_eq!(app.shares(), []);
    app.end();
}

/// The app's code answers every event with an exception, which comes here as a panic.
#[test]
fn an_exception_in_the_app_stops_nothing() {
    struct Broken;
    impl Listener for Broken {
        fn on_event(&self, _: Event) {
            panic!("an exception in the app");
        }
    }
    let phone = Phone::new();
    let app = phone.start_with(Arc::new(Broken));
    app.set_connection(WIFI);
    app.set_power(CHARGING);
    let url = phone.server.url("/file/a.bin?size=1K");
    let shared = phone.block(app.clone().share(url, None)).unwrap();
    assert!(matches!(shared.state, ShareState::Started { .. }));
    let now = || app.snapshot();
    until("the file", || now().items[0].status == Status::Completed);
    // Nothing keeps the phone awake afterwards.
    until("rest", || !now().activity.needs_background);
    assert_eq!(now().shares, []);
    app.shutdown();
}

#[test]
fn a_link_that_leads_to_a_listed_file_is_found_in_the_list() {
    let phone = Phone::new();
    let app = phone.start();
    let file = "/file/a.bin?size=1K";
    let url = phone.server.url(file);
    let first = phone.block(app.prism.clone().share(url, None)).unwrap();
    assert!(matches!(first.state, ShareState::Started { .. }));
    let short = phone.server.url("/redirect/2?to=/file/a.bin%3Fsize%3D1K");
    let second = phone.block(app.prism.clone().share(short, None)).unwrap();
    assert!(
        matches!(second.state, ShareState::Already { .. }),
        "{second:?}"
    );
    assert_eq!(app.items().len(), 1);
    app.end();
}

// ----- files ------------------------------------------------------------------------------------

/// One folder of Prism inside another, or one for two purposes: a file is in Files once.
#[test]
fn a_file_is_listed_once_however_the_folders_lie() {
    let phone = Phone::new();
    let app = phone.start();
    let root = phone.path("Prism");
    let write = |name: &str| {
        let file = root.join(name);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, [0; 10]).unwrap();
    };
    write("Video/one.mp4");
    write("two.bin");
    write("Video/three.bin.part");
    for (default, torrents, received) in [
        ("Prism/Video", "Prism", "Prism"),
        ("Prism/Video", "Prism", ""),
        ("Prism", "Prism/Video", "Prism"),
        ("Prism/Empty", "Prism", "Prism/Video"),
    ] {
        let at = |dir: &str| match dir {
            "" => String::new(),
            dir => phone.text(dir),
        };
        app.set("downloads.defaultDir", at(default).into());
        app.set("connection.torrentFolder", at(torrents).into());
        app.set("send.folder", at(received).into());
        let files = phone.block(app.prism.clone().library()).unwrap();
        let mut names: Vec<_> = files.iter().map(|f| f.name.as_str()).collect();
        names.sort_unstable();
        assert_eq!(names, ["one.mp4", "two.bin"], "{default} {torrents}");
        let storage = phone.block(app.prism.clone().storage()).unwrap();
        assert_eq!((storage.used_by_prism, storage.unfinished), (30, 10));
    }
    app.end();
}

#[test]
fn moving_and_renaming_never_replace_another_file() {
    let phone = Phone::new();
    let app = phone.start();
    let (a, b) = (phone.path("Prism/A"), phone.path("Prism/B"));
    let one = app.finished(
        &phone,
        &phone.server.url("/file/r.bin?size=1000&seed=1"),
        &a,
    );
    let two = app.finished(
        &phone,
        &phone.server.url("/file/r.bin?size=2000&seed=2"),
        &b,
    );
    let to_b = b.to_string_lossy().into_owned();
    let moved = phone
        .block(
            app.prism
                .clone()
                .move_items(vec![one.id.clone()], to_b.clone()),
        )
        .unwrap();
    assert_eq!(moved, [1, 0]);
    let size = |i: &Item| std::fs::metadata(&i.path).unwrap().len();
    let (one, two) = (app.item(&one.id), app.item(&two.id));
    assert_eq!((size(&one), size(&two)), (1000, 2000));
    assert_eq!(one.file_name, "r (1).bin");
    assert_eq!(Path::new(&one.save_dir), b);
    // Through the details as well.
    let three = app.finished(
        &phone,
        &phone.server.url("/file/r.bin?size=3000&seed=3"),
        &a,
    );
    let change = ItemChange {
        file_name: Some(three.file_name.clone()),
        save_dir: Some(to_b),
        ..Default::default()
    };
    let three = phone
        .block(app.prism.clone().change_item(three.id, change))
        .unwrap();
    assert_eq!(three.file_name, "r (2).bin");
    // Renaming onto a file is refused, from the list and from Files.
    let change = ItemChange {
        file_name: Some("r.bin".into()),
        ..Default::default()
    };
    let e = phone
        .block(app.prism.clone().change_item(one.id.clone(), change))
        .unwrap_err();
    assert_eq!(key(&e), "A file with this name is already here.");
    let e = phone
        .block(app.prism.clone().rename_file(one.path.clone(), "r".into()))
        .unwrap_err();
    assert_eq!(key(&e), "A file with this name is already here.");
    std::fs::write(b.join("mine.txt"), "mine").unwrap();
    let e = phone
        .block(
            app.prism
                .clone()
                .rename_file(one.path.clone(), "mine.txt".into()),
        )
        .unwrap_err();
    assert_eq!(key(&e), "A file with this name is already here.");
    let sizes = [&one, &two, &three].map(size);
    assert_eq!(sizes, [1000, 2000, 3000]);
    // A free name is fine.
    let new = phone
        .block(
            app.prism
                .clone()
                .rename_file(one.path.clone(), "own".into()),
        )
        .unwrap();
    assert_eq!(app.item(&one.id).path, new);
    assert!(new.ends_with("own.bin") && Path::new(&new).is_file());
    app.end();
}

/// The lists show the title of a video: renamed, it has to be called the new name there as well,
/// also after a restart. Moved or saved without a change of the name, it keeps its title.
#[test]
fn a_renamed_video_is_called_so_everywhere() {
    let phone = Phone::new();
    let app = phone.start();
    let home = phone.path("Prism");
    let url = phone.server.url("/file/clip%20%5Bx1%5D.mp4?size=1000");
    let item = app.finished(&phone, &url, &home);
    app.end();
    phone
        .db()
        .execute(
            r#"UPDATE downloads SET media = '{"title": "Clip: from the web"}'"#,
            [],
        )
        .unwrap();
    let app = phone.start();
    let title = |app: &App| app.item(&item.id).media.unwrap().title.unwrap();
    let change = |name: Option<&str>, dir: Option<PathBuf>| {
        let change = ItemChange {
            file_name: name.map(String::from),
            save_dir: dir.map(|d| d.to_string_lossy().into_owned()),
            description: Some("a note".into()),
            ..Default::default()
        };
        phone
            .block(app.prism.clone().change_item(item.id.clone(), change))
            .unwrap()
    };
    change(Some(&item.file_name), None);
    let moved = change(None, Some(phone.path("Prism/Trip")));
    assert_eq!(moved.media.unwrap().title.unwrap(), "Clip: from the web");
    let named = change(Some("My v1.2 trip.mp4"), None);
    assert_eq!(named.file_name, "My v1.2 trip.mp4");
    assert_eq!(named.media.unwrap().title.unwrap(), "My v1.2 trip");
    // The same from Files, where the name comes without its end.
    let new = phone
        .block(app.prism.clone().rename_file(named.path, "Beach".into()))
        .unwrap();
    assert!(new.ends_with("Beach.mp4"), "{new}");
    assert_eq!(title(&app), "Beach");
    app.end();
    let app = phone.start();
    assert_eq!(title(&app), "Beach");
    app.end();
}

/// Files picked in "Files": one of the list, one Prism knows nothing about, one outside.
#[test]
fn files_move_with_their_downloads() {
    let phone = Phone::new();
    let app = phone.start();
    let (home, to) = (phone.path("Prism"), phone.path("Prism/Trip"));
    std::fs::create_dir_all(&to).unwrap();
    let url = phone.server.url("/file/r.bin?size=1000");
    let item = app.finished(&phone, &url, &home);
    let text = |p: PathBuf| p.to_string_lossy().into_owned();
    std::fs::write(home.join("note.txt"), "new").unwrap();
    std::fs::write(to.join("note.txt"), "old").unwrap();
    std::fs::write(phone.path("outside.txt"), "x").unwrap();
    let paths = vec![
        item.path.clone(),
        text(home.join("note.txt")),
        phone.text("outside.txt"),
        text(home.join("gone.txt")),
    ];
    let done = phone
        .block(app.prism.clone().move_files(paths, text(to.clone())))
        .unwrap();
    assert_eq!(done.moved.len(), 2, "{done:?}");
    assert_eq!(done.moved[0].to, app.item(&item.id).path);
    assert!(to.join("r.bin").is_file() && !home.join("r.bin").exists());
    assert_eq!(std::fs::read_to_string(&done.moved[1].to).unwrap(), "new");
    assert_eq!(std::fs::read_to_string(to.join("note.txt")).unwrap(), "old");
    let why: Vec<_> = done.kept.iter().map(|k| k.why.key.as_str()).collect();
    let expected = ["This file isn't in Prism's folders.", "The file is gone."];
    assert_eq!(why, expected);
    assert!(phone.path("outside.txt").exists());
    app.end();
}

/// As [`a_torrent_opened_twice_is_one_download`].
#[test]
fn a_magnet_opened_twice_is_one_download() {
    let phone = Phone::new();
    let app = phone.start_silent();
    let magnet = |n: usize, more: &str| format!("magnet:?xt=urn:btih:{n:040x}&dn=Film{more}");
    let add = |m: String| app.prism.torrent_add_blind(m, false).unwrap().id;
    app.torrents_offline();
    app.prism.set_connection(Connection {
        online: false,
        ..WIFI
    });
    let first = add(magnet(0, ""));
    assert_eq!(add(magnet(0, "")), first);
    // The same torrent from another site.
    assert_eq!(add(magnet(0, "+2026&tr=udp://a.cz:1")), first);
    assert_eq!(app.items().len(), 1);
    // Two taps at once.
    for n in 1..30 {
        let both = std::sync::Barrier::new(2);
        let tap = || {
            both.wait();
            add(magnet(n, ""))
        };
        std::thread::scope(|s| {
            let other = s.spawn(tap);
            assert_eq!(tap(), other.join().unwrap());
        });
        assert_eq!(app.items().len(), n + 1);
    }
    app.end();
}

#[test]
fn a_torrents_offer_survives_a_wrong_answer() {
    let phone = Phone::new();
    let app = phone.start();
    app.torrents_offline();
    let offer = phone
        .block(app.prism.clone().torrent_open(phone.torrent()))
        .unwrap();
    let add = |picked: Vec<u32>| {
        let id = offer.id.clone();
        phone.block(
            app.prism
                .clone()
                .torrent_add(id, picked, None, Start::Later, None, false),
        )
    };
    assert_eq!(key(&add(vec![]).unwrap_err()), "Pick at least one file.");
    phone.fill_disk();
    let PrismError::Failed { fix, .. } = add(vec![0]).unwrap_err();
    assert_eq!(fix, Fix::FreeSpace);
    phone.free_disk();
    let added = add(vec![0]).unwrap();
    assert_eq!(added.kind, ItemKind::Torrent);
    assert_eq!(key(&add(vec![0]).unwrap_err()), "Open the torrent again.");
    app.end();
}

/// The system gets only what it can finish: not what `handoff` would refuse, and nothing while
/// Prism saves the battery.
#[test]
fn only_what_the_system_can_finish_is_offered_to_it() {
    let phone = Phone::new();
    let app = phone.start();
    // Three at once is the usual, and the fourth would wait for one to end.
    app.set("downloads.maxSimultaneous", 6.into());
    let mut plain = Vec::new();
    for (name, how, fits) in [
        ("big", "size=64M", true),
        ("small", "size=48M", true),
        ("once", "size=64M&ranges=0", false),
        ("unsaid", "size=64M&chunked=1", false),
    ] {
        // Slow enough that none is whole before the end of the test.
        let url = format!("/file/{name}.bin?{how}&throttle=200K");
        let id = app.add_later(&phone, &phone.server.url(&url), None);
        app.prism.start_items(vec![id.clone()]);
        until("a part is here", || app.item(&id).downloaded > 256 << 10);
        if fits {
            plain.push(id);
        }
    }
    // It never ran: nobody knows its size.
    app.add_later(&phone, &phone.server.url("/file/new.bin?size=1M"), None);
    plain.reverse();
    let offered = app.prism.handoff_candidates();
    let now: Vec<_> = (app.items().into_iter())
        .map(|i| (i.id, i.file_name, i.status, i.hold, i.downloaded, i.size))
        .collect();
    assert_eq!(offered, plain, "the short one first: {now:?}");

    app.prism.set_power(Power {
        percent: 50,
        charging: false,
        saver: false,
    });
    app.set("mobile.battery.chargingOnly", true.into());
    until("all wait", || app.prism.handoff_candidates().is_empty());
    app.set("mobile.battery.chargingOnly", false.into());
    until("they are offered again", || {
        app.prism.handoff_candidates().len() == 2
    });

    for id in &plain {
        let given = phone.block(app.prism.clone().handoff(id.clone()));
        assert_eq!(given.unwrap().expect("a plain file").id, *id);
    }
    assert_eq!(app.prism.handoffs().len(), 2);
    app.end();
}

/// Two downloads of one torrent share its files, so deleting one would take the other's.
/// Paused while the system downloads it: Prism doesn't start it even for a moment.
#[test]
fn a_download_the_system_has_can_be_paused() {
    let phone = Phone::new();
    let app = phone.start();
    let url = phone.server.url("/file/a.bin?size=8M&throttle=1M");
    let id = app.add_later(&phone, &url, None);
    app.prism.start_items(vec![id.clone()]);
    until("a part is here", || app.item(&id).downloaded > 1 << 20);
    let given = phone.block(app.prism.clone().handoff(id.clone())).unwrap();
    let had = given.expect("a plain file").downloaded;
    let asked = phone.asked_for("a.bin");

    phone
        .block(app.prism.clone().handoff_cancel(id.clone()))
        .unwrap();
    assert!(app.prism.handoffs().is_empty());
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(app.item(&id).status, Status::Paused);
    assert_eq!(phone.asked_for("a.bin"), asked);
    // What was here goes on from there.
    app.prism.start_items(vec![id.clone()]);
    until("the whole file", || {
        app.item(&id).status == Status::Completed
    });
    assert!(had > 0);
    // The system's answer comes too late: a text for people.
    let late = phone
        .block(app.prism.clone().handoff_cancel(id))
        .unwrap_err();
    assert_ne!(key(&late), "Something went wrong.");
    app.end();
}

#[test]
fn a_torrent_opened_twice_is_one_download() {
    let phone = Phone::new();
    let app = phone.start();
    app.torrents_offline();
    let open = || {
        phone
            .block(app.prism.clone().torrent_open(phone.torrent()))
            .unwrap()
    };
    let add = |offer: &TorrentOffer| {
        let id = offer.id.clone();
        let adding = app
            .prism
            .clone()
            .torrent_add(id, vec![0], None, Start::Later, None, false);
        phone.block(adding)
    };
    let (first, second) = (open(), open());
    let id = add(&first).unwrap().id;
    let refused = add(&second).unwrap_err();
    assert_eq!(key(&refused), "This torrent is already in the list.");
    assert_eq!(app.items().len(), 1);
    // The offer waits: once the other one is gone, it can be used.
    let gone = app.prism.clone().delete_items(vec![id], false, true);
    phone.block(gone).unwrap();
    add(&second).unwrap();
    app.end();
}

// ----- deleting ---------------------------------------------------------------------------------

#[test]
fn deleting_finishes_when_the_screen_closes() {
    let phone = Phone::new();
    let app = phone.start();
    let url = |n: u32| {
        phone
            .server
            .url(&format!("/file/{n}.bin?size=20M&throttle=200K"))
    };
    let ids: Vec<String> = (0..5)
        .map(|n| app.add_later(&phone, &url(n), None))
        .collect();
    app.prism.start_items(ids.clone());
    until("something runs", || {
        app.items().iter().any(|i| i.downloaded > 0)
    });
    phone.poke(app.prism.clone().delete_items(ids.clone(), true, true));
    until("the list is empty", || app.items().is_empty());
    until("the app knows", || {
        let gone = app.events(|e| match e {
            Event::ItemsRemoved { ids } => Some(ids.len()),
            _ => None,
        });
        gone.iter().sum::<usize>() == ids.len()
    });
    // A tap on Download as the sheet closes.
    let capture = app
        .prism
        .capture_open(phone.server.url("/file/x.bin?size=1K"), None)
        .unwrap();
    phone.poke(app.prism.clone().capture_confirm(answer(&capture.id)));
    until("the download is there", || app.items().len() == 1);
    app.end();
}

#[test]
fn undo_brings_a_running_download_back_running() {
    let phone = Phone::new();
    let app = phone.start();
    let id = app.add_later(
        &phone,
        &phone.server.url("/file/a.bin?size=3M&throttle=300K"),
        None,
    );
    let paused = app.add_later(&phone, &phone.server.url("/file/b.bin?size=1K"), None);
    app.prism.start_items(vec![id.clone()]);
    until("it runs", || {
        app.prism
            .snapshot()
            .progress
            .iter()
            .any(|p| p.downloaded > 0)
    });
    let both = vec![id.clone(), paused.clone()];
    let delete = |ids: Vec<String>| phone.block(app.prism.clone().delete_items(ids, false, false));
    assert!(delete(both.clone()).unwrap(), "it can be undone");
    assert!(app.item(&id).trashed);
    app.prism.clone().restore_items(both);
    until("it goes on", || app.item(&id).status == Status::Completed);
    assert_ne!(app.item(&paused).status, Status::Completed);
    // Without the trash there is nothing to undo, and the app must know before it offers it.
    app.set("general.useTrash", false.into());
    assert!(!delete(vec![paused.clone()]).unwrap());
    assert_eq!(app.items().len(), 1);
    app.end();
}

/// A queue ends when its last download is deleted, and a stopped one can have a download that was
/// started by hand. Undo brings both back running, at their old place.
#[test]
fn undo_brings_a_queues_download_back_running() {
    let phone = Phone::new();
    let app = phone.start();
    let queue = app.prism.snapshot().queues[0].id.clone();
    let running = || {
        let queues = app.prism.snapshot().queues;
        queues.iter().find(|q| q.id == queue).unwrap().running
    };
    let add = |name: &str| {
        let url = format!("/file/{name}.bin?size=3M&throttle=300K");
        let id = app.add_later(&phone, &phone.server.url(&url), None);
        app.prism
            .move_to_queue(vec![id.clone()], Some(queue.clone()));
        id
    };
    let loads = |id: &str| {
        let progress = app.prism.snapshot().progress;
        progress.iter().any(|p| p.id == id && p.downloaded > 0)
    };
    let delete = |id: &str| {
        let ids = vec![id.to_string()];
        phone.block(app.prism.clone().delete_items(ids, false, false))
    };

    let (first, second) = (add("a"), add("b"));
    app.prism.start_queue(queue.clone());
    until("the queue's first one runs", || loads(&first));
    // The queue goes on with the other one, and this one takes its old turn.
    assert!(delete(&first).unwrap(), "it can be undone");
    app.prism.clone().restore_items(vec![first.clone()]);
    until("it is in the queue again", || {
        !matches!(app.item(&first).status, Status::Idle | Status::Paused)
    });
    assert!(running());
    assert!(app.item(&first).position < app.item(&second).position);

    app.prism.pause_items(vec![second.clone()]);
    assert!(delete(&first).unwrap());
    until("the queue is over", || !running());
    app.prism.clone().restore_items(vec![first.clone()]);
    until("it goes on", || loads(&first));

    // The queue doesn't run, this one does.
    app.prism.start_items(vec![second.clone()]);
    until("it runs without its queue", || loads(&second));
    assert!(delete(&second).unwrap());
    app.prism.clone().restore_items(vec![second.clone()]);
    until("both are done", || {
        app.items().iter().all(|i| i.status == Status::Completed)
    });

    // Stopped on purpose meanwhile: it waits.
    let third = add("c");
    app.prism.start_queue(queue.clone());
    until("the third runs", || loads(&third));
    assert!(delete(&third).unwrap());
    app.prism.stop_queue(queue.clone());
    app.prism.clone().restore_items(vec![third.clone()]);
    std::thread::sleep(Duration::from_millis(1500));
    assert!(matches!(
        app.item(&third).status,
        Status::Idle | Status::Paused
    ));
    app.end();
}

// ----- the start --------------------------------------------------------------------------------

#[test]
fn the_app_starts_without_what_it_can_do_without() {
    let phone = Phone::new();
    std::fs::create_dir_all(phone.path("data/browser.db/x")).unwrap();
    std::fs::create_dir_all(phone.path("data/tube.db/x")).unwrap();
    std::fs::write(phone.path("Prism"), "a file where the folder should be").unwrap();
    let app = phone.start();
    assert_eq!(app.items(), []);
    // A download there says what is wrong instead.
    let url = phone.server.url("/file/a.bin?size=1K");
    let id = app.add_later(&phone, &url, None);
    app.prism.start_items(vec![id.clone()]);
    until("it says why", || app.item(&id).status == Status::Failed);
    let item = app.item(&id);
    assert_eq!(item.fix, Fix::ChooseFolder, "{:?}", item.error_detail);
    app.end();
}

#[test]
fn the_app_starts_on_a_full_disk_and_saves_later() {
    let phone = Phone::new();
    phone.start().end();
    let saved = || -> serde_json::Value {
        let sql = "SELECT value FROM settings WHERE key = 'settings'";
        let text: String = phone.db().query_row(sql, [], |r| r.get(0)).unwrap();
        serde_json::from_str(&text).unwrap()
    };
    // The start has something to write into the settings.
    let mut v = saved();
    v["downloads"]["defaultDir"] = "".into();
    let sql = "UPDATE settings SET value = ?1 WHERE key = 'settings'";
    phone.db().execute(sql, [v.to_string()]).unwrap();
    phone.fill_disk();
    let app = phone.start_silent();
    let folder = serde_json::json!(phone.path("Prism"));
    let now: serde_json::Value = serde_json::from_str(&app.prism.settings().json).unwrap();
    assert_eq!(now["downloads"]["defaultDir"], folder);
    assert_eq!(saved()["downloads"]["defaultDir"], "");
    phone.free_disk();
    phone.block(app.prism.clone().entered_foreground());
    assert_eq!(saved()["downloads"]["defaultDir"], folder);
    app.end();
}

/// A computer's settings don't make the phone pass for the computer, its own ones do come back.
#[test]
fn a_computers_settings_leave_the_phone_its_name_and_folder() {
    let phone = Phone::new();
    let app = phone.start();
    app.set("send.alias", "My phone".into());
    let own = app.prism.export_settings().unwrap();
    let mut other: serde_json::Value = serde_json::from_str(&own).unwrap();
    other.as_object_mut().unwrap().remove("mobile");
    other["send"]["alias"] = "My computer".into();
    other["downloads"]["defaultDir"] = "C:\\Users\\me\\Downloads".into();
    other["appearance"]["accent"] = "red".into();
    let import = |json: String| {
        phone
            .block(app.prism.clone().import_settings(json))
            .unwrap()
    };
    let alias = |s: &AppSettings| {
        let all: serde_json::Value = serde_json::from_str(&s.json).unwrap();
        all["send"]["alias"].clone()
    };
    let after = import(other.to_string());
    assert_eq!(after.accent, "red");
    assert_eq!(after.download_dir, phone.text("Prism"));
    assert_eq!(alias(&after), "My phone");
    app.set("send.alias", "Another name".into());
    assert_eq!(alias(&import(own)), "My phone");
    app.end();
}

/// Two settings change at once: what the app hears last is how they are.
#[test]
fn the_app_hears_the_newest_settings_last() {
    #[derive(Default)]
    struct Slow(Mutex<Vec<AppSettings>>);
    impl Listener for Slow {
        fn on_event(&self, event: Event) {
            if let Event::SettingsChanged { settings } = event {
                if settings.mobile.haptics {
                    std::thread::sleep(Duration::from_millis(600));
                }
                self.0.lock().unwrap().push(settings);
            }
        }
    }
    let phone = Phone::new();
    let heard = Arc::new(Slow::default());
    let app = phone.start_with(heard.clone());
    let off = |path: &str| app.set_setting(path.into(), "false".into()).unwrap();
    std::thread::scope(|s| {
        s.spawn(|| off("mobile.seedOnPower"));
        std::thread::sleep(Duration::from_millis(200));
        off("mobile.haptics");
    });
    let last = heard.0.lock().unwrap().last().cloned().unwrap();
    assert!(!last.mobile.haptics && !last.mobile.seed_on_power);
    app.shutdown();
}

/// What the PC's window does for "Right away": the app says what is open instead of it.
#[test]
fn finished_downloads_leave_right_away_unless_they_are_open() {
    let phone = Phone::new();
    let app = phone.start();
    app.set("general.removeFinishedAtOnce", true.into());
    let dir = phone.path("Prism");
    let url = |n: &str| phone.server.url(&format!("/file/{n}.bin?size=1K"));
    let open = app.finished(&phone, &url("open"), &dir);
    app.prism.show_item(open.id.clone(), true);
    let closed = app.finished(&phone, &url("closed"), &dir);
    until("it left the list", || app.items().len() == 1);
    assert_eq!(app.items()[0].id, open.id);
    let removed = app.events(|e| match e {
        Event::ItemsRemoved { ids } => Some(ids.clone()),
        _ => None,
    });
    assert_eq!(removed, [[closed.id]]);
    app.prism.show_item(open.id, false);
    until("the other one too", || app.items().is_empty());
    for i in [open.path, closed.path] {
        assert!(Path::new(&i).exists(), "the files stay");
    }
    app.end();
}

/// It isn't replaced by an empty one: the list may still be saved from it.
#[test]
fn a_damaged_list_is_repaired_and_kept() {
    let phone = Phone::new();
    let garbage = b"not a database, but longer than its header is supposed to be. ".repeat(20);
    std::fs::create_dir_all(phone.path("data")).unwrap();
    std::fs::write(phone.path("data/prism.db"), &garbage).unwrap();
    let app = phone.start();
    let notice = app.prism.list_notice().expect("the user hears of it");
    assert!(
        notice
            .text
            .key
            .starts_with("The list of downloads was damaged")
    );
    assert_eq!(notice.fix, Fix::None);
    app.end();
    // Also the next start says it, until the user has seen it.
    let app = phone.start();
    assert_eq!(app.prism.list_notice(), Some(notice));
    app.prism.clone().list_notice_seen();
    until("the notice goes", || app.prism.list_notice().is_none());
    app.end();
    let app = phone.start();
    assert_eq!(app.prism.list_notice(), None);
    app.end();
    let files = std::fs::read_dir(phone.path("data")).unwrap().flatten();
    let kept = files
        .filter(|f| {
            f.file_name()
                .to_string_lossy()
                .starts_with("prism-damaged-")
        })
        .find(|f| f.path().extension().is_some_and(|e| e == "db"));
    assert_eq!(std::fs::read(kept.unwrap().path()).unwrap(), garbage);
}

#[test]
fn a_damaged_small_file_does_not_reset_the_core() {
    let phone = Phone::new();
    let app = phone.start();
    app.set("downloads.maxSimultaneous", 7.into());
    app.set("general.showCaptureDialog", true.into());
    app.set("mobile.network.policy", "wifiOnly".into());
    let mine = |app: &App| {
        let v: serde_json::Value = serde_json::from_str(&app.prism.settings().json).unwrap();
        (
            v["downloads"]["maxSimultaneous"].clone(),
            v["general"]["showCaptureDialog"].clone(),
            v["mobile"]["network"]["policy"].clone(),
        )
    };
    let before = mine(&app);
    assert_eq!(before, (7.into(), true.into(), "wifiOnly".into()));
    app.end();
    // One value from a newer version.
    let file = phone.path("data/mobile.json");
    let text = std::fs::read_to_string(&file).unwrap();
    let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
    v["battery"]["saver"] = "newMode".into();
    std::fs::write(&file, v.to_string()).unwrap();
    let app = phone.start();
    assert_eq!(mine(&app), before);
    app.end();
    // All of it.
    std::fs::write(&file, "{").unwrap();
    let app = phone.start();
    let (at_once, ask, _) = mine(&app);
    assert_eq!((at_once, ask), (7.into(), true.into()));
    app.end();
}

#[test]
fn a_wrong_value_is_told_from_a_failure() {
    let phone = Phone::new();
    let app = phone.start();
    for (path, value) in [
        ("downloads.maxSimultaneous", "\"many\""),
        ("mobile.network.policy", "\"never\""),
        ("mobile.haptics", "{"),
    ] {
        let e = app
            .prism
            .set_setting(path.into(), value.into())
            .unwrap_err();
        assert_eq!(key(&e), "This value can't be used here.", "{path}");
    }
    // The file can't be written.
    let file = phone.path("data/mobile.json");
    let _ = std::fs::remove_file(&file);
    std::fs::create_dir_all(file.join("x")).unwrap();
    let e = app
        .prism
        .set_setting("mobile.haptics".into(), "false".into())
        .unwrap_err();
    assert_ne!(key(&e), "This value can't be used here.");
    app.end();
}

// ----- mobile data ------------------------------------------------------------------------------

#[test]
fn the_mobile_data_question_is_about_everything_that_waits() {
    let phone = Phone::new();
    let app = phone.start_silent();
    app.prism.set_connection(MOBILE);
    app.prism.set_power(CHARGING);
    app.set("mobile.network.policy", "ask".into());
    let url = |n: &str| {
        phone
            .server
            .url(&format!("/file/{n}.bin?size=900M&throttle=100K"))
    };
    let share = |n: &str| {
        let s = phone.block(app.prism.clone().share(url(n), None)).unwrap();
        let ShareState::Started { items } = s.state else {
            panic!("{s:?}");
        };
        items[0].id.clone()
    };
    let asked = || {
        app.events(|e| match e {
            Event::MobileDataQuestion { ids, size } => Some((ids.clone(), *size)),
            _ => None,
        })
    };
    let open = || app.prism.snapshot().mobile_data_question;
    let a = share("a");
    until("the first question", || asked().len() == 1);
    let b = share("b");
    until("the second question", || asked().len() == 2);
    let both = (vec![a.clone(), b.clone()], Some(2 * (900 << 20)));
    assert_eq!(asked()[1], both, "about both");
    let q = open().unwrap();
    assert_eq!((q.ids, q.size), both);
    // "Wait for Wi-Fi": over, which every place that shows it hears, and only a new download asks
    // again.
    app.prism.answer_mobile_data(both.0.clone(), false);
    assert_eq!(open(), None);
    assert_eq!(asked()[2..], [(vec![], None)]);
    let c = share("c");
    until("the third question", || asked().len() == 4);
    assert_eq!(open().unwrap().ids, std::slice::from_ref(&c));
    app.prism.answer_mobile_data(vec![c.clone()], true);
    until("it runs", || app.item(&c).status == Status::Downloading);
    assert_eq!(open(), None);
    assert_eq!(app.item(&a).status, Status::Queued);
    app.end();

    // The app closed and opened again: "Wait for Wi-Fi" still holds, and nobody is asked twice.
    let app = phone.start_silent();
    app.prism.set_connection(MOBILE);
    app.prism.set_power(CHARGING);
    until("they wait", || app.item(&b).hold == Some(Hold::Wifi));
    let asked = app.events(|e| match e {
        Event::MobileDataQuestion { ids, .. } => Some(ids.clone()),
        _ => None,
    });
    assert_eq!(asked, [] as [Vec<String>; 0]);
    assert_eq!(app.prism.snapshot().mobile_data_question, None);
    // They run on Wi-Fi. Until now that was the answer's end, and leaving the house asked about the
    // same downloads again, every time. The answer lasts as long as they do.
    app.prism.set_connection(WIFI);
    until("it runs", || app.item(&a).status == Status::Downloading);
    app.prism.set_connection(MOBILE);
    until("it waits again", || app.item(&a).hold == Some(Hold::Wifi));
    std::thread::sleep(Duration::from_millis(700));
    let open = || app.prism.snapshot().mobile_data_question;
    assert_eq!(open(), None);
    // "Resume" of one of them is another word about it: it has to do something.
    app.prism.start_items(vec![a.clone()]);
    assert_eq!(open().unwrap().ids, std::slice::from_ref(&a));
    // Another tap while the question is open brings it once more.
    let told = || {
        app.events(|e| match e {
            Event::MobileDataQuestion { ids, .. } => Some(ids.clone()),
            _ => None,
        })
    };
    let before = told().len();
    app.prism.start_items(vec![a.clone()]);
    assert_eq!(told()[before..], [[a.clone()]]);
    app.end();
}

/// Everything about mobile data in one app: a phone that is on it and asks about big files.
struct OnMobile<'a> {
    phone: &'a Phone,
    app: App,
}

impl<'a> OnMobile<'a> {
    fn new(phone: &'a Phone) -> Self {
        let app = phone.start_silent();
        app.prism.set_connection(MOBILE);
        app.prism.set_power(CHARGING);
        app.set("mobile.network.policy", "ask".into());
        app.set("downloads.maxSimultaneous", 20.into());
        Self { phone, app }
    }

    fn url(&self, name: &str, size: &str) -> String {
        let path = format!("/file/{name}.bin?size={size}&throttle=100K");
        self.phone.server.url(&path)
    }

    /// Without any panel; the id it gets.
    fn share(&self, name: &str, size: &str) -> String {
        let shared = self.app.prism.clone().share(self.url(name, size), None);
        let ShareState::Started { items } = self.phone.block(shared).unwrap().state else {
            panic!("{name} has not started");
        };
        items[0].id.clone()
    }

    /// Every question the app was told, an empty one when it was over.
    fn told(&self) -> Vec<Vec<String>> {
        self.app.events(|e| match e {
            Event::MobileDataQuestion { ids, .. } => Some(ids.clone()),
            _ => None,
        })
    }

    fn open(&self) -> Option<MobileDataQuestion> {
        self.app.prism.snapshot().mobile_data_question
    }

    fn asks(&self, ids: &[&String]) -> bool {
        let mut open = self.open().map(|q| q.ids).unwrap_or_default();
        open.sort();
        let mut ids: Vec<_> = ids.iter().map(|i| i.to_string()).collect();
        ids.sort();
        open == ids
    }

    fn runs(&self, id: &str) -> bool {
        let i = self.app.item(id);
        i.hold.is_none() && matches!(i.status, Status::Downloading | Status::Completed)
    }

    fn waits(&self, id: &str) -> bool {
        self.app.item(id).hold == Some(Hold::Wifi)
    }

    fn need(&self, size: Option<u64>) -> MobileDataNeed {
        self.app.prism.mobile_data_for(size, false)
    }
}

const MB: u64 = 1 << 20;

/// The panel said "over mobile data" before the tap: nobody asks a second time, whatever way it was
/// added.
#[test]
fn a_yes_in_the_panel_is_the_only_one() {
    let phone = Phone::new();
    let on = OnMobile::new(&phone);
    on.app.torrents_offline();
    let prism = &on.app.prism;
    assert_eq!(on.need(Some(900 * MB)), MobileDataNeed::OverMobile);

    // "Download file", three times: first with a tap that says nothing about mobile data.
    let one = |name: &str, over_mobile, wifi_only| {
        let capture = prism.capture_open(on.url(name, "900M"), None).unwrap();
        until("the size is known", || {
            let sized = |e: &Event| match e {
                Event::CaptureUpdated { capture: c } => {
                    (c.id == capture.id && c.size.is_some()).then_some(())
                }
                _ => None,
            };
            !on.app.events(sized).is_empty()
        });
        let answer = CaptureAnswer {
            start: Start::Now,
            over_mobile,
            wifi_only,
            ..answer(&capture.id)
        };
        phone
            .block(prism.clone().capture_confirm(answer))
            .unwrap()
            .id
    };
    let silent = one("silent", false, None);
    until("nobody was asked", || on.asks(&[&silent]));
    let home = one("home", true, Some(true));
    prism.answer_mobile_data(vec![silent.clone()], false);
    let told = on.told().len();
    let next = || on.need(Some(900 * MB));
    assert_eq!(
        next(),
        MobileDataNeed::OverMobile,
        "only on Wi-Fi is no yes"
    );
    let file = one("file", true, None);
    until("the file waits", || on.runs(&file));
    // It is said for what comes after it too, also where there is no panel.
    assert_eq!(next(), MobileDataNeed::Nothing);
    let shared = on.share("shared", "900M");
    until("a shared one waits", || on.runs(&shared));

    let links: Vec<String> = ["b1", "b2"].map(|n| on.url(n, "2G")).to_vec();
    let batch = prism.batch_open(links.clone(), None, false, None);
    let add = (prism.clone()).batch_confirm(batch.id, links, None, Start::Now, None, None, true);
    for i in phone.block(add).unwrap() {
        until("a link waits", || on.runs(&i.id));
    }

    let video = VideoAnswer {
        quality: Some(video_quality(3 << 30)),
        over_mobile: true,
        ..video_answer("https://www.youtube.com/watch?v=aaaaaaaaaaa")
    };
    let video = phone
        .block(prism.clone().video_add(video))
        .unwrap()
        .remove(0);
    assert_eq!(on.app.item(&video.id).hold, None);

    // More than "Torrents only on Wi-Fi", which is on from the start.
    assert_eq!(
        prism.mobile_data_for(Some(5), true),
        MobileDataNeed::WaitsForWifi
    );
    let offer = phone
        .block(prism.clone().torrent_open(phone.torrent()))
        .unwrap();
    let add = (prism.clone()).torrent_add(offer.id, vec![0], None, Start::Now, None, true);
    let torrent = phone.block(add).unwrap().id;
    let blind = format!("magnet:?xt=urn:btih:{}&dn=b", "ab".repeat(20));
    let blind = prism.torrent_add_blind(blind, true).unwrap().id;
    for id in [torrent, blind] {
        until("a torrent waits", || {
            let i = on.app.item(&id);
            i.hold.is_none() && !i.wifi_by_settings && i.status != Status::Queued
        });
    }
    assert_eq!(on.told().len(), told, "asked again: {:?}", on.told());
    assert!(on.waits(&home) && on.waits(&silent));
    on.app.end();
}

/// Ten links shared one after another were ten questions.
#[test]
fn one_yes_holds_until_wifi_is_back() {
    let phone = Phone::new();
    let on = OnMobile::new(&phone);
    let prism = &on.app.prism;
    let a = on.share("a", "900M");
    until("the question", || on.asks(&[&a]));
    prism.answer_mobile_data(vec![a.clone()], true);
    until("a runs", || on.runs(&a));
    let told = on.told().len();
    for name in ["b", "c"] {
        let id = on.share(name, "900M");
        until("the next one waits", || on.runs(&id));
    }
    assert_eq!(on.need(Some(900 * MB)), MobileDataNeed::Nothing);
    assert_eq!(on.need(None), MobileDataNeed::Nothing);
    assert_eq!(on.told().len(), told, "{:?}", on.told());

    // Not for one far bigger that no panel announced. A panel says it too.
    assert_eq!(on.need(Some(1025 * MB)), MobileDataNeed::OverMobile);
    let film = on.share("film", "1025M");
    until("nobody was asked about the film", || on.asks(&[&film]));
    prism.answer_mobile_data(vec![film.clone()], false);

    // A short loss of the connection isn't Wi-Fi.
    let nowhere = Connection {
        online: false,
        metered: false,
        ..MOBILE
    };
    prism.set_connection(nowhere);
    prism.set_connection(MOBILE);
    assert_eq!(on.need(Some(900 * MB)), MobileDataNeed::Nothing);
    // Abroad it is another yes.
    on.app.set("mobile.network.roaming", true.into());
    prism.set_connection(ABROAD);
    assert_eq!(on.need(Some(900 * MB)), MobileDataNeed::OverMobile);
    prism.set_connection(MOBILE);
    assert_eq!(on.need(Some(900 * MB)), MobileDataNeed::Nothing);

    prism.set_connection(WIFI);
    assert_eq!(on.need(Some(9000 * MB)), MobileDataNeed::Nothing);
    // Said on Wi-Fi it would be about nothing.
    prism.answer_mobile_data(vec![a.clone()], true);
    prism.set_connection(MOBILE);
    assert_eq!(on.need(Some(900 * MB)), MobileDataNeed::OverMobile);
    let d = on.share("d", "900M");
    until("the yes was over", || on.asks(&[&d]));
    until("its own yes lasts until it is finished", || on.runs(&a));
    on.app.end();
}

/// The yes of one row, and of a panel about something else, isn't one to the others that are being
/// asked about.
#[test]
fn a_yes_to_one_leaves_the_others_asked_about() {
    let phone = Phone::new();
    let on = OnMobile::new(&phone);
    let prism = &on.app.prism;
    let (a, b, c) = (
        on.share("a", "900M"),
        on.share("b", "900M"),
        on.share("c", "900M"),
    );
    until("one question about them", || on.asks(&[&a, &b, &c]));
    prism.answer_mobile_data(vec![a.clone()], true);
    until("a runs", || on.runs(&a));
    // The app hears that it is only about two now.
    assert_eq!(on.told().last().map(Vec::len), Some(2));
    assert_eq!(on.open().unwrap().size, Some(1800 * MB));
    assert_eq!(on.need(Some(900 * MB)), MobileDataNeed::OverMobile);

    let links = vec![on.url("d", "900M")];
    let batch = prism.batch_open(links.clone(), None, false, None);
    let add = (prism.clone()).batch_confirm(batch.id, links, None, Start::Now, None, None, true);
    let d = phone.block(add).unwrap()[0].id.clone();
    until("d runs", || on.runs(&d));
    let e = on.share("e", "900M");
    until("a panel's yes is for the next ones too", || on.runs(&e));
    std::thread::sleep(Duration::from_millis(500));
    assert!(on.asks(&[&b, &c]) && on.waits(&b) && on.waits(&c));

    // Deleted or paused, a download is asked about no more.
    phone
        .block(prism.clone().delete_items(vec![b], true, true))
        .unwrap();
    until("the app isn't told", || {
        on.told().last() == Some(&vec![c.clone()])
    });
    prism.pause_items(vec![c.clone()]);
    until("the question isn't over", || {
        on.told().last() == Some(&vec![])
    });
    assert_eq!(on.open(), None);
    on.app.end();
}

/// "Wait for Wi-Fi" is the last word about a download, whatever is allowed after it.
#[test]
fn a_no_outlasts_every_other_yes() {
    let phone = Phone::new();
    let on = OnMobile::new(&phone);
    let prism = &on.app.prism;
    let a = on.share("a", "900M");
    until("the question", || on.asks(&[&a]));
    prism.answer_mobile_data(vec![a.clone()], false);
    let b = on.share("b", "900M");
    until("the other question", || on.asks(&[&b]));
    prism.answer_mobile_data(vec![b.clone()], true);
    until("b runs", || on.runs(&b));
    let still = |why: &str| {
        std::thread::sleep(Duration::from_millis(500));
        assert!(on.waits(&a) && on.open().is_none(), "{why}");
    };
    still("a yes for whatever comes");
    // Small enough to go without a question, and everything allowed.
    on.app.set("mobile.network.askAboveMb", 5000.into());
    still("a higher limit");
    on.app.set("mobile.network.policy", "always".into());
    still("mobile data for everything");
    on.app.set("mobile.network.policy", "ask".into());
    // "Resume all" isn't a word about this one.
    prism.pause_all();
    until("all is paused", || on.app.item(&a).status == Status::Paused);
    prism.resume_all();
    until("a waits again", || on.waits(&a));
    still("resume all");
    prism.start_items(vec![a.clone()]);
    until("its own Resume does nothing", || on.runs(&a));
    // And back again: the last word counts.
    prism.answer_mobile_data(vec![a.clone()], false);
    until("it goes on over mobile data", || on.waits(&a));
    still("a no after a yes");
    on.app.end();
}

/// Out of the house with a nearly finished file: what matters is the rest.
#[test]
fn only_what_is_left_counts() {
    let phone = Phone::new();
    let on = OnMobile::new(&phone);
    let prism = &on.app.prism;
    prism.set_connection(WIFI);
    on.app.set("mobile.network.askAboveMb", 10.into());
    on.app.set("downloads.defaultConnections", 1.into());
    let start = |path: &str| {
        let url = phone.server.url(path);
        let id = on.app.add_later(&phone, &url, None);
        prism.start_items(vec![id.clone()]);
        id
    };
    let nearly = start("/file/nearly.bin?size=20M&throttle=2M");
    let rest = |id: &str| {
        let item = on.app.item(id);
        item.size.unwrap_or(u64::MAX) - item.downloaded
    };
    // One whose server can't go on in the middle brings all of it again.
    let whole = start("/file/whole.bin?size=20M&throttle=2M&ranges=0");
    let got = |id: &str| {
        let live = prism.snapshot().progress;
        live.iter().find(|p| p.id == id).map_or(0, |p| p.downloaded)
    };
    until("most of them is here", || {
        got(&nearly) > 12 * MB && got(&whole) > 11 * MB
    });
    prism.set_connection(MOBILE);
    until("nobody was asked about the whole one", || {
        on.asks(&[&whole])
    });
    assert_eq!(on.open().unwrap().size, Some(20 * MB));
    until("the rest is asked about", || on.runs(&nearly));
    assert!(on.told().iter().flatten().all(|id| *id != nearly));
    assert!(rest(&nearly) <= 10 * MB);
    on.app.end();
}

/// Every video was asked about, also one of 5 MB: the size its page guessed wasn't read.
#[test]
fn a_videos_guessed_size_is_its_size() {
    let phone = Phone::new();
    let on = OnMobile::new(&phone);
    let add = |n: u32, size: u64| {
        let answer = VideoAnswer {
            quality: Some(video_quality(size)),
            ..video_answer(&format!("https://www.youtube.com/watch?v=aaaaaaaaaa{n}"))
        };
        let added = phone.block(on.app.prism.clone().video_add(answer));
        added.unwrap()[0].id.clone()
    };
    let small = add(1, 5 * MB);
    until("5 MB wait", || on.app.item(&small).hold.is_none());
    let (big, bigger) = (add(2, 300 * MB), add(3, 400 * MB));
    until("they are asked about", || on.asks(&[&big, &bigger]));
    assert_eq!(on.open().unwrap().size, Some(700 * MB));
    assert!(on.told().iter().flatten().all(|id| *id != small));
    on.app.end();
}

/// Photos of a post and links of a list come without a size. Their servers know it.
#[test]
fn servers_are_asked_for_a_size_before_the_user() {
    let phone = Phone::new();
    let on = OnMobile::new(&phone);
    let url = |path: &str| phone.server.url(path);
    let mut links: Vec<String> = (0..6)
        .map(|n| url(&format!("/file/{n}.bin?size=30K")))
        .collect();
    links.push(url("/file/silent.bin?size=30K&chunked=1"));
    links.push(url("/file/big.bin?size=300M&throttle=100K"));
    let prism = &on.app.prism;
    let batch = prism.batch_open(links.clone(), None, false, None);
    let add = (prism.clone()).batch_confirm(batch.id, links, None, Start::Now, None, None, false);
    let ids: Vec<String> = phone
        .block(add)
        .unwrap()
        .into_iter()
        .map(|i| i.id)
        .collect();
    until("the small ones are here", || {
        let done = |id: &String| on.app.item(id).status == Status::Completed;
        ids[..6].iter().all(done)
    });
    let (silent, big) = (&ids[6], &ids[7]);
    until("a question about the others", || on.asks(&[silent, big]));
    assert_eq!(on.open().unwrap().size, None);
    let asked: Vec<_> = on.told().into_iter().flatten().collect();
    assert!(
        asked.iter().all(|id| id == silent || id == big),
        "{asked:?}"
    );
    assert_eq!(on.app.item(big).size, Some(300 * MB));
    // Once: the server isn't asked over and over.
    let before = phone.asked_for("silent.bin");
    prism.answer_mobile_data(vec![big.clone()], true);
    std::thread::sleep(Duration::from_millis(700));
    assert_eq!(phone.asked_for("silent.bin"), before);
    assert!(on.asks(&[silent]));
    on.app.end();
}

/// The panel's line and its button follow the same rules the core goes by.
#[test]
fn a_panel_knows_before_the_tap() {
    use MobileDataNeed::*;
    let phone = Phone::new();
    let app = phone.start_silent();
    let (file, torrent) = (
        |size| app.prism.mobile_data_for(size, false),
        |size| app.prism.mobile_data_for(size, true),
    );
    let big = Some(101 * MB);
    assert_eq!(file(big), Nothing, "nobody knows the connection yet");
    app.prism.set_connection(WIFI);
    assert_eq!(
        (file(big), file(None), torrent(None)),
        (Nothing, Nothing, Nothing)
    );
    app.prism.set_connection(MOBILE);
    app.set("mobile.network.policy", "ask".into());
    assert_eq!(file(Some(100 * MB)), Nothing);
    assert_eq!((file(big), file(None)), (OverMobile, OverMobile));
    assert_eq!(torrent(Some(5)), WaitsForWifi);
    assert!(
        app.prism.mobile_data_possible(),
        "for this torrent all the same"
    );
    app.set("mobile.network.torrentsWifiOnly", false.into());
    assert_eq!((torrent(Some(5)), torrent(None)), (Nothing, OverMobile));
    app.set("mobile.network.policy", "always".into());
    assert_eq!((file(None), torrent(None)), (Nothing, Nothing));
    app.set("mobile.network.policy", "wifiOnly".into());
    assert_eq!(
        (file(Some(1)), torrent(Some(1))),
        (WaitsForWifi, WaitsForWifi)
    );
    assert!(!app.prism.mobile_data_possible());
    app.set("mobile.network.policy", "ask".into());
    app.prism.set_connection(ABROAD);
    assert_eq!(file(Some(1)), WaitsForWifi);
    assert!(!app.prism.mobile_data_possible());
    app.set("mobile.network.roaming", true.into());
    assert_eq!((file(Some(1)), file(big)), (Nothing, OverMobile));
    app.end();
}

fn video_quality(size: u64) -> String {
    serde_json::json!({
        "id": "v720p", "kind": "video", "label": "720p", "subLabel": "", "height": 720,
        "hdr": false, "container": "mp4", "formatId": "22", "accelerable": true, "estSize": size,
    })
    .to_string()
}

fn video_answer(page: &str) -> VideoAnswer {
    VideoAnswer {
        page_url: page.into(),
        title: Some("Film".into()),
        thumbnail: None,
        duration: None,
        quality: None,
        height: None,
        audio: false,
        audio_format: None,
        container: None,
        embed_subtitles: None,
        write_subtitles: None,
        auto_subtitles: None,
        subtitle_langs: Vec::new(),
        part_start: None,
        part_end: None,
        file_name: None,
        save_dir: None,
        conflict: None,
        playlist: Vec::new(),
        one_at_a_time: false,
        playlist_folder: None,
        start: Start::Now,
        wifi_only: None,
        session: None,
        sponsorblock: None,
        replaces: None,
        over_mobile: false,
    }
}

/// Abroad a yes wouldn't start anything, so the open question goes away; at home it is back.
#[test]
fn the_question_goes_away_where_roaming_begins() {
    let phone = Phone::new();
    let app = phone.start_silent();
    app.prism.set_connection(MOBILE);
    app.prism.set_power(CHARGING);
    app.set("mobile.network.policy", "ask".into());
    let url = phone.server.url("/file/a.bin?size=900M&throttle=100K");
    let shared = phone.block(app.prism.clone().share(url, None)).unwrap();
    let ShareState::Started { items } = shared.state else {
        panic!("{shared:?}");
    };
    let id = items[0].id.clone();
    let last = || {
        let all = app.events(|e| match e {
            Event::MobileDataQuestion { ids, size } => Some((ids.clone(), *size)),
            _ => None,
        });
        (all.len(), all.last().cloned())
    };
    let ours = Some((vec![id.clone()], Some(900 << 20)));
    until("the question", || last() == (1, ours.clone()));
    app.prism.set_connection(ABROAD);
    assert_eq!(last(), (2, Some((vec![], None))));
    assert_eq!(app.prism.snapshot().mobile_data_question, None);
    assert_eq!(app.item(&id).hold, Some(Hold::Wifi));
    app.prism.set_connection(MOBILE);
    assert_eq!(last(), (3, ours));
    app.end();
}

/// "Only on Wi-Fi" is there from the first moment: not a byte goes over mobile data.
#[test]
fn downloads_added_for_wifi_never_touch_mobile_data() {
    let phone = Phone::new();
    let app = phone.start_silent();
    app.prism.set_connection(MOBILE);
    app.prism.set_power(CHARGING);
    app.set("mobile.network.policy", "always".into());
    app.torrents_offline();
    let urls: Vec<String> = (0..30)
        .map(|n| phone.server.url(&format!("/file/{n}.bin?size=200K")))
        .collect();
    let batch = app.prism.batch_open(urls.clone(), None, false, None);
    let add = (app.prism.clone()).batch_confirm(
        batch.id,
        urls,
        None,
        Start::Now,
        Some(true),
        None,
        false,
    );
    assert_eq!(phone.block(add).unwrap().len(), 30);
    let offer = phone
        .block(app.prism.clone().torrent_open(phone.torrent()))
        .unwrap();
    let add =
        (app.prism.clone()).torrent_add(offer.id, vec![0], None, Start::Now, Some(true), false);
    phone.block(add).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    for i in app.items() {
        assert_eq!((i.status, i.hold), (Status::Queued, Some(Hold::Wifi)));
    }
    assert_eq!(phone.asked_for("/file/"), 0);
    let ran = app.events(|e| match e {
        Event::ItemsChanged { items } => {
            let waits = |s| matches!(s, Status::Idle | Status::Queued);
            let ran = items.iter().find(|i| !waits(i.status));
            ran.map(|i| (i.file_name.clone(), i.status))
        }
        _ => None,
    });
    assert_eq!(ran, []);
    app.prism.set_connection(WIFI);
    until("all files on Wi-Fi", || {
        let done = |i: &Item| i.status == Status::Completed;
        app.items().iter().filter(|i| done(i)).count() == 30
    });
    app.end();
}

/// A model has its own panel, with the same choice as the others.
#[test]
fn a_model_can_wait_for_wifi() {
    let phone = Phone::new();
    let app = phone.start_silent();
    app.prism.set_connection(MOBILE);
    app.prism.set_power(CHARGING);
    app.set("mobile.network.policy", "always".into());
    app.set("huggingFace.endpoint", phone.server.url("").into());
    let download = |name: &str, over_mobile, wifi_only| {
        let model = Model {
            id: format!("somebody/{name}"),
            dataset: false,
            revision: "main".into(),
            gated: false,
            downloads: None,
            likes: None,
            task: None,
            page_url: String::new(),
            folder: phone.dir.path().join(name).to_string_lossy().into_owned(),
            free_space: None,
            files: vec![ModelFile {
                path: format!("{name}.gguf"),
                size: 5 << 20,
                sha256: None,
                suggested: true,
                on_disk: false,
                listed: false,
            }],
            variants: Vec::new(),
            variant: None,
            extras: Vec::new(),
        };
        let add = (app.prism.clone()).model_download(
            model,
            vec![format!("{name}.gguf")],
            over_mobile,
            wifi_only,
        );
        assert_eq!(phone.block(add).unwrap(), 1);
        let named = |i: &Item| i.file_name == format!("{name}.gguf");
        app.items().into_iter().find(named).unwrap()
    };
    let waits = download("waits", false, Some(true));
    assert!(waits.wifi_only);
    // "Only on Wi-Fi" is the stronger word when an app says both.
    let both = download("both", true, Some(true));
    std::thread::sleep(Duration::from_millis(500));
    for id in [&waits.id, &both.id] {
        let i = app.item(id);
        assert_eq!((i.status, i.hold), (Status::Queued, Some(Hold::Wifi)));
    }
    assert_eq!(phone.asked_for(".gguf"), 0);
    let goes = download("goes", false, None);
    assert!(!goes.wifi_only);
    until("it is asked for", || phone.asked_for("goes.gguf") > 0);
    app.end();
}

/// "Yes" was said at home. Abroad the same megabytes cost many times more.
#[test]
fn a_download_allowed_once_still_waits_in_roaming() {
    let phone = Phone::new();
    let app = phone.start_silent();
    app.prism.set_connection(MOBILE);
    app.prism.set_power(CHARGING);
    app.set("mobile.network.policy", "ask".into());
    let start = |file: &str| {
        let id = app.add_later(&phone, &phone.server.url(file), None);
        app.prism.start_items(vec![id.clone()]);
        id
    };
    let big = start("/file/big.bin?size=900M&throttle=100K");
    until("the question", || {
        app.prism.snapshot().mobile_data_question.is_some()
    });
    app.prism.answer_mobile_data(vec![big.clone()], true);
    let runs = || app.item(&big).status == Status::Downloading;
    until("it runs", runs);
    let waits = |id: &str| {
        let i = app.item(id);
        (i.status, i.hold) == (Status::Queued, Some(Hold::Wifi))
    };

    app.prism.set_connection(ABROAD);
    until("it waits abroad", || waits(&big));
    // Neither a small file, which needs no question at home. Only its size is asked for.
    let url = phone.server.url("/file/small.bin?size=1K");
    let shared = phone.block(app.prism.clone().share(url, None)).unwrap();
    let ShareState::Started { items } = shared.state else {
        panic!("{shared:?}");
    };
    let small = items[0].id.clone();
    until("the small one waits too", || waits(&small));
    phone.server.reset_stats();
    // Nor another yes.
    app.prism.answer_mobile_data(vec![big.clone()], true);
    std::thread::sleep(Duration::from_millis(1500));
    assert!(waits(&big) && waits(&small));
    assert_eq!(phone.asked_for("big.bin") + phone.asked_for("small.bin"), 0);
    assert_eq!(app.prism.snapshot().mobile_data_question, None);

    app.prism.set_connection(MOBILE);
    until("at home it goes on", runs);
    until("the small one", || {
        app.item(&small).status == Status::Completed
    });
    // "Only on Wi-Fi" takes the permission back as well.
    app.set("mobile.network.policy", "wifiOnly".into());
    until("it waits for Wi-Fi", || waits(&big));
    app.prism.set_connection(WIFI);
    until("Wi-Fi lets it go", runs);
    // The user may want it abroad.
    app.set("mobile.network.policy", "always".into());
    app.set("mobile.network.roaming", true.into());
    app.prism.set_connection(ABROAD);
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(app.item(&big).hold, None);
    app.end();
}

/// Whatever else is allowed, but not when the user says so of one of them.
#[test]
fn torrents_kept_to_wifi_wait_until_the_user_lets_one_go() {
    let phone = Phone::new();
    let app = phone.start_silent();
    app.prism.set_connection(MOBILE);
    app.prism.set_power(CHARGING);
    app.set("mobile.network.policy", "always".into());
    app.set("mobile.network.askAboveMb", 0.into());
    app.set("mobile.network.torrentsWifiOnly", true.into());
    app.torrents_offline();
    let offer = phone
        .block(app.prism.clone().torrent_open(phone.torrent()))
        .unwrap();
    let id = phone
        .block(
            app.prism
                .clone()
                .torrent_add(offer.id, vec![0], None, Start::Now, None, false),
        )
        .unwrap()
        .id;
    let waits = || app.item(&id).hold == Some(Hold::Wifi);
    until("the torrent waits", waits);
    let file = app.finished(
        &phone,
        &phone.server.url("/file/a.bin?size=1K"),
        &phone.path("Prism"),
    );
    assert_eq!(file.status, Status::Completed, "a file doesn't");
    assert!(waits());
    // It is asked about only when torrents may use mobile data at all.
    app.set("mobile.network.policy", "ask".into());
    let open = || app.prism.snapshot().mobile_data_question.map(|q| q.ids);
    assert_eq!(open(), None);
    app.set("mobile.network.torrentsWifiOnly", false.into());
    assert_eq!(open(), Some(vec![id.clone()]));
    app.set("mobile.network.torrentsWifiOnly", true.into());
    assert_eq!(open(), None);
    assert!(waits() && app.item(&id).wifi_by_settings);
    app.prism.answer_mobile_data(vec![id.clone()], true);
    let goes = |app: &App| {
        let i = app.item(&id);
        i.hold.is_none() && !i.wifi_by_settings && i.status != Status::Queued
    };
    until("the user's yes does nothing", || goes(&app));
    // Neither a pause nor a new start of the app asks again.
    app.prism.pause_items(vec![id.clone()]);
    until("it is paused", || app.item(&id).status == Status::Paused);
    app.end();
    let app = phone.start_silent();
    app.prism.set_connection(MOBILE);
    app.prism.set_power(CHARGING);
    app.torrents_offline();
    app.prism.start_items(vec![id.clone()]);
    until("it waits again", || goes(&app));
    std::thread::sleep(Duration::from_millis(1000));
    assert!(goes(&app) && app.prism.snapshot().mobile_data_question.is_none());
    // Only Wi-Fi for everything is above it.
    app.set("mobile.network.policy", "wifiOnly".into());
    until("nothing may use mobile data", || {
        app.item(&id).hold == Some(Hold::Wifi)
    });
    assert!(app.item(&id).wifi_by_settings);
    app.end();
}

#[test]
fn nothing_uses_mobile_data_before_the_system_says_what_it_is() {
    let phone = Phone::new();
    let app = phone.start_silent();
    app.prism.set_connection(MOBILE);
    app.prism.set_power(CHARGING);
    app.set("mobile.network.policy", "wifiOnly".into());
    let url = phone.server.url("/file/quiet.bin?size=900M");
    let id = app.add_later(&phone, &url, None);
    app.prism.start_items(vec![id.clone()]);
    until("it waits", || app.item(&id).hold == Some(Hold::Wifi));
    app.end();
    phone.server.reset_stats();

    let app = phone.start_silent();
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(phone.asked_for("quiet.bin"), 0);
    assert_eq!(app.item(&id).hold, Some(Hold::Wifi));
    app.prism.set_connection(WIFI);
    until("Wi-Fi lets it go", || phone.asked_for("quiet.bin") > 0);
    app.end();
}

/// An archive that came by another way (moved here, taken out of another one) has no row in the
/// list that would say how it went.
#[test]
fn an_archive_outside_the_list_is_extracted() {
    let phone = Phone::new();
    let app = phone.start();
    let home = phone.path("Prism");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("notes.txt"), "hello").unwrap();
    let extract = |path: &Path| {
        let path = path.to_string_lossy().into_owned();
        phone.block(app.prism.clone().extract_archive_file(path, None, false))
    };
    let jobs = app
        .prism
        .zip(vec![home.join("notes.txt").to_string_lossy().into_owned()])
        .unwrap();
    let done = || {
        let jobs_now = app.prism.snapshot().media_jobs;
        jobs_now
            .into_iter()
            .find(|j| j.id == jobs[0].id && j.output.is_some())
    };
    until("the archive", || {
        done().is_some_and(|j| j.state == MediaJobState::Done)
    });
    let zip = PathBuf::from(done().unwrap().output.unwrap());
    let inside = |path: &Path, password: Option<&str>, most| {
        let (path, password) = (
            path.to_string_lossy().into_owned(),
            password.map(Into::into),
        );
        phone.block((app.prism.clone()).archive_contents(path, password, most))
    };
    let listed = inside(&zip, None, 100).unwrap();
    assert_eq!((listed.count, listed.size), (1, 5));
    assert_eq!(listed.files[0].path, "notes.txt");
    assert!(inside(&zip, None, 0).unwrap().files.is_empty());
    // The names of this one are encrypted too.
    let fixtures = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../prism-core/tests/fixtures/rar"
    );
    let hidden = home.join("hidden.rar");
    std::fs::copy(Path::new(fixtures).join("hidden.rar"), &hidden).unwrap();
    if cfg!(feature = "rar") {
        for wrong in [None, Some("nope")] {
            let e = inside(&hidden, wrong, 100).unwrap_err();
            assert_eq!(key(&e), "The archive needs a password.");
            assert!(
                matches!(
                    e,
                    PrismError::Failed {
                        fix: Fix::ArchivePassword,
                        ..
                    }
                ),
                "{e:?}"
            );
        }
        let listed = inside(&hidden, Some("prism"), 100).unwrap();
        assert!(
            listed
                .files
                .iter()
                .any(|f| f.path == "a.txt" && f.encrypted)
        );
    } else {
        let refused = "Prism can't unpack RAR files in this version.";
        assert_eq!(key(&inside(&hidden, None, 100).unwrap_err()), refused);
        assert_eq!(key(&extract(&hidden).unwrap_err()), refused);
        assert!(hidden.is_file());
    }
    let folder = extract(&zip).unwrap();
    let text = std::fs::read_to_string(Path::new(&folder).join("notes.txt")).unwrap();
    assert_eq!(text, "hello");
    assert!(app.items().is_empty());

    // Why not, in words.
    let gone = extract(&home.join("gone.zip")).unwrap_err();
    assert_eq!(key(&gone), "The file is gone.");
    let gone = inside(&home.join("gone.zip"), None, 1).unwrap_err();
    assert_eq!(key(&gone), "The file is gone.");
    std::fs::write(home.join("broken.zip"), "not a zip").unwrap();
    let broken = extract(&home.join("broken.zip")).unwrap_err();
    assert!(key(&broken).contains("archive"), "{broken:?}");
    let elsewhere = phone.path("elsewhere.zip");
    std::fs::copy(&zip, &elsewhere).unwrap();
    let refused = extract(&elsewhere).unwrap_err();
    assert_eq!(key(&refused), "This file isn't in Prism's folders.");
    app.end();
}

/// What moves is told in one message: twice a second, in the background once, and only what is
/// new. Coming back brings everything once. What starts and stops is told at once.
#[test]
fn progress_is_told_rarely_and_without_repeating() {
    let phone = Phone::new();
    let app = phone.start();
    let url = |rest: &str| phone.server.url(&format!("/file/{rest}"));
    let moves = app.add_later(&phone, &url("moves.bin?size=50M&throttle=128K"), None);
    // Its server takes its time: nothing about it changes.
    let waits = app.add_later(&phone, &url("waits.bin?size=1M&ttfb_ms=60000"), None);
    app.prism.start_items(vec![moves.clone(), waits.clone()]);
    let got = |i: &Progress| i.id == moves && i.downloaded > 0;
    until("it moves", || {
        app.events(|e| {
            matches!(e, Event::Progress { items, .. } if items.iter().any(got)).then_some(())
        })
        .len()
            > 1
    });
    // Speeds are averages; the first seconds of the other one are over then, too.
    std::thread::sleep(Duration::from_secs(2));
    type Told = Vec<(Vec<String>, bool)>;
    let within = |secs: u64| -> (Told, usize) {
        app.log.0.lock().unwrap().clear();
        std::thread::sleep(Duration::from_secs(secs));
        let told = app.events(|e| match e {
            Event::Progress { items, activity } => {
                let ids = items.iter().map(|i| i.id.clone()).collect();
                Some((ids, activity.is_some()))
            }
            _ => None,
        });
        let alone = app.events(|e| matches!(e, Event::Activity { .. }).then_some(()));
        (told, alone.len())
    };
    let only_what_moves = |told: &Told| {
        for (ids, activity) in told {
            assert_eq!(ids, std::slice::from_ref(&moves));
            assert!(activity, "the summary comes along");
        }
    };
    let (told, alone) = within(4);
    assert!((4..=9).contains(&told.len()), "{told:?}");
    assert_eq!(alone, 0);
    only_what_moves(&told);

    phone.block(app.prism.clone().entered_background());
    std::thread::sleep(Duration::from_millis(200));
    let (told, alone) = within(4);
    assert!((2..=5).contains(&told.len()), "{told:?}");
    assert_eq!(alone, 0);
    only_what_moves(&told);

    app.log.0.lock().unwrap().clear();
    phone.block(app.prism.clone().entered_foreground());
    let back = Instant::now();
    let first = || {
        app.events(|e| match e {
            Event::Progress { items, activity } => Some((items.clone(), activity.clone())),
            _ => None,
        })
        .into_iter()
        .next()
    };
    until("news", || first().is_some());
    assert!(
        back.elapsed() < Duration::from_millis(400),
        "{:?}",
        back.elapsed()
    );
    let (items, activity) = first().unwrap();
    let mut ids: Vec<String> = items.into_iter().map(|i| i.id).collect();
    ids.sort();
    let mut all = vec![moves.clone(), waits.clone()];
    all.sort();
    assert_eq!(ids, all);
    assert_eq!(activity.unwrap().downloading, 2);

    // One of them stops: that is said without waiting for the next number. Then nothing moves.
    app.log.0.lock().unwrap().clear();
    app.prism.pause_items(vec![moves.clone()]);
    until("it stopped", || {
        !app.events(|e| match e {
            Event::Activity { activity } if activity.downloading == 1 => Some(()),
            _ => None,
        })
        .is_empty()
    });
    std::thread::sleep(Duration::from_secs(1));
    let (told, alone) = within(3);
    assert_eq!((told, alone), (Vec::new(), 0), "nothing moves");
    app.end();
}

/// Longer than a review, or a file on its way, could take.
fn a_while() {
    std::thread::sleep(Duration::from_millis(1500));
}

impl OnMobile<'_> {
    fn go(&self, connection: Connection) {
        self.app.prism.set_connection(connection);
    }

    /// Links pasted together, without a word about mobile data.
    fn list(&self, links: Vec<String>) -> Vec<String> {
        let prism = &self.app.prism;
        let batch = prism.batch_open(links.clone(), None, false, None);
        let add =
            (prism.clone()).batch_confirm(batch.id, links, None, Start::Now, None, None, false);
        let added = self.phone.block(add).unwrap();
        added.into_iter().map(|i| i.id).collect()
    }

    fn done(&self, ids: &[String]) -> bool {
        ids.iter()
            .all(|i| self.app.item(i).status == Status::Completed)
    }

    fn got(&self, id: &str) -> u64 {
        let live = self.app.prism.snapshot().progress;
        live.iter().find(|p| p.id == id).map_or(0, |p| p.downloaded)
    }
}

/// "Yes" to 5 GB at home isn't one in another country, where the same costs a fortune. Back at
/// home it still counts, and one said abroad counts there.
#[test]
fn a_yes_at_home_is_none_abroad() {
    let phone = Phone::new();
    let on = OnMobile::new(&phone);
    on.app.set("mobile.network.roaming", true.into());
    let big = on.share("big", "5G");
    let small = on.share("small", "50M");
    until("the question", || on.asks(&[&big]) && on.runs(&small));
    on.app.prism.answer_mobile_data(vec![big.clone()], true);
    until("it runs", || on.runs(&big));
    on.go(ABROAD);
    assert_eq!(on.need(Some(5000 * MB)), MobileDataNeed::OverMobile);
    until("asked again", || on.waits(&big) && on.asks(&[&big]));
    until("the small one goes on", || on.runs(&small));
    on.go(MOBILE);
    until("at home it goes on", || {
        on.runs(&big) && on.open().is_none()
    });
    on.go(ABROAD);
    until("asked again", || on.asks(&[&big]));
    on.app.prism.answer_mobile_data(vec![big.clone()], true);
    until("it runs abroad", || on.runs(&big));
    a_while();
    assert!(on.runs(&big) && on.open().is_none());
    on.app.end();
}

/// The question came abroad, and the yes in a tunnel, where the phone is in no network at all.
#[test]
fn a_yes_in_a_tunnel_is_one_for_where_the_phone_was() {
    let phone = Phone::new();
    let on = OnMobile::new(&phone);
    on.app.set("mobile.network.roaming", true.into());
    on.go(ABROAD);
    let a = on.share("a", "900M");
    until("the question", || on.asks(&[&a]));
    on.go(NOWHERE);
    on.app.prism.answer_mobile_data(vec![a.clone()], true);
    on.go(ABROAD);
    assert_eq!(on.need(Some(900 * MB)), MobileDataNeed::Nothing);
    until("it runs", || on.runs(&a));
    on.go(MOBILE);
    assert_eq!(on.need(Some(900 * MB)), MobileDataNeed::OverMobile);
    on.app.end();
}

/// An older yes lets through what is big, not a file of 3 GB that nobody knew the size of: its
/// server is asked first, and when it says it only as the download runs, that is stopped.
#[test]
fn an_older_yes_is_none_to_a_huge_file_of_unknown_size() {
    let phone = Phone::new();
    let on = OnMobile::new(&phone);
    let first = on.share("first", "150M");
    until("the question", || on.asks(&[&first]));
    on.app.prism.answer_mobile_data(vec![first.clone()], true);
    until("it runs", || on.runs(&first));
    assert_eq!(on.need(None), MobileDataNeed::Nothing);
    let tight_lipped = phone
        .server
        .url("/file/film.bin?size=3G&ttfb_ms=6800&throttle=100K");
    let nobody_knows = phone.server.url("/file/stream.bin?size=900K&chunked=1");
    let added = on.list(vec![
        on.url("one", "1200M"),
        on.url("two", "1200M"),
        on.url("three", "400M"),
        nobody_knows,
        tight_lipped,
    ]);
    let [one, two, three, nobody_knows, tight_lipped] = &added[..] else {
        panic!("{added:?}")
    };
    until("asked about the huge ones", || on.asks(&[one, two]));
    until("the others run", || {
        on.runs(three) && on.done(std::slice::from_ref(nobody_knows))
    });
    // It was let through without a size, and stops when that is known.
    until("and about the last one", || {
        on.asks(&[one, two, tight_lipped])
    });
    a_while();
    assert!(on.got(one) == 0 && on.got(tight_lipped) < 5 * MB);
    assert!([one, two, tight_lipped].iter().all(|i| on.waits(i)));
    // The user's own answer to these holds, however big they are.
    let all = [one, two, tight_lipped].map(|i| i.to_string());
    on.app.prism.answer_mobile_data(all.to_vec(), true);
    // (All of them have to fit on the disk together, so none is bigger than it needs to be.)
    let limit = Instant::now() + Duration::from_secs(40);
    while !all.iter().all(|i| on.runs(i)) {
        let now = all.each_ref().map(|i| on.app.item(i));
        assert!(Instant::now() < limit, "{now:?}");
        std::thread::sleep(Duration::from_millis(40));
    }
    std::thread::sleep(Duration::from_secs(8));
    assert!(all.iter().all(|i| on.runs(i)) && on.open().is_none());
    on.app.end();
}

/// Let through because only a little was left of it, then all of it again: that is more than the
/// limit, and nobody said yes to it.
#[test]
fn download_again_is_about_the_whole_file() {
    let phone = Phone::new();
    let on = OnMobile::new(&phone);
    let prism = &on.app.prism;
    on.go(WIFI);
    on.app.set("mobile.network.askAboveMb", 30.into());
    on.app.set("downloads.defaultConnections", 1.into());
    let url = phone.server.url("/file/n.bin?size=60M&throttle=4M");
    let id = on.app.add_later(&phone, &url, None);
    prism.start_items(vec![id.clone()]);
    until("half of it is here", || on.got(&id) > 33 * MB);
    on.go(MOBILE);
    until("the rest goes on", || on.runs(&id) && on.got(&id) > 36 * MB);
    assert_eq!(on.told().len(), 0);
    prism.pause_items(vec![id.clone()]);
    until("paused", || on.app.item(&id).status == Status::Paused);
    prism.download_again(id.clone()).unwrap();
    until("asked about all of it", || {
        on.open()
            .is_some_and(|q| q.ids == [id.clone()] && q.size == Some(60 * MB))
    });
    a_while();
    assert!(on.waits(&id) && on.got(&id) == 0);
    // The user's own yes is for this file, also from the start once more.
    prism.answer_mobile_data(vec![id.clone()], true);
    until("it runs", || on.runs(&id));
    prism.download_again(id.clone()).unwrap();
    until("it runs again", || on.runs(&id) && on.got(&id) > 0);
    assert_eq!(on.told().iter().filter(|q| !q.is_empty()).count(), 1);
    on.app.end();
}

/// The app takes this door when the browser has cookies for the site. The tap did nothing at all
/// after a "Wait for Wi-Fi".
#[test]
fn download_again_with_a_sign_in_asks_too() {
    let phone = Phone::new();
    let on = OnMobile::new(&phone);
    let prism = &on.app.prism;
    let (a, b) = (on.share("a", "900M"), on.share("b", "900M"));
    until("the question", || on.asks(&[&a, &b]));
    prism.answer_mobile_data(vec![a.clone(), b.clone()], false);
    until("no question", || on.open().is_none());
    let session = WebSession {
        cookies: Some("sid=1".into()),
        user_agent: None,
        referer: None,
        private: false,
    };
    prism.download_again_with(b.clone(), session).unwrap();
    until("asked", || on.asks(&[&b]));
    prism.download_again(a.clone()).unwrap();
    until("asked about both", || on.asks(&[&a, &b]));
    on.app.end();
}

/// Photos that wait for their turn as the phone leaves the house. All answer in time, only not
/// all at once.
#[test]
fn nobody_is_asked_about_tiny_files() {
    let phone = Phone::new();
    let on = OnMobile::new(&phone);
    on.go(WIFI);
    on.app.set("downloads.maxSimultaneous", 2.into());
    let mut links = vec![on.url("long", "20M"), on.url("longer", "20M")];
    let photo = |n: u32| format!("/file/p{n}.jpg?size=30K&ttfb_ms=800");
    links.extend((0..40).map(|n| phone.server.url(&photo(n))));
    let ids = on.list(links);
    until("two run", || on.runs(&ids[0]) && on.runs(&ids[1]));
    on.go(MOBILE);
    let begun = Instant::now();
    while begun.elapsed() < Duration::from_secs(12) {
        assert_eq!(on.open(), None, "after {:?}", begun.elapsed());
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(!ids.iter().any(|i| on.waits(i)));
    assert_eq!(on.told().len(), 0);
    on.app.end();
}

/// Some servers say nothing. The files of the others don't wait for them, nor count as big.
#[test]
fn a_silent_server_takes_the_time_of_nobody_else() {
    let phone = Phone::new();
    let on = OnMobile::new(&phone);
    let dead = |n: u32| {
        let path = format!("/file/dead{n}.bin?size=30K&ttfb_ms=60000");
        phone.server.url(&path)
    };
    let mut links: Vec<String> = (0..4).map(dead).collect();
    let small = |n: u32| phone.server.url(&format!("/file/s{n}.bin?size=30K"));
    links.extend((0..12).map(small));
    let ids = on.list(links);
    let (dead, small) = ids.split_at(4);
    until("asked about the silent ones", || on.open().is_some());
    let dead: Vec<&String> = dead.iter().collect();
    until("only about them", || on.asks(&dead));
    until("the small ones are here", || on.done(small));
    let told = on.told();
    assert!(told.iter().flatten().all(|i| dead.contains(&i)), "{told:?}");
    on.app.end();
}

/// The phone is in a tunnel as the server is asked: that was no answer, so it is asked again.
#[test]
fn a_tunnel_makes_no_file_big() {
    let phone = Phone::new();
    let on = OnMobile::new(&phone);
    let url = phone.server.url("/file/t.bin?size=30K&ttfb_ms=3000");
    let id = on.list(vec![url]).remove(0);
    until("the server is asked", || phone.asked_for("t.bin") > 0);
    on.go(NOWHERE);
    std::thread::sleep(Duration::from_secs(4));
    on.go(MOBILE);
    until("it is here", || on.done(std::slice::from_ref(&id)));
    assert_eq!(on.told().len(), 0);
    on.app.end();
}

/// Ten files of 90 MB are 900 MB, whatever each of them is. Asked once, about all of them.
#[test]
fn many_small_files_are_a_lot_together() {
    let phone = Phone::new();
    let on = OnMobile::new(&phone);
    on.go(WIFI);
    let ids: Vec<String> = (0..10).map(|n| on.share(&format!("m{n}"), "90M")).collect();
    until("they run", || ids.iter().all(|i| on.runs(i)));
    on.go(MOBILE);
    let all: Vec<&String> = ids.iter().collect();
    until("the question", || on.asks(&all));
    a_while();
    assert!(on.asks(&all) && ids.iter().all(|i| on.waits(i)));
    assert_eq!(on.told().len(), 1, "{:?}", on.told());
    // A small one that comes alone doesn't join them.
    let photo = on.share("photo", "2M");
    until("it runs", || on.runs(&photo));
    assert!(on.asks(&all));
    // Enough of them are gone: the rest is little again.
    let (gone, stay) = ids.split_at(9);
    let gone = on.app.prism.clone().delete_items(gone.to_vec(), true, true);
    phone.block(gone).unwrap();
    until("the last one goes", || {
        on.runs(&stay[0]) && on.open().is_none()
    });
    on.app.end();
}

/// As above, and their sizes come one by one from the servers.
#[test]
fn sizes_learnt_one_by_one_are_added_up() {
    let phone = Phone::new();
    let on = OnMobile::new(&phone);
    let link = |n: u32| {
        let path = format!("/file/m{n}.bin?size=30M&ttfb_ms={}&throttle=100K", n * 300);
        phone.server.url(&path)
    };
    let ids = on.list((0..10).map(link).collect());
    until("the question", || on.open().is_some());
    a_while();
    let (asked, run): (Vec<_>, Vec<_>) = ids.iter().partition(|i| on.waits(i));
    assert!(on.asks(&asked), "{:?} of {ids:?}", on.open());
    until("the first ones run", || run.iter().all(|i| on.runs(i)));
    assert!((1..=3).contains(&run.len()), "{} run", run.len());
    assert_eq!(on.told().len(), 1, "{:?}", on.told());
    // It isn't taken back by the next look at them.
    on.app.prism.set_power(Power {
        percent: 80,
        ..CHARGING
    });
    a_while();
    assert!(on.asks(&asked));
    on.app.end();
}

/// Phones end apps in the background all the time. A yes holds until the next Wi-Fi all the same.
#[test]
fn a_yes_outlives_the_app() {
    let phone = Phone::new();
    let on = OnMobile::new(&phone);
    on.app.set("mobile.network.roaming", true.into());
    let a = on.share("a", "150M");
    until("the question", || on.asks(&[&a]));
    on.app.prism.answer_mobile_data(vec![a.clone()], true);
    until("it runs", || on.runs(&a));
    let again = |on: OnMobile<'_>, connection| {
        let OnMobile { app, .. } = on;
        app.end();
        let app = phone.start_silent();
        app.prism.set_connection(connection);
        app.prism.set_power(CHARGING);
        app
    };
    let next = || Some(150 * MB);
    let app = again(on, MOBILE);
    let on = OnMobile { phone: &phone, app };
    assert_eq!(on.need(next()), MobileDataNeed::Nothing);
    let b = on.share("b", "150M");
    until("the next one runs", || on.runs(&b));
    on.go(ABROAD);
    assert_eq!(on.need(next()), MobileDataNeed::OverMobile);
    // The first thing the next run hears of is a Wi-Fi: over.
    let app = again(on, WIFI);
    let on = OnMobile { phone: &phone, app };
    on.go(MOBILE);
    assert_eq!(on.need(next()), MobileDataNeed::OverMobile);
    let app = again(on, MOBILE);
    let on = OnMobile { phone: &phone, app };
    assert_eq!(on.need(next()), MobileDataNeed::OverMobile);
    assert_eq!(on.told().len(), 0);
    on.app.end();
}

/// The very first start: a link shared before the system said what the phone is connected to.
#[test]
fn the_first_start_waits_for_the_connection_too() {
    let phone = Phone::new();
    let app = phone.start_silent();
    app.prism.set_power(CHARGING);
    let on = OnMobile { phone: &phone, app };
    let a = on.share("a", "900M");
    a_while();
    assert!(on.waits(&a) && on.got(&a) == 0);
    on.go(MOBILE);
    until("asked", || on.asks(&[&a]));
    on.go(WIFI);
    until("it runs", || on.runs(&a));
    on.app.end();
}
