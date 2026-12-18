//! Fixed order imports belong to the queue browser only. Negative browser IDs
//! distinguish these immutable snapshots from editable, generated playlists.
use super::*;
use rusqlite::OptionalExtension;
use std::path::PathBuf;
pub(crate) type LocalImport = Vec<(String, Vec<(i32, PathBuf)>)>;
pub(crate) struct QueueEntry {
    pub track_id: i32,
    pub live_track_id: Option<i32>,
    pub path: PathBuf,
}
pub(crate) struct QueueSet {
    pub summary: Summary,
    pub entries: Vec<QueueEntry>,
}

/// Reserve a fresh name without replacing a previous snapshot, even after
/// a clock reset. The store owns the library locks for the entire operation.
pub(super) fn backup(store: &Store) -> Result<(), String> {
    let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S-%f");
    let path = super::super::side_path(&store.path, &format!(".before-m3u8-{stamp}.bak"));
    std::fs::File::create_new(&path).map_err(|e| e.to_string())?;
    if let Err(error) = super::super::backup_to(&store.connection, &path) {
        let _ = std::fs::remove_file(path);
        return Err(error);
    }
    Ok(())
}

fn entries(db: &Connection, id: i64) -> StoreResult<Vec<QueueEntry>> {
    let mut stmt = db.prepare(
        "SELECT e.track_id, t.id, e.track_path FROM local_set_entries e
       LEFT JOIN tracks t ON e.track_id=t.id AND e.track_path=t.path
       WHERE e.set_id=? ORDER BY e.position",
    )?;
    let rows = stmt.query_map([id], |r| {
        Ok(QueueEntry {
            track_id: r.get(0)?,
            live_track_id: r.get(1)?,
            path: PathBuf::from(r.get::<_, String>(2)?),
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub(super) fn save_sets(db: &mut Connection, sets: &LocalImport) -> StoreResult<usize> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS local_sets(
        id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT UNIQUE COLLATE NOCASE NOT NULL,
        created_at INTEGER NOT NULL) STRICT;
        CREATE TABLE IF NOT EXISTS local_set_entries(
        set_id INTEGER NOT NULL REFERENCES local_sets(id) ON DELETE CASCADE,
        position INTEGER NOT NULL CHECK(position BETWEEN 0 AND 4095),
        track_id INTEGER NOT NULL, track_path TEXT NOT NULL,
        PRIMARY KEY(set_id,position)) STRICT;",
    )?;
    let mut count = 0;
    'sets: for (base, tracks) in sets {
        if tracks.is_empty() || base.trim().is_empty() {
            return Err("Empty local set".into());
        }
        let mut name = base.clone();
        let mut suffix = 1;
        loop {
            let existing: Option<i64> = tx
                .query_row("SELECT id FROM local_sets WHERE name=?", [&name], |r| {
                    r.get(0)
                })
                .optional()?;
            if let Some(id) = existing {
                if entries(&tx, id)?
                    .into_iter()
                    .map(|e| (e.track_id, e.path))
                    .eq(tracks.iter().cloned())
                {
                    continue 'sets;
                }
            } else if !tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM smart_playlists WHERE name=? COLLATE NOCASE)",
                [&name],
                |r| r.get::<_, bool>(0),
            )? {
                break;
            }
            suffix += 1;
            name = format!("{base} ({suffix})");
        }
        tx.execute(
            "INSERT INTO local_sets(name,created_at) VALUES(?,?)",
            params![name, chrono::Utc::now().timestamp_millis()],
        )?;
        let id = tx.last_insert_rowid();
        let mut stmt = tx.prepare(
            "INSERT INTO local_set_entries SELECT ?,?,id,path FROM tracks WHERE id=? AND path=?",
        )?;
        for (pos, (track, path)) in tracks.iter().enumerate() {
            if stmt.execute(params![id, pos, track, path.to_str()])? != 1 {
                return Err("Playlist track unavailable or changed".into());
            }
        }
        count += 1;
    }
    tx.commit()?;
    Ok(count)
}

fn summaries(db: &Connection, only: Option<i64>) -> StoreResult<Vec<Summary>> {
    if !db.table_exists(None, "local_sets")? {
        return Ok(Vec::new());
    }
    let mut stmt=db.prepare("SELECT -s.id,s.name,s.created_at,COUNT(*) FROM local_sets s
        JOIN local_set_entries e ON e.set_id=s.id WHERE ?1 IS NULL OR s.id=?1 GROUP BY s.id ORDER BY s.id DESC")?;
    let rows = stmt.query_map([only], |r| {
        let created = r.get(2)?;
        Ok(Summary {
            id: r.get(0)?,
            name: r.get(1)?,
            type_icon: "M3U",
            revision: 1,
            generated_at: created,
            created_at: created,
            updated_at: created,
            track_count: r.get(3)?,
            duration_ms: None,
            mean_bpm: None,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}
pub(super) fn list_sets(db: &Connection) -> StoreResult<Vec<Summary>> {
    let mut result = summaries(db, None)?;
    result.extend(list(db)?);
    Ok(result)
}
pub(super) fn read_set(db: &mut Connection, id: i64) -> StoreResult<QueueSet> {
    if id >= 0 {
        let saved = read(db, id)?;
        return Ok(QueueSet {
            summary: saved.summary,
            entries: saved
                .draft
                .entries
                .into_iter()
                .map(|e| QueueEntry {
                    track_id: e.track_id,
                    live_track_id: e.live_track_id,
                    path: e.path,
                })
                .collect(),
        });
    }
    let id = id.checked_neg().ok_or("Invalid playlist")?;
    let tx = db.transaction()?;
    let summary = summaries(&tx, Some(id))?
        .pop()
        .ok_or("Open a saved playlist")?;
    let entries = entries(&tx, id)?;
    tx.commit()?;
    Ok(QueueSet { summary, entries })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controller::local_sets::run_worker;

    #[test]
    fn local_set_round_trip_291_entries_collisions_and_rollback() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("library.sqlite3");
        let p = dir.path().join("a.flac");
        std::fs::write(
            &p,
            include_bytes!("../../../tests/fixtures/format-flac.flac"),
        )
        .unwrap();
        let playlist = dir.path().join("Test.m3u8");
        std::fs::write(
            &playlist,
            format!(
                "#EXTM3U\n# missing | 2\nnot-here.mp3\n{}",
                "a.flac\n".repeat(291)
            ),
        )
        .unwrap();
        let (mut store, mut lib, _) = Store::open(db.clone()).unwrap();
        let (mut sets, skipped, failed, changed) =
            run_worker(vec![playlist]).unwrap().register(&mut lib);
        assert!(changed);
        assert_eq!((skipped, failed, lib.len()), (2, 0, 1));
        store.save_delta(&lib.changes()).unwrap();
        let conn = &mut store.connection;
        assert_eq!(save_sets(conn, &sets).unwrap(), 1);
        assert_eq!(save_sets(conn, &sets).unwrap(), 0);
        sets[0].1.pop();
        assert_eq!(save_sets(conn, &sets).unwrap(), 1);
        assert_eq!(save_sets(conn, &sets).unwrap(), 0);
        sets.push(("Invalid".into(), vec![(9999, p)]));
        sets[0].0 = "Must roll back".into();
        assert!(save_sets(conn, &sets).is_err());
        drop(store);
        let (mut store, _, _) = Store::open(db).unwrap();
        let items = list_sets(&store.connection).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].name, "Test (2)");
        let saved = read_set(&mut store.connection, items[1].id).unwrap();
        assert_eq!(saved.entries.len(), 291);
        assert!(saved
            .entries
            .iter()
            .all(|e| e.live_track_id == Some(e.track_id)));
    }

    /// Exercise the production reader and store on an explicitly supplied
    /// disposable snapshot. No playback device, GUI or live catalog is used.
    #[test]
    #[ignore = "requires local playlists and a disposable SQLite copy"]
    fn local_set_snapshot_check() {
        let src = PathBuf::from(std::env::var_os("DRDJ_FIXTURE_SNAPSHOT").unwrap());
        let tmp = tempfile::tempdir().unwrap();
        let db = tmp.path().join("check.sqlite3");
        std::fs::copy(src, &db).unwrap();
        let lists: Vec<_> =
            std::env::split_paths(&std::env::var_os("DRDJ_FIXTURE_LISTS").unwrap()).collect();
        let (mut store, mut lib, _) = Store::open(db.clone()).unwrap();
        let before = lib.len();
        let (sets, skipped, failed, _) = run_worker(lists.clone()).unwrap().register(&mut lib);
        assert_eq!(failed, 0);
        assert_eq!(sets.len(), lists.len());
        let mut unique = std::collections::HashSet::new();
        for ((_, tracks), file) in sets.iter().zip(&lists) {
            let expected = crate::local_playlist::parse(file).unwrap().paths;
            assert!(tracks.iter().map(|(_, p)| p).eq(&expected));
            unique.extend(expected);
        }
        println!(
            "{} files, {} new tracks, {} skipped, lengths {:?}",
            unique.len(),
            lib.len() - before,
            skipped,
            sets.iter().map(|(_, v)| v.len()).collect::<Vec<_>>()
        );
        store.save_delta(&lib.changes()).unwrap();
        assert_eq!(save_sets(&mut store.connection, &sets).unwrap(), sets.len());
        assert_eq!(save_sets(&mut store.connection, &sets).unwrap(), 0);
        drop(store);
        let (mut store, lib, _) = Store::open(db).unwrap();
        let summaries = list_sets(&store.connection).unwrap();
        for (name, tracks) in &sets {
            let summary = summaries.iter().find(|s| s.name == *name).unwrap();
            let set = read_set(&mut store.connection, summary.id).unwrap();
            assert!(set
                .entries
                .iter()
                .map(|e| (e.track_id, &e.path))
                .eq(tracks.iter().map(|(i, p)| (*i, p))));
            for e in set.entries {
                assert_eq!(e.live_track_id, Some(e.track_id));
                let t = lib.track_by_id(e.track_id).unwrap();
                assert!(t.available && t.path == e.path);
            }
        }
        if std::env::var_os("DRDJ_FIXTURE_DECODE").is_some() {
            for p in &unique {
                let (_, _, _, pcm) =
                    crate::playback::decode_pcm(p, 64 * 1024 * 1024, &Default::default()).unwrap();
                assert!(!pcm.is_empty());
            }
            println!("Decoded {} complete files", unique.len());
        }
    }
}
