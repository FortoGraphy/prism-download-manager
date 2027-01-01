//! Moving what the user picks in his files: downloads of the list go with their row, everything
//! else just goes.

use super::*;
use prism_engine::same_place;

/// What became of the files [`Core::move_files`] was asked to move.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MovedFiles {
    /// From where, and where each is now.
    pub moved: Vec<(PathBuf, PathBuf)>,
    /// What stayed where it was, and why (an English sentence).
    pub kept: Vec<(PathBuf, String)>,
}

impl Core {
    /// Moves files and folders into `dir`, also those no download of the list has. A taken name
    /// gets a number, nothing is replaced, and one that can't be moved doesn't stop the others.
    /// Blocks.
    pub fn move_files(&self, paths: &[PathBuf], dir: &Path) -> MovedFiles {
        let mut done = MovedFiles::default();
        let used = self.files_in_use();
        for path in paths {
            match self.move_one(path, dir, &used) {
                Ok(to) => done.moved.push((path.clone(), to)),
                Err(e) => {
                    tracing::warn!("{} stays where it is: {e:#}", path.display());
                    done.kept.push((path.clone(), e.to_string()));
                }
            }
        }
        done
    }

    fn move_one(&self, path: &Path, dir: &Path, used: &remove::FilesOfOthers) -> Result<PathBuf> {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
        let (Some(name), Ok(there)) = (name, path.symlink_metadata()) else {
            return Err(anyhow!("The file is gone."));
        };
        if path.parent().is_some_and(|p| same_place(p, dir)) {
            return Ok(path.to_path_buf());
        }
        if there.is_dir() && dir.ancestors().any(|a| same_place(a, path)) {
            return Err(anyhow!("A folder can't be moved into itself."));
        }
        if let Some(item) = self.finished_at_path(path) {
            let patch = ItemPatch {
                save_dir: Some(dir.to_path_buf()),
                ..Default::default()
            };
            return Ok(self.update_item(&item.id, patch)?.path());
        }
        if used.has(path) || (there.is_dir() && self.has_downloads_in(path)) {
            return Err(anyhow!("A download in the list is using it."));
        }
        std::fs::create_dir_all(dir).map_err(|e| {
            let message = e.to_string();
            anyhow!(
                "{}",
                prism_engine::EngineError::Io { message }.user_message()
            )
        })?;
        Ok(dir.join(self.move_finished(path, dir, name, false)?))
    }

    /// The finished download whose file or folder this is.
    fn finished_at_path(&self, path: &Path) -> Option<DownloadItem> {
        let folded = without_case(path);
        let st = self.0.state.lock();
        let mut near = st.items.values().filter(|i| {
            i.status == Status::Completed
                && !i.trashed
                && !i.file_name.is_empty()
                && !jobs::torrent_flat(i)
                && without_case(&i.path()) == folded
        });
        near.find(|i| same_place(&i.path(), path)).cloned()
    }

    /// Whether downloads of the list save somewhere in this folder.
    fn has_downloads_in(&self, folder: &Path) -> bool {
        let folded = without_case(folder);
        let st = self.0.state.lock();
        st.items
            .values()
            .any(|i| without_case(&i.save_dir).starts_with(&folded))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn core_with(dir: &Path, items: Vec<DownloadItem>) -> Core {
        let core = Core::start(CoreOptions {
            data_dir: dir.join("data"),
            ipc: false,
            clipboard: false,
        })
        .await
        .unwrap();
        let mut st = core.0.state.lock();
        for i in items {
            st.items.insert(i.id.clone(), i);
        }
        drop(st);
        core
    }

    fn finished(id: &str, dir: &Path, name: &str) -> DownloadItem {
        DownloadItem {
            id: id.into(),
            file_name: name.into(),
            save_dir: dir.to_path_buf(),
            status: Status::Completed,
            finished_at: Some(1),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn files_move_with_their_rows_and_without() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("from"), dir.path().join("to"));
        for d in [&from, &to, &from.join("trip"), &from.join("downloads")] {
            std::fs::create_dir_all(d).unwrap();
        }
        let write = |p: PathBuf, text: &str| std::fs::write(p, text).unwrap();
        write(from.join("listed.txt"), "listed");
        write(from.join("loose.txt"), "loose");
        write(to.join("loose.txt"), "mine");
        write(from.join("trip").join("a.jpg"), "a");
        write(from.join("downloads").join("b.txt"), "b");
        write(from.join("half.bin.prismpart"), "half");
        let mut half = finished("half", &from, "half.bin");
        half.status = Status::Paused;
        half.resume = Some(serde_json::json!({ "part_path": from.join("half.bin.prismpart") }));
        let items = vec![
            finished("listed", &from, "listed.txt"),
            finished("b", &from.join("downloads"), "b.txt"),
            half,
        ];
        let core = core_with(dir.path(), items).await;

        let names = [
            "listed.txt",
            "loose.txt",
            "trip",
            "downloads",
            "half.bin.prismpart",
            "gone.txt",
        ];
        let paths: Vec<PathBuf> = names.iter().map(|n| from.join(n)).collect();
        let done = core.move_files(&paths, &to);
        let moved: Vec<_> = done.moved.iter().map(|(_, to)| to.clone()).collect();
        assert_eq!(
            moved,
            ["listed.txt", "loose (1).txt", "trip"].map(|n| to.join(n)),
            "{done:?}"
        );
        assert_eq!(core.item("listed").unwrap().save_dir, to);
        assert_eq!(std::fs::read(to.join("loose.txt")).unwrap(), b"mine");
        assert_eq!(std::fs::read(to.join("loose (1).txt")).unwrap(), b"loose");
        assert_eq!(std::fs::read(to.join("trip").join("a.jpg")).unwrap(), b"a");
        // What downloads still work with stays, and so does what isn't there.
        let kept: Vec<_> = done.kept.iter().map(|(p, _)| p.clone()).collect();
        assert_eq!(kept, paths[3..]);
        assert_eq!(done.kept[2].1, "The file is gone.");
        assert!(from.join("half.bin.prismpart").exists());
        assert!(core.item("b").unwrap().path().exists());

        // Into itself, and to where it is already.
        let trip = to.join("trip");
        let done = core.move_files(std::slice::from_ref(&trip), &trip.join("deeper"));
        assert_eq!(done.kept.len(), 1, "{done:?}");
        let done = core.move_files(std::slice::from_ref(&trip), &to);
        assert_eq!(done.moved, [(trip.clone(), trip)]);
        // Into a folder that isn't there yet.
        let new = dir.path().join("new").join("one");
        let done = core.move_files(&[to.join("loose.txt")], &new);
        assert_eq!(done.moved.len(), 1, "{done:?}");
        assert_eq!(std::fs::read(new.join("loose.txt")).unwrap(), b"mine");
    }
}
