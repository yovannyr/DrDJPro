//! Pre-fader stereo cue carried in logical channels 3/4 of the fixed-format bus.
//! The owning engine retains controls across renderer retirement.
use rodio::Source;
use std::{
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
        Arc,
    },
    time::Duration,
};

const CUE: u64 = 1 << 32;
const SMOOTH: u64 = 1 << 33;

pub struct DeckMixControl(AtomicU64, AtomicBool, AtomicBool, AtomicU32);
impl DeckMixControl {
    pub fn new() -> Arc<Self> {
        Arc::new(Self(
            AtomicU64::new(u64::from(1f32.to_bits())),
            AtomicBool::new(false),
            AtomicBool::new(false),
            AtomicU32::new(1f32.to_bits()),
        ))
    }
    #[cfg(test)]
    pub fn gain(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Acquire) as u32)
    }
    /// Apply a discrete routing decision on the next source frame, cancelling any ramp.
    pub fn set_gain(&self, gain: f32) {
        self.publish_gain(gain, false);
    }
    pub(crate) fn set_cut_gain(&self, gain: f32) {
        self.3.store(gain.to_bits(), Ordering::Release);
    }
    /// Dezipper continuous fader motion on the program path only.
    pub fn set_smooth_gain(&self, gain: f32) {
        self.publish_gain(gain, true);
    }
    fn publish_gain(&self, gain: f32, smooth: bool) {
        // One control-plane writer; renderer only reads one coherent frame snapshot.
        let state = self.0.load(Ordering::Acquire);
        if smooth && state as u32 == gain.to_bits() {
            return;
        }
        let mode = if smooth { SMOOTH } else { 0 };
        self.0.store(
            (state & CUE) | mode | u64::from(gain.to_bits()),
            Ordering::Release,
        );
    }
    pub fn set_cue(&self, enabled: bool) {
        let state = self.0.load(Ordering::Acquire);
        self.0.store(
            (state & !CUE) | (u64::from(enabled) << 32),
            Ordering::Release,
        );
    }
    pub fn cue(&self) -> bool {
        self.0.load(Ordering::Acquire) & CUE != 0
    }
    pub fn monitor_mode(&self) -> bool {
        self.2.load(Ordering::Acquire) || self.cue()
    }
    pub fn set_monitor_mode(&self, active: bool) {
        self.2.store(active, Ordering::Release);
    }
    pub fn rendered_cue(&self) -> bool {
        self.1.load(Ordering::Acquire)
    }
}
/// A short stereo transition only on the headphone pair. The source
/// can change again before a transition ends. Always restart from the
/// last emitted pair and never keep stale audio after an invalid read.
#[derive(Default)]
struct StemMonitor {
    lane: u8,
    previous: [f32; 2],
    origin: [f32; 2],
    remaining: u32,
}

impl StemMonitor {
    fn transition(
        &mut self,
        stem: Option<(u8, [f32; 2])>,
        deck: [f32; 2],
        ramp: u32,
    ) -> Option<[f32; 2]> {
        if matches!(stem, Some((0, _))) {
            *self = Self::default();
            return Some([0.; 2]);
        }
        let (lane, mut frame) = stem.unwrap_or((0, deck));
        if self.lane != lane {
            self.origin = self.previous;
            self.lane = lane;
            self.remaining = ramp;
        }
        if self.remaining == 0 && lane == 0 {
            self.previous = deck;
            return None;
        }
        if self.remaining != 0 {
            self.remaining -= 1;
            let old = self.remaining as f32 / ramp as f32;
            frame = std::array::from_fn(|i| self.origin[i] * old + frame[i] * (1. - old));
        }
        self.previous = frame;
        Some(frame)
    }
}

pub struct CueSend<S> {
    render: Option<Arc<crate::deck_render::RenderControl>>,
    stem_pfl: Option<(u8, [f32; 2])>,
    monitor: StemMonitor,
    routing: Option<Arc<crate::output_routing::RoutingControl>>,
    headphones: Option<[f32; 2]>,
    source: S,
    control: Arc<DeckMixControl>,
    channel: u16,
    stereo: [f32; 2],
    gain: f32,
    target: Option<f32>,
    step: f32,
    ramp_frames: u32,
    remaining: u32,
    cue: bool,
}
impl<S: Source> CueSend<S> {
    pub fn new(source: S, control: Arc<DeckMixControl>) -> Self {
        let ramp_frames = source.sample_rate().saturating_mul(3).div_ceil(1000).max(1);
        Self {
            render: None,
            stem_pfl: None,
            monitor: StemMonitor::default(),
            routing: None,
            headphones: None,
            source,
            control,
            channel: 0,
            stereo: [0.; 2],
            gain: 1.,
            target: None,
            step: 0.,
            ramp_frames,
            remaining: 0,
            cue: false,
        }
    }
}
impl<S> CueSend<S> {
    fn advance_gain(&mut self, state: u64) {
        let target = f32::from_bits(state as u32);
        if self.target.is_none() || state & SMOOTH == 0 {
            self.gain = target;
            self.target = Some(target);
            self.remaining = 0;
            return;
        }
        if self.target != Some(target) {
            // Retarget from the last audible level, including mid-ramp changes.
            self.target = Some(target);
            self.remaining = self.ramp_frames;
            self.step = (target - self.gain) / self.ramp_frames as f32;
        }
        if self.remaining > 0 {
            self.remaining -= 1;
            self.gain = if self.remaining == 0 {
                target
            } else {
                self.gain + self.step
            };
        }
    }

    pub(crate) fn bind_routing(&mut self, routing: Arc<crate::output_routing::RoutingControl>) {
        self.routing = Some(routing);
    }
    pub(crate) fn with_routing(
        mut self,
        routing: Arc<crate::output_routing::RoutingControl>,
    ) -> Self {
        self.bind_routing(routing);
        self
    }
    pub(crate) fn with_render(mut self, render: Arc<crate::deck_render::RenderControl>) -> Self {
        self.render = Some(render);
        self
    }
}
impl<S: Source> Iterator for CueSend<S> {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        let sample = self.source.next()?;
        if self.channel == 0 {
            // Read the gate before the normal gain: the control thread publishes
            // the endpoint before retiring a fired cut. Cue remains pre-fader.
            let cut = self.render.as_ref().and_then(|r| r.cut_route());
            let mut state = self.control.0.load(Ordering::Acquire);
            if let Some(incoming) = cut {
                state &= CUE;
                if incoming {
                    state |= u64::from(self.control.3.load(Ordering::Acquire));
                }
            }
            self.advance_gain(state);
            self.cue = state & CUE != 0;
            // Publish what this actual source frame contains, not a later UI request.
            self.stem_pfl = self.render.as_ref().and_then(|r| r.stems.monitor_frame());
            let stem =
                self.stem_pfl.is_some() || self.monitor.lane != 0 || self.monitor.remaining != 0;
            if stem {
                if let Some(routing) = &self.routing {
                    routing.mark_stem_monitor();
                }
            }
            self.control.1.store(self.cue || stem, Ordering::Release);
        }
        let output = match self.channel {
            0..=1 => {
                self.stereo[usize::from(self.channel)] = sample;
                sample * self.gain
            }
            2..=3 if self.source.channels() >= 4 => {
                if self.channel == 2 {
                    let deck = if self.cue { self.stereo } else { [0.; 2] };
                    self.headphones =
                        self.monitor
                            .transition(self.stem_pfl, deck, self.ramp_frames);
                }
                if let Some(frame) = self.headphones {
                    frame[usize::from(self.channel - 2)]
                } else if self.cue {
                    self.stereo[usize::from(self.channel - 2)]
                } else {
                    sample * self.gain
                }
            }
            _ => sample * self.gain,
        };
        self.channel = (self.channel + 1) % self.source.channels();
        Some(output)
    }
}
impl<S: Source> Source for CueSend<S> {
    fn channels(&self) -> u16 {
        self.source.channels()
    }
    fn sample_rate(&self) -> u32 {
        self.source.sample_rate()
    }
    fn current_span_len(&self) -> Option<usize> {
        self.source.current_span_len()
    }
    fn total_duration(&self) -> Option<Duration> {
        self.source.total_duration()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct StereoFrame(u16);
    impl Iterator for StereoFrame {
        type Item = f32;
        fn next(&mut self) -> Option<f32> {
            let sample = [1., -0.5, 0., 0.][usize::from(self.0)];
            self.0 = (self.0 + 1) % 4;
            Some(sample)
        }
    }
    impl Source for StereoFrame {
        fn channels(&self) -> u16 {
            4
        }
        fn sample_rate(&self) -> u32 {
            48000
        }
        fn current_span_len(&self) -> Option<usize> {
            None
        }
        fn total_duration(&self) -> Option<Duration> {
            None
        }
    }
    #[test]
    fn cue_frame_snapshot_preserves_stereo_and_has_no_sample_or_drop_heap_operations() {
        let control = DeckMixControl::new();
        control.set_gain(0.25);
        control.set_cue(true);
        let mut source = CueSend::new(StereoFrame(0), Arc::clone(&control));
        assert_eq!(source.next(), Some(0.25));
        control.set_gain(0.);
        control.set_cue(false);
        assert_eq!(source.next(), Some(-0.125));
        assert_eq!(source.next(), Some(1.));
        assert_eq!(source.next(), Some(-0.5));
        for _ in 0..4 {
            assert_eq!(source.next(), Some(0.));
        }
        control.set_cue(true);
        let stats = crate::looping::measured_heap(|| {
            for _ in 0..20000 {
                std::hint::black_box(source.next());
            }
            drop(source);
        });
        assert_eq!(stats.allocations, 0);
        assert_eq!(stats.reallocations, 0);
        assert_eq!(stats.deallocations, 0);
    }
}
