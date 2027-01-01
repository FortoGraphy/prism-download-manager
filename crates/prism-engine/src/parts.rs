//! Which running download each part file belongs to.
//!
//! A part file is named after its download, so the same name comes back when the download is
//! deleted and added again. A cancelled download deletes its part file only once its connections
//! have stopped: by then the name could be a new download's, which went on writing into a file
//! that was gone and failed at 100% (#433, #392). So a download deletes only what is still its
//! own.

use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, MutexGuard};

use uuid::Uuid;

use crate::storage::same_place;

/// The part files of the running downloads. Their names are compared as their disk does it.
static OWNERS: LazyLock<Mutex<Vec<(PathBuf, Uuid)>>> = LazyLock::new(Default::default);

fn owners() -> MutexGuard<'static, Vec<(PathBuf, Uuid)>> {
    OWNERS.lock().unwrap_or_else(|e| e.into_inner())
}

/// `path` is the part file of `job` from now on.
pub(crate) fn claim(path: &Path, job: Uuid) {
    let mut owners = owners();
    owners.retain(|(p, _)| !same_place(p, path));
    owners.push((path.to_path_buf(), job));
}

/// Whether the part file belongs to another running download.
pub(crate) fn is_taken(path: &Path, job: Uuid) -> bool {
    owners()
        .iter()
        .any(|(p, owner)| *owner != job && same_place(p, path))
}

/// `job` ended: nothing is its own any more.
pub(crate) fn release(job: Uuid) {
    owners().retain(|(_, owner)| *owner != job);
}

/// Deletes `job`'s part file, unless the name belongs to another download by now or the file
/// was deleted for it already.
pub(crate) fn remove(path: &Path, job: Uuid) {
    let mut owners = owners();
    let own = |(p, owner): &(PathBuf, Uuid)| *owner == job && same_place(p, path);
    if let Some(n) = owners.iter().position(own) {
        owners.swap_remove(n);
        let _ = std::fs::remove_file(path);
    }
}

/// Deletes a part file by its name, whichever download it belongs to: for a download that leaves
/// the list. A job still stopping won't delete the name a second time. An error says that the
/// file is still there.
pub fn remove_part_file(path: &Path) -> std::io::Result<()> {
    let mut owners = owners();
    let others = |(p, _): &(PathBuf, Uuid)| !same_place(p, path);
    let kept: Vec<_> = owners.iter().filter(|o| others(o)).cloned().collect();
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => {
            *owners = kept;
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_download_deletes_only_its_own_part_file() {
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("Big.iso.prismpart");
        let (old, new) = (Uuid::new_v4(), Uuid::new_v4());
        let write = || std::fs::write(&part, b"x").unwrap();

        // Its own: gone.
        write();
        claim(&part, old);
        remove(&part, old);
        assert!(!part.exists());

        // Deleted by name, then a new download took the name: the old job leaves it alone,
        // before and after the new one claims it.
        write();
        claim(&part, old);
        remove_part_file(&part).unwrap();
        assert!(!part.exists());
        write();
        remove(&part, old);
        assert!(part.exists());
        claim(&part, new);
        remove(&part, old);
        assert!(part.exists());
        assert!(is_taken(&part, old) && !is_taken(&part, new));

        // A job that ended owns nothing.
        release(new);
        remove(&part, new);
        assert!(part.exists());
        // In other letter case it is the same file, or another one: the disk decides.
        let other_case = dir.path().join("big.ISO.prismpart");
        let one_file = other_case.exists();
        claim(&part, new);
        remove(&other_case, new);
        assert_eq!(part.exists(), !one_file);
        if !one_file {
            std::fs::write(&other_case, b"y").unwrap();
            claim(&part, new);
            claim(&other_case, old);
            assert!(is_taken(&part, old) && is_taken(&other_case, new));
            remove(&other_case, old);
            assert!(part.exists() && !other_case.exists());
            assert!(is_taken(&part, old), "the first one is still its own");
        }
        release(new);
    }
}
