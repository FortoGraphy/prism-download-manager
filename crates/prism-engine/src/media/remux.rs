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
    #[cfg(windows)]
    {
        // CREATE_NO_WINDOW: no console window flashing up from a GUI app.
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

/// Whether ffmpeg can be executed.
pub(crate) async fn available(ffmpeg: &Path) -> bool {
    command(ffmpeg)
        .arg("-version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await
        .is_ok_and(|s| s.success())
}

/// The ffmpeg arguments for [`mux`].
fn mux_args(inputs: &[PathBuf], out: &Path) -> Vec<OsString> {
    let mut a: Vec<OsString> = ["-hide_banner", "-loglevel", "error", "-nostdin", "-y"]
        .map(OsString::from)
        .into();
    for i in inputs {
        a.extend(["-i".into(), i.into()]);
    }
    let audio_from = if inputs.len() == 1 { "0:a?" } else { "1:a?" };
    a.extend(["-map", "0:v?", "-map", audio_from].map(OsString::from));
    // `-movie_timescale 1000`: ffmpeg 9.1's automatic value breaks audio on Apple players
    // for long files (64-bit edit lists). Needs ffmpeg 4.4 or newer.
    a.extend(
        [
            "-c",
            "copy",
            "-movie_timescale",
            "1000",
            "-movflags",
            "+faststart",
            "-f",
            "mp4",
        ]
        .map(OsString::from),
    );
    a.push(out.into());
    a
}

/// Muxes one track (video, possibly with audio) or two tracks (video + separate audio) into
/// an MP4 at `out` without re-encoding.
pub(crate) async fn mux(ffmpeg: &Path, inputs: &[PathBuf], out: &Path) -> Result<(), EngineError> {
    let output = command(ffmpeg)
        .args(mux_args(inputs, out))
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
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
            Path::new("o.mp4"),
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
    }
}
