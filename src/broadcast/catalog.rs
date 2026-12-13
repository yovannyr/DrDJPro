use super::*;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use std::path::Path;

const PAGE_SIZE: usize = 7;

#[derive(Clone, Default)]
pub(crate) struct Summary {
    pub start: i64,
    pub elapsed: u64,
    pub bytes: u64,
    pub drops: u64,
    pub peak: Option<u64>,
    pub average: Option<f64>,
    pub chat: u64,
    pub sent_secs: u64,
    pub reconnect: u64,
    pub rehearsal: bool,
}

/// One page, including local rehearsals. Unknown viewer counts remain absent.
#[derive(Default)]
pub(crate) struct History {
    pub rows: Vec<Session>,
    pub total: usize,
    pub offset: usize,
}

pub(crate) struct Session {
    pub started: String,
    pub ended: String,
    pub platform: String,
    pub title: String,
    pub description: String,
    pub elapsed: u64,
    pub bytes: u64,
    pub drops: u64,
    pub peak: Option<u64>,
    pub average: Option<f64>,
    pub chat: u64,
    pub bitrate: u64,
    pub reconnect: u64,
    pub rehearsal: bool,
}

fn db(path: &Path) -> Result<Connection, String> {
    let mut db = Connection::open(path).map_err(|e| e.to_string())?;
    db.busy_timeout(Duration::from_secs(3))
        .map_err(|e| e.to_string())?;
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS broadcast_settings(
            slot INTEGER PRIMARY KEY, config TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS broadcast_sessions(
            id INTEGER PRIMARY KEY, started INTEGER NOT NULL, ended INTEGER NOT NULL,
            platform TEXT NOT NULL, title TEXT NOT NULL, description TEXT NOT NULL,
            elapsed INTEGER NOT NULL, sent INTEGER NOT NULL, dropped INTEGER NOT NULL,
            peak INTEGER, chats INTEGER NOT NULL, bitrate INTEGER NOT NULL,
            reconnect INTEGER NOT NULL, rehearsal INTEGER NOT NULL, average REAL
         );
         CREATE INDEX IF NOT EXISTS broadcast_sessions_by_time
            ON broadcast_sessions(started DESC, id DESC);",
    )
    .map_err(|e| e.to_string())?;
    if !has_average(&db)? {
        // The stream worker may open this database while the user is paging.
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| e.to_string())?;
        if !has_average(&tx)? {
            tx.execute("ALTER TABLE broadcast_sessions ADD COLUMN average REAL", [])
                .map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())?;
    }
    Ok(db)
}

fn has_average(db: &Connection) -> Result<bool, String> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('broadcast_sessions')
                       WHERE name = 'average')",
        [],
        |r| r.get(0),
    )
    .map_err(|e| e.to_string())
}

pub(crate) fn load(path: &Path) -> Result<(Config, History), String> {
    let mut db = db(path)?;
    Ok((settings(&db)?, page(&mut db, 0).map_err(|e| e.to_string())?))
}

fn settings(db: &Connection) -> Result<Config, String> {
    let json: Option<String> = db
        .query_row(
            "SELECT config FROM broadcast_settings WHERE slot=1 AND length(config)<100000",
            [],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    let config = match json {
        Some(json) => {
            serde_json::from_str::<Config>(&json).map_err(|_| "Invalid broadcast profile.")?
        }
        None => Config::default(),
    };
    config.validate()?;
    Ok(config)
}

/// Return bounded, newest-first results from a single SQLite snapshot.
pub(crate) fn history(path: &Path, offset: usize) -> Result<History, String> {
    page(&mut db(path)?, offset).map_err(|e| e.to_string())
}

fn page(db: &mut Connection, offset: usize) -> rusqlite::Result<History> {
    let tx = db.transaction()?;
    let total: usize = tx.query_row("SELECT COUNT(*) FROM broadcast_sessions", [], |r| r.get(0))?;
    let offset = offset.min(total.saturating_sub(1)) / PAGE_SIZE * PAGE_SIZE;
    let mut stmt = tx.prepare(
        "SELECT datetime(started,'unixepoch','localtime'),
                datetime(ended,'unixepoch','localtime'), platform, title, description,
                elapsed, sent, dropped, peak, average, chats, bitrate, reconnect, rehearsal
         FROM broadcast_sessions ORDER BY started DESC, id DESC LIMIT ?1 OFFSET ?2",
    )?;
    let rows = stmt
        .query_map(params![PAGE_SIZE, offset], |r| {
            Ok(Session {
                started: r.get(0)?,
                ended: r.get(1)?,
                platform: r.get(2)?,
                title: r.get(3)?,
                description: r.get(4)?,
                elapsed: r.get(5)?,
                bytes: r.get(6)?,
                drops: r.get(7)?,
                peak: r.get(8)?,
                average: r.get(9)?,
                chat: r.get(10)?,
                bitrate: r.get(11)?,
                reconnect: r.get(12)?,
                rehearsal: r.get(13)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    drop(stmt);
    tx.commit()?;
    Ok(History {
        rows,
        total,
        offset,
    })
}

pub(crate) fn save(path: &Path, c: &Config) -> Result<(), String> {
    let mut clean = c.clone();
    if c.platform != 3 {
        clean.server.clear();
    }
    write_settings(&db(path)?, &clean)
}

/// Persist layout changes without publishing unrelated pending editor fields.
pub(crate) fn save_layers(path: &Path, layers: [Placement; 5]) -> Result<(), String> {
    let mut db = db(path)?;
    let tx = db
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    let mut profile = settings(&tx)?;
    profile.layers = Some(layers);
    write_settings(&tx, &profile)?;
    tx.commit().map_err(|e| e.to_string())
}

fn write_settings(db: &Connection, config: &Config) -> Result<(), String> {
    config.validate()?;
    db.execute(
        "INSERT OR REPLACE INTO broadcast_settings(slot,config) VALUES(1,?1)",
        [serde_json::to_string(config).map_err(|e| e.to_string())?],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}
pub(crate) fn finish(path: &Path, c: &Config, s: &Summary) -> Result<(), String> {
    let kbps = s.bytes.saturating_mul(8) / s.sent_secs.max(1) / 1000;
    db(path)?
        .execute(
            "INSERT INTO broadcast_sessions(
                started, ended, platform, title, description, elapsed, sent, dropped, peak,
                chats, bitrate, reconnect, rehearsal, average
             ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",
            params![
                s.start,
                chrono::Utc::now().timestamp(),
                NAMES[c.platform as usize],
                c.title,
                c.description,
                s.elapsed,
                s.bytes,
                s.drops,
                s.peak,
                s.chat,
                kbps,
                s.reconnect,
                s.rehearsal,
                s.average,
            ],
        )
        .map_err(|e| e.to_string())?;
    Ok(())
}
