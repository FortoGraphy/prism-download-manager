//! Reading files of other apps. What a file is gets decided by its content: names, extensions
//! and the headers of Google's tables differ by language and version.
//!
//! The files can come from anywhere, so sizes are limited, names inside of archives serve only
//! as titles, ids have to look like ids and pictures have to come from YouTube.

use super::backup::{self, Backup, FORMAT};
use super::csv;
use super::{
    HISTORY_LIMIT, HistoryEntry, LIKED, LibraryResult, StoredVideo, Subscription, WATCH_LATER,
    add_search, add_subscription, add_to_group, add_to_playlist, clean_name, create_playlist,
    groups, history, playlists, save_video, touch,
};
use crate::error::LibraryError;
use crate::link::{Target, is_channel_id, is_playlist_id, is_video_id, parse_link};
use crate::now_ms;
use quick_xml::events::{BytesStart, Event};
use quick_xml::reader::Reader;
use rusqlite::{Connection, Transaction, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::io::{Read, Seek};
use url::Url;
use zip::ZipArchive;

/// One list. Ten thousand videos take about three megabytes.
const FILE_LIMIT: u64 = 32 * 1024 * 1024;
/// All lists of one archive, unpacked.
const ARCHIVE_LIMIT: u64 = 128 * 1024 * 1024;
const ARCHIVE_FILES: usize = 200_000;
/// How much memory one JSON file may take when it's read: about a hundred thousand saved videos.
/// The size of the file says little about it, see [`crate::json::weight`].
const JSON_WEIGHT: usize = 200 * 1024 * 1024;
/// Channels, videos and playlists together, from all files of an archive.
const ROWS_LIMIT: usize = 250_000;
const TITLE_LIMIT: usize = 300;
/// Channels waiting to be found by their address. Asking for more would take YouTube days.
const LOOKUP_LIMIT: u32 = 5_000;
/// Longer than any address of a channel.
const LOOKUP_LENGTH: usize = 300;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ImportFormat {
    Takeout,
    NewPipe,
    FreeTube,
    Opml,
    Prism,
}

/// What an import brought.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    pub format: ImportFormat,
    pub subscriptions_added: u32,
    /// Subscribed already before.
    pub subscriptions_known: u32,
    pub groups_added: u32,
    pub playlists_added: u32,
    /// Videos added to playlists, new and old ones.
    pub videos_added: u32,
    pub videos_known: u32,
    pub history_added: u32,
    /// Rows that aren't from YouTube or couldn't be read.
    pub ignored: u32,
    /// Channels the file knows only by an address with a name in it. They are saved too, and
    /// [`crate::Client::complete`] finds their ids.
    pub lookups: Vec<String>,
}

/// What is in a file, before it goes to the library.
pub(super) struct Found {
    format: ImportFormat,
    subscriptions: Vec<Subscription>,
    groups: Vec<(String, Vec<String>)>,
    playlists: Vec<FoundPlaylist>,
    history: Vec<HistoryEntry>,
    searches: Vec<(String, i64)>,
    ignored: u32,
    /// Addresses with the names from the file.
    lookups: Vec<(String, String)>,
}

struct FoundPlaylist {
    built_in: Option<&'static str>,
    name: String,
    videos: Vec<StoredVideo>,
}

impl Found {
    fn new(format: ImportFormat) -> Self {
        Self {
            format,
            subscriptions: Vec::new(),
            groups: Vec::new(),
            playlists: Vec::new(),
            history: Vec::new(),
            searches: Vec::new(),
            ignored: 0,
            lookups: Vec::new(),
        }
    }

    fn is_empty(&self) -> bool {
        // An empty backup of our own is still a backup.
        self.format != ImportFormat::Prism
            && self.subscriptions.is_empty()
            && self.playlists.is_empty()
            && self.lookups.is_empty()
    }

    fn channel(&mut self, id: &str, name: &str, avatar: Option<&str>) {
        self.subscriptions.push(Subscription {
            channel_id: id.to_string(),
            name: shorten(name),
            avatar: avatar.and_then(picture),
            added_at: 0,
        });
    }

    fn channel_link(&mut self, url: &str, name: &str) {
        match parse_link(url) {
            Some(Target::Channel { id, .. }) => self.channel(&id, name, None),
            Some(Target::Lookup { url }) if url.len() <= LOOKUP_LENGTH => {
                self.lookups.push((url, shorten(name)));
            }
            _ => self.ignored += 1,
        }
    }

    fn append(&mut self, other: Found) {
        self.subscriptions.extend(other.subscriptions);
        self.groups.extend(other.groups);
        self.playlists.extend(other.playlists);
        self.history.extend(other.history);
        self.searches.extend(other.searches);
        self.lookups.extend(other.lookups);
        self.ignored += other.ignored;
    }

    fn rows(&self) -> usize {
        let groups = self.groups.iter().map(|(_, channels)| channels.len() + 1);
        let playlists = self.playlists.iter().map(|p| p.videos.len() + 1);
        self.subscriptions.len()
            + self.history.len()
            + self.searches.len()
            + self.lookups.len()
            + groups.sum::<usize>()
            + playlists.sum::<usize>()
    }
}

/// `hint`: whole sentences for the user, translated by the app. Each on one line: a test looks for
/// its translation.
fn unreadable(hint: &str) -> LibraryError {
    LibraryError::Unreadable { hint: hint.into() }
}

fn unknown() -> LibraryError {
    unreadable(
        "Prism found no subscriptions or playlists in this file. Choose subscriptions.csv or the ZIP from Google Takeout, subscriptions.json from NewPipe, an export from FreeTube, an OPML file or a backup from Prism.",
    )
}

/// NewPipe's own database is a copy of its private tables, which change between versions.
fn newpipe_database() -> LibraryError {
    unreadable(
        "This is NewPipe's whole database. In NewPipe open Subscriptions, choose Export and use the file it saves.",
    )
}

pub(super) fn read<R: Read + Seek>(name: &str, mut reader: R) -> LibraryResult<Found> {
    let open = |e: std::io::Error| LibraryError::Open {
        detail: e.to_string(),
    };
    let mut start = Vec::new();
    reader
        .by_ref()
        .take(16)
        .read_to_end(&mut start)
        .map_err(open)?;
    reader.rewind().map_err(open)?;
    let found = if start.starts_with(b"PK\x03\x04") {
        archive(reader)?
    } else if start.starts_with(b"SQLite format 3") {
        return Err(newpipe_database());
    } else {
        let mut data = Vec::new();
        reader
            .take(FILE_LIMIT + 1)
            .read_to_end(&mut data)
            .map_err(open)?;
        if data.len() as u64 > FILE_LIMIT {
            return Err(LibraryError::TooLarge);
        }
        text(name, &String::from_utf8_lossy(&data))?
    };
    if found.is_empty() {
        return Err(unknown());
    }
    if found.rows() > ROWS_LIMIT {
        return Err(LibraryError::TooLarge);
    }
    Ok(found)
}

fn text(name: &str, text: &str) -> LibraryResult<Found> {
    let text = text.trim_start_matches('\u{feff}').trim_start();
    match text.chars().next() {
        Some('{' | '[') => json(text),
        Some('<') => opml(text),
        Some(_) => table(name, text),
        None => Err(unreadable("The file is empty. Choose another one.")),
    }
}

// ----- Google Takeout -----------------------------------------------------------------------

fn table(name: &str, text: &str) -> LibraryResult<Found> {
    let rows = csv::rows(text).ok_or(LibraryError::TooLarge)?;
    let mut found = Found::new(ImportFormat::Takeout);
    // Playlists first: older ones name the channel of their owner, who isn't a subscription.
    found.playlists.extend(playlist_rows(name, &rows, false));
    if found.playlists.is_empty() {
        subscription_rows(&rows, false, &mut found);
    }
    if found.is_empty() && rows.iter().any(|r| is_list_of_playlists(r)) {
        return Err(unreadable(
            "This file lists playlists but not their videos. Choose the whole ZIP from Google Takeout, or the files of the single playlists.",
        ));
    }
    Ok(found)
}

/// Channel id, address and name. In an archive the address is a must: other tables there have
/// channel ids too.
fn subscription_rows(rows: &[Vec<String>], strict: bool, found: &mut Found) {
    for row in rows.iter().filter(|r| !is_list_of_playlists(r)) {
        let link = row.iter().position(|c| {
            matches!(
                parse_link(c),
                Some(Target::Channel { .. } | Target::Lookup { .. })
            ) && c.contains('/')
        });
        let id = row.iter().position(|c| is_channel_id(c));
        // The name is what's left.
        let name = row
            .iter()
            .enumerate()
            .find(|(at, c)| Some(*at) != link && Some(*at) != id && !c.is_empty())
            .map_or("", |(_, c)| c.as_str());
        match (id, link) {
            (Some(id), Some(_)) => found.channel(&row[id], name, None),
            (Some(id), None) if !strict && !row.iter().any(|c| is_video_id(c)) => {
                found.channel(&row[id], name, None);
            }
            (None, Some(link)) if !strict => found.channel_link(&row[link], name),
            _ => {}
        }
    }
}

/// Video ids with the time they were added. Older exports have a table with the playlist's
/// title above them, the newer ones only the name of the file.
fn playlist_rows(name: &str, rows: &[Vec<String>], strict: bool) -> Option<FoundPlaylist> {
    let videos: Vec<StoredVideo> = rows
        .iter()
        .filter(|row| {
            // "Description" in the header has eleven letters too, but no time next to it.
            row.first().is_some_and(|id| is_video_id(id))
                && match row.get(1) {
                    Some(time) => is_time(time),
                    None => !strict,
                }
        })
        .map(|row| StoredVideo {
            id: row[0].clone(),
            ..Default::default()
        })
        .collect();
    if videos.is_empty() {
        return None;
    }
    let title = rows
        .iter()
        .find(|r| is_list_of_playlists(r))
        .and_then(|row| playlist_titles(row).next());
    let name = title.map_or_else(|| file_title(name), str::to_string);
    Some(FoundPlaylist {
        built_in: built_in(&name),
        name,
        videos,
    })
}

/// A row about a playlist: its id first, times somewhere behind.
fn is_list_of_playlists(row: &[String]) -> bool {
    row.len() > 2
        && row
            .first()
            .is_some_and(|id| id.len() > 11 && is_playlist_id(id) && !is_channel_id(id))
        && row.iter().any(|c| is_time(c))
}

fn playlist_titles(row: &[String]) -> impl Iterator<Item = &str> {
    row.iter()
        .skip(1)
        .map(String::as_str)
        .filter(|c| !c.is_empty() && !is_channel_id(c) && !is_time(c))
}

/// "2024-05-01T10:20:30+00:00" or "2019-11-02 18:22:07 UTC"
fn is_time(text: &str) -> bool {
    let b = text.as_bytes();
    b.len() >= 10 && b[..4].iter().all(u8::is_ascii_digit) && b[4] == b'-' && b[7] == b'-'
}

/// "Takeout/YouTube and YouTube Music/playlists/Films-videos.csv" → "Films"
fn file_title(name: &str) -> String {
    let file = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
    // The word behind the last dash is translated: videos, videa, vidéos, видео, 動画…
    let title = match stem.rsplit_once('-') {
        Some((title, word))
            if !title.trim().is_empty()
                && [
                    "vid",
                    "víd",
                    "wid",
                    "вид",
                    "від",
                    "동영상",
                    "動画",
                    "影片",
                    "视频",
                ]
                .iter()
                .any(|w| word.trim().to_lowercase().starts_with(w)) =>
        {
            title
        }
        _ => stem,
    };
    let title = shorten(title);
    if title.is_empty() {
        "YouTube".into()
    } else {
        title
    }
}

/// Google translates the names of its two built-in lists. Those not listed here come in as
/// playlists of that name, nothing gets lost.
fn built_in(name: &str) -> Option<&'static str> {
    match name.trim().to_lowercase().as_str() {
        "watch later"
        | "přehrát později"
        | "später ansehen"
        | "à regarder plus tard"
        | "ver más tarde"
        | "guarda più tardi"
        | "do obejrzenia"
        | "assistir mais tarde"
        | "後で見る"
        | "смотреть позже" => Some(WATCH_LATER),
        "liked videos" => Some(LIKED),
        _ => None,
    }
}

fn archive<R: Read + Seek>(reader: R) -> LibraryResult<Found> {
    let broken = |_| unreadable("The archive is damaged. Try to download it again.");
    let mut zip = ZipArchive::new(reader).map_err(broken)?;
    if zip.len() > ARCHIVE_FILES {
        return Err(LibraryError::TooLarge);
    }
    let mut found = Found::new(ImportFormat::Takeout);
    let mut lists: Vec<(String, FoundPlaylist)> = Vec::new();
    let mut titles = Vec::new();
    let mut total = 0;
    let mut listed = 0;
    for at in 0..zip.len() {
        let Ok(mut file) = zip.by_index(at) else {
            found.ignored += 1;
            continue;
        };
        let Ok(name) = file.name().map(|n| n.into_owned()) else {
            continue;
        };
        let plain = name.to_lowercase();
        if plain.ends_with("newpipe.db") {
            return Err(newpipe_database());
        }
        let wanted = plain.ends_with(".csv")
            || plain.ends_with(".opml")
            || plain.ends_with(".json")
                && (plain.contains("subscriptions") || plain.contains("prism-tube"));
        if file.is_dir() || !wanted {
            continue;
        }
        // The size in the header can lie, so the reading itself is what's limited.
        let mut data = Vec::new();
        let read = file.by_ref().take(FILE_LIMIT + 1).read_to_end(&mut data);
        total += data.len() as u64;
        if total > ARCHIVE_LIMIT {
            return Err(LibraryError::TooLarge);
        }
        if read.is_err() || data.len() as u64 > FILE_LIMIT {
            found.ignored += 1;
            continue;
        }
        // Each file alone is small, but there can be thousands of them.
        if found.rows() + listed + titles.len() > ROWS_LIMIT {
            return Err(LibraryError::TooLarge);
        }
        let content = String::from_utf8_lossy(&data);
        if !plain.ends_with(".csv") {
            if let Ok(inner) = text(&name, &content) {
                found.format = inner.format;
                found.append(inner);
            }
            continue;
        }
        let Some(rows) = csv::rows(&content) else {
            found.ignored += 1;
            continue;
        };
        match playlist_rows(&name, &rows, true) {
            Some(list) => {
                listed += list.videos.len() + 1;
                lists.push((name, list));
            }
            None if rows.iter().any(|r| is_list_of_playlists(r)) => {
                for row in rows.iter().filter(|r| is_list_of_playlists(r)) {
                    titles.extend(playlist_titles(row).map(str::to_string));
                }
            }
            None => subscription_rows(&rows, true, &mut found),
        }
    }
    // The table of playlists has the real titles, file names have some characters replaced.
    let titles: Vec<(String, String)> = titles
        .into_iter()
        .map(|t| (letters(&format!("{t}-")), t))
        .collect();
    for (file, mut list) in lists {
        let stem = file.rsplit(['/', '\\']).next().unwrap_or_default();
        let stem = letters(stem);
        let title = titles
            .iter()
            .filter(|(start, _)| stem.starts_with(start))
            .max_by_key(|(_, t)| t.len());
        if let Some((_, title)) = title {
            list.name = shorten(title);
            list.built_in = built_in(title);
        }
        found.playlists.push(list);
    }
    Ok(found)
}

/// For comparing with file names, where other characters may have been replaced.
fn letters(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_alphanumeric() { c } else { '_' })
        .collect()
}

// ----- JSON ---------------------------------------------------------------------------------

#[derive(Deserialize)]
struct Head {
    format: String,
}

fn json(text: &str) -> LibraryResult<Found> {
    if crate::json::weight(text.as_bytes()) > JSON_WEIGHT {
        return Err(LibraryError::TooLarge);
    }
    // Our own file straight into its shape: it can be large and is read on phones.
    if serde_json::from_str::<Head>(text).is_ok_and(|h| h.format == FORMAT) {
        return serde_json::from_str(text).map(own).map_err(|_| {
            unreadable("The backup is damaged, so Prism can't read it. Choose another one.")
        });
    }
    let Ok(v) = serde_json::from_str::<Value>(text) else {
        // FreeTube's files have one record on each line.
        let records: Vec<Value> = text
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect();
        return freetube(records);
    };
    match v {
        Value::Array(records) => freetube(records),
        v if v.get("_id").is_some() || v.get("playlistName").is_some() => freetube(vec![v]),
        v => newpipe(&v),
    }
}

fn newpipe(v: &Value) -> LibraryResult<Found> {
    let mut found = Found::new(ImportFormat::NewPipe);
    let rows = v.get("subscriptions").and_then(Value::as_array);
    for row in rows.ok_or_else(unknown)? {
        let string = |key: &str| row.get(key).and_then(Value::as_str);
        // NewPipe has other services as well, YouTube is number 0.
        let youtube = row.get("service_id").and_then(Value::as_i64).unwrap_or(0) == 0;
        match string("url").filter(|_| youtube) {
            Some(url) => found.channel_link(url, string("name").unwrap_or_default()),
            None => found.ignored += 1,
        }
    }
    Ok(found)
}

/// Profiles with subscriptions, or playlists. A later record with the same id replaces the
/// earlier one, that's how FreeTube saves changes.
fn freetube(records: Vec<Value>) -> LibraryResult<Found> {
    let mut found = Found::new(ImportFormat::FreeTube);
    let mut order = Vec::new();
    let mut latest: HashMap<String, Value> = HashMap::new();
    for (at, record) in records.into_iter().enumerate() {
        let id = record.get("_id").and_then(Value::as_str);
        let id = id.map_or_else(|| format!("#{at}"), str::to_string);
        if record.get("$$deleted").is_some() {
            latest.remove(&id);
        } else if latest.insert(id.clone(), record).is_none() {
            order.push(id);
        }
    }
    for id in order {
        // Deleted and made again it's in the order twice.
        let Some(record) = latest.remove(&id) else {
            continue;
        };
        if let Some(channels) = record.get("subscriptions").and_then(Value::as_array) {
            profile(&id, &record, channels, &mut found);
        } else if let Some(videos) = record.get("videos").and_then(Value::as_array) {
            let name = record.get("playlistName").and_then(Value::as_str);
            let name = shorten(name.unwrap_or("FreeTube"));
            let videos: Vec<StoredVideo> = videos.iter().filter_map(freetube_video).collect();
            found.playlists.push(FoundPlaylist {
                built_in: (id == "watchLater").then_some(WATCH_LATER),
                name,
                videos,
            });
        }
    }
    Ok(found)
}

fn profile(id: &str, record: &Value, channels: &[Value], found: &mut Found) {
    let mut ids = Vec::new();
    for channel in channels {
        let string = |key: &str| channel.get(key).and_then(Value::as_str);
        match string("id").filter(|id| is_channel_id(id)) {
            Some(id) => {
                ids.push(id.to_string());
                found.channel(id, string("name").unwrap_or_default(), string("thumbnail"));
            }
            None => found.ignored += 1,
        }
    }
    // The main profile has everything, the others are what Prism calls groups.
    let name = record.get("name").and_then(Value::as_str);
    if let Some(name) = name.filter(|_| id != "allChannels" && !ids.is_empty()) {
        found.groups.push((shorten(name), ids));
    }
}

fn freetube_video(v: &Value) -> Option<StoredVideo> {
    let string = |key: &str| v.get(key).and_then(Value::as_str);
    Some(StoredVideo {
        id: string("videoId").filter(|id| is_video_id(id))?.to_string(),
        title: shorten(string("title").unwrap_or_default()),
        channel_id: string("authorId")
            .filter(|id| is_channel_id(id))
            .map(str::to_string),
        channel_name: string("author").map(shorten),
        duration: v
            .get("lengthSeconds")
            .and_then(crate::json::number)
            .filter(|n| *n > 0)
            .and_then(|n| u32::try_from(n).ok()),
        ..Default::default()
    })
}

/// A backup may have been edited by hand, so it's checked like any other file.
fn own(backup: Backup) -> Found {
    let mut found = Found::new(ImportFormat::Prism);
    for s in backup.subscriptions {
        if is_channel_id(&s.channel_id) {
            found.subscriptions.push(Subscription {
                name: shorten(&s.name),
                avatar: s.avatar.as_deref().and_then(picture),
                ..s
            });
        } else {
            found.ignored += 1;
        }
    }
    for group in backup.groups {
        found.groups.push((group.name, group.channel_ids));
    }
    for list in backup.playlists {
        let videos = list.videos.into_iter().filter_map(checked).collect();
        found.playlists.push(FoundPlaylist {
            built_in: [WATCH_LATER, LIKED]
                .into_iter()
                .find(|id| list.built_in.as_deref() == Some(id)),
            name: list.name,
            videos,
        });
    }
    for entry in backup.history {
        match checked(entry.video) {
            Some(video) => found.history.push(HistoryEntry { video, ..entry }),
            None => found.ignored += 1,
        }
    }
    for search in backup.searches {
        found
            .searches
            .push((shorten(&search.query), search.used_at));
    }
    for lookup in backup.lookups {
        found.channel_link(&lookup.url, &lookup.name);
    }
    found
}

fn checked(v: StoredVideo) -> Option<StoredVideo> {
    is_video_id(&v.id).then(|| StoredVideo {
        title: shorten(&v.title),
        channel_id: v.channel_id.filter(|id| is_channel_id(id)),
        channel_name: v.channel_name.as_deref().map(shorten),
        thumbnail: picture(&v.thumbnail).unwrap_or_default(),
        ..v
    })
}

/// Pictures are loaded without asking, so an address from a file has to be one of YouTube's.
fn picture(url: &str) -> Option<String> {
    let parsed = Url::parse(url).ok().filter(|u| u.scheme() == "https")?;
    let host = parsed.host_str()?;
    [".ggpht.com", ".googleusercontent.com", ".ytimg.com"]
        .iter()
        .any(|d| host.ends_with(d))
        .then(|| url.to_string())
}

fn shorten(text: &str) -> String {
    text.trim().chars().take(TITLE_LIMIT).collect()
}

// ----- OPML ---------------------------------------------------------------------------------

fn opml(text: &str) -> LibraryResult<Found> {
    let mut found = Found::new(ImportFormat::Opml);
    let mut reader = Reader::from_str(text);
    let mut is_opml = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e) | Event::Empty(e)) => match e.name().into_inner() {
                "opml" => is_opml = true,
                "outline" if is_opml => outline(&e, &mut found),
                _ => {}
            },
            Ok(Event::Eof) => break,
            Ok(_) => {}
            // What was read before the damaged place is still good.
            Err(_) => break,
        }
    }
    if is_opml { Ok(found) } else { Err(unknown()) }
}

fn outline(e: &BytesStart, found: &mut Found) {
    let attribute = |name: &str| {
        let value = e.try_get_attribute(name).ok()??;
        let value = value.normalized_value(quick_xml::XmlVersion::Implicit1_0);
        value.ok().map(|v| v.into_owned())
    };
    let Some(address) = attribute("xmlUrl") else {
        return; // A folder.
    };
    let name = attribute("title").or_else(|| attribute("text"));
    let name = name.unwrap_or_default();
    let feed = Url::parse(&address)
        .ok()
        .filter(|u| u.host_str().is_some_and(|h| h.ends_with("youtube.com")));
    let query = |key: &str| {
        let feed = feed.as_ref()?;
        let (_, value) = feed.query_pairs().find(|(k, _)| k == key)?;
        Some(value.into_owned())
    };
    if let Some(id) = query("channel_id").filter(|id| is_channel_id(id)) {
        found.channel(&id, &name, None);
    } else if let Some(user) = query("user") {
        found.channel_link(&format!("https://www.youtube.com/user/{user}"), &name);
    } else {
        // Feeds of other sites in the same reader.
        found.ignored += 1;
    }
}

// ----- into the library ---------------------------------------------------------------------

/// Moves what a temporary library collected into the real one that opened after all.
pub(super) fn carry(from: &Connection, to: &mut Connection) -> LibraryResult<()> {
    let tx = to.transaction()?;
    add(&tx, own(backup::everything(from)?))?;
    // An import never moves a position the library has, but these are the later ones.
    for h in history(from, None, 0, u32::MAX)? {
        tx.prepare_cached(
            "UPDATE history SET position = ?2, watched = watched OR ?3, watched_at = ?4
             WHERE video_id = ?1 AND watched_at < ?4",
        )?
        .execute(params![h.video.id, h.position, h.watched, h.watched_at])?;
    }
    Ok(tx.commit()?)
}

pub(super) fn add(tx: &Transaction, found: Found) -> LibraryResult<ImportReport> {
    let now = now_ms();
    // Times from the future would keep things on top forever.
    let time = |at: i64| if at > 0 { at.min(now) } else { now };
    let mut lookups = found.lookups;
    lookups.sort();
    lookups.dedup_by(|a, b| a.0 == b.0);
    // In the library with the rest: an app that ends before YouTube answers goes on next time.
    let waiting: u32 = tx.query_row("SELECT COUNT(*) FROM lookups", [], |r| r.get(0))?;
    let room = LOOKUP_LIMIT.saturating_sub(waiting) as usize;
    let left_out = lookups.len().saturating_sub(room);
    lookups.truncate(room);
    for (url, name) in &lookups {
        tx.prepare_cached("INSERT OR IGNORE INTO lookups(url, name) VALUES (?1, ?2)")?
            .execute([url, name])?;
    }
    let mut report = ImportReport {
        format: found.format,
        subscriptions_added: 0,
        subscriptions_known: 0,
        groups_added: 0,
        playlists_added: 0,
        videos_added: 0,
        videos_known: 0,
        history_added: 0,
        ignored: found.ignored + left_out as u32,
        lookups: lookups.into_iter().map(|(url, _)| url).collect(),
    };

    let mut seen = std::collections::HashSet::new();
    for s in found.subscriptions {
        // FreeTube has a channel once in each profile.
        if !seen.insert(s.channel_id.clone()) {
            continue;
        }
        let known = tx
            .prepare_cached("SELECT 1 FROM subscriptions WHERE channel_id = ?1")?
            .exists([&s.channel_id])?;
        if known {
            report.subscriptions_known += 1;
            continue;
        }
        let avatar = s.avatar.as_deref();
        add_subscription(tx, &s.channel_id, &s.name, avatar, time(s.added_at))?;
        report.subscriptions_added += 1;
    }

    let mut known: HashMap<String, i64> = groups(tx)?
        .into_iter()
        .map(|g| (g.name.to_lowercase(), g.id))
        .collect();
    for (name, channels) in found.groups {
        let Ok(name) = clean_name(&name) else {
            continue;
        };
        let id = match known.get(&name.to_lowercase()) {
            Some(id) => *id,
            None => {
                tx.execute(
                    "INSERT INTO groups(name, position)
                     VALUES (?1, (SELECT COALESCE(MAX(position), 0) + 1 FROM groups))",
                    [&name],
                )?;
                report.groups_added += 1;
                let id = tx.last_insert_rowid();
                known.insert(name.to_lowercase(), id);
                id
            }
        };
        for channel in channels {
            add_to_group(tx, id, &channel)?;
        }
    }

    // The same file twice shouldn't make every playlist twice.
    let mut known: HashMap<String, String> = playlists(tx, None)?
        .into_iter()
        .map(|p| (p.name, p.id))
        .collect();
    // Backwards, so the first in the file ends as the last changed and stays on top.
    for list in found.playlists.into_iter().rev() {
        let id = match list.built_in {
            Some(id) => id.to_string(),
            None => {
                let Ok(name) = clean_name(&list.name) else {
                    report.ignored += 1;
                    continue;
                };
                match known.get(&name) {
                    Some(id) => id.clone(),
                    None => {
                        report.playlists_added += 1;
                        let id = create_playlist(tx, &name, now)?;
                        known.insert(name, id.clone());
                        id
                    }
                }
            }
        };
        let mut added = 0;
        for video in &list.videos {
            save_new_video(tx, video)?;
            if add_to_playlist(tx, &id, &video.id, now)? {
                added += 1;
            } else {
                report.videos_known += 1;
            }
        }
        if added > 0 {
            touch(tx, &id)?;
        }
        report.videos_added += added;
    }

    for entry in found.history {
        save_new_video(tx, &entry.video)?;
        report.history_added += tx
            .prepare_cached(
                "INSERT OR IGNORE INTO history(video_id, position, watched, watched_at)
                 VALUES (?1, ?2, ?3, ?4)",
            )?
            .execute(params![
                entry.video.id,
                entry.position,
                entry.watched,
                time(entry.watched_at)
            ])? as u32;
    }
    tx.execute(
        "DELETE FROM history WHERE video_id IN (
            SELECT video_id FROM history ORDER BY watched_at DESC LIMIT -1 OFFSET ?1)",
        [HISTORY_LIMIT],
    )?;
    for (query, at) in found.searches {
        if !query.is_empty() {
            add_search(tx, &query, time(at))?;
        }
    }
    Ok(report)
}

/// Leaves what the library knows about a video alone, unless it's only the id.
fn save_new_video(tx: &Transaction, video: &StoredVideo) -> LibraryResult<()> {
    let known = tx
        .prepare_cached("SELECT 1 FROM videos WHERE id = ?1 AND title <> ''")?
        .exists([&video.id])?;
    if !known {
        save_video(tx, video)?;
    }
    Ok(())
}
