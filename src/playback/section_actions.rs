//! Resolve one section-end action against a coherent render stamp. All
//! calculations and ownership changes stay on the control thread.
use super::*;
use crate::deck_render::{Boundary, TransportTicket};

fn boundary_frame(track: &PreparedTrack, end: Duration) -> usize {
    // The section map stores milliseconds; a final fractional millisecond
    // still belongs to the last section.
    if end.as_millis() == track.duration().as_millis() {
        track.samples.frames()
    } else {
        frame_at(end, track.samples.sample_rate())
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Action {
    Jump(Duration),
    Loop(Duration, Duration),
    Stems,
    Transport { pause: bool, play_other: bool },
    AutoCut,
}

pub(crate) enum Ticket {
    Position(PendingSectionJump),
    Transport(TransportTicket),
}

impl Ticket {
    pub(crate) fn status(&self) -> SectionJumpStatus {
        match self {
            Self::Position(t) => t.status(),
            Self::Transport(t) => t.status(),
        }
    }

    pub(crate) fn cancel(&self) {
        match self {
            Self::Position(t) => {
                t.cancel_if_pending();
            }
            Self::Transport(t) => t.cancel(),
        }
    }
}

impl DualDeckEngine {
    pub(crate) fn schedule_quantized_section(
        &self,
        id: DeckId,
        target: Duration,
        step: crate::beatgrid::QuantizeStep,
    ) -> Result<PendingSectionJump, String> {
        let (render, at, to) = self.quantized_target(id, target, step)?;
        if self.output_failed()
            || render.active_pad_token() != 0
            || render.trigger_pending()
            || render.pending_beat_start()
        {
            return Err("Wait for a steady playing deck without other triggers.".into());
        }
        let serial = render.schedule_section_jump(at, to);
        Ok(PendingSectionJump { render, serial })
    }

    // The clock of the first frame after a jump is already known. Use that
    // anchor to continue the chain even if the UI has read a later position.
    pub(crate) fn next_chain_frame(
        &self,
        id: DeckId,
        first: u64,
        start: Duration,
        end: Duration,
    ) -> Result<u64, String> {
        let deck = self.decks[id.index()].borrow();
        let track = deck.track.as_ref().ok_or("Load a track first")?;
        let rate = track.samples.sample_rate();
        let length = boundary_frame(track, end)
            .checked_sub(frame_at(start, rate))
            .ok_or("No playable boundary.")?;
        let increment = u64::from(
            deck.speed
                .ok_or("Missing deck playback rate")?
                .output_rate()
                .get(),
        );
        let frames = (length as u64 * u64::from(self.output_rate)).div_ceil(increment);
        first
            .checked_add(frames)
            .ok_or_else(|| "No playable boundary.".into())
    }

    pub(crate) fn schedule_boundary(
        &self,
        id: DeckId,
        end: Duration,
        action: Action,
        stems: u32,
        existing_frame: Option<u64>,
    ) -> Result<(Ticket, u64), String> {
        if self.output_failed() {
            return Err("Audio output unavailable".into());
        }
        let deck = self.decks[id.index()].borrow();
        let track = deck.track.as_ref().ok_or("Load a track first")?;
        let render = deck.render.as_ref().ok_or("Missing renderer")?;
        if !deck.playing()
            || deck.nudge != 0
            || deck.sync_factor != 1.
            || render.scratching()
            || render.censoring()
            || render.active_pad_token() != 0
            || render.trigger_pending()
            || render.pending_beat_start()
        {
            return Err("Wait for a steady playing deck without other triggers.".into());
        }
        if stems != 0 && !render.stems.active() {
            return Err("Enable the stem mixer first.".into());
        }
        let rate = track.samples.sample_rate();
        let frames = track.samples.frames();
        let loop_now = deck.loop_region.filter(|_| deck.loop_active);
        let at = loop_now.map_or_else(|| boundary_frame(track, end), |region| region.end);
        if at == 0 || at > frames {
            return Err("No playable boundary.".into());
        }
        let (target, region) = match action {
            Action::Jump(to) => (frame_at(to, rate), None),
            Action::Loop(start, stop) => {
                let to = frame_at(start, rate);
                let out = if stop == track.duration() {
                    frames
                } else {
                    frame_at(stop, rate)
                };
                (to, Some(FrameLoop::new(to, out, frames)?))
            }
            Action::Stems => (0, loop_now),
            Action::Transport {
                play_other: false, ..
            } => (0, None),
            Action::Transport {
                play_other: true, ..
            }
            | Action::AutoCut => {
                let receiver = self.decks[1 - id.index()].borrow();
                let other = receiver
                    .render
                    .as_ref()
                    .ok_or("Load the other deck first.")?;
                let target = receiver
                    .track
                    .as_ref()
                    .ok_or("Load the other deck first.")?;
                if receiver.playing()
                    || other.scratching()
                    || other.censoring()
                    || other.pending_beat_start()
                    || other.trigger_pending()
                    || other.position() >= target.duration()
                {
                    return Err("Cue and pause the other deck first.".into());
                }
                (0, None)
            }
        };
        if target >= frames {
            return Err("Target is outside the track.".into());
        }
        let increment = u64::from(
            deck.speed
                .ok_or("Missing deck playback rate")?
                .output_rate()
                .get(),
        );
        let units = u64::from(self.output_rate);
        // A replacement or chained action has an exact render-clock anchor.
        let frame = if let Some(frame) = existing_frame {
            frame
        } else {
            let stamp = (0..3)
                .find_map(|_| render.rendered_stamp())
                .ok_or("Wait for a steady playing deck without other triggers.")?;
            let remaining = (at as u64 * units)
                .checked_sub(stamp.phase_units)
                .ok_or("The boundary has already passed.")?;
            stamp
                .output_frame
                .saturating_add(remaining.div_ceil(increment))
        };
        let guard = if matches!(action, Action::AutoCut) {
            0
        } else {
            units / 200
        };
        if frame <= self.rendered_frames().saturating_add(guard) {
            return Err("Too late to arm this boundary.".into());
        }
        let transport = match action {
            Action::Transport { pause, play_other } => Some((pause, play_other, false)),
            Action::AutoCut => Some((true, true, true)),
            _ => None,
        };
        let ticket = if let Some((pause, play_other, cut)) = transport {
            Ticket::Transport(
                render
                    .schedule_transport(frame, pause, play_other, cut)
                    .ok_or("A transport change is already pending.")?,
            )
        } else {
            let boundary = Boundary {
                frame,
                region,
                stems,
                jump: !matches!(action, Action::Stems),
            };
            let serial = render.schedule_action(at, target, true, boundary);
            Ticket::Position(PendingSectionJump {
                render: Arc::clone(render),
                serial,
            })
        };
        Ok((ticket, frame))
    }

    pub(crate) fn accept_boundary(&self, id: DeckId, ticket: &Ticket) -> bool {
        match ticket {
            Ticket::Position(t) => {
                let mut deck = self.decks[id.index()].borrow_mut();
                if !deck
                    .render
                    .as_ref()
                    .is_some_and(|r| Arc::ptr_eq(r, &t.render))
                {
                    return false;
                }
                if let Some(region) = t.render.commit_boundary(t.serial) {
                    deck.loop_active = region.is_some();
                    if let Some(region) = region {
                        deck.loop_in = Some(region.start);
                        deck.loop_region = Some(region);
                    }
                    return true;
                }
                false
            }
            Ticket::Transport(transport) => {
                for deck in &self.decks {
                    if let Some(render) = &deck.borrow().render {
                        render.materialize_transport();
                    }
                }
                transport.finish_cut();
                true
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ts12_cut_switches_program_on_the_exact_frame_and_preserves_pre_fader_cue() {
        let a = crate::test_support::wav_file(8192, 4800);
        let b = crate::test_support::wav_file(16384, 4800);
        for action in [
            Action::AutoCut,
            Action::Transport {
                pause: true,
                play_other: true,
            },
        ] {
            let (mixer, mut out) = rodio::mixer::mixer(4, 48000);
            let engine = DualDeckEngine::from_mixer(mixer, 4, 48000);
            engine.load_a(a.path()).unwrap();
            engine.load_b(b.path()).unwrap();
            engine.set_levels(MixerLevels {
                crossfader: 0.,
                channel_a: 1.,
                channel_b: 0.25,
            });
            engine.set_headphone_cue(DeckId::B, true).unwrap();
            engine.play(DeckId::A);
            assert_eq!(out.by_ref().take(4000).count(), 4000);
            let (ticket, at) = engine
                .schedule_boundary(DeckId::A, Duration::from_millis(100), action, 0, None)
                .unwrap();
            assert_eq!(at, 4800);
            let after = if matches!(action, Action::AutoCut) {
                0.125
            } else {
                0.
            };
            let allocations = crate::looping::counted_allocations(|| {
                for frame in 1000..5000 {
                    let samples: [f32; 4] = std::array::from_fn(|_| out.next().unwrap());
                    if frame < 4800 {
                        assert_eq!(&samples[..2], &[0.25, 0.25]);
                    } else {
                        assert_eq!(samples, [after, after, 0.5, 0.5]);
                    }
                }
            });
            assert_eq!(allocations, 0);
            assert_eq!(ticket.status(), SectionJumpStatus::Executed);
            // Navigation can consume B's transport before the next UI poll.
            // The audible endpoint must remain in force in the meantime.
            engine.cancel_scheduled_cue(DeckId::B);
            engine.cancel_scheduled_cue(DeckId::A);
            let frame: [f32; 4] = std::array::from_fn(|_| out.next().unwrap());
            assert_eq!(frame, [after, after, 0.5, 0.5]);
            if matches!(action, Action::AutoCut) {
                assert_eq!(ticket.status(), SectionJumpStatus::Executed);
                engine.set_levels(MixerLevels {
                    crossfader: 1.,
                    channel_a: 1.,
                    channel_b: 0.25,
                });
                engine.accept_boundary(DeckId::A, &ticket);
                engine.set_levels(MixerLevels {
                    crossfader: 1.,
                    channel_a: 1.,
                    channel_b: 0.5,
                });
                let frame: [f32; 4] = std::array::from_fn(|_| out.next().unwrap());
                assert_eq!(frame, [0.25, 0.25, 0.5, 0.5]);
                engine.set_levels(MixerLevels {
                    crossfader: 0.,
                    channel_a: 1.,
                    channel_b: 0.25,
                });
                let frame: [f32; 4] = std::array::from_fn(|_| out.next().unwrap());
                assert_eq!(frame, [0., 0., 0.5, 0.5]);
            }
        }
    }
}
