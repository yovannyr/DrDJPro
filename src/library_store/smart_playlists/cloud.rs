//! Account-bound provenance and atomic writes for imported playlist snapshots.
use super::*;
use crate::library_store::portable::Sets;

fn ensure_schema(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS smart_playlist_sync(
            playlist_id INTEGER PRIMARY KEY REFERENCES smart_playlists(id) ON DELETE CASCADE,
            owner TEXT, seed TEXT, changed_ms INTEGER NOT NULL,
            UNIQUE(owner,seed)
        ) STRICT;",
    )
}

// A legacy list keeps its deterministic identity even after its first edit.
pub(super) fn touch(db: &Connection, id: i64, created: bool) -> rusqlite::Result<()> {
    ensure_schema(db)?;
    db.execute(
        "INSERT INTO smart_playlist_sync(playlist_id,seed,changed_ms)
         VALUES(?1,CASE WHEN ?2 THEN lower(hex(randomblob(32))) END,?3)
         ON CONFLICT(playlist_id) DO UPDATE SET changed_ms=max(changed_ms+1,excluded.changed_ms)",
        params![id, created, chrono::Utc::now().timestamp_millis()],
    )?;
    Ok(())
}

pub(crate) struct Identity {
    pub id: i64,
    pub revision: i64,
    pub name: String,
    pub seed: Option<String>,
    pub imported: bool,
    pub changed_ms: i64,
    source: i32,
}

pub(crate) const NEWER_LOCAL: &str =
    "The smart playlist or its source name has newer local edits. Restore missing recordings or the source playlist and synchronize again.";

// Only the normalized source name appears in the smart playlist document.
// Membership, ordering and other edits to the source do not date this snapshot.
fn edited(db: &Connection, source: i32, stamp: i64) -> Result<i64, String> {
    if source == 0 {
        return Ok(stamp);
    }
    let doc = crate::library::cloud_tracks::Document::PlaylistName(source);
    Ok(stamp.max(crate::library_store::cloud_clock::read(db, doc)?.unwrap_or(1)))
}

/// A read-only catalog may predate smart sync. Never expose another account's imports.
pub(crate) fn identities(db: &Connection, owner: &str) -> StoreResult<Vec<Identity>> {
    let tables: i32 = db.query_row(
        "SELECT count(*) FROM sqlite_schema WHERE type='table'
         AND name IN ('smart_playlists','smart_playlist_sync')",
        [],
        |r| r.get(0),
    )?;
    if tables == 0 {
        return Ok(Vec::new());
    }
    let mut statement = db.prepare(if tables == 2 {
        "SELECT p.id,p.name,s.seed,s.owner IS NOT NULL,coalesce(s.changed_ms,p.updated_at*1000),
                p.revision,p.source_crate_id
         FROM smart_playlists p LEFT JOIN smart_playlist_sync s ON s.playlist_id=p.id
         WHERE s.owner IS NULL OR s.owner=?1 ORDER BY p.id"
    } else {
        "SELECT id,name,NULL,0,updated_at*1000,revision,source_crate_id
         FROM smart_playlists WHERE ?1 IS NOT NULL ORDER BY id"
    })?;
    let rows = statement.query_map([owner], |r| {
        Ok(Identity {
            id: r.get(0)?,
            revision: r.get(5)?,
            source: r.get(6)?,
            name: r.get(1)?,
            seed: r.get(2)?,
            imported: r.get(3)?,
            changed_ms: r.get::<_, i64>(4)?.max(1),
        })
    })?;
    let mut identities = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    for row in &mut identities {
        row.changed_ms = edited(db, row.source, row.changed_ms)?;
    }
    Ok(identities)
}

/// The local version compared with the pending download before resolving its files.
#[derive(Clone, Copy)]
pub(crate) struct Expected {
    pub id: i64,
    pub revision: i64,
    pub changed_ms: i64,
}

pub(crate) struct Write {
    pub owner: String,
    pub seed: String,
    pub changed_ms: i64,
    pub expected: Option<Expected>,
    pub source_key: Option<String>,
    pub draft: Option<Draft>,
}

impl Write {
    pub(super) fn commit(self, db: &mut Connection) -> StoreResult<()> {
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        ensure_schema(&tx)?;
        if let Some(expected) = self.expected {
            let id = expected.id;
            let mismatch: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM smart_playlist_sync WHERE playlist_id=?1
                 AND owner IS NOT NULL AND (owner<>?2 OR seed<>?3))",
                params![id, self.owner, self.seed],
                |r| r.get(0),
            )?;
            if mismatch {
                return Err("Playlist owner changed. Synchronize again.".into());
            }
            // Both the revision and the effective local edit time must still
            // match the snapshot approved by the sync worker.
            let (source, stamp, revision): (i32, i64, i64) = tx.query_row(
                "SELECT p.source_crate_id,coalesce(s.changed_ms,p.updated_at*1000),p.revision
                 FROM smart_playlists p LEFT JOIN smart_playlist_sync s ON s.playlist_id=p.id
                 WHERE p.id=?",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            if revision != expected.revision || edited(&tx, source, stamp)? != expected.changed_ms {
                return Err("The local smart playlist changed. Synchronize again.".into());
            }
        }
        if let Some(draft) = self.draft {
            if let Some(key) = self.source_key {
                let matches: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM crates WHERE id=? AND name_key=?)",
                    params![draft.source_crate_id, key],
                    |r| r.get(0),
                )?;
                if !matches {
                    return Err("Playlist source changed. Synchronize again.".into());
                }
            }
            let replace = self.expected.map(|v| (v.id, v.revision));
            let saved = save_snapshot(&tx, draft, replace, true)?;
            // Keep a native list native when receiving an edit from another device.
            tx.execute(
                "INSERT INTO smart_playlist_sync(playlist_id,owner,seed,changed_ms)
                 VALUES(?1,?2,?3,?4)
                 ON CONFLICT(playlist_id) DO UPDATE SET changed_ms=excluded.changed_ms",
                params![
                    saved.id,
                    self.expected.is_none().then_some(self.owner),
                    self.expected.is_none().then_some(self.seed),
                    self.changed_ms
                ],
            )?;
        } else {
            let expected = self.expected.ok_or("Playlist already removed.")?;
            delete(&tx, expected.id, expected.revision)?;
        }
        tx.commit()?;
        Ok(())
    }
}

impl Sets {
    /// Called by the cloud worker. The catalog writer owns all playlist changes.
    pub(crate) fn install_smart_playlist(&self, write: Write) -> Result<(), String> {
        let (reply, result) = mpsc::channel();
        self.0
            .try_send(Command::SmartPlaylist(Request::Cloud(
                Box::new(write),
                reply,
            )))
            .map_err(|_| "Library busy. Apply the playlist again.".to_string())?;
        result
            .recv()
            .map_err(|_| "Library storage stopped".to_string())?
    }
}
