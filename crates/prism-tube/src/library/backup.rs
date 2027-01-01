//! Prism's own file with everything from the library, and OPML for other apps.

use super::{
    Group, HistoryEntry, LIKED, LibraryResult, StoredVideo, Subscription, WATCH_LATER, groups,
    history, playlist_videos, playlists, subscriptions,
};
use crate::error::LibraryError;
use quick_xml::escape::escape;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};

pub(super) const FORMAT: &str = "prism-tube";

/// Fields are only ever added. Missing ones read as empty, so files travel both ways between
/// versions.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Backup {
    pub format: String,
    pub version: u32,
    pub subscriptions: Vec<Subscription>,
    pub groups: Vec<Group>,
    pub playlists: Vec<SavedPlaylist>,
    pub history: Vec<HistoryEntry>,
    pub searches: Vec<SavedSearch>,
    /// Channels still known only by their address.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub lookups: Vec<SavedLookup>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct SavedPlaylist {
    /// Set only for the built-in ones.
    pub built_in: Option<String>,
    pub name: String,
    pub videos: Vec<StoredVideo>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct SavedSearch {
    pub query: String,
    pub used_at: i64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct SavedLookup {
    pub url: String,
    pub name: String,
}

pub(super) fn export(conn: &Connection) -> LibraryResult<String> {
    serde_json::to_string_pretty(&everything(conn)?).map_err(|e| LibraryError::Storage {
        detail: e.to_string(),
    })
}

pub(super) fn everything(conn: &Connection) -> LibraryResult<Backup> {
    let mut lists = Vec::new();
    for p in playlists(conn, None)? {
        lists.push(SavedPlaylist {
            videos: playlist_videos(conn, &p.id)?,
            built_in: [WATCH_LATER, LIKED]
                .contains(&p.id.as_str())
                .then_some(p.id),
            name: p.name,
        });
    }
    let searches = conn
        .prepare("SELECT query, used_at FROM searches ORDER BY used_at DESC")?
        .query_map([], |r| {
            Ok(SavedSearch {
                query: r.get(0)?,
                used_at: r.get(1)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    let lookups = conn
        .prepare("SELECT url, name FROM lookups ORDER BY rowid")?
        .query_map([], |r| {
            Ok(SavedLookup {
                url: r.get(0)?,
                name: r.get(1)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(Backup {
        format: FORMAT.into(),
        version: 1,
        subscriptions: subscriptions(conn)?,
        groups: groups(conn)?,
        playlists: lists,
        history: history(conn, None, 0, u32::MAX)?,
        searches,
        lookups,
    })
}

pub(super) fn opml(subscriptions: &[Subscription]) -> String {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<opml version=\"1.1\">\n  <head><title>Prism Tube</title></head>\n  <body>\n    <outline text=\"YouTube Subscriptions\" title=\"YouTube Subscriptions\">\n",
    );
    for s in subscriptions {
        let name = escape(s.name.as_str());
        out.push_str(&format!(
            "      <outline text=\"{name}\" title=\"{name}\" type=\"rss\" xmlUrl=\"{}\" />\n",
            crate::feed::address(&s.channel_id)
        ));
    }
    out.push_str("    </outline>\n  </body>\n</opml>\n");
    out
}
