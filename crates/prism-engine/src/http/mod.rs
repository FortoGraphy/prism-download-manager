//! HTTP(S) downloads.

pub(crate) mod auth;
pub(crate) mod client;
pub(crate) mod download;
pub(crate) mod fetcher;
pub(crate) mod remote;

use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use url::Url;

use crate::error::EngineError;
use crate::request::HttpMethod;
use crate::segmented::table::WorkerId;
use auth::AuthState;
use client::{ClientSpec, build_client};

/// How long a failing mirror is not used.
const MIRROR_BENCH: Duration = Duration::from_secs(60);

/// Which source a URL came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SourceRef {
    Primary,
    Mirror(usize),
}

#[derive(Debug)]
struct Mirror {
    url: Url,
    final_url: Option<Url>,
    validated: bool,
    benched_until: Option<Instant>,
}

#[derive(Debug)]
struct SourcesInner {
    original: Url,
    final_url: Option<Url>,
    mirrors: Vec<Mirror>,
}

/// Primary URL (+ its redirect target) and validated mirrors; workers are distributed over
/// them round-robin.
#[derive(Debug)]
pub(crate) struct Sources {
    inner: Mutex<SourcesInner>,
}

impl Sources {
    pub(crate) fn new(original: Url, final_url: Option<Url>, mirrors: &[Url]) -> Self {
        Self {
            inner: Mutex::new(SourcesInner {
                original,
                final_url,
                mirrors: mirrors
                    .iter()
                    .map(|u| Mirror {
                        url: u.clone(),
                        final_url: None,
                        validated: false,
                        benched_until: None,
                    })
                    .collect(),
            }),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, SourcesInner> {
        self.inner.lock().expect("sources lock")
    }

    /// Picks the source for a worker: `(source, url, url_is_redirect_target)`.
    pub(crate) fn pick(&self, worker: WorkerId) -> (SourceRef, Url, bool) {
        let g = self.lock();
        let now = Instant::now();
        let usable: Vec<usize> = g
            .mirrors
            .iter()
            .enumerate()
            .filter(|(_, m)| m.validated && m.benched_until.is_none_or(|t| now >= t))
            .map(|(i, _)| i)
            .collect();
        let slot = worker as usize % (usable.len() + 1);
        if slot == 0 {
            match &g.final_url {
                Some(f) => (SourceRef::Primary, f.clone(), true),
                None => (SourceRef::Primary, g.original.clone(), false),
            }
        } else {
            let i = usable[slot - 1];
            let m = &g.mirrors[i];
            match &m.final_url {
                Some(f) => (SourceRef::Mirror(i), f.clone(), true),
                None => (SourceRef::Mirror(i), m.url.clone(), false),
            }
        }
    }

    pub(crate) fn original(&self) -> Url {
        self.lock().original.clone()
    }

    pub(crate) fn final_url(&self) -> Option<Url> {
        self.lock().final_url.clone()
    }

    /// Records the redirect target of a source (only when it differs from the source URL).
    pub(crate) fn on_redirected(&self, src: SourceRef, final_url: &Url) {
        let mut g = self.lock();
        match src {
            SourceRef::Primary => {
                if *final_url != g.original {
                    g.final_url = Some(final_url.clone());
                }
            }
            SourceRef::Mirror(i) => {
                if let Some(m) = g.mirrors.get_mut(i)
                    && *final_url != m.url
                {
                    m.final_url = Some(final_url.clone());
                }
            }
        }
    }

    /// Forgets an expired redirect target so the next request goes to the original URL.
    pub(crate) fn drop_final(&self, src: SourceRef) {
        let mut g = self.lock();
        match src {
            SourceRef::Primary => g.final_url = None,
            SourceRef::Mirror(i) => {
                if let Some(m) = g.mirrors.get_mut(i) {
                    m.final_url = None;
                }
            }
        }
    }

    /// Takes a failing mirror out of rotation for a while.
    pub(crate) fn bench(&self, src: SourceRef) {
        if let SourceRef::Mirror(i) = src
            && let Some(m) = self.lock().mirrors.get_mut(i)
        {
            m.benched_until = Some(Instant::now() + MIRROR_BENCH);
        }
    }

    /// Marks a mirror as validated (same size as the primary).
    pub(crate) fn validate_mirror(&self, i: usize, final_url: Option<Url>) {
        if let Some(m) = self.lock().mirrors.get_mut(i) {
            m.validated = true;
            m.final_url = final_url.filter(|f| *f != m.url);
        }
    }

    pub(crate) fn mirror_urls(&self) -> Vec<Url> {
        self.lock().mirrors.iter().map(|m| m.url.clone()).collect()
    }

    /// Whether `url` is on the site of the download's own link or of one of its mirrors (not
    /// on a server one of them redirected to).
    pub(crate) fn is_own_site(&self, url: &Url) -> bool {
        let g = self.lock();
        let origin = url.origin();
        g.original.origin() == origin || g.mirrors.iter().any(|m| m.url.origin() == origin)
    }

    /// Replaces the primary URL (change_url).
    pub(crate) fn replace_primary(&self, url: Url, final_url: Option<Url>) {
        let mut g = self.lock();
        g.final_url = final_url.filter(|f| *f != url);
        g.original = url;
    }
}

/// Validators every ranged response must match.
#[derive(Debug, Clone, Default)]
pub(crate) struct Validators {
    pub total: Option<u64>,
    pub etag: Option<String>,
    /// Byte ranges work (multi-connection mode).
    pub ranged: bool,
    /// The storage service's hash of the whole file ([`whole_file_md5`]).
    pub content_md5: Option<String>,
}

/// Per-download HTTP context shared by its fetchers.
pub(crate) struct HttpCtx {
    pub spec: ClientSpec,
    pub method: HttpMethod,
    pub body: Option<String>,
    pub headers: HeaderMap,
    pub auth: AuthState,
    pub sources: Sources,
    pub validators: Mutex<Validators>,
    /// A successful response was received (403/410 afterwards mean an expired link).
    pub probed: AtomicBool,
    /// See [`crate::DownloadRequest::expect_file`].
    pub expect_file: bool,
    pub source_generation: Arc<AtomicU64>,
    /// See [`crate::DownloadRequest::window`].
    pub window: Option<(u64, u64)>,
    /// Range requests answered with the whole file (`200`) in a row, by any connection (#336).
    pub ignored_ranges: AtomicU32,
    /// Set for a new download that may start over in one piece: then a server that keeps
    /// ignoring ranges ends it with `RangeNotSupported` instead of being retried forever.
    pub may_restart_in_one_piece: AtomicBool,
    /// Requests go out under Prism's own name instead of a browser's: the server hung up on that
    /// one (see `HttpFetcher::send_raw`).
    pub own_name: AtomicBool,
    /// The server needs longer to begin its answer than others: wait twice as long for it.
    pub slow_to_answer: AtomicBool,
    pub encoding: PlainEncoding,
}

/// How requests ask for the file as it is, not compressed (`Accept-Encoding`). Some servers (LG's
/// pictures, #575) refuse a plain `identity` as something no browser says, but take what Chrome
/// asks for videos with. It's tried once, when the server's first answers are a refusal.
#[derive(Default)]
pub(crate) struct PlainEncoding(AtomicU8);

impl PlainEncoding {
    const UNKNOWN: u8 = 0;
    const PLAIN: u8 = 1;
    const AS_CHROME: u8 = 2;

    pub fn header(&self) -> HeaderValue {
        HeaderValue::from_static(if self.0.load(Ordering::Relaxed) == Self::AS_CHROME {
            "identity;q=1, *;q=0"
        } else {
            "identity"
        })
    }

    /// The server answered: what was asked with is right.
    pub fn accepted(&self) {
        let _ = self.settle(Self::PLAIN);
    }

    /// The server refused. `true` the first time, if it hasn't answered anything yet: ask again.
    pub fn try_as_chrome(&self) -> bool {
        self.settle(Self::AS_CHROME)
    }

    fn settle(&self, to: u8) -> bool {
        self.0
            .compare_exchange(Self::UNKNOWN, to, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
    }
}

/// Range requests answered with the whole file in a row before a new download starts over
/// in one piece (#336). One or two are a passing hiccup some CDNs have.
pub(crate) const IGNORED_RANGES_LIMIT: u32 = 8;

impl HttpCtx {
    /// A client for one worker.
    pub(crate) fn client(&self) -> Result<reqwest::Client, EngineError> {
        if !self.slow_to_answer.load(Ordering::Acquire) {
            return build_client(&self.spec);
        }
        let mut spec = self.spec.clone();
        spec.read_timeout *= 2;
        build_client(&spec)
    }

    pub(crate) fn validators(&self) -> Validators {
        self.validators.lock().expect("validators lock").clone()
    }

    pub(crate) fn set_validators(&self, v: Validators) {
        *self.validators.lock().expect("validators lock") = v;
    }

    pub(crate) fn mark_probed(&self) {
        self.probed.store(true, Ordering::Release);
    }

    pub(crate) fn was_probed(&self) -> bool {
        self.probed.load(Ordering::Acquire)
    }
}

/// Builds the static request headers (custom headers, cookies, referer, identity encoding).
pub(crate) fn base_headers(
    custom: &[(String, String)],
    cookies: Option<&str>,
    referer: Option<&str>,
) -> Result<HeaderMap, EngineError> {
    let mut h = HeaderMap::new();
    let invalid = |m: String| EngineError::InvalidUrl {
        message: format!("header {m}"),
    };
    for (k, v) in custom {
        let name = HeaderName::from_bytes(k.trim().as_bytes()).map_err(|_| invalid(k.clone()))?;
        // Hop-by-hop / engine-managed headers are ignored.
        if matches!(
            name.as_str(),
            "range"
                | "if-range"
                | "accept-encoding"
                | "host"
                | "content-length"
                | "connection"
                | "transfer-encoding"
        ) {
            continue;
        }
        h.append(
            name,
            HeaderValue::from_str(v.trim()).map_err(|_| invalid(k.clone()))?,
        );
    }
    if let Some(c) = cookies.filter(|c| !c.is_empty()) {
        h.insert(
            reqwest::header::COOKIE,
            HeaderValue::from_str(c).map_err(|_| invalid("Cookie".into()))?,
        );
    }
    if let Some(r) = referer.filter(|r| !r.is_empty()) {
        h.insert(
            reqwest::header::REFERER,
            HeaderValue::from_str(r).map_err(|_| invalid("Referer".into()))?,
        );
    }
    // Ranges apply to the encoded representation; never let a proxy/server compress.
    h.insert(
        reqwest::header::ACCEPT_ENCODING,
        HeaderValue::from_static("identity"),
    );
    if !h.contains_key(reqwest::header::ACCEPT) {
        h.insert(reqwest::header::ACCEPT, HeaderValue::from_static("*/*"));
    }
    Ok(h)
}

/// `Content-Range: bytes a-b/total` → `(a, b, total)`; total `None` for `*`.
pub(crate) fn parse_content_range(v: &str) -> Option<(u64, u64, Option<u64>)> {
    let rest = v.trim().strip_prefix("bytes")?.trim_start();
    let (range, total) = rest.split_once('/')?;
    let (a, b) = range.trim().split_once('-')?;
    let (a, b): (u64, u64) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
    if b < a {
        return None;
    }
    let total = match total.trim() {
        "*" => None,
        t => Some(t.parse().ok()?),
    };
    // The last byte lies inside the file, and `b + 1` (the end) must not overflow.
    if b == u64::MAX || total.is_some_and(|t| b >= t) {
        return None;
    }
    Some((a, b, total))
}

/// `Content-Range: bytes */total` of a 416 response.
pub(crate) fn parse_unsatisfied_range(v: &str) -> Option<u64> {
    v.trim()
        .strip_prefix("bytes")?
        .trim_start()
        .strip_prefix("*/")?
        .trim()
        .parse()
        .ok()
}

/// Links to download the way a browser does, with one connection and one request: the ones that
/// expire in minutes, and Bandcamp's. Bandcamp sends parts for a few seconds, then answers the
/// other connections with a web page and the link is dead (#336, #424).
pub fn one_request_only(url: &Url) -> bool {
    let bandcamp = url.host_str().is_some_and(|h| {
        let h = h.trim_end_matches('.').to_ascii_lowercase();
        h == "bcbits.com" || h.ends_with(".bcbits.com")
    });
    bandcamp || expires_soon(url)
}

/// A pre-signed link that stops working within minutes: S3, Cloudflare R2 and Google Cloud
/// Storage links with `X-Amz-Expires` / `X-Goog-Expires` seconds counted from `X-Amz-Date` /
/// `X-Goog-Date` (itch.io's downloads expire a minute after the click, #199). A request made
/// after that is refused, so such a link is downloaded like a browser does: in one request.
pub(crate) fn expires_soon(url: &Url) -> bool {
    const SOON: i64 = 15 * 60;
    let mut expires = None;
    let mut signed = None;
    for (k, v) in url.query_pairs() {
        match k.to_ascii_lowercase().as_str() {
            "x-amz-expires" | "x-goog-expires" => expires = v.trim().parse::<i64>().ok(),
            "x-amz-date" | "x-goog-date" => signed = parse_sigv4_date(&v),
            _ => {}
        }
    }
    let Some(expires) = expires else {
        return false;
    };
    match signed {
        Some(at) => {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as i64);
            at.saturating_add(expires).saturating_sub(now) <= SOON
        }
        None => expires <= SOON,
    }
}

/// `20261129T161411Z` (the signature's time) as seconds since 1970.
fn parse_sigv4_date(v: &str) -> Option<i64> {
    let v = v.trim();
    if v.len() != 16 || v.as_bytes()[8] != b'T' || !v.ends_with('Z') {
        return None;
    }
    let n = |r: std::ops::Range<usize>| v.get(r)?.parse::<i64>().ok();
    let (y, m, d) = (n(0..4)?, n(4..6)?, n(6..8)?);
    let (hh, mm, ss) = (n(9..11)?, n(11..13)?, n(13..15)?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || hh > 23 || mm > 59 || ss > 60 {
        return None;
    }
    // Days from 1970-01-01 to the date (Howard Hinnant's days_from_civil).
    let (y, m) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * m + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + hh * 3600 + mm * 60 + ss)
}

/// A strong (non-weak) ETag usable for `If-Range`.
pub(crate) fn strong_etag(etag: Option<&str>) -> Option<&str> {
    etag.filter(|e| !e.starts_with("W/") && e.starts_with('"'))
}

/// The hash of the whole file that a storage service sends with every part of it: Azure's
/// `x-ms-blob-content-md5`, Google Cloud's `x-goog-hash: md5=…`. Two answers carrying the same
/// one are the same file whatever their ETags: Microsoft's CDN serves the .NET installers from two
/// uploads with different ETags, and every download of them failed as changed (#201).
pub(crate) fn whole_file_md5(h: &HeaderMap) -> Option<String> {
    let azure = h
        .get("x-ms-blob-content-md5")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|v| !v.is_empty());
    if let Some(v) = azure {
        return Some(v.to_string());
    }
    h.get_all("x-goog-hash")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .find_map(|p| p.trim().strip_prefix("md5=").filter(|m| !m.is_empty()))
        .map(str::to_string)
}

/// `Retry-After` in seconds (HTTP-date values are ignored), at most an hour: the number is the
/// server's, and a clock can't be set that many seconds ahead.
pub(crate) fn retry_after(h: &HeaderMap) -> Option<Duration> {
    const LONGEST: u64 = 3600;
    h.get(reqwest::header::RETRY_AFTER)?
        .to_str()
        .ok()?
        .trim()
        .parse::<u64>()
        .ok()
        .map(|s| Duration::from_secs(s.min(LONGEST)))
}

pub(crate) fn header_string(h: &HeaderMap, name: reqwest::header::HeaderName) -> Option<String> {
    h.get(name)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// A header that may carry text beyond ASCII (a Content-Disposition with a raw UTF-8 file name):
/// read as UTF-8, else as Latin-1. [`header_string`] drops such a header altogether (#91).
pub(crate) fn header_text(h: &HeaderMap, name: reqwest::header::HeaderName) -> Option<String> {
    let bytes = h.get(name)?.as_bytes();
    let text = match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => bytes.iter().map(|&b| char::from(b)).collect(),
    };
    Some(text.trim().to_string()).filter(|s| !s.is_empty())
}

#[cfg(test)]
mod tests {
    #[test]
    fn links_for_one_request() {
        let one = |u: &str| super::one_request_only(&url::Url::parse(u).unwrap());
        assert!(one(
            "https://p4.bcbits.com/download/album/13/mp3-320/7?id=1&sig=ab&token=2"
        ));
        assert!(one("https://BCBITS.com/a.zip"));
        assert!(!one("https://notbcbits.com/a.zip"));
        assert!(!one("https://bcbits.com.example.com/a.zip"));
        assert!(one("https://example.com/a.zip?X-Amz-Expires=60"));
        assert!(!one("https://example.com/a.zip"));
    }

    #[test]
    fn short_lived_signed_links() {
        use super::{expires_soon, parse_sigv4_date};
        let u = |q: &str| {
            url::Url::parse(&format!(
                "https://bucket.r2.cloudflarestorage.com/f.zip?{q}"
            ))
            .unwrap()
        };
        assert_eq!(parse_sigv4_date("19700101T000000Z"), Some(0));
        assert_eq!(parse_sigv4_date("20261129T161411Z"), Some(1_795_968_851));
        assert_eq!(parse_sigv4_date("2026-11-29"), None);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        // Today's date written the way the signature writes it.
        let stamp = |secs: i64| {
            let days = secs.div_euclid(86_400);
            let (z, rem) = (days + 719_468, secs.rem_euclid(86_400));
            let era = z.div_euclid(146_097);
            let doe = z - era * 146_097;
            let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
            let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
            let mp = (5 * doy + 2) / 153;
            let d = doy - (153 * mp + 2) / 5 + 1;
            let m = if mp < 10 { mp + 3 } else { mp - 9 };
            let y = yoe + era * 400 + i64::from(m <= 2);
            format!(
                "{y:04}{m:02}{d:02}T{:02}{:02}{:02}Z",
                rem / 3600,
                rem % 3600 / 60,
                rem % 60
            )
        };
        assert_eq!(parse_sigv4_date(&stamp(now)), Some(now));
        // itch.io: a minute from the click.
        assert!(expires_soon(&u(&format!(
            "X-Amz-Date={}&X-Amz-Expires=60&X-Amz-Signature=ab",
            stamp(now)
        ))));
        // A week-long link signed today has time; one signed a week ago has run out.
        assert!(!expires_soon(&u(&format!(
            "X-Amz-Date={}&X-Amz-Expires=604800",
            stamp(now)
        ))));
        assert!(expires_soon(&u(&format!(
            "X-Amz-Date={}&X-Amz-Expires=604800",
            stamp(now - 604_000)
        ))));
        assert!(expires_soon(&u("X-Goog-Expires=300&X-Goog-Signature=ab")));
        assert!(!expires_soon(&u("X-Amz-Expires=3600")));
        // Nonsense, but a link can say it.
        for (n, soon) in [(i64::MAX, false), (i64::MIN, true)] {
            let link = format!("X-Amz-Date=20260101T000000Z&X-Amz-Expires={n}");
            assert_eq!(expires_soon(&u(&link)), soon);
        }
        assert!(!expires_soon(&u("token=abc&expires=60")));
        assert!(!expires_soon(
            &url::Url::parse("https://example.com/a.zip").unwrap()
        ));
    }

    use super::*;

    #[test]
    fn a_raw_utf8_file_name_in_a_header_is_kept() {
        use reqwest::header::{CONTENT_DISPOSITION, HeaderValue};
        let mut h = HeaderMap::new();
        let cd = "attachment; filename=\"อัพเดท.zip\"";
        h.insert(
            CONTENT_DISPOSITION,
            HeaderValue::from_bytes(cd.as_bytes()).unwrap(),
        );
        assert_eq!(header_string(&h, CONTENT_DISPOSITION), None);
        assert_eq!(header_text(&h, CONTENT_DISPOSITION).as_deref(), Some(cd));
        let latin1 = HeaderValue::from_bytes(b"attachment; filename=\"caf\xe9.txt\"").unwrap();
        h.insert(CONTENT_DISPOSITION, latin1);
        assert_eq!(
            header_text(&h, CONTENT_DISPOSITION).as_deref(),
            Some("attachment; filename=\"café.txt\"")
        );
    }

    #[test]
    fn content_range_parsing() {
        assert_eq!(
            parse_content_range("bytes 0-99/1000"),
            Some((0, 99, Some(1000)))
        );
        assert_eq!(parse_content_range("bytes 5-5/*"), Some((5, 5, None)));
        assert_eq!(parse_content_range("bytes 9-5/10"), None);
        assert_eq!(parse_content_range("items 0-1/2"), None);
        assert_eq!(parse_content_range("bytes 0-10/10"), None);
        assert_eq!(parse_content_range("bytes 0-0/0"), None);
        assert_eq!(parse_content_range("bytes 0-18446744073709551615/*"), None);
        assert_eq!(parse_content_range("bytes 0-9/10"), Some((0, 9, Some(10))));
        assert_eq!(parse_unsatisfied_range("bytes */0"), Some(0));
        assert_eq!(parse_unsatisfied_range("bytes */77"), Some(77));
        assert_eq!(strong_etag(Some("\"a\"")), Some("\"a\""));
        assert_eq!(strong_etag(Some("W/\"a\"")), None);
    }

    #[test]
    fn headers_and_sources() {
        let h = base_headers(
            &[
                ("X-Test".into(), "1".into()),
                ("Range".into(), "bytes=1-".into()),
            ],
            Some("a=b"),
            Some("http://ref/"),
        )
        .unwrap();
        assert_eq!(h["x-test"], "1");
        assert!(!h.contains_key("range"));
        assert_eq!(h["cookie"], "a=b");
        assert_eq!(h["accept-encoding"], "identity");
        assert!(base_headers(&[("bad header".into(), "x".into())], None, None).is_err());

        let p = Url::parse("http://p/a").unwrap();
        let m = Url::parse("http://m/a").unwrap();
        let s = Sources::new(p.clone(), None, std::slice::from_ref(&m));
        // Unvalidated mirrors are not used.
        assert_eq!(s.pick(1).0, SourceRef::Primary);
        s.validate_mirror(0, None);
        assert_eq!(s.pick(0).0, SourceRef::Primary);
        assert_eq!(s.pick(1), (SourceRef::Mirror(0), m.clone(), false));
        s.bench(SourceRef::Mirror(0));
        assert_eq!(s.pick(1).0, SourceRef::Primary);
        let f = Url::parse("http://cdn/a?sig=1").unwrap();
        s.on_redirected(SourceRef::Primary, &f);
        assert_eq!(s.pick(0), (SourceRef::Primary, f, true));
        s.drop_final(SourceRef::Primary);
        assert_eq!(s.pick(0), (SourceRef::Primary, p, false));
    }
}
