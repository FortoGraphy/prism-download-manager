//! Torrents in the download list, with a session that never touches the network: the data a
//! test needs is on disk already (or isn't, and the torrent waits).

use super::*;
use jobs::TorrentPriority;
use prism_torrent::{TorrentEngine, TorrentSource};
use sha1::{Digest, Sha1};
use std::time::Duration;

const PIECE: usize = 16 * 1024;

fn contents(seed: u8, len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| (i as u8).wrapping_mul(31) ^ seed)
        .collect()
}

/// A `.torrent` named `name` with several files (name, contents), or one named like itself.
fn torrent(name: &str, files: &[(&str, Vec<u8>)]) -> TorrentSource {
    let bstr = |s: &str| format!("{}:{s}", s.len()).into_bytes();
    let data: Vec<u8> = files.iter().flat_map(|(_, d)| d.clone()).collect();
    let mut info = b"d".to_vec();
    if let [(_, only)] = files {
        info.extend(format!("6:lengthi{}e", only.len()).into_bytes());
    } else {
        info.extend(b"5:filesl");
        for (file, d) in files {
            info.extend(format!("d6:lengthi{}e4:pathl", d.len()).into_bytes());
            info.extend(bstr(file));
            info.extend(b"ee");
        }
        info.push(b'e');
    }
    info.extend(b"4:name");
    info.extend(bstr(name));
    info.extend(format!("12:piece lengthi{PIECE}e6:pieces").into_bytes());
    let pieces: Vec<u8> = data
        .chunks(PIECE)
        .flat_map(|c| Sha1::digest(c).to_vec())
        .collect();
    info.extend(format!("{}:", pieces.len()).into_bytes());
    info.extend(pieces);
    info.push(b'e');
    let mut t = b"d4:info".to_vec();
    t.extend(info);
    t.push(b'e');
    TorrentSource::File(t)
}

struct Setup {
    dir: tempfile::TempDir,
    core: Core,
}

impl Setup {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let core = Core::start(CoreOptions {
            data_dir: dir.path().join("data"),
            ipc: false,
            clipboard: false,
        })
        .await
        .unwrap();
        core.update_settings(&serde_json::json!({
            "downloads": {"defaultDir": dir.path().join("dl"), "useCategoryFolders": false,
                          "maxSimultaneous": 0},
            "general": {"showCaptureDialog": false, "useTrash": true},
            "antivirus": {"enabled": false},
        }))
        .unwrap();
        let keep = core.torrents_to_keep();
        let engine = TorrentEngine::start_offline_saved(
            &dir.path().join("session"),
            dir.path().join("dl"),
            &keep,
        )
        .await
        .unwrap();
        assert!(core.0.torrent.set(engine).is_ok());
        Setup { dir, core }
    }

    fn dl(&self) -> PathBuf {
        self.dir.path().join("dl")
    }

    fn write(&self, path: &str, data: &[u8]) {
        let p = self.dl().join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, data).unwrap();
    }

    fn add(&self, source: &TorrentSource, name: &str, only: Option<Vec<usize>>) -> String {
        self.core
            .add_torrent(
                source.clone(),
                name.into(),
                None,
                only,
                Some(self.dl()),
                None,
                StartMode::Now,
            )
            .unwrap()
            .id
    }

    fn managed(&self, hash: &str) -> bool {
        self.core.0.torrent.get().unwrap().is_managed(hash)
    }

    fn saved(&self, hash: &str) -> bool {
        std::fs::read_to_string(self.dir.path().join("session/session.json"))
            .unwrap_or_default()
            .contains(hash)
    }

    async fn until(&self, what: &str, done: impl Fn(&Core) -> bool) {
        for _ in 0..300 {
            if done(&self.core) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let items: Vec<_> = self.core.0.state.lock().items.values().cloned().collect();
        panic!("{what}: {items:?}");
    }

    async fn completed(&self, id: &str) {
        self.until("not completed", |c| {
            c.item(id).is_some_and(|i| i.status == Status::Completed)
        })
        .await;
    }
}

/// What a running download has so far.
fn received(core: &Core, id: &str) -> u64 {
    let progress = core.item_details(id).and_then(|d| d.progress);
    progress.map_or(0, |p| p.downloaded)
}

fn hash_of(core: &Core, id: &str) -> Option<String> {
    jobs::torrent_hash(&core.item(id)?)
}

/// #434: torrents started at the same moment were all tied to one of them. Rows a Prism up to
/// 1.4.1 mixed up find their own torrent again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn torrents_added_at_once_keep_their_own_identity() {
    let s = Setup::new().await;
    let sources: Vec<TorrentSource> = (0..12u8)
        .map(|i| torrent(&format!("t{i}.bin"), &[("", contents(i, 2 * PIECE))]))
        .collect();
    let ids: Vec<String> = sources
        .iter()
        .enumerate()
        .map(|(i, t)| s.add(t, &format!("t{i}.bin"), None))
        .collect();
    s.until("a row without a torrent", |c| {
        ids.iter().all(|id| hash_of(c, id).is_some())
    })
    .await;
    for (id, source) in ids.iter().zip(&sources) {
        assert_eq!(hash_of(&s.core, id), source.info_hash());
        assert!(s.managed(&source.info_hash().unwrap()));
    }

    // Mixed up by an older version: the second row notes the first one's torrent.
    let (first, second) = (&ids[0], &ids[1]);
    s.core.pause_items(std::slice::from_ref(second));
    s.until("not paused", |c| {
        c.item(second).unwrap().status == Status::Paused
            && !c.0.state.lock().jobs.contains_key(second)
    })
    .await;
    let wrong = hash_of(&s.core, first).unwrap();
    s.core.with_item(second, |i| {
        i.request.as_mut().unwrap()["infoHash"] = serde_json::json!(wrong)
    });
    s.core.start_items(std::slice::from_ref(second));
    s.until("not healed", |c| {
        hash_of(c, second) == sources[1].info_hash()
    })
    .await;
    assert_eq!(hash_of(&s.core, first), sources[0].info_hash());
    s.core.shutdown().await;
}

/// #427: the session creates every file of a torrent. The ones not asked for are gone once it is
/// finished, but not a file that was there before.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn files_not_picked_do_not_stay_behind() {
    let s = Setup::new().await;
    let (a, b) = (contents(1, 2 * PIECE), contents(2, PIECE));
    let source = torrent(
        "pack",
        &[
            ("a.bin", a.clone()),
            ("b.bin", b.clone()),
            ("mine.txt", contents(3, 40)),
            ("d.bin", contents(4, PIECE)),
        ],
    );
    s.write("pack/a.bin", &a);
    s.write("pack/mine.txt", b"my own notes");
    let id = s.add(&source, "pack", Some(vec![0]));
    s.completed(&id).await;
    let pack = s.dl().join("pack");
    assert_eq!(std::fs::read(pack.join("a.bin")).unwrap(), a);
    assert!(!pack.join("b.bin").exists(), "b.bin wasn't picked");
    assert!(!pack.join("d.bin").exists(), "d.bin wasn't picked");
    assert_eq!(
        std::fs::read(pack.join("mine.txt")).unwrap(),
        b"my own notes",
        "a file from before stays"
    );

    // One more file picked later: it is the download's now and stays.
    s.write("pack/b.bin", &b);
    s.core.set_torrent_files(&id, vec![0, 1]).await.unwrap();
    s.completed(&id).await;
    assert_eq!(std::fs::read(pack.join("b.bin")).unwrap(), b);
    assert!(!pack.join("d.bin").exists());
    s.core.shutdown().await;
}

/// #428: a torrent in the trash leaves the session. Restored, it continues with the data it has;
/// added again with other files picked, those are the ones it downloads (#427).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_torrent_in_the_trash_leaves_the_session() {
    let s = Setup::new().await;
    let (a, b) = (contents(5, 3 * PIECE), contents(6, 2 * PIECE));
    let source = torrent("show", &[("a.bin", a.clone()), ("b.bin", b.clone())]);
    let hash = source.info_hash().unwrap();
    s.write("show/a.bin", &a);
    let id = s.add(&source, "show", None);
    s.until("not running", |c| received(c, &id) == a.len() as u64)
        .await;
    assert!(s.saved(&hash));
    let ids = std::slice::from_ref(&id);
    s.core.delete_items(ids, false, false).await.unwrap();
    assert!(s.core.item(&id).unwrap().trashed);
    s.until("still running", |c| {
        c.item(&id).unwrap().status == Status::Paused
    })
    .await;
    assert!(!s.managed(&hash) && !s.saved(&hash));
    assert!(!s.core.torrents_to_keep()(&hash), "not at the next start");
    assert_eq!(std::fs::read(s.dl().join("show/a.bin")).unwrap(), a);

    // Added again, only the first file: done at once.
    let again = s.add(&source, "show", Some(vec![0]));
    s.completed(&again).await;

    s.core.restore_items(ids);
    s.core.start_items(ids);
    // Its row shows the data it has even before the session has the torrent.
    s.until("not running again", |c| {
        s.managed(&hash) && received(c, &id) == a.len() as u64
    })
    .await;
    s.core.shutdown().await;
}

/// Deleting with files: the files of a torrent the session doesn't have (finished, or trashed
/// before) go too, and only those.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn deleting_with_files_deletes_the_torrents_files_only() {
    let s = Setup::new().await;
    let (a, b) = (contents(7, PIECE), contents(8, PIECE));
    for (name, note) in [("gone", false), ("kept", true)] {
        let source = torrent(name, &[("a.bin", a.clone()), ("b.bin", b.clone())]);
        s.write(&format!("{name}/a.bin"), &a);
        s.write(&format!("{name}/b.bin"), &b);
        if note {
            s.write(&format!("{name}/note.txt"), b"mine");
        }
        let id = s.add(&source, name, None);
        s.completed(&id).await;
        s.core.delete_items(&[id], true, false).await.unwrap();
        let folder = s.dl().join(name);
        assert!(!folder.join("a.bin").exists() && !folder.join("b.bin").exists());
        assert_eq!(folder.exists(), note, "an empty folder goes, {name}");
    }
    // Unfinished, trashed first, then deleted from the trash with its files.
    let source = torrent("late", &[("a.bin", a.clone()), ("b.bin", b)]);
    s.write("late/a.bin", &a);
    let id = s.add(&source, "late", None);
    s.until("not running", |c| received(c, &id) == a.len() as u64)
        .await;
    let ids = std::slice::from_ref(&id);
    s.core.delete_items(ids, false, false).await.unwrap();
    assert!(s.dl().join("late/a.bin").exists());
    s.core.delete_items(ids, true, true).await.unwrap();
    assert!(!s.dl().join("late").exists());
    assert!(s.dl().exists(), "never the download folder itself");
    // One that never ran has no files: these were the user's before.
    s.write("mine/a.bin", b"mine");
    s.write("mine.bin", b"mine");
    let several = torrent("mine", &[("a.bin", a.clone()), ("b.bin", a.clone())]);
    let single = torrent("mine.bin", &[("", a)]);
    for (source, name) in [(several, "mine"), (single, "mine.bin")] {
        let (dl, later) = (Some(s.dl()), StartMode::Later);
        let item = (s.core).add_torrent(source, name.into(), None, None, dl, None, later);
        s.core
            .delete_items(&[item.unwrap().id], true, true)
            .await
            .unwrap();
    }
    assert!(s.dl().join("mine/a.bin").exists());
    assert!(s.dl().join("mine.bin").exists());
    s.core.shutdown().await;
}

/// #487: with "A folder for each torrent" off, the files go straight into the save folder, next
/// to what is there. Deleting and moving touch the torrent's own files only.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_torrent_without_its_own_folder_leaves_other_files_alone() {
    let s = Setup::new().await;
    s.core
        .update_settings(&serde_json::json!({"connection": {"torrentNoFolder": true}}))
        .unwrap();
    let (a, b) = (contents(21, PIECE), contents(22, PIECE));
    let source = torrent("album", &[("one.bin", a.clone()), ("two.bin", b.clone())]);
    s.write("mine.txt", b"mine");
    // Somebody else's folder that is called like the torrent.
    s.write("album/other.txt", b"other");
    let id = s.add(&source, "album", None);
    // Nothing can be fetched here: the files the session made are filled in and checked again.
    s.until("not placed", |c| {
        c.item(&id)
            .is_some_and(|i| jobs::torrent_hash(&i).is_some())
    })
    .await;
    assert!(jobs::torrent_flat(&s.core.item(&id).unwrap()));
    s.until("no files", |_| s.dl().join("two.bin").exists())
        .await;
    s.core.pause_items(std::slice::from_ref(&id));
    s.until("not paused", |c| {
        c.item(&id).is_some_and(|i| i.status == Status::Paused)
    })
    .await;
    // The folder of one that has started can't be changed.
    let to = |dir: PathBuf| ItemPatch {
        save_dir: Some(dir),
        ..Default::default()
    };
    assert!(s.core.update_item(&id, to(s.dl().join("x"))).is_err());
    let hash = hash_of(&s.core, &id).unwrap();
    s.core
        .0
        .torrent
        .get()
        .unwrap()
        .remove(&hash, false)
        .await
        .unwrap();
    s.write("one.bin", &a);
    s.write("two.bin", &b);
    s.core.start_items(std::slice::from_ref(&id));
    s.completed(&id).await;
    assert!(jobs::torrent_flat(&s.core.item(&id).unwrap()));
    assert!(!s.dl().join("album/one.bin").exists());

    // Moving: refused when a name is taken there, otherwise every file goes.
    s.write("full/two.bin", b"taken");
    assert!(s.core.update_item(&id, to(s.dl().join("full"))).is_err());
    assert!(s.dl().join("one.bin").exists() && s.dl().join("two.bin").exists());
    s.core.update_item(&id, to(s.dl().join("new"))).unwrap();
    assert!(s.dl().join("new/one.bin").exists() && s.dl().join("new/two.bin").exists());
    assert!(!s.dl().join("one.bin").exists());

    s.write("new/album/keep.txt", b"keep");
    s.write("new/neighbour.txt", b"n");
    s.core
        .delete_items(std::slice::from_ref(&id), true, true)
        .await
        .unwrap();
    assert!(!s.dl().join("new/one.bin").exists() && !s.dl().join("new/two.bin").exists());
    for kept in [
        "mine.txt",
        "album/other.txt",
        "full/two.bin",
        "new/album/keep.txt",
        "new/neighbour.txt",
    ] {
        assert!(s.dl().join(kept).exists(), "{kept}");
    }
    s.core.shutdown().await;
}

/// #487: the session writes over files, so a torrent whose names are taken gets its own folder,
/// and so does one that was added with a folder before.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_torrent_whose_names_are_taken_gets_its_own_folder() {
    let s = Setup::new().await;
    s.core
        .update_settings(&serde_json::json!({"connection": {"torrentNoFolder": true}}))
        .unwrap();
    let (a, b) = (contents(31, PIECE), contents(32, PIECE));
    let placed = |id: &str| {
        let id = id.to_string();
        move |c: &Core| {
            c.item(&id)
                .is_some_and(|i| jobs::torrent_hash(&i).is_some())
        }
    };
    // A file of that name is there.
    s.write("readme.bin", b"mine");
    let first = torrent("first", &[("readme.bin", a.clone()), ("f.bin", b.clone())]);
    let first = s.add(&first, "first", None);
    s.until("first", placed(&first)).await;
    assert!(!jobs::torrent_flat(&s.core.item(&first).unwrap()));
    assert_eq!(std::fs::read(s.dl().join("readme.bin")).unwrap(), b"mine");
    // Two torrents with the same names: one of them.
    let second = torrent("second", &[("same.bin", a.clone()), ("s.bin", b.clone())]);
    let third = torrent("third", &[("same.bin", b.clone()), ("t.bin", a.clone())]);
    let second = s.add(&second, "second", None);
    let third = s.add(&third, "third", None);
    s.until("second", placed(&second)).await;
    s.until("third", placed(&third)).await;
    let flat = [&second, &third].map(|id| jobs::torrent_flat(&s.core.item(id).unwrap()));
    assert_eq!(flat.iter().filter(|f| **f).count(), 1, "{flat:?}");
    // One file has no folder anyway.
    let single = torrent("single.bin", &[("single.bin", a.clone())]);
    let single = s.add(&single, "single.bin", None);
    s.until("single", placed(&single)).await;
    assert!(!jobs::torrent_flat(&s.core.item(&single).unwrap()));
    s.core.shutdown().await;
}

fn priorities(core: &Core, id: &str) -> Vec<TorrentPriority> {
    let files = core.torrent_contents(id).unwrap().files;
    files.iter().map(|f| f.priority).collect()
}

/// The priorities of a torrent's files are kept with the download, reach the session and are
/// handed over again when it resumes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_files_of_a_torrent_have_priorities() {
    use TorrentPriority::*;
    let s = Setup::new().await;
    let (a, b) = (contents(41, 2 * PIECE), contents(42, PIECE));
    let source = torrent(
        "series",
        &[
            ("a.bin", a.clone()),
            ("b.bin", b),
            ("c.bin", contents(43, PIECE)),
            ("d.bin", contents(44, PIECE)),
        ],
    );
    let hash = source.info_hash().unwrap();
    s.write("series/a.bin", &a);
    let id = s.add(&source, "series", None);
    s.until("not running", |c| received(c, &id) == a.len() as u64)
        .await;
    let now = s.core.torrent_contents(&id).unwrap();
    let got: Vec<_> = now.files.iter().map(|f| f.downloaded).collect();
    assert_eq!(got, [Some(a.len() as u64), Some(0), Some(0), Some(0)]);
    assert_eq!((now.pieces.unwrap().total, now.files[0].size), (5, 32768));

    let set = |files: Vec<usize>, p| s.core.set_torrent_priority(&id, files, p);
    set(vec![3], High).await.unwrap();
    set(vec![0], Low).await.unwrap();
    assert_eq!(priorities(&s.core, &id), [Low, Normal, Normal, High]);
    let order = || s.core.0.torrent.get().unwrap().file_order(&hash);
    assert_eq!(order(), Some(vec![3, 1, 2, 0]));

    // Two at the same moment: neither is lost.
    let (x, y) = tokio::join!(set(vec![1], Skip), set(vec![2], Skip));
    x.and(y).unwrap();
    assert_eq!(priorities(&s.core, &id), [Low, Skip, Skip, High]);
    assert_eq!(s.core.torrent_files(&id).await.unwrap().1, [0, 3]);

    // At least one file stays, and only the torrent's own can be set.
    assert!(set(vec![0, 1, 2, 3], Skip).await.is_err());
    assert!(set(vec![4], High).await.is_err());
    assert!(set(vec![], High).await.is_err());
    assert_eq!(priorities(&s.core, &id), [Low, Skip, Skip, High]);

    // The session forgets the order; a resumed download brings it back.
    let ids = std::slice::from_ref(&id);
    s.core.pause_items(ids);
    s.until("not paused", |c| {
        c.item(&id).unwrap().status == Status::Paused && !c.0.state.lock().jobs.contains_key(&id)
    })
    .await;
    assert_eq!(
        s.core.torrent_contents(&id).unwrap().files[0].downloaded,
        Some(a.len() as u64),
        "a paused torrent shows its files too"
    );
    let engine = s.core.0.torrent.get().unwrap();
    engine.set_priorities(&hash, &[], &[]).unwrap();
    assert_eq!(order(), None);
    s.core.start_items(ids);
    s.until("priorities not handed over", |_| {
        order() == Some(vec![3, 1, 2, 0])
    })
    .await;
    s.core.shutdown().await;
}

/// A finished torrent has left the session: its files are whole, the skipped ones aren't there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_finished_torrent_still_lists_its_files() {
    let s = Setup::new().await;
    let a = contents(51, PIECE);
    let source = torrent("done", &[("a.bin", a.clone()), ("b.bin", contents(52, 9))]);
    s.write("done/a.bin", &a);
    let id = s.add(&source, "done", Some(vec![0]));
    s.completed(&id).await;
    let now = s.core.torrent_contents(&id).unwrap();
    let got: Vec<_> = now
        .files
        .iter()
        .map(|f| (f.downloaded, f.priority))
        .collect();
    assert_eq!(
        got,
        [
            (Some(PIECE as u64), TorrentPriority::Normal),
            (Some(0), TorrentPriority::Skip)
        ]
    );
    assert!(now.pieces.is_none());
    s.core.shutdown().await;
}
