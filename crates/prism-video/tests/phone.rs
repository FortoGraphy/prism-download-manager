//! prism-video as the phone apps use it. The tools run through a [`ToolHost`], the way they do
//! inside the iPhone app, so every start is seen here: ffmpeg is the computer's own, made to
//! look like a phone's (no x264, and a phone's encoder that is x264 behind the scenes), and
//! yt-dlp is a stand-in that counts its starts.
//!
//! The tests that need ffmpeg are skipped without one (nothing is downloaded).

mod common;

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, LazyLock, Mutex, Once};
use std::time::Duration;

use prism_engine::toolhost::{ToolHost, ToolRun, in_app_path, set_tool_host};
use prism_video::ffmpeg::{Cut, PostInput, PostProcess};
use prism_video::media::{MediaProblem, Quality, Target};
use prism_video::tools::which;
use prism_video::*;
use serde_json::{Value, json};
use tokio::sync::mpsc::unbounded_channel;

// ----------------------------------------------------------------- the tools inside the app

/// Every start: the tool's name in the test, and its arguments.
static STARTS: Mutex<Vec<(String, Vec<String>)>> = Mutex::new(Vec::new());
/// What each stand-in yt-dlp does.
static SITES: LazyLock<Mutex<HashMap<String, Site>>> = LazyLock::new(Default::default);

#[derive(Clone, Default)]
struct Site {
    /// The answer for `-J`.
    page: String,
    /// Where the streams' pieces are.
    files: PathBuf,
    /// The links in the answer don't work any more.
    stale: bool,
    /// What it says to YouTube's quick question.
    quick: Quick,
    /// The error for the usual question.
    error: Option<&'static str>,
}

/// What a stand-in yt-dlp says to the question that needs none of YouTube's scripts.
#[derive(Clone, Default)]
enum Quick {
    /// The page, like to any other question.
    #[default]
    Page,
    /// Another answer.
    Other(Value),
    Error(&'static str),
    /// Nothing, until it's stopped.
    Silence,
    /// The page, once this is true.
    Late(Arc<AtomicBool>),
}

fn starts(tool: &str) -> Vec<Vec<String>> {
    let all = STARTS.lock().unwrap();
    all.iter()
        .filter(|(t, _)| t == tool)
        .map(|(_, a)| a.clone())
        .collect()
}

fn app() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        set_tool_host(Arc::new(App));
        // The first service says where the temporary files are.
        VideoService::new(
            home(),
            VideoOptions {
                phone: true,
                ..Default::default()
            },
        );
    });
}

struct App;

impl ToolHost for App {
    fn run(&self, run: ToolRun) -> i32 {
        let tool = run.tool.trim_end_matches(".exe").to_string();
        STARTS
            .lock()
            .unwrap()
            .push((tool.clone(), run.args.clone()));
        if tool.starts_with("yt-dlp") {
            ytdlp(&tool, &run)
        } else {
            ffmpeg_of_a_phone(&tool, &run)
        }
    }
}

fn computers(tool: &str) -> PathBuf {
    let name = tool.split('.').next().unwrap();
    which(&format!("{name}{}", std::env::consts::EXE_SUFFIX)).expect("ffmpeg on PATH")
}

/// The computer's ffmpeg with a phone's encoder in x264's place. The tool's name says which
/// phone, and what goes wrong: `ffmpeg.android.nohigh`.
fn ffmpeg_of_a_phone(tool: &str, run: &ToolRun) -> i32 {
    let encoder = match () {
        _ if tool.contains("android") => "h264_mediacodec",
        _ if tool.contains("ios") => "h264_videotoolbox",
        _ => "none",
    };
    let is = |w: &str| tool.split('.').any(|p| p == w);
    let mut args = Vec::new();
    if is("cutfails") && run.args.iter().any(|a| a == "-progress") {
        return refuse(run, "Conversion failed!");
    }
    if is("mute") && run.args.iter().any(|a| a.starts_with("-stats_enc_post")) {
        return refuse(run, "Internal error, the run was stopped");
    }
    let (mut hardware, mut software) = (false, false);
    let mut given = run.args.iter().peekable();
    while let Some(a) = given.next() {
        let option = a.split(':').next().unwrap_or(a);
        match option {
            "libx264" => return refuse(run, "Unknown encoder 'libx264'"),
            "-codec_name" => {
                given.next();
                software = true;
            }
            "-allow_sw" => {
                given.next();
            }
            "-bitrate_mode" if is("unsteady") => {
                return refuse(
                    run,
                    "[h264_mediacodec @ 0x7b] MediaCodec configure failed, -38",
                );
            }
            "-bitrate_mode" => {
                given.next();
            }
            "-profile" if is("nohigh") => {
                return refuse(
                    run,
                    "[h264_mediacodec @ 0x7b] MediaCodec configure failed, -38",
                );
            }
            "-b" if is("toobig") && a.starts_with("-b:v") => {
                // An encoder that takes 1.6 times what it was given.
                let kbps: f64 = given.next().unwrap().trim_end_matches('k').parse().unwrap();
                args.extend([a.clone(), format!("{}k", (kbps * 1.6) as u32)]);
            }
            "-profile" if is("mf") => {
                given.next();
            }
            _ if a == encoder => {
                hardware = true;
                if is("mf") {
                    args.push("h264_mf".into());
                } else {
                    args.extend(["libx264".into(), "-preset".into(), "ultrafast".into()]);
                }
            }
            _ => args.push(a.clone()),
        }
    }
    if hardware && is("noencoder") {
        return refuse(run, "[h264_mediacodec @ 0x7b] Failed to create encoder");
    }
    if hardware && !software && is("stops") {
        // Ends after the first pictures and calls it a success.
        let at = args.len() - 1;
        args.splice(at..at, ["-frames:v".into(), "5".into()]);
    }
    let mut child = Command::new(computers(tool))
        .args(&args)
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
    let list = args.iter().any(|a| a == "-encoders");
    for line in BufReader::new(child.stdout.take().unwrap()).split(b'\n') {
        let mut line = line.unwrap();
        line.push(b'\n');
        if !(list && String::from_utf8_lossy(&line).contains("264")) {
            run.stdout.write(&line);
        }
    }
    if list {
        run.stdout
            .write(format!(" V....D {encoder}      H.264 (codec h264)\n").as_bytes());
    }
    errors.join().unwrap();
    child.wait().unwrap().code().unwrap_or(1)
}

fn refuse(run: &ToolRun, message: &str) -> i32 {
    run.stderr.write(message.as_bytes());
    1
}

fn after<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    let i = args.iter().position(|a| a == name)?;
    args.get(i + 1).map(String::as_str)
}

/// Stand-ins that were stopped.
static STOPPED: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn is_quick(args: &[String]) -> bool {
    after(args, "--extractor-args") == Some("youtube:player_client=visionos")
}

/// A stand-in yt-dlp: answers `-J` with the test's page, and puts the asked formats of
/// `--load-info-json` together from their pieces like yt-dlp does.
fn ytdlp(tool: &str, run: &ToolRun) -> i32 {
    let site = SITES.lock().unwrap().get(tool).cloned().unwrap_or_default();
    if run.args.iter().any(|a| a == "--version") {
        run.stdout.write(b"2026.12.12\n");
        return 0;
    }
    if run.args.iter().any(|a| a == "-J") {
        let page = match site.quick {
            _ if !is_quick(&run.args) => match site.error {
                Some(error) => return refuse(run, error),
                None => site.page,
            },
            Quick::Page => site.page,
            Quick::Late(now) => {
                while !now.load(Relaxed) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                site.page
            }
            Quick::Other(page) => page.to_string(),
            Quick::Error(error) => return refuse(run, error),
            Quick::Silence => {
                while !run.cancel.is_cancelled() {
                    std::thread::sleep(Duration::from_millis(5));
                }
                STOPPED.lock().unwrap().push(tool.into());
                return 1;
            }
        };
        run.stdout.write(page.as_bytes());
        run.stdout.write(b"\n");
        return 0;
    }
    let page = match after(&run.args, "--load-info-json") {
        Some(file) if site.stale => {
            assert!(Path::new(file).is_file());
            return refuse(
                run,
                "ERROR: unable to download video data: HTTP Error 403: Forbidden",
            );
        }
        Some(file) => std::fs::read_to_string(file).unwrap(),
        None => site.page.clone(),
    };
    let page: Value = serde_json::from_str(&page).unwrap();
    let folder = Path::new(after(&run.args, "-P").unwrap());
    let ids = after(&run.args, "-f").unwrap();
    let ids = ids.split('/').next().unwrap();
    for id in ids.split(',') {
        let Some(f) = page["formats"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["format_id"] == id)
        else {
            return refuse(run, "ERROR: Requested format is not available");
        };
        let name = |u: &str| u.rsplit('/').next().unwrap().to_string();
        let mut body = Vec::new();
        match f["hls_media_playlist_data"].as_str() {
            Some(list) => {
                for u in list.lines().filter(|l| !l.starts_with('#')) {
                    assert!(u.starts_with("http://"), "{u}");
                    body.extend(std::fs::read(site.files.join(name(u))).unwrap());
                }
            }
            None => {
                body = std::fs::read(site.files.join(name(f["url"].as_str().unwrap()))).unwrap()
            }
        }
        let raw = folder.join(format!("{id}.raw"));
        let out = folder.join(format!("part.{id}.mp4"));
        std::fs::write(&raw, body).unwrap();
        // Its FixupM3u8.
        let done = Command::new(computers("ffmpeg"))
            .args(["-v", "error", "-y", "-i"])
            .arg(&raw)
            .args(["-c", "copy", "-f", "mp4"])
            .arg(&out)
            .status()
            .unwrap();
        assert!(done.success());
        run.stdout
            .write(format!("PRISMFILE {}\n", json!(out.to_string_lossy())).as_bytes());
    }
    0
}

// ----------------------------------------------------------------- helpers

fn have_ffmpeg() -> bool {
    let there = ["ffmpeg", "ffprobe"]
        .iter()
        .all(|n| which(&format!("{n}{}", std::env::consts::EXE_SUFFIX)).is_some());
    if !there {
        eprintln!("no ffmpeg on PATH, skipping");
    }
    there
}

/// A folder for the whole test run: the service keeps its temporary files in the first one.
fn home() -> PathBuf {
    static HOME: LazyLock<PathBuf> = LazyLock::new(|| tempfile::tempdir().unwrap().keep());
    HOME.join("tools")
}

fn phone(ffmpeg: &str, ytdlp: &str) -> VideoService {
    app();
    VideoService::new(home(), options(ffmpeg, ytdlp))
}

fn options(ffmpeg: &str, ytdlp: &str) -> VideoOptions {
    VideoOptions {
        ffmpeg_path: Some(in_app_path(ffmpeg)),
        ytdlp_path: Some(in_app_path(ytdlp)),
        phone: true,
        ..Default::default()
    }
}

fn make(args: &[&str]) {
    let done = Command::new(computers("ffmpeg"))
        .args(["-hide_banner", "-v", "error", "-nostdin", "-y"])
        .args(args)
        .status()
        .unwrap();
    assert!(done.success(), "{args:?}");
}

/// Noise that is hard to compress, with a tone.
fn noisy_clip(out: &Path, secs: &str, size: &str) {
    let picture = format!("testsrc2=size={size}:rate=30,noise=alls=30:allf=t");
    make(&[
        "-f",
        "lavfi",
        "-i",
        &picture,
        "-f",
        "lavfi",
        "-i",
        "sine=440:r=48000",
        "-t",
        secs,
        "-c:v",
        "mpeg4",
        "-q:v",
        "4",
        "-c:a",
        "aac",
        "-b:a",
        "128k",
        &out.to_string_lossy(),
    ]);
}

fn ffprobe(file: &Path, what: &str) -> String {
    let out = Command::new(computers("ffprobe"))
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries"])
        .args([what, "-of", "csv=p=0"])
        .arg(file)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn encodes(tool: &str) -> Vec<Vec<String>> {
    let hardware = |a: &Vec<String>| {
        a.iter()
            .any(|x| x == "h264_mediacodec" || x == "h264_videotoolbox")
    };
    starts(tool).into_iter().filter(hardware).collect()
}

fn names(dir: &Path) -> Vec<String> {
    let mut all: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    all.sort();
    all
}

// ----------------------------------------------------------------- the phone's encoder

#[tokio::test]
async fn converts_to_mp4_with_the_phones_encoder() {
    if !have_ffmpeg() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let clip = dir.path().join("clip.avi");
    noisy_clip(&clip, "2", "641x361");
    for (tool, way) in [
        (
            "ffmpeg.android.convert",
            "-c:v h264_mediacodec -profile:v high -b:v",
        ),
        (
            "ffmpeg.ios.convert",
            "-c:v h264_videotoolbox -allow_sw:v 1 -profile:v high -b:v",
        ),
    ] {
        let svc = phone(tool, "yt-dlp.none");
        let info = svc.media_inspect(&clip).await.unwrap();
        assert!(info.targets.contains(&Target::Mp4), "{:?}", info.targets);
        let out = dir.path().join(format!("{tool}.mp4"));
        let done = svc
            .media_convert(
                &info,
                Target::Mp4,
                Quality::Standard,
                &out,
                &|_| {},
                &CancellationToken::new(),
            )
            .await
            .unwrap();
        assert_eq!(
            ffprobe(&done, "stream=codec_name,width,height,pix_fmt"),
            "h264,640,360,yuv420p"
        );
        let runs = encodes(tool);
        assert_eq!(runs.len(), 1);
        assert!(runs[0].join(" ").contains(way), "{:?}", runs[0]);
    }
}

#[tokio::test]
async fn an_encoder_that_refuses_is_asked_in_another_way() {
    if !have_ffmpeg() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let clip = dir.path().join("clip.avi");
    noisy_clip(&clip, "1", "320x240");
    let out = dir.path().join("out.mp4");
    let convert = async |tool: &str| {
        let svc = phone(tool, "yt-dlp.none");
        let info = svc.media_inspect(&clip).await.unwrap();
        svc.media_convert(
            &info,
            Target::Mp4,
            Quality::High,
            &out,
            &|_| {},
            &CancellationToken::new(),
        )
        .await
    };
    // The chip doesn't know the High profile.
    convert("ffmpeg.android.nohigh").await.unwrap();
    assert!(out.is_file());
    let runs = encodes("ffmpeg.android.nohigh");
    assert_eq!(runs.len(), 2);
    assert!(!runs[1].iter().any(|a| a.starts_with("-profile")));
    std::fs::remove_file(&out).unwrap();

    // No encoder works at all: a clear reason, and nothing is left behind.
    let e = convert("ffmpeg.android.noencoder").await.unwrap_err();
    assert!(
        matches!(e, VideoError::Media(MediaProblem::Encoder)),
        "{e:?}"
    );
    let runs = encodes("ffmpeg.android.noencoder");
    assert_eq!(runs.len(), 4);
    for (run, name) in runs[2..]
        .iter()
        .zip(["c2.android.avc.encoder", "OMX.google.h264.encoder"])
    {
        assert_eq!(after(run, "-codec_name:v"), Some(name));
    }
    assert_eq!(names(dir.path()), ["clip.avi"]);
}

#[tokio::test]
async fn an_encoder_that_stops_early_isnt_believed() {
    if !have_ffmpeg() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let clip = dir.path().join("clip.avi");
    noisy_clip(&clip, "4", "640x360");
    let svc = phone("ffmpeg.android.stops", "yt-dlp.none");
    let info = svc.media_inspect(&clip).await.unwrap();
    let cancel = CancellationToken::new();
    let long = |f: &Path| ffprobe(f, "stream=duration").parse::<f64>().unwrap();
    let out = dir.path().join("whole.mp4");
    svc.media_convert(
        &info,
        Target::Mp4,
        Quality::Standard,
        &out,
        &|_| {},
        &cancel,
    )
    .await
    .unwrap();
    assert!(near(long(&out), 4.0), "{}", long(&out));
    let runs = encodes("ffmpeg.android.stops");
    assert_eq!(runs.len(), 3);
    assert!(after(&runs[2], "-codec_name:v").is_some());

    let out = dir.path().join("small.mp4");
    let done = svc
        .media_shrink(&info, info.size / 2, &out, &|_| {}, &cancel)
        .await
        .unwrap();
    assert!(near(long(&done.path), 4.0), "{}", long(&done.path));
    assert_eq!(names(dir.path()), ["clip.avi", "small.mp4", "whole.mp4"]);
}

#[tokio::test]
async fn makes_a_video_smaller_in_one_pass_and_corrects_it() {
    if !have_ffmpeg() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let clip = dir.path().join("clip.avi");
    noisy_clip(&clip, "8", "854x480");
    let limit = 1_500_000;
    assert!(std::fs::metadata(&clip).unwrap().len() > 2 * limit);
    for (tool, again) in [
        ("ffmpeg.android.shrink", false),
        ("ffmpeg.ios.shrink.toobig", true),
        ("ffmpeg.android.shrink.unsteady", false),
    ] {
        let svc = phone(tool, "yt-dlp.none");
        let info = svc.media_inspect(&clip).await.unwrap();
        let retried = Arc::new(Mutex::new(false));
        let r = retried.clone();
        let done = svc
            .media_shrink(
                &info,
                limit,
                &dir.path().join(format!("{tool}.mp4")),
                &move |p| *r.lock().unwrap() |= p.retrying,
                &CancellationToken::new(),
            )
            .await
            .unwrap();
        assert!(done.size <= limit, "{} > {limit}", done.size);
        // Not much smaller than it may be, either.
        assert!(done.size > limit / 2, "{}", done.size);
        assert_eq!(ffprobe(&done.path, "stream=codec_name"), "h264");
        let runs = encodes(tool);
        assert!(
            runs.len() <= 4 && (runs.len() > 1 || !again),
            "{}",
            runs.len()
        );
        assert_eq!(*retried.lock().unwrap(), runs.len() > 1);
        for run in &runs {
            assert!(!run.iter().any(|a| a.contains("pass")), "{run:?}");
        }
        // Android is asked to keep to the bitrate, if it can.
        let steady = |run: &[String]| after(run, "-bitrate_mode:v") == Some("cbr");
        assert_eq!(steady(&runs[0]), tool.contains("android"));
        assert_eq!(
            steady(runs.last().unwrap()),
            tool == "ffmpeg.android.shrink"
        );
    }
}

/// Windows' own encoder: like a phone's, it only knows a bitrate, takes NV12 and has no second
/// pass, so what is asked of a phone's encoder is seen on a real one here.
#[cfg(windows)]
#[tokio::test]
async fn a_real_encoder_of_the_system_takes_the_same_settings() {
    if !have_ffmpeg() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let clip = dir.path().join("clip.avi");
    noisy_clip(&clip, "8", "1280x720");
    let works = Command::new(computers("ffmpeg"))
        .args(["-v", "error", "-f", "lavfi", "-i", "color=s=640x360:d=1"])
        .args(["-c:v", "h264_mf", "-f", "null", "-"])
        .status()
        .is_ok_and(|s| s.success());
    if !works {
        eprintln!("no h264_mf here, skipping");
        return;
    }
    let tool = "ffmpeg.android.mf";
    let svc = phone(tool, "yt-dlp.none");
    let info = svc.media_inspect(&clip).await.unwrap();
    let cancel = CancellationToken::new();
    let out = dir.path().join("converted.mp4");
    let done = svc
        .media_convert(
            &info,
            Target::Mp4,
            Quality::Standard,
            &out,
            &|_| {},
            &cancel,
        )
        .await
        .unwrap();
    assert_eq!(
        ffprobe(&done, "stream=codec_name,width,height"),
        "h264,1280,720"
    );
    // Far less than it is willing to make of so much noise in this size.
    let limit = 2_500_000;
    let out = dir.path().join("small.mp4");
    let small = svc
        .media_shrink(&info, limit, &out, &|_| {}, &cancel)
        .await
        .unwrap();
    eprintln!(
        "{} of {limit} bytes, {} runs",
        small.size,
        encodes(tool).len() - 1
    );
    assert!(
        small.size <= limit && small.size > limit / 3,
        "{}",
        small.size
    );
    assert_eq!(ffprobe(&small.path, "stream=codec_name"), "h264");
}

/// The picture is black and silent up to `at` seconds, then white with a tone.
fn switching_clip(out: &Path, secs: u32, at: f64, codec: &[&str]) {
    let picture =
        format!("color=black:s=320x240:r=30:d={secs},drawbox=c=white:t=fill:enable='gte(t,{at})'");
    let sound = format!("sine=440:r=48000:d={secs},volume=0:enable='lt(t,{at})'");
    let mut args = vec!["-f", "lavfi", "-i", &picture, "-f", "lavfi", "-i", &sound];
    args.extend(codec);
    let out = out.to_string_lossy();
    args.push(&out);
    make(&args);
}

/// When the picture turns white and when the tone starts, in seconds.
fn switches_at(file: &Path) -> (f64, f64) {
    let read = |args: &[&str]| {
        Command::new(computers("ffmpeg"))
            .args(["-v", "error", "-i"])
            .arg(file)
            .args(args)
            .output()
            .unwrap()
            .stdout
    };
    let frames = read(&[
        "-map",
        "0:v:0",
        "-r",
        "30",
        "-vf",
        "scale=1:1,format=gray",
        "-f",
        "rawvideo",
        "-",
    ]);
    let white = frames.iter().position(|b| *b > 128).expect("never white");
    let sound = read(&[
        "-map", "0:a:0", "-ac", "1", "-ar", "8000", "-f", "s16le", "-",
    ]);
    let loud = sound
        .as_chunks::<2>()
        .0
        .iter()
        .position(|b| i16::from_le_bytes(*b).unsigned_abs() > 500)
        .expect("never loud");
    (white as f64 / 30.0, loud as f64 / 8000.0)
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.08
}

#[tokio::test]
async fn cuts_a_part_on_the_exact_frame() {
    if !have_ffmpeg() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.mp4");
    // A keyframe only every ten seconds.
    switching_clip(
        &source,
        20,
        13.5,
        &["-c:v", "libx264", "-g", "300", "-c:a", "aac"],
    );
    let cut = async |tool: &str| {
        let out = dir.path().join(format!("{tool}.mp4"));
        let job = PostProcess {
            inputs: vec![PostInput {
                role: StreamRole::Muxed,
                path: Some(source.clone()),
                ext: "mp4".into(),
                ..Default::default()
            }],
            output_path: out,
            container: Container::Mp4,
            audio_conversion: None,
            metadata: None,
            chapters: vec![],
            embed_subtitles: false,
            embed_thumbnail: false,
            embed_chapters: false,
            write_subtitles: false,
            subtitle_format: Default::default(),
            write_thumbnail: false,
            sponsorblock: None,
            duration: Some(4.0),
            delete_inputs: false,
            cut: Some(Cut {
                start: 12.0,
                length: 4.0,
                main_offset: 12.0,
                audio_offset: 0.0,
            }),
        };
        phone(tool, "yt-dlp.none")
            .postprocess(&job, None, CancellationToken::new())
            .await
            .unwrap()
    };
    let done = cut("ffmpeg.android.cut").await;
    let (picture, sound) = switches_at(&done);
    assert!(near(picture, 1.5) && near(sound, 1.5), "{picture} {sound}");
    let runs = encodes("ffmpeg.android.cut");
    assert_eq!(runs.len(), 1);
    assert_eq!(after(&runs[0], "-c:v:0"), Some("h264_mediacodec"));
    assert!(after(&runs[0], "-b:v:0").is_some());

    // Without any encoder that works, the part is still saved: it starts on the keyframe before.
    let done = cut("ffmpeg.ios.cut.noencoder").await;
    assert_eq!(encodes("ffmpeg.ios.cut.noencoder").len(), 2);
    assert_eq!(ffprobe(&done, "stream=codec_name"), "h264");
}

// ----------------------------------------------------------------- the tools of the app

#[tokio::test]
async fn the_apps_tools_are_used_as_they_are() {
    let svc = phone("ffmpeg.android.tools", "yt-dlp.tools");
    if have_ffmpeg() {
        let status = svc.tool_status().await;
        assert!(status.ready());
        assert_eq!(status.yt_dlp.source, ToolSource::Custom);
        assert_eq!(status.yt_dlp.version.as_deref(), Some("2026.12.12"));
        assert!(status.ffmpeg.version.is_some() && status.ffprobe.version.is_some());
        // QuickJS is a part of yt-dlp there: it's in place, and nobody asks it for its version.
        assert!(status.deno.is_available() && status.deno.version.is_none());
        assert!(starts("qjs").is_empty());

        // The app's next start doesn't ask yt-dlp again.
        let next = VideoService::new(home(), options("ffmpeg.android.tools", "yt-dlp.tools"));
        assert_eq!(
            next.tool_status().await.yt_dlp.version.as_deref(),
            Some("2026.12.12")
        );
        assert_eq!(starts("yt-dlp.tools").len(), 1);
    }
    assert!(!svc.needs_tools().await && !svc.needs_probe_tools().await);
    assert!(svc.ffmpeg_ready());
    svc.ensure_tools(|_| panic!("nothing to download"))
        .await
        .unwrap();
    svc.ensure_ffmpeg(|_| panic!("nothing to download"))
        .await
        .unwrap();
    assert!(matches!(
        svc.update_ytdlp().await.unwrap(),
        UpdateOutcome::NotManaged {
            source: ToolSource::Custom,
            ..
        }
    ));
    for tool in Tool::ALL {
        let e = svc.install_tool(tool, |_| panic!("no")).await.unwrap_err();
        assert!(matches!(e, VideoError::Unsupported(_)), "{e:?}");
    }
}

#[tokio::test]
async fn a_tool_missing_from_the_app_is_said_and_never_installed() {
    app();
    let dir = tempfile::tempdir().unwrap();
    // Also when there is one that a computer would use.
    let managed = dir
        .path()
        .join(format!("ffmpeg{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(&managed, "x").unwrap();
    for bin in [None, Some(dir.path().join("nowhere"))] {
        let svc = VideoService::new(
            dir.path().to_path_buf(),
            VideoOptions {
                ytdlp_path: bin.as_ref().map(|b| b.join("yt-dlp")),
                ffmpeg_path: bin.as_ref().map(|b| b.join("ffmpeg")),
                phone: true,
                ..Default::default()
            },
        );
        let status = svc.tool_status().await;
        for tool in Tool::ALL {
            let i = status.get(tool);
            assert_eq!(i.source, ToolSource::Missing, "{tool}");
            assert!(i.message.as_ref().unwrap().contains("missing from the app"));
        }
        assert!(!svc.ffmpeg_ready() && !svc.needs_tools().await);
        assert!(matches!(
            svc.ensure_tools(|_| panic!("no")).await,
            Err(VideoError::ToolMissing(Tool::YtDlp))
        ));
        assert!(matches!(
            svc.ensure_ffmpeg(|_| panic!("no")).await,
            Err(VideoError::ToolMissing(Tool::YtDlp))
        ));
        assert!(matches!(
            svc.probe("https://example.com/v", &Default::default())
                .await,
            Err(VideoError::ToolMissing(Tool::YtDlp))
        ));
        assert!(matches!(
            svc.update_ytdlp().await.unwrap(),
            UpdateOutcome::NotManaged {
                source: ToolSource::Missing,
                path: None
            }
        ));
    }
}

/// Android: programs in the app's library folder, reached through links in its data folder.
#[cfg(unix)]
#[tokio::test]
async fn links_to_the_apps_library_folder() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    app();
    let dir = tempfile::tempdir().unwrap();
    let count = dir.path().join("count");
    // An update of the app puts the same files into a folder with another name.
    let library = |name: &str, version: &str| {
        let lib = dir.path().join(name);
        std::fs::create_dir_all(&lib).unwrap();
        for (file, says) in [
            ("libytdlp.so", version),
            ("libffmpeg.so", "ffmpeg version 9.1 Copyright"),
            ("libffprobe.so", "ffprobe version 9.1 Copyright"),
            ("libqjs.so", "QuickJS-ng version 0.18.0"),
        ] {
            let p = lib.join(file);
            let end = if file == "libqjs.so" { 1 } else { 0 };
            let script = format!(
                "#!/bin/sh\necho x >> {}\necho '{says}'\nexit {end}\n",
                count.display()
            );
            std::fs::write(&p, script).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            let same_date = std::time::UNIX_EPOCH + std::time::Duration::from_secs(347_155_200);
            std::fs::File::options()
                .write(true)
                .open(&p)
                .unwrap()
                .set_modified(same_date)
                .unwrap();
        }
        lib
    };
    let bin = dir.path().join("bin");
    let start = async |lib: &Path| {
        let _ = std::fs::remove_dir_all(&bin);
        std::fs::create_dir_all(&bin).unwrap();
        for (name, file) in [
            ("yt-dlp", "libytdlp.so"),
            ("ffmpeg", "libffmpeg.so"),
            ("ffprobe", "libffprobe.so"),
            ("qjs", "libqjs.so"),
        ] {
            symlink(lib.join(file), bin.join(name)).unwrap();
        }
        let svc = VideoService::new(
            dir.path().join("tools"),
            VideoOptions {
                ytdlp_path: Some(bin.join("yt-dlp")),
                ffmpeg_path: Some(bin.join("ffmpeg")),
                phone: true,
                ..Default::default()
            },
        );
        let s = svc.tool_status().await;
        let asked = std::fs::read_to_string(&count).unwrap().lines().count();
        (s, asked)
    };
    let (s, asked) = start(&library("a1", "2026.12.12")).await;
    assert_eq!(s.yt_dlp.version.as_deref(), Some("2026.12.12"));
    assert_eq!(s.ffmpeg.version.as_deref(), Some("9.1"));
    assert_eq!(s.deno.version.as_deref(), Some("0.18.0"));
    assert_eq!(s.deno.path, Some(bin.join("qjs")));
    assert_eq!(asked, 4);
    let (s, asked) = start(&dir.path().join("a1")).await;
    assert_eq!(s.yt_dlp.version.as_deref(), Some("2026.12.12"));
    assert_eq!(asked, 4, "asked again without an update");
    let (s, asked) = start(&library("b2", "2027.01.30")).await;
    assert_eq!(s.yt_dlp.version.as_deref(), Some("2027.01.30"));
    assert_eq!(asked, 8);
}

// ----------------------------------------------------------------- one read page for one video

const PAGE: &str = "https://video.example/watch/1";

fn site(tool: &str, formats: Value, more: Value, files: &Path) -> VideoService {
    let mut page = json!({
        "_type": "video", "id": "1", "title": "Clip", "webpage_url": PAGE, "duration": 60.0,
        "extractor": "example", "extractor_key": "Example", "formats": formats
    });
    for (k, v) in more.as_object().unwrap() {
        page[k] = v.clone();
    }
    let s = Site {
        page: page.to_string(),
        files: files.to_path_buf(),
        ..Default::default()
    };
    SITES.lock().unwrap().insert(tool.into(), s);
    phone("ffmpeg.android.site", tool)
}

fn plain_file() -> Value {
    json!([{"format_id": "18", "url": "https://cdn.example/a.mp4", "ext": "mp4", "height": 360,
            "protocol": "https", "vcodec": "avc1.42001E", "acodec": "mp4a.40.2"}])
}

fn hls(id: &str, url: &str, video: bool) -> Value {
    json!({"format_id": id, "url": url, "ext": "mp4", "protocol": "m3u8_native",
           "height": if video { json!(240) } else { Value::Null },
           "vcodec": if video { "avc1.42001E" } else { "none" },
           "acodec": if video { "none" } else { "mp4a.40.2" }})
}

async fn open(svc: &VideoService, ctx: &RequestContext) -> Box<VideoInfo> {
    open_at(svc, PAGE, ctx).await
}

async fn open_at(svc: &VideoService, url: &str, ctx: &RequestContext) -> Box<VideoInfo> {
    match svc.probe(url, ctx).await.unwrap() {
        Probe::Video(v) => v,
        _ => panic!("a playlist"),
    }
}

fn first_video(info: &VideoInfo) -> &Choice {
    info.choices
        .iter()
        .find(|c| c.kind == ChoiceKind::Video)
        .unwrap()
}

fn output(dir: &Path) -> OutputOptions {
    OutputOptions {
        output_dir: dir.to_path_buf(),
        file_template: "Clip.%(ext)s".into(),
        embed_thumbnail: false,
        embed_metadata: false,
        embed_chapters: false,
        ..Default::default()
    }
}

/// A post with several videos is one page: its downloads don't read it once more each.
#[tokio::test]
async fn a_post_with_several_videos_is_read_once() {
    let none = RequestContext::default();
    let entries: Vec<Value> = (1..=3)
        .map(|n| {
            json!({"id": format!("v{n}"), "title": "Video by nasa", "webpage_url": PAGE,
                   "extractor": "example", "playlist_index": n, "formats": plain_file()})
        })
        .collect();
    let more = json!({"_type": "playlist", "entries": entries});
    let svc = site("yt-dlp.post", json!([]), more, Path::new(""));
    let Probe::Playlist(post) = svc.probe(PAGE, &none).await.unwrap() else {
        panic!("one video");
    };
    assert_eq!(post.entries.len(), 3);
    for e in &post.entries {
        let one = open_at(&svc, &e.url, &none).await;
        assert!(one.formats.iter().any(|f| f.usable));
    }
    assert_eq!(starts("yt-dlp.post").len(), 1);
}

#[tokio::test]
async fn a_video_that_was_opened_is_added_without_another_start() {
    let none = RequestContext::default();
    let svc = site("yt-dlp.once", plain_file(), json!({}), Path::new(""));
    let o = output(Path::new("/d"));
    let count = || starts("yt-dlp.once").len();
    // The picker reads it, the download reads it again and starts.
    open(&svc, &none).await;
    let info = open(&svc, &none).await;
    assert_eq!(count(), 1);
    let plan = svc.plan(&info, first_video(&info), &o, &none);
    assert!(matches!(plan, Plan::Accelerated(_)));
    assert_eq!(
        count(),
        1,
        "one start of yt-dlp from opening to downloading"
    );
    // The download failed and is tried again: with new links.
    open(&svc, &none).await;
    assert_eq!(count(), 2);
    // Signed in is another question.
    let signed_in = RequestContext {
        cookies: Some("sid=1".into()),
        ..Default::default()
    };
    open(&svc, &signed_in).await;
    assert_eq!(count(), 3);

    // A computer reads the page each time, as before.
    let pc = VideoService::new(
        home(),
        VideoOptions {
            phone: false,
            ..options("ffmpeg.android.site", "yt-dlp.once")
        },
    );
    open(&pc, &none).await;
    open(&pc, &none).await;
    let read = starts("yt-dlp.once")
        .iter()
        .filter(|a| a.iter().any(|x| x == "-J"))
        .count();
    assert_eq!(read, 5);
}

#[tokio::test]
async fn pages_are_forgotten_when_their_links_may_be_dead() {
    let none = RequestContext::default();
    let tool = "yt-dlp.forget";
    let svc = site(tool, plain_file(), json!({}), Path::new(""));
    let count = || starts(tool).len();
    open(&svc, &none).await;
    // Another network, or a site that refused a link: the app says so.
    svc.forget_page(None);
    open(&svc, &none).await;
    assert_eq!(count(), 2);
    svc.forget_page(Some("https://video.example/watch/2"));
    open(&svc, &none).await;
    assert_eq!(count(), 2, "that was another page");
    svc.forget_page(Some(PAGE));
    open(&svc, &none).await;
    assert_eq!(count(), 3);
    // Settings that have nothing to do with who asks change nothing.
    let mut o = options("ffmpeg.android.site", tool);
    o.concurrent_fragments = 3;
    svc.set_options(o.clone());
    open(&svc, &none).await;
    assert_eq!(count(), 3);
    // Another way out.
    o.proxy = Some("socks5://127.0.0.1:9".into());
    svc.set_options(o);
    open(&svc, &none).await;
    assert_eq!(count(), 4);
}

// ----------------------------------------------------------------- YouTube the quick way

const TUBE: &str = "https://www.youtube.com/watch?v=aqz-KE-bpKQ";

/// A YouTube page, and what the quick question brings.
fn tube(tool: &str, quick: Quick) -> VideoService {
    let svc = site(
        tool,
        plain_file(),
        json!({"webpage_url": TUBE}),
        Path::new(""),
    );
    SITES.lock().unwrap().get_mut(tool).unwrap().quick = quick;
    svc
}

/// Which of the questions for a page were quick.
fn questions(tool: &str) -> Vec<bool> {
    let asked = starts(tool);
    let asked = asked.iter().filter(|a| a.iter().any(|x| x == "-J"));
    asked.map(|a| is_quick(a)).collect()
}

#[tokio::test]
async fn a_youtube_video_takes_one_quick_question() {
    let none = RequestContext::default();
    let tool = "yt-dlp.quick";
    let svc = tube(tool, Quick::Page);
    let info = open_at(&svc, TUBE, &none).await;
    assert_eq!(questions(tool), [true]);
    // The address stays the last, behind everything that could be an argument.
    assert_eq!(starts(tool)[0].iter().rev().nth(1).unwrap(), "--");
    // Its answer is kept like any other: for the picker, and for the download.
    open_at(&svc, TUBE, &none).await;
    let o = output(Path::new("/d"));
    let plan = svc.plan(&info, first_video(&info), &o, &none);
    assert!(matches!(plan, Plan::Accelerated(_)));
    assert_eq!(questions(tool), [true]);
    // yt-dlp gets it when it has to download the video, and nothing else about YouTube.
    let info = open_at(&svc, TUBE, &none).await;
    let job = svc.plan_ytdlp_forced(&info, first_video(&info), &o, &none);
    assert!(job.phone.as_ref().unwrap().page.is_some());
    assert!(!job.args.iter().any(|a| a.contains("extractor-args")));
    assert_eq!(questions(tool), [true, true]);
    // A short link, and the page itself of a list's video, are the same video there.
    open_at(&svc, "https://youtu.be/aqz-KE-bpKQ", &none).await;
    open_at(&svc, &format!("{TUBE}&list=PL1"), &none).await;
    assert_eq!(questions(tool), [true; 4]);
}

#[tokio::test]
async fn without_a_quick_answer_youtube_is_asked_the_usual_way() {
    let none = RequestContext::default();
    let page = |formats: Value| {
        json!({"_type": "video", "id": "1", "title": "Clip", "webpage_url": TUBE,
               "extractor": "youtube", "extractor_key": "Youtube", "formats": formats})
    };
    let pictures = json!([{"format_id": "sb0", "url": "https://i.example/sb.jpg", "ext": "mhtml",
                           "protocol": "mhtml", "vcodec": "none", "acodec": "none"}]);
    for (tool, quick) in [
        ("yt-dlp.quick.empty", Quick::Other(page(json!([])))),
        ("yt-dlp.quick.pictures", Quick::Other(page(pictures))),
        ("yt-dlp.quick.nonsense", Quick::Other(json!({"id": 5}))),
        (
            "yt-dlp.quick.error",
            Quick::Error("ERROR: [youtube] aqz-KE-bpKQ: This video is not available"),
        ),
        ("yt-dlp.quick.crash", Quick::Error("Fatal Python error")),
    ] {
        let svc = tube(tool, quick);
        let info = open_at(&svc, TUBE, &none).await;
        assert!(first_video(&info).height.is_some(), "{tool}");
        assert_eq!(questions(tool), [true, false], "{tool}");
        // The answer that came is kept.
        open_at(&svc, TUBE, &none).await;
        assert_eq!(questions(tool).len(), 2, "{tool}");
    }
    // The usual way's error is the one to say.
    let tool = "yt-dlp.quick.private";
    let svc = tube(tool, Quick::Error("ERROR: [youtube] x: quick"));
    SITES.lock().unwrap().get_mut(tool).unwrap().error = Some("ERROR: [youtube] x: Private video");
    let e = svc.probe(TUBE, &none).await.unwrap_err();
    assert!(e.to_string().contains("Private video"), "{e}");
    assert_eq!(questions(tool), [true, false]);
    // Trying again doesn't lose time on the quick way.
    svc.probe(TUBE, &none).await.unwrap_err();
    assert_eq!(questions(tool), [true, false, false]);
}

#[tokio::test]
async fn a_quick_question_without_an_answer_has_an_end() {
    let tool = "yt-dlp.quick.silence";
    let svc = tube(tool, Quick::Silence);
    let probe = tokio::spawn(async move { svc.probe(TUBE, &Default::default()).await });
    while questions(tool).is_empty() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(questions(tool), [true]);
    // The time runs out, without waiting for it here.
    let run_out = async || {
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(46)).await;
        tokio::time::resume();
    };
    run_out().await;
    // Nothing else ends it: the limit does, and right now.
    let answer = tokio::time::timeout(Duration::from_secs(20), probe).await;
    let answer = answer.expect("the quick question's own time limit");
    assert!(matches!(answer.unwrap().unwrap(), Probe::Video(_)));
    assert_eq!(questions(tool), [true, false]);
    // The one that said nothing doesn't go on.
    let stopped = async || {
        while !STOPPED.lock().unwrap().iter().any(|t| t == tool) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let limit = Duration::from_secs(5);
    tokio::time::timeout(limit, stopped()).await.unwrap();
}

#[tokio::test]
async fn without_a_connection_youtube_is_asked_only_once() {
    // As yt-dlp 2026.12.12 says it on Linux, and the other systems' words for it.
    for (n, error) in [
        "ERROR: [youtube] x: Unable to download API page: HTTPSConnection(host='www.youtube.com', \
         port=443): Failed to resolve 'www.youtube.com' ([Errno -3] Temporary failure in name \
         resolution) (caused by TransportError(\"…\"))",
        "ERROR: [youtube] x: Unable to download API page: <urlopen error [Errno 11001] getaddrinfo \
         failed>",
        "ERROR: [youtube] x: Unable to download API page: [Errno 51] Network is unreachable",
        "ERROR: [youtube] x: Unable to download API page: [Errno 50] Network is down",
    ]
    .into_iter()
    .enumerate()
    {
        let tool = format!("yt-dlp.offline.{n}");
        let svc = tube(&tool, Quick::Error(error));
        let e = svc.probe(TUBE, &Default::default()).await.unwrap_err();
        assert!(matches!(e, VideoError::ToolFailed { .. }), "{e:?}");
        assert!(e.to_string().contains(&error[7..60]), "{e}");
        assert_eq!(questions(&tool), [true], "{error}");
    }
}

#[tokio::test]
async fn who_isnt_asked_the_quick_way() {
    let none = RequestContext::default();
    let tool = "yt-dlp.usual";
    let svc = tube(tool, Quick::Page);
    let mut asked = 0;
    let mut usual = |what: &str| {
        asked += 1;
        assert_eq!(questions(tool), vec![false; asked], "{what}");
    };
    // Signed in, by the page's cookies or the browser's.
    let signed_in = RequestContext {
        cookies: Some("SID=x".into()),
        ..none.clone()
    };
    open_at(&svc, TUBE, &signed_in).await;
    usual("cookies");
    svc.set_options(VideoOptions {
        cookies_from_browser: Some("firefox".into()),
        ..options("ffmpeg.android.site", tool)
    });
    open_at(&svc, TUBE, &none).await;
    usual("a browser's cookies");
    svc.set_options(options("ffmpeg.android.site", tool));
    // Other sites, and lists.
    open_at(&svc, "https://vimeo.com/1", &none).await;
    usual("another site");
    let list = RequestContext {
        want_playlist: true,
        ..none.clone()
    };
    open_at(&svc, &format!("{TUBE}&list=PL1"), &list).await;
    usual("a list");
    // A computer.
    let pc = VideoService::new(
        home(),
        VideoOptions {
            phone: false,
            ..options("ffmpeg.android.site", tool)
        },
    );
    open_at(&pc, TUBE, &none).await;
    usual("a computer");
}

#[tokio::test]
async fn a_refused_link_leads_to_the_usual_way() {
    let none = RequestContext::default();
    let tool = "yt-dlp.refused";
    let svc = tube(tool, Quick::Page);
    open_at(&svc, TUBE, &none).await;
    // The quick answer's links don't play: its kind of links may be what YouTube refuses.
    svc.forget_page(Some(TUBE));
    open_at(&svc, TUBE, &none).await;
    assert_eq!(questions(tool), [true, false]);
    // That answer is kept, and only this page is asked that way.
    open_at(&svc, TUBE, &none).await;
    open_at(&svc, "https://youtu.be/BaW_jenozKc", &none).await;
    assert_eq!(questions(tool), [true, false, true]);
    // Another network: the links were only for the one before.
    svc.forget_page(None);
    open_at(&svc, TUBE, &none).await;
    assert_eq!(questions(tool), [true, false, true, true]);
}

/// The phone moved to another network while a page was being read: its links are for the old one.
#[tokio::test]
async fn an_answer_from_the_network_before_isnt_kept() {
    let none = RequestContext::default();
    let tool = "yt-dlp.moved";
    let now = Arc::new(AtomicBool::new(false));
    let svc = tube(tool, Quick::Late(now.clone()));
    let first = tokio::spawn({
        let svc = svc.clone();
        async move { svc.probe(TUBE, &Default::default()).await }
    });
    while questions(tool).is_empty() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    svc.forget_page(None);
    now.store(true, Relaxed);
    // Who asked gets it…
    assert!(matches!(first.await.unwrap().unwrap(), Probe::Video(_)));
    // …and the next one asks again; that answer is kept.
    open_at(&svc, TUBE, &none).await;
    open_at(&svc, TUBE, &none).await;
    assert_eq!(questions(tool), [true, true]);
}

#[tokio::test]
async fn a_live_stream_is_read_each_time() {
    let none = RequestContext::default();
    for (n, more) in [
        json!({"is_live": true}),
        json!({"live_status": "is_live"}),
        json!({"live_status": "is_upcoming"}),
        json!({"live_status": "post_live"}),
    ]
    .into_iter()
    .enumerate()
    {
        let tool = format!("yt-dlp.on-air.{n}");
        let svc = site(&tool, plain_file(), more.clone(), Path::new(""));
        let info = open(&svc, &none).await;
        open(&svc, &none).await;
        assert_eq!(questions(&tool).len(), 2, "{more}");
        // yt-dlp doesn't get the old answer for the download either.
        let job = svc.plan_ytdlp_forced(&info, first_video(&info), &output(Path::new("/d")), &none);
        assert!(job.phone.unwrap().page.is_none(), "{more}");
    }
}

/// What the tools leave behind is found: they get the folder that is tidied up.
#[tokio::test]
async fn the_tools_get_the_apps_temporary_folder() {
    app();
    let tmp = home().join("tmp");
    let dir = tempfile::tempdir().unwrap();
    let (said, page) = (dir.path().join("said"), dir.path().join("page.json"));
    std::fs::write(
        &page,
        json!({"id": "1", "title": "T", "webpage_url": PAGE, "extractor": "e",
                                 "formats": plain_file()})
        .to_string(),
    )
    .unwrap();
    // A program this time: a tool inside the app has the app's own folder.
    let (name, script) = if cfg!(windows) {
        let (said, page) = (said.display(), page.display());
        (
            "yt-dlp.cmd",
            format!("@echo off\r\n<nul set /p x=%TMPDIR%>\"{said}\"\r\ntype \"{page}\"\r\n"),
        )
    } else {
        let (said, page) = (said.display(), page.display());
        (
            "yt-dlp",
            format!("#!/bin/sh\nprintf '%s' \"$TMPDIR\" > '{said}'\ncat '{page}'\n"),
        )
    };
    let program = dir.path().join(name);
    std::fs::write(&program, script).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let service = || {
        VideoService::new(
            home(),
            VideoOptions {
                ytdlp_path: Some(program.clone()),
                phone: true,
                ..Default::default()
            },
        )
    };
    open(&service(), &Default::default()).await;
    assert_eq!(
        std::fs::read_to_string(&said).unwrap(),
        tmp.to_string_lossy()
    );

    // What a killed yt-dlp left there, two hours ago and just now.
    let old = std::time::SystemTime::now() - Duration::from_secs(7200);
    for (name, then) in [("tmpab12cd34.js", Some(old)), ("tmpab12cd35.js", None)] {
        let file = std::fs::File::create(tmp.join(name)).unwrap();
        if let Some(then) = then {
            file.set_modified(then).unwrap();
        }
    }
    #[cfg(unix)]
    {
        let left = tmp.join("tmpfolder1");
        std::fs::create_dir(&left).unwrap();
        std::fs::write(left.join("x"), "x").unwrap();
        std::fs::File::open(&left)
            .unwrap()
            .set_modified(old)
            .unwrap();
    }
    service();
    let left: Vec<String> = names(&tmp)
        .into_iter()
        .filter(|n| n.starts_with("tmpab") || n.starts_with("tmpfolder"))
        .collect();
    assert_eq!(left, ["tmpab12cd35.js"]);
}

#[tokio::test]
async fn ytdlp_gets_the_answer_it_gave() {
    if !have_ffmpeg() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    switching_clip(
        &dir.path().join("v.ts"),
        4,
        2.0,
        &["-c:v", "libx264", "-c:a", "aac"],
    );
    let none = RequestContext::default();
    let formats = json!([hls("240", "http://cdn.example/v.ts", true)]);
    let svc = site("yt-dlp.answer", formats, json!({}), dir.path());
    let o = output(dir.path());
    let add = async || {
        let info = open(&svc, &none).await;
        let Plan::YtDlp(job) = svc.plan(&info, first_video(&info), &o, &none) else {
            panic!("HLS is yt-dlp's");
        };
        let (tx, _rx) = unbounded_channel();
        svc.run_ytdlp(&job, tx, CancellationToken::new()).await
    };
    open(&svc, &none).await;
    add().await.unwrap();
    let runs = starts("yt-dlp.answer");
    assert_eq!(runs.len(), 2, "one to read the page, one to download");
    let file = after(&runs[1], "--load-info-json").unwrap();
    assert!(!Path::new(file).exists(), "the answer stays on the disk");
    assert!(!runs[1].iter().any(|a| a == PAGE));
    let whole = "--abort-on-unavailable-fragments";
    assert!(runs[1].iter().any(|a| a == whole));
    assert_eq!(after(&runs[1], "--downloader"), Some("native"));
    assert!(after(&runs[1], "--cache-dir").is_some());

    // The links stopped working: yt-dlp reads the page itself.
    SITES
        .lock()
        .unwrap()
        .get_mut("yt-dlp.answer")
        .unwrap()
        .stale = true;
    add().await.unwrap();
    let runs = starts("yt-dlp.answer");
    assert_eq!(runs.len(), 5);
    assert_eq!(runs[4].last().map(String::as_str), Some(PAGE));
    assert!(!runs[4].iter().any(|a| a == whole));
    let file = after(&runs[3], "--load-info-json").unwrap();
    assert!(!Path::new(file).exists());
    assert!(Path::new(file).starts_with(home()));
}

#[tokio::test]
async fn what_a_phone_cant_do_is_left_out_or_said() {
    let none = RequestContext::default();
    let formats = json!([
        hls("240", "http://cdn.example/v.m3u8", true),
        hls("a", "http://cdn.example/a.m3u8", false)
    ]);
    let svc = site("yt-dlp.cant", formats.clone(), json!({}), Path::new(""));
    let info = open(&svc, &none).await;
    let sound = info
        .choices
        .iter()
        .find(|c| c.kind == ChoiceKind::Audio)
        .unwrap();
    for (format, cover) in [
        (AudioFormat::Mp3, true),
        (AudioFormat::M4a, true),
        (AudioFormat::Opus, false),
        (AudioFormat::Flac, false),
    ] {
        let choice = Choice {
            audio_format: Some(format),
            ..sound.clone()
        };
        let o = OutputOptions {
            embed_thumbnail: true,
            ..output(Path::new("/d"))
        };
        let job = svc.plan_ytdlp_forced(&info, &choice, &o, &none);
        let has = |x: &str| job.args.iter().any(|a| a == x);
        assert_eq!(has("--embed-thumbnail"), cover, "{format:?}");
        assert_eq!(has("--convert-thumbnails"), cover, "{format:?}");
        assert_eq!(has("jpg"), cover, "{format:?}");
    }

    // A live stream: said at once.
    let svc = site(
        "yt-dlp.live",
        formats,
        json!({"is_live": true}),
        Path::new(""),
    );
    let info = open(&svc, &none).await;
    let job = svc.plan_ytdlp_forced(&info, first_video(&info), &output(Path::new("/d")), &none);
    let (tx, _rx) = unbounded_channel();
    let e = svc
        .run_ytdlp(&job, tx, CancellationToken::new())
        .await
        .unwrap_err();
    assert!(e.to_string().contains("live stream"), "{e}");
    assert_eq!(starts("yt-dlp.live").len(), 1);
}

// ----------------------------------------------------------------- a part of a stream in pieces

/// Serves the files of `dir`; returns its address and what was asked for.
async fn serve(dir: PathBuf) -> (String, Arc<Mutex<Vec<String>>>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let asked = Arc::new(Mutex::new(Vec::new()));
    let log = asked.clone();
    tokio::spawn(async move {
        while let Ok((mut c, _)) = listener.accept().await {
            let (dir, log) = (dir.clone(), log.clone());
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
                let name = path.trim_start_matches('/').split('?').next().unwrap();
                // ffmpeg may not be the one who asks: a phone's can't.
                assert!(!head.contains("Lavf"), "{head}");
                log.lock().unwrap().push(name.to_string());
                // `<name>.gone`: a link that stopped working.
                let gone = dir.join(format!("{name}.gone")).exists();
                let body = std::fs::read(dir.join(name)).ok().filter(|_| !gone);
                let status = match body {
                    Some(_) => "200 OK",
                    None if gone => "403 Forbidden",
                    None => "404 Not Found",
                };
                let body = body.unwrap_or_default();
                let kind = if name.ends_with("m3u8") {
                    "application/vnd.apple.mpegurl"
                } else {
                    "application/octet-stream"
                };
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = c.write_all(head.as_bytes()).await;
                let _ = c.write_all(&body).await;
            });
        }
    });
    (address, asked)
}

/// A minute of video in HLS: the picture in pieces of 4 s, the sound in pieces of 2.5 s. White
/// and loud from 31.5 s on.
fn hls_video(dir: &Path) {
    let whole = dir.join("whole.mp4");
    switching_clip(
        &whole,
        60,
        31.5,
        &[
            "-c:v",
            "libx264",
            "-g",
            "120",
            "-sc_threshold",
            "0",
            "-c:a",
            "aac",
        ],
    );
    for (map, name, secs) in [("0:v:0", "v", "4"), ("0:a:0", "a", "2.5")] {
        let pieces = dir.join(format!("{name}%02d.ts"));
        let list = dir.join(format!("{name}.m3u8"));
        make(&[
            "-i",
            &whole.to_string_lossy(),
            "-map",
            map,
            "-c",
            "copy",
            "-f",
            "hls",
            "-hls_time",
            secs,
            "-hls_playlist_type",
            "vod",
            "-hls_segment_filename",
            &pieces.to_string_lossy(),
            &list.to_string_lossy(),
        ]);
    }
}

#[tokio::test]
async fn a_part_downloads_only_the_pieces_around_it() {
    if !have_ffmpeg() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    hls_video(dir.path());
    let (address, asked) = serve(dir.path().to_path_buf()).await;
    let formats = json!([
        hls("240", &format!("{address}/v.m3u8"), true),
        hls("snd", &format!("{address}/a.m3u8"), false)
    ]);
    let out = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("cover.jpg"), "not a picture").unwrap();
    let more = json!({"thumbnail": format!("{address}/cover.jpg")});
    let svc = site("yt-dlp.part", formats, more, dir.path());
    let none = RequestContext::default();
    let info = open(&svc, &none).await;
    let o = OutputOptions {
        section: Some(Section::new(30.0, 34.0)),
        embed_thumbnail: true,
        ..output(out.path())
    };
    let choice = first_video(&info);
    assert!(choice.audio_format_id.is_some());
    let Plan::YtDlp(job) = svc.plan(&info, choice, &o, &none) else {
        panic!("HLS is yt-dlp's");
    };
    let (tx, mut rx) = unbounded_channel();
    let done = svc
        .run_ytdlp(&job, tx, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(done, out.path().join("Clip.mp4"));
    let (picture, sound) = switches_at(&done);
    assert!(near(picture, 1.5) && near(sound, 1.5), "{picture} {sound}");
    let secs: f64 = ffprobe(&done, "format=duration").parse().unwrap();
    assert!((secs - 4.0).abs() < 0.15, "{secs}");
    // Nothing but the video is left, and yt-dlp wasn't told to cut.
    assert_eq!(names(out.path()), ["Clip.mp4"]);
    let runs = starts("yt-dlp.part");
    assert_eq!(runs.len(), 2);
    assert!(!runs[1].iter().any(|a| a == "--download-sections"));
    assert_eq!(after(&runs[1], "-f"), Some("240,snd"));
    // The cover is a page that says something else: the part is there without it.
    let mut files = asked.lock().unwrap().clone();
    files.sort();
    assert_eq!(files, ["a.m3u8", "cover.jpg", "v.m3u8"]);
    let covers = "stream=codec_name:stream_disposition=attached_pic";
    assert!(!ffprobe(&done, covers).contains("mjpeg"));
    let mut stages = Vec::new();
    while let Some(p) = rx.recv().await {
        stages.push(p.stage);
    }
    assert!(stages.contains(&Stage::Cutting));

    // Only the sound of the part, from an answer that isn't there any more, with a cover.
    let cover = dir.path().join("cover.jpg");
    make(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc=size=320x180",
        "-frames:v",
        "1",
        "-update",
        "1",
        &cover.to_string_lossy(),
    ]);
    let sound = info
        .choices
        .iter()
        .find(|c| c.kind == ChoiceKind::Audio)
        .unwrap();
    let choice = Choice {
        audio_format: Some(AudioFormat::Mp3),
        ..sound.clone()
    };
    let job = svc.plan_ytdlp_forced(&info, &choice, &o, &none);
    let (tx, _rx) = unbounded_channel();
    let done = svc
        .run_ytdlp(&job, tx, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(done, out.path().join("Clip.mp3"));
    assert!(ffprobe(&done, covers).contains("mjpeg"));
    let secs: f64 = ffprobe(&done, "format=duration").parse().unwrap();
    assert!((secs - 4.0).abs() < 0.15, "{secs}");
    assert_eq!(starts("yt-dlp.part").len(), 4);
}

#[tokio::test]
async fn a_part_whose_playlist_is_gone_is_read_again() {
    if !have_ffmpeg() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    hls_video(dir.path());
    let (address, asked) = serve(dir.path().to_path_buf()).await;
    let tool = "yt-dlp.gone";
    let list = |id: &str, name: &str| hls(id, &format!("{address}/{name}.m3u8"), name != "a");
    let formats = json!([list("240", "v"), list("snd", "a")]);
    let svc = site(tool, formats, json!({}), dir.path());
    let none = RequestContext::default();
    let out = tempfile::tempdir().unwrap();
    let o = OutputOptions {
        section: Some(Section::new(30.0, 34.0)),
        ..output(out.path())
    };
    let run = async |info: &VideoInfo| {
        let Plan::YtDlp(job) = svc.plan(info, first_video(info), &o, &none) else {
            panic!("HLS is yt-dlp's");
        };
        let (tx, _rx) = unbounded_channel();
        svc.run_ytdlp(&job, tx, CancellationToken::new()).await
    };
    let info = open(&svc, &none).await;
    // The picture's list stopped working. The page has it elsewhere now, under another name.
    std::fs::copy(dir.path().join("v.m3u8"), dir.path().join("w.m3u8")).unwrap();
    std::fs::write(dir.path().join("v.m3u8.gone"), "").unwrap();
    {
        let mut sites = SITES.lock().unwrap();
        let s = sites.get_mut(tool).unwrap();
        let mut page: Value = serde_json::from_str(&s.page).unwrap();
        page["formats"] = json!([list("241", "w"), list("snd", "a")]);
        s.page = page.to_string();
    }
    let (picture, sound) = switches_at(&run(&info).await.unwrap());
    assert!(near(picture, 1.5) && near(sound, 1.5), "{picture} {sound}");
    assert_eq!(
        *asked.lock().unwrap(),
        ["v.m3u8", "w.m3u8", "a.m3u8"],
        "the old list, and then the new ones"
    );
    let runs = starts(tool);
    // Read, read again, downloaded: with the sound.
    assert_eq!(runs.len(), 3);
    assert_eq!(after(&runs[2], "-f"), Some("241,snd"));

    // ffmpeg failed: the download was fine and isn't repeated.
    let info = open(&svc, &none).await;
    svc.set_options(options("ffmpeg.android.cutfails", tool));
    let before = starts(tool).len();
    let e = run(&info).await.unwrap_err();
    assert!(e.to_string().starts_with("ffmpeg"), "{e}");
    assert_eq!(starts(tool).len(), before + 1);
    assert_eq!(names(out.path()), ["Clip.mp4"]);
}

#[tokio::test]
async fn a_part_of_a_plain_file_is_cut_out_of_all_of_it() {
    if !have_ffmpeg() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    switching_clip(
        &dir.path().join("a.mp4"),
        20,
        11.0,
        &["-c:v", "libx264", "-c:a", "aac"],
    );
    let out = tempfile::tempdir().unwrap();
    let svc = site("yt-dlp.file", plain_file(), json!({}), dir.path());
    let none = RequestContext::default();
    let info = open(&svc, &none).await;
    let o = OutputOptions {
        section: Some(Section::new(10.0, 13.0)),
        ..output(out.path())
    };
    // The usual way failed.
    svc.plan(&info, first_video(&info), &o, &none);
    let job = svc.plan_ytdlp_forced(&info, first_video(&info), &o, &none);
    // A file of the same name appeared meanwhile: it stays.
    std::fs::write(out.path().join("Clip.mp4"), "mine").unwrap();
    let (tx, _rx) = unbounded_channel();
    let done = svc
        .run_ytdlp(&job, tx, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(names(out.path()), ["Clip (2).mp4", "Clip.mp4"]);
    let (picture, sound) = switches_at(&done);
    assert!(near(picture, 1.0) && near(sound, 1.0), "{picture} {sound}");
    // Its links may be the reason: the address is read, in the same start.
    let runs = starts("yt-dlp.file");
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[1].last().map(String::as_str), Some(PAGE));
}

/// The same with the real yt-dlp (`PRISM_YTDLP=<path to yt-dlp>`) reading a page of this computer:
/// it takes its own answer back, with and without the pieces that aren't needed.
#[tokio::test]
#[ignore = "needs a yt-dlp in PRISM_YTDLP"]
async fn the_real_ytdlp_takes_its_answer_back() {
    let ytdlp = PathBuf::from(std::env::var_os("PRISM_YTDLP").expect("PRISM_YTDLP"));
    assert!(have_ffmpeg());
    app();
    let dir = tempfile::tempdir().unwrap();
    hls_video(dir.path());
    std::fs::write(
        dir.path().join("master.m3u8"),
        "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"a\",DEFAULT=YES,URI=\"a.m3u8\"\n\
         #EXT-X-STREAM-INF:BANDWIDTH=300000,RESOLUTION=320x240,CODECS=\"avc1.42001E,mp4a.40.2\",AUDIO=\"a\"\n\
         v.m3u8\n",
    )
    .unwrap();
    let (address, asked) = serve(dir.path().to_path_buf()).await;
    let page = format!("{address}/master.m3u8");
    let tools = tempfile::tempdir().unwrap();
    let svc = VideoService::new(
        tools.path().to_path_buf(),
        VideoOptions {
            ytdlp_path: Some(ytdlp),
            ffmpeg_path: Some(computers("ffmpeg")),
            phone: true,
            ..Default::default()
        },
    );
    let none = RequestContext::default();
    let out = tempfile::tempdir().unwrap();
    let count = |name: &str| {
        let asked = asked.lock().unwrap();
        asked.iter().filter(|a| a.starts_with(name)).count()
    };
    for (section, name) in [(None, "Whole"), (Some(Section::new(30.0, 34.0)), "Part")] {
        asked.lock().unwrap().clear();
        let Probe::Video(info) = svc.probe(&page, &none).await.unwrap() else {
            panic!("a playlist");
        };
        let o = OutputOptions {
            section,
            file_template: format!("{name}.%(ext)s"),
            embed_metadata: true,
            ..output(out.path())
        };
        let choice = first_video(&info);
        let Plan::YtDlp(job) = svc.plan(&info, choice, &o, &none) else {
            panic!("HLS is yt-dlp's");
        };
        assert!(job.phone.as_ref().unwrap().page.is_some());
        let read = count("master");
        let (tx, _rx) = unbounded_channel();
        let done = svc
            .run_ytdlp(&job, tx, CancellationToken::new())
            .await
            .unwrap();
        // The page itself wasn't asked for again.
        assert_eq!(count("master"), read);
        let (picture, sound) = switches_at(&done);
        let at = if section.is_some() { 1.5 } else { 31.5 };
        assert!(near(picture, at) && near(sound, at), "{picture} {sound}");
        eprintln!("{name}: {:?}", asked.lock().unwrap());
        if section.is_some() {
            // 28–32 s and 32–36 s, and one more on each side.
            assert_eq!((count("v0") + count("v1"), count("v.m3u8")), (4, 1));
        }
    }
    assert_eq!(names(out.path()), ["Part.mp4", "Whole.mp4"]);
}

/// The links in the answer stop working before the part is downloaded, all or only some of them:
/// the part comes from a page read again, and never from a place where a piece is missing.
#[tokio::test]
#[ignore = "needs a yt-dlp in PRISM_YTDLP"]
async fn the_real_ytdlp_doesnt_shift_a_part() {
    let ytdlp = PathBuf::from(std::env::var_os("PRISM_YTDLP").expect("PRISM_YTDLP"));
    assert!(have_ffmpeg());
    app();
    let none = RequestContext::default();
    let out = tempfile::tempdir().unwrap();
    for (case, gone) in [
        ("first", &["v06.ts", "a10.ts"][..]),
        ("lists", &["v.m3u8", "a.m3u8"]),
        ("all", &["v06.ts", "v07.ts", "v08.ts", "v09.ts"]),
    ] {
        let dir = tempfile::tempdir().unwrap();
        hls_video(dir.path());
        let master = |v: &str, a: &str| {
            let text = format!(
                "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"a\",DEFAULT=YES,URI=\"{a}.m3u8\"\n\
                 #EXT-X-STREAM-INF:BANDWIDTH=300000,RESOLUTION=320x240,CODECS=\"avc1.42001E,mp4a.40.2\",AUDIO=\"a\"\n\
                 {v}.m3u8\n"
            );
            std::fs::write(dir.path().join("master.m3u8"), text).unwrap();
        };
        master("v", "a");
        let (address, asked) = serve(dir.path().to_path_buf()).await;
        let page = format!("{address}/master.m3u8");
        let tools = tempfile::tempdir().unwrap();
        let svc = VideoService::new(
            tools.path().to_path_buf(),
            VideoOptions {
                ytdlp_path: Some(ytdlp.clone()),
                ffmpeg_path: Some(computers("ffmpeg")),
                phone: true,
                ..Default::default()
            },
        );
        let Probe::Video(info) = svc.probe(&page, &none).await.unwrap() else {
            panic!("a playlist");
        };
        // The page now has the same video under new names.
        for (old, new) in [("v", "w"), ("a", "b")] {
            for name in names(dir.path()) {
                if name.starts_with(old) && name.ends_with(".ts") {
                    let to = format!("{new}{}", &name[1..]);
                    std::fs::copy(dir.path().join(&name), dir.path().join(to)).unwrap();
                }
            }
            let list = std::fs::read_to_string(dir.path().join(format!("{old}.m3u8"))).unwrap();
            let list = list.replace(&format!("\n{old}"), &format!("\n{new}"));
            std::fs::write(dir.path().join(format!("{new}.m3u8")), list).unwrap();
        }
        master("w", "b");
        for name in gone {
            std::fs::write(dir.path().join(format!("{name}.gone")), "").unwrap();
        }
        let o = OutputOptions {
            section: Some(Section::new(30.0, 34.0)),
            file_template: format!("{case}.%(ext)s"),
            ..output(out.path())
        };
        let Plan::YtDlp(job) = svc.plan(&info, first_video(&info), &o, &none) else {
            panic!("HLS is yt-dlp's");
        };
        let (tx, _rx) = unbounded_channel();
        let done = svc.run_ytdlp(&job, tx, CancellationToken::new()).await;
        eprintln!("{case}: {done:?} {:?}", asked.lock().unwrap());
        let (picture, sound) = switches_at(&done.unwrap());
        assert!(
            near(picture, 1.5) && near(sound, 1.5),
            "{case}: {picture} {sound}"
        );
    }
    assert_eq!(names(out.path()), ["all.mp4", "first.mp4", "lists.mp4"]);
}

/// Inside the app too a GIF says how far it is from the first moments. When ffmpeg can't do that,
/// whatever it says about it, the GIF is made all the same.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_gif_inside_the_app() {
    if !have_ffmpeg() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let clip = dir.path().join("clip.mp4");
    let picture = "testsrc=size=640x360:rate=25:duration=8";
    make(&["-f", "lavfi", "-i", picture, clip.to_str().unwrap()]);
    for (tool, told) in [("ffmpeg.gif", true), ("ffmpeg.gif.mute", false)] {
        let svc = phone(tool, "yt-dlp");
        let info = svc.media_inspect(&clip).await.unwrap();
        let out = dir.path().join(format!("{tool}.gif"));
        let seen = Mutex::new(Vec::new());
        let report = |p: prism_video::media::MediaProgress| seen.lock().unwrap().extend(p.fraction);
        let cancel = CancellationToken::new();
        let made = svc.media_gif(&info, (1.0, 7.0), Quality::Standard, &out, &report, &cancel);
        let made = made.await.unwrap();
        assert!(made.metadata().unwrap().len() > 1000);
        let seen = seen.into_inner().unwrap();
        assert!(seen.is_sorted(), "{seen:?}");
        // ffmpeg 4 (Ubuntu 22.04) never tells while it looks for the colours.
        let version = Command::new(computers("ffmpeg")).arg("-version").output();
        let old = version.unwrap().stdout.starts_with(b"ffmpeg version 4.");
        let told = told && !old;
        let early = seen.iter().any(|f| (0.01..0.59).contains(f));
        assert_eq!(early, told, "{tool}: {seen:?}");
        // The finished colours are used, not looked for a third time.
        let runs = starts(tool);
        let runs = runs.iter().filter(|a| a.iter().any(|a| a == "-progress"));
        assert_eq!(runs.count(), if told { 2 } else { 3 });
    }
}
