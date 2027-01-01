//! The file of the history: read as far as it can be, and never written over by a list that
//! doesn't know what is in it.

use crate::model::HistoryEntry;
use std::fs;
use std::io::{ErrorKind, Result, Write};
use std::path::{Path, PathBuf};

/// Where a list is written before it takes the place of the last one.
fn newest(path: &Path) -> PathBuf {
    path.with_extension("json.tmp")
}

/// Where a damaged file is kept.
fn damaged(path: &Path) -> PathBuf {
    path.with_extension("damaged.json")
}

/// The user cleared the history: what was kept of a damaged one goes too.
pub(crate) fn forget_copy(path: &Path) {
    let _ = fs::remove_file(damaged(path));
}

/// The saved lines; none when nothing was saved yet. An error: there is something, but it can't
/// be read now (another program holds it, the phone wasn't unlocked yet).
pub(crate) fn load(path: &Path) -> Result<Vec<HistoryEntry>> {
    // Written to its end, but it didn't get its place: the other file is older.
    if let Ok(json) = fs::read(newest(path))
        && let (list, true) = read(&json)
    {
        return Ok(list);
    }
    let json = match fs::read(path) {
        Ok(json) => json,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let (list, whole) = read(&json);
    if !whole && !json.is_empty() {
        let kept = damaged(path);
        tracing::warn!(
            "send: the history is damaged, a copy stays in {}",
            kept.display()
        );
        let _ = fs::write(kept, json);
    }
    Ok(list)
}

pub(crate) fn save(path: &Path, list: &[HistoryEntry]) -> Result<()> {
    let new = newest(path);
    let mut f = fs::File::create(&new)?;
    f.write_all(&serde_json::to_vec_pretty(list)?)?;
    f.sync_all()?;
    drop(f);
    fs::rename(&new, path)
}

/// The lines, and whether the file was whole. One this version doesn't understand (written by a
/// newer one) doesn't take the others with it, and neither does a damaged end.
fn read(json: &[u8]) -> (Vec<HistoryEntry>, bool) {
    let known = |line| serde_json::from_value(line).ok();
    if let Ok(all) = serde_json::from_slice::<Vec<serde_json::Value>>(json) {
        return (all.into_iter().filter_map(known).collect(), true);
    }
    let mut list = Vec::new();
    let mut rest = json;
    while let Some(at) = rest.iter().position(|b| *b == b'{') {
        rest = &rest[at..];
        let mut lines = serde_json::Deserializer::from_slice(rest).into_iter();
        let Some(Ok(line)) = lines.next() else { break };
        rest = &rest[lines.byte_offset()..];
        list.extend(known(line));
    }
    (list, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Direction;

    fn line(id: &str) -> HistoryEntry {
        HistoryEntry {
            id: id.into(),
            direction: Direction::In,
            device: "Blue Beam".into(),
            at: 1,
            names: vec!["a {file}, [1].txt".into()],
            file_count: 1,
            total: 1,
            text: None,
            folder: None,
            paths: Vec::new(),
            ok: true,
        }
    }

    #[test]
    fn a_damaged_end_costs_only_what_was_there() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.json");
        assert!(load(&path).unwrap().is_empty());
        let list: Vec<_> = ["1", "2", "3"].map(line).into();
        save(&path, &list).unwrap();
        assert_eq!(load(&path).unwrap(), list);

        let mut json = fs::read(&path).unwrap();
        json.truncate(json.len() - 20);
        json.extend([0; 40]);
        fs::write(&path, &json).unwrap();
        assert_eq!(load(&path).unwrap(), list[..2]);
        let kept = dir.path().join("history.damaged.json");
        assert_eq!(fs::read(&kept).unwrap(), json);
        forget_copy(&path);
        assert!(!kept.exists());
    }

    #[test]
    fn a_list_that_did_not_get_its_place_is_the_newest() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.json");
        save(&path, &[line("old")]).unwrap();
        let new = serde_json::to_vec(&[line("new")]).unwrap();
        fs::write(newest(&path), &new).unwrap();
        assert_eq!(load(&path).unwrap(), [line("new")]);
        // Cut short: the app was ended while it was being written.
        fs::write(newest(&path), &new[..30]).unwrap();
        assert_eq!(load(&path).unwrap(), [line("old")]);
    }
}
