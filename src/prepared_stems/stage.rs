//! Bound the compressed file as it is written, including the zlib trailer.
//! This code only runs on the preparation worker.
use std::{
    fs::File,
    io::{self, Write},
    path::Path,
};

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
        Ok((stat.f_bavail as u64).saturating_mul(stat.f_frsize as u64))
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
const CHECK_EVERY: u64 = 4 << 20;

pub(super) struct Stage<'a> {
    file: &'a mut File,
    cache: &'a Path,
    cap: u64,
    written: u64,
    allowance: u64,
}

impl<'a> Stage<'a> {
    pub(super) fn new(file: &'a mut File, cache: &'a Path, budget: u64) -> io::Result<Self> {
        let mut stage = Self {
            file,
            cache,
            cap: budget.min(super::MAX_SLOT),
            written: 0,
            allowance: 0,
        };
        stage.reserve()?;
        Ok(stage)
    }

    // Only account for free space above the reserve, and re-query the target
    // volume regularly in case another writer (e.g. recording) consumed space.
    fn reserve(&mut self) -> io::Result<()> {
        self.allowance = available_bytes(self.cache)?
            .saturating_sub(MIN_FREE)
            .min(CHECK_EVERY);
        if self.allowance == 0 {
            return Err(io::Error::new(
                io::ErrorKind::StorageFull,
                "Not enough space for stems. Keep 256 MiB free on the cache drive.",
            ));
        }
        Ok(())
    }
}

impl Write for Stage<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if buf.len() as u64 > self.cap - self.written {
            return Err(io::Error::new(
                io::ErrorKind::StorageFull,
                format!(
                    "This track exceeds the {} MiB stem cache entry limit.",
                    self.cap >> 20
                ),
            ));
        }
        if self.allowance == 0 {
            self.reserve()?;
        }
        let count = self
            .file
            .write(&buf[..buf.len().min(self.allowance as usize)])?;
        self.written += count as u64;
        self.allowance -= count as u64;
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}
