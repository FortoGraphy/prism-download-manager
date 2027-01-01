//! Download statistics (Settings › Statistics): how much was downloaded, on which days, from
//! which sites and of which kind. Only totals are kept, on this computer: a download counts
//! once it finishes, and removing it from the list later doesn't take it out of them.

use crate::model::{DownloadItem, Timestamp};
use chrono::{Local, TimeZone};
use serde::Serialize;

/// What one finished download adds to the statistics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatEntry {
    /// The day it finished, on this computer's clock (`2026-12-02`).
    pub day: String,
    /// The site it came from (`example.com`), "BitTorrent" for a magnet link, else empty.
    pub host: String,
    pub category: String,
    pub bytes: u64,
}

impl StatEntry {
    /// The entry of a finished download: the day it finished (else the day it was added).
    pub fn of(item: &DownloadItem) -> Self {
        Self {
            day: local_day(item.finished_at.unwrap_or(item.added_at)),
            host: site_of(item),
            category: item.category.clone(),
            bytes: item.size.unwrap_or(item.downloaded).max(item.downloaded),
        }
    }
}

/// Files and bytes of one day, site or category.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Total {
    /// The day, site or category id; empty for the grand total.
    pub key: String,
    pub files: u64,
    pub bytes: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Statistics {
    /// Every day something finished, oldest first.
    pub days: Vec<Total>,
    /// The sites most was downloaded from, most first.
    pub hosts: Vec<Total>,
    /// Every category, most first.
    pub categories: Vec<Total>,
    pub total: Total,
}

/// How many sites the statistics list.
pub const TOP_HOSTS: usize = 8;

fn local_day(ms: Timestamp) -> String {
    Local
        .timestamp_millis_opt(ms)
        .earliest()
        .map(|t| t.format("%Y-%m-%d").to_string())
        .unwrap_or_default()
}

/// Where a download came from: the video site's name, else the address' host without "www.".
fn site_of(item: &DownloadItem) -> String {
    if crate::manager::Core::is_private(item) {
        return String::new();
    }
    if let Some(site) = item.media.as_ref().and_then(|m| m.site.as_deref())
        && !site.trim().is_empty()
    {
        return site.trim().to_string();
    }
    let url = item.final_url.as_deref().unwrap_or(&item.url);
    if url.starts_with("magnet:") || item.url.starts_with("magnet:") {
        return "BitTorrent".into();
    }
    url::Url::parse(url)
        .ok()
        .and_then(|u| {
            u.host_str()
                .map(|h| h.trim_start_matches("www.").to_string())
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ItemKind, MediaInfo};

    fn item(url: &str) -> DownloadItem {
        DownloadItem {
            url: url.into(),
            kind: ItemKind::Http,
            category: "video".into(),
            size: Some(1000),
            downloaded: 1000,
            added_at: 0,
            ..Default::default()
        }
    }

    #[test]
    fn entries_name_the_site_and_the_day() {
        let mut i = item("https://www.example.com/a.mp4");
        i.finished_at = Some(
            Local
                .with_ymd_and_hms(2026, 12, 2, 23, 30, 0)
                .unwrap()
                .timestamp_millis(),
        );
        let e = StatEntry::of(&i);
        assert_eq!(e.day, "2026-12-02");
        assert_eq!(e.host, "example.com");
        assert_eq!((e.category.as_str(), e.bytes), ("video", 1000));

        i.final_url = Some("https://cdn.example.net/a.mp4".into());
        assert_eq!(StatEntry::of(&i).host, "cdn.example.net");
        i.media = Some(MediaInfo {
            site: Some("YouTube".into()),
            ..Default::default()
        });
        assert_eq!(StatEntry::of(&i).host, "YouTube");
        assert_eq!(
            StatEntry::of(&item("magnet:?xt=urn:btih:abc")).host,
            "BitTorrent"
        );
        assert_eq!(StatEntry::of(&item("not a link")).host, "");
    }
}
