//! Deleting a download's files: only what is its own, and again a little later what another
//! program holds at the moment.
//!
//! Several items of the list can have the same files: the same torrent added twice, or a name that
//! came back after a file was moved away. Whoever still has them in the list keeps them.

use super::*;
use prism_engine::{FileMark, same_place, without_case};

/// When a file that is held is tried again. A virus scanner or the search lets go within seconds,
/// a player when its window is closed.
const AGAIN: [Duration; 8] = [
    Duration::from_millis(250),
    Duration::from_millis(750),
    Duration::from_secs(2),
    Duration::from_secs(4),
    Duration::from_secs(8),
    Duration::from_secs(15),
    Duration::from_secs(15),
    Duration::from_secs(15),
];

/// The title of the notice about files that stay (shown translated by the app).
pub const NOT_DELETED: &str = "A file could not be deleted";

/// The files on disk that belong to the list's other items, see [`Core::files_of_others`].
#[derive(Default)]
pub(super) struct FilesOfOthers {
    /// By their name without letter case; the disk says whether that is one file.
    files: HashMap<PathBuf, Vec<PathBuf>>,
    /// What the torrents have, and which of them count here.
    torrents: Option<(Arc<Claims>, HashSet<usize>)>,
}

impl FilesOfOthers {
    fn add(&mut self, path: PathBuf) {
        self.files
            .entry(without_case(&path))
            .or_default()
            .push(path);
    }

    pub fn has(&self, path: &Path) -> bool {
        let folded = without_case(path);
        let one = self.files.get(&folded);
        if one.is_some_and(|same| same.iter().any(|p| same_place(p, path))) {
            return true;
        }
        let Some((claims, count)) = &self.torrents else {
            return false;
        };
        let one = claims.files.get(&folded);
        one.is_some_and(|same| {
            let mut same = same.iter().filter(|(n, _)| count.contains(n));
            same.any(|(_, p)| same_place(p, path))
        }) || claims
            .folders
            .iter()
            .any(|(n, folder)| count.contains(n) && path.ancestors().any(|a| same_place(a, folder)))
    }
}

/// What the list's torrents have on the disk, read once for several deletions.
#[derive(Default)]
pub(super) struct TorrentFiles(Option<Arc<Claims>>);

#[derive(Default)]
struct Claims {
    torrents: Vec<TorrentClaim>,
    /// Their files by name without letter case, with the number of the torrent.
    files: HashMap<PathBuf, Vec<(usize, PathBuf)>>,
    /// Of torrents whose files aren't known, only the folder is.
    folders: Vec<(usize, PathBuf)>,
}

struct TorrentClaim {
    id: String,
    hash: Option<String>,
    finished_at: Option<i64>,
}

/// Deletes `files` (indexes) of a torrent in `dir`, except for those `keep` names, and returns
/// what is still there.
pub(super) fn remove_torrent_files(
    dir: &Path,
    meta: &prism_torrent::TorrentMeta,
    files: &[usize],
    flat: bool,
    keep: &dyn Fn(&Path) -> bool,
) -> Vec<Left> {
    let left = prism_torrent::delete_files_but(dir, meta, files, flat, keep);
    left.into_iter()
        .map(|path| Left {
            inside: Some(dir.to_path_buf()),
            ..Left::new(&path)
        })
        .collect()
}

/// Something that should be gone but is still there.
pub(super) struct Left {
    path: PathBuf,
    /// Prism's own folder, with everything in it. Another folder goes only when it is empty.
    whole: bool,
    /// Folders between this one and the path go too once they are empty.
    inside: Option<PathBuf>,
    /// Which file that was: another one may get its name meanwhile.
    mark: Mark,
}

#[derive(PartialEq)]
enum Mark {
    File(FileMark),
    /// Some network disks number no files.
    Changed(Option<(std::time::SystemTime, u64)>),
}

impl Mark {
    fn of(path: &Path) -> Self {
        let changed = || {
            let m = path.symlink_metadata().ok()?;
            Some((m.modified().ok()?, m.len()))
        };
        prism_engine::file_mark(path).map_or_else(|| Mark::Changed(changed()), Mark::File)
    }
}

impl Left {
    pub(super) fn new(path: &Path) -> Self {
        Left {
            path: path.to_path_buf(),
            whole: false,
            inside: None,
            mark: Mark::of(path),
        }
    }

    /// Whether it is gone, or isn't the file it was any more.
    fn try_again(&self) -> bool {
        let Ok(there) = self.path.symlink_metadata() else {
            return true;
        };
        if Mark::of(&self.path) != self.mark {
            return true;
        }
        let gone = if !there.is_dir() {
            std::fs::remove_file(&self.path)
        } else if self.whole {
            std::fs::remove_dir_all(&self.path)
        } else {
            std::fs::remove_dir(&self.path)
        };
        if !is_gone(&gone) {
            return false;
        }
        if let Some(top) = &self.inside {
            for dir in self.path.ancestors().skip(1).take_while(|d| d != top) {
                if std::fs::remove_dir(dir).is_err() {
                    break;
                }
            }
        }
        true
    }
}

fn is_gone(removed: &std::io::Result<()>) -> bool {
    match removed {
        Ok(()) => true,
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    }
}

/// Deletes the item's file and what is left of downloading it, and returns what is still there.
pub(super) fn remove_item_files(item: &DownloadItem, others: &FilesOfOthers) -> Vec<Left> {
    let mut left = Vec::new();
    // A torrent without a folder of its own has no file or folder of that name (#487).
    if file_name_stays_inside(item)
        && !jobs::torrent_flat(item)
        && has_its_file(item)
        && !others.has(&item.path())
    {
        let path = item.path();
        let is_file = path.symlink_metadata().is_ok_and(|m| !m.is_dir());
        if is_file && !is_gone(&std::fs::remove_file(&path)) {
            left.push(Left::new(&path));
        }
    }
    left.extend(remove_partial_files(item, others));
    left
}

/// Whether the file under the download's name is its own. Until it is finished it writes into a
/// part file, and one that hasn't begun has only a name for the list: a file that is called so is
/// the user's, or the one it is to replace.
fn has_its_file(item: &DownloadItem) -> bool {
    match item.status {
        _ if item.kind == ItemKind::Torrent => jobs::torrent_began(item),
        // The second one without its job (`Core::drop_job`): its file is only being checked.
        Status::Completed | Status::Processing => true,
        // The check found something in it.
        _ => {
            item.finished_at.is_some()
                && item.resume.is_none()
                && item.size == Some(item.downloaded)
        }
    }
}

/// Whether the item's file name, joined to its folder, stays in that folder. A name can come
/// from outside (a torrent's, an imported list's): `..`, a root or a drive in it would make a
/// delete with files remove something else (GHSA-p4jr-mgjh-7vfr).
pub(super) fn file_name_stays_inside(item: &DownloadItem) -> bool {
    use std::path::Component;
    !item.file_name.is_empty()
        && Path::new(&item.file_name)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
}

/// Where the engine keeps the in-progress file (may differ from the item's current name).
pub(super) fn resume_part_path(item: &DownloadItem) -> Option<PathBuf> {
    let r = item.resume.as_ref()?;
    r.get("part_path")
        .or_else(|| r.get("partPath"))
        .and_then(|v| v.as_str())
        .map(PathBuf::from)
}

/// Where a download that isn't a torrent keeps its data by its name: the in-progress file, the
/// folder beside it and a video's work folder. Only for looking, not for deleting: another
/// download can have the same name.
pub(super) fn work_paths(item: &DownloadItem) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if file_name_stays_inside(item) {
        for end in [".prismpart", ".prismpart.d"] {
            paths.push(prism_engine::filename::part_path_for(&item.path(), end));
        }
    }
    if item.kind == ItemKind::Video {
        paths.push(jobs::video_temp_dir(item));
    }
    paths
}

/// The in-progress file, its sidecar directory and a video's temp folder. Returns what is still
/// there.
pub(super) fn remove_partial_files(item: &DownloadItem, others: &FilesOfOthers) -> Vec<Left> {
    let mut left = Vec::new();
    // The session writes into the files themselves.
    if item.kind == ItemKind::Torrent {
        return left;
    }
    let mut file = |path: &Path| {
        if prism_engine::remove_part_file(path).is_err() {
            left.push(Left::new(path));
        }
    };
    let mut folders = Vec::new();
    if let Some(part) = resume_part_path(item).filter(|p| !others.has(p)) {
        // Only Prism's own partial files/folders (the path may come from an imported list).
        let name = part
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if name.ends_with(".prismpart.d") && part.is_dir() {
            folders.push(part);
        } else if name.ends_with(".prismpart") {
            file(&part);
        }
    }
    if file_name_stays_inside(item) {
        let mut part = item.path().into_os_string();
        part.push(".prismpart");
        let part = PathBuf::from(part);
        if !others.has(&part) {
            file(&part);
        }
        let mut side = part.into_os_string();
        side.push(".d");
        let side = PathBuf::from(side);
        if !others.has(&side) {
            folders.push(side);
        }
    }
    if item.kind == ItemKind::Video {
        folders.push(jobs::video_temp_dir(item));
    }
    for folder in folders {
        if !is_gone(&std::fs::remove_dir_all(&folder)) {
            left.push(Left {
                whole: true,
                ..Left::new(&folder)
            });
        }
    }
    left
}

impl Core {
    /// Ends a download's job, whose files are not wanted any more, and returns the download as
    /// the job left it. One that had just put the whole file into its place has it, although the
    /// list doesn't say so yet; any other has none, whatever it was doing.
    ///
    /// The job is asked after it was cancelled: either it sees that and leaves nothing, or its
    /// file is here.
    pub(super) fn drop_job(&self, id: &str, delete_files: bool) -> Option<DownloadItem> {
        let (job, item) = {
            let mut st = self.0.state.lock();
            (st.jobs.remove(id), st.items.get(id).cloned())
        };
        let mut item = item?;
        let Some(job) = job else { return Some(item) };
        job.cancel(delete_files);
        item.status = Status::Paused;
        if let Some(path) = job.finished_file()
            && let (Some(dir), Some(name)) = (path.parent(), path.file_name())
        {
            item.save_dir = dir.to_path_buf();
            item.file_name = name.to_string_lossy().into_owned();
            item.status = Status::Completed;
            self.0.state.lock().dropped.insert(job.serial());
        }
        Some(item)
    }

    /// The files on disk that belong to the list's other items. Two items can have the same name
    /// (one failed or its file was moved away, then the other came): deleting one used to delete
    /// the file the other was still writing (#392, #433).
    pub(super) fn files_of_others(&self, item: &DownloadItem) -> FilesOfOthers {
        let st = self.0.state.lock();
        let mut files = FilesOfOthers::default();
        for other in st.items.values().filter(|o| o.id != item.id) {
            let running = st.jobs.get(&other.id).and_then(Job::part_path);
            if let Some(part) = running.or_else(|| resume_part_path(other)) {
                files.add(part);
            }
            if other.status == Status::Completed
                && is_newer(item, other.finished_at)
                && !other.file_name.is_empty()
                && other.kind != ItemKind::Torrent
            {
                files.add(other.path());
            }
        }
        files
    }

    /// What the list's unfinished downloads write into, and everything its torrents have.
    pub(super) fn files_in_use(&self) -> FilesOfOthers {
        let mut files = FilesOfOthers::default();
        {
            let st = self.0.state.lock();
            for i in st.items.values() {
                let running = st.jobs.get(&i.id).and_then(Job::part_path);
                if let Some(part) = running.or_else(|| resume_part_path(i)) {
                    files.add(part);
                }
                // In the trash with its file.
                if i.status == Status::Completed && i.trashed && i.kind != ItemKind::Torrent {
                    files.add(i.path());
                }
            }
        }
        let claims = self.torrent_claims();
        let all = (0..claims.torrents.len()).collect();
        files.torrents = Some((Arc::new(claims), all));
        files
    }

    /// [`Self::files_of_others`] with the files of the other torrents: for deleting finished
    /// files, not only what is left of a download.
    pub(super) fn all_files_of_others(
        &self,
        item: &DownloadItem,
        torrents: &mut TorrentFiles,
    ) -> FilesOfOthers {
        let mut files = self.files_of_others(item);
        let claims = torrents
            .0
            .get_or_insert_with(|| Arc::new(self.torrent_claims()))
            .clone();
        let hash = torrent_identity(item);
        let count: HashSet<usize> = {
            let st = self.0.state.lock();
            let counts = |c: &TorrentClaim| {
                // The same torrent has the very same files, whichever of them was first. Of
                // others, the file is the one's that came last.
                let same = hash.is_some() && hash == c.hash;
                c.id != item.id
                    && (same || is_newer(item, c.finished_at))
                    // It may be deleted by now.
                    && st.items.get(&c.id).is_some_and(|i| has_files(&st, i))
            };
            let all = claims.torrents.iter().enumerate();
            all.filter(|(_, c)| counts(c)).map(|(n, _)| n).collect()
        };
        files.torrents = Some((claims, count));
        files
    }

    fn torrent_claims(&self) -> Claims {
        let ids: Vec<String> = {
            let st = self.0.state.lock();
            let torrents = st.items.values().filter(|i| i.kind == ItemKind::Torrent);
            let theirs = torrents.filter(|i| has_files(&st, i));
            theirs.map(|i| i.id.clone()).collect()
        };
        let mut claims = Claims::default();
        // One by one: each has its whole `.torrent` with it.
        for id in ids {
            let Some(item) = self.item(&id) else { continue };
            let n = claims.torrents.len();
            claims.torrents.push(TorrentClaim {
                hash: torrent_identity(&item),
                // One that isn't finished is still at work on its files.
                finished_at: Some(match item.status {
                    Status::Completed => item.finished_at.unwrap_or(0),
                    _ => i64::MAX,
                }),
                id,
            });
            let Some(files) = jobs::torrent_item_files(&item) else {
                if !item.file_name.is_empty() {
                    claims.folders.push((n, item.path()));
                }
                continue;
            };
            for f in files {
                let same = claims.files.entry(without_case(&f)).or_default();
                same.push((n, f));
            }
        }
        claims
    }

    /// Takes an item's torrent out of the session and, when asked (`others` says what to leave),
    /// deletes its files; returns those that are still there. Another item that has the torrent
    /// in the session keeps it, with its files.
    pub(super) async fn forget_torrent(
        &self,
        item: &DownloadItem,
        others: Option<FilesOfOthers>,
    ) -> Vec<Left> {
        let mut meta = None;
        let hash = jobs::torrent_hash(item);
        if let Some((t, hash)) = self
            .0
            .torrent
            .get()
            .zip(hash)
            .filter(|(t, h)| t.is_managed(h))
        {
            if self.torrent_in_use(&hash, &item.id) {
                return Vec::new();
            }
            meta = t.meta(&hash);
            // Never with its files: the session would delete every file the torrent names, also
            // one that was there before and one that another item has.
            if let Err(e) = t.remove(&hash, false).await {
                tracing::warn!(id = %item.id, "the torrent stays in the session: {e:#}");
            }
        }
        // It isn't in the session when it is finished, was trashed before, or Prism just started.
        // One that never was has nothing: files of its names were there before it.
        let Some(others) = others.filter(|_| jobs::torrent_began(item)) else {
            return Vec::new();
        };
        let Some(meta) = jobs::torrent_layout(item).or(meta) else {
            // Added by an older Prism. Only a finished one surely has the file of its name.
            return match item.status {
                Status::Completed => remove_item_files(item, &others),
                _ => Vec::new(),
            };
        };
        let dir = item.save_dir.clone();
        let flat = jobs::torrent_flat(item);
        // One it never downloaded isn't its own.
        let mine = jobs::torrent_own_files(item)
            .unwrap_or_else(|| meta.files.iter().map(|f| f.index).collect());
        tokio::task::spawn_blocking(move || {
            remove_torrent_files(&dir, &meta, &mine, flat, &|p| others.has(p))
        })
        .await
        .unwrap_or_default()
    }

    /// Goes on deleting `left` in the background for a while. What stays is told.
    pub(super) fn remove_again(&self, left: Vec<Left>) {
        self.remove_again_after(left, &AGAIN);
    }

    pub(super) fn remove_again_after(&self, mut left: Vec<Left>, waits: &'static [Duration]) {
        if left.is_empty() {
            return;
        }
        let weak = Arc::downgrade(&self.0);
        self.0.runtime.spawn(async move {
            for wait in waits {
                tokio::time::sleep(*wait).await;
                let Some(inner) = weak.upgrade() else { return };
                let core = Core(inner);
                let tried = tokio::task::spawn_blocking(move || {
                    left.retain(|l| !core.is_wanted(&l.path) && !l.try_again());
                    left
                });
                match tried.await {
                    Ok(still) if !still.is_empty() => left = still,
                    _ => return,
                }
            }
            // An empty folder that stays is no news.
            left.retain(|l| l.whole || !l.path.is_dir());
            let Some(inner) = weak.upgrade().filter(|_| !left.is_empty()) else {
                return;
            };
            let names: Vec<String> = left
                .iter()
                .filter_map(|l| Some(l.path.file_name()?.to_string_lossy().into_owned()))
                .collect();
            tracing::warn!("{} files are held and stay: {names:?}", left.len());
            Core(inner).emit(CoreEvent::Notify {
                title: NOT_DELETED.into(),
                body: names.join("\n"),
            });
        });
    }

    /// Whether a download of the list has, or is about to have, a file there: added again
    /// meanwhile, say.
    fn is_wanted(&self, path: &Path) -> bool {
        let folded = without_case(path);
        let near: Vec<DownloadItem> = {
            let st = self.0.state.lock();
            let mut near = Vec::new();
            for i in st.items.values().filter(|i| !i.trashed) {
                let part = st.jobs.get(&i.id).and_then(Job::part_path);
                let part = part.or_else(|| resume_part_path(i));
                if part.is_some_and(|p| same_place(&p, path)) {
                    return true;
                }
                if folded.starts_with(without_case(&i.save_dir)) {
                    near.push(i.clone());
                }
            }
            near
        };
        near.iter().any(|i| match i.kind {
            ItemKind::Torrent => jobs::torrent_item_files(i).map_or_else(
                || path.starts_with(i.path()),
                |files| files.iter().any(|f| same_place(f, path)),
            ),
            _ => !i.file_name.is_empty() && same_place(&i.path(), path),
        })
    }
}

/// Whether a torrent has anything on the disk. One that got nothing yet doesn't, nor does one in
/// the trash whose files were deleted.
fn has_files(st: &State, item: &DownloadItem) -> bool {
    item.status == Status::Completed
        || item.downloaded > 0
        || st.jobs.contains_key(&item.id)
        || st.starting.contains_key(&item.id)
}

/// Whether a file with the name of both is more likely the other one's: it came later, or `item`
/// never had one.
fn is_newer(item: &DownloadItem, other: Option<i64>) -> bool {
    item.status != Status::Completed || other > item.finished_at
}

fn torrent_identity(item: &DownloadItem) -> Option<String> {
    jobs::torrent_hash(item)
        .or_else(|| jobs::torrent_source(item).ok()?.info_hash())
        .map(|h| h.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The antivirus found something in the finished file: it failed, but the file is there and
    /// "Delete with the file" has to take it.
    #[test]
    fn a_file_with_a_virus_is_the_downloads_own() {
        let mut item = DownloadItem {
            status: Status::Failed,
            size: Some(5),
            downloaded: 5,
            ..Default::default()
        };
        assert!(!has_its_file(&item));
        item.finished_at = Some(1);
        assert!(has_its_file(&item));
        // Its file was deleted with it, and it was taken out of the trash.
        item.downloaded = 0;
        assert!(!has_its_file(&item));
    }

    #[cfg(windows)]
    fn hold(path: &Path) -> std::fs::File {
        use std::os::windows::fs::OpenOptionsExt;
        let mut alone = std::fs::OpenOptions::new();
        alone.read(true).share_mode(0).open(path).unwrap()
    }

    #[cfg(windows)]
    async fn core(dir: &Path) -> Core {
        let core = Core::start(CoreOptions {
            data_dir: dir.join("data"),
            ipc: false,
            clipboard: false,
        });
        core.await.unwrap()
    }

    #[cfg(windows)]
    fn finished(core: &Core, dir: &Path, name: &str) -> (String, PathBuf) {
        let item = DownloadItem {
            id: name.into(),
            file_name: name.into(),
            save_dir: dir.to_path_buf(),
            status: Status::Completed,
            finished_at: Some(1),
            ..Default::default()
        };
        std::fs::write(item.path(), b"x").unwrap();
        let of = (item.id.clone(), item.path());
        core.0.state.lock().items.insert(item.id.clone(), item);
        of
    }

    /// Deleted "with its files" while a player or a scanner has the file open.
    #[cfg(windows)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_held_file_is_deleted_once_it_is_let_go() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path()).await;
        let (id, path) = finished(&core, dir.path(), "film.mp4");
        let held = hold(&path);
        core.delete_items(&[id], true, true).await.unwrap();
        assert!(path.exists());
        tokio::time::sleep(Duration::from_millis(400)).await;
        drop(held);
        let since = std::time::Instant::now();
        while path.exists() {
            assert!(since.elapsed() < Duration::from_secs(30), "it stays");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        core.shutdown().await;
    }

    #[cfg(windows)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_file_that_stays_is_told_and_a_new_one_is_left_alone() {
        const SOON: [Duration; 3] = [Duration::from_millis(100); 3];
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path()).await;
        let mut events = core.subscribe();
        let (_, path) = finished(&core, dir.path(), "film.mp4");
        core.0.state.lock().items.clear();
        let held = hold(&path);
        core.remove_again_after(vec![Left::new(&path)], &SOON);
        let told = tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                if let Ok(CoreEvent::Notify { title, body }) = events.recv().await {
                    return (title, body);
                }
            }
        });
        let told = told.await.unwrap();
        assert_eq!(told, (NOT_DELETED.to_string(), "film.mp4".to_string()));
        drop(held);

        // The name belongs to another file by the time it is tried again.
        let left = Left::new(&path);
        std::fs::remove_file(&path).unwrap();
        std::fs::write(&path, b"new").unwrap();
        assert!(left.try_again() && path.exists());
        // It is a download of the list again.
        let left = Left::new(&path);
        finished(&core, dir.path(), "film.mp4");
        core.remove_again_after(vec![left], &SOON);
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert!(path.exists());
        // Nobody's: gone.
        core.0.state.lock().items.clear();
        assert!(Left::new(&path).try_again() && !path.exists());
        core.shutdown().await;
    }

    #[test]
    fn a_file_is_anothers_as_the_disk_compares_names() {
        let dir = tempfile::tempdir().unwrap();
        let p = |n: &str| dir.path().join(n);
        let mut others = FilesOfOthers::default();
        others.add(p("Film.mp4"));
        assert!(others.has(&p("Film.mp4")) && !others.has(&p("Film2.mp4")));
        std::fs::write(p("Film.mp4"), b"a").unwrap();
        assert_eq!(others.has(&p("film.MP4")), p("film.MP4").exists());
        std::fs::write(p("film.MP4"), b"b").unwrap();
        let one = std::fs::read(p("Film.mp4")).unwrap() == b"b";
        assert_eq!(others.has(&p("film.MP4")), one);
    }
}
