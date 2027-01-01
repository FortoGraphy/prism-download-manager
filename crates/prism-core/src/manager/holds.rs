//! Downloads that may not run now, although nobody paused them: the phone is offline, only
//! mobile data is there, the battery is low, or the system's own downloader has them.
//!
//! The app tells the core about the connection and the battery; the desktop never does, and then
//! nothing here holds anything back. A held download is [`Status::Queued`]: a running one stops at
//! once with its progress saved and no retry used, and goes on by itself when it may. What the
//! user does wins: pausing it makes it paused, starting it leaves it waiting.
//!
//! What is chosen for one download is kept next to its request, as in `extract.rs`: `wifiOnly`,
//! `meteredOnce` for the permission to use mobile data this time, `meteredChosen` when that is the
//! user's own answer, `meteredAbroad` when it was given abroad, and `meteredNo` for the answer that
//! it is to wait for Wi-Fi. A yes and a no both last until the download is finished.

use super::*;

/// Key of the request that holds "only on Wi-Fi".
const WIFI_KEY: &str = "wifiOnly";
/// Key of the request that holds the permission to use mobile data for this download.
const ONCE_KEY: &str = "meteredOnce";
/// Key of the request that says that the user chose it for this very download, not the app by its
/// settings.
const CHOSEN_KEY: &str = "meteredChosen";
/// Key of the request that holds the "no" to it: nobody is asked again, however often it runs on
/// Wi-Fi in between.
const NO_KEY: &str = "meteredNo";
/// Key of the request that says that the permission was given abroad: one from home doesn't count
/// there.
const ABROAD_KEY: &str = "meteredAbroad";
/// The database setting with the last known [`Conditions`].
const SETTING: &str = "conditions";
/// A download that failed this shortly before or after the app reports a lost connection or
/// another network failed because of it: a video page asks once, and may hear of it before the
/// app does.
const JUST_NOW: Duration = Duration::from_secs(10);
/// The same for a video: yt-dlp waits for an answer on the lost connection longer, and tries again.
const JUST_NOW_VIDEO: Duration = Duration::from_secs(60);

/// The connection as the app sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Network {
    pub online: bool,
    /// Mobile data, or a Wi-Fi that costs money.
    pub metered: bool,
}

impl Default for Network {
    fn default() -> Self {
        Self {
            online: true,
            metered: false,
        }
    }
}

/// What may use a metered connection (mobile data), see [`Core::set_metered_rules`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MeteredRules {
    /// Any download but the ones kept to Wi-Fi.
    pub downloads: bool,
    /// The ones named in [`Core::allow_metered`]. `false`: nothing at all, whatever was permitted
    /// before. The phone is abroad, or the user doesn't want downloads on mobile data any more.
    pub permitted: bool,
    /// Torrents, as far as the above lets them. `false`: only the ones the user chose
    /// ([`Core::choose_metered`]).
    pub torrents: bool,
    /// The phone is abroad: only a permission given there counts.
    pub abroad: bool,
}

/// Why a download waits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HoldReason {
    /// There is no connection.
    Offline,
    /// Only mobile data is there, and this download may not use it.
    Wifi,
    /// [`Core::set_power_hold`]: the battery is low, or the user wants to download only on a
    /// charger.
    Power,
    /// The system's own downloader has it ([`Core::handoff`]).
    System,
}

/// A waiting download (see [`Core::holds`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hold {
    pub reason: HoldReason,
    /// It waits only for the permission to use mobile data ([`Core::allow_metered`]): not one
    /// the user keeps to Wi-Fi.
    pub needs_permission: bool,
    /// The whole size, when known.
    pub size: Option<u64>,
    /// What of it is downloaded.
    pub downloaded: u64,
}

/// What the app said about the device, and which of it lets downloads run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Conditions {
    pub network: Network,
    pub metered_allowed: bool,
    pub metered_permitted: bool,
    pub metered_torrents: bool,
    pub abroad: bool,
    pub power_hold: bool,
    pub seeding_allowed: bool,
    /// The app reports these: this is a phone.
    #[serde(skip)]
    pub reported: bool,
    /// But it said nothing about the connection yet in this run.
    #[serde(skip)]
    pub unknown: bool,
}

impl Default for Conditions {
    fn default() -> Self {
        Self {
            network: Network::default(),
            metered_allowed: true,
            metered_permitted: true,
            metered_torrents: true,
            abroad: false,
            power_hold: false,
            seeding_allowed: true,
            reported: false,
            unknown: false,
        }
    }
}

impl Conditions {
    /// The ones from the last run, when an app reported any.
    pub fn load(db: &Db) -> Self {
        let saved = db.get_setting(SETTING).ok().flatten();
        match saved.and_then(|s| serde_json::from_str::<Self>(&s).ok()) {
            Some(c) => Self {
                reported: true,
                ..c
            },
            None => Self::default(),
        }
    }

    /// Until the app reports the connection of this run, it may be a costly one, and even one
    /// abroad, where what the last run allowed doesn't count: everything waits.
    pub fn until_reported(mut self) -> Self {
        if self.reported {
            self.network.metered = true;
            self.unknown = true;
        }
        self
    }

    /// Why `item` may not download now.
    pub fn hold(&self, item: &DownloadItem) -> Option<HoldReason> {
        if handoff::is_handed_off(item) {
            return Some(HoldReason::System);
        }
        self.common().or_else(|| {
            let waits = self.network.metered
                && (self.closed_to(item)
                    || (!self.let_through(item)
                        && (!self.metered_allowed || wifi_only(item) || metered_declined(item))));
            waits.then_some(HoldReason::Wifi)
        })
    }

    /// Whether `item` may not use mobile data even with a permission of its own. The user's own
    /// choice for a torrent counts more than what is said about all torrents.
    fn closed_to(&self, item: &DownloadItem) -> bool {
        !self.metered_permitted || (self.closed_to_kind(item) && !metered_chosen(item))
    }

    /// Whether `item` has a permission of its own that counts where the phone is.
    fn let_through(&self, item: &DownloadItem) -> bool {
        flag(item, ONCE_KEY) && (!self.abroad || flag(item, ABROAD_KEY))
    }

    fn closed_to_kind(&self, item: &DownloadItem) -> bool {
        item.kind == ItemKind::Torrent && !self.metered_torrents
    }

    /// Why a finished torrent may not upload now. The permission for a download to use mobile
    /// data isn't one to upload over it.
    pub fn seed_hold(&self, item: &DownloadItem) -> Option<HoldReason> {
        let metered = self.network.metered
            && (!self.metered_allowed
                || !self.metered_permitted
                || self.closed_to_kind(item)
                || wifi_only(item));
        self.common()
            .or_else(|| metered.then_some(HoldReason::Wifi))
            .or_else(|| {
                (!self.seeding_allowed).then_some(if self.network.metered {
                    HoldReason::Wifi
                } else {
                    HoldReason::Power
                })
            })
    }

    fn common(&self) -> Option<HoldReason> {
        if !self.network.online {
            Some(HoldReason::Offline)
        } else if self.power_hold {
            Some(HoldReason::Power)
        } else if self.unknown {
            Some(HoldReason::Wifi)
        } else {
            None
        }
    }
}

pub(super) fn flag(item: &DownloadItem, key: &str) -> bool {
    item.request
        .as_ref()
        .and_then(|r| r.get(key))
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

pub(super) fn set_flag(request: &mut Option<serde_json::Value>, key: &str, on: bool) {
    if !on {
        if let Some(obj) = request.as_mut().and_then(|r| r.as_object_mut()) {
            obj.remove(key);
        }
        return;
    }
    let req = request.get_or_insert_with(|| serde_json::json!({}));
    if let Some(obj) = req.as_object_mut() {
        obj.insert(key.into(), serde_json::json!(true));
    }
}

/// Whether the download is kept to Wi-Fi, whatever the app allows on mobile data.
pub fn wifi_only(item: &DownloadItem) -> bool {
    flag(item, WIFI_KEY)
}

/// Keeps "only on Wi-Fi" with a download's request. `Some(false)` and `None` leave it to the
/// app's setting ([`Core::set_metered_allowed`]).
pub(crate) fn set_wifi_only(request: &mut Option<serde_json::Value>, on: Option<bool>) {
    let Some(on) = on else { return };
    let was = request.as_ref().and_then(|r| r.get(WIFI_KEY)).is_some();
    set_flag(request, WIFI_KEY, on);
    if on {
        forget_permission(request);
    } else if was {
        // Taking the switch back takes back an earlier "Wait for Wi-Fi" too.
        set_flag(request, NO_KEY, false);
    }
}

/// Keeps with a new download that the user chose mobile data for it before it was added
/// ([`Core::choose_metered`] says it of one in the list).
pub(super) fn set_metered_chosen(request: &mut Option<serde_json::Value>, abroad: bool) {
    set_flag(request, ONCE_KEY, true);
    set_flag(request, CHOSEN_KEY, true);
    if abroad {
        set_flag(request, ABROAD_KEY, true);
    }
}

fn forget_permission(request: &mut Option<serde_json::Value>) {
    for key in [ONCE_KEY, CHOSEN_KEY, ABROAD_KEY] {
        set_flag(request, key, false);
    }
}

/// Whether the app let the download use mobile data by its settings, not the user himself.
pub fn metered_let_through(item: &DownloadItem) -> bool {
    flag(item, ONCE_KEY) && !metered_chosen(item)
}

/// What the app allowed by itself was for what was left then, not for all of the file again.
pub(super) fn forget_let_through(item: &mut DownloadItem) {
    if metered_let_through(item) {
        forget_permission(&mut item.request);
    }
}

/// Whether the user let this very download use mobile data ([`Core::choose_metered`]).
pub fn metered_chosen(item: &DownloadItem) -> bool {
    flag(item, CHOSEN_KEY)
}

/// Whether the user said that the download is to wait for Wi-Fi ([`Core::decline_metered`]).
pub fn metered_declined(item: &DownloadItem) -> bool {
    flag(item, NO_KEY)
}

fn forget_refusal(item: &mut DownloadItem) {
    set_flag(&mut item.request, NO_KEY, false);
}

/// The answer about mobile data was for one download, not for the next time.
pub(crate) fn forget_answer(item: &mut DownloadItem) {
    forget_permission(&mut item.request);
    forget_refusal(item);
}

fn note_key(name: &str) -> String {
    format!("app.{name}")
}

/// Whether a download waits, and why.
fn hold_of(st: &State, i: &DownloadItem) -> Option<Hold> {
    if i.status != Status::Queued || i.trashed {
        return None;
    }
    let reason = st.conditions.hold(i)?;
    Some(Hold {
        reason,
        needs_permission: reason == HoldReason::Wifi
            && !st.conditions.unknown
            && !wifi_only(i)
            && !st.conditions.closed_to(i)
            && !st.conditions.closed_to_kind(i),
        size: i.size,
        downloaded: i.downloaded,
    })
}

/// A job of `id` has just failed: whether its connection most likely went with the old network,
/// and it should go on over the new one. Once: a second failure soon after is one.
pub(super) fn failed_by_a_move(st: &mut State, id: &str) -> bool {
    if !st.conditions.reported {
        return false;
    }
    let video = st.items.get(id).is_some_and(|i| i.kind == ItemKind::Video);
    let long = if video { JUST_NOW_VIDEO } else { JUST_NOW };
    let just_now = |at: Instant| at.elapsed() < long;
    let before = st.failed_at.insert(id.to_string(), Instant::now());
    st.moved_at.is_some_and(just_now) && !before.is_some_and(just_now)
}

/// The waiting downloads of a state.
fn holds_of(st: &State) -> HashMap<String, Hold> {
    st.items
        .values()
        .filter_map(|i| Some((i.id.clone(), hold_of(st, i)?)))
        .collect()
}

impl Core {
    /// The app's news about the connection. Downloads that may not run over it stop at once and
    /// wait ([`Core::holds`]), the ones that may again go on.
    pub fn set_network(&self, network: Network) {
        self.set_conditions(|c| {
            c.network = network;
            c.unknown = false;
        });
    }

    /// An app that is going to report the connection says so when it starts, before any download
    /// can: they wait for the first news of it. Later runs know by what was saved.
    pub fn expect_the_connection(&self) {
        let mut st = self.0.state.lock();
        if !st.conditions.reported {
            st.conditions.reported = true;
            st.conditions = st.conditions.until_reported();
        }
    }

    /// Whether downloads may use a metered connection (mobile data). One kept to Wi-Fi may not
    /// even then, one named in [`Core::allow_metered`] always may.
    pub fn set_metered_allowed(&self, allowed: bool) {
        self.set_conditions(|c| c.metered_allowed = allowed);
    }

    /// [`Self::set_metered_allowed`] with all there is to say about it at once.
    pub fn set_metered_rules(&self, rules: MeteredRules) {
        self.set_conditions(|c| {
            c.metered_allowed = rules.downloads;
            c.metered_permitted = rules.permitted;
            c.metered_torrents = rules.torrents;
            c.abroad = rules.abroad;
        });
    }

    /// Everything waits: the battery is low, or the charger is out and the user downloads only
    /// with it.
    pub fn set_power_hold(&self, hold: bool) {
        self.set_conditions(|c| c.power_hold = hold);
    }

    /// Whether finished torrents may upload now (downloads aren't affected).
    pub fn set_seeding_allowed(&self, allowed: bool) {
        self.set_conditions(|c| c.seeding_allowed = allowed);
    }

    /// These downloads may use mobile data, until they are finished, as long as
    /// [`MeteredRules::permitted`] lets them.
    pub fn allow_metered(&self, ids: &[String]) {
        self.let_use_metered(ids, false);
    }

    /// [`Self::allow_metered`] as the user's own answer for these downloads: a torrent among them
    /// doesn't wait for Wi-Fi either when all the others do ([`MeteredRules::torrents`]). It lasts
    /// until they are finished, also through a pause and a restart.
    pub fn choose_metered(&self, ids: &[String]) {
        self.let_use_metered(ids, true);
    }

    fn let_use_metered(&self, ids: &[String], chosen: bool) {
        let _rt = self.enter();
        let abroad = self.is_abroad();
        for id in ids {
            self.with_item(id, |i| {
                forget_refusal(i);
                set_flag(&mut i.request, ONCE_KEY, true);
                if abroad {
                    if !flag(i, ABROAD_KEY) {
                        // The user's answer from home was none for here.
                        set_flag(&mut i.request, CHOSEN_KEY, false);
                    }
                    set_flag(&mut i.request, ABROAD_KEY, true);
                }
                if chosen {
                    set_flag(&mut i.request, CHOSEN_KEY, true);
                }
            });
        }
        self.apply_conditions();
    }

    /// Takes back what [`Self::allow_metered`] let through, because more would be downloaded than
    /// it was meant for. The user's own answer stays.
    pub fn withdraw_metered(&self, ids: &[String]) {
        let _rt = self.enter();
        for id in ids {
            if self.item(id).is_some_and(|i| metered_let_through(&i)) {
                self.with_item(id, forget_let_through);
            }
        }
        self.apply_conditions();
    }

    pub(super) fn is_abroad(&self) -> bool {
        self.0.state.lock().conditions.abroad
    }

    /// Whether the user's own answer for this download counts where the phone is.
    pub(super) fn metered_chosen_here(&self, item: &DownloadItem) -> bool {
        metered_chosen(item) && self.0.state.lock().conditions.let_through(item)
    }

    /// The running downloads that are being stopped because they may not run now. Each is among
    /// [`Self::holds`] as soon as it has stopped.
    pub fn being_held(&self) -> Vec<DownloadItem> {
        let st = self.0.state.lock();
        let stopping = st.holding.iter().filter(|id| st.jobs.contains_key(*id));
        stopping
            .filter_map(|id| st.items.get(id))
            .filter(|i| !i.trashed && st.conditions.hold(i).is_some())
            .cloned()
            .collect()
    }

    /// A line the app keeps in the list's database.
    pub fn app_note(&self, name: &str) -> Option<String> {
        self.0.db.get_setting(&note_key(name)).ok().flatten()
    }

    pub fn set_app_note(&self, name: &str, text: &str) -> Result<()> {
        Ok(self.0.db.set_setting(&note_key(name), text)?)
    }

    /// The user doesn't want these on mobile data: they wait for Wi-Fi, whatever else is allowed
    /// ([`metered_declined`]). It lasts until they are finished, also when they run on Wi-Fi in
    /// between and through a restart, or until the user starts one himself
    /// ([`Self::undecline_metered`]). A yes from before is over.
    pub fn decline_metered(&self, ids: &[String]) {
        let _rt = self.enter();
        for id in ids {
            self.with_item(id, |i| {
                forget_answer(i);
                set_flag(&mut i.request, NO_KEY, true);
            });
        }
        self.apply_conditions();
    }

    /// The user starts these himself: what he said before about their waiting for Wi-Fi is over.
    pub fn undecline_metered(&self, ids: &[String]) {
        for id in ids {
            if self.item(id).is_some_and(|i| metered_declined(&i)) {
                self.with_item(id, forget_refusal);
            }
        }
    }

    /// The device moved to another network and has a new address: running downloads open their
    /// connections again at once instead of waiting for the old ones to time out. It costs a
    /// reconnect and isn't a failure. Not for videos yt-dlp downloads by itself. What is kept of
    /// video pages is forgotten.
    pub fn network_changed(&self) {
        let _rt = self.enter();
        // The addresses of many videos work only from the network that asked for them.
        self.forget_video_page(None);
        if self.on_a_phone() {
            // What came over the old network is safe before the new one is tried.
            let core = self.clone();
            tokio::spawn(async move { core.checkpoint().await });
        }
        self.0.engine.network_changed();
        let mut torrents: Vec<String> = {
            let mut st = self.0.state.lock();
            st.moved_at = Some(Instant::now());
            // Whoever said nothing may answer here.
            st.in_vain.clear();
            st.jobs.values().filter_map(|j| j.torrent_hash()).collect()
        };
        torrents.extend(self.uploading_torrents());
        if let Some(engine) = self.0.torrent.get()
            && !torrents.is_empty()
        {
            tokio::spawn(async move {
                for hash in torrents {
                    let running = engine.progress(&hash).is_some_and(|p| {
                        use prism_torrent::TorrentState::*;
                        matches!(p.state, Downloading | Seeding)
                    });
                    if running && let Err(e) = engine.restart(&hash).await {
                        tracing::debug!("torrent on the new network: {e:#}");
                    }
                }
            });
        }
        if self.requeue_just_failed() {
            self.apply_conditions();
        }
    }

    /// The downloads that wait, and why (see [`HoldReason`]). [`CoreEvent::HoldsChanged`] says
    /// when to look again.
    pub fn holds(&self) -> HashMap<String, Hold> {
        holds_of(&self.0.state.lock())
    }

    fn set_conditions(&self, change: impl FnOnce(&mut Conditions)) {
        let _rt = self.enter();
        let (new, moved) = {
            let mut st = self.0.state.lock();
            let old = st.conditions;
            let mut c = old;
            change(&mut c);
            c.reported = true;
            if c == old && c == st.conditions_saved {
                return;
            }
            st.conditions = c;
            st.conditions_saved = c;
            let moved = old.network != c.network;
            if moved {
                st.moved_at = Some(Instant::now());
                st.in_vain.clear();
            }
            (c, moved)
        };
        let saved = serde_json::to_string(&new)
            .map_err(anyhow::Error::from)
            .and_then(|json| Ok(self.0.db.set_setting(SETTING, &json)?));
        if let Err(e) = saved {
            tracing::warn!("connection not saved: {e:#}");
        }
        // A phone keeps some of its disk free.
        self.apply_engine_config();
        if moved {
            self.forget_video_page(None);
            self.requeue_just_failed();
        }
        self.apply_conditions();
    }

    /// The downloads that failed in the moment the connection went away, or became another one,
    /// wait for it instead, or go on. True when there are any.
    fn requeue_just_failed(&self) -> bool {
        let failed: Vec<String> = {
            let mut st = self.0.state.lock();
            st.failed_at.retain(|_, at| at.elapsed() < JUST_NOW);
            let ids = st.failed_at.keys();
            ids.filter(|id| {
                st.items
                    .get(*id)
                    .is_some_and(|i| i.status == Status::Failed && !i.trashed)
            })
            .cloned()
            .collect()
        };
        for id in &failed {
            self.with_item(id, |i| {
                i.status = Status::Queued;
                i.error = None;
            });
        }
        !failed.is_empty()
    }

    /// Stops what may not run now and starts what may again.
    pub(crate) fn apply_conditions(&self) {
        let _rt = self.enter();
        {
            let mut st = self.0.state.lock();
            let stop: Vec<String> = st
                .jobs
                .iter()
                .filter(|(id, job)| {
                    st.items.get(*id).is_some_and(|i| {
                        // Putting a video together or checking a file needs no connection.
                        st.conditions.hold(i).is_some()
                            && job.progress(i).status != Status::Processing
                    })
                })
                .map(|(id, _)| id.clone())
                .collect();
            for id in stop {
                st.jobs[&id].pause();
                st.holding.insert(id);
            }
        }
        self.report_holds();
        self.0.wake.seeds.notify_one();
        self.0.wake.queues.notify_one();
        self.admit();
    }

    /// Tells the app when other downloads wait than last time.
    pub(crate) fn report_holds(&self) {
        let changed = {
            let mut st = self.0.state.lock();
            if !st.conditions.reported && !st.handed_off {
                return;
            }
            let now = holds_of(&st);
            let changed = now != st.reported_holds;
            st.reported_holds = now;
            changed
        };
        if changed {
            self.emit(CoreEvent::HoldsChanged);
        }
    }

    /// [`Self::report_holds`] after a change of one download only.
    pub(crate) fn report_hold_of(&self, id: &str) {
        let changed = {
            let mut st = self.0.state.lock();
            if !st.conditions.reported && !st.handed_off {
                return;
            }
            let now = st.items.get(id).and_then(|i| hold_of(&st, i));
            let before = match now {
                Some(hold) => st.reported_holds.insert(id.to_string(), hold),
                None => st.reported_holds.remove(id),
            };
            now != before
        };
        if changed {
            self.emit(CoreEvent::HoldsChanged);
        }
    }

    /// Whether a new job for `id` has to wait; the download is put among the waiting ones then.
    pub(crate) fn hold_new(&self, id: &str) -> bool {
        let wait = {
            let mut st = self.0.state.lock();
            let Some(i) = st.items.get(id) else {
                return false;
            };
            if i.trashed || i.status == Status::Completed || st.conditions.hold(i).is_none() {
                return false;
            }
            // Its job still stops (the hold's doing, or paused just before): the job's end says
            // what the download becomes.
            let stopping = st
                .jobs
                .get(id)
                .is_some_and(|j| j.progress(i).status != Status::Processing);
            let running = st.jobs.contains_key(id) || st.starting.contains_key(id);
            if stopping {
                st.holding.insert(id.to_string());
            }
            !running
        };
        if wait {
            self.with_item(id, |i| {
                i.status = Status::Queued;
                i.error = None;
            });
        }
        true
    }

    /// For a running download that is about to use the connection again: whether it may not now.
    /// Its job ends then, and leaves it waiting.
    pub(crate) fn has_to_wait(&self, id: &str) -> bool {
        let mut st = self.0.state.lock();
        let held = st
            .items
            .get(id)
            .is_some_and(|i| st.conditions.hold(i).is_some());
        if held {
            st.holding.insert(id.to_string());
        }
        held
    }

    /// Whether every torrent has to wait, but those with a permission of their own.
    pub(crate) fn no_torrent_may_run(&self) -> bool {
        let c = self.0.state.lock().conditions;
        let metered = c.metered_allowed && c.metered_permitted && c.metered_torrents;
        c.common().is_some() || (c.network.metered && !metered)
    }

    /// Whether the app reports the connection: this is a phone, where every wake-up costs.
    pub(crate) fn on_a_phone(&self) -> bool {
        self.0.state.lock().conditions.reported
    }
}
