use crate::{render, Frame, Snapshot};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
const PERIOD: Duration = Duration::from_nanos(33_333_333);

/// A session may make several mode requests, including returning to an earlier mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RequestId {
    pub session: u64,
    pub request: u64,
}

/// One UI tick. When both decks are requested the primary is A and the secondary is B.
pub struct DisplayBatch<T> {
    pub id: RequestId,
    pub primary: T,
    pub secondary: Option<T>,
}

/// Retain the original Unicode metadata alongside the exact pixels it describes.
pub struct RenderedDeck {
    pub frame: Frame,
    pub snapshot: Snapshot,
}
impl RenderedDeck {
    fn new(snapshot: Snapshot) -> Self {
        Self {
            frame: render(&snapshot),
            snapshot,
        }
    }
}

struct Shared {
    input: Mutex<Option<DisplayBatch<Snapshot>>>,
    output: Mutex<Option<DisplayBatch<RenderedDeck>>>,
    stop: AtomicBool,
}
/// Dedicated 30Hz latest-state renderer. UI operations never wait on its mutexes.
/// No audio callback receives this object. Drop requests stop without joining UI.
pub struct DisplayWorker {
    shared: Arc<Shared>,
    thread: JoinHandle<()>,
}
impl DisplayWorker {
    /// Start with empty input and output slots. Nothing is rendered before submission.
    pub fn start() -> std::io::Result<Self> {
        let shared = Arc::new(Shared {
            input: Mutex::new(None),
            output: Mutex::new(None),
            stop: AtomicBool::new(false),
        });
        let state = Arc::clone(&shared);
        let thread = thread::Builder::new()
            .name("remote-display".into())
            .spawn(move || {
                let mut deadline = Instant::now();
                while !state.stop.load(Ordering::Acquire) {
                    deadline += PERIOD;
                    // Move the entire batch out before rendering. The bitmap renderer
                    // bounds glyph reads and the worker never clones metadata.
                    let batch = state.input.lock().unwrap_or_else(|e| e.into_inner()).take();
                    if let Some(batch) = batch {
                        let output = DisplayBatch {
                            id: batch.id,
                            primary: RenderedDeck::new(batch.primary),
                            secondary: batch.secondary.map(RenderedDeck::new),
                        };
                        *state.output.lock().unwrap_or_else(|e| e.into_inner()) = Some(output);
                    }
                    if deadline < Instant::now() {
                        deadline = Instant::now() + PERIOD;
                    }
                    while !state.stop.load(Ordering::Acquire) && Instant::now() < deadline {
                        thread::park_timeout(deadline.saturating_duration_since(Instant::now()));
                    }
                }
            })?;
        Ok(Self { shared, thread })
    }
    /// False means contention: the caller can publish the newest state next tick.
    pub fn try_submit(&self, batch: DisplayBatch<Snapshot>) -> bool {
        let Ok(mut input) = self.shared.input.try_lock() else {
            return false;
        };
        *input = Some(batch);
        true
    }
    /// Take the newest complete batch once. Contention defers pickup to a later tick.
    pub fn try_take(&self) -> Option<DisplayBatch<RenderedDeck>> {
        self.shared.output.try_lock().ok()?.take()
    }
}
impl Drop for DisplayWorker {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        self.thread.thread().unpark();
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn worker_publishes_latest_and_never_blocks_on_contended_input() {
        let w = DisplayWorker::start().unwrap();
        let id = RequestId {
            session: 15,
            request: 2,
        };
        let batch = |s| DisplayBatch {
            id,
            primary: s,
            secondary: None,
        };
        let guard = w.shared.input.lock().unwrap();
        assert!(!w.try_submit(batch(Snapshot::default())));
        drop(guard);
        let guard = w.shared.output.lock().unwrap();
        assert!(w.try_take().is_none());
        drop(guard);
        let s = Snapshot {
            title: "LATEST".into(),
            loaded: true,
            ..Default::default()
        };
        let submit_until = Instant::now() + Duration::from_secs(3);
        while !w.try_submit(batch(s.clone())) {
            assert!(Instant::now() < submit_until);
            thread::sleep(Duration::from_millis(1));
        }
        let expected = render(&s);
        let until = Instant::now() + Duration::from_secs(3);
        loop {
            if let Some(f) = w.try_take() {
                assert_eq!(f.id, id);
                assert_eq!(f.primary.frame.pixels, expected.pixels);
                assert!(f.secondary.is_none());
                assert!(w.try_take().is_none());
                break;
            }
            assert!(Instant::now() < until);
            thread::sleep(Duration::from_millis(2));
        }
    }
    #[test]
    fn renderer_budget_probe() {
        let s = Snapshot {
            loaded: true,
            title: "LONG TRACK NAME HERE".into(),
            artist: "ARTIST".into(),
            bpm: "128.5".into(),
            key: "8A".into(),
            ..Default::default()
        };
        let mut times = Vec::with_capacity(500);
        for _ in 0..500 {
            let now = Instant::now();
            std::hint::black_box((render(&s), render(&s)));
            times.push(now.elapsed());
        }
        times.sort();
        eprintln!(
            "remote render pair 128x64 p50={:?} p99={:?}",
            times[250], times[495]
        );
        assert!(
            times[495] < PERIOD,
            "isolated render budget exceeded; not a native refresh qualification"
        );
    }
}
