//! Play on the next source beat of the running A/B reference. Resolve the
//! musical grid on the control thread, leaving only a frame gate in the mixer.
use super::*;
use crate::beatgrid::QuantizeStep;

impl DualDeckEngine {
    pub(crate) fn pending_quantized_start(&self, id: DeckId) -> bool {
        self.decks[id.index()]
            .borrow()
            .render
            .as_ref()
            .is_some_and(|r| r.pending_beat_start())
    }

    pub(crate) fn cancel_quantized_start(&self, id: DeckId) {
        if let Some(render) = &self.decks[id.index()].borrow().render {
            render.cancel_beat_start();
        }
    }

    /// Keep the paused deck at its exact cue point while the master counts down.
    /// Without a reference a normal Play must still be able to start the first deck.
    pub(crate) fn play_on_next_beat(&self, id: DeckId) -> Result<(), String> {
        if self.output_failed() {
            return Err("Audio output unavailable".into());
        }
        if self.pending_quantized_start(id) {
            self.cancel_quantized_start(id);
            return Ok(());
        }
        let (restart, can_quantize) = {
            let deck = self.decks[id.index()].borrow();
            let track = deck.track.as_ref().ok_or("Load a track first")?;
            let render = deck.render.as_ref().ok_or("Load a track first")?;
            if deck.playing() {
                return Ok(());
            }
            if render.scratching() || render.censoring() {
                return Err("Release the platter before quantized playback".into());
            }
            (render.position() >= track.duration(), deck.grid.is_some())
        };
        let reference = self.decks[1 - id.index()].borrow();
        if !can_quantize || !reference.playing() || reference.grid.is_none() {
            drop(reference);
            self.play(id);
            return Ok(());
        }
        let master = reference.render.as_ref().ok_or("Load a track first")?;
        if master.scratching() || master.censoring() || master.trigger_pending() {
            return Err("Wait for a steady beat on the playing deck".into());
        }
        let track = reference.track.as_ref().ok_or("Load a track first")?;
        let grid = reference.grid.ok_or("Set a beat grid first")?;
        let source_rate = track.samples.sample_rate();
        let speed = reference.speed.ok_or("Load a track first")?;
        let step = u64::from(speed.output_rate().get());
        let units = u64::from(self.output_rate);
        let region = reference.loop_region.filter(|_| reference.loop_active);
        if restart {
            self.cue(id);
        }
        self.apply_sync_factor(id, 1.)?;
        let deck = self.decks[id.index()].borrow();
        let render = deck.render.as_ref().ok_or("Load a track first")?;
        // A callback can complete a block while we sample it. Retry a bounded
        // number of times instead of launching from stale wall-clock estimates.
        for _ in 0..3 {
            let Some(stamp) = master.rendered_stamp() else {
                continue;
            };
            let beat = grid.next_quantized_frame(
                master.stamped_position(stamp),
                source_rate,
                QuantizeStep::Beat,
            )?;
            if beat >= track.samples.frames() || region.is_some_and(|r| beat > r.end) {
                return Err("No complete beat before the end of the playing region".into());
            }
            let distance = (beat as u64 * units).saturating_sub(stamp.phase_units);
            let deadline = stamp.output_frame.saturating_add(distance.div_ceil(step));
            if distance > 0 && render.arm_beat_start(deadline) {
                return Ok(());
            }
        }
        Err("Wait for a steady beat on the playing deck".into())
    }
}
