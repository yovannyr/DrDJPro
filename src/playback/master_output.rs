//! Linked stereo peak protection and master gain before metering and physical output routing.
use rodio::Source;
use std::{
    sync::{
        atomic::{AtomicU32, Ordering},
        Arc,
    },
    time::Duration,
};

pub(super) struct MasterOutput<S> {
    pub(super) meter: super::master_meter::Tap,
    pub(super) dynamics: super::master_dynamics::Dynamics,
    #[cfg(any(feature = "projectm", test))]
    pub(super) visualizer: super::visualizer::Producer,
    source: S,
    control: Arc<AtomicU32>,
    channels: u16,
    channel: u16,
    right: f32,
    level: f32,
    target: f32,
    step: f32,
    ramp: u32,
    remaining: u32,
}

impl<S: Source> MasterOutput<S> {
    pub(super) fn new(source: S) -> (Self, Arc<AtomicU32>) {
        let control = Arc::new(AtomicU32::new(1f32.to_bits()));
        let rate = source.sample_rate();
        (
            Self {
                meter: super::master_meter::Tap::new(rate, source.channels()),
                dynamics: super::master_dynamics::Dynamics::new(rate),
                #[cfg(any(feature = "projectm", test))]
                visualizer: super::visualizer::Producer::new(rate),
                channels: source.channels(),
                source,
                control: Arc::clone(&control),
                channel: 0,
                right: 0.,
                level: 1.,
                target: 1.,
                step: 0.,
                ramp: rate.div_ceil(200).max(1),
                remaining: 0,
            },
            control,
        )
    }
}

impl<S: Source> Iterator for MasterOutput<S> {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        let sample = match self.channel {
            0 => {
                let left = self.source.next()?;
                let right = if self.channels == 1 {
                    left
                } else {
                    self.source.next()?
                };
                let target = f32::from_bits(self.control.load(Ordering::Relaxed));
                if target != self.target {
                    self.target = target;
                    self.remaining = self.ramp;
                    self.step = (target - self.level) / self.ramp as f32;
                }
                if self.remaining > 0 {
                    self.remaining -= 1;
                    self.level = if self.remaining == 0 {
                        target
                    } else {
                        self.level + self.step
                    };
                }
                let left = if left.is_finite() {
                    left * self.level
                } else {
                    0.
                };
                let right = if right.is_finite() {
                    right * self.level
                } else {
                    0.
                };
                let [left, right] = self.dynamics.process(left, right);
                let ([left, right], attenuation) = self.dynamics.limiter.frame([left, right]);
                self.right = right;
                self.dynamics.observe_output(left, self.right, attenuation);
                self.meter.frame(left, right);
                // Only the final logical master. Physical headphone lanes bypass this arm.
                #[cfg(any(feature = "projectm", test))]
                self.visualizer.frame([left, right]);
                left
            }
            1 => self.right,
            _ => self.source.next()?,
        };
        self.channel += 1;
        if self.channel == self.channels {
            self.channel = 0;
        }
        Some(sample)
    }
}
impl<S: Source> Source for MasterOutput<S> {
    fn channels(&self) -> u16 {
        self.channels
    }
    fn sample_rate(&self) -> u32 {
        self.source.sample_rate()
    }
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn total_duration(&self) -> Option<Duration> {
        self.source.total_duration()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn linked_master_preserves_stereo_ratio_and_independent_headphone_pair() {
        let source = rodio::buffer::SamplesBuffer::new(4, 48_000, vec![2., -1., 0.75, -0.25]);
        let (master, _) = MasterOutput::new(source);
        assert_eq!(master.collect::<Vec<_>>(), [1., -0.5, 0.75, -0.25]);
    }

    #[test]
    fn mastering_lookahead_limits_program_and_copies_independent_headphones() {
        let mut frames = vec![0.; 4 * 1_200];
        for frame in frames.as_chunks_mut::<4>().0 {
            frame[2] = 0.75;
            frame[3] = -0.5;
        }
        frames[4 * 700] = 1.;
        let (output, _) = MasterOutput::new(rodio::buffer::SamplesBuffer::new(4, 48_000, frames));
        let mut profile = super::super::master_dynamics::DEFAULTS;
        profile[0] = 1.;
        profile[2] = 1.;
        profile[9] = -6.;
        profile[12] = 2.;
        output.dynamics.control.set(profile).unwrap();
        let samples: Vec<_> = output.collect();
        for frame in samples.as_chunks::<4>().0 {
            assert_eq!(&frame[2..], &[0.75, -0.5]);
        }
        assert!(samples[4 * 700].abs() < 1e-6);
        assert!((samples[4 * 796] - 10_f32.powf(-6. / 20.)).abs() < 1e-5);
    }
}
