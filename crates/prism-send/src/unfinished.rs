//! The pieces of files that are just arriving, written down before their first byte. When the
//! system ends the app in the middle, the next start removes exactly these, so half a film
//! doesn't stay in the folder for good.

use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

/// Each session has a list of its own: one that ends takes nothing from the next one.
/// ("unfinished.txt" is how older versions called the only one.)
const NAME: &str = "unfinished";

/// The pieces of one receiving session.
#[derive(Debug, Clone)]
pub(crate) struct Unfinished {
    list: PathBuf,
    /// Where the session saves to.
    folder: PathBuf,
}

impl Unfinished {
    pub fn new(data_dir: &Path, folder: &Path, session: &str) -> Self {
        Self {
            list: data_dir.join("send").join(format!("{NAME}-{session}.txt")),
            folder: folder.to_path_buf(),
        }
    }

    /// Notes a piece about to be made: one more line, so thousands of small files don't write
    /// the whole list again and again.
    pub fn note(&self, part: &Path) {
        let Ok(inside) = part.strip_prefix(&self.folder) else {
            return;
        };
        let written = serde_json::to_string(&(&self.folder, inside))
            .map_err(std::io::Error::other)
            .and_then(|line| {
                std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&self.list)?
                    .write_all(format!("{line}\n").as_bytes())
            });
        if let Err(e) = written {
            tracing::warn!("send: an unfinished file isn't noted: {e}");
        }
    }

    /// The session is over and its pieces are gone.
    pub fn clear(&self) {
        let _ = std::fs::remove_file(&self.list);
    }
}

/// Removes what sessions left behind when the app was ended. Only before anything is received.
/// `folder`: where received files go now; on an iPhone the old folder has another path after an
/// update of the app.
pub(crate) fn clean_up(data_dir: &Path, folder: &Path) {
    let Ok(all) = std::fs::read_dir(data_dir.join("send")) else {
        return;
    };
    for list in all.flatten() {
        let name = list.file_name();
        let name = name.to_string_lossy();
        if name.starts_with(NAME) && name.ends_with(".txt") {
            clean_up_list(&list.path(), folder);
        }
    }
}

fn clean_up_list(list: &Path, folder: &Path) {
    let Ok(text) = std::fs::read_to_string(list) else {
        return;
    };
    let mut left = String::new();
    for line in text.lines() {
        // The last line may be cut short: its piece wasn't made yet.
        let Ok((was, inside)) = serde_json::from_str::<(PathBuf, PathBuf)>(line) else {
            continue;
        };
        if inside.extension().is_none_or(|e| e != "prismpart") {
            continue;
        }
        let base = if was.exists() { &was } else { folder };
        let gone = match std::fs::remove_file(base.join(&inside)) {
            Ok(()) => {
                tracing::info!("send: removed an unfinished file");
                true
            }
            // A card that isn't in the phone right now: the next start tries again.
            Err(e) if e.kind() == ErrorKind::NotFound => base.exists(),
            Err(e) => {
                tracing::warn!("send: an unfinished file stays: {e}");
                false
            }
        };
        if !gone {
            left.push_str(line);
            left.push('\n');
        }
    }
    let _ = if left.is_empty() {
        std::fs::remove_file(list)
    } else {
        std::fs::write(list, left)
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lists(data: &Path) -> Vec<PathBuf> {
        let all = std::fs::read_dir(data.join("send")).unwrap().flatten();
        all.map(|e| e.path()).collect()
    }

    #[test]
    fn removes_exactly_what_was_noted() {
        let dir = tempfile::tempdir().unwrap();
        let (data, folder) = (dir.path().join("data"), dir.path().join("Prism Send"));
        std::fs::create_dir_all(data.join("send")).unwrap();
        std::fs::create_dir_all(folder.join("Trip")).unwrap();
        let u = Unfinished::new(&data, &folder, "1");
        let ours = folder.join("Trip").join("film.mp4.prismpart");
        let other = folder.join("someone else's.prismpart");
        let whole = folder.join("done.txt");
        for p in [&ours, &other, &whole] {
            std::fs::write(p, "x").unwrap();
        }
        u.note(&ours);
        // Finished before the app ended, and a file that isn't a piece.
        u.note(&folder.join("done.txt.prismpart"));
        u.note(&whole);
        u.note(&dir.path().join("outside.prismpart"));
        std::fs::OpenOptions::new()
            .append(true)
            .open(&u.list)
            .unwrap()
            .write_all(b"[\"cut sho")
            .unwrap();
        // The list of an older version.
        let older = folder.join("older.mp4.prismpart");
        std::fs::write(&older, "x").unwrap();
        let line = serde_json::to_string(&(&folder, "older.mp4.prismpart")).unwrap();
        std::fs::write(data.join("send").join("unfinished.txt"), line).unwrap();
        clean_up(&data, &folder);
        assert!(!ours.exists() && !older.exists());
        assert!(other.exists() && whole.exists());
        assert!(lists(&data).is_empty());
    }

    #[test]
    fn follows_a_moved_folder_and_waits_for_a_missing_one() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        std::fs::create_dir_all(data.join("send")).unwrap();
        let (old, new) = (dir.path().join("old"), dir.path().join("new"));
        Unfinished::new(&data, &old, "1").note(&old.join("film.mp4.prismpart"));
        // Neither is there: nothing is forgotten, also after another session.
        clean_up(&data, &new);
        let other = dir.path().join("other");
        let session = Unfinished::new(&data, &other, "2");
        session.clear();
        session.note(&other.join("song.mp3.prismpart"));
        session.clear();
        assert_eq!(lists(&data).len(), 1);
        let left = std::fs::read_to_string(&lists(&data)[0]).unwrap();
        assert!(left.contains("film.mp4") && !left.contains("song.mp3"));
        std::fs::create_dir_all(&new).unwrap();
        std::fs::write(new.join("film.mp4.prismpart"), "x").unwrap();
        clean_up(&data, &new);
        assert!(!new.join("film.mp4.prismpart").exists());
        assert!(lists(&data).is_empty());
    }

    /// The next session begins while the last one still deletes its pieces.
    #[test]
    fn a_session_that_ends_takes_nothing_from_the_next_one() {
        let dir = tempfile::tempdir().unwrap();
        let (data, folder) = (dir.path().join("data"), dir.path().join("Prism Send"));
        std::fs::create_dir_all(data.join("send")).unwrap();
        std::fs::create_dir_all(&folder).unwrap();
        let first = Unfinished::new(&data, &folder, "1");
        first.note(&folder.join("a.prismpart"));
        let second = Unfinished::new(&data, &folder, "2");
        let half = folder.join("b.prismpart");
        second.note(&half);
        std::fs::write(&half, "x").unwrap();
        first.clear();
        clean_up(&data, &folder);
        assert!(!half.exists());
    }
}
