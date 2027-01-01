//! Prism Tube: YouTube without an account. The pages and the library come from `prism-tube`;
//! what plays is in `play.rs`.
//!
//! The types below are prism-tube's own, declared again so UniFFI can hand them to the apps.

use crate::types::*;
use crate::{Event, Prism, error_of, fail};
use parking_lot::Mutex;
use prism_tube::library::LibraryState;
use prism_tube::{Client, ClientConfig, LibraryError, TubeError};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub type TubePicture = prism_tube::Thumbnail;
pub type TubeAuthor = prism_tube::ChannelRef;
pub type TubeKind = prism_tube::VideoKind;
pub type TubeVideo = prism_tube::VideoItem;
pub type TubePlaylistKind = prism_tube::PlaylistKind;
pub type TubePlaylist = prism_tube::PlaylistItem;
pub type TubeChannel = prism_tube::ChannelItem;
pub type TubeMusicRef = prism_tube::MusicRef;
pub type TubeSong = prism_tube::SongItem;
pub type TubeAlbum = prism_tube::AlbumItem;
pub type TubeArtist = prism_tube::ArtistItem;
pub type TubeItem = prism_tube::Item;
pub type TubeList = prism_tube::ItemPage;
pub type TubeShelf = prism_tube::Shelf;
pub type TubeSearchKind = prism_tube::SearchKind;
pub type TubeSearchSort = prism_tube::SearchSort;
pub type TubeSearchDuration = prism_tube::SearchDuration;
pub type TubeSearchDate = prism_tube::SearchDate;
pub type TubeSearchFeature = prism_tube::SearchFeature;
pub type TubeSearchFilter = prism_tube::SearchFilter;
pub type TubeMusicKind = prism_tube::MusicKind;
pub type TubeSearchPage = prism_tube::SearchPage;
pub type TubeChapter = prism_tube::Chapter;
pub type TubePlayability = prism_tube::Playability;
pub type TubeVideoPage = prism_tube::VideoPage;
pub type TubeComment = prism_tube::Comment;
pub type TubeComments = prism_tube::CommentPage;
pub type TubeSortChoice = prism_tube::SortChoice;
pub type TubeChannelTab = prism_tube::ChannelTab;
pub type TubeChannelPage = prism_tube::ChannelPage;
pub type TubePlaylistPage = prism_tube::PlaylistPage;
pub type TubeAlbumPage = prism_tube::AlbumPage;
pub type TubeArtistPage = prism_tube::ArtistPage;
pub type TubeGenre = prism_tube::Genre;
pub type TubeDiscover = prism_tube::DiscoverPage;
pub type TubeTarget = prism_tube::Target;
pub type TubeSponsorCategory = prism_tube::SponsorCategory;
pub type TubeSponsorAction = prism_tube::SponsorAction;
pub type TubeSponsorPart = prism_tube::SponsorSegment;
pub type TubeSubscription = prism_tube::library::Subscription;
pub type TubeGroup = prism_tube::library::Group;
pub type TubeStored = prism_tube::library::StoredVideo;
pub type TubeWatched = prism_tube::library::HistoryEntry;
pub type TubeOwnKind = prism_tube::library::LocalPlaylistKind;
pub type TubeOwnPlaylist = prism_tube::library::LocalPlaylist;

/// Two sizes of one picture.
#[uniffi::remote(Record)]
pub struct TubePicture {
    pub small: String,
    pub large: String,
}

/// Who published something. `id` is missing where YouTube shows only the name.
#[uniffi::remote(Record)]
pub struct TubeAuthor {
    pub id: Option<String>,
    pub name: String,
    pub avatar: Option<TubePicture>,
    pub verified: bool,
}

#[uniffi::remote(Enum)]
pub enum TubeKind {
    Video,
    Short,
    Live,
    Upcoming,
}

#[uniffi::remote(Record)]
pub struct TubeVideo {
    pub id: String,
    pub title: String,
    pub channel: Option<TubeAuthor>,
    pub thumbnail: TubePicture,
    pub duration: Option<u32>,
    pub views: Option<u64>,
    pub views_text: Option<String>,
    pub published_at: Option<i64>,
    pub published_text: Option<String>,
    pub kind: TubeKind,
    pub starts_at: Option<i64>,
    pub badges: Vec<String>,
    pub description: Option<String>,
}

#[uniffi::remote(Enum)]
pub enum TubePlaylistKind {
    Playlist,
    Mix,
    Album,
    Podcast,
}

#[uniffi::remote(Record)]
pub struct TubePlaylist {
    pub id: String,
    pub title: String,
    pub channel: Option<TubeAuthor>,
    pub thumbnail: TubePicture,
    pub count: Option<u32>,
    pub count_text: Option<String>,
    pub first_video_id: Option<String>,
    pub kind: TubePlaylistKind,
}

#[uniffi::remote(Record)]
pub struct TubeChannel {
    pub id: String,
    pub name: String,
    pub handle: Option<String>,
    pub avatar: Option<TubePicture>,
    pub subscribers: Option<u64>,
    pub subscribers_text: Option<String>,
    pub description: Option<String>,
    pub verified: bool,
}

#[uniffi::remote(Record)]
pub struct TubeMusicRef {
    pub id: Option<String>,
    pub name: String,
}

#[uniffi::remote(Record)]
pub struct TubeSong {
    pub id: String,
    pub title: String,
    pub artists: Vec<TubeMusicRef>,
    pub album: Option<TubeMusicRef>,
    pub thumbnail: TubePicture,
    pub duration: Option<u32>,
    pub plays: Option<u64>,
    pub plays_text: Option<String>,
    pub explicit: bool,
    pub is_video: bool,
}

#[uniffi::remote(Record)]
pub struct TubeAlbum {
    pub id: String,
    pub title: String,
    pub artists: Vec<TubeMusicRef>,
    pub year: Option<String>,
    pub type_text: Option<String>,
    pub thumbnail: TubePicture,
    pub explicit: bool,
}

#[uniffi::remote(Record)]
pub struct TubeArtist {
    pub id: String,
    pub name: String,
    pub thumbnail: TubePicture,
    pub audience_text: Option<String>,
}

/// One row of any list.
#[uniffi::remote(Enum)]
pub enum TubeItem {
    Video(TubeVideo),
    Channel(TubeChannel),
    Playlist(TubePlaylist),
    Song(TubeSong),
    Album(TubeAlbum),
    Artist(TubeArtist),
}

/// A piece of a list. `next` goes to `tube_more`; without it the list ended.
#[uniffi::remote(Record)]
pub struct TubeList {
    pub items: Vec<TubeItem>,
    pub next: Option<String>,
}

#[uniffi::remote(Record)]
pub struct TubeShelf {
    pub title: String,
    pub items: Vec<TubeItem>,
    pub next: Option<String>,
}

#[uniffi::remote(Enum)]
pub enum TubeSearchKind {
    All,
    Videos,
    Shorts,
    Channels,
    Playlists,
    Movies,
}

#[uniffi::remote(Enum)]
pub enum TubeSearchSort {
    Relevance,
    Popularity,
}

/// Short: under 3 minutes, Medium: up to 20.
#[uniffi::remote(Enum)]
pub enum TubeSearchDuration {
    Any,
    Short,
    Medium,
    Long,
}

#[uniffi::remote(Enum)]
pub enum TubeSearchDate {
    Any,
    Today,
    ThisWeek,
    ThisMonth,
    ThisYear,
}

#[uniffi::remote(Enum)]
pub enum TubeSearchFeature {
    Live,
    Hd,
    FourK,
    Hdr,
    Subtitles,
    CreativeCommons,
}

#[uniffi::remote(Record)]
pub struct TubeSearchFilter {
    pub kind: TubeSearchKind,
    pub sort: TubeSearchSort,
    pub duration: TubeSearchDuration,
    pub date: TubeSearchDate,
    pub features: Vec<TubeSearchFeature>,
}

#[uniffi::remote(Enum)]
pub enum TubeMusicKind {
    All,
    Songs,
    Videos,
    Albums,
    Artists,
    FeaturedPlaylists,
    Playlists,
}

#[uniffi::remote(Record)]
pub struct TubeSearchPage {
    pub items: Vec<TubeItem>,
    pub next: Option<String>,
    /// YouTube fixed a typo and shows results for this instead.
    pub corrected_query: Option<String>,
}

#[uniffi::remote(Record)]
pub struct TubeChapter {
    pub title: String,
    pub start: u32,
    pub thumbnail: Option<TubePicture>,
}

#[uniffi::remote(Enum)]
pub enum TubePlayability {
    Playable,
    NotStarted,
    AgeRestricted,
    Private,
    Unavailable,
    Blocked,
    Unknown,
}

#[uniffi::remote(Record)]
pub struct TubeVideoPage {
    pub id: String,
    pub title: String,
    pub description: String,
    pub channel: Option<TubeChannel>,
    pub thumbnail: TubePicture,
    pub duration: Option<u32>,
    pub views: Option<u64>,
    pub views_text: Option<String>,
    pub likes: Option<u64>,
    pub likes_text: Option<String>,
    pub published_at: Option<i64>,
    pub published_text: Option<String>,
    pub category: Option<String>,
    pub kind: TubeKind,
    pub starts_at: Option<i64>,
    pub playability: TubePlayability,
    pub playability_reason: Option<String>,
    pub chapters: Vec<TubeChapter>,
    pub related: Vec<TubeItem>,
    pub related_next: Option<String>,
    pub comments: Option<String>,
}

#[uniffi::remote(Record)]
pub struct TubeComment {
    pub id: String,
    pub text: String,
    pub author: String,
    pub author_id: Option<String>,
    pub author_avatar: Option<TubePicture>,
    pub author_verified: bool,
    pub by_owner: bool,
    pub published_text: Option<String>,
    pub likes: Option<u64>,
    pub likes_text: Option<String>,
    pub hearted: bool,
    pub pinned: bool,
    pub reply_count: u32,
    pub replies: Option<String>,
}

#[uniffi::remote(Record)]
pub struct TubeComments {
    pub comments: Vec<TubeComment>,
    pub next: Option<String>,
    pub count: Option<u64>,
    pub sorts: Vec<TubeSortChoice>,
}

#[uniffi::remote(Record)]
pub struct TubeSortChoice {
    pub label: String,
    pub token: String,
    pub selected: bool,
}

#[uniffi::remote(Enum)]
pub enum TubeChannelTab {
    Home,
    Videos,
    Shorts,
    Live,
    Playlists,
}

#[uniffi::remote(Record)]
pub struct TubeChannelPage {
    pub channel: TubeChannel,
    pub banner: Option<TubePicture>,
    pub video_count_text: Option<String>,
    pub tabs: Vec<TubeChannelTab>,
    pub tab: TubeChannelTab,
    pub items: Vec<TubeItem>,
    pub next: Option<String>,
    pub sorts: Vec<TubeSortChoice>,
}

#[uniffi::remote(Record)]
pub struct TubePlaylistPage {
    pub id: String,
    pub title: String,
    pub description: Option<String>,
    pub channel: Option<TubeAuthor>,
    pub thumbnail: TubePicture,
    pub count: Option<u32>,
    pub count_text: Option<String>,
    pub kind: TubePlaylistKind,
    pub items: Vec<TubeItem>,
    pub next: Option<String>,
}

#[uniffi::remote(Record)]
pub struct TubeAlbumPage {
    pub album: TubeAlbum,
    pub playlist_id: Option<String>,
    pub description: Option<String>,
    pub summary_text: Option<String>,
    pub songs: Vec<TubeSong>,
    pub shelves: Vec<TubeShelf>,
}

#[uniffi::remote(Record)]
pub struct TubeArtistPage {
    pub artist: TubeArtist,
    pub description: Option<String>,
    pub shelves: Vec<TubeShelf>,
}

#[uniffi::remote(Record)]
pub struct TubeGenre {
    pub id: String,
    pub title: String,
    pub color: Option<u32>,
}

/// Pages with something new for people without an account.
#[uniffi::remote(Enum)]
pub enum TubeDiscover {
    Live,
    Sports,
    Hits,
    Music,
    MusicExplore,
    MusicCharts,
}

/// What a YouTube address leads to.
#[uniffi::remote(Enum)]
pub enum TubeTarget {
    Video {
        id: String,
        start: Option<u32>,
        playlist_id: Option<String>,
        short: bool,
    },
    Channel {
        id: String,
        tab: TubeChannelTab,
    },
    Playlist {
        id: String,
    },
    Album {
        id: String,
    },
    Search {
        query: String,
        music: bool,
    },
    /// Only YouTube knows what it is: ask `tube_resolve`.
    Lookup {
        url: String,
    },
}

#[uniffi::remote(Enum)]
pub enum TubeSponsorCategory {
    Sponsor,
    SelfPromo,
    Interaction,
    Intro,
    Outro,
    Preview,
    Hook,
    Filler,
    MusicOfftopic,
    Highlight,
}

#[uniffi::remote(Enum)]
pub enum TubeSponsorAction {
    Skip,
    Mute,
    Point,
}

#[uniffi::remote(Record)]
pub struct TubeSponsorPart {
    pub start: f64,
    pub end: f64,
    pub category: TubeSponsorCategory,
    pub action: TubeSponsorAction,
}

#[uniffi::remote(Record)]
pub struct TubeSubscription {
    pub channel_id: String,
    pub name: String,
    pub avatar: Option<String>,
    pub added_at: i64,
}

#[uniffi::remote(Record)]
pub struct TubeGroup {
    pub id: i64,
    pub name: String,
    pub channel_ids: Vec<String>,
}

/// A video as the library keeps it. Made by [`tube_stored_video`] and [`tube_stored_song`].
#[uniffi::remote(Record)]
pub struct TubeStored {
    pub id: String,
    pub title: String,
    pub channel_id: Option<String>,
    pub channel_name: Option<String>,
    pub duration: Option<u32>,
    pub thumbnail: String,
    pub music: bool,
}

#[uniffi::remote(Record)]
pub struct TubeWatched {
    pub video: TubeStored,
    pub position: u32,
    pub watched: bool,
    pub watched_at: i64,
}

#[uniffi::remote(Enum)]
pub enum TubeOwnKind {
    Own,
    WatchLater,
    Liked,
}

/// A playlist kept on the device. The built-in ones have no name, the app names them.
#[uniffi::remote(Record)]
pub struct TubeOwnPlaylist {
    pub id: String,
    pub name: String,
    pub kind: TubeOwnKind,
    pub count: u32,
    pub duration: u64,
    pub thumbnails: Vec<String>,
    pub updated_at: i64,
}

/// The newest videos of the subscribed channels.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct TubeFeed {
    pub videos: Vec<TubeVideo>,
    /// Channels that didn't answer. Their videos from the last feed are among the others.
    pub failed: u32,
    /// Why the rest of the channels wasn't even asked: no network, or YouTube wants a pause.
    pub problem: Option<Notice>,
}

/// Something to say above a screen that works all the same, with the button that helps.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Notice {
    pub text: Text,
    pub fix: Fix,
}

/// What Prism knows about a video in a list: the bar under its picture and the downloaded mark.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct TubeMark {
    pub video_id: String,
    /// Seconds.
    pub position: u32,
    pub duration: Option<u32>,
    pub watched: bool,
    /// The download of this video in Prism's list.
    pub item_id: Option<String>,
    pub downloaded: bool,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct TubeImport {
    pub subscriptions_added: u32,
    pub subscriptions_known: u32,
    pub groups_added: u32,
    pub playlists_added: u32,
    pub videos_added: u32,
    pub history_added: u32,
    /// Rows that couldn't be used.
    pub ignored: u32,
    /// Channels still being looked up, also from imports before; they appear on their own.
    pub looking_up: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TubeExport {
    /// Everything, for another device with Prism.
    Prism,
    /// Subscriptions for feed readers and other apps.
    Opml,
}

#[derive(Default)]
pub(crate) struct Online {
    /// The settings a client was made with, and the client.
    pub(crate) client: Mutex<Option<(Option<String>, ClientConfig, Client)>>,
    /// Another round of [`Prism::complete_library`] is wanted.
    wanted: AtomicBool,
    /// When YouTube asked for a pause in it.
    blocked: Mutex<Option<Instant>>,
    /// When it last asked over mobile data.
    paid: Mutex<Option<Instant>>,
    /// When the file of a temporary library was tried last.
    reopened: Mutex<Option<Instant>>,
    /// The app has read that the library was started over.
    told: AtomicBool,
}

/// How long nobody is asked behind the screens after YouTube blocked it, or after it cost mobile
/// data.
const PAUSE: Duration = Duration::from_secs(60 * 60);
const REOPEN_EVERY: Duration = Duration::from_secs(10);
/// How often the screens hear about the library being completed.
const CHANGED_EVERY: Duration = Duration::from_secs(2);
/// The newest videos kept for the next start.
const SAVED_FEED: usize = 300;

pub(crate) const HOME: &str = "https://www.youtube.com/";

pub(crate) fn watch_address(id: &str) -> String {
    format!("https://www.youtube.com/watch?v={id}")
}

pub(crate) fn online_error(e: TubeError) -> PrismError {
    let fix = match &e {
        TubeError::Offline => Fix::NetworkSettings,
        TubeError::Timeout | TubeError::Server { .. } | TubeError::Changed => Fix::Retry,
        TubeError::Blocked => Fix::Retry,
        TubeError::Private => Fix::OpenBrowser,
        TubeError::NotFound | TubeError::AgeRestricted | TubeError::Unavailable { .. } => Fix::None,
    };
    let text = match &e {
        TubeError::Offline => Text::new("Prism can't reach YouTube. Check your connection."),
        TubeError::Timeout => Text::new("YouTube isn't answering."),
        TubeError::Blocked => Text::new(
            "YouTube wants to check that you aren't a robot. Wait a while, or try another network.",
        ),
        TubeError::NotFound => Text::new("This isn't on YouTube, or it was removed."),
        TubeError::Private => Text::new("The video is private."),
        TubeError::AgeRestricted => {
            Text::new("The video is only for signed-in adults, so Prism can't get it.")
        }
        TubeError::Unavailable { reason } => {
            Text::new("YouTube doesn't offer this: {reason}").arg("reason", reason)
        }
        TubeError::Server { status } => {
            Text::new("The server answered with an error ({code}).").arg("code", status)
        }
        TubeError::Changed => Text::new(
            "YouTube has changed something Prism doesn't understand yet. A new version of Prism may help.",
        ),
    };
    PrismError::Failed {
        text,
        detail: Some(crate::diag::redact(&e.to_string())),
        fix,
    }
}

pub(crate) fn library_error(e: LibraryError) -> PrismError {
    let key: &str = match &e {
        LibraryError::EmptyName => "Enter a name.",
        LibraryError::NameTaken => "This name is already used.",
        LibraryError::NoSuchPlaylist => "This playlist no longer exists.",
        LibraryError::NoSuchGroup => "This group no longer exists.",
        LibraryError::BuiltIn => "Built-in playlists can't be renamed or deleted.",
        LibraryError::TooLarge => "The file is too big.",
        LibraryError::Unreadable { hint } => hint,
        LibraryError::Open { .. } => "The file couldn't be opened.",
        LibraryError::NoSpace => "There isn't enough space on the device.",
        LibraryError::Damaged { .. } => {
            "A part of the file with your library is damaged. Prism is repairing it, try it again."
        }
        LibraryError::Storage { .. } => "Something went wrong. Try it again.",
    };
    tracing::info!("Prism Tube's library: {e}");
    PrismError::Failed {
        text: Text::new(key),
        detail: Some(crate::diag::redact(&e.to_string())),
        fix: match &e {
            LibraryError::NoSpace => Fix::FreeSpace,
            LibraryError::Storage { .. } | LibraryError::Damaged { .. } => Fix::Retry,
            _ => Fix::None,
        },
    }
}

/// The network ended it, not YouTube: such a go on mobile data isn't the one an hour may have.
fn cut_off(e: &TubeError) -> bool {
    matches!(e, TubeError::Offline | TubeError::Timeout)
}

/// Opens the library, whatever happens to its file: see [`Prism::tube_notice`].
pub(crate) fn open_library(dir: &Path) -> Result<prism_tube::Library, LibraryError> {
    prism_tube::Library::open_or_temporary(&dir.join("tube.db"))
}

/// The sentences about a database that was damaged or can't be opened.
pub(crate) struct Says {
    pub repaired: &'static str,
    pub repaired_in_part: &'static str,
    pub started_over: &'static str,
    pub temporary: &'static str,
}

/// What to say about a database in this state.
pub(crate) fn notice(state: LibraryState, says: Says) -> Option<Notice> {
    let (key, fix) = match state {
        LibraryState::Saved => return None,
        LibraryState::Repaired { whole: true } => (says.repaired, Fix::None),
        LibraryState::Repaired { whole: false } => (says.repaired_in_part, Fix::None),
        LibraryState::StartedOver => (says.started_over, Fix::None),
        LibraryState::Temporary { no_space: true } => (says.temporary, Fix::FreeSpace),
        LibraryState::Temporary { no_space: false } => (says.temporary, Fix::Retry),
    };
    let text = Text::new(key);
    Some(Notice { text, fix })
}

/// Whether the user hears of it once and not at every start.
pub(crate) fn told_once(state: LibraryState) -> bool {
    matches!(
        state,
        LibraryState::StartedOver | LibraryState::Repaired { .. }
    )
}

impl From<PrismError> for Notice {
    fn from(e: PrismError) -> Self {
        let PrismError::Failed { text, fix, .. } = e;
        Self { text, fix }
    }
}

/// "cs-CZ" → "CZ". Of more locales the first one's.
fn country(locale: &str) -> Option<String> {
    let first = locale.split(',').next()?;
    first
        .split(['-', '_'])
        .skip(1)
        .find(|p| p.len() == 2 && p.bytes().all(|b| b.is_ascii_alphabetic()))
        .map(str::to_ascii_uppercase)
}

/// The video's id in a download's page address.
fn video_of(item: &prism_core::model::DownloadItem) -> Option<String> {
    let page = item.media.as_ref()?.page_url.as_deref()?;
    match prism_tube::parse_link(page)? {
        prism_tube::Target::Video { id, .. } => Some(id),
        _ => None,
    }
}

#[uniffi::export]
pub fn tube_stored_video(video: TubeVideo) -> TubeStored {
    video.into()
}

#[uniffi::export]
pub fn tube_stored_song(song: TubeSong) -> TubeStored {
    song.into()
}

/// What a YouTube address leads to; nothing for other sites.
#[uniffi::export]
pub fn tube_target(url: String) -> Option<TubeTarget> {
    prism_tube::parse_link(&url)
}

/// The page address of a video, for sharing and downloading.
#[uniffi::export]
pub fn tube_address(video_id: String) -> String {
    watch_address(&video_id)
}

impl Prism {
    /// The client for the languages and the proxy set right now.
    pub(crate) fn tube(&self) -> Result<Client, PrismError> {
        let s = self.core.settings();
        let t = self.mobile.get().tube;
        let first = |list: [&str; 3]| {
            list.into_iter()
                .map(str::trim)
                .find(|x| !x.is_empty())
                .map(String::from)
        };
        let system = crate::settings::language_of(&self.config.locale);
        let config = ClientConfig {
            language: first([&t.language, &s.general.language, &system])
                .unwrap_or_else(|| "en".into()),
            region: first([&t.region, "", ""])
                .map(|r| r.to_ascii_uppercase())
                .filter(|r| r.len() == 2 && r.bytes().all(|b| b.is_ascii_uppercase()))
                .or_else(|| country(&self.config.locale))
                .unwrap_or_else(|| "US".into()),
        };
        let proxy = self.core.proxy_url_for(HOME);
        let mut kept = self.tube_online.client.lock();
        if let Some((p, c, client)) = &mut *kept
            && *p == proxy
        {
            if *c != config {
                *client = client.with_config(config.clone());
                *c = config;
            }
            return Ok(client.clone());
        }
        let mut b = prism_tube::http_builder();
        if let Some(p) = &proxy {
            b = b.proxy(reqwest::Proxy::all(p).map_err(error_of)?);
        }
        let client = Client::new(b.build().map_err(error_of)?, config.clone());
        *kept = Some((proxy, config, client.clone()));
        Ok(client)
    }

    /// Asks YouTube on the core's threads.
    async fn online<T, F, R>(self: &Arc<Self>, ask: F) -> Result<T, PrismError>
    where
        T: Send + 'static,
        F: FnOnce(Client) -> R + Send + 'static,
        R: Future<Output = Result<T, TubeError>> + Send + 'static,
    {
        let me = self.clone();
        // Also the client is made there: the caller may be the thread that draws.
        self.run(async move { ask(me.tube()?).await.map_err(online_error) })
            .await
    }

    /// Reads or changes the library off the async threads; `changed` tells the open screens.
    pub(crate) async fn tube_db<T, F>(
        self: &Arc<Self>,
        changed: bool,
        f: F,
    ) -> Result<T, PrismError>
    where
        T: Send + 'static,
        F: FnOnce(&prism_tube::Library) -> Result<T, LibraryError> + Send + 'static,
    {
        self.try_library_again();
        let lib = self.tube_library.clone();
        let me = self.clone();
        let out = self
            .blocking(move || {
                f(&lib).map_err(|e| {
                    // Before the answer, so trying it again helps.
                    if matches!(e, LibraryError::Damaged { .. }) {
                        me.mend_library();
                    }
                    library_error(e)
                })
            })
            .await?;
        if changed {
            self.emit(Event::TubeChanged);
        }
        Ok(out)
    }

    /// Looks through the library's file and repairs it when it's damaged. Blocks.
    pub(crate) fn mend_library(&self) {
        match self.tube_library.mend() {
            Ok(false) => {}
            Ok(true) => {
                self.tube_online.told.store(false, Ordering::SeqCst);
                self.emit(Event::TubeChanged);
            }
            Err(e) => {
                tracing::error!("Prism Tube's library isn't repaired: {e}");
                self.emit(Event::TubeChanged);
            }
        }
    }

    /// A temporary library looks after its file now and then, so it comes back on its own. The
    /// call that noticed it doesn't wait.
    fn try_library_again(self: &Arc<Self>) {
        if !matches!(self.tube_library.state(), LibraryState::Temporary { .. }) {
            return;
        }
        let mut last = self.tube_online.reopened.lock();
        if last.is_none_or(|t| t.elapsed() >= REOPEN_EVERY) {
            *last = Some(Instant::now());
            self.handle.spawn(self.clone().tube_reopen());
        }
    }

    /// Fills in what an import couldn't know: ids of channels known by address, pictures of
    /// channels, titles of videos. The library knows what is missing, so it's enough to call this
    /// now and then. Runs behind the screens and gives up quietly.
    pub(crate) fn complete_library(self: &Arc<Self>) {
        self.tube_online.wanted.store(true, Ordering::SeqCst);
        let me = self.clone();
        self.handle.spawn(async move {
            while me.tube_online.wanted.load(Ordering::SeqCst) {
                // The one at work looks at `wanted` again when it ends.
                let Ok(_one) = me.tube_completing.try_lock() else {
                    return;
                };
                me.tube_online.wanted.store(false, Ordering::SeqCst);
                me.complete_once().await;
            }
        });
    }

    async fn complete_once(self: &Arc<Self>) {
        let net = self.network.lock().connection;
        let blocked = *self.tube_online.blocked.lock();
        if !net.online || blocked.is_some_and(|t| t.elapsed() < PAUSE) {
            return;
        }
        // Nothing is missing, or Prism Tube was never opened: not even a client is made.
        let lib = self.tube_library.clone();
        let missing = self.blocking(move || lib.is_incomplete().map_err(library_error));
        if !missing.await.unwrap_or(false) {
            return;
        }
        // A large import would cost hundreds of megabytes of mobile data, all at once or bit by
        // bit with every opened screen.
        if net.metered {
            let mut paid = self.tube_online.paid.lock();
            if paid.is_some_and(|t| t.elapsed() < PAUSE) {
                return;
            }
            *paid = Some(Instant::now());
        }
        let (channels, videos) = if net.metered { (50, 200) } else { (1000, 4000) };
        let Ok(client) = self.tube() else { return };
        // When the screens were told last, and whether something changed since.
        let told = Mutex::new((Instant::now(), false));
        let changed = || {
            let mut told = told.lock();
            told.1 = told.0.elapsed() < CHANGED_EVERY;
            if !told.1 {
                told.0 = Instant::now();
                self.emit(Event::TubeChanged);
            }
        };
        let lib = self.tube_library.clone();
        let end = client.complete(lib, channels, videos, changed).await;
        if told.into_inner().1 {
            self.emit(Event::TubeChanged);
        }
        if let Err(e) = end {
            tracing::info!("the library is completed later: {e}");
            // The next opened screen may go on.
            if net.metered && cut_off(&e) {
                self.tube_online.paid.lock().take();
            }
            if e == TubeError::Blocked {
                *self.tube_online.blocked.lock() = Some(Instant::now());
            }
        }
    }
}

#[uniffi::export]
impl Prism {
    // ----- online ---------------------------------------------------------------------------

    /// Also remembers the search, when that's on.
    pub async fn tube_search(
        self: Arc<Self>,
        query: String,
        filter: TubeSearchFilter,
    ) -> Result<TubeSearchPage, PrismError> {
        self.remember_search(&query).await;
        self.online(move |c| async move { c.search(&query, &filter).await })
            .await
    }

    pub async fn tube_music_search(
        self: Arc<Self>,
        query: String,
        kind: TubeMusicKind,
    ) -> Result<TubeSearchPage, PrismError> {
        self.remember_search(&query).await;
        self.online(move |c| async move { c.music_search(&query, kind).await })
            .await
    }

    /// Words for the search field: own searches first, then YouTube's. Never fails.
    pub async fn tube_suggest(self: Arc<Self>, text: String) -> Vec<TubeSuggestion> {
        let start = text.trim().to_string();
        let mine = {
            let start = start.clone();
            let count = if start.is_empty() { 30 } else { 4 };
            self.tube_db(false, move |l| l.searches(Some(&start), count))
                .await
                .unwrap_or_default()
        };
        let mut out: Vec<TubeSuggestion> = mine
            .into_iter()
            .map(|text| TubeSuggestion { text, mine: true })
            .collect();
        if !start.is_empty() {
            let words = self
                .online(move |c| async move { c.suggestions(&start).await })
                .await
                .unwrap_or_default();
            for text in words {
                if !out.iter().any(|s| s.text.eq_ignore_ascii_case(&text)) {
                    out.push(TubeSuggestion { text, mine: false });
                }
            }
        }
        out.truncate(30);
        out
    }

    pub async fn tube_video(self: Arc<Self>, id: String) -> Result<TubeVideoPage, PrismError> {
        self.online(move |c| async move { c.video(&id).await })
            .await
    }

    /// Comments, further ones, replies or another order: all by their token.
    pub async fn tube_comments(self: Arc<Self>, token: String) -> Result<TubeComments, PrismError> {
        self.online(move |c| async move { c.comments(&token).await })
            .await
    }

    /// Parts to skip while playing. Empty when that's off or nobody marked any.
    pub async fn tube_sponsor_parts(self: Arc<Self>, id: String) -> Vec<TubeSponsorPart> {
        use prism_tube::SponsorCategory as C;
        if !self.mobile.get().tube.skip_sponsors {
            return Vec::new();
        }
        self.online(move |c| async move {
            // The same parts as the download setting removes.
            c.sponsor_segments(&id, &[C::Sponsor, C::SelfPromo, C::Interaction])
                .await
        })
        .await
        .unwrap_or_default()
    }

    /// The next part of any list.
    pub async fn tube_more(self: Arc<Self>, next: String) -> Result<TubeList, PrismError> {
        self.online(move |c| async move { c.more(&next).await })
            .await
    }

    pub async fn tube_channel(
        self: Arc<Self>,
        id: String,
        tab: TubeChannelTab,
    ) -> Result<TubeChannelPage, PrismError> {
        self.online(move |c| async move { c.channel(&id, tab).await })
            .await
    }

    pub async fn tube_channel_search(
        self: Arc<Self>,
        id: String,
        query: String,
    ) -> Result<TubeList, PrismError> {
        self.online(move |c| async move { c.channel_search(&id, &query).await })
            .await
    }

    pub async fn tube_playlist(
        self: Arc<Self>,
        id: String,
    ) -> Result<TubePlaylistPage, PrismError> {
        self.online(move |c| async move { c.playlist(&id).await })
            .await
    }

    /// A playlist as songs with artists and albums.
    pub async fn tube_music_playlist(
        self: Arc<Self>,
        id: String,
    ) -> Result<TubePlaylistPage, PrismError> {
        self.online(move |c| async move { c.music_playlist(&id).await })
            .await
    }

    /// Songs that go well after this one, starting with it.
    pub async fn tube_music_queue(
        self: Arc<Self>,
        song_id: String,
    ) -> Result<TubePlaylistPage, PrismError> {
        self.online(move |c| async move { c.music_queue(&song_id).await })
            .await
    }

    pub async fn tube_album(self: Arc<Self>, id: String) -> Result<TubeAlbumPage, PrismError> {
        self.online(move |c| async move { c.album(&id).await })
            .await
    }

    pub async fn tube_artist(self: Arc<Self>, id: String) -> Result<TubeArtistPage, PrismError> {
        self.online(move |c| async move { c.artist(&id).await })
            .await
    }

    pub async fn tube_genres(self: Arc<Self>) -> Result<Vec<TubeGenre>, PrismError> {
        self.online(|c| async move { c.genres().await }).await
    }

    pub async fn tube_genre(self: Arc<Self>, id: String) -> Result<Vec<TubeShelf>, PrismError> {
        self.online(move |c| async move { c.genre(&id).await })
            .await
    }

    pub async fn tube_discover(
        self: Arc<Self>,
        page: TubeDiscover,
    ) -> Result<Vec<TubeShelf>, PrismError> {
        self.online(move |c| async move { c.discover(page).await })
            .await
    }

    /// What an address leads to, asking YouTube when the address alone doesn't say.
    pub async fn tube_resolve(self: Arc<Self>, url: String) -> Result<TubeTarget, PrismError> {
        self.online(move |c| async move { c.resolve(&url).await })
            .await
    }

    // ----- the library's file ---------------------------------------------------------------

    /// Something is wrong with the file of the library, in words for the user. Answers from the
    /// memory; look again after every [`Event::TubeChanged`].
    pub fn tube_notice(&self) -> Option<Notice> {
        let state = self.tube_library.state();
        if told_once(state) && !self.tube_online.told.swap(true, Ordering::SeqCst) {
            let lib = self.tube_library.clone();
            self.handle.spawn_blocking(move || {
                if let Err(e) = lib.told() {
                    tracing::warn!("the next start mentions the new library again: {e}");
                }
            });
        }
        notice(
            state,
            Says {
                repaired: "The file with your library was damaged. Prism repaired it and nothing is missing.",
                repaired_in_part: "The file with your library was damaged. Prism saved everything it could read, but something may be missing.",
                started_over: "The library was damaged, so Prism started a new one. The damaged file is kept on the device.",
                temporary: "Prism can't open your library right now. Nothing in it is lost, but what you change now is saved only when it opens again.",
            },
        )
    }

    /// The button of a [`Prism::tube_notice`]. True: the saved library is back, together with
    /// what was added meanwhile ([`Event::TubeChanged`] comes too).
    pub async fn tube_reopen(self: Arc<Self>) -> Result<bool, PrismError> {
        let lib = self.tube_library.clone();
        let back = self
            .blocking(move || lib.reopen().map_err(library_error))
            .await?;
        if back {
            self.emit(Event::TubeChanged);
        }
        Ok(back)
    }

    // ----- subscriptions --------------------------------------------------------------------

    /// The last feed as it was saved: something to show at once and without a network.
    pub async fn tube_saved_feed(self: Arc<Self>) -> Vec<TubeVideo> {
        // Prism Tube was opened: an import the app didn't finish goes on.
        self.complete_library();
        self.tube_db(false, |l| l.saved_feed())
            .await
            .unwrap_or_default()
    }

    /// The newest videos of all subscriptions, or of one group. Channels that don't answer keep
    /// the videos of the last feed; an error only comes when none answers.
    pub async fn tube_feed(
        self: Arc<Self>,
        group: Option<i64>,
        refresh: bool,
    ) -> Result<TubeFeed, PrismError> {
        let ids: Vec<String> = self
            .tube_db(false, move |l| match group {
                Some(id) => Ok(l
                    .groups()?
                    .into_iter()
                    .find(|g| g.id == id)
                    .map(|g| g.channel_ids)
                    .unwrap_or_default()),
                None => Ok(l
                    .subscriptions()?
                    .into_iter()
                    .map(|s| s.channel_id)
                    .collect()),
            })
            .await?;
        if ids.is_empty() {
            return Ok(TubeFeed {
                videos: Vec::new(),
                failed: 0,
                problem: None,
            });
        }
        // Full details (durations, live marks) cost ten times more data: only with few channels.
        let details = ids.len() <= 30;
        let mut feed = self
            .online(move |c| async move {
                c.feed(ids, prism_tube::FeedOptions { refresh, details })
                    .await
            })
            .await?;
        let failed = feed.failed.len() as u32;
        let problem = feed.stopped.take().map(|e| online_error(e).into());
        let videos = self
            .tube_db(false, move |l| {
                // Trouble with the saved feed takes nothing from the new one, and the old videos
                // of the silent channels stay where they are.
                let saved = if failed > 0 {
                    l.saved_feed().map(Some)
                } else {
                    Ok(None)
                };
                let kept = saved.and_then(|saved| {
                    if let Some(saved) = saved {
                        feed.keep_saved(saved);
                    }
                    // Unsubscribed while the feed was on its way.
                    l.leave_out_strangers(&mut feed.videos)?;
                    if group.is_none() {
                        l.save_feed(&feed.videos[..feed.videos.len().min(SAVED_FEED)])?;
                    }
                    Ok(())
                });
                if let Err(e) = kept {
                    tracing::warn!("the feed isn't saved for the next start: {e}");
                }
                Ok(feed.videos)
            })
            .await?;
        if problem.is_none() {
            self.complete_library();
        }
        Ok(TubeFeed {
            videos,
            failed,
            problem,
        })
    }

    /// Videos related to those watched lately; empty without a history.
    pub async fn tube_recommendations(
        self: Arc<Self>,
        exclude: Vec<String>,
    ) -> Result<Vec<TubeVideo>, PrismError> {
        let seeds = self.tube_db(false, |l| l.recommendation_seeds(6)).await?;
        if seeds.is_empty() {
            return Ok(Vec::new());
        }
        self.online(move |c| async move { c.recommendations(seeds, exclude, 60).await })
            .await
    }

    pub async fn tube_subscriptions(self: Arc<Self>) -> Result<Vec<TubeSubscription>, PrismError> {
        self.tube_db(false, |l| l.subscriptions()).await
    }

    pub async fn tube_is_subscribed(self: Arc<Self>, channel_id: String) -> bool {
        self.tube_db(false, move |l| l.is_subscribed(&channel_id))
            .await
            .unwrap_or(false)
    }

    pub async fn tube_subscribe(
        self: Arc<Self>,
        channel_id: String,
        name: String,
        avatar: Option<String>,
    ) -> Result<(), PrismError> {
        self.tube_db(true, move |l| {
            l.subscribe(&channel_id, &name, avatar.as_deref()).map(drop)
        })
        .await
    }

    pub async fn tube_unsubscribe(self: Arc<Self>, channel_id: String) -> Result<(), PrismError> {
        self.tube_db(true, move |l| l.unsubscribe(&channel_id).map(drop))
            .await
    }

    pub async fn tube_groups(self: Arc<Self>) -> Result<Vec<TubeGroup>, PrismError> {
        self.tube_db(false, |l| l.groups()).await
    }

    /// A new group (`id` missing) or other channels or another name of one.
    pub async fn tube_save_group(
        self: Arc<Self>,
        id: Option<i64>,
        name: String,
        channel_ids: Vec<String>,
    ) -> Result<(), PrismError> {
        self.tube_db(true, move |l| {
            let id = match id {
                Some(id) => {
                    l.rename_group(id, &name)?;
                    id
                }
                None => l.create_group(&name)?.id,
            };
            l.set_group_channels(id, &channel_ids)
        })
        .await
    }

    pub async fn tube_delete_group(self: Arc<Self>, id: i64) -> Result<(), PrismError> {
        self.tube_db(true, move |l| l.delete_group(id)).await
    }

    // ----- history --------------------------------------------------------------------------

    /// Where the player is, every few seconds and when it stops. Nothing is kept when the
    /// history is off.
    pub async fn tube_save_position(self: Arc<Self>, video: TubeStored, position: u32) {
        if self.mobile.get().tube.history {
            let _ = self
                .tube_db(false, move |l| l.save_position(&video, position))
                .await;
        }
    }

    pub async fn tube_set_watched(
        self: Arc<Self>,
        video: TubeStored,
        watched: bool,
    ) -> Result<(), PrismError> {
        self.tube_db(true, move |l| l.set_watched(&video, watched))
            .await
    }

    pub async fn tube_history(
        self: Arc<Self>,
        search: Option<String>,
        offset: u32,
        limit: u32,
    ) -> Result<Vec<TubeWatched>, PrismError> {
        self.tube_db(false, move |l| {
            l.history(search.as_deref(), offset, limit.min(500))
        })
        .await
    }

    pub async fn tube_forget_video(self: Arc<Self>, video_id: String) -> Result<(), PrismError> {
        self.tube_db(true, move |l| l.remove_from_history(&video_id).map(drop))
            .await
    }

    pub async fn tube_clear_history(self: Arc<Self>) -> Result<(), PrismError> {
        self.tube_db(true, |l| l.clear_history()).await
    }

    pub async fn tube_forget_search(self: Arc<Self>, text: String) -> Result<(), PrismError> {
        self.tube_db(false, move |l| l.remove_search(&text)).await
    }

    pub async fn tube_clear_searches(self: Arc<Self>) -> Result<(), PrismError> {
        self.tube_db(true, |l| l.clear_searches()).await
    }

    /// What Prism knows about the videos of a list. Videos without anything are left out.
    pub async fn tube_marks(self: Arc<Self>, video_ids: Vec<String>) -> Vec<TubeMark> {
        let core = self.core.clone();
        self.tube_db(false, move |l| {
            let items = core.bootstrap_items();
            let progress = l.progress(&video_ids)?;
            let wanted: std::collections::HashSet<&String> = video_ids.iter().collect();
            let mut saved = std::collections::HashMap::new();
            for i in items.iter().filter(|i| !i.trashed) {
                if let Some(id) = video_of(i).filter(|id| wanted.contains(id)) {
                    let done = i.status == prism_core::model::Status::Completed;
                    let kept = saved.entry(id).or_insert((i.id.clone(), done));
                    if done && !kept.1 {
                        *kept = (i.id.clone(), true);
                    }
                }
            }
            Ok(video_ids
                .iter()
                .filter_map(|id| {
                    let p = progress.iter().find(|p| p.video_id == *id);
                    let s = saved.get(id);
                    (p.is_some() || s.is_some()).then(|| TubeMark {
                        video_id: id.clone(),
                        position: p.map_or(0, |p| p.position),
                        duration: p.and_then(|p| p.duration),
                        watched: p.is_some_and(|p| p.watched),
                        item_id: s.map(|s| s.0.clone()),
                        downloaded: s.is_some_and(|s| s.1),
                    })
                })
                .collect())
        })
        .await
        .unwrap_or_default()
    }

    // ----- own playlists --------------------------------------------------------------------

    pub async fn tube_own_playlists(self: Arc<Self>) -> Result<Vec<TubeOwnPlaylist>, PrismError> {
        self.tube_db(false, |l| l.playlists()).await
    }

    pub async fn tube_own_playlist_videos(
        self: Arc<Self>,
        id: String,
    ) -> Result<Vec<TubeStored>, PrismError> {
        self.tube_db(false, move |l| l.playlist_videos(&id)).await
    }

    pub async fn tube_create_playlist(
        self: Arc<Self>,
        name: String,
    ) -> Result<TubeOwnPlaylist, PrismError> {
        self.tube_db(true, move |l| l.create_playlist(&name)).await
    }

    pub async fn tube_rename_playlist(
        self: Arc<Self>,
        id: String,
        name: String,
    ) -> Result<(), PrismError> {
        self.tube_db(true, move |l| l.rename_playlist(&id, &name))
            .await
    }

    /// Can be undone with [`Prism::tube_restore_playlist`].
    pub async fn tube_delete_playlist(self: Arc<Self>, id: String) -> Result<(), PrismError> {
        self.tube_db(true, move |l| l.delete_playlist(&id)).await
    }

    pub async fn tube_restore_playlist(self: Arc<Self>, id: String) -> Result<(), PrismError> {
        self.tube_db(true, move |l| l.restore_playlist(&id)).await
    }

    /// Adds to the end, or before `position` (undoing a removal). Says how many were new.
    pub async fn tube_add_to_playlist(
        self: Arc<Self>,
        id: String,
        videos: Vec<TubeStored>,
        position: Option<u32>,
    ) -> Result<u32, PrismError> {
        self.tube_db(true, move |l| l.add_to_playlist(&id, &videos, position))
            .await
    }

    pub async fn tube_remove_from_playlist(
        self: Arc<Self>,
        id: String,
        video_ids: Vec<String>,
    ) -> Result<(), PrismError> {
        self.tube_db(true, move |l| {
            l.remove_from_playlist(&id, &video_ids).map(drop)
        })
        .await
    }

    pub async fn tube_move_in_playlist(
        self: Arc<Self>,
        id: String,
        video_id: String,
        to: u32,
    ) -> Result<(), PrismError> {
        self.tube_db(true, move |l| l.move_in_playlist(&id, &video_id, to))
            .await
    }

    /// Ids of the own playlists the video is in.
    pub async fn tube_playlists_with(self: Arc<Self>, video_id: String) -> Vec<String> {
        self.tube_db(false, move |l| l.playlists_with(&video_id))
            .await
            .unwrap_or_default()
    }

    pub async fn tube_set_liked(
        self: Arc<Self>,
        video: TubeStored,
        liked: bool,
    ) -> Result<(), PrismError> {
        self.tube_db(true, move |l| l.set_liked(&video, liked))
            .await
    }

    // ----- import and export ----------------------------------------------------------------

    /// Adds subscriptions, playlists and history from a file of Google Takeout, NewPipe,
    /// FreeTube, an OPML reader or Prism. Nothing already here is changed. Names, pictures and
    /// channels known only by an address come later on their own, also after a restart, each time
    /// with [`Event::TubeChanged`].
    pub async fn tube_import(self: Arc<Self>, path: String) -> Result<TubeImport, PrismError> {
        let (r, looking_up) = self
            .tube_db(true, move |l| {
                let r = l.import_file(&PathBuf::from(path))?;
                Ok((r, l.lookups_left().unwrap_or(0)))
            })
            .await?;
        // The user waits for this one, also on mobile data.
        self.tube_online.paid.lock().take();
        self.complete_library();
        Ok(TubeImport {
            subscriptions_added: r.subscriptions_added,
            subscriptions_known: r.subscriptions_known,
            groups_added: r.groups_added,
            playlists_added: r.playlists_added,
            videos_added: r.videos_added,
            history_added: r.history_added,
            ignored: r.ignored,
            looking_up,
        })
    }

    /// Writes a file for a backup or another app into `path`.
    pub async fn tube_export(
        self: Arc<Self>,
        kind: TubeExport,
        path: String,
    ) -> Result<(), PrismError> {
        let text = self
            .tube_db(false, move |l| match kind {
                TubeExport::Prism => l.export_json(),
                TubeExport::Opml => l.export_opml(),
            })
            .await?;
        self.blocking(move || {
            let saved = std::fs::write(&path, text)
                .and_then(|()| prism_engine::nothing_lost(path.as_ref()));
            saved.map_err(|e| {
                tracing::warn!("export not saved: {e}");
                if e.kind() == std::io::ErrorKind::StorageFull {
                    fail("There isn't enough space on the device.", Fix::FreeSpace)
                } else {
                    fail("The file couldn't be saved.", Fix::None)
                }
            })
        })
        .await
    }
}

/// A word for the search field; `mine`: searched before on this device.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct TubeSuggestion {
    pub text: String,
    pub mine: bool,
}

impl Prism {
    async fn remember_search(self: &Arc<Self>, query: &str) {
        if self.mobile.get().tube.search_history {
            let query = query.to_string();
            let _ = self.tube_db(false, move |l| l.add_search(&query)).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_country_comes_from_the_systems_language() {
        assert_eq!(country("cs-CZ").as_deref(), Some("CZ"));
        assert_eq!(country("zh-Hant-TW").as_deref(), Some("TW"));
        assert_eq!(country("en_US").as_deref(), Some("US"));
        assert_eq!(country("cs"), None);
    }

    #[test]
    fn a_damaged_library_is_put_aside() {
        let dir = tempfile::tempdir().unwrap();
        let damaged = b"not a database at all, just text";
        std::fs::write(dir.path().join("tube.db"), damaged).unwrap();
        let lib = open_library(dir.path()).unwrap();
        assert_eq!(lib.state(), LibraryState::StartedOver);
        lib.create_playlist("One").unwrap();
        lib.told().unwrap();
        let kept = std::fs::read_dir(dir.path()).unwrap().flatten().any(|f| {
            f.file_name().to_string_lossy().starts_with("tube.bad-")
                && std::fs::read(f.path()).unwrap() == damaged
        });
        assert!(kept);
        drop(lib);
        let again = open_library(dir.path()).unwrap();
        assert_eq!(again.state(), LibraryState::Saved);
        assert!(again.playlists().unwrap().iter().any(|p| p.name == "One"));
    }

    #[test]
    fn trouble_with_the_library_is_said_with_the_right_button() {
        let say = |state| {
            let says = Says {
                repaired: "repaired",
                repaired_in_part: "part",
                started_over: "damaged",
                temporary: "temporary",
            };
            notice(state, says)
        };
        assert_eq!(say(LibraryState::Saved), None);
        let full = say(LibraryState::Temporary { no_space: true }).unwrap();
        assert_eq!(
            (full.text.key.as_str(), full.fix),
            ("temporary", Fix::FreeSpace)
        );
        let locked = say(LibraryState::Temporary { no_space: false }).unwrap();
        assert_eq!(locked.fix, Fix::Retry);
        for (state, key) in [
            (LibraryState::StartedOver, "damaged"),
            (LibraryState::Repaired { whole: true }, "repaired"),
            (LibraryState::Repaired { whole: false }, "part"),
        ] {
            let n = say(state).unwrap();
            assert_eq!((n.text.key.as_str(), n.fix), (key, Fix::None));
        }
        let PrismError::Failed { text, fix, .. } = library_error(LibraryError::NoSpace);
        assert_eq!(fix, Fix::FreeSpace);
        assert_eq!(text.key, "There isn't enough space on the device.");
    }

    /// Every start looks for something to complete, also where Prism Tube was never opened.
    #[test]
    fn a_library_with_nothing_missing_asks_nobody() {
        let dir = tempfile::tempdir().unwrap();
        let prism = crate::browser::tests::start(dir.path());
        // Whatever is asked after all ends here and not at YouTube.
        let dead = serde_json::json!({"proxy": {"mode": "socks5", "address": "127.0.0.1:9"}});
        prism.core.update_settings(&dead).unwrap();
        prism.set_connection(crate::Connection {
            online: true,
            ..Default::default()
        });
        let asked = || {
            prism.handle.block_on(prism.complete_once());
            prism.tube_online.client.lock().is_some()
        };
        assert!(!asked());
        let lib = &prism.tube_library;
        let channel = |n: u32| format!("UC{n:022}");
        lib.subscribe(&channel(1), "One", Some("https://yt3.ggpht.com/a"))
            .unwrap();
        let video = TubeStored {
            id: "video000001".into(),
            title: "T".into(),
            ..Default::default()
        };
        lib.save_position(&video, 60).unwrap();
        assert!(!asked());
        lib.subscribe(&channel(2), "Two", None).unwrap();
        assert!(asked());
        // The network didn't work, so the next start tries it again.
        assert_eq!(lib.is_incomplete(), Ok(true));
    }

    /// The app asks on the thread that draws. Reading the certificates for a client takes long
    /// enough to be seen there.
    #[test]
    fn a_call_makes_no_client_on_the_thread_that_asks() {
        let dir = tempfile::tempdir().unwrap();
        let prism = crate::browser::tests::start(dir.path());
        let held = prism.tube_online.client.lock();
        let (done, answer) = std::sync::mpsc::channel();
        let me = prism.clone();
        std::thread::spawn(move || {
            let mut call = std::pin::pin!(me.tube_genres());
            let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
            let _ = done.send(call.as_mut().poll(&mut cx).is_pending());
        });
        let first = answer.recv_timeout(Duration::from_secs(20));
        drop(held);
        assert_eq!(first, Ok(true));
    }

    /// Every opened screen asks for another go, and all of them together must not cost more
    /// mobile data than one.
    #[test]
    fn mobile_data_pays_for_one_go_at_a_time() {
        let dir = tempfile::tempdir().unwrap();
        let prism = crate::browser::tests::start(dir.path());
        let dead = serde_json::json!({"proxy": {"mode": "socks5", "address": "127.0.0.1:9"}});
        prism.core.update_settings(&dead).unwrap();
        let connect = |metered: bool| {
            prism.set_connection(crate::Connection {
                online: true,
                metered,
                ..Default::default()
            });
        };
        let asked = || {
            prism.tube_online.client.lock().take();
            prism.handle.block_on(prism.complete_once());
            prism.tube_online.client.lock().is_some()
        };
        let library = &prism.tube_library;
        library
            .subscribe(&format!("UC{:022}", 1), "", None)
            .unwrap();
        connect(true);
        // Here every go ends at a proxy that isn't there. One the network broke didn't pay.
        assert!(asked() && asked());
        *prism.tube_online.paid.lock() = Some(Instant::now());
        assert!(!asked());
        // Wi-Fi costs nothing, and somebody who has just imported a file waits for it.
        connect(false);
        assert!(asked());
        connect(true);
        assert!(!asked());
        let file = dir.path().join("s.json");
        let rows = r#"{"subscriptions":[{"url":"https://www.youtube.com/@name","name":"N"}]}"#;
        std::fs::write(&file, rows).unwrap();
        prism.tube_online.client.lock().take();
        let import = prism.clone().tube_import(path_text(&file));
        prism.handle.block_on(import).unwrap();
        // The import starts a go of its own.
        let end = Instant::now() + Duration::from_secs(20);
        while prism.tube_online.client.lock().is_none() {
            assert!(Instant::now() < end, "nobody asks about the import");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The library may break at a start for something else, a day before anybody opens Prism Tube.
    #[test]
    fn the_new_library_is_mentioned_until_somebody_hears_it() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        std::fs::create_dir_all(&data).unwrap();
        for name in ["tube.db", "browser.db"] {
            std::fs::write(data.join(name), "no database ".repeat(500)).unwrap();
        }
        let run = |look: bool| {
            let prism = crate::browser::tests::start(dir.path());
            let said = look.then(|| [prism.tube_notice(), prism.browser_notice()]);
            prism.shutdown();
            said.map(|said| said.map(|n| n.is_some()))
        };
        assert_eq!(run(false), None);
        assert_eq!(run(true), Some([true, true]));
        assert_eq!(run(true), Some([false, false]));
    }

    #[test]
    fn only_a_go_that_the_network_broke_is_free() {
        assert!(cut_off(&TubeError::Offline) && cut_off(&TubeError::Timeout));
        assert!(!cut_off(&TubeError::Blocked) && !cut_off(&TubeError::Changed));
    }

    /// The sentence itself says which file to choose.
    #[test]
    fn a_wrong_file_says_which_one_is_right() {
        let dir = tempfile::tempdir().unwrap();
        let lib = prism_tube::Library::open(&dir.path().join("tube.db")).unwrap();
        for (name, data, word) in [
            ("a.txt", "", "empty"),
            ("a.txt", "Dear diary", "Google Takeout"),
            ("newpipe.db", "SQLite format 3\0", "Export"),
            ("a.zip", "PK\x03\x04 broken", "damaged"),
        ] {
            let path = dir.path().join(name);
            std::fs::write(&path, data).unwrap();
            let PrismError::Failed { text, .. } =
                library_error(lib.import_file(&path).unwrap_err());
            assert!(text.key.contains(word), "{name}: {}", text.key);
        }
    }

    /// These texts used to be about the list of downloads and a folder for files.
    #[test]
    fn troubles_with_the_library_talk_about_the_library() {
        let detail = "database disk image is malformed".to_string();
        let PrismError::Failed { text, .. } = library_error(LibraryError::Damaged { detail });
        assert!(text.key.contains("your library"), "{}", text.key);
        let detail = "disk I/O error".to_string();
        let PrismError::Failed { fix, .. } = library_error(LibraryError::Storage { detail });
        assert_eq!(fix, Fix::Retry);
    }
}
