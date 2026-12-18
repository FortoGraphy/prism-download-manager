//! Where received files go: names from other devices are made safe, never leave the receive
//! folder, and never overwrite a file that's already there.

use std::path::{Component, Path, PathBuf};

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
}
