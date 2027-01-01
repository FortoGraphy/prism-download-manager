//! The places for downloads that run at once: Settings › Downloads and the limit of a queue.
//!
//! A download whose server says nothing isn't running, it only tries again now and then: its place
//! goes to the next one of another server meanwhile. When the server answers after all and every
//! place is taken, it waits for one again, in its old order. When nothing answers at all, the
//! connection is more likely gone than every server: one more is tried at a time, and goes back to
//! wait when it hears nothing either. An outage would start and end the whole list otherwise.
//! When each has been tried, they are tried again one by one, the one that waits longest first,
//! with a rest in between: a server that is back mustn't wait until the dead ones give up. On a
//! phone, where each question costs battery, one that keeps saying nothing is asked less and less
//! often.

use super::*;

/// How long a download has only been trying again before its place goes to another. A connection
/// that dropped is mostly back sooner.
const GIVES_WAY_AFTER: Duration = Duration::from_secs(3);
/// One whose server answered when its place was gone keeps its next place this long, however
/// slowly the server answers: it would never get anywhere otherwise.
const ITS_TURN: Duration = Duration::from_secs(120);
/// So many can wait for their servers next to the running ones.
const MOST_AT_ONCE: usize = 8;
/// And so many while nothing gives anything: the one that starts in its place shows whether the
/// others are only out of luck with their servers.
const MOST_WHEN_ALL_ARE_SILENT: usize = 1;
/// While nothing gives anything, a server that was asked in vain is asked again this much later.
const ASKED_AGAIN_AFTER: Duration = Duration::from_secs(20);
/// And no such one sooner than this after any other, however many wait.
const REST_BETWEEN: Duration = Duration::from_secs(6);
/// The longest a phone leaves a silent server alone.
const ASKED_AGAIN_AT_LAST: Duration = Duration::from_secs(600);
/// Silent for so long, a server gets one question at a time from a phone, not a few of them.
const ONE_QUESTION_AFTER: Duration = Duration::from_secs(60);

/// A server, as the address of a download says.
pub(crate) type Server = (String, u16);

fn server_of(i: &DownloadItem) -> Option<Server> {
    let url = url::Url::parse(&i.url).ok()?;
    Some((url.host_str()?.to_string(), url.port_or_known_default()?))
}

/// A server that was asked in place of a silent one and said nothing either.
#[derive(Debug, Clone, Copy)]
pub(crate) struct InVain {
    /// When the first of its downloads that heard nothing began ([`DownloadItem::last_try_at`]).
    began: i64,
    /// When that one gave up.
    first: Instant,
    /// When the last one did.
    asked: Instant,
}

impl InVain {
    /// How long it says nothing, as far as anybody asked.
    fn silent_for(&self) -> Duration {
        self.asked.duration_since(self.first)
    }

    /// How long a phone leaves the server alone before it asks it for `i`: as long again as it
    /// has been silent. Another of its files may be fine, and has its first turn without that.
    fn rest(&self, i: &DownloadItem) -> Duration {
        if started(i) < self.began {
            return ASKED_AGAIN_AFTER;
        }
        self.silent_for()
            .clamp(ASKED_AGAIN_AFTER, ASKED_AGAIN_AT_LAST)
    }
}

/// How a job that waits for its server is doing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Waiting {
    /// Since its last try that failed after something had come.
    pub since: Duration,
    /// It has a connection, and may only be waiting for the first bytes.
    pub connected: bool,
    /// Nothing is being tried now: it sleeps until the next try.
    pub sleeps: bool,
    /// How long the job runs.
    pub runs: Duration,
}

fn started(i: &DownloadItem) -> i64 {
    i.last_try_at.unwrap_or(0)
}

fn is_silent(w: Waiting) -> bool {
    w.since >= GIVES_WAY_AFTER && !w.connected
}

/// Whether it can go back to wait when its server says nothing. A torrent only looks for others,
/// and a file that is given once can't be asked for again.
fn goes_back(i: &DownloadItem) -> bool {
    matches!(i.kind, ItemKind::Hls | ItemKind::Dash) || jobs::may_ask_for_size(i)
}

impl State {
    /// Whether the download takes one of the places.
    pub(crate) fn has_place(&self, i: &DownloadItem) -> bool {
        self.is_running(i) && !self.quiet.contains(&i.id)
    }

    /// Also without a place, while its server is silent.
    fn is_running(&self, i: &DownloadItem) -> bool {
        i.status.is_active() || self.jobs.contains_key(&i.id) || self.starting.contains_key(&i.id)
    }

    /// How many places are taken, in one queue or in all.
    pub(super) fn places_taken(&self, queue: Option<&str>) -> usize {
        let of = |i: &&DownloadItem| queue.is_none() || i.queue_id.as_deref() == queue;
        let running = |i: &&DownloadItem| self.has_place(i);
        self.items.values().filter(of).filter(running).count()
    }

    /// Whether every place of downloads at once is taken.
    pub(super) fn is_full(&self) -> bool {
        let all = self.settings.downloads.max_simultaneous as usize;
        all > 0 && self.places_taken(None) >= all
    }

    /// The running queue of a download, whose limit it keeps to.
    fn running_queue(&self, i: &DownloadItem) -> Option<&Queue> {
        let queue = i.queue_id.as_deref()?;
        self.queues.iter().find(|x| x.id == queue && x.running)
    }

    /// Whether every place of the running queue of `i` is taken.
    pub(super) fn queue_is_full(&self, i: &DownloadItem) -> bool {
        (self.running_queue(i))
            .is_some_and(|q| self.places_taken(Some(&q.id)) >= q.max_concurrent as usize)
    }

    /// Whether more downloads run than may, in the queue of `id` or in all.
    fn too_many_with(&self, id: &str) -> bool {
        let all = self.settings.downloads.max_simultaneous as usize;
        (all > 0 && self.places_taken(None) > all) || self.too_many_in_queue(id).is_some()
    }

    /// The running queue of `id`, when more of its downloads run than may.
    fn too_many_in_queue(&self, id: &str) -> Option<&str> {
        let q = self.items.get(id).and_then(|i| self.running_queue(i))?;
        (self.places_taken(Some(&q.id)) > q.max_concurrent as usize).then_some(q.id.as_str())
    }

    /// What the job of `item` says of itself. One without a place never counts as running: its
    /// server has just answered and nothing is decided yet, or it has to wait and only stops.
    pub(super) fn progress_of(&self, item: &DownloadItem) -> Option<Progress> {
        let mut p = self.jobs.get(&item.id)?.progress(item);
        let runs = matches!(p.status, Status::Connecting | Status::Downloading);
        if runs && self.quiet.contains(&item.id) {
            p.status = Status::Retrying;
            p.speed = 0;
            p.eta_secs = None;
        }
        Some(p)
    }
}

/// The servers that say nothing now.
pub(super) struct SilentServers {
    servers: HashSet<Server>,
    /// Nothing comes from any other either.
    pub all: bool,
}

impl SilentServers {
    fn has(&self, i: &DownloadItem) -> bool {
        // yt-dlp gives up at once when it can't reach a page: a video isn't the one to try it.
        (self.all && i.kind == ItemKind::Video)
            || (!self.servers.is_empty() && server_of(i).is_some_and(|s| self.servers.contains(&s)))
    }

    /// The first of `waiting` that may start in the free ones of `limit` places. `running`: all
    /// that run, also those whose places others may have. In such a place there is no use in
    /// asking the same silent server for one more file.
    pub fn next<'a>(
        &self,
        waiting: Vec<&'a DownloadItem>,
        free: usize,
        limit: usize,
        running: usize,
    ) -> Vec<&'a DownloadItem> {
        let nobodys = limit.saturating_sub(running);
        let mut out = Vec::new();
        for i in waiting {
            if out.len() >= free {
                break;
            }
            if out.len() < nobodys || !self.has(i) {
                out.push(i);
            }
        }
        out
    }
}

impl State {
    pub(super) fn silent_servers(&self) -> SilentServers {
        let silent = (self.jobs.iter()).filter(|(_, j)| j.waiting().is_some_and(is_silent));
        let items = silent.filter_map(|(id, _)| self.items.get(id));
        let rest = (self.in_vain.values()).any(|v| v.asked.elapsed() < REST_BETWEEN);
        let mut servers: HashSet<Server> = (self.in_vain.iter())
            .filter(|(_, v)| rest || v.asked.elapsed() < ASKED_AGAIN_AFTER)
            .map(|(server, _)| server.clone())
            .collect();
        servers.extend(items.filter_map(server_of));
        SilentServers {
            servers,
            all: !self.something_comes(),
        }
    }

    /// Whether `i` runs in a place that another one gave up.
    fn is_extra(&self, i: &DownloadItem) -> bool {
        let all = self.settings.downloads.max_simultaneous as usize;
        (all > 0 && self.running(None) > all)
            || (self.running_queue(i))
                .is_some_and(|q| self.running(Some(&q.id)) > q.max_concurrent as usize)
    }

    /// How many downloads run in one queue or in all, also those without a place.
    pub(super) fn running(&self, queue: Option<&str>) -> usize {
        let of = |i: &&DownloadItem| queue.is_none() || i.queue_id.as_deref() == queue;
        self.items
            .values()
            .filter(of)
            .filter(|i| self.is_running(i))
            .count()
    }

    /// Whether any download gets something now.
    fn something_comes(&self) -> bool {
        let mut jobs = self.jobs.iter().filter(|(_, j)| j.goes_on());
        jobs.any(|(id, j)| (self.items.get(id)).is_some_and(|i| j.progress(i).speed > 0))
    }

    /// The ones that started after a silent one, in a place that was given up, and got nothing so
    /// far.
    fn newcomers(&self) -> impl Iterator<Item = (&DownloadItem, &Job)> {
        let quiet = self.quiet.iter().filter_map(|id| self.items.get(id));
        let since = quiet.map(started).min();
        (self.jobs.iter())
            .filter(|(id, j)| !self.quiet.contains(*id) && j.is_asking())
            .filter_map(|(id, j)| Some((self.items.get(id)?, j)))
            .filter(move |(i, _)| since.is_some_and(|s| started(i) > s) && self.is_extra(i))
    }

    /// What is known of the server of `i`, when it was asked in vain. Only on a phone.
    fn silent_so_far(&self, i: &DownloadItem) -> Option<&InVain> {
        if self.in_vain.is_empty() || !self.conditions.reported {
            return None;
        }
        self.in_vain.get(&server_of(i)?)
    }

    /// The last of them that hears nothing either.
    fn newcomer_in_vain(&self) -> Option<String> {
        // It has just failed once more, so it is silent since the first time.
        let one_is_enough = |i: &DownloadItem| {
            self.silent_so_far(i)
                .is_some_and(|v| v.first.elapsed() >= ONE_QUESTION_AFTER)
        };
        self.newcomers()
            .filter(|(i, j)| {
                j.waiting()
                    .is_some_and(|w| is_silent(w) || (w.sleeps && one_is_enough(i)))
            })
            .max_by_key(|(i, _)| started(i))
            .map(|(i, _)| i.id.clone())
    }

    /// The silent ones that still have a place, the last one that started first.
    fn silent_ones(&self) -> Vec<&DownloadItem> {
        let is_quiet = |id: &String, job: &Job| {
            job.waiting().is_some_and(|w| {
                is_silent(w) && (w.runs >= ITS_TURN || !self.answered_late.contains(id))
            })
        };
        let mut silent: Vec<&DownloadItem> = (self.jobs.iter())
            .filter(|(id, job)| !self.quiet.contains(*id) && is_quiet(id, job))
            .filter_map(|(id, _)| self.items.get(id))
            .collect();
        silent.sort_by_key(|i| std::cmp::Reverse((started(i), i.added_at, i.position)));
        silent
    }

    /// While nothing comes: the one that is asked next in a place given up, and who of `silent`
    /// has to give up its own for it first. Every server once, in the order of the list, then the
    /// one that was asked longest ago, each time for another of its files.
    fn next_to_ask<'a>(
        &'a self,
        silent: &[&'a DownloadItem],
    ) -> Option<(&'a DownloadItem, Option<&'a DownloadItem>)> {
        if self.quiet.is_empty() && silent.is_empty() {
            return None;
        }
        let servers = self.silent_servers();
        // One at a time.
        if !servers.all || self.newcomers().next().is_some() {
            return None;
        }
        // Counted once: the list can be long.
        let full = self.is_full();
        let full_queues: Vec<&str> = (self.queues.iter())
            .filter(|q| q.running)
            .filter(|q| self.places_taken(Some(&q.id)) >= q.max_concurrent as usize)
            .map(|q| q.id.as_str())
            .collect();
        let place = |i: &DownloadItem| {
            let queue = i.queue_id.as_deref().filter(|q| full_queues.contains(q));
            if !full && queue.is_none() {
                return Some(None);
            }
            let gives = |s: &&&DownloadItem| queue.is_none_or(|q| s.queue_id.as_deref() == Some(q));
            let gives = silent.iter().find(gives).filter(|_| goes_back(i))?;
            Some(Some(*gives))
        };
        // As they start: the queues first.
        let in_list = |i: &DownloadItem| match self.running_queue(i) {
            Some(q) => {
                let queue = self.queues.iter().position(|x| x.id == q.id);
                (queue.unwrap_or(0), i.position, i.added_at)
            }
            None => (usize::MAX, i.added_at, i.position),
        };
        let asked = |i: &DownloadItem| Some(self.in_vain.get(&server_of(i)?)?.asked);
        let rests = |i: &DownloadItem| {
            self.silent_so_far(i)
                .is_some_and(|v| v.asked.elapsed() < v.rest(i))
        };
        (self.items.values())
            .filter(|i| i.status == Status::Queued && !i.trashed && !self.is_running(i))
            .filter(|i| self.conditions.hold(i).is_none() && !servers.has(i) && !rests(i))
            .filter_map(|i| Some((i, place(i)?)))
            .min_by_key(|(i, _)| {
                let asked = asked(i);
                (asked, asked.map(|_| started(i)), in_list(i))
            })
    }

    /// The one to ask now, when its place is free.
    pub(super) fn to_ask(&self) -> Option<&DownloadItem> {
        let (item, gives) = self.next_to_ask(&[])?;
        gives.is_none().then_some(item)
    }

    /// One that only asks for its first bytes, in a place `id` could have: it started when that
    /// one's server was silent, and can wait instead of it.
    fn newcomer_before(&self, id: &str) -> Option<String> {
        let queue = self.too_many_in_queue(id);
        let since = self.items.get(id).map(started)?;
        (self.jobs.iter())
            .filter(|(other, j)| !self.quiet.contains(*other) && j.is_asking())
            .filter_map(|(other, _)| self.items.get(other))
            .filter(|i| queue.is_none() || i.queue_id.as_deref() == queue)
            .filter(|i| started(i) > since)
            .max_by_key(|i| started(i))
            .map(|i| i.id.clone())
    }
}

impl Core {
    /// The servers that were asked in vain are asked again without a long rest: the user has just
    /// opened the app, or there is another connection.
    pub fn ask_silent_servers_again(&self) {
        self.0.state.lock().in_vain.clear();
        self.0.wake.queues.notify_one();
    }

    /// The same for the servers of these downloads, which the user starts.
    pub(super) fn ask_servers_of(&self, ids: &[String]) {
        let mut guard = self.0.state.lock();
        let st = &mut *guard;
        for id in ids {
            if st.in_vain.is_empty() {
                return;
            }
            if let Some(server) = st.items.get(id).and_then(server_of) {
                st.in_vain.remove(&server);
            }
        }
    }

    /// Notes whose servers have gone quiet: their places are free from now on. The last ones that
    /// started give way first.
    pub(super) fn free_quiet_places(&self) {
        let mut guard = self.0.state.lock();
        let st = &mut *guard;
        st.quiet.retain(|id| st.jobs.contains_key(id));
        let comes = st.something_comes();
        if comes {
            st.in_vain.clear();
        } else if let Some(id) = st.newcomer_in_vain()
            && let Some(job) = st.jobs.get(&id)
        {
            tracing::info!(item = %id, "its server is silent too, it waits again");
            job.pause();
            let item = st.items.get(&id);
            if let Some((server, began)) = item.and_then(|i| Some((server_of(i)?, started(i)))) {
                let now = Instant::now();
                let new = InVain {
                    began,
                    first: now,
                    asked: now,
                };
                st.in_vain.entry(server).or_insert(new).asked = now;
            }
            st.quiet.insert(id.clone());
            st.holding.insert(id);
        }
        let most = if comes {
            MOST_AT_ONCE
        } else {
            MOST_WHEN_ALL_ARE_SILENT
        };
        let silent = st.silent_ones().into_iter();
        let free = silent.take(most.saturating_sub(st.quiet.len()));
        let mut free: Vec<String> = free.map(|i| i.id.clone()).collect();
        // The one whose turn it is may have no use for the places there are: they are of another
        // queue, or taken by what came in the meantime.
        if !comes && free.is_empty() && st.quiet.len() < MOST_AT_ONCE {
            let gives = st.next_to_ask(&st.silent_ones()).and_then(|(_, g)| g);
            free.extend(gives.map(|i| i.id.clone()));
        }
        for id in free {
            tracing::info!(item = %id, "the server is silent, its place is free for another");
            st.quiet.insert(id);
        }
    }

    /// The servers that answer again: their downloads run on, or wait when every place is taken.
    /// Counting the places and taking one is one step here and in `start_one`: neither can take
    /// the place the other has just counted as free.
    pub(super) fn answered_again(&self) {
        let mut guard = self.0.state.lock();
        let st = &mut *guard;
        if st.quiet.is_empty() {
            return;
        }
        let mut back: Vec<String> = (st.quiet.iter())
            .filter(|id| st.jobs.get(*id).is_none_or(Job::goes_on))
            .cloned()
            .collect();
        back.sort_by_key(|id| st.items.get(id).map(|i| (i.added_at, i.position)));
        for id in back {
            st.quiet.remove(&id);
            while st.too_many_with(&id)
                && let Some(other) = st.newcomer_before(&id)
                && let Some(job) = st.jobs.get(&other)
            {
                tracing::info!(item = %other, "it waits: a download before it goes on again");
                job.pause();
                st.quiet.insert(other.clone());
                st.holding.insert(other);
            }
            if !st.too_many_with(&id) {
                continue;
            }
            if let Some(job) = st.jobs.get(&id) {
                tracing::info!(item = %id, "the server answers again, but every place is taken");
                job.pause();
                // Without a place until it has stopped.
                st.quiet.insert(id.clone());
                st.holding.insert(id.clone());
                st.answered_late.insert(id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use prism_testserver::{ServerConfig, TestServer};

    /// A core that downloads one connection each, and `n` slow downloads that wait for a start.
    async fn slow_ones(server: &TestServer, dir: &Path, n: usize) -> (Core, Vec<String>) {
        let core = Core::start(CoreOptions {
            data_dir: dir.join("data"),
            ipc: false,
            clipboard: false,
        })
        .await
        .unwrap();
        core.update_settings(&serde_json::json!({"downloads": {
            "defaultDir": dir.join("dl"), "useCategoryFolders": false, "defaultConnections": 1,
        }}))
        .unwrap();
        let new = |n: usize| NewItem {
            url: server.url(&format!(
                "/file/{n}.bin?size=2000000&seed={n}&throttle=500000"
            )),
            ..Default::default()
        };
        let items = core.add_items((0..n).map(new).collect(), StartMode::Later);
        let ids = items.unwrap().into_iter().map(|i| i.id).collect();
        (core, ids)
    }

    fn limit(core: &Core, at_once: u32) {
        let limit = serde_json::json!({"downloads": {"maxSimultaneous": at_once}});
        core.update_settings(&limit).unwrap();
    }

    fn in_state(core: &Core, ids: &[String], status: Status) -> usize {
        let is = |id: &&String| core.item(id).unwrap().status == status;
        ids.iter().filter(is).count()
    }

    async fn until(what: &str, done: impl Fn() -> bool) {
        let begun = Instant::now();
        while !done() {
            assert!(begun.elapsed() < Duration::from_secs(30), "{what}");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// Several links tapped at once, each from its own thread: no more run than may.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn starts_at_the_same_moment_keep_the_limit() {
        let server = TestServer::start(ServerConfig::default()).await.unwrap();
        for _ in 0..5 {
            let tmp = tempfile::tempdir().unwrap();
            let (core, ids) = slow_ones(&server, tmp.path(), 8).await;
            limit(&core, 2);
            let together = std::sync::Barrier::new(ids.len());
            std::thread::scope(|threads| {
                for id in &ids {
                    let (core, together) = (&core, &together);
                    threads.spawn(move || {
                        together.wait();
                        core.start_items(std::slice::from_ref(id));
                    });
                }
            });
            assert_eq!(in_state(&core, &ids, Status::Queued), 6);
            assert_eq!(core.0.state.lock().jobs.len(), 2);
            core.shutdown().await;
        }
    }

    /// The server answers again while the queues are just starting something and every place is
    /// taken: it steps back at once, and nobody is told that it runs.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn one_without_a_place_steps_back_at_once() {
        let server = TestServer::start(ServerConfig::default()).await.unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let (core, ids) = slow_ones(&server, tmp.path(), 2).await;
        core.start_items(&ids);
        until("both run", || {
            in_state(&core, &ids, Status::Downloading) == 2
        })
        .await;
        {
            let _queues = core.0.admission.lock();
            limit(&core, 1);
            core.0.state.lock().quiet.insert(ids[0].clone());
            core.answered_again();
            let st = core.0.state.lock();
            assert!(st.holding.contains(&ids[0]) && !st.holding.contains(&ids[1]));
            if let Some(p) = st.progress_of(&st.items[&ids[0]]) {
                assert_eq!((p.status, p.speed), (Status::Retrying, 0));
            }
        }
        until("it waits", || {
            in_state(&core, &ids[..1], Status::Queued) == 1
        })
        .await;
        assert_eq!(in_state(&core, &ids[1..], Status::Downloading), 1);
        // The user pausing it while it steps back is the last word.
        core.start_items(&ids[..1]);
        limit(&core, 2);
        until("both run", || {
            in_state(&core, &ids, Status::Downloading) == 2
        })
        .await;
        limit(&core, 1);
        core.pause_items(&ids[..1]);
        core.0.state.lock().quiet.insert(ids[0].clone());
        core.answered_again();
        until("it's paused", || {
            in_state(&core, &ids[..1], Status::Paused) == 1
        })
        .await;
        core.shutdown().await;
    }

    /// Who may start in a place that a silent one gave up.
    #[test]
    fn a_place_given_up_goes_to_another_server() {
        let item = |url: &str, kind| DownloadItem {
            id: url.into(),
            url: url.into(),
            kind,
            ..Default::default()
        };
        let list = [
            item("https://a.test/2.bin", ItemKind::Http),
            item("https://v.test/1", ItemKind::Video),
            item("https://b.test/3.bin", ItemKind::Http),
        ];
        let mut silent = SilentServers {
            servers: [("a.test".to_string(), 443)].into(),
            all: true,
        };
        let next = |s: &SilentServers, free, running| -> Vec<String> {
            let next = s.next(list.iter().collect(), free, 3, running);
            next.into_iter().map(|i| i.id.clone()).collect()
        };
        assert_eq!(next(&silent, 1, 3), ["https://b.test/3.bin"]);
        // Two are nobody's.
        assert_eq!(
            next(&silent, 3, 1),
            list.iter().map(|i| i.id.clone()).collect::<Vec<_>>()
        );
        silent.all = false;
        assert_eq!(next(&silent, 1, 3), ["https://v.test/1"]);
    }

    #[test]
    fn a_silent_server_rests_as_long_again_as_it_is_silent() {
        let now = Instant::now();
        let silent = |secs: u64| InVain {
            began: 1000,
            first: now,
            asked: now + Duration::from_secs(secs),
        };
        let tried_at = |at: Option<i64>| DownloadItem {
            last_try_at: at,
            ..Default::default()
        };
        let rest = |secs, at| silent(secs).rest(&tried_at(at)).as_secs();
        let tried = Some(1000);
        assert_eq!([0, 20, 50, 599].map(|s| rest(s, tried)), [20, 20, 50, 599]);
        assert_eq!(rest(100_000, tried), 600);
        // Another file of the server that had no turn yet, or not since it is silent.
        assert_eq!([None, Some(999)].map(|at| rest(100_000, at)), [20, 20]);
    }

    /// A phone (the app reports the connection) with one place, held by a dead server, and one
    /// more of another dead server that waits and was asked in vain.
    async fn asked_in_vain(dir: &Path, phone: bool) -> (Core, String) {
        let server = TestServer::start(ServerConfig::default()).await.unwrap();
        let (core, _) = slow_ones(&server, dir, 0).await;
        limit(&core, 1);
        if phone {
            core.set_network(Network {
                online: true,
                metered: false,
            });
        }
        let mut last = String::new();
        for _ in 0..2 {
            // It hangs up at once: a port nobody listens on takes Windows two seconds.
            let dead = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let at = dead.local_addr().unwrap();
            tokio::spawn(async move { while dead.accept().await.is_ok() {} });
            let new = NewItem {
                url: format!("http://{at}/a.bin"),
                ..Default::default()
            };
            let added = core.add_items(vec![new], StartMode::Now).unwrap();
            last = added[0].id.clone();
        }
        until("nobody asks its server", || waits_in_vain(&core, &last)).await;
        (core, last)
    }

    fn waits_in_vain(core: &Core, id: &str) -> bool {
        let st = core.0.state.lock();
        let i = &st.items[id];
        i.status == Status::Queued
            && i.last_try_at.is_some()
            && st.in_vain.contains_key(&server_of(i).unwrap())
    }

    /// As if its server had been silent for five minutes, and was asked half a minute ago.
    fn silent_for_minutes(core: &Core, id: &str) -> Option<i64> {
        let mut st = core.0.state.lock();
        let server = server_of(&st.items[id]).unwrap();
        let ago = |secs| Instant::now().checked_sub(Duration::from_secs(secs));
        let v = st.in_vain.get_mut(&server).unwrap();
        v.first = ago(330).unwrap();
        v.asked = ago(30).unwrap();
        st.items[id].last_try_at
    }

    /// A phone doesn't ask it now, but at once when something may have changed.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_phone_asks_a_server_that_stays_silent_less_often() {
        let tmp = tempfile::tempdir().unwrap();
        let (core, id) = asked_in_vain(tmp.path(), true).await;
        let tried = |id: &str| core.item(id).unwrap().last_try_at;
        let one = std::slice::from_ref(&id);
        let news: [(&str, &dyn Fn()); 4] = [
            ("the app is opened", &|| core.ask_silent_servers_again()),
            ("try again", &|| core.start_items(one)),
            ("another address", &|| core.network_changed()),
            ("mobile data", &|| {
                core.set_metered_allowed(true);
                core.set_network(Network {
                    online: true,
                    metered: true,
                });
            }),
        ];
        for (what, happens) in news {
            until("it doesn't wait", || waits_in_vain(&core, &id)).await;
            let before = silent_for_minutes(&core, &id);
            tokio::time::sleep(Duration::from_millis(2500)).await;
            assert_eq!(tried(&id), before, "{what}: asked too soon");
            happens();
            until(what, || tried(&id) != before).await;
        }
        // A file that had no turn yet has it as soon as ever, also at that server.
        until("it doesn't wait", || waits_in_vain(&core, &id)).await;
        let before = silent_for_minutes(&core, &id);
        let mut new = NewItem {
            url: core.item(&id).unwrap().url.replace("a.bin", "b.bin"),
            ..Default::default()
        };
        new.file_name = Some("b.bin".into());
        let other = core.add_items(vec![new], StartMode::Queue("main".into()));
        let other = other.unwrap()[0].id.clone();
        core.start_queue("main");
        until("the other file waits", || tried(&other).is_some()).await;
        assert_eq!(tried(&id), before);
        core.shutdown().await;
    }

    /// On a computer nothing changes: it is asked again after the short rest.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_computer_asks_as_often_as_ever() {
        let tmp = tempfile::tempdir().unwrap();
        let (core, id) = asked_in_vain(tmp.path(), false).await;
        let before = silent_for_minutes(&core, &id);
        until("it isn't asked again", || {
            core.item(&id).unwrap().last_try_at != before
        })
        .await;
        core.shutdown().await;
    }

    /// A server that has been silent for long gets one question, not all that fit into the time
    /// others have.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn one_question_is_enough_for_a_long_silent_server() {
        let tmp = tempfile::tempdir().unwrap();
        let (core, id) = asked_in_vain(tmp.path(), true).await;
        silent_for_minutes(&core, &id);
        // It was asked only once in those minutes.
        for v in core.0.state.lock().in_vain.values_mut() {
            v.asked = v.first;
        }
        {
            // Nothing but this test decides about the places.
            let _queues = core.0.admission.lock();
            core.start_waiting(std::slice::from_ref(&id));
            // One place is all there is: it is given up as `free_quiet_places` does it.
            assert!(core.0.state.lock().jobs.contains_key(&id));
            let begun = Instant::now();
            loop {
                assert!(begun.elapsed() < Duration::from_secs(30), "it never waits");
                let mut st = core.0.state.lock();
                let w = st.jobs[&id].waiting();
                if w.is_some_and(|w| w.sleeps && !is_silent(w)) {
                    assert_eq!(st.newcomer_in_vain().as_ref(), Some(&id));
                    let server = server_of(&st.items[&id]).unwrap();
                    let known = st.in_vain.remove(&server).unwrap();
                    assert_eq!(st.newcomer_in_vain(), None, "the first time it has longer");
                    st.in_vain.insert(server, known);
                    break;
                }
                drop(st);
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        until("it doesn't step back", || waits_in_vain(&core, &id)).await;
        core.shutdown().await;
    }

    /// One that has just used up its tries doesn't look like one whose server answers: it fails,
    /// and doesn't wait for a place to begin them all again.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn one_that_gave_up_fails() {
        let server = TestServer::start(ServerConfig::default()).await.unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let (core, mut ids) = slow_ones(&server, tmp.path(), 1).await;
        core.update_settings(&serde_json::json!({"downloads": {"maxRetries": 1}}))
            .unwrap();
        let nobody = {
            let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            port.local_addr().unwrap()
        };
        let new = NewItem {
            url: format!("http://{nobody}/a.bin"),
            ..Default::default()
        };
        ids.push(
            core.add_items(vec![new], StartMode::Later)
                .unwrap()
                .remove(0)
                .id,
        );
        core.start_items(&ids);
        let dead = ids[1].clone();
        // What became of it isn't noted yet.
        core.0.state.lock().starting.insert(dead.clone(), false);
        until("it doesn't give up", || {
            let st = core.0.state.lock();
            let job = st.jobs.get(&dead).unwrap();
            job.waiting().is_none() && !job.goes_on()
        })
        .await;
        limit(&core, 1);
        core.0.state.lock().quiet.insert(dead.clone());
        core.answered_again();
        assert!(!core.0.state.lock().holding.contains(&dead));
        core.0.state.lock().starting.remove(&dead);
        until("it isn't told", || {
            in_state(&core, &ids[1..], Status::Failed) == 1
        })
        .await;
        core.shutdown().await;
    }

    /// "Resume" right after "Pause", before the download has stopped, isn't lost.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_start_while_it_still_stops_counts() {
        let server = TestServer::start(ServerConfig::default()).await.unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let (core, ids) = slow_ones(&server, tmp.path(), 1).await;
        core.start_items(&ids);
        until("it runs", || {
            in_state(&core, &ids, Status::Downloading) == 1
        })
        .await;
        core.pause_items(&ids);
        core.start_items(&ids);
        until("it doesn't go on", || {
            in_state(&core, &ids, Status::Completed) == 1
        })
        .await;
        core.shutdown().await;
    }

    /// "Download again" waits for a place as any other start.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn downloading_again_keeps_the_limit() {
        let server = TestServer::start(ServerConfig::default()).await.unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let (core, ids) = slow_ones(&server, tmp.path(), 2).await;
        limit(&core, 1);
        core.start_items(&ids[..1]);
        core.redownload(&ids[1]).unwrap();
        assert_eq!(core.item(&ids[1]).unwrap().status, Status::Queued);
        until("its turn doesn't come", || {
            in_state(&core, &ids, Status::Completed) == 2
        })
        .await;
        core.shutdown().await;
    }
}
