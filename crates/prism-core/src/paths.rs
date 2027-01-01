//! Well-known locations of Prism's per-user data.
//!
//! The layout must stay in sync with `prism-native-host`, which reads `ipc/ipc.json`
//! from the same data directory to find the running app.

use std::path::{Path, PathBuf};

/// Environment variable that overrides the data directory (tests, portable mode).
pub const DATA_DIR_ENV: &str = "PRISM_DATA_DIR";

/// Per-user application data directory.
///
/// * Windows: `%APPDATA%\Prism`
/// * Linux:   `$XDG_DATA_HOME/prism` (default `~/.local/share/prism`)
/// * macOS:   `~/Library/Application Support/Prism`
///
/// A `portable.txt` file next to the executable switches to `<exe dir>/data`.
pub fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os(DATA_DIR_ENV) {
        return PathBuf::from(dir);
    }
    if let Some(portable) = portable_dir() {
        return portable;
    }
    let base = dirs::data_dir().unwrap_or_else(|| PathBuf::from("."));
    if cfg!(target_os = "linux") {
        base.join("prism")
    } else {
        base.join("Prism")
    }
}

fn portable_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    dir.join("portable.txt").exists().then(|| dir.join("data"))
}

pub fn database_path() -> PathBuf {
    data_dir().join("prism.db")
}

/// Folder holding `ipc.json`, so a Flatpak browser can be granted read-only access to the
/// folder and see replacements of the file (a shared file keeps its old inode).
pub fn ipc_dir_in(data_dir: &Path) -> PathBuf {
    data_dir.join("ipc")
}

pub fn ipc_dir() -> PathBuf {
    ipc_dir_in(&data_dir())
}

pub fn ipc_file_in(data_dir: &Path) -> PathBuf {
    ipc_dir_in(data_dir).join("ipc.json")
}

pub fn ipc_file() -> PathBuf {
    ipc_file_in(&data_dir())
}

pub fn logs_dir() -> PathBuf {
    data_dir().join("logs")
}

/// Directory for managed tools (yt-dlp, ffmpeg).
pub fn tools_dir() -> PathBuf {
    data_dir().join("tools")
}

/// Default folder for finished downloads (`~/Downloads/Prism` style is avoided:
/// IDM users expect category sub-folders directly under Downloads).
pub fn default_download_dir() -> PathBuf {
    dirs::download_dir()
        .or_else(|| dirs::home_dir().map(|h| h.join("Downloads")))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn ensure_dirs() -> std::io::Result<()> {
    std::fs::create_dir_all(data_dir())?;
    std::fs::create_dir_all(ipc_dir())?;
    std::fs::create_dir_all(logs_dir())?;
    std::fs::create_dir_all(tools_dir())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipc_file_lives_in_its_own_folder() {
        let data = Path::new("/data/prism");
        assert_eq!(ipc_dir_in(data), data.join("ipc"));
        assert_eq!(ipc_file_in(data), data.join("ipc").join("ipc.json"));
    }
}
