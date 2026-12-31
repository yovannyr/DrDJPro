use super::{
    ports::Packet,
    profile::{Binding, Mode, Target, PERFORMANCE_PADS},
};
use crate::{
    mc4000::{self, Command},
    AppWindow,
};
#[derive(Default)]
pub(super) struct Edge {
    pub down: bool,
    pub on: bool,
    last_position: Option<u16>,
    stem_released: bool,
}
fn current(ui: &AppWindow, b: Binding) -> f32 {
    target_value(ui, b.deck, b.target)
}

pub(super) fn target_value(ui: &AppWindow, deck: u8, target: Target) -> f32 {
    let a = deck == 0;
    let choose = |v1: f32, v2: f32| if a { v1 } else { v2 };
    let boolean = |v: bool| if v { 1. } else { 0. };
    let center = |v: f32, low: f32, high: f32| {
        if v < 0. {
            0.5 * (1. - v / low)
        } else {
            0.5 + 0.5 * v / high
        }
    };
    match target {
        Target::Play => boolean(if a {
            ui.get_left_playing()
        } else {
            ui.get_right_playing()
        }),
        Target::FxSlot1 | Target::FxEnable if ui.get_fx_chain_ready() => boolean(if a {
            ui.get_fx_slot1_a()
        } else {
            ui.get_fx_slot1_b()
        }),
        Target::FxSlot2 => boolean(if a {
            ui.get_fx_slot2_a()
        } else {
            ui.get_fx_slot2_b()
        }),
        Target::FxSlot3 => boolean(if a {
            ui.get_fx_slot3_a()
        } else {
            ui.get_fx_slot3_b()
        }),
        Target::FxEnable | Target::FxSlot1 => boolean(if a {
            ui.get_fx_active_a()
        } else {
            ui.get_fx_active_b()
        }),
        Target::Sync => boolean(if a {
            ui.get_left_sync_active() || ui.get_left_sync_preparing()
        } else {
            ui.get_right_sync_active() || ui.get_right_sync_preparing()
        }),
        Target::Keylock => boolean(if a {
            ui.get_left_keylock()
        } else {
            ui.get_right_keylock()
        }),
        Target::Headphones => boolean(if a {
            ui.get_monitor_cue_a()
        } else {
            ui.get_monitor_cue_b()
        }),
        Target::Loop => boolean(if a {
            ui.get_left_loop_active()
        } else {
            ui.get_right_loop_active()
        }),
        Target::Mute => boolean(if a {
            ui.get_mixer_mute_a()
        } else {
            ui.get_mixer_mute_b()
        }),
        Target::Solo => boolean(if a {
            ui.get_mixer_solo_a()
        } else {
            ui.get_mixer_solo_b()
        }),
        Target::Vinyl => boolean(if a {
            ui.get_left_vinyl()
        } else {
            ui.get_right_vinyl()
        }),
        Target::SplitCue => boolean(ui.get_monitor_split()),
        Target::Quantize => boolean(ui.get_quantize_enabled()),
        Target::Master => ui.get_mixer_master(),
        Target::SamplerLevel => ui.get_sampler_gain() / 100.,
        Target::FxKnob1 => choose(ui.get_fx_wet_a(), ui.get_fx_wet_b()) / 100.,
        Target::FxKnob2 => choose(ui.get_fx_feedback_a(), ui.get_fx_feedback_b()) / 85.,
        Target::FxKnob3 => (choose(ui.get_fx_time_a(), ui.get_fx_time_b()) - 20.) / 980.,
        Target::Fader => choose(ui.get_channel_a(), ui.get_channel_b()),
        Target::Crossfader => ui.get_crossfader(),
        Target::Pitch => {
            let v = choose(ui.get_left_pitch_percent(), ui.get_right_pitch_percent());
            let lo = choose(ui.get_left_pitch_min(), ui.get_right_pitch_min());
            let hi = choose(ui.get_left_pitch_max(), ui.get_right_pitch_max());
            center(v, lo, hi)
        }
        Target::MonitorGain => ui.get_monitor_gain() / 100.,
        Target::MonitorMix => ui.get_monitor_mix() / 100.,
        Target::Filter => center(choose(ui.get_eq_filter_a(), ui.get_eq_filter_b()), -1., 1.),
        Target::ChannelGain => center(choose(ui.get_eq_trim_a(), ui.get_eq_trim_b()), -12., 12.),
        Target::EqHigh => center(choose(ui.get_eq_high_a(), ui.get_eq_high_b()), -24., 12.),
        Target::EqMid => center(choose(ui.get_eq_mid_a(), ui.get_eq_mid_b()), -24., 12.),
        Target::EqLow => center(choose(ui.get_eq_low_a(), ui.get_eq_low_b()), -24., 12.),
        _ => 0.,
    }
}
pub(super) fn held_target(target: Target) -> bool {
    target.performance_control()
        || matches!(
            target,
            Target::Cue
                | Target::HotCue1
                | Target::HotCue2
                | Target::HotCue3
                | Target::HotCue4
                | Target::HotCue5
                | Target::HotCue6
                | Target::HotCue7
                | Target::HotCue8
                | Target::Shift
                | Target::FxTap
                | Target::PlatterTouch
                | Target::Censor
                | Target::PitchBendDown
                | Target::PitchBendUp
                | Target::SeekBack
                | Target::SeekForward
                | Target::PadMode
                | Target::Sampler1
                | Target::Sampler2
                | Target::Sampler3
                | Target::Sampler4
                | Target::Sampler5
                | Target::Sampler6
                | Target::Sampler7
                | Target::Sampler8
        )
}

fn relative_delta(p: Packet) -> i32 {
    let raw = i32::from(if p.max == 16383 {
        p.value >> 7
    } else {
        p.value
    });
    match raw {
        1..=63 => raw,
        65..=127 => raw - 128,
        _ => 0,
    }
}

// Absolute encoders wrap at the end of one rotation. A first observation
// establishes position only, including after a reconnect or mapping change.
fn encoder_step(b: Binding, p: Packet, edge: &mut Edge, down: bool) -> i8 {
    let delta = match b.mode {
        Mode::Relative => relative_delta(p),
        Mode::Absolute => {
            let Some(last) = edge.last_position.replace(p.value) else {
                return 0;
            };
            let span = i32::from(p.max) + 1;
            let raw = i32::from(p.value) - i32::from(last);
            (raw + span / 2).rem_euclid(span) - span / 2
        }
        Mode::Momentary | Mode::Toggle => i32::from(down && !edge.down),
    };
    let magnitude = delta.unsigned_abs().min(63) as f32;
    let steps = (b.curve.apply(magnitude / 63.) * 63.)
        .round()
        .clamp(1., 63.);
    delta.signum() as i8 * steps as i8
}

pub(super) type Holds = std::collections::BTreeMap<(Target, u8), usize>;
pub(super) fn apply(ui: &AppWindow, b: Binding, p: Packet, edge: &mut Edge, holds: &mut Holds) {
    let v = f32::from(p.value) / f32::from(p.max);
    let down = if p.key.status >> 4 == 9 {
        p.value > 0
    } else {
        v >= 0.5
    };
    if let Some(command) = b.target.stem_command() {
        // A newly connected device may report a held button. Re-arm only
        // after an observed release, including after overflow and relearn.
        if !down {
            edge.stem_released = true;
        } else if std::mem::take(&mut edge.stem_released) {
            use slint::ComponentHandle;
            ui.global::<crate::StemDialog>()
                .invoke_deck_action(i32::from(b.deck), command);
        }
        return;
    }
    if matches!(b.target, Target::Jog | Target::Browse) {
        let steps = encoder_step(b, p, edge, down);
        edge.down = down;
        if steps != 0 {
            let cmd = if b.target == Target::Jog {
                Command::Jog(usize::from(b.deck), steps)
            } else {
                Command::Browse(i32::from(steps))
            };
            mc4000::apply(ui, cmd);
        }
        return;
    }
    let old = edge.down;
    edge.down = down;
    let value = match b.mode {
        Mode::Toggle => {
            if !down || old {
                return;
            }
            if held_target(b.target) {
                if edge.on {
                    0.
                } else {
                    1.
                }
            } else if current(ui, b) >= 0.5 {
                0.
            } else {
                1.
            }
        }
        Mode::Momentary => {
            if old == down {
                return;
            }
            if down {
                1.
            } else {
                0.
            }
        }
        Mode::Absolute => b.curve.apply(v),
        Mode::Relative => {
            let delta = relative_delta(p);
            if delta == 0 {
                return;
            }
            if matches!(
                b.target,
                Target::Fader
                    | Target::Master
                    | Target::SamplerLevel
                    | Target::FxKnob1
                    | Target::FxKnob2
                    | Target::FxKnob3
                    | Target::Crossfader
                    | Target::Pitch
                    | Target::MonitorGain
                    | Target::MonitorMix
                    | Target::Filter
                    | Target::EqHigh
                    | Target::EqMid
                    | Target::EqLow
                    | Target::ChannelGain
            ) {
                (current(ui, b)
                    + b.curve.apply(delta.unsigned_abs() as f32 / 63.)
                        * delta.signum() as f32
                        * 0.25)
                    .clamp(0., 1.)
            } else if delta > 0 {
                1.
            } else {
                0.
            }
        }
    };
    let previous = edge.on;
    edge.on = value >= 0.5;
    let d = usize::from(b.deck);
    let on = edge.on;
    let byte = (value * 127.).round() as u8;
    if matches!(
        b.target,
        Target::PhaseSync
            | Target::FxTimeDown
            | Target::FxTimeUp
            | Target::FourBarLoop
            | Target::MatchTempo
            | Target::LoopIn
            | Target::LoopOut
            | Target::LoopHalf
            | Target::LoopDouble
            | Target::Reloop
            | Target::ResetPitch
            | Target::PitchRange
            | Target::BrowseNext
            | Target::BrowsePrevious
    ) {
        if on && !previous {
            match (b.target, d) {
                (Target::FxTimeDown, _) => mc4000::apply(ui, Command::FxTimeStep(d, -1)),
                (Target::FxTimeUp, _) => mc4000::apply(ui, Command::FxTimeStep(d, 1)),
                (Target::FourBarLoop, _) => mc4000::apply(ui, Command::Loop(d, 63)),
                (Target::PhaseSync, 0) => ui.invoke_phase_sync_left(),
                (Target::PhaseSync, _) => ui.invoke_phase_sync_right(),
                (Target::MatchTempo, 0) => ui.invoke_match_tempo_left(),
                (Target::MatchTempo, _) => ui.invoke_match_tempo_right(),
                (Target::LoopIn, 0) => ui.invoke_loop_in_left(),
                (Target::LoopIn, _) => ui.invoke_loop_in_right(),
                (Target::LoopOut, 0) => ui.invoke_loop_out_left(),
                (Target::LoopOut, _) => ui.invoke_loop_out_right(),
                (Target::LoopHalf, 0) => ui.invoke_half_loop_left(),
                (Target::LoopHalf, _) => ui.invoke_half_loop_right(),
                (Target::LoopDouble, 0) => ui.invoke_double_loop_left(),
                (Target::LoopDouble, _) => ui.invoke_double_loop_right(),
                (Target::Reloop, 0) => ui.invoke_reloop_left(),
                (Target::Reloop, _) => ui.invoke_reloop_right(),
                (Target::ResetPitch, 0) => ui.invoke_reset_pitch_left(),
                (Target::ResetPitch, _) => ui.invoke_reset_pitch_right(),
                (Target::PitchRange, _) => mc4000::apply(ui, Command::PitchRange(d)),
                (Target::BrowseNext, _) => mc4000::apply(ui, Command::Browse(1)),
                (Target::BrowsePrevious, _) => mc4000::apply(ui, Command::Browse(-1)),
                _ => {}
            }
        }
        if matches!(b.mode, Mode::Toggle | Mode::Relative) {
            edge.on = false;
        }
        return;
    }
    let cmd = match b.target {
        Target::Play if (current(ui, b) >= 0.5) != on => Command::Toggle(d),
        Target::Sync if (current(ui, b) >= 0.5) != on => Command::Sync(d, on),
        Target::Keylock if (current(ui, b) >= 0.5) != on => Command::Keylock(d),
        Target::Headphones if (current(ui, b) >= 0.5) != on => Command::HeadphoneCue(d),
        Target::Loop if (current(ui, b) >= 0.5) != on => Command::Loop(d, 50),
        Target::TrackStart if on && !previous => Command::TrackStart(d),
        Target::Load if on && !previous => Command::Load(d),
        Target::Stutter if on && !previous => Command::Stutter(d),
        Target::Fader => Command::Fader(d, byte),
        Target::Master => {
            ui.set_mixer_master(value);
            ui.invoke_mixer_changed();
            return;
        }
        Target::Mute | Target::Solo => {
            match (b.target, d) {
                (Target::Mute, 0) => ui.set_mixer_mute_a(on),
                (Target::Mute, _) => ui.set_mixer_mute_b(on),
                (_, 0) => ui.set_mixer_solo_a(on),
                _ => ui.set_mixer_solo_b(on),
            }
            ui.invoke_mixer_changed();
            return;
        }
        Target::Quantize => {
            if ui.get_quantize_preferences_ready() {
                ui.set_quantize_enabled(on);
            }
            return;
        }
        Target::Vinyl if (current(ui, b) >= 0.5) != on => Command::Vinyl(d),
        Target::SplitCue => Command::SplitCue(on),
        Target::SamplerLevel if ui.get_sampler_ready() => Command::SamplerLevel(byte),
        Target::FxKnob1 => Command::FxKnob(d, 0, byte),
        Target::FxKnob2 => Command::FxKnob(d, 1, byte),
        Target::FxKnob3 => Command::FxKnob(d, 2, byte),
        Target::FxSlot1 if (current(ui, b) >= 0.5) != on => Command::FxToggle(d),
        Target::FxSlot2 if (current(ui, b) >= 0.5) != on => Command::FxSlot(d, 1, 0, 0),
        Target::FxSlot3 if (current(ui, b) >= 0.5) != on => Command::FxSlot(d, 2, 0, 0),
        Target::FxEnable if (current(ui, b) >= 0.5) != on => Command::FxToggle(d),
        Target::Crossfader => Command::Crossfader(byte),
        Target::Pitch => Command::PitchFader(d, (value * 16383.).round() as u16),
        Target::MonitorGain => Command::Monitor(0, byte),
        Target::MonitorMix => Command::Monitor(1, byte),
        Target::Filter => Command::EqKnob(d, 4, byte),
        Target::ChannelGain => Command::EqKnob(d, 0, byte),
        Target::EqHigh => Command::EqKnob(d, 1, byte),
        Target::EqMid => Command::EqKnob(d, 2, byte),
        Target::EqLow => Command::EqKnob(d, 3, byte),
        target if held_target(target) && previous != on => {
            let velocity = if on && p.key.status >> 4 == 9 {
                (b.curve.apply(v) * 127.).round().clamp(1., 127.) as u8
            } else {
                127
            };
            hold_with_velocity(ui, b, on, holds, velocity);
            return;
        }
        _ => return,
    };
    mc4000::apply(ui, cmd);
    if matches!(b.mode, Mode::Toggle | Mode::Relative)
        && matches!(
            b.target,
            Target::TrackStart | Target::Load | Target::Stutter
        )
    {
        edge.on = false;
    }
}
pub(super) fn hold(ui: &AppWindow, b: Binding, on: bool, holds: &mut Holds) {
    hold_with_velocity(ui, b, on, holds, 127);
}

fn hold_with_velocity(ui: &AppWindow, b: Binding, on: bool, holds: &mut Holds, velocity: u8) {
    use Target::*;
    let d = usize::from(b.deck);
    let key = (
        b.target,
        if matches!(
            b.target,
            Shift
                | Sampler1
                | Sampler2
                | Sampler3
                | Sampler4
                | Sampler5
                | Sampler6
                | Sampler7
                | Sampler8
        ) {
            0
        } else {
            b.deck
        },
    );
    if on {
        let count = holds.entry(key).or_default();
        *count += 1;
        if *count > 1 {
            return;
        }
    } else {
        let Some(count) = holds.get_mut(&key) else {
            return;
        };
        *count -= 1;
        if *count > 0 {
            return;
        }
        holds.remove(&key);
    }
    if let Some(slot) = PERFORMANCE_PADS
        .iter()
        .position(|target| *target == b.target)
    {
        ui.invoke_mapped_performance_pad(
            i32::from(b.deck),
            slot as i32,
            on,
            if on { i32::from(velocity) } else { 0 },
        );
        return;
    }
    let c = match b.target {
        NextPerformanceMode => {
            if on {
                ui.invoke_next_performance_mode(i32::from(b.deck));
            }
            return;
        }
        Cue => Command::Cue(d, on),
        Shift => Command::Shift(on),
        PlatterTouch => Command::PlatterTouch(d, on),
        Censor => Command::Censor(d, on),
        FxTap => Command::FxTap(d, on),
        PadMode => Command::PadMode(d, on),
        PitchBendDown => Command::PitchBend(d, -1, on),
        PitchBendUp => Command::PitchBend(d, 1, on),
        SeekBack => Command::SeekHold(d, -1, on),
        SeekForward => Command::SeekHold(d, 1, on),
        HotCue1 | HotCue2 | HotCue3 | HotCue4 => {
            let slot = match b.target {
                HotCue1 => 0,
                HotCue2 => 1,
                HotCue3 => 2,
                _ => 3,
            };
            if on && velocity < 127 {
                Command::DeckPadVelocity(d, slot, velocity)
            } else {
                Command::HotCue(d, slot, on, false)
            }
        }
        HotCue5 | HotCue6 | HotCue7 | HotCue8 => {
            // The four dual-mode pads use the hardware router above. Further
            // cues go directly to the deck's eight-slot hold interface.
            let slot = match b.target {
                HotCue5 => 4,
                HotCue6 => 5,
                HotCue7 => 6,
                _ => 7,
            };
            if d == 0 {
                ui.invoke_hold_hot_cue_left(slot, on, 16);
            } else {
                ui.invoke_hold_hot_cue_right(slot, on, 16);
            }
            return;
        }
        Sampler1 | Sampler2 | Sampler3 | Sampler4 | Sampler5 | Sampler6 | Sampler7 | Sampler8 => {
            let slot = match b.target {
                Sampler1 => 0,
                Sampler2 => 1,
                Sampler3 => 2,
                Sampler4 => 3,
                Sampler5 => 4,
                Sampler6 => 5,
                Sampler7 => 6,
                _ => 7,
            };
            if on && velocity < 127 {
                Command::SamplerVelocity(slot, velocity)
            } else {
                Command::Sampler(slot, on)
            }
        }
        _ => return,
    };
    mc4000::apply_mapped(ui, c);
}
