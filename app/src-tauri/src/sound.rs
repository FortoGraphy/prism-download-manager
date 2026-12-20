//! Linux (#41, #45, #49): Prism's sounds play through the system's own player (PipeWire,
//! PulseAudio or ALSA) instead of in the windows. WebKitGTK plays audio with GStreamer inside a
//! window's web process, and on some systems the windows stopped updating and took no clicks
//! right when a download finished or failed or a queue ended: the moments Prism plays a sound,
//! from every open window at once. Here a sound plays once, in a process of its own, and a
//! player that hangs can't take a window with it.
//!
//! Windows and macOS play them in the main window (`playSound` in app/src/lib/store.ts), and
//! here while there's no main window: some time after Prism went to the tray it's closed to free
//! memory (#11), and no sound played then.

use std::path::{Path, PathBuf};
#[cfg(not(windows))]
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// Bumped for every sound: a player still playing an older one stops (#190), so picking sounds
/// one after another in Settings doesn't play them over each other.
static LATEST: AtomicU64 = AtomicU64::new(0);

/// A sound of the user's own plays this long at most (#190); Prism's own are shorter.
pub const CUSTOM_MAX: Duration = Duration::from_secs(5);

/// The sounds, as in app/public/sounds (the windows' copies are inside the app, not on disk).
const SOUNDS: &[(&str, &[u8])] = &[
    (
        "complete",
        include_bytes!("../../public/sounds/complete.wav"),
    ),
    ("failed", include_bytes!("../../public/sounds/failed.wav")),
    ("queue", include_bytes!("../../public/sounds/queue.wav")),
    (
        "complete-cascade",
        include_bytes!("../../public/sounds/complete-cascade.wav"),
    ),
    (
        "complete-droplet",
        include_bytes!("../../public/sounds/complete-droplet.wav"),
    ),
    (
        "complete-glide",
        include_bytes!("../../public/sounds/complete-glide.wav"),
    ),
    (
        "complete-harp",
        include_bytes!("../../public/sounds/complete-harp.wav"),
    ),
    (
        "complete-kalimba",
        include_bytes!("../../public/sounds/complete-kalimba.wav"),
    ),
    (
        "complete-music-box",
        include_bytes!("../../public/sounds/complete-music-box.wav"),
    ),
    (
        "complete-pop",
        include_bytes!("../../public/sounds/complete-pop.wav"),
    ),
    (
        "complete-prism",
        include_bytes!("../../public/sounds/complete-prism.wav"),
    ),
    (
        "complete-snap",
        include_bytes!("../../public/sounds/complete-snap.wav"),
    ),
    (
        "complete-sparkle",
        include_bytes!("../../public/sounds/complete-sparkle.wav"),
    ),
];

/// A player that hasn't finished a sound this long after starting it is stopped.
const PLAY_TIMEOUT: Duration = Duration::from_secs(10);

/// The sound (file name without .wav) that plays for `kind`, as `soundFile` in
/// app/src/lib/sounds.ts: an unknown complete sound falls back to the classic one.
pub fn sound_file(kind: &str, complete_sound: &str) -> &'static str {
    let name = match kind {
        "failed" => "failed".to_string(),
        "queue" => "queue".to_string(),
        "added" => "complete-pop".to_string(),
        _ => format!("complete-{complete_sound}"),
    };
    SOUNDS
        .iter()
        .map(|(n, _)| *n)
        .find(|n| *n == name)
        .unwrap_or("complete")
}

/// The players to try, in order, for `path` at `volume` (0–1).
#[cfg(target_os = "macos")]
fn players(path: &Path, volume: f32) -> Vec<(&'static str, Vec<String>)> {
    let file = path.to_string_lossy().into_owned();
    vec![(
        "/usr/bin/afplay",
        vec!["-v".into(), format!("{volume:.2}"), file],
    )]
}

/// The players to try, in order, for `path` at `volume` (0–1).
#[cfg(not(any(windows, target_os = "macos")))]
fn players(path: &Path, volume: f32) -> Vec<(&'static str, Vec<String>)> {
    let file = path.to_string_lossy().into_owned();
    vec![
        (
            "pw-play",
            vec!["--volume".into(), format!("{volume:.2}"), file.clone()],
        ),
        (
            "paplay",
            vec![
                format!("--volume={}", (volume * 65536.0).round() as u32),
                file.clone(),
            ],
        ),
        ("aplay", vec!["-q".into(), file]),
    ]
}

/// Writes the sound next to Prism's data the first time it's needed.
fn sound_path(name: &str) -> Option<PathBuf> {
    let bytes = SOUNDS.iter().find(|(n, _)| *n == name)?.1;
    let dir = prism_core::paths::data_dir().join("sounds");
    let path = dir.join(format!("{name}.wav"));
    let current = std::fs::metadata(&path).is_ok_and(|m| m.len() == bytes.len() as u64);
    if !current {
        std::fs::create_dir_all(&dir).ok()?;
        let tmp = dir.join(format!("{name}.wav.tmp"));
        std::fs::write(&tmp, bytes).ok()?;
        std::fs::rename(&tmp, &path).ok()?;
    }
    Some(path)
}

/// Plays `kind`'s sound on a thread of its own: the first player that is installed and plays it.
/// A file of the user's own (#67) plays first; if no player can play it, Prism's sound does.
pub fn play(kind: &str, complete_sound: &str, volume: f32, custom: Option<PathBuf>) {
    let name = sound_file(kind, complete_sound);
    let volume = if volume.is_finite() {
        volume.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let turn = LATEST.fetch_add(1, Ordering::SeqCst) + 1;
    std::thread::spawn(move || {
        if let Some(custom) = custom.filter(|p| p.is_file())
            && play_file(&custom, volume, turn, Some(CUSTOM_MAX))
        {
            return;
        }
        let Some(path) = sound_path(name) else {
            tracing::warn!("could not write the sound {name}");
            return;
        };
        if !play_file(&path, volume, turn, None) {
            tracing::info!("no audio player could play the {name} sound");
        }
    });
}

/// Plays `path` through Windows itself (MCI, which plays what the system has codecs for); false
/// if it can't. Stops as below.
#[cfg(windows)]
fn play_file(path: &Path, volume: f32, turn: u64, cap: Option<Duration>) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Media::Multimedia::mciSendStringW;
    let send = |parts: &[&std::ffi::OsStr]| -> Option<String> {
        let mut command: Vec<u16> = parts.iter().flat_map(|p| p.encode_wide()).collect();
        command.push(0);
        let mut answer = [0u16; 64];
        // SAFETY: both strings are ours and NUL-terminated, the length is the buffer's, and no
        // window is told about anything.
        let error = unsafe {
            mciSendStringW(
                command.as_ptr(),
                answer.as_mut_ptr(),
                answer.len() as u32,
                std::ptr::null_mut(),
            )
        };
        let end = answer.iter().position(|c| *c == 0).unwrap_or(0);
        (error == 0).then(|| String::from_utf16_lossy(&answer[..end]))
    };
    let say = |command: String| send(&[command.as_ref()]);
    let name = format!("prism{turn}");
    let close = format!("\" type mpegvideo alias {name}");
    if send(&["open \"".as_ref(), path.as_os_str(), close.as_ref()]).is_none() {
        return false;
    }
    // 0–1000.
    say(format!(
        "setaudio {name} volume to {}",
        (volume * 1000.0).round() as u32
    ));
    let started = Instant::now();
    let played = say(format!("play {name}")).is_some();
    while played
        && LATEST.load(Ordering::SeqCst) == turn
        && started.elapsed() < cap.unwrap_or(PLAY_TIMEOUT)
        && say(format!("status {name} mode")).is_some_and(|m| m == "playing")
    {
        std::thread::sleep(Duration::from_millis(50));
    }
    say(format!("close {name}"));
    played
}

/// Plays `path` with the first installed player that manages to; false if none did. A player
/// still going after `cap` is stopped and counts as having played; one still going when a newer
/// sound starts (`turn` is no longer the latest) is stopped too.
#[cfg(not(windows))]
fn play_file(path: &Path, volume: f32, turn: u64, cap: Option<Duration>) -> bool {
    for (exe, args) in players(path, volume) {
        let mut cmd = Command::new(exe);
        cmd.args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        // The system's player with the system's libraries, not the AppImage's (#343).
        prism_core::platform::use_system_env(&mut cmd);
        let child = cmd.spawn();
        let Ok(mut child) = child else {
            continue; // not installed
        };
        let started = Instant::now();
        let done = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status.success(),
                Ok(None)
                    if LATEST.load(Ordering::SeqCst) != turn
                        || cap.is_some_and(|c| started.elapsed() >= c) =>
                {
                    let _ = child.kill();
                    let _ = child.wait();
                    break true;
                }
                Ok(None) if started.elapsed() < PLAY_TIMEOUT => {
                    std::thread::sleep(Duration::from_millis(50))
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break false;
                }
            }
        };
        if done {
            return true;
        }
        // Installed but no sound server for it (pw-play without PipeWire…): the next one.
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_sound_as_the_windows_would_play() {
        assert_eq!(sound_file("complete", "classic"), "complete");
        assert_eq!(sound_file("complete", "kalimba"), "complete-kalimba");
        assert_eq!(sound_file("complete", "music-box"), "complete-music-box");
        assert_eq!(sound_file("complete", "nope"), "complete");
        assert_eq!(sound_file("failed", "kalimba"), "failed");
        assert_eq!(sound_file("queue", "pop"), "queue");
        assert_eq!(sound_file("added", "kalimba"), "complete-pop");
        for (name, bytes) in SOUNDS {
            assert!(bytes.starts_with(b"RIFF"), "{name} is a WAV file");
        }
    }

    /// Windows plays a sound without any window (Prism in the tray). Silent here: volume 0.
    #[cfg(windows)]
    #[test]
    fn windows_plays_a_file_of_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("zvuk přidání.wav");
        let pop = SOUNDS.iter().find(|(n, _)| *n == "complete-pop").unwrap().1;
        std::fs::write(&path, pop).unwrap();
        let text = dir.path().join("not a sound.wav");
        std::fs::write(&text, "nothing").unwrap();
        assert!(!play_file(&text, 0.0, u64::MAX, None));
        assert!(!play_file(
            &dir.path().join("gone.wav"),
            0.0,
            u64::MAX,
            None
        ));
        if !play_file(&path, 0.0, u64::MAX, None) {
            eprintln!("SKIPPED: this computer has no sound device");
        }
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    #[test]
    fn players_get_the_volume_they_understand() {
        let p = players(Path::new("/tmp/a.wav"), 0.6);
        assert_eq!(p[0].1, ["--volume", "0.60", "/tmp/a.wav"]);
        assert_eq!(p[1].1, ["--volume=39322", "/tmp/a.wav"]);
        assert_eq!(p[2].1, ["-q", "/tmp/a.wav"]);
    }
}
