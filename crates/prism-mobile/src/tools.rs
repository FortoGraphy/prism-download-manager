//! ffmpeg and yt-dlp as they come with the app. Nothing that runs is ever downloaded.
//!
//! Android: programs in the app's library folder (the only place the system lets an app start
//! programs from), under their usual names through links in `<data>/bin`. iOS: libraries inside
//! the app, called through a small C interface (`mobile/tools/ios`).

use crate::{Os, StartConfig};
use std::path::Path;

/// Prepares the tools and returns the settings that point the core at them.
pub(crate) fn install(config: &StartConfig) -> serde_json::Value {
    // Half of the cores: the other half is for the app, and for getting rid of the heat.
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    prism_video::set_recode_threads((cores / 2).max(2));
    match config.os {
        Os::Ios => in_app(config),
        Os::Android => {
            let bin = Path::new(&config.data_dir).join("bin");
            link(&bin, Path::new(&config.tools_dir));
            paths(&bin)
        }
        // Tests on a computer: the tools as they are in that folder, if any.
        Os::Any if !config.tools_dir.is_empty() => paths(Path::new(&config.tools_dir)),
        Os::Any => serde_json::json!({}),
    }
}

/// Loads yt-dlp before the first video asks for it: on an iPhone Python starts inside the app,
/// which would be a part of the wait for that video. Once per run; blocks for a moment. On
/// Android every video starts a program of its own, so there is nothing to keep ready.
pub(crate) fn warm() {
    #[cfg(target_os = "ios")]
    {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(ios::warm);
    }
}

/// QuickJS (`qjs`), which runs YouTube's scripts for yt-dlp, is found next to yt-dlp.
fn paths(bin: &Path) -> serde_json::Value {
    let exe = |n: &str| bin.join(format!("{n}{}", std::env::consts::EXE_SUFFIX));
    serde_json::json!({"video": {
        "autoUpdate": false,
        "ytdlpPath": exe("yt-dlp"),
        "ffmpegPath": exe("ffmpeg"),
    }})
}

/// `bin/ffmpeg` → `<library folder>/libffmpeg.so`. The library folder has a new name after every
/// update of the app, so the links are made again at each start.
#[cfg(unix)]
fn link(bin: &Path, libraries: &Path) {
    let _ = std::fs::create_dir_all(bin);
    for (name, lib) in [
        ("ffmpeg", "libffmpeg.so"),
        ("ffprobe", "libffprobe.so"),
        ("yt-dlp", "libytdlp.so"),
        ("qjs", "libqjs.so"),
    ] {
        let (at, target) = (bin.join(name), libraries.join(lib));
        if std::fs::read_link(&at).is_ok_and(|t| t == target) {
            continue;
        }
        let _ = std::fs::remove_file(&at);
        if let Err(e) = std::os::unix::fs::symlink(&target, &at) {
            tracing::error!("{name} isn't available: {e}");
        }
    }
}

#[cfg(not(unix))]
fn link(_: &Path, _: &Path) {}

#[cfg(not(target_os = "ios"))]
fn in_app(_: &StartConfig) -> serde_json::Value {
    serde_json::json!({})
}

#[cfg(target_os = "ios")]
fn in_app(config: &StartConfig) -> serde_json::Value {
    use prism_engine::toolhost::{in_app_path, set_tool_host};
    ios::init(&config.tools_dir, &config.cache_dir);
    set_tool_host(std::sync::Arc::new(ios::Host));
    serde_json::json!({"video": {
        "autoUpdate": false,
        "ytdlpPath": in_app_path("yt-dlp"),
        "ffmpegPath": in_app_path("ffmpeg"),
    }})
}

#[cfg(target_os = "ios")]
mod ios {
    use prism_engine::toolhost::{ToolHost, ToolRun};
    use std::ffi::{CString, c_char, c_int, c_void};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicI32, Ordering};

    /// `stream`: 1 = output, 2 = errors.
    type Write = extern "C" fn(ctx: *mut c_void, stream: c_int, bytes: *const c_char, len: usize);

    unsafe extern "C" {
        fn prism_tools_init(bundle: *const c_char, cache: *const c_char) -> c_int;
        fn prism_tool_run(
            tool: *const c_char,
            argc: c_int,
            argv: *const *const c_char,
            write: Write,
            ctx: *mut c_void,
            cancel: *const c_int,
        ) -> c_int;
        fn prism_tools_warm();
    }

    pub fn warm() {
        // SAFETY: takes nothing, and does nothing when the tools aren't in the app.
        unsafe { prism_tools_warm() }
    }

    pub fn init(bundle: &str, cache: &str) {
        let (Ok(b), Ok(c)) = (CString::new(bundle), CString::new(cache)) else {
            return;
        };
        // SAFETY: both strings live for the call; the function copies what it keeps.
        let code = unsafe { prism_tools_init(b.as_ptr(), c.as_ptr()) };
        if code != 0 {
            tracing::error!("the video tools didn't start ({code})");
        }
    }

    pub struct Host;

    extern "C" fn write(ctx: *mut c_void, stream: c_int, bytes: *const c_char, len: usize) {
        if ctx.is_null() || bytes.is_null() || len == 0 {
            return;
        }
        // SAFETY: `ctx` is the `ToolRun` that `run` below keeps alive for the whole call, and
        // the tool passes `len` readable bytes.
        let (run, bytes) = unsafe {
            (
                &*ctx.cast::<ToolRun>(),
                std::slice::from_raw_parts(bytes.cast::<u8>(), len),
            )
        };
        if stream == 2 {
            run.stderr.write(bytes);
        } else {
            run.stdout.write(bytes);
        }
    }

    impl ToolHost for Host {
        fn run(&self, run: ToolRun) -> i32 {
            let Ok(tool) = CString::new(run.tool.as_str()) else {
                return 2;
            };
            let Ok(args) = run
                .args
                .iter()
                .map(|a| CString::new(a.as_str()))
                .collect::<Result<Vec<_>, _>>()
            else {
                return 2;
            };
            let argv: Vec<*const c_char> = args.iter().map(|a| a.as_ptr()).collect();
            let flag = Arc::new(AtomicI32::new(0));
            // Raises the flag the tool looks at when the run is cancelled.
            let watch = {
                let (flag, cancel) = (flag.clone(), run.cancel.clone());
                crate::tools::on_runtime(async move {
                    cancel.cancelled().await;
                    flag.store(1, Ordering::Relaxed);
                })
            };
            // SAFETY: every pointer outlives the call, which returns only when the tool ended.
            let code = unsafe {
                prism_tool_run(
                    tool.as_ptr(),
                    argv.len() as c_int,
                    argv.as_ptr(),
                    write,
                    (&run as *const ToolRun).cast_mut().cast(),
                    flag.as_ptr(),
                )
            };
            if let Some(w) = watch {
                w.abort();
            }
            code
        }
    }
}

/// The core's runtime, for the tools' threads, which are outside of it. Every start has its own:
/// after a failed one and "Try again", the first is dead and cancelling would do nothing.
static RUNTIME: parking_lot::RwLock<Option<tokio::runtime::Handle>> =
    parking_lot::RwLock::new(None);

pub(crate) fn set_runtime(h: tokio::runtime::Handle) {
    *RUNTIME.write() = Some(h);
}

#[cfg(any(target_os = "ios", test))]
fn on_runtime(
    f: impl std::future::Future<Output = ()> + Send + 'static,
) -> Option<tokio::task::JoinHandle<()>> {
    RUNTIME.read().as_ref().map(|h| h.spawn(f))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A failed start's runtime is gone; the tools must use the next one's.
    #[test]
    fn the_last_start_counts() {
        let rt = || tokio::runtime::Runtime::new().unwrap();
        let first = rt();
        set_runtime(first.handle().clone());
        drop(first);
        let second = rt();
        set_runtime(second.handle().clone());
        let (tx, rx) = std::sync::mpsc::channel();
        on_runtime(async move { tx.send(()).unwrap() }).unwrap();
        rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
    }
}
