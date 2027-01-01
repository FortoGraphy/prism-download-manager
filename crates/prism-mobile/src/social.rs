//! Links as social apps share them: short ones that lead to the post, ones that carry who shared
//! them, and public posts whose photos and videos yt-dlp doesn't read (Threads, Pinterest, photos
//! on Instagram, TikTok and LinkedIn).
//!
//! Only what a site shows to everybody is read, the way a browser asks for it. A page that wants
//! an account or a robot check is left to Prism Browser.

use crate::types::{Fix, Text};
use crate::{Prism, PrismError};
use serde_json::Value;
use std::time::Duration;

/// Following a short link or reading a post. It is in the list meanwhile.
const LIMIT: Duration = Duration::from_secs(20);
/// Posts are up to a megabyte or two.
const PAGE: usize = 12 << 20;
/// A short link leads somewhere sooner than this.
const HOPS: usize = 6;
/// More than any site lets into one post.
const MOST_MEDIA: usize = 40;
/// Sites answer an unknown program with an empty page.
const BROWSER: &str = "Mozilla/5.0 (Linux; Android 16; Pixel 9) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Mobile Safari/537.36";

fn parsed(url: &str) -> Option<(url::Url, String)> {
    let u = url::Url::parse(url).ok()?;
    let host = u.host_str()?.trim_end_matches('.').to_ascii_lowercase();
    let host = ["www.", "m.", "mobile."]
        .iter()
        .find_map(|p| host.strip_prefix(p))
        .unwrap_or(&host)
        .to_string();
    matches!(u.scheme(), "http" | "https").then_some((u, host))
}

/// `host` is `site` or a name below it. Pinterest has one for every country.
fn on(host: &str, site: &str) -> bool {
    host == site
        || host
            .strip_suffix(site)
            .is_some_and(|rest| rest.ends_with('.'))
}

fn pinterest(host: &str) -> bool {
    host.split('.')
        .rev()
        .nth(1)
        .is_some_and(|name| name == "pinterest" || name == "com" || name == "co")
        && host.split('.').any(|part| part == "pinterest")
}

/// The site's name as people say it, for a download whose title isn't known yet.
pub(crate) fn site_name(host: &str) -> String {
    let host = host.trim_start_matches("www.").trim_start_matches("m.");
    for (site, name) in [
        ("youtube.com", "YouTube"),
        ("youtu.be", "YouTube"),
        ("youtube-nocookie.com", "YouTube"),
        ("x.com", "X"),
        ("twitter.com", "X"),
        ("t.co", "X"),
        ("instagram.com", "Instagram"),
        ("tiktok.com", "TikTok"),
        ("facebook.com", "Facebook"),
        ("fb.watch", "Facebook"),
        ("fb.me", "Facebook"),
        ("linkedin.com", "LinkedIn"),
        ("lnkd.in", "LinkedIn"),
        ("reddit.com", "Reddit"),
        ("redd.it", "Reddit"),
        ("threads.com", "Threads"),
        ("threads.net", "Threads"),
        ("pin.it", "Pinterest"),
        ("vimeo.com", "Vimeo"),
        ("twitch.tv", "Twitch"),
        ("soundcloud.com", "SoundCloud"),
        ("dailymotion.com", "Dailymotion"),
        ("bsky.app", "Bluesky"),
    ] {
        if on(host, site) {
            return name.into();
        }
    }
    if pinterest(host) {
        return "Pinterest".into();
    }
    host.into()
}

/// A site [`site_name`] has a name for.
pub(crate) fn has_name(url: &str) -> bool {
    parsed(url).is_some_and(|(_, host)| site_name(&host) != host)
}

/// The links somebody meant: apps add one to their own page in a store.
pub(crate) fn meant(urls: Vec<String>) -> Vec<String> {
    if urls.len() < 2 {
        return urls;
    }
    let advert = |url: &String| {
        parsed(url).is_some_and(|(u, host)| {
            let path = u.path().trim_matches('/');
            (host == "tiktok.com" && matches!(path, "tiktoklite" | "download"))
                || host == "lite.tiktok.com"
                || (host == "apps.apple.com" && path.contains("/id"))
                || (host == "play.google.com" && path == "store/apps/details")
        })
    };
    let kept: Vec<String> = urls.iter().filter(|u| !advert(u)).cloned().collect();
    if kept.is_empty() { urls } else { kept }
}

/// The address of the post itself, without who shared it and how: the same post shared twice is
/// one download, and the site isn't told whose link it was. Other sites' addresses stay as they
/// are, because anything in them may matter.
pub(crate) fn clean(url: &str) -> String {
    let Some((mut u, host)) = parsed(url) else {
        return url.into();
    };
    let path = u.path().to_string();
    let has = |part: &str| path.split('/').any(|p| p == part);
    // The post is in the path, the rest of the address is about the sharing.
    let bare = ((on(&host, "x.com") || on(&host, "twitter.com")) && has("status"))
        || (on(&host, "instagram.com")
            && ["p", "reel", "reels", "tv", "stories"]
                .iter()
                .any(|p| has(p)))
        || (on(&host, "tiktok.com")
            && (has("video") || has("photo") || host != "tiktok.com" || has("t")))
        || (on(&host, "linkedin.com") && (has("posts") || path.starts_with("/feed/update/")))
        || (on(&host, "reddit.com") && (has("comments") || has("s")))
        || ((on(&host, "threads.com") || on(&host, "threads.net")) && has("post"))
        || (pinterest(&host) && has("pin"))
        || matches!(host.as_str(), "pin.it" | "lnkd.in" | "redd.it" | "fb.watch")
        || (on(&host, "facebook.com")
            && (has("share") || has("reel") || has("videos") || has("posts")));
    let youtube = on(&host, "youtube.com") || host == "youtu.be";
    if bare {
        u.set_query(None);
        u.set_fragment(None);
    } else if youtube || on(&host, "facebook.com") {
        let sharing = [
            "si",
            "feature",
            "pp",
            "mibextid",
            "fbclid",
            "rdid",
            "share_url",
            "igsh",
        ];
        let kept: Vec<(String, String)> = u
            .query_pairs()
            .filter(|(k, _)| !sharing.contains(&k.as_ref()) && !k.starts_with("utm_"))
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        if kept.len() == u.query_pairs().count() {
            return url.into();
        }
        u.set_query(None);
        if !kept.is_empty() {
            u.query_pairs_mut().extend_pairs(kept);
        }
    } else {
        return url.into();
    }
    u.into()
}

/// A short link: what it is shows only after following it.
pub(crate) fn is_short(url: &str) -> bool {
    let Some((u, host)) = parsed(url) else {
        return false;
    };
    let part = |n: usize| u.path().split('/').nth(n).unwrap_or("");
    match host.as_str() {
        "lnkd.in" | "pin.it" | "t.co" | "fb.watch" | "fb.me" => part(1).len() > 1,
        "redd.it" => part(1).len() > 1,
        "reddit.com" => part(3) == "s" && !part(4).is_empty(),
        "facebook.com" => part(1) == "share",
        // Mostly a video, which yt-dlp would find by itself, but photos come this way too.
        "vm.tiktok.com" | "vt.tiktok.com" => part(1).len() > 1,
        "tiktok.com" => part(1) == "t" && part(2).len() > 1,
        _ => false,
    }
}

/// A video page the core's own list doesn't have.
pub(crate) fn is_video_page(url: &str) -> bool {
    prism_core::manager::is_video_page(url)
}

/// A page of a video site that shows many videos and is none itself: its front page, a feed,
/// what was searched for, somebody's profile. Playlists and channels Prism can take whole aren't
/// known here (`crate::share::is_playlist`).
pub(crate) fn is_a_list(url: &str) -> bool {
    let Some((u, host)) = parsed(url) else {
        return false;
    };
    let parts: Vec<String> = u
        .path_segments()
        .into_iter()
        .flatten()
        .filter(|p| !p.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    let first = parts.first().map_or("", String::as_str);
    let asks = |key: &str| u.query_pairs().any(|(k, v)| k == key && !v.is_empty());
    // One of these words, and what it is about behind it.
    let about = |words: &[&str]| {
        parts
            .iter()
            .position(|p| words.contains(&p.as_str()))
            .is_some_and(|at| at + 1 < parts.len())
    };
    if on(&host, "youtube.com") || on(&host, "youtube-nocookie.com") {
        return !(asks("v") || about(&["shorts", "live", "embed", "v", "watch", "clip"]));
    }
    if on(&host, "x.com") || on(&host, "twitter.com") {
        return !about(&["status", "broadcasts", "spaces", "events"]);
    }
    if on(&host, "instagram.com") {
        return !about(&["p", "reel", "reels", "tv", "stories", "share"]);
    }
    // Short links to one video are on hosts of their own.
    if host == "tiktok.com" {
        return !about(&["video", "photo", "t", "embed", "v"])
            && !(parts.len() > 1 && parts.last().is_some_and(|p| p == "live"));
    }
    if on(&host, "facebook.com") {
        return !(asks("v")
            || asks("story_fbid")
            || asks("fbid")
            || about(&["videos", "reel", "share", "posts", "permalink"]));
    }
    if on(&host, "reddit.com") {
        return !about(&["comments", "s"]);
    }
    const LISTS: [&str; 24] = [
        "home",
        "feed",
        "explore",
        "search",
        "results",
        "trending",
        "discover",
        "following",
        "browse",
        "categories",
        "directory",
        "popular",
        "library",
        "history",
        "notifications",
        "messages",
        "settings",
        "login",
        "signin",
        "signup",
        "register",
        "about",
        "terms",
        "privacy",
    ];
    // The first page of a musician on Bandcamp is their record; LinkedIn's posts are under its feed.
    (first.is_empty() && !host.ends_with(".bandcamp.com"))
        || (LISTS.contains(&first) && !about(&["update"]))
}

/// A public post that Prism reads by itself.
#[derive(Debug, Clone, PartialEq)]
enum Place {
    Threads { code: String },
    Pin,
    Instagram { code: String },
    TikTokPhotos { id: String },
    LinkedIn,
}

fn place(url: &str) -> Option<Place> {
    let (u, host) = parsed(url)?;
    let parts: Vec<&str> = u.path().split('/').filter(|p| !p.is_empty()).collect();
    if on(&host, "threads.com") || on(&host, "threads.net") {
        let at = parts.iter().position(|p| matches!(*p, "post" | "t"))?;
        let code = (*parts.get(at + 1)?).to_string();
        return Some(Place::Threads { code });
    }
    let after = |word: &str| {
        let at = parts.iter().position(|p| *p == word)?;
        parts.get(at + 1).map(|p| p.to_string())
    };
    if on(&host, "instagram.com") {
        // A reel is always a video.
        return after("p").map(|code| Place::Instagram { code });
    }
    if on(&host, "tiktok.com") {
        return after("photo").map(|id| Place::TikTokPhotos { id });
    }
    if on(&host, "linkedin.com") {
        let post = after("posts").is_some() || u.path().starts_with("/feed/update/");
        return post.then_some(Place::LinkedIn);
    }
    (pinterest(&host) && parts.first() == Some(&"pin") && parts.len() > 1).then_some(Place::Pin)
}

impl Place {
    /// yt-dlp reads the videos of this site, with an account too.
    fn has_yt_dlp(&self) -> bool {
        matches!(self, Place::Instagram { .. } | Place::LinkedIn)
    }

    /// Whether `cookies` hold somebody's account here, which yt-dlp takes along.
    fn signed_in(&self, cookies: &str) -> bool {
        let account = match self {
            Place::Instagram { .. } => "sessionid",
            Place::LinkedIn => "li_at",
            _ => return false,
        };
        let mut all = cookies.split(';').filter_map(|c| c.trim().split_once('='));
        all.any(|(name, value)| name == account && !value.is_empty())
    }
}

/// Facebook shows a photo only to people who are signed in. There is no use in asking it.
pub(crate) fn photo_for_members(url: &str) -> Option<PrismError> {
    let (u, host) = parsed(url)?;
    let first = u.path().split('/').nth(1).unwrap_or("");
    let photo = matches!(first, "photo" | "photo.php") || u.path().contains("/photos/");
    (on(&host, "facebook.com") && photo).then(|| PrismError::Failed {
        text: Text::new(
            "{site} shows photos only to people who are signed in. Open the photo in Prism Browser and hold your finger on it to save it.",
        )
        .arg("site", site_name(&host)),
        detail: None,
        fix: Fix::OpenBrowser,
    })
}

/// Why a page can't be read.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum NoPage {
    /// The site refuses for now: too many requests, or trouble of its own.
    Refused,
    /// No answer in time.
    Late,
    /// There is no way to the site, in the words of the connection.
    Unreachable(String),
    /// It answered without the post: that is gone, or not for everybody.
    Hidden,
}

impl NoPage {
    fn of(status: reqwest::StatusCode) -> Option<NoPage> {
        match status.as_u16() {
            // 999 is LinkedIn's own.
            403 | 429 | 500..=599 | 999 => Some(NoPage::Refused),
            400..=499 => Some(NoPage::Hidden),
            _ => None,
        }
    }

    /// What yt-dlp says when a site doesn't answer now, though it may the next time.
    pub fn from_yt_dlp(raw: &str) -> Option<NoPage> {
        let low = raw.to_lowercase();
        let has = |words: &[&str]| words.iter().any(|w| low.contains(w));
        if has(&["http error 429", "too many requests", "http error 5"]) {
            Some(NoPage::Refused)
        } else if has(&["timed out", "timeout"]) {
            Some(NoPage::Late)
        } else if has(&[
            "failed to resolve",
            "getaddrinfo",
            "connection refused",
            "connection reset",
            "connection aborted",
            "network is unreachable",
            "no route to host",
        ]) {
            Some(NoPage::Unreachable(raw.into()))
        } else {
            None
        }
    }

    pub fn error(self, url: &str) -> PrismError {
        let site = parsed(url).map_or_else(|| url.into(), |(_, host)| site_name(&host));
        let (key, fix) = match self {
            NoPage::Unreachable(raw) => return crate::error_of(raw),
            NoPage::Refused => (
                "{site} is refusing requests for now. Try it again in a few minutes.",
                Fix::Retry,
            ),
            NoPage::Late => ("{site} isn't answering. Try it again.", Fix::Retry),
            NoPage::Hidden => (
                "{site} doesn't show this post to everybody, or it is gone. Open it in Prism Browser.",
                Fix::OpenBrowser,
            ),
        };
        PrismError::Failed {
            text: Text::new(key).arg("site", site),
            detail: None,
            fix,
        }
    }
}

pub(crate) fn reads(url: &str) -> bool {
    place(url).is_some()
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Media {
    pub url: String,
    pub video: bool,
}

impl Media {
    /// The end of its file's name, when the address says it.
    fn ext(&self) -> Option<String> {
        let u = url::Url::parse(&self.url).ok()?;
        // Instagram turns its pictures into another kind on the way, and says so only here.
        let made = u.query_pairs().find(|(k, _)| k == "stp");
        let made = made
            .as_ref()
            .map(|(_, v)| v.split("_dst-").nth(1).or(v.strip_prefix("dst-")));
        if let Some(kind) = made.flatten() {
            let kind = kind.split('_').next().unwrap_or("");
            if matches!(kind, "jpg" | "webp" | "png") {
                return Some(kind.into());
            }
        }
        let name = u.path_segments()?.next_back()?.to_string();
        let ext = name.rsplit_once('.')?.1.to_ascii_lowercase();
        let known = [
            "mp4", "mov", "webm", "jpg", "jpeg", "png", "webp", "gif", "heic",
        ];
        known.contains(&ext.as_str()).then_some(ext)
    }
}

/// What a public post shows.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Post {
    pub title: String,
    pub media: Vec<Media>,
    /// It has a video that yt-dlp reads better.
    pub for_yt_dlp: bool,
}

impl Post {
    /// A name for the `at`th thing in the post (from 0).
    pub fn file_name(&self, at: usize) -> String {
        let m = &self.media[at];
        let ext = m
            .ext()
            .unwrap_or_else(|| if m.video { "mp4" } else { "jpg" }.into());
        // A slash in a caption isn't a folder.
        let title = self.title.replace(['/', '\\'], "_");
        let title = prism_core::manager::sanitize_name(&title);
        if self.media.len() > 1 {
            format!("{title} ({}).{ext}", at + 1)
        } else {
            format!("{title}.{ext}")
        }
    }
}

/// The first line of a caption, short enough for a file's name.
fn title_of(who: &str, caption: &str) -> String {
    const LONG: usize = 80;
    let line = caption.lines().map(str::trim).find(|l| !l.is_empty());
    let line = line.unwrap_or_default();
    let mut short: String = line.chars().take(LONG).collect();
    if line.chars().count() > LONG {
        // Not in the middle of a word.
        if let Some(at) = short.rfind(' ').filter(|at| *at > LONG / 2) {
            short.truncate(at);
        }
        short.push('…');
    }
    match (who.is_empty(), short.is_empty()) {
        (_, true) => who.into(),
        (true, false) => short,
        (false, false) => format!("{who} – {short}"),
    }
}

/// The JSON a page brings along for its own scripts.
fn scripts(html: &str) -> impl Iterator<Item = Value> + '_ {
    html.split("<script")
        .skip(1)
        .filter_map(|s| {
            let (tag, rest) = s.split_once('>')?;
            (tag.contains("application/json") || tag.contains("application/ld+json"))
                .then(|| rest.split("</script").next())?
        })
        .filter_map(|json| serde_json::from_str(json).ok())
}

/// The first object in `v` that `fits`.
fn find<'a>(v: &'a Value, fits: &dyn Fn(&Value) -> bool) -> Option<&'a Value> {
    if fits(v) {
        return Some(v);
    }
    match v {
        Value::Object(o) => o.values().find_map(|v| find(v, fits)),
        Value::Array(a) => a.iter().find_map(|v| find(v, fits)),
        _ => None,
    }
}

/// The widest of a photo's copies. Instagram gives no widths: the sizes are in the addresses, and
/// some copies are cut to a square ("stp=c0.135.1080.1080a_dst-jpg_e35_s640x640").
fn widest(copies: &[Value]) -> Option<String> {
    let url = |v: &Value| v.get("url").and_then(Value::as_str).map(String::from);
    let width = |v: &&Value| -> (bool, u64) {
        if let Some(width) = v.get("width").and_then(Value::as_u64) {
            return (true, width);
        }
        let Some(u) = url(v).and_then(|u| url::Url::parse(&u).ok()) else {
            return (false, 0);
        };
        let made = u.query_pairs().find(|(k, _)| k == "stp");
        let made = made.map(|(_, v)| v.into_owned()).unwrap_or_default();
        let cut = made.starts_with('c') && made[1..].starts_with(|c: char| c.is_ascii_digit());
        let smaller = made.split('_').find_map(|part| {
            let size = part.strip_prefix(['s', 'p'])?;
            size.split_once('x')?.0.parse().ok()
        });
        (!cut, smaller.unwrap_or(u64::MAX))
    };
    // The first of equals: the last one is what `max_by_key` takes.
    url(copies.iter().rev().max_by_key(width)?)
}

/// A post of Threads or Instagram, which its public page holds whole.
fn threads(html: &str, code: &str) -> Option<Post> {
    let post = |v: &Value| {
        v.get("code").and_then(Value::as_str) == Some(code) && v.get("image_versions2").is_some()
    };
    let found = scripts(html).find_map(|v| find(&v, &post).cloned())?;
    let text = |at: &str| found.pointer(at).and_then(Value::as_str).unwrap_or("");
    let media = |m: &Value| -> Option<Media> {
        let url = |v: &Value| v.get("url").and_then(Value::as_str).map(String::from);
        let video = m
            .get("video_versions")
            .and_then(Value::as_array)
            .and_then(|all| all.iter().find_map(url));
        if let Some(url) = video {
            return Some(Media { url, video: true });
        }
        // The page keeps the video for itself: its cover isn't a photo in the post.
        let kind = m.get("__typename").and_then(Value::as_str);
        if kind.is_some_and(|kind| kind.contains("Video")) {
            return None;
        }
        let photos = m.pointer("/image_versions2/candidates")?.as_array()?;
        Some(Media {
            url: widest(photos)?,
            video: false,
        })
    };
    let media: Vec<Media> = match found.get("carousel_media").and_then(Value::as_array) {
        Some(several) => several.iter().filter_map(media).take(MOST_MEDIA).collect(),
        None => media(&found).into_iter().collect(),
    };
    Some(Post {
        title: title_of(text("/user/username"), text("/caption/text")),
        media,
        for_yt_dlp: false,
    })
}

/// A post of Instagram. What is only video is left to yt-dlp, which gives a choice of qualities.
fn instagram(html: &str, code: &str) -> Option<Post> {
    let mut post = threads(html, code)?;
    post.for_yt_dlp = !post.media.iter().any(|m| !m.video);
    Some(post)
}

/// Photos on TikTok, one or more with a sound.
fn tiktok(html: &str, id: &str) -> Option<Post> {
    let post = |v: &Value| {
        v.get("id").and_then(Value::as_str) == Some(id) && v.pointer("/imagePost/images").is_some()
    };
    let found = scripts(html).find_map(|v| find(&v, &post).cloned())?;
    let images = found.pointer("/imagePost/images")?.as_array()?;
    let media = |image: &Value| {
        let urls = image.pointer("/imageURL/urlList")?.as_array()?;
        let mut urls = urls.iter().filter_map(Value::as_str);
        // The same picture, first as WebP and then as JPEG, which every app opens.
        let jpeg = |u: &&str| u.split('?').next().is_some_and(|p| p.ends_with(".jpeg"));
        let url = urls.clone().find(jpeg).or_else(|| urls.next())?.into();
        Some(Media { url, video: false })
    };
    let who = found.pointer("/author/uniqueId").or(found.get("author"));
    let text = |v: Option<&Value>| v.and_then(Value::as_str).unwrap_or("").to_string();
    Some(Post {
        title: title_of(&text(who), &text(found.get("desc"))),
        media: images.iter().filter_map(media).take(MOST_MEDIA).collect(),
        for_yt_dlp: false,
    })
}

/// A post of LinkedIn. Its page shows other posts below, with their own photos and videos.
fn linkedin(html: &str) -> Option<Post> {
    let kind = |v: &Value, name: &str| v.get("@type").and_then(Value::as_str) == Some(name);
    let about = |v: &Value| kind(v, "SocialMediaPosting") || kind(v, "VideoObject");
    let found = scripts(html).find_map(|v| find(&v, &about).cloned())?;
    let text = |at: &str| found.pointer(at).and_then(Value::as_str).unwrap_or("");
    let title = title_of(text("/author/name"), text("/articleBody"));
    let picture = |url: &str| url.split('?').next().unwrap_or(url).to_string();
    let main = text("/image/url");
    let list = html
        .split("data-test-id=\"feed-images-content\"")
        .nth(1)
        .and_then(|l| l.split("</ul>").next())
        .unwrap_or("");
    let mut media: Vec<Media> = list
        .split("data-delayed-url=\"")
        .skip(1)
        .filter_map(|p| p.split('"').next())
        .map(|url| url.replace("&amp;", "&"))
        .filter(|url| url.contains("/image-"))
        .map(|url| Media { url, video: false })
        .take(MOST_MEDIA)
        .collect();
    // The first list may be the one of another post. A link's preview isn't a photo in the post.
    if main.is_empty() || !media.iter().any(|m| picture(&m.url) == picture(main)) {
        media.clear();
    }
    // yt-dlp finds the video in the same page, by these words. It takes the first one, which in a
    // post without any belongs to somebody else's below.
    let own = html.split("related-posts\"").next().unwrap_or(html);
    let video = kind(&found, "VideoObject") || own.contains("data-sources=\"");
    Some(Post {
        for_yt_dlp: media.is_empty() && video,
        title,
        media,
    })
}

/// `<meta property="og:image" content="…">`, in any order.
fn meta(html: &str, name: &str) -> Option<String> {
    let tag = html
        .split("<meta")
        .skip(1)
        .filter_map(|m| m.split('>').next())
        .find(|m| m.contains(&format!("property=\"{name}\"")))?;
    let content = tag.split_once("content=\"")?.1.split('"').next()?;
    let text = content
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&");
    (!text.trim().is_empty()).then(|| text.trim().to_string())
}

/// A pin: most are photos.
fn pin(html: &str) -> Option<Post> {
    let for_yt_dlp = html.contains("\"videoUrls\":[\"") || html.contains("\"video_list\":{");
    let title = meta(html, "og:title").unwrap_or_default();
    // "Origami | Paper craft, Paper art, …": the words after the line are for search engines.
    let title = title.split(" | ").next().unwrap_or("").trim();
    let photo = meta(html, "og:image");
    Some(Post {
        title: title_of("", if title.is_empty() { "Pinterest" } else { title }),
        media: photo
            .into_iter()
            .map(|url| Media { url, video: false })
            .collect(),
        for_yt_dlp,
    })
}

impl Prism {
    fn web(&self, url: &str, follow: bool) -> anyhow::Result<reqwest::Client> {
        let mut b = reqwest::Client::builder()
            .timeout(LIMIT)
            .user_agent(BROWSER);
        if !follow {
            b = b.redirect(reqwest::redirect::Policy::none());
        }
        if let Some(p) = self.core.proxy_url_for(url) {
            b = b.proxy(reqwest::Proxy::all(p)?);
        }
        Ok(b.build()?)
    }

    /// Where a short link leads. Without an answer, the link as it is.
    pub(crate) async fn follow_short(&self, url: &str) -> String {
        let mut at = url.to_string();
        let walk = async {
            for _ in 0..HOPS {
                let web = self.web(&at, false)?;
                let answer = web
                    .get(&at)
                    .header("accept", "text/html,application/xhtml+xml,*/*;q=0.8")
                    .send()
                    .await?;
                let next = answer
                    .headers()
                    .get("location")
                    .filter(|_| answer.status().is_redirection())
                    .and_then(|l| l.to_str().ok())
                    .and_then(|l| url::Url::parse(&at).ok()?.join(l).ok());
                match next {
                    // The post is there, but its site first wants an account: the address with
                    // the account's page around it is no use.
                    Some(next) if wants_account(&next) => return anyhow::Ok(()),
                    Some(next) => {
                        at = next.into();
                        if !is_short(&at) {
                            return Ok(());
                        }
                    }
                    None => {
                        // LinkedIn says "this link leads elsewhere" on a page of its own.
                        if parsed(&at).is_some_and(|(_, h)| h == "lnkd.in")
                            && let Some(next) = leads_to(&body(answer).await?)
                        {
                            at = next;
                        }
                        return Ok(());
                    }
                }
            }
            Ok(())
        };
        match tokio::time::timeout(LIMIT, walk).await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => tracing::info!("a short link wasn't followed: {e}"),
            Err(_) => tracing::info!("a short link didn't answer in time"),
        }
        // TikTok sends a link it doesn't know to its first page.
        let lost = |(u, host): (url::Url, String)| {
            let post = u.path().split('/').any(|p| matches!(p, "video" | "photo"));
            on(&host, "tiktok.com") && !post
        };
        if parsed(&at).is_some_and(lost) {
            return url.into();
        }
        clean(&at)
    }

    /// What the public post at `url` shows, for the sites of [`reads`]. `cookies`: those of the
    /// person's browser. The page is read without them.
    pub(crate) async fn read_post(&self, url: &str, cookies: &str) -> Result<Post, NoPage> {
        let place = place(url).ok_or(NoPage::Hidden)?;
        let html = match self.read_page(url).await {
            Ok(html) => html,
            // The download of a video waits in the list for the connection, and yt-dlp may know
            // another way than the page. A site that refuses strangers may show the post to
            // somebody who is signed in.
            Err(why)
                if place.has_yt_dlp() && (why != NoPage::Refused || place.signed_in(cookies)) =>
            {
                String::new()
            }
            Err(why) => return Err(why),
        };
        let post = match &place {
            Place::Threads { code } => threads(&html, code),
            Place::Pin => pin(&html),
            Place::Instagram { code } => instagram(&html, code),
            Place::TikTokPhotos { id } => tiktok(&html, id),
            Place::LinkedIn => linkedin(&html),
        };
        let mut post = match post {
            Some(post) => post,
            None if place.has_yt_dlp() => Post {
                for_yt_dlp: true,
                ..Default::default()
            },
            None => return Err(NoPage::Hidden),
        };
        if place == Place::Pin && !post.for_yt_dlp {
            for m in &mut post.media {
                if let Some(whole) = self.whole_pin(&m.url).await {
                    m.url = whole;
                }
            }
        }
        Ok(post)
    }

    async fn read_page(&self, url: &str) -> Result<String, NoPage> {
        let read = async {
            let answer = self
                .web(url, true)?
                .get(url)
                .header("accept", "text/html,application/xhtml+xml,*/*;q=0.8")
                .header("accept-language", "en")
                .header("sec-fetch-mode", "navigate")
                .send()
                .await?;
            if let Some(no) = NoPage::of(answer.status()) {
                tracing::info!("a post can't be read: {}", answer.status());
                return Ok(Err(no));
            }
            anyhow::Ok(Ok(body(answer).await?))
        };
        match tokio::time::timeout(LIMIT, read).await {
            Ok(Ok(answer)) => answer,
            Ok(Err(e)) => {
                tracing::info!("a post can't be read: {e:#}");
                let late = |e: &reqwest::Error| e.is_timeout();
                Err(if e.downcast_ref().is_some_and(late) {
                    NoPage::Late
                } else {
                    NoPage::Unreachable(format!("{e:#}"))
                })
            }
            Err(_) => Err(NoPage::Late),
        }
    }

    /// The page shows a smaller copy of a pin's photo; the one that was uploaded is next to it.
    async fn whole_pin(&self, url: &str) -> Option<String> {
        let whole = url.replacen("/736x/", "/originals/", 1);
        if whole == url {
            return None;
        }
        let web = self.web(&whole, true).ok()?;
        let answer = web.head(&whole).send().await.ok()?;
        answer.status().is_success().then_some(whole)
    }
}

fn wants_account(u: &url::Url) -> bool {
    let path = u.path();
    ["/login", "/accounts/login", "/authwall", "/checkpoint"]
        .iter()
        .any(|p| path.starts_with(p))
}

/// The address on LinkedIn's page about a link that leads elsewhere.
fn leads_to(html: &str) -> Option<String> {
    let tag = html
        .split("<a ")
        .skip(1)
        .filter_map(|a| a.split('>').next())
        .find(|a| a.contains("external_url_click"))?;
    let href = tag.split_once("href=\"")?.1.split('"').next()?;
    let href = href.replace("&amp;", "&");
    (href.starts_with("https://") || href.starts_with("http://")).then_some(href)
}

async fn body(mut answer: reqwest::Response) -> anyhow::Result<String> {
    let mut bytes = Vec::new();
    while let Some(part) = answer.chunk().await? {
        bytes.extend_from_slice(&part);
        anyhow::ensure!(bytes.len() < PAGE, "the page is too long");
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_with_many_videos_is_none() {
        for list in [
            "https://m.youtube.com/",
            "https://www.youtube.com/feed/subscriptions",
            "https://www.youtube.com/results?search_query=forest",
            "https://m.youtube.com/watch",
            "https://www.youtube.com/shorts",
            "https://music.youtube.com/library",
            "https://x.com/home",
            "https://x.com/NASA",
            "https://www.instagram.com/",
            "https://www.instagram.com/nasa/",
            "https://www.tiktok.com/foryou",
            "https://www.tiktok.com/@nasa",
            "https://www.tiktok.com/live",
            "https://www.facebook.com/watch/",
            "https://www.reddit.com/r/videos/",
            "https://vimeo.com/",
            "https://vimeo.com/categories/animation",
            "https://www.twitch.tv/directory/all",
            "https://www.linkedin.com/feed/",
            "https://bandcamp.com/",
        ] {
            assert!(is_a_list(list), "{list}");
        }
        for one in [
            "https://m.youtube.com/watch?v=aqz-KE-bpKQ&pp=x",
            "https://www.youtube.com/shorts/abc",
            "https://www.youtube.com/live/abc?si=1",
            "https://youtu.be/aqz-KE-bpKQ",
            "https://music.youtube.com/watch?v=abc",
            "https://x.com/NASA/status/2045196611173671319",
            "https://mobile.twitter.com/i/status/2045196611173671319",
            "https://www.instagram.com/reel/Cu-BsqGJFKm/",
            "https://www.instagram.com/nasa/p/Cu-BsqGJFKm/",
            "https://www.tiktok.com/@nasa/video/7301234567890123456",
            "https://www.tiktok.com/@nasa/live",
            "https://vm.tiktok.com/ZMabc/",
            "https://www.facebook.com/watch/?v=1234",
            "https://m.facebook.com/story.php?story_fbid=1&id=2",
            "https://www.facebook.com/reel/1234",
            "https://fb.watch/abc/",
            "https://www.reddit.com/r/videos/comments/abc/name/",
            "https://vimeo.com/76979871",
            "https://www.twitch.tv/nasa",
            "https://www.linkedin.com/feed/update/urn:li:activity:1/",
            "https://name.bandcamp.com/",
            "https://name.bandcamp.com/track/one",
            "https://soundcloud.com/name/track",
        ] {
            assert!(!is_a_list(one), "{one}");
        }
    }

    #[test]
    fn a_shared_link_loses_who_shared_it() {
        for (shared, post) in [
            (
                "https://x.com/NASA/status/2045196611173671319?s=46&t=Abc",
                "https://x.com/NASA/status/2045196611173671319",
            ),
            (
                "https://www.instagram.com/reel/Cu-BsqGJFKm/?igsh=MWQ1ZGUxMzBkMA==",
                "https://www.instagram.com/reel/Cu-BsqGJFKm/",
            ),
            (
                "https://www.tiktok.com/@nasa/video/7679483952507276558?_r=1&_t=ZN-8abc",
                "https://www.tiktok.com/@nasa/video/7679483952507276558",
            ),
            (
                "https://vm.tiktok.com/ZMabcdef1/?k=1",
                "https://vm.tiktok.com/ZMabcdef1/",
            ),
            (
                "https://www.linkedin.com/posts/esa_x-activity-1-Sdmo?utm_source=share&rcm=AC",
                "https://www.linkedin.com/posts/esa_x-activity-1-Sdmo",
            ),
            (
                "https://www.threads.com/@nasa/post/DanvQXKEepv?xmt=AQF0",
                "https://www.threads.com/@nasa/post/DanvQXKEepv",
            ),
            (
                "https://www.reddit.com/r/nasa/comments/1cl9h0u/?utm_source=share",
                "https://www.reddit.com/r/nasa/comments/1cl9h0u/",
            ),
            (
                "https://cz.pinterest.com/pin/664281013778109217/?utm_source=x",
                "https://cz.pinterest.com/pin/664281013778109217/",
            ),
            (
                "https://youtu.be/aqz-KE-bpKQ?si=abc&t=30",
                "https://youtu.be/aqz-KE-bpKQ?t=30",
            ),
            (
                "https://www.facebook.com/watch/?v=2948042888853925&mibextid=ww",
                "https://www.facebook.com/watch/?v=2948042888853925",
            ),
        ] {
            assert_eq!(clean(shared), post);
            assert_eq!(clean(post), post);
        }
        // Elsewhere the same words may be a part of the address.
        for url in [
            "https://example.com/a.zip?utm_source=x&si=1",
            "https://x.com/search?q=nasa",
            "https://www.youtube.com/watch?v=aqz-KE-bpKQ&list=PL1",
            "magnet:?xt=urn:btih:abc",
        ] {
            assert_eq!(clean(url), url);
        }
    }

    #[test]
    fn short_links_are_known() {
        for url in [
            "https://pin.it/4AbCdEf",
            "https://lnkd.in/e2ZgJp4T",
            "https://redd.it/1cl9h0u",
            "https://fb.watch/abc/",
            "https://www.reddit.com/r/nasa/s/AbCdEf",
            "https://www.facebook.com/share/v/1AbC/",
            "https://vm.tiktok.com/ZMabcdef1/",
            "https://www.tiktok.com/t/ZTabcdef1/",
        ] {
            assert!(is_short(url), "{url}");
        }
        for url in [
            "https://pin.it/",
            "https://www.reddit.com/r/nasa/comments/1cl9h0u/",
            "https://notpin.it/abcd",
            "https://www.facebook.com/NASA/videos/2948042888853925/",
            "https://www.tiktok.com/@nasa/video/7679483952507276558",
        ] {
            assert!(!is_short(url), "{url}");
        }
    }

    #[test]
    fn sites_have_their_names() {
        for (host, name) in [
            ("m.youtube.com", "YouTube"),
            ("x.com", "X"),
            ("vm.tiktok.com", "TikTok"),
            ("cz.pinterest.com", "Pinterest"),
            ("pinterest.co.uk", "Pinterest"),
            ("box.com", "box.com"),
            ("netflix.com", "netflix.com"),
        ] {
            assert_eq!(site_name(host), name);
        }
        assert!(reads("https://www.threads.com/@nasa/post/DanvQXKEepv"));
        assert!(reads("https://www.pinterest.com/pin/421227371369157868/"));
        assert!(!reads("https://www.pinterest.com/nasa/"));
        assert!(reads("https://www.instagram.com/nasa/p/BqvsDleB3lV/"));
        assert!(!reads("https://www.instagram.com/reel/Cu-BsqGJFKm/"));
        assert!(!reads(
            "https://www.tiktok.com/@nasa/video/7679483952507276558"
        ));
        assert!(!reads("https://example.com/pin/1/"));
    }

    #[test]
    fn an_apps_own_advert_isnt_a_link_somebody_shared() {
        let urls = |all: &[&str]| all.iter().map(|u| u.to_string()).collect::<Vec<_>>();
        let post = "https://vm.tiktok.com/ZMabcdef1/";
        let both = urls(&[post, "https://www.tiktok.com/tiktoklite"]);
        assert_eq!(meant(both), [post]);
        let store = urls(&["https://apps.apple.com/us/app/x/id1"]);
        assert_eq!(meant(store.clone()), store);
    }

    #[test]
    fn everything_in_a_post_on_threads() {
        let photo = |n: u32| {
            serde_json::json!({"image_versions2": {"candidates": [
                {"width": 320, "url": format!("https://c.example/{n}s.jpg?x=1")},
                {"width": 1440, "url": format!("https://c.example/{n}.jpg?x=1")},
            ]}})
        };
        let mut film = photo(2);
        film["video_versions"] = serde_json::json!([{"url": "https://c.example/2.mp4?e=1"}]);
        let mut other = photo(9);
        other["code"] = "OTHER".into();
        let mut post = photo(1);
        post["code"] = "DanvQXKEepv".into();
        post["user"] = serde_json::json!({"username": "nasa"});
        post["caption"] = serde_json::json!({"text": "Boarding passes: all/of them\nmore"});
        post["carousel_media"] = serde_json::json!([photo(1), film]);
        let page = |post: &Value| {
            format!(
                "<html><script>var x;</script><script type=\"application/json\" data-sjs>{}</script>",
                serde_json::json!({"require": [[{"threads": [other.clone(), post]}]]})
            )
        };
        let found = threads(&page(&post), "DanvQXKEepv").unwrap();
        assert_eq!(
            found.media,
            [
                Media {
                    url: "https://c.example/1.jpg?x=1".into(),
                    video: false
                },
                Media {
                    url: "https://c.example/2.mp4?e=1".into(),
                    video: true
                }
            ]
        );
        assert_eq!(
            found.file_name(1),
            "nasa – Boarding passes_ all_of them (2).mp4"
        );
        post.as_object_mut().unwrap().remove("carousel_media");
        let one = threads(&page(&post), "DanvQXKEepv").unwrap();
        assert!(one.file_name(0).ends_with("of them.jpg"));
        // A wall instead of the post.
        assert_eq!(threads(&page(&post), "ELSEWHERE"), None);
        assert_eq!(
            threads("<script type=\"application/json\">{</script>", "a"),
            None
        );
    }

    fn photo(name: &str) -> Media {
        Media {
            url: format!("https://c.example/{name}"),
            video: false,
        }
    }

    fn page(kind: &str, json: serde_json::Value) -> String {
        format!("<html><script type=\"{kind}\" data-sjs>{json}</script></html>")
    }

    /// Instagram gives no widths, and names a JPEG after the HEIC it was made from.
    #[test]
    fn photos_on_instagram() {
        let copies = |n: &str| {
            let copy = |stp: &str| serde_json::json!({"url": format!("https://c.example/{n}?stp={stp}&oh=1")});
            serde_json::json!({"__typename": "XIGPolarisImageMedia", "image_versions2": {"candidates": [
                copy("dst-jpg_e35_p480x480_tt6"),
                copy("dst-jpg_e35_tt6"),
                copy("dst-jpg_e35_p720x720_tt6"),
                copy("c0.135.1080.1080a_dst-jpg_e35_s1080x1080_tt6"),
            ]}})
        };
        let whole = |n: &str| photo(&format!("{n}?stp=dst-jpg_e35_tt6&oh=1"));
        let of = |media: serde_json::Value| {
            let mut post = copies("cover.heic");
            post["code"] = "BoHk1haB5tM".into();
            post["user"] = serde_json::json!({"username": "nasa"});
            post["caption"] = serde_json::json!({"text": "Eight views\n#moon"});
            post["carousel_media"] = media;
            let json = serde_json::json!({"xig_polaris_media": {"if_not_gated_logged_out": post}});
            instagram(&page("application/json", json), "BoHk1haB5tM").unwrap()
        };
        let one = of(Value::Null);
        assert_eq!(one.media, [whole("cover.heic")]);
        assert_eq!(one.file_name(0), "nasa – Eight views.jpg");
        assert!(!one.for_yt_dlp);

        let mut film = copies("film.jpg");
        film["__typename"] = "XIGPolarisVideoMedia".into();
        film["video_versions"] = serde_json::json!([{"url": "https://c.example/film.mp4?e=1"}]);
        let both = of(serde_json::json!([copies("1.jpg"), film]));
        assert_eq!(both.media.len(), 2);
        assert!(both.media[1].video && !both.for_yt_dlp);
        assert_eq!(both.file_name(1), "nasa – Eight views (2).mp4");
        // Only videos: yt-dlp gives more qualities.
        assert!(of(serde_json::json!([film, film])).for_yt_dlp);
        // A video that the page doesn't give isn't passed for its cover.
        film.as_object_mut().unwrap().remove("video_versions");
        assert!(of(serde_json::json!([film])).for_yt_dlp);
        assert_eq!(instagram("<html>Log in</html>", "BoHk1haB5tM"), None);
    }

    #[test]
    fn photos_on_tiktok() {
        let image = |n: u32| {
            serde_json::json!({"imageWidth": 1080, "imageURL": {"urlList": [
                format!("https://c.example/{n}~tplv.webp?x=1"),
                format!("https://c.example/{n}~tplv.jpeg?x=1"),
            ]}})
        };
        let post = |id: &str| {
            serde_json::json!({"id": id, "desc": "A goat #dave", "author": {"uniqueId": "hullcity"},
                "imagePost": {"images": [image(1), image(2)]}})
        };
        let html = page(
            "application/json",
            serde_json::json!([post("1"), post("7557")]),
        );
        let found = tiktok(&html, "7557").unwrap();
        assert_eq!(
            found.media,
            [photo("1~tplv.jpeg?x=1"), photo("2~tplv.jpeg?x=1")]
        );
        assert_eq!(found.file_name(1), "hullcity – A goat #dave (2).jpeg");
        assert_eq!(tiktok(&html, "9"), None);
    }

    #[test]
    fn photos_on_linkedin() {
        let about = |kind: &str, image: &str| {
            page(
                "application/ld+json",
                serde_json::json!({"@type": kind, "articleBody": "Look up!\nTonight",
                    "author": {"@type": "Organization", "name": "NASA", "image": {"url": "https://c.example/logo"}},
                    "image": {"url": image}}),
            )
        };
        let list = |names: &[&str]| {
            let items: String = names
                .iter()
                .map(|n| format!("<li><img data-delayed-url=\"https://c.example/image-shrink_800/{n}?e=1&amp;t=2\" alt=\"\"></li>"))
                .collect();
            format!("<ul class=\"x\" data-test-id=\"feed-images-content\">{items}</ul>")
        };
        let main = "https://c.example/image-shrink_800/a?e=1&t=3";
        let post = linkedin(&format!(
            "{}{}{}",
            about("SocialMediaPosting", main),
            list(&["a", "b"]),
            list(&["other"])
        ))
        .unwrap();
        assert_eq!(
            post.media,
            [
                photo("image-shrink_800/a?e=1&t=2"),
                photo("image-shrink_800/b?e=1&t=2")
            ]
        );
        assert_eq!(post.file_name(0), "NASA – Look up! (1).jpg");
        // Words only, with somebody else's photos below.
        let words = format!("{}{}", about("SocialMediaPosting", ""), list(&["other"]));
        let words = linkedin(&words).unwrap();
        assert!(words.media.is_empty() && !words.for_yt_dlp);
        // Or a video of somebody else: yt-dlp takes the first one in the page.
        let video = "<video data-sources=\"[]\"></video>";
        let below = format!("<section class=\"my-3 related-posts\">{video}</section>");
        let own = about("SocialMediaPosting", "");
        let words = linkedin(&format!("{own}{below}")).unwrap();
        assert!(words.media.is_empty() && !words.for_yt_dlp);
        assert!(
            linkedin(&format!("{own}{video}{below}"))
                .unwrap()
                .for_yt_dlp
        );
        assert!(linkedin(&about("VideoObject", "")).unwrap().for_yt_dlp);
        assert_eq!(linkedin("<html>Join LinkedIn</html>"), None);
    }

    #[test]
    fn photos_that_only_members_see() {
        for url in [
            "https://www.facebook.com/photo/?fbid=10152716010956729",
            "https://m.facebook.com/photo.php?fbid=1",
            "https://www.facebook.com/NASA/photos/a.1/2/",
        ] {
            let Some(PrismError::Failed { text, fix, .. }) = photo_for_members(url) else {
                panic!("{url}");
            };
            assert_eq!(
                (text.args["site"].as_str(), fix),
                ("Facebook", Fix::OpenBrowser)
            );
        }
        for url in [
            "https://www.facebook.com/NASA/videos/2948042888853925/",
            "https://www.facebook.com/watch/?v=2948042888853925",
            "https://example.com/photo/1",
        ] {
            assert!(photo_for_members(url).is_none(), "{url}");
        }
    }

    /// The pages as the sites gave them, saved by hand: `PRISM_PAGES=<folder> cargo test -p
    /// prism-mobile saved_pages -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs PRISM_PAGES"]
    fn saved_pages() {
        let dir = std::path::PathBuf::from(std::env::var("PRISM_PAGES").unwrap());
        for (file, url) in [
            ("ig1", "https://www.instagram.com/p/BqvsDleB3lV/"),
            ("ig2", "https://www.instagram.com/p/BoHk1haB5tM/"),
            ("ig3", "https://www.instagram.com/p/BQ0eAlwhDrw/"),
            (
                "tt1",
                "https://www.tiktok.com/@hullcity/photo/7557376330036153622",
            ),
            ("li1", "https://www.linkedin.com/posts/a"),
            ("li-welc", "https://www.linkedin.com/posts/b"),
            ("li-2026", "https://www.linkedin.com/posts/c"),
        ] {
            let html = std::fs::read(dir.join(format!("{file}.html"))).unwrap();
            let html = String::from_utf8_lossy(&html);
            let post = match place(url).unwrap() {
                Place::Instagram { code } => instagram(&html, &code),
                Place::TikTokPhotos { id } => tiktok(&html, &id),
                _ => linkedin(&html),
            };
            let post = post.unwrap();
            println!(
                "{file}: {} for yt-dlp: {}",
                post.media.len(),
                post.for_yt_dlp
            );
            for at in 0..post.media.len() {
                println!("  {}\n    {}", post.file_name(at), post.media[at].url);
            }
        }
    }

    #[test]
    fn a_pin_is_a_photo_or_a_video() {
        let head = r#"<meta content="https://i.pinimg.com/736x/96/d0/a.jpg" name="og:image" property="og:image"/>
            <meta content="Tom &amp; Jerry | Paper craft, Paper" property="og:title"/>"#;
        let photo = pin(head).unwrap();
        assert_eq!(photo.file_name(0), "Tom & Jerry.jpg");
        assert!(!photo.for_yt_dlp);
        let video = pin(&format!(
            "{head}\"videos\":{{\"videoUrls\":[\"https://v\"]}}"
        ));
        assert!(video.unwrap().for_yt_dlp);
    }

    #[test]
    fn linkedin_says_where_a_link_leads() {
        let page = r#"<a class="b" data-tracking-control-name="external_url_click" href="https://www.esa.int/?a=1&amp;b=2">x</a>"#;
        assert_eq!(
            leads_to(page).as_deref(),
            Some("https://www.esa.int/?a=1&b=2")
        );
        assert_eq!(leads_to("<a href=\"https://a.b\">x</a>"), None);
    }
}
