//! Prism Tube's data on the device: subscriptions, history and playlists in one SQLite file.
//!
//! All methods block, but only for a small query or a short transaction. Apps call them from a
//! background thread anyway, importing a large file can take a second or two.

mod backup;
mod csv;
pub mod file;
mod import;
mod schema;

use crate::error::LibraryError;
use crate::link::{is_channel_id, is_video_id};
use crate::model::{SongItem, VideoItem};
use crate::now_ms;
use crate::thumbs::video_thumbnail;
use parking_lot::Mutex;
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub use import::{ImportFormat, ImportReport};

pub type LibraryResult<T> = Result<T, LibraryError>;

/// The built-in playlist for later.
pub const WATCH_LATER: &str = "watch-later";
/// The built-in playlist with liked videos.
pub const LIKED: &str = "liked";

/// Says in the table `kept` that this file replaced a damaged one, and that nothing or only a
/// part of it could be saved.
const STARTED_OVER: &str = "started-over";
const REPAIRED: &str = "repaired";
const REPAIRED_IN_PART: &str = "repaired-in-part";
/// What a repair saves. YouTube knows the names that belong to a lone id.
const TABLES: &[file::Table] = &[
    table("subscriptions", Some("channel_id")),
    table("groups", None),
    table("group_channels", None),
    table("videos", Some("id")),
    table("history", None),
    table("searches", None),
    table("playlists", Some("id")),
    table("playlist_videos", None),
    table("kept", None),
    table("lookups", None),
];
/// Deleted playlists can come back for this long.
const UNDO_KEPT_MS: i64 = 7 * 24 * 60 * 60 * 1000;
/// Watched this close to the end, the video counts as finished (credits, "subscribe" screens).
const END_SECONDS: u32 = 20;
/// Enough to remember years, small enough to stay fast.
const HISTORY_LIMIT: u32 = 20_000;
const SEARCH_LIMIT: u32 = 500;
/// A video or channel YouTube knew nothing about is asked for again after a month: private ones
/// sometimes come back.
const ASK_AGAIN_MS: i64 = 30 * 24 * 60 * 60 * 1000;
/// An address is tried every day.
const LOOK_AGAIN_MS: i64 = 24 * 60 * 60 * 1000;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Subscription {
    pub channel_id: String,
    pub name: String,
    /// Missing after an import; [`crate::Client::channel_info`] knows it.
    pub avatar: Option<String>,
    pub added_at: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Group {
    pub id: i64,
    pub name: String,
    pub channel_ids: Vec<String>,
}

/// A video as the library keeps it: enough to draw a row without the network.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StoredVideo {
    pub id: String,
    /// Empty after an import from a list of ids, see [`Library::videos_without_title`].
    pub title: String,
    pub channel_id: Option<String>,
    pub channel_name: Option<String>,
    pub duration: Option<u32>,
    pub thumbnail: String,
    /// A song from YouTube Music, for opening the right player.
    pub music: bool,
}

impl From<VideoItem> for StoredVideo {
    fn from(v: VideoItem) -> Self {
        let (channel_id, channel_name) = v.channel.map_or((None, None), |c| (c.id, Some(c.name)));
        Self {
            id: v.id,
            title: v.title,
            channel_id,
            channel_name,
            duration: v.duration,
            thumbnail: v.thumbnail.small,
            music: false,
        }
    }
}

impl From<SongItem> for StoredVideo {
    fn from(s: SongItem) -> Self {
        let names: Vec<&str> = s.artists.iter().map(|a| a.name.as_str()).collect();
        Self {
            channel_id: s.artists.first().and_then(|a| a.id.clone()),
            channel_name: (!names.is_empty()).then(|| names.join(", ")),
            id: s.id,
            title: s.title,
            duration: s.duration,
            thumbnail: s.thumbnail.small,
            music: true,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub video: StoredVideo,
    /// Seconds.
    pub position: u32,
    /// Seen to the end at least once.
    pub watched: bool,
    pub watched_at: i64,
}

/// For the bar under thumbnails in any list.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchProgress {
    pub video_id: String,
    pub position: u32,
    pub duration: Option<u32>,
    pub watched: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LocalPlaylistKind {
    #[default]
    Own,
    WatchLater,
    Liked,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalPlaylist {
    pub id: String,
    /// Empty for the built-in ones, the app names those in its language.
    pub name: String,
    pub kind: LocalPlaylistKind,
    pub count: u32,
    /// The sum of the known durations, in seconds.
    pub duration: u64,
    /// Pictures of the first videos, up to three.
    pub thumbnails: Vec<String>,
    pub updated_at: i64,
}

/// Where the library in use is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LibraryState {
    /// In its file, or in the memory on purpose.
    #[default]
    Saved,
    /// In a new file: the one before was damaged and lies next to it under another name. The file
    /// remembers it until [`Library::told`].
    StartedOver,
    /// The same, with everything that could still be read of the damaged one.
    Repaired { whole: bool },
    /// Only in the memory: the file can't be opened right now and was left as it is.
    /// [`Library::reopen`] tries it again.
    Temporary { no_space: bool },
}

/// Something an import left open, by its address or id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unknown {
    Address,
    Channel,
    Video,
}

pub struct Library {
    conn: Mutex<Connection>,
    path: Option<PathBuf>,
    /// One look after the file at a time, see [`Library::reopen`].
    reopening: Mutex<()>,
    /// Apart from the connection, so asking for it never waits for an import.
    state: Mutex<LibraryState>,
}

impl Library {
    /// Opens the file, creating it when it isn't there yet.
    pub fn open(path: &Path) -> LibraryResult<Self> {
        Ok(Self::with(connect(path)?, path, LibraryState::Saved))
    }

    /// For an app that has to start whatever happens to the file. A damaged file is put aside
    /// and a new one made with all that can still be read. With any other trouble the file stays untouched and the library is
    /// only in the memory, see [`Library::state`].
    pub fn open_or_temporary(path: &Path) -> LibraryResult<Self> {
        match connect_or_start_over(path) {
            Ok((conn, state)) => Ok(Self::with(conn, path, state)),
            Err(e) => {
                tracing::error!("Prism Tube's library doesn't open, going on without it: {e}");
                let no_space = e == LibraryError::NoSpace;
                let state = LibraryState::Temporary { no_space };
                Ok(Self::with(in_memory()?, path, state))
            }
        }
    }

    /// A library that forgets everything, for tests and previews.
    pub fn open_in_memory() -> LibraryResult<Self> {
        Ok(Self {
            conn: Mutex::new(in_memory()?),
            path: None,
            reopening: Mutex::default(),
            state: Mutex::default(),
        })
    }

    fn with(conn: Connection, path: &Path, state: LibraryState) -> Self {
        Self {
            conn: Mutex::new(conn),
            path: Some(path.to_path_buf()),
            reopening: Mutex::default(),
            state: Mutex::new(state),
        }
    }

    /// Never waits.
    pub fn state(&self) -> LibraryState {
        *self.state.lock()
    }

    /// The user knows that the file was damaged: the next start doesn't say it again.
    /// Until then every start does, because the one that found the damage may have been for
    /// something else.
    pub fn told(&self) -> LibraryResult<()> {
        self.conn.lock().execute(
            "DELETE FROM kept WHERE name IN (?1, ?2, ?3)",
            [STARTED_OVER, REPAIRED, REPAIRED_IN_PART],
        )?;
        Ok(())
    }

    /// Tries the file of a temporary library again and takes along what was added meanwhile.
    /// True when the library is the saved one from now on, so everything shown should be read
    /// again.
    pub fn reopen(&self) -> LibraryResult<bool> {
        // Two at once would put aside even the new file the other one has just made.
        let _one = self.reopening.lock();
        let temporary = matches!(self.state(), LibraryState::Temporary { .. });
        let Some(path) = self.path.as_deref().filter(|_| temporary) else {
            return Ok(false);
        };
        let (mut file, state) = connect_or_start_over(path).inspect_err(|e| {
            let no_space = *e == LibraryError::NoSpace;
            *self.state.lock() = LibraryState::Temporary { no_space };
        })?;
        let mut conn = self.conn.lock();
        // Now nobody can add another one.
        carry_out(path, &file)?;
        import::carry(&conn, &mut file)?;
        *conn = file;
        *self.state.lock() = state;
        Ok(true)
    }

    /// Looks through the whole file and repairs it when a part of it can't be read. True: it was
    /// repaired, so everything shown should be read again. Nobody waits for the look, only for
    /// the repair.
    pub fn mend(&self) -> LibraryResult<bool> {
        let _one = self.reopening.lock();
        let temporary = matches!(self.state(), LibraryState::Temporary { .. });
        let Some(path) = self.path.as_deref().filter(|_| !temporary) else {
            return Ok(false);
        };
        if file::is_healthy(path) {
            return Ok(false);
        }
        let mut conn = self.conn.lock();
        // A file in use can't be replaced everywhere.
        *conn = in_memory()?;
        let (file, state) = start_over(path, "a part of it can't be read").inspect_err(|e| {
            let no_space = *e == LibraryError::NoSpace;
            *self.state.lock() = LibraryState::Temporary { no_space };
        })?;
        *conn = file;
        *self.state.lock() = state;
        Ok(true)
    }

    /// Notes a wish to clear something that is in the file which can't be opened now. Under the
    /// lock of the connection, or the file could come back in between.
    fn wish(&self, what: &str) -> LibraryResult<()> {
        if let Some(path) = self.path.as_deref()
            && matches!(self.state(), LibraryState::Temporary { .. })
        {
            file::wish(path, what, 0).map_err(io_error)?;
        }
        Ok(())
    }

    // ----- subscriptions --------------------------------------------------------------------

    /// True when the channel wasn't subscribed yet. For a known one the name and picture are
    /// updated.
    pub fn subscribe(
        &self,
        channel_id: &str,
        name: &str,
        avatar: Option<&str>,
    ) -> LibraryResult<bool> {
        if !is_channel_id(channel_id) {
            return Ok(false);
        }
        add_subscription(&self.conn.lock(), channel_id, name, avatar, now_ms())
    }

    pub fn unsubscribe(&self, channel_id: &str) -> LibraryResult<bool> {
        let gone = self.conn.lock().execute(
            "DELETE FROM subscriptions WHERE channel_id = ?1",
            [channel_id],
        )?;
        Ok(gone > 0)
    }

    pub fn is_subscribed(&self, channel_id: &str) -> LibraryResult<bool> {
        let conn = self.conn.lock();
        let mut query = conn.prepare_cached("SELECT 1 FROM subscriptions WHERE channel_id = ?1")?;
        Ok(query.exists([channel_id])?)
    }

    /// By name.
    pub fn subscriptions(&self) -> LibraryResult<Vec<Subscription>> {
        let mut list = subscriptions(&self.conn.lock())?;
        // SQLite would put "Žába" behind "Zebra" and everything else.
        list.sort_by_cached_key(|s| s.name.to_lowercase());
        Ok(list)
    }

    // ----- groups ---------------------------------------------------------------------------

    pub fn groups(&self) -> LibraryResult<Vec<Group>> {
        groups(&self.conn.lock())
    }

    pub fn create_group(&self, name: &str) -> LibraryResult<Group> {
        let name = clean_name(name)?;
        let conn = self.conn.lock();
        check_group_name(&conn, &name, None)?;
        conn.execute(
            "INSERT INTO groups(name, position)
             VALUES (?1, (SELECT COALESCE(MAX(position), 0) + 1 FROM groups))",
            [&name],
        )?;
        Ok(Group {
            id: conn.last_insert_rowid(),
            name,
            channel_ids: Vec::new(),
        })
    }

    pub fn rename_group(&self, id: i64, name: &str) -> LibraryResult<()> {
        let name = clean_name(name)?;
        let conn = self.conn.lock();
        check_group_name(&conn, &name, Some(id))?;
        let changed = conn.execute(
            "UPDATE groups SET name = ?2 WHERE id = ?1",
            params![id, name],
        )?;
        found(changed, LibraryError::NoSuchGroup)
    }

    /// The channels stay subscribed.
    pub fn delete_group(&self, id: i64) -> LibraryResult<()> {
        let changed = self
            .conn
            .lock()
            .execute("DELETE FROM groups WHERE id = ?1", [id])?;
        found(changed, LibraryError::NoSuchGroup)
    }

    /// Replaces the channels of a group. Those not subscribed are left out.
    pub fn set_group_channels(&self, id: i64, channel_ids: &[String]) -> LibraryResult<()> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        if !tx
            .prepare("SELECT 1 FROM groups WHERE id = ?1")?
            .exists([id])?
        {
            return Err(LibraryError::NoSuchGroup);
        }
        tx.execute("DELETE FROM group_channels WHERE group_id = ?1", [id])?;
        for channel in channel_ids {
            add_to_group(&tx, id, channel)?;
        }
        Ok(tx.commit()?)
    }

    // ----- watch history --------------------------------------------------------------------

    /// Saves where the video is, as often as the player likes. The app doesn't call it while the
    /// history is paused.
    pub fn save_position(&self, video: &StoredVideo, position: u32) -> LibraryResult<()> {
        if !is_video_id(&video.id) {
            return Ok(());
        }
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        save_video(&tx, video)?;
        let duration: Option<u32> = tx.query_row(
            "SELECT duration FROM videos WHERE id = ?1",
            [&video.id],
            |r| r.get(0),
        )?;
        let watched = duration.is_some_and(|d| is_end(position, d));
        tx.execute(
            "INSERT INTO history(video_id, position, watched, watched_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(video_id) DO UPDATE SET
                position = excluded.position,
                watched = watched OR excluded.watched,
                watched_at = excluded.watched_at",
            params![video.id, position, watched, now_ms()],
        )?;
        tx.execute(
            "DELETE FROM history WHERE video_id IN (
                SELECT video_id FROM history ORDER BY watched_at DESC LIMIT -1 OFFSET ?1)",
            [HISTORY_LIMIT],
        )?;
        Ok(tx.commit()?)
    }

    /// Where to go on, in seconds. None for videos not started, only opened or already finished.
    pub fn resume_position(&self, video_id: &str) -> LibraryResult<Option<u32>> {
        let found = self
            .progress(&[video_id.to_string()])?
            .into_iter()
            .next()
            .filter(|p| p.position >= 5 && !p.duration.is_some_and(|d| is_end(p.position, d)));
        Ok(found.map(|p| p.position))
    }

    /// What is known about these videos; those never opened are missing.
    pub fn progress(&self, video_ids: &[String]) -> LibraryResult<Vec<WatchProgress>> {
        let conn = self.conn.lock();
        let mut query = conn.prepare_cached(
            "SELECT h.video_id, h.position, v.duration, h.watched
             FROM history h JOIN videos v ON v.id = h.video_id WHERE h.video_id = ?1",
        )?;
        let mut out = Vec::new();
        for id in video_ids {
            let row = query
                .query_row([id], |r| {
                    Ok(WatchProgress {
                        video_id: r.get(0)?,
                        position: r.get(1)?,
                        duration: r.get(2)?,
                        watched: r.get(3)?,
                    })
                })
                .optional()?;
            out.extend(row);
        }
        Ok(out)
    }

    /// Marks a video as seen or not seen by hand.
    pub fn set_watched(&self, video: &StoredVideo, watched: bool) -> LibraryResult<()> {
        if !is_video_id(&video.id) {
            return Ok(());
        }
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        save_video(&tx, video)?;
        tx.execute(
            "INSERT INTO history(video_id, position, watched, watched_at) VALUES (?1, 0, ?2, ?3)
             ON CONFLICT(video_id) DO UPDATE SET position = 0, watched = excluded.watched",
            params![video.id, watched, now_ms()],
        )?;
        Ok(tx.commit()?)
    }

    /// Newest first. `search` looks in titles and channel names.
    pub fn history(
        &self,
        search: Option<&str>,
        offset: u32,
        limit: u32,
    ) -> LibraryResult<Vec<HistoryEntry>> {
        let conn = self.conn.lock();
        history(&conn, search, offset, limit)
    }

    pub fn remove_from_history(&self, video_id: &str) -> LibraryResult<bool> {
        let conn = self.conn.lock();
        let gone = conn.execute("DELETE FROM history WHERE video_id = ?1", [video_id])?;
        // The title of a removed video shouldn't stay behind either.
        forget_unused_videos(&conn)?;
        Ok(gone > 0)
    }

    /// While the file can't be opened, it's cleared as soon as it can, before anything of it is
    /// shown. An error then says that this couldn't even be noted.
    pub fn clear_history(&self) -> LibraryResult<()> {
        let conn = self.conn.lock();
        conn.execute("DELETE FROM history", [])?;
        forget_unused_videos(&conn)?;
        self.forget_copies();
        self.wish("history")
    }

    /// What is to be forgotten is also in the copies of damaged files.
    fn forget_copies(&self) {
        if let Some(path) = self.path.as_deref() {
            file::forget_aside(path);
        }
    }

    /// A few videos to look for related ones, the most recent first. Those only opened by
    /// mistake don't count.
    pub fn recommendation_seeds(&self, limit: u32) -> LibraryResult<Vec<String>> {
        let conn = self.conn.lock();
        let mut query = conn.prepare(
            "SELECT video_id FROM history WHERE position >= 30 OR watched
             ORDER BY watched_at DESC LIMIT ?1",
        )?;
        Ok(query
            .query_map([limit], |r| r.get(0))?
            .collect::<Result<_, _>>()?)
    }

    // ----- search history -------------------------------------------------------------------

    pub fn add_search(&self, query: &str) -> LibraryResult<()> {
        let query = query.trim();
        if query.is_empty() || query.len() > 500 {
            return Ok(());
        }
        let conn = self.conn.lock();
        add_search(&conn, query, now_ms())?;
        conn.execute(
            "DELETE FROM searches WHERE query IN (
                SELECT query FROM searches ORDER BY used_at DESC LIMIT -1 OFFSET ?1)",
            [SEARCH_LIMIT],
        )?;
        Ok(())
    }

    /// Newest first, only those starting like `prefix` when there is one.
    pub fn searches(&self, prefix: Option<&str>, limit: u32) -> LibraryResult<Vec<String>> {
        let prefix = prefix.unwrap_or_default().trim().to_lowercase();
        let conn = self.conn.lock();
        let mut query = conn.prepare("SELECT query FROM searches ORDER BY used_at DESC")?;
        let mut out = Vec::new();
        for text in query.query_map([], |r| r.get::<_, String>(0))? {
            let text = text?;
            // Compared here: SQLite ignores case only in ASCII.
            if text.to_lowercase().starts_with(&prefix) {
                out.push(text);
            }
            if out.len() >= limit as usize {
                break;
            }
        }
        Ok(out)
    }

    pub fn remove_search(&self, query: &str) -> LibraryResult<()> {
        self.conn
            .lock()
            .execute("DELETE FROM searches WHERE query = ?1", [query.trim()])?;
        Ok(())
    }

    pub fn clear_searches(&self) -> LibraryResult<()> {
        let conn = self.conn.lock();
        conn.execute("DELETE FROM searches", [])?;
        self.forget_copies();
        self.wish("searches")
    }

    // ----- playlists ------------------------------------------------------------------------

    /// The built-in ones first, then the own ones from the last changed.
    pub fn playlists(&self) -> LibraryResult<Vec<LocalPlaylist>> {
        playlists(&self.conn.lock(), None)
    }

    pub fn playlist(&self, id: &str) -> LibraryResult<LocalPlaylist> {
        playlists(&self.conn.lock(), Some(id))?
            .pop()
            .ok_or(LibraryError::NoSuchPlaylist)
    }

    pub fn create_playlist(&self, name: &str) -> LibraryResult<LocalPlaylist> {
        let conn = self.conn.lock();
        let id = create_playlist(&conn, name, now_ms())?;
        playlists(&conn, Some(&id))?
            .pop()
            .ok_or(LibraryError::NoSuchPlaylist)
    }

    pub fn rename_playlist(&self, id: &str, name: &str) -> LibraryResult<()> {
        check_own(id)?;
        let name = clean_name(name)?;
        let changed = self.conn.lock().execute(
            "UPDATE playlists SET name = ?2, updated_at = ?3 WHERE id = ?1 AND deleted_at IS NULL",
            params![id, name, now_ms()],
        )?;
        found(changed, LibraryError::NoSuchPlaylist)
    }

    /// The playlist disappears but can come back for a week with [`Library::restore_playlist`].
    pub fn delete_playlist(&self, id: &str) -> LibraryResult<()> {
        check_own(id)?;
        let changed = self.conn.lock().execute(
            "UPDATE playlists SET deleted_at = ?2 WHERE id = ?1 AND deleted_at IS NULL",
            params![id, now_ms()],
        )?;
        found(changed, LibraryError::NoSuchPlaylist)
    }

    pub fn restore_playlist(&self, id: &str) -> LibraryResult<()> {
        let changed = self
            .conn
            .lock()
            .execute("UPDATE playlists SET deleted_at = NULL WHERE id = ?1", [id])?;
        found(changed, LibraryError::NoSuchPlaylist)
    }

    pub fn playlist_videos(&self, id: &str) -> LibraryResult<Vec<StoredVideo>> {
        let conn = self.conn.lock();
        check_playlist(&conn, id)?;
        playlist_videos(&conn, id)
    }

    /// Adds videos to the end, or before `position` when there is one. Those already in stay
    /// where they are. The number says how many were new.
    pub fn add_to_playlist(
        &self,
        id: &str,
        videos: &[StoredVideo],
        position: Option<u32>,
    ) -> LibraryResult<u32> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        check_playlist(&tx, id)?;
        let mut order = playlist_ids(&tx, id)?;
        let mut place = position.map_or(order.len(), |p| (p as usize).min(order.len()));
        let mut added = 0;
        for video in videos.iter().filter(|v| is_video_id(&v.id)) {
            save_video(&tx, video)?;
            if add_to_playlist(&tx, id, &video.id, now_ms())? {
                order.insert(place, video.id.clone());
                place += 1;
                added += 1;
            }
        }
        if added > 0 {
            save_order(&tx, id, &order)?;
            touch(&tx, id)?;
        }
        tx.commit()?;
        Ok(added)
    }

    pub fn remove_from_playlist(&self, id: &str, video_ids: &[String]) -> LibraryResult<u32> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        check_playlist(&tx, id)?;
        let mut removed = 0;
        for video in video_ids {
            removed += tx.execute(
                "DELETE FROM playlist_videos WHERE playlist_id = ?1 AND video_id = ?2",
                [id, video],
            )?;
        }
        if removed > 0 {
            touch(&tx, id)?;
        }
        tx.commit()?;
        Ok(removed as u32)
    }

    /// Moves a video to another place, counted from zero after it was taken out.
    pub fn move_in_playlist(&self, id: &str, video_id: &str, to: u32) -> LibraryResult<()> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        check_playlist(&tx, id)?;
        let mut order = playlist_ids(&tx, id)?;
        let Some(from) = order.iter().position(|v| v == video_id) else {
            return Ok(());
        };
        let video = order.remove(from);
        order.insert((to as usize).min(order.len()), video);
        save_order(&tx, id, &order)?;
        touch(&tx, id)?;
        Ok(tx.commit()?)
    }

    /// Which playlists the video is in, for the "Save to" sheet and the heart.
    pub fn playlists_with(&self, video_id: &str) -> LibraryResult<Vec<String>> {
        let conn = self.conn.lock();
        let mut query = conn.prepare_cached(
            "SELECT p.id FROM playlists p JOIN playlist_videos v ON v.playlist_id = p.id
             WHERE v.video_id = ?1 AND p.deleted_at IS NULL",
        )?;
        Ok(query
            .query_map([video_id], |r| r.get(0))?
            .collect::<Result<_, _>>()?)
    }

    pub fn is_liked(&self, video_id: &str) -> LibraryResult<bool> {
        Ok(self.playlists_with(video_id)?.iter().any(|p| p == LIKED))
    }

    /// Likes go on top of the list.
    pub fn set_liked(&self, video: &StoredVideo, liked: bool) -> LibraryResult<()> {
        if liked {
            self.add_to_playlist(LIKED, std::slice::from_ref(video), Some(0))?;
        } else {
            self.remove_from_playlist(LIKED, std::slice::from_ref(&video.id))?;
        }
        Ok(())
    }

    // ----- what an import couldn't know, see [`crate::Client::complete`] ---------------------

    /// Whether there is anything to ask about right now. Most libraries have nothing, and the
    /// app looks at every start.
    pub fn is_incomplete(&self) -> LibraryResult<bool> {
        Ok(!self.lookups(1)?.is_empty()
            || !self.channels_without_picture(1)?.is_empty()
            || !self.videos_without_title(1)?.is_empty())
    }

    /// Addresses of imported channels whose ids YouTube hasn't been asked for yet.
    pub fn lookups(&self, limit: u32) -> LibraryResult<Vec<String>> {
        let conn = self.conn.lock();
        let mut query = conn.prepare(
            "SELECT url FROM lookups WHERE asked_at IS NULL OR asked_at < ?1
             ORDER BY asked_at, rowid LIMIT ?2",
        )?;
        Ok(query
            .query_map([now_ms() - LOOK_AGAIN_MS, limit.into()], |r| r.get(0))?
            .collect::<Result<_, _>>()?)
    }

    /// How many imported channels are still only addresses.
    pub fn lookups_left(&self) -> LibraryResult<u32> {
        let conn = self.conn.lock();
        Ok(conn.query_row("SELECT COUNT(*) FROM lookups", [], |r| r.get(0))?)
    }

    /// The channel behind an address: subscribed and the address forgotten in one step, so an
    /// app killed at any moment loses neither.
    pub fn found_lookup(&self, url: &str, channel_id: &str) -> LibraryResult<()> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        if is_channel_id(channel_id) {
            tx.execute(
                "INSERT OR IGNORE INTO subscriptions(channel_id, name, added_at)
                 SELECT ?2, name, ?3 FROM lookups WHERE url = ?1",
                params![url, channel_id, now_ms()],
            )?;
        }
        tx.execute("DELETE FROM lookups WHERE url = ?1", [url])?;
        Ok(tx.commit()?)
    }

    /// Nobody is at that address.
    pub fn forget_lookup(&self, url: &str) -> LibraryResult<()> {
        self.conn
            .lock()
            .execute("DELETE FROM lookups WHERE url = ?1", [url])?;
        Ok(())
    }

    /// The answer about this one didn't come or made no sense. It's asked for again after
    /// `wait`, and those never asked for go before it: one that always fails holds nobody.
    pub fn ask_later(&self, what: Unknown, id: &str, wait: Duration) -> LibraryResult<()> {
        let (sql, again) = match what {
            Unknown::Address => (
                "UPDATE lookups SET asked_at = ?2 WHERE url = ?1",
                LOOK_AGAIN_MS,
            ),
            Unknown::Channel => (
                "UPDATE subscriptions SET asked_at = ?2 WHERE channel_id = ?1",
                ASK_AGAIN_MS,
            ),
            Unknown::Video => (
                "UPDATE videos SET asked_at = ?2 WHERE id = ?1",
                ASK_AGAIN_MS,
            ),
        };
        let wait = i64::try_from(wait.as_millis()).unwrap_or(again).min(again);
        // As if it had been asked for so long ago that only `wait` is left.
        self.conn
            .lock()
            .execute(sql, params![id, now_ms() - again + wait - 1])?;
        Ok(())
    }

    /// Subscribed channels without a name or a picture.
    pub fn channels_without_picture(&self, limit: u32) -> LibraryResult<Vec<String>> {
        let conn = self.conn.lock();
        let mut query = conn.prepare(
            "SELECT channel_id FROM subscriptions
             WHERE (avatar IS NULL OR name = '') AND (asked_at IS NULL OR asked_at < ?1)
             ORDER BY asked_at, rowid LIMIT ?2",
        )?;
        Ok(query
            .query_map([now_ms() - ASK_AGAIN_MS, limit.into()], |r| r.get(0))?
            .collect::<Result<_, _>>()?)
    }

    /// Saves what YouTube said about a channel, if it still is subscribed. None: nothing.
    pub fn asked_about_channel(
        &self,
        channel_id: &str,
        found: Option<(&str, Option<&str>)>,
    ) -> LibraryResult<()> {
        let (name, avatar) = found.unwrap_or_default();
        self.conn.lock().execute(
            "UPDATE subscriptions SET asked_at = ?2, avatar = COALESCE(?4, avatar),
                name = CASE WHEN ?3 = '' THEN name ELSE ?3 END
             WHERE channel_id = ?1",
            params![channel_id, now_ms(), name.trim(), avatar],
        )?;
        Ok(())
    }

    /// Ids of videos that came from an import without a title, for
    /// [`crate::Client::video_details`]. Those it found nothing about are left out for a while.
    pub fn videos_without_title(&self, limit: u32) -> LibraryResult<Vec<String>> {
        let conn = self.conn.lock();
        let mut query = conn.prepare(
            "SELECT id FROM videos WHERE title = '' AND (asked_at IS NULL OR asked_at < ?1)
             ORDER BY asked_at, rowid LIMIT ?2",
        )?;
        Ok(query
            .query_map([now_ms() - ASK_AGAIN_MS, limit.into()], |r| r.get(0))?
            .collect::<Result<_, _>>()?)
    }

    /// YouTube knows nothing about these videos.
    pub fn missing_videos(&self, ids: &[String]) -> LibraryResult<()> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        for id in ids {
            tx.prepare_cached("UPDATE videos SET asked_at = ?2 WHERE id = ?1")?
                .execute(params![id, now_ms()])?;
        }
        Ok(tx.commit()?)
    }

    /// Fills in titles, channels and durations of videos the library already has.
    pub fn update_videos(&self, videos: &[StoredVideo]) -> LibraryResult<()> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        for video in videos {
            let known = tx
                .prepare_cached("SELECT 1 FROM videos WHERE id = ?1")?
                .exists([&video.id])?;
            if known {
                save_video(&tx, video)?;
            }
        }
        Ok(tx.commit()?)
    }

    // ----- the feed on the device -----------------------------------------------------------

    /// Keeps the last feed, so the app has something to show at once and without a network.
    pub fn save_feed(&self, videos: &[VideoItem]) -> LibraryResult<()> {
        let json = serde_json::to_string(videos).map_err(|e| LibraryError::Storage {
            detail: e.to_string(),
        })?;
        self.conn.lock().execute(
            "INSERT OR REPLACE INTO kept(name, value, saved_at) VALUES ('feed', ?1, ?2)",
            params![json, now_ms()],
        )?;
        Ok(())
    }

    pub fn saved_feed(&self) -> LibraryResult<Vec<VideoItem>> {
        let json: Option<String> = self
            .conn
            .lock()
            .query_row("SELECT value FROM kept WHERE name = 'feed'", [], |r| {
                r.get(0)
            })
            .optional()?;
        // Saved by another version with other fields: the next refresh brings a new one.
        let mut videos: Vec<VideoItem> = json
            .and_then(|j| serde_json::from_str(&j).ok())
            .unwrap_or_default();
        self.leave_out_strangers(&mut videos)?;
        Ok(videos)
    }

    /// Takes out videos of channels that aren't subscribed any more: a feed that was saved, or is
    /// just being read, may still have them.
    pub fn leave_out_strangers(&self, videos: &mut Vec<VideoItem>) -> LibraryResult<()> {
        let list = subscriptions(&self.conn.lock())?;
        let ours: HashSet<&str> = list.iter().map(|s| s.channel_id.as_str()).collect();
        videos.retain(|v| {
            let id = v.channel.as_ref().and_then(|c| c.id.as_deref());
            id.is_none_or(|id| ours.contains(id))
        });
        Ok(())
    }

    // ----- import and export ----------------------------------------------------------------

    /// Adds what is in a file from Google Takeout, NewPipe, FreeTube, an OPML reader or Prism.
    /// Nothing already in the library is changed or removed.
    pub fn import_file(&self, path: &Path) -> LibraryResult<ImportReport> {
        let open = |e: std::io::Error| LibraryError::Open {
            detail: e.to_string(),
        };
        let file = std::fs::File::open(path).map_err(open)?;
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        self.add_import(import::read(&name, std::io::BufReader::new(file))?)
    }

    /// The same for data the app already has, like a file another app shared. `name` is its file
    /// name, playlists from Takeout have their name only there.
    pub fn import_data(&self, name: &str, data: &[u8]) -> LibraryResult<ImportReport> {
        self.add_import(import::read(name, std::io::Cursor::new(data))?)
    }

    fn add_import(&self, found: import::Found) -> LibraryResult<ImportReport> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let report = import::add(&tx, found)?;
        tx.commit()?;
        Ok(report)
    }

    /// Everything, for a backup or another device. [`Library::import_file`] reads it.
    pub fn export_json(&self) -> LibraryResult<String> {
        backup::export(&self.conn.lock())
    }

    /// The subscriptions for feed readers and other apps.
    pub fn export_opml(&self) -> LibraryResult<String> {
        Ok(backup::opml(&self.subscriptions()?))
    }
}

const fn table(name: &'static str, key: Option<&'static str>) -> file::Table {
    file::Table { name, key }
}

fn io_error(e: std::io::Error) -> LibraryError {
    let detail = e.to_string();
    if e.kind() == std::io::ErrorKind::StorageFull {
        LibraryError::NoSpace
    } else {
        LibraryError::Open { detail }
    }
}

fn connect(path: &Path) -> LibraryResult<Connection> {
    if let Some(folder) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(folder).map_err(io_error)?;
    }
    let conn = prepare(file::open(path)?)?;
    carry_out(path, &conn)?;
    Ok(conn)
}

/// Clears what the user wanted cleared while the file couldn't be opened.
fn carry_out(path: &Path, conn: &Connection) -> LibraryResult<()> {
    let wishes = file::wishes(path);
    if wishes.is_empty() {
        return Ok(());
    }
    for wish in &wishes {
        match wish.what.as_str() {
            "history" => {
                conn.execute("DELETE FROM history WHERE watched_at <= ?1", [wish.at])?;
                forget_unused_videos(conn)?;
            }
            "searches" => {
                conn.execute("DELETE FROM searches WHERE used_at <= ?1", [wish.at])?;
            }
            other => tracing::warn!("nobody knows how to clear {other}"),
        }
    }
    file::forget_aside(path);
    file::wishes_done(path).map_err(io_error)
}

fn connect_or_start_over(path: &Path) -> LibraryResult<(Connection, LibraryState)> {
    match connect(path) {
        Ok(conn) => {
            // Trouble with the mark is no reason to do without the library.
            let marked = |name: &str| {
                conn.prepare("SELECT 1 FROM kept WHERE name = ?1")
                    .and_then(|mut q| q.exists([name]))
                    .unwrap_or(false)
            };
            let state = if marked(STARTED_OVER) {
                LibraryState::StartedOver
            } else if marked(REPAIRED_IN_PART) {
                LibraryState::Repaired { whole: false }
            } else if marked(REPAIRED) {
                LibraryState::Repaired { whole: true }
            } else {
                LibraryState::Saved
            };
            Ok((conn, state))
        }
        Err(LibraryError::Damaged { detail }) => start_over(path, &detail),
        Err(e) => Err(e),
    }
}

/// Makes a new file with everything the damaged one still gives.
fn start_over(path: &Path, why: &str) -> LibraryResult<(Connection, LibraryState)> {
    tracing::error!("Prism Tube's library is damaged: {why}");
    let state = |r: file::Rescue| match r {
        file::Rescue { rows: 0, whole } if !whole => LibraryState::StartedOver,
        file::Rescue { whole, .. } => LibraryState::Repaired { whole },
    };
    let mark = |conn: &Connection, state: LibraryState, kept: &str| {
        let name = match state {
            LibraryState::Repaired { whole: true } => REPAIRED,
            LibraryState::Repaired { whole: false } => REPAIRED_IN_PART,
            _ => STARTED_OVER,
        };
        conn.execute(
            "DELETE FROM kept WHERE name IN (?1, ?2, ?3)",
            [STARTED_OVER, REPAIRED, REPAIRED_IN_PART],
        )?;
        conn.execute(
            "INSERT OR REPLACE INTO kept(name, value, saved_at) VALUES (?1, ?2, ?3)",
            params![name, kept, now_ms()],
        )
    };
    let repaired = file::repair(path, TABLES, schema::migrate, |new, rescue, kept| {
        mend_references(new)?;
        mark(new, state(rescue), kept)?;
        Ok(())
    });
    match repaired {
        Ok(rescue) => {
            tracing::warn!("the library is repaired: {rescue:?}");
            Ok((connect(path)?, state(rescue)))
        }
        // Another time it may work, the damaged file waits.
        Err(e) if e.may_pass() => Err(match e {
            file::RepairError::Db(e) => e.into(),
            file::RepairError::File(e) => io_error(e),
        }),
        Err(e) => {
            tracing::error!("the library can't be repaired: {e}");
            let kept = file::put_aside(path).map_err(io_error)?;
            let kept = kept.file_name().unwrap_or_default().to_string_lossy();
            let conn = connect(path)?;
            if let Err(e) = mark(&conn, LibraryState::StartedOver, &kept) {
                tracing::warn!("only this start says that the library is new: {e}");
            }
            Ok((conn, LibraryState::StartedOver))
        }
    }
}

/// Rows that were read may refer to others that weren't. YouTube knows the titles and names; a
/// playlist or a group without a name is better than none.
fn mend_references(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "INSERT OR IGNORE INTO videos(id, title)
            SELECT video_id, '' FROM history UNION SELECT video_id, '' FROM playlist_videos;
         INSERT OR IGNORE INTO subscriptions(channel_id, name, added_at)
            SELECT channel_id, '', 0 FROM group_channels;
         INSERT OR IGNORE INTO groups(id, name, position)
            SELECT DISTINCT group_id, '', group_id FROM group_channels;
         UPDATE groups SET name = 'Group ' || id WHERE name = '';
         INSERT OR IGNORE INTO playlists(id, name, created_at, updated_at)
            SELECT DISTINCT playlist_id, '', 0, 0 FROM playlist_videos;
         INSERT OR IGNORE INTO playlists(id, name, created_at, updated_at)
            VALUES ('watch-later', '', 0, 0), ('liked', '', 0, 0);
         UPDATE playlists SET name = 'Playlist ' || number
            WHERE name = '' AND id NOT IN ('watch-later', 'liked');
         UPDATE videos SET duration = NULL WHERE duration > 4294967295;
         UPDATE history SET position = 0 WHERE position > 4294967295;",
    )
}

fn in_memory() -> LibraryResult<Connection> {
    prepare(Connection::open_in_memory()?)
}

fn prepare(mut conn: Connection) -> LibraryResult<Connection> {
    // First of all: the statements below may already meet another program's lock.
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    conn.execute_batch(
        "PRAGMA journal_mode=WAL;
         PRAGMA synchronous=NORMAL;
         PRAGMA foreign_keys=ON;",
    )?;
    schema::migrate(&mut conn)?;
    // Only a tidying: a library that can be read but not written is still worth showing.
    if let Err(e) = conn.execute(
        "DELETE FROM playlists WHERE deleted_at < ?1",
        [now_ms() - UNDO_KEPT_MS],
    ) {
        tracing::warn!("old deleted playlists stay for now: {e}");
    }
    Ok(conn)
}

fn is_end(position: u32, duration: u32) -> bool {
    // Short videos: the last tenth instead of twenty seconds.
    duration > 0 && position.saturating_add(END_SECONDS.min(duration / 10)) >= duration
}

fn found(changed: usize, or: LibraryError) -> LibraryResult<()> {
    if changed == 0 { Err(or) } else { Ok(()) }
}

fn clean_name(name: &str) -> LibraryResult<String> {
    let name: String = name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(150)
        .collect();
    let name = name.trim();
    if name.is_empty() {
        return Err(LibraryError::EmptyName);
    }
    Ok(name.to_string())
}

fn check_group_name(conn: &Connection, name: &str, own: Option<i64>) -> LibraryResult<()> {
    let taken = groups(conn)?
        .iter()
        .any(|g| Some(g.id) != own && g.name.to_lowercase() == name.to_lowercase());
    if taken {
        Err(LibraryError::NameTaken)
    } else {
        Ok(())
    }
}

fn check_own(id: &str) -> LibraryResult<()> {
    if id == WATCH_LATER || id == LIKED {
        Err(LibraryError::BuiltIn)
    } else {
        Ok(())
    }
}

fn check_playlist(conn: &Connection, id: &str) -> LibraryResult<()> {
    let exists = conn
        .prepare_cached("SELECT 1 FROM playlists WHERE id = ?1 AND deleted_at IS NULL")?
        .exists([id])?;
    if exists {
        Ok(())
    } else {
        Err(LibraryError::NoSuchPlaylist)
    }
}

// ----- queries shared with import and export ------------------------------------------------

fn add_subscription(
    conn: &Connection,
    channel_id: &str,
    name: &str,
    avatar: Option<&str>,
    added_at: i64,
) -> LibraryResult<bool> {
    let new = !conn
        .prepare_cached("SELECT 1 FROM subscriptions WHERE channel_id = ?1")?
        .exists([channel_id])?;
    conn.prepare_cached(
        "INSERT INTO subscriptions(channel_id, name, avatar, added_at) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(channel_id) DO UPDATE SET
            name = CASE WHEN excluded.name = '' THEN name ELSE excluded.name END,
            avatar = COALESCE(excluded.avatar, avatar)",
    )?
    .execute(params![channel_id, name.trim(), avatar, added_at])?;
    Ok(new)
}

fn subscriptions(conn: &Connection) -> LibraryResult<Vec<Subscription>> {
    let mut query = conn.prepare("SELECT channel_id, name, avatar, added_at FROM subscriptions")?;
    Ok(query
        .query_map([], |r| {
            Ok(Subscription {
                channel_id: r.get(0)?,
                name: r.get(1)?,
                avatar: r.get(2)?,
                added_at: r.get(3)?,
            })
        })?
        .collect::<Result<_, _>>()?)
}

fn groups(conn: &Connection) -> LibraryResult<Vec<Group>> {
    let mut query = conn.prepare("SELECT id, name FROM groups ORDER BY position, id")?;
    let mut groups: Vec<Group> = query
        .query_map([], |r| {
            Ok(Group {
                id: r.get(0)?,
                name: r.get(1)?,
                channel_ids: Vec::new(),
            })
        })?
        .collect::<Result<_, _>>()?;
    let mut query =
        conn.prepare("SELECT channel_id FROM group_channels WHERE group_id = ?1 ORDER BY rowid")?;
    for group in &mut groups {
        group.channel_ids = query
            .query_map([group.id], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
    }
    Ok(groups)
}

fn add_to_group(conn: &Connection, group: i64, channel_id: &str) -> LibraryResult<()> {
    conn.execute(
        "INSERT OR IGNORE INTO group_channels(group_id, channel_id)
         SELECT ?1, channel_id FROM subscriptions WHERE channel_id = ?2",
        params![group, channel_id],
    )?;
    Ok(())
}

/// Remembers a video; what is already known is replaced only by something, never by nothing.
fn save_video(conn: &Connection, v: &StoredVideo) -> LibraryResult<()> {
    // The usual picture can be told from the id, only covers of songs are worth keeping.
    let usual = v.thumbnail.contains("/vi/") || !v.thumbnail.starts_with("https://");
    let thumbnail = (!usual).then_some(&v.thumbnail);
    conn.prepare_cached(
        "INSERT INTO videos(id, title, channel_id, channel_name, duration, thumbnail, music)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(id) DO UPDATE SET
            title = CASE WHEN excluded.title = '' THEN title ELSE excluded.title END,
            channel_id = COALESCE(excluded.channel_id, channel_id),
            channel_name = COALESCE(excluded.channel_name, channel_name),
            duration = COALESCE(excluded.duration, duration),
            thumbnail = COALESCE(excluded.thumbnail, thumbnail),
            music = music OR excluded.music",
    )?
    .execute(params![
        v.id,
        v.title.trim(),
        v.channel_id,
        v.channel_name,
        v.duration,
        thumbnail,
        v.music
    ])?;
    Ok(())
}

/// The columns every query of videos starts with.
const VIDEO: &str = "v.id, v.title, v.channel_id, v.channel_name, v.duration, v.thumbnail, v.music";

fn stored_video(r: &Row) -> rusqlite::Result<StoredVideo> {
    let id: String = r.get(0)?;
    let thumbnail: Option<String> = r.get(5)?;
    Ok(StoredVideo {
        title: r.get(1)?,
        channel_id: r.get(2)?,
        channel_name: r.get(3)?,
        duration: r.get(4)?,
        thumbnail: thumbnail.unwrap_or_else(|| video_thumbnail(&id).small),
        music: r.get(6)?,
        id,
    })
}

fn history(
    conn: &Connection,
    search: Option<&str>,
    offset: u32,
    limit: u32,
) -> LibraryResult<Vec<HistoryEntry>> {
    let mut query = conn.prepare_cached(&format!(
        "SELECT {VIDEO}, h.position, h.watched, h.watched_at
         FROM history h JOIN videos v ON v.id = h.video_id ORDER BY h.watched_at DESC, h.rowid DESC"
    ))?;
    let words = search.unwrap_or_default().trim().to_lowercase();
    let fits = |v: &StoredVideo| {
        words.is_empty()
            || v.title.to_lowercase().contains(&words)
            || v.channel_name
                .as_ref()
                .is_some_and(|c| c.to_lowercase().contains(&words))
    };
    let mut out = Vec::new();
    let mut skip = offset;
    let rows = query.query_map([], |r| {
        Ok(HistoryEntry {
            video: stored_video(r)?,
            position: r.get(7)?,
            watched: r.get(8)?,
            watched_at: r.get(9)?,
        })
    })?;
    for entry in rows {
        if out.len() >= limit as usize {
            break;
        }
        let entry = entry?;
        if !fits(&entry.video) {
            continue;
        }
        if skip > 0 {
            skip -= 1;
            continue;
        }
        out.push(entry);
    }
    Ok(out)
}

fn forget_unused_videos(conn: &Connection) -> LibraryResult<()> {
    conn.execute(
        "DELETE FROM videos WHERE id NOT IN (SELECT video_id FROM history)
            AND id NOT IN (SELECT video_id FROM playlist_videos)",
        [],
    )?;
    Ok(())
}

fn add_search(conn: &Connection, query: &str, used_at: i64) -> LibraryResult<()> {
    conn.execute(
        "INSERT INTO searches(query, used_at) VALUES (?1, ?2)
         ON CONFLICT(query) DO UPDATE SET used_at = MAX(used_at, excluded.used_at)",
        params![query, used_at],
    )?;
    Ok(())
}

fn playlists(conn: &Connection, only: Option<&str>) -> LibraryResult<Vec<LocalPlaylist>> {
    let mut query = conn.prepare_cached(
        "SELECT p.id, p.name, p.updated_at, COUNT(v.id), COALESCE(SUM(v.duration), 0)
         FROM playlists p
         LEFT JOIN playlist_videos l ON l.playlist_id = p.id
         LEFT JOIN videos v ON v.id = l.video_id
         WHERE p.deleted_at IS NULL AND (?1 IS NULL OR p.id = ?1)
         GROUP BY p.id
         ORDER BY p.id = 'watch-later' DESC, p.id = 'liked' DESC, p.updated_at DESC, p.rowid DESC",
    )?;
    let mut list: Vec<LocalPlaylist> = query
        .query_map([only], |r| {
            let id: String = r.get(0)?;
            Ok(LocalPlaylist {
                kind: match id.as_str() {
                    WATCH_LATER => LocalPlaylistKind::WatchLater,
                    LIKED => LocalPlaylistKind::Liked,
                    _ => LocalPlaylistKind::Own,
                },
                id,
                name: r.get(1)?,
                updated_at: r.get(2)?,
                count: r.get(3)?,
                duration: r.get::<_, i64>(4)?.max(0) as u64,
                thumbnails: Vec::new(),
            })
        })?
        .collect::<Result<_, _>>()?;
    let mut first = conn.prepare_cached(&format!(
        "SELECT {VIDEO} FROM playlist_videos l JOIN videos v ON v.id = l.video_id
         WHERE l.playlist_id = ?1 ORDER BY l.position LIMIT 3"
    ))?;
    for playlist in &mut list {
        playlist.thumbnails = first
            .query_map([&playlist.id], |r| Ok(stored_video(r)?.thumbnail))?
            .collect::<Result<_, _>>()?;
    }
    Ok(list)
}

fn create_playlist(conn: &Connection, name: &str, at: i64) -> LibraryResult<String> {
    let name = clean_name(name)?;
    // Counted by the table itself, so an id is never used twice.
    conn.execute(
        "INSERT INTO playlists(id, name, created_at, updated_at) VALUES (?1, ?2, ?3, ?3)",
        params![format!("new-{at}"), name, at],
    )?;
    let row = conn.last_insert_rowid();
    let id = format!("p{row}");
    conn.execute(
        "UPDATE playlists SET id = ?2 WHERE number = ?1",
        params![row, id],
    )?;
    Ok(id)
}

fn playlist_videos(conn: &Connection, id: &str) -> LibraryResult<Vec<StoredVideo>> {
    let mut query = conn.prepare_cached(&format!(
        "SELECT {VIDEO} FROM playlist_videos l JOIN videos v ON v.id = l.video_id
         WHERE l.playlist_id = ?1 ORDER BY l.position"
    ))?;
    Ok(query
        .query_map([id], stored_video)?
        .collect::<Result<_, _>>()?)
}

fn playlist_ids(conn: &Connection, id: &str) -> LibraryResult<Vec<String>> {
    let mut query = conn.prepare_cached(
        "SELECT video_id FROM playlist_videos WHERE playlist_id = ?1 ORDER BY position",
    )?;
    Ok(query
        .query_map([id], |r| r.get(0))?
        .collect::<Result<_, _>>()?)
}

/// Puts a video behind the others. False when it was already there.
fn add_to_playlist(tx: &Transaction, id: &str, video_id: &str, at: i64) -> LibraryResult<bool> {
    let added = tx
        .prepare_cached(
            "INSERT OR IGNORE INTO playlist_videos(playlist_id, video_id, position, added_at)
             VALUES (?1, ?2, (SELECT COALESCE(MAX(position), 0) + 1 FROM playlist_videos
                              WHERE playlist_id = ?1), ?3)",
        )?
        .execute(params![id, video_id, at])?;
    Ok(added > 0)
}

fn save_order(tx: &Transaction, id: &str, order: &[String]) -> LibraryResult<()> {
    let mut query = tx.prepare_cached(
        "UPDATE playlist_videos SET position = ?3
         WHERE playlist_id = ?1 AND video_id = ?2 AND position <> ?3",
    )?;
    for (at, video) in order.iter().enumerate() {
        query.execute(params![id, video, at as i64 + 1])?;
    }
    Ok(())
}

fn touch(conn: &Connection, id: &str) -> LibraryResult<()> {
    conn.execute(
        "UPDATE playlists SET updated_at = ?2 WHERE id = ?1",
        params![id, now_ms()],
    )?;
    Ok(())
}
