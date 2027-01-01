//! Everything around the list: categories, queues and their schedule, statistics, the site
//! grabber, Hugging Face models, the file tools and the authors' announcements.

use crate::types::*;
use crate::{Os, Prism, error_of, fail};
use prism_core::grabber as g;
use prism_core::huggingface as hf;
use prism_core::manager::{NewItem, StartMode};
use prism_core::media as md;
use prism_video::media as pm;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

#[uniffi::export]
impl Prism {
    // ----- categories -------------------------------------------------------------------------

    /// Adds a category (empty `id`) or changes one.
    pub fn save_category(&self, category: Category) -> Result<Vec<Category>, PrismError> {
        let _in = self.enter();
        if category.name.trim().is_empty() {
            return Err(fail("Give it a name.", Fix::None));
        }
        self.core
            .upsert_category(category.into())
            .map(|l| l.into_iter().map(Into::into).collect())
            .map_err(error_of)
    }

    pub fn delete_category(&self, id: String) -> Result<Vec<Category>, PrismError> {
        let _in = self.enter();
        let mut mine = self.core.bootstrap_items();
        mine.retain(|i| i.category == id);
        let left = self.core.delete_category(&id).map_err(error_of)?;
        // They are "Other" from now on, and the list has to show it.
        let mine: Vec<_> = (mine.iter().filter_map(|i| self.core.item(&i.id))).collect();
        if !mine.is_empty() {
            self.tell_items(&mine, |items| crate::Event::ItemsChanged { items });
        }
        Ok(left.into_iter().map(Into::into).collect())
    }

    // ----- queues -----------------------------------------------------------------------------

    pub fn save_queue(&self, queue: Queue) -> Result<Vec<Queue>, PrismError> {
        let _in = self.enter();
        if queue.name.trim().is_empty() {
            return Err(fail("Give it a name.", Fix::None));
        }
        self.core
            .upsert_queue(queue.into())
            .map(|l| l.into_iter().map(Into::into).collect())
            .map_err(error_of)
    }

    pub fn delete_queue(&self, id: String) -> Result<Vec<Queue>, PrismError> {
        let _in = self.enter();
        let left = self.core.delete_queue(&id).map_err(error_of)?;
        self.unqueue_unread(&id);
        Ok(left.into_iter().map(Into::into).collect())
    }

    pub fn start_queue(&self, id: String) {
        let _in = self.enter();
        self.start_unread_in(&id);
        self.core.start_queue(&id);
        self.read_what_waited();
    }

    pub fn stop_queue(&self, id: String) {
        let _in = self.enter();
        self.queue_stopped(&id);
        self.stop_unread_in(&id);
        self.core.stop_queue(&id);
    }

    pub fn move_to_queue(&self, ids: Vec<String>, queue_id: Option<String>) {
        let _in = self.enter();
        self.queue_unread(&ids, queue_id.as_ref());
        self.core.assign_to_queue(&ids, queue_id);
    }

    /// Up (negative) or down in its queue.
    pub fn move_in_queue(&self, ids: Vec<String>, by: i64) {
        let _in = self.enter();
        self.core.move_in_queue(&ids, by);
    }

    /// The next start of a scheduled queue in milliseconds since 1970: the system wakes the app
    /// then, because its own clock stands still while the phone sleeps.
    pub fn next_scheduled_start(&self) -> Option<i64> {
        use chrono::TimeZone;
        self.core
            .next_schedule_runs()
            .into_iter()
            .filter_map(|(_, at)| {
                let at = chrono::NaiveDateTime::parse_from_str(&at?, "%Y-%m-%d %H:%M").ok()?;
                Some(
                    chrono::Local
                        .from_local_datetime(&at)
                        .earliest()?
                        .timestamp_millis(),
                )
            })
            .min()
    }

    // ----- statistics -------------------------------------------------------------------------

    pub async fn statistics(self: Arc<Self>) -> Result<Statistics, PrismError> {
        let me = self.clone();
        self.blocking(move || {
            let s = me.core.statistics().map_err(error_of)?;
            let list = |v: Vec<prism_core::stats::Total>| v.into_iter().map(Total::from).collect();
            Ok(Statistics {
                days: list(s.days),
                hosts: list(s.hosts),
                categories: list(s.categories),
                total: s.total.into(),
            })
        })
        .await
    }

    pub fn clear_statistics(&self) -> Result<(), PrismError> {
        self.core.clear_statistics().map_err(error_of)
    }

    // ----- backup -----------------------------------------------------------------------------

    pub async fn export_list(self: Arc<Self>) -> Result<String, PrismError> {
        let me = self.clone();
        self.blocking(move || me.core.export_list().map_err(error_of))
            .await
    }

    /// How many downloads were added.
    pub async fn import_list(self: Arc<Self>, json: String) -> Result<u32, PrismError> {
        let me = self.clone();
        self.blocking(move || {
            const WRONG: &str = "This isn't a list exported from Prism.";
            let list = own_folders(&json, &me.config.download_dir);
            if serde_json::from_str::<serde_json::Value>(&list).is_ok() {
                let added = me.core.import_list(&list);
                return added
                    .map(|n| n.unwrap_or_default() as u32)
                    .map_err(|e| wrong_file(e, WRONG));
            }
            // Plain text with a link on each line: they wait in the list.
            let links: Vec<NewItem> = list
                .trim_start_matches('\u{feff}')
                .lines()
                .map(str::trim)
                .filter(|l| l.contains("://") || l.starts_with("magnet:"))
                .map(|l| NewItem {
                    url: l.to_string(),
                    ..Default::default()
                })
                .collect();
            let added = me.core.add_items(links, StartMode::Later);
            added
                .map(|items| items.len() as u32)
                .map_err(|e| wrong_file(e, WRONG))
        })
        .await
    }

    pub fn export_settings(&self) -> Result<String, PrismError> {
        let core: serde_json::Value =
            serde_json::from_str(&self.core.export_settings().map_err(error_of)?)
                .map_err(error_of)?;
        let mut all = core;
        all["mobile"] = serde_json::to_value(self.mobile.get()).map_err(error_of)?;
        serde_json::to_string_pretty(&all).map_err(error_of)
    }

    /// Takes a file from this app or from Prism on a computer (its folders stay behind).
    pub async fn import_settings(
        self: Arc<Self>,
        json: String,
    ) -> Result<crate::AppSettings, PrismError> {
        const WRONG: &str = "This isn't a file with Prism's settings.";
        let me = self.clone();
        self.blocking(move || {
            let mut v: serde_json::Value =
                serde_json::from_str(&json).map_err(|e| wrong_file(e, WRONG))?;
            let mobile = v
                .as_object_mut()
                .ok_or_else(|| fail(WRONG, Fix::None))?
                .remove("mobile");
            let ours = me.core.settings();
            let dir =
                |v: &mut serde_json::Value, group: &str, key: &str, ours: serde_json::Value| {
                    let root = me.config.download_dir.clone();
                    if let Some(d) = v.pointer_mut(&format!("/{group}/{key}"))
                        && !d.as_str().is_some_and(|d| is_inside(d, &root))
                    {
                        *d = ours;
                    }
                };
            dir(
                &mut v,
                "downloads",
                "defaultDir",
                serde_json::json!(ours.downloads.default_dir),
            );
            for (group, key) in [
                ("connection", "torrentFolder"),
                ("connection", "torrentWatch"),
                ("send", "folder"),
                ("huggingFace", "folder"),
            ] {
                dir(&mut v, group, key, "".into());
            }
            computers_own(&mut v);
            // From a computer: the phone keeps its own name among other devices.
            if mobile.is_none()
                && let Some(name) = v.pointer_mut("/send/alias")
            {
                *name = ours.send.alias.into();
            }
            me.core
                .import_settings(&v.to_string())
                .map_err(|e| wrong_file(e, WRONG))?;
            if let Some(m) = mobile {
                me.mobile.import(&m).map_err(error_of)?;
            }
            me.settings_changed();
            Ok(me.app_settings())
        })
        .await
    }

    // ----- site grabber -----------------------------------------------------------------------

    pub fn grab_projects(&self) -> Vec<GrabProject> {
        self.core
            .grabber_projects()
            .into_iter()
            .map(grab_project)
            .collect()
    }

    /// Goes through a site and finds files; the course comes as [`crate::Event::Grab`].
    pub async fn grab_start(
        self: Arc<Self>,
        request: GrabRequest,
        session: Option<WebSession>,
    ) -> Result<GrabProject, PrismError> {
        let me = self.clone();
        self.change(async move {
            let s = me.core.settings();
            let start = url::Url::parse(request.url.trim())
                .ok()
                .filter(|u| matches!(u.scheme(), "http" | "https"))
                .ok_or_else(|| fail("This isn't a web address.", Fix::ChangeAddress))?;
            let session = session.map(|w| me.allowed_session(start.as_str(), w));
            let config = g::GrabberConfig {
                start_url: start.to_string(),
                depth: request.depth.min(10),
                scope: match request.scope {
                    GrabScope::Site => g::Scope::SameHost,
                    GrabScope::Domain => g::Scope::SameDomain,
                    GrabScope::Folder => g::Scope::SubPath,
                    GrabScope::Anywhere => g::Scope::Any,
                },
                extensions: request.extensions,
                include_embedded: request.embedded,
                max_pages: s.grabber.max_pages,
                concurrency: s.grabber.concurrent_requests,
                cookies: session
                    .as_ref()
                    .and_then(|w| w.cookies.clone())
                    .unwrap_or_default(),
                user_agent: session
                    .and_then(|w| w.user_agent)
                    .unwrap_or_else(|| s.connection.user_agent.clone()),
                ..Default::default()
            };
            let name = crate::types::host_of(start.as_str());
            me.core
                .start_grabber(request.project, name, config)
                .map(grab_project)
                .map_err(error_of)
        })
        .await
    }

    pub fn grab_stop(&self, project: String) {
        self.core.stop_grabber(&project);
    }

    pub fn grab_delete(&self, project: String) -> Result<(), PrismError> {
        self.core.delete_grabber_project(&project).map_err(error_of)
    }

    /// `over_mobile`: see [`crate::types::CaptureAnswer::over_mobile`].
    #[uniffi::method(default(over_mobile = false))]
    pub async fn grab_download(
        self: Arc<Self>,
        project: String,
        urls: Vec<String>,
        keep_folders: bool,
        start: Start,
        over_mobile: bool,
    ) -> Result<Vec<Item>, PrismError> {
        let me = self.clone();
        self.blocking(move || {
            let add = |mode| {
                let core = &me.core;
                core.download_grabbed(&project, &urls, None, keep_folders, mode)
                    .map_err(error_of)
            };
            let added = if over_mobile {
                // The yes is there before they start, so nothing asks about them.
                let added = add(prism_core::manager::StartMode::Later)?;
                let ids: Vec<String> = added.iter().map(|i| i.id.clone()).collect();
                me.core.choose_metered(&ids);
                match start {
                    Start::Now => me.core.start_items(&ids),
                    Start::Queue { id } => me.core.assign_to_queue(&ids, Some(id)),
                    Start::Later => {}
                }
                added
            } else {
                add(start.into())?
            };
            me.chosen_in_a_panel(over_mobile);
            me.review_holds();
            Ok(me.views(&added))
        })
        .await
    }

    // ----- Hugging Face -----------------------------------------------------------------------

    pub async fn model_search(self: Arc<Self>, query: String) -> Result<Vec<ModelHit>, PrismError> {
        let me = self.clone();
        self.run(async move {
            Ok(me
                .core
                .hf_search(&query)
                .await
                .map_err(model_error)?
                .into_iter()
                .map(|h| ModelHit {
                    id: h.id,
                    downloads: h.downloads,
                    likes: h.likes,
                    task: h.pipeline_tag,
                    gguf: h.gguf,
                    gated: h.gated,
                })
                .collect())
        })
        .await
    }

    /// A model by its name or a link to it.
    pub async fn model_open(self: Arc<Self>, input: String) -> Result<Model, PrismError> {
        let me = self.clone();
        self.run(async move {
            let r = me.core.hf_repo(&input).await.map_err(model_error)?;
            let folder = PathBuf::from(&r.folder);
            let present = me.core.hf_present(r.kind, &r.id, &r.sha, &folder, &r.files);
            Ok(Model {
                files: r
                    .files
                    .iter()
                    .map(|f| ModelFile {
                        path: f.path.clone(),
                        size: f.size,
                        sha256: f.sha256.clone(),
                        suggested: r.suggestion.files.contains(&f.path),
                        on_disk: present.on_disk.contains(&f.path),
                        listed: present.listed.contains(&f.path),
                    })
                    .collect(),
                variants: r
                    .suggestion
                    .variants
                    .into_iter()
                    .map(|v| ModelVariant {
                        label: v.label,
                        files: v.files,
                        size: v.size,
                    })
                    .collect(),
                variant: r.suggestion.variant,
                extras: r.suggestion.extras,
                dataset: r.kind == hf::RepoKind::Dataset,
                id: r.id,
                revision: r.sha,
                gated: r.gated,
                downloads: r.downloads,
                likes: r.likes,
                task: r.pipeline_tag,
                page_url: r.page_url,
                folder: r.folder,
                free_space: prism_core::platform::available_space(&folder),
            })
        })
        .await
    }

    /// How many files went into the "Hugging Face" queue. `over_mobile` and `wifi_only`: see
    /// [`crate::types::CaptureAnswer`].
    #[uniffi::method(default(over_mobile = false, wifi_only = None))]
    pub async fn model_download(
        self: Arc<Self>,
        model: Model,
        paths: Vec<String>,
        over_mobile: bool,
        wifi_only: Option<bool>,
    ) -> Result<u32, PrismError> {
        let me = self.clone();
        let over_mobile = by_panel(over_mobile, wifi_only);
        self.blocking(move || {
            let id = model.id.clone();
            let files = model
                .files
                .into_iter()
                .filter(|f| paths.contains(&f.path))
                .map(|f| hf::RepoFile {
                    path: f.path,
                    size: f.size,
                    sha256: f.sha256,
                })
                .collect();
            let added = me
                .core
                .hf_add(hf::AddModel {
                    kind: if model.dataset {
                        hf::RepoKind::Dataset
                    } else {
                        hf::RepoKind::Model
                    },
                    id: model.id,
                    sha: model.revision,
                    files,
                    folder: PathBuf::from(model.folder),
                    mode: None,
                    over_mobile,
                    wifi_only,
                })
                .map_err(error_of)?;
            me.model_answered(&id);
            me.chosen_in_a_panel(over_mobile);
            me.review_holds();
            Ok(added as u32)
        })
        .await
    }

    // ----- file tools -------------------------------------------------------------------------

    /// What can be done with these files (convert to…, make smaller).
    pub async fn media_inspect(self: Arc<Self>, paths: Vec<String>) -> Vec<MediaFile> {
        let me = self.clone();
        self.run(async move {
            Ok(me
                .core
                .media_inspect(paths.into_iter().map(PathBuf::from).collect())
                .await
                .into_iter()
                .map(|i| MediaFile {
                    path: path_text(&i.path),
                    name: i.name.clone(),
                    size: i.size,
                    kind: match i.kind {
                        pm::MediaKind::Image => MediaFileKind::Image,
                        pm::MediaKind::Audio => MediaFileKind::Audio,
                        pm::MediaKind::Video => MediaFileKind::Video,
                        pm::MediaKind::Other => MediaFileKind::Other,
                    },
                    width: i.width,
                    height: i.height,
                    duration: i.duration,
                    targets: i.targets.iter().map(|t| t.ext().to_string()).collect(),
                    problem: i.problem.map(media_problem),
                    json: serde_json::to_string(&i).unwrap_or_default(),
                })
                .collect())
        })
        .await
        .unwrap_or_default()
    }

    /// How "Make smaller" would come out for a file from [`Self::media_inspect`].
    pub fn shrink_plan(&self, file: MediaFile, target_bytes: u64) -> Option<ShrinkPlan> {
        let info: pm::MediaInfo = serde_json::from_str(&file.json).ok()?;
        let p = self.core.media_plan(&[info], target_bytes).pop()?;
        Some(ShrinkPlan {
            possible: p.verdict == pm::shrink::Verdict::Ok,
            problem: match p.verdict {
                pm::shrink::Verdict::Ok => None,
                pm::shrink::Verdict::AlreadySmall => {
                    Some(media_problem(pm::MediaProblem::AlreadySmall))
                }
                pm::shrink::Verdict::TooLong => Some(media_problem(pm::MediaProblem::TooLong)),
                pm::shrink::Verdict::Unknown => Some(media_problem(pm::MediaProblem::Unreadable)),
            },
            size: p.est_size,
            width: p.width,
            height: p.height,
        })
    }

    /// `target` is one of [`MediaFile::targets`]. Of a video longer than a GIF can be, or of an
    /// unknown length, the GIF shows the beginning.
    pub fn convert(
        &self,
        paths: Vec<String>,
        target: String,
        high_quality: bool,
    ) -> Result<Vec<MediaJob>, PrismError> {
        let target = pm::convert::Target::of_ext(&target)
            .ok_or_else(|| fail("This format isn't supported.", Fix::None))?;
        // As one of a part: a GIF of a whole video keeps all its pictures in memory until the end.
        if target == pm::convert::Target::Gif {
            let mut jobs = Vec::new();
            for path in paths {
                jobs.extend(self.gif(path, 0.0, self.gif_longest(), high_quality)?);
            }
            return Ok(jobs);
        }
        self.media(md::MediaRequest::Convert {
            paths: paths.into_iter().map(PathBuf::from).collect(),
            target,
            quality: if high_quality {
                pm::convert::Quality::High
            } else {
                pm::convert::Quality::Standard
            },
        })
    }

    pub fn shrink(
        &self,
        paths: Vec<String>,
        target_bytes: u64,
        label: String,
    ) -> Result<Vec<MediaJob>, PrismError> {
        self.media(md::MediaRequest::Shrink {
            paths: paths.into_iter().map(PathBuf::from).collect(),
            target_bytes,
            label,
        })
    }

    pub fn zip(&self, paths: Vec<String>) -> Result<Vec<MediaJob>, PrismError> {
        self.media(md::MediaRequest::Zip {
            paths: paths.into_iter().map(PathBuf::from).collect(),
        })
    }

    /// Cuts the part from `start` to `end` (seconds) out of a finished video or song into a new
    /// file next to it. Nothing is converted, so it's quick.
    pub fn media_cut(
        &self,
        path: String,
        start: f64,
        end: f64,
    ) -> Result<Vec<MediaJob>, PrismError> {
        if !(start.is_finite() && start >= 0.0 && end.is_finite() && end > start) {
            return Err(fail("The end must be after the start.", Fix::None));
        }
        self.media(md::MediaRequest::Cut {
            path: PathBuf::from(path),
            start,
            end,
        })
    }

    /// A GIF of the part from `start` to `end` (seconds) of a video, at most
    /// [`Self::gif_longest`] long. A video that isn't longer than that can go whole.
    pub fn gif(
        &self,
        path: String,
        start: f64,
        end: f64,
        high_quality: bool,
    ) -> Result<Vec<MediaJob>, PrismError> {
        if !(start.is_finite() && start >= 0.0 && end.is_finite() && end > start) {
            return Err(fail("The end must be after the start.", Fix::None));
        }
        self.media(md::MediaRequest::Gif {
            path: PathBuf::from(path),
            start,
            end,
            quality: if high_quality {
                pm::convert::Quality::High
            } else {
                pm::convert::Quality::Standard
            },
        })
    }

    /// The longest GIF, in seconds.
    pub fn gif_longest(&self) -> f64 {
        pm::convert::GIF_MAX_SECONDS
    }

    pub fn media_cancel(&self, id: String) {
        self.core.media_cancel(&id);
    }

    /// Takes one finished or failed job off the list and gives the rest: no event tells about it.
    pub fn media_dismiss(&self, id: String) -> Vec<MediaJob> {
        self.core
            .media_dismiss(&id)
            .into_iter()
            .map(Into::into)
            .collect()
    }

    /// Takes the finished jobs off the list.
    pub fn media_clear(&self) -> Vec<MediaJob> {
        self.core
            .media_clear()
            .into_iter()
            .map(Into::into)
            .collect()
    }

    // ----- announcements ----------------------------------------------------------------------

    /// The news was read or closed: it doesn't come again.
    pub fn announcement_seen(&self, id: String) {
        let mut seen = self.core.settings().announcements.seen;
        if !seen.contains(&id) {
            seen.push(id);
            let _in = self.enter();
            let _ = self
                .core
                .update_settings(&serde_json::json!({"announcements": {"seen": seen}}));
        }
    }
}

fn wrong_file(e: impl std::fmt::Display, key: &str) -> PrismError {
    PrismError::Failed {
        text: Text::new(key),
        // A parser quotes what it couldn't read.
        detail: Some(crate::diag::redact(&format!("{e:#}"))),
        fix: Fix::None,
    }
}

fn is_inside(path: &str, root: &str) -> bool {
    let path = Path::new(path);
    !path.components().any(|c| c == Component::ParentDir) && path.starts_with(root)
}

/// An exported list without the folders of another device: those downloads go where this one
/// saves. A plain list of links stays as it is.
fn own_folders(list: &str, root: &str) -> String {
    let Ok(mut v) = serde_json::from_str::<serde_json::Value>(list) else {
        return list.to_string();
    };
    let items = v.get_mut("items").and_then(|i| i.as_array_mut());
    for i in items.into_iter().flatten() {
        if let Some(dir) = i.get_mut("saveDir")
            && !dir.as_str().is_some_and(|d| is_inside(d, root))
        {
            *dir = serde_json::Value::Null;
        }
    }
    v.to_string()
}

/// Settings of a computer the phone can't use and has no row for: they could never be turned
/// off here.
fn computers_own(v: &mut serde_json::Value) {
    if let Some(video) = v.get_mut("video").and_then(|x| x.as_object_mut()) {
        // There is no browser to take them from, so every video would first fail with it.
        video.insert("cookiesFromBrowser".into(), "".into());
        // The tools come with the app.
        video.insert("autoUpdate".into(), false.into());
    }
    if let Some(sounds) = v.get_mut("sounds").and_then(|x| x.as_object_mut()) {
        for key in [
            "customComplete",
            "customFailed",
            "customQueue",
            "customAdded",
        ] {
            let file = sounds.get(key).and_then(|f| f.as_str()).unwrap_or_default();
            if !Path::new(file).is_file() {
                sounds.insert(key.into(), "".into());
            }
        }
        if sounds["customComplete"] == "" && sounds.get("completeSound") == Some(&"custom".into()) {
            sounds.insert("completeSound".into(), "classic".into());
        }
    }
}

impl Prism {
    fn media(&self, r: md::MediaRequest) -> Result<Vec<MediaJob>, PrismError> {
        let _in = self.enter();
        let jobs = self
            .core
            .media_start(r)
            .map(|l| l.into_iter().map(Into::into).collect())
            .map_err(error_of);
        self.update_activity();
        jobs
    }

    /// The authors' news, at most once a day, only when the user leaves it on.
    pub(crate) async fn fetch_announcements(&self) {
        use prism_core::announcements as a;
        let s = self.core.settings();
        if !s.announcements.enabled || !self.network.lock().connection.online {
            return;
        }
        let day = std::time::Duration::from_secs(24 * 3600);
        let Some(feed) = a::check(&self.core, day).await else {
            return;
        };
        // As the texts of the app.
        let language = match s.general.language.as_str() {
            "" => &self.config.locale,
            own => own,
        };
        let reader = Reader {
            os: self.config.os,
            build: &self.config.app_build,
            language: crate::settings::shown_language(language),
            today: &chrono::Local::now().format("%Y-%m-%d").to_string(),
        };
        if let Some(n) = next_news(&feed, &s.announcements.seen, &reader) {
            self.emit(crate::Event::Announcement { announcement: n });
        }
    }
}

/// Who reads the news.
struct Reader<'a> {
    os: Os,
    build: &'a str,
    language: &'a str,
    /// "2026-12-23".
    today: &'a str,
}

/// "7" and "20261225.1143" as numbers to compare; nothing when it's neither.
fn build_number(text: &str) -> Option<Vec<u64>> {
    let parts: Result<Vec<u64>, _> = text.trim().split('.').map(str::parse).collect();
    let mut parts = parts.ok()?;
    while parts.len() > 1 && parts.last() == Some(&0) {
        parts.pop();
    }
    Some(parts)
}

/// The first announcement of the feed that's for this user (as `announcements.ts`). One meant
/// for some computers only isn't shown on phones, nor one about desktop versions.
///
/// `platforms`: "android", "ios", or "mobile" for both. `minBuild` and `maxBuild` (inclusive, a
/// text or a whole number) are the phones' own: see [`crate::StartConfig::app_build`]. The two
/// systems count builds differently, so such an announcement names one of them.
fn next_news(feed: &serde_json::Value, seen: &[String], to: &Reader) -> Option<Announcement> {
    use serde_json::Value;
    let base = to.language.split('-').next().unwrap_or_default();
    let local = |v: &Value| -> Option<String> {
        v.as_str()
            .or_else(|| v.get(to.language).and_then(Value::as_str))
            .or_else(|| v.get(base).and_then(Value::as_str))
            .or_else(|| v.get("en").and_then(Value::as_str))
            .map(String::from)
    };
    let platforms: &[&str] = match to.os {
        Os::Any => &["mobile"],
        Os::Android => &["mobile", "android"],
        Os::Ios => &["mobile", "ios"],
    };
    let own = build_number(to.build);
    feed.get("announcements")?.as_array()?.iter().find_map(|a| {
        let day = |k: &str| a.get(k).and_then(Value::as_str).and_then(|d| d.get(..10));
        let has = |k: &str, any: &[&str]| match a.get(k).and_then(Value::as_array) {
            Some(l) if !l.is_empty() => l
                .iter()
                .any(|x| x.as_str().is_some_and(|x| any.contains(&x))),
            _ => true,
        };
        // Whether this build is on that side of the one named. When either can't be read, the news
        // isn't for it: better a missed one than one about something else.
        let build = |k: &str, side: std::cmp::Ordering| {
            let Some(v) = a.get(k).filter(|v| !v.is_null()) else {
                return true;
            };
            let named = match v {
                Value::String(s) => build_number(s),
                v => v.as_u64().map(|n| vec![n]),
            };
            matches!((&own, named), (Some(own), Some(n)) if own.cmp(&n) != side)
        };
        let id = a.get("id")?.as_str()?.to_string();
        if seen.contains(&id)
            || day("from").is_some_and(|d| to.today < d)
            || day("until").is_some_and(|d| to.today > d)
            || !has("platforms", platforms)
            || !has("languages", &[to.language, base])
            || a.get("minVersion").is_some()
            || a.get("maxVersion").is_some()
            || !build("minBuild", std::cmp::Ordering::Less)
            || !build("maxBuild", std::cmp::Ordering::Greater)
        {
            return None;
        }
        let mut lines = Vec::new();
        for b in a
            .get("body")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            match b.get("type").and_then(Value::as_str) {
                None => lines.extend(local(b)),
                Some("text" | "note") => lines.extend(b.get("text").and_then(local)),
                Some("list") => lines.extend(
                    b.get("items")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(local)
                        .map(|i| format!("• {i}")),
                ),
                _ => {}
            }
        }
        let button = a
            .get("buttons")
            .and_then(Value::as_array)
            .and_then(|b| b.first());
        Some(Announcement {
            title: local(a.get("title")?)?,
            body: lines.join("\n"),
            url: button
                .and_then(|b| b.get("url"))
                .and_then(Value::as_str)
                .filter(|u| u.starts_with("https://"))
                .map(String::from),
            button: button.and_then(|b| b.get("label")).and_then(local),
            id,
        })
    })
}

fn model_error(e: anyhow::Error) -> PrismError {
    let code = e.to_string();
    let (key, fix) = match code.as_str() {
        "hf:notFound" => ("No such model. Check its name.", Fix::None),
        "hf:needsToken" => (
            "This model needs an access token. Add yours in Settings › Advanced › AI models.",
            Fix::None,
        ),
        "hf:badToken" => (
            "Hugging Face didn't accept the access token. Check it in Settings › Advanced › AI models.",
            Fix::None,
        ),
        "hf:gated" => (
            "Accept the model's terms on its page first.",
            Fix::OpenBrowser,
        ),
        "hf:rateLimited" => (
            "Hugging Face asks to wait a moment. Try it again later.",
            Fix::Retry,
        ),
        "hf:server" => ("Hugging Face has a problem right now.", Fix::Retry),
        "hf:network" => (
            "Hugging Face can't be reached. Check the connection.",
            Fix::Retry,
        ),
        _ => return error_of(e),
    };
    PrismError::Failed {
        text: Text::new(key),
        detail: Some(code),
        fix,
    }
}

fn media_problem(p: pm::MediaProblem) -> Text {
    use pm::MediaProblem as P;
    Text::new(match p {
        P::Unreadable => "The file can't be read. It may be damaged.",
        P::Heic => "This HEIC photo can't be read.",
        P::NoAudio => "The video has no sound.",
        P::TooLong => "It's too long for this size.",
        P::AlreadySmall => "It's already small enough.",
        P::OverTarget => "It couldn't be made that small.",
        P::NoSpace => "There isn't enough space on this device.",
        P::Access => "Prism can't write into this folder.",
        P::Missing => "The file is gone.",
        P::NothingThere => "That part isn't in the file.",
        P::Encoder => "This device can't make this format.",
        P::Converter => "The video tools couldn't start. Restart Prism and try it again.",
        P::Failed => "It didn't work. Try it again.",
    })
}

// ----- records --------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Total {
    /// A day ("2026-12-23"), a site or a category's id.
    pub key: String,
    pub files: u64,
    pub bytes: u64,
}

impl From<prism_core::stats::Total> for Total {
    fn from(t: prism_core::stats::Total) -> Self {
        Self {
            key: t.key,
            files: t.files,
            bytes: t.bytes,
        }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Statistics {
    pub days: Vec<Total>,
    pub hosts: Vec<Total>,
    pub categories: Vec<Total>,
    pub total: Total,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum GrabScope {
    Site,
    Domain,
    Folder,
    Anywhere,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct GrabRequest {
    /// Runs a saved project again.
    pub project: Option<String>,
    pub url: String,
    pub depth: u32,
    pub scope: GrabScope,
    /// Empty = every file that isn't a web page.
    pub extensions: Vec<String>,
    /// Pictures, sounds and videos shown in the pages too.
    pub embedded: bool,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct GrabFile {
    pub url: String,
    pub file_name: String,
    pub size: Option<u64>,
    pub page: String,
    pub icon: String,
    pub tint: String,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct GrabProject {
    pub id: String,
    pub name: String,
    pub url: String,
    pub files: Vec<GrabFile>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum GrabUpdate {
    Page {
        url: String,
        pages: u32,
        queued: u32,
    },
    Found {
        file: GrabFile,
    },
    Finished {
        pages: u32,
        files: u32,
    },
}

fn grab_file(f: g::FoundFile) -> GrabFile {
    let (icon, tint) =
        crate::texts::file_visual(&f.file_name, prism_core::model::ItemKind::Http, "other");
    GrabFile {
        url: f.url,
        file_name: f.file_name,
        size: f.size,
        page: f.referer,
        icon: icon.into(),
        tint: tint.into(),
    }
}

fn grab_project(p: prism_core::model::GrabberProject) -> GrabProject {
    let files: Vec<g::FoundFile> = serde_json::from_value(p.results).unwrap_or_default();
    GrabProject {
        id: p.id,
        name: p.name,
        url: p
            .config
            .get("startUrl")
            .and_then(|u| u.as_str())
            .unwrap_or_default()
            .to_string(),
        files: files.into_iter().map(grab_file).collect(),
        updated_at: p.updated_at,
    }
}

pub(crate) fn grab_update(e: g::GrabberEvent) -> Option<GrabUpdate> {
    Some(match e {
        g::GrabberEvent::PageVisited {
            url, pages, queued, ..
        } => GrabUpdate::Page { url, pages, queued },
        g::GrabberEvent::FileFound { file } => GrabUpdate::Found {
            file: grab_file(file),
        },
        g::GrabberEvent::Finished { pages, files, .. } => GrabUpdate::Finished { pages, files },
        g::GrabberEvent::PageError { url, error } => {
            tracing::debug!("grabber: {}: {error}", crate::diag::redact(&url));
            return None;
        }
    })
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ModelHit {
    pub id: String,
    pub downloads: Option<u64>,
    pub likes: Option<u64>,
    pub task: Option<String>,
    pub gguf: bool,
    pub gated: bool,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ModelFile {
    pub path: String,
    pub size: u64,
    pub sha256: Option<String>,
    pub suggested: bool,
    pub on_disk: bool,
    pub listed: bool,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ModelVariant {
    pub label: String,
    pub files: Vec<String>,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Model {
    pub id: String,
    pub dataset: bool,
    pub revision: String,
    pub gated: bool,
    pub downloads: Option<u64>,
    pub likes: Option<u64>,
    pub task: Option<String>,
    pub page_url: String,
    pub folder: String,
    pub free_space: Option<u64>,
    pub files: Vec<ModelFile>,
    /// Versions of a GGUF model, smallest first.
    pub variants: Vec<ModelVariant>,
    pub variant: Option<String>,
    pub extras: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MediaFileKind {
    Image,
    Audio,
    Video,
    Other,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct MediaFile {
    pub path: String,
    pub name: String,
    pub size: u64,
    pub kind: MediaFileKind,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub duration: Option<f64>,
    pub targets: Vec<String>,
    pub problem: Option<Text>,
    /// For [`Prism::shrink_plan`].
    pub json: String,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ShrinkPlan {
    pub possible: bool,
    pub problem: Option<Text>,
    pub size: Option<u64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MediaJobState {
    Queued,
    Preparing,
    Running,
    Done,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct MediaJob {
    pub id: String,
    /// "convert", "shrink", "zip", "cut" or "gif".
    pub op: String,
    pub name: String,
    pub inputs: Vec<String>,
    pub output: Option<String>,
    pub state: MediaJobState,
    pub progress: Option<f64>,
    pub problem: Option<Text>,
    pub before: u64,
    pub after: Option<u64>,
    pub created_at: i64,
    /// Which try this is, from 1: a result over the limit is made again, smaller.
    #[uniffi(default = 1)]
    pub attempt: u32,
}

impl From<md::MediaJob> for MediaJob {
    fn from(j: md::MediaJob) -> Self {
        Self {
            id: j.id,
            op: match j.op {
                md::MediaOp::Convert { .. } => "convert",
                md::MediaOp::Shrink { .. } => "shrink",
                md::MediaOp::Zip => "zip",
                md::MediaOp::Cut { .. } => "cut",
                md::MediaOp::Gif { .. } => "gif",
            }
            .into(),
            name: j.name,
            inputs: j.inputs.iter().map(|p| path_text(p)).collect(),
            output: j.output.as_deref().map(path_text),
            state: match j.state {
                md::JobState::Queued => MediaJobState::Queued,
                md::JobState::Preparing => MediaJobState::Preparing,
                md::JobState::Running => MediaJobState::Running,
                md::JobState::Done => MediaJobState::Done,
                md::JobState::Failed => MediaJobState::Failed,
                md::JobState::Cancelled => MediaJobState::Cancelled,
            },
            progress: j.progress,
            problem: match (&j.op, j.problem) {
                (
                    md::MediaOp::Gif { .. }
                    | md::MediaOp::Convert {
                        target: pm::convert::Target::Gif,
                        ..
                    },
                    Some(pm::MediaProblem::TooLong),
                ) => Some(Text::new("GIF is for short clips: up to a minute.")),
                (_, p) => p.map(media_problem),
            },
            before: j.before,
            after: j.after,
            created_at: j.created_at,
            attempt: j.attempt,
        }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Announcement {
    pub id: String,
    pub title: String,
    pub body: String,
    pub url: Option<String>,
    pub button: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn news(feed: &serde_json::Value, os: Os, build: &str, language: &str) -> Vec<String> {
        let to = Reader {
            os,
            build,
            language,
            today: "2026-12-23",
        };
        let mut seen = Vec::new();
        while let Some(n) = next_news(feed, &seen, &to) {
            seen.push(n.id);
        }
        seen
    }

    /// The tenth byte of the date is inside a character.
    #[test]
    fn a_wrong_date_in_the_news_breaks_nothing() {
        let feed = serde_json::json!({"announcements": [
            {"id": "a", "title": "A", "from": "2026-12-2ž", "until": "příliš žluťoučký"},
        ]});
        assert_eq!(news(&feed, Os::Android, "7", "cs"), ["a"]);
    }

    /// "There is a newer beta": only on the system it is for, and only in older builds.
    #[test]
    fn news_can_be_for_one_system_and_older_builds() {
        let feed = serde_json::json!({"announcements": [
            {"id": "android", "title": "A", "platforms": ["android"], "maxBuild": 7},
            {"id": "ios", "title": "I", "platforms": ["ios"], "maxBuild": "20270104.2359"},
            {"id": "new", "title": "N", "platforms": ["android"], "minBuild": "8"},
            {"id": "both", "title": "B", "platforms": ["mobile"]},
            {"id": "pc", "title": "P", "platforms": ["windows", "macos", "linux"]},
            {"id": "desktop", "title": "D", "maxVersion": "1.4.4"},
            {"id": "wrong", "title": "W", "platforms": ["mobile"], "maxBuild": "soon"},
            {"id": "half", "title": "H", "platforms": ["mobile"], "maxBuild": 7.5},
        ]});
        assert_eq!(news(&feed, Os::Android, "6", "cs"), ["android", "both"]);
        assert_eq!(news(&feed, Os::Android, "7", "cs"), ["android", "both"]);
        assert_eq!(news(&feed, Os::Android, "8", "cs"), ["new", "both"]);
        assert_eq!(news(&feed, Os::Ios, "20261228.900", "cs"), ["ios", "both"]);
        assert_eq!(news(&feed, Os::Ios, "20270104.2359", "cs"), ["ios", "both"]);
        assert_eq!(news(&feed, Os::Ios, "20270105.1", "cs"), ["both"]);
        // An app that doesn't say its build isn't told about builds.
        assert_eq!(news(&feed, Os::Ios, "", "cs"), ["both"]);
        // The desktop has no builds; it goes by the platforms alone (see announcements.ts).
    }

    #[test]
    fn news_can_be_for_some_languages() {
        let feed = serde_json::json!({"announcements": [
            {"id": "zh", "title": {"zh": "你好", "en": "Hello"}, "languages": ["zh"]},
            {"id": "es", "title": "x", "languages": ["es", "id"]},
        ]});
        assert_eq!(news(&feed, Os::Android, "7", "zh"), ["zh"]);
        assert_eq!(news(&feed, Os::Android, "7", "zh-TW"), ["zh"]);
        assert_eq!(news(&feed, Os::Android, "7", "id"), ["es"]);
        assert!(news(&feed, Os::Android, "7", "cs").is_empty());
    }

    #[test]
    fn a_list_from_a_computer_leaves_its_folders_there() {
        let list = r#"{"items": [
            {"url": "https://a.cz/1", "saveDir": "C:\\Users\\jan\\Downloads"},
            {"url": "https://a.cz/2", "saveDir": "/phone/Prism/Video"},
            {"url": "https://a.cz/3", "saveDir": "/phone/Prism/../data"},
            {"url": "https://a.cz/4"}, 5
        ]}"#;
        let v: serde_json::Value =
            serde_json::from_str(&own_folders(list, "/phone/Prism")).unwrap();
        let dir = |n: usize| v["items"][n]["saveDir"].as_str();
        assert_eq!(
            (dir(0), dir(1), dir(2)),
            (None, Some("/phone/Prism/Video"), None)
        );
        assert_eq!(own_folders("https://a.cz/1", "/x"), "https://a.cz/1");
    }

    #[test]
    fn a_computers_browser_and_sounds_stay_on_it() {
        let here = tempfile::NamedTempFile::new().unwrap();
        let mut v = serde_json::json!({
            "video": {"cookiesFromBrowser": "firefox", "autoUpdate": true, "preferredHeight": 720},
            "sounds": {"completeSound": "custom", "customComplete": "C:\\sounds\\a.wav",
                "customFailed": here.path()},
        });
        computers_own(&mut v);
        assert_eq!(v["video"]["cookiesFromBrowser"], "");
        assert_eq!(v["video"]["autoUpdate"], false);
        assert_eq!(v["video"]["preferredHeight"], 720);
        assert_eq!(v["sounds"]["completeSound"], "classic");
        assert_eq!(v["sounds"]["customComplete"], "");
        assert_eq!(v["sounds"]["customFailed"], serde_json::json!(here.path()));
    }

    #[test]
    fn news_is_shown_once_and_to_the_right_people() {
        let feed = serde_json::json!({"announcements": [
            {"id": "win", "title": "Windows", "platforms": ["windows"]},
            {"id": "old", "title": "Old", "until": "2020-01-01"},
            {"id": "a", "title": {"en": "Hello", "cs": "Ahoj"},
             "body": [{"cs": "Text"}, {"type": "list", "items": ["x"]}],
             "buttons": [{"label": "Go", "url": "javascript:1"}]},
        ]});
        let to = Reader {
            os: Os::Ios,
            build: "7",
            language: "cs",
            today: "2026-12-23",
        };
        let n = next_news(&feed, &[], &to).unwrap();
        assert_eq!((n.id.as_str(), n.title.as_str()), ("a", "Ahoj"));
        assert_eq!(n.body, "Text\n• x");
        assert_eq!(n.url, None);
        assert_eq!(next_news(&feed, &["a".into()], &to), None);
    }
}
