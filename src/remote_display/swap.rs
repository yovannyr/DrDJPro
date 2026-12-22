//! Both Slint windows share the UI thread. Waiting for either WGL swap can
//! stall delivery to the other. Each drawable saves and restores its own
//! interval. Deck frames already have a 30 Hz timer and the visualizer has
//! its own cadence, so the external drawable never needs a second wait.
#[cfg(feature = "projectm")]
use crate::{AppWindow, RemoteControls};
use slint::{ComponentHandle, GraphicsAPI, RenderingState};

#[derive(Default)]
struct Interval {
    original: Option<i32>,
    attempted: bool,
}

impl Interval {
    fn update(
        &mut self,
        override_interval: bool,
        get: impl FnOnce() -> i32,
        set: impl FnOnce(i32) -> bool,
    ) {
        if override_interval && !self.attempted {
            self.attempted = true;
            let previous = get();
            if previous != 0 && set(0) {
                self.original = Some(previous);
            }
        } else if !override_interval {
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

fn apply(hwnd: isize, interval: &mut Interval, override_interval: bool) -> Option<()> {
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
        interval.update(override_interval, || get(), |value| set(value) != 0);
    }
    Some(())
}

fn identity(view: &impl ComponentHandle) -> Option<isize> {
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

#[cfg(feature = "projectm")]
fn main_active(opened: bool, mode: i32, failed: bool) -> bool {
    opened && mode == super::DisplayMode::Visualizer as i32 && !failed
}

#[cfg(feature = "projectm")]
pub(super) fn install_main(ui: &AppWindow) {
    install(ui, |ui| {
        let c = ui.global::<RemoteControls>();
        main_active(c.get_opened(), c.get_mode(), c.get_failed())
    });
}

pub(super) fn install_external(view: &crate::RemoteDisplayWindow) {
    install(view, |_| true);
}

fn install<T: ComponentHandle + 'static>(view: &T, paced: fn(&T) -> bool) {
    let weak = view.as_weak();
    let mut interval = Interval::default();
    let mut hwnd = None;
    // Other Slint backends can keep their default presentation policy.
    let _ = view.window().set_rendering_notifier(move |phase, api| {
        if !matches!(api, GraphicsAPI::NativeOpenGL { .. }) {
            return;
        }
        let override_interval = match phase {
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
                paced(&v)
            }
            // Slint already holds its mutable window borrow during teardown.
            RenderingState::RenderingTeardown => false,
            _ => return,
        };
        if override_interval == interval.attempted
            && (override_interval || interval.original.is_none())
        {
            return;
        }
        if let Some(id) = hwnd {
            if apply(id, &mut interval, override_interval).is_none() {
                interval.attempted = override_interval;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "projectm")]
    #[test]
    fn main_restores_on_failure_close_or_deck_selection() {
        assert!(main_active(true, 3, false));
        assert!(!main_active(true, 3, true));
        assert!(!main_active(false, 3, false));
        for deck in 0..=2 {
            assert!(!main_active(true, deck, false));
        }
    }

    #[test]
    fn exact_extension_required() {
        assert!(!supports_swap_control(b"WGL_EXT_swap_control_tear"));
        assert!(supports_swap_control(
            b"WGL_OTHER WGL_EXT_swap_control WGL_FOO"
        ));
    }

    #[test]
    fn each_window_restores_its_original_interval_when_pacing_ends() {
        let mut state = Interval::default();
        let mut writes = vec![];
        for override_interval in [false, true, true, false, false] {
            state.update(
                override_interval,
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
