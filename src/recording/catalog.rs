use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Entry {
    pub id: String,
    pub name: String,
    pub artist: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub genre: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub comments: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bpm: Option<u16>,
    pub date: String,
    pub source: String,
    pub format: String,
    pub frames: u64,
    pub rate: u32,
    pub bytes: u64,
}
impl Entry {
    pub(crate) fn path(&self, root: &Path) -> PathBuf {
        root.join(&self.id).join(format!("audio.{}", self.format))
    }
}
fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|c| c.is_ascii_hexdigit())
}
pub(super) fn valid_tags(genre: &str, comments: &str, bpm: Option<u16>) -> bool {
    bpm.is_none_or(|value| (1..=999).contains(&value))
        && [genre, comments]
            .into_iter()
            .all(|text| text.chars().count() <= 128 && !text.chars().any(char::is_control))
}
pub(crate) fn text(input: &str) -> Result<String, String> {
    let value = input.trim();
    if value.is_empty() || value.chars().count() > 128 || value.chars().any(char::is_control) {
        return Err("Use a name with 1–128 printable characters.".into());
    }
    Ok(value.to_string())
}
fn read(root: &Path, id: &str) -> Result<Entry, String> {
    if !valid_id(id) {
        return Err("Invalid recording ID".into());
    }
    let entry = read_manifest(&root.join(id))?;
    if entry.id != id {
        return Err("Invalid recording metadata".into());
    }
    Ok(entry)
}
fn read_manifest(dir: &Path) -> Result<Entry, String> {
    if !fs::symlink_metadata(dir)
        .map_err(|e| e.to_string())?
        .is_dir()
    {
        return Err("Invalid recording folder".into());
    }
    let manifest = dir.join("recording.json");
    let metadata = fs::symlink_metadata(&manifest).map_err(|e| e.to_string())?;
    if !metadata.is_file() || metadata.len() > 16384 {
        return Err("Invalid recording metadata".into());
    }
    let entry: Entry = serde_json::from_slice(&fs::read(manifest).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    if !valid_id(&entry.id)
        || !matches!(entry.format.as_str(), "wav" | "flac" | "mp3")
        || !valid_tags(&entry.genre, &entry.comments, entry.bpm)
        || entry.rate == 0
    {
        return Err("Invalid recording metadata".into());
    }
    Ok(entry)
}

pub(super) fn exclusive(root: &Path) -> Result<fs::File, String> {
    catalog_lock(root, ".recorder.lock")
}
fn catalog_lock(root: &Path, name: &str) -> Result<fs::File, String> {
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join(name))
        .map_err(|e| e.to_string())?;
    lock.try_lock()
        .map_err(|e| format!("Recording catalog is in use: {e}"))?;
    Ok(lock)
}

fn recover_committed(root: &Path, stage: &Path) -> Option<Entry> {
    // The writer syncs both files before publishing. A crash between manifest commit
    // and directory rename can be recovered without decoding or copying the audio.
    let entry = read_manifest(stage).ok()?;
    let _guard = exclusive(root).ok()?;
    let target = root.join(&entry.id);
    if target.try_exists().ok()? {
        return None;
    }
    let file = fs::symlink_metadata(stage.join(format!("audio.{}", entry.format))).ok()?;
    if !file.is_file() || file.len() != entry.bytes || entry.frames == 0 {
        return None;
    }
    fs::rename(stage, target).ok()?;
    Some(entry)
}
#[derive(Default)]
pub(crate) struct Inventory {
    pub entries: Vec<Entry>,
    pub unfinished: u32,
    pub unreadable: u32,
    pub unfinished_bytes: u64,
    pub low: bool,
}
pub(crate) fn list(root: &Path) -> Result<Inventory, String> {
    let low = available(if root.exists() {
        root
    } else {
        root.parent().ok_or("Missing recording folder")?
    })
    .map_err(|e| e.to_string())?
        < 500_000_000;
    let mut inventory = Inventory {
        low,
        ..Default::default()
    };
    let folders = match fs::read_dir(root) {
        Ok(d) => d,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(inventory),
        Err(e) => return Err(e.to_string()),
    };
    for folder in folders {
        let folder = folder.map_err(|e| e.to_string())?;
        let name = folder.file_name();
        let Some(id) = name.to_str() else { continue };
        if !folder.file_type().map_err(|e| e.to_string())?.is_dir() {
            continue;
        }
        if id.starts_with(".recording-") {
            if let Some(entry) = recover_committed(root, &folder.path()) {
                inventory.entries.push(entry);
                continue;
            }
        }
        if id.starts_with(".recording-") || id.starts_with(".removed-") {
            // A live encoder or a previous interruption can own this directory. Never
            // delete or promote an unfinalized audio file during enumeration.
            inventory.unfinished += 1;
            for ext in ["wav", "mp3", "flac"] {
                if let Ok(meta) = fs::symlink_metadata(folder.path().join(format!("audio.{ext}"))) {
                    if meta.is_file() {
                        inventory.unfinished_bytes =
                            inventory.unfinished_bytes.saturating_add(meta.len());
                    }
                }
            }
            continue;
        }
        if !valid_id(id) {
            continue;
        }
        let Ok(mut entry) = read(root, id) else {
            inventory.unreadable += 1;
            continue;
        };
        let Ok(metadata) = fs::symlink_metadata(entry.path(root)) else {
            inventory.unreadable += 1;
            continue;
        };
        if !metadata.is_file() {
            inventory.unreadable += 1;
            continue;
        }
        entry.bytes = metadata.len();
        inventory.entries.push(entry);
    }
    inventory.entries.sort_unstable_by(|a, b| a.id.cmp(&b.id));
    inventory.entries.dedup_by(|a, b| a.id == b.id);
    Ok(inventory)
}
pub(crate) fn manifest(dir: &Path, entry: &Entry) -> Result<(), String> {
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    serde_json::to_writer(&mut tmp, entry).map_err(|e| e.to_string())?;
    tmp.flush()
        .and_then(|_| tmp.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    tmp.persist(dir.join("recording.json"))
        .map_err(|e| e.to_string())?;
    Ok(())
}
pub(crate) fn rename(root: &Path, id: &str, name: &str) -> Result<(), String> {
    let mut entry = read(root, id)?;
    entry.name = text(name)?;
    manifest(&root.join(id), &entry)
}
pub(crate) fn delete(root: &Path, id: &str) -> Result<(), String> {
    let entry = read(root, id)?;
    delete_linked(root, &entry.path(root))
}

/// Remove a recorder-owned segment. A retry can finish an interrupted directory retirement.
pub(crate) fn delete_linked(root: &Path, path: &Path) -> Result<(), String> {
    let dir = path.parent().ok_or("Invalid recording folder")?;
    let id = dir
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| valid_id(s))
        .ok_or("Invalid recording ID")?;
    if dir.parent() != Some(root)
        || !matches!(
            path.file_name().and_then(|s| s.to_str()),
            Some("audio.wav" | "audio.flac" | "audio.mp3")
        )
    {
        return Err("The recording link is outside this profile's recording catalog.".into());
    }
    let plain_directory = |dir: &Path| -> Result<bool, String> {
        let metadata = match fs::symlink_metadata(dir) {
            Ok(m) => m,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(e.to_string()),
        };
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if metadata.file_attributes() & 0x400 != 0 {
                return Err("Invalid recording folder".into());
            }
        }
        if !metadata.file_type().is_dir() {
            return Err("Invalid recording folder".into());
        }
        Ok(true)
    };
    if !plain_directory(root)? {
        return Ok(());
    }
    let _guard = catalog_lock(root, ".recorder-delete.lock")?;
    let dir = root.join(id);
    let tomb = root.join(format!(".removed-{id}"));
    let retired = plain_directory(&tomb)?;
    if plain_directory(&dir)? {
        if retired || read(root, id)?.path(root) != path {
            return Err("Recording catalog entry changed.".into());
        }
        fs::rename(&dir, &tomb).map_err(|e| e.to_string())?;
    } else if !retired {
        return Ok(());
    }
    let manifest = tomb.join("recording.json");
    if manifest.try_exists().map_err(|e| e.to_string())? {
        let entry = read_manifest(&tomb)?;
        if entry.id != id || entry.path(root) != path {
            return Err("Recording catalog entry changed.".into());
        }
        let audio = tomb.join(format!("audio.{}", entry.format));
        match fs::remove_file(audio) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.to_string()),
        }
        fs::remove_file(manifest).map_err(|e| e.to_string())?;
    }
    fs::remove_dir(&tomb).map_err(|e| e.to_string())
}
pub(crate) fn export(root: &Path, id: &str, target: &Path) -> Result<(), String> {
    let entry = read(root, id)?;
    let path = entry.path(root);
    if !fs::symlink_metadata(&path)
        .map_err(|e| e.to_string())?
        .is_file()
    {
        return Err("Invalid recording file".into());
    }
    let mut src = fs::File::open(path).map_err(|e| e.to_string())?;
    let parent = target.parent().ok_or("Missing destination folder")?;
    if target.try_exists().map_err(|e| e.to_string())? {
        return Err("Choose a new file name for the recording copy.".into());
    }
    if available(parent).map_err(|e| e.to_string())?
        < src.metadata().map_err(|e| e.to_string())?.len()
    {
        return Err("Insufficient disk space for the recording copy.".into());
    }
    let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    io::copy(&mut src, &mut tmp)
        .and_then(|_| tmp.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    tmp.persist_noclobber(target).map_err(|e| e.to_string())?;
    Ok(())
}

pub(crate) fn available(root: &Path) -> io::Result<u64> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let wide: Vec<_> = root.as_os_str().encode_wide().chain([0]).collect();
        let mut bytes = 0;
        unsafe {
            windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
                windows::core::PCWSTR(wide.as_ptr()),
                Some(&mut bytes),
                None,
                None,
            )
        }
        .map_err(io::Error::other)?;
        Ok(bytes)
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let path = std::ffi::CString::new(root.as_os_str().as_bytes())?;
        let mut stat = std::mem::MaybeUninit::uninit();
        if unsafe { libc::statvfs(path.as_ptr(), stat.as_mut_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let stat = unsafe { stat.assume_init() };
        // statvfs field widths vary across Unix targets.
        fn available_bytes(blocks: impl Into<u64>, fragment_size: impl Into<u64>) -> u64 {
            blocks.into().saturating_mul(fragment_size.into())
        }
        Ok(available_bytes(stat.f_bavail, stat.f_frsize))
    }
}
