//! The page of a video, put together from two answers: `next` (texts, related videos, comments)
//! and `player` (exact numbers, times and whether it can be played at all).

use super::{Context, different_items, next_token};
use crate::json::*;
use crate::model::*;
use crate::next::Next;
use crate::numbers::{count, duration, iso};
use crate::thumbs::{thumbnail, video_thumbnail};
use serde_json::Value;
use url::Url;

/// None when the answer has no video in it.
pub(crate) fn page(next: &Value, player: &Value, id: &str, cx: Context) -> Option<VideoPage> {
    let content = next.get("contents")?;
    let primary = find(content, "videoPrimaryInfoRenderer")?;
    let secondary = find(content, "videoSecondaryInfoRenderer");
    let details = player.get("videoDetails").unwrap_or(&Value::Null);
    let more = at(player, &["microformat", "playerMicroformatRenderer"]).unwrap_or(&Value::Null);
    let flag = |v: &Value, key: &str| v.get(key).and_then(Value::as_bool) == Some(true);

    let on_air = flag(details, "isLive")
        || at(more, &["liveBroadcastDetails", "isLiveNow"]).and_then(Value::as_bool) == Some(true);
    let kind = if flag(details, "isUpcoming") {
        VideoKind::Upcoming
    } else if on_air {
        VideoKind::Live
    } else if flag(more, "isShortsEligible") {
        VideoKind::Short
    } else {
        VideoKind::Video
    };
    let watching = matches!(kind, VideoKind::Live | VideoKind::Upcoming);

    let counter = primary.get("viewCount");
    let exact = counter.and_then(|c| find(c, "viewCount")).and_then(text);
    let short = counter
        .and_then(|c| find(c, "shortViewCount"))
        .and_then(text);
    let counted = exact.as_deref().and_then(|t| count(t, cx.language));
    let likes = find(primary, "likeButtonViewModel")
        .and_then(|b| find(b, "buttonViewModel"))
        .and_then(|b| str_of(b, "title"));
    let likes_counted = likes.as_deref().and_then(|t| count(t, cx.language));

    let (playability, reason) = playability(player);
    let related = at(content, &["twoColumnWatchNextResults", "secondaryResults"]);
    Some(VideoPage {
        id: id.to_string(),
        title: text_of(primary, "title").or_else(|| str_of(details, "title"))?,
        description: secondary
            .and_then(|s| s.get("attributedDescription"))
            .map(plain_text)
            .or_else(|| text_of(secondary?, "description"))
            .or_else(|| str_of(details, "shortDescription"))
            .unwrap_or_default(),
        channel: secondary.and_then(|s| owner(s, cx)),
        thumbnail: details
            .get("thumbnail")
            .and_then(thumbnail)
            .unwrap_or_else(|| video_thumbnail(id)),
        duration: details
            .get("lengthSeconds")
            .and_then(number)
            .filter(|n| *n > 0 && !watching)
            .and_then(|n| u32::try_from(n).ok()),
        views: if watching {
            counted
        } else {
            details.get("viewCount").and_then(number).or(counted)
        },
        views_text: short.or(exact),
        likes: more.get("likeCount").and_then(number).or(likes_counted),
        // Without likes the button says "Like".
        likes_text: likes.filter(|_| likes_counted.is_some()),
        published_at: str_of(more, "publishDate").and_then(|t| iso(&t)),
        published_text: text_of(primary, "dateText"),
        category: str_of(more, "category"),
        kind,
        starts_at: at(more, &["liveBroadcastDetails", "startTimestamp"])
            .and_then(Value::as_str)
            .filter(|_| kind == VideoKind::Upcoming)
            .and_then(iso),
        playability,
        playability_reason: reason,
        chapters: chapters(next),
        related: related.map(|r| different_items(r, cx)).unwrap_or_default(),
        related_next: related
            .and_then(next_token)
            .map(|t| Next::Watch(t).encode()),
        comments: comments(content),
    })
}

fn owner(secondary: &Value, cx: Context) -> Option<ChannelItem> {
    let v = find(secondary, "videoOwnerRenderer")?;
    let subscribers_text = text_of(v, "subscriberCountText");
    Some(ChannelItem {
        id: channel_id(v)?,
        name: text_of(v, "title")?,
        handle: find_str(v, "canonicalBaseUrl")
            .and_then(|u| u.strip_prefix('/'))
            .filter(|u| u.starts_with('@'))
            .map(str::to_string),
        avatar: v.get("thumbnail").and_then(thumbnail),
        subscribers: subscribers_text
            .as_deref()
            .and_then(|t| count(t, cx.language)),
        subscribers_text,
        description: None,
        verified: super::rows::is_verified(v.get("badges")),
    })
}

fn comments(content: &Value) -> Option<String> {
    find_all(content, "itemSectionRenderer")
        .into_iter()
        .find(|s| {
            s.get("sectionIdentifier").and_then(Value::as_str) == Some("comment-item-section")
        })
        .and_then(next_token)
}

/// Chapters the author wrote into the description, or the ones YouTube found itself.
fn chapters(next: &Value) -> Vec<Chapter> {
    let maps = find(next, "markersMap")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    ["DESCRIPTION_CHAPTERS", "AUTO_CHAPTERS"]
        .iter()
        .filter_map(|key| {
            maps.iter()
                .find(|m| m.get("key").and_then(Value::as_str) == Some(key))
        })
        .map(|map| {
            find_all(map, "chapterRenderer")
                .into_iter()
                .filter_map(|c| {
                    Some(Chapter {
                        title: text_of(c, "title")?,
                        start: u32::try_from(number(c.get("timeRangeStartMillis")?)? / 1000)
                            .ok()?,
                        thumbnail: c.get("thumbnail").and_then(thumbnail),
                    })
                })
                .collect::<Vec<_>>()
        })
        .find(|list| !list.is_empty())
        .unwrap_or_default()
}

/// What stands in the way of playing it. The answer has to be in English.
pub(crate) fn playability(player: &Value) -> (Playability, Option<String>) {
    let Some(status) = player.get("playabilityStatus") else {
        return (Playability::Unknown, None);
    };
    let reason = text_of(status, "reason");
    let words = reason.as_deref().unwrap_or_default().to_lowercase();
    let what = match status.get("status").and_then(Value::as_str) {
        Some("OK") => return (Playability::Playable, None),
        // The web player would ask for the streams once more with its own proof. The page itself
        // is complete and the video can be watched by anyone.
        Some("UNPLAYABLE") if words.contains("needs to be reloaded") => {
            return (Playability::Playable, None);
        }
        Some("LIVE_STREAM_OFFLINE") => Playability::NotStarted,
        Some("AGE_VERIFICATION_REQUIRED" | "AGE_CHECK_REQUIRED") => Playability::AgeRestricted,
        Some("LOGIN_REQUIRED") if words.contains("your age") => Playability::AgeRestricted,
        Some("LOGIN_REQUIRED") if words.contains("private") => Playability::Private,
        Some("LOGIN_REQUIRED") => Playability::Blocked,
        Some(_) => Playability::Unavailable,
        None => Playability::Unknown,
    };
    (what, reason)
}

/// A video from the `player` answer alone, for entries saved with nothing but an id.
pub(crate) fn brief(player: &Value) -> Option<VideoItem> {
    let v = player.get("videoDetails")?;
    let id = v.get("videoId")?.as_str()?;
    let more = at(player, &["microformat", "playerMicroformatRenderer"]).unwrap_or(&Value::Null);
    Some(VideoItem {
        id: id.to_string(),
        title: str_of(v, "title")?,
        channel: str_of(v, "author").map(|name| ChannelRef {
            id: str_of(v, "channelId"),
            name,
            ..Default::default()
        }),
        thumbnail: v
            .get("thumbnail")
            .and_then(thumbnail)
            .unwrap_or_else(|| video_thumbnail(id)),
        duration: v
            .get("lengthSeconds")
            .and_then(number)
            .filter(|n| *n > 0)
            .and_then(|n| u32::try_from(n).ok()),
        views: v.get("viewCount").and_then(number),
        published_at: str_of(more, "publishDate").and_then(|t| iso(&t)),
        ..Default::default()
    })
}

/// A text with links, as the author wrote it. YouTube shortens the addresses it shows
/// ("https://stud…"), the whole ones are in the list of links next to the text.
pub(crate) fn plain_text(v: &Value) -> String {
    let Some(shown) = v.get("content").and_then(Value::as_str) else {
        return text(v).unwrap_or_default();
    };
    let Some(links) = v.get("commandRuns").and_then(Value::as_array) else {
        return shown.trim().to_string();
    };
    // Positions count UTF-16 units.
    let units: Vec<u16> = shown.encode_utf16().collect();
    let mut out: Vec<u16> = Vec::with_capacity(units.len());
    let mut done = 0;
    for link in links {
        let place = |key: &str| {
            let n = link.get(key)?.as_u64()?;
            usize::try_from(n).ok()
        };
        let (Some(start), Some(length)) = (place("startIndex"), place("length")) else {
            continue;
        };
        let Some(end) = start.checked_add(length).filter(|e| *e <= units.len()) else {
            continue;
        };
        if start < done {
            continue;
        }
        let label = String::from_utf16_lossy(&units[start..end]);
        let Some(address) = link.get("onTap").and_then(|t| address(t, &label)) else {
            continue;
        };
        out.extend(&units[done..start]);
        out.extend(address.encode_utf16());
        done = end;
    }
    out.extend(&units[done..]);
    String::from_utf16_lossy(&out).trim().to_string()
}

/// The address behind a link, None when its label says it better (timestamps, @names, #tags).
fn address(tap: &Value, label: &str) -> Option<String> {
    let label = label.trim();
    if label.starts_with(['@', '#']) || duration(label).is_some() {
        return None;
    }
    if let Some(url) = find(tap, "urlEndpoint").and_then(|e| e.get("url")?.as_str()) {
        let url = Url::parse(url).ok()?;
        // Links outside go through youtube.com/redirect.
        let target = (url.path() == "/redirect")
            .then(|| url.query_pairs().find(|(k, _)| k == "q"))
            .flatten()
            .map(|(_, v)| v.into_owned());
        return Some(target.unwrap_or_else(|| url.to_string()));
    }
    let watch = find(tap, "watchEndpoint").or_else(|| find(tap, "reelWatchEndpoint"))?;
    let id = watch.get("videoId")?.as_str()?;
    Some(format!("https://www.youtube.com/watch?v={id}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn whole_links_in_descriptions() {
        // "🎬" takes two UTF-16 units.
        let v = json!({
            "content": "🎬 https://stud... at 1:23 by @blender, see  • Spring  #b3d",
            "commandRuns": [
                {"startIndex": 3, "length": 15, "onTap": {"innertubeCommand": {"urlEndpoint": {
                    "url": "https://www.youtube.com/redirect?event=d&q=https%3A%2F%2Fstudio.blender.org%2Ffilms"}}}},
                {"startIndex": 22, "length": 4, "onTap": {"innertubeCommand": {"watchEndpoint": {
                    "videoId": "aqz-KE-bpKQ", "startTimeSeconds": 83}}}},
                {"startIndex": 30, "length": 8, "onTap": {"innertubeCommand": {"browseEndpoint": {}}}},
                {"startIndex": 44, "length": 10, "onTap": {"innertubeCommand": {"watchEndpoint": {
                    "videoId": "WhWc3b3KhnY"}}}},
            ]
        });
        assert_eq!(
            plain_text(&v),
            "🎬 https://studio.blender.org/films at 1:23 by @blender, see \
             https://www.youtube.com/watch?v=WhWc3b3KhnY #b3d"
        );
    }

    #[test]
    fn nonsense_positions_do_no_harm() {
        let v = json!({"content": "short", "commandRuns": [
            {"startIndex": 3, "length": 900, "onTap": {"urlEndpoint": {"url": "https://a.b/"}}},
            {"startIndex": u64::MAX, "length": 5, "onTap": {}},
            {"length": 5},
        ]});
        assert_eq!(plain_text(&v), "short");
    }

    #[test]
    fn why_a_video_does_not_play() {
        let what = |status: &str, reason: &str| {
            playability(&json!({"playabilityStatus": {"status": status, "reason": reason}})).0
        };
        assert_eq!(what("OK", ""), Playability::Playable);
        assert_eq!(
            what("UNPLAYABLE", "The page needs to be reloaded."),
            Playability::Playable
        );
        assert_eq!(
            what("LOGIN_REQUIRED", "Private video"),
            Playability::Private
        );
        assert_eq!(
            what("LOGIN_REQUIRED", "Sign in to confirm your age"),
            Playability::AgeRestricted
        );
        assert_eq!(
            what(
                "LOGIN_REQUIRED",
                "Sign in to confirm you\u{2019}re not a bot"
            ),
            Playability::Blocked
        );
        assert_eq!(
            what(
                "UNPLAYABLE",
                "Join this channel to get access to members-only content"
            ),
            Playability::Unavailable
        );
        assert_eq!(playability(&json!({})).0, Playability::Unknown);
    }
}
