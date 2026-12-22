//! Keep Intel WGL pbuffer changes out of the Slint driver's process-wide locks.
//! One synchronous request per frame, on the render worker only. The child
//! owns all native GL resources. No named endpoints or shared writable memory.
use crate::{renderer::buffer_len, Rejected, Renderer};
use std::{
    io::{self, Read, Write},
    os::windows::process::CommandExt,
    path::Path,
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    thread,
    time::{Duration, Instant},
};

const ARG: &str = "--internal-projectm-renderer";
const START: u8 = 0x42;
const LOAD: u8 = 1;
const DRAW: u8 = 2;
const OK: u8 = 0;
const REJECTED: u8 = 1;
const FAILED: u8 = 2;
const MAX_TEXT: usize = 3 * 1024 * 1024; // 1 MiB of lossy UTF-8 input
const MAX_PATH: usize = 128 * 1024;
const MAX_ERROR: usize = 16 * 1024;
const MAX_SAMPLES: usize = 44100 * 2;
const TIMEOUT: Duration = Duration::from_secs(10);

fn length(n: usize, limit: usize) -> io::Result<usize> {
    if n > limit {
        return Err(io::Error::other("Oversized projectM message"));
    }
    Ok(n)
}

fn number(input: &mut impl Read) -> io::Result<u32> {
    let mut bytes = [0; 4];
    input.read_exact(&mut bytes)?;
    Ok(u32::from_le_bytes(bytes))
}

fn read_text(input: &mut impl Read, limit: usize) -> io::Result<String> {
    let mut bytes = vec![0; length(number(input)? as usize, limit)?];
    input.read_exact(&mut bytes)?;
    String::from_utf8(bytes).map_err(io::Error::other)
}

fn write_text(out: &mut impl Write, text: &str, limit: usize) -> io::Result<()> {
    out.write_all(&(length(text.len(), limit)? as u32).to_le_bytes())?;
    out.write_all(text.as_bytes())
}

fn error_reply(out: &mut impl Write, status: u8, message: &str) -> io::Result<()> {
    let end = message.floor_char_boundary(MAX_ERROR);
    out.write_all(&[status])?;
    write_text(out, &message[..end], MAX_ERROR)
}

fn check_pcm(count: usize) -> io::Result<()> {
    length(count, MAX_SAMPLES)?;
    if !count.is_multiple_of(2) {
        return Err(io::Error::other("Incomplete projectM stereo frame"));
    }
    Ok(())
}

fn serve(input: &mut impl Read, out: &mut impl Write) -> io::Result<()> {
    // A parent exiting before containment closes the pipe without starting GL.
    let mut start = [0];
    input.read_exact(&mut start)?;
    if start != [START] {
        return Err(io::Error::other("Missing projectM start message"));
    }
    let mut renderer = Renderer::new().map_err(io::Error::other)?;
    out.write_all(&[OK])?;
    out.flush()?;
    let mut samples = Vec::new();
    let mut bytes = Vec::new();
    let mut rgb = Vec::new();
    let mut op = [0];
    while input.read(&mut op)? != 0 {
        match op[0] {
            LOAD => {
                let text = read_text(input, MAX_TEXT)?;
                let dir = read_text(input, MAX_PATH)?;
                match renderer
                    .try_preset(&text, Path::new(&dir))
                    .map_err(io::Error::other)?
                {
                    Ok(()) => out.write_all(&[OK])?,
                    Err(Rejected(reason)) => {
                        error_reply(out, REJECTED, &reason)?;
                    }
                }
            }
            DRAW => {
                let w = number(input)?;
                let h = number(input)?;
                let count = number(input)? as usize;
                check_pcm(count)?;
                bytes.resize(count * 4, 0);
                input.read_exact(&mut bytes)?;
                samples.clear();
                samples.extend(
                    bytes
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .copied()
                        .map(f32::from_le_bytes),
                );
                renderer
                    .render(w, h, &samples, &mut rgb)
                    .map_err(io::Error::other)?;
                out.write_all(&[OK])?;
                out.write_all(&rgb)?;
            }
            _ => return Err(io::Error::other("Unknown projectM command")),
        }
        out.flush()?;
    }
    Ok(())
}

/// Dispatch the Windows graphics helper before starting UI, audio or crash handling.
pub fn run_if_helper() -> bool {
    if std::env::args_os().nth(1).as_deref() != Some(std::ffi::OsStr::new(ARG)) {
        return false;
    }
    let mut out = io::stdout().lock();
    if let Err(error) = serve(&mut io::stdin().lock(), &mut out) {
        let _ = error_reply(&mut out, FAILED, &error.to_string());
        let _ = out.flush();
    }
    true
}

// Only the parent owns this unnamed, non-inheritable job. Even an abrupt
// application exit releases its last handle and terminates any stuck driver.
fn contain(child: &Child) -> io::Result<std::os::windows::io::OwnedHandle> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    // SAFETY: null security attributes and name create a fresh, unnamed job.
    let raw = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if raw.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: ownership of the successful CreateJobObjectW result transfers once.
    let job = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // SAFETY: both handles remain open, and the initialized structure matches
    // the requested information class and exact byte count for this platform.
    unsafe {
        if SetInformationJobObject(
            raw,
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            std::mem::size_of_val(&limits) as u32,
        ) == 0
            || AssignProcessToJobObject(raw, child.as_raw_handle()) == 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(job)
}

// A worker blocked in a pipe cannot time itself out. Give the supervisor sole
// ownership of the child. Closing stdin normally lets the GL owner destroy
// projectM. Terminate only on a stalled request or stalled shutdown.
fn supervise(mut child: Child, events: Receiver<Option<Instant>>) {
    let mut deadline: Option<Instant> = None;
    loop {
        let event = match deadline {
            None => events.recv().map_err(|_| RecvTimeoutError::Disconnected),
            Some(end) => events.recv_timeout(end.saturating_duration_since(Instant::now())),
        };
        match event {
            Ok(next) => deadline = next,
            Err(RecvTimeoutError::Timeout) => break,
            Err(RecvTimeoutError::Disconnected) => {
                for _ in 0..100 {
                    if matches!(child.try_wait(), Ok(Some(_))) {
                        return;
                    }
                    thread::sleep(Duration::from_millis(10));
                }
                break;
            }
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Windows worker proxy. Its pipes and supervisor are never used by the UI or audio callback.
pub struct IsolatedRenderer {
    input: ChildStdin,
    output: ChildStdout,
    events: Sender<Option<Instant>>,
    request: Vec<u8>,
    // Dropped last, after the pipes and event sender. Reap the prior child
    // before this render slot can start a replacement.
    _supervisor: Reap,
}
struct Reap(Option<thread::JoinHandle<()>>);
impl Drop for Reap {
    fn drop(&mut self) {
        if let Some(handle) = self.0.take() {
            let _ = handle.join();
        }
    }
}

fn failure(error: io::Error) -> String {
    format!("projectM helper stopped or timed out: {error}")
}

impl IsolatedRenderer {
    /// Start a private copy of the running executable for this visualizer session.
    pub fn new() -> Result<Self, String> {
        let mut child = Command::new(std::env::current_exe().map_err(failure)?)
            .arg(ARG)
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(failure)?;
        let job = contain(&child).map_err(|error| {
            let _ = child.kill();
            let _ = child.wait();
            failure(error)
        })?;
        let input = child.stdin.take().ok_or("Missing projectM input")?;
        let output = child.stdout.take().ok_or("Missing projectM output")?;
        let (events, rx) = mpsc::channel();
        let supervisor = thread::Builder::new()
            .name("projectM supervisor".into())
            .spawn(move || {
                let _job = job;
                supervise(child, rx);
            })
            .map_err(failure)?;
        let mut proxy = Self {
            input,
            output,
            events,
            request: vec![START],
            _supervisor: Reap(Some(supervisor)),
        };
        proxy.exchange(None)?.map_err(|e| e.0)?;
        Ok(proxy)
    }

    fn exchange(&mut self, pixels: Option<&mut [u8]>) -> Result<Result<(), Rejected>, String> {
        self.events
            .send(Some(Instant::now() + TIMEOUT))
            .map_err(|_| "projectM helper stopped")?;
        self.input.write_all(&self.request).map_err(failure)?;
        let mut status = [0];
        self.output.read_exact(&mut status).map_err(failure)?;
        let result = match status[0] {
            OK => {
                if let Some(rgb) = pixels {
                    self.output.read_exact(rgb).map_err(failure)?;
                }
                Ok(())
            }
            REJECTED => Err(Rejected(
                read_text(&mut self.output, MAX_ERROR).map_err(failure)?,
            )),
            FAILED => return Err(read_text(&mut self.output, MAX_ERROR).map_err(failure)?),
            _ => return Err("Invalid response from projectM helper".into()),
        };
        self.events
            .send(None)
            .map_err(|_| "projectM helper stopped")?;
        Ok(result)
    }

    /// Keep a rejected preset distinct from failure of the renderer itself.
    pub fn try_preset(&mut self, data: &str, dir: &Path) -> Result<Result<(), Rejected>, String> {
        let Some(dir) = dir.to_str() else {
            return Ok(Err(Rejected("Invalid UTF-8 texture path".into())));
        };
        self.request.clear();
        self.request.push(LOAD);
        write_text(&mut self.request, data, MAX_TEXT).map_err(failure)?;
        write_text(&mut self.request, dir, MAX_PATH).map_err(failure)?;
        self.exchange(None)
    }

    /// Return one complete top-down RGB frame at physical display size.
    pub fn render(&mut self, w: u32, h: u32, pcm: &[f32], rgb: &mut Vec<u8>) -> Result<(), String> {
        let size = buffer_len(w, h)?;
        check_pcm(pcm.len()).map_err(failure)?;
        self.request.clear();
        self.request.push(DRAW);
        for n in [w, h, pcm.len() as u32] {
            self.request.extend_from_slice(&n.to_le_bytes());
        }
        for sample in pcm {
            self.request.extend_from_slice(&sample.to_le_bytes());
        }
        rgb.try_reserve_exact(size.saturating_sub(rgb.len()))
            .map_err(|e| e.to_string())?;
        rgb.resize(size, 0);
        self.exchange(Some(rgb))?.map_err(|e| e.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn long_diagnostic_cannot_corrupt_next_status() {
        let mut data = vec![];
        let text = "a".repeat(MAX_ERROR - 1) + "🎶";
        error_reply(&mut data, REJECTED, &text).unwrap();
        data.push(OK);
        assert_eq!(data[0], REJECTED);
        let mut remaining = &data[1..];
        assert_eq!(
            read_text(&mut remaining, MAX_ERROR).unwrap().len(),
            MAX_ERROR - 1
        );
        assert_eq!(remaining, &[OK]);
    }

    #[test]
    fn rejects_missing_or_invalid_start_before_gl_initialization() {
        assert!(serve(&mut &[][..], &mut Vec::new()).is_err());
        assert!(serve(&mut &[DRAW][..], &mut Vec::new()).is_err());
    }

    #[test]
    fn bounded_unicode_fields_and_stereo() {
        let mut encoded = vec![];
        write_text(&mut encoded, "Música 🎶", MAX_PATH).unwrap();
        assert_eq!(
            read_text(&mut encoded.as_slice(), MAX_PATH).unwrap(),
            "Música 🎶"
        );
        assert!(read_text(&mut encoded.as_slice(), 1).is_err());
        assert!(read_text(&mut &encoded[..5], MAX_PATH).is_err());
        assert!(read_text(&mut &u32::MAX.to_le_bytes()[..], MAX_PATH).is_err());
        assert!(check_pcm(1).is_err());
        assert!(check_pcm(MAX_SAMPLES + 2).is_err());
        assert!(check_pcm(0).is_ok());
    }
}
