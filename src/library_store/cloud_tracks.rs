//! Cloud metadata and explicit removals share the catalog delta transaction.
use super::{Connection, HashMap, InspectError, SavedTrack};
use crate::library::{
    cloud_tracks::{Document, Edit},
    CatalogDelta,
};
use crate::track_metadata::RemoteInfo;
use rusqlite::params;

pub(super) fn read(
    db: &Connection,
    tracks: &mut [SavedTrack],
    indices: &HashMap<i32, usize>,
) -> Result<(), InspectError> {
    let mut beats = db.prepare(
        "SELECT substr(key,13),value FROM library_meta
         WHERE key GLOB 'cloud_beats_[0-9]*' AND length(CAST(value AS BLOB)) <= 65536",
    )?;
    let mut events = beats.query([])?;
    while let Some(row) = events.next()? {
        let key: String = row.get(0)?;
        if let Some(&index) = key.parse::<i32>().ok().and_then(|id| indices.get(&id)) {
            tracks[index].metadata.remote_beats =
                serde_json::from_str(&row.get::<_, String>(1)?).ok();
        }
    }
    let mut statement = db.prepare(
        "SELECT substr(key,13),value FROM library_meta
         WHERE key GLOB 'cloud_track_[0-9]*' AND length(CAST(value AS BLOB)) <= 65536",
    )?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let key: String = row.get(0)?;
        let Some(&index) = key.parse::<i32>().ok().and_then(|id| indices.get(&id)) else {
            continue;
        };
        let raw: String = row.get(1)?;
        if let Ok(info) = serde_json::from_str::<RemoteInfo>(&raw) {
            if info.bpm.is_none_or(|bpm| (0.0..=1000.0).contains(&bpm))
                && info.detected_key.as_ref().is_none_or(|k| k.len() <= 128)
            {
                tracks[index].metadata.remote = Some(Box::new(info));
            }
        }
    }
    Ok(())
}

pub(super) fn write(db: &Connection, delta: &CatalogDelta) -> Result<(), String> {
    let mut clear = db
        .prepare("DELETE FROM library_meta WHERE key=?")
        .map_err(|e| e.to_string())?;
    for track in &delta.tracks {
        if track.metadata.remote_beats.is_none() && track.metadata.analysis.is_some() {
            clear
                .execute([format!("cloud_beats_{}", track.id)])
                .map_err(|e| e.to_string())?;
        }
    }
    if let Some(Edit::Grid(id)) = &delta.cloud_edit {
        let track = delta
            .tracks
            .iter()
            .find(|t| t.id == *id)
            .ok_or("Missing grid track")?;
        let key = format!("cloud_beats_{id}");
        if let Some(beats) = &track.metadata.remote_beats {
            let raw = serde_json::to_string(beats).map_err(|e| e.to_string())?;
            db.execute(
                "INSERT INTO library_meta(key,value) VALUES(?,?)
                ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                params![key, raw],
            )
            .map_err(|e| e.to_string())?;
        } else {
            db.execute("DELETE FROM library_meta WHERE key=?", [key])
                .map_err(|e| e.to_string())?;
        }
    }
    let Some(Edit::Tags(ids)) = &delta.cloud_edit else {
        return Ok(());
    };
    for id in ids {
        let track = delta
            .tracks
            .iter()
            .find(|t| t.id == *id)
            .ok_or("Missing cloud track")?;
        write_track(db, track)?;
    }
    Ok(())
}

fn write_track(db: &Connection, track: &SavedTrack) -> Result<(), String> {
    let id = track.id;
    let m = &track.metadata;
    let info = m.remote.as_ref().ok_or("Missing cloud source metadata")?;
    let raw = serde_json::to_string(info).map_err(|e| e.to_string())?;
    if raw.len() > 65_536 {
        return Err("Cloud source metadata exceeds the storage limit".into());
    }
    db.execute(
        "INSERT INTO library_meta(key,value) VALUES(?1,?2)
        ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        params![format!("cloud_track_{id}"), raw],
    )
    .map_err(|e| e.to_string())?;
    // The usual metadata upsert protects edited fields against passive rescans.
    db.execute("UPDATE track_metadata SET title=?,artist=?,album=?,manual_fields=manual_fields|7 WHERE track_id=?",
        params![m.title,m.artist,m.album,id]).map_err(|e| e.to_string())?;
    Ok(())
}

pub(super) fn remove(db: &Connection, delta: &CatalogDelta) -> Result<(), String> {
    let Some(Edit::Remove { id, path, marker }) = &delta.cloud_edit else {
        return Ok(());
    };
    // An explicit local removal also changes the playlists whose membership
    // rows are about to cascade away. A remote removal is only a reflection.
    if marker
        .as_deref()
        .is_some_and(|key| key.starts_with("sync_removed_"))
    {
        let mut members = db
            .prepare("SELECT crate_id FROM crate_tracks WHERE track_id=?")
            .map_err(|e| e.to_string())?;
        let rows = members
            .query_map([id], |r| r.get::<_, i32>(0))
            .map_err(|e| e.to_string())?;
        let ms = chrono::Utc::now().timestamp_millis();
        for row in rows {
            let list = Document::Playlist(row.map_err(|e| e.to_string())?);
            super::cloud_clock::write(db, &[(list, ms)])?;
        }
    }
    let n = db
        .execute(
            "DELETE FROM tracks WHERE id=? AND path=?",
            params![id, path.to_str().ok_or("Invalid library path")?],
        )
        .map_err(|e| e.to_string())?;
    if n != 1 {
        return Err("The recording changed before removal".into());
    }
    db.execute(
        "DELETE FROM library_meta WHERE key IN (?,?,?,?,?)",
        [
            format!("cloud_track_{id}"),
            format!("cloud_beats_{id}"),
            Document::Library(*id).clock_key(),
            Document::Grid(*id).clock_key(),
            Document::Cues(*id).clock_key(),
        ],
    )
    .map_err(|e| e.to_string())?;
    if let Some(key) = marker {
        db.execute(
            "INSERT INTO library_meta(key,value) VALUES(?1,?2)
            ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![key, chrono::Utc::now().timestamp_millis().to_string()],
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}
