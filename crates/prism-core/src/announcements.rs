//! Announcements: short notes from Prism's authors (a new community, a survey, a heads-up),
//! shown in the app now and then. They come from one small JSON file on GitHub, asked for
//! 15 seconds after start and every 6 hours after; the request is all that leaves the computer.
//! Settings › General turns them off.
//!
//! The file is checked here only for its shape and size; what to show (dates, versions,
//! platforms, languages, already seen) is decided by the window, which knows the language.

use crate::manager::Core;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Where the announcements live. `PRISM_ANNOUNCEMENTS_URL` points elsewhere (an `https://`
/// address or a local file) to try one before it's published.
pub const FEED_URL: &str =
    "https://raw.githubusercontent.com/FortoGraphy/prism-updates/main/announcements.json";

/// A feed bigger than this is not read.
const MAX_BYTES: usize = 512 * 1024;
/// At most this many announcements are kept from a feed.
const MAX_ITEMS: usize = 20;

/// The last feed received, kept between starts with its ETag (an unchanged file costs one
/// short "not modified" answer).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Cache {
    pub url: String,
    pub etag: Option<String>,
    pub feed: Option<Value>,
    /// When it was last asked for (Unix milliseconds).
    pub checked: i64,
}

impl Cache {
    /// Whether the feed was received less than `age` ago. A time in the future (the clock was
    /// set back) doesn't count.
    fn newer_than(&self, age: Duration, now: i64) -> bool {
        self.feed.is_some() && (0..age.as_millis() as i64).contains(&(now - self.checked))
    }
}

fn cache_path(dir: &Path) -> PathBuf {
    dir.join("announcements.json")
}

pub fn load_cache(dir: &Path) -> Cache {
    std::fs::read(cache_path(dir))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn save_cache(dir: &Path, cache: &Cache) {
    if let Ok(json) = serde_json::to_vec(cache) {
        let tmp = cache_path(dir).with_extension("json.tmp");
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(&tmp, cache_path(dir));
        }
    }
}

/// The feed's address: the published one, or the one `PRISM_ANNOUNCEMENTS_URL` names.
pub fn feed_url() -> String {
    std::env::var("PRISM_ANNOUNCEMENTS_URL")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| FEED_URL.to_string())
}

/// A feed in the expected shape, trimmed to what the window can use: `{"announcements": [...]}`
/// with an `id` on each. Anything else is turned down.
pub fn clean(feed: Value) -> Option<Value> {
    let list = feed.get("announcements")?.as_array()?;
    let kept: Vec<Value> = list
        .iter()
        .filter(|a| {
            a.get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| !id.trim().is_empty() && id.len() <= 100)
        })
        .take(MAX_ITEMS)
        .cloned()
        .collect();
    Some(serde_json::json!({ "announcements": kept }))
}

enum Fetched {
    New(Value, Option<String>),
    Unchanged,
}

async fn fetch(core: &Core, url: &str, etag: Option<&str>) -> anyhow::Result<Fetched> {
    // A local file, to try a feed before publishing it.
    if !url.starts_with("http://") && !url.starts_with("https://") {
        let path = url.strip_prefix("file://").unwrap_or(url);
        let bytes = tokio::fs::read(path).await?;
        anyhow::ensure!(bytes.len() <= MAX_BYTES, "the feed is too big");
        return Ok(Fetched::New(serde_json::from_slice(&bytes)?, None));
    }
    let mut builder = reqwest::Client::builder()
        .user_agent(format!("Prism/{}", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(15));
    if let Some(proxy) = core.proxy_url_for(url) {
        builder = builder.proxy(reqwest::Proxy::all(&proxy)?);
    }
    let client = builder.build()?;
    let mut req = client.get(url);
    if let Some(tag) = etag {
        req = req.header(reqwest::header::IF_NONE_MATCH, tag);
    }
    let resp = req.send().await?;
    if resp.status() == reqwest::StatusCode::NOT_MODIFIED {
        return Ok(Fetched::Unchanged);
    }
    // No file yet (or taken away): nothing to show.
    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(Fetched::New(
            serde_json::json!({ "announcements": [] }),
            None,
        ));
    }
    let resp = resp.error_for_status()?;
    if resp
        .content_length()
        .is_some_and(|n| n as usize > MAX_BYTES)
    {
        anyhow::bail!("the feed is too big");
    }
    let tag = resp
        .headers()
        .get(reqwest::header::ETAG)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let bytes = resp.bytes().await?;
    anyhow::ensure!(bytes.len() <= MAX_BYTES, "the feed is too big");
    Ok(Fetched::New(serde_json::from_slice(&bytes)?, tag))
}

/// Asks for the feed (unless it was asked for less than `min_age` ago) and returns it, or the
/// one kept from before when the network fails. `None`: never received.
pub async fn check(core: &Core, min_age: Duration) -> Option<Value> {
    let dir = core.data_dir().to_path_buf();
    let url = feed_url();
    let mut cache = load_cache(&dir);
    if cache.url != url {
        cache = Cache {
            url: url.clone(),
            ..Cache::default()
        };
    }
    let now = chrono::Utc::now().timestamp_millis();
    if cache.newer_than(min_age, now) {
        return cache.feed;
    }
    match fetch(core, &url, cache.etag.as_deref()).await {
        Ok(Fetched::New(feed, etag)) => match clean(feed) {
            Some(feed) => {
                cache.feed = Some(feed);
                cache.etag = etag;
            }
            None => tracing::warn!("announcements: the feed isn't in the expected shape"),
        },
        Ok(Fetched::Unchanged) => {}
        Err(e) => {
            tracing::info!("announcements: {e}");
            return cache.feed;
        }
    }
    cache.checked = now;
    save_cache(&dir, &cache);
    cache.feed
}

/// Whether the feed came less than `age` ago (`false`: the last try failed).
pub fn received_within(dir: &Path, age: Duration) -> bool {
    let cache = load_cache(dir);
    cache.url == feed_url() && cache.newer_than(age, chrono::Utc::now().timestamp_millis())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_announcements_with_an_id_are_kept() {
        let feed = serde_json::json!({
            "version": 1,
            "announcements": [
                { "id": "discord", "title": "Join us" },
                { "title": "No id" },
                { "id": "", "title": "Empty id" },
                { "id": 7 },
            ],
            "extra": true,
        });
        let out = clean(feed).unwrap();
        let list = out["announcements"].as_array().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0]["id"], "discord");
        assert!(out.get("extra").is_none());
        assert!(clean(serde_json::json!({ "items": [] })).is_none());
        assert!(clean(serde_json::json!([])).is_none());
    }

    #[test]
    fn a_feed_is_new_only_for_a_while() {
        let min = Duration::from_secs(60);
        let cache = Cache {
            feed: Some(serde_json::json!({ "announcements": [] })),
            checked: 1_000_000,
            ..Cache::default()
        };
        assert!(cache.newer_than(min, 1_000_000));
        assert!(cache.newer_than(min, 1_059_999));
        assert!(!cache.newer_than(min, 1_060_000));
        assert!(!cache.newer_than(min, 999_999), "the clock was set back");
        assert!(!cache.newer_than(Duration::ZERO, 1_000_000));
        let never = Cache {
            feed: None,
            ..cache
        };
        assert!(!never.newer_than(min, 1_000_000));
    }

    #[test]
    fn the_cache_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load_cache(dir.path()), Cache::default());
        let cache = Cache {
            url: FEED_URL.into(),
            etag: Some("\"abc\"".into()),
            feed: Some(serde_json::json!({ "announcements": [] })),
            checked: 42,
        };
        save_cache(dir.path(), &cache);
        assert_eq!(load_cache(dir.path()), cache);
        std::fs::write(cache_path(dir.path()), b"not json").unwrap();
        assert_eq!(load_cache(dir.path()), Cache::default());
    }
}
