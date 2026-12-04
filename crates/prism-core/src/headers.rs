//! The request headers a download is sent with, as the "Download File" window shows them: the
//! page the link was on (`Referer`), the User-Agent, the cookies and every other header — and
//! the sites whose headers are remembered, so that the next link pasted for one of them goes out
//! with them at once.

use serde::{Deserialize, Serialize};
use url::Url;

use crate::manager::NewItem;
use crate::model::ItemKind;
use crate::settings::Settings;

/// The request headers of a download as the "Download File" window shows them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct HeaderSet {
    /// The page the link was on, sent as `Referer`: servers that only answer their own site.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub referer: Option<String>,
    /// The `User-Agent`; `None` leaves the default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_agent: Option<String>,
    /// The `Cookie` header.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cookies: Option<String>,
    /// Every other header.
    pub headers: Vec<(String, String)>,
}

impl HeaderSet {
    /// The headers `n` goes out with.
    pub fn of(n: &NewItem) -> Self {
        Self {
            referer: n.referer.clone(),
            user_agent: n.user_agent.clone(),
            cookies: n.cookies.clone(),
            headers: n.headers.clone(),
        }
    }

    /// Makes `n` go out with exactly these, as they are ([`Self::normalized`] first), and marks
    /// them as settled: what a remembered site has is not added to them again
    /// ([`apply_rules`]).
    pub fn settle(&self, n: &mut NewItem) {
        n.referer = self.referer.clone();
        n.user_agent = self.user_agent.clone();
        n.cookies = self.cookies.clone();
        n.headers = self.headers.clone();
        n.headers_set = true;
    }

    /// [`Self::normalized`] and [`Self::settle`].
    pub fn write_to(&self, n: &mut NewItem) -> anyhow::Result<Self> {
        let headers = self.normalized()?;
        headers.settle(n);
        Ok(headers)
    }

    /// The same headers tidied up: blanks are none, a `Referer`, `User-Agent` or `Cookie` line
    /// among `headers` goes to its field (one that is set already wins), and a header the engine
    /// sets itself is left out. A header that can't go on the wire is an error naming it.
    pub fn normalized(&self) -> anyhow::Result<Self> {
        let text = |v: &Option<String>| {
            v.as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };
        let mut out = Self {
            referer: text(&self.referer),
            user_agent: text(&self.user_agent),
            cookies: text(&self.cookies),
            headers: Vec::new(),
        };
        for (name, value) in &self.headers {
            let name = name.trim();
            if !is_token(name) {
                anyhow::bail!("invalid header name {name:?}");
            }
            let value = value.trim();
            if !is_field_value(value) {
                anyhow::bail!("header {name} has a value that can't be sent");
            }
            match name.to_ascii_lowercase().as_str() {
                "referer" => {
                    out.referer.get_or_insert_with(|| value.to_string());
                }
                "user-agent" => {
                    out.user_agent.get_or_insert_with(|| value.to_string());
                }
                "cookie" => {
                    out.cookies.get_or_insert_with(|| value.to_string());
                }
                // The engine sizes and encodes its requests itself.
                "range" | "if-range" | "host" | "content-length" | "accept-encoding"
                | "connection" | "transfer-encoding" => {}
                _ => out.headers.push((name.to_string(), value.to_string())),
            }
        }
        Ok(out)
    }
}

/// Whether `name` is an HTTP header name (RFC 9110 `token`).
fn is_token(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

/// Whether `value` can go in a header as it is: visible text, spaces and tabs.
fn is_field_value(value: &str) -> bool {
    value
        .chars()
        .all(|c| c == '\t' || (' '..='\u{ff}').contains(&c))
}

/// The headers a site's downloads are sent with, remembered from the "Download File" window.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct HeaderRule {
    /// The host they are for: itself and the names below it (`example.com` covers
    /// `cdn.example.com`).
    pub host: String,
    pub headers: HeaderSet,
}

/// Whether a rule for `rule` covers a link to the host of `url`: the same name, or one below it.
pub fn host_matches(rule: &str, url: &Url) -> bool {
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let rule = rule.trim().trim_end_matches('.').to_ascii_lowercase();
    if rule.is_empty() {
        return false;
    }
    // An address is only itself: `10.0.0.1` is neither a rule's `1` nor under one.
    if host.parse::<std::net::IpAddr>().is_ok() || rule.parse::<std::net::IpAddr>().is_ok() {
        return host == rule;
    }
    host == rule || host.ends_with(&format!(".{rule}"))
}

/// The rule remembered for the site `url` is on, the closest one.
pub fn rule_for<'a>(settings: &'a Settings, url: &Url) -> Option<&'a HeaderRule> {
    settings
        .sites
        .header_rules
        .iter()
        .filter(|r| host_matches(&r.host, url))
        .max_by_key(|r| r.host.len())
}

/// Adds to `n` what the site's remembered headers have and `n` lacks: what the browser sent
/// with the link stays. Nothing once the headers were settled ([`HeaderSet::write_to`]).
/// Whether anything was added.
pub fn apply_rules(n: &mut NewItem, settings: &Settings) -> bool {
    if n.headers_set || n.request.is_some() {
        return false;
    }
    let kind = n.kind.unwrap_or_else(|| ItemKind::from_url(&n.url));
    if !matches!(kind, ItemKind::Http | ItemKind::Hls | ItemKind::Dash) {
        return false;
    }
    let Ok(url) = Url::parse(&n.url) else {
        return false;
    };
    let Some(rule) = rule_for(settings, &url) else {
        return false;
    };
    let r = &rule.headers;
    let mut added = false;
    let mut fill = |mine: &mut Option<String>, theirs: &Option<String>| {
        if mine.is_none()
            && let Some(t) = theirs.as_deref().map(str::trim).filter(|s| !s.is_empty())
        {
            *mine = Some(t.to_string());
            added = true;
        }
    };
    fill(&mut n.referer, &r.referer);
    fill(&mut n.user_agent, &r.user_agent);
    fill(&mut n.cookies, &r.cookies);
    for (name, value) in &r.headers {
        if !n.headers.iter().any(|(k, _)| k.eq_ignore_ascii_case(name)) {
            n.headers.push((name.clone(), value.clone()));
            added = true;
        }
    }
    added
}

/// One request a try of a download's headers sent, and what came back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeaderAttempt {
    /// The `User-Agent` it went out under.
    pub user_agent: String,
    /// The HTTP status of the answer.
    pub status: u16,
}

/// A file, as its first response told of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TriedFile {
    pub size: Option<u64>,
    pub resumable: bool,
    pub mime: Option<String>,
}

/// A stream and the variants its manifest declares, numbered as the page menu lists them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TriedStream {
    /// `hls` or `dash`.
    pub kind: String,
    pub variants: Vec<prism_engine::VariantInfo>,
}

/// What trying a download's headers came to ([`crate::manager::Core::test_capture_headers`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeaderTest {
    /// Each request the try sent, in order. A download goes out under the last one's name.
    pub attempts: Vec<HeaderAttempt>,
    /// A file, when the address has one.
    pub file: Option<TriedFile>,
    /// A stream, when the address has one.
    pub stream: Option<TriedStream>,
    /// Why it can't be downloaded, when it can't.
    pub error: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(referer: &str, headers: &[(&str, &str)]) -> HeaderSet {
        HeaderSet {
            referer: Some(referer.into()),
            headers: headers
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            ..Default::default()
        }
    }

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn headers_are_tidied_before_they_go_out() {
        let s = HeaderSet {
            referer: Some("  ".into()),
            user_agent: None,
            cookies: Some(" sid=1 ".into()),
            headers: vec![
                ("Referer".into(), " https://example.com/page ".into()),
                ("user-agent".into(), "Test/1".into()),
                ("X-Trace".into(), " 1 ".into()),
                // The engine's own.
                ("Range".into(), "bytes=0-".into()),
                ("Host".into(), "evil".into()),
            ],
        };
        let n = s.normalized().unwrap();
        assert_eq!(n.referer.as_deref(), Some("https://example.com/page"));
        assert_eq!(n.user_agent.as_deref(), Some("Test/1"));
        assert_eq!(n.cookies.as_deref(), Some("sid=1"));
        assert_eq!(n.headers, vec![("X-Trace".to_string(), "1".to_string())]);
        // A field that is set wins over a line of the same name.
        let n = set("https://example.com/a", &[("referer", "https://other/")])
            .normalized()
            .unwrap();
        assert_eq!(n.referer.as_deref(), Some("https://example.com/a"));
        // What can't go on the wire.
        let bad = set("https://example.com/", &[("X-Bad Name", "1")]);
        assert!(bad.normalized().is_err());
        let bad = set("https://example.com/", &[("X-Bad", "a\r\nInjected: 1")]);
        assert!(bad.normalized().is_err());
        let bad = set("https://example.com/", &[("X-Bad", "\u{4f60}\u{597d}")]);
        assert!(bad.normalized().is_err());
    }

    #[test]
    fn writing_replaces_everything_and_settles_the_headers() {
        let mut n = NewItem {
            url: "https://cdn.example.com/a.zip".into(),
            referer: Some("https://old.example.com/".into()),
            cookies: Some("sid=old".into()),
            headers: vec![("X-Old".into(), "1".into())],
            ..Default::default()
        };
        set("https://example.com/page", &[("X-New", "2")])
            .write_to(&mut n)
            .unwrap();
        assert_eq!(n.referer.as_deref(), Some("https://example.com/page"));
        assert_eq!(n.cookies, None, "what isn't given is removed");
        assert_eq!(n.headers, vec![("X-New".to_string(), "2".to_string())]);
        assert!(n.headers_set);
    }

    #[test]
    fn a_rule_covers_its_host_and_the_names_below_it() {
        let rule = "CDN.Example.com.";
        assert!(host_matches(rule, &url("https://cdn.example.com/x")));
        assert!(host_matches(rule, &url("https://img.cdn.example.com/x")));
        assert!(!host_matches(rule, &url("https://example.com/x")));
        assert!(!host_matches(rule, &url("https://notcdn.example.com/x")));
        assert!(!host_matches(
            "example.com",
            &url("https://example.com.evil.net/x")
        ));
        assert!(!host_matches("", &url("https://example.com/x")));
        // An address is only itself.
        assert!(host_matches("10.0.0.1", &url("http://10.0.0.1/x")));
        assert!(!host_matches("0.1", &url("http://10.0.0.1/x")));
        assert!(!host_matches("example.com", &url("file:///tmp/x")));
    }

    #[test]
    fn a_rule_fills_what_the_link_lacks_and_nothing_more() {
        let settings = Settings {
            sites: crate::settings::Sites {
                header_rules: vec![
                    HeaderRule {
                        host: "example.org".into(),
                        headers: set(
                            "https://www.example.org/",
                            &[("Origin", "https://www.example.org")],
                        ),
                    },
                    HeaderRule {
                        host: "other.net".into(),
                        headers: set("https://other.net/", &[]),
                    },
                ],
            },
            ..Default::default()
        };
        // A link pasted by hand: everything comes from the rule.
        let mut n = NewItem {
            url: "https://cdn.example.org/v/playlist.m3u8".into(),
            ..Default::default()
        };
        assert!(apply_rules(&mut n, &settings));
        assert_eq!(n.referer.as_deref(), Some("https://www.example.org/"));
        assert_eq!(n.cookies, None, "the rule has no cookies to give");
        assert_eq!(
            n.headers,
            vec![("Origin".into(), "https://www.example.org".into())]
        );
        // Again: nothing left to add.
        assert!(!apply_rules(&mut n, &settings));
        assert!(!n.headers_set);

        // What the browser sent with the link stays; the rule only fills the gaps.
        let mut n = NewItem {
            url: "https://cdn.example.org/v/file.bin".into(),
            referer: Some("https://cdn.example.org/player".into()),
            headers: vec![
                ("origin".into(), "https://cdn.example.org".into()),
                ("X-Extra".into(), "1".into()),
            ],
            ..Default::default()
        };
        assert!(!apply_rules(&mut n, &settings));
        assert_eq!(n.referer.as_deref(), Some("https://cdn.example.org/player"));
        assert_eq!(n.headers.len(), 2);

        // Settled in the window: the rule keeps its hands off, gaps included.
        let mut n = NewItem {
            url: "https://cdn.example.org/v/file.bin".into(),
            headers_set: true,
            ..Default::default()
        };
        assert!(!apply_rules(&mut n, &settings));
        assert_eq!(n.referer, None);

        // Another site, a video or a torrent: not the rule's business.
        for url in [
            "https://cdn.elsewhere.org/x",
            "https://www.youtube.com/watch?v=1",
            "magnet:?xt=1",
        ] {
            let mut n = NewItem {
                url: url.into(),
                ..Default::default()
            };
            assert!(!apply_rules(&mut n, &settings), "{url}");
        }
        // The closest rule wins.
        let mut settings = settings.clone();
        settings.sites.header_rules.push(HeaderRule {
            host: "example.org".into(),
            headers: set("https://example.org/", &[]),
        });
        assert_eq!(
            rule_for(&settings, &url("https://cdn.example.org/x"))
                .unwrap()
                .host,
            "example.org"
        );
    }

    #[test]
    fn a_rule_survives_the_settings_document() {
        let rule = HeaderRule {
            host: "cdn.example.org".into(),
            headers: set("https://example.org/", &[("Origin", "https://example.org")]),
        };
        let json = serde_json::to_string(&rule).unwrap();
        assert_eq!(
            json,
            r#"{"host":"cdn.example.org","headers":{"referer":"https://example.org/","headers":[["Origin","https://example.org"]]}}"#
        );
        assert_eq!(serde_json::from_str::<HeaderRule>(&json).unwrap(), rule);
        // Settings saved before the rules existed.
        let s: Settings = serde_json::from_str("{}").unwrap();
        assert!(s.sites.header_rules.is_empty());
        let s: Settings =
            serde_json::from_str(&format!(r#"{{"sites":{{"headerRules":[{json}]}}}}"#)).unwrap();
        assert_eq!(s.sites.header_rules, vec![rule]);
    }
}
