//! What a yt-dlp download needs to be done differently on a phone.
//!
//! * The app's ffmpeg can't reach the network, and yt-dlp hands two things to it: a part of a
//!   video (`--download-sections`) and streams that are still live. A part is made here instead:
//!   of a stream in pieces (HLS, DASH) yt-dlp downloads only those around the part, any other
//!   stream whole, and [`crate::ffmpeg::postprocess`] cuts the exact part out of them. A live
//!   stream is refused with a clear reason.
//! * yt-dlp gets the page's answer that was read a moment ago ([`crate::reuse`]).
//! * mutagen (GPL) doesn't come with the app; yt-dlp needs it for the cover of Opus and FLAC
//!   files and gives the whole download up without it.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use tokio::sync::mpsc::UnboundedSender;
use tokio_util::sync::CancellationToken;
use url::Url;

use crate::error::{Result, VideoError};
use crate::extras::{self, Extra};
use crate::model::{AudioFormat, Choice, ChoiceKind, OutputOptions, VideoInfo};
use crate::plan::{AcceleratedPlan, StreamRole, StreamSpec, YtDlpJob};
use crate::progress::YtProgress;
use crate::section::Section;
use crate::tools::Tool;

/// The phone's side of a [`YtDlpJob`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PhoneJob {
    /// yt-dlp's own answer for the page (`-J`), read a moment ago.
    pub page: Option<Arc<str>>,
    /// Only a part of the video.
    pub part: Option<Box<Part>>,
    /// The stream is still going on.
    pub live: bool,
}

/// A part of a video, to be cut out of what yt-dlp downloads.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub section: Section,
    pub info: VideoInfo,
    pub choice: Choice,
    pub opts: OutputOptions,
}

/// Changes a computer's `job` into a phone's.
pub(crate) fn prepare(
    mut job: YtDlpJob,
    page: Option<Arc<str>>,
    info: &VideoInfo,
    choice: &Choice,
    opts: &OutputOptions,
) -> YtDlpJob {
    let covers_need_mutagen = job.args.windows(2).any(|w| {
        w[0] == "--audio-format"
            && [AudioFormat::Opus, AudioFormat::Flac]
                .iter()
                .any(|f| w[1] == f.ext())
    });
    if covers_need_mutagen {
        extras::leave_out_of_job(&mut job.args, &[Extra::Cover]);
    }
    // For streams that yt-dlp marks for ffmpeg without a need.
    job.args.extend(["--downloader".into(), "native".into()]);
    let part = job.section.map(|section| {
        Box::new(Part {
            section,
            info: info.clone(),
            choice: choice.clone(),
            opts: opts.clone(),
        })
    });
    job.phone = Some(Box::new(PhoneJob {
        page: page.filter(|p| has_all_it_needs(p, &job.args)),
        part,
        live: info.is_live || info.live_status.as_deref() == Some("is_live"),
    }));
    job
}

/// Some sites are only asked for subtitles when they are wanted, which reading the page didn't
/// say: without any in the answer, yt-dlp has to look itself.
fn has_all_it_needs(page: &str, args: &[String]) -> bool {
    let subtitles = args.iter().any(|a| {
        matches!(
            a.as_str(),
            "--write-subs" | "--write-auto-subs" | "--embed-subs"
        )
    });
    if !subtitles {
        return true;
    }
    let Ok(v) = serde_json::from_str::<Value>(page) else {
        return false;
    };
    ["subtitles", "automatic_captions"]
        .iter()
        .any(|k| v[k].as_object().is_some_and(|o| !o.is_empty()))
}

// ---------------------------------------------------------------------------
// The pieces around a part
// ---------------------------------------------------------------------------

/// Whether the format comes in pieces that can be left out.
fn in_pieces(protocol: &str) -> bool {
    protocol.starts_with("m3u8") || protocol == "http_dash_segments"
}

/// The first and the last piece to download: those that overlap the part, and one more on each
/// side (a piece may not start with a keyframe, and sound and picture aren't cut at the same
/// moment). `times`: each piece's start and end.
fn around(times: &[(f64, f64)], part: Section) -> Option<(usize, usize)> {
    let first = times.iter().position(|(_, end)| *end > part.start)?;
    let last = times.iter().rposition(|(start, _)| *start < part.end)?;
    (first <= last).then(|| (first.saturating_sub(1), (last + 1).min(times.len() - 1)))
}

/// The HLS playlist with only the pieces around the part, and the time at which they start.
/// `None` when it isn't a list of pieces, or the part isn't in it.
fn trim_playlist(playlist: &str, base: &Url, part: Section) -> Option<(String, f64)> {
    struct Piece {
        lines: Vec<String>,
        /// The initialization piece (with its key) and the key in force.
        map: Option<(Option<String>, String)>,
        key: Option<String>,
        /// Counted from the first in the playlist.
        number: u64,
    }
    let absolute = |uri: &str| base.join(uri).map(String::from).ok();
    let (mut pieces, mut times) = (Vec::new(), Vec::new());
    let (mut head, mut lines): (Vec<String>, Vec<String>) = Default::default();
    let (mut map, mut key) = (None, None);
    let (mut sequence, mut number) = (0u64, 0u64);
    let (mut time, mut length) = (0.0, None);
    let (mut range, mut range_end) = (None, 0u64);
    let mut ad = false;
    for line in playlist.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let tag = |name: &str| line.strip_prefix(name);
        if tag("#EXT-X-STREAM-INF").is_some() {
            return None;
        } else if line == "#EXTM3U" || line == "#EXT-X-ENDLIST" {
        } else if let Some(v) = tag("#EXT-X-MEDIA-SEQUENCE:") {
            sequence = v.trim().parse().ok()?;
        } else if let Some(v) = tag("#EXTINF:") {
            let secs = v.split(',').next().unwrap_or_default().trim();
            length = Some(secs.parse::<f64>().ok().filter(|s| *s >= 0.0)?);
            lines.push(line.into());
        } else if let Some(v) = tag("#EXT-X-BYTERANGE:") {
            // The start may be left out: right after the piece before.
            let (len, start) = match v.trim().split_once('@') {
                Some((len, start)) => (len.parse::<u64>().ok()?, start.parse().ok()?),
                None => (v.trim().parse::<u64>().ok()?, range_end),
            };
            range_end = u64::checked_add(start, len)?;
            range = Some(format!("#EXT-X-BYTERANGE:{len}@{start}"));
        } else if tag("#EXT-X-KEY:").is_some() {
            key = Some(with_absolute_uri(line, base)?);
        } else if tag("#EXT-X-MAP:").is_some() {
            map = Some((key.clone(), with_absolute_uri(line, base)?));
        } else if [
            "#EXT-X-VERSION",
            "#EXT-X-TARGETDURATION",
            "#EXT-X-PLAYLIST-TYPE",
        ]
        .iter()
        .any(|t| tag(t).is_some())
        {
            head.push(line.into());
        } else if line.starts_with('#') {
            // Advertisements that yt-dlp leaves out, by the same marks.
            let (anvato, uplynk) = (tag("#ANVATO-SEGMENT-INFO"), tag("#UPLYNK-SEGMENT"));
            if anvato.is_some_and(|l| l.contains("type=ad"))
                || uplynk.is_some_and(|l| l.ends_with(",ad"))
            {
                ad = true;
            } else if anvato.is_some_and(|l| l.contains("type=master"))
                || uplynk.is_some_and(|l| l.ends_with(",segment"))
            {
                ad = false;
            } else {
                lines.push(line.into());
            }
        } else {
            let secs = length.take()?;
            let mut all = std::mem::take(&mut lines);
            all.extend(range.take());
            all.push(absolute(line)?);
            if !ad {
                pieces.push(Piece {
                    lines: all,
                    map: map.clone(),
                    key: key.clone(),
                    number,
                });
                times.push((time, time + secs));
                time += secs;
                // yt-dlp doesn't count an advertisement either.
                number += 1;
            }
        }
    }
    let (first, last) = around(&times, part)?;
    let mut out = vec!["#EXTM3U".to_string()];
    out.extend(head);
    // Pieces encrypted without a start value use their number.
    out.push(format!(
        "#EXT-X-MEDIA-SEQUENCE:{}",
        sequence.checked_add(pieces[first].number)?
    ));
    let mut key = None;
    if let Some((map_key, map)) = &pieces[first].map {
        out.extend(map_key.clone());
        key = map_key.clone();
        out.push(map.clone());
    }
    for p in &pieces[first..=last] {
        // One file can hold only one initialization piece.
        if p.map != pieces[first].map {
            return None;
        }
        if p.key != key {
            out.push(p.key.clone().unwrap_or("#EXT-X-KEY:METHOD=NONE".into()));
            key = p.key.clone();
        }
        out.extend(p.lines.iter().cloned());
    }
    out.push("#EXT-X-ENDLIST".into());
    Some((out.join("\n") + "\n", times[first].0))
}

/// A tag's line with the address in its `URI="…"` made absolute.
fn with_absolute_uri(line: &str, base: &Url) -> Option<String> {
    let Some(at) = line.find("URI=\"").map(|i| i + 5) else {
        return Some(line.into());
    };
    let end = at + line[at..].find('"')?;
    let uri = base.join(&line[at..end]).ok()?;
    Some(format!("{}{uri}{}", &line[..at], &line[end..]))
}

/// Leaves only the pieces around the part in a DASH format's `fragments`; the time at which they
/// start. `None` when their lengths aren't known.
fn trim_fragments(format: &mut Value, part: Section) -> Option<f64> {
    let all = format.get("fragments")?.as_array()?;
    let length = |f: &Value| f.get("duration").and_then(Value::as_f64);
    // The initialization comes first and has no length.
    let head = all.iter().take_while(|f| length(f).is_none()).count();
    let mut time = 0.0;
    let mut times = Vec::new();
    for f in &all[head..] {
        let secs = length(f).filter(|s| *s >= 0.0)?;
        times.push((time, time + secs));
        time += secs;
    }
    let (first, last) = around(&times, part)?;
    let kept: Vec<Value> = [&all[..head], &all[head + first..=head + last]].concat();
    format["fragments"] = kept.into();
    Some(times[first].0)
}

/// Changes the format in yt-dlp's answer so that only the pieces around the part are downloaded.
/// The time at which the download then starts (0: it's the whole stream).
async fn only_around(
    client: &reqwest::Client,
    format: &mut Value,
    stream: &StreamSpec,
    part: Section,
) -> Result<f64> {
    let text = |k: &str| format.get(k).and_then(Value::as_str).unwrap_or_default();
    let protocol = text("protocol").to_string();
    if protocol == "http_dash_segments" {
        return Ok(trim_fragments(format, part).unwrap_or(0.0));
    }
    if !in_pieces(&protocol) || format.get("format_index").is_some_and(|i| !i.is_null()) {
        return Ok(0.0);
    }
    let (playlist, base) = match text("hls_media_playlist_data") {
        "" => {
            let (body, url) = get(client, stream, 32 << 20).await?;
            (String::from_utf8_lossy(&body).into_owned(), url)
        }
        known => {
            let url = Url::parse(text("url")).map_err(|e| VideoError::Other(e.to_string()))?;
            (known.to_string(), url)
        }
    };
    let Some((trimmed, start)) = trim_playlist(&playlist, &base, part) else {
        tracing::warn!("the part's pieces weren't found; downloading the whole stream");
        return Ok(0.0);
    };
    format["hls_media_playlist_data"] = trimmed.into();
    Ok(start)
}

/// A small file of the video (a playlist, its picture), at most `most` bytes. The address it
/// came from in the end is returned too.
async fn get(client: &reqwest::Client, s: &StreamSpec, most: usize) -> Result<(Vec<u8>, Url)> {
    let mut req = client.get(&s.url).timeout(Duration::from_secs(120));
    for (k, v) in &s.headers {
        // The client unpacks only what it asked for itself.
        if !k.eq_ignore_ascii_case("accept-encoding") {
            req = req.header(k, v);
        }
    }
    let mut res = req.send().await?;
    if !res.status().is_success() {
        return Err(VideoError::HttpStatus {
            status: res.status().as_u16(),
            url: res.url().to_string(),
        });
    }
    let url = res.url().clone();
    let mut body = Vec::new();
    while let Some(bytes) = res.chunk().await? {
        if body.len() + bytes.len() > most {
            return Err(VideoError::Other("the file is too big".into()));
        }
        body.extend_from_slice(&bytes);
    }
    Ok((body, url))
}

// ---------------------------------------------------------------------------
// Downloading a part
// ---------------------------------------------------------------------------

/// The start of the work folder's name, next to the video.
const FOLDER: &str = ".prism-part-";

/// What yt-dlp is asked for: every stream of the part in a file of its own.
pub(crate) struct Download {
    pub folder: tempfile::TempDir,
    pub args: Vec<String>,
    /// yt-dlp's answer with only the pieces that are needed. `None`: the address is read.
    pub page: Option<String>,
    plan: AcceleratedPlan,
    /// When each media stream of the plan starts.
    starts: Vec<f64>,
}

fn is_media(s: &StreamSpec) -> bool {
    matches!(
        s.role,
        StreamRole::Video | StreamRole::Audio | StreamRole::Muxed
    )
}

/// Whether the part's streams come in pieces, which only yt-dlp's answer lists.
pub(crate) fn needs_page(part: &Part) -> bool {
    let c = &part.choice;
    [&c.video_format_id, &c.audio_format_id, &c.format_id]
        .into_iter()
        .flatten()
        .filter_map(|id| part.info.formats.iter().find(|f| &f.format_id == id))
        .any(|f| in_pieces(&f.protocol))
}

/// The `choice` for this answer. A page that was read again may not have the same streams: then
/// the nearest quality, as yt-dlp's own `-f` does it (see `plan::format_selector`).
fn choice_in(info: &VideoInfo, choice: &Choice) -> Option<Choice> {
    let has = |id: &Option<String>| {
        id.as_ref()
            .is_none_or(|id| info.formats.iter().any(|f| &f.format_id == id))
    };
    let ids = [
        &choice.video_format_id,
        &choice.audio_format_id,
        &choice.format_id,
    ];
    if ids.into_iter().all(has) {
        return Some(choice.clone());
    }
    let video = choice.kind == ChoiceKind::Video;
    let mut info = info.clone();
    crate::choices::keep_stereo(&mut info.formats);
    let like = crate::choices::compute_choices(&info, choice.container)
        .into_iter()
        .filter(|c| c.kind == choice.kind)
        .filter(|c| !video || choice.height.is_none_or(|h| c.height <= Some(h)))
        .max_by_key(|c| (c.height, c.hdr == choice.hdr))?;
    tracing::warn!("the page has other streams now; taking {}", like.label);
    Some(Choice {
        video_format_id: like.video_format_id,
        audio_format_id: like.audio_format_id,
        format_id: like.format_id,
        ..choice.clone()
    })
}

/// Prepares the download of a part. `page`: yt-dlp's answer, needed when the streams come in
/// pieces (see [`needs_page`]).
pub(crate) async fn prepare_part(
    client: &reqwest::Client,
    job: &YtDlpJob,
    part: &Part,
    page: Option<&str>,
    default_ua: Option<&str>,
) -> Result<Download> {
    let mut page: Option<Value> = page.map(serde_json::from_str).transpose()?;
    // A page that was read again has other links than the one the job was planned with.
    let fresh = match &page {
        Some(p) => match crate::model::parse_probe_json(&p.to_string())? {
            crate::model::Probe::Video(info) => Some(info),
            _ => None,
        },
        None => None,
    };
    let info = fresh.as_deref().unwrap_or(&part.info);
    let gone = || VideoError::ToolFailed {
        tool: Tool::YtDlp,
        code: None,
        message: "Requested format is not available".into(),
    };
    let choice = choice_in(info, &part.choice).ok_or_else(gone)?;
    let mut plan =
        crate::plan::plan_accelerated(info, &choice, &part.opts, &job.context, default_ua, false);
    let mut starts = Vec::new();
    let mut ids = Vec::new();
    for s in plan.streams.iter().filter(|s| is_media(s)) {
        let id = s.format_id.clone().unwrap_or_default();
        let format = page.as_mut().and_then(|p| {
            p.get_mut("formats")?
                .as_array_mut()?
                .iter_mut()
                .find(|f| f["format_id"] == id.as_str())
        });
        starts.push(match format {
            Some(f) => only_around(client, f, s, part.section).await?,
            None => 0.0,
        });
        ids.push(id);
    }
    if ids.is_empty() {
        return Err(gone());
    }
    let dir = &job.output_dir;
    sweep(dir);
    let folder = tempfile::Builder::new().prefix(FOLDER).tempdir_in(dir)?;

    // The picture for the cover; a part without it is still a part.
    for (s, input) in plan.streams.iter().zip(&mut plan.post.inputs) {
        if s.role != StreamRole::Thumbnail {
            continue;
        }
        let at = folder.path().join(&s.file_name);
        match get(client, s, 32 << 20).await {
            Ok((body, _)) => {
                tokio::fs::write(&at, body).await?;
                input.path = Some(at);
            }
            Err(e) => tracing::warn!("the video's picture wasn't downloaded: {e}"),
        }
    }

    // The job's own options, but those that say what to do with the file: that is done here.
    let mut args = Vec::new();
    let mut from = job.args.iter();
    while let Some(a) = from.next() {
        match a.as_str() {
            "-N"
            | "--progress-delta"
            | "--progress-template"
            | "--print"
            | "--color"
            | "--downloader" => {
                args.push(a.clone());
                args.extend(from.next().cloned());
            }
            "--newline" | "--progress" | "--no-mtime" | "--windows-filenames" | "--no-playlist" => {
                args.push(a.clone())
            }
            _ => {}
        }
    }
    let folder_name = folder.path().to_string_lossy();
    for (name, value) in [
        ("-f", ids.join(",").as_str()),
        ("-P", &folder_name),
        ("-o", "part.%(format_id)s.%(ext)s"),
    ] {
        args.extend([name.to_string(), value.to_string()]);
    }
    Ok(Download {
        page: page.map(|p| p.to_string()),
        folder,
        args,
        plan,
        starts,
    })
}

/// Removes work folders that a killed app left in `dir`, a day old or older.
fn sweep(dir: &Path) {
    let Ok(all) = std::fs::read_dir(dir) else {
        return;
    };
    for e in all.flatten() {
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > Duration::from_secs(24 * 3600));
        if old && e.file_name().to_string_lossy().starts_with(FOLDER) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// Cuts the part out of the `files` yt-dlp downloaded (one for each media stream, in order).
pub(crate) async fn cut_part(
    svc: &crate::VideoService,
    download: Download,
    files: Vec<PathBuf>,
    section: Section,
    progress: UnboundedSender<YtProgress>,
    cancel: CancellationToken,
) -> Result<PathBuf> {
    let Download {
        folder,
        plan,
        starts,
        ..
    } = download;
    if files.len() != starts.len() {
        return Err(VideoError::Other(format!(
            "yt-dlp saved {} files instead of {}",
            files.len(),
            starts.len()
        )));
    }
    let mut post = plan.post;
    let audio_only = post.is_audio_only();
    let mut media = files.into_iter().zip(starts);
    for (s, input) in plan.streams.iter().zip(&mut post.inputs) {
        if !is_media(s) {
            continue;
        }
        let Some((file, start)) = media.next() else {
            break;
        };
        input.path = Some(file);
        let offset = (section.start - start).max(0.0);
        if let Some(cut) = &mut post.cut {
            if s.role == StreamRole::Audio && !audio_only {
                cut.audio_offset = offset;
            } else {
                cut.main_offset = offset;
            }
        }
    }
    post.output_path = crate::media::unique_path(post.output_path, |p| p.exists());
    let done = svc.postprocess(&post, Some(progress), cancel).await;
    drop(folder);
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Url {
        Url::parse("https://cdn.example/v/720/list.m3u8?sig=1").unwrap()
    }

    fn trim(playlist: &str, start: f64, end: f64) -> Option<(String, f64)> {
        trim_playlist(playlist, &base(), Section::new(start, end))
    }

    /// Ten pieces of six seconds.
    fn plain() -> String {
        let mut s = "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:6\n#EXT-X-MEDIA-SEQUENCE:5\n"
            .to_string();
        for i in 0..10 {
            s += &format!("#EXTINF:6.000,\n{i}.ts\n");
        }
        s + "#EXT-X-ENDLIST\n"
    }

    #[test]
    fn a_playlist_keeps_the_pieces_around_the_part() {
        // 20–28 s: pieces 3 (18–24) and 4 (24–30), and one more on each side.
        let (list, start) = trim(&plain(), 20.0, 28.0).unwrap();
        assert_eq!(start, 12.0);
        assert_eq!(
            list,
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:6\n#EXT-X-MEDIA-SEQUENCE:7\n\
             #EXTINF:6.000,\nhttps://cdn.example/v/720/2.ts\n\
             #EXTINF:6.000,\nhttps://cdn.example/v/720/3.ts\n\
             #EXTINF:6.000,\nhttps://cdn.example/v/720/4.ts\n\
             #EXTINF:6.000,\nhttps://cdn.example/v/720/5.ts\n#EXT-X-ENDLIST\n"
        );
        let count = |s, e| trim(&plain(), s, e).map(|(l, at)| (l.matches(".ts").count(), at));
        // The start and the end of the video have nothing before and after them.
        assert_eq!(count(0.0, 5.0), Some((2, 0.0)));
        assert_eq!(count(55.0, 60.0), Some((2, 48.0)));
        assert_eq!(count(0.0, 60.0), Some((10, 0.0)));
        // A part's end on a piece's start doesn't need that piece (but gets it as the one after).
        assert_eq!(count(6.0, 12.0), Some((3, 0.0)));
        // Not in the video.
        assert_eq!(count(60.0, 70.0), None);
    }

    #[test]
    fn keys_ranges_and_the_first_piece_stay_right() {
        let list = "#EXTM3U\n#EXT-X-TARGETDURATION:4\n\
            #EXT-X-MAP:URI=\"init.mp4\",BYTERANGE=\"800@0\"\n\
            #EXT-X-KEY:METHOD=AES-128,URI=\"/k/1\",IV=0x01\n\
            #EXTINF:4,\n#EXT-X-BYTERANGE:100@800\nall.mp4\n\
            #EXTINF:4,\n#EXT-X-BYTERANGE:200\nall.mp4\n\
            #EXTINF:4,\n#EXT-X-BYTERANGE:300\nall.mp4\n\
            #EXT-X-KEY:METHOD=AES-128,URI=\"https://keys.example/2\"\n\
            #EXT-X-DISCONTINUITY\n\
            #EXTINF:4,\n#EXT-X-BYTERANGE:400\nall.mp4\n\
            #EXTINF:4,\n#EXT-X-BYTERANGE:500\nall.mp4\n#EXT-X-ENDLIST\n";
        let (out, start) = trim(list, 9.0, 11.0).unwrap();
        assert_eq!(start, 4.0);
        assert_eq!(
            out,
            "#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXT-X-MEDIA-SEQUENCE:1\n\
             #EXT-X-MAP:URI=\"https://cdn.example/v/720/init.mp4\",BYTERANGE=\"800@0\"\n\
             #EXT-X-KEY:METHOD=AES-128,URI=\"https://cdn.example/k/1\",IV=0x01\n\
             #EXTINF:4,\n#EXT-X-BYTERANGE:200@900\nhttps://cdn.example/v/720/all.mp4\n\
             #EXTINF:4,\n#EXT-X-BYTERANGE:300@1100\nhttps://cdn.example/v/720/all.mp4\n\
             #EXT-X-KEY:METHOD=AES-128,URI=\"https://keys.example/2\"\n\
             #EXT-X-DISCONTINUITY\n\
             #EXTINF:4,\n#EXT-X-BYTERANGE:400@1400\nhttps://cdn.example/v/720/all.mp4\n\
             #EXT-X-ENDLIST\n"
        );
        // An initialization that is encrypted itself keeps its key in front.
        let list = "#EXTM3U\n#EXT-X-KEY:METHOD=AES-128,URI=\"k\"\n#EXT-X-MAP:URI=\"i\"\n\
            #EXT-X-KEY:METHOD=NONE\n#EXTINF:4,\na\n#EXTINF:4,\nb\n#EXT-X-ENDLIST\n";
        let (out, _) = trim(list, 5.0, 8.0).unwrap();
        let order: Vec<usize> = ["AES-128", "MAP", "NONE", "/a", "/b"]
            .iter()
            .map(|x| out.find(x).unwrap())
            .collect();
        assert!(order.is_sorted(), "{out}");
    }

    #[test]
    fn what_cant_be_trimmed_is_left_alone() {
        // A list of qualities, not of pieces.
        let master = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\na.m3u8\n";
        assert!(trim(master, 0.0, 5.0).is_none());
        // No lengths, nothing at all, nonsense.
        assert!(trim("#EXTM3U\na.ts\nb.ts\n", 0.0, 5.0).is_none());
        assert!(trim("", 0.0, 5.0).is_none());
        assert!(trim("<html>404</html>", 0.0, 5.0).is_none());
        assert!(trim("#EXTM3U\n#EXTINF:x,\na.ts\n", 0.0, 5.0).is_none());
        // Numbers past the end of what a number can be.
        let most = u64::MAX;
        for line in [
            format!("#EXT-X-BYTERANGE:{most}@{most}"),
            format!("#EXT-X-MEDIA-SEQUENCE:{most}\n#EXTINF:4,\na\n#EXTINF:4,\nb"),
        ] {
            let list = format!("#EXTM3U\n{line}\n#EXTINF:4,\nc\n#EXTINF:4,\nd\n");
            assert!(trim(&list, 11.0, 12.0).is_none(), "{list}");
        }
        // Two initializations in the part.
        let two =
            "#EXTM3U\n#EXT-X-MAP:URI=\"1\"\n#EXTINF:4,\na\n#EXT-X-MAP:URI=\"2\"\n#EXTINF:4,\nb\n";
        assert!(trim(two, 0.0, 8.0).is_none());
    }

    #[test]
    fn advertisements_dont_count() {
        let list = "#EXTM3U\n#EXTINF:4,\na.ts\n#UPLYNK-SEGMENT:1,ad\n#EXTINF:30,\nad.ts\n\
            #UPLYNK-SEGMENT:2,segment\n#EXTINF:4,\nb.ts\n#EXTINF:4,\nc.ts\n#EXTINF:4,\nd.ts\n#EXT-X-ENDLIST\n";
        let (out, start) = trim(list, 9.0, 11.0).unwrap();
        assert_eq!(start, 4.0);
        assert!(!out.contains("ad.ts") && !out.contains("/a.ts"), "{out}");
        assert!(out.contains("#EXT-X-MEDIA-SEQUENCE:1\n"), "{out}");
    }

    #[test]
    fn dash_pieces_around_the_part() {
        let piece = |n: u32| serde_json::json!({"path": format!("{n}.m4s"), "duration": 5.0});
        let mut all = vec![serde_json::json!({"path": "init.mp4"})];
        all.extend((0..8).map(piece));
        let mut f = serde_json::json!({"fragments": all});
        assert_eq!(trim_fragments(&mut f, Section::new(16.0, 19.0)), Some(10.0));
        let names: Vec<&str> = f["fragments"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x["path"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["init.mp4", "2.m4s", "3.m4s", "4.m4s"]);
        // Without lengths the whole stream is downloaded.
        let mut f = serde_json::json!({"fragments": [{"path": "0"}, {"path": "1"}]});
        let before = f.clone();
        assert_eq!(trim_fragments(&mut f, Section::new(1.0, 2.0)), None);
        assert_eq!(f, before);
        let mut f =
            serde_json::json!({"fragments": [{"path": "0", "duration": 4.0}, {"path": "1"}]});
        assert_eq!(trim_fragments(&mut f, Section::new(1.0, 2.0)), None);
    }

    #[test]
    fn a_page_read_again_may_have_other_streams() {
        let info = |formats: &[(&str, u32)]| {
            let formats: Vec<Value> = formats
                .iter()
                .map(|(id, height)| {
                    let sound = *height == 0;
                    serde_json::json!({
                        "format_id": id, "url": format!("https://cdn.example/{id}.m3u8"),
                        "ext": "mp4", "protocol": "m3u8_native",
                        "height": (!sound).then_some(height),
                        "vcodec": if sound { "none" } else { "avc1.42001E" },
                        "acodec": if sound { "mp4a.40.2" } else { "none" },
                    })
                })
                .collect();
            let page = serde_json::json!({
                "id": "1", "title": "T", "webpage_url": "https://example.com/1",
                "extractor": "example", "duration": 60.0, "formats": formats,
            });
            match crate::model::parse_probe_json(&page.to_string()).unwrap() {
                crate::model::Probe::Video(v) => *v,
                _ => unreachable!(),
            }
        };
        let before = info(&[("v1080", 1080), ("v720", 720), ("snd", 0)]);
        let pick = |kind: ChoiceKind, height: Option<u32>| {
            let c = before.choices.iter();
            c.clone()
                .find(|c| c.kind == kind && c.height == height)
                .unwrap()
                .clone()
        };
        let ids = |c: Option<Choice>| c.map(|c| (c.video_format_id, c.audio_format_id));
        let some = |v: &str, a: &str| Some((Some(v.to_string()), Some(a.to_string())));
        let hd = pick(ChoiceKind::Video, Some(720));
        // The same streams: the same choice.
        assert_eq!(choice_in(&before, &hd), Some(hd.clone()));
        // Other names: the same quality, and never the picture without its sound.
        let after = info(&[("1", 1080), ("2", 720), ("3", 480), ("s", 0)]);
        assert_eq!(ids(choice_in(&after, &hd)), some("2", "s"));
        let after = info(&[("v1080", 1080), ("v720", 720), ("s", 0)]);
        assert_eq!(ids(choice_in(&after, &hd)), some("v720", "s"));
        // Nothing of that quality: the one below. Nothing at all: said.
        let after = info(&[("1", 1080), ("3", 480), ("s", 0)]);
        assert_eq!(ids(choice_in(&after, &hd)), some("3", "s"));
        assert_eq!(choice_in(&info(&[("1", 1080), ("s", 0)]), &hd), None);
        let sound = pick(ChoiceKind::Audio, None);
        let after = info(&[("1", 1080), ("s", 0)]);
        let found = choice_in(&after, &sound).unwrap();
        assert_eq!(found.audio_format_id.as_deref(), Some("s"));
        assert_eq!(found.audio_format, sound.audio_format);
        assert_eq!(choice_in(&info(&[]), &sound), None);
    }

    #[test]
    fn subtitles_missing_in_the_answer_are_looked_for() {
        let args = |a: &[&str]| a.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let subs = args(&["--sub-langs", "en", "--write-subs"]);
        assert!(has_all_it_needs("{}", &args(&["-f", "18"])));
        assert!(!has_all_it_needs("{}", &subs));
        assert!(!has_all_it_needs(r#"{"subtitles": {}}"#, &subs));
        assert!(has_all_it_needs(
            r#"{"subtitles": {"en": [{"url": "x"}]}}"#,
            &subs
        ));
        assert!(has_all_it_needs(
            r#"{"subtitles": {}, "automatic_captions": {"en": []}}"#,
            &subs
        ));
    }
}
