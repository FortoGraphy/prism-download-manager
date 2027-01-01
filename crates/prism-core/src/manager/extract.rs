//! What happens to a finished download after it's done: its archive is extracted (#339, #345,
//! Settings › Downloads › Archives) and the file opens with its app ("Open when finished",
//! #391). Both are off unless turned on.
//!
//! Neither needs a new column: the download's state is kept next to its request, like the
//! quality picked for a stream (`variant`). `openWhenFinished` holds the choice made in the
//! Download File / Download Video window (none: the setting decides), `extractWhenFinished` the
//! same for extracting, `archive` what became of the extraction ([`ArchiveNote`]), which the
//! list shows.

use super::*;
use crate::archive::{self, ExtractError, Part};
use crate::settings;

/// Key of the request that holds [`ArchiveNote`].
const NOTE_KEY: &str = "archive";
/// Key of the request that holds the window's "Open when finished".
const OPEN_KEY: &str = "openWhenFinished";
/// Key of the request that holds whether this download's archive is extracted.
const EXTRACT_KEY: &str = "extractWhenFinished";

/// Extractions running at once; the rest wait their turn.
static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);

/// The archives being extracted (by their first part), and whether one of their parts finished
/// meanwhile (then the set is tried again if parts were missing).
static RUNNING: parking_lot::Mutex<Option<HashMap<PathBuf, bool>>> = parking_lot::const_mutex(None);

/// What became of a finished archive's extraction.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveNote {
    pub state: ArchiveState,
    /// The folder the files went into.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<PathBuf>,
    /// Why it failed or waits, as [`ExtractError::reason`] says it ("missingParts", "damaged"…).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The error, or the parts still missing (English, for a tooltip).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Entries left out (links, paths outside the folder).
    #[serde(default)]
    pub skipped: u64,
    /// The archive was deleted after extracting.
    #[serde(default)]
    pub deleted: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum ArchiveState {
    #[default]
    Extracting,
    Extracted,
    /// Encrypted, and no saved password fits.
    NeedsPassword,
    /// A split archive whose other parts aren't all there yet.
    Waiting,
    Failed,
}

/// The extraction note of a download, if it has one.
pub fn archive_note(item: &DownloadItem) -> Option<ArchiveNote> {
    item.request
        .as_ref()?
        .get(NOTE_KEY)
        .and_then(|v| serde_json::from_value(v.clone()).ok())
}

/// Whether the item's archive is being extracted right now.
pub(super) fn is_extracting(item: &DownloadItem) -> bool {
    archive_note(item).is_some_and(|n| n.state == ArchiveState::Extracting)
}

fn set_note(item: &mut DownloadItem, note: Option<&ArchiveNote>) {
    if item.request.is_none() && note.is_none() {
        return;
    }
    let req = item.request.get_or_insert_with(|| serde_json::json!({}));
    if let Some(obj) = req.as_object_mut() {
        match note {
            Some(n) => {
                obj.insert(NOTE_KEY.into(), serde_json::json!(n));
            }
            None => {
                obj.remove(NOTE_KEY);
            }
        }
    }
}

/// Forgets what an earlier extraction left (the download starts over).
pub(crate) fn clear_note(item: &mut DownloadItem) {
    if let Some(obj) = item.request.as_mut().and_then(|r| r.as_object_mut()) {
        obj.remove(NOTE_KEY);
    }
}

/// An extraction the app was closed in the middle of: it says so instead of "Extracting…"
/// forever. True when the item changed.
pub(crate) fn interrupted(item: &mut DownloadItem) -> bool {
    match archive_note(item) {
        Some(n) if n.state == ArchiveState::Extracting => {
            let note = ArchiveNote {
                state: ArchiveState::Failed,
                reason: Some("interrupted".into()),
                detail: Some("Prism was closed while extracting".into()),
                ..Default::default()
            };
            set_note(item, Some(&note));
            true
        }
        _ => false,
    }
}

/// The download window's "Open when finished" for this download (`None`: not chosen there).
pub fn open_choice(item: &DownloadItem) -> Option<bool> {
    item.request.as_ref()?.get(OPEN_KEY)?.as_bool()
}

/// Keeps the window's "Open when finished" with a new download's request.
pub(crate) fn set_open_choice(request: &mut Option<serde_json::Value>, choice: Option<bool>) {
    set_choice(request, OPEN_KEY, choice);
}

/// Whether this download's archive is extracted when it finishes (`None`: as Settings ›
/// Downloads › Archives says).
pub fn extract_choice(item: &DownloadItem) -> Option<bool> {
    item.request.as_ref()?.get(EXTRACT_KEY)?.as_bool()
}

/// Keeps the choice to extract with a new download's request.
pub(crate) fn set_extract_choice(request: &mut Option<serde_json::Value>, choice: Option<bool>) {
    set_choice(request, EXTRACT_KEY, choice);
}

fn set_choice(request: &mut Option<serde_json::Value>, key: &str, choice: Option<bool>) {
    let Some(choice) = choice else { return };
    let req = request.get_or_insert_with(|| serde_json::json!({}));
    if let Some(obj) = req.as_object_mut() {
        obj.insert(key.into(), serde_json::json!(choice));
    }
}

/// Whether a finished download opens by itself (#391): chosen in its window, or by the setting
/// for its type. Programs, scripts and files without a type never do.
pub fn opens_when_finished(item: &DownloadItem, settings: &settings::Settings) -> bool {
    if settings::never_opens(&item.file_name) {
        return false;
    }
    open_choice(item).unwrap_or_else(|| settings.downloads.opens_type(&item.file_name))
}

/// Whether "Extract" applies to a download (a finished archive, not a video).
pub fn is_extractable(item: &DownloadItem) -> bool {
    !matches!(item.kind, ItemKind::Video | ItemKind::Hls | ItemKind::Dash)
        && archive::is_archive_name(&item.file_name)
}

/// What "Extract" answers the window that asked.
#[derive(Debug, Clone, Serialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ExtractOutcome {
    /// The folder the files went into (when it worked).
    pub folder: Option<PathBuf>,
    /// Why not: "needsPassword", "missingParts", "damaged", "noSpace", "tooBig", "unsupported",
    /// "io" or "busy" (already being extracted).
    pub reason: Option<String>,
    pub detail: Option<String>,
    /// Entries left out (links, paths outside the folder).
    pub skipped: u64,
}

impl Core {
    /// A download just finished (and passed the antivirus scan): extract it when that's on, and
    /// open it when it should. An archive being extracted opens as its folder, once extracted.
    pub(super) fn after_completion(&self, item: &DownloadItem) {
        let settings = self.settings();
        let open = opens_when_finished(item, &settings);
        let path = item.path();
        let extract = extract_choice(item).unwrap_or(settings.archives.auto_extract);
        if extract && is_extractable(item) && path.is_file() {
            let core = self.clone();
            let id = item.id.clone();
            tokio::spawn(async move {
                let _ = core.extract_path(id, path, None, false, open).await;
            });
            return;
        }
        if open && path.is_file() {
            self.emit(CoreEvent::OpenFile {
                id: item.id.clone(),
                path,
            });
        }
    }

    /// "Extract" (the Download complete window, the list's menu, "Enter password…"): extracts a
    /// finished archive. `password` is tried instead of the saved ones; `remember` saves it when
    /// it fits.
    pub async fn extract_item(
        &self,
        id: &str,
        password: Option<String>,
        remember: bool,
    ) -> Result<ExtractOutcome> {
        let item = self.item(id).ok_or_else(|| anyhow!("unknown item"))?;
        if item.status != Status::Completed || !is_extractable(&item) {
            anyhow::bail!("not a finished archive");
        }
        let password = password.filter(|p| !p.is_empty());
        let result = self
            .extract_path(
                item.id.clone(),
                item.path(),
                password.clone(),
                remember,
                false,
            )
            .await;
        Ok(match result {
            Ok(done) => ExtractOutcome {
                folder: Some(done.folder),
                skipped: done.skipped,
                ..Default::default()
            },
            Err(None) => ExtractOutcome {
                reason: Some("busy".into()),
                ..Default::default()
            },
            Err(Some(e)) => ExtractOutcome {
                reason: Some(e.reason().into()),
                detail: Some(e.to_string()),
                ..Default::default()
            },
        })
    }

    /// "Extract" for an archive on disk that needn't be in the list. Its folder, or what stopped
    /// it; `Err(None)`: it is being extracted already.
    pub async fn extract_file(
        &self,
        path: PathBuf,
        password: Option<String>,
        remember: bool,
    ) -> std::result::Result<PathBuf, Option<ExtractError>> {
        let password = password.filter(|p| !p.is_empty());
        self.extract_path(String::new(), path, password, remember, false)
            .await
            .map(|done| done.folder)
    }

    /// The files in the archive at `path`, without unpacking it. A list that is encrypted itself
    /// is tried with `password`, else with the saved ones.
    pub async fn archive_contents(
        &self,
        path: PathBuf,
        password: Option<String>,
    ) -> std::result::Result<Vec<archive::Inside>, ExtractError> {
        let passwords = match password.filter(|p| !p.is_empty()) {
            Some(p) => vec![p],
            None => self.settings().archives.passwords,
        };
        tokio::task::spawn_blocking(move || archive::contents(&path, &passwords))
            .await
            .unwrap_or_else(|e| Err(ExtractError::Io(std::io::Error::other(e.to_string()))))
    }

    /// Extracts the archive at `path` (a part leads to its set) in the background, keeping the
    /// note of the download it belongs to up to date. `Err(None)`: it is being extracted already.
    async fn extract_path(
        &self,
        id: String,
        path: PathBuf,
        password: Option<String>,
        remember: bool,
        open_after: bool,
    ) -> std::result::Result<archive::Extracted, Option<ExtractError>> {
        let first = match archive::detect(&path).map(|d| d.part) {
            Some(Part::Later { first }) => first,
            _ => path.clone(),
        };
        // The note goes to the download of the first part, when it's in the list.
        let target = self.download_at(&first).unwrap_or(id);
        {
            let mut running = RUNNING.lock();
            let running = running.get_or_insert_with(HashMap::new);
            if let Some(again) = running.get_mut(&first) {
                *again = true;
                return Err(None);
            }
            running.insert(first.clone(), false);
        }
        self.note(&target, ArchiveState::Extracting, |_| {});
        let source = self.item(&target);
        // A seeding torrent still needs its files.
        let torrent = source.as_ref().is_some_and(|i| i.kind == ItemKind::Torrent);
        // The files keep the archive's Mark of the Web, as Windows' own extraction does (#348).
        let mark = source
            .filter(|_| self.settings().downloads.mark_of_the_web)
            .map(|i| (i.url, i.referer));
        let _slot = SLOTS.acquire().await;
        let result = loop {
            let passwords = match &password {
                Some(p) => vec![p.clone()],
                None => self.settings().archives.passwords,
            };
            let (at, mark) = (first.clone(), mark.clone());
            let result = tokio::task::spawn_blocking(move || {
                let done = archive::extract(&at, &passwords)?;
                if let Some((url, referer)) = mark {
                    prism_engine::zone::mark_all(&done.folder, &url, referer.as_deref());
                }
                Ok(done)
            })
            .await
            .unwrap_or_else(|e| Err(ExtractError::Io(std::io::Error::other(e.to_string()))));
            // A part that finished meanwhile may be the one that was missing.
            let mut running = RUNNING.lock();
            let running = running.get_or_insert_with(HashMap::new);
            let again = running.get(&first) == Some(&true)
                && matches!(result, Err(ExtractError::MissingParts(_)));
            if again {
                running.insert(first.clone(), false);
            } else {
                running.remove(&first);
                break result;
            }
        };
        match &result {
            Ok(done) => {
                let settings = self.settings();
                // Only when every entry came out.
                let deleted = if settings.archives.delete_after && done.skipped == 0 && !torrent {
                    let parts = done.parts.clone();
                    let gone = tokio::task::spawn_blocking(move || archive::delete_parts(&parts))
                        .await
                        .unwrap_or_else(|e| Err(std::io::Error::other(e.to_string())));
                    if let Err(e) = &gone {
                        tracing::warn!("couldn't delete the extracted archive: {e}");
                    }
                    gone.is_ok()
                } else {
                    false
                };
                if remember
                    && let Some(p) = &password
                    && !settings.archives.passwords.contains(p)
                {
                    let mut list = settings.archives.passwords.clone();
                    list.push(p.clone());
                    if let Err(e) =
                        self.update_settings(&serde_json::json!({"archives": {"passwords": list}}))
                    {
                        tracing::warn!("couldn't save the archive password: {e:#}");
                    }
                }
                let mut ids = self.downloads_at(&done.parts);
                if !ids.contains(&target) {
                    ids.push(target.clone());
                }
                for id in &ids {
                    self.note(id, ArchiveState::Extracted, |n| {
                        n.folder = Some(done.folder.clone());
                        n.skipped = done.skipped;
                        n.deleted = deleted;
                    });
                }
                if open_after {
                    self.emit(CoreEvent::OpenFile {
                        id: target,
                        path: done.folder.clone(),
                    });
                }
            }
            Err(ExtractError::MissingParts(missing)) => {
                self.note(&target, ArchiveState::Waiting, |n| {
                    n.reason = Some("missingParts".into());
                    n.detail = Some(missing.join(", "));
                });
            }
            Err(ExtractError::NeedsPassword | ExtractError::WrongPassword) => {
                self.note(&target, ArchiveState::NeedsPassword, |_| {});
            }
            Err(e) => {
                tracing::warn!("couldn't extract {}: {e}", first.display());
                self.note(&target, ArchiveState::Failed, |n| {
                    n.reason = Some(e.reason().into());
                    n.detail = Some(e.to_string());
                });
            }
        }
        result.map_err(Some)
    }

    fn note(&self, id: &str, state: ArchiveState, fill: impl FnOnce(&mut ArchiveNote)) {
        let mut note = ArchiveNote {
            state,
            ..Default::default()
        };
        fill(&mut note);
        self.with_item(id, |i| set_note(i, Some(&note)));
    }

    /// The finished download whose file is `path`.
    fn download_at(&self, path: &Path) -> Option<String> {
        self.downloads_at(std::slice::from_ref(&path.to_path_buf()))
            .into_iter()
            .next()
    }

    /// The finished downloads whose files are among `paths`.
    fn downloads_at(&self, paths: &[PathBuf]) -> Vec<String> {
        let st = self.0.state.lock();
        st.items
            .values()
            .filter(|i| !i.trashed && i.status == Status::Completed && paths.contains(&i.path()))
            .map(|i| i.id.clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str) -> DownloadItem {
        DownloadItem {
            file_name: name.into(),
            request: Some(serde_json::json!({"url": "https://example.com/x"})),
            ..Default::default()
        }
    }

    #[test]
    fn the_windows_choice_wins_over_the_setting_but_never_for_programs() {
        let mut s = settings::Settings::default();
        let pdf = item("a.pdf");
        assert!(!opens_when_finished(&pdf, &s));
        s.downloads.open_when_finished = true;
        assert!(opens_when_finished(&pdf, &s));
        // Unticked in the window.
        let mut no = item("a.pdf");
        set_open_choice(&mut no.request, Some(false));
        assert!(!opens_when_finished(&no, &s));
        // Ticked for a type not in the list, with the setting off.
        s.downloads.open_when_finished = false;
        let mut mp4 = item("clip.mp4");
        set_open_choice(&mut mp4.request, Some(true));
        assert_eq!(open_choice(&mp4), Some(true));
        assert!(opens_when_finished(&mp4, &s));
        // Never a program, whatever was ticked.
        let mut exe = item("setup.exe");
        set_open_choice(&mut exe.request, Some(true));
        assert!(!opens_when_finished(&exe, &s));
        // Nothing chosen: nothing stored.
        let mut plain = item("b.pdf");
        set_open_choice(&mut plain.request, None);
        assert_eq!(open_choice(&plain), None);
        assert_eq!(plain.request, item("b.pdf").request);
    }

    #[test]
    fn notes_live_next_to_the_request() {
        let mut i = item("a.zip");
        assert_eq!(archive_note(&i), None);
        let note = ArchiveNote {
            state: ArchiveState::NeedsPassword,
            ..Default::default()
        };
        set_note(&mut i, Some(&note));
        assert_eq!(archive_note(&i), Some(note));
        assert_eq!(i.request.as_ref().unwrap()["url"], "https://example.com/x");
        assert_eq!(
            i.request.as_ref().unwrap()["archive"]["state"],
            "needsPassword"
        );
        // An extraction cut short by closing the app.
        set_note(&mut i, Some(&ArchiveNote::default()));
        assert!(interrupted(&mut i));
        assert_eq!(archive_note(&i).unwrap().state, ArchiveState::Failed);
        assert!(!interrupted(&mut i));
        clear_note(&mut i);
        assert_eq!(archive_note(&i), None);
    }

    #[test]
    fn only_archives_are_extractable() {
        assert!(is_extractable(&item("a.zip")));
        assert!(is_extractable(&item("a.part1.rar")));
        assert!(!is_extractable(&item("a.mp4")));
        let mut video = item("a.zip");
        video.kind = ItemKind::Video;
        assert!(!is_extractable(&video));
    }
}
