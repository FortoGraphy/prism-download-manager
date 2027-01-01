//! Files of other apps and Prism's own backup. The data in them is made up.

use prism_tube::library::{ImportFormat, LIKED, StoredVideo, WATCH_LATER};
use prism_tube::{Library, LibraryError};
use std::io::{Cursor, Write};
use zip::write::SimpleFileOptions;

const A: &str = "UCaaaaaaaaaaaaaaaaaaaaaa";
const B: &str = "UCbbbbbbbbbbbbbbbbbbbbbb";
const C: &str = "UCcccccccccccccccccccccc";

fn library() -> Library {
    Library::open_in_memory().unwrap()
}

fn names(library: &Library) -> Vec<String> {
    let list = library.subscriptions().unwrap();
    list.into_iter().map(|s| s.name).collect()
}

/// Names of own playlists with the ids in them.
fn lists(library: &Library) -> Vec<(String, Vec<String>)> {
    let lists = library.playlists().unwrap();
    lists
        .into_iter()
        .filter(|p| p.count > 0)
        .map(|p| {
            let videos = library.playlist_videos(&p.id).unwrap();
            let name = if p.name.is_empty() { p.id } else { p.name };
            (name, videos.into_iter().map(|v| v.id).collect())
        })
        .collect()
}

fn list(name: &str, ids: &[&str]) -> (String, Vec<String>) {
    let ids = ids.iter().map(|id| id.to_string()).collect();
    (name.to_string(), ids)
}

fn hint(result: Result<impl std::fmt::Debug, LibraryError>) -> String {
    match result {
        Err(LibraryError::Unreadable { hint }) => hint,
        other => panic!("{other:?}"),
    }
}

#[test]
fn takeout_subscriptions_in_any_language() {
    let english = format!(
        "Channel Id,Channel Url,Channel Title\n\
         {A},http://www.youtube.com/channel/{A},First\n\
         {B},http://www.youtube.com/channel/{B},\"Second, the \"\"best\"\"\"\n\n"
    );
    let other = format!(
        "\u{feff}Kanal-ID;Kanal-URL;Kanaltitel\r\n\
         {A};http://www.youtube.com/channel/{A};First\r\n\
         {B};http://www.youtube.com/channel/{B};\"Second, the \"\"best\"\"\"\r\n"
    );
    for text in [english, other] {
        let library = library();
        let report = library
            .import_data("whatever.csv", text.as_bytes())
            .unwrap();
        assert_eq!(report.format, ImportFormat::Takeout);
        assert_eq!((report.subscriptions_added, report.ignored), (2, 0));
        assert_eq!(names(&library), ["First", "Second, the \"best\""]);
        // The same file again adds nothing.
        let again = library.import_data("x", text.as_bytes()).unwrap();
        assert_eq!(
            (again.subscriptions_added, again.subscriptions_known),
            (0, 2)
        );
    }
}

#[test]
fn takeout_playlists() {
    let library = library();
    let new = "Video ID,Playlist Video Creation Timestamp\n\
               aqz-KE-bpKQ ,2024-05-01T10:20:30+00:00\n\
               WhWc3b3KhnY,2024-05-02T10:20:30+00:00\n";
    let report = library
        .import_data("Oblíbené filmy-videa.csv", new.as_bytes())
        .unwrap();
    assert_eq!((report.playlists_added, report.videos_added), (1, 2));
    // The older form has the title inside, a header like an id and the owner's channel.
    let old = format!(
        "Playlist Id,Channel Id,Time Created,Time Updated,Title,Description,Visibility\n\
         PLaaaaaaaaaaaaaaaa,{A},2019-01-02 03:04:05 UTC,2020-01-02 03:04:05 UTC,Staré,,Public\n\n\
         Description,Time Added\nWhWc3b3KhnY,2019-11-02 18:22:07 UTC\n"
    );
    let report = library.import_data("x.csv", old.as_bytes()).unwrap();
    assert_eq!((report.playlists_added, report.videos_added), (1, 1));
    assert_eq!(report.subscriptions_added, 0, "the owner isn't one");
    let mut found = lists(&library);
    found.sort();
    assert_eq!(
        found,
        [
            list("Oblíbené filmy", &["aqz-KE-bpKQ", "WhWc3b3KhnY"]),
            list("Staré", &["WhWc3b3KhnY"]),
        ]
    );
    // Titles are missing in these files.
    assert_eq!(library.videos_without_title(10).unwrap().len(), 2);
    // Once more: into the same playlist, without doubles.
    let again = library
        .import_data("Oblíbené filmy-videa.csv", new.as_bytes())
        .unwrap();
    assert_eq!(
        (
            again.playlists_added,
            again.videos_added,
            again.videos_known
        ),
        (0, 0, 2)
    );
}

fn zipped(files: &[(&str, &str)]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, text) in files {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[test]
fn a_whole_takeout() {
    let subscriptions = format!(
        "Channel Id,Channel Url,Channel Title\n{A},http://www.youtube.com/channel/{A},First\n"
    );
    // Tables with ids that are neither subscriptions nor playlists.
    let comments = format!(
        "Comment ID,Channel ID,Comment Create Timestamp,Price,Video ID,Comment Text\n\
         Ugxxxxxxxxxxxxxxxxxxxxxx,{B},2024-01-01T00:00:00+00:00,0,aqz-KE-bpKQ,Hello\n"
    );
    let channel = format!("Channel ID,Channel Title (Original)\n{C},Me\n");
    let folder = "Takeout/YouTube and YouTube Music";
    let data = zipped(&[
        (
            &format!("{folder}/subscriptions/subscriptions.csv"),
            &subscriptions,
        ),
        (&format!("{folder}/comments/comments.csv"), &comments),
        (&format!("{folder}/channels/channel.csv"), &channel),
        (
            &format!("{folder}/playlists/playlists.csv"),
            "Playlist ID,Add new videos to top,Playlist Title (Original),Language,Created,Updated\n\
             PLaaaaaaaaaaaaaaaa,False,Films: best?,,2024-01-01T00:00:00+00:00,2024-01-01T00:00:00+00:00\n",
        ),
        (
            &format!("{folder}/playlists/Films_ best_-videos.csv"),
            "Video ID,Created\naqz-KE-bpKQ,2024-01-01T00:00:00+00:00\n",
        ),
        (
            &format!("{folder}/playlists/Watch later-videos.csv"),
            "Video ID,Created\nWhWc3b3KhnY,2024-01-01T00:00:00+00:00\n",
        ),
        ("../../evil.csv", "a,b\n1,2\n"),
        (
            &format!("{folder}/history/watch-history.html"),
            "<html></html>",
        ),
        (&format!("{folder}/videos/my video.mp4"), "not read"),
    ]);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("takeout-20261224.zip");
    std::fs::write(&path, data).unwrap();
    let library = library();
    let report = library.import_file(&path).unwrap();
    assert_eq!(report.format, ImportFormat::Takeout);
    assert_eq!(report.subscriptions_added, 1);
    assert_eq!((report.playlists_added, report.videos_added), (1, 2));
    assert_eq!(names(&library), ["First"]);
    assert_eq!(
        lists(&library),
        [
            list(WATCH_LATER, &["WhWc3b3KhnY"]),
            list("Films: best?", &["aqz-KE-bpKQ"]),
        ]
    );
    // Nothing was unpacked anywhere.
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn newpipe_subscriptions() {
    let text = format!(
        r#"{{"app_version":"0.28.0","app_version_int":1005,"subscriptions":[
            {{"service_id":0,"url":"https://www.youtube.com/channel/{A}","name":"First"}},
            {{"service_id":0,"url":"https://www.youtube.com/user/blenderfoundation","name":"Old"}},
            {{"service_id":1,"url":"https://soundcloud.com/someone","name":"Other site"}}]}}"#
    );
    let library = library();
    let report = library
        .import_data("newpipe_subscriptions.json", text.as_bytes())
        .unwrap();
    assert_eq!(report.format, ImportFormat::NewPipe);
    assert_eq!((report.subscriptions_added, report.ignored), (1, 1));
    assert_eq!(
        report.lookups,
        ["https://www.youtube.com/user/blenderfoundation"]
    );
    assert_eq!(names(&library), ["First"]);
    // Saved until YouTube says which channel it is, also in a backup.
    assert_eq!(library.lookups(10).unwrap(), report.lookups);
    let other = self::library();
    let copy = other
        .import_data("b.json", library.export_json().unwrap().as_bytes())
        .unwrap();
    assert_eq!(copy.lookups, report.lookups);
    assert_eq!(other.lookups_left().unwrap(), 1);

    let database = zipped(&[
        ("newpipe.db", "SQLite format 3\0"),
        ("preferences.json", "{}"),
    ]);
    assert!(hint(library.import_data("NewPipeData.zip", &database)).contains("Export"));
}

#[test]
fn freetube_profiles_and_playlists() {
    let profiles = format!(
        "{}\n{}\n{}\n{}\n{}\n",
        format_args!(
            r##"{{"name":"All Channels","bgColor":"#000","subscriptions":[{{"id":"{A}","name":"First","thumbnail":"https://yt3.ggpht.com/a"}}],"_id":"allChannels"}}"##
        ),
        format_args!(
            r#"{{"name":"Gone","subscriptions":[{{"id":"{C}","name":"Third"}}],"_id":"gone"}}"#
        ),
        r#"{"$$deleted":true,"_id":"gone"}"#,
        // Saved again after a change: the later one counts.
        format_args!(
            r#"{{"name":"All Channels","subscriptions":[{{"id":"{A}","name":"First","thumbnail":"https://evil.example/a.png"}},{{"id":"{B}","name":"Second"}}],"_id":"allChannels"}}"#
        ),
        format_args!(
            r#"{{"name":"Music","subscriptions":[{{"id":"{B}","name":"Second"}},{{"id":"nonsense"}}],"_id":"m1"}}"#
        ),
    );
    let library = library();
    let report = library
        .import_data("freetube-subscriptions.db", profiles.as_bytes())
        .unwrap();
    assert_eq!(report.format, ImportFormat::FreeTube);
    assert_eq!((report.subscriptions_added, report.groups_added), (2, 1));
    assert_eq!(names(&library), ["First", "Second"]);
    let groups = library.groups().unwrap();
    assert_eq!(groups[0].name, "Music");
    assert_eq!(groups[0].channel_ids, [B]);
    // A picture from somewhere else would tell its owner who opens the list.
    assert_eq!(library.subscriptions().unwrap()[0].avatar, None);

    let playlists = concat!(
        r#"{"playlistName":"Favorites","protected":false,"videos":[{"videoId":"aqz-KE-bpKQ","title":"Big Buck Bunny","author":"Blender","authorId":"UCSMOQeBJ2RAnuFungnQOxLg","lengthSeconds":635},{"videoId":"bad"}],"_id":"favorites"}"#,
        "\n",
        r#"{"playlistName":"Watch Later","videos":[{"videoId":"WhWc3b3KhnY","title":"Spring","lengthSeconds":"465"}],"_id":"watchLater"}"#,
        "\n"
    );
    let report = library
        .import_data("freetube-playlists.db", playlists.as_bytes())
        .unwrap();
    assert_eq!((report.playlists_added, report.videos_added), (1, 2));
    assert_eq!(
        lists(&library),
        [
            list(WATCH_LATER, &["WhWc3b3KhnY"]),
            list("Favorites", &["aqz-KE-bpKQ"]),
        ]
    );
    let video = library.playlist_videos(WATCH_LATER).unwrap().remove(0);
    assert_eq!(
        (video.title.as_str(), video.duration),
        ("Spring", Some(465))
    );
}

#[test]
fn opml_there_and_back() {
    let library = library();
    library.subscribe(A, "Tom & \"Jerry\" <3", None).unwrap();
    library.subscribe(B, "Žluťoučký", None).unwrap();
    let text = library.export_opml().unwrap();
    let other = self::library();
    let report = other
        .import_data("subscriptions.opml", text.as_bytes())
        .unwrap();
    assert_eq!(report.format, ImportFormat::Opml);
    assert_eq!((report.subscriptions_added, report.ignored), (2, 0));
    assert_eq!(names(&other), names(&library));

    let reader = format!(
        r#"<?xml version="1.0"?><!DOCTYPE opml [<!ENTITY x "xxxxxxxx">]>
        <opml version="2.0"><body><outline text="Videos">
        <outline type="rss" text="First" xmlUrl="https://www.youtube.com/feeds/videos.xml?channel_id={A}"/>
        <outline type="rss" text="Old" xmlUrl="https://www.youtube.com/feeds/videos.xml?user=blenderfoundation"/>
        <outline type="rss" text="Blog" xmlUrl="https://example.com/feed.xml?channel_id={B}"/>
        </outline></body></opml>"#
    );
    let third = self::library();
    let report = third.import_data("feeds.xml", reader.as_bytes()).unwrap();
    assert_eq!((report.subscriptions_added, report.ignored), (1, 1));
    assert_eq!(report.lookups.len(), 1);
}

#[test]
fn a_backup_brings_everything_back() {
    let old = library();
    old.subscribe(A, "First", Some("https://yt3.ggpht.com/a"))
        .unwrap();
    old.subscribe(B, "Second", None).unwrap();
    let group = old.create_group("News").unwrap();
    old.set_group_channels(group.id, &[B.into()]).unwrap();
    let film = StoredVideo {
        id: "aqz-KE-bpKQ".into(),
        title: "Big Buck Bunny".into(),
        channel_name: Some("Blender".into()),
        duration: Some(635),
        ..Default::default()
    };
    let song = StoredVideo {
        id: "dQw4w9WgXcQ".into(),
        title: "Song".into(),
        thumbnail: "https://lh3.googleusercontent.com/cover=w226-h226".into(),
        music: true,
        ..Default::default()
    };
    let list = old.create_playlist("Films").unwrap();
    old.add_to_playlist(&list.id, &[song.clone(), film.clone()], None)
        .unwrap();
    old.set_liked(&song, true).unwrap();
    old.save_position(&film, 300).unwrap();
    old.add_search("blender").unwrap();
    let text = old.export_json().unwrap();

    let new = library();
    let report = new.import_data("prism-tube.json", text.as_bytes()).unwrap();
    assert_eq!(report.format, ImportFormat::Prism);
    assert_eq!((report.subscriptions_added, report.groups_added), (2, 1));
    assert_eq!((report.playlists_added, report.videos_added), (1, 3));
    assert_eq!(report.history_added, 1);
    // The export of the copy says the same.
    assert_eq!(new.export_json().unwrap(), text);
    assert_eq!(
        new.playlist_videos(LIKED).unwrap()[0].thumbnail,
        song.thumbnail
    );
    assert_eq!(new.resume_position(&film.id).unwrap(), Some(300));

    // Into a library in use: nothing there changes.
    new.save_position(&film, 400).unwrap();
    new.subscribe(A, "Renamed", None).unwrap();
    let again = new.import_data("x", text.as_bytes()).unwrap();
    assert_eq!((again.subscriptions_added, again.history_added), (0, 0));
    assert_eq!(new.resume_position(&film.id).unwrap(), Some(400));
    assert_eq!(names(&new), ["Renamed", "Second"]);

    let empty = library().export_json().unwrap();
    assert!(
        library()
            .import_data("empty.json", empty.as_bytes())
            .is_ok()
    );
}

#[test]
fn a_backup_is_not_trusted() {
    let text = format!(
        r#"{{"format":"prism-tube","version":9,"unknown":[1],
        "subscriptions":[{{"channelId":"{A}","name":"First","avatar":"https://evil.example/a.png","addedAt":99999999999999}},
                         {{"channelId":"' OR 1=1","name":"x","avatar":null,"addedAt":1}}],
        "playlists":[{{"name":"P","videos":[{{"id":"aqz-KE-bpKQ","title":"T","duration":600,"thumbnail":"http://evil.example/i.png"}},{{"id":"../../../x"}}]}}],
        "history":[{{"video":{{"id":"aqz-KE-bpKQ"}},"position":4294967295,"watched":false,"watchedAt":1}}]}}"#
    );
    let library = library();
    let report = library.import_data("x", text.as_bytes()).unwrap();
    assert_eq!((report.subscriptions_added, report.videos_added), (1, 1));
    // Millions of hours into a video of ten minutes.
    assert_eq!(report.history_added, 1);
    assert_eq!(library.resume_position("aqz-KE-bpKQ").unwrap(), None);
    let channel = library.subscriptions().unwrap().remove(0);
    assert_eq!(channel.avatar, None);
    assert!(channel.added_at < 99_999_999_999_999);
    let id = library.playlists().unwrap().last().unwrap().id.clone();
    let picture = library.playlist_videos(&id).unwrap().remove(0).thumbnail;
    assert!(picture.starts_with("https://i.ytimg.com/"), "{picture}");
}

#[test]
fn files_that_are_something_else() {
    let library = library();
    let import = |data: &[u8]| library.import_data("file", data);
    assert!(hint(import(b"")).contains("empty"));
    for data in [
        &b"Dear diary, today nothing happened."[..],
        b"{\"a\": 1}",
        b"[1, 2, 3]",
        b"{not json",
        b"<html><body>Sign in</body></html>",
        b"<opml><body></body></opml>",
        b"name,price\nApple,3\n",
        b"\x89PNG\r\n\x1a\n\x00\x00\xff\xfe",
        &zipped(&[("photo.jpg", "x"), ("table.csv", "a,b\n1,2\n")]),
        b"PK\x05\x06\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0",
    ] {
        assert!(hint(import(data)).contains("Google Takeout"));
    }
    assert!(hint(import(b"PK\x03\x04 broken")).contains("damaged"));
    assert!(hint(import(b"SQLite format 3\0....")).contains("NewPipe"));
    let only_names =
        "Playlist ID,Title,Created\nPLaaaaaaaaaaaaaaaa,Films,2024-01-01T00:00:00+00:00\n";
    assert!(hint(import(only_names.as_bytes())).contains("not their videos"));
    assert!(hint(import(b"{\"format\":\"prism-tube\",\"subscriptions\":3}")).contains("damaged"));
    assert_eq!(
        import(&vec![b'a'; 33 * 1024 * 1024]),
        Err(LibraryError::TooLarge)
    );
    assert!(matches!(
        library.import_file(std::path::Path::new("no such file.csv")),
        Err(LibraryError::Open { .. })
    ));
    assert!(library.subscriptions().unwrap().is_empty());
}

/// Small in the file, gigabytes in the memory.
#[test]
fn files_made_to_fill_the_memory() {
    let library = library();
    let started = std::time::Instant::now();
    let objects = format!("[{}]", vec![r#"{"":0}"#; 4_000_000].join(","));
    let own = format!(
        r#"{{"format":"prism-tube","playlists":[{{"videos":[{}]}}]}}"#,
        vec!["{}"; 4_000_000].join(",")
    );
    let lines = "{\"\":0}\n".repeat(4_000_000);
    let commas = ",".repeat(30_000_000);
    // The quote left open on the first line hid everything behind it.
    let open = format!("{{\"\n{objects}");
    for text in [&objects, &own, &lines, &commas, &open] {
        assert_eq!(
            library.import_data("backup.json", text.as_bytes()),
            Err(LibraryError::TooLarge)
        );
    }
    let list = format!(
        "Video ID,Created\n{}",
        "aqz-KE-bpKQ,2024-01-01T00:00:00+00:00\n".repeat(100_000)
    );
    let names: Vec<String> = (0..4).map(|n| format!("{n}-videos.csv")).collect();
    let files: Vec<(&str, &str)> = names.iter().map(|n| (n.as_str(), list.as_str())).collect();
    assert_eq!(
        library.import_data("takeout.zip", &zipped(&files)),
        Err(LibraryError::TooLarge)
    );
    println!("{:?}", started.elapsed());
}

/// A large library of one person is still fine.
#[test]
fn a_large_backup_is_read() {
    let old = library();
    let videos: Vec<StoredVideo> = (0..20_000)
        .map(|n| StoredVideo {
            id: format!("video{n:06}"),
            title: format!("Video {n}"),
            channel_name: Some("Channel".into()),
            duration: Some(100),
            ..Default::default()
        })
        .collect();
    let list = old.create_playlist("All").unwrap();
    old.add_to_playlist(&list.id, &videos, None).unwrap();
    let text = old.export_json().unwrap();
    let report = library().import_data("b.json", text.as_bytes()).unwrap();
    assert_eq!(report.videos_added, 20_000);
}

#[test]
fn an_archive_that_unpacks_without_end() {
    // Each is 31 MB of zeros packed into a few kilobytes.
    let zeros = "0".repeat(31 * 1024 * 1024);
    let names: Vec<String> = (0..5).map(|n| format!("{n}.csv")).collect();
    let files: Vec<(&str, &str)> = names.iter().map(|n| (n.as_str(), zeros.as_str())).collect();
    let data = zipped(&files);
    assert!(data.len() < 2 * 1024 * 1024);
    assert_eq!(
        library().import_data("bomb.zip", &data),
        Err(LibraryError::TooLarge)
    );
}
