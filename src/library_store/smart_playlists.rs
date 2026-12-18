//! Ordered snapshots of generated playlists, owned by the catalog's SQLite worker.
use super::{Command, Store, Worker};
pub(super) mod capacity;
pub(crate) mod cloud;
pub(super) mod filters;
pub(crate) mod history;
use drdjpro_ui_spike::analysis::keys::CamelotKey;
use drdjpro_ui_spike::preparation::smart_playlist::RequestedEnergyFlow;
pub(crate) use filters::Filters;
mod feedback;
pub(crate) type MixVotes = std::collections::HashMap<(i32, i32), bool>;
pub(crate) use feedback::Vote;
pub(crate) mod local_sets;
mod mix_preferences;
use local_sets::{LocalImport, QueueSet};
pub(crate) use mix_preferences::MixPreferences;
use rusqlite::{params, Connection, Row, TransactionBehavior};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};

#[derive(Clone, Debug)]
pub(crate) struct Entry {
    pub track_id: i32,
    pub live_track_id: Option<i32>,
    pub path: std::path::PathBuf,
    pub title: String,
    pub key: Option<String>,
    /// Raw tag used during generation, checked against the catalog on commit.
    pub generated_genre: Option<String>,
    pub generated_moods: Option<String>,
    pub details: Option<EntryDetails>,
    pub duration_ms: Option<u64>,
    pub bpm: f64,
    pub energy: Option<f32>,
}

#[derive(Clone, Debug)]
pub(crate) struct EntryDetails {
    pub moods: Option<String>,
    pub artist: String,
    pub genre: String,
    pub rating_percent: Option<u8>,
}

pub(super) fn entry_metadata_schema(db: &Connection) -> Result<(), String> {
    let has_rating: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('track_metadata') WHERE name='rating_percent')", [], |r| r.get(0)).map_err(|e| e.to_string())?;
    if !has_rating {
        db.execute_batch("ALTER TABLE track_metadata ADD COLUMN rating_percent INTEGER CHECK(rating_percent BETWEEN 0 AND 100)").map_err(|e| e.to_string())?;
    }
    db.execute_batch("CREATE TABLE IF NOT EXISTS smart_playlist_entry_details(
        playlist_id INTEGER NOT NULL, position INTEGER NOT NULL, artist TEXT NOT NULL, genre TEXT NOT NULL,
        musical_key TEXT, rating_percent INTEGER CHECK(rating_percent BETWEEN 0 AND 100),
        PRIMARY KEY(playlist_id,position),
        FOREIGN KEY(playlist_id,position) REFERENCES smart_playlist_entries(playlist_id,position) ON DELETE CASCADE
    ) STRICT;").map_err(|e| e.to_string())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sequence {
    MixPrep,
    Bpm(i32),
    Energy(RequestedEnergyFlow),
    Harmonic,
    Genre,
    Mood,
}

#[derive(Clone, Debug)]
pub(crate) struct Draft {
    pub name: String,
    pub generated_at: i64,
    pub description: Option<String>,
    pub source_crate_id: i32,
    pub min_stars: u8,
    pub filters: Filters,
    pub min_bpm: i32,
    pub max_bpm: i32,
    pub limit: i32,
    pub sequence: Sequence,
    pub entries: Vec<Entry>,
}

#[derive(Clone, Debug)]
pub(crate) struct Summary {
    pub type_icon: &'static str,
    pub id: i64,
    pub revision: i64,
    pub name: String,
    pub generated_at: i64,
    pub created_at: i64,
    pub updated_at: i64,
    pub track_count: usize,
    pub duration_ms: Option<i64>,
    pub mean_bpm: Option<f64>,
}

#[derive(Clone, Debug)]
pub(crate) struct Saved {
    pub summary: Summary,
    pub draft: Draft,
    pub history: history::History,
}

pub(super) fn schema(db: &Connection) -> Result<(), String> {
    // A catalog snapshot rebuilds crates. The source crate is historical provenance.
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS smart_playlists(
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            revision INTEGER NOT NULL DEFAULT 1 CHECK(revision > 0),
            name TEXT NOT NULL CHECK(length(CAST(name AS BLOB)) BETWEEN 1 AND 128),
            description TEXT CHECK(length(CAST(description AS BLOB)) <= 4096),
            source_crate_id INTEGER NOT NULL DEFAULT 0 CHECK(source_crate_id >= 0),
            generator TEXT NOT NULL DEFAULT 'mix-prep-range-v1' CHECK(generator='mix-prep-range-v1'),
            min_bpm INTEGER NOT NULL CHECK(min_bpm BETWEEN 40 AND 240),
            max_bpm INTEGER NOT NULL CHECK(max_bpm BETWEEN min_bpm AND 240),
            track_limit INTEGER NOT NULL DEFAULT 1 CHECK(track_limit BETWEEN 1 AND 200),
            generated_at INTEGER NOT NULL CHECK(generated_at >= 0),
            created_at INTEGER NOT NULL DEFAULT(unixepoch()),
            updated_at INTEGER NOT NULL DEFAULT(unixepoch())
        ) STRICT;
        CREATE TABLE IF NOT EXISTS smart_playlist_entries(
            playlist_id INTEGER NOT NULL REFERENCES smart_playlists(id) ON DELETE CASCADE,
            position INTEGER NOT NULL CHECK(position BETWEEN 0 AND 199),
            track_id INTEGER NOT NULL CHECK(track_id > 0),
            live_track_id INTEGER REFERENCES tracks(id) ON DELETE SET NULL CHECK(live_track_id=track_id),
            original_path TEXT NOT NULL,
            title TEXT NOT NULL,
            duration_ms INTEGER CHECK(duration_ms > 0),
            bpm REAL NOT NULL CHECK(bpm BETWEEN 40 AND 240),
            energy REAL CHECK(energy BETWEEN 0 AND 1),
            PRIMARY KEY(playlist_id,position),
            UNIQUE(playlist_id,track_id)
        ) STRICT;
        CREATE INDEX IF NOT EXISTS smart_playlist_live_tracks ON smart_playlist_entries(live_track_id);",
    )
    .map_err(|error| error.to_string())
}

type Reply<T> = Sender<Result<T, String>>;

/// Earlier headers required a positive crate ID. Zero is the full catalog.
pub(super) fn scope_schema(db: &Connection) -> Result<(), String> {
    let legacy:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('smart_playlists') WHERE name='source_crate_id' AND dflt_value IS NULL)",[],|r|r.get(0)).map_err(|e|e.to_string())?;
    if legacy {
        db.execute_batch("ALTER TABLE smart_playlists ADD COLUMN source_scope INTEGER NOT NULL DEFAULT 0 CHECK(source_scope>=0);
            UPDATE smart_playlists SET source_scope=source_crate_id;
            ALTER TABLE smart_playlists DROP COLUMN source_crate_id;
            ALTER TABLE smart_playlists RENAME COLUMN source_scope TO source_crate_id;").map_err(|e|e.to_string())?;
    }
    feedback::schema(db)
}

pub(super) fn rating_filter_schema(db: &Connection) -> Result<(), String> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS smart_playlist_rating_filters(
        playlist_id INTEGER PRIMARY KEY REFERENCES smart_playlists(id) ON DELETE CASCADE,
        min_stars INTEGER NOT NULL CHECK(min_stars BETWEEN 1 AND 5)
    ) STRICT;",
    )
    .map_err(|error| error.to_string())
}

/// Version 35 adds optional mood metadata, explicit editor ownership and snapshot provenance.
pub(super) fn mood_schema(db: &Connection) -> Result<(), String> {
    for (table, col, def) in [
        (
            "track_metadata",
            "moods",
            "TEXT NOT NULL DEFAULT '' CHECK(length(moods)<=512)",
        ),
        (
            "track_metadata",
            "moods_manual",
            "INTEGER NOT NULL DEFAULT 0 CHECK(moods_manual IN (0,1))",
        ),
        (
            "smart_playlist_entry_details",
            "moods",
            "TEXT CHECK(length(moods)<=512)",
        ),
    ] {
        let exists: bool = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info(?1) WHERE name=?2)",
                params![table, col],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        if !exists {
            db.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {col} {def}"))
                .map_err(|e| e.to_string())?;
        }
    }
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS smart_playlist_mood_sequences(
        playlist_id INTEGER PRIMARY KEY REFERENCES smart_playlists(id) ON DELETE CASCADE
    ) STRICT;",
    )
    .map_err(|e| e.to_string())
}

/// Version 34 identifies playlists grouped by genre. Existing snapshots retain their mode.
pub(super) fn genre_schema(db: &Connection) -> Result<(), String> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS smart_playlist_genre_sequences(
        playlist_id INTEGER PRIMARY KEY REFERENCES smart_playlists(id) ON DELETE CASCADE
    ) STRICT;",
    )
    .map_err(|error| error.to_string())
}

/// Version 32 marks playlists generated with the strict Camelot transition rules.
pub(super) fn harmonic_schema(db: &Connection) -> Result<(), String> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS smart_playlist_harmonic_sequences(
        playlist_id INTEGER PRIMARY KEY REFERENCES smart_playlists(id) ON DELETE CASCADE
    ) STRICT;",
    )
    .map_err(|error| error.to_string())
}

/// Version 31 stores energy-flow settings independently of legacy playlists.
pub(super) fn energy_flow_schema(db: &Connection) -> Result<(), String> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS smart_playlist_energy_sequences(
        playlist_id INTEGER PRIMARY KEY REFERENCES smart_playlists(id) ON DELETE CASCADE,
        pattern INTEGER NOT NULL CHECK(pattern BETWEEN 0 AND 3)
    ) STRICT;",
    )
    .map_err(|error| error.to_string())
}

/// Version 29. A legacy range playlist has no additional sequencing settings.
pub(super) fn bpm_sequence_schema(db: &Connection) -> Result<(), String> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS smart_playlist_bpm_sequences(
        playlist_id INTEGER PRIMARY KEY REFERENCES smart_playlists(id) ON DELETE CASCADE,
        max_step INTEGER NOT NULL CHECK(max_step BETWEEN 1 AND 200)
    ) STRICT;",
    )
    .map_err(|error| error.to_string())
}
type TryPending<T> = Result<Option<Receiver<Result<T, String>>>, String>;
type Pending<T> = Result<Receiver<Result<T, String>>, String>;
type StoreResult<T> = Result<T, Box<dyn std::error::Error>>;

pub(super) enum Request {
    BackupLocal(Reply<()>),
    ImportLocal(LocalImport, Reply<usize>),
    QueueList(Reply<Vec<Summary>>),
    QueueRead(i64, Reply<QueueSet>),
    MixVotes(Vec<i32>, Reply<MixVotes>),
    Preferences(i32, Reply<std::collections::HashMap<i32, bool>>),
    Feedback(Option<Vote>, Reply<(u64, u64)>),
    MixPreferences(Option<MixPreferences>, Reply<MixPreferences>),
    List(Reply<Vec<Summary>>),
    Read(i64, Reply<Saved>),
    Edit(i64, i64, String, Option<String>, bool, Reply<Summary>),
    History(Vec<(i32, std::path::PathBuf)>, Reply<history::History>),
    Save(Draft, Option<(i64, i64)>, Reply<Summary>),
    Delete(i64, i64, Reply<()>),
    Cloud(Box<cloud::Write>, Reply<()>),
}

#[derive(Clone)]
pub(crate) struct SmartPlaylists(SyncSender<Command>);

impl Worker {
    pub(crate) fn smart_playlists(&self) -> SmartPlaylists {
        SmartPlaylists(self.tx.clone())
    }
}

impl SmartPlaylists {
    /// Fetch directional feedback once per planning job, off the UI thread.
    pub(crate) fn mix_votes(&self, ids: Vec<i32>) -> Result<MixVotes, String> {
        self.begin(|reply| Request::MixVotes(ids, reply))?
            .recv_timeout(std::time::Duration::from_secs(3))
            .map_err(|_| "Playlist preferences unavailable".to_string())?
    }

    pub(crate) fn preferences(
        &self,
        source: i32,
    ) -> Result<std::collections::HashMap<i32, bool>, String> {
        self.begin(|tx| Request::Preferences(source, tx))?
            .recv_timeout(std::time::Duration::from_secs(3))
            .map_err(|_| "Playlist preferences unavailable".to_string())?
    }
    pub(crate) fn begin_feedback(&self, vote: Option<Vote>) -> Pending<(u64, u64)> {
        self.begin(|reply| Request::Feedback(vote, reply))
    }

    /// Load the library's Automix defaults or save the explicit selection.
    pub(crate) fn begin_mix_preferences(
        &self,
        save: Option<MixPreferences>,
    ) -> Pending<MixPreferences> {
        self.begin(|reply| Request::MixPreferences(save, reply))
    }

    fn begin<T>(&self, request: impl FnOnce(Reply<T>) -> Request) -> Pending<T> {
        self.try_begin(request)?
            .ok_or_else(|| "sending on a full channel".into())
    }

    // Only the queue browser retries reads. Never retry a submitted write.
    fn try_begin<T>(&self, request: impl FnOnce(Reply<T>) -> Request) -> TryPending<T> {
        let (reply, result) = mpsc::channel();
        match self.0.try_send(Command::SmartPlaylist(request(reply))) {
            Ok(()) => Ok(Some(result)),
            Err(mpsc::TrySendError::Full(_)) => Ok(None),
            Err(error) => Err(error.to_string()),
        }
    }

    pub(crate) fn try_queue_list(&self) -> TryPending<Vec<Summary>> {
        self.try_begin(Request::QueueList)
    }

    pub(crate) fn try_queue_read(&self, id: i64) -> TryPending<QueueSet> {
        self.try_begin(|reply| Request::QueueRead(id, reply))
    }

    pub(crate) fn try_local_backup(&self) -> TryPending<()> {
        self.try_begin(Request::BackupLocal)
    }

    pub(crate) fn try_import_sets(&self, sets: &mut LocalImport) -> TryPending<usize> {
        let (reply, result) = mpsc::channel();
        match self.0.try_send(Command::SmartPlaylist(Request::ImportLocal(
            std::mem::take(sets),
            reply,
        ))) {
            Ok(()) => Ok(Some(result)),
            Err(mpsc::TrySendError::Full(Command::SmartPlaylist(Request::ImportLocal(
                original,
                _,
            )))) => {
                *sets = original;
                Ok(None)
            }
            Err(error) => Err(error.to_string()),
        }
    }

    pub(crate) fn begin_list(&self) -> Pending<Vec<Summary>> {
        self.begin(Request::List)
    }

    pub(crate) fn begin_read(&self, id: i64) -> Pending<Saved> {
        self.begin(|reply| Request::Read(id, reply))
    }

    pub(crate) fn begin_edit(
        &self,
        id: i64,
        revision: i64,
        name: String,
        description: Option<String>,
        refresh: bool,
    ) -> Pending<Summary> {
        self.begin(|reply| Request::Edit(id, revision, name, description, refresh, reply))
    }

    /// Optional evidence for a new preview. Only called on the planning worker.
    pub(crate) fn past_transitions(&self, entries: &[Entry]) -> history::History {
        let tracks = entries
            .iter()
            .map(|e| (e.track_id, e.path.clone()))
            .collect();
        self.begin(|reply| Request::History(tracks, reply))
            .ok()
            .and_then(|rx| rx.recv_timeout(std::time::Duration::from_millis(500)).ok())
            .and_then(Result::ok)
            .unwrap_or_default()
    }

    /// Delete the specific revision the user confirmed.
    pub(crate) fn begin_delete(&self, id: i64, revision: i64) -> Pending<()> {
        self.begin(|reply| Request::Delete(id, revision, reply))
    }

    /// Replace requires the ID and revision the user opened.
    pub(crate) fn begin_save(&self, draft: Draft, replace: Option<(i64, i64)>) -> Pending<Summary> {
        self.begin(|reply| Request::Save(draft, replace, reply))
    }
}

impl Request {
    pub(super) fn run(self, store: &mut Store) {
        match self {
            Self::MixVotes(ids, reply) => {
                let _ = reply.send(feedback::mix_votes(&store.connection, &ids));
            }
            Self::Preferences(source, reply) => {
                let result = store
                    .connection
                    .prepare(
                        "SELECT target_id,accepted FROM smart_playlist_feedback WHERE source_id=?",
                    )
                    .and_then(|mut stmt| {
                        let rows = stmt.query_map([source], |r| Ok((r.get(0)?, r.get(1)?)))?;
                        rows.collect::<rusqlite::Result<std::collections::HashMap<i32, bool>>>()
                    });
                let _ = reply.send(result.map_err(|e| e.to_string()));
            }
            Self::Feedback(vote, reply) => {
                let result = if let Some(vote) = vote {
                    let result = feedback::save(&mut store.connection, vote);
                    if result.is_ok() {
                        store.backup_pending = true;
                    }
                    result
                } else {
                    feedback::totals(&store.connection)
                };
                let _ = reply.send(result.map_err(|e| e.to_string()));
            }
            Self::MixPreferences(save, reply) => {
                let result = mix_preferences::access(&mut store.connection, save);
                if save.is_some() && result.is_ok() {
                    store.backup_pending = true;
                }
                let _ = reply.send(result.map_err(|e| e.to_string()));
            }
            Self::BackupLocal(reply) => {
                let _ = reply.send(local_sets::backup(store));
            }
            Self::ImportLocal(sets, reply) => {
                let result = local_sets::save_sets(&mut store.connection, &sets);
                if matches!(result, Ok(n) if n>0) {
                    store.backup_pending = true;
                }
                let _ = reply.send(result.map_err(|e| e.to_string()));
            }
            Self::QueueList(reply) => {
                let _ =
                    reply.send(local_sets::list_sets(&store.connection).map_err(|e| e.to_string()));
            }
            Self::QueueRead(id, reply) => {
                let _ = reply.send(
                    local_sets::read_set(&mut store.connection, id).map_err(|e| e.to_string()),
                );
            }
            Self::List(reply) => {
                let _ = reply.send(list(&store.connection).map_err(|e| e.to_string()));
            }
            Self::Read(id, reply) => {
                let _ = reply.send(read(&mut store.connection, id).map_err(|e| e.to_string()));
            }
            Self::History(tracks, reply) => {
                let result = history::for_entries(&store.connection, &tracks);
                let _ = reply.send(result.map_err(|e| e.to_string()));
            }
            Self::Edit(id, revision, name, description, refresh, reply) => {
                let result = edit(
                    &mut store.connection,
                    id,
                    revision,
                    &name,
                    description.as_deref(),
                    refresh,
                );
                if result.is_ok() {
                    store.backup_pending = true;
                }
                let _ = reply.send(result.map_err(|e| e.to_string()));
            }
            Self::Cloud(write, reply) => {
                let result = write.commit(&mut store.connection);
                if result.is_ok() {
                    store.backup_pending = true;
                }
                let _ = reply.send(result.map_err(|e| e.to_string()));
            }
            Self::Delete(id, revision, reply) => {
                let result = delete(&store.connection, id, revision);
                if result.is_ok() {
                    store.backup_pending = true;
                }
                let _ = reply.send(result.map_err(|e| e.to_string()));
            }
            Self::Save(draft, replace, reply) => {
                let result = save(&mut store.connection, draft, replace);
                if result.is_ok() {
                    store.backup_pending = true;
                }
                let _ = reply.send(result.map_err(|e| e.to_string()));
            }
        }
    }
}

const SUMMARY: &str = "SELECT id,revision,name,generated_at,created_at,updated_at,
    (SELECT COUNT(*) FROM smart_playlist_entries e WHERE e.playlist_id=p.id),
    CASE WHEN EXISTS(SELECT 1 FROM smart_playlist_bpm_sequences WHERE playlist_id=p.id) THEN 1
         WHEN EXISTS(SELECT 1 FROM smart_playlist_energy_sequences WHERE playlist_id=p.id) THEN 2
         WHEN EXISTS(SELECT 1 FROM smart_playlist_harmonic_sequences WHERE playlist_id=p.id) THEN 3
         WHEN EXISTS(SELECT 1 FROM smart_playlist_genre_sequences WHERE playlist_id=p.id) THEN 4
         WHEN EXISTS(SELECT 1 FROM smart_playlist_mood_sequences WHERE playlist_id=p.id) THEN 5 ELSE 0 END,
    (SELECT CASE WHEN count(duration_ms)=count(*) THEN sum(duration_ms) END
        FROM smart_playlist_entries e WHERE e.playlist_id=p.id),
    (SELECT avg(bpm) FROM smart_playlist_entries e WHERE e.playlist_id=p.id)
    FROM smart_playlists p";

fn edit(
    db: &mut Connection,
    id: i64,
    revision: i64,
    name: &str,
    description: Option<&str>,
    refresh: bool,
) -> StoreResult<Summary> {
    let name = name.trim();
    if name.is_empty() || name.len() > 128 {
        return Err("Enter a playlist name of 1–128 UTF-8 bytes.".into());
    }
    if description.is_some_and(|s| s.len() > 4096) {
        return Err("Playlist description exceeds 4096 UTF-8 bytes.".into());
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if tx.execute("UPDATE smart_playlists SET name=?1,description=?2,revision=revision+1,updated_at=max(updated_at,unixepoch()) WHERE id=?3 AND revision=?4",
        params![name,description,id,revision])?!=1 {return Err("The saved playlist changed. Reopen it before replacing.".into());}
    Filters::set_refresh(&tx, id, refresh)?;
    cloud::touch(&tx, id, false)?;
    let result = get_summary(&tx, id)?;
    tx.commit()?;
    Ok(result)
}

fn delete(db: &Connection, id: i64, revision: i64) -> StoreResult<()> {
    let removed = db.execute(
        "DELETE FROM smart_playlists WHERE id=?1 AND revision=?2",
        params![id, revision],
    )?;
    if removed != 1 {
        return Err("The playlist changed or was removed. Reopen the playlist list.".into());
    }
    Ok(())
}

fn summary(row: &Row<'_>) -> rusqlite::Result<Summary> {
    Ok(Summary {
        type_icon: ["♫", "↗", "∿", "♬", "≣", "☼"]
            .get(row.get::<_, i64>(7)? as usize)
            .copied()
            .unwrap_or("♫"),
        id: row.get(0)?,
        revision: row.get(1)?,
        name: row.get(2)?,
        generated_at: row.get(3)?,
        created_at: row.get(4)?,
        updated_at: row.get(5)?,
        duration_ms: row.get(8)?,
        mean_bpm: row.get(9)?,
        track_count: {
            let count = row.get::<_, i64>(6)?;
            usize::try_from(count)
                .map_err(|_| rusqlite::Error::IntegralValueOutOfRange(6, count))?
        },
    })
}

fn list(db: &Connection) -> StoreResult<Vec<Summary>> {
    let mut statement = db.prepare(&format!("{SUMMARY} ORDER BY updated_at DESC,id DESC"))?;
    let rows = statement.query_map([], summary)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn get_summary(db: &Connection, id: i64) -> rusqlite::Result<Summary> {
    db.query_row(&format!("{SUMMARY} WHERE id=?1"), [id], summary)
}

fn read(db: &mut Connection, id: i64) -> StoreResult<Saved> {
    let tx = db.transaction()?;
    let (summary, draft) = snapshot(&tx, id)?;
    let history = history::load(&tx, id)?;
    tx.commit()?;
    Ok(Saved {
        summary,
        draft,
        history,
    })
}

/// Read the definition and saved order in the caller's catalog snapshot.
pub(crate) fn snapshot(tx: &Connection, id: i64) -> StoreResult<(Summary, Draft)> {
    let summary = get_summary(tx, id)?;
    let mut draft = tx.query_row(
        "SELECT description,source_crate_id,min_bpm,max_bpm,track_limit,max_step,pattern,
                (h.playlist_id IS NOT NULL)+2*(g.playlist_id IS NOT NULL)+4*(m.playlist_id IS NOT NULL),COALESCE(f.min_stars,0)
         FROM smart_playlists p LEFT JOIN smart_playlist_bpm_sequences s ON p.id=s.playlist_id
         LEFT JOIN smart_playlist_energy_sequences e ON p.id=e.playlist_id
         LEFT JOIN smart_playlist_harmonic_sequences h ON p.id=h.playlist_id
         LEFT JOIN smart_playlist_genre_sequences g ON p.id=g.playlist_id
         LEFT JOIN smart_playlist_rating_filters f ON p.id=f.playlist_id
         LEFT JOIN smart_playlist_mood_sequences m ON p.id=m.playlist_id WHERE p.id=?1",
        [id],
        |r| {
            Ok(Draft {
                name: summary.name.clone(),
                generated_at: summary.generated_at,
                description: r.get(0)?,
                source_crate_id: r.get(1)?,
                min_bpm: r.get(2)?,
                max_bpm: r.get(3)?,
                limit: r.get(4)?,
                min_stars: r.get(8)?,
                filters: Filters::default(),
                sequence: match (r.get(5)?, r.get(6)?, r.get::<_,i32>(7)?) {
                    (None,None,0) => Sequence::MixPrep,
                    (Some(step),None,0) => Sequence::Bpm(step),
                    (None,Some(v),0) => Sequence::Energy(RequestedEnergyFlow::from_code(v)
                        .ok_or(rusqlite::Error::IntegralValueOutOfRange(6,i64::from(v)))?),
                    (None,None,1) => Sequence::Harmonic,
                    (None,None,2) => Sequence::Genre,
                    (None,None,4) => Sequence::Mood,
                    _ => return Err(rusqlite::Error::InvalidQuery),
                },
                entries: Vec::new(),
            })
        },
    )?;
    draft.filters = Filters::read(tx, id)?;
    {
        let mut statement = tx.prepare(
            "SELECT track_id,live_track_id,title,duration_ms,bpm,energy,original_path,
                    d.musical_key,d.artist,d.genre,d.rating_percent,d.moods FROM smart_playlist_entries e
             LEFT JOIN smart_playlist_entry_details d USING(playlist_id,position)
             WHERE e.playlist_id=?1 ORDER BY e.position",
        )?;
        let rows = statement.query_map([id], |r| {
            Ok(Entry {
                track_id: r.get(0)?,
                live_track_id: r.get(1)?,
                title: r.get(2)?,
                duration_ms: r
                    .get::<_, Option<i64>>(3)?
                    .and_then(|value| u64::try_from(value).ok()),
                bpm: r.get(4)?,
                energy: r.get(5)?,
                path: r.get::<_, String>(6)?.into(),
                key: r.get(7)?,
                generated_genre: None,
                generated_moods: None,
                details: match r.get::<_, Option<String>>(8)? {
                    Some(artist) => Some(EntryDetails {
                        moods: r.get(11)?,
                        artist,
                        genre: r.get(9)?,
                        rating_percent: r.get(10)?,
                    }),
                    None => None,
                },
            })
        })?;
        draft.entries = rows.collect::<rusqlite::Result<_>>()?;
    }
    if draft.entries.is_empty() || draft.entries.len() > draft.limit as usize {
        return Err("Invalid stored playlist length.".into());
    }
    Ok((summary, draft))
}

fn save(db: &mut Connection, draft: Draft, replace: Option<(i64, i64)>) -> StoreResult<Summary> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let summary = save_snapshot(&tx, draft, replace, false)?;
    cloud::touch(&tx, summary.id, replace.is_none())?;
    tx.commit()?;
    Ok(summary)
}

fn save_snapshot(
    tx: &rusqlite::Transaction<'_>,
    draft: Draft,
    replace: Option<(i64, i64)>,
    imported: bool,
) -> StoreResult<Summary> {
    let name = draft.name.trim();
    if name.is_empty() || name.len() > 128 {
        return Err("Enter a playlist name of 1–128 UTF-8 bytes.".into());
    }
    if draft.description.as_ref().is_some_and(|s| s.len() > 4096) {
        return Err("Playlist description exceeds 4096 UTF-8 bytes.".into());
    }
    if !(1..=200).contains(&draft.limit)
        || draft.min_stars > 5
        || !draft.filters.valid()
        || draft.entries.is_empty()
        || draft.entries.len() > draft.limit as usize
        || !(40..=240).contains(&draft.min_bpm)
        || !(draft.min_bpm..=240).contains(&draft.max_bpm)
    {
        return Err("Invalid playlist criteria or selection length.".into());
    }
    if let Sequence::Bpm(step) = draft.sequence {
        if !(1..=200).contains(&step)
            || draft
                .entries
                .windows(2)
                .any(|pair| !(0.0..=f64::from(step)).contains(&(pair[1].bpm - pair[0].bpm)))
        {
            return Err("Invalid BPM progression.".into());
        }
    }
    if let Sequence::Energy(flow) = draft.sequence {
        if !flow.accepts(draft.entries.iter().map(|e| e.energy)) {
            return Err("Invalid energy flow.".into());
        }
    }
    if draft.filters.max_minutes > 0 {
        let total = draft
            .entries
            .iter()
            .try_fold(0_u64, |sum, e| sum.checked_add(e.duration_ms?));
        if total.is_none_or(|v| v > u64::from(draft.filters.max_minutes) * 60_000) {
            return Err("Invalid playlist criteria or selection length.".into());
        }
    }
    if draft.sequence == Sequence::Harmonic || draft.filters.match_keys {
        let mut previous: Option<CamelotKey> = None;
        for entry in &draft.entries {
            let key = entry
                .key
                .as_deref()
                .and_then(CamelotKey::parse)
                .ok_or("Invalid harmonic sequence.")?;
            if previous.is_some_and(|p| !p.harmonic_mix_with(key)) {
                return Err("Invalid harmonic sequence.".into());
            }
            previous = Some(key);
        }
    }
    let source_exists: bool = tx.query_row(
        "SELECT ?1=0 OR EXISTS(SELECT 1 FROM crates WHERE id=?1)",
        [draft.source_crate_id],
        |r| r.get(0),
    )?;
    if !source_exists {
        return Err("The source crate is no longer available. Generate a fresh preview.".into());
    }
    let id = if let Some((id, revision)) = replace {
        let changed = tx.execute(
            "UPDATE smart_playlists SET name=?1,description=?2,source_crate_id=?3,min_bpm=?4,
             max_bpm=?5,track_limit=?6,generated_at=?7,revision=revision+1,updated_at=max(updated_at,unixepoch())
             WHERE id=?8 AND revision=?9",
            params![name,draft.description,draft.source_crate_id,draft.min_bpm,draft.max_bpm,draft.limit,draft.generated_at,id,revision],
        )?;
        if changed != 1 {
            return Err("The saved playlist changed. Reopen it before replacing.".into());
        }
        tx.execute(
            "DELETE FROM smart_playlist_entries WHERE playlist_id=?1",
            [id],
        )?;
        id
    } else {
        capacity::allow_creation(tx)?;
        tx.execute(
            "INSERT INTO smart_playlists(name,description,source_crate_id,min_bpm,max_bpm,track_limit,generated_at)
             VALUES(?1,?2,?3,?4,?5,?6,?7)",
            params![name,draft.description,draft.source_crate_id,draft.min_bpm,draft.max_bpm,draft.limit,draft.generated_at],
        )?;
        tx.last_insert_rowid()
    };
    draft.filters.write(tx, id)?;
    if draft.min_stars > 0 {
        tx.execute(
            "INSERT INTO smart_playlist_rating_filters(playlist_id,min_stars) VALUES(?1,?2)
            ON CONFLICT(playlist_id) DO UPDATE SET min_stars=excluded.min_stars",
            params![id, draft.min_stars],
        )?;
    } else if replace.is_some() {
        tx.execute(
            "DELETE FROM smart_playlist_rating_filters WHERE playlist_id=?1",
            [id],
        )?;
    }
    if draft.sequence == Sequence::Genre {
        tx.execute("INSERT INTO smart_playlist_genre_sequences(playlist_id) VALUES(?1) ON CONFLICT DO NOTHING",[id])?;
    } else if replace.is_some() {
        tx.execute(
            "DELETE FROM smart_playlist_genre_sequences WHERE playlist_id=?1",
            [id],
        )?;
    }
    if draft.sequence == Sequence::Mood {
        tx.execute("INSERT INTO smart_playlist_mood_sequences(playlist_id) VALUES(?1) ON CONFLICT DO NOTHING",[id])?;
    } else if replace.is_some() {
        tx.execute(
            "DELETE FROM smart_playlist_mood_sequences WHERE playlist_id=?1",
            [id],
        )?;
    }
    if draft.sequence == Sequence::Harmonic {
        tx.execute("INSERT INTO smart_playlist_harmonic_sequences(playlist_id) VALUES(?1) ON CONFLICT DO NOTHING",[id])?;
    } else if replace.is_some() {
        tx.execute(
            "DELETE FROM smart_playlist_harmonic_sequences WHERE playlist_id=?1",
            [id],
        )?;
    }
    if let Sequence::Energy(flow) = draft.sequence {
        tx.execute(
            "INSERT INTO smart_playlist_energy_sequences(playlist_id,pattern) VALUES(?1,?2)
                    ON CONFLICT(playlist_id) DO UPDATE SET pattern=excluded.pattern",
            params![id, flow.code()],
        )?;
    } else if replace.is_some() {
        tx.execute(
            "DELETE FROM smart_playlist_energy_sequences WHERE playlist_id=?1",
            [id],
        )?;
    }
    if let Sequence::Bpm(step) = draft.sequence {
        tx.execute(
            "INSERT INTO smart_playlist_bpm_sequences(playlist_id,max_step) VALUES(?1,?2)
                    ON CONFLICT(playlist_id) DO UPDATE SET max_step=excluded.max_step",
            params![id, step],
        )?;
    } else if replace.is_some() {
        tx.execute(
            "DELETE FROM smart_playlist_bpm_sequences WHERE playlist_id=?1",
            [id],
        )?;
    }
    {
        let mut insert = tx.prepare(
            "INSERT INTO smart_playlist_entries
            (playlist_id,position,track_id,live_track_id,title,duration_ms,bpm,energy,original_path)
            SELECT ?1,?2,id,id,?4,?5,?6,?7,path FROM tracks WHERE id=?3 AND path=?8",
        )?;
        let mut insert_details = tx.prepare(
            "INSERT INTO smart_playlist_entry_details
            (playlist_id,position,artist,genre,musical_key,rating_percent,moods)
            SELECT ?1,?2,COALESCE(m.artist,''),COALESCE(m.genre,''),?3,m.rating_percent,m.moods
            FROM tracks t LEFT JOIN track_metadata m ON m.track_id=t.id WHERE t.id=?4 AND t.path=?5
            AND (?6 IS NULL OR m.genre=?6) AND (?7 IS NULL OR m.moods=?7)
            AND (?8=0 OR m.rating_percent >= ?8 * 20)
            AND (?9=0 OR (m.duration_exact=1 AND m.duration_ms=?10))
            AND (?11=0 OR NOT EXISTS(SELECT 1 FROM track_history hist WHERE hist.track_id=t.id AND hist.last_played_ms>=unixepoch()*1000-?11*86400000))",
        )?;
        let mut previous_genre = String::new();
        let mut groups = std::collections::BTreeSet::new();
        for (position, entry) in draft.entries.iter().enumerate() {
            if entry.live_track_id != Some(entry.track_id)
                || !(f64::from(draft.min_bpm)..=f64::from(draft.max_bpm)).contains(&entry.bpm)
                || entry
                    .energy
                    .is_some_and(|energy| !(0.0..=1.0).contains(&energy))
            {
                return Err(
                    "The playlist contains an invalid entry. Generate a fresh preview.".into(),
                );
            }
            let path = entry
                .path
                .to_str()
                .ok_or("Library path is not valid UTF-8")?;
            let inserted = insert.execute(params![
                id,
                position as i64,
                entry.track_id,
                entry.title,
                entry.duration_ms.map(|value| value as i64),
                entry.bpm,
                entry.energy,
                path
            ])?;
            if inserted != 1 {
                return Err("A playlist track has changed. Generate a fresh preview.".into());
            }
            let expected_genre = if draft.sequence == Sequence::Genre {
                let raw = entry
                    .generated_genre
                    .as_deref()
                    .or_else(|| entry.details.as_ref().map(|d| d.genre.as_str()))
                    .unwrap_or("");
                let genre = raw.trim().to_lowercase();
                if genre.is_empty() || (genre != previous_genre && !groups.insert(genre.clone())) {
                    return Err("Invalid genre sequence.".into());
                }
                previous_genre = genre;
                Some(raw)
            } else {
                None
            };
            let expected_genre = if draft.filters.genres.is_empty() {
                expected_genre
            } else {
                let raw = entry
                    .generated_genre
                    .as_deref()
                    .or_else(|| entry.details.as_ref().map(|d| d.genre.as_str()))
                    .unwrap_or("");
                if !draft.filters.genres.contains(&raw.trim().to_lowercase()) {
                    return Err("A playlist track has changed. Generate a fresh preview.".into());
                }
                Some(raw)
            };
            let expected_moods = if draft.sequence == Sequence::Mood {
                let raw = entry
                    .generated_moods
                    .as_deref()
                    .or_else(|| entry.details.as_ref()?.moods.as_deref())
                    .unwrap_or("");
                let signature =
                    drdjpro_ui_spike::preparation::smart_playlist::mood_labels(raw).join(";");
                if signature.is_empty()
                    || (signature != previous_genre && !groups.insert(signature.clone()))
                {
                    return Err("Invalid mood sequence.".into());
                }
                previous_genre = signature;
                Some(raw)
            } else {
                None
            };
            if imported {
                // This is the original saved selection. Local play history and
                // ratings participate only in a subsequent regeneration.
                let details = entry.details.as_ref().ok_or("Missing playlist details")?;
                tx.execute(
                    "INSERT INTO smart_playlist_entry_details
                     (playlist_id,position,artist,genre,musical_key,rating_percent,moods)
                     VALUES(?,?,?,?,?,?,?)",
                    params![
                        id,
                        position as i64,
                        details.artist,
                        details.genre,
                        entry.key,
                        details.rating_percent,
                        details.moods
                    ],
                )?;
                continue;
            }
            if insert_details.execute(params![
                id,
                position as i64,
                entry.key,
                entry.track_id,
                path,
                expected_genre,
                expected_moods,
                draft.min_stars,
                draft.filters.max_minutes,
                entry.duration_ms.map(|value| value as i64),
                draft.filters.recent_days
            ])? != 1
            {
                return Err("A playlist track has changed. Generate a fresh preview.".into());
            }
        }
    }
    Ok(get_summary(tx, id)?)
}
