//! Only the UI owns the capture switch. A retiring worker cannot disable a new session.
use super::render::{self, Frame, Style};
use crate::peak_meter::ChannelMeter;
use std::{
    sync::{mpsc, Arc},
    time::{Duration, Instant},
};

const PERIOD: Duration = Duration::from_millis(33);

pub(super) struct Live {
    tap: Arc<ChannelMeter>,
    requests: mpsc::SyncSender<(f64, Style)>,
    results: mpsc::Receiver<Result<Frame, String>>,
    last: Option<Instant>,
}

impl Live {
    pub fn start(tap: Arc<ChannelMeter>, fft: usize, width: usize) -> Result<Self, String> {
        let (requests, input) = mpsc::sync_channel::<(f64, Style)>(1);
        let (output, results) = mpsc::sync_channel(1);
        let source = Arc::clone(&tap);
        std::thread::Builder::new()
            .name("waveform-spectrum".into())
            .spawn(move || {
                let mut seen = None;
                while let Ok((position, style)) = input.recv() {
                    let Some((pcm, channels, rate, generation)) = source.spectrum_window(fft)
                    else {
                        // The producer may still be filling its first block.
                        continue;
                    };
                    if seen == Some((generation, style)) {
                        continue;
                    }
                    let frame = render::spectrum(pcm, channels, rate, fft, width, position, style);
                    match output.try_send(frame) {
                        Ok(()) => seen = Some((generation, style)),
                        Err(mpsc::TrySendError::Full(_)) => {}
                        Err(mpsc::TrySendError::Disconnected(_)) => break,
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        tap.spectrum_enable(true);
        Ok(Self {
            tap,
            requests,
            results,
            last: None,
        })
    }

    pub fn uses(&self, tap: &Arc<ChannelMeter>) -> bool {
        Arc::ptr_eq(&self.tap, tap)
    }

    pub fn poll(&mut self, position: f64, style: Style) -> Option<Result<Frame, String>> {
        if self.last.is_none_or(|last| last.elapsed() >= PERIOD)
            && self.requests.try_send((position, style)).is_ok()
        {
            self.last = Some(Instant::now());
        }
        match self.results.try_recv() {
            Ok(frame) => Some(frame),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                Some(Err("Waveform analysis unavailable.".into()))
            }
        }
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.tap.spectrum_enable(false);
        // Dropping the request sender wakes the worker without blocking the UI.
    }
}
