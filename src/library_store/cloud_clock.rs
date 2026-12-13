//! Durable, device-local edit times. Callers write on the storage worker inside
//! the transaction that changes the document. Scanning never advances a clock.
use crate::library::cloud_tracks::Document;
use rusqlite::{params, Connection, OptionalExtension};

#[cfg(test)]
#[test]
fn p1_04_offline_edit_keeps_original_time_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("clock.sqlite3");
    let doc = Document::Library(1);
    {
        let db = Connection::open(&path).unwrap();
        db.execute_batch("CREATE TABLE library_meta(key TEXT PRIMARY KEY, value TEXT)")
            .unwrap();
        write(&db, &[(doc, 100)]).unwrap();
    }
    let db = Connection::open(&path).unwrap();
    assert_eq!(read(&db, doc).unwrap(), Some(100));
    write(&db, &[(doc, 50)]).unwrap();
    assert_eq!(read(&db, doc).unwrap(), Some(100));
    write(&db, &[(doc, 200)]).unwrap();
    assert_eq!(read(&db, doc).unwrap(), Some(200));
}

pub(crate) fn read(db: &Connection, doc: Document) -> Result<Option<i64>, String> {
    db.prepare("SELECT value FROM library_meta WHERE key=?1")
        .map_err(|e| e.to_string())?
        .query_row([doc.clock_key()], |row| row.get::<_, String>(0))
        .optional()
        .map_err(|e| e.to_string())?
        .map(|s| {
            s.parse::<i64>()
                .ok()
                .filter(|ms| *ms > 0)
                .ok_or_else(|| "Invalid catalog edit time".to_string())
        })
        .transpose()
}

pub(super) fn write(db: &Connection, edits: &[(Document, i64)]) -> Result<(), String> {
    if edits.is_empty() {
        return Ok(());
    }
    let mut statement = db
        .prepare(
            "INSERT INTO library_meta(key,value) VALUES(?1,?2)
         ON CONFLICT(key) DO UPDATE SET value=excluded.value
         WHERE CAST(library_meta.value AS INTEGER)<CAST(excluded.value AS INTEGER)",
        )
        .map_err(|e| e.to_string())?;
    for &(doc, ms) in edits {
        statement
            .execute(params![doc.clock_key(), ms.to_string()])
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Direct SQLite edits bypass the deferred library delta.
pub(super) fn record(db: &Connection, doc: Document) -> Result<(), String> {
    write(db, &[(doc, chrono::Utc::now().timestamp_millis())])
}

/// Avoid giving an old preference a new edit time on an unchanged shutdown save.
pub(super) fn preference(db: &Connection, key: &'static str, json: &str) -> Result<(), String> {
    // Sample file paths and expanded folders are local. Only a change to the
    // same projection used for upload may advance the shared document clock.
    let shared = || match key {
        "sampler_v1" => super::cloud_settings::Setting::Sampler.read(db).map(Some),
        "track_columns_v1" => super::cloud_settings::layout(db).map(Some),
        _ => Ok(None),
    };
    let before = shared().ok().flatten();
    let changed = db
        .execute(
            "INSERT INTO library_meta(key,value) VALUES(?1,?2)
         ON CONFLICT(key) DO UPDATE SET value=excluded.value WHERE value IS NOT excluded.value",
            params![key, json],
        )
        .map_err(|e| e.to_string())?;
    if changed != 0 && (before.is_none() || before != shared()?) {
        record(db, Document::Preference(key))?;
    }
    Ok(())
}
