//! Where a file belongs whose name only the server knows: a short link, or one with a number
//! instead of a name. It is added to "Other"; finished, it goes to the folder of what it is.

use super::{Core, ItemPatch};
use crate::categories::{self, OTHER};
use crate::model::{DownloadItem, ItemKind};
use std::path::PathBuf;

/// In a download's request: nobody has chosen its name, category or folder.
const KEY: &str = "sortsWhenNamed";

/// Marks a new download when its link doesn't tell what it is.
pub(super) fn wait_for_the_name(item: &mut DownloadItem) {
    if item.category != OTHER || !matches!(item.kind, ItemKind::Http | ItemKind::Ftp) {
        return;
    }
    if let Some(obj) = item.request.as_mut().and_then(|r| r.as_object_mut()) {
        obj.insert(KEY.into(), serde_json::json!(true));
    }
}

fn waits(item: &DownloadItem) -> bool {
    let request = item.request.as_ref();
    request.is_some_and(|r| r.get(KEY).is_some_and(|v| v == true))
}

/// The user has said where it belongs.
pub(super) fn chosen(item: &mut DownloadItem, patch: &ItemPatch) {
    if (patch.category.is_some() || patch.save_dir.is_some())
        && let Some(obj) = item.request.as_mut().and_then(|r| r.as_object_mut())
    {
        obj.remove(KEY);
    }
}

impl Core {
    /// Puts a finished file into the folder of its category. Returns where it is then: when it
    /// can't be moved it stays, and only the category is right.
    pub(super) async fn sort_named(&self, id: &str, path: PathBuf) -> PathBuf {
        let Some(item) = self.item(id).filter(|i| waits(i) && !i.trashed) else {
            return path;
        };
        let settings = self.settings();
        let was = self.resolve_save_dir(&settings, OTHER);
        let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            return path;
        };
        let category = categories::classify(&self.0.state.lock().categories, &name);
        if item.category != OTHER || category == OTHER || item.save_dir != was {
            return path;
        }
        let dir = self.resolve_save_dir(&settings, &category);
        self.with_item(id, |i| i.category = category);
        if dir == was || path.parent() != Some(was.as_path()) {
            return path;
        }
        // The folder can be on another disk, and then the file is copied.
        let (core, from) = (self.clone(), path.clone());
        let moved = tokio::task::spawn_blocking(move || {
            std::fs::create_dir_all(&dir)?;
            let name = core.move_finished(&from, &dir, name, false)?;
            anyhow::Ok(dir.join(name))
        });
        match moved.await {
            Ok(Ok(to)) => to,
            Ok(Err(e)) => {
                tracing::warn!("sort {id}: {e:#}");
                path
            }
            Err(e) => {
                tracing::warn!("sort {id}: {e}");
                path
            }
        }
    }
}
