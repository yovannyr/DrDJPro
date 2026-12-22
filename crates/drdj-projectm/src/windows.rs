//! WGL needs a native window and a device context of its own for pixel
//! format selection. No rendering, sizing or presentation uses this HWND.
use raw_window_handle::{RawWindowHandle, Win32WindowHandle};
use std::{io, num::NonZeroIsize, ptr};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::{HINSTANCE, HWND},
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, UnregisterClassW,
            CS_OWNDC, WNDCLASSW, WS_POPUP,
        },
    },
};

const CLASS: *const u16 = w!("DrDJ.private.projectM.WGL");

pub(super) struct Window {
    instance: HINSTANCE,
    hwnd: HWND,
}

impl Window {
    pub(super) fn create() -> Result<Self, String> {
        // SAFETY: private class, static name, no callback into Rust. CS_OWNDC
        // ties the lifetime of the DC used by glutin to this hidden window.
        unsafe {
            let instance = GetModuleHandleW(ptr::null());
            if instance.is_null() {
                return Err(io::Error::last_os_error().to_string());
            }
            let class = WNDCLASSW {
                style: CS_OWNDC,
                lpfnWndProc: Some(DefWindowProcW),
                hInstance: instance,
                lpszClassName: CLASS,
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                return Err(io::Error::last_os_error().to_string());
            }
            let hwnd = CreateWindowExW(
                0,
                CLASS,
                CLASS,
                WS_POPUP,
                0,
                0,
                16,
                16,
                ptr::null_mut(),
                ptr::null_mut(),
                instance,
                ptr::null(),
            );
            if hwnd.is_null() {
                let error = io::Error::last_os_error();
                UnregisterClassW(CLASS, instance);
                return Err(error.to_string());
            }
            Ok(Self { instance, hwnd })
        }
    }

    pub(super) fn handle(&self) -> RawWindowHandle {
        let mut handle = Win32WindowHandle::new(
            NonZeroIsize::new(self.hwnd as isize).expect("live Windows handle"),
        );
        handle.hinstance = NonZeroIsize::new(self.instance as isize);
        RawWindowHandle::Win32(handle)
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: non-Send owner, dropped after all WGL objects on this thread.
        unsafe {
            DestroyWindow(self.hwnd);
            UnregisterClassW(CLASS, self.instance);
        }
    }
}
