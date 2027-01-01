//! The online part: asks YouTube the way its own public web pages do, without an account and
//! without saying who asks.

use crate::error::{Result, TubeError};
use crate::json::{at, find};
use crate::link::{self, Target};
use crate::model::*;
use crate::next::Next;
use crate::parse::{self, Context, comments, music, pages, video};
use crate::{feed, net, params, sponsorblock};
use futures_util::{StreamExt, stream};
use parking_lot::Mutex;
use reqwest::header::{ACCEPT_LANGUAGE, CONTENT_TYPE, ORIGIN, USER_AGENT};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;
use url::Url;

/// A plain desktop browser, the same for everyone who uses Prism.
const BROWSER: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/141.0.0.0 Safari/537.36";

/// Channels of a feed asked at once.
const FEED_AT_ONCE: usize = 6;
/// Full pages asked at once.
pub(crate) const PAGES_AT_ONCE: usize = 3;
/// How long the answer for one channel of the feed is good for.
const FEED_KEPT: Duration = Duration::from_secs(10 * 60);
const RELATED_KEPT: Duration = Duration::from_secs(60 * 60);
/// Answers remembered at once. A channel of the feed takes about 15 KB.
const FEEDS_KEPT: usize = 500;
const RELATED_LISTS_KEPT: usize = 30;
/// Lost answers in one feed after which asking on makes no sense, each may have taken 20 seconds.
const FEED_LOST: usize = 4 * FEED_AT_ONCE;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientConfig {
    /// For titles, dates and counts: "cs", "en", "zh-TW".
    pub language: String,
    /// The country for search, charts and live pages: "CZ".
    pub region: String,
}

impl Default for ClientConfig {
    fn default() -> Self {
        Self {
            language: "en".into(),
            region: "US".into(),
        }
    }
}

/// The two web sites, each with its own name and version in every request.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Site {
    YouTube,
    Music,
}

impl Site {
    fn address(self) -> &'static str {
        match self {
            Site::YouTube => "https://www.youtube.com",
            Site::Music => "https://music.youtube.com",
        }
    }

    /// Name, number and version. YouTube accepts versions that are years old.
    fn identity(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Site::YouTube => ("WEB", "1", "2.20261216.01.00"),
            Site::Music => ("WEB_REMIX", "67", "1.20261216.01.00"),
        }
    }
}

struct Kept {
    videos: Vec<VideoItem>,
    details: bool,
    /// By the clock: the other time stands still while a phone sleeps, and in the morning the
    /// feed from the evening would pass for a new one.
    at: i64,
}

impl Kept {
    fn is_fresh(&self, time: Duration) -> bool {
        // A clock that was set back makes every answer an old one.
        u128::try_from(crate::now_ms() - self.at).is_ok_and(|ago| ago < time.as_millis())
    }
}

/// Remembers an answer and forgets those too old to be used, or the oldest ones when there are
/// too many.
fn keep(kept: &Mutex<HashMap<String, Kept>>, id: &str, new: Kept, time: Duration, most: usize) {
    let mut kept = kept.lock();
    kept.remove(id);
    kept.retain(|_, k| k.is_fresh(time));
    while kept.len() >= most {
        let oldest = kept.iter().min_by_key(|(_, k)| k.at);
        let Some(oldest) = oldest.map(|(id, _)| id.clone()) else {
            break;
        };
        kept.remove(&oldest);
    }
    kept.insert(id.to_string(), new);
}

/// Whether asking about the rest makes sense. One video or address can have a trouble of its own;
/// several in a row mean that the network or YouTube has it.
pub(crate) fn is_over(e: &TubeError, in_a_row: usize) -> bool {
    // Asking on would make a block longer.
    matches!(e, TubeError::Blocked | TubeError::Offline) || in_a_row >= PAGES_AT_ONCE
}

/// Answers of one feed that never came.
#[derive(Default)]
struct Lost {
    all: usize,
    in_a_row: usize,
}

impl Lost {
    /// Counts the next answer. True when asking on makes no sense: the network went silent, also
    /// in the middle, and hundreds of channels would wait for nothing.
    fn is_enough(&mut self, error: Option<&TubeError>) -> bool {
        match error {
            None => self.in_a_row = 0,
            Some(TubeError::Offline | TubeError::Timeout) => {
                self.all += 1;
                self.in_a_row += 1;
            }
            // The server did answer, only not well.
            Some(_) => {}
        }
        self.in_a_row >= FEED_AT_ONCE || self.all >= FEED_LOST
    }
}

/// Cheap to clone, clones share what they remember.
#[derive(Clone)]
pub struct Client {
    http: reqwest::Client,
    language: Arc<str>,
    region: Arc<str>,
    feeds: Arc<Mutex<HashMap<String, Kept>>>,
    related: Arc<Mutex<HashMap<String, Kept>>>,
    /// A server that plays YouTube, and how long it's waited for.
    #[cfg(test)]
    pub(crate) stand_in: Option<(String, Duration)>,
}

impl Client {
    /// `http` brings the proxy and other network settings of the app. [`crate::http_builder`] is
    /// the best start for one.
    pub fn new(http: reqwest::Client, config: ClientConfig) -> Self {
        let (language, region) = tidy(&config);
        Self {
            http,
            language: language.into(),
            region: region.into(),
            feeds: Arc::default(),
            related: Arc::default(),
            #[cfg(test)]
            stand_in: None,
        }
    }

    /// The same client for another language or region.
    pub fn with_config(&self, config: ClientConfig) -> Self {
        Self::new(self.http.clone(), config)
    }

    // ----- search ---------------------------------------------------------------------------

    pub async fn search(&self, query: &str, filter: &SearchFilter) -> Result<SearchPage> {
        let query = query.trim();
        if query.is_empty() {
            return Ok(SearchPage::default());
        }
        let mut body = fields([("query", query)]);
        if let Some(params) = params::search(filter) {
            body.insert("params".into(), params.into());
        }
        let v = self.ask(Site::YouTube, "search", body).await?;
        let page = pages::search(&v, false, self.context());
        self.or_changed(page, &v)
    }

    /// Songs, albums, artists and playlists of YouTube Music.
    pub async fn music_search(&self, query: &str, kind: MusicKind) -> Result<SearchPage> {
        let query = query.trim();
        if query.is_empty() {
            return Ok(SearchPage::default());
        }
        let mut body = fields([("query", query)]);
        if let Some(params) = params::music(kind) {
            body.insert("params".into(), params.into());
        }
        let v = self.ask(Site::Music, "search", body).await?;
        let page = pages::search(&v, true, self.context());
        self.or_changed(page, &v)
    }

    /// No results are fine, a page without anything known in it is not.
    fn or_changed(&self, page: SearchPage, v: &Value) -> Result<SearchPage> {
        if page.items.is_empty() && v.get("contents").is_none() {
            return Err(TubeError::Changed);
        }
        Ok(page)
    }

    /// What people search for, starting like `text`.
    pub async fn suggestions(&self, text: &str) -> Result<Vec<String>> {
        let text = text.trim();
        if text.is_empty() {
            return Ok(Vec::new());
        }
        let url = Url::parse_with_params(
            "https://suggestqueries-clients6.youtube.com/complete/search",
            [
                ("client", "youtube"),
                ("ds", "yt"),
                ("xhr", "t"),
                ("hl", &self.language),
                ("gl", &self.region),
                ("q", text),
            ],
        )
        .map_err(|_| TubeError::Changed)?;
        // ["blen", [["blender", 0, [512]], …], …]
        let v = self.get_json(url, net::SMALL).await?;
        let list = v
            .get(1)
            .and_then(Value::as_array)
            .ok_or(TubeError::Changed)?;
        Ok(list
            .iter()
            .filter_map(|s| s.as_str().or_else(|| s.get(0)?.as_str()))
            .map(str::to_string)
            .collect())
    }

    // ----- videos ---------------------------------------------------------------------------

    pub async fn video(&self, id: &str) -> Result<VideoPage> {
        if !link::is_video_id(id) {
            return Err(TubeError::NotFound);
        }
        let ask = fields([("videoId", id)]);
        // The reason why a video doesn't play has to be in English to be understood here.
        let (next, player) = tokio::join!(
            self.ask(Site::YouTube, "next", ask.clone()),
            self.ask_in("en", Site::YouTube, "player", ask.clone()),
        );
        let next = next?;
        let details = player.as_ref().unwrap_or(&Value::Null);
        if let Some(page) = video::page(&next, details, id, self.context()) {
            return Ok(page);
        }
        let player = player?;
        Err(match video::playability(&player) {
            (Playability::Private, _) => TubeError::Private,
            (Playability::AgeRestricted, _) => TubeError::AgeRestricted,
            (Playability::Blocked, _) => TubeError::Blocked,
            (Playability::Unavailable, Some(reason)) => {
                let plain = reason.to_lowercase();
                if plain == "video unavailable" || plain == "this video is unavailable" {
                    return Err(TubeError::NotFound);
                }
                // Once more in the language of the person who will read it.
                let own = match self.ask(Site::YouTube, "player", ask).await {
                    Ok(v) => video::playability(&v).1,
                    Err(_) => None,
                };
                TubeError::Unavailable {
                    reason: own.unwrap_or(reason),
                }
            }
            _ => TubeError::Changed,
        })
    }

    /// Titles, channels and durations for videos known only by their ids (imported playlists).
    /// When YouTube stops answering, what it said until then is there all the same.
    pub async fn video_details(&self, ids: Vec<String>) -> VideoDetails {
        let asked = stream::iter(ids.into_iter().filter(|id| link::is_video_id(id)))
            .map(|id| async move {
                let answer = self.brief(&id).await;
                (id, answer)
            })
            .buffered(PAGES_AT_ONCE);
        let mut asked = std::pin::pin!(asked);
        let mut details = VideoDetails::default();
        let mut in_a_row = 0;
        while let Some((id, answer)) = asked.next().await {
            in_a_row = if answer.is_err() { in_a_row + 1 } else { 0 };
            match answer {
                Ok(Some(video)) => details.found.push(video),
                Ok(None) => details.missing.push(id),
                Err(e) => {
                    details.stopped = is_over(&e, in_a_row).then(|| e.clone());
                    details.lost.push((id, e));
                    if details.stopped.is_some() {
                        break;
                    }
                }
            }
        }
        details
    }

    /// None when YouTube has nothing about the video.
    async fn brief(&self, id: &str) -> Result<Option<VideoItem>> {
        let ask = fields([("videoId", id)]);
        let v = self.ask(Site::YouTube, "player", ask.clone()).await?;
        if let Some(video) = video::brief(&v).filter(|v| v.id == id) {
            return Ok(Some(video));
        }
        let mut why = video::playability(&v).0;
        // A private video and a check for robots differ only in the words of the reason, which
        // have to be in English to be understood here.
        if why == Playability::Blocked && !self.language.starts_with("en") {
            let v = self.ask_in("en", Site::YouTube, "player", ask).await?;
            why = video::playability(&v).0;
        }
        match why {
            Playability::Blocked => Err(TubeError::Blocked),
            Playability::Unknown => Err(TubeError::Changed),
            _ => Ok(None),
        }
    }

    /// Comments, further comments, replies or another order: all by their token.
    pub async fn comments(&self, token: &str) -> Result<CommentPage> {
        let v = self
            .ask(Site::YouTube, "next", fields([("continuation", token)]))
            .await?;
        if v.get("onResponseReceivedEndpoints").is_none() {
            return Err(TubeError::Changed);
        }
        Ok(comments::page(&v, self.context()))
    }

    /// Parts of the video people marked for skipping. Empty when nobody did.
    pub async fn sponsor_segments(
        &self,
        video_id: &str,
        categories: &[SponsorCategory],
    ) -> Result<Vec<SponsorSegment>> {
        if categories.is_empty() || !link::is_video_id(video_id) {
            return Ok(Vec::new());
        }
        let url = sponsorblock::address(video_id, categories).ok_or(TubeError::Changed)?;
        match self.get_json(url, net::SMALL).await {
            Ok(v) => Ok(sponsorblock::parse(&v, video_id, categories)),
            // Its way to say that there is nothing.
            Err(TubeError::NotFound) => Ok(Vec::new()),
            Err(e) => Err(e),
        }
    }

    // ----- channels and playlists -----------------------------------------------------------

    /// A channel's header with one of its tabs. Artists have no list of videos and answer
    /// [`ChannelTab::Videos`] with their start page, see [`ChannelPage::tab`].
    pub async fn channel(&self, id: &str, tab: ChannelTab) -> Result<ChannelPage> {
        let v = self.channel_page(id, params::tab(tab), None).await?;
        pages::channel(&v, id, tab, self.context()).ok_or(TubeError::Changed)
    }

    pub async fn channel_search(&self, id: &str, query: &str) -> Result<ItemPage> {
        let query = query.trim();
        if query.is_empty() {
            return Ok(ItemPage::default());
        }
        let v = self
            .channel_page(id, params::TAB_SEARCH, Some(query))
            .await?;
        let body = pages::body(&v);
        let channel = pages::channel_header(&v, id, self.context()).map(|p| p.channel);
        Ok(ItemPage {
            items: parse::items(body, self.context()),
            next: parse::next_token(body).map(|t| match &channel {
                Some(channel) => pages::channel_next(t, channel),
                None => Next::Browse(t).encode(),
            }),
        })
    }

    /// Only the name, picture and subscribers of a channel, from the smallest page there is.
    pub async fn channel_info(&self, id: &str) -> Result<ChannelItem> {
        let v = self.channel_page(id, params::TAB_SEARCH, None).await?;
        pages::channel_header(&v, id, self.context())
            .map(|p| p.channel)
            .ok_or(TubeError::Changed)
    }

    async fn channel_page(&self, id: &str, tab: &str, query: Option<&str>) -> Result<Value> {
        if !link::is_channel_id(id) {
            return Err(TubeError::NotFound);
        }
        let mut body = fields([("browseId", id), ("params", tab)]);
        if let Some(query) = query {
            body.insert("query".into(), query.into());
        }
        self.browse(Site::YouTube, body).await
    }

    /// A playlist, an album as a playlist or a mix (`RD…`).
    pub async fn playlist(&self, id: &str) -> Result<PlaylistPage> {
        let id = id.strip_prefix("VL").unwrap_or(id);
        if !link::is_playlist_id(id) {
            return Err(TubeError::NotFound);
        }
        if id.starts_with("RD") && !id.starts_with("RDCLAK") && !id.starts_with("RDTMAK") {
            return self.mix(id).await;
        }
        let v = self
            .browse(Site::YouTube, fields([("browseId", &format!("VL{id}"))]))
            .await?;
        pages::playlist(&v, id, self.context()).ok_or(TubeError::Changed)
    }

    /// Mixes have no page of their own, they come with the video they are made around. YouTube
    /// makes them only for some videos.
    async fn mix(&self, id: &str) -> Result<PlaylistPage> {
        let seed = id.get(id.len().saturating_sub(11)..).unwrap_or_default();
        let music = id.starts_with("RDAM");
        if !music && link::is_video_id(seed) {
            let body = fields([("videoId", seed), ("playlistId", id)]);
            let v = self.ask(Site::YouTube, "next", body).await?;
            if let Some(page) = pages::mix(&v, id, None, self.context())
                && !page.items.is_empty()
            {
                return Ok(page);
            }
        }
        // Without its video YouTube Music would answer with a queue of anything.
        let mut body = fields([("playlistId", id)]);
        if link::is_video_id(seed) {
            body.insert("videoId".into(), seed.into());
        }
        let v = self.ask(Site::Music, "next", body).await?;
        pages::music_mix(&v, id, self.context()).ok_or(TubeError::NotFound)
    }

    /// The next part of any list: whatever came as `next` or as an order of a channel's tab.
    pub async fn more(&self, next: &str) -> Result<ItemPage> {
        let cx = self.context();
        let token = |t: &str| fields([("continuation", t)]);
        let page = |v: &Value, wrap: fn(String) -> Next| {
            let body = pages::body(v);
            ItemPage {
                items: parse::items(body, cx),
                next: parse::next_token(body).map(|t| wrap(t).encode()),
            }
        };
        let mix = |found: Option<PlaylistPage>| {
            found.map_or_else(ItemPage::default, |p| ItemPage {
                items: p.items,
                next: p.next,
            })
        };
        let found = match Next::decode(next).ok_or(TubeError::NotFound)? {
            Next::Search(t) => {
                let v = self.ask(Site::YouTube, "search", token(&t)).await?;
                page(&v, Next::Search)
            }
            Next::MusicSearch(t) => {
                let v = self.ask(Site::Music, "search", token(&t)).await?;
                page(&v, Next::MusicSearch)
            }
            Next::Browse(t) => {
                let v = self.ask(Site::YouTube, "browse", token(&t)).await?;
                page(&v, Next::Browse)
            }
            Next::Channel { id, name, token: t } => {
                let v = self.ask(Site::YouTube, "browse", token(&t)).await?;
                let channel = ChannelItem {
                    id,
                    name,
                    ..Default::default()
                };
                let body = pages::body(&v);
                let mut items = parse::items(body, cx);
                pages::fill_channel(&mut items, &channel);
                ItemPage {
                    items,
                    next: parse::next_token(body).map(|t| pages::channel_next(t, &channel)),
                }
            }
            Next::MusicBrowse(t) => {
                let v = self.ask(Site::Music, "browse", token(&t)).await?;
                page(&v, Next::MusicBrowse)
            }
            Next::Watch(t) => {
                let v = self.ask(Site::YouTube, "next", token(&t)).await?;
                page(&v, Next::Watch)
            }
            Next::MusicWatch(t) => {
                let v = self.ask(Site::Music, "next", token(&t)).await?;
                mix(pages::music_mix(&v, "", cx))
            }
            Next::MusicPage { id, params } => {
                let mut body = fields([("browseId", &id)]);
                if !params.is_empty() {
                    body.insert("params".into(), params.into());
                }
                let v = self.browse(Site::Music, body).await?;
                match music::playlist_page(&v, &id, cx) {
                    Some((found, next)) => ItemPage {
                        items: found.items,
                        next: next.map(|t| Next::MusicBrowse(t).encode()),
                    },
                    None => page(&v, Next::MusicBrowse),
                }
            }
            Next::Mix { id, last, index } => {
                let mut body = fields([("videoId", &last), ("playlistId", &id)]);
                body.insert("playlistIndex".into(), index.into());
                let v = self.ask(Site::YouTube, "next", body).await?;
                mix(pages::mix(&v, &id, Some((&last, index)), cx))
            }
        };
        Ok(found)
    }

    /// What a pasted or shared address is. Never answers [`Target::Lookup`].
    pub async fn resolve(&self, url: &str) -> Result<Target> {
        let mut target = link::parse_link(url).ok_or(TubeError::NotFound)?;
        // An old address leads to the current one, and that to the channel.
        for _ in 0..3 {
            let Target::Lookup { url } = &target else {
                return Ok(target);
            };
            let v = self
                .ask(
                    Site::YouTube,
                    "navigation/resolve_url",
                    fields([("url", url)]),
                )
                .await?;
            // Where nobody is, YouTube answers with an error 404.
            let endpoint = v.get("endpoint").ok_or(TubeError::Changed)?;
            let found = |keys: &[&str]| at(endpoint, keys).and_then(Value::as_str);
            target = if let Some(id) = found(&["browseEndpoint", "browseId"]) {
                let tab: Vec<&str> = url.rsplit('/').take(1).collect();
                match link::browse(id).ok_or(TubeError::NotFound)? {
                    Target::Channel { id, .. } => Target::Channel {
                        id,
                        tab: link::tab_of(&tab),
                    },
                    other => other,
                }
            } else if let Some(id) = found(&["watchEndpoint", "videoId"])
                .or_else(|| found(&["reelWatchEndpoint", "videoId"]))
            {
                Target::Video {
                    id: id.to_string(),
                    start: None,
                    playlist_id: None,
                    short: endpoint.get("reelWatchEndpoint").is_some(),
                }
            } else if let Some(url) = found(&["urlEndpoint", "url"]) {
                link::parse_link(url).ok_or(TubeError::NotFound)?
            } else {
                return Err(TubeError::Changed);
            };
        }
        Err(TubeError::NotFound)
    }

    // ----- music ----------------------------------------------------------------------------

    pub async fn album(&self, id: &str) -> Result<AlbumPage> {
        if !link::is_album_id(id) {
            return Err(TubeError::NotFound);
        }
        let v = self.browse(Site::Music, fields([("browseId", id)])).await?;
        music::album(&v, id, self.context()).ok_or(TubeError::Changed)
    }

    pub async fn artist(&self, id: &str) -> Result<ArtistPage> {
        if !link::is_channel_id(id) {
            return Err(TubeError::NotFound);
        }
        let v = self.browse(Site::Music, fields([("browseId", id)])).await?;
        music::artist(&v, id, self.context()).ok_or(TubeError::Changed)
    }

    /// A playlist as YouTube Music shows it: songs with artists and albums.
    pub async fn music_playlist(&self, id: &str) -> Result<PlaylistPage> {
        let id = id.strip_prefix("VL").unwrap_or(id);
        if !link::is_playlist_id(id) {
            return Err(TubeError::NotFound);
        }
        if id.starts_with("RD") && !id.starts_with("RDCLAK") && !id.starts_with("RDTMAK") {
            return self.mix(id).await;
        }
        let v = self
            .browse(Site::Music, fields([("browseId", &format!("VL{id}"))]))
            .await?;
        let (mut page, next) =
            music::playlist_page(&v, id, self.context()).ok_or(TubeError::Changed)?;
        page.next = next.map(|t| Next::MusicBrowse(t).encode());
        Ok(page)
    }

    /// Songs that go well after this one, starting with it. The list has no end.
    pub async fn music_queue(&self, song_id: &str) -> Result<PlaylistPage> {
        if !link::is_video_id(song_id) {
            return Err(TubeError::NotFound);
        }
        let id = format!("RDAMVM{song_id}");
        let body = fields([("videoId", song_id), ("playlistId", &id)]);
        let v = self.ask(Site::Music, "next", body).await?;
        pages::music_mix(&v, &id, self.context()).ok_or(TubeError::NotFound)
    }

    /// Moods and genres of YouTube Music.
    pub async fn genres(&self) -> Result<Vec<Genre>> {
        let v = self
            .browse(
                Site::Music,
                fields([("browseId", "FEmusic_moods_and_genres")]),
            )
            .await?;
        Some(music::genres(&v))
            .filter(|g| !g.is_empty())
            .ok_or(TubeError::Changed)
    }

    /// Playlists of one mood or genre.
    pub async fn genre(&self, id: &str) -> Result<Vec<Shelf>> {
        let body = fields([
            ("browseId", "FEmusic_moods_and_genres_category"),
            ("params", id),
        ]);
        self.shelves(Site::Music, body).await
    }

    // ----- home -----------------------------------------------------------------------------

    /// One of the pages that offer something new without an account.
    pub async fn discover(&self, page: DiscoverPage) -> Result<Vec<Shelf>> {
        let (site, id) = match page {
            DiscoverPage::Live => (Site::YouTube, "UC4R8DWoMoI7CAwX8_LjQHig"),
            DiscoverPage::Sports => (Site::YouTube, "UCEgdi0XIXXZ-qJOFPf4JSKw"),
            DiscoverPage::Hits => (Site::YouTube, "UC-9-kyTW8ZkZNDHQJ6FgpwQ"),
            DiscoverPage::Music => (Site::Music, "FEmusic_home"),
            DiscoverPage::MusicExplore => (Site::Music, "FEmusic_explore"),
            DiscoverPage::MusicCharts => (Site::Music, "FEmusic_charts"),
        };
        self.shelves(site, fields([("browseId", id)])).await
    }

    async fn shelves(&self, site: Site, body: Map<String, Value>) -> Result<Vec<Shelf>> {
        let v = self.browse(site, body).await?;
        Some(parse::shelves(pages::body(&v), self.context()))
            .filter(|s| !s.is_empty())
            .ok_or(TubeError::Changed)
    }

    /// The newest videos of these channels, newest first, at most [`FEED_LIMIT`]. Channels that
    /// don't answer are listed next to the rest; only when none does, it is an error.
    pub async fn feed(&self, channel_ids: Vec<String>, options: FeedOptions) -> Result<Feed> {
        let mut seen = HashSet::new();
        let ids: Vec<String> = channel_ids
            .into_iter()
            .filter(|id| link::is_channel_id(id) && seen.insert(id.clone()))
            .collect();
        let mut feed = Feed::default();
        let mut answered = HashSet::new();
        // Those from the memory first, they say nothing about the network.
        if !options.refresh {
            let kept = self.feeds.lock();
            for id in &ids {
                if let Some(k) = kept
                    .get(id)
                    .filter(|k| k.is_fresh(FEED_KEPT) && (k.details || !options.details))
                {
                    feed.videos.extend(k.videos.iter().cloned());
                    answered.insert(id.clone());
                }
            }
        }
        let rest: Vec<String> = ids
            .iter()
            .filter(|id| !answered.contains(*id))
            .cloned()
            .collect();
        let asked = stream::iter(rest)
            .map(|id| async move {
                let videos = self.channel_feed(&id, options).await;
                (id, videos)
            })
            .buffer_unordered(FEED_AT_ONCE);
        let mut asked = std::pin::pin!(asked);
        let mut lost = Lost::default();
        while let Some((channel_id, videos)) = asked.next().await {
            answered.insert(channel_id.clone());
            let hopeless = lost.is_enough(videos.as_ref().err());
            match videos {
                Ok(videos) => {
                    feed.videos.extend(videos);
                    if feed.videos.len() > 3 * FEED_LIMIT {
                        feed::newest(&mut feed.videos, FEED_LIMIT);
                    }
                }
                Err(error) => {
                    // Asking on would only make a block longer.
                    if error == TubeError::Blocked || hopeless {
                        feed.stopped = Some(error.clone());
                    }
                    feed.failed.push(FeedFailure { channel_id, error });
                    if feed.stopped.is_some() {
                        break;
                    }
                }
            }
        }
        if let Some(error) = feed.stopped.clone() {
            let rest = ids.iter().filter(|id| !answered.contains(*id));
            feed.failed.extend(rest.map(|id| FeedFailure {
                channel_id: id.clone(),
                error: error.clone(),
            }));
        }
        if feed.failed.len() == ids.len()
            && let Some(first) = feed.failed.first()
        {
            return Err(first.error.clone());
        }
        feed::newest(&mut feed.videos, FEED_LIMIT);
        Ok(feed)
    }

    async fn channel_feed(&self, id: &str, options: FeedOptions) -> Result<Vec<VideoItem>> {
        let atom = async {
            let url = Url::parse(&feed::address(id)).map_err(|_| TubeError::Changed)?;
            let data = self.get(url, net::FEED).await?;
            feed::parse(&String::from_utf8_lossy(&data), id).ok_or(TubeError::Changed)
        };
        let videos = if options.details {
            let (atom, page) = tokio::join!(atom, self.channel(id, ChannelTab::Videos));
            match (atom, page) {
                (Ok(mut videos), Ok(page)) => {
                    feed::enrich(&mut videos, only_videos(page.items));
                    videos
                }
                (Ok(videos), Err(_)) => videos,
                (Err(e), _) => self.feed_from_page(id, e).await?,
            }
        } else {
            match atom.await {
                Ok(videos) => videos,
                Err(e) => self.feed_from_page(id, e).await?,
            }
        };
        let new = Kept {
            videos: videos.clone(),
            details: options.details,
            at: crate::now_ms(),
        };
        keep(&self.feeds, id, new, FEED_KEPT, FEEDS_KEPT);
        Ok(videos)
    }

    /// YouTube's feeds fail now and then for hours while its pages work. The page is asked for in
    /// English, because "3 days ago" is the only time in it.
    async fn feed_from_page(&self, id: &str, error: TubeError) -> Result<Vec<VideoItem>> {
        if matches!(
            error,
            TubeError::Offline | TubeError::Timeout | TubeError::Blocked
        ) {
            return Err(error);
        }
        let english = Client {
            language: "en".into(),
            ..self.clone()
        };
        let page = english.channel(id, ChannelTab::Videos).await?;
        let now = crate::now_ms();
        let mut videos = only_videos(page.items);
        for v in &mut videos {
            let ago = v.published_text.take();
            v.published_at = ago.and_then(|t| crate::numbers::ago(&t, now));
        }
        Ok(videos)
    }

    /// Videos related to those watched lately. `seeds` are a few recent video ids (see
    /// [`crate::Library::recommendation_seeds`]), `exclude` what the list shouldn't repeat.
    pub async fn recommendations(
        &self,
        seeds: Vec<String>,
        exclude: Vec<String>,
        limit: u32,
    ) -> Result<Vec<VideoItem>> {
        let seeds: Vec<String> = seeds
            .into_iter()
            .filter(|id| link::is_video_id(id))
            .take(6)
            .collect();
        let lists: Vec<Result<Vec<VideoItem>>> = stream::iter(seeds.clone())
            .map(|id| async move { self.related(&id).await })
            .buffered(PAGES_AT_ONCE)
            .collect()
            .await;
        if let Some(Err(e)) = lists.first()
            && lists.iter().all(Result::is_err)
        {
            return Err(e.clone());
        }
        let mut seen: HashSet<String> = exclude.into_iter().chain(seeds).collect();
        let mut lists: Vec<_> = lists.into_iter().flatten().map(Vec::into_iter).collect();
        let mut out = Vec::new();
        // One from each in turn, so the last watched video doesn't fill the whole page.
        while out.len() < limit as usize {
            let round: Vec<VideoItem> = lists.iter_mut().filter_map(Iterator::next).collect();
            if round.is_empty() {
                break;
            }
            out.extend(round.into_iter().filter(|v| seen.insert(v.id.clone())));
        }
        out.truncate(limit as usize);
        Ok(out)
    }

    async fn related(&self, id: &str) -> Result<Vec<VideoItem>> {
        if let Some(kept) = self.related.lock().get(id)
            && kept.is_fresh(RELATED_KEPT)
        {
            return Ok(kept.videos.clone());
        }
        let v = self
            .ask(Site::YouTube, "next", fields([("videoId", id)]))
            .await?;
        let videos = find(&v, "secondaryResults")
            .map(|r| only_videos(parse::items(r, self.context())))
            .unwrap_or_default();
        let new = Kept {
            videos: videos.clone(),
            details: true,
            at: crate::now_ms(),
        };
        keep(&self.related, id, new, RELATED_KEPT, RELATED_LISTS_KEPT);
        Ok(videos)
    }

    // ----- requests -------------------------------------------------------------------------

    fn context(&self) -> Context<'_> {
        Context {
            language: &self.language,
        }
    }

    /// A page by its id. YouTube reports missing and private ones inside a normal answer.
    async fn browse(&self, site: Site, body: Map<String, Value>) -> Result<Value> {
        let v = self.ask(site, "browse", body.clone()).await?;
        let Some(reason) = parse::alert(&v) else {
            return Ok(v);
        };
        if v.get("contents").is_some() {
            return Ok(v);
        }
        // The kind of the error is understood from English, the person reads their language.
        let english = if self.language.starts_with("en") {
            None
        } else {
            let again = self.ask_in("en", site, "browse", body).await;
            again.ok().and_then(|v| parse::alert(&v))
        };
        let words = english.as_ref().unwrap_or(&reason).to_lowercase();
        Err(
            if words.contains("does not exist") || words.contains("doesn't exist") {
                TubeError::NotFound
            } else if words.contains("private") {
                TubeError::Private
            } else {
                TubeError::Unavailable { reason }
            },
        )
    }

    async fn ask(&self, site: Site, endpoint: &str, body: Map<String, Value>) -> Result<Value> {
        self.ask_in(&self.language, site, endpoint, body).await
    }

    async fn ask_in(
        &self,
        language: &str,
        site: Site,
        endpoint: &str,
        mut body: Map<String, Value>,
    ) -> Result<Value> {
        let (name, number, version) = site.identity();
        body.insert(
            "context".into(),
            json!({"client": {
                "clientName": name,
                "clientVersion": version,
                "hl": language,
                "gl": &*self.region,
            }}),
        );
        let request = self
            .http
            .post(self.place(&format!(
                "{}/youtubei/v1/{endpoint}?prettyPrint=false",
                site.address()
            )))
            .header(CONTENT_TYPE, "application/json")
            .header(ORIGIN, site.address())
            .header(USER_AGENT, BROWSER)
            .header(ACCEPT_LANGUAGE, language)
            .header("X-YouTube-Client-Name", number)
            .header("X-YouTube-Client-Version", version)
            .body(Value::Object(body).to_string())
            .build()
            .map_err(|_| TubeError::Changed)?;
        let data = self.fetch(request, net::PAGE).await?;
        crate::json::read(&data).ok_or(TubeError::Changed)
    }

    async fn get(&self, url: Url, most: usize) -> Result<Vec<u8>> {
        let request = self
            .http
            .get(self.place(url.as_str()))
            .header(USER_AGENT, BROWSER)
            .header(ACCEPT_LANGUAGE, &*self.language)
            .build()
            .map_err(|_| TubeError::Changed)?;
        self.fetch(request, most).await
    }

    async fn get_json(&self, url: Url, most: usize) -> Result<Value> {
        crate::json::read(&self.get(url, most).await?).ok_or(TubeError::Changed)
    }

    async fn fetch(&self, request: reqwest::Request, most: usize) -> Result<Vec<u8>> {
        #[cfg(test)]
        if let Some((_, limit)) = &self.stand_in {
            return net::fetch(&self.http, request, most, *limit, *limit / 4).await;
        }
        net::fetch(&self.http, request, most, net::TIME_LIMIT, net::STALL).await
    }

    /// Where a request goes: to the address itself, or to a test's server.
    fn place(&self, address: &str) -> String {
        #[cfg(test)]
        if let Some((server, _)) = &self.stand_in {
            return address.replacen("https:/", server, 1);
        }
        address.to_string()
    }
}

fn fields<const N: usize>(list: [(&str, &str); N]) -> Map<String, Value> {
    list.into_iter()
        .map(|(key, value)| (key.to_string(), Value::from(value)))
        .collect()
}

fn only_videos(items: Vec<Item>) -> Vec<VideoItem> {
    items
        .into_iter()
        .filter_map(|i| match i {
            Item::Video(v) => Some(v),
            _ => None,
        })
        .collect()
}

/// Codes YouTube understands. Anything else would make it refuse every request.
fn tidy(config: &ClientConfig) -> (String, String) {
    let code = |s: &str| s.len() <= 12 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    let language = config.language.trim().replace('_', "-");
    let language = match language.as_str() {
        l if !code(l) || l.len() < 2 => "en",
        "zh" | "zh-Hans" => "zh-CN",
        "zh-Hant" => "zh-TW",
        "nb" | "nn" => "no",
        "he" => "iw",
        l => l,
    }
    .to_string();
    let region = config.region.trim().to_ascii_uppercase();
    let known = region.len() == 2 && region.bytes().all(|b| b.is_ascii_uppercase());
    (language, if known { region } else { "US".into() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testserver::{self, Answer};

    fn channels(count: usize) -> Vec<String> {
        (0..count).map(|n| format!("UC{n:022}")).collect()
    }

    /// The feed of a channel with `count` videos, each channel's older than the one before.
    fn atom(path: &str, count: usize) -> Answer {
        let n: usize = path.rsplit("UC").next().unwrap().parse().unwrap();
        let entries: String = (0..count)
            .map(|v| {
                let at = 1_700_000_000 - (n * 100 + v) as i64;
                let at = chrono::DateTime::from_timestamp(at, 0).unwrap().to_rfc3339();
                format!(
                    "<entry><yt:videoId>v{n:05}{v:05}</yt:videoId><title>T</title><published>{at}</published></entry>"
                )
            })
            .collect();
        Answer::Text(format!("<feed>{entries}</feed>"))
    }

    fn asked_channels(asked: &testserver::Asked) -> usize {
        let ids: HashSet<String> = asked.lock().iter().map(|(p, _)| p.clone()).collect();
        ids.len()
    }

    #[tokio::test]
    async fn a_network_that_goes_silent_ends_the_feed_soon() {
        // Long enough for the first channels to answer on a busy computer. Then nothing does.
        let wait = Duration::from_secs(2);
        let (yt, asked) = testserver::client("cs", wait, |path, _| {
            match path.rsplit("UC").next().unwrap().parse::<usize>().unwrap() {
                0..3 => atom(path, 2),
                _ => Answer::Silence,
            }
        })
        .await;
        let feed = yt.feed(channels(60), FeedOptions::default()).await.unwrap();
        assert_eq!(feed.videos.len(), 6);
        assert_eq!(feed.failed.len(), 57);
        assert_eq!(feed.stopped, Some(TubeError::Timeout));
        assert!(asked_channels(&asked) < 3 + 3 * FEED_AT_ONCE);

        // What is remembered says nothing about the network.
        let again = yt.feed(channels(60), FeedOptions::default()).await.unwrap();
        assert_eq!(again.videos.len(), 6);
        assert!(asked_channels(&asked) < 3 + 3 * FEED_AT_ONCE);
    }

    #[test]
    fn lost_answers_have_an_end() {
        let until_enough = |answers: &[Option<TubeError>]| {
            let mut lost = Lost::default();
            let all = answers.iter().cycle().take(1000);
            all.take_while(|e| !lost.is_enough(e.as_ref())).count()
        };
        let silence = Some(TubeError::Timeout);
        assert_eq!(
            until_enough(std::slice::from_ref(&silence)),
            FEED_AT_ONCE - 1
        );
        assert_eq!(until_enough(&[Some(TubeError::Offline)]), FEED_AT_ONCE - 1);
        // A weak signal: every third one gets through, which isn't worth minutes of waiting.
        let weak = [None, silence.clone(), silence];
        assert_eq!(until_enough(&weak), FEED_LOST / 2 * 3 - 1);
        // Channels that are gone say nothing about the network.
        assert_eq!(until_enough(&[Some(TubeError::NotFound), None]), 1000);
    }

    #[tokio::test]
    async fn a_feed_of_many_channels_has_an_end() {
        let wait = Duration::from_secs(20);
        let (yt, _) = testserver::client("cs", wait, |path, _| atom(path, 15)).await;
        let count = FEEDS_KEPT + 20;
        let feed = yt
            .feed(channels(count), FeedOptions::default())
            .await
            .unwrap();
        assert_eq!(feed.videos.len(), FEED_LIMIT);
        assert!(feed.failed.is_empty());
        // The newest ones, whatever order the answers came in.
        assert_eq!(feed.videos[0].id, "v0000000000");
        assert_eq!(feed.videos[FEED_LIMIT - 1].id, "v0006600009");
        assert_eq!(yt.feeds.lock().len(), FEEDS_KEPT);
    }

    #[test]
    fn old_answers_are_forgotten() {
        let kept = Mutex::default();
        let new = |ago: i64| Kept {
            videos: Vec::new(),
            details: false,
            at: crate::now_ms() - ago * 1000,
        };
        let time = Duration::from_secs(60);
        for (id, ago) in [("old", 70), ("a", 30), ("b", 40), ("c", 0)] {
            keep(&kept, id, new(ago), time, 3);
        }
        let ids = |kept: &Mutex<HashMap<String, Kept>>| {
            let mut ids: Vec<String> = kept.lock().keys().cloned().collect();
            ids.sort();
            ids
        };
        assert_eq!(ids(&kept), ["a", "b", "c"]);
        keep(&kept, "d", new(0), time, 3);
        assert_eq!(ids(&kept), ["a", "c", "d"]);
        // Somebody set the clock back.
        assert!(!new(-3600).is_fresh(time));
    }

    #[tokio::test]
    async fn sponsor_block_cannot_fill_the_memory() {
        let wait = Duration::from_secs(10);
        let (yt, _) = testserver::client("cs", wait, |_, _| {
            Answer::Text(format!("[{}]", vec![r#"{"":0}"#; 300_000].join(",")))
        })
        .await;
        let parts = yt.sponsor_segments("dQw4w9WgXcQ", &[SponsorCategory::Sponsor]);
        assert_eq!(parts.await, Err(TubeError::Changed));
    }

    #[test]
    fn language_and_region_codes() {
        let config = |language: &str, region: &str| {
            tidy(&ClientConfig {
                language: language.into(),
                region: region.into(),
            })
        };
        assert_eq!(config("cs", "cz"), ("cs".into(), "CZ".into()));
        assert_eq!(config("zh", "TW"), ("zh-CN".into(), "TW".into()));
        assert_eq!(config("pt_BR", "Brazil"), ("pt-BR".into(), "US".into()));
        assert_eq!(config("", ""), ("en".into(), "US".into()));
        assert_eq!(config("x\"y", "1 "), ("en".into(), "US".into()));
    }

    #[tokio::test]
    async fn nonsense_never_reaches_the_network() {
        // A proxy that refuses everything: any request would end as `Offline`.
        let http = reqwest::Client::builder()
            .proxy(reqwest::Proxy::all("http://127.0.0.1:9").unwrap())
            .build()
            .unwrap();
        let client = Client::new(http, ClientConfig::default());
        assert_eq!(client.video("x").await, Err(TubeError::NotFound));
        assert_eq!(
            client.channel("@name", ChannelTab::Videos).await,
            Err(TubeError::NotFound)
        );
        assert_eq!(client.playlist("a b").await, Err(TubeError::NotFound));
        assert_eq!(client.album("PLx").await, Err(TubeError::NotFound));
        assert_eq!(client.more("nonsense").await, Err(TubeError::NotFound));
        assert_eq!(
            client.resolve("https://vimeo.com/1").await,
            Err(TubeError::NotFound)
        );
        assert_eq!(
            client.search("  ", &SearchFilter::default()).await,
            Ok(SearchPage::default())
        );
        assert_eq!(client.suggestions("").await, Ok(Vec::new()));
        assert_eq!(
            client.feed(Vec::new(), FeedOptions::default()).await,
            Ok(Feed::default())
        );
        assert_eq!(client.recommendations(vec![], vec![], 10).await, Ok(vec![]));
    }
}
