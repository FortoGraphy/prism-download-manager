//! ffmpeg invocation for remuxing/muxing media tracks into MP4.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use crate::error::EngineError;

/// The ffmpeg executable to use.
pub(crate) fn ffmpeg_path(configured: Option<&Path>) -> PathBuf {
    configured
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("ffmpeg"))
}

fn command(ffmpeg: &Path) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(ffmpeg);
    cmd.stdin(Stdio::null()).kill_on_drop(true);
    crate::util::use_system_env_async(&mut cmd);
    #[cfg(windows)]
    {
        // CREATE_NO_WINDOW: no console window flashing up from a GUI app.
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

/// Runs ffmpeg to its end: a program, or the one inside the app (see [`crate::toolhost`]).
async fn output<S: AsRef<std::ffi::OsStr>>(
    ffmpeg: &Path,
    args: impl IntoIterator<Item = S>,
) -> std::io::Result<std::process::Output> {
    if crate::toolhost::is_in_app(ffmpeg) {
        let args = args
            .into_iter()
            .map(|a| a.as_ref().to_string_lossy().into_owned())
            .collect();
        return crate::toolhost::InAppRun::start(ffmpeg, args)?
            .output()
            .await;
    }
    command(ffmpeg)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .await
}

/// Whether ffmpeg can be executed.
pub(crate) async fn available(ffmpeg: &Path) -> bool {
    if crate::toolhost::is_in_app(ffmpeg) {
        return true;
    }
    command(ffmpeg)
        .arg("-version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await
        .is_ok_and(|s| s.success())
}

/// Whether `ffmpeg`'s MP4 muxer knows `-movie_timescale` (ffmpeg 5.0 and newer). An older one
/// (Ubuntu 22.04 ships 4.4) stops at the unknown option, and writes 1000 by itself anyway.
/// The answer is kept per executable; a failed check isn't kept.
async fn knows_movie_timescale(ffmpeg: &Path) -> bool {
    use std::collections::HashMap;
    use std::sync::{LazyLock, Mutex};
    static KNOWN: LazyLock<Mutex<HashMap<PathBuf, bool>>> = LazyLock::new(Default::default);
    if let Some(known) = KNOWN.lock().ok().and_then(|k| k.get(ffmpeg).copied()) {
        return known;
    }
    let Ok(out) = output(ffmpeg, ["-hide_banner", "-h", "muxer=mp4"]).await else {
        return false;
    };
    let known = [&out.stdout, &out.stderr]
        .iter()
        .any(|o| String::from_utf8_lossy(o).contains("-movie_timescale"));
    if let Ok(mut k) = KNOWN.lock() {
        k.insert(ffmpeg.to_path_buf(), known);
    }
    known
}

/// The ffmpeg arguments for [`mux`]; `timescale`: the ffmpeg knows `-movie_timescale`. `audio`:
/// the streams to take the sound from.
fn mux_args(inputs: &[PathBuf], audio: &[&str], out: &Path, timescale: bool) -> Vec<OsString> {
    let mut a: Vec<OsString> = ["-hide_banner", "-loglevel", "error", "-nostdin", "-y"]
        .map(OsString::from)
        .into();
    for i in inputs {
        a.extend(["-i".into(), i.into()]);
    }
    a.extend(["-map", "0:v?"].map(OsString::from));
    for from in audio {
        a.extend(["-map", from].map(OsString::from));
    }
    a.extend(["-c", "copy"].map(OsString::from));
    if timescale {
        // ffmpeg 9.1's automatic movie timescale breaks the audio of long files on Apple's
        // players (64-bit edit lists, #241).
        a.extend(["-movie_timescale", "1000"].map(OsString::from));
    }
    a.extend(["-movflags", "+faststart", "-f", "mp4"].map(OsString::from));
    a.push(out.into());
    a
}

/// Muxes one track (video, possibly with audio) or two tracks (video + separate audio) into
/// an MP4 at `out` without re-encoding.
pub(crate) async fn mux(ffmpeg: &Path, inputs: &[PathBuf], out: &Path) -> Result<(), EngineError> {
    if inputs.len() == 1 {
        return run_mux(ffmpeg, inputs, &["0:a?"], out).await;
    }
    // The second track must give the sound. When it has none, whatever sound there is goes in:
    // a video that came out silent must not pass for a good one (#447).
    match run_mux(ffmpeg, inputs, &["1:a"], out).await {
        Ok(()) => Ok(()),
        Err(e) => {
            tracing::warn!("no sound from the stream's audio track: {e}");
            run_mux(ffmpeg, inputs, &["0:a?", "1:a?"], out).await
        }
    }
}

async fn run_mux(
    ffmpeg: &Path,
    inputs: &[PathBuf],
    audio: &[&str],
    out: &Path,
) -> Result<(), EngineError> {
    let timescale = knows_movie_timescale(ffmpeg).await;
    let output = output(ffmpeg, mux_args(inputs, audio, out, timescale))
        .await
        .map_err(|e| EngineError::Remux {
            message: format!("cannot run {}: {e}", ffmpeg.display()),
        })?;
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        let tail: String = err
            .lines()
            .rev()
            .take(5)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join(" | ");
        let _ = std::fs::remove_file(out);
        return Err(EngineError::Remux {
            message: format!("exit {}: {tail}", output.status),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mux_args_pin_the_movie_timescale() {
        // ffmpeg 9.1 picks the timescale itself; a long file then gets 64-bit edit lists that
        // Apple's players truncate, cutting the audio short.
        let a = mux_args(
            &[PathBuf::from("v.mp4"), PathBuf::from("a.m4a")],
            &["1:a"],
            Path::new("o.mp4"),
            true,
        );
        let a: Vec<&str> = a.iter().map(|s| s.to_str().unwrap()).collect();
        assert_eq!(
            &a[a.len() - 9..],
            [
                "-c",
                "copy",
                "-movie_timescale",
                "1000",
                "-movflags",
                "+faststart",
                "-f",
                "mp4",
                "o.mp4"
            ]
        );
        assert_eq!(&a[5..9], ["-i", "v.mp4", "-i", "a.m4a"]);
        // ffmpeg 4.4 doesn't know the option and writes 1000 anyway.
        let a = mux_args(
            &[PathBuf::from("v.mp4")],
            &["0:a?"],
            Path::new("o.mp4"),
            false,
        );
        assert!(!a.iter().any(|s| s == "-movie_timescale"));
        assert!(a.iter().any(|s| s == "+faststart"));
    }
}
