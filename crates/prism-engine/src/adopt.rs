//! A file another downloader fetched whole (on iOS the system's own, while the app didn't run)
//! becomes a finished download: checked, then moved to where the engine would have put it. And
//! moving a finished file later, with the same care: nothing is ever replaced.

use std::io;
use std::path::{Path, PathBuf};

use crate::checksum;
use crate::engine::EngineInner;
use crate::error::EngineError;
use crate::filename::{derive_file_name, part_path_for, sanitize, unique_path};
use crate::request::DownloadRequest;
use crate::resume::ResumeState;
use crate::storage;

/// Moves without replacing anything: `Ok(false)` when the name is taken.
type Move<'a> = &'a dyn Fn(&Path, &Path) -> io::Result<bool>;

/// Told where the file is about to go, and its size.
pub(crate) type Placing<'a> = &'a mut dyn FnMut(&Path, u64);

/// How often a free name may turn out to be taken.
const NAMES: usize = 64;

/// See [`crate::Engine::adopt`]. Blocking.
pub(crate) fn adopt(
    engine: &EngineInner,
    req: &DownloadRequest,
    unfinished: Option<&ResumeState>,
    file: &Path,
    placing: Placing,
) -> Result<(PathBuf, u64), EngineError> {
    let rename = &storage::rename_no_replace;
    adopt_with(engine, req, unfinished, file, placing, rename)
}

fn adopt_with(
    engine: &EngineInner,
    req: &DownloadRequest,
    unfinished: Option<&ResumeState>,
    file: &Path,
    placing: Placing,
    rename: Move,
) -> Result<(PathBuf, u64), EngineError> {
    let io = |e: io::Error| EngineError::from_io(&e, 0);
    let meta = std::fs::metadata(file).map_err(io)?;
    if !meta.is_file() {
        return Err(EngineError::Io {
            message: format!("{} is not a file", file.display()),
        });
    }
    let size = meta.len();
    if let Some(c) = &req.checksum {
        let expected = checksum::normalize_hex(&c.hex);
        let actual = checksum::hash_file(file, c.algo, || false).map_err(io)?;
        if actual != expected {
            return Err(EngineError::ChecksumMismatch {
                expected,
                actual,
                path: file.to_path_buf(),
            });
        }
    }
    // The bytes are on the disk before their name says that they are the download.
    if let Ok(f) = std::fs::OpenOptions::new().write(true).open(file) {
        let _ = storage::sync(&f, file);
    }
    crate::nothing_lost(file).map_err(io)?;
    let dir = &req.destination.dir;
    std::fs::create_dir_all(dir).map_err(io)?;
    let name = match &req.destination.file_name {
        Some(name) => sanitize(name),
        None => derive_file_name(None, &req.url, None),
    };
    let suffix = &engine.config().temp_suffix;
    // The name its own part file keeps free for it.
    let own = unfinished.map(|s| &s.final_path);
    let mut tries = 0..NAMES;
    let path = loop {
        // A name that looks free and never is (a link to nowhere) can't be waited for.
        if tries.next().is_none() {
            return Err(EngineError::FileExists {
                path: dir.join(&name),
            });
        }
        // A number like for any download, and never a name another one is being written for.
        let to = match own.filter(|p| p.parent() == Some(dir.as_path()) && !p.exists()) {
            Some(own) => own.clone(),
            None => {
                unique_path(dir, &name, suffix, false).ok_or_else(|| EngineError::FileExists {
                    path: dir.join(&name),
                })?
            }
        };
        placing(&to, size);
        match rename(file, &to) {
            Ok(true) => break to,
            // Taken just now.
            Ok(false) => continue,
            Err(e) => tracing::debug!("copying {} instead: {e}", file.display()),
        }
        if copy_file(engine, file, &to)? {
            if let Err(e) = std::fs::remove_file(file) {
                tracing::warn!("couldn't delete {}: {e}", file.display());
            }
            break to;
        }
    };
    storage::sync_dir_of(&path);
    if req.mark_of_the_web {
        crate::zone::mark(&path, &req.url, req.referer.as_deref());
    }
    Ok((path, size))
}

/// Copies a file to another volume, where it gets its name only once all of it is on the disk.
/// `Ok(false)` when the name is taken.
fn copy_file(engine: &EngineInner, file: &Path, to: &Path) -> Result<bool, EngineError> {
    let size = std::fs::metadata(file).map_or(0, |m| m.len());
    let _space = match to.parent() {
        Some(dir) => engine.take_space(dir, size)?,
        None => None,
    };
    let part = part_path_for(to, &format!(".copy{}", engine.config().temp_suffix));
    let copied = std::fs::copy(file, &part)
        .and_then(|_| std::fs::OpenOptions::new().write(true).open(&part))
        .and_then(|f| storage::sync(&f, &part))
        .and_then(|()| crate::nothing_lost(&part))
        .and_then(|()| storage::rename_no_replace(&part, to));
    if !matches!(copied, Ok(true)) {
        let _ = std::fs::remove_file(&part);
    }
    copied.map_err(|e| EngineError::from_io(&e, size))
}

/// See [`crate::Engine::move_file`]. Blocking.
pub(crate) fn move_file(engine: &EngineInner, from: &Path, to: &Path) -> Result<bool, EngineError> {
    move_with(engine, from, to, &storage::rename_no_replace)
}

fn move_with(
    engine: &EngineInner,
    from: &Path,
    to: &Path,
    rename: Move,
) -> Result<bool, EngineError> {
    let io = |e: io::Error| EngineError::from_io(&e, 0);
    if storage::same_file(from, to) {
        return std::fs::rename(from, to).map(|()| true).map_err(io);
    }
    // A link to nowhere is there too, and copying would write through it.
    if std::fs::symlink_metadata(to).is_ok() {
        return Ok(false);
    }
    match rename(from, to) {
        Ok(moved) => {
            storage::sync_dir_of(to);
            return Ok(moved);
        }
        // Another program has it open (a sharing violation): its copy would be of no use, the
        // file couldn't be deleted after it.
        Err(e) if cfg!(windows) && e.raw_os_error() == Some(32) => return Err(io(e)),
        Err(e) if from.is_file() => tracing::debug!("copying {} instead: {e}", from.display()),
        Err(e) => return Err(io(e)),
    }
    if !copy_file(engine, from, to)? {
        return Ok(false);
    }
    match std::fs::remove_file(from) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => {
            // Another program has it open, or its folder is read-only: one of the two is enough.
            let _ = std::fs::remove_file(to);
            return Err(io(e));
        }
        // Someone else deleted it meanwhile: the copy is the only one.
        _ => {}
    }
    storage::sync_dir_of(to);
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::request::{ChecksumAlgo, ExpectedChecksum};
    use crate::{Engine, EngineConfig};

    fn setup() -> (tempfile::TempDir, Engine, DownloadRequest, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let engine = Engine::new(EngineConfig::default());
        let url = "https://site.example/files/a.bin".parse().unwrap();
        let mut req = DownloadRequest::new(url, dir.path().join("dl"));
        req.mark_of_the_web = false;
        let file = dir.path().join("CFNetwork.tmp");
        std::fs::write(&file, b"abc").unwrap();
        (dir, engine, req, file)
    }

    /// A phone's full storage keeps only a part of a copy, and says that it has it all: the file
    /// it is made of must not go.
    #[test]
    fn nothing_is_deleted_for_a_copy_on_a_full_drive() {
        let (dir, engine, req, file) = setup();
        let other_volume: Move = &|_, _| Err(io::Error::other("another volume"));
        let dl = req.destination.dir.clone();
        std::fs::create_dir_all(&dl).unwrap();
        crate::pretend::full(&dl, true);
        let adopted = adopt_with(
            &engine.inner,
            &req,
            None,
            &file,
            &mut |_, _| (),
            other_volume,
        );
        assert!(
            matches!(adopted, Err(EngineError::NoSpace { .. })),
            "{adopted:?}"
        );
        let moved = move_with(&engine.inner, &file, &dl.join("b.bin"), other_volume);
        assert!(
            matches!(moved, Err(EngineError::NoSpace { .. })),
            "{moved:?}"
        );
        assert_eq!(std::fs::read(&file).unwrap(), b"abc");
        assert_eq!(std::fs::read_dir(&dl).unwrap().count(), 0);
        crate::pretend::full(&dl, false);
        assert!(move_with(&engine.inner, &file, &dl.join("b.bin"), other_volume).unwrap());
        assert!(!file.exists() && dl.join("b.bin").exists());
        drop(dir);
    }

    #[test]
    fn a_whole_file_gets_a_free_name_by_moving_or_copying() {
        let (_dir, engine, mut req, file) = setup();
        let rename: Move = &storage::rename_no_replace;
        let other_volume: Move = &|_, _| Err(io::Error::other("another volume"));
        let dl = req.destination.dir.clone();
        std::fs::create_dir_all(&dl).unwrap();
        std::fs::write(dl.join("b.bin"), b"mine").unwrap();
        // Another download is being written for this one.
        std::fs::write(dl.join("b (1).bin.prismpart"), b"part").unwrap();
        for (name, how, expected) in [
            (None, rename, "a.bin"),
            (None, other_volume, "a (1).bin"),
            (Some("b.bin"), rename, "b (2).bin"),
            (Some("b.bin"), other_volume, "b (3).bin"),
        ] {
            req.destination.file_name = name.map(String::from);
            std::fs::write(&file, b"abc").unwrap();
            let mut told = None;
            let mut placing = |to: &Path, size: u64| told = Some((to.to_path_buf(), size));
            let (path, size) =
                adopt_with(&engine.inner, &req, None, &file, &mut placing, how).unwrap();
            assert_eq!(told, Some((path.clone(), size)));
            assert_eq!((path, size), (dl.join(expected), 3));
            assert_eq!(std::fs::read(dl.join(expected)).unwrap(), b"abc");
            assert!(!file.exists());
        }
        assert_eq!(std::fs::read(dl.join("b.bin")).unwrap(), b"mine");
        // The four files, the user's own one and the other download's part; no copy left over.
        assert_eq!(std::fs::read_dir(&dl).unwrap().count(), 6);
    }

    #[test]
    fn a_wrong_file_stays_where_it_is() {
        let (dir, engine, mut req, file) = setup();
        let sha256 = |hex: &str| ExpectedChecksum {
            algo: ChecksumAlgo::Sha256,
            hex: hex.into(),
        };
        req.checksum = Some(sha256("00"));
        let adopt = |req: &DownloadRequest, file: &Path| {
            let nobody: Placing = &mut |_, _| {};
            adopt(&engine.inner, req, None, file, nobody)
        };
        let e = adopt(&req, &file).unwrap_err();
        assert!(matches!(e, EngineError::ChecksumMismatch { .. }), "{e:?}");
        assert_eq!(std::fs::read(&file).unwrap(), b"abc");
        assert!(!req.destination.dir.exists());
        let right = "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD";
        req.checksum = Some(sha256(right));
        adopt(&req, &file).unwrap();
        // Gone, and a folder isn't a file.
        assert!(adopt(&req, &file).is_err());
        assert!(adopt(&req, dir.path()).is_err());
    }

    #[test]
    fn a_finished_file_moves_but_never_over_another() {
        let (dir, engine, _req, file) = setup();
        let rename: Move = &storage::rename_no_replace;
        let other_volume: Move = &|_, _| Err(io::Error::other("another volume"));
        let there = dir.path().join("there");
        std::fs::create_dir(&there).unwrap();
        std::fs::write(there.join("taken.bin"), b"mine").unwrap();
        for (how, name) in [(rename, "moved.bin"), (other_volume, "copied.bin")] {
            std::fs::write(&file, b"abc").unwrap();
            let taken = there.join("taken.bin");
            assert!(!move_with(&engine.inner, &file, &taken, how).unwrap());
            assert_eq!(std::fs::read(&taken).unwrap(), b"mine");
            assert_eq!(std::fs::read(&file).unwrap(), b"abc");
            let to = there.join(name);
            assert!(move_with(&engine.inner, &file, &to, how).unwrap());
            assert_eq!(std::fs::read(&to).unwrap(), b"abc");
            assert!(!file.exists());
        }
        // Only the letter case, on every disk; and a folder, also with something in it.
        let to = there.join("MOVED.bin");
        assert!(engine.move_file(&there.join("moved.bin"), &to).unwrap());
        let names: Vec<_> = std::fs::read_dir(&there)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names.len(), 3, "{names:?}");
        assert!(names.contains(&"MOVED.bin".into()), "{names:?}");
        let folder = dir.path().join("folder");
        assert!(engine.move_file(&there, &folder).unwrap());
        assert_eq!(std::fs::read(folder.join("copied.bin")).unwrap(), b"abc");
        // Gone, also from another volume.
        for how in [rename, other_volume] {
            assert!(move_with(&engine.inner, &there, &file, how).is_err());
        }
        assert!(!file.exists());
    }

    /// A file that can't leave where it is stays there, and there only.
    #[cfg(windows)]
    #[test]
    fn a_file_in_use_is_not_moved() {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;
        let (dir, engine, _req, file) = setup();
        let mut player = std::fs::OpenOptions::new();
        let player = player.read(true).share_mode(FILE_SHARE_READ);
        let open = player.open(&file).unwrap();
        let to = dir.path().join("b.bin");
        assert!(engine.move_file(&file, &to).is_err());
        assert!(!to.exists());
        drop(open);
        assert_eq!(std::fs::read(&file).unwrap(), b"abc");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        assert!(engine.move_file(&file, &to).unwrap());
    }

    /// `exists()` says no to a link to nowhere, and the move says the name is taken.
    #[test]
    fn a_name_that_is_never_free_ends_with_an_error() {
        let (_dir, engine, req, file) = setup();
        let taken: Move = &|_, _| Ok(false);
        let nobody: Placing = &mut |_, _| {};
        let e = adopt_with(&engine.inner, &req, None, &file, nobody, taken).unwrap_err();
        assert!(matches!(e, EngineError::FileExists { .. }), "{e:?}");
        assert_eq!(std::fs::read(&file).unwrap(), b"abc");
    }
}
