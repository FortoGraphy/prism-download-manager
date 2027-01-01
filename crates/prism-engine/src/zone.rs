//! Mark of the Web: tags a finished download as coming from the internet.
//!
//! Browsers write a `Zone.Identifier` alternate data stream next to every file they download, and
//! Windows reads it to decide whether SmartScreen checks the file, whether Office opens it in
//! Protected View and whether an archive tool passes the mark on to what it extracts. A file Prism
//! downloaded had no such stream, so a downloaded installer ran without any of those checks.
//!
//! The stream is written directly, the way Firefox does, instead of through
//! `IAttachmentExecute::Save`, which can block for a long time while it runs the antivirus scan.
//! See <https://firefox-source-docs.mozilla.org/toolkit/components/downloads/index.html>.

use std::path::Path;

use url::Url;

/// The `Zone.Identifier` contents for a file downloaded from `host`, linked from `referrer`.
///
/// `ZoneId=3` is the Internet zone. User names and passwords are removed from both URLs, and a
/// URL that isn't http(s) or ftp(s) is left out, since it says nothing about where the file came
/// from (a `data:` URL can also be huge).
#[cfg_attr(not(windows), allow(dead_code))] // only the Windows build writes the stream
pub(crate) fn contents(host: &Url, referrer: Option<&str>) -> String {
    let mut out = String::from("[ZoneTransfer]\r\nZoneId=3\r\n");
    if let Some(r) = referrer
        .and_then(|r| Url::parse(r).ok())
        .and_then(|r| shareable(&r))
    {
        out.push_str("ReferrerUrl=");
        out.push_str(&r);
        out.push_str("\r\n");
    }
    if let Some(h) = shareable(host) {
        out.push_str("HostUrl=");
        out.push_str(&h);
        out.push_str("\r\n");
    }
    out
}

#[cfg_attr(not(windows), allow(dead_code))] // only the Windows build writes the stream
fn shareable(url: &Url) -> Option<String> {
    if !matches!(url.scheme(), "http" | "https" | "ftp" | "ftps") {
        return None;
    }
    let mut url = url.clone();
    let _ = url.set_username("");
    let _ = url.set_password(None);
    Some(url.to_string())
}

/// Writes the `Zone.Identifier` stream of `path`. Does nothing outside Windows.
///
/// A file on a drive without alternate data streams (FAT32, exFAT, many network shares) can't
/// carry the mark; that is logged and the download still counts as complete.
pub(crate) fn mark(path: &Path, host: &Url, referrer: Option<&str>) {
    #[cfg(windows)]
    {
        if let Err(e) = write_stream(path, &contents(host, referrer)) {
            tracing::debug!("could not mark {} as downloaded: {e}", path.display());
        }
    }
    #[cfg(not(windows))]
    let _ = (path, host, referrer);
}

/// Windows makes an empty file for the stream of one that isn't there: a download deleted right
/// after it finished would come back with 0 bytes. The file is held while its stream is written,
/// so it can't go in between either; whoever deletes it at that moment has to try once more.
#[cfg(windows)]
fn write_stream(path: &Path, contents: &str) -> std::io::Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    const SHARE_READ_AND_WRITE: u32 = 1 | 2;
    const SHARE_DELETE: u32 = 4;
    const SHARING_VIOLATION: i32 = 32;
    let hold = |share| {
        let mut options = std::fs::OpenOptions::new();
        options.read(true).share_mode(share).open(path)
    };
    let mut tries = 0;
    let _held = loop {
        match hold(SHARE_READ_AND_WRITE) {
            // Somebody may be deleting it right now, which is over in a moment.
            Err(e) if e.raw_os_error() == Some(SHARING_VIOLATION) && tries < 10 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            // Another program has it open for that, and keeps it: it gets its mark as well.
            Err(e) if e.raw_os_error() == Some(SHARING_VIOLATION) => {
                break hold(SHARE_READ_AND_WRITE | SHARE_DELETE)?;
            }
            held => break held?,
        }
    };
    let mut stream = path.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    std::fs::write(stream, contents)
}

/// [`mark`] for a download the engine didn't fetch itself (a video, a stream, a torrent): every
/// file under `path`, which can be a torrent's folder. `source` is its address; one that isn't
/// http(s) or ftp(s), such as a magnet, leaves only the zone.
pub fn mark_all(path: &Path, source: &str, referrer: Option<&str>) {
    #[cfg(windows)]
    {
        let Ok(host) = Url::parse(source) else {
            return;
        };
        let mut todo = vec![path.to_path_buf()];
        while let Some(p) = todo.pop() {
            match std::fs::symlink_metadata(&p) {
                Ok(m) if m.is_dir() => {
                    if let Ok(entries) = std::fs::read_dir(&p) {
                        todo.extend(entries.flatten().map(|e| e.path()));
                    }
                }
                Ok(m) if m.is_file() => mark(&p, &host, referrer),
                _ => {}
            }
        }
    }
    #[cfg(not(windows))]
    let _ = (path, source, referrer);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_and_referrer() {
        let host = Url::parse("https://cdn.example.com/files/setup.exe").unwrap();
        assert_eq!(
            contents(&host, Some("https://example.com/download")),
            "[ZoneTransfer]\r\nZoneId=3\r\n\
             ReferrerUrl=https://example.com/download\r\n\
             HostUrl=https://cdn.example.com/files/setup.exe\r\n"
        );
    }

    #[test]
    fn credentials_are_removed() {
        let host = Url::parse("ftp://user:secret@ftp.example.com/a.zip").unwrap();
        let text = contents(&host, Some("https://me:pw@example.com/"));
        assert!(!text.contains("secret") && !text.contains("user:") && !text.contains("pw@"));
        assert!(text.contains("HostUrl=ftp://ftp.example.com/a.zip\r\n"));
        assert!(text.contains("ReferrerUrl=https://example.com/\r\n"));
    }

    #[test]
    fn other_schemes_and_bad_referrers_are_left_out() {
        let host = Url::parse("data:text/plain,hello").unwrap();
        assert_eq!(
            contents(&host, Some("not a url")),
            "[ZoneTransfer]\r\nZoneId=3\r\n"
        );
    }

    #[cfg(windows)]
    #[test]
    fn marks_every_file_of_a_folder() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("Show").join("Season 1");
        std::fs::create_dir_all(&sub).unwrap();
        let files = [
            dir.path().join("Show").join("info.nfo"),
            sub.join("e01.mkv"),
        ];
        for f in &files {
            std::fs::write(f, b"x").unwrap();
        }
        mark_all(&dir.path().join("Show"), "magnet:?xt=urn:btih:00", None);
        for f in &files {
            let mut stream = f.as_os_str().to_owned();
            stream.push(":Zone.Identifier");
            assert_eq!(
                std::fs::read_to_string(&stream).unwrap(),
                "[ZoneTransfer]\r\nZoneId=3\r\n"
            );
        }
    }

    /// A sync program can have it open for moving or deleting it.
    #[cfg(windows)]
    #[test]
    fn a_file_somebody_else_has_open_gets_its_mark() {
        use std::os::windows::fs::OpenOptionsExt;
        const DELETE_AND_READ: u32 = 0x0001_0000 | 0x8000_0000;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.exe");
        std::fs::write(&file, b"MZ").unwrap();
        let mut theirs = std::fs::OpenOptions::new();
        let _theirs = theirs.access_mode(DELETE_AND_READ).open(&file).unwrap();
        mark(
            &file,
            &Url::parse("https://example.com/a.exe").unwrap(),
            None,
        );
        let mut stream = file.as_os_str().to_owned();
        stream.push(":Zone.Identifier");
        assert!(
            std::fs::read_to_string(stream)
                .unwrap()
                .contains("ZoneId=3")
        );
    }

    /// 1 of 60 torrents deleted with their files right after they finished left an empty file.
    #[cfg(windows)]
    #[test]
    fn a_deleted_file_does_not_come_back_empty() {
        let dir = tempfile::tempdir().unwrap();
        let host = Url::parse("https://example.com/a").unwrap();
        let gone = dir.path().join("gone.bin");
        mark(&gone, &host, None);
        assert!(!gone.exists());

        for i in 0..200 {
            let file = dir.path().join(format!("{i}.bin"));
            std::fs::write(&file, b"data").unwrap();
            let marks = {
                let (file, host) = (file.clone(), host.clone());
                std::thread::spawn(move || (0..20).for_each(|_| mark(&file, &host, None)))
            };
            // Held for a moment: it goes the next time.
            while let Err(e) = std::fs::remove_file(&file) {
                assert_ne!(e.kind(), std::io::ErrorKind::NotFound);
                std::thread::yield_now();
            }
            marks.join().unwrap();
            assert!(!file.exists(), "it came back");
        }
    }

    #[cfg(windows)]
    #[test]
    fn writes_the_stream() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("setup.exe");
        std::fs::write(&file, b"MZ").unwrap();
        let host = Url::parse("https://example.com/setup.exe").unwrap();
        mark(&file, &host, None);
        let mut stream = file.as_os_str().to_owned();
        stream.push(":Zone.Identifier");
        let text = std::fs::read_to_string(&stream).unwrap();
        assert!(text.starts_with("[ZoneTransfer]\r\nZoneId=3\r\n"));
        assert!(text.contains("HostUrl=https://example.com/setup.exe"));
        // The file itself is untouched.
        assert_eq!(std::fs::read(&file).unwrap(), b"MZ");
    }
}
