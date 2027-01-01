//! The core's English sentences as translatable texts, with the button that helps.
//!
//! The core reports errors as ready-made English sentences with values inside ("HTTP 403",
//! sizes, a server's own words). Here they are recognised and turned into a text with
//! placeholders, so both apps show them in their language and offer a way out. A sentence nobody
//! recognises still gets a human text; its own words stay in the details.

use crate::types::{Fix, Text};
use prism_core::model::ItemKind;
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

fn after<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    s.strip_prefix(prefix)
}

/// The number that follows `word` in `s`.
fn number_after(s: &str, word: &str) -> Option<u64> {
    let rest = &s[s.find(word)? + word.len()..];
    let digits: String = rest
        .trim_start_matches([' ', ':', '('])
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

/// An error without the addresses, files and folders in it: "drm" or "dns" in a name says nothing
/// about what went wrong.
fn without_names(raw: &str) -> String {
    static NAMES: OnceLock<[regex::Regex; 3]> = OnceLock::new();
    let names = NAMES.get_or_init(|| {
        [
            r#"(?i)()\b[a-z][a-z0-9+.-]*://[^\s"'<>]+()"#,
            r#"(?i)(')(?:[a-z]:[\\/]|\\\\|/)[^'\n]*(')"#,
            // It may have spaces, brackets and an apostrophe, so it reaches to where the reason
            // begins.
            r#"(?i)(^|[\s"(])(?:[a-z]:[\\/]|\\\\|/)[^\s"'][^"\n]*?(: | \(os error|["\n]|$)"#,
        ]
        .map(|r| regex::Regex::new(r).expect("a valid pattern"))
    });
    names.iter().fold(raw.to_string(), |raw, name| {
        name.replace_all(&raw, "$1…$2").into_owned()
    })
}

/// The proxy of Settings doesn't answer or refuses. `low`: the error in small letters, without names.
fn proxy(low: &str) -> Option<(Text, Fix)> {
    const SAYS: [&str; 7] = [
        "proxy auth",
        "proxyerror",
        "to proxy",
        "tunnel error",
        "socks",
        "proxy:",
        "http 407",
    ];
    SAYS.iter().any(|s| low.contains(s)).then(|| {
        (
            Text::new(
                "Prism can't connect through your proxy. Check its address, name and password in Settings › Connection & proxy.",
            ),
            Fix::Retry,
        )
    })
}

/// The site couldn't prove that it is itself. `low`: the error in small letters.
fn certificate(low: &str, now: SystemTime) -> Option<(Text, Fix)> {
    let any = |words: &[&str]| words.iter().any(|w| low.contains(w));
    // In rustls's words, then in yt-dlp's.
    if !any(&[
        "invalid peer certificate",
        "certificate verify failed",
        "certificate_verify_failed",
    ]) {
        return None;
    }
    // Apple's words are in the system's language, its numbers aren't.
    let by_the_clock = any(&[
        "certificate: expired",
        "certificate expired",
        "certificate has expired",
        "not valid yet",
        "notvalidyet",
        "not yet valid",
        ": -67818",
        ": -67819",
    ]);
    // A phone whose battery ran out, or whose clock was moved for a game, has this with every
    // site. A date from before this version was made is surely wrong: 1 December 2026.
    let made = SystemTime::UNIX_EPOCH + Duration::from_secs(1_796_083_200);
    let (text, fix) = if by_the_clock && now < made {
        (
            Text::new(
                "This device has the wrong date, so Prism can't check that the site is safe. Set the date and time, then try again.",
            ),
            Fix::Retry,
        )
    } else if by_the_clock {
        (
            Text::new(
                "The site has no valid security certificate, or this device has the wrong date, so Prism didn't download from it.",
            ),
            Fix::ChangeAddress,
        )
    } else {
        (
            Text::new(
                "The site has no valid security certificate, so Prism didn't download from it.",
            ),
            Fix::ChangeAddress,
        )
    };
    Some((text, fix))
}

/// A failed download's (or call's) message for people.
pub fn error(raw: &str) -> (Text, Fix) {
    let raw = raw.trim();
    let low = without_names(raw).to_ascii_lowercase();
    let has = |w: &str| low.contains(w);

    // Not enough room: "Not enough disk space (12 MiB needed, 3 MiB free)."
    if has("not enough disk space")
        || has("not enough free space")
        || has("no space left")
        || has("disk is full")
    {
        let needed = number_after(&low, "disk space (").or_else(|| number_after(&low, "need "));
        let free = low
            .split("needed, ")
            .nth(1)
            .and_then(|r| number_after(r, ""));
        return match (needed, free) {
            (Some(n), Some(f)) if n > f => (
                // The app writes the bytes its own way, "1,5 GB" in Czech.
                Text::new("There isn't enough space on the device: {size} more is needed.")
                    .arg("size", size_mib(n - f))
                    .arg("sizeBytes", (n - f).saturating_mul(1 << 20)),
                Fix::FreeSpace,
            ),
            _ => (
                Text::new("There isn't enough space on the device."),
                Fix::FreeSpace,
            ),
        };
    }
    let t = |key: &str, fix: Fix| (Text::new(key), fix);
    // Why a file stayed when several were moved.
    for own in [
        "The file is gone.",
        "A folder can't be moved into itself.",
        "A download in the list is using it.",
    ] {
        if raw == own {
            return t(own, Fix::None);
        }
    }
    // Prism's own parts come first: the reason that follows may be about anything.
    if has("start torrent session") {
        if has("error binding") || has("address already in use") || has("os error 10048") {
            return t(
                "Prism couldn't start torrents. Another app may be using the same port. Try again in a while.",
                Fix::Retry,
            );
        }
        return t(
            "Prism couldn't start torrents. Try again in a while.",
            Fix::Retry,
        );
    }
    if has("video tools are")
        || has("(install it or set a custom path)")
        || has("ffmpeg is unavailable")
        || has("ffprobe is unavailable")
        || has("no tools inside the app")
        || has("missing from the app")
        || has("the tools come with the app")
        || has("installing yt-dlp")
    {
        return t(
            "The part of Prism that downloads videos is missing or damaged. Install the newest Prism over this one, your downloads will stay.",
            Fix::None,
        );
    }
    if has("yt-dlp could not start")
        || has("python could not start")
        || has("the tool could not start")
    {
        return t(
            "The part of Prism that downloads videos didn't start. Close other apps and try again.",
            Fix::Retry,
        );
    }
    if has("the page is too big") {
        return t(
            "This page is too big, so Prism can't look for a video on it.",
            Fix::OpenBrowser,
        );
    }
    if has("too big to be decrypted") {
        return t(
            "This quality is too big for this device. Pick a lower one.",
            Fix::ChooseQuality,
        );
    }
    if let Some(found) = proxy(&low) {
        return found;
    }
    if let Some(found) = certificate(&low, SystemTime::now()) {
        return found;
    }
    // What a site says about its video, before what the numbers of HTTP say.
    if let Some(found) = crate::sites::reason(&low) {
        return found;
    }
    if has("requires a user name and password")
        || has("authentication required")
        || has("http status 401")
    {
        return t("The server wants a user name and password.", Fix::SignIn);
    }
    if has("http 403") || has("status 403") || has("error 403") {
        return t(
            "The server refused the download. The link may have expired or may need a sign-in.",
            Fix::OpenBrowser,
        );
    }
    if has("http 404")
        || has("status 404")
        || has("error 404")
        || has("http 410")
        || has("status 410")
    {
        return t("The file isn't on the server any more.", Fix::ChangeAddress);
    }
    if has("http 429") || has("status 429") || has("too many requests") {
        return t(
            "The server is getting too many requests. Try again in a while.",
            Fix::Retry,
        );
    }
    if has("the server reported an internal error") || has("http error 5") {
        return t(
            "The server has a problem right now. Try again later.",
            Fix::Retry,
        );
    }
    if let Some(code) = ["responded with http", "http status", "http error"]
        .iter()
        .find_map(|w| number_after(&low, w))
    {
        return (
            Text::new("The server answered with an error ({code}).").arg("code", code),
            Fix::Retry,
        );
    }
    if has("no downloadable format") {
        return t(
            "The video is protected against copying (DRM) or in a format Prism can't download.",
            Fix::OpenBrowser,
        );
    }
    if has("drm") {
        return t(
            "The video is protected against copying (DRM), so it can't be downloaded.",
            Fix::OpenBrowser,
        );
    }
    if has("live hls") || has("live dash") || has("live stream can't be saved") {
        return t(
            "This is a live stream. It can be downloaded when it ends.",
            Fix::Retry,
        );
    }
    if has("timed out")
        || has("timeout")
        || has("did not answer in time")
        || has("it took too long")
    {
        return t("The server isn't answering.", Fix::Retry);
    }
    if has("dns")
        || has("failed to resolve")
        || has("name or service not known")
        || has("name resolution")
        || has("getaddrinfo")
        || has("nodename nor servname")
        || has("no address associated")
    {
        return t(
            "The server can't be found. Check the address and your connection.",
            Fix::NetworkSettings,
        );
    }
    if low.starts_with("network problem")
        || has("network error")
        || has("error sending request")
        || has("connection reset")
        || has("connection aborted")
        || has("connection was reset")
        || has("connection refused")
        || has("closed connection")
        || has("closed the connection")
        || has("connection closed")
        || has("incompleteread")
        || has("error decoding response body")
        || has("content too short")
        || has("broken pipe")
        || has("unreachable")
        || has("handshake")
        || has("[ssl")
        || has("network is down")
        || has("no route to host")
    {
        return t("The connection dropped.", Fix::Retry);
    }
    if has("the file on the server has changed") {
        return t(
            "The file on the server has changed, so it has to be downloaded from the start.",
            Fix::Restart,
        );
    }
    if has("does not support resuming") {
        return t(
            "The server can't continue a started download. It has to start again.",
            Fix::Restart,
        );
    }
    if has("link has expired") {
        return t("The link has expired.", Fix::OpenBrowser);
    }
    if has("too many redirects") {
        return t(
            "This address only leads to other addresses, never to the file.",
            Fix::OpenBrowser,
        );
    }
    if has("lets only a web browser") || has("only lets a web browser") {
        return t(
            "The site lets only a browser download this file.",
            Fix::OpenBrowser,
        );
    }
    if has("web page instead of the file") {
        return t(
            "There is a web page at this address, not a file.",
            Fix::OpenBrowser,
        );
    }
    if has("checksum") {
        return t(
            "The downloaded file is damaged: its checksum doesn't match.",
            Fix::Restart,
        );
    }
    if has("gzip-compressed and it doesn't unpack") {
        return t(
            "The server sent a damaged file. Download it again.",
            Fix::Restart,
        );
    }
    // Its name reaches to the end of the sentence, so `low` has nothing of it.
    if raw.starts_with("The file ") && raw.trim_end_matches('.').ends_with(" already exists") {
        return t("A file with this name is already here.", Fix::None);
    }
    if has("too many open files") {
        return t(
            "Too many files are open at once. Pause a few downloads and try it again.",
            Fix::Retry,
        );
    }
    if has("out of memory") || has("cannot allocate") || has("needs too much memory") {
        return t(
            "There isn't enough memory. Close other apps and try it again.",
            Fix::Retry,
        );
    }
    if has("file name too long") || has("filename too long") {
        return t(
            "The file's name is too long for this folder. Give it a shorter one.",
            Fix::ChooseFolder,
        );
    }
    if has("permission denied")
        || has("operation not permitted")
        || has("access is denied")
        || has("read-only file system")
        // Something else has the folder's name.
        || has("not a directory")
        || has("file exists")
        || has("file already exists")
    {
        return t("Prism can't write to this folder.", Fix::ChooseFolder);
    }
    if has("could not write the file")
        || has("i/o error")
        || has("input/output error")
        || has("disk error")
        || has("did not report the output file")
        || has("yt-dlp saved ")
        || has("unable to create directory")
        || has("unable to open for writing")
        || has("cannot rename")
        || has("cannot move")
        || has("write failed")
    {
        return t("The file couldn't be saved.", Fix::ChooseFolder);
    }
    if has("the address is not valid")
        || has("invalid url")
        || has("invalid address")
        || has("unsupported scheme")
        || has("relative url without a base")
    {
        return t("This isn't a valid address.", Fix::ChangeAddress);
    }
    if has("saved download state is not usable") {
        return t(
            "The saved progress can't be used. The download has to start again.",
            Fix::Restart,
        );
    }
    if has("could not merge the video")
        || has("ffmpeg failed")
        || has("ffmpeg exited")
        || has("postprocessing")
        || has("post-process")
    {
        return t("The video and its sound couldn't be joined.", Fix::Retry);
    }
    if has("hls stream") || has("dash stream") || has("hls error") || has("dash error") {
        return t("The stream couldn't be downloaded.", Fix::Retry);
    }
    if has("ftp error") {
        return t("The FTP server refused the download.", Fix::Retry);
    }
    if has("not a valid torrent")
        || has("bencode")
        || has("bdecode")
        || has("isn't a torrent")
        || low == "not a torrent"
        || low == "not a torrent file"
        || has("invalid base64")
        || has("error decoding torrent")
    {
        return t("This isn't a valid torrent file.", Fix::None);
    }
    if has("magnet url") || has("magnet link") || has("infohash") {
        return t("Prism can't use this magnet link.", Fix::None);
    }
    if has("could not be added") || has("torrent was not added") || has("error adding torrent") {
        return t("The torrent couldn't be added. Try it again.", Fix::Retry);
    }
    if has("not a file of this torrent")
        || has("files aren't known")
        || has("metadata not resolved")
        || has("not resolved")
        || has("unknown torrent")
    {
        return t(
            "Prism doesn't know what is in this torrent yet. Try it again in a while.",
            Fix::Retry,
        );
    }
    if has("could not keep the .torrent file") {
        return t("The torrent file couldn't be saved.", Fix::Retry);
    }
    if has("torrent that has started stays") {
        return t("A torrent that has started stays in its folder.", Fix::None);
    }
    if has("only a finished torrent") {
        return t("Only a finished torrent can be seeded.", Fix::None);
    }
    if has("torrent was removed") {
        return t("The torrent was removed.", Fix::Restart);
    }
    if has("chosen part starts after the end") {
        return t(
            "The chosen part starts after the end of the video.",
            Fix::ChooseQuality,
        );
    }
    if has("stream's index") || has("stream ends before its index") || has("no stream to cut") {
        return t(
            "This part can't be cut out of the video. Download the whole video.",
            Fix::ChooseQuality,
        );
    }
    if has("pause the download before renaming") {
        return t(
            "Pause the download before renaming or moving it.",
            Fix::None,
        );
    }
    if has("stop uploading the torrent before") {
        return t(
            "Prism is seeding this torrent. Stop seeding it first, then move it.",
            Fix::None,
        );
    }
    if has("the system is downloading it right now") {
        return t(
            "The system is downloading this file right now. Try it again when it's done.",
            Fix::Retry,
        );
    }
    if has("handed over") {
        return t(
            "The system isn't downloading this file any more. Try it again.",
            Fix::Retry,
        );
    }
    if has("download is busy")
        || has("didn't stop in time")
        || has("the download is not running")
        || has("the download stopped before")
    {
        return t("The download is busy. Try again in a moment.", Fix::Retry);
    }
    if has("capture expired") || has("batch expired") {
        return t(
            "This question is out of date. Open the link again.",
            Fix::None,
        );
    }
    if low == "unknown item"
        || low == "unknown download"
        || has("the download was deleted")
        || has("no download with id")
    {
        return t("This download isn't in the list any more.", Fix::None);
    }
    if has("a file with this name is already here") {
        return t("A file with this name is already here.", Fix::None);
    }
    if has("this address is a playlist") {
        return t(
            "There is a whole playlist at this address, not one video.",
            Fix::OpenBrowser,
        );
    }
    if has("nobody who has this torrent was found") {
        return t("Nobody with this torrent answered yet.", Fix::Retry);
    }
    if has("names a file outside its folder") {
        return t(
            "This torrent wants to save files outside its folder, so Prism didn't add it.",
            Fix::None,
        );
    }
    if has("invalid range [") {
        return t(
            "The numbers in the brackets aren't right. Write them like [01-20].",
            Fix::None,
        );
    }
    if has("pattern expands to") {
        return t("That would be too many links at once.", Fix::None);
    }
    if has("another download has this torrent") {
        return t("This torrent is already in the list.", Fix::None);
    }
    if has("torrent's files are no longer complete") {
        return t(
            "Some files of the torrent are missing, so it can't be seeded.",
            Fix::Restart,
        );
    }
    if has("received file") && has("download") {
        return t(
            "Someone sent you this file, so it can't be downloaded again.",
            Fix::None,
        );
    }
    if has("pick at least one file") {
        return t("Pick at least one file", Fix::None);
    }
    if has("built-in categories cannot be deleted") {
        return t("Built-in categories can't be deleted.", Fix::None);
    }
    if has("main queue cannot be deleted") {
        return t("The main queue can't be deleted.", Fix::None);
    }
    if has("unknown grabber project") {
        return t("This site isn't in the list any more.", Fix::None);
    }
    if has("login failed") {
        return t(
            "The site didn't accept the user name and password.",
            Fix::SignIn,
        );
    }
    if has("the archive needs a password") || has("wrong password") {
        return (archive_problem("needsPassword"), Fix::ArchivePassword);
    }
    for (words, reason, fix) in [
        (
            "parts of the archive are missing",
            "missingParts",
            Fix::None,
        ),
        ("the archive is damaged", "damaged", Fix::Restart),
        ("the archive unpacks to far more", "tooBig", Fix::None),
        ("can't extract rar archives", "noRar", Fix::None),
        ("an archive prism can extract", "unsupported", Fix::None),
        ("can't extract this archive", "unsupported", Fix::None),
        ("the archive has more than", "tooBig", Fix::None),
        ("not a finished archive", "unsupported", Fix::None),
        (
            "the archive has paths that are too long",
            "longPath",
            Fix::None,
        ),
    ] {
        if has(words) {
            return (archive_problem(reason), fix);
        }
    }
    if has("changing the address of") {
        return t(
            "The address of this download can't be changed. Remove it and add the new one.",
            Fix::None,
        );
    }
    if has("is not supported:") || low.starts_with("unsupported:") {
        return t("Prism can't download this kind of video.", Fix::OpenBrowser);
    }
    if has("torrent source") || has("missing request") || has("invalid stored request") {
        return t(
            "What Prism saved about this download is damaged. Remove it and add it again.",
            Fix::None,
        );
    }
    if has("settings not saved") || has("save settings") {
        return t("The settings couldn't be saved. Try it again.", Fix::Retry);
    }
    if has("database") || has("sqlite") || has("a download can't be read") {
        return t(
            "Prism couldn't save its list of downloads. Try it again.",
            Fix::Retry,
        );
    }
    if has("tls setup failed") || has("cannot create http client") {
        return t(
            "Prism couldn't start a safe connection. Close Prism and open it again.",
            Fix::Retry,
        );
    }
    if has("already exists") {
        return t("A file with this name is already here.", Fix::None);
    }
    if low.starts_with("format ") && low.ends_with(" not found") {
        return t(
            "This quality isn't there any more. Choose another one.",
            Fix::ChooseQuality,
        );
    }
    if has("no such file") || has("cannot find the") || has("(os error 2)") || has("is missing") {
        return t("The file is no longer there.", Fix::Restart);
    }
    if has("too large") || has("too big") {
        return t("The file is too big.", Fix::None);
    }
    if has("cancelled") {
        return t("Cancelled", Fix::Retry);
    }
    if has("download paused") || has("download is paused") {
        return t("The download is paused.", Fix::None);
    }
    if has("nothing added") {
        return t("Nothing was added. Try it again.", Fix::Retry);
    }
    if has("json error") || has("expected value at line") || has("invalid type:") {
        return t(
            "The server sent something Prism can't read. Try it again.",
            Fix::Retry,
        );
    }
    if has("torrent error") || has("torrent files:") {
        return t(
            "The torrent stopped because of an error. Try it again.",
            Fix::Retry,
        );
    }
    if has("internal error") || has("crashed") || has("panicked") || has("job dropped") {
        return t(
            "The download stopped by an error in Prism. Try it again, what is already downloaded stays.",
            Fix::Retry,
        );
    }
    if let Some(found) = crate::sites::unread(&low) {
        return found;
    }
    t("Something went wrong.", Fix::Retry)
}

/// The words behind an error, for those who want to know more: without secrets, and without the
/// advice of yt-dlp and of the desktop app, which leads nowhere on a phone.
pub fn details(raw: &str) -> String {
    const LONGEST: usize = 600;
    // Marks that turn the direction of text around would show something else than what is there.
    let visible = |c: &char| {
        *c == '\n'
            || !(c.is_control()
                || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}'))
    };
    let words = crate::diag::redact(crate::sites::words(raw));
    let mut out: String = words.chars().filter(visible).take(LONGEST).collect();
    if words.chars().count() > LONGEST {
        out.push('…');
    }
    out
}

/// "1.4 GB" from MiB, for a sentence. The apps format sizes themselves; here the number is part
/// of an error that came as text.
fn size_mib(mib: u64) -> String {
    size(mib.saturating_mul(1 << 20))
}

pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 || v >= 100.0 {
        format!("{v:.0} {}", UNITS[i])
    } else {
        format!("{v:.1} {}", UNITS[i])
    }
}

/// What a running download says about itself ("Merging video and audio 40%").
pub fn detail(raw: &str) -> Text {
    let raw = raw.trim();
    if let Some(n) = raw
        .strip_suffix(" peers")
        .and_then(|n| n.parse::<i64>().ok())
    {
        return Text {
            key: "{count} peers".into(),
            args: [("count".to_string(), n.to_string())].into(),
            count: Some(n),
        };
    }
    // "network error: … — retrying in 4 s"
    let retry = raw.rsplit_once(" — retrying in ").and_then(|(why, r)| {
        let secs: u64 = r.strip_suffix(" s")?.parse().ok()?;
        Some((why, secs))
    });
    if let Some((why, secs)) = retry {
        // Waiting won't make a certificate valid or a proxy's address right, so that is said at once.
        let low = without_names(why).to_ascii_lowercase();
        return match certificate(&low, SystemTime::now()).or_else(|| proxy(&low)) {
            Some((text, _)) => text,
            None => Text::new("Trying again in {secs} s").arg("secs", secs),
        };
    }
    if let Some(n) = after(raw, "Server allows ").and_then(|r| r.strip_suffix(" connections")) {
        return Text::new("The server limits connections to {limit}").arg("limit", n);
    }
    if raw.starts_with("Link expired") {
        return Text::new("The link has expired.");
    }
    if let Some((a, b)) = after(raw, "Fragment ").and_then(|r| r.split_once(" of ")) {
        return Text::new("Part {part} of {total}")
            .arg("part", a)
            .arg("total", b);
    }
    let (name, percent) = match raw.rsplit_once(' ') {
        Some((n, p)) if p.ends_with('%') => (n, Some(p.to_string())),
        _ => (raw, None),
    };
    let key = match name {
        "Resolving formats" | "Preparing yt-dlp" | "Starting" => "Reading the video's page",
        "Finding the part" => "Finding the part",
        "Muxing with ffmpeg" | "Remuxing with ffmpeg" | "Merging video and audio" => {
            "Joining video and sound"
        }
        "Cutting the part" => "Cutting the part",
        "Extracting audio" => "Taking out the sound",
        "Converting" => "Converting",
        "Embedding subtitles" => "Adding subtitles",
        "Embedding thumbnail" => "Adding the thumbnail",
        "Writing metadata" => "Writing the details",
        "Applying SponsorBlock" => "Applying SponsorBlock",
        "Moving file" | "Finishing" | "Post-processing" => "Finishing",
        "Checking existing data" => "Checking the data on the device",
        "Fetching metadata" => "Getting the torrent's details",
        other if other.starts_with("yt-dlp") => "Downloading",
        other => return Text::new(other),
    };
    match percent {
        Some(p) => Text::new(format!("{key} {{percent}}")).arg("percent", p),
        None => Text::new(key),
    }
}

/// What the core says once, by its title (`CoreEvent::Notify`).
pub fn message(title: &str) -> Text {
    use prism_core::manager as m;
    Text::new(match title {
        m::NOT_DELETED => "Another app is using a file, so it couldn't be deleted.",
        m::MP4_SKIPPED => "The MP4 couldn't be made. The original file stayed.",
        m::MP4_NO_SPACE => "There isn't enough space for the MP4. The original file stayed.",
        m::ORIGINAL_STAYED => "The MP4 is saved, but the original file couldn't be deleted.",
        other => other,
    })
}

/// Why an archive wasn't extracted.
pub fn archive_problem(reason: &str) -> Text {
    Text::new(match reason {
        "needsPassword" => "The archive needs a password.",
        "missingParts" => "Some parts of the archive are missing.",
        "damaged" => "The archive is damaged.",
        "noSpace" => "There isn't enough space to extract the archive.",
        "tooBig" => "The archive would unpack to far more than it should, so Prism stopped.",
        "unsupported" => "Prism can't extract this kind of archive.",
        "noRar" => "Prism can't unpack RAR files in this version.",
        "longPath" => {
            "The folders in the archive are nested too deep or have names too long for this device."
        }
        "busy" => "The archive is being extracted already.",
        "interrupted" => "Extracting was interrupted.",
        _ => "The archive couldn't be extracted.",
    })
}

/// Why a ZIP's contents couldn't be listed or taken out (see `prism_core::manager::PeekProblem`).
pub fn zip_problem(code: &str) -> Text {
    Text::new(match code.trim_start_matches("zip:") {
        "noRanges" => "The server doesn't let Prism look inside the archive.",
        "notZip" => "This isn't a ZIP archive.",
        "split" => "The archive is split into parts, so its contents can't be listed.",
        "tooBig" => "The archive has too many files to list.",
        "protected" => "The server wants a sign-in or a fresh link.",
        "changed" => "The file on the server has changed. Open it again.",
        "network" => "The connection dropped.",
        "damaged" => "The archive is damaged.",
        "disk" => "The file couldn't be saved.",
        "unsupported" => "Prism can't take this file out on its own. Download the whole archive.",
        "cancelled" => "Cancelled",
        _ => "The server isn't answering.",
    })
}

/// The icon and tint of a file, the same as in the desktop list (`present.ts`).
pub fn file_visual(name: &str, kind: ItemKind, category: &str) -> (&'static str, &'static str) {
    if kind == ItemKind::Torrent {
        return ("magnet", "type-archive");
    }
    let ext = name
        .rsplit_once('.')
        .filter(|(stem, _)| !stem.is_empty())
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "mp4" | "mkv" | "webm" | "mov" | "avi" | "m4v" | "flv" | "wmv" | "ts" | "m3u8" | "mpd" => {
            ("file-video", "type-video")
        }
        "mp3" | "m4a" | "flac" | "wav" | "ogg" | "opus" | "aac" | "wma" => {
            ("file-audio", "type-audio")
        }
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "avif" | "bmp" | "svg" | "tif" | "tiff"
        | "heic" | "raw" => ("file-image", "type-image"),
        "zip" | "rar" | "7z" | "tar" | "gz" | "xz" | "zst" | "bz2" | "tgz" | "cab" => {
            ("file-archive", "type-archive")
        }
        "pdf" => ("file-pdf", "type-document"),
        "doc" | "docx" | "txt" | "md" | "rtf" | "odt" | "xls" | "xlsx" | "csv" | "ppt" | "pptx"
        | "epub" => ("file-document", "type-document"),
        "exe" | "msi" | "msix" | "appx" | "dmg" | "pkg" | "deb" | "rpm" | "appimage" | "apk"
        | "ipa" => ("file-exe", "type-program"),
        "iso" | "img" | "vhd" | "vhdx" => ("disk-image", "type-program"),
        "ttf" | "otf" | "woff" | "woff2" => ("file-font", "type-other"),
        "js" | "py" | "rs" | "go" | "c" | "cpp" | "java" | "json" | "xml" | "html" | "css"
        | "sh" => ("file-code", "type-other"),
        "torrent" => ("torrent", "type-other"),
        _ if matches!(kind, ItemKind::Video | ItemKind::Hls | ItemKind::Dash)
            || category == "video" =>
        {
            ("file-video", "type-video")
        }
        _ if category == "music" => ("file-audio", "type-audio"),
        _ => ("file", "type-other"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use prism_engine::EngineError;

    /// Every sentence of the engine is recognised, so none reaches people as "something went
    /// wrong" and none in English.
    #[test]
    fn engine_errors_have_human_texts() {
        let all = [
            EngineError::Http { status: 401 },
            EngineError::Http { status: 403 },
            EngineError::Http { status: 404 },
            EngineError::Http { status: 410 },
            EngineError::Http { status: 429 },
            EngineError::Http { status: 503 },
            EngineError::Http { status: 418 },
            EngineError::Network {
                message: "x".into(),
            },
            EngineError::Timeout,
            EngineError::Io {
                message: "x".into(),
            },
            EngineError::NoSpace {
                needed: 5 << 30,
                available: 1 << 30,
            },
            EngineError::ValidatorMismatch,
            EngineError::RangeNotSupported,
            EngineError::LinkExpired,
            EngineError::BrowserCheck,
            EngineError::WebPage,
            EngineError::ChecksumMismatch {
                expected: "a".into(),
                actual: "b".into(),
                path: "x".into(),
            },
            EngineError::InvalidUrl {
                message: "x".into(),
            },
            EngineError::Ftp {
                message: "x".into(),
            },
            EngineError::Hls {
                message: "x".into(),
            },
            EngineError::Dash {
                message: "x".into(),
            },
            EngineError::Remux {
                message: "x".into(),
            },
            EngineError::InvalidResumeState {
                message: "x".into(),
            },
        ];
        for e in all {
            let (text, fix) = error(&e.user_message());
            assert_ne!(text.key, "Something went wrong.", "{e:?}");
            assert_ne!(fix, Fix::None, "{e:?}");
        }
    }

    /// What the core says to a tap, with the way out that can help.
    #[test]
    fn the_cores_sentences_have_human_texts() {
        for (raw, fix) in [
            ("save settings: database or disk is full", Fix::FreeSpace),
            ("Stop uploading the torrent before moving it", Fix::None),
            ("The system is downloading it right now", Fix::Retry),
            ("The download is busy. Try again in a moment.", Fix::Retry),
            ("the download didn't stop in time", Fix::Retry),
            ("capture expired", Fix::None),
            ("batch expired", Fix::None),
            ("unknown item", Fix::None),
            ("Another download has this torrent", Fix::None),
            ("The torrent's files are no longer complete", Fix::Restart),
            (
                "start torrent session: error initializing persistent DHT: error binding UDP socket",
                Fix::Retry,
            ),
            ("start torrent session: no home folder", Fix::Retry),
            ("read torrent: error decoding torrent: EOF", Fix::None),
            (
                "yt-dlp failed: ERROR: The page is too big",
                Fix::OpenBrowser,
            ),
            (
                "ERROR: A piece of the video is too big to be decrypted in an app",
                Fix::ChooseQuality,
            ),
            (
                "yt-dlp failed: ERROR: yt-dlp could not start\nPermission denied",
                Fix::Retry,
            ),
            ("Python could not start: no memory", Fix::Retry),
            ("The files of the video tools are missing.", Fix::None),
            (
                "yt-dlp is not available (install it or set a custom path)",
                Fix::None,
            ),
            ("A file with this name is already here.", Fix::None),
            (
                "This address is a playlist; pick its videos in the video dialog",
                Fix::OpenBrowser,
            ),
            (
                "Nobody who has this torrent was found. Try again later.",
                Fix::Retry,
            ),
            (
                "the torrent names a file outside its folder (../a); it was not added",
                Fix::None,
            ),
            ("invalid range [9-]", Fix::None),
            ("pattern expands to 20000 URLs (limit 10000)", Fix::None),
            ("disk error: x", Fix::ChooseFolder),
            (
                "HTTP status 404 for https://a.cz/status/500",
                Fix::ChangeAddress,
            ),
            ("HTTP status 502 for https://a.cz/x", Fix::Retry),
            ("server responded with HTTP 418", Fix::Retry),
            ("Pick at least one file", Fix::None),
            (
                "The chosen part starts after the end of the video",
                Fix::ChooseQuality,
            ),
            ("the part is not in the stream's index", Fix::ChooseQuality),
            (
                "not enough free space: the files need 5 bytes, 3 are free",
                Fix::FreeSpace,
            ),
            ("wrong password", Fix::ArchivePassword),
            ("the archive is damaged: bad header", Fix::Restart),
            (
                "this version of Prism can't extract RAR archives",
                Fix::None,
            ),
            ("the server closed the connection early", Fix::Retry),
            (
                "This download is not supported: live HLS streams (no EXT-X-ENDLIST).",
                Fix::Retry,
            ),
            (
                "This download is not supported: SAMPLE-AES encrypted HLS (DRM).",
                Fix::OpenBrowser,
            ),
            (
                "This download is not supported: multi-period DASH manifests.",
                Fix::OpenBrowser,
            ),
            (
                "unsupported: a live stream can't be saved on a phone until it ends",
                Fix::Retry,
            ),
            ("Internal error: worker panicked: x.", Fix::Retry),
            ("the download crashed", Fix::Retry),
            ("The file /sdcard/a.zip already exists.", Fix::None),
            ("FFmpeg is unavailable", Fix::None),
            (
                "Network problem: error sending request: client error (Connect): tunnel error: unsuccessful.",
                Fix::Retry,
            ),
            ("proxy: invalid port", Fix::Retry),
            (
                "Your proxy requires a user name and password, or the given ones were rejected (HTTP 407).",
                Fix::Retry,
            ),
            ("Only a finished torrent can be uploaded", Fix::None),
            ("A torrent that has started stays in its folder", Fix::None),
            ("the torrent's files aren't known", Fix::Retry),
            ("the torrent could not be added; try again", Fix::Retry),
            ("provided path is not a valid magnet URL", Fix::None),
            ("invalid stored request: missing field", Fix::None),
            ("save settings: database is locked", Fix::Retry),
            ("database is locked", Fix::Retry),
            (
                "open /sdcard/a: No such file or directory (os error 2)",
                Fix::Restart,
            ),
            ("disk error: Too many open files (os error 24)", Fix::Retry),
            ("HTTP error: error decoding response body", Fix::Retry),
            (
                "yt-dlp finished but did not report the output file",
                Fix::ChooseFolder,
            ),
            ("format 137 not found", Fix::ChooseQuality),
            ("Login failed: 401", Fix::SignIn),
        ] {
            let (text, got) = error(raw);
            assert_ne!(text.key, "Something went wrong.", "{raw}");
            assert_eq!(got, fix, "{raw}");
        }
        // Only a port in use is a port in use.
        let session = |why: &str| error(&format!("start torrent session: {why}")).0.key;
        assert!(!session("no home folder").contains("port"));
        assert!(session("error binding UDP socket").contains("port"));
    }

    /// The words of rustls with each system's own check, and of yt-dlp.
    #[test]
    fn a_site_without_a_valid_certificate_is_named() {
        let site = "The site has no valid security certificate, so Prism didn't download from it.";
        let clock = "The site has no valid security certificate, or this device has the wrong date, so Prism didn't download from it.";
        let rustls = |why: &str| {
            EngineError::Network {
                message: format!(
                    "error sending request for url (https://expired.example.com/a?timeout=1): \
                     client error (Connect): invalid peer certificate: {why}"
                ),
            }
            .user_message()
        };
        let ytdlp = |why: &str| {
            format!(
                "ERROR: [generic] Unable to download webpage: [SSL: CERTIFICATE_VERIFY_FAILED] \
                 certificate verify failed: {why} (_ssl.c:1006)"
            )
        };
        for (raw, key, fix) in [
            (rustls("Expired"), clock, Fix::ChangeAddress),
            (rustls("NotValidYet"), clock, Fix::ChangeAddress),
            (
                rustls(
                    "certificate not valid yet: verification time 1262304000 (UNIX), but \
                     certificate is not valid before 1762304000 (500000000 seconds in future)",
                ),
                clock,
                Fix::ChangeAddress,
            ),
            (
                rustls(
                    r#"Other(OtherError("Certifikát „example.com“ má prošlou platnost: -67818"))"#,
                ),
                clock,
                Fix::ChangeAddress,
            ),
            (rustls("NotValidForName"), site, Fix::ChangeAddress),
            (
                rustls(
                    r#"certificate not valid for name "expired.cz"; certificate is only valid for b.cz"#,
                ),
                site,
                Fix::ChangeAddress,
            ),
            (rustls("UnknownIssuer"), site, Fix::ChangeAddress),
            (rustls("Revoked"), site, Fix::ChangeAddress),
            (ytdlp("certificate has expired"), clock, Fix::ChangeAddress),
            (
                ytdlp("Hostname mismatch, certificate is not valid for 'a.cz'."),
                site,
                Fix::ChangeAddress,
            ),
            (ytdlp("self-signed certificate"), site, Fix::ChangeAddress),
        ] {
            let (text, got) = error(&raw);
            assert_eq!((text.key.as_str(), got), (key, fix), "{raw}");
        }
        // The clock went back to its beginning: the site is fine, the date isn't.
        let reset = SystemTime::UNIX_EPOCH;
        let (text, fix) = certificate(&rustls("NotValidYet").to_lowercase(), reset).unwrap();
        assert!(text.key.starts_with("This device has the wrong date"));
        assert_eq!(fix, Fix::Retry);
        let (text, _) = certificate(&rustls("UnknownIssuer").to_lowercase(), reset).unwrap();
        assert_eq!(text.key, site);
        assert_eq!(certificate("certificate.pdf expired", reset), None);
    }

    #[test]
    fn words_in_an_address_are_no_reason() {
        for url in [
            "https://drm-free.example.com/checksum/timeout.zip",
            "https://a.cz/x(1)/dns/invalid%20peer/expired?e=http_403",
        ] {
            let e = EngineError::Network {
                message: format!("error sending request for url ({url}): connection reset"),
            };
            assert_eq!(error(&e.user_message()).0.key, "The connection dropped.");
        }
    }

    #[test]
    fn words_in_a_path_are_no_reason() {
        for raw in [
            r"create C:\Temp\.tmpwIDDrm\Prism: Cannot create a file when that file already exists. (os error 183)",
            "create /storage/emulated/0/DRM free (dns)/timeout: File exists (os error 17)",
            "/sdcard/My checksum/a drm.zip (os error 13): Permission denied",
            "disk error: /sdcard/It's a timeout.mp4: Permission denied (os error 13)",
            r#"open "/data/http 404/disk is full": Permission denied"#,
            "[Errno 13] Permission denied: '/sdcard/a timeout.mp4'",
        ] {
            let (text, fix) = error(raw);
            assert_eq!(text.key, "Prism can't write to this folder.", "{raw}");
            assert_eq!(fix, Fix::ChooseFolder);
        }
        // A slash alone is no path.
        assert_eq!(
            without_names("I/O error / HTTP/2 a/b"),
            "I/O error / HTTP/2 a/b"
        );
    }

    /// The core doesn't know which one it is.
    #[test]
    fn a_video_without_a_usable_format_is_not_called_protected() {
        let (text, _) = error("No downloadable format (DRM-protected or unsupported)");
        assert!(text.key.contains(" or "), "{}", text.key);
    }

    #[test]
    fn missing_space_says_how_much() {
        let e = EngineError::NoSpace {
            needed: 3 << 30,
            available: 1 << 30,
        };
        let (text, fix) = error(&e.user_message());
        assert_eq!(fix, Fix::FreeSpace);
        assert_eq!(text.args["size"], "2.0 GB");
        assert_eq!(text.args["sizeBytes"], (2u64 << 30).to_string());
    }

    #[test]
    fn details_become_texts() {
        assert_eq!(detail("Merging video and audio 40%").args["percent"], "40%");
        assert_eq!(detail("12 peers").count, Some(12));
        assert_eq!(detail("Fragment 3 of 90").args["total"], "90");
        assert_eq!(detail("Resolving formats").key, "Reading the video's page");
        let retry = |why: &str| detail(&format!("network error: {why} — retrying in 4 s"));
        let reset = retry("error sending request for url (https://a.cz/?token=1): reset");
        assert_eq!(reset.key, "Trying again in {secs} s");
        assert_eq!(reset.args["secs"], "4");
        let cert = retry("client error (Connect): invalid peer certificate: UnknownIssuer");
        assert!(cert.key.starts_with("The site has no valid security"));
        let sign_in = prism_engine::EngineError::Http { status: 407 }.user_message();
        let (proxy, _) = error(&sign_in);
        assert!(proxy.key.contains("through your proxy"), "{}", proxy.key);
        for why in [
            "client error (Connect): tunnel error: failed to create underlying connection",
            "client error (Connect): tunnel error: proxy authorization required",
            "client error (Connect): SOCKS error: Proxy server unreachable",
        ] {
            let proxy = retry(why).key;
            assert!(proxy.contains("through your proxy"), "{why}: {proxy}");
        }
        assert_eq!(detail("Server allows 4 connections").args["limit"], "4");
        assert_eq!(
            detail("Link expired — use Refresh address").key,
            "The link has expired."
        );
    }

    #[test]
    fn icons_match_the_desktop() {
        assert_eq!(
            file_visual("a.PDF", ItemKind::Http, "documents").0,
            "file-pdf"
        );
        assert_eq!(file_visual("a", ItemKind::Video, "video").0, "file-video");
        assert_eq!(file_visual("a", ItemKind::Torrent, "other").0, "magnet");
        assert_eq!(file_visual(".zip", ItemKind::Http, "other").0, "file");
    }
}
