//! Bounded single-producer PCM handoff; no native or decoder work in callback.
use crate::{
    calibration::Processor,
    detection::{Selection, Selector},
    Calibration, Error, Observation, Record, MAX_BLOCK_FRAMES,
};
use std::{
    cell::Cell,
    marker::PhantomData,
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

const CAPACITY: usize = 8192;
struct Ring {
    pcm: Box<[AtomicU32]>,
    times: Box<[AtomicU64]>,
    started: Instant,
    head: AtomicUsize,
    tail: AtomicUsize,
    lost: AtomicU64,
    failed: Arc<AtomicBool>,
}
impl Ring {
    fn new() -> Self {
        Self {
            pcm: (0..CAPACITY).map(|_| AtomicU32::new(0)).collect(),
            times: (0..CAPACITY).map(|_| AtomicU64::new(0)).collect(),
            started: Instant::now(),
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
            lost: AtomicU64::new(0),
            failed: Arc::new(AtomicBool::new(false)),
        }
    }
    fn push(&self, left: i16, right: i16, timestamp: u64) {
        let head = self.head.load(Ordering::Relaxed);
        if head.wrapping_sub(self.tail.load(Ordering::Acquire)) == CAPACITY {
            self.lost.fetch_add(1, Ordering::Relaxed);
            return;
        }
        self.pcm[head % CAPACITY].store(
            u32::from(left as u16) | (u32::from(right as u16) << 16),
            Ordering::Relaxed,
        );
        self.times[head % CAPACITY].store(timestamp, Ordering::Relaxed);
        self.head.store(head.wrapping_add(1), Ordering::Release);
    }
    fn pop(&self) -> Option<[i16; 2]> {
        let tail = self.tail.load(Ordering::Relaxed);
        if tail == self.head.load(Ordering::Acquire) {
            return None;
        }
        let value = self.pcm[tail % CAPACITY].load(Ordering::Relaxed);
        self.tail.store(tail.wrapping_add(1), Ordering::Release);
        Some([value as i16, (value >> 16) as i16])
    }
    fn len(&self) -> usize {
        self.head
            .load(Ordering::Acquire)
            .wrapping_sub(self.tail.load(Ordering::Relaxed))
    }
    fn micros(&self) -> u64 {
        self.started.elapsed().as_micros() as u64
    }
    fn oldest_time(&self) -> Option<u64> {
        let tail = self.tail.load(Ordering::Relaxed);
        (tail != self.head.load(Ordering::Acquire))
            .then(|| self.times[tail % CAPACITY].load(Ordering::Relaxed))
    }
    fn stale(&self) -> bool {
        self.len() == CAPACITY
            || self
                .oldest_time()
                .is_some_and(|time| self.micros().saturating_sub(time) > 20000)
    }
    fn discard(&self) -> usize {
        let head = self.head.load(Ordering::Acquire);
        let previous = self.tail.swap(head, Ordering::Release);
        head.wrapping_sub(previous)
    }
}
/// Error callback signal. Setting it does not allocate, format or lock.
#[derive(Clone)]
pub struct StreamFailure(Arc<AtomicBool>);
impl StreamFailure {
    /// Mark capture failed; the worker publishes loss before native cleanup.
    pub fn signal(&self) {
        self.0.store(true, Ordering::Release);
    }
}
/// Single PCM producer: not Clone or Sync. Move it into one serialized callback.
/// The input callback copies frames only; all decoding is performed on a worker.
pub struct InputProducer {
    ring: Arc<Ring>,
    _single: PhantomData<Cell<()>>,
}
impl InputProducer {
    /// Separate error callback may signal failure concurrently with data input.
    pub fn failure(&self) -> StreamFailure {
        StreamFailure(Arc::clone(&self.ring.failed))
    }
    /// Feed complete stereo i16 frames. Malformed blocks fail capture explicitly.
    pub fn stereo(&mut self, pcm: &[i16]) {
        let (frames, remainder) = pcm.as_chunks::<2>();
        if !remainder.is_empty() {
            self.failure().signal();
            return;
        }
        let timestamp = self.ring.micros();
        for [left, right] in frames {
            self.ring.push(*left, *right, timestamp);
        }
    }
    pub(crate) fn interleaved<T: Copy>(
        &mut self,
        pcm: &[T],
        channels: usize,
        convert: impl Fn(T) -> Option<i16>,
    ) {
        if channels < 2 || !pcm.len().is_multiple_of(channels) {
            self.failure().signal();
            return;
        }
        let timestamp = self.ring.micros();
        for frame in pcm.chunks_exact(channels) {
            let (Some(left), Some(right)) = (convert(frame[0]), convert(frame[1])) else {
                self.failure().signal();
                return;
            };
            self.ring.push(left, right, timestamp);
        }
    }
}
/// Current worker observation. Tracking does not by itself start playback.
#[derive(Clone, Debug)]
pub enum InputState {
    Starting,
    SignalLost,
    Tracking(Observation),
    Failed(String),
    Stopped,
}
/// An observation timestamp is worker completion time, not hardware arrival time.
#[derive(Clone, Debug)]
pub struct InputSnapshot {
    pub revision: u64,
    pub epoch: u64,
    pub state: InputState,
    pub lost_frames: u64,
    pub observed_at: Instant,
}
/// Worker measurements published together with exactly one input snapshot.
#[derive(Clone, Copy, Debug, Default)]
pub struct Telemetry {
    /// Explicit choice or the edition locked by automatic detection.
    pub record: Option<Record>,
    /// Multiple editions produced valid positions. An explicit choice is required.
    pub ambiguous: bool,
    /// The explicitly selected relative decoder has learned its reference.
    pub relative_ready: bool,
    /// Signal quality and tracking accuracy, in percent.
    pub quality: f32,
    pub accuracy: f32,
    pub gain_db: f32,
    pub calibrated: bool,
    /// Changes on overflow, stale PCM or capture timeout. Re-arm after a change.
    pub hard_epoch: u64,
}
impl Telemetry {
    fn discontinuity(&mut self, selector: &mut Selector, processor: &mut Processor) {
        selector.reset();
        processor.reset();
        *self = Self {
            record: selector.record(),
            ambiguous: selector.ambiguous(),
            relative_ready: selector.relative_ready(),
            hard_epoch: self.hard_epoch.saturating_add(1),
            ..Self::default()
        };
    }

    fn update(&mut self, selector: &Selector, processor: &Processor) {
        self.record = selector.record();
        self.ambiguous = selector.ambiguous();
        self.relative_ready = selector.relative_ready();
        (self.quality, self.accuracy, self.gain_db, self.calibrated) = processor.stats();
    }
}

type Published = Arc<Mutex<(Arc<InputSnapshot>, Telemetry)>>;

/// Owned reader/decoder. Drop signals stop without joining blocked native cleanup.
pub struct InputCapture {
    snapshot: Published,
    stop: Arc<AtomicBool>,
}
/// Two-phase native ownership: return the guard before starting it, so a start
/// failure can be published before a potentially blocking stream destructor.
pub trait InputStream: 'static {
    /// Start exactly once on its owning worker; errors never imply a retry.
    fn start(&mut self) -> Result<(), String>;
}
struct ExitState(Published);
impl Drop for ExitState {
    fn drop(&mut self) {
        let mut slot = self.0.lock().unwrap_or_else(|error| error.into_inner());
        if !matches!(slot.0.state, InputState::Failed(_) | InputState::Stopped) {
            let mut state = slot.0.as_ref().clone();
            state.revision = state.revision.saturating_add(1);
            state.state = InputState::Stopped;
            state.observed_at = Instant::now();
            slot.0 = Arc::new(state);
            slot.1.relative_ready = false;
        }
    }
}
impl InputCapture {
    /// Start an explicitly chosen input. No automatic device replacement/restart.
    pub fn native(
        device: crate::InputDevice,
        record: Record,
        phono: bool,
    ) -> std::io::Result<Self> {
        Self::configured(device, Some(record), phono, Calibration::default())
    }
    /// Select an input and calibration. With no edition selected, the worker
    /// probes all supported records before publishing its first position.
    pub fn configured(
        device: crate::InputDevice,
        record: Option<Record>,
        phono: bool,
        calibration: Calibration,
    ) -> std::io::Result<Self> {
        Self::spawn_configured(
            device.rate,
            Selection::Profiles(record),
            phono,
            calibration,
            move |producer| crate::native_input::open(device, producer),
        )
    }
    /// Learn relative control from calibrated PCM alone. No xwax profile is
    /// probed, so its phono threshold does not affect the measured reference.
    /// Never interpret an observation from this mode as an absolute cue point.
    pub fn learn_relative(
        device: crate::InputDevice,
        phono: bool,
        calibration: Calibration,
    ) -> std::io::Result<Self> {
        Self::spawn_configured(
            device.rate,
            Selection::LearnRelative,
            phono,
            calibration,
            move |producer| crate::native_input::open(device, producer),
        )
    }
    /// Backend factory and guard are constructed/retained/dropped on the worker.
    /// The factory starts one producer, retains it in its guard, and must return
    /// errors before potentially blocking destruction of an established stream.
    pub fn spawn<G: InputStream>(
        rate: u32,
        record: Record,
        phono: bool,
        factory: impl FnOnce(InputProducer) -> Result<G, String> + Send + 'static,
    ) -> std::io::Result<Self> {
        Self::spawn_configured(
            rate,
            Selection::Profiles(Some(record)),
            phono,
            Calibration::default(),
            factory,
        )
    }
    fn spawn_configured<G: InputStream>(
        rate: u32,
        selection: Selection,
        phono: bool,
        calibration: Calibration,
        factory: impl FnOnce(InputProducer) -> Result<G, String> + Send + 'static,
    ) -> std::io::Result<Self> {
        if !(8000..=192000).contains(&rate) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                Error::InvalidRate,
            ));
        }
        let stop = Arc::new(AtomicBool::new(false));
        let mut state = InputSnapshot {
            revision: 0,
            epoch: 1,
            state: InputState::Starting,
            lost_frames: 0,
            observed_at: Instant::now(),
        };
        let mut telemetry = Telemetry {
            record: match selection {
                Selection::Profiles(record) => record,
                Selection::LearnRelative => None,
            },
            ..Telemetry::default()
        };
        let snapshot = Arc::new(Mutex::new((Arc::new(state.clone()), telemetry)));
        let worker_stop = Arc::clone(&stop);
        let published = Arc::clone(&snapshot);
        thread::Builder::new()
            .name("dvs-input".into())
            .spawn(move || {
                let publish = |state: &mut InputSnapshot, telemetry: Telemetry| {
                    state.revision = state.revision.saturating_add(1);
                    state.observed_at = Instant::now();
                    *published.lock().unwrap_or_else(|error| error.into_inner()) =
                        (Arc::new(state.clone()), telemetry);
                };
                let mut stream = None;
                // Declared after stream: unwind publishes stop before guard cleanup.
                let _exit = ExitState(Arc::clone(&published));
                let result = (|| -> Result<(), String> {
                    // Allocate/filter initialization precedes input capture.
                    let mut selector =
                        Selector::new(selection, rate, phono).map_err(|error| error.to_string())?;
                    let mut processor = Processor::new(rate, calibration);
                    let ring = Arc::new(Ring::new());
                    let producer = InputProducer {
                        ring: Arc::clone(&ring),
                        _single: PhantomData,
                    };
                    if worker_stop.load(Ordering::Acquire) {
                        return Ok(());
                    }
                    stream = Some(factory(producer)?);
                    stream.as_mut().ok_or("Input stream missing")?.start()?;
                    let mut overflow = 0;
                    let mut last_input = Some(Instant::now());
                    let mut pcm = [0; MAX_BLOCK_FRAMES * 2];
                    while !worker_stop.load(Ordering::Acquire) {
                        if ring.failed.load(Ordering::Acquire) {
                            return Err("Audio input stream failed".into());
                        }
                        let lost = ring.lost.load(Ordering::Acquire);
                        // A fresh callback arriving after a pause must not hide a
                        // timeout, even when the previous position was undecodable.
                        let timed_out = last_input
                            .is_some_and(|time| time.elapsed() >= Duration::from_millis(50));
                        if lost != overflow || ring.stale() || timed_out {
                            state.lost_frames = state
                                .lost_frames
                                .saturating_add(lost.wrapping_sub(overflow))
                                .saturating_add(ring.discard() as u64);
                            overflow = lost;
                            telemetry.discontinuity(&mut selector, &mut processor);
                            last_input = None;
                            state.epoch = state.epoch.saturating_add(1);
                            state.state = InputState::SignalLost;
                            publish(&mut state, telemetry);
                            continue;
                        }
                        let oldest = ring.oldest_time();
                        let mut frames = 0;
                        for frame in pcm.as_chunks_mut::<2>().0 {
                            let Some(value) = ring.pop() else {
                                break;
                            };
                            *frame = value;
                            frames += 1;
                        }
                        if frames != 0 {
                            last_input = Some(Instant::now());
                            if ring.lost.load(Ordering::Acquire) != overflow {
                                // Never emit a valid stamp across a callback overflow.
                                state.lost_frames = state.lost_frames.saturating_add(frames as u64);
                                continue;
                            }
                            let samples = &mut pcm[..frames * 2];
                            processor.process(samples);
                            let observation = selector
                                .submit(samples)
                                .map_err(|error| error.to_string())?;
                            if ring.lost.load(Ordering::Acquire) != overflow {
                                state.lost_frames = state.lost_frames.saturating_add(frames as u64);
                                continue;
                            }
                            if oldest.is_some_and(|time| ring.micros().saturating_sub(time) > 20000)
                            {
                                state.lost_frames = state
                                    .lost_frames
                                    .saturating_add(frames as u64)
                                    .saturating_add(ring.discard() as u64);
                                telemetry.discontinuity(&mut selector, &mut processor);
                                last_input = None;
                                state.epoch = state.epoch.saturating_add(1);
                                state.state = InputState::SignalLost;
                                publish(&mut state, telemetry);
                                continue;
                            }
                            processor.observe(observation, frames);
                            telemetry.update(&selector, &processor);
                            state.state = match observation {
                                Some(observation) => InputState::Tracking(observation),
                                None => {
                                    if matches!(state.state, InputState::Tracking(_)) {
                                        state.epoch = state.epoch.saturating_add(1);
                                    }
                                    InputState::SignalLost
                                }
                            };
                            publish(&mut state, telemetry);
                        } else {
                            thread::sleep(Duration::from_millis(1));
                        }
                    }
                    Ok(())
                })();
                state.state = match result {
                    Err(error) => InputState::Failed(error),
                    Ok(()) => InputState::Stopped,
                };
                telemetry.relative_ready = false;
                publish(&mut state, telemetry); // before a driver's potentially blocking destructor
                drop(stream);
            })?;
        Ok(Self { snapshot, stop })
    }
    /// Nonwaiting UI/control-plane read. Callers must also reject old timestamps
    /// if the native backend/worker stalls. This is not an audio callback API.
    pub fn try_snapshot(&self) -> Option<Arc<InputSnapshot>> {
        self.try_reading().map(|(snapshot, _)| snapshot)
    }
    /// Read observation and measurements from the same revision without waiting.
    pub fn try_reading(&self) -> Option<(Arc<InputSnapshot>, Telemetry)> {
        self.snapshot
            .try_lock()
            .ok()
            .map(|slot| (Arc::clone(&slot.0), slot.1))
    }
}
impl Drop for InputCapture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    #[test]
    fn old_short_input_is_rejected_by_wall_time_not_only_queue_length() {
        let ring = Ring {
            started: Instant::now() - Duration::from_millis(100),
            ..Ring::new()
        };
        ring.push(1, 2, 0);
        assert_eq!(ring.len(), 1);
        assert!(ring.stale());
        assert_eq!(ring.discard(), 1);
        assert!(!ring.stale());
    }
    #[test]
    fn pcm_ring_is_bounded_preserves_stereo_order_and_reports_overflow() {
        let ring = Ring::new();
        for index in 0..CAPACITY + 9 {
            ring.push(index as i16, !(index as i16), 0);
        }
        assert_eq!(ring.len(), CAPACITY);
        assert_eq!(ring.lost.load(Ordering::Acquire), 9);
        for index in 0..CAPACITY {
            assert_eq!(ring.pop(), Some([index as i16, !(index as i16)]));
        }
        assert!(ring.pop().is_none());
        // Exercise modular counters at usize wrap, not only an array index wrap.
        ring.head.store(usize::MAX - 1, Ordering::Relaxed);
        ring.tail.store(usize::MAX - 1, Ordering::Relaxed);
        for _ in 0..4 {
            ring.push(i16::MIN, i16::MAX, 0);
        }
        assert_eq!(ring.len(), 4);
        for _ in 0..4 {
            assert_eq!(ring.pop(), Some([i16::MIN, i16::MAX]));
        }
    }
    #[test]
    fn stereo_batches_are_fifo_without_overflow_loss_across_ring_wraps() {
        let ring = Arc::new(Ring::new());
        let mut producer = InputProducer {
            ring: Arc::clone(&ring),
            _single: PhantomData,
        };
        // More than two complete ring wraps, drained between bounded callbacks.
        // This isolates the transport's zero-loss contract from worker scheduling
        // and the intentional wall-clock stale-input rejection.
        for batch in 0..64 {
            let frames: Vec<_> = (0..257)
                .map(|i| {
                    let left = ((batch * 257 + i) as i16).wrapping_mul(17);
                    [left, !left]
                })
                .collect();
            let pcm: Vec<_> = frames.iter().flatten().copied().collect();
            producer.stereo(&pcm);
            for expected in frames {
                assert_eq!(ring.pop(), Some(expected));
            }
            assert!(ring.pop().is_none());
            assert_eq!(ring.lost.load(Ordering::Acquire), 0);
            assert!(!ring.failed.load(Ordering::Acquire));
        }
    }
    #[test]
    fn malformed_pcm_and_separate_error_callback_fail_explicitly() {
        let ring = Arc::new(Ring::new());
        let mut producer = InputProducer {
            ring: Arc::clone(&ring),
            _single: PhantomData,
        };
        producer.stereo(&[1]);
        assert!(ring.failed.load(Ordering::Acquire));
        assert_eq!(ring.len(), 0);
        ring.failed.store(false, Ordering::Release);
        producer.interleaved(&[f32::NAN, 1.0], 2, |sample| {
            sample.is_finite().then_some(0)
        });
        assert!(ring.failed.load(Ordering::Acquire));
        ring.failed.store(false, Ordering::Release);
        producer.failure().signal();
        assert!(ring.failed.load(Ordering::Acquire));
    }
    #[test]
    fn callback_copies_first_pair_without_mixing_or_losing_signs() {
        let ring = Arc::new(Ring::new());
        let mut producer = InputProducer {
            ring: Arc::clone(&ring),
            _single: PhantomData,
        };
        producer.interleaved(&[i16::MIN, i16::MAX, 99, 100, -2, 3, 98, 101], 4, Some);
        assert_eq!(ring.pop(), Some([i16::MIN, i16::MAX]));
        assert_eq!(ring.pop(), Some([-2, 3]));
        assert_eq!(ring.len(), 0);
    }
    struct Guard {
        _producer: InputProducer,
        closing: mpsc::Sender<()>,
        gate: mpsc::Receiver<()>,
        start_error: bool,
    }
    impl InputStream for Guard {
        fn start(&mut self) -> Result<(), String> {
            if self.start_error {
                Err("injected play error".into())
            } else {
                Ok(())
            }
        }
    }
    impl Drop for Guard {
        fn drop(&mut self) {
            let _ = self.closing.send(());
            let _ = self.gate.recv();
        }
    }
    #[test]
    fn stream_error_is_published_before_blocked_cleanup_and_stop_never_joins() {
        let (failure_tx, failure_rx) = mpsc::channel();
        let (closing_tx, closing_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let capture = InputCapture::spawn(
            48000,
            Record::SeratoSecondEditionA,
            false,
            move |producer| {
                failure_tx
                    .send((producer.failure(), thread::current().id()))
                    .unwrap();
                Ok(Guard {
                    _producer: producer,
                    closing: closing_tx,
                    gate: release_rx,
                    start_error: false,
                })
            },
        )
        .unwrap();
        let (failure, worker) = failure_rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_ne!(worker, thread::current().id());
        failure.signal();
        closing_rx.recv_timeout(Duration::from_secs(3)).unwrap();
        let state = capture.try_snapshot().unwrap();
        let (dropped_tx, dropped_rx) = mpsc::channel();
        let dropper = thread::spawn(move || {
            drop(capture);
            dropped_tx.send(()).unwrap();
        });
        let stopped = dropped_rx.recv_timeout(Duration::from_millis(200));
        release_tx.send(()).unwrap();
        dropper.join().unwrap();
        assert!(stopped.is_ok());
        assert!(matches!(state.state, InputState::Failed(_)));
    }
    #[test]
    fn overflowing_or_stale_pcm_is_discarded_before_decoding() {
        let (ready_tx, ready_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let capture = InputCapture::spawn(
            48000,
            Record::SeratoSecondEditionA,
            false,
            move |mut producer| {
                producer.stereo(&vec![0; (CAPACITY + 10) * 2]);
                ready_tx.send(()).unwrap();
                // The guard keeps producer alive; construction returns before decode.
                Ok(Guard {
                    _producer: producer,
                    closing: mpsc::channel().0,
                    gate: release_rx,
                    start_error: false,
                })
            },
        )
        .unwrap();
        ready_rx.recv_timeout(Duration::from_secs(3)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        let state = loop {
            if let Some(state) = capture.try_snapshot() {
                if state.lost_frames > 0 {
                    break state;
                }
            }
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(1));
        };
        assert_eq!(state.lost_frames, (CAPACITY + 10) as u64);
        assert!(matches!(state.state, InputState::SignalLost));
        assert_eq!(state.epoch, 2);
        drop(capture);
        release_tx.send(()).unwrap();
    }
    #[test]
    fn play_failure_precedes_guard_cleanup_and_factory_panic_publishes_stop() {
        let (closing_tx, closing_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let capture = InputCapture::spawn(
            48000,
            Record::SeratoSecondEditionA,
            false,
            move |producer| {
                Ok(Guard {
                    _producer: producer,
                    closing: closing_tx,
                    gate: release_rx,
                    start_error: true,
                })
            },
        )
        .unwrap();
        closing_rx.recv_timeout(Duration::from_secs(3)).unwrap();
        let state = capture.try_snapshot().unwrap();
        drop(capture);
        release_tx.send(()).unwrap();
        assert!(
            matches!(&state.state, InputState::Failed(error) if error == "injected play error")
        );
        let capture = InputCapture::spawn(
            48000,
            Record::SeratoSecondEditionA,
            false,
            |_| -> Result<Guard, String> { panic!("injected backend factory panic") },
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if let Some(state) = capture.try_snapshot() {
                if matches!(state.state, InputState::Stopped) {
                    break;
                }
            }
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(1));
        }
    }
}
