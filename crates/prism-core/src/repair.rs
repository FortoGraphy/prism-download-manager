//! A damaged `prism.db` puts itself right at the start: everything that can still be read moves
//! into a new file, and the old one stays next to it under a name with the date.
//!
//! Only a file SQLite calls damaged is ever replaced. One that can't be opened at the moment
//! (another program has it, no permission, a full disk) is left alone and the start says so.
//!
//! The rows are read one by one, so a bad page costs only the rows on it. An index names the rows
//! of its table too: what it knows and the table can't give is what was lost.

use crate::db::{Db, DbResult};
use crate::model::{Category, DownloadItem, Queue, now_ms};
use rusqlite::types::{Value, ValueRef};
use rusqlite::{Connection, ErrorCode, OptionalExtension, ffi, params_from_iter};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashSet};
use std::io;
use std::path::{Path, PathBuf};

/// Where in the settings the last repair stays until the user has seen it.
const KEY: &str = "repaired";
/// A write failed because of damage: the next start looks at the whole file.
const SUSPECT: &str = "prism.db-check";
/// How many places on bad pages are tried in one table where nothing says which rows there are.
const MAX_BAD: usize = 3000;

/// The list of downloads was damaged and is repaired (see [`crate::manager::Core::repaired`]).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Repair {
    /// When, in milliseconds.
    pub at: i64,
    /// The damaged file.
    pub kept: Option<PathBuf>,
    /// Downloads in the list now.
    pub downloads: u32,
    /// Downloads that could not be read; `None` when nobody can say how many there were.
    pub lost: Option<u32>,
    /// The settings were saved too.
    pub settings: bool,
    /// What else isn't complete: `queues`, `categories`, `grabber`, `statistics`.
    pub incomplete: Vec<String>,
}

/// What the core reads at the start.
pub(crate) struct Saved {
    pub db: Db,
    pub settings: Option<String>,
    pub categories: Vec<Category>,
    pub queues: Vec<Queue>,
    pub downloads: Vec<DownloadItem>,
    /// Told until the user has seen it.
    pub repair: Option<Repair>,
    /// It was repaired just now: files nobody claims may belong to rows that are gone.
    pub now: bool,
}

/// Opens the database and reads the list, repairing it first when it is damaged.
pub(crate) fn open(path: &Path) -> DbResult<Saved> {
    // The app ended between the two steps of putting the new file in its place.
    if let Err(e) = put_in_place(path) {
        tracing::error!("finish the repair of the list: {e}");
        // The list is only in the work folder now: an empty one must not begin in its place.
        if !path.exists() {
            let error = ffi::Error::new(ffi::SQLITE_CANTOPEN);
            return Err(rusqlite::Error::SqliteFailure(error, Some(e.to_string())));
        }
    }
    let suspect = path.with_file_name(SUSPECT);
    let was_suspect = suspect.exists();
    let e = match read(path, was_suspect) {
        Ok(saved) => {
            let _ = std::fs::remove_file(&suspect);
            return Ok(saved);
        }
        Err(e) if is_damage(&e) => e,
        Err(e) => return Err(e),
    };
    tracing::error!("the list of downloads is damaged: {e}");
    match repair(path) {
        Ok(r) => tracing::warn!("the list of downloads was repaired: {r:?}"),
        Err(problem) => {
            tracing::error!("it can't be repaired: {problem}");
            return Err(match problem {
                Problem::Io(p) if p.kind() == io::ErrorKind::StorageFull => full(p.to_string()),
                Problem::Sql(p) if p.sqlite_error_code() == Some(ErrorCode::DiskFull) => p,
                _ => e,
            });
        }
    }
    let _ = std::fs::remove_file(&suspect);
    Ok(Saved {
        now: true,
        ..read(path, false)?
    })
}

/// Repairs the database in `data_dir` when it is damaged, for who needs it before the core
/// starts. [`crate::manager::Core::repaired`] tells about it later.
pub fn mend(data_dir: &Path) -> DbResult<()> {
    let path = data_dir.join("prism.db");
    if path.exists() || work_dir(&path).exists() {
        open(&path)?;
    }
    Ok(())
}

/// Whether the file is damaged, not only out of reach at the moment.
pub(crate) fn is_damage(e: &rusqlite::Error) -> bool {
    // A file that ends in the middle of a page is no trouble of the disk.
    let cut = |e: &ffi::Error| e.extended_code == ffi::SQLITE_IOERR_SHORT_READ;
    matches!(
        e.sqlite_error_code(),
        Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase)
    ) || e.sqlite_error().is_some_and(cut)
}

/// A write failed: when it is because of damage the start didn't meet (an index, a free page),
/// the next one looks at the whole file.
pub(crate) fn note_failure(data_dir: &Path, e: &rusqlite::Error) {
    if is_damage(e) {
        let _ = std::fs::write(data_dir.join(SUSPECT), b"");
    }
}

/// The repair the user hasn't seen yet.
fn told(db: &Db) -> Option<Repair> {
    let text = db.get_setting(KEY).ok().flatten()?;
    serde_json::from_str::<Option<Repair>>(&text).ok()?
}

pub(crate) fn forget(db: &Db) -> DbResult<()> {
    db.set_setting(KEY, "null")
}

fn read(path: &Path, look_at_all: bool) -> DbResult<Saved> {
    // SQLite throws away the log of a database that has no length, with the rows in it.
    let empty = std::fs::metadata(path).is_ok_and(|m| m.len() == 0);
    if empty && std::fs::metadata(beside(path, "-wal")).is_ok_and(|m| m.len() > 0) {
        return Err(damaged("the database is empty, but its log is not"));
    }
    let db = Db::open(path)?;
    db.keep_log(true)?;
    if look_at_all && !db.is_sound()? {
        return Err(damaged("the check found damage"));
    }
    let saved = Saved {
        settings: db.get_setting("settings")?,
        categories: db.categories()?,
        queues: db.queues()?,
        downloads: db.downloads()?,
        repair: told(&db),
        now: false,
        db,
    };
    saved.db.keep_log(false)?;
    Ok(saved)
}

fn damaged(what: &str) -> rusqlite::Error {
    rusqlite::Error::SqliteFailure(ffi::Error::new(ffi::SQLITE_CORRUPT), Some(what.into()))
}

fn full(what: String) -> rusqlite::Error {
    rusqlite::Error::SqliteFailure(ffi::Error::new(ffi::SQLITE_FULL), Some(what))
}

#[derive(Debug, thiserror::Error)]
enum Problem {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Sql(#[from] rusqlite::Error),
}

/// `prism.db` + `-wal`.
fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut p = path.as_os_str().to_owned();
    p.push(suffix);
    PathBuf::from(p)
}

fn work_dir(path: &Path) -> PathBuf {
    beside(path, "-repair")
}

/// The new database in the work folder, and the note that it is whole.
const NEW: &str = "new.db";
const READY: &str = "ready";

fn repair(path: &Path) -> Result<Repair, Problem> {
    let work = work_dir(path);
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work)?;
    let made = make_new(path, &work).and_then(|r| {
        // From here on the next start would finish it.
        std::fs::File::create(work.join(READY))?.sync_all()?;
        prism_engine::sync_dir_of(&work.join(READY));
        put_in_place(path)?;
        Ok(r)
    });
    if made.is_err() {
        // The old file is where it was, and the next start tries again.
        let _ = std::fs::remove_dir_all(&work);
    }
    made
}

/// Saves what can be read into a new database in `work`.
fn make_new(path: &Path, work: &Path) -> Result<Repair, Problem> {
    // Read from a copy: SQLite would write into the damaged file.
    let old = work.join("old.db");
    std::fs::copy(path, &old)?;
    let wal = beside(path, "-wal");
    if wal.exists() {
        std::fs::copy(&wal, beside(&old, "-wal"))?;
    }
    let new_path = work.join(NEW);
    let new = Db::open(&new_path)?;
    let mut report = Repair {
        at: now_ms(),
        kept: Some(free_name(path)),
        ..Default::default()
    };
    let (old, guessed) = open_damaged(&old)?;
    let copied = new.with_connection(|conn| copy_all(&old, conn, guessed, &mut report));
    drop(old);
    copied?;
    add_what_is_always_there(&new)?;
    report.downloads = new.downloads()?.len() as u32;
    if report.incomplete.iter().any(|t| t == "statistics") {
        new.count_if_empty()?;
    }
    new.set_setting(KEY, &serde_json::to_string(&report).unwrap_or_default())?;
    new.checkpoint();
    // One file again: its log goes with the last connection.
    drop(new);
    if std::fs::metadata(beside(&new_path, "-wal")).is_ok_and(|m| m.len() > 0) {
        return Err(io::Error::other("the new database isn't in one file").into());
    }
    private(&new_path);
    let f = std::fs::OpenOptions::new().write(true).open(&new_path)?;
    f.sync_all()?;
    Ok(report)
}

/// The built-in categories and the main queue can't be missing, and a download can't be in one
/// that is gone.
fn add_what_is_always_there(db: &Db) -> DbResult<()> {
    let there = db.categories()?;
    for c in crate::categories::builtin_categories() {
        if !there.iter().any(|t| t.id == c.id) {
            db.upsert_category(&c)?;
        }
    }
    let main = Queue::main();
    if !db.queues()?.iter().any(|q| q.id == main.id) {
        db.upsert_queue(&main)?;
    }
    db.with_connection(|c| {
        c.execute_batch(
            "UPDATE downloads SET category='other'
              WHERE category NOT IN (SELECT id FROM categories);
             UPDATE downloads SET queue_id=NULL WHERE queue_id NOT IN (SELECT id FROM queues);",
        )
    })
}

/// Like the rest of the data folder: cookies and passwords can be in there.
fn private(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// `prism-damaged-2026-12-24.db`, where nothing has the name yet.
fn free_name(path: &Path) -> PathBuf {
    let day = chrono::Local::now().format("%Y-%m-%d");
    let name = |n: u32| match n {
        1 => format!("prism-damaged-{day}.db"),
        n => format!("prism-damaged-{day}-{n}.db"),
    };
    let free = |p: &PathBuf| !p.exists() && !beside(p, "-wal").exists();
    (1..)
        .map(|n| path.with_file_name(name(n)))
        .find(free)
        .unwrap_or_else(|| path.with_file_name(name(0)))
}

/// Puts a whole new database in the place of the damaged one, which is only renamed. The app can
/// end after any of the steps: the next start goes on.
fn put_in_place(path: &Path) -> io::Result<()> {
    let work = work_dir(path);
    let new = work.join(NEW);
    if !work.exists() {
        return Ok(());
    }
    if !work.join(READY).exists() || !new.exists() {
        // Not whole, or in its place already.
        return std::fs::remove_dir_all(&work);
    }
    let kept = kept_name(&new).unwrap_or_else(|| free_name(path));
    // The log first: next to the new file it would be read as its own.
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    // Another program has one of them: as it was.
    let back = |moved: &[(PathBuf, PathBuf)]| {
        for (from, to) in moved {
            let _ = std::fs::rename(to, from);
        }
    };
    for suffix in ["-wal", ""] {
        let from = beside(path, suffix);
        if !from.exists() {
            continue;
        }
        let to = match beside(&kept, suffix) {
            to if to.exists() => beside(&free_name(path), suffix),
            to => to,
        };
        if let Err(e) = std::fs::rename(&from, &to) {
            back(&moved);
            return Err(e);
        }
        moved.push((from, to));
    }
    // Which parts of the log are in use: only for programs that had the old file open.
    match std::fs::remove_file(beside(path, "-shm")) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => tracing::warn!("{e}"),
        _ => {}
    }
    if let Err(e) = std::fs::rename(&new, path) {
        back(&moved);
        return Err(e);
    }
    prism_engine::sync_dir_of(path);
    let _ = std::fs::remove_dir_all(&work);
    Ok(())
}

/// Where the report in the new database says the old one is.
fn kept_name(new: &Path) -> Option<PathBuf> {
    let c = Connection::open_with_flags(new, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    let sql = "SELECT value FROM settings WHERE key = ?1";
    let text: String = c.query_row(sql, [KEY], |r| r.get(0)).ok()?;
    serde_json::from_str::<Repair>(&text).ok()?.kept
}

/// Opens the copy of the damaged file in a way that lets as much as possible be read. True when
/// it had lost where its tables are, and that is only guessed.
fn open_damaged(path: &Path) -> Result<(Connection, bool), Problem> {
    // Whole pages, and at least one: SQLite doesn't look at the log of an empty file.
    let file = std::fs::OpenOptions::new().write(true).open(path)?;
    let length = file.metadata()?.len().max(1);
    file.set_len(length.next_multiple_of(PAGE as u64))?;
    drop(file);
    let open = || -> DbResult<Connection> {
        let c = Connection::open(path)?;
        // Goes on with a file that is too short and with tables it can't make sense of.
        c.execute_batch("PRAGMA writable_schema=ON;")?;
        // One for every column.
        c.set_prepared_statement_cache_capacity(64);
        Ok(c)
    };
    let knows_tables = |c: &Connection| {
        let sql = "SELECT count(*) FROM sqlite_master WHERE type='table' AND name='downloads'";
        c.query_row(sql, [], |r| r.get::<_, i64>(0))
            .is_ok_and(|n| n > 0)
    };
    match open() {
        Ok(c) if knows_tables(&c) => return Ok((c, false)),
        Ok(c) => drop(c),
        Err(e) if is_damage(&e) => {}
        Err(e) => return Err(e.into()),
    }
    write_first_page(path)?;
    Ok((open()?, true))
}

const PAGE: usize = 4096;

/// The first page of the file says how to read it and where its tables are. When it is gone, it
/// gets the one of an empty database, and the tables are looked for where Prism puts them in a
/// new database.
fn write_first_page(path: &Path) -> Result<(), Problem> {
    use std::io::{Seek, SeekFrom, Write};
    let wal = beside(path, "-wal");
    if let Ok(log) = std::fs::read(&wal) {
        write_log(path, &log)?;
        std::fs::remove_file(&wal)?;
    }
    let _ = std::fs::remove_file(beside(path, "-shm"));
    let pages = (std::fs::metadata(path)?.len() / PAGE as u64) as u32;
    let template = path.with_file_name("template.db");
    let mut first = {
        let c = Connection::open(&template)?;
        c.execute_batch("PRAGMA page_size=4096; CREATE TABLE t (a); DROP TABLE t; VACUUM;")?;
        drop(c);
        std::fs::read(&template)?
    };
    first.resize(PAGE, 0);
    // Its length in pages, and no list of free ones.
    first[28..32].copy_from_slice(&pages.max(1).to_be_bytes());
    first[32..40].fill(0);
    let mut f = std::fs::OpenOptions::new().write(true).open(path)?;
    f.seek(SeekFrom::Start(0))?;
    f.write_all(&first)?;
    drop(f);

    let tables = Db::open_in_memory()?.with_connection(|c| {
        let mut s = c.prepare("SELECT type, name, tbl_name, rootpage, sql FROM sqlite_master")?;
        let row =
            |r: &rusqlite::Row<'_>| -> DbResult<Vec<Value>> { (0..5).map(|n| r.get(n)).collect() };
        s.query_map([], row)?.collect::<DbResult<Vec<_>>>()
    })?;
    let c = Connection::open(path)?;
    c.execute_batch("PRAGMA writable_schema=ON;")?;
    for t in tables {
        c.execute(
            "INSERT INTO sqlite_master(type, name, tbl_name, rootpage, sql) VALUES (?1,?2,?3,?4,?5)",
            params_from_iter(t),
        )?;
    }
    Ok(())
}

/// Writes the pages in a database's log to their places, as SQLite does when it closes it, but
/// without asking the first page. What was written after the last whole change is left out.
fn write_log(path: &Path, log: &[u8]) -> io::Result<()> {
    use std::io::{Seek, SeekFrom, Write};
    const HEAD: usize = 32;
    const FRAME: usize = 24 + PAGE;
    let number = |b: &[u8], at: usize| {
        b.get(at..at + 4)
            .map_or(0, |n| u32::from_be_bytes([n[0], n[1], n[2], n[3]]))
    };
    // Another page size: nothing of it fits.
    if log.len() < HEAD || number(log, 8) as usize != PAGE {
        return Ok(());
    }
    // Pages of an older log can follow: they have another mark.
    let mark = &log[16..24];
    let frames: Vec<&[u8]> = log[HEAD..]
        .as_chunks::<FRAME>()
        .0
        .iter()
        .map(|f| f.as_slice())
        .take_while(|f| f[8..16] == *mark)
        .collect();
    let Some(last) = frames.iter().rposition(|f| number(f, 4) != 0) else {
        return Ok(());
    };
    let most = std::fs::metadata(path)?.len() / PAGE as u64 + frames.len() as u64;
    let mut file = std::fs::OpenOptions::new().write(true).open(path)?;
    for f in &frames[..=last] {
        let page = u64::from(number(f, 0));
        if (1..=most).contains(&page) {
            file.seek(SeekFrom::Start((page - 1) * PAGE as u64))?;
            file.write_all(&f[24..])?;
        }
    }
    Ok(())
}

/// How much of a table came over.
struct Copied {
    saved: u32,
    /// Rows known to be there that didn't; `None` when their number can't be known.
    lost: Option<u32>,
}

fn copy_all(
    old: &Connection,
    new: &mut Connection,
    guessed: bool,
    report: &mut Repair,
) -> Result<(), Problem> {
    let tx = new.transaction()?;
    // The new one has the tables this version makes, and they are empty.
    for (table, called) in [
        ("settings", ""),
        ("categories", "categories"),
        ("queues", "queues"),
        ("downloads", ""),
        ("grabber_projects", "grabber"),
        ("stats", "statistics"),
    ] {
        // Older databases have the statistics somewhere else.
        let copied = if guessed && table == "stats" {
            Copied {
                saved: 0,
                lost: None,
            }
        } else {
            copy_table(old, &tx, table)?
        };
        tracing::info!("{table}: {} saved, {:?} lost", copied.saved, copied.lost);
        match table {
            "settings" => {
                let sql = "SELECT 1 FROM settings WHERE key = 'settings'";
                report.settings = tx.prepare(sql)?.exists([])? || copied.lost == Some(0);
            }
            "downloads" => report.lost = copied.lost,
            _ if copied.lost != Some(0) => report.incomplete.push(called.into()),
            _ => {}
        }
    }
    tx.commit()?;
    Ok(())
}

fn columns(conn: &Connection, table: &str) -> DbResult<Vec<String>> {
    let mut s = conn.prepare("SELECT name FROM pragma_table_info(?1)")?;
    s.query_map([table], |r| r.get(0))?.collect()
}

fn copy_table(old: &Connection, new: &Connection, table: &str) -> Result<Copied, Problem> {
    let wanted = columns(new, table)?;
    let had = columns(old, table).unwrap_or_default();
    let shared: Vec<String> = wanted.into_iter().filter(|c| had.contains(c)).collect();
    if shared.is_empty() {
        // The table isn't there: an older Prism didn't have it, or its description is gone.
        let known = old
            .prepare("SELECT 1 FROM sqlite_master WHERE name = ?1")
            .and_then(|mut s| s.exists([table]));
        let never = matches!(known, Ok(false)) && table == "stats";
        return Ok(Copied {
            saved: 0,
            lost: never.then_some(0),
        });
    }
    let mut t = Table {
        old,
        new,
        name: table,
        columns: shared,
        tried: HashSet::new(),
        saved: 0,
        failed: 0,
    };
    let (whole, before) = t.scan(true, i64::MIN)?;
    let mut known = whole.then_some(t.tried.len());
    if !whole {
        let (_, after) = t.scan(false, i64::MAX)?;
        let mut listed = BTreeSet::new();
        for index in t.indexes() {
            let (rows, all) = t.rows_of(&index);
            listed.extend(rows);
            if all {
                known = Some(listed.len());
                break;
            }
        }
        for row in &listed {
            t.one(*row)?;
        }
        if known.is_none() {
            t.search(before, after)?;
        }
    }
    Ok(Copied {
        saved: t.saved,
        lost: known.map(|k| (k as u32).max(t.saved + t.failed) - t.saved),
    })
}

/// A text with a bad letter in it keeps the others.
fn value_of(row: &rusqlite::Row<'_>, n: usize) -> DbResult<Value> {
    Ok(match row.get_ref(n)? {
        ValueRef::Text(t) => Value::Text(String::from_utf8_lossy(t).into_owned()),
        other => other.try_into()?,
    })
}

enum Next {
    Row(i64),
    End,
    Bad,
}

struct Table<'a> {
    old: &'a Connection,
    new: &'a Connection,
    name: &'a str,
    columns: Vec<String>,
    tried: HashSet<i64>,
    saved: u32,
    /// There, but not saved.
    failed: u32,
}

impl Table<'_> {
    /// Reads the table up or down from after row `start`. Returns whether that got to its end,
    /// and the last row it met.
    fn scan(&mut self, up: bool, start: i64) -> Result<(bool, i64), Problem> {
        let (than, order) = if up { (">", "ASC") } else { ("<", "DESC") };
        let names = self.columns.clone();
        let all = format!(
            "SELECT rowid, {} FROM {} NOT INDEXED WHERE rowid {than} ?1 ORDER BY rowid {order}",
            names.join(", "),
            self.name
        );
        let old = self.old;
        let mut last = start;
        loop {
            let Ok(mut stmt) = old.prepare_cached(&all) else {
                return Ok((false, last));
            };
            let mut rows = stmt.query([last])?;
            loop {
                match rows.next() {
                    Ok(Some(r)) => {
                        let row = r.get(0)?;
                        // A page that is in the table twice.
                        if (row > last) != up || row == last {
                            return Ok((false, last));
                        }
                        last = row;
                        // The rest is read already.
                        if !self.tried.insert(row) {
                            return Ok((false, last));
                        }
                        let values = (1..=names.len()).map(|n| value_of(r, n));
                        let values = values.collect::<DbResult<Vec<Value>>>()?;
                        self.save(&names, values)?;
                    }
                    Ok(None) => return Ok((true, last)),
                    Err(e) => {
                        only_damage(e)?;
                        break;
                    }
                }
            }
            // Only the next row is bad, or the page it is on.
            match self.next(up, last)? {
                Next::Row(row) if (row > last) == up && row != last => {
                    self.one(row)?;
                    last = row;
                }
                Next::End => return Ok((true, last)),
                _ => return Ok((false, last)),
            }
        }
    }

    fn next(&self, up: bool, from: i64) -> Result<Next, Problem> {
        let (than, order) = if up { (">", "ASC") } else { ("<", "DESC") };
        let sql = format!(
            "SELECT rowid FROM {} NOT INDEXED WHERE rowid {than} ?1 ORDER BY rowid {order} LIMIT 1",
            self.name
        );
        let row = self
            .old
            .prepare_cached(&sql)
            .and_then(|mut s| s.query_row([from], |r| r.get(0)).optional());
        match row {
            Ok(Some(row)) => Ok(Next::Row(row)),
            Ok(None) => Ok(Next::End),
            Err(e) => {
                only_damage(e)?;
                Ok(Next::Bad)
            }
        }
    }

    /// Looks for rows between bad pages, with nothing that says where they are.
    fn search(&mut self, before: i64, after: i64) -> Result<(), Problem> {
        let mut at = before.max(0);
        let (mut bad, mut in_a_row) = (0, 0);
        while at < after && bad < MAX_BAD {
            match self.next(true, at)? {
                Next::Row(row) if row > at => {
                    in_a_row = 0;
                    self.one(row)?;
                    // Some that were stepped over can be on the same page.
                    self.scan(false, row)?;
                    at = self.scan(true, row)?.1;
                }
                Next::Bad => {
                    (bad, in_a_row) = (bad + 1, in_a_row + 1);
                    at = at.saturating_add(1 + in_a_row / 50);
                }
                _ => break,
            }
        }
        Ok(())
    }

    /// Saves one row, without the columns that can't be read.
    fn one(&mut self, row: i64) -> Result<(), Problem> {
        if self.tried.contains(&row) {
            return Ok(());
        }
        let there = format!("SELECT 1 FROM {} NOT INDEXED WHERE rowid = ?1", self.name);
        let there = self
            .old
            .prepare_cached(&there)
            .and_then(|mut s| s.query_row([row], |_| Ok(())).optional());
        match there {
            Ok(Some(())) => {}
            Ok(None) => return Ok(()),
            Err(e) => {
                only_damage(e)?;
                return Ok(());
            }
        }
        self.tried.insert(row);
        let (mut names, mut values) = (Vec::new(), Vec::new());
        for c in &self.columns {
            let sql = format!("SELECT {c} FROM {} NOT INDEXED WHERE rowid = ?1", self.name);
            let value = self
                .old
                .prepare_cached(&sql)
                .and_then(|mut s| s.query_row([row], |r| value_of(r, 0)));
            match value {
                Ok(v) => {
                    names.push(c.clone());
                    values.push(v);
                }
                Err(e) => only_damage(e)?,
            }
        }
        self.save(&names, values)
    }

    fn save(&mut self, names: &[String], values: Vec<Value>) -> Result<(), Problem> {
        if names.is_empty() {
            self.failed += 1;
            return Ok(());
        }
        let marks = vec!["?"; names.len()].join(", ");
        let sql = format!(
            "INSERT INTO {}({}) VALUES ({marks})",
            self.name,
            names.join(", ")
        );
        match self
            .new
            .prepare_cached(&sql)?
            .execute(params_from_iter(values))
        {
            Ok(_) => self.saved += 1,
            // It says nothing useful any more, or there are two of it.
            Err(e) => {
                only_damage(e)?;
                self.failed += 1;
            }
        }
        Ok(())
    }

    fn indexes(&self) -> Vec<String> {
        let names = || -> DbResult<Vec<String>> {
            let mut s = self.old.prepare("SELECT name FROM pragma_index_list(?1)")?;
            s.query_map([self.name], |r| r.get(0))?.collect()
        };
        names().unwrap_or_default()
    }

    /// The rows an index knows, and whether all of it could be read.
    fn rows_of(&self, index: &str) -> (Vec<i64>, bool) {
        let mut rows = Vec::new();
        let sql = format!("SELECT rowid FROM {} INDEXED BY \"{index}\"", self.name);
        let Ok(mut stmt) = self.old.prepare(&sql) else {
            return (rows, false);
        };
        let Ok(mut found) = stmt.query([]) else {
            return (rows, false);
        };
        loop {
            match found.next() {
                Ok(Some(r)) => rows.extend(r.get::<_, i64>(0)),
                Ok(None) => return (rows, true),
                Err(_) => return (rows, false),
            }
        }
    }
}

/// Damage is expected here; anything else (no memory, the disk went away) ends the repair, so a
/// list that is only out of reach isn't given up.
fn only_damage(e: rusqlite::Error) -> Result<(), Problem> {
    if is_damage(&e) {
        return Ok(());
    }
    match e.sqlite_error_code() {
        Some(
            ErrorCode::SystemIoFailure
            | ErrorCode::OutOfMemory
            | ErrorCode::DiskFull
            | ErrorCode::CannotOpen
            | ErrorCode::PermissionDenied
            | ErrorCode::DatabaseBusy
            | ErrorCode::DatabaseLocked,
        ) => Err(e.into()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ItemKind, Status};

    const DOWNLOADS: usize = 400;

    fn item(n: usize) -> DownloadItem {
        DownloadItem {
            id: format!("id-{n:04}"),
            kind: ItemKind::Http,
            url: format!("https://site.example/{n}/file.bin"),
            file_name: format!("file {n}.bin"),
            save_dir: "/dl".into(),
            status: if n.is_multiple_of(3) {
                Status::Completed
            } else {
                Status::Paused
            },
            finished_at: n.is_multiple_of(3).then_some(1_700_000_000_000),
            category: if n.is_multiple_of(2) { "mine" } else { "other" }.into(),
            queue_id: n.is_multiple_of(5).then(|| "night".to_string()),
            added_at: n as i64,
            size: Some(1000),
            downloaded: 10,
            // Every tenth one is too long for one page.
            resume: Some(serde_json::json!({"n": n, "long": "x".repeat((n % 10 / 9) * 9000)})),
            ..Default::default()
        }
    }

    /// A list with something in every table, closed properly.
    fn list() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("prism.db");
        let db = Db::open(&path).unwrap();
        for c in crate::categories::builtin_categories() {
            db.upsert_category(&c).unwrap();
        }
        db.upsert_category(&Category {
            id: "mine".into(),
            name: "Mine".into(),
            icon: "folder".into(),
            ..Default::default()
        })
        .unwrap();
        db.upsert_queue(&Queue::main()).unwrap();
        db.upsert_queue(&Queue {
            id: "night".into(),
            name: "Night".into(),
            ..Default::default()
        })
        .unwrap();
        let mut settings = crate::settings::Settings::default();
        settings.downloads.max_simultaneous = 7;
        db.set_setting("settings", &serde_json::to_string(&settings).unwrap())
            .unwrap();
        // Mixed up in the file, as after a year of use.
        for part in 0..4 {
            for n in (part..DOWNLOADS).step_by(4) {
                db.upsert_download(&item(n)).unwrap();
            }
        }
        db.count_if_empty().unwrap();
        db.checkpoint();
        drop(db);
        (dir, path)
    }

    /// The pages of a table or an index: (number, `leaf`, `internal` or `overflow`).
    fn pages(path: &Path, name: &str) -> Vec<(usize, String)> {
        let c = Connection::open(path).unwrap();
        let mut s = c
            .prepare("SELECT pageno, pagetype FROM dbstat WHERE name = ?1 ORDER BY pageno")
            .unwrap();
        let rows = s.query_map([name], |r| Ok((r.get::<_, i64>(0)? as usize, r.get(1)?)));
        rows.unwrap().collect::<DbResult<_>>().unwrap()
    }

    fn page(path: &Path, name: &str, kind: &str, nth: usize) -> usize {
        let of_kind = pages(path, name).into_iter().filter(|p| p.1 == kind);
        of_kind.map(|p| p.0).nth(nth).unwrap()
    }

    fn spoil(path: &Path, page: usize, with: u8) {
        let mut bytes = std::fs::read(path).unwrap();
        bytes[(page - 1) * PAGE..page * PAGE].fill(with);
        std::fs::write(path, bytes).unwrap();
    }

    /// What must hold after every repair: the old file is kept as it was, everything is readable
    /// and the numbers are true. Returns the report.
    fn repaired(path: &Path) -> (Repair, Saved) {
        let before = std::fs::read(path).unwrap();
        let saved = open(path).unwrap();
        let report = saved.repair.clone().expect("told");
        assert!(saved.now);
        let kept = report.kept.as_ref().unwrap();
        assert!(std::fs::read(kept).unwrap() == before, "the old file");
        let name = kept.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with("prism-damaged-20") && name.ends_with(".db"));
        assert_eq!(kept.parent(), path.parent());
        assert!(!work_dir(path).exists());
        assert!(saved.db.is_sound().unwrap());
        assert_eq!(report.downloads as usize, saved.downloads.len());
        for d in &saved.downloads {
            let n: usize = d.id[3..].parse().unwrap();
            assert_eq!(d.url, item(n).url);
            assert_eq!(d.file_name, item(n).file_name);
            let known = saved.categories.iter().any(|c| c.id == d.category);
            assert!(known, "a category that is gone");
        }
        assert!(saved.categories.len() >= crate::categories::builtin_categories().len());
        assert!(saved.queues.iter().any(|q| q.id == "main"));
        (report, saved)
    }

    fn limit(saved: &Saved) -> u32 {
        let text = saved.settings.as_deref().unwrap();
        crate::settings::Settings::from_saved(text)
            .downloads
            .max_simultaneous
    }

    #[test]
    fn a_sound_list_is_not_touched() {
        let (dir, path) = list();
        let before = std::fs::read(&path).unwrap();
        let saved = open(&path).unwrap();
        assert!(saved.repair.is_none() && !saved.now);
        assert_eq!(saved.downloads.len(), DOWNLOADS);
        drop(saved);
        assert!(std::fs::read(&path).unwrap() == before);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_bad_page_costs_only_what_was_on_it() {
        for nth in [0, 5, 20] {
            let (_dir, path) = list();
            spoil(&path, page(&path, "downloads", "leaf", nth), 0);
            let (report, saved) = repaired(&path);
            let lost = report.lost.unwrap();
            assert_eq!(report.downloads + lost, DOWNLOADS as u32);
            assert!((1..=40).contains(&lost), "{lost}");
            assert_eq!((report.settings, limit(&saved)), (true, 7));
            assert!(report.incomplete.is_empty(), "{:?}", report.incomplete);
            assert!(saved.categories.iter().any(|c| c.name == "Mine"));
            assert!(saved.queues.iter().any(|q| q.name == "Night"));
        }
    }

    /// The page that says where the rows are: an index still knows them all, but not where. Rows
    /// can't be found then, and the number says so.
    #[test]
    fn what_is_lost_is_counted_even_when_nothing_can_be_read() {
        let (_dir, path) = list();
        spoil(&path, page(&path, "downloads", "internal", 0), 0xff);
        let (report, _) = repaired(&path);
        assert_eq!((report.downloads, report.lost), (0, Some(DOWNLOADS as u32)));
        assert!(report.settings);
    }

    #[test]
    fn a_bad_index_costs_nothing() {
        let (_dir, path) = list();
        for index in ["downloads_status", "sqlite_autoindex_downloads_1"] {
            for (page, _) in pages(&path, index) {
                spoil(&path, page, 0x55);
            }
        }
        // Reading alone doesn't meet it. A write does, and the next start looks at everything.
        let first = open(&path).unwrap();
        assert!(first.repair.is_none());
        let e = first.db.upsert_download(&item(1)).unwrap_err();
        assert!(is_damage(&e), "{e}");
        note_failure(path.parent().unwrap(), &e);
        drop(first);
        let (report, _) = repaired(&path);
        assert_eq!((report.downloads, report.lost), (DOWNLOADS as u32, Some(0)));
        assert!(!path.with_file_name(SUSPECT).exists());
    }

    /// A value too long for its row is on pages of its own: the row stays without it.
    #[test]
    fn a_row_keeps_what_can_be_read_of_it() {
        let (_dir, path) = list();
        spoil(&path, page(&path, "downloads", "overflow", 0), 0xff);
        let bad = |s: &Saved| s.downloads.iter().filter(|d| d.resume.is_none()).count();
        let mut saved = open(&path).unwrap();
        if saved.repair.is_none() {
            // Whether that shows when reading depends on which part of the value it was.
            drop(saved);
            std::fs::write(path.with_file_name(SUSPECT), b"").unwrap();
            saved = open(&path).unwrap();
        }
        assert_eq!(saved.downloads.len(), DOWNLOADS);
        assert_eq!(bad(&saved), 1);
        assert_eq!(saved.repair.unwrap().lost, Some(0));
    }

    #[test]
    fn a_file_without_its_beginning_is_read_all_the_same() {
        for with in [0, 0xa5] {
            let (_dir, path) = list();
            spoil(&path, 1, with);
            let (report, saved) = repaired(&path);
            assert_eq!((report.downloads, report.lost), (DOWNLOADS as u32, Some(0)));
            assert_eq!((report.settings, limit(&saved)), (true, 7));
            // Where they are can't be known; they start again with what is in the list.
            assert_eq!(report.incomplete, ["statistics"]);
            let files = saved.db.statistics().unwrap().total.files;
            assert_eq!(files, DOWNLOADS.div_ceil(3) as u64);
        }
    }

    #[test]
    fn a_file_that_ends_too_early_gives_what_is_in_it() {
        let (_dir, path) = list();
        let bytes = std::fs::read(&path).unwrap();
        std::fs::write(&path, &bytes[..bytes.len() / 2 / PAGE * PAGE + 100]).unwrap();
        let (report, saved) = repaired(&path);
        assert!(report.downloads > 50, "{report:?}");
        assert!(report.lost.is_none_or(|l| l > 0));
        assert_eq!(limit(&saved), 7);
    }

    #[test]
    fn a_file_that_is_no_list_starts_an_empty_one() {
        for garbage in [
            b"not a database, but longer than its header is supposed to be. ".repeat(20),
            vec![0; 3 * PAGE],
            vec![0xff; 40_000],
        ] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("prism.db");
            std::fs::write(&path, &garbage).unwrap();
            let (report, _) = repaired(&path);
            assert_eq!((report.downloads, report.lost), (0, None));
            assert!(!report.settings);
            // The next start is an ordinary one that still tells about it.
            let again = open(&path).unwrap();
            assert_eq!(again.repair.as_ref(), Some(&report));
            assert!(!again.now);
            forget(&again.db).unwrap();
            drop(again);
            assert!(open(&path).unwrap().repair.is_none());
            // Damaged once more on the same day: both old files stay.
            std::fs::write(&path, b"garbage again, and long enough to be looked at").unwrap();
            let (second, _) = repaired(&path);
            assert_ne!(second.kept, report.kept);
            assert!(std::fs::read(report.kept.unwrap()).unwrap() == garbage);
        }
    }

    /// The app was killed: the newest rows are only in the log.
    #[test]
    fn what_is_only_in_the_log_is_saved_too() {
        for broken in ["header", "leaf", "empty"] {
            let (_dir, path) = list();
            let db = Db::open(&path).unwrap();
            db.upsert_download(&item(DOWNLOADS)).unwrap();
            let log = std::fs::read(beside(&path, "-wal")).unwrap();
            let file = std::fs::read(&path).unwrap();
            drop(db);
            std::fs::write(beside(&path, "-wal"), &log).unwrap();
            std::fs::write(&path, &file).unwrap();
            match broken {
                "header" => spoil(&path, 1, 0),
                "leaf" => spoil(&path, 40, 0),
                _ => std::fs::write(&path, b"").unwrap(),
            }
            let (report, saved) = repaired(&path);
            let kept = report.kept.clone().unwrap();
            assert!(std::fs::read(beside(&kept, "-wal")).unwrap() == log);
            assert!(!beside(&path, "-wal").exists() || saved.db.is_sound().unwrap());
            if broken != "empty" {
                let newest = item(DOWNLOADS).id;
                assert!(saved.downloads.iter().any(|d| d.id == newest), "{broken}");
            }
        }
    }

    /// Nothing is given up because another program has the file, or it can't be reached.
    #[test]
    fn a_list_out_of_reach_is_never_replaced() {
        let (dir, path) = list();
        let before = std::fs::read(&path).unwrap();
        let other = Connection::open(&path).unwrap();
        other
            .execute_batch("PRAGMA locking_mode=EXCLUSIVE; BEGIN EXCLUSIVE; DELETE FROM meta;")
            .unwrap();
        let e = open(&path).map(|_| ()).unwrap_err();
        assert!(!is_damage(&e), "{e}");
        other.execute_batch("ROLLBACK").unwrap();
        drop(other);
        assert!(open(&path).unwrap().repair.is_none());
        assert!(std::fs::read(&path).unwrap() == before);

        // Something that isn't a file at all.
        let folder = dir.path().join("folder/prism.db");
        std::fs::create_dir_all(&folder).unwrap();
        assert!(open(&folder).is_err() && folder.is_dir());

        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let mut alone = std::fs::OpenOptions::new();
            let held = alone.read(true).share_mode(0).open(&path).unwrap();
            assert!(!is_damage(&open(&path).map(|_| ()).unwrap_err()));
            drop(held);
            // Damaged, and held so that it can't be renamed: it stays, and works later.
            spoil(&path, page(&path, "downloads", "leaf", 3), 0);
            let damaged = std::fs::read(&path).unwrap();
            let mut shared = std::fs::OpenOptions::new();
            let held = shared.read(true).share_mode(3).open(&path).unwrap();
            assert!(open(&path).is_err());
            assert!(std::fs::read(&path).unwrap() == damaged);
            assert!(!work_dir(&path).exists());
            drop(held);
            repaired(&path);
        }
    }

    /// The app can end anywhere in a repair.
    #[test]
    fn a_repair_cut_short_is_finished() {
        for step in 0..5 {
            let (_dir, path) = list();
            spoil(&path, page(&path, "downloads", "leaf", 3), 0);
            std::fs::write(beside(&path, "-wal"), b"").unwrap();
            let damaged = std::fs::read(&path).unwrap();
            let work = work_dir(&path);
            std::fs::create_dir_all(&work).unwrap();
            let report = make_new(&path, &work).unwrap();
            let kept = report.kept.clone().unwrap();
            if step > 0 {
                std::fs::write(work.join(READY), b"").unwrap();
            }
            if step > 1 {
                std::fs::rename(beside(&path, "-wal"), beside(&kept, "-wal")).unwrap();
            }
            if step > 2 {
                std::fs::rename(&path, &kept).unwrap();
            }
            if step > 3 {
                std::fs::rename(work.join(NEW), &path).unwrap();
            }
            let saved = open(&path).unwrap();
            let told = saved.repair.clone().unwrap();
            assert_eq!(told.lost, report.lost, "step {step}");
            assert_eq!(saved.downloads.len() as u32, report.downloads);
            assert!(std::fs::read(told.kept.unwrap()).unwrap() == damaged);
            assert!(!work.exists());
        }
    }

    /// Another program (an antivirus) looks at the new file just when it is to take its place:
    /// the list stays where it was, and no empty one begins.
    #[cfg(windows)]
    #[test]
    fn a_repair_that_cannot_be_finished_now_leaves_the_list() {
        use std::os::windows::fs::OpenOptionsExt;
        let (_dir, path) = list();
        let before = std::fs::read(&path).unwrap();
        let work = work_dir(&path);
        std::fs::create_dir_all(&work).unwrap();
        let new = work.join(NEW);
        std::fs::copy(&path, &new).unwrap();
        std::fs::write(work.join(READY), b"").unwrap();
        // It may be read and written, but not renamed.
        let looks = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(3)
            .open(&new)
            .unwrap();
        assert!(put_in_place(&path).is_err());
        assert!(std::fs::read(&path).unwrap() == before, "the list");
        // The app ended after the old one got another name, and the new one is still held.
        std::fs::rename(&path, path.with_file_name("prism-damaged.db")).unwrap();
        assert!(open(&path).is_err());
        assert!(!path.exists(), "an empty list");
        drop(looks);
        assert_eq!(open(&path).unwrap().downloads.len(), DOWNLOADS);
    }

    /// Any bytes in any place: it starts, it ends in a sensible time, and the old file is there.
    /// `PRISM_REPAIR_ROUNDS` runs more of it.
    #[test]
    fn no_damage_stops_the_start() {
        let (_dir, good) = list();
        let good = std::fs::read(&good).unwrap();
        let rounds = std::env::var("PRISM_REPAIR_ROUNDS").ok();
        let rounds = rounds.and_then(|r| r.parse().ok()).unwrap_or(60);
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = |below: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % below.max(1) as u64) as usize
        };
        let (mut repaired, mut slowest) = (0, std::time::Duration::ZERO);
        for round in 0..rounds {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("prism.db");
            let mut bytes = good.clone();
            match round % 4 {
                // Single bytes, often in the pages' own headers.
                0 => {
                    for _ in 0..40 {
                        let at = next(bytes.len() / PAGE) * PAGE + next(100);
                        bytes[at] = next(256) as u8;
                    }
                }
                // Whole pages of something else.
                1 => {
                    for _ in 0..5 {
                        let (to, from) = (next(bytes.len() / PAGE), next(bytes.len() / PAGE));
                        bytes.copy_within(from * PAGE..(from + 1) * PAGE, to * PAGE);
                    }
                }
                2 => bytes.truncate(next(good.len())),
                _ => {
                    let from = next(bytes.len());
                    let to = (from + next(60_000)).min(good.len());
                    bytes[from..to].fill(next(256) as u8);
                }
            }
            std::fs::write(&path, &bytes).unwrap();
            let since = std::time::Instant::now();
            // Damage that only a check finds isn't a reason to stop either.
            std::fs::write(dir.path().join(SUSPECT), b"").unwrap();
            let saved =
                open(&path).unwrap_or_else(|e| panic!("round {round}: {e} {:?}", repair(&path)));
            slowest = slowest.max(since.elapsed());
            if let Some(r) = &saved.repair {
                repaired += 1;
                let kept = std::fs::read(r.kept.as_ref().unwrap()).unwrap();
                assert!(kept == bytes, "round {round}");
            }
            for d in &saved.downloads {
                saved.db.upsert_download(d).unwrap();
            }
        }
        assert!(repaired > rounds / 2, "{repaired}");
        println!("{repaired} of {rounds} repaired, the slowest in {slowest:?}");
        assert!(slowest < std::time::Duration::from_secs(20), "{slowest:?}");
    }
}
