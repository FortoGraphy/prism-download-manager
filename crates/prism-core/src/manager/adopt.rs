//! Files the system's own downloader fetched whole while Prism didn't run (on iOS, started from
//! the Share sheet): they join the list as downloads that just finished.

use super::*;

/// `item` with its finished file at `path`: only what follows a finished download is left.
fn placed_at(item: &mut DownloadItem, path: &Path, size: u64) {
    handoff::clear(item);
    if let Some(name) = path.file_name() {
        item.file_name = name.to_string_lossy().into_owned();
    }
    if let Some(dir) = path.parent() {
        item.save_dir = dir.to_path_buf();
    }
    item.status = Status::Processing;
    (item.size, item.downloaded) = (Some(size), size);
    (item.resume, item.error) = (None, None);
}

impl Core {
    /// Adds `new` as if Prism had downloaded it, with `file` as its data. The file moves to
    /// where the download would have been saved, under a number when the name is taken, and what
    /// follows a finished download follows this one: the checksum before it, the antivirus,
    /// extracting, sounds and [`CoreEvent::Completed`] after it. A download of the same address
    /// that isn't finished yet is completed with it instead of adding a second one. On an error
    /// the list and the file stay as they were.
    pub async fn adopt_file(&self, new: NewItem, file: &Path) -> Result<DownloadItem> {
        // Two at once for one address would both add it.
        let _one = self.0.handoff.lock().await;
        // Before a running download stops for it.
        if !tokio::fs::metadata(file).await.is_ok_and(|m| m.is_file()) {
            return Err(anyhow!("{} is missing", file.display()));
        }
        let settings = self.settings();
        let waiting = self.unfinished(new.url.trim());
        let (item, added) = match waiting {
            Some(item) => (item, false),
            None => (self.item_for(new, file, &settings), true),
        };
        let mut req = jobs::build_request(&item, &settings)?;
        if !item.file_name.is_empty() {
            req.destination.file_name = Some(item.file_name.clone());
        }
        if !added {
            self.stop_for_good(&item.id).await?;
        }
        let now = self.item(&item.id).filter(|_| !added);
        if let Some(done) = now.as_ref().filter(|i| i.status == Status::Completed) {
            // Prism finished it itself just now.
            let _ = tokio::fs::remove_file(file).await;
            return Ok(done.clone());
        }
        let state = now.as_ref().and_then(handoff::resume_of);
        let again = now.as_ref().filter(|i| replace::is_again(i));
        let before = again.map(DownloadItem::path);
        let (core, from) = (self.clone(), file.to_path_buf());
        let row = now.unwrap_or_else(|| item.clone());
        let placed = tokio::task::spawn_blocking(move || {
            // Its row first: killed after the file has moved, the next start finds a finished
            // download (`crash.rs`) instead of a file nobody knows, and doesn't fetch it again.
            let mut placing = |to: &Path, size: u64| core.note_placed(&row, to, size);
            let engine = &core.0.engine;
            engine.adopt(&req, state.as_ref(), &from, &mut placing)
        });
        let placed = match placed.await {
            Ok(placed) => placed.map_err(|e| anyhow!("{}", e.user_message())),
            Err(e) => Err(e.into()),
        };
        let (path, size) = match placed {
            Ok(placed) => placed,
            Err(e) => {
                self.restore_row(&item.id);
                if !added && item.status.is_active() {
                    self.start_items(std::slice::from_ref(&item.id));
                } else if !added && item.status == Status::Queued {
                    self.with_item(&item.id, |i| i.status = Status::Queued);
                }
                return Err(e);
            }
        };
        // Downloaded again: the file from before has waited for this one, which takes its place.
        let path = match before.filter(|b| *b != path) {
            Some(before) if tokio::fs::rename(&path, &before).await.is_ok() => before,
            _ => path,
        };
        if added {
            let (mut item, id) = (item.clone(), item.id.clone());
            placed_at(&mut item, &path, size);
            item.last_try_at = Some(now_ms());
            if let Err(e) = self.insert_items(vec![item]) {
                let _ = tokio::fs::rename(&path, file).await;
                self.restore_row(&id);
                return Err(e);
            }
        } else {
            // What Prism had of it itself.
            if let Some(item) = self.item(&item.id) {
                self.remove_again(remove_partial_files(&item, &self.files_of_others(&item)));
            }
            self.with_item(&item.id, |i| placed_at(i, &path, size));
        }
        self.finish_item(&item.id, path, size).await;
        // The system forgets its download as soon as the app has taken it.
        self.0.db.checkpoint();
        self.item(&item.id)
            .ok_or_else(|| anyhow!("the download was deleted"))
    }

    /// Writes the row of `item` with its file at `path`, for a kill in the middle of
    /// [`Self::adopt_file`]. The list doesn't have it yet.
    fn note_placed(&self, item: &DownloadItem, path: &Path, size: u64) {
        let _order = self.0.saving.lock();
        let mut row = item.clone();
        placed_at(&mut row, path, size);
        if let Err(e) = self.0.db.upsert_download(&row) {
            tracing::warn!("persist {}: {e}", row.id);
        }
        self.0.db.checkpoint();
    }

    /// The row as the list has it, or none: the file wasn't placed after all.
    fn restore_row(&self, id: &str) {
        let _order = self.0.saving.lock();
        let written = match self.item(id) {
            Some(item) => self.0.db.upsert_download(&item),
            None => self.0.db.delete_download(id),
        };
        if let Err(e) = written {
            self.save_later(id, &e);
        }
    }

    /// The newest download of this address that still needs its file.
    fn unfinished(&self, url: &str) -> Option<DownloadItem> {
        let st = self.0.state.lock();
        st.items
            .values()
            .filter(|i| i.kind == ItemKind::Http && !i.trashed && i.status != Status::Completed)
            .filter(|i| i.url == url || i.final_url.as_deref() == Some(url))
            .max_by_key(|i| (i.added_at, i.position))
            .cloned()
    }

    fn item_for(&self, mut new: NewItem, file: &Path, settings: &Settings) -> DownloadItem {
        // A plain file, whatever its address looks like: "Download again" fetches it as one.
        new.kind = Some(ItemKind::Http);
        new.file_name = new.file_name.filter(|n| !n.trim().is_empty());
        let named = url::Url::parse(new.url.trim())
            .ok()
            .and_then(|u| u.path_segments()?.next_back().map(|s| !s.is_empty()))
            .unwrap_or(false);
        if new.file_name.is_none() && !named {
            new.file_name = file.file_name().map(|n| n.to_string_lossy().into_owned());
        }
        if let Some(dir) = new.save_dir.clone() {
            self.remember_dirs(&[dir]);
        }
        let mut item = self.build_item(new, settings, now_ms(), &mut None);
        item.position = self.next_position(None);
        item
    }

    /// Ends a running download's job, whose data another downloader brought.
    async fn stop_for_good(&self, id: &str) -> Result<()> {
        self.pause_items(&[id.to_string()]);
        if self.job_ended(id, handoff::STOP_WAIT).await {
            Ok(())
        } else {
            Err(anyhow!("the download didn't stop in time"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn core_at(data: &Path, dl: &Path) -> Core {
        let core = Core::start(CoreOptions {
            data_dir: data.to_path_buf(),
            ipc: false,
            clipboard: false,
        })
        .await
        .unwrap();
        core.update_settings(&serde_json::json!({
            "downloads": {"defaultDir": dl, "useCategoryFolders": false},
            "antivirus": {"enabled": false},
        }))
        .unwrap();
        core
    }

    /// The app killed just before and just after the file moved into its place: it is in the
    /// list once, and given again it isn't a second one.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn killed_while_a_file_is_taken_there_is_still_one() {
        for moved in [true, false] {
            let tmp = tempfile::tempdir().unwrap();
            let (data, dl) = (tmp.path().join("data"), tmp.path().join("dl"));
            let core = core_at(&data, &dl).await;
            let new = || NewItem {
                url: "https://site.example/a.zip".into(),
                ..Default::default()
            };
            let (file, target) = (tmp.path().join("piece.tmp"), dl.join("a.zip"));
            std::fs::create_dir_all(&dl).unwrap();
            std::fs::write(&file, b"whole").unwrap();
            let item = core.item_for(new(), &file, &core.settings());
            core.note_placed(&item, &target, 5);
            if moved {
                std::fs::rename(&file, &target).unwrap();
            }
            // What is on the disk now is what the next start finds.
            let killed = tmp.path().join("killed");
            std::fs::create_dir_all(&killed).unwrap();
            for e in std::fs::read_dir(&data).unwrap().flatten() {
                if e.file_type().unwrap().is_file() {
                    std::fs::copy(e.path(), killed.join(e.file_name())).unwrap();
                }
            }
            core.shutdown().await;
            let core = core_at(&killed, &dl).await;
            if !moved {
                core.adopt_file(new(), &file).await.unwrap();
            }
            let begun = Instant::now();
            let done = || core.item(&item.id).map(|i| i.status) == Some(Status::Completed);
            while !done() {
                assert!(begun.elapsed() < Duration::from_secs(20));
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            assert_eq!(core.item(&item.id).unwrap().path(), target);
            assert_eq!(std::fs::read(&target).unwrap(), b"whole");
            assert_eq!(core.bootstrap_items().len(), 1);
            assert_eq!(std::fs::read_dir(&dl).unwrap().count(), 1);
            core.shutdown().await;
        }
    }

    /// A file that can't be moved after all, here because another program has it open.
    #[cfg(windows)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_file_that_does_not_move_leaves_no_row() {
        use std::os::windows::fs::OpenOptionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let core = core_at(&tmp.path().join("data"), &tmp.path().join("dl")).await;
        let file = tmp.path().join("piece.tmp");
        std::fs::write(&file, b"whole").unwrap();
        let open = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&file)
            .unwrap();
        let new = || NewItem {
            url: "https://site.example/a.zip".into(),
            ..Default::default()
        };
        assert!(core.adopt_file(new(), &file).await.is_err());
        assert!(core.bootstrap_items().is_empty());
        assert!(core.0.db.downloads().unwrap().is_empty());
        drop(open);
        core.adopt_file(new(), &file).await.unwrap();
        assert_eq!(core.0.db.downloads().unwrap().len(), 1);
        core.shutdown().await;
    }
}
