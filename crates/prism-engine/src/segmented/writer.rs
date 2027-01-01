//! The per-download writer thread.
//!
//! Workers hand received chunks to a dedicated OS thread over a channel. The thread coalesces
//! each worker's contiguous chunks into buffers of `write_buffer` bytes and issues positioned
//! writes; it is the only place that writes the part file and advances the segments' durable
//! (`written`) frontier. Memory is bounded by an engine-wide byte budget (a semaphore): a
//! worker reserves budget before handing over a chunk and the permit is released once the
//! bytes hit the OS. When the budget is exhausted, workers stop reading their sockets and TCP
//! flow control slows the servers down.
//!
//! On a phone the thread rests between two looks at the channel
//! ([`crate::EngineConfig::writer_rest`]): a download of 40 connections woke it hundreds of times
//! a second. Whoever waits for something from it wakes it.
//!
//! `flush(sync = true)` is the checkpoint barrier: it writes all buffered data, `fsync`s and
//! returns the segment states captured *after* the sync, so a persisted state never claims
//! bytes that are not durably on disk. A disk that says so without it being true (a full one
//! under the shared storage of a phone) is dealt with in [`super::disk`].

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bytes::{Bytes, BytesMut};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, oneshot};

use super::disk::{Disk, FULL_BELOW, PartFile};
use super::table::{SegmentTable, WorkerId};
use crate::error::EngineError;
use crate::resume::SegmentState;
use crate::storage;

/// Pending buffers are flushed when no new data arrived for this long.
const IDLE_FLUSH: Duration = Duration::from_millis(200);
/// This much received data wakes a resting writer.
const PILE: usize = 4 << 20;
/// With this much free space, a disk that doesn't tell that it is full is asked for it only once
/// in [`ASK_AGAIN`], and at each sync.
const PLENTY: u64 = 256 << 20;
const ASK_AGAIN: Duration = Duration::from_secs(1);

/// See [`Msg::Close`]. The function says whether the download itself is being deleted.
type Place = (PathBuf, Box<dyn Fn() -> bool + Send>);

enum Msg {
    Chunk {
        worker: WorkerId,
        seg: usize,
        offset: u64,
        data: Bytes,
        permit: OwnedSemaphorePermit,
    },
    Flush {
        sync: bool,
        reply: oneshot::Sender<Result<Vec<SegmentState>, EngineError>>,
    },
    RestartSingle {
        reply: oneshot::Sender<Result<(), EngineError>>,
    },
    Close {
        /// Every byte is written: the file can stop being sparse.
        complete: bool,
        /// Where the finished file should be. If it isn't there any more (another program
        /// deleted it), its data is saved next to it and the reply says where.
        place: Option<Place>,
        reply: oneshot::Sender<Result<Option<PathBuf>, EngineError>>,
    },
    /// The file is about to be deleted: drop what's buffered and close it without syncing.
    Discard { reply: oneshot::Sender<()> },
}

struct Pending {
    worker: WorkerId,
    seg: usize,
    offset: u64,
    data: BytesMut,
    permit: Option<OwnedSemaphorePermit>,
}

/// Handle to a download's writer thread.
pub(crate) struct Writer {
    tx: Mutex<Option<mpsc::Sender<Msg>>>,
    budget: Arc<Semaphore>,
    budget_total: usize,
    failed: Arc<AtomicBool>,
    error: Arc<Mutex<Option<EngineError>>>,
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
    /// For waking the thread while it rests.
    resting: Option<std::thread::Thread>,
    /// Bytes handed over that the thread hasn't taken yet.
    piled: Arc<AtomicUsize>,
}

impl Writer {
    /// Starts the writer thread for `file`. `rest`: see [`crate::EngineConfig::writer_rest`].
    pub(crate) fn spawn(
        file: File,
        table: Arc<SegmentTable>,
        budget: Arc<Semaphore>,
        budget_total: usize,
        write_buffer: usize,
        rest: Option<Duration>,
    ) -> std::io::Result<Arc<Writer>> {
        let disk = PartFile::new(file);
        Self::spawn_on(disk, table, budget, budget_total, write_buffer, rest)
    }

    fn spawn_on(
        disk: impl Disk,
        table: Arc<SegmentTable>,
        budget: Arc<Semaphore>,
        budget_total: usize,
        write_buffer: usize,
        rest: Option<Duration>,
    ) -> std::io::Result<Arc<Writer>> {
        let (tx, rx) = mpsc::channel::<Msg>();
        let piled = Arc::new(AtomicUsize::new(0));
        let failed = Arc::new(AtomicBool::new(false));
        let error = Arc::new(Mutex::new(None));
        let thread = {
            let (failed, error, budget) = (failed.clone(), error.clone(), budget.clone());
            let piled = piled.clone();
            std::thread::Builder::new()
                .name("prism-writer".into())
                .spawn(move || {
                    WriterThread {
                        disk,
                        unsynced: false,
                        table,
                        budget,
                        budget_total,
                        write_buffer,
                        pending: Vec::new(),
                        failed,
                        error,
                        rest,
                        piled,
                        room: None,
                    }
                    .run(rx)
                })?
        };
        Ok(Arc::new(Writer {
            tx: Mutex::new(Some(tx)),
            budget,
            budget_total,
            failed,
            error,
            resting: rest.map(|_| thread.thread().clone()),
            thread: Mutex::new(Some(thread)),
            piled,
        }))
    }

    /// Ends the rest of the thread: something waits for it.
    fn wake(&self) {
        if let Some(thread) = &self.resting {
            thread.unpark();
        }
    }

    /// The first write error, if any.
    pub(crate) fn error(&self) -> Option<EngineError> {
        if self.failed.load(Ordering::Acquire) {
            self.error.lock().expect("writer error lock").clone()
        } else {
            None
        }
    }

    fn sender(&self) -> Result<mpsc::Sender<Msg>, EngineError> {
        self.tx
            .lock()
            .expect("writer tx lock")
            .clone()
            .ok_or_else(|| EngineError::internal("writer already closed"))
    }

    /// Reserves memory budget for a chunk of `n` bytes (waits under memory pressure).
    pub(crate) async fn reserve(&self, n: usize) -> Result<OwnedSemaphorePermit, EngineError> {
        let n = n.clamp(1, self.budget_total) as u32;
        if self.budget.available_permits() < n as usize {
            self.wake();
        }
        self.budget
            .clone()
            .acquire_many_owned(n)
            .await
            .map_err(|_| EngineError::internal("budget closed"))
    }

    /// Hands a chunk to the writer thread (never blocks).
    pub(crate) fn submit(
        &self,
        worker: WorkerId,
        seg: usize,
        offset: u64,
        data: Bytes,
        permit: OwnedSemaphorePermit,
    ) -> Result<(), EngineError> {
        if let Some(e) = self.error() {
            return Err(e);
        }
        let n = data.len();
        let before = self.piled.fetch_add(n, Ordering::AcqRel);
        self.sender()?
            .send(Msg::Chunk {
                worker,
                seg,
                offset,
                data,
                permit,
            })
            .map_err(|_| {
                self.error()
                    .unwrap_or_else(|| EngineError::internal("writer thread stopped"))
            })?;
        let much = PILE.min(self.budget_total / 8);
        if (before < much && before + n >= much) || self.budget_is_low() {
            self.wake();
        }
        Ok(())
    }

    fn budget_is_low(&self) -> bool {
        self.budget.available_permits() < self.budget_total / 4
    }

    /// Writes all buffered data (and `fsync`s with `sync`); returns the durable segment states
    /// captured after the flush.
    pub(crate) async fn flush(&self, sync: bool) -> Result<Vec<SegmentState>, EngineError> {
        let (reply, rx) = oneshot::channel();
        self.sender()?
            .send(Msg::Flush { sync, reply })
            .map_err(|_| self.closed_error())?;
        self.wake();
        rx.await.map_err(|_| self.closed_error())?
    }

    /// Discards the previous attempt before restarting a non-resumable stream.
    pub(crate) async fn restart_single(&self) -> Result<(), EngineError> {
        let (reply, rx) = oneshot::channel();
        self.sender()?
            .send(Msg::RestartSingle { reply })
            .map_err(|_| self.closed_error())?;
        self.wake();
        rx.await.map_err(|_| self.closed_error())?
    }

    /// Flushes, fsyncs, closes the file and joins the thread. Further submits fail. `complete`
    /// is for a finished download only (see [`storage::finish_file`]).
    pub(crate) async fn close(&self, complete: bool) -> Result<(), EngineError> {
        self.close_at(complete, None).await.map(|_| ())
    }

    /// [`Writer::close`] for a finished download whose part file is `part`. When another program
    /// deleted that file meanwhile (a cleaner, an antivirus), the data is still there as long as
    /// the file is open: it is saved again instead of being lost at 100% (#392, #433). Returns
    /// where the file is then: under its old name, or beside it when it couldn't get that back.
    /// With `deleted` nothing is saved: Prism deleted the file, with its download.
    pub(crate) async fn finish(
        &self,
        part: &Path,
        deleted: impl Fn() -> bool + Send + 'static,
    ) -> Result<Option<PathBuf>, EngineError> {
        let place: Place = (part.to_path_buf(), Box::new(deleted));
        let Some(saved) = self.close_at(true, Some(place)).await? else {
            return Ok(None);
        };
        match storage::rename_no_replace(&saved, part) {
            Ok(true) => Ok(Some(part.to_path_buf())),
            _ => Ok(Some(saved)),
        }
    }

    async fn close_at(
        &self,
        complete: bool,
        place: Option<Place>,
    ) -> Result<Option<PathBuf>, EngineError> {
        let Ok(tx) = self.sender() else {
            return self.error().map_or(Ok(None), Err);
        };
        let (reply, rx) = oneshot::channel();
        let sent = tx
            .send(Msg::Close {
                complete,
                place,
                reply,
            })
            .is_ok();
        drop(tx);
        self.tx.lock().expect("writer tx lock").take();
        self.wake();
        let result = if sent {
            rx.await.unwrap_or_else(|_| Err(self.closed_error()))
        } else {
            Err(self.closed_error())
        };
        let handle = self.thread.lock().expect("writer thread lock").take();
        if let Some(h) = handle {
            let _ = tokio::task::spawn_blocking(move || h.join()).await;
        }
        result
    }

    /// Closes the file without writing what's buffered or syncing it, and joins the thread: for a
    /// download that is cancelled and deleted. Flushing and fsyncing data that is deleted right
    /// after only made the cancel slow (seconds on a busy disk with a virus scanner).
    pub(crate) async fn discard(&self) {
        let Ok(tx) = self.sender() else {
            return;
        };
        let (reply, rx) = oneshot::channel();
        let sent = tx.send(Msg::Discard { reply }).is_ok();
        drop(tx);
        self.tx.lock().expect("writer tx lock").take();
        self.wake();
        if sent {
            let _ = rx.await;
        }
        let handle = self.thread.lock().expect("writer thread lock").take();
        if let Some(h) = handle {
            let _ = tokio::task::spawn_blocking(move || h.join()).await;
        }
    }

    fn closed_error(&self) -> EngineError {
        self.error()
            .unwrap_or_else(|| EngineError::internal("writer thread stopped"))
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        // Closing the channel makes the thread flush and exit on its own.
        if let Ok(mut tx) = self.tx.lock() {
            tx.take();
        }
        self.wake();
    }
}

struct WriterThread<D> {
    disk: D,
    /// Something was written since the last sync.
    unsynced: bool,
    table: Arc<SegmentTable>,
    budget: Arc<Semaphore>,
    budget_total: usize,
    write_buffer: usize,
    pending: Vec<Pending>,
    failed: Arc<AtomicBool>,
    error: Arc<Mutex<Option<EngineError>>>,
    /// See [`crate::EngineConfig::writer_rest`].
    rest: Option<Duration>,
    piled: Arc<AtomicUsize>,
    /// When the system was last asked for the free space, and what is left of that since.
    room: Option<(Instant, u64)>,
}

impl<D: Disk> WriterThread<D> {
    /// The next message, or that nothing came for [`IDLE_FLUSH`].
    fn next(&self, rx: &mpsc::Receiver<Msg>) -> Result<Msg, RecvTimeoutError> {
        if self.pending.is_empty() {
            return rx.recv().map_err(|_| RecvTimeoutError::Disconnected);
        }
        let Some(rest) = self.rest else {
            return rx.recv_timeout(IDLE_FLUSH);
        };
        let since = Instant::now();
        loop {
            match rx.try_recv() {
                Ok(msg) => return Ok(msg),
                Err(TryRecvError::Disconnected) => return Err(RecvTimeoutError::Disconnected),
                Err(TryRecvError::Empty) => {}
            }
            let left = IDLE_FLUSH.max(rest).saturating_sub(since.elapsed());
            if left.is_zero() {
                return Err(RecvTimeoutError::Timeout);
            }
            // Sending a piece doesn't end this, only [`Writer::wake`] does.
            std::thread::park_timeout(rest.min(left));
        }
    }

    fn run(mut self, rx: mpsc::Receiver<Msg>) {
        loop {
            match self.next(&rx) {
                Ok(Msg::Chunk {
                    worker,
                    seg,
                    offset,
                    data,
                    permit,
                }) => {
                    self.piled.fetch_sub(data.len(), Ordering::AcqRel);
                    if self.failed.load(Ordering::Acquire) {
                        continue;
                    }
                    self.add(worker, seg, offset, data, permit);
                    // Under memory pressure, release everything we hold.
                    if self.budget.available_permits() < self.budget_total / 4 {
                        self.flush_all();
                    }
                }
                Ok(Msg::Flush { sync, reply }) => {
                    self.flush_all();
                    let r = self.check().and_then(|()| {
                        if sync {
                            self.sync(false).map_err(|e| self.fail(&e))?;
                            self.table.on_synced(&self.table.durable_states());
                        }
                        Ok(self.table.durable_states())
                    });
                    let _ = reply.send(r);
                }
                Ok(Msg::RestartSingle { reply }) => {
                    self.pending.clear();
                    let r = self.check().and_then(|()| {
                        self.disk.file().set_len(0).map_err(|e| self.fail(&e))?;
                        self.table.reset_single();
                        Ok(())
                    });
                    let _ = reply.send(r);
                }
                Ok(Msg::Close {
                    complete,
                    place,
                    reply,
                }) => {
                    self.flush_all();
                    let r = self.check().and_then(|()| {
                        self.sync(true).map_err(|e| self.fail(&e))?;
                        self.table.on_synced(&self.table.durable_states());
                        let gone = |(path, deleted): &Place| {
                            storage::is_deleted(self.disk.file(), path) && !deleted()
                        };
                        if let Some((path, _)) = place.filter(gone) {
                            tracing::warn!(
                                "another program deleted {}; saving the finished download again",
                                path.display()
                            );
                            return storage::save_again(self.disk.file(), &path).map(Some);
                        }
                        if complete {
                            storage::finish_file(self.disk.file());
                        }
                        Ok(None)
                    });
                    let _ = reply.send(r);
                    return;
                }
                Ok(Msg::Discard { reply }) => {
                    // The buffers' budget permits are returned as they drop; the file closes when
                    // the thread ends.
                    self.pending.clear();
                    let _ = reply.send(());
                    return;
                }
                Err(RecvTimeoutError::Timeout) => self.flush_all(),
                Err(RecvTimeoutError::Disconnected) => {
                    self.flush_all();
                    return;
                }
            }
        }
    }

    fn check(&self) -> Result<(), EngineError> {
        if self.failed.load(Ordering::Acquire) {
            Err(self
                .error
                .lock()
                .expect("writer error lock")
                .clone()
                .unwrap_or_else(|| EngineError::internal("write failed")))
        } else {
            Ok(())
        }
    }

    /// Puts what was written on the disk; an error when it may not all be there.
    fn sync(&mut self, all: bool) -> std::io::Result<()> {
        self.disk.sync(all)?;
        if self.unsynced {
            self.room = None;
            self.has_room(0)?;
            self.unsynced = false;
        }
        Ok(())
    }

    /// Fails on a full disk that wouldn't tell it by itself (see [`super::disk`]). `written`: since
    /// the last time.
    fn has_room(&mut self, written: u64) -> std::io::Result<()> {
        if !self.disk.doubtful() {
            return Ok(());
        }
        if let Some((asked, free)) = &mut self.room {
            *free = free.saturating_sub(written);
            if *free > PLENTY && asked.elapsed() < ASK_AGAIN {
                return Ok(());
            }
        }
        let free = self.disk.free();
        self.room = free.map(|free| (Instant::now(), free));
        if free.is_some_and(|free| free < FULL_BELOW) {
            return Err(std::io::ErrorKind::StorageFull.into());
        }
        Ok(())
    }

    fn fail(&self, e: &std::io::Error) -> EngineError {
        let err = EngineError::from_io(e, 0);
        self.error
            .lock()
            .expect("writer error lock")
            .get_or_insert_with(|| err.clone());
        self.table.lost(self.disk.doubtful());
        self.failed.store(true, Ordering::Release);
        // Bytes the system took before may fail only now, and it tells that to the first sync
        // after: this one, not the next try's, which would fail with a disk that has room again.
        // Nothing is hidden by it, the table claims only what was synced before.
        let _ = self.disk.sync(false);
        err
    }

    fn add(
        &mut self,
        worker: WorkerId,
        seg: usize,
        offset: u64,
        data: Bytes,
        permit: OwnedSemaphorePermit,
    ) {
        if let Some(i) = self.pending.iter().position(|p| p.worker == worker) {
            let p = &mut self.pending[i];
            if p.seg == seg && p.offset + p.data.len() as u64 == offset {
                p.data.extend_from_slice(&data);
                match &mut p.permit {
                    Some(held) => held.merge(permit),
                    None => p.permit = Some(permit),
                }
                if p.data.len() >= self.write_buffer {
                    let p = self.pending.swap_remove(i);
                    self.write(p);
                }
                return;
            }
            // Not contiguous (new segment or new position): write the old buffer first.
            let p = self.pending.swap_remove(i);
            self.write(p);
        }
        let mut buf = BytesMut::with_capacity(self.write_buffer.max(data.len()));
        buf.extend_from_slice(&data);
        self.pending.push(Pending {
            worker,
            seg,
            offset,
            data: buf,
            permit: Some(permit),
        });
    }

    fn flush_all(&mut self) {
        for p in std::mem::take(&mut self.pending) {
            self.write(p);
        }
    }

    fn write(&mut self, p: Pending) {
        if self.failed.load(Ordering::Acquire) || p.data.is_empty() {
            return;
        }
        self.unsynced = true;
        let written = self.disk.write_all_at(&p.data, p.offset);
        match written.and_then(|()| self.has_room(p.data.len() as u64)) {
            Ok(()) => self.table.on_flushed(p.seg, p.offset, p.data.len() as u64),
            Err(e) => {
                self.fail(&e);
                self.pending.clear();
            }
        }
        // `p.permit` is dropped here, returning the budget.
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A phone's shared storage on a full disk, as measured on Android 16: writes wait in a cache
    /// and are handed over at the sync, up to 1 MiB in one request. Of a request that begins in a
    /// page the file has, what fits is stored and nobody is told about the rest; only one that
    /// can't store anything fails.
    struct Phone {
        file: File,
        room: Arc<Mutex<Room>>,
        /// Whether the free space can be asked for.
        tells: bool,
        cache: Mutex<Vec<(u64, Vec<u8>)>>,
    }

    struct Room {
        free_pages: u64,
        pages: std::collections::HashSet<u64>,
    }

    const PAGE: u64 = 4096;

    impl Disk for Phone {
        fn file(&self) -> &File {
            &self.file
        }

        fn write_all_at(&self, buf: &[u8], offset: u64) -> std::io::Result<()> {
            let mut cache = self.cache.lock().unwrap();
            match cache.last_mut() {
                Some((at, data)) if *at + data.len() as u64 == offset => {
                    data.extend_from_slice(buf);
                }
                _ => cache.push((offset, buf.to_vec())),
            }
            Ok(())
        }

        fn sync(&self, _all: bool) -> std::io::Result<()> {
            let mut room = self.room.lock().unwrap();
            let mut result = Ok(());
            for (at, data) in self.cache.lock().unwrap().drain(..) {
                let mut from = 0;
                while from < data.len() {
                    // One request: up to 256 whole pages.
                    let page = (at + from as u64) / PAGE;
                    let end = (((page + 256) * PAGE - at) as usize).min(data.len());
                    let mut stored = from;
                    while stored < end {
                        let page = (at + stored as u64) / PAGE;
                        if !room.pages.contains(&page) {
                            if room.free_pages == 0 {
                                break;
                            }
                            room.free_pages -= 1;
                            room.pages.insert(page);
                        }
                        stored = (((page + 1) * PAGE - at) as usize).min(end);
                    }
                    if stored == from {
                        result = Err(std::io::ErrorKind::StorageFull.into());
                    }
                    storage::write_all_at(&self.file, &data[from..stored], at + from as u64)?;
                    from = end;
                }
            }
            result
        }

        fn doubtful(&self) -> bool {
            true
        }

        fn free(&self) -> Option<u64> {
            let room = self.room.lock().unwrap();
            self.tells.then_some(room.free_pages * PAGE)
        }
    }

    /// One run of a download with four connections on a [`Phone`].
    struct Run {
        writer: Arc<Writer>,
        table: Arc<SegmentTable>,
        at: Vec<(usize, u64, u64)>,
    }

    fn byte(at: u64) -> u8 {
        (at % 251) as u8 + 1
    }

    impl Run {
        fn new(path: &Path, room: &Arc<Mutex<Room>>, tells: bool, table: SegmentTable) -> Run {
            let disk = Phone {
                file: storage::open_part_file(path).unwrap(),
                room: room.clone(),
                tells,
                cache: Mutex::new(Vec::new()),
            };
            let table = Arc::new(table);
            let budget = Arc::new(Semaphore::new(64 << 20));
            let writer =
                Writer::spawn_on(disk, table.clone(), budget, 64 << 20, 256 * 1024, None).unwrap();
            let mut at = Vec::new();
            for worker in 0..4 {
                let (a, _) = table.acquire(worker, false).unwrap();
                at.push((a.seg, a.cursor, table.end_of(a.seg)));
            }
            for (seg, _, end) in &mut at {
                *end = table.end_of(*seg);
            }
            Run { writer, table, at }
        }

        /// Every connection gets `n` more bytes; then the checkpoint.
        async fn get(&mut self, n: u64) -> Result<Vec<SegmentState>, EngineError> {
            for (worker, (seg, at, end)) in self.at.iter_mut().enumerate() {
                let data: Vec<u8> = (*at..(*at + n).min(*end)).map(byte).collect();
                if data.is_empty() {
                    continue;
                }
                let len = data.len() as u64;
                let permit = self.writer.reserve(data.len()).await?;
                self.table.advance(*seg, worker as WorkerId, *at, len);
                self.writer
                    .submit(worker as WorkerId, *seg, *at, data.into(), permit)?;
                *at += len;
            }
            self.writer.flush(true).await
        }
    }

    const TOTAL: u64 = 16 << 20;

    fn phone(dir: &Path) -> (PathBuf, Arc<Mutex<Room>>) {
        let path = dir.join("p.prismpart");
        drop(storage::create_part_file(&path, Some(TOTAL), true).unwrap());
        let room = Room {
            free_pages: 1 << 20,
            pages: Default::default(),
        };
        (path, Arc::new(Mutex::new(room)))
    }

    /// Goes on from `states` with room again, and looks for holes in the finished file.
    async fn finish_and_check(path: &Path, room: &Arc<Mutex<Room>>, states: &[SegmentState]) {
        room.lock().unwrap().free_pages = 1 << 20;
        let table = SegmentTable::from_states(states, TOTAL, 1 << 20);
        let mut run = Run::new(path, room, true, table);
        run.get(TOTAL).await.unwrap();
        run.writer.close(true).await.unwrap();
        let got = std::fs::read(path).unwrap();
        assert_eq!(got.len() as u64, TOTAL);
        let bad = (0..TOTAL).filter(|i| got[*i as usize] != byte(*i)).count();
        assert_eq!(bad, 0, "the finished file has {bad} wrong bytes");
    }

    /// The disk fills up between two checkpoints: the next one succeeds with everything lost, and
    /// only the one after it fails. The resume begins before both.
    #[tokio::test]
    async fn a_sync_that_lied_before_the_error_leaves_no_hole() {
        let dir = tempfile::tempdir().unwrap();
        let (path, room) = phone(dir.path());
        let table = SegmentTable::new(Some(TOTAL), 1 << 20, true);
        let mut run = Run::new(&path, &room, false, table);
        run.get(300_001).await.unwrap();
        room.lock().unwrap().free_pages = 0;
        let lie = run.get(300_001).await.expect("nobody tells");
        assert!(lie.iter().all(|s| s.pos - s.start == 600_002));
        let e = run.get(300_001).await.unwrap_err();
        assert!(matches!(e, EngineError::NoSpace { .. }), "{e:?}");
        let states = run.table.durable_states();
        let _ = run.writer.close(false).await;
        finish_and_check(&path, &room, &states).await;
    }

    /// The same, but there is room again before anything fails: the free space gives it away.
    #[tokio::test]
    async fn a_sync_with_no_room_left_is_not_believed() {
        let dir = tempfile::tempdir().unwrap();
        let (path, room) = phone(dir.path());
        let table = SegmentTable::new(Some(TOTAL), 1 << 20, true);
        let mut run = Run::new(&path, &room, true, table);
        run.get(300_001).await.unwrap();
        room.lock().unwrap().free_pages = 0;
        let mut result = run.get(300_001).await;
        room.lock().unwrap().free_pages = 1 << 20;
        if result.is_ok() {
            result = run.get(300_001).await;
        }
        let states = result.unwrap_or_else(|e| {
            assert!(matches!(e, EngineError::NoSpace { .. }), "{e:?}");
            run.table.durable_states()
        });
        let _ = run.writer.close(false).await;
        finish_and_check(&path, &room, &states).await;
    }

    /// An almost full disk is no reason to fail when everything is on it already.
    #[tokio::test]
    async fn a_finished_file_closes_on_a_full_disk() {
        let dir = tempfile::tempdir().unwrap();
        let (path, room) = phone(dir.path());
        let table = SegmentTable::new(Some(TOTAL), 1 << 20, true);
        let mut run = Run::new(&path, &room, true, table);
        run.get(TOTAL).await.unwrap();
        room.lock().unwrap().free_pages = 0;
        run.writer.close(true).await.unwrap();
    }

    /// After a failed write the state to resume from claims nothing that wasn't synced.
    #[tokio::test]
    async fn a_failed_write_takes_back_what_was_not_synced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("w.prismpart");
        let total = 3 << 20;
        drop(storage::create_part_file(&path, Some(total), true).unwrap());
        // It can't be written: every write fails, as with a full disk.
        let file = File::open(&path).unwrap();
        let table = Arc::new(SegmentTable::new(Some(total), 1 << 20, true));
        let (a, _) = table.acquire(0, false).unwrap();
        table.advance(a.seg, 0, 0, 1000);
        table.on_flushed(a.seg, 0, 1000);
        table.on_synced(&table.durable_states());
        table.advance(a.seg, 0, 1000, 1000);
        table.on_flushed(a.seg, 1000, 1000);
        assert_eq!(table.durable_states()[0].pos, 2000);
        let budget = Arc::new(Semaphore::new(1 << 20));
        let w = Writer::spawn(file, table.clone(), budget, 1 << 20, 256 * 1024, None).unwrap();
        let permit = w.reserve(500).await.unwrap();
        w.submit(0, a.seg, 2000, Bytes::from(vec![1u8; 500]), permit)
            .unwrap();
        assert!(w.flush(true).await.is_err());
        // Nor what was synced just before.
        assert_eq!(table.durable_states()[0].pos, 0);
    }

    /// A writer that rests for `rest` over 64 MiB of an own budget, and its table.
    fn resting(dir: &Path, rest: u64, budget: usize) -> (Arc<Writer>, Arc<SegmentTable>, usize) {
        let total = 64 << 20;
        let file = storage::create_part_file(&dir.join("r.prismpart"), Some(total), true).unwrap();
        let table = Arc::new(SegmentTable::new(Some(total), 1 << 20, true));
        let permits = Arc::new(Semaphore::new(budget));
        let rest = Some(Duration::from_millis(rest));
        let w = Writer::spawn(file, table.clone(), permits, budget, 256 * 1024, rest).unwrap();
        let (a, _) = table.acquire(0, false).unwrap();
        (w, table, a.seg)
    }

    async fn put(w: &Writer, table: &SegmentTable, seg: usize, at: u64, n: u64) {
        let data: Vec<u8> = (at..at + n).map(byte).collect();
        let permit = w.reserve(data.len()).await.unwrap();
        table.advance(seg, 0, at, n);
        w.submit(0, seg, at, data.into(), permit).unwrap();
    }

    /// Whoever waits for the writer doesn't wait for the end of its rest.
    #[tokio::test]
    async fn a_resting_writer_wakes_for_whoever_waits() {
        let dir = tempfile::tempdir().unwrap();
        let (w, table, seg) = resting(dir.path(), 20_000, 32 << 20);
        let soon = Duration::from_secs(5);
        let mut at = 0;
        for _ in 0..3 {
            put(&w, &table, seg, at, 1000).await;
            // It has taken that and rests.
            tokio::time::sleep(Duration::from_millis(150)).await;
            put(&w, &table, seg, at + 1000, 1000).await;
            at += 2000;
            let states = tokio::time::timeout(soon, w.flush(true)).await.unwrap();
            assert_eq!(states.unwrap()[0].pos, at);
        }
        // A pile of data: written without anybody asking.
        put(&w, &table, seg, at, 1000).await;
        tokio::time::sleep(Duration::from_millis(150)).await;
        at += 1000;
        for _ in 0..PILE / 65536 + 1 {
            put(&w, &table, seg, at, 65536).await;
            at += 65536;
        }
        tokio::time::timeout(soon, async {
            // The last piece waits for more.
            while table.durable_states()[0].pos < PILE as u64 - (512 << 10) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the pile is written");
        put(&w, &table, seg, at, 1000).await;
        tokio::time::sleep(Duration::from_millis(150)).await;
        put(&w, &table, seg, at + 1000, 1000).await;
        tokio::time::timeout(soon, w.close(true))
            .await
            .unwrap()
            .unwrap();
        let got = std::fs::read(dir.path().join("r.prismpart")).unwrap();
        assert!((0..at + 2000).all(|i| got[i as usize] == byte(i)));

        let dir = tempfile::tempdir().unwrap();
        let (w, table, seg) = resting(dir.path(), 20_000, 32 << 20);
        put(&w, &table, seg, 0, 1000).await;
        tokio::time::sleep(Duration::from_millis(150)).await;
        tokio::time::timeout(soon, w.discard()).await.unwrap();
    }

    /// With little memory left the connections would stop reading, so there is no rest then.
    #[tokio::test]
    async fn a_resting_writer_does_not_slow_a_fast_download() {
        let dir = tempfile::tempdir().unwrap();
        let (w, table, seg) = resting(dir.path(), 20_000, 2 << 20);
        tokio::time::timeout(Duration::from_secs(10), async {
            for i in 0..(48 << 20) / 65536u64 {
                put(&w, &table, seg, i * 65536, 65536).await;
            }
            w.flush(true).await.unwrap();
        })
        .await
        .expect("it waited for its rest");
        w.close(false).await.unwrap();
    }

    /// Without more data the rest is written after a while, as without a rest.
    #[tokio::test]
    async fn a_resting_writer_writes_what_lies_there() {
        let dir = tempfile::tempdir().unwrap();
        let (w, table, seg) = resting(dir.path(), 200, 32 << 20);
        put(&w, &table, seg, 0, 1000).await;
        tokio::time::sleep(Duration::from_millis(900)).await;
        assert_eq!(table.durable_states()[0].pos, 1000);
        w.close(false).await.unwrap();
    }

    #[tokio::test]
    async fn coalesces_writes_and_reports_durable_state() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("w.prismpart");
        let total = 3 << 20;
        let file = storage::create_part_file(&path, Some(total), true).unwrap();
        let table = Arc::new(SegmentTable::new(Some(total), 1 << 20, true));
        let budget = Arc::new(Semaphore::new(8 << 20));
        let w = Writer::spawn(
            file,
            table.clone(),
            budget.clone(),
            8 << 20,
            256 * 1024,
            None,
        )
        .unwrap();
        let (a, _) = table.acquire(0, false).unwrap();
        let data: Vec<u8> = (0..total).map(|i| (i % 251) as u8).collect();
        let mut off = 0u64;
        for chunk in data.chunks(10_000) {
            let permit = w.reserve(chunk.len()).await.unwrap();
            let adv = table.advance(a.seg, 0, off, chunk.len() as u64);
            w.submit(
                0,
                a.seg,
                off,
                Bytes::copy_from_slice(&chunk[..adv.accept as usize]),
                permit,
            )
            .unwrap();
            off += adv.accept;
        }
        let states = w.flush(true).await.unwrap();
        assert_eq!(states[0].pos, total);
        assert_eq!(budget.available_permits(), 8 << 20, "budget fully returned");
        w.close(true).await.unwrap();
        assert!(
            w.submit(
                0,
                0,
                0,
                Bytes::new(),
                budget.clone().acquire_owned().await.unwrap()
            )
            .is_err()
        );
        assert_eq!(std::fs::read(&path).unwrap(), data);
    }

    #[tokio::test]
    async fn restart_single_discards_previous_attempt() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("single.prismpart");
        let file = storage::create_part_file(&path, None, false).unwrap();
        let table = Arc::new(SegmentTable::new(None, 1 << 20, false));
        let budget = Arc::new(Semaphore::new(1 << 20));
        let writer =
            Writer::spawn(file, table.clone(), budget.clone(), 1 << 20, 4096, None).unwrap();
        let (assignment, _) = table.acquire(0, false).unwrap();
        let previous = Bytes::from_static(b"longer previous response");
        let previous_len = previous.len();
        let permit = writer.reserve(previous_len).await.unwrap();
        table.advance(assignment.seg, 0, 0, previous_len as u64);
        writer
            .submit(0, assignment.seg, 0, previous, permit)
            .unwrap();
        assert_eq!(
            writer.flush(false).await.unwrap()[0].pos,
            previous_len as u64
        );
        assert_eq!(std::fs::metadata(&path).unwrap().len(), previous_len as u64);

        let buffered = Bytes::from_static(b"still buffered");
        let buffered_len = buffered.len();
        let permit = writer.reserve(buffered_len).await.unwrap();
        table.advance(assignment.seg, 0, previous_len as u64, buffered_len as u64);
        writer
            .submit(0, assignment.seg, previous_len as u64, buffered, permit)
            .unwrap();
        writer.restart_single().await.unwrap();
        assert_eq!(writer.flush(false).await.unwrap()[0].pos, 0);
        assert_eq!(std::fs::metadata(&path).unwrap().len(), 0);
        assert_eq!(budget.available_permits(), 1 << 20);

        let next = Bytes::from_static(b"new");
        let permit = writer.reserve(next.len()).await.unwrap();
        table.advance(assignment.seg, 0, 0, next.len() as u64);
        writer.submit(0, assignment.seg, 0, next, permit).unwrap();
        writer.close(true).await.unwrap();
        assert_eq!(std::fs::read(path).unwrap(), b"new");
    }

    /// A cancelled-and-deleted download: buffered data is dropped, the budget comes back, and the
    /// file is closed (Windows can delete it right away).
    #[tokio::test]
    async fn discard_drops_buffers_and_closes_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("d.prismpart");
        let total = 1 << 20;
        let file = storage::create_part_file(&path, Some(total), true).unwrap();
        let table = Arc::new(SegmentTable::new(Some(total), 1 << 20, true));
        let budget = Arc::new(Semaphore::new(4 << 20));
        let w = Writer::spawn(file, table.clone(), budget.clone(), 4 << 20, 1 << 20, None).unwrap();
        let (a, _) = table.acquire(0, false).unwrap();
        let permit = w.reserve(64 * 1024).await.unwrap();
        w.submit(0, a.seg, 0, Bytes::from(vec![7u8; 64 * 1024]), permit)
            .unwrap();
        w.discard().await;
        assert_eq!(budget.available_permits(), 4 << 20, "budget fully returned");
        assert!(
            w.submit(
                0,
                0,
                0,
                Bytes::new(),
                budget.clone().acquire_owned().await.unwrap()
            )
            .is_err()
        );
        std::fs::remove_file(&path).expect("the file is closed and can be deleted");
        // Discarding twice (or after close) is harmless.
        w.discard().await;
    }

    /// #70: a paused (or failed, or kept) download stays sparse. Clearing the flag made NTFS
    /// write zeros over everything not downloaded yet: minutes of disk writes on a big file.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_paused_part_file_stays_sparse_and_a_finished_one_does_not() {
        use std::os::windows::fs::MetadataExt;
        const SPARSE: u32 = 0x200; // FILE_ATTRIBUTE_SPARSE_FILE
        let sparse =
            |p: &std::path::Path| std::fs::metadata(p).unwrap().file_attributes() & SPARSE != 0;
        let dir = tempfile::tempdir().unwrap();

        let path = dir.path().join("p.prismpart");
        let total = 4u64 << 30;
        let file = storage::create_part_file(&path, Some(total), true).unwrap();
        if !sparse(&path) {
            return; // A file system without sparse files (FAT): nothing to check.
        }
        let table = Arc::new(SegmentTable::new(Some(total), 1 << 20, true));
        let budget = Arc::new(Semaphore::new(4 << 20));
        let w = Writer::spawn(file, table.clone(), budget, 4 << 20, 1 << 20, None).unwrap();
        let (a, _) = table.acquire(0, false).unwrap();
        let permit = w.reserve(64 * 1024).await.unwrap();
        w.submit(0, a.seg, 0, Bytes::from(vec![7u8; 64 * 1024]), permit)
            .unwrap();
        w.flush(true).await.unwrap();
        let started = std::time::Instant::now();
        w.close(false).await.unwrap();
        assert!(sparse(&path), "a paused part file keeps its sparse flag");
        assert!(
            started.elapsed() < std::time::Duration::from_secs(5),
            "closing wrote no zeros"
        );
        assert_eq!(std::fs::metadata(&path).unwrap().len(), total);

        let done = dir.path().join("d.prismpart");
        let total = 1u64 << 20;
        let file = storage::create_part_file(&done, Some(total), true).unwrap();
        let table = Arc::new(SegmentTable::new(Some(total), 1 << 20, true));
        let budget = Arc::new(Semaphore::new(4 << 20));
        let w = Writer::spawn(file, table.clone(), budget, 4 << 20, 1 << 20, None).unwrap();
        let (a, _) = table.acquire(0, false).unwrap();
        let permit = w.reserve(total as usize).await.unwrap();
        w.submit(0, a.seg, 0, Bytes::from(vec![1u8; total as usize]), permit)
            .unwrap();
        w.close(true).await.unwrap();
        assert!(!sparse(&done), "a finished file is no longer sparse");
    }
}
