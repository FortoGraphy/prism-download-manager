//! Mobile data and battery: turns what the system says about the connection and the battery,
//! together with the user's settings, into the core's holds, and asks about big files.

use crate::settings::{Mobile, MobileData, SaverMode};
use crate::types::Hold;
use crate::{Event, Prism};
use prism_core::manager::{self, Core, HoldReason};
use prism_core::model::{DownloadItem, ItemKind};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

/// The connection as the system reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct Connection {
    pub online: bool,
    /// Mobile data, or a Wi-Fi the system calls metered (a phone's hotspot).
    pub metered: bool,
    pub roaming: bool,
    /// Which network it is, any number the system gives it: another Wi-Fi has another one.
    /// 0 = unknown.
    #[uniffi(default = 0)]
    pub link: u64,
}

/// The battery as the system reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct Power {
    pub percent: u32,
    pub charging: bool,
    pub saver: bool,
}

/// What a panel says about mobile data before the tap on "Download", see
/// [`Prism::mobile_data_for`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MobileDataNeed {
    /// Nothing: Wi-Fi, a small file, or the user said yes to mobile data already.
    Nothing,
    /// The line "Over mobile data", and "Download over mobile data" on the button. That tap is the
    /// yes: the answer goes with `over_mobile = true`.
    OverMobile,
    /// It would wait for Wi-Fi: "Torrents only on Wi-Fi", "Only on Wi-Fi", or the phone is abroad.
    /// Whether the user can choose mobile data all the same: [`Prism::mobile_data_possible`].
    WaitsForWifi,
}

/// The open question about mobile data: all downloads that wait for a yes, and how much of them
/// is still to be downloaded, when that is known of every one.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct MobileDataQuestion {
    pub ids: Vec<String>,
    pub size: Option<u64>,
}

/// Only a placeholder until the system says something ([`State::connection_known`]).
impl Default for Connection {
    fn default() -> Self {
        Self {
            online: true,
            metered: false,
            roaming: false,
            link: 0,
        }
    }
}

impl Default for Power {
    fn default() -> Self {
        Self {
            percent: 100,
            charging: true,
            saver: false,
        }
    }
}

/// What Settings keep to Wi-Fi, whatever a download's own switch says.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct KeptToWifi {
    all: bool,
    torrents: bool,
}

impl KeptToWifi {
    pub fn of(m: &Mobile) -> Self {
        Self {
            all: m.network.policy == MobileData::WifiOnly,
            torrents: m.network.torrents_wifi_only,
        }
    }

    pub fn keeps(&self, i: &DownloadItem) -> bool {
        let torrent = self.torrents && i.kind == ItemKind::Torrent && !manager::metered_chosen(i);
        !i.status.is_finished() && (self.all || torrent)
    }
}

#[derive(Default)]
pub(crate) struct State {
    pub connection: Connection,
    /// The system reported it in this run. Before that the core isn't told anything and keeps
    /// its own caution: what waited for Wi-Fi goes on waiting.
    pub connection_known: bool,
    /// The last network the phone was in, also while it is in none.
    link: u64,
    /// The last connection was one abroad, also while there is none.
    abroad: bool,
    /// How often the connection has changed: what was asked over an older one may be lost.
    moves: u64,
    pub power: Power,
    pub power_known: bool,
    /// When the user said yes to mobile data, at home and abroad. It holds for whatever is started
    /// next, until the phone is on a network that costs nothing.
    yes: Yes,
    /// What of it is saved: the system ends apps in the background as it likes.
    saved_yes: Yes,
    /// What the app was told to ask about.
    pub question: Option<MobileDataQuestion>,
    /// Somebody tapped "Resume" on a download it is about: the app hears it once more.
    again: bool,
    /// Plain files of unknown size: their servers are being asked for it, or were. Once as long as
    /// they wait.
    sizing: HashSet<String>,
    sized: HashSet<String>,
    /// The ones of `sizing` whose turn hasn't come, and whether somebody goes through them.
    to_size: VecDeque<String>,
    asks_servers: bool,
    /// Downloads are still being stopped, or their sizes learnt: what has been let through because
    /// it is small, and what follows, count together.
    wave: bool,
    let_through: u64,
    pub holds: HashMap<String, Hold>,
    /// The low-battery pause ends only a few percent above the limit, so it doesn't flicker.
    pub low: bool,
    /// What the app was told last, see [`crate::types::Item::wifi_by_settings`].
    pub kept: KeptToWifi,
}

/// At home and abroad: when it was said, in seconds since 1970.
type Yes = [Option<u64>; 2];

/// The note in the core that holds it.
const YES: &str = "mobileDataYes";
/// How long a yes counts after a new start of the app: nobody knows where the phone was meanwhile.
const YES_LASTS: u64 = 12 * 3600;

fn now_secs() -> u64 {
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    now.unwrap_or_default().as_secs()
}

impl State {
    pub fn new(m: &Mobile, core: &Core) -> Self {
        let saved = core.app_note(YES);
        let saved: Yes = saved
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let now = now_secs();
        let counts = |at: &u64| *at <= now && now - at <= YES_LASTS;
        Self {
            kept: KeptToWifi::of(m),
            yes: saved.map(|at| at.filter(counts)),
            saved_yes: saved,
            ..Default::default()
        }
    }

    /// Writes the yes down when it has changed.
    pub fn keep_yes(&mut self, core: &Core) {
        if self.yes == self.saved_yes {
            return;
        }
        match core.set_app_note(YES, &serde_json::json!(self.yes).to_string()) {
            Ok(()) => self.saved_yes = self.yes,
            Err(e) => tracing::warn!("the yes to mobile data isn't saved: {e:#}"),
        }
    }

    /// Takes the system's news: whether anything changed, and whether the phone moved to another
    /// network, where the open connections are dead.
    pub fn connect(&mut self, mut new: Connection) -> (bool, bool) {
        // A plan without a limit at home may be called unmetered; abroad it still costs money.
        new.metered |= new.roaming;
        let old = std::mem::replace(&mut self.connection, new);
        let first = !std::mem::replace(&mut self.connection_known, true);
        let changed = first || old != new;
        let moved = !first
            && new.online
            && if new.link == 0 {
                changed
            } else {
                self.link != 0 && self.link != new.link
            };
        if new.link != 0 {
            self.link = new.link;
        }
        self.moves += u64::from(changed);
        if new.online {
            self.abroad = new.roaming;
        }
        if new.online && !new.metered {
            self.yes = Default::default();
        }
        (changed, moved)
    }

    /// The yes for whatever comes until the next Wi-Fi. On Wi-Fi it would be about nothing.
    fn say_yes(&mut self) {
        let c = self.connection;
        if !self.connection_known || !c.online || c.metered {
            self.yes[usize::from(self.abroad)] = Some(now_secs());
        }
    }

    fn said_yes(&self) -> bool {
        self.yes[usize::from(self.abroad)].is_some()
    }

    fn asks_about(&self, id: &str) -> bool {
        self.question
            .as_ref()
            .is_some_and(|q| q.ids.iter().any(|i| i == id))
    }

    /// Whether the news is a change.
    pub fn charge(&mut self, new: Power) -> bool {
        let first = !std::mem::replace(&mut self.power_known, true);
        let old = std::mem::replace(&mut self.power, new);
        first || old != new
    }

    /// Servers had their time to say how big these files are. `asked`: [`State::moves`] when each
    /// question began.
    fn sizes_asked(&mut self, files: impl Iterator<Item = (String, u64)>) {
        for (id, asked) in files {
            self.sizing.remove(&id);
            // Over a connection that is gone, the question may be too: it is put once more.
            if asked == self.moves && self.connection.online {
                self.sized.insert(id);
            }
        }
    }

    /// Small files go without a word, but not a lot of them together. `small`: when each was added,
    /// what is left of it, and whether it is being asked about. `coming`: more is about to wait for
    /// Wi-Fi in this moment. Allows them, or asks about them.
    fn weigh(
        &mut self,
        small: Vec<(i64, String, Option<u64>, bool)>,
        coming: &[DownloadItem],
        limit: u64,
        allow: &mut Vec<String>,
        need: &mut Vec<(i64, String, Option<u64>)>,
    ) {
        let sum = |open: bool| -> u64 {
            let these = small.iter().filter(|s| s.3 == open);
            these.fold(0, |sum, s| sum.saturating_add(s.2.unwrap_or_default()))
        };
        let (open, new) = (sum(true), sum(false));
        let going_on = !self.sizing.is_empty() || !coming.is_empty();
        let wave = self.wave || going_on;
        let before = if wave { self.let_through } else { 0 };
        // What is about to come may be known only roughly, and too much rather than too little.
        let more = coming
            .iter()
            .try_fold(0u64, |sum, i| Some(sum.saturating_add(left(i)?)));
        let open_goes = self.let_through.saturating_add(open) <= limit;
        let all = before.saturating_add(new);
        let new_goes = more.is_some_and(|more| all.saturating_add(more) <= limit);
        for (added, id, size, open) in small {
            let goes = if open { open_goes } else { new_goes };
            if goes {
                if wave {
                    self.let_through = self.let_through.saturating_add(size.unwrap_or_default());
                }
                allow.push(id);
            } else if open || (coming.is_empty() && !self.sizing.contains(&id)) {
                need.push((added, id, size));
            }
        }
        self.wave = going_on;
    }

    /// The downloads that need a yes to mobile data now, with what is left of them. Returns the
    /// question when the app has to hear it: it is about others than the last time (without any it
    /// is over), or their size got known. It is always about all of them, so answering it settles
    /// everything.
    fn ask(&mut self, need: Vec<(String, Option<u64>)>) -> Option<MobileDataQuestion> {
        let question = (!need.is_empty()).then(|| MobileDataQuestion {
            size: need
                .iter()
                .try_fold(0u64, |sum, (_, size)| Some(sum.saturating_add((*size)?))),
            ids: need.into_iter().map(|(id, _)| id).collect(),
        });
        let again = std::mem::take(&mut self.again) && question.is_some();
        if question == self.question && !again {
            return None;
        }
        self.question = question.clone();
        Some(question.unwrap_or(MobileDataQuestion {
            ids: Vec::new(),
            size: None,
        }))
    }
}

/// The server of an address.
fn server_of(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    rest[..end].to_ascii_lowercase()
}

/// How long a server has to say how big a file is, before the user is asked without it.
const SIZE_LIMIT: Duration = Duration::from_secs(6);
/// How many are asked at once.
const SIZES_AT_ONCE: usize = 4;
/// How often what they said so far is looked at.
const SIZES_EVERY: Duration = Duration::from_millis(500);
/// A server that said nothing this often in a row isn't asked about its other files.
const SILENCES: u32 = 8;

/// What is still to be downloaded, as far as anybody knows. A video whose size only its page
/// guessed counts with that.
fn left(i: &DownloadItem) -> Option<u64> {
    let guess = || i.request.as_ref()?.get("choice")?.get("estSize")?.as_u64();
    let size = i.size.or_else(guess).filter(|s| *s > 0)?;
    // One that starts over brings all of it again.
    let here = if i.resumable == Some(false) {
        0
    } else {
        i.downloaded
    };
    Some(size.saturating_sub(here))
}

/// Tells whether the system froze the app while it was in the background: its connections are
/// dead then, although the network is the same.
pub(crate) struct Heartbeat {
    beat: Arc<parking_lot::Mutex<Beat>>,
    task: tokio::task::JoinHandle<()>,
}

const BEAT: Duration = Duration::from_secs(2);

/// The last sign of life by both clocks: the steady one stands still while the phone sleeps,
/// and the other one can be set.
struct Beat {
    steady: Instant,
    clock: SystemTime,
    /// There was a gap already. The app may have run again for a while since then.
    frozen: bool,
}

impl Beat {
    fn new() -> Self {
        Self {
            steady: Instant::now(),
            clock: SystemTime::now(),
            frozen: false,
        }
    }

    fn gap(&self) -> bool {
        let slept = self.clock.elapsed().unwrap_or_default();
        self.frozen || self.steady.elapsed().max(slept) > BEAT * 4
    }
}

impl Heartbeat {
    pub fn start(rt: &tokio::runtime::Handle) -> Self {
        let beat = Arc::new(parking_lot::Mutex::new(Beat::new()));
        let b = beat.clone();
        let task = rt.spawn(async move {
            loop {
                tokio::time::sleep(BEAT).await;
                let mut b = b.lock();
                *b = Beat {
                    frozen: b.gap(),
                    ..Beat::new()
                };
            }
        });
        Self { beat, task }
    }

    pub fn missed(&self) -> bool {
        self.beat.lock().gap()
    }

    /// As if the system had stopped the app a while ago.
    #[cfg(test)]
    pub fn freeze(&self) {
        self.beat.lock().steady -= BEAT * 5;
    }
}

impl Drop for Heartbeat {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Everything waits because of the battery.
fn power_hold(m: &Mobile, p: Power, was_low: bool) -> (bool, bool) {
    let limit = m.battery.pause_below;
    let low = limit > 0
        && !p.charging
        && (p.percent <= limit || (was_low && p.percent < limit.saturating_add(5)));
    let hold = low
        || (m.battery.charging_only && !p.charging)
        || (m.battery.saver == SaverMode::Pause && p.saver);
    (hold, low)
}

/// What the settings let over mobile data. The core keeps to it also for the downloads the user
/// or [`Verdict::Allow`] let through before.
fn metered_rules(m: &Mobile, c: Connection) -> manager::MeteredRules {
    let abroad = c.roaming && !m.network.roaming;
    manager::MeteredRules {
        downloads: !abroad && m.network.policy == MobileData::Always,
        permitted: !abroad && m.network.policy != MobileData::WifiOnly,
        torrents: !m.network.torrents_wifi_only,
        abroad: c.roaming,
    }
}

/// What to do with a download that waits for Wi-Fi.
#[derive(Debug, PartialEq, Eq)]
enum Verdict {
    Allow,
    /// Only because it is small: many of them may be a lot together.
    Small,
    Ask,
    Wait,
}

/// A yes to mobile data in general isn't one to a single file bigger than this: it is asked about
/// by itself, unless a panel said it before the tap.
const A_LOT: u64 = 1 << 30;

/// "Ask above", in bytes.
fn small(m: &Mobile) -> u64 {
    u64::from(m.network.ask_above_mb) << 20
}

/// `size`: what is left to download. `yes`: the user said yes for whatever comes
/// ([`State::said_yes`]).
fn verdict(
    m: &Mobile,
    c: Connection,
    kind: ItemKind,
    wifi_only: bool,
    size: Option<u64>,
    yes: bool,
) -> Verdict {
    let rules = metered_rules(m, c);
    if wifi_only || !rules.permitted || (kind == ItemKind::Torrent && !rules.torrents) {
        return Verdict::Wait;
    }
    if rules.downloads || (yes && size.is_none_or(|s| s <= A_LOT)) {
        Verdict::Allow
    } else if size.is_some_and(|s| s <= small(m)) {
        Verdict::Small
    } else {
        Verdict::Ask
    }
}

impl Prism {
    /// Applies the connection, the battery and the settings to the core. One at a time from
    /// reading the state to the last call: otherwise the news read first could reach the core
    /// last, and it would believe in a Wi-Fi that is gone.
    pub(crate) fn apply_network(&self) {
        let _one = self.applying.lock();
        let m = self.mobile.get();
        let (c, abroad, connection_known, p, power_known, hold) = {
            let mut st = self.network.lock();
            let (hold, low) = power_hold(&m, st.power, st.low);
            st.low = low;
            (
                st.connection,
                st.abroad,
                st.connection_known,
                st.power,
                st.power_known,
                hold,
            )
        };
        if connection_known {
            // The rules first: nothing may start on mobile data by the ones for the network before.
            self.core.set_metered_rules(manager::MeteredRules {
                abroad,
                ..metered_rules(&m, c)
            });
            self.core.set_network(manager::Network {
                online: c.online,
                metered: c.metered,
            });
        }
        if power_known {
            self.core.set_power_hold(hold);
        }
        if connection_known && power_known {
            self.core
                .set_seeding_allowed(!m.seed_on_power || (!c.metered && p.charging));
        }
        self.review_holds();
    }

    /// Goes through what waits for Wi-Fi: small files are let through, big ones asked about.
    pub(crate) fn review_holds(&self) {
        // The app hears the result under this lock too, so an older one can't come last.
        let _one = self.reviewing.lock();
        let m = self.mobile.get();
        // In this order: one that stops meanwhile is in both, not in neither.
        let mut coming = self.core.being_held();
        let held = self.core.holds();
        coming.retain(|i| !held.contains_key(&i.id) && !manager::metered_declined(i));
        let (mut allow, mut need, mut unsized_) = (Vec::new(), Vec::new(), Vec::new());
        let mut small_ones = Vec::new();
        let (changed, question) = {
            let mut st = self.network.lock();
            st.sized.retain(|id| held.contains_key(id));
            for (id, h) in &held {
                // An unknown connection may be roaming.
                if !st.connection_known {
                    break;
                }
                let open = st.asks_about(id);
                // Without a connection for a moment, or on a low battery, the same question goes
                // on: nobody is asked a second time after it.
                let waits = open && matches!(h.reason, HoldReason::Offline | HoldReason::Power);
                if h.reason != HoldReason::Wifi && !waits {
                    continue;
                }
                let Some(item) = self.core.item(id) else {
                    continue;
                };
                // The user's no is the last word, however small the rest is and whatever he said
                // yes to since.
                if manager::metered_declined(&item) {
                    continue;
                }
                let size = left(&item);
                if waits {
                    need.push((item.added_at, id.clone(), size));
                    continue;
                }
                let only = manager::wifi_only(&item);
                // The yes was said while these were being asked about, but not to them.
                let yes = st.said_yes() && !open;
                let judged = |yes| verdict(&m, st.connection, item.kind, only, size, yes);
                let verdict = match judged(yes) {
                    // It isn't one to a file nobody has looked at yet: it may be a huge one.
                    Verdict::Allow if yes && size.is_none() && !st.sized.contains(id) => {
                        judged(false)
                    }
                    v => v,
                };
                match verdict {
                    Verdict::Allow => allow.push(id.clone()),
                    Verdict::Small => small_ones.push((item.added_at, id.clone(), size, open)),
                    Verdict::Wait => {}
                    Verdict::Ask if st.sizing.contains(id) => {}
                    Verdict::Ask if size.is_none() && !open && !st.sized.contains(id) => {
                        st.sizing.insert(id.clone());
                        unsized_.push(id.clone());
                    }
                    Verdict::Ask => need.push((item.added_at, id.clone(), size)),
                }
            }
            coming.retain(|i| {
                let only = manager::wifi_only(i);
                let v = verdict(&m, st.connection, i.kind, only, left(i), st.said_yes());
                matches!(v, Verdict::Small | Verdict::Ask)
            });
            st.weigh(small_ones, &coming, small(&m), &mut allow, &mut need);
            need.sort();
            let need = need.into_iter().map(|(_, id, size)| (id, size)).collect();
            let question = st.ask(need);
            if !st.wave && st.question.is_none() {
                st.let_through = 0;
            }
            let now: HashMap<String, Hold> = held
                .iter()
                .filter(|(id, _)| !allow.contains(id))
                .map(|(id, h)| (id.clone(), hold_of(h.reason)))
                .collect();
            let changed = now != st.holds;
            st.holds = now;
            (changed, question)
        };
        if !allow.is_empty() {
            self.core.allow_metered(&allow);
        }
        if !unsized_.is_empty() {
            self.ask_servers(unsized_);
        }
        if changed {
            self.tell_holds();
        }
        if let Some(q) = question {
            self.emit(Event::MobileDataQuestion {
                ids: q.ids,
                size: q.size,
            });
        }
    }

    fn tell_holds(&self) {
        let _one = self.telling.lock();
        self.emit_holds();
    }

    /// Everything that waits, also the links that aren't read yet. Only under `telling`, so that
    /// what the app hears last is the newest.
    pub(crate) fn emit_holds(&self) {
        let mut holds = self.network.lock().holds.clone();
        for link in self.seats.lock().iter() {
            if let Some(hold) = link.hold {
                holds.entry(link.id.clone()).or_insert(hold);
            }
        }
        self.emit(Event::HoldsChanged { holds });
    }

    /// Asks the servers how big these files are, before the user is asked about them. What is told
    /// goes into the list, and [`Self::review_holds`] looks again every now and then: small files
    /// don't wait for the others. The ones nobody knows the size of are asked about in the end, or
    /// when a server had its time. One task for all that come meanwhile, so they are one question.
    fn ask_servers(&self, ids: Vec<String>) {
        use futures_util::StreamExt as _;
        {
            let mut st = self.network.lock();
            st.to_size.extend(ids);
            if std::mem::replace(&mut st.asks_servers, true) {
                return;
            }
        }
        let (me, core) = (self.me.clone(), self.core.clone());
        self.handle.spawn(async move {
            let core = &core;
            let ask = async |id: String, moves: u64, server: String| {
                let told = tokio::time::timeout(SIZE_LIMIT, core.learn_size(&id)).await;
                (id, moves, server, told.is_ok())
            };
            let mut running = futures_util::stream::FuturesUnordered::new();
            let mut silences: HashMap<String, u32> = HashMap::new();
            // The ones that had their time.
            let mut asked = Vec::new();
            let (mut looked, mut settled) = (Instant::now(), Instant::now());
            let mut news = false;
            loop {
                let Some(p) = me.upgrade() else { return };
                while running.len() < SIZES_AT_ONCE {
                    let (id, moves) = {
                        let mut st = p.network.lock();
                        let Some(id) = st.to_size.pop_front() else {
                            break;
                        };
                        (id, st.moves)
                    };
                    let item = core.item(&id);
                    let server = item.map(|i| server_of(&i.url)).unwrap_or_default();
                    if silences.get(&server).is_some_and(|n| *n >= SILENCES) {
                        asked.push((id, moves));
                    } else {
                        running.push(ask(id, moves, server));
                    }
                }
                let over = {
                    let mut st = p.network.lock();
                    let over = running.is_empty() && st.to_size.is_empty();
                    if over || settled.elapsed() >= SIZE_LIMIT {
                        settled = Instant::now();
                        st.sizes_asked(asked.drain(..));
                        news = true;
                    }
                    st.asks_servers = !over;
                    over
                };
                if over || (news && looked.elapsed() >= SIZES_EVERY) {
                    (news, looked) = (false, Instant::now());
                    p.review_holds();
                }
                if over {
                    return;
                }
                drop(p);
                let next = tokio::time::timeout(SIZES_EVERY, running.next()).await;
                if let Ok(Some((id, moves, server, told))) = next {
                    let silent = silences.entry(server).or_default();
                    *silent = if told { 0 } else { *silent + 1 };
                    asked.push((id, moves));
                    news = true;
                }
            }
        });
    }

    /// The numbers of what runs: `left` of each. One the app let through on mobile data may turn
    /// out to be much bigger than a yes in general covers, when nobody knew its size: it waits
    /// again, and [`Self::review_holds`] asks about it.
    pub(crate) fn sizes_seen<'a>(&self, left: impl Iterator<Item = (&'a str, u64)>) {
        let big: Vec<(&str, u64)> = left.filter(|(_, left)| *left > A_LOT).collect();
        if big.is_empty() {
            return;
        }
        let m = self.mobile.get();
        let c = {
            let st = self.network.lock();
            (st.connection_known && st.connection.metered).then_some(st.connection)
        };
        let Some(c) = c.filter(|c| !metered_rules(&m, *c).downloads) else {
            return;
        };
        let too_big = |(id, left): (&str, u64)| {
            let let_through = |i: &DownloadItem| manager::metered_let_through(i);
            let item = self.core.item(id).filter(let_through)?;
            let v = verdict(&m, c, item.kind, false, Some(left), true);
            (v == Verdict::Ask).then(|| id.to_string())
        };
        let ids: Vec<String> = big.into_iter().filter_map(too_big).collect();
        if !ids.is_empty() {
            self.core.withdraw_metered(&ids);
        }
    }

    /// The downloads the changed settings keep to Wi-Fi now, or don't any more.
    pub(crate) fn kept_to_wifi_changed(&self) {
        let now = KeptToWifi::of(&self.mobile.get());
        let before = std::mem::replace(&mut self.network.lock().kept, now);
        if before == now {
            return;
        }
        let mut changed = Vec::new();
        self.core.each_item(|i| {
            if before.keeps(i) != now.keeps(i) {
                changed.push(i.clone());
            }
        });
        if !changed.is_empty() {
            self.tell_items(&changed, |items| Event::ItemsChanged { items });
        }
    }

    /// The answer to the question about `ids`, or "Download now over mobile data" of one of them.
    /// A yes is the user's own word about these: it counts more than "Torrents only on Wi-Fi". When
    /// nothing else is being asked about, it is also a yes to whatever comes until the next Wi-Fi.
    pub(crate) fn mobile_data_answered(&self, ids: Vec<String>, yes: bool) {
        if yes {
            if !ids.is_empty() {
                let mut st = self.network.lock();
                let open = st.question.as_ref();
                if open.is_none_or(|q| q.ids.iter().all(|id| ids.contains(id))) {
                    st.say_yes();
                    st.keep_yes(&self.core);
                }
            }
            self.core.choose_metered(&ids);
        } else {
            self.core.decline_metered(&ids);
        }
        self.review_holds();
    }

    /// A panel that said "over mobile data" was confirmed, and what it was about is in the list
    /// with that permission. Not a yes to what is still being asked about.
    pub(crate) fn chosen_in_a_panel(&self, over_mobile: bool) {
        if over_mobile {
            let mut st = self.network.lock();
            st.say_yes();
            st.keep_yes(&self.core);
        }
    }

    /// The user starts these himself: an earlier "Wait for Wi-Fi" is over, and a question that is
    /// open about them is told once more. Something has to happen after the tap.
    pub(crate) fn wanted_now(&self, ids: &[String]) {
        // Not in the middle of a review, which would tell the question before.
        let _one = self.reviewing.lock();
        self.core.undecline_metered(ids);
        let mut st = self.network.lock();
        if ids.iter().any(|id| st.asks_about(id)) {
            st.again = true;
        }
    }

    /// See [`State::abroad`].
    pub(crate) fn abroad(&self) -> bool {
        self.network.lock().abroad
    }

    pub(crate) fn hold_of(&self, id: &str) -> Option<Hold> {
        self.network.lock().holds.get(id).copied()
    }
}

#[uniffi::export]
impl Prism {
    /// What a panel says about mobile data before the tap on "Download". `size`: of everything
    /// picked together, `None` when it isn't known of all. The answer changes with the connection
    /// and the settings: ask whenever the panel shows something else, it costs nothing.
    pub fn mobile_data_for(&self, size: Option<u64>, torrent: bool) -> MobileDataNeed {
        let m = self.mobile.get();
        let st = self.network.lock();
        let c = st.connection;
        if !st.connection_known || !c.online || !c.metered {
            return MobileDataNeed::Nothing;
        }
        let kind = if torrent {
            ItemKind::Torrent
        } else {
            ItemKind::Http
        };
        match verdict(&m, c, kind, false, size, st.said_yes()) {
            Verdict::Allow | Verdict::Small => MobileDataNeed::Nothing,
            Verdict::Ask => MobileDataNeed::OverMobile,
            Verdict::Wait => MobileDataNeed::WaitsForWifi,
        }
    }

    /// Whether the user may choose mobile data for one download now, also where
    /// [`MobileDataNeed::WaitsForWifi`] stands: not with "Only on Wi-Fi" for everything, nor abroad
    /// without "Download while roaming". Then "Download over mobile data" would do nothing.
    pub fn mobile_data_possible(&self) -> bool {
        metered_rules(&self.mobile.get(), self.network.lock().connection).permitted
    }
}

pub(crate) fn hold_of(r: HoldReason) -> Hold {
    match r {
        HoldReason::Offline => Hold::Offline,
        HoldReason::Wifi => Hold::Wifi,
        HoldReason::Power => Hold::Power,
        HoldReason::System => Hold::System,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use prism_core::manager::ItemPatch;

    const CELL: Connection = Connection {
        online: true,
        metered: true,
        roaming: false,
        link: 0,
    };

    #[test]
    fn connections_open_again_only_in_another_network() {
        let on = |link, metered| Connection {
            metered,
            link,
            ..Connection::default()
        };
        let off = Connection {
            online: false,
            ..Connection::default()
        };
        let mut s = State::default();
        // The first news after the start.
        assert_eq!(s.connect(on(7, false)), (true, false));
        assert_eq!(s.connect(on(7, false)), (false, false));
        // The same Wi-Fi became metered.
        assert_eq!(s.connect(on(7, true)), (true, false));
        assert_eq!(s.connect(on(8, true)), (true, true));
        // A short outage, then the same network and later another one.
        assert_eq!(s.connect(off), (true, false));
        assert_eq!(s.connect(on(8, true)), (true, false));
        assert_eq!(s.connect(off), (true, false));
        assert_eq!(s.connect(on(9, true)), (true, true));
        // A system that doesn't say which network it is.
        assert_eq!(s.connect(on(0, false)), (true, true));
    }

    #[test]
    fn a_frozen_app_is_noticed() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let h = Heartbeat::start(rt.handle());
        assert!(!h.missed());
        h.freeze();
        assert!(h.missed());
        // The phone slept: the steady clock stood still.
        *h.beat.lock() = Beat {
            clock: SystemTime::now() - Duration::from_secs(3600),
            ..Beat::new()
        };
        assert!(h.missed());
        // It ran again for a while before anyone looked.
        std::thread::sleep(BEAT + Duration::from_millis(500));
        assert!(h.beat.lock().steady.elapsed() < BEAT * 2);
        assert!(h.missed());
    }

    #[test]
    fn one_question_is_about_every_download() {
        let mut s = State::default();
        let need = |ids: &[&str]| {
            ids.iter()
                .map(|i| (i.to_string(), Some(u64::MAX / 2 + 1)))
                .collect::<Vec<_>>()
        };
        let q = s.ask(need(&["a"])).unwrap();
        assert_eq!(q.ids, ["a"]);
        assert_eq!(s.ask(need(&["a"])), None, "the app knows already");
        // Another one before the answer: the question is about both, and huge sizes don't
        // overflow.
        let q = s.ask(need(&["a", "b"])).unwrap();
        assert_eq!((q.ids.len(), q.size), (2, Some(u64::MAX)));
        assert_eq!(s.question, Some(q));
        // Told as well when it is about fewer: until now the app kept the old names and size.
        assert_eq!(s.ask(need(&["b"])).unwrap().ids, ["b"]);
        assert_eq!(s.ask(vec![("b".into(), None)]).unwrap().size, None);
    }

    /// Abroad a yes wouldn't start anything, so nobody is asked, and at home again they are.
    #[test]
    fn a_question_goes_where_a_yes_would_not_help() {
        let mut s = State::default();
        let need = || vec![("a".to_string(), Some(5))];
        assert_eq!(s.ask(Vec::new()), None, "there was none");
        assert_eq!(s.ask(need()).unwrap().ids, ["a"]);
        let over = s.ask(Vec::new()).unwrap();
        assert_eq!((over.ids.len(), over.size), (0, None));
        assert_eq!(s.question, None);
        assert_eq!(s.ask(Vec::new()), None, "said once");
        assert_eq!(s.ask(need()).unwrap().ids, ["a"]);
    }

    /// Without any connection for a while, or with a low battery, it is the same question: it isn't
    /// asked a second time after it, and a yes to it still counts.
    #[test]
    fn a_question_outlives_a_short_outage() {
        struct Told(parking_lot::Mutex<Vec<usize>>);
        impl crate::Listener for Told {
            fn on_event(&self, event: Event) {
                if let Event::MobileDataQuestion { ids, .. } = event {
                    self.0.lock().push(ids.len());
                }
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let told = Arc::new(Told(Default::default()));
        let prism = crate::started_with(dir.path(), told.clone());
        prism.set_connection(CELL);
        prism.set_power(Power::default());
        let link = manager::NewItem {
            url: "http://127.0.0.1:9/a.bin".into(),
            size: Some(900 << 20),
            ..Default::default()
        };
        let now = manager::StartMode::Now;
        let id = prism.core.add_items(vec![link], now).unwrap()[0].id.clone();
        prism.review_holds();
        let open = || prism.snapshot().mobile_data_question.map(|q| q.ids);
        let ours = Some(vec![id.clone()]);
        assert_eq!(open(), ours);
        prism.set_connection(Connection {
            online: false,
            ..CELL
        });
        assert_eq!(prism.hold_of(&id), Some(Hold::Offline));
        assert_eq!(open(), ours);
        prism.set_connection(CELL);
        prism.set_power(Power {
            percent: 3,
            charging: false,
            saver: false,
        });
        assert_eq!(prism.hold_of(&id), Some(Hold::Power));
        assert_eq!(open(), ours);
        prism.set_power(Power::default());
        assert_eq!(*told.0.lock(), [1], "asked once");
        prism.shutdown();
    }

    /// What is asked about is what would still be downloaded.
    #[test]
    fn what_is_left_of_a_download() {
        let item = |size, downloaded, resumable, guess: serde_json::Value| DownloadItem {
            size,
            downloaded,
            resumable,
            request: Some(serde_json::json!({"choice": {"estSize": guess}})),
            ..Default::default()
        };
        let none = || serde_json::Value::Null;
        assert_eq!(left(&item(Some(900), 880, Some(true), none())), Some(20));
        assert_eq!(left(&item(Some(900), 880, None, none())), Some(20));
        assert_eq!(left(&item(Some(900), 880, Some(false), none())), Some(900));
        assert_eq!(left(&item(None, 100, None, 700.into())), Some(600));
        assert_eq!(left(&item(Some(900), 0, None, 700.into())), Some(900));
        assert_eq!(left(&item(None, 100, None, none())), None);
        assert_eq!(left(&item(Some(0), 0, None, none())), None);
        assert_eq!(left(&DownloadItem::default()), None);
    }

    /// The connection changes again while the last change is still on its way to the core: what
    /// reaches the core last has to be what the door believes.
    #[test]
    fn the_core_hears_the_newest_connection_last() {
        let dir = tempfile::tempdir().unwrap();
        let prism = crate::started(dir.path());
        let db = rusqlite::Connection::open(dir.path().join("data/prism.db")).unwrap();
        let news = |metered: bool| Connection {
            online: true,
            metered,
            roaming: false,
            link: 0,
        };
        let told = || -> bool {
            let sql = "SELECT value FROM settings WHERE key = 'conditions'";
            let text: String = db.query_row(sql, [], |r| r.get(0)).unwrap();
            let saved: serde_json::Value = serde_json::from_str(&text).unwrap();
            saved["network"]["metered"].as_bool().unwrap()
        };
        prism.set_connection(news(false));
        assert!(!told());
        std::thread::scope(|s| {
            let before = prism.applying.lock();
            s.spawn(|| prism.set_connection(news(true)));
            while !prism.network.lock().connection.metered {
                std::thread::yield_now();
            }
            // It waits for the news before it.
            std::thread::sleep(std::time::Duration::from_millis(200));
            assert!(!told());
            // Wi-Fi is back before its turn comes.
            prism.network.lock().connect(news(false));
            drop(before);
        });
        assert!(!told());
        prism.shutdown();
    }

    /// "Only on Wi-Fi" comes while a review is about to let the same download use mobile data.
    /// The user's choice has to be the last word.
    #[test]
    fn kept_to_wifi_wins_over_a_review_on_its_way() {
        let dir = tempfile::tempdir().unwrap();
        let prism = crate::started(dir.path());
        let url = "http://127.0.0.1:9/a.bin".to_string();
        let batch = prism.batch_open(vec![url.clone()], None, false, None);
        let added = prism.handle.block_on(prism.clone().batch_confirm(
            batch.id,
            vec![url],
            None,
            crate::types::Start::Later,
            None,
            None,
            false,
        ));
        let id = added.unwrap()[0].id.clone();
        let flags = || {
            let request = prism.core.item(&id).unwrap().request.unwrap_or_default();
            ["wifiOnly", "meteredOnce"].map(|k| request.get(k).is_some())
        };
        let new = || {
            prism.keep_to_wifi(&id, true).unwrap();
            prism.review_holds();
        };
        let change = || {
            let change = crate::types::ItemChange {
                wifi_only: Some(true),
                ..Default::default()
            };
            let done = prism.clone().change_item(id.clone(), change);
            prism.handle.block_on(done).unwrap();
        };
        let choices: [&(dyn Fn() + Sync); 2] = [&new, &change];
        for choose in choices {
            std::thread::scope(|s| {
                let review = prism.reviewing.lock();
                let chosen = s.spawn(choose);
                std::thread::sleep(Duration::from_millis(300));
                prism.core.allow_metered(std::slice::from_ref(&id));
                drop(review);
                chosen.join().unwrap();
            });
            assert_eq!(flags(), [true, false]);
            let off = ItemPatch {
                wifi_only: Some(false),
                ..Default::default()
            };
            prism.core.update_item(&id, off).unwrap();
        }
        prism.shutdown();
    }

    /// "Download now over mobile data" of one torrent did nothing: "Torrents only on Wi-Fi" is on
    /// from the start and counted more, and nothing said so.
    #[test]
    fn a_yes_for_one_torrent_counts_more_than_the_setting_for_all() {
        struct News(parking_lot::Mutex<HashMap<String, bool>>);
        impl crate::Listener for News {
            fn on_event(&self, event: Event) {
                if let Event::ItemsChanged { items } | Event::ItemsAdded { items } = event {
                    let kept = items.into_iter().map(|i| (i.id, i.wifi_by_settings));
                    self.0.lock().extend(kept);
                }
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let news = Arc::new(News(Default::default()));
        let prism = crate::started_with(dir.path(), news.clone());
        let _in = prism.handle.enter();
        let add = |n: u8| {
            let magnet = format!(
                "magnet:?xt=urn:btih:{}&dn=t{n}",
                format!("{n:02x}").repeat(20)
            );
            let source = prism_torrent::TorrentSource::Url(magnet);
            let later = prism_core::manager::StartMode::Later;
            (prism.core)
                .add_torrent(source, format!("t{n}"), None, None, None, None, later)
                .unwrap()
                .id
        };
        let (a, b) = (add(1), add(2));
        prism.set_connection(CELL);
        let kept = |id: &str| prism.item_view(id).unwrap().wifi_by_settings;
        let told = |id: &str, on: bool| {
            let begun = Instant::now();
            while news.0.lock().get(id) != Some(&on) {
                assert!(
                    begun.elapsed() < Duration::from_secs(20),
                    "the app isn't told"
                );
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        let hold = |id: &str| {
            let rules = metered_rules(&prism.mobile.get(), CELL);
            let item = prism.core.item(id).unwrap();
            !rules.torrents && !manager::metered_chosen(&item)
        };
        assert!(kept(&a) && kept(&b) && hold(&a));
        // Not the app's own yes to small files, only the user's.
        prism.core.allow_metered(std::slice::from_ref(&a));
        assert!(kept(&a) && hold(&a));
        prism.answer_mobile_data(vec![a.clone()], true);
        assert!(!kept(&a) && !hold(&a) && kept(&b));
        told(&a, false);
        told(&b, true);
        let set = |path: &str, value: &str| {
            prism.set_setting(path.into(), value.into()).unwrap();
        };
        set("mobile.network.torrentsWifiOnly", "false");
        told(&b, false);
        // For everything: a yes to one doesn't help.
        set("mobile.network.policy", "\"wifiOnly\"");
        told(&a, true);
        assert!(kept(&a) && kept(&b));
        prism.shutdown();
    }

    #[test]
    fn the_first_news_counts_also_when_it_says_what_was_assumed() {
        let mut s = State::default();
        assert_eq!(s.connect(Connection::default()), (true, false));
        assert_eq!(s.connect(Connection::default()), (false, false));
        assert!(s.charge(Power::default()));
        assert!(!s.charge(Power::default()));
    }

    #[test]
    fn big_files_ask_and_small_ones_go() {
        let m = Mobile::default();
        let v = |size| verdict(&m, CELL, ItemKind::Http, false, size, false);
        assert_eq!(v(Some(5 << 20)), Verdict::Small);
        assert_eq!(v(Some(900 << 20)), Verdict::Ask);
        assert_eq!(v(None), Verdict::Ask);
        assert_eq!(
            verdict(&m, CELL, ItemKind::Http, true, Some(1), true),
            Verdict::Wait
        );
        assert_eq!(
            verdict(&m, CELL, ItemKind::Torrent, false, Some(1), true),
            Verdict::Wait
        );
    }

    /// Phones end apps in the background: the yes is kept, but not for ever, and not one that is
    /// from the future because somebody has set the clock.
    #[test]
    fn a_saved_yes_counts_for_twelve_hours() {
        let dir = tempfile::tempdir().unwrap();
        let prism = crate::started(dir.path());
        let (m, core) = (Mobile::default(), &prism.core);
        let after = |home: Option<u64>, abroad: Option<u64>| {
            let saved = serde_json::json!([home, abroad]).to_string();
            core.set_app_note(YES, &saved).unwrap();
            State::new(&m, core).yes.map(|y| y.is_some())
        };
        let ago = |hours: u64| Some(now_secs() - hours * 3600);
        assert_eq!(after(None, None), [false, false]);
        assert_eq!(after(ago(11), None), [true, false]);
        assert_eq!(after(ago(13), ago(1)), [false, true]);
        assert_eq!(after(Some(now_secs() + 9000), None), [false, false]);
        core.set_app_note(YES, "?").unwrap();
        assert_eq!(State::new(&m, core).yes, [None, None]);
        // Wi-Fi ends it, and that is kept too.
        let mut st = State::new(&m, core);
        st.connect(CELL);
        st.say_yes();
        st.keep_yes(core);
        assert!(State::new(&m, core).said_yes());
        st.connect(Connection::default());
        st.keep_yes(core);
        assert!(!State::new(&m, core).said_yes());
        prism.shutdown();
    }

    /// Small files that leave Wi-Fi together stop one after another: until all have, nobody can
    /// say how much they are.
    #[test]
    fn small_files_are_weighed_together() {
        const LIMIT: u64 = 100;
        let mut st = State::default();
        let item = |left: Option<u64>| DownloadItem {
            size: left,
            ..Default::default()
        };
        let mut weigh = |files: &[(&str, u64, bool)], coming: &[Option<u64>]| {
            let small = files
                .iter()
                .map(|(id, size, open)| (0, id.to_string(), Some(*size), *open))
                .collect();
            let coming: Vec<DownloadItem> = coming.iter().map(|s| item(*s)).collect();
            let (mut allow, mut need) = (Vec::new(), Vec::new());
            st.weigh(small, &coming, LIMIT, &mut allow, &mut need);
            let need: Vec<String> = need.into_iter().map(|(_, id, _)| id).collect();
            (allow.concat(), need.concat())
        };
        let says = |allow: &str, need: &str| (allow.to_string(), need.to_string());
        assert_eq!(weigh(&[("a", 60, false)], &[]), says("a", ""));
        // The one before was another time.
        assert_eq!(weigh(&[("b", 60, false)], &[]), says("b", ""));
        assert_eq!(
            weigh(&[("a", 60, false), ("b", 60, false)], &[]),
            says("", "ab")
        );
        // Being asked about, they don't hold up one that comes later, and stay.
        let three = [("a", 60, true), ("b", 60, true), ("c", 60, false)];
        assert_eq!(weigh(&three, &[]), says("c", "ab"));
        // One after another: whatever still runs may be too much, or not.
        assert_eq!(weigh(&[("a", 40, false)], &[Some(70)]), says("", ""));
        assert_eq!(weigh(&[("a", 40, false)], &[None]), says("", ""));
        assert_eq!(
            weigh(&[("a", 40, false)], &[Some(30), Some(20)]),
            says("a", "")
        );
        assert_eq!(weigh(&[("b", 30, false)], &[Some(20)]), says("b", ""));
        // The last one had more left than it seemed.
        assert_eq!(weigh(&[("c", 50, false)], &[]), says("", "c"));
    }

    /// The question is put to a server once more when the connection went away meanwhile.
    #[test]
    fn an_answer_counts_only_from_the_connection_it_was_asked_over() {
        let mut st = State::default();
        st.connect(CELL);
        st.sizing = ["a", "b", "c"].map(String::from).into();
        let asked = st.moves;
        st.sizes_asked([("a".to_string(), asked)].into_iter());
        assert!(st.sized.contains("a") && !st.sizing.contains("a"));
        let off = Connection {
            online: false,
            ..CELL
        };
        st.connect(off);
        st.sizes_asked([("b".to_string(), st.moves)].into_iter());
        st.connect(CELL);
        st.sizes_asked([("c".to_string(), asked)].into_iter());
        assert!(st.sizing.is_empty() && st.sized.len() == 1);
    }

    #[test]
    fn the_server_of_an_address() {
        for url in [
            "https://A.example:81/x/y?z=1",
            "a.example:81",
            "http://a.example:81?q#f",
        ] {
            assert_eq!(server_of(url), "a.example:81");
        }
    }

    #[test]
    fn roaming_needs_its_own_yes() {
        let mut m = Mobile::default();
        m.network.policy = MobileData::Always;
        let roaming = Connection {
            roaming: true,
            ..CELL
        };
        let v = |m: &Mobile, c| verdict(m, c, ItemKind::Http, false, Some(1), true);
        assert!(metered_rules(&m, CELL).downloads);
        let r = metered_rules(&m, roaming);
        assert!(!r.downloads && !r.permitted);
        assert_eq!(v(&m, roaming), Verdict::Wait);
        m.network.roaming = true;
        assert!(metered_rules(&m, roaming).downloads);
        assert_eq!(v(&m, roaming), Verdict::Allow);
        // "Only on Wi-Fi" takes back what was let through before.
        m.network.policy = MobileData::WifiOnly;
        assert!(!metered_rules(&m, CELL).permitted);
        assert_eq!(v(&m, CELL), Verdict::Wait);
        // Abroad is never free, whatever the system says about the plan.
        let mut s = State::default();
        s.connect(Connection {
            metered: false,
            ..roaming
        });
        assert!(s.connection.metered);
    }

    #[test]
    fn torrents_have_a_rule_of_their_own() {
        let mut m = Mobile::default();
        m.network.policy = MobileData::Always;
        let v = |m: &Mobile| verdict(m, CELL, ItemKind::Torrent, false, None, false);
        assert!(!metered_rules(&m, CELL).torrents);
        assert_eq!(v(&m), Verdict::Wait);
        m.network.torrents_wifi_only = false;
        assert!(metered_rules(&m, CELL).torrents);
        assert_eq!(v(&m), Verdict::Allow);
        m.network.policy = MobileData::Ask;
        assert_eq!(v(&m), Verdict::Ask);
    }

    #[test]
    fn the_battery_pause_does_not_flicker() {
        let m = Mobile::default();
        let p = |percent, charging| Power {
            percent,
            charging,
            saver: false,
        };
        assert_eq!(power_hold(&m, p(40, false), false), (false, false));
        assert_eq!(power_hold(&m, p(15, false), false), (true, true));
        assert_eq!(power_hold(&m, p(17, false), true), (true, true));
        assert_eq!(power_hold(&m, p(17, false), false), (false, false));
        assert_eq!(power_hold(&m, p(5, true), true), (false, false));
    }
}
