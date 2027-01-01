//! Finished torrents that go on uploading to others ("seeding", Settings › Torrents). Off by
//! default: a finished torrent leaves the session.
//!
//! The download is completed for the list and stays so; this is a second life next to it. One
//! loop looks after all of them about once a second while there are any: it counts what was
//! uploaded, stops them at the ratio or the time set, or when their files are gone, and pauses
//! them while the connection or the battery doesn't allow it ([`Conditions::seed_hold`]).
//!
//! What was uploaded and whether to go on after a restart is kept next to the download's
//! request, as in `extract.rs`.
//!
//! [`Conditions::seed_hold`]: super::holds::Conditions::seed_hold

use super::*;
use prism_torrent::{TorrentEngine, TorrentState};

/// Key of the request that holds the [`Note`].
const KEY: &str = "seed";
const LOOK_EVERY: Duration = Duration::from_secs(1);
/// How often what was uploaded is written down.
const SAVE_EVERY: Duration = Duration::from_secs(30);
/// How often the files are looked at: deleted ones end the uploading.
const FILES_EVERY: Duration = Duration::from_secs(10);
/// How long a torrent known only by its link looks for someone who has its details.
const DETAILS_WAIT: Duration = Duration::from_secs(180);
/// The most finished torrents upload together while something downloads (bytes/s).
pub(super) const NEXT_TO_DOWNLOADS: u64 = 256 << 10;

/// A finished torrent that uploads (see [`Core::seeding`]).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Seeding {
    /// The download's id.
    pub id: String,
    pub name: String,
    pub info_hash: String,
    /// Bytes given to others so far, also before a restart and while it downloaded.
    pub uploaded: u64,
    /// Bytes per second.
    pub speed: u64,
    /// `uploaded` against the size of what was downloaded.
    pub ratio: f64,
    /// Peers connected now.
    pub peers: u32,
    /// When it began (ms since epoch).
    pub since: i64,
    /// How long it has been uploading, without the time it had to wait.
    pub seconds: u64,
    pub size: u64,
    /// It waits: for a connection, for one it may use, or for the charger.
    pub held: Option<HoldReason>,
}

/// What is kept with the download.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Note {
    /// It goes on, also after a restart.
    on: bool,
    /// The user started it: it goes on although the setting is off.
    manual: bool,
    since: i64,
    uploaded: u64,
    millis: u64,
    /// What it had when it (last) began: the limits count from there.
    from_uploaded: u64,
    from_millis: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// The session may not have it (yet).
    Closed,
    /// A task puts it into the session.
    Opening,
    Open,
}

/// What became of putting a torrent back into the session.
enum Opened {
    Yes,
    /// It has to wait again, before the session had it.
    Later,
    /// It was stopped meanwhile.
    Stopped,
}

pub(crate) struct Seed {
    hash: String,
    name: String,
    size: u64,
    note: Note,
    phase: Phase,
    held: Option<HoldReason>,
    speed: u64,
    peers: u32,
    /// The session's own counter at the last look; it starts at 0 with every resume.
    counter: u64,
    pub(super) looked: Option<Instant>,
    files_checked: Instant,
    saved: Instant,
}

impl Seed {
    fn info(&self, id: &str) -> Seeding {
        Seeding {
            id: id.to_string(),
            name: self.name.clone(),
            info_hash: self.hash.clone(),
            uploaded: self.note.uploaded,
            speed: self.speed,
            ratio: self.note.uploaded as f64 / self.size.max(1) as f64,
            peers: self.peers,
            since: self.note.since,
            seconds: self.note.millis / 1000,
            size: self.size,
            held: self.held,
        }
    }

    fn at_rest(&mut self) {
        (self.speed, self.peers, self.counter) = (0, 0, 0);
        self.looked = None;
    }

    /// Whether it has given, or been there, as long as set.
    fn done(&self, s: &crate::settings::Torrents) -> bool {
        let uploaded = self.note.uploaded.saturating_sub(self.note.from_uploaded);
        let millis = self.note.millis.saturating_sub(self.note.from_millis);
        (s.seed_ratio > 0.0 && uploaded as f64 >= s.seed_ratio * self.size as f64)
            || (s.seed_minutes > 0 && millis >= u64::from(s.seed_minutes) * 60_000)
    }
}

fn note_of(item: &DownloadItem) -> Option<Note> {
    let v = item.request.as_ref()?.get(KEY)?;
    serde_json::from_value(v.clone()).ok()
}

/// Whether the torrent's files, the picked ones, are all there in full size.
pub(super) fn files_present(item: &DownloadItem) -> bool {
    let Some(meta) = jobs::torrent_layout(item) else {
        return false;
    };
    let picked = item.request.as_ref().and_then(jobs::only_files);
    let flat = jobs::torrent_flat(item);
    let mut wanted = meta
        .files
        .iter()
        .filter(|f| picked.as_ref().is_none_or(|p| p.contains(&f.index)));
    wanted.all(|f| {
        prism_torrent::file_path(&item.save_dir, &meta, f, flat)
            .and_then(|p| std::fs::metadata(p).ok())
            .is_some_and(|m| m.is_file() && m.len() == f.size)
    })
}

impl Core {
    /// The finished torrents that go on uploading, the waiting ones too.
    /// [`CoreEvent::Seeding`] has the same list about once a second.
    pub fn seeding(&self) -> Vec<Seeding> {
        let seeds = self.0.seeds.lock();
        let mut list: Vec<Seeding> = seeds.iter().map(|(id, s)| s.info(id)).collect();
        list.sort_by(|a, b| a.since.cmp(&b.since).then_with(|| a.id.cmp(&b.id)));
        list
    }

    /// Uploads a finished torrent to others from now on, also with "seed" off in the settings.
    /// The ratio and time set there count from now. Its data is checked first; an error says why
    /// it can't be uploaded. While the connection doesn't allow it, it waits.
    pub async fn start_seeding(&self, id: &str) -> Result<()> {
        let item = self.item(id).ok_or_else(|| anyhow!("unknown item"))?;
        if item.kind != ItemKind::Torrent || item.status != Status::Completed || item.trashed {
            return Err(anyhow!("Only a finished torrent can be uploaded"));
        }
        let mut note = note_of(&item).unwrap_or_default();
        (note.on, note.manual) = (true, true);
        (note.from_uploaded, note.from_millis) = (note.uploaded, note.millis);
        {
            let mut seeds = self.0.seeds.lock();
            if let Some(seed) = seeds.get_mut(id) {
                seed.note.manual = true;
                seed.note.from_uploaded = seed.note.uploaded;
                seed.note.from_millis = seed.note.millis;
                return Ok(());
            }
        }
        let hash = jobs::torrent_hash(&item)
            .or_else(|| jobs::torrent_source(&item).ok()?.info_hash())
            .ok_or_else(|| anyhow!("missing torrent source"))?;
        if self.torrent_in_use(&hash, id) {
            return Err(anyhow!("Another download has this torrent"));
        }
        let files = item.clone();
        if !tokio::task::spawn_blocking(move || files_present(&files)).await? {
            return Err(anyhow!("The torrent's files are no longer complete"));
        }
        let held = self.0.state.lock().conditions.seed_hold(&item);
        self.insert_seed(&item, hash, note, held);
        if held.is_none() {
            self.set_phase(id, Phase::Opening);
            return self.open_in_background(id).await?;
        }
        self.0.wake.seeds.notify_one();
        Ok(())
    }

    /// The torrent stops uploading and leaves the session; its files stay.
    pub async fn stop_seeding(&self, id: &str) {
        self.end_seed(id).await;
    }

    /// Whether a finishing torrent stays in the session.
    pub(crate) fn seeds_finished(&self) -> bool {
        self.0.state.lock().settings.torrents.seed
    }

    /// A torrent just finished and is still in the session (see [`Core::seeds_finished`]).
    pub(crate) async fn after_torrent(&self, item: &DownloadItem) {
        let Some((engine, hash)) = self.0.torrent.get().zip(jobs::torrent_hash(item)) else {
            return;
        };
        if !engine.is_managed(&hash) {
            return;
        }
        let others = self.seeded_hashes().contains(&hash.to_ascii_lowercase());
        if item.status != Status::Completed || !self.seeds_finished() || others {
            if !others && !self.torrent_in_use(&hash, &item.id) {
                self.leave_session(&engine, &hash, &item.id).await;
            }
            return;
        }
        let mut note = note_of(item).unwrap_or_default();
        note.on = true;
        note.manual = false;
        note.since = now_ms();
        (note.from_uploaded, note.from_millis) = (note.uploaded, note.millis);
        self.insert_seed(item, hash, note, None);
        self.set_phase(&item.id, Phase::Open);
        self.0.wake.seeds.notify_one();
    }

    /// At the app's start: the torrents that were uploading go on.
    pub(crate) fn restore_seeds(&self) {
        let seed = self.seeds_finished();
        let items: Vec<(DownloadItem, Note)> = {
            let st = self.0.state.lock();
            st.items
                .values()
                .filter(|i| i.kind == ItemKind::Torrent)
                .filter_map(|i| Some((i.clone(), note_of(i).filter(|n| n.on)?)))
                .collect()
        };
        for (item, note) in items {
            let hash = jobs::torrent_hash(&item);
            let goes_on = item.status == Status::Completed
                && !item.trashed
                && (seed || note.manual)
                && files_present(&item);
            match hash {
                Some(hash) if goes_on => self.insert_seed(&item, hash, note, None),
                _ => self.save_seed_note(&item.id, Note { on: false, ..note }),
            }
        }
    }

    fn insert_seed(
        &self,
        item: &DownloadItem,
        hash: String,
        mut note: Note,
        held: Option<HoldReason>,
    ) {
        if note.since == 0 {
            note.since = now_ms();
        }
        self.save_seed_note(&item.id, note.clone());
        let seed = Seed {
            hash,
            name: item.file_name.clone(),
            size: item.size.unwrap_or(0),
            note,
            phase: Phase::Closed,
            held,
            speed: 0,
            peers: 0,
            counter: 0,
            looked: None,
            files_checked: Instant::now(),
            saved: Instant::now(),
        };
        self.0.seeds.lock().insert(item.id.clone(), seed);
    }

    fn set_phase(&self, id: &str, phase: Phase) {
        if let Some(seed) = self.0.seeds.lock().get_mut(id) {
            seed.phase = phase;
        }
    }

    /// Written without an event: nothing of it shows on the list.
    fn save_seed_note(&self, id: &str, note: Note) {
        let _order = self.0.saving.lock();
        let item = {
            let mut st = self.0.state.lock();
            let Some(item) = st.items.get_mut(id) else {
                return;
            };
            if let Some(obj) = item.request.as_mut().and_then(|r| r.as_object_mut()) {
                obj.insert(KEY.into(), serde_json::json!(note));
            }
            item.clone()
        };
        if let Err(e) = self.0.db.upsert_download(&item) {
            self.save_later(id, &e);
        }
    }

    /// Ends the uploading of a finished torrent, if it does. Its files stay.
    pub(crate) async fn end_seed(&self, id: &str) {
        let _one = self.0.seed_ending.lock().await;
        let Some(seed) = self.0.seeds.lock().remove(id) else {
            return;
        };
        self.save_seed_note(
            id,
            Note {
                on: false,
                ..seed.note
            },
        );
        if let Some(engine) = self.0.torrent.get()
            && !self.torrent_in_use(&seed.hash, id)
        {
            self.leave_session(&engine, &seed.hash, id).await;
        }
        self.0.wake.seeds.notify_one();
        self.0.wake.session.notify_one();
    }

    /// A download is about to use this torrent in the session: an upload of it ends first, as
    /// it may be of other files in another folder.
    pub(crate) async fn end_seeds_of(&self, hash: &str) {
        // One that ends right now has left the list, but not the session.
        drop(self.0.seed_ending.lock().await);
        let ids: Vec<String> = {
            let seeds = self.0.seeds.lock();
            let same = seeds
                .iter()
                .filter(|(_, s)| s.hash.eq_ignore_ascii_case(hash));
            same.map(|(id, _)| id.clone()).collect()
        };
        for id in ids {
            self.end_seed(&id).await;
        }
    }

    /// Takes a finished torrent out of the session. Its files stay, except the ones the session
    /// made without being asked for them: empty, or with a bit of a neighbour's data (#427).
    /// False when the session wouldn't let it go.
    pub(crate) async fn leave_session(&self, engine: &TorrentEngine, hash: &str, id: &str) -> bool {
        let meta = engine.meta(hash);
        if engine.is_managed(hash) && engine.remove(hash, false).await.is_err() {
            let _ = engine.pause(hash).await;
            return false;
        }
        let Some(item) = self.item(id) else {
            return true;
        };
        if let Some(meta) = meta.or_else(|| jobs::torrent_layout(&item))
            && !self.torrent_in_use(hash, id)
        {
            let picked = item.request.as_ref().and_then(jobs::only_files);
            let mut made = jobs::placeholder_files(&item);
            made.retain(|f| picked.as_ref().is_some_and(|p| !p.contains(f)));
            if !made.is_empty() {
                let flat = jobs::torrent_flat(&item);
                let keep = |_: &Path| false;
                let left = remove::remove_torrent_files(&item.save_dir, &meta, &made, flat, &keep);
                self.remove_again(left);
            }
        }
        true
    }

    /// The torrents that upload or wait to (lowercase hashes).
    pub(crate) fn seeded_hashes(&self) -> Vec<String> {
        let seeds = self.0.seeds.lock();
        seeds
            .values()
            .map(|s| s.hash.to_ascii_lowercase())
            .collect()
    }

    /// Whether another finished download uploads this torrent.
    pub(crate) fn seeded_by_another(&self, hash: &str, but: &str) -> bool {
        let seeds = self.0.seeds.lock();
        seeds
            .iter()
            .any(|(id, s)| id != but && s.hash.eq_ignore_ascii_case(hash))
    }

    pub(crate) fn is_seeding(&self, id: &str) -> bool {
        self.0.seeds.lock().contains_key(id)
    }

    /// Whether finished torrents upload now (waiting ones don't).
    pub(crate) fn uploads_now(&self) -> bool {
        self.0.seeds.lock().values().any(|s| s.held.is_none())
    }

    /// The torrents to reconnect on another network.
    pub(crate) fn uploading_torrents(&self) -> Vec<String> {
        let seeds = self.0.seeds.lock();
        let open = seeds
            .values()
            .filter(|s| s.phase == Phase::Open && s.held.is_none());
        open.map(|s| s.hash.clone()).collect()
    }

    /// Before the app closes: what was uploaded is written down, and nothing goes on.
    pub(crate) fn close_seeds(&self) {
        let seeds = std::mem::take(&mut *self.0.seeds.lock());
        for (id, seed) in seeds {
            self.save_seed_note(&id, seed.note);
        }
    }

    pub(super) fn start_seed_loop(&self) {
        let weak = Arc::downgrade(&self.0);
        let wake = self.0.wake.clone();
        tokio::spawn(async move {
            let mut last = Vec::new();
            let mut any = false;
            loop {
                let Some(inner) = weak.upgrade() else { return };
                let core = Core(inner);
                let ids: Vec<String> = core.0.seeds.lock().keys().cloned().collect();
                for id in &ids {
                    core.look_after_seed(id).await;
                }
                // Also once after the last one ended: it may have had a limit of its own.
                if any || !ids.is_empty() {
                    core.apply_torrent_limits();
                }
                any = !ids.is_empty();
                let list = core.seeding();
                let uploads = list.iter().any(|s| s.held.is_none());
                if uploads || list != last {
                    core.emit(CoreEvent::Seeding(list.clone()));
                }
                last = list;
                drop(core);
                // Nothing uploads: the end of a hold, or a new one, wakes this.
                tokio::select! {
                    _ = tokio::time::sleep(LOOK_EVERY), if uploads => {}
                    _ = wake.seeds.notified() => {}
                }
            }
        });
    }

    pub(super) async fn look_after_seed(&self, id: &str) {
        let item = self
            .item(id)
            .filter(|i| i.kind == ItemKind::Torrent && i.status == Status::Completed && !i.trashed);
        let settings = self.settings().torrents;
        let (hash, phase, manual, check_files) = {
            let seeds = self.0.seeds.lock();
            let Some(s) = seeds.get(id) else { return };
            let check = s.files_checked.elapsed() >= FILES_EVERY;
            (s.hash.clone(), s.phase, s.note.manual, check)
        };
        let Some(item) = item.filter(|_| settings.seed || manual) else {
            self.end_seed(id).await;
            return;
        };
        let held = self.0.state.lock().conditions.seed_hold(&item);
        let update = |f: &mut dyn FnMut(&mut Seed)| {
            if let Some(s) = self.0.seeds.lock().get_mut(id) {
                f(s);
            }
        };
        if held.is_some() {
            update(&mut |s| {
                s.held = held;
                s.at_rest();
            });
            // A check of its data goes on (the torrent is paused after it): one that is stopped
            // never ends, and the session would wait for it.
            if let Some(engine) = self.0.torrent.get()
                && let Some(p) = engine.progress(&hash)
                && matches!(p.state, TorrentState::Seeding | TorrentState::Downloading)
            {
                let _ = engine.pause(&hash).await;
            }
            self.0.wake.session.notify_one();
            return;
        }
        update(&mut |s| s.held = None);
        if phase == Phase::Opening {
            return;
        }
        if check_files {
            update(&mut |s| s.files_checked = Instant::now());
            let files = item.clone();
            let there = tokio::task::spawn_blocking(move || files_present(&files)).await;
            if !there.unwrap_or(true) {
                tracing::info!(id, "the torrent's files are gone: no longer uploading");
                self.end_seed(id).await;
                return;
            }
        }
        let engine = match self.torrent_engine().await {
            Ok(engine) => engine,
            Err(e) => {
                tracing::warn!(id, "not uploading: {e:#}");
                // The next start of the app tries again.
                self.0.seeds.lock().remove(id);
                return;
            }
        };
        let Some(p) = engine.progress(&hash) else {
            // The session doesn't have it (any more): its data is checked again.
            update(&mut |s| {
                s.phase = Phase::Opening;
                s.at_rest();
            });
            self.open_in_background(id);
            return;
        };
        match p.state {
            // Its data is being checked.
            TorrentState::Initializing => update(&mut Seed::at_rest),
            TorrentState::Paused if p.finished => {
                update(&mut Seed::at_rest);
                if let Err(e) = engine.resume(&hash).await {
                    tracing::debug!(id, "upload: {e:#}");
                }
            }
            TorrentState::Seeding => {
                let mut save = None;
                let mut done = false;
                update(&mut |s| {
                    let new = p.uploaded.checked_sub(s.counter).unwrap_or(p.uploaded);
                    s.counter = p.uploaded;
                    s.note.uploaded += new;
                    if let Some(at) = s.looked.replace(Instant::now()) {
                        // Longer than that, the device was asleep.
                        s.note.millis += at.elapsed().min(LOOK_EVERY * 5).as_millis() as u64;
                    }
                    (s.speed, s.peers, s.phase) = (p.upload_speed, p.peers, Phase::Open);
                    done = s.done(&settings);
                    if s.saved.elapsed() >= SAVE_EVERY {
                        s.saved = Instant::now();
                        save = Some(s.note.clone());
                    }
                });
                if done {
                    tracing::info!(id, "the torrent has uploaded enough");
                    self.end_seed(id).await;
                } else if let Some(note) = save {
                    self.save_seed_note(id, note);
                }
            }
            // Its files changed: uploading must not turn into downloading them again.
            TorrentState::Paused | TorrentState::Downloading | TorrentState::Error => {
                tracing::warn!(id, "no longer uploading: {:?} {:?}", p.state, p.error);
                self.end_seed(id).await;
            }
        }
    }

    /// [`Self::open_seed`] in a task of its own, which ends in any case: whoever asked for it may
    /// have gone.
    fn open_in_background(&self, id: &str) -> tokio::task::JoinHandle<Result<()>> {
        let (core, id) = (self.clone(), id.to_string());
        tokio::spawn(async move {
            let opened = core.open_seed(&id).await;
            match &opened {
                Ok(Opened::Yes) => core.set_phase(&id, Phase::Open),
                Ok(Opened::Later) => core.set_phase(&id, Phase::Closed),
                Ok(Opened::Stopped) => {}
                Err(e) => {
                    tracing::warn!(id, "not uploading: {e:#}");
                    core.end_seed(&id).await;
                }
            }
            core.0.wake.seeds.notify_one();
            core.0.wake.session.notify_one();
            match opened? {
                Opened::Stopped => Err(anyhow!("stopped")),
                Opened::Yes | Opened::Later => Ok(()),
            }
        })
    }

    /// Puts a finished torrent back into the session and checks its data.
    async fn open_seed(&self, id: &str) -> Result<Opened> {
        let item = self.item(id).ok_or_else(|| anyhow!("unknown item"))?;
        let engine = self.torrent_engine().await?;
        let source = jobs::torrent_source(&item)?;
        // At once for a `.torrent`; those who have a link's torrent may never be found.
        let meta = match self.while_wanted(id, engine.layout(&source)).await? {
            Ok(meta) => meta,
            Err(ended) => return Ok(ended),
        };
        let only = item.request.as_ref().and_then(jobs::only_files);
        let flat = jobs::torrent_flat(&item);
        jobs::note_torrent_files(self, &item, &source, &meta, only.as_deref(), flat);
        // Paused: with something missing it would start to download.
        let add = engine.add_to(&source, &item.save_dir, only, true, flat);
        let hash = match self.while_wanted(id, add).await? {
            Ok(hash) => hash,
            Err(Opened::Stopped) => meta.info_hash.clone(),
            Err(ended) => return Ok(ended),
        };
        loop {
            if !self.is_seeding(id) {
                // Stopped meanwhile, when the session may not have had it yet.
                if !self.torrent_in_use(&hash, id) {
                    self.leave_session(&engine, &hash, id).await;
                }
                return Ok(Opened::Stopped);
            }
            match engine.progress(&hash) {
                Some(p) if p.state == TorrentState::Initializing => {}
                Some(p) if p.finished => return Ok(Opened::Yes),
                Some(p) if p.state == TorrentState::Error => {
                    return Err(anyhow!(p.error.unwrap_or_else(|| "torrent error".into())));
                }
                _ => return Err(anyhow!("The torrent's files are no longer complete")),
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Does one `step` of [`Self::open_seed`], but not for longer than the torrent is to upload,
    /// and not forever.
    async fn while_wanted<T>(
        &self,
        id: &str,
        step: impl Future<Output = Result<T>>,
    ) -> Result<Result<T, Opened>> {
        tokio::pin!(step);
        let begun = Instant::now();
        loop {
            tokio::select! {
                done = &mut step => return done.map(Ok),
                _ = tokio::time::sleep(Duration::from_millis(200)) => {}
            }
            match self.0.seeds.lock().get(id) {
                None => return Ok(Err(Opened::Stopped)),
                Some(s) if s.held.is_some() => return Ok(Err(Opened::Later)),
                Some(_) => {}
            }
            if begun.elapsed() > DETAILS_WAIT {
                return Err(anyhow!(
                    "Nobody who has this torrent was found. Try again later."
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Torrents;

    #[test]
    fn the_ratio_and_the_time_count_from_the_last_start() {
        let mut seed = Seed {
            hash: String::new(),
            name: String::new(),
            size: 1000,
            note: Note::default(),
            phase: Phase::Open,
            held: None,
            speed: 0,
            peers: 0,
            counter: 0,
            looked: None,
            files_checked: Instant::now(),
            saved: Instant::now(),
        };
        let limits = |seed_ratio, seed_minutes| Torrents {
            seed_ratio,
            seed_minutes,
            ..Default::default()
        };
        (seed.note.uploaded, seed.note.millis) = (1500, 10 * 60_000);
        assert!(!seed.done(&limits(0.0, 0)), "no limit");
        assert!(seed.done(&limits(1.5, 0)) && !seed.done(&limits(1.6, 0)));
        assert!(seed.done(&limits(0.0, 10)) && !seed.done(&limits(0.0, 11)));
        assert!(seed.done(&limits(9.0, 10)), "whichever comes first");
        // Started again by hand after the limit.
        (seed.note.from_uploaded, seed.note.from_millis) = (1500, 10 * 60_000);
        assert!(!seed.done(&limits(1.5, 10)));
        (seed.note.uploaded, seed.note.millis) = (3000, 20 * 60_000);
        assert!(seed.done(&limits(1.5, 0)) && seed.done(&limits(0.0, 10)));
        assert_eq!(seed.info("x").ratio, 3.0, "all it ever gave");
    }
}
