mod playlists;
pub(super) use playlists::is_page;
mod settings;
mod smart;
mod tracks;
use super::*;
use crate::audio_analyzer::beat_events::DetectedBeats;
use crate::library_store::cloud_settings::layout;
use crate::{
    beatgrid::BeatGrid,
    hot_cues::{HotCue, HotCues},
    library::Library,
    portable_set::Mark,
    preferences::QuantizePreferences,
    table_columns::TableColumns,
    track_metadata::{MusicLabels, TrackMetadata},
};
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Tags {
    path: String,
    title: String,
    artist: String,
    album: String,
    duration_ms: Option<u64>,
    added_ms: Option<i64>,
    confirmed_key: Option<String>,
    detected_key: Option<String>,
    bpm: Option<f64>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Playlist {
    name: String,
    tracks: Vec<String>,
    query: Option<String>,
}

fn parse<T: serde::de::DeserializeOwned>(raw: &str) -> Result<T, String> {
    serde_json::from_str(raw).map_err(|_| "Invalid cloud payload".to_string())
}
fn encode(value: &impl Serialize) -> Result<String, String> {
    serde_json::to_string(value).map_err(err)
}
fn cues(raw: &str) -> Result<HotCues, String> {
    let marks: Vec<Mark> = parse(raw)?;
    let mut cues = HotCues::default();
    for m in marks {
        let slot = usize::from(m.slot);
        if !matches!(cues.slots().get(slot), Some(None)) {
            return Err("Invalid or repeated cue slot".into());
        }
        cues.set(
            slot,
            Some(HotCue::new(Duration::from_nanos(m.ns), m.label, m.rgb)?),
        )?;
    }
    Ok(cues)
}
type GridData = (Option<BeatGrid>, Option<DetectedBeats>);

fn grid(raw: &str) -> Result<GridData, String> {
    let (message, beats) = if let Some(data) = raw.strip_prefix("beats1:") {
        let (grid, beats): (Option<drdj_proto::BeatGridMessage>, DetectedBeats) = parse(data)?;
        (grid, Some(beats))
    } else {
        (parse::<Option<drdj_proto::BeatGridMessage>>(raw)?, None)
    };
    Ok((message.map(BeatGrid::try_from).transpose()?, beats))
}

fn project_grid(db: &Connection, id: i32) -> Result<String, String> {
    let message = crate::library_store::cloud_grid(db, id)?
        .as_ref()
        .map(drdj_proto::BeatGridMessage::from);
    let bytes: Option<Vec<u8>> = db.query_row(
        "SELECT detected_beats FROM track_analysis WHERE track_id=? AND detected_beats IS NOT NULL",
        [id], |r| r.get(0)).optional().map_err(err)?;
    let raw: Option<String> = db
        .query_row(
            "SELECT value FROM library_meta WHERE key=?",
            [format!("cloud_beats_{id}")],
            |r| r.get(0),
        )
        .optional()
        .map_err(err)?;
    let beats = if let Some(raw) = raw {
        Some(parse::<DetectedBeats>(&raw)?)
    } else {
        bytes
            .map(DetectedBeats::from_bytes)
            .transpose()
            .map_err(err)?
    };
    match beats {
        Some(events) => Ok(format!("beats1:{}", encode(&(message, events))?)),
        None => encode(&message),
    }
}
pub(super) fn validate(kind: &str, item: &str, raw: &str) -> Result<(), String> {
    if raw == "null" && matches!(kind, "library" | "playlists") {
        return Ok(());
    }
    match kind {
        "library" => {
            let t: Tags = parse(raw)?;
            MusicLabels::from_stored(t.confirmed_key.as_deref(), None)?;
            if t.path.len() > 32768
                || t.path.contains('\0')
                || t.detected_key.as_ref().is_some_and(|s| s.len() > 128)
                || t.bpm
                    .is_some_and(|n| !n.is_finite() || !(0.0..=1000.0).contains(&n))
                || [&t.title, &t.artist, &t.album]
                    .iter()
                    .any(|s| s.contains('\0'))
                || !(TrackMetadata {
                    title: t.title,
                    artist: t.artist,
                    album: t.album,
                    added_ms: t.added_ms,
                    duration_ms: t.duration_ms,
                    ..Default::default()
                })
                .validate()
            {
                return Err("Invalid cloud track metadata".into());
            }
        }
        "cues" => {
            cues(raw)?;
        }
        "grids" => {
            grid(raw)?;
        }
        "settings" => settings::validate(item, raw)?,
        "preferences" if item == digest("quantize_v1") => {
            parse::<QuantizePreferences>(raw)?.validate()?
        }
        "layout" if item == digest("library_layout_v1") => {
            decode_layout(raw)?;
        }
        "playlists" => {
            if !is_page(item, raw)? {
                playlists::summary(item, raw)?;
            }
        }
        _ => return Err("Unknown document type".into()),
    }
    Ok(())
}
/// Authority belongs to a measured field, never to a cached cloud value.
/// These flags are local to the read transaction and never go on the wire.
#[derive(Clone, Copy, Default)]
pub(super) struct LocalSource {
    tempo: bool,
    key: bool,
    exact_duration: bool,
}

pub(super) fn same(kind: &str, a: &str, b: &str, source: LocalSource) -> Result<bool, String> {
    if kind != "library" || a == "null" || b == "null" {
        return Ok(a == b);
    }
    // Path and import date are device-specific. A missing remote duration
    // leaves the existing duration intact in Library::apply_cloud_track.
    let x: Tags = parse(a)?;
    let y: Tags = parse(b)?;
    Ok(x.title == y.title
        && x.artist == y.artist
        && x.album == y.album
        && x.confirmed_key == y.confirmed_key
        && (source.tempo || x.bpm == y.bpm)
        && (source.exact_duration || x.duration_ms.is_none() || x.duration_ms == y.duration_ms)
        && (source.key || x.detected_key == y.detected_key))
}
#[cfg(test)]
#[test]
fn p1_05_cloud_only_tempo_and_key_stay_distinct_until_applied() {
    let tags = |bpm: u32, key: &str| {
        serde_json::json!({
            "path": "track.wav", "title": "Track", "artist": "", "album": "",
            "bpm": bpm, "detected_key": key
        })
        .to_string()
    };
    let local = tags(120, "8A");
    for incoming in [tags(128, "8A"), tags(120, "9A")] {
        for _ in 0..2 {
            assert!(!same("library", &incoming, &local, LocalSource::default()).unwrap());
        }
        assert!(same("library", &incoming, &incoming, LocalSource::default()).unwrap());
    }
}

fn unsigned(index: usize, value: i64) -> rusqlite::Result<u64> {
    u64::try_from(value).map_err(|_| rusqlite::Error::IntegralValueOutOfRange(index, value))
}

fn project(db: &Connection, kind: &str, id: i32) -> Result<(String, LocalSource), String> {
    match kind {
        "library" => {
            let (tags, source) = db.prepare("SELECT coalesce(json_extract(s.value,'$.path'),t.path),coalesce(m.title,''),coalesce(m.artist,''),coalesce(m.album,''),
                m.duration_ms,m.added_ms,m.confirmed_key,json_extract(s.value,'$.detected_key'),
                json_extract(s.value,'$.bpm'),coalesce(m.duration_exact,0),g.bpm,
                json_extract(a.result,'$.musical_key'),json_extract(a.result,'$.bpm')
                FROM tracks t
                LEFT JOIN library_meta s ON s.key='cloud_track_'||t.id
                LEFT JOIN track_metadata m ON m.track_id=t.id LEFT JOIN track_analysis a ON a.track_id=t.id
                    AND coalesce(json_extract(a.result,'$.is_corrupt'),0)=0
                LEFT JOIN track_grids g ON g.track_id=t.id WHERE t.id=?").map_err(err)?
                .query_row([id], |r| {
                    use drdjpro_ui_spike::analysis::keys::CamelotKey;
                    let valid = |bpm: &f64| bpm.is_finite() && *bpm > 0.;
                    let bpm = r.get::<_, Option<f64>>(10)?.filter(valid)
                        .or(r.get::<_, Option<f64>>(12)?.filter(valid));
                    let key = r.get::<_, Option<String>>(11)?
                        .filter(|value| CamelotKey::parse(value).is_some());
                    let source = LocalSource {
                        tempo: bpm.is_some(),
                        key: key.is_some(),
                        exact_duration: r.get(9)?,
                    };
                    Ok((Tags {
                        path: r.get(0)?, title: r.get(1)?, artist: r.get(2)?, album: r.get(3)?,
                        duration_ms: r.get::<_, Option<i64>>(4)?.map(|v| unsigned(4, v)).transpose()?,
                        added_ms: r.get(5)?, confirmed_key: r.get(6)?,
                        detected_key: key.or(r.get(7)?),
                        bpm: bpm.or(r.get(8)?),
                    }, source))
                }).map_err(err)?;
            Ok((encode(&tags)?, source))
        }
        "grids" => Ok((project_grid(db, id)?, LocalSource::default())),
        "cues" => {
            let mut stmt=db.prepare("SELECT slot,position_ns,name,rgb FROM track_hot_cues WHERE track_id=? ORDER BY slot").map_err(err)?;
            let marks = stmt
                .query_map([id], |r| {
                    Ok(Mark {
                        slot: r.get(0)?,
                        ns: unsigned(1, r.get(1)?)?,
                        label: r.get(2)?,
                        rgb: r.get(3)?,
                    })
                })
                .map_err(err)?;
            let value = encode(&marks.collect::<Result<Vec<_>, _>>().map_err(err)?)?;
            Ok((value, LocalSource::default()))
        }
        _ => Err("Unknown track category".into()),
    }
}
fn decode_layout(raw: &str) -> Result<TableColumns, String> {
    if raw.len() > 65_536 {
        return Err("Library layout exceeds the saved settings limit".into());
    }
    let columns: TableColumns = parse(raw)?;
    if !columns.crate_icons.is_empty() || !columns.collapsed_crates.is_empty() {
        return Err("Library layout contains device-specific crate IDs".into());
    }
    columns.upgrade()
}

fn preferences(db: &Connection) -> Result<String, String> {
    let json: Option<String> = db
        .query_row(
            "SELECT value FROM library_meta WHERE key='quantize_preferences_v1'",
            [],
            |r| r.get(0),
        )
        .optional()
        .map_err(err)?;
    let value = json
        .as_deref()
        .map(parse::<QuantizePreferences>)
        .transpose()?
        .unwrap_or_default();
    value.validate()?;
    encode(&value)
}
impl Backend {
    pub(super) fn capture_preferences(&self, db: &Connection) -> Result<(), String> {
        let tx = db.unchecked_transaction().map_err(err)?;
        let stamp = cloud_clock::read(&tx, LocalDocument::Preference("quantize_preferences_v1"))?;
        self.observe_document(
            "preferences",
            &digest("quantize_v1"),
            preferences(&tx)?,
            LocalSource::default(),
            stamp,
        )
    }
    pub(super) fn capture_layout(&self, db: &Connection) -> Result<(), String> {
        let tx = db.unchecked_transaction().map_err(err)?;
        let stamp = cloud_clock::read(&tx, LocalDocument::Preference("track_columns_v1"))?;
        self.observe_document(
            "layout",
            &digest("library_layout_v1"),
            layout(&tx)?,
            LocalSource::default(),
            stamp,
        )
    }
    // Keep an existing local list in the inventory even if its members cannot be
    // projected this scan. A list which was never synced must not create a delete.
    fn remember_pending_playlist(&self, item: &str) -> Result<(), String> {
        self.db
            .execute(
                "INSERT OR IGNORE INTO playlist_names
             SELECT scope,account,item FROM sync_queue
             WHERE scope=? AND account=? AND kind='playlists' AND item=? AND incoming IS NOT NULL",
                params![self.scope, self.account()?, item],
            )
            .map_err(err)?;
        Ok(())
    }

    pub(super) fn capture_playlists(
        &self,
        db: &Connection,
        cancel: &Cancellation,
    ) -> Result<usize, String> {
        let source = db.unchecked_transaction().map_err(err)?;
        let tx = self.db.unchecked_transaction().map_err(err)?;
        let account = self.account()?;
        let mut old = tx
            .prepare("SELECT item FROM playlist_names WHERE scope=? AND account=?")
            .map_err(err)?;
        let mut removed = old
            .query_map(params![self.scope, account], |r| r.get::<_, String>(0))
            .map_err(err)?
            .collect::<Result<std::collections::HashSet<_>, _>>()
            .map_err(err)?;
        drop(old);
        let mut skipped = 0;
        let mut lists = source
            .prepare("SELECT id,name FROM crates ORDER BY id")
            .map_err(err)?;
        let mut rows = lists.query([]).map_err(err)?;
        while let Some(row) = rows.next().map_err(err)? {
            cancel.check()?;
            let id = row.get::<_, i32>(0).map_err(err)?;
            let name = row.get::<_, String>(1).map_err(err)?;
            let item = digest(&crate::crates::name_key(&name));
            // A missing recording must never be treated as a deleted playlist.
            removed.remove(&item);
            if self.capture_playlist_removal(&source, id, &item)? {
                self.remember_pending_playlist(&item)?;
                continue;
            }
            if let Some(p) = playlists::read(&source, &self.db, id, None)? {
                let stamp = cloud_clock::read(&source, LocalDocument::Playlist(id))?;
                let payload = playlists::document(self, p, Some(stamp.unwrap_or(1)))?;
                self.observe_document("playlists", &item, payload, LocalSource::default(), stamp)?;
                tx.execute(
                    "INSERT OR IGNORE INTO playlist_names VALUES(?,?,?)",
                    params![self.scope, account, item],
                )
                .map_err(err)?;
            } else {
                self.remember_pending_playlist(&item)?;
                skipped += 1;
            }
        }
        drop(rows);
        drop(lists);
        skipped += self.capture_smart(&source, &mut removed, cancel)?;
        source.commit().map_err(err)?;
        for item in removed {
            cancel.check()?;
            // Deletions win over edits regardless of timestamp on the server.
            self.observe_document(
                "playlists",
                &item,
                "null".into(),
                LocalSource::default(),
                None,
            )?;
            tx.execute(
                "DELETE FROM playlist_names WHERE scope=? AND account=? AND item=?",
                params![self.scope, account, item],
            )
            .map_err(err)?;
        }
        tx.execute(
            "UPDATE sync_queue SET incoming=NULL, fingerprint=?3
            WHERE scope=?1 AND account=?2 AND kind='playlists' AND incoming='null'
            AND item NOT IN (SELECT item FROM playlist_names WHERE scope=?1 AND account=?2)",
            params![self.scope, account, digest("null")],
        )
        .map_err(err)?;
        tx.commit().map_err(err)?;
        Ok(skipped)
    }
    pub(super) fn capture_tracks(
        &self,
        db: &Connection,
        mask: i32,
        cancel: &Cancellation,
    ) -> Result<usize, String> {
        if mask & (LIBRARY | CUES | GRIDS) == 0 {
            return Ok(0);
        }
        let mut skipped = 0;
        let mut after = 0;
        loop {
            cancel.check()?;
            let mut stmt=self.db.prepare("SELECT id,item,EXISTS(SELECT 1 FROM matched b WHERE b.item=a.item AND b.id<>a.id),location FROM matched a WHERE id>? ORDER BY id LIMIT 64").map_err(err)?;
            let rows = stmt
                .query_map([after], |r| {
                    Ok((
                        r.get::<_, i32>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, bool>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                })
                .map_err(err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(err)?;
            if rows.is_empty() {
                break;
            }
            let tx = self.db.unchecked_transaction().map_err(err)?;
            let source = db.unchecked_transaction().map_err(err)?;
            let mut location = source
                .prepare("SELECT path FROM tracks WHERE id=?")
                .map_err(err)?;
            for (id, item, duplicate, original) in rows {
                after = id;
                let path = location
                    .query_row([id], |r| r.get::<_, String>(0))
                    .optional()
                    .map_err(err)?;
                if duplicate || path.as_deref().map(digest).as_ref() != Some(&original) {
                    skipped += 1;
                    continue;
                }
                for (bit, kind, doc) in [
                    (LIBRARY, "library", LocalDocument::Library(id)),
                    (CUES, "cues", LocalDocument::Cues(id)),
                    (GRIDS, "grids", LocalDocument::Grid(id)),
                ] {
                    if mask & bit == 0 {
                        continue;
                    }
                    let (value, origin) = project(&source, kind, id)?;
                    validate(kind, &item, &value)?;
                    self.observe_document(
                        kind,
                        &item,
                        value,
                        origin,
                        cloud_clock::read(&source, doc)?,
                    )?;
                }
            }
            drop(location);
            source.commit().map_err(err)?;
            tx.commit().map_err(err)?;
        }
        Ok(skipped)
    }
}

pub(crate) struct Preview {
    pub revision: i64,
    pub label: String,
    pub removal_token: String,
}
pub(crate) enum Update {
    Add(Vec<(PathBuf, Tags)>),
    Track(Option<i32>, PathBuf, Tags),
    Remove(i32, PathBuf, Option<String>),
    Cues(i32, PathBuf, HotCues),
    Grid(i32, PathBuf, Box<GridData>),
    Playlist(playlists::Change),
    Preferences(QuantizePreferences),
    Layout(TableColumns),
}
impl Update {
    pub fn apply(self, library: &mut Library) -> Result<(), String> {
        library.reflect_saved(|library| self.apply_received(library))
    }

    fn apply_received(self, library: &mut Library) -> Result<(), String> {
        match &self {
            Self::Track(Some(id), path, _)
            | Self::Remove(id, path, _)
            | Self::Cues(id, path, _)
            | Self::Grid(id, path, _)
                if library.track_by_id(*id).is_none_or(|t| t.path != *path) =>
            {
                return Err("Track changed. Synchronize again.".into());
            }
            _ => {}
        }
        match self {
            Self::Add(tracks) => {
                if !library.can_add_cloud_tracks(tracks.len())
                    || tracks
                        .iter()
                        .any(|(path, _)| library.track_id_for_path(path).is_some())
                {
                    return Err("Library full or tracks already added. Synchronize again.".into());
                }
                for (path, tags) in tracks {
                    tags.apply(library, None, path)?;
                }
            }
            Self::Track(id, path, tags) => tags.apply(library, id, path)?,
            Self::Remove(id, path, marker) => library.remove_synced_track(id, path, marker)?,
            Self::Cues(_, path, new) => {
                let old = library.hot_cues(&path);
                for (i, cue) in new.slots().iter().enumerate() {
                    if old.slots()[i] != *cue {
                        library.set_hot_cue(&path, i, cue.clone())?;
                    }
                }
            }
            Self::Grid(id, path, data) => {
                let (new, beats) = *data;
                library.apply_cloud_grid(id, &path, new, beats)?
            }
            Self::Playlist(change) => change.apply(library)?,
            Self::Preferences(_) | Self::Layout(_) => {
                return Err("Use the preferences editor".into())
            }
        }
        Ok(())
    }
}

type PendingDocument = (i64, String, String, String, Option<String>);

impl Backend {
    fn next_document(&self, mask: i32, after: i64) -> Result<Option<PendingDocument>, String> {
        self.db
            .query_row(
                "SELECT revision,kind,item,incoming,fingerprint FROM sync_queue
            WHERE scope=?1 AND account=?2 AND incoming IS NOT NULL AND revision>?3 AND
            ((CASE kind WHEN 'library' THEN 2 WHEN 'cues' THEN 4 WHEN 'grids' THEN 8
                WHEN 'playlists' THEN 16 WHEN 'preferences' THEN 32 WHEN 'layout' THEN 64 WHEN 'settings' THEN 128 ELSE 0 END) & ?4)<>0
            ORDER BY revision LIMIT 1",
                params![self.scope, self.account()?, after, mask],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()
            .map_err(err)
    }
    pub fn preview(&self, mask: i32, after: i64) -> Result<Option<Preview>, String> {
        let mut next = self.next_document(mask, after)?;
        if next.is_none() && after > 0 {
            next = self.next_document(mask, 0)?;
        }
        let Some((revision, kind, item, raw, baseline)) = next else {
            return Ok(None);
        };
        let title = match kind.as_str() {
            "settings" => settings::preview(&item, &raw)?,
            "library" | "playlists" if raw == "null" => self.removal_label(&kind, &item)?,
            "library" => {
                let t: Tags = parse(&raw)?;
                format!(
                    "{} · {} · {} · {} BPM · {} · {}",
                    t.artist,
                    t.title,
                    t.album,
                    t.bpm.map_or_else(|| "—".into(), |v| format!("{v:.1}")),
                    t.confirmed_key.or(t.detected_key).unwrap_or_default(),
                    t.path
                )
            }
            "playlists" => {
                let (name, count) = playlists::summary(&item, &raw)?;
                format!("{name} · {count} tracks")
            }
            "preferences" => "Quantize".to_owned(),
            "layout" => {
                let columns = decode_layout(&raw)?;
                let view = if columns.grid_view { "Grid" } else { "List" };
                let visible = columns.order.len() - columns.hidden.len();
                let sort = columns.sort.map_or_else(
                    || "default order".to_owned(),
                    |(field, descending)| {
                        let direction = if descending { "↓" } else { "↑" };
                        format!("{} {direction}", crate::table_columns::label(field))
                    },
                );
                format!("{view} · {visible} columns · {sort}")
            }
            _ => {
                let detail = if kind == "grids" {
                    let (timing, beats) = grid(&raw)?;
                    let label = timing
                        .map_or_else(|| "no manual grid".into(), |g| format!("{} BPM", g.bpm()));
                    if beats.is_some() {
                        format!("{label} · detected beats")
                    } else {
                        label
                    }
                } else {
                    format!("{} cues", parse::<Vec<Mark>>(&raw)?.len())
                };
                let id: Option<i32> = self
                    .db
                    .query_row(
                        "SELECT min(id) FROM sync_files WHERE scope=? AND item=? HAVING count(*)=1",
                        params![self.scope, item],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(err)?;
                let name = id
                    .and_then(|id| self.local_title(id))
                    .unwrap_or_else(|| item.chars().take(12).collect());
                format!("{name} · {detail}")
            }
        };
        let mut label = format!("{kind} · {title}");
        let removal_token = if matches!(kind.as_str(), "library" | "playlists") && raw == "null" {
            let conflict: bool = self
                .db
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM deletion_conflicts
                WHERE scope=? AND account=? AND kind=? AND item=? AND revision=?)",
                    params![self.scope, self.account()?, kind, item, revision],
                    |r| r.get(0),
                )
                .map_err(err)?;
            if conflict {
                label = format!("Conflict · removal discards local edits · {title}");
            }
            digest(&format!(
                "{}:{kind}:{item}:{revision}:{}",
                self.owner_key()?,
                baseline.unwrap_or_default()
            ))
        } else {
            String::new()
        };
        Ok(Some(Preview {
            revision,
            label,
            removal_token,
        }))
    }
    fn local_file(
        &self,
        db: &Connection,
        item: &str,
        cancel: &Cancellation,
    ) -> Result<(i32, PathBuf, u64), String> {
        let id: i32 = self
            .db
            .query_row(
                "SELECT min(id) FROM sync_files WHERE scope=? AND item=? HAVING count(*)=1",
                params![self.scope, item],
                |r| r.get(0),
            )
            .optional()
            .map_err(err)?
            .ok_or("Recording missing or ambiguous. Import it and sync again.")?;
        let path = PathBuf::from(
            db.query_row("SELECT path FROM tracks WHERE id=?", [id], |r| {
                r.get::<_, String>(0)
            })
            .map_err(err)?,
        );
        if self.remote_key(&path).as_deref() == Some(item) {
            return Ok((id, path, 0));
        }
        let (hash, size) = crate::portable_set::copy_hash(&path, None, cancel)?;
        if hash != item {
            return Err("Recording changed. Synchronize again.".into());
        }
        Ok((id, path, size))
    }
    pub fn prepare_update(
        &self,
        path: &Path,
        revision: i64,
        store: crate::library_store::portable::Sets,
        cancel: &Cancellation,
    ) -> Result<Option<Update>, String> {
        let (current, kind, item, raw, baseline) = self
            .next_document(self.categories()?, revision - 1)?
            .ok_or("Cloud change is no longer available")?;
        if current != revision {
            return Err("Cloud change was replaced".into());
        }
        validate(&kind, &item, &raw)?;
        let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(err)?;
        let unchanged = |local: String| -> Result<(), String> {
            if baseline.as_ref() != Some(&digest(&local)) {
                return Err("Local data changed. Synchronize first.".into());
            }
            Ok(())
        };
        if kind == "settings" {
            self.install_setting(&db, &store, &item, &raw, baseline.as_deref(), revision)?;
            return Ok(None);
        }
        if kind == "layout" {
            unchanged(layout(&db)?)?;
            return Ok(Some(Update::Layout(decode_layout(&raw)?)));
        }
        if kind == "preferences" {
            unchanged(preferences(&db)?)?;
            return Ok(Some(Update::Preferences(parse(&raw)?)));
        }
        if kind == "playlists" {
            if self.install_smart(&db, &store, &item, &raw, baseline.as_deref(), cancel)? {
                return Ok(None);
            }
            return self
                .prepare_playlist(&db, &item, &raw, baseline.as_deref(), cancel)
                .map(|change| Some(Update::Playlist(change)));
        }
        if kind == "library"
            && baseline
                .as_ref()
                .is_none_or(|digest_value| digest_value == &digest("null"))
            && raw != "null"
        {
            let tags: Tags = parse(&raw)?;
            let path = self.placeholder(&item, &tags.path)?;
            return Ok(Some(Update::Track(None, path, tags)));
        }
        let (id, file, _) = self.local_file(&db, &item, cancel)?;
        unchanged(project(&db, &kind, id)?.0)?;
        Ok(Some(match kind.as_str() {
            "library" if raw == "null" => Update::Remove(
                id,
                file,
                Some(format!(
                    "sync_applied_{}_{item}_{revision}",
                    self.owner_key()?,
                )),
            ),
            "library" => Update::Track(Some(id), file, parse(&raw)?),
            "cues" => Update::Cues(id, file, cues(&raw)?),
            "grids" => Update::Grid(id, file, Box::new(grid(&raw)?)),
            _ => return Err("Unsupported cloud change".into()),
        }))
    }
}
