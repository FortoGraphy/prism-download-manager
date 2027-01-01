//! What to do with a database file that doesn't open. A full disk, another program's lock or a
//! phone that wasn't unlocked yet say nothing about the file, so only a broken one is ever moved
//! out of the way, and nothing is ever deleted.

use rusqlite::config::DbConfig;
use rusqlite::types::{Value, ValueRef};
use rusqlite::{Connection, OpenFlags, ffi};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Whether the file itself can't be read, today or any other day.
pub fn is_damaged(e: &rusqlite::Error) -> bool {
    use rusqlite::ErrorCode as C;
    matches!(
        e.sqlite_error_code(),
        Some(C::DatabaseCorrupt | C::NotADatabase)
    )
}

/// A name next to `path`: "tube.db" with "-wal" is "tube.db-wal".
fn beside(path: &Path, end: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(end);
    path.with_file_name(name)
}

fn named(path: &Path, middle: &str) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let ext = path.extension().unwrap_or_default().to_string_lossy();
    path.with_file_name(format!("{stem}.{middle}.{ext}"))
}

/// The files SQLite keeps next to a database.
const BESIDE: [&str; 2] = ["-wal", "-shm"];

/// A free name for a damaged database: "tube.bad-20261224-101500.db". A name that is taken stays
/// taken: an older copy may be the only good one.
fn name_aside(path: &Path) -> PathBuf {
    let time = chrono::Utc::now().format("%Y%m%d-%H%M%S");
    let to = |n: u32| match n {
        1 => named(path, &format!("bad-{time}")),
        n => named(path, &format!("bad-{time}-{n}")),
    };
    let taken = |at: &Path| at.exists() || BESIDE.iter().any(|end| beside(at, end).exists());
    to((1..).find(|n| !taken(&to(*n))).unwrap_or(1))
}

fn move_aside(path: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::rename(path, to)?;
    // Left behind, they would do no harm to a new empty file: it doesn't take them.
    for end in BESIDE {
        let _ = std::fs::rename(beside(path, end), beside(to, end));
    }
    Ok(())
}

/// Renames a damaged database, together with the changes SQLite keeps next to it.
pub fn put_aside(path: &Path) -> std::io::Result<PathBuf> {
    let to = name_aside(path);
    move_aside(path, &to)?;
    Ok(to)
}

/// Deletes the damaged copies next to `path`: the user wants everything they remember forgotten.
pub fn forget_aside(path: &Path) {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let start = format!("{stem}.bad-");
    let files = path.parent().and_then(|d| std::fs::read_dir(d).ok());
    for f in files.into_iter().flatten().flatten() {
        if f.file_name().to_string_lossy().starts_with(&start)
            && let Err(e) = std::fs::remove_file(f.path())
        {
            tracing::warn!("a damaged copy stays: {e}");
        }
    }
}

/// Whether every page of the file can be read. Looks through all of it, on a connection of its
/// own. A file that only can't be opened right now isn't a sick one.
pub fn is_healthy(path: &Path) -> bool {
    let look = || {
        let c = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        c.busy_timeout(std::time::Duration::from_secs(5))?;
        c.query_row("PRAGMA quick_check(1)", [], |r| r.get::<_, String>(0))
    };
    match look() {
        Ok(answer) => answer == "ok",
        Err(e) => !is_damaged(&e),
    }
}

// ----- wishes for later ----------------------------------------------------------------------

/// Something the user wanted cleared while the file couldn't be opened.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wish {
    pub what: String,
    /// Only what is from this time on, in milliseconds; 0 = everything.
    pub since: i64,
    /// When it was wished: what came later stays.
    pub at: i64,
}

fn wish_file(path: &Path) -> PathBuf {
    beside(path, ".clear")
}

/// Writes the wish down next to the database. The one who opens it asks for [`wishes`] before
/// anything of it is shown.
pub fn wish(path: &Path, what: &str, since: i64) -> std::io::Result<()> {
    let mut all = wishes(path);
    all.push(Wish {
        what: what.into(),
        since,
        at: crate::now_ms(),
    });
    let text = serde_json::to_vec(&all)?;
    let half = beside(path, ".clear-new");
    let mut file = std::fs::File::create(&half)?;
    std::io::Write::write_all(&mut file, &text)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(half, wish_file(path))
}

pub fn wishes(path: &Path) -> Vec<Wish> {
    let text = std::fs::read(wish_file(path)).unwrap_or_default();
    serde_json::from_slice(&text).unwrap_or_default()
}

pub fn wishes_done(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(wish_file(path)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

// ----- repair -------------------------------------------------------------------------------

/// A table to save from a damaged file.
#[derive(Clone, Copy, Debug)]
pub struct Table {
    pub name: &'static str,
    /// A column worth having alone: SQLite keeps it a second time in an index, which often is
    /// fine when the row itself isn't. The other columns are then empty.
    pub key: Option<&'static str>,
}

/// What could still be read of a damaged file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rescue {
    pub rows: u64,
    /// Nothing is missing.
    pub whole: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum RepairError {
    #[error("{0}")]
    Db(#[from] rusqlite::Error),
    #[error("{0}")]
    File(#[from] std::io::Error),
}

impl RepairError {
    /// The device is in the way (no space, no rights), not the file: another time it may work.
    pub fn may_pass(&self) -> bool {
        use rusqlite::ErrorCode as C;
        match self {
            Self::File(_) => true,
            Self::Db(e) => matches!(
                e.sqlite_error_code(),
                Some(
                    C::DiskFull
                        | C::CannotOpen
                        | C::ReadOnly
                        | C::SystemIoFailure
                        | C::DatabaseBusy
                        | C::DatabaseLocked
                        | C::PermissionDenied
                        | C::OutOfMemory
                )
            ),
        }
    }
}

/// Replaces the damaged database at `path` by a new one with every row that can still be read;
/// the damaged one stays next to it. `create` makes the tables, `finish` mends what refers to
/// lost rows and writes down what happened (the name is that of the damaged file).
///
/// The new file is complete before the old one moves, so an app killed at any moment loses
/// nothing: the next start repeats it, or ends it in [`end_repair`].
pub fn repair(
    path: &Path,
    tables: &[Table],
    create: impl FnOnce(&mut Connection) -> rusqlite::Result<()>,
    finish: impl FnOnce(&Connection, Rescue, &str) -> rusqlite::Result<()>,
) -> Result<Rescue, RepairError> {
    let (fresh, copy) = (named(path, "new"), named(path, "copy"));
    remove(&fresh)?;
    remove(&copy)?;
    let aside = name_aside(path);
    let rescue = {
        let mut new = Connection::open(&fresh)?;
        create(&mut new)?;
        // Rows refer to others that may be lost; `finish` puts that right.
        new.pragma_update(None, "foreign_keys", false)?;
        let new = new.transaction()?;
        let mut rescue = Rescue {
            rows: 0,
            whole: true,
        };
        let known = |c: &Connection| {
            let is_there = |t: &Table| columns(c, t.name).is_ok_and(|c| !c.is_empty());
            tables.iter().any(is_there)
        };
        let whole = Some(path).filter(|p| !is_only_changes(p));
        let old = match whole.and_then(|p| open_damaged(p).ok()).filter(known) {
            Some(old) => Ok(old),
            None => {
                // Which tables there are, or were: that goes too.
                rescue.whole = false;
                copy_with_first_page(path, &copy, &fresh)?;
                open_damaged(&copy).map_err(RepairError::from)
            }
        };
        match old {
            Ok(old) => {
                for table in tables {
                    let (rows, whole) = save_table(&old, &new, table)?;
                    rescue.rows += rows;
                    rescue.whole &= whole;
                }
            }
            Err(e) if e.may_pass() => return Err(e),
            Err(e) => tracing::error!("nothing of the damaged file can be read: {e}"),
        }
        let kept = aside.file_name().unwrap_or_default().to_string_lossy();
        finish(&new, rescue, &kept)?;
        new.commit()?;
        rescue
    };
    let _ = remove(&copy);
    move_aside(path, &aside)?;
    end_repair(path)?;
    Ok(rescue)
}

/// Deletes a database with all that belongs to it.
fn remove(path: &Path) -> std::io::Result<()> {
    for end in ["", "-journal", "-wal", "-shm"] {
        match std::fs::remove_file(beside(path, end)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(())
}

/// Opens the database for good, after it ended a repair the app was killed in.
pub fn open(path: &Path) -> rusqlite::Result<Connection> {
    end_repair(path).map_err(|e| {
        let full = e.kind() == std::io::ErrorKind::StorageFull;
        let code = if full {
            ffi::SQLITE_FULL
        } else {
            ffi::SQLITE_CANTOPEN
        };
        rusqlite::Error::SqliteFailure(ffi::Error::new(code), Some(e.to_string()))
    })?;
    if is_only_changes(path) {
        let text = "the file is empty, the changes next to it aren't".to_string();
        let error = ffi::Error::new(ffi::SQLITE_CORRUPT);
        return Err(rusqlite::Error::SqliteFailure(error, Some(text)));
    }
    Connection::open(path)
}

/// A file without any length and with changes next to it: SQLite would delete them, also when it
/// opens it only for reading.
fn is_only_changes(path: &Path) -> bool {
    let length = |p: &Path| std::fs::metadata(p).map(|m| m.len());
    length(path).is_ok_and(|n| n == 0) && length(&beside(path, "-wal")).is_ok_and(|n| n > 0)
}

/// Puts the repaired file in its place, if it isn't there yet.
fn end_repair(path: &Path) -> std::io::Result<()> {
    let fresh = named(path, "new");
    if path.exists() || !fresh.exists() {
        return Ok(());
    }
    // Changes of the damaged file would be written into the new one.
    for end in BESIDE {
        match std::fs::remove_file(beside(path, end)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    std::fs::rename(fresh, path)
}

/// The first page says where the tables are. Prism makes them always the same way, so the one of
/// a new file fits a damaged file that lost its own.
fn copy_with_first_page(path: &Path, copy: &Path, fresh: &Path) -> std::io::Result<()> {
    use std::io::{Read, Seek, SeekFrom, Write};
    let mut first = [0u8; 4096];
    std::fs::File::open(fresh)?.read_exact(&mut first)?;
    let pages = std::fs::copy(path, copy)?.div_ceil(4096).max(1);
    let changes = beside(path, "-wal");
    if changes.exists() {
        std::fs::copy(changes, beside(copy, "-wal"))?;
    }
    // It has changes in the file next to it, this many pages, and no unused ones.
    first[18..20].fill(2);
    first[28..32].copy_from_slice(&u32::try_from(pages).unwrap_or(u32::MAX).to_be_bytes());
    first[32..40].fill(0);
    // Valid only together with the number at 24.
    first.copy_within(24..28, 92);
    let mut file = std::fs::OpenOptions::new().write(true).open(copy)?;
    file.seek(SeekFrom::Start(0))?;
    file.write_all(&first)?;
    file.set_len(pages * 4096)
}

/// Only for reading, and closing it doesn't write either.
fn open_damaged(path: &Path) -> rusqlite::Result<Connection> {
    let c = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    c.busy_timeout(std::time::Duration::from_secs(5))?;
    c.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
    // Goes on after a table whose definition can't be read.
    c.pragma_update(None, "writable_schema", true)?;
    // The first look at the file itself.
    c.query_row("SELECT COUNT(*) FROM sqlite_master", [], |_| Ok(()))?;
    Ok(c)
}

struct Column {
    name: String,
    text: bool,
    number: bool,
    required: bool,
}

fn columns(c: &Connection, table: &str) -> rusqlite::Result<Vec<Column>> {
    let mut query = c.prepare("SELECT name, type, \"notnull\" FROM pragma_table_info(?1)")?;
    query
        .query_map([table], |r| {
            let kind: String = r.get(1)?;
            Ok(Column {
                name: r.get(0)?,
                text: kind.eq_ignore_ascii_case("text"),
                number: kind.eq_ignore_ascii_case("integer"),
                required: r.get(2)?,
            })
        })?
        .collect()
}

type Rows = BTreeMap<i64, Vec<Value>>;

/// Copies a table. The answer: how many rows, and whether that is all of them.
fn save_table(old: &Connection, new: &Connection, table: &Table) -> rusqlite::Result<(u64, bool)> {
    let version = |c: &Connection| c.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0));
    let known = match columns(old, table.name) {
        Ok(c) if !c.is_empty() => c,
        // An older version didn't have it.
        Ok(_) => return Ok((0, version(old).ok() < version(new).ok())),
        Err(_) => return Ok((0, false)),
    };
    let mut wanted = columns(new, table.name)?;
    wanted.retain(|c| known.iter().any(|k| k.name == c.name));
    let names: Vec<String> = wanted.iter().map(|c| format!("\"{}\"", c.name)).collect();
    let mut reader = Reader {
        old,
        sql: format!(
            "SELECT rowid, {} FROM \"{}\" NOT INDEXED WHERE rowid BETWEEN ?1 AND ?2 ORDER BY rowid",
            names.join(", "),
            table.name
        ),
        columns: &wanted,
        rows: Rows::new(),
        looks: 20_000,
        whole: true,
    };
    reader.all();
    let (mut rows, whole) = (reader.rows, reader.whole);
    if !whole && let Some(key) = table.key {
        let place = wanted.iter().position(|c| c.name == key);
        for (id, value) in keys(old, table.name, key) {
            rows.entry(id).or_insert_with(|| {
                let empty = |c: &Column| match c {
                    c if !c.required => Value::Null,
                    c if c.number => Value::Integer(0),
                    _ => Value::Text(String::new()),
                };
                let mut row: Vec<Value> = wanted.iter().map(empty).collect();
                if let Some(at) = place {
                    row[at] = Value::Text(value);
                }
                row
            });
        }
    }
    let marks: Vec<String> = (1..=names.len()).map(|n| format!("?{n}")).collect();
    let mut insert = new.prepare(&format!(
        "INSERT OR REPLACE INTO \"{}\"({}) VALUES ({})",
        table.name,
        names.join(", "),
        marks.join(", ")
    ))?;
    let mut saved = 0;
    for row in rows.into_values() {
        match insert.execute(rusqlite::params_from_iter(row)) {
            Ok(_) => saved += 1,
            Err(e) if e.sqlite_error_code() == Some(rusqlite::ErrorCode::ConstraintViolation) => {}
            Err(e) => return Err(e),
        }
    }
    Ok((saved, whole))
}

/// The values of a column from its index, from both ends up to a broken place.
fn keys(old: &Connection, table: &str, key: &str) -> Vec<(i64, String)> {
    let mut out = Vec::new();
    for order in ["ASC", "DESC"] {
        let sql = format!("SELECT rowid, \"{key}\" FROM \"{table}\" ORDER BY \"{key}\" {order}");
        let Ok(mut query) = old.prepare(&sql) else {
            continue;
        };
        let Ok(rows) = query.query_map([], |r| Ok((r.get(0)?, r.get(1)?))) else {
            continue;
        };
        out.extend(rows.map_while(Result::ok));
    }
    out
}

/// Reads a table around its broken places.
struct Reader<'a> {
    old: &'a Connection,
    sql: String,
    columns: &'a [Column],
    rows: Rows,
    /// How many more times it may look into the file: a broken page near the top of a big table
    /// hides thousands of places.
    looks: u32,
    whole: bool,
}

impl Reader<'_> {
    fn all(&mut self) {
        let mut from = i64::MIN;
        loop {
            let (last, done) = self.read(from, i64::MAX, false);
            if done {
                return;
            }
            self.whole = false;
            let broken = last.map_or(from.max(0), |l| l + 1);
            // Behind the broken place, in longer and longer steps.
            let mut found = None;
            for step in (0..62).map(|n| 1i64 << n) {
                let Some(at) = broken.checked_add(step) else {
                    break;
                };
                let (last, done) = self.read(at, i64::MAX, false);
                if last.is_some() || done {
                    found = Some((at, last, done));
                    break;
                }
            }
            let Some((at, last, done)) = found else {
                // The end of the table is broken. From the other side, and a look between.
                let (last, _) = self.read(broken, i64::MAX, true);
                let end = last.unwrap_or(broken.saturating_add(1 << 16));
                self.between(broken, end - 1);
                return;
            };
            self.between(broken, at - 1);
            match last {
                Some(last) if !done => from = last + 1,
                _ => return,
            }
        }
    }

    /// The rows from `lo` to `hi`, between them somewhere a broken place.
    fn between(&mut self, mut lo: i64, mut hi: i64) {
        if lo > hi || self.looks == 0 {
            return;
        }
        let (last, done) = self.read(lo, hi, false);
        if done {
            return;
        }
        lo = last.map_or(lo, |l| l + 1);
        let (last, _) = self.read(lo, hi, true);
        hi = last.map_or(hi, |l| l - 1);
        if lo < hi {
            let middle = lo + (hi - lo) / 2;
            self.between(lo, middle);
            self.between(middle + 1, hi);
        }
    }

    /// Reads until the end (true) or a broken place, and says which row was the last.
    fn read(&mut self, lo: i64, hi: i64, down: bool) -> (Option<i64>, bool) {
        let mut last = None;
        if self.looks == 0 {
            return (last, false);
        }
        self.looks -= 1;
        let sql = format!("{}{}", self.sql, if down { " DESC" } else { "" });
        let Ok(mut query) = self.old.prepare_cached(&sql) else {
            return (last, false);
        };
        let Ok(mut rows) = query.query([lo, hi]) else {
            return (last, false);
        };
        loop {
            let row = match rows.next() {
                Ok(Some(row)) => row,
                Ok(None) => return (last, true),
                Err(_) => return (last, false),
            };
            // A broken tree can lead round in a circle.
            let Some(id) = row.get::<_, i64>(0).ok().filter(|id| {
                (lo..=hi).contains(id) && last.is_none_or(|l| if down { *id < l } else { *id > l })
            }) else {
                return (last, false);
            };
            last = Some(id);
            let values: Option<Vec<Value>> = (self.columns.iter().enumerate())
                .map(|(at, column)| sound(row.get_ref(at + 1).ok()?, column))
                .collect();
            match values {
                Some(values) => {
                    self.rows.insert(id, values);
                }
                None => self.whole = false,
            }
        }
    }
}

/// The value as the column should have it: one with nonsense would later stop the reading of the
/// whole list.
fn sound(value: ValueRef, column: &Column) -> Option<Value> {
    match value {
        ValueRef::Text(t) if column.text => Some(Value::Text(match std::str::from_utf8(t) {
            Ok(t) => t.to_string(),
            Err(_) => String::from_utf8_lossy(t).into_owned(),
        })),
        // Counts, places and times in milliseconds: none is negative or behind the year 2248.
        ValueRef::Integer(n) if column.number && (0..=1 << 43).contains(&n) => {
            Some(Value::Integer(n))
        }
        ValueRef::Integer(_) if column.number && column.required => Some(Value::Integer(0)),
        value if !column.text && !column.number => value.try_into().ok(),
        _ if !column.required => Some(Value::Null),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_never_replaces_an_older_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tube.db");
        let mut kept = Vec::new();
        for text in ["one", "two", "three"] {
            std::fs::write(&path, text).unwrap();
            std::fs::write(dir.path().join("tube.db-wal"), format!("{text} wal")).unwrap();
            kept.push((put_aside(&path).unwrap(), text));
            assert!(!path.exists());
        }
        for (at, text) in kept {
            assert_eq!(std::fs::read_to_string(&at).unwrap(), text);
            let wal = format!("{}-wal", at.to_string_lossy());
            assert_eq!(std::fs::read_to_string(wal).unwrap(), format!("{text} wal"));
        }
    }
}
