//! What the unfinished downloads have on the disk, for the phone's Storage screen: somebody who
//! needs room has to see them too.

use super::*;

/// The data of a download that isn't finished.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unfinished {
    pub id: String,
    pub trashed: bool,
    /// What it takes on the disk.
    pub bytes: u64,
    /// Its files and work folders, also ones that may not be there.
    pub paths: Vec<PathBuf>,
}

impl Core {
    /// Every unfinished download with what it has on the disk; the same file is counted once.
    /// It reads the disk.
    pub fn unfinished_on_disk(&self) -> Vec<Unfinished> {
        let items: Vec<(DownloadItem, Option<PathBuf>)> = {
            let st = self.0.state.lock();
            let open = |i: &&DownloadItem| i.status != Status::Completed;
            (st.items.values().filter(open))
                .map(|i| (i.clone(), st.jobs.get(&i.id).and_then(Job::part_path)))
                .collect()
        };
        // Known for certain first: two downloads can have one name, and then only one has the
        // file that is called so.
        let mut seen: HashSet<PathBuf> = HashSet::new();
        let certain: Vec<Option<PathBuf>> = items
            .iter()
            .map(|(i, running)| running.clone().or_else(|| remove::resume_part_path(i)))
            .map(|part| part.filter(|p| seen.insert(p.clone())))
            .collect();
        items
            .iter()
            .zip(certain)
            .map(|((item, _), part)| {
                let torrent = item.kind == ItemKind::Torrent;
                let mut paths: Vec<PathBuf> = part.into_iter().collect();
                let named = match torrent {
                    true => jobs::torrent_item_files(item).unwrap_or_else(|| vec![item.path()]),
                    false => remove::work_paths(item),
                };
                paths.extend(named.into_iter().filter(|p| seen.insert(p.clone())));
                let there = (paths.iter()).fold(0u64, |sum, p| sum.saturating_add(on_disk(p, 8)));
                Unfinished {
                    id: item.id.clone(),
                    trashed: item.trashed,
                    // Its files have their whole size from the start, and not every system says
                    // what of it is really written.
                    bytes: match torrent {
                        true => there.min(item.downloaded),
                        false => there,
                    },
                    paths,
                }
            })
            .collect()
    }
}

/// What a file, or everything in a folder, takes on the disk: a download's file may have its whole
/// size before the data is there.
fn on_disk(path: &Path, depth: usize) -> u64 {
    let Ok(m) = std::fs::symlink_metadata(path) else {
        return 0;
    };
    if m.is_file() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            return m.len().min(m.blocks().saturating_mul(512));
        }
        #[cfg(not(unix))]
        return m.len();
    }
    if !m.is_dir() || depth == 0 {
        return 0;
    }
    let list = std::fs::read_dir(path).into_iter().flatten().flatten();
    list.fold(0, |sum, e| {
        sum.saturating_add(on_disk(&e.path(), depth - 1))
    })
}
