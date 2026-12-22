//! Narrow bindings to src/api/include/projectM-4 in libprojectM 4.1.8.
use libloading::Library;
use std::{
    ffi::{c_char, c_void, CStr, CString},
    path::{Path, PathBuf},
    ptr::{self, NonNull},
};

#[cfg(windows)]
pub(super) const LIBRARY_NAME: &str = "projectM-4.dll";
#[cfg(target_os = "linux")]
pub(super) const LIBRARY_NAME: &str = "libprojectM-4.so.4";
#[cfg(windows)]
pub(super) const GLEW: &str = "glew32.dll";

type Handle = *mut c_void;
type Failure = unsafe extern "C" fn(*const c_char, *const c_char, *mut c_void);

pub(super) struct Instance {
    handle: NonNull<c_void>,
    destroy: unsafe extern "C" fn(Handle),
    set_paths: unsafe extern "C" fn(Handle, *const *const c_char, usize),
    set_callback: unsafe extern "C" fn(Handle, Option<Failure>, *mut c_void),
    load_data: unsafe extern "C" fn(Handle, *const c_char, bool),
    set_size: unsafe extern "C" fn(Handle, usize, usize),
    add_pcm: unsafe extern "C" fn(Handle, *const f32, u32, i32),
    draw: unsafe extern "C" fn(Handle),
    pcm: Vec<f32>,
    texture_dir: Option<PathBuf>,
    // Stable callback storage for the lifetime of the native instance.
    failure: Box<Option<String>>,
    // Keep every resolved function (and on Windows its imported GLEW) live.
    _library: Library,
}

#[cfg(windows)]
unsafe fn open(path: &Path) -> Result<Library, String> {
    use libloading::os::windows::{
        Library as Dll, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32,
    };
    // SAFETY: the absolute path names the trusted application runtime. Limit
    // its dependencies to the same directory and the Windows system directory.
    let dll = unsafe {
        Dll::load_with_flags(
            path,
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
    }
    .map_err(|e| format!("{}: {e}", path.display()))?;
    // projectM uses shared GLEW entry points but does not initialize them.
    // Open only the dependency it actually loaded, never another copy on PATH.
    let glew = Dll::open_already_loaded(path.with_file_name(GLEW))
        .map_err(|e| format!("projectM requires shared {GLEW} in its directory: {e}"))?;
    // SAFETY: GLEWAPIENTRY uses the system ABI. A private context is current,
    // and the renderer lease serializes GLEW's process-wide dispatch table.
    unsafe {
        let init = glew
            .get::<unsafe extern "system" fn() -> u32>(c"glewInit")
            .map_err(|e| format!("glewInit: {e}"))?;
        let status = init();
        if status != 0 {
            return Err(format!("glewInit failed ({status})"));
        }
    }
    Ok(dll.into())
}

#[cfg(target_os = "linux")]
unsafe fn open(path: &Path) -> Result<Library, String> {
    // SAFETY: absolute path to the configured, trusted application runtime.
    unsafe { Library::new(path) }.map_err(|e| format!("{}: {e}", path.display()))
}

unsafe extern "C" fn failed(_: *const c_char, message: *const c_char, data: *mut c_void) {
    // SAFETY: projectM invokes the callback synchronously from load_preset_data.
    // The string belongs to the C++ exception and expires on callback return.
    unsafe {
        let error = &mut *data.cast::<Option<String>>();
        let detail = (!message.is_null()).then(|| CStr::from_ptr(message).to_string_lossy());
        // The 4.1.8 parser's C++ exceptions do not override std::exception::what().
        *error = Some(match detail.as_deref() {
            None | Some("" | "Unknown exception" | "std::exception") => {
                "projectM rejected the preset".into()
            }
            Some(detail) => format!("projectM rejected the preset ({detail})"),
        });
    }
}

impl Instance {
    /// The caller holds the exclusive renderer lease and keeps its GL context
    /// current on this thread until destroy, including all intervening calls.
    pub(super) unsafe fn create(path: &Path) -> Result<Self, String> {
        // SAFETY: declarations match the projectM 4 C ABI. Resolve every
        // symbol and validate the ABI before allocating the native instance.
        unsafe {
            let library = open(path)?;
            unsafe fn symbol<T: Copy>(library: &Library, name: &CStr) -> Result<T, String> {
                unsafe { library.get::<T>(name) }
                    .map(|symbol| *symbol)
                    .map_err(|e| format!("{}: {e}", name.to_string_lossy()))
            }
            let version: unsafe extern "C" fn(*mut i32, *mut i32, *mut i32) =
                symbol(&library, c"projectm_get_version_components")?;
            let (mut major, mut minor, mut patch) = (0, 0, 0);
            version(&mut major, &mut minor, &mut patch);
            if major != 4 {
                return Err(format!(
                    "Expected projectM 4, found {major}.{minor}.{patch}"
                ));
            }
            let max_samples: unsafe extern "C" fn() -> u32 =
                symbol(&library, c"projectm_pcm_get_max_samples")?;
            let frames = max_samples();
            if !(1..=65536).contains(&frames) {
                return Err(format!("Invalid projectM PCM capacity ({frames})"));
            }
            let create: unsafe extern "C" fn() -> Handle = symbol(&library, c"projectm_create")?;
            let lock: unsafe extern "C" fn(Handle, bool) =
                symbol(&library, c"projectm_set_preset_locked")?;
            let instance = Self {
                destroy: symbol(&library, c"projectm_destroy")?,
                set_paths: symbol(&library, c"projectm_set_texture_search_paths")?,
                set_callback: symbol(
                    &library,
                    c"projectm_set_preset_switch_failed_event_callback",
                )?,
                load_data: symbol(&library, c"projectm_load_preset_data")?,
                set_size: symbol(&library, c"projectm_set_window_size")?,
                add_pcm: symbol(&library, c"projectm_pcm_add_float")?,
                draw: symbol(&library, c"projectm_opengl_render_frame")?,
                pcm: vec![0.0; frames as usize * 2],
                texture_dir: None,
                failure: Box::default(),
                handle: NonNull::new(create()).ok_or("projectM initialization failed")?,
                _library: library,
            };
            lock(instance.handle.as_ptr(), true);
            Ok(instance)
        }
    }

    pub(super) fn load(&mut self, data: &str, dir: &Path) -> Result<(), String> {
        if data.is_empty() || data.len() > 1024 * 1024 {
            return Err("Invalid projectM preset size (1 MiB maximum)".into());
        }
        let data = CString::new(data).map_err(|_| "NUL in projectM preset")?;
        let handle = self.handle.as_ptr();
        if self.texture_dir.as_deref() != Some(dir) {
            let path = CString::new(dir.to_str().ok_or("Invalid UTF-8 texture path")?)
                .map_err(|_| "NUL in texture path")?;
            // An empty path denotes a bundled textureless preset. Supply zero
            // search roots, never a current-directory fallback.
            let count = usize::from(!dir.as_os_str().is_empty());
            // SAFETY: projectM copies each path into a std::string before returning.
            unsafe { (self.set_paths)(handle, &path.as_ptr(), count) };
            self.texture_dir = Some(dir.to_owned());
        }
        // SAFETY: synchronous call on the instance owner with a current context.
        // Unregister before inspecting the result, even on rejection.
        unsafe {
            (self.set_callback)(
                handle,
                Some(failed),
                ptr::from_mut(self.failure.as_mut()).cast(),
            );
            (self.load_data)(handle, data.as_ptr(), false);
            (self.set_callback)(handle, None, ptr::null_mut());
        }
        self.failure.take().map_or(Ok(()), Err)
    }

    pub(super) fn resize(&mut self, width: u32, height: u32) {
        // SAFETY: the private framebuffer already has these dimensions.
        unsafe { (self.set_size)(self.handle.as_ptr(), width as usize, height as usize) };
    }

    pub(super) fn render(&mut self, pcm: &[f32]) {
        const PROJECTM_STEREO: i32 = 2;
        fill_audio_window(&mut self.pcm, pcm);
        // SAFETY: projectM copies interleaved LR synchronously, count is in
        // stereo frames. The renderer has made its context current.
        unsafe {
            let handle = self.handle.as_ptr();
            (self.add_pcm)(
                handle,
                self.pcm.as_ptr(),
                (self.pcm.len() / 2) as u32,
                PROJECTM_STEREO,
            );
            (self.draw)(handle);
        }
    }

    /// Called once by the owner while its GL context is current.
    pub(super) unsafe fn destroy(&mut self) {
        unsafe { (self.destroy)(self.handle.as_ptr()) };
    }
}

// projectM analyzes the newest 576 stereo frames in 4.1.8. Replace its entire
// window on each draw so a short or missing block cannot replay stale audio.
fn fill_audio_window(window: &mut [f32], pcm: &[f32]) {
    let newest = &pcm[pcm.len().saturating_sub(window.len())..];
    let (silence, samples) = window.split_at_mut(window.len() - newest.len());
    silence.fill(0.0);
    for (out, &sample) in samples.iter_mut().zip(newest) {
        *out = if sample.is_finite() {
            sample.clamp(-1.0, 1.0)
        } else {
            0.0
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_newest_lr_frames_and_replaces_missing_samples_with_silence() {
        let mut window = [0.0; 4];
        fill_audio_window(&mut window, &[0.2, 0.3, -0.5, 0.25, 1.7, -2.0]);
        assert_eq!(window, [-0.5, 0.25, 1.0, -1.0]);
        fill_audio_window(&mut window, &[f32::NAN, 0.7]);
        assert_eq!(window, [0.0, 0.0, 0.0, 0.7]);
        fill_audio_window(&mut window, &[]);
        assert_eq!(window, [0.0; 4]);
    }
}
