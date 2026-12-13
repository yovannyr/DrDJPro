//! Background enrichment of the current sample folder.
use super::SampleFile;
use crate::{cancellation::Cancellation, sampler::info::Details};
use std::sync::mpsc::{self, Receiver};

pub(super) const ROWS_PER_TICK: usize = 16;

pub(super) struct Job {
    cancel: Cancellation,
    pub results: Receiver<(usize, Details, Option<u64>)>,
}

impl Job {
    pub fn start(files: &[SampleFile]) -> std::io::Result<Self> {
        let paths: Vec<_> = files.iter().map(|entry| entry.path.clone()).collect();
        let cancel = Cancellation::default();
        let token = cancel.clone();
        let (tx, results) = mpsc::sync_channel(ROWS_PER_TICK);
        std::thread::Builder::new()
            .name("sample-headers".into())
            .spawn(move || {
                for (i, path) in paths.into_iter().enumerate() {
                    if token.is_cancelled() {
                        break;
                    }
                    let bytes = std::fs::metadata(&path).ok().map(|m| m.len());
                    let data = Details::read(&path, &token);
                    if token.is_cancelled() || tx.send((i, data, bytes)).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self { cancel, results })
    }
}
impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.request();
    }
}
