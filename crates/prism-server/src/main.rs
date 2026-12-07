//! Prism without a desktop: the download manager runs on a server (a home server, a NAS, a
//! Docker container) and its interface opens in a web browser.
//!
//! The same core as the desktop app (`prism-core`), the same interface (`app/dist`), and in
//! between a small HTTP server instead of the Tauri shell: the interface's commands arrive as
//! `POST /api/invoke/<command>`, the core's events leave as server-sent events
//! (`GET /api/events`) and finished files can be fetched with `GET /api/items/<id>/file`.
//! See `docs/guide/server.md`.

mod auth;
mod commands;
mod config;
mod http;

use config::Config;
use prism_core::events::CoreEvent;
use prism_core::manager::{Core, CoreOptions};
use std::process::ExitCode;
use tokio_util::sync::CancellationToken;

fn main() -> ExitCode {
    if std::env::args().nth(1).as_deref() == Some("--healthcheck") {
        return healthcheck();
    }
    // Before the runtime starts its threads: both change process-wide state.
    limit_malloc_arenas();
    let cfg = match Config::from_env_and_args(std::env::args().skip(1)) {
        Ok(config::Parsed::Run(cfg)) => cfg,
        Ok(config::Parsed::Exit(text)) => {
            println!("{text}");
            return ExitCode::SUCCESS;
        }
        Err(e) => {
            eprintln!("prism-server: {e}");
            eprintln!("Try `prism-server --help`.");
            return ExitCode::from(2);
        }
    };
    if let Some(dir) = &cfg.data_dir {
        // Before any other thread reads it: the core's paths (tools, logs, ipc.json) follow it.
        // SAFETY: nothing else runs yet that could read the environment at the same time.
        unsafe { std::env::set_var(prism_core::paths::DATA_DIR_ENV, dir) };
    }
    let _log_guard = init_logging();
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("prism-server: could not start: {e}");
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(run(cfg)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!("{e:#}");
            eprintln!("prism-server: {e:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run(cfg: Config) -> anyhow::Result<()> {
    tracing::info!("Prism {} server starting", prism_core::APP_VERSION);
    let core = Core::start(CoreOptions {
        data_dir: prism_core::paths::data_dir(),
        // The browser extension and the clipboard belong to a desktop.
        ipc: false,
        clipboard: false,
    })
    .await
    .map_err(|e| anyhow::anyhow!("Prism failed to start: {e:#}"))?;
    first_start(&core, &cfg);
    core.arm_wake_timers();

    // Fetch yt-dlp/deno (and ffmpeg if there is no system copy) in the background so the first
    // video doesn't wait for a tool download, as the desktop app does.
    if core.settings().video.auto_update {
        let c = core.clone();
        tokio::spawn(async move {
            if let Err(e) = c.ensure_tools().await {
                tracing::warn!("video tools not ready: {e:#}");
            }
            let _ = c.update_ytdlp().await;
        });
    }
    spawn_event_log(core.clone());

    let auth = std::sync::Arc::new(auth::Auth::load(
        &prism_core::paths::data_dir(),
        cfg.no_auth,
    ));
    let shutdown = CancellationToken::new();
    let state = http::AppState::new(core.clone(), &cfg, auth.clone(), shutdown.clone());
    let listener = tokio::net::TcpListener::bind(cfg.listen)
        .await
        .map_err(|e| anyhow::anyhow!("could not listen on {}: {e}", cfg.listen))?;
    match &state.web {
        Some(web) => tracing::info!(
            "Prism is ready on http://{} (interface from {})",
            cfg.listen,
            web.root().display()
        ),
        None => tracing::warn!(
            "Prism is ready on http://{}, but without its interface: no built interface was found \
             (build it with `npm run build --prefix app`, then pass --web-dir app/dist)",
            cfg.listen
        ),
    }
    if let Some(code) = auth.setup_code() {
        // Whoever opens a new Prism first creates its account: only with this code, so a
        // stranger on the network can't claim it.
        tracing::warn!(
            "No account yet: open Prism in your browser and create one with the setup code {code}"
        );
    } else if auth.disabled() {
        tracing::warn!(
            "signing in is off (--no-auth): the proxy in front of Prism must ask for a password"
        );
    }
    let stop = shutdown.clone();
    tokio::spawn(async move {
        wait_for_signal().await;
        tracing::info!("stopping: saving the downloads' progress");
        stop.cancel();
    });
    axum::serve(
        listener,
        http::router(state).into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown.cancelled_owned())
    .await?;

    // "Continue downloads when Prism starts" (#213): remember what is running, as the app does.
    if core.settings().downloads.continue_on_start {
        core.shutdown_for_restart().await;
    } else {
        core.shutdown().await;
    }
    tracing::info!("stopped");
    Ok(())
}

/// Settings a server starts with: the download folder it was given, torrents on or off as it was
/// told the first time, and no first-run guide (it is about the browser extension and the desktop).
fn first_start(core: &Core, cfg: &Config) {
    let settings = core.settings();
    let mut patch = serde_json::Map::new();
    if let Some(dir) = &cfg.download_dir
        // Only while it is still the default: a folder chosen in Settings stays.
        && settings.downloads.default_dir == prism_core::paths::default_download_dir()
        && settings.downloads.default_dir != *dir
    {
        if let Err(e) = std::fs::create_dir_all(dir) {
            tracing::warn!(
                "could not create the download folder {}: {e}",
                dir.display()
            );
        }
        patch.insert("downloads".into(), serde_json::json!({ "defaultDir": dir }));
    }
    if !settings.onboarding_done {
        patch.insert("onboardingDone".into(), true.into());
        // What the desktop asks in its first-run guide: torrents on or off.
        if let Some(on) = cfg.torrents {
            patch.insert("torrents".into(), serde_json::json!({ "enabled": on }));
            tracing::info!(
                "torrents {} (PRISM_TORRENTS)",
                if on {
                    "on"
                } else {
                    "off: direct downloads only"
                }
            );
        }
    } else if let Some(on) = cfg.torrents
        && on != settings.torrents.enabled
    {
        tracing::warn!(
            "PRISM_TORRENTS is only for the first start: torrents stay {} as Settings › \
             Connection › Torrents has them",
            if settings.torrents.enabled {
                "on"
            } else {
                "off"
            }
        );
        // As the interface does for a first start: "What's new" waits for the next version.
        patch.insert("lastSeenVersion".into(), prism_core::APP_VERSION.into());
    }
    if !patch.is_empty()
        && let Err(e) = core.update_settings(&serde_json::Value::Object(patch))
    {
        tracing::warn!("could not apply the server's settings: {e:#}");
    }
}

/// What the desktop app shows as notifications goes to the log here.
fn spawn_event_log(core: Core) {
    let mut rx = core.subscribe();
    tokio::spawn(async move {
        loop {
            let event = match rx.recv().await {
                Ok(e) => e,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => break,
            };
            match event {
                CoreEvent::Completed(item) => {
                    tracing::info!("finished: {}", item.path().display());
                    release_free_memory_when_idle(&core);
                }
                CoreEvent::Failed(item) => {
                    tracing::warn!(
                        "failed: {} ({})",
                        item.file_name,
                        item.error.unwrap_or_default()
                    );
                    release_free_memory_when_idle(&core);
                }
                CoreEvent::QueueFinished { name, .. } => tracing::info!("queue finished: {name}"),
                CoreEvent::ExitRequested => {
                    // "Exit Prism" after a queue: a server keeps running (a container would
                    // only be started again).
                    tracing::info!("a queue asked Prism to exit; the server keeps running");
                }
                _ => {}
            }
        }
    });
}

async fn wait_for_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut s) => {
                s.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {},
        _ = term => {},
    }
}

/// `prism-server --healthcheck`: whether the server on `PRISM_LISTEN` answers (a container's
/// health check, where there is no curl). Exit code 0 when it does.
fn healthcheck() -> ExitCode {
    use std::io::{Read, Write};
    let listen = std::env::var("PRISM_LISTEN").unwrap_or_else(|_| config::DEFAULT_LISTEN.into());
    let Ok(mut addr) = listen.parse::<std::net::SocketAddr>() else {
        return ExitCode::FAILURE;
    };
    // Listening everywhere: ask on this computer's own address.
    if addr.ip().is_unspecified() {
        addr.set_ip(if addr.is_ipv4() {
            std::net::Ipv4Addr::LOCALHOST.into()
        } else {
            std::net::Ipv6Addr::LOCALHOST.into()
        });
    }
    let timeout = std::time::Duration::from_secs(5);
    let answer = (|| -> std::io::Result<String> {
        let mut s = std::net::TcpStream::connect_timeout(&addr, timeout)?;
        s.set_read_timeout(Some(timeout))?;
        write!(
            s,
            "GET /api/health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
        )?;
        let mut head = [0u8; 64];
        let n = s.read(&mut head)?;
        Ok(String::from_utf8_lossy(&head[..n]).into_owned())
    })();
    match answer {
        Ok(a) if a.starts_with("HTTP/1.1 200") => ExitCode::SUCCESS,
        _ => ExitCode::FAILURE,
    }
}

/// To standard output (`docker logs`) and, as in the app, to daily files in the logs folder
/// ("Export diagnostics" includes them).
fn init_logging() -> Option<tracing_appender::non_blocking::WorkerGuard> {
    use tracing_subscriber::{EnvFilter, fmt, prelude::*};
    let filter = || {
        EnvFilter::try_from_env("PRISM_LOG").unwrap_or_else(|_| {
            EnvFilter::new(
                "info,prism_core=info,prism_engine=info,hyper=warn,reqwest=warn,librqbit=warn",
            )
        })
    };
    let dir = prism_core::paths::logs_dir();
    let file = std::fs::create_dir_all(&dir)
        .ok()
        .and_then(|_| {
            tracing_appender::rolling::Builder::new()
                .rotation(tracing_appender::rolling::Rotation::DAILY)
                .filename_prefix("prism-server")
                .filename_suffix("log")
                .max_log_files(7)
                .build(&dir)
                .ok()
        })
        .map(tracing_appender::non_blocking);
    let (writer, guard) = match file {
        Some((w, g)) => (Some(w), Some(g)),
        None => (None, None),
    };
    tracing_subscriber::registry()
        .with(filter())
        // Colors only for a terminal: `docker logs` and journald show them as escape codes.
        .with(
            fmt::layer()
                .with_writer(std::io::stdout)
                .with_ansi(std::io::IsTerminal::is_terminal(&std::io::stdout())),
        )
        .with(writer.map(|w| fmt::layer().with_writer(w).with_ansi(false)))
        .init();
    guard
}

/// Linux (#40): two malloc arenas are plenty (see the app's main.rs).
fn limit_malloc_arenas() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: mallopt only changes an allocator setting; it runs before any thread starts.
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 2);
    }
}

/// Linux (#40): when the last download stops, hand the memory it freed back to the system.
fn release_free_memory_when_idle(core: &Core) {
    if core.active_count() != 0 {
        return;
    }
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    std::thread::spawn(|| {
        // SAFETY: malloc_trim only returns free heap pages to the system.
        unsafe {
            libc::malloc_trim(0);
        }
    });
}
