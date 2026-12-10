//! Center the Windows common dialogs on their owner when the shell first displays them.
use windows::Win32::{
    Foundation::{HMODULE, HWND, RECT},
    Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST},
    UI::{
        Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK},
        WindowsAndMessaging::{
            GetClassNameW, GetWindow, GetWindowRect, SetWindowPos, EVENT_OBJECT_SHOW, GW_OWNER,
            SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, WINEVENT_OUTOFCONTEXT,
        },
    },
};

pub(super) struct DialogHook(HWINEVENTHOOK);

pub(super) fn install() -> Result<DialogHook, windows::core::Error> {
    // Events from this process are delivered on the installing GUI thread.
    let hook = unsafe {
        SetWinEventHook(
            EVENT_OBJECT_SHOW,
            EVENT_OBJECT_SHOW,
            HMODULE::default(),
            Some(on_show),
            std::process::id(),
            0,
            WINEVENT_OUTOFCONTEXT,
        )
    };
    if hook.0 == 0 {
        Err(windows::core::Error::from_win32())
    } else {
        Ok(DialogHook(hook))
    }
}

impl Drop for DialogHook {
    fn drop(&mut self) {
        unsafe {
            let _ = UnhookWinEvent(self.0);
        }
    }
}

unsafe extern "system" fn on_show(
    _: HWINEVENTHOOK,
    _: u32,
    dialog: HWND,
    object: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    if object != 0 || child != 0 || dialog.0 == 0 {
        return;
    }
    let mut name = [0u16; 32];
    let len = unsafe { GetClassNameW(dialog, &mut name) } as usize;
    if !name[..len].iter().copied().eq("#32770".encode_utf16()) {
        return;
    }
    let owner = unsafe { GetWindow(dialog, GW_OWNER) };
    if owner.0 == 0 {
        return;
    }
    let (mut parent, mut rect) = (RECT::default(), RECT::default());
    let mut monitor = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        if GetWindowRect(owner, &mut parent).is_err()
            || GetWindowRect(dialog, &mut rect).is_err()
            || !GetMonitorInfoW(
                MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST),
                &mut monitor,
            )
            .as_bool()
        {
            return;
        }
        let work = monitor.rcWork;
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        let x = (parent.left + (parent.right - parent.left - width) / 2)
            .clamp(work.left, (work.right - width).max(work.left));
        let y = (parent.top + (parent.bottom - parent.top - height) / 2)
            .clamp(work.top, (work.bottom - height).max(work.top));
        let _ = SetWindowPos(
            dialog,
            HWND::default(),
            x,
            y,
            0,
            0,
            windows::Win32::UI::WindowsAndMessaging::SWP_ASYNCWINDOWPOS
                | SWP_NOACTIVATE
                | SWP_NOSIZE
                | SWP_NOZORDER,
        );
    }
}
