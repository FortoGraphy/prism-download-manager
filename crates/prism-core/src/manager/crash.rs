//! What the app leaves behind when it is killed at any moment (Android does that without a word)
//! or the power goes out, put right at the next start.
//!
//! The engine never claims bytes that aren't on the disk, and a download's row is written after
//! its data. What remains are the steps between a file and its row: a part file made just before
//! the first resume state was saved, and a finished file moved into its place just before its
//! download was marked completed.

use super::*;
use prism_engine::{ResumeKind, ResumeState};

/// A download that was finished when the app died: its id, its file and the file's size.
pub(super) type Finished = (String, PathBuf, u64);

fn resume_state(item: &DownloadItem) -> Option<ResumeState> {
    if !matches!(item.kind, ItemKind::Http | ItemKind::Ftp) {
        return None;
    }
    let state: ResumeState = serde_json::from_value(item.resume.clone()?).ok()?;
    (state.kind != ResumeKind::Media).then_some(state)
}

/// The finished file of a download that was still running for its row. Downloading it again
/// would leave a second copy next to it.
pub(super) fn finished_file(item: &DownloadItem) -> Option<Finished> {
    if item.trashed {
        return None;
    }
    let file_of = |path: &Path, size: u64| {
        let there = std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() == size);
        there.then(|| (item.id.clone(), path.to_path_buf(), size))
    };
    // Already reported by its job, and only being checked (`handle_outcome`).
    if item.status == Status::Processing && item.resume.is_none() {
        let size = item.size.filter(|s| *s == item.downloaded)?;
        return match item.kind {
            ItemKind::Torrent => seeding::files_present(item).then(|| {
                let path = item.path();
                (item.id.clone(), path, size)
            }),
            _ => file_of(&item.path(), size),
        };
    }
    let state = resume_state(item)?;
    // A file it replaces may well be as long as the new one, and an encoded one is decoded into
    // its place: those are downloaded again rather than guessed.
    let conflict = item
        .request
        .as_ref()
        .and_then(|r| r.pointer("/destination/conflict"))
        .and_then(|c| c.as_str());
    if state.content_encoding.is_some() || conflict == Some("overwrite") || replace::is_again(item)
    {
        return None;
    }
    let done = file_of(&state.final_path, state.total_size?)?;
    if !state.part_path.exists() {
        return Some(done);
    }
    // Moved as a second name for the file, whose first one wasn't removed yet.
    prism_engine::same_file(&state.part_path, &state.final_path).then(|| {
        let _ = std::fs::remove_file(&state.part_path);
        done
    })
}

/// The row's progress is written more often than the resume state it can go on from.
pub(super) fn claim_only_what_is_saved(item: &mut DownloadItem) {
    if matches!(item.kind, ItemKind::Http | ItemKind::Ftp) {
        let saved = resume_state(item).map_or(0, |s| s.downloaded());
        item.downloaded = item.downloaded.min(saved);
    }
}

impl Core {
    /// Part files of downloads killed before their first resume state was saved: nothing can go
    /// on from them, and the download would get the name "file (1)" next to its own leftover.
    pub(super) fn remove_unclaimed_parts(&self, interrupted: &[(String, bool)]) {
        for (id, queued) in interrupted {
            let Some(item) = self.item(id).filter(|i| i.resume.is_none() && !queued) else {
                continue;
            };
            if matches!(
                item.kind,
                ItemKind::Http | ItemKind::Ftp | ItemKind::Hls | ItemKind::Dash
            ) {
                self.remove_again(remove_partial_files(&item, &self.files_of_others(&item)));
            }
        }
    }

    /// Completes the downloads [`finished_file`] found, as their jobs would have.
    pub(super) fn report_finished(&self, finished: &[Finished]) {
        for (id, path, size) in finished {
            tracing::info!(id, "was finished when the app ended");
            // What Prism had of a file another downloader brought (`adopt.rs`).
            if let Some(item) = self.item(id) {
                self.remove_again(remove_partial_files(&item, &self.files_of_others(&item)));
            }
            let _ = self.0.outcomes.send(JobOutcome {
                id: id.clone(),
                serial: 0,
                result: jobs::JobResult::Completed {
                    path: path.clone(),
                    size: *size,
                },
            });
        }
    }

    /// A download's file was just made: its row says where, and claims nothing of it yet. The
    /// first checkpoint does, but it has to wait for the disk, and a small file can be finished
    /// (and the app killed) before that.
    pub(super) fn note_file(&self, id: &str, handle: &prism_engine::DownloadHandle) {
        if self.item(id).is_none_or(|i| i.resume.is_some()) {
            return;
        }
        let state = handle.resume_state();
        let Some(mut state) = state.filter(|s| s.kind != ResumeKind::Media) else {
            return;
        };
        for s in &mut state.segments {
            s.pos = s.start;
        }
        let Ok(resume) = serde_json::to_value(state) else {
            return;
        };
        self.with_item(id, |i| {
            // Its end is told only after the job counts as finished.
            if i.resume.is_none() && !handle.is_finished() {
                i.resume = Some(resume);
            }
        });
    }

    /// Forgets the resume state of a download that starts over, for good: its new part file gets
    /// the old one's name and length, and after a crash the old state would claim bytes that
    /// were never written to it.
    pub(super) fn forget_resume(&self, id: &str) {
        self.with_item(id, |i| i.resume = None);
        self.0.db.checkpoint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use prism_engine::SegmentState;

    /// A download of 100 bytes that has 60 of them, saved in `dir`.
    fn running(dir: &Path) -> (DownloadItem, ResumeState) {
        let state = ResumeState {
            version: prism_engine::RESUME_STATE_VERSION,
            kind: ResumeKind::Http,
            url: "https://site.example/a.bin".parse().unwrap(),
            final_url: None,
            part_path: dir.join("a.bin.prismpart"),
            final_path: dir.join("a.bin"),
            total_size: Some(100),
            etag: None,
            last_modified: None,
            content_encoding: None,
            resumable: true,
            segments: vec![SegmentState {
                start: 0,
                pos: 60,
                end: 100,
            }],
            media: None,
        };
        let item = DownloadItem {
            id: "a".into(),
            file_name: "a.bin".into(),
            save_dir: dir.to_path_buf(),
            status: Status::Downloading,
            size: Some(100),
            downloaded: 90,
            request: Some(serde_json::json!({})),
            resume: Some(serde_json::to_value(&state).unwrap()),
            ..Default::default()
        };
        (item, state)
    }

    #[test]
    fn a_file_in_its_place_is_a_finished_download() {
        let dir = tempfile::tempdir().unwrap();
        let (item, state) = running(dir.path());
        let done = Some(("a".to_string(), state.final_path.clone(), 100));
        assert_eq!(finished_file(&item), None, "nothing there");
        std::fs::write(&state.final_path, vec![1; 99]).unwrap();
        assert_eq!(finished_file(&item), None, "another file");
        std::fs::write(&state.final_path, vec![1; 100]).unwrap();
        assert_eq!(finished_file(&item), done);

        // Someone else's file of the same length: the download's own is still being written.
        std::fs::write(&state.part_path, vec![2; 100]).unwrap();
        assert_eq!(finished_file(&item), None);
        assert!(state.part_path.exists());
        // The same file under both names: the last step of moving it was missing.
        std::fs::remove_file(&state.part_path).unwrap();
        std::fs::hard_link(&state.final_path, &state.part_path).unwrap();
        assert_eq!(finished_file(&item), done);
        assert!(!state.part_path.exists());

        let with = |change: &dyn Fn(&mut DownloadItem)| {
            let mut i = item.clone();
            change(&mut i);
            finished_file(&i)
        };
        assert_eq!(with(&|i| i.trashed = true), None);
        // It may be the file it was going to replace.
        let overwrite = serde_json::json!({"destination": {"conflict": "overwrite"}});
        assert_eq!(with(&|i| i.request = Some(overwrite.clone())), None);
        // Finished, and only looked at by the antivirus.
        let checked = |i: &mut DownloadItem| {
            (i.status, i.resume, i.downloaded) = (Status::Processing, None, 100);
        };
        assert_eq!(with(&checked), done);
        std::fs::remove_file(&state.final_path).unwrap();
        assert_eq!(with(&checked), None);
    }

    #[test]
    fn progress_is_what_can_be_continued() {
        let dir = tempfile::tempdir().unwrap();
        let (mut item, _) = running(dir.path());
        claim_only_what_is_saved(&mut item);
        assert_eq!(item.downloaded, 60);
        item.resume = None;
        claim_only_what_is_saved(&mut item);
        assert_eq!(item.downloaded, 0);
        // A torrent and a video count for themselves.
        (item.kind, item.downloaded) = (ItemKind::Torrent, 70);
        claim_only_what_is_saved(&mut item);
        assert_eq!(item.downloaded, 70);
    }
}
