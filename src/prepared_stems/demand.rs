//! Ephemeral On Demand segments. There is one requested position and no
//! backlog. A stream borrows one model and one decoded deck for its lifetime.
use super::{installation, PreviewSession, Result, StemProfile, PAGE_FRAMES};
use drdj_ml::stem_tracking::{Separator, BLOCK};

const OVERLAP: usize = 4 * PAGE_FRAMES;
const STEP: usize = BLOCK - OVERLAP;
const ADVANCE: usize = 96 * PAGE_FRAMES;
const HISTORY: usize = 6 * PAGE_FRAMES;
/// Consumer retention in frames. Keep both windows so filling the next
/// cannot evict the current frame or the delay taps behind it.
pub const DEMAND_CAPACITY: usize = STEP * 2;
const _: () = assert!(ADVANCE + HISTORY < STEP && STEP.is_multiple_of(PAGE_FRAMES));

impl StemProfile<'_> {
    /// This clock, context and overlapping synthesis are distinct from
    /// offline FFmpeg and On Load. They must be qualified separately.
    pub const DEMAND: StemProfile<'static> = StemProfile {
        quality: "demand-cpu-f32-v1",
        decoder: "deck-stereo-f32-44100-v1",
        parameters:
            "fft=4096,hop=1024,frames=512,bins=1024,left=32,block=448,mask=v1,overlap=16,linear",
        ..StemProfile::LOSSLESS
    };
}

/// Worker output on the absolute source clock. There is deliberately no
/// conversion from these incomplete samples to a package or catalog entry.
pub struct Segment {
    /// Discard all previous data before making a discontinuous range visible.
    pub reset: bool,
    /// First source frame (always page aligned).
    pub start: usize,
    /// Absolute order, four stereo pairs per frame. Only EOF may end mid-page.
    pub samples: Vec<[f32; 8]>,
}

#[derive(Default)]
struct Cursor {
    first: usize,
    end: usize,
    pending: Vec<[f32; 8]>,
}

impl Cursor {
    fn pull(
        &mut self,
        frames: usize,
        wanted: usize,
        cancelled: &impl Fn() -> bool,
        infer: impl FnOnce(usize) -> Result<Vec<[f32; 8]>>,
    ) -> Result<Option<Segment>> {
        if wanted >= frames || cancelled() {
            return Err("Invalid or cancelled stem position".into());
        }
        let reset = self.end == 0 || wanted < self.first || wanted > self.end;
        let start = if reset {
            wanted.saturating_sub(HISTORY) / PAGE_FRAMES * PAGE_FRAMES
        } else if self.end == frames || self.end - wanted > ADVANCE {
            return Ok(None);
        } else {
            self.end
        };
        let mut samples = infer(start)?;
        if cancelled() || samples.len() != BLOCK.min(frames - start) {
            return Err("Incomplete or cancelled stem segment".into());
        }
        // Both margins represent the same absolute source frames. Complementary
        // linear gains preserve an identical signal at unity across the seam.
        if !reset {
            if self.pending.len() != OVERLAP || samples.len() < OVERLAP {
                return Err("Inconsistent stem overlap".into());
            }
            for (i, (frame, prior)) in samples.iter_mut().zip(&self.pending).enumerate() {
                let t = i as f32 / (OVERLAP - 1) as f32;
                for (value, old) in frame.iter_mut().zip(prior) {
                    *value = old * (1. - t) + *value * t;
                }
            }
        }
        if samples.iter().flatten().any(|v| !v.is_finite()) || cancelled() {
            return Err("Invalid or cancelled stem output".into());
        }
        self.pending.clear();
        if samples.len() < frames - start {
            self.pending.extend_from_slice(&samples[STEP..]);
            samples.truncate(STEP);
        }
        self.end = start + samples.len();
        self.first = if reset {
            start
        } else {
            // Even one EOF frame replaces an entire page in the ring.
            let evicted = self
                .end
                .saturating_sub(DEMAND_CAPACITY)
                .div_ceil(PAGE_FRAMES);
            self.first.max(evicted * PAGE_FRAMES)
        };
        Ok(Some(Segment {
            reset,
            start,
            samples,
        }))
    }
}

/// A worker drives this stream from the latest requested source frame.
/// Drop it on any transport-generation change, profile change or error.
pub struct DemandStream<'a> {
    pcm: &'a [f32],
    model: ModelLease<'a, Separator>,
    cursor: Cursor,
}

// Only a deliberate, successful end of a stream may return a warm model.
// Cancellation between pulls, early returns and unwinding all drop it.
struct ModelLease<'a, T> {
    cached: &'a mut Option<T>,
    running: Option<T>,
}

impl<T> ModelLease<'_, T> {
    fn run<R>(&mut self, evaluate: impl FnOnce(&mut T) -> Result<R>) -> Result<R> {
        let mut model = self.running.take().ok_or("Stem stream retired")?;
        let result = evaluate(&mut model)?;
        self.running = Some(model);
        Ok(result)
    }

    fn finish(self) {
        *self.cached = self.running;
    }
}

impl PreviewSession {
    /// The scheduler must check the device grant before calling. Only the
    /// original decoded stereo clock is supported here, without resampling.
    pub fn demand<'a>(
        &'a mut self,
        pcm: &'a [f32],
        channels: u16,
        rate: u32,
        cancel: impl Fn() -> bool,
        starting: impl FnOnce(bool),
    ) -> Result<DemandStream<'a>> {
        let previous = self.separator.take();
        if channels != 2
            || rate != 44_100
            || pcm.is_empty()
            || !pcm.len().is_multiple_of(2)
            || (pcm.len() / 2) as u64 > super::MAX_FRAMES
            || cancel()
        {
            return Err("Unsupported or cancelled stem input".into());
        }
        let (models, runtime) = installation()?;
        let verified = Separator::probe(&models, &runtime, &cancel)?;
        starting(previous.is_some());
        let model = match previous {
            Some(model) => model,
            None => Separator::from_verified(verified, &cancel)?,
        };
        if cancel() {
            return Err("cancelled".into());
        }
        Ok(DemandStream {
            pcm,
            model: ModelLease {
                cached: &mut self.separator,
                running: Some(model),
            },
            cursor: Cursor::default(),
        })
    }
}

impl DemandStream<'_> {
    /// None means the consumer already has enough lead or has reached EOF.
    /// The caller checks its generation again before publishing each page.
    pub fn pull(&mut self, wanted: usize, cancel: impl Fn() -> bool) -> Result<Option<Segment>> {
        self.model.run(|model| {
            self.cursor
                .pull(self.pcm.len() / 2, wanted, &cancel, |start| {
                    model.segment(self.pcm, start, &cancel)
                })
        })
    }

    /// Retain the verified model only after a successful stream with output.
    /// Drop without calling this on cancellation or downstream failures.
    pub fn finish(self) {
        if self.cursor.end != 0 {
            self.model.finish();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn only_a_successfully_finished_stream_can_retain_the_model() {
        let mut cached = None;
        for outcome in 0..3 {
            let mut lease = ModelLease {
                cached: &mut cached,
                running: Some(7),
            };
            assert_eq!(lease.run(|m| Ok(*m)).unwrap(), 7);
            match outcome {
                0 => {
                    assert!(lease.run::<()>(|_| Err("cancelled".into())).is_err());
                    assert!(lease
                        .run::<()>(|_| panic!("retry reused retired session"))
                        .is_err());
                    lease.finish();
                }
                1 => { /* abandon between pulls */ }
                _ => lease.finish(),
            }
            assert_eq!(cached, (outcome == 2).then_some(7));
        }
    }

    #[test]
    fn current_window_wins_over_backlog_and_overlaps_share_one_clock() -> Result<()> {
        let frames = BLOCK * 10 + 91;
        let mut c = Cursor::default();
        let wanted = BLOCK * 4 + 871;
        let initial = wanted / PAGE_FRAMES * PAGE_FRAMES - HISTORY;
        let first = c
            .pull(frames, wanted, &|| false, |at| {
                assert_eq!(at, initial);
                let mut out = vec![[0.25; 8]; BLOCK];
                out[STEP + 117][4] = 0.75;
                Ok(out)
            })?
            .unwrap();
        assert!(first.reset);
        assert_eq!((first.start, first.samples.len()), (initial, STEP));
        drop(first);
        let boundary = c.end;
        assert!(c
            .pull(frames, boundary - ADVANCE - 1, &|| false, |_| panic!(
                "ahead"
            ))?
            .is_none());
        let next = c
            .pull(frames, boundary - ADVANCE, &|| false, |at| {
                assert_eq!(at, boundary);
                let mut out = vec![[0.5; 8]; BLOCK];
                out[117][4] = 0.75;
                Ok(out)
            })?
            .unwrap();
        assert!(!next.reset);
        assert_eq!(next.start, boundary);
        assert_eq!(next.samples[0], [0.25; 8]);
        assert_eq!(next.samples[OVERLAP - 1], [0.5; 8]);
        assert!((next.samples[117][4] - 0.75).abs() < 1e-6);
        for pair in next.samples[..OVERLAP].windows(2) {
            assert!((0.0..0.00002).contains(&(pair[1][0] - pair[0][0])));
        }
        drop(next);
        for jump in [frames - 1, 0] {
            let item = c
                .pull(frames, jump, &|| false, |at| {
                    Ok(vec![[0.; 8]; BLOCK.min(frames - at)])
                })?
                .unwrap();
            assert!(item.reset && item.start <= jump && item.start + item.samples.len() > jump);
            assert_eq!(item.samples[0], [0.; 8]);
            if jump == frames - 1 {
                assert_eq!(item.start + item.samples.len(), frames);
                assert!(c
                    .pull(frames, jump, &|| false, |_| panic!("EOF"))?
                    .is_none());
            }
        }
        Ok(())
    }

    #[test]
    fn cancelled_invalid_and_incomplete_inference_never_advance_the_cursor() -> Result<()> {
        let mut c = Cursor::default();
        let frames = 2 * BLOCK;
        assert!(c
            .pull(frames, 0, &|| true, |_| panic!("cancelled"))
            .is_err());
        assert!(c
            .pull(frames, frames, &|| false, |_| panic!("bounds"))
            .is_err());
        assert!(c
            .pull(frames, 0, &|| false, |_| Ok(vec![[0.; 8]; 8]))
            .is_err());
        let stop = Cell::new(false);
        assert!(c
            .pull(frames, 0, &|| stop.get(), |_| {
                stop.set(true);
                Ok(vec![[0.; 8]; BLOCK])
            })
            .is_err());
        assert!(c
            .pull(1, 0, &|| false, |_| Ok(vec![[f32::INFINITY; 8]]))
            .is_err());
        assert_eq!((c.first, c.end, c.pending.len()), (0, 0, 0));
        c.pull(frames, 0, &|| false, |_| Ok(vec![[0.; 8]; BLOCK]))?;
        assert!(c
            .pull(frames, STEP, &|| false, |_| Err("backend failure".into()))
            .is_err());
        assert_eq!((c.end, c.pending.len()), (STEP, OVERLAP));
        Ok(())
    }

    #[test]
    fn one_final_frame_evicts_the_entire_first_ring_page() -> Result<()> {
        let frames = DEMAND_CAPACITY + 1;
        let mut c = Cursor::default();
        for wanted in [0, STEP, 100] {
            let item = c
                .pull(frames, wanted, &|| false, |start| {
                    Ok(vec![[0.; 8]; BLOCK.min(frames - start)])
                })?
                .unwrap();
            assert_eq!(item.reset, wanted != STEP);
            if wanted == STEP {
                assert_eq!(c.first, PAGE_FRAMES);
            } else {
                assert_eq!(item.start, 0);
            }
        }
        Ok(())
    }

    #[test]
    fn rolling_window_bounds_and_short_final_overlap() -> Result<()> {
        let frames = STEP * 5 + OVERLAP + 1;
        let mut c = Cursor::default();
        let mut next = 0;
        while next < frames {
            let block = c
                .pull(frames, next, &|| false, |start| {
                    Ok(vec![[1.; 8]; BLOCK.min(frames - start)])
                })?
                .unwrap();
            assert_eq!(block.reset, next == 0);
            assert_eq!(block.start, next);
            assert!(block.samples.iter().all(|s| *s == [1.; 8]));
            next += block.samples.len();
            assert!(c.end - c.first <= DEMAND_CAPACITY);
            assert!(c.pending.len() <= OVERLAP);
        }
        assert_eq!(next, frames);
        assert!(c.pending.is_empty());
        Ok(())
    }

    #[test]
    fn unsupported_clocks_and_mixed_profiles_stay_separate() {
        let mut session = PreviewSession::default();
        for (pcm, channels, rate) in [
            (&[][..], 2, 44100),
            (&[0.][..], 2, 44100),
            (&[0.; 2][..], 1, 44100),
            (&[0.; 2][..], 2, 48000),
        ] {
            assert!(session
                .demand(pcm, channels, rate, || false, |_| panic!("invalid source"))
                .is_err());
        }
        let live = StemProfile::DEMAND.package_key(&[42; 32]);
        for profile in [StemProfile::LOSSLESS, StemProfile::CURRENT] {
            assert_ne!(profile.package_key(&[42; 32]), live);
        }
    }
}
