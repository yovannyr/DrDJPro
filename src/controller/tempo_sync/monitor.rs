//! Read-only beat monitor. Neither UI timing nor drift estimates feed back into playback.
use super::bpm_at;
use crate::{
    deck_render::RenderControl,
    playback::{DeckId, DeckTiming, DualDeckEngine},
    render_bus::{ClockObserver, RenderClock},
    AppWindow, BeatMonitor,
};
use slint::ComponentHandle;
use std::{collections::VecDeque, sync::Weak, time::Duration};

#[derive(Clone, Copy)]
struct Observation {
    frame: u64,
    quarters: [f64; 2],
}

#[derive(Default)]
pub(in crate::controller) struct Monitor {
    clock: ClockObserver,
    sources: Option<[Weak<RenderControl>; 2]>,
    master: Option<DeckId>,
    engaged: bool,
    samples: VecDeque<Observation>,
    drift: Option<f64>,
    last_phase: Option<i32>,
    last_delta: Option<i32>,
    last_drift: Option<i32>,
}

impl Monitor {
    fn reset_drift(&mut self) {
        self.samples.clear();
        self.drift = None;
    }

    // Sample at most ten times per second over five seconds of the output clock.
    // Continuous quarter counts avoid a false jump at the ±180° display boundary.
    fn observe_drift(&mut self, current: Observation, rate: u32, bpm: [f64; 2], lead: usize) {
        let hz = f64::from(rate);
        if let Some(last) = self.samples.back() {
            let elapsed = current.frame.saturating_sub(last.frame) as f64 / hz;
            if current.frame < last.frame
                || elapsed > 0.5
                || (0..2).any(|i| {
                    let expected = bpm[i] * elapsed / 60.;
                    (current.quarters[i] - last.quarters[i] - expected).abs() > 0.05
                })
            {
                self.reset_drift();
            } else if elapsed < 0.1 {
                return;
            }
        }
        while self
            .samples
            .front()
            .is_some_and(|s| current.frame - s.frame > u64::from(rate) * 5)
        {
            self.samples.pop_front();
        }
        self.samples.push_back(current);
        let Some(first) = self.samples.front() else {
            return;
        };
        if current.frame - first.frame < u64::from(rate) * 2 {
            self.drift = None;
            return;
        }
        // Slope of master minus follower in beats/s, converted at the current master BPM.
        let mut sum = [0.; 4];
        for sample in &self.samples {
            let t = (sample.frame - first.frame) as f64 / hz;
            let error = (sample.quarters[lead] - first.quarters[lead])
                - (sample.quarters[1 - lead] - first.quarters[1 - lead]);
            sum[0] += t;
            sum[1] += error;
            sum[2] += t * error;
            sum[3] += t * t;
        }
        let n = self.samples.len() as f64;
        let slope = (n * sum[2] - sum[0] * sum[1]) / (n * sum[3] - sum[0] * sum[0]);
        self.drift = Some(slope * 3_600_000. / bpm[lead]);
    }

    // Use a separate observer so nudging remains visible without relaxing the sync controller.
    fn paired_positions(&mut self, engine: &DualDeckEngine) -> Option<(u64, [Duration; 2])> {
        let sources = [
            engine.renderer_token(DeckId::A)?,
            engine.renderer_token(DeckId::B)?,
        ];
        if !self
            .sources
            .as_ref()
            .is_some_and(|old| old[0].ptr_eq(&sources[0]) && old[1].ptr_eq(&sources[1]))
        {
            self.reset_drift();
            self.clock = ClockObserver::default();
        }
        let a = sources[0].upgrade()?;
        let b = sources[1].upgrade()?;
        self.sources = Some(sources);
        let before = engine.rendered_frames();
        if !self.clock.observe(before, engine.control_now()) {
            return None;
        }
        let left = a.rendered_stamp()?;
        let right = b.rendered_stamp()?;
        let after = engine.rendered_frames();
        (left.output_frame == right.output_frame
            && RenderClock::frame_is_fresh(left.output_frame, before, after, engine.output_rate()))
        .then(|| {
            (
                left.output_frame,
                [a.stamped_position(left), b.stamped_position(right)],
            )
        })
    }

    pub(in crate::controller) fn update(
        &mut self,
        ui: &AppWindow,
        engine: &DualDeckEngine,
        master: Option<DeckId>,
        engaged: bool,
    ) {
        let monitor = ui.global::<BeatMonitor>();
        if master != self.master || self.engaged != engaged {
            self.reset_drift();
            self.master = master;
            self.engaged = engaged;
        }
        let lead = usize::from(master == Some(DeckId::B));
        monitor.set_master(master.map_or(-1, |_| lead as i32));
        monitor.set_engaged(engaged);
        let decks = [DeckId::A, DeckId::B].map(|id| engine.display_timing(id));
        self.paint_positions(ui, engine, &decks);
    }

    pub(in crate::controller) fn paint_positions(
        &mut self,
        ui: &AppWindow,
        engine: &DualDeckEngine,
        decks: &[DeckTiming; 2],
    ) {
        let monitor = ui.global::<BeatMonitor>();
        let lead = usize::from(self.master == Some(DeckId::B));
        let bpm = decks
            .each_ref()
            .map(|d| bpm_at(d.grid, d.position, d.tempo, d.effective_speed));
        let delta = bpm[1 - lead]
            .zip(bpm[lead])
            .map(|(f, m)| ((f - m) * 100.).round() as i32);
        if delta != self.last_delta {
            self.last_delta = delta;
            monitor.set_delta_text(delta.map_or_else(
                || "—".into(),
                |v| format!("{:+.2}", f64::from(v) / 100.).into(),
            ));
        }
        let paired = if decks
            .iter()
            .all(|d| d.playing && d.grid.is_some() && !d.loop_active)
        {
            self.paired_positions(engine)
        } else {
            self.reset_drift();
            None
        };
        let mut quarters = [0.; 2];
        for (i, deck) in decks.iter().enumerate() {
            let position = paired.map_or(deck.position, |(_, positions)| positions[i]);
            let (bar, beat, count, q) = deck
                .grid
                .map_or((0, 0, 0, 0.), |g| g.monitor_position(position));
            quarters[i] = q;
            if i == 0 {
                monitor.set_left_bar(bar as i32);
                monitor.set_left_beat(i32::from(beat));
                monitor.set_left_count(i32::from(count));
            } else {
                monitor.set_right_bar(bar as i32);
                monitor.set_right_beat(i32::from(beat));
                monitor.set_right_count(i32::from(count));
            }
        }
        let phase = if let (Some((frame, _)), [Some(a), Some(b)]) = (paired, bpm) {
            let bpm = [a, b];
            self.observe_drift(
                Observation { frame, quarters },
                engine.output_rate(),
                bpm,
                lead,
            );
            let displacement = (quarters[lead] - quarters[1 - lead]).rem_euclid(1.);
            let error = if displacement > 0.5 {
                displacement - 1.
            } else {
                displacement
            };
            monitor.set_phase(error as f32);
            monitor.set_aligned(error.abs() * 60_000. / bpm[lead] <= 5.);
            Some((error * 360.).round() as i32)
        } else {
            monitor.set_phase(0.);
            monitor.set_aligned(false);
            None
        };
        monitor.set_has_phase(phase.is_some());
        if phase != self.last_phase {
            self.last_phase = phase;
            monitor.set_phase_text(phase.map_or_else(|| "—".into(), |v| format!("{v:+}°").into()));
        }
        let drift = phase.and(self.drift).map(|d| (d * 10.).round() as i32);
        if drift != self.last_drift {
            self.last_drift = drift;
            monitor.set_drift_text(drift.map_or_else(
                || "—".into(),
                |v| format!("{:+.1}", f64::from(v) / 10.).into(),
            ));
        }
    }
}
