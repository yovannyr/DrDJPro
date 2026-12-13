//! Coalesce hardware notifications, never MIDI commands. Only the UI drains
//! the existing bounded FIFOs. Posting a Slint event stays off MIDI threads.
use crate::AppWindow;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Arc,
};
use std::thread;

#[derive(Clone, Default)]
pub(crate) struct Wake(Option<Arc<Signal>>);

struct Signal {
    pending: AtomicBool,
    stopping: AtomicBool,
    tx: mpsc::SyncSender<()>,
}

impl Wake {
    pub fn signal(&self) {
        let Some(signal) = &self.0 else { return };
        if !signal.pending.swap(true, Ordering::AcqRel) {
            let _ = signal.tx.try_send(());
        }
    }
}

pub(crate) struct Relay {
    signal: Arc<Signal>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Relay {
    pub fn start(ui: slint::Weak<AppWindow>) -> std::io::Result<Self> {
        let (tx, rx) = mpsc::sync_channel(1);
        let signal = Arc::new(Signal {
            pending: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
            tx,
        });
        let shared = signal.clone();
        let worker = thread::Builder::new()
            .name("midi-notify".into())
            .spawn(move || {
                while rx.recv().is_ok() && !shared.stopping.load(Ordering::Acquire) {
                    let ready = shared.clone();
                    if ui
                        .upgrade_in_event_loop(move |ui| {
                            // Re-arm before draining: an arrival during dispatch schedules
                            // the next bounded batch even if its port was already read.
                            ready.pending.swap(false, Ordering::AcqRel);
                            if !ready.stopping.load(Ordering::Acquire) {
                                ui.invoke_drain_midi();
                            }
                        })
                        .is_err()
                    {
                        shared.pending.store(false, Ordering::Release);
                    }
                }
            })?;
        Ok(Self {
            signal,
            worker: Some(worker),
        })
    }

    pub fn wake(&self) -> Wake {
        Wake(Some(self.signal.clone()))
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.signal.stopping.store(true, Ordering::Release);
        let _ = self.signal.tx.try_send(());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
