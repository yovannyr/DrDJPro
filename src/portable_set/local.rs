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

/// Local preview state only. Never persist sender paths in the library or cloud.
#[derive(Clone)]
pub(crate) struct Attachments {
    root: PathBuf,
    digest: [u8; 32],
    pub(crate) stems: Vec<StemTransfer>,
}

impl Attachments {
    pub(super) fn new(root: &Path, bytes: &[u8], stems: Vec<StemTransfer>) -> Self {
        Self {
            root: root.into(),
            digest: Sha256::digest(bytes).into(),
            stems,
        }
    }

    fn check_layout(&self, manifest: &Manifest) -> Result<(), String> {
        single_link(&package_path(&self.root, MANIFEST)?)?;
        for e in &manifest.entries {
            if let Some(media) = &e.media {
                single_link(&package_path(&self.root, media)?)?;
            }
        }
        let root = package_path(&self.root, "stems")?;
        let mut expected: HashSet<_> = self.stems.iter().map(StemTransfer::recording).collect();
        for entry in fs::read_dir(root).map_err(|e| e.to_string())? {
            let name = entry.map_err(|e| e.to_string())?.file_name();
            let dir = package_path(
                &self.root,
                &format!("stems/{}", name.to_str().ok_or("Invalid attachment name")?),
            )?;
            if !expected.remove(name.to_str().ok_or("Invalid attachment name")?) {
                return Err("Unexpected stem attachment.".into());
            }
            for file in fs::read_dir(dir).map_err(|e| e.to_string())?.take(6) {
                single_link(&file.map_err(|e| e.to_string())?.path())?;
            }
        }
        if !expected.is_empty() {
            return Err("Missing stem attachment.".into());
        }
        Ok(())
    }

    pub(super) fn validate(
        &self,
        manifest: &Manifest,
        cancel: &Cancellation,
    ) -> Result<(), String> {
        self.check_layout(manifest)?;
        for s in &self.stems {
            s.verify(&self.root, &|| cancel.is_cancelled())
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub(crate) fn stage(
        &self,
        set: &ImportedSet,
        cancel: &Cancellation,
    ) -> Result<drdjpro_ui_spike::prepared_stems::StemImport, String> {
        if set.paths.iter().any(Option::is_none) {
            return Err(
                "Resolve every missing or ambiguous original before importing stems.".into(),
            );
        }
        self.check_layout(&set.manifest)?;
        let staged =
            drdjpro_ui_spike::prepared_stems::StemImport::stage(&self.root, &self.stems, &|| {
                cancel.is_cancelled()
            })
            .map_err(|e| e.to_string())?;
        if <[u8; 32]>::from(Sha256::digest(read_manifest(&self.root)?)) != self.digest {
            return Err("Stem set changed. Open it again.".into());
        }
        let mut checked = HashSet::new();
        for (entry, selected) in set.manifest.entries.iter().zip(&set.paths) {
            if let Some(media) = &entry.media {
                let path = package_path(&self.root, media)?;
                if Some(&path) != selected.as_ref() && checked.insert(media) {
                    let (hash, size) = copy_hash(&path, None, cancel)?;
                    if size != entry.bytes || hash != entry.sha256 {
                        return Err("Packaged original changed".into());
                    }
                }
            }
        }
        Ok(staged)
    }
}

// Hard links are indistinguishable by canonical path. This restriction
// applies only inside a received v2 package, never to the user's library.
fn single_link(path: &Path) -> Result<(), String> {
    let meta = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.is_symlink() {
        return Err("Invalid attachment file".into());
    }
    #[cfg(unix)]
    let count = {
        use std::os::unix::fs::MetadataExt;
        meta.nlink()
    };
    #[cfg(windows)]
    let count = {
        use std::os::windows::{fs::MetadataExt, io::AsRawHandle};
        use windows::Win32::{
            Foundation::HANDLE,
            Storage::FileSystem::{GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION},
        };
        if meta.file_attributes() & 0x400 != 0 {
            return Err("Reparse point in stem package".into());
        }
        let file = media_input::open_regular(path).map_err(|e| e.to_string())?;
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: file owns the live handle and info is writable.
        unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle() as isize), &mut info) }
            .map_err(|e| e.to_string())?;
        info.nNumberOfLinks
    };
    if count != 1 {
        return Err("Linked attachment file".into());
    }
    Ok(())
}
