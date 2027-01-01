//! Part-file creation, pre-allocation and positioned I/O.
//!
//! * Windows: the file is marked sparse (`FSCTL_SET_SPARSE`) before `set_len`, so writes at far
//!   offsets do not trigger NTFS zero-filling from the valid-data length. The flag is cleared
//!   (best effort) only once the file is complete: clearing it on a part file makes NTFS
//!   allocate and zero every range not downloaded yet, in one call (#70: minutes of disk
//!   writes after Pause on a 10 GB file).
//! * Linux: `fallocate` reserves the space (falls back to `set_len` when unsupported).
//! * Elsewhere: `set_len` (sparse on APFS/most Unix file systems).

use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::error::EngineError;

/// Creates (or truncates) the part file and sizes it. `create_new` fails if it exists.
pub(crate) fn create_part_file(
    path: &Path,
    size: Option<u64>,
    create_new: bool,
) -> io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.read(true).write(true);
    if create_new {
        opts.create_new(true);
    } else {
        opts.create(true).truncate(true);
    }
    let file = opts.open(path)?;
    if let Some(size) = size.filter(|s| *s > 0) {
        allocate(&file, size)?;
    }
    Ok(file)
}

/// Opens an existing part file for resuming.
pub(crate) fn open_part_file(path: &Path) -> io::Result<File> {
    OpenOptions::new().read(true).write(true).open(path)
}

fn allocate(file: &File, size: u64) -> io::Result<()> {
    #[cfg(windows)]
    {
        // Best effort: FAT/exFAT do not support sparse files; set_len still works there.
        let _ = set_sparse(file, true);
        file.set_len(size)
    }
    #[cfg(target_os = "linux")]
    {
        use rustix::fs::{FallocateFlags, fallocate};
        match fallocate(file, FallocateFlags::empty(), 0, size) {
            Ok(()) => Ok(()),
            Err(e) if e == rustix::io::Errno::NOSPC => Err(io::Error::from(e)),
            // EOPNOTSUPP (tmpfs on old kernels, NFS, FAT …): fall back to a sparse set_len.
            Err(_) => file.set_len(size),
        }
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        file.set_len(size)
    }
}

/// Marks (or unmarks) a file as sparse on NTFS/ReFS.
#[cfg(windows)]
pub(crate) fn set_sparse(file: &File, sparse: bool) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::IO::DeviceIoControl;
    use windows_sys::Win32::System::Ioctl::{FILE_SET_SPARSE_BUFFER, FSCTL_SET_SPARSE};

    let input = FILE_SET_SPARSE_BUFFER { SetSparse: sparse };
    let mut returned = 0u32;
    // SAFETY: the handle is valid for the lifetime of `file`; the input buffer is a properly
    // initialized FILE_SET_SPARSE_BUFFER of the declared size; no output buffer is used and the
    // call is synchronous (no OVERLAPPED).
    let ok = unsafe {
        DeviceIoControl(
            file.as_raw_handle(),
            FSCTL_SET_SPARSE,
            &input as *const FILE_SET_SPARSE_BUFFER as *const core::ffi::c_void,
            std::mem::size_of::<FILE_SET_SPARSE_BUFFER>() as u32,
            std::ptr::null_mut(),
            0,
            &mut returned,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// Clears the sparse flag of a complete file (cosmetic; best effort). Never on a part file that
/// is paused or kept: NTFS would write zeros over every range still missing.
pub(crate) fn finish_file(file: &File) {
    #[cfg(windows)]
    {
        let _ = set_sparse(file, false);
    }
    #[cfg(not(windows))]
    {
        let _ = file;
    }
}

/// Whether the open `file` is no longer at `path`: deleted (its data stays until the last handle
/// closes) or moved away by another program.
pub(crate) fn is_deleted(file: &File, path: &Path) -> bool {
    let gone = std::fs::metadata(path).is_err_and(|e| e.kind() == io::ErrorKind::NotFound);
    gone || is_unlinked(file, path)
}

/// Whether the open file has been deleted, whatever is at its name now.
#[cfg(windows)]
fn is_unlinked(file: &File, _path: &Path) -> bool {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_STANDARD_INFO, FileStandardInfo, GetFileInformationByHandleEx,
    };
    let mut info = FILE_STANDARD_INFO::default();
    // SAFETY: the handle is valid for the lifetime of `file` and the output buffer is a
    // FILE_STANDARD_INFO of the declared size.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileStandardInfo,
            &mut info as *mut FILE_STANDARD_INFO as *mut core::ffi::c_void,
            std::mem::size_of::<FILE_STANDARD_INFO>() as u32,
        )
    };
    ok != 0 && info.DeletePending
}

#[cfg(unix)]
fn is_unlinked(file: &File, path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    // Some mounted drives (FUSE) count no links for files that are there: the file at that name
    // must be another one too.
    file.metadata().is_ok_and(|m| {
        m.nlink() == 0
            && std::fs::metadata(path).is_ok_and(|at| (at.dev(), at.ino()) != (m.dev(), m.ino()))
    })
}

/// Writes the data of the open, deleted `file` into a new file next to `path` and returns where.
pub(crate) fn save_again(file: &File, path: &Path) -> Result<PathBuf, EngineError> {
    let len = file
        .metadata()
        .map_err(|e| EngineError::from_io(&e, 0))?
        .len();
    let io = |e: io::Error| EngineError::from_io(&e, len);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(io)?;
        check_free_space(dir, len)?;
    }
    let mut name = path.as_os_str().to_os_string();
    name.push(".saved");
    let target = PathBuf::from(name);
    let copy = || -> io::Result<()> {
        let mut out = File::create(&target)?;
        let mut buf = vec![0u8; 4 << 20];
        let mut at = 0u64;
        while at < len {
            let n = (len - at).min(buf.len() as u64) as usize;
            read_exact_at(file, &mut buf[..n], at)?;
            io::Write::write_all(&mut out, &buf[..n])?;
            at += n as u64;
        }
        out.sync_all()
    };
    copy().map_err(|e| {
        let _ = std::fs::remove_file(&target);
        io(e)
    })?;
    Ok(target)
}

/// Writes all of `buf` at `offset` without touching a shared cursor.
#[cfg(windows)]
pub(crate) fn write_all_at(file: &File, mut buf: &[u8], mut offset: u64) -> io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buf.is_empty() {
        match file.seek_write(buf, offset) {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::WriteZero,
                    "failed to write whole buffer",
                ));
            }
            Ok(n) => {
                buf = &buf[n..];
                offset += n as u64;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Writes all of `buf` at `offset` without touching a shared cursor.
#[cfg(unix)]
pub(crate) fn write_all_at(file: &File, buf: &[u8], offset: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::write_all_at(file, buf, offset)
}

/// Reads exactly `buf.len()` bytes at `offset`.
#[cfg(windows)]
pub(crate) fn read_exact_at(file: &File, mut buf: &mut [u8], mut offset: u64) -> io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buf.is_empty() {
        match file.seek_read(buf, offset) {
            Ok(0) => return Err(io::Error::from(io::ErrorKind::UnexpectedEof)),
            Ok(n) => {
                buf = &mut buf[n..];
                offset += n as u64;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Reads exactly `buf.len()` bytes at `offset`.
#[cfg(unix)]
pub(crate) fn read_exact_at(file: &File, buf: &mut [u8], offset: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(file, buf, offset)
}

/// Fails with [`EngineError::NoSpace`] when the volume holding `dir` has less than `needed`
/// bytes available. Unknown free space (e.g. network shares that do not report it) passes.
pub(crate) fn check_free_space(dir: &Path, needed: u64) -> Result<(), EngineError> {
    if needed == 0 {
        return Ok(());
    }
    match fs4::available_space(dir) {
        Ok(available) if available < needed => Err(EngineError::NoSpace { needed, available }),
        _ => Ok(()),
    }
}

/// What the volume still has to provide to finish a resumed part file of `total` bytes with
/// `remaining` bytes missing. Space the file already holds is not needed again: on Linux
/// `fallocate` reserved the whole size when the download started, so a 200 GB file that is half
/// done needs nothing more, not another 100 GB (#207). Sparse files hold only what was written.
pub(crate) fn space_needed(file: &File, total: u64, remaining: u64) -> u64 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let Ok(meta) = file.metadata() {
            let held = meta.blocks().saturating_mul(512);
            return remaining.min(total.saturating_sub(held));
        }
    }
    let _ = (file, total);
    remaining
}

/// How long a finished file waits for another program that is reading it.
const IN_USE_PATIENCE: Duration = Duration::from_secs(20);

/// Does something with a file that another program may be holding right now: on Windows an
/// antivirus or an indexer opens a file as soon as it is written, and until it's done the file
/// can't get its name ("being used by another process"). Waits and tries again. Blocks, so not
/// on an async thread.
pub fn when_free<T>(op: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    when_free_within(IN_USE_PATIENCE, op)
}

/// Gives the finished file `from` its name, waiting as [`when_free`] does. `name` picks a free
/// one and is asked again when that was taken in the meantime: no file is ever replaced.
pub fn name_when_free(
    from: &Path,
    mut name: impl FnMut() -> Option<std::path::PathBuf>,
) -> io::Result<std::path::PathBuf> {
    when_free(|| {
        for _ in 0..100 {
            let Some(to) = name() else { break };
            if rename_no_replace(from, &to)? {
                return Ok(to);
            }
        }
        Err(io::ErrorKind::AlreadyExists.into())
    })
}

fn when_free_within<T>(patience: Duration, mut op: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let started = Instant::now();
    let mut pause = Duration::from_millis(50);
    loop {
        match op() {
            Err(e) if in_use(&e) && started.elapsed() < patience => {
                std::thread::sleep(pause);
                pause = (pause * 2).min(Duration::from_secs(1));
            }
            done => return done,
        }
    }
}

/// The error of a file that another program holds: ERROR_SHARING_VIOLATION (32) or
/// ERROR_LOCK_VIOLATION (33).
fn in_use(e: &io::Error) -> bool {
    cfg!(windows) && matches!(e.raw_os_error(), Some(32 | 33))
}

/// Moves `from` to `to`, replacing `to` if it exists (atomic on the same volume).
pub(crate) fn rename_replace(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::rename(from, to)
}

/// A path as a Windows call takes it at any length: past 260 characters only with the `\\?\`
/// prefix (the standard library adds it by itself, so the part file was made, but not renamed).
#[cfg(windows)]
fn long_path(p: &Path) -> std::ffi::OsString {
    let raw = p.as_os_str();
    let text = raw.to_string_lossy();
    if raw.len() < 240 || text.starts_with(r"\\?\") || !p.is_absolute() {
        return raw.to_os_string();
    }
    let Ok(full) = std::path::absolute(p) else {
        return raw.to_os_string();
    };
    let mut out = std::ffi::OsString::new();
    let full = full.into_os_string();
    let rest = full.to_string_lossy();
    if let Some(share) = rest.strip_prefix(r"\\") {
        out.push(r"\\?\UNC\");
        out.push(share);
    } else {
        out.push(r"\\?\");
        out.push(&full);
    }
    out
}

/// Moves `from` to `to` only if `to` does not exist. Returns `Ok(false)` when it exists.
pub(crate) fn rename_no_replace(from: &Path, to: &Path) -> io::Result<bool> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_WRITE_THROUGH, MoveFileExW};
        let wide = |p: &Path| {
            long_path(p)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect::<Vec<u16>>()
        };
        let (f, t) = (wide(from), wide(to));
        // SAFETY: both buffers are NUL-terminated UTF-16 strings that outlive the call.
        let ok = unsafe { MoveFileExW(f.as_ptr(), t.as_ptr(), MOVEFILE_WRITE_THROUGH) };
        if ok != 0 {
            return Ok(true);
        }
        let e = io::Error::last_os_error();
        // ERROR_FILE_EXISTS (80) / ERROR_ALREADY_EXISTS (183)
        if matches!(e.raw_os_error(), Some(80) | Some(183)) {
            Ok(false)
        } else {
            Err(e)
        }
    }
    #[cfg(not(windows))]
    {
        // hard_link + remove gives "no replace" semantics on POSIX file systems.
        match std::fs::hard_link(from, to) {
            Ok(()) => {
                std::fs::remove_file(from)?;
                Ok(true)
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(false),
            // File systems without hard links: check-then-rename (small race window).
            Err(_) if !to.exists() => std::fs::rename(from, to).map(|_| true),
            Err(_) => Ok(false),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An antivirus reading the finished file: no sharing for delete, so no renaming either.
    #[cfg(windows)]
    fn hold(p: &Path) -> File {
        use std::os::windows::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(p)
            .unwrap()
    }

    #[cfg(windows)]
    #[test]
    fn a_file_another_program_reads_gets_its_name_a_moment_later() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("a.prismpart"), dir.path().join("a.bin"));
        std::fs::write(&from, b"data").unwrap();
        let held = hold(&from);
        assert!(in_use(&rename_no_replace(&from, &to).unwrap_err()));
        let reader = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(400));
            drop(held);
        });
        assert!(when_free(|| rename_no_replace(&from, &to)).unwrap());
        reader.join().unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), b"data");
    }

    #[cfg(windows)]
    #[test]
    fn a_file_that_stays_in_use_is_given_up() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("a.prismpart"), dir.path().join("a.bin"));
        std::fs::write(&from, b"data").unwrap();
        let _held = hold(&from);
        let started = Instant::now();
        let e = when_free_within(Duration::from_millis(300), || rename_no_replace(&from, &to))
            .unwrap_err();
        assert!(in_use(&e));
        assert!(started.elapsed() >= Duration::from_millis(300));
        assert!(from.exists() && !to.exists());
    }

    #[test]
    fn any_other_error_comes_back_at_once() {
        let started = Instant::now();
        let mut tries = 0;
        let r: io::Result<()> = when_free(|| {
            tries += 1;
            Err(io::Error::from(io::ErrorKind::NotFound))
        });
        assert!(r.is_err());
        assert_eq!(tries, 1);
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn create_write_read_rename() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x.prismpart");
        let f = create_part_file(&p, Some(10 << 20), true).unwrap();
        assert_eq!(f.metadata().unwrap().len(), 10 << 20);
        assert!(
            create_part_file(&p, Some(1), true).is_err(),
            "create_new must not clobber"
        );
        write_all_at(&f, b"tail", (10 << 20) - 4).unwrap();
        write_all_at(&f, b"head", 0).unwrap();
        let mut buf = [0u8; 4];
        read_exact_at(&f, &mut buf, (10 << 20) - 4).unwrap();
        assert_eq!(&buf, b"tail");
        read_exact_at(&f, &mut buf, 0).unwrap();
        assert_eq!(&buf, b"head");
        finish_file(&f);
        f.sync_all().unwrap();
        drop(f);
        let fin = dir.path().join("x");
        std::fs::write(&fin, b"old").unwrap();
        assert!(!rename_no_replace(&p, &fin).unwrap());
        rename_replace(&p, &fin).unwrap();
        assert_eq!(std::fs::metadata(&fin).unwrap().len(), 10 << 20);
        let other = dir.path().join("y");
        std::fs::write(dir.path().join("z"), b"1").unwrap();
        assert!(rename_no_replace(&dir.path().join("z"), &other).unwrap());
        assert!(other.exists());
    }

    #[test]
    fn a_deleted_open_file_is_saved_again() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x.prismpart");
        let size = (5 << 20) + 3;
        let f = create_part_file(&p, Some(size), true).unwrap();
        write_all_at(&f, b"head", 0).unwrap();
        write_all_at(&f, b"tail", size - 4).unwrap();
        assert!(!is_deleted(&f, &p));
        std::fs::remove_file(&p).unwrap();
        assert!(is_deleted(&f, &p));
        // Something else took the name: still deleted.
        std::fs::write(&p, b"another download").unwrap();
        assert!(is_deleted(&f, &p));
        let saved = save_again(&f, &p).unwrap();
        assert_ne!(saved, p);
        let data = std::fs::read(&saved).unwrap();
        assert_eq!(data.len() as u64, size);
        assert!(data.starts_with(b"head") && data.ends_with(b"tail"));
        assert_eq!(std::fs::read(&p).unwrap(), b"another download");
        drop(f);

        // Moved away by someone else: the data is still the open file's.
        let q = dir.path().join("y.prismpart");
        let f = create_part_file(&q, Some(8), true).unwrap();
        std::fs::rename(&q, dir.path().join("elsewhere")).unwrap();
        assert!(is_deleted(&f, &q));
    }

    /// The standard library opens paths past 260 characters on Windows; the rename must too.
    #[test]
    fn a_long_path_is_renamed() {
        let dir = tempfile::tempdir().unwrap();
        let deep = dir.path().join("d".repeat(120)).join("e".repeat(120));
        std::fs::create_dir_all(&deep).unwrap();
        let (from, to) = (
            deep.join("long name.bin.prismpart"),
            deep.join("long name.bin"),
        );
        assert!(from.as_os_str().len() > 260);
        std::fs::write(&from, b"x").unwrap();
        assert!(rename_no_replace(&from, &to).unwrap());
        assert_eq!(std::fs::read(&to).unwrap(), b"x");
        std::fs::write(&from, b"y").unwrap();
        assert!(!rename_no_replace(&from, &to).unwrap(), "never replaces");
    }

    #[test]
    fn a_resumed_file_needs_only_the_space_it_does_not_hold_yet() {
        let dir = tempfile::tempdir().unwrap();
        let size = 8 << 20;
        let f = create_part_file(&dir.path().join("x.prismpart"), Some(size), true).unwrap();
        write_all_at(&f, &[1u8; 1 << 20], 0).unwrap();
        f.sync_all().unwrap();
        let remaining = size - (1 << 20);
        let needed = space_needed(&f, size, remaining);
        assert!(needed <= remaining);
        // Linux reserved the whole file up front (#207): nothing more is needed. The sparse file
        // on Windows holds only the written megabyte and needs the rest. (APFS reports the file
        // as fully allocated: nothing more there either.)
        if cfg!(target_os = "linux") {
            assert_eq!(needed, 0);
        } else if cfg!(windows) {
            assert_eq!(needed, remaining);
        }
    }

    #[test]
    fn free_space_check() {
        let dir = tempfile::tempdir().unwrap();
        check_free_space(dir.path(), 1).unwrap();
        assert!(matches!(
            check_free_space(dir.path(), u64::MAX),
            Err(EngineError::NoSpace { .. })
        ));
    }
}
