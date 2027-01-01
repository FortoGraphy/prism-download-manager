//! Posts with several videos that have no address of their own (Instagram, X, Facebook, …): one
//! video out of yt-dlp's answer about all of them. Their addresses are made by [`crate::clips`].

use serde_json::Value;

use crate::clips::{clip_address, split_clip};
use crate::{Result, VideoError};

/// The address of the `place`th video (from 1) of the post at `page`.
pub fn address(page: &str, place: usize) -> String {
    clip_address(page, u32::try_from(place).unwrap_or(u32::MAX))
}

/// The post's own address, and which of its videos is meant.
pub fn split(url: &str) -> (&str, Option<usize>) {
    let (page, place) = split_clip(url);
    (page, place.and_then(|n| usize::try_from(n).ok()))
}

/// Whether yt-dlp's answer is a list of videos, also of only one.
pub(crate) fn is_list(json: &str) -> bool {
    #[derive(serde::Deserialize)]
    struct Answer {
        #[serde(rename = "_type")]
        kind: Option<String>,
    }
    serde_json::from_str::<Answer>(json)
        .is_ok_and(|a| matches!(a.kind.as_deref(), Some("playlist" | "multi_video")))
}

/// The answer about one video of the post, out of yt-dlp's answer (`json`) about all of it.
pub(crate) fn one_of(json: &str, page: &str, place: usize) -> Result<String> {
    let gone = || VideoError::Other("yt-dlp: this video was removed from the post".into());
    let mut post: Value = serde_json::from_str(json)?;
    let several = matches!(
        post.get("_type").and_then(Value::as_str),
        Some("playlist" | "multi_video")
    );
    let mut one = if several {
        let entries = post.get_mut("entries").and_then(Value::as_array_mut);
        let entries = entries.ok_or_else(gone)?;
        let named = |e: &Value| {
            e.get("playlist_index").and_then(Value::as_u64) == u64::try_from(place).ok()
        };
        let at = entries.iter().position(named).unwrap_or(place - 1);
        entries.get_mut(at).map(Value::take).ok_or_else(gone)?
    } else if place == 1 {
        post
    } else {
        return Err(gone());
    };
    let fields = one.as_object_mut().ok_or_else(gone)?;
    // It isn't a part of a playlist, and its name must not say so.
    fields.retain(|k, _| !k.starts_with("playlist") && k != "n_entries");
    fields.insert("webpage_url".into(), address(page, place).into());
    Ok(one.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Probe, parse_probe_json};

    const PAGE: &str = "https://www.instagram.com/p/abc/";

    fn post() -> String {
        let video = |n: u32| {
            serde_json::json!({
                "id": format!("v{n}"), "title": "Video by nasa", "webpage_url": PAGE,
                "extractor": "Instagram", "playlist_index": n, "playlist": "Post by nasa",
                "url": format!("https://cdn.test/{n}.mp4"),
                "formats": [{"format_id": "1", "url": format!("https://cdn.test/{n}.mp4"),
                    "ext": "mp4", "vcodec": "avc1", "acodec": "mp4a", "height": 640}],
            })
        };
        // The second thing in the post is a photo: yt-dlp leaves it out.
        serde_json::json!({
            "_type": "playlist", "id": "abc", "title": "Post by nasa", "webpage_url": PAGE,
            "entries": [video(1), null, video(3)],
        })
        .to_string()
    }

    #[test]
    fn an_address_says_which_video() {
        let second = address("https://x.com/nasa/status/1", 2);
        assert_eq!(second, "https://x.com/nasa/status/1#prism-clip=2");
        assert_eq!(split(&second), ("https://x.com/nasa/status/1", Some(2)));
        for plain in [PAGE, "https://a.b/#prism-clip=0", "https://a.b/#t=2"] {
            assert_eq!(split(plain), (plain, None));
        }
    }

    #[test]
    fn each_video_of_a_post_has_its_own_address() {
        let Probe::Playlist(p) = parse_probe_json(&post()).unwrap() else {
            panic!("several videos");
        };
        let urls: Vec<_> = p.entries.iter().map(|e| e.url.as_str()).collect();
        assert_eq!(urls, [address(PAGE, 1), address(PAGE, 3)]);
    }

    /// yt-dlp numbers what it finds on an ordinary page: "Trip (1)" with nothing else there.
    #[test]
    fn the_only_video_of_a_page_has_no_number() {
        let video = |n: u32, title: &str| {
            serde_json::json!({
                "id": format!("trip-{n}"), "title": title, "webpage_url": "https://a.test/trip",
                "extractor": "generic", "extractor_key": "Generic",
                "url": format!("https://a.test/{n}.mp4"), "ext": "mp4",
                "formats": [{"format_id": "0", "url": format!("https://a.test/{n}.mp4"), "ext": "mp4"}],
            })
        };
        let title = |json: Value| match parse_probe_json(&json.to_string()).unwrap() {
            Probe::Video(v) => v.title,
            Probe::Playlist(_) => panic!("one video"),
        };
        assert_eq!(title(video(1, "Trip (1)")), "Trip");
        // The page itself is called that.
        assert_eq!(title(video(1, "Trip (1) (1)")), "Trip (1)");
        let mut own = video(1, "Trip (1)");
        own["extractor"] = "Vimeo".into();
        assert_eq!(title(own), "Trip (1)");
        // One of two keeps its place.
        let page = serde_json::json!({
            "_type": "playlist", "id": "trip", "title": "Trip", "extractor": "generic",
            "webpage_url": "https://a.test/trip",
            "entries": [video(1, "Trip (1)"), video(2, "Trip (2)")],
        });
        let first = one_of(&page.to_string(), "https://a.test/trip", 1).unwrap();
        assert_eq!(title(serde_json::from_str(&first).unwrap()), "Trip (1)");
    }

    #[test]
    fn one_video_out_of_a_post() {
        let json = one_of(&post(), PAGE, 3).unwrap();
        assert!(is_list(&post()) && !is_list(&json));
        let Probe::Video(v) = parse_probe_json(&json).unwrap() else {
            panic!("one video");
        };
        assert_eq!((v.id.as_str(), v.playlist_title), ("v3", None));
        assert_eq!(v.webpage_url, address(PAGE, 3));
        assert_eq!(v.formats[0].url.as_deref(), Some("https://cdn.test/3.mp4"));
        assert!(one_of(&post(), PAGE, 9).is_err());
        // Only one is left in it.
        let json = serde_json::json!({"id": "v1", "title": "T", "webpage_url": PAGE});
        assert!(one_of(&json.to_string(), PAGE, 1).is_ok());
        assert!(one_of(&json.to_string(), PAGE, 2).is_err());
    }
}
