//! Turning YouTube's answers into the types of `model`.
//!
//! Lists are read by walking the whole answer and picking the rows by name. When YouTube
//! rearranges a page, the rows are still found; when it renames one kind of row, only those are
//! missing.

pub(crate) mod comments;
pub(crate) mod music;
pub(crate) mod pages;
pub(crate) mod rows;
#[cfg(test)]
mod tests;
pub(crate) mod video;

use crate::json::{find, find_all, text, token_in};
use crate::model::*;
use serde_json::Value;
use std::collections::HashSet;

/// What the rows can't say themselves.
#[derive(Clone, Copy)]
pub(crate) struct Context<'a> {
    /// The language the answer is in.
    pub language: &'a str,
}

/// Parts of an answer that hold no content: ads, menus, players and the frame of the page.
const SKIPPED: &[&str] = &[
    "adSlotRenderer",
    "promotedVideoRenderer",
    "promotedSparklesWebRenderer",
    "searchPyvRenderer",
    "menu",
    "menuRenderer",
    "topbar",
    "sidebar",
    "microformat",
    "frameworkUpdates",
    "engagementPanels",
    "responseContext",
    "playerOverlays",
    "expandableMetadata",
    "thumbnailOverlays",
    "chipCloudRenderer",
    "chipBarViewModel",
];

/// Named groups of rows.
const SHELVES: &[&str] = &[
    "shelfRenderer",
    "richShelfRenderer",
    "reelShelfRenderer",
    "gridShelfViewModel",
    "musicShelfRenderer",
    "musicCarouselShelfRenderer",
    "gridRenderer",
];

/// All rows of a page or a "show more" answer, in order.
pub(crate) fn items(v: &Value, cx: Context) -> Vec<Item> {
    let mut out = Vec::new();
    collect(v, cx, &mut out);
    out
}

/// The same for pages where YouTube offers one thing in several places (search, related videos).
/// Playlists keep their repeated songs.
pub(crate) fn different_items(v: &Value, cx: Context) -> Vec<Item> {
    let mut items = items(v, cx);
    let mut seen = HashSet::new();
    items.retain(|i| seen.insert(i.id().to_string()));
    items
}

fn collect(v: &Value, cx: Context, out: &mut Vec<Item>) {
    match v {
        Value::Array(list) => list.iter().for_each(|x| collect(x, cx, out)),
        Value::Object(map) => {
            for (key, x) in map {
                if SKIPPED.contains(&key.as_str()) {
                    continue;
                }
                match rows::row(key, x, cx) {
                    rows::Row::Items(found) => out.extend(found),
                    rows::Row::NotARow => collect(x, cx, out),
                }
            }
        }
        _ => {}
    }
}

/// The rows of a page grouped by their shelves, each thing once in its shelf. Rows outside of any
/// go into one without a title.
pub(crate) fn shelves(v: &Value, cx: Context) -> Vec<Shelf> {
    fn go(v: &Value, cx: Context, out: &mut Vec<Shelf>) {
        match v {
            Value::Array(list) => list.iter().for_each(|x| go(x, cx, out)),
            Value::Object(map) => {
                for (key, x) in map {
                    if SKIPPED.contains(&key.as_str()) {
                        continue;
                    }
                    if SHELVES.contains(&key.as_str()) {
                        let items = items(x, cx);
                        if !items.is_empty() {
                            out.push(Shelf {
                                title: shelf_title(x).unwrap_or_default(),
                                items,
                                next: music::shelf_more(x),
                            });
                        }
                        continue;
                    }
                    match rows::row(key, x, cx) {
                        rows::Row::Items(found) if !found.is_empty() => match out.last_mut() {
                            Some(last) if last.title.is_empty() => last.items.extend(found),
                            _ => out.push(Shelf {
                                items: found,
                                ..Default::default()
                            }),
                        },
                        rows::Row::Items(_) => {}
                        rows::Row::NotARow => go(x, cx, out),
                    }
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    go(v, cx, &mut out);
    for shelf in &mut out {
        let mut seen = HashSet::new();
        // A song and a video with one id are the same thing.
        let once = |i: &Item| match i {
            Item::Video(_) | Item::Song(_) => (0, i.id().to_string()),
            Item::Channel(_) => (1, i.id().to_string()),
            Item::Playlist(_) => (2, i.id().to_string()),
            Item::Album(_) => (3, i.id().to_string()),
            Item::Artist(_) => (4, i.id().to_string()),
        };
        shelf.items.retain(|i| seen.insert(once(i)));
    }
    out
}

fn shelf_title(shelf: &Value) -> Option<String> {
    shelf
        .get("title")
        .and_then(text)
        .or_else(|| find(shelf.get("header")?, "title").and_then(text))
}

/// The token for the rest of the list in `v`. Lists nested in rows (replies of a comment) must
/// be cut off by the caller.
pub(crate) fn next_token(v: &Value) -> Option<String> {
    let mut rows = find_all(v, "continuationItemRenderer");
    rows.extend(find_all(v, "continuationItemViewModel"));
    rows.into_iter()
        .rev()
        .find_map(token_in)
        // YouTube Music still uses the older form.
        .or_else(|| {
            let next =
                find(v, "nextContinuationData").or_else(|| find(v, "nextRadioContinuationData"))?;
            Some(find(next, "continuation")?.as_str()?.to_string())
        })
}

/// The orders a list can have (`chipViewModel`), when they are orders and not topics.
pub(crate) fn sorts(v: &Value) -> Vec<SortChoice> {
    let Some(bar) = find(v, "chipBarViewModel") else {
        return Vec::new();
    };
    let choices: Vec<SortChoice> = find_all(bar, "chipViewModel")
        .into_iter()
        .filter_map(|chip| {
            Some(SortChoice {
                label: chip.get("text").and_then(text)?,
                token: token_in(chip)?,
                selected: chip.get("selected").and_then(Value::as_bool) == Some(true),
            })
        })
        .collect();
    if choices.len() > 1 {
        choices
    } else {
        Vec::new()
    }
}

/// YouTube's own words about why a page is empty, when it shows them as an error.
pub(crate) fn alert(v: &Value) -> Option<String> {
    let alerts = v.get("alerts")?.as_array()?;
    alerts.iter().find_map(|a| {
        let alert = a
            .get("alertRenderer")
            .or_else(|| a.get("alertWithButtonRenderer"))?;
        (alert.get("type")?.as_str()? == "ERROR")
            .then(|| text(alert.get("text")?))
            .flatten()
    })
}
