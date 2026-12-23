//! Windows owns the HTTP transport. Only the encoded audience video crosses
//! the anonymous pipe. An explicit Windows selection never falls back to HTTP.
use super::*;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;

fn helper() -> Option<PathBuf> {
    let path = std::env::current_exe().ok()?.with_file_name("DrDJCast.exe");
    path.is_file().then_some(path)
}

fn uuid(udn: &str) -> Option<&str> {
    let id = udn.strip_prefix("uuid:")?;
    (id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        }))
    .then_some(id)
}

impl Device {
    pub(crate) fn windows_cast_available(&self) -> bool {
        matches!(self.protocol, Protocol::Dlna { .. })
            && uuid(&self.identity).is_some()
            && helper().is_some()
    }
}

pub(super) fn run(
    device: &Device,
    frames: Frames,
    stop: Stop,
    tx: &mpsc::Sender<Result<()>>,
) -> Result<()> {
    device.verify()?;
    if stop.load(Ordering::Acquire) {
        return Ok(());
    }
    let id = uuid(&device.identity).ok_or("Missing UPnP device ID")?;
    let (reader, writer) = std::io::pipe().map_err(|e| e.to_string())?;
    let mut bridge = Process(
        Command::new(helper().ok_or("DrDJCast.exe missing")?)
            .creation_flags(0x08000000)
            .arg(id)
            .arg(device.peer.to_string())
            .stdin(reader)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?,
    );
    let mut signal = bridge.0.stdout.take().ok_or("Cast status pipe")?;
    let (send, receive) = mpsc::sync_channel(1);
    thread::Builder::new()
        .name("windows-cast-status".into())
        .spawn(move || {
            let mut byte = [0];
            while signal.read_exact(&mut byte).is_ok() {
                if byte[0] != b'+' || send.send(()).is_err() {
                    break;
                }
            }
        })
        .map_err(|e| e.to_string())?;
    let mut encoder = start_encoder(frames, stop.clone(), writer.into(), Route::Windows)?;
    let result = (|| {
        let mut last = Instant::now();
        let mut live = false;
        while !stop.load(Ordering::Acquire) {
            if let Some(status) = bridge.0.try_wait().map_err(|e| e.to_string())? {
                return Err(match status.code() {
                    Some(2) => "Windows DLNA: receiver unavailable or changed. Check Windows device pairing.",
                    Some(3) => "Windows DLNA: cannot open MPEG-TS video",
                    Some(4) => "Windows DLNA: TV did not start playback",
                    _ => "Windows DLNA: playback ended",
                }.into());
            }
            if encoder.0.try_wait().map_err(|e| e.to_string())?.is_some() {
                return Err("FFmpeg stopped".into());
            }
            if receive.try_recv().is_ok() {
                last = Instant::now();
                if !live {
                    live = true;
                    let _ = tx.send(Ok(()));
                }
            }
            if last.elapsed() > Duration::from_secs(if live { 15 } else { 42 }) {
                return Err("Windows DLNA: no video delivery".into());
            }
            thread::sleep(Duration::from_millis(60));
        }
        Ok(())
    })();
    // Closing FFmpeg's output signals EOF, allowing an orderly DisconnectAsync.
    drop(encoder);
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(3) && matches!(bridge.0.try_wait(), Ok(None)) {
        thread::sleep(Duration::from_millis(40));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "uses local FFmpeg to check low-motion startup without a TV"]
    fn black_frames_fill_windows_probe() {
        let frames = Arc::new(crossbeam::queue::ArrayQueue::new(1));
        frames.force_push((Instant::now(), vec![0; FRAME]));
        let mut process =
            start_encoder(frames, Stop::default(), Stdio::piped(), Route::Windows).unwrap();
        let mut video = vec![0; 512 * 1024];
        process
            .0
            .stdout
            .take()
            .unwrap()
            .read_exact(&mut video)
            .unwrap();
        assert!(video.as_chunks::<188>().0.iter().all(|pkt| pkt[0] == 0x47));
    }

    #[test]
    fn requires_exact_uuid_not_a_friendly_name_or_command() {
        let id = "01234567-A123-4abc-9012-abcdef987654";
        assert_eq!(uuid(&format!("uuid:{id}")), Some(id));
        for bad in [
            id,
            "uuid:LG",
            "uuid:01234567-A123-4abc-9012-abcdef98765Z",
            "uuid:01234567-A123-4abc-9012-abcdef987654 --help",
        ] {
            assert!(uuid(bad).is_none());
        }
    }
}
