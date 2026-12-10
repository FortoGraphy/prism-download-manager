//! Microsoft Store installs (MSIX). Windows gives a packaged app an identity, and three things
//! work differently for it:
//!
//! * the Store updates the app, so Prism's own updater stays off;
//! * "Launch at startup" is the manifest's startup task (`PrismStartup`): a packaged app's
//!   writes to the `Run` registry key would only be visible to itself;
//! * browsers start the native host through its app execution alias, a path that stays the
//!   same across updates (the package folder's name changes with every version);
//! * Windows keeps the package's new files under `%APPDATA%` private to it (in the package's
//!   `LocalCache\Roaming`), so files that other programs read (the browsers' native messaging
//!   manifests) go to the package's LocalCache folder by its real path.
//!
//! Everything here is a no-op outside a package, so the GitHub and website builds behave as
//! before. The manifest is `packaging/windows/msix/AppxManifest.xml`.

use std::path::{Path, PathBuf};

/// Startup task id declared in the MSIX manifest.
#[cfg(windows)]
const STARTUP_TASK: &str = "PrismStartup";

/// Whether this process runs from an MSIX package (the Microsoft Store build).
#[cfg(windows)]
pub fn is_packaged() -> bool {
    use std::sync::OnceLock;
    static PACKAGED: OnceLock<bool> = OnceLock::new();
    *PACKAGED.get_or_init(|| {
        use windows_sys::Win32::Foundation::ERROR_INSUFFICIENT_BUFFER;
        use windows_sys::Win32::Storage::Packaging::Appx::GetCurrentPackageFullName;
        let mut len = 0u32;
        // Unpackaged processes get APPMODEL_ERROR_NO_PACKAGE; packaged ones are told the
        // buffer is too small for their full name.
        let rc = unsafe { GetCurrentPackageFullName(&mut len, std::ptr::null_mut()) };
        rc == ERROR_INSUFFICIENT_BUFFER
    })
}

#[cfg(not(windows))]
pub fn is_packaged() -> bool {
    false
}

/// The package family name (`FortoGraphy.PrismDownloadManager_tr8991nh6e36e`).
#[cfg(windows)]
fn family_name() -> Option<String> {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::Storage::Packaging::Appx::GetCurrentPackageFamilyName;
    if !is_packaged() {
        return None;
    }
    let mut len = 0u32;
    unsafe { GetCurrentPackageFamilyName(&mut len, std::ptr::null_mut()) };
    if len == 0 {
        return None;
    }
    let mut buf = vec![0u16; len as usize];
    if unsafe { GetCurrentPackageFamilyName(&mut len, buf.as_mut_ptr()) } != ERROR_SUCCESS {
        return None;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..end]))
}

/// The package's LocalCache folder by its real path, which other programs can read. Windows
/// deletes it when the package is uninstalled.
#[cfg(windows)]
fn local_cache() -> Option<PathBuf> {
    Some(
        PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
            .join("Packages")
            .join(family_name()?)
            .join("LocalCache"),
    )
}

#[cfg(not(windows))]
fn local_cache() -> Option<PathBuf> {
    None
}

/// Where a packaged install writes the browsers' native messaging manifests. Under `%APPDATA%`
/// they would land in the package's private copy, where browsers can't see them, and the
/// registry would point to a file that isn't there.
pub fn native_messaging_dir() -> Option<PathBuf> {
    local_cache().map(|d| d.join("native-messaging"))
}

/// Where `path`, a folder under `roaming` (the real `%APPDATA%`), is kept for a packaged app:
/// `<local_cache>\Roaming\...`.
fn redirected(path: &Path, roaming: &Path, local_cache: &Path) -> Option<PathBuf> {
    let rest = path.strip_prefix(roaming).ok()?;
    Some(local_cache.join("Roaming").join(rest))
}

/// The data folder as File Explorer sees it. A packaged app's own files under `%APPDATA%\Prism`
/// are kept in the package's `LocalCache\Roaming\Prism`, so that is the folder to show and
/// open. Unchanged outside a package, or when that folder isn't there.
pub fn shown_data_dir(dir: &Path) -> PathBuf {
    let roaming = std::env::var_os("APPDATA").map(PathBuf::from);
    roaming
        .zip(local_cache())
        .and_then(|(roaming, cache)| redirected(dir, &roaming, &cache))
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| dir.to_path_buf())
}

/// The native host's app execution alias, when this is a packaged install that has one.
pub fn host_alias() -> Option<PathBuf> {
    if !is_packaged() {
        return None;
    }
    let alias = PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
        .join("Microsoft")
        .join("WindowsApps")
        .join("prism-native-host.exe");
    // An alias is a reparse point that can't be followed like a file, so `exists()` is false.
    std::fs::symlink_metadata(&alias).is_ok().then_some(alias)
}

/// Whether Windows started this packaged app through its startup task (sign-in), which is how
/// Store installs start in the background (others pass `--background`).
#[cfg(windows)]
pub fn started_by_startup_task() -> bool {
    use ::windows::ApplicationModel::Activation::ActivationKind;
    use ::windows::ApplicationModel::AppInstance;
    is_packaged()
        && AppInstance::GetActivatedEventArgs()
            .and_then(|args| args.Kind())
            .is_ok_and(|kind| kind == ActivationKind::StartupTask)
}

#[cfg(not(windows))]
pub fn started_by_startup_task() -> bool {
    false
}

/// The startup task's state: `Some(enabled)` in a package, `None` outside one.
#[cfg(windows)]
pub fn autostart_enabled() -> Option<bool> {
    if !is_packaged() {
        return None;
    }
    on_worker(|| {
        let state = startup_task()?.State()?;
        Ok(is_on(state))
    })
    .map_err(|e| tracing::warn!("startup task state: {e}"))
    .ok()
}

/// Turns the startup task on or off and returns the resulting state. `None` outside a package.
/// Windows keeps it off when the user turned it off in Task Manager or Settings → Apps →
/// Startup; then this returns `Some(Ok(false))`.
#[cfg(windows)]
pub fn set_autostart(enabled: bool) -> Option<Result<bool, String>> {
    if !is_packaged() {
        return None;
    }
    Some(
        on_worker(move || {
            let task = startup_task()?;
            if enabled {
                Ok(is_on(task.RequestEnableAsync()?.join()?))
            } else {
                task.Disable()?;
                Ok(is_on(task.State()?))
            }
        })
        .map_err(|e| e.to_string()),
    )
}

#[cfg(not(windows))]
pub fn autostart_enabled() -> Option<bool> {
    None
}

#[cfg(not(windows))]
pub fn set_autostart(_enabled: bool) -> Option<Result<bool, String>> {
    None
}

#[cfg(windows)]
fn startup_task() -> ::windows::core::Result<::windows::ApplicationModel::StartupTask> {
    ::windows::ApplicationModel::StartupTask::GetAsync(&::windows::core::HSTRING::from(
        STARTUP_TASK,
    ))?
    .join()
}

#[cfg(windows)]
fn is_on(state: ::windows::ApplicationModel::StartupTaskState) -> bool {
    use ::windows::ApplicationModel::StartupTaskState;
    state == StartupTaskState::Enabled || state == StartupTaskState::EnabledByPolicy
}

/// Runs a blocking WinRT call on its own thread, so it never waits on the UI thread.
#[cfg(windows)]
fn on_worker<T: Send + 'static>(
    f: impl FnOnce() -> ::windows::core::Result<T> + Send + 'static,
) -> ::windows::core::Result<T> {
    std::thread::spawn(f).join().unwrap_or_else(|_| {
        Err(::windows::core::Error::from_hresult(
            ::windows::core::HRESULT(-2147467259),
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appdata_folders_map_to_the_package_local_cache() {
        let roaming = Path::new(r"C:\Users\u\AppData\Roaming");
        let cache = Path::new(r"C:\Users\u\AppData\Local\Packages\P_x\LocalCache");
        assert_eq!(
            redirected(&roaming.join("Prism"), roaming, cache),
            Some(cache.join("Roaming").join("Prism"))
        );
        assert_eq!(redirected(Path::new(r"D:\Prism"), roaming, cache), None);
    }

    #[test]
    fn outside_a_package_nothing_moves() {
        assert!(!is_packaged());
        assert!(native_messaging_dir().is_none());
        let dir = Path::new(r"C:\Users\u\AppData\Roaming\Prism");
        assert_eq!(shown_data_dir(dir), dir);
    }
}
