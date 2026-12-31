//! Optional callback observation for a qualified output configuration.
//! Both paths use the normal Rodio mixer. Without an explicit request
//! the driver and Rodio continue to select the output configuration.
use rodio::{
    cpal::{
        self,
        traits::{DeviceTrait, StreamTrait},
    },
    mixer::{self, Mixer},
    OutputStream, OutputStreamBuilder,
};
use std::sync::{
    atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    Arc,
};

const STABLE: u32 = 32;
const REJECTED: u32 = u32::MAX;

struct Observation {
    requested: u32,
    matches: AtomicU32,
}

impl Observation {
    fn new(requested: u32) -> Self {
        Self {
            requested,
            matches: 0.into(),
        }
    }

    // Single writer. No allocation, locks, timestamps or retry loop.
    fn observe(&self, samples: usize, channels: u16) {
        let n = self.matches.load(Ordering::Relaxed);
        if n == REJECTED {
            return;
        }
        if channels == 0 || samples != self.requested as usize * usize::from(channels) {
            self.matches.store(REJECTED, Ordering::Release);
        } else if n < STABLE {
            self.matches.store(n + 1, Ordering::Release);
        }
    }

    fn verified(&self) -> Option<u32> {
        (self.matches.load(Ordering::Acquire) == STABLE).then_some(self.requested)
    }
}

pub(super) struct Stream {
    output: Output,
    pub mixer: Mixer,
    pub channels: u16,
    pub rate: u32,
    pub failed: Arc<AtomicBool>,
    pub errors: Arc<AtomicU64>,
}

enum Output {
    Driver(OutputStream),
    Measured {
        _stream: cpal::Stream,
        observed: Arc<Observation>,
    },
}

fn attempt<T, E>(
    request: Option<u32>,
    fixed: impl FnOnce(u32) -> Option<T>,
    ordinary: impl FnOnce() -> Result<T, E>,
) -> Result<T, E> {
    match request.and_then(fixed) {
        Some(output) => Ok(output),
        None => ordinary(),
    }
}

#[derive(Default)]
struct Errors {
    failed: Arc<AtomicBool>,
    count: Arc<AtomicU64>,
}
impl Errors {
    fn callback(&self) -> impl Fn(cpal::StreamError) + Clone + Send + 'static {
        let failed = self.failed.clone();
        let count = self.count.clone();
        move |_| {
            count.fetch_add(1, Ordering::Relaxed);
            failed.store(true, Ordering::Release);
        }
    }
}

impl Stream {
    pub(super) fn open(
        device: cpal::Device,
        request: Option<u32>,
    ) -> Result<Self, rodio::StreamError> {
        attempt(
            request,
            |n| Self::fixed(&device, n),
            || {
                // Retry the original default configuration on this same device
                // before Rodio attempts other formats. Isolate failed trial errors.
                let errors = Errors::default();
                let stream = OutputStreamBuilder::from_device(device.clone())?
                    .with_error_callback(errors.callback())
                    .open_stream_or_fallback()?;
                Ok(Self {
                    mixer: stream.mixer().clone(),
                    channels: stream.config().channel_count(),
                    rate: stream.config().sample_rate(),
                    output: Output::Driver(stream),
                    failed: errors.failed,
                    errors: errors.count,
                })
            },
        )
    }

    fn fixed(device: &cpal::Device, frames: u32) -> Option<Self> {
        let default = device.default_output_config().ok()?;
        // Never introduce an extra sample conversion or alternate device
        // format for qualification. Other formats retain the default path.
        if default.sample_format() != cpal::SampleFormat::F32 {
            return None;
        }
        let mut config = default.config();
        config.buffer_size = cpal::BufferSize::Fixed(frames);
        let channels = config.channels;
        let rate = config.sample_rate.0;
        if channels == 0 || channels > crate::mixer_dsp::MAX_CHANNELS || rate == 0 {
            return None;
        }
        let (mixer, mut source) = mixer::mixer(channels, rate);
        let observed = Arc::new(Observation::new(frames));
        let counter = observed.clone();
        let errors = Errors::default();
        let stream = device
            .build_output_stream(
                &config,
                move |output: &mut [f32], _| {
                    counter.observe(output.len(), channels);
                    for sample in output {
                        *sample = source.next().unwrap_or_default();
                    }
                },
                errors.callback(),
                None,
            )
            .ok()?;
        stream.play().ok()?;
        Some(Self {
            output: Output::Measured {
                _stream: stream,
                observed,
            },
            mixer,
            channels,
            rate,
            failed: errors.failed,
            errors: errors.count,
        })
    }

    pub(super) fn format(&self) -> cpal::SampleFormat {
        match &self.output {
            Output::Driver(stream) => stream.config().sample_format(),
            Output::Measured { .. } => cpal::SampleFormat::F32,
        }
    }

    pub(super) fn frames(&self) -> Option<u32> {
        match &self.output {
            Output::Driver(_) => None,
            Output::Measured { observed, .. } => observed.verified(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stem_callback_observed_size_must_match_and_stay_stable_without_allocations() {
        for channels in [1, 2, 4, 8] {
            let count = Observation::new(256);
            let block = 256 * usize::from(channels);
            let heap = crate::looping::measured_heap(|| {
                for _ in 0..STABLE {
                    assert_eq!(count.verified(), None);
                    count.observe(block, channels);
                }
                assert_eq!(count.verified(), Some(256));
                count.observe(block / 2, channels);
                for _ in 0..1000 {
                    count.observe(block, channels);
                }
                assert_eq!(count.verified(), None);
            });
            assert_eq!(
                (heap.allocations, heap.deallocations, heap.reallocations),
                (0, 0, 0)
            );
            let bad = Observation::new(256);
            bad.observe(block + 1, channels);
            for _ in 0..STABLE {
                bad.observe(block, channels);
            }
            assert_eq!(bad.verified(), None);
        }
    }

    #[test]
    fn stem_callback_fallback_tries_original_default_and_never_reuses_trial_errors() {
        for (request, worked, trace) in [
            (None, false, 2),
            (Some(256), false, 12),
            (Some(256), true, 1),
        ] {
            let sequence = std::cell::Cell::new(0);
            let result = attempt(
                request,
                |n| {
                    assert_eq!(n, 256);
                    sequence.set(1);
                    let trial = Errors::default();
                    if worked {
                        Some(trial)
                    } else {
                        trial.callback()(cpal::StreamError::DeviceNotAvailable);
                        None
                    }
                },
                || {
                    sequence.set(sequence.get() * 10 + 2);
                    Ok::<_, ()>(Errors::default())
                },
            )
            .unwrap();
            assert_eq!(sequence.get(), trace);
            assert!(!result.failed.load(Ordering::Acquire));
            assert_eq!(result.count.load(Ordering::Acquire), 0);
        }
    }
}
