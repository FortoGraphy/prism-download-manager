//! Search results, channels, playlists and mixes of YouTube.

use super::{Context, different_items, items, next_token, sorts};
use crate::json::*;
use crate::link::{is_channel_id, tab_of};
use crate::model::*;
use crate::next::Next;
use crate::numbers::count;
use crate::thumbs::thumbnail;
use serde_json::Value;

/// The part of a "show more" answer with the rows, or the page itself.
pub(crate) fn body(v: &Value) -> &Value {
    [
        "onResponseReceivedCommands",
        "onResponseReceivedActions",
        "onResponseReceivedEndpoints",
        "continuationContents",
        "contents",
    ]
    .iter()
    .find_map(|key| v.get(key))
    .unwrap_or(&Value::Null)
}

pub(crate) fn search(v: &Value, music: bool, cx: Context) -> SearchPage {
    let body = body(v);
    let wrap = if music {
        Next::MusicSearch
    } else {
        Next::Search
    };
    SearchPage {
        items: different_items(body, cx),
        next: next_token(body).map(|t| wrap(t).encode()),
        corrected_query: find(v, "showingResultsForRenderer")
            .and_then(|r| text_of(r, "correctedQuery")),
    }
}

/// The header of a channel, also from its smallest page.
pub(crate) fn channel_header(v: &Value, id: &str, cx: Context) -> Option<ChannelPage> {
    let info = at(v, &["metadata", "channelMetadataRenderer"]).unwrap_or(&Value::Null);
    let header = v.get("header").unwrap_or(&Value::Null);
    let model = find(header, "pageHeaderViewModel").unwrap_or(header);
    let mut channel = ChannelItem {
        id: str_of(info, "externalId")
            .filter(|id| is_channel_id(id))
            .unwrap_or_else(|| id.to_string()),
        name: str_of(info, "title")
            .or_else(|| find(header, "pageTitle").and_then(text))
            .or_else(|| find(header, "title").and_then(text))?,
        avatar: info
            .get("avatar")
            .and_then(thumbnail)
            .or_else(|| model.get("image").and_then(thumbnail)),
        description: str_of(info, "description"),
        // The mark is a picture inside the title.
        verified: model
            .get("title")
            .is_some_and(|t| t.to_string().contains("CHECK_CIRCLE")),
        ..Default::default()
    };
    let parts: Vec<String> = find(model, "metadataRows")
        .map(|rows| find_all(rows, "text"))
        .unwrap_or_default()
        .into_iter()
        .filter_map(text)
        .collect();
    for part in &parts {
        super::rows::handle_or_subscribers(&mut channel, Some(part.clone()), cx);
    }
    // "@name", "579K subscribers", "299 videos"
    let video_count_text = parts
        .into_iter()
        .rfind(|p| count(p, cx.language).is_some() && !p.starts_with('@'))
        .filter(|p| channel.subscribers_text.as_ref() != Some(p));
    Some(ChannelPage {
        channel,
        banner: model
            .get("banner")
            .or_else(|| find(header, "banner"))
            .and_then(thumbnail),
        video_count_text,
        ..Default::default()
    })
}

pub(crate) fn channel(v: &Value, id: &str, wanted: ChannelTab, cx: Context) -> Option<ChannelPage> {
    let mut page = channel_header(v, id, cx)?;
    let contents = v.get("contents").unwrap_or(&Value::Null);
    let mut shown = None;
    for tab in find_all(contents, "tabRenderer") {
        // The titles are translated, the addresses are not.
        let Some(url) = tab.get("endpoint").and_then(|e| find_str(e, "url")) else {
            continue;
        };
        let last = url.rsplit('/').next().unwrap_or_default();
        let known = match last {
            "featured" | "videos" | "shorts" | "streams" | "playlists" => tab_of(&[last]),
            _ => continue,
        };
        page.tabs.push(known);
        if tab.get("selected").and_then(Value::as_bool) == Some(true) {
            shown = Some((known, tab));
        }
    }
    // A channel without the tab answers with its start page. For videos that is the next best
    // thing (artists have no list of videos), anywhere else it would be wrong.
    let (tab, content) = match shown {
        Some((tab, content)) if tab == wanted || wanted == ChannelTab::Videos => (tab, content),
        None if page.tabs.is_empty() => (wanted, contents),
        _ => {
            page.tab = wanted;
            return Some(page);
        }
    };
    page.tab = tab;
    page.items = different_items(content, cx);
    page.next = next_token(content).map(|t| channel_next(t, &page.channel));
    page.sorts = sorts(content);
    for sort in &mut page.sorts {
        sort.token = channel_next(std::mem::take(&mut sort.token), &page.channel);
    }
    fill_channel(&mut page.items, &page.channel);
    Some(page)
}

pub(crate) fn channel_next(token: String, channel: &ChannelItem) -> String {
    Next::Channel {
        id: channel.id.clone(),
        name: channel.name.clone(),
        token,
    }
    .encode()
}

/// On a channel's own page the rows don't repeat whose they are.
pub(crate) fn fill_channel(items: &mut [Item], channel: &ChannelItem) {
    for item in items {
        let slot = match item {
            Item::Video(v) => &mut v.channel,
            Item::Playlist(p) => &mut p.channel,
            _ => continue,
        };
        let slot = slot.get_or_insert_with(|| ChannelRef {
            id: Some(channel.id.clone()),
            name: channel.name.clone(),
            avatar: channel.avatar.clone(),
            verified: channel.verified,
        });
        // Videos made together ("Blender Studio and Blender") come without a link.
        if slot.id.is_none() && slot.name.contains(&channel.name) {
            slot.id = Some(channel.id.clone());
            slot.avatar = slot.avatar.take().or_else(|| channel.avatar.clone());
        }
    }
}

pub(crate) fn playlist(v: &Value, id: &str, cx: Context) -> Option<PlaylistPage> {
    let header = v.get("header").unwrap_or(&Value::Null);
    let sidebar = v.get("sidebar").unwrap_or(&Value::Null);
    let info = at(v, &["metadata", "playlistMetadataRenderer"]).unwrap_or(&Value::Null);
    let contents = v.get("contents")?;
    let items = items(contents, cx);
    let owner = find(sidebar, "videoOwnerRenderer");
    let channel = owner
        .and_then(|o| {
            Some(ChannelRef {
                id: channel_id(o),
                name: text_of(o, "title")?,
                avatar: o.get("thumbnail").and_then(thumbnail),
                verified: false,
            })
        })
        .or_else(|| {
            let stack = find(header, "avatarStackViewModel")?;
            Some(ChannelRef {
                id: channel_id(stack),
                name: text_of(stack, "text")?,
                avatar: thumbnail(stack),
                verified: false,
            })
        });
    let count_text = find(sidebar, "stats")
        .and_then(|s| text(s.get(0)?))
        .or_else(|| {
            // "Playlist", "43 videos", "17,574,564 views"
            find_all(find(header, "metadataRows")?, "text")
                .into_iter()
                .filter_map(text)
                .find(|t| count(t, cx.language).is_some())
        });
    let count = count_text
        .as_deref()
        .and_then(|t| count(t, cx.language))
        .and_then(|n| u32::try_from(n).ok());
    let picture = find(header, "heroImage")
        .and_then(thumbnail)
        .or_else(|| thumbnail(find(sidebar, "playlistSidebarPrimaryInfoRenderer")?))
        .or_else(|| match items.first()? {
            Item::Video(v) => Some(v.thumbnail.clone()),
            _ => None,
        });
    Some(PlaylistPage {
        id: id.to_string(),
        title: str_of(info, "title")
            .or_else(|| find(header, "pageTitle").and_then(text))
            .or_else(|| find(header, "title").and_then(text))?,
        description: str_of(info, "description"),
        channel,
        thumbnail: picture.unwrap_or_default(),
        count,
        count_text,
        // A complete list has a token too, for suggestions YouTube shows below it.
        next: next_token(contents)
            .filter(|_| count.is_none_or(|n| (items.len() as u64) < u64::from(n)))
            .map(|t| Next::Browse(t).encode()),
        kind: if id.starts_with("OLAK5uy_") {
            PlaylistKind::Album
        } else {
            PlaylistKind::Playlist
        },
        items,
    })
}

/// A mix, which exists only next to a playing video. `after` cuts off what came before.
pub(crate) fn mix(
    v: &Value,
    id: &str,
    after: Option<(&str, u32)>,
    cx: Context,
) -> Option<PlaylistPage> {
    let list = at(
        v,
        &[
            "contents",
            "twoColumnWatchNextResults",
            "playlist",
            "playlist",
        ],
    )?;
    let mut items = items(list.get("contents")?, cx);
    let mut index = 0;
    if let Some((last, from)) = after {
        index = from;
        if let Some(at) = items.iter().position(|i| i.id() == last) {
            items.drain(..=at);
        }
    }
    let next = items.last().map(|last| {
        Next::Mix {
            id: id.to_string(),
            last: last.id().to_string(),
            index: index + items.len() as u32,
        }
        .encode()
    });
    Some(PlaylistPage {
        id: id.to_string(),
        title: text_of(list, "title").or_else(|| text_of(list, "titleText"))?,
        thumbnail: match items.first() {
            Some(Item::Video(v)) => v.thumbnail.clone(),
            _ => Thumbnail::default(),
        },
        kind: PlaylistKind::Mix,
        items,
        next,
        ..Default::default()
    })
}

/// The queue YouTube Music puts together around a song.
pub(crate) fn music_mix(v: &Value, id: &str, cx: Context) -> Option<PlaylistPage> {
    let list = find(v, "playlistPanelRenderer").or_else(|| find(v, "playlistPanelContinuation"))?;
    let items = items(list.get("contents")?, cx);
    let first = match items.first()? {
        Item::Song(s) => s.clone(),
        _ => return None,
    };
    Some(PlaylistPage {
        id: id.to_string(),
        title: text_of(list, "title").unwrap_or(first.title),
        thumbnail: first.thumbnail,
        kind: PlaylistKind::Mix,
        next: next_token(list).map(|t| Next::MusicWatch(t).encode()),
        items,
        ..Default::default()
    })
}
