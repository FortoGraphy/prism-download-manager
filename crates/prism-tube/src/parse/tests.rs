//! Real answers of YouTube from December 2026, cut down to a few rows (`tests/data`).

use super::*;
use crate::next::Next;
use crate::numbers::iso;

const EN: Context = Context { language: "en" };
const STUDIO: &str = "UCz75RVbH8q2jdBJ4SnwuZZQ";

macro_rules! sample {
    ($name:literal) => {
        serde_json::from_str::<Value>(include_str!(concat!("../../tests/data/", $name, ".json")))
            .unwrap()
    };
}

fn videos(items: &[Item]) -> Vec<&VideoItem> {
    items
        .iter()
        .filter_map(|i| match i {
            Item::Video(v) => Some(v),
            _ => None,
        })
        .collect()
}

fn songs(items: &[Item]) -> Vec<&SongItem> {
    items
        .iter()
        .filter_map(|i| match i {
            Item::Song(s) => Some(s),
            _ => None,
        })
        .collect()
}

#[test]
fn search_with_everything() {
    let page = pages::search(&sample!("search"), false, EN);
    let Item::Channel(channel) = &page.items[0] else {
        panic!("{:?}", page.items[0]);
    };
    assert_eq!(channel.id, STUDIO);
    assert_eq!(channel.name, "Blender Studio");
    assert_eq!(channel.handle.as_deref(), Some("@BlenderStudio"));
    assert_eq!(channel.subscribers, Some(579_000));
    assert!(channel.verified);
    let picture = channel.avatar.as_ref().unwrap();
    assert!(picture.small.starts_with("https://yt3.") && picture.small.contains("=s226"));

    let videos = videos(&page.items);
    let video = videos.iter().find(|v| v.id == "S9K0c4mFcq8").unwrap();
    assert_eq!(video.title, "Western Heavy Metal - Blender Studio Log 34");
    assert_eq!(video.duration, Some(631));
    assert_eq!(video.views, Some(16_696));
    assert_eq!(video.views_text.as_deref(), Some("16K views"));
    assert_eq!(video.published_text.as_deref(), Some("2 days ago"));
    assert_eq!(video.badges, ["New", "4K"]);
    assert_eq!(video.channel.as_ref().unwrap().id.as_deref(), Some(STUDIO));
    assert!(video.description.is_some());
    let short = videos.iter().find(|v| v.kind == VideoKind::Short).unwrap();
    assert_eq!(short.id, "SZ3PLC6Q8Ao");
    assert_eq!(short.views, Some(6_700));
    assert_eq!(short.published_text.as_deref(), Some("2d ago"));

    let list = page.items.iter().find_map(|i| match i {
        Item::Playlist(p) => Some(p),
        _ => None,
    });
    let list = list.unwrap();
    assert_eq!(list.id, "PLav47HAVZMjnTFVZL-aImCQIC0uLZtNCz");
    assert_eq!(list.count, Some(18));
    assert_eq!(list.channel.as_ref().unwrap().name, "Blender Studio");

    assert!(matches!(
        Next::decode(&page.next.unwrap()),
        Some(Next::Search(_))
    ));
    assert_eq!(page.corrected_query, None);
    let mut ids: Vec<&str> = page.items.iter().map(Item::id).collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), page.items.len(), "nothing twice");
}

#[test]
fn search_goes_on_and_corrects() {
    let more = pages::search(&sample!("search_more"), false, EN);
    assert_eq!(more.items[0].id(), "PVGeM40dABA");
    assert!(more.next.is_some());
    let typo = pages::search(&sample!("search_typo"), false, EN);
    assert_eq!(
        typo.corrected_query.as_deref(),
        Some("blender studio tutorial")
    );
}

#[test]
fn search_for_one_kind() {
    let page = pages::search(&sample!("search_playlists"), false, EN);
    assert!(!page.items.is_empty());
    assert!(page.items.iter().all(|i| matches!(i, Item::Playlist(_))));
    let page = pages::search(&sample!("search_channels"), false, EN);
    assert!(!page.items.is_empty());
    assert!(page.items.iter().all(|i| matches!(i, Item::Channel(_))));
}

#[test]
fn search_in_czech() {
    let cx = Context { language: "cs" };
    let page = pages::search(&sample!("search_cs"), false, cx);
    let videos = videos(&page.items);
    assert!(!videos.is_empty());
    for v in &videos {
        // The short text says the same number in words ("2,5 mil. zhlédnutí").
        let short = crate::numbers::count(v.views_text.as_deref().unwrap(), "cs").unwrap();
        let exact = v.views.unwrap();
        assert!(short <= exact && exact - short <= exact / 5, "{v:?}");
    }
}

#[test]
fn a_video_page() {
    let page = video::page(&sample!("next"), &sample!("player"), "aqz-KE-bpKQ", EN).unwrap();
    assert!(page.title.starts_with("Big Buck Bunny 60fps 4K"));
    assert_eq!(page.duration, Some(635));
    assert_eq!(page.views, Some(23_717_631));
    assert_eq!(page.views_text.as_deref(), Some("23M views"));
    assert_eq!(page.likes, Some(111_080));
    assert_eq!(page.likes_text.as_deref(), Some("111K"));
    assert_eq!(page.published_text.as_deref(), Some("Nov 10, 2014"));
    assert_eq!(page.published_at, iso("2014-11-10T14:05:55Z"));
    assert_eq!(page.kind, VideoKind::Video);
    assert_eq!(page.playability, Playability::Playable);
    let channel = page.channel.unwrap();
    assert_eq!(channel.id, "UCSMOQeBJ2RAnuFungnQOxLg");
    assert_eq!(channel.handle.as_deref(), Some("@BlenderOfficial"));
    assert_eq!(channel.subscribers, Some(1_260_000));
    // The shortened links are whole again.
    assert!(page.description.contains("http://bbb3d.renderfarming.net/"));
    assert!(!page.description.contains("..."));
    assert!(!page.related.is_empty());
    assert!(matches!(
        Next::decode(&page.related_next.unwrap()),
        Some(Next::Watch(_))
    ));
    assert!(page.comments.is_some());
}

#[test]
fn a_video_page_without_the_player() {
    let page = video::page(&sample!("next"), &Value::Null, "aqz-KE-bpKQ", EN).unwrap();
    assert_eq!(page.playability, Playability::Unknown);
    assert_eq!(page.views, Some(23_717_631));
    assert_eq!(page.likes, Some(111_000));
}

#[test]
fn videos_that_do_not_play() {
    let page = video::page(&sample!("next"), &sample!("player_age"), "aqz-KE-bpKQ", EN).unwrap();
    assert_eq!(page.playability, Playability::AgeRestricted);
    assert!(page.playability_reason.is_some());
    let (what, _) = video::playability(&sample!("player_private"));
    assert_eq!(what, Playability::Private);
    let empty = serde_json::json!({"contents": {"twoColumnWatchNextResults": {}}});
    let none = video::page(&empty, &sample!("player_private"), "aqz-KE-bpKQ", EN);
    assert_eq!(none, None);
}

#[test]
fn chapters_with_their_times() {
    let mut next = sample!("next");
    next["engagementPanels"] = Value::Null;
    next["playerOverlays"] = sample!("chapters")["playerOverlays"].clone();
    let page = video::page(&next, &Value::Null, "OrmKzaeoL2c", EN).unwrap();
    let found: Vec<(&str, u32)> = page
        .chapters
        .iter()
        .map(|c| (c.title.as_str(), c.start))
        .collect();
    assert_eq!(found, [("Intro", 0), ("Level 1", 50), ("Level 2", 169)]);
    assert!(page.chapters.iter().all(|c| c.thumbnail.is_some()));
}

#[test]
fn comments_with_replies() {
    let page = comments::page(&sample!("comments"), EN);
    assert_eq!(page.count, Some(5_286));
    let sorts: Vec<(&str, bool)> = page
        .sorts
        .iter()
        .map(|s| (s.label.as_str(), s.selected))
        .collect();
    assert_eq!(sorts, [("Top", true), ("Newest", false)]);
    assert_eq!(page.comments.len(), 2);
    let first = &page.comments[0];
    assert_eq!(first.author, "@viewer1");
    assert_eq!(first.text, "Sample comment 1 at 1:23");
    assert_eq!(first.likes, Some(2_000));
    assert_eq!(first.reply_count, 16);
    assert!(!first.hearted && !first.pinned && !first.by_owner);
    // The token at the end belongs to the list, not to the replies of the last comment.
    let replies = page.comments[1].replies.as_ref().unwrap();
    assert!(page.next.is_some() && page.next.as_ref() != Some(replies));
}

#[test]
fn tabs_of_a_channel() {
    use ChannelTab::*;
    let page = pages::channel(&sample!("channel_videos"), STUDIO, Videos, EN).unwrap();
    assert_eq!(page.channel.id, STUDIO);
    assert_eq!(page.channel.name, "Blender Studio");
    assert_eq!(page.channel.subscribers, Some(579_000));
    assert_eq!(page.video_count_text.as_deref(), Some("299 videos"));
    assert!(page.banner.is_some() && page.channel.verified);
    assert_eq!(page.tabs, [Home, Videos, Shorts, Live, Playlists]);
    let labels: Vec<&str> = page.sorts.iter().map(|s| s.label.as_str()).collect();
    assert_eq!(labels, ["Latest", "Popular", "Oldest"]);
    let video = videos(&page.items)[0];
    assert_eq!(video.duration, Some(631));
    assert_eq!(video.views, Some(16_000));
    // The rows don't say it, the page does. Tokens carry it on.
    assert_eq!(video.channel.as_ref().unwrap().name, "Blender Studio");
    let Some(Next::Channel { id, name, .. }) = Next::decode(&page.next.unwrap()) else {
        panic!("no token");
    };
    assert_eq!((id.as_str(), name.as_str()), (STUDIO, "Blender Studio"));

    let page = pages::channel(&sample!("channel_shorts"), STUDIO, Shorts, EN).unwrap();
    assert!(!page.items.is_empty());
    assert!(
        videos(&page.items)
            .iter()
            .all(|v| v.kind == VideoKind::Short)
    );
    let page = pages::channel(&sample!("channel_playlists"), STUDIO, Playlists, EN).unwrap();
    assert!(matches!(&page.items[0], Item::Playlist(p) if p.count == Some(34)));
    // The tab YouTube sent isn't the one that was asked for: nothing instead of something else.
    let page = pages::channel(&sample!("channel_playlists"), STUDIO, Shorts, EN).unwrap();
    assert_eq!((page.tab, page.items.len()), (Shorts, 0));
}

#[test]
fn live_and_upcoming_streams() {
    let page = pages::channel(&sample!("channel_live"), STUDIO, ChannelTab::Live, EN).unwrap();
    let video = videos(&page.items)[0];
    assert_eq!(video.kind, VideoKind::Live);
    assert_eq!(video.views, Some(9_200));
    assert_eq!(video.views_text.as_deref(), Some("9.2K watching"));
    assert_eq!(video.duration, None);
    let page = pages::channel(&sample!("channel_upcoming"), STUDIO, ChannelTab::Live, EN).unwrap();
    let video = videos(&page.items)[0];
    assert_eq!(video.kind, VideoKind::Upcoming);
    assert!(
        video
            .published_text
            .as_ref()
            .unwrap()
            .starts_with("Scheduled")
    );
}

#[test]
fn playlists() {
    let page = pages::playlist(&sample!("playlist"), "PLa1F2ddGya", EN).unwrap();
    assert_eq!(page.title, "Blender Fundamentals 2.8");
    assert_eq!(page.count, Some(43));
    let channel = page.channel.unwrap();
    assert_eq!(channel.id.as_deref(), Some("UCSMOQeBJ2RAnuFungnQOxLg"));
    let video = videos(&page.items)[0];
    assert_eq!(video.id, "MF1qEhBSfq4");
    assert_eq!(video.duration, Some(59));
    assert_eq!(video.channel.as_ref().unwrap().name, "Blender");
    // Two of 43 are in the sample, so there is more.
    assert!(page.next.is_some());
    let gone = sample!("playlist_gone");
    assert_eq!(
        alert(&gone).as_deref(),
        Some("The playlist does not exist.")
    );
    assert_eq!(pages::playlist(&gone, "PLx", EN), None);
}

#[test]
fn a_mix_goes_on_from_its_last_video() {
    let v = sample!("mix");
    let page = pages::mix(&v, "RDdQw4w9WgXcQ", None, EN).unwrap();
    assert_eq!(page.kind, PlaylistKind::Mix);
    assert!(page.title.starts_with("Mix - Rick Astley"));
    assert_eq!(page.items.len(), 3);
    assert_eq!(page.items[0].id(), "dQw4w9WgXcQ");
    let last = page.items[2].id().to_string();
    assert_eq!(
        Next::decode(&page.next.unwrap()),
        Some(Next::Mix {
            id: "RDdQw4w9WgXcQ".into(),
            last,
            index: 3
        })
    );
    let second = page.items[1].id().to_string();
    let rest = pages::mix(&v, "RDdQw4w9WgXcQ", Some((&second, 1)), EN).unwrap();
    assert_eq!(rest.items.len(), 1);
}

#[test]
fn music_search() {
    let page = pages::search(&sample!("music_search"), true, EN);
    assert!(matches!(&page.items[0], Item::Artist(a) if a.name == "Daft Punk"));
    let song = songs(&page.items)[0];
    assert_eq!(song.duration, Some(338));
    assert_eq!(song.plays, Some(1_200_000_000));
    assert_eq!(song.artists[0].name, "Daft Punk");

    let page = pages::search(&sample!("music_songs"), true, EN);
    let song = songs(&page.items)[0];
    assert_eq!(song.artists[0].name, "Zyra Music");
    assert_eq!(
        song.album.as_ref().unwrap().id.as_deref(),
        Some("MPREb_UTjgJqrzTUR")
    );
    assert_eq!(song.duration, Some(5_738));
    assert!(!song.is_video);
    assert!(matches!(
        Next::decode(&page.next.unwrap()),
        Some(Next::MusicSearch(_))
    ));
}

#[test]
fn music_pages() {
    let album = music::album(&sample!("music_album"), "MPREb_x", EN).unwrap();
    assert_eq!(
        album.album.title,
        "Random Access Memories (Drumless Edition)"
    );
    assert_eq!(album.album.year.as_deref(), Some("2023"));
    assert_eq!(album.album.artists[0].name, "Daft Punk");
    assert!(album.playlist_id.unwrap().starts_with("OLAK5uy_"));
    assert_eq!(album.songs[0].duration, Some(276));
    assert_eq!(album.songs[0].plays, Some(56_000_000));

    let artist = music::artist(&sample!("music_artist"), STUDIO, EN).unwrap();
    assert_eq!(artist.artist.name, "Daft Punk");
    let titles: Vec<&str> = artist.shelves.iter().map(|s| s.title.as_str()).collect();
    assert_eq!(titles[..2], ["Top songs", "Albums"], "{titles:?}");
    assert!(matches!(
        Next::decode(artist.shelves[0].next.as_ref().unwrap()),
        Some(Next::MusicPage { .. })
    ));

    let (list, _) = music::playlist_page(&sample!("music_playlist"), "PLx", EN).unwrap();
    assert_eq!(list.title, "My favorite lofi mixes (No Ai)");
    assert_eq!(list.count, Some(32));
    assert_eq!(songs(&list.items)[0].duration, Some(2_154));

    let queue = pages::music_mix(&sample!("music_queue"), "RDAMVMdQw4w9WgXcQ", EN).unwrap();
    assert_eq!(queue.items[0].id(), "dQw4w9WgXcQ");
    let song = songs(&queue.items)[0];
    assert_eq!(song.artists[0].name, "Rick Astley");
    // Views, not the likes behind them.
    assert!(song.plays_text.as_ref().unwrap().ends_with("views"));
}

#[test]
fn pages_with_something_new() {
    let home = shelves(pages::body(&sample!("music_home")), EN);
    assert_eq!(home[0].title, "Song mixes");
    assert!(home.iter().all(|s| !s.items.is_empty()));
    let live = shelves(pages::body(&sample!("live_page")), EN);
    assert_eq!(live[0].title, "Live Now");
    assert_eq!(videos(&live[0].items)[0].kind, VideoKind::Live);
    let upcoming = live.iter().find(|s| s.title.starts_with("Upcoming"));
    assert!(videos(&upcoming.unwrap().items)[0].starts_at.is_some());
    let genres = music::genres(&sample!("music_moods"));
    assert_eq!(genres[0].title, "Chill");
    assert!(genres[0].color.is_some() && !genres[0].id.is_empty());
}

/// YouTube sometimes offers one thing twice in a shelf. Lists in the apps need each once.
#[test]
fn a_shelf_shows_each_thing_once() {
    let page = sample!("search");
    let row = |at: usize| {
        let row = find_all(&page, "videoRenderer")[at];
        serde_json::json!({"videoRenderer": row})
    };
    let rows = Value::Array(vec![row(0), row(1), row(0)]);
    let found = shelves(&rows, EN);
    assert_eq!(found.len(), 1);
    let ids: Vec<&str> = found[0].items.iter().map(Item::id).collect();
    assert_eq!(ids.len(), 2, "{ids:?}");
    assert_ne!(ids[0], ids[1]);
}

/// Every parser over every sample with parts missing, renamed or of another type. Rows may get
/// lost, but nothing may panic.
#[test]
fn broken_answers_do_no_harm() {
    let samples = [
        sample!("search"),
        sample!("search_typo"),
        sample!("next"),
        sample!("player"),
        sample!("comments"),
        sample!("channel_videos"),
        sample!("channel_upcoming"),
        sample!("playlist"),
        sample!("mix"),
        sample!("music_search"),
        sample!("music_album"),
        sample!("music_artist"),
        sample!("music_queue"),
        sample!("music_moods"),
        sample!("live_page"),
    ];
    let read = |v: &Value| {
        pages::search(v, false, EN);
        pages::search(v, true, EN);
        pages::channel(v, STUDIO, ChannelTab::Videos, EN);
        pages::playlist(v, "PLx", EN);
        pages::mix(v, "RDx", Some(("x", 1)), EN);
        pages::music_mix(v, "RDx", EN);
        video::page(v, v, "aqz-KE-bpKQ", EN);
        video::brief(v);
        comments::page(v, EN);
        music::album(v, "MPREb_x", EN);
        music::artist(v, STUDIO, EN);
        music::playlist_page(v, "PLx", EN);
        music::genres(v);
        shelves(v, EN);
        alert(v);
    };
    let junk = [
        Value::Null,
        Value::from(""),
        Value::from("9".repeat(30)),
        Value::from(-1),
        Value::from(u64::MAX),
        serde_json::json!([]),
        serde_json::json!({}),
        serde_json::json!([[], {}, "x"]),
    ];
    for sample in &samples {
        read(sample);
        let places = count_places(sample);
        // A few hundred places spread over the whole answer, each with other junk.
        for n in 0..300 {
            let mut broken = sample.clone();
            let mut at = n * places / 300;
            replace(&mut broken, &mut at, &junk[n % junk.len()]);
            read(&broken);
        }
    }
}

fn count_places(v: &Value) -> usize {
    1 + match v {
        Value::Array(list) => list.iter().map(count_places).sum(),
        Value::Object(map) => map.values().map(count_places).sum(),
        _ => 0,
    }
}

/// Puts `junk` to the `at`-th place of the tree.
fn replace(v: &mut Value, at: &mut usize, junk: &Value) -> bool {
    if *at == 0 {
        *v = junk.clone();
        return true;
    }
    *at -= 1;
    match v {
        Value::Array(list) => list.iter_mut().any(|x| replace(x, at, junk)),
        Value::Object(map) => map.values_mut().any(|x| replace(x, at, junk)),
        _ => false,
    }
}
