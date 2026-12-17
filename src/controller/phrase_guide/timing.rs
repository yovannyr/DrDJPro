//! Read-only correlation of UI ticks, the real render clock and source positions.
//! Sampling and formatting happen on the control thread, never in the renderer.
use super::*;
use std::fmt::Write;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

const CAPACITY: usize = 4096;

struct Sample {
    tick: u64,
    ms: u128,
    frames: u64,
    hz: u32,
    failed: bool,
    errors: u64,
    position: [u128; 2],
    speed: [f64; 2],
    playing: [bool; 2],
    revision: [u64; 2],
}

#[derive(Default)]
pub(super) struct Trace {
    start: Option<(Instant, u128)>,
    samples: VecDeque<Sample>,
    tick: u64,
}

impl Trace {
    fn finish(&mut self, p: &PhraseGuide<'_>) {
        let Some((_, epoch)) = self.start.take() else {
            return;
        };
        let mut csv = String::from("tick,unix_ms,ui_ms,delta_ms,frames,delta_frames,output_hz,output_failed,output_error_reports,A_ms,A_speed,A_playing,A_revision,B_ms,B_speed,B_playing,B_revision\n");
        let mut last: Option<&Sample> = None;
        for s in &self.samples {
            let dt = last.map_or(0, |prev| s.ms.saturating_sub(prev.ms));
            let df = last.map_or(0, |prev| s.frames.saturating_sub(prev.frames));
            let _ = writeln!(
                csv,
                "{},{},{},{dt},{},{df},{},{},{},{},{:.6},{},{},{},{:.6},{},{}",
                s.tick,
                epoch + s.ms,
                s.ms,
                s.frames,
                s.hz,
                s.failed,
                s.errors,
                s.position[0],
                s.speed[0],
                s.playing[0],
                s.revision[0],
                s.position[1],
                s.speed[1],
                s.playing[1],
                s.revision[1]
            );
            last = Some(s);
        }
        p.set_trace_data(csv.into());
        p.set_recording_trace(false);
        self.samples.clear();
    }
}

impl AudioController {
    pub(super) fn wire_guide_trace(self: &Rc<Self>, panel: &PhraseGuide<'_>) {
        let weak = Rc::downgrade(self);
        panel.on_toggle_trace(move || {
            let Some(c) = weak.upgrade() else { return };
            let Some(ui) = c.ui.upgrade() else { return };
            let p = ui.global::<PhraseGuide>();
            let mut state = c.phrase_guide.borrow_mut();
            let trace = &mut state.trace;
            if trace.start.is_some() {
                trace.finish(&p);
            } else {
                let utc = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default();
                trace.start = Some((Instant::now(), utc.as_millis()));
                trace.tick = 0;
                trace.samples = VecDeque::with_capacity(CAPACITY);
                p.set_trace_data(Default::default());
                p.set_recording_trace(true);
            }
        });
    }

    pub(in crate::controller) fn sample_guide_trace(&self) {
        let mut state = self.phrase_guide.borrow_mut();
        let State {
            open, trace, decks, ..
        } = &mut *state;
        let Some((start, _)) = trace.start else {
            return;
        };
        let Some(ui) = self.ui.upgrade() else { return };
        let panel = ui.global::<PhraseGuide>();
        if !*open {
            trace.finish(&panel);
            return;
        }
        let engine = self.engine.borrow();
        let snaps = [engine.snapshot(DeckId::A), engine.snapshot(DeckId::B)];
        trace.tick += 1;
        if trace.samples.len() == CAPACITY {
            trace.samples.pop_front();
        }
        trace.samples.push_back(Sample {
            tick: trace.tick,
            ms: start.elapsed().as_millis(),
            frames: engine.rendered_frames(),
            hz: engine.output_rate(),
            failed: engine.output_failed(),
            errors: engine.output_error_reports(),
            position: std::array::from_fn(|i| snaps[i].position.as_millis()),
            speed: std::array::from_fn(|i| snaps[i].effective_speed),
            playing: std::array::from_fn(|i| snaps[i].playing),
            revision: std::array::from_fn(|i| decks[i].epoch),
        });
        panel.set_trace_tick(trace.tick.min(i32::MAX as u64) as i32);
    }
}
