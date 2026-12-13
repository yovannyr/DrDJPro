//! Native recording uses one bounded stereo queue shared by three taps on the same renderer.
//! Disk access, metadata and encoding are exclusively worker operations.
pub(crate) mod catalog;
pub(crate) mod preferences;
pub(crate) mod writer;
use crossbeam::queue::ArrayQueue;
use rodio::Source;
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc,
};
use std::time::Duration;

pub(crate) struct Feed {
    gate: AtomicU64,
    writing: AtomicBool,
    pub(crate) frames: ArrayQueue<[f32; 2]>,
    pub(crate) overflow: AtomicBool,
}
impl Feed {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            gate: 0.into(),
            writing: false.into(),
            frames: ArrayQueue::new(131_072),
            overflow: false.into(),
        })
    }
    // The encoder is the only gate owner. A new generation also prevents a stalled
    // renderer from publishing an old frame after pause/resume or a new recording.
    pub(crate) fn select(&self, source: u8) {
        let next = (self.gate.load(Ordering::Relaxed) & !3).wrapping_add(4) | u64::from(source);
        self.gate.store(next, Ordering::SeqCst);
    }
    pub(crate) fn close(&self) {
        self.select(0);
        while self.writing.load(Ordering::SeqCst) {
            std::thread::yield_now();
        }
    }
    fn put(&self, token: u64, frame: [f32; 2]) {
        self.writing.store(true, Ordering::SeqCst);
        if self.gate.load(Ordering::SeqCst) == token
            && !self.overflow.load(Ordering::Relaxed)
            && self.frames.push(frame).is_err()
        {
            self.overflow.store(true, Ordering::Release);
        }
        self.writing.store(false, Ordering::SeqCst);
    }
}

pub(crate) struct Tap<S> {
    inner: S,
    feed: Arc<Feed>,
    source: u8,
    channels: u16,
    channel: u16,
    token: u64,
    left: f32,
}
impl<S: Source> Tap<S> {
    pub(crate) fn new(inner: S, feed: Arc<Feed>, source: u8) -> Self {
        Self {
            channels: inner.channels(),
            inner,
            feed,
            source,
            channel: 0,
            token: 0,
            left: 0.,
        }
    }
}
impl<S: Source> Iterator for Tap<S> {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        let sample = self.inner.next()?;
        if self.channel == 0 {
            self.token = self.feed.gate.load(Ordering::Relaxed);
            self.left = sample;
        }
        if self.token & 3 == u64::from(self.source) && (self.channel == 1 || self.channels == 1) {
            self.feed.put(self.token, [self.left, sample]);
        }
        self.channel += 1;
        if self.channel == self.channels {
            self.channel = 0;
        }
        Some(sample)
    }
}
impl<S: Source> Source for Tap<S> {
    fn current_span_len(&self) -> Option<usize> {
        self.inner.current_span_len()
    }
    fn channels(&self) -> u16 {
        self.channels
    }
    fn sample_rate(&self) -> u32 {
        self.inner.sample_rate()
    }
    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }
}
