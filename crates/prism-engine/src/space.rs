//! Free space: whether a download fits before its data starts flowing.
//!
//! On its own a download is checked against what the disk has free. On a phone that isn't enough
//! ([`crate::EngineConfig::disk_reserve`]): its folders share one volume, a part file takes space
//! only as it is written, so two files that each fit don't fit together, and a disk filled to the
//! last byte breaks the other apps. There every running download notes what it still needs, and
//! some space stays free.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

use crate::error::EngineError;

/// Tells how many bytes a running download still has to write.
type Remaining = Box<dyn Fn() -> u64 + Send>;

struct Claim {
    /// What tells the volume apart (see [`volume`]).
    volume: u64,
    remaining: Remaining,
}

/// What running downloads still have to write.
#[derive(Default)]
pub(crate) struct Book {
    claims: Mutex<HashMap<uuid::Uuid, Claim>>,
}

/// Counts a running download's missing bytes as taken until it is dropped.
pub struct SpaceClaim {
    book: Arc<Book>,
    id: uuid::Uuid,
}

impl SpaceClaim {
    /// From now on the download still has to write what `remaining` says (until then it is the
    /// whole amount the claim was made for).
    pub fn track(&self, remaining: impl Fn() -> u64 + Send + 'static) {
        if let Some(c) = self.book.lock().get_mut(&self.id) {
            c.remaining = Box::new(remaining);
        }
    }
}

impl std::fmt::Debug for SpaceClaim {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("SpaceClaim").field(&self.id).finish()
    }
}

impl Drop for SpaceClaim {
    fn drop(&mut self) {
        self.book.lock().remove(&self.id);
    }
}

/// The volume holding `dir`, told by its size: on a phone the app's own folder and the shared
/// storage are two mounts of one partition, with a device number each.
fn volume(dir: &Path) -> Option<u64> {
    fs4::total_space(dir).ok()
}

impl Book {
    fn lock(&self) -> MutexGuard<'_, HashMap<uuid::Uuid, Claim>> {
        self.claims.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Checks that `needed` more bytes fit into `dir`, which needn't exist yet. With a `reserve`
    /// (see [`crate::EngineConfig::disk_reserve`]) they are noted as taken in the same step, so
    /// two downloads starting together can't both get the last room. Free space the disk doesn't
    /// tell passes.
    pub(crate) fn take(
        self: &Arc<Self>,
        dir: &Path,
        needed: u64,
        reserve: Option<u64>,
    ) -> Result<Option<SpaceClaim>, EngineError> {
        if needed == 0 {
            return Ok(None);
        }
        let Some(dir) = dir
            .ancestors()
            .find(|d| !d.as_os_str().is_empty() && d.exists())
        else {
            return Ok(None);
        };
        let Ok(available) = fs4::available_space(dir) else {
            return Ok(None);
        };
        let fits = |needed: u64| {
            if available < needed {
                return Err(EngineError::NoSpace { needed, available });
            }
            Ok(())
        };
        let Some((reserve, volume)) = reserve.zip(volume(dir)) else {
            return fits(needed).map(|()| None);
        };
        let mut claims = self.lock();
        let claimed = claims
            .values()
            .filter(|c| c.volume == volume)
            .map(|c| (c.remaining)())
            .fold(0, u64::saturating_add);
        fits(needed.saturating_add(reserve).saturating_add(claimed))?;
        let id = uuid::Uuid::new_v4();
        let remaining = Box::new(move || needed);
        claims.insert(id, Claim { volume, remaining });
        drop(claims);
        Ok(Some(SpaceClaim {
            book: self.clone(),
            id,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_download_alone_is_checked_against_the_free_space() {
        let dir = tempfile::tempdir().unwrap();
        let book = Arc::new(Book::default());
        // A folder that isn't there yet: the disk it will be on.
        for d in [dir.path().to_path_buf(), dir.path().join("a/b")] {
            assert!(book.take(&d, 1024, None).unwrap().is_none());
            assert!(matches!(
                book.take(&d, u64::MAX / 4, None),
                Err(EngineError::NoSpace { .. })
            ));
        }
    }

    #[test]
    fn with_a_reserve_running_downloads_and_the_reserve_count() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("sub");
        std::fs::create_dir(&sub).unwrap();
        let book = Arc::new(Book::default());
        let free = fs4::available_space(dir.path()).unwrap();
        let (half, quarter) = (free / 2, free / 4);
        // Half of the disk fits, but not three quarters next to it.
        let first = book.take(&sub, half, Some(0)).unwrap().unwrap();
        let e = book.take(dir.path(), half + quarter, Some(0)).unwrap_err();
        let EngineError::NoSpace { needed, available } = e else {
            panic!("{e:?}")
        };
        // The numbers say how much is missing for both of them.
        assert_eq!(needed, half + half + quarter);
        assert!(needed > available);
        // A refused download holds nothing, and the running one needs less as it goes.
        first.track(|| 0);
        drop(book.take(dir.path(), half + quarter, Some(0)).unwrap());
        first.track(move || half);
        drop(first);
        drop(book.take(dir.path(), half + quarter, Some(0)).unwrap());
        // The reserve stays free.
        assert!(book.take(dir.path(), half, Some(free)).is_err());
        // Nothing to write always fits.
        assert!(book.take(dir.path(), 0, Some(u64::MAX)).unwrap().is_none());
        assert!(book.lock().is_empty());
    }
}
