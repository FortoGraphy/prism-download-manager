//! A download that takes the place of another one: "Change quality", and a name somebody chose to
//! overwrite. What was there stays until the new file is whole.

use super::capture::VideoDecision;
use super::holds::{flag, set_flag, wifi_only};
use super::*;
use prism_engine::without_case;

/// The download in the list whose place this one takes, by its id.
const REPLACES: &str = "replaces";
/// The file of its name isn't this download's own until it is finished: it is to be overwritten.
const OVERWRITES: &str = "overwrites";

/// That file is its own finished one, which is downloaded again.
const AGAIN: &str = "again";

/// Keeps with a new download that it may write over a file.
pub(super) fn set_overwrites(request: &mut Option<serde_json::Value>) {
    set_flag(request, OVERWRITES, true);
}

/// Whether the file under the download's name may still be the one it is to replace.
pub(super) fn overwrites(item: &DownloadItem) -> bool {
    item.status != Status::Completed && flag(item, OVERWRITES)
}

/// Whether the file under the download's name isn't its own data but one that waits to be replaced:
/// for the phone's list of files.
pub fn to_be_replaced(item: &DownloadItem) -> bool {
    overwrites(item)
}

/// "Download again" of a finished file: it stays until the new one is whole. The server may not have
/// it any more, or nobody is online.
pub(super) fn keep_until_whole(item: &mut DownloadItem) {
    set_overwrites(&mut item.request);
    set_flag(&mut item.request, AGAIN, true);
}

/// Whether the finished file from before is still there, under the download's name.
pub(super) fn is_again(item: &DownloadItem) -> bool {
    overwrites(item) && flag(item, AGAIN)
}

/// Unfinished, it gets another name or folder: the file from before stays where it is, and one that
/// is called so there isn't to be replaced.
pub(super) fn goes_elsewhere(item: &mut DownloadItem) {
    if is_again(item) {
        has_its_file(item);
    }
}

/// The file under its name is its own from now on.
pub(super) fn has_its_file(item: &mut DownloadItem) {
    if let Some(r) = item.request.as_mut().and_then(|r| r.as_object_mut()) {
        r.remove(OVERWRITES);
        r.remove(AGAIN);
    }
}

fn is_audio(item: &DownloadItem) -> bool {
    let request = item.request.as_ref();
    let choice = request.and_then(|r| r.get("choice"));
    choice.is_some_and(jobs::choice_is_audio)
}

impl Core {
    /// "Change quality": the video of `d` takes the place of the video `old`, with its name, its
    /// folder and its queue. What `old` has of an unfinished file goes at once. A finished one
    /// stays, in the list and on the disk, until the new one is whole: it is still there when
    /// that fails or is taken back. An error changes nothing.
    pub async fn replace_video(
        &self,
        old: &str,
        mut d: VideoDecision,
    ) -> Result<Vec<DownloadItem>> {
        let video = || {
            let item = self.item(old)?;
            (item.kind == ItemKind::Video && !item.trashed).then_some(item)
        };
        let Some(was) = video().filter(|_| d.entries.is_empty()) else {
            // Deleted meanwhile: the new one is what was asked for.
            return self.confirm_video(d);
        };
        let settings = self.settings();
        // A song among videos would be hard to find again.
        if d.save_dir.is_none() && is_audio(&was) == jobs::choice_is_audio(&d.choice) {
            d.save_dir = Some(was.save_dir.clone());
        }
        let titled = was.media.as_ref().is_some_and(|m| m.title.is_some());
        // "… 1080p" would be wrong about the new one.
        let of_the_title = prism_video::template::template_fields(&settings.video.file_template)
            .iter()
            .all(|f| matches!(*f, "title" | "fulltitle" | "id" | "ext"));
        if d.file_name.is_none() && titled && of_the_title {
            d.file_name = Path::new(&was.file_name)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned());
        }
        d.context = d.context.or_else(|| {
            let context = was.request.as_ref()?.get("context")?;
            (!context.is_null()).then(|| context.clone())
        });
        // What was said about mobile data was said about this video, whatever its quality.
        d.over_mobile |= d.wifi_only != Some(true) && self.metered_chosen_here(&was);
        d.wifi_only = d.wifi_only.or(wifi_only(&was).then_some(true));
        // Only the old video itself may be written over, never another file of that name.
        let ext = jobs::video_ext(&d.choice, &d.options, &settings);
        let name = d.file_name.as_deref();
        let name = name.and_then(|f| capture::typed_video_name(f, &ext));
        let same = was.status == Status::Completed
            && d.save_dir.as_ref() == Some(&was.save_dir)
            && name.as_ref() == Some(&was.file_name);
        d.conflict = Some(if same {
            crate::settings::ConflictAction::Overwrite
        } else {
            crate::settings::ConflictAction::Rename
        });
        d.replaces = Some(was.id.clone());
        let in_a_queue = matches!(d.mode, capture::StartMode::Queue(_));
        let added = self.confirm_video(d)?;

        let own_category = {
            let st = self.0.state.lock();
            let usual = if is_audio(&was) { "music" } else { "video" };
            was.category != usual && st.categories.iter().any(|c| c.id == was.category)
        };
        let unfinished = video().is_some_and(|i| i.status != Status::Completed);
        for new in &added {
            self.with_item(&new.id, |i| {
                if own_category {
                    i.category = was.category.clone();
                }
                if !in_a_queue && was.queue_id.is_some() {
                    i.queue_id = was.queue_id.clone();
                    i.position = was.position;
                }
                if unfinished {
                    // In the list too it is where the other one was.
                    i.added_at = was.added_at;
                    i.pinned = was.pinned;
                }
            });
        }
        if unfinished {
            self.delete_items(&[was.id], true, true).await?;
        }
        Ok(added
            .into_iter()
            .map(|i| self.item(&i.id).unwrap_or(i))
            .collect())
    }

    /// The files that the unfinished videos of the list are going to be. `except`: without this
    /// one.
    pub(super) fn coming_videos(&self, except: Option<&str>) -> HashSet<PathBuf> {
        let st = self.0.state.lock();
        (st.items.values())
            .filter(|i| i.kind == ItemKind::Video && i.status != Status::Completed)
            .filter(|i| except != Some(&i.id) && !i.file_name.is_empty())
            .map(|i| without_case(&i.path()))
            .collect()
    }

    /// `name`, numbered when there is a file of that name in `dir`, or when another video is going
    /// to have it: both would be written to one place. `coming`: [`Self::coming_videos`].
    pub(super) fn free_video_name(
        &self,
        dir: &Path,
        name: &str,
        coming: &HashSet<PathBuf>,
    ) -> String {
        (0..10_000)
            .map(|n| match n {
                0 => name.to_string(),
                n => prism_engine::filename::numbered_name(name, n),
            })
            .find(|name| {
                let path = dir.join(name);
                !coming.contains(&without_case(&path)) && path.symlink_metadata().is_err()
            })
            .unwrap_or_else(|| name.to_string())
    }

    /// `id` is finished: what it replaces goes now, except for a file that has the new one's
    /// name, which is the new one.
    pub(super) async fn takes_its_place(&self, id: &str) {
        let mut old = None;
        self.with_item(id, |i| {
            let request = i.request.as_mut().and_then(|r| r.as_object_mut());
            old = request.and_then(|r| r.remove(REPLACES));
        });
        let old = old.and_then(|o| o.as_str().map(String::from));
        let Some(old) = old.and_then(|o| self.item(&o)) else {
            return;
        };
        if old.kind == ItemKind::Video
            && !old.trashed
            && old.id != id
            && let Err(e) = self.delete_items(&[old.id], true, true).await
        {
            tracing::warn!(id, "the replaced video stays: {e:#}");
        }
    }
}

/// Which download of the list the new one with this request replaces.
pub(super) fn replaces(request: &Option<serde_json::Value>) -> Option<&str> {
    request.as_ref()?.get(REPLACES)?.as_str()
}

/// What yt-dlp's file is called while the one it is to replace is still there.
const BESIDE: &str = ".new";

/// The options for yt-dlp when the file it is to replace is still there: another name.
pub(super) fn beside_the_old(
    item: &DownloadItem,
    opts: &prism_video::OutputOptions,
) -> Option<prism_video::OutputOptions> {
    (overwrites(item) && item.path().exists()).then(|| {
        let mut opts = opts.clone();
        let stem = Path::new(&item.file_name).file_stem().unwrap_or_default();
        let stem = stem.to_string_lossy().replace('%', "%%");
        opts.file_template = format!("{stem}{BESIDE}.%(ext)s");
        opts
    })
}

/// The video `made` and its subtitles get their name when they had to be made under another one.
pub(super) fn into_its_place(item: &DownloadItem, made: PathBuf) -> std::io::Result<PathBuf> {
    let stem = Path::new(&item.file_name).file_stem().unwrap_or_default();
    let stem = stem.to_string_lossy();
    let beside = format!("{stem}{BESIDE}.");
    let name = made.file_name().unwrap_or_default().to_string_lossy();
    if !overwrites(item) || !name.starts_with(&beside) {
        return Ok(made);
    }
    let dir = made.parent().unwrap_or(Path::new(""));
    let named = |name: &str| dir.join(format!("{stem}.{}", &name[beside.len()..]));
    let to = named(&name);
    for f in std::fs::read_dir(dir)?.flatten() {
        let side = f.file_name().to_string_lossy().into_owned();
        if side.starts_with(&beside)
            && f.path() != made
            && let Err(e) = std::fs::rename(f.path(), named(&side))
        {
            tracing::warn!("{side} keeps its name: {e}");
        }
    }
    std::fs::rename(&made, &to)?;
    Ok(to)
}

/// Keeps with a new download which one it replaces.
pub(super) fn set_replaces(request: &mut Option<serde_json::Value>, old: Option<String>) {
    if let (Some(old), Some(r)) = (old, request.as_mut().and_then(|r| r.as_object_mut())) {
        r.insert(REPLACES.into(), old.into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// yt-dlp makes its video next to the one that is to be replaced, and it takes the place
    /// with its subtitles. Without one that is to be replaced nothing changes.
    #[test]
    fn yt_dlps_video_takes_the_place() {
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str| dir.path().join(name);
        let mut item = DownloadItem {
            kind: ItemKind::Video,
            file_name: "50% off.mp4".into(),
            save_dir: dir.path().to_path_buf(),
            request: Some(serde_json::json!({})),
            ..Default::default()
        };
        let opts = prism_video::OutputOptions::default();
        std::fs::write(item.path(), b"old").unwrap();
        assert!(beside_the_old(&item, &opts).is_none(), "its own file");
        set_overwrites(&mut item.request);
        let beside = beside_the_old(&item, &opts).unwrap();
        assert_eq!(beside.file_template, "50%% off.new.%(ext)s");

        std::fs::write(file("50% off.new.mp4"), b"new").unwrap();
        std::fs::write(file("50% off.new.cs.srt"), b"cs").unwrap();
        let made = into_its_place(&item, file("50% off.new.mp4")).unwrap();
        assert_eq!(made, item.path());
        assert_eq!(std::fs::read(&made).unwrap(), b"new");
        assert_eq!(std::fs::read(file("50% off.cs.srt")).unwrap(), b"cs");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);

        has_its_file(&mut item);
        assert!(!overwrites(&item));
        assert_eq!(into_its_place(&item, made.clone()).unwrap(), made);
    }
}
