//! Announcements from Prism's authors (`prism_core::announcements`): asked for 15 s after start
//! and every 6 hours while they're on. The main window gets them as the `announcements` event,
//! and asks for the last ones with `announcements_feed` when it opens.

use prism_core::manager::Core;
use serde_json::Value;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

const FIRST: Duration = Duration::from_secs(15);
const EVERY: Duration = Duration::from_secs(6 * 60 * 60);
/// A feed this new isn't asked for again: GitHub hands out the same answer for 5 minutes.
const FRESH: Duration = Duration::from_secs(5 * 60);
/// After a try that failed (no network yet, right after the computer starts); then 4 minutes,
/// 8 minutes… up to `EVERY`.
const RETRY: Duration = Duration::from_secs(2 * 60);

pub fn init(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(FIRST).await;
        let mut retry = RETRY;
        loop {
            check(&app, FRESH).await;
            let wait = next_wait(!failed(&app), &mut retry);
            tokio::time::sleep(wait).await;
        }
    });
}

/// Whether announcements are on but the last try to get them failed.
fn failed(app: &AppHandle) -> bool {
    app.try_state::<Core>().is_some_and(|core| {
        core.settings().announcements.enabled
            && !prism_core::announcements::received_within(core.data_dir(), FRESH)
    })
}

/// How long to wait before asking again.
fn next_wait(ok: bool, retry: &mut Duration) -> Duration {
    if ok {
        *retry = RETRY;
        return EVERY;
    }
    let wait = *retry;
    *retry = (wait * 2).min(EVERY);
    wait
}

async fn check(app: &AppHandle, min_age: Duration) -> Option<Value> {
    let core = app.try_state::<Core>()?.inner().clone();
    if !core.settings().announcements.enabled {
        return None;
    }
    let feed = prism_core::announcements::check(&core, min_age).await;
    if let Some(feed) = &feed {
        let _ = app.emit_to("main", "announcements", feed);
    }
    feed
}

/// The feed received last, without asking the network (`null` before the first one).
#[tauri::command]
pub fn announcements_feed(app: AppHandle) -> Option<Value> {
    let core = app.try_state::<Core>()?;
    if !core.settings().announcements.enabled {
        return None;
    }
    prism_core::announcements::load_cache(core.data_dir()).feed
}

/// Asks for the feed now (turning announcements on, or trying one with
/// `PRISM_ANNOUNCEMENTS_URL`).
#[tauri::command]
pub async fn announcements_check(app: AppHandle) -> Option<Value> {
    check(&app, Duration::ZERO).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_try_is_repeated_sooner() {
        let mut retry = RETRY;
        assert_eq!(next_wait(true, &mut retry), EVERY);
        assert_eq!(next_wait(false, &mut retry), RETRY);
        assert_eq!(next_wait(false, &mut retry), RETRY * 2);
        for _ in 0..20 {
            assert!(next_wait(false, &mut retry) <= EVERY);
        }
        assert_eq!(next_wait(true, &mut retry), EVERY);
        assert_eq!(next_wait(false, &mut retry), RETRY);
    }
}
