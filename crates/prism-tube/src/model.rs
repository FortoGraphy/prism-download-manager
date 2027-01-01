//! What the screens show. Plain data only, see the crate docs.

use serde::{Deserialize, Serialize};

/// Two sizes of one picture, both `https`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Thumbnail {
    /// For lists: about 340 px wide for videos, 226 px for avatars and covers.
    pub small: String,
    /// For cards over the whole width, the player and page headers. Videos can have black bars
    /// above and below in it, so it should be cut to the shape of its frame.
    pub large: String,
}

/// Who published something. `id` is missing where YouTube shows only the name.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelRef {
    pub id: Option<String>,
    pub name: String,
    pub avatar: Option<Thumbnail>,
    pub verified: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VideoKind {
    #[default]
    Video,
    Short,
    /// On air right now.
    Live,
    /// A stream or premiere that hasn't started.
    Upcoming,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoItem {
    pub id: String,
    pub title: String,
    pub channel: Option<ChannelRef>,
    pub thumbnail: Thumbnail,
    /// Seconds. Missing for live streams, shorts and quick feeds.
    pub duration: Option<u32>,
    /// Views; for live and upcoming videos the people watching or waiting.
    pub views: Option<u64>,
    /// The same as YouTube writes it ("23M views"), in the content language.
    pub views_text: Option<String>,
    /// Known for feeds and video pages only.
    pub published_at: Option<i64>,
    /// "2 days ago", in the content language.
    pub published_text: Option<String>,
    pub kind: VideoKind,
    /// When an upcoming video starts.
    pub starts_at: Option<i64>,
    /// "New", "4K", "CC"…, in the content language.
    pub badges: Vec<String>,
    pub description: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PlaylistKind {
    #[default]
    Playlist,
    /// Made by YouTube around one video, without an end.
    Mix,
    Album,
    Podcast,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistItem {
    pub id: String,
    pub title: String,
    pub channel: Option<ChannelRef>,
    pub thumbnail: Thumbnail,
    pub count: Option<u32>,
    /// "18 videos", in the content language.
    pub count_text: Option<String>,
    pub first_video_id: Option<String>,
    pub kind: PlaylistKind,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelItem {
    pub id: String,
    pub name: String,
    /// "@BlenderStudio"
    pub handle: Option<String>,
    pub avatar: Option<Thumbnail>,
    pub subscribers: Option<u64>,
    pub subscribers_text: Option<String>,
    pub description: Option<String>,
    pub verified: bool,
}

/// An artist or album a song points to. `id` opens [`crate::Client::artist`] or
/// [`crate::Client::album`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MusicRef {
    pub id: Option<String>,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SongItem {
    /// A normal video id, playable like any video.
    pub id: String,
    pub title: String,
    pub artists: Vec<MusicRef>,
    pub album: Option<MusicRef>,
    pub thumbnail: Thumbnail,
    pub duration: Option<u32>,
    pub plays: Option<u64>,
    pub plays_text: Option<String>,
    pub explicit: bool,
    /// A music video rather than the album recording.
    pub is_video: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumItem {
    /// Opens [`crate::Client::album`].
    pub id: String,
    pub title: String,
    pub artists: Vec<MusicRef>,
    pub year: Option<String>,
    /// "Album", "Single", "EP", in the content language.
    pub type_text: Option<String>,
    pub thumbnail: Thumbnail,
    pub explicit: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtistItem {
    /// Opens [`crate::Client::artist`].
    pub id: String,
    pub name: String,
    pub thumbnail: Thumbnail,
    /// Subscribers or monthly listeners, as YouTube writes it.
    pub audience_text: Option<String>,
}

/// One row of any list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "type", content = "item")]
pub enum Item {
    Video(VideoItem),
    Channel(ChannelItem),
    Playlist(PlaylistItem),
    Song(SongItem),
    Album(AlbumItem),
    Artist(ArtistItem),
}

impl Item {
    pub fn id(&self) -> &str {
        match self {
            Item::Video(v) => &v.id,
            Item::Channel(c) => &c.id,
            Item::Playlist(p) => &p.id,
            Item::Song(s) => &s.id,
            Item::Album(a) => &a.id,
            Item::Artist(a) => &a.id,
        }
    }
}

/// A piece of a list. `next` goes to [`crate::Client::more`]; without it the list ended.
/// YouTube repeats some rows of earlier pages, an app that needs unique ones has to skip them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemPage {
    pub items: Vec<Item>,
    pub next: Option<String>,
}

/// A titled row of items on a start page or an artist page.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Shelf {
    /// Empty when YouTube gives the first items no title.
    pub title: String,
    pub items: Vec<Item>,
    /// The whole shelf, for [`crate::Client::more`].
    pub next: Option<String>,
}

// ----- search -------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SearchKind {
    #[default]
    All,
    Videos,
    Shorts,
    Channels,
    Playlists,
    Movies,
}

/// YouTube dropped sorting by date and rating: it still accepts them but ignores them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SearchSort {
    #[default]
    Relevance,
    /// Most views first.
    Popularity,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SearchDuration {
    #[default]
    Any,
    /// Under 3 minutes.
    Short,
    /// 3 to 20 minutes.
    Medium,
    /// Over 20 minutes.
    Long,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SearchDate {
    #[default]
    Any,
    Today,
    ThisWeek,
    ThisMonth,
    ThisYear,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SearchFeature {
    Live,
    Hd,
    FourK,
    Hdr,
    Subtitles,
    CreativeCommons,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SearchFilter {
    pub kind: SearchKind,
    pub sort: SearchSort,
    pub duration: SearchDuration,
    pub date: SearchDate,
    pub features: Vec<SearchFeature>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MusicKind {
    #[default]
    All,
    Songs,
    Videos,
    Albums,
    Artists,
    /// Made by YouTube Music.
    FeaturedPlaylists,
    /// Made by people.
    Playlists,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchPage {
    pub items: Vec<Item>,
    pub next: Option<String>,
    /// YouTube fixed a typo and shows results for this instead.
    pub corrected_query: Option<String>,
}

// ----- video --------------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Chapter {
    pub title: String,
    /// Seconds from the start.
    pub start: u32,
    pub thumbnail: Option<Thumbnail>,
}

/// Whether YouTube lets anyone play the video.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Playability {
    /// Nothing stands in the way that the page would know about.
    #[default]
    Playable,
    /// Not on air yet, see [`VideoPage::starts_at`].
    NotStarted,
    AgeRestricted,
    Private,
    /// Members only, a film to buy, blocked in the country…; see
    /// [`VideoPage::playability_reason`].
    Unavailable,
    /// YouTube asks for a sign-in or a bot check.
    Blocked,
    /// YouTube didn't say.
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoPage {
    pub id: String,
    pub title: String,
    /// Plain text with whole links and timestamps ("1:23").
    pub description: String,
    pub channel: Option<ChannelItem>,
    pub thumbnail: Thumbnail,
    pub duration: Option<u32>,
    /// Views; for live and upcoming videos the people watching or waiting.
    pub views: Option<u64>,
    pub views_text: Option<String>,
    pub likes: Option<u64>,
    pub likes_text: Option<String>,
    pub published_at: Option<i64>,
    /// The date as YouTube writes it, in the content language.
    pub published_text: Option<String>,
    /// YouTube's category, in English ("Film & Animation").
    pub category: Option<String>,
    pub kind: VideoKind,
    pub starts_at: Option<i64>,
    pub playability: Playability,
    /// YouTube's sentence for anything but `Playable`, in English.
    pub playability_reason: Option<String>,
    pub chapters: Vec<Chapter>,
    pub related: Vec<Item>,
    /// More related videos, for [`crate::Client::more`].
    pub related_next: Option<String>,
    /// For [`crate::Client::comments`]. Missing when comments are turned off.
    pub comments: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Comment {
    pub id: String,
    pub text: String,
    /// The handle ("@name").
    pub author: String,
    pub author_id: Option<String>,
    pub author_avatar: Option<Thumbnail>,
    pub author_verified: bool,
    /// Written by the channel the video belongs to.
    pub by_owner: bool,
    pub published_text: Option<String>,
    pub likes: Option<u64>,
    pub likes_text: Option<String>,
    /// The channel gave it a heart.
    pub hearted: bool,
    pub pinned: bool,
    pub reply_count: u32,
    /// The replies, for [`crate::Client::comments`].
    pub replies: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommentPage {
    pub comments: Vec<Comment>,
    pub next: Option<String>,
    /// How many there are in total; on the first page only.
    pub count: Option<u64>,
    /// "Top" and "Newest"; on the first page only.
    pub sorts: Vec<SortChoice>,
}

/// One way to order a list. `token` goes to the method the list came from
/// ([`crate::Client::comments`] or [`crate::Client::more`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SortChoice {
    /// In the content language.
    pub label: String,
    pub token: String,
    pub selected: bool,
}

// ----- channels and playlists ---------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChannelTab {
    Home,
    #[default]
    Videos,
    Shorts,
    Live,
    Playlists,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelPage {
    pub channel: ChannelItem,
    pub banner: Option<Thumbnail>,
    /// "299 videos", in the content language.
    pub video_count_text: Option<String>,
    /// The tabs this channel has, in YouTube's order.
    pub tabs: Vec<ChannelTab>,
    pub tab: ChannelTab,
    pub items: Vec<Item>,
    pub next: Option<String>,
    /// Latest, popular, oldest; empty when YouTube offers no order for the tab.
    pub sorts: Vec<SortChoice>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistPage {
    pub id: String,
    pub title: String,
    pub description: Option<String>,
    pub channel: Option<ChannelRef>,
    pub thumbnail: Thumbnail,
    pub count: Option<u32>,
    /// "43 videos", in the content language.
    pub count_text: Option<String>,
    pub kind: PlaylistKind,
    /// Videos, or songs when it comes from YouTube Music.
    pub items: Vec<Item>,
    pub next: Option<String>,
}

// ----- music --------------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumPage {
    pub album: AlbumItem,
    /// The playlist with the album's songs, for downloading it whole.
    pub playlist_id: Option<String>,
    pub description: Option<String>,
    /// "14 songs • 1 hour, 1 minute", in the content language.
    pub summary_text: Option<String>,
    pub songs: Vec<SongItem>,
    /// Other versions and similar albums.
    pub shelves: Vec<Shelf>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtistPage {
    pub artist: ArtistItem,
    pub description: Option<String>,
    /// Top songs, albums, singles, videos, similar artists…
    pub shelves: Vec<Shelf>,
}

/// A mood or genre of YouTube Music. `id` opens [`crate::Client::genre`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Genre {
    pub id: String,
    pub title: String,
    /// The stripe colour YouTube gives it, 0xRRGGBB.
    pub color: Option<u32>,
}

// ----- home ---------------------------------------------------------------------------------

/// Pages with something new for people without an account. YouTube has no general trending page
/// any more and its own home page is empty without a sign-in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DiscoverPage {
    /// Streams on air, recent and upcoming, by region.
    Live,
    /// Sport: live, trending, highlights.
    Sports,
    /// Playlists of hits and charts by YouTube itself.
    Hits,
    /// The start page of YouTube Music.
    Music,
    /// New albums, trending songs and new music videos.
    MusicExplore,
    /// Charts of the region: playlists of top videos and the top artists.
    MusicCharts,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedOptions {
    /// Ask again even when the answer from the last minutes is still good.
    pub refresh: bool,
    /// Also durations, live marks and view texts. About ten times more data per channel.
    pub details: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedFailure {
    pub channel_id: String,
    pub error: crate::TubeError,
}

/// The newest videos of the channels asked for, newest first.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Feed {
    pub videos: Vec<VideoItem>,
    /// Channels that didn't answer. The rest of the feed is complete.
    pub failed: Vec<FeedFailure>,
    /// Why the others weren't even asked: YouTube blocks or the network is gone.
    pub stopped: Option<crate::TubeError>,
}

/// The most videos a feed has, the newest ones.
pub const FEED_LIMIT: usize = 1000;

/// What YouTube said about videos known only by their ids.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoDetails {
    pub found: Vec<VideoItem>,
    /// Removed, private or never there.
    pub missing: Vec<String>,
    /// Those whose answer didn't come or made no sense, and why.
    pub lost: Vec<(String, crate::TubeError)>,
    /// Why the rest wasn't asked about.
    pub stopped: Option<crate::TubeError>,
}

// ----- SponsorBlock -------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SponsorCategory {
    Sponsor,
    SelfPromo,
    Interaction,
    Intro,
    Outro,
    Preview,
    Hook,
    Filler,
    MusicOfftopic,
    /// The moment people come for, not something to skip.
    Highlight,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SponsorAction {
    #[default]
    Skip,
    Mute,
    /// A point to jump to ([`SponsorCategory::Highlight`]).
    Point,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SponsorSegment {
    /// Seconds.
    pub start: f64,
    pub end: f64,
    pub category: SponsorCategory,
    pub action: SponsorAction,
}
