//! YouTube Music. Its rows carry everything but the title as one line of text with links
//! ("Daft Punk • Discovery • 5:21"), and only the links say which part is what.

use super::Context;
use crate::json::*;
use crate::link::{is_album_id, is_channel_id, is_playlist_id, is_video_id};
use crate::model::*;
use crate::next::Next;
use crate::numbers::{count, duration};
use crate::thumbs::{thumbnail, video_thumbnail};
use serde_json::Value;

/// The parts of a line under a title.
#[derive(Default)]
struct Line {
    artists: Vec<MusicRef>,
    album: Option<MusicRef>,
    duration: Option<u32>,
    year: Option<String>,
    /// Texts without a link, in order: the kind of the row, counts, names.
    texts: Vec<String>,
}

impl Line {
    fn read(&mut self, v: Option<&Value>) {
        let Some(runs) = v.and_then(|v| v.get("runs")).and_then(Value::as_array) else {
            return;
        };
        let is_dot = |run: &Value| {
            run.get("text")
                .and_then(text)
                .as_deref()
                .is_some_and(|t| t == "•" || t == "·")
        };
        for part in runs.split(is_dot) {
            let linked: Vec<(MusicRef, &str)> = part.iter().filter_map(link).collect();
            for (what, page) in &linked {
                match *page {
                    "MUSIC_PAGE_TYPE_ALBUM" => self.album = Some(what.clone()),
                    _ => self.artists.push(what.clone()),
                }
            }
            if !linked.is_empty() {
                continue;
            }
            let words: String = part
                .iter()
                .filter_map(|r| r.get("text").and_then(Value::as_str))
                .collect();
            let words = words.trim();
            if let Some(seconds) = duration(words) {
                self.duration = Some(seconds);
            } else if words.len() == 4 && words.bytes().all(|b| b.is_ascii_digit()) {
                self.year = Some(words.to_string());
            } else if !words.is_empty() {
                self.texts.push(words.to_string());
            }
        }
    }

    /// "1.2B plays", "25 songs".
    fn counted(&self) -> Option<&String> {
        self.texts
            .iter()
            .rev()
            .find(|t| t.chars().next().is_some_and(char::is_numeric))
    }

    /// The word for the kind of the row ("Album", "Playlist"), when it is there.
    fn kind(&self) -> Option<&String> {
        self.texts
            .first()
            .filter(|t| !t.chars().next().is_some_and(char::is_numeric))
    }

    /// Names without a link: everything after the kind that isn't a count. Lists of songs alone
    /// don't say the kind, there a single text next to the album is the artist.
    fn names(&self) -> Vec<MusicRef> {
        let words: Vec<&String> = self
            .texts
            .iter()
            .filter(|t| !t.chars().next().is_some_and(char::is_numeric))
            .collect();
        let kind = usize::from(words.len() != 1 || self.album.is_none());
        words
            .into_iter()
            .skip(kind)
            .map(|t| MusicRef {
                id: None,
                name: t.clone(),
            })
            .collect()
    }
}

/// A name with a link to an artist, a channel or an album.
fn link(run: &Value) -> Option<(MusicRef, &str)> {
    let target = run.get("navigationEndpoint")?.get("browseEndpoint")?;
    let id = target.get("browseId")?.as_str()?;
    let page = find_str(target, "pageType").unwrap_or_default();
    let known = page == "MUSIC_PAGE_TYPE_ALBUM" || is_channel_id(id);
    known.then(|| {
        let name = run.get("text").and_then(text).unwrap_or_default();
        let id = Some(id.to_string());
        (MusicRef { id, name }, page)
    })
}

/// What all shapes of a row come down to.
struct Parts<'a> {
    title: String,
    /// Where a tap leads.
    target: Option<&'a Value>,
    line: Line,
    thumbnail: Option<Thumbnail>,
    explicit: bool,
}

impl Parts<'_> {
    fn build(self, cx: Context) -> Option<Item> {
        let Parts {
            title,
            target,
            line,
            thumbnail,
            explicit,
        } = self;
        let target = target?;
        let counted = line.counted().cloned();
        let number = counted.as_deref().and_then(|t| count(t, cx.language));
        if let Some(browse) = target.get("browseEndpoint") {
            let id = browse.get("browseId")?.as_str()?;
            let kind = line.kind().cloned();
            if is_album_id(id) {
                let artists = if line.artists.is_empty() {
                    line.names()
                } else {
                    line.artists
                };
                return Some(Item::Album(AlbumItem {
                    id: id.to_string(),
                    title,
                    artists,
                    year: line.year,
                    type_text: kind,
                    thumbnail: thumbnail?,
                    explicit,
                }));
            }
            if is_channel_id(id) {
                return Some(Item::Artist(ArtistItem {
                    id: id.to_string(),
                    name: title,
                    thumbnail: thumbnail.unwrap_or_default(),
                    audience_text: counted,
                }));
            }
            let id = id.strip_prefix("VL").filter(|id| is_playlist_id(id))?;
            let author = line.artists.first().cloned().or_else(|| line.names().pop());
            return Some(Item::Playlist(playlist(
                id, title, author, counted, number, thumbnail?,
            )));
        }
        let watch = target
            .get("watchEndpoint")
            .or_else(|| target.get("watchPlaylistEndpoint"))?;
        let Some(id) = watch.get("videoId").and_then(Value::as_str) else {
            // A mix starts playing at once and has no page of its own.
            let id = watch.get("playlistId")?.as_str()?;
            return is_playlist_id(id).then_some(Item::Playlist(playlist(
                id, title, None, counted, number, thumbnail?,
            )));
        };
        if !is_video_id(id) {
            return None;
        }
        let artists = if line.artists.is_empty() {
            line.names()
        } else {
            line.artists
        };
        Some(Item::Song(SongItem {
            id: id.to_string(),
            title,
            artists,
            album: line.album,
            thumbnail: thumbnail.unwrap_or_else(|| video_thumbnail(id)),
            duration: line.duration,
            plays: number,
            plays_text: counted,
            explicit,
            is_video: is_video(watch),
        }))
    }
}

fn playlist(
    id: &str,
    title: String,
    author: Option<MusicRef>,
    counted: Option<String>,
    number: Option<u64>,
    thumbnail: Thumbnail,
) -> PlaylistItem {
    let mix = id.starts_with("RD") && !id.starts_with("RDCLAK");
    PlaylistItem {
        id: id.to_string(),
        title,
        channel: author.map(|a| ChannelRef {
            id: a.id,
            name: a.name,
            ..Default::default()
        }),
        thumbnail,
        // Community playlists show their views here, and views never fit a playlist.
        count: number
            .filter(|n| !mix && *n <= 5000)
            .and_then(|n| u32::try_from(n).ok()),
        count_text: counted,
        first_video_id: None,
        kind: if mix {
            PlaylistKind::Mix
        } else {
            PlaylistKind::Playlist
        },
    }
}

/// Album recordings are "ATV", everything else has a real picture.
fn is_video(watch: &Value) -> bool {
    find_str(watch, "musicVideoType").is_some_and(|t| !t.ends_with("_ATV"))
}

fn is_explicit(v: &Value) -> bool {
    ["badges", "subtitleBadges", "subtitleBadge"]
        .iter()
        .any(|key| {
            v.get(key)
                .is_some_and(|b| find_str(b, "iconType") == Some("MUSIC_EXPLICIT_BADGE"))
        })
}

/// A row of a list: search results, songs of an album or a playlist, charts.
pub(super) fn list_row(v: &Value, cx: Context) -> Option<Item> {
    let columns = v.get("flexColumns")?.as_array()?.iter().filter_map(|c| {
        c.get("musicResponsiveListItemFlexColumnRenderer")?
            .get("text")
    });
    let mut title = None;
    let mut line = Line::default();
    for (at, column) in columns.enumerate() {
        if at == 0 {
            title = Some(column);
        } else {
            line.read(Some(column));
        }
    }
    for column in v
        .get("fixedColumns")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        line.duration = find(column, "text")
            .and_then(text)
            .and_then(|t| duration(&t))
            .or(line.duration);
    }
    let title = title?;
    Parts {
        // Songs have the link on the title, everything else on the whole row.
        target: v
            .get("navigationEndpoint")
            .or_else(|| find(title, "navigationEndpoint")),
        title: text(title)?,
        line,
        thumbnail: v.get("thumbnail").and_then(thumbnail),
        explicit: is_explicit(v),
    }
    .build(cx)
}

/// A card in a shelf.
pub(super) fn card(v: &Value, cx: Context) -> Option<Item> {
    let mut line = Line::default();
    line.read(v.get("subtitle"));
    Parts {
        title: text_of(v, "title")?,
        target: v.get("navigationEndpoint"),
        line,
        thumbnail: v.get("thumbnailRenderer").and_then(thumbnail),
        explicit: is_explicit(v),
    }
    .build(cx)
}

/// The best match on top of a search, with a few rows of its own.
pub(super) fn top_result(v: &Value, cx: Context) -> Vec<Item> {
    let mut line = Line::default();
    line.read(v.get("subtitle"));
    let top = text_of(v, "title").and_then(|title| {
        Parts {
            title,
            target: v
                .get("title")
                .and_then(|t| find(t, "navigationEndpoint"))
                .or_else(|| v.get("onTap")),
            line,
            thumbnail: v.get("thumbnail").and_then(thumbnail),
            explicit: is_explicit(v),
        }
        .build(cx)
    });
    let mut below = v
        .get("contents")
        .map(|c| super::items(c, cx))
        .unwrap_or_default();
    // Under an artist are their songs, and YouTube doesn't repeat the name there.
    if let Some(Item::Artist(artist)) = &top {
        for item in &mut below {
            if let Item::Song(song) = item
                && song.artists.is_empty()
            {
                song.artists.push(MusicRef {
                    id: Some(artist.id.clone()),
                    name: artist.name.clone(),
                });
            }
        }
    }
    top.into_iter().chain(below).collect()
}

/// Whether a row of a queue comes from YouTube Music.
pub(super) fn is_song_row(v: &Value) -> bool {
    v.get("navigationEndpoint")
        .is_some_and(|n| find(n, "watchEndpointMusicSupportedConfigs").is_some())
}

/// A row of the queue of YouTube Music.
pub(super) fn queue_row(v: &Value, cx: Context) -> Option<SongItem> {
    let mut line = Line::default();
    line.read(v.get("longBylineText"));
    line.duration = text_of(v, "lengthText")
        .and_then(|t| duration(&t))
        .or(line.duration);
    // Behind the views come the likes, which are not wanted here.
    let is_count = |t: &String| t.chars().next().is_some_and(char::is_numeric);
    if let Some(views) = line.texts.iter().position(is_count) {
        line.texts.truncate(views + 1);
    }
    // There is no word for the kind here, so every text is a name or a count.
    line.texts.insert(0, String::new());
    let item = Parts {
        title: text_of(v, "title")?,
        target: v.get("navigationEndpoint"),
        line,
        thumbnail: v.get("thumbnail").and_then(thumbnail),
        explicit: is_explicit(v),
    }
    .build(cx)?;
    match item {
        Item::Song(song) => Some(song),
        _ => None,
    }
}

/// The page behind the "More" of a shelf.
pub(super) fn shelf_more(shelf: &Value) -> Option<String> {
    let header = shelf.get("header");
    let button = header
        .and_then(|h| find(h, "moreContentButton"))
        .or_else(|| header.and_then(|h| find(h, "title")))
        .or_else(|| shelf.get("title"))
        .and_then(|b| find(b, "browseEndpoint"))
        .or_else(|| shelf.get("bottomEndpoint")?.get("browseEndpoint"))?;
    let id = button.get("browseId")?.as_str()?;
    // Pages of YouTube itself open in other ways.
    find_str(button, "pageType")?
        .starts_with("MUSIC_")
        .then(|| {
            Next::MusicPage {
                id: id.to_string(),
                params: str_of(button, "params").unwrap_or_default(),
            }
            .encode()
        })
}

/// The playlist a header's play button starts.
fn play_list_id(header: &Value) -> Option<String> {
    find(header, "musicPlayButtonRenderer")
        .into_iter()
        .chain([header])
        .find_map(|v| find_str(v, "playlistId"))
        .filter(|id| is_playlist_id(id))
        .map(str::to_string)
}

fn header_description(header: &Value) -> Option<String> {
    let description = header.get("description")?;
    find(description, "description")
        .and_then(text)
        .or_else(|| text(description))
}

pub(crate) fn album(v: &Value, id: &str, cx: Context) -> Option<AlbumPage> {
    let header = find(v, "musicResponsiveHeaderRenderer")
        .or_else(|| find(v, "musicDetailHeaderRenderer"))?;
    let mut line = Line::default();
    line.read(header.get("subtitle"));
    line.read(header.get("straplineTextOne"));
    let album = AlbumItem {
        id: id.to_string(),
        title: text_of(header, "title")?,
        type_text: line.kind().cloned(),
        artists: if line.artists.is_empty() {
            line.names()
        } else {
            line.artists
        },
        year: line.year,
        thumbnail: header.get("thumbnail").and_then(thumbnail)?,
        explicit: is_explicit(header),
    };
    let mut songs = Vec::new();
    let mut shelves = super::shelves(v.get("contents")?, cx);
    shelves.retain_mut(|shelf| {
        // The songs come first and without a title, "Other versions" after them.
        if !songs.is_empty() || !matches!(shelf.items.first(), Some(Item::Song(_))) {
            return true;
        }
        songs = shelf
            .items
            .drain(..)
            .filter_map(|i| match i {
                Item::Song(mut s) => {
                    s.thumbnail = album.thumbnail.clone();
                    s.album = Some(MusicRef {
                        id: Some(album.id.clone()),
                        name: album.title.clone(),
                    });
                    if s.artists.is_empty() {
                        s.artists = album.artists.clone();
                    }
                    Some(s)
                }
                _ => None,
            })
            .collect();
        false
    });
    Some(AlbumPage {
        playlist_id: play_list_id(header),
        description: header_description(header),
        summary_text: text_of(header, "secondSubtitle"),
        album,
        songs,
        shelves,
    })
}

pub(crate) fn artist(v: &Value, id: &str, cx: Context) -> Option<ArtistPage> {
    let header = v.get("header")?;
    let header = [
        "musicImmersiveHeaderRenderer",
        "musicVisualHeaderRenderer",
        "musicHeaderRenderer",
        "musicResponsiveHeaderRenderer",
    ]
    .iter()
    .find_map(|name| find(header, name))?;
    let audience = header
        .get("monthlyListenerCount")
        .and_then(text)
        .or_else(|| {
            ["longSubscriberCountText", "subscriberCountText"]
                .iter()
                .find_map(|key| find(header, key).and_then(text))
        });
    let name = text_of(header, "title")?;
    let mut shelves = super::shelves(v.get("contents")?, cx);
    for shelf in &mut shelves {
        for item in &mut shelf.items {
            // On an artist's page nothing repeats whose songs and albums they are.
            let artists = match item {
                Item::Song(s) => &mut s.artists,
                Item::Album(a) => &mut a.artists,
                _ => continue,
            };
            if artists.is_empty() {
                artists.push(MusicRef {
                    id: Some(id.to_string()),
                    name: name.clone(),
                });
            }
        }
    }
    Some(ArtistPage {
        artist: ArtistItem {
            id: id.to_string(),
            name,
            thumbnail: thumbnail(header).unwrap_or_default(),
            audience_text: audience,
        },
        description: header_description(header),
        shelves,
    })
}

/// A playlist on YouTube Music. The second value is the token for more songs.
pub(crate) fn playlist_page(
    v: &Value,
    id: &str,
    cx: Context,
) -> Option<(PlaylistPage, Option<String>)> {
    let header = find(v, "musicResponsiveHeaderRenderer")
        .or_else(|| find(v, "musicDetailHeaderRenderer"))?;
    let mut line = Line::default();
    line.read(header.get("straplineTextOne"));
    let author = line.artists.pop().map(|a| ChannelRef {
        id: a.id,
        name: a.name,
        avatar: header.get("straplineThumbnail").and_then(thumbnail),
        verified: false,
    });
    let author = author.or_else(|| {
        let face = header.get("facepile")?;
        Some(ChannelRef {
            id: channel_id(face),
            name: text(find(face, "text")?)?,
            avatar: thumbnail(face),
            verified: false,
        })
    });
    let mut stats = Line::default();
    stats.read(header.get("secondSubtitle"));
    let list = find(v, "musicPlaylistShelfRenderer")
        .or_else(|| find(v, "musicShelfRenderer"))
        .or_else(|| v.get("contents"))?;
    let items = super::items(list, cx);
    // "46K views • 32 songs • 10 hours": the second to last count belongs to the songs.
    let counted: Vec<&String> = stats
        .texts
        .iter()
        .filter(|t| count(t, cx.language).is_some())
        .collect();
    let count_text = counted.iter().rev().nth(1).map(|t| t.to_string());
    let page = PlaylistPage {
        id: id.to_string(),
        title: text_of(header, "title")?,
        description: header_description(header),
        channel: author,
        thumbnail: header.get("thumbnail").and_then(thumbnail)?,
        count: count_text
            .as_deref()
            .and_then(|t| count(t, cx.language))
            .and_then(|n| u32::try_from(n).ok()),
        count_text,
        kind: if id.starts_with("OLAK5uy_") {
            PlaylistKind::Album
        } else {
            PlaylistKind::Playlist
        },
        items,
        next: None,
    };
    // Outside of the list there is another token, for songs YouTube would add.
    let more = find_all(list, "continuationItemRenderer")
        .into_iter()
        .rev()
        .find_map(token_in);
    Some((page, more))
}

pub(crate) fn genres(v: &Value) -> Vec<Genre> {
    find_all(v, "musicNavigationButtonRenderer")
        .into_iter()
        .filter_map(|b| {
            let target = b.get("clickCommand")?.get("browseEndpoint")?;
            if target.get("browseId")?.as_str()? != "FEmusic_moods_and_genres_category" {
                return None;
            }
            Some(Genre {
                id: str_of(target, "params")?,
                title: text_of(b, "buttonText")?,
                color: at(b, &["solid", "leftStripeColor"])
                    .and_then(Value::as_u64)
                    .map(|c| (c & 0xff_ffff) as u32),
            })
        })
        .collect()
}
