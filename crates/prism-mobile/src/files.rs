//! The Files screen: everything Prism made on this device, its space, and what can be done with
//! a file. Only files in Prism's own folders and files of the list are ever touched.

use crate::types::*;
use crate::{Prism, error_of, fail};
use prism_core::categories;
use prism_core::manager::Unfinished;
use prism_core::model::Status as CoreStatus;
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct LibraryFile {
    pub path: String,
    pub name: String,
    /// The folder it's in, below the download folder ("" = right in it).
    pub folder: String,
    pub size: u64,
    /// Milliseconds since 1970.
    pub changed_at: i64,
    pub category: String,
    /// The download it came from, when it's in the list.
    pub item_id: Option<String>,
    /// A folder (a torrent of several files, an extracted archive).
    pub is_folder: bool,
    pub title: Option<String>,
    pub thumbnail: Option<String>,
    pub duration: Option<f64>,
    pub icon: String,
    pub tint: String,
}

/// What became of the files [`Prism::move_files`] was asked to move.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct MovedFiles {
    pub moved: Vec<MovedFile>,
    /// What stayed where it was, and why.
    pub kept: Vec<KeptFile>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct MovedFile {
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct KeptFile {
    pub path: String,
    pub why: Text,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct CategorySize {
    pub category: String,
    pub files: u32,
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Storage {
    pub free: u64,
    /// Exactly [`Self::categories`] and [`Self::unfinished`] together. The trash and the cache come
    /// on top of it.
    pub used_by_prism: u64,
    /// Finished files.
    pub categories: Vec<CategorySize>,
    /// Unfinished downloads: a kind of its own next to the categories.
    pub unfinished: u64,
    /// Files of downloads in the trash, finished or not.
    pub trash: u64,
    /// Pictures of videos and other things that come again when needed.
    pub cache: u64,
    /// The downloads behind [`Self::unfinished`], the largest first. Together they may be less:
    /// something can be left of a download that isn't in the list any more.
    #[uniffi(default = [])]
    pub unfinished_downloads: Vec<UnfinishedDownload>,
}

/// An unfinished download and what it takes on the disk.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct UnfinishedDownload {
    pub id: String,
    pub bytes: u64,
}

/// In the cache folder: stores for a run that couldn't open its own (see `start_prism`).
pub(crate) const SPARE: &str = "spare";
/// Something in the cache younger than this may still be in use.
const FRESH: std::time::Duration = std::time::Duration::from_secs(3600);

/// Folders deeper than this, or more files than this, aren't walked.
const DEPTH: usize = 6;
const MOST_FILES: usize = 20_000;

fn changed_at(m: &std::fs::Metadata) -> i64 {
    m.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as i64)
}

/// Data that is still coming: `name.prism`, `name.part`, `name.ytdl`…
fn unfinished(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.starts_with('.')
        || half_made(&n)
        || [
            ".prism",
            ".part",
            ".ytdl",
            ".prismpart",
            ".prismpart.d",
            ".tmp",
            ".prism-part",
        ]
        .iter()
        .any(|e| n.ends_with(e))
}

/// What ffmpeg is just writing: `name.prismtmp.mp4`, and `name.prismmeta.txt` beside it.
fn half_made(name: &str) -> bool {
    name.contains(".prismtmp.") || name.ends_with(".prismmeta.txt")
}

/// The [`half_made`] ones in `dir` that nobody has written into for [`FRESH`].
fn left_half_made(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(list) = std::fs::read_dir(dir) else {
        return;
    };
    for e in list.flatten() {
        // The entry's own kind: a link isn't followed.
        let Ok(m) = std::fs::symlink_metadata(e.path()) else {
            continue;
        };
        if m.is_dir() && depth > 0 {
            left_half_made(&e.path(), depth - 1, out);
        } else if m.is_file()
            && half_made(&e.file_name().to_string_lossy())
            && (m.modified().ok())
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|t| t > FRESH)
        {
            out.push(e.path());
        }
    }
}

pub(crate) fn folder_size(dir: &Path, depth: usize) -> u64 {
    let Ok(list) = std::fs::read_dir(dir) else {
        return 0;
    };
    list.flatten()
        .map(|e| match e.metadata() {
            Ok(m) if m.is_dir() && depth > 0 => folder_size(&e.path(), depth - 1),
            Ok(m) if m.is_file() => m.len(),
            _ => 0,
        })
        .sum()
}

struct Walk<'a> {
    root: &'a Path,
    skip: HashSet<PathBuf>,
    /// One folder may lie in another: a file that came twice would be twice in Files.
    seen: HashSet<PathBuf>,
    out: Vec<LibraryFile>,
    unfinished: u64,
    categories: Vec<prism_core::model::Category>,
}

impl Walk<'_> {
    fn go(&mut self, dir: &Path, depth: usize) {
        if !self.seen.insert(dir.to_path_buf()) {
            return;
        }
        let Ok(list) = std::fs::read_dir(dir) else {
            return;
        };
        for e in list.flatten() {
            if self.out.len() >= MOST_FILES {
                return;
            }
            self.take(&e, depth);
        }
    }

    fn take(&mut self, e: &std::fs::DirEntry, depth: usize) {
        let path = e.path();
        // A link could lead out of the folder.
        let Ok(m) = std::fs::symlink_metadata(&path) else {
            return;
        };
        let name = e.file_name().to_string_lossy().into_owned();
        if self.skip.contains(&path) || m.file_type().is_symlink() {
            return;
        }
        if unfinished(&name) {
            self.unfinished += if m.is_dir() {
                folder_size(&path, DEPTH)
            } else {
                m.len()
            };
            return;
        }
        if m.is_dir() {
            if depth > 0 {
                self.go(&path, depth - 1);
            }
            return;
        }
        let category = categories::classify(&self.categories, &name);
        self.out.push(self.file(&path, &m, category));
    }

    /// Of a folder that isn't Prism's own only what was made of its downloads there.
    fn beside(&mut self, made: &Beside) {
        for dir in made.0.keys() {
            if self.seen.contains(dir) {
                continue;
            }
            for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let folder = e.file_type().is_ok_and(|t| t.is_dir());
                if self.out.len() < MOST_FILES && made.has(dir, &e.file_name(), folder) {
                    self.take(&e, DEPTH);
                }
            }
        }
    }

    fn file(&self, path: &Path, m: &std::fs::Metadata, category: String) -> LibraryFile {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let (icon, tint) =
            crate::texts::file_visual(&name, prism_core::model::ItemKind::Http, &category);
        LibraryFile {
            folder: path
                .parent()
                .and_then(|p| p.strip_prefix(self.root).ok())
                .map(path_text)
                .unwrap_or_default(),
            path: path_text(path),
            size: m.len(),
            changed_at: changed_at(m),
            category,
            item_id: None,
            is_folder: m.is_dir(),
            title: None,
            thumbnail: None,
            duration: None,
            icon: icon.into(),
            tint: tint.into(),
            name,
        }
    }
}

/// What Prism makes of a finished download comes beside it: `clip.mp4` gives `clip.gif` and
/// `clip (0.05-0.12).gif`, `box.zip` the folder `box`. When the download lies in a folder of the
/// person's own (picked for it, or the default one from before), only this is Prism's there.
/// By the folder: the downloads' names without the ending, and whether it is an archive.
struct Beside(HashMap<PathBuf, HashMap<String, bool>>);

impl Beside {
    fn of(items: &[prism_core::model::DownloadItem]) -> Self {
        let mut by: HashMap<PathBuf, HashMap<String, bool>> = HashMap::new();
        for i in items {
            if i.status != CoreStatus::Completed || i.trashed {
                continue;
            }
            let name = Path::new(&i.file_name);
            let Some(stem) = name.file_stem().map(|s| s.to_string_lossy()) else {
                continue;
            };
            let packed = prism_core::archive::is_archive_name(&i.file_name);
            let names = by.entry(i.save_dir.clone()).or_default();
            // `box.tar.gz` gives `box`.
            for n in [&*stem, stem.strip_suffix(".tar").unwrap_or(&stem)] {
                *names.entry(n.to_owned()).or_default() |= packed;
            }
        }
        Self(by)
    }

    fn has(&self, dir: &Path, name: &std::ffi::OsStr, folder: bool) -> bool {
        let Some(names) = self.0.get(dir) else {
            return false;
        };
        let name = name.to_string_lossy();
        let of = |n: &str| names.get(n).is_some_and(|packed| *packed || !folder);
        let mut ends = name
            .char_indices()
            .filter(|(i, c)| *c == '.' && !folder || name[*i..].starts_with(" ("))
            .map(|(i, _)| i);
        folder && of(&name) || ends.any(|i| of(&name[..i]))
    }

    /// It, or the folder it is in.
    fn holds(&self, path: &Path) -> bool {
        path.ancestors().any(|p| {
            let (Some(dir), Some(name)) = (p.parent(), p.file_name()) else {
                return false;
            };
            self.0.contains_key(dir) && self.has(dir, name, p != path || p.is_dir())
        })
    }
}

impl Prism {
    /// The finished files, and what is there of unfinished downloads that the list doesn't know.
    fn library_now(&self, known: &[Unfinished]) -> (Vec<LibraryFile>, u64) {
        let b = self.core.bootstrap();
        let root = b.settings.downloads.default_dir.clone();
        let mut walk = Walk {
            root: &root,
            skip: known.iter().flat_map(|u| u.paths.clone()).collect(),
            seen: HashSet::new(),
            out: Vec::new(),
            unfinished: 0,
            categories: b.categories.clone(),
        };
        let mut finished = Vec::new();
        // The finished ones first: another download, unfinished or in the trash, may have the same
        // name, and the file is there all the same.
        let (done, rest): (Vec<_>, Vec<_>) =
            (b.items.iter()).partition(|i| i.status == CoreStatus::Completed && !i.trashed);
        for i in done {
            let path = i.path();
            let Ok(m) = std::fs::metadata(&path) else {
                continue;
            };
            let mut f = walk.file(&path, &m, i.category.clone());
            f.item_id = Some(i.id.clone());
            if m.is_dir() {
                f.size = i.size.unwrap_or_else(|| folder_size(&path, DEPTH));
                f.icon = "folder".into();
            }
            if let Some(t) = i.finished_at {
                f.changed_at = t;
            }
            if let Some(media) = &i.media {
                f.title = media.title.clone();
                f.thumbnail = media.thumbnail.clone();
                f.duration = media.section.map(|s| s.end - s.start).or(media.duration);
            }
            // Two downloads of one file are one file here.
            if walk.skip.insert(path) {
                finished.push(f);
            }
        }
        // The finished file of one that is downloaded again is there until the new one is.
        let own = |i: &&&_| !prism_core::manager::to_be_replaced(i);
        walk.skip.extend(rest.iter().filter(own).map(|i| i.path()));
        walk.go(&root, DEPTH);
        for dir in [
            b.settings.send.receive_dir(&b.settings.downloads),
            PathBuf::from(b.settings.connection.torrent_folder.trim()),
            // Its own one stays Prism's when downloads go elsewhere; no other app sees into it.
            PathBuf::from(&self.config.download_dir),
        ] {
            if !dir.as_os_str().is_empty() && !dir.starts_with(&root) {
                walk.go(&dir, DEPTH);
            }
        }
        walk.beside(&Beside::of(&b.items));
        let unfinished = walk.unfinished;
        let mut all = finished;
        all.append(&mut walk.out);
        all.sort_by_key(|f| std::cmp::Reverse(f.changed_at));
        (all, unfinished)
    }

    /// Whether the app may change or delete `path`: it's in one of Prism's folders, or a file
    /// of the list.
    pub(crate) fn ours(&self, path: &Path) -> bool {
        if path.components().any(|c| c == Component::ParentDir) || !path.is_absolute() {
            return false;
        }
        let s = self.core.settings();
        let mut roots = vec![
            s.downloads.default_dir.clone(),
            PathBuf::from(&self.config.download_dir),
            s.send.receive_dir(&s.downloads),
            PathBuf::from(s.connection.torrent_folder.trim()),
        ];
        roots.extend(
            self.core
                .bootstrap()
                .categories
                .into_iter()
                .filter_map(|c| c.save_dir),
        );
        roots
            .iter()
            .any(|r| !r.as_os_str().is_empty() && path.starts_with(r) && path != r)
            || self.item_of(path).is_some()
            || Beside::of(&self.core.bootstrap().items).holds(path)
    }

    fn item_of(&self, path: &Path) -> Option<String> {
        self.core
            .bootstrap()
            .items
            .into_iter()
            .find(|i| i.status == CoreStatus::Completed && !i.trashed && i.path() == path)
            .map(|i| i.id)
    }

    /// The system ended the app in the middle of a conversion: nobody goes on with what is there
    /// of it, the next one begins anew, and the person can't see it.
    pub(crate) async fn clear_half_made(&self) {
        let b = self.core.bootstrap();
        let root = b.settings.downloads.default_dir.clone();
        // The results lie beside their files, wherever these are.
        let mut beside: HashSet<PathBuf> = (b.items.iter())
            .filter(|i| i.status == CoreStatus::Completed && !i.save_dir.starts_with(&root))
            .map(|i| i.save_dir.clone())
            .collect();
        beside.insert(b.settings.send.receive_dir(&b.settings.downloads));
        let _ = tokio::task::spawn_blocking(move || {
            let mut old = Vec::new();
            left_half_made(&root, DEPTH, &mut old);
            for dir in beside.iter().filter(|d| !d.starts_with(&root)) {
                left_half_made(dir, 0, &mut old);
            }
            for path in old {
                if let Err(e) = std::fs::remove_file(&path) {
                    tracing::warn!("half a conversion stays: {e}");
                }
            }
        })
        .await;
    }

    /// Keeps the cache folder small. The system may empty it too.
    pub(crate) async fn trim_cache(&self) {
        let dir = self.cache_dir.join("pictures");
        let _ = tokio::task::spawn_blocking(move || {
            let Ok(list) = std::fs::read_dir(&dir) else {
                return;
            };
            let mut files: Vec<_> = list
                .flatten()
                .filter_map(|e| {
                    let m = e.metadata().ok()?;
                    Some((m.modified().ok()?, m.len(), e.path()))
                })
                .collect();
            files.sort_by_key(|f| std::cmp::Reverse(f.0));
            let mut sum = 0;
            for (_, size, path) in files {
                sum += size;
                if sum > 200 << 20 {
                    let _ = std::fs::remove_file(path);
                }
            }
        })
        .await;
    }
}

#[uniffi::export]
impl Prism {
    /// Everything finished, newest first: the list's files and whatever else is in Prism's
    /// folders (extracted, converted and received files).
    pub async fn library(self: Arc<Self>) -> Result<Vec<LibraryFile>, PrismError> {
        let me = self.clone();
        self.blocking(move || Ok(me.library_now(&me.core.unfinished_on_disk()).0))
            .await
    }

    pub async fn storage(self: Arc<Self>) -> Result<Storage, PrismError> {
        let me = self.clone();
        self.blocking(move || {
            let known = me.core.unfinished_on_disk();
            let (files, left) = me.library_now(&known);
            let mut by: HashMap<String, CategorySize> = HashMap::new();
            for f in &files {
                let c = by.entry(f.category.clone()).or_insert(CategorySize {
                    category: f.category.clone(),
                    files: 0,
                    bytes: 0,
                });
                c.files += 1;
                c.bytes += f.size;
            }
            let mut categories: Vec<_> = by.into_values().collect();
            categories.sort_by_key(|c| std::cmp::Reverse(c.bytes));
            let b = me.core.bootstrap();
            // Two downloads of one file are one file here too.
            let mut counted: HashSet<PathBuf> =
                files.iter().map(|f| PathBuf::from(&f.path)).collect();
            let finished_trash = b
                .items
                .iter()
                .filter(|i| i.trashed && i.status == CoreStatus::Completed)
                .filter(|i| counted.insert(i.path()))
                .filter_map(|i| Some((i, std::fs::metadata(i.path()).ok()?)))
                .map(|(i, m)| match m.is_dir() {
                    true => i.size.unwrap_or_else(|| folder_size(&i.path(), DEPTH)),
                    false => m.len(),
                })
                .sum::<u64>();
            let unfinished_trash = known.iter().filter(|u| u.trashed);
            let trash = finished_trash + unfinished_trash.map(|u| u.bytes).sum::<u64>();
            let mut downloads: Vec<_> = known
                .into_iter()
                .filter(|u| !u.trashed && u.bytes > 0)
                .map(|u| UnfinishedDownload {
                    id: u.id,
                    bytes: u.bytes,
                })
                .collect();
            downloads.sort_by_key(|u| std::cmp::Reverse(u.bytes));
            let unfinished = left + downloads.iter().map(|u| u.bytes).sum::<u64>();
            Ok(Storage {
                free: prism_core::platform::available_space(&b.settings.downloads.default_dir)
                    .unwrap_or(0),
                used_by_prism: categories.iter().map(|c| c.bytes).sum::<u64>() + unfinished,
                categories,
                unfinished,
                trash,
                cache: folder_size(&me.cache_dir, DEPTH),
                unfinished_downloads: downloads,
            })
        })
        .await
    }

    /// Deletes what comes again when needed. What may be in use right now stays: a file another
    /// app gave Prism an hour ago or less, and all of those while something is being sent or
    /// converted.
    pub async fn clear_cache(self: Arc<Self>) -> Result<(), PrismError> {
        let me = self.clone();
        self.blocking(move || {
            use prism_core::media::JobState;
            let over = |s| matches!(s, JobState::Done | JobState::Failed | JobState::Cancelled);
            let busy = me.send.transfers().iter().any(|t| !t.state.is_over())
                || me.core.media_jobs().iter().any(|j| !over(j.state));
            clear(&me.cache_dir, busy).map_err(error_of)
        })
        .await
    }

    /// Renames a file; the extension stays when the new name has none. Its new path.
    pub async fn rename_file(
        self: Arc<Self>,
        path: String,
        name: String,
    ) -> Result<String, PrismError> {
        let me = self.clone();
        self.blocking(move || {
            let from = PathBuf::from(&path);
            if !me.ours(&from) {
                return Err(fail("This file isn't in Prism's folders.", Fix::None));
            }
            let mut name = prism_core::manager::sanitize_name(name.trim());
            if name.is_empty() || name == "." || name == ".." {
                return Err(fail("Give it a name.", Fix::None));
            }
            if from.is_file()
                && let Some(ext) = from.extension()
                && Path::new(&name).extension().is_none()
            {
                name = format!("{name}.{}", ext.to_string_lossy());
            }
            let to = from.with_file_name(&name);
            if to == from {
                return Ok(path);
            }
            if let Some(id) = me.item_of(&from) {
                let patch = prism_core::manager::ItemPatch {
                    file_name: Some(name),
                    ..Default::default()
                };
                return Ok(path_text(&me.update_item(&id, patch)?.path()));
            }
            let _one = me.moving.lock();
            if crate::downloads::taken(&from, &to) {
                return Err(fail("A file with this name is already here.", Fix::None));
            }
            std::fs::rename(&from, &to).map_err(error_of)?;
            Ok(path_text(&to))
        })
        .await
    }

    /// Moves files and folders into `dir`, also those that aren't in the list. A taken name gets a
    /// number, nothing is replaced, and one that can't be moved doesn't stop the others.
    pub async fn move_files(
        self: Arc<Self>,
        paths: Vec<String>,
        dir: String,
    ) -> Result<MovedFiles, PrismError> {
        let me = self.clone();
        self.blocking(move || {
            let _one = me.moving.lock();
            let mut out = MovedFiles {
                moved: Vec::new(),
                kept: Vec::new(),
            };
            let mut ours = Vec::new();
            for path in paths {
                if me.ours(Path::new(&path)) {
                    ours.push(PathBuf::from(path));
                } else {
                    let why = Text::new("This file isn't in Prism's folders.");
                    out.kept.push(KeptFile { path, why });
                }
            }
            let done = me.core.move_files(&ours, Path::new(&dir));
            out.moved
                .extend(done.moved.iter().map(|(from, to)| MovedFile {
                    from: path_text(from),
                    to: path_text(to),
                }));
            out.kept
                .extend(done.kept.iter().map(|(path, why)| KeptFile {
                    path: path_text(path),
                    why: crate::texts::error(why).0,
                }));
            Ok(out)
        })
        .await
    }

    /// Deletes files for good. The screen asks first. How many are gone; an error only when none
    /// is.
    pub async fn delete_files(self: Arc<Self>, paths: Vec<String>) -> Result<u32, PrismError> {
        let me = self.clone();
        self.change(async move {
            let (mut deleted, mut failed) = (0, None);
            for p in paths.iter().map(PathBuf::from) {
                if !me.ours(&p) {
                    continue;
                }
                let gone = match me.item_of(&p) {
                    Some(id) => me.core.delete_items(&[id], true, true).await,
                    None if p.is_dir() => std::fs::remove_dir_all(&p).map_err(Into::into),
                    None => std::fs::remove_file(&p).map_err(Into::into),
                };
                match gone {
                    Ok(()) => deleted += 1,
                    // The rest can still go.
                    Err(e) => {
                        tracing::warn!("a file wasn't deleted: {e:#}");
                        failed.get_or_insert(e);
                    }
                }
            }
            match failed {
                Some(e) if deleted == 0 => Err(error_of(e)),
                _ => Ok(deleted),
            }
        })
        .await
    }

    /// Free space where downloads go.
    pub fn free_space(&self) -> Option<u64> {
        prism_core::platform::available_space(&self.core.settings().downloads.default_dir)
    }
}

/// See [`Prism::clear_cache`]. `busy`: something is being sent or converted.
fn clear(cache: &Path, busy: bool) -> std::io::Result<()> {
    let fresh = |p: &Path| {
        let changed = std::fs::symlink_metadata(p).and_then(|m| m.modified());
        // A time in the future is no sign of age.
        changed.is_ok_and(|t| t.elapsed().unwrap_or_default() < FRESH)
    };
    for e in std::fs::read_dir(cache)?.flatten() {
        let (p, name) = (e.path(), e.file_name());
        if name == SPARE {
            continue;
        }
        // Files from other apps and the ones made for them ("Shared" on iOS).
        if name == "Shared" || name == "share" {
            for e in std::fs::read_dir(&p).into_iter().flatten().flatten() {
                if !busy && !fresh(&e.path()) {
                    remove(&e.path());
                }
            }
        } else {
            remove(&p);
        }
    }
    Ok(())
}

fn remove(p: &Path) {
    let gone = if std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir()) {
        std::fs::remove_dir_all(p)
    } else {
        std::fs::remove_file(p)
    };
    if let Err(e) = gone {
        tracing::warn!("a part of the cache stays: {e}");
    }
}

/// iOS moves the app's folder with an update, and a restored phone has another one. The paths
/// saved in the database, the settings and the resume data then point nowhere; they are moved to
/// the new folder before the core reads them.
pub(crate) fn follow_folder(data_dir: &Path, download_dir: &str) {
    let mark = data_dir.join("download-folder");
    let before = std::fs::read_to_string(&mark).unwrap_or_default();
    let before = before.trim();
    if before == download_dir {
        return;
    }
    let list = || rebase(&data_dir.join("prism.db"), before, download_dir);
    let torrents = data_dir.join("torrent-session/session.json");
    if !before.is_empty()
        && !Path::new(before).exists()
        && let Err(e) = list()
            .or_else(|e| {
                // A damaged list is repaired first, or its downloads would keep the old folder.
                tracing::warn!("the list can't be changed: {e}");
                prism_core::repair::mend(data_dir)?;
                list()
            })
            .and_then(|()| rebase_torrents(&torrents, before, download_dir))
            .and_then(|()| rebase_links(&data_dir.join("inbox.json"), before, download_dir))
    {
        tracing::error!("saved paths couldn't follow the app's folder: {e}");
        return;
    }
    if let Err(e) = crate::settings::write_atomic(&mark, download_dir.as_bytes()) {
        tracing::warn!("the download folder isn't noted: {e}");
    }
}

/// Replaces `from` with `to` in the folders the torrent session remembers.
fn rebase_torrents(session: &Path, from: &str, to: &str) -> anyhow::Result<()> {
    let bytes = match std::fs::read(session) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    let Ok(mut doc) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        // The session can't read it either and starts empty; Prism adds its torrents again.
        return Ok(());
    };
    let torrents = doc.get_mut("torrents").and_then(|t| t.as_object_mut());
    for t in torrents.into_iter().flat_map(|t| t.values_mut()) {
        if let Some(serde_json::Value::String(folder)) = t.get_mut("output_folder") {
            *folder = folder.replace(from, to);
        }
    }
    crate::settings::write_atomic(session, &serde_json::to_vec(&doc)?)?;
    Ok(())
}

/// Replaces `from` with `to` in the folders chosen for links that aren't read yet.
fn rebase_links(inbox: &Path, from: &str, to: &str) -> anyhow::Result<()> {
    let bytes = match std::fs::read(inbox) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    let Ok(mut doc) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        // The inbox keeps it aside when it's opened.
        return Ok(());
    };
    let mut changed = false;
    for link in doc.as_array_mut().into_iter().flatten() {
        if let Some(serde_json::Value::String(folder)) = link.pointer_mut("/chosen/folder") {
            *folder = folder.replace(from, to);
            changed = true;
        }
    }
    if changed {
        crate::settings::write_atomic(inbox, &serde_json::to_vec(&doc)?)?;
    }
    Ok(())
}

/// Replaces `from` with `to` in every text of the database.
fn rebase(db: &Path, from: &str, to: &str) -> anyhow::Result<()> {
    if !db.exists() {
        return Ok(());
    }
    let mut c = rusqlite::Connection::open(db)?;
    let tx = c.transaction()?;
    let tables: Vec<String> = {
        let mut s = tx.prepare(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
        )?;
        let rows = s.query_map([], |r| r.get(0))?;
        rows.collect::<Result<_, _>>()?
    };
    for t in tables {
        let columns: Vec<String> = {
            let mut s = tx.prepare(&format!("PRAGMA table_info(\"{t}\")"))?;
            let rows = s.query_map([], |r| r.get(1))?;
            rows.collect::<Result<_, _>>()?
        };
        for col in columns {
            tx.execute(
                &format!(
                    "UPDATE \"{t}\" SET \"{col}\" = replace(\"{col}\", ?1, ?2)
                     WHERE typeof(\"{col}\") = 'text' AND instr(\"{col}\", ?1) > 0"
                ),
                [from, to],
            )?;
        }
    }
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The phone is full, and what filled it has to be in the numbers and among what can go.
    #[test]
    fn storage_adds_up_with_what_is_unfinished() {
        use prism_core::manager::{NewItem, StartMode};
        let dir = tempfile::tempdir().unwrap();
        let prism = crate::started(dir.path());
        let root = prism.core.settings().downloads.default_dir;
        let other = dir.path().join("card");
        for d in [&root, &other] {
            std::fs::create_dir_all(d).unwrap();
        }
        let add = |name: &str, dir: &Path| {
            let new = NewItem {
                url: format!("http://127.0.0.1:9/{name}"),
                file_name: Some(name.into()),
                save_dir: Some(dir.to_path_buf()),
                ..Default::default()
            };
            let _in = prism.handle.enter();
            let added = prism.core.add_items(vec![new], StartMode::Later);
            added.unwrap().remove(0).id
        };
        let write = |p: PathBuf, size: usize| std::fs::write(p, vec![1u8; size]).unwrap();
        let big = add("big.zip", &root);
        write(root.join("big.zip.prismpart"), 200_000);
        // In a folder nobody walks through.
        let far = add("far.zip", &other);
        write(other.join("far.zip.prismpart"), 300_000);
        let gone = add("gone.zip", &root);
        write(root.join("gone.zip.prismpart"), 40_000);
        prism.handle.block_on(async {
            let all = prism
                .core
                .delete_items(std::slice::from_ref(&gone), false, false);
            all.await.unwrap();
        });
        assert!(prism.core.item(&gone).unwrap().trashed);
        add("empty.zip", &root);
        // Finished, and a second download of that name isn't.
        write(root.join("film.mp4"), 50_000);
        let new = NewItem {
            url: "http://127.0.0.1:9/film.mp4".into(),
            ..Default::default()
        };
        let film = prism
            .handle
            .block_on(prism.core.adopt_file(new, &root.join("film.mp4")));
        let film = film.unwrap();
        add("film.mp4", &root);
        write(root.join("photo.jpg"), 7_000);
        // Left of something the list doesn't have any more.
        write(root.join("old.bin.prismpart"), 1_000);

        let s = prism.handle.block_on(prism.clone().storage()).unwrap();
        let kinds: u64 = s.categories.iter().map(|c| c.bytes).sum();
        assert_eq!(kinds, 57_000);
        assert_eq!(s.unfinished, 501_000);
        assert_eq!(s.used_by_prism, kinds + s.unfinished);
        assert_eq!(s.trash, 40_000);
        let rows = s.unfinished_downloads.iter().map(|u| (&u.id, u.bytes));
        assert_eq!(rows.collect::<Vec<_>>(), [(&far, 300_000), (&big, 200_000)]);
        let files = prism.handle.block_on(prism.clone().library()).unwrap();
        let mut names: Vec<_> = files
            .iter()
            .map(|f| (&*f.name, f.item_id.clone()))
            .collect();
        names.sort();
        assert_eq!(names, [("film.mp4", Some(film.id)), ("photo.jpg", None)]);
        prism.shutdown();
    }

    #[test]
    fn clearing_the_cache_leaves_what_is_in_use() {
        let dir = tempfile::tempdir().unwrap();
        let put = |name: &str, old: bool| {
            let p = dir.path().join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            let f = std::fs::File::create(&p).unwrap();
            if old {
                f.set_modified(std::time::SystemTime::now() - FRESH * 2)
                    .unwrap();
            }
            p
        };
        let picture = put("pictures/a.jpg", false);
        let store = put(&format!("{SPARE}/tube.db"), true);
        let old = put("Shared/old.mp4", true);
        let new = put("Shared/new.mp4", false);
        clear(dir.path(), true).unwrap();
        assert!(!picture.exists());
        assert!(store.exists() && old.exists() && new.exists());
        clear(dir.path(), false).unwrap();
        assert!(!old.exists());
        assert!(store.exists() && new.exists());
    }

    #[test]
    fn saved_paths_follow_the_apps_folder() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path();
        let c = rusqlite::Connection::open(data.join("prism.db")).unwrap();
        c.execute_batch(
            "CREATE TABLE downloads (id TEXT, save_dir TEXT, request TEXT, size INTEGER);
             INSERT INTO downloads VALUES ('a', '/var/OLD/Documents/Video', '{\"dir\":\"/var/OLD/Documents/x\"}', 5);
             INSERT INTO downloads VALUES ('b', '/elsewhere', NULL, 6);",
        )
        .unwrap();
        drop(c);
        std::fs::write(data.join("download-folder"), "/var/OLD/Documents").unwrap();
        let session = data.join("torrent-session/session.json");
        std::fs::create_dir(session.parent().unwrap()).unwrap();
        std::fs::write(
            &session,
            r#"{"torrents":{"0":{"info_hash":"ab","output_folder":"/var/OLD/Documents/Linux","is_paused":true}}}"#,
        )
        .unwrap();
        follow_folder(data, "/var/NEW/Documents");
        let c = rusqlite::Connection::open(data.join("prism.db")).unwrap();
        let row: (String, String) = c
            .query_row(
                "SELECT save_dir, request FROM downloads WHERE id = 'a'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(row.0, "/var/NEW/Documents/Video");
        assert_eq!(row.1, "{\"dir\":\"/var/NEW/Documents/x\"}");
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&session).unwrap()).unwrap();
        assert_eq!(
            saved["torrents"]["0"]["output_folder"],
            "/var/NEW/Documents/Linux"
        );
        assert_eq!(saved["torrents"]["0"]["is_paused"], true);
        assert_eq!(
            std::fs::read_to_string(data.join("download-folder")).unwrap(),
            "/var/NEW/Documents"
        );
    }

    /// The new folder and a damaged list at once: a restored phone may well bring both.
    #[test]
    fn paths_follow_the_folder_in_a_damaged_list_too() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let prism = crate::started(dir.path());
        let old = data.join("OLD").to_string_lossy().into_owned();
        let link = |n| prism_core::manager::NewItem {
            url: format!("https://a.test/{n}.bin"),
            save_dir: Some(PathBuf::from(&old)),
            ..Default::default()
        };
        let later = prism_core::manager::StartMode::Later;
        prism
            .core
            .add_items((0..300).map(link).collect(), later)
            .unwrap();
        prism.shutdown();
        // The app ended: nobody has the file open any more.
        drop(prism);
        std::fs::write(data.join("download-folder"), &old).unwrap();
        // A page of the table with the downloads is broken.
        let db = data.join("prism.db");
        let mut bytes = std::fs::read(&db).unwrap();
        let near = bytes
            .windows(15)
            .rposition(|w| w == b"a.test/150.bin\"")
            .unwrap();
        let page = near / 4096 * 4096;
        bytes[page..page + 200].fill(0xff);
        std::fs::write(&db, bytes).unwrap();
        follow_folder(&data, "/var/NEW/Documents");
        let c = rusqlite::Connection::open(&db).unwrap();
        let count = |dir: &str| -> u32 {
            let sql = "SELECT count(*) FROM downloads WHERE save_dir = ?1";
            c.query_row(sql, [dir], |r| r.get(0)).unwrap()
        };
        assert_eq!(count(&old), 0);
        assert!(count("/var/NEW/Documents") > 100);
    }

    #[test]
    fn parts_are_not_files() {
        for n in ["a.mkv.part", ".hidden", "b.prism", "c.mp4.ytdl"] {
            assert!(unfinished(n), "{n}");
        }
        for n in [
            "d (0.04-1.04).PrismTmp.gif",
            "e.mp4.prismtmp.mp4",
            "e.mp4.prismmeta.txt",
        ] {
            assert!(unfinished(n), "{n}");
        }
        for n in ["party.mp4", "prismtmp.gif", "about.prismtmp"] {
            assert!(!unfinished(n), "{n}");
        }
    }

    /// The default folder was changed, or the download has one of its own: what is made of it comes
    /// beside it, and Files said "The new file will be in Files" and never showed it.
    #[test]
    fn what_was_made_beside_a_download_elsewhere_is_shown() {
        let dir = tempfile::tempdir().unwrap();
        let prism = crate::started(dir.path());
        let movies = dir.path().join("Movies");
        let put = |path: PathBuf| {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, "x").unwrap();
            path
        };
        for name in ["clip.mp4", "box.tar.gz"] {
            let new = prism_core::manager::NewItem {
                url: format!("http://127.0.0.1:9/{name}"),
                save_dir: Some(movies.clone()),
                ..Default::default()
            };
            let at = put(dir.path().join("in").join(name));
            let item = (prism.handle.block_on(prism.core.adopt_file(new, &at))).unwrap();
            assert_eq!(item.path(), movies.join(name));
        }
        let own = put(PathBuf::from(&prism.config.download_dir).join("Video/old.gif"));
        let now = dir.path().join("Now");
        std::fs::create_dir_all(&now).unwrap();
        let patch = serde_json::json!({"downloads": {"defaultDir": now}});
        prism.core.update_settings(&patch).unwrap();
        let made = [
            put(movies.join("clip.mp3")),
            put(movies.join("clip (0.05-0.12).gif")),
            put(movies.join("box/inside/a.txt")),
            own,
        ];
        // The person's own ones.
        let others = [
            put(movies.join("holiday.mp4")),
            put(movies.join("clipper.mp4")),
            put(movies.join("clip/private.txt")),
            put(movies.join("clip and more.mp4")),
        ];
        let files = prism.handle.block_on(prism.clone().library()).unwrap();
        let shown: Vec<_> = files.iter().map(|f| PathBuf::from(&f.path)).collect();
        assert_eq!(shown.len(), 6, "{shown:?}");
        for p in &made {
            assert!(shown.contains(p) && prism.ours(p), "{p:?}");
        }
        for p in &others {
            assert!(!shown.contains(p) && !prism.ours(p), "{p:?}");
        }
        assert!(!prism.ours(&movies));
        prism.shutdown();
    }

    #[test]
    fn half_a_conversion_goes_once_nobody_writes_it() {
        let dir = tempfile::tempdir().unwrap();
        let prism = crate::started(dir.path());
        let root = prism.core.settings().downloads.default_dir;
        let deep = root.join("Video");
        std::fs::create_dir_all(&deep).unwrap();
        let put = |path: PathBuf, old: bool| {
            std::fs::write(&path, "half").unwrap();
            if old {
                let at = std::time::SystemTime::now() - FRESH * 2;
                let f = std::fs::File::options().write(true).open(&path).unwrap();
                f.set_modified(at).unwrap();
            }
            path
        };
        let gone = [
            put(deep.join("clip (0.04-1.04).prismtmp.gif"), true),
            put(root.join("film.mp4.prismmeta.txt"), true),
        ];
        let stay = [
            put(deep.join("clip.prismtmp.webm"), false),
            put(deep.join("clip.gif"), true),
            put(root.join("film.mp4"), true),
            put(root.join("film.mp4.prismpart"), true),
        ];
        let files = prism.handle.block_on(prism.clone().library()).unwrap();
        let mut names: Vec<_> = files.iter().map(|f| &*f.name).collect();
        names.sort();
        assert_eq!(names, ["clip.gif", "film.mp4"]);
        prism.handle.block_on(prism.clear_half_made());
        assert!(gone.iter().all(|p| !p.exists()));
        assert!(stay.iter().all(|p| p.exists()));
        prism.shutdown();
    }
}
