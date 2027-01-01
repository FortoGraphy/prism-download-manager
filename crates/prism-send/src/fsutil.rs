//! Where received files go: names from other devices are made safe, never leave the receive
//! folder, and never overwrite a file that's already there.

use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

const RESERVED: &[&str] = &[
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// Characters nobody sees that change how a name reads: "photo_\u{202E}gpj.apk" looks like
/// "photo_kpa.jpg". The two joiners (U+200C, U+200D) stay: Persian words and emoji need them.
pub(crate) fn invisible(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{061C}'
            | '\u{180E}'
            | '\u{200B}'
            | '\u{200E}'
            | '\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{FEFF}'
            | '\u{FFF9}'..='\u{FFFB}'
    )
}

/// One path component made safe on every system: no separators or control characters, nothing
/// Windows forbids, nothing invisible, no trailing dots or spaces, not empty, at most 200 bytes.
pub fn safe_component(name: &str) -> Option<String> {
    let cleaned: String = name
        .chars()
        .filter(|c| !invisible(*c))
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            // The two line breaks that don't count as control characters.
            '\u{2028}' | '\u{2029}' => '_',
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
    #[cfg(test)]
    slow::wait(dir);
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

/// Gives a received file its name, or the next free one: something else may have got that name
/// meanwhile, and nothing is overwritten. On Windows another program (an antivirus, a player making
/// a preview) may be reading the file that was just written; while it does, the file can't be
/// renamed. Prism waits, and when that takes too long the file is copied: it was received whole,
/// and sending it again ended the same way every time. Blocks, so not on an async thread.
pub fn give_name(part: &Path, wanted: &Path) -> std::io::Result<PathBuf> {
    give_name_within(part, wanted, Duration::from_secs(20))
}

fn give_name_within(part: &Path, wanted: &Path, patience: Duration) -> std::io::Result<PathBuf> {
    use std::io::ErrorKind::{AlreadyExists, PermissionDenied};
    let started = Instant::now();
    let mut pause = Duration::from_millis(50);
    let mut refused = [100, 300, 1000].into_iter();
    let mut taken = 0;
    loop {
        let target = free_name(wanted);
        let e = match prism_engine::rename_no_replace(part, &target) {
            Ok(true) => return Ok(target),
            // Something got that name just now. (A link to nowhere looks free and never is.)
            Ok(false) if taken < 100 => {
                taken += 1;
                continue;
            }
            Ok(false) => AlreadyExists.into(),
            Err(e) => e,
        };
        // ERROR_SHARING_VIOLATION, ERROR_LOCK_VIOLATION
        if cfg!(windows) && matches!(e.raw_os_error(), Some(32 | 33)) {
            if started.elapsed() >= patience {
                return copy_held(part, wanted).ok_or(e);
            }
            std::thread::sleep(pause);
            pause = (pause * 2).min(Duration::from_secs(1));
            continue;
        }
        match refused.next() {
            Some(wait) if e.kind() == PermissionDenied => {
                std::thread::sleep(Duration::from_millis(wait));
            }
            // Nobody can have this name, although nothing is there.
            _ => return prism_engine::rename_numbered(part, &target)?.ok_or(e),
        }
    }
}

/// Copies a received file that another program holds; the part goes when that one lets go.
fn copy_held(part: &Path, wanted: &Path) -> Option<PathBuf> {
    tracing::info!("send: another program holds the received file, copying it");
    for _ in 0..100 {
        let target = free_name(wanted);
        let mut new = std::fs::OpenOptions::new();
        let copied = match new.write(true).create_new(true).open(&target) {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => Err(e),
            Ok(mut to) => std::fs::File::open(part)
                .and_then(|mut from| std::io::copy(&mut from, &mut to))
                .and_then(|_| to.sync_all())
                .inspect_err(|_| {
                    let _ = std::fs::remove_file(&target);
                }),
        };
        return match copied {
            Ok(()) => {
                remove_later(part.to_path_buf());
                Some(target)
            }
            Err(e) => {
                tracing::warn!("send: copy: {e}");
                None
            }
        };
    }
    None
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
    std::thread::spawn(move || {
        for _ in 0..120 {
            match std::fs::remove_file(&part) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    std::thread::sleep(Duration::from_secs(5));
                }
                _ => return,
            }
        }
        tracing::warn!("send: {} is still in use and stays", part.display());
    });
}

/// Free space where `dir` is (or its nearest existing parent).
pub fn free_space(dir: &Path) -> Option<u64> {
    #[cfg(test)]
    slow::wait(dir);
    let mut d = dir;
    loop {
        if d.exists() {
            return fs4::available_space(d).ok();
        }
        d = d.parent()?;
    }
}

/// A folder on a slow disk (a card, a sleeping drive, a drive in the network).
#[cfg(test)]
pub(crate) mod slow {
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    static FOLDERS: parking_lot::Mutex<Vec<(PathBuf, Duration)>> =
        parking_lot::Mutex::new(Vec::new());

    pub fn make(dir: &Path, by: Duration) {
        FOLDERS.lock().push((dir.to_path_buf(), by));
    }

    pub fn wait(dir: &Path) {
        let by = FOLDERS
            .lock()
            .iter()
            .find(|f| dir.starts_with(&f.0))
            .map(|f| f.1);
        if let Some(by) = by {
            std::thread::sleep(by);
        }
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
    fn a_name_reads_as_what_it_is() {
        assert_eq!(
            safe_component("photo_\u{202E}gpj.apk").unwrap(),
            "photo_gpj.apk"
        );
        for c in "\u{200B}\u{200E}\u{200F}\u{202A}\u{202D}\u{2066}\u{2069}\u{061C}\u{FEFF}\u{00AD}"
            .chars()
        {
            assert_eq!(
                safe_component(&format!("a{c}.jpg{c}")).unwrap(),
                "a.jpg",
                "{c:?}"
            );
        }
        // Hidden marks don't save a reserved name or a name of dots.
        assert_eq!(safe_component("C\u{200B}ON.txt").unwrap(), "_CON.txt");
        assert!(safe_component(".\u{200E}.").is_none());
        assert!(safe_relative("a/.\u{200E}./b").is_none());
        assert_eq!(safe_component("a\u{2028}b").unwrap(), "a_b");
        // Persian, a family and right-to-left letters stay as they are.
        for name in [
            "می\u{200C}خواهم.txt",
            "👨\u{200D}👩\u{200D}👧.png",
            "שלום.pdf",
        ] {
            assert_eq!(safe_component(name).unwrap(), name);
        }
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

    #[test]
    fn a_received_file_never_replaces_another() {
        let dir = tempfile::tempdir().unwrap();
        let wanted = dir.path().join("a.mp4");
        std::fs::write(&wanted, b"mine").unwrap();
        std::fs::write(part_path(&wanted), b"received").unwrap();
        let got = give_name(&part_path(&wanted), &wanted).unwrap();
        assert_ne!(got, wanted);
        assert_eq!(std::fs::read(&got).unwrap(), b"received");
        assert_eq!(std::fs::read(&wanted).unwrap(), b"mine");
    }

    #[cfg(windows)]
    #[test]
    fn a_file_in_use_gets_its_name_a_moment_later() {
        let dir = tempfile::tempdir().unwrap();
        let wanted = dir.path().join("a.mp4");
        std::fs::write(part_path(&wanted), b"received").unwrap();
        let held = hold(&part_path(&wanted));
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(400));
            drop(held);
        });
        let got = give_name(&part_path(&wanted), &wanted).unwrap();
        assert_eq!(got, wanted);
        assert!(!part_path(&wanted).exists());
        assert_eq!(std::fs::read(&got).unwrap(), b"received");
    }

    #[cfg(windows)]
    #[test]
    fn a_file_that_stays_in_use_is_copied() {
        let dir = tempfile::tempdir().unwrap();
        let wanted = dir.path().join("a.mp4");
        std::fs::write(part_path(&wanted), b"received").unwrap();
        let _held = hold(&part_path(&wanted));
        let got =
            give_name_within(&part_path(&wanted), &wanted, Duration::from_millis(200)).unwrap();
        assert_eq!(got, wanted);
        assert_eq!(std::fs::read(&got).unwrap(), b"received");
    }
}
