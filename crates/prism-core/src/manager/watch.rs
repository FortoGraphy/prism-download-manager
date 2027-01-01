//! The watched folder (#419): a `.torrent` file that appears in it is added and started without
//! asking, then gets `.added` behind its name so that it isn't taken again.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use super::Core;
use super::capture::StartMode;

const EVERY: Duration = Duration::from_secs(5);
/// A file still being written isn't touched.
const SETTLED: Duration = Duration::from_secs(2);
const MAX_SIZE: u64 = 32 << 20;

impl Core {
    pub(super) fn start_torrent_watch(&self) {
        let weak = Arc::downgrade(&self.0);
        let wake = self.0.wake.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(EVERY).await;
                let Some(inner) = weak.upgrade() else {
                    return;
                };
                let core = Core(inner);
                let folder = core.settings().connection.torrent_watch;
                if folder.trim().is_empty() {
                    drop(core);
                    // Until the settings change.
                    wake.watch.notified().await;
                    continue;
                }
                let taken = tokio::task::spawn_blocking(move || {
                    take_new_torrents(Path::new(folder.trim()))
                });
                for (name, bytes) in taken.await.unwrap_or_default() {
                    let source = prism_torrent::TorrentSource::File(bytes);
                    match core.add_torrent(source, name, None, None, None, None, StartMode::Now) {
                        Ok(i) => tracing::info!("watched folder: added {}", i.file_name),
                        Err(e) => tracing::warn!("watched folder: {e:#}"),
                    }
                }
            }
        });
    }
}

/// The new torrents in `folder`: their names and contents. Each is renamed first; one that can't
/// be (a read-only folder) is left alone, or it would be added again every time.
fn take_new_torrents(folder: &Path) -> Vec<(String, Vec<u8>)> {
    let Ok(dir) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = dir
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("torrent"))
        })
        .collect();
    files.sort();
    let mut out = Vec::new();
    for path in files {
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        let settled = meta
            .modified()
            .ok()
            .and_then(|m| SystemTime::now().duration_since(m).ok())
            .is_some_and(|age| age >= SETTLED);
        if !meta.is_file() || !settled || meta.len() == 0 || meta.len() > MAX_SIZE {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        // A web page saved under a torrent's name stays as it is.
        if bytes.first() != Some(&b'd') || !bytes.windows(6).any(|w| w == b"4:info") {
            continue;
        }
        let name = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        if std::fs::rename(&path, added_name(&path)).is_err() {
            continue;
        }
        out.push((name, bytes));
    }
    out
}

/// `film.torrent.added`, or `film.torrent.2.added` when that one is there from before.
fn added_name(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut to = path.with_file_name(format!("{name}.added"));
    let mut n = 2;
    while to.exists() {
        to = path.with_file_name(format!("{name}.{n}.added"));
        n += 1;
    }
    to
}

#[cfg(test)]
mod tests {
    use super::*;

    fn old(path: &Path, bytes: &[u8]) {
        std::fs::write(path, bytes).unwrap();
        let f = std::fs::File::options().write(true).open(path).unwrap();
        f.set_modified(SystemTime::now() - Duration::from_secs(10))
            .unwrap();
    }

    #[test]
    fn takes_each_new_torrent_once_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let p = |n: &str| dir.path().join(n);
        old(&p("film.torrent"), b"d4:infod4:name1:aee");
        old(&p("page.torrent"), b"<html>sign in</html>");
        old(&p("notes.txt"), b"d4:infoe");
        // Written right now, however long the test takes.
        old(&p("fresh.torrent"), b"d4:infod4:name1:bee");
        let fresh = std::fs::File::options()
            .write(true)
            .open(p("fresh.torrent"));
        let soon = SystemTime::now() + Duration::from_secs(600);
        fresh.unwrap().set_modified(soon).unwrap();

        let got = take_new_torrents(dir.path());
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].0, "film");
        assert!(p("film.torrent.added").exists() && !p("film.torrent").exists());
        assert!(p("page.torrent").exists() && p("fresh.torrent").exists());
        assert!(take_new_torrents(dir.path()).is_empty());

        // The same name again: the earlier one isn't overwritten.
        old(&p("film.torrent"), b"d4:infod4:name1:cee");
        assert_eq!(take_new_torrents(dir.path()).len(), 1);
        assert!(p("film.torrent.2.added").exists());
        assert!(take_new_torrents(&p("gone")).is_empty());
    }
}
