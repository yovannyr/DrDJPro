//! Plan in source time, fade in output frames. Only resolve section maps when
//! a pair changes, the user edits its points, or a new analysis arrives.
use super::*;
use crate::library_store::smart_playlists::MixPreferences;
use crate::track_structure::Section;

#[derive(Clone, Copy)]
pub(super) struct Transition {
    pub exit: Duration,
    pub entry: Duration,
    pub end: Duration,
    pub next_end: Duration,
    pub seconds: f64,
    pub factor: Option<f64>,
    pub revisions: [u64; 2],
    pub manual: bool,
}

fn millis(position: Duration) -> i32 {
    position.as_millis().min(86_400_000) as i32
}

fn musical(section: &&Section) -> bool {
    section.kind != "Trim" && section.end > section.start
}

// DJ mix always follows musical edges. The checkbox belongs to Auto Play.
fn use_sections(options: &MixPreferences) -> bool {
    !options.auto_play || options.skip_trim
}

fn stop_point(
    options: &MixPreferences,
    duration: Duration,
    entry: Duration,
    sections: &[Section],
) -> Duration {
    let mut end = duration;
    if use_sections(options) {
        if let Some(trim) = sections.last().filter(|s| s.kind == "Trim") {
            end = end.min(Duration::from_millis(trim.start));
        }
    }
    if options.auto_play && options.limit_seconds > 0 {
        let limit = Duration::from_secs(options.limit_seconds as u64);
        end = end.min(entry.saturating_add(limit));
    }
    end
}

// Keep a downbeat within the selected outgoing section. When a section has
// been cut manually, its exact start takes precedence over grid rounding.
fn align_exit(source: &DeckSnapshot, earliest: Duration, end: Duration) -> Duration {
    let Some(grid) = source.grid else {
        return earliest;
    };
    let ms = earliest.as_millis() as u64;
    let bar = grid.bar_beat_at_ms(ms).0;
    [bar, bar.saturating_add(1)]
        .into_iter()
        .filter_map(|b| grid.bar_start_ms(u32::try_from(b).ok()?))
        .map(Duration::from_millis)
        .find(|at| *at >= earliest && *at < end)
        .unwrap_or(earliest)
}

fn bpm_at(s: &DeckSnapshot, at: Duration, speed: f64) -> String {
    s.grid
        .map(|grid| grid.bpm_at_position(at))
        .or_else(|| s.tempo.map(|tempo| tempo.bpm))
        .filter(|value| value.is_finite() && *value > 0.)
        .map_or_else(
            || format!("{speed:.3}×"),
            |bpm| format!("{:.1} BPM", bpm * speed),
        )
}

impl AudioController {
    pub(super) fn mix_revisions(&self, run: &Run) -> [u64; 2] {
        [
            self.track_section_revision(run.program),
            self.track_section_revision(run.target()),
        ]
    }

    fn mix_sections(&self, id: DeckId, item: &Item, deck: &DeckSnapshot) -> Vec<Section> {
        let sections = self.track_sections(id);
        if !sections.is_empty() {
            return sections;
        }
        // A stored map can bridge the initial deck analysis. Do not project
        // it over a different, unsaved live grid.
        let library = self.library.borrow();
        let Some(track) = library.track_by_id(item.id).filter(|track| {
            track.path == item.path && (deck.grid.is_none() || deck.grid == track.grid)
        }) else {
            return sections;
        };
        self.library_sections(track)
    }

    pub(super) fn final_stop(&self, run: &Run, source: &DeckSnapshot) -> Duration {
        let sections = if use_sections(&run.options) {
            self.mix_sections(run.program, &run.plan.entries[run.index], source)
        } else {
            Vec::new()
        };
        stop_point(&run.options, source.duration, run.program_entry, &sections)
    }

    // Lack of tempo evidence is not a reason to interrupt playback. Never
    // guess phase, stretch a variable grid, or change a prepared Keylock rate.
    fn mix_factor(&self, run: &Run, source: &DeckSnapshot, incoming: &DeckSnapshot) -> Option<f64> {
        if run.options.auto_play
            || !run.options.tempo
            || [source, incoming]
                .iter()
                .any(|deck| deck.grid.is_some_and(|grid| !grid.is_constant_tempo()))
        {
            return None;
        }
        let target = run.target();
        let factor = if source.grid.is_some() && incoming.grid.is_some() {
            self.tempo_match_target(target).ok()?
        } else {
            deck_bpm(source)? * source.effective_speed / deck_bpm(incoming)?
        };
        if !factor.is_finite()
            || !self.pitch_ranges.get()[Self::grid_index(target)].contains(factor)
        {
            return None;
        }
        let prepared = self.engine.borrow().keylock_factor(target);
        if (self.keylock_requested(target) || prepared.is_some())
            && prepared.is_none_or(|value| (value - factor).abs() > 1e-10)
        {
            return None;
        }
        Some(factor)
    }

    pub(super) fn plan_transition(
        &self,
        run: &mut Run,
        ui: &AppWindow,
        source: &DeckSnapshot,
        incoming: &DeckSnapshot,
        points: Option<(Duration, Duration)>,
    ) -> Result<Transition, String> {
        let target = run.target();
        let simple = run.options.auto_play;
        let (out, into) = if use_sections(&run.options) {
            (
                self.mix_sections(run.program, &run.plan.entries[run.index], source),
                self.mix_sections(target, &run.plan.entries[run.next], incoming),
            )
        } else {
            (Vec::new(), Vec::new())
        };
        let pair = out
            .iter()
            .rfind(musical)
            .zip(into.iter().find(musical))
            .filter(|(a, b)| !simple && a.kind != "Unknown" && b.kind != "Unknown");
        let end = stop_point(&run.options, source.duration, run.program_entry, &out);
        let mut entry = if let Some((_, entry)) = points {
            entry
        } else if let Some((_, b)) = pair {
            Duration::from_millis(b.start)
        } else if into.first().is_some_and(|s| s.kind == "Trim") {
            Duration::from_millis(into[0].end)
        } else {
            Duration::ZERO
        };
        let next_end = stop_point(&run.options, incoming.duration, entry, &into);
        if end.is_zero()
            || entry >= next_end
            || points.is_some_and(|(exit, _)| exit < source.position || exit >= end)
        {
            return Err("Check both mix points.".into());
        }
        let factor = self.mix_factor(run, source, incoming);
        let rate = factor.unwrap_or(1.);
        let speed = source.effective_speed.max(0.01);
        let available = (next_end - entry).as_secs_f64() / rate;
        let mut seconds = if simple {
            // Reserve room on short clips for both adjacent fades.
            f64::from(run.options.play_seconds.clamp(0, 10)).min(available * 0.5)
        } else {
            f64::from(run.options.seconds.clamp(15, 60)).min(available - 0.5)
        };
        if !simple && seconds <= 0. {
            return Err("Next track is too short for this fade".into());
        }
        let exit = if let Some((exit, _)) = points {
            exit
        } else if let Some((a, b)) = pair {
            let start = Duration::from_millis(a.start);
            let finish = Duration::from_millis(a.end).min(end);
            let span = Duration::from_millis(b.end - b.start).as_secs_f64() / rate;
            seconds = seconds.min(span);
            let earliest = finish.saturating_sub(Duration::from_secs_f64(seconds * speed));
            let exit = if earliest <= start {
                start
            } else {
                align_exit(source, earliest, finish)
            };
            seconds = seconds.min(finish.saturating_sub(exit).as_secs_f64() / speed);
            // End a long intro with the outro. Do not cut into a verse or
            // move the entry past the final usable half-second of the track.
            if b.kind == "Intro" && Duration::from_millis(b.end) < next_end {
                let latest = Duration::from_millis(b.end)
                    .saturating_sub(Duration::from_secs_f64(seconds * rate));
                let reserve = Duration::from_secs_f64((seconds + 0.5) * rate);
                if latest > entry && next_end.saturating_sub(latest) >= reserve {
                    entry = latest;
                }
            }
            exit
        } else {
            end.saturating_sub(Duration::from_secs_f64(seconds * speed))
        };
        seconds = seconds.min(end.saturating_sub(exit).as_secs_f64() / speed);
        if !simple && seconds <= 0. {
            return Err("Check both mix points.".into());
        }
        let transition = Transition {
            exit,
            entry,
            end,
            next_end,
            seconds,
            factor,
            revisions: self.mix_revisions(run),
            manual: points.is_some(),
        };
        // Position the paused deck now, not on the critical start tick. Keep
        // ownership stamps in sync only for our own successful commands.
        let engine = self.engine.borrow();
        if incoming.position != entry {
            engine.seek_position(target, entry)?;
        }
        if factor.is_none() && (incoming.requested_speed - 1.).abs() > 1e-10 {
            engine.set_speed(target, 1.)?;
        }
        run.next_version = engine.command_version(target);
        run.next_token = engine.renderer_token(target);
        run.ramp = None;
        let mut method = if simple {
            native("Original tempo")
        } else if points.is_some() {
            native("Mix points changed")
        } else if let Some((a, b)) = pair {
            format!("{} · {} → {}", native("Sections"), a.label, b.label)
        } else {
            native("Time-based fade")
        };
        if simple && run.options.skip_trim && (out.is_empty() || into.is_empty()) {
            method.push_str(&format!(" · {}", native("Time-based fade")));
        }
        if !simple && run.options.tempo && factor.is_none() {
            method.push_str(&format!(" · {}", native("Auto BPM unavailable")));
        }
        let reference = bpm_at(source, exit, speed);
        let tempo = bpm_at(incoming, entry, rate);
        let curve = if factor.is_some() {
            format!(
                "{} → {tempo}",
                bpm_at(incoming, entry, incoming.effective_speed)
            )
        } else {
            tempo
        };
        let panel = ui.planning_dialog();
        panel.set_auto_exit_ms(millis(exit));
        panel.set_auto_entry_ms(millis(entry));
        panel.set_auto_pair(
            format!(
            "{method} · {:?} {:.3} s ({reference}) → {target:?} {:.3} s ({curve}) · {seconds:.2} s",
            run.program, exit.as_secs_f64(), entry.as_secs_f64()
        )
            .into(),
        );
        Ok(transition)
    }

    pub(super) fn edit_mix_points(&self, ui: &AppWindow, reset: bool) -> Result<(), String> {
        let mut state = self.auto_queue.borrow_mut();
        let run = state.as_mut().ok_or("Start Automix first")?;
        if !matches!(run.phase, Phase::Ready) || run.options.auto_play {
            return Err("Wait for the next deck".into());
        }
        self.mix_guard(ui)?;
        let engine = self.engine.borrow();
        let source = engine.snapshot(run.program);
        let incoming = engine.snapshot(run.target());
        self.validate_mix_owner(run, ui, &engine)?;
        if !source.playing || incoming.playing {
            return Err("Transport changed. Manual control.".into());
        }
        let panel = ui.planning_dialog();
        let points = (!reset).then(|| {
            (
                Duration::from_millis(panel.get_auto_exit_ms() as u64),
                Duration::from_millis(panel.get_auto_entry_ms() as u64),
            )
        });
        let plan = self.plan_transition(run, ui, &source, &incoming, points)?;
        run.transition = Some(plan);
        panel.set_auto_status(native("Ready").into());
        Ok(())
    }
}

#[test]
fn ts12_final_trim_is_independent_of_the_auto_play_checkbox_in_dj_mix() {
    let ms = Duration::from_millis;
    let sections = [
        Section::new(0, 41800, "Outro"),
        Section::new(41800, 42300, "Trim"),
    ];
    for (auto_play, skip_trim, expected) in [
        (false, false, 41800),
        (false, true, 41800),
        (true, false, 42300),
        (true, true, 41800),
    ] {
        let options = MixPreferences {
            auto_play,
            skip_trim,
            ..Default::default()
        };
        assert_eq!(
            stop_point(&options, ms(42300), ms(1900), &sections),
            ms(expected)
        );
        assert_eq!(stop_point(&options, ms(42300), ms(1900), &[]), ms(42300));
    }
}
