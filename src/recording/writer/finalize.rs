//! One ordered handoff for split recordings. Only the encoder worker ever
//! submits work here. The real-time feed is independent of file finalization.
use super::{mpsc, thread, Event, Path, Segment};

pub(super) struct Finalizer {
    submit: Option<mpsc::SyncSender<Segment>>,
    result: mpsc::Receiver<Result<u64, String>>,
    worker: Option<thread::JoinHandle<()>>,
    pending: Option<u64>,
}

impl Finalizer {
    pub(super) fn new(root: &Path, events: &mpsc::Sender<Event>) -> Result<Self, String> {
        let (submit, chunks) = mpsc::sync_channel::<Segment>(1);
        let (reply, result) = mpsc::sync_channel(1);
        let root = root.to_owned();
        let events = events.clone();
        let worker = thread::Builder::new()
            .name("recording-finalize".into())
            .spawn(move || {
                while let Ok(stage) = chunks.recv() {
                    if reply.send(stage.save(&root, &events)).is_err() {
                        break;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            submit: Some(submit),
            result,
            worker: Some(worker),
            pending: None,
        })
    }

    pub(super) fn pending_bytes(&self) -> u64 {
        self.pending.unwrap_or(0)
    }

    /// Keep a full segment with the producer if the previous encoder is
    /// still retiring after an entire split interval or the worker has died.
    pub(super) fn submit(
        &mut self,
        slot: &mut Option<Segment>,
        estimate: u64,
    ) -> Result<(), String> {
        if self.pending.is_some() {
            return Err("Recording stopped because the previous split is still saving.".into());
        }
        let sender = self.submit.as_ref().ok_or("Recording finalizer stopped.")?;
        let mut stage = slot.take().ok_or("Missing recording segment")?;
        stage.encoder.close_input();
        if let Err(e) = sender.send(stage) {
            *slot = Some(e.0);
            return Err("Recording finalizer stopped.".into());
        }
        self.pending = Some(estimate);
        Ok(())
    }

    /// A pending byte estimate is replaced by the exact size just once.
    pub(super) fn collect(&mut self, wait: bool) -> Result<u64, String> {
        if self.pending.is_none() {
            return Ok(0);
        }
        let reply = if wait {
            self.result.recv().ok()
        } else {
            match self.result.try_recv() {
                Ok(reply) => Some(reply),
                Err(mpsc::TryRecvError::Empty) => return Ok(0),
                Err(mpsc::TryRecvError::Disconnected) => None,
            }
        };
        self.pending = None;
        reply.ok_or("Recording finalizer stopped.")?
    }
}

impl Drop for Finalizer {
    fn drop(&mut self) {
        // The channel holds at most one reply, even on an early encoder error.
        self.submit.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
