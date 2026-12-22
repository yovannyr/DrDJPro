//! Preset identities are scoped to a user-selected root, never a basename.
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    io::{self, Write},
    path::{Component, Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc, Arc,
    },
    thread,
};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Id {
    pub root: u64,
    pub relative: PathBuf,
}
impl Id {
    pub fn path(&self, roots: &[Root]) -> Option<PathBuf> {
        if !valid_relative(&self.relative) {
            return None;
        }
        roots
            .iter()
            .find(|r| r.id == self.root)
            .map(|r| r.path.join(&self.relative))
    }
}
fn valid_relative(p: &Path) -> bool {
    !p.as_os_str().is_empty()
        && p.components().all(|c| matches!(c, Component::Normal(_)))
        && p.extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("milk"))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Root {
    pub id: u64,
    pub name: String,
    pub path: PathBuf,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Source {
    #[default]
    All,
    Favorites,
    Folder(u64),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum BeatSource {
    #[default]
    Auto,
    A,
    B,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    version: u32,
    next_id: u64,
    pub roots: Vec<Root>,
    pub favorites: BTreeSet<Id>,
    pub source: Source,
    pub seconds: u32,
    pub shuffle: bool,
    pub quantize: bool,
    pub beat: BeatSource,
    pub fade_ms: u32,
    pub soft: bool,
}
impl Default for Profile {
    fn default() -> Self {
        Self {
            version: 1,
            next_id: 1,
            roots: vec![],
            favorites: BTreeSet::new(),
            source: Source::All,
            seconds: 30,
            shuffle: false,
            quantize: false,
            beat: BeatSource::Auto,
            fade_ms: 1000,
            soft: false,
        }
    }
}
impl Profile {
    pub fn add(&mut self, path: PathBuf) -> io::Result<u64> {
        validate_root(&path)?;
        if let Some(r) = self.roots.iter().find(|r| r.path == path) {
            return Ok(r.id);
        }
        let id = self.next_id;
        self.next_id = id
            .checked_add(1)
            .ok_or_else(|| io::Error::other("ID overflow"))?;
        let name = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned();
        self.roots.push(Root { id, name, path });
        Ok(id)
    }
    pub fn relocate(&mut self, id: u64, path: PathBuf) -> io::Result<()> {
        validate_root(&path)?;
        if self.roots.iter().any(|r| r.id != id && r.path == path) {
            return Err(io::Error::other("Duplicate folder"));
        }
        self.roots
            .iter_mut()
            .find(|r| r.id == id)
            .ok_or_else(|| io::Error::other("Unknown folder"))?
            .path = path;
        Ok(())
    }
    /// Return surviving aliases so callers can also migrate history and live IDs.
    pub fn remove(&mut self, root: u64, catalog: &Catalog) -> HashMap<Id, Id> {
        let mut moved = HashMap::new();
        for e in &catalog.entries {
            if e.id.root == root {
                if let Some(alias) = e.aliases.iter().find(|a| {
                    a.root != root
                        && a.path(&self.roots).is_some()
                        && a.path(&self.roots) == a.path(&catalog.roots)
                        && e.id.path(&self.roots) == e.id.path(&catalog.roots)
                }) {
                    moved.insert(e.id.clone(), alias.clone());
                }
            }
        }
        let old = std::mem::take(&mut self.favorites);
        for id in old {
            if id.root != root {
                self.favorites.insert(id);
                continue;
            }
            if let Some(new) = moved.get(&id) {
                self.favorites.insert(new.clone());
                continue;
            }
            if let Some(path) = id.path(&self.roots) {
                if let Some(alias) = self.roots.iter().filter(|r| r.id != root).find_map(|r| {
                    path.strip_prefix(&r.path).ok().map(|p| Id {
                        root: r.id,
                        relative: p.into(),
                    })
                }) {
                    moved.insert(id, alias.clone());
                    self.favorites.insert(alias);
                }
            }
        }
        self.roots.retain(|r| r.id != root);
        if self.source == Source::Folder(root) {
            self.source = Source::All;
        }
        moved
    }
    pub fn reconcile(&mut self, catalog: &Catalog) {
        self.favorites = std::mem::take(&mut self.favorites)
            .into_iter()
            .map(|id| catalog.resolve(&id).cloned().unwrap_or(id))
            .collect();
    }
    pub fn toggle(&mut self, id: Id) {
        if !self.favorites.remove(&id) {
            self.favorites.insert(id);
        }
    }
    fn validate(&self) -> io::Result<()> {
        let mut ids = BTreeSet::new();
        for root in &self.roots {
            validate_root(&root.path)?;
            if root.id == 0
                || root.id >= self.next_id
                || !ids.insert(root.id)
                || root.name.trim().is_empty()
            {
                return Err(io::Error::other("Invalid preset folder"));
            }
        }
        if self.version != 1
            || self.next_id == 0
            || !matches!(self.seconds, 15 | 30 | 60)
            || !matches!(self.fade_ms, 500 | 1000 | 2000)
            || matches!(self.source,Source::Folder(i) if !ids.contains(&i))
            || self
                .favorites
                .iter()
                .any(|id| !ids.contains(&id.root) || !valid_relative(&id.relative))
        {
            return Err(io::Error::other("Invalid visualizer profile"));
        }
        Ok(())
    }
    /// A failed backup or access error is never treated as permission to overwrite.
    pub fn load(path: &Path) -> io::Result<(Self, Option<PathBuf>)> {
        let bytes = match fs::read(path) {
            Ok(b) => b,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok((Self::default(), None)),
            Err(e) => return Err(e),
        };
        if serde_json::from_slice::<serde_json::Value>(&bytes)
            .ok()
            .and_then(|v| v.get("version")?.as_u64())
            .is_some_and(|v| v > 1)
        {
            return Err(io::Error::other("Newer visualizer profile"));
        }
        if let Ok(p) = serde_json::from_slice::<Self>(&bytes) {
            if p.version > 1 {
                return Err(io::Error::other("Newer visualizer profile"));
            }
            if p.validate().is_ok() {
                return Ok((p, None));
            }
        }
        let mut copy = tempfile::Builder::new()
            .prefix("presets-recovery-")
            .suffix(".json")
            .tempfile_in(
                path.parent()
                    .ok_or_else(|| io::Error::other("Missing profile path"))?,
            )?;
        copy.write_all(&bytes)?;
        copy.as_file().sync_all()?;
        let (_, backup) = copy.keep()?;
        Ok((Self::default(), Some(backup)))
    }
    pub fn save(&self, path: &Path) -> io::Result<()> {
        self.validate()?;
        let dir = path
            .parent()
            .ok_or_else(|| io::Error::other("Missing profile path"))?;
        fs::create_dir_all(dir)?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer_pretty(&mut tmp, self)?;
        tmp.as_file().sync_all()?;
        tmp.persist(path)?;
        Ok(())
    }
}
fn validate_root(path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    if !matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),std::path::Prefix::Disk(_)|std::path::Prefix::VerbatimDisk(_)))
    {
        return Err(io::Error::other("Local drive required"));
    }
    if !path.is_absolute()
        || path.to_str().is_none()
        || path.components().any(|c| matches!(c, Component::ParentDir))
    {
        return Err(io::Error::other("Invalid absolute preset path"));
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub id: Id,
    pub path: PathBuf,
    pub aliases: Vec<Id>,
    pub search: String,
}
#[derive(Default, Debug)]
pub struct Catalog {
    roots: Vec<Root>,
    pub entries: Vec<Entry>,
    index: HashMap<Id, usize>,
    pub errors: Vec<String>,
    pub online: BTreeSet<u64>,
}
impl Catalog {
    /// Immediately invalidate removed or relocated roots, even if a rescan is cancelled.
    pub fn retain_roots(&mut self, roots: &[Root]) {
        self.roots
            .retain(|r| roots.iter().any(|a| a.id == r.id && a.path == r.path));
        self.online
            .retain(|i| self.roots.iter().any(|r| r.id == *i));
        self.index.clear();
        self.entries.retain_mut(|e| {
            e.aliases.retain(|i| i.path(&self.roots).is_some());
            if e.id.path(&self.roots).is_none() {
                if e.aliases.is_empty() {
                    return false;
                }
                e.id = e.aliases.remove(0);
                e.path = e.id.path(&self.roots).unwrap();
                e.search = e.id.relative.to_string_lossy().to_lowercase();
            }
            true
        });
        for (i, e) in self.entries.iter().enumerate() {
            for id in std::iter::once(&e.id).chain(&e.aliases) {
                self.index.insert(id.clone(), i);
            }
        }
    }
    pub fn resolve(&self, id: &Id) -> Option<&Id> {
        self.index.get(id).map(|i| &self.entries[*i].id)
    }
    pub fn entry(&self, id: &Id) -> Option<&Entry> {
        self.index.get(id).map(|i| &self.entries[*i])
    }
    pub fn pool(&self, p: &Profile) -> Vec<Id> {
        self.filtered(p, p.source)
    }
    pub fn filtered(&self, p: &Profile, source: Source) -> Vec<Id> {
        self.entries
            .iter()
            .filter(|e| match source {
                Source::All => true,
                Source::Favorites => p.favorites.contains(&e.id),
                Source::Folder(id) => e.id.root == id || e.aliases.iter().any(|a| a.root == id),
            })
            .map(|e| e.id.clone())
            .collect()
    }
}

fn linked(m: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    m.file_type().is_symlink()
}
/// Recheck on the render worker in case a parent directory was replaced after scanning.
pub fn check_path(path: &Path) -> io::Result<()> {
    for ancestor in path.ancestors().filter(|p| !p.as_os_str().is_empty()) {
        if linked(&fs::symlink_metadata(ancestor)?) {
            return Err(io::Error::other(format!("Link: {}", ancestor.display())));
        }
    }
    Ok(())
}
fn scan(roots: &[Root], stop: &AtomicBool, count: &AtomicUsize) -> Option<Catalog> {
    let mut catalog = Catalog {
        roots: roots.to_vec(),
        ..Default::default()
    };
    let mut files = HashMap::<PathBuf, usize>::new();
    for root in roots {
        if stop.load(Ordering::Acquire) {
            return None;
        }
        if let Err(e) = check_path(&root.path) {
            catalog.errors.push(format!("{}: {e}", root.path.display()));
            continue;
        }
        let mut dirs = vec![root.path.clone()];
        let mut sorted = BTreeMap::new();
        while let Some(dir) = dirs.pop() {
            if stop.load(Ordering::Acquire) {
                return None;
            }
            let iter = match fs::read_dir(&dir) {
                Ok(it) => it,
                Err(e) => {
                    catalog.errors.push(format!("{}: {e}", dir.display()));
                    continue;
                }
            };
            if dir == root.path {
                catalog.online.insert(root.id);
            }
            for item in iter {
                if stop.load(Ordering::Relaxed) {
                    return None;
                }
                let path = match item {
                    Ok(d) => d.path(),
                    Err(e) => {
                        catalog.errors.push(format!("{}: {e}", dir.display()));
                        continue;
                    }
                };
                let meta = match fs::symlink_metadata(&path) {
                    Ok(m) => m,
                    Err(e) => {
                        catalog.errors.push(format!("{}: {e}", path.display()));
                        continue;
                    }
                };
                if linked(&meta) {
                    continue;
                }
                if meta.is_dir() {
                    dirs.push(path);
                    continue;
                }
                if !meta.is_file() {
                    continue;
                }
                let Ok(relative) = path.strip_prefix(&root.path) else {
                    continue;
                };
                if !valid_relative(relative) {
                    continue;
                }
                if relative.to_str().is_none() {
                    catalog
                        .errors
                        .push(format!("Invalid Unicode: {}", path.display()));
                    continue;
                }
                sorted.insert(relative.to_owned(), path);
                count.fetch_add(1, Ordering::Relaxed);
            }
        }
        for (relative, path) in sorted {
            if stop.load(Ordering::Acquire) {
                return None;
            }
            let id = Id {
                root: root.id,
                relative,
            };
            let key = match path.canonicalize() {
                Ok(p) => p,
                Err(e) => {
                    catalog.errors.push(format!("{}: {e}", path.display()));
                    continue;
                }
            };
            if let Some(&i) = files.get(&key) {
                catalog.index.insert(id.clone(), i);
                catalog.entries[i].aliases.push(id);
                continue;
            }
            let i = catalog.entries.len();
            files.insert(key, i);
            catalog.index.insert(id.clone(), i);
            let search = id.relative.to_string_lossy().to_lowercase();
            catalog.entries.push(Entry {
                id,
                path,
                aliases: vec![],
                search,
            });
        }
    }
    Some(catalog)
}

/// Each scan has a dedicated reply channel. Dropping it invalidates stale results.
pub struct Scan {
    cancel: Arc<AtomicBool>,
    count: Arc<AtomicUsize>,
    rx: mpsc::Receiver<Option<Catalog>>,
}
impl Scan {
    pub fn start(roots: Vec<Root>) -> io::Result<Self> {
        let cancel = Arc::new(AtomicBool::new(false));
        let count = Arc::new(AtomicUsize::new(0));
        let (tx, rx) = mpsc::channel();
        let stop = cancel.clone();
        let seen = count.clone();
        thread::Builder::new()
            .name("preset index".into())
            .spawn(move || {
                let _ = tx.send(scan(&roots, &stop, &seen));
            })?;
        Ok(Self { cancel, count, rx })
    }
    pub fn progress(&self) -> usize {
        self.count.load(Ordering::Relaxed)
    }
    pub fn poll(&self) -> Result<Option<Catalog>, mpsc::TryRecvError> {
        self.rx.try_recv()
    }
}
impl Drop for Scan {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release)
    }
}
