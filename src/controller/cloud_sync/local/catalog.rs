use super::super::provider::{Change, Document};
use super::{err, params, Backend, Connection, Digest, OptionalExtension, Path, Sha256};
use crate::cancellation::Cancellation;
use crate::library::cloud_tracks::Document as LocalDocument;
use crate::library::import_review::Stamp;
use crate::library_store::cloud_clock;
use std::path::PathBuf;
mod projection;
pub(crate) use projection::{Preview, Update};

pub(crate) const MIXER: i32 = 1;
pub(crate) const LIBRARY: i32 = 2;
const CUES: i32 = 4;
pub(crate) const GRIDS: i32 = 8;
const PLAYLISTS: i32 = 16;
const PREFERENCES: i32 = 32;
pub(crate) const LAYOUT: i32 = 64;
pub(crate) const APP_SETTINGS: i32 = 128;
pub(crate) const SETTINGS: i32 = PREFERENCES | LAYOUT | APP_SETTINGS;
const KINDS: [(i32, &str); 7] = [
    (LIBRARY, "library"),
    (CUES, "cues"),
    (GRIDS, "grids"),
    (PLAYLISTS, "playlists"),
    (PREFERENCES, "preferences"),
    (LAYOUT, "layout"),
    (APP_SETTINGS, "settings"),
];

pub(super) fn schema(db: &Connection) -> Result<(), String> {
    db.execute_batch("
    PRAGMA temp_store=MEMORY;
    PRAGMA max_page_count=65536;
    CREATE TABLE IF NOT EXISTS sync_options(scope TEXT, account TEXT, mask INTEGER NOT NULL,
        PRIMARY KEY(scope,account)) WITHOUT ROWID;
    CREATE TABLE IF NOT EXISTS sync_after_edit(scope TEXT, account TEXT,
        PRIMARY KEY(scope,account)) WITHOUT ROWID;
    CREATE TABLE IF NOT EXISTS sync_cursor(scope TEXT, account TEXT, kind TEXT, revision INTEGER NOT NULL,
        PRIMARY KEY(scope,account,kind)) WITHOUT ROWID;
    CREATE TABLE IF NOT EXISTS sync_queue(scope TEXT, account TEXT, kind TEXT, item TEXT,
        fingerprint TEXT, pending TEXT, seed INTEGER NOT NULL DEFAULT 0, changed_ms INTEGER NOT NULL,
        incoming TEXT, revision INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY(scope,account,kind,item)) WITHOUT ROWID;
    CREATE INDEX IF NOT EXISTS outbox ON sync_queue(scope,account,kind,item) WHERE pending IS NOT NULL;
    CREATE INDEX IF NOT EXISTS inbox ON sync_queue(scope,account,kind,item) WHERE incoming IS NOT NULL;
    CREATE TABLE IF NOT EXISTS sync_files(scope TEXT, id INTEGER, stamp TEXT, item TEXT NOT NULL,
        PRIMARY KEY(scope,id)) WITHOUT ROWID;
    CREATE INDEX IF NOT EXISTS sync_digest ON sync_files(scope,item);
    CREATE TABLE IF NOT EXISTS playlist_names(scope TEXT,account TEXT,item TEXT,
        PRIMARY KEY(scope,account,item)) WITHOUT ROWID;
    CREATE TABLE IF NOT EXISTS playlist_parts(scope TEXT,account TEXT,item TEXT,payload TEXT NOT NULL,
        PRIMARY KEY(scope,account,item)) WITHOUT ROWID;
    CREATE TABLE IF NOT EXISTS sync_removals(scope TEXT,account TEXT,item TEXT,stamp TEXT NOT NULL,
        PRIMARY KEY(scope,account,item)) WITHOUT ROWID;
    CREATE TABLE IF NOT EXISTS deletion_conflicts(scope TEXT,account TEXT,kind TEXT,item TEXT,
        revision INTEGER NOT NULL, PRIMARY KEY(scope,account,kind,item)) WITHOUT ROWID;
    CREATE TRIGGER IF NOT EXISTS clear_deletion_conflict AFTER UPDATE OF incoming ON sync_queue
    WHEN OLD.incoming='null' AND NEW.incoming IS NOT 'null' BEGIN
        DELETE FROM deletion_conflicts WHERE scope=OLD.scope AND account=OLD.account
            AND kind=OLD.kind AND item=OLD.item;
    END;
    ").map_err(err)
}

fn digest(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

impl Backend {
    pub fn categories(&self) -> Result<i32, String> {
        Ok(self
            .db
            .query_row(
                "SELECT mask FROM sync_options WHERE scope=? AND account=?",
                params![self.scope, self.account()?],
                |r| r.get(0),
            )
            .optional()
            .map_err(err)?
            .unwrap_or(MIXER))
    }
    pub fn toggle(&self, bit: i32) -> Result<(), String> {
        if bit != MIXER && !KINDS.iter().any(|(b, _)| *b == bit) {
            return Err("Unknown sync category".into());
        }
        let mask = self.categories()? ^ bit;
        if mask & (LIBRARY | GRIDS) == 0 {
            self.set_sync_after_edit(false)?;
        }
        self.db.execute("INSERT INTO sync_options VALUES(?,?,?) ON CONFLICT(scope,account) DO UPDATE SET mask=excluded.mask",
            params![self.scope,self.account()?,mask]).map_err(err)?;
        Ok(())
    }
    pub fn counts(&self, mask: i32) -> Result<(i32, i32), String> {
        let mut totals = (0, 0);
        for (bit, kind) in KINDS {
            if mask & bit == 0 {
                continue;
            }
            let p = params![self.scope, self.account()?, kind];
            totals.0 += self.db.query_row("SELECT count(*) FROM sync_queue WHERE scope=? AND account=? AND kind=? AND pending IS NOT NULL",p,|r|r.get::<_,i32>(0)).map_err(err)?;
            totals.1 += self.db.query_row("SELECT count(*) FROM sync_queue WHERE scope=? AND account=? AND kind=? AND incoming IS NOT NULL",p,|r|r.get::<_,i32>(0)).map_err(err)?;
        }
        Ok(totals)
    }
    fn observe_document(
        &self,
        kind: &str,
        item: &str,
        payload: String,
        source: projection::LocalSource,
        edit_ms: Option<i64>,
    ) -> Result<(), String> {
        if payload.len() > 196_608 {
            return Err(format!("Cloud {kind} document exceeds 192 KiB"));
        }
        let id = self.account()?;
        let key = params![self.scope, id, kind, item];
        let saved: Option<(Option<String>, Option<String>, i64, bool)> = self
            .db
            .query_row(
                "SELECT fingerprint,incoming,changed_ms,pending IS NOT NULL FROM sync_queue
             WHERE scope=? AND account=? AND kind=? AND item=?",
                key,
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()
            .map_err(err)?;
        let fingerprint = digest(&payload);
        if let Some((previous, incoming, clock, pending)) = saved {
            let unchanged = previous.as_deref() == Some(fingerprint.as_str());
            let removal = matches!(kind, "library" | "playlists") && payload == "null";
            if let Some(remote) = incoming {
                if remote == "null" && matches!(kind, "library" | "playlists") && payload != "null"
                {
                    // A tombstone wins, but confirmation must refer to the latest local edit.
                    // Preserve the server revision and clock, never enqueue a resurrection.
                    if !unchanged {
                        self.refresh_removal(kind, item, &fingerprint)?;
                    }
                    return Ok(());
                }
                // A new local match for an existing download is not a new edit.
                if projection::same(kind, &remote, &payload, source)? {
                    self.db.execute("UPDATE sync_queue SET fingerprint=?5,incoming=NULL WHERE scope=?1 AND account=?2 AND kind=?3 AND item=?4",
                        params![self.scope,id,kind,item,fingerprint]).map_err(err)?;
                    return Ok(());
                }
            }
            if unchanged {
                return Ok(());
            }
            // Reflecting a downloaded grid can change the projected library BPM
            // without a local tag edit. Refresh its comparison baseline, never
            // replay older data under the same device/time or discard an inbox item.
            if !pending && !removal && (previous.is_none() || edit_ms.is_none_or(|ms| ms <= clock))
            {
                self.db.execute("UPDATE sync_queue SET fingerprint=?5 WHERE scope=?1 AND account=?2 AND kind=?3 AND item=?4",
                    params![self.scope,id,kind,item,fingerprint]).map_err(err)?;
                return Ok(());
            }
        } else if (kind == "grids" && payload == "null") || (kind == "cues" && payload == "[]") {
            self.db
                .execute(
                    "INSERT INTO sync_queue(scope,account,kind,item,fingerprint,changed_ms)
                VALUES(?,?,?,?,?,0)",
                    params![self.scope, id, kind, item, fingerprint],
                )
                .map_err(err)?;
            return Ok(());
        }
        // No date can be recovered for legacy documents. Seed them at the
        // minimum valid timestamp rather than inventing an edit at scan time.
        let changed_ms = edit_ms.unwrap_or(1);
        self.db.execute("INSERT INTO sync_queue(scope,account,kind,item,fingerprint,pending,seed,changed_ms)
            VALUES(?,?,?,?,?,?,1,?) ON CONFLICT(scope,account,kind,item) DO UPDATE SET
            fingerprint=excluded.fingerprint,pending=excluded.pending,seed=0,
            changed_ms=excluded.changed_ms,incoming=NULL
            WHERE excluded.fingerprint IS NOT sync_queue.fingerprint",
            params![self.scope,id,kind,item,fingerprint,payload,changed_ms]).map_err(err)?;
        Ok(())
    }
    fn key_for_file(
        &self,
        id: i32,
        path: &Path,
        cancel: &Cancellation,
    ) -> Result<(String, Option<String>), String> {
        if let Some(key) = self.remote_key(path) {
            return Ok((key, None));
        }
        let before = Stamp::at(path)?;
        let stamp = before.cache_key();
        if let Some(k) = &stamp {
            if let Some(hash) = self
                .db
                .query_row(
                    "SELECT item FROM sync_files WHERE scope=? AND id=? AND stamp=?",
                    params![self.scope, id, k],
                    |r| r.get(0),
                )
                .optional()
                .map_err(err)?
            {
                return Ok((hash, stamp));
            }
        }
        let (hash, size) = crate::portable_set::copy_hash(path, None, cancel)?;
        if size != before.len() || Stamp::at(path)? != before {
            return Err("Recording changed during sync".into());
        }
        Ok((hash, stamp))
    }
    pub fn collect(
        &self,
        path: &Path,
        cancel: &Cancellation,
        settings_only: bool,
    ) -> Result<usize, String> {
        let mask = self.categories()?;
        if mask & !MIXER == 0 {
            return Ok(0);
        }
        let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(err)?;
        db.busy_timeout(std::time::Duration::from_secs(2))
            .map_err(err)?;
        if mask & PREFERENCES != 0 {
            self.capture_preferences(&db)?;
        }
        if mask & LAYOUT != 0 {
            self.capture_layout(&db)?;
        }
        if mask & APP_SETTINGS != 0 {
            self.capture_settings(&db)?;
        }
        if settings_only || mask & (LIBRARY | CUES | GRIDS | PLAYLISTS) == 0 {
            return Ok(0);
        }
        let mut skipped = 0;
        let mut after = 0;
        // Never hold the library read transaction while streaming files.
        self.db.execute_batch("CREATE TEMP TABLE IF NOT EXISTS matched(id INTEGER PRIMARY KEY,item TEXT NOT NULL,location TEXT NOT NULL);
            DELETE FROM matched; CREATE INDEX IF NOT EXISTS temp.matched_item ON matched(item);").map_err(err)?;
        loop {
            cancel.check()?;
            let files = {
                let mut stmt = db
                    .prepare("SELECT id,path FROM tracks WHERE id>? ORDER BY id LIMIT 64")
                    .map_err(err)?;
                let rows = stmt
                    .query_map([after], |r| {
                        Ok((r.get::<_, i32>(0)?, PathBuf::from(r.get::<_, String>(1)?)))
                    })
                    .map_err(err)?;
                rows.collect::<Result<Vec<_>, _>>().map_err(err)?
            };
            if files.is_empty() {
                break;
            }
            let mut page = Vec::new();
            for (id, file) in files {
                cancel.check()?;
                after = id;
                match self.key_for_file(id, &file, cancel) {
                    Ok((item, stamp)) => {
                        page.push((id, item, stamp, digest(&file.to_string_lossy())))
                    }
                    Err(_) => {
                        cancel.check()?;
                        skipped += 1;
                    }
                }
            }
            let tx = self.db.unchecked_transaction().map_err(err)?;
            for (id, item, stamp, location) in page {
                tx.execute(
                    "INSERT INTO matched VALUES(?,?,?)",
                    params![id, item, location],
                )
                .map_err(err)?;
                tx.execute("INSERT INTO sync_files VALUES(?,?,?,?) ON CONFLICT(scope,id) DO UPDATE SET
                 stamp=excluded.stamp,item=excluded.item WHERE stamp IS NOT excluded.stamp OR item<>excluded.item",
                    params![self.scope,id,stamp,item]).map_err(err)?;
            }
            tx.commit().map_err(err)?;
        }
        cancel.check()?;
        self.db
            .execute(
                "DELETE FROM sync_files WHERE scope=? AND id NOT IN (SELECT id FROM matched)",
                [&self.scope],
            )
            .map_err(err)?;
        if mask & LIBRARY != 0 {
            self.capture_removals(&db, cancel)?;
        }
        skipped += self.capture_tracks(&db, mask, cancel)?;
        if mask & PLAYLISTS != 0 {
            skipped += self.capture_playlists(&db, cancel)?;
        }
        self.db
            .execute_batch("DROP TABLE temp.matched")
            .map_err(err)?;
        Ok(skipped)
    }
    fn pending(&self, kind: &str) -> Result<Vec<Change>, String> {
        let sql = if kind == "playlists" {
            r#"SELECT item,changed_ms,seed,pending,revision FROM sync_queue
               WHERE scope=? AND account=? AND kind=? AND pending IS NOT NULL
               ORDER BY substr(pending,1,9)='{"part":[' DESC,item LIMIT 16"#
        } else {
            "SELECT item,changed_ms,seed,pending,revision FROM sync_queue
             WHERE scope=? AND account=? AND kind=? AND pending IS NOT NULL ORDER BY item LIMIT 16"
        };
        let mut stmt = self.db.prepare(sql).map_err(err)?;
        let rows = stmt
            .query_map(params![self.scope, self.account()?, kind], |r| {
                Ok(Change {
                    item: r.get(0)?,
                    changed_ms: r.get(1)?,
                    seed: r.get(2)?,
                    payload: r.get(3)?,
                    base_revision: r.get(4)?,
                })
            })
            .map_err(err)?;
        let mut batch = Vec::new();
        let mut bytes = 0;
        for row in rows {
            let change = row.map_err(err)?;
            bytes += serde_json::to_vec(&change).map_err(err)?.len() + 8;
            if bytes > 480_000 {
                break;
            }
            batch.push(change);
        }
        if batch.is_empty() && bytes > 0 {
            return Err("Sync document exceeds the upload limit".into());
        }
        Ok(batch)
    }
    fn refresh_removal(&self, kind: &str, item: &str, fingerprint: &str) -> Result<(), String> {
        let changed = self
            .db
            .execute(
                "UPDATE sync_queue SET fingerprint=?5, pending=NULL
            WHERE scope=?1 AND account=?2 AND kind=?3 AND item=?4
            AND incoming='null' AND fingerprint IS NOT ?5",
                params![self.scope, self.account()?, kind, item, fingerprint],
            )
            .map_err(err)?;
        if changed != 0 {
            self.mark_deletion_conflict(kind, item)?;
        }
        Ok(())
    }

    fn mark_deletion_conflict(&self, kind: &str, item: &str) -> Result<(), String> {
        self.db
            .execute(
                "INSERT OR REPLACE INTO deletion_conflicts
            SELECT scope,account,kind,item,revision FROM sync_queue
            WHERE scope=? AND account=? AND kind=? AND item=? AND incoming='null'",
                params![self.scope, self.account()?, kind, item],
            )
            .map_err(err)?;
        Ok(())
    }

    fn receive(&self, kind: &str, doc: &Document, sent: Option<&Change>) -> Result<bool, String> {
        let id = self.account()?;
        let saved:Option<(Option<String>,Option<String>,i64,i64)>=self.db.query_row(
            "SELECT fingerprint,pending,revision,changed_ms FROM sync_queue WHERE scope=? AND account=? AND kind=? AND item=?",
            params![self.scope,id,kind,doc.item],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).optional().map_err(err)?;
        if let Some((_, pending, revision, clock)) = &saved {
            if let Some(change) = sent {
                if pending.as_ref() != Some(&change.payload)
                    || *clock != change.changed_ms
                    || *revision > doc.revision
                {
                    return Err("Local changes during upload. Retry sync.".into());
                }
            } else if *revision >= doc.revision {
                return Ok(false);
            } else if pending.is_some() {
                return Err("Changes pending. Retry sync.".into());
            }
        }
        if kind == "playlists" && projection::is_page(&doc.item, &doc.payload)? {
            self.db
                .execute(
                    "INSERT OR IGNORE INTO playlist_parts VALUES(?,?,?,?)",
                    params![self.scope, id, doc.item, doc.payload],
                )
                .map_err(err)?;
            self.db.execute("INSERT INTO sync_queue(scope,account,kind,item,fingerprint,changed_ms,revision)
                VALUES(?,?,?,?,?,?,?) ON CONFLICT(scope,account,kind,item) DO UPDATE SET
                fingerprint=excluded.fingerprint,pending=NULL,incoming=NULL,seed=0,
                changed_ms=excluded.changed_ms,revision=excluded.revision",
                params![self.scope,id,kind,doc.item,digest(&doc.payload),doc.changed_ms,doc.revision])
                .map_err(err)?;
            return Ok(false);
        }
        projection::validate(kind, &doc.item, &doc.payload)?;
        let same = saved.as_ref().and_then(|v| v.0.as_ref()) == Some(&digest(&doc.payload))
            || sent
                // The worker has no local analysis snapshot here. A later
                // catalog read can still confirm a genuinely local override.
                .map(|s| projection::same(kind, &doc.payload, &s.payload, Default::default()))
                .transpose()?
                .unwrap_or(false);
        let absent = matches!(kind, "library" | "playlists")
            && doc.payload == "null"
            && saved.as_ref().is_none_or(|v| v.0.is_none());
        let incoming = (!same && !absent).then_some(&doc.payload);
        self.db.execute("INSERT INTO sync_queue(scope,account,kind,item,changed_ms,incoming,revision)
            VALUES(?,?,?,?,?,?,?) ON CONFLICT(scope,account,kind,item) DO UPDATE SET pending=NULL,seed=0,
            changed_ms=excluded.changed_ms,incoming=excluded.incoming,revision=excluded.revision",
            params![self.scope,id,kind,doc.item,doc.changed_ms,incoming,doc.revision]).map_err(err)?;
        if matches!(kind, "library" | "playlists")
            && doc.payload == "null"
            && sent.is_some_and(|change| !change.seed && change.payload != "null")
        {
            self.mark_deletion_conflict(kind, &doc.item)?;
        }
        Ok(true)
    }
    pub fn sync_catalog(
        &self,
        mask: i32,
        cancel: &Cancellation,
        progress: &super::super::SyncProgress,
    ) -> Result<usize, String> {
        if mask & !MIXER == 0 {
            return Ok(0);
        }
        let id = self.account()?;
        let tokens = self.authenticated(id)?;
        let mut count = 0;
        for (bit, kind) in KINDS {
            if mask & bit == 0 {
                continue;
            }
            let mut after: i64 = self
                .db
                .query_row(
                    "SELECT revision FROM sync_cursor WHERE scope=? AND account=? AND kind=?",
                    params![self.scope, id, kind],
                    |r| r.get(0),
                )
                .optional()
                .map_err(err)?
                .unwrap_or(0);
            loop {
                cancel.check()?;
                let changes = self.pending(kind)?;
                let page =
                    self.provider
                        .documents(&tokens, id, &self.device, kind, after, &changes)?;
                cancel.check()?;
                if page.is_empty() {
                    break;
                }
                let tx = self.db.unchecked_transaction().map_err(err)?;
                for (i, doc) in page.iter().enumerate() {
                    count += usize::from(self.receive(kind, doc, changes.get(i))?);
                    if changes.is_empty() {
                        after = doc.revision;
                    }
                }
                if changes.is_empty() {
                    tx.execute("INSERT INTO sync_cursor VALUES(?,?,?,?) ON CONFLICT(scope,account,kind) DO UPDATE SET revision=max(revision,excluded.revision)",
                        params![self.scope,id,kind,after]).map_err(err)?;
                }
                tx.commit().map_err(err)?;
                progress.committed(count);
            }
        }
        Ok(count)
    }
}
