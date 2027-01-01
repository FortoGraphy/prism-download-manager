//! Pages read a moment ago. On a computer only the videos of a post, which is one page.
//!
//! On a phone, starting yt-dlp takes seconds, and YouTube's scripts take more. A video that was
//! just opened (or played) and is now added has been read already: its download gets the same
//! answer, and when yt-dlp has to download it, yt-dlp gets it too (`--load-info-json`).
//!
//! An answer serves one download: whatever goes wrong with it, the next try reads the page
//! again. It is also read again when the links in it are about to expire. The links of a live
//! stream are only good for a moment, so its answer is never kept. The answers are only kept in
//! memory: they hold links and cookies that are good for the user's account.

use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use crate::model::{Probe, RequestContext, VideoInfo};

/// Answers kept: a post may bring twenty videos…
const KEEP: usize = 24;
/// …but an answer can have a megabyte…
const KEEP_BYTES: usize = 8 << 20;
/// …and the biggest one that is: how big it gets is up to the page.
const BIGGEST: usize = 8 << 20;
/// For how long, when the links don't say how long they last…
const UNKNOWN: Duration = Duration::from_secs(10 * 60);
/// …and at most, when they do: the phone may be in another network by then, and many links only
/// work from the address that asked for them.
const LONGEST: Duration = Duration::from_secs(60 * 60);
/// A link has to last this long after the download starts with it.
const LEFT: Duration = Duration::from_secs(10 * 60);
/// Pages remembered to be asked the usual way ([`Pages::goes_usual_way`]).
const USUAL: usize = 20;

/// What the answer depends on, besides the time.
#[derive(Clone, Debug, PartialEq)]
struct Question {
    url: String,
    cookies: Option<String>,
    referer: Option<String>,
    user_agent: Option<String>,
    headers: Vec<(String, String)>,
}

impl Question {
    fn new(url: &str, ctx: &RequestContext) -> Question {
        // YouTube doesn't get the browser's name, and who isn't signed in gets the same answer
        // from every page (see `probe::context_args`).
        let any = crate::probe::is_youtube(url) && ctx.cookies.is_none();
        Question {
            url: url.into(),
            cookies: ctx.cookies.clone(),
            referer: ctx.referer.clone().filter(|_| !any),
            user_agent: ctx.user_agent.clone().filter(|_| !any),
            headers: ctx.headers.clone(),
        }
    }
}

struct Page {
    question: Question,
    /// It was asked for as a playlist and is a single video.
    as_playlist: bool,
    /// Which video it is.
    id: String,
    webpage_url: String,
    json: Arc<str>,
    read: SystemTime,
    until: SystemTime,
}

#[derive(Default)]
struct Known {
    pages: Vec<Page>,
    /// Pages that got no quick answer, or whose links a site refused, and when.
    usual: Vec<(String, SystemTime)>,
    /// How many times everything was forgotten (another network).
    forgotten: u64,
}

#[derive(Default)]
pub(crate) struct Pages(Mutex<Known>);

impl Pages {
    /// For [`Pages::keep`]: when the page is asked for.
    pub fn asking(&self) -> u64 {
        self.0.lock().map_or(0, |known| known.forgotten)
    }

    /// Keeps yt-dlp's answer (`json`, read as `probe`) for the download that may follow. Not
    /// when everything was forgotten since it was asked for: its links are for the network from
    /// before.
    pub fn keep(&self, asked: u64, url: &str, ctx: &RequestContext, json: String, probe: &Probe) {
        self.keep_at(asked, url, ctx, json, probe, SystemTime::now());
    }

    fn keep_at(
        &self,
        asked: u64,
        url: &str,
        ctx: &RequestContext,
        json: String,
        probe: &Probe,
        now: SystemTime,
    ) {
        let Probe::Video(info) = probe else { return };
        let settled = matches!(
            info.live_status.as_deref(),
            None | Some("not_live" | "was_live")
        );
        if info.is_live
            || !settled
            || json.len() > BIGGEST
            || !info.formats.iter().any(|f| f.usable)
        {
            return;
        }
        let until = match expiry(info) {
            Some(end) => now + LONGEST.min(left(end, now).saturating_sub(LEFT)),
            None => now + UNKNOWN,
        };
        if until <= now {
            return;
        }
        let question = Question::new(url, ctx);
        let Ok(mut known) = self.0.lock() else { return };
        if known.forgotten != asked {
            return;
        }
        let pages = &mut known.pages;
        pages.retain(|p| p.question != question && p.fresh(now));
        let bytes = |pages: &[Page]| pages.iter().map(|p| p.json.len()).sum::<usize>();
        while pages.len() >= KEEP || (!pages.is_empty() && bytes(pages) + json.len() > KEEP_BYTES) {
            pages.remove(0);
        }
        pages.push(Page {
            question,
            as_playlist: ctx.want_playlist,
            id: info.id.clone(),
            webpage_url: info.webpage_url.clone(),
            json: json.into(),
            read: now,
            until,
        });
    }

    /// The answer to the same question, if it is still good.
    pub fn find(&self, url: &str, ctx: &RequestContext) -> Option<Arc<str>> {
        self.find_at(url, ctx, SystemTime::now())
    }

    fn find_at(&self, url: &str, ctx: &RequestContext, now: SystemTime) -> Option<Arc<str>> {
        let question = Question::new(url, ctx);
        let known = self.0.lock().ok()?;
        known
            .pages
            .iter()
            .find(|p| {
                p.question == question && p.fresh(now) && (p.as_playlist || !ctx.want_playlist)
            })
            .map(|p| p.json.clone())
    }

    /// Forgets the answers for the page at `url`, whose links were refused, or everything
    /// (another network).
    pub fn forget(&self, url: Option<&str>) {
        self.forget_at(url, SystemTime::now());
    }

    fn forget_at(&self, url: Option<&str>, now: SystemTime) {
        let Ok(mut known) = self.0.lock() else { return };
        let Some(url) = url else {
            *known = Known {
                forgotten: known.forgotten + 1,
                ..Known::default()
            };
            return;
        };
        // The page may be asked for by another of its addresses the next time.
        let mut names = vec![url.to_string()];
        known.pages.retain(|p| {
            let same = p.question.url == url || p.webpage_url == url;
            if same {
                names.extend([p.question.url.clone(), p.webpage_url.clone()]);
            }
            !same
        });
        names.sort();
        names.dedup();
        for name in names {
            known.go_usual_way(name, now);
        }
    }

    /// The page at `url` got no quick answer: the next question about it doesn't lose time on
    /// one.
    pub fn go_usual_way(&self, url: &str) {
        if let Ok(mut known) = self.0.lock() {
            known.go_usual_way(url.into(), SystemTime::now());
        }
    }

    /// The quick way was no good for the page at `url`, not long ago.
    pub fn goes_usual_way(&self, url: &str) -> bool {
        self.goes_usual_way_at(url, SystemTime::now())
    }

    fn goes_usual_way_at(&self, url: &str, now: SystemTime) -> bool {
        self.0.lock().is_ok_and(|known| {
            let lately = |at: &SystemTime| now.duration_since(*at).is_ok_and(|d| d < LONGEST);
            known.usual.iter().any(|(u, at)| u == url && lately(at))
        })
    }

    /// A download of `info` starts: takes the answer it came from out, so that no other try gets
    /// it.
    pub fn take(&self, info: &VideoInfo) -> Option<Arc<str>> {
        let now = SystemTime::now();
        let mut known = self.0.lock().ok()?;
        let mut taken = None;
        known.pages.retain(|p| {
            let same = p.id == info.id && p.webpage_url == info.webpage_url;
            if same && p.fresh(now) {
                taken = Some(p.json.clone());
            }
            !same
        });
        taken
    }
}

impl Known {
    fn go_usual_way(&mut self, url: String, now: SystemTime) {
        self.usual.retain(|(u, _)| *u != url);
        if self.usual.len() >= USUAL {
            self.usual.remove(0);
        }
        self.usual.push((url, now));
    }
}

impl Page {
    /// Still good. A clock that was set back says nothing about the links' age.
    fn fresh(&self, now: SystemTime) -> bool {
        now >= self.read && now < self.until
    }
}

fn left(end: u64, now: SystemTime) -> Duration {
    (SystemTime::UNIX_EPOCH + Duration::from_secs(end))
        .duration_since(now)
        .unwrap_or_default()
}

/// The time (Unix, seconds) at which the first of the video's links stops working, when they
/// say so.
fn expiry(info: &VideoInfo) -> Option<u64> {
    info.formats
        .iter()
        .filter(|f| f.usable)
        .filter_map(|f| link_expiry(f.url.as_deref()?))
        .min()
}

/// The time in one link: `?expire=1766600000`, `/expire/1766600000/`, `exp=1766600000~acl=…`.
fn link_expiry(url: &str) -> Option<u64> {
    let url = url.to_ascii_lowercase().replace("%3d", "=");
    let mut parts = url.split(['?', '&', '/', ';', '~', ',', '#']).peekable();
    let mut first = None;
    while let Some(part) = parts.next() {
        let (key, value) = match part.split_once('=') {
            // `hdnts=exp=…` too.
            Some((key, value)) => match value.split_once('=') {
                Some(inner) => inner,
                None => (key, value),
            },
            None => (part, parts.peek().copied().unwrap_or_default()),
        };
        let names_an_end = key.contains("exp") || matches!(key, "e" | "validto" | "valid_to");
        if names_an_end
            && value.len() == 10
            && let Ok(at) = value.parse::<u64>()
        {
            first = Some(first.map_or(at, |f: u64| f.min(at)));
        }
    }
    first
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::parse_probe_json;

    const URL: &str = "https://example.com/v/1";

    fn at(secs: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(secs)
    }

    const NOW: u64 = 1_766_600_000;

    fn json(link: &str) -> String {
        serde_json::json!({
            "id": "1", "title": "T", "webpage_url": URL, "extractor": "example",
            "formats": [{"format_id": "18", "url": link, "ext": "mp4", "protocol": "https",
                         "vcodec": "avc1", "acodec": "mp4a", "height": 360}]
        })
        .to_string()
    }

    fn kept(link: &str) -> Pages {
        let pages = Pages::default();
        let j = json(link);
        let p = parse_probe_json(&j).unwrap();
        pages.keep_at(0, URL, &Default::default(), j, &p, at(NOW));
        pages
    }

    fn found(pages: &Pages, after: u64) -> bool {
        pages
            .find_at(URL, &Default::default(), at(NOW + after))
            .is_some()
    }

    #[test]
    fn links_say_when_they_stop_working() {
        let e = |u: &str| {
            let Probe::Video(i) = parse_probe_json(&json(u)).unwrap() else {
                unreachable!()
            };
            expiry(&i)
        };
        for u in [
            "https://r1.googlevideo.com/videoplayback?expire=1766620000&ei=x",
            "https://m.googlevideo.com/api/manifest/hls_playlist/expire/1766620000/ei/x",
            "https://v.example/a.m3u8?hdnts=st=1766600000~exp=1766620000~acl=/*",
            "https://v.example/a.mp4?Expires=1766620000&Signature=x",
            "https://v.example/a.mp4?token=x&e=1766620000",
            "https://v.example/a.m3u8?hdnea=exp%3D1766620000~acl%3D*",
        ] {
            assert_eq!(e(u), Some(1_766_620_000), "{u}");
        }
        assert_eq!(e("https://v.example/1766620000/a.mp4?id=1766620000"), None);
        assert_eq!(e("https://v.example/a.mp4?size=17666200001"), None);
    }

    #[test]
    fn an_answer_is_good_until_its_links_expire() {
        // Nothing known: ten minutes.
        let p = kept("https://v.example/a.mp4");
        assert!(found(&p, 9 * 60) && !found(&p, 10 * 60));
        // Six hours, but an hour at most.
        let p = kept(&format!(
            "https://v.example/a.mp4?expire={}",
            NOW + 6 * 3600
        ));
        assert!(found(&p, 59 * 60) && !found(&p, 60 * 60));
        // Twenty minutes: the download still has to start.
        let p = kept(&format!("https://v.example/a.mp4?expire={}", NOW + 20 * 60));
        assert!(found(&p, 9 * 60) && !found(&p, 10 * 60));
        // Expired already, or about to.
        assert!(!found(
            &kept("https://v.example/a.mp4?expire=1000000000"),
            0
        ));
        let p = kept(&format!("https://v.example/a.mp4?expire={}", NOW + 60));
        assert!(!found(&p, 0));
        // The clock was set back.
        let p = kept("https://v.example/a.mp4");
        assert!(p.find_at(URL, &Default::default(), at(NOW - 5)).is_none());
    }

    #[test]
    fn only_the_same_question_gets_the_answer() {
        let p = kept("https://v.example/a.mp4");
        let ask = |url: &str, ctx: &RequestContext| p.find_at(url, ctx, at(NOW)).is_some();
        let none = RequestContext::default();
        assert!(ask(URL, &none));
        assert!(!ask("https://example.com/v/2", &none));
        for other in [
            RequestContext {
                cookies: Some("sid=1".into()),
                ..none.clone()
            },
            RequestContext {
                user_agent: Some("Mozilla/5.0".into()),
                ..none.clone()
            },
            RequestContext {
                referer: Some("https://other.example/".into()),
                ..none.clone()
            },
            RequestContext {
                want_playlist: true,
                ..none.clone()
            },
        ] {
            assert!(!ask(URL, &other), "{other:?}");
        }
        // YouTube gives everybody who isn't signed in the same.
        let yt = "https://www.youtube.com/watch?v=xvT1jH8B9AM";
        let browser = RequestContext {
            user_agent: Some("Mozilla/5.0".into()),
            referer: Some(yt.into()),
            ..none.clone()
        };
        assert_eq!(Question::new(yt, &browser), Question::new(yt, &none));
        let signed_in = RequestContext {
            cookies: Some("SID=x".into()),
            ..browser.clone()
        };
        assert_ne!(Question::new(yt, &signed_in), Question::new(yt, &none));
    }

    #[test]
    fn an_answer_serves_one_download() {
        let pages = Pages::default();
        let j = json("https://v.example/a.mp4");
        let Probe::Video(info) = parse_probe_json(&j).unwrap() else {
            unreachable!()
        };
        let none = RequestContext::default();
        pages.keep(0, URL, &none, j.clone(), &Probe::Video(info.clone()));
        assert!(pages.find(URL, &none).is_some());
        // Looking doesn't use it up; starting a download does.
        assert!(pages.find(URL, &none).is_some());
        assert_eq!(pages.take(&info).as_deref(), Some(j.as_str()));
        assert!(pages.find(URL, &none).is_none() && pages.take(&info).is_none());
    }

    #[test]
    fn a_page_is_forgotten_by_any_of_its_addresses() {
        let short = "https://exam.ple/1";
        let two = || {
            let pages = kept("https://v.example/a.mp4");
            let j = json("https://v.example/a.mp4");
            let mut other: serde_json::Value = serde_json::from_str(&j).unwrap();
            (other["id"], other["webpage_url"]) = ("2".into(), format!("{URL}2").into());
            for (url, j) in [(short, j), ("https://exam.ple/2", other.to_string())] {
                let p = parse_probe_json(&j).unwrap();
                pages.keep_at(0, url, &Default::default(), j, &p, at(NOW));
            }
            pages
        };
        let there =
            |p: &Pages, url: &str| p.find_at(url, &Default::default(), at(NOW + 1)).is_some();
        let usual = |p: &Pages, url: &str, after: u64| p.goes_usual_way_at(url, at(NOW + after));
        // By the address of the page itself: also the answer that a short link got.
        let p = two();
        p.forget_at(Some(URL), at(NOW + 1));
        assert!(!there(&p, URL) && !there(&p, short) && there(&p, "https://exam.ple/2"));
        assert!(usual(&p, URL, 2) && usual(&p, short, 2));
        assert!(!usual(&p, "https://exam.ple/2", 2));
        // Not forever, and not when the clock was set back.
        assert!(usual(&p, URL, 3600) && !usual(&p, URL, 3601) && !usual(&p, URL, 0));
        // By the short link: that answer only, and the page by both.
        let p = two();
        p.forget_at(Some(short), at(NOW + 1));
        assert!(!there(&p, short) && usual(&p, short, 2) && usual(&p, URL, 2));
        // Another network: nothing is known, and nothing is held against any page.
        p.forget_at(None, at(NOW + 3));
        assert!(!there(&p, "https://exam.ple/2") && !usual(&p, URL, 4));
        // The memory has an end.
        for n in 0..100 {
            p.forget_at(Some(&format!("{URL}{n}")), at(NOW));
            p.forget_at(Some(URL), at(NOW));
        }
        assert_eq!(p.0.lock().unwrap().usual.len(), USUAL);
        assert!(usual(&p, URL, 1) && usual(&p, &format!("{URL}99"), 1));
    }

    #[test]
    fn an_answer_for_the_network_from_before_isnt_kept() {
        let none = RequestContext::default();
        let j = json("https://v.example/a.mp4");
        let probe = parse_probe_json(&j).unwrap();
        let pages = Pages::default();
        let asked = pages.asking();
        pages.forget(None);
        pages.keep(asked, URL, &none, j.clone(), &probe);
        assert!(pages.find(URL, &none).is_none());
        // Another page that was refused meanwhile has nothing to do with it.
        let asked = pages.asking();
        pages.forget(Some(&format!("{URL}2")));
        pages.keep(asked, URL, &none, j, &probe);
        assert!(pages.find(URL, &none).is_some());
    }

    #[test]
    fn live_streams_and_empty_answers_arent_kept() {
        let none = RequestContext::default();
        for (key, value) in [
            ("is_live", serde_json::json!(true)),
            ("live_status", serde_json::json!("is_live")),
            ("live_status", serde_json::json!("is_upcoming")),
            ("live_status", serde_json::json!("post_live")),
            ("formats", serde_json::json!([])),
        ] {
            let mut v: serde_json::Value =
                serde_json::from_str(&json("https://v.example/a.mp4")).unwrap();
            v[key] = value;
            let probe = parse_probe_json(&v.to_string()).unwrap();
            let pages = Pages::default();
            pages.keep(0, URL, &none, v.to_string(), &probe);
            assert!(pages.find(URL, &none).is_none(), "{key}");
        }
    }

    #[test]
    fn only_the_last_few_are_kept() {
        let pages = Pages::default();
        let none = RequestContext::default();
        let j = json("https://v.example/a.mp4");
        let probe = parse_probe_json(&j).unwrap();
        let huge = format!("{j}{}", " ".repeat(BIGGEST));
        pages.keep(0, URL, &none, huge, &probe);
        assert!(pages.find(URL, &none).is_none());
        for n in 0..KEEP + 2 {
            pages.keep(0, &format!("{URL}{n}"), &none, j.clone(), &probe);
        }
        assert_eq!(pages.0.lock().unwrap().pages.len(), KEEP);
        assert!(pages.find(&format!("{URL}0"), &none).is_none());
        assert!(pages.find(&format!("{URL}{}", KEEP + 1), &none).is_some());
    }
}
