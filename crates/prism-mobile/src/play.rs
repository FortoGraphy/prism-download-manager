//! What a player needs: the streams of an online video this device can play, and subtitles as
//! plain lines with times, so both apps draw them the same way.

use crate::tube::watch_address;
use crate::types::*;
use crate::{Prism, error_of, fail};
use prism_video::{Format, FormatKind, Probe, VideoInfo};
use serde::Deserialize;
use serde::de::{Deserializer, IgnoredAny, SeqAccess, Visitor};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

const CAPTION_LIMIT: Duration = Duration::from_secs(15);
/// Far above any real subtitles: YouTube's for a live stream of twelve hours have about ten.
const CAPTION_SIZE: usize = 12 << 20;
/// A new line every second for fourteen hours.
const CUES: usize = 50_000;

/// What the device decodes smoothly: the most lines of picture per codec, 0 = not at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct PlayerCaps {
    pub h264: u32,
    pub hevc: u32,
    pub vp9: u32,
    pub av1: u32,
    pub opus: bool,
    pub hdr: bool,
    /// Lines of the screen (its shorter side): "Automatic" never picks much more.
    pub screen: u32,
}

/// One address the player reads.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PlayStream {
    pub url: String,
    /// "video/mp4", "audio/webm"…
    pub mime: String,
    /// "avc1.640028", "opus"…
    pub codec: String,
    pub size: Option<u64>,
    /// Bits per second.
    pub bitrate: Option<u32>,
    /// The server slows down larger requests: ask for this many bytes at a time.
    pub part_size: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PlayQuality {
    /// The class of the picture, its shorter side: a portrait 1080×1920 is 1080 too.
    pub lines: u32,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<u32>,
    pub hdr: bool,
    /// "1080p60 HDR".
    pub label: String,
    pub video: PlayStream,
    /// The stream has its own sound; don't add another.
    pub with_sound: bool,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PlaySound {
    /// "cs", "en-US"; missing when the video has one language only.
    pub language: Option<String>,
    pub original: bool,
    pub audio: PlayStream,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Caption {
    pub language: String,
    pub name: Option<String>,
    /// Made by a machine.
    pub auto: bool,
    pub url: String,
    pub ext: String,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Playback {
    pub id: String,
    pub title: String,
    pub live: bool,
    /// Seconds.
    pub duration: Option<f64>,
    /// Best first. Empty for a live stream, or when only `hls` plays.
    pub qualities: Vec<PlayQuality>,
    /// Which of `qualities` the settings ask for.
    pub preferred: u32,
    /// The original language first.
    pub sounds: Vec<PlaySound>,
    /// A master playlist with everything, for live streams and players that prefer it.
    pub hls: Option<String>,
    /// To send with every request.
    pub headers: HashMap<String, String>,
    /// The proxy from the settings for all these addresses ("http://…", "socks5h://…"), for the
    /// player to read them through. It may contain a password: never show or log it.
    #[uniffi(default = None)]
    pub proxy: Option<String>,
    pub captions: Vec<Caption>,
    /// The caption the settings ask for.
    pub caption: Option<u32>,
    /// The addresses stop working then (Unix milliseconds): ask again.
    pub expires_at: Option<i64>,
    /// Where the user stopped last time, in seconds.
    pub start: Option<u32>,
    /// Something to say while the video plays: this device can't play its sound.
    #[uniffi(default = None)]
    pub notice: Option<Text>,
}

/// One line of subtitles on the screen.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Cue {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

/// A subtitle file lying next to a video.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SubtitleFile {
    pub path: String,
    /// "cs" of "Film.cs.srt".
    pub language: Option<String>,
}

fn family(codec: &str) -> &'static str {
    let c = codec.to_ascii_lowercase();
    if c.starts_with("avc") || c.starts_with("h264") {
        "h264"
    } else if c.starts_with("hev") || c.starts_with("hvc") || c.starts_with("h265") {
        "hevc"
    } else if c.starts_with("vp9") || c.starts_with("vp09") {
        "vp9"
    } else if c.starts_with("av01") || c.starts_with("av1") {
        "av1"
    } else {
        ""
    }
}

impl PlayerCaps {
    fn lines(&self, codec: &str) -> u32 {
        match family(codec) {
            "h264" => self.h264,
            "hevc" => self.hevc,
            "vp9" => self.vp9,
            "av1" => self.av1,
            _ => 0,
        }
    }
}

/// The shorter side: a portrait video 1080×1920 is "1080p" too.
fn lines(f: &Format) -> Option<u32> {
    match (f.width, f.height) {
        (Some(w), Some(h)) => Some(w.min(h)),
        (_, h) => h,
    }
}

/// Dolby and DTS sound: few phones decode it, and players show the picture without a word. There
/// is always an AAC or Opus version of the same next to it.
fn is_surround(codec: &str) -> bool {
    let c = codec.to_ascii_lowercase();
    [
        "ac-", "ac3", "ec-", "ec3", "eac3", "dts", "mlp", "truehd", "mp4a.a",
    ]
    .iter()
    .any(|start| c.starts_with(start))
}

fn plays_sound(f: &Format, caps: &PlayerCaps) -> bool {
    let codec = f.acodec.as_deref().unwrap_or_default();
    // Whatever is in WebM, only players with Opus open it.
    let opus = codec.starts_with("opus") || f.ext == "webm";
    !is_surround(codec) && (caps.opus || !opus)
}

fn stream(f: &Format) -> Option<PlayStream> {
    let audio = f.kind == FormatKind::Audio;
    let mime = match (f.ext.as_str(), audio) {
        ("webm" | "weba" | "mkv", false) => "video/webm",
        ("webm" | "weba" | "opus" | "ogg", true) => "audio/webm",
        ("mp3", true) => "audio/mpeg",
        (_, true) => "audio/mp4",
        (_, false) => "video/mp4",
    };
    Some(PlayStream {
        url: f.url.clone()?,
        mime: mime.into(),
        codec: (if audio { &f.acodec } else { &f.vcodec })
            .clone()
            .unwrap_or_default(),
        size: f.filesize.or(f.filesize_approx),
        bitrate: f
            .tbr
            .or(if audio { f.abr } else { f.vbr })
            .map(|k| (k * 1000.0) as u32),
        part_size: f.http_chunk_size,
    })
}

/// One stream for every size of picture, the one this device plays with the least data.
fn qualities(info: &VideoInfo, caps: &PlayerCaps) -> Vec<PlayQuality> {
    pictures(info, caps, false)
}

/// `own_sound`: only streams with a sound in them.
fn pictures(info: &VideoInfo, caps: &PlayerCaps, own_sound: bool) -> Vec<PlayQuality> {
    // Newer codecs need less data for the same picture.
    let rank = |f: &Format| match family(f.vcodec.as_deref().unwrap_or_default()) {
        "av1" => 3,
        "hevc" => 2,
        "vp9" => 1,
        _ => 0,
    };
    let mut best: BTreeMap<u32, &Format> = BTreeMap::new();
    for f in info.formats.iter().filter(|f| {
        f.usable
            && f.is_progressive_http()
            && matches!(f.kind, FormatKind::Video | FormatKind::Muxed)
            && (f.kind == FormatKind::Muxed || !own_sound)
            && (f.kind == FormatKind::Video || plays_sound(f, caps))
            && (caps.hdr || !f.is_hdr())
    }) {
        let Some(h) = lines(f).filter(|h| *h > 0) else {
            continue;
        };
        // A direct .mp4 of an unknown codec is worth a try: nearly all are H.264.
        let codec = f.vcodec.as_deref().unwrap_or("avc1");
        // Sizes like 1088 or 1090 lines belong to the class of 1080.
        if h > caps.lines(codec) + 16 {
            continue;
        }
        let better = |old: &&Format| {
            let key = |f: &Format| {
                (
                    f.is_hdr(),
                    f.fps.unwrap_or(0.0) as u32 > 31,
                    // Separate streams bring better sound than a joined file.
                    f.kind == FormatKind::Video,
                    rank(f),
                    f.tbr.unwrap_or(0.0) as u32,
                )
            };
            key(f) > key(old)
        };
        if best.get(&h).is_none_or(better) {
            best.insert(h, f);
        }
    }
    best.into_iter()
        .rev()
        .filter_map(|(lines, f)| {
            let fps = f.fps.map(|x| x.round() as u32);
            let fast = fps.filter(|x| *x > 31);
            Some(PlayQuality {
                lines,
                width: f.width,
                height: f.height,
                fps,
                hdr: f.is_hdr(),
                label: format!(
                    "{lines}p{}{}",
                    fast.map(|x| x.to_string()).unwrap_or_default(),
                    if f.is_hdr() { " HDR" } else { "" }
                ),
                video: stream(f)?,
                with_sound: f.kind == FormatKind::Muxed,
            })
        })
        .collect()
}

fn sounds(info: &VideoInfo, caps: &PlayerCaps) -> Vec<PlaySound> {
    let mut by_language: BTreeMap<Option<&str>, Vec<&Format>> = BTreeMap::new();
    for f in info.formats.iter().filter(|f| {
        f.usable
            && f.kind == FormatKind::Audio
            && f.is_progressive_http()
            // YouTube's versions with evened-out loudness.
            && !f.format_id.contains("-drc")
            && plays_sound(f, caps)
    }) {
        by_language
            .entry(f.language.as_deref())
            .or_default()
            .push(f);
    }
    let mut out: Vec<(i32, PlaySound)> = by_language
        .into_iter()
        .filter_map(|(language, list)| {
            let best = list
                .iter()
                .max_by_key(|f| (f.abr.or(f.tbr).unwrap_or(0.0) * 10.0) as u64)?;
            let wish = best.language_preference.unwrap_or(-1);
            Some((
                wish,
                PlaySound {
                    language: language.map(String::from),
                    original: wish >= 10,
                    audio: stream(best)?,
                },
            ))
        })
        .collect();
    out.sort_by_key(|(wish, _)| -*wish);
    out.into_iter().map(|(_, s)| s).collect()
}

/// This device plays none of the separate sounds: a smaller picture with its own sound is better
/// than a silent one, and so is `hls`. When there is neither, the user is told; a video that has
/// no sound at all says nothing.
fn without_sound(
    info: &VideoInfo,
    caps: &PlayerCaps,
    list: &mut Vec<PlayQuality>,
    hls: bool,
) -> Option<Text> {
    let has_sound = |f: &Format| match f.kind {
        FormatKind::Audio => true,
        FormatKind::Muxed => f.acodec.as_deref().is_some_and(|c| c != "none"),
        _ => false,
    };
    if !info.formats.iter().any(has_sound) {
        return None;
    }
    let own = pictures(info, caps, true);
    if hls || !own.is_empty() {
        *list = own;
        return None;
    }
    Some(Text::new("This device can't play the sound of this video."))
}

/// The largest picture that isn't larger than asked; the smallest one when all are.
fn preferred(list: &[PlayQuality], wanted: u32) -> u32 {
    list.iter()
        .position(|q| q.lines <= wanted + 16)
        .unwrap_or(list.len().saturating_sub(1)) as u32
}

/// "cs" fits "cs-CZ" and "cs-orig".
fn same_language(have: &str, want: &str) -> bool {
    let base = |l: &str| {
        l.split(['-', '_', '.'])
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase()
    };
    !want.is_empty() && base(have) == base(want)
}

/// People's captions, and of the machine-made ones (YouTube offers a hundred translations) only
/// the original and the languages this user reads.
fn captions(info: &VideoInfo, languages: &[String]) -> Vec<Caption> {
    let mut out: Vec<Caption> = Vec::new();
    for s in &info.subtitles {
        if s.lang == "live_chat" {
            continue;
        }
        let original = s.lang.ends_with("-orig");
        if s.auto && !original && !languages.iter().any(|l| same_language(&s.lang, l)) {
            continue;
        }
        let Some(f) = ["json3", "vtt", "srt"]
            .iter()
            .find_map(|e| s.formats.iter().find(|f| f.ext == *e))
        else {
            continue;
        };
        let language = s.lang.trim_end_matches("-orig").to_string();
        if out
            .iter()
            .any(|c| c.language == language && (c.auto == s.auto || !c.auto))
        {
            continue;
        }
        out.push(Caption {
            language,
            name: s.name.clone().map(|n| n.replace(" (Original)", "")),
            auto: s.auto,
            url: f.url.clone(),
            ext: f.ext.clone(),
        });
    }
    out
}

/// `expire=1766600000` of YouTube's addresses, as milliseconds.
fn expiry(url: &str) -> Option<i64> {
    let u = url::Url::parse(url).ok()?;
    let secs = u
        .query_pairs()
        .find(|(k, _)| k == "expire")
        .and_then(|(_, v)| v.parse::<i64>().ok())
        .or_else(|| {
            // HLS addresses carry it in the path.
            let mut parts = u.path_segments()?.skip_while(|p| *p != "expire");
            parts.nth(1)?.parse().ok()
        })?;
    Some(secs * 1000)
}

// ----- subtitles -----------------------------------------------------------------------------

/// Lines in order, none over another, none empty.
fn tidy(mut cues: Vec<Cue>) -> Vec<Cue> {
    cues.retain(|c| !c.text.is_empty() && c.end_ms > c.start_ms);
    cues.sort_by_key(|c| (c.start_ms, c.end_ms));
    cues.truncate(CUES);
    cues
}

#[derive(Deserialize)]
struct Json3 {
    events: Events,
}

/// The lines right as they are read: as a tree of values, the largest captions would take a
/// gigabyte of the memory.
#[derive(Default)]
struct Events {
    cues: Vec<Cue>,
    scrolling: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[derive(Default)]
struct CaptionEvent {
    t_start_ms: Option<f64>,
    d_duration_ms: Option<f64>,
    a_append: Option<f64>,
    w_win_id: Option<IgnoredAny>,
    segs: Option<Vec<CaptionPiece>>,
}

#[derive(Deserialize)]
struct CaptionPiece {
    utf8: Option<String>,
}

impl Events {
    fn add(&mut self, e: CaptionEvent) {
        self.scrolling |= e.w_win_id.is_some();
        // "aAppend" events only break the line of the scrolling window.
        if e.a_append == Some(1.0) {
            return;
        }
        let (Some(start), Some(pieces)) = (e.t_start_ms, e.segs) else {
            return;
        };
        let start_ms = start as u64;
        let text: String = pieces.into_iter().filter_map(|p| p.utf8).collect();
        self.cues.push(Cue {
            start_ms,
            end_ms: start_ms.saturating_add(e.d_duration_ms.unwrap_or(3000.0) as u64),
            text: clean(&text),
        });
    }
}

impl<'de> Deserialize<'de> for Events {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Reader;
        impl<'de> Visitor<'de> for Reader {
            type Value = Events;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a list of captions")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Events, A::Error> {
                let mut events = Events::default();
                while let Some(e) = seq.next_element()? {
                    events.add(e);
                }
                Ok(events)
            }
        }
        d.deserialize_seq(Reader)
    }
}

/// YouTube's own format. Machine captions repeat every line while they scroll; here each piece
/// comes once.
fn json3(text: &str) -> Option<Vec<Cue>> {
    let events = serde_json::from_str::<Json3>(text).ok()?.events;
    let mut out = tidy(events.cues);
    if events.scrolling {
        for i in 1..out.len() {
            let next = out[i].start_ms;
            let end = &mut out[i - 1].end_ms;
            *end = (*end).min(next);
        }
    }
    Some(out)
}

/// How long the tag at the start of a text is: `<i>`, `</b>`, `<c.white>`, `<v Anna>`,
/// `<font color="red">`, `<00:00:01.000>`. Everything else with a "<" is somebody's text, like
/// "I <3 you" or "<whispers>".
fn tag(text: &str) -> Option<usize> {
    const NAMES: &[&str] = &[
        "b", "i", "u", "s", "c", "v", "ruby", "rt", "rp", "lang", "font", "span", "br", "p", "div",
        "em", "strong", "big", "small", "sub", "sup",
    ];
    let end = 1 + text.get(1..)?.find(['<', '>', '\n'])?;
    let inside = &text[1..end];
    if !text[end..].starts_with('>') || inside.len() > 200 {
        return None;
    }
    let is_time = inside.contains(':')
        && inside
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b':' | b'.'));
    let body = inside.strip_prefix('/').unwrap_or(inside);
    let (name, rest) = body.split_at(
        body.find(|c: char| !c.is_ascii_alphanumeric())
            .unwrap_or(body.len()),
    );
    let name = name.to_ascii_lowercase();
    let is_tag = NAMES.contains(&name.as_str())
        && (rest.trim_matches([' ', '/']).is_empty()
            || rest.starts_with('.')
            || rest.contains('=')
            || matches!(name.as_str(), "v" | "c" | "lang"));
    (is_time || is_tag).then_some(end + 1)
}

/// The same for `{\an8}` of ASS and some SRT files.
fn style(text: &str) -> Option<usize> {
    let end = 2 + text.strip_prefix("{\\")?.find(['{', '}', '\n'])?;
    text[end..].starts_with('}').then_some(end + 1)
}

/// Without tags, control characters and double spaces; at most a few lines.
fn clean(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let skipped = match c {
            '<' => tag(rest),
            '{' => style(rest),
            _ => None,
        };
        rest = &rest[skipped.unwrap_or(c.len_utf8())..];
        if skipped.is_some() {
            continue;
        }
        match c {
            // Zero-width marks YouTube puts around lines.
            '\u{200b}' | '\u{feff}' | '\r' => {}
            '\u{a0}' | '\t' => plain.push(' '),
            c => plain.push(c),
        }
    }
    let plain = plain
        .replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&lrm;", "")
        .replace("&rlm;", "")
        .replace("&amp;", "&");
    plain
        .lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| !l.is_empty())
        .take(8)
        .collect::<Vec<_>>()
        .join("\n")
}

/// "01:02:03,456", "02:03.456", "1:02:03.45".
fn clock(text: &str) -> Option<u64> {
    let (time, part) = text
        .trim()
        .split_once(['.', ','])
        .unwrap_or((text.trim(), "0"));
    let mut secs: u64 = 0;
    let mut fields = 0;
    for p in time.split(':') {
        secs = secs.checked_mul(60)?.checked_add(p.trim().parse().ok()?)?;
        fields += 1;
    }
    if !(1..=3).contains(&fields) || !part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let part = format!("{part:0<3}");
    Some(secs.checked_mul(1000)? + part.get(..3)?.parse::<u64>().ok()?)
}

/// SRT and WebVTT: blocks with a line "from --> to".
fn blocks(text: &str) -> Vec<Cue> {
    let mut out = Vec::new();
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        let Some((from, to)) = line.split_once("-->") else {
            continue;
        };
        let to = to.split_whitespace().next().unwrap_or_default();
        let (Some(start), Some(end)) = (clock(from), clock(to)) else {
            continue;
        };
        let mut body = String::new();
        while let Some(l) = lines.peek() {
            if l.trim().is_empty() || l.contains("-->") {
                break;
            }
            body.push_str(l);
            body.push('\n');
            lines.next();
        }
        out.push(Cue {
            start_ms: start,
            end_ms: end,
            text: clean(&body),
        });
    }
    tidy(out)
}

/// The dialogue of an ASS or SSA file, without its styles.
fn ass(text: &str) -> Vec<Cue> {
    let mut order: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for line in text.lines() {
        if let Some(f) = line.strip_prefix("Format:") {
            order = f
                .split(',')
                .take(32)
                .map(|x| x.trim().to_ascii_lowercase())
                .collect();
            continue;
        }
        let Some(rest) = line.strip_prefix("Dialogue:") else {
            continue;
        };
        let at = |name: &str, or: usize| order.iter().position(|o| o == name).unwrap_or(or);
        let count = order.len().max(10);
        let fields: Vec<&str> = rest.splitn(count, ',').collect();
        let (Some(start), Some(end), Some(text)) = (
            fields.get(at("start", 1)).and_then(|t| clock(t)),
            fields.get(at("end", 2)).and_then(|t| clock(t)),
            fields.get(at("text", 9)),
        ) else {
            continue;
        };
        // Drawings, not words.
        if text.contains("\\p1") {
            continue;
        }
        out.push(Cue {
            start_ms: start,
            end_ms: end,
            text: clean(
                &text
                    .replace("\\N", "\n")
                    .replace("\\n", "\n")
                    .replace("\\h", " "),
            ),
        });
    }
    tidy(out)
}

fn cues(text: &str, ext: &str) -> Vec<Cue> {
    let text = text.trim_start_matches('\u{feff}');
    if (ext == "json3" || text.starts_with('{'))
        && let Some(c) = json3(text)
    {
        return c;
    }
    if matches!(ext, "ass" | "ssa") || text.contains("[Script Info]") {
        return ass(text);
    }
    blocks(text)
}

/// The code page old files in a language ("cs", "cze", "zh-TW") are written in. People also put
/// a country there ("cz").
fn code_page(language: &str) -> Option<&'static encoding_rs::Encoding> {
    use encoding_rs::*;
    let l = language.to_ascii_lowercase().replace('_', "-");
    let (base, rest) = l.split_once('-').unwrap_or((&l, ""));
    Some(match base {
        "sr" | "srp" if rest.contains("latn") => WINDOWS_1250,
        "zh" | "chi" | "zho" if ["tw", "hk", "mo", "hant"].iter().any(|r| rest.contains(r)) => BIG5,
        "cht" | "tw" => BIG5,
        "zh" | "chi" | "zho" | "chs" | "cn" => GBK,
        "cs" | "ces" | "cze" | "cz" | "sk" | "slk" | "slo" | "pl" | "pol" | "hu" | "hun" | "sl"
        | "slv" | "hr" | "hrv" | "bs" | "bos" | "ro" | "ron" | "rum" | "sq" | "sqi" | "alb" => {
            WINDOWS_1250
        }
        "ru" | "rus" | "uk" | "ukr" | "ua" | "be" | "bel" | "bg" | "bul" | "sr" | "srp" | "mk"
        | "mkd" => WINDOWS_1251,
        "en" | "eng" | "de" | "deu" | "ger" | "fr" | "fra" | "fre" | "es" | "spa" | "it"
        | "ita" | "pt" | "por" | "nl" | "nld" | "dut" | "sv" | "swe" | "da" | "dan" | "no"
        | "nb" | "nn" | "nor" | "fi" | "fin" | "is" | "isl" | "ice" | "ca" | "cat" => WINDOWS_1252,
        "el" | "ell" | "gre" | "gr" => WINDOWS_1253,
        "tr" | "tur" => WINDOWS_1254,
        "he" | "heb" | "iw" => WINDOWS_1255,
        "ar" | "ara" | "fa" | "fas" | "per" => WINDOWS_1256,
        "lt" | "lit" | "lv" | "lav" | "et" | "est" => WINDOWS_1257,
        "vi" | "vie" => WINDOWS_1258,
        "th" | "tha" => WINDOWS_874,
        "ja" | "jpn" | "jp" => SHIFT_JIS,
        "ko" | "kor" | "kr" => EUC_KR,
        _ => return None,
    })
}

/// Text of a subtitle file: Unicode, or an old code page, which subtitles still often use: the
/// one of the language in the file's name (`stem`), then the one of the app's language.
fn decode(bytes: &[u8], stem: &str, app_language: &str) -> String {
    if let Some((e, _)) = encoding_rs::Encoding::for_bom(bytes) {
        return e.decode(bytes).0.into_owned();
    }
    // One bad byte doesn't make it an old file: there, letters of UTF-8 come only by chance.
    let (mut good, mut bad) = (0, 0);
    for part in bytes.utf8_chunks() {
        good += part.valid().chars().filter(|c| !c.is_ascii()).count();
        bad += usize::from(!part.invalid().is_empty());
    }
    if bad == 0 || good > 2 * bad {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    let pages: Vec<_> = language_in_name(stem)
        .into_iter()
        .chain([app_language, "en"])
        .filter_map(code_page)
        .collect();
    // Bytes the page has no letter for say that the text is in another one.
    pages
        .iter()
        .find_map(|p| p.decode_without_bom_handling_and_without_replacement(bytes))
        // The last one has a letter for everything.
        .unwrap_or_else(|| pages[0].decode_without_bom_handling(bytes).0)
        .into_owned()
}

/// "cs" of "Film.2020.cs.forced". A word of the name ("Let It Be") isn't a language.
fn language_in_name(stem: &str) -> Option<&str> {
    const MARKS: &[&str] = &[
        "forced", "sdh", "cc", "hi", "full", "auto", "default", "foreign",
    ];
    let code = stem
        .rsplit(['.', '(', ')', '[', ']'])
        // What's left at the end is the name of the film.
        .take_while(|p| p.len() < stem.len())
        .map(str::trim)
        .find(|p| !p.is_empty() && !MARKS.contains(&p.to_ascii_lowercase().as_str()))?;
    let base = code.split(['-', '_']).next()?;
    let one_case = |up: bool| base.bytes().all(|b| b.is_ascii_uppercase() == up);
    (base.is_ascii() && (one_case(true) || one_case(false))).then_some(code)
}

/// "cs" of "Film.cs.srt" next to "Film.mp4".
fn file_language(stem: &str, video: &str) -> Option<String> {
    let rest = stem.strip_prefix(video)?.trim_matches(['.', '-', '_', ' ']);
    let code = rest.split(['.', ' ']).next()?;
    (code.len() >= 2 && code.len() <= 7 && code.is_ascii() && !code.contains(' '))
        .then(|| code.to_string())
}

impl Prism {
    pub(crate) fn app_language(&self) -> String {
        let own = self.core.settings().general.language;
        if own.is_empty() {
            crate::settings::language_of(&self.config.locale)
        } else {
            own
        }
    }

    /// Lines of picture the settings ask for on this connection.
    fn play_lines(&self, caps: &PlayerCaps) -> u32 {
        let t = self.mobile.get().tube;
        let metered = self.network.lock().connection.metered;
        match if metered {
            t.quality_mobile
        } else {
            t.quality_wifi
        } {
            // As sharp as the screen shows; more only costs data and battery.
            0 if metered => 480,
            0 => caps.screen.clamp(480, 1440),
            n => n,
        }
    }
}

#[uniffi::export]
impl Prism {
    /// The streams of a YouTube video for the player. Adding the video to the downloads right
    /// after doesn't read the page again.
    ///
    /// YouTube's addresses work only in the network that asked for them, and for a few hours.
    /// `fresh`: those from before stopped working (the player got an error 403, or
    /// [`Prism::hls_media`] failed), so the page is read again. Try that once and by itself, and
    /// show an error only when it doesn't help either.
    #[uniffi::method(default(fresh = false))]
    pub async fn tube_play(
        self: Arc<Self>,
        video_id: String,
        caps: PlayerCaps,
        fresh: bool,
    ) -> Result<Playback, PrismError> {
        let me = self.clone();
        self.run(async move {
            let page = watch_address(&video_id);
            if fresh {
                me.core.forget_video_page(Some(&page));
            }
            let ctx = prism_video::RequestContext::default();
            let probe =
                tokio::time::timeout(crate::video::PAGE_LIMIT, me.core.probe_video(&page, ctx))
                    .await
                    .map_err(|_| fail("YouTube isn't answering.", Fix::Retry))?
                    .map_err(error_of)?;
            let probe: Probe = serde_json::from_value(probe).map_err(error_of)?;
            let Probe::Video(info) = probe else {
                return Err(fail("The video isn't available.", Fix::None));
            };
            let t = me.mobile.get().tube;
            let language = if t.captions_language.trim().is_empty() {
                me.app_language()
            } else {
                t.captions_language.trim().to_string()
            };
            let mut qualities = if info.is_live {
                Vec::new()
            } else {
                qualities(&info, &caps)
            };
            // The manifests of other kinds (DASH) are nothing an HLS player reads.
            let hls = info
                .formats
                .iter()
                .filter(|f| f.protocol.starts_with("m3u8"))
                .find_map(|f| f.manifest_url.clone());
            let sounds = sounds(&info, &caps);
            if hls.is_none() && qualities.is_empty() && sounds.is_empty() {
                return Err(if info.has_drm {
                    fail(
                        "The video is protected against copying (DRM), so it can't be played here.",
                        Fix::None,
                    )
                } else {
                    fail("This device can't play the video.", Fix::ChooseQuality)
                });
            }
            let notice = (sounds.is_empty())
                .then(|| without_sound(&info, &caps, &mut qualities, hls.is_some()))
                .flatten();
            let captions = captions(&info, &[language.clone(), me.app_language(), "en".into()]);
            let caption = t
                .captions
                .then(|| {
                    let of = |auto: bool| {
                        captions
                            .iter()
                            .position(|c| c.auto == auto && same_language(&c.language, &language))
                    };
                    of(false).or_else(|| t.auto_captions.then(|| of(true)).flatten())
                })
                .flatten()
                .map(|i| i as u32);
            let start = if info.is_live {
                None
            } else {
                let id = info.id.clone();
                me.tube_db(false, move |l| l.resume_position(&id))
                    .await
                    .unwrap_or_default()
            };
            let first = qualities
                .first()
                .map(|q| q.video.url.as_str())
                .or(sounds.first().map(|s| s.audio.url.as_str()))
                .or(hls.as_deref());
            Ok(Playback {
                preferred: preferred(&qualities, me.play_lines(&caps)),
                expires_at: first.and_then(expiry),
                // Not by the host of the streams: their addresses work only for the one who asked
                // for the page.
                proxy: me.core.proxy_url_for(&page),
                headers: info
                    .formats
                    .iter()
                    .find(|f| f.usable)
                    .map(|f| f.http_headers.clone().into_iter().collect())
                    .unwrap_or_default(),
                id: info.id,
                title: info.title,
                live: info.is_live,
                duration: info.duration,
                qualities,
                sounds,
                hls,
                captions,
                caption,
                start,
                notice,
            })
        })
        .await
    }

    /// The lines of an online caption.
    pub async fn caption_cues(self: Arc<Self>, caption: Caption) -> Result<Vec<Cue>, PrismError> {
        let me = self.clone();
        self.run(async move {
            let ask = async {
                let mut b = reqwest::Client::builder().timeout(CAPTION_LIMIT);
                if let Some(p) = me.core.proxy_url_for(&caption.url) {
                    b = b.proxy(reqwest::Proxy::all(p)?);
                }
                let mut r = b
                    .build()?
                    .get(&caption.url)
                    .send()
                    .await?
                    .error_for_status()?;
                let mut data = Vec::new();
                while let Some(part) = r.chunk().await? {
                    anyhow::ensure!(data.len() + part.len() <= CAPTION_SIZE, "too long");
                    data.extend_from_slice(&part);
                }
                anyhow::Ok(String::from_utf8_lossy(&data).into_owned())
            };
            let text = ask.await.map_err(|e| {
                tracing::info!("captions didn't load: {e:#}");
                PrismError::Failed {
                    text: Text::new("The captions didn't load."),
                    detail: Some(crate::diag::redact(&format!("{e:#}"))),
                    fix: Fix::Retry,
                }
            })?;
            let found = cues(&text, &caption.ext);
            if found.is_empty() {
                return Err(fail("The captions didn't load.", Fix::Retry));
            }
            Ok(found)
        })
        .await
    }

    /// Subtitle files next to a downloaded video.
    pub async fn subtitle_files(self: Arc<Self>, video_path: String) -> Vec<SubtitleFile> {
        self.blocking(move || {
            let video = PathBuf::from(&video_path);
            let (Some(dir), Some(stem)) = (video.parent(), video.file_stem()) else {
                return Ok(Vec::new());
            };
            let stem = stem.to_string_lossy().into_owned();
            let mut out: Vec<SubtitleFile> = std::fs::read_dir(dir)
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|e| {
                    let path = e.path();
                    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
                    let name = path.file_stem()?.to_string_lossy().into_owned();
                    (matches!(ext.as_str(), "srt" | "vtt" | "ass" | "ssa")
                        && name.starts_with(&stem))
                    .then(|| SubtitleFile {
                        language: file_language(&name, &stem),
                        path: path_text(&path),
                    })
                })
                .collect();
            out.sort_by(|a, b| a.path.cmp(&b.path));
            Ok(out)
        })
        .await
        .unwrap_or_default()
    }

    /// The lines of a subtitle file.
    pub async fn subtitle_cues(self: Arc<Self>, path: String) -> Result<Vec<Cue>, PrismError> {
        let language = self.app_language();
        self.blocking(move || {
            let path = Path::new(&path);
            let size = std::fs::metadata(path).map_err(error_of)?.len();
            if size > CAPTION_SIZE as u64 {
                return Err(fail("The file is too big.", Fix::None));
            }
            let stem = path.file_stem().unwrap_or_default().to_string_lossy();
            let text = decode(&std::fs::read(path).map_err(error_of)?, &stem, &language);
            let ext = path
                .extension()
                .map(|e| e.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            let found = cues(&text, &ext);
            if found.is_empty() {
                return Err(fail("There are no subtitles in this file.", Fix::None));
            }
            Ok(found)
        })
        .await
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn format(id: &str, kind: FormatKind, h: u32, codec: &str, tbr: f64) -> Format {
        Format {
            format_id: id.into(),
            ext: if codec.starts_with("avc") || codec.starts_with("mp4a") {
                "mp4".into()
            } else {
                "webm".into()
            },
            kind,
            vcodec: (kind != FormatKind::Audio).then(|| codec.to_string()),
            acodec: (kind != FormatKind::Video).then(|| codec.to_string()),
            width: (h > 0).then(|| h * 16 / 9),
            height: (h > 0).then_some(h),
            tbr: Some(tbr),
            protocol: "https".into(),
            url: Some(format!(
                "https://r1.googlevideo.com/videoplayback?expire=1766600000&itag={id}"
            )),
            usable: true,
            ..Default::default()
        }
    }

    fn info() -> VideoInfo {
        use FormatKind::*;
        VideoInfo {
            id: "aqz-KE-bpKQ".into(),
            formats: vec![
                format("18", Muxed, 360, "avc1.42001E", 500.0),
                format("134", Video, 360, "avc1.4d401e", 300.0),
                format("137", Video, 1080, "avc1.640028", 4000.0),
                format("248", Video, 1080, "vp9", 2500.0),
                format("399", Video, 1080, "av01.0.08M.08", 1800.0),
                format("313", Video, 2160, "vp9", 15000.0),
                format("401", Video, 2160, "av01.0.12M.08", 11000.0),
                format("140", Audio, 0, "mp4a.40.2", 129.0),
                format("251", Audio, 0, "opus", 140.0),
                format("251-drc", Audio, 0, "opus", 141.0),
            ],
            ..Default::default()
        }
    }

    const PHONE: PlayerCaps = PlayerCaps {
        h264: 2160,
        hevc: 2160,
        vp9: 2160,
        av1: 0,
        opus: true,
        hdr: false,
        screen: 1080,
    };

    #[test]
    fn the_device_gets_only_what_it_plays() {
        let q = qualities(&info(), &PHONE);
        let of = |h: u32| q.iter().find(|q| q.lines == h).unwrap();
        assert_eq!(
            q.iter().map(|q| q.lines).collect::<Vec<_>>(),
            [2160, 1080, 360]
        );
        assert_eq!(of(1080).video.codec, "vp9");
        assert!(!of(360).with_sound);
        // An iPhone: no VP9, no Opus.
        let iphone = PlayerCaps {
            vp9: 0,
            opus: false,
            ..PHONE
        };
        let q = qualities(&info(), &iphone);
        assert_eq!(q[0].lines, 1080);
        assert_eq!(q[0].video.codec, "avc1.640028");
        assert_eq!(q[0].video.mime, "video/mp4");
        let s = sounds(&info(), &iphone);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].audio.codec, "mp4a.40.2");
        assert_eq!(sounds(&info(), &PHONE)[0].audio.codec, "opus");
    }

    /// The best sound by its data rate, but the phone would play nothing.
    #[test]
    fn surround_sound_is_never_offered() {
        use FormatKind::*;
        let mut info = info();
        for (id, codec) in [
            ("380", "ac-3"),
            ("328", "ec-3"),
            ("5", "dtse"),
            ("6", "mp4a.A6"),
        ] {
            info.formats.push(format(id, Audio, 0, codec, 384.0));
        }
        let mut joined = format("7", Muxed, 720, "avc1.640028", 3000.0);
        joined.acodec = Some("ec-3".into());
        info.formats.push(joined);
        let s = sounds(&info, &PHONE);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].audio.codec, "opus");
        assert!(qualities(&info, &PHONE).iter().all(|q| q.lines != 720));
    }

    /// A program that says `page` like yt-dlp and writes down every run into `runs.txt`.
    pub(crate) fn stand_in(dir: &Path, page: &serde_json::Value) -> PathBuf {
        std::fs::write(dir.join("page.json"), page.to_string()).unwrap();
        #[cfg(windows)]
        let (name, text) = (
            "yt-dlp.cmd",
            "@echo off\r\n\
             if \"%1\"==\"--version\" (echo 2026.12.10& exit /b 0)\r\n\
             echo run>>\"%~dp0runs.txt\"\r\n\
             type \"%~dp0page.json\"\r\n",
        );
        #[cfg(not(windows))]
        let (name, text) = (
            "yt-dlp",
            "#!/bin/sh\n[ \"$1\" = --version ] && echo 2026.12.10 && exit 0\n\
             d=$(dirname \"$0\")\necho run >> \"$d/runs.txt\"\ncat \"$d/page.json\"\n",
        );
        let path = dir.join(name);
        std::fs::write(&path, text).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        path
    }

    /// On a computer Prism would go and download the tools it doesn't find.
    pub(crate) fn no_tools(dir: &Path) {
        let tools = dir.join("data/tools");
        std::fs::create_dir_all(&tools).unwrap();
        for tool in ["deno", "ffmpeg", "ffprobe"] {
            let name = format!("{tool}{}", std::env::consts::EXE_SUFFIX);
            std::fs::write(tools.join(name), "").unwrap();
        }
    }

    /// The whole way from a page to the player: the addresses from before don't work any more, so
    /// they are asked for again. A proxy and only a manifest the player reads come with them.
    #[test]
    fn stopped_addresses_are_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let prism = crate::browser::tests::start(dir.path());
        no_tools(dir.path());
        let stream = |id: &str, protocol: &str, manifest: Option<&str>| {
            serde_json::json!({
                "format_id": id, "ext": "mp4", "protocol": protocol, "manifest_url": manifest,
                "url": format!("https://r1.googlevideo.com/videoplayback?itag={id}"),
                "vcodec": "avc1.640028", "acodec": "none", "width": 1920, "height": 1080,
                "tbr": 4000.0,
            })
        };
        let page = serde_json::json!({
            "id": "aqz-KE-bpKQ", "title": "Film", "extractor": "youtube",
            "extractor_key": "Youtube", "duration": 600,
            "webpage_url": watch_address("aqz-KE-bpKQ"),
            "formats": [
                stream("1", "http_dash_segments", Some("https://manifest.googlevideo.com/a.mpd")),
                stream("2", "m3u8_native", Some("https://manifest.googlevideo.com/a.m3u8")),
                stream("137", "https", None),
            ],
        });
        let ytdlp = stand_in(dir.path(), &page);
        prism
            .core
            .update_settings(&serde_json::json!({
                "video": {"ytdlpPath": ytdlp, "autoUpdate": false},
                "proxy": {"mode": "socks5", "address": "127.0.0.1:9", "username": "me",
                    "password": "s p"},
            }))
            .unwrap();
        let play = |fresh: bool| {
            let ask = prism.clone().tube_play("aqz-KE-bpKQ".into(), PHONE, fresh);
            let p = prism.handle.block_on(ask).unwrap();
            let runs = std::fs::read_to_string(dir.path().join("runs.txt")).unwrap();
            (p, runs.lines().count())
        };
        let (p, first) = play(false);
        assert_eq!(p.qualities.len(), 1);
        assert_eq!(
            p.hls.as_deref(),
            Some("https://manifest.googlevideo.com/a.m3u8")
        );
        let proxy = p.proxy.unwrap();
        assert!(
            proxy.starts_with("socks5h://me:s%20p@127.0.0.1:9"),
            "{proxy}"
        );
        assert_eq!(
            play(false).1,
            first,
            "the answer from before is good enough"
        );
        assert!(play(true).1 > first, "the page is read again");
        // The addresses work only for the one who asked for the page, so they go its way.
        let proxy_with = |bypass: &str| {
            let patch = serde_json::json!({"proxy": {"bypass": [bypass]}});
            prism.core.update_settings(&patch).unwrap();
            play(false).0.proxy.is_some()
        };
        assert!(!proxy_with("*.youtube.com"));
        assert!(proxy_with("*.googlevideo.com"));
    }

    #[test]
    fn a_video_never_starts_silently() {
        let mute = PlayerCaps {
            opus: false,
            ..PHONE
        };
        let mut info = info();
        info.formats.retain(|f| f.format_id != "140");
        assert!(sounds(&info, &mute).is_empty());
        // The small one with its own sound instead of a silent large one.
        let mut list = qualities(&info, &mute);
        assert!(list.len() > 1);
        assert_eq!(without_sound(&info, &mute, &mut list, false), None);
        assert_eq!(list.len(), 1);
        assert!(list[0].with_sound);
        info.formats.retain(|f| f.format_id != "18");
        let mut list = qualities(&info, &mute);
        let said = without_sound(&info, &mute, &mut list, false).unwrap();
        assert!(said.key.contains("the sound"));
        assert!(!list.is_empty(), "the picture plays");
        assert_eq!(without_sound(&info, &mute, &mut list, true), None);
        assert!(list.is_empty(), "the manifest has a sound");
        // Nothing to hear is nothing to say.
        info.formats.retain(|f| f.kind == FormatKind::Video);
        let mut list = qualities(&info, &mute);
        assert_eq!(without_sound(&info, &mute, &mut list, false), None);
        assert!(!list.is_empty());
    }

    /// Prism asks YouTube a quick question first, and the full one when that takes too long.
    #[test]
    fn there_is_time_for_both_questions() {
        assert!(crate::video::PAGE_LIMIT >= Duration::from_secs(45 + 60));
    }

    #[test]
    fn one_bad_byte_does_not_make_an_old_file() {
        let text = "Příliš žluťoučký kůň úpěl ďábelské ódy";
        let mut bytes = text.as_bytes().to_vec();
        bytes.insert(9, 0xff);
        let read = decode(&bytes, "Film.cs", "cs");
        assert!(read.starts_with("Příliš"), "{read}");
        assert!(read.ends_with("ďábelské ódy"), "{read}");
        // Cut in the middle of the last letter.
        let cut = &text.as_bytes()[..text.len() - 3];
        assert!(decode(cut, "Film", "cs").contains("žluťoučký"));
    }

    #[test]
    fn the_asked_quality_never_costs_more() {
        let q = qualities(&info(), &PHONE);
        assert_eq!(q[preferred(&q, 1080) as usize].lines, 1080);
        assert_eq!(q[preferred(&q, 720) as usize].lines, 360);
        assert_eq!(q[preferred(&q, 144) as usize].lines, 360);
        assert_eq!(preferred(&[], 720), 0);
        assert_eq!(expiry(&q[0].video.url), Some(1_766_600_000_000));
        assert_eq!(
            expiry(
                "https://manifest.googlevideo.com/api/manifest/hls_variant/expire/1766600000/ei/x"
            ),
            Some(1_766_600_000_000)
        );
    }

    #[test]
    fn subtitles_of_all_kinds_are_read() {
        let srt = "1\r\n00:00:01,000 --> 00:00:02,500\r\n<i>Ahoj</i> &amp; vítej\r\n{\\an8}Druhý řádek\r\n\r\n2\r\n00:01:00,000 --> 00:01:01,000\r\nKonec\r\n";
        let c = cues(srt, "srt");
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].text, "Ahoj & vítej\nDruhý řádek");
        assert_eq!((c[0].start_ms, c[0].end_ms), (1000, 2500));
        assert_eq!(c[1].start_ms, 60_000);

        let vtt = "WEBVTT\n\nNOTE hello\n\nintro\n00:01.000 --> 00:02.000 align:start position:0%\n<c.white>One</c><00:00:01.500><c> two</c>\n";
        let c = cues(vtt, "vtt");
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].text, "One two");

        let ass = "[Script Info]\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.50,0:00:03.00,Default,,0,0,0,,{\\i1}Well, yes\\Nno\n";
        let c = cues(ass, "ass");
        assert_eq!(c[0].text, "Well, yes\nno");
        assert_eq!((c[0].start_ms, c[0].end_ms), (1500, 3000));

        // 3 < 4 stays; nonsense gives nothing instead of a crash.
        assert_eq!(clean("3 < 4"), "3 < 4");
        assert!(cues("99999999999999999999:00 --> x\n\n-->\n", "srt").is_empty());
        assert!(cues("{broken", "json3").is_empty());
    }

    /// Only real tags disappear, never what somebody says.
    #[test]
    fn words_in_angle_brackets_stay() {
        for text in [
            "I <3 you",
            "a <b and c",
            "x<y and y>z",
            "<whispers> come here",
            "<3 <3 <3",
            "5 <10> 3",
            "a {\\ b",
            "{note}",
            "<",
            "end <",
            "<ž>",
        ] {
            assert_eq!(clean(text), text);
        }
        for text in [
            "<i>Ahoj</i>",
            "<font color=\"#fff\">Ahoj</font>",
            "<v.loud Anna Nováková>Ahoj",
            "<c.white.bg_black>Ahoj</c>",
            "<00:00:01.500>Ahoj",
            "{\\an8}{\\pos(10,20)}Ahoj",
            "<I>Ahoj</I><br/>",
        ] {
            assert_eq!(clean(text), "Ahoj", "{text}");
        }
        // A broken tag ends with its line; the next one isn't swallowed.
        assert_eq!(clean("<i Ahoj\nDruhý"), "<i Ahoj\nDruhý");
        // Nothing here takes long, whatever is in the file.
        let started = std::time::Instant::now();
        for text in ["<", "<b ", "{\\", "<b<", "<c."] {
            clean(&text.repeat(1_000_000));
        }
        assert!(started.elapsed() < Duration::from_secs(20));
    }

    #[test]
    fn captions_cannot_fill_the_memory() {
        // Millions of empty events, then more lines than anybody reads.
        let empty = format!(r#"{{"events":[{}]}}"#, vec!["{}"; 3_000_000].join(","));
        assert_eq!(json3(&empty), Some(vec![]));
        let line = r#"{"tStartMs":5,"dDurationMs":1e300,"segs":[{"utf8":"a"},{}]}"#;
        let many = format!(
            r#"{{"wireMagic":"x","events":[{}]}}"#,
            vec![line; 60_000].join(",")
        );
        let c = json3(&many).unwrap();
        assert_eq!(c.len(), CUES);
        assert_eq!((c[0].start_ms, c[0].end_ms), (5, u64::MAX));
        // A header without an end makes the lines behind it no slower.
        let head = "Format: ".to_string() + &"a,".repeat(500_000);
        let ass = format!(
            "[Script Info]\n{head}\n{}",
            "Dialogue: 1,2\n".repeat(100_000)
        );
        let started = std::time::Instant::now();
        assert!(cues(&ass, "ass").is_empty());
        assert!(started.elapsed() < Duration::from_secs(20));
    }

    #[test]
    fn scrolling_captions_come_once() {
        let text = r#"{"events":[
            {"tStartMs":0,"dDurationMs":9000,"id":1},
            {"tStartMs":100,"dDurationMs":5000,"wWinId":1,"segs":[{"utf8":"hello"},{"utf8":" there","tOffsetMs":300}]},
            {"tStartMs":2000,"dDurationMs":3000,"wWinId":1,"aAppend":1,"segs":[{"utf8":"\n"}]},
            {"tStartMs":2010,"dDurationMs":4000,"wWinId":1,"segs":[{"utf8":"again"}]}]}"#;
        let c = cues(text, "json3");
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].text, "hello there");
        assert_eq!((c[0].start_ms, c[0].end_ms), (100, 2010));
    }

    #[test]
    fn machine_captions_are_only_the_useful_ones() {
        use prism_video::{SubtitleFormat, SubtitleTrack};
        let track = |lang: &str, auto: bool| SubtitleTrack {
            lang: lang.into(),
            name: None,
            auto,
            formats: vec![SubtitleFormat {
                ext: "json3".into(),
                url: format!("https://www.youtube.com/api/timedtext?lang={lang}"),
                protocol: None,
            }],
        };
        let info = VideoInfo {
            subtitles: vec![
                track("en", false),
                track("de", false),
                track("en-orig", true),
                track("en", true),
                track("cs", true),
                track("sw", true),
            ],
            ..Default::default()
        };
        let c = captions(&info, &["cs".into(), "en".into()]);
        let all: Vec<_> = c.iter().map(|c| (c.language.as_str(), c.auto)).collect();
        assert_eq!(all, [("en", false), ("de", false), ("cs", true)]);
    }

    #[test]
    fn old_czech_subtitles_keep_their_letters() {
        let (bytes, _, _) = encoding_rs::WINDOWS_1250.encode("Příliš žluťoučký kůň");
        assert_eq!(decode(&bytes, "Film", "cs"), "Příliš žluťoučký kůň");
        assert_eq!(file_language("Film.cs", "Film").as_deref(), Some("cs"));
        assert_eq!(file_language("Film", "Film"), None);
    }

    /// The language of the file decides, not the one of the app.
    #[test]
    fn subtitles_in_another_language_keep_their_letters() {
        use encoding_rs::*;
        for (name, page, text) in [
            ("Film.cs", WINDOWS_1250, "Příliš žluťoučký kůň"),
            ("Film.2020.cze.forced", WINDOWS_1250, "Příliš žluťoučký kůň"),
            ("Film (2020) [CZ]", WINDOWS_1250, "Příliš žluťoučký kůň"),
            ("Film.ru", WINDOWS_1251, "Привет, мир"),
            ("Film.fr", WINDOWS_1252, "Où êtes-vous, garçon ?"),
            ("Film.el", WINDOWS_1253, "Καλημέρα κόσμε"),
            ("Film.tr", WINDOWS_1254, "Şu ışığı söndür"),
            ("Film.he", WINDOWS_1255, "שלום עולם"),
            ("Film.lt", WINDOWS_1257, "Ąžuolas ėjo į mišką"),
            ("Film.ja", SHIFT_JIS, "こんにちは世界"),
            ("Film.ko", EUC_KR, "안녕하세요 세계"),
            ("Film.zh-CN", GBK, "你好，世界"),
            ("Film.zh-TW", BIG5, "你好，世界"),
            ("Film.sr-Latn", WINDOWS_1250, "Šta radiš, čoveče"),
        ] {
            let (bytes, _, lost) = page.encode(text);
            assert!(!lost, "{name}");
            for app in ["en", "cs", "ja"] {
                assert_eq!(decode(&bytes, name, app), text, "{name} {app}");
            }
        }
        // A name that is wrong: these bytes are no Japanese, so the app's language has its turn.
        let (bytes, _, _) = WINDOWS_1250.encode("Žluťoučký kůň úpěl ďábelské ódy");
        let text = "Žluťoučký kůň úpěl ďábelské ódy";
        assert_eq!(decode(&bytes, "Film.ja", "cs"), text);
        // The film's own name says nothing about the language.
        for name in [
            "It",
            "Let It Be",
            "Let.It.Be",
            "Let.It.Be.1970",
            "Žluťoučký kůň",
            "",
        ] {
            assert_eq!(decode(&bytes, name, "cs"), text, "{name}");
        }
        assert_eq!(decode("Ahoj ž".as_bytes(), "Film.ru", "ru"), "Ahoj ž");
    }
}
