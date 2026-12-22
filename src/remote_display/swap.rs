//! Let the visualizer pace the auxiliary WGL drawable. Waiting for the desktop's
//! swap interval as well can stall both Slint windows on a shared UI thread.
//! WGL_EXT_swap_control is per window. No driver-wide or main-window changes.
use crate::RemoteDisplayWindow;
use slint::{ComponentHandle, GraphicsAPI, RenderingState};

#[derive(Default)]
struct Interval {
    original: Option<i32>,
    attempted: bool,
}

impl Interval {
    fn update(&mut self, visual: bool, get: impl FnOnce() -> i32, set: impl FnOnce(i32) -> bool) {
        if visual && !self.attempted {
            self.attempted = true;
            let previous = get();
            if previous != 0 && set(0) {
                self.original = Some(previous);
            }
        } else if !visual {
            self.attempted = false;
            if let Some(previous) = self.original {
                if set(previous) {
                    self.original = None;
                }
            }
        }
    }
}

#[link(name = "opengl32")]
unsafe extern "system" {
    fn wglGetCurrentDC() -> HDC;
    fn wglGetProcAddress(name: *const std::ffi::c_char) -> *const std::ffi::c_void;
}

use std::ffi::{c_void, CStr};
use windows::Win32::Graphics::Gdi::{WindowFromDC, HDC};

fn address(name: &CStr) -> Option<*const c_void> {
    // SAFETY: always a NUL-terminated static function name, on the WGL thread.
    let p = unsafe { wglGetProcAddress(name.as_ptr()) };
    ((p as usize) > 3 && p as isize != -1).then_some(p)
}

fn supports_swap_control(extensions: &[u8]) -> bool {
    extensions
        .split(|&v| v == b' ')
        .any(|name| name == b"WGL_EXT_swap_control")
}

fn apply(hwnd: isize, interval: &mut Interval, visual: bool) -> Option<()> {
    // SAFETY: the HDC belongs to the calling thread's current WGL context.
    // EGL or unrelated drawables must keep their own presentation settings.
    let dc = unsafe { wglGetCurrentDC() };
    if dc.0 == 0 || hwnd == 0 || unsafe { WindowFromDC(dc) }.0 != hwnd {
        return None;
    }
    // SAFETY: extension queries use their respective WINAPI signatures.
    // A non-null result is a driver-owned NUL-terminated list for this context.
    let names = unsafe {
        if let Some(p) = address(c"wglGetExtensionsStringARB") {
            let query: unsafe extern "system" fn(HDC) -> *const std::ffi::c_char =
                std::mem::transmute(p);
            query(dc)
        } else {
            let p = address(c"wglGetExtensionsStringEXT")?;
            let query: unsafe extern "system" fn() -> *const std::ffi::c_char =
                std::mem::transmute(p);
            query()
        }
    };
    if names.is_null() || !supports_swap_control(unsafe { CStr::from_ptr(names) }.to_bytes()) {
        return None;
    }
    // SAFETY: WGL_EXT_swap_control is advertised for this drawable. Resolve
    // both WINAPI functions anew and use them only within this callback.
    unsafe {
        let get: unsafe extern "system" fn() -> i32 =
            std::mem::transmute(address(c"wglGetSwapIntervalEXT")?);
        let set: unsafe extern "system" fn(i32) -> i32 =
            std::mem::transmute(address(c"wglSwapIntervalEXT")?);
        interval.update(visual, || get(), |value| set(value) != 0);
    }
    Some(())
}

fn identity(view: &RemoteDisplayWindow) -> Option<isize> {
    use slint::winit_030::{
        winit::raw_window_handle::{HasWindowHandle, RawWindowHandle},
        WinitWindowAccessor,
    };
    view.window()
        .with_winit_window(|window| {
            let RawWindowHandle::Win32(raw) = window.window_handle().ok()?.as_raw() else {
                return None;
            };
            Some(raw.hwnd.get())
        })
        .flatten()
}

pub(super) fn install(view: &RemoteDisplayWindow) {
    let weak = view.as_weak();
    let mut interval = Interval::default();
    let mut hwnd = None;
    // Other Slint backends can keep their default presentation policy.
    let _ = view.window().set_rendering_notifier(move |phase, api| {
        if !matches!(api, GraphicsAPI::NativeOpenGL { .. }) {
            return;
        }
        let visual = match phase {
            RenderingState::RenderingSetup => {
                interval = Interval::default();
                hwnd = None;
                return;
            }
            RenderingState::BeforeRendering => {
                let Some(v) = weak.upgrade() else {
                    return;
                };
                if hwnd.is_none() {
                    hwnd = identity(&v);
                }
                v.get_deck() == super::DisplayMode::Visualizer as i32
            }
            // Slint already holds its mutable window borrow during teardown.
            RenderingState::RenderingTeardown => false,
            _ => return,
        };
        if visual == interval.attempted && (visual || interval.original.is_none()) {
            return;
        }
        if let Some(id) = hwnd {
            if apply(id, &mut interval, visual).is_none() {
                interval.attempted = visual;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_extension_required() {
        assert!(!supports_swap_control(b"WGL_EXT_swap_control_tear"));
        assert!(supports_swap_control(
            b"WGL_OTHER WGL_EXT_swap_control WGL_FOO"
        ));
    }

    #[test]
    fn only_visuals_override_the_window_and_restore_its_original_interval() {
        let mut state = Interval::default();
        let mut writes = vec![];
        for visual in [false, true, true, false, false] {
            state.update(
                visual,
                || 2,
                |value| {
                    writes.push(value);
                    true
                },
            );
        }
        assert_eq!(writes, [0, 2]);
        state.update(true, || 0, |_| panic!("already unpaced"));
        state.update(false, || 0, |_| panic!("nothing to restore"));
        state.update(true, || 1, |_| false);
        state.update(false, || 1, |_| panic!("override rejected"));
    }
}
