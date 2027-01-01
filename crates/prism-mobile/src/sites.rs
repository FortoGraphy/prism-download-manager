//! Why a site doesn't give its video, from yt-dlp's words: a sentence and the button that helps.
//!
//! yt-dlp speaks to people who write commands ("use --cookies"), and every site has its own
//! sentence for the same thing. The words here come from the errors of yt-dlp 2026.12.12.

use crate::types::{Fix, PrismError, Text};
use std::sync::OnceLock;

type Rule = (&'static [&'static str], &'static str, Fix);

const ROBOT: &str =
    "The site wants to check that you aren't a robot. Wait a while, or try another network.";
const SIGN_IN: &str = "The site shows this only to people who are signed in. Sign in there in Prism Browser, then download it from its page.";
const BUSY: &str = "The server is getting too many requests. Try again in a while.";
const ONLY_BROWSER: &str = "The site lets only a browser download this file.";
const COUNTRY: &str = "This isn't available in your country.";
const NO_VIDEO: &str = "Prism found no video on this page.";
const NO_VIDEO_IN_POST: &str = "There is no video in this post. Open it in Prism Browser and hold your finger on a photo to save it.";
const LOCKED: &str = "The video is locked with a password. Open its page and enter it there.";
const UNREAD: &str = "Prism couldn't read the video on this page. Open the page in Prism Browser and try it from there.";
/// The same where the user already is in Prism Browser.
const UNREAD_THERE: &str = "Prism couldn't read the video on this page. Try again in a while.";

/// YouTube without an account: signing in is no way out there.
const YOUTUBE: &[Rule] = &[
    (
        &["not a bot", "captcha"],
        "YouTube wants to check that you aren't a robot. Wait a while, or try another network.",
        Fix::Retry,
    ),
    (
        &["ip is likely being blocked"],
        "YouTube refuses connections from this network. Wait a while, or try another one.",
        Fix::Retry,
    ),
    (
        &[
            "confirm your age",
            "age-restricted",
            "inappropriate for some users",
        ],
        "The video is only for signed-in adults, so Prism can't get it.",
        Fix::None,
    ),
    (
        &["members-only", "join this channel", "channel's members"],
        "The video is only for the channel's members.",
        Fix::None,
    ),
    (
        &["requires payment", "premium", "purchase", "rental"],
        "People pay YouTube for this video, so Prism can't get it.",
        Fix::None,
    ),
    (
        &["private video", "video is private"],
        "The video is private.",
        Fix::None,
    ),
    (
        &["please sign in", "login details are needed"],
        "YouTube shows this only to signed-in people, so Prism can't get it.",
        Fix::None,
    ),
    (
        &["page needs to be reloaded"],
        "YouTube didn't give out the video this time. Try it again.",
        Fix::Retry,
    ),
];

/// Every site. The first rule that fits wins, so the exact ones come first.
const SITES: &[Rule] = &[
    (
        &[
            "not a bot",
            "captcha",
            "suspected as a bot",
            "requests automated",
            "client challenge",
            "js challenge",
        ],
        ROBOT,
        Fix::Retry,
    ),
    // Instagram: no more posts today without an account.
    (
        &["redirected to the login page", "posts anonymously"],
        SIGN_IN,
        Fix::OpenBrowser,
    ),
    (
        &[
            "too many requests",
            "rate limit",
            "rate-limit",
            "http error 429",
            "reached your play limit",
        ],
        BUSY,
        Fix::Retry,
    ),
    (
        &["tls fingerprint", "impersonat"],
        ONLY_BROWSER,
        Fix::OpenBrowser,
    ),
    (
        &[
            "ip address is",
            "ip is likely",
            "blocked by server",
            "rejected by server",
        ],
        "The site refuses connections from this network. Wait a while, or try another one.",
        Fix::Retry,
    ),
    (
        &[
            "blocked by decision of",
            "for legal reasons",
            "http error 451",
        ],
        COUNTRY,
        Fix::None,
    ),
    (
        &["drm"],
        "The video is protected against copying (DRM), so it can't be downloaded.",
        Fix::OpenBrowser,
    ),
    // yt-dlp's own list of pirate sites and of those that asked to be left out.
    (
        &["used for piracy", "will not be supported"],
        "Prism can't download from this site.",
        Fix::None,
    ),
    (
        &[
            "password-protected",
            "password protected",
            "protected by a pass",
            "wrong password",
            "wrong video password",
            "video password",
        ],
        LOCKED,
        Fix::OpenBrowser,
    ),
    (
        &[
            "geo restrict",
            "geo-restrict",
            "geoblock",
            "geo-block",
            "your country",
            "this country",
            "your region",
            "this region",
            "from your location",
            "video restricted to",
            "mainland china",
            "available in china",
            "available in taiwan",
            "available in sweden",
            "invalid area",
        ],
        COUNTRY,
        Fix::None,
    ),
    (
        &[
            "paid",
            "requires payment",
            "not free",
            "to pay",
            "purchase",
            "rental",
            "premium",
            "subscri",
            "supporter",
            "ticket",
            "vip account",
            "tv provider",
            "cable service",
        ],
        "The site gives this only to people who paid for it. If you did, sign in there in Prism Browser and download it from its page.",
        Fix::OpenBrowser,
    ),
    (
        &[
            "confirm your age",
            "age-restricted",
            "age restricted",
            "age verif",
            "adult verif",
            "inappropriate for some users",
            "older than 1",
            "nsfw",
            "sensitive content",
        ],
        "The site shows this only to signed-in adults. Sign in there in Prism Browser, then download it from its page.",
        Fix::OpenBrowser,
    ),
    (
        &[
            "private video",
            "private playlist",
            "private subreddit",
            "private show",
            "is private",
            "are private",
            "either private",
            "is protected",
            "protected tweet",
        ],
        "This is private. If you may see it, sign in there in Prism Browser and download it from its page.",
        Fix::OpenBrowser,
    ),
    (
        &[
            "members only",
            "members-only",
            "for members",
            "available for members",
            "first members",
        ],
        "The site gives this only to its members. If you are one, sign in there in Prism Browser and download it from its page.",
        Fix::OpenBrowser,
    ),
    (
        &[
            "still be uploading",
            "is processing",
            "processing this video",
            "not downloadable yet",
            "available shortly",
        ],
        "The site is still getting the video ready. Try again later.",
        Fix::Retry,
    ),
    (
        &[
            "not yet started",
            "not started yet",
            "has not started",
            "hasn't started",
            "event will begin",
            "event will start",
            "premieres in",
            "scheduled to start",
            "is scheduled for",
            "scheduled for",
            "will be available after",
            "not available yet",
            "not yet available",
            "only available after",
        ],
        "The video hasn't started yet.",
        Fix::Retry,
    ),
    (
        &[
            "has ended",
            "was ended",
            "ended and replay",
            "recording is not available",
        ],
        "The live stream is over and the site has no recording of it.",
        Fix::None,
    ),
    (
        &[
            "not currently live",
            "is not live",
            "not live",
            "is offline",
            "currently offline",
            "no active streams",
            "neither archive nor live",
        ],
        "Nobody is streaming there right now.",
        Fix::Retry,
    ),
    (
        &["not necessarily logged in", "cookies are needed"],
        ONLY_BROWSER,
        Fix::OpenBrowser,
    ),
    (
        &[
            "logged-in",
            "logged in",
            "log in",
            "log into",
            "login",
            "sign in",
            "signed in",
            "registered users",
            "requires authentication",
            "account authentication",
            "unverified account",
            "an account",
            "your account",
            "this account does not have access",
            "do not have access",
            "do not have permission",
            "not authorized",
            "session cookies are required",
            "username or password",
            "username and/or password",
            "video is locked",
            "contents locked",
            "http error 401",
        ],
        SIGN_IN,
        Fix::OpenBrowser,
    ),
    (
        &[
            "been removed",
            "was removed",
            "been deleted",
            "was deleted",
            "no longer available",
            "no longer exists",
            "in no longer",
            "been terminated",
            "does not exist",
            "content not found",
            "likely expired",
            "stream has expired",
            "rights expired",
            "channel not found",
            "track not found",
            "lecture not found",
            "space not found",
            "show not found",
            "no such podcast",
            "link is expired",
            "expired or no episode",
            "because of copyright",
        ],
        "The video isn't on the site any more.",
        Fix::None,
    ),
    (
        &["requested format is not available"],
        "This quality isn't there any more. Choose another one.",
        Fix::ChooseQuality,
    ),
    // X and Instagram: most of what has no video there are photos.
    (
        &[
            "no video could be found in this tweet",
            "there is no video in this post",
        ],
        NO_VIDEO_IN_POST,
        Fix::OpenBrowser,
    ),
    (
        &[
            "unsupported url",
            "no video",
            "no media",
            "no playable",
            "no formats",
            "no suitable",
            "no source",
            "not a video",
            "not a media",
            "not a valid url",
            "n't contain a",
            "find any video",
            "cannot find video",
            "no embed",
            "no downloads",
            "no supported",
            "not contain a video",
            "not contain any video",
            "not contain audio",
            "not have a video",
            "not have any video",
            "an audio or video",
            "is not supported",
            "are not supported",
            "currently unsupported",
            "unsupported embed",
            "unsupported page",
        ],
        NO_VIDEO,
        Fix::OpenBrowser,
    ),
    (
        &[
            "unavailable",
            "not available",
            "inaccessible",
            "content is unreachable",
            "is restricted",
            "is unplayable",
        ],
        "The video isn't available.",
        Fix::OpenBrowser,
    ),
];

/// Whether `low` (small letters) are yt-dlp's words: "yt-dlp failed (exit code 1): [vimeo] 1: …".
fn from_yt_dlp(low: &str) -> bool {
    low.contains("yt-dlp") || low.starts_with("error: ") || tag(low) > 0
}

/// The length of "[vimeo] 76979871: " at the start.
fn tag(s: &str) -> usize {
    static TAG: OnceLock<regex::Regex> = OnceLock::new();
    TAG.get_or_init(|| {
        regex::Regex::new(r"^\[[A-Za-z0-9][A-Za-z0-9:._+-]*\] (?:[^\s:]+: )?")
            .expect("a valid pattern")
    })
    .find(s)
    .map_or(0, |m| m.end())
}

/// What the site or yt-dlp said, without the advice for yt-dlp's command line ("Use --cookies,
/// …", "please report this issue on …") and without what the core adds around it.
pub(crate) fn words(raw: &str) -> &str {
    let raw = raw.trim();
    let raw = match raw.find(" failed (exit code ") {
        Some(at) if at < 40 => raw[at..].split_once("): ").map_or(raw, |(_, r)| r),
        _ => raw.strip_prefix("yt-dlp failed: ").unwrap_or(raw),
    };
    let raw = raw
        .strip_prefix("ERROR: ")
        .or_else(|| raw.strip_prefix("error: "))
        .unwrap_or(raw);
    // The same length, so the places fit.
    let low = raw.to_ascii_lowercase();
    let end = ["\n\ntip:", "please report this issue", " (caused by "]
        .iter()
        .filter_map(|mark| low.find(mark))
        .min()
        .unwrap_or(raw.len());
    let said = &raw[..end];
    let tag = tag(said);
    let end = match said.find(" --").or_else(|| said.find("`-")) {
        // The whole sentence with the option, or what comes before it in the only one.
        Some(option) => {
            let before = &said[..option];
            before
                .rfind(". ")
                .filter(|at| *at > tag)
                .or_else(|| before.rfind(['\n', ';', ',', '(']).filter(|at| *at > tag))
                .unwrap_or(said.len())
        }
        None => said.len(),
    };
    said[..end].trim_end_matches([' ', '\n', ';', ','])
}

fn first(rules: &[Rule], low: &str) -> Option<(Text, Fix)> {
    rules
        .iter()
        .find(|(words, _, _)| words.iter().any(|w| low.contains(w)))
        .map(|(_, text, fix)| (Text::new(*text), *fix))
}

/// The reason in yt-dlp's words, if it is one a site gives. `low`: the error in small letters,
/// without addresses and files.
pub(crate) fn reason(low: &str) -> Option<(Text, Fix)> {
    if !from_yt_dlp(low) {
        return None;
    }
    let all = words(low);
    let said = &all[tag(all)..];
    if low.contains("unable to download video data: http error 403") {
        return Some((
            Text::new(
                "The site stopped sending the video. Try it again, Prism asks for a new link.",
            ),
            Fix::Retry,
        ));
    }
    // "HTTP Error 503: Service Unavailable" is about the server, not about the video.
    if low.contains("http error 5") {
        return None;
    }
    if all.contains("youtube")
        && let Some(found) = first(YOUTUBE, said)
    {
        return Some(found);
    }
    first(SITES, said).or_else(|| {
        let text = if low.contains("--video-password") {
            LOCKED
        } else if low.contains("--cookies") || low.contains("--username") {
            SIGN_IN
        } else {
            return None;
        };
        Some((Text::new(text), Fix::OpenBrowser))
    })
}

/// yt-dlp couldn't read the page and nothing else is known about it.
pub(crate) fn unread(low: &str) -> Option<(Text, Fix)> {
    from_yt_dlp(low).then(|| (Text::new(UNREAD), Fix::OpenBrowser))
}

/// An error about a page the user looks at in Prism Browser: it doesn't send them there.
pub(crate) fn in_browser(e: PrismError) -> PrismError {
    match e {
        PrismError::Failed { text, detail, .. } if text.key == UNREAD => PrismError::Failed {
            text: Text::new(UNREAD_THERE),
            detail,
            fix: Fix::Retry,
        },
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use crate::texts::{details, error};
    use crate::types::Fix;

    const HINT: &str = "Use --cookies, --cookies-from-browser, --username and --password, --netrc-cmd, or --netrc (vimeo) to provide account credentials. See  https://github.com/yt-dlp/yt-dlp/wiki/FAQ#how-do-i-pass-cookies-to-yt-dlp  for how to manually pass cookies";

    #[test]
    fn who_is_in_the_browser_is_not_sent_there() {
        let failed = |key: &str| crate::fail(key, Fix::OpenBrowser);
        let said = |e| {
            let crate::types::PrismError::Failed { text, fix, .. } = super::in_browser(e);
            (text.key, fix)
        };
        assert_eq!(
            said(failed(super::UNREAD)),
            (super::UNREAD_THERE.to_string(), Fix::Retry)
        );
        assert_eq!(
            said(failed(super::SIGN_IN)),
            (super::SIGN_IN.to_string(), Fix::OpenBrowser)
        );
    }

    /// The whole error as the core hands it over, the way `prism_video::VideoError` writes it.
    fn failed(message: &str) -> String {
        prism_video::VideoError::ToolFailed {
            tool: prism_video::Tool::YtDlp,
            code: Some(1),
            message: message.into(),
        }
        .to_string()
    }

    /// https://vimeo.com/76979871 in the first test build said "Something went wrong."
    #[test]
    fn a_site_that_wants_an_account_says_so() {
        let raw = failed(&format!(
            "[vimeo] 76979871: The web client only works when logged-in. {HINT}"
        ));
        let (text, fix) = error(&raw);
        assert_eq!(text.key, super::SIGN_IN);
        assert_eq!(fix, Fix::OpenBrowser);
        // Neither the command line nor the desktop's Settings help on a phone.
        assert_eq!(
            details(&raw),
            "[vimeo] 76979871: The web client only works when logged-in"
        );
    }

    #[test]
    fn what_sites_say_has_a_sentence_and_a_button() {
        for (said, words, fix) in [
            (
                "[instagram] C1: You need to log in to access this content",
                "signed in",
                Fix::OpenBrowser,
            ),
            (
                "[facebook] 1: This video is only available for registered users. Use --cookies-from-browser or --cookies for the authentication.",
                "signed in",
                Fix::OpenBrowser,
            ),
            (
                "[instagram] C1: Instagram sent an empty media response. Check if this post is accessible in your browser without being logged-in. If it is not, then use --cookies-from-browser or --cookies for the authentication.",
                "signed in",
                Fix::OpenBrowser,
            ),
            (
                "[Instagram] C1: The webpage request was redirected to the login page. You have exceeded the rate-limit for accessing posts anonymously. Use --cookies-from-browser or --cookies for the authentication.",
                "signed in",
                Fix::OpenBrowser,
            ),
            (
                "[twitch] 1: HTTP Error 401: Unauthorized",
                "signed in",
                Fix::OpenBrowser,
            ),
            (
                "[youtube] a1: Sign in to confirm you’re not a bot. Use --cookies-from-browser or --cookies for the authentication.",
                "YouTube wants to check",
                Fix::Retry,
            ),
            (
                "[youtube] a1: Sign in to confirm your age. This video may be inappropriate for some users. Use --cookies-from-browser or --cookies for the authentication.",
                "signed-in adults, so Prism",
                Fix::None,
            ),
            (
                "[youtube] a1: Please sign in. Use --cookies-from-browser or --cookies for the authentication.",
                "signed-in people, so",
                Fix::None,
            ),
            (
                "[youtube] a1: Private video. Sign in if you've been granted access to this video. Use --cookies-from-browser",
                "private",
                Fix::None,
            ),
            (
                "[youtube] a1: Join this channel to get access to members-only content like this video, and other exclusive perks.",
                "channel's members",
                Fix::None,
            ),
            (
                "[youtube] a1: This video is available to this channel's members on level: X",
                "channel's members",
                Fix::None,
            ),
            (
                "[youtube] a1: This video requires payment to watch",
                "pay YouTube",
                Fix::None,
            ),
            (
                "[youtube] a1: This video is only available to Music Premium members",
                "pay YouTube",
                Fix::None,
            ),
            (
                "[youtube] a1: Video unavailable. The uploader has not made this video available in your country",
                "in your country",
                Fix::None,
            ),
            (
                "[youtube] a1: Video unavailable. This video contains content from X, who has blocked it in your country on copyright grounds",
                "in your country",
                Fix::None,
            ),
            (
                "[youtube] a1: Video unavailable. This video has been removed by the uploader",
                "any more",
                Fix::None,
            ),
            (
                "[youtube] a1: Video unavailable. This video is no longer available because the YouTube account associated with this video has been terminated.",
                "any more",
                Fix::None,
            ),
            (
                "[youtube] a1: Video unavailable",
                "isn't available",
                Fix::OpenBrowser,
            ),
            (
                "[youtube] a1: This live event will begin in 3 hours.",
                "hasn't started",
                Fix::Retry,
            ),
            (
                "[youtube] a1: Premieres in 20 minutes",
                "hasn't started",
                Fix::Retry,
            ),
            (
                "[youtube] a1: This live stream recording is not available.",
                "is over",
                Fix::None,
            ),
            (
                "[youtube:tab] @a: The channel is not currently live",
                "Nobody is streaming",
                Fix::Retry,
            ),
            (
                "[youtube] a1: We're processing this video. Check back later.",
                "getting the video ready",
                Fix::Retry,
            ),
            (
                "[youtube] a1: This content isn't available, try again later. The current session has been rate-limited by YouTube for up to an hour. It is recommended to use `-t sleep` to add a delay between video requests to avoid exceeding the rate limit.",
                "too many requests",
                Fix::Retry,
            ),
            (
                "[youtube] a1: The page needs to be reloaded.",
                "this time",
                Fix::Retry,
            ),
            (
                "[youtube] a1: Requested format is not available. Use --list-formats for a list of available formats",
                "quality",
                Fix::ChooseQuality,
            ),
            (
                "[Netflix] The requested site is known to use DRM protection. It will NOT be supported.\n       Please DO NOT open an issue",
                "(DRM)",
                Fix::OpenBrowser,
            ),
            (
                "[Piracy] This website is no longer supported since it has been determined to be primarily used for piracy.\n       DO NOT open issues for it",
                "from this site",
                Fix::None,
            ),
            (
                "[x] 1: This video is DRM protected",
                "(DRM)",
                Fix::OpenBrowser,
            ),
            (
                "[vimeo] 1: This video is protected by a password, use the --video-password option",
                "password",
                Fix::OpenBrowser,
            ),
            (
                "[bbc] 1: This video is not available from your location due to geo restriction. You might want to use a VPN or a proxy server (with --proxy) to workaround.",
                "in your country",
                Fix::None,
            ),
            (
                "[bilibili] 1: This video is for premium members only",
                "paid",
                Fix::OpenBrowser,
            ),
            (
                "[twitter] 1: NSFW tweet requires authentication. Use --cookies",
                "adults",
                Fix::OpenBrowser,
            ),
            (
                "[TikTok] 1: This user's account is private. Log into an account that has access",
                "private",
                Fix::OpenBrowser,
            ),
            (
                "[TikTok] 1: Your IP address is blocked from accessing this post",
                "from this network",
                Fix::Retry,
            ),
            (
                "[TikTok] 1: Fresh cookies (not necessarily logged in) are needed. Use --cookies",
                "only a browser",
                Fix::OpenBrowser,
            ),
            (
                "[germanupa] 1: This video is only available for members. Use --cookies",
                "members",
                Fix::OpenBrowser,
            ),
            (
                "[Udemy] Udemy asks you to solve a CAPTCHA. Login with browser, solve CAPTCHA, then export cookies and pass cookie file to yt-dlp with --cookies.",
                "robot",
                Fix::Retry,
            ),
            (
                "[generic] Unable to download webpage: HTTP Error 429: Too Many Requests (caused by <HTTPError 429: Too Many Requests>)",
                "too many requests",
                Fix::Retry,
            ),
            (
                "Unsupported URL: https://a.cz/private/login?drm=1",
                "found no video",
                Fix::OpenBrowser,
            ),
            (
                "[twitter] 1: No video could be found in this tweet",
                "no video in this post",
                Fix::OpenBrowser,
            ),
            (
                "[generic] Unable to download webpage: HTTP Error 404: Not Found (caused by <HTTPError 404: Not Found>)",
                "isn't on the server",
                Fix::ChangeAddress,
            ),
            (
                "[generic] Unable to download webpage: HTTP Error 503: Service Unavailable (caused by <HTTPError 503>)",
                "has a problem right now",
                Fix::Retry,
            ),
            (
                "[generic] Unable to download webpage: [Errno 7] No address associated with hostname (caused by TransportError('x'))",
                "can't be found",
                Fix::NetworkSettings,
            ),
            (
                "[generic] Unable to download webpage: Read timed out. (read timeout=20.0)",
                "isn't answering",
                Fix::Retry,
            ),
            (
                "unable to download video data: HTTP Error 403: Forbidden",
                "new link",
                Fix::Retry,
            ),
            (
                "[tiktok] 1: Unable to extract webpage video data; please report this issue on  https://github.com/yt-dlp/yt-dlp/issues?q= , filling out the appropriate issue template. Confirm you are on the latest version using  yt-dlp -U",
                "couldn't read the video",
                Fix::OpenBrowser,
            ),
            (
                "[paid-login] private: Unable to extract title",
                "couldn't read the video",
                Fix::OpenBrowser,
            ),
            (
                "'NoneType' object has no attribute 'get'",
                "couldn't read the video",
                Fix::OpenBrowser,
            ),
            (
                "Postprocessing: Conversion failed!",
                "couldn't be joined",
                Fix::Retry,
            ),
        ] {
            let raw = failed(said);
            let (text, got) = error(&raw);
            assert!(text.key.contains(words), "{said}\n{}", text.key);
            assert_eq!(got, fix, "{said}");
            let details = details(&raw);
            for no in [
                "Tip:",
                "Settings",
                "--",
                "please report",
                "caused by",
                "exit code",
            ] {
                assert!(!details.contains(no), "{details}");
            }
            assert!(details.len() > 5, "{said}: {details}");
        }
    }

    /// A download that isn't a video keeps the sentence of its server.
    #[test]
    fn only_yt_dlp_is_read_this_way() {
        for raw in [
            "Network problem: login premium drm unavailable.",
            "create /data/private video/members-only: Permission denied (os error 13)",
        ] {
            assert_eq!(super::reason(&raw.to_ascii_lowercase()), None, "{raw}");
        }
    }

    #[test]
    fn details_hide_what_a_site_smuggled_in() {
        let raw = failed(&format!(
            "[x] 1: Bad \u{202e}token=abc123\u{202c} https://user:pw@a.cz/p?key=1 {}",
            "a".repeat(5000)
        ));
        let d = details(&raw);
        assert!(
            !d.contains("abc123") && !d.contains("pw@") && !d.contains("key=1"),
            "{d}"
        );
        assert!(!d.contains('\u{202e}'));
        assert!(d.chars().count() <= 601);
    }
}
