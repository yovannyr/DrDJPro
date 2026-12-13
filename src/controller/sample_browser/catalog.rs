//! Profile-local sample references. Only the worker touches SQLite or the filesystem.
use rusqlite::{params, Connection};
use std::{
    collections::{BTreeMap, VecDeque},
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const RECENT: usize = 128;
const MAX_FAVORITES: usize = 2048;
const MAX_TAGS: usize = 4096;
const QUEUE: usize = 256;
const UNAVAILABLE: &str = "Sample catalog unavailable";
const BUSY: &str = "Sample catalog busy";
const LOAD_ERROR: &str = "Cannot load sample catalog";
const SAVE_ERROR: &str = "Cannot save sample catalog";

#[derive(Clone, Default)]
struct Tag {
    favorite: bool,
    category: String,
}

impl Tag {
    fn empty(&self) -> bool {
        !self.favorite && self.category.is_empty()
    }
}

#[derive(Default)]
struct Entries {
    tags: BTreeMap<PathBuf, Tag>,
    recent: VecDeque<PathBuf>,
}

fn remember(recent: &mut VecDeque<PathBuf>, path: PathBuf) {
    recent.retain(|entry| entry != &path);
    recent.push_front(path);
    recent.truncate(RECENT);
}

fn valid_path(path: &Path) -> bool {
    path.is_absolute()
        && path.file_name().is_some()
        && path
            .to_str()
            .is_some_and(|s| s.len() <= 4096 && !s.contains('\0'))
}

fn valid_category(value: &str) -> bool {
    value.chars().count() <= 64 && !value.chars().any(char::is_control)
}

#[derive(Default)]
pub(in crate::controller) struct Catalog {
    entries: Entries,
    worker: Option<Worker>,
    generation: u64,
    persistent: bool,
    loading: bool,
    failed: bool,
    changed: bool,
    error: Option<String>,
}

impl Catalog {
    /// Opening a profile is ordered behind the preceding profile's pending writes.
    /// A missing database path selects a session-only catalog.
    pub(in crate::controller) fn reset(&mut self, db: Option<PathBuf>) {
        self.generation = self.generation.wrapping_add(1);
        self.entries = Entries::default();
        self.changed = true;
        self.failed = false;
        self.persistent = db.is_some();
        self.loading = self.persistent;
        if self.worker.is_none() && self.persistent {
            self.worker = Worker::start().ok();
        }
        if self.worker.is_some() || self.persistent {
            if let Err(message) = self.send(Command::Open(self.generation, db)) {
                self.failed = self.persistent;
                self.loading = false;
                self.error = Some(message);
            }
        }
    }

    pub(in crate::controller) fn ready(&self) -> bool {
        !self.loading && !self.failed
    }

    pub(in crate::controller) fn poll(&mut self) -> Option<Result<(), String>> {
        if let Some(message) = self.error.take() {
            return Some(Err(message));
        }
        if let Some(worker) = &self.worker {
            match worker.replies.try_recv() {
                Ok((generation, result)) if generation == self.generation => {
                    self.loading = false;
                    match result {
                        Ok(mut entries) => {
                            // A pad may already have fired while this profile was loading.
                            while let Some(path) = self.entries.recent.pop_back() {
                                remember(&mut entries.recent, path);
                            }
                            self.entries = entries;
                            self.changed = true;
                        }
                        Err(message) => {
                            self.failed = true;
                            return Some(Err(message.into()));
                        }
                    }
                }
                Ok((_, Err(SAVE_ERROR))) => return Some(Err(SAVE_ERROR.into())),
                Err(TryRecvError::Disconnected) => {
                    self.worker = None;
                    self.failed = self.persistent;
                    self.loading = false;
                    return Some(Err(UNAVAILABLE.into()));
                }
                _ => {}
            }
        }
        std::mem::take(&mut self.changed).then_some(Ok(()))
    }

    pub(in crate::controller) fn favorite(&self, path: &Path) -> bool {
        self.entries.tags.get(path).is_some_and(|t| t.favorite)
    }

    pub(in crate::controller) fn category(&self, path: &Path) -> Option<&str> {
        let category = &self.entries.tags.get(path)?.category;
        (!category.is_empty()).then_some(category.as_str())
    }

    pub(in crate::controller) fn favorites(&self) -> Vec<PathBuf> {
        self.entries
            .tags
            .iter()
            .filter(|(_, t)| t.favorite)
            .map(|(path, _)| path.clone())
            .collect()
    }

    pub(in crate::controller) fn recent(&self) -> Vec<PathBuf> {
        self.entries.recent.iter().cloned().collect()
    }

    pub(in crate::controller) fn toggle(&mut self, path: &Path) -> Result<(), String> {
        let mut tag = self.entries.tags.get(path).cloned().unwrap_or_default();
        if !tag.favorite
            && self.entries.tags.values().filter(|t| t.favorite).count() >= MAX_FAVORITES
        {
            return Err("Sample favorite limit reached".into());
        }
        tag.favorite = !tag.favorite;
        self.edit(path, tag)
    }

    pub(in crate::controller) fn set_category(
        &mut self,
        path: &Path,
        value: &str,
    ) -> Result<(), String> {
        let category = value.trim();
        if !valid_category(category) {
            return Err("Invalid sample category".into());
        }
        if self.category(path).unwrap_or_default() == category && self.ready() {
            return Ok(());
        }
        self.edit(
            path,
            Tag {
                favorite: self.favorite(path),
                category: category.into(),
            },
        )
    }

    fn edit(&mut self, path: &Path, tag: Tag) -> Result<(), String> {
        if !self.ready() {
            return Err(if self.loading { BUSY } else { UNAVAILABLE }.into());
        }
        if !valid_path(path) {
            return Err("Invalid sample path".into());
        }
        if self.entries.tags.len() >= MAX_TAGS && !self.entries.tags.contains_key(path) {
            return Err("Sample metadata limit reached".into());
        }
        if self.persistent {
            self.send(Command::Edit(path.to_owned(), tag.clone()))?;
        }
        if tag.empty() {
            self.entries.tags.remove(path);
        } else {
            self.entries.tags.insert(path.to_owned(), tag);
        }
        self.changed = true;
        Ok(())
    }

    /// Called by the controller after a successful load or trigger, never by the mixer.
    pub(in crate::controller) fn used(&mut self, path: &Path) {
        if self.failed || self.entries.recent.front().is_some_and(|p| p == path) {
            return;
        }
        if !valid_path(path) {
            self.error = Some("Invalid sample path".into());
            return;
        }
        if self.persistent {
            if let Err(message) = self.send(Command::Used(path.to_owned())) {
                self.error = Some(message);
                return;
            }
        }
        remember(&mut self.entries.recent, path.to_owned());
        self.changed = true;
    }

    fn send(&self, cmd: Command) -> Result<(), String> {
        let worker = self.worker.as_ref().ok_or(UNAVAILABLE)?;
        worker.commands.try_send(cmd).map_err(|error| match error {
            TrySendError::Full(_) => BUSY.into(),
            TrySendError::Disconnected(_) => UNAVAILABLE.into(),
        })
    }
}

enum Command {
    Open(u64, Option<PathBuf>),
    Edit(PathBuf, Tag),
    Used(PathBuf),
}

type Reply = (u64, Result<Entries, &'static str>);

struct Worker {
    commands: SyncSender<Command>,
    replies: Receiver<Reply>,
    handle: JoinHandle<()>,
}

impl Worker {
    fn start() -> std::io::Result<Self> {
        let (commands, rx) = mpsc::sync_channel(QUEUE);
        let (tx, replies) = mpsc::sync_channel(2);
        let handle = thread::Builder::new()
            .name("sample-catalog".into())
            .spawn(move || run(rx, tx))?;
        Ok(Self {
            commands,
            replies,
            handle,
        })
    }
}

impl Drop for Catalog {
    fn drop(&mut self) {
        // Only at controller teardown. Profile changes never wait for the worker.
        if let Some(Worker {
            commands,
            replies,
            handle,
        }) = self.worker.take()
        {
            drop(commands);
            drop(replies);
            let _ = handle.join();
        }
    }
}

fn run(rx: Receiver<Command>, tx: SyncSender<Reply>) {
    let mut store = None;
    let mut generation = 0;
    let mut next = None;
    while let Some(cmd) = next.take().or_else(|| rx.recv().ok()) {
        match cmd {
            Command::Open(id, db) => {
                generation = id;
                store = None;
                let Some(db) = db else { continue };
                match open(&db) {
                    Ok((conn, entries)) => {
                        store = Some((conn, entries.recent.clone()));
                        let _ = tx.send((id, Ok(entries)));
                    }
                    Err(_) => {
                        let _ = tx.send((id, Err(LOAD_ERROR)));
                    }
                }
            }
            first => {
                let Some((conn, recent)) = &mut store else {
                    continue;
                };
                let mut tags = BTreeMap::new();
                let mut touched = false;
                let deadline = Instant::now() + Duration::from_millis(100);
                let mut change = first;
                for index in 0..QUEUE {
                    match change {
                        Command::Open(..) => {
                            next = Some(change);
                            break;
                        }
                        Command::Edit(path, tag) => {
                            tags.insert(path, tag);
                        }
                        Command::Used(path) => {
                            remember(recent, path);
                            touched = true;
                        }
                    }
                    let timeout = deadline.saturating_duration_since(Instant::now());
                    if timeout.is_zero() || index + 1 == QUEUE {
                        break;
                    }
                    let Ok(cmd) = rx.recv_timeout(timeout) else {
                        break;
                    };
                    change = cmd;
                }
                if persist(conn, &tags, touched.then_some(&*recent)).is_err() {
                    store = None;
                    let _ = tx.send((generation, Err(SAVE_ERROR)));
                }
            }
        }
    }
}

fn open(db: &Path) -> rusqlite::Result<(Connection, Entries)> {
    if !db.is_absolute() {
        return Err(rusqlite::Error::InvalidPath(db.to_owned()));
    }
    if let Some(parent) = db.parent() {
        std::fs::create_dir_all(parent).map_err(|_| rusqlite::Error::InvalidPath(db.to_owned()))?;
    }
    let conn = Connection::open(db)?;
    conn.busy_timeout(Duration::from_millis(500))?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS tags (
             path TEXT PRIMARY KEY, category TEXT NOT NULL, favorite INTEGER NOT NULL
         );
         CREATE TABLE IF NOT EXISTS recent (
             position INTEGER PRIMARY KEY, path TEXT UNIQUE NOT NULL
         );",
    )?;
    let mut entries = Entries::default();
    let mut favorites = 0;
    {
        let mut stmt = conn.prepare("SELECT path, category, favorite FROM tags LIMIT ?1")?;
        let mut rows = stmt.query([MAX_TAGS + 1])?;
        while let Some(row) = rows.next()? {
            let path = PathBuf::from(row.get::<_, String>(0)?);
            let tag = Tag {
                category: row.get(1)?,
                favorite: row.get(2)?,
            };
            favorites += usize::from(tag.favorite);
            if !valid_path(&path)
                || !valid_category(&tag.category)
                || entries.tags.len() >= MAX_TAGS
                || favorites > MAX_FAVORITES
            {
                return Err(rusqlite::Error::InvalidQuery);
            }
            entries.tags.insert(path, tag);
        }
    }
    {
        let mut stmt = conn.prepare("SELECT path FROM recent ORDER BY position LIMIT ?1")?;
        let mut rows = stmt.query([RECENT])?;
        while let Some(row) = rows.next()? {
            let path = PathBuf::from(row.get::<_, String>(0)?);
            if !valid_path(&path) {
                return Err(rusqlite::Error::InvalidQuery);
            }
            entries.recent.push_back(path);
        }
    }
    Ok((conn, entries))
}

fn persist(
    conn: &mut Connection,
    tags: &BTreeMap<PathBuf, Tag>,
    recent: Option<&VecDeque<PathBuf>>,
) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    if !tags.is_empty() {
        let mut upsert = tx.prepare(
            "INSERT INTO tags (path, category, favorite) VALUES (?1, ?2, ?3)
             ON CONFLICT(path) DO UPDATE SET
                 category = excluded.category, favorite = excluded.favorite",
        )?;
        let mut delete = tx.prepare("DELETE FROM tags WHERE path = ?1")?;
        for (path, tag) in tags {
            let p = path.to_str().ok_or(rusqlite::Error::InvalidQuery)?;
            if tag.empty() {
                delete.execute([p])?;
            } else {
                upsert.execute(params![p, tag.category, tag.favorite])?;
            }
        }
    }
    if let Some(recent) = recent {
        tx.execute("DELETE FROM recent", [])?;
        let mut insert = tx.prepare("INSERT INTO recent (position, path) VALUES (?1, ?2)")?;
        for (index, path) in recent.iter().enumerate() {
            let p = path.to_str().ok_or(rusqlite::Error::InvalidQuery)?;
            insert.execute(params![index, p])?;
        }
    }
    tx.commit()
}
