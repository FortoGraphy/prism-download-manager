//! Queues, categories, schedule evaluation and post-queue actions.

use super::Core;
use crate::events::CoreEvent;
use crate::model::*;
use crate::platform::{self, PowerAction};
use crate::scheduler;
use anyhow::{Result, anyhow};
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

/// The one-time action after every download is done (#467).
#[derive(Debug, Default)]
pub(crate) struct WhenDone {
    pub action: PostAction,
    /// The last download that ended finished or failed (it wasn't paused or deleted).
    pub finished: bool,
}

/// Seconds the user gets to cancel a shutdown/sleep/hibernate after a queue finishes.
const POST_ACTION_GRACE_SECS: u32 = 30;
/// Longest sleep while a schedule is on: the clock can be set, and it goes on while the computer
/// sleeps, but the wait for a schedule doesn't notice.
const LOOK_AT_THE_CLOCK: Duration = Duration::from_secs(30);

/// The database setting with the time up to which the schedules are settled, and its format.
const LOOKED: &str = "schedulesLooked";
const LOOK: &str = "%Y-%m-%d %H:%M:%S";

/// Up to when the schedules were settled in earlier runs. A phone ends the app whenever it likes: a
/// moment that came meanwhile was missed as in a sleep, and isn't over with a new start. `now` when
/// nothing is known.
pub(super) fn last_look(db: &crate::db::Db, now: chrono::NaiveDateTime) -> chrono::NaiveDateTime {
    let saved = db.get_setting(LOOKED).ok().flatten();
    let saved = saved.and_then(|t| chrono::NaiveDateTime::parse_from_str(&t, LOOK).ok());
    if saved.is_none()
        && let Err(e) = db.set_setting(LOOKED, &now.format(LOOK).to_string())
    {
        tracing::warn!("the first look at the schedules wasn't saved: {e}");
    }
    saved.map_or(now, |at| at.min(now))
}

impl Core {
    // ----- categories ---------------------------------------------------------------------------

    pub fn upsert_category(&self, mut c: Category) -> Result<Vec<Category>> {
        if c.id.is_empty() {
            c.id = uuid::Uuid::new_v4().simple().to_string();
            c.position = 100 + self.0.state.lock().categories.len() as i64;
            if c.icon.is_empty() {
                c.icon = "cat-custom".into();
            }
        }
        c.extensions = c
            .extensions
            .iter()
            .map(|e| e.trim().trim_start_matches('.').to_ascii_lowercase())
            .filter(|e| !e.is_empty())
            .collect();
        self.0.db.upsert_category(&c)?;
        let cats = {
            let mut st = self.0.state.lock();
            match st.categories.iter_mut().find(|x| x.id == c.id) {
                Some(existing) => *existing = c,
                None => st.categories.push(c),
            }
            st.categories.sort_by_key(|c| c.position);
            st.categories.clone()
        };
        self.emit(CoreEvent::CategoriesChanged(cats.clone()));
        Ok(cats)
    }

    pub fn delete_category(&self, id: &str) -> Result<Vec<Category>> {
        let builtin = self
            .0
            .state
            .lock()
            .categories
            .iter()
            .any(|c| c.id == id && c.builtin);
        if builtin {
            return Err(anyhow!("Built-in categories cannot be deleted"));
        }
        self.0.db.delete_category(id)?;
        let cats = {
            let mut st = self.0.state.lock();
            st.categories.retain(|c| c.id != id);
            for item in st.items.values_mut().filter(|i| i.category == id) {
                item.category = crate::categories::OTHER.into();
            }
            st.categories.clone()
        };
        self.emit(CoreEvent::CategoriesChanged(cats.clone()));
        Ok(cats)
    }

    // ----- queues -------------------------------------------------------------------------------

    pub fn queues(&self) -> Vec<Queue> {
        self.0.state.lock().queues.clone()
    }

    pub(crate) fn queue_running(&self, id: &str) -> bool {
        self.0
            .state
            .lock()
            .queues
            .iter()
            .any(|q| q.id == id && q.running)
    }

    /// At the app's start: a queue that was running when it ended goes on if something of it
    /// waits or runs, and finishes like any other. With nothing left it no longer runs, or its
    /// schedule would never start it again.
    pub(super) fn restore_queues(&self) {
        let mut stopped = false;
        {
            let mut guard = self.0.state.lock();
            let st = &mut *guard;
            for q in st.queues.iter_mut().filter(|q| q.running) {
                let pending = st.items.values().any(|i| {
                    i.queue_id.as_deref() == Some(q.id.as_str())
                        && !i.trashed
                        && (i.status == Status::Queued
                            || i.status.is_active()
                            || st.jobs.contains_key(&i.id))
                });
                if pending || st.expected_in.contains(&q.id) {
                    st.queue_was_busy.insert(q.id.clone());
                } else {
                    q.running = false;
                    stopped = true;
                }
            }
        }
        if stopped {
            self.save_queues();
        }
    }

    fn save_queues(&self) {
        let queues = self.queues();
        for q in &queues {
            if let Err(e) = self.0.db.upsert_queue(q) {
                tracing::error!("save queue {}: {e}", q.id);
            }
        }
        self.emit(CoreEvent::QueuesChanged(queues));
        self.0.wake.queues.notify_one();
    }

    pub fn upsert_queue(&self, mut q: Queue) -> Result<Vec<Queue>> {
        {
            let mut st = self.0.state.lock();
            if q.id.is_empty() {
                q.id = uuid::Uuid::new_v4().simple().to_string();
                q.position = st.queues.len() as i64;
            }
            q.max_concurrent = q.max_concurrent.clamp(1, 32);
            // With nothing to do nobody looks at the clock: a new schedule counts from now, not
            // from the last look.
            let now = chrono::Local::now().naive_local();
            let missed = st.queues.iter().any(|q| {
                scheduler::due(&q.schedule, st.last_schedule_tick, now) != scheduler::Due::default()
            });
            if !missed {
                st.last_schedule_tick = now;
                self.keep_look(now);
            }
            match st.queues.iter_mut().find(|x| x.id == q.id) {
                Some(existing) => {
                    q.builtin = existing.builtin;
                    q.running = existing.running;
                    *existing = q.clone();
                }
                None => st.queues.push(q.clone()),
            }
        }
        if let Some(l) = self.0.queue_limiters.lock().get(&q.id) {
            l.set_rate(q.speed_limit);
        }
        self.save_queues();
        Ok(self.queues())
    }

    pub fn delete_queue(&self, id: &str) -> Result<Vec<Queue>> {
        if self
            .0
            .state
            .lock()
            .queues
            .iter()
            .any(|q| q.id == id && q.builtin)
        {
            return Err(anyhow!("The main queue cannot be deleted"));
        }
        self.stop_queue(id);
        self.0.db.delete_queue(id)?;
        let ids: Vec<String> = {
            let mut st = self.0.state.lock();
            st.queues.retain(|q| q.id != id);
            st.items
                .values()
                .filter(|i| i.queue_id.as_deref() == Some(id))
                .map(|i| i.id.clone())
                .collect()
        };
        for item in ids {
            self.with_item(&item, |i| i.queue_id = None);
        }
        self.0.queue_limiters.lock().remove(id);
        self.save_queues();
        Ok(self.queues())
    }

    /// Limiter shared by all downloads of a queue.
    pub(crate) fn queue_limiter(&self, queue_id: &str) -> Arc<prism_engine::RateLimiter> {
        let rate = self
            .0
            .state
            .lock()
            .queues
            .iter()
            .find(|q| q.id == queue_id)
            .map(|q| q.speed_limit)
            .unwrap_or(0);
        self.0
            .queue_limiters
            .lock()
            .entry(queue_id.to_string())
            .or_insert_with(|| Arc::new(prism_engine::RateLimiter::new(rate)))
            .clone()
    }

    /// Put items into a queue (appended in the given order).
    pub fn assign_to_queue(&self, ids: &[String], queue_id: Option<String>) {
        let first = self.next_position(queue_id.as_deref());
        let running = queue_id.as_deref().is_some_and(|q| self.queue_running(q));
        for (pos, id) in (first..).zip(ids) {
            self.with_item(id, |i| {
                i.queue_id = queue_id.clone();
                i.position = pos;
                if running && matches!(i.status, Status::Idle | Status::Paused) {
                    i.status = Status::Queued;
                }
            });
        }
    }

    /// Move items up/down inside their queue (`delta` = -1 up, +1 down, large values = to edge).
    pub fn move_in_queue(&self, ids: &[String], delta: i64) {
        let Some(first) = ids.first().and_then(|id| self.item(id)) else {
            return;
        };
        let queue = first.queue_id.clone();
        let mut order: Vec<(String, i64)> = {
            let st = self.0.state.lock();
            st.items
                .values()
                .filter(|i| i.queue_id == queue && !i.trashed)
                .map(|i| (i.id.clone(), i.position))
                .collect()
        };
        order.sort_by_key(|(_, p)| *p);
        let mut list: Vec<String> = order.into_iter().map(|(id, _)| id).collect();
        let moving: Vec<String> = list.iter().filter(|id| ids.contains(id)).cloned().collect();
        if moving.is_empty() {
            return;
        }
        let first_idx = list.iter().position(|id| *id == moving[0]).unwrap_or(0) as i64;
        list.retain(|id| !moving.contains(id));
        let insert_at = (first_idx + delta).clamp(0, list.len() as i64) as usize;
        for (k, id) in moving.into_iter().enumerate() {
            list.insert(insert_at + k, id);
        }
        for (pos, id) in list.iter().enumerate() {
            let pos = pos as i64 + 1;
            if self.item(id).is_some_and(|i| i.position != pos) {
                self.with_item(id, |i| i.position = pos);
            }
        }
    }

    pub fn start_queue(&self, id: &str) {
        let _rt = self.enter();
        let retry_failed = {
            let mut st = self.0.state.lock();
            let Some(q) = st.queues.iter_mut().find(|q| q.id == id) else {
                return;
            };
            q.running = true;
            st.queues
                .iter()
                .find(|q| q.id == id)
                .map(|q| q.schedule.retry_failed)
                .unwrap_or(false)
        };
        let ids: Vec<String> = {
            let st = self.0.state.lock();
            let mut waiting: Vec<&DownloadItem> = st
                .items
                .values()
                .filter(|i| i.queue_id.as_deref() == Some(id) && !i.trashed)
                .filter(|i| {
                    matches!(i.status, Status::Idle | Status::Paused)
                        || (retry_failed && i.status == Status::Failed)
                })
                .collect();
            // In their order: the first ones may start before the last one is marked.
            waiting.sort_by_key(|i| i.position);
            waiting.into_iter().map(|i| i.id.clone()).collect()
        };
        for item in ids {
            self.with_item(&item, |i| i.status = Status::Queued);
        }
        // Only now does the queue count as busy: the scheduler's tick could otherwise see it
        // busy with nothing queued yet, report it finished at once and leave its downloads
        // queued in a stopped queue.
        let has_work = {
            let mut st = self.0.state.lock();
            let has_work = st.expected_in.contains(id)
                || st.items.values().any(|i| {
                    i.queue_id.as_deref() == Some(id)
                        && !i.trashed
                        && (i.status == Status::Queued
                            || i.status.is_active()
                            || st.jobs.contains_key(&i.id))
                });
            if has_work {
                st.queue_was_busy.insert(id.to_string());
            } else if let Some(q) = st.queues.iter_mut().find(|q| q.id == id) {
                q.running = false;
            }
            has_work
        };
        self.save_queues();
        if has_work {
            self.admit();
        } else {
            self.nothing_to_run(id);
        }
    }

    /// A queue started with nothing to download (#41): it says so and stops, without its "when
    /// finished" action — "Run now" on an empty queue put the computer to sleep at once.
    fn nothing_to_run(&self, id: &str) {
        let Some(q) = self.queues().into_iter().find(|q| q.id == id) else {
            return;
        };
        tracing::info!(queue = %q.id, "queue has nothing to download");
        self.emit(CoreEvent::QueueFinished {
            queue_id: q.id,
            name: q.name,
        });
    }

    /// Queues that something goes into which is no download yet: a link that has to be read first,
    /// and maybe waits for the connection. Started, such a queue runs until that has come too, as
    /// it does with a download that waits. Every call says all of them.
    pub fn expect_in_queues(&self, queues: HashSet<String>) {
        let changed = {
            let mut st = self.0.state.lock();
            let changed = st.expected_in != queues;
            st.expected_in = queues;
            changed
        };
        if changed {
            self.0.wake.queues.notify_one();
        }
    }

    pub fn stop_queue(&self, id: &str) {
        {
            let mut st = self.0.state.lock();
            if let Some(q) = st.queues.iter_mut().find(|q| q.id == id) {
                q.running = false;
            }
            st.queue_was_busy.remove(id);
        }
        let (active, waiting): (Vec<String>, Vec<String>) = {
            let st = self.0.state.lock();
            let in_queue = st
                .items
                .values()
                .filter(|i| i.queue_id.as_deref() == Some(id));
            let (a, w): (Vec<&DownloadItem>, Vec<&DownloadItem>) = in_queue
                .filter(|i| i.status.is_active() || i.status == Status::Queued)
                .partition(|i| i.status.is_active());
            (
                a.iter().map(|i| i.id.clone()).collect(),
                w.iter().map(|i| i.id.clone()).collect(),
            )
        };
        self.pause_items(&active);
        for item in waiting {
            self.with_item(&item, |i| {
                if !super::handoff::is_handed_off(i) {
                    i.status = Status::Idle;
                }
            });
        }
        self.save_queues();
    }

    /// Start queued items while their queue has free slots.
    pub(crate) fn admit(&self) {
        if self.0.closing.load(Ordering::Acquire) {
            return;
        }
        // Counting free slots and starting the items is one step: `start_queue` and the 1 s
        // tick can admit at the same moment and would otherwise both fill the same slots.
        let _admission = self.0.admission.lock();
        // Those that go on again have their places before anything else starts.
        self.answered_again();
        self.free_quiet_places();
        let to_start: Vec<String> = {
            let st = self.0.state.lock();
            let silent = st.silent_servers();
            // The places nobody has. While nothing comes from anywhere, only these are given here.
            let mut nobodys = match st.settings.downloads.max_simultaneous as usize {
                0 => usize::MAX,
                all => all.saturating_sub(st.running(None)),
            };
            let mut out = Vec::new();
            for q in st.queues.iter().filter(|q| q.running) {
                let limit = q.max_concurrent as usize;
                let running = (st.running(Some(&q.id))).max(limit.saturating_sub(nobodys));
                let free = match silent.all {
                    true => limit.saturating_sub(running),
                    false => limit.saturating_sub(st.places_taken(Some(&q.id))),
                };
                if free == 0 {
                    continue;
                }
                let mut waiting: Vec<&DownloadItem> = st
                    .items
                    .values()
                    .filter(|i| {
                        i.queue_id.as_deref() == Some(&q.id)
                            && i.status == Status::Queued
                            && !i.trashed
                            // One that can't run now doesn't keep its slot from another.
                            && st.conditions.hold(i).is_none()
                    })
                    .collect();
                waiting.sort_by_key(|i| i.position);
                let next = silent.next(waiting, free, limit, running);
                nobodys = nobodys.saturating_sub(next.len());
                out.extend(next.into_iter().map(|i| i.id.clone()));
            }
            // Downloads waiting for the limit of downloads at once (outside a running queue):
            // oldest first, as slots free up. `start_waiting` keeps the limit for both kinds.
            let mut held: Vec<&DownloadItem> = st
                .items
                .values()
                .filter(|i| {
                    i.status == Status::Queued
                        && !i.trashed
                        && st.conditions.hold(i).is_none()
                        && !st.jobs.contains_key(&i.id)
                        && !i
                            .queue_id
                            .as_deref()
                            .is_some_and(|q| st.queues.iter().any(|x| x.id == q && x.running))
                })
                .collect();
            held.sort_by_key(|i| (i.added_at, i.position));
            let held = match st.settings.downloads.max_simultaneous as usize {
                0 => held,
                all => {
                    let free = if silent.all { nobodys } else { usize::MAX };
                    silent.next(held, free, all, all.saturating_sub(nobodys))
                }
            };
            out.extend(held.into_iter().map(|i| i.id.clone()));
            if out.is_empty() {
                out.extend(st.to_ask().map(|i| i.id.clone()));
            }
            out
        };
        if !to_start.is_empty() {
            self.start_waiting(&to_start);
        }
    }

    /// How long the queues can be left alone; `None` while something runs or can start. What
    /// changes that before the time is up wakes the queues' task.
    pub(super) fn queue_rest(&self) -> Option<Duration> {
        // "When everything finishes" waits for what follows a download too (extracting, tools).
        if self.0.when_done.lock().finished {
            return None;
        }
        let st = self.0.state.lock();
        if !st.jobs.is_empty() || !st.starting.is_empty() {
            return None;
        }
        let waiting: Vec<&DownloadItem> = st
            .items
            .values()
            .filter(|i| i.status == Status::Queued && !i.trashed)
            .collect();
        if waiting.iter().any(|i| st.conditions.hold(i).is_none()) {
            return None;
        }
        // A queue that ran out of downloads is about to be reported as finished.
        let mut busy = st.queue_was_busy.difference(&st.expected_in);
        if busy.any(|q| !waiting.iter().any(|i| i.queue_id.as_ref() == Some(q))) {
            return None;
        }
        let moments = st
            .queues
            .iter()
            .filter_map(|q| scheduler::next_moment(&q.schedule, st.last_schedule_tick));
        let Some(next) = moments.min() else {
            return Some(Duration::from_secs(24 * 3600));
        };
        let wait = next - chrono::Local::now().naive_local();
        Some(wait.to_std().unwrap_or_default().min(LOOK_AT_THE_CLOCK))
    }

    /// Writes down that the schedules were looked at: see [`last_look`].
    fn keep_look(&self, now: chrono::NaiveDateTime) {
        if let Err(e) = self.0.db.set_setting(LOOKED, &now.format(LOOK).to_string()) {
            tracing::warn!("the last look at the schedules wasn't saved: {e}");
        }
    }

    /// Called every second while something runs or can start, else when a schedule is due:
    /// schedules, admission, queue completion.
    pub(crate) fn queue_tick(&self) {
        // What stops now because the app ends doesn't make a queue finished either.
        if self.0.closing.load(Ordering::Acquire) {
            return;
        }
        let now = chrono::Local::now().naive_local();
        let (starts, stops) = {
            let mut st = self.0.state.lock();
            let prev = st.last_schedule_tick;
            st.last_schedule_tick = now;
            let mut starts = Vec::new();
            let mut stops = Vec::new();
            let mut any = false;
            for q in &st.queues {
                let due = scheduler::due(&q.schedule, prev, now);
                any |= due != scheduler::Due::default();
                if due.start && !q.running {
                    starts.push(q.id.clone());
                }
                if due.stop && q.running {
                    let then = match due.late {
                        true => PostAction::None,
                        false => q.schedule.on_complete.clone(),
                    };
                    stops.push((q.id.clone(), then));
                }
            }
            if any {
                self.keep_look(now);
            }
            (starts, stops)
        };
        for id in starts {
            tracing::info!(queue = %id, "schedule: starting queue");
            self.start_queue(&id);
        }
        for (id, on_complete) in stops {
            tracing::info!(queue = %id, "schedule: stopping queue");
            self.stop_queue(&id);
            // #119: the stop time ends the queue's run as finishing does, so its finish action
            // (shut down, sleep, …) runs too. Stopping it by hand doesn't run it.
            if on_complete != PostAction::None {
                tracing::info!(queue = %id, "schedule: finish action after the stop time");
                self.run_post_action(on_complete);
            }
        }
        self.admit();
        self.detect_finished_queues();
        self.check_all_done();
    }

    fn detect_finished_queues(&self) {
        let finished: Vec<Queue> = {
            let mut st = self.0.state.lock();
            let mut done = Vec::new();
            let busy_ids: Vec<String> =
                (st.queue_was_busy.difference(&st.expected_in).cloned()).collect();
            for qid in busy_ids {
                let pending = st.items.values().any(|i| {
                    i.queue_id.as_deref() == Some(qid.as_str())
                        && !i.trashed
                        && (i.status == Status::Queued
                            || i.status.is_active()
                            || st.jobs.contains_key(&i.id))
                });
                if !pending {
                    st.queue_was_busy.remove(&qid);
                    if let Some(q) = st.queues.iter_mut().find(|q| q.id == qid) {
                        q.running = false;
                        done.push(q.clone());
                    }
                }
            }
            done
        };
        for q in finished {
            self.save_queues();
            tracing::info!(queue = %q.id, "queue finished");
            self.emit(CoreEvent::QueueFinished {
                queue_id: q.id.clone(),
                name: q.name.clone(),
            });
            let s = self.settings();
            if s.sounds.enabled && s.sounds.on_queue_done {
                self.emit(CoreEvent::PlaySound {
                    kind: "queue".into(),
                });
            }
            if q.schedule.enabled || q.schedule.on_complete != PostAction::None {
                self.run_post_action(q.schedule.on_complete.clone());
            }
            if q.schedule.once_date.is_some() {
                let mut q2 = q.clone();
                q2.schedule.enabled = false;
                let _ = self.upsert_queue(q2);
            }
        }
    }

    /// "When everything is done" (#467): sleep, hibernate, shut down or exit once, after the
    /// downloads that are running and waiting now. `None` turns it off. Never stored: Prism
    /// starts without it.
    pub fn set_when_done(&self, action: PostAction) {
        let action = match action {
            PostAction::Exit | PostAction::Sleep | PostAction::Hibernate | PostAction::Shutdown => {
                action
            }
            _ => PostAction::None,
        };
        *self.0.when_done.lock() = WhenDone {
            action: action.clone(),
            finished: false,
        };
        self.emit(CoreEvent::WhenDoneChanged(action));
    }

    pub fn when_done(&self) -> PostAction {
        self.0.when_done.lock().action.clone()
    }

    /// A download ended while "When everything is done" waits. Only finishing (or failing) counts:
    /// pausing the last one by hand must not shut the computer down.
    pub(crate) fn note_ended(&self, finished: bool) {
        let mut w = self.0.when_done.lock();
        if w.action != PostAction::None {
            w.finished = finished;
            // The loop may have gone to rest.
            self.0.wake.queues.notify_one();
        }
    }

    fn check_all_done(&self) {
        {
            let w = self.0.when_done.lock();
            if w.action == PostAction::None || !w.finished {
                return;
            }
        }
        let busy = {
            let st = self.0.state.lock();
            !st.jobs.is_empty()
                || !st.starting.is_empty()
                || st.items.values().any(|i| {
                    !i.trashed
                        && (i.status.is_active()
                            || i.status == Status::Queued
                            || super::extract::is_extracting(i))
                })
        };
        if busy || self.0.media.is_running() {
            return;
        }
        let action = std::mem::take(&mut *self.0.when_done.lock()).action;
        tracing::info!(
            ?action,
            "everything is done: running the action that was asked for"
        );
        self.emit(CoreEvent::WhenDoneChanged(PostAction::None));
        // One countdown at a time: a queue's own action may have just started one.
        self.cancel_post_action();
        self.run_post_action(action);
    }

    /// Run a post-queue action. Power actions wait for a grace period the user can cancel.
    pub fn run_post_action(&self, action: PostAction) {
        let _rt = self.enter();
        match action {
            PostAction::None => {}
            PostAction::Sound => self.emit(CoreEvent::PlaySound {
                kind: "queue".into(),
            }),
            PostAction::Command(cmd) => {
                if let Err(e) = platform::run_shell(&cmd) {
                    tracing::warn!("post action command failed: {e}");
                }
            }
            PostAction::Exit => self.emit(CoreEvent::ExitRequested),
            power => {
                let token = tokio_util::sync::CancellationToken::new();
                {
                    // The banner shows one countdown. Replace its timer and publish the
                    // new action together so Cancel always targets the visible countdown.
                    let mut pending = self.0.post_action_cancel.lock();
                    if let Some(previous) = pending.replace(token.clone()) {
                        previous.cancel();
                    }
                    self.emit(CoreEvent::PostActionPending {
                        action: power.clone(),
                        seconds: POST_ACTION_GRACE_SECS,
                    });
                }
                let core = self.clone();
                tokio::spawn(async move {
                    tokio::select! {
                        _ = token.cancelled() => tracing::info!("post action cancelled"),
                        _ = tokio::time::sleep(Duration::from_secs(POST_ACTION_GRACE_SECS as u64)) => {
                            core.checkpoint().await;
                            {
                                // Cancel or another countdown may have arrived during checkpoint.
                                let mut pending = core.0.post_action_cancel.lock();
                                if token.is_cancelled() {
                                    return;
                                }
                                pending.take();
                            }
                            let a = match power {
                                PostAction::Sleep => PowerAction::Sleep,
                                PostAction::Hibernate => PowerAction::Hibernate,
                                PostAction::Shutdown => PowerAction::Shutdown,
                                _ => PowerAction::Lock,
                            };
                            #[cfg(test)]
                            core.0.power_requests.lock().push(a);
                            #[cfg(not(test))]
                            if let Err(e) = platform::power(a) {
                                tracing::error!("power action failed: {e}");
                            }
                        }
                    }
                });
            }
        }
    }

    pub fn cancel_post_action(&self) {
        if let Some(t) = self.0.post_action_cancel.lock().take() {
            t.cancel();
        }
    }

    /// Next scheduled start of each queue (for the scheduler UI) and OS wake timers.
    pub fn next_schedule_runs(&self) -> Vec<(String, Option<String>)> {
        let now = chrono::Local::now().naive_local();
        self.queues()
            .iter()
            .map(|q| {
                (
                    q.id.clone(),
                    scheduler::next_start(&q.schedule, now)
                        .map(|t| t.format("%Y-%m-%d %H:%M").to_string()),
                )
            })
            .collect()
    }

    /// Register OS wake timers for schedules that ask for it.
    pub fn arm_wake_timers(&self) {
        let now = chrono::Local::now();
        for q in self
            .queues()
            .iter()
            .filter(|q| q.schedule.enabled && q.schedule.wake)
        {
            if let Some(next) = scheduler::next_start(&q.schedule, now.naive_local())
                && let Some(local) = next.and_local_timezone(chrono::Local).single()
            {
                let _ = platform::schedule_wake(local.timestamp() - 30);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manager::{CoreOptions, Network, NewItem, StartMode};
    use prism_testserver::{ServerConfig, TestServer};
    use std::path::Path;
    use tokio::sync::broadcast;

    async fn core_in(dir: &Path) -> Core {
        Core::start(CoreOptions {
            data_dir: dir.join("data"),
            ipc: false,
            clipboard: false,
        })
        .await
        .unwrap()
    }

    /// The "main" queue starting `seconds` from now.
    fn main_at(core: &Core, seconds: i64) -> Queue {
        let at = chrono::Local::now().naive_local() + chrono::Duration::seconds(seconds);
        let mut q = core.queues().into_iter().find(|q| q.id == "main").unwrap();
        q.schedule.enabled = true;
        q.schedule.start_time = Some(at.format("%H:%M:%S").to_string());
        q
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn with_nothing_to_do_the_queues_rest_until_a_schedule_is_due() {
        let tmp = tempfile::tempdir().unwrap();
        let core = core_in(tmp.path()).await;
        let waiting = core
            .add_items(
                vec![NewItem {
                    // Nobody is there: it fails as soon as it starts.
                    url: "http://127.0.0.1:9/a.bin".into(),
                    ..Default::default()
                }],
                StartMode::Queue("main".into()),
            )
            .unwrap()
            .remove(0);
        let day = Some(Duration::from_secs(24 * 3600));
        assert_eq!(core.queue_rest(), day);
        // One due in a while: the clock is looked at now and then, as it can be changed.
        core.upsert_queue(main_at(&core, 600)).unwrap();
        assert_eq!(core.queue_rest(), Some(LOOK_AT_THE_CLOCK));
        // The loop has gone to sleep. A time that has just passed is for tomorrow.
        tokio::time::sleep(Duration::from_millis(1500)).await;
        core.upsert_queue(main_at(&core, -1)).unwrap();
        tokio::time::sleep(Duration::from_millis(1500)).await;
        assert_eq!(core.item(&waiting.id).unwrap().last_try_at, None);
        // One due in a moment starts on time, although nothing ran until now.
        let begun = std::time::Instant::now();
        core.upsert_queue(main_at(&core, 2)).unwrap();
        while core.item(&waiting.id).unwrap().last_try_at.is_none() {
            assert!(
                begun.elapsed() < Duration::from_secs(5),
                "the schedule slept"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(begun.elapsed() > Duration::from_millis(900));
        core.shutdown().await;
    }

    // Two queues finish ten seconds apart. Run past both deadlines on Tokio's virtual clock.
    async fn overlapping_countdowns(cancel: bool) -> Vec<PowerAction> {
        let tmp = tempfile::tempdir().unwrap();
        let core = core_in(tmp.path()).await;
        core.run_post_action(PostAction::Shutdown);
        tokio::time::sleep(Duration::from_secs(10)).await;
        core.run_post_action(PostAction::Sleep);
        tokio::time::sleep(Duration::from_secs(5)).await;
        if cancel {
            core.cancel_post_action();
        }
        tokio::time::sleep(Duration::from_secs(u64::from(POST_ACTION_GRACE_SECS) + 1)).await;
        core.0.power_requests.lock().clone()
    }

    #[tokio::test(start_paused = true)]
    async fn overlapping_countdowns_cancel_prevents_both_power_requests() {
        assert_eq!(
            overlapping_countdowns(true).await,
            Vec::<PowerAction>::new()
        );
    }

    #[tokio::test(start_paused = true)]
    async fn overlapping_countdowns_only_run_the_visible_action() {
        assert_eq!(overlapping_countdowns(false).await, [PowerAction::Sleep]);
    }

    /// The "main" queue running, with a schedule whose stop time passed 10 s ago and whose
    /// finish action is the queue sound (so a failure only plays a sound).
    fn running_past_its_stop_time(core: &Core) {
        let now = chrono::Local::now().naive_local();
        let mut st = core.0.state.lock();
        st.last_schedule_tick = now - chrono::Duration::seconds(30);
        let q = st.queues.iter_mut().find(|q| q.id == "main").unwrap();
        q.running = true;
        q.schedule.enabled = true;
        q.schedule.stop_time = Some(
            (now - chrono::Duration::seconds(10))
                .format("%H:%M:%S")
                .to_string(),
        );
        q.schedule.on_complete = PostAction::Sound;
    }

    async fn finish_action_ran(rx: &mut broadcast::Receiver<CoreEvent>, secs: u64) -> bool {
        tokio::time::timeout(Duration::from_secs(secs), async {
            loop {
                match rx.recv().await {
                    Ok(CoreEvent::PlaySound { kind }) if kind == "queue" => return true,
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(_) => return false,
                }
            }
        })
        .await
        .unwrap_or(false)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_stop_time_runs_the_finish_action() {
        // #119: a queue stopped by its stop time never shut the computer down.
        let tmp = tempfile::tempdir().unwrap();
        let core = core_in(tmp.path()).await;
        let mut rx = core.subscribe();
        running_past_its_stop_time(&core);
        core.queue_tick();
        assert!(
            finish_action_ran(&mut rx, 30).await,
            "the finish action ran"
        );
        let main = core.queues().into_iter().find(|q| q.id == "main").unwrap();
        assert!(!main.running, "the stop time stopped the queue");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn stopping_a_queue_by_hand_runs_no_finish_action() {
        let tmp = tempfile::tempdir().unwrap();
        let core = core_in(tmp.path()).await;
        {
            let mut st = core.0.state.lock();
            let q = st.queues.iter_mut().find(|q| q.id == "main").unwrap();
            q.running = true;
            q.schedule.enabled = true;
            q.schedule.on_complete = PostAction::Sound;
        }
        let mut rx = core.subscribe();
        core.stop_queue("main");
        core.queue_tick();
        assert!(!finish_action_ran(&mut rx, 3).await, "no finish action");
    }

    /// The system ended the app before the queue's time, and it is opened a while after that.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_phone_catches_up_with_a_schedule() {
        let tmp = tempfile::tempdir().unwrap();
        let options = || CoreOptions {
            data_dir: tmp.path().join("data"),
            ipc: false,
            clipboard: false,
        };
        let running = |core: &Core| {
            let mut queues = core.queues().into_iter();
            queues.find(|q| q.id == "main").unwrap().running
        };
        // The app's own clock may look first; its queue starts or stops a moment later.
        let becomes = async |core: &Core, wanted: bool| {
            for _ in 0..500 {
                if running(core) == wanted {
                    return true;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            false
        };
        // Something to download, so a started queue isn't over at once.
        let core = Core::start_expecting(options(), HashSet::new()).await;
        let core = core.unwrap();
        core.expect_the_connection();
        core.set_network(Network {
            online: false,
            metered: false,
        });
        let new = NewItem {
            url: "https://example.com/file.bin".into(),
            ..Default::default()
        };
        (core.add_items(vec![new], StartMode::Later)).unwrap();
        let id = core.bootstrap_items()[0].id.clone();
        core.assign_to_queue(&[id], Some("main".into()));
        let mut q = main_at(&core, -600);
        core.upsert_queue(q.clone()).unwrap();
        core.queue_tick();
        assert!(!running(&core), "today's time was over when it was set");
        core.shutdown().await;
        drop(core);
        let slept = |minutes: i64| {
            let at = chrono::Local::now().naive_local() - chrono::Duration::minutes(minutes);
            let db = crate::db::Db::open(&tmp.path().join("data").join("prism.db")).unwrap();
            db.set_setting(LOOKED, &at.format(LOOK).to_string())
                .unwrap();
        };
        // Neither does a computer that was off.
        slept(20);
        let pc = Core::start(options()).await.unwrap();
        pc.queue_tick();
        assert!(!running(&pc));
        pc.shutdown().await;
        drop(pc);

        slept(20);
        let core = Core::start_expecting(options(), HashSet::new()).await;
        let core = core.unwrap();
        core.queue_tick();
        assert!(
            becomes(&core, true).await,
            "it is ten minutes late and starts"
        );
        core.stop_queue("main");
        core.shutdown().await;
        drop(core);
        // Stopped by hand, it isn't started by the same moment again.
        let core = Core::start_expecting(options(), HashSet::new()).await;
        let core = core.unwrap();
        core.queue_tick();
        assert!(!running(&core));
        // It runs, and its end comes while the app is gone.
        core.start_queue("main");
        q = core.queues().into_iter().find(|q| q.id == "main").unwrap();
        let end = chrono::Local::now().naive_local() - chrono::Duration::minutes(5);
        q.schedule.stop_time = Some(end.format("%H:%M:%S").to_string());
        core.upsert_queue(q).unwrap();
        core.queue_tick();
        assert!(running(&core), "that end was over when it was set");
        core.shutdown().await;
        drop(core);
        slept(8);
        let core = Core::start_expecting(options(), HashSet::new()).await;
        let core = core.unwrap();
        core.queue_tick();
        assert!(becomes(&core, false).await, "it goes on over its end");
        core.shutdown().await;
    }

    /// A queue that only links nobody has read yet go into, on a phone without a connection.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_queue_waits_for_what_is_on_its_way() {
        let tmp = tempfile::tempdir().unwrap();
        let running = |core: &Core| {
            let mut queues = core.queues().into_iter();
            queues.find(|q| q.id == "main").unwrap().running
        };
        let to_main = || HashSet::from(["main".to_string()]);
        let core = core_in(tmp.path()).await;
        core.expect_in_queues(to_main());
        let mut news = core.subscribe();
        let mut finished = || {
            std::iter::from_fn(|| news.try_recv().ok())
                .any(|e| matches!(e, CoreEvent::QueueFinished { .. }))
        };
        // By hand it's the same.
        core.upsert_queue(main_at(&core, 1)).unwrap();
        let begun = std::time::Instant::now();
        while !running(&core) {
            assert!(begun.elapsed() < Duration::from_secs(5), "it doesn't run");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        core.queue_tick();
        assert!(running(&core) && !finished());
        assert!(core.queue_rest().is_some(), "it keeps the phone awake");
        core.shutdown().await;
        drop(core);
        // The app is started again.
        let options = CoreOptions {
            data_dir: tmp.path().join("data"),
            ipc: false,
            clipboard: false,
        };
        let core = Core::start_expecting(options, to_main()).await.unwrap();
        core.queue_tick();
        assert!(running(&core));
        // What came of the link has its turn there.
        let new = NewItem {
            url: "https://example.com/file.bin".into(),
            ..Default::default()
        };
        core.expect_the_connection();
        core.set_network(Network {
            online: false,
            metered: false,
        });
        let added = core.add_items(vec![new], StartMode::Queue("main".into()));
        let id = added.unwrap().remove(0).id;
        core.expect_in_queues(HashSet::new());
        core.queue_tick();
        assert!(running(&core));
        assert_eq!(core.item(&id).unwrap().status, Status::Queued);
        // And without it the queue is over, as any other.
        core.delete_items(&[id], false, true).await.unwrap();
        core.queue_tick();
        assert!(!running(&core));
        core.shutdown().await;
    }

    /// A queue that was running when the app was killed, after a restart.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_queue_left_running_ends_like_any_other() {
        let tmp = tempfile::tempdir().unwrap();
        let running = |core: &Core| {
            let mut queues = core.queues().into_iter();
            queues.find(|q| q.id == "main").unwrap().running
        };
        let run = |core: &Core| {
            let mut st = core.0.state.lock();
            let q = st.queues.iter_mut().find(|q| q.id == "main").unwrap();
            q.running = true;
            q.schedule.on_complete = PostAction::Sound;
            drop(st);
            core.save_queues();
        };
        // Nothing of it is left: it doesn't run, and its schedule can start it again.
        let core = core_in(tmp.path()).await;
        run(&core);
        core.shutdown().await;
        drop(core);
        let core = core_in(tmp.path()).await;
        assert!(!running(&core));
        // Something waits: it goes on, and ends with its finish action.
        let server = TestServer::start(ServerConfig::default()).await.unwrap();
        let network = |online| Network {
            online,
            metered: false,
        };
        core.set_network(network(false));
        let new = NewItem {
            // Not there: it fails as soon as it starts.
            url: server.url("/blob/none.bin"),
            ..Default::default()
        };
        core.add_items(vec![new], StartMode::Queue("main".into()))
            .unwrap();
        core.start_queue("main");
        core.0.db.checkpoint();
        let killed = tmp.path().join("killed/data");
        std::fs::create_dir_all(&killed).unwrap();
        for e in std::fs::read_dir(tmp.path().join("data"))
            .unwrap()
            .flatten()
        {
            if e.file_type().unwrap().is_file() {
                std::fs::copy(e.path(), killed.join(e.file_name())).unwrap();
            }
        }
        core.shutdown().await;
        let core = core_in(&tmp.path().join("killed")).await;
        let mut rx = core.subscribe();
        assert!(running(&core));
        core.set_network(network(true));
        assert!(finish_action_ran(&mut rx, 30).await, "it never ended");
        assert!(!running(&core));
        core.shutdown().await;
    }
}
