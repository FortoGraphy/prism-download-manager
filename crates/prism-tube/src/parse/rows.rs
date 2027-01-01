//! The rows of lists. YouTube is moving from the old `…Renderer` rows to `lockupViewModel`, and
//! both can be on one page.

use super::Context;
use super::music;
use crate::json::*;
use crate::link::{is_channel_id, is_playlist_id, is_video_id};
use crate::model::*;
use crate::numbers::{count, duration};
use crate::thumbs::{listed, thumbnail, video_thumbnail};
use serde_json::Value;

pub(crate) enum Row {
    /// A row Prism knows. Empty when it couldn't be read or isn't for a list.
    Items(Vec<Item>),
    /// Something else, look inside.
    NotARow,
}

pub(crate) fn row(name: &str, v: &Value, cx: Context) -> Row {
    let item = match name {
        "videoRenderer"
        | "compactVideoRenderer"
        | "gridVideoRenderer"
        | "playlistVideoRenderer"
        | "playlistPanelVideoRenderer"
        | "videoCardRenderer"
        | "movieRenderer"
        | "compactMovieRenderer" => {
            // The queue of YouTube Music uses one of the names for songs.
            if music::is_song_row(v) {
                music::queue_row(v, cx).map(Item::Song)
            } else {
                video(v, cx).map(Item::Video)
            }
        }
        "reelItemRenderer" => short(v, cx).map(Item::Video),
        "shortsLockupViewModel" => short_lockup(v, cx).map(Item::Video),
        "lockupViewModel" => lockup(v, cx),
        "playlistRenderer"
        | "compactPlaylistRenderer"
        | "gridPlaylistRenderer"
        | "radioRenderer"
        | "compactRadioRenderer"
        | "gridRadioRenderer" => playlist(v, cx).map(Item::Playlist),
        "channelRenderer" | "gridChannelRenderer" | "miniChannelRenderer" => {
            channel(v, cx).map(Item::Channel)
        }
        "musicResponsiveListItemRenderer" => music::list_row(v, cx),
        "musicTwoRowItemRenderer" => music::card(v, cx),
        "musicCardShelfRenderer" => return Row::Items(music::top_result(v, cx)),
        _ => return Row::NotARow,
    };
    Row::Items(item.into_iter().collect())
}

/// A video in the old layout.
fn video(v: &Value, cx: Context) -> Option<VideoItem> {
    let id = v.get("videoId")?.as_str().filter(|id| is_video_id(id))?;
    let live = style(v, "LIVE");
    let starts_at = at(v, &["upcomingEventData", "startTime"])
        .and_then(number)
        .and_then(|s| i64::try_from(s.checked_mul(1000)?).ok());
    let views = text_of(v, "viewCountText");
    let short_views = text_of(v, "shortViewCountText");
    // Some answers have only the short one.
    let counted = views
        .as_deref()
        .or(short_views.as_deref())
        .and_then(|t| count(t, cx.language));
    let mut length = text_of(v, "lengthText");
    if length.is_none() {
        length = find(v, "thumbnailOverlayTimeStatusRenderer").and_then(|o| text_of(o, "text"));
    }
    Some(VideoItem {
        id: id.to_string(),
        title: text_of(v, "title")?,
        channel: byline(v),
        thumbnail: v
            .get("thumbnail")
            .and_then(thumbnail)
            .unwrap_or_else(|| video_thumbnail(id)),
        duration: length.and_then(|l| duration(&l)).or_else(|| {
            v.get("lengthSeconds")
                .and_then(number)
                .and_then(|s| u32::try_from(s).ok())
        }),
        views: counted,
        views_text: short_views.or(views),
        published_text: text_of(v, "publishedTimeText"),
        kind: match (live, starts_at.is_some() || style(v, "UPCOMING")) {
            (_, true) => VideoKind::Upcoming,
            (true, _) => VideoKind::Live,
            _ if style(v, "SHORTS") => VideoKind::Short,
            _ => VideoKind::Video,
        },
        starts_at,
        badges: badges(v.get("badges")),
        description: at_first(v, "detailedMetadataSnippets")
            .and_then(|s| text_of(s, "snippetText"))
            .or_else(|| text_of(v, "descriptionSnippet")),
        ..Default::default()
    })
}

/// Whether the mark in the corner of the thumbnail, or a badge, is of this kind.
fn style(v: &Value, kind: &str) -> bool {
    let overlay = v.get("thumbnailOverlays").is_some_and(|o| {
        find_all(o, "thumbnailOverlayTimeStatusRenderer")
            .iter()
            .any(|o| o.get("style").and_then(Value::as_str) == Some(kind))
    });
    let badge = v.get("badges").is_some_and(|b| {
        find_all(b, "style")
            .iter()
            .any(|s| s.as_str().is_some_and(|s| s.contains(kind)))
    });
    overlay || badge
}

fn badges(v: Option<&Value>) -> Vec<String> {
    let Some(v) = v else { return Vec::new() };
    find_all(v, "metadataBadgeRenderer")
        .into_iter()
        .filter(|b| {
            !b.get("style")
                .is_some_and(|s| s.to_string().contains("LIVE"))
        })
        .filter_map(|b| text_of(b, "label"))
        .collect()
}

fn at_first<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    v.get(key)?.as_array()?.first()
}

/// The channel under a row in the old layout.
fn byline(v: &Value) -> Option<ChannelRef> {
    let owner = ["ownerText", "longBylineText", "shortBylineText"]
        .iter()
        .find_map(|key| v.get(key))?;
    Some(ChannelRef {
        id: channel_id(owner),
        name: text(owner)?,
        avatar: v
            .get("channelThumbnailSupportedRenderers")
            .or_else(|| v.get("channelThumbnail"))
            .or_else(|| v.get("avatar"))
            .and_then(thumbnail),
        verified: is_verified(v.get("ownerBadges")),
    })
}

pub(crate) fn is_verified(badges: Option<&Value>) -> bool {
    badges.is_some_and(|b| {
        find_all(b, "style")
            .iter()
            .any(|s| s.as_str().is_some_and(|s| s.contains("VERIFIED")))
    })
}

fn short(v: &Value, cx: Context) -> Option<VideoItem> {
    let id = v.get("videoId")?.as_str().filter(|id| is_video_id(id))?;
    let views = text_of(v, "viewCountText");
    Some(VideoItem {
        id: id.to_string(),
        title: text_of(v, "headline")?,
        thumbnail: v
            .get("thumbnail")
            .and_then(thumbnail)
            .unwrap_or_else(|| video_thumbnail(id)),
        views: views.as_deref().and_then(|t| count(t, cx.language)),
        views_text: views,
        kind: VideoKind::Short,
        ..Default::default()
    })
}

fn short_lockup(v: &Value, cx: Context) -> Option<VideoItem> {
    let id = v
        .get("onTap")
        .and_then(|t| find_str(t, "videoId"))
        .filter(|id| is_video_id(id))?;
    // "6.7K views · 2d ago", or the views alone.
    let second = at(v, &["overlayMetadata", "secondRow"])
        .and_then(|row| find(row, "metadataParts"))
        .and_then(|parts| text_of(parts.get(0)?, "text"))
        .or_else(|| at(v, &["overlayMetadata", "secondaryText"]).and_then(text));
    let (views, published) = match second {
        Some(s) => match s.split_once(" · ") {
            Some((views, ago)) => (Some(views.to_string()), Some(ago.to_string())),
            None => (Some(s), None),
        },
        None => (None, None),
    };
    Some(VideoItem {
        id: id.to_string(),
        title: at(v, &["overlayMetadata", "primaryText"]).and_then(text)?,
        thumbnail: v
            .get("thumbnailViewModel")
            .or_else(|| v.get("thumbnail"))
            .and_then(thumbnail)
            .unwrap_or_else(|| video_thumbnail(id)),
        views: views.as_deref().and_then(|t| count(t, cx.language)),
        views_text: views,
        published_text: published,
        kind: VideoKind::Short,
        ..Default::default()
    })
}

/// The new layout for everything: `contentType` says what it is.
fn lockup(v: &Value, cx: Context) -> Option<Item> {
    let id = v.get("contentId")?.as_str()?;
    let kind = v.get("contentType").and_then(Value::as_str).unwrap_or("");
    let metadata = find(v, "lockupMetadataViewModel")?;
    let title = text_of(metadata, "title")?;
    if kind.ends_with("_CHANNEL") {
        return lockup_channel(id, title, metadata, cx).map(Item::Channel);
    }
    let video = kind.ends_with("_VIDEO") || kind.ends_with("_SHORT") || kind.ends_with("_MOVIE");
    if video || (kind.is_empty() && is_video_id(id)) {
        return lockup_video(id, title, v, metadata, cx).map(Item::Video);
    }
    lockup_playlist(id, title, kind, v, metadata, cx).map(Item::Playlist)
}

/// The rows of text under a lockup's title, only those with some.
fn text_rows(metadata: &Value) -> Vec<Vec<&Value>> {
    let Some(rows) = find(metadata, "metadataRows").and_then(Value::as_array) else {
        return Vec::new();
    };
    rows.iter()
        .filter_map(|row| {
            let parts: Vec<&Value> = row
                .get("metadataParts")?
                .as_array()?
                .iter()
                .filter(|p| p.get("text").and_then(text).is_some())
                .collect();
            (!parts.is_empty()).then_some(parts)
        })
        .collect()
}

fn lockup_channel_ref(metadata: &Value, row: Option<&Vec<&Value>>) -> Option<ChannelRef> {
    let part = *row?.first()?;
    let avatar = metadata.get("image");
    Some(ChannelRef {
        id: channel_id(part).or_else(|| avatar.and_then(channel_id)),
        name: text_of(part, "text")?,
        avatar: avatar.and_then(thumbnail),
        verified: find_str(part, "name").is_some_and(|icon| icon.starts_with("CHECK_CIRCLE")),
    })
}

fn lockup_video(
    id: &str,
    title: String,
    v: &Value,
    metadata: &Value,
    cx: Context,
) -> Option<VideoItem> {
    if !is_video_id(id) {
        return None;
    }
    let image = v.get("contentImage");
    let marks = image
        .map(|i| find_all(i, "thumbnailBadgeViewModel"))
        .unwrap_or_default();
    let mark_style = |m: &Value| {
        m.get("badgeStyle")
            .map(Value::to_string)
            .unwrap_or_default()
    };
    let length = marks.iter().find_map(|m| duration(&text_of(m, "text")?));
    let live = marks.iter().any(|m| mark_style(m).contains("_LIVE"));
    let short = marks.iter().any(|m| mark_style(m).contains("SHORTS"));
    // A thumbnail always carries its length. Other words there mean it hasn't started.
    let upcoming = length.is_none()
        && !live
        && !short
        && marks
            .iter()
            .any(|m| text_of(m, "text").is_some_and(|t| !t.chars().any(|c| c.is_ascii_digit())));
    let kind = match (live, short, upcoming) {
        (true, ..) => VideoKind::Live,
        (_, true, _) => VideoKind::Short,
        (_, _, true) => VideoKind::Upcoming,
        _ => VideoKind::Video,
    };

    let mut rows = text_rows(metadata);
    // On a channel's own page the rows start right with the numbers, sometimes even next to the
    // channel's picture.
    let has_channel = rows.len() > 1
        || rows.first().is_some_and(|r| {
            let name = text_of(r[0], "text").unwrap_or_default();
            let alone = r.len() == 1 && count(&name, cx.language).is_none();
            channel_id(r[0]).is_some() || (alone && metadata.get("image").is_some())
        });
    let channel = has_channel
        .then(|| lockup_channel_ref(metadata, rows.first()))
        .flatten();
    if channel.is_some() {
        rows.remove(0);
    }
    let (views_text, published_text) = numbers(rows.first(), kind);
    Some(VideoItem {
        id: id.to_string(),
        title,
        channel,
        thumbnail: image
            .and_then(thumbnail)
            .unwrap_or_else(|| video_thumbnail(id)),
        duration: length,
        views: views_text.as_deref().and_then(|t| count(t, cx.language)),
        views_text,
        published_text,
        kind,
        badges: find_all(metadata, "badgeViewModel")
            .into_iter()
            .filter_map(|b| text_of(b, "badgeText"))
            .collect(),
        ..Default::default()
    })
}

/// Views and age out of a row of texts: usually both in this order, sometimes one of them.
fn numbers(row: Option<&Vec<&Value>>, kind: VideoKind) -> (Option<String>, Option<String>) {
    let Some(row) = row else { return (None, None) };
    let text = |part: &Value| text_of(part, "text");
    match row.as_slice() {
        [views, age, ..] => (text(views), text(age)),
        [one] if kind == VideoKind::Live => (text(one), None),
        // Only the views come with a small play icon.
        [one] if one.get("leadingIcon").is_some() => (text(one), None),
        [one] if one.get("accessibilityLabel").is_some() || kind == VideoKind::Upcoming => {
            (None, text(one))
        }
        [one] => (text(one), None),
        [] => (None, None),
    }
}

fn lockup_playlist(
    id: &str,
    title: String,
    kind: &str,
    v: &Value,
    metadata: &Value,
    cx: Context,
) -> Option<PlaylistItem> {
    if !is_playlist_id(id) {
        return None;
    }
    let image = v.get("contentImage");
    let count_text = image
        .map(|i| find_all(i, "thumbnailBadgeViewModel"))
        .unwrap_or_default()
        .into_iter()
        .find_map(|b| text_of(b, "text"));
    let kind = if kind.ends_with("_MIX") || (id.starts_with("RD") && !id.starts_with("RDCLAK")) {
        PlaylistKind::Mix
    } else if kind.ends_with("_ALBUM") || id.starts_with("OLAK5uy_") {
        PlaylistKind::Album
    } else if kind.ends_with("_PODCAST") {
        PlaylistKind::Podcast
    } else {
        PlaylistKind::Playlist
    };
    // The channel is the first text that leads to one; on a channel's own page the word
    // "Playlist" does too, but there it stands alone.
    let rows = text_rows(metadata);
    let channel = rows
        .first()
        .filter(|r| r.len() > 1 && channel_id(r[0]).is_some())
        .and_then(|r| lockup_channel_ref(metadata, Some(r)));
    Some(PlaylistItem {
        id: id.to_string(),
        title,
        channel,
        thumbnail: image.and_then(listed)?,
        count: match kind {
            // A mix has no end; its badge says "Mix" or "50+".
            PlaylistKind::Mix => None,
            _ => count_text
                .as_deref()
                .and_then(|t| count(t, cx.language))
                .and_then(|n| u32::try_from(n).ok()),
        },
        count_text,
        first_video_id: v
            .get("itemPlayback")
            .or_else(|| v.get("rendererContext"))
            .and_then(|p| find_str(p, "videoId"))
            .map(str::to_string),
        kind,
    })
}

fn lockup_channel(id: &str, name: String, metadata: &Value, cx: Context) -> Option<ChannelItem> {
    if !is_channel_id(id) {
        return None;
    }
    let mut channel = ChannelItem {
        id: id.to_string(),
        name,
        avatar: metadata.get("image").and_then(thumbnail),
        ..Default::default()
    };
    for part in text_rows(metadata).concat() {
        handle_or_subscribers(&mut channel, text_of(part, "text"), cx);
    }
    Some(channel)
}

/// YouTube puts the handle, the subscribers and the videos in changing order and even under each
/// other's names.
pub(crate) fn handle_or_subscribers(channel: &mut ChannelItem, text: Option<String>, cx: Context) {
    let Some(text) = text else { return };
    if text.starts_with('@') {
        channel.handle.get_or_insert(text);
    } else if channel.subscribers_text.is_none()
        && let Some(n) = count(&text, cx.language)
    {
        channel.subscribers = Some(n);
        channel.subscribers_text = Some(text);
    }
}

fn channel(v: &Value, cx: Context) -> Option<ChannelItem> {
    let id = v
        .get("channelId")
        .and_then(Value::as_str)
        .filter(|id| is_channel_id(id))?;
    let mut channel = ChannelItem {
        id: id.to_string(),
        name: text_of(v, "title").or_else(|| text_of(v, "displayName"))?,
        avatar: v.get("thumbnail").and_then(thumbnail),
        description: text_of(v, "descriptionSnippet"),
        verified: is_verified(v.get("ownerBadges")),
        ..Default::default()
    };
    // In search the handle is in `subscriberCountText` and the subscribers in `videoCountText`,
    // on channel pages both are where they should be.
    handle_or_subscribers(&mut channel, text_of(v, "subscriberCountText"), cx);
    handle_or_subscribers(&mut channel, text_of(v, "videoCountText"), cx);
    Some(channel)
}

fn playlist(v: &Value, cx: Context) -> Option<PlaylistItem> {
    let id = v
        .get("playlistId")
        .and_then(Value::as_str)
        .filter(|id| is_playlist_id(id))?;
    let count_text = text_of(v, "videoCountText").or_else(|| text_of(v, "videoCountShortText"));
    let count = v
        .get("videoCount")
        .and_then(number)
        .or_else(|| count(count_text.as_deref()?, cx.language));
    let mix = id.starts_with("RD") && !id.starts_with("RDCLAK");
    Some(PlaylistItem {
        id: id.to_string(),
        title: text_of(v, "title")?,
        channel: byline(v),
        thumbnail: v
            .get("thumbnails")
            .or_else(|| v.get("thumbnail"))
            .and_then(listed)
            .or_else(|| listed(v))?,
        count: count.filter(|_| !mix).and_then(|n| u32::try_from(n).ok()),
        count_text,
        first_video_id: v
            .get("navigationEndpoint")
            .and_then(|n| find_str(n, "videoId"))
            .map(str::to_string),
        kind: if mix {
            PlaylistKind::Mix
        } else {
            PlaylistKind::Playlist
        },
    })
}
