//! Separate picture and sound as one HLS stream, for the iPhone's player.
//!
//! AVPlayer can't put two addresses together, but it plays an HLS playlist whose segments are
//! byte ranges of them. Those files carry an index (`sidx`) that says where each piece starts;
//! here it becomes a playlist. The app hands the texts to the player itself (a resource loader
//! for `prism-hls:` addresses), so no server runs in the phone.

use crate::play::{PlayQuality, PlayStream, Playback};
use crate::types::*;
use crate::{Prism, fail};
use std::collections::HashMap;
use std::fmt::Write;
use std::sync::Arc;
use std::time::Duration;

const INDEX_LIMIT: Duration = Duration::from_secs(15);
/// The index of a three-hour video is about 30 KB.
const HEAD: u64 = 128 << 10;
const MAX_HEAD: u64 = 4 << 20;

#[derive(Debug, PartialEq)]
struct Piece {
    start: u64,
    len: u64,
    secs: f64,
}

#[derive(Debug, PartialEq)]
struct Index {
    /// Length of the header every player needs first.
    init: u64,
    pieces: Vec<Piece>,
}

enum Read {
    Index(Index),
    /// The file's first bytes up to here are needed.
    More(u64),
    /// Not a file with an index.
    None,
}

/// Loads the start of a file (`load` gets the number of bytes) until the index is in it. The
/// header before it may be longer than the first try, and the index itself than the second.
async fn find_index<F>(load: impl Fn(u64) -> F) -> anyhow::Result<Option<Index>>
where
    F: Future<Output = anyhow::Result<Vec<u8>>>,
{
    let mut len = HEAD;
    for _ in 0..3 {
        let data = load(len).await?;
        match index(&data) {
            Read::Index(i) => return Ok(Some(i)),
            Read::More(n) if n <= MAX_HEAD && n > data.len() as u64 => len = n + 1024,
            _ => break,
        }
    }
    Ok(None)
}

fn be(b: &[u8], at: usize, len: usize) -> Option<u64> {
    let mut n = 0u64;
    for x in b.get(at..at.checked_add(len)?)? {
        n = n << 8 | u64::from(*x);
    }
    Some(n)
}

/// Reads the boxes at the start of an MP4 file.
fn index(head: &[u8]) -> Read {
    let mut at = 0u64;
    let mut init = None;
    // A handful of boxes come before the index.
    for _ in 0..32 {
        let i = at as usize;
        let (Some(size), Some(kind)) = (be(head, i, 4), head.get(i + 4..i + 8)) else {
            return Read::More(at + 16);
        };
        let (size, header) = match size {
            0 => return Read::None,
            1 => match be(head, i + 8, 8) {
                Some(s) => (s, 16),
                None => return Read::More(at + 16),
            },
            s => (s, 8),
        };
        // The index is near the start; a length beyond that is another file's, or a lie.
        let end = at
            .checked_add(size)
            .filter(|e| size >= header && *e <= MAX_HEAD);
        let Some(end) = end else {
            return Read::None;
        };
        match kind {
            b"moov" => init = Some(end),
            b"sidx" => {
                if end > head.len() as u64 {
                    return Read::More(end);
                }
                let body = &head[(at + header) as usize..end as usize];
                return match (init, pieces(body, end)) {
                    (Some(init), Some(pieces)) if !pieces.is_empty() => {
                        Read::Index(Index { init, pieces })
                    }
                    _ => Read::None,
                };
            }
            b"mdat" | b"moof" => return Read::None,
            _ => {}
        }
        at = end;
    }
    Read::None
}

fn pieces(sidx: &[u8], after: u64) -> Option<Vec<Piece>> {
    let version = *sidx.first()?;
    let scale = be(sidx, 8, 4).filter(|s| *s > 0)?;
    let (first, at) = if version == 0 {
        (be(sidx, 16, 4)?, 20)
    } else {
        (be(sidx, 20, 8)?, 28)
    };
    let count = be(sidx, at + 2, 2)?;
    let mut start = after.checked_add(first)?;
    let mut out = Vec::with_capacity(count as usize);
    for i in 0..count as usize {
        let r = at + 4 + i * 12;
        let word = be(sidx, r, 4)?;
        // A reference to another index: not in the files this is for.
        if word >> 31 == 1 {
            return None;
        }
        let len = word & 0x7fff_ffff;
        out.push(Piece {
            start,
            len,
            secs: be(sidx, r + 4, 4)? as f64 / scale as f64,
        });
        start = start.checked_add(len)?;
    }
    Some(out)
}

fn playlist(url: &str, index: &Index) -> String {
    let longest = index.pieces.iter().map(|p| p.secs).fold(1.0, f64::max);
    let mut s = String::with_capacity(index.pieces.len() * (url.len() + 60));
    let _ = write!(
        s,
        "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:{}\n#EXT-X-PLAYLIST-TYPE:VOD\n#EXT-X-MAP:URI=\"{url}\",BYTERANGE=\"{}@0\"\n",
        longest.ceil() as u64,
        index.init,
    );
    for p in &index.pieces {
        let _ = write!(
            s,
            "#EXTINF:{:.5},\n#EXT-X-BYTERANGE:{}@{}\n{url}\n",
            p.secs, p.len, p.start
        );
    }
    s.push_str("#EXT-X-ENDLIST\n");
    s
}

/// Quotes and line breaks would end the attribute.
fn safe(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() && *c != '"')
        .collect()
}

fn in_mp4(s: &PlayStream) -> bool {
    s.mime.ends_with("/mp4")
}

/// The master playlist of a video: every quality, or only the one with this place in
/// [`Playback::qualities`]. Its addresses are `prism-hls://video/<n>.m3u8` and
/// `prism-hls://audio/<n>.m3u8`; ask [`Prism::hls_media`] for their texts. Nothing when the
/// streams can't be put together this way.
#[uniffi::export]
pub fn hls_master(playback: Playback, only: Option<u32>) -> Option<String> {
    let sounds: Vec<_> = playback
        .sounds
        .iter()
        .enumerate()
        .filter(|(_, s)| in_mp4(&s.audio))
        .collect();
    let first = sounds.first()?.1;
    let mut s = String::from("#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-INDEPENDENT-SEGMENTS\n");
    for (n, sound) in &sounds {
        let language = safe(sound.language.as_deref().unwrap_or("und"));
        let _ = writeln!(
            s,
            "#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"sound\",NAME=\"{language}\",LANGUAGE=\"{language}\",DEFAULT={},AUTOSELECT=YES,URI=\"prism-hls://audio/{n}.m3u8\"",
            if *n == sounds[0].0 { "YES" } else { "NO" },
        );
    }
    let mut any = false;
    let mut list: Vec<(usize, &PlayQuality)> = playback
        .qualities
        .iter()
        .enumerate()
        .filter(|(n, q)| in_mp4(&q.video) && !q.with_sound && only.is_none_or(|o| o as usize == *n))
        .collect();
    // The player starts with the first one: the one the settings ask for.
    list.sort_by_key(|(n, _)| (*n as i64 - i64::from(playback.preferred)).unsigned_abs());
    for (n, q) in list {
        any = true;
        let rate = q
            .video
            .bitrate
            .unwrap_or(q.lines.saturating_mul(2500))
            .saturating_add(first.audio.bitrate.unwrap_or(130_000));
        // The average; its peaks are higher.
        let _ = write!(
            s,
            "#EXT-X-STREAM-INF:BANDWIDTH={},AVERAGE-BANDWIDTH={rate},CODECS=\"{},{}\",AUDIO=\"sound\"",
            rate.saturating_add(rate / 3),
            safe(&q.video.codec),
            safe(&first.audio.codec),
        );
        if let (Some(w), Some(h)) = (q.width, q.height) {
            let _ = write!(s, ",RESOLUTION={w}x{h}");
        }
        if let Some(f) = q.fps {
            let _ = write!(s, ",FRAME-RATE={f}.000");
        }
        let _ = write!(s, "\nprism-hls://video/{n}.m3u8\n");
    }
    any.then_some(s)
}

#[uniffi::export]
impl Prism {
    /// The playlist of one stream of a video, for [`hls_master`].
    pub async fn hls_media(
        self: Arc<Self>,
        stream: PlayStream,
        headers: HashMap<String, String>,
    ) -> Result<String, PrismError> {
        let me = self.clone();
        self.run(async move {
            let head = |len: u64| {
                let (me, stream, headers) = (&me, &stream, &headers);
                async move {
                    let mut b = reqwest::Client::builder().timeout(INDEX_LIMIT);
                    // The same one as in [`Playback::proxy`].
                    if let Some(p) = me.core.proxy_url_for(crate::tube::HOME) {
                        b = b.proxy(reqwest::Proxy::all(p)?);
                    }
                    let mut r = b.build()?.get(&stream.url);
                    for (k, v) in headers {
                        r = r.header(k, v);
                    }
                    let mut r = r
                        .header("range", format!("bytes=0-{}", len - 1))
                        .send()
                        .await?
                        .error_for_status()?;
                    let mut data = Vec::new();
                    // A server without ranges would send the whole film.
                    while let Some(part) = r.chunk().await? {
                        data.extend_from_slice(&part);
                        if data.len() as u64 >= len {
                            break;
                        }
                    }
                    anyhow::Ok(data)
                }
            };
            match find_index(head).await {
                Ok(Some(i)) => Ok(playlist(&stream.url, &i)),
                Ok(None) => Err(fail(
                    "This device can't play the video.",
                    Fix::ChooseQuality,
                )),
                Err(e) => {
                    tracing::info!("the index of a stream didn't load: {e:#}");
                    Err(fail("YouTube isn't answering.", Fix::Retry))
                }
            }
        })
        .await
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::play::PlaySound;

    fn boxed(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut b = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        b.extend_from_slice(kind);
        b.extend_from_slice(body);
        b
    }

    fn sidx(sizes: &[(u32, u32)]) -> Vec<u8> {
        let mut b = vec![0, 0, 0, 0];
        for n in [1u32, 1000, 0, 0] {
            b.extend_from_slice(&n.to_be_bytes());
        }
        b.extend_from_slice(&[0, 0]);
        b.extend_from_slice(&(sizes.len() as u16).to_be_bytes());
        for (size, time) in sizes {
            b.extend_from_slice(&size.to_be_bytes());
            b.extend_from_slice(&time.to_be_bytes());
            b.extend_from_slice(&0x9000_0000u32.to_be_bytes());
        }
        boxed(b"sidx", &b)
    }

    fn file(sizes: &[(u32, u32)]) -> Vec<u8> {
        let mut f = boxed(b"ftyp", b"dash0000");
        f.extend(boxed(b"moov", &[0; 100]));
        f.extend(sidx(sizes));
        f
    }

    #[test]
    fn the_index_becomes_a_playlist() {
        let f = file(&[(5000, 5005), (7000, 4200)]);
        let Read::Index(i) = index(&f) else {
            panic!("no index")
        };
        assert_eq!(i.init, 16 + 108);
        assert_eq!(i.pieces[0].start, f.len() as u64);
        assert_eq!(i.pieces[1].start, f.len() as u64 + 5000);
        let p = playlist("https://a.b/c?x=1", &i);
        assert!(p.contains("#EXT-X-TARGETDURATION:6\n"));
        assert!(p.contains("#EXT-X-MAP:URI=\"https://a.b/c?x=1\",BYTERANGE=\"124@0\"\n"));
        assert!(p.contains(&format!(
            "#EXTINF:4.20000,\n#EXT-X-BYTERANGE:7000@{}\n",
            f.len() + 5000
        )));
        assert!(p.ends_with("#EXT-X-ENDLIST\n"));
    }

    #[test]
    fn broken_files_are_refused_without_a_crash() {
        let f = file(&[(5000, 5005), (7000, 4200)]);
        // Cut anywhere: more is needed, or it isn't such a file; never a panic.
        for n in 0..f.len() {
            assert!(!matches!(index(&f[..n]), Read::Index(_)), "{n}");
        }
        assert!(matches!(index(&f[..f.len() - 1]), Read::More(n) if n == f.len() as u64));
        assert!(matches!(index(&boxed(b"mdat", &[0; 20])), Read::None));
        assert!(matches!(index(&[0; 64]), Read::None));
        assert!(matches!(index(&[0xff; 64]), Read::More(_) | Read::None));
        let mut huge = vec![0, 0, 0, 1];
        huge.extend_from_slice(b"ftyp");
        huge.extend_from_slice(&[0xff; 24]);
        assert!(matches!(index(&huge), Read::None));
        // An index that says it has more pieces than there is room for.
        let mut short = file(&[(5000, 5005)]);
        let count = short.len() - 13;
        short[count] = 0xff;
        assert!(matches!(index(&short), Read::None));
    }

    /// Longer than the first request, and its index longer than what the second one adds.
    #[tokio::test]
    async fn an_index_behind_a_long_header_is_found() {
        let mut f = boxed(b"ftyp", b"dash");
        f.extend(boxed(b"moov", &vec![0; 200 << 10]));
        f.extend(sidx(&vec![(1000, 5000); 500]));
        f.resize(f.len() + 500_000, 0);
        let asked = std::cell::Cell::new(0);
        let load = |len: u64| {
            asked.set(asked.get() + 1);
            let part = f[..f.len().min(len as usize)].to_vec();
            async move { Ok(part) }
        };
        let found = find_index(load).await.unwrap().expect("no index");
        assert_eq!(found.pieces.len(), 500);
        assert_eq!(asked.get(), 3);
        // Nothing to look for in what never ends.
        let endless =
            |len: u64| async move { Ok(boxed(b"moov", &vec![0; len as usize])[..100].to_vec()) };
        assert!(find_index(endless).await.unwrap().is_none());
    }

    /// The address of a stream works only for the one who asked for the video's page, so it goes
    /// the way the settings give YouTube, not the host of the stream.
    #[test]
    fn the_index_goes_the_way_of_the_page() {
        use std::io::{Read as _, Write as _};
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v", server.local_addr().unwrap());
        let data = file(&[(5000, 5005), (7000, 4200)]);
        std::thread::spawn(move || {
            for socket in server.incoming() {
                let mut socket = socket.unwrap();
                let _ = socket.read(&mut [0; 4096]);
                let head = format!(
                    "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    data.len()
                );
                let _ = socket.write_all(&[head.as_bytes(), &data].concat());
            }
        });
        let dir = tempfile::tempdir().unwrap();
        let prism = crate::browser::tests::start(dir.path());
        let loads_with = |bypass: &str| {
            let patch = serde_json::json!({"proxy": {"mode": "socks5",
                "address": "127.0.0.1:9", "bypass": [bypass]}});
            prism.core.update_settings(&patch).unwrap();
            let stream = PlayStream {
                url: url.clone(),
                mime: "video/mp4".into(),
                codec: "avc1.4d401f".into(),
                size: None,
                bitrate: None,
                part_size: None,
            };
            let ask = prism.clone().hls_media(stream, HashMap::new());
            prism.handle.block_on(ask).is_ok()
        };
        assert!(loads_with("*.youtube.com"));
        assert!(!loads_with("127.0.0.1"));
    }

    #[test]
    fn the_master_starts_with_the_wanted_quality() {
        let stream = |mime: &str, codec: &str| PlayStream {
            url: "https://r.example/v".into(),
            mime: mime.into(),
            codec: codec.into(),
            size: None,
            bitrate: Some(900_000),
            part_size: None,
        };
        let quality = |h: u32, w: u32| PlayQuality {
            lines: h,
            width: Some(w),
            height: Some(h),
            fps: Some(30),
            hdr: false,
            label: format!("{h}p"),
            video: stream("video/mp4", "avc1.4d401f"),
            with_sound: false,
        };
        let p = Playback {
            notice: None,
            id: "x".into(),
            title: "x".into(),
            live: false,
            duration: Some(10.0),
            qualities: vec![quality(1080, 1920), quality(720, 1280), quality(360, 640)],
            preferred: 1,
            sounds: vec![PlaySound {
                language: None,
                original: true,
                audio: stream("audio/mp4", "mp4a.40.2"),
            }],
            hls: None,
            headers: HashMap::new(),
            proxy: None,
            captions: vec![],
            caption: None,
            expires_at: None,
            start: None,
        };
        let m = hls_master(p.clone(), None).unwrap();
        let first = m.lines().find(|l| l.starts_with("prism-hls://")).unwrap();
        assert_eq!(first, "prism-hls://video/1.m3u8");
        assert!(m.contains("RESOLUTION=1920x1080"));
        let one = hls_master(p.clone(), Some(2)).unwrap();
        assert_eq!(one.matches("prism-hls://video/").count(), 1);
        // Nothing to put together.
        let mut none = p;
        none.sounds.clear();
        assert!(hls_master(none, None).is_none());
    }
}
