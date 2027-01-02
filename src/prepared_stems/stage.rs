//! Keep the free-space reserve while writing the four aligned payloads.
//! This code only runs on the preparation worker.
use std::{io, path::Path};

fn available_bytes(root: &Path) -> io::Result<u64> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let wide: Vec<_> = root.as_os_str().encode_wide().chain([0]).collect();
        let mut bytes = 0;
        // SAFETY: the terminated path and the output variable outlive the call.
        unsafe {
            windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
                windows::core::PCWSTR(wide.as_ptr()),
                Some(&mut bytes),
                None,
                None,
            )
        }
        .map_err(io::Error::other)?;
        Ok(bytes)
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let path = std::ffi::CString::new(root.as_os_str().as_bytes())?;
        let mut stat = std::mem::MaybeUninit::uninit();
        // SAFETY: statvfs writes a complete structure on success.
        if unsafe { libc::statvfs(path.as_ptr(), stat.as_mut_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: statvfs succeeded.
        let stat = unsafe { stat.assume_init() };
        // The native fields vary in width between supported Unix targets.
        #[allow(clippy::unnecessary_cast)]
        let bytes = (stat.f_bavail as u64).saturating_mul(stat.f_frsize as u64);
        Ok(bytes)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = root;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Stem cache disk space unavailable",
        ))
    }
}

const MIN_FREE: u64 = 256 << 20;
pub(super) fn reserve(root: &Path, bytes: u64) -> io::Result<()> {
    if available_bytes(root)?.saturating_sub(MIN_FREE) < bytes {
        return Err(io::Error::new(
            io::ErrorKind::StorageFull,
            "Insufficient space for stems and 256 MiB reserve",
        ));
    }
    Ok(())
}
