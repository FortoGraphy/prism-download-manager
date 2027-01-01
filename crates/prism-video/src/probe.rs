//! yt-dlp invocation helpers: argument building, browser-context passing
//! (Netscape cookies.txt, Referer, User-Agent), probing and running jobs.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio::io::AsyncBufReadExt;
use tokio::sync::mpsc::{self, UnboundedSender};
use tokio_util::sync::CancellationToken;

use crate::clips::split_clip;
use crate::error::{Result, VideoError};
use crate::extras::Extra;
use crate::model::{RequestContext, VideoOptions};
use crate::process::{self, Spawned};
use crate::progress::{LineEvent, PartProgress, Stage, YtProgress, parse_line};
use crate::tools::Tool;

/// Tool locations passed to yt-dlp.
#[derive(Clone, Debug, Default)]
pub struct ToolPaths {
    pub ytdlp: Option<PathBuf>,
    pub ffmpeg: Option<PathBuf>,
    pub ffprobe: Option<PathBuf>,
    pub deno: Option<PathBuf>,
}

/// Arguments shared by every yt-dlp call for `url`: ignore user config, tool locations, proxy,
/// browser cookies.
pub fn global_args(tools: &ToolPaths, opts: &VideoOptions, url: &str) -> Vec<String> {
    let mut a = vec!["--ignore-config".to_string()];
    if let Some(ff) = &tools.ffmpeg {
        // Pass the directory when ffprobe sits next to ffmpeg so yt-dlp finds both.
        let dir = ff.parent();
        let loc = match (&tools.ffprobe, dir) {
            (Some(fp), Some(d)) if fp.parent() == Some(d) => d.to_path_buf(),
            _ => ff.clone(),
        };
        a.push("--ffmpeg-location".into());
        a.push(loc.to_string_lossy().into_owned());
    }
    // Phones carry QuickJS in Deno's place; inside an iPhone app it needs no path.
    if let Some(js) = tools
        .deno
        .as_ref()
        .filter(|p| !prism_engine::toolhost::is_in_app(p))
    {
        let quick = crate::tools::is_quickjs(js);
        a.push("--js-runtimes".into());
        a.push(format!(
            "{}:{}",
            if quick { "quickjs" } else { "deno" },
            js.to_string_lossy()
        ));
    }
    if let Some(p) = &opts.proxy {
        let host = url::Url::parse(url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_string));
        a.push("--proxy".into());
        // An empty proxy is yt-dlp's "connect directly" (#262).
        if host.is_some_and(|h| crate::skips_proxy(&h, &opts.proxy_bypass, &opts.proxy_only)) {
            a.push(String::new());
        } else {
            a.push(p.clone());
        }
    }
    if let Some(b) = &opts.cookies_from_browser {
        a.push("--cookies-from-browser".into());
        a.push(b.clone());
    }
    a
}

pub(crate) fn is_youtube(url: &str) -> bool {
    url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
        .is_some_and(|h| {
            h == "youtu.be" || h.ends_with("youtube.com") || h.ends_with("youtube-nocookie.com")
        })
}

/// Request-context arguments. Cookies go through a Netscape file (see [`netscape_cookies`]).
/// The browser User-Agent is not forced on YouTube, where yt-dlp picks per-client UAs
/// that the returned stream URLs are bound to.
pub fn context_args(
    url: &str,
    ctx: &RequestContext,
    opts: &VideoOptions,
    cookie_file: Option<&Path>,
) -> Vec<String> {
    let mut a = Vec::new();
    if let Some(f) = cookie_file {
        a.push("--cookies".into());
        a.push(f.to_string_lossy().into_owned());
    }
    if let Some(r) = &ctx.referer {
        a.push("--add-headers".into());
        a.push(format!("Referer:{}", split_clip(r).0));
    }
    if !is_youtube(url)
        && let Some(ua) = ctx.user_agent.as_ref().or(opts.user_agent.as_ref())
    {
        a.push("--add-headers".into());
        a.push(format!("User-Agent:{ua}"));
    }
    for (k, v) in &ctx.headers {
        if k.eq_ignore_ascii_case("cookie") {
            continue;
        }
        a.push("--add-headers".into());
        a.push(format!("{k}:{v}"));
    }
    a
}

/// `url` as yt-dlp's extractors know it. bilibili's English pages (`bilibili.com/en/video/…`)
/// show the same video as `/video/…`, but yt-dlp only reads the latter and falls back to its
/// generic reader, which finds no formats.
pub fn extractor_url(url: &str) -> String {
    if let Ok(mut u) = url::Url::parse(url)
        && let Some(host) = u.host_str()
        && (host == "bilibili.com" || host.ends_with(".bilibili.com"))
        && let Some(rest) = u.path().strip_prefix("/en/")
    {
        let path = format!("/{rest}");
        u.set_path(&path);
        return u.into();
    }
    url.into()
}

/// Probe-specific arguments (`-J`, flat playlists).
pub fn probe_args(url: &str, ctx: &RequestContext) -> Vec<String> {
    let (url, clip) = split_clip(url);
    let mut a = clip_args(clip);
    a.extend([
        "-J".into(),
        "--no-warnings".into(),
        "--flat-playlist".into(),
        if ctx.want_playlist {
            "--yes-playlist".into()
        } else {
            "--no-playlist".into()
        },
        "--".into(),
        url.into(),
    ]);
    a
}

/// Only this video of a post (see [`crate::clips`]).
pub(crate) fn clip_args(clip: Option<u32>) -> Vec<String> {
    clip.map_or_else(Vec::new, |n| vec!["--playlist-items".into(), n.to_string()])
}

/// Build a Netscape cookies.txt for the page's site from a `Cookie` header value.
pub fn netscape_cookies(url: &str, cookie_header: &str, expires_unix: i64) -> Option<String> {
    let u = url::Url::parse(url).ok()?;
    let host = u.host_str()?.to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    let domain = if host.parse::<std::net::IpAddr>().is_ok() {
        host.to_string()
    } else {
        format!(".{host}")
    };
    let include_sub = if domain.starts_with('.') {
        "TRUE"
    } else {
        "FALSE"
    };
    // Cookies read on an https page stay on https: yt-dlp would otherwise send them to a plain
    // http address of the site, in the open (GHSA-p4jr-mgjh-7vfr).
    let secure = if u.scheme() == "https" {
        "TRUE"
    } else {
        "FALSE"
    };
    let mut out = String::from("# Netscape HTTP Cookie File\n# Generated by Prism\n\n");
    let mut n = 0;
    for pair in cookie_header.split(';') {
        let pair = pair.trim();
        let Some((name, value)) = pair.split_once('=') else {
            continue;
        };
        let name = name.trim();
        // A line break would start another line of the file: a cookie of Prism's making.
        if name.is_empty()
            || name.contains(['\t', '\r', '\n'])
            || value.contains(['\t', '\r', '\n'])
        {
            continue;
        }
        out.push_str(&format!(
            "{domain}\t{include_sub}\t/\t{secure}\t{expires_unix}\t{name}\t{}\n",
            value.trim()
        ));
        n += 1;
    }
    (n > 0).then_some(out)
}

/// The page's cookies (`ctx.cookies`) for a request to `target`, if they may go there. They are
/// the cookies of the page they were read on: `ctx.referer`, else `asked` (the address Prism was
/// asked about). Like a browser's, they stay on that page's site and on https; yt-dlp sent on
/// to another site (an embedded player, a playlist's videos elsewhere) doesn't take them along,
/// where they'd be written out as that site's cookies (GHSA-p4jr-mgjh-7vfr).
pub(crate) fn page_cookies_for(ctx: &RequestContext, asked: &str, target: &str) -> Option<String> {
    let owner = ctx.referer.as_deref().unwrap_or(asked);
    ctx.cookies
        .clone()
        .filter(|_| crate::site::cookies_may_go(owner, target))
}

/// Temp file deleted on drop.
pub(crate) struct TempFile(pub PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

const COOKIE_PREFIX: &str = "prism-cookies-";

/// LinkedIn posts: yt-dlp reads the `<video data-sources>` of the public post page, which
/// LinkedIn renders for visitors without a session; a signed-in session gets the web app's page
/// without it. (LinkedIn Learning needs the session, so only posts.)
pub(crate) fn public_page_only(url: &str) -> bool {
    url::Url::parse(url).ok().is_some_and(|u| {
        u.host_str()
            .is_some_and(|h| h == "linkedin.com" || h.ends_with(".linkedin.com"))
            && (u.path().starts_with("/posts/") || u.path().starts_with("/feed/update/"))
    })
}

pub(crate) fn write_cookie_file(url: &str, ctx: &RequestContext) -> Result<Option<TempFile>> {
    let Some(cookies) = ctx.cookies.as_deref() else {
        return Ok(None);
    };
    if public_page_only(url) {
        return Ok(None);
    }
    let expires = chrono::Utc::now().timestamp() + 86_400;
    let Some(text) = netscape_cookies(url, cookies, expires) else {
        return Ok(None);
    };
    // The file holds the user's session cookies for the site. On Linux the temp dir is shared by
    // every account: create it new (nothing planted at that path is followed), owner-only (0600)
    // and under a random name, so no other account can read it or guess it.
    write_private(".txt", &text).map(Some)
}

/// A new file for yt-dlp with something of the user's in it (see [`write_cookie_file`]).
fn write_private(suffix: &str, text: &str) -> Result<TempFile> {
    let mut file = tempfile::Builder::new()
        .prefix(COOKIE_PREFIX)
        .suffix(suffix)
        .tempfile_in(temp_dir())?;
    file.write_all(text.as_bytes())?;
    let (_, path) = file.keep().map_err(|e| e.error)?;
    Ok(TempFile(path))
}

/// yt-dlp's own answer for a page, for `--load-info-json`. It holds links and cookies that are
/// good for the user's account.
pub(crate) fn write_page_file(json: &str) -> Result<TempFile> {
    write_private(".json", json)
}

static TEMP: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// The folder for files that are needed for a moment: the system's, or the one set for a phone.
pub(crate) fn temp_dir() -> PathBuf {
    own_temp_dir().unwrap_or_else(std::env::temp_dir)
}

/// The folder set for a phone. The tools get it too, so [`sweep_stale_files`] finds what they
/// leave behind.
pub(crate) fn own_temp_dir() -> Option<PathBuf> {
    let own = TEMP.get().filter(|d| std::fs::create_dir_all(d).is_ok());
    own.cloned()
}

/// Phones: a folder of the app's own. Android has no temporary folder that apps can write to.
/// It is made when it's needed, so a disk that is full now doesn't matter later.
pub(crate) fn use_temp_dir(dir: PathBuf) {
    let _ = TEMP.set(dir);
}

/// Removes cookie files a crash left behind (they are deleted on drop otherwise). Only files of
/// this user can be removed, and only ones older than an hour, so a running job keeps its own.
/// On a phone also what a stopped tool left (yt-dlp writes YouTube's scripts, 4 MB each, there).
pub(crate) fn sweep_stale_files() {
    let own = own_temp_dir();
    let Ok(dir) = std::fs::read_dir(own.clone().unwrap_or_else(std::env::temp_dir)) else {
        return;
    };
    let hour_ago = std::time::SystemTime::now() - Duration::from_secs(3600);
    for e in dir.flatten() {
        let name = e.file_name();
        let name = name.to_string_lossy();
        let ours =
            name.starts_with(COOKIE_PREFIX) && (name.ends_with(".txt") || name.ends_with(".json"));
        // Everything in a phone app's own folder is Prism's.
        if !ours && own.is_none() {
            continue;
        }
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| t < hour_ago);
        if !old {
            continue;
        }
        let _ = if own.is_some() && e.file_type().is_ok_and(|t| t.is_dir()) {
            std::fs::remove_dir_all(e.path())
        } else {
            std::fs::remove_file(e.path())
        };
    }
}

/// The first question about a YouTube video on a phone: the one client that needs none of
/// YouTube's scripts, which take a phone longest. The answer is the same (5 s instead of 38 on a
/// busy computer); for some videos there is none.
const QUICK_YOUTUBE: &str = "player_client=visionos";
pub(crate) const QUICK_LIMIT: Duration = Duration::from_secs(45);

/// Whether `url` is one YouTube video. A list doesn't need the quick question: its videos aren't
/// opened, and reading a long one takes more time than that question has.
pub(crate) fn is_youtube_video(url: &str, want_playlist: bool) -> bool {
    let Some(u) = url::Url::parse(url).ok().filter(|_| is_youtube(url)) else {
        return false;
    };
    let has = |name: &str| u.query_pairs().any(|(k, v)| k == name && !v.is_empty());
    if want_playlist && has("list") {
        return false;
    }
    let mut path = u.path_segments().into_iter().flatten();
    let (first, second) = (path.next().unwrap_or_default(), path.next());
    if u.host_str() == Some("youtu.be") {
        return !first.is_empty();
    }
    match first {
        "watch" => has("v"),
        "shorts" | "live" | "embed" | "v" | "e" => second.is_some_and(|id| !id.is_empty()),
        _ => false,
    }
}

/// `args` with the quick question. What else they say to yt-dlp's YouTube part stays with it: of
/// two `--extractor-args youtube:…` only the last one counts. `None`: they name a client
/// themselves.
pub(crate) fn quick_args(args: &[String]) -> Option<Vec<String>> {
    const NAME: &str = "--extractor-args";
    let of_youtube = |value: &str| {
        let (key, rest) = value.split_once(':')?;
        key.eq_ignore_ascii_case("youtube")
            .then(|| rest.to_string())
    };
    let mut quick = args.to_vec();
    let end = args.iter().position(|a| a == "--").unwrap_or(args.len());
    for i in (0..end).rev() {
        let joined = args[i].strip_prefix(NAME).and_then(|a| a.strip_prefix('='));
        let value = joined.or_else(|| (i > 0 && args[i - 1] == NAME).then_some(args[i].as_str()));
        let Some(others) = value.and_then(of_youtube) else {
            continue;
        };
        let names_one = |a: &str| {
            let name = a.split('=').next().unwrap_or_default().trim();
            name.replace('-', "_").eq_ignore_ascii_case("player_client")
        };
        if others.split(';').any(names_one) {
            return None;
        }
        let all = format!("youtube:{QUICK_YOUTUBE};{others}");
        quick[i] = match joined {
            Some(_) => format!("{NAME}={all}"),
            None => all,
        };
        return Some(quick);
    }
    quick.splice(0..0, [NAME.to_string(), format!("youtube:{QUICK_YOUTUBE}")]);
    Some(quick)
}

/// Whether an answer has something to play (or is a list).
pub(crate) fn has_media(json: &str) -> bool {
    redirect_url(json).is_some()
        || match crate::model::parse_probe_json(json) {
            Ok(crate::model::Probe::Video(v)) => v.formats.iter().any(|f| f.usable),
            Ok(crate::model::Probe::Playlist(_)) => true,
            Err(_) => false,
        }
}

fn last_error(stderr: &str) -> String {
    let errs: Vec<&str> = stderr.lines().filter(|l| l.starts_with("ERROR:")).collect();
    if let Some(e) = errs.last() {
        return e.trim_start_matches("ERROR:").trim().to_string();
    }
    stderr
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("unknown error")
        .to_string()
}

pub(crate) async fn run_probe_json(ytdlp: &Path, args: Vec<String>) -> Result<String> {
    let out = process::run_capture(Tool::YtDlp, ytdlp, &args, Duration::from_secs(300)).await?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    if !out.status.success() || stdout.trim().is_empty() {
        return Err(VideoError::ToolFailed {
            tool: Tool::YtDlp,
            code: out.status.code(),
            message: last_error(&String::from_utf8_lossy(&out.stderr)),
        });
    }
    // With `-J` the JSON is a single line; ignore any stray lines before it.
    let json = stdout
        .lines()
        .rev()
        .find(|l| l.trim_start().starts_with('{'))
        .unwrap_or(&stdout);
    Ok(json.to_string())
}

/// Extract `(_type, url)` for url-redirect results.
pub(crate) fn redirect_url(json: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let t = v.get("_type")?.as_str()?;
    if t == "url" || t == "url_transparent" {
        return v.get("url")?.as_str().map(str::to_string);
    }
    None
}

/// Why a yt-dlp job stopped.
#[derive(Debug)]
pub(crate) struct Stopped {
    pub error: VideoError,
    /// When only steps with the cover or the subtitles failed: which. Empty for anything else.
    pub by: Vec<Extra>,
}

impl From<VideoError> for Stopped {
    fn from(error: VideoError) -> Self {
        Stopped {
            error,
            by: Vec::new(),
        }
    }
}

impl From<std::io::Error> for Stopped {
    fn from(e: std::io::Error) -> Self {
        VideoError::from(e).into()
    }
}

impl From<Stopped> for VideoError {
    fn from(s: Stopped) -> Self {
        s.error
    }
}

/// Which extras kept yt-dlp from finishing. `open`: the steps it began and didn't finish.
fn stopped_by(open: &[String], errors: &[String]) -> Vec<Extra> {
    let of_steps = |e: &String| e.starts_with("Preprocessing:") || e.starts_with("Postprocessing:");
    let no_space = |e: &String| e.to_ascii_lowercase().contains("no space left");
    if !errors.iter().all(of_steps) || errors.iter().any(no_space) {
        return Vec::new();
    }
    let by: Option<Vec<Extra>> = open.iter().map(|s| Extra::of_step(s)).collect();
    by.unwrap_or_default()
}

/// yt-dlp only says "ffmpeg exited with code 251"; the reason is in ffmpeg's own output before
/// it (#483). Its first complaint is the cause, later ones only follow from it. Lines with an
/// address are left out: it can hold a token.
fn ffmpeg_reason(output: &[String]) -> Option<&str> {
    output.iter().map(|l| l.trim()).find(|l| {
        let m = l.to_ascii_lowercase();
        (m.starts_with("error ") || (m.starts_with('[') && !m.starts_with("[download]")))
            && (m.contains("error") || m.contains("failed"))
            && !m.contains("://")
    })
}

/// Run a yt-dlp download job, streaming progress; returns the final file path. `part_length`:
/// the job cuts a part this many seconds long, whose progress comes from ffmpeg
/// (see [`PartProgress`]).
pub(crate) async fn run_job(
    ytdlp: &Path,
    args: Vec<String>,
    part_length: Option<f64>,
    progress: UnboundedSender<YtProgress>,
    cancel: CancellationToken,
) -> Result<PathBuf, Stopped> {
    let paths = run_job_files(ytdlp, args, part_length, &progress, cancel).await?;
    let path = paths.into_iter().next_back().ok_or_else(|| {
        VideoError::Other("yt-dlp finished but did not report the output file".into())
    })?;
    let _ = progress.send(YtProgress {
        stage: Stage::Finished,
        percent: Some(100.0),
        filename: Some(path.to_string_lossy().into_owned()),
        ..Default::default()
    });
    Ok(path)
}

/// [`run_job`] for a job that saves several files; returns all of them in yt-dlp's order.
pub(crate) async fn run_job_files(
    ytdlp: &Path,
    args: Vec<String>,
    part_length: Option<f64>,
    progress: &UnboundedSender<YtProgress>,
    cancel: CancellationToken,
) -> Result<Vec<PathBuf>, Stopped> {
    let mut cmd = process::command(ytdlp);
    cmd.args(&args);
    let mut sp = Spawned::spawn(&mut cmd)?;
    let stdout = sp.take_stdout();
    let stderr = sp.take_stderr();
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    for reader in [stdout, stderr] {
        let tx = tx.clone();
        tokio::spawn(async move {
            let mut r = tokio::io::BufReader::new(reader);
            let mut buf = Vec::new();
            loop {
                buf.clear();
                match r.read_until(b'\n', &mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let line = String::from_utf8_lossy(&buf)
                            .trim_end_matches(['\r', '\n'])
                            .to_string();
                        if tx.send(line).is_err() {
                            break;
                        }
                    }
                }
            }
        });
    }
    drop(tx);

    let _ = progress.send(YtProgress {
        stage: Stage::Starting,
        ..Default::default()
    });
    let mut part = part_length.map(PartProgress::new);
    let mut paths: Vec<PathBuf> = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    let mut open: Vec<String> = Vec::new();
    let mut tail: Vec<String> = Vec::new();
    loop {
        tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                sp.kill_tree().await;
                return Err(VideoError::Cancelled.into());
            }
            line = rx.recv() => {
                let Some(line) = line else { break };
                if let Some(part) = part.as_mut()
                    && PartProgress::is_progress_line(&line)
                {
                    if let Some(p) = part.feed(&line) {
                        let _ = progress.send(p);
                    }
                    continue;
                }
                match parse_line(&line) {
                    Some(LineEvent::Progress(p)) => {
                        if let (Some(step), Some(status)) = (&p.postprocessor, &p.status) {
                            match status.as_str() {
                                "started" if !open.contains(step) => open.push(step.clone()),
                                "finished" => open.retain(|s| s != step),
                                _ => {}
                            }
                        }
                        let _ = progress.send(p);
                    }
                    Some(LineEvent::FinalPath(p)) => paths.push(p.into()),
                    Some(LineEvent::Error(e)) => errors.push(e),
                    Some(LineEvent::Warning(w)) => tracing::debug!("yt-dlp warning: {w}"),
                    None => {
                        if !line.trim().is_empty() {
                            tail.push(line);
                            if tail.len() > 20 { tail.remove(0); }
                        }
                    }
                }
            }
        }
    }
    let status = tokio::select! {
            biased;
        _ = cancel.cancelled() => {
            sp.kill_tree().await;
            return Err(VideoError::Cancelled.into());
        }
        st = sp.wait() => st?,
    };
    if !status.success() {
        let by = stopped_by(&open, &errors);
        if !by.is_empty() && !paths.is_empty() {
            // It went on without it by itself, and finished the file.
            tracing::warn!("yt-dlp couldn't use {by:?}: {errors:?}");
            return Ok(paths);
        }
        let mut message = errors
            .last()
            .cloned()
            .or_else(|| tail.last().cloned())
            .unwrap_or_else(|| "unknown error".into());
        if message.contains("ffmpeg exited with code")
            && let Some(reason) = ffmpeg_reason(&tail)
        {
            message = format!("{message}: {reason}");
        }
        let error = VideoError::ToolFailed {
            tool: Tool::YtDlp,
            code: status.code(),
            message,
        };
        return Err(Stopped { error, by });
    }
    Ok(paths)
}

#[cfg(test)]
mod tests {
    #[test]
    fn bilibili_english_pages_become_the_video_page() {
        assert_eq!(
            extractor_url("https://www.bilibili.com/en/video/BV1k9WX6JEj7/?spm_id_from=x"),
            "https://www.bilibili.com/video/BV1k9WX6JEj7/?spm_id_from=x"
        );
        for same in [
            "https://www.bilibili.com/video/BV1k9WX6JEj7/",
            "https://www.bilibili.com/en",
            "https://example.com/en/video/1",
        ] {
            assert_eq!(extractor_url(same), same);
        }
    }

    use super::*;

    #[cfg(unix)]
    #[tokio::test]
    async fn a_failed_part_says_what_ffmpeg_said() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("yt-dlp");
        std::fs::write(
            &exe,
            "#!/bin/sh\n\
             echo '[tls] error:0A000086:SSL routines::certificate verify failed' >&2\n\
             echo 'Error opening input: Input/output error' >&2\n\
             echo 'ERROR: ffmpeg exited with code 251' >&2\n\
             exit 1\n",
        )
        .unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        let (tx, _rx) = mpsc::unbounded_channel();
        let err = run_job(&exe, vec![], Some(9.0), tx, CancellationToken::new())
            .await
            .unwrap_err()
            .error
            .to_string();
        assert!(
            err.contains("ffmpeg exited with code 251: [tls] error:0A000086"),
            "{err}"
        );
    }

    #[test]
    fn ffmpeg_reason_is_its_first_complaint_without_addresses() {
        let lines = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let out = lines(&[
            "[download] Destination: My failed error.mp4",
            "[https] error reading https://cdn.example.com/v.mp4?token=secret",
            "[tls] error:0A000086:SSL routines::certificate verify failed",
            "Error opening input: Input/output error",
        ]);
        assert_eq!(
            ffmpeg_reason(&out),
            Some("[tls] error:0A000086:SSL routines::certificate verify failed")
        );
        assert_eq!(ffmpeg_reason(&lines(&["  Duration: N/A", "size=0"])), None);
    }

    #[test]
    fn only_single_youtube_videos_are_asked_quickly() {
        for url in [
            "https://www.youtube.com/watch?v=aqz-KE-bpKQ",
            "https://www.youtube.com/watch?v=aqz-KE-bpKQ&t=5s",
            "https://music.youtube.com/watch?v=aqz-KE-bpKQ",
            "https://m.youtube.com/watch?app=desktop&v=aqz-KE-bpKQ",
            "https://youtu.be/aqz-KE-bpKQ?si=x",
            "https://www.youtube.com/shorts/aqz-KE-bpKQ",
            "https://www.youtube.com/live/aqz-KE-bpKQ?feature=share",
            "https://www.youtube-nocookie.com/embed/aqz-KE-bpKQ",
        ] {
            assert!(is_youtube_video(url, false), "{url}");
            assert!(is_youtube_video(url, true), "{url}");
        }
        for url in [
            "https://www.youtube.com/playlist?list=PL1",
            "https://www.youtube.com/watch?list=PL1",
            "https://www.youtube.com/watch?v=",
            "https://www.youtube.com/@channel/videos",
            "https://www.youtube.com/channel/UC1",
            "https://www.youtube.com/results?search_query=x",
            "https://www.youtube.com/shorts/",
            "https://www.youtube.com/",
            "https://youtu.be/",
            "https://vimeo.com/watch?v=aqz-KE-bpKQ",
            "https://example.com/?u=https://www.youtube.com/watch?v=aqz-KE-bpKQ",
            "not an address",
        ] {
            assert!(!is_youtube_video(url, false), "{url}");
        }
        // A video of a list: only when the list isn't wanted.
        for url in [
            "https://www.youtube.com/watch?v=aqz-KE-bpKQ&list=PL1",
            "https://youtu.be/aqz-KE-bpKQ?list=PL1",
        ] {
            assert!(is_youtube_video(url, false) && !is_youtube_video(url, true));
        }
    }

    #[test]
    fn other_arguments_for_youtube_stay() {
        let quick = |line: &str| {
            let args: Vec<String> = line.split(' ').map(String::from).collect();
            quick_args(&args).map(|a| a.join(" "))
        };
        let some = |line: &str| Some(line.to_string());
        // Nothing else: it goes first, so never behind the address.
        assert_eq!(
            quick("-J -- https://youtu.be/x"),
            some("--extractor-args youtube:player_client=visionos -J -- https://youtu.be/x")
        );
        // yt-dlp takes only the last `youtube:` that it gets: one with both.
        assert_eq!(
            quick("--extractor-args youtube:lang=cs;skip=dash -J -- u"),
            some("--extractor-args youtube:player_client=visionos;lang=cs;skip=dash -J -- u")
        );
        assert_eq!(
            quick("-J --extractor-args=YouTube:lang=cs -- u"),
            some("-J --extractor-args=youtube:player_client=visionos;lang=cs -- u")
        );
        assert_eq!(
            quick("--extractor-args youtube:lang=en --extractor-args youtube:lang=cs -- u"),
            some(
                "--extractor-args youtube:lang=en \
                 --extractor-args youtube:player_client=visionos;lang=cs -- u"
            )
        );
        // Those for others have nothing to do with it.
        let others = "--extractor-args youtubetab:skip=webpage --extractor-args vimeo:client=web";
        assert_eq!(
            quick(&format!("{others} -- u")),
            some(&format!(
                "--extractor-args youtube:player_client=visionos {others} -- u"
            ))
        );
        // Somebody chose a client already.
        for own in ["player_client=web", "lang=cs;player-client=default,mweb"] {
            assert_eq!(quick(&format!("--extractor-args youtube:{own} -- u")), None);
        }
        // An address is no argument, whatever it says.
        assert_eq!(
            quick("-J -- --extractor-args=youtube:player_client=web"),
            some(
                "--extractor-args youtube:player_client=visionos -J \
                 -- --extractor-args=youtube:player_client=web"
            )
        );
    }

    #[test]
    fn linkedin_posts_are_read_without_the_session() {
        let ctx = RequestContext {
            cookies: Some("li_at=AQEDAR; JSESSIONID=ajax:1".into()),
            ..Default::default()
        };
        for url in [
            "https://www.linkedin.com/feed/update/urn:li:activity:7151241570371948544/",
            "https://www.linkedin.com/posts/the-mathworks_2_what-is-mathworks-cloud-center-activity-7151241570371948544-4Gu7",
        ] {
            assert!(public_page_only(url), "{url}");
            assert!(write_cookie_file(url, &ctx).unwrap().is_none(), "{url}");
        }
        // Everything else keeps the page's cookies (LinkedIn Learning needs them).
        for url in [
            "https://www.linkedin.com/learning/some-course/intro",
            "https://www.youtube.com/watch?v=aqz-KE-bpKQ",
            "https://notlinkedin.com/posts/x",
        ] {
            assert!(!public_page_only(url), "{url}");
        }
        let f =
            write_cookie_file("https://www.linkedin.com/learning/some-course/intro", &ctx).unwrap();
        assert!(f.is_some_and(|f| std::fs::read_to_string(&f.0).unwrap().contains("li_at")));
    }

    #[test]
    fn page_cookies_follow_yt_dlp_only_on_the_pages_site() {
        let page = "https://www.example.com/watch/1";
        let ctx = RequestContext {
            cookies: Some("sid=1".into()),
            ..Default::default()
        };
        let cookies = |ctx: &RequestContext, target: &str| page_cookies_for(ctx, page, target);
        // The address asked about, or a redirect within its site: kept.
        assert_eq!(cookies(&ctx, page).as_deref(), Some("sid=1"));
        assert_eq!(
            cookies(&ctx, "https://video.example.com/v/1").as_deref(),
            Some("sid=1")
        );
        // A redirect to another site, or down to http: dropped.
        assert_eq!(cookies(&ctx, "https://player.other.net/v/1"), None);
        assert_eq!(cookies(&ctx, "http://www.example.com/watch/1"), None);
        // The referer, when given, is the page the cookies are from.
        let from_page = RequestContext {
            referer: Some("https://news.example.org/a".into()),
            ..ctx.clone()
        };
        assert_eq!(cookies(&from_page, page), None);
        assert_eq!(
            cookies(&from_page, "https://cdn.example.org/v").as_deref(),
            Some("sid=1")
        );
        assert_eq!(cookies(&RequestContext::default(), page), None);
    }

    #[test]
    fn the_cookie_file_is_private_and_its_name_unguessable() {
        let ctx = RequestContext {
            cookies: Some("SID=secret".into()),
            ..Default::default()
        };
        let url = "https://www.youtube.com/watch?v=aqz-KE-bpKQ";
        let a = write_cookie_file(url, &ctx).unwrap().unwrap();
        let b = write_cookie_file(url, &ctx).unwrap().unwrap();
        assert_ne!(a.0, b.0);
        // It holds the user's session cookies: no other local account may read it...
        #[cfg(unix)]
        for f in [&a, &b] {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&f.0).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0, "mode {mode:o}");
        }
        // ...nor predict the next name and plant a file or a link there first.
        let pid = std::process::id().to_string();
        for f in [&a, &b] {
            let name = f.0.file_name().unwrap().to_string_lossy().into_owned();
            assert!(
                name.starts_with(COOKIE_PREFIX) && name.ends_with(".txt") && !name.contains(&pid),
                "{name}"
            );
            assert!(
                std::fs::read_to_string(&f.0)
                    .unwrap()
                    .contains("SID	secret")
            );
        }
        // ...and it is gone when the job is done.
        let path = a.0.clone();
        drop(a);
        assert!(!path.exists());
    }
}
