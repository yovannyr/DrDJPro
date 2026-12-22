//! projectM 4.1.8 explicitly binds DRAW_FRAMEBUFFER 0. Give it a private
//! default framebuffer (pbuffer), isolated from every Slint context and GL
//! state. Resizing replaces just the drawable, preserving preset resources.
use glow::HasContext;
use glutin::{
    config::{Api, Config, ConfigSurfaceTypes, ConfigTemplateBuilder, GetGlConfig},
    context::{ContextApi, ContextAttributesBuilder, PossiblyCurrentContext, Robustness, Version},
    display::{Display, DisplayFeatures, GetGlDisplay},
    prelude::*,
    surface::{PbufferSurface, Surface, SurfaceAttributesBuilder},
};
use std::num::NonZeroU32;

pub(super) const INITIAL_SIZE: u32 = 64;
type ResetStatus = unsafe extern "system" fn() -> u32;
#[cfg(windows)]
type QueryPbuffer = unsafe extern "system" fn(*const std::ffi::c_void, i32, *mut i32) -> i32;

pub(super) struct Target {
    gl: glow::Context,
    reset_status: Option<ResetStatus>,
    #[cfg(windows)]
    query_pbuffer: Option<QueryPbuffer>,
    context: PossiblyCurrentContext,
    surface: Surface<PbufferSurface>,
    dimensions: (u32, u32),
    #[cfg(windows)]
    _window: crate::windows::Window,
}

#[cfg(windows)]
fn pbuffer_query(display: &Display) -> Option<QueryPbuffer> {
    let address = display.get_proc_address(c"wglQueryPbufferARB");
    match address as isize {
        -1..=3 => None,
        // SAFETY: WGL_ARB_pbuffer specifies WINAPI, HPBUFFERARB, int, int* and BOOL.
        _ => Some(unsafe { std::mem::transmute::<*const std::ffi::c_void, QueryPbuffer>(address) }),
    }
}

#[cfg(windows)]
fn check_pbuffer(query: impl FnOnce(i32, &mut i32) -> i32) -> Result<(), String> {
    const WGL_PBUFFER_LOST_ARB: i32 = 0x2036;
    let mut lost = 1;
    if query(WGL_PBUFFER_LOST_ARB, &mut lost) == 0 {
        return Err("Cannot query projectM WGL pbuffer".into());
    }
    if lost != 0 {
        return Err("projectM WGL pbuffer lost".into());
    }
    Ok(())
}

// GL 3.3 with ARB_robustness reports resets through this entry point.
// GL_CONTEXT_LOST from glGetError alone only covers newer GL/KHR drivers.
fn reset_status(display: &Display, gl: &glow::Context) -> Option<ResetStatus> {
    let version = gl.version();
    let name = if (version.major, version.minor) >= (4, 5)
        || gl.supported_extensions().contains("GL_KHR_robustness")
    {
        c"glGetGraphicsResetStatus"
    } else if gl.supported_extensions().contains("GL_ARB_robustness") {
        c"glGetGraphicsResetStatusARB"
    } else {
        return None;
    };
    let address = display.get_proc_address(name);
    match address as isize {
        // WGL can return sentinels in addition to NULL for missing symbols.
        -1..=3 => None,
        // SAFETY: both variants have the same GL ABI, returning GLenum.
        _ => Some(unsafe { std::mem::transmute::<*const std::ffi::c_void, ResetStatus>(address) }),
    }
}

fn surface(config: &Config, width: u32, height: u32) -> Result<Surface<PbufferSurface>, String> {
    let attrs = SurfaceAttributesBuilder::<PbufferSurface>::new().build(
        NonZeroU32::new(width).ok_or("Zero width")?,
        NonZeroU32::new(height).ok_or("Zero height")?,
    );
    // SAFETY: config belongs to the same display and accepts pbuffers.
    let result = unsafe { config.display().create_pbuffer_surface(config, &attrs) }
        .map_err(|e| format!("OpenGL surface {width}x{height}: {e}"))?;
    if result.width() != Some(width) || result.height() != Some(height) {
        return Err(format!("OpenGL surface size mismatch for {width}x{height}"));
    }
    Ok(result)
}

#[cfg(target_os = "linux")]
fn egl_display() -> Result<Display, String> {
    use glutin::api::egl::{device::Device, display::Display as EglDisplay};
    Device::query_devices()
        .map_err(|e| format!("EGL devices: {e}"))?
        // SAFETY: offscreen only, use a device provided by this EGL with no
        // borrowed Wayland or X11 connection from the UI.
        .find_map(|device| unsafe { EglDisplay::with_device(&device, None) }.ok())
        .map(Display::Egl)
        .ok_or_else(|| "No EGL device for projectM".into())
}

impl Target {
    pub(super) fn new() -> Result<Self, String> {
        #[cfg(windows)]
        let window = crate::windows::Window::create()?;
        #[cfg(windows)]
        let (display, handle) = {
            use glutin::display::DisplayApiPreference;
            use raw_window_handle::{RawDisplayHandle, WindowsDisplayHandle};
            let handle = Some(window.handle());
            // SAFETY: the dummy HWND and module outlive this entire display.
            let display = unsafe {
                Display::new(
                    RawDisplayHandle::Windows(WindowsDisplayHandle::new()),
                    DisplayApiPreference::Wgl(handle),
                )
            }
            .map_err(|e| format!("WGL display: {e}"))?;
            (display, handle)
        };
        #[cfg(target_os = "linux")]
        let (display, handle) = (egl_display()?, None);
        let mut template = ConfigTemplateBuilder::new()
            .with_api(Api::OPENGL)
            .with_single_buffering(true)
            .with_surface_type(ConfigSurfaceTypes::PBUFFER);
        if let Some(window) = handle {
            template = template.compatible_with_native_window(window);
        }
        // SAFETY: handles are owned by this target or EGL itself.
        let config = unsafe { display.find_configs(template.build()) }
            .map_err(|e| format!("OpenGL configurations: {e}"))?
            .next()
            .ok_or("No OpenGL pbuffer configuration")?;
        let mut attrs = ContextAttributesBuilder::new()
            .with_context_api(ContextApi::OpenGl(Some(Version::new(3, 3))));
        if display
            .supported_features()
            .contains(DisplayFeatures::CONTEXT_ROBUSTNESS)
        {
            attrs = attrs.with_robustness(Robustness::RobustLoseContextOnReset);
        }
        let surface = surface(&config, INITIAL_SIZE, INITIAL_SIZE)?;
        // SAFETY: matching display, config and owned handle. Only this worker
        // thread will use the context (PossiblyCurrentContext is !Send).
        let context = unsafe { display.create_context(&config, &attrs.build(handle)) }
            .and_then(|context| context.make_current(&surface))
            .map_err(|e| format!("OpenGL 3.3 context: {e}"))?;
        // SAFETY: this display owns the current GL context and outlives glow.
        let gl = unsafe {
            glow::Context::from_loader_function_cstr(|name| display.get_proc_address(name))
        };
        let target = Self {
            reset_status: reset_status(&display, &gl),
            #[cfg(windows)]
            query_pbuffer: pbuffer_query(&display),
            gl,
            context,
            surface,
            dimensions: (INITIAL_SIZE, INITIAL_SIZE),
            #[cfg(windows)]
            _window: window,
        };
        let version = target.gl.version();
        if version.is_embedded || (version.major, version.minor) < (3, 3) {
            return Err(format!(
                "projectM needs desktop OpenGL 3.3, found {version:?}"
            ));
        }
        target.check()?;
        Ok(target)
    }

    pub(super) fn bind_for_teardown(&self) -> bool {
        self.context.is_current() || self.context.make_current(&self.surface).is_ok()
    }

    pub(super) fn check(&self) -> Result<(), String> {
        if !self.context.is_current() {
            return Err("projectM OpenGL context is no longer current".into());
        }
        // A display mode change can invalidate just the WGL pbuffer even
        // while GL remains healthy. Check the current drawable on both sides
        // of read_pixels so a lost frame never reaches the presentation path.
        #[cfg(windows)]
        {
            use glutin::surface::{AsRawSurface, RawSurface};
            let query = self.query_pbuffer.ok_or("Missing wglQueryPbufferARB")?;
            let handle = match self.surface.raw_surface() {
                RawSurface::Wgl(handle) if !handle.is_null() => handle,
                _ => return Err("Missing projectM WGL pbuffer".into()),
            };
            // SAFETY: this live Surface<PbufferSurface> provides HPBUFFERARB,
            // including after replacement on resize. The output is writable.
            check_pbuffer(|attribute, value| unsafe { query(handle, attribute, value) })?;
        }
        // SAFETY: this entry point belongs to our current context.
        if self
            .reset_status
            .is_some_and(|status| unsafe { status() } != glow::NO_ERROR)
        {
            return Err("projectM OpenGL context lost after device reset".into());
        }
        // SAFETY: this private GL context is current.
        match unsafe { self.gl.get_error() } {
            glow::NO_ERROR => Ok(()),
            glow::CONTEXT_LOST => Err("projectM OpenGL context lost".into()),
            code => Err(format!("projectM OpenGL error 0x{code:04x}")),
        }
    }

    pub(super) fn resize(&mut self, width: u32, height: u32) -> Result<bool, String> {
        if self.dimensions == (width, height) {
            return Ok(false);
        }
        let next = surface(&self.context.config(), width, height)?;
        self.context
            .make_current(&next)
            .map_err(|e| format!("OpenGL resize: {e}"))?;
        self.surface = next;
        self.dimensions = (width, height);
        Ok(true)
    }

    pub(super) fn read(&self, rgb: &mut [u8]) -> Result<(), String> {
        self.check()?;
        let (width, height) = self.dimensions;
        let stride = width as usize * 3;
        if rgb.len() != stride * height as usize {
            return Err("Incorrect projectM RGB buffer size".into());
        }
        // SAFETY: ensure tightly packed rows even at odd widths. Explicitly
        // unbind any PBO, reset all relevant offsets and bind the pbuffer for
        // reading, since projectM can leave an internal FBO bound for READ.
        unsafe {
            let gl = &self.gl;
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, None);
            gl.bind_buffer(glow::PIXEL_PACK_BUFFER, None);
            gl.pixel_store_i32(glow::PACK_ROW_LENGTH, 0);
            gl.pixel_store_i32(glow::PACK_SKIP_ROWS, 0);
            gl.pixel_store_i32(glow::PACK_SKIP_PIXELS, 0);
            gl.pixel_store_i32(glow::PACK_ALIGNMENT, 1);
            gl.read_pixels(
                0,
                0,
                width as i32,
                height as i32,
                glow::RGB,
                glow::UNSIGNED_BYTE,
                glow::PixelPackData::Slice(Some(rgb)),
            );
        }
        self.check()?;
        flip_rows(rgb, stride);
        Ok(())
    }
}

impl Drop for Target {
    fn drop(&mut self) {
        let _ = self.context.make_not_current_in_place();
    }
}

fn flip_rows(rgb: &mut [u8], stride: usize) {
    let half = rgb.len() / stride / 2;
    let (top, bottom) = rgb.split_at_mut(half * stride);
    for (a, b) in top
        .chunks_exact_mut(stride)
        .zip(bottom.rchunks_exact_mut(stride))
    {
        a.swap_with_slice(b);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn wgl_requires_positive_confirmation_that_the_pbuffer_is_valid() {
        assert!(check_pbuffer(|attribute, lost| {
            assert_eq!(attribute, 0x2036);
            *lost = 0;
            1
        })
        .is_ok());
        assert!(check_pbuffer(|_, lost| {
            *lost = 0;
            0
        })
        .is_err());
        assert!(check_pbuffer(|_, lost| {
            *lost = 1;
            1
        })
        .is_err());
        assert!(check_pbuffer(|_, _| 1).is_err());
    }

    #[test]
    fn top_down_rgb_preserves_channel_order_and_odd_middle_row() {
        let mut frame = [7, 8, 9, 4, 5, 6, 1, 2, 3];
        flip_rows(&mut frame, 3);
        assert_eq!(frame, [1, 2, 3, 4, 5, 6, 7, 8, 9]);
        flip_rows(&mut frame[..6], 3);
        assert_eq!(&frame[..6], &[4, 5, 6, 1, 2, 3]);
    }

    #[test]
    #[ignore = "requires native OpenGL 3.3"]
    fn native_pbuffer_reads_top_row_first_and_detects_detachment() -> Result<(), String> {
        let mut target = Target::new()?;
        target.resize(17, 7)?;
        let mut rgb = [0; 17 * 7 * 3];
        // SAFETY: private context on this thread. Paint the top row red
        // and the rest blue, using GL's lower-left origin.
        unsafe {
            let gl = &target.gl;
            eprintln!(
                "{} / {}",
                gl.get_parameter_string(glow::RENDERER),
                gl.get_parameter_string(glow::VERSION)
            );
            gl.clear_color(0.0, 0.0, 1.0, 1.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
            gl.enable(glow::SCISSOR_TEST);
            gl.scissor(0, 6, 17, 1);
            gl.clear_color(1.0, 0.0, 0.0, 1.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
        }
        target.read(&mut rgb)?;
        let (pixels, _) = rgb.as_chunks::<3>();
        assert_eq!(&pixels[..17], &[[255, 0, 0]; 17]);
        assert_eq!(&pixels[17..], &[[0, 0, 255]; 17 * 6]);
        target
            .context
            .make_not_current_in_place()
            .map_err(|e| e.to_string())?;
        assert!(target.check().is_err());
        assert!(target.bind_for_teardown());
        target.check()?;
        #[cfg(windows)]
        {
            // Simulate loss during the GPU transfer without changing the
            // desktop's real display mode or invalidating the GL context.
            unsafe extern "system" fn lose_on_second_query(
                _: *const std::ffi::c_void,
                _: i32,
                lost: *mut i32,
            ) -> i32 {
                use std::sync::atomic::{AtomicBool, Ordering};
                static AFTER_FIRST: AtomicBool = AtomicBool::new(false);
                // SAFETY: check_pbuffer supplies a writable, live i32.
                unsafe { *lost = i32::from(AFTER_FIRST.swap(true, Ordering::Relaxed)) };
                1
            }
            target.query_pbuffer = Some(lose_on_second_query);
            assert_eq!(
                target.read(&mut rgb).unwrap_err(),
                "projectM WGL pbuffer lost"
            );
            assert!(target.context.is_current());
        }
        Ok(())
    }
}
