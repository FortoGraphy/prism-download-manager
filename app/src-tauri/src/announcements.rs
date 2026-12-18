//! Announcements from Prism's authors (`prism_core::announcements`): asked for 15 s after start
//! and every 6 hours while they're on. The main window gets them as the `announcements` event,
//! and asks for the last ones with `announcements_feed` when it opens.

use prism_core::manager::Core;
use serde_json::Value;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

const FIRST: Duration = Duration::from_secs(15);
const EVERY: Duration = Duration::from_secs(6 * 60 * 60);

pub fn init(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(FIRST).await;
        loop {
            // A feed asked for less than a few hours ago (an earlier start) is used as it is.
            check(&app, EVERY - Duration::from_secs(5 * 60)).await;
            tokio::time::sleep(EVERY).await;
        }
    });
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
