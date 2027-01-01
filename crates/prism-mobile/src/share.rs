//! "Share to Prism": from any text another app sends to a running download.
//!
//! What was shared is written down first (`inbox.json`) and stays there until it is in the list
//! or the user says it's over: a page that is still being read, a question nobody answered and a
//! failure all come back after the app was ended. The next start reads the link again, because
//! the offer a question was about died with the app.

use crate::types::{Batch, Capture, Fix, Item, PrismError, Text, path_text};
use crate::{Event, Prism, fail, social};
use prism_core::events::{BatchEntry, CaptureSource};
use prism_core::manager::{NewItem, StartMode, VideoDecision};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::{Semaphore, watch};

/// Asking a server what an address is.
const PROBE_LIMIT: Duration = Duration::from_secs(25);
/// Looking for a video on an ordinary page.
const PAGE_LIMIT: Duration = Duration::from_secs(60);

/// A question for the user: which sheet to open. Only a few exist at once, and a boxed record
/// can't go over to the apps.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum Ask {
    File {
        capture: Capture,
    },
    Video {
        page_url: String,
    },
    /// A magnet, a link to a `.torrent`, or a file's path: for `torrent_open`.
    Torrent {
        source: String,
    },
    Links {
        batch: Batch,
    },
    Model {
        source: String,
    },
}

/// What became of something shared, pasted or tapped. As large as [`Ask`].
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum ShareState {
    /// The page or server is being asked.
    Working,
    Started {
        items: Vec<Item>,
    },
    Asking {
        ask: Ask,
    },
    /// It is in the list already.
    Already {
        item: Item,
    },
    /// A web page with nothing to download: Prism Browser can open it.
    Page {
        url: String,
    },
    /// Files from another app: to send, convert or pack.
    Files {
        paths: Vec<String>,
    },
    Failed {
        text: Text,
        fix: Fix,
        url: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ShareUpdate {
    pub id: String,
    /// What was shared, for the card ("youtube.com").
    pub title: String,
    pub state: ShareState,
}

/// One line of `inbox.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Waiting {
    id: String,
    text: String,
    #[serde(default)]
    title: Option<String>,
    at: i64,
    /// Readings that ended with the app: one that ends the app must not end it every time.
    #[serde(default)]
    tries: u32,
    /// What reading the page has shown: it isn't read again at every start while it waits here.
    #[serde(default)]
    found: Option<Found>,
    /// The user put it away while it was still being read.
    #[serde(default)]
    dismissed: bool,
    /// The user paused it before anybody knew what it is.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    paused: bool,
    /// It was in a list of links the user has said yes to already.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    chosen: Option<Chosen>,
}

/// What the user chose for a link before anybody knew what it leads to: with a list of links
/// ("Download links"), or in the list of downloads. It isn't asked about any more.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Chosen {
    /// Of the file, maybe without its extension.
    pub name: Option<String>,
    pub folder: Option<PathBuf>,
    /// `true`: it waits to be started, by hand or with its queue. `false`: it doesn't, whatever
    /// Settings › Downloads says about new ones.
    pub later: Option<bool>,
    pub queue: Option<String>,
    pub wifi_only: Option<bool>,
    /// "Use mobile data" was the answer.
    pub over_mobile: bool,
    /// That was abroad. An answer from home doesn't count there.
    pub abroad: bool,
}

impl Chosen {
    pub fn new(folder: Option<PathBuf>, start: &crate::types::Start, wifi: Option<bool>) -> Self {
        use crate::types::Start;
        Self {
            folder,
            later: Some(*start != Start::Now),
            queue: match start {
                Start::Queue { id } => Some(id.clone()),
                _ => None,
            },
            wifi_only: wifi,
            ..Default::default()
        }
    }

    /// Puts what the list can show of it into the link's row.
    fn show_in(&self, row: &mut crate::Item) {
        if let Some(name) = &self.name {
            let kind = prism_core::model::ItemKind::Http;
            let (icon, tint) = crate::texts::file_visual(name, kind, &row.category);
            row.file_name = name.clone();
            (row.icon, row.tint) = (icon.into(), tint.into());
        }
        if let Some(folder) = &self.folder {
            row.save_dir = path_text(folder);
        }
        row.queue_id = self.queue.clone();
        row.wifi_only = self.wifi_only == Some(true);
    }

    /// The name for a file that its server calls `file`. Whoever chose the name didn't know the
    /// extension.
    fn name_for(&self, file: &str) -> Option<String> {
        use prism_core::categories::says_nothing;
        let name = self.name.as_ref()?;
        let ending = |n: &str| Some(Path::new(n).extension()?.to_str()?.to_string());
        Some(match ending(file) {
            Some(of_file)
                if ending(name).is_none_or(|e| !e.eq_ignore_ascii_case(&of_file))
                    && says_nothing(name) =>
            {
                format!("{name}.{of_file}")
            }
            _ => name.clone(),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Found {
    /// Nothing to download.
    Page,
    /// Videos to choose from.
    Video,
}

/// See [`Waiting::tries`].
const TRIES: u32 = 3;
/// Links read at once after a start: a slow one doesn't keep the healthy ones waiting.
const TOGETHER: u32 = 3;
/// How long after the connection came back, or after the last try, a link that waited for it is
/// read again: the first moments are often bad, and a Wi-Fi can be there without the internet.
/// Then it is what it is for a link shared with a connection.
const AGAIN: [Duration; 4] = [
    Duration::from_secs(1),
    Duration::from_secs(5),
    Duration::from_secs(20),
    Duration::from_secs(60),
];
/// A link older than this isn't read by itself any more.
const TOO_OLD: Duration = Duration::from_secs(7 * 24 * 3600);
/// More text, or more links, than anyone shares. The rest is left out.
const MOST_TEXT: usize = 256 << 10;
const MOST_LINKS: usize = 2000;

/// Something shared that isn't over yet.
struct Entry {
    w: Waiting,
    /// For the card.
    name: String,
    urls: Vec<String>,
    /// [`ShareState::Working`] also while it waits for its turn after a start.
    state: ShareState,
    /// Somebody reads it. The answer goes to everyone who shares the same text meanwhile.
    reading: Option<watch::Receiver<Option<ShareUpdate>>>,
    /// Will be read when its turn comes.
    in_line: bool,
    /// Nobody knows what it is, and nobody asks now: there is no connection, or it was paused. It
    /// is a row of the list, no card.
    waits: bool,
    /// How often it was read for nothing since the connection came back. `None`: it never waited.
    in_vain: Option<usize>,
    /// When it was last read for nothing. The next try belongs to the last one.
    tried: Option<std::time::Instant>,
    /// Paused while it was being read: whatever that says, it is read anew.
    halted: bool,
    /// Its row was deleted while it was being read, and the reading gives up.
    deleted: bool,
}

impl Entry {
    fn new(w: Waiting) -> Self {
        let urls = urls_in(&w.text);
        let state = match (w.found, urls.first().cloned()) {
            (Some(Found::Page), Some(url)) => ShareState::Page { url },
            (Some(Found::Video), Some(page_url)) => ShareState::Asking {
                ask: Ask::Video { page_url },
            },
            _ => ShareState::Working,
        };
        Self {
            name: match urls.first() {
                Some(u) => crate::types::host_of(u),
                None => w.text.trim().chars().take(80).collect(),
            },
            urls,
            w,
            state,
            reading: None,
            in_line: false,
            waits: false,
            in_vain: None,
            tried: None,
            halted: false,
            deleted: false,
        }
    }

    fn update(&self) -> ShareUpdate {
        ShareUpdate {
            id: self.w.id.clone(),
            title: self.name.clone(),
            state: self.state.clone(),
        }
    }

    fn fail(&mut self, key: &str) {
        self.state = ShareState::Failed {
            text: Text::new(key),
            fix: Fix::Retry,
            url: self.urls.first().cloned(),
        };
    }

    /// The queue that what comes of it goes into, until it is known that nothing does.
    fn expected_in(&self) -> Option<&String> {
        let w = &self.w;
        let coming = self.state == ShareState::Working && !w.paused && !w.dismissed;
        w.chosen.as_ref()?.queue.as_ref().filter(|_| coming)
    }

    /// Whether the download made from `offer` (a capture or a batch), or from all of `urls`,
    /// is what this one was shared for.
    fn answered_by(&self, offer: Option<&str>, urls: &[String]) -> bool {
        let known = |u: &String| urls.contains(u);
        match &self.state {
            ShareState::Asking {
                ask: Ask::File { capture },
            } if Some(capture.id.as_str()) == offer || known(&capture.url) => return true,
            ShareState::Asking {
                ask: Ask::Links { batch },
            } if Some(batch.id.as_str()) == offer => return true,
            _ => {}
        }
        !self.urls.is_empty() && self.urls.iter().all(known)
    }
}

/// The links of the last deletion that weren't read yet, for Undo, and whether they would have
/// been downloaded with their queue, which was running.
#[derive(Default)]
pub(crate) struct Deleted(Vec<(Waiting, bool)>);

/// `inbox.json` with what became of each line in this run.
#[derive(Default)]
pub(crate) struct Inbox {
    /// Oldest first.
    list: Vec<Entry>,
    /// The file was read. Until then nothing may be written over it.
    read: bool,
}

impl Inbox {
    fn get(&mut self, id: &str) -> Option<&mut Entry> {
        self.list.iter_mut().find(|e| e.w.id == id)
    }

    /// Adds what the file has. One that can't be read now (a locked phone, a passing error) is
    /// left alone and tried again with the next change.
    fn load(&mut self, path: &Path) {
        if self.read {
            return;
        }
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                self.read = true;
                return;
            }
            Err(e) => {
                tracing::warn!("the shared links can't be read now: {e}");
                return;
            }
        };
        let (saved, whole) = parse(&bytes);
        if !whole {
            tracing::warn!("some of the shared links can't be read");
            if let Err(e) = crate::settings::keep_aside(path) {
                tracing::warn!("the shared links aren't kept aside: {e}");
            }
        }
        let mut older: Vec<Entry> = saved
            .into_iter()
            .filter(|w| {
                !self
                    .list
                    .iter()
                    .any(|e| e.w.id == w.id || e.w.text == w.text)
            })
            .map(Entry::new)
            .collect();
        older.append(&mut self.list);
        self.list = older;
        self.read = true;
    }

    fn save(&mut self, path: &Path) {
        self.load(path);
        if !self.read {
            return;
        }
        let list: Vec<&Waiting> = self.list.iter().map(|e| &e.w).collect();
        let saved = serde_json::to_vec(&list)
            .map_err(std::io::Error::other)
            .and_then(|json| crate::settings::write_atomic(path, &json));
        if let Err(e) = saved {
            tracing::warn!("the shared links can't be saved: {e}");
        }
    }

    fn expected_in(&self) -> HashSet<String> {
        let queues = self.list.iter().filter_map(Entry::expected_in);
        queues.cloned().collect()
    }

    fn updates(&self) -> Vec<ShareUpdate> {
        self.list
            .iter()
            .filter(|e| !e.w.dismissed && !e.waits)
            .map(Entry::update)
            .collect()
    }
}

/// The queues that shared links wait for when the app starts.
pub(crate) fn expected_in(data_dir: &Path) -> HashSet<String> {
    let saved = std::fs::read(data_dir.join("inbox.json")).unwrap_or_default();
    let list = parse(&saved).0.into_iter().map(Entry::new).collect();
    Inbox { list, read: false }.expected_in()
}

/// The lines that can be read, and whether that was all of them.
fn parse(bytes: &[u8]) -> (Vec<Waiting>, bool) {
    let Ok(lines) = serde_json::from_slice::<Vec<Value>>(bytes) else {
        return (Vec::new(), false);
    };
    let all = lines.len();
    let good: Vec<Waiting> = lines
        .into_iter()
        .filter_map(|l| serde_json::from_value(l).ok())
        .collect();
    let whole = good.len() == all;
    (good, whole)
}

/// Addresses being opened. The same one twice at once would be downloaded twice: neither would
/// find the other in the list yet.
#[derive(Default)]
pub(crate) struct Opening(parking_lot::Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>);

impl Opening {
    async fn one(&self, url: &str) -> tokio::sync::OwnedMutexGuard<()> {
        let key = url.split('#').next().unwrap_or(url);
        let lock = {
            let mut all = self.0.lock();
            all.retain(|_, l| Arc::strong_count(l) > 1);
            all.entry(key.to_string()).or_default().clone()
        };
        lock.lock_owned().await
    }
}

/// Keeps the app alive while a link is being read, also when the reading breaks.
struct Reading(Arc<Prism>);

impl Reading {
    fn new(p: &Arc<Prism>) -> Self {
        p.live.lock().sharing += 1;
        p.update_activity();
        Self(p.clone())
    }
}

impl Drop for Reading {
    fn drop(&mut self) {
        {
            let mut live = self.0.live.lock();
            live.sharing = live.sharing.saturating_sub(1);
        }
        self.0.update_activity();
    }
}

/// The place of a link in the list while Prism finds out what it is: the user sees at once that
/// something began. The download that comes of it gets the same id, so it stays the same row.
pub(crate) struct Seat {
    prism: Arc<Prism>,
    id: String,
    /// It stays in the list, waiting for the connection.
    stays: AtomicBool,
}

impl Seat {
    /// `private`: the list doesn't show where it comes from.
    fn take(p: &Arc<Prism>, id: &str, url: &str, title: &Option<String>, private: bool) -> Self {
        let mut item = crate::types::waiting_item(id, url, title.as_deref(), p.core.settings());
        if let Some(chosen) = p.chosen(id) {
            chosen.show_in(&mut item);
        }
        if private {
            item.url.clear();
        }
        p.show_seat(item);
        Self::of(p, id)
    }

    /// The one of a link that waited and is read now.
    fn waited(p: &Arc<Prism>, id: &str) -> Option<Self> {
        p.show_unread(id).then(|| Self::of(p, id))
    }

    fn of(p: &Arc<Prism>, id: &str) -> Self {
        Self {
            prism: p.clone(),
            id: id.into(),
            stays: AtomicBool::new(false),
        }
    }

    fn stay(&self) {
        self.stays.store(true, Ordering::Relaxed);
    }

    /// The user didn't delete it meanwhile, nor pause it.
    fn wanted(&self) -> bool {
        let seats = self.prism.seats.lock();
        let seat = seats.iter().find(|s| s.id == self.id);
        // A tapped one is read to its end and then paused: nobody would read it again.
        let tapped = || self.prism.tapped.lock().contains_key(&self.id);
        seat.is_some_and(|s| s.status != crate::Status::Paused || tapped())
    }
}

impl Drop for Seat {
    /// Nothing came of it: it was a page or a question.
    fn drop(&mut self) {
        if !self.stays.load(Ordering::Relaxed)
            && !self.prism.is_halted(&self.id)
            && self.prism.core.item(&self.id).is_none()
            && self.prism.seat_taken(&self.id)
        {
            let ids = vec![self.id.clone()];
            self.prism.emit(Event::ItemsRemoved { ids });
        }
    }
}

/// What the user did with the row of a link from Prism Browser while it was being opened. Such a link
/// isn't written down anywhere: only the call that opens it knows about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tapped {
    Wanted,
    Paused,
    Deleted,
}

/// What [`Prism::begin_share`] found.
enum Turn {
    /// This call reads it and says so to the ones that join.
    Read {
        update: ShareUpdate,
        /// Put away by the user.
        hidden: bool,
        urls: Vec<String>,
        title: Option<String>,
        tell: watch::Sender<Option<ShareUpdate>>,
    },
    /// Another call reads it.
    Join(watch::Receiver<Option<ShareUpdate>>),
    /// Its question is still open.
    Asked(ShareUpdate),
    Gone,
}

fn broken() -> PrismError {
    fail("Something went wrong. Try it again.", Fix::Retry)
}

fn url_pattern() -> &'static regex::Regex {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| {
        regex::Regex::new(r#"(?i)(?:https?|ftps?)://[^\s<>"'`]+|magnet:\?[^\s<>"'`]+"#)
            .expect("a valid pattern")
    })
}

/// As much of a text from outside as is looked at, up to a gap: half a link would lead
/// somewhere else.
pub(crate) fn capped(text: &str) -> &str {
    if text.len() <= MOST_TEXT {
        return text;
    }
    let mut end = MOST_TEXT;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let part = &text[..end];
    part.rfind(char::is_whitespace)
        .map_or(part, |at| &part[..at])
}

/// The link without the punctuation of the sentence around it. A bracket belongs to it when it
/// was opened inside.
fn trimmed(link: &str) -> &str {
    // Counted once: counting again for every bracket taken off would take minutes for a text
    // of many brackets.
    let mut extra = [('(', ')'), ('[', ']'), ('{', '}')].map(|(open, close)| {
        let closed = link.matches(close).count();
        (close, closed.saturating_sub(link.matches(open).count()))
    });
    let mut u = link;
    while let Some(c) = u.chars().next_back() {
        let outside = matches!(
            c,
            '.' | ',' | ';' | ':' | '!' | '?' | '…' | '“' | '”' | '«' | '»' | '*'
        );
        if !outside {
            match extra.iter_mut().find(|(close, n)| *close == c && *n > 0) {
                Some((_, n)) => *n -= 1,
                None => break,
            }
        }
        u = &u[..u.len() - c.len_utf8()];
    }
    u
}

/// The addresses in a shared text, in order, each once.
pub fn urls_in(text: &str) -> Vec<String> {
    let text = capped(text);
    let mut out: Vec<String> = Vec::new();
    let mut seen = HashSet::new();
    for m in url_pattern().find_iter(text) {
        let u = trimmed(m.as_str());
        if u.len() > 9 && seen.insert(u) {
            out.push(u.to_string());
            if out.len() == MOST_LINKS {
                tracing::warn!("only the first {MOST_LINKS} links of a text are taken");
                break;
            }
        }
    }
    if out.is_empty() {
        out.extend(bare_address(text.trim()));
    }
    out
}

/// An address typed without its beginning: "example.com/file.zip", "192.168.1.20:8080/file.zip",
/// "[fe80::1]/file.zip", "nas:5000". Not a number, a version, or an e-mail address.
fn bare_address(typed: &str) -> Option<String> {
    let t = trimmed(typed);
    if t.is_empty() || t.contains(char::is_whitespace) {
        return None;
    }
    let (authority, path) = t.split_at(t.find(['/', '?', '#']).unwrap_or(t.len()));
    if authority.contains('@') {
        return None;
    }
    let (host, port) = match authority.rfind(':') {
        // The colons inside the brackets are the address's own.
        Some(at) if !authority[at..].contains(']') => (
            &authority[..at],
            Some(authority[at + 1..].parse::<u16>().ok()?),
        ),
        _ => (authority, None),
    };
    let inside = host.strip_prefix('[').and_then(|h| h.strip_suffix(']'));
    let number = match inside {
        Some(v6) => v6.parse::<std::net::Ipv6Addr>().is_ok(),
        None => host.parse::<std::net::Ipv4Addr>().is_ok(),
    };
    let ends_in = |ends: &[&str]| {
        let host = host.to_ascii_lowercase();
        ends.iter().any(|e| host.ends_with(e))
    };
    // Machines at home have no certificate for such a name.
    let local = if number {
        port.is_some() || !path.is_empty()
    } else if host.contains('.') {
        let known = host
            .rsplit('.')
            .next()
            .is_some_and(|last| last.len() >= 2 && last.chars().all(|c| c.is_ascii_alphabetic()));
        if !known {
            return None;
        }
        ends_in(&[".local", ".lan", ".home", ".internal", ".home.arpa"])
    } else {
        // "tel:112" is something else, and so is "Chapter:3".
        let other = ["tel", "sms", "fax", "callto"];
        port.is_some_and(|p| p >= 80)
            && host.starts_with(|c: char| c.is_ascii_alphabetic())
            && host
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            && !other.contains(&host.to_ascii_lowercase().as_str())
    };
    if !local && (number || !host.contains('.')) {
        return None;
    }
    let scheme = if local && port != Some(443) {
        "http"
    } else {
        "https"
    };
    let whole = format!("{scheme}://{t}");
    url::Url::parse(&whole).is_ok().then_some(whole)
}

/// A magnet, or a link to a `.torrent` file.
pub(crate) fn is_torrent(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.starts_with("magnet:")
        || lower
            .split(['?', '#'])
            .next()
            .is_some_and(|p| p.ends_with(".torrent"))
}

/// A device around the phone, which can be there without any connection.
fn nearby(url: &str) -> bool {
    let Ok(u) = url::Url::parse(url) else {
        return false;
    };
    match u.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_private() || ip.is_loopback() || ip.is_link_local(),
        Some(url::Host::Ipv6(ip)) => {
            ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local()
        }
        Some(url::Host::Domain(name)) => !name.contains('.') || name.ends_with(".local"),
        None => false,
    }
}

/// A post, a short link or an address without a file's name: it can be a page as well as a file.
fn only_its_server_knows(url: &str) -> bool {
    !nearby(url)
        && (social::is_short(url)
            || social::reads(url)
            || !(social::is_video_page(url)
                || prism_core::categories::is_binary_file_name(
                    &prism_core::manager::name_from_url(url),
                )))
}

/// A page of a whole playlist or channel, which needs a choice of videos.
pub(crate) fn is_playlist(url: &str) -> bool {
    let Ok(u) = url::Url::parse(url) else {
        return false;
    };
    let host = u.host_str().unwrap_or("");
    let youtube = host == "youtu.be" || host.ends_with("youtube.com");
    let has = |k: &str| u.query_pairs().any(|(q, v)| q == k && !v.is_empty());
    let first = u.path_segments().and_then(|mut s| s.next()).unwrap_or("");
    youtube
        && ((u.path() == "/playlist" && has("list"))
            || first.starts_with('@')
            || matches!(first, "channel" | "c" | "user"))
}

#[uniffi::export]
impl Prism {
    /// The user put away something from [`crate::Snapshot::shares`]: a question they don't want
    /// to answer, a failure, a page they opened in Prism Browser. Shares that ended with a
    /// download are over by themselves. One that is still being read goes on; only its question
    /// won't come.
    pub fn share_done(&self, id: String) {
        let offer = self.change_inbox(|inbox| {
            let at = inbox.list.iter().position(|e| e.w.id == id)?;
            if inbox.list[at].reading.is_some() {
                inbox.list[at].w.dismissed = true;
                return None;
            }
            Some(inbox.list.remove(at).state)
        });
        if let Some(state) = offer {
            self.forget_offer(&state);
            self.no_longer_waits(vec![id]);
        }
    }

    /// "Try again" of a share that failed, or that ended as a page without a download. `None`
    /// when it's over already.
    pub async fn share_retry(self: Arc<Self>, id: String) -> Option<ShareUpdate> {
        let me = self.clone();
        self.change(async move {
            me.fresh_try(&id);
            // Not once more what the core remembers of the page.
            let pages = me.inbox.lock().get(&id).map(|e| e.urls.clone());
            for page in pages.into_iter().flatten() {
                me.core.forget_video_page(Some(&page));
            }
            Ok(me.take_share(&id, true).await)
        })
        .await
        .ok()
        .flatten()
    }
}

impl Prism {
    fn inbox_path(&self) -> PathBuf {
        self.data_dir.join("inbox.json")
    }

    /// Everything shared that isn't over, for the snapshot.
    pub(crate) fn open_shares(&self) -> Vec<ShareUpdate> {
        self.inbox.lock().updates()
    }

    /// Changes the inbox, saves it and tells the app.
    fn change_inbox<T>(&self, f: impl FnOnce(&mut Inbox) -> T) -> T {
        let out = {
            let mut inbox = self.inbox.lock();
            let out = f(&mut inbox);
            inbox.save(&self.inbox_path());
            out
        };
        self.tell_shares();
        out
    }

    /// One at a time, and each reads the inbox anew: the last the app hears is the newest.
    fn tell_shares(&self) {
        let _one = self.telling.lock();
        let (shares, queues) = {
            let inbox = self.inbox.lock();
            (inbox.updates(), inbox.expected_in())
        };
        self.core.expect_in_queues(queues);
        let waits =
            |s: &ShareUpdate| matches!(s.state, ShareState::Working | ShareState::Asking { .. });
        self.asked(shares.iter().any(waits));
        self.emit(Event::SharesChanged { shares });
    }

    /// Goes on with what was shared before the app was ended, a few at a time. Also called when
    /// the app comes back, for an inbox that couldn't be read at the start.
    pub(crate) fn resume_inbox(self: &Arc<Self>) {
        let now = chrono::Utc::now().timestamp_millis();
        let (mut together, mut alone) = (Vec::new(), Vec::new());
        let mut gave_up = false;
        let mut paused = Vec::new();
        let offline = self.offline();
        {
            let mut inbox = self.inbox.lock();
            inbox.load(&self.inbox_path());
            // Put away, and it can't be read either: nobody waits for it.
            let old = |e: &Entry| now.saturating_sub(e.w.at) > TOO_OLD.as_millis() as i64;
            let all = inbox.list.len();
            (inbox.list).retain(|e| !e.w.dismissed || (e.w.tries < TRIES && !old(e)));
            if inbox.list.len() < all {
                inbox.save(&self.inbox_path());
            }
            for e in &mut inbox.list {
                if e.state != ShareState::Working || e.reading.is_some() || e.in_line {
                    continue;
                }
                if e.w.paused {
                    if !std::mem::replace(&mut e.waits, true) {
                        paused.push(e.w.id.clone());
                    }
                    continue;
                }
                if e.waits && offline {
                    continue;
                }
                // Not thrown away: the user can try these again or put them away.
                if e.w.tries >= TRIES {
                    e.fail("Prism was closed several times while it was reading this link.");
                    gave_up = true;
                } else if old(e) && !e.waits {
                    e.fail("This link has been waiting for more than a week.");
                    gave_up = true;
                } else {
                    e.in_line = true;
                    // Twice the app ended with these. The one to blame must not take the
                    // others' tries, so they go alone and after the rest.
                    let list = if e.w.tries + 1 < TRIES {
                        &mut together
                    } else {
                        &mut alone
                    };
                    list.push(e.w.id.clone());
                }
            }
        }
        if gave_up {
            self.tell_shares();
        }
        for id in paused {
            self.show_unread(&id);
        }
        if together.is_empty() && alone.is_empty() {
            return;
        }
        tracing::info!(
            "reading {} shared links again",
            together.len() + alone.len()
        );
        let me = self.clone();
        self.handle.spawn(async move {
            let places = Arc::new(Semaphore::new(TOGETHER as usize));
            for id in together {
                let Ok(place) = places.clone().acquire_owned().await else {
                    return;
                };
                let me = me.clone();
                tokio::spawn(async move {
                    me.take_in_line(&id).await;
                    drop(place);
                });
            }
            let _rest = places.acquire_many(TOGETHER).await;
            for id in alone {
                me.take_in_line(&id).await;
            }
        });
    }

    fn offline(&self) -> bool {
        let st = self.network.lock();
        st.connection_known && !st.connection.online
    }

    /// A share can start Prism, and the system says a moment later how the phone is connected.
    async fn connection_known(&self) {
        let end = tokio::time::Instant::now() + Duration::from_secs(3);
        while !self.network.lock().connection_known && tokio::time::Instant::now() < end {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// The connection is back: the links that waited for it are read. What went wrong with the
    /// last one doesn't count, or a Wi-Fi that comes and goes would use up their patience.
    pub(crate) fn connection_back(&self) {
        for e in &mut self.inbox.lock().list {
            e.in_vain = e.in_vain.map(|_| 0);
        }
        self.read_what_waited();
    }

    /// Reads the links that wait for the connection, if there is one.
    pub(crate) fn read_what_waited(&self) {
        let waits = |e: &Entry| e.waits && !e.w.paused;
        let waits = self.inbox.lock().list.iter().any(waits);
        if waits
            && !self.offline()
            && let Some(me) = self.me.upgrade()
        {
            me.resume_inbox();
        }
    }

    /// How many links wait for the connection to be read.
    pub(crate) fn unread_links(&self) -> u32 {
        let inbox = self.inbox.lock();
        let waits = |e: &&Entry| e.waits && !e.w.paused;
        inbox.list.iter().filter(waits).count() as u32
    }

    fn is_halted(&self, id: &str) -> bool {
        self.inbox.lock().get(id).is_some_and(|e| e.halted)
    }

    /// It waited for the connection, and the last failures may still be that one's fault.
    fn is_patient(&self, id: &str) -> bool {
        let tries = self.inbox.lock().get(id).and_then(|e| e.in_vain);
        tries.is_some_and(|n| n < AGAIN.len())
    }

    /// Whether this is something shared, and only its server can say what it is: a post, a short
    /// link, an address without a file's name. As a file, a page would be "downloaded".
    fn is_unread(&self, id: &str, url: &str) -> bool {
        only_its_server_knows(url) && self.inbox.lock().get(id).is_some()
    }

    fn unread_offline(&self, id: &str, url: &str) -> bool {
        self.offline() && self.is_unread(id, url)
    }

    /// Unless the user shared or tried it again meanwhile, and it was read then.
    async fn take_in_line(self: &Arc<Self>, id: &str) {
        let waits = self.inbox.lock().get(id).is_some_and(|e| e.in_line);
        if waits {
            self.take_share(id, false).await;
        }
    }

    pub(crate) async fn share_text(
        self: &Arc<Self>,
        text: String,
        title: Option<String>,
    ) -> Result<ShareUpdate, PrismError> {
        let text = capped(&text).to_string();
        let title = title
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty());
        let (id, deleted) = self.change_inbox(|inbox| {
            // iOS hands the same link over twice when the app was ended meanwhile.
            if let Some(e) = inbox.list.iter_mut().find(|e| e.w.text == text) {
                e.w.dismissed = false;
                e.w.title = title.or(e.w.title.take());
                // The reading that still goes on has given up.
                let deleted = std::mem::take(&mut e.deleted);
                e.halted |= deleted;
                return (e.w.id.clone(), deleted);
            }
            let id = uuid::Uuid::new_v4().to_string();
            inbox.list.push(Entry::new(Waiting {
                id: id.clone(),
                text,
                title,
                at: chrono::Utc::now().timestamp_millis(),
                tries: 0,
                found: None,
                dismissed: false,
                paused: false,
                chosen: None,
            }));
            (id, false)
        });
        if deleted {
            self.show_unread(&id);
        }
        self.fresh_try(&id);
        self.take_share(&id, true).await.ok_or_else(broken)
    }

    /// The links of a list the user has just confirmed that only their servers know something
    /// about, while there is no connection: as files, pages would be "downloaded". They wait in
    /// the list as if each was shared alone ([`Self::wait_unread`]). `urls` keeps the others.
    pub(crate) fn unread_of_list(&self, urls: &mut Vec<String>) -> Vec<String> {
        if !self.offline() {
            return Vec::new();
        }
        // It is read again from the text that is kept.
        let whole = |u: &String| urls_in(u).as_slice() == std::slice::from_ref(u);
        let (unread, rest) = std::mem::take(urls)
            .into_iter()
            .partition(|u| only_its_server_knows(u) && !is_torrent(u) && whole(u));
        *urls = rest;
        unread
    }

    /// The list `batch` was confirmed: what was shared for it is over, and what
    /// [`Self::unread_of_list`] found waits in the list of downloads. One step: an app that ends
    /// in the middle forgets nothing. `offered`: all links of the list, `added`: the ones that are
    /// downloads by now. Returns the rows.
    pub(crate) fn list_answered(
        &self,
        batch: &str,
        offered: &[String],
        added: &[String],
        unread: Vec<(String, Chosen)>,
    ) -> Vec<crate::Item> {
        // The links left out were an answer too, but not about one that has a row of its own.
        let over = |e: &Entry| match e.state {
            _ if e.reading.is_some() => false,
            ShareState::Working => e.answered_by(None, added),
            _ => e.answered_by(Some(batch), offered),
        };
        if unread.is_empty() && !self.inbox.lock().list.iter().any(over) {
            return Vec::new();
        }
        let now = chrono::Utc::now().timestamp_millis();
        let (gone, rows) = self.change_inbox(|inbox| {
            let gone = inbox.list.iter().filter(|e| over(e));
            let gone: Vec<String> = gone.map(|e| e.w.id.clone()).collect();
            inbox.list.retain(|e| !over(e));
            let one = |((url, chosen), at): ((String, Chosen), i64)| {
                // It has a row, or is being read this moment: the last choice counts.
                let same = |e: &&mut Entry| e.urls.as_slice() == std::slice::from_ref(&url);
                if let Some(e) = inbox.list.iter_mut().find(same) {
                    (e.w.chosen, e.w.paused, e.w.dismissed) = (Some(chosen), false, false);
                    if e.reading.is_none() {
                        (e.waits, e.in_vain) = (true, Some(0));
                    }
                    return e.w.id.clone();
                }
                let mut e = Entry::new(Waiting {
                    id: uuid::Uuid::new_v4().to_string(),
                    text: url,
                    title: None,
                    at,
                    tries: 0,
                    found: None,
                    dismissed: false,
                    paused: false,
                    chosen: Some(chosen),
                });
                (e.waits, e.in_vain) = (true, Some(0));
                let id = e.w.id.clone();
                inbox.list.push(e);
                id
            };
            let rows: Vec<String> = unread.into_iter().zip(now..).map(one).collect();
            (gone, rows)
        });
        rows.iter().for_each(|id| _ = self.show_unread(id));
        self.no_longer_waits(gone);
        let shown = rows.iter().filter_map(|id| self.unread(id)).collect();
        // The connection may have come back since they were looked at.
        self.read_what_waited();
        shown
    }

    /// What the user chose for this link. It can change until the link is a download.
    fn chosen(&self, id: &str) -> Option<Chosen> {
        self.inbox.lock().get(id)?.w.chosen.clone()
    }

    /// How a download of a link starts. `chosen`: see [`Self::chosen`]. Its queue may be deleted
    /// by now.
    fn mode_of(&self, chosen: &Chosen) -> StartMode {
        let there = |q: &&String| self.core.queues().iter().any(|x| x.id == **q);
        match (chosen.queue.as_ref().filter(there), chosen.later) {
            (Some(queue), _) => StartMode::Queue(queue.clone()),
            (None, Some(true)) => StartMode::Later,
            (None, Some(false)) => StartMode::Now,
            (None, None) => self.start_mode(),
        }
    }

    /// Whether these downloads of a link may use mobile data, by what was chosen for it.
    fn over_mobile(&self, chosen: &Chosen) -> bool {
        chosen.over_mobile && (chosen.abroad || !self.abroad())
    }

    /// [`Self::started`] for downloads of a link the user chose something for: one started by hand
    /// doesn't wait for its queue.
    fn started_as(
        &self,
        chosen: &Chosen,
        items: Vec<prism_core::model::DownloadItem>,
    ) -> ShareState {
        if chosen.queue.is_some() && chosen.later == Some(false) {
            let ids: Vec<String> = items.iter().map(|i| i.id.clone()).collect();
            self.core.start_items(&ids);
        }
        self.started(items)
    }

    fn add_torrent_as(
        &self,
        chosen: &Chosen,
        source: prism_torrent::TorrentSource,
        name: String,
        size: Option<u64>,
    ) -> Result<prism_core::model::DownloadItem, PrismError> {
        let mode = self.mode_of(chosen);
        let over_mobile = self.over_mobile(chosen);
        // Not a byte before it is known whether it may use mobile data.
        let waits = chosen.wifi_only.is_some() || over_mobile;
        let first = if waits {
            StartMode::Later
        } else {
            mode.clone()
        };
        let folder = chosen.folder.clone();
        let added = (self.core).add_torrent(source, name, size, None, folder, None, first);
        let mut added = added.map_err(crate::error_of)?;
        let ids = [added.id.clone()];
        if let Some(on) = chosen.wifi_only {
            added = self.keep_to_wifi(&added.id, on)?;
        }
        if over_mobile {
            self.core.choose_metered(&ids);
        }
        if waits {
            match mode {
                StartMode::Now => self.core.start_items(&ids),
                StartMode::Queue(id) => self.core.assign_to_queue(&ids, Some(id)),
                StartMode::Later => {}
            }
        }
        Ok(added)
    }

    /// The user wants it: earlier failures don't count.
    fn fresh_try(&self, id: &str) {
        if let Some(e) = self.inbox.lock().get(id)
            && e.reading.is_none()
        {
            e.w.tries = 0;
            e.w.at = chrono::Utc::now().timestamp_millis();
        }
    }

    /// `asked`: the user wants it now, also when it was paused.
    fn begin_share(&self, id: &str, asked: bool) -> Turn {
        let mut inbox = self.inbox.lock();
        let Some(e) = inbox.get(id) else {
            return Turn::Gone;
        };
        if asked {
            // Who taps wants to hear at once how it went.
            (e.w.paused, e.in_vain) = (false, None);
            if let Some(chosen) = &mut e.w.chosen {
                chosen.later = Some(false);
            }
        } else if e.w.paused {
            return Turn::Gone;
        }
        if let Some(r) = &e.reading {
            return Turn::Join(r.clone());
        }
        let open = match &e.state {
            ShareState::Asking { ask } => match ask {
                Ask::File { capture } => self.core.pending_capture(&capture.id).is_some(),
                Ask::Links { batch } => self.core.pending_batch(&batch.id).is_some(),
                Ask::Video { .. } | Ask::Torrent { .. } | Ask::Model { .. } => true,
            },
            _ => false,
        };
        if open {
            return Turn::Asked(e.update());
        }
        let (tell, reading) = watch::channel(None);
        e.reading = Some(reading);
        e.in_line = false;
        e.waits = false;
        e.in_vain = e.in_vain.map(|n| n + 1);
        e.state = ShareState::Working;
        // Written down before the reading, because it may be what ends the app.
        e.w.tries += 1;
        e.w.found = None;
        let turn = Turn::Read {
            update: e.update(),
            hidden: e.w.dismissed,
            urls: e.urls.clone(),
            title: e.w.title.clone(),
            tell,
        };
        inbox.save(&self.inbox_path());
        drop(inbox);
        self.tell_shares();
        turn
    }

    /// Reads one line of the inbox, or waits for the call that does. `None`: it's over already.
    /// `asked`: see [`Self::begin_share`].
    async fn take_share(self: &Arc<Self>, id: &str, asked: bool) -> Option<ShareUpdate> {
        let (mut update, hidden, urls, title, tell) = match self.begin_share(id, asked) {
            Turn::Read {
                update,
                hidden,
                urls,
                title,
                tell,
            } => (update, hidden, urls, title, tell),
            Turn::Join(mut other) => {
                let answer = other.wait_for(Option::is_some).await.ok()?;
                return answer.clone();
            }
            Turn::Asked(update) => {
                self.emit(Event::Share {
                    update: update.clone(),
                });
                return Some(update);
            }
            Turn::Gone => return None,
        };
        let no_link = urls.is_empty();
        let url = urls.first().cloned();
        let alive = Reading::new(self);
        // Long after the tap its row tells everything. An app that waits for the answer to
        // another link would take this for it.
        let row = Seat::waited(self, id);
        let by_itself = !asked && row.is_some();
        if !hidden && !by_itself {
            self.emit(Event::Share {
                update: update.clone(),
            });
        }
        // In its own task: a link nobody expected may break the reading, not the rest.
        let me = self.clone();
        let seat = id.to_string();
        let read = tokio::spawn(async move { me.resolve(seat, urls, title).await }).await;
        update.state = read.unwrap_or_else(|_| Err(broken())).unwrap_or_else(|e| {
            let PrismError::Failed { text, fix, .. } = e;
            let url = url.clone();
            ShareState::Failed { text, fix, url }
        });
        let in_list = matches!(
            update.state,
            ShareState::Started { .. } | ShareState::Already { .. }
        );
        if update.state == ShareState::Working || (!in_list && self.is_halted(id)) {
            row.iter().for_each(Seat::stay);
            return Some(self.wait_unread(update, url, !by_itself, tell, alive));
        }
        let quiet = by_itself && !self.hidden.load(Ordering::Relaxed);
        drop(row);
        let mut paused = false;
        let dismissed = self.change_inbox(|inbox| {
            let e = inbox.get(id)?;
            paused = e.w.paused;
            let dismissed = e.w.dismissed;
            // Reading a text without a link again can't help.
            if in_list || no_link || dismissed {
                inbox.list.retain(|e| e.w.id != id);
            } else {
                e.state = update.state.clone();
                e.reading = None;
                e.w.tries = 0;
                e.w.found = match &e.state {
                    ShareState::Page { .. } => Some(Found::Page),
                    ShareState::Asking {
                        ask: Ask::Video { .. },
                    } => Some(Found::Video),
                    _ => None,
                };
            }
            Some(dismissed)
        });
        drop(alive);
        // Paused in the very moment it became a download.
        if let ShareState::Started { items } = &update.state
            && paused
        {
            let ids: Vec<String> = items.iter().map(|i| i.id.clone()).collect();
            self.core.pause_items(&ids);
        }
        if dismissed == Some(true) && !in_list {
            self.forget_offer(&update.state);
        } else if !quiet {
            self.emit(Event::Share {
                update: update.clone(),
            });
        }
        let _ = tell.send(Some(update.clone()));
        Some(update)
    }

    /// What a link leads to can't be known now. It is in the list like everything else that waits
    /// for the connection, and is read when that is back.
    fn wait_unread(
        self: &Arc<Self>,
        mut update: ShareUpdate,
        url: Option<String>,
        tell_app: bool,
        tell: watch::Sender<Option<ShareUpdate>>,
        alive: Reading,
    ) -> ShareUpdate {
        let id = update.id.clone();
        let offline = self.offline();
        let tries = self.change_inbox(|inbox| {
            let e = inbox.get(&id)?;
            if e.w.dismissed {
                inbox.list.retain(|e| e.w.id != id);
                return None;
            }
            e.state = ShareState::Working;
            e.reading = None;
            e.w.tries = 0;
            (e.waits, e.halted) = (true, false);
            let tries = e.in_vain.filter(|_| !offline).unwrap_or(0);
            e.in_vain = Some(tries);
            let now = std::time::Instant::now();
            e.tried = Some(now);
            Some((tries, now))
        });
        let wanted = tries.is_some() && self.show_unread(&id);
        if !wanted {
            self.no_longer_waits(vec![id.clone()]);
        }
        drop(alive);
        update.state = match self.unread(&id) {
            Some(item) => ShareState::Started { items: vec![item] },
            // Deleted meanwhile.
            None => ShareState::Page {
                url: url.unwrap_or_default(),
            },
        };
        if wanted && tell_app {
            let update = update.clone();
            self.emit(Event::Share { update });
        }
        let _ = tell.send(Some(update.clone()));
        // The system says when the connection is back. It can be there and not work yet.
        if let Some((tries, at)) = tries
            && !self.offline()
        {
            let me = self.clone();
            self.handle.spawn(async move {
                tokio::time::sleep(AGAIN[tries.min(AGAIN.len() - 1)]).await;
                // Read since then, it has its next try already.
                let last = me.inbox.lock().get(&id).and_then(|e| e.tried);
                if last == Some(at) {
                    me.read_what_waited();
                }
            });
        }
        update
    }

    /// The row of a link that is no download yet.
    pub(crate) fn unread(&self, id: &str) -> Option<crate::Item> {
        self.seats.lock().iter().find(|s| s.id == id).cloned()
    }

    /// Shows in the list how it is with a link that isn't read yet: it waits, it is paused, or it
    /// is being read. Whether it has a row there.
    fn show_unread(&self, id: &str) -> bool {
        let _one = self.telling.lock();
        let now = {
            let mut inbox = self.inbox.lock();
            inbox.get(id).filter(|e| !e.w.dismissed).map(|e| {
                let state = match (e.w.paused, e.waits) {
                    (true, _) => (crate::Status::Paused, None),
                    (_, true) => (crate::Status::Queued, Some(crate::Hold::Offline)),
                    _ => (crate::Status::Connecting, None),
                };
                let url = e.urls.first().cloned().unwrap_or_default();
                (state, e.waits, e.halted, url, e.w.clone())
            })
        };
        let Some(((status, hold), waits, halted, url, w)) = now else {
            return false;
        };
        let mut item = match self.unread(id) {
            Some(item) => item,
            // Also one that came back while its reading isn't over yet.
            None if waits || halted => {
                let title = w.title.filter(|_| !social::has_name(&url));
                let settings = self.core.settings();
                let new = crate::types::waiting_item(id, &url, title.as_deref(), settings);
                crate::Item {
                    added_at: w.at,
                    ..new
                }
            }
            None => return false,
        };
        let held = item.hold != hold;
        (item.status, item.hold) = (status, hold);
        if let Some(chosen) = &w.chosen {
            chosen.show_in(&mut item);
        }
        // One that is read can be a download by now, and then the list has it.
        if !waits && self.core.item(id).is_some() {
            return true;
        }
        self.show_seat(item);
        if held {
            self.emit_holds();
        }
        true
    }

    /// Puts a row for something that is no download yet into the list, or changes it.
    fn show_seat(&self, mut item: crate::Item) {
        let old = {
            let mut seats = self.seats.lock();
            let old = seats.iter().position(|s| s.id == item.id);
            let old = old.map(|at| seats.remove(at));
            if let Some(old) = &old {
                item.added_at = old.added_at;
            }
            seats.push(item.clone());
            old
        };
        let items = vec![item];
        self.emit(match old {
            Some(_) => Event::ItemsChanged { items },
            None => Event::ItemsAdded { items },
        });
    }

    /// The links in the list that aren't read yet, of `ids` or all of them.
    fn unread_of(&self, ids: Option<&[String]>) -> Vec<String> {
        let seats: Vec<String> = self.seats.lock().iter().map(|s| s.id.clone()).collect();
        let mut inbox = self.inbox.lock();
        seats
            .into_iter()
            .filter(|id| ids.is_none_or(|ids| ids.contains(id)))
            .filter(|id| self.core.item(id).is_none())
            .filter(|id| inbox.get(id).is_some_and(|e| !e.w.dismissed))
            .collect()
    }

    /// Pauses links that aren't read yet, all of them without `ids`. Returns the rest.
    pub(crate) fn pause_unread(&self, ids: Option<&[String]>) -> Vec<String> {
        let unread = self.unread_of(ids);
        if !unread.is_empty() {
            self.change_inbox(|inbox| {
                for id in &unread {
                    if let Some(e) = inbox.get(id) {
                        (e.w.paused, e.in_line) = (true, false);
                        e.halted = e.reading.is_some();
                    }
                }
            });
            unread.iter().for_each(|id| _ = self.show_unread(id));
            self.update_activity();
        }
        let mut rest = ids.map(<[String]>::to_vec).unwrap_or_default();
        rest.retain(|id| !unread.contains(id));
        rest
    }

    /// Starts links that aren't read yet, all of them without `ids`. Without a connection their
    /// rows say what they wait for.
    pub(crate) fn resume_unread(&self, ids: Option<&[String]>) {
        let unread = self.unread_of(ids);
        let running = self.running_queues();
        let asks = self.core.settings().general.show_capture_dialog;
        self.change_unread(&unread, |w| {
            // "Start all" leaves the ones that have their turn in a queue there.
            let queue = w.chosen.as_ref().and_then(|c| c.queue.as_ref());
            let in_turn = !w.paused && queue.is_some_and(|q| running.contains(q));
            // "Download later" was before this.
            if ids.is_some() || !in_turn {
                if !asks {
                    w.chosen.get_or_insert_default();
                }
                if let Some(chosen) = &mut w.chosen {
                    chosen.later = Some(false);
                }
            }
            w.paused = false;
        });
        self.read_what_waited();
    }

    /// Changes what is kept of links that aren't read yet, and shows it.
    fn change_unread(&self, ids: &[String], change: impl Fn(&mut Waiting)) {
        if ids.is_empty() {
            return;
        }
        self.change_inbox(|inbox| {
            for id in ids {
                if let Some(e) = inbox.get(id) {
                    change(&mut e.w);
                }
            }
        });
        ids.iter().for_each(|id| _ = self.show_unread(id));
        self.update_activity();
    }

    fn running_queues(&self) -> HashSet<String> {
        let queues = self.core.queues().into_iter();
        queues.filter(|q| q.running).map(|q| q.id).collect()
    }

    /// The links in the list that aren't read yet and go into this queue.
    fn unread_in(&self, queue: &str) -> Vec<String> {
        let mut ids = self.unread_of(None);
        let mut inbox = self.inbox.lock();
        ids.retain(|id| {
            let chosen = inbox.get(id).and_then(|e| e.w.chosen.as_ref());
            chosen.is_some_and(|c| c.queue.as_deref() == Some(queue))
        });
        ids
    }

    /// The links of a queue that aren't read yet when it is started: they go on with its paused
    /// downloads.
    pub(crate) fn start_unread_in(&self, queue: &str) {
        self.change_unread(&self.unread_in(queue), |w| w.paused = false);
    }

    /// The same when it is stopped: none of them starts by itself.
    pub(crate) fn stop_unread_in(&self, queue: &str) {
        for (w, ran) in &mut self.deleted_links.lock().0 {
            *ran &= w.chosen.as_ref().and_then(|c| c.queue.as_deref()) != Some(queue);
        }
        self.change_unread(&self.unread_in(queue), |w| {
            if let Some(chosen) = &mut w.chosen {
                chosen.later = Some(true);
            }
        });
    }

    /// "Move to queue" for links that aren't read yet: from now on they start with that one.
    /// `None` takes them out, and they stay as they are.
    pub(crate) fn queue_unread(&self, ids: &[String], queue: Option<&String>) {
        self.change_unread(&self.unread_of(Some(ids)), |w| {
            if let Some(queue) = queue {
                let chosen = w.chosen.get_or_insert_default();
                (chosen.queue, chosen.later) = (Some(queue.clone()), Some(true));
            } else if let Some(chosen) = &mut w.chosen {
                chosen.queue = None;
            }
        });
    }

    /// The queue is deleted. They stay in the list, as its downloads do.
    pub(crate) fn unqueue_unread(&self, queue: &str) {
        self.queue_unread(&self.unread_in(queue), None);
    }

    /// Gives a link that isn't read yet a name, a folder, or keeps it to Wi-Fi. Whether it is one.
    pub(crate) fn choose_unread(
        &self,
        id: &str,
        name: Option<String>,
        folder: Option<PathBuf>,
        wifi_only: Option<bool>,
    ) -> bool {
        let ids = self.unread_of(Some(&[id.to_string()]));
        self.change_unread(&ids, |w| {
            let chosen = w.chosen.get_or_insert_default();
            chosen.name = name.clone().or(chosen.name.take());
            chosen.folder = folder.clone().or(chosen.folder.take());
            chosen.wifi_only = wifi_only.or(chosen.wifi_only);
            chosen.over_mobile &= wifi_only != Some(true);
        });
        !ids.is_empty()
    }

    /// Before links that aren't read yet are deleted: what Undo needs to bring them back.
    pub(crate) fn keep_for_undo(&self, ids: &[String]) -> usize {
        let unread = self.unread_of(Some(ids));
        let running = self.running_queues();
        let mut inbox = self.inbox.lock();
        let links = unread.iter().filter_map(|id| {
            let e = inbox.get(id)?;
            let ran = e.expected_in().is_some_and(|q| running.contains(q));
            Some((e.w.clone(), ran))
        });
        let links: Vec<(Waiting, bool)> = links.collect();
        drop(inbox);
        let kept = links.len();
        *self.deleted_links.lock() = Deleted(links);
        kept
    }

    /// Undo for links that weren't read yet.
    pub(crate) fn restore_unread(&self, ids: &[String]) {
        let mut back = std::mem::take(&mut self.deleted_links.lock().0);
        back.retain(|(w, _)| ids.contains(&w.id));
        if back.is_empty() {
            return;
        }
        let queues = self.core.queues();
        let back = back.into_iter().map(|(mut w, ran)| {
            if let Some(chosen) = &mut w.chosen {
                let queue = queues.iter().find(|q| Some(&q.id) == chosen.queue.as_ref());
                // A queue ends with its last download, so it may be over since the deleting.
                if ran && !queue.is_some_and(|q| q.running) {
                    chosen.later = Some(false);
                }
                chosen.queue = queue.map(|q| q.id.clone());
            }
            w
        });
        let back: Vec<Waiting> = back.collect();
        let back: Vec<String> = self.change_inbox(|inbox| {
            let mut shown = Vec::new();
            for w in back {
                let id = w.id.clone();
                if let Some(e) = inbox.get(&id) {
                    // Its reading isn't over yet.
                    (e.w.dismissed, e.w.chosen) = (false, w.chosen);
                    (e.halted, e.deleted) = (true, false);
                    e.waits = e.reading.is_none();
                } else if inbox.list.iter().any(|e| e.w.text == w.text) {
                    // Shared again meanwhile.
                    continue;
                } else {
                    let mut e = Entry::new(w);
                    e.waits = true;
                    inbox.list.push(e);
                }
                shown.push(id);
            }
            shown
        });
        back.iter().for_each(|id| _ = self.show_unread(id));
        self.update_activity();
        self.read_what_waited();
    }

    /// Takes the rows of links that are over away.
    fn no_longer_waits(&self, mut ids: Vec<String>) {
        ids.retain(|id| self.seat_taken(id));
        if !ids.is_empty() {
            self.emit(Event::ItemsRemoved { ids });
        }
        self.update_activity();
    }

    /// Nobody will answer the question any more.
    fn forget_offer(&self, state: &ShareState) {
        match state {
            ShareState::Asking {
                ask: Ask::File { capture },
            } => self.core.cancel_capture(&capture.id),
            ShareState::Asking {
                ask: Ask::Links { batch },
            } => self.core.cancel_batch(&batch.id),
            _ => {}
        }
    }

    /// A download was made from `offer` (a capture or a batch) or from `urls`: what was shared
    /// for it is over.
    pub(crate) fn shares_answered(&self, offer: Option<&str>, urls: &[String]) {
        // The ones being read find the download in the list by themselves.
        let over = |e: &Entry| e.reading.is_none() && e.answered_by(offer, urls);
        let ids: Vec<String> = {
            let inbox = self.inbox.lock();
            let over = inbox.list.iter().filter(|e| over(e));
            over.map(|e| e.w.id.clone()).collect()
        };
        if !ids.is_empty() {
            self.change_inbox(|inbox| inbox.list.retain(|e| !over(e)));
            self.no_longer_waits(ids);
        }
    }

    /// The same for a model, whose page has more than one address.
    pub(crate) fn model_answered(&self, id: &str) {
        let endpoint = prism_core::huggingface::endpoint(&self.core.settings().hugging_face);
        let same = |u: &&String| {
            matches!(
                prism_core::huggingface::parse(u, &endpoint),
                Some(prism_core::huggingface::Link::Repo(r)) if r.id == id
            )
        };
        let urls: Vec<String> = {
            let inbox = self.inbox.lock();
            let all = inbox.list.iter().flat_map(|e| &e.urls);
            all.filter(same).cloned().collect()
        };
        self.shares_answered(None, &urls);
    }

    /// Whether something shared still asks about this capture or batch: closing the sheet isn't
    /// an answer, the user can open it again.
    pub(crate) fn asked_by_share(&self, offer: &str) -> bool {
        let inbox = self.inbox.lock();
        inbox.list.iter().any(|e| match &e.state {
            ShareState::Asking { ask } => match ask {
                Ask::File { capture } => capture.id == offer,
                Ask::Links { batch } => batch.id == offer,
                _ => false,
            },
            _ => false,
        })
    }

    /// Confirming failed (a full disk) and the core forgot the offer: the link is read again, so
    /// the question comes back alive.
    pub(crate) fn revive_shares(self: &Arc<Self>) {
        let dead: Vec<String> = {
            let inbox = self.inbox.lock();
            let gone = |e: &&Entry| match &e.state {
                ShareState::Asking {
                    ask: Ask::File { capture },
                } => self.core.pending_capture(&capture.id).is_none(),
                ShareState::Asking {
                    ask: Ask::Links { batch },
                } => self.core.pending_batch(&batch.id).is_none(),
                _ => false,
            };
            inbox
                .list
                .iter()
                .filter(gone)
                .map(|e| e.w.id.clone())
                .collect()
        };
        for id in dead {
            let me = self.clone();
            self.handle
                .spawn(async move { me.take_share(&id, false).await });
        }
    }

    async fn resolve(
        self: &Arc<Self>,
        id: String,
        urls: Vec<String>,
        title: Option<String>,
    ) -> Result<ShareState, PrismError> {
        #[cfg(test)]
        assert!(!urls.iter().any(|u| u.contains("panic.test")), "as asked");
        let urls = social::meant(urls);
        match urls.len() {
            // Shared, pasted or typed.
            0 => Err(fail("There is no link in this text.", Fix::None)),
            1 => {
                let url = urls.into_iter().next().unwrap_or_default();
                self.open_link(id, url, title, None, false).await
            }
            _ => {
                let entries = urls
                    .into_iter()
                    .map(|url| BatchEntry {
                        url,
                        ..Default::default()
                    })
                    .collect();
                Ok(ShareState::Asking {
                    ask: Ask::Links {
                        batch: self
                            .core
                            .open_batch("Links from text".into(), None, entries)
                            .into(),
                    },
                })
            }
        }
    }

    fn start_mode(&self) -> StartMode {
        if self.core.settings().downloads.auto_start {
            StartMode::Now
        } else {
            StartMode::Later
        }
    }

    /// One address: the right kind of download, or the question it needs. `session`: the tab of
    /// Prism Browser it comes from. `id`: the one the download gets, new for every link.
    /// `torrents_ask`: see [`Prism::open_from_page`].
    pub(crate) async fn open_link(
        self: &Arc<Self>,
        id: String,
        url: String,
        title: Option<String>,
        session: Option<crate::types::WebSession>,
        torrents_ask: bool,
    ) -> Result<ShareState, PrismError> {
        // The app ended right after it had become a download.
        if let Some(item) = self.core.item(&id).filter(|i| !i.trashed) {
            return Ok(self.started(vec![item]));
        }
        let mut url = social::clean(&url);
        let chosen = self.chosen(&id);
        let ask = self.core.settings().general.show_capture_dialog && chosen.is_none();
        let chosen = chosen.unwrap_or_default();
        let private = session.as_ref().is_some_and(|s| s.private);
        // An app that shares its own post gives it a title like "Watch this video". The site's
        // name says more until the post is read.
        let title = title.filter(|_| session.is_some() || !social::has_name(&url));
        let mut seat = None;
        if social::is_short(&url) && self.listed(&[&url], &chosen).is_none() {
            if self.unread_offline(&id, &url) {
                return Ok(ShareState::Working);
            }
            seat = (!ask).then(|| Seat::take(self, &id, &url, &title, private));
            url = self.follow_short(&url).await;
        }
        // Held until the link is in the list or a question: a second call finds it there.
        let _one = self.opening.one(&url).await;
        let settings = self.core.settings();
        if let Some(listed) = self.listed(&[&url], &chosen) {
            return Ok(listed);
        }
        if is_torrent(&url) {
            if ask {
                return Ok(ShareState::Asking {
                    ask: Ask::Torrent { source: url },
                });
            }
            let source = prism_torrent::TorrentSource::Url(url.clone());
            let chosen = self.chosen(&id).unwrap_or_default();
            let item = self.add_torrent_as(&chosen, source, torrent_name(&url), None)?;
            return Ok(self.started_as(&chosen, vec![item]));
        }
        if let Some(prism_core::huggingface::Link::Repo(_)) = prism_core::huggingface::parse(
            &url,
            &prism_core::huggingface::endpoint(&settings.hugging_face),
        ) && url.contains("://")
        {
            return Ok(ShareState::Asking {
                ask: Ask::Model { source: url },
            });
        }
        if seat.as_ref().is_some_and(|s| !s.wanted()) {
            return Ok(ShareState::Page { url });
        }
        if let Some(no) = social::photo_for_members(&url) {
            return Err(no);
        }
        if self.unread_offline(&id, &url) {
            let waits = Ok(ShareState::Working);
            return self.or_waits(&id, waits, seat.as_ref()).await;
        }
        if social::reads(&url) {
            seat = seat.or_else(|| Some(Seat::take(self, &id, &url, &title, private)));
            let post = self.open_post(&id, url, title, session, ask, seat.as_ref());
            return self.or_waits(&id, post.await, seat.as_ref()).await;
        }
        if social::is_video_page(&url) {
            if ask || is_playlist(&url) {
                return Ok(ShareState::Asking {
                    ask: Ask::Video { page_url: url },
                });
            }
            return self.add_video_now(id, url, title, session.as_ref());
        }
        if !ask && seat.is_none() {
            seat = Some(Seat::take(self, &id, &url, &title, private));
        }
        let asks = (ask, torrents_ask);
        let file = self.open_file(&id, url, title, session, asks, seat.as_ref());
        self.or_waits(&id, file.await, seat.as_ref()).await
    }

    /// `read`, or [`ShareState::Working`] for something shared that waits for the connection. That
    /// can also be lost while a site is asked.
    async fn or_waits(
        &self,
        id: &str,
        read: Result<ShareState, PrismError>,
        seat: Option<&Seat>,
    ) -> Result<ShareState, PrismError> {
        let failed = matches!(
            read,
            Err(PrismError::Failed {
                fix: Fix::Retry,
                ..
            })
        );
        let far = |e: &mut Entry| e.urls.first().is_some_and(|u| !nearby(u));
        let mut lost = failed && self.inbox.lock().get(id).is_some_and(far);
        if lost {
            self.connection_known().await;
            lost = self.offline() || self.is_patient(id);
        }
        if !lost && !matches!(read, Ok(ShareState::Working)) {
            return read;
        }
        if let Some(seat) = seat {
            seat.stay();
        }
        Ok(ShareState::Working)
    }

    /// What to ask about a torrent a page leads to. Its file is read here, with the page's sign-in,
    /// which the sheet doesn't have. `None`: it is no torrent, or it is in the list.
    pub(crate) async fn torrent_of_page(
        self: &Arc<Self>,
        url: &str,
        session: Option<&crate::types::WebSession>,
    ) -> Option<ShareState> {
        if !is_torrent(url) || self.core.already_listed(url).is_some() {
            return None;
        }
        let ask = |source: String| ShareState::Asking {
            ask: Ask::Torrent { source },
        };
        if url.trim().to_ascii_lowercase().starts_with("magnet:") {
            return Some(ask(url.into()));
        }
        let n = Self::new_item(url.into(), session.cloned());
        let bytes = match self.core.torrent_behind(&n).await {
            Ok(Some(bytes)) => bytes,
            Ok(None) => return Some(ShareState::Page { url: url.into() }),
            // The sheet asks once more, and says what is wrong.
            Err(e) => {
                tracing::info!("a page's torrent isn't here: {e:#}");
                return Some(ask(url.into()));
            }
        };
        let dir = self.cache_dir.join("torrents");
        let kept = self.blocking(move || keep_torrent(&dir, &bytes).map_err(crate::error_of));
        Some(ask(match kept.await {
            Ok(path) => path,
            Err(_) => url.into(),
        }))
    }

    /// The torrent a server gave for an address that doesn't say so ("download.php?id=5"), read
    /// with the page's sign-in. `None`: it is no whole torrent, only a file.
    async fn torrent_behind(
        self: &Arc<Self>,
        url: &str,
        session: Option<&crate::types::WebSession>,
        ask: bool,
        seat: Option<&Seat>,
        id: &str,
    ) -> Option<ShareState> {
        use prism_torrent::TorrentSource;
        let n = Self::new_item(url.into(), session.cloned());
        let bytes = self.core.torrent_behind(&n).await.ok()??;
        let source = TorrentSource::File(bytes.clone());
        let meta = source.file_layout()?;
        if seat.is_some_and(|s| !s.wanted()) {
            return None;
        }
        let chosen = self.chosen(id).unwrap_or_default();
        // Its address in the list is not this one: a second tap has to find it all the same.
        let listed = self.listed_torrent(&meta.info_hash);
        if let Some(listed) = listed.and_then(|id| self.here(&id, &chosen)) {
            return Some(listed);
        }
        if ask {
            let source = match session {
                // The question can wait for days, longer than a kept file.
                None => url.into(),
                Some(_) => {
                    let dir = self.cache_dir.join("torrents");
                    let keep = move || keep_torrent(&dir, &bytes).map_err(crate::error_of);
                    self.blocking(keep).await.ok()?
                }
            };
            return Some(ShareState::Asking {
                ask: Ask::Torrent { source },
            });
        }
        let size = Some(meta.total_size);
        let added = self.add_torrent_as(&chosen, source, meta.name, size);
        Some(self.started_as(&chosen, vec![added.ok()?]))
    }

    /// A public post: everything in it comes into the list. Videos that yt-dlp reads better are
    /// left to it.
    async fn open_post(
        self: &Arc<Self>,
        id: &str,
        url: String,
        title: Option<String>,
        session: Option<crate::types::WebSession>,
        ask: bool,
        seat: Option<&Seat>,
    ) -> Result<ShareState, PrismError> {
        let cookies = session.as_ref().and_then(|s| s.cookies.as_deref());
        let post = self.read_post(&url, cookies.unwrap_or("")).await;
        if seat.is_some_and(|s| !s.wanted()) {
            return Ok(ShareState::Page { url });
        }
        let mut post = post.map_err(|no| no.error(&url))?;
        if post.for_yt_dlp && ask {
            return Ok(ShareState::Asking {
                ask: Ask::Video { page_url: url },
            });
        }
        if post.for_yt_dlp {
            return self.add_video_now(id.into(), url, title, session.as_ref());
        }
        if post.media.is_empty() {
            return Err(PrismError::Failed {
                text: Text::new("There is no video or photo in this post."),
                detail: None,
                fix: Fix::OpenBrowser,
            });
        }
        let chosen = self.chosen(id).unwrap_or_default();
        if let Some(name) = &chosen.name {
            let media = prism_core::categories::is_binary_file_name(name);
            let stem = Path::new(name).file_stem().filter(|_| media);
            post.title = stem.map_or(name.clone(), |s| s.to_string_lossy().into_owned());
        }
        let over_mobile = self.over_mobile(&chosen);
        let items = (0..post.media.len())
            .map(|at| NewItem {
                id: (at == 0).then(|| id.to_string()),
                url: post.media[at].url.clone(),
                file_name: Some(post.file_name(at)),
                referer: Some(url.clone()),
                conflict: Some(prism_core::settings::ConflictAction::Rename),
                save_dir: chosen.folder.clone(),
                wifi_only: chosen.wifi_only,
                over_mobile,
                ..Default::default()
            })
            .collect();
        let added = self
            .core
            .add_items(items, self.mode_of(&chosen))
            .map_err(crate::error_of)?;
        Ok(self.started_as(&chosen, added))
    }

    /// What to do with addresses the list knows already: an unfinished download goes on, a
    /// finished one is there. `None`: they are new, or the finished file is gone. What was
    /// `chosen` for the link counts for it, too: for later nothing goes on, and it can go into a queue.
    fn listed(&self, urls: &[&str], chosen: &Chosen) -> Option<ShareState> {
        let id = urls.iter().find_map(|u| self.core.already_listed(u))?;
        self.here(&id, chosen)
    }

    /// See [`Self::listed`].
    fn here(&self, id: &str, chosen: &Chosen) -> Option<ShareState> {
        let item = self.core.item(id)?;
        if item.trashed {
            return None;
        }
        if !item.status.is_finished() {
            // Sharing it again means "I want it".
            let ids = [id.to_string()];
            if chosen.later != Some(true) {
                self.wanted_now(&ids);
                self.core.start_items(&ids);
            } else if let StartMode::Queue(queue) = self.mode_of(chosen) {
                // One that runs already stays as it is.
                if !item.status.is_active() {
                    self.core.assign_to_queue(&ids, Some(queue));
                }
            }
        } else if !item.path().exists() {
            return None;
        }
        Some(ShareState::Already {
            item: self.item_view(id).unwrap_or_else(|| self.view(&item, None)),
        })
    }

    /// A video with the settings' quality, in the list before its page is read.
    pub(crate) fn add_video_now(
        &self,
        id: String,
        url: String,
        title: Option<String>,
        session: Option<&crate::types::WebSession>,
    ) -> Result<ShareState, PrismError> {
        let chosen = self.chosen(&id).unwrap_or_default();
        let items = self
            .core
            .confirm_video(VideoDecision {
                item_id: Some(id),
                page_url: url,
                choice: Value::Null,
                options: serde_json::json!({}),
                title,
                mode: self.mode_of(&chosen),
                file_name: chosen.name.clone(),
                save_dir: chosen.folder.clone(),
                wifi_only: chosen.wifi_only,
                over_mobile: self.over_mobile(&chosen),
                context: session.map(|s| {
                    serde_json::json!({"cookies": s.cookies, "userAgent": s.user_agent, "referer": s.referer})
                }),
                ..Default::default()
            })
            .map_err(crate::error_of)?;
        Ok(self.started_as(&chosen, items))
    }

    async fn open_file(
        self: &Arc<Self>,
        item_id: &str,
        url: String,
        title: Option<String>,
        session: Option<crate::types::WebSession>,
        (ask, torrents_ask): (bool, bool),
        seat: Option<&Seat>,
    ) -> Result<ShareState, PrismError> {
        let s = session.clone().unwrap_or_default();
        // A stream's address says nothing ("master.m3u8"); the page it is on has a name for it.
        let stream = matches!(
            prism_core::model::ItemKind::from_url(&url),
            prism_core::model::ItemKind::Hls | prism_core::model::ItemKind::Dash
        );
        let named = title.as_deref().map(str::trim);
        let named = named.filter(|t| stream && session.is_some() && !t.is_empty());
        let mut news = self.core.subscribe();
        let capture = self.core.capture(
            NewItem {
                url: url.clone(),
                cookies: s.cookies,
                user_agent: s.user_agent,
                referer: s.referer,
                file_name: named.map(|t| format!("{}.mp4", t.replace(['/', '\\'], "_"))),
                ..Default::default()
            },
            CaptureSource::Manual,
        );
        let id = capture.id.clone();
        if !ask {
            self.core.capture_at_once(&id);
        }
        // Offline there is nothing to wait for: the row says at once what it waits for.
        let limit = match self.offline() && !nearby(&url) {
            true => Duration::ZERO,
            false => PROBE_LIMIT,
        };
        let probed = tokio::time::timeout(limit, async {
            loop {
                match self.core.pending_capture(&id) {
                    // The core says when it knows more. A missed event is as good as any.
                    Some(c) if c.probing => {
                        if let Err(RecvError::Closed) = news.recv().await {
                            return None;
                        }
                    }
                    other => return other,
                }
            }
        })
        .await
        .unwrap_or_else(|_| self.core.pending_capture(&id));
        let info = probed.unwrap_or(capture);
        let page = info
            .mime
            .as_deref()
            .is_some_and(|m| m.starts_with("text/html") || m.starts_with("application/xhtml"));
        let torrent = match self.core.capture_is_torrent(&id) {
            true => {
                let ask = ask || torrents_ask;
                self.torrent_behind(&url, session.as_ref(), ask, seat, item_id)
                    .await
            }
            false => None,
        };
        if seat.is_some_and(|s| !s.wanted()) {
            self.core.cancel_capture(&id);
            return Ok(ShareState::Page { url });
        }
        if let Some(state) = torrent {
            self.core.cancel_capture(&id);
            return Ok(state);
        }
        if page {
            self.core.cancel_capture(&id);
            return self
                .open_page(item_id, url, title, session, ask, seat)
                .await;
        }
        // The capture knows more addresses of the file: where the link leads, and for a file's
        // page on Hugging Face the file itself. The list may have come to it meanwhile, too.
        let mut known = vec![url.as_str(), info.url.as_str()];
        known.extend(info.final_url.as_deref());
        let chosen = self.chosen(item_id).unwrap_or_default();
        if let Some(listed) = self.listed(&known, &chosen) {
            self.core.cancel_capture(&id);
            return Ok(listed);
        }
        if info.mime.is_none() {
            self.connection_known().await;
            let late = info.probe_error.is_some() && self.is_patient(item_id);
            if (late || self.offline()) && self.is_unread(item_id, &url) {
                self.core.cancel_capture(&id);
                return Ok(ShareState::Working);
            }
        }
        let categorized = info.category != "other";
        let skip = self.core.settings().general.skip_dialog_for_categorized && categorized;
        if info.needs_auth || (ask && !skip) {
            return Ok(ShareState::Asking {
                ask: Ask::File {
                    capture: info.into(),
                },
            });
        }
        // A server that hasn't said what the file is does it when the download starts. Until then its
        // name stays as it was chosen, without an extension.
        let named = chosen.name_for(&info.file_name);
        let silent = info.mime.is_none() && (info.probing || info.probe_error.is_some());
        let untyped =
            silent && (named.as_deref()).is_some_and(prism_core::categories::says_nothing);
        // An address that didn't answer goes into the list too: it says why there, and goes on
        // once the connection is back.
        let decision = prism_core::manager::CaptureDecision {
            id,
            item_id: Some(item_id.into()),
            mode: self.mode_of(&chosen),
            file_name: if untyped { chosen.name.clone() } else { named },
            untyped,
            save_dir: chosen.folder.clone(),
            wifi_only: chosen.wifi_only,
            over_mobile: self.over_mobile(&chosen),
            ..Default::default()
        };
        let item = self
            .core
            .confirm_capture(decision)
            .map_err(crate::error_of)?;
        Ok(self.started_as(&chosen, vec![item]))
    }

    /// A web page: a video on it, or Prism Browser.
    async fn open_page(
        self: &Arc<Self>,
        item_id: &str,
        url: String,
        title: Option<String>,
        session: Option<crate::types::WebSession>,
        ask: bool,
        seat: Option<&Seat>,
    ) -> Result<ShareState, PrismError> {
        let ctx = session.clone().unwrap_or_default();
        let probe = tokio::time::timeout(
            PAGE_LIMIT,
            self.core.probe_video(
                &url,
                prism_video::RequestContext {
                    cookies: ctx.cookies,
                    user_agent: ctx.user_agent,
                    referer: ctx.referer,
                    ..Default::default()
                },
            ),
        )
        .await;
        let probe = match probe {
            Ok(Ok(probe)) => probe,
            // "Nothing to download here" would be wrong about a site that doesn't answer now.
            Ok(Err(e)) => match social::NoPage::from_yt_dlp(&format!("{e:#}")) {
                Some(no) => return Err(no.error(&url)),
                None => return Ok(ShareState::Page { url }),
            },
            Err(_) => return Err(social::NoPage::Late.error(&url)),
        };
        if seat.is_some_and(|s| !s.wanted()) {
            return Ok(ShareState::Page { url });
        }
        let some = |key: &str| {
            probe
                .get(key)
                .and_then(Value::as_array)
                .is_some_and(|a| !a.is_empty())
        };
        if probe.get("kind").and_then(Value::as_str) == Some("playlist") {
            return Ok(if some("entries") {
                ShareState::Asking {
                    ask: Ask::Video { page_url: url },
                }
            } else {
                ShareState::Page { url }
            });
        }
        if !some("choices") {
            return Ok(ShareState::Page { url });
        }
        if ask {
            return Ok(ShareState::Asking {
                ask: Ask::Video { page_url: url },
            });
        }
        let title = probe
            .get("title")
            .and_then(Value::as_str)
            .map(String::from)
            .or(title);
        // Reading a page takes long enough for the user to add it by hand.
        let chosen = self.chosen(item_id).unwrap_or_default();
        if let Some(listed) = self.listed(&[&url], &chosen) {
            return Ok(listed);
        }
        self.add_video_now(item_id.into(), url, title, session.as_ref())
    }

    /// Whether the list showed this id as a [`Seat`]. From now on it doesn't.
    pub(crate) fn seat_taken(&self, id: &str) -> bool {
        let mut seats = self.seats.lock();
        let before = seats.len();
        seats.retain(|s| s.id != id);
        seats.len() < before
    }

    /// The user deleted or stopped downloads: the ones that aren't any yet won't be. Returns the
    /// rest.
    pub(crate) fn give_up_seats(&self, ids: Vec<String>) -> Vec<String> {
        // One that has just become a download is one, also when the list hasn't heard of it yet.
        let seat = |id: &String| self.core.item(id).is_none() && self.seat_taken(id);
        let (seats, rest): (Vec<_>, Vec<_>) = ids.into_iter().partition(seat);
        if !seats.is_empty() {
            for id in &seats {
                if let Some(tapped) = self.tapped.lock().get_mut(id) {
                    *tapped = Tapped::Deleted;
                }
                self.share_done(id.clone());
                if let Some(e) = self.inbox.lock().get(id) {
                    e.deleted = e.reading.is_some();
                }
            }
            self.emit(Event::ItemsRemoved { ids: seats });
        }
        rest
    }

    /// Pauses links from Prism Browser that are being opened, all of them without `ids`, or lets them
    /// go on. They stay in the list. Returns the rest.
    pub(crate) fn pause_tapped(&self, ids: Option<&[String]>, pause: bool) -> Vec<String> {
        let _one = self.telling.lock();
        let mut seats = self.seats.lock().clone();
        seats.retain(|s| ids.is_none_or(|ids| ids.contains(&s.id)));
        let mut rest = ids.map(<[String]>::to_vec).unwrap_or_default();
        for mut seat in seats {
            if self.core.item(&seat.id).is_some() {
                continue;
            }
            let (tapped, status) = match pause {
                true => (Tapped::Paused, crate::Status::Paused),
                false => (Tapped::Wanted, crate::Status::Connecting),
            };
            match self.tapped.lock().get_mut(&seat.id) {
                Some(now) => *now = tapped,
                None => continue,
            }
            rest.retain(|id| *id != seat.id);
            seat.status = status;
            self.show_seat(seat);
        }
        rest
    }

    /// The end of a link from Prism Browser: `state`, after what the user did with its row meanwhile.
    pub(crate) async fn tap_over(
        &self,
        id: &str,
        state: Result<ShareState, PrismError>,
    ) -> Result<ShareState, PrismError> {
        let did = {
            let _one = self.telling.lock();
            let did = self.tapped.lock().remove(id);
            // Its row may have been shown once more just after it became a download.
            if did == Some(Tapped::Paused) && self.core.item(id).is_some() {
                self.seat_taken(id);
            }
            did
        };
        let made: Vec<String> = match &state {
            Ok(ShareState::Started { items }) => items.iter().map(|i| i.id.clone()).collect(),
            _ => Vec::new(),
        };
        match did {
            Some(Tapped::Paused) if !made.is_empty() => self.core.pause_items(&made),
            Some(Tapped::Deleted) => {
                // Nothing to say about it any more: the user took it away.
                if !made.is_empty() {
                    let gone = self.core.delete_items(&made, true, true).await;
                    gone.map_err(crate::error_of)?;
                }
                if let Ok(state) = &state {
                    self.forget_offer(state);
                }
                return Ok(ShareState::Working);
            }
            _ => {}
        }
        state
    }

    pub(crate) fn started(&self, items: Vec<prism_core::model::DownloadItem>) -> ShareState {
        ShareState::Started {
            items: items
                .iter()
                .map(|i| self.item_view(&i.id).unwrap_or_else(|| self.view(i, None)))
                .collect(),
        }
    }
}

/// Puts a page's `.torrent` file where the question about it finds it, also after a restart of the
/// app. The ones of questions long over go.
fn keep_torrent(dir: &Path, bytes: &[u8]) -> std::io::Result<String> {
    const OVER: Duration = Duration::from_secs(3600);
    std::fs::create_dir_all(dir)?;
    for old in std::fs::read_dir(dir)?.flatten() {
        let age = old.metadata().and_then(|m| m.modified());
        if age.is_ok_and(|t| t.elapsed().is_ok_and(|e| e > OVER)) {
            let _ = std::fs::remove_file(old.path());
        }
    }
    let path = dir.join(format!("{}.torrent", uuid::Uuid::new_v4().simple()));
    std::fs::write(&path, bytes)?;
    Ok(path_text(&path))
}

/// A magnet's own name, or the `.torrent` file's.
pub(crate) fn torrent_name(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|u| {
            if u.scheme() == "magnet" {
                u.query_pairs()
                    .find(|(k, _)| k == "dn")
                    .map(|(_, v)| v.into_owned())
            } else {
                u.path_segments().and_then(|mut s| {
                    s.next_back()
                        .map(|n| n.trim_end_matches(".torrent").to_string())
                })
            }
        })
        .filter(|n| !n.trim().is_empty())
        .map(|n| prism_core::manager::sanitize_name(&n))
        .unwrap_or_else(|| "Torrent".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_broken_reading_does_not_keep_the_phone_awake() {
        let dir = tempfile::tempdir().unwrap();
        let prism = crate::started(dir.path());
        let awake = || prism.snapshot().activity.needs_background;
        let reading = Reading::new(&prism);
        assert!(awake());
        let broke = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _reading = reading;
            panic!("a link nobody expected");
        }));
        assert!(broke.is_err());
        assert!(!awake());
        prism.shutdown();
    }

    #[test]
    fn links_come_out_of_sentences() {
        assert_eq!(
            urls_in("Koukni na „Sintel“ https://youtu.be/eRsGyueVLvQ?si=abc_1."),
            ["https://youtu.be/eRsGyueVLvQ?si=abc_1"]
        );
        assert_eq!(
            urls_in("(viz https://cs.wikipedia.org/wiki/Prism_(optika)), dík"),
            ["https://cs.wikipedia.org/wiki/Prism_(optika)"]
        );
        assert_eq!(
            urls_in("magnet:?xt=urn:btih:abc&dn=x\nhttps://a.cz/b.zip https://a.cz/b.zip"),
            ["magnet:?xt=urn:btih:abc&dn=x", "https://a.cz/b.zip"]
        );
        assert_eq!(
            urls_in("example.com/file.zip"),
            ["https://example.com/file.zip"]
        );
        assert!(urls_in("nic tu není").is_empty());
        assert!(urls_in("jan@example.com").is_empty());
        assert!(urls_in("3.14").is_empty());
        assert!(urls_in("https://").is_empty());
    }

    /// Somebody with a NAS or a router at home types its address as the browser shows it.
    #[test]
    fn addresses_at_home_are_links_too() {
        for (typed, link) in [
            (
                "10.0.2.2:8162/file/a.zip?size=9M",
                "http://10.0.2.2:8162/file/a.zip?size=9M",
            ),
            (" 192.168.1.1/a.zip\n", "http://192.168.1.1/a.zip"),
            ("192.168.1.20:5000", "http://192.168.1.20:5000"),
            ("192.168.1.20:443/a", "https://192.168.1.20:443/a"),
            ("[fe80::1]:8080/a.zip", "http://[fe80::1]:8080/a.zip"),
            ("[::1]/a.zip", "http://[::1]/a.zip"),
            ("nas:5000", "http://nas:5000"),
            ("my-nas:5000/v/a.mkv", "http://my-nas:5000/v/a.mkv"),
            ("nas.local:5000/a.mkv", "http://nas.local:5000/a.mkv"),
            ("example.com:8443/a.zip", "https://example.com:8443/a.zip"),
            ("example.com/@me/a.zip", "https://example.com/@me/a.zip"),
        ] {
            assert_eq!(urls_in(typed), [link], "{typed}");
        }
        for text in [
            "192.168.1.1",
            "1.2.3",
            "1.2.3.4.5/a",
            "300.1.1.1/a",
            "10.0.2.2:99999/a",
            "[::1]",
            "[nic]:80/a",
            "nas",
            "nas/a.zip",
            "tel:112",
            "Kapitola:3",
            "12:30",
            "me@10.0.0.2:80/a",
            "mailto:jan@example.com",
            "javascript:alert(1)",
        ] {
            assert!(urls_in(text).is_empty(), "{text}: {:?}", urls_in(text));
        }
    }

    /// Counting the brackets again for each one taken off took minutes here.
    #[test]
    fn a_text_of_brackets_is_read_at_once() {
        let start = std::time::Instant::now();
        let many = format!("https://a.b/{}", ")".repeat(200_000));
        assert_eq!(urls_in(&many), ["https://a.b/"]);
        let mixed = format!("https://a.b/((x{}", "]).".repeat(80_000));
        // The last two belong to the ones opened inside.
        assert_eq!(urls_in(&mixed), ["https://a.b/((x]).])"]);
        let links: String = (0..20_000).map(|n| format!("http://a.cz/{n} ")).collect();
        assert_eq!(urls_in(&links).len(), MOST_LINKS);
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_long_text_is_cut_between_links() {
        let text = format!(
            "{} https://a.cz/{}",
            "ž".repeat(MOST_TEXT / 2 - 10),
            "x".repeat(99)
        );
        assert!(!capped(&text).contains("https"));
        assert!(capped(&"ž".repeat(MOST_TEXT)).len() <= MOST_TEXT);
        assert_eq!(capped("https://a.cz/x y"), "https://a.cz/x y");
    }

    const GOOD: &str = r#"{"id":"1","text":"https://a.cz/1","at":5,"tries":1}"#;

    #[test]
    fn one_damaged_line_costs_only_itself() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("inbox.json");
        let saved = format!(r#"[{GOOD},{{"id":7}},{{"id":"2","text":"https://a.cz/2","at":6}}]"#);
        std::fs::write(&file, &saved).unwrap();
        let mut i = Inbox::default();
        i.load(&file);
        let ids: Vec<_> = i.list.iter().map(|e| e.w.id.as_str()).collect();
        assert_eq!(ids, ["1", "2"]);
        let aside = dir.path().join("inbox.json.bad");
        assert_eq!(std::fs::read_to_string(&aside).unwrap(), saved);
        // Nothing readable at all.
        std::fs::write(&file, "[{\"id\"").unwrap();
        let mut i = Inbox::default();
        i.load(&file);
        assert!(i.read && i.list.is_empty());
        assert_eq!(std::fs::read_to_string(&aside).unwrap(), saved);
        assert!(dir.path().join("inbox.json.bad2").exists());
    }

    /// Here a folder stands for a file the system doesn't let the app read right now.
    #[test]
    fn an_inbox_that_cannot_be_read_now_is_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("inbox.json");
        std::fs::create_dir(&file).unwrap();
        let mut i = Inbox::default();
        let new = Waiting {
            id: "3".into(),
            text: "https://a.cz/3".into(),
            title: None,
            at: 7,
            tries: 0,
            found: None,
            dismissed: false,
            paused: false,
            chosen: None,
        };
        i.load(&file);
        i.list.push(Entry::new(new));
        i.save(&file);
        assert!(file.is_dir());
        std::fs::remove_dir(&file).unwrap();
        std::fs::write(&file, format!("[{GOOD}]")).unwrap();
        i.save(&file);
        let (saved, whole) = parse(&std::fs::read(&file).unwrap());
        assert!(whole);
        let ids: Vec<_> = saved.iter().map(|w| w.id.as_str()).collect();
        assert_eq!(ids, ["1", "3"]);
    }

    /// A page is read once: what it showed waits for the user over any number of starts.
    #[test]
    fn what_a_page_showed_is_remembered() {
        let dir = tempfile::tempdir().unwrap();
        let prism = crate::browser::tests::start(dir.path());
        let server = prism.handle.block_on(prism_testserver::TestServer::start(
            prism_testserver::ServerConfig::default(),
        ));
        let server = server.unwrap();
        crate::play::tests::no_tools(dir.path());
        let ytdlp = crate::play::tests::stand_in(dir.path(), &serde_json::json!({}));
        let page = serde_json::json!({"video": {"ytdlpPath": ytdlp, "autoUpdate": false}});
        prism.core.update_settings(&page).unwrap();
        let url = server.url("/file/article?type=text/html&size=2K");
        let share = prism.clone().share(url.clone(), None);
        let read = prism.handle.block_on(share).unwrap();
        assert_eq!(read.state, ShareState::Page { url });
        let asked = server.stats().total_requests();
        let runs = || std::fs::read_to_string(dir.path().join("runs.txt")).unwrap();
        let before = runs();
        let mut other = Inbox::default();
        other.load(&prism.inbox_path());
        assert_eq!(other.updates(), std::slice::from_ref(&read));
        // The next start.
        *prism.inbox.lock() = Inbox::default();
        prism.resume_inbox();
        assert_eq!(prism.open_shares(), std::slice::from_ref(&read));
        assert!(prism.inbox.lock().list.iter().all(|e| !e.in_line));
        // "Try again" reads it, of course.
        let again = prism.clone().share_retry(read.id.clone());
        assert_eq!(prism.handle.block_on(again), Some(read));
        assert!(server.stats().total_requests() > asked && runs() > before);
        prism.shutdown();
    }

    #[test]
    fn a_reading_that_breaks_costs_only_itself() {
        let dir = tempfile::tempdir().unwrap();
        let prism = crate::browser::tests::start(dir.path());
        let share = |text: &str| {
            let share = prism.clone().share(text.into(), None);
            prism.handle.block_on(share).unwrap()
        };
        let broke = share("https://panic.test/a");
        let ShareState::Failed { fix, url, .. } = &broke.state else {
            panic!("{broke:?}");
        };
        assert_eq!(
            (fix, url.as_deref()),
            (&Fix::Retry, Some("https://panic.test/a"))
        );
        assert_eq!(
            prism.live.lock().sharing,
            0,
            "nothing keeps the phone awake"
        );
        let two = share("https://a.test/1 https://a.test/2");
        assert!(matches!(two.state, ShareState::Asking { .. }), "{two:?}");
        assert_eq!(prism.open_shares(), [broke, two]);
        prism.shutdown();
    }

    #[derive(Default)]
    struct Told(parking_lot::Mutex<Vec<(std::time::Instant, Event)>>);

    impl crate::Listener for Told {
        fn on_event(&self, event: Event) {
            self.0.lock().push((std::time::Instant::now(), event));
        }
    }

    /// A server that says nothing for a second must not leave the user without a sign that
    /// something began, and the download that comes of it is the same row.
    #[test]
    fn a_shared_link_is_in_the_list_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let told = Arc::new(Told::default());
        let prism = crate::browser::tests::start_with(dir.path(), told.clone());
        let rt = tokio::runtime::Runtime::new().unwrap();
        let slow = rt.block_on(async {
            let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let at = l.local_addr().unwrap();
            tokio::spawn(async move {
                use tokio::io::{AsyncReadExt, AsyncWriteExt};
                while let Ok((mut c, _)) = l.accept().await {
                    tokio::spawn(async move {
                        let mut buf = [0; 4096];
                        let n = c.read(&mut buf).await.unwrap_or(0);
                        let asked = String::from_utf8_lossy(&buf[..n]).into_owned();
                        tokio::time::sleep(Duration::from_secs(1)).await;
                        let (kind, body) = if asked.contains("/page") {
                            ("text/html", "<html>nothing here</html>")
                        } else {
                            ("application/octet-stream", "12345678")
                        };
                        let head = format!(
                            "HTTP/1.1 200 OK\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = c.write_all(head.as_bytes()).await;
                        if !asked.starts_with("HEAD") {
                            let _ = c.write_all(body.as_bytes()).await;
                        }
                    });
                }
            });
            at
        });
        let share = |path: &str| {
            told.0.lock().clear();
            let start = std::time::Instant::now();
            let p = prism.clone();
            let text = format!("Look: http://{slow}/{path}");
            let shared = rt.block_on(p.share(text, None)).unwrap();
            (start, shared.state)
        };
        let ids = |e: &Event| match e {
            Event::ItemsAdded { items } => items.iter().map(|i| i.id.clone()).collect(),
            _ => vec![],
        };

        let (start, state) = share("data.bin");
        let ShareState::Started { items } = state else {
            panic!("{state:?}");
        };
        let events = std::mem::take(&mut *told.0.lock());
        let added: Vec<_> = events
            .iter()
            .filter(|(_, e)| matches!(e, Event::ItemsAdded { .. }))
            .collect();
        assert_eq!(added.len(), 1, "the row comes once");
        assert_eq!(ids(&added[0].1), [items[0].id.clone()]);
        let took = added[0].0 - start;
        println!("the row came after {took:?}");
        assert!(took < Duration::from_millis(700), "{took:?}");
        let Event::ItemsAdded { items: rows } = &added[0].1 else {
            unreachable!()
        };
        assert_eq!(rows[0].status, crate::Status::Connecting);
        assert_eq!(rows[0].file_name, "data.bin");
        // Freed when the core's own word about the row has come, which a busy computer brings later.
        within(5, "the seat stays", || prism.seats.lock().is_empty());

        // Only a page: the row goes away again.
        crate::play::tests::no_tools(dir.path());
        let (_, state) = share("page");
        assert!(!matches!(state, ShareState::Started { .. }), "{state:?}");
        let events = std::mem::take(&mut *told.0.lock());
        let row = events.iter().find_map(|(_, e)| ids(e).pop()).unwrap();
        assert!(
            events
                .iter()
                .any(|(_, e)| matches!(e, Event::ItemsRemoved { ids } if *ids == [row.clone()]))
        );
        assert_eq!(prism.snapshot().items.len(), 1);
        prism.shutdown();
    }

    fn on_wifi(prism: &Prism) {
        prism.set_connection(crate::Connection {
            online: true,
            ..Default::default()
        });
    }

    /// A server that thinks for a while is asked once: its first answer already is the file.
    #[test]
    fn a_shared_file_begins_with_the_first_answer() {
        const THINKS: Duration = Duration::from_millis(1500);
        let dir = tempfile::tempdir().unwrap();
        let prism = crate::browser::tests::start(dir.path());
        on_wifi(&prism);
        let server = prism.handle.block_on(prism_testserver::TestServer::start(
            prism_testserver::ServerConfig::default(),
        ));
        let server = server.unwrap();
        // The second time as a link of a page in Prism Browser.
        for (n, from_page) in [(0, false), (1, true)] {
            let url = server.url(&format!("/file/slow{n}.bin?size=400000&ttfb_ms=1500"));
            server.reset_stats();
            let start = std::time::Instant::now();
            let me = prism.clone();
            let state = if from_page {
                let open = me.open_from_page(url, None, None, false);
                prism.handle.block_on(open).unwrap()
            } else {
                prism.handle.block_on(me.share(url, None)).unwrap().state
            };
            let ShareState::Started { items } = state else {
                panic!("{state:?}");
            };
            let item = || prism.core.item(&items[0].id).unwrap();
            let connecting = |i: &crate::Item| i.status == crate::Status::Connecting;
            while prism
                .item_view(&items[0].id)
                .as_ref()
                .is_some_and(connecting)
            {
                std::thread::sleep(Duration::from_millis(10));
            }
            let took = start.elapsed();
            println!("bytes came after {took:?}");
            assert!(took >= THINKS && took < THINKS * 2, "{took:?}");
            let until = std::time::Instant::now() + Duration::from_secs(20);
            while item().status != prism_core::model::Status::Completed {
                assert!(std::time::Instant::now() < until, "{:?}", item());
                std::thread::sleep(Duration::from_millis(20));
            }
            let asked = server.stats();
            let first = asked
                .requests
                .iter()
                .filter(|r| r.range.as_deref().is_none_or(|r| r.starts_with("bytes=0-")));
            assert_eq!(first.count(), 1, "{:?}", asked.requests);
            assert_eq!(std::fs::metadata(item().path()).unwrap().len(), 400_000);
        }
        prism.shutdown();
    }

    /// Every page of the internet, as this answers it. It stands for a proxy.
    async fn internet(
        answer: impl Fn(&str) -> (u16, &'static str, Vec<u8>) + Send + Sync + 'static,
    ) -> std::net::SocketAddr {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = l.local_addr().unwrap();
        let answer = Arc::new(answer);
        tokio::spawn(async move {
            while let Ok((mut c, _)) = l.accept().await {
                let answer = answer.clone();
                tokio::spawn(async move {
                    let mut buf = [0; 8192];
                    let n = c.read(&mut buf).await.unwrap_or(0);
                    let asked = String::from_utf8_lossy(&buf[..n]).into_owned();
                    let url = asked.split(' ').nth(1).unwrap_or("").to_string();
                    let (status, kind, body) = answer(&url);
                    if status == 0 {
                        // Says nothing, and nothing more comes.
                        return tokio::time::sleep(Duration::from_secs(3600)).await;
                    }
                    let head = format!(
                        "HTTP/1.1 {status} OK\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = c.write_all(head.as_bytes()).await;
                    let _ = c.write_all(&body).await;
                });
            }
        });
        at
    }

    /// A site that turns requests away for now isn't a page with nothing on it. The next try
    /// brings the post.
    #[test]
    fn a_site_that_refuses_for_now_says_so() {
        use std::sync::atomic::{AtomicU16, Ordering::SeqCst};
        let dir = tempfile::tempdir().unwrap();
        let prism = crate::browser::tests::start(dir.path());
        on_wifi(&prism);
        let status = Arc::new(AtomicU16::new(429));
        let post = |photo: &str| {
            serde_json::json!({
                "code": "DanvQXKEepv", "user": {"username": "nasa"}, "caption": {"text": "Moon"},
                "image_versions2": {"candidates": [{"width": 9, "url": photo}]},
            })
        };
        let page = |photo: &str| {
            format!(
                "<html><script type=\"application/json\">{}</script></html>",
                post(photo)
            )
        };
        let (now, page) = (status.clone(), page("http://c.example/moon.jpg"));
        let proxy = prism.handle.block_on(internet(move |url| {
            if url.ends_with(".jpg") {
                (200, "image/jpeg", vec![7; 5000])
            } else {
                (now.load(SeqCst), "text/html", page.clone().into_bytes())
            }
        }));
        let address = proxy.to_string();
        let proxy =
            serde_json::json!({"proxy": {"mode": "http", "address": address, "bypass": []}});
        prism.core.update_settings(&proxy).unwrap();
        let through = prism.core.proxy_url_for("http://www.threads.com/");
        assert!(through.is_some(), "the real site is never asked");
        let failed = |state: &ShareState| {
            let ShareState::Failed { text, fix, .. } = state else {
                panic!("{state:?}");
            };
            (text.key.clone(), text.args.get("site").cloned(), *fix)
        };
        let refused = "{site} is refusing requests for now. Try it again in a few minutes.";
        let url = "http://www.threads.com/@nasa/post/DanvQXKEepv";
        let shared = prism
            .handle
            .block_on(prism.clone().share(url.into(), None))
            .unwrap();
        let threads = Some("Threads".to_string());
        assert_eq!(
            failed(&shared.state),
            (refused.into(), threads.clone(), Fix::Retry)
        );
        assert!(prism.snapshot().items.is_empty(), "its row is gone");
        let again = || {
            prism
                .handle
                .block_on(prism.clone().share_retry(shared.id.clone()))
                .unwrap()
        };
        for code in [403, 503] {
            status.store(code, SeqCst);
            assert_eq!(
                failed(&again().state),
                (refused.into(), threads.clone(), Fix::Retry)
            );
        }
        // A post that is gone, or isn't for everybody.
        status.store(404, SeqCst);
        assert_eq!(failed(&again().state).2, Fix::OpenBrowser);
        // Instagram: the same, and its photos. A video there is left to yt-dlp.
        status.store(429, SeqCst);
        let insta = "http://www.instagram.com/p/DanvQXKEepv/";
        let photo = prism
            .handle
            .block_on(prism.clone().share(insta.into(), None))
            .unwrap();
        assert_eq!(failed(&photo.state).1.as_deref(), Some("Instagram"));
        // Somebody who is signed in may see it all the same: yt-dlp asks with their account.
        let from_page = |url: &str, cookies: &str| {
            let session = crate::types::WebSession {
                cookies: Some(cookies.into()),
                ..Default::default()
            };
            let open = prism
                .clone()
                .open_from_page(url.into(), None, Some(session), false);
            prism.handle.block_on(open)
        };
        let members = "http://www.instagram.com/p/CmembersOnly/";
        let Err(PrismError::Failed { text, .. }) = from_page(members, "csrftoken=a") else {
            panic!("nobody is signed in");
        };
        assert_eq!(text.key, refused);
        let ShareState::Started { items } =
            from_page(members, "csrftoken=a; sessionid=b").expect("the account isn't used")
        else {
            panic!("the account isn't used");
        };
        let video = prism.core.item(&items[0].id).unwrap();
        assert_eq!(video.kind, prism_core::model::ItemKind::Video);
        assert!(video.request.unwrap().to_string().contains("sessionid=b"));
        // "Change quality" with the sign-in the ordinary tabs have now: a video of theirs takes it
        // along, one from a private tab never does.
        let change = |id: &str, cookies: &str| {
            let answer = crate::types::VideoAnswer {
                page_url: members.into(),
                title: Some("Moon".into()),
                thumbnail: None,
                duration: None,
                quality: None,
                height: Some(480),
                audio: false,
                container: None,
                audio_format: None,
                embed_subtitles: None,
                write_subtitles: None,
                auto_subtitles: None,
                subtitle_langs: vec![],
                part_start: None,
                part_end: None,
                file_name: None,
                save_dir: None,
                conflict: None,
                playlist: vec![],
                one_at_a_time: false,
                playlist_folder: None,
                start: crate::types::Start::Later,
                wifi_only: None,
                over_mobile: false,
                session: Some(crate::types::WebSession {
                    cookies: Some(cookies.into()),
                    ..Default::default()
                }),
                sponsorblock: None,
                replaces: Some(id.into()),
            };
            let new = prism.handle.block_on(prism.clone().video_add(answer));
            new.unwrap().remove(0)
        };
        let new = change(&video.id, "sessionid=now");
        let sent = |id: &str| prism.core.item(id).unwrap().request.unwrap().to_string();
        assert!(!new.private && sent(&new.id).contains("sessionid=now"));
        prism.core.forget_page(&new.id);
        let new = change(&new.id, "sessionid=ordinary");
        assert!(new.private, "it is private too");
        assert!(!sent(&new.id).contains("ordinary"));
        prism
            .handle
            .block_on(prism.core.delete_items(&[new.id], true, true))
            .unwrap();
        status.store(200, SeqCst);
        let done = again();
        let ShareState::Started { items } = done.state else {
            panic!("{done:?}");
        };
        assert_eq!(items[0].file_name, "nasa – Moon.jpg");
        let until = std::time::Instant::now() + Duration::from_secs(20);
        let item = || prism.core.item(&items[0].id).unwrap();
        while item().status != prism_core::model::Status::Completed {
            assert!(std::time::Instant::now() < until, "{:?}", item());
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(std::fs::read(item().path()).unwrap(), vec![7; 5000]);
        prism.shutdown();
    }

    /// Shared without any connection, a link whose content nobody can know yet waits in the list
    /// like every other download, also after a restart, and is read once there is a connection.
    #[test]
    fn what_is_shared_offline_waits_for_the_connection() {
        const WAITS: (crate::Status, Option<crate::Hold>) =
            (crate::Status::Queued, Some(crate::Hold::Offline));
        let dir = tempfile::tempdir().unwrap();
        let through = |prism: &Prism, address: std::net::SocketAddr| {
            let proxy = serde_json::json!({
                "proxy": {"mode": "http", "address": address.to_string(), "bypass": []}
            });
            prism.core.update_settings(&proxy).unwrap();
        };
        let until = |what: &str, done: &dyn Fn() -> bool| {
            let end = std::time::Instant::now() + Duration::from_secs(60);
            while !done() {
                assert!(std::time::Instant::now() < end, "{what}");
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        let rows = |prism: &Prism| {
            let mut rows: Vec<_> = prism.snapshot().items;
            rows.sort_by(|a, b| a.url.cmp(&b.url));
            rows.into_iter()
                .map(|i| (i.url, (i.status, i.hold)))
                .collect::<Vec<_>>()
        };

        let prism = crate::browser::tests::start(dir.path());
        crate::play::tests::no_tools(dir.path());
        // Nobody answers at this address: there is no internet.
        let nobody = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        through(&prism, nobody.local_addr().unwrap());
        drop(nobody);
        let file = "http://files.example/moon.jpg";
        let post = "http://www.threads.com/@nasa/post/DanvQXKEepv";
        let short = "http://t.co/abcdef";
        let page = "http://news.example/story";
        let other = "http://news.example/other";
        let share = |url: &str| {
            let before = std::time::Instant::now();
            let shared = prism.clone().share(url.into(), None);
            let shared = prism.handle.block_on(shared).unwrap();
            assert!(before.elapsed() < Duration::from_secs(5), "{url}");
            let ShareState::Started { items } = shared.state else {
                panic!("{url}: {:?}", shared.state);
            };
            assert_eq!(items[0].status, crate::Status::Queued, "{url}");
            assert_eq!(items[0].id, shared.id);
            shared.id
        };
        for url in [file, post, short, page] {
            share(url);
        }
        // Once more, it is the same row.
        let again = share(page);
        assert_eq!(rows(&prism).iter().filter(|r| r.0 == page).count(), 1);
        assert!(prism.details(again).is_some());
        let gone = share(other);
        assert_eq!(rows(&prism).len(), 5);
        let delete = prism.clone().delete_items(vec![gone], true, true);
        prism.handle.block_on(delete).unwrap();
        let all = [file, page, short, post]
            .map(|u| (u.to_string(), WAITS))
            .to_vec();
        until("they don't wait", &|| rows(&prism) == all);
        assert!(prism.snapshot().shares.is_empty(), "a row is enough");
        until("not all of them count", &|| {
            prism.snapshot().activity.waiting == 4
        });
        assert!(!prism.snapshot().activity.needs_background);
        prism.shutdown();
        drop(prism);

        let prism = crate::browser::tests::start(dir.path());
        until("they don't wait after a restart", &|| rows(&prism) == all);
        let photo = serde_json::json!({
            "code": "DanvQXKEepv", "user": {"username": "nasa"}, "caption": {"text": "Moon"},
            "image_versions2": {"candidates": [{"width": 9, "url": "http://c.example/moon.jpg"}]},
        });
        let internet = prism.handle.block_on(internet(move |url| {
            if url.ends_with(".jpg") || url.contains("t.co/") {
                return (200, "image/jpeg", vec![7; 5000]);
            }
            let page = format!("<html><script type=\"application/json\">{photo}</script></html>");
            (200, "text/html", page.into_bytes())
        }));
        through(&prism, internet);
        on_wifi(&prism);
        let done = |url: &str| {
            let items = prism.snapshot().items;
            let done = |i: &Item| i.url == url && i.status == crate::Status::Completed;
            items.iter().any(done)
        };
        until("the file isn't here", &|| done(file));
        until("the post isn't here", &|| done("http://c.example/moon.jpg"));
        until("the short link isn't here", &|| done(short));
        // A page is no file.
        until("the page isn't read", &|| {
            let shares = prism.snapshot().shares;
            shares.len() == 1 && matches!(&shares[0].state, ShareState::Page { url } if url == page)
        });
        assert_eq!(rows(&prism).len(), 3);
        assert_eq!(prism.snapshot().activity.waiting, 0);
        prism.shutdown();
    }

    /// Several links confirmed at once without a connection: the ones nobody knows anything about
    /// wait like one shared alone, and nobody is asked again when they are read.
    #[test]
    fn a_list_of_links_confirmed_offline_is_read_later() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("chosen");
        let prism = crate::browser::tests::start(dir.path());
        crate::play::tests::no_tools(dir.path());
        let ask = serde_json::json!({"general": {"showCaptureDialog": true}});
        prism.core.update_settings(&ask).unwrap();
        offline(&prism);
        let [file, page, short, get] = [
            "http://files.example/moon.jpg",
            "http://news.example/story",
            "http://t.co/abcdef",
            "http://files.example/get/17",
        ];
        let confirm = |urls: &[&str], start| {
            let text = format!("Look: {}", urls.join(" and "));
            let shared = prism.clone().share(text, None);
            let shared = prism.handle.block_on(shared).unwrap();
            let ShareState::Asking {
                ask: Ask::Links { batch },
            } = shared.state
            else {
                panic!("{shared:?}");
            };
            let urls = batch.links.into_iter().map(|l| l.url).collect();
            let dir = Some(path_text(&folder));
            let confirm = prism
                .clone()
                .batch_confirm(batch.id, urls, dir, start, None, None, false);
            prism.handle.block_on(confirm).unwrap()
        };
        let rows = |prism: &Prism| {
            let mut rows: Vec<_> = prism.snapshot().items;
            rows.sort_by(|a, b| a.url.cmp(&b.url));
            rows.into_iter()
                .map(|i| (i.url, i.path.is_empty(), i.status, i.hold))
                .collect::<Vec<_>>()
        };
        let waits = |url: &str, unread| {
            let hold = Some(crate::Hold::Offline);
            (url.to_string(), unread, crate::Status::Queued, hold)
        };

        let items = confirm(&[file, page, short, get], crate::Start::Now);
        assert_eq!(items.len(), 4);
        let all = vec![
            waits(get, true),
            waits(file, false),
            waits(page, true),
            waits(short, true),
        ];
        within(10, "they don't wait", || rows(&prism) == all);
        assert!(prism.snapshot().shares.is_empty(), "a row is enough");
        // The same ones again are the same rows, and "later" is for one that isn't here yet.
        let again = confirm(
            &[page, short, "http://files.example/get/18"],
            crate::Start::Later,
        );
        assert_eq!(again.len(), 3);
        within(10, "they are there twice", || rows(&prism).len() == 5);
        let first = confirm(&[page, short], crate::Start::Now);
        assert_eq!(first.len(), 2);
        prism.shutdown();
        drop(prism);

        let prism = crate::browser::tests::start(dir.path());
        within(10, "they don't wait after a restart", || {
            let rows = rows(&prism);
            rows.len() == 5 && all.iter().all(|r| rows.contains(r))
        });
        let internet = prism.handle.block_on(internet(move |url| {
            if url.contains("news.example") {
                return (200, "text/html", b"<html>story</html>".to_vec());
            }
            (200, "application/octet-stream", vec![7; 5000])
        }));
        through(&prism, internet);
        on_wifi(&prism);
        for url in [file, short, get] {
            within(60, url, || {
                let items = prism.snapshot().items;
                let done = |i: &Item| i.url == url && i.status == crate::Status::Completed;
                items
                    .iter()
                    .any(|i| done(i) && Path::new(&i.path).starts_with(&folder))
            });
        }
        within(60, "the page isn't read", || {
            let shares = prism.snapshot().shares;
            shares.len() == 1 && matches!(&shares[0].state, ShareState::Page { url } if url == page)
        });
        within(60, "\"later\" is forgotten", || {
            let items = prism.snapshot().items;
            let mut later = items.iter().filter(|i| i.url.ends_with("/get/18"));
            later.any(|i| i.status == crate::Status::Idle && !i.path.is_empty())
        });
        assert_eq!(prism.snapshot().items.len(), 4);
        prism.shutdown();
    }

    /// The list had the link's file already, not finished: it goes into the chosen queue, and the
    /// queue downloads it.
    #[test]
    fn a_link_for_a_queue_takes_the_known_file_there() {
        let dir = tempfile::tempdir().unwrap();
        let prism = asking(dir.path());
        all_are_files(&prism);
        let [a, b, _] = LINKS;
        let known = NewItem {
            url: a.into(),
            ..Default::default()
        };
        prism.core.add_items(vec![known], StartMode::Later).unwrap();
        confirm(
            &prism,
            &[a, b],
            &[a, b],
            in_queue("main"),
            Answer::default(),
        );
        prism.start_queue("main".into());
        on_wifi(&prism);
        within(30, "both in the queue and done", || {
            let items = prism.core.bootstrap_items();
            items.len() == 2
                && items.iter().all(|i| {
                    i.status == prism_core::model::Status::Completed
                        && i.queue_id.as_deref() == Some("main")
                })
        });
        prism.shutdown();
    }

    /// A row of Prism Browser whose server still thinks can't be changed yet, and says so.
    #[test]
    fn a_row_being_opened_says_that_it_cant_be_changed_yet() {
        let dir = tempfile::tempdir().unwrap();
        let prism = crate::browser::tests::start(dir.path());
        on_wifi(&prism);
        through(&prism, prism.handle.block_on(internet(|_| (0, "", vec![]))));
        let me = prism.clone();
        let _open = prism.handle.spawn(async move {
            me.open_from_page("http://f.example/get/1".into(), None, None, false)
                .await
                .map(|_| ())
        });
        within(5, "a row", || !prism.snapshot().items.is_empty());
        let id = prism.snapshot().items[0].id.clone();
        let change = crate::ItemChange {
            file_name: Some("mine.bin".into()),
            ..Default::default()
        };
        let named = prism
            .handle
            .block_on(prism.clone().change_item(id.clone(), change));
        let said = format!("{:?}", named.map(|i| i.id).unwrap_err());
        assert!(!said.contains("isn't in the list"), "{said}");
        let to = path_text(&dir.path().join("x"));
        let moved = prism
            .handle
            .block_on(prism.clone().move_items(vec![id], to))
            .unwrap();
        assert_eq!(format!("{moved:?}"), "[0, 1]");
        prism.shutdown();
    }

    /// Prism that asks before every download, with nothing but servers around the phone.
    fn asking(dir: &Path) -> Arc<Prism> {
        let prism = crate::browser::tests::start(dir);
        crate::play::tests::no_tools(dir);
        let ask = serde_json::json!({"general": {"showCaptureDialog": true}});
        prism.core.update_settings(&ask).unwrap();
        offline(&prism);
        prism
    }

    /// Every address is a file from now on, but the phone is still offline.
    fn all_are_files(prism: &Prism) {
        let file = |_: &str| (200, "application/octet-stream", vec![7; 5000]);
        through(prism, prism.handle.block_on(internet(file)));
    }

    /// How a list is confirmed, besides its links and their start.
    #[derive(Default)]
    struct Answer {
        folder: Option<String>,
        names: Option<HashMap<String, String>>,
        over_mobile: bool,
    }

    /// Shares a text with the links `offered` and confirms the `picked` ones.
    fn confirm(
        prism: &Arc<Prism>,
        offered: &[&str],
        picked: &[&str],
        start: crate::Start,
        answer: Answer,
    ) -> Vec<Item> {
        let shared = prism.clone().share(offered.join(" and "), None);
        let shared = prism.handle.block_on(shared).unwrap();
        let ShareState::Asking {
            ask: Ask::Links { batch },
        } = shared.state
        else {
            panic!("{shared:?}");
        };
        let picked = picked.iter().map(|u| u.to_string()).collect();
        let me = prism.clone();
        let Answer {
            folder,
            names,
            over_mobile,
        } = answer;
        let confirm = me.batch_confirm(batch.id, picked, folder, start, None, names, over_mobile);
        prism.handle.block_on(confirm).unwrap()
    }

    fn in_queue(id: &str) -> crate::Start {
        crate::Start::Queue { id: id.into() }
    }

    /// Links that wait to be read, and files that wait for the connection.
    const LINKS: [&str; 3] = ["http://t.co/a", "http://t.co/b", "http://t.co/c"];
    const FILES: [&str; 3] = [
        "http://f.example/a.jpg",
        "http://f.example/b.jpg",
        "http://f.example/c.jpg",
    ];

    /// The earlier choice stands, and nothing in between is only in the memory.
    #[test]
    fn a_link_left_out_of_a_later_list_keeps_its_row() {
        for [a, b, c] in [LINKS, FILES] {
            let dir = tempfile::tempdir().unwrap();
            let told = Arc::new(Told::default());
            let prism = crate::browser::tests::start_with(dir.path(), told.clone());
            crate::play::tests::no_tools(dir.path());
            offline(&prism);
            let urls = || {
                let mut urls: Vec<_> = prism.snapshot().items.into_iter().map(|i| i.url).collect();
                urls.sort();
                urls
            };
            let now = || crate::Start::Now;
            let first = confirm(&prism, &[a, b], &[a, b], now(), Answer::default());
            assert_eq!(urls(), [a, b]);
            confirm(&prism, &[a, c], &[c], now(), Answer::default());
            assert_eq!(urls(), [a, b, c]);
            if a == FILES[0] {
                continue;
            }
            // In both: it is the same row, not a new one.
            told.0.lock().clear();
            let again = confirm(&prism, &[b, c], &[b], now(), Answer::default());
            assert_eq!(again[0].id, first[1].id);
            assert_eq!(urls(), [a, b, c]);
            // The question and the row are over and there in one step.
            let told = told.0.lock();
            let written = told.iter().filter_map(|(_, e)| match e {
                Event::SharesChanged { shares } => Some(shares.len()),
                _ => None,
            });
            let written: Vec<_> = written.collect();
            assert_eq!(written.last(), Some(&0));
            assert_eq!(
                written.iter().filter(|n| **n == 0).count(),
                1,
                "{written:?}"
            );
            prism.shutdown();
        }
    }

    /// iOS moves the app's folder with an update.
    #[test]
    fn the_folder_of_a_waiting_link_follows_the_app() {
        let dir = tempfile::tempdir().unwrap();
        let prism = asking(dir.path());
        let old = dir.path().join("Prism");
        let answer = Answer {
            folder: Some(path_text(&old.join("Holiday"))),
            ..Default::default()
        };
        let links = &LINKS[..2];
        confirm(&prism, links, links, crate::Start::Now, answer);
        prism.shutdown();
        drop(prism);
        std::fs::remove_dir_all(&old).unwrap();
        let (data, new) = (dir.path().join("data"), dir.path().join("New"));
        crate::files::follow_folder(&data, &path_text(&new));
        let mut inbox = Inbox::default();
        inbox.load(&data.join("inbox.json"));
        assert_eq!(inbox.list.len(), 2);
        for e in &inbox.list {
            let folder = e.w.chosen.as_ref().unwrap().folder.as_deref();
            assert_eq!(folder, Some(new.join("Holiday").as_path()));
        }
    }

    /// Between the look at the connection and the rows it can come back, and nobody says so again.
    #[test]
    fn a_connection_that_is_back_before_the_rows_is_noticed() {
        let dir = tempfile::tempdir().unwrap();
        let prism = asking(dir.path());
        all_are_files(&prism);
        let mut urls = vec![LINKS[0].to_string()];
        let unread = prism.unread_of_list(&mut urls);
        assert_eq!(unread, [LINKS[0]]);
        on_wifi(&prism);
        let chosen = Chosen::new(None, &crate::Start::Now, None);
        let unread = unread.into_iter().map(|u| (u, chosen.clone())).collect();
        let in_ = prism.enter();
        assert_eq!(prism.list_answered("", &[], &[], unread).len(), 1);
        drop(in_);
        within(20, "it is never read", || {
            let items = prism.snapshot().items;
            items.len() == 1 && items[0].status == crate::Status::Completed
        });
        prism.shutdown();
    }

    /// Names, folders and "Only on Wi-Fi" that were given before anybody knew what is behind a
    /// link, with the list or in its row.
    #[test]
    fn a_waiting_link_keeps_its_name_and_folder() {
        let dir = tempfile::tempdir().unwrap();
        let prism = asking(dir.path());
        let post = "http://www.threads.com/@nasa/post/DanvQXKEepv";
        let [a, b, c] = LINKS;
        let named = |url: &str, name: &str| (url.to_string(), name.to_string());
        let answer = Answer {
            names: Some(HashMap::from([
                named(a, "Holiday"),
                named(b, " mine.bin "),
                named(post, "Moon.jpg"),
            ])),
            ..Default::default()
        };
        let links = [a, b, c, post];
        let rows = confirm(&prism, &links, &links, crate::Start::Now, answer);
        let names: Vec<_> = rows.iter().map(|r| r.file_name.as_str()).collect();
        assert_eq!(names[..2], ["Holiday", "mine.bin"]);
        assert_eq!(names[3], "Moon.jpg");
        let change = |id: &str, change: crate::ItemChange| {
            let changed = prism.clone().change_item(id.into(), change);
            prism.handle.block_on(changed)
        };
        let folder = path_text(&dir.path().join("chosen"));
        let row = change(
            &rows[2].id,
            crate::ItemChange {
                file_name: Some("a/b.jpg".into()),
                save_dir: Some(folder.clone()),
                ..Default::default()
            },
        );
        let row = row.unwrap();
        assert_eq!(row.save_dir, folder);
        assert_eq!((row.status, row.hold), WAITS.unwrap());
        let sanitized = prism_core::manager::sanitize_name("a/b.jpg");
        assert_eq!(row.file_name, sanitized);
        let only = change(
            &rows[2].id,
            crate::ItemChange {
                wifi_only: Some(true),
                ..Default::default()
            },
        );
        assert!(only.unwrap().wifi_only);
        // What a link has nothing of is still refused, with a reason.
        let speed = crate::ItemChange {
            file_name: Some("other.jpg".into()),
            speed_limit: Some(1000),
            ..Default::default()
        };
        assert!(change(&rows[2].id, speed).is_err());
        let moved = prism
            .clone()
            .move_items(vec![rows[0].id.clone()], folder.clone());
        assert_eq!(prism.handle.block_on(moved).unwrap(), [1, 0]);
        prism.shutdown();
        drop(prism);

        let prism = crate::browser::tests::start(dir.path());
        let photo = serde_json::json!({
            "code": "DanvQXKEepv", "user": {"username": "nasa"}, "caption": {"text": "Sun"},
            "image_versions2": {"candidates": [{"width": 9, "url": "http://c.example/sun.jpg"}]},
        });
        let internet = prism.handle.block_on(internet(move |url| {
            if url.contains("threads") {
                let page = format!("<script type=\"application/json\">{photo}</script>");
                return (200, "text/html", page.into_bytes());
            }
            (200, "image/jpeg", vec![7; 5000])
        }));
        through(&prism, internet);
        on_wifi(&prism);
        within(30, "they aren't downloaded", || {
            let items = prism.snapshot().items;
            let done = |i: &Item| i.status == crate::Status::Completed;
            items.len() == 4 && items.iter().all(done)
        });
        let files = prism.snapshot().items.into_iter();
        let files: HashMap<_, _> = files.map(|i| (i.id.clone(), i)).collect();
        let name = |at: usize| files[&rows[at].id].file_name.as_str();
        assert_eq!(name(0), "Holiday.jpg", "the file has an extension");
        assert_eq!([name(1), name(2)], ["mine.bin", sanitized.as_str()]);
        assert_eq!(name(3), "Moon.jpg");
        let dir = |at: usize| files[&rows[at].id].save_dir.as_str();
        assert_eq!([dir(0), dir(2)], [folder.as_str(), folder.as_str()]);
        assert!(files[&rows[2].id].wifi_only && !files[&rows[0].id].wifi_only);
        prism.shutdown();
    }

    /// Whatever the user does with a list before the connection comes, a link nobody has read yet
    /// ends where a file does.
    #[test]
    fn waiting_links_go_by_their_queue_as_files_do() {
        use crate::Status::{Completed, Idle, Paused};
        type Act = fn(&Arc<Prism>, &str, &[String]);
        type End = (crate::Status, bool);
        let delete = |prism: &Arc<Prism>, ids: &[String]| {
            let delete = prism.clone().delete_items(ids.to_vec(), true, false);
            assert!(prism.handle.block_on(delete).unwrap(), "no Undo");
        };
        // What is done with the queue and its two downloads, and what they are in the end: the
        // status, and whether they are in the queue.
        let acts: [(&str, Act, [End; 2]); 13] = [
            ("nothing", |_, _, _| {}, [(Idle, true); 2]),
            (
                "started",
                |p, q, _| p.start_queue(q.into()),
                [(Completed, true); 2],
            ),
            (
                "stopped again",
                |p, q, _| {
                    p.start_queue(q.into());
                    p.stop_queue(q.into());
                },
                [(Idle, true); 2],
            ),
            (
                "one by hand",
                |p, _, ids| p.start_items(vec![ids[0].clone()]),
                [(Completed, true), (Idle, true)],
            ),
            (
                "by hand and stopped",
                |p, q, ids| {
                    p.start_items(ids.to_vec());
                    p.stop_queue(q.into());
                },
                [(Idle, true); 2],
            ),
            (
                "one paused",
                |p, q, ids| {
                    p.start_queue(q.into());
                    p.pause_items(vec![ids[0].clone()]);
                },
                [(Paused, true), (Completed, true)],
            ),
            (
                "paused, then started",
                |p, q, ids| {
                    p.start_queue(q.into());
                    p.pause_items(ids.to_vec());
                    p.start_queue(q.into());
                },
                [(Completed, true); 2],
            ),
            (
                "the queue deleted",
                |p, q, _| _ = p.delete_queue(q.into()).unwrap(),
                [(Idle, false); 2],
            ),
            (
                "taken out",
                |p, _, ids| p.move_to_queue(ids.to_vec(), None),
                [(Idle, false); 2],
            ),
            (
                "taken out and put back",
                |p, q, ids| {
                    p.move_to_queue(ids.to_vec(), None);
                    p.move_to_queue(ids.to_vec(), Some(q.into()));
                    p.start_queue(q.into());
                },
                [(Completed, true); 2],
            ),
            (
                "put into a running one",
                |p, q, ids| {
                    p.move_to_queue(vec![ids[1].clone()], None);
                    p.start_queue(q.into());
                    p.move_to_queue(vec![ids[1].clone()], Some(q.into()));
                },
                [(Completed, true); 2],
            ),
            ("one deleted and back", |_, _, _| {}, [(Completed, true); 2]),
            (
                "both deleted and back",
                |_, _, _| {},
                [(Completed, true); 2],
            ),
        ];
        for restart in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let mut prism = asking(dir.path());
            all_are_files(&prism);
            let runs = |p: &Prism, q: &str| p.core.queues().iter().any(|x| x.id == q && x.running);
            let mut ends = Vec::new();
            for (n, (what, act, end)) in acts.iter().enumerate() {
                for (kind, at) in [("file", "http://f.example/"), ("link", "http://t.co/")] {
                    let mut queue: crate::Queue = prism.core.queues().remove(0).into();
                    (queue.id, queue.name) = (String::new(), format!("{n} {kind}"));
                    queue.builtin = false;
                    let queues = prism.save_queue(queue.clone()).unwrap();
                    let queue = queues.into_iter().find(|q| q.name == queue.name).unwrap();
                    let ext = if kind == "file" { ".bin" } else { "" };
                    let urls = ["a", "b"].map(|x| format!("{at}{n}{x}{ext}"));
                    let urls = urls.each_ref().map(String::as_str);
                    let start = in_queue(&queue.id);
                    let items = confirm(&prism, &urls, &urls, start, Answer::default());
                    let ids: Vec<String> = items.into_iter().map(|i| i.id).collect();
                    assert_eq!(ids.len(), 2, "{what} {kind}");
                    act(&prism, &queue.id, &ids);
                    if what.ends_with("back") && what.contains("deleted") {
                        prism.start_queue(queue.id.clone());
                        assert!(runs(&prism, &queue.id));
                        let gone = &ids[..if what.starts_with("one") { 1 } else { 2 }];
                        delete(&prism, gone);
                        if gone.len() == 2 {
                            within(10, what, || !runs(&prism, &queue.id));
                        }
                        prism.clone().restore_items(gone.to_vec());
                    }
                    // The list says at once which queue they are in.
                    let queues = prism.snapshot().items.into_iter();
                    let queues: HashMap<_, _> = queues.map(|i| (i.id, i.queue_id)).collect();
                    for (id, (_, in_it)) in ids.iter().zip(end) {
                        let now = queues[id].as_ref() == Some(&queue.id);
                        assert_eq!(now, *in_it, "{what} {kind}");
                    }
                    for (url, end) in urls.iter().zip(end) {
                        let name = format!("{what}, {kind}");
                        ends.push((name, url.to_string(), queue.id.clone(), *end));
                    }
                }
            }
            if restart {
                // What comes after an Undo has its own task.
                std::thread::sleep(Duration::from_millis(500));
                prism.shutdown();
                drop(prism);
                prism = crate::browser::tests::start(dir.path());
                offline(&prism);
                all_are_files(&prism);
            }
            on_wifi(&prism);
            let now = || {
                let items = prism.snapshot().items;
                let of = |url: &str| items.iter().find(|i| i.url == url).cloned();
                let state = |(what, url, queue, end): &(String, String, String, End)| {
                    let i = of(url);
                    let is = i.map(|i| (i.status, i.queue_id.as_ref() == Some(queue)));
                    (is != Some(*end)).then(|| format!("{what} {url}: {is:?} for {end:?}"))
                };
                ends.iter().filter_map(state).collect::<Vec<_>>()
            };
            let end = std::time::Instant::now() + Duration::from_secs(60);
            while !now().is_empty() {
                let late = std::time::Instant::now() > end;
                assert!(!late, "restart {restart}: {:#?}", now());
                std::thread::sleep(Duration::from_millis(100));
            }
            // It stays so, and no queue runs on.
            std::thread::sleep(Duration::from_millis(1500));
            assert!(now().is_empty(), "restart {restart}: {:#?}", now());
            let running = |q: &crate::Queue| q.running;
            assert!(!prism.snapshot().queues.iter().any(running));
            prism.shutdown();
        }
    }

    /// "Start all" and the ones for later; the links in a running queue keep to their turn.
    #[test]
    fn start_all_starts_waiting_links_too() {
        for urls in [&LINKS[..], &FILES[..]] {
            let dir = tempfile::tempdir().unwrap();
            let prism = asking(dir.path());
            all_are_files(&prism);
            confirm(&prism, urls, urls, crate::Start::Later, Answer::default());
            prism.pause_all();
            prism.resume_all();
            on_wifi(&prism);
            within(30, "\"later\" is still later", || {
                let items = prism.snapshot().items;
                let done = |i: &Item| i.status == crate::Status::Completed;
                items.len() == 3 && items.iter().all(done)
            });
            prism.shutdown();
        }
    }

    /// The app ended between the deleting of a queue and its links.
    #[test]
    fn a_queue_that_isnt_there_gets_no_link() {
        let dir = tempfile::tempdir().unwrap();
        let prism = asking(dir.path());
        all_are_files(&prism);
        let links = &LINKS[..2];
        let rows = confirm(&prism, links, links, in_queue("gone"), Answer::default());
        prism.start_items(vec![rows[0].id.clone()]);
        on_wifi(&prism);
        within(20, "they aren't where files would be", || {
            let items = prism.core.bootstrap_items();
            let of = |at: usize| items.iter().find(|i| i.id == rows[at].id);
            let status = |at: usize| of(at).map(|i| (i.status, i.queue_id.clone()));
            use prism_core::model::Status::{Completed, Idle};
            status(0) == Some((Completed, None)) && status(1) == Some((Idle, None))
        });
        prism.shutdown();
    }

    /// The list has the file of a link for later already, not finished. It doesn't start.
    #[test]
    fn a_link_for_later_starts_nothing_it_finds() {
        let dir = tempfile::tempdir().unwrap();
        let prism = asking(dir.path());
        all_are_files(&prism);
        let [a, b, _] = LINKS;
        let mine = NewItem {
            url: a.into(),
            ..Default::default()
        };
        prism.core.add_items(vec![mine], StartMode::Later).unwrap();
        confirm(
            &prism,
            &[a, b],
            &[a, b],
            crate::Start::Later,
            Answer::default(),
        );
        on_wifi(&prism);
        within(20, "they aren't read", || {
            prism.inbox.lock().list.is_empty()
        });
        std::thread::sleep(Duration::from_millis(500));
        let items = prism.snapshot().items;
        let idle = |i: &Item| i.status == crate::Status::Idle;
        assert_eq!(items.len(), 2);
        assert!(items.iter().all(idle), "{items:?}");
        prism.shutdown();
    }

    /// "Use mobile data" for a list was for all of it, where the user was.
    #[test]
    fn the_yes_to_mobile_data_stays_with_waiting_links() {
        for (yes, abroad, counts) in [
            (true, false, true),
            (false, false, false),
            (true, true, false),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let prism = asking(dir.path());
            all_are_files(&prism);
            let answer = Answer {
                over_mobile: yes,
                ..Default::default()
            };
            let links = &LINKS[..2];
            confirm(&prism, links, links, crate::Start::Later, answer);
            prism.set_connection(crate::Connection {
                online: true,
                metered: true,
                roaming: abroad,
                ..Default::default()
            });
            within(20, "they aren't read", || {
                prism.core.bootstrap_items().len() == 2
            });
            for i in prism.core.bootstrap_items() {
                let chosen = prism_core::manager::metered_chosen(&i);
                assert_eq!(chosen, counts, "yes {yes}, abroad {abroad}");
            }
            prism.shutdown();
        }
    }

    /// The app ended when a link had just become a download, but was still kept.
    #[test]
    fn a_link_that_is_a_download_already_isnt_read_again() {
        let dir = tempfile::tempdir().unwrap();
        let prism = asking(dir.path());
        let post = "http://www.threads.com/@nasa/post/DanvQXKEepv";
        let links = [post, LINKS[0]];
        confirm(&prism, &links, &links, crate::Start::Now, Answer::default());
        let photo = serde_json::json!({
            "code": "DanvQXKEepv", "user": {"username": "nasa"}, "caption": {"text": "Sun"},
            "image_versions2": {"candidates": [{"width": 9, "url": "http://c.example/sun.jpg"}]},
        });
        let internet = prism.handle.block_on(internet(move |url| {
            if url.contains("threads") {
                let page = format!("<script type=\"application/json\">{photo}</script>");
                return (200, "text/html", page.into_bytes());
            }
            (200, "image/jpeg", vec![7; 5000])
        }));
        through(&prism, internet);
        let inbox = dir.path().join("data/inbox.json");
        let kept = std::fs::read(&inbox).unwrap();
        let done = |prism: &Prism| {
            let items = prism.core.bootstrap_items();
            let done = items
                .iter()
                .filter_map(|i| Some((i.id.clone(), i.finished_at?)));
            done.collect::<HashMap<_, _>>()
        };
        on_wifi(&prism);
        within(30, "they aren't downloaded", || done(&prism).len() == 2);
        let first = done(&prism);
        prism.shutdown();
        drop(prism);
        std::fs::write(&inbox, kept).unwrap();
        let prism = crate::browser::tests::start(dir.path());
        on_wifi(&prism);
        within(30, "they are still waiting", || {
            prism.inbox.lock().list.is_empty()
        });
        assert_eq!(done(&prism), first, "downloaded once more");
        prism.shutdown();
    }

    /// A link of such a list leads to a torrent: it goes where the user said, and only over Wi-Fi.
    #[test]
    fn a_torrent_from_a_list_keeps_what_was_chosen() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("chosen");
        let prism = crate::browser::tests::start(dir.path());
        prism.set_connection(crate::Connection {
            online: true,
            metered: true,
            ..Default::default()
        });
        let add = |n: u8, start| {
            let hash = format!("{n:040x}");
            let source = format!("magnet:?xt=urn:btih:{hash}&dn=t{n}");
            let chosen = Chosen::new(Some(folder.clone()), &start, Some(true));
            let source = prism_torrent::TorrentSource::Url(source);
            let _in = prism.enter();
            let added = prism.add_torrent_as(&chosen, source, format!("t{n}"), None);
            added.unwrap().id
        };
        let now = add(1, crate::Start::Now);
        let later = add(2, crate::Start::Later);
        within(10, "it doesn't wait for Wi-Fi", || {
            let item = prism.item_view(&now).unwrap();
            item.status == crate::Status::Queued && item.hold == Some(crate::Hold::Wifi)
        });
        assert_eq!(prism.item_view(&later).unwrap().status, crate::Status::Idle);
        for id in [now, later] {
            assert_eq!(prism.core.item(&id).unwrap().save_dir, folder);
        }
        prism.shutdown();
    }

    /// Prism is started by the share itself, and the system says only then that there is no
    /// connection. The rows stay in the list from the first moment.
    #[test]
    fn a_connection_lost_while_a_link_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let told = Arc::new(Told::default());
        let prism = crate::started_with(dir.path(), told.clone());
        let nobody = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy = serde_json::json!({"proxy": {
            "mode": "http", "address": nobody.local_addr().unwrap().to_string(), "bypass": []
        }});
        prism.core.update_settings(&proxy).unwrap();
        drop(nobody);
        let shares = [
            "http://www.threads.com/@nasa/post/DanvQXKEepv",
            "http://news.example/story",
            "http://t.co/abcdef",
        ]
        .map(|url| prism.handle.spawn(prism.clone().share(url.into(), None)));
        std::thread::sleep(Duration::from_secs(1));
        assert_eq!(prism.snapshot().items.len(), 3);
        prism.set_connection(crate::Connection {
            online: false,
            ..Default::default()
        });
        for share in shares {
            let shared = prism.handle.block_on(share).unwrap().unwrap();
            assert!(
                matches!(shared.state, ShareState::Started { .. }),
                "{shared:?}"
            );
        }
        for i in prism.snapshot().items {
            let now = (i.status, i.hold);
            assert_eq!(
                now,
                (crate::Status::Queued, Some(crate::Hold::Offline)),
                "{}",
                i.url
            );
        }
        assert_eq!(prism.snapshot().activity.waiting, 3);
        let events = told.0.lock();
        let gone = |e: &Event| matches!(e, Event::ItemsRemoved { .. });
        assert!(!events.iter().any(|(_, e)| gone(e)));
        let added = |e: &Event| matches!(e, Event::ItemsAdded { .. });
        assert_eq!(events.iter().filter(|(_, e)| added(e)).count(), 3);
        drop(events);
        prism.shutdown();
    }

    fn offline(prism: &Prism) {
        prism.set_connection(crate::Connection {
            online: false,
            ..Default::default()
        });
    }

    fn through(prism: &Prism, address: std::net::SocketAddr) {
        let proxy = serde_json::json!({
            "proxy": {"mode": "http", "address": address.to_string(), "bypass": []}
        });
        prism.core.update_settings(&proxy).unwrap();
    }

    fn row(prism: &Prism, id: &str) -> Option<(crate::Status, Option<crate::Hold>)> {
        let items = prism.snapshot().items;
        let mut rows = items.into_iter().filter(|i| i.id == id);
        let row = rows.next().map(|i| (i.status, i.hold));
        assert!(rows.next().is_none(), "twice in the list");
        row
    }

    fn within(secs: u64, what: &str, done: impl Fn() -> bool) {
        let end = std::time::Instant::now() + Duration::from_secs(secs);
        while !done() {
            assert!(std::time::Instant::now() < end, "{what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    const WAITS: Option<(crate::Status, Option<crate::Hold>)> =
        Some((crate::Status::Queued, Some(crate::Hold::Offline)));
    const PAUSED: Option<(crate::Status, Option<crate::Hold>)> =
        Some((crate::Status::Paused, None));

    /// A link that waits for the connection can be paused, deleted and brought back like every
    /// download, and what the user said last counts after a restart too.
    #[test]
    fn a_link_that_waits_is_a_row_like_every_other() {
        let dir = tempfile::tempdir().unwrap();
        let told = Arc::new(Told::default());
        let prism = crate::started_with(dir.path(), told.clone());
        offline(&prism);
        let share = |url: &str| {
            let shared = prism.clone().share(url.into(), None);
            prism.handle.block_on(shared).unwrap().id
        };
        let [a, b, c] = ["http://t.co/a", "http://t.co/b", "http://t.co/c"].map(share);
        let one = |id: &String| vec![id.clone()];
        for id in [&a, &b, &c] {
            assert_eq!(row(&prism, id), WAITS);
            assert_eq!(prism.details(id.clone()).unwrap().item.id, *id);
        }
        // What only a download can do says why.
        let no = prism.download_again(a.clone()).unwrap_err();
        let PrismError::Failed { text, .. } = &no;
        assert!(text.key.contains("doesn't know yet"), "{no:?}");
        let folder = path_text(&dir.path().join("chosen"));
        let move_them = prism.clone().move_items(vec![a.clone()], folder.clone());
        assert_eq!(prism.handle.block_on(move_them).unwrap(), [1, 0]);
        assert_eq!(prism.details(a.clone()).unwrap().item.save_dir, folder);
        let holds = |e: &Event| match e {
            Event::HoldsChanged { holds } => Some(holds.len()),
            _ => None,
        };
        let holds = || told.0.lock().iter().rev().find_map(|(_, e)| holds(e));
        within(5, "the holds aren't told", || holds() == Some(3));

        prism.pause_items(one(&a));
        assert_eq!(row(&prism, &a), PAUSED);
        within(5, "a paused one waits", || holds() == Some(2));
        within(5, "a paused one counts", || {
            prism.snapshot().activity.waiting == 2
        });
        prism.pause_all();
        for id in [&a, &b, &c] {
            assert_eq!(row(&prism, id), PAUSED);
        }
        prism.start_items(one(&b));
        assert_eq!(row(&prism, &b), WAITS);

        let delete = |ids: Vec<String>, permanent| {
            let deleted = prism.clone().delete_items(ids, true, permanent);
            prism.handle.block_on(deleted).unwrap()
        };
        assert!(delete(vec![a.clone(), b.clone()], false), "no Undo");
        assert_eq!((row(&prism, &a), row(&prism, &b)), (None, None));
        prism.clone().restore_items(vec![a.clone(), b.clone()]);
        assert_eq!((row(&prism, &a), row(&prism, &b)), (PAUSED, WAITS));
        assert!(!delete(one(&c), true));
        prism.clone().restore_items(one(&c));
        assert_eq!(row(&prism, &c), None);
        prism.shutdown();
        drop(prism);

        let prism = crate::browser::tests::start(dir.path());
        assert_eq!(row(&prism, &a), PAUSED);
        let internet = internet(|_| (200, "image/jpeg", vec![7; 5000]));
        through(&prism, prism.handle.block_on(internet));
        on_wifi(&prism);
        let done = |id: &str| row(&prism, id).is_some_and(|r| r.0 == crate::Status::Completed);
        within(30, "it isn't here", || done(&b));
        assert_eq!(row(&prism, &a), PAUSED);
        prism.resume_all();
        within(30, "it doesn't go on", || done(&a));
        prism.shutdown();
    }

    /// The system says the phone is connected, and nothing works yet: the link stays in the list
    /// and is read again by itself. No card, no error, nothing jumps at the user.
    #[test]
    fn the_first_moments_of_a_connection() {
        let dir = tempfile::tempdir().unwrap();
        let told = Arc::new(Told::default());
        let prism = crate::started_with(dir.path(), told.clone());
        crate::play::tests::no_tools(dir.path());
        offline(&prism);
        let post = "http://www.threads.com/@nasa/post/DanvQXKEepv";
        let ids = [post, "http://t.co/a", "http://files.example/get"].map(|url| {
            let shared = prism.clone().share(url.into(), None);
            prism.handle.block_on(shared).unwrap().id
        });
        let nobody = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        through(&prism, nobody.local_addr().unwrap());
        drop(nobody);
        told.0.lock().clear();
        // It also comes and goes.
        for _ in 0..3 {
            on_wifi(&prism);
            std::thread::sleep(Duration::from_millis(700));
            offline(&prism);
            std::thread::sleep(Duration::from_millis(300));
        }
        on_wifi(&prism);
        std::thread::sleep(Duration::from_secs(3));
        for id in &ids {
            let now = row(&prism, id).expect("it isn't in the list");
            assert!(prism.core.item(id).is_none(), "{now:?}");
        }
        // One may be just being read again, and Windows takes its time to say that nobody is there.
        within(20, "a card stays", || prism.snapshot().shares.is_empty());
        for (_, e) in told.0.lock().iter() {
            let bad = matches!(e, Event::Share { .. } | Event::ItemsRemoved { .. });
            assert!(!bad, "{e:?}");
        }
        let photo = serde_json::json!({
            "code": "DanvQXKEepv", "user": {"username": "nasa"}, "caption": {"text": "Moon"},
            "image_versions2": {"candidates": [{"width": 9, "url": "http://c.example/moon.jpg"}]},
        });
        let internet = internet(move |url| {
            if !url.contains("threads") {
                return (200, "image/jpeg", vec![7; 5000]);
            }
            let page = format!("<html><script type=\"application/json\">{photo}</script></html>");
            (200, "text/html", page.into_bytes())
        });
        through(&prism, prism.handle.block_on(internet));
        for id in &ids {
            within(40, "it isn't here", || {
                row(&prism, id).is_some_and(|r| r.0 == crate::Status::Completed)
            });
        }

        // A site that never answers says so in the end.
        offline(&prism);
        let shared = prism.clone().share("http://pin.it/x".into(), None);
        let id = prism.handle.block_on(shared).unwrap().id;
        let post = "http://www.threads.com/@nasa/post/Dead";
        let shared = prism.clone().share(post.into(), None);
        let dead = prism.handle.block_on(shared).unwrap().id;
        let nobody = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        through(&prism, nobody.local_addr().unwrap());
        drop(nobody);
        on_wifi(&prism);
        for id in [&id, &dead] {
            prism.inbox.lock().get(id).unwrap().in_vain = Some(AGAIN.len());
        }
        within(30, "no card", || {
            let shares = prism.snapshot().shares;
            let failed = |s: &ShareUpdate| matches!(s.state, ShareState::Failed { .. });
            shares.iter().any(|s| s.id == dead && failed(s))
        });
        assert_eq!(row(&prism, &dead), None);
        prism.shutdown();
    }

    /// Paused while its server is being asked: it used to be thrown away.
    #[test]
    fn a_link_paused_while_it_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let prism = crate::browser::tests::start(dir.path());
        let internet = internet(|_| {
            std::thread::sleep(Duration::from_millis(700));
            (200, "image/jpeg", vec![7; 5000])
        });
        through(&prism, prism.handle.block_on(internet));
        on_wifi(&prism);
        for resumed in [false, true] {
            let url = format!("http://t.co/{resumed}");
            let share = prism.handle.spawn(prism.clone().share(url, None));
            within(5, "no row", || prism.seats.lock().len() == 1);
            let id = prism.seats.lock()[0].id.clone();
            prism.pause_items(vec![id.clone()]);
            assert_eq!(row(&prism, &id), PAUSED);
            if resumed {
                prism.start_items(vec![id.clone()]);
            }
            let shared = prism.handle.block_on(share).unwrap().unwrap();
            let started = matches!(shared.state, ShareState::Started { .. });
            assert!(started, "{shared:?}");
            if !resumed {
                std::thread::sleep(Duration::from_secs(2));
                assert_eq!(row(&prism, &id), PAUSED);
                prism.start_items(vec![id.clone()]);
            }
            within(30, "it isn't here", || {
                row(&prism, &id).is_some_and(|r| r.0 == crate::Status::Completed)
            });
        }
        prism.shutdown();
    }

    /// Deleted while its server is being asked, and then wanted after all: shared once more, which
    /// used to end as "nothing to download", or with Undo, which showed nothing for a while.
    #[test]
    fn a_link_deleted_while_it_is_read_comes_back() {
        let dir = tempfile::tempdir().unwrap();
        let prism = crate::browser::tests::start(dir.path());
        let internet = internet(|_| {
            std::thread::sleep(Duration::from_millis(1200));
            (200, "image/jpeg", vec![7; 5000])
        });
        through(&prism, prism.handle.block_on(internet));
        on_wifi(&prism);
        for again in [true, false] {
            let url = format!("http://t.co/{again}");
            let share = |url: &str| prism.handle.spawn(prism.clone().share(url.into(), None));
            let _first = share(&url);
            within(5, "no row", || prism.seats.lock().len() == 1);
            let id = prism.seats.lock()[0].id.clone();
            let gone = prism.clone().delete_items(vec![id.clone()], true, false);
            assert!(prism.handle.block_on(gone).unwrap(), "no Undo");
            assert_eq!(row(&prism, &id), None);
            let begun = std::time::Instant::now();
            if again {
                share(&url);
            } else {
                prism.clone().restore_items(vec![id.clone()]);
            }
            within(5, "its row isn't back", || row(&prism, &id).is_some());
            assert!(begun.elapsed() < Duration::from_millis(700), "too late");
            within(30, "it isn't here", || {
                row(&prism, &id).is_some_and(|r| r.0 == crate::Status::Completed)
            });
        }
        assert_eq!(prism.core.bootstrap_items().len(), 2);
        prism.shutdown();
    }

    /// A link tapped in Prism Browser, and what the user does with its row before the server has
    /// answered: "Pause all" left it out, and a deleted one was "nothing to download".
    #[test]
    fn a_row_being_opened_can_be_paused_and_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let prism = crate::browser::tests::start(dir.path());
        let internet = internet(|_| {
            std::thread::sleep(Duration::from_millis(1200));
            // The first answer already is the file: it mustn't be here before it can be paused.
            (200, "image/jpeg", vec![7; 60 << 20])
        });
        through(&prism, prism.handle.block_on(internet));
        on_wifi(&prism);
        let open = |n: &str| {
            let url = format!("http://f.example/get/{n}");
            let open = prism.clone().open_from_page(url, None, None, false);
            let open = prism.handle.spawn(open);
            within(5, "no row", || prism.seats.lock().len() == 1);
            (open, prism.seats.lock()[0].id.clone())
        };
        let paused = |id: &str| row(&prism, id).is_some_and(|r| r.0 == crate::Status::Paused);
        for all in [true, false] {
            let (opening, id) = open(&format!("paused-{all}"));
            match all {
                true => prism.pause_all(),
                false => prism.pause_items(vec![id.clone()]),
            }
            assert!(paused(&id));
            let state = prism.handle.block_on(opening).unwrap().unwrap();
            assert!(matches!(state, ShareState::Started { .. }), "{state:?}");
            within(5, "it isn't paused", || {
                prism.core.item(&id).is_some() && paused(&id)
            });
            std::thread::sleep(Duration::from_millis(500));
            assert!(paused(&id) && prism.seats.lock().is_empty());
            prism.start_items(vec![id.clone()]);
            within(30, "it isn't here", || {
                row(&prism, &id).is_some_and(|r| r.0 == crate::Status::Completed)
            });
        }
        // Started again before the answer.
        let (opening, id) = open("on");
        prism.pause_items(vec![id.clone()]);
        prism.resume_all();
        assert!(!paused(&id));
        prism.handle.block_on(opening).unwrap().unwrap();
        within(30, "it isn't here", || {
            row(&prism, &id).is_some_and(|r| r.0 == crate::Status::Completed)
        });
        let before = prism.core.bootstrap_items().len();
        let (opening, id) = open("gone");
        let gone = prism.clone().delete_items(vec![id.clone()], true, true);
        prism.handle.block_on(gone).unwrap();
        assert_eq!(row(&prism, &id), None);
        let state = prism.handle.block_on(opening).unwrap().unwrap();
        assert_eq!(state, ShareState::Working, "nothing to say");
        assert_eq!(prism.core.bootstrap_items().len(), before);
        assert!(prism.tapped.lock().is_empty() && prism.seats.lock().is_empty());
        prism.shutdown();
    }

    /// The downloads of a deleted category are "Other" at once, also in the list on the screen.
    #[test]
    fn the_list_hears_about_a_deleted_category() {
        let dir = tempfile::tempdir().unwrap();
        let told = Arc::new(Told::default());
        let prism = crate::browser::tests::start_with(dir.path(), told.clone());
        let mut films = prism_core::categories::builtin_categories().remove(0);
        (films.id, films.builtin) = ("films".into(), false);
        films.name = "Films".into();
        prism.core.upsert_category(films).unwrap();
        let new = prism_core::manager::NewItem {
            url: "http://f.example/a.bin".into(),
            category: Some("films".into()),
            ..Default::default()
        };
        let added = prism.core.add_items(vec![new], StartMode::Later).unwrap();
        assert_eq!(added[0].category, "films");
        within(5, "the list doesn't have it", || {
            !prism.snapshot().items.is_empty()
        });
        told.0.lock().clear();
        prism.delete_category("films".into()).unwrap();
        within(5, "nobody said it", || {
            told.0.lock().iter().any(|(_, e)| match e {
                Event::ItemsChanged { items } => items
                    .iter()
                    .any(|i| i.id == added[0].id && i.category == "other"),
                _ => false,
            })
        });
        prism.shutdown();
    }

    /// The same for a page that yt-dlp reads.
    #[test]
    fn yt_dlps_words_about_a_site_that_doesnt_answer() {
        use social::NoPage;
        for (raw, kind) in [
            (
                "[generic] Unable to download webpage: HTTP Error 429: Too Many Requests",
                Some(NoPage::Refused),
            ),
            (
                "[generic] Unable to download webpage: HTTP Error 503: Service Unavailable",
                Some(NoPage::Refused),
            ),
            (
                "[generic] Unable to download webpage: The read operation timed out",
                Some(NoPage::Late),
            ),
            ("Unsupported URL: https://a.cz/", None),
            (
                "[generic] Unable to download webpage: HTTP Error 404: Not Found",
                None,
            ),
        ] {
            assert_eq!(NoPage::from_yt_dlp(raw), kind, "{raw}");
        }
    }

    #[test]
    fn playlists_are_recognised() {
        for (u, yes) in [
            ("https://www.youtube.com/playlist?list=PL123", true),
            (
                "https://www.youtube.com/watch?v=aqz-KE-bpKQ&list=PL123",
                false,
            ),
            ("https://www.youtube.com/@BlenderOfficial", true),
            ("https://youtu.be/aqz-KE-bpKQ", false),
            ("https://vimeo.com/76979871", false),
        ] {
            assert_eq!(is_playlist(u), yes, "{u}");
        }
    }

    #[test]
    fn torrents_get_names() {
        assert_eq!(
            torrent_name("magnet:?xt=urn:btih:a&dn=Big+Buck%20Bunny"),
            "Big Buck Bunny"
        );
        assert_eq!(
            torrent_name("https://x.org/a/debian-13.iso.torrent"),
            "debian-13.iso"
        );
        assert_eq!(torrent_name("magnet:?xt=urn:btih:a"), "Torrent");
    }
}
