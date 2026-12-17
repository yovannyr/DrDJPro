//! Versioned manual overlays, serialized on the existing SQLite worker.
use super::{Command, Store, Worker, APPLICATION_ID, SCHEMA_VERSION};
use crate::track_structure::Edit;
use rusqlite::{OptionalExtension, TransactionBehavior};
use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, Sender, TrySendError};

pub(crate) type Overrides = HashMap<String, Edit>;
const PREFIX: &str = "track_sections_v1_";
const INVALID: &str = "Saved structure is invalid. The original data was preserved.";

pub(crate) enum Action {
    Load,
    Change {
        id: String,
        previous: Option<Edit>,
        next: Option<Edit>,
    },
}

pub(crate) enum Reply {
    Loaded(Overrides, bool),
    Changed(String, Option<Edit>),
}

pub(super) struct Request(Action, Sender<Result<Reply, String>>);

impl Worker {
    pub(crate) fn track_structure(
        &self,
        action: Action,
    ) -> Result<Receiver<Result<Reply, String>>, TrySendError<()>> {
        let (tx, rx) = mpsc::channel();
        self.tx
            .try_send(Command::TrackStructure(Request(action, tx)))
            .map_err(|error| match error {
                TrySendError::Full(_) => TrySendError::Full(()),
                TrySendError::Disconnected(_) => TrySendError::Disconnected(()),
            })?;
        Ok(rx)
    }
}

fn decode(raw: &str) -> Result<Edit, String> {
    let edit: Edit = serde_json::from_str(raw).map_err(|_| INVALID.to_owned())?;
    edit.validate()?;
    Ok(edit)
}

fn execute(store: &mut Store, action: Action) -> Result<Reply, String> {
    let Action::Change { id, previous, next } = action else {
        let mut stmt = store
            .connection
            .prepare(
                "SELECT key, CASE WHEN length(CAST(value AS BLOB)) <= 131072 THEN value ELSE '' END
             FROM library_meta WHERE key GLOB 'track_sections_v1_*'",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map_err(|e| e.to_string())?;
        let mut edits = Overrides::new();
        let mut invalid = false;
        for row in rows {
            let (key, raw) = row.map_err(|e| e.to_string())?;
            if let Ok(edit) = decode(&raw) {
                edits.insert(key[PREFIX.len()..].to_string(), edit);
            } else {
                invalid = true;
            }
        }
        return Ok(Reply::Loaded(edits, invalid));
    };
    let key = format!("{PREFIX}{id}");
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
    let raw: Option<String> = tx.query_row(
        "SELECT CASE WHEN length(CAST(value AS BLOB)) <= 131072 THEN value ELSE '' END FROM library_meta WHERE key=?1",
        [&key], |r| r.get(0)
    ).optional().map_err(|e| e.to_string())?;
    if raw.as_deref().map(decode).transpose()? != previous {
        return Err("Structure changed. Reload the library before editing.".into());
    }
    if let Some(edit) = &next {
        edit.validate()?;
        let value = serde_json::to_string(edit).map_err(|e| e.to_string())?;
        if value.len() > 131072 {
            return Err("Structure exceeds the storage limit.".into());
        }
        tx.execute(
            "INSERT INTO library_meta(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            rusqlite::params![key, value]
        ).map_err(|e| e.to_string())?;
    } else {
        tx.execute("DELETE FROM library_meta WHERE key=?1", [&key])
            .map_err(|e| e.to_string())?;
    }
    tx.commit().map_err(|e| e.to_string())?;
    store.backup_pending = true;
    Ok(Reply::Changed(id, next))
}

impl Request {
    pub(super) fn run(self, store: &mut Store) {
        let _ = self.1.send(execute(store, self.0));
    }
}
