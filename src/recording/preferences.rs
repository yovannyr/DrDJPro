//! Recorder profile settings. Directory selection and all file access run on workers.
use super::catalog;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

const SETTINGS: &str = ".recorder-settings.json";
const MARKER: &str = ".recorder-owner";
const MAX_TARGETS: usize = 16;
const MAX_BYTES: u64 = 64 * 1024;
const INVALID: &str = "Invalid recorder settings.";
const UNAVAILABLE: &str = "Recording folder unavailable or no longer owned by this profile.";

/// The settings file only selects previously approved destinations. The paths
/// themselves come from local grants created by the explicit folder picker.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Preferences {
    pub format: i32,
    pub quality: i32,
    pub split: bool,
    pub minutes: i32,
    pub source: i32,
    pub artist: String,
    selected: Option<usize>,
    grants: Vec<String>,
    #[serde(skip)]
    folders: Vec<PathBuf>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            format: 0,
            quality: 2,
            split: false,
            minutes: 30,
            source: 0,
            artist: String::new(),
            selected: None,
            grants: Vec::new(),
            folders: Vec::new(),
        }
    }
}

fn folder_name(base: &Path) -> String {
    let profile = Sha256::digest(base.as_os_str().as_encoded_bytes());
    format!("DrDJPro-Recordings-{}", &format!("{profile:x}")[..24])
}

fn grant_file(base: &Path, id: &str) -> PathBuf {
    base.join(format!(".recorder-grant-{id}"))
}

fn plain(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    !meta.is_symlink()
}

fn check_directory(path: &Path, allow_missing: bool) -> Result<(), String> {
    if !path.is_absolute() {
        return Err(INVALID.into());
    }
    match fs::symlink_metadata(path) {
        Ok(meta) if plain(&meta) && meta.is_dir() => Ok(()),
        Err(e) if allow_missing && e.kind() == io::ErrorKind::NotFound => Ok(()),
        _ => Err(UNAVAILABLE.into()),
    }
}

fn read(path: &Path) -> Result<Option<String>, String> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    if !plain(&meta) || !meta.is_file() || meta.len() > MAX_BYTES {
        return Err(INVALID.into());
    }
    let mut value = String::new();
    fs::File::open(path)
        .and_then(|file| file.take(MAX_BYTES + 1).read_to_string(&mut value))
        .map_err(|e| e.to_string())?;
    if value.len() as u64 > MAX_BYTES {
        return Err(INVALID.into());
    }
    Ok(Some(value))
}

fn create(path: &Path, value: &str) -> io::Result<()> {
    let mut file = fs::File::create_new(path)?;
    file.write_all(value.as_bytes())?;
    file.sync_all()
}

impl Preferences {
    fn validate(&self, base: &Path) -> Result<(), String> {
        if !base.is_absolute()
            || ![self.source, self.format, self.quality]
                .iter()
                .all(|v| (0..=2).contains(v))
            || !(15..=120).contains(&self.minutes)
            || self.grants.len() > MAX_TARGETS
            || self.selected.is_some_and(|i| i >= self.grants.len())
            || self
                .grants
                .iter()
                .any(|id| id.len() != 32 || !id.bytes().all(|c| c.is_ascii_hexdigit()))
        {
            return Err(INVALID.into());
        }
        if !self.artist.is_empty() {
            catalog::text(&self.artist)?;
        }
        Ok(())
    }

    /// Resolve only local grants here. An offline disk must remain selectable
    /// and must never silently redirect a new recording into the profile.
    pub fn load(base: &Path) -> Result<Self, String> {
        check_directory(base, true)?;
        let Some(raw) = read(&base.join(SETTINGS))? else {
            return Ok(Self::default());
        };
        let mut prefs: Self = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        prefs.validate(base)?;
        let name = folder_name(base);
        for id in &prefs.grants {
            let parent = PathBuf::from(read(&grant_file(base, id))?.ok_or(INVALID)?);
            let root = parent.join(&name);
            if !parent.is_absolute() || root == base || prefs.folders.contains(&root) {
                return Err(INVALID.into());
            }
            prefs.folders.push(root);
        }
        Ok(prefs)
    }

    /// Atomically replace just the profile settings, never recording files.
    pub fn save(&self, base: &Path) -> Result<(), String> {
        self.validate(base)?;
        check_directory(base, true)?;
        fs::create_dir_all(base).map_err(|e| e.to_string())?;
        let mut tmp = tempfile::NamedTempFile::new_in(base).map_err(|e| e.to_string())?;
        serde_json::to_writer(&mut tmp, self).map_err(|e| e.to_string())?;
        tmp.as_file().sync_all().map_err(|e| e.to_string())?;
        tmp.persist(base.join(SETTINGS))
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Register a new private subdirectory only on explicit selection. Never
    /// adopt a pre-existing, unregistered directory or recreate a missing one.
    pub fn choose(&mut self, base: &Path, chosen: Option<&Path>) -> Result<(), String> {
        self.validate(base)?;
        check_directory(base, true)?;
        let Some(chosen) = chosen else {
            self.selected = None;
            return Ok(());
        };
        if !chosen.is_absolute() || !chosen.is_dir() {
            return Err(UNAVAILABLE.into());
        }
        let parent = chosen.canonicalize().map_err(|e| e.to_string())?;
        if parent == base || base.canonicalize().is_ok_and(|p| p == parent) {
            self.selected = None;
            return Ok(());
        }
        let root = parent.join(folder_name(base));
        if let Some(i) = self.folders.iter().position(|p| *p == root || *p == parent) {
            self.available_root(base, &self.folders[i])?;
            self.selected = Some(i);
            return Ok(());
        }
        if self.grants.len() >= MAX_TARGETS {
            return Err("This profile already has 16 recording locations.".into());
        }
        let path = parent
            .to_str()
            .filter(|s| s.len() as u64 <= MAX_BYTES)
            .ok_or(INVALID)?;
        let id = format!("{:032x}", rand::random::<u128>());
        fs::create_dir_all(base)
            .and_then(|()| fs::create_dir(&root))
            .and_then(|()| create(&root.join(MARKER), &id))
            .and_then(|()| create(&grant_file(base, &id), path))
            .map_err(|e| e.to_string())?;
        self.selected = Some(self.folders.len());
        self.folders.push(root);
        self.grants.push(id);
        Ok(())
    }

    /// Current path for display. This method does no I/O.
    pub fn active(&self, base: &Path) -> PathBuf {
        self.selected
            .map_or_else(|| base.to_owned(), |i| self.folders[i].clone())
    }

    /// All approved locations, including disconnected ones.
    pub fn roots(&self, base: &Path) -> Vec<PathBuf> {
        std::iter::once(base.to_owned())
            .chain(self.folders.iter().cloned())
            .collect()
    }

    /// Validate the profile grant and the actual volume before catalog or media access.
    pub fn available_root(&self, base: &Path, root: &Path) -> Result<(), String> {
        if root == base {
            return check_directory(base, true);
        }
        let index = self
            .folders
            .iter()
            .position(|p| p == root)
            .ok_or(UNAVAILABLE)?;
        let id = &self.grants[index];
        check_directory(root, false)?;
        if root.file_name() != Some(std::ffi::OsStr::new(&folder_name(base)))
            || root.canonicalize().map_err(|_| UNAVAILABLE)? != root
            || read(&root.join(MARKER))?.as_deref() != Some(id.as_str())
        {
            return Err(UNAVAILABLE.into());
        }
        Ok(())
    }

    /// Reject a disconnected or substituted active target before starting an encoder.
    pub fn ensure_active(&self, base: &Path) -> Result<PathBuf, String> {
        let root = self.active(base);
        self.available_root(base, &root)?;
        Ok(root)
    }
}
