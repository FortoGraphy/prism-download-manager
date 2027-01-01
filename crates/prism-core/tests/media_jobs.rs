//! The Tools' jobs through the core: a ZIP (no ffmpeg needed), and with an ffmpeg on PATH a
//! conversion, a "Make smaller" that has nothing to do, and a job stopped while it waits.

use prism_core::events::CoreEvent;
use prism_core::manager::{Core, CoreOptions};
use prism_core::media::{JobState, MediaJob, MediaRequest};
use prism_video::media::{MediaKind, MediaProblem, Quality, Target};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::sync::broadcast;

async fn core_in(dir: &Path) -> Core {
    Core::start(CoreOptions {
        data_dir: dir.join("data"),
        ipc: false,
        clipboard: false,
    })
    .await
    .unwrap()
}

/// The job's last state once it's finished.
async fn finished(rx: &mut broadcast::Receiver<CoreEvent>, id: &str) -> MediaJob {
    tokio::time::timeout(Duration::from_secs(120), async {
        loop {
            match rx.recv().await {
                Ok(CoreEvent::MediaJob(j)) if j.id == id && j.state.finished() => return j,
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(e) => panic!("event stream closed: {e}"),
            }
        }
    })
    .await
    .expect("timed out waiting for the job")
}

fn have_ffmpeg() -> bool {
    let exe = std::env::consts::EXE_SUFFIX;
    prism_video::tools::which(&format!("ffmpeg{exe}")).is_some()
        && prism_video::tools::which(&format!("ffprobe{exe}")).is_some()
}

#[tokio::test]
async fn zip_job_reports_and_finishes() {
    let dir = tempfile::tempdir().unwrap();
    let core = core_in(dir.path()).await;
    let files: Vec<PathBuf> = ["report.txt", "data.csv"]
        .iter()
        .map(|n| {
            let p = dir.path().join(n);
            std::fs::write(&p, n.repeat(1000)).unwrap();
            p
        })
        .collect();
    // Files Prism doesn't convert are listed for a ZIP without running ffprobe.
    let infos = core.media_inspect(files.clone()).await;
    assert!(
        infos
            .iter()
            .all(|i| i.kind == MediaKind::Other && i.problem.is_none())
    );

    let mut rx = core.subscribe();
    let jobs = core
        .media_start(MediaRequest::Zip {
            paths: files.clone(),
        })
        .unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].state, JobState::Queued);
    let done = finished(&mut rx, &jobs[0].id).await;
    assert_eq!(done.state, JobState::Done, "{done:?}");
    let zip = dir.path().join("report.zip");
    assert_eq!(done.output.as_deref(), Some(zip.as_path()));
    assert_eq!(done.after, Some(std::fs::metadata(&zip).unwrap().len()));
    assert!(done.after.unwrap() < done.before);
    assert_eq!(core.media_jobs().len(), 1);
    assert!(core.media_clear().is_empty());
}

#[tokio::test]
async fn convert_shrink_and_stop() {
    if !have_ffmpeg() {
        eprintln!("ffmpeg not on PATH, skipping");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let core = core_in(dir.path()).await;
    let tone = dir.path().join("tone.wav");
    let made = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-nostdin",
            "-y",
            "-f",
            "lavfi",
        ])
        .args(["-i", "sine=frequency=440:duration=3"])
        .arg(&tone)
        .status()
        .unwrap();
    assert!(made.success());
    let info = core.media_inspect(vec![tone.clone()]).await;
    assert_eq!(info[0].kind, MediaKind::Audio);
    let plans = core.media_plan(&info, 10_000_000);
    assert_eq!(plans[0].verdict, prism_video::media::Verdict::AlreadySmall);

    let mut rx = core.subscribe();
    let convert = core
        .media_start(MediaRequest::Convert {
            paths: vec![tone.clone()],
            target: Target::Mp3,
            quality: Quality::Standard,
        })
        .unwrap();
    // Queued behind the conversion, then stopped: it never runs.
    let waiting = core
        .media_start(MediaRequest::Convert {
            paths: vec![tone.clone()],
            target: Target::Flac,
            quality: Quality::Standard,
        })
        .unwrap();
    core.media_cancel(&waiting[0].id);
    let small = core
        .media_start(MediaRequest::Shrink {
            paths: vec![tone.clone()],
            target_bytes: 10_000_000,
            label: "Discord".into(),
        })
        .unwrap();

    let done = finished(&mut rx, &convert[0].id).await;
    assert_eq!(done.state, JobState::Done, "{done:?}");
    assert_eq!(
        done.output.as_deref(),
        Some(dir.path().join("tone.mp3").as_path())
    );
    assert!(done.after.unwrap() > 0);
    let stopped = core
        .media_jobs()
        .into_iter()
        .find(|j| j.id == waiting[0].id)
        .unwrap();
    let stopped = if stopped.state.finished() {
        stopped
    } else {
        finished(&mut rx, &waiting[0].id).await
    };
    assert_eq!(stopped.state, JobState::Cancelled);
    assert!(!dir.path().join("tone.flac").exists());
    let nothing = finished(&mut rx, &small[0].id).await;
    assert_eq!(nothing.state, JobState::Failed);
    assert_eq!(nothing.problem, Some(MediaProblem::AlreadySmall));
}

/// A part of a video and of a song: whole seconds, the same streams, the original untouched.
#[tokio::test]
async fn a_part_becomes_a_new_file() {
    if !have_ffmpeg() {
        eprintln!("ffmpeg not on PATH, skipping");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let core = core_in(dir.path()).await;
    let make = |name: &str, args: &[&str]| {
        let file = dir.path().join(name);
        let made = std::process::Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"])
            .args(["-f", "lavfi", "-i", "testsrc=size=160x120:rate=10"])
            .args(["-f", "lavfi", "-i", "sine=frequency=440"])
            .args(["-t", "12"])
            .args(args)
            .arg(&file)
            .status()
            .unwrap();
        assert!(made.success(), "{name}");
        file
    };
    let picture = ["-c:v", "mpeg4", "-g", "10"];
    let clip = make("clip.mp4", &picture);
    let film = make("film.mkv", &picture);
    let old = make("old.avi", &picture);
    let song = make("song.mp3", &["-map", "1:a"]);
    let before = std::fs::read(&clip).unwrap();
    let mut rx = core.subscribe();
    let mut cut = async |path: &Path, start: f64, end: f64| {
        let path = path.to_path_buf();
        let jobs = core
            .media_start(MediaRequest::Cut { path, start, end })
            .unwrap();
        finished(&mut rx, &jobs[0].id).await
    };
    for (file, start, end, name, length) in [
        (&clip, 2.5, 6.0, "clip (0.02-0.06).mp4", 3.5),
        // The same again doesn't replace the first one.
        (&clip, 2.5, 6.0, "clip (0.02-0.06) (2).mp4", 3.5),
        (&film, 4.0, 99.0, "film (0.04-0.12).mkv", 8.0),
        (&old, 1.0, 3.0, "old (0.01-0.03).mkv", 2.0),
        (&song, 5.0, 7.5, "song (0.05-0.07).mp3", 2.5),
    ] {
        let done = cut(file, start, end).await;
        assert_eq!(done.state, JobState::Done, "{done:?}");
        assert_eq!(done.output, Some(dir.path().join(name)));
        let made = core.media_inspect(vec![dir.path().join(name)]).await;
        let got = made[0].duration.unwrap();
        assert!((got - length).abs() < 1.1, "{name} is {got} s");
        assert_eq!(made[0].kind == MediaKind::Video, file != &song);
    }
    assert_eq!(std::fs::read(&clip).unwrap(), before);
    let past = cut(&clip, 20.0, 25.0).await;
    assert_eq!(past.state, JobState::Failed);
    assert_eq!(past.problem, Some(MediaProblem::NothingThere));
    let left = std::fs::read_dir(dir.path()).unwrap().flatten();
    let left = left.filter(|e| e.file_name().to_string_lossy().contains("prismtmp"));
    assert_eq!(left.count(), 0);
}

/// A GIF of a minute at most, and a job that failed can be taken off the list by itself.
#[tokio::test]
async fn a_gif_of_a_part_and_a_failed_job_goes_away() {
    if !have_ffmpeg() {
        eprintln!("ffmpeg not on PATH, skipping");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let core = core_in(dir.path()).await;
    let clip = dir.path().join("clip.mp4");
    let made = std::process::Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"])
        .args(["-f", "lavfi", "-i", "testsrc=size=160x120:rate=5"])
        .args(["-t", "90"])
        .arg(&clip)
        .status()
        .unwrap();
    assert!(made.success());
    let mut rx = core.subscribe();
    let gif = |start: f64, end: f64| {
        core.media_start(MediaRequest::Gif {
            path: clip.clone(),
            start,
            end,
            quality: Quality::Standard,
        })
        .unwrap()
        .remove(0)
    };
    let long = finished(&mut rx, &gif(0.0, 90.0).id).await;
    assert_eq!(long.state, JobState::Failed);
    assert_eq!(long.problem, Some(MediaProblem::TooLong));
    let good = finished(&mut rx, &gif(70.0, 73.0).id).await;
    assert_eq!(good.state, JobState::Done, "{good:?}");
    assert_eq!(
        good.output.as_deref(),
        Some(dir.path().join("clip (1.10-1.13).gif").as_path())
    );
    // The same part again: the first one stays.
    let twice = finished(&mut rx, &gif(70.0, 73.0).id).await;
    assert_ne!(twice.output, good.output);

    let left = core.media_dismiss(&long.id);
    assert_eq!(left.len(), 2);
    assert!(left.iter().all(|j| j.id != long.id));
    assert_eq!(core.media_dismiss("nothing").len(), 2);
    // One that runs isn't thrown away by the cross meant for a finished one.
    let runs = gif(0.0, 60.0);
    assert_eq!(core.media_dismiss(&runs.id).len(), 3);
    core.media_cancel(&runs.id);
    finished(&mut rx, &runs.id).await;
    assert_eq!(core.media_dismiss(&runs.id).len(), 2);
}
