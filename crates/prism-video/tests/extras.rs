//! A video or a song is saved even when what comes along with it (its cover, its subtitles, its
//! chapters) can't be used, and anything else that goes wrong is still said, without a second try.
//!
//! The tools run through a [`ToolHost`], so every start is seen: ffmpeg is the computer's own,
//! yt-dlp a stand-in that says and does what the real one was seen to. The tests that need
//! ffmpeg are skipped without one (nothing is downloaded).

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, Once};
use std::time::{Duration, Instant};

use prism_engine::toolhost::{ToolHost, ToolRun, in_app_path, set_tool_host};
use prism_video::ffmpeg::{AudioConversion, Cut, Metadata, PostInput, PostProcess};
use prism_video::media::{MediaProblem, Quality, Target};
use prism_video::tools::which;
use prism_video::*;
use serde_json::{Value, json};
use tokio::sync::mpsc::unbounded_channel;

// ----------------------------------------------------------------- the tools

/// Every start: the tool's name in the test, and its arguments.
static STARTS: Mutex<Vec<(String, Vec<String>)>> = Mutex::new(Vec::new());

/// The runs that made something (not the questions what this ffmpeg can do).
fn runs(tool: &str) -> Vec<Vec<String>> {
    let all = STARTS.lock().unwrap();
    all.iter()
        .filter(|(t, a)| t == tool && a.iter().any(|a| a == "-i" || a == "-P"))
        .map(|(_, a)| a.clone())
        .collect()
}

struct Tools;

impl ToolHost for Tools {
    fn run(&self, run: ToolRun) -> i32 {
        let tool = run.tool.trim_end_matches(".exe").to_string();
        let start = (tool.clone(), run.args.clone());
        STARTS.lock().unwrap().push(start);
        match tool.split_once('.') {
            Some(("yt-dlp", what)) => ytdlp(what, &run),
            _ => ffmpeg(&tool, &run),
        }
    }
}

fn computers(tool: &str) -> PathBuf {
    let name = tool.split('.').next().unwrap();
    which(&format!("{name}{}", std::env::consts::EXE_SUFFIX)).expect("ffmpeg on PATH")
}

/// The computer's ffmpeg. The tool's name says what goes wrong: `ffmpeg.full`.
fn ffmpeg(tool: &str, run: &ToolRun) -> i32 {
    let is = |w: &str| tool.split('.').any(|p| p == w);
    let has = |w: &str| run.args.iter().any(|a| a == w);
    // Only the runs that make the file report how far they are.
    if has("-progress") {
        let say = |m: &str| {
            run.stderr.write(m.as_bytes());
            1
        };
        if is("full") {
            return say("av_interleaved_write_frame(): No space left on device");
        }
        if is("encoder") {
            return say(
                "[enc:libx264 @ 0x1] Error while opening encoder - maybe incorrect parameters such as bit_rate, rate, width or height.",
            );
        }
        if is("midway") {
            // The file is half made.
            std::fs::write(run.args.last().unwrap(), "half").unwrap();
            return say("Conversion failed!");
        }
        // Something about the cover that Prism doesn't know: only a run without it works.
        if is("odd") && has("attached_pic") {
            return say("[mp4 @ 0x1] a message from the next version of ffmpeg");
        }
    }
    if is("hangs") && has("-i") {
        while !run.cancel.is_cancelled() {
            std::thread::sleep(Duration::from_millis(5));
        }
        return 1;
    }
    let mut child = Command::new(computers(tool))
        .args(&run.args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut errors = child.stderr.take().unwrap();
    let to = run.stderr.clone();
    let errors = std::thread::spawn(move || {
        let mut all = Vec::new();
        let _ = errors.read_to_end(&mut all);
        to.write(&all);
    });
    for line in BufReader::new(child.stdout.take().unwrap()).split(b'\n') {
        let mut line = line.unwrap();
        line.push(b'\n');
        run.stdout.write(&line);
    }
    errors.join().unwrap();
    child.wait().unwrap().code().unwrap_or(1)
}

/// yt-dlp 2026.10 as it was seen with a page whose cover is an HTML page: the steps it reports,
/// its errors, its exit code and what it leaves behind. `what` names the steps that fail.
fn ytdlp(what: &str, run: &ToolRun) -> i32 {
    let has = |w: &str| run.args.iter().any(|a| a == w);
    let after = |name: &str| {
        let i = run.args.iter().position(|a| a == name)?;
        run.args.get(i + 1)
    };
    let fails = |w: &str| what.split('.').any(|p| p == w);
    let step = |name: &str, works: bool| {
        let say = |status: &str| {
            let line = json!({"status": status, "postprocessor": name});
            run.stdout.write(format!("PRISMPP {line}\n").as_bytes());
        };
        say("started");
        if works {
            say("finished");
        }
        works
    };
    let error = |m: &str| run.stderr.write(format!("ERROR: {m}\n").as_bytes());

    // Only asked for its version.
    let Some(folder) = after("-P").map(Path::new) else {
        return 0;
    };
    let ext = after("--audio-format").or(after("--merge-output-format"));
    let ext = ext.unwrap();
    let video = folder.join(format!("Clip v1.5.{ext}"));
    let beside = |end: &str| folder.join(format!("Clip v1.5.{end}"));
    let mut code = 0;
    // The first run downloads it, the next ones find it there.
    if !video.exists() {
        run.stdout.write(b"PRISM {\"status\": \"downloading\"}\n");
        std::fs::write(&video, "downloaded").unwrap();
    }
    if has("--embed-subs") || has("--write-subs") {
        std::fs::write(beside("en.srt"), "<html>").unwrap();
    }
    if has("--embed-thumbnail") || has("--write-thumbnail") {
        std::fs::write(beside("webp"), "<html>").unwrap();
    }
    if has("--convert-thumbnails") && !step("ThumbnailsConvertor", !fails("convert")) {
        error("Preprocessing: Conversion failed!");
        error("Preprocessing: Conversion failed!");
        code = 1;
    }
    if !step("Merger", !fails("merger")) {
        error("Postprocessing: Conversion failed!");
        return 1;
    }
    if has("--embed-subs") && !step("EmbedSubtitle", !fails("subs")) {
        error("Postprocessing: Error opening input files: Invalid data found");
        return 1;
    }
    step("Metadata", true);
    if has("--embed-thumbnail") {
        if fails("full") {
            step("EmbedThumbnail", false);
            error("Postprocessing: [Errno 28] No space left on device");
            return 1;
        }
        if !step("EmbedThumbnail", !fails("cover")) {
            std::fs::write(beside(&format!("temp.{ext}")), "half").unwrap();
            run.stderr
                .write(b"WARNING: unable to embed using mutagen\n");
            error("Postprocessing: Unable to embed using ffprobe & ffmpeg; Conversion failed!");
            return 1;
        }
    }
    // It tidies up only when it got this far.
    if !has("--write-thumbnail") {
        let _ = std::fs::remove_file(beside("webp"));
    }
    if !has("--write-subs") {
        let _ = std::fs::remove_file(beside("en.srt"));
    }
    let _ = std::fs::write(&video, "finished");
    let line = json!(video.to_string_lossy());
    run.stdout.write(format!("PRISMFILE {line}\n").as_bytes());
    code
}

// ----------------------------------------------------------------- helpers

/// A computer's service whose ffmpeg and yt-dlp go by these names.
fn service(ffmpeg: &str, ytdlp: &str) -> VideoService {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| set_tool_host(Arc::new(Tools)));
    let opts = VideoOptions {
        ffmpeg_path: Some(in_app_path(ffmpeg)),
        ytdlp_path: Some(in_app_path(ytdlp)),
        phone: false,
        ..Default::default()
    };
    VideoService::new(tempfile::tempdir().unwrap().keep(), opts)
}

fn have_ffmpeg() -> bool {
    let there = ["ffmpeg", "ffprobe"]
        .iter()
        .all(|n| which(&format!("{n}{}", std::env::consts::EXE_SUFFIX)).is_some());
    if !there {
        eprintln!("no ffmpeg on PATH, skipping");
    }
    there
}

fn make(args: &[&str]) {
    let done = Command::new(computers("ffmpeg"))
        .args(["-hide_banner", "-v", "error", "-nostdin", "-y"])
        .args(args)
        .status()
        .unwrap();
    assert!(done.success(), "{args:?}");
}

/// What a video site gives, and covers and subtitles that are none.
struct Media(tempfile::TempDir);

const HTML: &str = "<!DOCTYPE html><html><!-- a page --><body>Not found</body></html>";
const CUES: &str =
    "00:00:00,000 --> 00:00:02,000\nHello\n\n2\n00:00:02,000 --> 00:00:04,000\nBye\n";

impl Media {
    fn new() -> Media {
        let m = Media(tempfile::tempdir().unwrap());
        let picture = "testsrc=size=320x240:rate=25:duration=4";
        let v = m.name("v.mp4");
        make(&[
            "-f", "lavfi", "-i", picture, "-c:v", "libx264", "-pix_fmt", "yuv420p", &v,
        ]);
        let tone = ["-f", "lavfi", "-i", "sine=frequency=440:duration=4", "-c:a"];
        make(&[&tone[..], &["aac", &m.name("a.m4a")]].concat());
        for good in ["good.jpg", "good.png"] {
            let still = [
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=640x360",
                "-frames:v",
                "1",
            ];
            make(&[&still[..], &["-update", "1", &m.name(good)]].concat());
        }
        let webp = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/thumbnail.webp");
        std::fs::copy(webp, m.at("good.webp")).unwrap();
        let read = |n: &str| std::fs::read(m.at(n)).unwrap();
        let write = |n: &str, b: &[u8]| std::fs::write(m.at(n), b).unwrap();
        let (jpg, png, webp) = (read("good.jpg"), read("good.png"), read("good.webp"));

        for html in ["html.jpg", "html.png", "html.webp", "html.srt", "html.vtt"] {
            write(html, HTML.as_bytes());
        }
        for empty in ["empty.png", "empty.jpg", "empty.webp", "empty.srt"] {
            write(empty, b"");
        }
        // Cut before the picture's size, right after it, and in the middle of the picture.
        let size = jpg.windows(2).position(|w| w == [0xff, 0xc0]).unwrap();
        write("cut-early.jpg", &jpg[..size - 40]);
        write("cut-size.jpg", &jpg[..size + 19]);
        write("cut-half.jpg", &jpg[..jpg.len() / 2]);
        write("cut.png", &png[..png.len() / 2]);
        write("cut.webp", &webp[..webp.len() / 2]);
        write("broken.webp", &[&webp[..30], &[0; 3000]].concat());
        // The ending says something else than the contents (or the address had none).
        write("webp-as.jpg", &webp);
        write("png-as.jpg", &png);
        write("jpg-as.webp", &jpg);

        write("good.srt", format!("1\n{CUES}").as_bytes());
        write(
            "good.vtt",
            format!("WEBVTT\n\n{}", CUES.replace(',', ".")).as_bytes(),
        );
        // Written in a code page of its own: ffmpeg can't tell what it says.
        let old = format!("1\n{CUES}")
            .replace("Hello", "\u{1}")
            .replace("Bye", "\u{1}");
        let old: Vec<u8> = old.bytes().map(|b| if b == 1 { 0xe8 } else { b }).collect();
        write("codepage.srt", &old);
        m
    }

    fn at(&self, name: &str) -> PathBuf {
        self.0.path().join(name)
    }

    fn name(&self, name: &str) -> String {
        self.at(name).to_string_lossy().into_owned()
    }

    fn input(&self, role: StreamRole, name: &str) -> PostInput {
        PostInput {
            role,
            file_name: name.into(),
            path: Some(self.at(name)),
            language: (role == StreamRole::Subtitle).then(|| "en".into()),
            ext: name.rsplit('.').next().unwrap().into(),
            ..Default::default()
        }
    }

    fn job(&self, cover: &str, out: &str) -> PostProcess {
        PostProcess {
            inputs: vec![
                self.input(StreamRole::Video, "v.mp4"),
                self.input(StreamRole::Audio, "a.m4a"),
                self.input(StreamRole::Thumbnail, cover),
            ],
            output_path: self.at("out").join(out),
            container: match out.rsplit('.').next().unwrap() {
                "mkv" => Container::Mkv,
                "webm" => Container::Webm,
                _ => Container::Mp4,
            },
            audio_conversion: None,
            metadata: Some(Metadata {
                title: Some("Title".into()),
                ..Default::default()
            }),
            chapters: vec![],
            embed_subtitles: true,
            embed_thumbnail: true,
            embed_chapters: true,
            write_subtitles: false,
            subtitle_format: SubtitleFiles::Original,
            write_thumbnail: false,
            sponsorblock: None,
            duration: Some(4.0),
            delete_inputs: false,
            cut: None,
        }
    }

    fn song(&self, cover: &str, format: AudioFormat) -> PostProcess {
        let mut job = self.job(cover, &format!("song.{}", format.ext()));
        job.inputs.remove(0);
        job.audio_conversion = Some(AudioConversion {
            format,
            bitrate_kbps: None,
            source_codec: Some("mp4a.40.2".into()),
        });
        job
    }

    /// What is in the folder of the finished files.
    fn made(&self) -> Vec<String> {
        names(&self.at("out"))
    }
}

fn names(dir: &Path) -> Vec<String> {
    let all = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let mut all: Vec<String> = all
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    all.sort();
    all
}

fn streams(file: &Path) -> Vec<Value> {
    let out = Command::new(computers("ffprobe"))
        .args(["-v", "error", "-print_format", "json", "-show_streams"])
        .arg("-count_packets")
        .arg(file)
        .output()
        .unwrap();
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    v["streams"].as_array().cloned().unwrap_or_default()
}

/// The names of the streams that aren't the cover, and the cover's name and width.
fn inside(file: &Path) -> (Vec<String>, Option<(String, u64)>) {
    let (mut media, mut cover) = (Vec::new(), None);
    for s in streams(file) {
        let codec = s["codec_name"].as_str().unwrap_or("?").to_string();
        if s["disposition"]["attached_pic"] == 1 {
            assert!(cover.is_none(), "two covers");
            cover = Some((codec, s["width"].as_u64().unwrap()));
        } else {
            media.push(codec);
        }
    }
    (media, cover)
}

async fn save(svc: &VideoService, job: &PostProcess) -> PathBuf {
    let what = &job.inputs.last().unwrap().file_name;
    svc.postprocess(job, None, CancellationToken::new())
        .await
        .unwrap_or_else(|e| panic!("{what} in {}: {e}", job.output_path.display()))
}

/// Covers there is no picture in, and whether ffmpeg has to be asked to find that out.
const BAD_COVERS: [(&str, bool); 12] = [
    ("html.jpg", false),
    ("html.png", false),
    ("html.webp", false),
    ("empty.png", false),
    ("empty.jpg", false),
    ("empty.webp", false),
    ("cut-early.jpg", false),
    ("cut-size.jpg", false),
    ("cut.png", false),
    ("cut.webp", true),
    ("broken.webp", true),
    ("gone.jpg", false),
];

// ----------------------------------------------------------------- the cover

#[tokio::test]
async fn a_video_is_saved_without_a_cover_that_is_no_picture() {
    if !have_ffmpeg() {
        return;
    }
    let m = Media::new();
    let svc = service("ffmpeg.video", "yt-dlp");
    let mut failed = Vec::new();
    for (cover, asked) in BAD_COVERS {
        for out in ["v.mp4", "v.mkv"] {
            let before = runs("ffmpeg.video").len();
            let mut job = m.job(cover, out);
            // Nor is a page saved as a picture next to it.
            job.write_thumbnail = true;
            let done = svc.postprocess(&job, None, CancellationToken::new()).await;
            match done {
                Err(e) => failed.push(format!("{cover} in {out}: {e}")),
                Ok(file) => {
                    let (media, picture) = inside(&file);
                    if media != ["h264", "aac"] || picture.is_some() || m.made() != [out] {
                        let left = m.made();
                        failed.push(format!("{cover} in {out}: {media:?} {picture:?} {left:?}"));
                    }
                    // Put together once, and no try to embed the cover first.
                    let runs = runs("ffmpeg.video").len() - before;
                    if runs != 1 + asked as usize {
                        failed.push(format!("{cover} in {out}: ffmpeg started {runs} times"));
                    }
                }
            }
            let _ = std::fs::remove_dir_all(m.at("out"));
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
    let left = names(m.0.path());
    assert!(!left.iter().any(|n| n.contains(".cover.")), "{left:?}");
}

#[tokio::test]
async fn a_song_is_saved_without_a_cover_that_is_no_picture() {
    if !have_ffmpeg() {
        return;
    }
    let m = Media::new();
    let svc = service("ffmpeg.song", "yt-dlp");
    let mut failed = Vec::new();
    for (format, codec) in [
        (AudioFormat::Mp3, "mp3"),
        (AudioFormat::M4a, "aac"),
        (AudioFormat::Flac, "flac"),
        (AudioFormat::Opus, "opus"),
        (AudioFormat::Wav, "pcm_s16le"),
    ] {
        for (cover, _) in BAD_COVERS {
            let job = m.song(cover, format);
            match svc.postprocess(&job, None, CancellationToken::new()).await {
                Err(e) => failed.push(format!("{cover} in {format:?}: {e}")),
                Ok(file) => assert_eq!(inside(&file), (vec![codec.into()], None), "{cover}"),
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

#[tokio::test]
async fn a_real_cover_is_embedded_whatever_its_name_says() {
    if !have_ffmpeg() {
        return;
    }
    let m = Media::new();
    let svc = service("ffmpeg.real", "yt-dlp");
    let mut failed = Vec::new();
    for (cover, codec, runs_needed) in [
        ("good.jpg", "mjpeg", 1),
        ("good.png", "png", 1),
        ("good.webp", "mjpeg", 2),
        // Half of it is there to see.
        ("cut-half.jpg", "mjpeg", 1),
        ("webp-as.jpg", "mjpeg", 2),
        ("png-as.jpg", "png", 1),
        ("jpg-as.webp", "mjpeg", 1),
    ] {
        let jobs = [
            m.job(cover, "v.mp4"),
            m.job(cover, "v.mkv"),
            m.song(cover, AudioFormat::Mp3),
            m.song(cover, AudioFormat::M4a),
            m.song(cover, AudioFormat::Flac),
        ];
        for mut job in jobs {
            job.write_thumbnail = true;
            let before = runs("ffmpeg.real").len();
            let what = format!("{cover} in {}", job.output_path.display());
            match svc.postprocess(&job, None, CancellationToken::new()).await {
                Err(e) => failed.push(format!("{what}: {e}")),
                Ok(file) => {
                    let picture = inside(&file).1;
                    if picture != Some((codec.into(), 640)) {
                        failed.push(format!("{what}: {picture:?}"));
                        continue;
                    }
                    assert_eq!(runs("ffmpeg.real").len() - before, runs_needed, "{what}");
                    // The same picture next to it, under a name that is true.
                    let ext = if codec == "png" { "png" } else { "jpg" };
                    let beside = file.with_extension(ext);
                    let head = std::fs::read(&beside).unwrap_or_default();
                    let png = head.starts_with(b"\x89PNG");
                    assert_eq!((head.len() > 1000, png), (true, ext == "png"), "{what}");
                }
            }
            let _ = std::fs::remove_dir_all(m.at("out"));
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// What only ffmpeg finds out: the file is made again without the cover, and since it stops
/// before the first picture, nothing is encoded twice.
#[tokio::test]
async fn a_cover_that_ffmpeg_refuses_is_left_out() {
    if !have_ffmpeg() {
        return;
    }
    let m = Media::new();
    let svc = service("ffmpeg.odd", "yt-dlp");
    for part in [false, true] {
        let mut job = m.job("good.jpg", "v.mp4");
        if part {
            job.cut = Some(Cut {
                start: 1.0,
                length: 2.0,
                main_offset: 1.0,
                audio_offset: 1.0,
            });
        }
        let before = runs("ffmpeg.odd").len();
        let file = save(&svc, &job).await;
        assert_eq!(inside(&file), (vec!["h264".into(), "aac".into()], None));
        let tries = runs("ffmpeg.odd").split_off(before);
        let with: Vec<bool> = tries
            .iter()
            .map(|a| a.iter().any(|a| a == "attached_pic"))
            .collect();
        assert_eq!(with, [true, false], "part: {part}");
        assert_eq!(m.made(), ["v.mp4"]);
    }
    let file = save(&svc, &m.song("good.jpg", AudioFormat::Mp3)).await;
    assert_eq!(inside(&file), (vec!["mp3".into()], None));
    // What a killed app left isn't taken for this run's file.
    let left = m.at("out/v.prismtmp.mp4");
    std::fs::write(left, "from the last time").unwrap();
    save(&svc, &m.job("good.jpg", "v.mp4")).await;
}

// ----------------------------------------------------------------- everything else that fails

#[tokio::test]
async fn other_failures_are_said_and_not_tried_again() {
    if !have_ffmpeg() {
        return;
    }
    let m = Media::new();
    std::fs::write(m.at("bad.mp4"), HTML).unwrap();
    for (tool, says) in [
        ("ffmpeg.full", "No space left on device"),
        ("ffmpeg.encoder", "opening encoder"),
        ("ffmpeg.midway", "Conversion failed!"),
        ("ffmpeg.unreadable", "bad.mp4"),
    ] {
        let svc = service(tool, "yt-dlp");
        let mut video = m.job("good.jpg", "v.mp4");
        video.inputs.push(m.input(StreamRole::Subtitle, "good.srt"));
        let mut song = m.song("good.jpg", AudioFormat::Mp3);
        if tool == "ffmpeg.unreadable" {
            video.inputs[0] = m.input(StreamRole::Video, "bad.mp4");
            song.inputs[0] = m.input(StreamRole::Audio, "bad.mp4");
        }
        for (i, job) in [video, song].into_iter().enumerate() {
            let e = svc
                .postprocess(&job, None, CancellationToken::new())
                .await
                .unwrap_err();
            assert!(e.to_string().contains(says), "{tool}: {e}");
            assert_eq!(runs(tool).len(), i + 1, "{tool}");
            assert_eq!(m.made(), Vec::<String>::new(), "{tool}");
        }
    }
}

#[tokio::test]
async fn a_cancel_is_quick_and_the_last_word() {
    if !have_ffmpeg() {
        return;
    }
    let m = Media::new();
    let svc = service("ffmpeg.hangs", "yt-dlp");
    // While a WebP cover is converted, and while the video is put together.
    for (i, cover) in ["good.webp", "good.jpg"].into_iter().enumerate() {
        let cancel = CancellationToken::new();
        let stop = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(200)).await;
            stop.cancel();
        });
        let start = Instant::now();
        let e = svc
            .postprocess(&m.job(cover, "v.mp4"), None, cancel)
            .await
            .unwrap_err();
        assert!(e.is_cancelled(), "{e}");
        assert!(start.elapsed() < Duration::from_secs(2), "{cover}");
        assert_eq!(runs("ffmpeg.hangs").len(), i + 1, "{cover}");
    }
}

// ----------------------------------------------------------------- subtitles and chapters

#[tokio::test]
async fn a_video_is_saved_without_subtitles_that_cant_be_read() {
    if !have_ffmpeg() {
        return;
    }
    let m = Media::new();
    let svc = service("ffmpeg.subs", "yt-dlp");
    let mut failed = Vec::new();
    for (bad, copied) in [
        ("html.srt", false),
        ("html.vtt", false),
        ("empty.srt", false),
        // An MKV takes the bytes as they are.
        ("codepage.srt", true),
    ] {
        for (out, codec) in [("v.mp4", "mov_text"), ("v.mkv", "subrip")] {
            let mut job = m.job("good.jpg", out);
            for s in ["good.srt", bad, "good.vtt"] {
                job.inputs.push(m.input(StreamRole::Subtitle, s));
            }
            match svc.postprocess(&job, None, CancellationToken::new()).await {
                Err(e) => failed.push(format!("{bad} in {out}: {e}")),
                Ok(file) => {
                    // The good ones and the cover are there.
                    let (media, cover) = inside(&file);
                    let last = if out == "v.mkv" { "webvtt" } else { codec };
                    let mut want = vec!["h264", "aac", codec, last];
                    if copied && out == "v.mkv" {
                        want.insert(3, codec);
                    }
                    // ffmpeg 4 (Ubuntu 22.04) puts them into an MP4 as well.
                    let all = ["h264", "aac", codec, codec, last];
                    let right = media == want || (copied && media == all);
                    if !right || cover != Some(("mjpeg".into(), 640)) {
                        failed.push(format!("{bad} in {out}: {media:?} {cover:?}"));
                    }
                    let packets = streams(&file)[0]["nb_read_packets"].clone();
                    assert_eq!(packets, "100", "all of the video is there");
                }
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

#[tokio::test]
async fn chapters_from_nowhere_dont_stop_a_video() {
    if !have_ffmpeg() {
        return;
    }
    let m = Media::new();
    let svc = service("ffmpeg.chapters", "yt-dlp");
    for out in ["v.mkv", "v.mp4"] {
        let mut job = m.job("good.jpg", out);
        // The second one's time is in the wrong unit, the last one's makes no sense at all.
        job.chapters = [(0.0, 2.0), (2.0, 1.8e12), (1e300, 1e301)]
            .map(|(start, end)| Chapter {
                start,
                end,
                title: "Part".into(),
            })
            .into();
        let file = save(&svc, &job).await;
        assert!(inside(&file).1.is_some());
        assert_eq!(runs("ffmpeg.chapters").len(), 1 + (out == "v.mp4") as usize);
    }
}

// ----------------------------------------------------------------- the Tools

#[tokio::test]
async fn a_song_with_a_damaged_cover_is_converted() {
    if !have_ffmpeg() {
        return;
    }
    let m = Media::new();
    let svc = service("ffmpeg.tools", "yt-dlp");
    // An MP3 whose cover is overwritten with a page, and one with a cover that M4A can't have (a
    // GIF: ffmpeg 6 and older put no WebP into an MP3).
    let (gif, one) = (m.name("cover.gif"), m.name("good.jpg"));
    make(&["-i", &one, "-frames:v", "1", &gif]);
    for (cover, name) in [("good.jpg", "damaged.mp3"), ("cover.gif", "gif.mp3")] {
        let picture = "-map 0:a -map 1:v -c:a libmp3lame -c:v copy -disposition:v:0 attached_pic";
        let mut args = vec!["-i".into(), m.name("a.m4a"), "-i".into(), m.name(cover)];
        args.extend(picture.split(' ').map(String::from));
        args.push(m.name(name));
        make(&args.iter().map(String::as_str).collect::<Vec<_>>());
    }
    let mut song = std::fs::read(m.at("damaged.mp3")).unwrap();
    let picture = std::fs::read(m.at("good.jpg")).unwrap();
    let at = song
        .windows(picture.len())
        .position(|w| w == picture)
        .unwrap();
    let page: Vec<u8> = HTML.bytes().cycle().take(picture.len()).collect();
    song[at..at + picture.len()].copy_from_slice(&page);
    std::fs::write(m.at("damaged.mp3"), song).unwrap();

    let quiet = |_: prism_video::media::MediaProgress| {};
    let cancel = CancellationToken::new();
    for (name, target, codec) in [
        ("damaged.mp3", Target::M4a, "aac"),
        ("damaged.mp3", Target::Flac, "flac"),
        ("gif.mp3", Target::M4a, "aac"),
    ] {
        let info = svc.media_inspect(&m.at(name)).await.unwrap();
        let out = m.at(&format!("{name}.{}", target.ext()));
        let made = svc
            .media_convert(&info, target, Quality::Standard, &out, &quiet, &cancel)
            .await
            .unwrap_or_else(|e| panic!("{name} to {target:?}: {e}"));
        assert_eq!(inside(&made), (vec![codec.into()], None), "{name}");
    }
    // A full disk is still a full disk, at the first try.
    let info = svc.media_inspect(&m.at("gif.mp3")).await.unwrap();
    let full = service("ffmpeg.full.tools", "yt-dlp");
    let e = full
        .media_convert(
            &info,
            Target::M4a,
            Quality::Standard,
            &m.at("full.m4a"),
            &quiet,
            &cancel,
        )
        .await
        .unwrap_err();
    assert_eq!(MediaProblem::of(&e, ""), MediaProblem::NoSpace);
    assert_eq!(runs("ffmpeg.full.tools").len(), 1);
}

// ----------------------------------------------------------------- what yt-dlp makes itself

/// A job for the stand-in, with everything that can come along.
fn ytdlp_job(dir: &Path, audio: bool, change: impl Fn(&mut OutputOptions)) -> YtDlpJob {
    let page = json!({
        "id": "1", "title": "Clip", "webpage_url": "https://example.com/v/1",
        "extractor": "generic", "duration": 4,
        "formats": [{"format_id": "v", "url": "https://example.com/v.m3u8", "ext": "mp4",
                     "vcodec": "avc1.64001e", "acodec": "mp4a.40.2", "height": 240,
                     "protocol": "m3u8_native"}]
    });
    let Probe::Video(info) = model::parse_probe_json(&page.to_string()).unwrap() else {
        panic!("a video");
    };
    let kind = if audio {
        ChoiceKind::Audio
    } else {
        ChoiceKind::Video
    };
    let choice = info.choices.iter().find(|c| c.kind == kind).unwrap();
    let mut opts = OutputOptions {
        output_dir: dir.to_path_buf(),
        embed_thumbnail: true,
        embed_subtitles: true,
        sub_langs: vec!["en".into()],
        audio_format: AudioFormat::Mp3,
        ..Default::default()
    };
    change(&mut opts);
    service("ffmpeg.none", "yt-dlp.none").plan_ytdlp_forced(
        &info,
        choice,
        &opts,
        &RequestContext::default(),
    )
}

async fn download(ytdlp: &str, job: &YtDlpJob) -> Result<PathBuf, VideoError> {
    let svc = service("ffmpeg.none", ytdlp);
    let (tx, _rx) = unbounded_channel();
    svc.run_ytdlp(job, tx, CancellationToken::new()).await
}

#[tokio::test]
async fn yt_dlp_goes_on_without_what_it_cant_embed() {
    let asks = |a: &[String], w: &str| a.iter().any(|a| a == w);
    for (tool, audio, tries) in [
        ("yt-dlp.cover", false, 2),
        ("yt-dlp.cover.convert", true, 2),
        ("yt-dlp.subs", false, 2),
        ("yt-dlp.subs.cover", false, 3),
        // The file was finished in spite of it.
        ("yt-dlp.convert", false, 1),
    ] {
        let dir = tempfile::tempdir().unwrap();
        // A picture of the user's own, from before.
        let own = dir.path().join("Clip v1.5.png");
        std::fs::write(&own, "mine").unwrap();
        let long_ago = std::time::SystemTime::now() - Duration::from_secs(3600);
        let f = std::fs::File::options().write(true).open(&own).unwrap();
        f.set_modified(long_ago).unwrap();
        drop(f);
        let job = ytdlp_job(dir.path(), audio, |_| {});
        assert!(asks(&job.args, "--embed-thumbnail"));
        let ext = if audio { "mp3" } else { "mp4" };
        let video = dir.path().join(format!("Clip v1.5.{ext}"));
        let done = download(tool, &job)
            .await
            .unwrap_or_else(|e| panic!("{tool}: {e}"));
        assert_eq!(done, video);
        assert_eq!(std::fs::read_to_string(&video).unwrap(), "finished");
        // Nothing of what went wrong stays next to it.
        let mut left = vec![format!("Clip v1.5.{ext}"), "Clip v1.5.png".into()];
        left.sort();
        assert_eq!(names(dir.path()), left, "{tool}");
        let runs = runs(tool);
        assert_eq!(runs.len(), tries, "{tool}");
        let last = runs.last().unwrap();
        if tries > 1 {
            let cover = tool.contains("cover");
            assert_eq!(asks(last, "--embed-thumbnail"), !cover, "{tool}");
            assert_eq!(asks(last, "--convert-thumbnails"), !cover, "{tool}");
            assert_eq!(asks(last, "jpg"), !cover, "{tool}");
            assert_eq!(
                asks(last, "--embed-subs"),
                !audio && !tool.contains("subs"),
                "{tool}"
            );
        }
        // Everything else is asked for as before.
        assert!(asks(last, "--embed-metadata") && asks(last, "--no-playlist"));
        assert_eq!(last.last(), runs[0].last());
    }
}

#[tokio::test]
async fn files_that_were_asked_for_stay_next_to_the_video() {
    let dir = tempfile::tempdir().unwrap();
    let job = ytdlp_job(dir.path(), false, |o| {
        o.write_subtitles = true;
        o.write_thumbnail = true;
    });
    download("yt-dlp.subs.cover.kept", &job).await.unwrap();
    assert_eq!(
        names(dir.path()),
        ["Clip v1.5.en.srt", "Clip v1.5.mp4", "Clip v1.5.webp"]
    );
    let last = runs("yt-dlp.subs.cover.kept").pop().unwrap();
    for kept in ["--write-subs", "--sub-langs", "--write-thumbnail"] {
        assert!(last.iter().any(|a| a == kept), "{kept}");
    }
}

#[tokio::test]
async fn yt_dlps_other_errors_are_said_at_once() {
    for (tool, says) in [
        ("yt-dlp.merger", "Postprocessing: Conversion failed!"),
        (
            "yt-dlp.merger.convert",
            "Postprocessing: Conversion failed!",
        ),
        ("yt-dlp.full", "No space left on device"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let job = ytdlp_job(dir.path(), false, |_| {});
        let e = download(tool, &job).await.unwrap_err();
        assert!(e.to_string().contains(says), "{tool}: {e}");
        assert_eq!(runs(tool).len(), 1, "{tool}");
    }
}

/// The real yt-dlp against a server on this computer: the same as with the stand-in.
#[tokio::test]
#[ignore = "needs yt-dlp on PATH"]
async fn the_real_yt_dlp_saves_a_video_with_a_page_for_a_cover() {
    let exe = |n: &str| which(&format!("{n}{}", std::env::consts::EXE_SUFFIX));
    let (Some(ytdlp), true) = (exe("yt-dlp"), have_ffmpeg()) else {
        panic!("needs yt-dlp and ffmpeg on PATH");
    };
    let m = Media::new();
    let (v, a, clip) = (m.name("v.mp4"), m.name("a.m4a"), m.name("clip.mp4"));
    make(&[
        "-i",
        &v,
        "-i",
        &a,
        "-c",
        "copy",
        "-movflags",
        "+faststart",
        &clip,
    ]);
    let address = serve(m.0.path().to_path_buf()).await;
    let svc = VideoService::new(
        tempfile::tempdir().unwrap().keep(),
        VideoOptions {
            ytdlp_path: Some(ytdlp),
            ffmpeg_path: exe("ffmpeg"),
            phone: false,
            ..Default::default()
        },
    );
    let mut failed = Vec::new();
    for (cover, there, subtitles) in [
        ("good.jpg", true, "good.srt"),
        ("html.jpg", false, "html.srt"),
        ("broken.webp", false, "good.srt"),
        ("empty.png", false, "codepage.srt"),
    ] {
        let page = format!(
            "<html><head><title>Clip</title></head><body>\
             <video poster=\"{address}/{cover}\" src=\"{address}/clip.mp4\">\
             <track kind=\"subtitles\" srclang=\"en\" src=\"{address}/{subtitles}\">\
             </video></body></html>"
        );
        std::fs::write(m.at("page.html"), page).unwrap();
        let url = format!("{address}/page.html");
        let none = RequestContext::default();
        let Probe::Video(info) = svc.probe(&url, &none).await.unwrap() else {
            panic!("a video");
        };
        assert!(info.thumbnail.is_some() && !info.subtitles.is_empty());
        for (format, part) in [
            (None, false),
            (None, true),
            (Some(AudioFormat::Mp3), false),
            (Some(AudioFormat::Mp3), true),
            (Some(AudioFormat::M4a), false),
            (Some(AudioFormat::Flac), false),
            (Some(AudioFormat::Opus), false),
        ] {
            let what = format!("{cover} and {subtitles} in {format:?}, a part: {part}");
            let kind = match format {
                None => ChoiceKind::Video,
                Some(_) => ChoiceKind::Audio,
            };
            let choice = info.choices.iter().find(|c| c.kind == kind).unwrap();
            let choice = Choice {
                audio_format: format,
                // Its own may be more than Opus takes for one channel.
                audio_bitrate_kbps: None,
                ..choice.clone()
            };
            let dir = tempfile::tempdir().unwrap();
            let opts = OutputOptions {
                output_dir: dir.path().to_path_buf(),
                embed_thumbnail: true,
                embed_subtitles: true,
                section: part.then(|| Section::new(1.0, 3.0)),
                ..Default::default()
            };
            let job = svc.plan_ytdlp_forced(&info, &choice, &opts, &none);
            let (tx, _rx) = unbounded_channel();
            match svc.run_ytdlp(&job, tx, CancellationToken::new()).await {
                Err(e) => failed.push(format!("{what}: {e}")),
                Ok(file) => {
                    let (media, picture) = inside(&file);
                    let left = names(dir.path());
                    println!("{what}: {media:?} {picture:?} {left:?}");
                    let text = format.is_none() && !part && subtitles == "good.srt";
                    let want = 1 + usize::from(format.is_none()) + usize::from(text);
                    if media.len() != want
                        || left.len() != 1
                        || there != picture.is_some_and(|(_, w)| w == 640)
                    {
                        failed.push(format!("{what}: not as it should be"));
                    }
                }
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// Serves the files of `dir` on this computer; returns its address.
async fn serve(dir: PathBuf) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        while let Ok((mut c, _)) = listener.accept().await {
            let dir = dir.clone();
            tokio::spawn(async move {
                let mut head = Vec::new();
                let mut buf = [0; 4096];
                while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                    match c.read(&mut buf).await {
                        Ok(n) if n > 0 => head.extend_from_slice(&buf[..n]),
                        _ => return,
                    }
                }
                let head = String::from_utf8_lossy(&head).into_owned();
                let path = head.split_whitespace().nth(1).unwrap_or("/").to_string();
                let name = path.trim_start_matches('/');
                let kind = match name.rsplit('.').next().unwrap() {
                    "html" => "text/html",
                    "mp4" => "video/mp4",
                    _ => "application/octet-stream",
                };
                let body = std::fs::read(dir.join(name)).unwrap_or_default();
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = c.write_all(head.as_bytes()).await;
                let _ = c.write_all(&body).await;
            });
        }
    });
    address
}
