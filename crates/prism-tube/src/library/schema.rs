//! The tables and how older files get to the current version.

use rusqlite::Connection;

/// One step per version. Released steps never change, a new version adds one at the end.
const STEPS: &[&str] = &[
    // 1
    "CREATE TABLE subscriptions (
        channel_id TEXT PRIMARY KEY, name TEXT NOT NULL, avatar TEXT, added_at INTEGER NOT NULL);
    CREATE TABLE groups (
        id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, position INTEGER NOT NULL);
    CREATE TABLE group_channels (
        group_id INTEGER NOT NULL REFERENCES groups(id) ON DELETE CASCADE,
        channel_id TEXT NOT NULL REFERENCES subscriptions(channel_id) ON DELETE CASCADE,
        PRIMARY KEY (group_id, channel_id));
    CREATE TABLE videos (
        id TEXT PRIMARY KEY, title TEXT NOT NULL, channel_id TEXT, channel_name TEXT,
        duration INTEGER, thumbnail TEXT, music INTEGER NOT NULL DEFAULT 0);
    CREATE TABLE history (
        video_id TEXT PRIMARY KEY REFERENCES videos(id), position INTEGER NOT NULL,
        watched INTEGER NOT NULL, watched_at INTEGER NOT NULL);
    CREATE INDEX history_time ON history(watched_at);
    CREATE TABLE searches (query TEXT PRIMARY KEY, used_at INTEGER NOT NULL);
    CREATE TABLE playlists (
        number INTEGER PRIMARY KEY AUTOINCREMENT, id TEXT NOT NULL UNIQUE, name TEXT NOT NULL,
        created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER);
    CREATE TABLE playlist_videos (
        playlist_id TEXT NOT NULL REFERENCES playlists(id) ON DELETE CASCADE ON UPDATE CASCADE,
        video_id TEXT NOT NULL REFERENCES videos(id), position INTEGER NOT NULL,
        added_at INTEGER NOT NULL, PRIMARY KEY (playlist_id, video_id));
    CREATE INDEX playlist_order ON playlist_videos(playlist_id, position);
    CREATE INDEX playlist_video ON playlist_videos(video_id);
    CREATE TABLE kept (name TEXT PRIMARY KEY, value TEXT NOT NULL, saved_at INTEGER NOT NULL);
    INSERT INTO playlists(id, name, created_at, updated_at) VALUES
        ('watch-later', '', 0, 0), ('liked', '', 0, 0);",
    // 2: what an import couldn't know, and when YouTube was asked for it without a result.
    "CREATE TABLE lookups (url TEXT PRIMARY KEY, name TEXT NOT NULL, asked_at INTEGER);
    ALTER TABLE videos ADD COLUMN asked_at INTEGER;
    ALTER TABLE subscriptions ADD COLUMN asked_at INTEGER;",
];

/// Brings the file to this version. A file from a newer Prism is used as it is: its new columns
/// and tables don't get in the way.
pub(super) fn migrate(conn: &mut Connection) -> rusqlite::Result<()> {
    let version: u32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    for (at, step) in STEPS.iter().enumerate().skip(version as usize) {
        let tx = conn.transaction()?;
        tx.execute_batch(step)?;
        tx.execute_batch(&format!("PRAGMA user_version = {}", at + 1))?;
        tx.commit()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_library_of_the_first_version_keeps_everything() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(STEPS[0]).unwrap();
        conn.execute_batch(
            "PRAGMA user_version = 1;
             INSERT INTO videos(id, title) VALUES ('video000001', '');
             INSERT INTO subscriptions(channel_id, name, added_at) VALUES ('UC', 'One', 5);",
        )
        .unwrap();
        migrate(&mut conn).unwrap();
        migrate(&mut conn).unwrap();
        let count = |sql: &str| conn.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!(
            count("SELECT COUNT(*) FROM videos WHERE asked_at IS NULL"),
            1
        );
        assert_eq!(
            count("SELECT COUNT(*) FROM subscriptions WHERE name = 'One'"),
            1
        );
        assert_eq!(count("SELECT COUNT(*) FROM lookups"), 0);
        assert_eq!(count("PRAGMA user_version"), STEPS.len() as i64);
    }
}
