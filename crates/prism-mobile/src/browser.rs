//! Prism Browser's memory and judgement: tabs, bookmarks, history, what to do with the text in
//! the address bar, which of a page's requests are videos, which links are files, and which
//! addresses are ads. The pages themselves are the system's web view.

use crate::tube::Notice;
use crate::types::*;
use crate::{Prism, fail};
use parking_lot::Mutex;
use prism_tube::library::{LibraryState, file};
use rusqlite::{Connection, InterruptHandle, OpenFlags, OptionalExtension, params};
use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::runtime::Handle;
use tokio::sync::oneshot;

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Tab {
    pub id: String,
    pub url: String,
    pub title: String,
    pub icon: Option<String>,
    pub desktop: bool,
    /// The web view's own state (scroll, back and forward), as text.
    pub state: Option<String>,
    pub used_at: i64,
    /// Never saved, whoever passes it.
    #[uniffi(default = false)]
    pub private: bool,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Bookmark {
    pub id: i64,
    pub url: String,
    pub title: String,
    pub host: String,
    /// Shown on the start page.
    pub pinned: bool,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Visit {
    pub id: i64,
    pub url: String,
    pub title: String,
    pub host: String,
    pub at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SuggestionKind {
    Bookmark,
    History,
    Search,
    Address,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Suggestion {
    pub kind: SuggestionKind,
    pub title: String,
    pub url: String,
}

/// A video, a stream or a file a page loads or links to.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PageFind {
    pub url: String,
    pub name: String,
    pub kind: FindKind,
    pub size: Option<u64>,
    /// "1080p", when the page says.
    pub label: Option<String>,
    pub icon: String,
    pub tint: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FindKind {
    /// The page itself is a video's page: yt-dlp knows it.
    VideoPage,
    /// HLS or DASH.
    Stream,
    Video,
    Audio,
    Image,
    File,
}

/// What the page's script saw: a link or something the page plays or shows.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PageLink {
    pub url: String,
    pub text: Option<String>,
    /// "a", "img", "video", "audio", "source", "request".
    pub tag: String,
    pub mime: Option<String>,
    pub size: Option<u64>,
    /// Seconds, for a playing video.
    pub duration: Option<f64>,
}

/// Prism Browser's database. A handle: a job takes it along to another thread.
#[derive(Clone)]
pub(crate) struct Store(Arc<Shared>);

type Job = Box<dyn FnOnce(&mut Connection) + Send>;

struct Shared {
    path: PathBuf,
    /// For changes and short reading. A search through the whole history opens its own.
    db: Mutex<Connection>,
    state: Mutex<LibraryState>,
    /// One look after the file at a time, see [`Store::reopen`].
    reopening: Mutex<()>,
    /// The app has read that the store was started over.
    told: AtomicBool,
    /// See [`Store::start`].
    jobs: Mutex<VecDeque<Job>>,
    typing: Mutex<Typing>,
    /// The app hasn't read the saved tabs yet, so those it opens meanwhile can't replace them.
    unread: AtomicBool,
    /// The mark of the last links offered from the clipboard.
    offered: Mutex<Option<String>>,
}

/// The search for suggestions: with the next letter the one before isn't needed any more.
#[derive(Default)]
struct Typing {
    newest: u64,
    running: Option<InterruptHandle>,
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS tabs (
  id TEXT PRIMARY KEY, url TEXT NOT NULL, title TEXT NOT NULL, icon TEXT,
  desktop INTEGER NOT NULL DEFAULT 0, state TEXT, used_at INTEGER NOT NULL,
  position INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS bookmarks (
  id INTEGER PRIMARY KEY, url TEXT NOT NULL UNIQUE, title TEXT NOT NULL,
  pinned INTEGER NOT NULL DEFAULT 1, position INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS history (
  id INTEGER PRIMARY KEY, url TEXT NOT NULL, title TEXT NOT NULL, at INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS history_at ON history(at);
CREATE INDEX IF NOT EXISTS history_url ON history(url);
CREATE TABLE IF NOT EXISTS memory (key TEXT PRIMARY KEY, value TEXT NOT NULL);
";
/// Says in the table `memory` that this file replaced a damaged one, and whether anything of it
/// could be saved. Every start mentions it until the app has read it: the one that found the
/// damage may have been for something else.
const STARTED_OVER: &str = "startedOver";
const REPAIRED: &str = "repaired";
const REPAIRED_IN_PART: &str = "repairedInPart";
/// What a repair saves.
const TABLES: &[file::Table] = &[
    file::Table {
        name: "bookmarks",
        // An address without its title is still a bookmark.
        key: Some("url"),
    },
    file::Table {
        name: "tabs",
        key: None,
    },
    file::Table {
        name: "history",
        key: None,
    },
    file::Table {
        name: "memory",
        key: None,
    },
];
/// Days a visited page stays in the history.
const HISTORY_DAYS: i64 = 90;

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn is_full(e: &rusqlite::Error) -> bool {
    e.sqlite_error_code() == Some(rusqlite::ErrorCode::DiskFull)
}

fn db_error(e: rusqlite::Error) -> PrismError {
    if is_full(&e) {
        return fail("There isn't enough space on the device.", Fix::FreeSpace);
    }
    // The texts for downloads would talk about their list and their folder.
    let (key, fix) = if file::is_damaged(&e) {
        (
            "A part of the file with your bookmarks and tabs is damaged. Prism is repairing it, try it again.",
            Fix::Retry,
        )
    } else {
        ("Something went wrong. Try it again.", Fix::Retry)
    };
    tracing::warn!("the browser's database: {e}");
    PrismError::Failed {
        text: Text::new(key),
        detail: Some(crate::diag::redact(&e.to_string())),
        fix,
    }
}

fn prepare(c: Connection) -> rusqlite::Result<Connection> {
    c.busy_timeout(std::time::Duration::from_secs(3))?;
    c.pragma_update(None, "journal_mode", "WAL")?;
    c.pragma_update(None, "synchronous", "NORMAL")?;
    // What the user clears from the history doesn't stay in unused parts of the file.
    c.pragma_update(None, "secure_delete", true)?;
    c.execute_batch(SCHEMA)?;
    let version: i64 = c.pragma_query_value(None, "user_version", |r| r.get(0))?;
    if version < 1 {
        c.pragma_update(None, "user_version", 1)?;
    }
    // Only a tidying: a store that can be read but not written is still worth showing.
    if let Err(e) = c.execute(
        "DELETE FROM history WHERE at < ?1",
        [now() - HISTORY_DAYS * 86_400_000],
    ) {
        tracing::warn!("old visits stay for now: {e}");
    }
    Ok(c)
}

/// The database in its file. Only a damaged one is replaced, by a new one with all that can still
/// be read.
fn connect(path: &Path) -> rusqlite::Result<(Connection, LibraryState)> {
    match open(path) {
        Ok(c) => {
            // Trouble with the mark is no reason to do without the rest.
            let marked = |name: &str| {
                c.prepare("SELECT 1 FROM memory WHERE key = ?1")
                    .and_then(|mut q| q.exists([name]))
                    .unwrap_or(false)
            };
            let state = if marked(STARTED_OVER) {
                LibraryState::StartedOver
            } else if marked(REPAIRED_IN_PART) {
                LibraryState::Repaired { whole: false }
            } else if marked(REPAIRED) {
                LibraryState::Repaired { whole: true }
            } else {
                LibraryState::Saved
            };
            Ok((c, state))
        }
        Err(e) if file::is_damaged(&e) => start_over(path, e),
        Err(e) => Err(e),
    }
}

fn open(path: &Path) -> rusqlite::Result<Connection> {
    let c = prepare(file::open(path)?)?;
    carry_out(path, &c)?;
    Ok(c)
}

fn io_error(e: std::io::Error) -> rusqlite::Error {
    let code = if e.kind() == std::io::ErrorKind::StorageFull {
        rusqlite::ffi::SQLITE_FULL
    } else {
        rusqlite::ffi::SQLITE_CANTOPEN
    };
    rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(code), Some(e.to_string()))
}

/// Clears what the user wanted cleared while the file couldn't be opened.
fn carry_out(path: &Path, c: &Connection) -> rusqlite::Result<()> {
    let wishes = file::wishes(path);
    if wishes.is_empty() {
        return Ok(());
    }
    for w in &wishes {
        c.execute(
            "DELETE FROM history WHERE at BETWEEN ?1 AND ?2",
            [w.since, w.at],
        )?;
    }
    tidy_up(c);
    if wishes.iter().any(|w| w.since <= 0) {
        file::forget_aside(path);
    }
    file::wishes_done(path).map_err(io_error)
}

/// Makes a new file with everything the damaged one still gives.
fn start_over(path: &Path, why: rusqlite::Error) -> rusqlite::Result<(Connection, LibraryState)> {
    tracing::error!("browser.db is damaged: {why}");
    let state = |r: file::Rescue| match r {
        file::Rescue { rows: 0, whole } if !whole => LibraryState::StartedOver,
        file::Rescue { whole, .. } => LibraryState::Repaired { whole },
    };
    let mark = |c: &Connection, state: LibraryState, kept: &str| {
        let name = match state {
            LibraryState::Repaired { whole: true } => REPAIRED,
            LibraryState::Repaired { whole: false } => REPAIRED_IN_PART,
            _ => STARTED_OVER,
        };
        untold(c)?;
        c.execute(
            "INSERT OR REPLACE INTO memory(key, value) VALUES (?1, ?2)",
            [name, kept],
        )
    };
    let create = |c: &mut Connection| {
        c.execute_batch(SCHEMA)?;
        c.pragma_update(None, "user_version", 1)
    };
    let repaired = file::repair(path, TABLES, create, |c, rescue, kept| {
        mark(c, state(rescue), kept).map(|_| ())
    });
    match repaired {
        Ok(rescue) => {
            tracing::warn!("browser.db is repaired: {rescue:?}");
            Ok((open(path)?, state(rescue)))
        }
        // Another time it may work, the damaged file waits.
        Err(e) if e.may_pass() => Err(match e {
            file::RepairError::Db(e) => e,
            file::RepairError::File(e) => io_error(e),
        }),
        Err(e) => {
            tracing::error!("browser.db can't be repaired: {e}");
            let kept = file::put_aside(path).map_err(io_error)?;
            let kept = kept.file_name().unwrap_or_default().to_string_lossy();
            let c = open(path)?;
            if let Err(e) = mark(&c, LibraryState::StartedOver, &kept) {
                tracing::warn!("only this start says that the file is new: {e}");
            }
            Ok((c, LibraryState::StartedOver))
        }
    }
}

/// Takes away the mark about a damaged file.
fn untold(c: &Connection) -> rusqlite::Result<usize> {
    c.execute(
        "DELETE FROM memory WHERE key IN (?1, ?2, ?3)",
        [STARTED_OVER, REPAIRED, REPAIRED_IN_PART],
    )
}

impl Store {
    /// Whatever happens to the file, the app starts: when it can't be opened, it's left as it is
    /// and the store is only in the memory, see [`Self::reopen`].
    pub fn open(dir: &Path) -> anyhow::Result<Self> {
        let path = dir.join("browser.db");
        let (db, state) = connect(&path).or_else(|e| {
            tracing::error!("browser.db doesn't open, going on without it: {e}");
            let no_space = is_full(&e);
            let db = prepare(Connection::open_in_memory()?)?;
            Ok::<_, rusqlite::Error>((db, LibraryState::Temporary { no_space }))
        })?;
        let offered = db.query_row(
            "SELECT value FROM memory WHERE key = 'clipboard'",
            [],
            |r| r.get(0),
        );
        Ok(Self(Arc::new(Shared {
            path,
            db: Mutex::new(db),
            state: Mutex::new(state),
            reopening: Mutex::default(),
            told: AtomicBool::new(false),
            jobs: Mutex::default(),
            typing: Mutex::default(),
            unread: AtomicBool::new(true),
            offered: Mutex::new(offered.ok()),
        })))
    }

    /// Never waits.
    fn state(&self) -> LibraryState {
        *self.0.state.lock()
    }

    fn is_temporary(&self) -> bool {
        matches!(self.state(), LibraryState::Temporary { .. })
    }

    /// Tries the file of a temporary store again and takes along what was added meanwhile. True
    /// when the store is the saved one from now on.
    fn reopen(&self) -> rusqlite::Result<bool> {
        // Two at once would put aside even the new file the other one has just made.
        let _one = self.0.reopening.lock();
        if !self.is_temporary() {
            return Ok(false);
        }
        let (mut file, state) = connect(&self.0.path).inspect_err(|e| {
            let no_space = is_full(e);
            *self.0.state.lock() = LibraryState::Temporary { no_space };
        })?;
        let mut db = self.0.db.lock();
        // Now nobody can add another one.
        carry_out(&self.0.path, &file)?;
        carry(&db, &mut file)?;
        *db = file;
        self.0.unread.store(true, Ordering::SeqCst);
        *self.0.state.lock() = state;
        Ok(true)
    }

    /// Looks through the whole file and repairs it when a part of it can't be read. True: it was
    /// repaired, so everything shown should be read again.
    pub(crate) fn mend(&self) -> rusqlite::Result<bool> {
        let _one = self.0.reopening.lock();
        if self.is_temporary() || file::is_healthy(&self.0.path) {
            return Ok(false);
        }
        let mut db = self.0.db.lock();
        // A file in use can't be replaced everywhere.
        *db = prepare(Connection::open_in_memory()?)?;
        let why = rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CORRUPT),
            None,
        );
        let (file, state) = start_over(&self.0.path, why).inspect_err(|e| {
            let no_space = is_full(e);
            *self.0.state.lock() = LibraryState::Temporary { no_space };
        })?;
        *db = file;
        self.0.told.store(false, Ordering::SeqCst);
        *self.0.state.lock() = state;
        Ok(true)
    }

    /// The error for the user. Damage is repaired at once, so trying it again helps.
    async fn failed(&self, handle: &Handle, e: rusqlite::Error) -> PrismError {
        if file::is_damaged(&e) {
            let me = self.clone();
            match handle.spawn_blocking(move || me.mend()).await {
                Ok(Ok(_)) => {}
                Ok(Err(e)) => tracing::error!("browser.db isn't repaired: {e}"),
                Err(e) => tracing::error!("the repair of browser.db broke: {e}"),
            }
        }
        db_error(e)
    }

    /// Gives the database a job, off the async threads. The jobs are done in the order they came
    /// and always to the end: a screen that closes loses neither the tabs it saved nor their
    /// order.
    fn start(
        &self,
        handle: &Handle,
        job: impl FnOnce(&mut Connection) + Send + 'static,
    ) -> tokio::task::JoinHandle<()> {
        self.0.jobs.lock().push_back(Box::new(job));
        let me = self.clone();
        handle.spawn_blocking(move || me.work())
    }

    fn work(&self) {
        let mut db = self.0.db.lock();
        let next = || self.0.jobs.lock().pop_front();
        while let Some(job) = next() {
            // The jobs behind a broken one have nothing to do with it.
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job(&mut db))).is_err() {
                tracing::error!("a job of the browser's database broke");
            }
        }
    }

    /// [`Self::start`] with a result.
    async fn call<T: Send + 'static>(
        &self,
        handle: &Handle,
        f: impl FnOnce(&mut Connection) -> rusqlite::Result<T> + Send + 'static,
    ) -> Result<T, PrismError> {
        let (done, mut result) = oneshot::channel();
        let work = self.start(handle, move |db| {
            let _ = done.send(f(db));
        });
        // Another thread may do the job, but this one ends only after it.
        let _ = work.await;
        match result.try_recv() {
            Ok(Ok(v)) => Ok(v),
            Ok(Err(e)) => Err(self.failed(handle, e).await),
            Err(_) => Err(fail("Something went wrong. Try it again.", Fix::Retry)),
        }
    }

    /// A search through everything. It has its own connection, so neither a page being opened nor
    /// the tabs being saved wait for it. `typing`: only the newest such search is finished.
    async fn search<T: Default + Send + 'static>(
        &self,
        handle: &Handle,
        typing: bool,
        f: impl FnOnce(&Connection) -> rusqlite::Result<T> + Send + 'static,
    ) -> Result<T, PrismError> {
        let number = {
            let mut t = self.0.typing.lock();
            t.newest += u64::from(typing);
            if typing && let Some(old) = t.running.take() {
                old.interrupt();
            }
            t.newest
        };
        let me = self.clone();
        let done = handle.spawn_blocking(move || {
            let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
            let own = (!me.is_temporary())
                .then(|| Connection::open_with_flags(&me.0.path, flags))
                .and_then(Result::ok);
            let Some(own) = own else {
                return f(&me.0.db.lock());
            };
            own.busy_timeout(std::time::Duration::from_secs(3))?;
            if typing {
                let mut t = me.0.typing.lock();
                if t.newest != number {
                    return Ok(T::default());
                }
                t.running = Some(own.get_interrupt_handle());
            }
            f(&own)
        });
        match done.await {
            Ok(Ok(v)) => Ok(v),
            Ok(Err(e)) => Err(self.failed(handle, e).await),
            Err(_) => Err(fail("Something went wrong. Try it again.", Fix::Retry)),
        }
    }

    pub fn flush(&self) {
        self.work();
        let _ = self
            .0
            .db
            .lock()
            .query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |_| Ok(()));
    }

    /// `db` is this store's own, locked: the file can't come back between the two steps.
    fn clear_history(&self, db: &Connection, since: i64) -> rusqlite::Result<()> {
        db.execute("DELETE FROM history WHERE at >= ?1", [since])?;
        tidy_up(db);
        if self.is_temporary() {
            file::wish(&self.0.path, "history", since).map_err(io_error)?;
        }
        // The copy of a damaged file has the old visits too.
        if since <= 0 {
            file::forget_aside(&self.0.path);
        }
        Ok(())
    }

    /// Whether the clipboard's `text` is offered for the first time; remembers it. The app asks on
    /// its main thread, so it's written with the next job, or when the app goes to the background.
    pub fn offer_once(&self, text: &str) -> bool {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut h = DefaultHasher::new();
        text.hash(&mut h);
        let mark = h.finish().to_string();
        let mut last = self.0.offered.lock();
        if last.as_deref() == Some(&mark) {
            return false;
        }
        *last = Some(mark.clone());
        self.0.jobs.lock().push_back(Box::new(move |db| {
            let _ = db.execute(
                "INSERT OR REPLACE INTO memory(key, value) VALUES ('clipboard', ?1)",
                [mark],
            );
        }));
        true
    }
}

/// Moves what a temporary store collected into the real one that opened after all.
fn carry(from: &Connection, to: &mut Connection) -> rusqlite::Result<()> {
    let tx = to.transaction()?;
    for b in bookmarks(from)? {
        tx.execute(
            "INSERT OR IGNORE INTO bookmarks(url, title, pinned, position)
             VALUES (?1, ?2, ?3, (SELECT IFNULL(MAX(position), 0) + 1 FROM bookmarks))",
            params![b.url, b.title, b.pinned],
        )?;
    }
    for v in history(from, "", u32::MAX, 0)? {
        tx.execute(
            "INSERT INTO history(url, title, at) VALUES (?1, ?2, ?3)",
            params![v.url, v.title, v.at],
        )?;
    }
    // The saved tabs keep their places.
    save_tabs(&tx, &tabs(from)?, behind_tabs(&tx)?)?;
    tx.commit()
}

/// The place behind all saved tabs.
fn behind_tabs(db: &Connection) -> rusqlite::Result<i64> {
    db.query_row("SELECT IFNULL(MAX(position), -1) + 1 FROM tabs", [], |r| {
        r.get(0)
    })
}

fn tabs(db: &Connection) -> rusqlite::Result<Vec<Tab>> {
    let mut s = db.prepare(
        "SELECT id, url, title, icon, desktop, state, used_at FROM tabs ORDER BY position",
    )?;
    let rows = s.query_map([], |r| {
        Ok(Tab {
            id: r.get(0)?,
            url: r.get(1)?,
            title: r.get(2)?,
            icon: r.get(3)?,
            desktop: r.get(4)?,
            state: r.get(5)?,
            used_at: r.get(6)?,
            private: false,
        })
    })?;
    rows.collect()
}

fn save_tabs(db: &Connection, tabs: &[Tab], first: i64) -> rusqlite::Result<()> {
    let mut s = db.prepare(
        "INSERT OR REPLACE INTO tabs(id, url, title, icon, desktop, state, used_at, position)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
    )?;
    for (t, position) in tabs.iter().filter(|t| !t.private).zip(first..) {
        s.execute(params![
            t.id, t.url, t.title, t.icon, t.desktop, t.state, t.used_at, position
        ])?;
    }
    Ok(())
}

fn bookmarks(db: &Connection) -> rusqlite::Result<Vec<Bookmark>> {
    let mut s = db.prepare("SELECT id, url, title, pinned FROM bookmarks ORDER BY position, id")?;
    let rows = s.query_map([], |r| {
        let url: String = r.get(1)?;
        let title: String = r.get(2)?;
        let host = host_of(&url);
        Ok(Bookmark {
            id: r.get(0)?,
            // Empty after a repair that saved only the address.
            title: if title.is_empty() {
                host.clone()
            } else {
                title
            },
            host,
            url,
            pinned: r.get(3)?,
        })
    })?;
    rows.collect()
}

fn history(db: &Connection, query: &str, limit: u32, offset: u32) -> rusqlite::Result<Vec<Visit>> {
    let mut s = db.prepare(
        "SELECT id, url, title, at FROM history
         WHERE ?1 = '' OR url LIKE ?2 ESCAPE '\\' OR title LIKE ?2 ESCAPE '\\'
         ORDER BY at DESC LIMIT ?3 OFFSET ?4",
    )?;
    let rows = s.query_map(params![query, like(query), limit, offset], |r| {
        let url: String = r.get(1)?;
        Ok(Visit {
            id: r.get(0)?,
            host: host_of(&url),
            url,
            title: r.get(2)?,
            at: r.get(3)?,
        })
    })?;
    rows.collect()
}

fn visited(db: &Connection, url: &str, title: &str) -> rusqlite::Result<()> {
    // The same page loaded again within half an hour is one visit.
    let n = db.execute(
        "UPDATE history SET at = ?1, title = ?2 WHERE url = ?3 AND at > ?4",
        params![now(), title, url, now() - 1_800_000],
    )?;
    if n == 0 {
        db.execute(
            "INSERT INTO history(url, title, at) VALUES (?1, ?2, ?3)",
            params![url, title, now()],
        )?;
    }
    Ok(())
}

/// Deleted rows leave also the file next to the database that waits to be written into it.
fn tidy_up(db: &Connection) {
    let _ = db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
}

/// Pages fitting what's typed, bookmarks first, then the most visited.
fn matching(db: &Connection, query: &str, limit: u32) -> rusqlite::Result<Vec<Suggestion>> {
    let mut out = Vec::new();
    for (kind, sql) in [
        (
            SuggestionKind::Bookmark,
            "SELECT url, title FROM bookmarks
             WHERE url LIKE ?1 ESCAPE '\\' OR title LIKE ?1 ESCAPE '\\' LIMIT ?2",
        ),
        (
            SuggestionKind::History,
            "SELECT url, title FROM history
             WHERE url LIKE ?1 ESCAPE '\\' OR title LIKE ?1 ESCAPE '\\'
             GROUP BY url ORDER BY COUNT(*) DESC, MAX(at) DESC LIMIT ?2",
        ),
    ] {
        let mut s = db.prepare(sql)?;
        let rows = s.query_map(params![like(query), limit], |r| {
            Ok(Suggestion {
                kind,
                url: r.get(0)?,
                title: r.get(1)?,
            })
        })?;
        for r in rows {
            let r = r?;
            if !out.iter().any(|o: &Suggestion| o.url == r.url) {
                out.push(r);
            }
        }
    }
    out.truncate(limit as usize);
    Ok(out)
}

fn like(q: &str) -> String {
    let q = q
        .trim()
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_");
    format!("%{q}%")
}

/// Search engines: id, address of a search, address of its suggestions.
const ENGINES: &[(&str, &str, &str)] = &[
    (
        "google",
        "https://www.google.com/search?q=%s",
        "https://suggestqueries.google.com/complete/search?client=firefox&q=%s",
    ),
    (
        "seznam",
        "https://search.seznam.cz/?q=%s",
        "https://suggest.seznam.cz/fulltext_ff?phrase=%s",
    ),
    (
        "duckduckgo",
        "https://duckduckgo.com/?q=%s",
        "https://duckduckgo.com/ac/?type=list&q=%s",
    ),
    (
        "bing",
        "https://www.bing.com/search?q=%s",
        "https://api.bing.com/osjson.aspx?query=%s",
    ),
];

fn fill(template: &str, q: &str) -> String {
    let q: String = url::form_urlencoded::byte_serialize(q.trim().as_bytes()).collect();
    template.replace("%s", &q)
}

/// The address the text of the address bar means, or `None` for a search.
fn address(input: &str) -> Option<String> {
    let t = input.trim();
    if t.is_empty() || t.contains(char::is_whitespace) {
        return None;
    }
    let lower = t.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return url::Url::parse(t)
            .ok()
            .filter(|u| u.host_str().is_some())
            .map(|u| u.to_string());
    }
    if lower == "about:blank" {
        return Some(lower);
    }
    // Never a scheme that runs code or opens files.
    if t.split_once(':').is_some_and(|(s, rest)| {
        !s.contains('.') && s != "localhost" && !rest.starts_with(|c: char| c.is_ascii_digit())
    }) {
        return None;
    }
    let u = url::Url::parse(&format!("https://{t}")).ok()?;
    // "jan@seznam.cz" is a mail address to search for, not a site to send somebody's name to.
    if !u.username().is_empty() || u.password().is_some() {
        return None;
    }
    let host = u.host_str()?;
    let name = host.rsplit('.').next().unwrap_or("");
    // As typed: the parser would make 3.0.0.14 out of "3.14".
    let typed = t.split(['/', ':', '?', '#']).next().unwrap_or("");
    let looks_like_host = typed.parse::<std::net::Ipv4Addr>().is_ok()
        || host == "localhost"
        || (host.contains('.') && name.len() >= 2 && name.chars().any(char::is_alphabetic));
    if !looks_like_host {
        return None;
    }
    // Devices at home rarely have a certificate.
    let local = host == "localhost"
        || host
            .parse::<std::net::Ipv4Addr>()
            .is_ok_and(|ip| ip.is_private() || ip.is_loopback());
    Some(if local {
        format!("http://{t}")
    } else {
        u.to_string()
    })
}

fn extension(url: &str) -> Option<String> {
    let u = url::Url::parse(url).ok()?;
    let name = u.path_segments()?.next_back()?.to_string();
    let (stem, ext) = name.rsplit_once('.')?;
    let ext = ext.to_ascii_lowercase();
    (!stem.is_empty() && ext.len() <= 5 && ext.chars().all(|c| c.is_ascii_alphanumeric()))
        .then_some(ext)
}

const VIDEO_EXT: &[&str] = &[
    "mp4", "m4v", "webm", "mov", "mkv", "avi", "flv", "ogv", "3gp",
];
const AUDIO_EXT: &[&str] = &[
    "mp3", "m4a", "aac", "ogg", "oga", "opus", "flac", "wav", "weba",
];
const IMAGE_EXT: &[&str] = &[
    "jpg", "jpeg", "png", "gif", "webp", "avif", "heic", "bmp", "tiff",
];

/// What a request of a page is, when it's worth offering.
fn classify(l: &PageLink) -> Option<FindKind> {
    let lower = l.url.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return None;
    }
    let mime = l
        .mime
        .as_deref()
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let ext = extension(&l.url).unwrap_or_default();
    let ext = ext.as_str();
    if ext == "m3u8" || ext == "mpd" || mime.contains("mpegurl") || mime == "application/dash+xml" {
        return Some(FindKind::Stream);
    }
    // Pieces of a stream, not files.
    if matches!(ext, "ts" | "m4s" | "cmfv" | "cmfa" | "aac" if l.tag == "request")
        || mime == "video/mp2t"
        || mime == "video/iso.segment"
    {
        return None;
    }
    if VIDEO_EXT.contains(&ext) || mime.starts_with("video/") {
        return Some(FindKind::Video);
    }
    if AUDIO_EXT.contains(&ext) || mime.starts_with("audio/") {
        return Some(FindKind::Audio);
    }
    if IMAGE_EXT.contains(&ext) || (l.tag == "img" && mime.starts_with("image/")) {
        return Some(FindKind::Image);
    }
    None
}

/// Hosts that serve ads or follow people around the web. Prism's own short list, off unless
/// turned on; a subdomain counts too.
const AD_HOSTS: &[&str] = &[
    "doubleclick.net",
    "googlesyndication.com",
    "googleadservices.com",
    "google-analytics.com",
    "googletagservices.com",
    "googletagmanager.com",
    "adservice.google.com",
    "2mdn.net",
    "adnxs.com",
    "adsrvr.org",
    "criteo.com",
    "criteo.net",
    "taboola.com",
    "outbrain.com",
    "pubmatic.com",
    "rubiconproject.com",
    "openx.net",
    "casalemedia.com",
    "indexww.com",
    "smartadserver.com",
    "adform.net",
    "amazon-adsystem.com",
    "advertising.com",
    "adroll.com",
    "scorecardresearch.com",
    "quantserve.com",
    "quantcount.com",
    "moatads.com",
    "adsafeprotected.com",
    "hotjar.com",
    "mouseflow.com",
    "fullstory.com",
    "clarity.ms",
    "mixpanel.com",
    "segment.io",
    "amplitude.com",
    "chartbeat.com",
    "chartbeat.net",
    "newrelic.com",
    "nr-data.net",
    "bluekai.com",
    "krxd.net",
    "demdex.net",
    "omtrdc.net",
    "everesttech.net",
    "rlcdn.com",
    "agkn.com",
    "bidswitch.net",
    "sharethrough.com",
    "teads.tv",
    "triplelift.com",
    "3lift.com",
    "sovrn.com",
    "lijit.com",
    "yieldmo.com",
    "gumgum.com",
    "media.net",
    "zemanta.com",
    "revcontent.com",
    "mgid.com",
    "propellerads.com",
    "popads.net",
    "popcash.net",
    "adsterra.com",
    "exoclick.com",
    "juicyads.com",
    "trafficjunky.net",
    "exosrv.com",
    "adcolony.com",
    "applovin.com",
    "unityads.unity3d.com",
    "analytics.tiktok.com",
    "ads-twitter.com",
    "static.ads-twitter.com",
    "bat.bing.com",
    "ads.linkedin.com",
    "snap.licdn.com",
    "sc-static.net",
    "imedia.cz",
    "sspinit.imedia.cz",
    "gemius.pl",
    "toplist.cz",
    "adocean.pl",
    "adocean.cz",
    "performax.cz",
    "r2b2.cz",
    "r2b2.io",
    "adbox.cz",
    "bbelements.com",
    "ibillboard.com",
    "caroda.io",
    "onetag-sys.com",
    "id5-sync.com",
    "liadm.com",
    "crwdcntrl.net",
    "tapad.com",
    "contextweb.com",
    "33across.com",
    "spotxchange.com",
    "springserve.com",
    "freewheel.tv",
    "stickyadstv.com",
    "zedo.com",
    "undertone.com",
    "adhese.com",
    "seedtag.com",
    "loopme.me",
    "inmobi.com",
    "mopub.com",
    "chartboost.com",
    "vungle.com",
    "appsflyer.com",
    "adjust.com",
    "branch.io",
    "onesignal.com",
    "pushwoosh.com",
    "izooto.com",
    "histats.com",
    "statcounter.com",
];

fn is_ad(host: &str) -> bool {
    let host = host.trim_start_matches("www.");
    AD_HOSTS
        .iter()
        .any(|a| host == *a || host.strip_suffix(a).is_some_and(|rest| rest.ends_with('.')))
}

/// The last two labels ("example.co.uk" counts as one site with "co.uk", which only makes the
/// blocker more careful).
fn site(host: &str) -> &str {
    match host.rmatch_indices('.').nth(1) {
        Some((i, _)) => &host[i + 1..],
        None => host,
    }
}

impl Prism {
    fn engine(&self) -> (String, Option<String>) {
        let b = self.mobile.get().browser;
        if b.search_engine == "custom" && b.custom_search.contains("%s") {
            return (b.custom_search, None);
        }
        let e = ENGINES
            .iter()
            .find(|e| e.0 == b.search_engine)
            .unwrap_or(&ENGINES[0]);
        (e.1.into(), Some(e.2.into()))
    }

    /// Tabs that aren't to come back aren't kept either.
    pub(crate) fn browser_settings_changed(&self) {
        if !self.mobile.get().browser.restore_tabs {
            self.browser.start(&self.handle, |db| {
                if db.execute("DELETE FROM tabs", []).is_ok_and(|n| n > 0) {
                    tidy_up(db);
                }
            });
        }
    }
}

#[uniffi::export]
impl Prism {
    /// The page to open for the text in the address bar: an address, or a search for it.
    pub fn browser_target(&self, input: String) -> String {
        address(&input).unwrap_or_else(|| fill(&self.engine().0, &input))
    }

    /// Suggestions while typing: own pages at once, the search engine's words when they come.
    pub async fn browser_suggest(self: Arc<Self>, input: String, private: bool) -> Vec<Suggestion> {
        let me = self.clone();
        self.run(async move {
            let q = input.trim().to_string();
            if q.is_empty() {
                return Ok(Vec::new());
            }
            let mut out = Vec::new();
            if let Some(url) = address(&q) {
                out.push(Suggestion {
                    kind: SuggestionKind::Address,
                    title: q.clone(),
                    url,
                });
            }
            if !private {
                let typed = q.clone();
                let own = me
                    .browser
                    .search(&me.handle, true, move |db| matching(db, &typed, 5));
                out.extend(own.await.unwrap_or_default());
            }
            let (search, suggest) = me.engine();
            out.push(Suggestion {
                kind: SuggestionKind::Search,
                title: q.clone(),
                url: fill(&search, &q),
            });
            if let Some(api) = suggest
                && !private
                && me.mobile.get().browser.suggestions
                && address(&q).is_none()
            {
                for word in me.words(&fill(&api, &q)).await.into_iter().take(6) {
                    if word != q {
                        out.push(Suggestion {
                            kind: SuggestionKind::Search,
                            url: fill(&search, &word),
                            title: word,
                        });
                    }
                }
            }
            Ok(out)
        })
        .await
        .unwrap_or_default()
    }

    /// Something is wrong with the saved tabs, bookmarks and history, in words for the user.
    /// Answers from the memory.
    pub fn browser_notice(&self) -> Option<Notice> {
        let state = self.browser.state();
        if crate::tube::told_once(state) && !self.browser.0.told.swap(true, Ordering::SeqCst) {
            self.browser.start(&self.handle, |db| {
                if let Err(e) = untold(db) {
                    tracing::warn!("the next start mentions the new file again: {e}");
                }
            });
        }
        crate::tube::notice(
            state,
            crate::tube::Says {
                repaired: "The file with your bookmarks and tabs was damaged. Prism repaired it and nothing is missing.",
                repaired_in_part: "The file with your bookmarks and tabs was damaged. Prism saved everything it could read, but something may be missing.",
                started_over: "The file with your bookmarks and tabs was damaged, so Prism started a new one. The damaged file is kept on the device.",
                temporary: "Prism can't open your bookmarks and tabs right now. Nothing in them is lost, but what you change now is saved only when they open again.",
            },
        )
    }

    /// The button of a [`Prism::browser_notice`]. True: the saved bookmarks, history and tabs are
    /// back, together with what was added meanwhile. Read them all again, the tabs before saving
    /// any.
    pub async fn browser_reopen(self: Arc<Self>) -> Result<bool, PrismError> {
        let store = self.browser.clone();
        self.blocking(move || store.reopen().map_err(db_error))
            .await
    }

    // ----- tabs -------------------------------------------------------------------------------

    /// The tabs from last time; empty when the settings say not to bring them back. With an error
    /// they still are in the file: ask again before saving others over them.
    pub async fn browser_tabs(self: Arc<Self>) -> Result<Vec<Tab>, PrismError> {
        if self.browser.is_temporary() {
            let _ = self.clone().browser_reopen().await;
        }
        self.browser_settings_changed();
        let store = self.browser.clone();
        if !self.mobile.get().browser.restore_tabs {
            store.0.unread.store(false, Ordering::SeqCst);
            return Ok(Vec::new());
        }
        self.browser
            .call(&self.handle, move |db| {
                let saved = tabs(db)?;
                store.0.unread.store(false, Ordering::SeqCst);
                Ok(saved)
            })
            .await
    }

    /// Saves the open tabs in their order. Private ones are left out. When the tabs aren't to
    /// come back next time, none are kept. A browser opened by a link may save before it has
    /// read the tabs from last time: those stay, and the new ones come behind them.
    pub async fn browser_save_tabs(self: Arc<Self>, tabs: Vec<Tab>) -> Result<(), PrismError> {
        let me = self.clone();
        self.browser
            .call(&self.handle, move |db| {
                let tx = db.transaction()?;
                let keep = me.mobile.get().browser.restore_tabs;
                let first = if keep && me.browser.0.unread.load(Ordering::SeqCst) {
                    behind_tabs(&tx)?
                } else {
                    tx.execute("DELETE FROM tabs", [])?;
                    0
                };
                if keep {
                    save_tabs(&tx, &tabs, first)?;
                }
                tx.commit()
            })
            .await
    }

    // ----- bookmarks --------------------------------------------------------------------------

    pub async fn bookmarks(self: Arc<Self>) -> Result<Vec<Bookmark>, PrismError> {
        self.browser.call(&self.handle, |db| bookmarks(db)).await
    }

    pub async fn is_bookmarked(self: Arc<Self>, url: String) -> bool {
        self.browser
            .call(&self.handle, move |db| {
                db.query_row("SELECT 1 FROM bookmarks WHERE url = ?1", [url], |_| Ok(()))
                    .optional()
            })
            .await
            .is_ok_and(|r| r.is_some())
    }

    /// Adds the page or changes its bookmark (by address). `private`: the page is in a private
    /// tab, so nothing is written.
    pub async fn save_bookmark(
        self: Arc<Self>,
        url: String,
        title: String,
        pinned: bool,
        private: bool,
    ) -> Result<Vec<Bookmark>, PrismError> {
        let title = if title.trim().is_empty() {
            host_of(&url)
        } else {
            title.trim().to_string()
        };
        self.browser
            .call(&self.handle, move |db| {
                if !private {
                    db.execute(
                        "INSERT INTO bookmarks(url, title, pinned, position)
                         VALUES (?1, ?2, ?3, (SELECT IFNULL(MAX(position), 0) + 1 FROM bookmarks))
                         ON CONFLICT(url) DO UPDATE SET title = ?2, pinned = ?3",
                        params![url, title, pinned],
                    )?;
                }
                bookmarks(db)
            })
            .await
    }

    pub async fn delete_bookmark(
        self: Arc<Self>,
        url: String,
    ) -> Result<Vec<Bookmark>, PrismError> {
        self.browser
            .call(&self.handle, move |db| {
                db.execute("DELETE FROM bookmarks WHERE url = ?1", [url])?;
                bookmarks(db)
            })
            .await
    }

    // ----- history ----------------------------------------------------------------------------

    /// A page finished loading. From a `private` tab nothing is written.
    pub async fn browser_visited(self: Arc<Self>, url: String, title: String, private: bool) {
        if private || !url.starts_with("http") {
            return;
        }
        let me = self.clone();
        let done = self.browser.call(&self.handle, move |db| {
            if me.mobile.get().browser.history {
                visited(db, &url, &title)?;
            }
            Ok(())
        });
        if let Err(e) = done.await {
            tracing::warn!("a visit isn't in the history: {e}");
        }
    }

    pub async fn browser_history(
        self: Arc<Self>,
        query: String,
        limit: u32,
        offset: u32,
    ) -> Result<Vec<Visit>, PrismError> {
        self.browser
            .search(&self.handle, false, move |db| {
                history(db, query.trim(), limit, offset)
            })
            .await
    }

    pub async fn delete_visit(self: Arc<Self>, id: i64) -> Result<(), PrismError> {
        self.browser
            .call(&self.handle, move |db| {
                db.execute("DELETE FROM history WHERE id = ?1", [id])?;
                tidy_up(db);
                Ok(())
            })
            .await
    }

    /// Forgets the visits since `since` (0 = all of them). Cookies are the web view's. While the
    /// file with the history can't be opened, it's cleared as soon as it can, before anything of
    /// it is shown; an error says that not even this could be noted.
    pub async fn clear_browser_history(self: Arc<Self>, since: i64) -> Result<(), PrismError> {
        let store = self.browser.clone();
        self.browser
            .call(&self.handle, move |db| store.clear_history(db, since))
            .await
    }

    // ----- pages ------------------------------------------------------------------------------

    /// Whether the page is on a site with videos yt-dlp knows, or a playlist there.
    pub fn is_video_page(&self, url: String) -> bool {
        prism_core::manager::is_video_page(&url) || crate::share::is_playlist(&url)
    }

    /// Sorts what a page loads and links to: videos and streams first, then files. Pictures of
    /// the page's look (icons, tiny ones) and pieces of streams are left out.
    pub fn page_finds(
        &self,
        page_url: String,
        title: String,
        links: Vec<PageLink>,
    ) -> Vec<PageFind> {
        let s = self.core.settings();
        let excluded = self.core.excluded_site(&[Some(&page_url)]);
        let mut seen = HashSet::new();
        let mut out: Vec<PageFind> = Vec::new();
        let page_name = prism_core::manager::sanitize_name(title.trim());
        // A feed or a front page only leads to videos: there is nothing to take from it itself.
        if crate::share::is_playlist(&page_url)
            || (crate::social::is_video_page(&page_url) && !crate::social::is_a_list(&page_url))
        {
            seen.insert(page_url.clone());
            out.push(PageFind {
                url: page_url.clone(),
                name: if title.trim().is_empty() {
                    host_of(&page_url)
                } else {
                    title.trim().into()
                },
                kind: FindKind::VideoPage,
                size: None,
                label: None,
                icon: "video".into(),
                tint: "type-video".into(),
            });
        }
        let min = s.capture.min_size_kb * 1024;
        for l in links {
            let key = l.url.split('#').next().unwrap_or("").to_string();
            if key.is_empty() || !seen.insert(key) {
                continue;
            }
            let short = s.capture.video_min_duration_secs > 0
                && l.duration
                    .is_some_and(|d| d < f64::from(s.capture.video_min_duration_secs));
            let kind = match classify(&l) {
                Some(FindKind::Video | FindKind::Stream | FindKind::Audio) if short => continue,
                Some(k) => k,
                None => {
                    let ext = extension(&l.url).unwrap_or_default();
                    let wanted = !ext.is_empty()
                        && s.capture
                            .extensions
                            .iter()
                            .any(|e| e.trim_start_matches('.').eq_ignore_ascii_case(&ext));
                    if l.tag != "a" || excluded || !(wanted || crate::share::is_torrent(&l.url)) {
                        continue;
                    }
                    FindKind::File
                }
            };
            if l.size.is_some_and(|b| b < min.max(1)) && kind != FindKind::Stream {
                continue;
            }
            let from_url = prism_core::manager::name_from_url(&l.url);
            let name = match kind {
                // A stream's address says nothing ("master.m3u8"); its page does.
                FindKind::Stream if !page_name.is_empty() => page_name.clone(),
                _ => from_url,
            };
            let (icon, tint) = crate::texts::file_visual(
                &name,
                prism_core::model::ItemKind::Http,
                match kind {
                    FindKind::Stream | FindKind::Video => "video",
                    FindKind::Audio => "music",
                    FindKind::Image => "images",
                    _ => "other",
                },
            );
            out.push(PageFind {
                url: l.url,
                name,
                kind,
                size: l.size,
                label: l.text.filter(|t| t.len() < 60 && !t.trim().is_empty()),
                icon: icon.into(),
                tint: tint.into(),
            });
        }
        out.sort_by_key(|f| match f.kind {
            FindKind::VideoPage => 0,
            FindKind::Stream => 1,
            FindKind::Video => 2,
            FindKind::Audio => 3,
            FindKind::File => 4,
            FindKind::Image => 5,
        });
        out
    }

    /// Whether a tapped link should download instead of opening.
    pub fn takes_over(
        &self,
        url: String,
        page_url: Option<String>,
        mime: Option<String>,
        size: Option<u64>,
    ) -> bool {
        let s = self.core.settings();
        if !self.mobile.get().browser.capture_downloads
            || self.core.excluded_site(&[Some(&url), page_url.as_deref()])
        {
            return false;
        }
        if size.is_some_and(|b| b < s.capture.min_size_kb * 1024) {
            return false;
        }
        if crate::share::is_torrent(&url) {
            return true;
        }
        let ext = extension(&url).unwrap_or_default();
        let by_ext = s
            .capture
            .extensions
            .iter()
            .any(|e| e.trim_start_matches('.').eq_ignore_ascii_case(&ext));
        let by_mime = mime.is_some_and(|m| {
            let m = m
                .split(';')
                .next()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            s.capture.mime_types.iter().any(|w| {
                let w = w.trim().to_ascii_lowercase();
                w == m || w.strip_suffix('*').is_some_and(|p| m.starts_with(p))
            })
        });
        by_ext || by_mime
    }

    /// Whether a page's request goes to an ad or tracking server (never the page's own site).
    pub fn is_ad(&self, url: String, page_url: String) -> bool {
        if !self.mobile.get().browser.block_ads {
            return false;
        }
        let (a, b) = (host_of(&url), host_of(&page_url));
        is_ad(&a) && site(&a) != site(&b)
    }

    /// The same list as a WebKit content blocker (iOS).
    pub fn ad_rules_json(&self) -> String {
        let rules: Vec<_> = AD_HOSTS
            .iter()
            .map(|h| {
                serde_json::json!({
                    "trigger": {
                        "url-filter": format!("^https?://([^/]+\\.)?{}[:/]", h.replace('.', "\\.")),
                        "load-type": ["third-party"],
                    },
                    "action": {"type": "block"},
                })
            })
            .collect();
        serde_json::Value::Array(rules).to_string()
    }
}

impl Prism {
    /// Suggested words, or none when the engine is slow.
    async fn words(&self, url: &str) -> Vec<String> {
        let ask = async {
            let mut b = reqwest::Client::builder().timeout(std::time::Duration::from_secs(3));
            if let Some(p) = self.core.proxy_url_for(url) {
                b = b.proxy(reqwest::Proxy::all(p)?);
            }
            let mut answer = b.build()?.get(url).send().await?.error_for_status()?;
            let mut bytes = Vec::new();
            while let Some(part) = answer.chunk().await? {
                bytes.extend_from_slice(&part);
                anyhow::ensure!(bytes.len() < 256 << 10, "too long");
            }
            // Some engines answer in Latin-2 or Latin-1; the words then aren't worth guessing.
            let v: serde_json::Value = serde_json::from_slice(&bytes)?;
            Ok::<_, anyhow::Error>(
                v.get(1)
                    .and_then(|l| l.as_array())
                    .map(|l| {
                        l.iter()
                            .filter_map(|w| w.as_str().map(String::from))
                            .collect()
                    })
                    .unwrap_or_default(),
            )
        };
        ask.await.unwrap_or_default()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn the_address_bar_tells_addresses_from_searches() {
        let a = |s: &str| address(s);
        assert_eq!(a("seznam.cz").as_deref(), Some("https://seznam.cz/"));
        assert_eq!(a("http://a.cz/x").as_deref(), Some("http://a.cz/x"));
        assert_eq!(
            a("192.168.1.1:8080/x").as_deref(),
            Some("http://192.168.1.1:8080/x")
        );
        assert_eq!(
            a("localhost:3000").as_deref(),
            Some("http://localhost:3000")
        );
        for search in [
            "jak na to",
            "prism",
            "3.14",
            "javascript:alert(1)",
            "file:///etc/passwd",
            // Somebody's name and a password would go to the site, or to a wrong one.
            "jan.novak@seznam.cz",
            "jan:heslo@seznam.cz",
            "google.com@evil.example",
            "",
        ] {
            assert_eq!(a(search), None, "{search}");
        }
        assert_eq!(
            fill("https://x/?q=%s", "dvě slova & víc"),
            "https://x/?q=dv%C4%9B+slova+%26+v%C3%ADc"
        );
    }

    fn link(url: &str, tag: &str, mime: Option<&str>) -> PageLink {
        PageLink {
            url: url.into(),
            text: None,
            tag: tag.into(),
            mime: mime.map(String::from),
            size: None,
            duration: None,
        }
    }

    #[test]
    fn requests_are_sorted_into_kinds() {
        let k = |u: &str, t: &str, m: Option<&str>| classify(&link(u, t, m));
        assert_eq!(
            k("https://a/v/master.m3u8?t=1", "request", None),
            Some(FindKind::Stream)
        );
        assert_eq!(
            k("https://a/v", "request", Some("application/x-mpegURL")),
            Some(FindKind::Stream)
        );
        assert_eq!(k("https://a/v/seg1.ts", "request", None), None);
        assert_eq!(k("https://a/v/1.m4s", "request", Some("video/mp4")), None);
        assert_eq!(k("https://a/v.mp4", "video", None), Some(FindKind::Video));
        assert_eq!(
            k("https://a/stream", "request", Some("audio/mpeg")),
            Some(FindKind::Audio)
        );
        assert_eq!(k("blob:https://a/1", "video", None), None);
        assert_eq!(k("https://a/page.html", "a", None), None);
    }

    #[test]
    fn ads_are_known_with_their_subdomains() {
        assert!(is_ad("stats.g.doubleclick.net"));
        assert!(!is_ad("notdoubleclick.net"));
        assert!(!is_ad("example.com"));
        assert_eq!(site("a.b.example.com"), "example.com");
    }

    #[test]
    fn history_and_bookmarks_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(dir.path()).unwrap();
        visited(&s.0.db.lock(), "https://a.cz/100%", "Sto procent").unwrap();
        drop(s);
        let s = Store::open(dir.path()).unwrap();
        assert_eq!(history(&s.0.db.lock(), "100%", 10, 0).unwrap().len(), 1);
        assert_eq!(history(&s.0.db.lock(), "1000", 10, 0).unwrap().len(), 0);
        // Asked on the main thread: it doesn't wait for the database.
        {
            let _busy = s.0.db.lock();
            assert!(s.offer_once("https://a.cz/f.zip"));
            assert!(!s.offer_once("https://a.cz/f.zip"));
        }
        s.flush();
        drop(s);
        let s = Store::open(dir.path()).unwrap();
        assert!(!s.offer_once("https://a.cz/f.zip"));
        assert!(s.offer_once("https://a.cz/g.zip"));
    }

    #[test]
    fn a_damaged_database_does_not_stop_the_app() {
        let dir = tempfile::tempdir().unwrap();
        for n in 1..=2 {
            std::fs::write(dir.path().join("browser.db"), vec![7u8; 8192]).unwrap();
            let s = Store::open(dir.path()).unwrap();
            assert_eq!(s.state(), LibraryState::StartedOver);
            assert!(bookmarks(&s.0.db.lock()).unwrap().is_empty());
            // Every damaged one is kept, the second doesn't replace the first.
            assert_eq!(bad_files(dir.path()), n);
        }
    }

    fn bad_files(dir: &Path) -> usize {
        std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .filter(|f| f.file_name().to_string_lossy().starts_with("browser.bad-"))
            .count()
    }

    fn tab(id: &str, private: bool) -> Tab {
        Tab {
            id: id.into(),
            url: format!("https://{id}.cz/"),
            title: id.into(),
            icon: None,
            desktop: false,
            state: None,
            used_at: 1,
            private,
        }
    }

    fn ids(db: &Connection) -> Vec<String> {
        tabs(db).unwrap().into_iter().map(|t| t.id).collect()
    }

    /// A file that is only locked or unreachable keeps everything, and gets what was added while
    /// it was.
    #[test]
    fn a_healthy_database_that_does_not_open_is_never_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("browser.db");
        let bookmark = |s: &Store, url: &str| {
            let sql = "INSERT INTO bookmarks(url, title) VALUES (?1, 'T')";
            s.0.db.lock().execute(sql, [url]).unwrap();
        };
        {
            let s = Store::open(dir.path()).unwrap();
            save_tabs(&s.0.db.lock(), &[tab("a", false), tab("b", false)], 0).unwrap();
            bookmark(&s, "https://a.cz/");
        }
        let hidden = dir.path().join("hidden.db");
        std::fs::rename(&path, &hidden).unwrap();
        std::fs::create_dir(&path).unwrap();
        let s = Store::open(dir.path()).unwrap();
        assert_eq!(s.state(), LibraryState::Temporary { no_space: false });
        assert!(s.reopen().is_err());
        save_tabs(&s.0.db.lock(), &[tab("c", false)], 0).unwrap();
        bookmark(&s, "https://a.cz/");
        bookmark(&s, "https://new.cz/");
        visited(&s.0.db.lock(), "https://new.cz/", "New").unwrap();

        std::fs::remove_dir(&path).unwrap();
        std::fs::rename(&hidden, &path).unwrap();
        assert_eq!(s.reopen(), Ok(true));
        assert_eq!(s.reopen(), Ok(false));
        assert_eq!(bad_files(dir.path()), 0);
        drop(s);
        let s = Store::open(dir.path()).unwrap();
        assert_eq!(s.state(), LibraryState::Saved);
        let db = s.0.db.lock();
        assert_eq!(ids(&db), ["a", "b", "c"]);
        assert_eq!(bookmarks(&db).unwrap().len(), 2);
        assert_eq!(history(&db, "", 10, 0).unwrap().len(), 1);
    }

    /// Damage in the table with the mark about a new file costs nothing but the mark.
    #[test]
    fn a_broken_mark_leaves_the_rest_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("browser.db");
        let s = Store::open(dir.path()).unwrap();
        save_tabs(&s.0.db.lock(), &[tab("a", false)], 0).unwrap();
        drop(s);
        let pages: Vec<u32> = {
            let db = Connection::open(&path).unwrap();
            db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)").unwrap();
            let mut query = db
                .prepare("SELECT rootpage FROM sqlite_master WHERE tbl_name = 'memory'")
                .unwrap();
            let rows = query.query_map([], |r| r.get(0)).unwrap();
            rows.collect::<Result<_, _>>().unwrap()
        };
        assert_eq!(pages.len(), 2);
        let mut data = std::fs::read(&path).unwrap();
        for page in pages.into_iter().map(|p| p as usize) {
            data[(page - 1) * 4096..page * 4096].fill(0xff);
        }
        std::fs::write(&path, data).unwrap();
        let s = Store::open(dir.path()).unwrap();
        assert_eq!(s.state(), LibraryState::Saved);
        assert_eq!(ids(&s.0.db.lock()), ["a"]);
    }

    /// Fills a part of the table's rows with nonsense, as a worn-out memory does.
    fn break_table(path: &Path, table: &str) {
        let db = Connection::open(path).unwrap();
        db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)").unwrap();
        let sql = "SELECT rootpage FROM sqlite_master WHERE name = ?1";
        let root: i64 = db.query_row(sql, [table], |r| r.get(0)).unwrap();
        drop(db);
        let mut data = std::fs::read(path).unwrap();
        let start = (root as usize - 1) * 4096;
        assert_eq!(data[start], 5, "the table has more pages");
        // Its first page with rows: the number at the place the first cell says.
        let cell = start + usize::from(u16::from_be_bytes([data[start + 12], data[start + 13]]));
        let page = u32::from_be_bytes(data[cell..cell + 4].try_into().unwrap()) as usize;
        data[(page - 1) * 4096..page * 4096].fill(0xff);
        std::fs::write(path, data).unwrap();
    }

    #[tokio::test]
    async fn a_broken_page_is_repaired_and_tried_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("browser.db");
        let s = Store::open(dir.path()).unwrap();
        save_tabs(&s.0.db.lock(), &[tab("a", false)], 0).unwrap();
        for n in 0..300 {
            let (url, title) = (
                format!("https://a.cz/{n}"),
                format!("Page {n} {}", "x".repeat(50)),
            );
            let sql = "INSERT INTO bookmarks(url, title) VALUES (?1, ?2)";
            s.0.db.lock().execute(sql, [&url, &title]).unwrap();
        }
        drop(s);
        break_table(&path, "bookmarks");
        let s = Store::open(dir.path()).unwrap();
        assert_eq!(s.state(), LibraryState::Saved);
        let handle = Handle::current();
        let Err(PrismError::Failed { text, fix, .. }) = s.call(&handle, |db| bookmarks(db)).await
        else {
            panic!("the page is broken");
        };
        assert!(text.key.contains("repairing"), "{}", text.key);
        assert_eq!(fix, Fix::Retry);
        let all = s.call(&handle, |db| bookmarks(db)).await.unwrap();
        // The addresses are in an index too, so not one is missing.
        assert_eq!(all.len(), 300);
        assert!(all.iter().any(|b| b.title.starts_with("Page 299")));
        let bare = all.iter().filter(|b| b.title == "a.cz").count();
        assert!((1..150).contains(&bare), "{bare}");
        assert_eq!(s.state(), LibraryState::Repaired { whole: false });
        assert_eq!(ids(&s.0.db.lock()), ["a"]);
        assert_eq!(s.mend(), Ok(false));
        drop(s);
        // Told until the user knows.
        let s = Store::open(dir.path()).unwrap();
        assert_eq!(s.state(), LibraryState::Repaired { whole: false });
        untold(&s.0.db.lock()).unwrap();
        drop(s);
        let s = Store::open(dir.path()).unwrap();
        assert_eq!(s.state(), LibraryState::Saved);
    }

    /// Cleared while the file couldn't be opened: the old visits are never seen again.
    #[test]
    fn history_cleared_without_the_file_stays_cleared() {
        for restart in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("browser.db");
            let hidden = dir.path().join("hidden.db");
            let s = Store::open(dir.path()).unwrap();
            visited(&s.0.db.lock(), "https://old.cz/", "Old").unwrap();
            save_tabs(&s.0.db.lock(), &[tab("a", false)], 0).unwrap();
            drop(s);
            std::fs::rename(&path, &hidden).unwrap();
            std::fs::create_dir(&path).unwrap();
            let mut s = Store::open(dir.path()).unwrap();
            s.clear_history(&s.0.db.lock(), 0).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(5));
            visited(&s.0.db.lock(), "https://later.cz/", "Later").unwrap();
            std::fs::remove_dir(&path).unwrap();
            std::fs::rename(&hidden, &path).unwrap();
            if restart {
                drop(s);
                s = Store::open(dir.path()).unwrap();
            } else {
                assert_eq!(s.reopen(), Ok(true));
            }
            let db = s.0.db.lock();
            let left = history(&db, "", 10, 0).unwrap();
            let left: Vec<&str> = left.iter().map(|v| v.url.as_str()).collect();
            let expected: &[&str] = if restart { &[] } else { &["https://later.cz/"] };
            assert_eq!(left, expected);
            assert_eq!(ids(&db), ["a"]);
            assert!(file::wishes(&path).is_empty());
        }
    }

    /// "The last hour" leaves the older visits where they are.
    #[test]
    fn a_part_of_the_history_is_cleared_later() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("browser.db");
        let s = Store::open(dir.path()).unwrap();
        let now = prism_core::model::now_ms();
        for (url, at) in [
            ("https://old.cz/", now - 5000),
            ("https://new.cz/", now - 1000),
        ] {
            let sql = "INSERT INTO history(url, title, at) VALUES (?1, '', ?2)";
            s.0.db.lock().execute(sql, params![url, at]).unwrap();
        }
        drop(s);
        file::wish(&path, "history", now - 2000).unwrap();
        let s = Store::open(dir.path()).unwrap();
        let left = history(&s.0.db.lock(), "", 10, 0).unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].url, "https://old.cz/");
    }

    /// The app tries the file by itself while the user taps "Try again".
    #[test]
    fn a_file_opened_again_from_all_sides_at_once() {
        for damaged in [true, false].repeat(15) {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("browser.db");
            std::fs::create_dir(&path).unwrap();
            let s = Store::open(dir.path()).unwrap();
            save_tabs(&s.0.db.lock(), &[tab("a", false)], 0).unwrap();
            std::fs::remove_dir(&path).unwrap();
            if damaged {
                std::fs::write(&path, "no database ".repeat(500)).unwrap();
            }
            let start = std::sync::Barrier::new(8);
            let answers: Vec<_> = std::thread::scope(|scope| {
                let calls: Vec<_> = (0..8)
                    .map(|_| {
                        scope.spawn(|| {
                            start.wait();
                            s.reopen()
                        })
                    })
                    .collect();
                calls.into_iter().map(|c| c.join().unwrap()).collect()
            });
            let back = answers.iter().filter(|a| **a == Ok(true)).count();
            assert_eq!(back, 1, "{answers:?}");
            assert!(answers.iter().all(Result::is_ok), "{answers:?}");
            assert_eq!(s.state() == LibraryState::StartedOver, damaged);
            assert_eq!(bad_files(dir.path()), usize::from(damaged));
            drop(s);
            let s = Store::open(dir.path()).unwrap();
            assert_eq!(ids(&s.0.db.lock()), ["a"]);
        }
    }

    #[test]
    fn private_tabs_are_never_saved() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(dir.path()).unwrap();
        let open = [tab("a", false), tab("secret", true), tab("b", false)];
        save_tabs(&s.0.db.lock(), &open, 0).unwrap();
        assert_eq!(ids(&s.0.db.lock()), ["a", "b"]);
    }

    /// What was cleared isn't in the files either.
    #[test]
    fn cleared_history_leaves_no_trace() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(dir.path()).unwrap();
        for n in 0..200 {
            let url = format!("https://very-secret.example/{n}");
            visited(&s.0.db.lock(), &url, "T").unwrap();
        }
        let traces = || {
            let files = std::fs::read_dir(dir.path()).unwrap().flatten();
            files
                .filter(|f| {
                    let data = std::fs::read(f.path()).unwrap();
                    data.windows(11).any(|w| w == b"very-secret")
                })
                .count()
        };
        s.flush();
        assert!(traces() > 0);
        let db = s.0.db.lock();
        db.execute("DELETE FROM history", []).unwrap();
        tidy_up(&db);
        assert_eq!(traces(), 0);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn jobs_keep_their_order_and_outlive_their_screen() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(dir.path()).unwrap();
        let handle = Handle::current();
        for n in 0..50 {
            let url = format!("https://a.cz/{n}");
            let mut call = Box::pin(s.call(&handle, move |db| {
                db.execute(
                    "INSERT INTO history(url, title, at) VALUES (?1, '', 1)",
                    [url],
                )
            }));
            // The screen asks and is closed at once.
            std::future::poll_fn(|cx| {
                let _ = call.as_mut().poll(cx);
                std::task::Poll::Ready(())
            })
            .await;
        }
        let broken = s.call(&handle, |_| -> rusqlite::Result<()> { panic!("a test") });
        assert!(broken.await.is_err());
        let read = s.call(&handle, |db| {
            let mut s = db.prepare("SELECT url FROM history ORDER BY id")?;
            let rows = s.query_map([], |r| r.get::<_, String>(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()
        });
        let expected: Vec<String> = (0..50).map(|n| format!("https://a.cz/{n}")).collect();
        assert_eq!(read.await.unwrap(), expected);
    }

    /// Neither a visit nor another search waits for a search through everything, and the next
    /// letter ends the one before.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_long_search_holds_nobody() {
        // Much longer than the limit below.
        const LONG: &str = "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n)
             SELECT COUNT(*) FROM (SELECT x FROM n LIMIT 500000000)";
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(dir.path()).unwrap();
        let handle = Handle::current();
        let (started, running) = oneshot::channel();
        let (me, h) = (s.clone(), handle.clone());
        let first = tokio::spawn(async move {
            me.search(&h, true, |db| {
                let _ = started.send(());
                db.query_row(LONG, [], |r| r.get::<_, i64>(0))
            })
            .await
        });
        running.await.unwrap();
        let limit = std::time::Duration::from_secs(5);
        let visit = s.call(&handle, |db| visited(db, "https://a.cz/", "A"));
        tokio::time::timeout(limit, visit).await.unwrap().unwrap();
        let list = s.search(&handle, false, |db| history(db, "a.cz", 10, 0));
        assert_eq!(
            tokio::time::timeout(limit, list)
                .await
                .unwrap()
                .unwrap()
                .len(),
            1
        );
        // The first one may have been a moment before its query, where nothing can stop it.
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        let next = s.search(&handle, true, |db| matching(db, "a.cz", 5));
        assert_eq!(
            tokio::time::timeout(limit, next)
                .await
                .unwrap()
                .unwrap()
                .len(),
            1
        );
        assert!(
            tokio::time::timeout(limit, first)
                .await
                .unwrap()
                .unwrap()
                .is_err()
        );
    }

    struct Quiet;
    impl crate::Listener for Quiet {
        fn on_event(&self, _: crate::Event) {}
    }

    /// The whole door, as the apps call it.
    pub(crate) fn start(dir: &Path) -> Arc<Prism> {
        start_with(dir, Arc::new(Quiet))
    }

    pub(crate) fn start_with(dir: &Path, listener: Arc<dyn crate::Listener>) -> Arc<Prism> {
        let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
        let config = crate::StartConfig {
            data_dir: p("data"),
            cache_dir: p("cache"),
            download_dir: p("Prism"),
            tools_dir: p("tools"),
            os: crate::Os::Any,
            os_version: "test".into(),
            device_model: "PC".into(),
            device_name: "Test".into(),
            tablet: false,
            app_version: "0.0.0".into(),
            locale: "cs-CZ".into(),
            app_build: String::new(),
        };
        let prism = crate::start_prism(config, listener).unwrap();
        // Nothing here may ask the internet.
        prism.set_connection(crate::Connection {
            online: false,
            ..Default::default()
        });
        prism
    }

    /// Opened by a link from another app, the browser has a tab to save before it has read the
    /// old ones.
    #[test]
    fn tabs_saved_too_early_never_replace_the_old_ones() {
        let dir = tempfile::tempdir().unwrap();
        let names = |tabs: Vec<Tab>| tabs.into_iter().map(|t| t.id).collect::<Vec<_>>();
        let prism = start(dir.path());
        let me = || prism.clone();
        prism.handle.block_on(async {
            assert_eq!(me().browser_tabs().await.unwrap(), []);
            let open = vec![tab("a", false), tab("b", false)];
            me().browser_save_tabs(open).await.unwrap();
        });
        // The next start.
        prism.browser.0.unread.store(true, Ordering::SeqCst);
        prism.handle.block_on(async {
            for _ in 0..2 {
                let open = vec![tab("link", false)];
                me().browser_save_tabs(open).await.unwrap();
            }
            let all = names(me().browser_tabs().await.unwrap());
            assert_eq!(all, ["a", "b", "link"]);
            // From now on the app knows them all, so a closed one is gone.
            let open = vec![tab("link", false), tab("b", false)];
            me().browser_save_tabs(open).await.unwrap();
            let left = names(me().browser_tabs().await.unwrap());
            assert_eq!(left, ["link", "b"]);
        });
    }

    #[test]
    fn private_tabs_and_settings_leave_nothing_behind() {
        let dir = tempfile::tempdir().unwrap();
        let prism = start(dir.path());
        assert_eq!((prism.browser_notice(), prism.tube_notice()), (None, None));
        let me = || prism.clone();
        let set = |name: &str, on: bool| {
            let path = format!("mobile.browser.{name}");
            prism.set_setting(path, on.to_string()).unwrap();
        };
        let page = |n: u32| (format!("https://a.cz/{n}"), format!("Page {n}"));
        prism.handle.block_on(async {
            let (url, title) = page(1);
            me().browser_visited(url.clone(), title.clone(), true).await;
            assert_eq!(me().browser_history("".into(), 9, 0).await.unwrap(), []);
            let marks = me().save_bookmark(url.clone(), title.clone(), true, true);
            assert_eq!(marks.await.unwrap(), []);
            assert!(!me().is_bookmarked(url.clone()).await);
            let marks = me().save_bookmark(url.clone(), title.clone(), true, false);
            assert_eq!(marks.await.unwrap().len(), 1);
            assert!(me().is_bookmarked(url.clone()).await);
            me().browser_visited(url, title, false).await;
            set("history", false);
            let (url, title) = page(2);
            me().browser_visited(url, title, false).await;
            let visits = me().browser_history("page".into(), 9, 0).await.unwrap();
            assert_eq!(visits.len(), 1);
            me().delete_visit(visits[0].id).await.unwrap();
            assert_eq!(me().browser_history("".into(), 9, 0).await.unwrap(), []);

            let open = vec![tab("a", false), tab("secret", true)];
            me().browser_save_tabs(open.clone()).await.unwrap();
            let back = me().browser_tabs().await.unwrap();
            assert_eq!(back.len(), 1);
            assert_eq!(back[0].id, "a");
            // Turned off: those saved before are gone, and no others are saved.
            set("restoreTabs", false);
            assert_eq!(me().browser_tabs().await.unwrap(), []);
            set("restoreTabs", true);
            assert_eq!(me().browser_tabs().await.unwrap(), []);
            // Turning it off is enough, nobody has to ask for the tabs meanwhile.
            me().browser_save_tabs(open.clone()).await.unwrap();
            set("restoreTabs", false);
            set("restoreTabs", true);
            assert_eq!(me().browser_tabs().await.unwrap(), []);
            set("restoreTabs", false);
            me().browser_save_tabs(open).await.unwrap();
            set("restoreTabs", true);
            assert_eq!(me().browser_tabs().await.unwrap(), []);

            // An import without a network: the channels wait in the library.
            let file = dir.path().join("s.json");
            let rows = r#"{"subscriptions":[{"url":"https://www.youtube.com/@name","name":"N"}]}"#;
            std::fs::write(&file, rows).unwrap();
            let done = me().tube_import(path_text(&file)).await.unwrap();
            assert_eq!(done.looking_up, 1);
            assert_eq!(me().tube_saved_feed().await, []);
            assert!(!me().tube_reopen().await.unwrap());
        });
        assert_eq!(prism.tube_library.lookups_left(), Ok(1));
    }
}
