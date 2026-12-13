pub(super) mod catalog;
use super::provider::{uuid, Provider, Tokens};
use crate::playback::mixer_routing::Session;
use drdjpro_ui_spike::providers::credentials::Vault;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use sha2::{Digest, Sha256};
use std::{path::Path, time::Duration};
use zeroize::Zeroizing;

pub(super) struct Backend {
    library: std::path::PathBuf,
    pub provider: Provider,
    db: Connection,
    scope: String,
    vault: Vault,
    pub device: String,
    pub account: Option<String>,
}
pub(super) struct State {
    pub mask: i32,
    pub outgoing: i32,
    pub downloads: i32,
    pub preview: Option<catalog::Preview>,
    pub account: Option<String>,
    pub device: String,
    pub interval: i32,
    pub sync_after_edit: bool,
    pub last: i64,
    pub queued: bool,
    pub incoming: Option<Session>,
    pub baseline: Option<Session>,
}
fn err(e: impl ToString) -> String {
    e.to_string()
}
fn key(origin: &str, account: &str) -> String {
    format!(
        "supabase.sync.{:x}",
        Sha256::digest(format!("{origin}/{account}").as_bytes())
    )
}
fn current_device(base: &Path) -> Result<String, String> {
    let mut random = [0u8; 16];
    getrandom::fill(&mut random).map_err(err)?;
    random[6] = random[6] & 15 | 64;
    random[8] = random[8] & 63 | 128;
    let hex = random
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let id = format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    );
    let db = Connection::open(base.join("cloud-device.sqlite3")).map_err(err)?;
    db.busy_timeout(Duration::from_secs(3)).map_err(err)?;
    db.execute_batch("CREATE TABLE IF NOT EXISTS device(singleton INTEGER PRIMARY KEY CHECK(singleton=1),id TEXT NOT NULL)").map_err(err)?;
    db.execute("INSERT OR IGNORE INTO device VALUES(1,?1)", [id])
        .map_err(err)?;
    let id: String = db
        .query_row("SELECT id FROM device WHERE singleton=1", [], |row| {
            row.get(0)
        })
        .map_err(err)?;
    uuid(&id)
        .then_some(id)
        .ok_or("Invalid stored sync device identity".into())
}
impl Backend {
    pub fn open(library: &Path) -> Result<Self, String> {
        let provider = Provider::new()?;
        let base = dirs::data_local_dir()
            .ok_or("Application data directory unavailable")?
            .join("DrDJPro");
        std::fs::create_dir_all(&base).map_err(err)?;
        let device = current_device(&base)?;
        let db = Connection::open(crate::library_store::side_path(library, ".cloud.sqlite3"))
            .map_err(err)?;
        db.busy_timeout(Duration::from_secs(3)).map_err(err)?;
        catalog::schema(&db)?;
        db.execute_batch("CREATE TABLE IF NOT EXISTS accounts(origin TEXT NOT NULL,account TEXT NOT NULL,
            active INTEGER NOT NULL DEFAULT 0, interval_min INTEGER NOT NULL DEFAULT 0,
            baseline TEXT NOT NULL,queued TEXT,changed_ms INTEGER NOT NULL DEFAULT 0,
            incoming TEXT,last_sync_ms INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(origin,account));
            CREATE UNIQUE INDEX IF NOT EXISTS active_scope ON accounts(origin) WHERE active=1;
            CREATE TABLE IF NOT EXISTS device_confirmations(origin TEXT NOT NULL,account TEXT NOT NULL,device TEXT NOT NULL,last_ms INTEGER NOT NULL,PRIMARY KEY(origin,account,device));").map_err(err)?;
        let account = db
            .query_row(
                "SELECT account FROM accounts WHERE origin=? AND active=1",
                [&provider.origin],
                |r| r.get(0),
            )
            .optional()
            .map_err(err)?;
        let vault = Vault::open(base.join("cloud-credentials.sqlite3"))?;
        let canonical = library.canonicalize().map_err(err)?;
        let scope = format!(
            "{}:{:x}",
            provider.origin,
            Sha256::digest(canonical.as_os_str().as_encoded_bytes())
        );
        let b = Self {
            library: canonical,
            provider,
            db,
            scope,
            vault,
            device,
            account,
        };
        if b.account.is_some() {
            let db =
                Connection::open_with_flags(library, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                    .map_err(err)?;
            // Both the committed mixer and its edit stamp are written in one library transaction.
            let snapshot: Option<(String, i64)> = db
                .query_row(
                    "SELECT m.value,CAST(t.value AS INTEGER)
                FROM library_meta m JOIN library_meta t ON t.key='mixer_edit_ms'
                WHERE m.key='mixer_v1' AND length(CAST(m.value AS BLOB))<=16384",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()
                .map_err(err)?;
            if let Some((raw, stamp)) = snapshot {
                let stored: i64 =
                    b.db.query_row(
                        "SELECT changed_ms FROM accounts WHERE origin=? AND account=?",
                        params![b.provider.origin, b.account()?],
                        |r| r.get(0),
                    )
                    .map_err(err)?;
                if stamp > stored && b.categories()? & catalog::MIXER != 0 {
                    b.capture(Self::decode(&raw)?, false, stamp)?;
                }
            }
        }
        Ok(b)
    }
    pub fn persistent_credentials(&self) -> bool {
        self.vault.is_persistent()
    }
    fn local_title(&self, id: i32) -> Option<String> {
        let db =
            Connection::open_with_flags(&self.library, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                .ok()?;
        db.query_row("SELECT coalesce(nullif(m.title,''),t.path) FROM tracks t LEFT JOIN track_metadata m ON m.track_id=t.id WHERE t.id=?",
            [id],|r|r.get(0)).ok()
    }
    fn account(&self) -> Result<&str, String> {
        self.account
            .as_deref()
            .ok_or("Sign in to sync mixer settings".into())
    }
    fn store_tokens(&self, id: &str, tokens: &Tokens) -> Result<(), String> {
        let data = Zeroizing::new(serde_json::to_vec(tokens).map_err(err)?);
        self.vault.store(&key(&self.scope, id), &data)
    }
    pub fn login(&mut self, email: &str, code: &str, baseline: Session) -> Result<(), String> {
        let tokens = self.provider.confirm(email, code)?;
        let id = self.provider.user(&tokens)?;
        self.store_tokens(&id, &tokens)?;
        let baseline = serde_json::to_string(&baseline).map_err(err)?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(err)?;
        tx.execute(
            "UPDATE accounts SET active=0 WHERE origin=?",
            [&self.provider.origin],
        )
        .map_err(err)?;
        // Never attach existing mixer contents to a different account automatically.
        tx.execute(
            "INSERT INTO accounts(origin,account,active,baseline) VALUES(?1,?2,1,?3)
            ON CONFLICT(origin,account) DO UPDATE SET active=1,baseline=excluded.baseline",
            params![self.provider.origin, id, baseline],
        )
        .map_err(err)?;
        tx.commit().map_err(err)?;
        self.account = Some(id);
        Ok(())
    }
    pub fn logout(&mut self) -> Result<(), String> {
        let id = self.account()?.to_owned();
        self.set_sync_after_edit(false)?;
        self.db
            .execute(
                "UPDATE accounts SET active=0,interval_min=0 WHERE origin=? AND account=?",
                params![self.provider.origin, id],
            )
            .map_err(err)?;
        self.account = None;
        self.vault.delete(&key(&self.scope, &id))
    }
    pub fn interval(&self, mins: i32) -> Result<(), String> {
        if !matches!(mins, 0 | 5 | 15 | 60) {
            return Err("Unsupported sync interval".into());
        }
        if mins == 0 {
            self.set_sync_after_edit(false)?;
        }
        self.db
            .execute(
                "UPDATE accounts SET interval_min=?3 WHERE origin=?1 AND account=?2",
                params![self.provider.origin, self.account()?, mins],
            )
            .map_err(err)?;
        Ok(())
    }
    /// Local opt-in, scoped to this library and account. A stored preference never
    /// enables periodic sync, signs in or changes which categories may be sent.
    pub fn set_sync_after_edit(&self, enabled: bool) -> Result<(), String> {
        let account = self.account()?;
        if enabled {
            if self.categories()? & (catalog::LIBRARY | catalog::GRIDS) == 0 {
                return Err("Select a sync category".into());
            }
            self.db
                .execute(
                    "INSERT OR IGNORE INTO sync_after_edit(scope,account)
                 SELECT ?1,?2 FROM accounts WHERE origin=?3 AND account=?2
                 AND active=1 AND interval_min IN (5,15,60)",
                    params![self.scope, account, self.provider.origin],
                )
                .map_err(err)?;
            if !self.sync_after_edit()? {
                return Err("Unsupported sync interval".into());
            }
        } else {
            self.db
                .execute(
                    "DELETE FROM sync_after_edit WHERE scope=? AND account=?",
                    params![self.scope, account],
                )
                .map_err(err)?;
        }
        Ok(())
    }

    pub fn sync_after_edit(&self) -> Result<bool, String> {
        self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sync_after_edit e JOIN accounts a ON a.account=e.account
             WHERE e.scope=?1 AND e.account=?2 AND a.origin=?3
             AND a.active=1 AND a.interval_min IN (5,15,60))",
            params![self.scope, self.account()?, self.provider.origin],
            |r| r.get(0),
        ).map_err(err)
    }

    pub fn capture(&self, session: Session, force: bool, source_ms: i64) -> Result<(), String> {
        session.validate()?;
        let json = serde_json::to_string(&session).map_err(err)?;
        if json.len() > 16384 {
            return Err("Settings exceed sync limit".into());
        }
        // Coalesce only edits to this one mixer document. Keep older accounts' outboxes.
        self.db
            .execute(
                "UPDATE accounts SET queued=?3,baseline=?3,changed_ms=max(changed_ms+1,?4)
            WHERE origin=?1 AND account=?2 AND active=1 AND (baseline<>?3 OR ?5)",
                params![
                    self.provider.origin,
                    self.account()?,
                    json,
                    source_ms,
                    force
                ],
            )
            .map_err(err)?;
        Ok(())
    }
    pub fn state(&self, after: i64) -> Result<State, String> {
        let mut state = State {
            mask: 0,
            outgoing: 0,
            downloads: 0,
            preview: None,
            account: self.account.clone(),
            device: self.device.clone(),
            interval: 0,
            sync_after_edit: false,
            last: 0,
            queued: false,
            incoming: None,
            baseline: None,
        };
        if let Some(id) = &self.account {
            state.mask = self.categories()?;
            (state.outgoing, state.downloads) = self.counts(state.mask)?;
            if state.downloads > 0 {
                state.preview = self.preview(state.mask, after)?;
            }
            let (interval,last,queued,incoming,baseline)=self.db.query_row("SELECT interval_min,coalesce((SELECT last_ms FROM device_confirmations WHERE origin=?1 AND account=?2 AND device=?3),0),queued IS NOT NULL,incoming,baseline FROM accounts WHERE origin=?1 AND account=?2",params![self.provider.origin,id,self.device],
                |r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get::<_,Option<String>>(3)?,r.get::<_,String>(4)?))).map_err(err)?;
            state.interval = interval;
            state.sync_after_edit = interval > 0
                && state.mask & (catalog::LIBRARY | catalog::GRIDS) != 0
                && self.sync_after_edit()?;
            state.last = last;
            state.queued = queued;
            state.incoming = incoming.map(|s| Self::decode(&s)).transpose()?;
            state.baseline = Some(Self::decode(&baseline)?);
        }
        Ok(state)
    }
    fn decode(raw: &str) -> Result<Session, String> {
        if raw.len() > 16384 {
            return Err("Sync settings exceed size limit".into());
        }
        let value: Session = serde_json::from_str(raw).map_err(err)?;
        value.validate()?;
        Ok(value)
    }
    fn authenticated(&self, id: &str) -> Result<Tokens, String> {
        let raw = Zeroizing::new(
            self.vault
                .retrieve(&key(&self.scope, id))?
                .ok_or("Sign in again; local changes are retained")?,
        );
        let tokens: Tokens = serde_json::from_slice(&raw).map_err(|_| "Invalid stored session")?;
        let (tokens, user) = match self.provider.user(&tokens) {
            Ok(user) => (tokens, user),
            Err(error) if error.contains("HTTP 401") => {
                let new = self.provider.refresh(&tokens)?;
                let user = self.provider.user(&new)?;
                if user == id {
                    self.store_tokens(id, &new)?;
                }
                (new, user)
            }
            Err(e) => return Err(e),
        };
        if user != id {
            return Err("Authenticated account differs from the sync queue owner".into());
        }
        Ok(tokens)
    }
    pub fn playlist_names(&self, after: Option<&str>) -> Result<Vec<String>, String> {
        let id = self.account()?;
        let tokens = self.authenticated(id)?;
        self.provider.playlist_names(&tokens, id, after)
    }
    pub fn named_set(
        &self,
        name: &str,
        store: crate::library_store::portable::Sets,
        upload: bool,
        cancel: &crate::cancellation::Cancellation,
    ) -> Result<String, String> {
        if name.trim() != name
            || name.is_empty()
            || name.len() > 256
            || name.chars().any(char::is_control)
        {
            return Err("Enter a saved set name (1-256 bytes)".into());
        }
        let id = self.account()?;
        if upload {
            let mut manifest = store.read(name.to_owned())?.manifest;
            manifest.name = name.to_owned();
            for entry in &mut manifest.entries {
                entry.media = None;
            }
            self.publish_manifest(&manifest, cancel)
        } else {
            let tokens = self.authenticated(id)?;
            let manifest = self.provider.playlist(&tokens, id, name, None)?;
            cancel.check()?;
            let preview =
                crate::portable_set::resolve_cloud(manifest, |after| store.files(after), cancel)?;
            let resolved = preview.set.paths.iter().flatten().count();
            cancel.check()?;
            store.save(name.to_owned(), &preview.set)?;
            Ok(format!(
                "Imported {} entries, {} matched local recordings",
                preview.set.paths.len(),
                resolved
            ))
        }
    }
    pub fn publish_manifest(
        &self,
        manifest: &crate::portable_set::Manifest,
        cancel: &crate::cancellation::Cancellation,
    ) -> Result<String, String> {
        let id = self.account()?;
        manifest.validate()?;
        if serde_json::to_vec(manifest).map_err(err)?.len() > crate::portable_set::MAX_CLOUD_JSON {
            return Err("Set exceeds the 16 KB cloud manifest limit".into());
        }
        cancel.check()?;
        let tokens = self.authenticated(id)?;
        cancel.check()?;
        self.provider
            .playlist(&tokens, id, &manifest.name, Some(manifest))?;
        Ok(format!("Published {} entries", manifest.entries.len()))
    }
    pub fn synchronize(
        &self,
        path: &Path,
        cancel: &crate::cancellation::Cancellation,
        mixer_only: bool,
        progress: &super::SyncProgress,
    ) -> Result<String, String> {
        let mask = self.categories()?;
        if mask == 0 || (mixer_only && mask & catalog::MIXER == 0) {
            return Err("Select a sync category".into());
        }
        let mut skipped = 0;
        let mut n = 0;
        progress.committed(0);
        if !mixer_only {
            progress.stage(super::SyncStage::Scanning);
            skipped = self.collect(path, cancel, false)?;
            progress.stage(super::SyncStage::Catalog);
            n = self.sync_catalog(mask, cancel, progress)?;
        }
        cancel.check()?;
        if mask & catalog::MIXER != 0 {
            progress.stage(super::SyncStage::Mixer);
            n += self.sync()?;
            progress.committed(n);
        } else {
            self.db.execute("INSERT INTO device_confirmations(origin,account,device,last_ms) VALUES(?,?,?,?)
                ON CONFLICT(origin,account,device) DO UPDATE SET last_ms=excluded.last_ms",
                params![self.provider.origin,self.account()?,self.device,chrono::Utc::now().timestamp_millis()]).map_err(err)?;
        }
        Ok(format!(
            "Synchronized {n} items · {skipped} missing, duplicate or oversized items skipped"
        ))
    }
    fn sync(&self) -> Result<usize, String> {
        let id = self.account()?;
        let (queued,stamp,baseline):(Option<String>,i64,String)=self.db.query_row("SELECT queued,changed_ms,baseline FROM accounts WHERE origin=? AND account=? AND active=1",params![self.provider.origin,id],
            |r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).map_err(err)?;
        let payload = queued.as_deref().map(Self::decode).transpose()?;
        let tokens = self.authenticated(id)?;
        let remote =
            self.provider
                .exchange(&tokens, id, &self.device, payload.map(|s| (stamp, s)))?;
        let mut incoming = None;
        let mut clock = stamp;
        if let Some(r) = &remote {
            if queued.is_some() && (r.changed_ms, r.device.as_str()) < (stamp, self.device.as_str())
            {
                return Err("Server returned an older revision; local queue retained".into());
            }
            let json = serde_json::to_string(&r.payload).map_err(err)?;
            if r.changed_ms == stamp
                && r.device == self.device
                && queued.as_ref().is_some_and(|q| q != &json)
            {
                return Err("Conflicting update acknowledgement".into());
            }
            if json != baseline {
                incoming = Some(json);
            }
            clock = clock.max(r.changed_ms);
        } else if queued.is_some() {
            return Err("Missing server acknowledgement".into());
        }
        let tx = self.db.unchecked_transaction().map_err(err)?;
        let now = chrono::Utc::now().timestamp_millis();
        let n = tx
            .execute(
                "UPDATE accounts SET queued=NULL,incoming=?5,changed_ms=?4,last_sync_ms=?6
            WHERE origin=?1 AND account=?2 AND active=1 AND changed_ms=?3 AND queued IS ?7",
                params![
                    self.provider.origin,
                    id,
                    stamp,
                    clock,
                    incoming,
                    now,
                    queued
                ],
            )
            .map_err(err)?;
        if n != 1 {
            return Err("Settings changed during sync; retry queued".into());
        }
        tx.execute(
            "INSERT INTO device_confirmations(origin,account,device,last_ms) VALUES(?1,?2,?3,?4)
            ON CONFLICT(origin,account,device) DO UPDATE SET last_ms=excluded.last_ms",
            params![self.provider.origin, id, self.device, now],
        )
        .map_err(err)?;
        tx.commit().map_err(err)?;
        Ok(usize::from(remote.is_some()))
    }
    pub fn applied(&self, session: Session) -> Result<(), String> {
        let raw = serde_json::to_string(&session).map_err(err)?;
        let n=self.db.execute("UPDATE accounts SET baseline=?3,incoming=NULL WHERE origin=?1 AND account=?2 AND active=1 AND incoming=?3 AND queued IS NULL",params![self.provider.origin,self.account()?,raw]).map_err(err)?;
        if n == 0 {
            return Err("Incoming settings changed".into());
        }
        Ok(())
    }
}
