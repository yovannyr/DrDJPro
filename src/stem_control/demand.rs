//! Single worker writer, shared by successive requests on one recording.
//! The audio callback never owns or releases a page.
use super::*;
#[cfg(feature = "ml-import")]
use drdjpro_ui_spike::prepared_stems::DEMAND_CAPACITY as CAPACITY;
use drdjpro_ui_spike::prepared_stems::PAGE_FRAMES as PAGE;
#[cfg(not(feature = "ml-import"))]
const CAPACITY: usize = 216 * PAGE;

pub(crate) struct DemandWriter<'a> {
    control: &'a Control,
    preview: &'a Preview,
    window: &'a window::Window,
    epoch: u64,
    end: Option<usize>,
}

impl Control {
    /// Reserve a fresh generation at the command boundary. A competing seek
    /// must never make this command valid at its new position.
    pub(crate) fn reserve_demand(&self, expected: u64) -> Result<u64, String> {
        if self.active()
            || self.audio.get().is_some()
            || self.preview.get().is_some_and(|p| {
                !p.demand || p.writing.load(Ordering::Acquire) || !p.cancel.load(Ordering::Acquire)
            })
        {
            return Err("Stem source already in use".into());
        }
        let epoch = expected
            .checked_add(1)
            .filter(|epoch| *epoch <= u64::MAX >> 16)
            .ok_or("Stem clock expired")?;
        self.generation
            .compare_exchange(expected, epoch, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| "Cancelled")?;
        Ok(epoch)
    }

    /// Build or clear the bounded ring only on the inference worker.
    pub(crate) fn demand_writer(
        &self,
        epoch: u64,
        frames: usize,
        initial: usize,
    ) -> Result<DemandWriter<'_>, String> {
        if self.generation() != epoch
            || initial >= frames
            || self.audio.get().is_some()
            || self.active()
        {
            return Err("Cancelled".into());
        }
        if self.preview.get().is_none() {
            let pcm = Samples::Window(window::Window::demand(frames, CAPACITY)?);
            self.preview
                .set(Preview {
                    smooth_stop: false.into(),
                    generation: 0.into(),
                    demand: true,
                    writing: false.into(),
                    frames,
                    pcm,
                    cancel: Arc::new(true.into()),
                })
                .map_err(|_| "Stem source already in use")?;
        }
        let preview = self.preview.get().ok_or("Missing stem ring")?;
        let Samples::Window(window) = &preview.pcm else {
            return Err("Invalid stem source".into());
        };
        if !preview.demand
            || preview.frames != frames
            || preview
                .writing
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
        {
            return Err("Stem source already in use".into());
        }
        if self.generation() != epoch
            || preview.generation.load(Ordering::Acquire) >= epoch
            || self.audio.get().is_some()
        {
            preview.writing.store(false, Ordering::Release);
            return Err("Cancelled".into());
        }
        let writer = DemandWriter {
            control: self,
            preview,
            window,
            epoch,
            end: None,
        };
        window.reset_demand(epoch, initial);
        preview.smooth_stop.store(false, Ordering::Release);
        preview.generation.store(epoch, Ordering::Release);
        preview.cancel.store(false, Ordering::Release);
        if !writer.current() {
            return Err("Cancelled".into());
        }
        Ok(writer)
    }
}

impl DemandWriter<'_> {
    pub(crate) fn current(&self) -> bool {
        self.control.generation() == self.epoch
            && self.control.audio.get().is_none()
            && !self.preview.cancel.load(Ordering::Acquire)
    }

    pub(crate) fn wanted(&self) -> usize {
        self.window.wanted()
    }

    /// A lost playhead, gap or source reset retires the command. Do not
    /// silently change to another time range with the old mute still armed.
    pub(crate) fn publish(
        &mut self,
        start: usize,
        reset: bool,
        samples: &[[f32; 8]],
    ) -> Result<(), String> {
        let end = start
            .checked_add(samples.len())
            .ok_or("Invalid stem segment")?;
        if samples.is_empty()
            || samples.len() > CAPACITY
            || !start.is_multiple_of(PAGE)
            || end > self.preview.frames
            || (end != self.preview.frames && !end.is_multiple_of(PAGE))
            || reset != self.end.is_none()
            || self.end.is_some_and(|e| e != start)
            || (reset && !(start..end).contains(&self.wanted()))
            || samples.iter().flatten().any(|v| !v.is_finite())
        {
            return Err("Invalid or stale stem range".into());
        }
        for (i, page) in samples.chunks(PAGE).enumerate() {
            if !self.current() {
                return Err("Cancelled".into());
            }
            self.window.write_demand(start / PAGE + i, page)?;
        }
        self.end = Some(end);
        Ok(())
    }
}

impl Drop for DemandWriter<'_> {
    fn drop(&mut self) {
        self.preview.stop();
        self.preview.writing.store(false, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn solo(c: &Control) {
        let mut mix = Mix {
            enabled: true,
            cue: 1,
            ..Default::default()
        };
        mix.strips[0].solo = true;
        c.set(mix);
    }
    const SIGNAL: [f32; 8] = [0.5, -0.5, 0.125, -0.125, 0., 0., 0., 0.];

    #[test]
    fn demand_waits_for_current_stereo_frame_reclaims_ring_and_revokes_a_stale_view() {
        let c = Control::default();
        let frames = PAGE * 5 + 1;
        let epoch = c.reserve_demand(0).unwrap();
        let mut w = c.demand_writer(epoch, frames, PAGE).unwrap();
        assert!(c.reserve_demand(epoch).is_err());
        assert!(c.demand_writer(epoch, frames, 0).is_err());
        assert_eq!(c.preview_position(PAGE as f64, false), Some((0, false)));
        let mut reader = Reader::new(RATE);
        reader.begin(&c, PAGE as f64, true);
        assert_eq!(reader.blend, 0.);
        assert!(w.publish(0, true, &vec![SIGNAL; PAGE]).is_err());
        w.publish(PAGE, true, &vec![SIGNAL; 2 * PAGE]).unwrap();
        assert_eq!(
            c.preview_position(PAGE as f64, false),
            Some((3 * PAGE, true))
        );
        assert_eq!(c.preview_position(0., false), Some((3 * PAGE, false)));
        solo(&c);
        let heap = crate::looping::measured_heap(|| {
            for i in PAGE..PAGE + 400 {
                reader.begin(&c, i as f64, true);
            }
            assert_eq!(reader.blend, 1.);
            assert_eq!(reader.frame, [0.5, -0.5]);
            assert_eq!(c.cue_frame(), reader.frame);
        });
        assert_eq!(
            (heap.allocations, heap.deallocations, heap.reallocations),
            (0, 0, 0)
        );
        let snapshot = c.view();
        let bits = c.bits.load(Ordering::Acquire);
        c.invalidate_preview();
        assert!(!w.current());
        assert!(w.publish(PAGE * 3, false, &vec![SIGNAL; PAGE]).is_err());
        assert_eq!(c.cue_frame(), [0.; 2]);
        drop(w);
        let mut replacement = Reader::for_control(RATE, &c);
        c.set(Mix::default());
        let next = c.reserve_demand(c.generation()).unwrap();
        let mut newer = c.demand_writer(next, frames, 0).unwrap();
        assert_eq!(c.monitor_frame(), Some((0, [0.; 2])));
        assert_eq!(c.cue_frame(), [0.; 2]);
        let new = [0.25, -0.25, 0., 0., 0., 0., 0., 0.];
        assert_eq!(c.preview_position(PAGE as f64, false), Some((0, false)));
        newer.publish(0, true, &vec![new; PAGE * 2]).unwrap();
        assert_eq!(c.monitor_frame(), Some((0, [0.; 2])));
        replacement.begin_view(&c, 0.0.into(), true, bits, c.view());
        assert_eq!(replacement.blend, 0.);
        snapshot.as_ref().unwrap().request(PAGE as f64, None);
        assert_eq!(newer.wanted(), 0);
        reader.begin_view(&c, (PAGE as f64).into(), true, bits, snapshot);
        assert_eq!(reader.blend, 0.);
        assert_eq!(c.cue_frame(), [0.; 2]);
        reader.begin(&c, PAGE as f64, true);
        assert_eq!(reader.blend, 0.);
        solo(&c);
        for i in 0..400 {
            reader.begin(&c, i as f64, true);
        }
        assert_eq!(reader.frame, [0.25, -0.25]);
        c.stop_preview_for_audio();
        assert!(!newer.current());
        reader.begin(&c, 400., true);
        assert!(reader.blend > 0. && reader.blend < 1.);
        assert_eq!(c.cue_frame(), [0.; 2]);
    }

    #[test]
    fn a_captured_view_cannot_render_after_its_writer_drops() {
        let c = Control::default();
        let epoch = c.reserve_demand(0).unwrap();
        let mut writer = c.demand_writer(epoch, PAGE, 0).unwrap();
        writer.publish(0, true, &vec![SIGNAL; PAGE]).unwrap();
        solo(&c);
        let mut reader = Reader::for_control(RATE, &c);
        reader.begin(&c, 10., true);
        assert_eq!(reader.blend, 1.);
        let snapshot = c.view();
        let bits = c.bits.load(Ordering::Acquire);
        drop(writer);
        reader.begin_view(&c, 11.0.into(), true, bits, snapshot);
        assert_eq!(reader.blend, 0.);
        assert_eq!(reader.frame, [0.; 2]);
        assert_eq!(c.cue_frame(), [0.; 2]);
    }

    #[test]
    fn demand_ring_handles_rollover_partial_eof_and_refuses_gaps_and_replays() {
        let c = Control::default();
        let epoch = c.reserve_demand(0).unwrap();
        let mut w = c.demand_writer(epoch, CAPACITY + 1, 0).unwrap();
        let block = vec![SIGNAL; CAPACITY / 2];
        w.publish(0, true, &block).unwrap();
        assert!(w.publish(0, true, &block).is_err());
        assert!(w.publish(CAPACITY, false, &[SIGNAL]).is_err());
        assert!(w.publish(CAPACITY / 2, false, &[[f32::NAN; 8]]).is_err());
        w.publish(CAPACITY / 2, false, &block).unwrap();
        let view = c.view().unwrap();
        assert!(view.sample(0., 0, None).is_some());
        w.publish(CAPACITY, false, &[SIGNAL]).unwrap();
        assert_eq!(view.sample(100., 0, None), None);
        assert_eq!(view.sample(CAPACITY as f64, 0, None), Some([0.5, -0.5]));
        assert_eq!(view.sample((CAPACITY + 1) as f64, 0, None), Some([0.; 2]));
        drop(w);
        assert!(c.failed());
        assert!(c.demand_writer(epoch, CAPACITY + 1, 0).is_err());
        let epoch = c.reserve_demand(epoch).unwrap();
        c.invalidate_preview();
        assert!(c.demand_writer(epoch, CAPACITY + 1, 0).is_err());
    }

    #[test]
    fn no_tail_or_cue_survives_replacement_or_an_unheard_successor() {
        let (_cache, audio) = crate::stem_control::tests::fixture();
        for prepared in [true, false] {
            let c = Control::default();
            let epoch = c.reserve_demand(0).unwrap();
            let mut writer = c.demand_writer(epoch, PAGE, 0).unwrap();
            writer.publish(0, true, &vec![[0.25; 8]; PAGE]).unwrap();
            solo(&c);
            let bits = c.bits.load(Ordering::Acquire);
            let mut reader = Reader::for_control(RATE, &c);
            reader.begin(&c, 0., true);
            assert_eq!(reader.blend, 1.);
            assert_eq!(c.cue_frame(), [0.25; 2]);
            drop(writer);
            c.set(Mix::default());
            if prepared {
                assert!(c.install(audio.clone()));
                let mut fresh = Reader::new(RATE);
                fresh.begin_view(&c, 0.0.into(), true, bits, c.view());
                assert_eq!(fresh.blend, 0.);
                assert_eq!(fresh.mix.cue, 0);
            } else {
                c.invalidate_preview();
                let epoch = c.reserve_demand(c.generation()).unwrap();
                let _next = c.demand_writer(epoch, PAGE, 0).unwrap();
                c.stop_preview_for_audio();
            }
            assert_eq!(c.cue_frame(), [0.; 2]);
            reader.begin(&c, 1., true);
            assert_eq!(reader.blend, 0.);
            assert_eq!(reader.frame, [0.; 2]);
        }
    }
}
