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
    s.until("not running again", |c| received(c, &id) == a.len() as u64)
        .await;
    assert!(s.managed(&hash));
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
    s.core.shutdown().await;
}
