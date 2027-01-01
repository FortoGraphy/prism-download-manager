//! # prism-video
//!
//! Video backend for Prism: a clean abstraction over **yt-dlp + ffmpeg (+ deno)**.
//!
//! * [`VideoService::ensure_tools`] / [`VideoService::update_ytdlp`] — managed, SHA-256
//!   verified tool installs (see [`tools`]).
//! * [`VideoService::probe`] — `yt-dlp -J` → [`Probe`] (single video with computed quality
//!   [`Choice`]s, or a flat playlist).
//! * [`VideoService::plan`] — [`Plan::Accelerated`] (the core downloads plain HTTP streams
//!   with its segmented engine, then calls [`VideoService::postprocess`]) or
//!   [`Plan::YtDlp`] (yt-dlp does everything, [`VideoService::run_ytdlp`]).
//!
//! On a phone ([`VideoOptions::phone`]) the tools come with the app and are never installed or
//! updated, a page that was read a moment ago isn't read again, and [`phone`] does what the app's
//! ffmpeg can't.

pub mod choices;
pub mod clips;
pub mod error;
mod extras;
pub mod ffmpeg;
pub mod index;
pub mod media;
pub mod model;
pub mod phone;
pub mod plan;
pub mod post;
pub mod probe;
mod process;
pub mod progress;
mod reuse;
pub mod section;
mod site;
pub mod sponsorblock;
pub mod template;
pub mod tools;

use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::SystemTime;

pub use error::{Result, VideoError};
pub use ffmpeg::{
    AudioConversion, Cut, FfmpegInputs, Metadata, PostInput, PostProcess, SponsorBlockRequest,
};
pub use model::*;
pub use plan::{AcceleratedPlan, Plan, StreamRole, StreamSpec, YtDlpJob};
pub use process::set_recode_threads;
pub use progress::{PartProgress, Stage, YtProgress};
pub use section::Section;
pub use tokio_util::sync::CancellationToken;
pub use tools::{Tool, ToolInfo, ToolPhase, ToolProgress, ToolSource, ToolStatus, UpdateOutcome};

use probe::ToolPaths;
use tokio::sync::mpsc::UnboundedSender;

/// The options for a retry after yt-dlp couldn't read the "Cookies from browser" cookies: a
/// locked or unreadable browser must not break videos that need no login.
fn without_browser_cookies(opts: &VideoOptions, err: &VideoError) -> VideoOptions {
    tracing::warn!("{err}; trying again without --cookies-from-browser");
    VideoOptions {
        cookies_from_browser: None,
        ..opts.clone()
    }
}

/// The context for a retry after YouTube rejected the page's cookies: public videos need none,
/// and a signed-in browser's session often doesn't match what yt-dlp sends with it.
fn without_page_cookies(
    url: &str,
    ctx: &RequestContext,
    err: &VideoError,
) -> Option<RequestContext> {
    if ctx.cookies.is_none() || !probe::is_youtube(url) || !err.is_rejected_youtube_session() {
        return None;
    }
    tracing::warn!("{err}; trying again without the page's cookies");
    Some(RequestContext {
        cookies: None,
        ..ctx.clone()
    })
}

/// Whether this is a question that yt-dlp can answer without YouTube's scripts, which take a
/// phone longest (see [`probe::quick_args`]).
fn can_be_quick(url: &str, ctx: &RequestContext, opts: &VideoOptions) -> bool {
    // Nobody can be signed in that way.
    let signed_in = ctx.cookies.is_some() || opts.cookies_from_browser.is_some();
    opts.phone && !signed_in && probe::is_youtube_video(url, ctx.want_playlist)
}

/// The answer to it. `None`: yt-dlp has to be asked the usual way.
async fn quick_answer(ytdlp: &Path, args: &[String]) -> Result<Option<String>> {
    let Some(args) = probe::quick_args(args) else {
        return Ok(None);
    };
    let ask = probe::run_probe_json(ytdlp, args);
    let why = match tokio::time::timeout(probe::QUICK_LIMIT, ask).await {
        Ok(Ok(json)) if probe::has_media(&json) => return Ok(Some(json)),
        Ok(Err(e)) if e.is_offline() => return Err(e),
        Ok(Ok(_)) => "nothing to play".to_string(),
        Ok(Err(e)) => e.to_string(),
        Err(_) => "it took too long".to_string(),
    };
    tracing::info!("no quick answer from YouTube ({why}); asking the usual way");
    Ok(None)
}

struct Inner {
    tools_dir: PathBuf,
    opts: RwLock<VideoOptions>,
    versions: tools::VersionCache,
    /// Pages read a moment ago (phones).
    pages: reuse::Pages,
    /// Serializes installs/updates.
    install_lock: tokio::sync::Mutex<()>,
}

/// Entry point used by the app core. Cheap to clone.
#[derive(Clone)]
pub struct VideoService {
    inner: Arc<Inner>,
}

impl VideoService {
    pub fn new(tools_dir: PathBuf, opts: VideoOptions) -> Self {
        tools::cleanup_tools_dir(&tools_dir);
        if opts.phone {
            probe::use_temp_dir(tools_dir.join("tmp"));
        }
        probe::sweep_stale_files();
        VideoService {
            inner: Arc::new(Inner {
                versions: if opts.phone {
                    tools::VersionCache::saved_in(&tools_dir)
                } else {
                    tools::VersionCache::default()
                },
                pages: reuse::Pages::default(),
                tools_dir,
                opts: RwLock::new(opts),
                install_lock: tokio::sync::Mutex::new(()),
            }),
        }
    }

    pub fn set_options(&self, opts: VideoOptions) {
        if let Ok(mut o) = self.inner.opts.write() {
            // Links often only work from the address, and for the account, that asked for them.
            let who = |o: &VideoOptions| {
                (
                    o.proxy.clone(),
                    o.proxy_bypass.clone(),
                    o.user_agent.clone(),
                    o.cookies_from_browser.clone(),
                )
            };
            if who(&o) != who(&opts) {
                self.forget_page(None);
            }
            *o = opts;
        }
    }

    /// The page at `url`, or every page, is read again the next time. For the moments when the
    /// links in the answers a phone keeps don't work any more: a site refused one of them (then
    /// the page is also asked for the thorough way, see [`probe::quick_args`]), or the phone is
    /// in another network (`None`).
    pub fn forget_page(&self, url: Option<&str>) {
        let url = url.map(probe::extractor_url);
        self.inner.pages.forget(url.as_deref());
    }

    pub fn options(&self) -> VideoOptions {
        self.inner
            .opts
            .read()
            .map(|o| o.clone())
            .unwrap_or_default()
    }

    pub fn tools_dir(&self) -> &Path {
        &self.inner.tools_dir
    }

    fn tool_paths(&self) -> ToolPaths {
        let o = self.options();
        let r = |t| tools::resolve(t, &self.inner.tools_dir, &o).0;
        let ytdlp = r(Tool::YtDlp);
        // A yt-dlp older than `--js-runtimes` (#43) gets no JavaScript runtime: it would stop on
        // the option, and it can still download from other sites.
        let old = ytdlp.as_deref().is_some_and(|y| {
            !tools::version_knows_js_runtimes(self.inner.versions.known(y).as_deref())
        });
        ToolPaths {
            ytdlp,
            ffmpeg: r(Tool::Ffmpeg),
            ffprobe: r(Tool::Ffprobe),
            deno: r(Tool::Deno).filter(|_| !old),
        }
    }

    /// Whether this yt-dlp knows `--js-runtimes`, by its version (#43).
    async fn ytdlp_knows_js_runtimes(&self, ytdlp: &Path) -> bool {
        let v = self.inner.versions.version(Tool::YtDlp, ytdlp).await;
        tools::version_knows_js_runtimes(v.as_deref())
    }

    /// A yt-dlp from the system that Prism installs its own copy in place of: one too old for
    /// YouTube (#43), or one that doesn't run at all (#193: Arch's package, broken by a Python
    /// update, crashed with "<no Python frame>"; Settings showed it as "unknown version", and
    /// "Install / repair tools" left it in use). Prism's own copy is found first once it's there.
    async fn system_ytdlp_unusable(&self, ytdlp: &Path) -> bool {
        self.inner
            .versions
            .version(Tool::YtDlp, ytdlp)
            .await
            .is_none()
            || !self.ytdlp_knows_js_runtimes(ytdlp).await
    }

    /// Finds out the version of a yt-dlp that isn't Prism's own (Prism's is always current), so
    /// that an old one gets no `--js-runtimes` (see [`Self::tool_paths`]). Asked once per file.
    async fn learn_ytdlp_version(&self) {
        let o = self.options();
        // The one in a phone app is as new as the app, and asking takes seconds.
        if o.phone {
            return;
        }
        let (path, source, _) = tools::resolve(Tool::YtDlp, &self.inner.tools_dir, &o);
        if let Some(p) = path.filter(|_| source != ToolSource::Managed) {
            self.inner.versions.version(Tool::YtDlp, &p).await;
        }
    }

    /// Whether [`Self::ensure_tools`] has something to install: yt-dlp, deno or ffmpeg missing, a
    /// yt-dlp from the system too old for YouTube (#43: a distribution's package without
    /// `--js-runtimes`) or one that doesn't run (#193), or an ffmpeg from the system that doesn't run (#45: yt-dlp then stopped
    /// at the end of a video with "ffmpeg not found").
    pub async fn needs_tools(&self) -> bool {
        let o = self.options();
        if o.phone {
            return false;
        }
        let d = &self.inner.tools_dir;
        match tools::resolve(Tool::YtDlp, d, &o) {
            (None, ..) => return true,
            (Some(p), ToolSource::System, _) if self.system_ytdlp_unusable(&p).await => {
                return true;
            }
            _ => {}
        }
        tools::resolve(Tool::Deno, d, &o).0.is_none() || self.ffmpeg_unusable().await
    }

    /// ffmpeg or ffprobe is missing, or the system's ffmpeg doesn't run (a custom path stays the
    /// user's choice).
    async fn ffmpeg_unusable(&self) -> bool {
        let o = self.options();
        let d = &self.inner.tools_dir;
        let (ff, source, _) = tools::resolve(Tool::Ffmpeg, d, &o);
        if tools::resolve(Tool::Ffprobe, d, &o).0.is_none() {
            return true;
        }
        match ff {
            None => true,
            Some(p) if source == ToolSource::System => self
                .inner
                .versions
                .version(Tool::Ffmpeg, &p)
                .await
                .is_none(),
            Some(_) => false,
        }
    }

    fn require(&self, tool: Tool) -> Result<PathBuf> {
        tools::resolve(tool, &self.inner.tools_dir, &self.options())
            .0
            .ok_or(VideoError::ToolMissing(tool))
    }

    /// For installing tools, so never on a phone.
    fn http(&self) -> Result<tools::Http> {
        let o = self.options();
        tools::may_install(o.phone)?;
        tools::Http::new(&o)
    }

    /// A phone app's tools, which came with it: nothing to do but to say which one is missing.
    fn come_with_the_app(&self) -> Result<()> {
        for tool in [Tool::YtDlp, Tool::Ffmpeg, Tool::Ffprobe] {
            self.require(tool)?;
        }
        Ok(())
    }

    // ------------------------------------------------------------------ tools

    /// Path, version and source of every tool (versions are cached per file).
    pub async fn tool_status(&self) -> ToolStatus {
        let o = self.options();
        let d = &self.inner.tools_dir;
        let c = &self.inner.versions;
        let (yt_dlp, ffmpeg, ffprobe, deno) = tokio::join!(
            tools::tool_info(Tool::YtDlp, d, &o, c),
            tools::tool_info(Tool::Ffmpeg, d, &o, c),
            tools::tool_info(Tool::Ffprobe, d, &o, c),
            tools::tool_info(Tool::Deno, d, &o, c),
        );
        ToolStatus {
            yt_dlp,
            ffmpeg,
            ffprobe,
            deno,
        }
    }

    /// yt-dlp or Deno is missing (or the system's yt-dlp is too old): what reading a page's
    /// formats needs. ffmpeg only comes in when a download is put together (#172).
    pub async fn needs_probe_tools(&self) -> bool {
        let o = self.options();
        if o.phone {
            return false;
        }
        let d = &self.inner.tools_dir;
        match tools::resolve(Tool::YtDlp, d, &o) {
            (None, ..) => return true,
            (Some(p), ToolSource::System, _) if self.system_ytdlp_unusable(&p).await => {
                return true;
            }
            _ => {}
        }
        tools::resolve(Tool::Deno, d, &o).0.is_none()
    }

    /// Download every missing tool (SHA-256 verified). A system ffmpeg is used
    /// when present (unless `prefer_system_ffmpeg` is false).
    pub async fn ensure_tools(
        &self,
        progress: impl Fn(ToolProgress) + Send + Sync,
    ) -> Result<ToolStatus> {
        let _guard = self.inner.install_lock.lock().await;
        let o = self.options();
        if o.phone {
            self.come_with_the_app()?;
            return Ok(self.tool_status().await);
        }
        let d = self.inner.tools_dir.clone();
        let http = self.http()?;
        let mut errors = Vec::new();

        // Prism's own yt-dlp when there is none, or when the system's is too old for YouTube or
        // doesn't run (#193). It then takes the system's place.
        let need_ytdlp = match tools::resolve(Tool::YtDlp, &d, &o) {
            (None, ..) => true,
            (Some(p), ToolSource::System, _) => self.system_ytdlp_unusable(&p).await,
            _ => false,
        };
        if need_ytdlp && let Err(e) = tools::install_ytdlp(&http, &d, o.channel, &progress).await {
            errors.push(format!("yt-dlp: {e}"));
        }
        if tools::resolve(Tool::Deno, &d, &o).0.is_none()
            && let Err(e) = tools::install_deno(&http, &d, &progress).await
        {
            errors.push(format!("deno: {e}"));
        }
        let (ff, ff_src, _) = tools::resolve(Tool::Ffmpeg, &d, &o);
        let fp = tools::resolve(Tool::Ffprobe, &d, &o).0;
        let need_ffmpeg = ff.is_none()
            || fp.is_none()
            || (!o.prefer_system_ffmpeg && ff_src == ToolSource::System)
            || (ff_src == ToolSource::System && self.ffmpeg_unusable().await);
        if need_ffmpeg && let Err(e) = tools::install_ffmpeg(&http, &d, &progress).await {
            errors.push(format!("ffmpeg: {e}"));
        }
        drop(_guard);
        let status = self.tool_status().await;
        if errors.is_empty() {
            Ok(status)
        } else {
            Err(VideoError::Other(errors.join("; ")))
        }
    }

    /// Force a managed (re)install of one tool, regardless of PATH copies.
    /// `Ffprobe` installs ffmpeg + ffprobe together.
    pub async fn install_tool(
        &self,
        tool: Tool,
        progress: impl Fn(ToolProgress) + Send + Sync,
    ) -> Result<ToolInfo> {
        let _guard = self.inner.install_lock.lock().await;
        let o = self.options();
        let d = self.inner.tools_dir.clone();
        let http = self.http()?;
        match tool {
            Tool::YtDlp => {
                tools::install_ytdlp(&http, &d, o.channel, &progress).await?;
            }
            Tool::Deno => {
                tools::install_deno(&http, &d, &progress).await?;
            }
            Tool::Ffmpeg | Tool::Ffprobe => tools::install_ffmpeg(&http, &d, &progress).await?,
        }
        Ok(tools::tool_info(tool, &d, &o, &self.inner.versions).await)
    }

    /// Check the configured channel's latest release and replace the managed
    /// yt-dlp if its SHA-256 differs from the published one. Installs it when missing.
    pub async fn update_ytdlp(&self) -> Result<UpdateOutcome> {
        self.update(false).await
    }

    /// The same, and when Prism uses a yt-dlp installed on the computer that isn't the newest,
    /// it gets one of its own (that one stays as it is): the user asked for an update, or a
    /// video failed with the old one.
    pub async fn update_or_get_ytdlp(&self) -> Result<UpdateOutcome> {
        self.update(true).await
    }

    async fn update(&self, instead_of_system: bool) -> Result<UpdateOutcome> {
        let _guard = self.inner.install_lock.lock().await;
        let o = self.options();
        let d = self.inner.tools_dir.clone();
        let (path, source, _) = tools::resolve(Tool::YtDlp, &d, &o);
        match source {
            // A phone app's yt-dlp is updated with the app.
            _ if o.phone => return Ok(UpdateOutcome::NotManaged { source, path }),
            ToolSource::System if instead_of_system => {}
            ToolSource::System | ToolSource::Custom => {
                return Ok(UpdateOutcome::NotManaged { source, path });
            }
            ToolSource::Managed | ToolSource::Missing => {}
        }
        let http = self.http()?;
        let from = match &path {
            Some(p) => self.inner.versions.version(Tool::YtDlp, p).await,
            None => None,
        };
        let rel = tools::ytdlp_latest(&http, o.channel).await?;
        let expected = rel.preferred_sha256().unwrap_or_default().to_string();
        if source == ToolSource::System {
            if from.as_ref() == Some(&rel.tag) {
                return Ok(UpdateOutcome::UpToDate { version: from });
            }
        } else if let Some(p) = &path {
            // A single-file install differs from the unpacked build's archive, so it moves to
            // the unpacked build here (faster start). The archive's hash says nothing about files
            // removed since (an antivirus taking one of its libraries): one that doesn't start is
            // reinstalled.
            let runs = process::run_capture(
                Tool::YtDlp,
                p,
                ["--version"],
                std::time::Duration::from_secs(60),
            )
            .await
            .is_ok_and(|out| out.status.success());
            let dir = d.clone();
            let local = tokio::task::spawn_blocking(move || tools::installed_ytdlp_sha256(&dir))
                .await
                .map_err(|e| VideoError::Other(e.to_string()))?;
            if runs && local.is_some_and(|l| l.eq_ignore_ascii_case(&expected)) {
                return Ok(UpdateOutcome::UpToDate {
                    version: from.or(Some(rel.tag)),
                });
            }
        }
        tracing::info!(tag = %rel.tag, "updating yt-dlp");
        tools::install_ytdlp_release(&http, &d, &rel, &|_| {}).await?;
        let to = self
            .inner
            .versions
            .version(Tool::YtDlp, &tools::managed_path(&d, Tool::YtDlp))
            .await
            .or(Some(rel.tag));
        Ok(UpdateOutcome::Updated { from, to })
    }

    // ------------------------------------------------------------------ probe

    /// `yt-dlp -J` the URL. Playlists/channels (or `list=` URLs with
    /// `ctx.want_playlist`) are listed flat. A video that was read a moment ago isn't read
    /// again until its download starts (see [`reuse`]): on a phone, and in a post anywhere.
    pub async fn probe(&self, url: &str, ctx: &RequestContext) -> Result<Probe> {
        let url = &probe::extractor_url(url);
        if let Some(json) = self.inner.pages.find(url, ctx) {
            return model::parse_probe_json(&json);
        }
        let asked = self.inner.pages.asking();
        let (page, place) = post::split(url);
        let mut json = self.read_page(page, ctx).await?;
        if let Some(place) = place {
            json = post::one_of(&json, page, place)?;
        }
        let mut probe = model::parse_probe_json(&json)?;
        // A post with only one video answers with a list too: what is kept is about the video.
        if let (None, Probe::Video(v)) = (place, &probe)
            && let (page, Some(place)) = post::split(&v.webpage_url)
        {
            json = post::one_of(&json, page, place)?;
            probe = model::parse_probe_json(&json)?;
        }
        // The videos of a post were read with it, on a computer too.
        if let Probe::Playlist(p) = &probe {
            for e in &p.entries {
                let (page, Some(place)) = post::split(&e.url) else {
                    continue;
                };
                if let Ok(one) = post::one_of(&json, page, place)
                    && let Ok(video) = model::parse_probe_json(&one)
                {
                    self.inner.pages.keep(asked, &e.url, ctx, one, &video);
                }
            }
        }
        // A list around a single video isn't an answer about the video.
        if self.options().phone && !post::is_list(&json) {
            self.inner.pages.keep(asked, url, ctx, json, &probe);
        }
        Ok(probe)
    }

    /// yt-dlp's answer for the page, as it gives it.
    async fn read_page(&self, url: &str, ctx: &RequestContext) -> Result<String> {
        match self.probe_opts(url, ctx).await {
            Err(e) => match without_page_cookies(url, ctx, &e) {
                Some(clean) => self.probe_opts(url, &clean).await,
                None => Err(e),
            },
            r => r,
        }
    }

    async fn probe_opts(&self, url: &str, ctx: &RequestContext) -> Result<String> {
        let opts = self.options();
        let quick = !self.inner.pages.goes_usual_way(url);
        match self.probe_with(url, ctx, &opts, quick).await {
            Err(e) if e.is_cookie_read_failure() && opts.cookies_from_browser.is_some() => self
                .probe_with(url, ctx, &without_browser_cookies(&opts, &e), quick)
                .await
                .map_err(|e2| e2.after_cookie_read_failure(&e)),
            r => r,
        }
    }

    /// `quick`: a phone may ask YouTube the quick way first (see [`quick_answer`]).
    async fn probe_with(
        &self,
        url: &str,
        ctx: &RequestContext,
        opts: &VideoOptions,
        quick: bool,
    ) -> Result<String> {
        let ytdlp = self.require(Tool::YtDlp)?;
        self.learn_ytdlp_version().await;
        let mut target = url.to_string();
        for _ in 0..2 {
            // A redirect to another site's page doesn't take the page's cookies along.
            let ctx = &RequestContext {
                cookies: probe::page_cookies_for(ctx, url, &target),
                ..ctx.clone()
            };
            let cookie_file = probe::write_cookie_file(&target, ctx)?;
            let args = self.build_args(
                &target,
                ctx,
                cookie_file.as_ref().map(|f| f.0.as_path()),
                probe::probe_args(&target, ctx),
                opts,
            );
            let mut answer = None;
            if quick && can_be_quick(&target, ctx, opts) {
                answer = quick_answer(&ytdlp, &args).await?;
                if answer.is_none() {
                    // Remembered at once: who asked may not wait for the usual way to end.
                    self.inner.pages.go_usual_way(url);
                }
            }
            let json = match answer {
                Some(json) => json,
                None => probe::run_probe_json(&ytdlp, args).await?,
            };
            match probe::redirect_url(&json) {
                Some(next) if next != target => target = next,
                _ => return Ok(json),
            }
        }
        Err(VideoError::Other(format!(
            "too many redirects while probing {url}"
        )))
    }

    fn build_args(
        &self,
        url: &str,
        ctx: &RequestContext,
        cookie_file: Option<&Path>,
        tail: Vec<String>,
        o: &VideoOptions,
    ) -> Vec<String> {
        let mut a = self.global_args(o, url);
        a.extend(probe::context_args(url, ctx, o, cookie_file));
        a.extend(tail);
        a
    }

    fn global_args(&self, o: &VideoOptions, url: &str) -> Vec<String> {
        let mut a = probe::global_args(&self.tool_paths(), o, url);
        if o.phone {
            // What yt-dlp learned from YouTube's scripts, which takes long to find out. The usual
            // place for it (`~/.cache`) isn't there on a phone.
            let cache = self.inner.tools_dir.join("cache");
            a.extend(["--cache-dir".into(), cache.to_string_lossy().into_owned()]);
        }
        a
    }

    // ------------------------------------------------------------------ plan

    /// Recompute picker choices for another container.
    pub fn choices(&self, info: &VideoInfo, container: Container) -> Vec<Choice> {
        let o = self.options();
        let prefer = choices::VideoCodec::preferred(o.preferred_codec.as_deref());
        if !o.phone {
            return choices::compute_choices_preferring(info, container, prefer);
        }
        let mut info = info.clone();
        choices::keep_stereo(&mut info.formats);
        choices::compute_choices_preferring(&info, container, prefer)
    }

    /// Accelerated plan when every needed format is a plain HTTP file, else a yt-dlp job.
    pub fn plan(
        &self,
        info: &VideoInfo,
        choice: &Choice,
        opts: &OutputOptions,
        ctx: &RequestContext,
    ) -> Plan {
        let o = self.options();
        let plan = plan::plan(
            info,
            choice,
            opts,
            ctx,
            o.user_agent.as_deref(),
            o.delete_temp_inputs,
            o.concurrent_fragments,
        );
        let page = self.inner.pages.take(info);
        if !o.phone {
            return plan;
        }
        match plan {
            Plan::YtDlp(job) => Plan::YtDlp(phone::prepare(job, page, info, choice, opts)),
            plan => plan,
        }
    }

    /// yt-dlp job regardless of format protocols (fallback after an accelerated failure, e.g. 403).
    pub fn plan_ytdlp_forced(
        &self,
        info: &VideoInfo,
        choice: &Choice,
        opts: &OutputOptions,
        ctx: &RequestContext,
    ) -> YtDlpJob {
        let o = self.options();
        let job = plan::plan_ytdlp(
            info,
            choice,
            opts,
            ctx,
            o.concurrent_fragments,
            "forced".into(),
        );
        let page = self.inner.pages.take(info);
        if !o.phone {
            return job;
        }
        phone::prepare(job, page, info, choice, opts)
    }

    /// Full yt-dlp argument list for a job (`cookie_file` = path of the temp cookies.txt, if any).
    pub fn ytdlp_command_line(&self, job: &YtDlpJob, cookie_file: Option<&Path>) -> Vec<String> {
        self.command_line_with(job, cookie_file, &self.options())
    }

    fn command_line_with(
        &self,
        job: &YtDlpJob,
        cookie_file: Option<&Path>,
        o: &VideoOptions,
    ) -> Vec<String> {
        self.command_line(job, &job.args, None, cookie_file, o)
    }

    /// `page_file`: yt-dlp's answer for the page, instead of its address.
    fn command_line(
        &self,
        job: &YtDlpJob,
        args: &[String],
        page_file: Option<&Path>,
        cookie_file: Option<&Path>,
        o: &VideoOptions,
    ) -> Vec<String> {
        let mut a = self.global_args(o, &job.url);
        a.extend(probe::context_args(&job.url, &job.context, o, cookie_file));
        a.extend(args.iter().cloned());
        a.extend(o.extra_ytdlp_args.iter().cloned());
        match page_file {
            // Without a word, yt-dlp leaves out the pieces that it can't get. Links that stopped
            // working would make holes in the video, and a part would be cut in a wrong place.
            Some(f) => a.extend([
                "--abort-on-unavailable-fragments".into(),
                "--load-info-json".into(),
                f.to_string_lossy().into_owned(),
            ]),
            None => {
                let (page, place) = post::split(&job.url);
                if let Some(place) = place {
                    a.extend(["--playlist-items".into(), place.to_string()]);
                }
                a.extend(["--".into(), page.into()]);
            }
        }
        a
    }

    // ------------------------------------------------------------------ run

    /// Run a yt-dlp job; progress is streamed to `progress`; returns the final file path.
    pub async fn run_ytdlp(
        &self,
        job: &YtDlpJob,
        progress: UnboundedSender<YtProgress>,
        cancel: CancellationToken,
    ) -> Result<PathBuf> {
        if let Some(phone) = &job.phone {
            if phone.live {
                return Err(VideoError::Unsupported(
                    "a live stream can't be saved on a phone until it ends".into(),
                ));
            }
            if phone.page.is_some() {
                match self
                    .run_ytdlp_opts(job, progress.clone(), cancel.clone())
                    .await
                {
                    // The links in the answer may be the reason, in yt-dlp's hands or for a
                    // part's playlist: once more from the address. Not when ffmpeg failed: the
                    // download was fine.
                    Err(
                        e @ (VideoError::ToolFailed {
                            tool: Tool::YtDlp, ..
                        }
                        | VideoError::HttpStatus { .. }
                        | VideoError::Http(_)),
                    ) if !cancel.is_cancelled()
                        && media::MediaProblem::of(&e, "") != media::MediaProblem::NoSpace =>
                    {
                        tracing::warn!("{e}; reading the page again");
                        let mut job = job.clone();
                        if let Some(p) = &mut job.phone {
                            p.page = None;
                        }
                        return self.run_ytdlp_address(&job, progress, cancel).await;
                    }
                    r => return r,
                }
            }
        }
        self.run_ytdlp_address(job, progress, cancel).await
    }

    async fn run_ytdlp_address(
        &self,
        job: &YtDlpJob,
        progress: UnboundedSender<YtProgress>,
        cancel: CancellationToken,
    ) -> Result<PathBuf> {
        match self
            .run_ytdlp_opts(job, progress.clone(), cancel.clone())
            .await
        {
            Err(e) => match without_page_cookies(&job.url, &job.context, &e) {
                Some(context) => {
                    let job = YtDlpJob {
                        context,
                        ..job.clone()
                    };
                    self.run_ytdlp_opts(&job, progress, cancel).await
                }
                None => Err(e),
            },
            r => r,
        }
    }

    async fn run_ytdlp_opts(
        &self,
        job: &YtDlpJob,
        progress: UnboundedSender<YtProgress>,
        cancel: CancellationToken,
    ) -> Result<PathBuf> {
        let opts = self.options();
        match self
            .run_ytdlp_with(job, progress.clone(), cancel.clone(), &opts)
            .await
        {
            // yt-dlp reads the cookies before it downloads anything, so a retry starts clean.
            Err(e) if e.is_cookie_read_failure() && opts.cookies_from_browser.is_some() => self
                .run_ytdlp_with(job, progress, cancel, &without_browser_cookies(&opts, &e))
                .await
                .map_err(|e2| e2.after_cookie_read_failure(&e)),
            r => r,
        }
    }

    async fn run_ytdlp_with(
        &self,
        job: &YtDlpJob,
        progress: UnboundedSender<YtProgress>,
        cancel: CancellationToken,
        opts: &VideoOptions,
    ) -> Result<PathBuf> {
        let ytdlp = self.require(Tool::YtDlp)?;
        self.learn_ytdlp_version().await;
        if !job.output_dir.as_os_str().is_empty() {
            tokio::fs::create_dir_all(&job.output_dir).await?;
        }
        if let Some(part) = job.phone.as_ref().and_then(|p| p.part.as_deref()) {
            return self
                .run_part(&ytdlp, job, part, progress, cancel, opts)
                .await;
        }
        // An MP4 that yt-dlp's ffmpeg writes gets the movie timescale pinned too (#241).
        let pinned;
        let pin = ffmpeg::ytdlp_movie_timescale_args(&job.args);
        let job = match self.tool_paths().ffmpeg {
            Some(ff) if !pin.is_empty() && ffmpeg::knows_movie_timescale(&ff).await => {
                pinned = YtDlpJob {
                    args: [job.args.clone(), pin].concat(),
                    ..job.clone()
                };
                &pinned
            }
            _ => job,
        };
        let cookie_file = probe::write_cookie_file(&job.url, &job.context)?;
        let page = job.phone.as_ref().and_then(|p| p.page.as_deref());
        let page_file = page.map(probe::write_page_file).transpose()?;
        let part = job.section.map(|s| s.length());
        let started = SystemTime::now();
        let (mut asked, mut left_out) = (job.args.clone(), Vec::new());
        let res = loop {
            let args = self.command_line(
                job,
                &asked,
                page_file.as_ref().map(|f| f.0.as_path()),
                cookie_file.as_ref().map(|f| f.0.as_path()),
                opts,
            );
            match probe::run_job(&ytdlp, args, part, progress.clone(), cancel.clone()).await {
                // Only the cover or the subtitles couldn't be used. What yt-dlp downloaded and
                // converted is there, and it goes on with that.
                Err(e) if extras::leave_out_of_job(&mut asked, &e.by) => {
                    tracing::warn!("{}; going on without {:?}", e.error, e.by);
                    left_out.extend(e.by);
                }
                r => break r,
            }
        };
        drop((cookie_file, page_file));
        if let Ok(video) = &res
            && !left_out.is_empty()
        {
            extras::tidy_up(video, started, &job.args, &left_out);
        }
        Ok(res?)
    }

    /// A part of a video on a phone: yt-dlp downloads the pieces around it (see [`phone`]) and
    /// ffmpeg cuts it out of them.
    async fn run_part(
        &self,
        ytdlp: &Path,
        job: &YtDlpJob,
        part: &phone::Part,
        progress: UnboundedSender<YtProgress>,
        cancel: CancellationToken,
        opts: &VideoOptions,
    ) -> Result<PathBuf> {
        let prepare = async {
            let known = job.phone.as_ref().and_then(|p| p.page.clone());
            let page = match known {
                // Something went wrong before this, or it's long ago: thoroughly now.
                None if phone::needs_page(part) => {
                    let (page, place) = post::split(&job.url);
                    let mut json = self.probe_with(page, &job.context, opts, false).await?;
                    if let Some(place) = place {
                        json = post::one_of(&json, page, place)?;
                    }
                    Some(json.into())
                }
                known => known,
            };
            let host = url::Url::parse(&job.url)
                .ok()
                .and_then(|u| u.host_str().map(str::to_string));
            let direct = host.is_some_and(|h| proxy_bypassed(&h, &opts.proxy_bypass));
            let client = tools::http_client(
                &VideoOptions {
                    proxy: opts.proxy.clone().filter(|_| !direct),
                    ..opts.clone()
                },
                true,
            )?;
            phone::prepare_part(
                &client,
                job,
                part,
                page.as_deref(),
                opts.user_agent.as_deref(),
            )
            .await
        };
        let download = tokio::select! {
            d = prepare => d?,
            _ = cancel.cancelled() => return Err(VideoError::Cancelled),
        };
        let cookie_file = probe::write_cookie_file(&job.url, &job.context)?;
        let page_file = download
            .page
            .as_deref()
            .map(probe::write_page_file)
            .transpose()?;
        let args = self.command_line(
            job,
            &download.args,
            page_file.as_ref().map(|f| f.0.as_path()),
            cookie_file.as_ref().map(|f| f.0.as_path()),
            opts,
        );
        let files = probe::run_job_files(ytdlp, args, None, &progress, cancel.clone()).await?;
        drop((cookie_file, page_file));
        phone::cut_part(self, download, files, part.section, progress, cancel).await
    }

    // ------------------------------------------------------------------ media tools

    /// ffmpeg + ffprobe for the Tools (convert, make smaller): any copy that's there (custom,
    /// managed or the system's), else the managed one is downloaded now.
    pub async fn ensure_ffmpeg(&self, progress: impl Fn(ToolProgress) + Send + Sync) -> Result<()> {
        let _guard = self.inner.install_lock.lock().await;
        let o = self.options();
        let d = self.inner.tools_dir.clone();
        if tools::resolve(Tool::Ffmpeg, &d, &o).0.is_some()
            && tools::resolve(Tool::Ffprobe, &d, &o).0.is_some()
        {
            return Ok(());
        }
        if o.phone {
            return self.come_with_the_app();
        }
        let http = self.http()?;
        tools::install_ffmpeg(&http, &d, &progress).await
    }

    /// Whether ffmpeg and ffprobe are there (no download needed before a tool runs).
    pub fn ffmpeg_ready(&self) -> bool {
        let o = self.options();
        let d = &self.inner.tools_dir;
        tools::resolve(Tool::Ffmpeg, d, &o).0.is_some()
            && tools::resolve(Tool::Ffprobe, d, &o).0.is_some()
    }

    /// Read a file for the Tools (see [`media::MediaInfo`]).
    pub async fn media_inspect(&self, path: &Path) -> Result<media::MediaInfo> {
        let ffprobe = self.require(Tool::Ffprobe)?;
        let mut info = media::probe::inspect(&ffprobe, path).await?;
        // Only formats this ffmpeg can make (a system ffmpeg may lack an encoder).
        if !info.targets.is_empty()
            && let Ok(ffmpeg) = self.require(Tool::Ffmpeg)
            && let Some(list) = media::encoders(&ffmpeg).await
        {
            info.targets.retain(|t| media::can_make(*t, &list));
        }
        Ok(info)
    }

    /// Convert `info` into `target`, written to `out` (or the next free name next to it).
    pub async fn media_convert(
        &self,
        info: &media::MediaInfo,
        target: media::Target,
        quality: media::Quality,
        out: &Path,
        progress: media::ProgressFn<'_>,
        cancel: &CancellationToken,
    ) -> Result<PathBuf> {
        let ffmpeg = self.require(Tool::Ffmpeg)?;
        let ffprobe = self.require(Tool::Ffprobe).ok();
        let flat = media::decode_tiles(&ffmpeg, info, cancel).await?;
        let info = flat.as_ref().map_or(info, |(i, _)| i);
        media::convert::convert(
            &ffmpeg,
            ffprobe.as_deref(),
            info,
            target,
            quality,
            out,
            progress,
            cancel,
        )
        .await
    }

    /// A GIF of the part of `info` from `start` to `end` seconds, written to `out`
    /// (see [`media::cut::gif_path`]).
    pub async fn media_gif(
        &self,
        info: &media::MediaInfo,
        part: (f64, f64),
        quality: media::Quality,
        out: &Path,
        progress: media::ProgressFn<'_>,
        cancel: &CancellationToken,
    ) -> Result<PathBuf> {
        let ffmpeg = self.require(Tool::Ffmpeg)?;
        media::convert::gif(&ffmpeg, info, part, quality, out, progress, cancel).await
    }

    /// The part of `info` from `start` to `end` seconds as a file of its own, written to `out`
    /// (see [`media::cut::cut_path`]).
    pub async fn media_cut(
        &self,
        info: &media::MediaInfo,
        part: (f64, f64),
        out: &Path,
        progress: media::ProgressFn<'_>,
        cancel: &CancellationToken,
    ) -> Result<PathBuf> {
        let ffmpeg = self.require(Tool::Ffmpeg)?;
        let ffprobe = self.require(Tool::Ffprobe).ok();
        media::cut::cut(
            &ffmpeg,
            ffprobe.as_deref(),
            info,
            part,
            out,
            progress,
            cancel,
        )
        .await
    }

    /// Make `info` smaller than `target` bytes, written to `out` (extension from the plan).
    pub async fn media_shrink(
        &self,
        info: &media::MediaInfo,
        target: u64,
        out: &Path,
        progress: media::ProgressFn<'_>,
        cancel: &CancellationToken,
    ) -> Result<media::ShrinkOutcome> {
        let ffmpeg = self.require(Tool::Ffmpeg)?;
        let ffprobe = self.require(Tool::Ffprobe).ok();
        let flat = media::decode_tiles(&ffmpeg, info, cancel).await?;
        let info = flat.as_ref().map_or(info, |(i, _)| i);
        media::shrink::shrink(
            &ffmpeg,
            ffprobe.as_deref(),
            info,
            target,
            out,
            progress,
            cancel,
        )
        .await
    }

    /// ffmpeg mux / convert / embed for the accelerated path. Progress is optional.
    pub async fn postprocess(
        &self,
        job: &PostProcess,
        progress: Option<UnboundedSender<YtProgress>>,
        cancel: CancellationToken,
    ) -> Result<PathBuf> {
        let ffmpeg = self.require(Tool::Ffmpeg)?;
        let ffprobe = self.require(Tool::Ffprobe).ok();
        let client = tools::http_client(&self.options(), true)?;
        ffmpeg::postprocess(
            &ffmpeg,
            ffprobe.as_deref(),
            &client,
            job,
            progress.as_ref(),
            &cancel,
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failed(message: &str) -> VideoError {
        VideoError::ToolFailed {
            tool: Tool::YtDlp,
            code: Some(1),
            message: message.into(),
        }
    }

    #[test]
    fn rejected_youtube_session_retries_without_page_cookies() {
        let ctx = RequestContext {
            cookies: Some("SID=x".into()),
            referer: Some("https://www.youtube.com/".into()),
            ..Default::default()
        };
        let yt = "https://www.youtube.com/watch?v=xvT1jH8B9AM";
        let reload = failed("[youtube] xvT1jH8B9AM: The page needs to be reloaded.");
        let clean = without_page_cookies(yt, &ctx, &reload).unwrap();
        assert_eq!(clean.cookies, None);
        assert_eq!(clean.referer, ctx.referer);
        // Other sites, other errors and cookie-less contexts keep the first error.
        assert!(without_page_cookies("https://vimeo.com/1", &ctx, &reload).is_none());
        assert!(without_page_cookies(yt, &ctx, &failed("Video unavailable")).is_none());
        assert!(without_page_cookies(yt, &RequestContext::default(), &reload).is_none());
        assert!(without_page_cookies(yt, &ctx, &VideoError::Cancelled).is_none());
    }
}
