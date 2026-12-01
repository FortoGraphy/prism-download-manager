//! "Extract" for a finished ZIP (#56): its files go into a new folder next to it, named after it.
//! Entries that would land outside that folder (`../`, absolute paths) and symbolic links are
//! skipped, nothing existing is overwritten, and an archive that wouldn't fit on the disk is
//! refused before anything is written.

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};

/// Extracts `archive` into a new folder beside it and returns that folder. A failure halfway
/// removes the folder again.
pub fn extract_zip(archive: &Path) -> Result<PathBuf> {
    let file = File::open(archive).context("open the ZIP")?;
    let mut zip =
        zip::ZipArchive::new(file).map_err(|e| anyhow!("not a ZIP Prism can read: {e}"))?;
    let parent = archive
        .parent()
        .ok_or_else(|| anyhow!("the ZIP has no folder"))?;
    let total: u64 = (0..zip.len())
        .filter_map(|i| zip.by_index_raw(i).ok().map(|f| f.size()))
        .fold(0u64, |a, b| a.saturating_add(b));
    if let Some(free) = crate::platform::available_space(parent)
        && total > free
    {
        bail!("not enough free space: the files need {total} bytes, {free} are free");
    }
    let dest = free_folder(parent, &folder_name(archive));
    fs::create_dir_all(&dest).context("create the folder")?;
    match extract_into(&mut zip, &dest) {
        Ok(()) => Ok(dest),
        Err(e) => {
            let _ = fs::remove_dir_all(&dest);
            Err(e)
        }
    }
}

fn extract_into(zip: &mut zip::ZipArchive<File>, dest: &Path) -> Result<()> {
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| anyhow!("read the ZIP: {e}"))?;
        let Some(rel) = entry.enclosed_name() else {
            tracing::warn!(
                "skipped a ZIP entry outside its folder: {:?}",
                entry.name().ok()
            );
            continue;
        };
        if entry.is_symlink() {
            continue;
        }
        let out = dest.join(rel);
        if entry.is_dir() {
            fs::create_dir_all(&out)?;
            continue;
        }
        if let Some(p) = out.parent() {
            fs::create_dir_all(p)?;
        }
        // A name twice in one archive keeps the first file.
        let Ok(mut f) = File::options().write(true).create_new(true).open(&out) else {
            continue;
        };
        io::copy(&mut entry, &mut f)
            .map_err(|e| anyhow!("extract {}: {e}", rel_name(&out, dest)))?;
    }
    Ok(())
}

/// The extracted file's path inside the folder, for an error message.
fn rel_name(out: &Path, dest: &Path) -> String {
    out.strip_prefix(dest).unwrap_or(out).display().to_string()
}

/// "photos.zip" → "photos"; ".zip" alone → "Extracted".
fn folder_name(archive: &Path) -> String {
    archive
        .file_stem()
        .map(|s| s.to_string_lossy().trim().to_string())
        .filter(|s| !s.is_empty() && !s.starts_with('.'))
        .unwrap_or_else(|| "Extracted".into())
}

/// `name`, or `name (2)`, `name (3)`… whichever doesn't exist yet.
fn free_folder(parent: &Path, name: &str) -> PathBuf {
    let first = parent.join(name);
    if !first.exists() {
        return first;
    }
    (2..)
        .map(|n| parent.join(format!("{name} ({n})")))
        .find(|p| !p.exists())
        .unwrap_or(first)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn zip_with(path: &Path, files: &[(&str, &[u8])]) {
        let mut w = zip::ZipWriter::new(File::create(path).unwrap());
        let opts = zip::write::SimpleFileOptions::default();
        for (name, data) in files {
            w.start_file(*name, opts).unwrap();
            w.write_all(data).unwrap();
        }
        w.finish().unwrap();
    }

    #[test]
    fn a_zip_goes_into_a_new_folder_beside_it() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("photos.zip");
        zip_with(&a, &[("a.txt", b"one"), ("sub/b.txt", b"two")]);
        let out = extract_zip(&a).unwrap();
        assert_eq!(out, dir.path().join("photos"));
        assert_eq!(fs::read(out.join("a.txt")).unwrap(), b"one");
        assert_eq!(fs::read(out.join("sub").join("b.txt")).unwrap(), b"two");
        // Again: a second folder, the first one untouched.
        let again = extract_zip(&a).unwrap();
        assert_eq!(again, dir.path().join("photos (2)"));
    }

    #[test]
    fn entries_outside_the_folder_are_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("evil.zip");
        zip_with(&a, &[("../outside.txt", b"x"), ("ok.txt", b"y")]);
        let out = extract_zip(&a).unwrap();
        assert!(!dir.path().join("outside.txt").exists());
        assert!(out.join("ok.txt").exists());
    }

    #[test]
    fn a_file_that_is_not_a_zip_leaves_nothing_behind() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("fake.zip");
        fs::write(&a, b"not a zip").unwrap();
        assert!(extract_zip(&a).is_err());
        assert!(!dir.path().join("fake").exists());
    }
}
