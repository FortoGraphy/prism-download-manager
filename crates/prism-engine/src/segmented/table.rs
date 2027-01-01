//! The segment table: dynamic work-stealing segmentation of one file.
//!
//! The file `[0, total)` is always partitioned into segments `[start, end)`. Each segment has
//! a receive frontier `pos` (bytes `[start, pos)` were received and handed to the writer) and a
//! durable frontier `written` (bytes `[start, written)` were written to the OS by the writer).
//!
//! * An idle worker first takes an unowned unfinished segment; otherwise it **splits** the
//!   owned segment with the largest remainder (if at least `2 * min_split` remains) at its
//!   4 KiB-aligned midpoint — or, if the victim's current bounded request reaches beyond the
//!   midpoint, at the end of that request, so the victim's socket survives. The victim's `end`
//!   shrinks; it notices on its next chunk.
//! * When nothing can be split, an idle worker may **race** a slow tail segment: it downloads
//!   the same bytes from the current frontier. Both participants write identical bytes to the
//!   same offsets, the frontier is the maximum of both, and whoever reaches `end` first
//!   finishes the segment; the other stops at its next chunk.
//!
//! A single mutex protects the table. It is taken once per received network chunk (tens of
//! kilobytes), which is negligible next to the copy and syscall costs of the data itself, and
//! it keeps every invariant trivially consistent (splits, races, flush accounting, snapshots).

use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use crate::progress::{SegmentStatus, SegmentView};
use crate::resume::SegmentState;
use crate::speed::SpeedMeter;

/// Identifies a worker (connection) of one download.
pub(crate) type WorkerId = u32;

/// Split points are aligned to this many bytes.
pub(crate) const SPLIT_ALIGN: u64 = 4096;

/// A segment is raced only after its speed was measured this many times (2 s) with its owner. A
/// new one has no speed yet, and would pass for the slowest of all.
const RACE_AFTER_TICKS: u32 = 8;

/// After a failed write or sync, what a segment got in this many syncs before isn't believed
/// either (see [`SegmentTable::lost`]) ...
const DOUBTED_SYNCS: usize = 5;

/// ... up to this much of it: a drive can lose a whole request without telling, 256 pages. That is
/// a mebibyte, four where a page has 16 KiB.
const DOUBTED_BYTES: u64 = 4 << 20;

/// On a disk known to lose bytes that way nothing of this many syncs is believed. Measured on
/// Android 16 with a disk that was full again and again: of 346 lost ranges 345 began after the
/// sync before the last one, up to 3.4 MiB before the end, and one a sync earlier.
const LYING_SYNCS: usize = 2;

/// End marker of a segment whose size is unknown (no `Content-Length`).
pub(crate) const UNKNOWN_END: u64 = u64::MAX;

#[derive(Debug)]
struct Seg {
    start: u64,
    pos: u64,
    end: u64,
    /// End of the owner's current request (split hint), 0 = none.
    req_end: u64,
    written: u64,
    /// A flushed range beyond `written` (from a race participant), merged once contiguous.
    extra: Option<(u64, u64)>,
    owner: Option<WorkerId>,
    racer: Option<WorkerId>,
    retrying: bool,
    failed: bool,
    received: u64,
    meter: SpeedMeter,
    peak_rate: u64,
    /// How many times the speed was measured since the owner got it.
    ticks: u32,
}

impl Seg {
    fn new(start: u64, pos: u64, end: u64) -> Self {
        Seg {
            start,
            pos,
            end,
            req_end: 0,
            written: pos,
            extra: None,
            owner: None,
            racer: None,
            retrying: false,
            failed: false,
            received: 0,
            meter: SpeedMeter::default(),
            peak_rate: 0,
            ticks: 0,
        }
    }

    fn remaining(&self) -> u64 {
        self.end.saturating_sub(self.pos)
    }

    fn done(&self) -> bool {
        self.pos >= self.end
    }
}

/// A unit of work handed to a worker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Assignment {
    /// Segment index (stable for the lifetime of the table).
    pub seg: usize,
    /// Where the worker starts receiving.
    pub cursor: u64,
    /// `true` if this is a duplicate race on a slow tail.
    pub race: bool,
}

/// How an assignment was obtained (for events).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AcquireKind {
    /// An unowned segment (initial or released).
    Unowned,
    /// A new piece `[at, end)` split from another segment.
    Split { at: u64, end: u64 },
    /// A race on `[cursor, end)`.
    Race { end: u64 },
}

/// Result of [`SegmentTable::advance`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Advance {
    /// Bytes of the chunk (from its start) that belong to the segment and must be written.
    pub accept: u64,
    /// New bytes credited to the download (0 when a race partner was ahead).
    pub progressed: u64,
    /// The worker must stop this assignment after writing `accept` bytes.
    pub stop: bool,
}

struct Inner {
    segs: Vec<Seg>,
    total: Option<u64>,
    min_split: u64,
    splittable: bool,
    /// The states as of the last syncs that succeeded and had something new, the newest at the
    /// end. After a failed write or sync they tell what can be believed (see
    /// [`SegmentTable::lost`]). Never empty: it begins with where the download did.
    synced: VecDeque<Vec<SegmentState>>,
    /// A write or a sync failed, and how many of the last syncs are not believed at all.
    lost: Option<usize>,
}

impl Inner {
    /// What is on the disk for sure after a failure.
    fn believed(&self) -> Vec<SegmentState> {
        let (Some(first), Some(last)) = (self.synced.front(), self.synced.back()) else {
            return Vec::new();
        };
        let lying = self.lost.unwrap_or(0) + 1;
        let honest = &self.synced[self.synced.len().saturating_sub(lying)];
        let sure = |s: &SegmentState| {
            // A segment made since then began with nothing.
            let in_state = |state: &[SegmentState]| {
                let old = state.iter().find(|o| o.start == s.start);
                old.map_or(s.start, |o| o.pos)
            };
            let pos = in_state(first).max(s.pos.saturating_sub(DOUBTED_BYTES));
            let pos = pos.min(in_state(honest)).min(s.pos);
            SegmentState { pos, ..*s }
        };
        last.iter().map(sure).collect()
    }
}

/// Thread-safe segment table of one download.
pub(crate) struct SegmentTable {
    inner: Mutex<Inner>,
    downloaded: AtomicU64,
}

fn align_down(v: u64) -> u64 {
    v / SPLIT_ALIGN * SPLIT_ALIGN
}

fn align_up(v: u64) -> u64 {
    // Saturates within 4 KiB of `u64::MAX` instead of overflowing: a split hint that high lies
    // past every segment end, so the split falls back to the midpoint.
    v.div_ceil(SPLIT_ALIGN).saturating_mul(SPLIT_ALIGN)
}

/// Seconds needed to transfer `bytes` at `rate` (rate 0 = effectively infinite time).
fn eta_secs(bytes: u64, rate: u64) -> f64 {
    if rate == 0 {
        f64::INFINITY
    } else {
        bytes as f64 / rate as f64
    }
}

impl SegmentTable {
    /// A fresh table: one unowned segment covering the file. `total = None` means unknown size
    /// (single stream until EOF). `splittable = false` disables splitting and racing.
    pub(crate) fn new(total: Option<u64>, min_split: u64, splittable: bool) -> Self {
        let end = total.unwrap_or(UNKNOWN_END);
        Self {
            inner: Mutex::new(Inner {
                segs: vec![Seg::new(0, 0, end)],
                total,
                min_split: min_split.max(SPLIT_ALIGN),
                splittable: splittable && total.is_some(),
                synced: VecDeque::from([vec![SegmentState {
                    start: 0,
                    pos: 0,
                    end,
                }]]),
                lost: None,
            }),
            downloaded: AtomicU64::new(0),
        }
    }

    /// Rebuilds a table from persisted segments (already validated to partition the file).
    pub(crate) fn from_states(states: &[SegmentState], total: u64, min_split: u64) -> Self {
        let mut sorted = states.to_vec();
        sorted.sort_by_key(|s| s.start);
        let segs: Vec<Seg> = sorted
            .iter()
            .map(|s| Seg::new(s.start, s.pos, s.end))
            .collect();
        let downloaded = segs.iter().map(|s| s.pos - s.start).sum();
        Self {
            inner: Mutex::new(Inner {
                segs,
                total: Some(total),
                min_split: min_split.max(SPLIT_ALIGN),
                splittable: true,
                // What a resume starts from was synced before it was saved.
                synced: VecDeque::from([sorted]),
                lost: None,
            }),
            downloaded: AtomicU64::new(downloaded),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().expect("segment table lock poisoned")
    }

    /// Total size, if known.
    pub(crate) fn total(&self) -> Option<u64> {
        self.lock().total
    }

    /// Bytes received so far (unique bytes; races are not double counted).
    pub(crate) fn downloaded(&self) -> u64 {
        self.downloaded.load(Ordering::Relaxed)
    }

    /// `true` when every byte was received.
    pub(crate) fn all_done(&self) -> bool {
        self.lock().segs.iter().all(Seg::done)
    }

    /// Bytes not yet received (`None` when the size is unknown).
    pub(crate) fn remaining(&self) -> Option<u64> {
        let g = self.lock();
        g.total?;
        Some(g.segs.iter().map(Seg::remaining).sum())
    }

    /// Claims a specific unowned segment for `worker` (used for the first request on resume).
    pub(crate) fn claim(&self, seg: usize, worker: WorkerId) -> Option<Assignment> {
        let mut g = self.lock();
        let s = g.segs.get_mut(seg)?;
        if s.owner.is_some() || s.done() {
            return None;
        }
        s.owner = Some(worker);
        s.ticks = 0;
        s.failed = false;
        Some(Assignment {
            seg,
            cursor: s.pos,
            race: false,
        })
    }

    /// Index of the first unfinished segment by offset.
    pub(crate) fn first_pending(&self) -> Option<usize> {
        let g = self.lock();
        g.segs
            .iter()
            .enumerate()
            .filter(|(_, s)| !s.done())
            .min_by_key(|(_, s)| s.start)
            .map(|(i, _)| i)
    }

    /// `(start, pos, end)` of a segment.
    pub(crate) fn bounds(&self, seg: usize) -> (u64, u64, u64) {
        let g = self.lock();
        let s = &g.segs[seg];
        (s.start, s.pos, s.end)
    }

    /// Whether a new worker would find something to do (unowned work, a splittable segment,
    /// or — with `allow_race` — a slow tail worth racing).
    pub(crate) fn has_work(&self, allow_race: bool) -> bool {
        let g = self.lock();
        if g.segs.iter().any(|s| s.owner.is_none() && !s.done()) {
            return true;
        }
        if !g.splittable {
            return false;
        }
        if g.segs
            .iter()
            .any(|s| s.owner.is_some() && s.racer.is_none() && s.remaining() >= 2 * g.min_split)
        {
            return true;
        }
        allow_race && Self::race_candidate(&g).is_some()
    }

    /// Finds work for an idle `worker` (see the module docs for the policy).
    pub(crate) fn acquire(
        &self,
        worker: WorkerId,
        allow_race: bool,
    ) -> Option<(Assignment, AcquireKind)> {
        let mut g = self.lock();
        // 1. Unowned unfinished segment with the largest remainder.
        if let Some((i, _)) = g
            .segs
            .iter()
            .enumerate()
            .filter(|(_, s)| s.owner.is_none() && !s.done())
            .max_by_key(|(_, s)| s.remaining())
        {
            let s = &mut g.segs[i];
            s.owner = Some(worker);
            s.ticks = 0;
            s.failed = false;
            s.req_end = 0;
            return Some((
                Assignment {
                    seg: i,
                    cursor: s.pos,
                    race: false,
                },
                AcquireKind::Unowned,
            ));
        }
        if !g.splittable {
            return None;
        }
        // 2. Split the largest owned remainder.
        let min_split = g.min_split;
        if let Some((i, _)) = g
            .segs
            .iter()
            .enumerate()
            .filter(|(_, s)| {
                s.owner.is_some() && s.racer.is_none() && s.remaining() >= 2 * min_split
            })
            .max_by_key(|(_, s)| s.remaining())
        {
            let (pos, end, req_end) = {
                let s = &g.segs[i];
                (s.pos, s.end, s.req_end)
            };
            let mid = align_down(pos + (end - pos) / 2);
            let hint = align_up(req_end);
            // Prefer splitting behind the victim's in-flight request (keeps its socket alive).
            let at = if hint > mid && hint < end && end - hint >= min_split {
                hint
            } else {
                mid
            };
            if at > pos && at < end {
                g.segs[i].end = at;
                let mut piece = Seg::new(at, at, end);
                piece.owner = Some(worker);
                g.segs.push(piece);
                let idx = g.segs.len() - 1;
                return Some((
                    Assignment {
                        seg: idx,
                        cursor: at,
                        race: false,
                    },
                    AcquireKind::Split { at, end },
                ));
            }
        }
        // 3. Race a slow tail.
        if allow_race && let Some(i) = Self::race_candidate(&g) {
            let s = &mut g.segs[i];
            s.racer = Some(worker);
            let end = s.end;
            return Some((
                Assignment {
                    seg: i,
                    cursor: s.pos,
                    race: true,
                },
                AcquireKind::Race { end },
            ));
        }
        None
    }

    /// A segment whose estimated completion is far behind what a typical connection of this
    /// download would need: more than 3 s left and at least 4× slower than typical. Racing
    /// downloads the rest twice, so it takes more than a connection that only begins.
    fn race_candidate(g: &Inner) -> Option<usize> {
        let mut peaks: Vec<u64> = g
            .segs
            .iter()
            .map(|s| s.peak_rate)
            .filter(|r| *r > 0)
            .collect();
        if peaks.is_empty() {
            return None;
        }
        peaks.sort_unstable();
        let typical = peaks[peaks.len() / 2];
        g.segs
            .iter()
            .enumerate()
            .filter(|(_, s)| {
                s.owner.is_some() && s.racer.is_none() && !s.done() && s.end != UNKNOWN_END
            })
            .filter(|(_, s)| s.ticks >= RACE_AFTER_TICKS)
            .filter(|(_, s)| {
                let own = eta_secs(s.remaining(), s.meter.rate());
                own > 3.0 && own > 4.0 * eta_secs(s.remaining(), typical)
            })
            .max_by(|(_, a), (_, b)| {
                eta_secs(a.remaining(), a.meter.rate())
                    .total_cmp(&eta_secs(b.remaining(), b.meter.rate()))
            })
            .map(|(i, _)| i)
    }

    /// Records the end of the worker's current (bounded) request — the split hint.
    pub(crate) fn set_request_end(&self, seg: usize, worker: WorkerId, req_end: u64) {
        let mut g = self.lock();
        let s = &mut g.segs[seg];
        if s.owner == Some(worker) {
            s.req_end = req_end;
        }
    }

    /// Current end of a segment (may have shrunk because of a split).
    pub(crate) fn end_of(&self, seg: usize) -> u64 {
        self.lock().segs[seg].end
    }

    /// Accounts `n` received bytes that start at `cursor` for `worker`.
    pub(crate) fn advance(&self, seg: usize, worker: WorkerId, cursor: u64, n: u64) -> Advance {
        let mut g = self.lock();
        let s = &mut g.segs[seg];
        let participant = s.owner == Some(worker) || s.racer == Some(worker);
        if !participant || s.done() || cursor >= s.end {
            return Advance {
                accept: 0,
                progressed: 0,
                stop: true,
            };
        }
        let accept = n.min(s.end - cursor);
        let new = cursor + accept;
        let progressed = new.saturating_sub(s.pos);
        if progressed > 0 {
            s.pos = new;
            s.received += progressed;
        }
        let done = s.done();
        if done {
            s.owner = None;
            s.racer = None;
            s.retrying = false;
        }
        let stop = done || new >= s.end;
        drop(g);
        if progressed > 0 {
            self.downloaded.fetch_add(progressed, Ordering::Relaxed);
        }
        Advance {
            accept,
            progressed,
            stop,
        }
    }

    /// Marks the end of an unknown-size stream: the segment ends at its frontier.
    pub(crate) fn complete_unknown(&self, seg: usize) -> u64 {
        let mut g = self.lock();
        let s = &mut g.segs[seg];
        s.end = s.pos;
        s.owner = None;
        let size = s.pos;
        g.total = Some(size);
        size
    }

    /// Resets a single-stream (non-resumable) download to zero before restarting it. The
    /// caller must have flushed the writer first.
    pub(crate) fn reset_single(&self) {
        let mut g = self.lock();
        for s in g.segs.iter_mut() {
            s.pos = s.start;
            s.written = s.start;
            s.extra = None;
        }
        for s in g.synced.iter_mut().flatten() {
            s.pos = s.start;
        }
        drop(g);
        self.downloaded.store(0, Ordering::Relaxed);
    }

    /// Gives an assignment back (error, pause, retirement). A racer is promoted to owner.
    pub(crate) fn release(&self, seg: usize, worker: WorkerId, failed: bool) {
        let mut g = self.lock();
        let s = &mut g.segs[seg];
        if s.owner == Some(worker) {
            s.owner = s.racer.take();
            s.req_end = 0;
            s.retrying = false;
            s.failed = failed && s.owner.is_none() && !s.done();
        } else if s.racer == Some(worker) {
            s.racer = None;
        }
    }

    /// Flags a segment as waiting for a retry (for snapshots).
    pub(crate) fn set_retrying(&self, seg: usize, retrying: bool) {
        self.lock().segs[seg].retrying = retrying;
    }

    /// Called by the writer after `[offset, offset + len)` of `seg` was written to the OS.
    pub(crate) fn on_flushed(&self, seg: usize, offset: u64, len: u64) {
        let mut g = self.lock();
        let s = &mut g.segs[seg];
        let end = offset + len;
        if offset <= s.written {
            s.written = s.written.max(end);
        } else {
            // Not contiguous yet (race partner ahead): remember it, merging overlaps.
            s.extra = match s.extra {
                Some((a, b)) if offset <= b && end >= a => Some((a.min(offset), b.max(end))),
                Some((a, b)) if a < offset => Some((a, b)), // keep the lower one
                _ => Some((offset, end)),
            };
        }
        if let Some((a, b)) = s.extra
            && a <= s.written
        {
            s.written = s.written.max(b);
            s.extra = None;
        }
        // Never claim beyond the (possibly shrunk) segment end.
        s.written = s.written.min(s.end.max(s.start));
    }

    /// Called by the writer after a successful sync, with the states captured just after it.
    pub(crate) fn on_synced(&self, states: &[SegmentState]) {
        let synced = &mut self.lock().synced;
        if synced.back().is_some_and(|last| last == states) {
            return;
        }
        synced.push_back(states.to_vec());
        if synced.len() > DOUBTED_SYNCS + 1 {
            synced.pop_front();
        }
    }

    /// A write or a sync failed. The system may take bytes and lose them later (a full disk under
    /// a network or FUSE drive, such as the shared storage of a phone), and tells it only once.
    /// From here [`SegmentTable::durable_states`] claims only what was synced, so a resume
    /// downloads the rest again instead of leaving zeros in the file. And not all of that: the
    /// last syncs may have said it although the bytes were lost (see [`super::disk`]), so it goes
    /// back before them. A little downloaded twice is nothing next to a damaged file.
    pub(crate) fn lost(&self, lying_disk: bool) {
        let doubted = if lying_disk { LYING_SYNCS } else { 0 };
        self.lock().lost.get_or_insert(doubted);
    }

    /// Durable segment states (`pos` = written frontier), sorted by start.
    pub(crate) fn durable_states(&self) -> Vec<SegmentState> {
        let g = self.lock();
        if g.lost.is_some() {
            return g.believed();
        }
        let mut v: Vec<SegmentState> = g
            .segs
            .iter()
            .map(|s| SegmentState {
                start: s.start,
                pos: s.written.min(s.end).max(s.start),
                end: s.end,
            })
            .collect();
        v.sort_by_key(|s| s.start);
        v
    }

    /// Updates speed meters; call periodically.
    pub(crate) fn tick(&self, now: Instant) {
        let mut g = self.lock();
        for s in g.segs.iter_mut() {
            let r = s.meter.update(s.received, now);
            s.peak_rate = s.peak_rate.max(r);
            s.ticks = s.ticks.saturating_add(1);
        }
    }

    /// The network changed: how fast the old one was says nothing about the new one. Next to
    /// Wi-Fi, every connection over mobile data would look slow and be raced.
    pub(crate) fn forget_speeds(&self) {
        let mut g = self.lock();
        for s in g.segs.iter_mut() {
            s.meter = SpeedMeter::default();
            s.peak_rate = 0;
            s.ticks = 0;
        }
    }

    /// Snapshot views, sorted by start.
    pub(crate) fn views(&self) -> Vec<SegmentView> {
        let g = self.lock();
        let mut v: Vec<SegmentView> = g
            .segs
            .iter()
            .map(|s| SegmentView {
                start: s.start,
                pos: s.pos,
                end: s.end,
                speed: if s.done() { 0 } else { s.meter.rate() },
                status: if s.done() {
                    SegmentStatus::Done
                } else if s.retrying {
                    SegmentStatus::Retrying
                } else if s.owner.is_some() {
                    SegmentStatus::Active
                } else if s.failed {
                    SegmentStatus::Failed
                } else {
                    SegmentStatus::Idle
                },
            })
            .collect();
        v.sort_by_key(|s| s.start);
        v
    }

    #[cfg(test)]
    pub(crate) fn set_rate_for_test(&self, seg: usize, rate: u64, peak: u64) {
        let mut g = self.lock();
        let s = &mut g.segs[seg];
        // Feed the meter twice so `rate()` reflects the given value.
        let t0 = Instant::now();
        s.meter.reset(0, t0);
        s.meter.update(rate, t0 + std::time::Duration::from_secs(1));
        s.peak_rate = peak;
        s.ticks = RACE_AFTER_TICKS;
    }
}

// Proofs for Kani (`cargo kani -p prism-engine`). Each harness starts from any valid table and
// applies one operation: an invariant every operation keeps holds after any number of them, so
// this covers whole downloads without simulating them.
#[cfg(kani)]
mod proofs {
    use super::*;

    const WORKERS: WorkerId = 2;
    /// Segments of the starting table; a split adds one.
    const SEGS: usize = 3;
    /// `acquire` scans the table and splits: it is checked on a smaller table to stay within
    /// a laptop's memory. The split itself only depends on the segment it cuts.
    const ACQUIRE_SEGS: usize = 1;

    /// One byte of the file chosen by Kani, and whether the writer has written it. What holds
    /// for an arbitrary byte holds for all of them.
    struct Probe {
        x: u64,
        written: bool,
    }

    impl Probe {
        fn within(&self, from: u64, to: u64) -> bool {
            from <= self.x && self.x < to
        }
    }

    /// Any table of `K` segments in a valid state, with a probe consistent with it: the
    /// segments partition `[0, total)`, `start <= written <= pos <= end`, a range flushed
    /// ahead of `written` lies within `(written, pos]`, a finished segment has no worker, an
    /// owner never races itself, and every byte below `written` or in that range was written.
    fn any_valid_table<const K: usize>() -> (SegmentTable, u64, Probe) {
        let total: u64 = kani::any_where(|t: &u64| *t > 0);
        let probe = Probe {
            x: kani::any(),
            written: kani::any(),
        };
        let mut segs = Vec::with_capacity(K + 1);
        let mut start = 0;
        let mut downloaded = 0;
        for i in 0..K {
            let end = if i + 1 == K {
                total
            } else {
                kani::any_where(|e: &u64| *e > start && *e < total)
            };
            let pos = kani::any_where(|p: &u64| *p >= start && *p <= end);
            let mut seg = Seg::new(start, pos, end);
            seg.written = kani::any_where(|w: &u64| *w >= start && *w <= pos);
            if kani::any() {
                let a = kani::any_where(|a: &u64| *a > seg.written && *a < pos);
                let b = kani::any_where(|b: &u64| *b > a && *b <= pos);
                seg.extra = Some((a, b));
                kani::assume(!probe.within(a, b) || probe.written);
            }
            kani::assume(!probe.within(start, seg.written) || probe.written);
            if !seg.done() && kani::any() {
                let owner = kani::any_where(|w: &WorkerId| *w < WORKERS);
                seg.owner = Some(owner);
                if kani::any() {
                    seg.racer = Some(kani::any_where(|w: &WorkerId| *w < WORKERS && *w != owner));
                }
            }
            // 0, or the end of the owner's request: within the segment when it was set, so at
            // most the file size even once a split has shrunk the segment.
            if kani::any() {
                seg.req_end = kani::any_where(|r: &u64| *r > start && *r <= total);
            }
            downloaded += pos - start;
            segs.push(seg);
            start = end;
        }
        let table = SegmentTable {
            inner: Mutex::new(Inner {
                segs,
                total: Some(total),
                min_split: SPLIT_ALIGN,
                splittable: true,
                synced: VecDeque::new(),
                lost: None,
            }),
            downloaded: AtomicU64::new(downloaded),
        };
        (table, total, probe)
    }

    /// The invariants of `any_valid_table`, plus the progress counter matching the frontiers.
    fn assert_valid(t: &SegmentTable, total: u64, probe: &Probe) {
        let g = t.lock();
        let mut covered = 0u64;
        let mut received = 0u64;
        for (i, s) in g.segs.iter().enumerate() {
            assert!(s.start <= s.written && s.written <= s.pos && s.pos <= s.end);
            assert!(s.end <= total);
            if let Some((a, b)) = s.extra {
                assert!(s.written < a && a < b && b <= s.pos);
                assert!(!probe.within(a, b) || probe.written);
            }
            assert!(
                !probe.within(s.start, s.written) || probe.written,
                "durable frontier covers an unwritten byte"
            );
            assert!(!s.done() || (s.owner.is_none() && s.racer.is_none()));
            assert!(s.racer.is_none() || s.racer != s.owner);
            for o in &g.segs[i + 1..] {
                assert!(s.end <= o.start || o.end <= s.start, "segments overlap");
            }
            covered += s.end - s.start;
            received += s.pos - s.start;
        }
        assert_eq!(covered, total, "segments leave a gap");
        assert_eq!(received, t.downloaded.load(Ordering::Relaxed));
    }

    /// A worker with no assignment in the table.
    fn idle_worker(t: &SegmentTable) -> WorkerId {
        let w = kani::any_where(|w: &WorkerId| *w < WORKERS);
        let g = t.lock();
        kani::assume(
            g.segs
                .iter()
                .all(|s| s.owner != Some(w) && s.racer != Some(w)),
        );
        w
    }

    /// A segment and one of the workers on it.
    fn busy_worker(t: &SegmentTable) -> (usize, WorkerId) {
        let g = t.lock();
        let seg = kani::any_where(|i: &usize| *i < g.segs.len());
        let w = kani::any_where(|w: &WorkerId| *w < WORKERS);
        kani::assume(g.segs[seg].owner == Some(w) || g.segs[seg].racer == Some(w));
        (seg, w)
    }

    /// Taking unowned work or splitting a segment.
    #[kani::proof]
    #[kani::unwind(5)]
    fn acquire_keeps_the_invariants() {
        let (t, total, probe) = any_valid_table::<ACQUIRE_SEGS>();
        let w = idle_worker(&t);
        let got = t.acquire(w, false);
        kani::cover!(
            matches!(got, Some((_, AcquireKind::Split { .. }))),
            "a segment is split"
        );
        assert_valid(&t, total, &probe);
    }

    /// A chunk received at the worker's cursor, which is never past the frontier.
    #[kani::proof]
    #[kani::unwind(5)]
    fn advance_keeps_the_invariants() {
        let (t, total, probe) = any_valid_table::<SEGS>();
        let (seg, w) = busy_worker(&t);
        let (start, pos, _) = t.bounds(seg);
        let cursor = kani::any_where(|c: &u64| *c >= start && *c <= pos);
        let adv = t.advance(seg, w, cursor, kani::any_where(|n: &u64| *n > 0));
        kani::cover!(
            adv.progressed > 0 && t.lock().segs[seg].done(),
            "a segment finishes"
        );
        assert_valid(&t, total, &probe);
    }

    /// The writer reporting a chunk it wrote: any chunk accepted for the segment, in any order.
    #[kani::proof]
    #[kani::unwind(5)]
    fn flush_keeps_the_invariants() {
        let (t, total, mut probe) = any_valid_table::<SEGS>();
        let seg = kani::any_where(|i: &usize| *i < SEGS);
        let (start, pos, _) = t.bounds(seg);
        let offset = kani::any_where(|o: &u64| *o >= start && *o < pos);
        let len = kani::any_where(|l: &u64| *l > 0 && *l <= pos - offset);
        probe.written |= probe.within(offset, offset + len);
        let before = t.lock().segs[seg].extra;
        t.on_flushed(seg, offset, len);
        let after = t.lock().segs[seg].extra;
        kani::cover!(
            before.is_none() && after.is_some(),
            "a chunk written ahead waits"
        );
        kani::cover!(
            before.is_some() && after.is_none(),
            "a waiting chunk is merged"
        );
        assert_valid(&t, total, &probe);
    }

    /// A worker giving its assignment back; a racer takes over.
    #[kani::proof]
    #[kani::unwind(5)]
    fn release_keeps_the_invariants() {
        let (t, total, probe) = any_valid_table::<SEGS>();
        let (seg, w) = busy_worker(&t);
        t.release(seg, w, kani::any());
        assert_valid(&t, total, &probe);
    }

    /// The checkpoint a resume starts from never claims a byte the writer has not written.
    #[kani::proof]
    #[kani::unwind(5)]
    fn resume_starts_from_written_bytes() {
        let (t, total, probe) = any_valid_table::<SEGS>();
        let resumed = SegmentTable::from_states(&t.durable_states(), total, SPLIT_ALIGN);
        assert_valid(&resumed, total, &probe);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1 << 20;

    fn check_partition(t: &SegmentTable, total: u64) {
        let states = t.durable_states();
        let mut expect = 0;
        for s in &states {
            assert_eq!(s.start, expect, "gap/overlap in {states:?}");
            assert!(s.start <= s.pos && s.pos <= s.end);
            expect = s.end;
        }
        assert_eq!(expect, total);
    }

    #[test]
    fn align_up_saturates_at_the_top() {
        assert_eq!(align_up(0), 0);
        assert_eq!(align_up(5000), 2 * SPLIT_ALIGN);
        assert_eq!(align_up(u64::MAX - 1), u64::MAX);
        assert_eq!(align_up(u64::MAX), u64::MAX);
    }

    #[test]
    fn splitting_invariants() {
        let total = 100 * MIB + 12345;
        let t = SegmentTable::new(Some(total), MIB, true);
        let (a0, k0) = t.acquire(0, false).unwrap();
        assert_eq!(k0, AcquireKind::Unowned);
        assert_eq!(a0.cursor, 0);
        // 31 more workers steal.
        for w in 1..32 {
            let (a, k) = t.acquire(w, false).unwrap();
            match k {
                AcquireKind::Split { at, end } => {
                    assert_eq!(at % SPLIT_ALIGN, 0, "aligned split");
                    assert!(end - at >= MIB, "min split respected");
                    assert_eq!(a.cursor, at);
                }
                other => panic!("expected split, got {other:?}"),
            }
            check_partition(&t, total);
        }
        // Every piece is still >= min split.
        for s in t.durable_states() {
            assert!(s.end - s.start >= MIB);
        }
    }

    #[test]
    fn no_split_below_twice_min() {
        let t = SegmentTable::new(Some(2 * MIB - 1), MIB, true);
        t.acquire(0, false).unwrap();
        assert!(t.acquire(1, false).is_none());
        assert!(!t.has_work(false));
        let t = SegmentTable::new(Some(2 * MIB), MIB, true);
        t.acquire(0, false).unwrap();
        assert!(t.has_work(false));
        let (_, k) = t.acquire(1, false).unwrap();
        assert_eq!(
            k,
            AcquireKind::Split {
                at: MIB,
                end: 2 * MIB
            }
        );
    }

    #[test]
    fn split_respects_in_flight_request() {
        let t = SegmentTable::new(Some(64 * MIB), MIB, true);
        let (a, _) = t.acquire(0, false).unwrap();
        // Victim requested the first 40 MiB: split behind it.
        t.set_request_end(a.seg, 0, 40 * MIB);
        let (_, k) = t.acquire(1, false).unwrap();
        assert_eq!(
            k,
            AcquireKind::Split {
                at: 40 * MIB,
                end: 64 * MIB
            }
        );
        // Request reaching (almost) the end: fall back to the midpoint.
        let t = SegmentTable::new(Some(64 * MIB), MIB, true);
        t.acquire(0, false).unwrap();
        t.set_request_end(0, 0, 64 * MIB - 4096);
        let (_, k) = t.acquire(1, false).unwrap();
        assert_eq!(
            k,
            AcquireKind::Split {
                at: 32 * MIB,
                end: 64 * MIB
            }
        );
    }

    #[test]
    fn advance_truncates_at_shrunk_end_and_counts_progress() {
        let t = SegmentTable::new(Some(8 * MIB), MIB, true);
        let (a, _) = t.acquire(0, false).unwrap();
        let adv = t.advance(a.seg, 0, 0, 1000);
        assert_eq!(
            adv,
            Advance {
                accept: 1000,
                progressed: 1000,
                stop: false
            }
        );
        let (b, k) = t.acquire(1, false).unwrap();
        let AcquireKind::Split { at, .. } = k else {
            panic!()
        };
        // Victim receives a chunk crossing the new end.
        let adv = t.advance(a.seg, 0, at - 10, 100);
        assert_eq!(adv.accept, 10);
        assert!(adv.stop);
        // Thief completes its piece.
        let adv = t.advance(b.seg, 1, at, 8 * MIB - at);
        assert!(adv.stop);
        assert_eq!(t.downloaded(), 1000 + (at - 1000) + (8 * MIB - at));
        assert!(t.all_done());
        check_partition(&t, 8 * MIB);
    }

    #[test]
    fn unowned_segments_are_taken_first_and_release_works() {
        let t = SegmentTable::new(Some(16 * MIB), MIB, true);
        let (a, _) = t.acquire(0, false).unwrap();
        t.advance(a.seg, 0, 0, MIB);
        t.release(a.seg, 0, true);
        assert_eq!(t.views()[0].status, SegmentStatus::Failed);
        let (b, k) = t.acquire(7, false).unwrap();
        assert_eq!(k, AcquireKind::Unowned);
        assert_eq!(b.cursor, MIB);
        // Non-owner cannot advance.
        assert!(t.advance(b.seg, 0, MIB, 10).stop);
    }

    #[test]
    fn race_on_slow_tail() {
        let t = SegmentTable::new(Some(3 * MIB / 2), MIB, true);
        let (a, _) = t.acquire(0, false).unwrap();
        t.advance(a.seg, 0, 0, 100 * 1024);
        // Not splittable (< 2 MiB). Fast typical peak, slow current rate.
        t.set_rate_for_test(a.seg, 10 * 1024, 10 * MIB);
        assert!(t.acquire(1, false).is_none());
        let (r, k) = t.acquire(1, true).unwrap();
        assert!(r.race);
        assert!(matches!(k, AcquireKind::Race { .. }));
        assert_eq!(r.cursor, 100 * 1024);
        // Racer runs ahead and finishes; owner's next chunk is told to stop.
        let rest = 3 * MIB / 2 - r.cursor;
        let adv = t.advance(r.seg, 1, r.cursor, rest);
        assert_eq!(adv.accept, rest);
        assert!(adv.stop);
        assert!(t.all_done());
        let adv = t.advance(a.seg, 0, 100 * 1024, 4096);
        assert_eq!(
            adv,
            Advance {
                accept: 0,
                progressed: 0,
                stop: true
            }
        );
        assert_eq!(t.downloaded(), 3 * MIB / 2);
    }

    /// A connection that only begins has no speed yet. That is not a slow one.
    #[test]
    fn a_new_connection_is_not_raced() {
        let half = 3 * MIB / 2;
        let states = [0, 1].map(|i| SegmentState {
            start: i * half,
            pos: i * half,
            end: (i + 1) * half,
        });
        let t = SegmentTable::from_states(&states, 2 * half, MIB);
        let t0 = Instant::now();
        let at = |n: u64| t0 + std::time::Duration::from_millis(250 * n);
        let (a, _) = t.acquire(0, true).unwrap();
        for n in 0..4 {
            t.advance(a.seg, 0, a.cursor + n * 50_000, 50_000);
            t.tick(at(n));
        }
        let (b, _) = t.acquire(1, true).unwrap();
        assert!(!t.has_work(true));
        assert!(t.acquire(2, true).is_none());
        // It still delivers nothing: now it is a slow one.
        for n in 4..4 + u64::from(RACE_AFTER_TICKS) {
            t.advance(a.seg, 0, a.cursor + n * 50_000, 50_000);
            t.tick(at(n));
        }
        assert!(t.has_work(true));
        let (r, _) = t.acquire(2, true).unwrap();
        assert!(r.race && r.seg == b.seg);
    }

    /// From fast Wi-Fi to slow mobile data: every connection is slower than it was, and none is
    /// slower than the others.
    #[test]
    fn a_slower_network_makes_no_connection_a_slow_one() {
        let t = SegmentTable::new(Some(3 * MIB / 2), MIB, true);
        let (a, _) = t.acquire(0, true).unwrap();
        let t0 = Instant::now();
        let mut cursor = 0;
        let mut run = |ticks: std::ops::Range<u64>, bytes: u64| {
            for n in ticks {
                t.advance(a.seg, 0, cursor, bytes);
                cursor += bytes;
                t.tick(t0 + std::time::Duration::from_millis(250 * n));
            }
        };
        run(0..8, 100_000);
        t.forget_speeds();
        run(8..60, 1_000);
        assert!(!t.has_work(true));
    }

    #[test]
    fn race_participant_behind_does_not_double_count() {
        let t = SegmentTable::new(Some(MIB), MIB, true);
        let (a, _) = t.acquire(0, false).unwrap();
        t.advance(a.seg, 0, 0, 200_000);
        t.set_rate_for_test(a.seg, 1000, 10 * MIB);
        let (r, _) = t.acquire(1, true).unwrap();
        // Owner continues ahead of the racer.
        t.advance(a.seg, 0, 200_000, 100_000);
        let adv = t.advance(r.seg, 1, r.cursor, 50_000);
        assert_eq!(adv.accept, 50_000);
        assert_eq!(adv.progressed, 0);
        assert_eq!(t.downloaded(), 300_000);
        // Owner fails: racer is promoted and keeps going.
        t.release(a.seg, 0, true);
        let adv = t.advance(r.seg, 1, 250_000, 100_000);
        assert_eq!(adv.progressed, 50_000);
        assert_eq!(t.downloaded(), 350_000);
    }

    #[test]
    fn flush_accounting_and_durable_states() {
        let t = SegmentTable::new(Some(4 * MIB), MIB, true);
        let (a, _) = t.acquire(0, false).unwrap();
        t.advance(a.seg, 0, 0, 300);
        t.on_flushed(a.seg, 0, 100);
        assert_eq!(t.durable_states()[0].pos, 100);
        // Out-of-order flush beyond the frontier is held back...
        t.on_flushed(a.seg, 200, 100);
        assert_eq!(t.durable_states()[0].pos, 100);
        // ...and merged once the gap is filled.
        t.on_flushed(a.seg, 100, 100);
        assert_eq!(t.durable_states()[0].pos, 300);
        assert_eq!(t.durable_states()[0].end, 4 * MIB);
    }

    #[test]
    fn unknown_size_single_stream() {
        let t = SegmentTable::new(None, MIB, true);
        assert!(t.remaining().is_none());
        let (a, _) = t.acquire(0, true).unwrap();
        assert!(
            t.acquire(1, true).is_none(),
            "unknown size is never split or raced"
        );
        let adv = t.advance(a.seg, 0, 0, 5000);
        assert!(!adv.stop);
        assert_eq!(t.complete_unknown(a.seg), 5000);
        assert_eq!(t.total(), Some(5000));
        assert!(t.all_done());
        t.reset_single();
        assert_eq!(t.downloaded(), 0);
    }

    #[test]
    fn resume_from_states() {
        let states = vec![
            SegmentState {
                start: 0,
                pos: MIB,
                end: MIB,
            },
            SegmentState {
                start: MIB,
                pos: MIB + 10,
                end: 3 * MIB,
            },
        ];
        let t = SegmentTable::from_states(&states, 3 * MIB, MIB);
        assert_eq!(t.downloaded(), MIB + 10);
        assert_eq!(t.first_pending(), Some(1));
        let a = t.claim(1, 0).unwrap();
        assert_eq!(a.cursor, MIB + 10);
        assert!(t.claim(1, 2).is_none());
        assert_eq!(t.durable_states(), states);
    }

    /// A full disk under the shared storage of a phone: the system took the bytes and lost them.
    #[test]
    fn after_a_lost_write_only_synced_bytes_count() {
        let write = |t: &SegmentTable, seg, from, len| {
            t.advance(seg, 0, from, len);
            t.on_flushed(seg, from, len);
        };
        let t = SegmentTable::new(Some(100 * MIB), MIB, true);
        let (a, _) = t.acquire(0, false).unwrap();
        for i in 0..20 {
            write(&t, a.seg, i * MIB, MIB);
            t.on_synced(&t.durable_states());
            // Nothing new came meanwhile: that makes the older ones no truer.
            t.on_synced(&t.durable_states());
        }
        write(&t, a.seg, 20 * MIB, 3 * MIB);
        assert_eq!(t.durable_states()[0].pos, 23 * MIB);
        t.lost(false);
        // Not what was never synced, and of the rest not what a drive can lose silently.
        assert_eq!(t.durable_states()[0].pos, 20 * MIB - DOUBTED_BYTES);

        // A disk that is known to lose bytes silently: nothing of the last two syncs either.
        let t = SegmentTable::new(Some(100 * MIB), MIB, true);
        let (a, _) = t.acquire(0, false).unwrap();
        for i in 0..8 {
            write(&t, a.seg, i * 10 * MIB, 10 * MIB);
            t.on_synced(&t.durable_states());
        }
        t.lost(true);
        assert_eq!(t.durable_states()[0].pos, 60 * MIB);

        // Slower ones go back by what they got in the last syncs, one that got nothing not at all.
        let states = [
            SegmentState {
                start: 0,
                pos: 40 * MIB,
                end: 40 * MIB,
            },
            SegmentState {
                start: 40 * MIB,
                pos: 50 * MIB,
                end: 100 * MIB,
            },
        ];
        let t = SegmentTable::from_states(&states, 100 * MIB, MIB);
        let slow = t.claim(1, 0).unwrap();
        for i in 0..20 {
            write(&t, slow.seg, 50 * MIB + i * 1000, 1000);
            t.on_synced(&t.durable_states());
        }
        t.lost(false);
        let after = t.durable_states();
        assert_eq!(after[0], states[0]);
        assert_eq!(after[1].pos, 50 * MIB + 15 * 1000);
        assert_eq!((after[1].start, after[1].end), (40 * MIB, 100 * MIB));

        // A segment split off meanwhile goes back to its start at most.
        let t = SegmentTable::new(Some(8 * MIB), MIB, true);
        let (a, _) = t.acquire(0, false).unwrap();
        write(&t, a.seg, 0, MIB);
        t.on_synced(&t.durable_states());
        let (b, _) = t.acquire(1, false).unwrap();
        t.advance(b.seg, 1, b.cursor, 500);
        t.on_flushed(b.seg, b.cursor, 500);
        t.on_synced(&t.durable_states());
        t.lost(false);
        let after = t.durable_states();
        assert_eq!((after[0].pos, after[1].pos), (0, after[1].start));
        assert_eq!(after[1].start, b.cursor);

        // Nothing was ever synced: from the beginning.
        let t = SegmentTable::new(Some(4 * MIB), MIB, true);
        let (a, _) = t.acquire(0, false).unwrap();
        t.advance(a.seg, 0, 0, MIB);
        t.on_flushed(a.seg, 0, MIB);
        t.lost(false);
        assert_eq!(t.durable_states()[0].pos, 0);
    }
}
