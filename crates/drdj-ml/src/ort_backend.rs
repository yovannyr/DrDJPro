use super::*;
use ort::{environment::Environment, session::Session, value::Tensor};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{self, Read},
    path::PathBuf,
    sync::Mutex,
};
#[cfg(windows)]
use windows::{
    core::w,
    Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW},
};

/// Resolve the drive once. Keep local opens on this volume even if the
/// drive letter is reassigned in the meantime.
struct LocalPath(PathBuf);

impl LocalPath {
    fn resolve(path: &Path) -> io::Result<Self> {
        if !path.is_absolute() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        #[cfg(not(windows))]
        return Ok(Self(path.to_owned()));
        #[cfg(windows)]
        {
            use std::{ffi::OsString, os::windows::ffi::OsStringExt};
            use windows::{
                core::PCWSTR,
                Win32::Storage::FileSystem::{GetDriveTypeW, GetVolumeNameForVolumeMountPointW},
            };
            Self::windows(
                path,
                |root| {
                    // SAFETY: root is a NUL-terminated drive root, alive for this call.
                    unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) }
                },
                |root| {
                    let mut volume = [0u16; 50];
                    // SAFETY: the terminated root and writable output live through the call.
                    unsafe {
                        GetVolumeNameForVolumeMountPointW(PCWSTR(root.as_ptr()), &mut volume)
                    }
                    .map_err(io::Error::other)?;
                    let len = volume
                        .iter()
                        .position(|&c| c == 0)
                        .ok_or(io::ErrorKind::InvalidData)?;
                    Ok(PathBuf::from(OsString::from_wide(&volume[..len])))
                },
            )
        }
    }

    #[cfg(windows)]
    fn windows(
        path: &Path,
        drive_type: impl FnOnce(&[u16; 4]) -> u32,
        volume_root: impl FnOnce(&[u16; 4]) -> io::Result<PathBuf>,
    ) -> io::Result<Self> {
        use std::path::{Component, Prefix};

        let invalid = io::ErrorKind::InvalidInput;
        let mut parts = path.components();
        let Some(Component::Prefix(prefix)) = parts.next() else {
            return Err(invalid.into());
        };
        let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
            return Err(invalid.into());
        };
        if parts.next() != Some(Component::RootDir) {
            return Err(invalid.into());
        }
        for part in parts.clone() {
            let Component::Normal(name) = part else {
                return Err(invalid.into());
            };
            // Avoid alternate streams and names Win32 may trim or split
            // differently when the same component is opened as a parent.
            let name = name.as_encoded_bytes();
            if name.ends_with(b".")
                || name.ends_with(b" ")
                || name.contains(&b':')
                || name.contains(&b'/')
            {
                return Err(invalid.into());
            }
        }
        let root = [letter as u16, b':' as u16, b'\\' as u16, 0];
        // GetDriveTypeW returns DRIVE_REMOVABLE (2) or DRIVE_FIXED (3) for
        // supported media. Require a real volume mount, too (no SUBST alias).
        if !matches!(drive_type(&root), 2 | 3) {
            return Err(invalid.into());
        }
        let mut path = volume_root(&root)?;
        path.extend(parts);
        Ok(Self(path))
    }
}

/// Keep the entire name stable until the caller has finished using the file.
pub(super) struct LocalFile {
    file: File,
    max: u64,
    #[cfg(windows)]
    _parents: Vec<File>,
}

impl LocalFile {
    pub(super) fn open(path: &Path, max: u64) -> io::Result<Self> {
        Self::open_local(&LocalPath::resolve(path)?, max)
    }

    fn open_local(path: &LocalPath, max: u64) -> io::Result<Self> {
        let path = &path.0;
        #[cfg(windows)]
        let opened = Self::open_windows(path, max)?;
        #[cfg(not(windows))]
        let opened = {
            if !path.symlink_metadata()?.is_file() {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            Self {
                file: File::open(path)?,
                max,
            }
        };
        let metadata = opened.file.metadata()?;
        if !metadata.is_file() || !(1..=max).contains(&metadata.len()) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        Ok(opened)
    }

    #[cfg(windows)]
    fn open_windows(path: &Path, max: u64) -> io::Result<Self> {
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        use windows::Win32::Storage::FileSystem::{
            FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
            FILE_SHARE_READ,
        };

        let invalid = io::ErrorKind::InvalidInput;
        // OPEN_REPARSE_POINT only protects the last component. Open top down,
        // without write/delete sharing, before looking up any child by name.
        let mut options = File::options();
        options
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .custom_flags((FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS).0);
        let open = |p: &Path| -> io::Result<File> {
            let file = options.open(p)?;
            if file.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
                return Err(invalid.into());
            }
            Ok(file)
        };
        let parents = path
            .parent()
            .ok_or(invalid)?
            .ancestors()
            .collect::<Vec<_>>();
        let guards = parents
            .into_iter()
            .rev()
            .map(open)
            .collect::<io::Result<_>>()?;
        Ok(Self {
            file: open(path)?,
            max,
            _parents: guards,
        })
    }

    pub(super) fn reader(&self) -> io::Take<&File> {
        (&self.file).take(self.max + 1)
    }

    pub(super) fn sha256(&self, cancel: &impl Fn() -> bool) -> io::Result<String> {
        let mut reader = self.reader();
        let mut hash = Sha256::new();
        let mut buf = [0; 65536];
        loop {
            if cancel() {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let n = reader.read(&mut buf)?;
            if reader.limit() == 0 {
                return Err(io::ErrorKind::InvalidData.into());
            }
            if n == 0 {
                return Ok(format!("{:x}", hash.finalize()));
            }
            hash.update(&buf[..n]);
        }
    }
}

// A canonical import path can expand 8.3 names that a stem probe retains.
// Bind the digest to the file on the volume, independent of its spelling.
#[derive(Clone, PartialEq, Eq)]
struct RuntimeIdentity {
    sha256: String,
    #[cfg(windows)]
    file_id: (u64, [u8; 16]),
}

#[cfg(windows)]
fn file_id(file: &File) -> io::Result<(u64, [u8; 16])> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{FileIdInfo, GetFileInformationByHandleEx, FILE_ID_INFO},
    };

    let mut info = FILE_ID_INFO::default();
    // SAFETY: file owns the live handle and info is writable for its full size.
    unsafe {
        GetFileInformationByHandleEx(
            HANDLE(file.as_raw_handle() as isize),
            FileIdInfo,
            std::ptr::from_mut(&mut info).cast(),
            std::mem::size_of::<FILE_ID_INFO>() as u32,
        )
    }
    .map_err(io::Error::other)?;
    if info.VolumeSerialNumber == 0 || info.FileId.Identifier == [0; 16] {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok((info.VolumeSerialNumber, info.FileId.Identifier))
}

pub(super) struct LocalRuntime {
    path: PathBuf,
    #[cfg(windows)]
    loader_path: PathBuf,
    identity: RuntimeIdentity,
    _lock: LocalFile,
}

// The volume GUID works for File::open but failed through ort::init_from.
// Ask the very handle we hash for its NT device and opened name. GLOBALROOT
// makes that name absolute for LoadLibraryExW without resolving a drive again.
#[cfg(windows)]
fn loader_path(file: &File) -> io::Result<PathBuf> {
    use std::{
        ffi::OsString,
        os::windows::{ffi::OsStringExt, io::AsRawHandle},
    };
    use windows::Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{
            GetFinalPathNameByHandleW, FILE_NAME_OPENED, GETFINALPATHNAMEBYHANDLE_FLAGS,
            VOLUME_NAME_NT,
        },
    };

    let handle = HANDLE(file.as_raw_handle() as isize);
    let mut name = vec![0u16; 32768];
    let flags = GETFINALPATHNAMEBYHANDLE_FLAGS(VOLUME_NAME_NT.0 | FILE_NAME_OPENED.0);
    // SAFETY: file owns the live handle and name is writable for this call.
    let len = unsafe { GetFinalPathNameByHandleW(handle, &mut name, flags) } as usize;
    if len == 0 {
        return Err(io::Error::last_os_error());
    }
    if len >= name.len() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let nt = OsString::from_wide(&name[..len]);
    if !nt.as_encoded_bytes().starts_with(br"\Device\") {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut path = OsString::from(r"\\.\GLOBALROOT");
    path.push(nt);
    Ok(path.into())
}

impl LocalRuntime {
    pub(super) fn open(path: &Path, cancel: &impl Fn() -> bool) -> io::Result<Self> {
        Self::open_local(&LocalPath::resolve(path)?, cancel)
    }

    fn open_local(path: &LocalPath, cancel: &impl Fn() -> bool) -> io::Result<Self> {
        let name = path.0.file_name().ok_or(io::ErrorKind::InvalidInput)?;
        let expected = std::ffi::OsStr::new("onnxruntime.dll");
        let valid_name = if cfg!(windows) {
            name.eq_ignore_ascii_case(expected)
        } else {
            name == expected
        };
        if !valid_name {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let lock = LocalFile::open_local(path, 200 << 20)?;
        let identity = RuntimeIdentity {
            #[cfg(windows)]
            file_id: file_id(&lock.file)?,
            sha256: lock.sha256(cancel)?,
        };
        Ok(Self {
            path: path.0.clone(),
            #[cfg(windows)]
            loader_path: loader_path(&lock.file)?,
            identity,
            _lock: lock,
        })
    }

    pub(super) fn matches(&self, expected: &str) -> bool {
        self.identity.sha256 == expected
            && LOADED_LIBRARY.lock().is_ok_and(|loaded| {
                loaded
                    .as_ref()
                    .map_or_else(|| !preloaded(), |lib| lib.accepts(&self.path, Some(self)))
            })
    }

    // Only reopen the device name derived from our locked handle. Never
    // follow a different name supplied by the loader or resolve a drive again.
    fn loaded_from_locked_path(&self) -> bool {
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStrExt;
            // SAFETY: ORT owns the module for the process lifetime. The
            // terminated name and output buffer live through the calls.
            let Ok(module) = (unsafe { GetModuleHandleW(w!("onnxruntime.dll")) }) else {
                return false;
            };
            let mut name = vec![0u16; 32768];
            // SAFETY: name is a writable UTF-16 buffer, module is still loaded.
            let len = unsafe { GetModuleFileNameW(module, &mut name) } as usize;
            if len == 0 || len >= name.len() {
                return false;
            }
            let expected = self
                .loader_path
                .as_os_str()
                .encode_wide()
                .eq(name[..len].iter().copied());
            expected
                && File::open(&self.loader_path)
                    .and_then(|file| file_id(&file))
                    .is_ok_and(|id| id == self.identity.file_id)
        }
        #[cfg(not(windows))]
        false
    }

    pub(super) fn builder(
        &self,
        threads: Threads,
    ) -> Result<(ort::session::builder::SessionBuilder, Environment), InferenceError> {
        session_builder(threads, &self.path, Some(self))
    }
}

// ORT's library loader is process-wide. This isolated crate must own ORT
// initialization; other direct ort clients must not initialize a different DLL.
// This ort release permits only one Environment per process; sessions share it.
static LOADED_LIBRARY: Mutex<Option<LoadedLibrary>> = Mutex::new(None);

struct LoadedLibrary {
    path: PathBuf,
    identity: Option<RuntimeIdentity>,
    environment: Option<Environment>,
}

impl LoadedLibrary {
    fn accepts(&self, path: &Path, required: Option<&LocalRuntime>) -> bool {
        // For an attested DLL the first component is the pinned volume GUID.
        // Never allow an alias to cross a volume boundary.
        if self.path.components().next() != path.components().next() {
            return false;
        }
        if let Some(runtime) = required {
            // Even the same path and hash can refer to a replacement file.
            return self.identity.as_ref() == Some(&runtime.identity);
        }
        if self.path == path {
            return true;
        }
        #[cfg(windows)]
        if let Some(identity) = &self.identity {
            // Stem-first, then Beat/A2 through the canonical (long) name.
            return LocalFile::open_windows(path, 200 << 20)
                .and_then(|local| file_id(&local.file))
                .is_ok_and(|id| id == identity.file_id);
        }
        false
    }
}

// A module already present before our first init_from has unknown provenance.
fn preloaded() -> bool {
    #[cfg(windows)]
    {
        // SAFETY: NUL-terminated static name. We neither retain nor free the handle.
        unsafe { GetModuleHandleW(w!("onnxruntime.dll")) }.is_ok()
    }
    #[cfg(not(windows))]
    false
}

struct OrtBackend {
    session: Session,
    _environment: Environment,
}

fn error(error: impl fmt::Display) -> InferenceError {
    InferenceError::Backend(error.to_string())
}

pub(super) fn builder(
    threads: Threads,
    runtime_library: Option<&Path>,
) -> Result<(ort::session::builder::SessionBuilder, Environment), InferenceError> {
    let library = runtime_library
        .filter(|p| p.is_file())
        .ok_or(InferenceError::RuntimeUnavailable)?;
    let library = library
        .canonicalize()
        .map_err(|_| InferenceError::RuntimeUnavailable)?;
    session_builder(threads, &library, None)
}

fn session_builder(
    threads: Threads,
    library: &Path,
    required: Option<&LocalRuntime>,
) -> Result<(ort::session::builder::SessionBuilder, Environment), InferenceError> {
    // Beat/A2 also pin the volume when available. A verified caller already
    // holds its path and directory locks.
    let local = if cfg!(windows) && required.is_none() {
        LocalPath::resolve(library).ok()
    } else {
        None
    };
    let key = local.as_ref().map_or(library, |path| path.0.as_path());
    let mut loaded = LOADED_LIBRARY
        .lock()
        .map_err(|_| InferenceError::RuntimeUnavailable)?;
    // Repeat the probe's check under the initialization lock. Another worker
    // may have initialized ORT since the probe, even at this exact path.
    if loaded
        .as_ref()
        .is_some_and(|lib| !lib.accepts(key, required))
    {
        return Err(InferenceError::RuntimeConflict);
    }
    let environment = match loaded.as_ref().and_then(|lib| lib.environment.as_ref()) {
        Some(environment) => environment.clone(),
        None => {
            // Beat/A2 retain their existing contract. On Windows, capture the
            // first load under a read lock if possible, otherwise leave its
            // identity unknown for all subsequent verified callers.
            let snapshot = if loaded.is_none() {
                local
                    .as_ref()
                    .and_then(|path| LocalRuntime::open_local(path, &|| false).ok())
            } else {
                None
            };
            // Check for a foreign module only after locking the candidate.
            let unknown = loaded.is_none() && preloaded();
            if required.is_some() && unknown {
                return Err(InferenceError::RuntimeConflict);
            }
            let locked = required.or(snapshot.as_ref());
            // Only an unattested Beat/A2 load may use its original canonical
            // path. Never retry a failed verified load via a drive letter.
            #[cfg(windows)]
            let library = locked.map_or(library, |runtime| runtime.loader_path.as_path());
            let builder = ort::init_from(library)
                .map_err(error)?
                .with_telemetry(false);
            // init_from installed the DLL even if Environment creation fails.
            // Never replace its identity with a later observation of the path.
            let lib = loaded.get_or_insert_with(|| LoadedLibrary {
                path: key.to_owned(),
                identity: locked
                    .filter(|runtime| !unknown && runtime.loaded_from_locked_path())
                    .map(|r| r.identity.clone()),
                environment: None,
            });
            if !lib.accepts(key, required) {
                return Err(InferenceError::RuntimeConflict);
            }
            let environment = builder.build().map_err(error)?;
            lib.environment = Some(environment.clone());
            environment
        }
    };
    drop(loaded);
    let builder = Session::builder(&environment)
        .map_err(error)?
        .with_intra_threads(threads.get())
        .map_err(error)?
        .with_inter_threads(1)
        .map_err(error)?
        .with_parallel_execution(false)
        .map_err(error)?;
    Ok((builder, environment))
}

pub(super) fn load(
    model: &Path,
    threads: Threads,
    runtime_library: Option<&Path>,
) -> Result<Box<dyn InferenceBackend>, InferenceError> {
    let (mut builder, environment) = builder(threads, runtime_library)?;
    let session = builder.commit_from_file(model).map_err(error)?;
    Ok(Box::new(OrtBackend {
        session,
        _environment: environment,
    }))
}

pub(super) fn load_bytes(
    model: &[u8],
    threads: Threads,
    runtime_library: Option<&Path>,
) -> Result<Box<dyn InferenceBackend>, InferenceError> {
    let (builder, environment) = builder(threads, runtime_library)?;
    let session = builder
        .with_intra_op_spinning(false)
        .map_err(error)?
        .with_inter_op_spinning(false)
        .map_err(error)?
        .commit_from_memory(model)
        .map_err(error)?;
    Ok(Box::new(OrtBackend {
        session,
        _environment: environment,
    }))
}

impl InferenceBackend for OrtBackend {
    fn infer(&mut self, input: &[f32]) -> Result<Vec<f32>, InferenceError> {
        validate_input(input)?;
        let input = Tensor::from_array(([1usize, 1, INPUT_LEN], input.to_vec())).map_err(error)?;
        let outputs = self.session.run(ort::inputs![input]).map_err(error)?;
        if outputs.len() != 1 {
            return Err(InferenceError::InvalidOutput);
        }
        let (shape, values) = outputs[0].try_extract_tensor::<f32>().map_err(error)?;
        if shape.as_ref() != [6, 1, 1, 2] {
            return Err(InferenceError::InvalidOutput);
        }
        validate_output(values.to_vec())
    }
}

// Run each first-load scenario with fresh process-wide ORT state. The parent
// removes the copied DLL after Windows unmaps it at child exit.
#[cfg(all(test, windows))]
pub(super) fn in_runtime_child(test: &str) -> bool {
    use std::{env, process::Command};

    const CHILD: &str = "DRDJ_H1_02_RUNTIME_CHILD";
    if env::var_os(CHILD).as_deref() == Some(std::ffi::OsStr::new(test)) {
        return true;
    }
    let temp = tempfile::tempdir().unwrap();
    let result = Command::new(env::current_exe().unwrap())
        .args(["--exact", test])
        .env(CHILD, test)
        .env("TMP", temp.path())
        .env("TEMP", temp.path())
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&result.stdout);
    assert!(
        result.status.success() && stdout.contains("1 passed"),
        "{stdout}{}",
        String::from_utf8_lossy(&result.stderr)
    );
    false
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn mapped_and_unknown_drives_are_rejected_before_path_lookup() {
        let temp = tempfile::tempdir().unwrap();
        let manifest = temp.path().join("spleeter-4stems.manifest");
        std::fs::write(&manifest, b"local").unwrap();
        let canonical = manifest.canonicalize().unwrap();
        // Substitute only the drive classification. Never connect to a real
        // share or depend on a particular mapped letter on the test machine.
        LocalFile::open(&manifest, 4096).unwrap();
        LocalFile::open(&canonical, 4096).unwrap();
        // A premature metadata lookup on the missing path would return NotFound.
        let missing = temp.path().join("missing").join("manifest");
        for path in [&manifest, &canonical, &missing] {
            for kind in [4, 0, 1] {
                // DRIVE_REMOTE, DRIVE_UNKNOWN, DRIVE_NO_ROOT_DIR
                let mut queried = false;
                let resolved = LocalPath::windows(
                    path,
                    |root| {
                        queried = true;
                        assert_eq!(&root[1..], &[b':' as u16, b'\\' as u16, 0]);
                        kind
                    },
                    |_| unreachable!("remote or unknown volume"),
                );
                assert!(queried);
                assert_eq!(resolved.err().unwrap().kind(), io::ErrorKind::InvalidInput);
            }
        }
        for path in [
            r"\\server\share\manifest",
            r"\\?\UNC\server\share\manifest",
            r"C:\parent\..\manifest",
            r"C:\parent. \manifest",
            r"C:\parent\manifest:stream",
        ] {
            assert!(
                LocalPath::windows(Path::new(path), |_| unreachable!(), |_| unreachable!())
                    .is_err()
            );
        }
    }

    #[test]
    fn import_retains_runtime_identity_across_dll_name_case() {
        use std::{env, fs};

        if !in_runtime_child(
            "ort_backend::tests::import_retains_runtime_identity_across_dll_name_case",
        ) {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let upper = dir.path().join("ONNXRUNTIME.DLL");
        let lower = dir.path().join("onnxruntime.dll");
        let dll = fs::read(env::var_os("DRDJ_ORT_LIBRARY").unwrap()).unwrap();
        // Create the uppercase name on disk so the import's canonicalization
        // also encounters it when recording the first load.
        fs::write(&upper, &dll).unwrap();
        let other = dir.path().join("other.dll");
        fs::hard_link(&upper, &other).unwrap();
        assert_eq!(
            LocalRuntime::open(&other, &|| false).err().unwrap().kind(),
            io::ErrorKind::InvalidInput
        );

        let threads = Threads::new(1).unwrap();
        let fixture = fs::read(env::var_os("DRDJ_ML_FIXTURE").unwrap()).unwrap();
        let mut import = load_bytes(&fixture, threads, Some(&upper)).unwrap();
        let hash = format!("{:x}", Sha256::digest(&dll));
        let first = LocalRuntime::open(&upper, &|| false).unwrap();
        let same = LocalRuntime::open(&lower, &|| false).unwrap();
        assert_ne!(first.path, same.path);
        assert_eq!(first.identity.file_id, same.identity.file_id);
        assert!(first.matches(&hash));
        assert!(same.matches(&hash));
        drop(same.builder(threads).unwrap());
        assert_eq!(import.infer(&[0.; INPUT_LEN]).unwrap().len(), OUTPUT_LEN);
    }

    #[test]
    fn drive_remap_after_probe_cannot_redirect_ort() {
        use std::{cell::Cell, env, fs};

        if !in_runtime_child("ort_backend::tests::drive_remap_after_probe_cannot_redirect_ort") {
            return;
        }
        // Model the two assignments with real volume-qualified directories.
        // Only drive lookup is simulated; do not change the user's DOS devices.
        let temp = tempfile::tempdir().unwrap();
        let directory = temp.path().canonicalize().unwrap();
        let root = LocalPath::resolve(&directory).unwrap().0;
        assert!(root
            .as_os_str()
            .as_encoded_bytes()
            .starts_with(br"\\?\Volume{"));
        let first = root.join("first");
        let second = root.join("second");
        fs::create_dir(&first).unwrap();
        fs::create_dir(&second).unwrap();
        let dll = fs::read(env::var_os("DRDJ_ORT_LIBRARY").unwrap()).unwrap();
        fs::write(first.join("onnxruntime.dll"), &dll).unwrap();
        fs::write(second.join("onnxruntime.dll"), b"invalid replacement").unwrap();
        // Force two different volume paths to the same file even when the
        // test host does not generate short names for temporary directories.
        let original = directory.join("first").join("onnxruntime.dll");
        let alias = directory.join("onnxruntime.dll");
        fs::hard_link(&original, &alias).unwrap();
        let mapping = Cell::new(first.as_path());
        let resolve = || {
            LocalPath::windows(
                Path::new(r"X:\onnxruntime.dll"),
                |_| 3,
                |_| Ok(mapping.get().to_owned()),
            )
            .unwrap()
        };
        let pinned = LocalRuntime::open_local(&resolve(), &|| false).unwrap();
        let hash = format!("{:x}", Sha256::digest(&dll));
        assert!(pinned.matches(&hash));
        mapping.set(&second);
        let replacement = LocalRuntime::open_local(&resolve(), &|| false).unwrap();
        assert!(!replacement.matches(&hash));
        // Check the loader's device name independently of the volume key.
        // Resolving both names back to DOS is only a test oracle.
        assert!(pinned
            .loader_path
            .as_os_str()
            .as_encoded_bytes()
            .starts_with(br"\\.\GLOBALROOT\Device\"));
        assert_eq!(
            pinned.loader_path.canonicalize().unwrap(),
            original.canonicalize().unwrap()
        );
        assert_ne!(pinned.loader_path, replacement.loader_path);

        let threads = Threads::new(1).unwrap();
        drop(pinned.builder(threads).unwrap());
        assert_eq!(pinned.path, first.join("onnxruntime.dll"));
        assert!(pinned.loaded_from_locked_path());
        assert!(pinned.matches(&hash));
        let same = LocalRuntime::open(&alias, &|| false).unwrap();
        assert_ne!(pinned.path, same.path);
        assert_eq!(pinned.identity.file_id, same.identity.file_id);
        assert!(same.matches(&hash));
        drop(same.builder(threads).unwrap());
        drop(builder(threads, Some(&alias)).unwrap());
        assert!(matches!(
            replacement.builder(threads),
            Err(InferenceError::RuntimeConflict)
        ));
        // Exercise both calls made by Beat's builder with the synthetic graph,
        // then A2 inference via the ordinary drive path.
        let fixture = fs::read(env::var_os("DRDJ_ML_FIXTURE").unwrap()).unwrap();
        for _ in 0..2 {
            let (session, _env) = builder(threads, Some(&original)).unwrap();
            let _graph = session
                .with_intra_op_spinning(false)
                .unwrap()
                .with_inter_op_spinning(false)
                .unwrap()
                .commit_from_memory(&fixture)
                .unwrap();
        }
        let changed = directory.join("second").join("onnxruntime.dll");
        assert!(matches!(
            builder(threads, Some(&changed)),
            Err(InferenceError::RuntimeConflict)
        ));
        let mut backend = load_bytes(&fixture, threads, Some(&original)).unwrap();
        assert_eq!(backend.infer(&[0.; INPUT_LEN]).unwrap().len(), OUTPUT_LEN);
    }

    #[test]
    fn preloaded_runtime_is_rejected_even_with_matching_file_and_hash() {
        use std::{env, fs};

        if !in_runtime_child(
            "ort_backend::tests::preloaded_runtime_is_rejected_even_with_matching_file_and_hash",
        ) {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("onnxruntime.dll");
        let dll = fs::read(env::var_os("DRDJ_ORT_LIBRARY").unwrap()).unwrap();
        fs::write(&path, &dll).unwrap();
        let candidate = LocalRuntime::open(&path, &|| false).unwrap();
        let hash = format!("{:x}", Sha256::digest(&dll));
        assert!(candidate.matches(&hash));

        // Simulate another ORT client loading this very file between the
        // probe and the first session, outside our initialization mutex.
        let _foreign = ort::init_from(candidate.loader_path.as_path()).unwrap();
        assert!(preloaded());
        assert!(!candidate.matches(&hash));
        assert!(matches!(
            candidate.builder(Threads::new(1).unwrap()),
            Err(InferenceError::RuntimeConflict)
        ));
    }

    #[test]
    fn unverified_first_load_cannot_inherit_a_later_probe() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("onnxruntime.dll");
        std::fs::write(&path, b"current runtime").unwrap();
        let current = LocalRuntime::open(&path, &|| false).unwrap();
        // init_from can have installed the module before environment creation failed.
        let unknown = LoadedLibrary {
            path: current.path.clone(),
            identity: None,
            environment: None,
        };
        assert!(unknown.accepts(&current.path, None));
        assert!(!unknown.accepts(&current.path, Some(&current)));
    }
}
