//! Additional C/D mixer channels. PCM is installed on demand and shares the A/B output clock.
use super::mixer_routing::{Assignment, Strip};
use super::*;
use crate::beatgrid::BeatGrid;

type Voice = DeckOutput<
    crate::cue_bus::CueSend<crate::peak_meter::Metered<crate::mixer_dsp::EqSource<DeckRenderer>>>,
>;
pub(super) type Output = deck_input::Output<Voice>;

#[derive(Debug, Copy, Clone, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Channel {
    pub strip: Strip,
    pub volume: f32,
    pub eq: [f64; 5],
}
impl Default for Channel {
    fn default() -> Self {
        Self {
            strip: Strip::new(Assignment::Center),
            volume: 1.,
            eq: [0.; 5],
        }
    }
}
impl Channel {
    pub fn valid(self) -> bool {
        (0.0..=1.0).contains(&self.volume)
            && super::mixer_routing::Session::eq_settings(self.eq).valid()
    }
}
/// Pad commands are resolved on the control thread, before publishing renderer state.
pub(crate) enum PadAction<'a> {
    Cue(Duration),
    Jump {
        grid: &'a BeatGrid,
        beats: i32,
    },
    ToggleLoop(Duration, Duration),
    Hold {
        grid: &'a BeatGrid,
        slot: usize,
        slice: bool,
    },
    Release {
        slot: usize,
        slice: bool,
    },
}

struct Track {
    pcm: PreparedTrack,
    render: Arc<RenderControl>,
    meter: Arc<crate::peak_meter::ChannelMeter>,
    playing: bool,
    saved: Option<(Duration, Duration, FrameLoop)>,
    pending_loop: Option<(usize, Duration)>,
}

impl Track {
    fn toggle_loop(&mut self, start: Duration, end: Duration) -> Result<(), String> {
        let rate = self.pcm.samples.sample_rate();
        if self.saved.is_some_and(|(a, b, _)| (a, b) == (start, end)) {
            self.render.publish(rate, self.playing, None, None);
            self.saved = None;
            return Ok(());
        }
        let region = self.loop_region(start, end)?;
        let seek = SeekFrame {
            time: frame_time(region.start, rate),
            frame: region.start,
        };
        self.render
            .publish(rate, self.playing, Some(region), Some(seek));
        self.saved = Some((start, end, region));
        Ok(())
    }

    fn loop_region(&self, start: Duration, end: Duration) -> Result<FrameLoop, String> {
        let rate = self.pcm.samples.sample_rate();
        let duration = self.pcm.duration();
        if start >= end || end > duration {
            return Err("Saved loop is outside the loaded track".into());
        }
        let frames = self.pcm.samples.frames();
        let first = frame_at(start, rate);
        let last = if end == duration {
            frames
        } else {
            frame_at(end, rate)
        };
        FrameLoop::new(first, last, frames)
    }

    fn pad_seek(&mut self, time: Duration) {
        let rate = self.pcm.samples.sample_rate();
        let end = self.pcm.duration();
        let frame = if time == end {
            self.pcm.samples.frames()
        } else {
            frame_at(time, rate)
        };
        let seek = SeekFrame {
            time: frame_time(frame, rate).min(end),
            frame,
        };
        self.saved = None;
        self.render.publish(rate, self.playing, None, Some(seek));
    }
}
pub(super) struct ExtraDecks {
    pub mode: Cell<bool>,
    pub settings: Cell<[Channel; 2]>,
    pub mix: [Arc<crate::cue_bus::DeckMixControl>; 2],
    eq: [Arc<crate::mixer_dsp::EqControl>; 2],
    clip_latches: [Arc<crate::peak_meter::ClipLatch>; 2],
    inputs: [deck_input::Input<Voice>; 2],
    tracks: [RefCell<Option<Track>>; 2],
}

impl ExtraDecks {
    pub(super) fn new(channels: u16, rate: u32) -> (Self, [Output; 2]) {
        let (a, out_a) = deck_input::channel(channels, rate);
        let (b, out_b) = deck_input::channel(channels, rate);
        (
            Self {
                mode: Cell::new(false),
                settings: Cell::new([Channel::default(); 2]),
                mix: std::array::from_fn(|_| crate::cue_bus::DeckMixControl::new()),
                eq: std::array::from_fn(|_| crate::mixer_dsp::EqControl::new(rate)),
                clip_latches: std::array::from_fn(|_| {
                    Arc::new(crate::peak_meter::ClipLatch::default())
                }),
                inputs: [a, b],
                tracks: Default::default(),
            },
            [out_a, out_b],
        )
    }
    pub(super) fn collect(&self) {
        for input in &self.inputs {
            input.collect();
        }
    }
}
impl DualDeckEngine {
    pub(crate) fn set_extra_mode(&self, enabled: bool) {
        if self.extra.mode.replace(enabled) == enabled {
            return;
        }
        if !enabled {
            for i in 0..2 {
                self.cancel_extra_loop_capture(i);
                let _ = self.extra_play(i, false);
                let _ = self.extra_cue(i, false);
            }
        }
        self.set_levels(self.levels.get());
    }
    pub(crate) fn extra_settings(&self) -> [Channel; 2] {
        self.extra.settings.get()
    }
    pub(crate) fn set_extra_settings(&self, channels: [Channel; 2]) {
        if !channels.iter().all(|c| c.valid()) {
            return;
        }
        let before = self.extra.settings.replace(channels);
        for (i, c) in channels.into_iter().enumerate() {
            if before[i].eq != c.eq {
                self.extra.eq[i].publish(super::mixer_routing::Session::eq_settings(c.eq));
            }
        }
        self.publish_mixer_gains(before.iter().zip(channels).all(|(a, b)| a.strip == b.strip));
    }

    /// Like A/B, a pre-fader overload stays visible until explicitly cleared.
    pub(crate) fn extra_clipped(&self, i: usize) -> bool {
        self.extra
            .clip_latches
            .get(i)
            .is_some_and(|clip| clip.active())
    }

    pub(crate) fn clear_extra_clip(&self, i: usize) {
        if let Some(clip) = self.extra.clip_latches.get(i) {
            clip.clear();
        }
    }
    pub(crate) fn extra_install(
        &self,
        i: usize,
        pcm: PreparedTrack,
        position: Duration,
    ) -> Result<(), String> {
        let state = self.extra.tracks.get(i).ok_or("Unknown mixer channel")?;
        if self.extra_playing(i) {
            return Err("Pause the deck before replacing its track".into());
        }
        if pcm.samples.channels() > 2 {
            return Err("C/D mixer tracks require mono or stereo audio".into());
        }
        let rate = pcm.samples.sample_rate();
        let frames = pcm.samples.frames();
        let render = RenderControl::new_with_history(
            rate,
            false,
            None,
            SeekFrame {
                time: position,
                frame: frame_at(position, rate).min(frames),
            },
            RenderFormat {
                source_rate: rate,
                output_rate: self.output_rate,
                frames,
            },
            None,
        );
        let renderer = DeckRenderer::new(
            pcm.samples.clone(),
            render.clone(),
            self.output_channels,
            self.output_rate,
        )
        .with_clock(self.render_clock.clone());
        let meter = crate::peak_meter::ChannelMeter::new(Arc::clone(&self.extra.clip_latches[i]));
        let source = crate::cue_bus::CueSend::new(
            crate::peak_meter::Metered::new(
                crate::mixer_dsp::EqSource::new(renderer, self.extra.eq[i].clone()),
                meter.clone(),
            ),
            self.extra.mix[i].clone(),
        );
        self.extra.inputs[i].replace(Some(DeckOutput {
            source,
            render: render.clone(),
            enabled_frame: false,
            muted_seek_frame: false,
            channel: 0,
            channels: self.output_channels,
            sample_rate: self.output_rate,
            _retirement: SourceRetirement(Default::default()),
        }));
        *state.borrow_mut() = Some(Track {
            pcm,
            render,
            meter,
            playing: false,
            saved: None,
            pending_loop: None,
        });
        Ok(())
    }
    pub(crate) fn extra_playing(&self, i: usize) -> bool {
        self.extra.tracks.get(i).is_some_and(|s| {
            s.borrow()
                .as_ref()
                .is_some_and(|t| t.playing && t.render.position() < t.pcm.duration())
        })
    }
    pub(crate) fn extra_play(&self, i: usize, play: bool) -> Result<(), String> {
        if play && self.output_failed() {
            return Err("Audio output failed".into());
        }
        if play && !self.extra.mode.get() {
            return Err("Switch to four-deck mode first".into());
        }
        let mut state = self
            .extra
            .tracks
            .get(i)
            .ok_or("Unknown mixer channel")?
            .borrow_mut();
        let t = state.as_mut().ok_or("Load a track first")?;
        let seek = (play && t.render.position() >= t.pcm.duration()).then_some(SeekFrame {
            time: Duration::ZERO,
            frame: 0,
        });
        t.render.publish(
            t.pcm.samples.sample_rate(),
            play,
            t.saved.map(|s| s.2),
            seek,
        );
        t.render.output_enabled.store(play, Ordering::Release);
        t.playing = play;
        Ok(())
    }
    pub(crate) fn pending_extra_loop(&self, i: usize) -> Option<usize> {
        let state = self.extra.tracks.get(i)?.borrow();
        state.as_ref()?.pending_loop.map(|(slot, _)| slot)
    }

    pub(crate) fn cancel_extra_loop_capture(&self, i: usize) {
        if let Some(state) = self.extra.tracks.get(i) {
            if let Some(track) = state.borrow_mut().as_mut() {
                track.pending_loop = None;
            }
        }
    }

    /// Capture In and Out from the loaded deck without changing transport.
    /// Keep In on failure so a later tap can supply a valid Out.
    pub(crate) fn capture_extra_loop(
        &self,
        i: usize,
        slot: usize,
    ) -> Result<Option<(Duration, Duration)>, String> {
        let mut state = self
            .extra
            .tracks
            .get(i)
            .ok_or("Unknown mixer channel")?
            .borrow_mut();
        let track = state.as_mut().ok_or("Load a track first")?;
        let position = track.render.position().min(track.pcm.duration());
        if let Some((_, start)) = track.pending_loop.filter(|(pad, _)| *pad == slot) {
            track.loop_region(start, position)?;
            return Ok(Some((start, position)));
        }
        if position >= track.pcm.duration() {
            return Err("Set Loop In before the end of the track".into());
        }
        track.pending_loop = Some((slot, position));
        Ok(None)
    }

    /// Active held-pad token and original saved times for the C/D pad indicators.
    pub(crate) fn extra_pad_state(&self, index: usize) -> (usize, Option<(Duration, Duration)>) {
        self.extra
            .tracks
            .get(index)
            .and_then(|state| {
                let state = state.borrow();
                let t = state.as_ref()?;
                Some((
                    t.render.active_pad_token(),
                    t.saved.map(|(start, end, _)| (start, end)),
                ))
            })
            .unwrap_or_default()
    }

    pub(crate) fn extra_pad_action(
        &self,
        index: usize,
        action: PadAction<'_>,
    ) -> Result<(), String> {
        let mut state = self
            .extra
            .tracks
            .get(index)
            .ok_or("Unknown mixer channel")?
            .borrow_mut();
        let t = state.as_mut().ok_or("Load a track first")?;
        if !self.extra.mode.get() && !matches!(&action, PadAction::Release { .. }) {
            return Err("Switch to four-deck mode first".into());
        }
        let position = t.render.position();
        let duration = t.pcm.duration();
        // A seek from a finished track must not revive playback on its own.
        if position >= duration && t.playing {
            t.playing = false;
            t.render.output_enabled.store(false, Ordering::Release);
        }
        match action {
            PadAction::Cue(time) => {
                if time >= duration {
                    return Err("Saved cue is outside the loaded track; delete and reset it".into());
                }
                t.pad_seek(time);
            }
            PadAction::Jump { grid, beats } => {
                if t.saved.is_some() {
                    return Err("Release the loop, scratch or censor before jumping".into());
                }
                t.pad_seek(grid.pad_jump(position, duration, beats));
            }
            PadAction::ToggleLoop(start, end) => t.toggle_loop(start, end)?,
            PadAction::Hold { grid, slot, slice } => {
                if !t.playing || t.saved.is_some() {
                    return Err("Play the deck and release other transport effects first".into());
                }
                let region = grid.pad_region(
                    position,
                    t.pcm.samples.sample_rate(),
                    t.pcm.samples.frames(),
                    slot,
                    slice,
                )?;
                t.render
                    .held_pad(slot + if slice { 9 } else { 1 }, Some(region));
            }
            PadAction::Release { slot, slice } => {
                t.render.held_pad(slot + if slice { 9 } else { 1 }, None);
            }
        }
        Ok(())
    }
    pub(crate) fn mixer_track_identity(&self, slot: usize) -> Option<Arc<Path>> {
        if slot < 2 {
            return self.decks[slot]
                .borrow()
                .track
                .as_ref()
                .map(|t| t.path.clone());
        }
        self.extra
            .tracks
            .get(slot - 2)?
            .borrow()
            .as_ref()
            .map(|t| t.pcm.path.clone())
    }
    pub(crate) fn extra_waveform_source(&self, i: usize) -> Option<(Arc<Vec<f32>>, usize, u32)> {
        let state = self.extra.tracks.get(i)?.try_borrow().ok()?;
        let pcm = &state.as_ref()?.pcm.samples;
        Some((
            pcm.shared_samples(),
            usize::from(pcm.channels()),
            pcm.sample_rate(),
        ))
    }

    pub(crate) fn extra_overview(&self, i: usize) -> Option<(Arc<[f32]>, Option<f64>, String)> {
        let state = self.extra.tracks.get(i)?.borrow();
        let track = &state.as_ref()?.pcm;
        Some((
            track.overview.clone(),
            track.tempo.map(|tempo| tempo.bpm),
            track.title.clone(),
        ))
    }
    pub(crate) fn extra_track_path(&self, i: usize) -> Option<std::path::PathBuf> {
        self.extra
            .tracks
            .get(i)?
            .borrow()
            .as_ref()
            .map(|track| track.pcm.path.to_path_buf())
    }

    /// C/D play at the prepared source rate. Read existing transport and post-EQ meter state.
    pub(crate) fn extra_mix_measurement(
        &self,
        i: usize,
    ) -> Option<(Option<f64>, Duration, Option<f32>)> {
        let state = self.extra.tracks.get(i)?.borrow();
        let track = state.as_ref()?;
        Some((
            track.pcm.tempo.map(|t| t.bpm),
            track.render.position(),
            track.meter.peak(),
        ))
    }
    pub(crate) fn extra_view(&self, i: usize) -> Option<(String, Duration, Duration, f32)> {
        let state = self.extra.tracks.get(i)?.borrow();
        let t = state.as_ref()?;
        Some((
            t.pcm.title.clone(),
            t.render.position(),
            t.pcm.duration(),
            t.meter.peak().unwrap_or(0.),
        ))
    }
    pub(crate) fn extra_cue(&self, i: usize, enabled: bool) -> Result<(), String> {
        let control = self.extra.mix.get(i).ok_or("Unknown mixer channel")?;
        if enabled && (!self.extra.mode.get() || !self.preview_route_available()) {
            return Err("Choose a separate headphone output for C/D cue".into());
        }
        let active = enabled
            || self.any_stem_cue()
            || self.extra.mix[1 - i].cue()
            || self.cue_enabled.iter().any(Cell::get)
            || self.monitor_settings.get().mix > 0.
            || self.monitor_settings.get().split;
        self.output_routing.set_cue_enabled(active)?;
        for mix in self.mix_controls.iter().chain(&self.extra.mix) {
            mix.set_monitor_mode(active);
        }
        control.set_cue(enabled);
        Ok(())
    }
    pub(crate) fn extra_cued(&self, i: usize) -> bool {
        self.extra.mix.get(i).is_some_and(|c| c.cue())
    }
    pub(super) fn copy_extra(&self, old: &Self) -> Result<(), String> {
        if (0..2).any(|i| old.extra_playing(i)) {
            return Err("Pause all playing decks before changing output".into());
        }
        self.extra.mode.set(old.extra.mode.get());
        self.set_extra_settings(old.extra_settings());
        for (i, track) in old.extra.tracks.iter().enumerate() {
            if let Some(t) = track.borrow().as_ref() {
                self.extra_install(i, t.pcm.clone(), t.render.position())?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn four_decks_share_a_master_and_hidden_solos_release_main_channels() {
        let (mixer, mut output) = rodio::mixer::mixer(2, 48_000);
        let engine = DualDeckEngine::from_mixer(mixer, 2, 48_000);
        let file = crate::test_support::wav_file(24_576, 48_000);
        let track = PreparedTrack::open(file.path()).unwrap();
        engine.set_extra_mode(true);
        for id in [DeckId::A, DeckId::B] {
            engine.try_install(id, track.clone()).unwrap();
            engine.play(id);
        }
        for slot in 0..2 {
            engine
                .extra_install(slot, track.clone(), Duration::ZERO)
                .unwrap();
            engine.extra_play(slot, true).unwrap();
        }
        let samples: Vec<_> = output.by_ref().take(4096).collect();
        assert!(samples.iter().all(|v| v.abs() <= 1.));
        assert!(samples.iter().any(|v| *v > 0.95));
        assert!(engine.extra_playing(0) && engine.extra_playing(1));
        assert!(engine
            .extra_install(0, track.clone(), Duration::ZERO)
            .is_err());
        let mut channels = engine.extra_settings();
        channels[0].strip.solo = true;
        engine.set_extra_settings(channels);
        assert_eq!(engine.routed_gains(), [0., 0., 1., 0.]);
        engine.set_extra_mode(false);
        assert!(!engine.extra_playing(0) && !engine.extra_playing(1));
        assert_eq!(engine.routed_gains(), [0.5, 0.5, 0., 0.]);
        assert!(engine.snapshot(DeckId::A).playing && engine.snapshot(DeckId::B).playing);
    }
}
