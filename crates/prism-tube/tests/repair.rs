//! A damaged library file: what can still be read is saved, the damaged file stays.

use prism_tube::library::{LibraryState, StoredVideo, file};
use prism_tube::{Library, LibraryError};
use rusqlite::Connection;
use std::path::{Path, PathBuf};

const PAGE: usize = 4096;

fn channel(n: u32) -> String {
    format!("UC{n:022}")
}

fn video(n: u32) -> StoredVideo {
    StoredVideo {
        id: format!("video{n:06}"),
        title: format!("The film number {n} with a name that takes some place"),
        channel_id: Some(channel(n % 300)),
        channel_name: Some("Žlutý Kanál".into()),
        duration: Some(100),
        ..Default::default()
    }
}

const WATCHED: u32 = 2000;
const CHANNELS: u32 = 300;

/// A library of somebody who uses it: many pages of every table.
fn used(dir: &Path) -> PathBuf {
    let path = dir.join("tube.db");
    let library = Library::open(&path).unwrap();
    for n in 0..CHANNELS {
        library
            .subscribe(&channel(n), &format!("Channel {n}"), Some("https://a.cz/"))
            .unwrap();
    }
    let group = library.create_group("Cooking").unwrap();
    let few: Vec<String> = (0..20).map(channel).collect();
    library.set_group_channels(group.id, &few).unwrap();
    drop(library);
    // One transaction instead of thousands.
    let db = Connection::open(&path).unwrap();
    db.execute_batch("BEGIN").unwrap();
    for n in 0..WATCHED {
        let v = video(n);
        db.execute(
            "INSERT INTO videos(id, title, channel_id, channel_name, duration)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![v.id, v.title, v.channel_id, v.channel_name, v.duration],
        )
        .unwrap();
        db.execute(
            "INSERT INTO history(video_id, position, watched, watched_at) VALUES (?1, 50, 0, ?2)",
            rusqlite::params![v.id, 1_700_000_000_000i64 + i64::from(n)],
        )
        .unwrap();
    }
    db.execute_batch("COMMIT").unwrap();
    drop(db);
    let library = Library::open(&path).unwrap();
    let films = library.create_playlist("Films").unwrap();
    let list: Vec<StoredVideo> = (0..500).map(video).collect();
    library.add_to_playlist(&films.id, &list, None).unwrap();
    library.add_search("žluťoučký kůň").unwrap();
    drop(library);
    let db = Connection::open(&path).unwrap();
    db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
        .unwrap();
    path
}

fn number(data: &[u8], at: usize, bytes: usize) -> usize {
    data[at..at + bytes]
        .iter()
        .fold(0, |n, b| (n << 8) | *b as usize)
}

/// The pages of a table or an index: the inner ones and the last ones with the rows.
fn pages(path: &Path, name: &str) -> (Vec<usize>, Vec<usize>) {
    let db = Connection::open(path).unwrap();
    let root: i64 = db
        .query_row(
            "SELECT rootpage FROM sqlite_master WHERE name = ?1",
            [name],
            |r| r.get(0),
        )
        .unwrap();
    let root = usize::try_from(root).unwrap();
    drop(db);
    let data = std::fs::read(path).unwrap();
    let (mut inner, mut last, mut todo) = (Vec::new(), Vec::new(), vec![root]);
    while let Some(page) = todo.pop() {
        let start = (page - 1) * PAGE;
        let head = start + if page == 1 { 100 } else { 0 };
        if matches!(data[head], 2 | 5) {
            inner.push(page);
            for cell in 0..number(&data, head + 3, 2) {
                let at = start + number(&data, head + 12 + cell * 2, 2);
                todo.push(number(&data, at, 4));
            }
            todo.push(number(&data, head + 8, 4));
        } else {
            last.push(page);
        }
    }
    last.sort_unstable();
    (inner, last)
}

fn destroy(path: &Path, pages: &[usize]) {
    let mut data = std::fs::read(path).unwrap();
    for page in pages {
        data[(page - 1) * PAGE..page * PAGE].fill(0xff);
    }
    std::fs::write(path, data).unwrap();
}

fn put_aside(dir: &Path) -> Vec<PathBuf> {
    let files = std::fs::read_dir(dir).unwrap().flatten();
    files
        .map(|f| f.path())
        .filter(|p| p.to_string_lossy().contains("tube.bad-"))
        .filter(|p| p.extension().is_some_and(|e| e == "db"))
        .collect()
}

#[test]
fn a_broken_page_costs_only_what_is_on_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = used(dir.path());
    // Two far from each other: what is between them is fine.
    let leaves = pages(&path, "history").1;
    assert!(leaves.len() > 10);
    destroy(&path, &[leaves[3], leaves[leaves.len() - 3]]);
    let damaged = std::fs::read(&path).unwrap();

    // It opens, and only the history is out of order.
    let library = Library::open_or_temporary(&path).unwrap();
    assert_eq!(library.state(), LibraryState::Saved);
    assert!(matches!(
        library.history(None, 0, 9999),
        Err(LibraryError::Damaged { .. })
    ));
    assert_eq!(library.mend(), Ok(true));
    assert_eq!(library.state(), LibraryState::Repaired { whole: false });
    let seen = library.history(None, 0, 9999).unwrap().len();
    let on_a_page = WATCHED as usize / leaves.len();
    assert!(seen < WATCHED as usize);
    assert!(seen > WATCHED as usize - 4 * on_a_page, "{seen}");
    assert_eq!(library.subscriptions().unwrap().len(), CHANNELS as usize);
    let playlists = library.playlists().unwrap();
    let films = playlists.iter().find(|p| p.name == "Films").unwrap();
    assert_eq!(library.playlist_videos(&films.id).unwrap().len(), 500);
    assert_eq!(library.groups().unwrap()[0].channel_ids.len(), 20);
    assert_eq!(library.searches(None, 9).unwrap(), ["žluťoučký kůň"]);
    // Nothing more to do, and the library works.
    assert_eq!(library.mend(), Ok(false));
    library.subscribe(&channel(999), "New", None).unwrap();
    drop(library);

    let kept = put_aside(dir.path());
    assert_eq!(kept.len(), 1);
    assert!(
        std::fs::read(&kept[0]).unwrap() == damaged,
        "kept as it was"
    );
    // Every start says it until the user knows.
    let library = Library::open_or_temporary(&path).unwrap();
    assert_eq!(library.state(), LibraryState::Repaired { whole: false });
    assert_eq!(library.subscriptions().unwrap().len(), 301);
    library.told().unwrap();
    drop(library);
    let library = Library::open_or_temporary(&path).unwrap();
    assert_eq!(library.state(), LibraryState::Saved);
}

/// The rows are all there, only the way to them is broken.
#[test]
fn a_broken_index_loses_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = used(dir.path());
    destroy(&path, &pages(&path, "history_time").1[1..3]);
    let library = Library::open_or_temporary(&path).unwrap();
    assert_eq!(library.mend(), Ok(true));
    assert_eq!(library.state(), LibraryState::Repaired { whole: true });
    let seen = library.history(None, 0, 9999).unwrap();
    assert_eq!(seen.len(), WATCHED as usize);
    assert_eq!(seen[0].video.title, video(WATCHED - 1).title);
}

/// SQLite keeps the ids in an index too. YouTube knows the rest.
#[test]
fn names_that_are_lost_are_asked_for_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = used(dir.path());
    let mut broken = pages(&path, "videos").0;
    broken.extend(pages(&path, "subscriptions").1.iter().take(1));
    destroy(&path, &broken);
    let library = Library::open_or_temporary(&path).unwrap();
    assert_eq!(library.mend(), Ok(true));
    assert_eq!(library.subscriptions().unwrap().len(), CHANNELS as usize);
    assert!(!library.channels_without_picture(1).unwrap().is_empty());
    let playlists = library.playlists().unwrap();
    let films = playlists.iter().find(|p| p.name == "Films").unwrap();
    let list = library.playlist_videos(&films.id).unwrap();
    assert_eq!(list.len(), 500, "the list has its videos");
    assert_eq!(list[7].id, video(7).id, "in their order");
    assert!(!library.videos_without_title(1).unwrap().is_empty());
    assert_eq!(
        library.history(None, 0, 9999).unwrap().len(),
        WATCHED as usize
    );
}

#[test]
fn a_file_cut_in_half() {
    let dir = tempfile::tempdir().unwrap();
    let path = used(dir.path());
    let data = std::fs::read(&path).unwrap();
    std::fs::write(&path, &data[..data.len() / PAGE / 2 * PAGE]).unwrap();
    let library = Library::open_or_temporary(&path).unwrap();
    library.mend().unwrap();
    assert_eq!(library.state(), LibraryState::Repaired { whole: false });
    assert!(library.subscriptions().unwrap().len() > 200);
    assert!(library.history(None, 0, 9999).unwrap().len() > 200);
}

/// The app is killed while it repairs: before the damaged file moved, or right after it.
#[test]
fn a_repair_can_be_interrupted() {
    let dir = tempfile::tempdir().unwrap();
    let path = used(dir.path());
    let fresh = dir.path().join("tube.new.db");
    let good = std::fs::read(&path).unwrap();
    std::fs::write(&fresh, "half of a file").unwrap();
    destroy(&path, &pages(&path, "history").1[2..3]);
    let library = Library::open_or_temporary(&path).unwrap();
    assert_eq!(library.mend(), Ok(true));
    assert!(!fresh.exists());
    drop(library);

    std::fs::rename(&path, dir.path().join("tube.bad-1.db")).unwrap();
    std::fs::write(&fresh, &good).unwrap();
    // Changes of the damaged file must not get into the new one.
    std::fs::write(dir.path().join("tube.db-wal"), vec![7u8; 9000]).unwrap();
    let library = Library::open_or_temporary(&path).unwrap();
    assert_eq!(
        library.history(None, 0, 9999).unwrap().len(),
        WATCHED as usize
    );
    assert!(!fresh.exists());
}

/// Whatever is broken, the app gets a library that works, and no nonsense in it.
#[test]
fn any_damage_ends_with_a_library_that_works() {
    let dir = tempfile::tempdir().unwrap();
    let good = std::fs::read(used(dir.path())).unwrap();
    let mut random = 0x2545_F491_4F6C_DD1Du64;
    let mut next = |below: usize| {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        (random % below as u64) as usize
    };
    let mut saved = 0;
    for round in 0..60 {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tube.db");
        let mut data = good.clone();
        for _ in 0..=round % 5 {
            let (start, len) = (next(data.len()), 1 + next(3 * PAGE));
            for byte in data.iter_mut().skip(start).take(len) {
                *byte = next(256) as u8;
            }
        }
        std::fs::write(&path, data).unwrap();
        let library = Library::open_or_temporary(&path).unwrap();
        library.mend().unwrap();
        assert!(!matches!(library.state(), LibraryState::Temporary { .. }));
        assert!(file::is_healthy(&path), "round {round}");
        for p in library.playlists().unwrap() {
            library.playlist_videos(&p.id).unwrap();
        }
        library.groups().unwrap();
        library.saved_feed().unwrap();
        library.searches(None, 9).unwrap();
        library.save_position(&video(1), 10).unwrap();
        saved += library.subscriptions().unwrap().len();
        saved += library.history(None, 0, 9999).unwrap().len();
    }
    let all = 60 * (WATCHED + CHANNELS) as usize;
    assert!(saved > all * 9 / 10, "{saved} of {all}");
}

/// Cleared while the file couldn't be opened: it's done before anything of it is shown.
#[test]
fn a_wish_to_clear_waits_for_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = used(dir.path());
    let hidden = dir.path().join("hidden.db");
    let hide = || {
        std::fs::rename(&path, &hidden).unwrap();
        std::fs::create_dir(&path).unwrap();
    };
    let show = || {
        std::fs::remove_dir(&path).unwrap();
        std::fs::rename(&hidden, &path).unwrap();
    };
    hide();
    let library = Library::open_or_temporary(&path).unwrap();
    library.save_position(&video(1), 10).unwrap();
    library.clear_history().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(5));
    library.save_position(&video(9000), 10).unwrap();
    show();
    assert_eq!(library.reopen(), Ok(true));
    let left = library.history(None, 0, 9999).unwrap();
    assert_eq!(left.len(), 1, "only what was watched after it");
    assert_eq!(left[0].video.id, video(9000).id);
    assert_eq!(library.searches(None, 9).unwrap().len(), 1);
    drop(library);

    // The same when the app ends meanwhile, and it's done only once.
    hide();
    let library = Library::open_or_temporary(&path).unwrap();
    library.clear_searches().unwrap();
    drop(library);
    show();
    let library = Library::open(&path).unwrap();
    assert!(library.searches(None, 9).unwrap().is_empty());
    assert_eq!(library.history(None, 0, 9).unwrap().len(), 1);
    library.add_search("later").unwrap();
    drop(library);
    let library = Library::open(&path).unwrap();
    assert_eq!(library.searches(None, 9).unwrap(), ["later"]);
}

/// What was cleared isn't in the copy of a damaged file either.
#[test]
fn clearing_takes_the_damaged_copies_too() {
    let dir = tempfile::tempdir().unwrap();
    let path = used(dir.path());
    destroy(&path, &pages(&path, "history").1[2..3]);
    let library = Library::open_or_temporary(&path).unwrap();
    assert_eq!(library.mend(), Ok(true));
    assert_eq!(put_aside(dir.path()).len(), 1);
    library.clear_history().unwrap();
    let mut files = std::fs::read_dir(dir.path()).unwrap().flatten();
    assert!(!files.any(|f| f.file_name().to_string_lossy().contains("bad")));
}

/// The first page says where all the others are. Prism knows where it puts them.
#[test]
fn the_first_page_is_lost() {
    let dir = tempfile::tempdir().unwrap();
    let path = used(dir.path());
    destroy(&path, &[1]);
    let library = Library::open_or_temporary(&path).unwrap();
    assert_eq!(library.state(), LibraryState::Repaired { whole: false });
    assert_eq!(library.subscriptions().unwrap().len(), CHANNELS as usize);
    let seen = library.history(None, 0, 9999).unwrap();
    assert_eq!(seen.len(), WATCHED as usize);
    let playlists = library.playlists().unwrap();
    let films = playlists.iter().find(|p| p.name == "Films").unwrap();
    assert_eq!(library.playlist_videos(&films.id).unwrap().len(), 500);
    let mut files = std::fs::read_dir(dir.path()).unwrap().flatten();
    assert!(!files.any(|f| f.file_name().to_string_lossy().contains("copy")));
}

/// An app that was killed leaves its last changes next to the file. They count too.
#[test]
fn changes_next_to_a_lost_file_are_saved() {
    for young in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tube.db");
        if !young {
            used(dir.path());
        }
        let library = Library::open(&path).unwrap();
        library.subscribe(&channel(777), "Last", None).unwrap();
        // As it lies there while the app runs.
        let other = tempfile::tempdir().unwrap();
        let copy = other.path().join("tube.db");
        let wal = |p: &Path| p.with_file_name("tube.db-wal");
        std::fs::copy(&path, &copy).unwrap();
        std::fs::copy(wal(&path), wal(&copy)).unwrap();
        drop(library);
        if young {
            std::fs::write(&copy, "").unwrap();
        } else {
            destroy(&copy, &[1]);
        }
        let library = Library::open_or_temporary(&copy).unwrap();
        assert_eq!(library.state(), LibraryState::Repaired { whole: false });
        let saved = library.subscriptions().unwrap();
        assert!(saved.iter().any(|s| s.name == "Last"));
        let all = if young { 1 } else { CHANNELS as usize + 1 };
        assert_eq!(saved.len(), all);
    }
}
