//! Launch at startup from an extracted AppImage (#256).
//!
//! The autostart plugin registers `$APPIMAGE` when there is one and the running binary
//! otherwise. An extracted AppImage has no `$APPIMAGE`, so the entry pointed at
//! `AppDir/usr/bin/prism`, which skips `AppRun`: at login WebKitGTK then looked for its helper
//! processes in the wrong place and Prism crashed. The entry is pointed at `AppRun` instead.

use std::path::Path;
#[cfg(target_os = "linux")]
use std::path::PathBuf;

/// The `AppRun` of the extracted AppImage this process runs from, if it runs from one.
#[cfg(target_os = "linux")]
fn extracted_apprun() -> Option<(PathBuf, PathBuf)> {
    // A mounted AppImage has `$APPIMAGE`, and the plugin already registers that file.
    if std::env::var_os("APPIMAGE").is_some_and(|v| !v.is_empty()) {
        return None;
    }
    let appdir = PathBuf::from(std::env::var_os("APPDIR").filter(|v| !v.is_empty())?);
    let apprun = appdir.join("AppRun");
    if !apprun.is_file() {
        return None;
    }
    let exe = std::env::current_exe().ok()?;
    let exe = exe.canonicalize().unwrap_or(exe);
    exe.starts_with(appdir.canonicalize().ok()?)
        .then_some((appdir, apprun))
}

/// Point the login entry at `AppRun` when Prism runs from an extracted AppImage. Call it after
/// the autostart entry was created; it leaves every other install alone.
#[cfg(target_os = "linux")]
pub fn fix_autostart_entry(app_name: &str) {
    let Some((appdir, apprun)) = extracted_apprun() else {
        return;
    };
    let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) else {
        return;
    };
    let file = Path::new(&home)
        .join(".config/autostart")
        .join(format!("{app_name}.desktop"));
    let Ok(text) = std::fs::read_to_string(&file) else {
        return;
    };
    if let Some(fixed) = with_exec(&text, &exec_line(&appdir, &apprun))
        && let Err(e) = std::fs::write(&file, fixed)
    {
        tracing::warn!("could not point {} at AppRun: {e}", file.display());
    }
}

/// `Exec=` for the entry: `AppRun --background` with `APPDIR` set, like the menu launcher.
fn exec_line(appdir: &Path, apprun: &Path) -> String {
    format!(
        "Exec=env {} {} --background",
        quote(&format!("APPDIR={}", appdir.display())),
        quote(&apprun.display().to_string())
    )
}

/// One argument of a desktop entry's `Exec` key: double quotes, the four reserved characters
/// escaped, then every backslash doubled for the string value and `%` for the field codes.
fn quote(arg: &str) -> String {
    let mut quoted = String::with_capacity(arg.len() + 2);
    quoted.push('"');
    for c in arg.chars() {
        match c {
            '"' | '`' | '$' => {
                quoted.push_str(r"\\");
                quoted.push(c);
            }
            '\\' => quoted.push_str(r"\\\\"),
            '%' => quoted.push_str("%%"),
            c => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}

/// The entry with its `Exec` line replaced, or `None` when it already has that line.
fn with_exec(text: &str, exec: &str) -> Option<String> {
    let mut changed = false;
    let lines: Vec<&str> = text
        .lines()
        .map(|line| {
            if line.starts_with("Exec=") && line != exec {
                changed = true;
                exec
            } else {
                line
            }
        })
        .collect();
    changed.then(|| {
        let mut out = lines.join("\n");
        if text.ends_with('\n') {
            out.push('\n');
        }
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entry_points_at_apprun() {
        let exec = exec_line(
            Path::new("/home/me/Apps/Prism AppDir"),
            Path::new("/home/me/Apps/Prism AppDir/AppRun"),
        );
        assert_eq!(
            exec,
            r#"Exec=env "APPDIR=/home/me/Apps/Prism AppDir" "/home/me/Apps/Prism AppDir/AppRun" --background"#
        );
        assert_eq!(quote(r#"a"b$c%d\e"#), r#""a\\"b\\$c%%d\\\\e""#);

        let entry = "[Desktop Entry]\nType=Application\nName=Prism\nExec=/x/usr/bin/prism --background\nTerminal=false";
        let fixed = with_exec(entry, &exec).unwrap();
        assert!(fixed.contains(&exec));
        assert!(!fixed.contains("usr/bin/prism"));
        assert!(fixed.starts_with("[Desktop Entry]\n") && fixed.ends_with("Terminal=false"));
        // Already fixed: nothing to write.
        assert_eq!(with_exec(&fixed, &exec), None);
    }
}
