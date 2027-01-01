//! ffmpeg post-processing for the accelerated path: mux video+audio (`-c copy`),
//! embed subtitles / thumbnail / metadata / chapters, and audio-only conversions.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tokio::io::AsyncBufReadExt;
use tokio::sync::mpsc::UnboundedSender;
use tokio_util::sync::CancellationToken;

use crate::error::{Result, VideoError};
use crate::extras::{self, Picture};
use crate::media::h264::{H264, ToTheEnd, Way};
use crate::model::{AudioFormat, Chapter, Container, SubtitleFiles};
use crate::plan::StreamRole;
use crate::process::{self, Spawned};
use crate::progress::{FfmpegProgress, Stage, YtProgress};
use crate::tools::Tool;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PostInput {
    pub role: StreamRole,
    /// Suggested temp file name (matches the corresponding `StreamSpec::file_name`).
    pub file_name: String,
    /// Filled by the core once the stream is downloaded.
    pub path: Option<PathBuf>,
    /// Subtitle language (`en`, `cs` ...).
    pub language: Option<String>,
    /// Subtitle track name (`English`).
    pub name: Option<String>,
    /// Codec as reported by yt-dlp (`mp4a.40.2`, `opus` ...).
    pub codec: Option<String>,
    pub ext: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioConversion {
    pub format: AudioFormat,
    /// Target bitrate for lossy encodes (`None` = format default / VBR best).
    pub bitrate_kbps: Option<u32>,
    /// Source audio codec, used to decide between stream copy and re-encode.
    pub source_codec: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Metadata {
    pub title: Option<String>,
    /// Uploader.
    pub artist: Option<String>,
    /// `YYYYMMDD`.
    pub date: Option<String>,
    /// Webpage URL.
    pub comment: Option<String>,
    /// Trimmed description.
    pub description: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SponsorBlockRequest {
    pub video_id: String,
    pub categories: Vec<String>,
}

/// Everything ffmpeg needs to turn the downloaded streams into the final file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PostProcess {
    pub inputs: Vec<PostInput>,
    pub output_path: PathBuf,
    /// Container for video outputs (ignored for audio conversions).
    pub container: Container,
    /// Set for audio-only outputs.
    pub audio_conversion: Option<AudioConversion>,
    pub metadata: Option<Metadata>,
    pub chapters: Vec<Chapter>,
    pub embed_subtitles: bool,
    pub embed_thumbnail: bool,
    pub embed_chapters: bool,
    /// Keep subtitle files next to the output (`<stem>.<lang>.<ext>`).
    pub write_subtitles: bool,
    /// Format of those files.
    #[serde(default)]
    pub subtitle_format: SubtitleFiles,
    /// Keep the thumbnail next to the output (`<stem>.jpg`).
    pub write_thumbnail: bool,
    /// Fetch SponsorBlock segments and add them as chapters.
    pub sponsorblock: Option<SponsorBlockRequest>,
    /// Seconds; used for progress.
    pub duration: Option<f64>,
    /// Delete the input files after success.
    pub delete_inputs: bool,
    /// Only a part of the video, cut out of the downloaded pieces.
    #[serde(default)]
    pub cut: Option<Cut>,
}

/// A part of the video cut out of streams that were downloaded only around it: each starts on
/// the keyframe before the part, and ffmpeg starts the output on the exact frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Cut {
    /// Seconds into the video where the part starts.
    pub start: f64,
    /// Seconds.
    pub length: f64,
    /// Seconds from the start of the main input (the video, or the audio source of an audio
    /// output) to the part; set by the core once it knows where the pieces start.
    #[serde(default)]
    pub main_offset: f64,
    /// The same for the separate audio input.
    #[serde(default)]
    pub audio_offset: f64,
}

impl PostProcess {
    /// Point every input at `dir/<file_name>`.
    pub fn set_input_dir(&mut self, dir: &Path) {
        for i in &mut self.inputs {
            i.path = Some(dir.join(&i.file_name));
        }
    }

    pub fn input(&self, role: StreamRole) -> Option<&PostInput> {
        self.inputs.iter().find(|i| i.role == role)
    }

    pub fn is_audio_only(&self) -> bool {
        self.audio_conversion.is_some()
    }
}

/// Concrete, already-prepared input files for one ffmpeg run.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FfmpegInputs {
    /// Video (or muxed) stream; for audio conversions, the audio source.
    pub main: PathBuf,
    /// Separate audio stream for video outputs.
    pub audio: Option<PathBuf>,
    /// (path, language, title)
    pub subtitles: Vec<(PathBuf, Option<String>, Option<String>)>,
    /// JPEG/PNG cover image.
    pub thumbnail: Option<PathBuf>,
    /// FFMETADATA file (global metadata and/or chapters).
    pub ffmetadata: Option<PathBuf>,
    /// For a part ([`PostProcess::cut`]): the arguments that encode the video again, so it
    /// starts on the exact frame (see [`cut_encoder`]). Empty: the video is copied.
    pub video_encoder: Vec<String>,
}

// ---------------------------------------------------------------------------
// FFMETADATA
// ---------------------------------------------------------------------------

fn escape_meta(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '=' | ';' | '#' | '\\' | '\n' => {
                out.push('\\');
                out.push(c);
            }
            '\r' => {}
            c => out.push(c),
        }
    }
    out
}

/// The latest time a chapter can have, in milliseconds: an MKV counts them in nanoseconds, and
/// ffmpeg doesn't make one with a time that is too big for that.
const LAST_CHAPTER_MS: f64 = (i64::MAX / 1_000_000) as f64;

/// Generate an FFMETADATA1 document with global tags and chapters.
pub fn ffmetadata(meta: Option<&Metadata>, chapters: &[Chapter]) -> String {
    let mut s = String::from(";FFMETADATA1\n");
    if let Some(m) = meta {
        let tags = [
            ("title", &m.title),
            ("artist", &m.artist),
            ("date", &m.date),
            ("comment", &m.comment),
            ("description", &m.description),
            ("synopsis", &m.description),
        ];
        for (k, v) in tags {
            if let Some(v) = v.as_deref().filter(|v| !v.is_empty()) {
                s.push_str(&format!("{k}={}\n", escape_meta(v)));
            }
        }
    }
    for c in chapters {
        // The times come from the site and may be nonsense.
        let ms = |secs: f64| (secs * 1000.0).round().clamp(0.0, LAST_CHAPTER_MS) as u64;
        let (start, end) = (ms(c.start), ms(c.end));
        if end <= start {
            continue;
        }
        s.push_str("\n[CHAPTER]\nTIMEBASE=1/1000\n");
        s.push_str(&format!("START={start}\nEND={end}\n"));
        // Always write the title line: without it ffmpeg's MP4 chapter track makes an
        // untitled chapter inherit the next chapter's title.
        s.push_str(&format!("title={}\n", escape_meta(&c.title)));
    }
    s
}

/// ISO 639-1 → ISO 639-2/B (what the MP4 muxer expects); 3-letter codes pass through.
pub fn iso639_2(lang: &str) -> String {
    let base = lang
        .split(['-', '_'])
        .next()
        .unwrap_or(lang)
        .to_ascii_lowercase();
    let code = match base.as_str() {
        "en" => "eng",
        "de" => "ger",
        "fr" => "fre",
        "es" => "spa",
        "it" => "ita",
        "pt" => "por",
        "ru" => "rus",
        "ja" => "jpn",
        "ko" => "kor",
        "zh" => "chi",
        "cs" => "cze",
        "sk" => "slo",
        "pl" => "pol",
        "nl" => "dut",
        "sv" => "swe",
        "no" | "nb" | "nn" => "nor",
        "da" => "dan",
        "fi" => "fin",
        "hu" => "hun",
        "tr" => "tur",
        "ar" => "ara",
        "he" | "iw" => "heb",
        "hi" => "hin",
        "uk" => "ukr",
        "el" => "gre",
        "hy" => "arm",
        "ro" => "rum",
        "bg" => "bul",
        "hr" => "hrv",
        "sr" => "srp",
        "vi" => "vie",
        "th" => "tha",
        "id" => "ind",
        "ms" => "may",
        "fa" => "per",
        "lt" => "lit",
        "lv" => "lav",
        "et" => "est",
        "sl" => "slv",
        "ca" => "cat",
        "eu" => "baq",
        "gl" => "glg",
        "bn" => "ben",
        "ta" => "tam",
        "te" => "tel",
        "ur" => "urd",
        "fil" | "tl" => "fil",
        b if b.len() == 3 && b.chars().all(|c| c.is_ascii_alphabetic()) => return b.to_string(),
        _ => "und",
    };
    code.to_string()
}

fn is_aac(codec: Option<&str>) -> bool {
    codec.is_some_and(|c| c.starts_with("mp4a.40") || c == "aac")
}

fn is_opus(codec: Option<&str>) -> bool {
    codec.is_some_and(|c| c.starts_with("opus"))
}

fn s(v: impl Into<String>) -> String {
    v.into()
}

/// Muxer options for every MP4/M4A/MOV file Prism writes. ffmpeg 9.1 stopped defaulting the
/// movie timescale to 1000; on a long file the auto value makes 64-bit edit lists, which
/// Apple's players truncate (audio stops after ~5 min, #241). An ffmpeg older than 5.0 doesn't
/// know the option (and writes 1000 by itself): [`run_ffmpeg`] leaves it out there.
pub(crate) fn mov_flags() -> [String; 4] {
    ["-movie_timescale", "1000", "-movflags", "+faststart"].map(s)
}

/// Whether `ffmpeg`'s MP4 muxer knows `-movie_timescale` (ffmpeg 5.0 and newer). An older one
/// (Ubuntu 22.04 ships 4.4) stops at the unknown option, and writes 1000 by itself anyway.
/// The answer is kept per executable; a failed check isn't kept.
pub(crate) async fn knows_movie_timescale(ffmpeg: &Path) -> bool {
    use std::collections::HashMap;
    use std::sync::{LazyLock, Mutex};
    static KNOWN: LazyLock<Mutex<HashMap<PathBuf, bool>>> = LazyLock::new(Default::default);
    if let Some(known) = KNOWN.lock().ok().and_then(|k| k.get(ffmpeg).copied()) {
        return known;
    }
    let Ok(out) = process::command(ffmpeg)
        .args(["-hide_banner", "-h", "muxer=mp4"])
        .output()
        .await
    else {
        return false;
    };
    let known = muxer_help_knows_movie_timescale(&out.stdout)
        || muxer_help_knows_movie_timescale(&out.stderr);
    if let Ok(mut k) = KNOWN.lock() {
        k.insert(ffmpeg.to_path_buf(), known);
    }
    known
}

pub(crate) fn muxer_help_knows_movie_timescale(help: &[u8]) -> bool {
    String::from_utf8_lossy(help).contains("-movie_timescale")
}

/// yt-dlp's own ffmpeg steps that write an MP4 or M4A (merging, remuxing, metadata, subtitles,
/// SponsorBlock cuts, fixups).
const YTDLP_MP4_STEPS: [&str; 12] = [
    "Merger",
    "VideoRemuxer",
    "ExtractAudio",
    "Metadata",
    "EmbedSubtitle",
    "EmbedThumbnail",
    "ModifyChapters",
    "FixupM3u8",
    "FixupM4a",
    "FixupTimestamp",
    "FixupDuration",
    "FixupDuplicateMoov",
];

/// The yt-dlp arguments that pin the movie timescale of an MP4/M4A yt-dlp writes itself (the
/// fallback path, #241); nothing for a job that writes another format.
pub(crate) fn ytdlp_movie_timescale_args(job_args: &[String]) -> Vec<String> {
    let writes_mp4 = job_args.windows(2).any(|w| {
        matches!(
            (w[0].as_str(), w[1].as_str()),
            ("--merge-output-format", "mp4") | ("--audio-format", "m4a")
        )
    });
    if !writes_mp4 {
        return Vec::new();
    }
    YTDLP_MP4_STEPS
        .iter()
        .flat_map(|step| {
            [
                s("--postprocessor-args"),
                format!("{step}+ffmpeg_o:-movie_timescale 1000"),
            ]
        })
        .collect()
}

/// `args` without `-movie_timescale <n>`, for an ffmpeg that doesn't know the option.
pub(crate) fn without_movie_timescale(args: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len());
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "-movie_timescale" {
            it.next();
        } else {
            out.push(a.clone());
        }
    }
    out
}

/// `-ss <offset> -t <length>` before an input a part is cut out of (nothing for a whole video).
fn cut_input(cut: Option<&Cut>, offset: impl Fn(&Cut) -> f64) -> Vec<String> {
    cut.map(|c| {
        vec![
            s("-ss"),
            format!("{:.3}", offset(c).max(0.0)),
            s("-t"),
            format!("{:.3}", c.length),
        ]
    })
    .unwrap_or_default()
}

/// Whether ffmpeg has to decode and encode pictures or sound for this, not only copy them.
fn recodes(args: &[String]) -> bool {
    // Subtitles are text.
    const LIGHT: [&str; 6] = ["copy", "mov_text", "srt", "subrip", "webvtt", "ass"];
    let codec = |a: &str| a == "-c" || a.starts_with("-c:") || a.starts_with("-codec");
    let mut codecs = args.windows(2).filter(|w| codec(&w[0])).peekable();
    codecs.peek().is_none() || codecs.any(|w| !LIGHT.contains(&w[1].as_str()))
}

/// `args` for at most `threads` threads: for reading each input, the filters, and the result.
fn with_threads(args: &[String], threads: usize) -> Vec<String> {
    let n = threads.to_string();
    if args.iter().any(|a| a == "-threads") {
        return args.to_vec();
    }
    let mut out: Vec<String> = ["-filter_threads", "2", "-filter_complex_threads", "2"]
        .map(s)
        .to_vec();
    let Some((result, before)) = args.split_last() else {
        return Vec::new();
    };
    for a in before {
        if a == "-i" {
            out.extend([s("-threads"), n.clone()]);
        }
        out.push(a.clone());
    }
    out.extend([s("-threads"), n, result.clone()]);
    out
}

fn strs(v: &[String]) -> Vec<&str> {
    v.iter().map(String::as_str).collect()
}

/// Build the ffmpeg command line for `job`. Pure function (unit tested).
pub fn build_ffmpeg_args(job: &PostProcess, inp: &FfmpegInputs, out_tmp: &Path) -> Vec<String> {
    let mut a: Vec<String> = vec![
        s("-hide_banner"),
        s("-nostdin"),
        s("-y"),
        s("-loglevel"),
        s("error"),
        s("-nostats"),
        s("-progress"),
        s("pipe:1"),
    ];
    let mut idx = 0usize;
    let mut add_input = |a: &mut Vec<String>, p: &Path, pre: &[&str]| {
        a.extend(pre.iter().map(|x| x.to_string()));
        a.push(s("-i"));
        a.push(p.to_string_lossy().into_owned());
        idx += 1;
        idx - 1
    };

    let cut = job.cut.as_ref();
    let main_cut = cut_input(cut, |c| c.main_offset);
    let audio_cut = cut_input(cut, |c| c.audio_offset);

    if let Some(conv) = &job.audio_conversion {
        // ---------------- audio-only ----------------
        let src = add_input(&mut a, &inp.main, &strs(&main_cut));
        let thumb_ok = matches!(
            conv.format,
            AudioFormat::Mp3 | AudioFormat::M4a | AudioFormat::Flac
        );
        let thumb = if job.embed_thumbnail && thumb_ok {
            inp.thumbnail.as_ref().map(|t| add_input(&mut a, t, &[]))
        } else {
            None
        };
        let meta = inp
            .ffmetadata
            .as_ref()
            .map(|m| add_input(&mut a, m, &["-f", "ffmetadata"]));
        a.extend([s("-map"), format!("{src}:a:0")]);
        if let Some(t) = thumb {
            a.extend([
                s("-map"),
                format!("{t}:v:0"),
                s("-c:v"),
                s("copy"),
                s("-disposition:v:0"),
                s("attached_pic"),
            ]);
            if conv.format == AudioFormat::Mp3 {
                a.extend([
                    s("-metadata:s:v"),
                    s("title=Album cover"),
                    s("-metadata:s:v"),
                    s("comment=Cover (front)"),
                ]);
            }
        }
        let src_codec = conv.source_codec.as_deref();
        match conv.format {
            AudioFormat::Mp3 => {
                a.extend([s("-c:a"), s("libmp3lame")]);
                match conv.bitrate_kbps {
                    Some(b) => a.extend([s("-b:a"), format!("{b}k")]),
                    None => a.extend([s("-q:a"), s("0")]),
                }
                a.extend([s("-id3v2_version"), s("3")]);
            }
            AudioFormat::M4a => {
                if is_aac(src_codec) && conv.bitrate_kbps.is_none() {
                    a.extend([s("-c:a"), s("copy")]);
                } else {
                    a.extend([
                        s("-c:a"),
                        s("aac"),
                        s("-b:a"),
                        format!("{}k", conv.bitrate_kbps.unwrap_or(256)),
                    ]);
                }
                a.extend(mov_flags());
            }
            AudioFormat::Opus => {
                if is_opus(src_codec) && conv.bitrate_kbps.is_none() {
                    a.extend([s("-c:a"), s("copy")]);
                } else {
                    a.extend([
                        s("-c:a"),
                        s("libopus"),
                        s("-b:a"),
                        format!("{}k", conv.bitrate_kbps.unwrap_or(160)),
                    ]);
                }
            }
            AudioFormat::Flac => a.extend([s("-c:a"), s("flac")]),
            AudioFormat::Wav => a.extend([s("-c:a"), s("pcm_s16le")]),
        }
        push_meta_maps(&mut a, job, meta, conv.format != AudioFormat::Wav);
        let fmt = match conv.format {
            AudioFormat::Mp3 => "mp3",
            AudioFormat::M4a => "ipod",
            AudioFormat::Opus => "opus",
            AudioFormat::Flac => "flac",
            AudioFormat::Wav => "wav",
        };
        a.extend([s("-f"), s(fmt), out_tmp.to_string_lossy().into_owned()]);
        return a;
    }

    // ---------------- video ----------------
    let container = job.container;
    let v = add_input(&mut a, &inp.main, &strs(&main_cut));
    let au = inp
        .audio
        .as_ref()
        .map(|p| add_input(&mut a, p, &strs(&audio_cut)));
    let subs: Vec<(usize, Option<String>, Option<String>)> = if job.embed_subtitles {
        inp.subtitles
            .iter()
            .map(|(p, lang, title)| (add_input(&mut a, p, &[]), lang.clone(), title.clone()))
            .collect()
    } else {
        Vec::new()
    };
    let thumb_input = if job.embed_thumbnail && container == Container::Mp4 {
        inp.thumbnail.as_ref().map(|t| add_input(&mut a, t, &[]))
    } else {
        None
    };
    let meta = inp
        .ffmetadata
        .as_ref()
        .map(|m| add_input(&mut a, m, &["-f", "ffmetadata"]));

    a.extend([s("-map"), format!("{v}:v:0")]);
    match au {
        Some(i) => a.extend([s("-map"), format!("{i}:a:0")]),
        None => a.extend([s("-map"), format!("{v}:a?")]),
    }
    for (i, _, _) in &subs {
        a.extend([s("-map"), format!("{i}:0")]);
    }
    if let Some(t) = thumb_input {
        a.extend([s("-map"), format!("{t}:0")]);
    }
    a.extend([s("-c"), s("copy")]);
    if cut.is_some() {
        // The part starts on the exact frame: its video is encoded again (audio frames last a
        // few milliseconds, so copying them is exact already).
        a.extend(inp.video_encoder.iter().cloned());
    }
    if !subs.is_empty() {
        let codec = match container {
            Container::Mp4 => "mov_text",
            Container::Mkv => "copy",
            Container::Webm => "webvtt",
        };
        a.extend([s("-c:s"), s(codec)]);
        for (k, (_, lang, title)) in subs.iter().enumerate() {
            if let Some(l) = lang {
                a.extend([
                    format!("-metadata:s:s:{k}"),
                    format!("language={}", iso639_2(l)),
                ]);
            }
            if let Some(t) = title {
                a.extend([format!("-metadata:s:s:{k}"), format!("title={t}")]);
            }
        }
    }
    if thumb_input.is_some() {
        a.extend([s("-disposition:v:1"), s("attached_pic")]);
    }
    if job.embed_thumbnail
        && container == Container::Mkv
        && let Some(t) = &inp.thumbnail
    {
        let png = t.extension().is_some_and(|e| e.eq_ignore_ascii_case("png"));
        let (mime, name) = if png {
            ("image/png", "cover.png")
        } else {
            ("image/jpeg", "cover.jpg")
        };
        a.extend([
            s("-attach"),
            t.to_string_lossy().into_owned(),
            s("-metadata:s:t:0"),
            format!("mimetype={mime}"),
            s("-metadata:s:t:0"),
            format!("filename={name}"),
        ]);
    }
    push_meta_maps(&mut a, job, meta, true);
    if container == Container::Mp4 {
        a.extend(mov_flags());
    }
    let fmt = match container {
        Container::Mp4 => "mp4",
        Container::Mkv => "matroska",
        Container::Webm => "webm",
    };
    a.extend([s("-f"), s(fmt), out_tmp.to_string_lossy().into_owned()]);
    a
}

fn push_meta_maps(
    a: &mut Vec<String>,
    job: &PostProcess,
    meta: Option<usize>,
    chapters_supported: bool,
) {
    let want_chapters = job.embed_chapters && chapters_supported && !job.chapters.is_empty();
    match meta {
        Some(m) if job.metadata.is_some() => a.extend([s("-map_metadata"), m.to_string()]),
        _ => {}
    }
    match meta {
        Some(m) if want_chapters => a.extend([s("-map_chapters"), m.to_string()]),
        _ => a.extend([s("-map_chapters"), s("-1")]),
    }
}

// ---------------------------------------------------------------------------
// Running
// ---------------------------------------------------------------------------

fn path_of(input: &PostInput) -> Result<PathBuf> {
    let p = input
        .path
        .clone()
        .ok_or_else(|| VideoError::MissingInput(PathBuf::from(&input.file_name)))?;
    if !p.is_file() {
        return Err(VideoError::MissingInput(p));
    }
    Ok(p)
}

fn with_suffix(output: &Path, suffix: &str) -> PathBuf {
    let stem = output
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    output.with_file_name(format!("{stem}{suffix}"))
}

/// Run ffmpeg with `args`, reporting `-progress` updates, killing it on cancel.
pub(crate) async fn run_ffmpeg(
    ffmpeg: &Path,
    args: &[String],
    duration: Option<f64>,
    stage: Stage,
    progress: Option<&UnboundedSender<YtProgress>>,
    cancel: &CancellationToken,
) -> Result<()> {
    let older;
    let args =
        if args.iter().any(|a| a == "-movie_timescale") && !knows_movie_timescale(ffmpeg).await {
            older = without_movie_timescale(args);
            &older[..]
        } else {
            args
        };
    let mut cmd = process::command(ffmpeg);
    match process::recode_threads().filter(|_| recodes(args)) {
        Some(threads) => {
            cmd.args(with_threads(args, threads));
            cmd.step_back();
        }
        None => {
            cmd.args(args);
        }
    }
    let mut sp = Spawned::spawn(&mut cmd)?;
    let stdout = sp.take_stdout();
    let stderr = sp.take_stderr();
    let err_task = tokio::spawn(async move {
        let mut lines = tokio::io::BufReader::new(stderr).lines();
        let mut tail: Vec<String> = Vec::new();
        while let Ok(Some(l)) = lines.next_line().await {
            if !l.trim().is_empty() {
                tail.push(l);
                if tail.len() > 20 {
                    tail.remove(0);
                }
            }
        }
        tail.join("\n")
    });
    let mut lines = tokio::io::BufReader::new(stdout).lines();
    let mut state = FfmpegProgress::default();
    loop {
        tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                sp.kill_tree().await;
                return Err(VideoError::Cancelled);
            }
            line = lines.next_line() => {
                match line {
                    Ok(Some(l)) => {
                        if state.feed(&l)
                            && let Some(tx) = progress {
                                let _ = tx.send(YtProgress {
                                    stage,
                                    percent: state.percent(duration),
                                    status: Some(if state.ended { "finished".into() } else { "processing".into() }),
                                    postprocessor: Some("ffmpeg".into()),
                                    ..Default::default()
                                });
                            }
                    }
                    _ => break,
                }
            }
        }
    }
    let status = tokio::select! {
            biased;
        _ = cancel.cancelled() => {
            sp.kill_tree().await;
            return Err(VideoError::Cancelled);
        }
        st = sp.wait() => st?,
    };
    let stderr_tail = err_task.await.unwrap_or_default();
    if !status.success() {
        return Err(VideoError::ToolFailed {
            tool: Tool::Ffmpeg,
            code: status.code(),
            message: stderr_tail,
        });
    }
    Ok(())
}

/// The thumbnail as a JPEG or PNG file with the right ending, and whether that is a new file
/// (`false`: it is `src`). Any other picture (WebP) becomes a JPEG. `None`: it is no picture.
///
/// Goes by the contents: the ending comes from the address, which may have none, and what the
/// site sent may be something else entirely.
pub(crate) async fn prepare_thumbnail(
    ffmpeg: &Path,
    src: &Path,
    cancel: &CancellationToken,
) -> Result<Option<(PathBuf, bool)>> {
    let Some(picture) = Picture::of(src) else {
        return Ok(None);
    };
    let ext = src.extension().unwrap_or_default().to_string_lossy();
    if picture.is_named(&ext) {
        return Ok(Some((src.to_path_buf(), false)));
    }
    let out = with_suffix(
        src,
        match picture {
            Picture::Png => ".cover.png",
            Picture::Jpeg | Picture::Other => ".cover.jpg",
        },
    );
    let made = if picture == Picture::Other {
        picture_to_jpeg(ffmpeg, src, &out, cancel).await
    } else {
        tokio::fs::copy(src, &out)
            .await
            .map(|_| ())
            .map_err(Into::into)
    };
    let there = made.is_ok() && Picture::of(&out).is_some();
    if !there {
        let _ = tokio::fs::remove_file(&out).await;
    }
    made.map(|()| there.then_some((out, true)))
}

/// Writes a picture (WebP, AVIF…) as a JPEG.
async fn picture_to_jpeg(
    ffmpeg: &Path,
    src: &Path,
    out: &Path,
    cancel: &CancellationToken,
) -> Result<()> {
    let args = vec![
        s("-hide_banner"),
        s("-nostdin"),
        s("-y"),
        s("-loglevel"),
        s("error"),
        s("-i"),
        src.to_string_lossy().into_owned(),
        s("-frames:v"),
        s("1"),
        s("-update"),
        s("1"),
        s("-q:v"),
        s("2"),
        out.to_string_lossy().into_owned(),
    ];
    run_ffmpeg(ffmpeg, &args, None, Stage::EmbeddingThumbnail, None, cancel).await
}

/// Makes `job`'s file as `out_tmp`. When ffmpeg stops at the cover or at a subtitle, it is made
/// without it (`inputs` then has it no more): that happens before anything is encoded.
#[allow(clippy::too_many_arguments)]
async fn make_file(
    ffmpeg: &Path,
    job: &PostProcess,
    inputs: &mut FfmpegInputs,
    out_tmp: &Path,
    stage: Stage,
    progress: Option<&UnboundedSender<YtProgress>>,
    cancel: &CancellationToken,
) -> Result<()> {
    loop {
        // What a run before this one left isn't this one's work.
        let _ = tokio::fs::remove_file(out_tmp).await;
        let args = build_ffmpeg_args(job, inputs, out_tmp);
        let res = run_ffmpeg(ffmpeg, &args, job.duration, stage, progress, cancel).await;
        match res {
            Err(e) if extras::leave_out(&e, &args, inputs, out_tmp) => {
                tracing::warn!("going on without a cover or subtitles that can't be used: {e}")
            }
            res => return res,
        }
    }
}

/// Copies a subtitle file or the cover next to the video: whole, or not at all.
async fn copy_beside(from: &Path, to: &Path) {
    let copied = tokio::fs::copy(from, to).await;
    if copied.is_ok() && prism_engine::nothing_lost(to).is_err() {
        tracing::warn!("{} isn't saved: the storage is full", to.display());
        let _ = tokio::fs::remove_file(to).await;
    }
}

/// Writes a subtitle file (WebVTT, ASS…) as SubRip.
async fn subtitle_to_srt(
    ffmpeg: &Path,
    src: &Path,
    dest: &Path,
    cancel: &CancellationToken,
) -> Result<()> {
    let args = vec![
        s("-hide_banner"),
        s("-nostdin"),
        s("-y"),
        s("-loglevel"),
        s("error"),
        s("-i"),
        src.to_string_lossy().into_owned(),
        s("-f"),
        s("srt"),
        dest.to_string_lossy().into_owned(),
    ];
    run_ffmpeg(ffmpeg, &args, None, Stage::EmbeddingSubtitles, None, cancel).await
}

/// How a part's video is encoded again so that it starts on the exact frame: with x264 (VP9 for
/// WebM), set for speed at a quality close to the source. With neither in this ffmpeg, nothing:
/// the video is copied and starts on the keyframe just before the part.
pub(crate) async fn cut_encoder(ffmpeg: &Path, container: Container) -> Vec<String> {
    let list = crate::media::encoders(ffmpeg).await;
    let has = |name: &str| {
        list.as_deref()
            .is_some_and(|l| crate::media::has_encoder(l, name))
    };
    let args: &[&str] = match container {
        Container::Webm if has("libvpx-vp9") => &[
            "-c:v:0",
            "libvpx-vp9",
            "-deadline:v:0",
            "realtime",
            "-cpu-used:v:0",
            "8",
            "-row-mt:v:0",
            "1",
            "-crf:v:0",
            "32",
            "-b:v:0",
            "0",
        ],
        Container::Mp4 | Container::Mkv if has("libx264") => &[
            "-c:v:0",
            "libx264",
            "-preset:v:0",
            "veryfast",
            "-crf:v:0",
            "20",
        ],
        _ => &[],
    };
    args.iter().map(|x| x.to_string()).collect()
}

/// How the video of a part (`cut` out of `main`) can be encoded again, in the order to try:
/// [`cut_encoder`], or on a phone each way of its own encoder. Those fail more easily, so there
/// the last one is the copy, which starts on the keyframe before the part.
async fn cut_encoders(
    ffmpeg: &Path,
    ffprobe: Option<&Path>,
    container: Container,
    main: &Path,
    cut: &Cut,
) -> Vec<(Way, Vec<String>)> {
    let first = cut_encoder(ffmpeg, container).await;
    let encoder = match crate::media::encoders(ffmpeg).await {
        Some(list) if first.is_empty() && container != Container::Webm => H264::find(&list),
        _ => None,
    };
    let Some(encoder) = encoder else {
        return vec![(Way::default(), first)];
    };
    let mut info = match ffprobe {
        Some(p) => crate::media::probe::inspect(p, main)
            .await
            .unwrap_or_default(),
        None => Default::default(),
    };
    // The file holds only the pieces around the part, whatever length its header tells.
    let secs = cut.main_offset + cut.length;
    if secs > 0.0 && info.size > 0 {
        info.video_kbps = Some((info.size as f64 * 8.0 / 1000.0 / secs).ceil() as u32);
    }
    cut_ways(encoder, &info)
}

fn cut_ways(encoder: H264, info: &crate::media::MediaInfo) -> Vec<(Way, Vec<String>)> {
    use crate::media::convert::{EVEN, fit_long_side};
    use crate::media::h264::{Look, kbps_for};
    let size = info.width.zip(info.height);
    let mut ways: Vec<_> = encoder
        .ways()
        .into_iter()
        .map(|way| {
            let kbps = kbps_for(Look::High, way.fitted(size), info.fps, info);
            let mut a = way.args("v:0", kbps, info.fps);
            let filter = match way.longest.filter(|_| way.too_big(size)) {
                Some(max) => fit_long_side(max),
                None => s(EVEN),
            };
            a.extend([s("-filter:v:0"), filter]);
            (way, a)
        })
        .collect();
    ways.push((Way::default(), Vec::new()));
    ways
}

/// Full post-processing run. `client` is used for SponsorBlock, `ffprobe` for a part on a phone.
pub(crate) async fn postprocess(
    ffmpeg: &Path,
    ffprobe: Option<&Path>,
    client: &reqwest::Client,
    job: &PostProcess,
    progress: Option<&UnboundedSender<YtProgress>>,
    cancel: &CancellationToken,
) -> Result<PathBuf> {
    let audio_only = job.is_audio_only();
    let main = if audio_only {
        job.input(StreamRole::Audio)
            .or_else(|| job.input(StreamRole::Muxed))
            .or_else(|| job.input(StreamRole::Video))
    } else {
        job.input(StreamRole::Video)
            .or_else(|| job.input(StreamRole::Muxed))
    }
    .ok_or_else(|| VideoError::Other("post-process job has no main input".into()))?;
    let main_path = path_of(main)?;
    let audio_path = if audio_only || main.role == StreamRole::Muxed {
        None
    } else {
        job.input(StreamRole::Audio).map(path_of).transpose()?
    };

    let mut temps: Vec<PathBuf> = Vec::new();

    // Subtitles (optional: a missing subtitle file is skipped, not fatal).
    let subtitles: Vec<(PathBuf, Option<String>, Option<String>)> = job
        .inputs
        .iter()
        .filter(|i| i.role == StreamRole::Subtitle)
        .filter_map(|i| {
            i.path
                .clone()
                .filter(|p| p.is_file())
                .map(|p| (p, i.language.clone(), i.name.clone()))
        })
        .collect();

    // Thumbnail (optional).
    let mut thumbnail = None;
    if (job.embed_thumbnail || job.write_thumbnail)
        && let Some(t) = job
            .input(StreamRole::Thumbnail)
            .and_then(|i| i.path.clone())
            .filter(|p| p.is_file())
    {
        match prepare_thumbnail(ffmpeg, &t, cancel).await {
            Ok(Some((p, converted))) => {
                if converted {
                    temps.push(p.clone());
                }
                thumbnail = Some(p);
            }
            Ok(None) => tracing::warn!("the thumbnail isn't a picture, skipping it"),
            Err(VideoError::Cancelled) => return Err(VideoError::Cancelled),
            Err(e) => tracing::warn!("thumbnail conversion failed, skipping: {e}"),
        }
    }

    // Chapters (+ SponsorBlock).
    let mut chapters = if job.embed_chapters {
        job.chapters.clone()
    } else {
        Vec::new()
    };
    if let Some(sb) = &job.sponsorblock {
        match crate::sponsorblock::fetch_segments(client, &sb.video_id, &sb.categories).await {
            Ok(segs) => {
                chapters = crate::sponsorblock::merge_into_chapters(&chapters, &segs, job.duration)
            }
            Err(e) => tracing::warn!("SponsorBlock lookup failed, continuing without: {e}"),
        }
    }
    let mut job_eff = job.clone();
    job_eff.chapters = chapters;
    if job.sponsorblock.is_some() {
        job_eff.embed_chapters = true;
    }

    let out_dir = job
        .output_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    if !out_dir.as_os_str().is_empty() {
        tokio::fs::create_dir_all(&out_dir).await?;
    }
    let ext = job
        .output_path
        .extension()
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_default();
    let out_tmp = with_suffix(&job.output_path, &format!(".prismtmp.{ext}"));

    let ffmeta =
        if job_eff.metadata.is_some() || (job_eff.embed_chapters && !job_eff.chapters.is_empty()) {
            let p = with_suffix(&job.output_path, ".prismmeta.txt");
            tokio::fs::write(&p, ffmetadata(job_eff.metadata.as_ref(), &job_eff.chapters)).await?;
            temps.push(p.clone());
            Some(p)
        } else {
            None
        };

    let encoders = match &job.cut {
        Some(cut) if !audio_only => {
            cut_encoders(ffmpeg, ffprobe, job.container, &main_path, cut).await
        }
        _ => vec![(Way::default(), Vec::new())],
    };
    let mut inputs = FfmpegInputs {
        main: main_path,
        audio: audio_path,
        subtitles: subtitles
            .iter()
            .filter(|(p, ..)| job.embed_subtitles && extras::has_subtitles(p))
            .cloned()
            .collect(),
        thumbnail: thumbnail.clone(),
        ffmetadata: ffmeta,
        video_encoder: Vec::new(),
    };
    let stage = if job.cut.is_some() {
        Stage::Cutting
    } else if audio_only {
        Stage::ExtractingAudio
    } else {
        Stage::Merging
    };
    let phone = encoders.iter().any(|(w, _)| !w.is_x264());
    let part = job.cut.as_ref().map(|c| (c.main_offset, c.length));
    let mut end = ToTheEnd::new(ffprobe.filter(|_| phone), &inputs.main, part).await;
    let mut res = Ok(());
    for (way, encoder) in encoders {
        inputs.video_encoder = encoder;
        res = make_file(
            ffmpeg,
            &job_eff,
            &mut inputs,
            &out_tmp,
            stage,
            progress,
            cancel,
        )
        .await;
        match &res {
            Err(e) if way.refused(e) => tracing::warn!("{way:?} didn't make the part: {e}"),
            Ok(()) if !end.reached(way, &out_tmp).await => {}
            _ => break,
        }
    }
    // Before it takes the place of anything, and before what it was made of may go.
    let res = res.and_then(|()| Ok(prism_engine::nothing_lost(&out_tmp)?));
    if let Err(e) = res {
        let _ = tokio::fs::remove_file(&out_tmp).await;
        for t in &temps {
            let _ = tokio::fs::remove_file(t).await;
        }
        return Err(e);
    }
    let output = if job.output_path.exists() {
        crate::tools::atomic_replace(&out_tmp, &job.output_path)?;
        job.output_path.clone()
    } else {
        prism_engine::rename_over(&out_tmp, &job.output_path)?
    };

    // Side files.
    if job.write_subtitles {
        for (p, lang, _) in &subtitles {
            let sext = p
                .extension()
                .map(|e| e.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_else(|| "vtt".into());
            let lang = lang.as_deref().unwrap_or("und");
            if job.subtitle_format == SubtitleFiles::Srt && sext != "srt" {
                let dest = with_suffix(&output, &format!(".{lang}.srt"));
                if subtitle_to_srt(ffmpeg, p, &dest, cancel).await.is_ok()
                    && prism_engine::nothing_lost(&dest).is_ok()
                {
                    continue;
                }
                // ffmpeg couldn't read it: the file as the site gave it is better than none.
                let _ = tokio::fs::remove_file(&dest).await;
            }
            let dest = with_suffix(&output, &format!(".{lang}.{sext}"));
            copy_beside(p, &dest).await;
        }
    }
    if job.write_thumbnail
        && let Some(t) = &thumbnail
    {
        let text = t
            .extension()
            .map(|e| e.to_string_lossy().into_owned())
            .unwrap_or_else(|| "jpg".into());
        copy_beside(t, &with_suffix(&output, &format!(".{text}"))).await;
    }

    for t in &temps {
        let _ = tokio::fs::remove_file(t).await;
    }
    if job.delete_inputs {
        for i in &job.inputs {
            if let Some(p) = &i.path
                && p != &output
            {
                let _ = tokio::fs::remove_file(p).await;
            }
        }
    }
    if let Some(tx) = progress {
        let _ = tx.send(YtProgress {
            stage: Stage::Finished,
            percent: Some(100.0),
            filename: Some(output.to_string_lossy().into_owned()),
            ..Default::default()
        });
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// On a phone a conversion leaves half of the cores alone. Copying isn't a conversion.
    #[test]
    fn only_a_conversion_gets_fewer_threads() {
        let args = |t: &str| t.split(' ').map(s).collect::<Vec<_>>();
        for copy in [
            "-y -i a.mp4 -i a.m4a -map 0:v -map 1:a -c copy out.mp4",
            "-i a.mp4 -c:v copy -c:a copy -c:s mov_text out.mp4",
            "-f concat -i list.txt -codec copy out.ts",
        ] {
            assert!(!recodes(&args(copy)), "{copy}");
        }
        for work in [
            "-i a.webm out.mp4",
            "-i a.webm -c:v libx264 -c:a copy out.mp4",
            "-i a.mp4 -vn -c:a libmp3lame out.mp3",
        ] {
            assert!(recodes(&args(work)), "{work}");
        }
        let few = with_threads(
            &args("-y -ss 5 -i a.webm -i b.webm -c:v libx264 out.mp4"),
            4,
        );
        assert_eq!(
            few.join(" "),
            "-filter_threads 2 -filter_complex_threads 2 -y -ss 5 -threads 4 -i a.webm \
             -threads 4 -i b.webm -c:v libx264 -threads 4 out.mp4"
        );
        let own = args("-i a.webm -threads 1 out.mp4");
        assert_eq!(with_threads(&own, 4), own);
    }

    #[test]
    fn movie_timescale_is_dropped_for_an_older_ffmpeg() {
        let args = ["-i", "a.mp4", "-c", "copy"]
            .into_iter()
            .map(s)
            .chain(mov_flags())
            .chain([s("o.mp4")])
            .collect::<Vec<_>>();
        assert_eq!(
            without_movie_timescale(&args),
            [
                "-i",
                "a.mp4",
                "-c",
                "copy",
                "-movflags",
                "+faststart",
                "o.mp4"
            ]
        );
        // ffmpeg 5.0+ lists the option in the muxer's help; 4.4 doesn't.
        assert!(muxer_help_knows_movie_timescale(
            b"  -movie_timescale   <int>   E.......... set movie timescale (from 1 to INT_MAX) (default 0)"
        ));
        assert!(!muxer_help_knows_movie_timescale(
            b"Muxer mp4 [MP4 (MPEG-4 Part 14)]:
  -movflags   <flags>  E.........."
        ));
    }

    #[test]
    fn ytdlp_pins_the_movie_timescale_of_mp4_and_m4a_only() {
        let job = |xs: &[&str]| xs.iter().map(|x| s(*x)).collect::<Vec<_>>();
        let mp4 = ytdlp_movie_timescale_args(&job(&["--merge-output-format", "mp4", "-N", "4"]));
        assert_eq!(mp4.len(), 2 * YTDLP_MP4_STEPS.len());
        assert_eq!(
            &mp4[..2],
            [
                "--postprocessor-args",
                "Merger+ffmpeg_o:-movie_timescale 1000"
            ]
        );
        assert!(mp4.contains(&s("VideoRemuxer+ffmpeg_o:-movie_timescale 1000")));
        assert!(!ytdlp_movie_timescale_args(&job(&["-x", "--audio-format", "m4a"])).is_empty());
        assert!(ytdlp_movie_timescale_args(&job(&["--merge-output-format", "mkv"])).is_empty());
        assert!(ytdlp_movie_timescale_args(&job(&["-x", "--audio-format", "mp3"])).is_empty());
    }
}
