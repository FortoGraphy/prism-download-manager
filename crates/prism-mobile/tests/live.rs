//! The whole core of the phone apps against the real internet. Run by hand:
//! `PRISM_TOOLS=<folder with yt-dlp and ffmpeg> cargo test -p prism-mobile --test live -- --ignored --nocapture --test-threads 1`

use prism_mobile::*;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Default)]
struct Log(Mutex<Vec<Event>>);

impl Listener for Log {
    fn on_event(&self, event: Event) {
        self.0.lock().unwrap().push(event);
    }
}

struct App {
    prism: Arc<Prism>,
    log: Arc<Log>,
    dir: tempfile::TempDir,
}

fn app() -> App {
    let dir = tempfile::tempdir().unwrap();
    let p = |n: &str| dir.path().join(n).to_string_lossy().into_owned();
    let log = Arc::new(Log::default());
    let tools = std::path::PathBuf::from(std::env::var("PRISM_TOOLS").expect("PRISM_TOOLS"));
    // On a computer Deno runs YouTube's scripts, from the core's own folder.
    let own = dir.path().join("data/tools");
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
        log.clone(),
    )
    .unwrap();
    prism.set_connection(Connection {
        online: true,
        metered: false,
        roaming: false,
        link: 0,
    });
    App { prism, log, dir }
}

impl App {
    async fn finished(&self, id: &str, limit: Duration) -> Item {
        let until = Instant::now() + limit;
        loop {
            let item = self
                .prism
                .snapshot()
                .items
                .into_iter()
                .find(|i| i.id == id)
                .expect("in the list");
            if matches!(item.status, Status::Completed | Status::Failed) {
                return item;
            }
            assert!(Instant::now() < until, "too slow: {item:?}");
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }
}

const PHONE: PlayerCaps = PlayerCaps {
    h264: 2160,
    hevc: 2160,
    vp9: 2160,
    av1: 0,
    opus: true,
    hdr: false,
    screen: 1080,
};
/// "Big Buck Bunny", free to use.
const BUNNY: &str = "aqz-KE-bpKQ";

fn block<T>(f: impl Future<Output = T>) -> T {
    tokio::runtime::Runtime::new().unwrap().block_on(f)
}

#[test]
#[ignore = "needs the internet"]
fn tube_from_search_to_a_played_video() {
    let a = app();
    block(async {
        let t = Instant::now();
        let filter = TubeSearchFilter::default();
        let found = a
            .prism
            .clone()
            .tube_search("big buck bunny".into(), filter)
            .await
            .unwrap();
        println!("search: {:?}, {} rows", t.elapsed(), found.items.len());
        assert!(found.items.len() > 5 && found.next.is_some());
        let more = a
            .prism
            .clone()
            .tube_more(found.next.unwrap())
            .await
            .unwrap();
        assert!(!more.items.is_empty());
        let words = a.prism.clone().tube_suggest("big".into()).await;
        println!("suggestions: {words:?}");
        assert!(words[0].mine && words.len() > 3);

        let t = Instant::now();
        let page = a.prism.clone().tube_video(BUNNY.into()).await.unwrap();
        println!(
            "video page: {:?}, {} ({:?})",
            t.elapsed(),
            page.title,
            page.views_text
        );
        assert!(page.title.contains("Buck") && !page.related.is_empty());
        let comments = a
            .prism
            .clone()
            .tube_comments(page.comments.unwrap())
            .await
            .unwrap();
        println!("comments: {}", comments.comments.len());
        assert!(!comments.comments.is_empty());

        for round in ["cold", "again"] {
            let t = Instant::now();
            let play = a
                .prism
                .clone()
                .tube_play(BUNNY.into(), PHONE, false)
                .await
                .unwrap();
            println!(
                "play {round}: {:?}, {:?}, preferred {}, sounds {}, captions {}, hls {}",
                t.elapsed(),
                play.qualities
                    .iter()
                    .map(|q| format!("{} {}", q.label, q.video.codec))
                    .collect::<Vec<_>>(),
                play.qualities[play.preferred as usize].label,
                play.sounds.len(),
                play.captions.len(),
                play.hls.is_some(),
            );
            assert!(play.expires_at.unwrap() > 1_700_000_000_000);
            let q = &play.qualities[play.preferred as usize];
            assert_eq!(q.lines, 1080);
            // The addresses really give data.
            for s in [&q.video, &play.sounds[0].audio] {
                let mut r = reqwest::Client::new()
                    .get(&s.url)
                    .header("range", "bytes=0-65535");
                for (k, v) in &play.headers {
                    r = r.header(k, v);
                }
                let r = r.send().await.unwrap();
                assert_eq!(r.status().as_u16(), 206, "{}", s.mime);
                assert_eq!(r.bytes().await.unwrap().len(), 65536);
            }
        }
    });
    a.prism.shutdown();
}

/// The playlists made for the iPhone's player, read by somebody else's: ffmpeg gets both the
/// picture and the sound out of them, also from the middle.
#[test]
#[ignore = "needs the internet"]
fn an_iphone_gets_picture_and_sound_together() {
    let caps = PlayerCaps {
        vp9: 0,
        opus: false,
        ..PHONE
    };
    let a = app();
    let tools = std::path::PathBuf::from(std::env::var("PRISM_TOOLS").unwrap());
    block(async {
        let p = &a.prism;
        let play = p
            .clone()
            .tube_play(BUNNY.into(), caps, false)
            .await
            .unwrap();
        let master = hls_master(play.clone(), None).unwrap();
        println!("{master}");
        let q = &play.qualities[play.preferred as usize];
        let first = master
            .lines()
            .find(|l| l.starts_with("prism-hls://"))
            .unwrap();
        assert_eq!(first, format!("prism-hls://video/{}.m3u8", play.preferred));
        assert!(q.video.codec.starts_with("avc1"), "{}", q.video.codec);
        assert!(play.sounds[0].audio.codec.starts_with("mp4a"));

        let mut args: Vec<String> = Vec::new();
        for (name, stream) in [("v.m3u8", &q.video), ("a.m3u8", &play.sounds[0].audio)] {
            let t = Instant::now();
            let list = p
                .clone()
                .hls_media(stream.clone(), play.headers.clone())
                .await
                .unwrap();
            println!(
                "{name}: {:?}, {} pieces",
                t.elapsed(),
                list.matches("#EXTINF").count()
            );
            let secs: f64 = list
                .lines()
                .filter_map(|l| {
                    l.strip_prefix("#EXTINF:")?
                        .strip_suffix(',')?
                        .parse::<f64>()
                        .ok()
                })
                .sum();
            assert!((secs - play.duration.unwrap()).abs() < 2.0, "{secs}");
            let at = a.dir.path().join(name);
            std::fs::write(&at, list).unwrap();
            for x in [
                "-allowed_extensions",
                "ALL",
                "-extension_picky",
                "0",
                "-protocol_whitelist",
                "file,https,tls,tcp",
            ] {
                args.push(x.into());
            }
            args.extend([
                "-ss".into(),
                "300".into(),
                "-i".into(),
                at.to_string_lossy().into_owned(),
            ]);
        }
        let out = a.dir.path().join("out.mp4");
        let ffmpeg = std::process::Command::new(tools.join("ffmpeg"))
            .args(["-v", "error", "-y"])
            .args(&args)
            .args(["-map", "0:v", "-map", "1:a", "-t", "4", "-c", "copy"])
            .arg(&out)
            .output()
            .unwrap();
        println!("ffmpeg: {}", String::from_utf8_lossy(&ffmpeg.stderr));
        assert!(ffmpeg.status.success());
        let probe = std::process::Command::new(tools.join("ffprobe"))
            .args([
                "-v",
                "error",
                "-show_entries",
                "stream=codec_name,height,nb_frames",
                "-of",
                "csv=p=0",
            ])
            .arg(&out)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&probe.stdout).into_owned();
        println!("{text}");
        assert!(
            text.contains("h264") && text.contains("aac") && text.contains(&q.lines.to_string()),
            "{text}"
        );
    });
    a.prism.shutdown();
}

#[test]
#[ignore = "needs the internet"]
fn captions_channels_playlists_and_music() {
    let a = app();
    block(async {
        let p = &a.prism;
        // A TED talk with captions made by people.
        let play = p
            .clone()
            .tube_play("8jPQjjsBbIc".into(), PHONE, false)
            .await
            .unwrap();
        println!(
            "captions: {:?}",
            play.captions
                .iter()
                .map(|c| (&c.language, c.auto))
                .collect::<Vec<_>>()
        );
        let en = play
            .captions
            .iter()
            .find(|c| c.language.starts_with("en"))
            .unwrap();
        let cues = p.clone().caption_cues(en.clone()).await.unwrap();
        println!("{} lines, first {:?}", cues.len(), cues[0]);
        assert!(cues.len() > 50);

        let TubeTarget::Channel { id, .. } = p
            .clone()
            .tube_resolve("https://www.youtube.com/@BlenderOfficial".into())
            .await
            .unwrap()
        else {
            panic!("not a channel")
        };
        let ch = p
            .clone()
            .tube_channel(id.clone(), TubeChannelTab::Videos)
            .await
            .unwrap();
        println!(
            "channel: {} {:?}, {} videos",
            ch.channel.name,
            ch.channel.subscribers_text,
            ch.items.len()
        );
        assert!(ch.items.len() > 10);
        p.clone()
            .tube_subscribe(id, ch.channel.name.clone(), None)
            .await
            .unwrap();
        let feed = p.clone().tube_feed(None, true).await.unwrap();
        println!(
            "feed: {} videos, newest {:?}",
            feed.videos.len(),
            feed.videos.first().map(|v| &v.title)
        );
        assert!(!feed.videos.is_empty());
        assert!(!p.clone().tube_saved_feed().await.is_empty());

        let songs = p
            .clone()
            .tube_music_search("daft punk".into(), TubeMusicKind::Songs)
            .await
            .unwrap();
        println!("songs: {}", songs.items.len());
        assert!(songs.items.iter().any(|i| matches!(i, TubeItem::Song(_))));
        for page in [
            TubeDiscover::Hits,
            TubeDiscover::Live,
            TubeDiscover::MusicCharts,
        ] {
            let shelves = p.clone().tube_discover(page).await.unwrap();
            println!("{page:?}: {} shelves", shelves.len());
            assert!(!shelves.is_empty());
        }
    });
    a.prism.shutdown();
}

#[test]
#[ignore = "needs the internet"]
fn a_shared_link_becomes_a_file() {
    use sha2::{Digest, Sha256};
    let a = app();
    block(async {
        let p = &a.prism;
        let t = Instant::now();
        let up = p
            .clone()
            .share(
                "Koukni https://proof.ovh.net/files/10Mb.dat :)".into(),
                None,
            )
            .await
            .unwrap();
        let ShareState::Started { items } = up.state else {
            panic!("{up:?}")
        };
        let done = a.finished(&items[0].id, Duration::from_secs(90)).await;
        println!(
            "file: {:?}, {} bytes, {:?}",
            t.elapsed(),
            done.downloaded,
            done.path
        );
        assert_eq!(done.status, Status::Completed, "{done:?}");
        let sum = |b: &[u8]| Sha256::digest(b).to_vec();
        let ours = sum(&std::fs::read(&done.path).unwrap());
        let theirs = reqwest::get("https://proof.ovh.net/files/10Mb.dat")
            .await
            .unwrap()
            .bytes()
            .await
            .unwrap();
        assert_eq!(ours, sum(&theirs));

        // A video, added by its link alone.
        let t = Instant::now();
        p.set_setting("video.preferredHeight".into(), "360".into())
            .unwrap();
        let up = p
            .clone()
            .share("https://youtu.be/jNQXAC9IVRw".into(), None)
            .await
            .unwrap();
        let ShareState::Started { items } = up.state else {
            panic!("{up:?}")
        };
        let done = a.finished(&items[0].id, Duration::from_secs(120)).await;
        println!(
            "video: {:?}, {} bytes, {:?}",
            t.elapsed(),
            done.downloaded,
            done.path
        );
        assert_eq!(done.status, Status::Completed, "{done:?}");
        let marks = p.clone().tube_marks(vec!["jNQXAC9IVRw".into()]).await;
        assert!(marks[0].downloaded);

        // A page without anything to download.
        let up = p
            .clone()
            .share("https://example.com/".into(), None)
            .await
            .unwrap();
        println!("page: {:?}", up.state);
        assert!(matches!(up.state, ShareState::Page { .. }));
    });
    assert!(
        a.log
            .0
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, Event::Completed { .. }))
    );
    a.prism.shutdown();
    drop(a.dir);
}

/// Sites made to be tested against: each has another thing wrong with its certificate.
#[test]
#[ignore = "needs the internet"]
fn a_site_without_a_valid_certificate_is_named() {
    let a = app();
    a.prism.set_power(Power {
        percent: 90,
        charging: true,
        saver: false,
    });
    block(async {
        for host in ["expired", "wrong.host", "self-signed", "untrusted-root"] {
            let start = Instant::now();
            let url = format!("https://{host}.badssl.com/");
            let batch = a.prism.batch_open(vec![url.clone()], None, false, None);
            let added = a
                .prism
                .clone()
                .batch_confirm(batch.id, vec![url], None, Start::Now, None, None, false)
                .await
                .unwrap();
            let id = added[0].id.clone();
            // It may still try again, but says why at once.
            let text = loop {
                let now = a.prism.snapshot();
                let item = now.items.into_iter().find(|i| i.id == id).unwrap();
                let running = now.progress.into_iter().find(|p| p.id == id);
                let said = item.error.or(running.and_then(|p| p.detail));
                // These servers are slow, and at times they hang up before the certificate.
                match said.clone().map(|t| t.key) {
                    Some(t) if !t.starts_with("Trying again") => break t,
                    _ => {}
                }
                assert!(
                    start.elapsed() < Duration::from_secs(60),
                    "{host}: {:?} {said:?}",
                    item.status
                );
                tokio::time::sleep(Duration::from_millis(100)).await;
            };
            println!("{host}: {:?} {text}", start.elapsed());
            assert!(text.starts_with("The site has no valid security certificate"));
            assert_eq!(text.contains("wrong date"), host == "expired", "{host}");
            // Only a few run at once: the next one needs the place.
            a.prism
                .clone()
                .delete_items(vec![id], true, true)
                .await
                .unwrap();
        }
        // So does the question about a shared link.
        a.prism
            .set_setting("general.showCaptureDialog".into(), "true".into())
            .unwrap();
        let url = "https://expired.badssl.com/a.zip".to_string();
        let shared = a.prism.clone().share(url, None).await.unwrap();
        let ShareState::Asking {
            ask: Ask::File { capture },
        } = shared.state
        else {
            panic!("{shared:?}");
        };
        let problem = capture.problem.expect("a problem").key;
        println!("shared: {problem}");
        assert!(problem.starts_with("The site has no valid security certificate"));
    });
    a.prism.shutdown();
}
