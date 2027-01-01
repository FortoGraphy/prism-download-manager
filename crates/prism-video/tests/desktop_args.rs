//! With x264 in ffmpeg (every computer), the arguments of the Tools stay exactly what they were
//! before phones got encoders of their own: `fixtures/desktop_args.txt` was written by the code
//! from before. `PRISM_BLESS=1` writes it again, for a change that is meant.

mod common;

use std::fmt::Write;
use std::path::Path;

use prism_video::media::{MediaInfo, MediaKind, Quality, Target, convert, shrink};

fn video(codec: &str, audio: Option<&str>, w: u32, h: u32, fps: f64, kbps: u32) -> MediaInfo {
    MediaInfo {
        path: "/d/in.mkv".into(),
        name: "in.mkv".into(),
        ext: "mkv".into(),
        kind: MediaKind::Video,
        size: 400_000_000,
        width: Some(w),
        height: Some(h),
        duration: Some(50.0),
        fps: Some(fps),
        video_codec: Some(codec.into()),
        audio_codec: audio.map(str::to_string),
        video_kbps: Some(kbps),
        audio_kbps: audio.map(|_| 128),
        has_audio: audio.is_some(),
        pix_fmt: Some("yuv420p".into()),
        ..Default::default()
    }
}

fn everything() -> String {
    let mut out = String::new();
    let videos = [
        video("h264", Some("aac"), 1920, 1080, 30.0, 8000),
        video("hevc", Some("aac"), 3840, 2160, 60.0, 40_000),
        video("vp9", Some("opus"), 1080, 1920, 29.97, 3000),
        video("av1", None, 640, 359, 24.0, 300),
        video("mpeg4", Some("mp3"), 720, 576, 25.0, 1500),
    ];
    for v in &videos {
        for target in [
            Target::Mp4,
            Target::Webm,
            Target::Gif,
            Target::Mp3,
            Target::M4a,
            Target::Ogg,
            Target::Wav,
            Target::Flac,
        ] {
            for quality in [Quality::Standard, Quality::High] {
                let a = convert::convert_args(v, target, quality, Path::new("/d/out"));
                writeln!(
                    out,
                    "{:?} {target:?} {quality:?}: {:?}",
                    v.video_codec,
                    a.map_err(|e| e.to_string())
                )
                .unwrap();
            }
        }
        for size in [8_000_000, 25_000_000, 100_000_000] {
            let plan = shrink::plan(v, size);
            writeln!(out, "{:?} under {size}: {plan:?}", v.video_codec).unwrap();
            for pass in [1, 2] {
                let kbps = plan.video_kbps.unwrap_or(500);
                let a =
                    shrink::video_args(v, &plan, pass, kbps, Path::new("/t/log"), Path::new("/o"));
                writeln!(out, "  pass {pass}: {a:?}").unwrap();
            }
        }
    }
    out
}

#[test]
fn arguments_on_a_computer_havent_changed() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/desktop_args.txt");
    let now = everything();
    if std::env::var_os("PRISM_BLESS").is_some() {
        std::fs::write(&path, &now).unwrap();
    }
    let before = common::fixture("desktop_args.txt").replace("\r\n", "\n");
    for (i, (a, b)) in before.lines().zip(now.lines()).enumerate() {
        assert_eq!(a, b, "line {}", i + 1);
    }
    assert_eq!(before.lines().count(), now.lines().count());
}
