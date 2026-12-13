//! Commit only the catalog fields edited in Prepare, independently of other annotations.
use super::{Command, Store, Worker};
use crate::beatgrid::BeatGrid;
use crate::track_metadata::{EditableTags, MusicLabels};
use rusqlite::{params, Connection, TransactionBehavior};
use std::path::{Path, PathBuf};
use std::sync::mpsc;

pub(super) fn schema(db: &Connection) -> Result<(), String> {
    for (column, definition) in [
        ("genre", "TEXT NOT NULL DEFAULT '' CHECK(length(genre)<=512)"),
        ("year", "TEXT NOT NULL DEFAULT '' CHECK(year='' OR (length(year)=4 AND year GLOB '[0-9][0-9][0-9][0-9]' AND year BETWEEN '1900' AND '2100'))"),
        ("comments", "TEXT NOT NULL DEFAULT '' CHECK(length(comments)<=512)"),
        ("manual_fields", "INTEGER NOT NULL DEFAULT 0 CHECK(manual_fields BETWEEN 0 AND 63)"),
    ] {
        let exists: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('track_metadata') WHERE name=?1)", [column], |r| r.get(0)).map_err(|e| e.to_string())?;
        if !exists {
            db.execute_batch(&format!("ALTER TABLE track_metadata ADD COLUMN {column} {definition}")).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

pub(super) struct Write {
    id: i32,
    path: PathBuf,
    before: EditableTags,
    after: EditableTags,
    mask: u16,
    grid: Option<(Option<BeatGrid>, BeatGrid)>,
    key: Option<(Option<String>, Option<String>)>,
    reply: mpsc::Sender<Result<(), String>>,
}

/// NULL denotes a legacy or unset value. An explicit clear (-1) must survive
/// subsequent generic saves queued with an older metadata snapshot.
pub(super) fn color_schema(db: &Connection) -> Result<(), String> {
    let exists: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('track_metadata') WHERE name='track_color_rgb')",
        [], |row| row.get(0),
    ).map_err(|e| e.to_string())?;
    if !exists {
        db.execute_batch("ALTER TABLE track_metadata ADD COLUMN track_color_rgb INTEGER CHECK(track_color_rgb BETWEEN -1 AND 16777215)")
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub(super) fn rating_schema(db: &Connection) -> Result<(), String> {
    let exists: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('track_metadata') WHERE name='rating_manual')",
        [], |row| row.get(0),
    ).map_err(|e| e.to_string())?;
    if !exists {
        db.execute_batch("ALTER TABLE track_metadata ADD COLUMN rating_manual INTEGER NOT NULL DEFAULT 0 CHECK(rating_manual IN (0,1))")
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub(super) fn added_date_schema(db: &Connection) -> Result<(), String> {
    let exists: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('track_metadata') WHERE name='added_ms')",
        [], |row| row.get(0),
    ).map_err(|e| e.to_string())?;
    if !exists {
        db.execute_batch(
            "ALTER TABLE track_metadata ADD COLUMN added_ms INTEGER CHECK(added_ms>=0)",
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

impl Worker {
    pub(crate) fn begin_prepare_tags(
        &self,
        id: i32,
        path: &Path,
        expected: &EditableTags,
        edited: &EditableTags,
    ) -> Result<mpsc::Receiver<Result<(), String>>, String> {
        self.begin_prepare_metadata(id, path, expected, edited, None, None)
    }

    /// Queue a single conditional edit. The outer options identify changed fields,
    /// and a missing new key explicitly removes the confirmation.
    pub(crate) fn begin_prepare_metadata(
        &self,
        id: i32,
        path: &Path,
        expected: &EditableTags,
        edited: &EditableTags,
        grid: Option<(Option<BeatGrid>, BeatGrid)>,
        key: Option<(Option<String>, Option<String>)>,
    ) -> Result<mpsc::Receiver<Result<(), String>>, String> {
        let mask = edited.changed_fields(expected)?;
        if let Some((_, after)) = &key {
            MusicLabels::from_stored(after.as_deref(), None)?;
        }
        if let Some((Some(before), after)) = &grid {
            if before.anchor() != after.anchor() {
                return Err("Track changed. Reopen its metadata editor.".into());
            }
        }
        let (reply, result) = mpsc::channel();
        self.tx
            .try_send(Command::PrepareTags(Box::new(Write {
                id,
                path: path.to_owned(),
                before: expected.clone(),
                after: edited.clone(),
                mask,
                grid,
                key,
                reply,
            })))
            .map_err(|e| e.to_string())?;
        Ok(result)
    }
}

impl Write {
    pub(super) fn run(self, store: &mut Store) {
        let result = self.commit(&mut store.connection);
        if result.is_ok() && (self.mask != 0 || self.grid.is_some() || self.key.is_some()) {
            store.backup_pending = true;
        }
        let _ = self.reply.send(result.map_err(|e| e.to_string()));
    }

    fn commit(&self, db: &mut Connection) -> Result<(), Box<dyn std::error::Error>> {
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let path = self
            .path
            .to_str()
            .ok_or("Library path is not valid UTF-8")?;
        let exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM tracks WHERE id=?1 AND path=?2)",
            params![self.id, path],
            |r| r.get(0),
        )?;
        if !exists {
            return Err("Track changed. Reopen its metadata editor.".into());
        }
        if let Some((expected, grid)) = &self.grid {
            super::prepare_grid::write_tempo(&tx, self.id, expected.as_ref(), grid)?;
        }
        if self.mask != 0 || self.key.is_some() {
            tx.execute("INSERT INTO track_metadata(track_id,title,artist,album,scanned,duration_exact) VALUES(?1,'','','',0,0) ON CONFLICT(track_id) DO NOTHING", [self.id])?;
            if let Some((before, after)) = &self.key {
                if tx.execute(
                    "UPDATE track_metadata SET confirmed_key=?1
                     WHERE track_id=?2 AND confirmed_key IS ?3",
                    params![after, self.id, before],
                )? != 1
                {
                    return Err("Track changed. Reopen its metadata editor.".into());
                }
            }
            let before = self.before.values();
            let after = self.after.values();
            if self.mask & 256 != 0 && tx.execute(
                "UPDATE track_metadata SET rating_percent=?1,rating_manual=1 WHERE track_id=?2 AND rating_percent IS ?3",
                params![self.after.rating_percent, self.id, self.before.rating_percent],
            )? != 1 {
                return Err("The saved rating changed. Reopen the metadata editor.".into());
            }
            if self.mask & 128 != 0 && tx.execute(
                "UPDATE track_metadata SET track_color_rgb=?1 WHERE track_id=?2 AND NULLIF(track_color_rgb,-1) IS ?3",
                params![self.after.color_rgb.map_or(-1, i64::from), self.id, self.before.color_rgb],
            )? != 1 {
                return Err("The saved track color changed. Reopen the metadata editor.".into());
            }
            if self.mask & 64 != 0 && tx.execute("UPDATE track_metadata SET moods=?1,moods_manual=1 WHERE track_id=?2 AND moods=?3", params![after[6],self.id,before[6]])? != 1 {
                return Err("The saved moods have changed. Reopen the metadata editor.".into());
            }
            for (index, column) in ["title", "artist", "album", "genre", "year", "comments"]
                .iter()
                .enumerate()
            {
                let bit = 1u16 << index;
                if self.mask & bit == 0 {
                    continue;
                }
                let sql = format!("UPDATE track_metadata SET {column}=?1,manual_fields=manual_fields|?2 WHERE track_id=?3 AND {column}=?4");
                if tx.execute(&sql, params![after[index], bit, self.id, before[index]])? != 1 {
                    return Err(format!(
                        "The saved {column} has changed. Reopen the metadata editor."
                    )
                    .into());
                }
            }
        }
        if self.mask & 7 != 0 || self.key.is_some() {
            super::cloud_clock::record(
                &tx,
                crate::library::cloud_tracks::Document::Library(self.id),
            )?;
        }
        tx.commit()?;
        Ok(())
    }
}
