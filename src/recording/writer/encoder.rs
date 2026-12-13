//! FFmpeg pipe operations run separately from the owner of the kill handle.
//! Only a submitted block has a deadline. An idle, paused encoder may wait.
use std::{
    io::{self, Write},
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

pub(super) const WRITE_TIMEOUT: Duration = Duration::from_secs(3);
const EXIT_TIMEOUT: Duration = Duration::from_secs(5);

pub(super) struct Encoder {
    child: Option<Child>,
    input: Option<mpsc::SyncSender<Vec<u8>>>,
    reply: mpsc::Receiver<io::Result<Vec<u8>>>,
}

impl Encoder {
    pub(super) fn spawn(cmd: &mut Command) -> Result<Self, String> {
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Cannot start FFmpeg: {e}"))?;
        let (input, blocks) = mpsc::sync_channel::<Vec<u8>>(1);
        let (done, reply) = mpsc::sync_channel(1);
        let pipe = child.stdin.take();
        let encoder = Self {
            child: Some(child),
            input: Some(input),
            reply,
        };
        let mut pipe = pipe.ok_or("Missing encoder input")?;
        thread::Builder::new()
            .name("recording-pipe".into())
            .spawn(move || {
                while let Ok(block) = blocks.recv() {
                    if let Err(error) = pipe.write_all(&block) {
                        let _ = done.send(Err(error));
                        break;
                    }
                    if done.send(Ok(block)).is_err() {
                        break;
                    }
                }
            })
            .map_err(|e| format!("Cannot start recording pipe: {e}"))?;
        Ok(encoder)
    }

    // Exactly one block in flight. Its allocation is reused on every write.
    pub(super) fn write(&self, bytes: &mut Vec<u8>, timeout: Duration) -> Result<(), String> {
        if timeout.is_zero() {
            return Err("Recording encoder timed out draining audio.".into());
        }
        self.input
            .as_ref()
            .ok_or("Recording encoder is closed")?
            .try_send(std::mem::take(bytes))
            .map_err(|_| "Cannot submit audio to the recording encoder.")?;
        *bytes = self
            .reply
            .recv_timeout(timeout)
            .map_err(|e| match e {
                mpsc::RecvTimeoutError::Timeout => "Recording encoder stopped accepting audio.",
                mpsc::RecvTimeoutError::Disconnected => "Recording pipe stopped.",
            })?
            .map_err(|e| format!("Recording encoder: {e}"))?;
        Ok(())
    }

    pub(super) fn close_input(&mut self) {
        self.input.take();
    }

    pub(super) fn finish(&mut self) -> Result<(), String> {
        self.close_input();
        let child = self.child.as_mut().ok_or("Recording encoder is closed")?;
        let deadline = Instant::now() + EXIT_TIMEOUT;
        loop {
            if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                return if status.success() {
                    Ok(())
                } else {
                    Err(format!("Recording encoder exited with {status}"))
                };
            }
            if Instant::now() >= deadline {
                return Err("Recording encoder timed out while saving.".into());
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        self.close_input();
        let Some(mut child) = self.child.take() else {
            return;
        };
        if matches!(child.try_wait(), Ok(Some(_))) {
            return;
        }
        let _ = child.kill();
        // A blocked pipe or an unresponsive OS process must not delay shutdown.
        // Even if killing fails, the writer never joins the pipe thread.
        let deadline = Instant::now() + Duration::from_millis(250);
        while Instant::now() < deadline {
            if matches!(child.try_wait(), Ok(Some(_))) {
                return;
            }
            thread::sleep(Duration::from_millis(5));
        }
        // A slow exit must still be reaped on Unix. Keep this final wait off
        // both the recording thread and the ordered split finalizer.
        let _ = thread::Builder::new()
            .name("recording-reaper".into())
            .spawn(move || {
                let _ = child.kill();
                let _ = child.wait();
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sleeping_encoder() {
        if std::env::var_os("DRDJ_TEST_SLEEPING_ENCODER").is_some() {
            thread::sleep(Duration::from_secs(30));
        }
    }

    fn stalled() -> Encoder {
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.arg("tests::sleeping_encoder")
            .env("DRDJ_TEST_SLEEPING_ENCODER", "1")
            .stdout(Stdio::null());
        Encoder::spawn(&mut cmd).unwrap()
    }

    #[test]
    fn p1_03_blocked_write_times_out() {
        let encoder = stalled();
        let start = Instant::now();
        let error = encoder
            .write(&mut vec![0; 4 * 1024 * 1024], WRITE_TIMEOUT)
            .unwrap_err();
        drop(encoder);
        assert!(error.contains("stopped accepting audio"), "{error}");
        assert!(start.elapsed() < WRITE_TIMEOUT + Duration::from_secs(3));
    }

    #[test]
    fn p1_03_blocked_exit_times_out() {
        let mut encoder = stalled();
        let start = Instant::now();
        let error = encoder.finish().unwrap_err();
        drop(encoder);
        assert!(error.contains("timed out while saving"), "{error}");
        assert!(start.elapsed() < EXIT_TIMEOUT + Duration::from_secs(3));
    }
}
