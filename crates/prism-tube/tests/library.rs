//! The library on the device through its public interface.

use prism_tube::library::{LIKED, LibraryState, LocalPlaylistKind, StoredVideo, WATCH_LATER};
use prism_tube::{Library, LibraryError, VideoItem};

const A: &str = "UCaaaaaaaaaaaaaaaaaaaaaa";
const B: &str = "UCbbbbbbbbbbbbbbbbbbbbbb";

fn video(id: &str, title: &str, duration: Option<u32>) -> StoredVideo {
    StoredVideo {
        id: id.into(),
        title: title.into(),
        channel_id: Some(A.into()),
        channel_name: Some("Žlutý Kanál".into()),
        duration,
        ..Default::default()
    }
}

/// "video000001"…
fn numbered(n: u32) -> StoredVideo {
    video(&format!("video{n:06}"), &format!("Video {n}"), Some(100))
}

fn ids(list: Vec<StoredVideo>) -> Vec<String> {
    list.into_iter().map(|v| v.id).collect()
}

#[test]
fn everything_is_there_after_opening_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("new folder/tube.db");
    {
        let library = Library::open(&path).unwrap();
        library.subscribe(A, "Channel", None).unwrap();
        library.save_position(&numbered(1), 40).unwrap();
        library.add_search("blender").unwrap();
        library.create_playlist("Films").unwrap();
    }
    let library = Library::open(&path).unwrap();
    assert_eq!(library.subscriptions().unwrap()[0].name, "Channel");
    assert_eq!(library.resume_position("video000001").unwrap(), Some(40));
    assert_eq!(library.searches(None, 10).unwrap(), ["blender"]);
    assert_eq!(library.playlists().unwrap().len(), 3);
}

#[test]
fn a_file_that_is_not_a_library() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tube.db");
    std::fs::write(
        &path,
        "This is no database, just a long enough text.".repeat(100),
    )
    .unwrap();
    assert!(matches!(
        Library::open(&path),
        Err(LibraryError::Damaged { .. })
    ));
}

/// Files in the folder that are copies of a damaged library.
fn put_aside(dir: &std::path::Path) -> usize {
    let files = std::fs::read_dir(dir).unwrap().flatten();
    files
        .filter(|f| f.file_name().to_string_lossy().starts_with("tube.bad-"))
        .count()
}

#[test]
fn a_damaged_library_makes_room_for_a_new_one() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tube.db");
    for n in 1..=2 {
        std::fs::write(&path, format!("no database {n} ").repeat(500)).unwrap();
        let library = Library::open_or_temporary(&path).unwrap();
        assert_eq!(library.state(), LibraryState::StartedOver);
        assert_eq!(put_aside(dir.path()), n, "every damaged one is kept");
        library.create_playlist("One").unwrap();
    }
    // Said at every start until the user knows it.
    let library = Library::open_or_temporary(&path).unwrap();
    assert_eq!(library.state(), LibraryState::StartedOver);
    library.told().unwrap();
    drop(library);
    let library = Library::open_or_temporary(&path).unwrap();
    assert_eq!(library.state(), LibraryState::Saved);
    assert_eq!(library.playlists().unwrap().len(), 3);
}

/// Damage in the table with the mark about a new file costs nothing but the mark.
#[test]
fn a_broken_mark_leaves_the_library_alone() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tube.db");
    Library::open(&path)
        .unwrap()
        .create_playlist("One")
        .unwrap();
    let pages: Vec<u32> = {
        let db = rusqlite::Connection::open(&path).unwrap();
        db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)").unwrap();
        let mut query = db
            .prepare("SELECT rootpage FROM sqlite_master WHERE tbl_name = 'kept'")
            .unwrap();
        let rows = query.query_map([], |r| r.get(0)).unwrap();
        rows.collect::<Result<_, _>>().unwrap()
    };
    assert_eq!(pages.len(), 2);
    let mut data = std::fs::read(&path).unwrap();
    for page in pages.into_iter().map(|p| p as usize) {
        data[(page - 1) * 4096..page * 4096].fill(0xff);
    }
    std::fs::write(&path, data).unwrap();
    let library = Library::open_or_temporary(&path).unwrap();
    assert!(library.saved_feed().is_err(), "the table is damaged");
    assert_eq!(library.state(), LibraryState::Saved);
    assert!(library.playlists().unwrap().iter().any(|l| l.name == "One"));
}

/// The app looks after the file by itself while the user taps "Try again".
#[test]
fn a_file_opened_again_from_all_sides_at_once() {
    for damaged in [true, false].repeat(15) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tube.db");
        std::fs::create_dir(&path).unwrap();
        let library = Library::open_or_temporary(&path).unwrap();
        library.create_playlist("Meanwhile").unwrap();
        std::fs::remove_dir(&path).unwrap();
        if damaged {
            std::fs::write(&path, "no database ".repeat(500)).unwrap();
        }
        let start = std::sync::Barrier::new(8);
        let answers: Vec<_> = std::thread::scope(|s| {
            let calls: Vec<_> = (0..8)
                .map(|_| {
                    s.spawn(|| {
                        start.wait();
                        library.reopen()
                    })
                })
                .collect();
            calls.into_iter().map(|c| c.join().unwrap()).collect()
        });
        let back = answers.iter().filter(|a| **a == Ok(true)).count();
        assert_eq!(back, 1, "{answers:?}");
        assert!(answers.iter().all(Result::is_ok), "{answers:?}");
        let state = library.state();
        assert_eq!(state == LibraryState::StartedOver, damaged, "{state:?}");
        assert_eq!(put_aside(dir.path()), usize::from(damaged));
        drop(library);
        // It really was the file, and not one somebody put aside meanwhile.
        let lists = Library::open(&path).unwrap().playlists().unwrap();
        assert!(lists.iter().any(|l| l.name == "Meanwhile"));
    }
}

/// Something else than damage: the file is left alone, the app goes on, and once the file opens,
/// everything is in it.
#[test]
fn a_healthy_library_that_does_not_open_is_never_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tube.db");
    let film = numbered(1);
    {
        let library = Library::open(&path).unwrap();
        library.subscribe(A, "Channel", None).unwrap();
        library.save_position(&film, 10).unwrap();
        library.create_playlist("Films").unwrap();
    }
    let hidden = dir.path().join("hidden.db");
    std::fs::rename(&path, &hidden).unwrap();
    // A folder in its place: SQLite can't open it, like a file the phone keeps locked.
    std::fs::create_dir(&path).unwrap();
    let library = Library::open_or_temporary(&path).unwrap();
    assert_eq!(library.state(), LibraryState::Temporary { no_space: false });
    assert!(library.subscriptions().unwrap().is_empty());
    assert!(library.reopen().is_err());
    assert_eq!(put_aside(dir.path()), 0);

    std::thread::sleep(std::time::Duration::from_millis(5));
    library.save_position(&film, 40).unwrap();
    library.subscribe(B, "New", None).unwrap();
    library.set_liked(&film, true).unwrap();
    library.add_search("blender").unwrap();
    let file = r#"{"subscriptions":[{"url":"https://www.youtube.com/@name","name":"N"}]}"#;
    library.import_data("s.json", file.as_bytes()).unwrap();

    std::fs::remove_dir(&path).unwrap();
    std::fs::rename(&hidden, &path).unwrap();
    assert_eq!(library.reopen(), Ok(true));
    assert_eq!(library.reopen(), Ok(false));
    assert_eq!(library.state(), LibraryState::Saved);
    drop(library);
    let library = Library::open(&path).unwrap();
    assert_eq!(library.subscriptions().unwrap().len(), 2);
    assert_eq!(library.resume_position(&film.id).unwrap(), Some(40));
    assert!(library.is_liked(&film.id).unwrap());
    assert_eq!(library.playlists().unwrap().len(), 3);
    assert_eq!(library.searches(None, 5).unwrap(), ["blender"]);
    assert_eq!(library.lookups_left().unwrap(), 1);
}

/// A lock of another program, for example a backup, isn't damage either.
#[test]
fn a_locked_library_is_not_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tube.db");
    Library::open(&path)
        .unwrap()
        .subscribe(A, "Channel", None)
        .unwrap();
    let other = rusqlite::Connection::open(&path).unwrap();
    other
        .execute_batch("PRAGMA locking_mode=EXCLUSIVE; BEGIN EXCLUSIVE; DELETE FROM searches;")
        .unwrap();
    let library = Library::open_or_temporary(&path).unwrap();
    assert_eq!(library.state(), LibraryState::Temporary { no_space: false });
    assert_eq!(put_aside(dir.path()), 0);
    other.execute_batch("ROLLBACK").unwrap();
    drop(other);
    assert_eq!(library.reopen(), Ok(true));
    assert!(library.is_subscribed(A).unwrap());
}

#[test]
fn subscriptions() {
    let library = Library::open_in_memory().unwrap();
    assert!(library.subscribe(A, " Žába ", None).unwrap());
    assert!(
        library
            .subscribe(B, "zebra", Some("https://yt3.ggpht.com/b"))
            .unwrap()
    );
    assert!(library.is_subscribed(A).unwrap());
    // Again: only the news about it are saved.
    assert!(!library.subscribe(B, "Alfa", None).unwrap());
    let list = library.subscriptions().unwrap();
    let names: Vec<&str> = list.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["Alfa", "Žába"]);
    assert_eq!(list[0].avatar.as_deref(), Some("https://yt3.ggpht.com/b"));
    assert!(!library.subscribe("@handle", "No id", None).unwrap());
    assert!(library.unsubscribe(B).unwrap());
    assert!(!library.unsubscribe(B).unwrap());
    assert!(!library.is_subscribed(B).unwrap());
}

#[test]
fn groups_of_channels() {
    let library = Library::open_in_memory().unwrap();
    library.subscribe(A, "A", None).unwrap();
    library.subscribe(B, "B", None).unwrap();
    let news = library.create_group(" Zprávy ").unwrap();
    assert_eq!(news.name, "Zprávy");
    assert_eq!(library.create_group("ZPRÁVY"), Err(LibraryError::NameTaken));
    assert_eq!(library.create_group(" \n "), Err(LibraryError::EmptyName));
    // The second isn't subscribed.
    let channels = [B.to_string(), "UCcccccccccccccccccccccc".into(), A.into()];
    library.set_group_channels(news.id, &channels).unwrap();
    assert_eq!(library.groups().unwrap()[0].channel_ids, [B, A]);
    library.unsubscribe(B).unwrap();
    assert_eq!(library.groups().unwrap()[0].channel_ids, [A]);
    library.rename_group(news.id, "zprávy").unwrap();
    library.delete_group(news.id).unwrap();
    assert!(library.groups().unwrap().is_empty());
    assert!(library.is_subscribed(A).unwrap());
    assert_eq!(
        library.set_group_channels(news.id, &[]),
        Err(LibraryError::NoSuchGroup)
    );
    assert_eq!(library.delete_group(7), Err(LibraryError::NoSuchGroup));
}

#[test]
fn history_and_where_to_go_on() {
    let library = Library::open_in_memory().unwrap();
    let long = video("long0000001", "Dlouhý film", Some(6000));
    library.save_position(&long, 3).unwrap();
    assert_eq!(library.resume_position(&long.id).unwrap(), None, "opened");
    library.save_position(&long, 1500).unwrap();
    assert_eq!(library.resume_position(&long.id).unwrap(), Some(1500));
    assert!(!library.history(None, 0, 10).unwrap()[0].watched);
    // The credits.
    library.save_position(&long, 5985).unwrap();
    assert_eq!(library.resume_position(&long.id).unwrap(), None);
    // Seen once stays seen, even when watching starts again.
    library.save_position(&long, 700).unwrap();
    let entry = library.history(None, 0, 10).unwrap().remove(0);
    assert!(entry.watched);
    assert_eq!(library.resume_position(&long.id).unwrap(), Some(700));

    // Without a known length it's never finished by itself.
    let live = video("live0000001", "Stream", None);
    library.save_position(&live, 90_000).unwrap();
    assert_eq!(library.resume_position(&live.id).unwrap(), Some(90_000));

    let found = |text: &str| library.history(Some(text), 0, 10).unwrap().len();
    assert_eq!(found("DLOUHÝ"), 1);
    assert_eq!(found("žlutý"), 2);
    assert_eq!(found("nothing"), 0);
    assert_eq!(library.history(None, 1, 10).unwrap().len(), 1);

    let progress = library
        .progress(&["unknown0001".into(), long.id.clone()])
        .unwrap();
    assert_eq!(progress.len(), 1);
    assert_eq!(
        (progress[0].position, progress[0].duration),
        (700, Some(6000))
    );

    library.set_watched(&long, false).unwrap();
    assert!(!library.progress(std::slice::from_ref(&long.id)).unwrap()[0].watched);
    assert!(library.remove_from_history(&live.id).unwrap());
    assert!(!library.remove_from_history(&live.id).unwrap());
    library.clear_history().unwrap();
    assert!(library.history(None, 0, 10).unwrap().is_empty());
}

#[test]
fn seeds_for_recommendations() {
    let library = Library::open_in_memory().unwrap();
    for (n, position) in [(1, 50), (2, 4), (3, 60)] {
        library.save_position(&numbered(n), position).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(3));
    }
    library.set_watched(&numbered(4), true).unwrap();
    let seeds = library.recommendation_seeds(2).unwrap();
    assert_eq!(seeds, ["video000004", "video000003"]);
    assert_eq!(library.recommendation_seeds(9).unwrap().len(), 3);
}

#[test]
fn searches() {
    let library = Library::open_in_memory().unwrap();
    for text in [
        "blender",
        "Ústí nad Labem",
        " blender studio ",
        "",
        "blender",
    ] {
        library.add_search(text).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(3));
    }
    assert_eq!(
        library.searches(None, 10).unwrap(),
        ["blender", "blender studio", "Ústí nad Labem"]
    );
    assert_eq!(
        library.searches(Some("ús"), 10).unwrap(),
        ["Ústí nad Labem"]
    );
    assert_eq!(library.searches(None, 1).unwrap(), ["blender"]);
    library.remove_search("blender").unwrap();
    assert_eq!(library.searches(Some("blender"), 9).unwrap().len(), 1);
    library.clear_searches().unwrap();
    assert!(library.searches(None, 10).unwrap().is_empty());
}

#[test]
fn own_playlists() {
    let library = Library::open_in_memory().unwrap();
    let list = library.create_playlist("Films").unwrap();
    assert_eq!(list.kind, LocalPlaylistKind::Own);
    let videos: Vec<StoredVideo> = (1..=4).map(numbered).collect();
    assert_eq!(library.add_to_playlist(&list.id, &videos, None), Ok(4));
    // Known ones stay in place, new ones go where they should.
    let more = [numbered(2), numbered(5)];
    assert_eq!(library.add_to_playlist(&list.id, &more, Some(1)), Ok(1));
    let order = || {
        let videos = library.playlist_videos(&list.id).unwrap();
        videos
            .iter()
            .map(|v| v.id[10..].parse().unwrap())
            .collect::<Vec<u32>>()
    };
    assert_eq!(order(), [1, 5, 2, 3, 4]);
    library
        .move_in_playlist(&list.id, "video000004", 0)
        .unwrap();
    assert_eq!(order(), [4, 1, 5, 2, 3]);
    library
        .move_in_playlist(&list.id, "video000004", 99)
        .unwrap();
    assert_eq!(order(), [1, 5, 2, 3, 4]);
    let gone = ["video000005".to_string(), "unknown0001".into()];
    assert_eq!(library.remove_from_playlist(&list.id, &gone), Ok(1));
    library
        .move_in_playlist(&list.id, "video000001", 2)
        .unwrap();
    assert_eq!(order(), [2, 3, 1, 4]);

    let list = library.playlist(&list.id).unwrap();
    assert_eq!((list.count, list.duration), (4, 400));
    assert_eq!(list.thumbnails.len(), 3);
    assert!(list.thumbnails[0].contains("video000002"));
    library.rename_playlist(&list.id, "Movies").unwrap();
    assert_eq!(library.playlist(&list.id).unwrap().name, "Movies");
    assert_eq!(
        library.rename_playlist(&list.id, ""),
        Err(LibraryError::EmptyName)
    );
}

#[test]
fn a_deleted_playlist_comes_back() {
    let library = Library::open_in_memory().unwrap();
    let list = library.create_playlist("Films").unwrap();
    library
        .add_to_playlist(&list.id, &[numbered(1)], None)
        .unwrap();
    library.delete_playlist(&list.id).unwrap();
    assert_eq!(library.playlists().unwrap().len(), 2);
    assert_eq!(
        library.playlist_videos(&list.id),
        Err(LibraryError::NoSuchPlaylist)
    );
    assert!(library.playlists_with("video000001").unwrap().is_empty());
    // Clearing the history in between must not take its videos.
    library.clear_history().unwrap();
    library.restore_playlist(&list.id).unwrap();
    let videos = library.playlist_videos(&list.id).unwrap();
    assert_eq!(videos[0].title, "Video 1");
    // A new one never gets the id of an old one.
    let other = library.create_playlist("Films").unwrap();
    assert_ne!(other.id, list.id);
}

#[test]
fn built_in_playlists() {
    let library = Library::open_in_memory().unwrap();
    let lists = library.playlists().unwrap();
    let kinds: Vec<LocalPlaylistKind> = lists.iter().map(|p| p.kind).collect();
    assert_eq!(
        kinds,
        [LocalPlaylistKind::WatchLater, LocalPlaylistKind::Liked]
    );
    assert_eq!(
        library.delete_playlist(WATCH_LATER),
        Err(LibraryError::BuiltIn)
    );
    assert_eq!(
        library.rename_playlist(LIKED, "x"),
        Err(LibraryError::BuiltIn)
    );
    library.set_liked(&numbered(1), true).unwrap();
    library.set_liked(&numbered(2), true).unwrap();
    library.set_liked(&numbered(2), true).unwrap();
    assert!(library.is_liked("video000002").unwrap());
    let liked = ids(library.playlist_videos(LIKED).unwrap());
    assert_eq!(liked, ["video000002", "video000001"]);
    library
        .add_to_playlist(WATCH_LATER, &[numbered(2)], None)
        .unwrap();
    let mut with = library.playlists_with("video000002").unwrap();
    with.sort();
    assert_eq!(with, [LIKED, WATCH_LATER]);
    library.set_liked(&numbered(2), false).unwrap();
    assert!(!library.is_liked("video000002").unwrap());
}

#[test]
fn titles_filled_in_later() {
    let library = Library::open_in_memory().unwrap();
    let bare = StoredVideo {
        id: "video000001".into(),
        ..Default::default()
    };
    library
        .add_to_playlist(WATCH_LATER, std::slice::from_ref(&bare), None)
        .unwrap();
    assert_eq!(
        library.videos_without_title(10).unwrap(),
        std::slice::from_ref(&bare.id)
    );
    library.update_videos(&[numbered(1), numbered(2)]).unwrap();
    assert!(library.videos_without_title(10).unwrap().is_empty());
    let saved = library.playlist_videos(WATCH_LATER).unwrap().remove(0);
    assert_eq!(
        (saved.title.as_str(), saved.duration),
        ("Video 1", Some(100))
    );
    // Knowing less later takes nothing away.
    library.save_position(&bare, 30).unwrap();
    let saved = library.playlist_videos(WATCH_LATER).unwrap().remove(0);
    assert_eq!(saved.title, "Video 1");
}

#[test]
fn the_last_feed() {
    let library = Library::open_in_memory().unwrap();
    assert!(library.saved_feed().unwrap().is_empty());
    let videos = vec![VideoItem {
        id: "video000001".into(),
        title: "New".into(),
        published_at: Some(5),
        ..Default::default()
    }];
    library.save_feed(&videos).unwrap();
    assert_eq!(library.saved_feed().unwrap(), videos);
}

/// The channel's videos leave the saved feed at once, not with the next refresh.
#[test]
fn an_unsubscribed_channel_leaves_the_feed() {
    let dir = tempfile::tempdir().unwrap();
    let library = Library::open(&dir.path().join("tube.db")).unwrap();
    let (one, two) = (format!("UC{:022}", 1), format!("UC{:022}", 2));
    let video = |id: &str, channel: Option<&str>| prism_tube::VideoItem {
        id: id.into(),
        channel: Some(prism_tube::ChannelRef {
            id: channel.map(String::from),
            ..Default::default()
        }),
        ..Default::default()
    };
    library.subscribe(&one, "One", None).unwrap();
    library.subscribe(&two, "Two", None).unwrap();
    let feed = [
        video("a", Some(one.as_str())),
        video("b", Some(two.as_str())),
        video("c", None),
    ];
    library.save_feed(&feed).unwrap();
    let ids = || -> Vec<String> {
        let feed = library.saved_feed().unwrap();
        feed.into_iter().map(|v| v.id).collect()
    };
    assert_eq!(ids(), ["a", "b", "c"]);
    library.unsubscribe(&one).unwrap();
    assert_eq!(ids(), ["b", "c"]);
}
