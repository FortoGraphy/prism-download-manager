//! Handing a download over to the system's own downloader (iOS: a background `URLSession`), which
//! goes on while the app doesn't run, and taking its bytes back.
//!
//! [`Core::handoff`] stops a download and says what is left of it, in a few large ranges. From
//! then on the download is the system's: it waits as [`Status::Queued`] with
//! [`HoldReason::System`], and neither Start, Pause, a queue nor a restart of the app moves it.
//! The app gives every file the system finished to [`Core::handoff_apply`], then calls
//! [`Core::handoff_finish`], and the download goes on as usual with whatever is still missing
//! (nothing: the file is checked and put in its place), or [`Core::handoff_cancel`], which leaves
//! it paused. Deleting the download, and downloading it again from the start, end it too.
//!
//! What was handed over is kept next to the download's request, as in `extract.rs`.

use super::*;
use prism_engine::ResumeState;
use std::sync::atomic::AtomicU64;

/// Key of the request that holds the [`Handoff`] (a number while the download still stops for it:
/// the call of [`Core::handoff`] that does it).
const KEY: &str = "handoff";
/// More tasks than this make the system wait longer between them.
const MAX_RANGES: usize = 4;
/// How long a running download may take to stop for a file that came another way.
pub(super) const STOP_WAIT: Duration = Duration::from_secs(20);
/// And how long for the system's downloader: the app may be stopped itself soon.
const HAND_OVER_WAIT: Duration = Duration::from_secs(3);
/// How often to look whether something has ended.
const LOOK_AGAIN: Duration = Duration::from_millis(5);

/// What is left of a download for the system's downloader (see [`Core::handoff`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Handoff {
    pub id: String,
    pub file_name: String,
    pub total_size: u64,
    /// What Prism has of it already.
    pub downloaded: u64,
    /// The file's version on the server.
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    /// To send as `If-Range`: a server whose file has changed then answers 200 with the whole
    /// file, which isn't a range to apply.
    pub if_range: Option<String>,
    /// It may use mobile data, as far as is known now.
    pub metered: bool,
    pub ranges: Vec<HandoffRange>,
}

/// One request for the system's downloader. Only the body of a 206 answer (or of a 200 when the
/// range is the whole file) may be given to [`Core::handoff_apply`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HandoffRange {
    pub index: u32,
    pub url: String,
    /// Everything but `Range` and `If-Range`.
    pub headers: Vec<(String, String)>,
    pub start: u64,
    /// The last byte, inclusive as in a `Range` header.
    pub end: u64,
}

fn note(item: &DownloadItem) -> Option<&serde_json::Value> {
    item.request.as_ref()?.get(KEY)
}

fn stored(item: &DownloadItem) -> Option<Handoff> {
    serde_json::from_value(note(item)?.clone()).ok()
}

/// Whether the system's downloader has the download.
pub(crate) fn is_handed_off(item: &DownloadItem) -> bool {
    note(item).is_some()
}

fn set_note(item: &mut DownloadItem, value: serde_json::Value) {
    if let Some(obj) = item.request.as_mut().and_then(|r| r.as_object_mut()) {
        obj.insert(KEY.into(), value);
    }
}

/// The download is Prism's again. True when it wasn't.
pub(crate) fn clear(item: &mut DownloadItem) -> bool {
    item.request
        .as_mut()
        .and_then(|r| r.as_object_mut())
        .is_some_and(|obj| obj.remove(KEY).is_some())
}

/// After a restart: a handoff that wasn't finished (the app died while the download stopped)
/// never reached the system. True when the item changed.
pub(crate) fn interrupted(item: &mut DownloadItem) -> bool {
    is_handed_off(item) && stored(item).is_none() && clear(item)
}

impl Core {
    /// Stops a running (or waiting) download for the system's downloader and says what is left
    /// of it. `None`, with the download going on as before, when only Prism can download it:
    /// anything but a plain HTTP(S) file (a video's streams have addresses that expire and need
    /// Prism to put them together), one that can't be resumed or whose size isn't known yet, with
    /// a proxy of its own or a login other than Basic. A download handed over already gives the
    /// same answer again. Several may be asked for at the same time: they stop together, so the
    /// last one is ready as soon as the first.
    pub async fn handoff(&self, id: &str) -> Result<Option<Handoff>> {
        static CALLS: AtomicU64 = AtomicU64::new(1);
        let call = serde_json::json!(CALLS.fetch_add(1, Ordering::Relaxed));
        let ours = |i: &DownloadItem| note(i) == Some(&call);
        {
            let _one = self.settled(id).await;
            let item = self.item(id).ok_or_else(|| anyhow!("unknown item"))?;
            if let Some(h) = stored(&item) {
                return Ok(Some(h));
            }
            let job = self.0.state.lock().jobs.get(id).cloned();
            // Asked before anything stops: most downloads that can't be handed over never notice.
            if !self.fits_the_system(&item, job.as_ref()) {
                return Ok(None);
            }
            // From here nothing starts it again, and its end leaves it waiting.
            self.0.state.lock().handed_off = true;
            self.with_item(id, |i| set_note(i, call.clone()));
            // The job it has by now: it can have come, or changed, since the look above. One that
            // comes later sees the note and stops by itself.
            let mut st = self.0.state.lock();
            if let Some(job) = st.jobs.get(id) {
                job.pause();
                st.holding.insert(id.to_string());
            }
        }
        // Without the lock: others stop at the same time, and the user may change his mind.
        let begun = Instant::now();
        let ended = loop {
            {
                let st = self.0.state.lock();
                // Its job may only be on its way: it is told to stop as soon as it is there.
                let gone = !st.jobs.contains_key(id)
                    && !st.starting.contains_key(id)
                    && !st.ending.contains_key(id);
                if gone || !st.items.get(id).is_some_and(ours) {
                    break true;
                }
            }
            if begun.elapsed() > HAND_OVER_WAIT {
                break false;
            }
            tokio::time::sleep(LOOK_AGAIN).await;
        };
        let _one = self.0.handoff.lock().await;
        let item = self.item(id).ok_or_else(|| anyhow!("unknown item"))?;
        if !ours(&item) {
            // Deleted, downloaded again or given back meanwhile: it isn't this call's any more.
            return Ok(None);
        }
        let given_up = |core: &Core| {
            if core.with_item(id, |i| ours(i) && clear(i)) == Some(true) {
                core.start_items(&[id.to_string()]);
            }
        };
        // Otherwise it finished in the meantime, and the antivirus takes its time.
        if !ended && item.status != Status::Processing {
            // The user may have paused it while it stopped.
            if self.0.state.lock().holding.contains(id) {
                given_up(self);
            } else {
                self.with_item(id, clear);
            }
            return Err(anyhow!("the download didn't stop in time"));
        }
        if item.status != Status::Queued || item.trashed {
            // It finished in the meantime, or the user paused or deleted it.
            self.with_item(id, clear);
            return Ok(None);
        }
        let ready = resume_of(&item)
            .filter(|s| s.verify_against_disk().is_ok())
            .and_then(|s| Some((self.direct_request(&item, &s)?, s)));
        let Some((direct, state)) = ready else {
            given_up(self);
            return Ok(None);
        };
        let ranges = state.ranges_to_ask(MAX_RANGES);
        if ranges.is_empty() {
            // Everything is here: Prism only has to put it in its place.
            given_up(self);
            return Ok(None);
        }
        let handoff = Handoff {
            id: id.to_string(),
            file_name: item.file_name.clone(),
            total_size: state.total_size.unwrap_or(0),
            downloaded: state.downloaded(),
            etag: state.etag.clone(),
            last_modified: state.last_modified.clone(),
            if_range: direct.if_range,
            metered: self.may_use_mobile_data(&item),
            ranges: (0..)
                .zip(ranges)
                .map(|(index, r)| HandoffRange {
                    index,
                    url: direct.url.to_string(),
                    headers: direct.headers.clone(),
                    start: r.start,
                    end: r.end - 1,
                })
                .collect(),
        };
        let value = serde_json::to_value(&handoff)?;
        self.with_item(id, |i| set_note(i, value));
        // Before the app starts anything with it.
        self.0.db.checkpoint();
        Ok(Some(handoff))
    }

    /// Whether [`Core::handoff`] would give the download to the system, as far as can be told
    /// before it stops. Not one that waits to save the battery: the system knows nothing of that.
    pub fn handoff_possible(&self, id: &str) -> bool {
        let (item, job) = {
            let st = self.0.state.lock();
            let Some(item) = st.items.get(id) else {
                return false;
            };
            if is_handed_off(item) || st.conditions.power_hold {
                return is_handed_off(item);
            }
            (item.clone(), st.jobs.get(id).cloned())
        };
        self.fits_the_system(&item, job.as_ref())
    }

    /// Whether the system's downloader could fetch the rest of it. `job`: its running one.
    fn fits_the_system(&self, item: &DownloadItem, job: Option<&Job>) -> bool {
        let waits = item.status.is_active() || item.status == Status::Queued;
        if item.kind != ItemKind::Http || item.trashed || !waits || item.request.is_none() {
            return false;
        }
        let now = match job {
            Some(j) if j.progress(item).status == Status::Processing => None,
            // Until its server answers, a job knows only what it was started with.
            Some(j) => j.resume_state().or_else(|| resume_of(item)),
            None => resume_of(item),
        };
        now.is_some_and(|s| {
            self.direct_request(item, &s).is_some()
                && self.has_room_twice(&item.save_dir, &s, job.is_some())
        })
    }

    /// The lock of everything about handing over, once no call of [`Core::handoff`] waits for
    /// this download to stop.
    async fn settled(&self, id: &str) -> tokio::sync::MutexGuard<'_, ()> {
        let begun = Instant::now();
        // Longer than any call takes: that one was dropped in the middle.
        let wait = || {
            begun.elapsed() < HAND_OVER_WAIT * 2
                && self
                    .item(id)
                    .is_some_and(|i| is_handed_off(&i) && stored(&i).is_none())
        };
        loop {
            // The lock isn't taken just to look: whoever can't wait for it would be refused.
            while wait() {
                tokio::time::sleep(LOOK_AGAIN).await;
            }
            let one = self.0.handoff.lock().await;
            if !wait() {
                return one;
            }
        }
    }

    /// What the system's downloader has, also from before the app was restarted.
    pub fn handoffs(&self) -> Vec<Handoff> {
        let st = self.0.state.lock();
        st.items.values().filter_map(stored).collect()
    }

    /// Takes the bytes the system's downloader left in `file`: `start` is the first of them in
    /// the whole download (a range's own start, or a later one when it was continued), and they
    /// may be only the beginning of the range. Returns how many bytes of the download are still
    /// missing. They are on the disk and counted when this returns, and `file` can go; an error
    /// (a wrong length, a file that changed on the server) leaves everything as it was. The same
    /// file given twice counts once.
    pub async fn handoff_apply(&self, id: &str, start: u64, file: &Path) -> Result<u64> {
        let _one = self.0.handoff.lock().await;
        let item = self.item(id).ok_or_else(|| anyhow!("unknown item"))?;
        let handoff = stored(&item).ok_or_else(|| anyhow!("the download wasn't handed over"))?;
        let range = handoff
            .ranges
            .iter()
            .find(|r| (r.start..=r.end).contains(&start))
            .ok_or_else(|| anyhow!("no range was handed over at {start}"))?;
        let range = range.start..range.end + 1;
        let mut state = resume_of(&item).ok_or_else(|| anyhow!("the download has no progress"))?;
        let file = file.to_path_buf();
        let state = tokio::task::spawn_blocking(move || {
            state.apply_file(range, start, &file).map(|()| state)
        })
        .await?
        .map_err(|e| anyhow!("{}", e.user_message()))?;
        let missing = state.total_size.unwrap_or(0) - state.downloaded();
        let resume = serde_json::to_value(&state)?;
        let taken = self.with_item(id, |i| {
            let ours = stored(i).is_some_and(|h| h == handoff);
            if ours {
                i.resume = Some(resume);
                i.downloaded = state.downloaded();
            }
            ours
        });
        if taken != Some(true) {
            return Err(anyhow!("the download is no longer handed over"));
        }
        // The app deletes the file next: what it brought must not be forgotten after that.
        self.0.db.checkpoint();
        Ok(missing)
    }

    /// The system is done, or the app took the rest back from it: Prism downloads what is still
    /// missing, or checks the file and puts it in its place when nothing is.
    pub async fn handoff_finish(&self, id: &str) -> Result<()> {
        self.take_back(id, Status::Queued).await?;
        self.start_items(&[id.to_string()]);
        Ok(())
    }

    /// The download is Prism's again, paused, with what was applied so far. The app cancels the
    /// system's tasks itself.
    pub async fn handoff_cancel(&self, id: &str) -> Result<()> {
        self.take_back(id, Status::Paused).await
    }

    async fn take_back(&self, id: &str, status: Status) -> Result<()> {
        let _one = self.settled(id).await;
        let was = self.with_item(id, |i| {
            let was = clear(i);
            if was && i.status == Status::Queued {
                i.status = status;
            }
            was
        });
        match was {
            Some(true) => Ok(()),
            Some(false) => Err(anyhow!("the download wasn't handed over")),
            None => Err(anyhow!("unknown item")),
        }
    }

    /// Whether what the system brings fits on the disk: each piece is a file of its own first,
    /// and its bytes go into the part file then. Not so when one is the whole download. A
    /// `running` download has the room for its part file.
    fn has_room_twice(&self, dir: &Path, state: &ResumeState, running: bool) -> bool {
        let missing = state.total_size.unwrap_or(0) - state.downloaded();
        let asked: u64 = state
            .ranges_to_ask(MAX_RANGES)
            .iter()
            .map(|r| r.end - r.start)
            .sum();
        let part = if running || state.downloaded() == 0 {
            0
        } else {
            missing
        };
        self.0
            .engine
            .take_space(dir, asked.saturating_add(part))
            .is_ok()
    }

    fn direct_request(
        &self,
        item: &DownloadItem,
        state: &ResumeState,
    ) -> Option<prism_engine::DirectRequest> {
        let req = jobs::build_request(item, &self.settings()).ok()?;
        self.0.engine.direct_request(&req, state)
    }

    fn may_use_mobile_data(&self, item: &DownloadItem) -> bool {
        let c = self.0.state.lock().conditions;
        let metered = holds::Conditions {
            network: Network {
                online: true,
                metered: true,
            },
            power_hold: false,
            ..c
        };
        let mut item = item.clone();
        clear(&mut item);
        metered.hold(&item).is_none()
    }
}

pub(super) fn resume_of(item: &DownloadItem) -> Option<ResumeState> {
    serde_json::from_value(item.resume.clone()?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manager::ItemPatch;
    use prism_testserver::{ServerConfig, TestServer};

    const MIB: u64 = 1 << 20;

    /// A core with a download of 64 MiB that has a bit of it.
    async fn running(dir: &Path) -> (TestServer, Core, String) {
        let server = TestServer::start(ServerConfig::default()).await.unwrap();
        let core = Core::start(CoreOptions {
            data_dir: dir.join("data"),
            ipc: false,
            clipboard: false,
        })
        .await
        .unwrap();
        core.update_settings(&serde_json::json!({
            "downloads": {"defaultDir": dir.join("dl"), "useCategoryFolders": false},
            "antivirus": {"enabled": false},
        }))
        .unwrap();
        let url = server.url(&format!("/file/a.bin?size={}&seed=1&throttle=1M", 64 * MIB));
        let new = NewItem {
            url,
            ..Default::default()
        };
        let id = core.add_items(vec![new], StartMode::Now).unwrap()[0]
            .id
            .clone();
        let begun = Instant::now();
        while core.item(&id).unwrap().downloaded < MIB {
            assert!(begun.elapsed() < Duration::from_secs(60));
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        (server, core, id)
    }

    /// A core with `n` downloads of 12 MiB that have a bit of them.
    async fn several(dir: &Path, n: u32) -> (TestServer, Core, Vec<String>) {
        let (server, core, first) = running(dir).await;
        core.delete_items(&[first], true, true).await.unwrap();
        let news = (0..n).map(|k| NewItem {
            url: server.url(&format!(
                "/file/{k}.bin?size={}&seed={k}&throttle=512K",
                12 * MIB
            )),
            ..Default::default()
        });
        let items = core.add_items(news.collect(), StartMode::Now).unwrap();
        let ids: Vec<_> = items.into_iter().map(|i| i.id).collect();
        for id in &ids {
            until("a bit of it", || {
                core.item(id).unwrap().downloaded > MIB / 2
            })
            .await;
        }
        (server, core, ids)
    }

    /// The app leaves the screen in the moment a download goes on again: it is marked as running,
    /// and its job isn't there yet. It was left to Prism then, which the system stops.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn one_that_is_just_starting_is_handed_over_too() {
        let tmp = tempfile::tempdir().unwrap();
        let (_server, core, id) = running(tmp.path()).await;
        core.set_power_hold(true);
        until("it waits", || {
            let i = core.item(&id).unwrap();
            i.status == Status::Queued && !core.0.state.lock().jobs.contains_key(&id)
        })
        .await;
        // As in the middle of `start_one`.
        core.0.state.lock().starting.insert(id.clone(), false);
        core.with_item(&id, |i| i.status = Status::Connecting);
        let given = {
            let (core, id) = (core.clone(), id.clone());
            tokio::spawn(async move { core.handoff(&id).await })
        };
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!given.is_finished());
        // Its job was told to stop at once, and has.
        core.with_item(&id, |i| i.status = Status::Queued);
        core.0.state.lock().starting.remove(&id);
        assert_eq!(given.await.unwrap().unwrap().expect("a plain file").id, id);
        core.shutdown().await;
    }

    /// The same moment, a little later: its job comes while the call looks at the download. The
    /// call missed it, waited three seconds for the end of a job nobody had told to stop, and
    /// left the download to Prism.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_job_that_comes_during_the_call_is_told_to_stop() {
        let tmp = tempfile::tempdir().unwrap();
        let (_server, core, id) = running(tmp.path()).await;
        for round in 0..60 {
            core.set_power_hold(true);
            until("it waits", || {
                let i = core.item(&id).unwrap();
                i.status == Status::Queued && !core.0.state.lock().jobs.contains_key(&id)
            })
            .await;
            let starts = {
                let (core, id) = (core.clone(), id.clone());
                tokio::task::spawn_blocking(move || {
                    core.set_power_hold(false);
                    core.start_items(&[id]);
                })
            };
            let begun = Instant::now();
            while !core.0.state.lock().starting.contains_key(&id)
                && !core.0.state.lock().jobs.contains_key(&id)
            {
                assert!(
                    begun.elapsed() < Duration::from_secs(30),
                    "it doesn't start"
                );
                std::hint::spin_loop();
            }
            std::thread::sleep(Duration::from_micros(100 * (round % 8)));
            let given = core.handoff(&id).await;
            assert!(given.is_ok_and(|g| g.is_some()), "round {round}");
            starts.await.unwrap();
            core.handoff_finish(&id).await.unwrap();
        }
        core.shutdown().await;
    }

    async fn until(what: &str, mut done: impl FnMut() -> bool) {
        let begun = Instant::now();
        while !done() {
            assert!(begun.elapsed() < Duration::from_secs(60), "{what}");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// No job ends until [`let_end`]: the ends are taken one after another, and this one waits
    /// for whoever starts the download.
    fn keep_from_ending(core: &Core, id: &str) {
        core.0.state.lock().starting.insert(id.to_string(), false);
    }

    fn let_end(core: &Core, id: &str) {
        core.0.state.lock().starting.remove(id);
    }

    /// The download doesn't stop until its own job, the answer, is put back: the end of the one
    /// it seems to have is told for `other`. As if it went on writing for long after it was asked
    /// to stop.
    fn slow(core: &Core, id: &str, other: &str) -> Job {
        let mut st = core.0.state.lock();
        let other = st.jobs[other].clone();
        st.jobs.insert(id.to_string(), other).unwrap()
    }

    fn stop_at_last(core: &Core, id: &str, own: Job) {
        core.0.state.lock().jobs.insert(id.to_string(), own.clone());
        own.pause();
    }

    fn stopping(core: &Core, id: &str) -> bool {
        core.0.state.lock().jobs.get(id).is_some_and(Job::stopping)
    }

    fn part_files(dir: &Path) -> usize {
        std::fs::read_dir(dir.join("dl")).map_or(0, |d| d.count())
    }

    /// While a piece the system brought is being written, neither "Download again" nor deleting
    /// may take the part file from under it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_piece_being_written_is_not_disturbed() {
        let tmp = tempfile::tempdir().unwrap();
        let (_server, core, id) = running(tmp.path()).await;
        core.handoff(&id).await.unwrap().expect("a plain file");
        let writing = core.0.handoff.lock().await;
        assert!(core.redownload(&id).is_err());
        assert!(core.item(&id).is_some_and(|i| is_handed_off(&i)));
        let deleting = {
            let (core, id) = (core.clone(), id.clone());
            tokio::spawn(async move { core.delete_items(&[id], true, true).await })
        };
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(!deleting.is_finished());
        assert_eq!(part_files(tmp.path()), 1);
        drop(writing);
        deleting.await.unwrap().unwrap();
        assert!(core.item(&id).is_none());
        assert_eq!(part_files(tmp.path()), 0);
        core.shutdown().await;
    }

    /// The system's pieces are files of their own first: with no room for them the download
    /// stays with Prism, and goes on.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn pieces_that_would_not_fit_are_not_asked_for() {
        let tmp = tempfile::tempdir().unwrap();
        let (_server, core, id) = running(tmp.path()).await;
        let leave = |reserve| {
            let mut config = (*core.0.engine.config()).clone();
            config.disk_reserve = Some(reserve);
            core.0.engine.update_config(config);
        };
        let free = core.free_space(&tmp.path().join("dl")).unwrap();
        leave(free - 32 * MIB);
        assert_eq!(core.handoff(&id).await.unwrap(), None);
        assert!(
            core.item(&id).unwrap().status.is_active(),
            "it never noticed"
        );
        leave(0);
        assert!(core.handoff(&id).await.unwrap().is_some());
        core.shutdown().await;
    }

    /// "Download again" while the old job is still at its last save: the new file must not get
    /// the old one's progress.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn an_old_jobs_progress_is_not_kept_for_the_new_one() {
        let tmp = tempfile::tempdir().unwrap();
        let (_server, core, id) = running(tmp.path()).await;
        let old = core.0.state.lock().jobs[&id].clone();
        let resume = serde_json::json!("the old job's");
        core.keep_resume(&id, &old, resume.clone());
        assert_eq!(core.item(&id).unwrap().resume, Some(resume.clone()));
        core.redownload(&id).unwrap();
        core.keep_resume(&id, &old, resume.clone());
        assert_ne!(core.item(&id).unwrap().resume, Some(resume));
        core.shutdown().await;
    }

    /// The app has a few seconds: all of them stop at once, one that takes too long stays with
    /// Prism and doesn't hold the others up. Nothing is lost, nothing is fetched twice at once.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn all_stop_together_and_a_slow_one_stays() {
        let tmp = tempfile::tempdir().unwrap();
        let (_server, core, mut ids) = several(tmp.path(), 4).await;
        let other = ids.pop().unwrap();
        // On a busy computer the slow one was finished before it was told to stop.
        let limit = |speed_limit| {
            let patch = ItemPatch {
                speed_limit: Some(speed_limit),
                ..Default::default()
            };
            core.update_item(&ids[1], patch).unwrap();
        };
        limit(64 * 1024);
        let own = slow(&core, &ids[1], &other);
        for id in [&ids[0], &ids[2]] {
            keep_from_ending(&core, id);
        }
        let begun = Instant::now();
        let giving = {
            let (core, ids) = (core.clone(), ids.clone());
            tokio::spawn(async move {
                futures_util::future::join_all(ids.iter().map(|id| core.handoff(id))).await
            })
        };
        until("all stop", || ids.iter().all(|id| stopping(&core, id))).await;
        assert!(!giving.is_finished());
        let_end(&core, &ids[0]);
        let_end(&core, &ids[2]);
        let given = giving.await.unwrap();
        assert!(begun.elapsed() < HAND_OVER_WAIT * 2);
        assert!(given[1].is_err(), "{:?}", given[1]);
        let has: Vec<_> = given
            .iter()
            .filter_map(|h| Some(h.as_ref().ok()?.as_ref()?.id.as_str()))
            .collect();
        let state = |id: &String| {
            let i = core.item(id).unwrap();
            (i.id, i.status, i.downloaded, i.size, i.error)
        };
        let now: Vec<_> = ids.iter().map(state).collect();
        assert_eq!(has, [&ids[0], &ids[2]], "{now:?}");
        assert_eq!(core.handoffs().len(), 2);
        assert!(!is_handed_off(&core.item(&ids[1]).unwrap()));

        // The slow one goes on by itself once it has stopped, once.
        limit(0);
        stop_at_last(&core, &ids[1], own);
        until("it is whole", || {
            core.item(&ids[1]).unwrap().status == Status::Completed
        })
        .await;
        let i = core.item(&ids[1]).unwrap();
        let bytes = std::fs::read(i.save_dir.join(&i.file_name)).unwrap();
        assert_eq!(bytes.len() as u64, 12 * MIB);
        use sha2::Digest as _;
        assert_eq!(
            hex::encode(sha2::Sha256::digest(&bytes)),
            prism_testserver::expected_sha256(1, 12 * MIB)
        );
        for id in [&ids[0], &ids[2]] {
            let i = core.item(id).unwrap();
            assert_eq!(i.status, Status::Queued, "it is the system's");
        }
        core.shutdown().await;
    }

    /// The user can do anything while a download stops for the system.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn the_user_has_the_last_word_while_it_stops() {
        let tmp = tempfile::tempdir().unwrap();
        let (_server, core, ids) = several(tmp.path(), 5).await;
        ids.iter().for_each(|id| keep_from_ending(&core, id));
        let give = |id: &String| {
            let (core, id) = (core.clone(), id.clone());
            tokio::spawn(async move { core.handoff(&id).await })
        };
        let first: Vec<_> = ids.iter().map(give).collect();
        until("all stop", || ids.iter().all(|id| stopping(&core, id))).await;

        // Asked twice at once, given back, paused, deleted, downloaded again.
        let twice = give(&ids[0]);
        let back = {
            let (core, id) = (core.clone(), ids[1].clone());
            tokio::spawn(async move { core.handoff_cancel(&id).await })
        };
        core.pause_items(std::slice::from_ref(&ids[2]));
        let deleting = {
            let (core, id) = (core.clone(), ids[3].clone());
            tokio::spawn(async move { core.delete_items(&[id], true, true).await })
        };
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(!twice.is_finished() && !back.is_finished());
        let_end(&core, &ids[4]);
        until("downloaded again", || core.redownload(&ids[4]).is_ok()).await;
        ids[..4].iter().for_each(|id| let_end(&core, id));

        let mut answers = Vec::new();
        for f in first {
            answers.push(f.await.unwrap());
        }
        let one = answers[0].as_ref().unwrap().clone().expect("a plain file");
        assert_eq!(twice.await.unwrap().unwrap(), Some(one.clone()));
        back.await.unwrap().unwrap();
        deleting.await.unwrap().unwrap();
        for a in &answers[2..] {
            assert!(!matches!(a, Ok(Some(_))), "{a:?}");
        }
        assert_eq!(core.handoffs(), [one]);
        until("it is whole", || {
            core.item(&ids[4]).unwrap().status == Status::Completed
        })
        .await;
        for n in [1, 2] {
            let i = core.item(&ids[n]).unwrap();
            assert_eq!(i.status, Status::Paused, "{n}");
            assert!(!is_handed_off(&i));
        }
        assert!(core.item(&ids[3]).is_none());
        core.shutdown().await;
    }

    /// Paused by the user while it wouldn't stop in time, it stays paused.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_slow_one_paused_meanwhile_stays_paused() {
        let tmp = tempfile::tempdir().unwrap();
        let (_server, core, ids) = several(tmp.path(), 2).await;
        let id = &ids[0];
        // On a quick computer it was finished before it was told to stop.
        let patch = ItemPatch {
            speed_limit: Some(64 * 1024),
            ..Default::default()
        };
        core.update_item(id, patch).unwrap();
        let own = slow(&core, id, &ids[1]);
        let giving = {
            let (core, id) = (core.clone(), id.clone());
            tokio::spawn(async move { core.handoff(&id).await })
        };
        until("it stops", || stopping(&core, id)).await;
        core.pause_items(std::slice::from_ref(id));
        assert!(giving.await.unwrap().is_err());
        stop_at_last(&core, id, own);
        until("it stopped", || !stopping(&core, id)).await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        let i = core.item(id).unwrap();
        assert_eq!(i.status, Status::Paused);
        assert!(!is_handed_off(&i));
        core.shutdown().await;
    }
}
