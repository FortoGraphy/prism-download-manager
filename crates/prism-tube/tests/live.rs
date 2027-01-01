//! Asks the real YouTube, so it runs only by hand:
//! `cargo test -p prism-tube --test live -- --ignored --test-threads=1`
//!
//! One test at a time with pauses between requests, to stay as light as one person browsing.
//! Numbers change every day, so mostly it checks that the important fields are filled.

use prism_tube::*;
use std::time::Duration;

const BUNNY: &str = "aqz-KE-bpKQ";
const SPRING: &str = "WhWc3b3KhnY";
const BLENDER: &str = "UCSMOQeBJ2RAnuFungnQOxLg";
const STUDIO: &str = "UCz75RVbH8q2jdBJ4SnwuZZQ";
const LOFI: &str = "UCSJ4gkVC6NrvII8umztf0Ow";
const OPEN_MOVIES: &str = "PLav47HAVZMjnTFVZL-aImCQIC0uLZtNCz";
const FUNDAMENTALS: &str = "PLa1F2ddGya_-UvuAqHAksYnB0qL9yWDO6";
/// "Discovery" of Daft Punk.
const DISCOVERY: &str = "MPREb_7ltM34kr0mH";
const DAFT_PUNK: &str = "UCRr1xG_2WIDs18a6cIiCxeA";
const RICK: &str = "dQw4w9WgXcQ";

fn client(language: &str, region: &str) -> Client {
    Client::new(
        http_builder().build().unwrap(),
        ClientConfig {
            language: language.into(),
            region: region.into(),
        },
    )
}

async fn pause() {
    tokio::time::sleep(Duration::from_millis(700)).await;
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

/// At least this share of the rows has the field.
#[track_caller]
fn most<T>(rows: &[T], what: &str, has: impl Fn(&T) -> bool) {
    let good = rows.iter().filter(|r| has(r)).count();
    println!("  {what}: {good} of {}", rows.len());
    assert!(!rows.is_empty() && good * 10 >= rows.len() * 8, "{what}");
}

async fn answers(url: &str) -> bool {
    let answer = reqwest::Client::new().head(url).send().await.unwrap();
    println!("  {} {url}", answer.status());
    answer.status().is_success()
}

#[tokio::test]
#[ignore = "asks YouTube"]
async fn search_and_its_filters() {
    let yt = client("en", "US");
    let all = yt
        .search("blender studio", &SearchFilter::default())
        .await
        .unwrap();
    let found = videos(&all.items);
    println!("{} rows, {} videos", all.items.len(), found.len());
    let long: Vec<_> = found
        .iter()
        .filter(|v| v.kind == VideoKind::Video)
        .collect();
    most(&long, "duration", |v| v.duration.is_some());
    for v in long.iter().filter(|v| v.views.is_none()) {
        println!("  no views: {v:?}");
    }
    most(&long, "views", |v| v.views.is_some());
    most(&long, "age", |v| v.published_text.is_some());
    most(&long, "channel", |v| {
        v.channel
            .as_ref()
            .is_some_and(|c| c.id.is_some() && c.avatar.is_some())
    });
    pause().await;
    let more = yt.more(&all.next.unwrap()).await.unwrap();
    assert!(!more.items.is_empty() && more.next.is_some());
    let new = |i: &&Item| all.items.iter().all(|o| o.id() != i.id());
    let fresh = more.items.iter().filter(new).count();
    println!("  then {}, {fresh} of them new", more.items.len());
    assert!(fresh > 0);

    for kind in [
        SearchKind::Videos,
        SearchKind::Channels,
        SearchKind::Playlists,
    ] {
        pause().await;
        let filter = SearchFilter {
            kind,
            ..Default::default()
        };
        let page = yt.search("blender studio", &filter).await.unwrap();
        println!("{kind:?}: {}", page.items.len());
        most(&page.items, "right kind", |i| match kind {
            SearchKind::Channels => matches!(i, Item::Channel(_)),
            SearchKind::Playlists => matches!(i, Item::Playlist(_)),
            _ => matches!(i, Item::Video(_)),
        });
    }

    pause().await;
    let filter = SearchFilter {
        kind: SearchKind::Videos,
        sort: SearchSort::Popularity,
        duration: SearchDuration::Long,
        date: SearchDate::ThisYear,
        ..Default::default()
    };
    let page = yt.search("blender tutorial", &filter).await.unwrap();
    let found = videos(&page.items);
    most(&found, "over 20 minutes", |v| {
        v.duration.is_some_and(|d| d >= 1200)
    });
    most(&found, "this year", |v| {
        v.published_text
            .as_ref()
            .is_some_and(|t| !t.contains("year"))
    });

    pause().await;
    let filter = SearchFilter {
        features: vec![SearchFeature::Live],
        ..Default::default()
    };
    let page = yt.search("news", &filter).await.unwrap();
    most(&videos(&page.items), "live", |v| v.kind == VideoKind::Live);

    pause().await;
    let typo = yt
        .search("blendr stuido tutoril", &SearchFilter::default())
        .await
        .unwrap();
    println!("corrected: {:?}", typo.corrected_query);
    pause().await;
    let nothing = yt
        .search("qzxjwvkqpzmxnqwjzvkx zzqjxkvw", &SearchFilter::default())
        .await
        .unwrap();
    println!("nonsense: {} rows", nothing.items.len());
}

#[tokio::test]
#[ignore = "asks YouTube"]
async fn suggestions() {
    let found = client("cs", "CZ").suggestions("večerní").await.unwrap();
    println!("{found:?}");
    assert!(found.len() > 3);
    assert!(found.iter().all(|s| !s.is_empty()));
}

/// The multipliers of all languages ("2,5 mil.", "254万") against exact numbers.
#[tokio::test]
#[ignore = "asks YouTube"]
async fn counts_in_all_languages() {
    let exact = client("en", "US").video(BUNNY).await.unwrap();
    let views = exact.views.unwrap();
    for language in [
        "en", "cs", "de", "es", "fr", "it", "pl", "pt", "ru", "tr", "vi", "id", "el", "hy", "ar",
        "fa", "bn", "ja", "zh", "zh-TW",
    ] {
        pause().await;
        let yt = client(language, "US");
        let start = std::time::Instant::now();
        let page = yt.channel(BLENDER, ChannelTab::Videos).await.unwrap();
        let subscribers = page.channel.subscribers;
        println!(
            "{language}: {:.1?}, {:?} = {subscribers:?}, {:?}",
            start.elapsed(),
            page.channel.subscribers_text,
            page.video_count_text
        );
        let subscribers = subscribers.unwrap_or_default();
        assert!((1_000_000..3_000_000).contains(&subscribers), "{language}");
        let list = videos(&page.items);
        println!("  {:?} = {:?}", list[0].views_text, list[0].views);
        most(&list, "views", |v| v.views.is_some_and(|n| n > 500));
        most(&list, "duration", |v| v.duration.is_some());
        assert_eq!(page.tab, ChannelTab::Videos);
    }
    assert!(views > 20_000_000);
}

#[tokio::test]
#[ignore = "asks YouTube"]
async fn video_pages() {
    let yt = client("en", "US");
    for id in [BUNNY, SPRING, "OrmKzaeoL2c", RICK] {
        let page = yt.video(id).await.unwrap();
        println!(
            "{id}: {} | {:?} s, {:?} views, {:?} likes, {:?}, {} chapters, {} related",
            page.title,
            page.duration,
            page.views,
            page.likes,
            page.published_text,
            page.chapters.len(),
            page.related.len()
        );
        assert_eq!(page.playability, Playability::Playable, "{page:?}");
        assert!(!page.title.is_empty() && !page.description.is_empty());
        assert!(page.duration.unwrap() > 60 && page.views.unwrap() > 100_000);
        assert!(page.likes.is_some() && page.published_at.is_some());
        let channel = page.channel.unwrap();
        assert!(channel.subscribers.is_some() && channel.avatar.is_some());
        assert!(page.related.len() >= 10 && page.comments.is_some());
        assert!(!page.description.contains("youtube.com/redirect"));
        if id == "OrmKzaeoL2c" {
            assert!(page.chapters.len() >= 3);
            assert!(page.chapters.is_sorted_by_key(|c| c.start));
        }
        if id == BUNNY {
            assert!(answers(&page.thumbnail.small).await && answers(&page.thumbnail.large).await);
            let picture = channel.avatar.unwrap();
            assert!(answers(&picture.small).await && answers(&picture.large).await);
            let more = yt.more(&page.related_next.unwrap()).await.unwrap();
            println!("  more related: {}", more.items.len());
            assert!(!more.items.is_empty());
        }
        pause().await;
    }
}

#[tokio::test]
#[ignore = "asks YouTube"]
async fn videos_that_do_not_play() {
    let yt = client("cs", "CZ");
    let gone = yt.video("aaaaaaaaaaa").await;
    println!("no such video: {gone:?}");
    assert_eq!(gone, Err(TubeError::NotFound));
    pause().await;
    // Lyrics of a song for adults.
    match yt.video("h6m4JUkFzUg").await {
        Ok(page) => println!("{}: {:?}", page.title, page.playability),
        Err(e) => println!("{e:?}"),
    }
}

#[tokio::test]
#[ignore = "asks YouTube"]
async fn live_streams() {
    let yt = client("en", "US");
    let page = yt.channel(LOFI, ChannelTab::Live).await.unwrap();
    let list = videos(&page.items);
    let live = list.iter().find(|v| v.kind == VideoKind::Live).unwrap();
    println!("{} {:?}", live.title, live.views_text);
    pause().await;
    let video = yt.video(&live.id).await.unwrap();
    assert_eq!(video.kind, VideoKind::Live);
    assert!(video.views.is_some() && video.duration.is_none());
}

#[tokio::test]
#[ignore = "asks YouTube"]
async fn details_for_imported_ids() {
    let ids = [BUNNY, "aaaaaaaaaaa", SPRING].map(String::from).to_vec();
    let details = client("cs", "CZ").video_details(ids).await;
    println!("{details:#?}");
    assert_eq!(details.stopped, None);
    assert_eq!(details.missing, ["aaaaaaaaaaa"]);
    let found = details.found;
    assert_eq!(found.len(), 2);
    assert!(found.iter().all(|v| !v.title.is_empty()
        && v.duration.is_some()
        && v.channel.as_ref().is_some_and(|c| c.id.is_some())));
}

#[tokio::test]
#[ignore = "asks YouTube"]
async fn comments_and_replies() {
    let yt = client("en", "US");
    let token = yt.video(BUNNY).await.unwrap().comments.unwrap();
    pause().await;
    let first = yt.comments(&token).await.unwrap();
    println!(
        "{:?} comments, {} on the page",
        first.count,
        first.comments.len()
    );
    assert!(first.count.unwrap() > 1000 && first.sorts.len() == 2);
    most(&first.comments, "text", |c| !c.text.is_empty());
    most(&first.comments, "author", |c| {
        !c.author.is_empty() && c.author_avatar.is_some()
    });
    most(&first.comments, "likes", |c| c.likes.is_some());
    pause().await;
    let second = yt.comments(first.next.as_ref().unwrap()).await.unwrap();
    assert!(!second.comments.is_empty());
    assert!(
        second
            .comments
            .iter()
            .all(|c| first.comments.iter().all(|o| o.id != c.id))
    );
    pause().await;
    let parent = first.comments.iter().find(|c| c.reply_count > 12).unwrap();
    let replies = yt.comments(parent.replies.as_ref().unwrap()).await.unwrap();
    println!(
        "{} of {} replies, more: {}",
        replies.comments.len(),
        parent.reply_count,
        replies.next.is_some()
    );
    assert!(!replies.comments.is_empty() && replies.next.is_some());
    pause().await;
    let rest = yt.comments(&replies.next.unwrap()).await.unwrap();
    println!("{} further replies", rest.comments.len());
    assert!(!rest.comments.is_empty());
    pause().await;
    let newest = first.sorts.iter().find(|s| !s.selected).unwrap();
    let page = yt.comments(&newest.token).await.unwrap();
    println!(
        "newest: {:?}",
        page.comments.first().and_then(|c| c.published_text.clone())
    );
    assert!(!page.comments.is_empty());
}

#[tokio::test]
#[ignore = "asks YouTube"]
async fn channels() {
    let yt = client("en", "US");
    for tab in [
        ChannelTab::Home,
        ChannelTab::Videos,
        ChannelTab::Shorts,
        ChannelTab::Live,
        ChannelTab::Playlists,
    ] {
        let page = yt.channel(STUDIO, tab).await.unwrap();
        println!(
            "{tab:?}: {} rows, next {}, orders {:?}",
            page.items.len(),
            page.next.is_some(),
            page.sorts.iter().map(|s| &s.label).collect::<Vec<_>>()
        );
        assert_eq!(page.tab, tab);
        assert_eq!(page.tabs.len(), 5);
        assert!(!page.items.is_empty());
        assert!(page.channel.subscribers.is_some() && page.banner.is_some());
        if tab != ChannelTab::Playlists {
            most(&videos(&page.items), "channel", |v| {
                v.channel.as_ref().is_some_and(|c| c.id.is_some())
            });
        }
        if tab == ChannelTab::Videos {
            pause().await;
            let more = yt.more(&page.next.unwrap()).await.unwrap();
            assert!(!more.items.is_empty());
            assert_eq!(
                videos(&more.items)[0].channel.as_ref().unwrap().name,
                "Blender Studio"
            );
            pause().await;
            let popular = yt.more(&page.sorts[1].token).await.unwrap();
            let views: Vec<u64> = videos(&popular.items)
                .iter()
                .filter_map(|v| v.views)
                .collect();
            println!("  popular: {:?}", &views[..5]);
            assert!(views[0] > 5_000_000 && views[0] >= views[10]);
        }
        pause().await;
    }
    let found = yt.channel_search(STUDIO, "storm").await.unwrap();
    println!("search in the channel: {}", found.items.len());
    assert!(!found.items.is_empty());
    pause().await;
    let info = yt.channel_info(BLENDER).await.unwrap();
    println!("{info:?}");
    assert_eq!(info.name, "Blender");
    assert!(info.subscribers.is_some() && info.avatar.is_some());
    pause().await;
    let gone = yt.channel("UCaaaaaaaaaaaaaaaaaaaaaa", ChannelTab::Videos);
    assert_eq!(gone.await, Err(TubeError::NotFound));
}

#[tokio::test]
#[ignore = "asks YouTube"]
async fn playlists_and_mixes() {
    let yt = client("en", "US");
    let films = yt.playlist(OPEN_MOVIES).await.unwrap();
    println!(
        "{}: {} of {:?}",
        films.title,
        films.items.len(),
        films.count
    );
    assert_eq!(films.items.len() as u32, films.count.unwrap());
    assert_eq!(films.next, None);
    most(&videos(&films.items), "duration", |v| v.duration.is_some());
    pause().await;
    let lessons = yt.playlist(FUNDAMENTALS).await.unwrap();
    assert_eq!(lessons.channel.unwrap().name, "Blender");
    pause().await;
    // Everything the channel uploaded: over a thousand, a hundred on a page.
    let uploads = yt.playlist(&BLENDER.replacen("UC", "UU", 1)).await.unwrap();
    println!("{}: {:?}", uploads.title, uploads.count);
    assert_eq!(uploads.items.len(), 100);
    pause().await;
    let more = yt.more(&uploads.next.unwrap()).await.unwrap();
    println!("  then {}, next {}", more.items.len(), more.next.is_some());
    assert!(more.items.len() >= 90 && more.next.is_some());
    assert_ne!(more.items[0].id(), uploads.items[0].id());
    pause().await;
    let gone = yt.playlist("PLaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa").await;
    assert_eq!(gone.err(), Some(TubeError::NotFound));
    pause().await;

    let mix = yt.playlist(&format!("RD{RICK}")).await.unwrap();
    println!("{}: {}", mix.title, mix.items.len());
    assert_eq!(mix.kind, PlaylistKind::Mix);
    assert_eq!(mix.items[0].id(), RICK);
    assert!(mix.items.len() > 10);
    pause().await;
    let more = yt.more(&mix.next.unwrap()).await.unwrap();
    println!("  then {}", more.items.len());
    assert!(!more.items.is_empty());
    pause().await;
    // YouTube makes no mix for a film, YouTube Music does.
    match yt.playlist(&format!("RD{BUNNY}")).await {
        Ok(mix) => {
            println!("{}: {}", mix.title, mix.items.len());
            assert_eq!(mix.items[0].id(), BUNNY);
        }
        Err(e) => println!("mix of a film: {e:?}"),
    }
}

#[tokio::test]
#[ignore = "asks YouTube"]
async fn addresses() {
    let yt = client("en", "US");
    let studio = |tab| Target::Channel {
        id: STUDIO.into(),
        tab,
    };
    for (url, expected) in [
        (
            "https://www.youtube.com/@BlenderStudio",
            studio(ChannelTab::Videos),
        ),
        (
            "youtube.com/@BlenderStudio/shorts",
            studio(ChannelTab::Shorts),
        ),
        (
            "https://www.youtube.com/user/blenderfoundation",
            Target::Channel {
                id: BLENDER.into(),
                tab: ChannelTab::Videos,
            },
        ),
        (
            "https://youtu.be/aqz-KE-bpKQ?t=1m5s",
            Target::Video {
                id: BUNNY.into(),
                start: Some(65),
                playlist_id: None,
                short: false,
            },
        ),
        (
            "https://music.youtube.com/browse/MPREb_7ltM34kr0mH",
            Target::Album {
                id: DISCOVERY.into(),
            },
        ),
    ] {
        assert_eq!(yt.resolve(url).await, Ok(expected), "{url}");
        pause().await;
    }
    let gone = yt
        .resolve("https://www.youtube.com/@thishandledoesnotexist0815x")
        .await;
    assert_eq!(gone, Err(TubeError::NotFound));
}

#[tokio::test]
#[ignore = "asks YouTube"]
async fn music() {
    let yt = client("en", "US");
    let all = yt.music_search("daft punk", MusicKind::All).await.unwrap();
    println!("all: {}", all.items.len());
    assert!(all.items.iter().any(|i| matches!(i, Item::Artist(_))));
    for kind in [
        MusicKind::Songs,
        MusicKind::Videos,
        MusicKind::Albums,
        MusicKind::Artists,
        MusicKind::FeaturedPlaylists,
        MusicKind::Playlists,
    ] {
        pause().await;
        let page = yt.music_search("daft punk", kind).await.unwrap();
        println!(
            "{kind:?}: {}, next {}",
            page.items.len(),
            page.next.is_some()
        );
        most(&page.items, "right kind", |i| match kind {
            MusicKind::Albums => matches!(i, Item::Album(_)),
            MusicKind::Artists => matches!(i, Item::Artist(_)),
            MusicKind::FeaturedPlaylists | MusicKind::Playlists => matches!(i, Item::Playlist(_)),
            _ => matches!(i, Item::Song(_)),
        });
        if kind == MusicKind::Songs {
            most(&songs(&page.items), "artist, album, duration", |s| {
                !s.artists.is_empty() && s.album.is_some() && s.duration.is_some()
            });
            pause().await;
            let more = yt.more(&page.next.unwrap()).await.unwrap();
            println!("  then {}", more.items.len());
            assert!(!songs(&more.items).is_empty());
        }
    }
    pause().await;
    let album = yt.album(DISCOVERY).await.unwrap();
    println!("{:?} {:?}", album.album, album.summary_text);
    assert_eq!(album.songs.len(), 14);
    assert_eq!(album.album.year.as_deref(), Some("2001"));
    assert!(
        album
            .songs
            .iter()
            .all(|s| s.duration.is_some() && s.artists.iter().any(|a| a.name == "Daft Punk"))
    );
    assert!(answers(&album.album.thumbnail.large).await);
    pause().await;
    let artist = yt.artist(DAFT_PUNK).await.unwrap();
    for shelf in &artist.shelves {
        println!("  [{}] {}", shelf.title, shelf.items.len());
    }
    assert!(artist.shelves.len() > 4);
    let mut ends = artist.shelves.iter().filter_map(|s| s.next.as_ref());
    pause().await;
    let songs_page = yt.more(ends.next().unwrap()).await.unwrap();
    println!("all songs: {}", songs_page.items.len());
    assert!(songs(&songs_page.items).len() > 5);
    pause().await;
    let albums = yt.more(ends.next().unwrap()).await.unwrap();
    println!("all albums: {}", albums.items.len());
    assert!(albums.items.iter().any(|i| matches!(i, Item::Album(_))));
    pause().await;
    let id = yt
        .music_search("lofi", MusicKind::Playlists)
        .await
        .unwrap()
        .items[0]
        .id()
        .to_string();
    pause().await;
    let list = yt.music_playlist(&id).await.unwrap();
    println!("{}: {} of {:?}", list.title, list.items.len(), list.count);
    assert!(!songs(&list.items).is_empty());
    pause().await;
    let queue = yt.music_queue(RICK).await.unwrap();
    println!("queue: {}", queue.items.len());
    assert!(queue.items.len() > 10);
    pause().await;
    let more = yt.more(&queue.next.unwrap()).await.unwrap();
    println!("  then {}", more.items.len());
    assert!(!more.items.is_empty());
}

#[tokio::test]
#[ignore = "asks YouTube"]
async fn something_new_without_an_account() {
    let yt = client("cs", "CZ");
    for page in [
        DiscoverPage::Live,
        DiscoverPage::Sports,
        DiscoverPage::Hits,
        DiscoverPage::Music,
        DiscoverPage::MusicExplore,
        DiscoverPage::MusicCharts,
    ] {
        let shelves = yt.discover(page).await.unwrap();
        println!("{page:?}:");
        for shelf in &shelves {
            println!("  [{}] {}", shelf.title, shelf.items.len());
        }
        assert!(shelves.iter().map(|s| s.items.len()).sum::<usize>() > 5);
        pause().await;
    }
    let genres = yt.genres().await.unwrap();
    println!(
        "{} genres, first {:?}",
        genres.len(),
        genres.first().map(|g| &g.title)
    );
    pause().await;
    let shelves = yt.genre(&genres[0].id).await.unwrap();
    println!("  {} shelves", shelves.len());
}

#[tokio::test]
#[ignore = "asks YouTube"]
async fn home() {
    let yt = client("cs", "CZ");
    let channels: Vec<String> = [STUDIO, BLENDER, LOFI, "UCaaaaaaaaaaaaaaaaaaaaaa"]
        .map(String::from)
        .to_vec();
    let start = std::time::Instant::now();
    let feed = yt
        .feed(channels.clone(), FeedOptions::default())
        .await
        .unwrap();
    println!(
        "{} videos in {:?}, failed: {:?}",
        feed.videos.len(),
        start.elapsed(),
        feed.failed
    );
    assert!(feed.videos.len() > 20);
    assert_eq!(feed.failed.len(), 1);
    assert!(
        feed.videos
            .is_sorted_by_key(|v| std::cmp::Reverse(v.published_at))
    );
    assert!(
        feed.videos
            .iter()
            .all(|v| v.published_at.is_some() && v.channel.is_some())
    );
    let start = std::time::Instant::now();
    yt.feed(channels[..3].to_vec(), FeedOptions::default())
        .await
        .unwrap();
    assert!(start.elapsed() < Duration::from_millis(100), "remembered");
    pause().await;
    let options = FeedOptions {
        details: true,
        refresh: false,
    };
    let feed = yt.feed(vec![STUDIO.into()], options).await.unwrap();
    let long: Vec<_> = feed
        .videos
        .iter()
        .filter(|v| v.kind == VideoKind::Video)
        .collect();
    most(&long, "duration", |v| v.duration.is_some());
    pause().await;
    let found = yt
        .recommendations(vec![SPRING.into(), RICK.into()], vec![], 20)
        .await
        .unwrap();
    println!("{} related, first: {}", found.len(), found[0].title);
    assert_eq!(found.len(), 20);
}

#[tokio::test]
#[ignore = "asks SponsorBlock"]
async fn sponsor_segments() {
    let yt = client("en", "US");
    let all = [
        SponsorCategory::Sponsor,
        SponsorCategory::SelfPromo,
        SponsorCategory::Interaction,
        SponsorCategory::Intro,
        SponsorCategory::Outro,
        SponsorCategory::Preview,
        SponsorCategory::Hook,
        SponsorCategory::Filler,
        SponsorCategory::MusicOfftopic,
        SponsorCategory::Highlight,
    ];
    let found = yt.sponsor_segments("thODYqd9G9U", &all).await.unwrap();
    println!("{found:?}");
    assert!(!found.is_empty());
    pause().await;
    let none = yt.sponsor_segments("zz0zz0zz0zz", &all).await.unwrap();
    assert!(none.is_empty());
}
