//! HLS: master/media playlist resolution (variant + audio rendition selection, AES-128 keys,
//! `EXT-X-MAP`, byte ranges) and AES-128-CBC segment decryption.

use std::collections::HashMap;
use std::sync::Arc;

use aes::cipher::{BlockDecryptMut, KeyIvInit, block_padding::Pkcs7};
use m3u8_rs::{
    AlternativeMedia, AlternativeMediaType, KeyMethod, MasterPlaylist, MediaPlaylist, Playlist,
    VariantStream,
};
use url::Url;

use super::limits::{MAX_SEGMENTS, UrlBudget, too_many_segments};
use super::{
    KeyRef, MediaPlan, MediaSegment, StreamHeaders, Track, TrackKind, fetch_text,
    name_from_manifest,
};
use crate::error::EngineError;
use crate::request::{MediaKind, VariantSelection};

type Aes128CbcDec = cbc::Decryptor<aes::Aes128>;

fn hls_err(m: impl Into<String>) -> EngineError {
    EngineError::Hls { message: m.into() }
}

/// Decrypts an AES-128-CBC (PKCS#7) segment.
pub(crate) fn decrypt_aes128(
    key: &[u8; 16],
    iv: &[u8; 16],
    mut data: Vec<u8>,
) -> Result<Vec<u8>, EngineError> {
    let len = Aes128CbcDec::new(key.into(), iv.into())
        .decrypt_padded_mut::<Pkcs7>(&mut data)
        .map_err(|_| hls_err("AES-128 decryption failed (wrong key or corrupt segment)"))?
        .len();
    data.truncate(len);
    Ok(data)
}

/// Parses an `IV=0x…` attribute (up to 32 hex digits, left-padded with zeros).
pub(crate) fn parse_iv(s: &str) -> Option<[u8; 16]> {
    let hex = s
        .trim()
        .strip_prefix("0x")
        .or_else(|| s.trim().strip_prefix("0X"))?;
    if hex.is_empty() || hex.len() > 32 {
        return None;
    }
    u128::from_str_radix(hex, 16).ok().map(u128::to_be_bytes)
}

/// IV derived from the media sequence number (RFC 8216 §5.2).
fn sequence_iv(seq: u64) -> [u8; 16] {
    u128::from(seq).to_be_bytes()
}

/// An `EXT-X-KEY` with `METHOD=AES-128` as written in the playlist (URI and IV unresolved).
#[derive(Debug, Clone, PartialEq, Eq)]
struct RawKey {
    uri: Option<String>,
    iv: Option<String>,
}

/// Value of attribute `name` in an attribute list (`A=1,B="x,y"`), without quotes.
fn attribute<'a>(list: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = list.trim();
    while !rest.is_empty() {
        let (key, after) = rest.split_once('=')?;
        let after = after.trim_start();
        let (value, tail) = match after.strip_prefix('"') {
            Some(quoted) => {
                let (v, t) = quoted.split_once('"')?;
                (v, t.trim_start().strip_prefix(',').unwrap_or(t))
            }
            None => match after.split_once(',') {
                Some((v, t)) => (v.trim(), t),
                None => (after.trim(), ""),
            },
        };
        if key.trim() == name {
            return Some(value);
        }
        rest = tail.trim_start();
    }
    None
}

/// For every media segment (URI line) of a media playlist: `None` when no `EXT-X-MAP` precedes
/// it since the previous segment, otherwise the AES-128 key in effect at that MAP tag's line
/// (`Some(None)` = the init section is not encrypted). m3u8-rs attaches both tags to the next
/// segment and loses their order, so the raw text is scanned in line order.
fn scan_map_keys(text: &str) -> Vec<Option<Option<RawKey>>> {
    let mut out = Vec::new();
    let mut key: Option<RawKey> = None;
    let mut pending: Option<Option<RawKey>> = None;
    for line in text.lines().map(str::trim) {
        if let Some(attrs) = line.strip_prefix("#EXT-X-KEY:") {
            // Only AES-128 encrypts the whole resource; NONE (and anything else) does not.
            key = (attribute(attrs, "METHOD") == Some("AES-128")).then(|| RawKey {
                uri: attribute(attrs, "URI").map(str::to_owned),
                iv: attribute(attrs, "IV").map(str::to_owned),
            });
        } else if line.starts_with("#EXT-X-MAP:") {
            pending = Some(key.clone());
        } else if !line.is_empty() && !line.starts_with('#') {
            out.push(pending.take());
        }
    }
    out
}

/// Picks a variant index according to `sel` (variants in manifest order).
pub(crate) fn choose_variant(
    variants: &[&VariantStream],
    sel: VariantSelection,
) -> Result<usize, EngineError> {
    if variants.is_empty() {
        return Err(hls_err("master playlist has no variants"));
    }
    let best = |it: &mut dyn Iterator<Item = (usize, &&VariantStream)>| {
        it.max_by_key(|(_, v)| v.bandwidth).map(|(i, _)| i)
    };
    match sel {
        VariantSelection::Best => Ok(best(&mut variants.iter().enumerate()).expect("non-empty")),
        VariantSelection::MaxHeight(h) => {
            let fitting = best(&mut variants.iter().enumerate().filter(|(_, v)| {
                v.resolution
                    .as_ref()
                    .is_some_and(|r| r.height <= u64::from(h))
            }));
            Ok(fitting.unwrap_or_else(|| {
                variants
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, v)| v.bandwidth)
                    .map(|(i, _)| i)
                    .expect("non-empty")
            }))
        }
        VariantSelection::Index(i) if i < variants.len() => Ok(i),
        VariantSelection::Index(i) => Err(hls_err(format!(
            "variant {i} does not exist ({} available)",
            variants.len()
        ))),
    }
}

/// Lists every variant a master playlist declares, in manifest order — the position of each
/// entry in the returned `Vec` is exactly what `VariantSelection::Index` expects. A plain
/// media playlist (no variants) returns a single entry standing for the stream itself, so
/// single-rendition streams keep behaving exactly as before.
pub(crate) fn list_variants(
    text: &str,
    base_url: &Url,
) -> Result<Vec<super::Variant>, EngineError> {
    Ok(match parse(text)? {
        Playlist::MediaPlaylist(_) => vec![super::Variant {
            url: base_url.clone(),
            bandwidth: None,
            width: None,
            height: None,
        }],
        Playlist::MasterPlaylist(master) => master
            .variants
            .iter()
            .filter(|v| !v.is_i_frame)
            .map(|v| super::Variant {
                url: base_url.join(&v.uri).unwrap_or_else(|_| base_url.clone()),
                bandwidth: Some(v.bandwidth),
                width: v.resolution.as_ref().map(|r| r.width),
                height: v.resolution.as_ref().map(|r| r.height),
            })
            .collect(),
    })
}

/// The playlist with the sound of variant `v`, when it isn't in the variant itself: from the
/// variant's audio group, the default rendition, then an autoselected one, then the first. A
/// rendition without an address is the sound the variant carries.
///
/// Some players' playlists list the sound but forget to say which variant it belongs to (no
/// `AUDIO` anywhere, or a group that isn't there). The video would be silent (#447), so the sound
/// is taken from any group then.
fn choose_audio<'a>(master: &'a MasterPlaylist, v: &VariantStream) -> Option<&'a AlternativeMedia> {
    let audio = |group: Option<&str>| -> Vec<&'a AlternativeMedia> {
        master
            .alternatives
            .iter()
            .filter(|a| a.media_type == AlternativeMediaType::Audio)
            .filter(|a| group.is_none_or(|g| a.group_id == g))
            .collect()
    };
    let mut candidates = v
        .audio
        .as_deref()
        .map(|g| audio(Some(g)))
        .unwrap_or_default();
    // The variant says itself that it has only a picture.
    let silent = v.codecs.as_deref().is_some_and(|c| !has_audio_codec(c));
    if candidates.is_empty() {
        let forgotten = !master.variants.iter().any(|v| v.audio.is_some());
        if v.audio.is_some() || silent || forgotten {
            candidates = audio(None);
            candidates.retain(|a| a.uri.is_some());
        }
    }
    candidates.sort_by_key(|a| (!a.default, !a.autoselect));
    match candidates.first() {
        // The default one is in the variant itself.
        Some(a) if a.uri.is_none() && a.default && !silent => None,
        _ => candidates.into_iter().find(|a| a.uri.is_some()),
    }
}

/// Whether a `CODECS` list names a sound codec.
fn has_audio_codec(codecs: &str) -> bool {
    const AUDIO: [&str; 10] = [
        "mp4a", "ac-3", "ec-3", "ac-4", "opus", "vorbis", "flac", "alac", "dts", "mp3",
    ];
    codecs.split(',').any(|c| {
        let c = c.trim().to_ascii_lowercase();
        AUDIO.iter().any(|a| c.starts_with(a))
    })
}

fn extension_for(url: &Url, fmp4: bool, kind: TrackKind) -> &'static str {
    let path = url.path().to_ascii_lowercase();
    match () {
        _ if fmp4 => {
            if kind == TrackKind::Audio {
                "m4a"
            } else {
                "mp4"
            }
        }
        _ if path.ends_with(".aac") => "aac",
        _ if path.ends_with(".mp3") => "mp3",
        _ => "ts",
    }
}

fn resolve_iv(iv: Option<&str>) -> Result<Option<[u8; 16]>, EngineError> {
    iv.map(|v| parse_iv(v).ok_or_else(|| hls_err(format!("bad IV {v:?}"))))
        .transpose()
}

/// Converts a media playlist (`text`, parsed as `media`) into a track.
pub(crate) fn build_track(
    id: String,
    kind: TrackKind,
    text: &str,
    media: &MediaPlaylist,
    base: &Url,
) -> Result<Track, EngineError> {
    if !media.end_list {
        return Err(EngineError::Unsupported {
            message: "live HLS streams (no EXT-X-ENDLIST)".into(),
        });
    }
    if media.segments.len() as u64 > MAX_SEGMENTS {
        return Err(too_many_segments());
    }
    let join = |u: &str| {
        base.join(u)
            .map_err(|e| hls_err(format!("bad URI {u:?}: {e}")))
    };
    let map_keys = scan_map_keys(text);
    // Without a one-to-one match the scan can't be trusted; init sections are then taken as
    // unencrypted.
    let map_keys_usable = map_keys.len() == media.segments.len();
    let mut key: Option<(Arc<Url>, Option<[u8; 16]>)> = None;
    let mut map: Option<(Url, Option<(u64, u64)>)> = None;
    let mut last_end: HashMap<Url, u64> = HashMap::new();
    let mut segments = Vec::with_capacity(media.segments.len() + 1);
    // Segment URLs repeat the playlist's base URL: a long base times many short lines would
    // otherwise expand a playlist of a few megabytes into gigabytes.
    let mut budget = UrlBudget::default();
    for (i, s) in media.segments.iter().enumerate() {
        // m3u8-rs rejects `METHOD=NONE` without an IV (inverted check) and keeps such a tag as
        // an unknown tag; honour it here so encryption switches off as the playlist says.
        if s.unknown_tags.iter().any(|t| {
            t.tag == "X-KEY"
                && t.rest
                    .as_deref()
                    .is_some_and(|r| r.to_ascii_uppercase().contains("METHOD=NONE"))
        }) {
            key = None;
        }
        if let Some(k) = &s.key {
            key = match &k.method {
                KeyMethod::None => None,
                KeyMethod::AES128 => {
                    let uri = k
                        .uri
                        .as_deref()
                        .ok_or_else(|| hls_err("AES-128 key without URI"))?;
                    let url = join(uri)?;
                    budget.charge(&url)?;
                    Some((Arc::new(url), resolve_iv(k.iv.as_deref())?))
                }
                KeyMethod::SampleAES => {
                    return Err(EngineError::Unsupported {
                        message: "SAMPLE-AES encrypted HLS (DRM)".into(),
                    });
                }
                KeyMethod::Other(m) => {
                    return Err(EngineError::Unsupported {
                        message: format!("HLS encryption method {m}"),
                    });
                }
            };
        }
        if let Some(m) = &s.map {
            let url = join(&m.uri)?;
            let range = m.byte_range.as_ref().map(|r| {
                let start = r.offset.unwrap_or(0);
                (start, start + r.length)
            });
            if map.as_ref() != Some(&(url.clone(), range)) {
                map = Some((url.clone(), range));
                // The init section is encrypted with the AES-128 key in effect at its MAP tag
                // (RFC 8216 §4.3.2.5). Without an IV attribute, the sequence number of the
                // following segment is used, as ffmpeg and yt-dlp do.
                let raw = map_keys
                    .get(i)
                    .filter(|_| map_keys_usable)
                    .cloned()
                    .flatten()
                    .flatten();
                let key = match raw {
                    Some(k) => {
                        let uri = k
                            .uri
                            .as_deref()
                            .ok_or_else(|| hls_err("AES-128 key without URI"))?;
                        let url = join(uri)?;
                        budget.charge(&url)?;
                        Some(KeyRef {
                            uri: Arc::new(url),
                            iv: resolve_iv(k.iv.as_deref())?
                                .unwrap_or_else(|| sequence_iv(media.media_sequence + i as u64)),
                        })
                    }
                    None => None,
                };
                budget.charge(&url)?;
                segments.push(MediaSegment { url, range, key });
            }
        }
        let url = join(&s.uri)?;
        let range = s.byte_range.as_ref().map(|r| {
            let start = r
                .offset
                .unwrap_or_else(|| last_end.get(&url).copied().unwrap_or(0));
            (start, start + r.length)
        });
        if let Some((_, end)) = range {
            last_end.insert(url.clone(), end);
        }
        let key = key.as_ref().map(|(uri, iv)| KeyRef {
            uri: Arc::clone(uri),
            iv: iv.unwrap_or_else(|| sequence_iv(media.media_sequence + i as u64)),
        });
        budget.charge(&url)?;
        segments.push(MediaSegment { url, range, key });
    }
    let first = segments
        .first()
        .map(|s| s.url.clone())
        .unwrap_or_else(|| base.clone());
    Ok(Track {
        id,
        ext: extension_for(&first, map.is_some(), kind),
        segments,
    })
}

fn parse(text: &str) -> Result<Playlist, EngineError> {
    m3u8_rs::parse_playlist_res(text.as_bytes()).map_err(|_| hls_err("invalid playlist"))
}

fn media_of(text: &str) -> Result<MediaPlaylist, EngineError> {
    match parse(text)? {
        Playlist::MediaPlaylist(m) => Ok(m),
        Playlist::MasterPlaylist(_) => Err(hls_err("nested master playlist")),
    }
}

/// Resolves an HLS URL (master or media playlist) into a plan. The media playlists are fetched
/// with what `headers` allows for their own addresses.
pub(crate) async fn plan(
    client: &reqwest::Client,
    headers: &StreamHeaders,
    url: &Url,
    text: &str,
    sel: VariantSelection,
) -> Result<MediaPlan, EngineError> {
    let tracks = match parse(text)? {
        Playlist::MediaPlaylist(m) => {
            vec![build_track(
                url.to_string(),
                TrackKind::Main,
                text,
                &m,
                url,
            )?]
        }
        Playlist::MasterPlaylist(master) => {
            let variants: Vec<&VariantStream> =
                master.variants.iter().filter(|v| !v.is_i_frame).collect();
            let v = variants[choose_variant(&variants, sel)?];
            let vurl = url
                .join(&v.uri)
                .map_err(|e| hls_err(format!("bad variant URI: {e}")))?;
            let (vtext, vfinal) = fetch_text(client, &headers.for_url(&vurl), &vurl).await?;
            let mut tracks = vec![build_track(
                vurl.to_string(),
                TrackKind::Main,
                &vtext,
                &media_of(&vtext)?,
                &vfinal,
            )?];
            if let Some(alt) = choose_audio(&master, v) {
                let aurl = url
                    .join(alt.uri.as_deref().expect("filtered"))
                    .map_err(|e| hls_err(format!("bad audio URI: {e}")))?;
                let (atext, afinal) = fetch_text(client, &headers.for_url(&aurl), &aurl).await?;
                tracks.push(build_track(
                    aurl.to_string(),
                    TrackKind::Audio,
                    &atext,
                    &media_of(&atext)?,
                    &afinal,
                )?);
            }
            tracks
        }
    };
    Ok(MediaPlan {
        kind: MediaKind::Hls,
        tracks,
        name: name_from_manifest(url),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use aes::cipher::BlockEncryptMut;

    #[test]
    fn iv_and_decryption() {
        assert_eq!(parse_iv("0x1").unwrap()[15], 1);
        assert_eq!(
            parse_iv("0X000102030405060708090a0b0c0d0e0f").unwrap()[1],
            1
        );
        assert!(parse_iv("123").is_none());
        assert!(parse_iv("0x").is_none());
        let key = [7u8; 16];
        let iv = sequence_iv(5);
        let plain = b"hello segment data that spans blocks".to_vec();
        let ct = cbc::Encryptor::<aes::Aes128>::new(&key.into(), &iv.into())
            .encrypt_padded_vec_mut::<Pkcs7>(&plain);
        assert_eq!(decrypt_aes128(&key, &iv, ct.clone()).unwrap(), plain);
        assert!(decrypt_aes128(&[0u8; 16], &iv, ct).is_err());
    }

    fn track(text: &str) -> Result<Track, EngineError> {
        let base = Url::parse("http://h/v/media.m3u8").unwrap();
        build_track("id".into(), TrackKind::Main, text, &media_of(text)?, &base)
    }

    const HEAD: &str = "#EXTM3U\n#EXT-X-VERSION:6\n#EXT-X-TARGETDURATION:2\n";

    fn raw(uri: &str, iv: Option<&str>) -> Option<Option<RawKey>> {
        Some(Some(RawKey {
            uri: Some(uri.into()),
            iv: iv.map(str::to_owned),
        }))
    }

    #[test]
    fn attribute_lists() {
        let a = "METHOD=AES-128,URI=\"https://h/k?a=1,b=2\",IV=0x01, KEYFORMAT=\"identity\"";
        assert_eq!(attribute(a, "METHOD"), Some("AES-128"));
        assert_eq!(attribute(a, "URI"), Some("https://h/k?a=1,b=2"));
        assert_eq!(attribute(a, "IV"), Some("0x01"));
        assert_eq!(attribute(a, "KEYFORMAT"), Some("identity"));
        assert_eq!(attribute(a, "KEY"), None);
        assert_eq!(attribute("METHOD=NONE", "METHOD"), Some("NONE"));
        assert_eq!(attribute("", "METHOD"), None);
        assert_eq!(attribute("URI=\"unterminated", "URI"), None);
    }

    #[test]
    fn map_key_scan_follows_line_order() {
        // KEY before MAP: encrypted. CRLF line ends are fine.
        let t = "#EXTM3U\r\n#EXT-X-KEY:METHOD=AES-128,URI=\"k.bin\",IV=0x10\r\n\
            #EXT-X-MAP:URI=\"init.mp4\"\r\n#EXTINF:2,\r\na.m4s\r\n#EXTINF:2,\r\nb.m4s\r\n";
        assert_eq!(scan_map_keys(t), vec![raw("k.bin", Some("0x10")), None]);
        // MAP before KEY: plain.
        let t = "#EXT-X-MAP:URI=\"i\"\n#EXT-X-KEY:METHOD=AES-128,URI=\"k\"\n#EXTINF:2,\na\n";
        assert_eq!(scan_map_keys(t), vec![Some(None)]);
        // METHOD=NONE switches encryption off again.
        let t = "#EXT-X-KEY:METHOD=AES-128,URI=\"k\"\n#EXTINF:2,\na\n\
            #EXT-X-KEY:METHOD=NONE\n#EXT-X-MAP:URI=\"i\"\n#EXTINF:2,\nb\n";
        assert_eq!(scan_map_keys(t), vec![None, Some(None)]);
        // Other methods are not whole-segment encryption.
        let t = "#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"k\"\n#EXT-X-MAP:URI=\"i\"\n#EXTINF:2,\na\n";
        assert_eq!(scan_map_keys(t), vec![Some(None)]);
        // The key stays in effect for a later MAP; a rotation applies to the MAP after it.
        let t = "#EXT-X-KEY:METHOD=AES-128,URI=\"k1\"\n#EXT-X-MAP:URI=\"i1\"\n#EXTINF:2,\na\n\
            #EXTINF:2,\nb\n#EXT-X-DISCONTINUITY\n#EXT-X-MAP:URI=\"i2\"\n#EXTINF:2,\nc\n\
            #EXT-X-KEY:METHOD=AES-128,URI=\"k2\",IV=0x2\n#EXT-X-MAP:URI=\"i3\"\n#EXTINF:2,\nd\n";
        assert_eq!(
            scan_map_keys(t),
            vec![
                raw("k1", None),
                None,
                raw("k1", None),
                raw("k2", Some("0x2"))
            ]
        );
    }

    #[test]
    fn init_section_encrypted_by_key_before_map() {
        // IV attribute: the init section and the segments share it.
        let text = format!(
            "{HEAD}#EXT-X-KEY:METHOD=AES-128,URI=\"k.bin\",IV=0x0000000000000000000000000000002a\n\
            #EXT-X-MAP:URI=\"init.mp4\",BYTERANGE=\"720@0\"\n\
            #EXTINF:2,\na.m4s\n#EXTINF:2,\nb.m4s\n#EXT-X-ENDLIST\n"
        );
        let t = track(&text).unwrap();
        assert_eq!(t.ext, "mp4");
        assert_eq!(t.segments.len(), 3);
        assert_eq!(t.segments[0].url.as_str(), "http://h/v/init.mp4");
        assert_eq!(t.segments[0].range, Some((0, 720)));
        for s in &t.segments {
            let k = s.key.as_ref().unwrap();
            assert_eq!(k.uri.as_str(), "http://h/v/k.bin");
            assert_eq!(k.iv, sequence_iv(0x2a));
        }

        // No IV attribute: the sequence number of the segment that follows the MAP.
        let text = format!(
            "{HEAD}#EXT-X-MEDIA-SEQUENCE:7\n#EXT-X-KEY:METHOD=AES-128,URI=\"k.bin\"\n\
            #EXT-X-MAP:URI=\"init.mp4\"\n\
            #EXTINF:2,\na.m4s\n#EXTINF:2,\nb.m4s\n#EXT-X-ENDLIST\n"
        );
        let t = track(&text).unwrap();
        assert_eq!(t.segments[0].key.as_ref().unwrap().iv, sequence_iv(7));
        assert_eq!(t.segments[1].key.as_ref().unwrap().iv, sequence_iv(7));
        assert_eq!(t.segments[2].key.as_ref().unwrap().iv, sequence_iv(8));
    }

    #[test]
    fn init_section_plain_without_key_in_effect() {
        // MAP before KEY.
        let text = format!(
            "{HEAD}#EXT-X-MAP:URI=\"init.mp4\"\n#EXT-X-KEY:METHOD=AES-128,URI=\"k.bin\"\n\
            #EXTINF:2,\na.m4s\n#EXT-X-ENDLIST\n"
        );
        let t = track(&text).unwrap();
        assert!(t.segments[0].key.is_none());
        assert!(t.segments[1].key.is_some());

        // KEY switched off before the MAP.
        let text = format!(
            "{HEAD}#EXT-X-KEY:METHOD=AES-128,URI=\"k.bin\"\n#EXTINF:2,\na.ts\n\
            #EXT-X-DISCONTINUITY\n#EXT-X-KEY:METHOD=NONE\n#EXT-X-MAP:URI=\"init.mp4\"\n\
            #EXTINF:2,\nb.m4s\n#EXT-X-ENDLIST\n"
        );
        let t = track(&text).unwrap();
        assert_eq!(t.segments.len(), 3);
        assert!(t.segments[0].key.is_some());
        assert_eq!(t.segments[1].url.as_str(), "http://h/v/init.mp4");
        assert!(t.segments[1].key.is_none());
        assert!(t.segments[2].key.is_none());

        // No key at all.
        let text =
            format!("{HEAD}#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:2,\na.m4s\n#EXT-X-ENDLIST\n");
        let t = track(&text).unwrap();
        assert!(t.segments.iter().all(|s| s.key.is_none()));
    }

    #[test]
    fn several_maps_and_key_rotation() {
        let text = format!(
            "{HEAD}#EXT-X-MEDIA-SEQUENCE:100\n\
            #EXT-X-KEY:METHOD=AES-128,URI=\"k1.bin\"\n#EXT-X-MAP:URI=\"init1.mp4\"\n\
            #EXTINF:2,\na.m4s\n#EXTINF:2,\nb.m4s\n\
            #EXT-X-DISCONTINUITY\n\
            #EXT-X-KEY:METHOD=AES-128,URI=\"k2.bin\",IV=0x5\n#EXT-X-MAP:URI=\"init2.mp4\"\n\
            #EXTINF:2,\nc.m4s\n\
            #EXT-X-DISCONTINUITY\n\
            #EXT-X-MAP:URI=\"init3.mp4\"\n#EXT-X-KEY:METHOD=AES-128,URI=\"k3.bin\"\n\
            #EXTINF:2,\nd.m4s\n#EXT-X-ENDLIST\n"
        );
        let t = track(&text).unwrap();
        let name = |u: &Url| u.path().trim_start_matches("/v/").to_owned();
        let got: Vec<_> = t
            .segments
            .iter()
            .map(|s| (name(&s.url), s.key.as_ref().map(|k| (name(&k.uri), k.iv))))
            .collect();
        let k = |uri: &str, iv: [u8; 16]| Some((uri.to_owned(), iv));
        assert_eq!(
            got,
            vec![
                ("init1.mp4".into(), k("k1.bin", sequence_iv(100))),
                ("a.m4s".into(), k("k1.bin", sequence_iv(100))),
                ("b.m4s".into(), k("k1.bin", sequence_iv(101))),
                ("init2.mp4".into(), k("k2.bin", sequence_iv(5))),
                ("c.m4s".into(), k("k2.bin", sequence_iv(5))),
                // init3 comes before the k3 tag: still under k2.
                ("init3.mp4".into(), k("k2.bin", sequence_iv(5))),
                ("d.m4s".into(), k("k3.bin", sequence_iv(103))),
            ]
        );
    }

    #[test]
    fn media_playlist_resolution() {
        let text = "#EXTM3U\n#EXT-X-VERSION:4\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:10\n\
            #EXT-X-MAP:URI=\"init.mp4\"\n\
            #EXT-X-KEY:METHOD=AES-128,URI=\"k.bin\"\n\
            #EXTINF:2,\n#EXT-X-BYTERANGE:100@0\nall.m4s\n\
            #EXTINF:2,\n#EXT-X-BYTERANGE:50\nall.m4s\n\
            #EXT-X-KEY:METHOD=NONE\n\
            #EXTINF:2,\nplain.m4s\n#EXT-X-ENDLIST\n";
        let t = track(text).unwrap();
        assert_eq!(t.ext, "mp4");
        assert_eq!(t.segments.len(), 4);
        assert_eq!(t.segments[0].url.as_str(), "http://h/v/init.mp4");
        assert!(t.segments[0].key.is_none());
        assert_eq!(t.segments[1].range, Some((0, 100)));
        assert_eq!(t.segments[2].range, Some((100, 150)));
        let k1 = t.segments[1].key.as_ref().unwrap();
        assert_eq!(k1.uri.as_str(), "http://h/v/k.bin");
        assert_eq!(k1.iv, sequence_iv(10));
        assert_eq!(t.segments[2].key.as_ref().unwrap().iv, sequence_iv(11));
        assert!(t.segments[3].key.is_none());

        let live = "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXTINF:2,\na.ts\n";
        assert!(matches!(track(live), Err(EngineError::Unsupported { .. })));
        let sample = "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"k\"\n#EXTINF:2,\na.ts\n#EXT-X-ENDLIST\n";
        assert!(matches!(
            track(sample),
            Err(EngineError::Unsupported { .. })
        ));
    }

    #[test]
    fn variant_and_audio_selection() {
        let text = "#EXTM3U\n\
            #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"de\",URI=\"de.m3u8\"\n\
            #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"en\",DEFAULT=YES,URI=\"en.m3u8\"\n\
            #EXT-X-STREAM-INF:BANDWIDTH=800000,RESOLUTION=640x360,AUDIO=\"a\"\nlow.m3u8\n\
            #EXT-X-STREAM-INF:BANDWIDTH=5000000,RESOLUTION=1920x1080,AUDIO=\"a\"\nhigh.m3u8\n\
            #EXT-X-STREAM-INF:BANDWIDTH=2000000,RESOLUTION=1280x720,AUDIO=\"a\"\nmid.m3u8\n";
        let Playlist::MasterPlaylist(m) = parse(text).unwrap() else {
            panic!()
        };
        let v: Vec<&VariantStream> = m.variants.iter().collect();
        assert_eq!(choose_variant(&v, VariantSelection::Best).unwrap(), 1);
        assert_eq!(
            choose_variant(&v, VariantSelection::MaxHeight(720)).unwrap(),
            2
        );
        assert_eq!(
            choose_variant(&v, VariantSelection::MaxHeight(100)).unwrap(),
            0
        );
        assert_eq!(choose_variant(&v, VariantSelection::Index(0)).unwrap(), 0);
        assert!(choose_variant(&v, VariantSelection::Index(3)).is_err());
        assert_eq!(choose_audio(&m, v[0]).unwrap().name, "en");
    }

    /// #447: which playlist holds the sound, for masters that don't say so properly.
    #[test]
    fn the_sound_is_found_when_the_master_forgets_it() {
        let name = |text: &str, variant: usize| {
            let Playlist::MasterPlaylist(m) = parse(text).unwrap() else {
                panic!()
            };
            choose_audio(&m, &m.variants[variant]).map(|a| a.name.clone())
        };
        let media = "#EXTM3U\n\
            #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"ita\",URI=\"ita.m3u8\"\n\
            #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"eng\",DEFAULT=YES,URI=\"eng.m3u8\"\n";
        // No variant names a group.
        let text = format!("{media}#EXT-X-STREAM-INF:BANDWIDTH=800000\nlow.m3u8\n");
        assert_eq!(name(&text, 0).as_deref(), Some("eng"));
        // A group that isn't there.
        let text = format!("{media}#EXT-X-STREAM-INF:BANDWIDTH=800000,AUDIO=\"zzz\"\nlow.m3u8\n");
        assert_eq!(name(&text, 0).as_deref(), Some("eng"));
        // Another variant names the group: this one without it has its own sound, unless its
        // codecs say it has none.
        let text = format!(
            "{media}#EXT-X-STREAM-INF:BANDWIDTH=800000,AUDIO=\"a\"\nhigh.m3u8\n\
            #EXT-X-STREAM-INF:BANDWIDTH=300000,CODECS=\"avc1.42e00a,mp4a.40.2\"\nlow.m3u8\n\
            #EXT-X-STREAM-INF:BANDWIDTH=200000,CODECS=\"avc1.42e00a\"\nmute.m3u8\n"
        );
        assert_eq!(name(&text, 0).as_deref(), Some("eng"));
        assert_eq!(name(&text, 1), None);
        assert_eq!(name(&text, 2).as_deref(), Some("eng"));
        // The default language is in the video's own stream: not replaced by a commentary.
        let text = "#EXTM3U\n\
            #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"eng\",DEFAULT=YES\n\
            #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"note\",URI=\"note.m3u8\"\n\
            #EXT-X-STREAM-INF:BANDWIDTH=800000,AUDIO=\"a\"\nlow.m3u8\n";
        assert_eq!(name(text, 0), None);
        // The same, but the variant says it has only a picture: the default sound isn't in it.
        let text = text.replace(
            "BANDWIDTH=800000,",
            "BANDWIDTH=800000,CODECS=\"avc1.42e00a\",",
        );
        assert_eq!(name(&text, 0).as_deref(), Some("note"));
        // Nothing to take.
        let text = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=800000,CODECS=\"avc1.42e00a\"\nlow.m3u8\n";
        assert_eq!(name(text, 0), None);
    }

    #[test]
    fn list_variants_reports_every_rendition_in_manifest_order() {
        let text = "#EXTM3U\n\
            #EXT-X-STREAM-INF:BANDWIDTH=800000,RESOLUTION=640x360\nlow.m3u8\n\
            #EXT-X-STREAM-INF:BANDWIDTH=5000000,RESOLUTION=1920x1080\nhigh.m3u8\n\
            #EXT-X-STREAM-INF:BANDWIDTH=2000000,RESOLUTION=1280x720\nmid.m3u8\n";
        let base = Url::parse("https://example.com/master.m3u8").unwrap();
        let variants = list_variants(text, &base).unwrap();
        // Manifest order preserved (not sorted by quality) — index must match `choose_variant`.
        assert_eq!(variants.len(), 3);
        assert_eq!(variants[0].bandwidth, Some(800_000));
        assert_eq!(variants[0].width, Some(640));
        assert_eq!(variants[0].height, Some(360));
        assert_eq!(variants[0].url.as_str(), "https://example.com/low.m3u8");
        assert_eq!(variants[1].bandwidth, Some(5_000_000));
        assert_eq!(variants[1].height, Some(1080));
        assert_eq!(variants[2].height, Some(720));
    }

    #[test]
    fn list_variants_on_a_media_playlist_returns_one_entry_for_the_stream_itself() {
        let text = "#EXTM3U\n#EXT-X-TARGETDURATION:6\n#EXTINF:6,\nseg0.ts\n#EXT-X-ENDLIST\n";
        let base = Url::parse("https://example.com/stream.m3u8").unwrap();
        let variants = list_variants(text, &base).unwrap();
        assert_eq!(variants.len(), 1);
        assert_eq!(variants[0].url, base);
        assert_eq!(variants[0].bandwidth, None);
    }

    fn vod(key: &str, segments: usize, uri: &str) -> String {
        let mut text = format!("{HEAD}#EXT-X-PLAYLIST-TYPE:VOD\n{key}");
        for _ in 0..segments {
            text.push_str(&format!("#EXTINF:1,\n{uri}\n"));
        }
        text.push_str("#EXT-X-ENDLIST\n");
        text
    }

    #[test]
    fn a_long_key_uri_is_held_once() {
        // 200 KiB of key URI over 2,000 segments: 400 MB when each segment copied it.
        let key = format!(
            "#EXT-X-KEY:METHOD=AES-128,URI=\"https://k/{}\"\n",
            "k".repeat(200 << 10)
        );
        let t = track(&vod(&key, 2000, "a.ts")).unwrap();
        assert_eq!(t.segments.len(), 2000);
        let first = &t.segments[0].key.as_ref().unwrap().uri;
        assert!(
            t.segments
                .iter()
                .all(|s| Arc::ptr_eq(&s.key.as_ref().unwrap().uri, first))
        );
    }

    #[test]
    fn segment_urls_past_the_budget_are_refused() {
        // Short lines resolved against a 100 KiB base URL: 100 MB of URLs for 1,000 segments.
        let base = Url::parse(&format!("https://h/{}/index.m3u8", "b".repeat(100 << 10))).unwrap();
        let text = vod("", 1000, "a.ts");
        let r = build_track(
            "id".into(),
            TrackKind::Main,
            &text,
            &media_of(&text).unwrap(),
            &base,
        );
        assert!(matches!(r, Err(EngineError::Unsupported { .. })), "{r:?}");
        // The same playlist on a normal URL is fine.
        assert_eq!(track(&text).unwrap().segments.len(), 1000);
    }

    #[test]
    fn more_segments_than_the_cap_are_refused() {
        let text = vod("", MAX_SEGMENTS as usize + 1, "a.ts");
        assert!(matches!(track(&text), Err(EngineError::Unsupported { .. })));
    }
}
