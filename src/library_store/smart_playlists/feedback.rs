use super::StoreResult;
use rusqlite::{params, Connection, TransactionBehavior};
use std::path::PathBuf;

pub(crate) struct Vote {
    pub source: i32,
    pub source_path: PathBuf,
    pub target: i32,
    pub target_path: PathBuf,
    pub accepted: bool,
}

pub(super) fn schema(db: &Connection) -> Result<(), String> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS smart_playlist_feedback(
        source_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
        target_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
        accepted INTEGER NOT NULL CHECK(accepted IN (0,1)),
        PRIMARY KEY(source_id,target_id),CHECK(source_id<>target_id)
    ) STRICT;",
    )
    .map_err(|e| e.to_string())
}

pub(super) fn mix_votes(db: &Connection, ids: &[i32]) -> Result<super::MixVotes, String> {
    if !(2..=200).contains(&ids.len()) {
        return Err("Invalid playlist criteria or selection length.".into());
    }
    let slots = (1..=ids.len())
        .map(|i| format!("?{i}"))
        .collect::<Vec<_>>()
        .join(",");
    let mut statement = db
        .prepare(&format!(
            "SELECT source_id,target_id,accepted FROM smart_playlist_feedback
         WHERE source_id IN ({slots}) AND target_id IN ({slots})"
        ))
        .map_err(|e| e.to_string())?;
    let votes = statement
        .query_map(rusqlite::params_from_iter(ids), |row| {
            Ok(((row.get(0)?, row.get(1)?), row.get(2)?))
        })
        .map_err(|e| e.to_string())?;
    votes
        .collect::<rusqlite::Result<super::MixVotes>>()
        .map_err(|e| e.to_string())
}

pub(super) fn totals(db: &Connection) -> StoreResult<(u64, u64)> {
    Ok(db.query_row(
        "SELECT COALESCE(SUM(accepted),0),COUNT(*) FROM smart_playlist_feedback",
        [],
        |row| {
            let accepted = row.get::<_, i64>(0)?;
            let total = row.get::<_, i64>(1)?;
            Ok((
                u64::try_from(accepted).unwrap_or_default(),
                u64::try_from(total).unwrap_or_default(),
            ))
        },
    )?)
}

pub(super) fn save(db: &mut Connection, v: Vote) -> StoreResult<(u64, u64)> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let count = tx.execute(
        "INSERT INTO smart_playlist_feedback(source_id,target_id,accepted)
        SELECT s.id,t.id,?5 FROM tracks s,tracks t WHERE
        s.id=?1 AND s.path=?2 AND t.id=?3 AND t.path=?4 AND s.id<>t.id
        ON CONFLICT(source_id,target_id) DO UPDATE SET accepted=excluded.accepted",
        params![
            v.source,
            v.source_path
                .to_str()
                .ok_or("Library path is not valid UTF-8")?,
            v.target,
            v.target_path
                .to_str()
                .ok_or("Library path is not valid UTF-8")?,
            v.accepted
        ],
    )?;
    if count != 1 {
        return Err("This match changed. Choose a current result.".into());
    }
    let counts = totals(&tx)?;
    tx.commit()?;
    Ok(counts)
}
