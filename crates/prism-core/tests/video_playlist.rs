//! Videos picked in the video dialog: playlist entries named after their own titles (numbered
//! when Settings › Video asks), the "One at a time" queue, the container set in Settings, and
//! a part of a video ("Only a part").

use std::path::{Path, PathBuf};
use std::time::Duration;

use prism_core::events::CoreEvent;
use prism_core::manager::{Core, CoreOptions, ONE_AT_A_TIME_QUEUE, VideoDecision};
use prism_core::model::Status;
use serde_json::json;

const PLAYLIST: &str = "https://www.youtube.com/playlist?list=PLtest";
const A: &str = "https://www.youtube.com/watch?v=aaaaaaaaaaa";
const B: &str = "https://www.youtube.com/watch?v=bbbbbbbbbbb";
const C: &str = "https://www.youtube.com/watch?v=ccccccccccc";

async fn core_in(dir: &Path) -> Core {
    let core = Core::start(CoreOptions {
        data_dir: dir.join("data"),
        ipc: false,
        clipboard: false,
    })
    .await
    .unwrap();
    core.update_settings(&json!({
        "downloads": {"defaultDir": dir.join("dl"), "useCategoryFolders": false},
        "general": {"showCaptureDialog": false},
        "antivirus": {"enabled": false},
    }))
    .unwrap();
    core
}

/// What the video dialog sends for a playlist (MKV chosen in Settings, so the dialog asks for it).
fn decision(entries: serde_json::Value, extra: serde_json::Value) -> VideoDecision {
    let mut d = json!({
        "pageUrl": PLAYLIST,
        "title": "My playlist",
        "choice": {"id": "v1080", "kind": "video", "label": "1080p", "subLabel": "", "container": "mp4", "height": 1080},
        "options": {"container": "mkv"},
        "entries": entries,
        "mode": {"type": "later"},
    });
    d.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    serde_json::from_value(d).unwrap()
}

fn names(items: &[prism_core::model::DownloadItem]) -> Vec<String> {
    items.iter().map(|i| i.file_name.clone()).collect()
}

/// #375: Settings › Video can put a playlist in a folder named after it, inside the folder
/// the dialog shows (or the default one); single videos stay where they were.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn playlists_get_their_own_folder_when_asked() {
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let two = || json!([{"url": A, "title": "First", "index": 1}, {"url": B, "title": "Second", "index": 2}]);

    let items = core.confirm_video(decision(two(), json!({}))).unwrap();
    assert!(items.iter().all(|i| i.save_dir == tmp.path().join("dl")));

    core.update_settings(&json!({"video": {"playlistFolder": true}}))
        .unwrap();
    let items = core.confirm_video(decision(two(), json!({}))).unwrap();
    assert!(
        items
            .iter()
            .all(|i| i.save_dir == tmp.path().join("dl").join("My playlist"))
    );
    // Inside the folder picked in the dialog; a title no file system takes is made safe.
    let picked = tmp.path().join("picked");
    let items = core
        .confirm_video(decision(
            two(),
            json!({"saveDir": picked, "title": "Mix: best/of?"}),
        ))
        .unwrap();
    let dir = &items[0].save_dir;
    assert_eq!(dir.parent(), Some(picked.as_path()));
    let name = dir.file_name().unwrap().to_string_lossy().to_string();
    assert!(
        name.starts_with("Mix") && !name.contains(['/', ':', '?']),
        "{name}"
    );
    // The video dialog's own choice wins over the setting.
    let items = core
        .confirm_video(decision(two(), json!({"playlistFolder": false})))
        .unwrap();
    assert!(items.iter().all(|i| i.save_dir == tmp.path().join("dl")));
    // A single video isn't a playlist.
    let single = core
        .confirm_video(
            serde_json::from_value(json!({
                "pageUrl": A, "title": "Just a video",
                "choice": {"id": "v1080", "kind": "video", "label": "1080p", "subLabel": "", "container": "mp4", "height": 1080},
                "options": {"container": "mkv"}, "mode": {"type": "later"},
            }))
            .unwrap(),
        )
        .unwrap();
    assert_eq!(single[0].save_dir, tmp.path().join("dl"));
}

/// A whole channel at once: every video has its own name, and the list doesn't wait for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_very_long_playlist_is_added_at_once() {
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let add = |many: usize| {
        let one = |n: usize| json!({"url": A, "title": "The same", "index": n + 1});
        let began = std::time::Instant::now();
        let all = (0..many).map(one).collect();
        let items = core.confirm_video(decision(all, json!({}))).unwrap();
        println!("{many} videos: {:?}", began.elapsed());
        items
    };
    let mut all = names(&add(20));
    all.extend(names(&add(20)));
    let different: std::collections::HashSet<_> = all.iter().collect();
    assert_eq!(different.len(), 40, "{all:?}");
    let one = |n: usize| {
        let url = format!("https://www.youtube.com/watch?v={n:011}");
        json!({"url": url, "title": "The same", "index": n + 1})
    };
    for many in [1000, 4000] {
        let began = std::time::Instant::now();
        let all = (0..many).map(one).collect();
        let items = core.confirm_video(decision(all, json!({}))).unwrap();
        println!("{many} videos: {:?}", began.elapsed());
        assert_eq!(items.len(), many);
    }
    core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn playlist_videos_keep_their_titles_and_are_numbered_when_asked() {
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;

    let items = core
        .confirm_video(decision(
            json!([
                {"url": A, "title": "First clip", "index": 1},
                {"url": B, "title": "Second clip", "index": 12},
                C,
            ]),
            json!({}),
        ))
        .unwrap();
    assert_eq!(
        names(&items),
        [
            "First clip [aaaaaaaaaaa].mkv",
            "Second clip [bbbbbbbbbbb].mkv",
            "Video [ccccccccccc].mkv"
        ]
    );
    let index = |i: usize| items[i].media.as_ref().unwrap().playlist_index;
    assert_eq!((index(0), index(1), index(2)), (Some(1), Some(12), None));
    assert!(
        items
            .iter()
            .all(|i| i.media.as_ref().unwrap().title.as_deref() != Some("My playlist")),
        "the playlist's title is not a video's"
    );

    // One video picked from a playlist is named after that video, not the playlist.
    let one = core
        .confirm_video(decision(
            json!([{"url": A, "title": "Only this one", "index": 3}]),
            json!({}),
        ))
        .unwrap();
    assert_eq!(names(&one), ["Only this one [aaaaaaaaaaa].mkv"]);

    core.update_settings(&json!({"video": {"numberPlaylistVideos": true}}))
        .unwrap();
    let items = core
        .confirm_video(decision(
            json!([
                {"url": A, "title": "First clip", "index": 1},
                {"url": B, "title": "Second clip", "index": 12},
            ]),
            json!({}),
        ))
        .unwrap();
    assert_eq!(
        names(&items),
        [
            "01 - First clip [aaaaaaaaaaa].mkv",
            "12 - Second clip [bbbbbbbbbbb].mkv"
        ]
    );
    // As wide as the last position.
    let items = core
        .confirm_video(decision(
            json!([
                {"url": A, "title": "First clip", "index": 1},
                {"url": B, "title": "Last clip", "index": 120},
            ]),
            json!({}),
        ))
        .unwrap();
    assert_eq!(
        names(&items),
        [
            "001 - First clip [aaaaaaaaaaa].mkv",
            "120 - Last clip [bbbbbbbbbbb].mkv"
        ]
    );
    // A single video (not from a playlist) is never numbered.
    let single = core
        .confirm_video(
            serde_json::from_value(json!({
                "pageUrl": A, "title": "Just a video",
                "choice": {"id": "v1080", "kind": "video", "label": "1080p", "subLabel": "", "container": "mp4", "height": 1080},
                "options": {"container": "mkv"}, "mode": {"type": "later"},
            }))
            .unwrap(),
        )
        .unwrap();
    assert_eq!(names(&single), ["Just a video [aaaaaaaaaaa].mkv"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_at_a_time_puts_the_playlist_into_a_one_download_queue() {
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let entries = json!([{"url": A, "title": "First", "index": 1}, {"url": B, "title": "Second", "index": 2}]);

    let items = core
        .confirm_video(decision(entries.clone(), json!({"oneAtATime": true})))
        .unwrap();
    assert!(
        items
            .iter()
            .all(|i| i.queue_id.as_deref() == Some(ONE_AT_A_TIME_QUEUE)),
        "{items:?}"
    );
    let queue = || {
        core.queues()
            .into_iter()
            .find(|q| q.id == ONE_AT_A_TIME_QUEUE)
            .unwrap()
    };
    assert_eq!(queue().max_concurrent, 1);
    assert_eq!(queue().name, "One at a time");
    assert!(!queue().running, "\"Later\" doesn't start it");

    // Edited to more downloads at once: using it again makes it one at a time again.
    let mut q = queue();
    q.max_concurrent = 3;
    core.upsert_queue(q).unwrap();
    core.confirm_video(decision(entries.clone(), json!({"oneAtATime": true})))
        .unwrap();
    assert_eq!(queue().max_concurrent, 1);
    assert_eq!(
        core.queues()
            .iter()
            .filter(|q| q.id == ONE_AT_A_TIME_QUEUE)
            .count(),
        1
    );

    // Without the option the entries don't join it.
    let items = core.confirm_video(decision(entries, json!({}))).unwrap();
    assert!(items.iter().all(|i| i.queue_id.is_none()));
}

/// A stand-in yt-dlp printing `fixture` (after ~1 s) for anything but `--version`. Each call's
/// arguments are added to `args.txt` next to it.
fn fake_ytdlp(dir: &Path, fixture: &str) -> PathBuf {
    let src = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../prism-video/tests/fixtures")
        .join(fixture);
    // One line, as yt-dlp prints it.
    let json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(src).unwrap()).unwrap();
    std::fs::write(dir.join("probe.json"), json.to_string()).unwrap();
    #[cfg(windows)]
    {
        // args.txt is read as UTF-8, even when the section name contains an en dash.
        let exe = dir.join("yt-dlp.cmd");
        std::fs::write(
            &exe,
            "@echo off\r\n\
             if \"%1\"==\"--version\" (echo 2026.10.10& exit /b 0)\r\n\
             chcp 65001 >nul\r\n\
             echo %*>>\"%~dp0args.txt\"\r\n\
             ping -n 2 127.0.0.1 >nul\r\n\
             type \"%~dp0probe.json\"\r\n",
        )
        .unwrap();
        exe
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let exe = dir.join("yt-dlp");
        std::fs::write(
            &exe,
            "#!/bin/sh\n[ \"$1\" = --version ] && echo 2026.10.10 && exit 0\necho \"$*\" >> \"$(dirname \"$0\")/args.txt\"\nsleep 1\ncat \"$(dirname \"$0\")/probe.json\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        exe
    }
}

/// A core whose yt-dlp is the fake above (and whose other video tools exist), so nothing is
/// downloaded from the internet.
async fn core_with_fake_tools(dir: &Path, fixture: &str) -> Core {
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let ytdlp = fake_ytdlp(&bin, fixture);
    let tools = dir.join("data").join("tools");
    std::fs::create_dir_all(&tools).unwrap();
    let suffix = std::env::consts::EXE_SUFFIX;
    std::fs::write(tools.join(format!("deno{suffix}")), b"").unwrap();
    let ffmpeg = bin.join(format!("ffmpeg{suffix}"));
    std::fs::write(&ffmpeg, b"").unwrap();
    std::fs::write(bin.join(format!("ffprobe{suffix}")), b"").unwrap();
    let core = core_in(dir).await;
    core.update_settings(
        &json!({"video": {"ytdlpPath": ytdlp, "ffmpegPath": ffmpeg, "autoUpdate": false}}),
    )
    .unwrap();
    core
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_quality_list_is_for_the_container_set_in_settings() {
    let tmp = tempfile::tempdir().unwrap();
    let core = core_with_fake_tools(tmp.path(), "youtube_bbb.json").await;
    let containers = |p: &serde_json::Value| -> Vec<String> {
        p["choices"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["kind"] == "video")
            .map(|c| c["container"].as_str().unwrap().to_string())
            .collect()
    };
    let mp4 = core
        .probe_video(
            "https://www.youtube.com/watch?v=aqz-KE-bpKQ",
            Default::default(),
        )
        .await
        .unwrap();
    assert!(
        containers(&mp4).iter().any(|c| c == "mp4"),
        "{:?}",
        containers(&mp4)
    );

    core.update_settings(&json!({"video": {"container": "mkv"}}))
        .unwrap();
    // Another page: the one above is answered from memory for a few minutes.
    let mkv = core
        .probe_video(
            "https://www.youtube.com/watch?v=aqz-KE-bpKQ&t=1",
            Default::default(),
        )
        .await
        .unwrap();
    let list = containers(&mkv);
    assert!(
        !list.is_empty() && list.iter().all(|c| c == "mkv"),
        "{list:?}"
    );
}

/// A post with several videos is one address: every video in it becomes a download, once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_video_of_a_post_is_downloaded() {
    let tmp = tempfile::tempdir().unwrap();
    let core = core_with_fake_tools(tmp.path(), "youtube_bbb.json").await;
    let page = "https://www.instagram.com/p/BQ0eAlwhDrw/";
    let video = |n: usize| {
        json!({
            "id": format!("v{n}"), "title": "Video by instagram", "webpage_url": page,
            "extractor": "Instagram", "duration": 5.0,
            // Nothing listens there: this is about the list, not about the files.
            "formats": [{
                "format_id": "0", "url": format!("http://127.0.0.1:9/{n}.mp4"), "ext": "mp4",
                "protocol": "http", "vcodec": "avc1.64001e", "acodec": "mp4a.40.2",
                "width": 640, "height": 640,
            }],
        })
    };
    let post = json!({
        "_type": "playlist", "id": "BQ0eAlwhDrw", "title": "Post by instagram",
        "webpage_url": page, "entries": [video(1), video(2), video(3)],
    });
    std::fs::write(tmp.path().join("bin/probe.json"), post.to_string()).unwrap();
    // Another video without a name has "Video.mp4".
    std::fs::create_dir_all(tmp.path().join("dl")).unwrap();
    std::fs::write(tmp.path().join("dl/Video.mp4"), b"another").unwrap();
    let id = "11111111-2222-4333-8444-555555555555";
    core.confirm_video(VideoDecision {
        item_id: Some(id.into()),
        page_url: page.into(),
        ..Default::default()
    })
    .unwrap();
    let list = || core.bootstrap().items;
    let until = async |what: &str, ok: &dyn Fn() -> bool| {
        for _ in 0..600 {
            if ok() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("{what}");
    };
    until("the other videos didn't come", &|| list().len() == 3).await;
    let first = list().into_iter().find(|i| i.id == id).unwrap();
    assert_eq!(first.url, page);
    let mut pages: Vec<String> = list()
        .iter()
        .map(|i| {
            i.request.as_ref().unwrap()["pageUrl"]
                .as_str()
                .unwrap()
                .into()
        })
        .collect();
    pages.sort();
    assert_eq!(
        pages,
        [1, 2, 3].map(|n| prism_video::post::address(page, n))
    );
    // Each has the same name and number in the list and on the disk.
    let named = |i: &prism_core::model::DownloadItem| {
        let title = i.media.as_ref().unwrap().title.clone().unwrap_or_default();
        (title, i.file_name.clone())
    };
    until("the first one has no name", &|| {
        list()
            .iter()
            .all(|i| i.media.as_ref().unwrap().title.is_some())
    })
    .await;
    let mut names: Vec<_> = list().iter().map(named).collect();
    names.sort();
    assert_eq!(
        names,
        [1, 2, 3].map(|n| {
            let name = format!("Video by instagram ({n})");
            (name.clone(), format!("{name}.mp4"))
        })
    );
    // The page was read once for all of them.
    let asked = || std::fs::read_to_string(tmp.path().join("bin/args.txt")).unwrap_or_default();
    let read = |args: &String| args.lines().filter(|l| l.contains("-J")).count();
    until("they didn't start", &|| {
        list().iter().all(|i| i.status != Status::Connecting)
    })
    .await;
    assert_eq!(read(&asked()), 1, "{}", asked());
    // None of them was turned away as a playlist, and a second try doesn't add them again.
    for i in list() {
        let error = i.error.clone().unwrap_or_default();
        assert!(!error.contains("playlist"), "{error}");
    }
    core.pause_items(&[id.to_string()]);
    until("it didn't stop", &|| {
        list()
            .iter()
            .any(|i| i.id == id && i.status == Status::Paused)
    })
    .await;
    core.start_items(&[id.to_string()]);
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(list().len(), 3);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_playlist_video_without_a_title_is_named_once_its_page_is_read() {
    let tmp = tempfile::tempdir().unwrap();
    let core = core_with_fake_tools(tmp.path(), "youtube_bbb.json").await;
    core.update_settings(&json!({"video": {"numberPlaylistVideos": true, "accelerate": false}}))
        .unwrap();
    let mut rx = core.subscribe();
    let items = core
        .confirm_video(decision(
            json!([{"url": "https://www.youtube.com/watch?v=aqz-KE-bpKQ", "index": 3}]),
            json!({"mode": {"type": "now"}}),
        ))
        .unwrap();
    assert_eq!(names(&items), ["03 - Video [aqz-KE-bpKQ].mkv"]);
    let id = items[0].id.clone();
    let renamed = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            match rx.recv().await {
                Ok(CoreEvent::ItemUpdated(i)) if i.id == id && !i.file_name.contains("Video [") => {
                    return i;
                }
                Ok(_) => {}
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(e) => panic!("{e}"),
            }
        }
    })
    .await
    .expect("the entry was not renamed");
    assert_eq!(
        renamed.file_name,
        "03 - Big Buck Bunny 60fps 4K - Official Blender Foundation Short Film [aqz-KE-bpKQ].mkv"
    );
    let media = renamed.media.unwrap();
    assert_eq!(
        media.title.as_deref(),
        Some("Big Buck Bunny 60fps 4K - Official Blender Foundation Short Film")
    );
    assert_eq!(media.playlist_index, Some(3));
    core.pause_items(&[id]);
}

/// On a phone a video waits for the connection like any download, also while its page is read.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_video_waits_for_the_connection() {
    use prism_core::manager::{HoldReason, Network};
    use prism_core::model::Status;
    let tmp = tempfile::tempdir().unwrap();
    let core = core_with_fake_tools(tmp.path(), "youtube_bbb.json").await;
    let asked = || {
        let args = std::fs::read_to_string(tmp.path().join("bin/args.txt"));
        args.unwrap_or_default().lines().count()
    };
    let until = async |what: &str, ok: &dyn Fn() -> bool| {
        let begun = std::time::Instant::now();
        while !ok() {
            assert!(begun.elapsed() < Duration::from_secs(20), "{what}");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        begun.elapsed()
    };
    let id = core
        .confirm_video(decision(
            json!([{"url": BBB, "title": "Bunny", "index": 1}]),
            json!({"mode": {"type": "now"}}),
        ))
        .unwrap()[0]
        .id
        .clone();
    until("yt-dlp didn't start", &|| asked() == 1).await;
    let network = |online| Network {
        online,
        metered: false,
    };
    core.set_network(network(false));
    let rests = |status| {
        let d = core.item_details(&id).unwrap();
        d.progress.is_none() && d.item.status == status
    };
    let took = until("still running", &|| rests(Status::Queued)).await;
    assert!(took < Duration::from_millis(1500), "{took:?}");
    assert_eq!(core.holds()[&id].reason, HoldReason::Offline);
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(asked(), 1, "nothing runs");
    core.set_network(network(true));
    until("didn't go on", &|| asked() == 2).await;
    core.pause_items(std::slice::from_ref(&id));
    until("not paused", &|| rests(Status::Paused)).await;
    core.shutdown().await;
}

const BBB: &str = "https://www.youtube.com/watch?v=aqz-KE-bpKQ";

/// What the video dialog sends for "Only a part" of Big Buck Bunny (10:35).
fn part_decision(section: serde_json::Value) -> VideoDecision {
    serde_json::from_value(json!({
        "pageUrl": BBB,
        "title": "Big Buck Bunny",
        "duration": 635,
        "choice": {"id": "v1080p60", "kind": "video", "label": "1080p60 · H.264", "subLabel": "", "container": "mp4", "height": 1080},
        "options": {"container": "mp4"},
        "section": section,
        "mode": {"type": "later"},
    }))
    .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_part_of_a_video_keeps_its_range_across_a_restart() {
    let tmp = tempfile::tempdir().unwrap();
    let part = prism_video::Section::new(83.0, 165.0);
    let id = {
        let core = core_with_fake_tools(tmp.path(), "youtube_bbb.json").await;
        let items = core
            .confirm_video(part_decision(json!({"start": 83, "end": "2:45"})))
            .unwrap();
        // Named apart from the whole video.
        assert_eq!(
            names(&items),
            ["Big Buck Bunny [aqz-KE-bpKQ] (1m23s–2m45s).mp4"]
        );
        assert_eq!(items[0].media.as_ref().unwrap().section, Some(part));
        // A paused cut starts over: honest about it.
        assert_eq!(items[0].resumable, Some(false));
        // The whole video, picked as a "part", is just the video.
        let whole = core
            .confirm_video(part_decision(json!({"start": 0, "end": 635})))
            .unwrap();
        assert_eq!(names(&whole), ["Big Buck Bunny [aqz-KE-bpKQ].mp4"]);
        assert_eq!(whole[0].media.as_ref().unwrap().section, None);
        core.shutdown().await;
        items[0].id.clone()
    };

    // The app restarts; the job still holds the range.
    let core = core_in(tmp.path()).await;
    let item = core.item(&id).expect("item persisted");
    assert_eq!(item.media.as_ref().unwrap().section, Some(part));
    assert_eq!(
        item.request.as_ref().unwrap()["section"],
        json!({"start": 83.0, "end": 165.0})
    );
    // Started now, yt-dlp is asked for the same part (not the accelerated whole file).
    let args_file = tmp.path().join("bin").join("args.txt");
    core.start_items(std::slice::from_ref(&id));
    let args = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let text = std::fs::read_to_string(&args_file).unwrap_or_default();
            if let Some(line) = text.lines().find(|l| l.contains("--download-sections")) {
                return line.to_string();
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("yt-dlp was not asked for the part");
    assert!(args.contains("--download-sections *83-165"), "{args}");
    // Copied, not encoded again on every core (#135).
    assert!(!args.contains("--force-keyframes-at-cuts"), "{args}");
    assert!(args.contains("(1m23s"), "{args}");
    core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_video_named_in_the_window_is_saved_under_that_name() {
    let tmp = tempfile::tempdir().unwrap();
    let core = core_with_fake_tools(tmp.path(), "youtube_bbb.json").await;
    let mut d = part_decision(json!({"start": 83, "end": 165}));
    d.file_name = Some("Bunny intro".into());
    let items = core.confirm_video(d).unwrap();
    assert_eq!(names(&items), ["Bunny intro.mp4"]);
    let id = items[0].id.clone();
    // yt-dlp is told to write that name (not the title's, and without the range).
    let args_file = tmp.path().join("bin").join("args.txt");
    core.start_items(std::slice::from_ref(&id));
    let args = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let text = std::fs::read_to_string(&args_file).unwrap_or_default();
            if let Some(line) = text.lines().find(|l| l.contains("--download-sections")) {
                return line.to_string();
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("yt-dlp was not asked for the part");
    assert!(args.contains("Bunny intro."), "{args}");
    assert!(!args.contains("Big Buck Bunny"), "{args}");
    assert!(!args.contains("(1m23s"), "{args}");
    core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_name_template_has_the_playlist_and_the_place_in_it() {
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path()).await;
    let template = |t: &str| {
        core.update_settings(&json!({"video": {"fileTemplate": t}}))
            .unwrap();
    };
    // `s` is as wide as the last place picked, like in yt-dlp; an entry without a place loses
    // the separator in front of it.
    template("%(playlist_title)s - %(playlist_index)s - %(title)s.%(ext)s");
    let items = core
        .confirm_video(decision(
            json!([
                {"url": A, "title": "First clip", "index": 1},
                {"url": B, "title": "Second clip", "index": 12},
                C,
            ]),
            json!({}),
        ))
        .unwrap();
    assert_eq!(
        names(&items),
        [
            "My playlist - 01 - First clip.mkv",
            "My playlist - 12 - Second clip.mkv",
            "My playlist - Video.mkv"
        ]
    );
    template("%(playlist_index)03d. %(title)s [%(id)s].%(ext)s");
    let items = core
        .confirm_video(decision(
            json!([{"url": A, "title": "First clip", "index": 1}, C]),
            json!({}),
        ))
        .unwrap();
    assert_eq!(
        names(&items),
        [
            "001. First clip [aaaaaaaaaaa].mkv",
            "Video [ccccccccccc].mkv"
        ]
    );
}

/// #145: fields only the video's page has (here the uploader: Big Buck Bunny names no artist)
/// are filled in when the download starts, and yt-dlp is told that name. A name typed in the
/// window stays as typed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_name_template_gets_the_pages_fields_when_the_download_starts() {
    let tmp = tempfile::tempdir().unwrap();
    let core = core_with_fake_tools(tmp.path(), "youtube_bbb.json").await;
    core.update_settings(&json!({"video": {
        "accelerate": false,
        "fileTemplate": "%(artist,uploader)s - %(title)s.%(ext)s",
    }}))
    .unwrap();
    let single = |typed: Option<&str>| -> VideoDecision {
        serde_json::from_value(json!({
            "pageUrl": BBB,
            "title": "Big Buck Bunny",
            "choice": {"id": "v1080p60", "kind": "video", "label": "1080p60 · H.264", "subLabel": "", "container": "mp4", "height": 1080},
            "options": {"container": "mp4"},
            "fileName": typed,
            "mode": {"type": "later"},
        }))
        .unwrap()
    };
    let items = core.confirm_video(single(None)).unwrap();
    // Before the page is read there is no uploader, and no " - " left in front of the title.
    assert_eq!(names(&items), ["Big Buck Bunny.mp4"]);
    let typed = core.confirm_video(single(Some("Bunny, my way"))).unwrap();
    assert_eq!(names(&typed), ["Bunny, my way.mp4"]);
    let ids = [items[0].id.clone(), typed[0].id.clone()];

    // One at a time: two stand-in yt-dlp scripts appending to args.txt at the same moment can
    // lose a line on Windows (the file is locked by the other one).
    let args_file = tmp.path().join("bin").join("args.txt");
    let downloaded = |needle: &'static str| {
        let args_file = args_file.clone();
        async move {
            tokio::time::timeout(Duration::from_secs(30), async {
                loop {
                    let text = std::fs::read_to_string(&args_file).unwrap_or_default();
                    if let Some(l) = text
                        .lines()
                        .find(|l| l.contains("PRISMFILE") && l.contains(needle))
                    {
                        return l.to_string();
                    }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            })
            .await
        }
    };
    let mut rx = core.subscribe();
    core.start_items(&ids[..1]);
    let renamed = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            match rx.recv().await {
                Ok(CoreEvent::ItemUpdated(i))
                    if i.id == ids[0] && i.file_name.starts_with("Blender") =>
                {
                    return i;
                }
                Ok(_) => {}
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(e) => panic!("{e}"),
            }
        }
    })
    .await
    .expect("the name was not completed");
    assert_eq!(renamed.file_name, "Blender - Big Buck Bunny.mp4");
    // The title it was added with stays.
    assert_eq!(
        renamed.media.unwrap().title.as_deref(),
        Some("Big Buck Bunny")
    );

    downloaded("Blender - Big Buck Bunny.")
        .await
        .expect("yt-dlp was not asked to download it under the completed name");
    core.start_items(&ids[1..]);
    downloaded("Bunny, my way.")
        .await
        .expect("yt-dlp was not asked to download the typed name");
    let all = std::fs::read_to_string(&args_file).unwrap_or_default();
    assert!(!all.contains("Blender - Bunny"), "{all}");
    assert_eq!(core.item(&ids[1]).unwrap().file_name, "Bunny, my way.mp4");
    core.shutdown().await;
}

/// While a resumed video reads its page again and asks the server, it is as far as it was.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_resumed_video_does_not_go_back_to_zero() {
    use prism_core::model::Status;
    use prism_testserver::{ServerConfig, TestServer};
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_with_fake_tools(tmp.path(), "generic_direct.json").await;
    let bin = tmp.path().join("bin");
    let probe = std::fs::read_to_string(bin.join("probe.json")).unwrap();
    let mut probe: serde_json::Value = serde_json::from_str(&probe).unwrap();
    let url = json!(server.url("/file/v.mp4?size=8000000&seed=8&throttle=150000&ttfb_ms=300"));
    probe["url"] = url.clone();
    probe["formats"][0]["url"] = url;
    std::fs::write(bin.join("probe.json"), probe.to_string()).unwrap();
    let id = core
        .confirm_video(decision(
            json!([{"url": "https://site.example/watch", "title": "Bunny", "index": 1}]),
            json!({"mode": {"type": "now"}, "choice": null}),
        ))
        .unwrap()[0]
        .id
        .clone();
    let ids = std::slice::from_ref(&id);
    let item = || core.item(&id).unwrap();
    let wait = Duration::from_millis(20);
    let begun = std::time::Instant::now();
    let until = async |what: &str, ok: &dyn Fn() -> bool| {
        while !ok() {
            assert!(begun.elapsed() < Duration::from_secs(60), "{what}");
            tokio::time::sleep(wait).await;
        }
    };
    until("nothing downloaded", &|| item().downloaded > 2_000_000).await;
    core.pause_items(ids);
    until("not paused", &|| item().status == Status::Paused).await;
    let had = item().downloaded;
    // Paused again before anything new came.
    core.start_items(ids);
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(
        (item().status, item().downloaded),
        (Status::Connecting, had)
    );
    core.pause_items(ids);
    until("not paused", &|| item().status == Status::Paused).await;
    assert_eq!(item().downloaded, had);
    core.start_items(ids);
    let least = std::cell::Cell::new(u64::MAX);
    until("nothing more came", &|| {
        let done = core.item_details(&id).unwrap().progress;
        least.set(least.get().min(done.map_or(u64::MAX, |p| p.downloaded)));
        item().downloaded > had + 500_000
    })
    .await;
    assert!(least.get() >= had, "{} after {had}", least.get());
    core.pause_items(ids);
    core.shutdown().await;
}

/// An ffmpeg that fails, but only once the file `go` is next to it.
fn failing_ffmpeg(dir: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        let exe = dir.join("ffmpeg.cmd");
        std::fs::write(
            &exe,
            "@echo off\r\n:wait\r\nif exist \"%~dp0go\" exit /b 1\r\n\
             ping -n 2 127.0.0.1 >nul\r\ngoto wait\r\n",
        )
        .unwrap();
        exe
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let exe = dir.join("ffmpeg-fails");
        std::fs::write(
            &exe,
            "#!/bin/sh\nwhile [ ! -e \"$(dirname \"$0\")/go\" ]; do sleep 1; done\nexit 1\n",
        )
        .unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        exe
    }
}

/// Putting a video together goes on without a connection. When it fails, yt-dlp would download
/// the video all over: not over mobile data that isn't allowed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_video_that_cannot_be_put_together_keeps_to_the_rules() {
    use prism_core::manager::{HoldReason, Network};
    use prism_core::model::Status;
    use prism_testserver::{ServerConfig, TestServer};
    let server = TestServer::start(ServerConfig::default()).await.unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let core = core_with_fake_tools(tmp.path(), "generic_direct.json").await;
    let bin = tmp.path().join("bin");
    let probe = std::fs::read_to_string(bin.join("probe.json")).unwrap();
    let mut probe: serde_json::Value = serde_json::from_str(&probe).unwrap();
    let url = json!(server.url("/file/v.mp4?size=300000&seed=8"));
    probe["url"] = url.clone();
    probe["formats"][0]["url"] = url;
    std::fs::write(bin.join("probe.json"), probe.to_string()).unwrap();
    core.update_settings(&json!({"video": {"ffmpegPath": failing_ffmpeg(&bin)}}))
        .unwrap();
    let network = |metered| Network {
        online: true,
        metered,
    };
    core.set_metered_allowed(false);
    core.set_network(network(false));
    let asked = || {
        let args = std::fs::read_to_string(bin.join("args.txt"));
        args.unwrap_or_default().lines().count()
    };
    let until = async |what: &str, ok: &dyn Fn() -> bool| {
        let begun = std::time::Instant::now();
        while !ok() {
            assert!(begun.elapsed() < Duration::from_secs(30), "{what}");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    let id = core
        .confirm_video(decision(
            json!([{"url": "https://site.example/watch", "title": "Bunny", "index": 1}]),
            json!({"mode": {"type": "now"}, "choice": null}),
        ))
        .unwrap()[0]
        .id
        .clone();
    let details = || core.item_details(&id).unwrap();
    until("not put together", &|| {
        let progress = details().progress;
        progress.is_some_and(|p| p.status == Status::Processing)
    })
    .await;
    // All of it is here: no share of it, and nothing of "connecting".
    let p = details().progress.unwrap();
    assert_eq!((p.downloaded, p.size, p.speed), (300_000, Some(300_000), 0));
    core.set_network(network(true));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(details().progress.is_some(), "it needs no connection");
    assert_eq!(asked(), 1, "for the page");
    std::fs::write(bin.join("go"), b"").unwrap();
    until("still running", &|| {
        let d = details();
        d.progress.is_none() && d.item.status == Status::Queued
    })
    .await;
    assert_eq!(core.holds()[&id].reason, HoldReason::Wifi);
    assert_eq!(asked(), 1, "yt-dlp downloads over mobile data");
    // On Wi-Fi it asks for the page again, finds what it has, and then does its best.
    server.reset_stats();
    core.set_network(network(false));
    until("yt-dlp was not asked", &|| asked() >= 3).await;
    assert_eq!(server.stats().total_requests(), 0, "downloaded again");
    core.pause_items(std::slice::from_ref(&id));
    core.shutdown().await;
}
