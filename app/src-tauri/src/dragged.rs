//! Finished files dragged out of Prism and moved by the drop (#355). Explorer copies a file
//! dragged to another drive and moves one dragged within the same drive (Shift and Ctrl choose),
//! so a download can leave its folder. Prism follows it into the folder it was dropped in when
//! that's an open Explorer window or the desktop; anywhere else (a folder inside one, the
//! navigation pane), the download shows "File missing" like any file moved outside Prism.
//! Windows only: on macOS the drag still copies.

use prism_core::manager::{Core, ItemPatch};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};

/// A dragged download: its id, its file and that file's size.
pub type Dragged = (String, PathBuf, u64);

/// How long a move may take: to another drive, Explorer copies the file first and deletes it
/// when the copy is done. A file still there after this stays where it is (the move was
/// cancelled, or it turned into a copy); the main window's own check sees later moves.
const MOVE_TIMEOUT: Duration = Duration::from_secs(15 * 60);

/// The dragged files, with their sizes: what the drop is checked against.
pub fn dragged(files: Vec<(String, PathBuf)>) -> Vec<Dragged> {
    files
        .into_iter()
        .map(|(id, path)| {
            let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            (id, path, size)
        })
        .collect()
}

/// After a drop that moved `files`: waits (on a thread of its own) until they're gone, then
/// points each download at its file's new folder and tells the windows to check for missing
/// files again.
pub fn follow(app: AppHandle, core: Core, files: Vec<Dragged>) {
    let spawned = std::thread::Builder::new()
        .name("dragged-files".into())
        .spawn(move || {
            let gone = wait_until_gone(files, MOVE_TIMEOUT);
            if gone.is_empty() {
                return;
            }
            let folders = drop_folders();
            for (id, path, size) in &gone {
                match new_folder(path, *size, &folders) {
                    Some(dir) => {
                        let patch = ItemPatch {
                            save_dir: Some(dir.clone()),
                            ..Default::default()
                        };
                        match core.update_item(id, patch) {
                            Ok(_) => tracing::info!("dragged file moved to {}", dir.display()),
                            Err(e) => tracing::warn!("dragged file moved, not followed: {e:#}"),
                        }
                    }
                    None => tracing::info!("dragged file moved somewhere Prism can't see"),
                }
            }
            let _ = app.emit("files-moved", ());
        });
    if let Err(e) = spawned {
        tracing::warn!("dragged files: could not follow them: {e}");
    }
}

/// The files that left their folder within `timeout`; it returns as soon as all of them have.
fn wait_until_gone(mut files: Vec<Dragged>, timeout: Duration) -> Vec<Dragged> {
    let start = Instant::now();
    let mut gone = Vec::new();
    loop {
        let (left, stayed): (Vec<_>, Vec<_>) = files.into_iter().partition(|f| !f.1.exists());
        gone.extend(left);
        files = stayed;
        if files.is_empty() || start.elapsed() >= timeout {
            return gone;
        }
        // Within the same drive the move is a rename and done at once; quick checks first.
        let pause = if start.elapsed() < Duration::from_secs(10) {
            Duration::from_millis(250)
        } else {
            Duration::from_secs(2)
        };
        std::thread::sleep(pause);
    }
}

/// The folder of `candidates` that has the moved file: the same name and size.
fn new_folder(old: &Path, size: u64, candidates: &[PathBuf]) -> Option<PathBuf> {
    let name = old.file_name()?;
    let old_dir = old.parent();
    candidates
        .iter()
        .filter(|dir| Some(dir.as_path()) != old_dir)
        .find(|dir| std::fs::metadata(dir.join(name)).is_ok_and(|m| m.is_file() && m.len() == size))
        .cloned()
}

/// Where a drop can have put a file Prism can find: the folders open in Explorer windows (every
/// tab) and the desktop.
fn drop_folders() -> Vec<PathBuf> {
    let mut folders = explorer::open_folders();
    if let Some(desktop) = explorer::desktop() {
        folders.push(desktop);
    }
    folders
}

mod explorer {
    use ::windows::Win32::System::Com::{
        CLSCTX_LOCAL_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
        CoUninitialize,
    };
    use ::windows::Win32::System::Variant::VARIANT;
    use ::windows::Win32::UI::Shell::{
        FOLDERID_Desktop, IShellWindows, IWebBrowserApp, KF_FLAG_DEFAULT, SHGetKnownFolderPath,
        ShellWindows,
    };
    use ::windows::core::Interface;
    use std::path::PathBuf;

    /// The folders shown in Explorer's windows and tabs. Others in the list (Internet
    /// Explorer pages, "This PC" and other places that aren't folders) are left out.
    pub fn open_folders() -> Vec<PathBuf> {
        // SAFETY: COM is set up for this thread (a thread of its own, see `follow`) and taken
        // down again when it's done; the interfaces are released when dropped.
        unsafe {
            let init = CoInitializeEx(None, COINIT_MULTITHREADED);
            let folders = list().unwrap_or_else(|e| {
                tracing::debug!("dragged files: no Explorer windows to look in: {e}");
                Vec::new()
            });
            if init.is_ok() {
                CoUninitialize();
            }
            folders
        }
    }

    unsafe fn list() -> ::windows::core::Result<Vec<PathBuf>> {
        let windows: IShellWindows =
            unsafe { CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)? };
        let count = unsafe { windows.Count()? };
        let mut folders = Vec::new();
        for i in 0..count {
            let Ok(window) = (unsafe { windows.Item(&VARIANT::from(i)) }) else {
                continue;
            };
            let Ok(browser) = window.cast::<IWebBrowserApp>() else {
                continue;
            };
            let Ok(location) = (unsafe { browser.LocationURL() }) else {
                continue;
            };
            if let Some(path) = super::folder_of(&location.to_string()) {
                folders.push(path);
            }
        }
        Ok(folders)
    }

    /// The user's desktop, wherever it is (OneDrive moves it).
    pub fn desktop() -> Option<PathBuf> {
        // SAFETY: the returned string is freed with CoTaskMemFree, as the function asks.
        unsafe {
            let raw = SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None).ok()?;
            let path = raw.to_string().ok().map(PathBuf::from);
            CoTaskMemFree(Some(raw.0 as *const _));
            path
        }
    }
}

/// The folder an Explorer window shows, from its location (`file:///C:/Users/…`,
/// `file://server/share/…`); `None` for places that aren't folders.
fn folder_of(location: &str) -> Option<PathBuf> {
    let url = url::Url::parse(location).ok()?;
    if url.scheme() != "file" {
        return None;
    }
    url.to_file_path().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_moved_file_is_found_by_its_name_and_size() {
        let from = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let there = tempfile::tempdir().unwrap();
        let old = from.path().join("movie.mkv");
        std::fs::write(there.path().join("movie.mkv"), b"12345").unwrap();
        // Same name, other size: another file.
        std::fs::write(elsewhere.path().join("movie.mkv"), b"123").unwrap();
        let candidates = [elsewhere.path().to_path_buf(), there.path().to_path_buf()];
        assert_eq!(
            new_folder(&old, 5, &candidates).as_deref(),
            Some(there.path())
        );
        assert_eq!(new_folder(&old, 6, &candidates), None);
        // The folder it left doesn't count, should a file of the name be back there.
        std::fs::write(&old, b"12345").unwrap();
        let candidates = [from.path().to_path_buf()];
        assert_eq!(new_folder(&old, 5, &candidates), None);
    }

    #[test]
    fn only_files_that_left_count_as_moved() {
        let dir = tempfile::tempdir().unwrap();
        let stays = dir.path().join("stays.zip");
        std::fs::write(&stays, b"x").unwrap();
        let files = vec![
            ("a".to_string(), stays.clone(), 1),
            ("b".to_string(), dir.path().join("gone.zip"), 1),
        ];
        let gone = wait_until_gone(files, Duration::from_millis(300));
        assert_eq!(gone.len(), 1);
        assert_eq!(gone[0].0, "b");
    }

    #[test]
    fn explorer_locations_become_folders() {
        assert_eq!(
            folder_of("file:///C:/Users/Jan%20Nov%C3%A1k/Downloads"),
            Some(PathBuf::from(r"C:\Users\Jan Novák\Downloads"))
        );
        assert_eq!(
            folder_of("file://server/share/files"),
            Some(PathBuf::from(r"\\server\share\files"))
        );
        assert_eq!(folder_of(""), None);
        assert_eq!(folder_of("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"), None);
        assert_eq!(folder_of("https://example.com/"), None);
    }

    /// Asks the real Explorer which folders are open: whatever they are, the call works and
    /// gives folders that exist. Not run by default: it talks to the desktop's Explorer, which a
    /// build machine may not have.
    #[test]
    #[ignore = "talks to the real Explorer"]
    fn explorer_windows_can_be_listed() {
        let folders = std::thread::spawn(drop_folders).join().unwrap();
        assert!(folders.iter().any(|f| f.is_dir()), "{folders:?}");
    }
}
