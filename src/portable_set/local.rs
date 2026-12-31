//! Offline set v2 wraps the unchanged v1 manifest. Cloud serialization and
//! the saved catalog format only see the metadata in the inner manifest.
use super::*;
use drdjpro_ui_spike::prepared_stems::{PreparedStems, StemProfile, StemTransfer};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LocalSet {
    pub version: u32,
    pub set: Manifest,
    pub stems: Vec<StemTransfer>,
}

impl LocalSet {
    pub(super) fn validate(&self) -> Result<(), String> {
        if self.version != 2 {
            return Err("Unsupported local set version.".into());
        }
        self.set.validate()?;
        let mut wanted: HashSet<&str> =
            self.set.entries.iter().map(|e| e.sha256.as_str()).collect();
        if self.stems.len() != wanted.len()
            || !self
                .stems
                .iter()
                .all(|s| wanted.remove(s.recording().as_str()))
        {
            return Err("Missing, repeated or unrelated stem attachments.".into());
        }
        Ok(())
    }
}

fn cached(path: &Path, cache: &Path, cancel: &Cancellation) -> Result<PreparedStems, String> {
    cancel.check()?;
    let mut file = media_input::open_regular(path).map_err(|e| e.to_string())?;
    PreparedStems::cached_for(&mut file, cache, &StemProfile::LOSSLESS, || {
        cancel.is_cancelled()
    })
    .map_err(|e| format!("Prepare lossless stems for {} first ({e}).", path.display()))
}

pub(super) fn encode(
    set: Manifest,
    sources: &[Source],
    root: &Path,
    cache: &Path,
    cancel: &Cancellation,
) -> Result<Vec<u8>, String> {
    let mut seen = HashSet::new();
    let mut stems = Vec::new();
    fs::create_dir(root.join("stems")).map_err(|e| e.to_string())?;
    for (source, entry) in sources.iter().zip(&set.entries) {
        cancel.check()?;
        if seen.insert(&entry.sha256) {
            let hit = cached(&source.path, cache, cancel)?;
            let info = hit
                .stage_transfer(root, &|| cancel.is_cancelled())
                .map_err(|e| e.to_string())?;
            if info.recording() != entry.sha256 {
                return Err("Recording changed before copying stems.".into());
            }
            stems.push(info);
        }
    }
    let package = LocalSet {
        version: 2,
        set,
        stems,
    };
    package.validate()?;
    serde_json::to_vec_pretty(&package).map_err(|e| e.to_string())
}

pub(crate) fn measure(
    entries: &[Source],
    cache: &Path,
    cancel: &Cancellation,
) -> Result<u64, String> {
    let mut seen = HashSet::new();
    let mut paths = HashSet::new();
    let mut bytes = 0u64;
    for s in entries {
        cancel.check()?;
        if !paths.insert(&s.path) {
            continue;
        }
        let info = cached(&s.path, cache, cancel)?
            .transfer()
            .map_err(|e| e.to_string())?;
        if seen.insert(info.recording()) {
            bytes = bytes
                .checked_add(info.bytes())
                .ok_or("Package size overflow")?;
        }
    }
    Ok(bytes)
}

/// Publishing a complete directory must also preserve an empty destination
/// created by another process after the last existence check.
pub(super) fn publish(source: &Path, target: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::{
            core::PCWSTR,
            Win32::Storage::FileSystem::{MoveFileExW, MOVE_FILE_FLAGS},
        };
        fn wide(path: &Path) -> std::io::Result<Vec<u16>> {
            let mut s: Vec<_> = path.as_os_str().encode_wide().collect();
            if s.contains(&0) {
                return Err(std::io::ErrorKind::InvalidInput.into());
            }
            s.push(0);
            Ok(s)
        }
        let from = wide(source)?;
        let to = wide(target)?;
        // SAFETY: buffers remain live and NUL-terminated throughout this call.
        // No replace or cross-volume copying flags.
        unsafe {
            MoveFileExW(
                PCWSTR(from.as_ptr()),
                PCWSTR(to.as_ptr()),
                MOVE_FILE_FLAGS(0),
            )
        }
        .map_err(std::io::Error::other)
    }
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        use std::os::unix::ffi::OsStrExt;
        let from = std::ffi::CString::new(source.as_os_str().as_bytes())?;
        let to = std::ffi::CString::new(target.as_os_str().as_bytes())?;
        #[cfg(target_os = "linux")]
        // SAFETY: both paths are live C strings. Fail closed on unsupported filesystems.
        let result = unsafe {
            libc::renameat2(
                libc::AT_FDCWD,
                from.as_ptr(),
                libc::AT_FDCWD,
                to.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        };
        #[cfg(target_os = "macos")]
        // SAFETY: both paths are live C strings. RENAME_EXCL forbids replacement.
        let result = unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) };
        if result == 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        let _ = (source, target);
        Err(std::io::ErrorKind::Unsupported.into())
    }
}
