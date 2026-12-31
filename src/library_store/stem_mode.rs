//! A local safety preference. Never include a device grant in a portable set or sync.
use super::*;

pub(super) fn read(db: &Connection) -> Result<StemMode, String> {
    let value: Option<String> = db.query_row(
        "SELECT CASE WHEN length(CAST(value AS BLOB)) <= 32 THEN value ELSE '' END FROM library_meta WHERE key='stem_mode_v1'",
        [], |r| r.get(0),
    ).optional().map_err(|e| e.to_string())?;
    value.map_or(Ok(StemMode::default()), |s| {
        serde_json::from_str(&s).map_err(|e| e.to_string())
    })
}

pub(super) fn write(db: &mut Connection, mode: StemMode) -> Result<(), String> {
    let tx = db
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
    let raw = serde_json::to_string(&mode).map_err(|e| e.to_string())?;
    tx.execute("INSERT INTO library_meta(key,value) VALUES ('stem_mode_v1',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value", [raw]).map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())
}

impl Worker {
    pub(crate) fn save_stem_mode(&self, mode: StemMode) -> Option<Receiver<Result<(), String>>> {
        let (tx, rx) = mpsc::channel();
        self.tx.try_send(Command::SaveStemMode(mode, tx)).ok()?;
        Some(rx)
    }
}
