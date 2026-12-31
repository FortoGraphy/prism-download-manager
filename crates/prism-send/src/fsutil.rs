//! Where received files go: names from other devices are made safe, never leave the receive
//! folder, and never overwrite a file that's already there.

use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

const RESERVED: &[&str] = &[
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// One path component made safe on every system: no separators or control characters, nothing
/// Windows forbids, no trailing dots or spaces, not empty, at most 200 bytes.
pub fn safe_component(name: &str) -> Option<String> {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let trimmed = cleaned.trim().trim_end_matches(['.', ' ']).to_string();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return None;
    }
    let stem = trimmed.split('.').next().unwrap_or("").to_ascii_lowercase();
    let mut out = if RESERVED.contains(&stem.as_str()) {
        format!("_{trimmed}")
    } else {
        trimmed
    };
    if out.len() > 200 {
        let mut cut = 200;
        while !out.is_char_boundary(cut) {
            cut -= 1;
        }
        // Keep the extension when shortening.
        let ext = Path::new(&out)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_string());
        out.truncate(cut);
        if let Some(ext) = ext.filter(|e| e.len() < 16) {
            let mut keep = 200 - ext.len() - 1;
            while !out.is_char_boundary(keep) {
                keep -= 1;
            }
            out.truncate(keep);
            out = format!("{out}.{ext}");
        }
    }
    Some(out)
}

/// The relative path a sender gave ("Folder/sub/file.txt"), made safe. `None` when nothing usable
/// is left or it tries to leave the folder (absolute paths, "..", drive letters).
pub fn safe_relative(name: &str) -> Option<PathBuf> {
    let normalized = name.replace('\\', "/");
    if normalized.starts_with('/')
        || normalized.contains(":/")
        || normalized.chars().nth(1) == Some(':')
    {
        return None;
    }
    let mut out = PathBuf::new();
    let mut depth = 0;
    for part in normalized.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            return None;
        }
        out.push(safe_component(part)?);
        depth += 1;
        if depth > 32 {
            return None;
        }
    }
    // Belt and braces: what's left must be plain relative components.
    if out.as_os_str().is_empty() || out.components().any(|c| !matches!(c, Component::Normal(_))) {
        return None;
    }
    Some(out)
}

/// `dir/name`, or `dir/name (1).ext`, `(2)`… if taken (also by an unfinished `.prismpart`).
pub fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let candidate = dir.join(name);
    if !taken(&candidate) {
        return candidate;
    }
    let p = Path::new(name);
    let (stem, ext) = match (
        p.file_stem().and_then(|s| s.to_str()),
        p.extension().and_then(|e| e.to_str()),
    ) {
        (Some(s), Some(e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (name.to_string(), String::new()),
    };
    for n in 1..10_000 {
        let c = dir.join(format!("{stem} ({n}){ext}"));
        if !taken(&c) {
            return c;
        }
    }
    dir.join(format!("{stem} ({}){ext}", uuid::Uuid::new_v4().simple()))
}

fn taken(p: &Path) -> bool {
    p.exists() || part_path(p).exists()
}

/// The file a transfer writes into before it's complete.
pub fn part_path(final_path: &Path) -> PathBuf {
    let mut s = final_path.as_os_str().to_owned();
    s.push(".prismpart");
    PathBuf::from(s)
}

/// Gives a received file its name, or the next free one. On Windows another program (an
/// antivirus, a player making a preview) may be reading the file that was just written; while it
/// does, the file can't be renamed. Prism waits, and when that takes too long the file is copied:
/// it was received whole, and sending it again ended the same way every time.
pub async fn give_name(part: &Path, wanted: &Path) -> std::io::Result<PathBuf> {
    give_name_within(part, wanted, Duration::from_secs(20)).await
}

async fn give_name_within(
    part: &Path,
    wanted: &Path,
    patience: Duration,
) -> std::io::Result<PathBuf> {
    let started = Instant::now();
    let mut pause = Duration::from_millis(50);
    loop {
        // The name may have been taken meanwhile by something else: never overwrite.
        let target = free_name(wanted);
        let e = match tokio::fs::rename(part, &target).await {
            Ok(()) => return Ok(target),
            Err(e) => e,
        };
        // ERROR_SHARING_VIOLATION, ERROR_LOCK_VIOLATION
        if !(cfg!(windows) && matches!(e.raw_os_error(), Some(32 | 33))) {
            return Err(e);
        }
        if started.elapsed() < patience {
            tokio::time::sleep(pause).await;
            pause = (pause * 2).min(Duration::from_secs(1));
            continue;
        }
        tracing::info!("send: another program holds the received file, copying it");
        let target = free_name(wanted);
        if let Err(copying) = tokio::fs::copy(part, &target).await {
            tracing::warn!("send: copy: {copying}");
            let _ = tokio::fs::remove_file(&target).await;
            return Err(e);
        }
        remove_later(part.to_path_buf());
        return Ok(target);
    }
}

/// `wanted`, or the next free name beside it.
fn free_name(wanted: &Path) -> PathBuf {
    if !wanted.exists() {
        return wanted.to_path_buf();
    }
    let dir = wanted.parent().map(Path::to_path_buf).unwrap_or_default();
    let name = wanted
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    unique_path(&dir, &name)
}

/// Removes a part file as soon as the program that holds it lets go (for up to ten minutes).
fn remove_later(part: PathBuf) {
    tokio::spawn(async move {
        for _ in 0..120 {
            match tokio::fs::remove_file(&part).await {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }
                _ => return,
            }
        }
        tracing::warn!("send: {} is still in use and stays", part.display());
    });
}

/// Free space where `dir` is (or its nearest existing parent).
pub fn free_space(dir: &Path) -> Option<u64> {
    let mut d = dir;
    loop {
        if d.exists() {
            return fs4::available_space(d).ok();
        }
        d = d.parent()?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_names_inside_the_folder() {
        assert_eq!(
            safe_relative("photo.jpg").unwrap(),
            PathBuf::from("photo.jpg")
        );
        assert_eq!(
            safe_relative("Trip/day 1/a.jpg").unwrap(),
            PathBuf::from("Trip").join("day 1").join("a.jpg")
        );
        assert_eq!(
            safe_relative("Trip\\b.jpg").unwrap(),
            PathBuf::from("Trip").join("b.jpg")
        );
        assert!(safe_relative("../evil.txt").is_none());
        assert!(safe_relative("a/../../evil.txt").is_none());
        assert!(safe_relative("/etc/passwd").is_none());
        assert!(safe_relative("C:\\Windows\\x.dll").is_none());
        assert!(safe_relative("C:evil").is_none());
        assert!(safe_relative("").is_none());
        assert!(safe_relative("./././").is_none());
    }

    #[test]
    fn cleans_what_windows_forbids() {
        assert_eq!(safe_component("a<b>c?.txt").unwrap(), "a_b_c_.txt");
        assert_eq!(safe_component("CON.txt").unwrap(), "_CON.txt");
        assert_eq!(safe_component("name. . ").unwrap(), "name");
        assert!(safe_component("..").is_none());
        assert!(safe_component("  ").is_none());
        let long = format!("{}.mkv", "é".repeat(300));
        let s = safe_component(&long).unwrap();
        assert!(s.len() <= 200 && s.ends_with(".mkv"));
    }

    #[test]
    fn never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), "x").unwrap();
        assert_eq!(
            unique_path(dir.path(), "a.txt"),
            dir.path().join("a (1).txt")
        );
        std::fs::write(part_path(&dir.path().join("a (1).txt")), "x").unwrap();
        assert_eq!(
            unique_path(dir.path(), "a.txt"),
            dir.path().join("a (2).txt")
        );
        assert_eq!(
            unique_path(dir.path(), "new.txt"),
            dir.path().join("new.txt")
        );
        std::fs::write(dir.path().join("README"), "x").unwrap();
        assert_eq!(
            unique_path(dir.path(), "README"),
            dir.path().join("README (1)")
        );
    }

    #[test]
    fn knows_free_space_of_a_folder_not_made_yet() {
        let dir = tempfile::tempdir().unwrap();
        assert!(free_space(&dir.path().join("not/yet/made")).unwrap() > 0);
    }

    /// Reads the file and lets nobody rename or delete it, as an antivirus does.
    #[cfg(windows)]
    fn hold(p: &Path) -> std::fs::File {
        use std::os::windows::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(p)
            .unwrap()
    }

    #[tokio::test]
    async fn a_received_file_never_replaces_another() {
        let dir = tempfile::tempdir().unwrap();
        let wanted = dir.path().join("a.mp4");
        std::fs::write(&wanted, b"mine").unwrap();
        std::fs::write(part_path(&wanted), b"received").unwrap();
        let got = give_name(&part_path(&wanted), &wanted).await.unwrap();
        assert_ne!(got, wanted);
        assert_eq!(std::fs::read(&got).unwrap(), b"received");
        assert_eq!(std::fs::read(&wanted).unwrap(), b"mine");
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn a_file_in_use_gets_its_name_a_moment_later() {
        let dir = tempfile::tempdir().unwrap();
        let wanted = dir.path().join("a.mp4");
        std::fs::write(part_path(&wanted), b"received").unwrap();
        let held = hold(&part_path(&wanted));
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(400)).await;
            drop(held);
        });
        let got = give_name(&part_path(&wanted), &wanted).await.unwrap();
        assert_eq!(got, wanted);
        assert!(!part_path(&wanted).exists());
        assert_eq!(std::fs::read(&got).unwrap(), b"received");
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn a_file_that_stays_in_use_is_copied() {
        let dir = tempfile::tempdir().unwrap();
        let wanted = dir.path().join("a.mp4");
        std::fs::write(part_path(&wanted), b"received").unwrap();
        let _held = hold(&part_path(&wanted));
        let got = give_name_within(&part_path(&wanted), &wanted, Duration::from_millis(200))
            .await
            .unwrap();
        assert_eq!(got, wanted);
        assert_eq!(std::fs::read(&got).unwrap(), b"received");
    }
}
