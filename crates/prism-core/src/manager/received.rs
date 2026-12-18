//! Files that came from another device (Prism Send) join the list as finished downloads: they
//! can be opened, shown in their folder, converted and sent on, but there is nothing to download
//! again.

use super::Core;
use crate::categories;
use crate::model::{DownloadItem, ItemKind, MediaInfo, Status, now_ms};
use anyhow::{Result, bail};
use std::path::Path;

/// What the list shows as the file's source.
pub const RECEIVED_SITE: &str = "Prism Send";

impl Core {
    /// Adds a received file as a finished item; `from` is the sending device's name.
    pub fn add_received_file(&self, path: &Path, from: &str) -> Result<DownloadItem> {
        let meta = std::fs::metadata(path)?;
        if !meta.is_file() {
            bail!("not a file");
        }
        let Some(file_name) = path.file_name().map(|n| n.to_string_lossy().to_string()) else {
            bail!("no file name");
        };
        let save_dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
        let category = {
            let st = self.0.state.lock();
            categories::classify(&st.categories, &file_name)
        };
        let now = now_ms();
        let item = DownloadItem {
            id: uuid::Uuid::new_v4().simple().to_string(),
            kind: ItemKind::Received,
            url: String::new(),
            file_name,
            save_dir,
            size: Some(meta.len()),
            downloaded: meta.len(),
            status: Status::Completed,
            category,
            added_at: now,
            last_try_at: Some(now),
            finished_at: Some(now),
            resumable: Some(false),
            connections: 1,
            position: self.next_position(None),
            media: Some(MediaInfo {
                title: Some(from.to_string()),
                site: Some(RECEIVED_SITE.into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        self.insert_items(vec![item.clone()])?;
        Ok(item)
    }
}

#[cfg(test)]
mod tests {
    use crate::manager::{Core, CoreOptions};

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_received_file_is_a_finished_item_that_never_restarts() {
        let dir = tempfile::tempdir().unwrap();
        let core = Core::start(CoreOptions {
            data_dir: dir.path().join("data"),
            ipc: false,
            clipboard: false,
        })
        .await
        .unwrap();
        let file = dir.path().join("Prism Send").join("photo.jpg");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, b"jpeg").unwrap();
        let item = core.add_received_file(&file, "Blue Beam").unwrap();
        assert_eq!(item.status, crate::model::Status::Completed);
        assert_eq!(item.size, Some(4));
        assert_eq!(item.category, "images");
        assert_eq!(
            item.media.as_ref().unwrap().title.as_deref(),
            Some("Blue Beam")
        );
        // Neither starting nor "Download again" touch it (or its file).
        core.start_items(std::slice::from_ref(&item.id));
        assert!(core.redownload(&item.id).is_err());
        let after = core.item(&item.id).unwrap();
        assert_eq!(after.status, crate::model::Status::Completed);
        assert!(file.exists());
        core.shutdown().await;
    }
}
