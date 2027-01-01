//! Videos and torrents: what they offer and what the user picked.

use crate::share::torrent_name;
use crate::types::*;
use crate::{Prism, error_of, fail, texts};
use prism_core::manager::{StartMode, VideoDecision, VideoEntry};
use prism_core::model::DownloadItem;
use prism_torrent::{TorrentMeta, TorrentSource};
use prism_video::{Choice, Probe};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// Reading a video page. The first one after a start also loads the tools, and YouTube's may need
/// two questions: the quick one alone has 45 seconds.
pub(crate) const PAGE_LIMIT: Duration = Duration::from_secs(120);
/// Asking peers for what a magnet contains.
const MAGNET_LIMIT: Duration = Duration::from_secs(90);
/// No `.torrent` is bigger.
const TORRENT_FILE: u64 = 16 << 20;

/// Torrents shown in open sheets, newest last.
#[derive(Default)]
pub(crate) struct Offers(VecDeque<(String, TorrentSource, TorrentMeta)>);

impl Offers {
    fn put(&mut self, source: TorrentSource, meta: TorrentMeta) -> String {
        let id = uuid::Uuid::new_v4().to_string();
        self.0.push_back((id.clone(), source, meta));
        while self.0.len() > 8 {
            self.0.pop_front();
        }
        id
    }

    /// The offer stays until its torrent is in the list: an answer that can't be used, or a full
    /// disk, doesn't cost another round of asking the peers.
    fn get(&self, id: &str) -> Option<(TorrentSource, TorrentMeta)> {
        let o = self.0.iter().find(|o| o.0 == id)?;
        Some((o.1.clone(), o.2.clone()))
    }

    fn remove(&mut self, id: &str) {
        self.0.retain(|o| o.0 != id);
    }
}

/// A `.torrent` file. Another app can send anything under that name: a file of several GB must
/// not end the app for memory.
fn torrent_file(path: &std::path::Path) -> Result<Vec<u8>, PrismError> {
    use std::io::Read;
    let wrong = || fail("This isn't a torrent file.", Fix::None);
    let m = std::fs::metadata(path).map_err(error_of)?;
    // Reading a pipe could wait for ever.
    if !m.is_file() || m.len() > TORRENT_FILE {
        return Err(wrong());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(TORRENT_FILE + 1).read_to_end(&mut bytes))
        .map_err(error_of)?;
    if bytes.len() as u64 > TORRENT_FILE {
        return Err(wrong());
    }
    Ok(bytes)
}

fn quality(c: &Choice) -> Quality {
    let audio = c.height.is_none() && (c.audio_format.is_some() || c.id.starts_with('a'));
    Quality {
        id: c.id.clone(),
        audio,
        label: c.label.clone(),
        sub_label: c.sub_label.clone(),
        height: c.height,
        fps: c.fps,
        hdr: c.hdr,
        size: c.est_size,
        audio_format: c
            .audio_format
            .and_then(|f| serde_json::to_value(f).ok())
            .and_then(|v| v.as_str().map(String::from)),
        audio_lang: c.audio_lang.clone(),
        json: serde_json::to_string(c).unwrap_or_default(),
    }
}

/// The choice "at most `height`": the best that fits, else the smallest there is.
fn pick(choices: &[Choice], height: u32) -> Option<&Choice> {
    let videos = || choices.iter().filter(|c| c.height.is_some());
    if height == 0 {
        return videos().max_by_key(|c| c.height);
    }
    videos()
        .filter(|c| c.height.is_some_and(|h| h <= height))
        .max_by_key(|c| (c.height, !c.hdr))
        .or_else(|| videos().min_by_key(|c| c.height))
}

fn offer(page_url: &str, probe: Probe, preferred_height: u32) -> VideoOffer {
    match probe {
        Probe::Video(v) => VideoOffer {
            page_url: page_url.into(),
            preferred: pick(&v.choices, preferred_height)
                .or(v.choices.first())
                .map(|c| c.id.clone()),
            qualities: v.choices.iter().map(quality).collect(),
            title: v.title,
            author: v.channel.or(v.uploader),
            thumbnail: v.thumbnail,
            duration: v.duration,
            live: v.is_live,
            drm: v.has_drm,
            subtitles: v
                .subtitles
                .into_iter()
                .map(|s| {
                    let best = ["vtt", "srt", "srv3", "json3"]
                        .iter()
                        .find_map(|e| s.formats.iter().find(|f| f.ext == *e))
                        .or(s.formats.first());
                    SubtitleOffer {
                        url: best.map(|f| f.url.clone()),
                        ext: best.map(|f| f.ext.clone()),
                        lang: s.lang,
                        name: s.name,
                        auto: s.auto,
                    }
                })
                .collect(),
            chapters: v
                .chapters
                .into_iter()
                .map(|c| Chapter {
                    start: c.start,
                    end: c.end,
                    title: c.title,
                })
                .collect(),
            audio_languages: v.audio_languages,
            playlist: Vec::new(),
        },
        Probe::Playlist(p) => VideoOffer {
            page_url: page_url.into(),
            title: p.title.unwrap_or_else(|| "Playlist".into()),
            author: p.uploader,
            thumbnail: p.entries.first().and_then(|e| e.thumbnail.clone()),
            duration: None,
            live: false,
            drm: false,
            qualities: Vec::new(),
            preferred: None,
            subtitles: Vec::new(),
            chapters: Vec::new(),
            audio_languages: Vec::new(),
            playlist: p
                .entries
                .into_iter()
                .enumerate()
                .map(|(i, e)| PlaylistVideo {
                    url: e.url,
                    title: e.title,
                    duration: e.duration,
                    thumbnail: e.thumbnail,
                    index: i as u32 + 1,
                })
                .collect(),
        },
    }
}

/// The options the sheet changed; what isn't here follows the settings.
fn options(a: &VideoAnswer) -> serde_json::Value {
    let sponsors = a.sponsorblock.map(sponsor_options);
    let mut o = serde_json::Map::new();
    let mut put = |k: &str, v: Option<serde_json::Value>| {
        if let Some(v) = v {
            o.insert(k.into(), v);
        }
    };
    put("container", a.container.clone().map(Into::into));
    put("audioFormat", a.audio_format.map(|f| f.code().into()));
    put("embedSubtitles", a.embed_subtitles.map(Into::into));
    put("writeSubtitles", a.write_subtitles.map(Into::into));
    put("autoSubtitles", a.auto_subtitles.map(Into::into));
    put(
        "subLangs",
        (!a.subtitle_langs.is_empty()).then(|| serde_json::json!(a.subtitle_langs)),
    );
    put("sponsorblock", sponsors);
    serde_json::Value::Object(o)
}

/// The parts themselves are the same as with the switch in Settings.
fn sponsor_options(s: SponsorParts) -> serde_json::Value {
    serde_json::json!({"mode": match s {
        SponsorParts::Keep => "off",
        SponsorParts::Mark => "mark",
        SponsorParts::Remove => "remove",
    }})
}

/// A quality picked before the page was read: "1080p" for a whole playlist, "audio only".
fn wanted(a: &VideoAnswer) -> serde_json::Value {
    if a.audio {
        let format = a.audio_format.map(AudioFormat::code);
        return serde_json::json!({
            "id": "audio", "kind": "audio", "audioFormat": format, "label": "Audio",
        });
    }
    match a.height {
        Some(h) if h > 0 => serde_json::json!({
            "id": format!("v{h}p"), "kind": "video", "height": h, "label": format!("{h}p"),
        }),
        _ => serde_json::Value::Null,
    }
}

fn session_json(s: &WebSession) -> serde_json::Value {
    serde_json::json!({"cookies": s.cookies, "userAgent": s.user_agent, "referer": s.referer})
}

fn torrent_files(meta: &TorrentMeta, picked: Option<&[usize]>) -> Vec<TorrentFile> {
    meta.files
        .iter()
        .map(|f| {
            let path = f.path.to_string();
            let name = path.rsplit('/').next().unwrap_or(&path).to_string();
            let (icon, tint) =
                texts::file_visual(&name, prism_core::model::ItemKind::Http, "other");
            TorrentFile {
                index: f.index as u32,
                size: f.size,
                picked: picked.is_none_or(|p| p.contains(&f.index)),
                icon: icon.into(),
                tint: tint.into(),
                path,
            }
        })
        .collect()
}

impl Prism {
    /// The download of the torrent with this hash.
    pub(crate) fn listed_torrent(&self, hash: &str) -> Option<String> {
        self.core.listed_torrent(hash).or_else(|| {
            // The core notes the hash once a download starts.
            let source = |i: &DownloadItem| -> Option<TorrentSource> {
                let request = i.request.as_ref().filter(|r| r.get("infoHash").is_none())?;
                serde_json::from_value(request.get("source")?.clone()).ok()
            };
            let mut items = self.core.bootstrap_items().into_iter();
            items
                .find(|i| {
                    let own = source(i).filter(|_| !i.trashed).and_then(|s| s.info_hash());
                    own.is_some_and(|h| h.eq_ignore_ascii_case(hash))
                })
                .map(|i| i.id)
        })
    }

    /// The same by a link. Links to one torrent can differ, the hash in a magnet doesn't.
    fn listed_link(&self, link: &str) -> Option<String> {
        self.core.already_listed(link).or_else(|| {
            let hash = TorrentSource::Url(link.into()).info_hash()?;
            self.listed_torrent(&hash)
        })
    }
}

#[uniffi::export]
impl Prism {
    /// Reads a video page: qualities, subtitles, chapters, or a playlist's videos.
    pub async fn video_open(
        self: Arc<Self>,
        page_url: String,
        session: Option<WebSession>,
    ) -> Result<VideoOffer, PrismError> {
        let me = self.clone();
        self.run(async move {
            // Only a page of Prism Browser brings one.
            let browser = session.is_some();
            let s = session
                .map(|s| me.allowed_session(&page_url, s))
                .unwrap_or_default();
            let ctx = prism_video::RequestContext {
                cookies: s.cookies,
                user_agent: s.user_agent,
                referer: s.referer,
                want_playlist: crate::share::is_playlist(&page_url),
                ..Default::default()
            };
            let probe = tokio::time::timeout(PAGE_LIMIT, me.core.probe_video(&page_url, ctx))
                .await
                .map_err(|_| fail("The page didn't answer in time.", Fix::Retry))?
                .map_err(|e| {
                    let e = error_of(e);
                    if browser {
                        crate::sites::in_browser(e)
                    } else {
                        e
                    }
                })?;
            let probe: Probe = serde_json::from_value(probe).map_err(error_of)?;
            Ok(offer(
                &page_url,
                probe,
                me.core.settings().video.preferred_height,
            ))
        })
        .await
    }

    pub async fn video_add(self: Arc<Self>, answer: VideoAnswer) -> Result<Vec<Item>, PrismError> {
        let me = self.clone();
        self.change(async move {
            let page = answer.page_url.clone();
            let over_mobile = by_panel(answer.over_mobile, answer.wifi_only);
            let choice = match &answer.quality {
                Some(json) => serde_json::from_str(json).map_err(error_of)?,
                None => wanted(&answer),
            };
            let options = options(&answer);
            let was = answer.replaces.as_ref().and_then(|old| me.core.item(old));
            let was_private = was
                .as_ref()
                .is_some_and(prism_core::manager::Core::is_private);
            let session = answer
                .session
                .clone()
                // What came from a private tab is never asked for with an ordinary tab's sign-in.
                .filter(|s| s.private || !was_private)
                .map(|s| me.allowed_session(&answer.page_url, s));
            let section = match (answer.part_start, answer.part_end) {
                (None, None) => None,
                (a, b) => Some(prism_video::Section {
                    start: a.unwrap_or(0.0).max(0.0),
                    end: b.or(answer.duration).unwrap_or(f64::MAX),
                }),
            };
            if section.is_some_and(|s| s.end <= s.start) {
                return Err(fail("The end must be after the start.", Fix::None));
            }
            let decision = VideoDecision {
                item_id: None,
                capture_id: String::new(),
                page_url: answer.page_url,
                choice,
                options,
                save_dir: answer
                    .save_dir
                    .filter(|d| !d.trim().is_empty())
                    .map(PathBuf::from),
                title: answer.title,
                thumbnail: answer.thumbnail,
                duration: answer.duration,
                entries: answer
                    .playlist
                    .into_iter()
                    .map(|v| VideoEntry {
                        url: v.url,
                        title: v.title,
                        index: Some(v.index),
                    })
                    .collect(),
                mode: answer.start.into(),
                context: session.as_ref().map(session_json),
                one_at_a_time: answer.one_at_a_time,
                playlist_folder: answer.playlist_folder,
                section,
                file_name: answer.file_name,
                conflict: answer.conflict.map(Into::into),
                open_when_finished: None,
                wifi_only: answer.wifi_only,
                over_mobile,
                replaces: None,
            };
            let private = was_private || session.is_some_and(|s| s.private);
            let added = match &answer.replaces {
                Some(old) => me.core.replace_video(old, decision).await,
                None => me.core.confirm_video(decision),
            };
            let added = added.map_err(error_of)?;
            me.forget_pages(private, added.iter().map(|i| &i.id));
            me.shares_answered(None, &[page]);
            me.chosen_in_a_panel(over_mobile);
            me.review_holds();
            Ok(me.views(&added))
        })
        .await
    }

    /// Whether the folder already has a video of that name.
    pub fn video_file_exists(
        &self,
        save_dir: Option<String>,
        file_name: String,
        audio: bool,
    ) -> bool {
        self.core
            .video_file_exists(save_dir.map(PathBuf::from), &file_name, audio)
    }

    // ----- torrents ---------------------------------------------------------------------------

    /// What a magnet, a link to a `.torrent` or a `.torrent` file (its path) contains.
    pub async fn torrent_open(self: Arc<Self>, source: String) -> Result<TorrentOffer, PrismError> {
        let me = self.clone();
        self.run(async move {
            let src = if source.starts_with("file:") || std::path::Path::new(&source).is_absolute() {
                let path = PathBuf::from(source.trim_start_matches("file://"));
                TorrentSource::File(me.blocking(move || torrent_file(&path)).await?)
            } else {
                TorrentSource::Url(source)
            };
            let meta = tokio::time::timeout(MAGNET_LIMIT, me.core.inspect_torrent(src.clone()))
                .await
                .map_err(|_| {
                    fail(
                        "Nobody with this torrent answered. Try it later, or download it anyway: Prism keeps looking.",
                        Fix::Retry,
                    )
                })?
                .map_err(error_of)?;
            let already = match &src {
                TorrentSource::Url(u) => me.listed_link(u),
                TorrentSource::File(_) => None,
            }
            .or_else(|| me.listed_torrent(&meta.info_hash));
            Ok(TorrentOffer {
                name: meta.name.clone(),
                size: meta.total_size,
                files: torrent_files(&meta, None),
                already,
                free_space: prism_core::platform::available_space(&me.torrent_dir()),
                id: me.offers.lock().put(src, meta),
            })
        })
        .await
    }

    /// `over_mobile`: the panel offered "Download over mobile data" and that was tapped. It counts
    /// more than "Torrents only on Wi-Fi".
    #[uniffi::method(default(over_mobile = false))]
    pub async fn torrent_add(
        self: Arc<Self>,
        offer_id: String,
        picked: Vec<u32>,
        save_dir: Option<String>,
        start: Start,
        wifi_only: Option<bool>,
        over_mobile: bool,
    ) -> Result<Item, PrismError> {
        let me = self.clone();
        self.change(async move {
            let over_mobile = by_panel(over_mobile, wifi_only);
            let picked: Vec<usize> = picked.into_iter().map(|i| i as usize).collect();
            if picked.is_empty() {
                return Err(fail("Pick at least one file.", Fix::None));
            }
            // Held until it is in the list: a second tap finds it there.
            let mut offers = me.offers.lock();
            let (source, meta) = offers
                .get(&offer_id)
                .ok_or_else(|| fail("Open the torrent again.", Fix::Retry))?;
            // Two downloads of one torrent share its files: deleting one would take the other's.
            if me.listed_torrent(&meta.info_hash).is_some() {
                return Err(fail("This torrent is already in the list.", Fix::None));
            }
            let shared = match &source {
                TorrentSource::Url(u) => Some(u.clone()),
                TorrentSource::File(_) => None,
            };
            let size = meta
                .files
                .iter()
                .filter(|f| picked.contains(&f.index))
                .fold(0u64, |sum, f| sum.saturating_add(f.size));
            let only = (picked.len() < meta.files.len()).then_some(picked);
            let dir = save_dir.filter(|d| !d.trim().is_empty());
            let dir = dir.map(PathBuf::from);
            let (name, size) = (meta.name, Some(size));
            // Not a byte before it is known that it must not use mobile data, and no question about
            // one that may.
            let told = over_mobile || wifi_only == Some(true);
            let first = match told {
                true => StartMode::Later,
                false => start.clone().into(),
            };
            let mut added = me
                .core
                .add_torrent(source, name, size, only, dir, None, first)
                .map_err(error_of)?;
            if let Some(on) = wifi_only {
                added = me.keep_to_wifi(&added.id, on)?;
            }
            if told {
                let ids = [added.id.clone()];
                if over_mobile {
                    me.core.choose_metered(&ids);
                }
                match start {
                    Start::Now => me.core.start_items(&ids),
                    Start::Queue { id } => me.core.assign_to_queue(&ids, Some(id)),
                    Start::Later => {}
                }
            }
            offers.remove(&offer_id);
            drop(offers);
            me.shares_answered(None, shared.as_slice());
            me.chosen_in_a_panel(over_mobile);
            me.review_holds();
            me.views(&[added])
                .into_iter()
                .next()
                .ok_or_else(|| fail("Something went wrong. Try it again.", Fix::Retry))
        })
        .await
    }

    /// Adds a magnet before anyone answered what's in it. One that is in the list goes on there.
    /// `over_mobile`: as in [`Prism::torrent_add`].
    #[uniffi::method(default(over_mobile = false))]
    pub fn torrent_add_blind(&self, source: String, over_mobile: bool) -> Result<Item, PrismError> {
        let _in = self.enter();
        let one = self.offers.lock();
        let start = |id: &String| {
            let ids = std::slice::from_ref(id);
            self.wanted_now(ids);
            if over_mobile {
                self.core.choose_metered(ids);
                self.chosen_in_a_panel(true);
            }
            self.core.start_items(ids);
            self.review_holds();
        };
        if let Some(id) = self.listed_link(&source) {
            start(&id);
            if let Some(item) = self.item_view(&id) {
                self.shares_answered(None, &[source]);
                return Ok(item);
            }
        }
        let name = torrent_name(&source);
        let shared = source.clone();
        let added = self
            .core
            .add_torrent(
                TorrentSource::Url(source),
                name,
                None,
                None,
                None,
                None,
                match over_mobile {
                    true => StartMode::Later,
                    false => StartMode::Now,
                },
            )
            .map_err(error_of)?;
        if over_mobile {
            start(&added.id);
        }
        drop(one);
        self.shares_answered(None, &[shared]);
        Ok(self.views(&[added]).remove(0))
    }

    /// The files of a torrent in the list, with the ones it downloads picked.
    pub async fn torrent_files(
        self: Arc<Self>,
        id: String,
    ) -> Result<Vec<TorrentFile>, PrismError> {
        let me = self.clone();
        self.run(async move {
            let (meta, picked) = tokio::time::timeout(MAGNET_LIMIT, me.core.torrent_files(&id))
                .await
                .map_err(|_| fail("Nobody with this torrent answered yet.", Fix::Retry))?
                .map_err(error_of)?;
            Ok(torrent_files(&meta, Some(&picked)))
        })
        .await
    }

    pub async fn set_torrent_files(
        self: Arc<Self>,
        id: String,
        picked: Vec<u32>,
    ) -> Result<(), PrismError> {
        let me = self.clone();
        self.change(async move {
            me.core
                .set_torrent_files(&id, picked.into_iter().map(|i| i as usize).collect())
                .await
                .map_err(error_of)
        })
        .await
    }

    pub async fn start_seeding(self: Arc<Self>, id: String) -> Result<(), PrismError> {
        let me = self.clone();
        self.change(async move { me.core.start_seeding(&id).await.map_err(error_of) })
            .await
    }

    pub async fn stop_seeding(self: Arc<Self>, id: String) -> Result<(), PrismError> {
        let me = self.clone();
        self.change(async move {
            me.core.stop_seeding(&id).await;
            Ok(())
        })
        .await
    }
}

impl Prism {
    fn torrent_dir(&self) -> PathBuf {
        let s = self.core.settings();
        let own = s.connection.torrent_folder.trim();
        if own.is_empty() {
            s.downloads.default_dir
        } else {
            PathBuf::from(own)
        }
    }

    /// The sign-in of a page goes with a download only as Settings › File types & capture say.
    pub(crate) fn allowed_session(&self, url: &str, s: WebSession) -> WebSession {
        if self
            .core
            .session_allowed(&[Some(url.to_string()), s.referer.clone()])
        {
            s
        } else {
            WebSession { cookies: None, ..s }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choice(h: u32) -> Choice {
        Choice {
            id: format!("v{h}p"),
            height: Some(h),
            ..Default::default()
        }
    }

    /// 8 GB under the name of a torrent: refused before anything of it is read.
    #[test]
    fn a_huge_file_is_no_torrent() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.torrent");
        std::fs::write(&p, b"d4:infoe").unwrap();
        assert_eq!(torrent_file(&p).unwrap(), b"d4:infoe");
        let f = std::fs::File::create(&p).unwrap();
        if f.set_len(8 << 30).is_ok() {
            let start = std::time::Instant::now();
            assert!(torrent_file(&p).is_err());
            assert!(start.elapsed() < Duration::from_secs(2));
        }
        assert!(torrent_file(dir.path()).is_err());
    }

    /// The tools' own options take what the sheet chose, with their usual kinds of parts.
    #[test]
    fn sponsored_parts_of_one_video() {
        use prism_video::{SponsorBlockMode as M, SponsorBlockOptions as O};
        for (s, mode) in [
            (SponsorParts::Keep, M::Off),
            (SponsorParts::Mark, M::Mark),
            (SponsorParts::Remove, M::Remove),
        ] {
            let read: O = serde_json::from_value(sponsor_options(s)).unwrap();
            assert_eq!(
                read,
                O {
                    mode,
                    ..O::default()
                }
            );
        }
    }

    #[test]
    fn the_preferred_quality_is_the_best_that_fits() {
        let c = [choice(2160), choice(1080), choice(480)];
        let id = |h| pick(&c, h).map(|c| c.height.unwrap_or(0));
        assert_eq!(id(0), Some(2160));
        assert_eq!(id(1080), Some(1080));
        assert_eq!(id(720), Some(480));
        assert_eq!(id(240), Some(480), "nothing that small: the smallest");
        assert_eq!(pick(&[], 1080), None);
    }
}
