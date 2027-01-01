//! Picking picture sizes. YouTube lists several; music covers come only as 60 and 120 px, but
//! Google's picture server makes any size asked for in the address.

use crate::model::Thumbnail;
use serde_json::Value;

/// The picture of a video by its id, for entries saved without one. Always exists.
pub fn video_thumbnail(video_id: &str) -> Thumbnail {
    Thumbnail {
        small: format!("https://i.ytimg.com/vi/{video_id}/mqdefault.jpg"),
        large: format!("https://i.ytimg.com/vi/{video_id}/hqdefault.jpg"),
    }
}

/// The best small and large picture among all the sizes listed in `v`.
pub(crate) fn thumbnail(v: &Value) -> Option<Thumbnail> {
    // Icons use `sources` too, but name a built-in picture instead of an address.
    let mut sizes = ["thumbnails", "sources"]
        .iter()
        .flat_map(|key| crate::json::find_all(v, key))
        .map(sizes)
        .find(|sizes| !sizes.is_empty())?;
    sizes.sort_by_key(|(width, _)| *width);
    let largest = sizes.last()?.1.clone();
    if let (Some(small), Some(large)) = (resized(&largest, 226), resized(&largest, 544)) {
        return Some(Thumbnail { small, large });
    }
    let (least, most) = if drawn(&largest) {
        (160, 800)
    } else {
        (300, 1800)
    };
    let small = sizes
        .iter()
        .find(|(width, _)| *width >= least)
        .map_or_else(|| largest.clone(), |(_, url)| url.clone());
    // Banners go up to 2560 px, a phone needs half of that. Videos jump from 336 to 1920.
    let large = sizes
        .iter()
        .rev()
        .find(|(width, _)| (480..=most).contains(width))
        .or_else(|| sizes.iter().find(|(width, _)| *width >= 480))
        .map_or_else(|| uncut(largest), |(_, url)| url.clone());
    Some(Thumbnail { small, large })
}

/// The picture of a playlist in a list. Covers YouTube draws itself are PNG files of 50 kB (180 px),
/// 630 kB (640 px) and over 2 MB (1200 px): a page with a few of them would take 10 MB of somebody's
/// mobile data, so the smallest has to do in a list.
pub(crate) fn listed(v: &Value) -> Option<Thumbnail> {
    let picture = thumbnail(v)?;
    Some(if drawn(&picture.small) {
        Thumbnail {
            large: picture.small.clone(),
            ..picture
        }
    } else {
        picture
    })
}

/// A cover that YouTube drew for its own playlist.
fn drawn(url: &str) -> bool {
    url.contains(".ytimg.com/s_p/")
}

/// Some lists offer a video's picture only up to 336 px, cut out of one that is 480 px wide.
fn uncut(url: String) -> String {
    match url.split_once('?') {
        Some((whole, _)) if whole.ends_with("/hqdefault.jpg") => whole.to_string(),
        _ => url,
    }
}

fn sizes(list: &Value) -> Vec<(u64, String)> {
    let list = list.as_array().map(Vec::as_slice).unwrap_or_default();
    list.iter()
        .filter_map(|t| {
            let url = secure(t.get("url")?.as_str()?)?;
            Some((t.get("width").and_then(Value::as_u64).unwrap_or(0), url))
        })
        .collect()
}

/// The address over https, or None for anything that isn't a web picture.
fn secure(url: &str) -> Option<String> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .or_else(|| url.strip_prefix("//"))?;
    Some(format!("https://{rest}"))
}

/// Avatars and covers with another size: `…=s88-c-k` or `…=w60-h60-l90`. None for other pictures.
fn resized(url: &str, size: u32) -> Option<String> {
    let host = url.strip_prefix("https://")?.split('/').next()?;
    if !(host.ends_with(".ggpht.com") || host.ends_with(".googleusercontent.com")) {
        return None;
    }
    let (address, options) = url.rsplit_once('=')?;
    let mut parts = options.split('-');
    let number = |part: &str, letter: char| {
        part.strip_prefix(letter)
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    };
    let first = parts.next()?;
    let size = if number(first, 's') {
        format!("s{size}")
    } else if number(first, 'w') && parts.next().is_some_and(|p| number(p, 'h')) {
        format!("w{size}-h{size}")
    } else {
        return None;
    };
    let rest: String = parts.map(|p| format!("-{p}")).collect();
    // A cropped banner ("w1060-fcrop64=…") is no square, leave it.
    (!rest.contains("fcrop")).then(|| format!("{address}={size}{rest}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn video_pictures_by_width() {
        let v = json!({"thumbnails": [
            {"url": "//i.ytimg.com/a.jpg", "width": 168},
            {"url": "http://i.ytimg.com/b.jpg", "width": 336},
            {"url": "https://i.ytimg.com/c.jpg", "width": 720},
        ]});
        let t = thumbnail(&v).unwrap();
        assert_eq!(t.small, "https://i.ytimg.com/b.jpg");
        assert_eq!(t.large, "https://i.ytimg.com/c.jpg");

        let cut = json!({"url": "https://i.ytimg.com/vi/x/hqdefault.jpg?sqp=1&rs=2", "width": 336});
        let t = thumbnail(&json!({"thumbnails": [cut]})).unwrap();
        assert_eq!(t.large, "https://i.ytimg.com/vi/x/hqdefault.jpg");
        assert!(t.small.ends_with("?sqp=1&rs=2"));
        let huge = json!({"url": "https://i.ytimg.com/vi/x/maxresdefault.jpg", "width": 1920});
        let t = thumbnail(&json!({"thumbnails": [cut, huge]})).unwrap();
        assert!(t.large.ends_with("/maxresdefault.jpg") && t.small.contains("hqdefault"));
    }

    #[test]
    fn avatars_and_covers_in_the_size_needed() {
        let avatar = json!({"thumbnails": [{"url": "//yt3.ggpht.com/x=s88-c-k-c0x00ffffff-no-rj", "width": 88}]});
        assert_eq!(
            thumbnail(&avatar).unwrap().large,
            "https://yt3.ggpht.com/x=s544-c-k-c0x00ffffff-no-rj"
        );
        let cover = json!({"sources": [{"url": "https://lh3.googleusercontent.com/y=w60-h60-p-l90-rj", "width": 60}]});
        assert_eq!(
            thumbnail(&cover).unwrap().small,
            "https://lh3.googleusercontent.com/y=w226-h226-p-l90-rj"
        );
    }

    #[test]
    fn covers_drawn_by_youtube_are_heavy() {
        let size = |name: &str, width: u32| json!({"url": format!("https://i9.ytimg.com/s_p/RDx/{name}default.jpg?sqp=1&rs={name}"), "width": width});
        let v = json!({"thumbnails": [size("mq", 180), size("sd", 640), size("maxres", 1200)]});
        // On the playlist's own page the middle one, in a list the smallest.
        let page = thumbnail(&v).unwrap();
        assert!(page.small.ends_with("rs=mq") && page.large.ends_with("rs=sd"));
        let row = listed(&v).unwrap();
        assert!(row.small.ends_with("rs=mq") && row.large == row.small);
        // Other pictures stay as they are.
        let video = json!({"thumbnails": [
            {"url": "https://i.ytimg.com/vi/x/hqdefault.jpg", "width": 336},
            {"url": "https://i.ytimg.com/vi/x/hq720.jpg", "width": 720},
        ]});
        assert_eq!(listed(&video), thumbnail(&video));
    }

    #[test]
    fn odd_pictures() {
        // No size in the address, and a banner cut to its own shape.
        for url in [
            "https://yt3.googleusercontent.com/boxart",
            "https://yt3.googleusercontent.com/b=w1060-fcrop64=1,00005a57ffffa5a8-k",
        ] {
            let t = thumbnail(&json!({"sources": [{"url": url, "width": 1060}]})).unwrap();
            assert_eq!((t.small.as_str(), t.large.as_str()), (url, url));
        }
        for none in [
            json!({"thumbnails": []}),
            json!({"thumbnails": [{"url": "data:image/png;base64,AA"}]}),
            json!({"thumbnails": "x"}),
            json!({"sources": [{"clientResource": {"imageName": "LIVE"}}]}),
        ] {
            assert_eq!(thumbnail(&none), None);
        }
    }
}
