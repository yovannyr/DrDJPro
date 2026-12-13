//! The playlist category also transports saved set-planning snapshots.
//! Device paths and catalog IDs never appear on the wire.
use super::*;
use crate::library_store::{
    portable::Sets,
    smart_playlists::{
        self as storage,
        cloud::{self, Identity},
        Draft, Entry, EntryDetails, Filters, Sequence,
    },
};
use drdjpro_ui_spike::preparation::smart_playlist::RequestedEnergyFlow;
use std::collections::HashSet;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Smart {
    smart: String,
    name: String,
    description: Option<String>,
    generated_at: i64,
    source: Option<String>,
    min_bpm: i32,
    max_bpm: i32,
    min_stars: u8,
    limit: i32,
    filters: Filters,
    sequence: Order,
    tracks: Vec<Recording>,
}

#[derive(Serialize, Deserialize)]
enum Order {
    MixPrep,
    Bpm(i32),
    Energy(i32),
    Harmonic,
    Genre,
    Mood,
}

impl Order {
    fn sequence(&self) -> Result<Sequence, String> {
        Ok(match *self {
            Self::MixPrep => Sequence::MixPrep,
            Self::Bpm(step @ 1..=200) => Sequence::Bpm(step),
            Self::Energy(code) => Sequence::Energy(
                RequestedEnergyFlow::from_code(code).ok_or("Invalid playlist energy flow")?,
            ),
            Self::Harmonic => Sequence::Harmonic,
            Self::Genre => Sequence::Genre,
            Self::Mood => Sequence::Mood,
            Self::Bpm(_) => return Err("Invalid playlist tempo step".into()),
        })
    }
}

/// Preserve exact numeric snapshots across JSON and SQLite round trips.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Recording {
    hash: String,
    bpm_bits: u64,
    energy_bits: Option<u32>,
    duration_ms: Option<u64>,
    key: Option<String>,
    genre: String,
    moods: Option<String>,
    rating: Option<u8>,
}

fn valid_key(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn item_key(seed: &str) -> String {
    digest(&format!("drdj-smart-v1\0{seed}"))
}

// The old source or member may already have been deleted. This guard is
// local to a pending download, never part of a cloud document.
fn unavailable(item: &str, row: &Identity) -> String {
    format!(
        "unresolved\0{item}\0{}\0{}\0{}",
        row.id, row.revision, row.changed_ms
    )
}

pub(super) fn is_smart(raw: &str) -> bool {
    raw.starts_with("{\"smart\":")
}

fn decode(item: &str, raw: &str) -> Result<Smart, String> {
    let list: Smart = parse(raw)?;
    let mut seen = HashSet::new();
    if !valid_key(&list.smart)
        || item_key(&list.smart) != item
        || list.name.trim().is_empty()
        || list.name.trim() != list.name
        || list.name.len() > 128
        || list.description.as_ref().is_some_and(|s| s.len() > 4096)
        || list.generated_at < 0
        || list.source.as_deref().is_some_and(|s| !valid_key(s))
        || !(40..=240).contains(&list.min_bpm)
        || !(list.min_bpm..=240).contains(&list.max_bpm)
        || list.min_stars > 5
        || !list.filters.valid()
        || !(1..=200).contains(&list.limit)
        || list.tracks.is_empty()
        || list.tracks.len() > list.limit as usize
        || list.tracks.iter().any(|t| {
            !valid_key(&t.hash)
                || !seen.insert(&t.hash)
                || !(f64::from(list.min_bpm)..=f64::from(list.max_bpm))
                    .contains(&f64::from_bits(t.bpm_bits))
                || t.energy_bits
                    .is_some_and(|v| !(0.0..=1.0).contains(&f32::from_bits(v)))
                || t.duration_ms.is_some_and(|v| v == 0 || v > i64::MAX as u64)
                || t.rating.is_some_and(|v| v > 100)
                || t.moods.as_ref().is_some_and(|s| s.chars().count() > 512)
        })
        || encode(&list)? != raw
    {
        return Err("Invalid smart playlist snapshot".into());
    }
    list.sequence.sequence()?;
    Ok(list)
}

pub(super) fn summary(item: &str, raw: &str) -> Result<(String, usize), String> {
    let list = decode(item, raw)?;
    Ok((format!("Smart playlist · {}", list.name), list.tracks.len()))
}

impl Backend {
    fn smart_owner(&self) -> Result<String, String> {
        Ok(digest(&format!(
            "{}\0{}",
            self.provider.origin,
            self.account()?
        )))
    }

    fn smart_lists(&self, db: &Connection) -> Result<Vec<(String, Identity)>, String> {
        let owner = self.smart_owner()?;
        let mut lists = Vec::new();
        for row in cloud::identities(db, &owner).map_err(err)? {
            let seed = match (row.imported, row.seed.as_deref()) {
                (true, Some(seed)) => seed.to_owned(),
                (true, None) => return Err("Missing smart playlist identity".into()),
                (false, Some(seed)) => digest(&format!("{owner}\0{seed}")),
                (false, None) => digest(&format!(
                    "{owner}\0{}\0{}\0{}",
                    self.device, self.scope, row.id
                )),
            };
            lists.push((seed, row));
        }
        Ok(lists)
    }

    pub(super) fn smart_target(
        &self,
        db: &Connection,
        item: &str,
    ) -> Result<Option<(String, Identity)>, String> {
        Ok(self
            .smart_lists(db)?
            .into_iter()
            .find(|(seed, _)| item_key(seed) == item))
    }

    fn smart_snapshot(
        &self,
        db: &Connection,
        seed: String,
        id: i64,
        scanning: bool,
    ) -> Result<Option<(String, i64)>, String> {
        let (header, draft) = storage::snapshot(db, id).map_err(err)?;
        let source = if draft.source_crate_id == 0 {
            None
        } else {
            let key: Option<String> = db
                .query_row(
                    "SELECT name_key FROM crates WHERE id=?",
                    [draft.source_crate_id],
                    |r| r.get(0),
                )
                .optional()
                .map_err(err)?;
            let Some(name) = key else { return Ok(None) };
            Some(digest(&name))
        };
        let mut lookup = self
            .db
            .prepare(if scanning {
                "SELECT item FROM matched WHERE id=?1 AND ?2 IS NOT NULL"
            } else {
                "SELECT item FROM sync_files WHERE id=?1 AND scope=?2"
            })
            .map_err(err)?;
        let mut seen = HashSet::new();
        let mut tracks = Vec::with_capacity(draft.entries.len());
        for entry in draft.entries {
            let Some(track) = entry.live_track_id else {
                return Ok(None);
            };
            let hash: Option<String> = lookup
                .query_row(params![track, self.scope], |r| r.get(0))
                .optional()
                .map_err(err)?;
            let Some(hash) = hash else { return Ok(None) };
            if !seen.insert(hash.clone()) {
                return Ok(None);
            }
            let (genre, moods, rating) = entry
                .details
                .map(|d| (d.genre, d.moods, d.rating_percent))
                .unwrap_or_default();
            tracks.push(Recording {
                hash,
                bpm_bits: entry.bpm.to_bits(),
                energy_bits: entry.energy.map(f32::to_bits),
                duration_ms: entry.duration_ms,
                key: entry.key,
                genre,
                moods,
                rating,
            });
        }
        let sequence = match draft.sequence {
            Sequence::MixPrep => Order::MixPrep,
            Sequence::Bpm(step) => Order::Bpm(step),
            Sequence::Energy(flow) => Order::Energy(flow.code()),
            Sequence::Harmonic => Order::Harmonic,
            Sequence::Genre => Order::Genre,
            Sequence::Mood => Order::Mood,
        };
        let raw = encode(&Smart {
            smart: seed,
            name: draft.name,
            description: draft.description,
            generated_at: draft.generated_at,
            source,
            min_bpm: draft.min_bpm,
            max_bpm: draft.max_bpm,
            min_stars: draft.min_stars,
            limit: draft.limit,
            filters: draft.filters,
            sequence,
            tracks,
        })?;
        Ok((raw.len() <= 196_608).then_some((raw, header.revision)))
    }

    pub(super) fn capture_smart(
        &self,
        db: &Connection,
        removed: &mut HashSet<String>,
        cancel: &Cancellation,
    ) -> Result<usize, String> {
        let mut skipped = 0;
        for (seed, row) in self.smart_lists(db)? {
            cancel.check()?;
            let item = item_key(&seed);
            // Missing audio or an unavailable source is not a user deletion.
            removed.remove(&item);
            let Some((raw, _)) = self.smart_snapshot(db, seed, row.id, true)? else {
                let guard = digest(&unavailable(&item, &row));
                self.refresh_removal("playlists", &item, &guard)?;
                self.db
                    .execute(
                        "UPDATE sync_queue SET fingerprint=?4
                     WHERE scope=?1 AND account=?2 AND kind='playlists' AND item=?3
                     AND incoming IS NOT NULL AND incoming<>'null' AND pending IS NULL
                     AND fingerprint IS NOT ?4 AND changed_ms>=?5",
                        params![self.scope, self.account()?, item, guard, row.changed_ms],
                    )
                    .map_err(err)?;
                self.remember_pending_playlist(&item)?;
                skipped += 1;
                continue;
            };
            self.observe_document(
                "playlists",
                &item,
                raw,
                LocalSource::default(),
                Some(row.changed_ms),
            )?;
            self.db
                .execute(
                    "INSERT OR IGNORE INTO playlist_names VALUES(?,?,?)",
                    params![self.scope, self.account()?, item],
                )
                .map_err(err)?;
        }
        Ok(skipped)
    }

    fn resolve_smart(
        &self,
        db: &Connection,
        list: Smart,
        cancel: &Cancellation,
    ) -> Result<(Draft, Option<String>), String> {
        let (source_crate_id, source_key) = match list.source {
            None => (0, None),
            Some(source) => {
                let mut names = db.prepare("SELECT id,name_key FROM crates").map_err(err)?;
                let mut rows = names.query([]).map_err(err)?;
                loop {
                    let row = rows
                        .next()
                        .map_err(err)?
                        .ok_or("Apply the source playlist before this smart playlist.")?;
                    let key: String = row.get(1).map_err(err)?;
                    if digest(&key) == source {
                        break (row.get::<_, i32>(0).map_err(err)?, Some(key));
                    }
                }
            }
        };
        let mut metadata = db.prepare(
            "SELECT coalesce(title,''),coalesce(artist,'') FROM track_metadata WHERE track_id=?"
        ).map_err(err)?;
        let mut entries = Vec::with_capacity(list.tracks.len());
        for track in list.tracks {
            let (id, path) = self.playlist_recording(db, &track.hash, cancel)?;
            // Reuse device-local display tags, not filenames from the sending device.
            let (title, artist): (String, String) = metadata
                .query_row([id], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()
                .map_err(err)?
                .unwrap_or_default();
            let title = if title.trim().is_empty() {
                path.file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            } else {
                title
            };
            entries.push(Entry {
                track_id: id,
                live_track_id: Some(id),
                path,
                title,
                key: track.key,
                generated_genre: None,
                generated_moods: None,
                details: Some(EntryDetails {
                    artist,
                    genre: track.genre,
                    moods: track.moods,
                    rating_percent: track.rating,
                }),
                duration_ms: track.duration_ms,
                bpm: f64::from_bits(track.bpm_bits),
                energy: track.energy_bits.map(f32::from_bits),
            });
        }
        Ok((
            Draft {
                name: list.name,
                description: list.description,
                generated_at: list.generated_at,
                source_crate_id,
                min_stars: list.min_stars,
                filters: list.filters,
                min_bpm: list.min_bpm,
                max_bpm: list.max_bpm,
                limit: list.limit,
                sequence: list.sequence.sequence()?,
                entries,
            },
            source_key,
        ))
    }

    /// Return false for the ordinary crate documents sharing this category.
    pub(super) fn install_smart(
        &self,
        db: &Connection,
        store: &Sets,
        item: &str,
        raw: &str,
        baseline: Option<&str>,
        cancel: &Cancellation,
    ) -> Result<bool, String> {
        if raw != "null" && !is_smart(raw) {
            return Ok(false);
        }
        let source = db.unchecked_transaction().map_err(err)?;
        let target = self.smart_target(&source, item)?;
        if raw == "null" && target.is_none() {
            return Ok(false);
        }
        let account = self.account()?;
        let (changed_ms, revision): (i64, i64) = self
            .db
            .query_row(
                "SELECT changed_ms,revision FROM sync_queue WHERE scope=? AND account=?
             AND kind='playlists' AND item=? AND incoming=?",
                params![self.scope, account, item, raw],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(err)?;
        let (expected, current) = if let Some((seed, row)) = &target {
            let newer = raw != "null" && row.changed_ms > changed_ms;
            let guard = unavailable(item, row);
            let (local, revision) = if baseline == Some(digest(&guard).as_str()) {
                if newer {
                    return Err(cloud::NEWER_LOCAL.into());
                }
                (guard, row.revision)
            } else {
                let resolved = self.smart_snapshot(&source, seed.clone(), row.id, false)?;
                // A no-op save advances the clock. Only the complete wire bytes
                // can prove that the local content still matches the baseline.
                if newer
                    && !resolved
                        .as_ref()
                        .is_some_and(|(local, _)| baseline == Some(digest(local).as_str()))
                {
                    return Err(cloud::NEWER_LOCAL.into());
                }
                resolved.ok_or(
                    "The old playlist changed. Synchronize before applying the replacement.",
                )?
            };
            (
                Some(cloud::Expected {
                    id: row.id,
                    revision,
                    changed_ms: row.changed_ms,
                }),
                local,
            )
        } else {
            (None, "null".to_owned())
        };
        // Release the read transaction before hashing audio or calling the writer.
        source.commit().map_err(err)?;
        // A previous attempt may have committed the snapshot just before shutdown.
        if current != raw {
            if baseline != Some(digest(&current).as_str())
                && !(expected.is_none() && baseline.is_none())
            {
                return Err("The local smart playlist changed. Synchronize again.".into());
            }
            let (seed, draft, source_key) = if raw == "null" {
                (
                    target.ok_or("Smart playlist no longer available")?.0,
                    None,
                    None,
                )
            } else {
                let list = decode(item, raw)?;
                let seed = list.smart.clone();
                let (draft, source_key) = self.resolve_smart(db, list, cancel)?;
                (seed, Some(draft), source_key)
            };
            cancel.check()?;
            store.install_smart_playlist(cloud::Write {
                owner: self.smart_owner()?,
                seed,
                changed_ms,
                expected,
                source_key,
                draft,
            })?;
        }
        let tx = self.db.unchecked_transaction().map_err(err)?;
        if tx
            .execute(
                "UPDATE sync_queue SET incoming=NULL,fingerprint=?1 WHERE scope=?2 AND account=?3
             AND kind='playlists' AND item=?4 AND revision=?5 AND incoming=?6",
                params![digest(raw), self.scope, account, item, revision, raw],
            )
            .map_err(err)?
            != 1
        {
            return Err("Playlist saved. Synchronize again to refresh pending changes.".into());
        }
        tx.execute(
            if raw == "null" {
                "DELETE FROM playlist_names WHERE scope=? AND account=? AND item=?"
            } else {
                "INSERT OR IGNORE INTO playlist_names VALUES(?,?,?)"
            },
            params![self.scope, account, item],
        )
        .map_err(err)?;
        tx.commit().map_err(err)?;
        Ok(true)
    }
}
