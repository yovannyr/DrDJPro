//! Resolve a full playlist on the worker before changing the active library.
use super::*;
use std::collections::HashSet;

const LIMIT: usize = crate::crate_order::MAX_ENTRIES;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Part<T> {
    part: T,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Index {
    name: String,
    total: usize,
    pages: Vec<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Head {
    Whole(Playlist),
    Paged(Index),
}

fn hashes(keys: &[String]) -> bool {
    let mut seen = HashSet::with_capacity(keys.len());
    keys.iter().all(|key| {
        key.len() == 64
            && key
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            && seen.insert(key)
    })
}

// The NUL separator cannot occur in a valid playlist name. The manifest is the
// sole mutable document, so a partially uploaded new order cannot mix versions.
fn part_key(raw: &str) -> String {
    digest(&format!("drdj-part\0{raw}"))
}

pub(super) fn document(
    backend: &Backend,
    playlist: Playlist,
    enqueue: Option<i64>,
) -> Result<String, String> {
    let total = playlist.tracks.len();
    if total <= LIMIT {
        return encode(&playlist);
    }
    if total > crate::library::MAX_TRACKS || playlist.query.is_some() {
        return Err("Invalid ordered cloud playlist".into());
    }
    let mut pages = Vec::with_capacity(total.div_ceil(LIMIT));
    for part in playlist.tracks.chunks(LIMIT) {
        let payload = encode(&Part { part })?;
        let item = part_key(&payload);
        if let Some(stamp) = enqueue {
            backend.observe_document(
                "playlists",
                &item,
                payload,
                LocalSource::default(),
                Some(stamp),
            )?;
        }
        pages.push(item);
    }
    encode(&Index {
        name: playlist.name,
        total,
        pages,
    })
}

fn decode_part(item: &str, raw: &str) -> Result<Vec<String>, String> {
    let page: Part<Vec<String>> = parse(raw)?;
    if page.part.is_empty()
        || page.part.len() > LIMIT
        || !hashes(&page.part)
        || part_key(raw) != item
        || encode(&page)? != raw
    {
        return Err("Invalid cloud playlist page".into());
    }
    Ok(page.part)
}

pub(crate) fn is_page(item: &str, raw: &str) -> Result<bool, String> {
    if !raw.starts_with("{\"part\":[") {
        return Ok(false);
    }
    decode_part(item, raw)?;
    Ok(true)
}

fn validated(item: &str, raw: &str) -> Result<Head, String> {
    let head: Head = parse(raw)?;
    let (name, query) = match &head {
        Head::Whole(list) => {
            if list.tracks.len() > LIMIT
                || !hashes(&list.tracks)
                || (list.query.is_some() && !list.tracks.is_empty())
            {
                return Err("Invalid cloud playlist contents".into());
            }
            (&list.name, list.query.as_deref())
        }
        Head::Paged(index) => {
            if index.total <= LIMIT
                || index.total > crate::library::MAX_TRACKS
                || index.pages.len() != index.total.div_ceil(LIMIT)
                || !hashes(&index.pages)
            {
                return Err("Invalid cloud playlist index".into());
            }
            (&index.name, None)
        }
    };
    if digest(&crate::crates::name_key(name)) != item {
        return Err("Invalid cloud playlist identity".into());
    }
    let mut catalog = crate::crates::CrateCatalog::default();
    if let Some(q) = query {
        catalog.create_smart(name, q)?;
    } else {
        catalog.create(name)?;
    }
    Ok(head)
}

pub(super) fn summary(item: &str, raw: &str) -> Result<(String, usize), String> {
    if smart::is_smart(raw) {
        return smart::summary(item, raw);
    }
    Ok(match validated(item, raw)? {
        Head::Whole(list) => (list.name, list.tracks.len()),
        Head::Paged(index) => (index.name, index.total),
    })
}

fn resolve(
    backend: &Backend,
    item: &str,
    raw: &str,
    cancel: &Cancellation,
) -> Result<Playlist, String> {
    let index = match validated(item, raw)? {
        Head::Whole(list) => return Ok(list),
        Head::Paged(index) => index,
    };
    let account = backend.account()?;
    let mut get = backend
        .db
        .prepare("SELECT payload FROM playlist_parts WHERE scope=? AND account=? AND item=?")
        .map_err(err)?;
    let mut tracks = Vec::with_capacity(index.total);
    for key in index.pages {
        cancel.check()?;
        let raw: String = get
            .query_row(params![backend.scope, account, key], |r| r.get(0))
            .optional()
            .map_err(err)?
            .ok_or("The playlist is incomplete. Sync again to download the remaining pages.")?;
        let page = decode_part(&key, &raw)?;
        if page.len() != LIMIT.min(index.total - tracks.len()) {
            return Err("Playlist page size does not match its index".into());
        }
        tracks.extend(page);
    }
    if !hashes(&tracks) {
        return Err("A recording appears in multiple playlist pages".into());
    }
    Ok(Playlist {
        name: index.name,
        tracks,
        query: None,
    })
}

pub(crate) enum Change {
    Remove(i32),
    Replace {
        target: Option<i32>,
        name: String,
        query: Option<String>,
        ids: Vec<i32>,
    },
}

impl Change {
    pub(super) fn apply(self, library: &mut Library) -> Result<(), String> {
        match self {
            Self::Remove(id) => library.delete_crate(id),
            Self::Replace {
                target,
                name,
                query,
                ids,
            } => library.apply_synced_crate(target, &name, query.as_deref(), ids),
        }
    }
}

const ORDERED_MEMBERS: &str = "SELECT m.track_id FROM crate_tracks m LEFT JOIN crate_set_order o
     ON m.crate_id=o.crate_id AND m.track_id=o.track_id WHERE m.crate_id=?
     ORDER BY o.position IS NULL,o.position,m.track_id LIMIT ?";

// A pending deletion needs a local comparison, not portable audio identifiers.
// The prefix distinguishes this guard from any SHA-256 of a wire document.
fn removal_guard(db: &Connection, id: i32) -> Result<String, String> {
    let (name, query): (String, Option<String>) = db
        .query_row(
            "SELECT name,smart_query FROM crates WHERE id=?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(err)?;
    let mut hash = Sha256::new();
    hash.update(encode(&(id, name, query))?.as_bytes());
    hash.update([0]);
    let mut members = db.prepare(ORDERED_MEMBERS).map_err(err)?;
    let ids = members
        .query_map(params![id, -1], |r| r.get::<_, i32>(0))
        .map_err(err)?;
    for member in ids {
        hash.update(member.map_err(err)?.to_be_bytes());
    }
    Ok(format!("local:{:x}", hash.finalize()))
}

/// During capture, use this scan's temporary matches. During import, use the
/// persisted matches from the last capture to compare against the same baseline.
pub(super) fn read(
    db: &Connection,
    cache: &Connection,
    id: i32,
    scope: Option<&str>,
) -> Result<Option<Playlist>, String> {
    let mut list = db
        .query_row(
            "SELECT name,smart_query FROM crates WHERE id=?",
            [id],
            |r| {
                Ok(Playlist {
                    name: r.get(0)?,
                    query: r.get(1)?,
                    tracks: Vec::new(),
                })
            },
        )
        .map_err(err)?;
    if list.query.is_some() {
        return Ok(Some(list));
    }
    let mut members = db.prepare(ORDERED_MEMBERS).map_err(err)?;
    let limit = crate::library::MAX_TRACKS;
    let rows = members
        .query_map(params![id, limit as i64 + 1], |r| r.get::<_, i32>(0))
        .map_err(err)?;
    let mut key = cache
        .prepare(if scope.is_some() {
            "SELECT item FROM sync_files WHERE id=?1 AND scope=?2"
        } else {
            "SELECT item FROM matched WHERE id=?1 AND ?2 IS NULL"
        })
        .map_err(err)?;
    for row in rows {
        if list.tracks.len() == limit {
            return Ok(None);
        }
        let hash: Option<String> = key
            .query_row(params![row.map_err(err)?, scope], |r| r.get(0))
            .optional()
            .map_err(err)?;
        let Some(hash) = hash else { return Ok(None) };
        list.tracks.push(hash);
    }
    // Two local files with equal bytes cannot be distinguished by the remote ID.
    let unique: HashSet<_> = list.tracks.iter().collect();
    if unique.len() != list.tracks.len() {
        return Ok(None);
    }
    Ok(Some(list))
}

impl Backend {
    pub(super) fn capture_playlist_removal(
        &self,
        db: &Connection,
        id: i32,
        item: &str,
    ) -> Result<bool, String> {
        let account = self.account()?;
        let Some(previous) = self
            .db
            .prepare(
                "SELECT coalesce(fingerprint,'') FROM sync_queue
             WHERE scope=? AND account=? AND kind='playlists' AND item=? AND incoming='null'",
            )
            .map_err(err)?
            .query_row(params![self.scope, account, item], |r| {
                r.get::<_, String>(0)
            })
            .optional()
            .map_err(err)?
        else {
            return Ok(false);
        };
        let guard = removal_guard(db, id)?;
        if previous == guard {
            return Ok(true);
        }
        // Convert a still-current wire baseline without inventing a conflict.
        // Never enqueue playlist pages while a remote deletion is pending.
        if !previous.starts_with("local:") {
            if let Some(list) = read(db, &self.db, id, None)? {
                if previous == digest(&document(self, list, None)?) {
                    self.db
                        .execute(
                            "UPDATE sync_queue SET fingerprint=?4 WHERE scope=?1 AND account=?2
                         AND kind='playlists' AND item=?3 AND incoming='null'",
                            params![self.scope, account, item, guard],
                        )
                        .map_err(err)?;
                    return Ok(true);
                }
            }
        }
        self.refresh_removal("playlists", item, &guard)?;
        Ok(true)
    }

    /// Resolve exactly one recording, reusing cached digests only for unchanged files.
    pub(super) fn playlist_recording(
        &self,
        db: &Connection,
        key: &str,
        cancel: &Cancellation,
    ) -> Result<(i32, PathBuf), String> {
        cancel.check()?;
        let id: i32 = self
            .db
            .prepare("SELECT min(id) FROM sync_files WHERE scope=? AND item=? HAVING count(*)=1")
            .map_err(err)?
            .query_row(params![self.scope, key], |r| r.get(0))
            .optional()
            .map_err(err)?
            .ok_or("Recording missing or ambiguous. Import it and sync again.")?;
        let path: String = db
            .prepare("SELECT path FROM tracks WHERE id=?")
            .map_err(err)?
            .query_row([id], |r| r.get(0))
            .map_err(err)?;
        if self.key_for_file(id, Path::new(&path), cancel)?.0 != key {
            return Err("Playlist recording changed. Synchronize again.".into());
        }
        Ok((id, path.into()))
    }

    pub(super) fn prepare_playlist(
        &self,
        db: &Connection,
        item: &str,
        raw: &str,
        baseline: Option<&str>,
        cancel: &Cancellation,
    ) -> Result<Change, String> {
        cancel.check()?;
        let target = {
            let mut names = db.prepare("SELECT id,name_key FROM crates").map_err(err)?;
            let mut rows = names.query([]).map_err(err)?;
            let mut found = None;
            while let Some(row) = rows.next().map_err(err)? {
                let name: String = row.get(1).map_err(err)?;
                if digest(&name) == item {
                    found = Some(row.get::<_, i32>(0).map_err(err)?);
                    break;
                }
            }
            found
        };
        if let Some(id) = target {
            if raw == "null" && baseline.is_some_and(|s| s.starts_with("local:")) {
                if baseline != Some(removal_guard(db, id)?.as_str()) {
                    return Err("The local playlist changed. Sync again before applying.".into());
                }
                return Ok(Change::Remove(id));
            }
            let current = read(db, &self.db, id, Some(&self.scope))?
                .ok_or("Cannot resolve all local playlist tracks. Sync again.")?;
            if baseline != Some(digest(&document(self, current, None)?).as_str()) {
                return Err("The local playlist changed. Sync again before applying.".into());
            }
            if raw == "null" {
                return Ok(Change::Remove(id));
            }
        } else if raw == "null" || baseline.is_some_and(|b| b != digest("null")) {
            return Err("The playlist was removed or renamed locally. Sync again.".into());
        }
        let list = resolve(self, item, raw, cancel)?;
        let mut ids = Vec::with_capacity(list.tracks.len());
        for key in list.tracks {
            // Leave the entire document pending if even a single match is absent.
            ids.push(self.playlist_recording(db, &key, cancel)?.0);
        }
        Ok(Change::Replace {
            target,
            name: list.name,
            query: list.query,
            ids,
        })
    }
}
