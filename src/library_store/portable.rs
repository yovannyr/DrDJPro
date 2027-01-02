use super::{Command, Store, Worker};
use crate::{
    cancellation::Cancellation,
    portable_set::{verify_paths, ImportedSet, Preview},
};
use drdjpro_ui_spike::prepared_stems::{PackageKey, StemIdentity};

pub(super) struct Import {
    indexes: Vec<drdjpro_ui_spike::prepared_stems::DeckIndex>,
    bindings: std::collections::HashMap<PathBuf, (Option<i32>, StemIdentity)>,
    cancel: Cancellation,
}
use rusqlite::{Connection, OptionalExtension};
use std::{path::PathBuf, sync::mpsc::*};

pub(super) fn schema(db: &Connection) -> Result<(), String> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS imported_sets(name TEXT PRIMARY KEY,project TEXT NOT NULL CHECK(length(CAST(project AS BLOB))<=8388608)) STRICT;").map_err(|e|e.to_string())
}
#[derive(Clone)]
pub(crate) struct Sets(pub(super) SyncSender<Command>);
impl Worker {
    pub(crate) fn portable_sets(&self) -> Sets {
        Sets(self.tx.clone())
    }
}
pub(super) enum Request {
    Files(i32, Sender<Result<Vec<(i32, PathBuf)>, String>>),
    Names(Sender<Result<Vec<String>, String>>),
    Read(String, Sender<Result<ImportedSet, String>>),
    Save(
        String,
        String,
        Option<Box<Import>>,
        Sender<Result<(), String>>,
    ),
}
impl Sets {
    fn call<T>(&self, req: impl FnOnce(Sender<Result<T, String>>) -> Request) -> Result<T, String> {
        let (tx, rx) = channel();
        self.0
            .try_send(Command::Portable(req(tx)))
            .map_err(|e| e.to_string())?;
        rx.recv().map_err(|e| e.to_string())?
    }
    pub(crate) fn files(&self, after: i32) -> Result<Vec<(i32, PathBuf)>, String> {
        self.call(|tx| Request::Files(after, tx))
    }
    pub(crate) fn names(&self) -> Result<Vec<String>, String> {
        self.call(Request::Names)
    }
    pub(crate) fn read(&self, name: String) -> Result<ImportedSet, String> {
        self.call(|tx| Request::Read(name, tx))
    }
    pub(crate) fn save(&self, name: String, set: &ImportedSet) -> Result<(), String> {
        self.save_inner(name, set, None)
    }

    pub(crate) fn save_preview(
        &self,
        name: String,
        preview: &Preview,
        cancel: &Cancellation,
    ) -> Result<(), String> {
        let set = &preview.set;
        let Some(attachments) = &preview.attachments else {
            verify_paths(set, cancel)?;
            cancel.check()?;
            return self.save(name, set);
        };
        let batch = attachments.stage(set, cancel)?;
        let identities: std::collections::HashMap<_, _> = attachments
            .stems
            .iter()
            .map(|s| (s.recording(), s.identity()))
            .collect();
        set.manifest.validate()?;
        if set.paths.len() != set.manifest.entries.len() {
            return Err("Missing recording".into());
        }
        let mut bindings = std::collections::HashMap::new();
        for (entry, path) in set.manifest.entries.iter().zip(&set.paths) {
            let path = path.as_ref().ok_or("Missing recording")?;
            let identity = *identities.get(&entry.sha256).ok_or("Missing stems")?;
            let id = preview.matched.get(path).copied();
            if bindings
                .insert(path.clone(), (id, identity))
                .is_some_and(|old| old != (id, identity))
            {
                return Err("Conflicting original paths".into());
            }
        }
        batch
            .publish_indexed(&|| cancel.is_cancelled(), |indexes| {
                // File scans stay on the portable I/O worker, outside SQLite.
                verify_paths(set, cancel)?;
                for (path, (_, identity)) in &bindings {
                    identity.verify_path(path, &|| cancel.is_cancelled())?;
                }
                cancel.check()?;
                self.save_inner(
                    name,
                    set,
                    Some(Box::new(Import {
                        indexes,
                        bindings,
                        cancel: cancel.clone(),
                    })),
                )?;
                Ok(())
            })
            .map_err(|e| e.to_string())
    }

    fn save_inner(
        &self,
        name: String,
        set: &ImportedSet,
        import: Option<Box<Import>>,
    ) -> Result<(), String> {
        if name.trim().is_empty() || name.len() > 256 || name.chars().any(char::is_control) {
            return Err("Enter a set name (1–256 bytes).".into());
        }
        let json = serde_json::to_string(set).map_err(|e| e.to_string())?;
        if json.len() > 8 * 1024 * 1024 {
            return Err("Resolved set exceeds 8 MiB.".into());
        }
        self.call(|tx| Request::Save(name, json, import, tx))
    }
}
fn strings(db: &Connection, sql: &str) -> Result<Vec<String>, String> {
    let mut st = db.prepare(sql).map_err(|e| e.to_string())?;
    let row = st.query_map([], |r| r.get(0)).map_err(|e| e.to_string())?;
    row.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|e| e.to_string())
}
impl Request {
    pub(super) fn run(self, store: &mut Store) {
        let db = &store.connection;
        match self {
            Self::Files(after, tx) => {
                let page = || -> rusqlite::Result<Vec<(i32, PathBuf)>> {
                    let mut stmt =
                        db.prepare("SELECT id,path FROM tracks WHERE id>? ORDER BY id LIMIT 256")?;
                    let rows = stmt.query_map([after], |row| {
                        Ok((row.get(0)?, PathBuf::from(row.get::<_, String>(1)?)))
                    })?;
                    rows.collect()
                };
                let _ = tx.send(page().map_err(|e| e.to_string()));
            }
            Self::Names(tx) => {
                let _ = tx.send(strings(
                    db,
                    "SELECT name FROM imported_sets ORDER BY name COLLATE NOCASE",
                ));
            }
            Self::Read(name, tx) => {
                let result = db
                    .query_row(
                        "SELECT project FROM imported_sets WHERE name=?",
                        [name],
                        |r| r.get::<_, String>(0),
                    )
                    .optional()
                    .map_err(|e| e.to_string())
                    .and_then(|v| v.ok_or_else(|| "Choose an existing catalog set.".to_string()))
                    .and_then(|s| {
                        serde_json::from_str::<ImportedSet>(&s).map_err(|e| e.to_string())
                    })
                    .and_then(|s| {
                        s.manifest.validate()?;
                        if s.paths.len() != s.manifest.entries.len() {
                            return Err("Invalid stored track mappings.".into());
                        }
                        Ok(s)
                    });
                let _ = tx.send(result);
            }
            Self::Save(name, json, import, tx) => {
                let result = (|| -> Result<(), String> {
                    let transaction = store
                        .connection
                        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                        .map_err(|e| e.to_string())?;
                    let inserted = transaction.execute(
                        "INSERT INTO imported_sets(name,project) VALUES(?1,?2) ON CONFLICT(name) DO NOTHING",
                        rusqlite::params![name,json]
                    ).map_err(|e|e.to_string())?;
                    if inserted != 1 {
                        return Err("This set name already exists. Choose a new name to keep both versions.".into());
                    }
                    if let Some(import) = import {
                        let Import {
                            indexes,
                            bindings,
                            cancel,
                        } = *import;
                        for index in &indexes {
                            cancel.check()?;
                            super::stem_pages::save(&transaction, index)?;
                        }
                        for (path, (expected, identity)) in bindings {
                            cancel.check()?;
                            let PackageKey::Versioned(key) = identity.key else {
                                return Err("Invalid stem profile".into());
                            };
                            // External originals may have no catalog row. A library
                            // match must still identify the same target ID and path.
                            let path_key = crate::library::identity(&path);
                            let changed = transaction.execute(
                                "INSERT INTO track_stems(track_id,media_sha256,package_key,legacy)
                                 SELECT id,?2,?3,0 FROM tracks WHERE path_key=?4 AND path=?1
                                 AND (?5 IS NULL OR id=?5)
                                 ON CONFLICT(track_id) DO UPDATE SET media_sha256=excluded.media_sha256,
                                 package_key=excluded.package_key,legacy=0",
                                rusqlite::params![path.to_str().ok_or("Invalid recording path")?, identity.media_sha256.as_slice(), key.as_slice(),path_key.to_str(),expected]
                            ).map_err(|e|e.to_string())?;
                            if expected.is_some() && changed != 1 {
                                return Err("Target library changed. Open the set again.".into());
                            }
                        }
                        cancel.check()?;
                    }
                    transaction.commit().map_err(|e| e.to_string())
                })();
                if result.is_ok() {
                    store.backup_pending = true;
                }
                let _ = tx.send(result);
            }
        }
    }
}

/// Exercise the real import transaction on a volume with no new SQLite pages.
/// Only this test connection has the page limit and the write-amplifying trigger.
#[cfg(test)]
pub(crate) fn import_at_page_limit(
    path: PathBuf,
    set: &ImportedSet,
    indexes: Vec<drdjpro_ui_spike::prepared_stems::DeckIndex>,
) -> Result<(), Box<dyn std::error::Error>> {
    let (mut store, _, _) = Store::open(path)?;
    assert!(!indexes.is_empty());
    let db = &store.connection;
    let pages: i64 = db.pragma_query_value(None, "page_count", |r| r.get(0))?;
    let limit: i64 = db.query_row("PRAGMA max_page_count=1", [], |r| r.get(0))?;
    assert_eq!(limit, pages);
    // The set row has already been inserted when the first derived index is saved.
    db.execute_batch(
        "CREATE TEMP TRIGGER fill_volume AFTER INSERT ON main.stem_page_indexes
         BEGIN
            INSERT INTO imported_sets(name,project) VALUES('pressure',hex(zeroblob(1048576)));
         END;",
    )?;
    let (tx, rx) = channel();
    Request::Save(
        "Gig".into(),
        serde_json::to_string(set)?,
        Some(Box::new(Import {
            indexes,
            bindings: Default::default(),
            cancel: Cancellation::default(),
        })),
        tx,
    )
    .run(&mut store);
    rx.recv()??;
    Ok(())
}
