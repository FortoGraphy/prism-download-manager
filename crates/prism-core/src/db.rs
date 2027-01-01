//! SQLite persistence.
//!
//! One connection guarded by a mutex: every statement is tiny (single-row
//! updates, a periodic batched checkpoint), so contention is negligible and we
//! avoid a connection pool. WAL + `synchronous=NORMAL` keeps writes cheap while
//! staying consistent after a crash; checkpoints of resume state use explicit
//! transactions so a power loss leaves either the old or the new state.

use crate::model::*;
use crate::stats::{StatEntry, Statistics, TOP_HOSTS, Total};
use parking_lot::Mutex;
use rusqlite::config::DbConfig;
use rusqlite::types::ValueRef;
use rusqlite::{Connection, ErrorCode, OptionalExtension, Row, params};
use std::path::{Path, PathBuf};

pub type DbResult<T> = Result<T, rusqlite::Error>;

const SCHEMA_VERSION: i64 = 3;

pub struct Db {
    conn: Mutex<Connection>,
}

impl Db {
    pub fn open(path: &Path) -> DbResult<Self> {
        let e = match Self::init(Connection::open(path)?, false) {
            Ok(db) => return Ok(db),
            Err(e) => e,
        };
        // A full disk has no room for `-shm`, through which programs share a database. Who has
        // it alone needs none: everything can be read, and written once there is room again.
        let full = matches!(
            e.sqlite_error_code(),
            Some(ErrorCode::DiskFull | ErrorCode::SystemIoFailure | ErrorCode::CannotOpen)
        );
        if !full {
            return Err(e);
        }
        tracing::error!("open the database: {e}");
        Self::init(Connection::open(path)?, true).map_err(|_| e)
    }

    /// Writes the WAL back into the main database file (on shutdown).
    pub fn checkpoint(&self) {
        let conn = self.conn.lock();
        if let Err(e) = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);") {
            tracing::warn!("database checkpoint failed: {e}");
        }
    }

    pub fn open_in_memory() -> DbResult<Self> {
        Self::init(Connection::open_in_memory()?, false)
    }

    /// Whether closing the database writes its log back into the file: not while it may turn out
    /// to be damaged, or the old file isn't as it was found.
    pub(crate) fn keep_log(&self, keep: bool) -> DbResult<()> {
        keep_log(&self.conn.lock(), keep)
    }

    fn init(conn: Connection, alone: bool) -> DbResult<Self> {
        keep_log(&conn, true)?;
        if alone {
            conn.execute_batch("PRAGMA locking_mode=EXCLUSIVE;")?;
        }
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA synchronous=NORMAL;
             PRAGMA foreign_keys=ON;
             PRAGMA busy_timeout=5000;",
        )?;
        let db = Self {
            conn: Mutex::new(conn),
        };
        if db.migrate()?
            && let Err(e) = db.count_finished_downloads()
        {
            tracing::error!("statistics: {e}");
            // The next start makes them again and counts what is in the list then.
            let _ = db.conn.lock().execute_batch("DROP TABLE stats;");
        }
        db.keep_log(false)?;
        Ok(db)
    }

    /// For [`crate::repair`].
    pub(crate) fn with_connection<R>(&self, f: impl FnOnce(&mut Connection) -> R) -> R {
        f(&mut self.conn.lock())
    }

    /// Looks at the whole file. It takes a while, so only when there is a reason to.
    pub(crate) fn is_sound(&self) -> DbResult<bool> {
        self.conn
            .lock()
            .query_row("PRAGMA quick_check(1)", [], |r| r.get::<_, String>(0))
            .map(|answer| answer == "ok")
    }

    /// Statistics that are gone start again with what is in the list.
    pub(crate) fn count_if_empty(&self) -> DbResult<()> {
        let any = self
            .conn
            .lock()
            .prepare("SELECT 1 FROM stats")?
            .exists([])?;
        if any {
            return Ok(());
        }
        self.count_finished_downloads()
    }

    /// New statistics start with the finished downloads that are in the list (and the trash).
    fn count_finished_downloads(&self) -> DbResult<()> {
        let entries: Vec<StatEntry> = self
            .downloads()?
            .iter()
            .filter(|d| d.status == Status::Completed)
            .map(StatEntry::of)
            .collect();
        self.add_stats(&entries)
    }

    /// Updates the tables to this version. True when the statistics table is new.
    fn migrate(&self) -> DbResult<bool> {
        let conn = self.conn.lock();
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);",
        )?;
        let version: i64 = conn
            .query_row(
                "SELECT value FROM meta WHERE key='schema_version'",
                [],
                |r| r.get::<_, String>(0),
            )
            .optional()?
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        if version < 1 {
            conn.execute_batch(
                "BEGIN;
                CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                CREATE TABLE IF NOT EXISTS categories (
                    id TEXT PRIMARY KEY, name TEXT NOT NULL, icon TEXT NOT NULL,
                    extensions TEXT NOT NULL, save_dir TEXT, builtin INTEGER NOT NULL,
                    position INTEGER NOT NULL);
                CREATE TABLE IF NOT EXISTS queues (
                    id TEXT PRIMARY KEY, name TEXT NOT NULL, max_concurrent INTEGER NOT NULL,
                    speed_limit INTEGER NOT NULL, position INTEGER NOT NULL, builtin INTEGER NOT NULL,
                    schedule TEXT NOT NULL, running INTEGER NOT NULL DEFAULT 0);
                CREATE TABLE IF NOT EXISTS downloads (
                    id TEXT PRIMARY KEY, kind TEXT NOT NULL, url TEXT NOT NULL, final_url TEXT,
                    file_name TEXT NOT NULL, save_dir TEXT NOT NULL, size INTEGER,
                    downloaded INTEGER NOT NULL DEFAULT 0, status TEXT NOT NULL, error TEXT,
                    category TEXT NOT NULL, queue_id TEXT, description TEXT NOT NULL DEFAULT '',
                    referer TEXT, added_at INTEGER NOT NULL, last_try_at INTEGER, finished_at INTEGER,
                    resumable INTEGER, connections INTEGER NOT NULL, speed_limit INTEGER NOT NULL DEFAULT 0,
                    checksum TEXT, trashed INTEGER NOT NULL DEFAULT 0, position INTEGER NOT NULL DEFAULT 0,
                    mirrors TEXT NOT NULL DEFAULT '[]', grabber_project TEXT,
                    request TEXT, resume TEXT, media TEXT);
                CREATE INDEX IF NOT EXISTS downloads_status ON downloads(status);
                CREATE INDEX IF NOT EXISTS downloads_queue ON downloads(queue_id, position);
                CREATE TABLE IF NOT EXISTS grabber_projects (
                    id TEXT PRIMARY KEY, name TEXT NOT NULL, config TEXT NOT NULL,
                    results TEXT NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL);
                COMMIT;",
            )?;
        }
        // 2: "Keep in list" (#217). Checked by name, not by version: an older Prism run in between
        // writes version 1 back but keeps the column.
        let has_pinned = conn
            .prepare("SELECT 1 FROM pragma_table_info('downloads') WHERE name = 'pinned'")?
            .exists([])?;
        if !has_pinned {
            conn.execute_batch(
                "ALTER TABLE downloads ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0;",
            )?;
        }
        // 3: download statistics, totals per day, site and category (Settings › Statistics).
        let has_stats = conn
            .prepare("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'stats'")?
            .exists([])?;
        // What fails from here on (the disk is full) isn't needed to read the downloads, and the
        // next start does it.
        let new_stats = !has_stats
            && conn
                .execute_batch(
                    "CREATE TABLE stats (
                    day TEXT NOT NULL, host TEXT NOT NULL, category TEXT NOT NULL,
                    files INTEGER NOT NULL, bytes INTEGER NOT NULL,
                    PRIMARY KEY (day, host, category));",
                )
                .inspect_err(|e| tracing::error!("statistics: {e}"))
                .is_ok();
        if version != SCHEMA_VERSION
            && let Err(e) = conn.execute(
                "INSERT OR REPLACE INTO meta(key, value) VALUES ('schema_version', ?1)",
                params![SCHEMA_VERSION.to_string()],
            )
        {
            tracing::error!("save the database version: {e}");
        }
        Ok(new_stats)
    }

    // ----- statistics -----------------------------------------------------------------------

    /// Counts finished downloads into the statistics.
    pub fn add_stats(&self, entries: &[StatEntry]) -> DbResult<()> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        {
            let mut add = tx.prepare(
                "INSERT INTO stats(day, host, category, files, bytes) VALUES (?1, ?2, ?3, 1, ?4)
                 ON CONFLICT(day, host, category)
                 DO UPDATE SET files = files + 1, bytes = bytes + excluded.bytes",
            )?;
            for e in entries {
                let bytes = i64::try_from(e.bytes).unwrap_or(i64::MAX);
                add.execute(params![e.day, e.host, e.category, bytes])?;
            }
        }
        tx.commit()
    }

    pub fn statistics(&self) -> DbResult<Statistics> {
        self.statistics_excluding(&[])
    }

    /// The statistics without the sites in `hidden` and their subdomains (PR #380). They are
    /// left out before grouping and ranking, so every total counts the same downloads; their
    /// history stays and comes back when a site is taken off the list.
    pub(crate) fn statistics_excluding(&self, hidden: &[String]) -> DbResult<Statistics> {
        let sites = serde_json::to_string(hidden)
            .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
        let conn = self.conn.lock();
        let totals = |sql: &str| -> DbResult<Vec<Total>> {
            // A leading dot on both sides matches the site itself and whole subdomains only.
            // The list is bound as one JSON array, so no part of a site name is read as SQL.
            let mut stmt = conn.prepare(&format!(
                "WITH visible AS (
                    SELECT * FROM stats WHERE ?1 = '[]' OR NOT EXISTS (
                        SELECT 1 FROM json_each(?1) AS site
                        WHERE site.value <> '' AND
                            substr('.' || rtrim(host, '.'), -length(site.value) - 1)
                            = '.' || site.value COLLATE NOCASE
                    )
                 ) {sql}"
            ))?;
            stmt.query_map([&sites], |r| {
                Ok(Total {
                    key: r.get(0)?,
                    files: r.get::<_, i64>(1)?.max(0) as u64,
                    bytes: r.get::<_, i64>(2)?.max(0) as u64,
                })
            })?
            .collect()
        };
        let days =
            totals("SELECT day, SUM(files), SUM(bytes) FROM visible GROUP BY day ORDER BY day")?;
        let hosts = totals(&format!(
            "SELECT host, SUM(files), SUM(bytes) FROM visible GROUP BY host
             ORDER BY SUM(bytes) DESC, host LIMIT {TOP_HOSTS}"
        ))?;
        let categories = totals(
            "SELECT category, SUM(files), SUM(bytes) FROM visible GROUP BY category
             ORDER BY SUM(bytes) DESC, category",
        )?;
        let total = Total {
            key: String::new(),
            files: days.iter().map(|d| d.files).sum(),
            bytes: days.iter().map(|d| d.bytes).sum(),
        };
        Ok(Statistics {
            days,
            hosts,
            categories,
            total,
        })
    }

    /// Settings › Statistics › Clear: they count again from now on.
    pub fn clear_stats(&self) -> DbResult<()> {
        self.conn.lock().execute("DELETE FROM stats", [])?;
        Ok(())
    }

    // ----- settings -------------------------------------------------------------------------

    pub fn get_setting(&self, key: &str) -> DbResult<Option<String>> {
        self.conn
            .lock()
            .query_row(
                "SELECT value FROM settings WHERE key=?1",
                params![key],
                |r| {
                    Ok(match r.get_ref(0)? {
                        ValueRef::Text(t) | ValueRef::Blob(t) => {
                            Some(String::from_utf8_lossy(t).into_owned())
                        }
                        _ => None,
                    })
                },
            )
            .optional()
            .map(Option::flatten)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> DbResult<()> {
        self.conn.lock().execute(
            "INSERT INTO settings(key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    // ----- categories -----------------------------------------------------------------------

    pub fn categories(&self) -> DbResult<Vec<Category>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT id, name, icon, extensions, save_dir, builtin, position FROM categories ORDER BY position",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Category {
                id: r.get(0)?,
                name: r.get(1)?,
                icon: r.get(2)?,
                extensions: json_col(r, 3)?,
                save_dir: r.get::<_, Option<String>>(4)?.map(PathBuf::from),
                builtin: r.get(5)?,
                position: r.get(6)?,
            })
        })?;
        readable(rows)
    }

    pub fn upsert_category(&self, c: &Category) -> DbResult<()> {
        self.conn.lock().execute(
            "INSERT INTO categories(id, name, icon, extensions, save_dir, builtin, position)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(id) DO UPDATE SET name=excluded.name, icon=excluded.icon,
               extensions=excluded.extensions, save_dir=excluded.save_dir, position=excluded.position",
            params![
                c.id,
                c.name,
                c.icon,
                to_json(&c.extensions),
                c.save_dir.as_ref().map(|p| p.to_string_lossy().into_owned()),
                c.builtin,
                c.position
            ],
        )?;
        Ok(())
    }

    pub fn delete_category(&self, id: &str) -> DbResult<()> {
        let conn = self.conn.lock();
        conn.execute(
            "UPDATE downloads SET category='other' WHERE category=?1",
            params![id],
        )?;
        conn.execute(
            "DELETE FROM categories WHERE id=?1 AND builtin=0",
            params![id],
        )?;
        Ok(())
    }

    // ----- queues ---------------------------------------------------------------------------

    pub fn queues(&self) -> DbResult<Vec<Queue>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT id, name, max_concurrent, speed_limit, position, builtin, schedule, running
             FROM queues ORDER BY position",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Queue {
                id: r.get(0)?,
                name: r.get(1)?,
                max_concurrent: r.get(2)?,
                speed_limit: r.get::<_, i64>(3)? as u64,
                position: r.get(4)?,
                builtin: r.get(5)?,
                schedule: json_col(r, 6)?,
                running: r.get(7)?,
            })
        })?;
        readable(rows)
    }

    pub fn upsert_queue(&self, q: &Queue) -> DbResult<()> {
        self.conn.lock().execute(
            "INSERT INTO queues(id, name, max_concurrent, speed_limit, position, builtin, schedule, running)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(id) DO UPDATE SET name=excluded.name, max_concurrent=excluded.max_concurrent,
               speed_limit=excluded.speed_limit, position=excluded.position, schedule=excluded.schedule,
               running=excluded.running",
            params![
                q.id,
                q.name,
                q.max_concurrent,
                q.speed_limit as i64,
                q.position,
                q.builtin,
                to_json(&q.schedule),
                q.running
            ],
        )?;
        Ok(())
    }

    pub fn delete_queue(&self, id: &str) -> DbResult<()> {
        let conn = self.conn.lock();
        conn.execute(
            "UPDATE downloads SET queue_id=NULL WHERE queue_id=?1",
            params![id],
        )?;
        conn.execute("DELETE FROM queues WHERE id=?1 AND builtin=0", params![id])?;
        Ok(())
    }

    // ----- downloads ------------------------------------------------------------------------

    /// Every download that can be read. A damaged row is left out and stays in the database.
    pub fn downloads(&self) -> DbResult<Vec<DownloadItem>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(&format!(
            "SELECT {DOWNLOAD_COLUMNS} FROM downloads ORDER BY added_at, position"
        ))?;
        readable(stmt.query_map([], row_to_item)?)
    }

    pub fn download(&self, id: &str) -> DbResult<Option<DownloadItem>> {
        let conn = self.conn.lock();
        conn.query_row(
            &format!("SELECT {DOWNLOAD_COLUMNS} FROM downloads WHERE id=?1"),
            params![id],
            row_to_item,
        )
        .optional()
    }

    pub fn upsert_download(&self, d: &DownloadItem) -> DbResult<()> {
        let conn = self.conn.lock();
        upsert_download_on(&conn, d)
    }

    /// Persist several items atomically.
    pub fn upsert_downloads(&self, items: &[DownloadItem]) -> DbResult<()> {
        self.save_downloads(items, &[])
    }

    /// Persist several items and forget others, atomically (used by the periodic checkpoint).
    pub fn save_downloads(&self, items: &[DownloadItem], gone: &[String]) -> DbResult<()> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        for d in items {
            upsert_download_on(&tx, d)?;
        }
        for id in gone {
            tx.execute("DELETE FROM downloads WHERE id=?1", params![id])?;
        }
        tx.commit()
    }

    pub fn delete_download(&self, id: &str) -> DbResult<()> {
        self.conn
            .lock()
            .execute("DELETE FROM downloads WHERE id=?1", params![id])?;
        Ok(())
    }

    // ----- grabber --------------------------------------------------------------------------

    pub fn grabber_projects(&self) -> DbResult<Vec<GrabberProject>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT id, name, config, results, created_at, updated_at FROM grabber_projects ORDER BY created_at",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(GrabberProject {
                id: r.get(0)?,
                name: r.get(1)?,
                config: json_col(r, 2)?,
                results: json_col(r, 3)?,
                created_at: r.get(4)?,
                updated_at: r.get(5)?,
            })
        })?;
        readable(rows)
    }

    pub fn upsert_grabber_project(&self, p: &GrabberProject) -> DbResult<()> {
        self.conn.lock().execute(
            "INSERT INTO grabber_projects(id, name, config, results, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(id) DO UPDATE SET name=excluded.name, config=excluded.config,
               results=excluded.results, updated_at=excluded.updated_at",
            params![
                p.id,
                p.name,
                p.config.to_string(),
                p.results.to_string(),
                p.created_at,
                p.updated_at
            ],
        )?;
        Ok(())
    }

    pub fn delete_grabber_project(&self, id: &str) -> DbResult<()> {
        self.conn
            .lock()
            .execute("DELETE FROM grabber_projects WHERE id=?1", params![id])?;
        Ok(())
    }
}

fn keep_log(conn: &Connection, keep: bool) -> DbResult<()> {
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, keep)
        .map(|_| ())
}

/// The rows that make sense. One that doesn't stays in the database and hides no other.
fn readable<T>(rows: impl Iterator<Item = DbResult<T>>) -> DbResult<Vec<T>> {
    let mut found = Vec::new();
    for row in rows {
        match row {
            Ok(r) => found.push(r),
            // Not the row but the database: a part of the list must not pass for all of it.
            Err(e) if e.sqlite_error().is_some() => return Err(e),
            Err(e) => tracing::error!("a saved row can't be read: {e}"),
        }
    }
    Ok(found)
}

const DOWNLOAD_COLUMNS: &str = "id, kind, url, final_url, file_name, save_dir, size, downloaded, status, error,
    category, queue_id, description, referer, added_at, last_try_at, finished_at, resumable, connections,
    speed_limit, checksum, trashed, position, mirrors, grabber_project, request, resume, media, pinned";

fn upsert_download_on(conn: &Connection, d: &DownloadItem) -> DbResult<()> {
    conn.execute(
        "INSERT INTO downloads(id, kind, url, final_url, file_name, save_dir, size, downloaded, status, error,
            category, queue_id, description, referer, added_at, last_try_at, finished_at, resumable, connections,
            speed_limit, checksum, trashed, position, mirrors, grabber_project, request, resume, media, pinned)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25,?26,?27,?28,?29)
         ON CONFLICT(id) DO UPDATE SET kind=excluded.kind, url=excluded.url, final_url=excluded.final_url,
            file_name=excluded.file_name, save_dir=excluded.save_dir, size=excluded.size,
            downloaded=excluded.downloaded, status=excluded.status, error=excluded.error,
            category=excluded.category, queue_id=excluded.queue_id, description=excluded.description,
            referer=excluded.referer, last_try_at=excluded.last_try_at, finished_at=excluded.finished_at,
            resumable=excluded.resumable, connections=excluded.connections, speed_limit=excluded.speed_limit,
            checksum=excluded.checksum, trashed=excluded.trashed, position=excluded.position,
            mirrors=excluded.mirrors, grabber_project=excluded.grabber_project, request=excluded.request,
            resume=excluded.resume, media=excluded.media, pinned=excluded.pinned",
        params![
            d.id,
            d.kind.as_str(),
            d.url,
            d.final_url,
            d.file_name,
            d.save_dir.to_string_lossy(),
            d.size.map(|s| s as i64),
            d.downloaded as i64,
            d.status.as_str(),
            d.error,
            d.category,
            d.queue_id,
            d.description,
            d.referer,
            d.added_at,
            d.last_try_at,
            d.finished_at,
            d.resumable,
            d.connections,
            d.speed_limit as i64,
            d.checksum,
            d.trashed,
            d.position,
            to_json(&d.mirrors),
            d.grabber_project,
            d.request.as_ref().map(|v| v.to_string()),
            d.resume.as_ref().map(|v| v.to_string()),
            d.media.as_ref().map(to_json),
            d.pinned,
        ],
    )?;
    Ok(())
}

fn row_to_item(r: &Row<'_>) -> DbResult<DownloadItem> {
    Ok(DownloadItem {
        id: r.get(0)?,
        kind: ItemKind::parse(&r.get::<_, String>(1)?),
        url: r.get(2)?,
        final_url: r.get(3)?,
        file_name: r.get(4)?,
        save_dir: PathBuf::from(r.get::<_, String>(5)?),
        size: r.get::<_, Option<i64>>(6)?.map(|v| v as u64),
        downloaded: r.get::<_, i64>(7)? as u64,
        status: Status::parse(&r.get::<_, String>(8)?),
        error: r.get(9)?,
        category: r.get(10)?,
        queue_id: r.get(11)?,
        description: r.get(12)?,
        referer: r.get(13)?,
        added_at: r.get(14)?,
        last_try_at: r.get(15)?,
        finished_at: r.get(16)?,
        resumable: r.get(17)?,
        connections: r.get(18)?,
        speed_limit: r.get::<_, i64>(19)? as u64,
        checksum: r.get(20)?,
        trashed: r.get(21)?,
        position: r.get(22)?,
        mirrors: json_col(r, 23)?,
        grabber_project: r.get(24)?,
        request: opt_json_col(r, 25)?,
        resume: opt_json_col(r, 26)?,
        media: opt_json_col(r, 27)?,
        pinned: r.get(28)?,
    })
}

/// The settings saved in the database at `path`, read without opening it for writing and
/// without anything else the core does on start. Linux needs one of them before the main window
/// is created (#236). `None` when there is no database yet or it can't be read.
pub fn saved_settings(path: &Path) -> Option<crate::settings::Settings> {
    use rusqlite::OpenFlags;
    if !path.is_file() {
        return None;
    }
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .ok()?;
    conn.busy_timeout(std::time::Duration::from_millis(500))
        .ok()?;
    let json: String = conn
        .query_row("SELECT value FROM settings WHERE key='settings'", [], |r| {
            r.get(0)
        })
        .ok()?;
    serde_json::from_str::<serde_json::Value>(&json).ok()?;
    Some(crate::settings::Settings::from_saved(&json))
}

fn to_json<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_string(v).unwrap_or_else(|_| "null".into())
}

fn json_col<T: serde::de::DeserializeOwned + Default>(r: &Row<'_>, idx: usize) -> DbResult<T> {
    let s: String = r.get(idx)?;
    Ok(serde_json::from_str(&s).unwrap_or_default())
}

fn opt_json_col<T: serde::de::DeserializeOwned>(r: &Row<'_>, idx: usize) -> DbResult<Option<T>> {
    let s: Option<String> = r.get(idx)?;
    Ok(s.and_then(|s| serde_json::from_str(&s).ok()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn download_roundtrip() {
        let db = Db::open_in_memory().unwrap();
        let mut item = DownloadItem {
            id: "a".into(),
            url: "https://example.com/f.zip".into(),
            file_name: "f.zip".into(),
            save_dir: "C:/tmp".into(),
            category: "compressed".into(),
            connections: 8,
            mirrors: vec!["https://mirror/f.zip".into()],
            resume: Some(serde_json::json!({"segments": [[0, 10, 20]]})),
            ..Default::default()
        };
        db.upsert_download(&item).unwrap();
        item.status = Status::Paused;
        item.downloaded = 42;
        db.upsert_downloads(std::slice::from_ref(&item)).unwrap();
        let loaded = db.download("a").unwrap().unwrap();
        assert_eq!(loaded.status, Status::Paused);
        assert_eq!(loaded.downloaded, 42);
        assert_eq!(loaded.mirrors, item.mirrors);
        assert_eq!(loaded.resume, item.resume);
        db.delete_download("a").unwrap();
        assert!(db.downloads().unwrap().is_empty());
    }

    #[test]
    fn a_damaged_row_does_not_hide_the_others() {
        let db = Db::open_in_memory().unwrap();
        for id in ["a", "b", "c"] {
            let item = DownloadItem {
                id: id.into(),
                ..Default::default()
            };
            db.upsert_download(&item).unwrap();
        }
        let sql = "UPDATE downloads SET connections = 'many' WHERE id = 'b'";
        db.conn.lock().execute(sql, []).unwrap();
        let ids = |db: &Db| -> Vec<String> {
            let items = db.downloads().unwrap();
            items.into_iter().map(|i| i.id).collect()
        };
        assert_eq!(ids(&db), ["a", "c"]);
        // Only a deletion takes a row away.
        db.save_downloads(&[], &["c".into()]).unwrap();
        assert_eq!(ids(&db), ["a"]);
        let sql = "UPDATE downloads SET connections = 8";
        db.conn.lock().execute(sql, []).unwrap();
        assert_eq!(ids(&db), ["a", "b"]);
    }

    /// A database that is damaged itself doesn't pass for an empty or a shorter list.
    #[test]
    fn a_damaged_database_is_an_error_and_not_a_shorter_list() {
        use std::io::{Seek, SeekFrom, Write};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("prism.db");
        let items: Vec<DownloadItem> = (0..400)
            .map(|n| DownloadItem {
                id: format!("{n}"),
                description: "x".repeat(500),
                ..Default::default()
            })
            .collect();
        let db = Db::open(&path).unwrap();
        db.upsert_downloads(&items).unwrap();
        db.checkpoint();
        assert_eq!(db.downloads().unwrap().len(), 400);
        drop(db);
        let size = std::fs::metadata(&path).unwrap().len();
        let mut file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.seek(SeekFrom::Start(size / 2)).unwrap();
        file.write_all(&vec![0xFF; (size / 4) as usize]).unwrap();
        drop(file);
        assert!(Db::open(&path).unwrap().downloads().is_err());
    }

    /// The way it is opened on a full disk: without `-shm`, and the next start finds everything.
    #[test]
    fn a_database_opened_alone_works_like_any_other() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("prism.db");
        let item = DownloadItem {
            id: "a".into(),
            ..Default::default()
        };
        Db::open(&path).unwrap().upsert_download(&item).unwrap();
        let db = Db::init(Connection::open(&path).unwrap(), true).unwrap();
        assert_eq!(db.downloads().unwrap().len(), 1);
        db.delete_download("a").unwrap();
        db.checkpoint();
        assert!(!dir.path().join("prism.db-shm").exists());
        drop(db);
        assert!(Db::open(&path).unwrap().downloads().unwrap().is_empty());
    }

    #[test]
    fn a_database_from_before_keep_in_list_opens_and_keeps_it() {
        // #217 added a column. A database written by an older Prism (schema 1, no column) gets
        // it; one where an older Prism ran again in between (column there, version 1) keeps it.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("prism.db");
        {
            let db = Db::open(&path).unwrap();
            let conn = db.conn.lock();
            conn.execute_batch(
                "ALTER TABLE downloads DROP COLUMN pinned;
                 UPDATE meta SET value='1' WHERE key='schema_version';",
            )
            .unwrap();
        }
        let item = DownloadItem {
            id: "a".into(),
            url: "https://example.com/f.zip".into(),
            file_name: "f.zip".into(),
            ..Default::default()
        };
        {
            let db = Db::open(&path).unwrap();
            assert!(!db.download("a").unwrap().is_some_and(|i| i.pinned));
            db.upsert_download(&DownloadItem {
                pinned: true,
                ..item.clone()
            })
            .unwrap();
            db.conn
                .lock()
                .execute_batch("UPDATE meta SET value='1' WHERE key='schema_version';")
                .unwrap();
        }
        let db = Db::open(&path).unwrap();
        assert!(db.download("a").unwrap().unwrap().pinned);
    }

    #[test]
    fn settings_can_be_read_before_the_core_starts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("prism.db");
        // No database yet: nothing, and nothing is created.
        assert!(super::saved_settings(&path).is_none());
        assert!(!path.exists());
        let mut settings = crate::settings::Settings::default();
        settings.appearance.system_title_bar = true;
        let db = Db::open(&path).unwrap();
        db.set_setting("settings", &serde_json::to_string(&settings).unwrap())
            .unwrap();
        // While the core has it open (WAL), and after it closed it.
        let read = super::saved_settings(&path).expect("settings while open");
        assert!(read.appearance.system_title_bar);
        drop(db);
        let read = super::saved_settings(&path).expect("settings after closing");
        assert!(read.appearance.system_title_bar);
        // A value from a newer Prism takes no other with it.
        let newer = r#"{"appearance":{"systemTitleBar":true},"general":{"showCaptureDialog":"x"}}"#;
        let db = Db::open(&path).unwrap();
        db.set_setting("settings", newer).unwrap();
        drop(db);
        let read = super::saved_settings(&path).expect("what it knows");
        assert!(read.appearance.system_title_bar);
        // Settings that don't parse are no settings.
        Db::open(&path)
            .unwrap()
            .set_setting("settings", "{not json")
            .unwrap();
        assert!(super::saved_settings(&path).is_none());
    }

    #[test]
    fn statistics_count_finished_downloads_and_keep_them() {
        // A database from before the statistics starts them with the finished downloads it has.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("prism.db");
        let finished = |id: &str, url: &str, size: u64, category: &str| DownloadItem {
            id: id.into(),
            url: url.into(),
            file_name: format!("{id}.bin"),
            category: category.into(),
            size: Some(size),
            downloaded: size,
            status: Status::Completed,
            finished_at: Some(now_ms()),
            ..Default::default()
        };
        {
            let db = Db::open(&path).unwrap();
            db.upsert_download(&finished("a", "https://www.example.com/a", 100, "video"))
                .unwrap();
            db.upsert_download(&finished("b", "https://example.com/b", 50, "music"))
                .unwrap();
            db.upsert_download(&DownloadItem {
                status: Status::Paused,
                ..finished("c", "https://other.org/c", 70, "video")
            })
            .unwrap();
            db.conn
                .lock()
                .execute_batch(
                    "DROP TABLE stats; UPDATE meta SET value='2' WHERE key='schema_version';",
                )
                .unwrap();
        }
        let db = Db::open(&path).unwrap();
        let s = db.statistics().unwrap();
        assert_eq!((s.total.files, s.total.bytes), (2, 150));
        assert_eq!(s.days.len(), 1);
        assert_eq!(s.hosts[0].key, "example.com");
        assert_eq!(s.categories[0].key, "video");

        // Counted once: opening it again doesn't add them again, removing them keeps them.
        drop(db);
        let db = Db::open(&path).unwrap();
        db.delete_download("a").unwrap();
        db.add_stats(&[StatEntry::of(&finished(
            "d",
            "https://other.org/d",
            25,
            "video",
        ))])
        .unwrap();
        let s = db.statistics().unwrap();
        assert_eq!((s.total.files, s.total.bytes), (3, 175));
        assert_eq!(s.hosts.len(), 2);
        db.clear_stats().unwrap();
        assert_eq!(db.statistics().unwrap(), Statistics::default());
    }

    #[test]
    fn hidden_sites_are_filtered_before_ranking_without_erasing_history() {
        let db = Db::open_in_memory().unwrap();
        let entry = |day: &str, host: &str, category: &str, bytes| StatEntry {
            day: day.into(),
            host: host.into(),
            category: category.into(),
            bytes,
        };
        db.add_stats(&[
            entry("2026-12-01", "example.com", "video", 500),
            entry("2026-12-02", "a.cdn.EXAMPLE.com.", "music", 200),
            entry("2026-12-02", "notexample.com", "music", 20),
            entry("2026-12-02", "example.com.net", "music", 10),
        ])
        .unwrap();
        let hidden = ["example.com".into()];
        let s = db.statistics_excluding(&hidden).unwrap();
        assert_eq!((s.total.files, s.total.bytes), (2, 30));
        assert_eq!(s.days.len(), 1);
        assert_eq!(s.days[0].key, "2026-12-02");
        assert_eq!(s.categories.len(), 1);
        assert_eq!(s.categories[0].key, "music");
        assert_eq!(s.categories[0].bytes, 30);
        assert_eq!(s.hosts[0].key, "notexample.com");
        assert_eq!(s.hosts[1].key, "example.com.net");
        let all = [
            "example.com".into(),
            "notexample.com".into(),
            "example.com.net".into(),
        ];
        assert_eq!(
            db.statistics_excluding(&all).unwrap(),
            Statistics::default()
        );

        for i in 0..TOP_HOSTS {
            db.add_stats(&[entry("2026-12-03", &format!("site{i}.org"), "music", 1)])
                .unwrap();
        }
        let s = db.statistics_excluding(&hidden).unwrap();
        assert_eq!(s.hosts.len(), TOP_HOSTS);
        assert_eq!(s.hosts[0].key, "notexample.com");
        assert_eq!(db.statistics().unwrap().total.bytes, 730 + TOP_HOSTS as u64);
    }

    #[test]
    fn queues_and_settings() {
        let db = Db::open_in_memory().unwrap();
        let q = Queue {
            id: "main".into(),
            name: "Main queue".into(),
            max_concurrent: 3,
            builtin: true,
            ..Default::default()
        };
        db.upsert_queue(&q).unwrap();
        assert_eq!(db.queues().unwrap()[0].max_concurrent, 3);
        db.set_setting("k", "v1").unwrap();
        db.set_setting("k", "v2").unwrap();
        assert_eq!(db.get_setting("k").unwrap().as_deref(), Some("v2"));
    }
}
