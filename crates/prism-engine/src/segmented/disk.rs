//! The part file as the writer thread uses it.
//!
//! On a phone that takes more than writing and syncing. Android puts a drive of its own (FUSE)
//! over the shared storage: what an app writes waits in a cache, which hands it over in requests
//! of up to a mebibyte (four with 16 KiB pages) to the program that keeps the files. On a full
//! disk that program can store the beginning of a request, the page the file had already, and
//! answers how much that was. The kernel doesn't look at the number: the rest is dropped, and the
//! sync after it succeeds. The file then ends up with the right size and a hole of zeros for every
//! connection. Hence, on such a drive:
//!
//! * the file is written past the cache where Android lets us: a write that didn't fit fails;
//! * where it doesn't (Android 11 and 12, memory cards), hardly any space left counts as none.
//!
//! What is left of the danger is met by [`super::table::SegmentTable::lost`].

use std::fs::File;
use std::io;
use std::path::Path;

use crate::storage;

/// Less free space than this on a drive that doesn't tell what it lost: it is full.
pub(super) const FULL_BELOW: u64 = 16 << 20;

/// What the writer thread needs from the part file.
pub(super) trait Disk: Send + 'static {
    fn file(&self) -> &File;
    fn write_all_at(&self, buf: &[u8], offset: u64) -> io::Result<()>;
    /// Puts everything written on the disk, with `all` also the file's times.
    fn sync(&self, all: bool) -> io::Result<()>;
    /// Once it is full, this disk may lose what it took without a word.
    fn doubtful(&self) -> bool;
    /// The free space, where the system tells.
    fn free(&self) -> Option<u64>;
}

/// A real file.
pub(super) struct PartFile {
    file: File,
    doubtful: bool,
}

impl PartFile {
    pub(super) fn new(file: File) -> Self {
        #[cfg(target_os = "android")]
        if android::is_fuse(&file) {
            let file = android::past_the_cache(&file).unwrap_or(file);
            return Self {
                file,
                doubtful: true,
            };
        }
        Self {
            file,
            doubtful: false,
        }
    }
}

impl Disk for PartFile {
    fn file(&self) -> &File {
        &self.file
    }

    fn write_all_at(&self, buf: &[u8], offset: u64) -> io::Result<()> {
        storage::write_all_at(&self.file, buf, offset)
    }

    fn sync(&self, all: bool) -> io::Result<()> {
        if all {
            self.file.sync_all()
        } else {
            self.file.sync_data()
        }
    }

    fn doubtful(&self) -> bool {
        self.doubtful
    }

    fn free(&self) -> Option<u64> {
        #[cfg(target_os = "android")]
        return fs4::available_space(android::fd_path(&self.file)).ok();
        #[cfg(not(target_os = "android"))]
        None
    }
}

/// For a file that something else than the writer thread wrote: an error (the storage is full) when
/// some of it may be gone without a word. Asked after the file was closed or synced, and before it
/// counts as finished, gets its name, or what it was made of is deleted. `path` is the file, or
/// the folder it is in. Only a phone's shared storage and memory cards lose bytes like that.
pub fn nothing_lost(path: &Path) -> io::Result<()> {
    #[cfg(debug_assertions)]
    if pretend::is_full(path) {
        return Err(io::ErrorKind::StorageFull.into());
    }
    // The free space first, the list of mounts is long.
    #[cfg(target_os = "android")]
    if fs4::available_space(path).is_ok_and(|free| free < FULL_BELOW) && android::is_on_fuse(path) {
        return Err(io::ErrorKind::StorageFull.into());
    }
    let _ = path;
    Ok(())
}

/// Lets the next one to read the file (closed meanwhile) see what the disk has of it, not what the
/// cache still holds of what was written. Best effort, and only where the cache may know better.
pub fn read_from_the_disk(path: &Path) {
    #[cfg(target_os = "android")]
    if let Ok(file) = File::open(path) {
        android::drop_cached(&file);
    }
    let _ = path;
}

/// For the tests of what [`nothing_lost`] stands before.
#[cfg(debug_assertions)]
pub mod pretend {
    use std::io::ErrorKind;
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    static FULL: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
    static HELD: Mutex<Vec<(PathBuf, ErrorKind)>> = Mutex::new(Vec::new());

    /// From now on nothing in the folder of `path` can get its name, though nothing is there: the
    /// phone answers with `error`.
    pub fn held(path: &Path, error: ErrorKind) {
        let mut all = HELD.lock().unwrap_or_else(|e| e.into_inner());
        all.push((path.to_path_buf(), error));
    }

    pub(crate) fn check_name(to: &Path) -> std::io::Result<()> {
        let all = HELD.lock().unwrap_or_else(|e| e.into_inner());
        match all.iter().find(|(p, _)| p == to) {
            Some((_, error)) => Err((*error).into()),
            None => Ok(()),
        }
    }

    /// From now on `folder` is on a full drive that loses bytes without a word, or no more.
    pub fn full(folder: &Path, full: bool) {
        let mut all = FULL.lock().unwrap_or_else(|e| e.into_inner());
        all.retain(|f| f != folder);
        if full {
            all.push(folder.to_path_buf());
        }
    }

    pub(super) fn is_full(path: &Path) -> bool {
        let all = FULL.lock().unwrap_or_else(|e| e.into_inner());
        all.iter().any(|f| path.starts_with(f))
    }
}

/// Whether the drive with the device number `major:minor` is a FUSE one, by the system's list of
/// mounts (`/proc/self/mountinfo`).
#[cfg(any(target_os = "android", test))]
fn is_fuse_mount(mountinfo: &str, major: u64, minor: u64) -> bool {
    let device = format!("{major}:{minor}");
    mountinfo
        .lines()
        .filter(|l| l.split(' ').nth(2) == Some(&device))
        .filter_map(|l| l.split_once(" - "))
        .any(|(_, rest)| rest.starts_with("fuse ") || rest.starts_with("fuse."))
}

#[cfg(target_os = "android")]
mod android {
    use std::fs::{File, Metadata, OpenOptions};
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    use std::path::{Path, PathBuf};

    #[cfg(any(target_arch = "arm", target_arch = "aarch64"))]
    const O_DIRECT: i32 = 0o200000;
    #[cfg(not(any(target_arch = "arm", target_arch = "aarch64")))]
    const O_DIRECT: i32 = 0o40000;
    const F_SETFL: i32 = 4;

    unsafe extern "C" {
        fn fcntl(fd: i32, cmd: i32, ...) -> i32;
        fn posix_fadvise(fd: i32, offset: isize, len: isize, advice: i32) -> i32;
    }

    const POSIX_FADV_DONTNEED: i32 = 4;

    pub(super) fn drop_cached(file: &File) {
        let _ = file.sync_all();
        // SAFETY: the descriptor is valid for the lifetime of `file`; `off_t` is a `long` here.
        unsafe { posix_fadvise(file.as_raw_fd(), 0, 0, POSIX_FADV_DONTNEED) };
    }

    /// A name that leads to the open file, also when it was renamed meanwhile.
    pub(super) fn fd_path(file: &File) -> PathBuf {
        format!("/proc/self/fd/{}", file.as_raw_fd()).into()
    }

    pub(super) fn is_fuse(file: &File) -> bool {
        file.metadata().is_ok_and(|m| on_fuse(&m))
    }

    pub(super) fn is_on_fuse(path: &Path) -> bool {
        std::fs::metadata(path).is_ok_and(|m| on_fuse(&m))
    }

    fn on_fuse(there: &Metadata) -> bool {
        let device = there.dev();
        // As `makedev` puts them together.
        let major = (device >> 8) & 0xfff | (device >> 32) & !0xfff;
        let minor = device & 0xff | (device >> 12) & !0xff;
        std::fs::read_to_string("/proc/self/mountinfo")
            .is_ok_and(|mounts| super::is_fuse_mount(&mounts, major, minor))
    }

    /// The same file opened once more so that nothing written to it waits in the cache.
    pub(super) fn past_the_cache(file: &File) -> Option<File> {
        let path = fd_path(file);
        // On a memory card, and in the folders apps have there (which the kernel serves by itself,
        // without the cache), the wish would reach the file system below, which then takes only
        // writes aligned to its blocks.
        let at = std::fs::read_link(&path).ok()?;
        if !at.starts_with("/storage/emulated") || at.iter().nth(4) == Some("Android".as_ref()) {
            return None;
        }
        let direct = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(O_DIRECT)
            .open(&path)
            .ok()?;
        // It counts while the file is opened. On a phone that passes writes on by itself (the
        // kernel, not Android's program) it would ask for aligned ones too.
        // SAFETY: the descriptor is valid for the lifetime of `direct`; F_SETFL takes an int.
        if unsafe { fcntl(direct.as_raw_fd(), F_SETFL, 0i32) } != 0 {
            return None;
        }
        Some(direct)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_on_the_full_drive_may_have_lost_something() {
        let dir = tempfile::tempdir().unwrap();
        let full = dir.path().join("full");
        pretend::full(&full, true);
        let lost = nothing_lost(&full.join("a.mp4")).unwrap_err();
        assert_eq!(lost.kind(), io::ErrorKind::StorageFull);
        assert!(nothing_lost(&full).is_err());
        assert!(nothing_lost(&dir.path().join("a.mp4")).is_ok());
        pretend::full(&full, false);
        assert!(nothing_lost(&full.join("a.mp4")).is_ok());
    }

    #[test]
    fn the_shared_storage_of_a_phone_is_told_by_its_mount() {
        // Android 16.
        let mounts = "\
103 71 253:55 / /data rw,nosuid,nodev,noatime shared:36 - ext4 /dev/block/dm-55 rw,seclabel
210 103 0:41 / /mnt/user/0/emulated rw,nosuid shared:39 - fuse /dev/fuse rw,lazytime
240 210 0:141 / /storage/emulated rw,nosuid,noatime master:39 - fuse /dev/fuse rw,lazytime,user_id=0
77 71 0:42 / /sys/fs/fuse/connections rw,relatime shared:9 - fusectl none rw
78 71 0:43 / /mnt/sshfs rw,relatime shared:9 - fuse.sshfs me@host:/ rw
";
        assert!(is_fuse_mount(mounts, 0, 141));
        assert!(is_fuse_mount(mounts, 0, 43));
        assert!(!is_fuse_mount(mounts, 253, 55));
        assert!(!is_fuse_mount(mounts, 0, 42), "not a drive");
        assert!(!is_fuse_mount(mounts, 0, 4));
        assert!(!is_fuse_mount("", 0, 41));
    }
}
