use super::{RateSnapshot, UsageEvent};
use rusqlite::{Connection, OptionalExtension, params};

pub fn db_err(e: rusqlite::Error) -> String {
    format!("Base de données : {e}")
}

pub fn init(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS usage_events (
            id INTEGER PRIMARY KEY,
            cli_id TEXT NOT NULL,
            cli_session_id TEXT NOT NULL,
            cwd TEXT NOT NULL,
            model TEXT NOT NULL,
            ts INTEGER NOT NULL,
            input INTEGER NOT NULL,
            output INTEGER NOT NULL,
            cache_read INTEGER NOT NULL,
            cache_write INTEGER NOT NULL,
            dedup_key TEXT NOT NULL UNIQUE
        );
        CREATE INDEX IF NOT EXISTS idx_usage_events_ts ON usage_events(ts);
        CREATE TABLE IF NOT EXISTS usage_files (
            path TEXT PRIMARY KEY,
            cli_id TEXT NOT NULL,
            read_offset INTEGER NOT NULL,
            size INTEGER NOT NULL,
            mtime INTEGER NOT NULL,
            ctx TEXT
        );
        CREATE TABLE IF NOT EXISTS usage_quota (
            cli_id TEXT PRIMARY KEY,
            ts INTEGER NOT NULL,
            data TEXT NOT NULL
        );",
    )
    .map_err(db_err)
}

/// Insère un événement ; si la clé existe déjà (réponse répétée sur plusieurs
/// lignes), garde le maximum de chaque compteur. Renvoie le nombre de lignes modifiées.
pub fn upsert_event(conn: &Connection, e: &UsageEvent) -> Result<usize, String> {
    conn.execute(
        "INSERT INTO usage_events
            (cli_id, cli_session_id, cwd, model, ts, input, output, cache_read, cache_write, dedup_key)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
         ON CONFLICT(dedup_key) DO UPDATE SET
            input = MAX(input, excluded.input),
            output = MAX(output, excluded.output),
            cache_read = MAX(cache_read, excluded.cache_read),
            cache_write = MAX(cache_write, excluded.cache_write)
         WHERE excluded.input > input OR excluded.output > output
            OR excluded.cache_read > cache_read OR excluded.cache_write > cache_write",
        params![
            e.cli_id,
            e.session_id,
            e.cwd,
            e.model,
            e.ts,
            e.input,
            e.output,
            e.cache_read,
            e.cache_write,
            e.dedup_key
        ],
    )
    .map_err(db_err)
}

#[derive(Debug, Clone, PartialEq)]
pub struct FileState {
    pub read_offset: i64,
    pub size: i64,
    pub mtime: i64,
    pub ctx: Option<String>,
}

pub fn file_state(conn: &Connection, path: &str) -> Result<Option<FileState>, String> {
    conn.query_row(
        "SELECT read_offset, size, mtime, ctx FROM usage_files WHERE path = ?1",
        [path],
        |r| {
            Ok(FileState {
                read_offset: r.get(0)?,
                size: r.get(1)?,
                mtime: r.get(2)?,
                ctx: r.get(3)?,
            })
        },
    )
    .optional()
    .map_err(db_err)
}

pub fn save_file_state(
    conn: &Connection,
    path: &str,
    cli_id: &str,
    s: &FileState,
) -> Result<(), String> {
    conn.execute(
        "INSERT INTO usage_files (path, cli_id, read_offset, size, mtime, ctx)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(path) DO UPDATE SET read_offset = excluded.read_offset,
            size = excluded.size, mtime = excluded.mtime, ctx = excluded.ctx",
        params![path, cli_id, s.read_offset, s.size, s.mtime, s.ctx],
    )
    .map(|_| ())
    .map_err(db_err)
}

/// Garde le dernier instantané connu (le plus récent par date de ligne).
pub fn save_rate(conn: &Connection, cli_id: &str, snap: &RateSnapshot) -> Result<(), String> {
    let data = serde_json::to_string(snap).map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO usage_quota (cli_id, ts, data) VALUES (?1, ?2, ?3)
         ON CONFLICT(cli_id) DO UPDATE SET ts = excluded.ts, data = excluded.data
         WHERE excluded.ts >= usage_quota.ts",
        params![cli_id, snap.ts, data],
    )
    .map(|_| ())
    .map_err(db_err)
}

pub fn load_rate(conn: &Connection, cli_id: &str) -> Result<Option<RateSnapshot>, String> {
    let data: Option<String> = conn
        .query_row(
            "SELECT data FROM usage_quota WHERE cli_id = ?1",
            [cli_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(db_err)?;
    Ok(data.and_then(|d| serde_json::from_str(&d).ok()))
}
