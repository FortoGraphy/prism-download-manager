//! Helpers for the application layer: batch URL pattern expansion.

/// Maximum number of URLs a pattern may expand to.
pub const MAX_BATCH_EXPANSION: usize = 10_000;

/// Batch pattern errors.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BatchError {
    /// The pattern expands to more than [`MAX_BATCH_EXPANSION`] URLs.
    #[error("pattern expands to {count} URLs (limit {MAX_BATCH_EXPANSION})")]
    TooMany {
        /// Number of URLs the pattern would produce (saturating).
        count: u64,
    },
    /// A range is syntactically a pattern but invalid (e.g. step 0, mixed letter case).
    #[error("invalid range [{0}]")]
    InvalidRange(String),
}

#[derive(Debug, Clone)]
enum Part {
    Literal(String),
    Choices(Vec<String>),
}

/// Expands batch patterns in `pattern`:
///
/// * `[1-10]` → `1`, `2`, …, `10`
/// * `[001-100]` → zero-padded to the width of the bounds (`001` … `100`)
/// * `[1-10:2]` → step 2 (`1, 3, 5, 7, 9`); descending ranges (`[10-1]`) count down
/// * `[a-z]`, `[A-F]` → letters (step allowed: `[a-z:2]`)
///
/// Several patterns produce the cartesian product (leftmost varies slowest). Brackets whose
/// content is not a range (e.g. IPv6 hosts like `[::1]`) are kept literally. A pattern without
/// ranges expands to itself.
pub fn expand_batch_pattern(pattern: &str) -> Result<Vec<String>, BatchError> {
    let parts = parse(pattern)?;
    let mut count: u64 = 1;
    for p in &parts {
        if let Part::Choices(c) = p {
            count = count.saturating_mul(c.len() as u64);
        }
    }
    if count > MAX_BATCH_EXPANSION as u64 {
        return Err(BatchError::TooMany { count });
    }
    let mut out = vec![String::new()];
    for p in &parts {
        match p {
            Part::Literal(l) => out.iter_mut().for_each(|s| s.push_str(l)),
            Part::Choices(c) => {
                let mut next = Vec::with_capacity(out.len() * c.len());
                for prefix in &out {
                    for choice in c {
                        next.push(format!("{prefix}{choice}"));
                    }
                }
                out = next;
            }
        }
    }
    Ok(out)
}

fn parse(pattern: &str) -> Result<Vec<Part>, BatchError> {
    let mut parts = Vec::new();
    let mut lit = String::new();
    let mut rest = pattern;
    while let Some(open) = rest.find('[') {
        lit.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        match after.find(']') {
            Some(close) => {
                let inner = &after[..close];
                match parse_range(inner)? {
                    Some(choices) => {
                        if !lit.is_empty() {
                            parts.push(Part::Literal(std::mem::take(&mut lit)));
                        }
                        parts.push(Part::Choices(choices));
                    }
                    None => {
                        lit.push('[');
                        lit.push_str(inner);
                        lit.push(']');
                    }
                }
                rest = &after[close + 1..];
            }
            None => {
                lit.push_str(&rest[open..]);
                rest = "";
            }
        }
    }
    lit.push_str(rest);
    if !lit.is_empty() {
        parts.push(Part::Literal(lit));
    }
    Ok(parts)
}

/// `Ok(None)` when `inner` is not range syntax at all.
fn parse_range(inner: &str) -> Result<Option<Vec<String>>, BatchError> {
    let (range, step) = match inner.split_once(':') {
        Some((r, s)) => (r, Some(s)),
        None => (inner, None),
    };
    let Some((a, b)) = range.split_once('-') else {
        return Ok(None);
    };
    let invalid = || BatchError::InvalidRange(inner.to_string());
    let step: u64 = match step {
        None => 1,
        Some(s) if s.chars().all(|c| c.is_ascii_digit()) && !s.is_empty() => {
            s.parse().map_err(|_| invalid())?
        }
        Some(_) => return Ok(None),
    };
    let numeric = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    let letter = |s: &str| s.len() == 1 && s.chars().all(|c| c.is_ascii_alphabetic());
    if numeric(a) && numeric(b) {
        if step == 0 {
            return Err(invalid());
        }
        let (x, y): (u64, u64) = (
            a.parse().map_err(|_| invalid())?,
            b.parse().map_err(|_| invalid())?,
        );
        let width = if (a.len() > 1 && a.starts_with('0')) || (b.len() > 1 && b.starts_with('0')) {
            a.len().max(b.len())
        } else {
            0
        };
        let span = x.abs_diff(y) / step + 1;
        if span > MAX_BATCH_EXPANSION as u64 {
            return Err(BatchError::TooMany { count: span });
        }
        let values = (0..span).map(|i| if x <= y { x + i * step } else { x - i * step });
        return Ok(Some(values.map(|v| format!("{v:0width$}")).collect()));
    }
    if letter(a) && letter(b) {
        let (x, y) = (a.as_bytes()[0], b.as_bytes()[0]);
        if step == 0 || x.is_ascii_uppercase() != y.is_ascii_uppercase() {
            return Err(invalid());
        }
        let span = u64::from(x.abs_diff(y)) / step + 1;
        let values = (0..span).map(|i| {
            let i = (i * step) as u8;
            (if x <= y { x + i } else { x - i }) as char
        });
        return Ok(Some(values.map(String::from).collect()));
    }
    Ok(None)
}

/// Variables an AppImage's start script points into the AppImage's own folder (`$APPDIR`): its
/// libraries, GTK and GStreamer modules, data folders and tools.
const APPIMAGE_VARS: &[&str] = &[
    "LD_LIBRARY_PATH",
    "LD_PRELOAD",
    "PATH",
    "XDG_DATA_DIRS",
    "XDG_CONFIG_DIRS",
    "GTK_PATH",
    "GTK_EXE_PREFIX",
    "GTK_DATA_PREFIX",
    "GTK_IM_MODULE_FILE",
    "GDK_PIXBUF_MODULE_FILE",
    "GDK_PIXBUF_MODULEDIR",
    "GIO_MODULE_DIR",
    "GIO_EXTRA_MODULES",
    "GSETTINGS_SCHEMA_DIR",
    "GI_TYPELIB_PATH",
    "GST_PLUGIN_PATH",
    "GST_PLUGIN_PATH_1_0",
    "GST_PLUGIN_SYSTEM_PATH",
    "GST_PLUGIN_SYSTEM_PATH_1_0",
    "GST_PLUGIN_SCANNER",
    "GST_PLUGIN_SCANNER_1_0",
    "PYTHONHOME",
    "PYTHONPATH",
    "PERLLIB",
    "QT_PLUGIN_PATH",
];

/// What a program of the system needs changed in Prism's environment to run as it would outside
/// Prism: started from the AppImage, the variables that point into the AppImage, without those
/// folders (`None`: unset). Empty outside an AppImage.
///
/// A program of the system that loads the AppImage's libraries fails: ClamAV's `clamscan` found
/// the AppImage's older OpenSSL and stopped (#343).
pub fn system_env() -> Vec<(&'static str, Option<std::ffi::OsString>)> {
    #[cfg(target_os = "linux")]
    if std::env::var_os("APPIMAGE").is_some_and(|v| !v.is_empty())
        && let Some(dir) = std::env::var("APPDIR").ok().filter(|d| !d.is_empty())
    {
        return without_dir(&dir, |k| std::env::var(k).ok());
    }
    Vec::new()
}

/// `system_env` for the folder `dir`: each variable from `get` without its entries under `dir`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn without_dir(
    dir: &str,
    get: impl Fn(&str) -> Option<String>,
) -> Vec<(&'static str, Option<std::ffi::OsString>)> {
    let dir = dir.trim_end_matches('/');
    let inside = |entry: &str| entry == dir || entry.starts_with(&format!("{dir}/"));
    APPIMAGE_VARS
        .iter()
        .filter_map(|&k| {
            let value = get(k)?;
            let kept: Vec<&str> = value.split(':').filter(|e| !inside(e)).collect();
            if kept.len() == value.split(':').count() {
                return None;
            }
            let kept: Vec<&str> = kept.into_iter().filter(|e| !e.is_empty()).collect();
            Some((k, (!kept.is_empty()).then(|| kept.join(":").into())))
        })
        .collect()
}

/// Gives `cmd` the environment of [`system_env`].
pub fn use_system_env(cmd: &mut std::process::Command) {
    for (k, v) in system_env() {
        match v {
            Some(v) => cmd.env(k, v),
            None => cmd.env_remove(k),
        };
    }
}

/// [`use_system_env`] for a Tokio command.
pub fn use_system_env_async(cmd: &mut tokio::process::Command) {
    for (k, v) in system_env() {
        match v {
            Some(v) => cmd.env(k, v),
            None => cmd.env_remove(k),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_programs_lose_the_appimage_folders() {
        let env = |k: &str| match k {
            "LD_LIBRARY_PATH" => {
                Some("/tmp/.mount_Prism_x/usr/lib:/tmp/.mount_Prism_x/usr/lib64".into())
            }
            "PATH" => Some("/tmp/.mount_Prism_x/usr/bin:/usr/local/bin:/usr/bin".into()),
            "XDG_DATA_DIRS" => Some("/usr/share:/tmp/.mount_Prism_x/usr/share".into()),
            "GTK_PATH" => Some("/tmp/.mount_Prism_x/usr/lib/gtk-3.0".into()),
            // Not inside: a folder whose name only starts the same, and an unrelated variable.
            "GI_TYPELIB_PATH" => Some("/tmp/.mount_Prism_xy/lib".into()),
            "PYTHONPATH" => Some("/home/me/py".into()),
            _ => None,
        };
        let mut got = without_dir("/tmp/.mount_Prism_x/", env);
        got.sort();
        assert_eq!(
            got,
            vec![
                ("GTK_PATH", None),
                ("LD_LIBRARY_PATH", None),
                ("PATH", Some("/usr/local/bin:/usr/bin".into())),
                ("XDG_DATA_DIRS", Some("/usr/share".into())),
            ]
        );
        // Outside an AppImage nothing changes.
        assert!(system_env().is_empty() || std::env::var_os("APPIMAGE").is_some());
    }

    #[test]
    fn numeric_padding_and_step() {
        let v = expand_batch_pattern("http://h/file[001-100].zip").unwrap();
        assert_eq!(v.len(), 100);
        assert_eq!(v[0], "http://h/file001.zip");
        assert_eq!(v[99], "http://h/file100.zip");
        assert_eq!(
            expand_batch_pattern("x[1-10:3]").unwrap(),
            vec!["x1", "x4", "x7", "x10"]
        );
        assert_eq!(
            expand_batch_pattern("x[3-1]").unwrap(),
            vec!["x3", "x2", "x1"]
        );
        assert_eq!(
            expand_batch_pattern("[8-11]").unwrap(),
            vec!["8", "9", "10", "11"]
        );
    }

    #[test]
    fn letters_and_product() {
        assert_eq!(expand_batch_pattern("[a-c]").unwrap(), vec!["a", "b", "c"]);
        assert_eq!(
            expand_batch_pattern("[A-E:2]").unwrap(),
            vec!["A", "C", "E"]
        );
        let v = expand_batch_pattern("u/[a-b]/[1-3].jpg").unwrap();
        assert_eq!(
            v,
            vec![
                "u/a/1.jpg",
                "u/a/2.jpg",
                "u/a/3.jpg",
                "u/b/1.jpg",
                "u/b/2.jpg",
                "u/b/3.jpg"
            ]
        );
    }

    #[test]
    fn literals_and_errors() {
        assert_eq!(
            expand_batch_pattern("http://[::1]:8080/a").unwrap(),
            vec!["http://[::1]:8080/a"]
        );
        assert_eq!(
            expand_batch_pattern("no pattern").unwrap(),
            vec!["no pattern"]
        );
        assert_eq!(
            expand_batch_pattern("open [1-2").unwrap(),
            vec!["open [1-2"]
        );
        assert!(matches!(
            expand_batch_pattern("[1-5:0]"),
            Err(BatchError::InvalidRange(_))
        ));
        assert!(matches!(
            expand_batch_pattern("[a-Z]"),
            Err(BatchError::InvalidRange(_))
        ));
        assert!(matches!(
            expand_batch_pattern("[1-20000]"),
            Err(BatchError::TooMany { .. })
        ));
        assert!(matches!(
            expand_batch_pattern("[1-200][1-100]"),
            Err(BatchError::TooMany { count: 20000 })
        ));
        assert_eq!(
            expand_batch_pattern("[1-100][1-100]").unwrap().len(),
            10_000
        );
    }
}
