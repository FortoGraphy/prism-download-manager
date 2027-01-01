//! Whether the phone apps' own ffmpeg (built from `mobile/tools/ffmpeg-components.txt`) can do
//! everything Prism asks for. It can't make most of the files it has to read, so those come from
//! a computer's ffmpeg:
//!
//! ```text
//! PRISM_SAMPLES=<folder> cargo test -p prism-video --test phone_ffmpeg samples -- --ignored
//! PRISM_SAMPLES=<folder> PRISM_PHONE_FFMPEG=<folder with ffmpeg and ffprobe> \
//!     cargo test -p prism-video --test phone_ffmpeg everything -- --ignored --nocapture
//! ```
//!
//! An ffmpeg without any H.264 encoder (a build for this computer) skips what needs one.

use std::path::{Path, PathBuf};
use std::process::Command;

use prism_video::ffmpeg::{AudioConversion, Cut, Metadata, PostInput, PostProcess};
use prism_video::media::h264::H264;
use prism_video::media::{MediaKind, Quality, Target};
use prism_video::{
    AudioFormat, CancellationToken, Chapter, Container, StreamRole, SubtitleFiles, VideoOptions,
    VideoService,
};

/// File name → the arguments that make it (picture `0`, sound `1`).
const VIDEOS: &[(&str, &str)] = &[
    ("h264.mkv", "-c:v libx264 -c:a aac"),
    ("h264.ts", "-c:v libx264 -c:a aac"),
    ("h264.mov", "-c:v libx264 -c:a pcm_s16le"),
    ("h264-ac3.mkv", "-c:v libx264 -c:a ac3"),
    ("h264-dts.mkv", "-c:v libx264 -c:a dca -strict -2"),
    ("h264.flv", "-c:v libx264 -c:a aac"),
    (
        "hevc.mp4",
        "-c:v libx265 -x265-params log-level=error -c:a aac",
    ),
    (
        "hevc10.mkv",
        "-c:v libx265 -x265-params log-level=error -pix_fmt yuv420p10le -c:a eac3",
    ),
    ("av1.mp4", "-c:v libsvtav1 -preset 12 -c:a libopus"),
    (
        "vp9.webm",
        "-c:v libvpx-vp9 -deadline realtime -c:a libopus",
    ),
    ("vp8.webm", "-c:v libvpx -c:a libvorbis"),
    ("xvid.avi", "-c:v mpeg4 -bf 2 -c:a libmp3lame"),
    ("divx3.avi", "-c:v msmpeg4 -c:a mp2"),
    ("mpeg2.mpg", "-c:v mpeg2video -c:a mp2"),
    ("mpeg1.mpg", "-c:v mpeg1video -c:a mp2"),
    ("wmv.wmv", "-c:v wmv2 -c:a wmav2"),
    ("old.flv", "-c:v flv1 -ar 44100 -c:a libmp3lame"),
    ("theora.ogv", "-c:v libtheora -c:a libvorbis"),
    ("prores.mov", "-c:v prores_ks -c:a pcm_s24le"),
    ("mjpeg.avi", "-c:v mjpeg -pix_fmt yuvj420p -c:a pcm_s16le"),
    ("h263.3gp", "-c:v h263 -s 352x288 -c:a aac"),
    // More than some phones' encoders take, and less.
    (
        "uhd.mp4",
        "-t 1 -vf scale=3840:2160 -c:v libx265 -preset ultrafast -x265-params log-level=error -c:a aac",
    ),
    (
        "upright.webm",
        "-t 1 -vf scale=1440:3120 -c:v libvpx-vp9 -deadline realtime -cpu-used 8 -c:a libopus",
    ),
    ("tiny.webm", "-vf scale=66:38 -c:v libvpx -c:a libvorbis"),
    ("fast.mkv", "-t 1 -r 240 -c:v libvpx -c:a libvorbis"),
    // Sizes no codec takes as they are.
    (
        "odd.mkv",
        "-vf scale=321:241 -c:v libvpx-vp9 -deadline realtime -c:a flac",
    ),
];
const SOUNDS: &[(&str, &str)] = &[
    ("mp3.mp3", "-c:a libmp3lame"),
    ("aac.m4a", "-c:a aac"),
    ("alac.m4a", "-c:a alac"),
    ("adts.aac", "-c:a aac"),
    ("flac.flac", "-c:a flac"),
    ("wav.wav", "-c:a pcm_s16le"),
    ("wav24.wav", "-c:a pcm_s24le"),
    ("opus.opus", "-c:a libopus"),
    ("vorbis.ogg", "-c:a libvorbis"),
    ("wma.wma", "-c:a wmav2"),
    ("ac3.ac3", "-c:a ac3"),
    ("aiff.aiff", "-c:a pcm_s16be"),
    ("wavpack.wv", "-c:a wavpack"),
];
const PICTURES: &[(&str, &str)] = &[
    ("jpg.jpg", "-frames:v 1 -pix_fmt yuvj420p"),
    ("png.png", "-frames:v 1"),
    (
        "alpha.png",
        "-frames:v 1 -vf format=rgba,colorchannelmixer=aa=0.5",
    ),
    ("alpha.webp", "-frames:v 1 -vf format=yuva420p -c:v libwebp"),
    ("webp.webp", "-frames:v 1 -c:v libwebp"),
    ("bmp.bmp", "-frames:v 1"),
    ("tiff.tiff", "-frames:v 1"),
    (
        "avif.avif",
        "-frames:v 1 -c:v libaom-av1 -still-picture 1 -cpu-used 8",
    ),
    ("moving.gif", "-t 1"),
];

fn folder(name: &str) -> PathBuf {
    PathBuf::from(std::env::var_os(name).unwrap_or_else(|| panic!("{name} isn't set")))
}

fn words(line: &str) -> impl Iterator<Item = &str> {
    line.split_whitespace()
}

fn run(exe: &Path, args: &[&str], more: &str, out: &Path) -> Result<(), String> {
    let res = Command::new(exe)
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"])
        .args(args)
        .args(words(more))
        .arg(out)
        .output()
        .map_err(|e| e.to_string())?;
    if res.status.success() {
        return Ok(());
    }
    Err(String::from_utf8_lossy(&res.stderr).into_owned())
}

/// Makes the files with the ffmpeg on PATH.
#[test]
#[ignore = "needs PRISM_SAMPLES and a computer's ffmpeg"]
fn samples_are_made_by_a_computers_ffmpeg() {
    let dir = folder("PRISM_SAMPLES");
    std::fs::create_dir_all(&dir).unwrap();
    let ffmpeg = prism_video::tools::which(&format!("ffmpeg{}", std::env::consts::EXE_SUFFIX))
        .expect("no ffmpeg on PATH");
    let picture = [
        "-f",
        "lavfi",
        "-i",
        "testsrc2=size=640x360:rate=25:duration=3",
    ];
    let sound = ["-f", "lavfi", "-i", "sine=440:duration=3:sample_rate=48000"];
    let both = [picture, sound].concat();
    let mut failed = Vec::new();
    for (inputs, list) in [
        (&both[..], VIDEOS),
        (&sound[..], SOUNDS),
        (&picture[..], PICTURES),
    ] {
        for (name, args) in list {
            if let Err(e) = run(&ffmpeg, inputs, args, &dir.join(name)) {
                let _ = std::fs::remove_file(dir.join(name));
                failed.push(format!("{name}: {e}"));
            }
        }
    }
    // What a video site gives: picture and sound apart, subtitles and a cover.
    run(
        &ffmpeg,
        &picture,
        "-c:v libx264 -g 50",
        &dir.join("site-v.mp4"),
    )
    .unwrap();
    run(
        &ffmpeg,
        &picture,
        "-c:v libvpx-vp9 -g 50",
        &dir.join("site-v.webm"),
    )
    .unwrap();
    run(&ffmpeg, &sound, "-c:a aac", &dir.join("site-a.m4a")).unwrap();
    run(&ffmpeg, &sound, "-c:a libopus", &dir.join("site-a.webm")).unwrap();
    let vtt = "WEBVTT\n\n00:00.500 --> 00:02.000\nHello\n";
    std::fs::write(dir.join("site-s.vtt"), vtt).unwrap();
    // This computer's ffmpeg may lack an encoder; the rest is still worth reading.
    println!("not made: {failed:#?}");
}

fn input(role: StreamRole, dir: &Path, name: &str, codec: Option<&str>) -> PostInput {
    PostInput {
        role,
        file_name: name.into(),
        path: Some(dir.join(name)),
        language: (role == StreamRole::Subtitle).then(|| "en".into()),
        name: None,
        codec: codec.map(str::to_string),
        ext: name.rsplit('.').next().unwrap().into(),
    }
}

/// What a download from a video site ends with.
fn job(inputs: Vec<PostInput>, out: PathBuf, container: Container) -> PostProcess {
    PostProcess {
        inputs,
        output_path: out,
        container,
        audio_conversion: None,
        metadata: Some(Metadata {
            title: Some("Title".into()),
            artist: Some("Artist".into()),
            date: Some("20260901".into()),
            ..Default::default()
        }),
        chapters: vec![Chapter {
            start: 0.0,
            end: 3.0,
            title: "All".into(),
        }],
        embed_subtitles: true,
        embed_thumbnail: true,
        embed_chapters: true,
        write_subtitles: false,
        subtitle_format: SubtitleFiles::Original,
        write_thumbnail: false,
        sponsorblock: None,
        duration: Some(3.0),
        delete_inputs: false,
        cut: None,
    }
}

#[tokio::test]
#[ignore = "needs PRISM_SAMPLES and PRISM_PHONE_FFMPEG"]
async fn everything_works_with_the_phones_ffmpeg() {
    let (dir, tools) = (folder("PRISM_SAMPLES"), folder("PRISM_PHONE_FFMPEG"));
    let work = tempfile::tempdir().unwrap();
    let svc = VideoService::new(
        work.path().join("tools"),
        VideoOptions {
            ffmpeg_path: Some(tools.clone()),
            ..Default::default()
        },
    );
    let ffmpeg = tools.join(format!("ffmpeg{}", std::env::consts::EXE_SUFFIX));
    let list = Command::new(ffmpeg)
        .args(["-hide_banner", "-encoders"])
        .output();
    let h264 = H264::find(&String::from_utf8_lossy(&list.unwrap().stdout));
    println!("H.264 encoder: {h264:?}");
    assert_ne!(h264, Some(H264::X264), "x264 can't be in the apps");
    let cancel = CancellationToken::new();
    let quiet = |_: prism_video::media::MediaProgress| {};
    let (mut failed, mut done) = (Vec::new(), 0);
    let mut check = |what: String, res: Result<PathBuf, prism_video::VideoError>| match res {
        Ok(p) if std::fs::metadata(&p).is_ok_and(|m| m.len() > 0) => done += 1,
        Ok(_) => failed.push(format!("{what}: an empty file")),
        Err(e) => failed.push(format!("{what}: {e}")),
    };

    for (name, _) in VIDEOS.iter().chain(SOUNDS).chain(PICTURES) {
        let file = dir.join(name);
        if !file.is_file() {
            println!("no {name}");
            continue;
        }
        let info = match svc.media_inspect(&file).await {
            Ok(i) if i.kind != MediaKind::Other && !i.targets.is_empty() => i,
            other => {
                check(format!("{name}: {other:?}"), Ok(PathBuf::new()));
                continue;
            }
        };
        let mut targets = info.targets.clone();
        // Not offered without an encoder, but a video that fits is only copied.
        let fits = [&info.video_codec, &info.audio_codec].map(|c| c.as_deref())
            == [Some("h264"), Some("aac")];
        if fits && !targets.contains(&Target::Mp4) {
            targets.push(Target::Mp4);
        }
        for t in targets {
            let out = work.path().join(format!("{name}.{}", t.ext()));
            let res = svc
                .media_convert(&info, t, Quality::Standard, &out, &quiet, &cancel)
                .await;
            check(format!("{name} to {t:?}"), res);
        }
        if info.kind != MediaKind::Video || h264.is_some() {
            let ext = if info.kind == MediaKind::Video {
                "mp4"
            } else {
                &info.ext
            };
            let out = work.path().join(format!("{name}-small.{ext}"));
            let res = svc
                .media_shrink(&info, info.size * 6 / 10, &out, &quiet, &cancel)
                .await;
            use prism_video::VideoError::Media;
            use prism_video::media::MediaProblem::{AlreadySmall, OverTarget, TooLong};
            match res {
                // That it can't be done is an answer too.
                Err(Media(p @ (AlreadySmall | OverTarget | TooLong))) => {
                    println!("{name} ({} bytes) made smaller: {p:?}", info.size)
                }
                res => check(format!("{name} made smaller"), res.map(|r| r.path)),
            }
        }
    }

    use StreamRole::{Audio, Subtitle, Thumbnail, Video};
    let extras = || {
        [
            input(Subtitle, &dir, "site-s.vtt", None),
            input(Thumbnail, &dir, "webp.webp", None),
        ]
    };
    let mp4 = || {
        [
            input(Video, &dir, "site-v.mp4", Some("avc1")),
            input(Audio, &dir, "site-a.m4a", Some("mp4a.40.2")),
        ]
    };
    let webm = || {
        [
            input(Video, &dir, "site-v.webm", Some("vp9")),
            input(Audio, &dir, "site-a.webm", Some("opus")),
        ]
    };
    for (streams, container, ext) in [
        (mp4(), Container::Mp4, "mp4"),
        (mp4(), Container::Mkv, "mkv"),
        (webm(), Container::Webm, "webm"),
        (webm(), Container::Mkv, "mkv"),
    ] {
        for part in [false, true] {
            let what = format!("site to {container:?}, part: {part}");
            let out = work.path().join(format!("{container:?}-{part}.{ext}"));
            let mut j = job(
                streams.iter().cloned().chain(extras()).collect(),
                out,
                container,
            );
            if part {
                j.cut = Some(Cut {
                    start: 0.7,
                    length: 1.5,
                    main_offset: 0.7,
                    audio_offset: 0.7,
                });
            }
            check(what, svc.postprocess(&j, None, cancel.clone()).await);
        }
    }
    for (format, ext) in [
        (AudioFormat::Mp3, "mp3"),
        (AudioFormat::M4a, "m4a"),
        (AudioFormat::Opus, "opus"),
        (AudioFormat::Flac, "flac"),
        (AudioFormat::Wav, "wav"),
    ] {
        for (source, codec) in [("site-a.m4a", "mp4a.40.2"), ("site-a.webm", "opus")] {
            let out = work.path().join(format!("{source}.{ext}"));
            let inputs = vec![
                input(Audio, &dir, source, Some(codec)),
                input(Thumbnail, &dir, "webp.webp", None),
            ];
            let mut j = job(inputs, out, Container::Mp4);
            j.audio_conversion = Some(AudioConversion {
                format,
                bitrate_kbps: Some(192),
                source_codec: Some(codec.into()),
            });
            check(
                format!("{source} to {format:?}"),
                svc.postprocess(&j, None, cancel.clone()).await,
            );
        }
    }
    println!("{done} files made");
    assert!(failed.is_empty(), "{failed:#?}");
}
