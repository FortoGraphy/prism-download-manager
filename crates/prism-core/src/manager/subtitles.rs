//! Subtitles a page's player offers, saved next to the finished video.
use super::{Core, DownloadItem};
use serde::Deserialize;
use std::io::Write;
use std::time::{Duration, Instant};

const MAX_FILES: usize = 12;
const MAX_TEXT: usize = 1_000_000;
const MAX_WAITING: usize = 200;
const KEEP: Duration = Duration::from_secs(48 * 3600);

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Subtitle {
    lang: String,
    ext: String,
    text: String,
}

pub(crate) struct Waiting {
    /// The download's address.
    url: String,
    files: Vec<Subtitle>,
    since: Instant,
}

fn usable(s: &Subtitle) -> bool {
    matches!(s.ext.as_str(), "vtt" | "srt")
        && s.text.len() <= MAX_TEXT
        && (1..=20).contains(&s.lang.len())
        && s.lang
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-')
}

impl Core {
    pub(super) fn keep_subtitles(&self, url: String, mut files: Vec<Subtitle>) {
        files.retain(usable);
        files.truncate(MAX_FILES);
        let mut all = self.0.subtitles.lock();
        all.retain(|w| w.url != url && w.since.elapsed() < KEEP);
        if files.is_empty() {
            return;
        }
        if all.len() >= MAX_WAITING {
            all.remove(0);
        }
        all.push(Waiting {
            url,
            files,
            since: Instant::now(),
        });
    }

    /// `Film.mp4` gets `Film.en.vtt`. A file that is already there is left alone.
    pub(super) fn save_subtitles(&self, item: &DownloadItem) {
        let found = {
            let mut all = self.0.subtitles.lock();
            all.iter()
                .position(|w| w.url == item.url)
                .map(|i| all.remove(i))
        };
        for s in found.into_iter().flat_map(|w| w.files) {
            let path = item.path().with_extension(format!("{}.{}", s.lang, s.ext));
            let saved = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .and_then(|mut f| f.write_all(s.text.as_bytes()));
            if let Err(e) = saved {
                tracing::warn!("subtitles not saved: {e}");
            }
        }
    }
}
