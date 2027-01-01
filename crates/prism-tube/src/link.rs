//! What a YouTube address leads to.

use crate::model::ChannelTab;
use serde::{Deserialize, Serialize};
use url::Url;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "type"
)]
pub enum Target {
    Video {
        id: String,
        /// Where to start, in seconds.
        start: Option<u32>,
        /// The playlist or mix it was opened from.
        playlist_id: Option<String>,
        short: bool,
    },
    Channel {
        id: String,
        tab: ChannelTab,
    },
    Playlist {
        id: String,
    },
    /// An album of YouTube Music.
    Album {
        id: String,
    },
    Search {
        query: String,
        music: bool,
    },
    /// A handle, custom address or clip: only YouTube knows what it is, see
    /// [`crate::Client::resolve`].
    Lookup {
        url: String,
    },
}

pub(crate) fn is_video_id(id: &str) -> bool {
    id.len() == 11 && id.bytes().all(is_id_byte)
}

pub(crate) fn is_channel_id(id: &str) -> bool {
    id.len() == 24 && id.starts_with("UC") && id.bytes().all(is_id_byte)
}

/// Playlists, mixes (`RD…`) and albums as playlists (`OLAK5uy_…`). Not checked further: the
/// kinds and lengths are many.
pub(crate) fn is_playlist_id(id: &str) -> bool {
    (2..=150).contains(&id.len()) && id.bytes().all(is_id_byte)
}

pub(crate) fn is_album_id(id: &str) -> bool {
    id.starts_with("MPRE") && is_playlist_id(id)
}

fn is_id_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-' || b == b'_'
}

/// Whether Prism Tube can open the address. No network needed.
pub fn is_youtube_link(text: &str) -> bool {
    parse_link(text).is_some()
}

/// What an address leads to, as far as it says so itself. Works without `https://` too. None for
/// anything that isn't YouTube.
pub fn parse_link(text: &str) -> Option<Target> {
    let text = text.trim();
    if text.is_empty() || text.len() > 4096 || text.contains(char::is_whitespace) {
        return None;
    }
    let url = match Url::parse(text) {
        Ok(url) if matches!(url.scheme(), "http" | "https") => url,
        // "youtu.be:…" would parse as a scheme too, so everything else tries as a bare address.
        _ => Url::parse(&format!("https://{text}")).ok()?,
    };
    let host = url.host_str()?.to_ascii_lowercase();
    let segments: Vec<&str> = url.path_segments()?.filter(|s| !s.is_empty()).collect();
    if host == "youtu.be" || host == "www.youtu.be" {
        return video(segments.first()?, &url, false);
    }
    let site = ["youtube.com", "youtube-nocookie.com"]
        .iter()
        .any(|d| host == *d || host.strip_suffix(d).is_some_and(|s| s.ends_with('.')));
    if !site {
        return None;
    }
    let music = host.starts_with("music.");
    match segments.as_slice() {
        ["watch"] => match query(&url, "v") {
            Some(id) => video(&id, &url, false),
            None => playlist(&query(&url, "list")?),
        },
        ["shorts", id, ..] => video(id, &url, true),
        ["embed", "videoseries"] | ["playlist"] => playlist(&query(&url, "list")?),
        ["live" | "embed" | "v" | "e", id, ..] => video(id, &url, false),
        ["channel", id, rest @ ..] if is_channel_id(id) => Some(Target::Channel {
            id: id.to_string(),
            tab: tab_of(rest),
        }),
        ["browse", id] => browse(id),
        ["results"] => search(query(&url, "search_query")?, false),
        ["search"] if music => search(query(&url, "q")?, true),
        ["hashtag", tag, ..] => {
            let tag = percent_encoding::percent_decode_str(tag).decode_utf8_lossy();
            search(format!("#{tag}"), false)
        }
        ["c" | "user" | "clip", _, ..] => lookup(&url),
        [handle, ..] if handle.starts_with('@') || handle.starts_with("%40") => lookup(&url),
        // The oldest custom addresses, youtube.com/name. Everything else in this place is a page
        // of the site.
        [name] if !music && is_custom_name(name) => lookup(&url),
        _ => None,
    }
}

fn is_custom_name(name: &str) -> bool {
    !matches!(
        name,
        "feed"
            | "gaming"
            | "music"
            | "premium"
            | "account"
            | "about"
            | "t"
            | "ads"
            | "creators"
            | "howyoutubeworks"
            | "upload"
            | "redirect"
            | "attribution_link"
            | "signin"
            | "logout"
            | "reporthistory"
            | "podcasts"
            | "kids"
            | "tv"
            | "new"
            | "index"
            | "post"
            | "s"
            | "iframe_api"
            | "robots.txt"
            | "favicon.ico"
            | "source"
            | "games"
            | "playables"
    )
}

/// The page behind an id of YouTube's own (`browseId`).
pub(crate) fn browse(id: &str) -> Option<Target> {
    if is_channel_id(id) {
        Some(Target::Channel {
            id: id.to_string(),
            tab: ChannelTab::default(),
        })
    } else if is_album_id(id) {
        Some(Target::Album { id: id.to_string() })
    } else {
        playlist(id.strip_prefix("VL")?)
    }
}

/// The tab in the rest of a channel's address.
pub(crate) fn tab_of(rest: &[&str]) -> ChannelTab {
    match rest.first() {
        Some(&"shorts") => ChannelTab::Shorts,
        Some(&("streams" | "live")) => ChannelTab::Live,
        Some(&"playlists") => ChannelTab::Playlists,
        Some(&"featured") => ChannelTab::Home,
        _ => ChannelTab::Videos,
    }
}

fn lookup(url: &Url) -> Option<Target> {
    Some(Target::Lookup {
        url: format!("https://www.youtube.com{}", url.path()),
    })
}

fn search(query: String, music: bool) -> Option<Target> {
    let query = query.trim().to_string();
    (!query.is_empty()).then_some(Target::Search { query, music })
}

fn playlist(id: &str) -> Option<Target> {
    is_playlist_id(id).then(|| Target::Playlist { id: id.to_string() })
}

fn video(id: &str, url: &Url, short: bool) -> Option<Target> {
    is_video_id(id).then(|| Target::Video {
        id: id.to_string(),
        start: query(url, "t")
            .or_else(|| query(url, "start"))
            .or_else(|| url.fragment()?.strip_prefix("t=").map(str::to_string))
            .and_then(|t| seconds(&t)),
        playlist_id: query(url, "list").filter(|l| is_playlist_id(l)),
        short,
    })
}

fn query(url: &Url, key: &str) -> Option<String> {
    url.query_pairs()
        .find(|(k, v)| k == key && !v.is_empty())
        .map(|(_, v)| v.into_owned())
}

/// "90", "90s" or "1h2m3s".
fn seconds(text: &str) -> Option<u32> {
    let mut total = 0u32;
    let mut number = String::new();
    for c in text.chars() {
        if c.is_ascii_digit() {
            number.push(c);
            continue;
        }
        let unit = match c {
            'h' => 3600,
            'm' => 60,
            's' => 1,
            _ => return None,
        };
        total = total.checked_add(number.parse::<u32>().ok()?.checked_mul(unit)?)?;
        number.clear();
    }
    if !number.is_empty() {
        total = total.checked_add(number.parse().ok()?)?;
    }
    Some(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a_video(id: &str, start: Option<u32>, list: Option<&str>, short: bool) -> Option<Target> {
        Some(Target::Video {
            id: id.into(),
            start,
            playlist_id: list.map(Into::into),
            short,
        })
    }

    #[test]
    fn videos() {
        let id = "aqz-KE-bpKQ";
        for link in [
            "https://www.youtube.com/watch?v=aqz-KE-bpKQ",
            "http://m.youtube.com/watch?feature=share&v=aqz-KE-bpKQ",
            "youtube.com/watch?v=aqz-KE-bpKQ",
            "https://youtu.be/aqz-KE-bpKQ?si=abcdef",
            "youtu.be/aqz-KE-bpKQ",
            "https://www.youtube.com/live/aqz-KE-bpKQ",
            "https://www.youtube-nocookie.com/embed/aqz-KE-bpKQ",
            "https://music.youtube.com/watch?v=aqz-KE-bpKQ",
            "  https://www.youtube.com/v/aqz-KE-bpKQ  ",
        ] {
            assert_eq!(parse_link(link), a_video(id, None, None, false), "{link}");
        }
        assert_eq!(
            parse_link("https://www.youtube.com/shorts/SZ3PLC6Q8Ao"),
            a_video("SZ3PLC6Q8Ao", None, None, true)
        );
        assert_eq!(
            parse_link("https://youtu.be/aqz-KE-bpKQ?t=1m30s&list=PLa1F2ddGya_"),
            a_video(id, Some(90), Some("PLa1F2ddGya_"), false)
        );
        assert_eq!(
            parse_link("https://www.youtube.com/watch?v=aqz-KE-bpKQ#t=75"),
            a_video(id, Some(75), None, false)
        );
    }

    #[test]
    fn channels_playlists_and_searches() {
        let channel = |tab| {
            Some(Target::Channel {
                id: "UCz75RVbH8q2jdBJ4SnwuZZQ".into(),
                tab,
            })
        };
        assert_eq!(
            parse_link("https://www.youtube.com/channel/UCz75RVbH8q2jdBJ4SnwuZZQ"),
            channel(ChannelTab::Videos)
        );
        assert_eq!(
            parse_link("https://www.youtube.com/channel/UCz75RVbH8q2jdBJ4SnwuZZQ/streams"),
            channel(ChannelTab::Live)
        );
        for link in [
            "https://www.youtube.com/playlist?list=PLa1F2ddGya_",
            "https://music.youtube.com/playlist?list=PLa1F2ddGya_",
            "https://www.youtube.com/embed/videoseries?list=PLa1F2ddGya_",
            "https://music.youtube.com/browse/VLPLa1F2ddGya_",
        ] {
            let id = "PLa1F2ddGya_".into();
            assert_eq!(parse_link(link), Some(Target::Playlist { id }), "{link}");
        }
        assert_eq!(
            parse_link("https://music.youtube.com/browse/MPREb_7ltM34kr0mH"),
            Some(Target::Album {
                id: "MPREb_7ltM34kr0mH".into()
            })
        );
        assert_eq!(
            parse_link("https://www.youtube.com/results?search_query=blender+3d"),
            Some(Target::Search {
                query: "blender 3d".into(),
                music: false
            })
        );
        for (link, path) in [
            (
                "https://www.youtube.com/@BlenderStudio/videos",
                "/@BlenderStudio/videos",
            ),
            (
                "youtube.com/c/BlenderFoundation?x=1",
                "/c/BlenderFoundation",
            ),
            (
                "https://www.youtube.com/user/blenderfoundation",
                "/user/blenderfoundation",
            ),
            (
                "https://www.youtube.com/blenderfoundation",
                "/blenderfoundation",
            ),
        ] {
            let url = format!("https://www.youtube.com{path}");
            assert_eq!(parse_link(link), Some(Target::Lookup { url }), "{link}");
        }
    }

    #[test]
    fn everything_else_is_left_alone() {
        for link in [
            "",
            "hello world",
            "https://vimeo.com/76979871",
            "https://notyoutube.com/watch?v=aqz-KE-bpKQ",
            "https://youtube.com.evil.example/watch?v=aqz-KE-bpKQ",
            "https://www.youtube.com/",
            "https://www.youtube.com/feed/subscriptions",
            "https://www.youtube.com/watch?v=short",
            "https://www.youtube.com/channel/UCxx",
            "ftp://youtube.com/watch?v=aqz-KE-bpKQ",
            "javascript:alert(1)",
            "file:///watch?v=aqz-KE-bpKQ",
        ] {
            assert_eq!(parse_link(link), None, "{link}");
        }
    }

    #[test]
    fn start_times() {
        assert_eq!(seconds("1h2m3s"), Some(3723));
        assert_eq!(seconds("90s"), Some(90));
        assert_eq!(seconds("90"), Some(90));
        assert_eq!(seconds("99999999999"), None);
        assert_eq!(seconds("1d"), None);
    }
}
