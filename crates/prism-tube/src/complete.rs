//! Fills in what an import couldn't know: ids of channels known only by their address, names and
//! pictures of channels, titles of videos. The library remembers what is still missing, so the
//! app may end at any moment and the next call goes on.

use crate::client::{Client, PAGES_AT_ONCE, is_over};
use crate::error::{Result, TubeError};
use crate::library::{Library, LibraryResult, StoredVideo, Unknown};
use crate::link::Target;
use futures_util::{StreamExt, stream};
use std::sync::Arc;
use std::time::Duration;

/// Videos between two savings.
const BATCH: u32 = 100;
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// YouTube's own channel. When not even this address leads anywhere, the others say nothing.
const LIVING: &str = "https://www.youtube.com/@YouTube";

/// When to ask again about something whose answer was lost while the others got theirs.
fn pause(e: &TubeError) -> Duration {
    match e {
        TubeError::Timeout | TubeError::Server { .. } => Duration::from_secs(10 * 60),
        // It came and made no sense.
        _ => DAY,
    }
}

/// The library off the async threads. Its troubles end this go like a lost network does.
async fn db<T: Send + 'static>(
    library: &Arc<Library>,
    f: impl FnOnce(&Library) -> LibraryResult<T> + Send + 'static,
) -> Option<T> {
    let library = library.clone();
    tokio::task::spawn_blocking(move || f(&library))
        .await
        .ok()?
        .inspect_err(|e| tracing::warn!("Prism Tube's library isn't being completed: {e}"))
        .ok()
}

/// Puts off what had no answer, or a strange one. When the whole go ended early, it says nothing
/// about them: they only go behind the others.
async fn put_off(
    library: &Arc<Library>,
    what: Unknown,
    lost: Vec<(String, TubeError)>,
    end: &Result<()>,
) {
    let ended = end.is_err();
    db(library, move |l| {
        for (id, e) in &lost {
            let wait = if ended { Duration::ZERO } else { pause(e) };
            l.ask_later(what, id, wait)?;
        }
        Ok(())
    })
    .await;
}

impl Client {
    /// One go, at most this many addresses, pictures of channels and titles of videos; the rest
    /// is for the next one. `changed` is called after every change. An error says why YouTube
    /// stopped answering; everything until then is saved.
    pub async fn complete(
        &self,
        library: Arc<Library>,
        channels: u32,
        videos: u32,
        changed: impl Fn(),
    ) -> Result<()> {
        self.find_channels(&library, channels, &changed).await?;
        self.fill_channels(&library, channels, &changed).await?;
        self.fill_videos(&library, videos, &changed).await
    }

    async fn find_channels(
        &self,
        library: &Arc<Library>,
        most: u32,
        changed: &impl Fn(),
    ) -> Result<()> {
        let urls = db(library, move |l| l.lookups(most)).await;
        let asked = stream::iter(urls.unwrap_or_default())
            .map(|url| async move {
                let answer = self.resolve(&url).await;
                (url, answer)
            })
            .buffer_unordered(PAGES_AT_ONCE);
        let mut asked = std::pin::pin!(asked);
        let (mut found, mut in_a_row, mut end) = (false, 0, Ok(()));
        let (mut dead, mut lost) = (Vec::new(), Vec::new());
        while let Some((url, answer)) = asked.next().await {
            in_a_row += 1;
            match answer {
                Ok(Target::Channel { id, .. }) => {
                    // Each one saved at once: collected first, they would be lost with the app.
                    let saved = db(library, move |l| l.found_lookup(&url, &id));
                    if saved.await.is_none() {
                        break;
                    }
                    (found, in_a_row) = (true, 0);
                    changed();
                }
                Ok(_) | Err(TubeError::NotFound) => {
                    in_a_row = 0;
                    dead.push(url);
                }
                Err(e) => {
                    end = if is_over(&e, in_a_row) {
                        Err(e.clone())
                    } else {
                        Ok(())
                    };
                    lost.push((url, e));
                    if end.is_err() {
                        break;
                    }
                }
            }
        }
        put_off(library, Unknown::Address, lost, &end).await;
        // With no living one among them, it may be the way to ask that's gone.
        let sure = found
            || (!dead.is_empty()
                && end.is_ok()
                && matches!(self.resolve(LIVING).await, Ok(Target::Channel { .. })));
        db(library, move |l| {
            for url in &dead {
                if sure {
                    l.forget_lookup(url)?;
                } else {
                    l.ask_later(Unknown::Address, url, DAY)?;
                }
            }
            Ok(())
        })
        .await;
        end
    }

    async fn fill_channels(
        &self,
        library: &Arc<Library>,
        most: u32,
        changed: &impl Fn(),
    ) -> Result<()> {
        let ids = db(library, move |l| l.channels_without_picture(most)).await;
        let asked = stream::iter(ids.unwrap_or_default())
            .map(|id| async move {
                let answer = self.channel_info(&id).await;
                (id, answer)
            })
            .buffer_unordered(PAGES_AT_ONCE);
        let mut asked = std::pin::pin!(asked);
        let (mut in_a_row, mut end, mut lost) = (0, Ok(()), Vec::new());
        while let Some((id, answer)) = asked.next().await {
            in_a_row += 1;
            let found = match answer {
                Ok(c) => Some((c.name, c.avatar.map(|a| a.small))),
                // The channel is gone.
                Err(TubeError::NotFound | TubeError::Private | TubeError::Unavailable { .. }) => {
                    None
                }
                Err(e) => {
                    end = if is_over(&e, in_a_row) {
                        Err(e.clone())
                    } else {
                        Ok(())
                    };
                    lost.push((id, e));
                    if end.is_err() {
                        break;
                    }
                    continue;
                }
            };
            in_a_row = 0;
            let saved = db(library, move |l| {
                let found = found
                    .as_ref()
                    .map(|(name, a)| (name.as_str(), a.as_deref()));
                l.asked_about_channel(&id, found)
            });
            if saved.await.is_none() {
                break;
            }
            changed();
        }
        put_off(library, Unknown::Channel, lost, &end).await;
        end
    }

    async fn fill_videos(
        &self,
        library: &Arc<Library>,
        mut left: u32,
        changed: &impl Fn(),
    ) -> Result<()> {
        while left > 0 {
            let count = left.min(BATCH);
            left -= count;
            let ids = db(library, move |l| l.videos_without_title(count)).await;
            let Some(ids) = ids.filter(|ids| !ids.is_empty()) else {
                break;
            };
            let details = self.video_details(ids).await;
            let end = details.stopped.map_or(Ok(()), Err);
            put_off(library, Unknown::Video, details.lost, &end).await;
            let saved = db(library, move |l| {
                let videos: Vec<StoredVideo> = details.found.into_iter().map(Into::into).collect();
                l.update_videos(&videos)?;
                l.missing_videos(&details.missing)
            });
            if saved.await.is_none() {
                break;
            }
            changed();
            end?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testserver::{Answer, client};
    use serde_json::{Value, json};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::Duration;

    /// Every question gets its answer, only on a busy computer it may take a while.
    const WAIT: Duration = Duration::from_secs(20);
    const SHORT: Duration = Duration::from_millis(400);

    /// "UC" and 22 characters.
    fn channel(n: usize) -> String {
        format!("UC{n:022}")
    }

    fn with_addresses(count: usize) -> Arc<Library> {
        let library = Arc::new(Library::open_in_memory().unwrap());
        let rows: Vec<Value> = (0..count)
            .map(|n| json!({"url": format!("https://www.youtube.com/@name{n}"), "name": format!("Name {n}")}))
            .collect();
        let file = json!({"subscriptions": rows}).to_string();
        let report = library.import_data("s.json", file.as_bytes()).unwrap();
        assert_eq!(report.lookups.len(), count);
        library
    }

    /// The channel behind "https://www.youtube.com/@name7".
    fn resolved(body: &Value) -> Answer {
        let n: usize = body["url"].as_str().unwrap()["https://www.youtube.com/@name".len()..]
            .parse()
            .unwrap();
        Answer::Json(json!({"endpoint": {"browseEndpoint": {"browseId": channel(n)}}}))
    }

    #[tokio::test]
    async fn imported_addresses_survive_a_block_in_the_middle() {
        let library = with_addresses(40);
        let (count, open) = (AtomicUsize::new(0), Arc::new(AtomicBool::new(false)));
        let door = open.clone();
        let (yt, asked) = client("cs", WAIT, move |path, body| {
            if !path.contains("resolve_url") {
                return Answer::Status(404);
            }
            if count.fetch_add(1, Ordering::SeqCst) >= 10 && !door.load(Ordering::SeqCst) {
                return Answer::Status(429);
            }
            resolved(body)
        })
        .await;
        let end = yt.complete(library.clone(), 100, 100, || ()).await;
        assert_eq!(end, Err(TubeError::Blocked));
        // What was found is there at once, with the name from the file.
        let found = library.subscriptions().unwrap();
        assert!((8..=10).contains(&found.len()), "{}", found.len());
        assert!(found[0].name.starts_with("Name "));
        assert_eq!(library.lookups_left().unwrap() as usize, 40 - found.len());
        // Nobody was asked after the block.
        assert!(
            asked.lock().len() <= 10 + PAGES_AT_ONCE,
            "{}",
            asked.lock().len()
        );

        open.store(true, Ordering::SeqCst);
        yt.complete(library.clone(), 100, 100, || ()).await.unwrap();
        assert_eq!(library.subscriptions().unwrap().len(), 40);
        assert_eq!(library.lookups_left().unwrap(), 0);
    }

    #[tokio::test]
    async fn addresses_wait_for_the_network_and_dead_ones_are_forgotten() {
        let library = with_addresses(3);
        let (yt, _) = client("en", SHORT, |_, _| Answer::Silence).await;
        let end = yt.complete(library.clone(), 100, 100, || ()).await;
        assert_eq!(end, Err(TubeError::Timeout));
        assert_eq!(library.lookups_left().unwrap(), 3);

        let (yt, asked) = client("en", WAIT, |path, body| match body["url"].as_str() {
            Some(url) if url.ends_with('0') => Answer::Status(404),
            Some(url) if url.ends_with('1') => Answer::Text("<html>".into()),
            Some(_) => resolved(body),
            None if path.contains("browse") => Answer::Status(404),
            None => Answer::Status(500),
        })
        .await;
        yt.complete(library.clone(), 100, 100, || ()).await.unwrap();
        assert_eq!(library.subscriptions().unwrap().len(), 1);
        // The one with an answer nobody understands waits for another day.
        assert_eq!(library.lookups_left().unwrap(), 1);
        assert!(library.lookups(10).unwrap().is_empty());
        // A channel without a page isn't asked about again and again.
        let before = asked.lock().len();
        yt.complete(library.clone(), 100, 100, || ()).await.unwrap();
        assert_eq!(asked.lock().len(), before);
    }

    fn with_videos(count: usize) -> Arc<Library> {
        let library = Arc::new(Library::open_in_memory().unwrap());
        let rows: String = (0..count)
            .map(|n| format!("video{n:06},2024-05-01T10:20:30+00:00\n"))
            .collect();
        library
            .import_data("Films-videos.csv", rows.as_bytes())
            .unwrap();
        library
    }

    fn details(body: &Value) -> Answer {
        let id = body["videoId"].as_str().unwrap();
        Answer::Json(json!({"playabilityStatus": {"status": "OK"},
            "videoDetails": {"videoId": id, "title": format!("Title of {id}")}}))
    }

    /// Hundreds of removed videos at the front must not hide the living ones behind them.
    #[tokio::test]
    async fn titles_behind_many_removed_videos() {
        let library = with_videos(320);
        let (yt, asked) = client("cs", WAIT, |_, body| {
            match body["videoId"].as_str().unwrap()[5..]
                .parse::<usize>()
                .unwrap()
            {
                0..250 => Answer::Json(json!({"playabilityStatus": {"status": "ERROR",
                    "reason": "Video není dostupné"}})),
                _ => details(body),
            }
        })
        .await;
        yt.complete(library.clone(), 100, 1000, || ())
            .await
            .unwrap();
        let list = library.playlists().unwrap().pop().unwrap();
        let videos = library.playlist_videos(&list.id).unwrap();
        let titled = videos.iter().filter(|v| !v.title.is_empty()).count();
        assert_eq!(titled, 70);
        assert_eq!(asked.lock().len(), 320);
        // The removed ones aren't asked about at every refresh.
        yt.complete(library.clone(), 100, 1000, || ())
            .await
            .unwrap();
        assert_eq!(asked.lock().len(), 320);
    }

    #[tokio::test]
    async fn titles_found_before_a_block_are_kept() {
        let library = with_videos(60);
        let (yt, _) = client("cs", WAIT, |_, body| {
            match body["videoId"].as_str().unwrap()[5..]
                .parse::<usize>()
                .unwrap()
            {
                0..30 => details(body),
                // The check for robots answers in the language that was asked for.
                _ if body["context"]["client"]["hl"] == "en" => {
                    Answer::Json(json!({"playabilityStatus": {"status": "LOGIN_REQUIRED",
                        "reason": "Sign in to confirm you’re not a bot"}}))
                }
                _ => Answer::Json(json!({"playabilityStatus": {"status": "LOGIN_REQUIRED",
                    "reason": "Přihlaste se"}})),
            }
        })
        .await;
        let end = yt.complete(library.clone(), 100, 1000, || ()).await;
        assert_eq!(end, Err(TubeError::Blocked));
        assert_eq!(library.videos_without_title(100).unwrap().len(), 30);
    }

    #[tokio::test]
    async fn a_private_video_is_not_a_block() {
        let (yt, _) = client("cs", WAIT, |_, body| {
            let english = body["context"]["client"]["hl"] == "en";
            match body["videoId"].as_str() {
                Some("video000000") => Answer::Json(json!({"playabilityStatus": {
                    "status": "LOGIN_REQUIRED",
                    "reason": if english { "Private video" } else { "Soukromé video" }}})),
                // Something new instead of an answer: not a reason to give the video up.
                Some("video000002") => Answer::Json(json!({"surprise": 1})),
                _ => details(body),
            }
        })
        .await;
        let ids = (0..4).map(|n| format!("video{n:06}")).collect();
        let found = yt.video_details(ids).await;
        assert_eq!(found.missing, ["video000000"]);
        assert_eq!(found.found.len(), 2);
        assert_eq!(found.lost, [("video000002".into(), TubeError::Changed)]);
        assert_eq!(found.stopped, None);
    }

    /// One video or address YouTube always answers strangely about has its own trouble: those
    /// behind it aren't kept waiting for it.
    #[tokio::test]
    async fn one_strange_answer_holds_nobody_behind_it() {
        let library = with_videos(40);
        let (yt, asked) = client("cs", WAIT, |_, body| {
            match body["videoId"].as_str().unwrap()[5..]
                .parse::<usize>()
                .unwrap()
            {
                0 => Answer::Json(json!({"surprise": 1})),
                20 => Answer::Status(500),
                _ => details(body),
            }
        })
        .await;
        yt.complete(library.clone(), 100, 1000, || ())
            .await
            .unwrap();
        let list = library.playlists().unwrap().pop().unwrap();
        let videos = library.playlist_videos(&list.id).unwrap();
        assert_eq!(videos.iter().filter(|v| v.title.is_empty()).count(), 2);
        // Each was asked once, and neither is asked again right away.
        assert_eq!(asked.lock().len(), 40);
        assert!(library.videos_without_title(10).unwrap().is_empty());

        let library = with_addresses(12);
        let (yt, _) = client("cs", WAIT, |path, body| match body["url"].as_str() {
            Some(url) if url.ends_with("name0") => Answer::Status(500),
            Some(_) => resolved(body),
            None if path.contains("browse") => Answer::Status(404),
            None => Answer::Status(500),
        })
        .await;
        yt.complete(library.clone(), 100, 100, || ()).await.unwrap();
        assert_eq!(library.subscriptions().unwrap().len(), 11);
        assert_eq!(library.lookups_left().unwrap(), 1);
    }

    /// Several strange answers one after another end the go. The next one starts with the others.
    #[tokio::test]
    async fn those_that_ended_a_go_are_the_last_in_the_next_one() {
        let library = with_videos(12);
        let (yt, _) = client("cs", WAIT, |_, body| {
            let n: usize = body["videoId"].as_str().unwrap()[5..].parse().unwrap();
            if n < PAGES_AT_ONCE {
                return Answer::Status(500);
            }
            details(body)
        })
        .await;
        let end = yt.complete(library.clone(), 10, 1000, || ()).await;
        assert_eq!(end, Err(TubeError::Server { status: 500 }));
        let waiting = library.videos_without_title(100).unwrap();
        assert_eq!(waiting.len(), 12);
        assert_eq!(waiting[0], "video000003");
        let _ = yt.complete(library.clone(), 10, 1000, || ()).await;
        let list = library.playlists().unwrap().pop().unwrap();
        let videos = library.playlist_videos(&list.id).unwrap();
        assert_eq!(videos.iter().filter(|v| v.title.is_empty()).count(), 3);

        let library = with_addresses(12);
        let (yt, _) = client("cs", WAIT, |path, body| {
            if !path.contains("resolve_url") {
                return Answer::Status(404);
            }
            let url = body["url"].as_str().unwrap();
            // More than are asked at once, so no other answer comes between them.
            let n: usize = url.rsplit("name").next().unwrap().parse().unwrap();
            if n < 2 * PAGES_AT_ONCE {
                return Answer::Status(500);
            }
            resolved(body)
        })
        .await;
        for _ in 0..3 {
            let _ = yt.complete(library.clone(), 100, 100, || ()).await;
        }
        assert_eq!(library.subscriptions().unwrap().len(), 6);
        assert_eq!(library.lookups_left().unwrap(), 6);
    }

    /// YouTube takes the question for addresses away one day: every address would look dead.
    #[tokio::test]
    async fn no_address_is_forgotten_while_none_is_found() {
        for answer in [|| Answer::Status(404), || Answer::Json(json!({"new": 1}))] {
            let library = with_addresses(6);
            let (yt, _) = client("cs", WAIT, move |_, _| answer()).await;
            let _ = yt.complete(library.clone(), 100, 100, || ()).await;
            assert_eq!(library.lookups_left().unwrap(), 6);
        }
        // When only they are dead, nobody asks about them every day.
        let library = with_addresses(6);
        let (yt, asked) = client("cs", WAIT, |_, body| {
            if body["url"] == LIVING {
                return Answer::Json(
                    json!({"endpoint": {"browseEndpoint": {"browseId": channel(1)}}}),
                );
            }
            Answer::Status(404)
        })
        .await;
        yt.complete(library.clone(), 100, 100, || ()).await.unwrap();
        assert_eq!(library.lookups_left().unwrap(), 0);
        assert_eq!(asked.lock().len(), 7);
        // The one asked about for certainty isn't subscribed to.
        assert!(library.subscriptions().unwrap().is_empty());
    }
}
