//! Handing a stopped download over to another downloader and taking its bytes back.
//!
//! On iOS an app doesn't run in the background, but the system's own downloader does: it is given
//! what is missing as a few large ranges and leaves each in a file of its own. The part file and
//! the resume state stay the engine's: the bytes are checked, written into place and synced
//! before the state says they are there, so a crash at any moment loses at most a file that can
//! be applied again.

use std::fs::File;
use std::io;
use std::ops::Range;
use std::path::Path;

use reqwest::header;
use url::Url;

use crate::engine::EngineInner;
use crate::error::EngineError;
use crate::filename::part_path_for;
use crate::http::download::OVERLAP_CHECK;
use crate::http::{Sources, base_headers, one_request_only, strong_etag};
use crate::request::{AuthScheme, DownloadRequest, HttpMethod, ProxyConfig};
use crate::resume::{ResumeKind, ResumeState, SegmentState};
use crate::storage;

/// The request another downloader sends for (a range of) a download's file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectRequest {
    /// Where the file is, after the redirects.
    pub url: Url,
    /// Every header the engine would send there, without the range.
    pub headers: Vec<(String, String)>,
    /// `If-Range` value: with it a server whose file has changed answers with the whole file
    /// (200) instead of a range (206).
    pub if_range: Option<String>,
}

/// The request for the rest of a stopped download, or `None` when only the engine can fetch it:
/// not a plain GET, not resumable, of unknown size, compressed by the server, through a proxy of
/// its own, with a login other than Basic, or from a link that takes one request only.
pub(crate) fn direct_request(
    engine: &EngineInner,
    req: &DownloadRequest,
    state: &ResumeState,
) -> Option<DirectRequest> {
    let proxy = req
        .proxy
        .clone()
        .unwrap_or_else(|| engine.config().default_proxy.clone());
    let plain = req.method == HttpMethod::Get
        && req.body.is_none()
        && req.window.is_none()
        && state.kind == ResumeKind::Http
        && state.resumable
        && state.total_size.is_some_and(|t| t > 0)
        && state.content_encoding.is_none()
        && matches!(proxy, ProxyConfig::System | ProxyConfig::None)
        && !one_request_only(&req.url);
    if !plain {
        return None;
    }
    let url = state.final_url.clone().unwrap_or_else(|| state.url.clone());
    let own_site = Sources::new(state.url.clone(), None, &req.mirrors).is_own_site(&url);
    let mut headers =
        base_headers(&req.headers, req.cookies.as_deref(), req.referer.as_deref()).ok()?;
    if !own_site {
        // As in the engine: a server a redirect leads to doesn't get the site's credentials.
        headers.remove(header::AUTHORIZATION);
        headers.remove(header::COOKIE);
    } else if let Some(c) = &req.auth {
        // Another downloader can't answer the challenges of Digest and NTLM. Without having seen
        // the server's challenge, Basic (the password as it is) goes only over TLS.
        let basic = match c.scheme {
            AuthScheme::Basic => true,
            AuthScheme::Auto => url.scheme() == "https",
            AuthScheme::Digest | AuthScheme::Ntlm => false,
        };
        if !basic {
            return None;
        }
        let value = crate::http::auth::basic(&c.username, &c.password);
        headers.insert(header::AUTHORIZATION, value.parse().ok()?);
    }
    if !headers.contains_key(header::USER_AGENT) {
        let agent = req
            .user_agent
            .clone()
            .filter(|u| !u.is_empty())
            .unwrap_or_else(|| engine.config().user_agent.clone());
        headers.insert(header::USER_AGENT, agent.parse().ok()?);
    }
    let headers = headers
        .iter()
        .map(|(k, v)| Some((k.as_str().to_string(), v.to_str().ok()?.to_string())))
        .collect::<Option<Vec<_>>>()?;
    Some(DirectRequest {
        url,
        headers,
        if_range: strong_etag(state.etag.as_deref())
            .map(str::to_string)
            .or_else(|| state.last_modified.clone()),
    })
}

impl ResumeState {
    /// What is missing, as at most `max` ranges `[start, end)`: the ones with the least already
    /// downloaded between them become one, and those bytes come again.
    pub fn missing_ranges(&self, max: usize) -> Vec<Range<u64>> {
        let mut segments = self.segments.clone();
        segments.sort_by_key(|s| s.start);
        let mut out: Vec<Range<u64>> = Vec::new();
        for s in segments.iter().filter(|s| s.pos < s.end) {
            match out.last_mut() {
                Some(last) if last.end == s.pos => last.end = s.end,
                _ => out.push(s.pos..s.end),
            }
        }
        while out.len() > max.max(1) {
            let (i, _) = out
                .windows(2)
                .enumerate()
                .min_by_key(|(_, w)| w[1].start - w[0].end)
                .expect("two ranges or more");
            out[i].end = out.remove(i + 1).end;
        }
        out
    }

    /// [`Self::missing_ranges`] to ask another downloader for: each begins with up to 64 KiB that
    /// are on the disk already, so [`Self::apply_file`] has something to compare and notices a
    /// file that changed on the server, whatever the server says about it.
    pub fn ranges_to_ask(&self, max: usize) -> Vec<Range<u64>> {
        let mut out = self.missing_ranges(max);
        let mut before = 0;
        for r in &mut out {
            r.start -= (r.start - before).min(OVERLAP_CHECK);
            before = r.end;
        }
        out
    }

    /// Takes the bytes `[start, start + length of file)` another downloader left in `file`, which
    /// must lie inside the `range` it was given, into the part file. They are on the disk when
    /// this returns, and only then does the state claim them: save it, and only then delete
    /// `file`. Bytes the part file had already are compared: a difference means the file on the
    /// server has changed, and nothing is written.
    pub fn apply_file(
        &mut self,
        range: Range<u64>,
        start: u64,
        file: &Path,
    ) -> Result<(), EngineError> {
        self.verify_against_disk()?;
        let bad = |message: String| Err(EngineError::InvalidResumeState { message });
        let io = |e: io::Error| EngineError::from_io(&e, 0);
        let Some(total) = self.total_size.filter(|_| self.kind != ResumeKind::Media) else {
            return bad("not a download in ranges".into());
        };
        let source = File::open(file).map_err(io)?;
        let len = source.metadata().map_err(io)?.len();
        if start < range.start || start >= range.end || range.end > total {
            return bad(format!("{start} is outside the range"));
        }
        if len == 0 || len > range.end - start {
            return bad(format!(
                "the file has {len} bytes, at most {} fit into the range",
                range.end - start
            ));
        }
        let new = start..start + len;
        if new == (0..total) && self.downloaded() == 0 {
            // The whole download: no need to write it a second time. It keeps its old name too,
            // so it can be applied again if the state isn't saved in the end. A copy where that
            // can't be done (another volume).
            storage::sync(&source, file).map_err(io)?;
            crate::nothing_lost(file).map_err(io)?;
            if link_over(file, &self.part_path).is_ok() {
                storage::sync_dir_of(&self.part_path);
                self.set_done(vec![new], total);
                return Ok(());
            }
        }
        self.copy_in(&source, new, total)
    }

    fn copy_in(&mut self, source: &File, new: Range<u64>, total: u64) -> Result<(), EngineError> {
        let io = |e: io::Error| EngineError::from_io(&e, new.end - new.start);
        let part = storage::open_part_file(&self.part_path).map_err(io)?;
        let mut done: Vec<Range<u64>> = self
            .segments
            .iter()
            .filter(|s| s.pos > s.start)
            .map(|s| s.start..s.pos)
            .collect();
        done.sort_by_key(|r| r.start);
        // First what is there already, so nothing is written from a file that isn't the same.
        let (mut a, mut b) = (vec![0u8; BLOCK], vec![0u8; BLOCK]);
        for have in &done {
            for at in blocks(have.start.max(new.start)..have.end.min(new.end)) {
                let n = (at.end - at.start) as usize;
                storage::read_exact_at(source, &mut a[..n], at.start - new.start).map_err(io)?;
                storage::read_exact_at(&part, &mut b[..n], at.start).map_err(io)?;
                if a[..n] != b[..n] {
                    return Err(EngineError::ValidatorMismatch);
                }
            }
        }
        let mut at = new.start;
        for have in done
            .iter()
            .chain([&(new.end..new.end)])
            .filter(|h| h.end > new.start)
        {
            for w in blocks(at..have.start.min(new.end)) {
                let n = (w.end - w.start) as usize;
                storage::read_exact_at(source, &mut a[..n], w.start - new.start).map_err(io)?;
                storage::write_all_at(&part, &a[..n], w.start).map_err(io)?;
            }
            at = at.max(have.end);
            if at >= new.end {
                break;
            }
        }
        part.sync_data().map_err(io)?;
        crate::nothing_lost(&self.part_path).map_err(io)?;
        done.push(new);
        self.set_done(done, total);
        Ok(())
    }

    /// The segments anew from the ranges that are on the disk.
    fn set_done(&mut self, mut done: Vec<Range<u64>>, total: u64) {
        done.sort_by_key(|r| r.start);
        let mut out: Vec<SegmentState> = Vec::new();
        for r in done {
            match out.last_mut() {
                Some(last) if r.start <= last.pos => last.pos = last.pos.max(r.end),
                last => {
                    if let Some(last) = last {
                        last.end = r.start;
                    } else if r.start > 0 {
                        out.push(SegmentState {
                            start: 0,
                            pos: 0,
                            end: r.start,
                        });
                    }
                    out.push(SegmentState {
                        start: r.start,
                        pos: r.end,
                        end: total,
                    });
                }
            }
        }
        if out.is_empty() {
            out.push(SegmentState {
                start: 0,
                pos: 0,
                end: total,
            });
        }
        out.last_mut().expect("one at least").end = total;
        self.segments = out;
    }
}

/// Makes `to` a second name of `from`, in place of what it was.
fn link_over(from: &Path, to: &Path) -> io::Result<()> {
    let tmp = part_path_for(to, ".link");
    let _ = std::fs::remove_file(&tmp);
    std::fs::hard_link(from, &tmp)?;
    let moved = storage::rename_replace(&tmp, to);
    // Unix leaves it there when `to` is the same file already.
    let _ = std::fs::remove_file(&tmp);
    moved
}

/// How much is read and written at once.
const BLOCK: usize = 1 << 20;

fn blocks(r: Range<u64>) -> impl Iterator<Item = Range<u64>> {
    let mut at = r.start;
    std::iter::from_fn(move || {
        if at >= r.end {
            return None;
        }
        let end = (at + BLOCK as u64).min(r.end);
        let block = at..end;
        at = end;
        Some(block)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::request::Credentials;

    fn seg(start: u64, pos: u64, end: u64) -> SegmentState {
        SegmentState { start, pos, end }
    }

    fn data(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i * 7 + i / 251) as u8).collect()
    }

    /// A part file of `data` with only what `segments` say in it.
    fn part(dir: &Path, data: &[u8], segments: Vec<SegmentState>) -> ResumeState {
        let part_path = dir.join("a.bin.prismpart");
        let mut on_disk = vec![0xEE; data.len()];
        for s in &segments {
            let r = s.start as usize..s.pos as usize;
            on_disk[r.clone()].copy_from_slice(&data[r]);
        }
        std::fs::write(&part_path, on_disk).unwrap();
        ResumeState {
            version: crate::RESUME_STATE_VERSION,
            kind: ResumeKind::Http,
            url: "https://site.example/a.bin".parse().unwrap(),
            final_url: Some("https://cdn.example/a.bin?sig=1".parse().unwrap()),
            part_path,
            final_path: dir.join("a.bin"),
            total_size: Some(data.len() as u64),
            etag: Some("\"v1\"".into()),
            last_modified: Some("Wed, 21 Oct 2015 07:28:00 GMT".into()),
            content_encoding: None,
            resumable: true,
            segments,
            media: None,
        }
    }

    #[test]
    fn few_ranges_with_the_least_downloaded_twice() {
        let dir = tempfile::tempdir().unwrap();
        let s = part(
            dir.path(),
            &data(1000),
            vec![
                seg(0, 100, 200),
                seg(200, 210, 400), // 10 bytes between
                seg(400, 500, 600), // 100
                seg(600, 650, 800), // 50
                seg(800, 800, 900), // none: one range with the one before
                seg(900, 1000, 1000),
            ],
        );
        assert_eq!(
            s.missing_ranges(9),
            [100..200, 210..400, 500..600, 650..900]
        );
        assert_eq!(s.missing_ranges(3), [100..400, 500..600, 650..900]);
        assert_eq!(s.missing_ranges(2), [100..400, 500..900]);
        let whole = 100..900;
        assert_eq!(s.missing_ranges(1), std::slice::from_ref(&whole));
        assert_eq!(s.missing_ranges(0), s.missing_ranges(1));
        // To ask for them, the bytes before each of them too: none is asked for twice.
        assert_eq!(s.ranges_to_ask(9), [0..200, 200..400, 400..600, 600..900]);
        let far = 200_000;
        let s = part(
            dir.path(),
            &data(3 * far),
            vec![
                seg(0, 0, 10),
                seg(10, far as u64, 2 * far as u64),
                seg(2 * far as u64, 3 * far as u64 - 5, 3 * far as u64),
            ],
        );
        let (far, lead) = (far as u64, OVERLAP_CHECK);
        assert_eq!(
            s.ranges_to_ask(4),
            [0..10, far - lead..2 * far, 3 * far - 5 - lead..3 * far]
        );
    }

    #[test]
    fn bytes_go_where_they_belong_and_are_counted_once() {
        let dir = tempfile::tempdir().unwrap();
        let len = 3 * BLOCK + 777;
        let d = data(len);
        let n = len as u64;
        let mut s = part(
            dir.path(),
            &d,
            vec![seg(0, 1000, 500_000), seg(500_000, 700_000, n)],
        );
        let file = dir.path().join("range");
        // The first bytes of the range only (the system was stopped), over the gap.
        std::fs::write(&file, &d[1000..1_500_000]).unwrap();
        s.apply_file(1000..n, 1000, &file).unwrap();
        s.validate().unwrap();
        assert_eq!(s.downloaded(), 1_500_000);
        let rest = 1_500_000..n;
        assert_eq!(s.missing_ranges(4), std::slice::from_ref(&rest));
        // The same file again: nothing changes.
        let before = s.clone();
        s.apply_file(1000..n, 1000, &file).unwrap();
        assert_eq!(s, before);
        // The rest, beginning inside the range.
        std::fs::write(&file, &d[1_400_000..]).unwrap();
        s.apply_file(1000..n, 1_400_000, &file).unwrap();
        assert_eq!(s.segments, [seg(0, n, n)]);
        assert!(std::fs::read(&s.part_path).unwrap() == d);
    }

    #[test]
    fn a_whole_download_is_put_in_place_and_can_be_put_there_again() {
        let dir = tempfile::tempdir().unwrap();
        let d = data(50_000);
        let mut s = part(
            dir.path(),
            &d,
            vec![seg(0, 0, 30_000), seg(30_000, 30_000, 50_000)],
        );
        let file = dir.path().join("range");
        std::fs::write(&file, &d).unwrap();
        // The app dies before the state is saved: it knows nothing, and gives the file again.
        let unsaved = s.clone();
        for mut s in [unsaved, s.clone()] {
            s.apply_file(0..50_000, 0, &file).unwrap();
            assert_eq!(s.segments, [seg(0, 50_000, 50_000)]);
            assert!(std::fs::read(&s.part_path).unwrap() == d);
            assert!(std::fs::read(&file).unwrap() == d);
        }
        std::fs::remove_file(&file).unwrap();
        s.apply_file(0..50_000, 0, &file).unwrap_err();
        assert!(std::fs::read(&s.part_path).unwrap() == d);
        // Its part and nothing else.
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_wrong_file_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let d = data(10_000);
        let segments = vec![seg(0, 2000, 5000), seg(5000, 6000, 10_000)];
        let mut s = part(dir.path(), &d, segments.clone());
        let on_disk = std::fs::read(&s.part_path).unwrap();
        let file = dir.path().join("range");
        let mut check = |content: &[u8], range: Range<u64>, start: u64| {
            std::fs::write(&file, content).unwrap();
            let e = s.apply_file(range, start, &file).unwrap_err();
            assert_eq!(s.segments, segments);
            assert!(std::fs::read(&s.part_path).unwrap() == on_disk);
            e
        };
        // Nothing, the whole file instead of the range, a place outside it.
        for (content, start) in [
            (&d[..0], 2000),
            (&d[..], 2000),
            (&d[..10], 1999),
            (&d[..10], 5000),
        ] {
            assert!(matches!(
                check(content, 2000..5000, start),
                EngineError::InvalidResumeState { .. }
            ));
        }
        // Another version of the file, told by the bytes the part file had.
        let mut other = d[2000..8000].to_vec();
        other[3500] ^= 1;
        assert_eq!(
            check(&other, 2000..10_000, 2000),
            EngineError::ValidatorMismatch
        );
        // The part file is gone.
        std::fs::write(&file, &d[2000..3000]).unwrap();
        std::fs::remove_file(&s.part_path).unwrap();
        assert!(s.apply_file(2000..5000, 2000, &file).is_err());
    }

    #[test]
    fn only_plain_downloads_are_handed_over() {
        let dir = tempfile::tempdir().unwrap();
        let engine = crate::Engine::default();
        let state = part(dir.path(), &data(100), vec![seg(0, 10, 100)]);
        let mut req = DownloadRequest::new(state.url.clone(), dir.path());
        req.cookies = Some("a=b".into());
        req.referer = Some("https://site.example/".into());
        req.user_agent = Some("UA/1".into());
        let direct = |req: &DownloadRequest, s: &ResumeState| engine.direct_request(req, s);
        let has = |d: &DirectRequest, k: &str| {
            d.headers
                .iter()
                .find(|(n, _)| n == k)
                .map(|(_, v)| v.clone())
        };

        // The other server doesn't get the site's cookies; the site does.
        let d = direct(&req, &state).unwrap();
        assert_eq!(d.url.host_str(), Some("cdn.example"));
        assert_eq!(has(&d, "cookie"), None);
        assert_eq!(has(&d, "referer").as_deref(), Some("https://site.example/"));
        assert_eq!(has(&d, "user-agent").as_deref(), Some("UA/1"));
        assert_eq!(has(&d, "accept-encoding").as_deref(), Some("identity"));
        assert_eq!(d.if_range.as_deref(), Some("\"v1\""));
        let mut own = state.clone();
        own.final_url = None;
        own.etag = Some("W/\"weak\"".into());
        let d = direct(&req, &own).unwrap();
        assert_eq!(has(&d, "cookie").as_deref(), Some("a=b"));
        assert_eq!(d.if_range, own.last_modified);

        let auth = |scheme| {
            let mut r = req.clone();
            r.auth = Some(Credentials {
                username: "u".into(),
                password: "p".into(),
                scheme,
            });
            direct(&r, &own)
        };
        assert_eq!(
            has(&auth(AuthScheme::Auto).unwrap(), "authorization").as_deref(),
            Some("Basic dTpw")
        );
        assert!(auth(AuthScheme::Digest).is_none());
        assert!(auth(AuthScheme::Ntlm).is_none());

        for change in [
            |s: &mut ResumeState| s.resumable = false,
            |s: &mut ResumeState| s.total_size = None,
            |s: &mut ResumeState| s.content_encoding = Some("gzip".into()),
            |s: &mut ResumeState| s.kind = ResumeKind::Ftp,
        ] {
            let mut s = state.clone();
            change(&mut s);
            assert!(direct(&req, &s).is_none());
        }
        for change in [
            |r: &mut DownloadRequest| r.method = HttpMethod::Post,
            |r: &mut DownloadRequest| r.window = Some((0, 10)),
        ] {
            let mut r = req.clone();
            change(&mut r);
            assert!(direct(&r, &state).is_none());
        }
    }
}
