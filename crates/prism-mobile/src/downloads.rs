//! The download list: adding, starting, pausing, deleting, changing, details.

use crate::share::{Ask, ShareState, ShareUpdate};
use crate::types::*;
use crate::{Prism, error_of, fail, texts};
use prism_core::events::{BatchEntry, CaptureSource};
use prism_core::manager::{self, BatchDecision, CaptureDecision, ItemPatch, NewItem};
use prism_core::model::{DownloadItem, ItemKind, Status};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// What the text in the "Add download" field is, while it's being typed.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum LinkKind {
    Nothing,
    File { url: String },
    Video { url: String },
    Playlist { url: String },
    Torrent { source: String },
    Model { source: String },
    Several { urls: Vec<String> },
}

/// Links in the clipboard worth offering.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ClipboardOffer {
    pub urls: Vec<String>,
    pub host: String,
    /// The file's name when the address has one.
    pub name: Option<String>,
}

fn text(s: Option<String>) -> Option<String> {
    s.map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

impl Prism {
    pub(crate) fn new_item(url: String, s: Option<WebSession>) -> NewItem {
        let s = s.unwrap_or_default();
        NewItem {
            url,
            cookies: text(s.cookies),
            user_agent: text(s.user_agent),
            referer: text(s.referer),
            ..Default::default()
        }
    }

    pub(crate) fn views(&self, items: &[DownloadItem]) -> Vec<Item> {
        items
            .iter()
            .map(|i| self.item_view(&i.id).unwrap_or_else(|| self.view(i, None)))
            .collect()
    }

    /// See [`WebSession::private`].
    pub(crate) fn forget_pages<'a>(
        &self,
        private: bool,
        ids: impl IntoIterator<Item = &'a String>,
    ) {
        if private {
            ids.into_iter().for_each(|id| self.core.forget_page(id));
        }
    }

    /// The app may have been killed between the end of a private download and
    /// [`Core::forget_page`].
    pub(crate) fn forget_finished_pages(&self) {
        let known = |i: &DownloadItem| {
            let request = i.request.as_ref();
            let left = |key| request.is_some_and(|r| r.get(key).is_some());
            ["referer", "cookies", "context"].into_iter().any(left)
        };
        for i in self.core.bootstrap_items() {
            if i.status.is_finished() && prism_core::manager::Core::is_private(&i) && known(&i) {
                self.core.forget_page(&i.id);
            }
        }
    }

    /// Not in the middle of [`Self::review_holds`]: it would let the download use mobile data by
    /// what it read before, and that lasts until the download ends.
    pub(crate) fn keep_to_wifi(&self, id: &str, on: bool) -> Result<DownloadItem, PrismError> {
        let _one = self.reviewing.lock();
        let patch = ItemPatch {
            wifi_only: Some(on),
            ..Default::default()
        };
        self.core.update_item(id, patch).map_err(error_of)
    }

    /// Changes a download. Its file never goes over another one: a name that is taken is refused
    /// when renaming, and gets a number when only the folder changes.
    pub(crate) fn update_item(
        &self,
        id: &str,
        mut patch: ItemPatch,
    ) -> Result<DownloadItem, PrismError> {
        let _one = self.moving.lock();
        let moves = patch.file_name.is_some() || patch.save_dir.is_some();
        let (mut titled, mut named) = (false, false);
        if let Some(i) = self.core.item(id).filter(|_| moves) {
            let name = patch.file_name.as_deref().map(manager::sanitize_name);
            let renamed = name.as_ref().is_some_and(|n| *n != i.file_name);
            // Of a received file it's the sender's name.
            let title = (i.media.as_ref()).is_some_and(|m| m.title.is_some());
            titled = renamed && title && i.kind != ItemKind::Received;
            named = renamed && matches!(i.kind, ItemKind::Http | ItemKind::Ftp);
            let dir = patch.save_dir.as_ref().unwrap_or(&i.save_dir);
            let name = name.unwrap_or_else(|| i.file_name.clone());
            if taken(&i.path(), &dir.join(&name)) {
                if renamed {
                    return Err(fail("A file with this name is already here.", Fix::None));
                }
                patch.file_name = Some(free_name(dir, &name)?);
            }
        }
        let item = self.core.update_item(id, patch).map_err(error_of)?;
        if named {
            self.core.type_later(id);
        }
        // The lists show the title of a video.
        let stem = Path::new(&item.file_name).file_stem();
        let named = (stem.filter(|_| titled))
            .and_then(|stem| self.core.set_title(id, &stem.to_string_lossy()));
        Ok(named.unwrap_or(item))
    }

    /// What can be changed about a link that isn't read yet: a name, a folder, and "Only on
    /// Wi-Fi". They are kept for when it is. Its row, or `None` when `id` isn't one.
    fn change_link(&self, id: &str, change: &ItemChange) -> Result<Option<Item>, PrismError> {
        let ItemChange {
            file_name,
            save_dir,
            wifi_only,
            description,
            category,
            url,
            connections,
            speed_limit,
            checksum,
            username,
            password,
        } = change;
        let texts = [description, category, url, checksum, username, password];
        if texts.into_iter().any(Option::is_some) || connections.is_some() || speed_limit.is_some()
        {
            self.is_read(id)?;
        }
        let name = text(file_name.clone()).map(|n| manager::sanitize_name(&n));
        let folder = text(save_dir.clone()).map(PathBuf::from);
        let row = self.choose_unread(id, name, folder, *wifi_only);
        if !row {
            // A link of a page that is being opened: nothing is kept of it.
            self.is_read(id)?;
        }
        Ok(self.unread(id).filter(|_| row))
    }

    /// The rest isn't there to be changed.
    fn is_read(&self, id: &str) -> Result<(), PrismError> {
        if self.core.item(id).is_none() && self.unread(id).is_some() {
            return Err(fail(
                "Prism doesn't know yet what this link leads to. You can change it once it is being downloaded.",
                Fix::None,
            ));
        }
        Ok(())
    }

    /// Whether `url` is what the user sees of the download's own address (see [`plain`]).
    fn stands_for(&self, id: &str, url: &str) -> bool {
        let item = self.core.item(id);
        item.is_some_and(|i| i.url != url && plain(&i.url) == url)
    }

    /// As the core's `move_to_folder` for one download, with a free name there.
    fn move_item(&self, id: &str, dir: &Path) -> (usize, usize) {
        let _one = self.moving.lock();
        let Some(i) = self.core.item(id) else {
            let moved = self.choose_unread(id, None, Some(dir.to_path_buf()), None);
            return (
                usize::from(moved),
                usize::from(!moved && self.unread(id).is_some()),
            );
        };
        let new = (i.save_dir != dir && taken(&i.path(), &dir.join(&i.file_name)))
            .then(|| free_name(dir, &i.file_name));
        let name = match new {
            None => return self.core.move_to_folder(&[id.to_string()], dir),
            // What the core wouldn't move anyway: its data is bound to the folder.
            _ if i.trashed || i.kind == ItemKind::Torrent => return (0, 1),
            _ if i.status != Status::Completed && (i.downloaded > 0 || i.resume.is_some()) => {
                return (0, 1);
            }
            Some(name) => name,
        };
        let moved = name.and_then(|name| {
            let patch = ItemPatch {
                file_name: Some(name),
                save_dir: Some(dir.to_path_buf()),
                ..Default::default()
            };
            self.core.update_item(id, patch).map_err(error_of)
        });
        match moved {
            Ok(_) => (1, 0),
            Err(e) => {
                tracing::warn!("a download wasn't moved: {e}");
                (0, 1)
            }
        }
    }

    /// Goes on with a download that Undo brought back.
    async fn run_again(self: Arc<Self>, id: String) {
        // The deleting stopped it, and until it really stopped it can't be started again.
        for _ in 0..200 {
            let running = self
                .core
                .item_details(&id)
                .is_some_and(|d| d.progress.is_some());
            if !running {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        // Not when it was paused or deleted again meanwhile.
        let Some(i) = self.core.item(&id).filter(|i| !i.trashed) else {
            return;
        };
        if !self.deleted_running.lock().remove(&id) || i.status.is_finished() {
            return;
        }
        let ids = [id];
        // A queue ends with its last download, so it may be over since the deleting.
        let runs = |q: &str| self.core.queues().iter().any(|x| x.id == q && x.running);
        if i.queue_id.as_deref().is_some_and(runs) {
            // It waits there for its turn, at its old place (the core puts it at the end).
            let behind = self
                .core
                .bootstrap_items()
                .into_iter()
                .filter(|o| o.queue_id == i.queue_id && !o.trashed && o.position > i.position);
            let behind = behind.count() as i64;
            self.core.assign_to_queue(&ids, i.queue_id);
            self.core.move_in_queue(&ids, -behind);
        } else {
            self.core.start_items(&ids);
        }
        self.review_holds();
    }

    /// The user stopped this queue: Undo doesn't start what was deleted from it.
    pub(crate) fn queue_stopped(&self, queue: &str) {
        self.deleted_running.lock().retain(|id| {
            let item = self.core.item(id);
            item.is_some_and(|i| i.queue_id.as_deref() != Some(queue))
        });
    }
}

/// Why an archive can't be extracted or looked into. `None`: it's just being extracted.
fn archive_error(e: Option<&prism_core::archive::ExtractError>) -> PrismError {
    let reason = e.map_or("busy", |e| e.reason());
    PrismError::Failed {
        text: texts::archive_problem(reason),
        detail: e.map(|e| texts::details(&e.to_string())),
        fix: match reason {
            "needsPassword" => Fix::ArchivePassword,
            "noSpace" => Fix::FreeSpace,
            _ => Fix::None,
        },
    }
}

impl Prism {
    /// An archive the app names, when it's there and in Prism's folders.
    async fn archive_of_ours(&self, path: String) -> Result<PathBuf, PrismError> {
        let at = PathBuf::from(&path);
        if !self.ours(&at) {
            return Err(fail("This file isn't in Prism's folders.", Fix::None));
        }
        let there = at.clone();
        let there = tokio::task::spawn_blocking(move || there.is_file()).await;
        if !there.unwrap_or(false) {
            return Err(fail("The file is gone.", Fix::None));
        }
        Ok(at)
    }
}

/// Whether moving `from` to `to` would replace another file.
pub(crate) fn taken(from: &Path, to: &Path) -> bool {
    from != to && std::fs::symlink_metadata(to).is_ok() && !same_file(from, to)
}

/// Two names of one file: where letter case makes no difference, `a.txt` and `A.txt` are.
fn same_file(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let id = |p: &Path| std::fs::metadata(p).ok().map(|m| (m.dev(), m.ino()));
        id(a).is_some_and(|a| Some(a) == id(b))
    }
    #[cfg(not(unix))]
    {
        let real = |p: &Path| std::fs::canonicalize(p).ok();
        real(a).is_some_and(|a| Some(a) == real(b))
    }
}

/// Whether cookies of `page` may go to `link`: the same host, and not without encryption when the
/// page has it.
fn same_server(page: &str, link: &str) -> bool {
    let (Ok(page), Ok(link)) = (url::Url::parse(page), url::Url::parse(link)) else {
        return false;
    };
    page.host_str().is_some()
        && page.host_str() == link.host_str()
        && matches!(link.scheme(), "http" | "https")
        && (page.scheme() == link.scheme() || link.scheme() == "https")
}

fn free_name(dir: &Path, name: &str) -> Result<String, PrismError> {
    prism_engine::filename::unique_path(dir, name, "", false)
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .ok_or_else(|| fail("A file with this name is already here.", Fix::None))
}

/// What a repaired list of downloads has to say.
fn repaired(r: &prism_core::repair::Repair) -> Text {
    let count = match r.lost {
        Some(n) if r.settings => i64::from(n),
        _ => -1,
    };
    match count {
        0 if r.incomplete.is_empty() => Text::new(
            "The list of downloads was damaged. Prism repaired it and nothing is missing.",
        ),
        1.. => Text {
            count: Some(count),
            ..Text::new(
                "The list of downloads was damaged and Prism repaired it. {count} downloads could not be saved, but their files stay on the device.",
            )
        },
        _ if !r.settings => Text::new(
            "The list of downloads was damaged. Prism saved everything it could read, but some downloads may be missing and the settings are as in a new app. Downloaded files stay on the device.",
        ),
        _ => Text::new(
            "The list of downloads was damaged. Prism saved everything it could read, but something may be missing. Downloaded files stay on the device.",
        ),
    }
}

#[uniffi::export]
impl Prism {
    /// Something to say above the list of downloads: its file was damaged and Prism repaired it.
    /// It comes at every start until [`Prism::list_notice_seen`].
    pub fn list_notice(&self) -> Option<crate::tube::Notice> {
        let r = self.core.repaired()?;
        Some(crate::tube::Notice {
            text: repaired(&r),
            fix: Fix::None,
        })
    }

    /// The user closed the [`Prism::list_notice`].
    pub fn list_notice_seen(self: Arc<Self>) {
        let me = self.clone();
        self.handle.spawn_blocking(move || me.core.repair_seen());
    }

    // ----- adding ---------------------------------------------------------------------------

    /// Something shared to Prism, or a link tapped or pasted: starts it, or says what to ask.
    /// Its course also comes as [`crate::Event::Share`]. What doesn't end with a download stays
    /// in [`crate::Snapshot::shares`], also over a restart, until the user answers it or
    /// [`Prism::share_done`] puts it away.
    pub async fn share(
        self: Arc<Self>,
        text: String,
        title: Option<String>,
    ) -> Result<ShareUpdate, PrismError> {
        let me = self.clone();
        // Not tied to the caller: the share screen may close before the page is read.
        self.change(async move { me.share_text(text, title).await })
            .await
    }

    /// A link of a page in Prism Browser, with the page's sign-in when the settings allow it.
    /// `torrents_ask`: a torrent is a question ([`Ask::Torrent`]) whatever the settings say about
    /// asking, because only the user knows which of its files are wanted. Without it one starts
    /// with everything in it, as for more links taken at once, where nobody could answer them all.
    /// The server says what is a torrent, so an address like "download.php?id=5" can be one too.
    #[uniffi::method(default(torrents_ask = false))]
    pub async fn open_from_page(
        self: Arc<Self>,
        url: String,
        title: Option<String>,
        session: Option<WebSession>,
        torrents_ask: bool,
    ) -> Result<ShareState, PrismError> {
        let me = self.clone();
        self.change(async move {
            let session = session.map(|s| me.allowed_session(&url, s));
            if torrents_ask && let Some(state) = me.torrent_of_page(&url, session.as_ref()).await {
                return Ok(state);
            }
            let private = session.as_ref().is_some_and(|s| s.private);
            let id = uuid::Uuid::new_v4().to_string();
            (me.tapped.lock()).insert(id.clone(), crate::share::Tapped::Wanted);
            let state = me
                .open_link(id.clone(), url.clone(), title, session, torrents_ask)
                .await;
            let state = me.tap_over(&id, state).await?;
            match &state {
                ShareState::Started { items } => {
                    me.forget_pages(private, items.iter().map(|i| &i.id));
                }
                ShareState::Asking {
                    ask: Ask::File { capture },
                } if private => {
                    me.secret.lock().insert(capture.id.clone());
                }
                _ => {}
            }
            if matches!(
                state,
                ShareState::Started { .. } | ShareState::Already { .. }
            ) {
                me.shares_answered(None, &[url]);
            }
            Ok(state)
        })
        .await
    }

    pub fn link_kind(&self, input: String) -> LinkKind {
        let mut urls = crate::share::urls_in(&input);
        let settings = self.core.settings();
        let endpoint = prism_core::huggingface::endpoint(&settings.hugging_face);
        match urls.len() {
            0 => LinkKind::Nothing,
            1 => {
                let url = urls.remove(0);
                if crate::share::is_torrent(&url) {
                    LinkKind::Torrent { source: url }
                } else if matches!(
                    prism_core::huggingface::parse(&url, &endpoint),
                    Some(prism_core::huggingface::Link::Repo(_))
                ) {
                    LinkKind::Model { source: url }
                } else if crate::share::is_playlist(&url) {
                    LinkKind::Playlist { url }
                } else if manager::is_video_page(&url) {
                    LinkKind::Video { url }
                } else {
                    LinkKind::File { url }
                }
            }
            _ => LinkKind::Several { urls },
        }
    }

    /// Links in the clipboard's `text` that aren't in the list and weren't offered before.
    pub fn clipboard_offer(&self, text: String) -> Option<ClipboardOffer> {
        let settings = self.core.settings();
        if !settings.clipboard.monitor {
            return None;
        }
        let text = crate::share::capped(&text);
        let mut urls = prism_core::clipboard::extract_urls(text, &settings.capture.extensions);
        for u in crate::share::urls_in(text) {
            if (crate::share::is_torrent(&u) || manager::is_video_page(&u)) && !urls.contains(&u) {
                urls.push(u);
            }
        }
        urls.retain(|u| self.core.already_listed(u).is_none());
        if urls.is_empty() || !self.browser.offer_once(&urls.join("\n")) {
            return None;
        }
        let name = (urls.len() == 1)
            .then(|| manager::name_from_url(&urls[0]))
            .filter(|n| n.contains('.'));
        Some(ClipboardOffer {
            host: host_of(&urls[0]),
            name,
            urls,
        })
    }

    /// Asks the server about a file, for the "Download file" sheet. The answer comes in
    /// [`crate::Event::CaptureUpdated`]; the sheet can be confirmed before it.
    pub fn capture_open(
        &self,
        url: String,
        session: Option<WebSession>,
    ) -> Result<Capture, PrismError> {
        let _in = self.enter();
        let session = session.map(|s| self.allowed_session(&url, s));
        let private = session.as_ref().is_some_and(|s| s.private);
        let capture = (self.core).capture(Self::new_item(url, session), CaptureSource::Manual);
        if private {
            self.secret.lock().insert(capture.id.clone());
        }
        Ok(capture.into())
    }

    /// Asks again, now with a user name and password.
    pub fn capture_sign_in(&self, id: String, username: String, password: String) {
        let _in = self.enter();
        self.core
            .reprobe_capture(&id, Some(username), Some(password));
    }

    pub fn capture_retry(&self, id: String) {
        let _in = self.enter();
        self.core.reprobe_capture(&id, None, None);
    }

    /// The sheet was closed without a download. A question of something shared stays open: the
    /// user can come back to it ([`crate::Snapshot::shares`]).
    pub fn capture_cancel(&self, id: String) {
        if !self.asked_by_share(&id) {
            self.core.cancel_capture(&id);
            self.secret.lock().remove(&id);
        }
    }

    pub async fn capture_confirm(
        self: Arc<Self>,
        answer: CaptureAnswer,
    ) -> Result<Item, PrismError> {
        let me = self.clone();
        self.blocking(move || {
            let id = answer.id;
            let over_mobile = by_panel(answer.over_mobile, answer.wifi_only);
            let info = me.core.pending_capture(&id);
            let added = me
                .core
                .confirm_capture(CaptureDecision {
                    item_id: None,
                    id: id.clone(),
                    file_name: text(answer.file_name),
                    save_dir: text(answer.save_dir).map(PathBuf::from),
                    category: answer.category,
                    description: answer.description,
                    mode: answer.start.into(),
                    username: text(answer.username),
                    password: answer.password,
                    remember_dir: answer.remember_dir,
                    conflict: answer.conflict.map(Into::into),
                    open_when_finished: None,
                    wifi_only: answer.wifi_only,
                    over_mobile,
                    untyped: false,
                    extract: answer.extract,
                })
                .map_err(|e| {
                    me.revive_shares();
                    error_of(e)
                })?;
            me.forget_pages(me.secret.lock().remove(&id), [&added.id]);
            let mut urls = vec![added.url.clone()];
            urls.extend(info.map(|i| i.url));
            me.shares_answered(Some(&id), &urls);
            me.chosen_in_a_panel(over_mobile);
            me.review_holds();
            Ok(me.views(&[added]).remove(0))
        })
        .await
    }

    // ----- many links ------------------------------------------------------------------------

    /// "Download links": from a page, a text or a list. `private`: see [`WebSession::private`].
    /// `session`: the page's sign-in, for a page that lets only its members download. Its cookies
    /// go only with links to the same server.
    #[uniffi::method(default(private = false, session = None))]
    pub fn batch_open(
        &self,
        urls: Vec<String>,
        page_url: Option<String>,
        private: bool,
        session: Option<WebSession>,
    ) -> Batch {
        let private = private || session.as_ref().is_some_and(|s| s.private);
        let page = page_url
            .clone()
            .or_else(|| text(session.as_ref().and_then(|s| s.referer.clone())));
        let entries = urls
            .into_iter()
            .map(|url| {
                let s = session.clone().map(|s| {
                    let own = page.as_deref().is_some_and(|p| same_server(p, &url));
                    let cookies = s.cookies.filter(|_| own);
                    self.allowed_session(&url, WebSession { cookies, ..s })
                });
                BatchEntry {
                    referer: page.clone(),
                    browser: s.map(|s| prism_core::events::BrowserSession {
                        cookies: text(s.cookies),
                        user_agent: text(s.user_agent),
                    }),
                    url,
                    ..Default::default()
                }
            })
            .collect();
        let batch = self.core.open_batch(String::new(), page_url, entries);
        if private {
            self.secret.lock().insert(batch.id.clone());
        }
        batch.into()
    }

    /// `https://example.com/img[01-20].jpg` → twenty links.
    pub fn batch_from_pattern(&self, pattern: String) -> Result<Batch, PrismError> {
        self.core
            .batch_from_pattern(&pattern)
            .map(Into::into)
            .map_err(error_of)
    }

    pub async fn batch_size(self: Arc<Self>, id: String, url: String) -> Option<u64> {
        let me = self.clone();
        self.run(async move { Ok(me.core.batch_link_size(&id, &url).await) })
            .await
            .ok()
            .flatten()
    }

    /// `names`: new names of files the user renamed, by the link's address. `over_mobile`: see
    /// [`CaptureAnswer::over_mobile`], for all of them.
    #[uniffi::method(default(names = None, over_mobile = false))]
    #[allow(clippy::too_many_arguments)]
    pub async fn batch_confirm(
        self: Arc<Self>,
        id: String,
        mut urls: Vec<String>,
        save_dir: Option<String>,
        start: Start,
        wifi_only: Option<bool>,
        names: Option<HashMap<String, String>>,
        over_mobile: bool,
    ) -> Result<Vec<Item>, PrismError> {
        let me = self.clone();
        self.blocking(move || {
            let over_mobile = by_panel(over_mobile, wifi_only);
            let offered = me.core.pending_batch(&id);
            let save_dir = text(save_dir).map(PathBuf::from);
            let chosen = crate::share::Chosen {
                over_mobile,
                abroad: me.abroad(),
                ..crate::share::Chosen::new(save_dir.clone(), &start, wifi_only)
            };
            let names = names.unwrap_or_default();
            // From a text or typed. One from a page needs what Prism Browser knows of it, and
            // nothing of a private tab is written down.
            let plain = |b: &prism_core::events::BatchInfo| {
                let own = |e: &BatchEntry| e.browser.is_none() && e.referer.is_none();
                b.page_url.is_none() && b.entries.iter().all(own)
            };
            let unread = match &offered {
                Some(b) if !me.secret.lock().contains(&id) && plain(b) => {
                    // Only what was offered.
                    let shown =
                        |u: &String| Some(&b.entries.iter().find(|e| e.url == *u)?.file_name);
                    urls.retain(|u| shown(u).is_some());
                    let named = |url: String| {
                        let name = names.get(&url).map(|n| manager::sanitize_name(n.trim()));
                        let name = name.filter(|n| !n.is_empty() && Some(n) != shown(&url));
                        let chosen = chosen.clone();
                        (url, crate::share::Chosen { name, ..chosen })
                    };
                    let unread = me.unread_of_list(&mut urls);
                    unread.into_iter().map(named).collect()
                }
                _ => Vec::new(),
            };
            let files = urls.clone();
            let added = me
                .core
                .confirm_batch(BatchDecision {
                    id: id.clone(),
                    urls,
                    save_dir,
                    mode: start.into(),
                    names,
                    wifi_only,
                    over_mobile,
                })
                .map_err(|e| {
                    me.revive_shares();
                    error_of(e)
                })?;
            let private = me.secret.lock().remove(&id);
            me.forget_pages(private, added.iter().map(|i| &i.id));
            let entries = offered.into_iter().flat_map(|b| b.entries);
            let offered: Vec<String> = entries.map(|e| e.url).collect();
            let waiting = me.list_answered(&id, &offered, &files, unread);
            me.chosen_in_a_panel(over_mobile);
            me.review_holds();
            let mut items = me.views(&added);
            items.extend(waiting);
            Ok(items)
        })
        .await
    }

    /// As [`Self::capture_cancel`].
    pub fn batch_cancel(&self, id: String) {
        if !self.asked_by_share(&id) {
            self.core.cancel_batch(&id);
            self.secret.lock().remove(&id);
        }
    }

    // ----- what's inside a ZIP ----------------------------------------------------------------

    pub async fn zip_contents(
        self: Arc<Self>,
        capture_id: String,
    ) -> Result<Vec<ZipEntry>, PrismError> {
        let me = self.clone();
        self.run(async move {
            let files =
                me.core
                    .zip_contents(&capture_id)
                    .await
                    .map_err(|p| PrismError::Failed {
                        text: texts::zip_problem(p.code()),
                        detail: Some(p.code().into()),
                        fix: Fix::None,
                    })?;
            Ok(files
                .into_iter()
                .map(|f| ZipEntry {
                    index: f.index,
                    path: f.path,
                    size: f.size,
                    encrypted: f.encrypted,
                    extractable: f.extractable,
                })
                .collect())
        })
        .await
    }

    /// Downloads one file out of the archive; its path when it's done.
    pub async fn zip_extract(
        self: Arc<Self>,
        capture_id: String,
        index: u32,
        dir: Option<String>,
    ) -> Result<String, PrismError> {
        let me = self.clone();
        self.change(async move {
            let dir = text(dir)
                .map(PathBuf::from)
                .unwrap_or_else(|| me.core.settings().downloads.default_dir);
            me.core
                .extract_zip_file(&capture_id, index, &dir)
                .await
                .map(|p| path_text(&p))
                .map_err(|p| PrismError::Failed {
                    text: texts::zip_problem(p.code()),
                    detail: Some(p.code().into()),
                    fix: Fix::None,
                })
        })
        .await
    }

    pub fn zip_cancel(&self, capture_id: String, index: u32) {
        self.core.cancel_zip_file(&capture_id, index);
    }

    // ----- the list ---------------------------------------------------------------------------

    pub fn start_items(&self, ids: Vec<String>) {
        let _in = self.enter();
        self.resume_unread(Some(&ids));
        let ids = self.pause_tapped(Some(&ids), false);
        self.wanted_now(&ids);
        self.core.start_items(&ids);
        self.review_holds();
    }

    pub fn pause_items(&self, ids: Vec<String>) {
        let _in = self.enter();
        let ids = self.pause_unread(Some(&ids));
        let ids = self.give_up_seats(self.pause_tapped(Some(&ids), true));
        self.deleted_running.lock().retain(|id| !ids.contains(id));
        self.core.pause_items(&ids);
    }

    pub fn pause_all(&self) {
        let _in = self.enter();
        self.deleted_running.lock().clear();
        self.pause_unread(None);
        self.pause_tapped(None, true);
        self.core.pause_all();
    }

    pub fn resume_all(&self) {
        let _in = self.enter();
        self.resume_unread(None);
        self.pause_tapped(None, false);
        self.core.resume_all();
    }

    /// Into the trash, or out of the list for good with `permanent`. Whether
    /// [`Self::restore_items`] can bring all of it back, so the screen can offer Undo: not with
    /// the trash off in Settings, nor when a finished file was deleted.
    pub async fn delete_items(
        self: Arc<Self>,
        ids: Vec<String>,
        delete_files: bool,
        permanent: bool,
    ) -> Result<bool, PrismError> {
        let me = self.clone();
        self.change(async move {
            let trash = me.core.settings().general.use_trash && !permanent;
            let links = trash && me.keep_for_undo(&ids) > 0;
            let ids = me.give_up_seats(ids);
            if ids.is_empty() {
                return Ok(links);
            }
            let items: Vec<_> = ids.iter().filter_map(|id| me.core.item(id)).collect();
            let undo = trash
                && !items.is_empty()
                && items
                    .iter()
                    .all(|i| !i.trashed && !(delete_files && i.status == Status::Completed));
            {
                let mut running = me.deleted_running.lock();
                for i in &items {
                    let ran = i.status.is_active() || i.status == Status::Queued;
                    if undo && ran {
                        running.insert(i.id.clone());
                    } else {
                        running.remove(&i.id);
                    }
                }
            }
            me.core
                .delete_items(&ids, delete_files, permanent)
                .await
                .map_err(error_of)?;
            Ok(undo)
        })
        .await
    }

    /// Out of the trash. What was running or waiting in a queue goes on.
    pub fn restore_items(self: Arc<Self>, ids: Vec<String>) {
        let _in = self.enter();
        self.restore_unread(&ids);
        self.core.restore_items(&ids);
        let again: Vec<String> = {
            let running = self.deleted_running.lock();
            ids.into_iter().filter(|id| running.contains(id)).collect()
        };
        for id in again {
            let me = self.clone();
            self.handle.spawn(async move { me.run_again(id).await });
        }
    }

    pub async fn empty_trash(self: Arc<Self>) -> Result<(), PrismError> {
        let me = self.clone();
        self.change(async move {
            me.deleted_running.lock().clear();
            me.core.empty_trash().await.map_err(error_of)
        })
        .await
    }

    pub async fn remove_completed(self: Arc<Self>) -> Result<(), PrismError> {
        let me = self.clone();
        self.change(async move { me.core.remove_completed().await.map_err(error_of) })
            .await
    }

    /// "Keep in list".
    pub fn set_pinned(&self, ids: Vec<String>, pinned: bool) {
        let _in = self.enter();
        self.core.set_pinned(&ids, pinned);
    }

    /// From the start again; what was downloaded is thrown away.
    pub fn download_again(&self, id: String) -> Result<(), PrismError> {
        let _in = self.enter();
        self.is_read(&id)?;
        self.wanted_now(std::slice::from_ref(&id));
        self.core.redownload(&id).map_err(error_of)
    }

    /// [`Prism::download_again`] with the sign-in Prism Browser has for the site now (its cookies
    /// for the download's address, not those of a private tab). A finished download keeps none of
    /// its own, so without it a file or a video only for members is refused.
    pub fn download_again_with(&self, id: String, session: WebSession) -> Result<(), PrismError> {
        let _in = self.enter();
        self.is_read(&id)?;
        let public =
            |i: &DownloadItem| !session.private && !prism_core::manager::Core::is_private(i);
        if let Some(i) = self.core.item(&id).filter(public)
            && let Some(cookies) = text(self.allowed_session(&i.url, session).cookies)
        {
            self.core.set_sign_in(&id, &cookies);
        }
        self.wanted_now(std::slice::from_ref(&id));
        self.core.redownload(&id).map_err(error_of)
    }

    pub async fn change_item(
        self: Arc<Self>,
        id: String,
        change: ItemChange,
    ) -> Result<Item, PrismError> {
        let me = self.clone();
        self.blocking(move || {
            if let Some(row) = me.change_link(&id, &change)? {
                return Ok(row);
            }
            let mut updated = me.update_item(
                &id,
                ItemPatch {
                    file_name: text(change.file_name),
                    save_dir: text(change.save_dir).map(PathBuf::from),
                    description: change.description,
                    category: change.category,
                    queue_id: None,
                    url: text(change.url).filter(|u| !me.stands_for(&id, u)),
                    connections: change.connections,
                    speed_limit: change.speed_limit,
                    checksum: change
                        .checksum
                        .map(|c| Some(c.trim().to_string()).filter(|c| !c.is_empty())),
                    username: change.username,
                    password: change.password,
                    wifi_only: None,
                },
            )?;
            if let Some(on) = change.wifi_only {
                updated = me.keep_to_wifi(&id, on)?;
            }
            me.review_holds();
            Ok(me.views(&[updated]).remove(0))
        })
        .await
    }

    /// Moves finished files (and what is still downloading) to another folder. One whose name is
    /// taken there gets a number ("report (1).pdf"). How many moved and how many couldn't.
    pub async fn move_items(
        self: Arc<Self>,
        ids: Vec<String>,
        dir: String,
    ) -> Result<Vec<u32>, PrismError> {
        let me = self.clone();
        self.blocking(move || {
            let dir = PathBuf::from(dir);
            let (mut moved, mut kept) = (0, 0);
            for id in &ids {
                let (ok, failed) = me.move_item(id, &dir);
                moved += ok as u32;
                kept += failed as u32;
            }
            Ok(vec![moved, kept])
        })
        .await
    }

    /// Finished downloads whose file is gone.
    pub async fn missing_files(self: Arc<Self>) -> Vec<String> {
        let me = self.clone();
        self.blocking(move || Ok(me.core.missing_files()))
            .await
            .unwrap_or_default()
    }

    pub fn details(&self, id: String) -> Option<Details> {
        let Some(d) = self.core.item_details(&id) else {
            // Only a link so far.
            return Some(Details {
                item: self.unread(&id)?,
                progress: None,
                segments: Vec::new(),
                speed_history: Vec::new(),
                pieces: Vec::new(),
                pieces_done: 0,
                pieces_total: 0,
                peers: Vec::new(),
                peers_known: 0,
                seed: None,
            });
        };
        let seed = self
            .live
            .lock()
            .seeding()
            .iter()
            .find(|s| s.id == id)
            .cloned();
        let pieces = d.torrent.as_ref().and_then(|t| t.pieces.as_ref());
        Some(Details {
            item: self.view(&d.item, self.hold_of(&id)),
            progress: d.progress.map(Into::into),
            segments: d
                .segments
                .into_iter()
                .map(|s| Segment {
                    start: s.start,
                    pos: s.pos,
                    end: s.end,
                    speed: s.speed,
                    state: s.state,
                })
                .collect(),
            speed_history: d.speed_history,
            pieces: pieces.map(|p| p.map.clone()).unwrap_or_default(),
            pieces_done: pieces.map_or(0, |p| p.done),
            pieces_total: pieces.map_or(0, |p| p.total),
            peers: d
                .torrent
                .as_ref()
                .map(|t| {
                    t.peers
                        .iter()
                        .map(|p| Peer {
                            address: p.address.clone(),
                            client: p.client.clone(),
                            downloaded: p.downloaded,
                            speed: p.speed,
                        })
                        .collect()
                })
                .unwrap_or_default(),
            peers_known: d.torrent.as_ref().map_or(0, |t| t.known),
            seed,
        })
    }

    /// "Extract". A password is tried and, with `remember`, kept for the next archives.
    pub async fn extract_archive(
        self: Arc<Self>,
        id: String,
        password: Option<String>,
        remember: bool,
    ) -> Result<(), PrismError> {
        let me = self.clone();
        self.change(async move {
            me.core
                .extract_item(&id, password, remember)
                .await
                .map(|_| ())
                .map_err(error_of)
        })
        .await
    }

    /// "Extract" for an archive on disk, also one that isn't in the list. It has to be in Prism's
    /// folders, as in [`Self::move_files`]. Returns the folder with its files; what stops it (a
    /// password, a missing part, no space, being extracted already) is an error.
    pub async fn extract_archive_file(
        self: Arc<Self>,
        path: String,
        password: Option<String>,
        remember: bool,
    ) -> Result<String, PrismError> {
        let me = self.clone();
        self.change(async move {
            let at = me.archive_of_ours(path).await?;
            let done = me.core.extract_file(at, password, remember).await;
            done.map(|folder| path_text(&folder))
                .map_err(|e| archive_error(e.as_ref()))
        })
        .await
    }

    /// "What's inside" a ZIP, 7z or RAR on disk, without unpacking it: at most `most` files, with
    /// how many there are. It has to be in Prism's folders. `Fix::ArchivePassword`: the names are
    /// encrypted too, so ask for the password. A tar has no list, for it this is an error.
    pub async fn archive_contents(
        self: Arc<Self>,
        path: String,
        password: Option<String>,
        most: u32,
    ) -> Result<ArchiveContents, PrismError> {
        let me = self.clone();
        self.run(async move {
            let at = me.archive_of_ours(path).await?;
            let files = me.core.archive_contents(at, password).await;
            let files = files.map_err(|e| match &e {
                prism_core::archive::ExtractError::Io(io)
                    if io.kind() == std::io::ErrorKind::ResourceBusy =>
                {
                    archive_error(None)
                }
                e => archive_error(Some(e)),
            })?;
            Ok(ArchiveContents {
                count: files.len().try_into().unwrap_or(u32::MAX),
                size: files.iter().fold(0, |sum, f| sum.saturating_add(f.size)),
                files: (files.into_iter().take(most as usize))
                    .map(|f| ArchiveFile {
                        path: f.path,
                        size: f.size,
                        encrypted: f.encrypted,
                    })
                    .collect(),
            })
        })
        .await
    }

    /// The question a download needs after all: "Download again" of a video asks for quality.
    pub fn ask_again(&self, id: String) -> Option<Ask> {
        let i = self.core.item(&id)?;
        match i.kind {
            ItemKind::Video => Some(Ask::Video {
                page_url: i
                    .media
                    .as_ref()
                    .and_then(|m| m.page_url.clone())
                    .unwrap_or(i.url),
            }),
            ItemKind::Torrent if i.url.starts_with("magnet:") => {
                Some(Ask::Torrent { source: i.url })
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cookies_stay_with_their_server() {
        let page = "https://forum.example/topic/1";
        assert!(same_server(page, "https://forum.example/files/a.zip"));
        for other in [
            "http://forum.example/a.zip",
            "https://example/a.zip",
            "https://cdn.forum.example/a.zip",
            "https://forum.example.evil.test/a.zip",
            "https://forum.example@evil.test/a.zip",
            "ftp://forum.example/a.zip",
            "magnet:?xt=urn:btih:00",
        ] {
            assert!(!same_server(page, other), "{other}");
        }
    }

    /// On a disk that tells letter case apart, `a.txt` and `A.txt` are two files; on others they
    /// are one, and renaming it is fine.
    #[test]
    fn only_another_file_is_in_the_way() {
        let dir = tempfile::tempdir().unwrap();
        let p = |n: &str| dir.path().join(n);
        std::fs::write(p("a.txt"), "a").unwrap();
        assert!(!taken(&p("a.txt"), &p("a.txt")));
        assert!(!taken(&p("a.txt"), &p("b.txt")));
        assert!(!taken(&p("a.txt"), &p("A.txt")));
        std::fs::write(p("b.txt"), "b").unwrap();
        assert!(taken(&p("a.txt"), &p("b.txt")));
        std::fs::write(p("A.txt"), "A").unwrap();
        let two = std::fs::read(p("a.txt")).unwrap() == b"a";
        assert_eq!(taken(&p("a.txt"), &p("A.txt")), two);
        // Its own file is gone: whatever is there belongs to something else.
        assert!(taken(&p("gone.txt"), &p("b.txt")));
        assert_eq!(free_name(dir.path(), "b.txt").unwrap(), "b (1).txt");
    }
}
