//! Additive restore of a complete v1 mix export. Media references are data only.
use super::Store;
use crate::cancellation::Cancellation;
use rusqlite::{params, Connection, TransactionBehavior};
use serde::{de, Deserialize};
use std::{
    collections::{HashMap, HashSet},
    fmt, fs,
    io::Read,
    marker::PhantomData,
    path::{Component, Path},
};

pub(super) const MAX_BYTES: u64 = 16 * 1024 * 1024;
pub(super) const MAX_SESSIONS: usize = 10_000;
pub(super) const MAX_RECORDINGS: usize = 10_000;
pub(super) const MAX_LOADS: usize = 100_000;
pub(super) const MAX_TRANSITIONS: usize = 100_000;
const INVALID: &str = "Invalid or incomplete mix archive.";
const READ_ERROR: &str = "Cannot read mix archive.";
const WRITE_ERROR: &str = "Cannot restore mix archive.";
pub(super) const TOO_LARGE: &str = "Mix archive exceeds 16 MiB.";
const MAX_DURATION: i64 = 366 * 24 * 60 * 60 * 1000;

// Limit array growth during deserialization, including individual crossfader curves.
fn bounded<'de, D, T, const LIMIT: usize>(d: D) -> Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    struct Rows<T, const N: usize>(PhantomData<T>);
    impl<'de, T: Deserialize<'de>, const N: usize> de::Visitor<'de> for Rows<T, N> {
        type Value = Vec<T>;
        fn expecting(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(out, "at most {N} items")
        }
        fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Vec<T>, A::Error> {
            let mut rows = Vec::new();
            while let Some(row) = seq.next_element()? {
                if rows.len() == N {
                    return Err(de::Error::custom(INVALID));
                }
                rows.push(row);
            }
            Ok(rows)
        }
    }
    d.deserialize_seq(Rows::<T, LIMIT>(PhantomData))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Archive {
    version: u8,
    #[serde(default)]
    redacted: bool,
    #[serde(deserialize_with = "bounded::<_, _, MAX_SESSIONS>")]
    sessions: Vec<Session>,
    #[serde(deserialize_with = "bounded::<_, _, MAX_LOADS>")]
    loads: Vec<Load>,
    #[serde(deserialize_with = "bounded::<_, _, MAX_TRANSITIONS>")]
    transitions: Vec<Transition>,
    #[serde(deserialize_with = "bounded::<_, _, MAX_RECORDINGS>")]
    recordings: Vec<Recording>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Session {
    session_id: String,
    name: String,
    started_ms: i64,
    ended_ms: Option<i64>,
    elapsed_ms: i64,
    loads: u32,
    venue: Option<String>,
    listeners: Option<i32>,
    interrupted: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Load {
    session_id: String,
    seq: u32,
    time_ms: i64,
    deck: u8,
    title: String,
    artist: String,
    genre: String,
    bpm: Option<f64>,
    key: String,
    path: String,
    energy: Option<u8>,
    first_play_ms: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Transition {
    session_id: String,
    seq: u32,
    source: u32,
    destination: u32,
    time_ms: i64,
    duration_ms: i64,
    #[serde(deserialize_with = "bounded::<_, _, 64>")]
    curve: Vec<(i64, f32)>,
    kind: String,
    tempo_delta: Option<f64>,
    quality: Option<u8>,
    phrase_aligned: Option<bool>,
    overloaded: Option<bool>,
    balance_db: Option<f64>,
    // The exporter derives these from the stored keys and curve.
    #[serde(rename = "key_compatible")]
    _key_compatible: Option<bool>,
    crossfader_percent: Option<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Recording {
    session_id: String,
    path: String,
    // Never use an imported URL. Future exports derive it from the validated path.
    #[serde(rename = "file_url")]
    _file_url: Option<String>,
}

fn local(path: &Path) -> bool {
    if !path.is_absolute() || path.file_name().is_none() {
        return false;
    }
    #[cfg(windows)]
    {
        use std::path::Prefix;
        if !matches!(path.components().next(), Some(Component::Prefix(p))
            if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
        {
            return false;
        }
    }
    #[cfg(not(windows))]
    if path.as_os_str().as_encoded_bytes().starts_with(b"//") {
        return false;
    }
    path.components().all(|part| match part {
        Component::ParentDir => false,
        Component::Normal(name) => name
            .to_str()
            .is_some_and(|s| !s.contains([':', '\0']) && !s.chars().any(char::is_control)),
        _ => true,
    })
}

fn media(text: &str) -> bool {
    let path = Path::new(text);
    text.len() <= 32768 && local(path) && crate::audio_formats::supported(path)
}

fn timestamp(ms: i64) -> bool {
    (0..=253_402_300_799_999).contains(&ms)
}

fn text(s: &str) -> bool {
    s.len() <= 8192 && !s.contains('\0')
}

impl Archive {
    fn validate(&self, cancel: &Cancellation) -> Result<(), String> {
        if self.redacted {
            return Err("A redacted export cannot be restored.".into());
        }
        if self.version != 1 || self.sessions.is_empty() {
            return Err(INVALID.into());
        }
        // The v1 writer exports events in ascending sequence for each session.
        let mut counts = HashMap::new();
        for row in &self.sessions {
            if row.session_id.len() != 32
                || !row.session_id.bytes().all(|b| b.is_ascii_hexdigit())
                || row.name.trim().is_empty()
                || row.name.chars().count() > 128
                || !text(&row.name)
                || !timestamp(row.started_ms)
                || row
                    .ended_ms
                    .is_some_and(|end| !timestamp(end) || end < row.started_ms)
                || !(0..=MAX_DURATION).contains(&row.elapsed_ms)
                || row
                    .venue
                    .as_deref()
                    .is_some_and(|v| !text(v) || v.chars().count() > 128)
                || row.listeners.is_some_and(|v| v < 0)
                || counts
                    .insert(row.session_id.as_str(), (0u32, 0u32))
                    .is_some()
            {
                return Err(INVALID.into());
            }
        }
        for row in &self.loads {
            cancel.check()?;
            let (loads, _) = counts.get_mut(row.session_id.as_str()).ok_or(INVALID)?;
            *loads += 1;
            if row.seq != *loads
                || row.deck >= 4
                || !timestamp(row.time_ms)
                || !row.first_play_ms.is_none_or(timestamp)
                || !text(&row.title)
                || !text(&row.artist)
                || !text(&row.genre)
                || !text(&row.key)
                || !media(&row.path)
                || row.energy.is_some_and(|e| e > 100)
                || row
                    .bpm
                    .is_some_and(|b| !b.is_finite() || b <= 0. || b > 1000.)
            {
                return Err(INVALID.into());
            }
        }
        if self
            .sessions
            .iter()
            .any(|s| counts[s.session_id.as_str()].0 != s.loads)
        {
            return Err(INVALID.into());
        }
        for row in &self.transitions {
            cancel.check()?;
            let (loads, transitions) = counts.get_mut(row.session_id.as_str()).ok_or(INVALID)?;
            *transitions += 1;
            if row.seq != *transitions
                || row.source == row.destination
                || !(1..=*loads).contains(&row.source)
                || !(1..=*loads).contains(&row.destination)
                || !timestamp(row.time_ms)
                || !(0..=MAX_DURATION).contains(&row.duration_ms)
                || !matches!(
                    row.kind.as_str(),
                    "instant" | "crossfade" | "overlap" | "echo" | "spin" | "brake"
                )
                || row.curve.is_empty()
                || row.curve.windows(2).any(|p| p[0].0 > p[1].0)
                || row
                    .curve
                    .iter()
                    .any(|(t, v)| !(0..=row.duration_ms).contains(t) || !(0.0..=1.0).contains(v))
                || row.quality.is_some_and(|q| q > 100)
                || row
                    .tempo_delta
                    .is_some_and(|n| !(0.0..=2000.0).contains(&n))
                || row.balance_db.is_some_and(|n| !(0.0..=1000.0).contains(&n))
                || row
                    .crossfader_percent
                    .is_some_and(|n| !(0.0..=100.0).contains(&n))
            {
                return Err(INVALID.into());
            }
        }
        let mut links = HashSet::new();
        for row in &self.recordings {
            if !counts.contains_key(row.session_id.as_str())
                || !media(&row.path)
                || !links.insert((&row.session_id, &row.path))
            {
                return Err(INVALID.into());
            }
        }
        Ok(())
    }
}

pub(super) fn check_path(path: &Path) -> Result<(), String> {
    if !local(path)
        || !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
    {
        return Err("Choose a local JSON mix archive.".into());
    }
    Ok(())
}

/// Read a local JSON export off the database and audio threads.
pub(crate) fn read(path: &Path, cancel: &Cancellation) -> Result<Archive, String> {
    cancel.check()?;
    check_path(path)?;
    let metadata = fs::symlink_metadata(path).map_err(|_| READ_ERROR)?;
    if !metadata.is_file() {
        return Err("Choose a local JSON mix archive.".into());
    }
    read_file(&mut fs::File::open(path).map_err(|_| READ_ERROR)?, cancel)
}

/// Use the same decoder and validation for imports and uncommitted backups.
pub(super) fn read_file(file: &mut fs::File, cancel: &Cancellation) -> Result<Archive, String> {
    let metadata = file.metadata().map_err(|_| READ_ERROR)?;
    if metadata.len() > MAX_BYTES {
        return Err(TOO_LARGE.into());
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| READ_ERROR)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(TOO_LARGE.into());
    }
    cancel.check()?;
    let archive: Archive = serde_json::from_slice(&bytes).map_err(|_| {
        // A redacted report can omit required fields, including file paths.
        #[derive(Deserialize)]
        struct Flags {
            redacted: bool,
        }
        if serde_json::from_slice::<Flags>(&bytes).is_ok_and(|flags| flags.redacted) {
            "A redacted export cannot be restored."
        } else {
            INVALID
        }
    })?;
    drop(bytes);
    archive.validate(cancel)?;
    Ok(archive)
}

/// Imported links must never be treated as permission to erase a recording.
pub(super) fn imported(db: &Connection, id: &str) -> Result<bool, String> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM library_meta WHERE key='mix_restored_v1_' || ?1)",
        [id],
        |r| r.get(0),
    )
    .map_err(|_| WRITE_ERROR.into())
}

/// Restore missing sessions in one serialized transaction. Existing IDs always win.
pub(super) fn restore(store: &mut Store, archive: Archive) -> Result<(usize, usize), String> {
    let tx = store
        .connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|_| WRITE_ERROR)?;
    let limit: usize = tx
        .query_row(
            "SELECT keep_sessions FROM mix_history_settings WHERE singleton=1",
            [],
            |row| row.get(0),
        )
        .map_err(|_| WRITE_ERROR)?;
    let existing = {
        let mut query = tx
            .prepare("SELECT id FROM mix_sessions")
            .map_err(|_| WRITE_ERROR)?;
        let rows = query
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|_| WRITE_ERROR)?;
        rows.collect::<Result<HashSet<_>, _>>()
            .map_err(|_| WRITE_ERROR)?
    };
    let skip = |id: &str| existing.contains(id);
    let count = archive
        .sessions
        .iter()
        .filter(|s| !skip(&s.session_id))
        .count();
    let skipped = archive.sessions.len() - count;
    if count == 0 {
        return Ok((0, skipped));
    }
    if existing.len().saturating_add(count) > limit {
        return Err("Raise the session limit before restoring this archive.".into());
    }
    tx.execute_batch(
        "CREATE TRIGGER IF NOT EXISTS clear_mix_restored_v1 AFTER DELETE ON mix_sessions
         BEGIN DELETE FROM library_meta WHERE key='mix_restored_v1_' || OLD.id; END;",
    )
    .map_err(|_| WRITE_ERROR)?;
    {
        let mut insert = tx
            .prepare(
                "INSERT INTO mix_sessions
            (id,name,started_ms,ended_ms,elapsed_ms,loads,venue,listeners,interrupted)
            VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            )
            .map_err(|_| WRITE_ERROR)?;
        let mut mark = tx
            .prepare("INSERT INTO library_meta(key,value) VALUES('mix_restored_v1_' || ?1,'1')")
            .map_err(|_| WRITE_ERROR)?;
        for row in archive.sessions.iter().filter(|s| !skip(&s.session_id)) {
            insert
                .execute(params![
                    row.session_id,
                    row.name,
                    row.started_ms,
                    row.ended_ms,
                    row.elapsed_ms,
                    row.loads,
                    row.venue,
                    row.listeners,
                    row.interrupted || row.ended_ms.is_none()
                ])
                .map_err(|_| WRITE_ERROR)?;
            mark.execute([&row.session_id]).map_err(|_| WRITE_ERROR)?;
        }
        let mut load = tx
            .prepare(
                "INSERT INTO mix_loads
            (session_id,seq,time_ms,deck,title,artist,genre,bpm,key,path,energy,first_play_ms)
            VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
            )
            .map_err(|_| WRITE_ERROR)?;
        for row in archive.loads.iter().filter(|l| !skip(&l.session_id)) {
            load.execute(params![
                row.session_id,
                row.seq,
                row.time_ms,
                row.deck,
                row.title,
                row.artist,
                row.genre,
                row.bpm,
                row.key,
                row.path,
                row.energy,
                row.first_play_ms
            ])
            .map_err(|_| WRITE_ERROR)?;
        }
        let mut transition = tx.prepare("INSERT INTO mix_handoffs
            (session_id,seq,source,destination,time_ms,duration_ms,curve,kind,tempo_delta,quality,phrase_aligned,overloaded,balance_db)
            VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)").map_err(|_| WRITE_ERROR)?;
        for row in archive.transitions.iter().filter(|t| !skip(&t.session_id)) {
            let curve = serde_json::to_string(&row.curve).map_err(|_| INVALID)?;
            transition
                .execute(params![
                    row.session_id,
                    row.seq,
                    row.source,
                    row.destination,
                    row.time_ms,
                    row.duration_ms,
                    curve,
                    row.kind,
                    row.tempo_delta,
                    row.quality,
                    row.phrase_aligned,
                    row.overloaded,
                    row.balance_db
                ])
                .map_err(|_| WRITE_ERROR)?;
        }
        let mut recording = tx
            .prepare("INSERT INTO mix_recordings(session_id,path) VALUES(?1,?2)")
            .map_err(|_| WRITE_ERROR)?;
        for row in archive.recordings.iter().filter(|r| !skip(&r.session_id)) {
            recording
                .execute(params![row.session_id, row.path])
                .map_err(|_| WRITE_ERROR)?;
        }
    }
    tx.commit().map_err(|_| WRITE_ERROR)?;
    store.backup_pending = true;
    Ok((count, skipped))
}
