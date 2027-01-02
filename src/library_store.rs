//! SQLite catalog storage. The worker owns every database/file operation.
pub(crate) mod auto_cues;
mod chords;
pub(crate) mod cloud_clock;
pub(crate) mod cloud_settings;
mod cloud_tracks;
pub(crate) mod crate_order;
mod cue_trim;
mod gigs;
pub(crate) mod hooks;
mod local_keys;
pub(crate) mod phrase_guide;
pub(crate) mod portable;
mod prepare_grid;
mod prepare_tags;
mod sampler_patterns;
pub(crate) mod smart_playlists;
mod stem_mode;
pub(crate) mod stem_pages;
use crate::audio_devices::StemMode;
pub(crate) mod track_structure;
use crate::library::{self, Catalog, Library, SavedTrack};
use crate::output_preferences::{OutputRoute, OutputRoutes, MAX_ROUTES_BYTES};
use crate::preferences::QuantizePreferences;
pub(crate) use chords::ChordConfirmations;
use drdjpro_ui_spike::prepared_stems::{
    CatalogTrack, PackageKey, PackageProof, PreparedStems, StemCatalog, StemIdentity,
};
pub(crate) use local_keys::LocalKeyCache;
use prepare_grid::PrepareGridWrite;
const OUTPUT_ROUTES_QUERY:&str="SELECT CASE WHEN length(CAST(value AS BLOB))<=65536 THEN value ELSE '' END FROM library_meta WHERE key='audio_output_routes_v1'";
const QUANTIZE_PREFS_QUERY: &str = "SELECT CASE WHEN length(CAST(value AS BLOB))<=1024 THEN value ELSE '' END FROM library_meta WHERE key='quantize_preferences_v1'";
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File, OpenOptions},
    io,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, SyncSender},
        Arc, Weak,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
const APPLICATION_ID: i32 = 0x4452444a;
const SCHEMA_VERSION: i32 = 51;

/// Read and upgrade the saved presentation for both desktop startup and cloud capture.
pub(crate) fn read_library_columns(
    db: &Connection,
) -> Result<crate::table_columns::TableColumns, String> {
    let raw: Option<String> = db.query_row(
        "SELECT CASE WHEN length(CAST(value AS BLOB))<=65536 THEN value ELSE '' END FROM library_meta WHERE key='track_columns_v1'",
        [], |row| row.get(0),
    ).optional().map_err(|e| e.to_string())?;
    let Some(raw) = raw else {
        return Ok(Default::default());
    };
    let columns: crate::table_columns::TableColumns =
        serde_json::from_str(&raw).map_err(|e| format!("Invalid saved table columns: {e}"))?;
    columns.upgrade()
}
const DECK_SESSION_QUERY: &str = "SELECT CASE WHEN length(CAST(value AS BLOB))<=256 THEN value ELSE '' END FROM library_meta WHERE key='deck_session_v1'";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct DeckSession {
    pub decks: [Option<i32>; 2],
}
impl DeckSession {
    fn validate(&self) -> Result<(), String> {
        if self
            .decks
            .iter()
            .flatten()
            .any(|id| *id <= 0 || *id == i32::MAX)
        {
            return Err("Invalid saved deck track ID".into());
        }
        Ok(())
    }
}
fn startup_selection(
    connection: &Connection,
) -> Result<crate::audio_devices::StartupSelection, String> {
    let raw:Option<String>=connection.query_row("SELECT CASE WHEN length(CAST(value AS BLOB))<=4096 THEN value ELSE '' END FROM library_meta WHERE key='startup_audio_device_v1'",[],|r|r.get(0)).optional().map_err(|e|e.to_string())?;
    let selection = raw
        .map(|raw| {
            serde_json::from_str::<crate::audio_devices::StartupSelection>(&raw)
                .map_err(|e| e.to_string())
        })
        .transpose()?
        .unwrap_or_default();
    selection.validate()?;
    Ok(selection)
}
pub fn read_startup_audio(path: &Path) -> Result<crate::audio_devices::StartupSelection, String> {
    match fs::metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Default::default()),
        Err(error) => return Err(error.to_string()),
        Ok(_) => (),
    }
    let connection = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| e.to_string())?;
    connection
        .busy_timeout(Duration::from_millis(200))
        .map_err(|e| e.to_string())?;
    connection
        .pragma_update(None, "trusted_schema", false)
        .map_err(|e| e.to_string())?;
    let app: i32 = connection
        .pragma_query_value(None, "application_id", |r| r.get(0))
        .map_err(|e| e.to_string())?;
    let version: i32 = connection
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .map_err(|e| e.to_string())?;
    if app != APPLICATION_ID || !(1..=SCHEMA_VERSION).contains(&version) {
        return Err("Startup audio preferences require a supported DrDJ library".into());
    }
    startup_selection(&connection)
}
const CHECKPOINT_INTERVAL: Duration = Duration::from_secs(60);
static STAGE_ID: AtomicU64 = AtomicU64::new(0);

pub fn default_path() -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os("DRDJ_LIBRARY_PATH") {
        let path = PathBuf::from(path);
        return if path.is_absolute() {
            Ok(path)
        } else {
            Err("DRDJ_LIBRARY_PATH must be absolute".into())
        };
    }
    #[cfg(windows)]
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    #[cfg(target_os = "macos")]
    let base =
        std::env::var_os("HOME").map(|p| PathBuf::from(p).join("Library/Application Support"));
    #[cfg(all(not(windows), not(target_os = "macos")))]
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".local/share")));
    base.filter(|p| p.is_absolute())
        .map(|p| p.join("DrDJPro/library.sqlite3"))
        .ok_or_else(|| "No absolute user data directory available".into())
}
pub(crate) fn side_path(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}
fn paths(requested: &Path) -> Result<(PathBuf, PathBuf), String> {
    if !requested.is_absolute() {
        return Err("Library path must be absolute".into());
    }
    if requested
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("json"))
    {
        Ok((requested.with_extension("sqlite3"), requested.to_owned()))
    } else {
        Ok((requested.to_owned(), requested.with_extension("json")))
    }
}
fn lock(path: &Path) -> Result<File, String> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(side_path(path, ".lock"))
        .map_err(|e| e.to_string())?;
    file.try_lock()
        .map_err(|e| format!("Library is in use or cannot be locked: {e}"))?;
    Ok(file)
}
fn connect(path: &Path, create: bool) -> Result<Connection, String> {
    let mut flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    if create {
        flags |= OpenFlags::SQLITE_OPEN_CREATE;
    }
    let connection = Connection::open_with_flags(path, flags).map_err(|e| e.to_string())?;
    connection
        .busy_timeout(Duration::from_millis(200))
        .map_err(|e| e.to_string())?;
    connection
        .pragma_update(None, "trusted_schema", false)
        .map_err(|e| e.to_string())?;
    Ok(connection)
}
#[derive(Debug)]
enum InspectError {
    Preserve(String),
    Damaged(String),
}
impl From<rusqlite::Error> for InspectError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Damaged(error.to_string())
    }
}
fn inspect(connection: &Connection) -> Result<Option<Catalog>, InspectError> {
    let app: i32 = connection.pragma_query_value(None, "application_id", |r| r.get(0))?;
    let version: i32 = connection.pragma_query_value(None, "user_version", |r| r.get(0))?;
    if app == 0 && version == 0 {
        let count: i64 = connection.query_row(
            "SELECT count(*) FROM sqlite_schema WHERE name NOT LIKE 'sqlite_%'",
            [],
            |r| r.get(0),
        )?;
        if count == 0 {
            return Ok(None);
        }
    }
    if app != APPLICATION_ID {
        return Err(InspectError::Preserve(
            "Not a DrDJ library database; original preserved".into(),
        ));
    }
    if !(1..=SCHEMA_VERSION).contains(&version) {
        return Err(InspectError::Preserve(format!(
            "Unsupported SQLite library version {version}; original preserved"
        )));
    }
    let check: String = connection.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
    if check != "ok" {
        return Err(InspectError::Damaged(check));
    }
    let sql = if version == 1 {
        "SELECT id,path,path_key,'','','',NULL,0,NULL,0 FROM tracks ORDER BY id LIMIT ?1"
    } else if version >= 48 {
        "SELECT t.id,t.path,t.path_key,COALESCE(m.title,''),COALESCE(m.artist,''),COALESCE(m.album,''),m.duration_ms,COALESCE(m.scanned,0),m.error,COALESCE(m.duration_exact,0),COALESCE(m.prefer_imported_tags,0),m.confirmed_key,m.dj_energy,COALESCE(m.genre,''),COALESCE(m.year,''),COALESCE(m.comments,''),COALESCE(m.manual_fields,0) | (COALESCE(m.moods_manual,0)<<6),m.rating_percent,COALESCE(m.moods,''),NULLIF(m.track_color_rgb,-1),COALESCE(m.rating_manual,0),m.added_ms FROM tracks t LEFT JOIN track_metadata m ON m.track_id=t.id ORDER BY t.id LIMIT ?1"
    } else if version >= 39 {
        "SELECT t.id,t.path,t.path_key,COALESCE(m.title,''),COALESCE(m.artist,''),COALESCE(m.album,''),m.duration_ms,COALESCE(m.scanned,0),m.error,COALESCE(m.duration_exact,0),COALESCE(m.prefer_imported_tags,0),m.confirmed_key,m.dj_energy,COALESCE(m.genre,''),COALESCE(m.year,''),COALESCE(m.comments,''),COALESCE(m.manual_fields,0) | (COALESCE(m.moods_manual,0)<<6),m.rating_percent,COALESCE(m.moods,''),NULLIF(m.track_color_rgb,-1),COALESCE(m.rating_manual,0) FROM tracks t LEFT JOIN track_metadata m ON m.track_id=t.id ORDER BY t.id LIMIT ?1"
    } else if version >= 38 {
        "SELECT t.id,t.path,t.path_key,COALESCE(m.title,''),COALESCE(m.artist,''),COALESCE(m.album,''),m.duration_ms,COALESCE(m.scanned,0),m.error,COALESCE(m.duration_exact,0),COALESCE(m.prefer_imported_tags,0),m.confirmed_key,m.dj_energy,COALESCE(m.genre,''),COALESCE(m.year,''),COALESCE(m.comments,''),COALESCE(m.manual_fields,0) | (COALESCE(m.moods_manual,0)<<6),m.rating_percent,COALESCE(m.moods,''),NULLIF(m.track_color_rgb,-1) FROM tracks t LEFT JOIN track_metadata m ON m.track_id=t.id ORDER BY t.id LIMIT ?1"
    } else if version >= 35 {
        "SELECT t.id,t.path,t.path_key,COALESCE(m.title,''),COALESCE(m.artist,''),COALESCE(m.album,''),m.duration_ms,COALESCE(m.scanned,0),m.error,COALESCE(m.duration_exact,0),COALESCE(m.prefer_imported_tags,0),m.confirmed_key,m.dj_energy,COALESCE(m.genre,''),COALESCE(m.year,''),COALESCE(m.comments,''),COALESCE(m.manual_fields,0) | (COALESCE(m.moods_manual,0)<<6),m.rating_percent,COALESCE(m.moods,'') FROM tracks t LEFT JOIN track_metadata m ON m.track_id=t.id ORDER BY t.id LIMIT ?1"
    } else if version >= 30 {
        "SELECT t.id,t.path,t.path_key,COALESCE(m.title,''),COALESCE(m.artist,''),COALESCE(m.album,''),m.duration_ms,COALESCE(m.scanned,0),m.error,COALESCE(m.duration_exact,0),COALESCE(m.prefer_imported_tags,0),m.confirmed_key,m.dj_energy,COALESCE(m.genre,''),COALESCE(m.year,''),COALESCE(m.comments,''),COALESCE(m.manual_fields,0),m.rating_percent FROM tracks t LEFT JOIN track_metadata m ON m.track_id=t.id ORDER BY t.id LIMIT ?1"
    } else if version >= 28 {
        "SELECT t.id,t.path,t.path_key,COALESCE(m.title,''),COALESCE(m.artist,''),COALESCE(m.album,''),m.duration_ms,COALESCE(m.scanned,0),m.error,COALESCE(m.duration_exact,0),COALESCE(m.prefer_imported_tags,0),m.confirmed_key,m.dj_energy,COALESCE(m.genre,''),COALESCE(m.year,''),COALESCE(m.comments,''),COALESCE(m.manual_fields,0) FROM tracks t LEFT JOIN track_metadata m ON m.track_id=t.id ORDER BY t.id LIMIT ?1"
    } else if version >= 20 {
        "SELECT t.id,t.path,t.path_key,COALESCE(m.title,''),COALESCE(m.artist,''),COALESCE(m.album,''),m.duration_ms,COALESCE(m.scanned,0),m.error,COALESCE(m.duration_exact,0),COALESCE(m.prefer_imported_tags,0),m.confirmed_key,m.dj_energy FROM tracks t LEFT JOIN track_metadata m ON m.track_id=t.id ORDER BY t.id LIMIT ?1"
    } else if version >= 18 {
        "SELECT t.id,t.path,t.path_key,COALESCE(m.title,''),COALESCE(m.artist,''),COALESCE(m.album,''),m.duration_ms,COALESCE(m.scanned,0),m.error,COALESCE(m.duration_exact,0),COALESCE(m.prefer_imported_tags,0) FROM tracks t LEFT JOIN track_metadata m ON m.track_id=t.id ORDER BY t.id LIMIT ?1"
    } else {
        "SELECT t.id,t.path,t.path_key,COALESCE(m.title,''),COALESCE(m.artist,''),COALESCE(m.album,''),m.duration_ms,COALESCE(m.scanned,0),m.error,COALESCE(m.duration_exact,0) FROM tracks t LEFT JOIN track_metadata m ON m.track_id=t.id ORDER BY t.id LIMIT ?1"
    };
    let mut stmt = connection.prepare(sql)?;
    let mut rows = stmt.query([library::MAX_TRACKS as i64 + 1])?;
    let mut tracks = Vec::new();
    while let Some(row) = rows.next()? {
        let path = PathBuf::from(row.get::<_, String>(1)?);
        if row.get::<_, String>(2)? != library::identity(&path).to_string_lossy() {
            return Err(InspectError::Damaged(
                "Invalid library path identity".into(),
            ));
        }
        tracks.push(SavedTrack {
            hot_cues: Default::default(),
            saved_loops: Default::default(),
            grid: None,
            id: row.get(0)?,
            path,
            metadata: crate::track_metadata::TrackMetadata {
                remote: None,
                remote_beats: None,
                music_labels: if version >= 20 {
                    let key = row.get::<_, Option<String>>(11)?;
                    crate::track_metadata::MusicLabels::from_stored(key.as_deref(), row.get(12)?)
                        .map_err(InspectError::Damaged)?
                } else {
                    Default::default()
                },
                prefer_imported_tags: version >= 18 && row.get(10)?,
                analysis: None,
                title: row.get(3)?,
                artist: row.get(4)?,
                album: row.get(5)?,
                genre: if version >= 28 {
                    row.get(13)?
                } else {
                    String::new()
                },
                moods: if version >= 35 {
                    row.get(18)?
                } else {
                    String::new()
                },
                year: if version >= 28 {
                    row.get(14)?
                } else {
                    String::new()
                },
                comments: if version >= 28 {
                    row.get(15)?
                } else {
                    String::new()
                },
                manual_fields: if version >= 28 { row.get(16)? } else { 0 },
                rating_percent: if version >= 30 { row.get(17)? } else { None },
                rating_manual: version >= 39 && row.get(20)?,
                added_ms: if version >= 48 { row.get(21)? } else { None },
                color_rgb: if version >= 38 { row.get(19)? } else { None },
                duration_ms: row
                    .get::<_, Option<i64>>(6)?
                    .map(u64::try_from)
                    .transpose()
                    .map_err(|_| InspectError::Damaged("Negative metadata duration".into()))?,
                scanned: row.get(7)?,
                error: row.get(8)?,
                duration_exact: row.get(9)?,
            },
        });
    }
    if version >= 16 {
        let indices: HashMap<_, _> = tracks.iter().enumerate().map(|(i, t)| (t.id, i)).collect();
        cloud_tracks::read(connection, &mut tracks, &indices)?;
        let select = if version >= 33 {
            "SELECT track_id,CASE WHEN length(CAST(result AS BLOB))<=65536 THEN result ELSE '' END,
                CASE WHEN length(detected_beats)>43203 THEN x'' ELSE detected_beats END FROM track_analysis LIMIT ?1"
        } else {
            "SELECT track_id,CASE WHEN length(CAST(result AS BLOB))<=65536 THEN result ELSE '' END,NULL FROM track_analysis LIMIT ?1"
        };
        let mut statement = connection.prepare(select)?;
        let mut rows = statement.query([library::MAX_TRACKS as i64 + 1])?;
        let mut count = 0;
        while let Some(row) = rows.next()? {
            count += 1;
            if count > library::MAX_TRACKS {
                return Err(InspectError::Damaged("Too many track analyses".into()));
            }
            let index = *indices
                .get(&row.get::<_, i32>(0)?)
                .ok_or_else(|| InspectError::Damaged("Orphaned analysis".into()))?;
            let raw: String = row.get(1)?;
            let mut value: crate::audio_analyzer::TrackAnalysisResult =
                serde_json::from_str(&raw).map_err(|e| InspectError::Damaged(e.to_string()))?;
            if let Some(bytes) = row.get::<_, Option<Vec<u8>>>(2)? {
                value.detected_beats = Some(
                    crate::audio_analyzer::beat_events::DetectedBeats::from_bytes(bytes)
                        .map_err(|error| InspectError::Damaged(error.into()))?,
                );
            }
            if !value.validate() || value.file_path != tracks[index].path.to_string_lossy() {
                return Err(InspectError::Damaged("Invalid track analysis".into()));
            }
            tracks[index].metadata.analysis = Some(value);
        }
    }
    if version >= 4 {
        let indices: HashMap<_, _> = tracks.iter().enumerate().map(|(i, t)| (t.id, i)).collect();
        let mut statement = connection.prepare(if version >= 19 {
            "SELECT track_id,bpm,anchor_ns,beats_per_bar,base_meter_denominator,meter_changes,tempo_changes,warp_markers,locked FROM track_grids LIMIT ?1"
        } else if version >= 13 {
            "SELECT track_id,bpm,anchor_ns,beats_per_bar,base_meter_denominator,meter_changes,tempo_changes,warp_markers,0 FROM track_grids LIMIT ?1"
        } else if version >= 12 {
            "SELECT track_id,bpm,anchor_ns,beats_per_bar,base_meter_denominator,meter_changes,tempo_changes,'[]',0 FROM track_grids LIMIT ?1"
        } else if version >= 10 {
            "SELECT track_id,bpm,anchor_ns,beats_per_bar,4,meter_changes,tempo_changes,'[]',0 FROM track_grids LIMIT ?1"
        } else if version >= 8 {
            "SELECT track_id,bpm,anchor_ns,beats_per_bar,4,meter_changes,'[]','[]',0 FROM track_grids LIMIT ?1"
        } else if version >= 7 {
            "SELECT track_id,bpm,anchor_ns,beats_per_bar,4,'[]','[]','[]',0 FROM track_grids LIMIT ?1"
        } else {
            "SELECT track_id,bpm,anchor_ns,4,4,'[]','[]','[]',0 FROM track_grids LIMIT ?1"
        })?;
        let mut rows = statement.query([library::MAX_TRACKS as i64 + 1])?;
        let mut count = 0;
        while let Some(row) = rows.next()? {
            count += 1;
            if count > library::MAX_TRACKS {
                return Err(InspectError::Damaged("Too many saved grids".into()));
            }
            let index = indices
                .get(&row.get::<_, i32>(0)?)
                .ok_or_else(|| InspectError::Damaged("Orphaned track grid".into()))?;
            tracks[*index].grid = Some(read_grid_row(row)?);
        }
    }
    if version >= 5 {
        read_hot_cues(connection, &mut tracks)?;
    }
    if version >= 6 {
        read_saved_loops(connection, &mut tracks)?;
    }
    let history = if version >= 15 {
        read_history(connection, &tracks)?
    } else {
        Vec::new()
    };
    let crates = if version >= 3 {
        read_crates(connection, version)?
    } else {
        Default::default()
    };
    let catalog = Catalog {
        gigs: if version >= 21 {
            gigs::read(connection)?
        } else {
            Default::default()
        },
        prep_queue: if version >= 17 {
            read_prep_queue(connection)?
        } else {
            Vec::new()
        },
        version: 1,
        tracks,
        crates,
        history,
    };
    catalog.validate().map_err(InspectError::Damaged)?;
    Ok(Some(catalog))
}
pub(crate) fn cloud_grid(
    db: &Connection,
    track: i32,
) -> Result<Option<crate::beatgrid::BeatGrid>, String> {
    let mut statement = db.prepare("SELECT track_id,bpm,anchor_ns,beats_per_bar,base_meter_denominator,meter_changes,tempo_changes,warp_markers,locked FROM track_grids WHERE track_id=?")
        .map_err(|e| e.to_string())?;
    let mut rows = statement.query([track]).map_err(|e| e.to_string())?;
    rows.next()
        .map_err(|e| e.to_string())?
        .map(read_grid_row)
        .transpose()
        .map_err(|_| "Cannot read the saved beat grid".into())
}
fn read_grid_row(row: &rusqlite::Row<'_>) -> Result<crate::beatgrid::BeatGrid, InspectError> {
    let anchor = u64::try_from(row.get::<_, i64>(2)?)
        .map_err(|_| InspectError::Damaged("Negative grid anchor".into()))?;
    let mut grid = crate::beatgrid::BeatGrid::new(row.get(1)?, Duration::from_nanos(anchor))
        .and_then(|grid| {
            grid.with_time_signature(
                row.get::<_, u8>(3).map_err(|e| e.to_string())?,
                row.get::<_, u8>(4).map_err(|e| e.to_string())?,
            )
        })
        .map_err(InspectError::Damaged)?;
    let json: String = row.get(5)?;
    if json.len() > 2048 {
        return Err(InspectError::Damaged("Oversized meter map".into()));
    }
    let changes: Vec<crate::beatgrid::MeterChange> =
        serde_json::from_str(&json).map_err(|e| InspectError::Damaged(e.to_string()))?;
    if changes.len() > crate::beatgrid::MAX_METER_CHANGES {
        return Err(InspectError::Damaged("Too many meter changes".into()));
    }
    let mut last = 1;
    for change in changes {
        if change.bar <= last {
            return Err(InspectError::Damaged(
                "Unsorted or duplicate meter changes".into(),
            ));
        }
        last = change.bar;
        grid = grid
            .with_time_signature_change(change.bar, change.beats, change.denominator)
            .map_err(InspectError::Damaged)?;
    }
    let json: String = row.get(6)?;
    if json.len() > 4096 {
        return Err(InspectError::Damaged("Oversized tempo map".into()));
    }
    let changes: Vec<crate::beatgrid::TempoChange> =
        serde_json::from_str(&json).map_err(|e| InspectError::Damaged(e.to_string()))?;
    if changes.len() > crate::beatgrid::MAX_TEMPO_CHANGES {
        return Err(InspectError::Damaged("Too many tempo changes".into()));
    }
    let mut last = 0;
    for change in changes {
        if change.beat <= last {
            return Err(InspectError::Damaged(
                "Unsorted or duplicate tempo changes".into(),
            ));
        }
        last = change.beat;
        grid = grid
            .with_tempo_change(change.beat, change.bpm)
            .map_err(InspectError::Damaged)?;
    }
    let json: String = row.get(7)?;
    if json.len() > 4096 {
        return Err(InspectError::Damaged("Oversized warp-marker map".into()));
    }
    let markers: Vec<crate::beatgrid::WarpMarker> =
        serde_json::from_str(&json).map_err(|e| InspectError::Damaged(e.to_string()))?;
    if markers.len() > crate::beatgrid::MAX_WARP_MARKERS {
        return Err(InspectError::Damaged("Too many warp markers".into()));
    }
    let mut last_beat = 0;
    let mut last_position = anchor;
    for marker in markers {
        if marker.beat <= last_beat || marker.position_ns <= last_position {
            return Err(InspectError::Damaged(
                "Unsorted or duplicate warp markers".into(),
            ));
        }
        last_beat = marker.beat;
        last_position = marker.position_ns;
        grid = grid
            .with_warp_marker(marker.beat, Duration::from_nanos(marker.position_ns))
            .map_err(InspectError::Damaged)?;
    }
    Ok(grid.with_locked(row.get(8)?))
}

fn read_crates(
    connection: &Connection,
    version: i32,
) -> Result<crate::crates::CrateCatalog, InspectError> {
    let value: String = connection.query_row(
        "SELECT value FROM library_meta WHERE key='last_crate_id'",
        [],
        |r| r.get(0),
    )?;
    let mut catalog = crate::crates::CrateCatalog {
        last_id: value
            .parse()
            .map_err(|_| InspectError::Damaged("Invalid crate ID sequence".into()))?,
        entries: Vec::new(),
    };
    let mut stmt = connection.prepare(if version >= 14 {
        "SELECT id,name,name_key,parent_id,smart_query FROM crates ORDER BY id LIMIT ?1"
    } else if version >= 9 {
        "SELECT id,name,name_key,parent_id,NULL FROM crates ORDER BY id LIMIT ?1"
    } else {
        "SELECT id,name,name_key,NULL,NULL FROM crates ORDER BY id LIMIT ?1"
    })?;
    let mut rows = stmt.query([crate::crates::MAX_CRATES as i64 + 1])?;
    let mut indices = HashMap::new();
    while let Some(row) = rows.next()? {
        let id: i32 = row.get(0)?;
        let name: String = row.get(1)?;
        if row.get::<_, String>(2)? != crate::crates::name_key(&name) {
            return Err(InspectError::Damaged("Invalid crate name identity".into()));
        }
        indices.insert(id, catalog.entries.len());
        catalog.entries.push(crate::crates::Crate {
            id,
            name,
            parent_id: row.get(3)?,
            smart_query: row.get(4)?,
            tracks: HashSet::new(),
        });
    }
    let mut stmt = connection.prepare("SELECT crate_id,track_id FROM crate_tracks LIMIT ?1")?;
    let mut rows = stmt.query([crate::crates::MAX_MEMBERSHIPS as i64 + 1])?;
    let mut count = 0;
    while let Some(row) = rows.next()? {
        count += 1;
        if count > crate::crates::MAX_MEMBERSHIPS {
            return Err(InspectError::Damaged(
                "Crate membership limit exceeded".into(),
            ));
        }
        let id: i32 = row.get(0)?;
        let index = indices
            .get(&id)
            .ok_or_else(|| InspectError::Damaged("Orphaned crate membership".into()))?;
        catalog.entries[*index].tracks.insert(row.get(1)?);
    }
    Ok(catalog)
}
fn create_saved_loop_schema(connection: &Connection) -> Result<(), String> {
    connection
        .execute_batch(
            "CREATE TABLE track_saved_loops(
        track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
        slot INTEGER NOT NULL CHECK(slot>=0 AND slot<8),
        start_ns INTEGER NOT NULL CHECK(start_ns>=0),
        end_ns INTEGER NOT NULL CHECK(end_ns>start_ns AND end_ns<=604800000000000),
        name TEXT NOT NULL CHECK(length(name)<=128), PRIMARY KEY(track_id,slot)) STRICT;",
        )
        .map_err(|e| e.to_string())
}
fn read_saved_loops(
    connection: &Connection,
    tracks: &mut [SavedTrack],
) -> Result<(), InspectError> {
    let indices: HashMap<_, _> = tracks.iter().enumerate().map(|(i, t)| (t.id, i)).collect();
    let limit = library::MAX_TRACKS * crate::saved_loops::SLOT_COUNT;
    let mut statement = connection
        .prepare("SELECT track_id,slot,start_ns,end_ns,name FROM track_saved_loops LIMIT ?1")?;
    let mut rows = statement.query([limit as i64 + 1])?;
    let mut count = 0;
    while let Some(row) = rows.next()? {
        count += 1;
        if count > limit {
            return Err(InspectError::Damaged("Too many saved loops".into()));
        }
        let index = indices
            .get(&row.get::<_, i32>(0)?)
            .ok_or_else(|| InspectError::Damaged("Orphaned saved loop".into()))?;
        let slot = usize::try_from(row.get::<_, i64>(1)?)
            .map_err(|_| InspectError::Damaged("Negative loop slot".into()))?;
        if tracks[*index]
            .saved_loops
            .slots()
            .get(slot)
            .is_some_and(Option::is_some)
        {
            return Err(InspectError::Damaged("Duplicate saved loop slot".into()));
        }
        let start = u64::try_from(row.get::<_, i64>(2)?)
            .map_err(|_| InspectError::Damaged("Negative loop start".into()))?;
        let end = u64::try_from(row.get::<_, i64>(3)?)
            .map_err(|_| InspectError::Damaged("Negative loop end".into()))?;
        let value = crate::saved_loops::SavedLoop::new(
            Duration::from_nanos(start),
            Duration::from_nanos(end),
            row.get(4)?,
        )
        .map_err(InspectError::Damaged)?;
        tracks[*index]
            .saved_loops
            .set(slot, Some(value))
            .map_err(InspectError::Damaged)?;
    }
    Ok(())
}
fn write_saved_loops(connection: &Connection, catalog: &Catalog) -> Result<(), String> {
    connection
        .execute("DELETE FROM track_saved_loops", [])
        .map_err(|e| e.to_string())?;
    write_saved_loops_rows(connection, &catalog.tracks)
}
fn write_saved_loops_rows(connection: &Connection, tracks: &[SavedTrack]) -> Result<(), String> {
    let mut statement=connection.prepare("INSERT INTO track_saved_loops(track_id,slot,start_ns,end_ns,name) VALUES(?1,?2,?3,?4,?5)").map_err(|e|e.to_string())?;
    for track in tracks {
        for (slot, value) in track.saved_loops.slots().iter().enumerate() {
            if let Some(value) = value {
                statement
                    .execute(rusqlite::params![
                        track.id,
                        slot as i64,
                        value.start().as_nanos() as i64,
                        value.end().as_nanos() as i64,
                        value.name()
                    ])
                    .map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(())
}
fn read_history(
    connection: &Connection,
    tracks: &[SavedTrack],
) -> Result<Vec<library::HistoryEntry>, InspectError> {
    let track_ids: HashSet<_> = tracks.iter().map(|track| track.id).collect();
    let mut statement = connection.prepare(
        "SELECT track_id,last_played_ms,play_count,last_deck FROM track_history LIMIT ?1",
    )?;
    let mut rows = statement.query([library::MAX_TRACKS as i64 + 1])?;
    let mut history = Vec::new();
    while let Some(row) = rows.next()? {
        if history.len() >= library::MAX_TRACKS {
            return Err(InspectError::Damaged(
                "Too many playback history entries".into(),
            ));
        }
        let entry = library::HistoryEntry {
            track_id: row.get(0)?,
            last_played_ms: u64::try_from(row.get::<_, i64>(1)?)
                .map_err(|_| InspectError::Damaged("Negative history timestamp".into()))?,
            play_count: u32::try_from(row.get::<_, i64>(2)?)
                .map_err(|_| InspectError::Damaged("Invalid history play count".into()))?,
            last_deck: row.get(3)?,
        };
        if !track_ids.contains(&entry.track_id) || entry.play_count == 0 || entry.last_deck > 1 {
            return Err(InspectError::Damaged(
                "Invalid playback history entry".into(),
            ));
        }
        history.push(entry);
    }
    Ok(history)
}
fn create_prep_schema(connection: &Connection) -> Result<(), String> {
    connection.execute_batch("CREATE TABLE IF NOT EXISTS prep_queue(position INTEGER PRIMARY KEY CHECK(position>=0 AND position<5000),track_id INTEGER NOT NULL UNIQUE REFERENCES tracks(id) ON DELETE CASCADE) STRICT;").map_err(|e| e.to_string())
}
fn read_prep_queue(connection: &Connection) -> Result<Vec<i32>, InspectError> {
    let mut statement = connection
        .prepare("SELECT position,track_id FROM prep_queue ORDER BY position LIMIT 5001")?;
    let mut rows = statement.query([])?;
    let mut ids = Vec::new();
    while let Some(row) = rows.next()? {
        if row.get::<_, i64>(0)? != ids.len() as i64 {
            return Err(InspectError::Damaged("Invalid prep queue order".into()));
        }
        ids.push(row.get(1)?);
    }
    library::validate_prep_queue(&ids).map_err(InspectError::Damaged)?;
    Ok(ids)
}
fn write_prep_queue(connection: &Connection, ids: &[i32]) -> Result<(), String> {
    library::validate_prep_queue(ids)?;
    connection
        .execute("DELETE FROM prep_queue", [])
        .map_err(|e| e.to_string())?;
    let mut statement = connection
        .prepare("INSERT INTO prep_queue(position,track_id) VALUES(?1,?2)")
        .map_err(|e| e.to_string())?;
    for (position, id) in ids.iter().enumerate() {
        statement
            .execute(rusqlite::params![position as i64, id])
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}
fn write_history(connection: &Connection, catalog: &Catalog) -> Result<(), String> {
    connection
        .execute("DELETE FROM track_history", [])
        .map_err(|error| error.to_string())?;
    write_history_rows(connection, &catalog.history)
}
fn write_history_rows(
    connection: &Connection,
    history: &[library::HistoryEntry],
) -> Result<(), String> {
    let mut statement = connection
        .prepare("INSERT INTO track_history(track_id,last_played_ms,play_count,last_deck) VALUES(?1,?2,?3,?4) ON CONFLICT(track_id) DO UPDATE SET last_played_ms=excluded.last_played_ms,play_count=excluded.play_count,last_deck=excluded.last_deck")
        .map_err(|error| error.to_string())?;
    for entry in history {
        statement
            .execute(rusqlite::params![
                entry.track_id,
                i64::try_from(entry.last_played_ms).map_err(|_| "Invalid history timestamp")?,
                entry.play_count,
                entry.last_deck
            ])
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}
fn create_history_schema(connection: &Connection) -> Result<(), String> {
    connection
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS track_history(
                track_id INTEGER PRIMARY KEY REFERENCES tracks(id) ON DELETE CASCADE,
                last_played_ms INTEGER NOT NULL CHECK(last_played_ms>=0),
                play_count INTEGER NOT NULL CHECK(play_count>0 AND play_count<=4294967295),
                last_deck INTEGER NOT NULL CHECK(last_deck IN (0,1))
            ) STRICT;",
        )
        .map_err(|error| error.to_string())
}
fn create_hot_cue_schema(connection: &Connection) -> Result<(), String> {
    connection
        .execute_batch(
            "CREATE TABLE track_hot_cues(
        track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
        slot INTEGER NOT NULL CHECK(slot>=0 AND slot<8),
        position_ns INTEGER NOT NULL CHECK(position_ns>=0 AND position_ns<=604800000000000),
        name TEXT NOT NULL CHECK(length(name)<=128),
        rgb INTEGER NOT NULL CHECK(rgb>=0 AND rgb<=16777215),
        PRIMARY KEY(track_id,slot)) STRICT;",
        )
        .map_err(|e| e.to_string())
}
fn read_hot_cues(connection: &Connection, tracks: &mut [SavedTrack]) -> Result<(), InspectError> {
    let indices: HashMap<_, _> = tracks.iter().enumerate().map(|(i, t)| (t.id, i)).collect();
    let limit = library::MAX_TRACKS * crate::hot_cues::SLOT_COUNT;
    let mut statement = connection
        .prepare("SELECT track_id,slot,position_ns,name,rgb FROM track_hot_cues LIMIT ?1")?;
    let mut rows = statement.query([limit as i64 + 1])?;
    let mut count = 0;
    while let Some(row) = rows.next()? {
        count += 1;
        if count > limit {
            return Err(InspectError::Damaged("Too many saved hot cues".into()));
        }
        let index = indices
            .get(&row.get::<_, i32>(0)?)
            .ok_or_else(|| InspectError::Damaged("Orphaned hot cue".into()))?;
        let slot = usize::try_from(row.get::<_, i64>(1)?)
            .map_err(|_| InspectError::Damaged("Negative cue slot".into()))?;
        if tracks[*index]
            .hot_cues
            .slots()
            .get(slot)
            .is_some_and(Option::is_some)
        {
            return Err(InspectError::Damaged("Duplicate hot cue slot".into()));
        }
        let ns = u64::try_from(row.get::<_, i64>(2)?)
            .map_err(|_| InspectError::Damaged("Negative cue position".into()))?;
        let rgb = u32::try_from(row.get::<_, i64>(4)?)
            .map_err(|_| InspectError::Damaged("Invalid cue color".into()))?;
        let cue = crate::hot_cues::HotCue::new(Duration::from_nanos(ns), row.get(3)?, rgb)
            .map_err(InspectError::Damaged)?;
        tracks[*index]
            .hot_cues
            .set(slot, Some(cue))
            .map_err(InspectError::Damaged)?;
    }
    Ok(())
}
fn write_hot_cues(connection: &Connection, catalog: &Catalog) -> Result<(), String> {
    connection
        .execute("DELETE FROM track_hot_cues", [])
        .map_err(|e| e.to_string())?;
    write_hot_cues_rows(connection, &catalog.tracks)
}
fn write_hot_cues_rows(connection: &Connection, tracks: &[SavedTrack]) -> Result<(), String> {
    let mut statement = connection
        .prepare(
            "INSERT INTO track_hot_cues(track_id,slot,position_ns,name,rgb) VALUES(?1,?2,?3,?4,?5)",
        )
        .map_err(|e| e.to_string())?;
    for track in tracks {
        for (slot, cue) in track.hot_cues.slots().iter().enumerate() {
            if let Some(cue) = cue {
                statement
                    .execute(rusqlite::params![
                        track.id,
                        slot as i64,
                        cue.position().as_nanos() as i64,
                        cue.name(),
                        cue.rgb()
                    ])
                    .map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(())
}
fn create_grid_schema(connection: &Connection) -> Result<(), String> {
    connection.execute_batch("CREATE TABLE track_grids(track_id INTEGER PRIMARY KEY REFERENCES tracks(id) ON DELETE CASCADE,bpm REAL NOT NULL CHECK(bpm>=40 AND bpm<=240),anchor_ns INTEGER NOT NULL CHECK(anchor_ns>=0 AND anchor_ns<=604800000000000)) STRICT;").map_err(|e|e.to_string())
}
fn add_grid_lock(connection: &Connection) -> Result<(), String> {
    let exists: bool = connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('track_grids') WHERE name='locked')",
            [],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())?;
    if !exists {
        connection.execute_batch("ALTER TABLE track_grids ADD COLUMN locked INTEGER NOT NULL DEFAULT 0 CHECK(locked IN (0,1));").map_err(|e| e.to_string())?;
    }
    Ok(())
}
fn add_grid_meter(connection: &Connection) -> Result<(), String> {
    connection.execute_batch("ALTER TABLE track_grids ADD COLUMN beats_per_bar INTEGER NOT NULL DEFAULT 4 CHECK(beats_per_bar BETWEEN 1 AND 16);").map_err(|e| e.to_string())
}
fn add_grid_base_meter_denominator(connection: &Connection) -> Result<(), String> {
    let mut statement = connection
        .prepare("PRAGMA table_info(track_grids)")
        .map_err(|e| e.to_string())?;
    let mut rows = statement.query([]).map_err(|e| e.to_string())?;
    while let Some(row) = rows.next().map_err(|e| e.to_string())? {
        let name: String = row.get(1).map_err(|e| e.to_string())?;
        if name == "base_meter_denominator" {
            return Ok(());
        }
    }
    drop(rows);
    drop(statement);
    connection.execute_batch("ALTER TABLE track_grids ADD COLUMN base_meter_denominator INTEGER NOT NULL DEFAULT 4 CHECK(base_meter_denominator IN (2,4,8,16));").map_err(|e| e.to_string())
}
fn add_grid_warp_markers(connection: &Connection) -> Result<(), String> {
    let mut statement = connection
        .prepare("PRAGMA table_info(track_grids)")
        .map_err(|e| e.to_string())?;
    let mut rows = statement.query([]).map_err(|e| e.to_string())?;
    while let Some(row) = rows.next().map_err(|e| e.to_string())? {
        let name: String = row.get(1).map_err(|e| e.to_string())?;
        if name == "warp_markers" {
            return Ok(());
        }
    }
    drop(rows);
    drop(statement);
    connection.execute_batch("ALTER TABLE track_grids ADD COLUMN warp_markers TEXT NOT NULL DEFAULT '[]' CHECK(length(warp_markers)<=4096);").map_err(|e| e.to_string())
}
fn add_grid_meter_changes(connection: &Connection) -> Result<(), String> {
    connection.execute_batch("ALTER TABLE track_grids ADD COLUMN meter_changes TEXT NOT NULL DEFAULT '[]' CHECK(length(meter_changes)<=2048);").map_err(|e| e.to_string())
}
fn add_grid_tempo_changes(connection: &Connection) -> Result<(), String> {
    let mut statement = connection
        .prepare("PRAGMA table_info(track_grids)")
        .map_err(|e| e.to_string())?;
    let mut rows = statement.query([]).map_err(|e| e.to_string())?;
    while let Some(row) = rows.next().map_err(|e| e.to_string())? {
        let name: String = row.get(1).map_err(|e| e.to_string())?;
        if name == "tempo_changes" {
            return Ok(());
        }
    }
    drop(rows);
    drop(statement);
    connection.execute_batch("ALTER TABLE track_grids ADD COLUMN tempo_changes TEXT NOT NULL DEFAULT '[]' CHECK(length(tempo_changes)<=4096);").map_err(|e| e.to_string())
}
fn write_grids(connection: &Connection, catalog: &Catalog) -> Result<(), String> {
    connection
        .execute("DELETE FROM track_grids", [])
        .map_err(|e| e.to_string())?;
    write_grids_rows(connection, &catalog.tracks)
}
fn write_grids_rows(connection: &Connection, tracks: &[SavedTrack]) -> Result<(), String> {
    let mut statement = connection
        .prepare(
            "INSERT INTO track_grids(track_id,bpm,anchor_ns,beats_per_bar,base_meter_denominator,meter_changes,tempo_changes,warp_markers,locked) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
        )
        .map_err(|e| e.to_string())?;
    for track in tracks {
        if let Some(grid) = track.grid {
            statement
                .execute(rusqlite::params![
                    track.id,
                    grid.bpm(),
                    grid.anchor().as_nanos() as i64,
                    grid.beats_per_bar(),
                    grid.meter_denominator(),
                    serde_json::to_string(grid.meter_changes()).map_err(|e| e.to_string())?,
                    serde_json::to_string(grid.tempo_changes()).map_err(|e| e.to_string())?,
                    serde_json::to_string(grid.warp_markers()).map_err(|e| e.to_string())?,
                    grid.is_locked()
                ])
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}
fn create_crate_schema(connection: &Connection) -> Result<(), String> {
    connection.execute_batch("CREATE TABLE crates(id INTEGER PRIMARY KEY CHECK(id>0 AND id<2147483647),name TEXT NOT NULL CHECK(length(name)>0 AND length(name)<=128),name_key TEXT NOT NULL UNIQUE,parent_id INTEGER REFERENCES crates(id),smart_query TEXT CHECK(smart_query IS NULL OR length(smart_query)<=512)) STRICT;
        CREATE TABLE crate_tracks(crate_id INTEGER NOT NULL REFERENCES crates(id) ON DELETE CASCADE,track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,PRIMARY KEY(crate_id,track_id)) STRICT;
        CREATE INDEX crate_tracks_track ON crate_tracks(track_id);
        INSERT INTO library_meta(key,value) VALUES('last_crate_id','0');").map_err(|e|e.to_string())
}
fn add_smart_crate_query(connection: &Connection) -> Result<(), String> {
    let mut statement = connection
        .prepare("PRAGMA table_info(crates)")
        .map_err(|e| e.to_string())?;
    let mut rows = statement.query([]).map_err(|e| e.to_string())?;
    while let Some(row) = rows.next().map_err(|e| e.to_string())? {
        let name: String = row.get(1).map_err(|e| e.to_string())?;
        if name == "smart_query" {
            return Ok(());
        }
    }
    drop(rows);
    drop(statement);
    connection
        .execute_batch(
            "ALTER TABLE crates ADD COLUMN smart_query TEXT CHECK(smart_query IS NULL OR length(smart_query)<=512);",
        )
        .map_err(|e| e.to_string())
}
fn add_crate_hierarchy(connection: &Connection) -> Result<(), String> {
    let mut statement = connection
        .prepare("PRAGMA table_info(crates)")
        .map_err(|e| e.to_string())?;
    let mut rows = statement.query([]).map_err(|e| e.to_string())?;
    while let Some(row) = rows.next().map_err(|e| e.to_string())? {
        let name: String = row.get(1).map_err(|e| e.to_string())?;
        if name == "parent_id" {
            return Ok(());
        }
    }
    drop(rows);
    drop(statement);
    connection
        .execute_batch("ALTER TABLE crates ADD COLUMN parent_id INTEGER REFERENCES crates(id);")
        .map_err(|e| e.to_string())
}
fn write_crates(
    connection: &Connection,
    catalog: &crate::crates::CrateCatalog,
) -> Result<(), String> {
    // Replace this bounded relationship snapshot inside the same transaction as track updates.
    connection
        .execute_batch("DELETE FROM crate_tracks; DELETE FROM crates;")
        .map_err(|e| e.to_string())?;
    let mut crates = connection
        .prepare(
            "INSERT INTO crates(id,name,name_key,parent_id,smart_query) VALUES(?1,?2,?3,?4,?5)",
        )
        .map_err(|e| e.to_string())?;
    let mut members = connection
        .prepare("INSERT INTO crate_tracks(crate_id,track_id) VALUES(?1,?2)")
        .map_err(|e| e.to_string())?;
    for entry in catalog.ordered() {
        crates
            .execute(rusqlite::params![
                entry.id,
                entry.name,
                crate::crates::name_key(&entry.name),
                entry.parent_id,
                entry.smart_query
            ])
            .map_err(|e| e.to_string())?;
        for track in &entry.tracks {
            members
                .execute(rusqlite::params![entry.id, track])
                .map_err(|e| e.to_string())?;
        }
    }
    connection.execute("DELETE FROM crate_set_order WHERE NOT EXISTS(SELECT 1 FROM crate_tracks m WHERE m.crate_id=crate_set_order.crate_id AND m.track_id=crate_set_order.track_id)", []).map_err(|e| e.to_string())?;
    connection.execute("INSERT INTO library_meta(key,value) VALUES('last_crate_id',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",[catalog.last_id.to_string()]).map_err(|e|e.to_string())?;
    Ok(())
}
fn configure(connection: &Connection) -> Result<(), String> {
    connection
        .pragma_update(None, "foreign_keys", true)
        .map_err(|e| e.to_string())?;
    // One storage connection: rollback journaling avoids unnecessary WAL sidecars.
    let mode: String = connection
        .query_row("PRAGMA journal_mode=DELETE", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    if !mode.eq_ignore_ascii_case("delete") {
        return Err("Cannot enable SQLite rollback journaling".into());
    }
    connection
        .pragma_update(None, "synchronous", "EXTRA")
        .map_err(|e| e.to_string())
}
fn write_tracks(connection: &Connection, catalog: &Catalog) -> Result<(), String> {
    let old = inspect(connection)
        .map_err(|e| format!("Cannot read catalog before save: {e:?}"))?
        .map_or_else(Vec::new, |c| c.tracks);
    let old: HashMap<_, _> = old.into_iter().map(|t| (t.id, t.path)).collect();
    let new: HashMap<_, _> = catalog.tracks.iter().map(|t| (t.id, &t.path)).collect();
    // Delete changed/removed identities first so path swaps cannot violate uniqueness midway.
    let mut remove = connection
        .prepare("DELETE FROM tracks WHERE id=?1")
        .map_err(|e| e.to_string())?;
    for (id, path) in &old {
        if new.get(id).is_none_or(|new_path| **new_path != *path) {
            remove.execute([id]).map_err(|e| e.to_string())?;
        }
    }
    let mut insert = connection
        .prepare("INSERT INTO tracks(id,path,path_key) VALUES (?1,?2,?3)")
        .map_err(|e| e.to_string())?;
    for track in &catalog.tracks {
        if old.get(&track.id) == Some(&track.path) {
            continue;
        }
        let path = track
            .path
            .to_str()
            .ok_or("Library path is not valid UTF-8")?;
        let key = library::identity(&track.path);
        insert
            .execute(rusqlite::params![
                track.id,
                path,
                key.to_str().ok_or("Invalid path identity")?
            ])
            .map_err(|e| e.to_string())?;
    }
    let mut meta = connection
        .prepare(UPSERT_TRACK_METADATA)
        .map_err(|e| e.to_string())?;
    for track in &catalog.tracks {
        write_metadata_row(&mut meta, track)?;
        write_analysis(connection, track)?;
    }
    write_crates(connection, &catalog.crates)?;
    write_grids(connection, catalog)?;
    write_hot_cues(connection, catalog)?;
    write_saved_loops(connection, catalog)?;
    write_history(connection, catalog)?;
    write_prep_queue(connection, &catalog.prep_queue)?;
    gigs::write_full(connection, &catalog.gigs)
}
const UPSERT_TRACK_METADATA: &str = "INSERT INTO track_metadata
    (track_id,title,artist,album,duration_ms,scanned,error,duration_exact,prefer_imported_tags,confirmed_key,dj_energy,genre,year,comments,manual_fields,rating_percent,moods,moods_manual,track_color_rgb,rating_manual,added_ms)
    VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21)
    ON CONFLICT(track_id) DO UPDATE SET
      title=CASE WHEN (track_metadata.manual_fields & 1) != 0 THEN track_metadata.title ELSE excluded.title END,
      artist=CASE WHEN (track_metadata.manual_fields & 2) != 0 THEN track_metadata.artist ELSE excluded.artist END,
      album=CASE WHEN (track_metadata.manual_fields & 4) != 0 THEN track_metadata.album ELSE excluded.album END,
      genre=CASE WHEN (track_metadata.manual_fields & 8) != 0 THEN track_metadata.genre ELSE excluded.genre END,
      year=CASE WHEN (track_metadata.manual_fields & 16) != 0 THEN track_metadata.year ELSE excluded.year END,
      comments=CASE WHEN (track_metadata.manual_fields & 32) != 0 THEN track_metadata.comments ELSE excluded.comments END,
      manual_fields=track_metadata.manual_fields | excluded.manual_fields,
      moods=CASE WHEN track_metadata.moods_manual=1 THEN track_metadata.moods ELSE excluded.moods END,
      moods_manual=track_metadata.moods_manual | excluded.moods_manual,
      rating_percent=CASE WHEN track_metadata.rating_manual=1 THEN track_metadata.rating_percent ELSE excluded.rating_percent END,
      rating_manual=track_metadata.rating_manual | excluded.rating_manual,
      added_ms=coalesce(track_metadata.added_ms,excluded.added_ms),
      track_color_rgb=COALESCE(track_metadata.track_color_rgb,excluded.track_color_rgb),
      duration_ms=excluded.duration_ms,scanned=excluded.scanned,error=excluded.error,duration_exact=excluded.duration_exact,
      prefer_imported_tags=excluded.prefer_imported_tags,confirmed_key=excluded.confirmed_key,dj_energy=excluded.dj_energy
    WHERE track_metadata.title IS NOT excluded.title OR track_metadata.artist IS NOT excluded.artist
      OR track_metadata.album IS NOT excluded.album OR track_metadata.duration_ms IS NOT excluded.duration_ms
      OR track_metadata.scanned IS NOT excluded.scanned OR track_metadata.error IS NOT excluded.error
      OR track_metadata.duration_exact IS NOT excluded.duration_exact OR track_metadata.prefer_imported_tags IS NOT excluded.prefer_imported_tags
      OR track_metadata.confirmed_key IS NOT excluded.confirmed_key OR track_metadata.dj_energy IS NOT excluded.dj_energy
      OR track_metadata.genre IS NOT excluded.genre OR track_metadata.year IS NOT excluded.year
      OR track_metadata.comments IS NOT excluded.comments OR (excluded.manual_fields & ~track_metadata.manual_fields) != 0
      OR (track_metadata.rating_manual=0 AND track_metadata.rating_percent IS NOT excluded.rating_percent)
      OR excluded.rating_manual > track_metadata.rating_manual
      OR (track_metadata.added_ms IS NULL AND excluded.added_ms IS NOT NULL)
      OR (track_metadata.track_color_rgb IS NULL AND excluded.track_color_rgb IS NOT NULL)
      OR track_metadata.moods IS NOT excluded.moods OR excluded.moods_manual > track_metadata.moods_manual";

fn write_metadata_row(
    statement: &mut rusqlite::Statement<'_>,
    track: &SavedTrack,
) -> Result<(), String> {
    let m = &track.metadata;
    statement
        .execute(rusqlite::params![
            track.id,
            m.title,
            m.artist,
            m.album,
            m.duration_ms
                .map(i64::try_from)
                .transpose()
                .map_err(|_| "Track duration exceeds SQLite range")?,
            m.scanned,
            m.error,
            m.duration_exact,
            m.prefer_imported_tags,
            m.music_labels.key().map(|key| key.to_string()),
            m.music_labels.energy(),
            m.genre,
            m.year,
            m.comments,
            m.manual_fields & 63,
            m.rating_percent,
            m.moods,
            (m.manual_fields & 64) != 0,
            m.color_rgb,
            m.rating_manual,
            m.added_ms
        ])
        .map(|_| ())
        .map_err(|e| e.to_string())
}

fn add_music_labels(connection: &Connection) -> Result<(), String> {
    for (name, sql) in [
        ("confirmed_key", "ALTER TABLE track_metadata ADD COLUMN confirmed_key TEXT CHECK(confirmed_key GLOB '[1-9][AB]' OR confirmed_key GLOB '1[0-2][AB]')"),
        ("dj_energy", "ALTER TABLE track_metadata ADD COLUMN dj_energy INTEGER CHECK(dj_energy BETWEEN 1 AND 10)"),
    ] {
        let exists: bool = connection.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('track_metadata') WHERE name=?1)", [name], |r| r.get(0)).map_err(|e|e.to_string())?;
        if !exists { connection.execute_batch(sql).map_err(|e|e.to_string())?; }
    }
    Ok(())
}
fn create_metadata_schema(connection: &Connection) -> Result<(), String> {
    connection.execute_batch("CREATE TABLE track_metadata(track_id INTEGER PRIMARY KEY REFERENCES tracks(id) ON DELETE CASCADE,
        title TEXT NOT NULL CHECK(length(title)<=512), artist TEXT NOT NULL CHECK(length(artist)<=512), album TEXT NOT NULL CHECK(length(album)<=512),
        duration_ms INTEGER CHECK(duration_ms>=0 AND duration_ms<=604800000), scanned INTEGER NOT NULL CHECK(scanned IN (0,1)), error TEXT CHECK(length(error)<=512), prefer_imported_tags INTEGER NOT NULL DEFAULT 0 CHECK(prefer_imported_tags IN (0,1)), duration_exact INTEGER NOT NULL CHECK(duration_exact IN (0,1)) CHECK(duration_exact=0 OR duration_ms IS NOT NULL)) STRICT;")
        .map_err(|e| e.to_string())
}
fn add_imported_tag_preference(connection: &Connection) -> Result<(), String> {
    let mut query = connection
        .prepare("PRAGMA table_info(track_metadata)")
        .map_err(|e| e.to_string())?;
    let columns = query
        .query_map([], |r| r.get::<_, String>(1))
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    if columns.iter().any(|c| c == "prefer_imported_tags") {
        return Ok(());
    }
    connection.execute_batch("ALTER TABLE track_metadata ADD COLUMN prefer_imported_tags INTEGER NOT NULL DEFAULT 0 CHECK(prefer_imported_tags IN (0,1));").map_err(|e|e.to_string())
}
fn create_analysis_schema(connection: &Connection) -> Result<(), String> {
    connection.execute_batch("CREATE TABLE IF NOT EXISTS track_analysis(track_id INTEGER PRIMARY KEY REFERENCES tracks(id) ON DELETE CASCADE,result TEXT NOT NULL CHECK(length(CAST(result AS BLOB))<=65536)) STRICT;").map_err(|e| e.to_string())
}
fn add_detected_beats(connection: &Connection) -> Result<(), String> {
    let exists:bool=connection.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('track_analysis') WHERE name='detected_beats')",[],|row| row.get(0)).map_err(|e|e.to_string())?;
    if !exists {
        connection.execute_batch("ALTER TABLE track_analysis ADD COLUMN detected_beats BLOB CHECK(length(detected_beats) BETWEEN 9 AND 43203 AND length(detected_beats)%3=0)").map_err(|e|e.to_string())?;
    }
    Ok(())
}
fn write_analysis(connection: &Connection, track: &SavedTrack) -> Result<(), String> {
    if let Some(value) = &track.metadata.analysis {
        if !value.validate() || value.file_path != track.path.to_string_lossy() {
            return Err("Invalid track analysis".into());
        }
        let beats = value.detected_beats.as_ref().map(|b| b.bytes());
        let json = if beats.is_some() {
            let mut summary = value.clone();
            summary.detected_beats = None;
            serde_json::to_string(&summary)
        } else {
            serde_json::to_string(value)
        }
        .map_err(|e| e.to_string())?;
        if json.len() > 65536 {
            return Err("Track analysis exceeds size limit".into());
        }
        connection.execute("INSERT INTO track_analysis(track_id,result,detected_beats) VALUES(?1,?2,?3)
            ON CONFLICT(track_id) DO UPDATE SET result=excluded.result,detected_beats=excluded.detected_beats
            WHERE result IS NOT excluded.result OR detected_beats IS NOT excluded.detected_beats",
            rusqlite::params![track.id,json,beats]).map_err(|e| e.to_string())?;
    } else {
        connection
            .execute("DELETE FROM track_analysis WHERE track_id=?1", [track.id])
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}
// A sparse record of the last verified package, never a persisted Ready flag.
// The same media and package may legitimately belong to several catalog IDs.
fn create_stem_schema(connection: &Connection) -> Result<(), String> {
    connection
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS track_stems (
            track_id INTEGER PRIMARY KEY REFERENCES tracks(id) ON DELETE CASCADE,
            media_sha256 BLOB NOT NULL CHECK(length(media_sha256)=32),
            package_key BLOB NOT NULL CHECK(length(package_key)=32),
            legacy INTEGER NOT NULL CHECK(legacy IN (0,1))
        ) STRICT;
        CREATE TABLE IF NOT EXISTS stem_page_indexes(
          media BLOB NOT NULL UNIQUE CHECK(length(media)=32),
          data BLOB NOT NULL CHECK(length(data) BETWEEN 1 AND 1300000)
        ) STRICT;",
        )
        .map_err(|e| e.to_string())
}

fn initialize(connection: &mut Connection, catalog: &Catalog, source: &str) -> Result<(), String> {
    let transaction = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    transaction.execute_batch("CREATE TABLE tracks(id INTEGER PRIMARY KEY CHECK(id>0 AND id<2147483647), path TEXT NOT NULL, path_key TEXT NOT NULL UNIQUE) STRICT;
        CREATE TABLE library_meta(key TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT;").map_err(|e| e.to_string())?;
    create_metadata_schema(&transaction)?;
    add_music_labels(&transaction)?;
    prepare_tags::schema(&transaction)?;
    create_analysis_schema(&transaction)?;
    add_detected_beats(&transaction)?;
    create_crate_schema(&transaction)?;
    create_grid_schema(&transaction)?;
    add_grid_meter(&transaction)?;
    add_grid_meter_changes(&transaction)?;
    add_grid_tempo_changes(&transaction)?;
    add_grid_base_meter_denominator(&transaction)?;
    add_grid_warp_markers(&transaction)?;
    add_grid_lock(&transaction)?;
    create_hot_cue_schema(&transaction)?;
    create_saved_loop_schema(&transaction)?;
    create_history_schema(&transaction)?;
    create_prep_schema(&transaction)?;
    create_stem_schema(&transaction)?;
    gigs::schema(&transaction)?;
    local_keys::schema(&transaction)?;
    chords::schema(&transaction)?;
    crate_order::schema(&transaction)?;
    hooks::schema(&transaction)?;
    portable::schema(&transaction)?;
    smart_playlists::schema(&transaction)?;
    smart_playlists::bpm_sequence_schema(&transaction)?;
    smart_playlists::entry_metadata_schema(&transaction)?;
    smart_playlists::energy_flow_schema(&transaction)?;
    smart_playlists::harmonic_schema(&transaction)?;
    smart_playlists::genre_schema(&transaction)?;
    smart_playlists::mood_schema(&transaction)?;
    smart_playlists::rating_filter_schema(&transaction)?;
    smart_playlists::filters::schema(&transaction)?;
    prepare_tags::color_schema(&transaction)?;
    prepare_tags::rating_schema(&transaction)?;
    prepare_tags::added_date_schema(&transaction)?;
    smart_playlists::scope_schema(&transaction)?;
    mix_history::schema(&transaction)?;
    mix_history::retention_schema(&transaction)?;
    mix_history::event_schema(&transaction)?;
    transaction
        .pragma_update(None, "application_id", APPLICATION_ID)
        .map_err(|e| e.to_string())?;
    transaction
        .pragma_update(None, "user_version", SCHEMA_VERSION)
        .map_err(|e| e.to_string())?;
    transaction
        .execute(
            "INSERT INTO library_meta(key,value) VALUES ('initial_source',?1)",
            [source],
        )
        .map_err(|e| e.to_string())?;
    write_tracks(&transaction, catalog)?;
    transaction.commit().map_err(|e| e.to_string())
}
fn stage(path: &Path) -> Result<PathBuf, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let path = side_path(
        path,
        &format!(
            ".stage-{}-{stamp}-{}",
            std::process::id(),
            STAGE_ID.fetch_add(1, Ordering::Relaxed)
        ),
    );
    File::options()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|e| e.to_string())?;
    Ok(path)
}
fn backup_to(connection: &Connection, path: &Path) -> Result<(), String> {
    let temp = stage(path)?;
    let result = (|| {
        connection
            .backup(rusqlite::MAIN_DB, &temp, rusqlite::backup::NO_PROGRESS)
            .map_err(|e| e.to_string())?;
        OpenOptions::new()
            .read(true)
            .write(true)
            .open(&temp)
            .and_then(|f| f.sync_all())
            .map_err(|e| e.to_string())?;
        fs::rename(&temp, path).map_err(|e| e.to_string())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}
fn recover(path: &Path) -> Result<(), String> {
    for suffix in ["-journal", "-wal", "-shm"] {
        if side_path(path, suffix)
            .try_exists()
            .map_err(|e| e.to_string())?
        {
            return Err("Damaged database has recovery sidecars; original preserved".into());
        }
    }
    let backup = side_path(path, ".bak");
    let source = Connection::open_with_flags(&backup, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| e.to_string())?;
    source
        .pragma_update(None, "trusted_schema", false)
        .map_err(|e| e.to_string())?;
    inspect(&source)
        .map_err(|e| format!("SQLite backup unavailable: {e:?}"))?
        .ok_or("SQLite backup is uninitialized")?;
    if path.try_exists().map_err(|e| e.to_string())? {
        let preserved = stage(&side_path(path, ".damaged"))?;
        let mut output = OpenOptions::new()
            .write(true)
            .open(&preserved)
            .map_err(|e| e.to_string())?;
        io::copy(
            &mut File::open(path).map_err(|e| e.to_string())?,
            &mut output,
        )
        .map_err(|e| e.to_string())?;
        output.sync_all().map_err(|e| e.to_string())?;
    }
    backup_to(&source, path)
}
struct Store {
    last_checkpoint: Option<Instant>,
    checkpoint_empty: bool,
    backup_pending: bool,
    has_tracks: bool,
    backfill_error: Option<String>,
    path: PathBuf,
    connection: Connection,
    _locks: [File; 2],
}
impl Store {
    fn stem_identity(
        &mut self,
        path: &Path,
        update: Option<(i32, Box<PackageProof>)>,
        guard: &StemGuard,
    ) -> Result<Option<CatalogTrack>, String> {
        guard.check()?;
        let track = self.stem_track(path)?;
        if let Some((id, proof)) = update {
            let identity = proof.identity();
            let track = track
                .filter(|t| t.id == id)
                .ok_or("Stem source or library changed during preparation")?;
            guard.check()?;
            // Wait for earlier writers before the final source and package
            // checks. Rebuild stale/missing page indexes even for the same key.
            let tx = if track.last_verified == Some(identity) && !proof.is_lossless() {
                None
            } else {
                Some(
                    self.connection
                        .transaction_with_behavior(TransactionBehavior::Immediate)
                        .map_err(|e| e.to_string())?,
                )
            };
            let index = proof
                .catalog_index(&|| guard.check().is_err())
                .map_err(|e| e.to_string())?;
            identity
                .verify_path(path, &|| guard.check().is_err())
                .map_err(|e| e.to_string())?;
            guard.check()?;
            let Some(tx) = tx else {
                return Ok(Some(track));
            };
            if let Some(index) = &index {
                if track.last_verified == Some(identity) && stem_pages::matches(&tx, index) {
                    return Ok(Some(track));
                }
                stem_pages::save(&tx, index)?;
            }
            let path = path.to_str().ok_or("Invalid stem source path")?;
            let (key, legacy) = match &identity.key {
                PackageKey::Versioned(key) => (key, false),
                PackageKey::Legacy(key) => (key, true),
            };
            // Reject late results if relocation/removal happened during Prepare.
            let count = tx
                .execute(
                    "INSERT INTO track_stems(track_id,media_sha256,package_key,legacy)
                 SELECT id,?5,?6,?7 FROM tracks WHERE id=?1 AND path=?2
                 AND (SELECT application_id FROM pragma_application_id)=?3
                 AND (SELECT user_version FROM pragma_user_version)=?4
                 ON CONFLICT(track_id) DO UPDATE SET media_sha256=excluded.media_sha256,
                 package_key=excluded.package_key,legacy=excluded.legacy",
                    rusqlite::params![
                        id,
                        path,
                        APPLICATION_ID,
                        SCHEMA_VERSION,
                        identity.media_sha256.as_slice(),
                        key.as_slice(),
                        legacy
                    ],
                )
                .map_err(|e| e.to_string())?;
            if count != 1 {
                return Err("Stem source or library changed during preparation".into());
            }
            guard.check()?;
            tx.commit().map_err(|e| e.to_string())?;
            self.backup_pending = true;
            return Ok(Some(CatalogTrack {
                id,
                last_verified: Some(identity),
            }));
        }
        Ok(track)
    }

    fn stem_track(&self, path: &Path) -> Result<Option<CatalogTrack>, String> {
        let path = path.to_str().ok_or("Invalid stem source path")?;
        let key = library::identity(Path::new(path));
        self.connection
            .query_row(
                "SELECT t.id,s.media_sha256,s.package_key,s.legacy FROM tracks t
             LEFT JOIN track_stems s ON s.track_id=t.id WHERE t.path_key=?1 AND t.path=?2
             AND (SELECT application_id FROM pragma_application_id)=?3
             AND (SELECT user_version FROM pragma_user_version)=?4",
                rusqlite::params![key.to_str(), path, APPLICATION_ID, SCHEMA_VERSION],
                |row| {
                    let id = row.get(0)?;
                    let last_verified =
                        if let Some(media_sha256) = row.get::<_, Option<[u8; 32]>>(1)? {
                            let key = row.get(2)?;
                            let key = if row.get(3)? {
                                PackageKey::Legacy(key)
                            } else {
                                PackageKey::Versioned(key)
                            };
                            Some(StemIdentity { media_sha256, key })
                        } else {
                            None
                        };
                    Ok(CatalogTrack { id, last_verified })
                },
            )
            .optional()
            .map_err(|e| e.to_string())
    }

    fn read_sampler(&self) -> Result<crate::sampler::Preferences, String> {
        let raw:Option<String>=self.connection.query_row("SELECT CASE WHEN length(CAST(value AS BLOB))<=65536 THEN value ELSE '' END FROM library_meta WHERE key='sampler_v1'",[],|r|r.get(0)).optional().map_err(|e|e.to_string())?;
        let Some(raw) = raw else {
            return Ok(Default::default());
        };
        let prefs: crate::sampler::Preferences =
            serde_json::from_str(&raw).map_err(|e| format!("Invalid sampler bank: {e}"))?;
        prefs.validate()?;
        Ok(prefs)
    }
    fn save_sampler(&mut self, prefs: &crate::sampler::Preferences) -> Result<(), String> {
        prefs.validate()?;
        let raw = serde_json::to_string(prefs).map_err(|e| e.to_string())?;
        if raw.len() > 65536 {
            return Err("Sampler bank exceeds 64 KiB".into());
        }
        let tx = self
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
            return Err("Library schema changed; sampler not saved".into());
        }
        cloud_clock::preference(&tx, "sampler_v1", &raw)?;
        tx.commit().map_err(|e| e.to_string())?;
        self.backup_pending = true;
        Ok(())
    }
    fn open(requested: PathBuf) -> Result<(Self, Library, String), String> {
        let (path, legacy) = paths(&requested)?;
        fs::create_dir_all(path.parent().ok_or("Library path has no parent")?)
            .map_err(|e| e.to_string())?;
        // The second lock also excludes a still-running JSON-era application.
        let locks = [lock(&path)?, lock(&legacy)?];
        let exists = path.try_exists().map_err(|e| e.to_string())?;
        let opened = if exists {
            connect(&path, false)
                .map_err(InspectError::Damaged)
                .and_then(|connection| {
                    let catalog = inspect(&connection)?;
                    Ok((connection, catalog))
                })
                .map(Some)
        } else {
            Ok(None)
        };
        let has_backup = side_path(&path, ".bak")
            .try_exists()
            .map_err(|e| e.to_string())?;
        let (mut connection, mut catalog, note) = match opened {
            Ok(Some((connection, Some(catalog)))) => {
                (connection, catalog, "SQLite library restored".to_string())
            }
            Err(InspectError::Preserve(error)) => return Err(error),
            Err(InspectError::Damaged(error)) if !has_backup => {
                return Err(format!(
                    "SQLite library damaged; original preserved: {error}"
                ))
            }
            other => {
                // Drop any empty/uninitialized connection before Windows file replacement.
                drop(other);
                if has_backup {
                    recover(&path)?;
                    let connection = connect(&path, false)?;
                    let catalog = inspect(&connection)
                        .map_err(|e| format!("Recovered database invalid: {e:?}"))?
                        .ok_or("Recovered database empty")?;
                    (
                        connection,
                        catalog,
                        "SQLite library recovered from backup".to_string(),
                    )
                } else {
                    // Validate legacy input BEFORE creating or modifying the database.
                    let (catalog, source) = crate::legacy_catalog::load(&legacy)?;
                    let mut connection = connect(&path, true)?;
                    configure(&connection)?;
                    initialize(&mut connection, &catalog, source)?;
                    let note = if source == "New SQLite library" {
                        source.into()
                    } else {
                        format!("Migrated {source} to SQLite")
                    };
                    (connection, catalog, note)
                }
            }
        };
        configure(&connection)?;
        let version: i32 = connection
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .map_err(|e| e.to_string())?;
        if version < SCHEMA_VERSION {
            backup_to(&connection, &side_path(&path, ".bak"))?;
            let tx = connection
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|e| e.to_string())?;
            if version == 1 {
                create_metadata_schema(&tx)?;
            }
            if version < 3 {
                create_crate_schema(&tx)?;
            }
            if version < 4 {
                create_grid_schema(&tx)?;
            }
            if version < 5 {
                create_hot_cue_schema(&tx)?;
            }
            if version < 6 {
                create_saved_loop_schema(&tx)?;
            }
            if version < 7 {
                add_grid_meter(&tx)?;
            }
            if version < 8 {
                add_grid_meter_changes(&tx)?;
            }
            if version < 9 {
                if version < 3 {
                    // The newly created crate schema already includes parent_id.
                } else {
                    add_crate_hierarchy(&tx)?;
                }
            }
            if version < 10 {
                add_grid_tempo_changes(&tx)?;
            }
            if version < 12 {
                add_grid_base_meter_denominator(&tx)?;
            }
            if version < 13 {
                add_grid_warp_markers(&tx)?;
            }
            if version < 14 {
                add_smart_crate_query(&tx)?;
            }
            if version < 15 {
                create_history_schema(&tx)?;
            }
            if version < 16 {
                create_analysis_schema(&tx)?;
            }
            if version < 17 {
                create_prep_schema(&tx)?;
                catalog.prep_queue = read_prep_queue(&tx)
                    .map_err(|error| format!("Prep queue migration failed: {error:?}"))?;
                catalog.validate()?;
            }
            if version < 18 {
                add_imported_tag_preference(&tx)?;
            }
            if version < 20 {
                add_music_labels(&tx)?;
            }
            if version < 19 {
                add_grid_lock(&tx)?;
            }
            if version < 21 {
                gigs::schema(&tx)?;
            }
            if version < 22 {
                local_keys::schema(&tx)?;
            }
            if version < 23 {
                chords::schema(&tx)?;
            }
            if version < 24 {
                crate_order::schema(&tx)?;
            }
            if version < 25 {
                hooks::schema(&tx)?;
            }
            if version < 26 {
                portable::schema(&tx)?;
            }
            if version < 27 {
                smart_playlists::schema(&tx)?;
            }
            if version < 28 {
                prepare_tags::schema(&tx)?;
            }
            if version < 29 {
                smart_playlists::bpm_sequence_schema(&tx)?;
            }
            if version < 30 {
                smart_playlists::entry_metadata_schema(&tx)?;
            }
            if version < 31 {
                smart_playlists::energy_flow_schema(&tx)?;
            }
            if version < 32 {
                smart_playlists::harmonic_schema(&tx)?;
            }
            if version < 33 {
                add_detected_beats(&tx)?;
            }
            if version < 34 {
                smart_playlists::genre_schema(&tx)?;
            }
            if version < 35 {
                smart_playlists::mood_schema(&tx)?;
            }
            if version < 36 {
                smart_playlists::rating_filter_schema(&tx)?;
            }
            if version < 37 {
                smart_playlists::filters::schema(&tx)?;
            }
            if version < 38 {
                prepare_tags::color_schema(&tx)?;
            }
            if version < 39 {
                prepare_tags::rating_schema(&tx)?;
            }
            if version < 40 {
                smart_playlists::scope_schema(&tx)?;
            }
            if version < 41 {
                mix_history::schema(&tx)?;
            }
            if (41..47).contains(&version) {
                tx.execute_batch("ALTER TABLE mix_sessions ADD COLUMN interrupted INTEGER NOT NULL DEFAULT 0 CHECK(interrupted IN (0,1));").map_err(|e|e.to_string())?;
            }
            if version < 42 {
                mix_history::retention_schema(&tx)?;
            }
            if version < 43 {
                mix_history::event_schema(&tx)?;
            }
            if (43..46).contains(&version) {
                tx.execute_batch("ALTER TABLE mix_loads ADD COLUMN first_play_ms INTEGER;")
                    .map_err(|e| e.to_string())?;
            }
            if (43..45).contains(&version) {
                tx.execute_batch("ALTER TABLE mix_handoffs ADD COLUMN tempo_delta REAL;
                    ALTER TABLE mix_handoffs ADD COLUMN quality INTEGER CHECK(quality BETWEEN 0 AND 100);
                    ALTER TABLE mix_handoffs ADD COLUMN phrase_aligned INTEGER;
                    ALTER TABLE mix_handoffs ADD COLUMN overloaded INTEGER;
                    ALTER TABLE mix_handoffs ADD COLUMN balance_db REAL;").map_err(|e| e.to_string())?;
            }
            if version == 43 {
                tx.execute_batch("ALTER TABLE mix_loads ADD COLUMN energy INTEGER CHECK(energy BETWEEN 0 AND 100);").map_err(|e| e.to_string())?;
            }
            if version == 41 {
                tx.execute_batch("ALTER TABLE mix_sessions ADD COLUMN venue TEXT;
                    ALTER TABLE mix_sessions ADD COLUMN listeners INTEGER CHECK(listeners BETWEEN 0 AND 2147483647);")
                    .map_err(|e| e.to_string())?;
            }
            prepare_tags::added_date_schema(&tx)?;
            if (27..49).contains(&version) {
                smart_playlists::capacity::migrate(&tx)?;
            }
            create_stem_schema(&tx)?;
            tx.pragma_update(None, "user_version", SCHEMA_VERSION)
                .map_err(|e| e.to_string())?;
            tx.commit().map_err(|e| e.to_string())?;
        }
        let pending: std::collections::HashMap<_, _> = catalog
            .tracks
            .iter()
            .filter(|t| t.metadata.needs_refresh(&t.path))
            .map(|t| (t.id, t.metadata.clone()))
            .collect();
        let mut library = Library::restore(catalog)?;
        let mut store = Self {
            last_checkpoint: None,
            checkpoint_empty: true,
            backup_pending: false,
            has_tracks: library.len() > 0,
            backfill_error: None,
            path,
            connection,
            _locks: locks,
        };
        mix_history::recover_interrupted(&mut store)?;
        let enriched = library.catalog();
        if enriched
            .tracks
            .iter()
            .any(|t| pending.get(&t.id).is_some_and(|old| old != &t.metadata) && t.metadata.scanned)
        {
            // Reading succeeded. Optional enrichment persistence must not hide that catalog.
            store.backfill_error = store.save(&enriched).err();
            if store.backfill_error.is_none() {
                library.acknowledge(library.revision());
            }
        }
        Ok((store, library, note))
    }

    fn checkpoint(&mut self, force: bool) -> Result<(), String> {
        let due = force
            || self.last_checkpoint.is_none()
            || (self.backup_pending
                && (self
                    .last_checkpoint
                    .is_some_and(|t| t.elapsed() >= CHECKPOINT_INTERVAL)
                    || (self.checkpoint_empty && self.has_tracks)));
        if !due {
            return Ok(());
        }
        let catalog = inspect(&self.connection)
            .map_err(|e| format!("Cannot checkpoint damaged catalog: {e:?}"))?
            .ok_or("Catalog not initialized")?;
        backup_to(&self.connection, &side_path(&self.path, ".bak"))?;
        self.checkpoint_empty = catalog.tracks.is_empty();
        self.last_checkpoint = Some(Instant::now());
        self.backup_pending = false;
        Ok(())
    }
    fn read_quantize_preferences(&self) -> Result<QuantizePreferences, String> {
        let value: Option<String> = self
            .connection
            .query_row(QUANTIZE_PREFS_QUERY, [], |row| row.get(0))
            .optional()
            .map_err(|e| e.to_string())?;
        let Some(value) = value else {
            return Ok(QuantizePreferences::default());
        };
        let preferences: QuantizePreferences = serde_json::from_str(&value)
            .map_err(|e| format!("Invalid Quantize preferences: {e}"))?;
        preferences.validate()?;
        Ok(preferences)
    }
    #[cfg(test)]
    fn save_delta(&mut self, delta: &crate::library::CatalogDelta) -> Result<(), String> {
        self.save_state(delta, None)
    }
    fn read_output_routes(&self) -> Result<OutputRoutes, String> {
        let value: Option<String> = self
            .connection
            .query_row(OUTPUT_ROUTES_QUERY, [], |r| r.get(0))
            .optional()
            .map_err(|e| e.to_string())?;
        let Some(value) = value else {
            return Ok(OutputRoutes::default());
        };
        let profiles: OutputRoutes = serde_json::from_str(&value)
            .map_err(|e| format!("Invalid audio output profiles: {e}"))?;
        profiles.validate()?;
        Ok(profiles)
    }
    fn read_deck_session(&self, library: &Library) -> Result<DeckSession, String> {
        let value: Option<String> = self
            .connection
            .query_row(DECK_SESSION_QUERY, [], |row| row.get(0))
            .optional()
            .map_err(|error| error.to_string())?;
        let Some(value) = value else {
            return Ok(DeckSession::default());
        };
        if value.is_empty() {
            return Err("Saved deck session is empty or exceeds size limit".into());
        }
        let session: DeckSession = serde_json::from_str(&value)
            .map_err(|error| format!("Invalid saved deck session: {error}"))?;
        session.validate()?;
        if session
            .decks
            .iter()
            .flatten()
            .any(|id| library.track_by_id(*id).is_none())
        {
            return Err("Saved deck session references an unknown library track".into());
        }
        Ok(session)
    }
    #[cfg(test)]
    fn save_state(
        &mut self,
        delta: &crate::library::CatalogDelta,
        preferences: Option<QuantizePreferences>,
    ) -> Result<(), String> {
        self.save_all_state(delta, preferences, None)
    }
    #[cfg(test)]
    fn save_all_state(
        &mut self,
        delta: &crate::library::CatalogDelta,
        preferences: Option<QuantizePreferences>,
        output: Option<OutputRoute>,
    ) -> Result<(), String> {
        self.save_session_state(delta, preferences, output, None)
    }
    fn read_fx_preferences(&self) -> Result<crate::delay_fx::FxPreferences, String> {
        let raw:Option<String>=self.connection.query_row("SELECT CASE WHEN length(CAST(value AS BLOB))<=8192 THEN value ELSE '' END FROM library_meta WHERE key='delay_fx_v1'",[],|r|r.get(0)).optional().map_err(|e|e.to_string())?;
        let Some(raw) = raw else {
            return Ok(Default::default());
        };
        let state: crate::delay_fx::FxPreferences = serde_json::from_str(&raw)
            .map_err(|e| format!("Invalid saved delay preferences: {e}"))?;
        state.validate()?;
        Ok(state)
    }
    #[cfg(test)]
    fn save_session_state(
        &mut self,
        delta: &crate::library::CatalogDelta,
        preferences: Option<QuantizePreferences>,
        output: Option<OutputRoute>,
        fx: Option<crate::delay_fx::FxPreferences>,
    ) -> Result<(), String> {
        self.save_session_state_with_decks(delta, preferences, output, fx, None)
    }
    #[cfg(test)]
    fn save_session_state_with_decks(
        &mut self,
        delta: &crate::library::CatalogDelta,
        preferences: Option<QuantizePreferences>,
        output: Option<OutputRoute>,
        fx: Option<crate::delay_fx::FxPreferences>,
        deck_session: Option<DeckSession>,
    ) -> Result<(), String> {
        self.save_session_state_with_columns(delta, preferences, output, fx, deck_session, None)
    }
    fn read_table_columns(&self) -> Result<crate::table_columns::TableColumns, String> {
        read_library_columns(&self.connection)
    }
    fn save_session_state_with_columns(
        &mut self,
        delta: &crate::library::CatalogDelta,
        preferences: Option<QuantizePreferences>,
        output: Option<OutputRoute>,
        fx: Option<crate::delay_fx::FxPreferences>,
        deck_session: Option<DeckSession>,
        columns: Option<crate::table_columns::TableColumns>,
    ) -> Result<(), String> {
        let columns_json = columns
            .map(|columns| {
                columns.validate()?;
                serde_json::to_string(&columns).map_err(|e| e.to_string())
            })
            .transpose()?;
        let fx_json = fx
            .map(|value| -> Result<String, String> {
                value.validate()?;
                let json = serde_json::to_string(&value).map_err(|e| e.to_string())?;
                if json.len() > 8192 {
                    return Err("Delay preferences exceed size limit".into());
                }
                Ok(json)
            })
            .transpose()?;
        let deck_session_json = deck_session
            .map(|session| -> Result<String, String> {
                session.validate()?;
                let json = serde_json::to_string(&session).map_err(|error| error.to_string())?;
                if json.len() > 256 {
                    return Err("Saved deck session exceeds size limit".into());
                }
                Ok(json)
            })
            .transpose()?;
        let output_json = output
            .map(|route| -> Result<String, String> {
                let mut profiles = self.read_output_routes()?;
                profiles.update(route)?;
                let json = serde_json::to_string(&profiles).map_err(|e| e.to_string())?;
                if json.len() > MAX_ROUTES_BYTES {
                    return Err("Audio output profiles exceed size limit".into());
                }
                Ok(json)
            })
            .transpose()?;
        let preferences_json = preferences
            .map(|p| {
                p.validate()?;
                serde_json::to_string(&p).map_err(|e| e.to_string())
            })
            .transpose()?;
        if delta.gigs.is_empty()
            && delta.cloud_edit.is_none()
            && delta.tracks.is_empty()
            && delta.prep_queue.is_none()
            && delta.crates.is_none()
            && delta.memberships.is_empty()
            && delta.history.is_empty()
            && preferences.is_none()
            && output_json.is_none()
            && fx_json.is_none()
            && deck_session_json.is_none()
            && columns_json.is_none()
        {
            return self.checkpoint(true);
        }
        Catalog {
            gigs: Default::default(),
            prep_queue: Vec::new(),
            version: 1,
            tracks: delta.tracks.clone(),
            crates: Default::default(),
            history: Vec::new(),
        }
        .validate()?;
        self.checkpoint(false)?;
        let tx = self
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
            return Err("Library schema changed; original preserved".into());
        }
        cloud_tracks::remove(&tx, delta)?;
        let changed_ids: HashSet<_> = delta.tracks.iter().map(|track| track.id).collect();
        let mut final_path_keys = HashSet::with_capacity(delta.tracks.len());
        let mut existing_paths = HashMap::with_capacity(delta.tracks.len());
        let mut relocating_ids = Vec::new();
        let mut meta = tx
            .prepare(UPSERT_TRACK_METADATA)
            .map_err(|e| e.to_string())?;
        for track in &delta.tracks {
            let path = track
                .path
                .to_str()
                .ok_or("Library path is not valid UTF-8")?;
            let key = library::identity(&track.path);
            let key = key.to_str().ok_or("Invalid path identity")?;
            if !final_path_keys.insert(key.to_owned()) {
                return Err("Delta contains duplicate track paths".into());
            }
            let existing: Option<String> = tx
                .query_row("SELECT path FROM tracks WHERE id=?1", [track.id], |r| {
                    r.get(0)
                })
                .optional()
                .map_err(|e| e.to_string())?;
            let owner: Option<i32> = tx
                .query_row("SELECT id FROM tracks WHERE path_key=?1", [key], |row| {
                    row.get(0)
                })
                .optional()
                .map_err(|e| e.to_string())?;
            if owner.is_some_and(|owner| owner != track.id && !changed_ids.contains(&owner)) {
                return Err("Replacement path already belongs to another library track".into());
            }
            if existing.as_ref().is_some_and(|old| old != path) {
                relocating_ids.push(track.id);
            }
            existing_paths.insert(track.id, existing);
        }
        for id in relocating_ids {
            tx.execute(
                "UPDATE tracks SET path_key=?2 WHERE id=?1",
                rusqlite::params![id, format!("\0relocation:{id}")],
            )
            .map_err(|e| e.to_string())?;
        }
        let mut added = 0;
        for track in &delta.tracks {
            let path = track
                .path
                .to_str()
                .ok_or("Library path is not valid UTF-8")?;
            let existing = existing_paths.remove(&track.id).flatten();
            let key = library::identity(&track.path);
            let key = key.to_str().ok_or("Invalid path identity")?;
            match existing {
                Some(old) if old != path => {
                    tx.execute(
                        "UPDATE tracks SET path=?2,path_key=?3 WHERE id=?1",
                        rusqlite::params![track.id, path, key],
                    )
                    .map_err(|e| e.to_string())?;
                }
                Some(_) => (),
                None => {
                    added += 1;
                    tx.execute(
                        "INSERT INTO tracks(id,path,path_key) VALUES(?1,?2,?3)",
                        rusqlite::params![track.id, path, key],
                    )
                    .map_err(|e| e.to_string())?;
                }
            }
            write_metadata_row(&mut meta, track)?;
            write_analysis(&tx, track)?;
            // Fixed-size cue/loop sets keep per-track writes bounded, independent of catalog size.
            for sql in [
                "DELETE FROM track_grids WHERE track_id=?1",
                "DELETE FROM track_hot_cues WHERE track_id=?1",
                "DELETE FROM track_saved_loops WHERE track_id=?1",
            ] {
                tx.execute(sql, [track.id]).map_err(|e| e.to_string())?;
            }
        }
        drop(meta);
        cloud_tracks::write(&tx, delta)?;
        cloud_clock::write(&tx, &delta.edit_times)?;
        if added > 0 {
            let count: i64 = tx
                .query_row("SELECT COUNT(*) FROM tracks", [], |r| r.get(0))
                .map_err(|e| e.to_string())?;
            if count > library::MAX_TRACKS as i64 {
                return Err("Library track limit exceeded".into());
            }
        }
        write_grids_rows(&tx, &delta.tracks)?;
        write_hot_cues_rows(&tx, &delta.tracks)?;
        write_saved_loops_rows(&tx, &delta.tracks)?;
        if let Some(crates) = &delta.crates {
            let previous: String = tx
                .query_row(
                    "SELECT value FROM library_meta WHERE key='last_crate_id'",
                    [],
                    |row| row.get(0),
                )
                .map_err(|e| e.to_string())?;
            let previous: i32 = previous.parse().map_err(|_| "Invalid crate ID sequence")?;
            if crates.last_id < previous || crates.last_id == i32::MAX {
                return Err("Invalid crate ID sequence".into());
            }
            let mut ids = HashSet::new();
            for (id, name, parent_id, smart_query) in &crates.entries {
                if *id <= 0 || *id > crates.last_id || !ids.insert(*id) {
                    return Err("Invalid crate identity".into());
                }
                if parent_id.is_some_and(|parent| parent <= 0 || parent == *id) {
                    return Err("Invalid crate parent identity".into());
                }
                if let Some(name) = name {
                    crate::crates::CrateCatalog {
                        last_id: crates.last_id,
                        entries: vec![crate::crates::Crate {
                            id: *id,
                            name: name.clone(),
                            parent_id: None,
                            smart_query: None,
                            tracks: HashSet::new(),
                        }],
                    }
                    .validate(&HashSet::new())?;
                }
                if let Some(query) = smart_query {
                    if (crate::crates::CrateCatalog {
                        last_id: crates.last_id,
                        entries: vec![crate::crates::Crate {
                            id: *id,
                            name: name.clone().unwrap_or_else(|| format!("Smart {id}")),
                            parent_id: None,
                            smart_query: Some(query.clone()),
                            tracks: HashSet::new(),
                        }],
                    })
                    .validate(&HashSet::new())
                    .is_err()
                    {
                        return Err("Invalid smart crate query".into());
                    }
                }
            }
            // Reserve temporary keys for changed rows before applying the bounded delta. A NUL-prefixed
            // key cannot be produced by a valid crate name and exists only inside this transaction.
            for (id, _, _, _) in &crates.entries {
                tx.execute(
                    "UPDATE crates SET name_key=char(0)||CAST(id AS TEXT),parent_id=NULL WHERE id=?1",
                    [id],
                )
                .map_err(|e| e.to_string())?;
            }
            let mut changed: Vec<_> = crates.entries.iter().collect();
            changed.sort_by_key(|(id, _, _, _)| *id);
            for (id, name, _, smart_query) in &changed {
                if let Some(name) = name {
                    tx.execute("INSERT INTO crates(id,name,name_key,smart_query) VALUES(?1,?2,?3,?4) ON CONFLICT(id) DO UPDATE SET name=excluded.name,name_key=excluded.name_key,smart_query=excluded.smart_query", rusqlite::params![id, name, crate::crates::name_key(name), smart_query]).map_err(|e| e.to_string())?;
                }
            }
            for (id, name, parent, _) in &changed {
                if name.is_some() && parent.is_some() {
                    tx.execute(
                        "UPDATE crates SET parent_id=?2 WHERE id=?1",
                        rusqlite::params![id, parent],
                    )
                    .map_err(|e| e.to_string())?;
                }
            }
            for (id, name, _, _) in changed.iter().rev() {
                if name.is_none() {
                    tx.execute("DELETE FROM crate_set_order WHERE crate_id=?1", [id])
                        .map_err(|e| e.to_string())?;
                    tx.execute("DELETE FROM crates WHERE id=?1", [id])
                        .map_err(|e| e.to_string())?;
                    let clock = library::cloud_tracks::Document::Playlist(*id).clock_key();
                    tx.execute("DELETE FROM library_meta WHERE key=?1", [clock])
                        .map_err(|e| e.to_string())?;
                }
            }
            let count: i64 = tx
                .query_row("SELECT COUNT(*) FROM crates", [], |row| row.get(0))
                .map_err(|e| e.to_string())?;
            if count > crate::crates::MAX_CRATES as i64 {
                return Err("Crate limit exceeded".into());
            }
            let mut statement = tx
                .prepare("SELECT id,parent_id FROM crates")
                .map_err(|e| e.to_string())?;
            let parents = statement
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .map_err(|e| e.to_string())?
                .collect::<Result<HashMap<_, _>, _>>()
                .map_err(|e| e.to_string())?;
            crate::crates::validate_hierarchy(&parents)?;
            tx.execute(
                "UPDATE library_meta SET value=?1 WHERE key='last_crate_id'",
                [crates.last_id.to_string()],
            )
            .map_err(|e| e.to_string())?;
        }
        for &(crate_id, track_id, present) in &delta.memberships {
            if crate_id <= 0 || crate_id == i32::MAX || track_id <= 0 || track_id == i32::MAX {
                return Err("Invalid crate membership identity".into());
            }
            let valid: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM crates WHERE id=?1) AND EXISTS(SELECT 1 FROM tracks WHERE id=?2)",
                    rusqlite::params![crate_id, track_id],
                    |row| row.get(0),
                ).map_err(|e| e.to_string())?;
            if !valid {
                return Err("Invalid crate membership identity".into());
            }
            let sql = if present {
                "INSERT INTO crate_tracks(crate_id,track_id) VALUES(?1,?2) ON CONFLICT(crate_id,track_id) DO NOTHING"
            } else {
                "DELETE FROM crate_tracks WHERE crate_id=?1 AND track_id=?2"
            };
            tx.execute(sql, rusqlite::params![crate_id, track_id])
                .map_err(|e| e.to_string())?;
            if !present {
                tx.execute(
                    "DELETE FROM crate_set_order WHERE crate_id=?1 AND track_id=?2",
                    rusqlite::params![crate_id, track_id],
                )
                .map_err(|e| e.to_string())?;
            }
        }
        if let Some(crates) = &delta.crates {
            for (id, order) in &crates.orders {
                crate_order::write_order(&tx, *id, order)?;
            }
        }
        let mut history_ids = HashSet::new();
        for (track_id, entry) in &delta.history {
            if *track_id <= 0
                || *track_id == i32::MAX
                || !history_ids.insert(*track_id)
                || entry.as_ref().is_some_and(|entry| {
                    entry.track_id != *track_id
                        || entry.last_played_ms > i64::MAX as u64
                        || entry.play_count == 0
                        || entry.last_deck > 1
                })
            {
                return Err("Invalid playback history entry".into());
            }
            let exists: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM tracks WHERE id=?1)",
                    [track_id],
                    |row| row.get(0),
                )
                .map_err(|e| e.to_string())?;
            if !exists {
                return Err("Playback history references an unknown track".into());
            }
            if let Some(entry) = entry {
                write_history_rows(&tx, std::slice::from_ref(entry))?;
            } else {
                tx.execute("DELETE FROM track_history WHERE track_id=?1", [track_id])
                    .map_err(|e| e.to_string())?;
            }
        }
        let history_count: i64 = tx
            .query_row("SELECT COUNT(*) FROM track_history", [], |row| row.get(0))
            .map_err(|e| e.to_string())?;
        if history_count > library::MAX_TRACKS as i64 {
            return Err("Playback history limit exceeded".into());
        }
        gigs::save_delta(&tx, &delta.gigs)?;
        if let Some(ids) = &delta.prep_queue {
            write_prep_queue(&tx, ids)?;
        }
        if let Some(session) = deck_session {
            for track_id in session.decks.into_iter().flatten() {
                let exists: bool = tx
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM tracks WHERE id=?1)",
                        [track_id],
                        |row| row.get(0),
                    )
                    .map_err(|error| error.to_string())?;
                if !exists {
                    return Err("Saved deck session references an unknown library track".into());
                }
            }
        }
        if let Some(json) = preferences_json {
            cloud_clock::preference(&tx, "quantize_preferences_v1", &json)?;
        }
        if let Some(json) = output_json {
            cloud_clock::preference(&tx, "audio_output_routes_v1", &json)?;
        }
        if let Some(json) = fx_json {
            cloud_clock::preference(&tx, "delay_fx_v1", &json)?;
        }
        if let Some(json) = deck_session_json {
            tx.execute(
                "INSERT INTO library_meta(key,value) VALUES('deck_session_v1',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                [json],
            )
            .map_err(|error| error.to_string())?;
        }
        if let Some(json) = columns_json {
            cloud_clock::preference(&tx, "track_columns_v1", &json)?;
        }
        tx.commit().map_err(|e| e.to_string())?;
        self.has_tracks = self.has_tracks || added > 0;
        self.backup_pending = true;
        Ok(())
    }
    fn save(&mut self, catalog: &Catalog) -> Result<(), String> {
        catalog.validate()?;
        if catalog.tracks.iter().any(|t| t.path.to_str().is_none()) {
            return Err("Library path is not valid UTF-8".into());
        }
        // A complete SQLite backup of the previous committed state, never a raw live-file copy.
        inspect(&self.connection)
            .map_err(|e| format!("Cannot save damaged catalog: {e:?}"))?
            .ok_or("Catalog not initialized")?;
        backup_to(&self.connection, &side_path(&self.path, ".bak"))?;
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| e.to_string())?;
        write_tracks(&transaction, catalog)?;
        transaction.commit().map_err(|e| e.to_string())?;
        self.has_tracks = !catalog.tracks.is_empty();
        self.last_checkpoint = None;
        self.backup_pending = true;
        Ok(())
    }
}

pub(crate) mod mix_export;
pub(crate) mod mix_history;
pub(crate) mod mix_restore;
pub(crate) type MixRestoreReply = Result<(usize, usize), String>;
mod mixer_session;
use crate::playback::mixer_routing::Session as MixerSession;
pub struct LoadedLibrary {
    pub stem_mode: Result<StemMode, String>,
    pub mixer: Result<Option<MixerSession>, String>,
    pub sampler_patterns: Result<crate::sampler::phrase::Patterns, String>,
    pub sampler_preferences: Result<crate::sampler::Preferences, String>,
    pub table_columns: Result<crate::table_columns::TableColumns, String>,
    pub startup_audio: Result<crate::audio_devices::StartupSelection, String>,
    pub fx_preferences: Result<crate::delay_fx::FxPreferences, String>,
    pub deck_session: Result<DeckSession, String>,
    pub library: Library,
    pub note: String,
    pub backfill_error: Option<String>,
    pub quantize_preferences: QuantizePreferences,
    pub preference_warning: Option<String>,
    pub output_routes: Result<OutputRoutes, String>,
}
pub enum Event {
    SamplerSaved(Result<Box<crate::sampler::Preferences>, String>),
    StartupAudioSaved(Result<crate::audio_devices::StartupSelection, String>),
    Loaded(Result<Box<LoadedLibrary>, String>),
    Saved(Result<(), String>),
    CheckpointFailed(String),
}
enum Command {
    #[cfg(test)]
    PauseStorage(Receiver<()>),
    StemIdentity(
        PathBuf,
        Option<(i32, Box<PackageProof>)>,
        StemGuard,
        mpsc::Sender<Result<Option<CatalogTrack>, String>>,
    ),
    TrackGain(
        std::sync::Arc<Path>,
        Option<f64>,
        std::sync::mpsc::Sender<Result<Option<f64>, String>>,
    ),
    PhraseGuide(phrase_guide::Request),
    AutoCues(auto_cues::Request),
    TrackStructure(track_structure::Request),
    MixHeader(mix_history::SessionHeader, mpsc::Sender<Result<(), String>>),
    MixRestore(mix_restore::Archive, mpsc::Sender<MixRestoreReply>),
    MixRecording(String, PathBuf, mpsc::Sender<Result<(), String>>),
    MixLoads(String, u32, bool, mpsc::Sender<mix_history::LoadReply>),
    MixPage(
        mix_history::SessionQuery,
        Option<mix_history::Cursor>,
        mpsc::Sender<mix_history::PageReply>,
    ),
    MixTotals(i32, mpsc::Sender<mix_history::TotalsReply>),
    MixReplay(String, mpsc::Sender<mix_history::ReplayReply>),
    MixBreakdown(
        String,
        mix_history::Breakdown,
        u32,
        mpsc::Sender<mix_history::BreakdownReply>,
    ),
    MixDelete(
        String,
        Option<PathBuf>,
        mix_history::SessionQuery,
        mpsc::Sender<mix_history::PageReply>,
    ),
    MixLimit(
        i32,
        mix_history::SessionQuery,
        mpsc::Sender<mix_history::PageReply>,
    ),
    SaveMixer(
        Box<(Option<MixerSession>, MixerSession)>,
        std::sync::mpsc::Sender<Result<(), String>>,
    ),
    Pattern(Box<sampler_patterns::Write>),
    CloudSettings(cloud_settings::Write),
    Portable(portable::Request),
    PrepareGrid(Box<PrepareGridWrite>),
    PrepareTags(Box<prepare_tags::Write>),
    CueTrim(Box<cue_trim::CueTrimWrite>),
    Order(crate_order::Request),
    SmartPlaylist(smart_playlists::Request),
    Hooks(hooks::Request),
    LocalKey(Box<local_keys::LocalKeyRequest>),
    Chord(Box<chords::ChordRequest>),
    SaveSampler(
        crate::sampler::Preferences,
        Option<mpsc::Sender<Result<(), String>>>,
    ),
    SaveStemMode(StemMode, mpsc::Sender<Result<(), String>>),
    SaveStartupAudio(crate::audio_devices::StartupSelection),
    #[cfg(test)]
    Save(Catalog),
    #[cfg(test)]
    Close(Option<Catalog>),
    SaveDelta(
        crate::library::CatalogDelta,
        Option<QuantizePreferences>,
        Option<OutputRoute>,
        Option<crate::delay_fx::FxPreferences>,
        Option<DeckSession>,
        Option<crate::table_columns::TableColumns>,
    ),
    CloseDelta(
        Option<crate::library::CatalogDelta>,
        Option<QuantizePreferences>,
        Option<OutputRoute>,
        Option<crate::delay_fx::FxPreferences>,
        Option<DeckSession>,
        Option<crate::table_columns::TableColumns>,
    ),
}
pub struct Worker {
    requested_path: PathBuf,
    tx: SyncSender<Command>,
    pub events: Receiver<Event>,
    #[cfg(test)]
    pub(crate) stem_queue: Receiver<StemQueueEvent>,
    join: JoinHandle<Result<(), String>>,
}

#[cfg(test)]
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum StemQueueEvent {
    Full,
    Enqueued,
}

struct StemBindings {
    path: PathBuf,
    tx: SyncSender<Command>,
    generation: Weak<()>,
    #[cfg(test)]
    events: mpsc::Sender<StemQueueEvent>,
}

#[derive(Clone)]
struct StemGuard {
    generation: Weak<()>,
    cancel: Arc<AtomicBool>,
}

impl StemGuard {
    fn check(&self) -> Result<(), &'static str> {
        if self.cancel.load(Ordering::Acquire) {
            return Err("Cancelled");
        }
        if self.generation.strong_count() == 0 {
            return Err("Stem catalog closed");
        }
        Ok(())
    }
}

impl StemBindings {
    fn request(
        &self,
        path: &Path,
        update: Option<(i32, Box<PackageProof>)>,
        cancel: Arc<AtomicBool>,
    ) -> Result<Option<CatalogTrack>, Box<dyn std::error::Error>> {
        const RETRY: Duration = Duration::from_millis(10);
        let guard = StemGuard {
            generation: self.generation.clone(),
            cancel,
        };
        let (reply, result) = mpsc::channel();
        #[cfg(test)]
        let writing = update.is_some();
        let mut command = Command::StemIdentity(path.to_owned(), update, guard.clone(), reply);
        #[cfg(test)]
        let mut report_full = writing;
        // Only the stem worker waits. Keep the one-slot queue and let cancellation
        // interrupt both admission and the wait for an already queued command.
        loop {
            guard.check()?;
            match self.tx.try_send(command) {
                Ok(()) => {
                    #[cfg(test)]
                    if writing {
                        let _ = self.events.send(StemQueueEvent::Enqueued);
                    }
                    break;
                }
                Err(mpsc::TrySendError::Full(pending)) => {
                    #[cfg(test)]
                    if report_full {
                        let _ = self.events.send(StemQueueEvent::Full);
                        report_full = false;
                    }
                    command = pending;
                    thread::sleep(RETRY);
                }
                Err(mpsc::TrySendError::Disconnected(_)) => {
                    return Err("Stem catalog closed".into())
                }
            }
        }
        loop {
            guard.check()?;
            match result.recv_timeout(RETRY) {
                Ok(track) => {
                    guard.check()?;
                    return Ok(track?);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(e) => return Err(e.into()),
            }
        }
    }
}

impl StemCatalog for StemBindings {
    fn find(&self, path: &Path) -> Result<Option<CatalogTrack>, Box<dyn std::error::Error>> {
        self.request(path, None, Arc::default())
    }

    fn find_cancellable(
        &self,
        path: &Path,
        cancel: &Arc<AtomicBool>,
    ) -> Result<Option<CatalogTrack>, Box<dyn std::error::Error>> {
        self.request(path, None, cancel.clone())
    }

    fn seek_index(&self, id: i32, path: &Path, identity: StemIdentity) -> Option<Vec<u8>> {
        let _active = self.generation.upgrade()?;
        let key = drdjpro_ui_spike::prepared_stems::StemProfile::LOSSLESS
            .package_key(&identity.media_sha256);
        if identity.key != PackageKey::Versioned(key) {
            return None;
        }
        stem_pages::read(&self.path, &identity.media_sha256, Some((id, path)))
    }

    fn bind(
        &self,
        id: i32,
        path: &Path,
        stems: &PreparedStems,
        cancel: &Arc<AtomicBool>,
    ) -> Result<(), Box<dyn std::error::Error>> {
        self.request(path, Some((id, Box::new(stems.proof()))), cancel.clone())?;
        Ok(())
    }
}

impl Worker {
    /// Hold the actual storage loop and optionally occupy its one pending slot.
    #[cfg(test)]
    pub(crate) fn pause_storage(&self, fill_queue: bool) -> mpsc::Sender<()> {
        let (release, wait) = mpsc::channel();
        self.tx.send(Command::PauseStorage(wait)).unwrap();
        if fill_queue {
            self.tx
                .send(Command::PauseStorage(mpsc::channel().1))
                .unwrap();
        }
        release
    }

    pub(crate) fn cloud_library_path(&self) -> Result<PathBuf, String> {
        paths(&self.requested_path).map(|p| p.0)
    }
    pub(crate) fn track_gain(
        &self,
        path: std::sync::Arc<Path>,
        gain: Option<f64>,
    ) -> Result<Receiver<Result<Option<f64>, String>>, String> {
        let (reply, result) = std::sync::mpsc::channel();
        self.tx
            .try_send(Command::TrackGain(path, gain, reply))
            .map_err(|e| e.to_string())?;
        Ok(result)
    }
    pub(crate) fn flush_mixer(
        &self,
        before: Option<MixerSession>,
        after: MixerSession,
    ) -> Result<(), String> {
        let (reply, result) = std::sync::mpsc::channel();
        self.tx
            .send(Command::SaveMixer(Box::new((before, after)), reply))
            .map_err(|e| e.to_string())?;
        result.recv().map_err(|e| e.to_string())?
    }
    pub fn save_sampler(&self, prefs: crate::sampler::Preferences) -> Result<(), String> {
        self.tx
            .try_send(Command::SaveSampler(prefs, None))
            .map_err(|e| e.to_string())
    }
    pub fn flush_sampler(&self, prefs: crate::sampler::Preferences) -> Result<(), String> {
        let (tx, rx) = mpsc::channel();
        self.tx
            .send(Command::SaveSampler(prefs, Some(tx)))
            .map_err(|e| e.to_string())?;
        rx.recv_timeout(std::time::Duration::from_secs(10))
            .map_err(|e| e.to_string())?
    }

    pub fn save_startup_audio(
        &self,
        selection: crate::audio_devices::StartupSelection,
    ) -> Result<(), String> {
        selection.validate()?;
        self.tx
            .try_send(Command::SaveStartupAudio(selection))
            .map_err(|e| format!("Startup audio save unavailable: {e}"))
    }
    pub fn start(path: PathBuf) -> Result<Self, String> {
        Self::start_with_checkpoint_interval(path, CHECKPOINT_INTERVAL)
    }
    fn start_with_checkpoint_interval(path: PathBuf, interval: Duration) -> Result<Self, String> {
        let requested_path = path.clone();
        let (tx, rx) = mpsc::sync_channel(1);
        let stem_tx = tx.clone();
        #[cfg(test)]
        let (stem_events, stem_queue) = mpsc::channel();
        let (events_tx, events) = mpsc::channel();
        let join = thread::Builder::new()
            .name("library-storage".into())
            .spawn(move || {
                let (mut store, mut library, note) = match Store::open(path) {
                    Ok(loaded) => loaded,
                    Err(error) => {
                        let _ = events_tx.send(Event::Loaded(Err(error.clone())));
                        return Err(error);
                    }
                };
                let (quantize_preferences, preference_warning) =
                    match store.read_quantize_preferences() {
                        Ok(prefs) => (prefs, None),
                        Err(error) => (QuantizePreferences::default(), Some(error)),
                    };
                let deck_session = store.read_deck_session(&library);
                library.stem_catalog = Some(Arc::new(StemBindings {
                    path: store.path.clone(),
                    tx: stem_tx,
                    generation: Arc::downgrade(&library.stem_generation),
                    #[cfg(test)]
                    events: stem_events,
                }));
                let loaded = LoadedLibrary {
                    stem_mode: stem_mode::read(&store.connection),
                    sampler_patterns: sampler_patterns::read(&store.connection),
                    table_columns: store.read_table_columns(),
                    startup_audio: startup_selection(&store.connection),
                    fx_preferences: store.read_fx_preferences(),
                    mixer: mixer_session::read(&store.connection),
                    sampler_preferences: store.read_sampler(),
                    deck_session,
                    library,
                    note,
                    backfill_error: store.backfill_error.take(),
                    quantize_preferences,
                    preference_warning,
                    output_routes: store.read_output_routes(),
                };
                if events_tx.send(Event::Loaded(Ok(Box::new(loaded)))).is_err() {
                    return Ok(());
                }
                let mut retry_wait = false;
                loop {
                    let timeout = if !retry_wait && store.backup_pending {
                        store
                            .last_checkpoint
                            .map_or(interval, |time| interval.saturating_sub(time.elapsed()))
                    } else {
                        interval
                    };
                    let command = match rx.recv_timeout(timeout) {
                        Ok(command) => command,
                        Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            if store.backup_pending {
                                let result = store.checkpoint(true);
                                retry_wait = result.is_err();
                                if let Err(error) = result {
                                    let _ = events_tx.send(Event::CheckpointFailed(error));
                                }
                            }
                            continue;
                        }
                    };
                    match command {
                        #[cfg(test)]
                        Command::PauseStorage(wait) => {
                            let _ = wait.recv();
                        }
                        Command::StemIdentity(path, update, guard, reply) => {
                            let _ = reply.send(store.stem_identity(&path, update, &guard));
                        }
                        Command::TrackGain(path, value, reply) => {
                            let _ = reply.send(mixer_session::track_gain(&mut store, &path, value));
                        }
                        Command::SaveMixer(change, reply) => {
                            let (before, after) = *change;
                            let _ = reply.send(mixer_session::write(&mut store, before, after));
                        }
                        Command::Pattern(write) => write.run(&mut store),
                        Command::SaveSampler(prefs, reply) => {
                            let result = store.save_sampler(&prefs);
                            if let Some(reply) = reply {
                                let _ = reply.send(result.clone());
                            }
                            let _ = events_tx
                                .send(Event::SamplerSaved(result.map(|()| Box::new(prefs))));
                        }
                        Command::SaveStemMode(mode, reply) => {
                            let result = stem_mode::write(&mut store.connection, mode);
                            store.backup_pending |= result.is_ok();
                            let _ = reply.send(result);
                        }
                        Command::SaveStartupAudio(selection) => {
                            let result = (|| {
                                selection.validate()?;
                                let raw =
                                    serde_json::to_string(&selection).map_err(|e| e.to_string())?;
                                if raw.len() > 4096 {
                                    return Err(
                                        "Startup audio preferences exceed size limit".into()
                                    );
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
                                    return Err(
                                        "Library schema changed; output selection not saved".into(),
                                    );
                                }
                                cloud_clock::preference(&tx, "startup_audio_device_v1", &raw)?;
                                tx.commit().map_err(|e| e.to_string())?;
                                store.backup_pending = true;
                                Ok(selection)
                            })();
                            let _ = events_tx.send(Event::StartupAudioSaved(result));
                        }
                        Command::PrepareGrid(request) => {
                            let result = store.apply_prepare_grid(&request);
                            let _ = request.reply.send(result);
                        }
                        Command::LocalKey(request) => request.run(&store),
                        Command::CueTrim(request) => {
                            let result = store.apply_cue_trim(&request);
                            let _ = request.reply.send(result);
                        }
                        Command::Chord(request) => request.run(&mut store),
                        Command::Hooks(request) => request.run(&mut store),
                        Command::CloudSettings(request) => request.run(&mut store),
                        Command::Portable(request) => request.run(&mut store),
                        Command::Order(request) => request.run(&mut store),
                        Command::SmartPlaylist(request) => request.run(&mut store),
                        Command::PhraseGuide(request) => request.run(&mut store),
                        Command::AutoCues(request) => request.run(&mut store),
                        Command::TrackStructure(request) => request.run(&mut store),
                        Command::PrepareTags(request) => request.run(&mut store),
                        Command::MixRestore(archive, reply) => {
                            let _ = reply.send(mix_restore::restore(&mut store, archive));
                        }
                        Command::MixHeader(header, reply) => {
                            let _ = reply.send(mix_history::save(&mut store, header));
                        }
                        Command::MixRecording(id, path, reply) => {
                            let _ = reply.send(mix_history::recording(&mut store, &id, &path));
                        }
                        Command::MixLoads(id, after, transitions, reply) => {
                            let _ = reply.send(mix_history::loads(&store, &id, after, transitions));
                        }
                        Command::MixPage(query, before, reply) => {
                            let _ = reply.send(mix_history::page(&store, &query, before));
                        }
                        Command::MixTotals(year, reply) => {
                            let _ = reply.send(mix_history::totals(&store, year));
                        }
                        Command::MixReplay(id, reply) => {
                            let _ = reply.send(mix_history::replay(&store, &id));
                        }
                        Command::MixBreakdown(id, kind, offset, reply) => {
                            let _ = reply.send(mix_history::breakdown(&store, &id, kind, offset));
                        }
                        Command::MixDelete(id, root, query, reply) => {
                            let _ = reply.send(mix_history::delete_session(
                                &mut store,
                                &id,
                                root.as_deref(),
                                &query,
                            ));
                        }
                        Command::MixLimit(limit, query, reply) => {
                            let _ = reply.send(mix_history::set_limit(&mut store, limit, &query));
                        }
                        Command::SaveDelta(
                            delta,
                            preferences,
                            output,
                            fx,
                            deck_session,
                            columns,
                        ) => {
                            let result = store.save_session_state_with_columns(
                                &delta,
                                preferences,
                                output,
                                fx,
                                deck_session,
                                columns,
                            );
                            retry_wait = result.is_err();
                            let _ = events_tx.send(Event::Saved(result));
                        }
                        Command::CloseDelta(
                            delta,
                            preferences,
                            output,
                            fx,
                            deck_session,
                            columns,
                        ) => {
                            if delta.is_some()
                                || preferences.is_some()
                                || output.is_some()
                                || fx.is_some()
                                || deck_session.is_some()
                                || columns.is_some()
                            {
                                let delta = delta.unwrap_or(crate::library::CatalogDelta {
                                    edit_times: Vec::new(),
                                    cloud_edit: None,
                                    gigs: Default::default(),
                                    prep_queue: None,
                                    revision: 0,
                                    tracks: vec![],
                                    crates: None,
                                    memberships: vec![],
                                    history: vec![],
                                });
                                store.save_session_state_with_columns(
                                    &delta,
                                    preferences,
                                    output,
                                    fx,
                                    deck_session,
                                    columns,
                                )?;
                            }
                            return store.checkpoint(true);
                        }
                        #[cfg(test)]
                        Command::Save(catalog) => {
                            let result = store.save(&catalog);
                            retry_wait = result.is_err();
                            let _ = events_tx.send(Event::Saved(result));
                        }
                        #[cfg(test)]
                        Command::Close(catalog) => {
                            return catalog.map_or(Ok(()), |catalog| store.save(&catalog))
                        }
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            tx,
            events,
            #[cfg(test)]
            stem_queue,
            join,
            requested_path,
        })
    }
    #[cfg(test)]
    pub fn save_delta(&self, delta: crate::library::CatalogDelta) -> Result<(), String> {
        self.save_state(delta, None)
    }
    #[cfg(test)]
    pub fn save_state(
        &self,
        delta: crate::library::CatalogDelta,
        preferences: Option<QuantizePreferences>,
    ) -> Result<(), String> {
        self.save_all_state(delta, preferences, None)
    }
    #[cfg(test)]
    pub fn save_all_state(
        &self,
        delta: crate::library::CatalogDelta,
        preferences: Option<QuantizePreferences>,
        output: Option<OutputRoute>,
    ) -> Result<(), String> {
        self.save_session_state(delta, preferences, output, None)
    }
    #[cfg(test)]
    pub fn save_session_state(
        &self,
        delta: crate::library::CatalogDelta,
        preferences: Option<QuantizePreferences>,
        output: Option<OutputRoute>,
        fx: Option<crate::delay_fx::FxPreferences>,
    ) -> Result<(), String> {
        self.tx
            .try_send(Command::SaveDelta(
                delta,
                preferences,
                output,
                fx,
                None,
                None,
            ))
            .map_err(|e| e.to_string())
    }
    #[cfg(test)]
    pub fn save_session_state_with_decks(
        &self,
        delta: crate::library::CatalogDelta,
        preferences: Option<QuantizePreferences>,
        output: Option<OutputRoute>,
        fx: Option<crate::delay_fx::FxPreferences>,
        deck_session: Option<DeckSession>,
    ) -> Result<(), String> {
        if self.try_save_session_state_with_columns(
            delta,
            preferences,
            output,
            fx,
            deck_session,
            None,
        )? {
            Ok(())
        } else {
            Err("Library worker busy".into())
        }
    }
    pub fn try_save_session_state_with_columns(
        &self,
        delta: crate::library::CatalogDelta,
        preferences: Option<QuantizePreferences>,
        output: Option<OutputRoute>,
        fx: Option<crate::delay_fx::FxPreferences>,
        deck_session: Option<DeckSession>,
        columns: Option<crate::table_columns::TableColumns>,
    ) -> Result<bool, String> {
        match self.tx.try_send(Command::SaveDelta(
            delta,
            preferences,
            output,
            fx,
            deck_session,
            columns,
        )) {
            Ok(()) => Ok(true),
            Err(mpsc::TrySendError::Full(_)) => Ok(false),
            Err(error) => Err(error.to_string()),
        }
    }
    #[cfg(test)]
    pub fn close_delta(self, delta: Option<crate::library::CatalogDelta>) -> Result<(), String> {
        self.close_state(delta, None)
    }
    #[cfg(test)]
    pub fn close_state(
        self,
        delta: Option<crate::library::CatalogDelta>,
        preferences: Option<QuantizePreferences>,
    ) -> Result<(), String> {
        self.close_all_state(delta, preferences, None)
    }
    #[cfg(test)]
    pub fn close_all_state(
        self,
        delta: Option<crate::library::CatalogDelta>,
        preferences: Option<QuantizePreferences>,
        output: Option<OutputRoute>,
    ) -> Result<(), String> {
        self.close_session_state(delta, preferences, output, None)
    }
    #[cfg(test)]
    pub fn close_session_state(
        self,
        delta: Option<crate::library::CatalogDelta>,
        preferences: Option<QuantizePreferences>,
        output: Option<OutputRoute>,
        fx: Option<crate::delay_fx::FxPreferences>,
    ) -> Result<(), String> {
        self.close_session_state_with_decks(delta, preferences, output, fx, None)
    }
    #[cfg(test)]
    pub fn close_session_state_with_decks(
        self,
        delta: Option<crate::library::CatalogDelta>,
        preferences: Option<QuantizePreferences>,
        output: Option<OutputRoute>,
        fx: Option<crate::delay_fx::FxPreferences>,
        deck_session: Option<DeckSession>,
    ) -> Result<(), String> {
        self.close_session_state_with_columns(delta, preferences, output, fx, deck_session, None)
    }
    pub fn close_session_state_with_columns(
        self,
        delta: Option<crate::library::CatalogDelta>,
        preferences: Option<QuantizePreferences>,
        output: Option<OutputRoute>,
        fx: Option<crate::delay_fx::FxPreferences>,
        deck_session: Option<DeckSession>,
        columns: Option<crate::table_columns::TableColumns>,
    ) -> Result<(), String> {
        let _ = self.tx.send(Command::CloseDelta(
            delta,
            preferences,
            output,
            fx,
            deck_session,
            columns,
        ));
        self.join
            .join()
            .map_err(|_| "Library worker panicked".to_string())?
    }
    #[cfg(test)]
    pub fn save(&self, catalog: Catalog) -> Result<(), String> {
        self.tx
            .try_send(Command::Save(catalog))
            .map_err(|e| e.to_string())
    }
    /// Called after the GUI event loop exits; final flush stays on the storage thread.
    #[cfg(test)]
    pub fn close(self, catalog: Option<Catalog>) -> Result<(), String> {
        let _ = self.tx.send(Command::Close(catalog));
        self.join
            .join()
            .map_err(|_| "Library worker panicked".to_string())?
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn prep_queue_order_filter_relocation_binds_stems_by_id_across_restart() {
        use drdjpro_ui_spike::prepared_stems::StemProfile;
        use flate2::{write::ZlibEncoder, Compression};
        use sha2::{Digest, Sha256};
        use std::io::Write;

        // Isolate CLI cache settings. The controller tests exercise job dispatch,
        // this test covers migration and durability of the storage endpoint.
        const CHILD: &str = "DRDJ_H1_03_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let dir = tempfile::tempdir().unwrap();
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "library_store::tests::prep_queue_order_filter_relocation_binds_stems_by_id_across_restart"])
                .env(CHILD, "1")
                .env("DRDJ_STEM_CACHE", dir.path())
                .env_remove("DRDJ_STEM_MODELS")
                .env_remove("DRDJ_ORT_LIBRARY")
                .output().unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && stdout.contains("1 passed"),
                "{stdout}{}",
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        let dir = drdjpro_ui_spike::prepared_stems::cache_directory().unwrap();
        let media = tempfile::tempdir().unwrap();
        let db = media.path().join("library.sqlite3");
        let first = media.path().join("first.flac");
        let second = media.path().join("copy.flac");
        let moved = media.path().join("moved.flac");
        let bytes = include_bytes!("../tests/fixtures/format-flac.flac");
        fs::write(&first, bytes).unwrap();
        fs::copy(&first, &second).unwrap();

        // A pre-H1-03 database has no stem associations.
        let (mut store, mut library, _) = Store::open(db.clone()).unwrap();
        library.insert([first.clone(), second.clone()]);
        library.prep_add(2).unwrap();
        library.prep_add(1).unwrap();
        store.save_delta(&library.changes()).unwrap();
        store
            .connection
            .execute_batch("DROP TABLE track_stems; PRAGMA user_version=49;")
            .unwrap();
        drop(store);

        // Independent, one-frame DRDJST03 fixture for the default (no ML) build.
        let profile = StemProfile::CURRENT;
        let media_sha256: [u8; 32] = Sha256::digest(bytes).into();
        let key = profile.package_key(&media_sha256);
        let hex = key.iter().map(|b| format!("{b:02x}")).collect::<String>();
        assert_eq!(
            hex,
            "36b71a9dbeeec5f3330e43e893e6029ab574e6b49ff12e6b4f86d13fd047b02e"
        );
        let slot = dir.join(format!("spleeter-v3-{hex}.stems"));
        let mut z = ZlibEncoder::new(Vec::new(), Compression::fast());
        z.write_all(&[7; 16]).unwrap();
        let compressed = z.finish().unwrap();
        let mut payload = b"DRDJST03".to_vec();
        payload.extend(key);
        payload.extend(1u64.to_le_bytes());
        let checksum = Sha256::new_with_prefix(&payload)
            .chain_update(&compressed)
            .finalize();
        payload.extend(checksum);
        payload.extend(compressed);
        File::create_new(&slot)
            .unwrap()
            .write_all(&payload)
            .unwrap();

        let reopen = || {
            let worker = Worker::start(db.clone()).unwrap();
            let Event::Loaded(Ok(loaded)) = worker.events.recv().unwrap() else {
                panic!("catalog reopen failed")
            };
            (worker, loaded.library)
        };
        let prepare = |path: &Path| {
            PreparedStems::prepare(path, || false, |_| panic!("unexpected extraction"))
        };
        let (worker, mut library) = reopen();
        let bindings = library.stem_catalog.as_ref().unwrap();
        let verified = StemIdentity {
            media_sha256,
            key: PackageKey::Versioned(key),
        };
        let hit = prepare(&first).unwrap();
        let cancel = Arc::default();
        assert_eq!(hit.identity(), verified);
        assert_eq!(bindings.find(&first).unwrap().unwrap().last_verified, None);
        // Equal bytes do not let the other catalog ID claim this path.
        assert!(bindings.bind(2, &first, &hit, &cancel).is_err());
        assert_eq!(bindings.find(&first).unwrap().unwrap().last_verified, None);
        bindings.bind(1, &first, &hit, &cancel).unwrap();
        assert!(PreparedStems::prepare(&second, || true, |_| unreachable!()).is_err());
        assert_eq!(bindings.find(&second).unwrap().unwrap().last_verified, None);
        let copy = prepare(&second).unwrap();
        assert_eq!(copy.identity(), verified);
        bindings.bind(2, &second, &copy, &cancel).unwrap();
        fs::rename(&first, &moved).unwrap();
        assert!(library
            .relocate_track(1, moved.clone(), crate::track_metadata::read(&moved))
            .unwrap());
        worker.save_delta(library.changes()).unwrap();
        assert!(matches!(
            worker.events.recv().unwrap(),
            Event::Saved(Ok(()))
        ));
        assert!(library
            .stem_catalog
            .as_ref()
            .unwrap()
            .bind(1, &first, &hit, &cancel)
            .is_err());
        drop(library);
        worker.close_delta(None).unwrap();

        let (worker, library) = reopen();
        assert_eq!(library.prep_queue(), &[2, 1]);
        let bindings = library.stem_catalog.as_ref().unwrap();
        for (id, path) in [(1, &moved), (2, &second)] {
            assert_eq!(library.track_by_id(id).unwrap().path, *path);
            assert_eq!(
                bindings.find(path).unwrap(),
                Some(CatalogTrack {
                    id,
                    last_verified: Some(verified)
                })
            );
            assert_eq!(prepare(path).unwrap().identity(), verified);
        }
        // Exercise the already-bound path before and after a same-stamp edit.
        bindings.bind(1, &moved, &hit, &cancel).unwrap();
        let other = StemProfile {
            quality: "different",
            ..profile
        };
        assert!(
            PreparedStems::cached_for(&mut File::open(&moved).unwrap(), &dir, &other, || false)
                .is_err()
        );
        let stamp = fs::metadata(&moved).unwrap().modified().unwrap();
        let mut changed = bytes.to_vec();
        changed[0] ^= 1;
        fs::write(&moved, &changed).unwrap();
        File::options()
            .write(true)
            .open(&moved)
            .unwrap()
            .set_modified(stamp)
            .unwrap();
        assert_eq!(fs::metadata(&moved).unwrap().modified().unwrap(), stamp);
        assert_eq!(
            bindings
                .bind(1, &moved, &hit, &cancel)
                .unwrap_err()
                .to_string(),
            "Stem source changed during preparation"
        );
        assert!(prepare(&moved).is_err());
        assert_eq!(fs::read(&moved).unwrap(), changed);
        fs::remove_file(&moved).unwrap();
        assert!(prepare(&moved).is_err());
        assert_eq!(prepare(&second).unwrap().identity(), verified);
        assert_eq!(fs::read(&second).unwrap(), bytes.as_slice());
        assert_eq!(fs::read(slot).unwrap(), payload);
        worker.close_delta(None).unwrap();
    }

    #[test]
    fn music_labels_migrate_relocate_and_survive_full_and_delta_saves() {
        use crate::track_metadata::MusicLabels;
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let path = dir.path().join("original.flac");
        let relocated = dir.path().join("moved.flac");
        let bytes = include_bytes!("../tests/fixtures/format-flac.flac");
        std::fs::write(&path, bytes).unwrap();
        let (mut store, mut library, _) = Store::open(db.clone()).unwrap();
        library.insert([path.clone()]);
        store.save_delta(&library.changes()).unwrap();
        store
            .connection
            .execute_batch(
                "ALTER TABLE track_metadata DROP COLUMN confirmed_key;
            ALTER TABLE track_metadata DROP COLUMN dj_energy; PRAGMA user_version=19",
            )
            .unwrap();
        drop(store);
        let (mut store, mut library, _) = Store::open(db.clone()).unwrap();
        let id = library.track_id_for_path(&path).unwrap();
        assert_eq!(
            library.track_by_id(id).unwrap().metadata.music_labels,
            MusicLabels::default()
        );
        let labels = MusicLabels::parse("12A", "10").unwrap();
        assert!(library.set_music_labels(id, labels).unwrap());
        assert!(!library.set_music_labels(id, labels).unwrap());
        assert!(library.set_music_labels(-1, labels).is_err());
        // File scans and analysis own different fields from the DJ labels.
        library.set_metadata(&path, crate::track_metadata::read(&path));
        library
            .import_source_track(
                path.clone(),
                true,
                crate::track_metadata::TrackMetadata {
                    prefer_imported_tags: true,
                    title: "Imported title".into(),
                    ..Default::default()
                },
                true,
            )
            .unwrap();
        let mut analysis = crate::audio_analyzer::TrackAnalysisResult {
            file_path: path.to_string_lossy().into_owned(),
            musical_key: "1B".into(),
            bpm: 120.,
            gain: 1.,
            is_corrupt: false,
            beat_anchor_ms: None,
            analyzed_ms: None,
            estimated_energy: Some(6),
            key_confidence_percent: None,
            pitch_class_profile: None,
            energy_percent: None,
            analyzed_at: None,
            bpm_confidence_percent: None,
            detected_beats: None,
            detected_meter: None,
            phrase_boundaries_ms: vec![],
            waveform_overview: vec![],
        };
        assert!(library.set_analysis(id, &path, analysis.clone()).unwrap());
        assert_eq!(
            library.track_by_id(id).unwrap().metadata.music_labels,
            labels
        );
        store.save_delta(&library.changes()).unwrap();
        drop(store);
        let (mut store, mut library, _) = Store::open(db.clone()).unwrap();
        assert_eq!(
            library.track_by_id(id).unwrap().metadata.music_labels,
            labels
        );
        std::fs::rename(&path, &relocated).unwrap();
        assert!(library
            .relocate_track(
                id,
                relocated.clone(),
                crate::track_metadata::read(&relocated)
            )
            .unwrap());
        analysis.file_path = relocated.to_string_lossy().into_owned();
        assert!(library.set_analysis(id, &relocated, analysis).unwrap());
        store.save(&library.catalog()).unwrap();
        drop(store);
        let (mut store, mut library, _) = Store::open(db.clone()).unwrap();
        assert_eq!(library.track_id_for_path(&relocated), Some(id));
        assert_eq!(
            library.track_by_id(id).unwrap().metadata.music_labels,
            labels
        );
        assert!(library
            .set_music_labels(id, MusicLabels::default())
            .unwrap());
        store.save_delta(&library.changes()).unwrap();
        drop(store);
        let (_store, library, _) = Store::open(db).unwrap();
        assert_eq!(
            library.track_by_id(id).unwrap().metadata.music_labels,
            MusicLabels::default()
        );
        assert_eq!(std::fs::read(relocated).unwrap(), bytes.as_slice());
    }

    #[test]
    fn itunes_priority_migrates_from_v17_and_survives_delta_save_and_restart() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let path = dir.path().join("missing.mp3");
        let (mut store, mut library, _) = Store::open(db.clone()).unwrap();
        library.insert([path.clone()]);
        store.save_delta(&library.changes()).unwrap();
        store.connection.execute_batch("ALTER TABLE track_metadata DROP COLUMN prefer_imported_tags;PRAGMA user_version=17;").unwrap();
        drop(store);
        let (mut store, mut library, _) = Store::open(db.clone()).unwrap();
        assert!(!library.visible()[0].metadata.prefer_imported_tags);
        library.set_metadata(
            &path,
            crate::track_metadata::TrackMetadata {
                prefer_imported_tags: true,
                title: "Imported".into(),
                scanned: true,
                ..Default::default()
            },
        );
        store.save_delta(&library.changes()).unwrap();
        drop(store);
        let (_store, mut library, _) = Store::open(db).unwrap();
        assert!(library.visible()[0].metadata.prefer_imported_tags);
        library.set_metadata(
            &path,
            crate::track_metadata::TrackMetadata {
                title: "Passive file title".into(),
                scanned: true,
                duration_ms: Some(2000),
                ..Default::default()
            },
        );
        assert_eq!(library.visible()[0].metadata.title, "Imported");
        assert_eq!(library.visible()[0].metadata.duration_ms, Some(2000));
    }
    #[test]
    fn prep_queue_migration_roundtrip_atomic_retry_and_relocation() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let (mut store, mut library, _) = Store::open(db.clone()).unwrap();
        library.insert([dir.path().join("one.wav"), dir.path().join("two.wav")]);
        store.save_delta(&library.changes()).unwrap();
        // Represent an actual v16 catalog: the new table did not yet exist.
        store
            .connection
            .execute_batch("DROP TABLE prep_queue; PRAGMA user_version=16;")
            .unwrap();
        drop(store);
        let (mut store, mut library, _) = Store::open(db.clone()).unwrap();
        assert!(library.prep_queue().is_empty());
        assert_eq!(library.len(), 2);
        library.prep_add(2).unwrap();
        library.prep_add(1).unwrap();
        store.save_delta(&library.changes()).unwrap();
        library.acknowledge(library.revision());
        library.prep_move(1, -1).unwrap();
        store.connection.execute_batch("CREATE TRIGGER fail_prep BEFORE INSERT ON prep_queue BEGIN SELECT RAISE(ABORT,'injected prep failure'); END;").unwrap();
        assert!(store.save_delta(&library.changes()).is_err());
        assert_eq!(read_prep_queue(&store.connection).unwrap(), vec![2, 1]);
        store
            .connection
            .execute_batch("DROP TRIGGER fail_prep;")
            .unwrap();
        store.save_delta(&library.changes()).unwrap();
        library.acknowledge(library.revision());
        let replacement = crate::test_support::wav_file(4096, 48000);
        let relocated = dir.path().join("relocated.wav");
        fs::copy(replacement.path(), &relocated).unwrap();
        library
            .relocate_track(2, relocated.clone(), Default::default())
            .unwrap();
        store.save_delta(&library.changes()).unwrap();
        assert_eq!(read_prep_queue(&store.connection).unwrap(), vec![1, 2]);
        let mut invalid = Library::default().changes();
        invalid.prep_queue = Some(vec![1, 999]);
        assert!(store.save_delta(&invalid).is_err());
        assert_eq!(read_prep_queue(&store.connection).unwrap(), vec![1, 2]);
        invalid.prep_queue = Some(vec![1, 1]);
        assert!(store.save_delta(&invalid).is_err());
        fs::remove_file(relocated).unwrap();
        drop(store);
        let (mut store, library, _) = Store::open(db).unwrap();
        assert_eq!(library.prep_queue(), &[1, 2]);
        assert!(library
            .track_by_id(2)
            .unwrap()
            .path
            .ends_with("relocated.wav"));
        assert!(!library.track_by_id(2).unwrap().available);
        let mut cleared = Library::restore(library.catalog()).unwrap();
        cleared.prep_remove(1).unwrap();
        cleared.prep_remove(2).unwrap();
        store.save_delta(&cleared.changes()).unwrap();
        assert!(read_prep_queue(&store.connection).unwrap().is_empty());
    }
    #[test]
    fn spec13_date_migration_keeps_legacy_dates_unknown() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let path = dir.path().join("a.flac");
        std::fs::write(&path, include_bytes!("../tests/fixtures/format-flac.flac")).unwrap();
        let (mut store, mut library, _) = Store::open(db.clone()).unwrap();
        library.insert([path]);
        let added = library.track_by_id(1).unwrap().metadata.added_ms.unwrap();
        store.save_delta(&library.changes()).unwrap();
        drop(store);

        let (store, library, _) = Store::open(db.clone()).unwrap();
        assert_eq!(
            library.track_by_id(1).unwrap().metadata.added_ms,
            Some(added)
        );
        store
            .connection
            .execute_batch(
                "ALTER TABLE track_metadata DROP COLUMN added_ms; PRAGMA user_version=47;",
            )
            .unwrap();
        drop(store);
        let (_store, library, _) = Store::open(db).unwrap();
        assert_eq!(library.track_by_id(1).unwrap().metadata.added_ms, None);
    }

    #[test]
    fn table_columns_roundtrip_atomic_failure_and_malformed_data() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let (mut store, _, _) = super::Store::open(db.clone()).unwrap();
        let mut columns = crate::table_columns::TableColumns {
            sort: Some((21, true)),
            ..Default::default()
        };
        columns.change(7, 0).unwrap();
        columns.change(2, -1).unwrap();
        let delta = crate::library::Library::default().changes();
        store
            .save_session_state_with_columns(&delta, None, None, None, None, Some(columns.clone()))
            .unwrap();
        drop(store);
        let (mut store, _, _) = super::Store::open(db).unwrap();
        assert_eq!(store.read_table_columns().unwrap(), columns);
        store.connection.execute_batch("CREATE TRIGGER reject_columns BEFORE UPDATE ON library_meta WHEN NEW.key='track_columns_v1' BEGIN SELECT RAISE(ABORT,'injected column failure'); END;").unwrap();
        let mut changed = columns.clone();
        changed.change(9, 0).unwrap();
        assert!(store
            .save_session_state_with_columns(&delta, None, None, None, None, Some(changed))
            .is_err());
        assert_eq!(store.read_table_columns().unwrap(), columns);
        store.connection.execute_batch("DROP TRIGGER reject_columns; UPDATE library_meta SET value='{}' WHERE key='track_columns_v1';").unwrap();
        assert!(store.read_table_columns().is_err());
    }

    #[test]
    fn legacy_table_columns_upgrade_and_persist_without_losing_visibility() {
        let dir = tempfile::tempdir().unwrap();
        let (mut store, _, _) = Store::open(dir.path().join("library.sqlite3")).unwrap();
        let old = r#"{"version":1,"order":[0,6,3,1,2,4,5,7,8,9,10],"hidden":[3,7]}"#;
        store
            .connection
            .execute(
                "INSERT INTO library_meta(key,value) VALUES('track_columns_v1',?1)",
                [old],
            )
            .unwrap();
        let upgraded = store.read_table_columns().unwrap();
        assert_eq!(upgraded.order.len(), crate::table_columns::COLUMN_COUNT);
        assert_eq!(upgraded.sort, None);
        assert_eq!(
            upgraded.hidden,
            vec![3, 7, 13, 14, 15, 16, 17, 18, 19, 20, 21]
        );
        store
            .save_session_state_with_columns(
                &Library::default().changes(),
                None,
                None,
                None,
                None,
                Some(upgraded.clone()),
            )
            .unwrap();
        assert_eq!(store.read_table_columns().unwrap(), upgraded);
    }

    #[test]
    fn sampler_bank_roundtrip_limits_corruption_and_worker_flush() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let (mut store, _, _) = Store::open(db.clone()).unwrap();
        let mut prefs = crate::sampler::Preferences {
            gain: 0.75,
            ..Default::default()
        };
        prefs.paths[0] = Some(dir.path().join("missing-sample.wav"));
        store.save_sampler(&prefs).unwrap();
        assert_eq!(store.read_sampler().unwrap(), prefs);
        drop(store);
        let worker = Worker::start(db.clone()).unwrap();
        let Event::Loaded(Ok(loaded)) = worker.events.recv().unwrap() else {
            panic!("library failed")
        };
        assert_eq!(loaded.sampler_preferences.unwrap(), prefs);
        prefs.gain = 0.25;
        worker.save_sampler(prefs.clone()).unwrap();
        prefs.gain = 0.9;
        worker.flush_sampler(prefs.clone()).unwrap();
        worker.close_delta(None).unwrap();
        let (mut store, _, _) = Store::open(db).unwrap();
        assert_eq!(store.read_sampler().unwrap(), prefs);
        let raw = "{\"version\":99}";
        store
            .connection
            .execute(
                "UPDATE library_meta SET value=?1 WHERE key='sampler_v1'",
                [raw],
            )
            .unwrap();
        assert!(store.read_sampler().is_err());
        let empty = crate::library::CatalogDelta {
            edit_times: Vec::new(),
            cloud_edit: None,
            gigs: Default::default(),
            prep_queue: None,
            revision: 0,
            tracks: vec![],
            crates: None,
            memberships: vec![],
            history: vec![],
        };
        store.save_session_state(&empty, None, None, None).unwrap();
        let saved: String = store
            .connection
            .query_row(
                "SELECT value FROM library_meta WHERE key='sampler_v1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(saved, raw);
        prefs.gain = f32::NAN;
        assert!(store.save_sampler(&prefs).is_err());
        store.connection.execute_batch("CREATE TRIGGER reject_sampler BEFORE INSERT ON library_meta WHEN NEW.key='sampler_v1' BEGIN SELECT RAISE(ABORT,'injected sampler failure'); END;").unwrap();
        prefs.gain = 0.5;
        assert!(store.save_sampler(&prefs).is_err());
    }
    #[test]
    fn fx_preferences_roundtrip_and_combined_transaction_rollback() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let (mut store, _, _) = Store::open(db.clone()).unwrap();
        let mut fx = crate::delay_fx::FxPreferences::default();
        fx.decks[0].enabled = true;
        fx.decks[0].time_ms = 500;
        fx.presets[7] = Some(fx.decks[0]);
        fx.timing[0] = crate::fx_timing::Timing {
            base: crate::fx_timing::TimeBase::Tap,
            division: crate::fx_timing::Division::Half,
            tapped_bpm: Some(123.),
        };
        fx.preset_timing[7] = fx.timing[0];
        fx.extra[0][0].kind = crate::fx_chain::Kind::LowPass;
        fx.extra[0][0].delay.enabled = true;
        fx.preset_chain[7] = Some(fx.chain(0));
        let empty = crate::library::CatalogDelta {
            edit_times: Vec::new(),
            cloud_edit: None,
            gigs: Default::default(),
            prep_queue: None,
            revision: 0,
            tracks: vec![],
            crates: None,
            memberships: vec![],
            history: vec![],
        };
        store
            .save_session_state(&empty, None, None, Some(fx.clone()))
            .unwrap();
        assert_eq!(store.read_fx_preferences().unwrap(), fx);
        store.connection.execute_batch("CREATE TRIGGER reject_fx BEFORE INSERT ON library_meta WHEN NEW.key='delay_fx_v1' BEGIN SELECT RAISE(ABORT,'injected FX failure'); END;").unwrap();
        let mut changed = fx.clone();
        changed.decks[1].wet = 0.8;
        let prefs = crate::preferences::QuantizePreferences {
            enabled: false,
            ..Default::default()
        };
        assert!(store
            .save_session_state(&empty, Some(prefs), None, Some(changed))
            .is_err());
        assert_eq!(store.read_fx_preferences().unwrap(), fx);
        assert!(store.read_quantize_preferences().unwrap().enabled);
        drop(store);
        let (_, loaded, _) = Store::open(db).unwrap();
        assert_eq!(loaded.len(), 0);
    }
    #[test]
    fn oversized_fx_row_is_bounded_and_preserved_by_unrelated_saves() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let (mut store, _, _) = Store::open(db).unwrap();
        let raw = format!("\0{}", "x".repeat(100000));
        store
            .connection
            .execute(
                "INSERT INTO library_meta(key,value) VALUES('delay_fx_v1',?1)",
                [&raw],
            )
            .unwrap();
        assert!(store.read_fx_preferences().is_err());
        let empty = crate::library::CatalogDelta {
            edit_times: Vec::new(),
            cloud_edit: None,
            gigs: Default::default(),
            prep_queue: None,
            revision: 0,
            tracks: vec![],
            crates: None,
            memberships: vec![],
            history: vec![],
        };
        store
            .save_session_state(&empty, Some(Default::default()), None, None)
            .unwrap();
        let saved: String = store
            .connection
            .query_row(
                "SELECT value FROM library_meta WHERE key='delay_fx_v1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(saved, raw);
    }
    use super::*;
    #[test]
    fn startup_device_worker_save_failure_preserves_selection_and_close_flushes() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        assert_eq!(read_startup_audio(&db).unwrap(), Default::default());
        let worker = Worker::start(db.clone()).unwrap();
        worker.events.recv().unwrap();
        let preference = crate::audio_devices::StartupSelection {
            version: 1,
            device: Some(crate::audio_devices::DeviceSelector {
                backend: "Test".into(),
                name: "MC4000".into(),
                endpoint_id: None,
            }),
        };
        worker.save_startup_audio(preference.clone()).unwrap();
        assert!(
            matches!(worker.events.recv().unwrap(),Event::StartupAudioSaved(Ok(value)) if value==preference)
        );
        assert_eq!(read_startup_audio(&db).unwrap(), preference);
        let sql = Connection::open(&db).unwrap();
        sql.execute_batch("CREATE TRIGGER reject_startup BEFORE INSERT ON library_meta WHEN NEW.key='startup_audio_device_v1' BEGIN SELECT RAISE(ABORT,'injected startup save failure'); END;").unwrap();
        worker.save_startup_audio(Default::default()).unwrap();
        assert!(matches!(
            worker.events.recv().unwrap(),
            Event::StartupAudioSaved(Err(_))
        ));
        assert_eq!(read_startup_audio(&db).unwrap(), preference);
        sql.execute_batch("DROP TRIGGER reject_startup").unwrap();
        worker.save_startup_audio(Default::default()).unwrap();
        worker.close_delta(None).unwrap();
        assert_eq!(read_startup_audio(&db).unwrap(), Default::default());
        sql.execute(
            "UPDATE library_meta SET value=?1 WHERE key='startup_audio_device_v1'",
            ["x".repeat(5000)],
        )
        .unwrap();
        assert!(read_startup_audio(&db).is_err());
        assert_eq!(
            sql.query_row(
                "SELECT length(value) FROM library_meta WHERE key='startup_audio_device_v1'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            5000
        );
    }
    #[test]
    fn endpoint_profile_survives_sqlite_restart_and_rename_without_merging_names() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let (mut store, _, _) = Store::open(db.clone()).unwrap();
        let delta = library::CatalogDelta {
            edit_times: Vec::new(),
            cloud_edit: None,
            gigs: Default::default(),
            prep_queue: None,
            revision: 1,
            tracks: vec![],
            crates: None,
            memberships: vec![],
            history: vec![],
        };
        let legacy = OutputRoute {
            device: crate::output_preferences::OutputDeviceKey::unique(
                "WASAPI".into(),
                "Mixer".into(),
                4,
                1,
            )
            .unwrap(),
            pair: 1,
            monitor: None,
        };
        store
            .save_all_state(&delta, None, Some(legacy.clone()))
            .unwrap();
        let mut identified = legacy.clone();
        identified.device.endpoint_id = Some("endpoint-a".into());
        identified.pair = 0;
        store
            .save_all_state(&delta, None, Some(identified.clone()))
            .unwrap();
        identified.device.name = "Renamed mixer".into();
        identified.monitor = Some(crate::output_preferences::MonitorPreferences {
            split: false,
            gain: 0.2,
            mix: 0.,
            cues: [true, false],
        });
        store
            .save_all_state(&delta, None, Some(identified.clone()))
            .unwrap();
        drop(store);
        let (store, _, _) = Store::open(db).unwrap();
        let restored = store.read_output_routes().unwrap();
        assert_eq!(restored.routes.len(), 2);
        assert!(restored.routes.contains(&legacy));
        assert!(restored.routes.contains(&identified));
        let mut other = identified.device.clone();
        other.endpoint_id = Some("endpoint-b".into());
        assert_eq!(restored.pair_for(&other), None);
    }
    #[test]
    fn monitor_profile_roundtrip_and_combined_save_rollback() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let (mut store, _, _) = Store::open(db.clone()).unwrap();
        let delta = library::CatalogDelta {
            edit_times: Vec::new(),
            cloud_edit: None,
            gigs: Default::default(),
            prep_queue: None,
            revision: 1,
            tracks: vec![],
            crates: None,
            memberships: vec![],
            history: vec![],
        };
        let mut route = OutputRoute {
            device: crate::output_preferences::OutputDeviceKey {
                endpoint_id: None,
                backend: "Test".into(),
                name: "MC4000".into(),
                channels: 4,
            },
            pair: 0,
            monitor: Some(crate::output_preferences::MonitorPreferences {
                split: false,
                gain: 0.4,
                mix: 0.5,
                cues: [false, true],
            }),
        };
        store
            .save_all_state(&delta, None, Some(route.clone()))
            .unwrap();
        assert_eq!(store.read_output_routes().unwrap().routes[0], route);
        store.connection.execute_batch("CREATE TRIGGER reject_monitor BEFORE INSERT ON library_meta WHEN NEW.key='audio_output_routes_v1' BEGIN SELECT RAISE(ABORT,'injected monitor failure'); END;").unwrap();
        route.monitor.as_mut().unwrap().gain = 0.8;
        assert!(store
            .save_all_state(
                &delta,
                Some(QuantizePreferences {
                    enabled: false,
                    ..Default::default()
                }),
                Some(route)
            )
            .is_err());
        assert!(store.read_quantize_preferences().unwrap().enabled);
        assert_eq!(
            store.read_output_routes().unwrap().routes[0]
                .monitor
                .unwrap()
                .gain,
            0.4
        );
        drop(store);
        let (store, _, _) = Store::open(db).unwrap();
        assert_eq!(
            store.read_output_routes().unwrap().routes[0]
                .monitor
                .unwrap()
                .cues,
            [false, true]
        );
    }
    #[test]
    fn output_profiles_merge_and_roll_back_with_catalog_and_quantize() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let (mut store, _, _) = Store::open(db.clone()).unwrap();
        let route = OutputRoute {
            device: crate::output_preferences::OutputDeviceKey {
                endpoint_id: None,
                backend: "Test".into(),
                name: "MC4000".into(),
                channels: 4,
            },
            pair: 1,

            monitor: None,
        };
        let delta = library::CatalogDelta {
            edit_times: Vec::new(),
            cloud_edit: None,
            gigs: Default::default(),
            prep_queue: None,
            revision: 1,
            tracks: catalog(dir.path().join("missing.wav"), 27).tracks,
            crates: None,
            memberships: vec![],
            history: vec![],
        };
        let prefs = QuantizePreferences {
            enabled: false,
            ..Default::default()
        };
        store.connection.execute_batch("CREATE TRIGGER reject_routes BEFORE INSERT ON library_meta WHEN NEW.key='audio_output_routes_v1' BEGIN SELECT RAISE(ABORT,'injected route failure'); END;").unwrap();
        assert!(store
            .save_all_state(&delta, Some(prefs), Some(route.clone()))
            .is_err());
        assert!(rows(&store).is_empty());
        assert!(store.read_quantize_preferences().unwrap().enabled);
        store
            .connection
            .execute_batch("DROP TRIGGER reject_routes")
            .unwrap();
        store
            .save_all_state(&delta, Some(prefs), Some(route.clone()))
            .unwrap();
        let other = OutputRoute {
            device: crate::output_preferences::OutputDeviceKey {
                name: "Other".into(),
                ..route.device.clone()
            },
            pair: 0,

            monitor: None,
        };
        let empty = library::CatalogDelta {
            edit_times: Vec::new(),
            cloud_edit: None,
            gigs: Default::default(),
            prep_queue: None,
            revision: 2,
            tracks: vec![],
            crates: None,
            memberships: vec![],
            history: vec![],
        };
        store
            .save_all_state(&empty, None, Some(other.clone()))
            .unwrap();
        drop(store);
        let (store, _, _) = Store::open(db).unwrap();
        let profiles = store.read_output_routes().unwrap();
        assert_eq!(profiles.pair_for(&route.device), Some(1));
        assert_eq!(profiles.pair_for(&other.device), Some(0));
        assert_eq!(rows(&store), vec![27]);
    }
    #[test]
    fn corrupt_output_profiles_are_bounded_and_preserved_while_catalog_loads() {
        for raw in [
            "{".to_string(),
            r#"{"version":2,"routes":[]}"#.into(),
            format!("x\0{}", "x".repeat(MAX_ROUTES_BYTES + 1)),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let db = dir.path().join("library.sqlite3");
            let (mut store, _, _) = Store::open(db.clone()).unwrap();
            store
                .save(&catalog(dir.path().join("missing.wav"), 27))
                .unwrap();
            store
                .connection
                .execute(
                    "INSERT INTO library_meta(key,value) VALUES('audio_output_routes_v1',?1)",
                    [&raw],
                )
                .unwrap();
            let bounded: String = store
                .connection
                .query_row(OUTPUT_ROUTES_QUERY, [], |r| r.get(0))
                .unwrap();
            assert!(bounded.len() <= MAX_ROUTES_BYTES);
            drop(store);
            let worker = Worker::start(db.clone()).unwrap();
            let Event::Loaded(Ok(loaded)) = worker.events.recv().unwrap() else {
                panic!("load")
            };
            assert_eq!(loaded.library.len(), 1);
            assert!(loaded.output_routes.is_err());
            worker.close_delta(None).unwrap();
            let c = connect(&db, false).unwrap();
            let preserved: String = c
                .query_row(
                    "SELECT value FROM library_meta WHERE key='audio_output_routes_v1'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(preserved, raw);
        }
    }
    #[test]
    fn quantize_preferences_roundtrip_and_atomic_delta_rollback() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let (mut store, _, _) = Store::open(db.clone()).unwrap();
        assert_eq!(
            store.read_quantize_preferences().unwrap(),
            QuantizePreferences::default()
        );
        let mut prefs = QuantizePreferences {
            enabled: false,
            ..Default::default()
        };
        prefs.decks[0].cues = true;
        prefs.decks[0].step = 0;
        prefs.decks[1].triggers = true;
        prefs.decks[1].auto_loop_snap = true;
        prefs.decks[1].step = 5;
        let data = catalog(dir.path().join("missing.wav"), 27);
        let delta = library::CatalogDelta {
            edit_times: Vec::new(),
            cloud_edit: None,
            gigs: Default::default(),
            prep_queue: None,
            revision: 1,
            tracks: data.tracks,
            crates: None,
            memberships: vec![],
            history: vec![],
        };
        store.connection.execute_batch("CREATE TRIGGER reject_prefs BEFORE INSERT ON library_meta WHEN NEW.key='quantize_preferences_v1' BEGIN SELECT RAISE(ABORT,'injected preference failure'); END;").unwrap();
        assert!(store.save_state(&delta, Some(prefs)).is_err());
        assert!(rows(&store).is_empty());
        assert_eq!(
            store.read_quantize_preferences().unwrap(),
            QuantizePreferences::default()
        );
        store
            .connection
            .execute_batch("DROP TRIGGER reject_prefs")
            .unwrap();
        store.save_state(&delta, Some(prefs)).unwrap();
        assert_eq!(rows(&store), vec![27]);
        drop(store);
        let (store, _, _) = Store::open(db.clone()).unwrap();
        assert_eq!(store.read_quantize_preferences().unwrap(), prefs);
        drop(store);
        let worker = Worker::start(db.clone()).unwrap();
        assert!(matches!(
            worker.events.recv().unwrap(),
            Event::Loaded(Ok(_))
        ));
        prefs.enabled = true;
        worker.close_state(None, Some(prefs)).unwrap();
        let (store, _, _) = Store::open(db).unwrap();
        assert_eq!(store.read_quantize_preferences().unwrap(), prefs);
    }
    #[test]
    fn malformed_quantize_preferences_warn_without_catalog_loss_or_rewrite() {
        let mut invalid_step = serde_json::to_value(QuantizePreferences::default()).unwrap();
        invalid_step["decks"][0]["step"] = 6.into();
        let mut future = serde_json::to_value(QuantizePreferences::default()).unwrap();
        future["version"] = 2.into();
        let mut unknown = serde_json::to_value(QuantizePreferences::default()).unwrap();
        unknown["extra"] = true.into();
        for raw in [
            "[".to_string(),
            "{}".into(),
            "x".repeat(1025),
            format!("x\0{}", "x".repeat(1_000_000)),
            invalid_step.to_string(),
            future.to_string(),
            unknown.to_string(),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let db = dir.path().join("library.sqlite3");
            let (mut store, _, _) = Store::open(db.clone()).unwrap();
            store
                .save(&catalog(dir.path().join("missing.wav"), 27))
                .unwrap();
            store
                .connection
                .execute(
                    "INSERT INTO library_meta(key,value) VALUES('quantize_preferences_v1',?1)",
                    [&raw],
                )
                .unwrap();
            let bounded: String = store
                .connection
                .query_row(QUANTIZE_PREFS_QUERY, [], |row| row.get(0))
                .unwrap();
            assert!(
                bounded.len() <= 1024,
                "untrusted preference payload must be bounded before reading into Rust"
            );
            drop(store);
            let worker = Worker::start(db.clone()).unwrap();
            let Event::Loaded(Ok(loaded)) = worker.events.recv().unwrap() else {
                panic!("catalog must remain readable")
            };
            assert_eq!(loaded.library.len(), 1);
            assert!(loaded.preference_warning.is_some());
            assert_eq!(loaded.quantize_preferences, QuantizePreferences::default());
            worker.close_delta(None).unwrap();
            let connection = connect(&db, false).unwrap();
            let preserved: String = connection
                .query_row(
                    "SELECT value FROM library_meta WHERE key='quantize_preferences_v1'",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(preserved, raw);
        }
    }
    fn catalog(path: PathBuf, id: i32) -> Catalog {
        Catalog {
            gigs: Default::default(),
            prep_queue: Vec::new(),
            version: 1,
            crates: Default::default(),
            tracks: vec![SavedTrack {
                hot_cues: Default::default(),
                saved_loops: Default::default(),
                id,
                path,
                metadata: Default::default(),
                grid: None,
            }],
            history: Vec::new(),
        }
    }
    #[test]
    fn prepare_tempo_upgrade_commit_and_reopen_preserve_cues_loops_and_lock() {
        use crate::beatgrid::{BeatGrid, TempoComparison};
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let path = dir.path().join("broken-beat.wav");
        let anchor = Duration::from_secs(1);
        let slow = BeatGrid::new(85., anchor).unwrap();
        let fast = TempoComparison::new(Some(slow), 85., anchor)
            .unwrap()
            .apply_candidate(2., Some(slow))
            .unwrap();
        let mut data = catalog(path.clone(), 7);
        let track = &mut data.tracks[0];
        track.grid = Some(slow);
        track
            .hot_cues
            .set(
                2,
                Some(crate::hot_cues::HotCue::new(anchor, "Intro".into(), 0x428844).unwrap()),
            )
            .unwrap();
        track
            .saved_loops
            .set(
                4,
                Some(
                    crate::saved_loops::SavedLoop::new(
                        anchor,
                        Duration::from_secs(5),
                        "Intro".into(),
                    )
                    .unwrap(),
                ),
            )
            .unwrap();
        let (mut store, _, _) = Store::open(db.clone()).unwrap();
        store.save(&data).unwrap();
        store
            .connection
            .execute_batch("ALTER TABLE track_grids DROP COLUMN locked; PRAGMA user_version=18")
            .unwrap();
        drop(store);

        let worker = Worker::start(db.clone()).unwrap();
        let Event::Loaded(Ok(loaded)) = worker.events.recv().unwrap() else {
            panic!("expected migrated catalog")
        };
        assert_eq!(loaded.library.grid(&path), Some(slow));
        worker
            .commit_prepare_grid(7, &path, Some(slow), fast)
            .unwrap();
        assert!(worker
            .commit_prepare_grid(7, &path, Some(slow), slow)
            .is_err());
        assert!(worker
            .commit_prepare_grid(7, &dir.path().join("other.wav"), Some(fast), slow)
            .is_err());
        worker.set_prepare_grid_lock(7, &path, fast, true).unwrap();
        assert!(worker
            .commit_prepare_grid(7, &path, Some(fast.with_locked(true)), slow)
            .is_err());
        worker.close_delta(None).unwrap();
        let (store, mut restored, _) = Store::open(db.clone()).unwrap();
        assert_eq!(restored.grid(&path), Some(fast.with_locked(true)));
        assert!(restored.set_grid(&path, None).is_err());
        assert!(restored.set_grid(&path, Some(slow)).is_err());
        assert_eq!(restored.hot_cues(&path), data.tracks[0].hot_cues);
        assert_eq!(restored.saved_loops(&path), data.tracks[0].saved_loops);
        drop(store);
        let worker = Worker::start(db.clone()).unwrap();
        assert!(matches!(
            worker.events.recv().unwrap(),
            Event::Loaded(Ok(_))
        ));
        worker
            .set_prepare_grid_lock(7, &path, fast.with_locked(true), false)
            .unwrap();
        worker.close_delta(None).unwrap();
        let (_, restored, _) = Store::open(db).unwrap();
        assert_eq!(restored.grid(&path), Some(fast));
    }

    #[test]
    fn prepare_tempo_first_grid_is_inserted_once_and_complex_grid_survives_all_edits() {
        use crate::beatgrid::{BeatGrid, TempoComparison};
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let path = dir.path().join("track.wav");
        let other_path = dir.path().join("complex.wav");
        let mut data = catalog(path.clone(), 7);
        data.tracks.extend(catalog(other_path.clone(), 8).tracks);
        let anchor = Duration::from_secs(1);
        let simple = BeatGrid::new(85., anchor).unwrap();
        let complex = simple
            .with_time_signature_change(2, 3, 4)
            .unwrap()
            .with_tempo_change(4, 140.)
            .unwrap()
            .with_warp_marker(8, Duration::from_secs(5))
            .unwrap();
        data.tracks[1].grid = Some(complex);
        let (mut store, _, _) = Store::open(db.clone()).unwrap();
        store.save(&data).unwrap();
        drop(store);
        let worker = Worker::start(db.clone()).unwrap();
        assert!(matches!(
            worker.events.recv().unwrap(),
            Event::Loaded(Ok(_))
        ));
        worker.commit_prepare_grid(7, &path, None, simple).unwrap();
        assert!(worker.commit_prepare_grid(7, &path, None, simple).is_err());
        let preview = TempoComparison::new(Some(complex), 0., anchor)
            .unwrap()
            .preview(2.)
            .unwrap();
        assert!(worker
            .commit_prepare_grid(8, &other_path, Some(complex), preview)
            .is_err());
        worker
            .set_prepare_grid_lock(8, &other_path, complex, true)
            .unwrap();
        worker.close_delta(None).unwrap();
        let (_, restored, _) = Store::open(db).unwrap();
        assert_eq!(restored.grid(&path), Some(simple));
        assert_eq!(restored.grid(&other_path), Some(complex.with_locked(true)));
    }

    #[test]
    fn prepare_tempo_failed_write_and_cancel_preserve_previous_committed_value() {
        use crate::beatgrid::{BeatGrid, TempoComparison};
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let path = dir.path().join("track.wav");
        let anchor = Duration::from_secs(1);
        let fast = BeatGrid::new(170., anchor).unwrap();
        let mut data = catalog(path.clone(), 7);
        data.tracks[0].grid = Some(fast);
        let (mut store, _, _) = Store::open(db.clone()).unwrap();
        store.save(&data).unwrap();
        store.connection.execute_batch("CREATE TRIGGER reject_prepare BEFORE UPDATE ON track_grids BEGIN SELECT RAISE(ABORT,'simulated write failure'); END;").unwrap();
        drop(store);
        let worker = Worker::start(db.clone()).unwrap();
        assert!(matches!(
            worker.events.recv().unwrap(),
            Event::Loaded(Ok(_))
        ));
        let preview = TempoComparison::new(Some(fast), 170., anchor).unwrap();
        let slow = preview.preview(0.5).unwrap();
        let err = worker
            .commit_prepare_grid(7, &path, Some(fast), slow)
            .unwrap_err();
        assert!(err.contains("simulated write failure"), "{err}");
        // Subsequent previews, including a cancelled selection, never enqueue a write.
        assert_eq!(preview.preview(0.5).unwrap().bpm(), 85.);
        worker.close_delta(None).unwrap();
        let (_, restored, _) = Store::open(db).unwrap();
        assert_eq!(restored.grid(&path), Some(fast));
    }

    fn rows(store: &Store) -> Vec<i32> {
        inspect(&store.connection)
            .unwrap()
            .unwrap()
            .tracks
            .iter()
            .map(|t| t.id)
            .collect()
    }
    fn json(path: &Path, catalog: &Catalog) -> Vec<u8> {
        let bytes = serde_json::to_vec(catalog).unwrap();
        fs::write(path, &bytes).unwrap();
        bytes
    }
    #[test]
    fn malformed_meter_maps_are_rejected_instead_of_merged_or_discarded() {
        let dir = tempfile::tempdir().unwrap();
        let (mut store, _, _) = Store::open(dir.path().join("library.sqlite3")).unwrap();
        let mut data = catalog(dir.path().join("missing.wav"), 27);
        data.tracks[0].grid = Some(crate::beatgrid::BeatGrid::new(120., Duration::ZERO).unwrap());
        store.save(&data).unwrap();
        for json in [
            "[",
            r#"[{"bar":2,"beats":0}]"#,
            r#"[{"bar":1,"beats":3}]"#,
            r#"[{"bar":2,"beats":3},{"bar":2,"beats":5}]"#,
            r#"[{"bar":3,"beats":3},{"bar":2,"beats":5}]"#,
            r#"[{"bar":2,"beats":3,"unknown":true}]"#,
        ] {
            store
                .connection
                .execute("UPDATE track_grids SET meter_changes=?1", [json])
                .unwrap();
            assert!(
                matches!(inspect(&store.connection), Err(InspectError::Damaged(_))),
                "{json}"
            );
        }
        let excessive: Vec<_> = (2..=18)
            .map(|bar| crate::beatgrid::MeterChange {
                bar,
                beats: 3,
                denominator: 4,
            })
            .collect();
        store
            .connection
            .execute(
                "UPDATE track_grids SET meter_changes=?1",
                [serde_json::to_string(&excessive).unwrap()],
            )
            .unwrap();
        assert!(matches!(
            inspect(&store.connection),
            Err(InspectError::Damaged(_))
        ));
    }

    #[test]
    fn malformed_tempo_maps_are_rejected_instead_of_merged_or_discarded() {
        let dir = tempfile::tempdir().unwrap();
        let (mut store, _, _) = Store::open(dir.path().join("library.sqlite3")).unwrap();
        let mut data = catalog(dir.path().join("missing.wav"), 27);
        data.tracks[0].grid = Some(crate::beatgrid::BeatGrid::new(120., Duration::ZERO).unwrap());
        store.save(&data).unwrap();
        for json in [
            "[",
            r#"[{"beat":0,"bpm":120}]"#,
            r#"[{"beat":1,"bpm":39}]"#,
            r#"[{"beat":2,"bpm":120},{"beat":2,"bpm":130}]"#,
            r#"[{"beat":3,"bpm":120},{"beat":2,"bpm":130}]"#,
            r#"[{"beat":2,"bpm":120,"unknown":true}]"#,
        ] {
            store
                .connection
                .execute("UPDATE track_grids SET tempo_changes=?1", [json])
                .unwrap();
            assert!(
                matches!(inspect(&store.connection), Err(InspectError::Damaged(_))),
                "{json}"
            );
        }
        let excessive: Vec<_> = (1..=crate::beatgrid::MAX_TEMPO_CHANGES + 1)
            .map(|beat| crate::beatgrid::TempoChange {
                beat: beat as u64,
                bpm: 120.,
            })
            .collect();
        store
            .connection
            .execute(
                "UPDATE track_grids SET tempo_changes=?1",
                [serde_json::to_string(&excessive).unwrap()],
            )
            .unwrap();
        assert!(matches!(
            inspect(&store.connection),
            Err(InspectError::Damaged(_))
        ));
    }

    #[test]
    fn schema_nine_upgrade_and_restart_preserve_variable_tempo_maps() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let (mut store, mut library, _) = Store::open(db.clone()).unwrap();
        let path = dir.path().join("missing.wav");
        library.insert([path.clone()]);
        let base = crate::beatgrid::BeatGrid::new(120., Duration::from_millis(100)).unwrap();
        library.set_grid(&path, Some(base)).unwrap();
        store.save_delta(&library.changes()).unwrap();
        drop(store);

        let connection = connect(&db, false).unwrap();
        connection
            .execute_batch(
                "ALTER TABLE track_grids DROP COLUMN tempo_changes; PRAGMA user_version=9;",
            )
            .unwrap();
        drop(connection);
        let (mut store, mut library, _) = Store::open(db.clone()).unwrap();
        assert_eq!(library.grid(&path), Some(base));

        let variable = base
            .with_tempo_change(4, 90.)
            .unwrap()
            .with_tempo_change(12, 132.5)
            .unwrap();
        library.set_grid(&path, Some(variable)).unwrap();
        let delta = library.changes();
        store.save_delta(&delta).unwrap();
        library.acknowledge(delta.revision);
        drop(store);

        let (_, restored, _) = Store::open(db).unwrap();
        assert_eq!(restored.grid(&path), Some(variable));
        assert_eq!(
            restored.grid(&path).unwrap().tempo_changes(),
            variable.tempo_changes()
        );
    }

    #[test]
    fn schema_ten_meter_maps_default_missing_denominators_to_quarters() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let (mut store, _, _) = Store::open(db.clone()).unwrap();
        let mut data = catalog(dir.path().join("missing.wav"), 27);
        let grid = crate::beatgrid::BeatGrid::new(120., Duration::ZERO)
            .unwrap()
            .with_time_signature_change(2, 3, 4)
            .unwrap();
        data.tracks[0].grid = Some(grid);
        store.save(&data).unwrap();
        store
            .connection
            .execute(
                "UPDATE track_grids SET meter_changes='[{\"bar\":2,\"beats\":3}]'",
                [],
            )
            .unwrap();
        store
            .connection
            .pragma_update(None, "user_version", 10)
            .unwrap();
        drop(store);

        let (store, library, _) = Store::open(db).unwrap();
        let restored = library.catalog().tracks[0].grid.unwrap();
        assert_eq!(restored.meter_changes()[0].denominator, 4);
        assert_eq!(restored.bar_start_beat(2).unwrap(), 4.);
        assert_eq!(
            store
                .connection
                .pragma_query_value(None, "user_version", |row| row.get::<_, i32>(0))
                .unwrap(),
            SCHEMA_VERSION
        );
    }

    #[test]
    fn base_meter_denominators_survive_restart() {
        for denominator in [2, 8, 16] {
            let dir = tempfile::tempdir().unwrap();
            let db = dir.path().join("library.sqlite3");
            let path = dir.path().join("missing.wav");
            let (mut store, _, _) = Store::open(db.clone()).unwrap();
            let mut data = catalog(path.clone(), 27);
            let grid = crate::beatgrid::BeatGrid::new(120., Duration::ZERO)
                .unwrap()
                .with_time_signature(3, denominator)
                .unwrap();
            data.tracks[0].grid = Some(grid);
            store.save(&data).unwrap();
            drop(store);

            let (_, restored, _) = Store::open(db).unwrap();
            let restored_grid = restored.grid(&path).unwrap();
            assert_eq!(restored_grid, grid);
            assert_eq!(
                restored_grid.bar_start_beat(2).unwrap(),
                f64::from(3 * 4) / f64::from(denominator)
            );
        }
    }

    #[test]
    fn schema_eleven_upgrade_defaults_base_meter_denominator_to_quarters() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let (mut store, _, _) = Store::open(db.clone()).unwrap();
        let mut data = catalog(dir.path().join("missing.wav"), 27);
        let grid = crate::beatgrid::BeatGrid::new(120., Duration::ZERO)
            .unwrap()
            .with_time_signature(3, 4)
            .unwrap();
        data.tracks[0].grid = Some(grid);
        store.save(&data).unwrap();
        store
            .connection
            .execute_batch(
                "ALTER TABLE track_grids DROP COLUMN base_meter_denominator; PRAGMA user_version=11;",
            )
            .unwrap();
        drop(store);

        let (store, restored, _) = Store::open(db).unwrap();
        assert_eq!(restored.catalog().tracks[0].grid, Some(grid));
        assert_eq!(
            store
                .connection
                .pragma_query_value(None, "user_version", |row| row.get::<_, i32>(0))
                .unwrap(),
            SCHEMA_VERSION
        );
    }

    #[test]
    fn warp_markers_survive_restart_with_variable_tempo() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let path = dir.path().join("missing.wav");
        let (mut store, _, _) = Store::open(db.clone()).unwrap();
        let mut data = catalog(path.clone(), 27);
        let grid = crate::beatgrid::BeatGrid::new(120., Duration::ZERO)
            .unwrap()
            .with_tempo_change(4, 90.)
            .unwrap()
            .with_warp_marker(4, Duration::from_millis(2_500))
            .unwrap()
            .with_warp_marker(8, Duration::from_millis(5_500))
            .unwrap();
        data.tracks[0].grid = Some(grid);
        store.save(&data).unwrap();
        drop(store);

        let (_, restored, _) = Store::open(db).unwrap();
        assert_eq!(restored.grid(&path), Some(grid));
        assert_eq!(
            restored.grid(&path).unwrap().warp_markers(),
            grid.warp_markers()
        );
    }

    #[test]
    fn schema_twelve_upgrade_defaults_warp_marker_map_to_empty() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let path = dir.path().join("missing.wav");
        let (mut store, _, _) = Store::open(db.clone()).unwrap();
        let mut data = catalog(path.clone(), 27);
        let grid = crate::beatgrid::BeatGrid::new(120., Duration::ZERO).unwrap();
        data.tracks[0].grid = Some(grid);
        store.save(&data).unwrap();
        store
            .connection
            .execute_batch(
                "ALTER TABLE track_grids DROP COLUMN warp_markers; PRAGMA user_version=12;",
            )
            .unwrap();
        drop(store);

        let (store, restored, _) = Store::open(db).unwrap();
        assert_eq!(restored.grid(&path), Some(grid));
        assert!(restored.grid(&path).unwrap().warp_markers().is_empty());
        assert_eq!(
            store
                .connection
                .pragma_query_value(None, "user_version", |row| row.get::<_, i32>(0))
                .unwrap(),
            SCHEMA_VERSION
        );
    }

    #[test]
    fn schema_thirteen_upgrade_adds_smart_crate_query_without_changing_static_crates() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let (mut store, mut library, _) = Store::open(db.clone()).unwrap();
        let crate_id = library.create_crate("Existing crate").unwrap();
        let delta = library.changes();
        store.save_delta(&delta).unwrap();
        store
            .connection
            .execute_batch("ALTER TABLE crates DROP COLUMN smart_query; PRAGMA user_version=13;")
            .unwrap();
        drop(store);

        let (store, restored, _) = Store::open(db).unwrap();
        assert_eq!(restored.crates().entries.len(), 1);
        assert_eq!(restored.crates().entries[0].id, crate_id);
        assert_eq!(restored.crates().entries[0].name, "Existing crate");
        assert_eq!(restored.crates().entries[0].smart_query, None);
        assert_eq!(
            store
                .connection
                .pragma_query_value(None, "user_version", |row| row.get::<_, i32>(0))
                .unwrap(),
            SCHEMA_VERSION
        );
    }

    #[test]
    fn playback_history_delta_survives_restart() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let path = dir.path().join("history-track.wav");
        let (mut store, mut library, _) = Store::open(db.clone()).unwrap();
        library.insert([path.clone()]);
        let delta = library.changes();
        store.save_delta(&delta).unwrap();
        library.acknowledge(delta.revision);

        library.record_play_for_path(&path, 123_456, 1).unwrap();
        let delta = library.changes();
        assert_eq!(delta.history.len(), 1);
        store.save_delta(&delta).unwrap();
        library.acknowledge(delta.revision);
        drop(store);

        let (_, restored, _) = Store::open(db).unwrap();
        let entry = restored.catalog().history;
        assert_eq!(
            entry,
            vec![library::HistoryEntry {
                track_id: 1,
                last_played_ms: 123_456,
                play_count: 1,
                last_deck: 1,
            }]
        );
    }

    #[test]
    fn deck_session_roundtrips_with_stable_track_ids_and_rejects_unknown_tracks() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let (mut store, mut library, _) = Store::open(db.clone()).unwrap();
        library.insert([dir.path().join("deck-a.wav"), dir.path().join("deck-b.wav")]);
        let delta = library.changes();
        store.save_delta(&delta).unwrap();
        library.acknowledge(delta.revision);

        let session = DeckSession {
            decks: [Some(1), Some(2)],
        };
        let empty = library::CatalogDelta {
            edit_times: Vec::new(),
            cloud_edit: None,
            gigs: Default::default(),
            prep_queue: None,
            revision: library.revision(),
            tracks: vec![],
            crates: None,
            memberships: vec![],
            history: vec![],
        };
        store
            .save_session_state_with_decks(&empty, None, None, None, Some(session))
            .unwrap();
        assert_eq!(store.read_deck_session(&library).unwrap(), session);
        assert!(store
            .save_session_state_with_decks(
                &empty,
                None,
                None,
                None,
                Some(DeckSession {
                    decks: [Some(1), Some(999)],
                }),
            )
            .is_err());
        drop(store);

        let (store, restored, _) = Store::open(db).unwrap();
        assert_eq!(store.read_deck_session(&restored).unwrap(), session);
    }

    #[test]
    fn invalid_deck_sessions_are_rejected_and_preserved_by_unrelated_saves() {
        let dir = tempfile::tempdir().unwrap();
        let (mut store, mut library, _) = Store::open(dir.path().join("session.sqlite3")).unwrap();
        library.insert([dir.path().join("track.wav")]);
        let delta = library.changes();
        store.save_delta(&delta).unwrap();
        library.acknowledge(delta.revision);
        for raw in [
            String::new(),
            "x".repeat(257),
            "{invalid".into(),
            r#"{"decks":[0,null]}"#.into(),
            r#"{"decks":[2147483647,null]}"#.into(),
            r#"{"decks":[2,null]}"#.into(),
            r#"{"decks":[1]}"#.into(),
            r#"{"decks":[1,null],"extra":true}"#.into(),
        ] {
            store
                .connection
                .execute(
                    "INSERT OR REPLACE INTO library_meta(key,value) VALUES('deck_session_v1',?1)",
                    [&raw],
                )
                .unwrap();
            assert!(store.read_deck_session(&library).is_err(), "{raw}");
            store
                .save_session_state_with_decks(&library.changes(), None, None, None, None)
                .unwrap();
            let preserved: String = store
                .connection
                .query_row(
                    "SELECT value FROM library_meta WHERE key='deck_session_v1'",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(preserved, raw);
        }
    }

    #[test]
    fn relocation_delta_updates_path_preserves_track_data_and_rolls_back_collisions() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let original_path = dir.path().join("missing-original.wav");
        let existing_file = crate::test_support::wav_file(100, 4_800);
        let replacement_file = crate::test_support::wav_file(200, 4_800);
        let second_replacement_file = crate::test_support::wav_file(300, 4_800);
        let existing_path = std::fs::canonicalize(existing_file.path()).unwrap();
        let replacement_path = std::fs::canonicalize(replacement_file.path()).unwrap();
        let second_replacement_path =
            std::fs::canonicalize(second_replacement_file.path()).unwrap();
        let (mut store, mut library, _) = Store::open(db.clone()).unwrap();
        library.insert([original_path.clone(), existing_path.clone()]);
        let crate_id = library.create_crate("Favorites").unwrap();
        library.select(1);
        library.add_selected_to_crate(crate_id).unwrap();
        let grid = crate::beatgrid::BeatGrid::new(120.0, std::time::Duration::ZERO).unwrap();
        library.set_grid(&original_path, Some(grid)).unwrap();
        let cue = crate::hot_cues::HotCue::new(
            std::time::Duration::from_secs(1),
            "Intro".into(),
            0x112233,
        )
        .unwrap();
        library
            .set_hot_cue(&original_path, 0, Some(cue.clone()))
            .unwrap();
        let saved_loop = crate::saved_loops::SavedLoop::new(
            std::time::Duration::from_secs(1),
            std::time::Duration::from_secs(2),
            "Chorus".into(),
        )
        .unwrap();
        library
            .set_saved_loop(&original_path, 0, Some(saved_loop.clone()))
            .unwrap();
        library.record_play(1, 123_456, 1).unwrap();
        let delta = library.changes();
        store.save_delta(&delta).unwrap();
        library.acknowledge(delta.revision);

        assert!(library
            .relocate_track(1, replacement_path.clone(), Default::default())
            .unwrap());
        assert!(library
            .relocate_track(2, second_replacement_path.clone(), Default::default())
            .unwrap());
        assert!(library
            .relocate_track(1, existing_path.clone(), Default::default())
            .unwrap());
        let relocation = library.changes();
        store.save_delta(&relocation).unwrap();
        library.acknowledge(relocation.revision);

        let mut collision = library
            .catalog()
            .tracks
            .into_iter()
            .find(|track| track.id == 1)
            .unwrap();
        collision.path = second_replacement_path.clone();
        let conflicting_delta = library::CatalogDelta {
            edit_times: Vec::new(),
            cloud_edit: None,
            gigs: Default::default(),
            prep_queue: None,
            revision: 1,
            tracks: vec![collision],
            crates: None,
            memberships: vec![],
            history: vec![],
        };
        assert!(store.save_delta(&conflicting_delta).is_err());
        drop(store);

        let (_, restored, _) = Store::open(db).unwrap();
        let restored_track = restored.track_by_id(1).unwrap();
        assert_eq!(restored_track.path, existing_path);
        assert_eq!(restored_track.id, 1);
        assert_eq!(
            restored.track_by_id(2).unwrap().path,
            second_replacement_path
        );
        assert_eq!(restored.crates().entries[0].tracks, HashSet::from([1]));
        assert_eq!(
            restored.catalog().history,
            vec![library::HistoryEntry {
                track_id: 1,
                last_played_ms: 123_456,
                play_count: 1,
                last_deck: 1,
            }]
        );
        assert_eq!(restored.grid(&existing_path), Some(grid));
        assert_eq!(
            restored.hot_cues(&existing_path).slots()[0],
            Some(cue.clone())
        );
        assert_eq!(
            restored.saved_loops(&existing_path).slots()[0],
            Some(saved_loop.clone())
        );
    }

    #[test]
    fn schema_fourteen_upgrade_adds_empty_playback_history() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let (store, _, _) = Store::open(db.clone()).unwrap();
        store
            .connection
            .execute_batch("DROP TABLE track_history; PRAGMA user_version=14;")
            .unwrap();
        drop(store);

        let (store, restored, _) = Store::open(db).unwrap();
        assert!(restored.catalog().history.is_empty());
        assert_eq!(
            store
                .connection
                .pragma_query_value(None, "user_version", |row| row.get::<_, i32>(0))
                .unwrap(),
            SCHEMA_VERSION
        );
    }
    #[test]
    fn track_analysis_upgrade_delta_restart_clear_and_rollback() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let (mut store, _, _) = Store::open(db.clone()).unwrap();
        let mut data = catalog(dir.path().join("track.wav"), 7);
        store.save(&data).unwrap();
        store
            .connection
            .execute_batch("DROP TABLE track_analysis; PRAGMA user_version=15;")
            .unwrap();
        drop(store);
        let (mut store, restored, _) = Store::open(db.clone()).unwrap();
        assert!(restored.catalog().tracks[0].metadata.analysis.is_none());
        let analysis = crate::audio_analyzer::TrackAnalysisResult {
            beat_anchor_ms: Some(420),
            analyzed_ms: Some(45000),
            estimated_energy: Some(6),
            key_confidence_percent: None,
            pitch_class_profile: None,
            energy_percent: None,
            analyzed_at: None,
            bpm_confidence_percent: None,
            detected_beats: None,
            detected_meter: None,
            phrase_boundaries_ms: vec![16000, 32000],
            file_path: data.tracks[0].path.to_string_lossy().into_owned(),
            bpm: 123.4,
            musical_key: "8A".into(),
            gain: 0.75,
            waveform_overview: vec![0, 127, 255],
            is_corrupt: false,
        };
        data.tracks[0].metadata.analysis = Some(analysis.clone());
        let delta = crate::library::CatalogDelta {
            edit_times: Vec::new(),
            cloud_edit: None,
            gigs: Default::default(),
            prep_queue: None,
            tracks: data.tracks.clone(),
            revision: 1,
            crates: None,
            memberships: vec![],
            history: vec![],
        };
        store.save_delta(&delta).unwrap();
        drop(store);
        let (mut store, restored, _) = Store::open(db).unwrap();
        assert_eq!(
            restored.catalog().tracks[0].metadata.analysis,
            Some(analysis)
        );
        let mut bad = crate::library::CatalogDelta {
            edit_times: Vec::new(),
            cloud_edit: None,
            gigs: Default::default(),
            prep_queue: None,
            tracks: delta.tracks.clone(),
            revision: 2,
            crates: None,
            memberships: vec![],
            history: vec![],
        };
        bad.tracks[0].metadata.title = "must roll back".into();
        bad.tracks[0].metadata.analysis.as_mut().unwrap().file_path = "wrong.wav".into();
        assert!(store.save_delta(&bad).is_err());
        assert_ne!(
            inspect(&store.connection).unwrap().unwrap().tracks[0]
                .metadata
                .title,
            "must roll back"
        );
        let mut clear = delta;
        clear.tracks[0].metadata.analysis = None;
        store.save_delta(&clear).unwrap();
        assert!(inspect(&store.connection).unwrap().unwrap().tracks[0]
            .metadata
            .analysis
            .is_none());
    }
    #[test]
    fn malformed_or_oversized_track_analysis_is_not_silently_accepted() {
        let dir = tempfile::tempdir().unwrap();
        let (mut store, _, _) = Store::open(dir.path().join("library.sqlite3")).unwrap();
        let data = catalog(dir.path().join("track.wav"), 7);
        store.save(&data).unwrap();
        store
            .connection
            .execute(
                "INSERT INTO track_analysis(track_id,result) VALUES(7,'{}')",
                [],
            )
            .unwrap();
        assert!(matches!(
            inspect(&store.connection),
            Err(InspectError::Damaged(_))
        ));
        assert!(store
            .connection
            .execute(
                "UPDATE track_analysis SET result=?1",
                [String::from_utf8(vec![b' '; 65537]).unwrap()]
            )
            .is_err());
    }

    #[test]
    fn malformed_warp_marker_maps_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let (mut store, _, _) = Store::open(dir.path().join("library.sqlite3")).unwrap();
        let mut data = catalog(dir.path().join("missing.wav"), 27);
        data.tracks[0].grid = Some(crate::beatgrid::BeatGrid::new(120., Duration::ZERO).unwrap());
        store.save(&data).unwrap();
        for json in [
            "[",
            r#"[{"beat":0,"position_ns":1000000000}]"#,
            r#"[{"beat":2,"position_ns":1000000000},{"beat":2,"position_ns":2000000000}]"#,
            r#"[{"beat":3,"position_ns":2000000000},{"beat":2,"position_ns":3000000000}]"#,
            r#"[{"beat":2,"position_ns":2000000000},{"beat":3,"position_ns":1000000000}]"#,
            r#"[{"beat":2,"position_ns":2000000000,"unknown":true}]"#,
        ] {
            store
                .connection
                .execute("UPDATE track_grids SET warp_markers=?1", [json])
                .unwrap();
            assert!(
                matches!(inspect(&store.connection), Err(InspectError::Damaged(_))),
                "{json}"
            );
        }
        let excessive: Vec<_> = (1..=crate::beatgrid::MAX_WARP_MARKERS + 1)
            .map(|beat| crate::beatgrid::WarpMarker {
                beat: beat as u64,
                position_ns: beat as u64 * 1_000_000_000,
            })
            .collect();
        store
            .connection
            .execute(
                "UPDATE track_grids SET warp_markers=?1",
                [serde_json::to_string(&excessive).unwrap()],
            )
            .unwrap();
        assert!(matches!(
            inspect(&store.connection),
            Err(InspectError::Damaged(_))
        ));
    }

    #[test]
    fn schema_seven_upgrade_preserves_grid_and_persists_mixed_meter_deltas() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let (mut store, _, _) = Store::open(db.clone()).unwrap();
        let mut data = catalog(dir.path().join("missing.wav"), 27);
        let base = crate::beatgrid::BeatGrid::new(120., Duration::ZERO)
            .unwrap()
            .with_time_signature(3, 4)
            .unwrap();
        data.tracks[0].grid = Some(base);
        store.save(&data).unwrap();
        store
            .connection
            .execute_batch(
                "ALTER TABLE track_grids DROP COLUMN meter_changes; PRAGMA user_version=7;",
            )
            .unwrap();
        drop(store);
        let (mut store, mut library, _) = Store::open(db.clone()).unwrap();
        let path = library.catalog().tracks[0].path.clone();
        assert_eq!(library.grid(&path), Some(base));
        let mixed = base
            .with_time_signature_change(2, 5, 4)
            .unwrap()
            .with_time_signature_change(7, 4, 4)
            .unwrap();
        library.set_grid(&path, Some(mixed)).unwrap();
        store.save_delta(&library.changes()).unwrap();
        drop(store);
        let (mut store, library, _) = Store::open(db.clone()).unwrap();
        assert_eq!(library.grid(&path), Some(mixed));
        let mut data = library.catalog();
        data.tracks[0].grid = Some(mixed.without_meter_change(2).unwrap());
        store.save(&data).unwrap();
        drop(store);
        let (_, library, _) = Store::open(db).unwrap();
        assert_eq!(
            library.grid(&path).unwrap().meter_changes(),
            &[crate::beatgrid::MeterChange {
                bar: 7,
                beats: 4,
                denominator: 4,
            }]
        );
    }
    #[test]
    fn due_checkpoint_failure_retains_pending_backup_and_empty_delta_retries_it() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let (mut store, _, _) = Store::open(db.clone()).unwrap();
        let data = catalog(dir.path().join("checkpoint-marker.wav"), 1);
        store
            .save_delta(&library::CatalogDelta {
                edit_times: Vec::new(),
                cloud_edit: None,
                gigs: Default::default(),
                prep_queue: None,
                revision: 1,
                tracks: data.tracks,
                crates: None,
                memberships: Vec::new(),
                history: Vec::new(),
            })
            .unwrap();
        let backup = side_path(&db, ".bak");
        fs::remove_file(&backup).unwrap();
        fs::create_dir(&backup).unwrap();
        store.last_checkpoint = Some(Instant::now() - Duration::from_secs(61));
        assert!(store.checkpoint(false).is_err());
        assert!(store.backup_pending);
        assert_eq!(rows(&store), vec![1]);
        fs::remove_dir(&backup).unwrap();
        store
            .save_delta(&library::CatalogDelta {
                edit_times: Vec::new(),
                cloud_edit: None,
                gigs: Default::default(),
                prep_queue: None,
                revision: 1,
                tracks: Vec::new(),
                crates: None,
                memberships: Vec::new(),
                history: Vec::new(),
            })
            .unwrap();
        assert!(backup.is_file());
        assert!(!store.backup_pending);
    }
    #[test]
    fn timed_checkpoint_updates_backup_while_worker_is_idle() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let worker =
            Worker::start_with_checkpoint_interval(db.clone(), Duration::from_millis(20)).unwrap();
        assert!(matches!(
            worker.events.recv().unwrap(),
            Event::Loaded(Ok(_))
        ));
        let data = catalog(dir.path().join("checkpoint-marker.wav"), 1);
        worker
            .save_delta(library::CatalogDelta {
                edit_times: Vec::new(),
                cloud_edit: None,
                gigs: Default::default(),
                prep_queue: None,
                revision: 1,
                tracks: data.tracks,
                crates: None,
                memberships: Vec::new(),
                history: Vec::new(),
            })
            .unwrap();
        assert!(matches!(
            worker.events.recv().unwrap(),
            Event::Saved(Ok(()))
        ));
        let needle = b"checkpoint-marker.wav";
        let until = Instant::now() + Duration::from_secs(3);
        loop {
            let bytes = fs::read(side_path(&db, ".bak")).unwrap();
            if bytes.windows(needle.len()).any(|s| s == needle) {
                break;
            }
            assert!(
                Instant::now() < until,
                "idle checkpoint did not refresh backup"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        worker.close_delta(None).unwrap();
        let (_store, restored, _) = Store::open(db).unwrap();
        assert_eq!(restored.len(), 1);
    }
    #[test]
    fn delta_saves_bound_row_writes_preserve_other_tracks_and_roll_back_failed_cues() {
        for size in [1000, 10000] {
            let dir = tempfile::tempdir().unwrap();
            let db = dir.path().join("library.sqlite3");
            let (mut store, _, _) = Store::open(db.clone()).unwrap();
            let mut data = catalog(dir.path().join("1.wav"), 1);
            let template = data.tracks[0].clone();
            for id in 2..=size {
                let mut record = template.clone();
                record.id = id;
                record.path = dir.path().join(format!("{id}.wav"));
                data.tracks.push(record);
            }
            let cue = |position, name| {
                crate::hot_cues::HotCue::new(Duration::from_secs(position), name, 0x112233).unwrap()
            };
            data.tracks[42]
                .hot_cues
                .set(0, Some(cue(1, "Unrelated".into())))
                .unwrap();
            store.save(&data).unwrap();
            let mut target = data.tracks[41].clone();
            target
                .hot_cues
                .set(0, Some(cue(1, "First".into())))
                .unwrap();
            let mut delta = library::CatalogDelta {
                edit_times: Vec::new(),
                cloud_edit: None,
                gigs: Default::default(),
                prep_queue: None,
                revision: 1,
                tracks: vec![target],
                crates: None,
                memberships: Vec::new(),
                history: Vec::new(),
            };
            store.save_delta(&delta).unwrap();
            let checkpoint = store.last_checkpoint;
            let backup = fs::read(side_path(&db, ".bak")).unwrap();
            let before = store.connection.total_changes();
            delta.tracks[0]
                .hot_cues
                .set(0, Some(cue(2, "Second".into())))
                .unwrap();
            let start = Instant::now();
            store.save_delta(&delta).unwrap();
            let elapsed = start.elapsed();
            let writes = store.connection.total_changes() - before;
            assert!(
                (1..=20).contains(&writes),
                "{size} tracks changed {writes} rows"
            );
            assert_eq!(checkpoint, store.last_checkpoint);
            assert_eq!(fs::read(side_path(&db, ".bak")).unwrap(), backup);
            store.connection.execute_batch("CREATE TRIGGER reject_delta BEFORE INSERT ON track_hot_cues WHEN NEW.track_id=42 BEGIN SELECT RAISE(ABORT,'injected delta failure'); END;").unwrap();
            delta.tracks[0]
                .hot_cues
                .set(0, Some(cue(3, "Latest".into())))
                .unwrap();
            assert!(store.save_delta(&delta).is_err());
            let restored = inspect(&store.connection).unwrap().unwrap();
            assert_eq!(
                restored
                    .tracks
                    .iter()
                    .find(|t| t.id == 42)
                    .unwrap()
                    .hot_cues
                    .slots()[0]
                    .as_ref()
                    .unwrap()
                    .name(),
                "Second"
            );
            assert_eq!(
                restored
                    .tracks
                    .iter()
                    .find(|t| t.id == 43)
                    .unwrap()
                    .hot_cues
                    .slots()[0]
                    .as_ref()
                    .unwrap()
                    .name(),
                "Unrelated"
            );
            store
                .connection
                .execute_batch("DROP TRIGGER reject_delta")
                .unwrap();
            store.save_delta(&delta).unwrap();
            store.checkpoint(true).unwrap();
            drop(store);
            let (_store, restored, _) = Store::open(db).unwrap();
            assert_eq!(restored.len(), size as usize);
            assert_eq!(
                restored.hot_cues(&delta.tracks[0].path).slots()[0]
                    .as_ref()
                    .unwrap()
                    .name(),
                "Latest"
            );
            println!("delta SQL: {size} tracks, {writes} changed rows, {elapsed:?}");
        }
    }
    #[test]
    fn migrates_unicode_and_missing_paths_with_ids_and_preserves_both_json_files() {
        let dir = tempfile::tempdir().unwrap();
        let legacy = dir.path().join("library.json");
        let music = dir.path().join("Música 日本.wav");
        fs::write(&music, b"fixture").unwrap();
        let mut data = catalog(music.clone(), 27);
        data.tracks.push(SavedTrack {
            hot_cues: Default::default(),
            saved_loops: Default::default(),
            id: 91,
            path: dir.path().join("missing.mp3"),
            metadata: Default::default(),
            grid: None,
        });
        let original = json(&legacy, &data);
        let backup = json(
            &side_path(&legacy, ".bak"),
            &catalog(dir.path().join("old.wav"), 4),
        );
        let (store, mut library, note) = Store::open(legacy.clone()).unwrap();
        assert!(note.contains("Migrated JSON library"));
        assert_eq!(store.path, legacy.with_extension("sqlite3"));
        assert_eq!(
            library.visible().iter().find(|t| t.id == 27).unwrap().path,
            music
        );
        assert_eq!(library.missing_count(), 1);
        library.insert([dir.path().join("next.wav")]);
        assert_eq!(library.catalog().tracks.last().unwrap().id, 92);
        assert_eq!(rows(&store), vec![27, 91]);
        let source: String = store
            .connection
            .query_row(
                "SELECT value FROM library_meta WHERE key='initial_source'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(source, "JSON library");
        assert_eq!(fs::read(&legacy).unwrap(), original);
        assert_eq!(fs::read(side_path(&legacy, ".bak")).unwrap(), backup);
        drop(store);
        // An old file changed by another program must NEVER be imported over initialized SQLite.
        fs::write(&legacy, b"now invalid").unwrap();
        let (store, library, note) = Store::open(legacy).unwrap();
        assert_eq!(note, "SQLite library restored");
        assert_eq!(rows(&store), vec![27, 91]);
        assert_eq!(library.len(), 2);
    }
    #[test]
    fn json_backup_migrates_when_primary_is_damaged_or_missing() {
        for absent in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let legacy = dir.path().join("library.json");
            if !absent {
                fs::write(&legacy, b"partial").unwrap();
            }
            let bytes = json(
                &side_path(&legacy, ".bak"),
                &catalog(dir.path().join("one.wav"), 9),
            );
            let (store, _, note) = Store::open(legacy.clone()).unwrap();
            assert!(note.contains("JSON backup"));
            assert_eq!(rows(&store), vec![9]);
            assert_eq!(fs::read(side_path(&legacy, ".bak")).unwrap(), bytes);
            if !absent {
                assert_eq!(fs::read(legacy).unwrap(), b"partial");
            }
        }
    }
    #[test]
    fn damaged_unknown_or_invalid_json_never_creates_database_or_changes_sources() {
        for bytes in [
            b"broken".as_slice(),
            br#"{"version":2,"tracks":[],"future":true}"#,
            br#"{"version":1,"tracks":[{"id":0,"path":"relative.wav"}]}"#,
        ] {
            let dir = tempfile::tempdir().unwrap();
            let legacy = dir.path().join("library.json");
            fs::write(&legacy, bytes).unwrap();
            if bytes.starts_with(b"{\"version\":2") {
                json(
                    &side_path(&legacy, ".bak"),
                    &catalog(dir.path().join("old.wav"), 1),
                );
            }
            assert!(Store::open(legacy.clone()).is_err());
            assert_eq!(fs::read(&legacy).unwrap(), bytes);
            assert!(!legacy.with_extension("sqlite3").exists());
        }
        let dir = tempfile::tempdir().unwrap();
        let legacy = dir.path().join("large.json");
        File::create(&legacy)
            .unwrap()
            .set_len(32 * 1024 * 1024 + 1)
            .unwrap();
        assert!(crate::legacy_catalog::load(&legacy)
            .err()
            .unwrap()
            .contains("32 MiB"));
    }
    #[test]
    fn fresh_database_and_legacy_override_resolve_to_same_profile_without_losing_ids() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let (mut store, _, note) = Store::open(db.clone()).unwrap();
        assert_eq!(note, "New SQLite library");
        store
            .save(&catalog(dir.path().join("one.wav"), 27))
            .unwrap();
        drop(store);
        let (store, mut library, _) = Store::open(db.with_extension("json")).unwrap();
        assert_eq!(rows(&store), vec![27]);
        library.insert([dir.path().join("new.mp3")]);
        assert_eq!(library.catalog().tracks[1].id, 28);
        assert!(paths(Path::new("relative.sqlite3")).is_err());
    }
    #[test]
    fn schema_creation_and_import_are_one_transaction_and_can_be_retried() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let mut connection = connect(&db, true).unwrap();
        configure(&connection).unwrap();
        let mut data = catalog(dir.path().join("first.wav"), 1);
        data.tracks.push(SavedTrack {
            hot_cues: Default::default(),
            saved_loops: Default::default(),
            id: 0,
            path: dir.path().join("invalid.wav"),
            metadata: Default::default(),
            grid: None,
        });
        assert!(initialize(&mut connection, &data, "test fault").is_err());
        assert!(inspect(&connection).unwrap().is_none());
        let count: i32 = connection
            .query_row(
                "SELECT count(*) FROM sqlite_schema WHERE name NOT LIKE 'sqlite_%'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count, 0);
        data.tracks.pop();
        initialize(&mut connection, &data, "retry").unwrap();
        assert_eq!(inspect(&connection).unwrap().unwrap().tracks[0].id, 1);
    }
    #[test]
    fn transaction_failure_rolls_back_prior_deletions_and_partial_inserts_then_retry_succeeds() {
        let dir = tempfile::tempdir().unwrap();
        let (mut store, _, _) = Store::open(dir.path().join("library.sqlite3")).unwrap();
        store
            .save(&catalog(dir.path().join("first.wav"), 1))
            .unwrap();
        store.connection.execute_batch("CREATE TRIGGER fail_insert BEFORE INSERT ON tracks WHEN NEW.id=3 BEGIN SELECT RAISE(ABORT,'injected failure'); END;").unwrap();
        let mut data = catalog(dir.path().join("second.wav"), 2);
        data.tracks.push(SavedTrack {
            hot_cues: Default::default(),
            saved_loops: Default::default(),
            id: 3,
            path: dir.path().join("third.mp3"),
            metadata: Default::default(),
            grid: None,
        });
        assert!(store
            .save(&data)
            .err()
            .unwrap()
            .contains("injected failure"));
        assert_eq!(rows(&store), vec![1]);
        store
            .connection
            .execute_batch("DROP TRIGGER fail_insert")
            .unwrap();
        store.save(&data).unwrap();
        assert_eq!(rows(&store), vec![2, 3]);
    }
    #[test]
    fn future_schema_and_foreign_sqlite_database_are_never_overwritten_from_json_or_backup() {
        for foreign in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let db = dir.path().join("library.sqlite3");
            let (mut store, _, _) = Store::open(db.clone()).unwrap();
            store.save(&catalog(dir.path().join("one.wav"), 1)).unwrap();
            if foreign {
                store
                    .connection
                    .pragma_update(None, "application_id", 42)
                    .unwrap();
            } else {
                store
                    .connection
                    .pragma_update(None, "user_version", SCHEMA_VERSION + 1)
                    .unwrap();
            }
            drop(store);
            json(
                &db.with_extension("json"),
                &catalog(dir.path().join("old.wav"), 2),
            );
            let original = fs::read(&db).unwrap();
            assert!(Store::open(db.clone())
                .err()
                .unwrap()
                .contains("original preserved"));
            assert_eq!(fs::read(db).unwrap(), original);
        }
    }
    #[test]
    fn damaged_sqlite_recovers_previous_good_backup_and_preserves_damaged_file() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let (mut store, _, _) = Store::open(db.clone()).unwrap();
        store
            .save(&catalog(dir.path().join("first.wav"), 11))
            .unwrap();
        store
            .save(&catalog(dir.path().join("second.mp3"), 12))
            .unwrap();
        drop(store);
        fs::write(&db, b"damaged SQLite database").unwrap();
        let (store, library, note) = Store::open(db).unwrap();
        assert!(note.contains("recovered from backup"));
        assert_eq!(library.catalog().tracks[0].id, 11);
        assert_eq!(rows(&store), vec![11]);
        let preserved = fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .find(|f| f.file_name().to_string_lossy().contains(".damaged.stage-"))
            .unwrap();
        assert_eq!(
            fs::read(preserved.path()).unwrap(),
            b"damaged SQLite database"
        );
    }
    #[test]
    fn unrecoverable_database_is_not_recreated_from_stale_json() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        fs::write(&db, b"broken SQLite").unwrap();
        json(
            &db.with_extension("json"),
            &catalog(dir.path().join("stale.wav"), 1),
        );
        assert!(Store::open(db.clone()).is_err());
        assert_eq!(fs::read(&db).unwrap(), b"broken SQLite");
        fs::write(side_path(&db, ".bak"), b"broken backup").unwrap();
        assert!(Store::open(db.clone()).is_err());
        assert_eq!(fs::read(db).unwrap(), b"broken SQLite");
    }
    #[test]
    fn locks_exclude_current_and_json_era_writers_and_release_on_close() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let legacy = db.with_extension("json");
        let old = lock(&legacy).unwrap();
        assert!(Store::open(db.clone()).err().unwrap().contains("locked"));
        assert!(!db.exists());
        drop(old);
        let (store, _, _) = Store::open(db.clone()).unwrap();
        assert!(Store::open(db.clone()).is_err());
        assert!(lock(&legacy).is_err());
        drop(store);
        assert!(Store::open(db).is_ok());
    }
    #[test]
    fn worker_close_flushes_latest_snapshot_before_restart() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let worker = Worker::start(db.clone()).unwrap();
        assert!(matches!(
            worker.events.recv().unwrap(),
            Event::Loaded(Ok(_))
        ));
        worker
            .save(catalog(dir.path().join("first.wav"), 1))
            .unwrap();
        worker
            .close(Some(catalog(dir.path().join("latest.wav"), 2)))
            .unwrap();
        let worker = Worker::start(db).unwrap();
        let Event::Loaded(Ok(loaded)) = worker.events.recv().unwrap() else {
            panic!("restore failed")
        };
        assert_eq!(loaded.library.catalog().tracks[0].id, 2);
        worker.close(None).unwrap();
    }
    // Invoked only by the isolated child-process test below; normal suite execution is a no-op.
    #[test]
    fn crash_fixture() {
        let Some(path) = std::env::var_os("DRDJ_SQLITE_CRASH_TEST_PATH") else {
            return;
        };
        let db = PathBuf::from(path);
        let (mut store, _, _) = Store::open(db.clone()).unwrap();
        store
            .save(&catalog(db.with_file_name("committed.wav"), 1))
            .unwrap();
        store
            .connection
            .execute_batch("PRAGMA cache_size=1; BEGIN IMMEDIATE; DELETE FROM tracks;")
            .unwrap();
        for id in 2..2002 {
            let path = db.with_file_name(format!("pending-{id}.wav"));
            store
                .connection
                .execute(
                    "INSERT INTO tracks(id,path,path_key) VALUES (?1,?2,?2)",
                    rusqlite::params![id, path.to_str().unwrap()],
                )
                .unwrap();
        }
        fs::write(
            side_path(&db, ".ready"),
            b"uncommitted transaction with cache spills",
        )
        .unwrap();
        loop {
            thread::park();
        }
    }
    #[test]
    fn process_termination_recovers_hot_journal_and_releases_os_locks() {
        use std::process::{Child, Command, Stdio};
        struct TestChild(Child);
        impl Drop for TestChild {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let mut child = TestChild(
            Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "library_store::tests::crash_fixture",
                    "--nocapture",
                ])
                .env("DRDJ_SQLITE_CRASH_TEST_PATH", &db)
                .stdout(Stdio::null())
                .stderr(Stdio::inherit())
                .spawn()
                .unwrap(),
        );
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while !side_path(&db, ".ready").exists() {
            assert!(
                child.0.try_wait().unwrap().is_none(),
                "child failed before ready"
            );
            assert!(
                std::time::Instant::now() < deadline,
                "child did not reach uncommitted transaction"
            );
            thread::sleep(Duration::from_millis(2));
        }
        assert!(side_path(&db, "-journal").exists());
        assert!(Store::open(db.clone()).err().unwrap().contains("locked"));
        child.0.kill().unwrap();
        child.0.wait().unwrap();
        let (store, _, note) = Store::open(db).unwrap();
        assert_eq!(note, "SQLite library restored");
        assert_eq!(rows(&store), vec![1]);
        let check: String = store
            .connection
            .query_row("PRAGMA integrity_check", [], |r| r.get(0))
            .unwrap();
        assert_eq!(check, "ok");
    }
    #[test]
    fn upgrades_version_one_transactionally_and_caches_tags_for_missing_media() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let file = crate::test_support::tagged_wav(
            "Old catalog title",
            "Original artist",
            "Original album",
        );
        let connection = connect(&db, true).unwrap();
        connection.execute_batch("CREATE TABLE tracks(id INTEGER PRIMARY KEY,path TEXT NOT NULL,path_key TEXT NOT NULL UNIQUE) STRICT; CREATE TABLE library_meta(key TEXT PRIMARY KEY,value TEXT NOT NULL) STRICT;").unwrap();
        connection
            .pragma_update(None, "application_id", APPLICATION_ID)
            .unwrap();
        connection.pragma_update(None, "user_version", 1).unwrap();
        connection
            .execute(
                "INSERT INTO tracks VALUES(73,?1,?2)",
                rusqlite::params![
                    file.path().to_str().unwrap(),
                    library::identity(file.path()).to_str().unwrap()
                ],
            )
            .unwrap();
        drop(connection);
        let (store, library, _) = Store::open(db.clone()).unwrap();
        let version: i32 = store
            .connection
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
        let meta = &library.visible()[0].metadata;
        assert_eq!(meta.title, "Old catalog title");
        assert_eq!(meta.artist, "Original artist");
        assert_eq!(meta.album, "Original album");
        assert_eq!(meta.duration_ms, Some(1000));
        assert!(!meta.duration_exact);
        assert_eq!(rows(&store), vec![73]);
        assert_eq!(
            inspect(&store.connection).unwrap().unwrap().tracks[0].metadata,
            *meta
        );
        drop(store);
        drop(file);
        let (store, library, _) = Store::open(db).unwrap();
        assert_eq!(rows(&store), vec![73]);
        assert_eq!(library.missing_count(), 1);
        assert_eq!(library.visible()[0].metadata.title, "Old catalog title");
    }
    #[test]
    fn failed_metadata_schema_upgrade_preserves_version_one_rows() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let connection = connect(&db, true).unwrap();
        connection.execute_batch("CREATE TABLE tracks(id INTEGER PRIMARY KEY,path TEXT NOT NULL,path_key TEXT NOT NULL UNIQUE) STRICT; CREATE TABLE library_meta(key TEXT PRIMARY KEY,value TEXT NOT NULL) STRICT; CREATE TABLE track_metadata(block_upgrade INTEGER);").unwrap();
        connection
            .pragma_update(None, "application_id", APPLICATION_ID)
            .unwrap();
        connection.pragma_update(None, "user_version", 1).unwrap();
        let path = dir.path().join("missing.wav");
        connection
            .execute(
                "INSERT INTO tracks VALUES(9,?1,?2)",
                rusqlite::params![
                    path.to_str().unwrap(),
                    library::identity(&path).to_str().unwrap()
                ],
            )
            .unwrap();
        drop(connection);
        assert!(Store::open(db.clone()).is_err());
        let connection = connect(&db, false).unwrap();
        assert_eq!(
            connection
                .pragma_query_value(None, "user_version", |r| r.get::<_, i32>(0))
                .unwrap(),
            1
        );
        assert_eq!(
            connection
                .query_row("SELECT id FROM tracks", [], |r| r.get::<_, i32>(0))
                .unwrap(),
            9
        );
    }
    #[test]
    fn crate_memberships_and_deleted_id_high_water_survive_restart() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let (mut store, _, _) = Store::open(db.clone()).unwrap();
        let mut data = catalog(dir.path().join("one.wav"), 1);
        let first = data.crates.create("Música 日本").unwrap();
        let last = data.crates.create("Warmup").unwrap();
        data.crates.add(first, 1).unwrap();
        data.crates.add(last, 1).unwrap();
        store.save(&data).unwrap();
        drop(store);
        let (mut store, library, _) = Store::open(db.clone()).unwrap();
        let mut data = library.catalog();
        assert_eq!(data.crates.entries.len(), 2);
        assert_eq!(data.crates.entries[0].tracks, HashSet::from([1]));
        data.crates.delete(last).unwrap();
        data.crates.delete(first).unwrap();
        store.save(&data).unwrap();
        drop(store);
        let (_, library, _) = Store::open(db).unwrap();
        let mut data = library.catalog();
        assert!(data.crates.entries.is_empty());
        assert!(data.crates.create("Next").unwrap() > last);
        assert_eq!(data.tracks[0].id, 1);
    }
    fn expected_clock_writes(store: &Store, delta: &crate::library::CatalogDelta) -> u64 {
        delta
            .edit_times
            .iter()
            .filter(|&&(doc, time)| {
                super::cloud_clock::read(&store.connection, doc)
                    .unwrap()
                    .is_none_or(|old| time > old)
            })
            .count() as u64
    }

    #[test]
    fn membership_deltas_are_bounded_atomic_and_survive_restart() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let (mut store, _, _) = Store::open(db.clone()).unwrap();
        let mut data = catalog(dir.path().join("1.wav"), 1);
        let template = data.tracks[0].clone();
        for id in 2..=2000 {
            let mut track = template.clone();
            track.id = id;
            track.path = dir.path().join(format!("{id}.wav"));
            data.tracks.push(track);
        }
        let first = data.crates.create("First").unwrap();
        let other = data.crates.create("Other").unwrap();
        data.crates.add_many(first, &(1..=1000).collect()).unwrap();
        data.crates
            .add_many(other, &(500..=1500).collect())
            .unwrap();
        store.save(&data).unwrap();
        let mut library = Library::restore(data).unwrap();
        store.connection.execute_batch("CREATE TRIGGER no_snapshot BEFORE DELETE ON crates BEGIN SELECT RAISE(ABORT,'unexpected snapshot'); END;").unwrap();
        assert_eq!(
            library
                .add_paths_to_crate(
                    first,
                    &[dir.path().join("1001.wav"), dir.path().join("2000.wav")]
                )
                .unwrap(),
            2
        );
        let delta = library.changes();
        assert!(delta.crates.is_none());
        assert_eq!(delta.memberships.len(), 2);
        let clocks = expected_clock_writes(&store, &delta);
        let before = store.connection.total_changes();
        store.save_delta(&delta).unwrap();
        assert_eq!(store.connection.total_changes() - before, 2 + clocks);
        library.acknowledge(delta.revision);
        library.select_crate(first).unwrap();
        library.select(1);
        assert!(library.remove_selected_from_crate().unwrap());
        assert_eq!(
            library
                .add_paths_to_crate(first, &[dir.path().join("1501.wav")])
                .unwrap(),
            1
        );
        let delta = library.changes();
        store.connection.execute_batch("CREATE TRIGGER reject_membership BEFORE INSERT ON crate_tracks WHEN NEW.track_id=1501 BEGIN SELECT RAISE(ABORT,'membership failure'); END;").unwrap();
        assert!(store
            .save_delta(&delta)
            .unwrap_err()
            .contains("membership failure"));
        let old = inspect(&store.connection).unwrap().unwrap();
        assert!(old.crates.entries[0].tracks.contains(&1));
        assert!(!old.crates.entries[0].tracks.contains(&1501));
        assert_eq!(old.crates.entries[1].tracks.len(), 1001);
        store
            .connection
            .execute_batch("DROP TRIGGER reject_membership")
            .unwrap();
        let clocks = expected_clock_writes(&store, &delta);
        let before = store.connection.total_changes();
        store.save_delta(&delta).unwrap();
        assert_eq!(store.connection.total_changes() - before, 2 + clocks);
        library.acknowledge(delta.revision);
        assert!(!library.has_changes());
        store
            .connection
            .execute_batch("DROP TRIGGER no_snapshot")
            .unwrap();
        drop(store);
        let (_, restored, _) = Store::open(db).unwrap();
        let catalog = restored.catalog();
        let first_entry = catalog
            .crates
            .entries
            .iter()
            .find(|c| c.id == first)
            .unwrap();
        let other_entry = catalog
            .crates
            .entries
            .iter()
            .find(|c| c.id == other)
            .unwrap();
        assert!(!first_entry.tracks.contains(&1));
        assert!(first_entry.tracks.contains(&1501));
        assert!(first_entry.tracks.contains(&1001));
        assert!(first_entry.tracks.contains(&2000));
        assert_eq!(other_entry.tracks.len(), 1001);
    }

    #[test]
    fn crate_structure_deltas_swap_names_without_rewriting_memberships_and_rollback() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let (mut store, _, _) = Store::open(db.clone()).unwrap();
        let mut data = catalog(dir.path().join("1.wav"), 1);
        let template = data.tracks[0].clone();
        for id in 2..=1000 {
            let mut track = template.clone();
            track.id = id;
            track.path = dir.path().join(format!("{id}.wav"));
            data.tracks.push(track);
        }
        let a = data.crates.create("Alpha").unwrap();
        let b = data.crates.create("Beta").unwrap();
        data.crates.add_many(a, &(1..=1000).collect()).unwrap();
        data.crates.add_many(b, &(1..=500).collect()).unwrap();
        store.save(&data).unwrap();
        let mut library = Library::restore(data).unwrap();
        library.rename_crate(a, "Temporary").unwrap();
        library.rename_crate(b, "Alpha").unwrap();
        library.rename_crate(a, "Beta").unwrap();
        let delta = library.changes();
        assert_eq!(delta.crates.as_ref().unwrap().entries.len(), 2);
        assert!(delta.memberships.is_empty());
        store.connection.execute_batch("CREATE TRIGGER no_membership_delete BEFORE DELETE ON crate_tracks BEGIN SELECT RAISE(ABORT,'unexpected membership deletion'); END; CREATE TRIGGER fail_rename BEFORE UPDATE ON crates WHEN NEW.name='Beta' AND OLD.name='Alpha' BEGIN SELECT RAISE(ABORT,'rename failure'); END;").unwrap();
        assert!(store
            .save_delta(&delta)
            .unwrap_err()
            .contains("rename failure"));
        let before = inspect(&store.connection).unwrap().unwrap();
        assert_eq!(before.crates.entries[0].name, "Alpha");
        assert_eq!(before.crates.entries[1].name, "Beta");
        assert_eq!(before.crates.entries[0].tracks.len(), 1000);
        store
            .connection
            .execute_batch("DROP TRIGGER fail_rename")
            .unwrap();
        let clocks = expected_clock_writes(&store, &delta);
        let changes = store.connection.total_changes();
        store.save_delta(&delta).unwrap();
        assert!(store.connection.total_changes() - changes <= 5 + clocks);
        store
            .connection
            .execute_batch("DROP TRIGGER no_membership_delete")
            .unwrap();
        drop(store);
        let (_, restored, _) = Store::open(db).unwrap();
        assert_eq!(restored.crates().entries[0].name, "Beta");
        assert_eq!(restored.crates().entries[1].name, "Alpha");
        assert_eq!(restored.crates().entries[0].tracks.len(), 1000);
        assert_eq!(restored.crates().entries[1].tracks.len(), 500);
    }

    #[test]
    fn crate_structure_create_then_delete_before_save_keeps_high_water() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let (mut store, mut library, _) = Store::open(db.clone()).unwrap();
        let id = library.create_crate("Transient").unwrap();
        library.delete_crate(id).unwrap();
        let delta = library.changes();
        assert_eq!(
            delta.crates.as_ref().unwrap().entries,
            vec![(id, None, None, None)]
        );
        store.save_delta(&delta).unwrap();
        library.acknowledge(delta.revision);
        assert!(!library.has_changes());
        drop(store);
        let (_, mut restored, _) = Store::open(db).unwrap();
        assert!(restored.crates().entries.is_empty());
        assert_eq!(restored.create_crate("Next").unwrap(), id + 1);
    }

    #[test]
    fn smart_crate_query_survives_storage_restart_and_updates() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let (mut store, mut library, _) = Store::open(db.clone()).unwrap();
        let id = library
            .create_smart_crate("Night sets", "  NIGHT ")
            .unwrap();
        let delta = library.changes();
        store.save_delta(&delta).unwrap();
        library.acknowledge(delta.revision);
        assert!(!library.has_changes());
        drop(store);

        let (mut store, mut restored, _) = Store::open(db.clone()).unwrap();
        assert_eq!(
            restored.crates().entries[0].smart_query.as_deref(),
            Some("night")
        );
        restored
            .edit_crate(id, "Live sets", Some("live music"))
            .unwrap();
        let delta = restored.changes();
        store.save_delta(&delta).unwrap();
        drop(store);

        let (_, restored, _) = Store::open(db).unwrap();
        assert_eq!(restored.crates().entries[0].name, "Live sets");
        assert_eq!(
            restored.crates().entries[0].smart_query.as_deref(),
            Some("live music")
        );
    }

    #[test]
    fn crate_structure_inflight_create_delete_and_high_water_survive_restart() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let (mut store, mut library, _) = Store::open(db.clone()).unwrap();
        let path = dir.path().join("new.wav");
        library.insert([path.clone()]);
        let a = library.create_crate("First").unwrap();
        library
            .add_paths_to_crate(a, std::slice::from_ref(&path))
            .unwrap();
        let inflight = library.changes();
        library.delete_crate(a).unwrap();
        let b = library.create_crate("Second").unwrap();
        library.add_paths_to_crate(b, &[path]).unwrap();
        store.save_delta(&inflight).unwrap();
        library.acknowledge(inflight.revision);
        let latest = library.changes();
        assert_eq!(
            latest.crates.as_ref().unwrap().entries,
            vec![
                (a, None, None, None),
                (b, Some("Second".into()), None, None)
            ]
        );
        assert_eq!(latest.memberships, vec![(b, 1, true)]);
        store.save_delta(&latest).unwrap();
        library.acknowledge(latest.revision);
        assert!(!library.has_changes());
        drop(store);
        let (_, mut restored, _) = Store::open(db).unwrap();
        assert_eq!(restored.crates().entries.len(), 1);
        assert_eq!(restored.crates().entries[0].tracks, HashSet::from([1]));
        assert_eq!(restored.create_crate("Next").unwrap(), b + 1);
    }

    #[test]
    fn nested_crates_persist_and_deleted_parents_promote_children() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let (mut store, mut library, _) = Store::open(db.clone()).unwrap();
        let parent = library.create_crate("Parent").unwrap();
        let child = library.create_crate_under(Some(parent), "Child").unwrap();
        let nested = library.create_crate_under(Some(child), "Nested").unwrap();
        let delta = library.changes();
        store.save_delta(&delta).unwrap();
        library.acknowledge(delta.revision);
        drop(store);

        let (mut store, mut library, _) = Store::open(db.clone()).unwrap();
        assert_eq!(
            library
                .crates()
                .entries
                .iter()
                .find(|entry| entry.id == child)
                .unwrap()
                .parent_id,
            Some(parent)
        );
        assert_eq!(
            library
                .crates()
                .entries
                .iter()
                .find(|entry| entry.id == nested)
                .unwrap()
                .parent_id,
            Some(child)
        );
        library.delete_crate(child).unwrap();
        let delta = library.changes();
        store.save_delta(&delta).unwrap();
        drop(store);

        let (_, restored, _) = Store::open(db).unwrap();
        let nested = restored
            .crates()
            .entries
            .iter()
            .find(|entry| entry.id == nested)
            .unwrap();
        assert_eq!(nested.parent_id, Some(parent));
    }

    #[test]
    fn schema_eight_upgrade_preserves_flat_crates() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let (mut store, mut library, _) = Store::open(db.clone()).unwrap();
        let root = library.create_crate("Existing crate").unwrap();
        let delta = library.changes();
        store.save_delta(&delta).unwrap();
        drop(store);

        let connection = connect(&db, false).unwrap();
        connection
            .execute_batch("ALTER TABLE crates DROP COLUMN parent_id; PRAGMA user_version=8;")
            .unwrap();
        drop(connection);

        let (store, library, _) = Store::open(db).unwrap();
        assert_eq!(
            store
                .connection
                .pragma_query_value(None, "user_version", |row| row.get::<_, i32>(0))
                .unwrap(),
            SCHEMA_VERSION
        );
        assert_eq!(library.crates().entries[0].id, root);
        assert_eq!(library.crates().entries[0].name, "Existing crate");
        assert_eq!(library.crates().entries[0].parent_id, None);
    }

    #[test]
    fn crate_delta_can_delete_nested_rows_and_reuse_their_names_atomically() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let (mut store, mut library, _) = Store::open(db.clone()).unwrap();
        let parent = library.create_crate("Reusable parent").unwrap();
        let child = library
            .create_crate_under(Some(parent), "Reusable child")
            .unwrap();
        let delta = library.changes();
        store.save_delta(&delta).unwrap();
        library.acknowledge(delta.revision);

        library.delete_crate(parent).unwrap();
        library.delete_crate(child).unwrap();
        let replacement = library.create_crate("Reusable parent").unwrap();
        let replacement_child = library.create_crate("Reusable child").unwrap();
        let delta = library.changes();
        store.save_delta(&delta).unwrap();
        drop(store);

        let (_, restored, _) = Store::open(db).unwrap();
        assert_eq!(restored.crates().entries.len(), 2);
        assert!(restored
            .crates()
            .entries
            .iter()
            .any(|entry| entry.id == replacement && entry.parent_id.is_none()));
        assert!(restored
            .crates()
            .entries
            .iter()
            .any(|entry| entry.id == replacement_child && entry.parent_id.is_none()));
    }

    #[test]
    fn membership_inflight_and_mixed_snapshot_saves_preserve_latest_revision() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let (mut store, mut library, _) = Store::open(db.clone()).unwrap();
        let paths = [dir.path().join("a.wav"), dir.path().join("b.wav")];
        library.insert(paths.clone());
        let id = library.create_crate("Set").unwrap();
        library.add_paths_to_crate(id, &paths[..1]).unwrap();
        let mixed = library.changes();
        assert!(mixed.crates.is_some());
        assert_eq!(mixed.memberships, vec![(id, 1, true)]);
        store.save_delta(&mixed).unwrap();
        library.acknowledge(mixed.revision);
        library.select_crate(id).unwrap();
        library.select(1);
        library.remove_selected_from_crate().unwrap();
        let inflight = library.changes();
        library.add_paths_to_crate(id, &paths[..1]).unwrap();
        library.add_paths_to_crate(id, &paths[1..]).unwrap();
        store.save_delta(&inflight).unwrap();
        library.acknowledge(inflight.revision);
        let latest = library.changes();
        assert_eq!(latest.memberships, vec![(id, 1, true), (id, 2, true)]);
        store.save_delta(&latest).unwrap();
        library.acknowledge(latest.revision);
        assert!(!library.has_changes());
        drop(store);
        let (_, restored, _) = Store::open(db).unwrap();
        assert_eq!(restored.crates().entries[0].tracks, HashSet::from([1, 2]));
    }

    #[test]
    fn membership_and_track_changes_commit_together_and_reject_bad_identity() {
        let dir = tempfile::tempdir().unwrap();
        let (mut store, mut library, _) = Store::open(dir.path().join("library.sqlite3")).unwrap();
        let crate_id = library.create_crate("Set").unwrap();
        let delta = library.changes();
        store.save_delta(&delta).unwrap();
        library.acknowledge(delta.revision);
        let path = dir.path().join("new.wav");
        library.insert([path.clone()]);
        assert_eq!(library.add_paths_to_crate(crate_id, &[path]).unwrap(), 1);
        let delta = library.changes();
        assert!(delta.crates.is_none());
        assert_eq!(delta.tracks.len(), 1);
        assert_eq!(delta.memberships, vec![(crate_id, 1, true)]);
        store.save_delta(&delta).unwrap();
        let restored = inspect(&store.connection).unwrap().unwrap();
        assert_eq!(restored.crates.entries[0].tracks, HashSet::from([1]));
        for (id, track, present) in [(crate_id, 999, true), (999, 1, false), (0, 1, true)] {
            let bad = library::CatalogDelta {
                edit_times: Vec::new(),
                cloud_edit: None,
                gigs: Default::default(),
                prep_queue: None,
                revision: 0,
                tracks: Vec::new(),
                crates: None,
                memberships: vec![(id, track, present)],
                history: Vec::new(),
            };
            assert!(store.save_delta(&bad).is_err());
            let restored = inspect(&store.connection).unwrap().unwrap();
            assert_eq!(restored.crates.entries[0].tracks, HashSet::from([1]));
        }
    }

    #[test]
    fn crate_snapshot_failure_rolls_back_names_memberships_and_sequence() {
        let dir = tempfile::tempdir().unwrap();
        let (mut store, _, _) = Store::open(dir.path().join("library.sqlite3")).unwrap();
        let mut data = catalog(dir.path().join("one.wav"), 1);
        data.tracks.push(SavedTrack {
            hot_cues: Default::default(),
            saved_loops: Default::default(),
            id: 2,
            path: dir.path().join("two.wav"),
            metadata: Default::default(),
            grid: None,
        });
        let id = data.crates.create("Original").unwrap();
        data.crates.add(id, 1).unwrap();
        store.save(&data).unwrap();
        store.connection.execute_batch("CREATE TRIGGER fail_member BEFORE INSERT ON crate_tracks WHEN NEW.track_id=2 BEGIN SELECT RAISE(ABORT,'membership failure'); END;").unwrap();
        data.crates.rename(id, "Changed").unwrap();
        data.crates.remove(id, 1).unwrap();
        data.crates.add(id, 2).unwrap();
        data.crates.create("New").unwrap();
        assert!(store
            .save(&data)
            .err()
            .unwrap()
            .contains("membership failure"));
        let old = inspect(&store.connection).unwrap().unwrap();
        assert_eq!(old.crates.last_id, id);
        assert_eq!(old.crates.entries[0].name, "Original");
        assert_eq!(old.crates.entries[0].tracks, HashSet::from([1]));
        store
            .connection
            .execute_batch("DROP TRIGGER fail_member")
            .unwrap();
        store.save(&data).unwrap();
        assert_eq!(
            inspect(&store.connection).unwrap().unwrap().crates.entries[0].tracks,
            HashSet::from([2])
        );
    }
    #[test]
    fn cached_unrecognized_nonempty_source_is_not_retried_after_migration() {
        let file = crate::test_support::TempFile::new("mp3", &[0; 512]);
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let (mut store, _, _) = Store::open(db.clone()).unwrap();
        let mut data = catalog(file.path().to_path_buf(), 27);
        data.tracks[0].metadata.scanned = true;
        data.tracks[0].metadata.error =
            Some("unsupported feature: core (probe): no suitable format reader found".into());
        store.save(&data).unwrap();
        drop(store);
        let (store, library, _) = Store::open(db.clone()).unwrap();
        let cached = library.catalog().tracks[0].metadata.clone();
        assert!(cached
            .error
            .as_deref()
            .unwrap()
            .contains("Audio format not recognized or damaged"));
        assert!(!cached.needs_refresh(file.path()));
        store.connection.execute_batch("CREATE TRIGGER reject_rescan BEFORE INSERT ON track_metadata BEGIN SELECT RAISE(ABORT,'unexpected backfill'); END;").unwrap();
        drop(store);
        let (_, library, _) = Store::open(db).unwrap();
        assert_eq!(library.catalog().tracks[0].metadata, cached);
    }
    #[test]
    fn cached_empty_source_failure_is_replaced_and_persisted() {
        let file = crate::test_support::TempFile::new("wav", b"");
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let (mut store, _, _) = Store::open(db.clone()).unwrap();
        let mut data = catalog(file.path().to_path_buf(), 27);
        data.tracks[0].metadata.scanned = true;
        data.tracks[0].metadata.error =
            Some("unsupported feature: core (probe): no suitable format reader found".into());
        store.save(&data).unwrap();
        drop(store);
        let (store, library, _) = Store::open(db.clone()).unwrap();
        let cached = library.catalog().tracks[0].metadata.clone();
        assert!(cached
            .error
            .as_deref()
            .unwrap()
            .contains("Audio file is empty (0 bytes)"));
        assert!(!cached.needs_refresh(file.path()));
        assert_eq!(
            inspect(&store.connection).unwrap().unwrap().tracks[0].metadata,
            cached
        );
        drop(store);
        let (_, library, _) = Store::open(db).unwrap();
        assert_eq!(library.catalog().tracks[0].metadata, cached);
    }
    #[test]
    fn cached_id3_failure_is_retried_and_recovery_warning_persists() {
        let tagged = crate::test_support::tagged_mp3("bad", "artist", "album");
        let mut bytes = std::fs::read(tagged.path()).unwrap();
        bytes[20] = 255;
        let file = crate::test_support::TempFile::new("mp3", &bytes);
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let (mut store, _, _) = Store::open(db.clone()).unwrap();
        let mut data = catalog(file.path().to_path_buf(), 27);
        data.tracks[0].metadata.scanned = true;
        data.tracks[0].metadata.error =
            Some("malformed stream: id3v2: invalid text encoding".into());
        store.save(&data).unwrap();
        drop(store);
        let (store, library, _) = Store::open(db.clone()).unwrap();
        let cached = library.catalog().tracks[0].metadata.clone();
        assert!(cached
            .error
            .as_deref()
            .unwrap()
            .starts_with(crate::media_input::TAG_WARNING));
        assert!(cached.duration_ms.is_some());
        assert!(!cached.needs_refresh(file.path()));
        assert_eq!(
            inspect(&store.connection).unwrap().unwrap().tracks[0].metadata,
            cached
        );
        drop(store);
        drop(file);
        let (_, library, _) = Store::open(db).unwrap();
        assert_eq!(library.catalog().tracks[0].metadata, cached);
    }
    #[test]
    fn unavailable_cached_id3_failure_does_not_trigger_backfill_write() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let (mut store, _, _) = Store::open(db.clone()).unwrap();
        let mut data = catalog(dir.path().join("missing.mp3"), 27);
        data.tracks[0].metadata.scanned = true;
        data.tracks[0].metadata.error =
            Some("malformed stream: id3v2: invalid text encoding".into());
        store.save(&data).unwrap();
        store.connection.execute_batch("CREATE TRIGGER forbid_backfill BEFORE INSERT ON track_metadata BEGIN SELECT RAISE(ABORT,'unexpected write'); END;").unwrap();
        drop(store);
        let (store, library, _) = Store::open(db).unwrap();
        assert!(store.backfill_error.is_none());
        assert_eq!(
            library.catalog().tracks[0].metadata,
            data.tracks[0].metadata
        );
        assert!(!library.has_changes());
    }
    #[test]
    fn schema_two_upgrade_and_failed_upgrade_preserve_cached_metadata() {
        for fail in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let db = dir.path().join("library.sqlite3");
            let (mut store, _, _) = Store::open(db.clone()).unwrap();
            let mut data = catalog(dir.path().join("missing.wav"), 27);
            data.tracks[0].metadata.title = "Cached title".into();
            data.tracks[0].metadata.scanned = true;
            store.save(&data).unwrap();
            drop(store);
            let connection = connect(&db, false).unwrap();
            connection.execute_batch("DROP TABLE track_saved_loops; DROP TABLE track_hot_cues; DROP TABLE track_grids; DROP TABLE crate_tracks; DROP TABLE crates; DELETE FROM library_meta WHERE key='last_crate_id'; PRAGMA user_version=2;").unwrap();
            if fail {
                connection
                    .execute_batch(
                        "CREATE TABLE crates(preserve INTEGER); INSERT INTO crates VALUES(99);",
                    )
                    .unwrap();
            }
            drop(connection);
            if fail {
                assert!(Store::open(db.clone()).is_err());
                let connection = connect(&db, false).unwrap();
                assert_eq!(
                    connection
                        .pragma_query_value(None, "user_version", |r| r.get::<_, i32>(0))
                        .unwrap(),
                    2
                );
                assert_eq!(
                    connection
                        .query_row("SELECT title FROM track_metadata", [], |r| r
                            .get::<_, String>(0))
                        .unwrap(),
                    "Cached title"
                );
                assert_eq!(
                    connection
                        .query_row("SELECT preserve FROM crates", [], |r| r.get::<_, i32>(0))
                        .unwrap(),
                    99
                );
            } else {
                let (store, library, _) = Store::open(db).unwrap();
                assert_eq!(library.visible()[0].id, 27);
                assert_eq!(library.visible()[0].metadata.title, "Cached title");
                assert!(library.crates().entries.is_empty());
                assert_eq!(
                    store
                        .connection
                        .pragma_query_value(None, "user_version", |r| r.get::<_, i32>(0))
                        .unwrap(),
                    SCHEMA_VERSION
                );
            }
        }
    }
    #[test]
    fn schema_six_grids_upgrade_to_four_beats_and_save_new_meter() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let (mut store, _, _) = Store::open(db.clone()).unwrap();
        let mut data = catalog(dir.path().join("missing.wav"), 27);
        data.tracks[0].grid = Some(crate::beatgrid::BeatGrid::new(120.0, Duration::ZERO).unwrap());
        store.save(&data).unwrap();
        store
            .connection
            .execute_batch(
                "ALTER TABLE track_grids DROP COLUMN meter_changes; ALTER TABLE track_grids DROP COLUMN beats_per_bar; PRAGMA user_version=6;",
            )
            .unwrap();
        drop(store);
        let (mut store, library, _) = Store::open(db.clone()).unwrap();
        let mut data = library.catalog();
        assert_eq!(data.tracks[0].grid.unwrap().beats_per_bar(), 4);
        data.tracks[0].grid = Some(
            data.tracks[0]
                .grid
                .unwrap()
                .with_time_signature(7, 4)
                .unwrap(),
        );
        store.save(&data).unwrap();
        drop(store);
        let (_, restored, _) = Store::open(db).unwrap();
        assert_eq!(
            restored.catalog().tracks[0].grid.unwrap().beats_per_bar(),
            7
        );
    }

    #[test]
    fn fractional_grid_and_nanosecond_anchor_survive_restart_and_explicit_clear() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let (mut store, _, _) = Store::open(db.clone()).unwrap();
        let mut data = catalog(dir.path().join("missing.wav"), 27);
        let grid = crate::beatgrid::BeatGrid::new(128.5, Duration::new(1, 123456789))
            .unwrap()
            .with_time_signature(3, 4)
            .unwrap()
            .with_time_signature_change(2, 5, 4)
            .unwrap()
            .with_time_signature_change(9, 7, 4)
            .unwrap();
        data.tracks[0].grid = Some(grid);
        let id = data.crates.create("Set").unwrap();
        data.crates.add(id, 27).unwrap();
        store.save(&data).unwrap();
        drop(store);
        let (mut store, library, _) = Store::open(db.clone()).unwrap();
        let mut data = library.catalog();
        assert_eq!(data.tracks[0].grid, Some(grid));
        assert_eq!(data.crates.entries[0].tracks, HashSet::from([27]));
        let json = serde_json::to_string(&data).unwrap();
        assert!(!json.contains("grid"));
        data.tracks[0].grid = None;
        store.save(&data).unwrap();
        drop(store);
        let (_, library, _) = Store::open(db).unwrap();
        assert!(library.catalog().tracks[0].grid.is_none());
    }
    #[test]
    fn failed_grid_save_rolls_back_grid_metadata_and_crates_together() {
        let dir = tempfile::tempdir().unwrap();
        let (mut store, _, _) = Store::open(dir.path().join("library.sqlite3")).unwrap();
        let mut data = catalog(dir.path().join("missing.wav"), 1);
        let old = crate::beatgrid::BeatGrid::new(120., Duration::ZERO).unwrap();
        data.tracks[0].grid = Some(old);
        let id = data.crates.create("Original").unwrap();
        data.crates.add(id, 1).unwrap();
        store.save(&data).unwrap();
        store.connection.execute_batch("CREATE TRIGGER fail_grid BEFORE INSERT ON track_grids BEGIN SELECT RAISE(ABORT,'grid write failure'); END;").unwrap();
        data.tracks[0].grid =
            Some(crate::beatgrid::BeatGrid::new(130., Duration::from_secs(1)).unwrap());
        data.tracks[0].metadata.title = "New title".into();
        data.crates.rename(id, "Changed").unwrap();
        assert!(store
            .save(&data)
            .err()
            .unwrap()
            .contains("grid write failure"));
        let restored = inspect(&store.connection).unwrap().unwrap();
        assert_eq!(restored.tracks[0].grid, Some(old));
        assert_eq!(restored.tracks[0].metadata.title, "");
        assert_eq!(restored.crates.entries[0].name, "Original");
        store
            .connection
            .execute_batch("DROP TRIGGER fail_grid")
            .unwrap();
        store.save(&data).unwrap();
        assert_eq!(
            inspect(&store.connection).unwrap().unwrap().tracks[0].grid,
            data.tracks[0].grid
        );
    }
    #[test]
    fn schema_three_grid_upgrade_or_failure_preserves_metadata_and_memberships() {
        for fail in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let db = dir.path().join("library.sqlite3");
            let (mut store, _, _) = Store::open(db.clone()).unwrap();
            let mut data = catalog(dir.path().join("missing.wav"), 9);
            data.tracks[0].metadata.title = "Keep".into();
            data.tracks[0].metadata.scanned = true;
            let id = data.crates.create("Keep crate").unwrap();
            data.crates.add(id, 9).unwrap();
            store.save(&data).unwrap();
            drop(store);
            let connection = connect(&db, false).unwrap();
            connection
                .execute_batch(
                    "DROP TABLE track_saved_loops; DROP TABLE track_hot_cues; DROP TABLE track_grids; PRAGMA user_version=3;",
                )
                .unwrap();
            if fail {
                connection.execute_batch("CREATE TABLE track_grids(preserve INTEGER); INSERT INTO track_grids VALUES(99);").unwrap();
            }
            drop(connection);
            if fail {
                assert!(Store::open(db.clone()).is_err());
                let connection = connect(&db, false).unwrap();
                assert_eq!(
                    connection
                        .pragma_query_value(None, "user_version", |r| r.get::<_, i32>(0))
                        .unwrap(),
                    3
                );
                assert_eq!(
                    connection
                        .query_row("SELECT preserve FROM track_grids", [], |r| r
                            .get::<_, i32>(0))
                        .unwrap(),
                    99
                );
                assert_eq!(
                    connection
                        .query_row("SELECT name FROM crates", [], |r| r.get::<_, String>(0))
                        .unwrap(),
                    "Keep crate"
                );
            } else {
                let (store, library, _) = Store::open(db).unwrap();
                assert_eq!(library.visible()[0].metadata.title, "Keep");
                assert_eq!(library.crates().entries[0].tracks, HashSet::from([9]));
                assert!(library.visible()[0].grid.is_none());
                assert_eq!(
                    store
                        .connection
                        .pragma_query_value(None, "user_version", |r| r.get::<_, i32>(0))
                        .unwrap(),
                    SCHEMA_VERSION
                );
            }
        }
    }
    #[test]
    fn hot_cues_restart_sparse_slots_clear_and_atomic_retry() {
        use crate::hot_cues::HotCue;
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let (mut store, _, _) = Store::open(db.clone()).unwrap();
        let mut data = catalog(dir.path().join("missing.wav"), 27);
        let cue = HotCue::new(Duration::new(2, 123456789), "入り口 🎵".into(), 0x12abef).unwrap();
        data.tracks[0].hot_cues.set(0, Some(cue.clone())).unwrap();
        data.tracks[0].hot_cues.set(7, Some(cue.clone())).unwrap();
        let grid = crate::beatgrid::BeatGrid::new(128.5, Duration::from_millis(12)).unwrap();
        data.tracks[0].grid = Some(grid);
        let id = data.crates.create("Keep").unwrap();
        data.crates.add(id, 27).unwrap();
        store.save(&data).unwrap();
        drop(store);
        let (mut store, library, _) = Store::open(db.clone()).unwrap();
        let mut data = library.catalog();
        assert_eq!(data.tracks[0].id, 27);
        assert_eq!(data.tracks[0].hot_cues.slots()[0], Some(cue.clone()));
        assert_eq!(data.tracks[0].hot_cues.slots()[7], Some(cue.clone()));
        assert!(data.tracks[0].hot_cues.slots()[1..7]
            .iter()
            .all(Option::is_none));
        assert!(!serde_json::to_string(&data).unwrap().contains("hot_cues"));
        store.connection.execute_batch("CREATE TRIGGER fail_cue BEFORE INSERT ON track_hot_cues BEGIN SELECT RAISE(ABORT,'cue write failure'); END;").unwrap();
        data.tracks[0].hot_cues.set(0, None).unwrap();
        data.tracks[0].metadata.title = "Changed".into();
        data.tracks[0].grid = None;
        data.crates.rename(id, "Changed").unwrap();
        assert!(store.save(&data).unwrap_err().contains("cue write failure"));
        let saved = inspect(&store.connection).unwrap().unwrap();
        assert_eq!(saved.tracks[0].hot_cues.slots()[0], Some(cue.clone()));
        assert_eq!(saved.tracks[0].metadata.title, "");
        assert_eq!(saved.tracks[0].grid, Some(grid));
        assert_eq!(saved.crates.entries[0].name, "Keep");
        store
            .connection
            .execute_batch("DROP TRIGGER fail_cue")
            .unwrap();
        store.save(&data).unwrap();
        drop(store);
        let (mut store, library, _) = Store::open(db).unwrap();
        let mut data = library.catalog();
        assert!(data.tracks[0].hot_cues.slots()[0].is_none());
        assert_eq!(data.tracks[0].hot_cues.slots()[7], Some(cue));
        assert_eq!(data.tracks[0].metadata.title, "Changed");
        assert!(data.tracks[0].grid.is_none());
        assert_eq!(data.crates.entries[0].name, "Changed");
        data.tracks.clear();
        data.crates.entries[0].tracks.clear();
        store.save(&data).unwrap();
        assert_eq!(
            store
                .connection
                .query_row("SELECT count(*) FROM track_hot_cues", [], |r| r
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }
    #[test]
    fn schema_four_upgrade_and_failure_preserve_grid_metadata_and_crates() {
        for fail in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let db = dir.path().join("library.sqlite3");
            let (mut store, _, _) = Store::open(db.clone()).unwrap();
            let mut data = catalog(dir.path().join("missing.wav"), 9);
            data.tracks[0].metadata.title = "Keep".into();
            data.tracks[0].metadata.scanned = true;
            let grid = crate::beatgrid::BeatGrid::new(123.45, Duration::from_nanos(123)).unwrap();
            data.tracks[0].grid = Some(grid);
            let id = data.crates.create("Keep crate").unwrap();
            data.crates.add(id, 9).unwrap();
            store.save(&data).unwrap();
            drop(store);
            let connection = connect(&db, false).unwrap();
            connection
                .execute_batch("ALTER TABLE track_grids DROP COLUMN meter_changes; ALTER TABLE track_grids DROP COLUMN beats_per_bar; DROP TABLE track_saved_loops; DROP TABLE track_hot_cues; PRAGMA user_version=4;")
                .unwrap();
            if fail {
                connection.execute_batch("CREATE TABLE track_hot_cues(preserve INTEGER); INSERT INTO track_hot_cues VALUES(99);").unwrap();
            }
            drop(connection);
            if fail {
                assert!(Store::open(db.clone()).is_err());
                let connection = connect(&db, false).unwrap();
                assert_eq!(
                    connection
                        .pragma_query_value(None, "user_version", |r| r.get::<_, i32>(0))
                        .unwrap(),
                    4
                );
                assert_eq!(
                    connection
                        .query_row("SELECT preserve FROM track_hot_cues", [], |r| r
                            .get::<_, i32>(0))
                        .unwrap(),
                    99
                );
                let saved = inspect(&connection).unwrap().unwrap();
                assert_eq!(saved.tracks[0].grid, Some(grid));
                assert_eq!(saved.tracks[0].metadata.title, "Keep");
                assert_eq!(saved.crates.entries[0].tracks, HashSet::from([9]));
            } else {
                let (store, library, _) = Store::open(db).unwrap();
                assert_eq!(
                    store
                        .connection
                        .pragma_query_value(None, "user_version", |r| r.get::<_, i32>(0))
                        .unwrap(),
                    SCHEMA_VERSION
                );
                let saved = library.catalog();
                assert_eq!(saved.tracks[0].grid, Some(grid));
                assert_eq!(saved.tracks[0].metadata.title, "Keep");
                assert_eq!(saved.crates.entries[0].tracks, HashSet::from([9]));
                assert!(saved.tracks[0].hot_cues.slots().iter().all(Option::is_none));
            }
        }
    }
    #[test]
    fn inspect_rejects_orphaned_and_invalid_cue_rows() {
        for values in [
            "99,0,0,'',0",
            "1,8,0,'',0",
            "1,0,-1,'',0",
            "1,0,0,'bad'||char(10),0",
            "1,0,0,'',16777216",
        ] {
            let dir = tempfile::tempdir().unwrap();
            let (mut store, _, _) = Store::open(dir.path().join("library.sqlite3")).unwrap();
            store
                .save(&catalog(dir.path().join("missing.wav"), 1))
                .unwrap();
            // A malformed table can evade SQL constraints; read validation must still reject it.
            store.connection.execute_batch("DROP TABLE track_hot_cues; CREATE TABLE track_hot_cues(track_id INTEGER,slot INTEGER,position_ns INTEGER,name TEXT,rgb INTEGER) STRICT;").unwrap();
            store
                .connection
                .execute_batch(&format!("INSERT INTO track_hot_cues VALUES({values})"))
                .unwrap();
            assert!(matches!(
                inspect(&store.connection),
                Err(InspectError::Damaged(_))
            ));
        }
    }
    #[test]
    fn saved_loop_restart_clear_and_failed_save_roll_back_all_track_data() {
        use crate::saved_loops::SavedLoop;
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let (mut store, _, _) = Store::open(db.clone()).unwrap();
        let mut data = catalog(dir.path().join("missing.wav"), 27);
        let value = SavedLoop::new(
            Duration::new(1, 123456789),
            Duration::new(4, 987654321),
            "繰り返し 🎵".into(),
        )
        .unwrap();
        data.tracks[0]
            .saved_loops
            .set(0, Some(value.clone()))
            .unwrap();
        data.tracks[0]
            .saved_loops
            .set(7, Some(value.clone()))
            .unwrap();
        let cue =
            crate::hot_cues::HotCue::new(Duration::ZERO, "Keep cue".into(), 0x123456).unwrap();
        data.tracks[0].hot_cues.set(1, Some(cue.clone())).unwrap();
        let grid = crate::beatgrid::BeatGrid::new(123.45, Duration::from_nanos(123)).unwrap();
        data.tracks[0].grid = Some(grid);
        let id = data.crates.create("Keep crate").unwrap();
        data.crates.add(id, 27).unwrap();
        store.save(&data).unwrap();
        drop(store);
        let (mut store, library, _) = Store::open(db.clone()).unwrap();
        let mut data = library.catalog();
        assert_eq!(data.tracks[0].id, 27);
        assert_eq!(data.tracks[0].saved_loops.slots()[0], Some(value.clone()));
        assert_eq!(data.tracks[0].saved_loops.slots()[7], Some(value.clone()));
        assert!(data.tracks[0].saved_loops.slots()[1..7]
            .iter()
            .all(Option::is_none));
        assert!(!serde_json::to_string(&data)
            .unwrap()
            .contains("saved_loops"));
        store.connection.execute_batch("CREATE TRIGGER fail_loop BEFORE INSERT ON track_saved_loops BEGIN SELECT RAISE(ABORT,'loop write failure'); END;").unwrap();
        data.tracks[0].saved_loops.set(0, None).unwrap();
        data.tracks[0].metadata.title = "Changed".into();
        data.tracks[0].grid = None;
        data.tracks[0].hot_cues.set(1, None).unwrap();
        data.crates.rename(id, "Changed").unwrap();
        assert!(store
            .save(&data)
            .unwrap_err()
            .contains("loop write failure"));
        let saved = inspect(&store.connection).unwrap().unwrap();
        assert_eq!(saved.tracks[0].saved_loops.slots()[0], Some(value.clone()));
        assert_eq!(saved.tracks[0].metadata.title, "");
        assert_eq!(saved.tracks[0].grid, Some(grid));
        assert_eq!(saved.tracks[0].hot_cues.slots()[1], Some(cue));
        assert_eq!(saved.crates.entries[0].name, "Keep crate");
        store
            .connection
            .execute_batch("DROP TRIGGER fail_loop")
            .unwrap();
        store.save(&data).unwrap();
        drop(store);
        let (mut store, library, _) = Store::open(db).unwrap();
        let mut data = library.catalog();
        assert!(data.tracks[0].saved_loops.slots()[0].is_none());
        assert_eq!(data.tracks[0].saved_loops.slots()[7], Some(value));
        assert_eq!(data.tracks[0].metadata.title, "Changed");
        assert!(data.tracks[0].grid.is_none());
        assert!(data.tracks[0].hot_cues.slots()[1].is_none());
        assert_eq!(data.crates.entries[0].name, "Changed");
        data.tracks.clear();
        data.crates.entries[0].tracks.clear();
        store.save(&data).unwrap();
        assert_eq!(
            store
                .connection
                .query_row("SELECT count(*) FROM track_saved_loops", [], |r| r
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }
    #[test]
    fn schema_five_saved_loop_upgrade_and_failure_preserve_cues_grid_and_crates() {
        for fail in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let db = dir.path().join("library.sqlite3");
            let (mut store, _, _) = Store::open(db.clone()).unwrap();
            let mut data = catalog(dir.path().join("missing.wav"), 9);
            data.tracks[0].metadata.title = "Keep".into();
            data.tracks[0].metadata.scanned = true;
            let cue = crate::hot_cues::HotCue::new(
                Duration::from_nanos(123),
                "Keep cue".into(),
                0x123456,
            )
            .unwrap();
            data.tracks[0].hot_cues.set(7, Some(cue.clone())).unwrap();
            let grid = crate::beatgrid::BeatGrid::new(123.45, Duration::from_nanos(123)).unwrap();
            data.tracks[0].grid = Some(grid);
            let id = data.crates.create("Keep crate").unwrap();
            data.crates.add(id, 9).unwrap();
            store.save(&data).unwrap();
            drop(store);
            let connection = connect(&db, false).unwrap();
            connection
                .execute_batch("ALTER TABLE track_grids DROP COLUMN meter_changes; ALTER TABLE track_grids DROP COLUMN beats_per_bar; DROP TABLE track_saved_loops; PRAGMA user_version=5;")
                .unwrap();
            if fail {
                connection.execute_batch("CREATE TABLE track_saved_loops(preserve INTEGER); INSERT INTO track_saved_loops VALUES(99);").unwrap();
            }
            drop(connection);
            let saved = if fail {
                assert!(Store::open(db.clone()).is_err());
                let connection = connect(&db, false).unwrap();
                assert_eq!(
                    connection
                        .pragma_query_value(None, "user_version", |r| r.get::<_, i32>(0))
                        .unwrap(),
                    5
                );
                assert_eq!(
                    connection
                        .query_row("SELECT preserve FROM track_saved_loops", [], |r| r
                            .get::<_, i32>(0))
                        .unwrap(),
                    99
                );
                inspect(&connection).unwrap().unwrap()
            } else {
                let (store, library, _) = Store::open(db).unwrap();
                assert_eq!(
                    store
                        .connection
                        .pragma_query_value(None, "user_version", |r| r.get::<_, i32>(0))
                        .unwrap(),
                    SCHEMA_VERSION
                );
                library.catalog()
            };
            assert_eq!(saved.tracks[0].id, 9);
            assert_eq!(saved.tracks[0].metadata.title, "Keep");
            assert_eq!(saved.tracks[0].grid, Some(grid));
            assert_eq!(saved.tracks[0].hot_cues.slots()[7], Some(cue));
            assert_eq!(saved.crates.entries[0].tracks, HashSet::from([9]));
            assert!(saved.tracks[0]
                .saved_loops
                .slots()
                .iter()
                .all(Option::is_none));
        }
    }
    #[test]
    fn invalid_orphaned_and_duplicate_saved_loop_rows_are_rejected() {
        for values in [
            "(99,0,0,1,'')",
            "(1,8,0,1,'')",
            "(1,-1,0,1,'')",
            "(1,0,-1,1,'')",
            "(1,0,1,1,'')",
            "(1,0,2,1,'')",
            "(1,0,0,604800000000001,'')",
            "(1,0,0,1,'bad'||char(10))",
            "(1,0,0,1,''),(1,0,0,2,'duplicate')",
        ] {
            let dir = tempfile::tempdir().unwrap();
            let (mut store, _, _) = Store::open(dir.path().join("library.sqlite3")).unwrap();
            store
                .save(&catalog(dir.path().join("missing.wav"), 1))
                .unwrap();
            store.connection.execute_batch("DROP TABLE track_saved_loops; CREATE TABLE track_saved_loops(track_id INTEGER,slot INTEGER,start_ns INTEGER,end_ns INTEGER,name TEXT) STRICT;").unwrap();
            store
                .connection
                .execute_batch(&format!("INSERT INTO track_saved_loops VALUES{values}"))
                .unwrap();
            assert!(matches!(
                inspect(&store.connection),
                Err(InspectError::Damaged(_))
            ));
        }
    }
}
