//! The newest videos of a channel from its Atom feed: a few kilobytes with exact times, 15
//! videos long. It has no durations and doesn't say what is live.

use crate::link::is_video_id;
use crate::model::*;
use crate::numbers::iso;
use crate::thumbs::video_thumbnail;
use quick_xml::events::Event;
use quick_xml::reader::Reader;

pub(crate) fn address(channel_id: &str) -> String {
    format!("https://www.youtube.com/feeds/videos.xml?channel_id={channel_id}")
}

/// YouTube sends 15.
const VIDEOS: usize = 50;
/// Letters of a description: a list shows two lines of it, and with hundreds of channels the whole
/// ones would take most of the memory.
const DESCRIPTION: usize = 300;

/// Newest first, each video once: two channels that made one together both have it.
pub(crate) fn newest(videos: &mut Vec<VideoItem>, most: usize) {
    videos.sort_by_key(|v| std::cmp::Reverse(v.published_at));
    let mut seen = std::collections::HashSet::new();
    videos.retain(|v| seen.insert(v.id.clone()));
    videos.truncate(most);
}

impl Feed {
    /// Puts back what the last feed had from the channels that didn't answer now, so a bad
    /// connection takes nothing off the screen.
    pub fn keep_saved(&mut self, saved: Vec<VideoItem>) {
        let silent: std::collections::HashSet<&str> = self
            .failed
            .iter()
            // This one did answer: the channel is gone, and its videos with it.
            .filter(|f| f.error != crate::TubeError::NotFound)
            .map(|f| f.channel_id.as_str())
            .collect();
        let from = |v: &VideoItem| v.channel.as_ref()?.id.clone();
        self.videos.extend(
            saved
                .into_iter()
                .filter(|v| from(v).is_some_and(|id| silent.contains(id.as_str()))),
        );
        newest(&mut self.videos, FEED_LIMIT);
    }
}

/// None when it isn't a feed at all.
pub(crate) fn parse(xml: &str, channel_id: &str) -> Option<Vec<VideoItem>> {
    let mut reader = Reader::from_str(xml);
    let mut videos = Vec::new();
    let mut is_feed = false;
    let mut entry: Option<VideoItem> = None;
    let mut author = String::new();
    let mut words = String::new();
    loop {
        match reader.read_event().ok()? {
            Event::Start(e) => {
                words.clear();
                match e.name().into_inner() {
                    "feed" => is_feed = true,
                    "entry" => entry = Some(VideoItem::default()),
                    _ => {}
                }
            }
            Event::Empty(e) => {
                let Some(video) = &mut entry else { continue };
                let attribute = |name: &str| {
                    let value = e.try_get_attribute(name).ok()??;
                    value
                        .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                        .ok()
                };
                match e.name().into_inner() {
                    "link" if attribute("href").is_some_and(|h| h.contains("/shorts/")) => {
                        video.kind = VideoKind::Short;
                    }
                    "media:statistics" => {
                        video.views = attribute("views").and_then(|v| v.parse().ok());
                    }
                    _ => {}
                }
            }
            Event::Text(t) => words.push_str(&t.xml_content(quick_xml::XmlVersion::Implicit1_0)),
            Event::CData(t) => words.push_str(&t),
            Event::GeneralRef(r) => match r.resolve_char_ref().ok()? {
                Some(c) => words.push(c),
                None => words.push_str(quick_xml::escape::resolve_predefined_entity(&r)?),
            },
            Event::End(e) => {
                let value = std::mem::take(&mut words);
                let value = value.trim();
                match (e.name().into_inner(), &mut entry) {
                    ("yt:videoId", Some(v)) => v.id = value.to_string(),
                    ("title", Some(v)) => v.title = value.to_string(),
                    ("published", Some(v)) => v.published_at = iso(value),
                    ("media:description", Some(v)) if !value.is_empty() => {
                        v.description = Some(value.chars().take(DESCRIPTION).collect());
                    }
                    ("name", _) => author = value.to_string(),
                    ("entry", _) => {
                        let Some(mut v) = entry.take() else { continue };
                        if is_video_id(&v.id) && !v.title.is_empty() && videos.len() < VIDEOS {
                            v.thumbnail = video_thumbnail(&v.id);
                            v.channel = Some(ChannelRef {
                                id: Some(channel_id.to_string()),
                                name: author.clone(),
                                ..Default::default()
                            });
                            videos.push(v);
                        }
                    }
                    _ => {}
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    is_feed.then_some(videos)
}

/// Durations, view texts and live marks from the channel's page added to the feed's entries.
pub(crate) fn enrich(feed: &mut [VideoItem], page: Vec<VideoItem>) {
    for from in page {
        let Some(v) = feed.iter_mut().find(|v| v.id == from.id) else {
            continue;
        };
        v.duration = from.duration;
        v.views_text = from.views_text;
        v.published_text = from.published_text;
        v.thumbnail = from.thumbnail;
        v.kind = from.kind;
        v.starts_at = from.starts_at;
        v.badges = from.badges;
        if let (Some(to), Some(from)) = (&mut v.channel, from.channel) {
            to.avatar = from.avatar;
            to.verified = from.verified;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHANNEL: &str = "UCz75RVbH8q2jdBJ4SnwuZZQ";

    #[test]
    fn a_real_feed() {
        let videos = parse(include_str!("../tests/data/feed.xml"), CHANNEL).unwrap();
        assert_eq!(videos.len(), 2);
        let short = &videos[0];
        assert_eq!(short.id, "SZ3PLC6Q8Ao");
        assert_eq!(short.kind, VideoKind::Short);
        assert_eq!(short.published_at, Some(1_797_867_754_000));
        assert_eq!(short.views, Some(6738));
        assert_eq!(videos[1].kind, VideoKind::Video);
        // An entity in the title.
        assert_eq!(
            videos[1].title,
            "Training Galore & DOGWALK XR - Blender Studio Log 33"
        );
        assert_eq!(videos[1].channel.as_ref().unwrap().name, "Blender Studio");
    }

    #[test]
    fn not_a_feed() {
        for text in [
            "",
            "<html><body>Error 404</body></html>",
            "{}",
            "<feed><entry></feed>",
        ] {
            assert_eq!(parse(text, CHANNEL), None, "{text}");
        }
        assert_eq!(parse("<feed></feed>", CHANNEL), Some(Vec::new()));
    }

    #[test]
    fn a_long_feed_is_cut() {
        let entry = |n: usize| {
            format!(
                "<entry><yt:videoId>video{n:06}</yt:videoId><title>T</title>\
                 <media:description>{}</media:description></entry>",
                "ž".repeat(5000)
            )
        };
        let text: String = (0..80).map(entry).collect();
        let videos = parse(&format!("<feed>{text}</feed>"), CHANNEL).unwrap();
        assert_eq!(videos.len(), VIDEOS);
        let description = videos[0].description.as_ref().unwrap();
        assert_eq!(description.chars().count(), DESCRIPTION);
    }

    /// The network drops after the first channels answered: the others keep their videos.
    #[test]
    fn silent_channels_keep_what_was_saved() {
        let video = |id: &str, channel: &str, at: i64| VideoItem {
            id: id.into(),
            channel: Some(ChannelRef {
                id: Some(channel.into()),
                ..Default::default()
            }),
            published_at: Some(at),
            ..Default::default()
        };
        let failure = |channel: &str, error: crate::TubeError| FeedFailure {
            channel_id: channel.into(),
            error,
        };
        let mut feed = Feed {
            videos: vec![video("new", "answered", 9), video("both", "answered", 5)],
            failed: vec![
                failure("silent", crate::TubeError::Offline),
                failure("gone", crate::TubeError::NotFound),
            ],
            stopped: None,
        };
        feed.keep_saved(vec![
            video("saved", "silent", 7),
            video("both", "silent", 5),
            video("deleted", "answered", 8),
            video("dead", "gone", 6),
            video("other", "unsubscribed", 6),
        ]);
        let ids: Vec<&str> = feed.videos.iter().map(|v| v.id.as_str()).collect();
        assert_eq!(ids, ["new", "saved", "both"]);
    }

    #[test]
    fn details_go_to_their_videos() {
        let mut feed = parse(include_str!("../tests/data/feed.xml"), CHANNEL).unwrap();
        let page = vec![VideoItem {
            id: feed[1].id.clone(),
            duration: Some(631),
            ..Default::default()
        }];
        enrich(&mut feed, page);
        assert_eq!(feed[1].duration, Some(631));
        assert_eq!(feed[0].duration, None);
        assert!(feed[1].published_at.is_some());
    }
}
