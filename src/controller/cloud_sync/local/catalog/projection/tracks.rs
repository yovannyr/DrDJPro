use super::*;
use crate::track_metadata::RemoteInfo;

impl Tags {
    pub(super) fn apply(
        self,
        library: &mut Library,
        id: Option<i32>,
        path: PathBuf,
    ) -> Result<(), String> {
        let info = RemoteInfo {
            path: self.path,
            bpm: self.bpm,
            detected_key: self.detected_key,
            duration_ms: self.duration_ms,
            added_ms: self.added_ms,
        };
        library.apply_cloud_track(
            id,
            path,
            info,
            [self.title, self.artist, self.album],
            self.confirmed_key,
        )
    }
}

impl Backend {
    pub(crate) fn new_tracks(&self, cancel: &Cancellation) -> Result<Update, String> {
        if self.categories()? & LIBRARY == 0 {
            return Err("Enable library sync first".into());
        }
        let mut query = self.db.prepare(
            "SELECT item,incoming FROM sync_queue q WHERE scope=? AND account=? AND kind='library'
             AND incoming IS NOT NULL AND incoming<>'null' AND fingerprint IS NULL AND pending IS NULL
             AND NOT EXISTS(SELECT 1 FROM sync_files f WHERE f.scope=q.scope AND f.item=q.item)
             ORDER BY revision LIMIT 128").map_err(err)?;
        let mut rows = query
            .query(params![self.scope, self.account()?])
            .map_err(err)?;
        let mut tracks = Vec::new();
        let mut bytes = 0;
        while let Some(row) = rows.next().map_err(err)? {
            cancel.check()?;
            let item: String = row.get(0).map_err(err)?;
            let raw: String = row.get(1).map_err(err)?;
            bytes += raw.len();
            if bytes > 1_048_576 {
                break;
            }
            validate("library", &item, &raw)?;
            let tags: Tags = parse(&raw)?;
            tracks.push((self.placeholder(&item, &tags.path)?, tags));
        }
        if tracks.is_empty() {
            return Err("No new library recordings to add".into());
        }
        Ok(Update::Add(tracks))
    }

    pub(super) fn owner_key(&self) -> Result<String, String> {
        Ok(digest(&format!("{}:{}", self.scope, self.account()?)))
    }

    fn remote_root(&self) -> Result<PathBuf, String> {
        Ok(self
            .library
            .parent()
            .ok_or("Missing library folder")?
            .join(".drdj-remote")
            .join(self.owner_key()?))
    }

    // No directory is created. Relocate binds this unavailable row to a local recording.
    pub(super) fn placeholder(&self, item: &str, source: &str) -> Result<PathBuf, String> {
        if item.len() != 64 || !item.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("Invalid recording identity".into());
        }
        let source = Path::new(source);
        let extension = source
            .extension()
            .and_then(|s| s.to_str())
            .filter(|s| {
                s.bytes().all(|c| c.is_ascii_alphanumeric())
                    && crate::audio_formats::supported(source)
            })
            .unwrap_or("wav");
        Ok(self.remote_root()?.join(format!("{item}.{extension}")))
    }

    pub(in crate::controller::cloud_sync::local::catalog) fn remote_key(
        &self,
        path: &Path,
    ) -> Option<String> {
        if path.parent()? != self.remote_root().ok()?.as_path() {
            return None;
        }
        let key = path.file_stem()?.to_str()?;
        (key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit())).then(|| key.to_owned())
    }

    pub(super) fn removal_label(&self, kind: &str, item: &str) -> Result<String, String> {
        if kind == "playlists" {
            let db = Connection::open_with_flags(
                &self.library,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )
            .map_err(err)?;
            if let Some((_, row)) = self.smart_target(&db, item)? {
                return Ok(format!("Remove smart playlist · {}", row.name));
            }
            let mut query = db
                .prepare("SELECT name,name_key FROM crates")
                .map_err(err)?;
            let mut rows = query.query([]).map_err(err)?;
            while let Some(row) = rows.next().map_err(err)? {
                if digest(&row.get::<_, String>(1).map_err(err)?) == item {
                    return Ok(format!(
                        "Remove playlist · {}",
                        row.get::<_, String>(0).map_err(err)?
                    ));
                }
            }
            return Ok("Playlist removed on another device".into());
        }
        let id = self
            .db
            .query_row(
                "SELECT min(id) FROM sync_files WHERE scope=? AND item=? HAVING count(*)=1",
                params![self.scope, item],
                |r| r.get::<_, i32>(0),
            )
            .optional()
            .map_err(err)?;
        let name = id
            .and_then(|id| self.local_title(id))
            .unwrap_or_else(|| item.chars().take(12).collect());
        Ok(format!(
            "Remove from library · {name} · audio file retained"
        ))
    }

    pub(crate) fn prepare_removal(&self, id: i32, cancel: &Cancellation) -> Result<Update, String> {
        if self.categories()? & LIBRARY == 0 {
            return Err("Enable library sync first".into());
        }
        let item: String = self.db.query_row(
            "SELECT f.item FROM sync_files f JOIN sync_queue q ON q.item=f.item AND q.scope=f.scope
             WHERE f.scope=? AND f.id=? AND q.account=? AND q.kind='library' AND q.incoming IS NULL",
            params![self.scope,id,self.account()?], |r|r.get(0)).optional().map_err(err)?
            .ok_or("Sync this track and resolve pending changes first")?;
        let source =
            Connection::open_with_flags(&self.library, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                .map_err(err)?;
        let (matched, path, _) = self.local_file(&source, &item, cancel)?;
        if matched != id {
            return Err("Library track changed. Synchronize again.".into());
        }
        Ok(Update::Remove(
            id,
            path,
            Some(format!("sync_removed_{}_{item}", self.owner_key()?)),
        ))
    }

    pub(in crate::controller::cloud_sync::local::catalog) fn capture_removals(
        &self,
        source: &Connection,
        cancel: &Cancellation,
    ) -> Result<(), String> {
        let owner = self.owner_key()?;
        let prefix = format!("sync_removed_{owner}_");
        let account = self.account()?;
        let mut query = source
            .prepare("SELECT key,value FROM library_meta WHERE key GLOB ?")
            .map_err(err)?;
        let mut rows = query.query([format!("{prefix}*")]).map_err(err)?;
        let tx = self.db.unchecked_transaction().map_err(err)?;
        while let Some(row) = rows.next().map_err(err)? {
            cancel.check()?;
            let key: String = row.get(0).map_err(err)?;
            let stamp: String = row.get(1).map_err(err)?;
            let Some(item) = key.strip_prefix(&prefix) else {
                continue;
            };
            if item.len() != 64 || !item.bytes().all(|b| b.is_ascii_hexdigit()) {
                continue;
            }
            let changed = tx
                .execute(
                    "INSERT INTO sync_removals VALUES(?1,?2,?3,?4)
                ON CONFLICT(scope,account,item) DO UPDATE SET stamp=excluded.stamp
                WHERE stamp<>excluded.stamp",
                    params![self.scope, account, item, stamp],
                )
                .map_err(err)?;
            if changed > 0 {
                self.observe_document(
                    "library",
                    item,
                    "null".into(),
                    LocalSource::default(),
                    stamp.parse().ok(),
                )?;
            }
        }
        // A missing recording can lose its cached hash without leaving the
        // library. Only the marker committed with the exact removal proves it.
        let mut pending = tx
            .prepare(
                "SELECT item,revision FROM sync_queue
             WHERE scope=? AND account=? AND kind='library' AND incoming='null'",
            )
            .map_err(err)?;
        let mut receipts = source
            .prepare("SELECT 1 FROM library_meta WHERE key=?")
            .map_err(err)?;
        let mut applied = Vec::new();
        let changes = pending
            .query_map(params![self.scope, account], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
            })
            .map_err(err)?;
        for change in changes {
            cancel.check()?;
            let (item, revision) = change.map_err(err)?;
            if receipts
                .exists([format!("sync_applied_{owner}_{item}_{revision}")])
                .map_err(err)?
            {
                applied.push((item, revision));
            }
        }
        drop(pending);
        for (item, revision) in applied {
            tx.execute(
                "UPDATE sync_queue SET incoming=NULL,fingerprint=?5
                WHERE scope=?1 AND account=?2 AND kind='library' AND item=?3
                  AND revision=?4 AND incoming='null'",
                params![self.scope, account, item, revision, digest("null")],
            )
            .map_err(err)?;
        }
        tx.commit().map_err(err)
    }
}
