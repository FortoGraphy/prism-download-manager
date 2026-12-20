//! Which running download each part file belongs to.
//!
//! A part file is named after its download, so the same name comes back when the download is
//! deleted and added again. A cancelled download deletes its part file only once its connections
//! have stopped: by then the name could be a new download's, which went on writing into a file
//! that was gone and failed at 100% (#433, #392). So a download deletes only what is still its
//! own.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, MutexGuard};

use uuid::Uuid;

static OWNERS: LazyLock<Mutex<HashMap<PathBuf, Uuid>>> = LazyLock::new(Default::default);

fn owners() -> MutexGuard<'static, HashMap<PathBuf, Uuid>> {
    OWNERS.lock().unwrap_or_else(|e| e.into_inner())
}

/// The path as the file systems of Windows and macOS compare it.
fn key(path: &Path) -> PathBuf {
    if cfg!(any(windows, target_os = "macos")) {
        PathBuf::from(path.to_string_lossy().to_lowercase())
    } else {
        path.to_path_buf()
    }
}

/// `path` is the part file of `job` from now on.
pub(crate) fn claim(path: &Path, job: Uuid) {
    owners().insert(key(path), job);
}

/// Reserve a part file without taking it away from another running download.
pub(crate) fn try_claim(path: &Path, job: Uuid) -> bool {
    *owners().entry(key(path)).or_insert(job) == job
}

/// Whether the path is already reserved by a different job.
pub(crate) fn is_taken(path: &Path, job: Uuid) -> bool {
    owners().get(&key(path)).is_some_and(|owner| *owner != job)
}

/// `job` ended: nothing is its own any more.
pub(crate) fn release(job: Uuid) {
    owners().retain(|_, owner| *owner != job);
}

/// Deletes `job`'s part file, unless the name belongs to another download by now or the file
/// was deleted for it already.
pub(crate) fn remove(path: &Path, job: Uuid) {
    let mut owners = owners();
    let key = key(path);
    if owners.get(&key) == Some(&job) {
        owners.remove(&key);
        let _ = std::fs::remove_file(path);
    }
}

/// Deletes a part file by its name, whichever download it belongs to: for a download that leaves
/// the list. A job still stopping won't delete the name a second time.
pub fn remove_part_file(path: &Path) {
    let mut owners = owners();
    let gone = match std::fs::remove_file(path) {
        Ok(()) => true,
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    };
    if gone {
        owners.remove(&key(path));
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
        remove_part_file(&part);
        assert!(!part.exists());
        write();
        remove(&part, old);
        assert!(part.exists());
        claim(&part, new);
        remove(&part, old);
        assert!(part.exists());
        assert!(!try_claim(&part, old) && try_claim(&part, new));

        // A job that ended owns nothing.
        release(new);
        remove(&part, new);
        assert!(part.exists());
        if cfg!(windows) {
            claim(&part, new);
            remove(&dir.path().join("big.ISO.prismpart"), new);
            assert!(!part.exists(), "names are compared without case");
        }
    }
}
