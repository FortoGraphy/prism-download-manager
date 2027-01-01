//! A post with several videos of its own (X, Instagram). yt-dlp gives them all the post's address,
//! so each gets one of its own here: the post's with its number behind it. That address can be
//! listed, picked and tried again like any video page's.

const MARK: &str = "prism-clip=";
/// As the first beta of the phone app wrote it.
const FIRST_MARK: &str = "prism-video=";

/// The address of the `n`th video (from 1, as yt-dlp counts) of the post at `page`.
pub fn clip_address(page: &str, n: u32) -> String {
    let (page, _) = split_clip(page);
    let sep = if page.contains('#') { '&' } else { '#' };
    format!("{page}{sep}{MARK}{n}")
}

/// The post's own address, and which of its videos is meant.
pub fn split_clip(url: &str) -> (&str, Option<u32>) {
    let whole = (url, None);
    let found = [MARK, FIRST_MARK]
        .iter()
        .find_map(|m| url.rfind(m).map(|at| (at, m.len())));
    let Some((at, mark)) = found else {
        return whole;
    };
    let page = &url[..at];
    let Some(page) = page
        .strip_suffix('#')
        .or_else(|| page.strip_suffix('&').filter(|p| p.contains('#')))
    else {
        return whole;
    };
    match url[at + mark..].parse() {
        Ok(n) if n > 0 => (page, Some(n)),
        _ => whole,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Probe, parse_probe_json};
    use serde_json::{Value, json};

    const POST: &str = "https://x.com/a/status/1";

    #[test]
    fn addresses() {
        assert_eq!(clip_address(POST, 2), format!("{POST}#prism-clip=2"));
        assert_eq!(split_clip(&clip_address(POST, 2)), (POST, Some(2)));
        assert_eq!(
            clip_address(&clip_address(POST, 2), 3),
            clip_address(POST, 3)
        );
        assert_eq!(
            split_clip(&format!("{POST}#prism-video=2")),
            (POST, Some(2))
        );
        let own = "https://e.com/a#!/b";
        assert_eq!(split_clip(&clip_address(own, 12)), (own, Some(12)));
        for other in [
            POST,
            own,
            "https://e.com/?prism-clip=2",
            "https://e.com/?a=1&prism-clip=2",
            "https://e.com/#prism-clip=",
            "https://e.com/#prism-clip=0",
            "https://e.com/#prism-clip=2x",
        ] {
            assert_eq!(split_clip(other), (other, None));
        }
    }

    /// As yt-dlp lists a post's video: with its formats, no `url`, and the post's address.
    fn clip(id: &str, n: u32) -> Value {
        json!({"id": id, "title": format!("Clip {id}"), "webpage_url": POST, "duration": 10.0, "playlist_index": n,
            "formats": [{"format_id": "1", "ext": "mp4", "width": 1280, "height": 720, "vcodec": "avc1", "acodec": "mp4a", "protocol": "https",
                "url": format!("https://v.e.com/{id}.mp4")}]})
    }

    fn post(entries: Value) -> Probe {
        parse_probe_json(
            &json!({"_type": "playlist", "id": "1", "title": "Post", "webpage_url": POST, "entries": entries}).to_string(),
        )
        .unwrap()
    }

    #[test]
    fn a_posts_videos_have_addresses_of_their_own() {
        let photo = json!({"id": "p", "webpage_url": POST, "formats": [], "playlist_index": 2});
        let Probe::Playlist(p) = post(json!([clip("aaaa", 1), photo, clip("cccc", 3)])) else {
            panic!("not a list")
        };
        let urls: Vec<&str> = p.entries.iter().map(|e| e.url.as_str()).collect();
        assert_eq!(urls, [clip_address(POST, 1), clip_address(POST, 3)]);
    }

    /// The number of a video changes with its playlist; its own page stays.
    #[test]
    fn a_video_with_a_page_of_its_own_keeps_that_address() {
        let mut own = clip("bbbb", 2);
        own["webpage_url"] = json!("https://x.com/a/status/2");
        let Probe::Playlist(p) = post(json!([clip("aaaa", 1), own])) else {
            panic!("not a list")
        };
        let urls: Vec<&str> = p.entries.iter().map(|e| e.url.as_str()).collect();
        assert_eq!(urls, [&clip_address(POST, 1), "https://x.com/a/status/2"]);
    }

    #[test]
    fn one_picked_video_is_a_video_not_a_playlist() {
        let Probe::Video(v) = post(json!([clip("cccc", 3)])) else {
            panic!("not a video")
        };
        assert_eq!(
            (v.title.as_str(), v.webpage_url),
            ("Clip cccc", clip_address(POST, 3))
        );
    }
}
