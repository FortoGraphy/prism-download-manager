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
        let mut stream = path.as_os_str().to_owned();
        stream.push(":Zone.Identifier");
        if let Err(e) = std::fs::write(&stream, contents(host, referrer)) {
            tracing::debug!("could not mark {} as downloaded: {e}", path.display());
        }
    }
    #[cfg(not(windows))]
    let _ = (path, host, referrer);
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
