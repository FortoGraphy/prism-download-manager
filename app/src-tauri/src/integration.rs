//! Browser integration: native messaging host registration and status.

use prism_native_host::registration::{self, Browser, Locations, RegisterOptions};
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::atomic::{AtomicU64, Ordering};
use tauri::{AppHandle, Manager};

/// The host executable shipped next to the app binary.
pub fn bundled_host_path() -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_default();
    let name = if cfg!(windows) {
        "prism-native-host.exe"
    } else {
        "prism-native-host"
    };
    exe.parent()
        .map(|d| d.join(name))
        .unwrap_or_else(|| PathBuf::from(name))
}

/// Host path that browsers should launch. Inside an AppImage the mount point changes on
/// every run, so the host is copied to a stable location in the data dir and the
/// AppImage path is recorded in `<data dir>/app-path` for the host to start the app.
pub fn host_path() -> PathBuf {
    // Microsoft Store install: the alias keeps its path when the Store updates the package.
    if let Some(alias) = crate::packaged::host_alias() {
        return alias;
    }
    let bundled = bundled_host_path();
    if let Some(appimage) = std::env::var_os("APPIMAGE") {
        let data = prism_core::paths::data_dir();
        let stable = data.join("bin").join("prism-native-host");
        let copy = || -> std::io::Result<()> {
            copy_if_changed(&bundled, &stable)?;
            std::fs::write(data.join("app-path"), appimage.to_string_lossy().as_bytes())
        };
        match copy() {
            Ok(()) => return stable,
            Err(e) => tracing::warn!("could not install stable native host copy: {e}"),
        }
    }
    bundled
}

/// Whether the host is there. An app execution alias (Store installs) is a reparse point that
/// `exists()` can't follow, so it counts when the link itself is present.
fn host_present(host: &std::path::Path) -> bool {
    host.exists() || std::fs::symlink_metadata(host).is_ok()
}

/// Copies `src` over `dst` when the bytes differ. A size-only check misses an update that
/// rebuilt the host with the same length but different content.
fn copy_if_changed(src: &Path, dst: &Path) -> std::io::Result<()> {
    static NEXT_TMP: AtomicU64 = AtomicU64::new(0);
    let same_len = match (std::fs::metadata(src), std::fs::metadata(dst)) {
        (Ok(src), Ok(dst)) => src.len() == dst.len(),
        _ => false,
    };
    if same_len
        && let (Ok(old), Ok(new)) = (std::fs::read(dst), std::fs::read(src))
        && old == new
    {
        return Ok(());
    }
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = dst.with_extension(format!(
        "tmp.{}.{}",
        std::process::id(),
        NEXT_TMP.fetch_add(1, Ordering::Relaxed)
    ));
    let result = std::fs::copy(src, &tmp).and_then(|_| std::fs::rename(&tmp, dst));
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// Copies the bundled native host to a stable location inside Prism's data dir, where a
/// sandboxed browser can execute it after the user grants read-only access.
fn ensure_flatpak_helper() -> Result<PathBuf, String> {
    let data = prism_core::paths::data_dir();
    let bundled = bundled_host_path();
    if !host_present(&bundled) {
        return Err(format!("Native host not found at {}", bundled.display()));
    }
    let bin = data.join("bin");
    std::fs::create_dir_all(&bin)
        .map_err(|e| format!("Could not create {}: {e}", bin.display()))?;
    let host = bin.join("prism-native-host");
    copy_if_changed(&bundled, &host).map_err(|e| format!("Could not copy native host: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&host, std::fs::Permissions::from_mode(0o755));
    }
    // The host resolves its IPC file from PRISM_DATA_DIR. Inside Flatpak XDG_DATA_HOME points
    // into the sandbox, so the manifest launches this wrapper with the real data dir.
    let wrapper = bin.join("prism-native-host-flatpak");
    let quote = |p: &std::path::Path| format!("'{}'", p.to_string_lossy().replace('\'', "'\\''"));
    let script = format!(
        "#!/bin/sh\n# Prism's browser helper inside a Flatpak sandbox.\nexport PRISM_DATA_DIR={}\nexec {} \"$@\"\n",
        quote(&data),
        quote(&host),
    );
    let changed = std::fs::read_to_string(&wrapper).ok().as_deref() != Some(script.as_str());
    if changed {
        std::fs::write(&wrapper, script)
            .map_err(|e| format!("Could not write Flatpak helper: {e}"))?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755));
    }
    Ok(wrapper)
}

/// Flatpak override arguments granting helper and IPC-folder access, and revoking the legacy
/// single-file `ipc.json` grant from earlier builds.
#[cfg(target_os = "linux")]
fn flatpak_override_args(app_id: &str, data: &Path) -> Vec<String> {
    vec![
        "override".into(),
        "--user".into(),
        format!("--filesystem={}:ro", data.join("bin").display()),
        format!(
            "--filesystem={}:ro",
            prism_core::paths::ipc_dir_in(data).display()
        ),
        format!("--nofilesystem={}", data.join("ipc.json").display()),
        app_id.into(),
    ]
}

/// Grants one Flatpak browser read-only access to Prism's helper and the folder holding
/// `ipc.json`. Run only from the explicit "Set up Flatpak" action in Settings, never on startup.
#[cfg(target_os = "linux")]
fn allow_flatpak_browser(app_id: &str) -> Result<(), String> {
    let data = prism_core::paths::data_dir();
    let ipc = prism_core::paths::ipc_dir_in(&data);
    std::fs::create_dir_all(&ipc)
        .map_err(|e| format!("Could not create {}: {e}", ipc.display()))?;
    let out = std::process::Command::new("flatpak")
        .args(flatpak_override_args(app_id, &data))
        .output()
        .map_err(|e| format!("Could not run flatpak: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(format!("flatpak override failed: {}", err.trim()));
    }
    let _ = std::fs::remove_file(data.join("ipc.json"));
    Ok(())
}

/// Sets up Prism's helper for a Chromium-based browser installed only as a Flatpak (#452).
/// Requires an explicit user action because it adds a narrow read-only permission to the
/// browser's Flatpak sandbox.
pub fn setup_flatpak(browser: &str) -> Result<serde_json::Value, String> {
    let b: Browser = browser.parse().map_err(|e: String| e)?;
    if !cfg!(target_os = "linux") {
        return Err("Flatpak browsers are supported on Linux only".into());
    }
    let Some(app_id) = registration::flatpak_app_id(b) else {
        return Err(format!(
            "{} is not available as a Flatpak browser",
            b.display_name()
        ));
    };
    let host = host_path();
    if !host_present(&host) {
        return Err(format!("Native host not found at {}", host.display()));
    }
    let loc = locations();
    let current = registration::status(&[b], &host, &loc).remove(0);
    if !current.flatpak {
        return Err(format!(
            "{} is not running as a Flatpak-only browser",
            b.display_name()
        ));
    }
    let wrapper = ensure_flatpak_helper()?;
    #[cfg(target_os = "linux")]
    allow_flatpak_browser(app_id)?;
    let opts = RegisterOptions {
        locations: loc,
        ..RegisterOptions::new(&host)
    };
    registration::register_flatpak(b, &wrapper, &opts).map_err(|e| e.to_string())?;
    Ok(status())
}

/// Where registration writes and checks. A Store install keeps the browsers' manifests in its
/// LocalCache folder (see `packaged::native_messaging_dir`); other builds use the defaults.
fn locations() -> Locations {
    Locations {
        manifest_dir: crate::packaged::native_messaging_dir(),
        ..Locations::default()
    }
}

/// Register the host for every supported browser (idempotent).
pub fn register() -> Result<serde_json::Value, String> {
    let host = host_path();
    if !host_present(&host) {
        return Err(format!("Native host not found at {}", host.display()));
    }
    let opts = RegisterOptions {
        locations: locations(),
        ..RegisterOptions::new(&host)
    };
    let statuses = registration::register(&opts).map_err(|e| e.to_string())?;
    // Keep the Flatpak helper copy in step with app updates without changing any permissions.
    if statuses.iter().any(|s| s.flatpak && s.supported)
        && let Err(e) = ensure_flatpak_helper()
    {
        tracing::warn!("could not refresh the Flatpak native host: {e}");
    }
    Ok(status())
}

pub fn status() -> serde_json::Value {
    let host = host_path();
    let browsers = registration::status(&Browser::ALL, &host, &locations());
    serde_json::json!({
        "hostExists": host_present(&host),
        "hostPath": host,
        "browsers": browsers,
        "extensionId": prism_native_host::CHROME_EXTENSION_ID,
        "firefoxExtensionId": prism_native_host::FIREFOX_EXTENSION_ID,
    })
}

/// Folder with the unpacked extension builds (for "Load unpacked" instructions).
pub fn extension_dir(app: &AppHandle) -> Option<PathBuf> {
    let res = app.path().resource_dir().ok()?.join("extension");
    if res.exists() {
        return Some(res);
    }
    // Development checkout.
    let dev = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../extension/build");
    dev.exists().then(|| dev.canonicalize().unwrap_or(dev))
}

/// The folder a user picks in the browser's "Load unpacked" dialog (`.../extension/chromium`,
/// or the Firefox build), as a plain path that can be pasted into a file dialog.
pub fn extension_folder(app: &AppHandle, firefox: bool) -> Option<PathBuf> {
    let sub = if firefox { "firefox" } else { "chromium" };
    let dir = extension_dir(app)?.join(sub);
    let dir = match extension_copy_root() {
        Some(root) => {
            let copy = root.join(sub);
            match sync_dir(&dir, &copy) {
                Ok(()) => copy,
                Err(e) => {
                    tracing::warn!("could not copy the extension to {}: {e}", copy.display());
                    dir
                }
            }
        }
        None => dir,
    };
    Some(file_dialog_path(dir))
}

fn file_dialog_path(path: PathBuf) -> PathBuf {
    // Strip the Windows verbatim prefix from drive and UNC paths before showing or copying them.
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return path;
    };
    match (prefix.kind(), path.to_str()) {
        (Prefix::VerbatimDisk(_), Some(text)) => PathBuf::from(&text[4..]),
        (Prefix::VerbatimUNC(_, _), Some(text)) => PathBuf::from(format!(r"\\{}", &text[8..])),
        _ => path,
    }
}

/// Where the browser loads the extension from when not straight from the app's resources:
/// * macOS: a folder inside Prism.app can't be picked comfortably in the browser's file dialog;
/// * AppImage: the resources sit under the AppImage's mount point (`/tmp/.mount_XXXXXX`), which
///   changes on every run, so the browser would lose the extension once Prism restarts.
///
/// Both keep a copy in the data dir that the app refreshes when an update changes it.
fn extension_copy_root() -> Option<PathBuf> {
    let copy = cfg!(target_os = "macos")
        || (cfg!(target_os = "linux") && std::env::var_os("APPIMAGE").is_some());
    copy.then(|| prism_core::paths::data_dir().join("extension"))
}

/// Refresh the extension copies that exist (see `extension_copy_root`) on every start, so an
/// update brings the new extension along (the browser loads it on its next start).
pub fn refresh_extension_copies(app: &AppHandle) {
    let Some(root) = extension_copy_root() else {
        return;
    };
    for firefox in [false, true] {
        let sub = if firefox { "firefox" } else { "chromium" };
        if root.join(sub).exists() {
            let _ = extension_folder(app, firefox);
        }
    }
}

/// Starts (or focuses) the browser with a new window. Browsers refuse to open their internal
/// pages (`chrome://extensions`) from the command line, so the UI copies that address for the
/// user to paste.
pub fn open_browser(browser: &str) -> Result<(), String> {
    launch(browser, None).map_err(|e| format!("Could not start the browser: {e}"))
}

/// Prism's extension in the Chrome Web Store (Chrome, Edge, Brave, Opera, Vivaldi, Chromium).
pub const EXTENSION_STORE_URL: &str = "https://chromewebstore.google.com/detail/prism-download-manager/mmcdeiglkbfbicdjboocmhehodogilfl";

/// Prism's add-on in Firefox Add-ons (Firefox, Zen, Waterfox).
pub const FIREFOX_ADDON_URL: &str =
    "https://addons.mozilla.org/firefox/addon/prism-download-manager/";

/// Where `browser` gets Prism's extension: Firefox Add-ons for Firefox, Zen and Waterfox, else the Chrome
/// Web Store.
pub fn store_url(browser: &str) -> &'static str {
    if matches!(browser, "firefox" | "zen" | "waterfox") {
        FIREFOX_ADDON_URL
    } else {
        EXTENSION_STORE_URL
    }
}

/// Opens the extension's store page in `browser`.
pub fn open_extension_store(browser: &str) -> Result<(), String> {
    launch(browser, Some(store_url(browser)))
        .map_err(|e| format!("Could not start the browser: {e}"))
}

#[cfg(windows)]
fn launch(browser: &str, url: Option<&str>) -> std::io::Result<()> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    // Browsers register their executable under "App Paths" (what the Run dialog uses).
    let app_path = |exe: &str| {
        let key = format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\{exe}");
        [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
            .into_iter()
            .find_map(|root| {
                let v: String = RegKey::predef(root)
                    .open_subkey(&key)
                    .ok()?
                    .get_value("")
                    .ok()?;
                let p = PathBuf::from(v.trim_matches('"'));
                p.exists().then_some(p)
            })
    };
    let under = |var: &str, rel: &str| {
        std::env::var_os(var)
            .map(|d| PathBuf::from(d).join(rel))
            .filter(|p| p.exists())
    };
    let path = match browser {
        // Helium registers no App Paths (its chrome.exe would clash with Chrome's): it installs
        // to imput\Helium\Application (imputnet/helium-windows installer/helium.nsi).
        "helium" => under("LOCALAPPDATA", r"imput\Helium\Application\chrome.exe")
            .or_else(|| under("ProgramFiles", r"imput\Helium\Application\chrome.exe")),
        "zen" => app_path("zen.exe").or_else(|| under("ProgramFiles", r"Zen Browser\zen.exe")),
        "edge" => app_path("msedge.exe"),
        "brave" => app_path("brave.exe"),
        "vivaldi" => app_path("vivaldi.exe"),
        "opera" => app_path("opera.exe"),
        "firefox" => app_path("firefox.exe"),
        "waterfox" => {
            app_path("waterfox.exe").or_else(|| under("ProgramFiles", r"Waterfox\waterfox.exe"))
        }
        _ => app_path("chrome.exe"),
    }
    .ok_or_else(|| std::io::Error::other(format!("{browser} is not installed")))?;
    std::process::Command::new(path)
        .args(url)
        .spawn()
        .map(|_| ())
}

#[cfg(target_os = "macos")]
fn launch(browser: &str, url: Option<&str>) -> std::io::Result<()> {
    let apps: &[&str] = match browser {
        "edge" => &["Microsoft Edge"],
        "brave" => &["Brave Browser"],
        "vivaldi" => &["Vivaldi"],
        "opera" => &["Opera"],
        "chromium" => &["Chromium"],
        "helium" => &["Helium"],
        "firefox" => &["Firefox"],
        "waterfox" => &["Waterfox"],
        // Zen.app (older releases: "Zen Browser.app").
        "zen" => &["Zen", "Zen Browser"],
        _ => &["Google Chrome"],
    };
    for &app in apps {
        let status = std::process::Command::new("open")
            .args(["-a", app])
            .args(url)
            .status()?;
        if status.success() {
            return Ok(());
        }
    }
    Err(std::io::Error::other(format!("{browser} not found")))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn launch(browser: &str, url: Option<&str>) -> std::io::Result<()> {
    let candidates: &[&str] = match browser {
        "edge" => &["microsoft-edge", "microsoft-edge-stable"],
        "brave" => &["brave-browser", "brave"],
        "vivaldi" => &["vivaldi", "vivaldi-stable"],
        "opera" => &["opera"],
        "chromium" => &["chromium", "chromium-browser"],
        "helium" => &["helium", "helium-browser"],
        "firefox" => &["firefox"],
        "waterfox" => &["waterfox", "waterfox-g"],
        "zen" => &["zen-browser", "zen"],
        _ => &["google-chrome", "google-chrome-stable"],
    };
    let mut last = std::io::Error::from(std::io::ErrorKind::NotFound);
    for exe in candidates {
        let mut cmd = std::process::Command::new(exe);
        cmd.args(url)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        // The browser with the system's libraries, not the AppImage's (#343).
        prism_core::platform::use_system_env(&mut cmd);
        match cmd.spawn() {
            Ok(mut child) => {
                // Reap it (a browser that hands the URL to a running instance exits at once).
                std::thread::spawn(move || child.wait());
                return Ok(());
            }
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// Mirrors `src` into `dst` when the extension build differs (new app version).
fn sync_dir(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    // The start-up refresh and the setup screen may sync at the same time.
    static SYNC: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = SYNC.lock().unwrap_or_else(|e| e.into_inner());
    let stamp = |d: &std::path::Path| {
        ["manifest.json", "background.js"].map(|f| std::fs::read(d.join(f)).ok())
    };
    let current = stamp(src);
    if current[0].is_some() && current == stamp(dst) {
        return Ok(());
    }
    let tmp = dst.with_extension("tmp");
    let _ = std::fs::remove_dir_all(&tmp);
    copy_dir(src, &tmp)?;
    let _ = std::fs::remove_dir_all(dst);
    std::fs::rename(&tmp, dst)
}

fn copy_dir(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let to = dst.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &to)?;
        } else {
            std::fs::copy(entry.path(), &to)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{EXTENSION_STORE_URL, FIREFOX_ADDON_URL, copy_if_changed, store_url, sync_dir};
    use std::fs;
    use std::path::Path;

    #[cfg(windows)]
    #[test]
    fn browser_file_dialog_uses_standard_windows_paths() {
        use super::file_dialog_path;
        use std::path::PathBuf;

        for (input, expected) in [
            (
                r"\\?\C:\Prism 日本語\extension\chromium",
                r"C:\Prism 日本語\extension\chromium",
            ),
            (
                r"\\?\UNC\server\share\Prism\extension\firefox",
                r"\\server\share\Prism\extension\firefox",
            ),
            (
                r"C:\Prism\extension\chromium",
                r"C:\Prism\extension\chromium",
            ),
            (r"\\?\Volume{1234}\Prism", r"\\?\Volume{1234}\Prism"),
        ] {
            assert_eq!(
                file_dialog_path(PathBuf::from(input)),
                PathBuf::from(expected)
            );
        }
    }

    #[test]
    fn copy_if_changed_replaces_same_size_content() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let dst = tmp.path().join("dir/dst");
        fs::write(&src, b"aaaa").unwrap();
        copy_if_changed(&src, &dst).unwrap();
        assert_eq!(fs::read(&dst).unwrap(), b"aaaa");

        fs::write(&src, b"bbbb").unwrap();
        copy_if_changed(&src, &dst).unwrap();
        assert_eq!(fs::read(&dst).unwrap(), b"bbbb");
        assert_eq!(fs::read_dir(dst.parent().unwrap()).unwrap().count(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn copy_if_changed_skips_identical_content() {
        use std::os::unix::fs::MetadataExt;

        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let dst = tmp.path().join("dst");
        fs::write(&src, b"same").unwrap();
        copy_if_changed(&src, &dst).unwrap();
        let inode = fs::metadata(&dst).unwrap().ino();
        copy_if_changed(&src, &dst).unwrap();
        assert_eq!(fs::metadata(&dst).unwrap().ino(), inode);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn flatpak_override_shares_ipc_folder() {
        use super::flatpak_override_args;

        let data = Path::new("/home/u/.local/share/prism");
        let args = flatpak_override_args("com.brave.Browser", data);
        assert_eq!(args[..2], ["override", "--user"]);
        assert!(args.contains(&format!("--filesystem={}:ro", data.join("bin").display())));
        assert!(args.contains(&format!("--filesystem={}:ro", data.join("ipc").display())));
        assert!(args.contains(&format!(
            "--nofilesystem={}",
            data.join("ipc.json").display()
        )));
        assert_eq!(args.last().map(String::as_str), Some("com.brave.Browser"));
    }

    #[test]
    fn firefox_and_zen_get_firefox_add_ons() {
        assert_eq!(store_url("firefox"), FIREFOX_ADDON_URL);
        assert_eq!(store_url("zen"), FIREFOX_ADDON_URL);
        assert_eq!(store_url("waterfox"), FIREFOX_ADDON_URL);
        for b in [
            "chrome", "edge", "brave", "opera", "vivaldi", "helium", "chromium",
        ] {
            assert_eq!(store_url(b), EXTENSION_STORE_URL, "{b}");
        }
    }

    fn write_build(dir: &Path, version: &str, icon: &str) {
        fs::create_dir_all(dir.join("icons")).unwrap();
        fs::write(
            dir.join("manifest.json"),
            format!(r#"{{"version":"{version}"}}"#),
        )
        .unwrap();
        fs::write(dir.join("background.js"), format!("// {version}")).unwrap();
        fs::write(dir.join("icons").join(icon), "png").unwrap();
    }

    fn version(dir: &Path) -> String {
        fs::read_to_string(dir.join("manifest.json")).unwrap()
    }

    /// An AppImage is mounted at a new `/tmp/.mount_XXXXXX` on every run and unmounted on exit.
    /// The folder the browser loads the extension from has to outlive the mount, stay put
    /// across runs and pick up the extension of an updated AppImage.
    #[test]
    fn extension_copy_outlives_the_mount_and_follows_updates() {
        let tmp = tempfile::tempdir().unwrap();
        let mount = |id: &str| {
            tmp.path()
                .join(format!(".mount_{id}/usr/lib/Prism/extension/chromium"))
        };
        let copy = tmp.path().join("data/extension/chromium");

        write_build(&mount("aaaaaa"), "1.0.4", "old.png");
        sync_dir(&mount("aaaaaa"), &copy).unwrap();
        fs::remove_dir_all(tmp.path().join(".mount_aaaaaa")).unwrap();
        assert_eq!(version(&copy), r#"{"version":"1.0.4"}"#);
        assert!(copy.join("background.js").exists() && copy.join("icons/old.png").exists());

        // Next run of the same AppImage: the copy is left as it is.
        write_build(&mount("bbbbbb"), "1.0.4", "old.png");
        fs::write(copy.join("untouched"), "").unwrap();
        sync_dir(&mount("bbbbbb"), &copy).unwrap();
        assert!(copy.join("untouched").exists());

        // Updated AppImage: the copy becomes the new build, without the files it dropped.
        write_build(&mount("cccccc"), "1.0.5", "new.png");
        sync_dir(&mount("cccccc"), &copy).unwrap();
        assert_eq!(version(&copy), r#"{"version":"1.0.5"}"#);
        assert!(copy.join("icons/new.png").exists());
        assert!(!copy.join("icons/old.png").exists() && !copy.join("untouched").exists());
        assert!(!copy.with_extension("tmp").exists());
    }
}
