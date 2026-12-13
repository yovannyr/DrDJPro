use super::*;
use crate::playback::mixer_routing::Session;

const QUERY: &str = "SELECT CASE WHEN length(CAST(value AS BLOB)) <= 16384 THEN value ELSE '' END FROM library_meta WHERE key='mixer_v1'";

pub(super) fn read(db: &Connection) -> Result<Option<Session>, String> {
    let raw: Option<String> = db
        .query_row(QUERY, [], |row| row.get(0))
        .optional()
        .map_err(|e| e.to_string())?;
    raw.map(|raw| {
        let session: Session = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        session.validate()?;
        Ok(session)
    })
    .transpose()
}

pub(super) fn write(
    store: &mut Store,
    expected: Option<Session>,
    session: Session,
) -> Result<(), String> {
    session.validate()?;
    let raw = serde_json::to_string(&session).map_err(|e| e.to_string())?;
    if raw.len() > 16384 {
        return Err("Mixer settings exceed the session size limit".into());
    }
    let tx = store
        .connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    let app: i32 = tx
        .pragma_query_value(None, "application_id", |r| r.get(0))
        .map_err(|e| e.to_string())?;
    let version: i32 = tx
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .map_err(|e| e.to_string())?;
    if app != APPLICATION_ID || version != SCHEMA_VERSION || read(&tx)? != expected {
        return Err("Saved mixer or library schema changed".into());
    }
    tx.execute("INSERT INTO library_meta(key,value) VALUES('mixer_v1',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",[raw]).map_err(|e|e.to_string())?;
    tx.execute("INSERT INTO library_meta(key,value) VALUES('mixer_edit_ms',?1)
        ON CONFLICT(key) DO UPDATE SET value=CAST(max(CAST(library_meta.value AS INTEGER)+1,CAST(excluded.value AS INTEGER)) AS TEXT)",
        [chrono::Utc::now().timestamp_millis().to_string()]).map_err(|e|e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    store.backup_pending = true;
    Ok(())
}

pub(super) fn track_gain(
    store: &mut Store,
    path: &Path,
    update: Option<f64>,
) -> Result<Option<f64>, String> {
    use sha2::{Digest, Sha256};
    let key = format!(
        "mixer_track_trim_v1_{:x}",
        Sha256::digest(path.as_os_str().as_encoded_bytes())
    );
    let read = |db: &Connection| -> Result<Option<f64>, String> {
        let raw:Option<String>=db.query_row("SELECT CASE WHEN length(CAST(value AS BLOB))<=32 THEN value ELSE '' END FROM library_meta WHERE key=?1",[&key],|r|r.get(0)).optional().map_err(|e|e.to_string())?;
        raw.map(|s| {
            s.parse::<f64>()
                .ok()
                .filter(|v| (-12.0..=12.0).contains(v))
                .ok_or_else(|| "Invalid saved track trim".to_string())
        })
        .transpose()
    };
    let Some(value) = update else {
        return read(&store.connection);
    };
    if !(-12.0..=12.0).contains(&value) {
        return Err("Invalid track trim".into());
    }
    let tx = store
        .connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    let app: i32 = tx
        .pragma_query_value(None, "application_id", |r| r.get(0))
        .map_err(|e| e.to_string())?;
    let version: i32 = tx
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .map_err(|e| e.to_string())?;
    if app != APPLICATION_ID || version != SCHEMA_VERSION {
        return Err("Library schema changed".into());
    }
    read(&tx)?;
    tx.execute("INSERT INTO library_meta(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value", rusqlite::params![key,value.to_string()]).map_err(|e|e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    store.backup_pending = true;
    Ok(Some(value))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn track_trim_roundtrips_and_malformed_settings_are_preserved() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let (mut store, _, _) = Store::open(db.clone()).unwrap();
        let a = dir.path().join("A.wav");
        let b = dir.path().join("B.wav");
        assert_eq!(track_gain(&mut store, &a, Some(-5.)).unwrap(), Some(-5.));
        drop(store);
        let (mut store, _, _) = Store::open(db).unwrap();
        assert_eq!(track_gain(&mut store, &a, None).unwrap(), Some(-5.));
        assert_eq!(track_gain(&mut store, &b, None).unwrap(), None);
        store
            .connection
            .execute(
                "INSERT INTO library_meta(key,value) VALUES('mixer_v1','broken')",
                [],
            )
            .unwrap();
        assert!(read(&store.connection).is_err());
    }
}
