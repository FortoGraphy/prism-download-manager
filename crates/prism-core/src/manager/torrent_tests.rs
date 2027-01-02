//! Torrents in the download list, with a session that never touches the network: the data a
//! test needs is on disk already (or isn't, and the torrent waits).

use super::*;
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
    async fn core(dir: &Path) -> Core {
        let core = Core::start(CoreOptions {
            data_dir: dir.join("data"),
            ipc: false,
            clipboard: false,
        })
        .await
        .unwrap();
        core.update_settings(&serde_json::json!({
            "downloads": {"defaultDir": dir.join("dl"), "useCategoryFolders": false,
                          "maxSimultaneous": 0},
            "general": {"showCaptureDialog": false, "useTrash": true},
            "antivirus": {"enabled": false},
        }))
        .unwrap();
        core
    }

    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let core = Self::core(dir.path()).await;
        let keep = core.torrents_to_keep();
        let engine = TorrentEngine::start_offline_saved(
            &dir.path().join("session"),
            dir.path().join("dl"),
            &keep,
        )
        .await
        .unwrap();
        assert!(core.0.torrent.set(engine));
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
        let mut files = Vec::new();
        for dir in std::fs::read_dir(self.dl()).into_iter().flatten().flatten() {
            let inside = std::fs::read_dir(dir.path()).into_iter().flatten();
            files.extend(inside.flatten().map(|f| (f.path(), f.path().metadata())));
        }
        panic!("{what}: {items:?} {files:?}");
    }

    async fn completed(&self, id: &str) {
        self.until("not completed", |c| {
            c.item(id).is_some_and(|i| i.status == Status::Completed)
        })
        .await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn virustotal_recognizes_a_single_file_from_a_local_torrent() {
    let s = Setup::new().await;
    let data = contents(1, PIECE);
    s.write("one.bin", &data);
    let source = torrent("one.bin", &[("", data.clone())]);
    let id = s.add(&source, "one.bin", None);
    s.completed(&id).await;
    let mut item = s.core.item(&id).unwrap();
    let request = item.request.as_ref().unwrap();
    assert_eq!(request["layout"]["files"].as_array().map(Vec::len), Some(1));
    assert!(virustotal_report_url(&item).is_ok());

    // A flat, multi-file torrent can share its name with an unrelated file on disk.
    let many = torrent("one.bin", &[("a", data.clone()), ("b", data)]);
    item.request = Some(serde_json::json!({"source": many, "flat": true}));
    assert!(virustotal_report_url(&item).is_err());
    s.core.shutdown().await;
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
    // What it had shows from the first moment, also before the session has it.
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
        // A virus scanner can hold one for a moment: it goes a little later then.
        s.until("still there", |_| {
            let files = folder.join("a.bin").exists() || folder.join("b.bin").exists();
            !files && folder.exists() == note
        })
        .await;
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
    s.until("still there", |_| !s.dl().join("late").exists())
        .await;
    assert!(s.dl().exists(), "never the download folder itself");
    // One that never ran has no files: these were the user's before.
    let source = torrent("mine", &[("a.bin", a.clone()), ("b.bin", a)]);
    s.write("mine/a.bin", b"mine");
    let dl = Some(s.dl());
    let later = StartMode::Later;
    let item = (s.core).add_torrent(source, "mine".into(), None, None, dl, None, later);
    s.core
        .delete_items(&[item.unwrap().id], true, true)
        .await
        .unwrap();
    assert!(s.dl().join("mine/a.bin").exists());
    s.core.shutdown().await;
}

/// The same torrent can be in the list twice, in one folder. Deleting the one with its files
/// must not take the files the other one has: finished, or in the trash.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn deleting_a_torrent_leaves_the_files_of_the_same_one_in_the_list() {
    let s = Setup::new().await;
    let (a, b) = (contents(41, PIECE), contents(42, PIECE));
    let source = torrent("twice", &[("a.bin", a.clone()), ("b.bin", b.clone())]);
    let single = torrent("single.bin", &[("", a.clone())]);
    s.write("twice/a.bin", &a);
    s.write("single.bin", &a);
    let has = |name: &str| s.dl().join(name).exists();
    let delete = async |id: &String, permanent| {
        let ids = std::slice::from_ref(id);
        s.core.delete_items(ids, true, permanent).await.unwrap();
    };

    // Finished with the one file it was asked for; the second one still waits for the other.
    let first = s.add(&source, "twice", Some(vec![0]));
    s.completed(&first).await;
    let second = s.add(&source, "twice", None);
    s.until("not running", |c| received(c, &second) == a.len() as u64)
        .await;
    s.until("not made", |_| has("twice/b.bin")).await;
    delete(&second, true).await;
    s.until("its own file stays", |_| !has("twice/b.bin")).await;
    assert_eq!(std::fs::read(s.dl().join("twice/a.bin")).unwrap(), a);

    // One that never ran, and the finished one is in the trash.
    s.core
        .delete_items(std::slice::from_ref(&first), false, false)
        .await
        .unwrap();
    let later = |source: &TorrentSource, name: &str| {
        let add = s.core.add_torrent(
            source.clone(),
            name.into(),
            None,
            None,
            Some(s.dl()),
            None,
            StartMode::Later,
        );
        add.unwrap().id
    };
    let third = later(&source, "twice");
    delete(&third, true).await;
    assert!(has("twice/a.bin"));

    // The same for a torrent of one file.
    let one = s.add(&single, "single.bin", None);
    s.completed(&one).await;
    let two = later(&single, "single.bin");
    delete(&two, true).await;
    assert!(has("single.bin"));

    // Two finished ones: the files go with the last of them, also when both go at once and
    // when they only move to the trash.
    let two = s.add(&single, "single.bin", None);
    s.completed(&two).await;
    delete(&one, true).await;
    assert!(has("single.bin"));
    let one = s.add(&single, "single.bin", None);
    s.completed(&one).await;
    s.core.delete_items(&[one, two], true, false).await.unwrap();
    s.until("still there", |_| !has("single.bin")).await;
    delete(&first, true).await;
    s.until("still there", |_| !has("twice")).await;
    s.core.shutdown().await;
}

/// Another torrent, or a plain download, can have a file of the same name by now.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn deleting_a_torrent_leaves_a_file_that_is_anothers_by_now() {
    let s = Setup::new().await;
    s.core
        .update_settings(&serde_json::json!({"connection": {"torrentNoFolder": true}}))
        .unwrap();
    let (a, b) = (contents(43, PIECE), contents(44, PIECE));
    let old = torrent("old", &[("same.bin", a.clone()), ("old.bin", b.clone())]);
    let old = s.add(&old, "old", None);
    s.until("no files", |_| s.dl().join("old.bin").exists())
        .await;
    s.core.pause_items(std::slice::from_ref(&old));
    s.until("not paused", |c| !c.0.state.lock().jobs.contains_key(&old))
        .await;
    // Its file was moved away, and a finished download has the name.
    s.write("same.bin", b"downloaded");
    let newer = DownloadItem {
        id: "newer".into(),
        kind: ItemKind::Http,
        file_name: "same.bin".into(),
        save_dir: s.dl(),
        status: Status::Completed,
        finished_at: Some(now_ms()),
        ..Default::default()
    };
    s.core.0.state.lock().items.insert(newer.id.clone(), newer);
    s.core.delete_items(&[old], true, true).await.unwrap();
    s.until("still there", |_| !s.dl().join("old.bin").exists())
        .await;
    assert_eq!(
        std::fs::read(s.dl().join("same.bin")).unwrap(),
        b"downloaded"
    );
    s.core.shutdown().await;
}

/// A finished download gets the mark of files from the internet on Windows. Deleted at that very
/// moment, 1 of 60 torrents left an empty file: Windows makes one for the mark of a missing file.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn torrents_deleted_right_after_they_finish_leave_nothing() {
    let mut all = tokio::task::JoinSet::new();
    for n in 0..8 {
        all.spawn(async move {
            let s = Setup::new().await;
            for round in 0..6 {
                let name = format!("t{n}-{round}");
                let files = ["a.bin", "b.bin", "c.bin", "d.bin"];
                let data = contents(n * 8 + round, PIECE);
                let source = torrent(&name, &files.map(|f| (f, data.clone())));
                for f in files {
                    s.write(&format!("{name}/{f}"), &data);
                }
                let id = s.add(&source, &name, None);
                while s.core.item(&id).unwrap().status != Status::Completed {
                    tokio::time::sleep(Duration::from_micros(200)).await;
                }
                s.core.delete_items(&[id], true, true).await.unwrap();
                s.until("something stays", |_| !s.dl().join(&name).exists())
                    .await;
            }
            s.core.shutdown().await;
        });
    }
    while let Some(done) = all.join_next().await {
        done.unwrap();
    }
}

/// "Remove finished downloads from the list" leaves a torrent that still uploads: with the row
/// gone, the uploading would end too.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_torrent_that_uploads_stays_in_the_list_until_it_ends() {
    let (s, _engine) = Setup::seeding().await;
    let data = contents(45, 4 * PIECE);
    let source = torrent("up.bin", &[("", data.clone())]);
    s.write("up.bin", &data);
    let id = s.finished(&source, "up.bin").await;
    // Finished a month ago.
    s.core
        .with_item(&id, |i| i.finished_at = Some(now_ms() - 30 * 86_400_000));
    let general = |g: serde_json::Value| {
        s.core
            .update_settings(&serde_json::json!({ "general": g }))
            .unwrap();
    };
    general(serde_json::json!({"removeFinishedAfterDays": 1}));
    assert_eq!(s.core.remove_old_finished().await, 0);
    general(serde_json::json!({"removeFinishedAtOnce": true}));
    assert_eq!(s.core.remove_just_finished(|_| false).await, 0);
    assert!(s.core.item(&id).is_some() && s.seed(&id).is_some());
    s.core.stop_seeding(&id).await;
    assert_eq!(s.core.remove_just_finished(|_| false).await, 1);
    assert!(s.core.item(&id).is_none());
    assert_eq!(std::fs::read(s.dl().join("up.bin")).unwrap(), data);
    s.core.shutdown().await;
}

/// A finished torrent without a folder of its own (#487) moves whole or not at all, and never
/// over anything.
#[test]
fn a_flat_torrent_moves_whole_or_not_at_all() {
    let dir = tempfile::tempdir().unwrap();
    let (from, to) = (dir.path().join("from"), dir.path().join("to"));
    let TorrentSource::File(bytes) = torrent(
        "album",
        &[
            ("one.bin", contents(51, PIECE)),
            ("two.bin", contents(52, PIECE)),
            ("three.bin", contents(53, PIECE)),
        ],
    ) else {
        unreachable!()
    };
    let mut meta = TorrentSource::File(bytes).file_layout().unwrap();
    meta.files[2].path = "sub/three.bin".into();
    let item = DownloadItem {
        id: "flat".into(),
        kind: ItemKind::Torrent,
        status: Status::Completed,
        save_dir: from.clone(),
        file_name: "album".into(),
        request: Some(serde_json::json!({"flat": true, "layout": meta})),
        ..Default::default()
    };
    let engine = prism_engine::Engine::new(prism_engine::EngineConfig::default());
    let names = ["one.bin", "two.bin", "sub/three.bin"];
    std::fs::create_dir_all(from.join("sub")).unwrap();
    for n in names {
        std::fs::write(from.join(n), n).unwrap();
    }
    let all_in = |dir: &Path| {
        let there = |n: &str| std::fs::read(dir.join(n)).is_ok_and(|d| d == n.as_bytes());
        names.iter().filter(|n| there(n)).count()
    };

    // The folder of the last file can't be made: a file has its name. The first two are there
    // already then, and go back.
    std::fs::create_dir_all(&to).unwrap();
    std::fs::write(to.join("sub"), b"a file").unwrap();
    assert!(move_torrent_files(&engine, &item, &to).is_err());
    assert_eq!((all_in(&from), all_in(&to)), (3, 0));
    assert_eq!(std::fs::read(to.join("sub")).unwrap(), b"a file");
    std::fs::remove_file(to.join("sub")).unwrap();

    // Another program holds the last file.
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let mut alone = std::fs::OpenOptions::new();
        let held = alone.read(true).share_mode(0);
        let held = held.open(from.join("sub/three.bin")).unwrap();
        assert!(move_torrent_files(&engine, &item, &to).is_err());
        drop(held);
        assert_eq!((all_in(&from), all_in(&to)), (3, 0));
        assert!(!to.join("sub").exists(), "a folder made for nothing");
    }

    // One name is taken: nothing moves, and what is there stays.
    std::fs::write(to.join("two.bin"), b"mine").unwrap();
    assert!(move_torrent_files(&engine, &item, &to).is_err());
    assert_eq!(all_in(&from), 3);
    assert_eq!(std::fs::read(to.join("two.bin")).unwrap(), b"mine");
    std::fs::remove_file(to.join("two.bin")).unwrap();

    // Free: everything goes, and only empty folders with it.
    std::fs::write(from.join("neighbour.txt"), b"n").unwrap();
    move_torrent_files(&engine, &item, &to).unwrap();
    assert_eq!((all_in(&from), all_in(&to)), (0, 3));
    assert!(!from.join("sub").exists() && from.join("neighbour.txt").exists());
}

/// A session that peers on this computer can call. The one who holds it keeps the core from
/// ending it, as a phone would.
async fn callable(s: &Setup) -> Arc<TorrentEngine> {
    let keep = s.core.torrents_to_keep();
    let state = s.dir.path().join("session");
    let engine = TorrentEngine::start_local(Some(&state), s.dl(), &keep)
        .await
        .unwrap();
    assert!(s.core.0.torrent.set(engine));
    s.core.0.torrent.get().unwrap()
}

impl Setup {
    /// A finished torrent uploads, over a session peers can call.
    async fn seeding() -> (Self, Arc<TorrentEngine>) {
        let dir = tempfile::tempdir().unwrap();
        let core = Self::core(dir.path()).await;
        core.update_settings(&serde_json::json!({"torrents": {
            "seed": true, "dht": false, "upnp": false, "localDiscovery": false,
        }}))
        .unwrap();
        let s = Setup { dir, core };
        let engine = callable(&s).await;
        (s, engine)
    }

    /// Adds a torrent whose data is there already, and waits until it uploads.
    async fn finished(&self, source: &TorrentSource, name: &str) -> String {
        let id = self.add(source, name, None);
        self.completed(&id).await;
        self.uploads(&id).await;
        id
    }

    async fn uploads(&self, id: &str) {
        let hash = hash_of(&self.core, id).unwrap();
        self.until("doesn't upload", |c| {
            let live =
                |p: prism_torrent::TorrentProgress| p.state == prism_torrent::TorrentState::Seeding;
            let engine = c.0.torrent.get();
            self.seed(id).is_some_and(|s| s.held.is_none())
                && engine.and_then(|e| e.progress(&hash)).is_some_and(live)
        })
        .await;
    }

    fn seed(&self, id: &str) -> Option<Seeding> {
        self.core.seeding().into_iter().find(|s| s.id == id)
    }

    /// Someone else downloads the torrent from `engine`.
    async fn give(&self, engine: &TorrentEngine, source: &TorrentSource, file: &str, to: &str) {
        let dir = self.dir.path().join(to);
        let peer = TorrentEngine::start_local(None, dir.clone(), &|_: &str| true)
            .await
            .unwrap();
        let from = Some(vec![engine.listen_addr().unwrap()]);
        let hash = peer
            .add_with_peers(source, &dir, None, false, from)
            .await
            .unwrap();
        self.until("not given", |_| {
            peer.progress(&hash).is_some_and(|p| p.finished)
        })
        .await;
        peer.shutdown().await;
        let (ours, theirs) = (self.dl().join(file), dir.join(file));
        assert!(std::fs::read(ours).unwrap() == std::fs::read(theirs).unwrap());
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_finished_torrent_uploads_when_asked_until_it_is_stopped() {
    let (s, engine) = Setup::seeding().await;
    let data = contents(11, 40 * PIECE);
    let source = torrent("f.bin", &[("", data.clone())]);
    let hash = source.info_hash().unwrap();
    s.write("f.bin", &data);
    let mut rx = s.core.subscribe();
    let id = s.finished(&source, "f.bin").await;
    s.give(&engine, &source, "f.bin", "peer").await;
    let size = data.len() as u64;
    s.until("not counted", |_| s.seed(&id).unwrap().uploaded >= size)
        .await;
    let seed = s.seed(&id).unwrap();
    assert!(seed.ratio >= 1.0 && seed.size == size && seed.since > 0);
    assert_eq!((&seed.info_hash, seed.name.as_str()), (&hash, "f.bin"));
    // Another network reconnects it: nothing is counted twice, also when the loop looks at it
    // just before that.
    assert_eq!(s.core.uploading_torrents(), std::slice::from_ref(&hash));
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(s.seed(&id).unwrap().uploaded, seed.uploaded);
    s.core.network_changed();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    s.uploads(&id).await;
    assert_eq!(s.seed(&id).unwrap().uploaded, seed.uploaded);
    // The time the device sleeps isn't time it uploads.
    let long_ago = Instant::now().checked_sub(Duration::from_secs(600));
    if let Some(seed) = s.core.0.seeds.lock().get_mut(&id) {
        seed.looked = long_ago.or(seed.looked);
    }
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(s.seed(&id).unwrap().seconds < 120);
    // For the list it is finished and stays so.
    assert_eq!(s.core.item(&id).unwrap().status, Status::Completed);
    assert_eq!(s.core.listed_torrent(&hash).as_ref(), Some(&id));

    s.core.stop_seeding(&id).await;
    assert!(s.core.seeding().is_empty() && !s.managed(&hash));
    assert_eq!(std::fs::read(s.dl().join("f.bin")).unwrap(), data);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let mut lists = Vec::new();
    while let Ok(ev) = rx.try_recv() {
        if let CoreEvent::Seeding(list) = ev {
            lists.push(list.len());
        }
    }
    assert_eq!(lists.last(), Some(&0), "the end is told too: {lists:?}");
    assert_eq!(lists.iter().filter(|n| **n == 0).count(), 1, "{lists:?}");
    assert!(lists.len() > 1);

    // Asked for again: what it gave before still counts.
    s.core.start_seeding(&id).await.unwrap();
    s.uploads(&id).await;
    assert!(s.seed(&id).unwrap().uploaded >= size);

    // Deleted with its files.
    s.core
        .delete_items(std::slice::from_ref(&id), true, true)
        .await
        .unwrap();
    assert!(s.core.seeding().is_empty() && !s.managed(&hash));
    assert!(!s.dl().join("f.bin").exists());
    assert_eq!(s.core.listed_torrent(&hash), None);
    s.core.shutdown().await;
}

/// Off, as it is by default, a finished torrent leaves the session; one can still be uploaded by
/// hand, if its files are there.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn uploading_is_off_by_default_and_possible_for_one() {
    let s = Setup::new().await;
    let (a, b) = (contents(12, 2 * PIECE), contents(13, PIECE));
    let source = torrent("pack", &[("a.bin", a.clone()), ("b.bin", b)]);
    let hash = source.info_hash().unwrap();
    s.write("pack/a.bin", &a);
    let id = s.add(&source, "pack", Some(vec![0]));
    s.completed(&id).await;
    s.until("still in the session", |_| !s.managed(&hash)).await;
    assert!(s.core.seeding().is_empty());
    let pack = s.dl().join("pack");
    assert!(!pack.join("b.bin").exists());

    s.core.start_seeding(&id).await.unwrap();
    s.uploads(&id).await;
    // Whatever else is saved in the settings.
    s.core
        .update_settings(&serde_json::json!({"torrents": {"seedMinutes": 5}}))
        .unwrap();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(s.seed(&id).is_some());
    s.core.stop_seeding(&id).await;
    assert!(!s.managed(&hash));
    assert!(
        !pack.join("b.bin").exists(),
        "the session's empty file for what wasn't picked"
    );

    std::fs::write(pack.join("a.bin"), b"changed").unwrap();
    assert!(s.core.start_seeding(&id).await.is_err());
    std::fs::remove_file(pack.join("a.bin")).unwrap();
    assert!(s.core.start_seeding(&id).await.is_err());
    assert!(s.core.start_seeding("nobody").await.is_err());
    assert!(s.core.seeding().is_empty() && !s.managed(&hash));
    s.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn uploading_ends_at_the_ratio_and_when_the_files_go() {
    let (s, engine) = Setup::seeding().await;
    s.core
        .update_settings(&serde_json::json!({"torrents": {"seedRatio": 1.0}}))
        .unwrap();
    let (a, b) = (contents(14, 20 * PIECE), contents(15, 3 * PIECE));
    let (first, second) = (
        torrent("a.bin", &[("", a.clone())]),
        torrent("b.bin", &[("", b.clone())]),
    );
    s.write("a.bin", &a);
    s.write("b.bin", &b);
    let one = s.finished(&first, "a.bin").await;
    let two = s.finished(&second, "b.bin").await;
    s.give(&engine, &first, "a.bin", "peer").await;
    s.until("goes on", |_| s.seed(&one).is_none()).await;
    s.until("in the session", |_| {
        !s.managed(&first.info_hash().unwrap())
    })
    .await;
    assert!(s.seed(&two).is_some());
    assert!(s.dl().join("a.bin").exists());

    // Deleted in a file manager: noticed within seconds.
    if std::fs::remove_file(s.dl().join("b.bin")).is_ok() {
        s.until("goes on without its file", |_| {
            s.seed(&two).is_none() && !s.managed(&second.info_hash().unwrap())
        })
        .await;
        assert!(!s.dl().join("b.bin").exists(), "not made again");
    }
    s.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn uploading_waits_for_the_connection_and_the_charger() {
    let (s, engine) = Setup::seeding().await;
    let data = contents(16, 8 * PIECE);
    let source = torrent("f.bin", &[("", data.clone())]);
    let hash = source.info_hash().unwrap();
    s.write("f.bin", &data);
    let id = s.finished(&source, "f.bin").await;
    let network = |online, metered| Network { online, metered };
    let waits = async |why| {
        s.until("still uploads", |_| {
            let stopped = prism_torrent::TorrentState::Paused;
            s.seed(&id).unwrap().held == Some(why)
                && engine.progress(&hash).unwrap().state == stopped
        })
        .await;
        assert_eq!(s.seed(&id).unwrap().speed, 0);
    };
    s.core.set_network(network(false, false));
    waits(HoldReason::Offline).await;
    s.core.set_network(network(true, false));
    s.uploads(&id).await;
    s.core.set_power_hold(true);
    waits(HoldReason::Power).await;
    s.core.set_power_hold(false);
    s.uploads(&id).await;
    // Mobile data for downloads only.
    s.core.set_metered_allowed(false);
    s.core.set_network(network(true, true));
    waits(HoldReason::Wifi).await;
    s.core.set_network(network(true, false));
    s.uploads(&id).await;
    s.core.set_seeding_allowed(false);
    waits(HoldReason::Power).await;
    assert!(s.core.holds().is_empty(), "no download waits");
    s.core.set_seeding_allowed(true);
    s.uploads(&id).await;
    s.give(&engine, &source, "f.bin", "peer").await;
    s.core.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn uploading_goes_on_after_a_restart() {
    let (mut s, engine) = Setup::seeding().await;
    let data = contents(17, 20 * PIECE);
    let size = data.len() as u64;
    let source = torrent("f.bin", &[("", data.clone())]);
    s.write("f.bin", &data);
    let id = s.finished(&source, "f.bin").await;
    s.give(&engine, &source, "f.bin", "one").await;
    s.until("not counted", |_| s.seed(&id).unwrap().uploaded >= size)
        .await;
    let since = s.seed(&id).unwrap().since;
    // A phone starts no session of its own while nothing may use it (this test brings one).
    s.core.set_seeding_allowed(false);
    s.core.shutdown().await;
    drop(engine);

    s.core = Setup::core(s.dir.path()).await;
    s.until("forgotten", |_| s.seed(&id).is_some()).await;
    assert!(s.core.0.torrent.get().is_none());
    let engine = callable(&s).await;
    s.core.set_network(Network::default());
    s.core.set_seeding_allowed(true);
    s.uploads(&id).await;
    s.give(&engine, &source, "f.bin", "two").await;
    s.until("not counted on", |_| {
        s.seed(&id).unwrap().uploaded >= 2 * size
    })
    .await;
    assert_eq!(s.seed(&id).unwrap().since, since);

    // Turned off in the settings, it ends, and doesn't come back with the next start.
    s.core
        .update_settings(&serde_json::json!({"torrents": {"seed": false}}))
        .unwrap();
    s.until("goes on", |c| c.seeding().is_empty()).await;
    s.core.set_seeding_allowed(false);
    s.core.shutdown().await;
    drop(engine);
    s.core = Setup::core(s.dir.path()).await;
    assert!(s.core.seeding().is_empty());
    s.core.shutdown().await;
}

/// The upload limit counts while downloading too, and finished torrents leave the line to what
/// downloads.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn uploads_keep_to_their_limits() {
    let (s, engine) = Setup::seeding().await;
    let set = |v: serde_json::Value| s.core.update_settings(&v).unwrap();
    let (a, b) = (contents(18, 2 * PIECE), contents(19, 2 * PIECE));
    s.write("a.bin", &a);
    let next_to = seeding::NEXT_TO_DOWNLOADS;
    // Nothing of it is there, and nobody has it.
    let missing = s.add(&torrent("b.bin", &[("", b)]), "b.bin", None);
    s.until("doesn't download", |c| {
        c.item(&missing).unwrap().status == Status::Downloading
    })
    .await;
    set(serde_json::json!({"torrents": {"uploadLimit": 1_000_000}}));
    assert_eq!(engine.limits(), (0, 1_000_000), "also while downloading");
    set(serde_json::json!({"downloads": {"speedLimiterEnabled": true, "speedLimit": 500_000}}));
    assert_eq!(
        engine.limits(),
        (500_000, 500_000),
        "the limiter of all, as ever"
    );
    set(serde_json::json!({"downloads": {"speedLimiterEnabled": false}}));

    let done = s.finished(&torrent("a.bin", &[("", a)]), "a.bin").await;
    s.until("no room left for downloads", |_| {
        engine.limits() == (0, next_to)
    })
    .await;
    // Also when the last upload is stopped, and not only when the download is.
    s.core.stop_seeding(&done).await;
    s.until("still limited", |_| engine.limits() == (0, 1_000_000))
        .await;
    s.core.start_seeding(&done).await.unwrap();
    s.until("no room left for downloads again", |_| {
        engine.limits() == (0, next_to)
    })
    .await;
    s.core.pause_items(std::slice::from_ref(&missing));
    s.until("still limited", |_| engine.limits() == (0, 1_000_000))
        .await;
    s.core.stop_seeding(&done).await;
    s.core.shutdown().await;
}

/// The same torrent downloaded again: the session has it once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn downloading_an_uploading_torrent_again_ends_the_first_upload() {
    let (s, engine) = Setup::seeding().await;
    let data = contents(20, 4 * PIECE);
    let source = torrent("f.bin", &[("", data.clone())]);
    s.write("f.bin", &data);
    let first = s.finished(&source, "f.bin").await;
    let second = s.finished(&source, "f.bin").await;
    assert!(s.seed(&first).is_none() && s.seed(&second).is_some());
    s.give(&engine, &source, "f.bin", "peer").await;
    assert!(s.core.start_seeding(&first).await.is_err() || s.seed(&first).is_some());
    s.core.shutdown().await;
}

/// A torrent that isn't finished waits like any other download, and a phone lets go of a
/// session nothing uses.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_downloading_torrent_waits_for_the_connection() {
    let s = Setup::new().await;
    let engine = s.core.0.torrent.get().unwrap();
    let (a, b) = (contents(21, 3 * PIECE), contents(22, 2 * PIECE));
    let source = torrent("show", &[("a.bin", a.clone()), ("b.bin", b)]);
    let hash = source.info_hash().unwrap();
    s.write("show/a.bin", &a);
    let id = s.add(&source, "show", None);
    let runs = |c: &Core| received(c, &id) == a.len() as u64;
    s.until("not running", runs).await;
    let offline = Network {
        online: false,
        metered: false,
    };
    let begun = Instant::now();
    s.core.set_network(offline);
    s.until("still running", |c| {
        c.item(&id).unwrap().status == Status::Queued
    })
    .await;
    assert!(begun.elapsed() < Duration::from_secs(2));
    assert_eq!(s.core.holds()[&id].reason, HoldReason::Offline);
    let paused = prism_torrent::TorrentState::Paused;
    s.until("not paused", |_| {
        engine.progress(&hash).is_some_and(|p| p.state == paused)
    })
    .await;
    s.core.set_network(Network::default());
    s.until("not running again", runs).await;

    drop(engine);
    s.core.set_network(offline);
    s.until("the session stays", |c| c.0.torrent.get().is_none())
        .await;
    assert_eq!(s.core.item(&id).unwrap().status, Status::Queued);
    s.core.shutdown().await;
}

/// 100 TB: it says so before anything is downloaded or made.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_torrent_that_cannot_fit_fails_before_it_starts() {
    let s = Setup::new().await;
    let (piece, pieces) = (1u64 << 30, 100_000usize);
    let mut t = format!(
        "d4:infod6:lengthi{}e4:name8:huge.bin12:piece lengthi{piece}e6:pieces{}:",
        piece * pieces as u64,
        pieces * 20
    )
    .into_bytes();
    t.extend(vec![7u8; pieces * 20]);
    t.extend(b"ee");
    let id = s.add(&TorrentSource::File(t), "huge.bin", None);
    s.until("not refused", |c| {
        c.item(&id).unwrap().status == Status::Failed
    })
    .await;
    let error = s.core.item(&id).unwrap().error.unwrap();
    assert!(
        error.contains("disk space") && error.contains("free"),
        "{error}"
    );
    assert!(!s.dl().join("huge.bin").exists());
    s.core.shutdown().await;
}

/// A phone's full storage loses a part of what it takes without a word: a torrent written there
/// isn't finished, whatever its session believes, and everything is read again once there is room.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_torrent_on_a_full_drive_is_read_again() {
    let s = Setup::new().await;
    let data = contents(29, 10 * PIECE);
    let source = torrent("full.bin", &[("", data.clone())]);
    s.write("full.bin", &data);
    prism_engine::pretend::full(&s.dl(), true);
    let id = s.add(&source, "full.bin", None);
    s.until("it counts as finished", |c| {
        c.item(&id).unwrap().status == Status::Failed
    })
    .await;
    let error = s.core.item(&id).unwrap().error.unwrap();
    assert!(error.contains("disk space"), "{error}");
    let hash = hash_of(&s.core, &id).unwrap();
    assert!(!s.managed(&hash) && !s.saved(&hash));
    // What the storage lost shows once there is room.
    let mut holes = data.clone();
    holes[3 * PIECE..4 * PIECE].fill(0);
    s.write("full.bin", &holes);
    prism_engine::pretend::full(&s.dl(), false);
    let ids = std::slice::from_ref(&id);
    s.core.start_items(ids);
    s.until("not checked", |c| received(c, &id) == 9 * PIECE as u64)
        .await;
    assert_ne!(s.core.item(&id).unwrap().status, Status::Completed);
    s.core.pause_items(ids);
    s.until("not paused", |c| {
        c.item(&id).unwrap().status == Status::Paused
    })
    .await;
    s.core.shutdown().await;
}

/// What is left of a torrent on a drive that doesn't say how much space its files take.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_nearly_finished_torrent_needs_little_space() {
    let s = Setup::new().await;
    let source = torrent("a.bin", &[("", contents(23, 10 * PIECE))]);
    let meta = s.core.0.torrent.get().unwrap().layout(&source).await;
    let meta = meta.unwrap();
    let size = 10 * PIECE as u64;
    let mut item = DownloadItem {
        save_dir: s.dl(),
        size: Some(size),
        ..Default::default()
    };
    assert_eq!(jobs::torrent_space_needed(&item, &meta, None), size);
    item.downloaded = 9 * PIECE as u64;
    assert_eq!(jobs::torrent_space_needed(&item, &meta, None), PIECE as u64);
    s.core.shutdown().await;
}

/// A torrent of 2000 small files, whose data takes a while to check.
fn slow_to_check(s: &Setup, name: &str) -> TorrentSource {
    let names: Vec<String> = (0..2000).map(|n| format!("{n}.bin")).collect();
    let files: Vec<(&str, Vec<u8>)> = names
        .iter()
        .map(|n| (n.as_str(), contents(24, PIECE)))
        .collect();
    for (n, data) in &files {
        s.write(&format!("{name}/{n}"), data);
    }
    torrent(name, &files)
}

/// The battery runs low, or the app goes, while a torrent's data is being checked for uploading.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_upload_held_or_left_while_it_is_checked_goes_on() {
    let (s, engine) = Setup::seeding().await;
    let source = slow_to_check(&s, "many");
    let hash = source.info_hash().unwrap();
    let id = s.finished(&source, "many").await;
    // Not only about to be: some of it is checked already.
    let checked = || {
        let p = engine.progress(&hash);
        p.is_some_and(|p| p.state == prism_torrent::TorrentState::Initializing && p.downloaded > 0)
    };
    s.core.stop_seeding(&id).await;
    // Otherwise the session trusts what it knew and checks only a bit.
    for e in std::fs::read_dir(s.dir.path().join("session")).unwrap() {
        let path = e.unwrap().path();
        if path.extension().is_some_and(|x| x == "bitv") {
            std::fs::remove_file(path).unwrap();
        }
    }

    let start = || {
        let (core, id) = (s.core.clone(), id.clone());
        tokio::spawn(async move { core.start_seeding(&id).await })
    };
    let starting = start();
    while !starting.is_finished() && !checked() {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    s.core.set_power_hold(true);
    // At once: the loop could come only after the check.
    s.core.look_after_seed(&id).await;
    let ended = tokio::time::timeout(Duration::from_secs(60), starting).await;
    ended
        .expect("it waits for a check that stopped")
        .unwrap()
        .unwrap();
    // Checked and paused, or taken out when the hold came before the check began.
    s.until("not held", |_| {
        let state = engine.progress(&hash).map(|p| p.state);
        s.seed(&id).unwrap().held == Some(HoldReason::Power)
            && state.is_none_or(|s| s == prism_torrent::TorrentState::Paused)
    })
    .await;
    s.core.set_power_hold(false);
    s.uploads(&id).await;
    s.core.stop_seeding(&id).await;

    // Whoever asked for it doesn't wait for the answer.
    let starting = start();
    while !starting.is_finished() && !s.core.is_seeding(&id) {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    starting.abort();
    s.uploads(&id).await;
    s.core.stop_seeding(&id).await;
    s.core.shutdown().await;
}

/// A finished torrent known only by its link, and nobody answers with its details.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_upload_nobody_knows_the_details_for_can_be_stopped() {
    let (s, engine) = Setup::seeding().await;
    let data = contents(25, 4 * PIECE);
    let source = torrent("f.bin", &[("", data.clone())]);
    s.write("f.bin", &data);
    let id = s.finished(&source, "f.bin").await;
    s.core.stop_seeding(&id).await;
    let meta = engine.layout(&source).await.unwrap();
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let site = silent.local_addr().unwrap();
    s.core.with_item(&id, |i| {
        let request = i.request.as_mut().unwrap().as_object_mut().unwrap();
        let link = TorrentSource::Url(format!("http://{site}/f.torrent"));
        request.insert("source".into(), serde_json::json!(link));
        request.insert("layout".into(), serde_json::json!(meta));
    });
    let starting = {
        let (core, id) = (s.core.clone(), id.clone());
        tokio::spawn(async move { core.start_seeding(&id).await })
    };
    tokio::time::sleep(Duration::from_millis(1000)).await;
    if starting.is_finished() {
        panic!("{:?}", starting.await);
    }
    s.core.stop_seeding(&id).await;
    let ended = tokio::time::timeout(Duration::from_secs(5), starting).await;
    assert!(ended.expect("it still looks").unwrap().is_err());
    s.core.shutdown().await;
}

/// Mobile data for downloads, but not for torrents.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn torrents_can_be_kept_to_wifi() {
    let (s, engine) = Setup::seeding().await;
    let (a, b) = (contents(26, 3 * PIECE), contents(27, 2 * PIECE));
    let show = torrent("show", &[("a.bin", a.clone()), ("b.bin", b.clone())]);
    s.write("show/a.bin", &a);
    s.write("b.bin", &b);
    let seed = s.finished(&torrent("b.bin", &[("", b)]), "b.bin").await;
    let id = s.add(&show, "show", None);
    let runs = |c: &Core| received(c, &id) == a.len() as u64;
    s.until("not running", runs).await;
    let rules = |torrents| MeteredRules {
        downloads: true,
        permitted: true,
        torrents,
        abroad: false,
    };
    s.core.set_metered_rules(rules(false));
    s.core.set_network(Network {
        online: true,
        metered: true,
    });
    s.until("still running", |c| {
        c.item(&id).unwrap().status == Status::Queued
            && s.seed(&seed).unwrap().held == Some(HoldReason::Wifi)
    })
    .await;
    let hold = s.core.holds()[&id];
    assert_eq!(hold.reason, HoldReason::Wifi);
    assert!(!hold.needs_permission);
    s.core.allow_metered(std::slice::from_ref(&id));
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(s.core.item(&id).unwrap().status, Status::Queued);
    // The user's own word about this one counts more than the rule about all of them…
    s.core.choose_metered(std::slice::from_ref(&id));
    let goes = |c: &Core| c.0.state.lock().jobs.contains_key(&id);
    s.until("the user's yes does nothing", |c| goes(c) && runs(c))
        .await;
    assert!(s.core.holds().is_empty());
    // …after a pause too…
    s.core.pause_items(std::slice::from_ref(&id));
    s.until("not paused", |c| {
        c.item(&id).unwrap().status == Status::Paused && !goes(c)
    })
    .await;
    s.core.start_items(std::slice::from_ref(&id));
    s.until("it waits again", |c| goes(c) && runs(c)).await;
    // …and for the next run of the app, once it says that this isn't abroad.
    let saved = |id: &str| {
        let all = s.core.0.db.downloads().unwrap();
        all.into_iter().find(|i| i.id == id).unwrap()
    };
    let mut next = holds::Conditions::load(&s.core.0.db);
    assert_eq!(
        next.until_reported().hold(&saved(&id)),
        Some(HoldReason::Wifi)
    );
    assert_eq!(next.hold(&saved(&id)), None);
    next.metered_permitted = false;
    assert_eq!(next.hold(&saved(&id)), Some(HoldReason::Wifi));
    // It was a yes to download, not to upload.
    assert_eq!(s.seed(&seed).unwrap().held, Some(HoldReason::Wifi));
    next.metered_permitted = true;
    assert_eq!(next.seed_hold(&saved(&id)), Some(HoldReason::Wifi));
    // Keeping it to Wi-Fi takes the yes back.
    let keep = ItemPatch {
        wifi_only: Some(true),
        ..Default::default()
    };
    s.core.update_item(&id, keep).unwrap();
    assert!(!metered_chosen(&saved(&id)));
    s.until("still running", |c| !goes(c)).await;
    let free = ItemPatch {
        wifi_only: Some(false),
        ..Default::default()
    };
    s.core.update_item(&id, free).unwrap();
    s.core.set_metered_rules(rules(true));
    s.until("not running again", runs).await;
    s.uploads(&seed).await;
    drop(engine);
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

/// Deleting a torrent that still downloads, with its files, leaves what was there before and
/// wasn't picked; the session's own empty files go.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn deleting_a_running_torrent_leaves_what_it_never_downloaded() {
    let s = Setup::new().await;
    let source = torrent(
        "pack",
        &[
            ("a.bin", contents(41, 2 * PIECE)),
            ("b.bin", contents(42, PIECE)),
            ("mine.txt", contents(43, 40)),
            ("sub.bin", contents(44, PIECE)),
        ],
    );
    let hash = source.info_hash().unwrap();
    s.write("pack/mine.txt", b"my own notes");
    s.write("pack/other.txt", b"not in the torrent");
    let id = s.add(&source, "pack", Some(vec![0]));
    let pack = s.dl().join("pack");
    s.until("not running", |c| {
        let p = c.item_details(&id).and_then(|d| d.progress);
        p.is_some_and(|p| p.status == Status::Downloading) && pack.join("sub.bin").exists()
    })
    .await;
    s.core.delete_items(&[id], true, true).await.unwrap();
    s.until("its files are still there", |_| {
        !["a.bin", "b.bin", "sub.bin"]
            .iter()
            .any(|f| pack.join(f).exists())
    })
    .await;
    assert!(!s.managed(&hash));
    let left = |f: &str| std::fs::read(pack.join(f)).unwrap();
    assert_eq!(left("mine.txt"), b"my own notes");
    assert_eq!(left("other.txt"), b"not in the torrent");
    s.core.shutdown().await;
}

/// A file that has the name of one of the torrent's and isn't it: the session would write over
/// it, and deleting the torrent with its files would delete it. The torrent says so instead.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_torrent_does_not_take_somebody_elses_file() {
    let s = Setup::new().await;
    let failed = |id: &str| {
        let id = id.to_string();
        move |c: &Core| c.item(&id).unwrap().status == Status::Failed
    };
    let film = contents(51, 4 * PIECE);
    let of = |parts: &[(&str, Vec<u8>)]| torrent("pack", parts);
    // Longer, shorter, and one that only shares a piece with the one that is picked.
    let (long, short) = (contents(52, 5 * PIECE), contents(53, 2 * PIECE + 100));
    let pack = of(&[
        ("a.bin", contents(54, PIECE + 100)),
        ("mine.txt", contents(55, 5000)),
        ("far.txt", contents(56, 3 * PIECE)),
        ("far.bin", contents(57, PIECE)),
    ]);
    let notes = b"my own notes".to_vec();
    let cases = [
        (
            torrent("film.bin", &[("", film.clone())]),
            None,
            "film.bin",
            long,
        ),
        (
            torrent("clip.bin", &[("", film.clone())]),
            None,
            "clip.bin",
            short,
        ),
        (pack.clone(), Some(vec![0]), "pack/mine.txt", notes.clone()),
    ];
    for (source, only, file, mine) in cases {
        s.write(file, &mine);
        let id = s.add(&source, "t", only);
        s.until("it takes the file", failed(&id)).await;
        let error = s.core.item(&id).unwrap().error.unwrap();
        assert!(
            error.starts_with("The file ") && error.ends_with(" already exists."),
            "{error}"
        );
        assert_eq!(std::fs::read(s.dl().join(file)).unwrap(), mine);
        // Trying again changes nothing, and neither does deleting it with its files.
        s.core.start_items(std::slice::from_ref(&id));
        s.until("it takes the file", |c| {
            failed(&id)(c) && !c.0.state.lock().jobs.contains_key(&id)
        })
        .await;
        s.core.delete_items(&[id], true, true).await.unwrap();
        assert!(!s.managed(&source.info_hash().unwrap()));
        assert_eq!(std::fs::read(s.dl().join(file)).unwrap(), mine);
    }

    // The file is out of the way: the same row goes on.
    let id = s.add(
        &torrent("film.bin", &[("", film.clone())]),
        "film.bin",
        None,
    );
    s.until("it takes the file", failed(&id)).await;
    std::fs::rename(s.dl().join("film.bin"), s.dl().join("mine.bin")).unwrap();
    s.write("film.bin", &film);
    s.core.start_items(std::slice::from_ref(&id));
    s.completed(&id).await;

    // One it neither downloads nor touches is nobody's trouble, until it is picked.
    std::fs::remove_dir_all(s.dl().join("pack")).unwrap();
    s.write("pack/a.bin", &contents(54, PIECE + 100));
    s.write("pack/far.bin", &notes);
    let id = s.add(&pack, "pack", Some(vec![0]));
    s.until("not running", |c| hash_of(c, &id).is_some()).await;
    let error = s.core.set_torrent_files(&id, vec![0, 3]).await.unwrap_err();
    assert!(error.to_string().ends_with(" already exists."), "{error}");
    s.core.delete_items(&[id], true, true).await.unwrap();
    assert_eq!(std::fs::read(s.dl().join("pack/far.bin")).unwrap(), notes);
    s.core.shutdown().await;
}

/// What another program, or an earlier Prism, has of the torrent already is still taken over,
/// also when its files aren't as long as they will be.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_torrent_takes_over_what_is_there_of_it() {
    let s = Setup::new().await;
    let (a, b) = (contents(61, 3 * PIECE + 100), contents(62, 2 * PIECE));
    let source = torrent("show", &[("a.bin", a.clone()), ("b.bin", b.clone())]);
    // The end is missing; and only what came with the last piece of its neighbour.
    s.write("show/a.bin", &a);
    s.write("show/b.bin", &b[..PIECE - 100]);
    let id = s.add(&source, "show", None);
    s.until("not taken over", |c| received(c, &id) == 4 * PIECE as u64)
        .await;
    // Nothing in it, or nothing of it known to be right yet: it has the right size.
    let source = torrent("new.bin", &[("", a.clone())]);
    s.write("new.bin", &vec![7; a.len()]);
    let new = s.add(&source, "new.bin", None);
    s.until("refused", |c| hash_of(c, &new).is_some()).await;
    s.write("empty.bin", b"");
    let empty = s.add(&torrent("empty.bin", &[("", a)]), "empty.bin", None);
    s.until("refused", |c| hash_of(c, &empty).is_some()).await;
    s.core.shutdown().await;
}
