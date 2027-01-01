//! robots.txt (RFC 9309) for the Site Grabber: which pages a site asks crawlers to leave alone
//! (Settings › Site Grabber › Respect robots.txt).

use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::OnceCell;
use url::Url;

/// The name a site can address Prism by; without a group of its own the one for `*` counts.
const NAME: &str = "prism";
/// What of the file is read, as search engines do.
const MAX_SIZE: usize = 500 * 1024;
const TIME: Duration = Duration::from_secs(10);

/// The rules of the sites a crawl meets, each asked for once.
pub(crate) struct Robots {
    client: reqwest::Client,
    /// `None`: they aren't respected. A site that doesn't answer holds up only its own pages.
    sites: Option<Mutex<HashMap<String, Arc<OnceCell<Rules>>>>>,
}

impl Robots {
    pub fn new(client: reqwest::Client, respect: bool) -> Self {
        Self {
            client,
            sites: respect.then(Default::default),
        }
    }

    /// Whether the site lets crawlers fetch `url`. A site without a readable robots.txt does.
    pub async fn allows(&self, url: &Url) -> bool {
        let Some(sites) = &self.sites else {
            return true;
        };
        if !matches!(url.scheme(), "http" | "https") {
            return true;
        }
        let origin = url.origin().ascii_serialization();
        let site = sites.lock().entry(origin.clone()).or_default().clone();
        let rules = site
            .get_or_init(|| async { Rules::parse(&self.fetch(&origin).await.unwrap_or_default()) })
            .await;
        let path = match url.query() {
            Some(q) => format!("{}?{q}", url.path()),
            None => url.path().to_string(),
        };
        rules.allow(&encoded(&path))
    }

    async fn fetch(&self, origin: &str) -> Option<String> {
        let get = self
            .client
            .get(format!("{origin}/robots.txt"))
            .timeout(TIME);
        let mut resp = get.send().await.ok()?.error_for_status().ok()?;
        let mut text = Vec::new();
        while let Some(chunk) = resp.chunk().await.ok()? {
            text.extend_from_slice(&chunk);
            if text.len() >= MAX_SIZE {
                text.truncate(MAX_SIZE);
                break;
            }
        }
        Some(String::from_utf8_lossy(&text).into_owned())
    }
}

/// The lines that count for Prism: whether each allows, and its path pattern.
#[derive(Debug, Default, PartialEq)]
struct Rules(Vec<(bool, String)>);

impl Rules {
    fn parse(text: &str) -> Self {
        let mut own: Option<Vec<(bool, String)>> = None;
        let mut all = Vec::new();
        // Whom the current group is for. Names follow each other, then their rules.
        let (mut for_own, mut for_all, mut in_rules) = (false, false, true);
        for line in text.trim_start_matches('\u{feff}').lines() {
            let line = line.split('#').next().unwrap_or("");
            let Some((key, value)) = line.split_once(':') else {
                continue;
            };
            let value = value.trim();
            match key.trim().to_ascii_lowercase().as_str() {
                "user-agent" => {
                    if in_rules {
                        (for_own, for_all, in_rules) = (false, false, false);
                    }
                    // "Prism/1.4" is Prism as well.
                    let name = value.split(['/', ' ']).next().unwrap_or("");
                    for_all |= name == "*";
                    if name.eq_ignore_ascii_case(NAME) {
                        for_own = true;
                        own.get_or_insert_default();
                    }
                }
                rule @ ("allow" | "disallow") => {
                    in_rules = true;
                    // An empty "Disallow:" forbids nothing.
                    if value.is_empty() {
                        continue;
                    }
                    let rule = (rule == "allow", encoded(value));
                    if for_own && let Some(own) = &mut own {
                        own.push(rule.clone());
                    }
                    if for_all {
                        all.push(rule);
                    }
                }
                _ => {}
            }
        }
        Self(own.unwrap_or(all))
    }

    /// The longest matching rule decides; as long as each other, the one that allows.
    fn allow(&self, path: &str) -> bool {
        let matching = self.0.iter().filter(|(_, rule)| matches(rule, path));
        matching
            .max_by_key(|(allow, rule)| (rule.len(), *allow))
            .is_none_or(|(allow, _)| *allow)
    }
}

/// A pattern or a path written the one way both can be compared in: `/věci` and `/v%c4%9bci`
/// are `/v%C4%9Bci`, `/%7Eme` is `/~me`.
fn encoded(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&b, after)) = rest.split_first() {
        rest = after;
        let hex = |b: &u8| (*b as char).to_digit(16);
        if b == b'%'
            && let Some((high, low)) = after.first().and_then(hex).zip(after.get(1).and_then(hex))
        {
            rest = &after[2..];
            let b = (high * 16 + low) as u8;
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                out.push(b as char);
            } else {
                out.push_str(&format!("%{b:02X}"));
            }
        } else if b.is_ascii_graphic() && !b"\"<>`{}".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Whether `path` begins with `rule`, where `*` is anything and a `$` at the end is the end.
fn matches(rule: &str, path: &str) -> bool {
    let (rule, to_the_end) = match rule.strip_suffix('$') {
        Some(r) => (r, true),
        None => (rule, false),
    };
    let mut parts = rule.split('*');
    let Some(mut rest) = parts.next().and_then(|first| path.strip_prefix(first)) else {
        return false;
    };
    let mut parts = parts.peekable();
    while let Some(part) = parts.next() {
        if to_the_end && parts.peek().is_none() {
            // The last piece has to sit at the end, wherever it also is before.
            return rest.ends_with(part);
        }
        match rest.find(part) {
            Some(at) => rest = &rest[at + part.len()..],
            None => return false,
        }
    }
    !to_the_end || rest.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn allow(text: &str, path: &str) -> bool {
        Rules::parse(text).allow(path)
    }

    #[test]
    fn the_longest_rule_decides() {
        let t = "User-agent: *\nDisallow: /private/\nAllow: /private/public/\n";
        assert!(allow(t, "/"));
        assert!(!allow(t, "/private/a.html"));
        assert!(allow(t, "/private/public/a.html"));
        assert!(allow(t, "/privately"));
        // Equally long: allowed.
        assert!(allow("User-agent: *\nDisallow: /a\nAllow: /a", "/a"));
        assert!(!allow("user-agent:*\r\ndisallow:/\r\n", "/x"));
        assert!(allow("", "/x"));
        assert!(allow("User-agent: *\nDisallow:\n", "/x"));
        assert!(allow("<html>not found</html>", "/x"));
    }

    #[test]
    fn a_group_for_prism_replaces_the_general_one() {
        let t = "User-agent: googlebot\nDisallow: /g\n\n\
                 User-agent: *\nDisallow: /all # everyone\n\n\
                 User-agent: other\nUser-agent: Prism/1.0\nDisallow: /own\n\n\
                 User-agent: prism\nDisallow: /more\n";
        assert!(allow(t, "/g") && allow(t, "/all"));
        assert!(!allow(t, "/own") && !allow(t, "/more"));
        let nobody = "User-agent: *\nDisallow: /\n\nUser-agent: prism\nDisallow:\n";
        assert!(allow(nobody, "/x"));
    }

    #[test]
    fn patterns() {
        assert!(matches("/*.php", "/a/b.php?x=1"));
        assert!(!matches("/*.php$", "/a/b.php?x=1"));
        assert!(matches("/*.php$", "/a.php/b.php"));
        assert!(matches("/a*b*c", "/a1b2c3"));
        assert!(!matches("/a*b*c", "/a1c2b3"));
        assert!(matches("/$", "/") && !matches("/$", "/a"));
        assert!(matches("/*?", "/a?b") && !matches("/*?", "/a"));
    }

    #[test]
    fn one_address_written_in_two_ways() {
        for (rule, url) in [
            ("/věci", "https://a.cz/věci/a"),
            ("/v%c4%9bci/", "https://a.cz/v%C4%9Bci/a"),
            ("/v%C4%9Bci/", "https://a.cz/v%c4%9bci/a"),
            ("/%7Eme/", "https://a.cz/~me/a"),
            ("/~me/", "https://a.cz/%7eme/a"),
            ("/a b/", "https://a.cz/a b/c"),
            ("/100%", "https://a.cz/100%"),
        ] {
            let text = format!("User-agent: *\nDisallow: {rule}\n");
            let path = encoded(Url::parse(url).unwrap().path());
            assert!(!allow(&text, &path), "{rule} {url}");
        }
        // Not the same place: an encoded slash is part of a name.
        assert!(allow("User-agent: *\nDisallow: /a%2Fb\n", &encoded("/a/b")));
    }

    #[tokio::test]
    async fn a_site_that_does_not_answer_holds_up_only_itself() {
        use axum::{Router, routing::get};
        let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = |l: &tokio::net::TcpListener, path: &str| {
            Url::parse(&format!("http://{}{path}", l.local_addr().unwrap())).unwrap()
        };
        let (stuck, closed) = (url(&silent, "/"), url(&listener, "/closed/a"));
        let app = Router::new().route(
            "/robots.txt",
            get(|| async { "User-agent: *\nDisallow: /closed\n" }),
        );
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let robots = Arc::new(Robots::new(reqwest::Client::new(), true));
        let first = robots.clone();
        let waiting = tokio::spawn(async move { first.allows(&stuck).await });
        tokio::time::sleep(Duration::from_millis(200)).await;
        let asked = tokio::time::timeout(Duration::from_secs(5), robots.allows(&closed));
        assert!(!asked.await.expect("waited for the other site"));
        assert!(!waiting.is_finished());
        waiting.abort();
    }
}
