use crate::{
    context::{Target, INITIAL_SIZE},
    native::{Instance, LIBRARY_NAME},
};
use std::{
    env,
    mem::ManuallyDrop,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, TryLockError},
};

// GLEW uses a process-wide dispatch table. Never initialize two workers
// concurrently, even if a session is closed while a preset is still loading.
static OWNER: Mutex<()> = Mutex::new(());

fn configured_path(path: Option<PathBuf>) -> Result<PathBuf, String> {
    match path {
        // Windows LoadLibraryExW with DLL_LOAD_DIR requires native separators.
        Some(path) if path.is_absolute() => std::path::absolute(path).map_err(|e| e.to_string()),
        Some(_) => Err("DRDJ_PROJECTM_LIBRARY requires an absolute path".into()),
        None => env::current_exe()
            .map(|exe| exe.with_file_name(LIBRARY_NAME))
            .map_err(|e| format!("Cannot locate {LIBRARY_NAME}: {e}")),
    }
}

fn library_path() -> Result<PathBuf, String> {
    let path = configured_path(env::var_os("DRDJ_PROJECTM_LIBRARY").map(PathBuf::from))?;
    if !path.is_file() {
        return Err(format!("Missing projectM library: {}", path.display()));
    }
    #[cfg(windows)]
    if !path.with_file_name(crate::native::GLEW).is_file() {
        return Err(format!("Missing {} beside projectM", crate::native::GLEW));
    }
    Ok(path)
}

/// Check installation paths. Loading native code and testing the graphics
/// device are deferred until the render worker is started.
pub fn availability() -> Result<(), String> {
    library_path().map(|_| ())
}

/// A thread-bound projectM instance with a private OpenGL target. Create,
/// render and drop on one dedicated worker thread with no UI context.
///
/// If the driver permanently revokes the context, the native instance and
/// its library remain allocated until process exit. Older projectM 4 builds
/// can keep a native worker alive until the GL-dependent destructor runs.
pub struct Renderer {
    instance: ManuallyDrop<Instance>,
    target: Target,
    loaded: bool,
    _owner: MutexGuard<'static, ()>,
}

impl Renderer {
    /// Open the configured projectM 4 runtime. Only one renderer can be live.
    pub fn new() -> Result<Self, String> {
        let path = library_path()?;
        let owner = match OWNER.try_lock() {
            Ok(guard) => guard,
            // The lock protects no data. A crashed worker has relinquished
            // ownership and must not permanently block explicit retry.
            Err(TryLockError::Poisoned(error)) => error.into_inner(),
            Err(TryLockError::WouldBlock) => {
                return Err("A projectM renderer is already active".into())
            }
        };
        let target = Target::new()?;
        // SAFETY: sole renderer, current private GL context, absolute trusted
        // library path. The instance is destroyed before the target in Drop.
        let mut instance = unsafe { Instance::create(&path)? };
        instance.resize(INITIAL_SIZE, INITIAL_SIZE);
        let renderer = Self {
            instance: ManuallyDrop::new(instance),
            target,
            loaded: false,
            _owner: owner,
        };
        renderer.target.check()?;
        Ok(renderer)
    }

    /// Load trusted MilkDrop text, resolving textures in the preset directory.
    /// Failed loads block further output until a preset succeeds.
    pub fn load(&mut self, data: &str, texture_dir: &Path) -> Result<(), String> {
        self.try_preset(data, texture_dir)?.map_err(|e| e.0)
    }

    /// Outer errors require recreating the graphics context. Only an inner
    /// rejection may be skipped when scanning a folder for a usable preset.
    pub fn try_preset(
        &mut self,
        data: &str,
        texture_dir: &Path,
    ) -> Result<Result<(), crate::Rejected>, String> {
        self.loaded = false;
        self.target.check()?;
        let result = self.instance.load(data, texture_dir);
        self.target.check()?;
        self.loaded = result.is_ok();
        Ok(result.map_err(crate::Rejected))
    }

    /// Render new 44.1 kHz interleaved stereo PCM, or silence for an empty
    /// slice. On success `rgb` contains tightly packed top-down RGB8 at the
    /// physical display size. Discard output and recreate on graphics errors.
    pub fn render(
        &mut self,
        width: u32,
        height: u32,
        pcm: &[f32],
        rgb: &mut Vec<u8>,
    ) -> Result<(), String> {
        if !self.loaded {
            return Err("No active projectM preset".into());
        }
        if !pcm.len().is_multiple_of(2) {
            return Err("Incomplete stereo frame for projectM".into());
        }
        let bytes = buffer_len(width, height)?;
        self.target.check()?;
        if self.target.resize(width, height)? {
            self.instance.resize(width, height);
        }
        rgb.try_reserve_exact(bytes.saturating_sub(rgb.len()))
            .map_err(|e| e.to_string())?;
        rgb.resize(bytes, 0);
        self.instance.render(pcm);
        self.target.read(rgb)
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        // If rebinding fails we cannot run projectm_destroy. Keep the module
        // and callback storage alive with the abandoned native instance.
        if self.target.bind_for_teardown() {
            // SAFETY: sole owner, same thread and context as at initialization.
            // Destroy (including joining any native worker) before unloading.
            // No subsequent access, and ManuallyDrop prevents a second drop.
            unsafe {
                self.instance.destroy();
                ManuallyDrop::drop(&mut self.instance);
            }
        }
    }
}

pub(super) fn buffer_len(width: u32, height: u32) -> Result<usize, String> {
    if !(1..=8192).contains(&width)
        || !(1..=8192).contains(&height)
        || width * height > 32 * 1024 * 1024
    {
        return Err(format!("Unsupported projectM dimensions {width}x{height}"));
    }
    Ok((width * height * 3) as usize)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_never_falls_back_to_search_path_or_working_directory() {
        assert!(configured_path(Some(PathBuf::from(LIBRARY_NAME))).is_err());
        let exe = env::current_exe().unwrap();
        assert_eq!(
            configured_path(None).unwrap(),
            exe.with_file_name(LIBRARY_NAME)
        );
        assert_eq!(configured_path(Some(exe.clone())).unwrap(), exe);
    }

    #[test]
    fn rgb_bounds_include_8k_and_reject_invalid_geometry_before_allocation() {
        assert_eq!(buffer_len(1919, 1079), Ok(1919 * 1079 * 3));
        assert_eq!(buffer_len(7680, 4320), Ok(7680 * 4320 * 3));
        assert!(buffer_len(1, 0).is_err());
        assert!(buffer_len(0, 1).is_err());
        assert!(buffer_len(8192, 8192).is_err());
        assert!(buffer_len(u32::MAX, u32::MAX).is_err());
    }
}
