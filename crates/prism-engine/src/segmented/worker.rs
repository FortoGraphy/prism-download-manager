//! A connection worker: repeatedly takes work from the segment table, streams it through the
//! rate limiters into the writer, and handles retries, stalls, races and retirement.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use bytes::Bytes;

use super::table::{AcquireKind, Assignment, UNKNOWN_END, WorkerId};
use super::{ChunkStream, FailKind, FetchError, InitialStream, RangeFetcher, SegCtx, WorkerExit};
use crate::backoff::Backoff;
use crate::engine::network_change;
use crate::error::EngineError;
use crate::hostlimits::HostPermit;
use crate::job::JobShared;
use crate::limiter::{acquire_all, any_limited};
use crate::progress::DownloadEvent;

/// Upper bound for a server-suggested `Retry-After`.
const MAX_RETRY_AFTER: Duration = Duration::from_secs(60);
/// Target duration of one bounded request at the connection's measured speed.
const REQUEST_SECONDS: f64 = 2.0;
/// A request only doubles when it ran at least this much faster than the previous one.
const SPEED_RISING: f64 = 1.1;
/// Lost connections of one download that go to the log.
const NOTED_FAILURES: u32 = 12;
/// How often in a row a connection that worked before may be refused when it asks again before
/// that counts as the server's limit: it often still counts the one that was just lost (#550).
const REFUSED_AGAIN: u32 = 4;
/// Connections that go silent before the download asks with few long requests, as after a 429.
const STALLS_FOR_FEW_REQUESTS: u32 = 3;
/// This much of an answer to a range request counts only once more of it came, or all of it
/// (#570): a server can send a message ("too many connections") under the headers of the file,
/// and going on behind it left the message in the finished file.
const SHORT_ANSWER: u64 = 64 * 1024;
/// An answer that broke off, and came again just the same, is such a message when it's no longer
/// than this. A line that always breaks off gets further than that, and its answers go on with
/// the same bytes.
const MESSAGE: usize = 8 * 1024;
/// A connection that worked waits this long at most when the server names a time. For longer its
/// part goes to another connection.
const SHORT_WAIT: Duration = Duration::from_secs(5);

enum Pump {
    /// The assignment is finished (or was shrunk/raced away below the cursor).
    SegmentDone,
    /// The bounded request is finished; the assignment continues with a new request.
    RangeDone,
    /// Re-open the stream (source URL changed).
    Reopen,
    /// Re-open the stream over a new connection (the network changed).
    Reconnect,
    /// The job is stopping.
    Stopped,
}

struct Worker<F: RangeFetcher> {
    ctx: Arc<SegCtx>,
    id: WorkerId,
    fetcher: F,
    permit: HostPermit,
    connected: bool,
    allow_race: bool,
    request_size: u64,
    /// Speed of the last completed bounded request (bytes/s; 0 = none since the last failure).
    last_speed: f64,
    /// Received bytes since the last failure (resets the retry counter).
    progressed: bool,
    /// The worker has received data at least once.
    ever_streamed: bool,
    /// Consecutive connection failures before the first byte was ever received.
    early_failures: u32,
    /// Says when the network changed.
    network: tokio::sync::watch::Receiver<u64>,
    /// Refusals in a row since this worker last received data.
    refused: u32,
    /// Counted in [`SegCtx::recovering`].
    recovering: bool,
    /// Where the last answer that broke off within [`SHORT_ANSWER`] began, and its first bytes.
    /// The second one from there counts, unless it's a message (see [`is_message`]): a
    /// line that drops every answer this early must still get somewhere.
    broke_off: Option<(u64, Vec<u8>)>,
}

/// The start of an answer, read before any of it counts.
struct Head {
    chunks: VecDeque<Bytes>,
    /// What broke the answer off behind these chunks.
    error: Option<FetchError>,
    /// The network changed before it was read.
    reconnect: bool,
    /// Bytes of `chunks` in [`JobShared::held`].
    held: u64,
    job: Arc<JobShared>,
}

impl Head {
    fn push(&mut self, chunk: Bytes) {
        self.held += chunk.len() as u64;
        self.job
            .held
            .fetch_add(chunk.len() as u64, Ordering::Relaxed);
        self.chunks.push_back(chunk);
    }

    fn first_bytes(&self, max: usize) -> Vec<u8> {
        self.chunks.iter().flatten().take(max).copied().collect()
    }

    fn pop(&mut self) -> Option<Bytes> {
        let chunk = self.chunks.pop_front()?;
        self.held -= chunk.len() as u64;
        self.job
            .held
            .fetch_sub(chunk.len() as u64, Ordering::Relaxed);
        Some(chunk)
    }
}

/// Whether two answers from the same place that both broke off were a server's message rather
/// than the file: just the same short text twice, or texts that differ where the file can't.
fn is_message(before: &[u8], now: &[u8]) -> bool {
    let both = before.len().min(now.len());
    before[..both] != now[..both] || (before.len() == now.len() && now.len() <= MESSAGE)
}

impl Drop for Head {
    fn drop(&mut self) {
        self.job.held.fetch_sub(self.held, Ordering::Relaxed);
    }
}

/// Runs a worker to completion. The caller has already incremented `ctx.active_workers`.
pub(crate) async fn run_worker<F: RangeFetcher>(
    ctx: Arc<SegCtx>,
    id: WorkerId,
    fetcher: F,
    initial: Option<InitialStream<F::Stream>>,
    allow_race: bool,
) -> WorkerExit {
    let (permit, initial) = match initial {
        Some(i) => (i.permit, Some((i.assignment, i.stream, i.req_end))),
        None => {
            let p = tokio::select! {
                p = ctx.host_limits.acquire(&ctx.host) => p,
                _ = ctx.stop.cancelled() => {
                    ctx.active_workers.fetch_sub(1, Ordering::AcqRel);
                    return WorkerExit::Stopped;
                }
            };
            (p, None)
        }
    };
    let mut w = Worker {
        request_size: ctx.min_request,
        last_speed: 0.0,
        ctx: ctx.clone(),
        id,
        fetcher,
        permit,
        connected: false,
        allow_race,
        progressed: false,
        ever_streamed: false,
        early_failures: 0,
        network: ctx.network.subscribe(),
        refused: 0,
        recovering: false,
        broke_off: None,
    };
    let exit = w.run(initial).await;
    w.set_connected(false);
    w.set_recovering(false);
    if !matches!(exit, WorkerExit::Retired) {
        ctx.active_workers.fetch_sub(1, Ordering::AcqRel);
    }
    exit
}

impl<F: RangeFetcher> Worker<F> {
    fn set_connected(&mut self, connected: bool) {
        if self.connected == connected {
            return;
        }
        self.connected = connected;
        self.permit.set_connected(connected);
        if connected {
            self.set_recovering(false);
            self.ctx.connected.fetch_add(1, Ordering::AcqRel);
            self.ctx.connected_notify.notify_one();
        } else {
            self.ctx.connected.fetch_sub(1, Ordering::AcqRel);
        }
    }

    fn set_recovering(&mut self, recovering: bool) {
        if self.recovering == recovering {
            return;
        }
        self.recovering = recovering;
        if recovering {
            self.ctx.recovering.fetch_add(1, Ordering::AcqRel);
        } else {
            self.ctx.recovering.fetch_sub(1, Ordering::AcqRel);
        }
    }

    /// The diagnostics should say why a download goes slowly or stands (#550), in a few lines.
    fn note_failure(&self, what: &str, attempt: u32, error: &EngineError) {
        let ctx = &self.ctx;
        if ctx.noted_failures.fetch_add(1, Ordering::Relaxed) < NOTED_FAILURES {
            let connected = ctx.connected.load(Ordering::Acquire);
            tracing::info!(host = %ctx.host, connected, attempt, error = %error, "{what}");
        }
    }

    async fn run(
        &mut self,
        mut initial: Option<(Assignment, F::Stream, Option<u64>)>,
    ) -> WorkerExit {
        let ctx = self.ctx.clone();
        let mut current: Option<Assignment> = initial.as_ref().map(|(a, _, _)| *a);
        let mut cursor = current.map_or(0, |a| a.cursor);
        let mut backoff = Backoff::default();
        let mut failures = 0u32;

        loop {
            if ctx.stop.is_cancelled() {
                self.release(current, false);
                return WorkerExit::Stopped;
            }
            let a = match current {
                Some(a) => a,
                None => {
                    if ctx.try_retire() {
                        return WorkerExit::Retired;
                    }
                    match ctx
                        .table
                        .acquire(self.id, self.allow_race && !any_limited(&ctx.limiters))
                    {
                        Some((a, kind)) => {
                            match kind {
                                AcquireKind::Unowned => {}
                                AcquireKind::Split { at, end } => {
                                    ctx.job.emit(DownloadEvent::SegmentSplit {
                                        at,
                                        end,
                                        race: false,
                                    })
                                }
                                AcquireKind::Race { end } => {
                                    ctx.job.emit(DownloadEvent::SegmentSplit {
                                        at: a.cursor,
                                        end,
                                        race: true,
                                    })
                                }
                            }
                            current = Some(a);
                            cursor = a.cursor;
                            a
                        }
                        None => return WorkerExit::Idle,
                    }
                }
            };

            // Open a stream (or take over the probe's).
            let (stream, req_end) = match initial.take() {
                Some((_, s, re)) => (s, re),
                None => {
                    let end = ctx.table.end_of(a.seg);
                    if cursor >= end {
                        current = None;
                        continue;
                    }
                    let req_end = if end == UNKNOWN_END {
                        None
                    } else if self.fetcher.bounded()
                        && !a.race
                        && !ctx.few_requests.load(Ordering::Relaxed)
                    {
                        Some(end.min(cursor.saturating_add(self.request_size)))
                    } else {
                        Some(end)
                    };
                    if !a.race {
                        ctx.table
                            .set_request_end(a.seg, self.id, req_end.unwrap_or(0));
                    }
                    let opened = tokio::select! {
                        r = self.fetcher.open(cursor, req_end) => r,
                        _ = ctx.stop.cancelled() => {
                            self.release(current, false);
                            return WorkerExit::Stopped;
                        }
                        _ = network_change(&mut self.network) => {
                            self.reconnect();
                            continue;
                        }
                    };
                    match opened {
                        Ok(s) => (s, req_end),
                        Err(e) => {
                            match self
                                .on_failure(e, a, &mut cursor, &mut failures, &mut backoff)
                                .await
                            {
                                Some(exit) => return exit,
                                None => continue,
                            }
                        }
                    }
                }
            };
            self.set_connected(true);
            // The server may have promised less than we asked for.
            let req_end = match (req_end, stream.range_end()) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, _) => a,
            };
            let generation = ctx.source_generation.load(Ordering::Acquire);
            match self.pump(stream, a, &mut cursor, req_end, generation).await {
                Ok(Pump::SegmentDone) => current = None,
                Ok(Pump::RangeDone) => {
                    // Between requests is a good moment to retire (the segment goes back to
                    // the pool and is taken over as a whole by another worker).
                    if !a.race && ctx.try_retire() {
                        self.release(current, false);
                        return WorkerExit::Retired;
                    }
                }
                Ok(Pump::Reopen) => {}
                Ok(Pump::Reconnect) => {
                    self.set_connected(false);
                    self.set_recovering(self.ever_streamed);
                    self.reconnect();
                    failures = 0;
                    backoff.reset();
                }
                Ok(Pump::Stopped) => {
                    self.release(current, false);
                    return WorkerExit::Stopped;
                }
                Err(e) => {
                    if let Some(exit) = self
                        .on_failure(e, a, &mut cursor, &mut failures, &mut backoff)
                        .await
                    {
                        return exit;
                    }
                }
            }
        }
    }

    /// The network changed.
    fn reconnect(&mut self) {
        self.fetcher.reconnect();
        // What the server refused was on the old one.
        self.refused = 0;
        self.early_failures = 0;
        self.ctx.table.forget_speeds();
    }

    fn release(&self, current: Option<Assignment>, failed: bool) {
        if let Some(a) = current {
            self.ctx.table.release(a.seg, self.id, failed);
        }
    }

    /// Handles a failed open/read. Returns `Some(exit)` when the worker must end.
    async fn on_failure(
        &mut self,
        e: FetchError,
        a: Assignment,
        cursor: &mut u64,
        failures: &mut u32,
        backoff: &mut Backoff,
    ) -> Option<WorkerExit> {
        let ctx = self.ctx.clone();
        // A retry or reset: earn the request size back from the minimum.
        self.request_size = ctx.min_request;
        self.last_speed = 0.0;
        if matches!(e.error, EngineError::Http { status: 429 | 503 }) {
            ctx.few_requests.store(true, Ordering::Relaxed);
        }
        // Servers that let connections go silent under many short requests serve one long request
        // per connection at full speed (#550).
        if self.progressed
            && matches!(e.error, EngineError::Timeout)
            && ctx.stalled.fetch_add(1, Ordering::Relaxed) + 1 >= STALLS_FOR_FEW_REQUESTS
        {
            ctx.few_requests.store(true, Ordering::Relaxed);
        }
        let mut refused = false;
        match e.kind {
            FailKind::Fatal => {
                self.release(Some(a), false);
                return Some(WorkerExit::Fatal(e.error));
            }
            FailKind::Refused | FailKind::MaybeRefused => {
                let others = ctx
                    .connected
                    .load(Ordering::Acquire)
                    .saturating_sub(usize::from(self.connected));
                // A reset/refusal is only a limit signal for a connection that never worked and
                // failed twice in a row; dropped connections are ordinary transient errors.
                let limit_signal = match e.kind {
                    // A connection that worked was within the server's limit; right after it was
                    // lost the server may still count it, so ask again a few times first. A link
                    // that ran out (403) doesn't come back by itself, and with a long time to
                    // wait another connection takes over.
                    FailKind::Refused => {
                        refused = true;
                        self.refused += 1;
                        !self.ever_streamed
                            || !e.error.is_transient()
                            || self.refused >= REFUSED_AGAIN
                            || e.retry_after.is_some_and(|d| d > SHORT_WAIT)
                    }
                    _ => {
                        self.early_failures += 1;
                        !self.ever_streamed && self.early_failures >= 2
                    }
                };
                if limit_signal && others > 0 {
                    self.set_connected(false);
                    self.set_recovering(false);
                    self.note_failure("connection refused", self.refused, &e.error);
                    self.release(Some(a), false);
                    return Some(WorkerExit::Refused {
                        retry_after: e.retry_after,
                    });
                }
                // The only connection was refused: a plain failure (fatal unless transient).
                if !e.error.is_transient() {
                    self.release(Some(a), false);
                    return Some(WorkerExit::Fatal(e.error));
                }
            }
            _ => {}
        }
        self.set_connected(false);
        self.set_recovering(self.ever_streamed);
        // After progress, the first retry is immediate (a dropped connection is simply
        // re-opened); only consecutive failures without progress back off.
        let immediate = self.progressed && !refused;
        if self.progressed {
            *failures = 0;
            backoff.reset();
            self.progressed = false;
        }
        *failures += 1;
        if *failures > ctx.max_retries {
            self.release(Some(a), true);
            return Some(WorkerExit::GaveUp(e.error));
        }
        // A non-resumable stream can only restart from zero.
        if !ctx.table_resumable() && *cursor > 0 {
            if let Err(err) = ctx.writer.restart_single().await {
                return Some(WorkerExit::Fatal(err));
            }
            *cursor = 0;
            ctx.job.emit(DownloadEvent::Restarted {
                reason: format!("{} (server does not support resuming)", e.error),
            });
        }
        let delay = match e.retry_after {
            Some(d) => d.min(MAX_RETRY_AFTER),
            None if immediate => Duration::ZERO,
            None => backoff.next_delay(),
        };
        let _next = ctx.job.tries_again(e.error.to_string(), *failures, delay);
        tracing::debug!(worker = self.id, attempt = *failures, ?delay, error = %e.error, "retrying");
        self.note_failure("connection lost, asking again", *failures, &e.error);
        ctx.table.set_retrying(a.seg, true);
        let stopped = tokio::select! {
            _ = tokio::time::sleep(delay) => false,
            _ = ctx.stop.cancelled() => true,
            // Another network: whatever went wrong on the old one, this is a fresh start.
            _ = network_change(&mut self.network) => {
                self.reconnect();
                *failures = 0;
                backoff.reset();
                false
            }
        };
        ctx.table.set_retrying(a.seg, false);
        if stopped {
            self.release(Some(a), false);
            return Some(WorkerExit::Stopped);
        }
        None
    }

    /// Reads the start of an answer to a range request; see [`SHORT_ANSWER`].
    async fn read_head(
        &mut self,
        stream: &mut F::Stream,
        from: u64,
        req_end: Option<u64>,
        generation: u64,
    ) -> Result<Head, FetchError> {
        let ctx = self.ctx.clone();
        let mut head = Head {
            chunks: VecDeque::new(),
            error: None,
            reconnect: false,
            held: 0,
            job: ctx.job.clone(),
        };
        let Some(end) = req_end.filter(|_| self.fetcher.bounded() && ctx.table_resumable()) else {
            return Ok(head);
        };
        let wanted = end.saturating_sub(from).min(SHORT_ANSWER + 1);
        // A stop or a new address ends it early: the caller looks for both before it uses a chunk.
        while head.held < wanted && ctx.source_generation.load(Ordering::Acquire) == generation {
            let next = tokio::select! {
                biased;
                _ = ctx.stop.cancelled() => break,
                _ = network_change(&mut self.network), if !ctx.one_request => {
                    head.reconnect = true;
                    break;
                }
                r = tokio::time::timeout(ctx.read_timeout, stream.next_chunk()) => r,
            };
            let error = match next {
                Ok(Ok(Some(c))) => {
                    tokio::select! {
                        biased;
                        _ = ctx.stop.cancelled() => break,
                        _ = acquire_all(&ctx.limiters, c.len() as u64) => {}
                    }
                    head.push(c);
                    continue;
                }
                // The server itself ended it: never a part of the file.
                Ok(Ok(None)) => {
                    return Err(FetchError::transient(EngineError::network(
                        "connection closed before the requested range was complete",
                    )));
                }
                Ok(Err(e)) => e,
                Err(_) => FetchError::transient(EngineError::Timeout),
            };
            if head.held > 0 {
                let got = head.first_bytes(MESSAGE + 1);
                let before = self.broke_off.take().filter(|(at, _)| *at == from);
                let message = before.as_ref().is_some_and(|(_, b)| is_message(b, &got));
                if before.is_none() {
                    // A connection that worked: asked again at once, like any other that dropped.
                    self.progressed = true;
                    self.ever_streamed = true;
                    self.early_failures = 0;
                    self.refused = 0;
                }
                if before.is_none() || message {
                    while head.pop().is_some() {}
                }
                self.broke_off = Some((from, got));
            }
            head.error = Some(error);
            break;
        }
        Ok(head)
    }

    async fn pump(
        &mut self,
        mut stream: F::Stream,
        a: Assignment,
        cursor: &mut u64,
        req_end: Option<u64>,
        generation: u64,
    ) -> Result<Pump, FetchError> {
        let ctx = self.ctx.clone();
        let started = Instant::now();
        let start_cursor = *cursor;
        let mut head = self
            .read_head(&mut stream, start_cursor, req_end, generation)
            .await?;
        if head.reconnect {
            return Ok(Pump::Reconnect);
        }
        loop {
            if ctx.stop.is_cancelled() {
                return Ok(Pump::Stopped);
            }
            let from_head = head.pop();
            let paced = from_head.is_some();
            let next = if let Some(c) = from_head {
                Ok(Ok(Some(c)))
            } else if let Some(e) = head.error.take() {
                return Err(e);
            } else {
                // Opened again, a download the server can't resume would start over, and a link for
                // one request would be refused: the old connection stays, and may well live (both
                // networks are up for a moment).
                let resumes = !ctx.one_request && (ctx.table_resumable() || *cursor == 0);
                tokio::select! {
                    biased;
                    _ = ctx.stop.cancelled() => return Ok(Pump::Stopped),
                    _ = network_change(&mut self.network), if resumes => {
                        return Ok(Pump::Reconnect);
                    }
                    r = tokio::time::timeout(ctx.read_timeout, stream.next_chunk()) => r,
                }
            };
            let chunk = match next {
                Err(_) => return Err(FetchError::transient(EngineError::Timeout)),
                Ok(Err(e)) => return Err(e),
                Ok(Ok(Some(c))) => c,
                Ok(Ok(None)) => {
                    return match req_end {
                        None => {
                            ctx.table.complete_unknown(a.seg);
                            Ok(Pump::SegmentDone)
                        }
                        Some(re) if *cursor >= re => {
                            self.tune_request_size(*cursor - start_cursor, started.elapsed());
                            if *cursor >= ctx.table.end_of(a.seg) {
                                Ok(Pump::SegmentDone)
                            } else {
                                Ok(Pump::RangeDone)
                            }
                        }
                        Some(_) => Err(FetchError::transient(EngineError::network(
                            "connection closed before the requested range was complete",
                        ))),
                    };
                }
            };
            if chunk.is_empty() {
                continue;
            }
            if ctx.source_generation.load(Ordering::Acquire) != generation {
                return Ok(Pump::Reopen);
            }
            let len = chunk.len() as u64;
            if !paced {
                tokio::select! {
                    biased;
                    _ = ctx.stop.cancelled() => return Ok(Pump::Stopped),
                    _ = acquire_all(&ctx.limiters, len) => {}
                }
            }
            let permit = tokio::select! {
                biased;
                _ = ctx.stop.cancelled() => return Ok(Pump::Stopped),
                p = ctx.writer.reserve(chunk.len()) => p.map_err(FetchError::fatal)?,
            };
            // No await between accounting and submitting: the table never claims bytes that
            // were not handed to the writer.
            let adv = ctx.table.advance(a.seg, self.id, *cursor, len);
            if adv.accept > 0 {
                ctx.writer
                    .submit(
                        self.id,
                        a.seg,
                        *cursor,
                        chunk.slice(..adv.accept as usize),
                        permit,
                    )
                    .map_err(FetchError::fatal)?;
                *cursor += adv.accept;
            }
            if adv.progressed > 0 {
                self.progressed = true;
                self.ever_streamed = true;
                self.early_failures = 0;
                self.refused = 0;
            }
            if adv.stop {
                if self.fetcher.bounded() && req_end.is_some_and(|re| *cursor >= re) {
                    // Read the end of the response so the connection goes back to the pool.
                    let _ =
                        tokio::time::timeout(Duration::from_millis(500), stream.next_chunk()).await;
                    self.tune_request_size(*cursor - start_cursor, started.elapsed());
                }
                return Ok(Pump::SegmentDone);
            }
        }
    }

    fn tune_request_size(&mut self, bytes: u64, elapsed: Duration) {
        (self.request_size, self.last_speed) = next_request_size(
            self.request_size,
            self.last_speed,
            bytes,
            elapsed,
            self.ctx.min_request,
            self.ctx.max_request,
        );
    }
}

/// Sizes the next bounded request and returns it with the measured speed: ~2 s of transfer at
/// that speed, and double the previous request while the speed is still rising. Some servers
/// (debrid hosts, file lockers) are slow to start every response, so a small request measures
/// slow and would keep the next one small: stuck at ~1 MB/s per connection while one long
/// request runs at full line speed. Once the speed stops rising the size holds; it never shrinks
/// on speed alone (a smaller request measures slower, which is that same trap). A failure resets
/// it to the minimum (see `on_failure`).
fn next_request_size(
    prev: u64,
    prev_speed: f64,
    bytes: u64,
    elapsed: Duration,
    min: u64,
    max: u64,
) -> (u64, f64) {
    let secs = elapsed.as_secs_f64();
    if secs <= 0.0 || bytes == 0 {
        return (prev, prev_speed);
    }
    let speed = bytes as f64 / secs;
    let target = (speed * REQUEST_SECONDS) as u64;
    let grown = if speed > prev_speed * SPEED_RISING {
        prev.saturating_mul(2)
    } else {
        prev
    };
    (target.max(grown).clamp(min, max), speed)
}

impl SegCtx {
    fn table_resumable(&self) -> bool {
        self.job.meta().resumable
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: u64 = 4 << 20;
    const MAX: u64 = 64 << 20;

    /// One completed request of `size` bytes taking `secs`.
    fn step(size: u64, speed: f64, secs: f64) -> (u64, f64) {
        next_request_size(size, speed, size, Duration::from_secs_f64(secs), MIN, MAX)
    }

    #[test]
    fn doubles_while_speed_rises_up_to_the_cap() {
        // A slow-starting server: every request takes 3 s whatever its size, so each one is
        // faster than the last. 4 MiB at 1.3 MB/s used to pin every request at the minimum.
        let (mut size, mut speed) = (MIN, 0.0);
        let mut sizes = vec![];
        for _ in 0..6 {
            (size, speed) = step(size, speed, 3.0);
            sizes.push(size >> 20);
        }
        assert_eq!(sizes, [8, 16, 32, 64, 64, 64]);
    }

    #[test]
    fn holds_once_speed_stops_rising() {
        // 1 MB/s: 8 MiB takes ~8.4 s, so speed doubled once, then stayed flat.
        let (size, speed) = step(MIN, 0.0, 4.2);
        assert_eq!(size, 8 << 20);
        let (size, speed) = step(size, speed, 8.4);
        assert_eq!(size, 8 << 20);
        // A slower request does not grow it either (and never shrinks it: smaller requests
        // measure slower on these servers).
        let (size, _) = step(size, speed, 20.0);
        assert_eq!(size, 8 << 20);
    }

    #[test]
    fn regrows_from_the_minimum_after_a_failure() {
        // `on_failure` resets to (min, 0.0); growth starts over and needs rising speed again.
        let (size, speed) = step(MIN, 0.0, 3.0);
        assert_eq!(size, 8 << 20);
        let (size, _) = step(size, speed, 6.0);
        assert_eq!(size, 8 << 20, "flat after the reset: no growth");
    }

    #[test]
    fn speed_target_and_caps() {
        // 20 MB/s: ~2 s of transfer is 40 MB, more than doubling.
        let s = next_request_size(MIN, 0.0, 20_000_000, Duration::from_secs(1), MIN, MAX);
        assert_eq!(s.0, 40_000_000);
        // 40 MB/s would want 80 MB: the cap holds.
        let s = next_request_size(MIN, 0.0, 40_000_000, Duration::from_secs(1), MIN, MAX);
        assert_eq!(s.0, MAX);
        // A per-request cap below the default (media streams) is never exceeded.
        let cap = 1 << 20;
        let s = next_request_size(cap, 0.0, cap, Duration::from_secs(1), cap, cap);
        assert_eq!(s.0, cap);
        // Nothing measured: keep the previous size and speed.
        let s = next_request_size(MIN, 5.0, 0, Duration::from_secs(1), MIN, MAX);
        assert_eq!(s, (MIN, 5.0));
    }
}
