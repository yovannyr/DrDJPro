//! Control-plane loading and two Rodio decks. Rodio itself is not lock-free.
pub(crate) mod chord_preview;
pub(crate) mod clip_diagnosis;
pub(crate) use preview_clip::finish as prepared_preview;
pub(crate) mod cue_trim;
mod deck_input;
pub(crate) mod extra_decks;
mod fixed_mix;
mod key_reference;
mod preview_clip;
mod quantized_start;
mod sample_preview;
mod scene_loop;
pub(crate) mod section_actions;
pub(crate) use scene_loop::SceneLoopControl;
pub(crate) mod master_dynamics;
pub(crate) mod master_meter;
mod master_output;
mod master_stages;
mod measured_output;
pub(crate) mod mixer_routing;
pub(crate) mod tempo_preview;
#[cfg(any(feature = "projectm", test))]
mod visualizer;
use crate::beatgrid::BeatGrid;
use crate::deck_render::{DeckRenderer, RenderControl, RenderFormat, SeekFrame};
use crate::looping::{frame_at, frame_time, FrameLoop, PcmSource};
use crate::playback_speed::PlaybackSpeed;
pub(crate) use preview_clip::{PreviewClip, SampleVersion, PREVIEW_DURATION};
pub(crate) use sample_preview::SamplePreviewCache;
#[cfg(any(feature = "projectm", test))]
pub(crate) use visualizer::VisualizerCapture;
/// Maximum resident decoded PCM capacity in the local sample browser cache.
pub(crate) const MAX_SAMPLE_PREVIEW_BYTES: usize = 16 * 1024 * 1024;
use rodio::{mixer::Mixer, Decoder, Source};
use std::{
    cell::{Cell, RefCell},
    error::Error,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeckId {
    A,
    B,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SectionJumpStatus {
    Pending,
    Executed,
    Cancelled,
}

/// Identifies one request on one renderer. The control object owns no track PCM.
#[derive(Clone)]
pub(crate) struct PendingSectionJump {
    render: Arc<RenderControl>,
    serial: u64,
}
impl PendingSectionJump {
    pub(crate) fn status(&self) -> SectionJumpStatus {
        self.render.section_jump_status(self.serial)
    }

    /// The UI thread is the sole command writer. A superseding cue has a different serial.
    pub(crate) fn cancel_if_pending(&self) -> SectionJumpStatus {
        if self.status() == SectionJumpStatus::Pending {
            self.render.cancel_trigger();
        }
        self.status()
    }
}
/// Boundary selected for source-frame loop adjustment on the control plane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoopEdge {
    In,
    Out,
}
impl DeckId {
    fn index(self) -> usize {
        match self {
            Self::A => 0,
            Self::B => 1,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MixerLevels {
    pub crossfader: f32,
    pub channel_a: f32,
    pub channel_b: f32,
}
impl Default for MixerLevels {
    fn default() -> Self {
        Self {
            crossfader: 0.5,
            channel_a: 1.0,
            channel_b: 1.0,
        }
    }
}
impl MixerLevels {
    /// Linear curve. Invalid control input is muted rather than passed to Rodio.
    #[cfg(test)]
    pub fn volumes(self) -> (f32, f32) {
        let [a, b] = mixer_routing::gains(self, mixer_routing::DEFAULT_STRIPS);
        (a, b)
    }
}

#[derive(Clone)]
pub struct PreparedTrack {
    disk_stamp: Option<crate::stem_control::DeckSource>,
    keylock: Option<(f64, Arc<drdj_keylock::PreparedKeylock>)>,
    pub title: String,
    path: Arc<Path>,
    samples: PcmSource,
    overview: Arc<[f32]>,
    detail: Arc<crate::waveform::DetailPeaks>,
    tempo: Option<crate::tempo::TempoEstimate>,
}
impl PreparedTrack {
    /// Decode on a worker, never inside an audio callback. Limit retained PCM to 256 MiB/track.
    pub fn open(path: &Path) -> Result<Self, String> {
        Self::open_cancellable(path, &crate::cancellation::Cancellation::default())
    }
    pub(crate) fn open_cancellable(
        path: &Path,
        cancel: &crate::cancellation::Cancellation,
    ) -> Result<Self, String> {
        Self::open_cancellable_with_limit(path, 64 * 1024 * 1024, cancel, 0.0)
    }
    /// Variant that accepts a BPM hint from the library analysis.
    /// If `bpm_hint > 0` the expensive `tempo::estimate()` call is skipped.
    pub(crate) fn open_cancellable_with_hint(
        path: &Path,
        cancel: &crate::cancellation::Cancellation,
        bpm_hint: f32,
    ) -> Result<Self, String> {
        Self::open_cancellable_with_limit(path, 64 * 1024 * 1024, cancel, bpm_hint)
    }
    #[cfg(test)]
    fn open_with_limit(path: &Path, limit: usize) -> Result<Self, String> {
        Self::open_cancellable_with_limit(
            path,
            limit,
            &crate::cancellation::Cancellation::default(),
            0.0,
        )
    }
    fn open_cancellable_with_limit(
        path: &Path,
        limit: usize,
        cancel: &crate::cancellation::Cancellation,
        bpm_hint: f32,
    ) -> Result<Self, String> {
        // Perform no speculative I/O for unsupported inputs. A failure to
        // fingerprint disables stems for this load, never original playback.
        cancel.check()?;
        let before = crate::stem_control::disk_stamp(path);
        let source = before
            .filter(|_| {
                crate::audio_formats::supported(path) || crate::video_media::demux(path).is_some()
            })
            .and_then(|_| {
                drdjpro_ui_spike::prepared_stems::DecodeSource::capture(path, &|| {
                    cancel.is_cancelled()
                })
                .ok()
            });
        let (canonical, channels, rate, samples) = decode_pcm(path, limit, cancel)?;
        let disk_stamp = before
            .filter(|stamp| Some(*stamp) == crate::stem_control::disk_stamp(&canonical))
            .and_then(|stamp| {
                Some(crate::stem_control::DeckSource {
                    stamp,
                    media_sha256: source?.finish(&canonical).ok()?,
                })
            });
        let overview = crate::waveform::peak_overview(&samples, channels).into();
        cancel.check()?;
        let detail = Arc::new(crate::waveform::DetailPeaks::new(&samples, channels, rate));
        cancel.check()?;
        // Reuse library analysis BPM when available; fall back to real-time estimate only if hint is absent.
        let tempo = if bpm_hint > 0.0 {
            Some(crate::tempo::TempoEstimate {
                bpm: bpm_hint as f64,
            })
        } else {
            crate::tempo::estimate(&samples, channels, rate)
        };
        cancel.check()?;
        Ok(Self {
            disk_stamp,
            keylock: None,
            path: canonical.into(),
            title: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            samples: PcmSource::new(channels, rate, samples),
            overview,
            detail,
            tempo,
        })
    }
    pub fn duration(&self) -> Duration {
        self.samples.total_duration().unwrap_or_default()
    }

    /// Reject package marks outside decoded audio before replacing the paused deck.
    pub(crate) fn validate_source_range(
        &self,
        start: Duration,
        end: Option<Duration>,
    ) -> Result<(), String> {
        let duration = self.duration();
        let end = end.unwrap_or(duration);
        if start >= end || end > duration {
            return Err("Package marks are outside the recording.".into());
        }
        let rate = self.samples.sample_rate();
        let end_frame = if end == duration {
            self.samples.frames()
        } else {
            frame_at(end, rate)
        };
        FrameLoop::new(frame_at(start, rate), end_frame, self.samples.frames()).map(|_| ())
    }
}

/// Worker-only import check: require at least one actual audio sample.
/// A successful tag/container probe by itself does not establish codec support.
pub(crate) fn decodable_start(path: &Path, cancel: &crate::cancellation::Cancellation) -> bool {
    match crate::opus_audio::is_opus(path) {
        Ok(true) => {
            crate::opus_audio::decode_stream_until(path, cancel, |_, _, pcm| Ok(!pcm.is_empty()))
                .is_ok()
        }
        Ok(false) => open_pcm_decoder(path)
            .is_ok_and(|mut decoder| decoder.next().is_some_and(f32::is_finite)),
        Err(_) => false,
    }
}

fn open_pcm_decoder(
    path: &Path,
) -> Result<Decoder<std::io::BufReader<crate::media_input::AudioWindow>>, String> {
    let decode = |window: crate::media_input::AudioWindow| {
        let len = window.len();
        Decoder::builder()
            .with_data(std::io::BufReader::new(window))
            .with_byte_len(len)
            .with_seekable(true)
            .build()
    };
    let source = crate::media_input::AudioWindow::whole(path).map_err(|e| e.to_string())?;
    decode(source)
        .map_err(|e| e.to_string())
        .or_else(|original| {
            let recovered = match crate::media_input::recovery_source(path) {
                Ok(source) => source,
                Err(symphonia::core::errors::Error::Unsupported(
                    "original parser accepted source",
                )) => {
                    return Err(original);
                }
                Err(error) => return Err(error.to_string()),
            };
            decode(recovered).map_err(|e| e.to_string())
        })
}

pub(crate) fn decode_pcm(
    path: &Path,
    limit: usize,
    cancel: &crate::cancellation::Cancellation,
) -> Result<(std::path::PathBuf, u16, u32, Vec<f32>), String> {
    cancel.check()?;
    if crate::video_media::demux(path).is_some() {
        let canonical = std::fs::canonicalize(path).map_err(|e| e.to_string())?;
        let (channels, rate, pcm) = crate::video_media::audio(&canonical, limit, cancel)?;
        return Ok((canonical, channels, rate, pcm));
    }
    if !crate::audio_formats::supported(path) {
        return Err("Select a supported audio file".into());
    }
    let canonical = std::fs::canonicalize(path).map_err(|e| e.to_string())?;
    let (channels, rate, samples) = if crate::opus_audio::is_opus(&canonical)? {
        crate::opus_audio::decode(&canonical, limit, cancel)?
    } else {
        let decoder = open_pcm_decoder(&canonical)?;
        let channels = decoder.channels();
        let rate = decoder.sample_rate();
        if channels == 0 || rate == 0 {
            return Err("Invalid audio format".into());
        }
        let hint = decoder
            .total_duration()
            .and_then(|d| {
                d.as_nanos()
                    .checked_mul(u128::from(rate))?
                    .checked_mul(u128::from(channels))
            })
            .map_or(0, |n| (n / 1_000_000_000).min(limit as u128) as usize);
        let samples = collect_pcm(decoder, hint, limit, cancel)?;
        (channels, rate, samples)
    };
    if samples.is_empty() || samples.len() % usize::from(channels) != 0 {
        return Err("No complete audio frames decoded".into());
    }
    cancel.check()?;
    Ok((canonical, channels, rate, samples))
}
fn collect_pcm(
    samples: impl Iterator<Item = f32>,
    hint: usize,
    limit: usize,
    cancel: &crate::cancellation::Cancellation,
) -> Result<Vec<f32>, String> {
    cancel.check()?;
    // Bound speculative header reservation to8MiB. Unknown/underreported lengths grow fallibly.
    let reserve = hint.min(limit).min(2 * 1024 * 1024);
    let mut data = Vec::new();
    data.try_reserve_exact(reserve)
        .map_err(|e| format!("Cannot reserve PCM memory: {e}"))?;
    for sample in samples {
        if data.len().is_multiple_of(4096) {
            cancel.check()?;
        }
        if data.len() == limit {
            return Err(format!(
                "Decoded audio exceeds the configured limit of {limit} samples"
            ));
        }
        if !sample.is_finite() {
            return Err("Non-finite audio sample".into());
        }
        if data.len() == data.capacity() {
            let next = data.capacity().saturating_mul(2).max(4096).min(limit);
            data.try_reserve_exact(next - data.len())
                .map_err(|e| format!("Cannot grow PCM memory: {e}"))?;
        }
        data.push(sample);
    }
    cancel.check()?;
    Ok(data)
}
struct Deck {
    meter: Option<Arc<crate::peak_meter::ChannelMeter>>,
    source_retired: Option<Arc<AtomicBool>>,
    render: Option<Arc<RenderControl>>,
    track: Option<PreparedTrack>,
    loop_in: Option<usize>,
    loop_region: Option<FrameLoop>,
    loop_active: bool,
    speed: Option<PlaybackSpeed>,
    base_factor: f64,
    // Signed basis points relative to base_factor. GUI/MIDI buttons use ±200.
    nudge: i32,
    sync_factor: f64,
    grid: Option<crate::beatgrid::BeatGrid>,
}
impl Deck {
    /// Analysis is scoped to the current sync request. A newer deck grid invalidates
    /// an older suggestion, even if its rounded tempo happens to be the same.
    fn sync_grid<'a>(&'a self, proposed: Option<&'a BeatGrid>) -> Result<&'a BeatGrid, String> {
        match (self.grid.as_ref(), proposed) {
            (Some(live), Some(expected)) if live != expected => {
                Err("Refresh the phrase suggestions.".into())
            }
            (Some(live), _) => Ok(live),
            (None, Some(grid)) => {
                let track = self
                    .track
                    .as_ref()
                    .ok_or("Load both decks before matching tempo")?;
                grid.validate_duration(track.duration())?;
                Ok(grid)
            }
            (None, None) => Err("Save manual grids on both decks before matching tempo".into()),
        }
    }

    fn empty() -> Self {
        Self {
            meter: None,
            source_retired: None,
            render: None,
            track: None,
            loop_in: None,
            loop_region: None,
            loop_active: false,
            speed: None,
            base_factor: 1.,
            nudge: 0,
            sync_factor: 1.,
            grid: None,
        }
    }
}
struct SourceRetirement(Arc<AtomicBool>);
impl Drop for SourceRetirement {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}
struct RetiredTrack {
    _stems: Option<Arc<crate::stem_control::Control>>,
    _track: PreparedTrack,
    _meter: Option<Arc<crate::peak_meter::ChannelMeter>>,
    released: Arc<AtomicBool>,
}
impl Deck {
    fn actual_speed(&self) -> f64 {
        #[cfg(feature = "dvs-xwax")]
        if let Some(speed) = self
            .render
            .as_ref()
            .and_then(|render| render.external_speed())
        {
            return speed.abs();
        }
        if self.render.as_ref().is_some_and(|r| r.sync_expired()) {
            self.track.as_ref().map_or(1., |track| {
                PlaybackSpeed::bent(self.base_factor, self.nudge, track.samples.sample_rate())
                    .unwrap()
                    .effective_factor()
            })
        } else {
            self.speed.map_or(1., PlaybackSpeed::effective_factor)
        }
    }
    fn playing(&self) -> bool {
        self.track
            .as_ref()
            .zip(self.render.as_ref())
            .is_some_and(|(track, render)| {
                #[cfg(feature = "dvs-xwax")]
                if render.external_expired() {
                    return false;
                }
                !render.is_paused() && render.position() < track.duration()
            })
    }
}
// Gate the full fixed-format deck chain so pausing freezes its meter and EQ as well as its PCM.
// A scratch can open the gate independently of the underlying play/pause intent.
struct DeckOutput<S> {
    source: S,
    render: Arc<RenderControl>,
    enabled_frame: bool,
    muted_seek_frame: bool,
    channel: u16,
    channels: u16,
    sample_rate: u32,
    // Rust drops fields in declaration order: acknowledge only AFTER the source's PCM Arc is gone.
    _retirement: SourceRetirement,
}
type InstalledDeckSource = DeckOutput<
    crate::cue_bus::CueSend<
        crate::source_monitor::Tap<
            crate::peak_meter::Metered<crate::mixer_dsp::EqSource<DeckRenderer>>,
        >,
    >,
>;
impl<S: Source> Iterator for DeckOutput<S> {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        if self.channel == 0 {
            if self.render.stopped.load(Ordering::Acquire) {
                return None;
            }
            self.enabled_frame = self.render.enabled_for_frame();
            self.muted_seek_frame = !self.enabled_frame && self.render.pending_terminal_seek();
        }
        let sample = if self.enabled_frame {
            self.source.next()?
        } else {
            if self.muted_seek_frame {
                // Let the renderer stamp the last channel, but keep EQ tails off master and cue.
                self.source.next()?;
            }
            0.0
        };
        self.channel += 1;
        if self.channel == self.channels {
            self.channel = 0;
        }
        Some(sample)
    }
}
impl<S: Source> Source for DeckOutput<S> {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> u16 {
        self.channels
    }
    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}
/// Read-only timing for visual updates, without cloning track titles or peak data.
pub(crate) struct DeckTiming {
    pub playing: bool,
    pub position: Duration,
    pub grid: Option<crate::beatgrid::BeatGrid>,
    pub tempo: Option<crate::tempo::TempoEstimate>,
    pub loop_active: bool,
    pub effective_speed: f64,
}

pub struct DeckSnapshot {
    pub path: Option<Arc<Path>>,
    pub title: String,
    pub loaded: bool,
    pub playing: bool,
    pub position: Duration,
    pub duration: Duration,
    pub overview: Option<Arc<[f32]>>,
    pub detail: Option<Arc<crate::waveform::DetailPeaks>>,
    pub grid: Option<crate::beatgrid::BeatGrid>,
    pub tempo: Option<crate::tempo::TempoEstimate>,
    pub loop_in: Option<Duration>,
    pub loop_out: Option<Duration>,
    pub loop_active: bool,
    pub nudge_direction: i32,
    pub requested_speed: f64,
    pub effective_speed: f64,
    pub sync_factor: f64,
}
impl DeckSnapshot {
    pub fn percent(&self) -> f32 {
        if self.duration.is_zero() {
            0.0
        } else {
            (100.0 * self.position.as_secs_f32() / self.duration.as_secs_f32()).clamp(0.0, 100.0)
        }
    }
}

pub struct DualDeckEngine {
    remix_input: deck_input::Input<crate::live_remix::render::Voice>,
    pub(crate) broadcast_feed: Arc<crate::recording::Feed>,
    pub(crate) recording_feed: Arc<crate::recording::Feed>,
    tempo_preview: Arc<tempo_preview::PreviewControl>,
    pub(crate) source_monitor: Arc<crate::source_monitor::Feed>,
    sampler: Arc<crate::sampler::Shared>,
    decks: [RefCell<Deck>; 2],
    levels: Cell<MixerLevels>,
    strips: Cell<[mixer_routing::Strip; 2]>,
    routing: Cell<mixer_routing::Routing>,
    extra: extra_decks::ExtraDecks,
    master_level: Arc<std::sync::atomic::AtomicU32>,
    pub(crate) mastering: Arc<master_dynamics::Controls>,
    pub(crate) master_meter: Arc<master_meter::Feed>,
    #[cfg(any(feature = "projectm", test))]
    visualizer: Arc<visualizer::Feed>,
    pub(crate) mastering_presets: Cell<[Option<[f32; 32]>; 4]>,
    pub(crate) mastering_info: Cell<[mixer_routing::PresetInfo; 4]>,
    pub(crate) mastering_venue: Cell<u8>,
    cue_enabled: [Cell<bool>; 2],
    monitor_settings: Cell<crate::output_routing::MonitorSettings>,
    mix_controls: [Arc<crate::cue_bus::DeckMixControl>; 2],
    eq_settings: [Cell<crate::mixer_dsp::EqSettings>; 2],
    eq_controls: [Arc<crate::mixer_dsp::EqControl>; 2],
    clip_latches: [Arc<crate::peak_meter::ClipLatch>; 2],
    deck_inputs: [deck_input::Input<InstalledDeckSource>; 2],
    fx_settings: [[Cell<crate::fx_chain::Slot>; 3]; 2],
    fx_controls: [[Arc<crate::fx_chain::Control>; 3]; 2],
    _fx_memory: [[crate::delay_fx::DelayMemory; 3]; 2],
    output_channels: u16,
    output_rate: u32,
    output_routing: Arc<crate::output_routing::RoutingControl>,
    output_device_key: Option<crate::output_preferences::OutputDeviceKey>,
    output_device_label: String,
    output_failed: Arc<AtomicBool>,
    pub(crate) watch_output_clock: bool,
    output_errors: Arc<std::sync::atomic::AtomicU64>,
    retired: RefCell<Vec<RetiredTrack>>,
    // Shared producer timeline; completed-frame stamps are consumed by one-shot sync.
    render_clock: Arc<crate::render_bus::RenderClock>,
    beat_start: Arc<crate::deck_render::BeatStart>,
    clock_observer: RefCell<crate::render_bus::ClockObserver>,
    control_clock: Box<dyn Fn() -> std::time::Instant>,
    // Drop explicitly stops the owned device before releasing track-buffer owners.
    _stream: Option<measured_output::Stream>,
}
impl Drop for DualDeckEngine {
    fn drop(&mut self) {
        for deck in &mut self.decks {
            let deck = deck.get_mut();
            if let Some(render) = &deck.render {
                render.cancel_trigger();
                render.stopped.store(true, Ordering::Release);
            }
        }
        drop(self._stream.take());
    }
}
impl DualDeckEngine {
    pub fn inherit_paused_decks(&self, old: &Self) -> Result<(), String> {
        if [DeckId::A, DeckId::B]
            .into_iter()
            .any(|id| old.snapshot(id).playing)
        {
            return Err("Pause both decks before changing audio device".into());
        }
        self.routing.set(old.routing.get());
        self.copy_extra(old)?;
        self.set_mixer_strips(old.levels.get(), old.strips.get());
        self.set_master_volume(old.master_volume());
        self.mastering
            .set_full(old.mastering.settings(), old.mastering.extras())?;
        self.mastering_presets.set(old.mastering_presets.get());
        self.mastering_info.set(old.mastering_info.get());
        self.mastering_venue.set(old.mastering_venue.get());
        for id in [DeckId::A, DeckId::B] {
            self.set_eq(id, old.eq_settings(id))?;
            for slot in 0..3 {
                self.set_fx_slot(id, slot, old.fx_slot(id, slot))?;
            }
            let snapshot = old.snapshot(id);
            let deck = old.decks[id.index()].borrow();
            if let Some(track) = deck.track.clone() {
                self.try_install(id, track)?;
                self.set_speed(id, deck.base_factor)?;
                self.set_grid(id, deck.grid)?;
                {
                    let mut target = self.decks[id.index()].borrow_mut();
                    target.loop_in = deck.loop_in;
                    target.loop_region = deck.loop_region;
                }
                self.seek_position(id, snapshot.position)?;
                if deck.loop_active {
                    self.activate_loop(id)?;
                }
            }
        }
        Ok(())
    }
    pub fn open_default() -> Result<Self, Box<dyn Error>> {
        Self::open_selected(None)
    }
    pub fn open_selected(
        selection: Option<&crate::audio_devices::DeviceSelector>,
    ) -> Result<Self, Box<dyn Error>> {
        use rodio::cpal::traits::{DeviceTrait, HostTrait};
        let host = rodio::cpal::default_host();
        let device = if let Some(selection) = selection {
            crate::audio_devices::resolve(&host, selection)?
        } else {
            host.default_output_device()
                .ok_or("No default audio output device")?
        };
        let name = device.name().ok();
        let endpoint_id = if host.id().name() == "WASAPI" {
            crate::audio_identity::endpoints().ok().and_then(|entries| {
                name.as_ref()
                    .and_then(|name| crate::audio_identity::unique_id(&entries, name))
            })
        } else {
            None
        };
        let matches = name
            .as_ref()
            .and_then(|name| {
                host.output_devices().ok().map(|devices| {
                    devices
                        .filter(|d| d.name().is_ok_and(|n| &n == name))
                        .count()
                })
            })
            .unwrap_or(0);
        // Format fallback stays on this device: a different device cannot inherit its route.
        let requested = crate::audio_devices::stem_probe::requested_frames(
            std::env::var("DRDJ_AUDIO_BUFFER_FRAMES").ok().as_deref(),
        );
        let stream = measured_output::Stream::open(device, requested)?;
        if stream.channels > crate::mixer_dsp::MAX_CHANNELS {
            return Err("Mixer DSP supports output devices with at most 32 channels".into());
        }
        let mut engine = Self::try_from_mixer_with_clock(
            stream.mixer.clone(),
            stream.channels,
            stream.rate,
            Box::new(std::time::Instant::now),
        )?;
        engine.output_failed = stream.failed.clone();
        engine.watch_output_clock = host.id().name() == "WASAPI";
        engine.output_errors = stream.errors.clone();
        engine._stream = Some(stream);
        engine.output_device_label = name
            .clone()
            .unwrap_or_else(|| "Unnamed output device".into());
        engine.output_device_key = name.and_then(|name| {
            crate::output_preferences::OutputDeviceKey::unique(
                host.id().name().into(),
                name,
                engine.output_channels,
                matches,
            )
        });
        if let Some(key) = engine.output_device_key.as_mut() {
            key.endpoint_id = endpoint_id;
        }
        // Windows profiles must never silently downgrade to a name after identity lookup fails.
        if host.id().name() == "WASAPI"
            && engine
                .output_device_key
                .as_ref()
                .is_some_and(|key| key.endpoint_id.is_none())
        {
            engine.output_device_key = None;
        }
        Ok(engine)
    }
    /// An injected renderer on another thread must be stopped/joined before this engine drops.
    #[cfg(test)]
    pub(crate) fn from_mixer(mixer: Mixer, output_channels: u16, output_rate: u32) -> Self {
        Self::from_mixer_with_clock(
            mixer,
            output_channels,
            output_rate,
            Box::new(std::time::Instant::now),
        )
    }
    #[cfg(test)]
    pub(crate) fn from_mixer_with_clock(
        mixer: Mixer,
        output_channels: u16,
        output_rate: u32,
        control_clock: Box<dyn Fn() -> std::time::Instant>,
    ) -> Self {
        Self::try_from_mixer_with_clock(mixer, output_channels, output_rate, control_clock)
            .expect("injected output format supports bounded delay buffers")
    }
    fn try_from_mixer_with_clock(
        mixer: Mixer,
        output_channels: u16,
        output_rate: u32,
        control_clock: Box<dyn Fn() -> std::time::Instant>,
    ) -> Result<Self, String> {
        assert!(
            output_channels > 0
                && output_channels <= crate::mixer_dsp::MAX_CHANNELS
                && output_rate > 0
        );
        let sampler = crate::sampler::Shared::new(output_rate)?;
        let sampler_bus =
            crate::sampler::Bus::new(Arc::clone(&sampler), output_channels, output_rate);
        let mix_controls: [Arc<crate::cue_bus::DeckMixControl>; 2] =
            std::array::from_fn(|_| crate::cue_bus::DeckMixControl::new());
        let source_monitor = crate::source_monitor::Feed::new();
        let recording_feed = crate::recording::Feed::new();
        let fx_controls: [[Arc<crate::fx_chain::Control>; 3]; 2] = std::array::from_fn(|_| {
            std::array::from_fn(|_| crate::fx_chain::Control::new(output_rate))
        });
        let fx_rings = [
            crate::fx_chain::rings(output_rate, output_channels)?,
            crate::fx_chain::rings(output_rate, output_channels)?,
        ];
        let fx_memory = fx_rings.each_ref().map(|deck| {
            deck.each_ref()
                .map(crate::delay_fx::DelayRing::retain_memory)
        });
        let [rings_a, rings_b] = fx_rings;
        let [(input_a, output_a), (input_b, output_b)] =
            [(0, rings_a), (1, rings_b)].map(|(index, rings)| {
                let (input, output) = deck_input::channel(output_channels, output_rate);
                let output =
                    crate::recording::Tap::new(output, recording_feed.clone(), index as u8 + 1);
                let output = crate::fx_chain::chain(
                    output,
                    &fx_controls[index],
                    rings,
                    mix_controls.clone(),
                    index,
                );
                (input, Box::new(output) as Box<dyn Source + Send>)
            });
        let deck_output = fixed_mix::FixedDeckMix::new(sampler_bus, [output_a, output_b]);
        let (extra, extra_outputs) = extra_decks::ExtraDecks::new(output_channels, output_rate);
        let all_decks = fixed_mix::FixedDeckMix::new(deck_output, extra_outputs);
        let (remix_input, remix_output) = deck_input::channel(output_channels, output_rate);
        let all_decks = crate::live_remix::render::Layer(all_decks, remix_output);
        let (master, master_level) = master_output::MasterOutput::new(all_decks);
        let mastering = Arc::clone(&master.dynamics.control);
        let master_meter = Arc::clone(&master.meter.feed);
        #[cfg(any(feature = "projectm", test))]
        let visualizer = Arc::clone(&master.visualizer.feed);
        let master = crate::recording::Tap::new(master, recording_feed.clone(), 3);
        let broadcast_feed = crate::recording::Feed::new();
        let master = crate::recording::Tap::new(master, broadcast_feed.clone(), 3);
        let (bus, render_clock) = crate::render_bus::RenderBus::new(master);
        // Meter only the logical post-fader master, before physical output routing.
        let (bus, output_routing) =
            crate::output_routing::PairRouter::new(crate::source_monitor::Tap::new(
                bus.with_cue_meter(mix_controls.clone()),
                Arc::clone(&source_monitor),
                crate::source_monitor::MASTER,
            ));
        let (preview_renderer, tempo_preview) = tempo_preview::PreviewRenderer::new();
        mixer.add(bus.with_tempo_preview(preview_renderer));
        // Empty decks add no source. At EOF an installed renderer remains available for seeking.
        let decks = std::array::from_fn(|_| RefCell::new(Deck::empty()));
        let engine = Self {
            remix_input,
            broadcast_feed,
            recording_feed,
            tempo_preview,
            source_monitor,
            sampler,
            decks,
            levels: Cell::new(MixerLevels::default()),
            strips: Cell::new(mixer_routing::DEFAULT_STRIPS),
            routing: Cell::default(),
            master_level,
            mastering,
            master_meter,
            #[cfg(any(feature = "projectm", test))]
            visualizer,
            mastering_presets: Cell::new([None; 4]),
            mastering_info: Cell::default(),
            mastering_venue: Cell::new(0),
            extra,
            cue_enabled: std::array::from_fn(|_| Cell::new(false)),
            monitor_settings: Cell::new(Default::default()),
            mix_controls,
            eq_settings: std::array::from_fn(
                |_| Cell::new(crate::mixer_dsp::EqSettings::default()),
            ),
            eq_controls: std::array::from_fn(|_| crate::mixer_dsp::EqControl::new(output_rate)),
            clip_latches: std::array::from_fn(
                |_| Arc::new(crate::peak_meter::ClipLatch::default()),
            ),
            deck_inputs: [input_a, input_b],
            fx_settings: std::array::from_fn(|_| {
                std::array::from_fn(|_| Cell::new(crate::fx_chain::Slot::default()))
            }),
            fx_controls,
            _fx_memory: fx_memory,
            output_channels,
            output_rate,
            output_routing,
            output_device_key: None,
            output_device_label: "Injected audio output".into(),
            output_failed: Arc::new(AtomicBool::new(false)),
            watch_output_clock: false,
            output_errors: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            retired: RefCell::new(Vec::new()),
            render_clock,
            beat_start: Arc::default(),
            clock_observer: RefCell::new(crate::render_bus::ClockObserver::default()),
            control_clock,
            _stream: None,
        };
        engine.set_levels(MixerLevels::default());
        Ok(engine)
    }
    /// Destroy returned renderers before releasing their retained PCM and channel meters.
    pub fn collect_retired(&self) {
        self.remix_input.collect();
        self.extra.collect();
        for input in &self.deck_inputs {
            input.collect();
        }
        self.retired
            .borrow_mut()
            .retain(|track| !track.released.load(Ordering::Acquire));
    }
    /// Returns the tempo factor used to prepare the installed Keylock audio.
    pub fn keylock_factor(&self, id: DeckId) -> Option<f64> {
        self.decks[id.index()]
            .borrow()
            .track
            .as_ref()
            .and_then(|track| track.keylock.as_ref().map(|k| k.0))
    }
    pub fn prepare_keylock(
        &self,
        id: DeckId,
        generation: u64,
        tempo: f64,
    ) -> Result<drdj_keylock::Job, String> {
        let deck = self.decks[id.index()].borrow();
        let track = deck.track.as_ref().ok_or("Load a track first")?;
        drdj_keylock::Job::start(
            generation,
            track.samples.shared_samples(),
            track.samples.channels(),
            track.samples.sample_rate(),
            tempo,
        )
        .map_err(|e| e.to_string())
    }
    pub fn adopt_keylock(
        &self,
        id: DeckId,
        clip: Option<(f64, drdj_keylock::PreparedKeylock)>,
    ) -> Result<(), String> {
        let snapshot = self.snapshot(id);
        let mut track = self.decks[id.index()]
            .borrow()
            .track
            .clone()
            .ok_or("No track loaded")?;
        if let Some((_, ref clip)) = clip {
            if clip.source_frames() != track.samples.frames() {
                return Err("Keylock source changed".into());
            }
        }
        let factor = clip
            .as_ref()
            .map_or(snapshot.requested_speed, |clip| clip.0);
        track.keylock = clip.map(|(factor, clip)| (factor, Arc::new(clip)));
        let mut source = track.samples.clone();
        source
            .try_seek(snapshot.position)
            .map_err(|e| e.to_string())?;
        // Validate before changing state; the replacement renderer starts at the prepared rate.
        let speed = PlaybackSpeed::new(factor, track.samples.sample_rate())?;
        {
            let mut deck = self.decks[id.index()].borrow_mut();
            deck.base_factor = factor;
            deck.nudge = 0;
            deck.speed = Some(speed);
        }
        self.replace_source(
            id,
            track,
            source,
            snapshot.position,
            snapshot.playing,
            snapshot.grid,
        );
        if snapshot.loop_active {
            self.activate_loop(id)?;
        }
        Ok(())
    }
    #[cfg(test)]
    pub fn install(&self, id: DeckId, track: PreparedTrack) {
        self.try_install(id, track).unwrap();
    }
    pub fn try_install(&self, id: DeckId, track: PreparedTrack) -> Result<(), String> {
        if track.samples.channels() > 2
            && ((self.any_stem_cue()
                || self.cue_enabled.iter().any(Cell::get)
                || self.extra.mix.iter().any(|c| c.cue()))
                || self.monitor_settings.get().mix > 0.
                || self.monitor_settings.get().split)
        {
            return Err("Disable headphone cue before loading multichannel audio".into());
        }
        if track.samples.channels() > 2 {
            self.stop_tempo_preview();
        }
        let source = track.samples.clone();
        self.replace_source(id, track, source, Duration::ZERO, false, None);
        Ok(())
    }
    /// Clone the opposite deck on the control plane, sharing immutable PCM and prepared
    /// Keylock data. Position is a software snapshot, not a device-synchronous handoff.
    /// All fallible validation precedes replacement; mixer/FX settings remain per deck.
    pub fn instant_double(&self, target: DeckId) -> Result<(), String> {
        let source_id = if target == DeckId::A {
            DeckId::B
        } else {
            DeckId::A
        };
        if self.output_failed() {
            return Err("Audio output unavailable".into());
        }
        if self.snapshot(target).playing || self.platter_touched(target) {
            return Err("Pause and release the target deck before Instant Doubles".into());
        }
        if self.decks[source_id.index()]
            .borrow()
            .render
            .as_ref()
            .is_some_and(|render| render.trigger_pending())
        {
            return Err("Wait for the pending quantized cue before Instant Doubles".into());
        }
        let snapshot = self.snapshot(source_id);
        if !snapshot.loaded || snapshot.position >= snapshot.duration {
            return Err("Load the opposite deck and move before EOF for Instant Doubles".into());
        }
        if self.censoring(source_id)
            || self.platter_touched(source_id)
            || snapshot.loop_active
            || snapshot.nudge_direction != 0
            || snapshot.sync_factor != 1.
        {
            return Err("Release scratch, loop, nudge and Sync before Instant Doubles".into());
        }
        let track = self.decks[source_id.index()]
            .borrow()
            .track
            .clone()
            .ok_or("Load the opposite deck first")?;
        let speed = PlaybackSpeed::new(snapshot.requested_speed, track.samples.sample_rate())?;
        if track
            .keylock
            .as_ref()
            .is_some_and(|(factor, _)| (*factor - snapshot.requested_speed).abs() > 1e-10)
        {
            return Err("Wait for matching Keylock preparation".into());
        }
        if track.samples.channels() > 2
            && ((self.any_stem_cue()
                || self.cue_enabled.iter().any(Cell::get)
                || self.extra.mix.iter().any(|c| c.cue()))
                || self.monitor_settings.get().mix > 0.
                || self.monitor_settings.get().split)
        {
            return Err("Disable headphone cue before loading multichannel audio".into());
        }
        let mut source = track.samples.clone();
        source
            .try_seek(snapshot.position)
            .map_err(|error| error.to_string())?;
        // Reset even when the destination already shares this source identity: normal
        // same-track replacement deliberately retains its existing loop/rate state.
        self.eject(target);
        self.replace_source(
            target,
            track,
            source,
            snapshot.position,
            false,
            snapshot.grid,
        );
        let mut deck = self.decks[target.index()].borrow_mut();
        deck.speed = Some(speed);
        deck.base_factor = snapshot.requested_speed;
        let render = deck.render.as_ref().expect("Installed double renderer");
        render.publish(speed.output_rate().get(), snapshot.playing, None, None);
        render
            .output_enabled
            .store(snapshot.playing, Ordering::Release);
        Ok(())
    }
    pub fn eject(&self, id: DeckId) -> bool {
        let mut old = {
            let mut deck = self.decks[id.index()].borrow_mut();
            if deck.track.is_none() {
                return false;
            }
            if let Some(render) = &deck.render {
                render.stems.invalidate_preview();
                render.cancel_trigger();
                render.stopped.store(true, Ordering::Release);
            }
            std::mem::replace(&mut *deck, Deck::empty())
        };
        self.deck_inputs[id.index()].replace(None);
        if old.render.as_ref().is_some_and(|r| r.stems.cued()) {
            let _ = self.set_headphone_cue(id, self.headphone_cue(id));
        }
        if let (Some(track), Some(released)) = (old.track.take(), old.source_retired.take()) {
            self.retired.borrow_mut().push(RetiredTrack {
                _stems: old.render.as_ref().map(|r| r.stems.clone()),
                _track: track,
                _meter: old.meter.take(),
                released,
            });
        }
        true
    }
    fn replace_source(
        &self,
        id: DeckId,
        track: PreparedTrack,
        source: PcmSource,
        offset: Duration,
        playing: bool,
        grid: Option<crate::beatgrid::BeatGrid>,
    ) {
        let _ = self.apply_sync_factor(id, 1.);
        let (loop_in, loop_region, speed, base_factor, nudge) = {
            let deck = self.decks[id.index()].borrow();
            if deck
                .track
                .as_ref()
                .is_some_and(|old| Arc::ptr_eq(&old.detail, &track.detail))
            {
                (
                    deck.loop_in,
                    deck.loop_region,
                    deck.speed.unwrap(),
                    deck.base_factor,
                    deck.nudge,
                )
            } else {
                (
                    None,
                    None,
                    PlaybackSpeed::new(1., track.samples.sample_rate())
                        .expect("Prepared source format was validated"),
                    1.,
                    0,
                )
            }
        };
        let previous = {
            let deck = self.decks[id.index()].borrow();
            deck.track
                .as_ref()
                .filter(|old| {
                    Arc::ptr_eq(&old.detail, &track.detail)
                        && old.keylock.as_ref().map(|k| Arc::as_ptr(&k.1))
                            != track.keylock.as_ref().map(|k| Arc::as_ptr(&k.1))
                })
                .and(deck.render.as_ref())
                .cloned()
        };
        let region = source.loop_region();
        {
            let mut deck = self.decks[id.index()].borrow_mut();
            if deck.track.as_ref().is_some_and(|old| {
                Arc::ptr_eq(&old.detail, &track.detail)
                    && old.keylock.as_ref().map(|k| Arc::as_ptr(&k.1))
                        == track.keylock.as_ref().map(|k| Arc::as_ptr(&k.1))
            }) {
                if let Some(render) = &deck.render {
                    render.publish(
                        speed.output_rate().get(),
                        playing,
                        region,
                        Some(SeekFrame {
                            time: offset,
                            frame: source.cursor_frame(),
                        }),
                    );
                    render.output_enabled.store(playing, Ordering::Release);
                    deck.grid = grid;
                    deck.loop_active = false;
                    return;
                }
            }
            if let Some(render) = &deck.render {
                if previous.is_none() {
                    render.stems.invalidate_preview();
                }
                render.cancel_trigger();
                render.stopped.store(true, Ordering::Release);
            }
        }
        self.collect_retired();
        let render = RenderControl::new_with_history(
            speed.output_rate().get(),
            playing,
            region,
            SeekFrame {
                time: offset,
                frame: source.cursor_frame(),
            },
            RenderFormat {
                source_rate: track.samples.sample_rate(),
                output_rate: self.output_rate,
                frames: track.samples.frames(),
            },
            previous.as_deref(),
        );
        let handoff = previous.filter(|_| playing);
        render.attach_beat_start(
            id.index(),
            self.beat_start.clone(),
            self.render_clock.clone(),
        );
        let renderer = DeckRenderer::new(
            source,
            Arc::clone(&render),
            self.output_channels,
            self.output_rate,
        )
        .with_clock(Arc::clone(&self.render_clock))
        .with_handoff(handoff)
        .with_keylock(track.keylock.as_ref().map(|k| {
            (
                Arc::clone(&k.1),
                PlaybackSpeed::new(k.0, track.samples.sample_rate())
                    .expect("Prepared tempo was validated")
                    .output_rate()
                    .get(),
            )
        }));
        let source_retired = Arc::new(AtomicBool::new(false));
        let meter =
            crate::peak_meter::ChannelMeter::new(Arc::clone(&self.clip_latches[id.index()]));
        let source = crate::cue_bus::CueSend::new(
            crate::source_monitor::Tap::new(
                crate::peak_meter::Metered::new(
                    crate::mixer_dsp::EqSource::new(
                        renderer,
                        Arc::clone(&self.eq_controls[id.index()]),
                    ),
                    Arc::clone(&meter),
                ),
                Arc::clone(&self.source_monitor),
                if id == DeckId::A {
                    crate::source_monitor::DECK_A
                } else {
                    crate::source_monitor::DECK_B
                },
            ),
            Arc::clone(&self.mix_controls[id.index()]),
        )
        .with_render(render.clone())
        .with_routing(self.output_routing.clone());
        self.deck_inputs[id.index()].replace(Some(DeckOutput {
            source,
            render: Arc::clone(&render),
            enabled_frame: false,
            muted_seek_frame: false,
            channel: 0,
            channels: self.output_channels,
            sample_rate: self.output_rate,
            _retirement: SourceRetirement(Arc::clone(&source_retired)),
        }));

        let mut old = std::mem::replace(
            &mut *self.decks[id.index()].borrow_mut(),
            Deck {
                meter: Some(meter),
                source_retired: Some(source_retired),
                render: Some(render),
                track: Some(track),
                loop_in,
                loop_region,
                loop_active: false,
                speed: Some(speed),
                base_factor,
                nudge,
                sync_factor: 1.,
                grid,
            },
        );
        // Keep the old PCM and meter alive until its output acknowledges retirement.
        if old.render.as_ref().is_some_and(|r| r.stems.cued()) {
            let _ = self.set_headphone_cue(id, self.headphone_cue(id));
        }
        if let (Some(track), Some(released)) = (old.track.take(), old.source_retired.take()) {
            self.retired.borrow_mut().push(RetiredTrack {
                _stems: old.render.as_ref().map(|r| r.stems.clone()),
                _track: track,
                _meter: old.meter.take(),
                released,
            });
        }
    }
    /// Touch overrides forward transport without changing its play/pause intent.
    pub fn platter_touch(&self, id: DeckId, held: bool) -> Result<(), String> {
        if held && self.censoring(id) {
            return Err("Release Censor before scratching".into());
        }
        if held && self.output_failed() {
            return Err("Audio output unavailable".into());
        }
        let deck = self.decks[id.index()].borrow();
        let render = deck
            .render
            .as_ref()
            .ok_or("Load a track before using the platter")?;
        if render.scratching() == held {
            return Ok(());
        }
        render.scratch_touch(held);
        render
            .output_enabled
            .store(held || !render.is_paused(), Ordering::Release);
        Ok(())
    }
    /// Relative jog sensitivity: five milliseconds of source time per MIDI unit.
    pub fn platter_move(&self, id: DeckId, steps: i32) -> Result<(), String> {
        if !(-64..=63).contains(&steps) || steps == 0 {
            return Err("Invalid relative jog movement".into());
        }
        self.platter_move_seconds(id, f64::from(steps) * 0.005)
    }
    /// Move a held platter by bounded relative source time (mouse or MIDI).
    pub fn platter_move_seconds(&self, id: DeckId, seconds: f64) -> Result<(), String> {
        if !seconds.is_finite() || seconds.abs() > 1.8 {
            return Err("Invalid relative platter movement".into());
        }
        let deck = self.decks[id.index()].borrow();
        let render = deck
            .render
            .as_ref()
            .ok_or("Load a track before using the platter")?;
        if !render.scratching() {
            return Err("Touch the platter before scratching".into());
        }
        render.scratch_move(seconds);
        Ok(())
    }
    /// Whether touch currently overrides this deck's forward renderer.
    pub fn platter_touched(&self, id: DeckId) -> bool {
        self.decks[id.index()]
            .borrow()
            .render
            .as_ref()
            .is_some_and(|render| render.scratching())
    }

    /// Signed DVS transport rate when an external timecode controls this deck.
    pub(crate) fn mix_timecode_speed(&self, id: DeckId) -> Option<f64> {
        #[cfg(feature = "dvs-xwax")]
        {
            self.decks[id.index()]
                .borrow()
                .render
                .as_ref()
                .and_then(|render| render.external_speed())
        }
        #[cfg(not(feature = "dvs-xwax"))]
        {
            let _ = id;
            None
        }
    }
    /// DVS uses the shared fixed renderer, bypassing Keylock like a real scratch.
    /// This never reloads PCM or allocates a replacement source on each update.
    #[cfg(feature = "dvs-xwax")]
    fn validate_dvs_position(&self, id: DeckId, seconds: f64, speed: f64) -> Result<(), String> {
        let deck = self.decks[id.index()].borrow();
        let track = deck.track.as_ref().ok_or("Load a track before DVS")?;
        if !seconds.is_finite()
            || !speed.is_finite()
            || !(0.01..=8.0).contains(&speed.abs())
            || seconds < 0.0
            || seconds >= track.duration().as_secs_f64()
        {
            return Err("DVS position is outside the loaded track".into());
        }
        if self.output_failed() {
            return Err("Audio output unavailable".into());
        }
        Ok(())
    }
    #[cfg(feature = "dvs-xwax")]
    pub fn dvs_begin(&self, id: DeckId, seconds: f64, speed: f64) -> Result<(), String> {
        self.validate_dvs_position(id, seconds, speed)?;
        self.play(id);
        let result = self
            .platter_touch(id, true)
            .and_then(|_| self.dvs_position(id, seconds, speed));
        if result.is_err() {
            self.pause(id);
        }
        result
    }
    #[cfg(feature = "dvs-xwax")]
    pub fn dvs_position(&self, id: DeckId, seconds: f64, speed: f64) -> Result<(), String> {
        self.validate_dvs_position(id, seconds, speed)?;
        let deck = self.decks[id.index()].borrow();
        let render = deck.render.as_ref().ok_or("Missing DVS renderer")?;
        if render.external_expired() {
            return Err("DVS command expired; arm again".into());
        }
        if !render.scratching() {
            return Err("DVS transport was changed; arm again".into());
        }
        render.external_position(seconds, speed);
        Ok(())
    }
    /// Reverse the audible head while the normal source timeline advances, including loops.
    /// Release only changes an atomic command; it never seeks or restarts a paused deck.
    pub fn censor(&self, id: DeckId, held: bool) -> Result<(), String> {
        let deck = self.decks[id.index()].borrow();
        let Some(render) = deck.render.as_ref() else {
            return if held {
                Err("Load a track before Censor".into())
            } else {
                Ok(())
            };
        };
        if held && !render.censoring() {
            if self.output_failed() || !deck.playing() {
                return Err("Play the deck with working audio before Censor".into());
            }
            if render.scratching()
                || render.trigger_pending()
                || deck.nudge != 0
                || deck.sync_factor != 1.
            {
                return Err("Release scratch, pending cue, nudge and Sync before Censor".into());
            }
        }
        render.censor(held);
        Ok(())
    }
    pub fn censoring(&self, id: DeckId) -> bool {
        self.decks[id.index()]
            .borrow()
            .render
            .as_ref()
            .is_some_and(|r| r.censoring())
    }
    /// Seek shared PCM on the control plane without waiting for audio feedback.
    /// Jump an exact musical distance without replacing the source or resetting playback speed.
    pub(crate) fn active_pad_token(&self, id: DeckId) -> usize {
        self.decks[id.index()]
            .borrow()
            .render
            .as_ref()
            .map_or(0, |r| r.active_pad_token())
    }

    /// Keep a running voice for rapid hits. The full seek still owns transport changes.
    pub(crate) fn recall_pad_cue(&self, id: DeckId, time: Duration) -> Result<(), String> {
        {
            let deck = self.decks[id.index()].borrow();
            let track = deck.track.as_ref().ok_or("Load a track first")?;
            let render = deck.render.as_ref().ok_or("Load a track first")?;
            #[cfg(feature = "dvs-xwax")]
            if render.external_active() {
                return Err("Release timecode control before jumping".into());
            }
            if deck.playing()
                && !deck.loop_active
                && deck.nudge == 0
                && !render.scratching()
                && !render.censoring()
                && time < track.duration()
            {
                let rate = track.samples.sample_rate();
                let frame = frame_at(time, rate).min(track.samples.frames().saturating_sub(1));
                // Audio seeks use frame indices. Preserve the stored cue timestamp for the UI.
                render.pad_seek(SeekFrame { frame, time });
                return Ok(());
            }
        }
        self.seek_position(id, time)
    }

    pub(crate) fn pad_jump(
        &self,
        id: DeckId,
        slot: usize,
        snap: Option<crate::beatgrid::QuantizeStep>,
    ) -> Result<(), String> {
        const OFFSETS: [i32; 8] = [-32, -16, -8, -4, 4, 8, 16, 32];
        let beats = *OFFSETS.get(slot).ok_or("Unknown beat jump pad")?;
        let deck = self.decks[id.index()].borrow();
        let track = deck.track.as_ref().ok_or("Load a track first")?;
        let render = deck.render.as_ref().ok_or("Load a track first")?;
        let grid = deck.grid.ok_or("Set a beat grid first")?;
        if deck.loop_active || render.scratching() || render.censoring() {
            return Err("Release the loop, scratch or censor before jumping".into());
        }
        #[cfg(feature = "dvs-xwax")]
        if render.external_active() {
            return Err("Release timecode control before jumping".into());
        }
        let rate = track.samples.sample_rate();
        let position = render.position();
        let origin = match snap {
            Some(step) => frame_time(grid.nearest_quantized_frame(position, rate, step)?, rate),
            None => position,
        };
        let time = grid.pad_jump(origin, track.duration(), beats);
        let frame = if time == track.duration() {
            track.samples.frames()
        } else {
            frame_at(time, rate)
        };
        render.pad_seek(SeekFrame {
            time: frame_time(frame, rate),
            frame,
        });
        Ok(())
    }

    /// Hold a source-loop overlay while the ordinary transport continues in the renderer.
    pub(crate) fn hold_performance_pad(
        &self,
        id: DeckId,
        slot: usize,
        slice: bool,
        held: bool,
        snap: Option<crate::beatgrid::QuantizeStep>,
    ) -> Result<(), String> {
        let deck = self.decks[id.index()].borrow();
        let token = 1 + slot + if slice { 8 } else { 0 };
        if !held {
            if let Some(render) = &deck.render {
                render.held_pad(token, None);
            }
            return Ok(());
        }
        let render = deck.render.as_ref().ok_or("Load a track first")?;
        let track = deck.track.as_ref().ok_or("Load a track first")?;
        if !deck.playing()
            || render.scratching()
            || render.censoring()
            || deck.loop_active
            || render.trigger_pending()
        {
            return Err("Play the deck and release other transport effects first".into());
        }
        if track.samples.channels() > 2 {
            return Err("Roll and slicer require mono or stereo audio".into());
        }
        let grid = deck.grid.ok_or("Set a beat grid first")?;
        let rate = track.samples.sample_rate();
        let position = render.position();
        let start = match snap {
            Some(step) => frame_time(grid.nearest_quantized_frame(position, rate, step)?, rate),
            None => position,
        };
        let region = grid.pad_region(start, rate, track.samples.frames(), slot, slice)?;
        render.held_pad(token, Some(region));
        Ok(())
    }

    pub fn seek_percent(&self, id: DeckId, percent: f32) -> Result<(), String> {
        if !percent.is_finite() {
            return Err("Invalid seek position".into());
        }
        let duration = self.snapshot(id).duration;
        self.seek_position(
            id,
            duration.mul_f64(f64::from(percent.clamp(0.0, 100.0)) / 100.0),
        )
    }
    /// Absolute source-time seek. Hot cues must not be rounded through a GUI percentage.
    pub fn seek_position(&self, id: DeckId, offset: Duration) -> Result<(), String> {
        let (track, playing, grid) = {
            let deck = self.decks[id.index()].borrow();
            (
                deck.track.clone().ok_or("No track loaded")?,
                deck.playing(),
                deck.grid,
            )
        };
        let duration = track.duration();
        if offset > duration {
            return Err("Position is outside the loaded track".into());
        }
        let mut source = track.samples.clone();
        source.try_seek(offset).map_err(|e| e.to_string())?;
        self.reset_nudge_for_replacement(id);
        self.replace_source(
            id,
            track,
            source,
            offset,
            playing && offset < duration,
            grid,
        );
        Ok(())
    }
    /// Schedule a cue at the next source beat; execution occurs at a render frame boundary.
    pub fn cancel_scheduled_cue(&self, id: DeckId) {
        if let Some(render) = self.decks[id.index()].borrow().render.as_ref() {
            render.cancel_trigger();
        }
    }

    fn section_jump_target(
        &self,
        id: DeckId,
        target: Duration,
        proposed: Option<&BeatGrid>,
    ) -> Result<(Arc<RenderControl>, usize, usize), String> {
        if self.output_failed() {
            return Err("Audio output unavailable".into());
        }
        let deck = self.decks[id.index()].borrow();
        let track = deck
            .track
            .as_ref()
            .ok_or("Load a track before scheduling a section jump")?;
        let render = deck
            .render
            .as_ref()
            .ok_or("Missing section-jump renderer")?;
        if !deck.playing() || deck.loop_active || deck.nudge != 0 || deck.sync_factor != 1. {
            return Err(
                "Play the deck and release loop, nudge and Sync before a section jump".into(),
            );
        }
        if render.scratching() || render.censoring() {
            return Err("Release platter, DVS or Censor before scheduling a section jump".into());
        }
        let grid = deck
            .grid
            .as_ref()
            .or(proposed)
            .ok_or("Save a beatgrid before scheduling a section jump")?;
        let rate = track.samples.sample_rate();
        let at = grid.next_bar_frame(render.position(), rate)?;
        let to = frame_at(target, rate);
        let frames = track.samples.frames();
        let active_rate = deck
            .speed
            .ok_or("Missing deck playback rate")?
            .output_rate()
            .get();
        let fade = u64::from(crate::deck_render::section_jump_fade_frames(
            self.output_rate,
        ));
        let tail = (fade * u64::from(active_rate)).div_ceil(u64::from(self.output_rate)) as usize;
        if target >= track.duration()
            || frames.saturating_sub(at) < tail
            || frames.saturating_sub(to) < tail
        {
            return Err(
                "Next bar or target is too close to the end for a section crossfade".into(),
            );
        }
        Ok((Arc::clone(render), at, to))
    }

    pub(crate) fn can_schedule_section_jump(
        &self,
        id: DeckId,
        target: Duration,
    ) -> Result<(), String> {
        self.section_jump_target(id, target, None).map(|_| ())
    }

    /// Arm the follower against a future phrase on the reference deck's source timeline.
    /// Both positions come from the same completed output frame; the usual section fade
    /// and frame-boundary trigger run in the existing renderer.
    pub(crate) fn schedule_phrase_alignment(
        &self,
        id: DeckId,
        source: Duration,
        target: Duration,
        factor: f64,
        grids: &[BeatGrid; 2],
    ) -> Result<PendingSectionJump, String> {
        if !factor.is_finite()
            || (self.tempo_match_with_grids(id, Some(grids))? - factor).abs() > 1e-8
            || self
                .keylock_factor(id)
                .is_some_and(|prepared| (prepared - factor).abs() > 1e-8)
        {
            return Err("Prepare the matched Keylock tempo before phase Sync".into());
        }
        let (render, _, to) = self.section_jump_target(id, target, Some(&grids[id.index()]))?;
        let at = {
            let own = self.decks[id.index()].borrow();
            let reference = self.decks[1 - id.index()].borrow();
            let master = reference.render.as_ref().ok_or("Missing renderer")?;
            if !reference.playing()
                || reference.loop_active
                || reference.nudge != 0
                || reference.sync_factor != 1.
                || master.scratching()
                || master.censoring()
                || master.external_active()
                || render.external_active()
                || master.active_pad_token() != 0
                || render.active_pad_token() != 0
                || master.trigger_pending()
                || render.trigger_pending()
            {
                return Err("Release conflicting deck controls before phrase sync.".into());
            }
            let (own_at, ref_at) = self
                .fresh_phase_positions(&own, &reference)
                .ok_or("Wait for fresh playing deck frames before Sync")?;
            let wait = source
                .checked_sub(ref_at)
                .ok_or("The source phrase has passed.")?
                .as_secs_f64()
                / reference.actual_speed();
            if wait < 0.08 {
                return Err("The source phrase has passed.".into());
            }
            let track = own.track.as_ref().ok_or("No track loaded")?;
            let at = frame_at(
                own_at + Duration::from_secs_f64(wait * factor),
                track.samples.sample_rate(),
            );
            let fade = crate::deck_render::section_jump_fade_frames(self.output_rate);
            let tail = (f64::from(fade) * f64::from(track.samples.sample_rate()) * factor
                / f64::from(self.output_rate))
            .ceil() as usize;
            if at >= track.samples.frames()
                || track.samples.frames().saturating_sub(at) < tail
                || track.samples.frames().saturating_sub(to) < tail
            {
                return Err("Phrase sync point is outside the playable track.".into());
            }
            at
        };
        self.set_speed(id, factor)?;
        let serial = render.schedule_section_jump(at, to);
        Ok(PendingSectionJump { render, serial })
    }

    pub(crate) fn phrase_time_error(
        &self,
        id: DeckId,
        source: Duration,
        target: Duration,
    ) -> Option<f64> {
        let own = self.decks[id.index()].borrow();
        let master = self.decks[1 - id.index()].borrow();
        let (b, a) = self.fresh_phase_positions(&own, &master)?;
        let elapsed = a.checked_sub(source)?.as_secs_f64() / master.actual_speed();
        Some((b.checked_sub(target)?.as_secs_f64() / own.actual_speed() - elapsed).abs())
    }

    pub(crate) fn schedule_section_jump(
        &self,
        id: DeckId,
        target: Duration,
    ) -> Result<PendingSectionJump, String> {
        let (render, at, to) = self.section_jump_target(id, target, None)?;
        let serial = render.schedule_section_jump(at, to);
        Ok(PendingSectionJump { render, serial })
    }

    pub fn schedule_cue(
        &self,
        id: DeckId,
        target: Duration,
        step: crate::beatgrid::QuantizeStep,
    ) -> Result<(), String> {
        let (render, at, target_frame) = self.quantized_target(id, target, step)?;
        render.schedule_trigger(at, target_frame);
        Ok(())
    }

    fn quantized_target(
        &self,
        id: DeckId,
        target: Duration,
        step: crate::beatgrid::QuantizeStep,
    ) -> Result<(Arc<RenderControl>, usize, usize), String> {
        if self.censoring(id) {
            return Err("Release Censor before scheduling a cue".into());
        }
        let deck = self.decks[id.index()].borrow();
        let track = deck.track.as_ref().ok_or("No track loaded")?;
        if deck
            .render
            .as_ref()
            .is_some_and(|render| render.scratching())
        {
            return Err("Release the platter before scheduling a quantized cue".into());
        }
        if !deck.playing() || deck.loop_active || deck.nudge != 0 || deck.sync_factor != 1.0 {
            return Err("Quantized triggers require playing without loop, nudge or Sync".into());
        }
        let grid = deck
            .grid
            .ok_or("Save a manual grid before scheduling a cue")?;
        let render = deck.render.as_ref().ok_or("Missing renderer")?;
        let rate = track.samples.sample_rate();
        let position = render.position();
        let at = grid.next_quantized_frame(position, rate, step)?;
        if target >= track.duration() {
            return Err("Cue is outside the loaded track".into());
        }
        let target_frame = (target.as_nanos() * u128::from(rate) / 1_000_000_000) as usize;
        if at >= track.samples.frames() || target_frame >= track.samples.frames() {
            return Err("Scheduled cue or next grid step is outside the loaded track".into());
        }
        Ok((Arc::clone(render), at, target_frame))
    }
    /// One-shot tempo matching from confirmed constant grids; no beat-phase alignment.
    pub(crate) fn beat_transport_playing(&self, id: DeckId) -> bool {
        self.decks[id.index()].borrow().playing() && !self.pending_quantized_start(id)
    }

    pub fn tempo_match_factor(&self, id: DeckId) -> Result<f64, String> {
        self.tempo_match_with_grids(id, None)
    }

    /// Match against the live grids, falling back to deck-indexed A/B analysis.
    pub(crate) fn tempo_match_with_grids(
        &self,
        id: DeckId,
        grids: Option<&[BeatGrid; 2]>,
    ) -> Result<f64, String> {
        let own = self.decks[id.index()].borrow();
        let reference = self.decks[1 - id.index()].borrow();
        self.sync_timing(id, &own, &reference, grids)
            .map(|(factor, _, _)| factor)
    }

    fn sync_timing<'a>(
        &self,
        id: DeckId,
        target: &'a Deck,
        reference: &'a Deck,
        grids: Option<&'a [BeatGrid; 2]>,
    ) -> Result<(f64, &'a BeatGrid, &'a BeatGrid), String> {
        if self.censoring(id)
            || self.censoring(if id == DeckId::A {
                DeckId::B
            } else {
                DeckId::A
            })
        {
            return Err("Release Censor on both decks before Sync".into());
        }
        let track = target
            .track
            .as_ref()
            .ok_or("Load both decks before matching tempo")?;
        reference
            .track
            .as_ref()
            .ok_or("Load both decks before matching tempo")?;
        let own_grid = target.sync_grid(grids.map(|g| &g[id.index()]))?;
        let reference_grid = reference.sync_grid(grids.map(|g| &g[1 - id.index()]))?;
        if !own_grid.is_constant_tempo() || !reference_grid.is_constant_tempo() {
            return Err("Tempo matching currently requires constant-tempo grids".into());
        }
        if target.nudge != 0 || reference.nudge != 0 {
            return Err("Release nudge on both decks before matching tempo".into());
        }
        let reference_speed = reference.actual_speed();
        let factor = reference_grid.bpm() * reference_speed / own_grid.bpm();
        PlaybackSpeed::new(factor, track.samples.sample_rate())?;
        Ok((factor, own_grid, reference_grid))
    }
    fn fresh_phase_positions(&self, own: &Deck, reference: &Deck) -> Option<(Duration, Duration)> {
        self.fresh_phase_positions_at(own, reference, self.control_now(), || self.control_now())
    }
    fn fresh_phase_positions_at(
        &self,
        own: &Deck,
        reference: &Deck,
        now: std::time::Instant,
        finish: impl FnOnce() -> std::time::Instant,
    ) -> Option<(Duration, Duration)> {
        let before = self.render_clock.completed.load(Ordering::Acquire);
        if !self.clock_observer.borrow_mut().observe(before, now) {
            return None;
        }
        let own_render = own.render.as_ref()?;
        let reference_render = reference.render.as_ref()?;
        let a = own_render.rendered_stamp()?;
        let b = reference_render.rendered_stamp()?;
        let after = self.render_clock.completed.load(Ordering::Acquire);
        let frame_fresh = a.output_frame == b.output_frame
            && crate::render_bus::RenderClock::frame_is_fresh(
                a.output_frame,
                before,
                after,
                self.output_rate,
            );
        let end = finish();
        let live = self.clock_observer.borrow_mut().observe(after, end);
        let timely = end
            .checked_duration_since(now)
            .is_some_and(|elapsed| elapsed <= Duration::from_millis(5));
        (frame_fresh && live && timely).then(|| {
            (
                own_render.stamped_position(a),
                reference_render.stamped_position(b),
            )
        })
    }
    pub fn phase_sync_frame(
        &self,
        id: DeckId,
        alignment: crate::phase_sync::Alignment,
    ) -> Result<usize, String> {
        let factor = self.tempo_match_factor(id)?;
        if self
            .keylock_factor(id)
            .is_some_and(|prepared| (prepared - factor).abs() > 1e-10)
        {
            return Err("Prepare the matched Keylock tempo before phase Sync".into());
        }
        self.phase_sync_target_frame(id, alignment)
    }
    // Pure acquisition validation also works before a Keylock tempo buffer is ready.
    pub(crate) fn phase_sync_target_frame(
        &self,
        id: DeckId,
        alignment: crate::phase_sync::Alignment,
    ) -> Result<usize, String> {
        self.phase_sync_plan(id, alignment, None)
            .map(|(_, frame)| frame)
    }

    fn phase_sync_plan(
        &self,
        id: DeckId,
        alignment: crate::phase_sync::Alignment,
        grids: Option<&[BeatGrid; 2]>,
    ) -> Result<(f64, usize), String> {
        let own = self.decks[id.index()].borrow();
        let reference = self.decks[1 - id.index()].borrow();
        let (factor, own_grid, reference_grid) = self.sync_timing(id, &own, &reference, grids)?;
        if !own.playing() || !reference.playing() {
            return Err("Play both decks before phase sync".into());
        }
        if own.loop_active || reference.loop_active {
            return Err("Exit loops on both decks before phase sync".into());
        }
        let track = own.track.as_ref().unwrap();
        let own_render = own.render.as_ref().unwrap();
        let reference_render = reference.render.as_ref().unwrap();
        let positions = if grids.is_some() {
            if self.output_failed() {
                return Err("Audio output unavailable".into());
            }
            if own.sync_factor != 1.
                || reference.sync_factor != 1.
                || [own_render, reference_render].into_iter().any(|r| {
                    r.scratching()
                        || r.external_active()
                        || r.trigger_pending()
                        || r.active_pad_token() != 0
                })
            {
                return Err("Release conflicting deck controls before phrase sync.".into());
            }
            self.fresh_phase_positions(&own, &reference)
                .ok_or("Wait for fresh playing deck frames before Sync")?
        } else {
            // Explicit pending commands retain the previous one-shot control-position semantics.
            self.fresh_phase_positions(&own, &reference)
                .unwrap_or_else(|| (own_render.position(), reference_render.position()))
        };
        let frame = crate::phase_sync::target_frame_mode(
            *own_grid,
            positions.0,
            *reference_grid,
            positions.1,
            track.samples.sample_rate(),
            track.samples.frames(),
            alignment,
        )?;
        Ok((factor, frame))
    }

    /// Apply a guide beat/bar match without installing a proposed grid. Reuse the
    /// renderer's short pad-seek fade while preserving the matched playback rate.
    pub(crate) fn phase_sync_with_grids(
        &self,
        id: DeckId,
        alignment: crate::phase_sync::Alignment,
        grids: &[BeatGrid; 2],
    ) -> Result<(), String> {
        let (factor, frame) = self.phase_sync_plan(id, alignment, Some(grids))?;
        let (render, rate) = {
            let deck = self.decks[id.index()].borrow();
            let track = deck.track.as_ref().ok_or("No track loaded")?;
            if track
                .keylock
                .as_ref()
                .is_some_and(|(prepared, _)| (prepared - factor).abs() > 1e-10)
            {
                return Err("Prepare the matched Keylock tempo before phase Sync".into());
            }
            (
                deck.render.clone().ok_or("Missing renderer")?,
                track.samples.sample_rate(),
            )
        };
        self.set_speed(id, factor)?;
        render.pad_seek(SeekFrame {
            frame,
            time: frame_time(frame, rate),
        });
        Ok(())
    }
    pub fn phase_sync_once(
        &self,
        id: DeckId,
        alignment: crate::phase_sync::Alignment,
    ) -> Result<(), String> {
        let factor = self.tempo_match_factor(id)?;
        let frame = self.phase_sync_frame(id, alignment)?;
        let mut deck = self.decks[id.index()].borrow_mut();
        // Validate the exact captured factor before mutation: a reference correction can expire while reading phase frames.
        if deck
            .track
            .as_ref()
            .and_then(|track| track.keylock.as_ref())
            .is_some_and(|(prepared, _)| (prepared - factor).abs() > 1e-10)
        {
            return Err("Prepare the matched Keylock tempo before phase Sync".into());
        }
        let rate = deck.track.as_ref().unwrap().samples.sample_rate();
        let speed = PlaybackSpeed::new(factor, rate)?;
        // Rate and seek become one coherent command at the next output-frame boundary.
        deck.render.as_ref().unwrap().publish(
            speed.output_rate().get(),
            true,
            None,
            Some(SeekFrame {
                time: frame_time(frame, rate),
                frame,
            }),
        );
        deck.base_factor = factor;
        deck.sync_factor = 1.;
        deck.speed = Some(speed);
        Ok(())
    }
    pub fn command_version(&self, id: DeckId) -> Option<u64> {
        self.decks[id.index()]
            .borrow()
            .render
            .as_ref()
            .map(|r| r.command_version())
    }
    /// Weak identity distinguishes replacement renderers even when their command
    /// counters restart and immutable track data is shared.
    pub(crate) fn renderer_token(&self, id: DeckId) -> Option<std::sync::Weak<RenderControl>> {
        self.decks[id.index()]
            .borrow()
            .render
            .as_ref()
            .map(Arc::downgrade)
    }
    pub fn control_now(&self) -> std::time::Instant {
        (self.control_clock)()
    }
    pub fn sampler(&self) -> Arc<crate::sampler::Shared> {
        Arc::clone(&self.sampler)
    }
    pub(crate) fn stem_sample_format(&self) -> Option<rodio::cpal::SampleFormat> {
        self._stream.as_ref().map(measured_output::Stream::format)
    }

    /// The observed callback size can become unknown during playback.
    /// Never qualify a device from a requested buffer size alone.
    pub(crate) fn stem_stream_config(&self) -> (Option<u32>, u8) {
        let frames = self
            ._stream
            .as_ref()
            .and_then(measured_output::Stream::frames);
        (frames, if self.extra.mode.get() { 4 } else { 2 })
    }

    pub fn output_rate(&self) -> u32 {
        self.output_rate
    }
    pub fn output_channels(&self) -> u16 {
        self.output_routing.channels()
    }
    pub fn output_device_label(&self) -> &str {
        &self.output_device_label
    }
    pub fn output_failed(&self) -> bool {
        self.output_failed.load(Ordering::Acquire)
    }
    /// Retire this output permanently. Never let a returning driver resume a
    /// stale render, even when it never delivered a stream error callback.
    pub(crate) fn retire_output(&self) {
        self.output_routing.inhibit();
        self.output_failed.store(true, Ordering::Release);
        for i in 0..2 {
            let _ = self.extra_play(i, false);
        }
    }

    /// Only for a verified reopen of the same endpoint, after paused handoff.
    /// Keep prepared samples and mix, never re-arm a headphone send or live job.
    pub(crate) fn restore_prepared_mix(&self, old: &Self) -> Result<(), String> {
        for id in [DeckId::A, DeckId::B] {
            let Some(source) = old.stem_control(id) else {
                continue;
            };
            let Some(audio) = source.audio.get().filter(|a| !a.failed()) else {
                continue;
            };
            let target = self.stem_control(id).ok_or("Missing paused deck")?;
            if !target.install(audio.clone()) {
                return Err("Cannot restore prepared stems".into());
            }
            let mut mix = source.mix();
            mix.cue = 0;
            self.set_stem_mix(id, mix)?;
        }
        Ok(())
    }
    /// Reports from the stream error callback. Silent glitches are not counted.
    pub(crate) fn output_error_reports(&self) -> u64 {
        self.output_errors.load(Ordering::Relaxed)
    }
    #[cfg(test)]
    pub(crate) fn inject_output_failure(&self) {
        self.output_failed.store(true, Ordering::Release);
    }
    pub fn output_device_key(&self) -> Option<&crate::output_preferences::OutputDeviceKey> {
        self.output_device_key.as_ref()
    }
    #[cfg(test)]
    pub fn with_output_device_key(
        mut self,
        key: crate::output_preferences::OutputDeviceKey,
    ) -> Self {
        key.validate().unwrap();
        assert_eq!(key.channels, self.output_channels);
        self.output_device_key = Some(key);
        self
    }
    pub fn output_pair(&self) -> u16 {
        self.output_routing.pair()
    }
    pub fn set_output_pair(&self, pair: u16) -> Result<(), String> {
        self.output_routing.set_pair(pair)?;
        if pair == 1 {
            self.stop_tempo_preview();
        }
        Ok(())
    }

    /// The preview uses physical outputs 3/4 only while they are available to headphones.
    pub(crate) fn preview_route_available(&self) -> bool {
        !self.output_failed()
            && self.output_channels >= 4
            && self.output_pair() != 1
            && self.decks.iter().all(|d| {
                d.borrow()
                    .track
                    .as_ref()
                    .is_none_or(|t| t.samples.channels() <= 2)
            })
    }

    /// Restart the selected excerpt at its original speed without issuing a deck command.
    pub(crate) fn play_tempo_preview(
        &self,
        clip: &PreviewClip,
        grid: crate::beatgrid::BeatGrid,
    ) -> Result<(), String> {
        if !self.preview_route_available() {
            return Err(
                "Visual comparison only: a separate headphone pair (3/4) is required.".into(),
            );
        }
        let voice = tempo_preview::Voice::new(clip, grid, self.output_rate)?;
        self.tempo_preview.start(voice);
        Ok(())
    }

    /// Loop an excerpt with a concert-pitch tonic or triad exclusively on the headphone pair.
    pub(crate) fn play_key_reference(
        &self,
        clip: &PreviewClip,
        key: drdjpro_ui_spike::analysis::keys::CamelotKey,
        triad: bool,
    ) -> Result<(), String> {
        if !self.preview_route_available() {
            return Err("Key preview requires a separate headphone pair (3/4).".into());
        }
        let voice = key_reference::ReferenceVoice::new(clip, key, triad, self.output_rate)?;
        self.tempo_preview.start_reference(voice);
        Ok(())
    }

    /// Play the excerpt once on the independent headphone pair, leaving all sampler pads intact.
    pub(crate) fn play_sample_preview(&self, clip: &PreviewClip) -> Result<(), String> {
        if !self.preview_route_available() {
            return Err("Sample preview requires a separate headphone pair (3/4).".into());
        }
        let excerpt = tempo_preview::Excerpt::new(clip, self.output_rate)?;
        self.tempo_preview.start_sample(excerpt);
        Ok(())
    }

    pub(crate) fn preview_epoch(&self) -> u64 {
        self.tempo_preview.epoch()
    }

    /// Play synchronized original and accompaniment stems through the headphone bus.
    pub(crate) fn start_scene_loop(
        &self,
        original: Arc<Vec<f32>>,
        layers: [Arc<Vec<f32>>; 2],
        rate: u32,
        variant: u8,
    ) -> Result<SceneLoopControl, String> {
        if !self.preview_route_available() {
            return Err("Choose a separate headphone pair (3/4) first.".into());
        }
        let (voice, control) =
            scene_loop::Voice::new(original, layers, rate, self.output_rate, variant)?;
        self.tempo_preview.start_scene(voice);
        Ok(control)
    }
    pub(crate) fn audition_phrase(
        &self,
        pattern: &crate::sampler::phrase::Pattern,
        bars: u32,
    ) -> Result<(), String> {
        if !self.preview_route_available() {
            return Err("Select a separate headphone output first.".into());
        }
        let voice = crate::sampler::phrase::Audition::new(self.sampler(), pattern, bars)?;
        self.tempo_preview.start_phrase(voice);
        Ok(())
    }
    pub(crate) fn stop_tempo_preview(&self) {
        self.tempo_preview.stop();
    }
    pub fn rendered_frames(&self) -> u64 {
        self.render_clock.completed.load(Ordering::Acquire)
    }
    pub(crate) fn remix_material(&self, id: DeckId) -> Option<crate::live_remix::Material> {
        let deck = self.decks[id.index()].borrow();
        let track = deck.track.as_ref()?;
        Some(crate::live_remix::Material::new(
            track.samples.shared_samples(),
            track.overview.clone(),
            track.samples.sample_rate(),
            track.samples.channels(),
            track.title.clone(),
        ))
    }
    pub(crate) fn remix_matches(&self, id: DeckId, material: &crate::live_remix::Material) -> bool {
        self.decks[id.index()]
            .borrow()
            .track
            .as_ref()
            .is_some_and(|track| Arc::ptr_eq(&material.pcm, &track.samples.shared_samples()))
    }
    pub(crate) fn remix_play(
        &self,
        source: crate::live_remix::Material,
        program: crate::live_remix::render::Program<'_>,
    ) -> Result<Arc<crate::live_remix::render::Position>, String> {
        let (voice, position) = crate::live_remix::render::Voice::new(
            source,
            program,
            self.output_channels,
            self.output_rate,
            self.render_clock.clone(),
        )?;
        self.remix_input.replace(Some(voice));
        Ok(position)
    }
    pub(crate) fn remix_stop(&self) {
        self.remix_input.replace(None);
    }
    pub fn sync_observation(
        &self,
        id: DeckId,
        alignment: crate::phase_sync::Alignment,
    ) -> Option<(f64, u64, f64)> {
        self.sync_observation_with_grids(id, alignment, None)
    }

    /// Observe fresh output positions against the same A/B evidence as the guide command.
    pub(crate) fn sync_observation_with_grids(
        &self,
        id: DeckId,
        alignment: crate::phase_sync::Alignment,
        grids: Option<&[BeatGrid; 2]>,
    ) -> Option<(f64, u64, f64)> {
        let own = self.decks[id.index()].borrow();
        let reference = self.decks[1 - id.index()].borrow();
        let (nominal, own_grid, reference_grid) =
            self.sync_timing(id, &own, &reference, grids).ok()?;
        if !own.playing() || !reference.playing() || own.loop_active || reference.loop_active {
            return None;
        }
        let (a, b) = self.fresh_phase_positions(&own, &reference)?;
        let error = match alignment {
            crate::phase_sync::Alignment::Beat => {
                crate::phase_sync::beat_displacement(*own_grid, a, *reference_grid, b).ok()?
            }
            _ => crate::phase_sync::alignment_displacement(
                *own_grid,
                a,
                *reference_grid,
                b,
                alignment,
            )
            .ok()?,
        };
        Some((error, self.rendered_frames(), nominal))
    }
    pub fn apply_sync_factor(&self, id: DeckId, factor: f64) -> Result<(), String> {
        if factor != 1. && self.censoring(id) {
            return Err("Release Censor before Sync correction".into());
        }
        if !factor.is_finite() || !(0.98..=1.02).contains(&factor) {
            return Err("Sync correction exceeds two percent".into());
        }
        let mut deck = self.decks[id.index()].borrow_mut();
        let track = deck.track.as_ref().ok_or("Load a track first")?;
        if track
            .keylock
            .as_ref()
            .is_some_and(|(prepared, _)| (deck.base_factor - prepared).abs() > 1e-10)
        {
            return Err("Prepare the Keylock base tempo before applying Sync correction".into());
        }
        if factor != 1. && (!deck.playing() || deck.loop_active || deck.nudge != 0) {
            return Err("Sync correction requires playing without loops or nudge".into());
        }
        let rate = track.samples.sample_rate();
        let requested = deck.base_factor * (1. + f64::from(deck.nudge) / 10_000.) * factor;
        let speed = PlaybackSpeed::new(requested, rate)?;
        if deck.sync_factor == factor && factor == 1. {
            return Ok(());
        }
        let region = if deck.loop_active {
            deck.loop_region
        } else {
            None
        };
        if factor == 1. {
            deck.render.as_ref().unwrap().publish(
                speed.output_rate().get(),
                deck.playing(),
                region,
                None,
            );
        } else {
            let neutral = PlaybackSpeed::bent(deck.base_factor, deck.nudge, rate)?;
            let until = self
                .rendered_frames()
                .checked_add(u64::from(self.output_rate).div_ceil(10))
                .ok_or("Sync clock deadline overflow")?;
            deck.render.as_ref().unwrap().publish_sync(
                speed.output_rate().get(),
                neutral.output_rate().get(),
                until,
                deck.playing(),
                region,
            );
        }
        deck.speed = Some(speed);
        deck.sync_factor = factor;
        Ok(())
    }
    pub fn set_speed(&self, id: DeckId, factor: f64) -> Result<(), String> {
        let nudge = self.decks[id.index()].borrow().nudge;
        self.set_rate_state(id, factor, nudge)
    }
    pub fn set_nudge(&self, id: DeckId, direction: i32) -> Result<(), String> {
        if !(-1..=1).contains(&direction) {
            return Err("Nudge direction must be -1, 0 or 1".into());
        }
        let base = {
            let deck = self.decks[id.index()].borrow();
            if direction == 0 && deck.track.is_none() {
                return Ok(());
            }
            if direction != 0 && !deck.playing() {
                return Err("Play the deck before nudging".into());
            }
            deck.base_factor
        };
        self.set_rate_state(id, base, direction * 200)
    }
    /// Apply a transient CDJ rim bend without changing the saved pitch fader.
    pub(crate) fn set_jog_bend(&self, id: DeckId, ratio: f64) -> Result<(), String> {
        if !ratio.is_finite() || ratio.abs() > 0.5 {
            return Err("Jog bend exceeds 50%".into());
        }
        let base = {
            let deck = self.decks[id.index()].borrow();
            if !deck.playing() {
                return Err("Play the deck before nudging".into());
            }
            deck.base_factor
        };
        // Round the limits inward so an extreme pitch fader cannot push the
        // output beyond the engine's supported range, even by one basis point.
        let min = ((0.5 / base - 1.) * 10_000.).ceil() as i32;
        let max = ((2.0 / base - 1.) * 10_000.).floor() as i32;
        let bps = ((ratio * 10_000.).round() as i32).clamp(min, max);
        self.set_rate_state(id, base, bps)
    }
    fn reset_nudge_for_replacement(&self, id: DeckId) {
        let mut deck = self.decks[id.index()].borrow_mut();
        if let Some(track) = &deck.track {
            deck.speed = Some(
                PlaybackSpeed::new(deck.base_factor, track.samples.sample_rate())
                    .expect("Base speed was validated"),
            );
        }
        deck.nudge = 0;
        deck.sync_factor = 1.;
    }
    fn set_rate_state(&self, id: DeckId, factor: f64, nudge: i32) -> Result<(), String> {
        let mut deck = self.decks[id.index()].borrow_mut();
        let track = deck.track.as_ref().ok_or("Load a track first")?;
        if let Some((prepared, _)) = &track.keylock {
            if (factor - prepared).abs() > 1e-10 {
                return Err("Prepare the requested Keylock tempo first".into());
            }
        }
        let speed = PlaybackSpeed::bent(factor, nudge, track.samples.sample_rate())?;
        if deck.base_factor == factor && deck.nudge == nudge && deck.sync_factor == 1. {
            return Ok(());
        }
        let region = if deck.loop_active {
            deck.loop_region
        } else {
            None
        };
        deck.render.as_ref().expect("Loaded deck renderer").publish(
            speed.output_rate().get(),
            deck.playing(),
            region,
            None,
        );
        deck.speed = Some(speed);
        deck.base_factor = factor;
        deck.nudge = nudge;
        deck.sync_factor = 1.;
        Ok(())
    }
    // Manual-loop commands run on the control plane.
    /// Move one boundary by 1ms per relative unit (at least one source frame).
    /// Clamp to a nonempty loop and preserve transport. An active playhead excluded
    /// by the new bounds returns to In; updates reuse the existing renderer.
    pub fn adjust_loop_edge(&self, id: DeckId, edge: LoopEdge, steps: i32) -> Result<(), String> {
        if steps == 0 || !(-64..=63).contains(&steps) {
            return Err("Invalid loop jog movement".into());
        }
        if self.output_failed() || self.platter_touched(id) {
            return Err("Release scratch and restore audio before editing a loop".into());
        }
        let (region, active, frame, frames, rate) = {
            let deck = self.decks[id.index()].borrow();
            let track = deck.track.as_ref().ok_or("Load a track first")?;
            if deck.nudge != 0 || deck.sync_factor != 1. {
                return Err("Release nudge and Sync before editing a loop".into());
            }
            (
                deck.loop_region.ok_or("Set valid Loop In/Out first")?,
                deck.loop_active,
                deck.render.as_ref().unwrap().frame(),
                track.samples.frames(),
                track.samples.sample_rate(),
            )
        };
        let delta = ((i128::from(steps.abs()) * i128::from(rate) + 500) / 1000).max(1)
            * i128::from(steps.signum());
        let next = match edge {
            LoopEdge::In => FrameLoop {
                start: (region.start as i128 + delta).clamp(0, region.end as i128 - 1) as usize,
                end: region.end,
            },
            LoopEdge::Out => FrameLoop {
                start: region.start,
                end: (region.end as i128 + delta).clamp(region.start as i128 + 1, frames as i128)
                    as usize,
            },
        };
        FrameLoop::new(next.start, next.end, frames)?;
        if next != region {
            let seek = (active && (frame < next.start || frame >= next.end)).then_some(next.start);
            self.apply_loop_region(id, next, active, seek)?;
        }
        Ok(())
    }
    pub fn set_loop_in(&self, id: DeckId, position: Duration) -> Result<(), String> {
        let snapshot = self.snapshot(id);
        let rate = self.decks[id.index()]
            .borrow()
            .track
            .as_ref()
            .ok_or("Load a track first")?
            .samples
            .sample_rate();
        if position >= snapshot.duration {
            return Err("Loop In must be before track end".into());
        }
        if self.decks[id.index()].borrow().loop_active {
            self.exit_loop(id)?;
        }
        let mut deck = self.decks[id.index()].borrow_mut();
        deck.loop_in = Some(frame_at(position, rate));
        deck.loop_region = None;
        Ok(())
    }
    pub fn set_loop_out(&self, id: DeckId, position: Duration) -> Result<(), String> {
        let region = {
            let deck = self.decks[id.index()].borrow();
            let track = deck.track.as_ref().ok_or("Load a track first")?;
            if position > track.duration() {
                return Err("Loop Out exceeds track end".into());
            }
            // Duration can truncate a fractional nanosecond at EOF; map that exact end to all frames.
            let end = if position == track.duration() {
                track.samples.frames()
            } else {
                frame_at(position, track.samples.sample_rate())
            };
            FrameLoop::new(
                deck.loop_in.ok_or("Set Loop In first")?,
                end,
                track.samples.frames(),
            )?
        };
        if self.decks[id.index()].borrow().loop_active {
            self.exit_loop(id)?;
        }
        self.decks[id.index()].borrow_mut().loop_region = Some(region);
        Ok(())
    }
    /// Load saved boundaries atomically. Activation remains an explicit separate command.
    pub fn restore_loop(&self, id: DeckId, start: Duration, end: Duration) -> Result<(), String> {
        let region = {
            let deck = self.decks[id.index()].borrow();
            let track = deck.track.as_ref().ok_or("Load a track first")?;
            if start >= end || start >= track.duration() || end > track.duration() {
                return Err("Saved loop is outside the loaded track".into());
            }
            let end_frame = if end == track.duration() {
                track.samples.frames()
            } else {
                frame_at(end, track.samples.sample_rate())
            };
            FrameLoop::new(
                frame_at(start, track.samples.sample_rate()),
                end_frame,
                track.samples.frames(),
            )?
        };
        self.exit_loop(id)?;
        let mut deck = self.decks[id.index()].borrow_mut();
        deck.loop_in = Some(region.start);
        deck.loop_region = Some(region);
        Ok(())
    }
    pub fn auto_loop(&self, id: DeckId, eighths: u16, snap: bool) -> Result<(), String> {
        let position = self.snapshot(id).position;
        let region = {
            let deck = self.decks[id.index()].borrow();
            let track = deck.track.as_ref().ok_or("Load a track first")?;
            let grid = deck
                .grid
                .ok_or("Save a manual beatgrid before using Auto Loop")?;
            let start = if snap {
                grid.nearest_beat_frame(position, track.samples.sample_rate())?
            } else {
                deck.render.as_ref().unwrap().frame()
            };
            FrameLoop::from_beats(
                start,
                eighths,
                grid.bpm(),
                track.samples.sample_rate(),
                track.samples.frames(),
            )?
        };
        self.apply_loop_region(id, region, true, Some(region.start))
    }
    /// Activate a four-bar loop from the current (optionally beat-snapped) source position.
    pub fn four_bar_loop(&self, id: DeckId, snap: bool) -> Result<(), String> {
        let position = self.snapshot(id).position;
        let region = {
            let deck = self.decks[id.index()].borrow();
            let track = deck.track.as_ref().ok_or("Load a track first")?;
            let grid = deck
                .grid
                .ok_or("Save a manual beatgrid before using Auto Loop")?;
            let rate = track.samples.sample_rate();
            let start = if snap {
                grid.nearest_beat_frame(position, rate)?
            } else {
                deck.render.as_ref().unwrap().frame()
            };
            let end = grid.four_bar_end_frame(frame_time(start, rate), rate)?;
            FrameLoop::new(start, end, track.samples.frames())?
        };
        self.apply_loop_region(id, region, true, Some(region.start))
    }
    pub fn resize_loop(&self, id: DeckId, double: bool) -> Result<(), String> {
        let (region, active) = {
            let deck = self.decks[id.index()].borrow();
            let track = deck.track.as_ref().ok_or("Load a track first")?;
            (
                deck.loop_region
                    .ok_or("Set Loop In/Out first")?
                    .resized(double, track.samples.frames())?,
                deck.loop_active,
            )
        };
        self.apply_loop_region(id, region, active, None)
    }
    fn apply_loop_region(
        &self,
        id: DeckId,
        region: FrameLoop,
        active: bool,
        seek: Option<usize>,
    ) -> Result<(), String> {
        let mut deck = self.decks[id.index()].borrow_mut();
        if active {
            let track = deck.track.as_ref().ok_or("Load a track first")?;
            let target = seek.map(|frame| SeekFrame {
                time: frame_time(frame, track.samples.sample_rate()),
                frame,
            });
            let speed =
                PlaybackSpeed::bent(deck.base_factor, deck.nudge, track.samples.sample_rate())?;
            deck.render.as_ref().unwrap().publish(
                speed.output_rate().get(),
                deck.playing(),
                Some(region),
                target,
            );
            deck.speed = Some(speed);
            deck.sync_factor = 1.;
        }
        deck.loop_in = Some(region.start);
        deck.loop_region = Some(region);
        deck.loop_active = active;
        Ok(())
    }
    pub fn activate_loop(&self, id: DeckId) -> Result<(), String> {
        self.engage_loop(id, false)
    }
    pub fn reloop(&self, id: DeckId) -> Result<(), String> {
        self.engage_loop(id, true)
    }
    fn engage_loop(&self, id: DeckId, restart: bool) -> Result<(), String> {
        let mut deck = self.decks[id.index()].borrow_mut();
        let track = deck.track.as_ref().ok_or("Load a track first")?;
        let region = deck.loop_region.ok_or("Set valid Loop In/Out first")?;
        let render = deck.render.as_ref().unwrap();
        let frame = render.frame();
        let target = (restart || frame < region.start || frame >= region.end).then(|| SeekFrame {
            time: frame_time(region.start, track.samples.sample_rate()),
            frame: region.start,
        });
        let speed = PlaybackSpeed::bent(deck.base_factor, deck.nudge, track.samples.sample_rate())?;
        render.publish(
            speed.output_rate().get(),
            deck.playing(),
            Some(region),
            target,
        );
        deck.speed = Some(speed);
        deck.sync_factor = 1.;
        deck.loop_active = true;
        Ok(())
    }
    pub fn exit_loop(&self, id: DeckId) -> Result<(), String> {
        let mut deck = self.decks[id.index()].borrow_mut();
        if !deck.loop_active {
            return Ok(());
        }
        let speed = PlaybackSpeed::new(
            deck.base_factor,
            deck.track.as_ref().unwrap().samples.sample_rate(),
        )?;
        deck.render.as_ref().unwrap().publish(
            speed.output_rate().get(),
            deck.playing(),
            None,
            None,
        );
        deck.loop_active = false;
        deck.nudge = 0;
        deck.sync_factor = 1.;
        deck.speed = Some(speed);
        Ok(())
    }
    pub fn load_a(&self, path: &Path) -> Result<(), Box<dyn Error>> {
        self.try_install(DeckId::A, PreparedTrack::open(path)?)?;
        Ok(())
    }
    pub fn load_b(&self, path: &Path) -> Result<(), Box<dyn Error>> {
        self.try_install(DeckId::B, PreparedTrack::open(path)?)?;
        Ok(())
    }
    pub fn play(&self, id: DeckId) {
        if self.output_failed() {
            return;
        }
        let _ = self.apply_sync_factor(id, 1.);
        let restart = {
            let deck = self.decks[id.index()].borrow();
            deck.track.is_some()
                && deck.track.as_ref().is_some_and(|t| {
                    deck.render
                        .as_ref()
                        .is_some_and(|r| r.position() >= t.duration())
                })
        };
        if restart {
            self.cue(id);
        }
        let deck = self.decks[id.index()].borrow();
        if let Some(render) = &deck.render {
            render.publish(
                deck.speed.unwrap().output_rate().get(),
                true,
                if deck.loop_active {
                    deck.loop_region
                } else {
                    None
                },
                None,
            );
            render.output_enabled.store(true, Ordering::Release);
        }
    }
    pub fn pause(&self, id: DeckId) {
        let mut deck = self.decks[id.index()].borrow_mut();
        if let Some(track) = &deck.track {
            let speed = PlaybackSpeed::new(deck.base_factor, track.samples.sample_rate())
                .expect("Validated base rate");
            let render = deck.render.as_ref().unwrap();
            render.publish(
                speed.output_rate().get(),
                false,
                if deck.loop_active {
                    deck.loop_region
                } else {
                    None
                },
                None,
            );
            render.output_enabled.store(false, Ordering::Release);
            deck.speed = Some(speed);
            deck.nudge = 0;
            deck.sync_factor = 1.;
        }
    }
    pub fn cue(&self, id: DeckId) {
        let (track, grid) = {
            let deck = self.decks[id.index()].borrow();
            (deck.track.clone(), deck.grid)
        };
        if let Some(track) = track {
            let source = track.samples.clone();
            self.reset_nudge_for_replacement(id);
            self.replace_source(id, track, source, Duration::ZERO, false, grid);
        }
    }
    #[cfg(test)]
    fn set_grid_here(&self, id: DeckId, bpm: f64) -> Result<(), String> {
        let position = self.snapshot(id).position;
        let grid = crate::beatgrid::BeatGrid::new(bpm, position)?;
        self.set_grid(id, Some(grid))
    }
    pub fn set_grid(
        &self,
        id: DeckId,
        grid: Option<crate::beatgrid::BeatGrid>,
    ) -> Result<(), String> {
        let mut deck = self.decks[id.index()].borrow_mut();
        if deck.track.is_none() {
            return Err("Load a track before setting its grid".into());
        }
        if let Some(grid) = grid {
            grid.validate_duration(deck.track.as_ref().unwrap().duration())?;
        }
        if let Some(render) = &deck.render {
            render.cancel_trigger();
        }
        deck.grid = grid;
        Ok(())
    }
    #[cfg(test)]
    fn clear_grid(&self, id: DeckId) {
        self.decks[id.index()].borrow_mut().grid = None;
    }
    /// Access the current deck's post-EQ, pre-fader signal for live analysis.
    pub(crate) fn spectrum_tap(&self, id: DeckId) -> Option<Arc<crate::peak_meter::ChannelMeter>> {
        self.decks[id.index()].borrow().meter.clone()
    }

    /// Share the loaded source with a bounded offline visual analysis job.
    pub(crate) fn waveform_source(&self, id: DeckId) -> Option<(Arc<Vec<f32>>, usize, u32)> {
        let deck = self.decks[id.index()].borrow();
        let pcm = &deck.track.as_ref()?.samples;
        Some((
            pcm.shared_samples(),
            usize::from(pcm.channels()),
            pcm.sample_rate(),
        ))
    }

    pub(crate) fn display_timing(&self, id: DeckId) -> DeckTiming {
        let deck = self.decks[id.index()].borrow();
        let duration = deck
            .track
            .as_ref()
            .map_or(Duration::ZERO, PreparedTrack::duration);
        DeckTiming {
            playing: deck.playing(),
            position: deck
                .render
                .as_ref()
                .map_or(Duration::ZERO, |r| r.position())
                .min(duration),
            grid: deck.grid,
            tempo: deck.track.as_ref().and_then(|track| track.tempo),
            loop_active: deck.loop_active,
            effective_speed: deck.actual_speed(),
        }
    }

    pub fn snapshot(&self, id: DeckId) -> DeckSnapshot {
        let deck = self.decks[id.index()].borrow();
        let duration = deck
            .track
            .as_ref()
            .map_or(Duration::ZERO, PreparedTrack::duration);
        let position = deck
            .render
            .as_ref()
            .map_or(Duration::ZERO, |r| r.position())
            .min(duration);
        DeckSnapshot {
            path: deck.track.as_ref().map(|t| Arc::clone(&t.path)),
            title: deck
                .track
                .as_ref()
                .map_or_else(|| "No track loaded".into(), |t| t.title.clone()),
            loaded: deck.track.is_some(),
            playing: deck.playing(),
            position,
            duration,
            overview: deck.track.as_ref().map(|t| Arc::clone(&t.overview)),
            detail: deck.track.as_ref().map(|t| Arc::clone(&t.detail)),
            grid: deck.grid,
            tempo: deck.track.as_ref().and_then(|track| track.tempo),
            loop_in: deck.track.as_ref().and_then(|t| {
                deck.loop_in
                    .map(|frame| frame_time(frame, t.samples.sample_rate()))
            }),
            loop_out: deck.track.as_ref().and_then(|t| {
                deck.loop_region
                    .map(|region| frame_time(region.end, t.samples.sample_rate()).min(t.duration()))
            }),
            loop_active: deck.loop_active,
            nudge_direction: deck.nudge.signum(),
            requested_speed: deck.base_factor,
            effective_speed: deck.actual_speed(),
            sync_factor: if deck.render.as_ref().is_some_and(|r| r.sync_expired()) {
                1.
            } else {
                deck.sync_factor
            },
        }
    }
    /// Returns the latest complete producer window, not device/current freshness.
    pub fn output_peak(&self) -> Option<f32> {
        crate::peak_meter::PeakAccumulator::read_peak(&self.render_clock.peak_window)
    }
    /// Latest complete post-fader/FX stereo master peak, excluding auxiliary/cue lanes.
    pub fn master_peak(&self) -> Option<f32> {
        crate::peak_meter::PeakAccumulator::read_peak(&self.render_clock.master_peak_window)
    }
    pub fn channel_peak(&self, id: DeckId) -> Option<f32> {
        self.decks[id.index()]
            .borrow()
            .meter
            .as_ref()
            .and_then(|m| m.peak())
    }
    pub fn channel_clipped(&self, id: DeckId) -> bool {
        self.clip_latches[id.index()].active()
    }
    pub fn clear_channel_clip(&self, id: DeckId) {
        self.clip_latches[id.index()].clear();
    }
    #[cfg(test)]
    pub fn output_volumes(&self) -> (f32, f32) {
        (self.mix_controls[0].gain(), self.mix_controls[1].gain())
    }
    pub fn set_levels(&self, levels: MixerLevels) {
        self.levels.set(levels);
        self.publish_mixer_gains(false);
    }
    fn publish_mixer_gains(&self, smooth: bool) {
        // The cut uses the incoming channel's endpoint, including strip
        // level, mute and solo. No mixer work or gain writes on the audio thread.
        for (i, control) in self.mix_controls.iter().enumerate() {
            control.set_cut_gain(self.routed_gains_at(i as f32)[i]);
        }
        for (control, gain) in self
            .mix_controls
            .iter()
            .chain(&self.extra.mix)
            .zip(self.routed_gains())
        {
            if smooth {
                control.set_smooth_gain(gain);
            } else {
                control.set_gain(gain);
            }
        }
    }
    pub fn headphone_cue(&self, id: DeckId) -> bool {
        self.cue_enabled[id.index()].get()
    }
    pub fn set_headphone_cue(&self, id: DeckId, enabled: bool) -> Result<(), String> {
        if enabled
            && self.decks.iter().any(|d| {
                d.borrow()
                    .track
                    .as_ref()
                    .is_some_and(|t| t.samples.channels() > 2)
            })
        {
            return Err(
                "Independent headphone cue currently supports mono/stereo tracks only".into(),
            );
        }
        let any = enabled
            || self.any_stem_cue()
            || self.cue_enabled[1 - id.index()].get()
            || self.extra.mix.iter().any(|c| c.cue())
            || self.monitor_settings.get().mix > 0.
            || self.monitor_settings.get().split;
        self.output_routing.set_cue_enabled(any)?;
        for control in self.mix_controls.iter().chain(&self.extra.mix) {
            control.set_monitor_mode(any);
        }
        self.mix_controls[id.index()].set_cue(enabled);
        self.cue_enabled[id.index()].set(enabled);
        Ok(())
    }
    pub fn monitor_settings(&self) -> crate::output_routing::MonitorSettings {
        self.monitor_settings.get()
    }
    pub(crate) fn stem_channels_supported(&self, id: DeckId) -> bool {
        self.decks[id.index()]
            .borrow()
            .track
            .as_ref()
            .is_some_and(|t| t.samples.channels() <= 2)
    }
    /// Share the exact already-decoded samples for the verified live profile.
    /// No copying or resampling on the UI or audio thread.
    pub(crate) fn demand_pcm(&self, id: DeckId) -> Option<Arc<Vec<f32>>> {
        let deck = self.decks[id.index()].borrow();
        let track = deck.track.as_ref()?;
        let render = deck.render.as_ref()?;
        (render.frame() < track.samples.frames()
            && !render.censoring()
            && !render.scratching()
            && render.active_pad_token() == 0
            && track.samples.channels() == 2
            && track.samples.sample_rate() == crate::stem_control::RATE
            && track.disk_stamp.is_some())
        .then(|| track.samples.shared_samples())
    }
    pub(crate) fn stem_disk_stamp(&self, id: DeckId) -> Option<crate::stem_control::DeckSource> {
        self.decks[id.index()].borrow().track.as_ref()?.disk_stamp
    }
    pub(crate) fn stem_control(&self, id: DeckId) -> Option<Arc<crate::stem_control::Control>> {
        self.decks[id.index()]
            .borrow()
            .render
            .as_ref()
            .map(|r| r.stems.clone())
    }
    fn any_stem_cue(&self) -> bool {
        [DeckId::A, DeckId::B]
            .into_iter()
            .any(|id| self.stem_control(id).is_some_and(|s| s.cued()))
    }
    /// Recompute all shared headphone reservations on the control plane.
    /// Until then the normal eject/replace path still sees the requested PFL.
    pub(crate) fn release_failed_stems(&self) {
        for id in [DeckId::A, DeckId::B] {
            let Some(control) = self.stem_control(id) else {
                continue;
            };
            if control.active() && control.failed() {
                let mut mix = control.mix();
                mix.enabled = false;
                mix.cue = 0;
                // Keep the reservation for another poll if routing cannot change.
                let _ = self.set_stem_mix(id, mix);
            }
        }
    }
    pub(crate) fn set_stem_mix(
        &self,
        id: DeckId,
        mut mix: crate::stem_control::Mix,
    ) -> Result<(), String> {
        let control = self
            .stem_control(id)
            .ok_or("Load a track on the source deck.")?;
        if !mix.valid() {
            return Err("Invalid stem settings.".into());
        }
        if mix.enabled && !self.stem_channels_supported(id) {
            return Err("Stem mixing supports mono and stereo source tracks.".into());
        }
        let releasing = mix.releases_only(control.mix());
        if mix.enabled && !releasing && control.failed() {
            return Err("Stem read failed. Check the cache and reload the deck.".into());
        }
        if mix.enabled
            && !releasing
            && control.audio.get().is_none()
            && !control
                .preview_position(
                    self.snapshot(id).position.as_secs_f64() * f64::from(crate::stem_control::RATE),
                    self.keylock_factor(id).is_some(),
                )
                .is_some_and(|(_, ready)| ready)
        {
            return Err("Load prepared stems for this deck.".into());
        }
        if !mix.enabled {
            mix.cue = 0;
        }
        if mix.cue != 0
            && (!self.preview_route_available()
                || self.decks.iter().any(|d| {
                    d.borrow()
                        .track
                        .as_ref()
                        .is_some_and(|t| t.samples.channels() > 2)
                }))
        {
            return Err(
                "Stem cue requires a separate headphone pair and mono/stereo decks.".into(),
            );
        }
        let other = if id == DeckId::A {
            DeckId::B
        } else {
            DeckId::A
        };
        let monitor = mix.cue != 0
            || self.stem_control(other).is_some_and(|s| s.cued())
            || self.cue_enabled.iter().any(Cell::get)
            || self.extra.mix.iter().any(|c| c.cue())
            || self.monitor_settings.get().mix > 0.
            || self.monitor_settings.get().split;
        self.output_routing.set_cue_enabled(monitor)?;
        for ch in self.mix_controls.iter().chain(&self.extra.mix) {
            ch.set_monitor_mode(monitor);
        }
        control.set(mix);
        Ok(())
    }
    pub fn restore_monitor_state(
        &self,
        preferences: crate::output_preferences::MonitorPreferences,
    ) -> Result<(), String> {
        preferences.settings().validate()?;
        let active = preferences.split
            || preferences.mix > 0.
            || preferences.cues.into_iter().any(|v| v)
            || self.extra.mix.iter().any(|c| c.cue())
            || self.any_stem_cue();
        if self.output_channels < 4 {
            return Err("Monitor preferences require at least four output channels".into());
        }
        if active
            && self.decks.iter().any(|d| {
                d.borrow()
                    .track
                    .as_ref()
                    .is_some_and(|t| t.samples.channels() > 2)
            })
        {
            return Err("Saved monitor preferences require mono/stereo tracks".into());
        }
        self.output_routing.set_cue_enabled(active)?;
        self.output_routing.set_monitor(preferences.settings());
        for extra in &self.extra.mix {
            extra.set_monitor_mode(active);
        }
        for (index, selected) in preferences.cues.into_iter().enumerate() {
            self.mix_controls[index].set_monitor_mode(active);
            self.mix_controls[index].set_cue(selected);
            self.cue_enabled[index].set(selected);
        }
        self.monitor_settings.set(preferences.settings());
        Ok(())
    }
    pub fn set_monitor_settings(
        &self,
        settings: crate::output_routing::MonitorSettings,
    ) -> Result<(), String> {
        settings.validate()?;
        if self.output_channels < 4 {
            return Err("Monitor controls require at least four output channels".into());
        }
        if (settings.split || settings.mix > 0.)
            && self.decks.iter().any(|d| {
                d.borrow()
                    .track
                    .as_ref()
                    .is_some_and(|t| t.samples.channels() > 2)
            })
        {
            return Err(
                "Independent headphone monitor currently supports mono/stereo tracks only".into(),
            );
        }
        let active = settings.split
            || settings.mix > 0.
            || self.cue_enabled.iter().any(Cell::get)
            || self.extra.mix.iter().any(|c| c.cue())
            || self.any_stem_cue();
        self.output_routing.set_cue_enabled(active)?;
        for control in self.mix_controls.iter().chain(&self.extra.mix) {
            control.set_monitor_mode(active);
        }
        self.output_routing.set_monitor(settings);
        self.monitor_settings.set(settings);
        Ok(())
    }
    pub fn eq_settings(&self, id: DeckId) -> crate::mixer_dsp::EqSettings {
        self.eq_settings[id.index()].get()
    }
    #[cfg(test)]
    pub fn fx_settings(&self, id: DeckId) -> crate::delay_fx::DelaySettings {
        self.fx_slot(id, 0).delay
    }
    pub fn fx_slot(&self, id: DeckId, slot: usize) -> crate::fx_chain::Slot {
        self.fx_settings[id.index()][slot].get()
    }
    #[cfg(test)]
    pub fn set_fx(
        &self,
        id: DeckId,
        settings: crate::delay_fx::DelaySettings,
    ) -> Result<(), String> {
        self.set_fx_slot(
            id,
            0,
            crate::fx_chain::Slot {
                delay: settings,
                ..Default::default()
            },
        )
    }
    /// Validate the complete slot before publishing either processor's bounded settings.
    pub fn set_fx_slot(
        &self,
        id: DeckId,
        slot: usize,
        value: crate::fx_chain::Slot,
    ) -> Result<(), String> {
        if slot >= 3 {
            return Err("FX slot must be1-3".into());
        }
        value.validate()?;
        if self.fx_slot(id, slot) != value {
            self.fx_controls[id.index()][slot].publish(value);
            self.fx_settings[id.index()][slot].set(value);
        }
        Ok(())
    }
    pub fn set_eq(&self, id: DeckId, settings: crate::mixer_dsp::EqSettings) -> Result<(), String> {
        if !settings.valid() {
            return Err(
                "Mixer requires finite trim -12..12 dB, bands -24..12 dB and filter -1..1".into(),
            );
        }
        if settings != self.eq_settings(id) {
            self.eq_controls[id.index()].publish(settings);
            self.eq_settings[id.index()].set(settings);
        }
        Ok(())
    }
    pub fn wait_for_end(&self) {
        // EOF renderers remain installed for race-free seeks/restart. Their queues never end.
        // This is a control-thread wait for source frames handed to the output graph;
        // physical device drain/latency is not inferred from producer completion.
        while self.decks.iter().any(|deck| {
            let deck = deck.borrow();
            deck.track
                .as_ref()
                .zip(deck.render.as_ref())
                .is_some_and(|(track, render)| render.position() < track.duration())
        }) {
            self.collect_retired();
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

pub fn play_file(path: &Path) -> Result<(), Box<dyn Error>> {
    let engine = DualDeckEngine::open_default()?;
    engine.load_a(path)?;
    engine.set_levels(MixerLevels {
        crossfader: 0.0,
        ..MixerLevels::default()
    });
    engine.play(DeckId::A);
    engine.wait_for_end();
    Ok(())
}
pub fn mix_files(a: &Path, b: &Path) -> Result<(), Box<dyn Error>> {
    let engine = DualDeckEngine::open_default()?;
    engine.load_a(a)?;
    engine.load_b(b)?;
    engine.play(DeckId::A);
    engine.play(DeckId::B);
    engine.wait_for_end();
    Ok(())
}

#[cfg(test)]
pub(crate) use tests::render_bench::measure as measure_two_decks;

#[cfg(test)]
mod tests {
    #[test]
    fn direct_deck_gate_freezes_source_and_applies_transport_at_frame_boundaries() {
        let pulls = Cell::new(0);
        let source =
            rodio::buffer::SamplesBuffer::new(4, 48_000, vec![1., 2., 3., 4., 5., 6., 7., 8.])
                .periodic_access(Duration::ZERO, |_| pulls.set(pulls.get() + 1));
        let render = RenderControl::new(
            48_000,
            false,
            None,
            SeekFrame {
                time: Duration::ZERO,
                frame: 0,
            },
            RenderFormat {
                source_rate: 48_000,
                output_rate: 48_000,
                frames: 2,
            },
        );
        let released = Arc::new(AtomicBool::new(false));
        let mut output = DeckOutput {
            source,
            render: Arc::clone(&render),
            enabled_frame: false,
            muted_seek_frame: false,
            channel: 0,
            channels: 4,
            sample_rate: 48_000,
            _retirement: SourceRetirement(Arc::clone(&released)),
        };
        let heap = crate::test_alloc::measured_heap(|| {
            assert_eq!(output.next(), Some(0.));
            render.output_enabled.store(true, Ordering::Release);
            for _ in 0..3 {
                assert_eq!(output.next(), Some(0.));
            }
            assert_eq!(pulls.get(), 0);

            assert_eq!(output.next(), Some(1.));
            render.output_enabled.store(false, Ordering::Release);
            for value in [2., 3., 4.] {
                assert_eq!(output.next(), Some(value));
            }
            for _ in 0..4 {
                assert_eq!(output.next(), Some(0.));
            }
            assert_eq!(pulls.get(), 4);

            render.output_enabled.store(true, Ordering::Release);
            assert_eq!(output.next(), Some(5.));
            render.output_enabled.store(false, Ordering::Release);
            render.stopped.store(true, Ordering::Release);
            for value in [6., 7., 8.] {
                assert_eq!(output.next(), Some(value));
            }
            assert_eq!(output.next(), None);
        });
        assert_eq!((heap.allocations, heap.deallocations), (0, 0));
        assert_eq!(pulls.get(), 8);
        assert!(!released.load(Ordering::Acquire));
        drop(output);
        assert!(released.load(Ordering::Acquire));
    }

    #[test]
    fn direct_deck_gate_resume_matches_continuous_filtered_audio_and_preserves_meter() {
        let pcm: Vec<i16> = (0..1600)
            .map(|i| ((i * 5791) % 24577 - 12288) as i16)
            .collect();
        let audio = crate::test_support::wav_samples(&pcm, 8_000, 1);
        let render = |pause: bool| {
            let (mixer, mut output) = rodio::mixer::mixer(4, 8_000);
            let engine = DualDeckEngine::from_mixer(mixer, 4, 8_000);
            engine
                .set_eq(
                    DeckId::A,
                    crate::mixer_dsp::EqSettings {
                        low: 5.0,
                        filter: -0.6,
                        ..Default::default()
                    },
                )
                .unwrap();
            engine.load_a(audio.path()).unwrap();
            engine.play(DeckId::A);
            output.by_ref().take(420 * 4).for_each(drop);
            let before = engine.snapshot(DeckId::A).position;
            assert!(before > Duration::ZERO);
            let peak = engine.channel_peak(DeckId::A).unwrap();
            assert!(peak > 0.0);
            if pause {
                engine.pause(DeckId::A);
                // More than a complete channel-meter window of silent output.
                for _ in 0..480 * 4 {
                    assert_eq!(output.next(), Some(0.0));
                }
                assert_eq!(engine.snapshot(DeckId::A).position, before);
                assert_eq!(engine.channel_peak(DeckId::A), Some(peak));
                engine.play(DeckId::A);
            }
            output.take(80 * 4).map(f32::to_bits).collect::<Vec<_>>()
        };
        let continuous = render(false);
        assert_eq!(continuous.len(), 80 * 4);
        assert!(continuous.windows(2).any(|s| s[0] != s[1]));
        assert_eq!(render(true), continuous);
    }

    #[test]
    fn terminal_seek_mutes_filtered_master_and_headphone_channels() {
        let (mixer, mut output) = rodio::mixer::mixer(4, 48_000);
        let engine = DualDeckEngine::from_mixer(mixer, 4, 48_000);
        let file = wav_file(8192, 4800);
        engine.load_a(file.path()).unwrap();
        engine
            .set_eq(
                DeckId::A,
                crate::mixer_dsp::EqSettings {
                    filter: -0.6,
                    ..Default::default()
                },
            )
            .unwrap();
        engine.set_headphone_cue(DeckId::A, true).unwrap();
        engine.play(DeckId::A);
        output.by_ref().take(480 * 4).for_each(drop);
        for _ in 0..4 {
            assert!(output.next().unwrap().abs() > 0.01);
        }
        engine.seek_percent(DeckId::A, 100.).unwrap();
        for _ in 0..8 {
            assert_eq!(output.next(), Some(0.0));
        }
    }

    #[test]
    fn selected_file_loading_profile() {
        let paths = crate::test_support::benchmark_paths(std::env::var_os("DRDJ_LOAD_BENCH_FILES"));
        for path in paths {
            let start = std::time::Instant::now();
            let cancel = crate::cancellation::Cancellation::default();
            let (_, channels, rate, samples) =
                decode_pcm(&path, 64 * 1024 * 1024, &cancel).unwrap();
            let decode = start.elapsed();
            let stage = std::time::Instant::now();
            let overview = crate::waveform::peak_overview(&samples, channels);
            let overview_time = stage.elapsed();
            let stage = std::time::Instant::now();
            let detail = crate::waveform::DetailPeaks::new(&samples, channels, rate);
            let detail_time = stage.elapsed();
            let stage = std::time::Instant::now();
            let tempo = crate::tempo::estimate(&samples, channels, rate);
            let tempo_time = stage.elapsed();
            let stage = std::time::Instant::now();
            let metadata = crate::track_metadata::read_cancellable(&path, &cancel).unwrap();
            let metadata_time = stage.elapsed();
            let total = start.elapsed();
            std::hint::black_box((overview, detail, tempo, metadata));
            eprintln!("LOAD_PROFILE path={} rate={} channels={} frames={} decode={:?} overview={:?} detail_and_colors={:?} tempo={:?} metadata={:?} total={:?}", path.display(), rate, channels, samples.len() / usize::from(channels), decode, overview_time, detail_time, tempo_time, metadata_time, total);
        }
    }

    #[test]
    fn split_cue_master_meter_excludes_native_auxiliary_channels() {
        let (mixer, mut output) = rodio::mixer::mixer(4, 48000);
        let engine = DualDeckEngine::from_mixer(mixer, 4, 48000);
        let file =
            crate::test_support::wav_samples(&[4096, 8192, 30000, 30000].repeat(48000), 48000, 4);
        engine.load_a(file.path()).unwrap();
        engine.set_levels(MixerLevels {
            crossfader: 0.,
            channel_a: 1.,
            channel_b: 0.,
        });
        engine.play(DeckId::A);
        output.by_ref().take(12000).for_each(drop);
        assert_eq!(engine.output_peak(), Some(30000. / 32768.));
        assert_eq!(engine.master_peak(), Some(0.25));
    }
    #[test]
    fn split_cue_preserves_fresh_phase_pair_coherence_with_cue_pair_lookahead() {
        let (mixer, mut output) = rodio::mixer::mixer(4, 48000);
        let engine = DualDeckEngine::from_mixer(mixer, 4, 48000);
        let file = wav_file(8192, 192000);
        engine.load_a(file.path()).unwrap();
        engine.load_b(file.path()).unwrap();
        engine.set_headphone_cue(DeckId::B, true).unwrap();
        engine
            .set_monitor_settings(crate::output_routing::MonitorSettings {
                gain: 1.,
                mix: 0.5,
                split: true,
            })
            .unwrap();
        engine.play(DeckId::A);
        engine.play(DeckId::B);
        let start = std::time::Instant::now();
        let pair = |now| {
            engine.fresh_phase_positions_at(
                &engine.decks[0].borrow(),
                &engine.decks[1].borrow(),
                now,
                || now,
            )
        };
        assert!(pair(start).is_none());
        for frame in 1..=300 {
            for channel in 0..4 {
                output.next();
                if let Some((a, b)) = pair(start + Duration::from_micros(frame * 20 + channel)) {
                    assert_eq!(a, b);
                }
            }
            assert!(pair(start + Duration::from_micros(frame * 20 + 4)).is_some());
        }
        engine.set_speed(DeckId::A, 1.1).unwrap();
        assert!(pair(start + Duration::from_millis(7)).is_none());
        output.by_ref().take(4).for_each(drop);
        assert!(pair(start + Duration::from_millis(8)).is_some());
    }
    #[test]
    fn split_cue_engine_mono_stereo_master_isolation_and_realtime_budget() {
        for channels in [1, 2] {
            let a = crate::test_support::wav_samples(
                &if channels == 1 {
                    vec![4096; 48000]
                } else {
                    [4096, 12288].repeat(48000)
                },
                48000,
                channels,
            );
            let b = crate::test_support::wav_samples(
                &if channels == 1 {
                    vec![8192; 48000]
                } else {
                    [16384, -8192].repeat(48000)
                },
                48000,
                channels,
            );
            let (mixer, mut output) = rodio::mixer::mixer(4, 48000);
            let engine = DualDeckEngine::from_mixer(mixer, 4, 48000);
            engine.load_a(a.path()).unwrap();
            engine.load_b(b.path()).unwrap();
            engine.set_levels(MixerLevels {
                crossfader: 0.,
                channel_a: 1.,
                channel_b: 0.,
            });
            engine.set_headphone_cue(DeckId::B, true).unwrap();
            engine
                .set_monitor_settings(crate::output_routing::MonitorSettings {
                    gain: 1.,
                    mix: 0.5,
                    split: true,
                })
                .unwrap();
            engine.play(DeckId::A);
            engine.play(DeckId::B);
            output.by_ref().take(24000).for_each(drop);
            let expected = if channels == 1 {
                [0.125, 0.125, 0.125, 0.0625]
            } else {
                [0.125, 0.375, 0.0625, 0.125]
            };
            for wanted in expected {
                assert!((output.next().unwrap() - wanted).abs() < 1e-6);
            }
            let start = std::time::Instant::now();
            let stats = crate::looping::measured_heap(|| {
                output.by_ref().take(19200).for_each(drop);
            });
            assert_eq!(stats.allocations, 0);
            assert_eq!(stats.reallocations, 0);
            assert_eq!(stats.deallocations, 0);
            let elapsed = start.elapsed();
            eprintln!("Split {channels}-channel source, 100ms block: {elapsed:?}");
            // Debug parallel test scheduling is not an audio deadline benchmark.
            // Run this test explicitly in optimized mode with --test-threads=1.
            if !cfg!(debug_assertions) {
                assert!(
                    elapsed < Duration::from_millis(100),
                    "100ms split render block missed its offline budget"
                );
            }
            engine
                .set_monitor_settings(crate::output_routing::MonitorSettings {
                    gain: 0.,
                    mix: 0.5,
                    split: true,
                })
                .unwrap();
            output.by_ref().take(4000).for_each(drop);
            let frame: Vec<_> = output.by_ref().take(4).collect();
            assert_eq!(&frame[..2], &expected[..2]);
            assert_eq!(&frame[2..], &[0., 0.]);
            assert!(engine.set_output_pair(1).is_err());
            assert!(engine
                .restore_monitor_state(crate::output_preferences::MonitorPreferences {
                    gain: 1.,
                    mix: 0.,
                    cues: [false; 2],
                    split: true
                })
                .is_ok());
            assert!(engine.set_output_pair(1).is_err()); // Split alone still reserves headphones.
        }
        let (mixer, _output) = rodio::mixer::mixer(2, 48000);
        let engine = DualDeckEngine::from_mixer(mixer, 2, 48000);
        let before = engine.monitor_settings();
        assert!(engine
            .set_monitor_settings(crate::output_routing::MonitorSettings {
                gain: 1.,
                mix: 0.,
                split: true
            })
            .is_err());
        assert_eq!(engine.monitor_settings(), before);
        let (mixer, _output) = rodio::mixer::mixer(4, 48000);
        let engine = DualDeckEngine::from_mixer(mixer, 4, 48000);
        let multi =
            crate::test_support::wav_samples(&[4096, 8192, 12288, 16384].repeat(1000), 48000, 4);
        engine.set_output_pair(0).unwrap();
        engine.load_b(multi.path()).unwrap();
        assert!(engine
            .set_monitor_settings(crate::output_routing::MonitorSettings {
                gain: 1.,
                mix: 0.,
                split: true
            })
            .is_err());
        assert_eq!(engine.monitor_settings(), before);
        engine.eject(DeckId::B);
        engine
            .set_monitor_settings(crate::output_routing::MonitorSettings {
                gain: 1.,
                mix: 0.,
                split: true,
            })
            .unwrap();
        assert!(engine.load_a(multi.path()).is_err());
        assert!(!engine.snapshot(DeckId::A).loaded);
        let (mixer, _output) = rodio::mixer::mixer(4, 48000);
        let engine = DualDeckEngine::from_mixer(mixer, 4, 48000);
        engine.set_output_pair(1).unwrap();
        assert!(engine
            .set_monitor_settings(crate::output_routing::MonitorSettings {
                gain: 1.,
                mix: 0.,
                split: true
            })
            .is_err());
        assert_eq!(engine.monitor_settings(), before);
    }
    #[test]
    fn advanced_navigation_loop_jog_clamps_frames_preserves_transport_and_renders_new_region() {
        let data: Vec<_> = (0..1000)
            .flat_map(|i| [(i * 10) as i16, -(i * 10) as i16])
            .collect();
        let file = crate::test_support::wav_samples(&data, 1000, 2);
        let (mixer, mut output) = rodio::mixer::mixer(2, 1000);
        let engine = DualDeckEngine::from_mixer(mixer, 2, 1000);
        engine.load_a(file.path()).unwrap();
        engine.load_b(file.path()).unwrap();
        engine.set_levels(MixerLevels {
            crossfader: 0.,
            channel_a: 1.,
            channel_b: 0.,
        });
        engine
            .restore_loop(
                DeckId::A,
                Duration::from_millis(100),
                Duration::from_millis(200),
            )
            .unwrap();
        let token = engine.renderer_token(DeckId::A).unwrap();
        engine
            .adjust_loop_edge(DeckId::A, LoopEdge::In, 63)
            .unwrap();
        assert_eq!(
            engine.snapshot(DeckId::A).loop_in,
            Some(Duration::from_millis(163))
        );
        engine
            .adjust_loop_edge(DeckId::A, LoopEdge::Out, -64)
            .unwrap();
        assert_eq!(
            engine.snapshot(DeckId::A).loop_out,
            Some(Duration::from_millis(164))
        );
        engine
            .adjust_loop_edge(DeckId::A, LoopEdge::In, 63)
            .unwrap();
        assert_eq!(
            engine.snapshot(DeckId::A).loop_in,
            Some(Duration::from_millis(163))
        );
        assert!(!engine.snapshot(DeckId::A).playing);
        assert!(!engine.snapshot(DeckId::A).loop_active);
        engine.reloop(DeckId::A).unwrap();
        engine.play(DeckId::A);
        // Collapse to a single source frame. Both stereo channels must loop there.
        engine
            .adjust_loop_edge(DeckId::A, LoopEdge::Out, -64)
            .unwrap();
        for _ in 0..20 {
            assert!((output.next().unwrap() - 1630. / 32768.).abs() < 1e-6);
            assert!((output.next().unwrap() + 1630. / 32768.).abs() < 1e-6);
        }
        assert!(engine.snapshot(DeckId::A).playing);
        assert!(engine.snapshot(DeckId::A).loop_active);
        assert!(token.ptr_eq(&engine.renderer_token(DeckId::A).unwrap()));
        assert_eq!(engine.snapshot(DeckId::B).position, Duration::ZERO);
        for _ in 0..20 {
            engine
                .adjust_loop_edge(DeckId::A, LoopEdge::Out, 63)
                .unwrap();
        }
        assert_eq!(
            engine.snapshot(DeckId::A).loop_out,
            Some(Duration::from_secs(1))
        );
        for _ in 0..4 {
            engine
                .adjust_loop_edge(DeckId::A, LoopEdge::In, -64)
                .unwrap();
        }
        assert_eq!(engine.snapshot(DeckId::A).loop_in, Some(Duration::ZERO));
        assert!(engine
            .adjust_loop_edge(DeckId::A, LoopEdge::Out, 64)
            .is_err());
        engine.platter_touch(DeckId::A, true).unwrap();
        let before = engine.snapshot(DeckId::A);
        assert!(engine.adjust_loop_edge(DeckId::A, LoopEdge::In, 1).is_err());
        assert_eq!(engine.snapshot(DeckId::A).loop_in, before.loop_in);
    }
    #[test]
    fn instant_double_shares_pcm_resets_same_source_state_and_preserves_source_and_mix() {
        for target in [DeckId::A, DeckId::B] {
            let source = if target == DeckId::A {
                DeckId::B
            } else {
                DeckId::A
            };
            let (mixer, mut output) = rodio::mixer::mixer(1, 48000);
            let engine = DualDeckEngine::from_mixer(mixer, 1, 48000);
            let file = wav_file(8192, 192000);
            engine
                .try_install(source, PreparedTrack::open(file.path()).unwrap())
                .unwrap();
            engine.set_speed(source, 1.04).unwrap();
            engine
                .seek_position(source, Duration::from_millis(500))
                .unwrap();
            let levels = MixerLevels {
                crossfader: 0.3,
                channel_a: 0.7,
                channel_b: 0.6,
            };
            engine.set_levels(levels);
            engine.instant_double(target).unwrap();
            let pcm = engine.decks[source.index()]
                .borrow()
                .track
                .as_ref()
                .unwrap()
                .samples
                .shared_samples();
            let target_pcm = engine.decks[target.index()]
                .borrow()
                .track
                .as_ref()
                .unwrap()
                .samples
                .shared_samples();
            assert!(Arc::ptr_eq(&pcm, &target_pcm));
            assert!(!engine.snapshot(target).playing);
            engine
                .set_loop_in(target, Duration::from_millis(100))
                .unwrap();
            engine
                .set_loop_out(target, Duration::from_millis(300))
                .unwrap();
            engine.set_speed(target, 0.96).unwrap();
            engine.play(source);
            let before = engine.snapshot(source);
            engine.instant_double(target).unwrap();
            let double = engine.snapshot(target);
            assert!(double.playing);
            assert_eq!(double.position, before.position);
            assert_eq!(double.requested_speed, before.requested_speed);
            assert_eq!(double.loop_in, None);
            assert_eq!(double.loop_out, None);
            assert!(!double.loop_active);
            assert_eq!(engine.output_volumes(), levels.volumes());
            assert_eq!(engine.snapshot(source).position, before.position);
            let audio: Vec<_> = output.by_ref().take(4800).collect();
            assert!(audio.iter().any(|sample| sample.abs() > 0.01));
            assert!(engine.snapshot(target).position > double.position);
        }
    }
    #[test]
    fn instant_double_rejection_preserves_destination() {
        let (mixer, _output) = rodio::mixer::mixer(1, 48000);
        let engine = DualDeckEngine::from_mixer(mixer, 1, 48000);
        let file = wav_file(8192, 192000);
        engine.load_a(file.path()).unwrap();
        let before = engine.snapshot(DeckId::A);
        assert!(engine.instant_double(DeckId::A).is_err());
        assert_eq!(engine.snapshot(DeckId::A).path, before.path);
        engine.load_b(file.path()).unwrap();
        engine.play(DeckId::A);
        assert!(engine.instant_double(DeckId::A).is_err());
        assert!(engine.snapshot(DeckId::A).playing);
        engine.pause(DeckId::A);
        engine.platter_touch(DeckId::B, true).unwrap();
        assert!(engine.instant_double(DeckId::A).is_err());
        engine.platter_touch(DeckId::B, false).unwrap();
        engine.set_loop_in(DeckId::B, Duration::ZERO).unwrap();
        engine
            .set_loop_out(DeckId::B, Duration::from_millis(250))
            .unwrap();
        engine.activate_loop(DeckId::B).unwrap();
        assert!(engine.instant_double(DeckId::A).is_err());
        assert_eq!(engine.snapshot(DeckId::A).path, before.path);
        assert_eq!(engine.snapshot(DeckId::A).position, before.position);
    }
    #[test]
    fn instant_double_rejects_pending_cue_but_accepts_consumed_and_cancelled_trigger() {
        let (mixer, mut output) = rodio::mixer::mixer(1, 48000);
        let engine = DualDeckEngine::from_mixer(mixer, 1, 48000);
        let file = wav_file(8192, 192000);
        engine.load_b(file.path()).unwrap();
        engine
            .set_grid(
                DeckId::B,
                Some(crate::beatgrid::BeatGrid::new(120., Duration::ZERO).unwrap()),
            )
            .unwrap();
        engine.play(DeckId::B);
        engine
            .schedule_cue(
                DeckId::B,
                Duration::from_secs(1),
                crate::beatgrid::QuantizeStep::Beat,
            )
            .unwrap();
        assert!(engine
            .instant_double(DeckId::A)
            .unwrap_err()
            .contains("pending quantized cue"));
        assert!(!engine.snapshot(DeckId::A).loaded);
        output.by_ref().take(25000).for_each(drop);
        engine.instant_double(DeckId::A).unwrap();
        assert!(engine.snapshot(DeckId::A).position >= Duration::from_secs(1));
        engine.pause(DeckId::A);
        engine
            .schedule_cue(
                DeckId::B,
                Duration::ZERO,
                crate::beatgrid::QuantizeStep::Beat,
            )
            .unwrap();
        engine.cancel_scheduled_cue(DeckId::B);
        engine.instant_double(DeckId::A).unwrap();
    }
    #[test]
    fn instant_double_shares_prepared_keylock_and_renders_original_pitch_without_heap_work() {
        let rate = 48000_u32;
        let input: Vec<_> = (0..rate * 3)
            .map(|i| ((std::f32::consts::TAU * 440. * i as f32 / rate as f32).sin() * 8000.) as i16)
            .collect();
        let file = crate::test_support::wav_samples(&input, rate, 1);
        let (mixer, mut output) = rodio::mixer::mixer(1, rate);
        let engine = DualDeckEngine::from_mixer(mixer, 1, rate);
        engine.load_b(file.path()).unwrap();
        let job = engine.prepare_keylock(DeckId::B, 1, 1.25).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let prepared = loop {
            if let Some(result) = job.poll().unwrap() {
                break result.unwrap();
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        };
        engine
            .adopt_keylock(DeckId::B, Some((1.25, prepared.clip)))
            .unwrap();
        let eq = crate::mixer_dsp::EqSettings {
            trim: -3.,
            ..Default::default()
        };
        let fx = crate::delay_fx::DelaySettings {
            enabled: true,
            time_ms: 50,
            wet: 0.2,
            feedback: 0.1,
        };
        engine.set_eq(DeckId::A, eq).unwrap();
        engine.set_fx(DeckId::A, fx).unwrap();
        engine.play(DeckId::B);
        engine.instant_double(DeckId::A).unwrap();
        assert_eq!(engine.eq_settings(DeckId::A), eq);
        assert_eq!(engine.fx_settings(DeckId::A), fx);
        {
            let a = engine.decks[0].borrow();
            let b = engine.decks[1].borrow();
            assert!(Arc::ptr_eq(
                &a.track.as_ref().unwrap().keylock.as_ref().unwrap().1,
                &b.track.as_ref().unwrap().keylock.as_ref().unwrap().1
            ));
        }
        engine.set_levels(MixerLevels {
            crossfader: 0.,
            channel_a: 1.,
            channel_b: 0.,
        });
        let audio: Vec<_> = output.by_ref().take(48000).collect();
        let hz = audio[12000..36000]
            .windows(2)
            .filter(|s| s[0] <= 0. && s[1] > 0.)
            .count() as f64
            * 2.;
        assert!((hz - 440.).abs() < 3., "cloned Keylock pitch: {hz}");
        let started = std::time::Instant::now();
        let stats = crate::looping::measured_heap(|| {
            output.by_ref().take(4800).for_each(drop);
        });
        assert_eq!(stats.allocations, 0);
        assert_eq!(stats.reallocations, 0);
        assert!(
            started.elapsed() < Duration::from_millis(100),
            "100ms offline render budget exceeded"
        );
    }
    #[test]
    fn paused_device_handoff_keeps_pcm_position_pitch_grid_loops_and_mixer_state() {
        let (mixer, _old_output) = rodio::mixer::mixer(4, 48000);
        let old = DualDeckEngine::from_mixer(mixer, 4, 48000);
        let a = wav_file(8192, 192000);
        let b = wav_file(4096, 192000);
        old.load_a(a.path()).unwrap();
        old.load_b(b.path()).unwrap();
        old.set_levels(MixerLevels {
            channel_a: 0.3,
            channel_b: 0.7,
            crossfader: 0.4,
        });
        old.set_speed(DeckId::A, 1.2).unwrap();
        old.set_grid(
            DeckId::A,
            Some(crate::beatgrid::BeatGrid::new(120., Duration::ZERO).unwrap()),
        )
        .unwrap();
        old.restore_loop(
            DeckId::A,
            Duration::from_millis(250),
            Duration::from_millis(750),
        )
        .unwrap();
        old.seek_position(DeckId::A, Duration::from_millis(400))
            .unwrap();
        old.activate_loop(DeckId::A).unwrap();
        old.set_eq(
            DeckId::B,
            crate::mixer_dsp::EqSettings {
                trim: 3.,
                ..Default::default()
            },
        )
        .unwrap();
        old.set_fx(
            DeckId::A,
            crate::delay_fx::DelaySettings {
                enabled: true,
                ..Default::default()
            },
        )
        .unwrap();
        let (mixer, mut output) = rodio::mixer::mixer(2, 44100);
        let new = DualDeckEngine::from_mixer(mixer, 2, 44100);
        new.inherit_paused_decks(&old).unwrap();
        let before = old.snapshot(DeckId::A);
        let after = new.snapshot(DeckId::A);
        assert_eq!(after.path, before.path);
        assert_eq!(after.position, before.position);
        assert_eq!(after.requested_speed, 1.2);
        assert_eq!(after.grid, before.grid);
        assert!(after.loop_active);
        assert_eq!(after.loop_in, before.loop_in);
        assert_eq!(after.loop_out, before.loop_out);
        assert_eq!(new.output_volumes(), old.output_volumes());
        assert_eq!(new.eq_settings(DeckId::B), old.eq_settings(DeckId::B));
        assert_eq!(new.fx_settings(DeckId::A), old.fx_settings(DeckId::A));
        for id in [DeckId::A, DeckId::B] {
            assert!(!new.snapshot(id).playing);
            assert!(Arc::ptr_eq(
                &new.decks[id.index()]
                    .borrow()
                    .track
                    .as_ref()
                    .unwrap()
                    .detail,
                &old.decks[id.index()]
                    .borrow()
                    .track
                    .as_ref()
                    .unwrap()
                    .detail
            ));
        }
        assert!(output.by_ref().take(5000).all(|sample| sample == 0.));
        old.play(DeckId::B);
        assert!(new.inherit_paused_decks(&old).is_err());
    }
    #[test]
    fn monitor_blend_gain_and_master_only_preview_preserve_master_and_validate_requests() {
        let (mixer, mut output) = rodio::mixer::mixer(4, 48000);
        let engine = DualDeckEngine::from_mixer(mixer, 4, 48000);
        let a = wav_file(8192, 192000);
        let b = wav_file(16384, 192000);
        engine.load_a(a.path()).unwrap();
        engine.load_b(b.path()).unwrap();
        engine.set_levels(MixerLevels {
            channel_a: 1.,
            channel_b: 0.,
            crossfader: 0.,
        });
        engine.set_headphone_cue(DeckId::B, true).unwrap();
        engine.play(DeckId::A);
        engine.play(DeckId::B);
        for (gain, mix, headphone) in [(1., 0., 0.5), (0.5, 0.5, 0.1875), (0., 0.5, 0.)] {
            engine
                .set_monitor_settings(crate::output_routing::MonitorSettings {
                    split: false,
                    gain,
                    mix,
                })
                .unwrap();
            output.by_ref().take(12000).for_each(drop);
            let actual: Vec<_> = output.by_ref().take(4).collect();
            assert_eq!(actual, vec![0.25, 0.25, headphone, headphone]);
        }
        engine.set_headphone_cue(DeckId::B, false).unwrap();
        engine
            .set_monitor_settings(crate::output_routing::MonitorSettings {
                split: false,
                gain: 0.5,
                mix: 1.,
            })
            .unwrap();
        assert!(engine.set_output_pair(1).is_err());
        output.by_ref().take(12000).for_each(drop);
        assert_eq!(
            output.by_ref().take(4).collect::<Vec<_>>(),
            vec![0.25, 0.25, 0.125, 0.125]
        );
        let previous = engine.monitor_settings();
        for invalid in [f32::NAN, f32::INFINITY, -0.1, 1.1] {
            assert!(engine
                .set_monitor_settings(crate::output_routing::MonitorSettings {
                    split: false,
                    gain: invalid,
                    mix: 0.
                })
                .is_err());
            assert!(engine
                .set_monitor_settings(crate::output_routing::MonitorSettings {
                    split: false,
                    gain: 0.,
                    mix: invalid
                })
                .is_err());
            assert_eq!(engine.monitor_settings(), previous);
        }
    }
    #[test]
    fn multichannel_playback_and_fx_are_preserved_and_cue_admission_is_explicit() {
        let file =
            crate::test_support::wav_samples(&[4096, 8192, 16384, 24576].repeat(48000), 48000, 4);
        let (mixer, mut output) = rodio::mixer::mixer(4, 48000);
        let engine = DualDeckEngine::from_mixer(mixer, 4, 48000);
        engine.load_a(file.path()).unwrap();
        engine.set_levels(MixerLevels {
            channel_a: 1.,
            channel_b: 0.,
            crossfader: 0.,
        });
        assert!(engine.set_headphone_cue(DeckId::B, true).is_err());
        engine.play(DeckId::A);
        let actual: Vec<_> = output.by_ref().take(4).collect();
        assert_eq!(actual, [0.125, 0.25, 0.5, 0.75]);
        engine
            .set_fx(
                DeckId::A,
                crate::delay_fx::DelaySettings {
                    enabled: true,
                    time_ms: 20,
                    feedback: 0.,
                    wet: 1.,
                },
            )
            .unwrap();
        output.by_ref().take(20000).for_each(drop);
        let actual: Vec<_> = output.by_ref().take(4).collect();
        assert_eq!(actual, [0.125, 0.25, 0.5, 0.75]);
        engine.pause(DeckId::A);
        engine.set_levels(MixerLevels {
            channel_a: 0.,
            channel_b: 0.,
            crossfader: 0.5,
        });
        let mono = wav_file(0, 48000);
        engine.load_a(mono.path()).unwrap();
        let previous = engine.snapshot(DeckId::A).path;
        engine.set_headphone_cue(DeckId::B, true).unwrap();
        assert!(engine.load_a(file.path()).is_err());
        assert_eq!(engine.snapshot(DeckId::A).path, previous);
    }
    #[test]
    fn headphone_cue_is_pre_fader_dry_and_separate_from_master() {
        let (mixer, mut output) = rodio::mixer::mixer(4, 48000);
        let engine = DualDeckEngine::from_mixer(mixer, 4, 48000);
        let a = wav_file(8192, 192000);
        let b = wav_file(16384, 192000);
        engine.load_a(a.path()).unwrap();
        engine.load_b(b.path()).unwrap();
        engine.set_levels(MixerLevels {
            channel_a: 1.,
            channel_b: 0.,
            crossfader: 0.,
        });
        engine.set_headphone_cue(DeckId::B, true).unwrap();
        assert!(engine.set_output_pair(1).is_err());
        engine
            .set_fx(
                DeckId::B,
                crate::delay_fx::DelaySettings {
                    enabled: true,
                    wet: 1.,
                    feedback: 0.,
                    time_ms: 1000,
                },
            )
            .unwrap();
        engine.play(DeckId::A);
        engine.play(DeckId::B);
        let mut frame = [0.; 4];
        for _ in 0..5000 {
            for sample in &mut frame {
                *sample = output.next().unwrap();
            }
        }
        for (actual, expected) in frame.into_iter().zip([0.25, 0.25, 0.5, 0.5]) {
            assert!((actual - expected).abs() < 1e-6, "{frame:?}");
        }
        engine.pause(DeckId::B);
        output.by_ref().take(10000).for_each(drop);
        let frame: Vec<_> = output.by_ref().take(4).collect();
        assert_eq!(&frame[2..], &[0., 0.]);
        engine.set_headphone_cue(DeckId::B, false).unwrap();
        engine.set_output_pair(1).unwrap();
        assert!(engine.set_headphone_cue(DeckId::A, true).is_err());
        let (mixer, _output) = rodio::mixer::mixer(2, 48000);
        let stereo = DualDeckEngine::from_mixer(mixer, 2, 48000);
        assert!(stereo.set_headphone_cue(DeckId::A, true).is_err());
    }
    #[test]
    fn delay_decks_are_independent_and_tail_survives_pause_and_replacement() {
        let (mixer, mut output) = rodio::mixer::mixer(1, 48000);
        let engine = DualDeckEngine::from_mixer(mixer, 1, 48000);
        let a = wav_file(16384, 48000 * 3);
        let b = wav_file(4096, 48000 * 3);
        engine.load_a(a.path()).unwrap();
        engine.load_b(b.path()).unwrap();
        engine
            .set_fx(
                DeckId::A,
                crate::delay_fx::DelaySettings {
                    enabled: true,
                    time_ms: 20,
                    feedback: 0.,
                    wet: 1.,
                },
            )
            .unwrap();
        engine.play(DeckId::A);
        engine.play(DeckId::B);
        for _ in 0..10000 {
            output.next();
        }
        assert!((output.next().unwrap() - 0.3125).abs() < 1e-5);
        assert_eq!(engine.channel_peak(DeckId::A), Some(0.5));
        assert_eq!(engine.channel_peak(DeckId::B), Some(0.125));
        engine.pause(DeckId::A);
        for _ in 0..240 {
            output.next();
        }
        assert!((output.next().unwrap() - 0.3125).abs() < 1e-5);
        for _ in 0..3000 {
            output.next();
        }
        assert!((output.next().unwrap() - 0.0625).abs() < 1e-5);
        engine.play(DeckId::A);
        for _ in 0..10000 {
            output.next();
        }
        engine.load_a(b.path()).unwrap();
        for _ in 0..240 {
            output.next();
        }
        assert!((output.next().unwrap() - 0.3125).abs() < 1e-5);
        assert!(!engine.snapshot(DeckId::A).playing);
    }
    use super::*;
    use crate::test_support::{fixture, wav_file};
    #[test]
    fn sampler_engine_bus_master_headphones_level_and_deck_isolation() {
        let (mixer, mut output) = rodio::mixer::mixer(4, 48000);
        let engine = DualDeckEngine::from_mixer(mixer, 4, 48000);
        let deck = wav_file(8192, 48000 * 2);
        engine.load_a(deck.path()).unwrap();
        engine.play(DeckId::A);
        let sample = wav_file(16384, 48000 * 2);
        let shared = engine.sampler();
        shared.set_gain(1.).unwrap();
        for slot in 0..4 {
            let path = sample.path().to_path_buf();
            let job = crate::sampler::Load::start(
                shared.clone(),
                slot,
                Arc::new(move || Some(path.clone())),
            )
            .unwrap();
            assert!(job
                .result
                .recv_timeout(Duration::from_secs(10))
                .unwrap()
                .unwrap()
                .is_some());
            shared.play(slot).unwrap();
        }
        engine.set_headphone_cue(DeckId::A, true).unwrap();
        engine
            .set_monitor_settings(crate::output_routing::MonitorSettings {
                gain: 1.,
                mix: 0.,
                split: false,
            })
            .unwrap();
        output.by_ref().take(24000).for_each(drop);
        let expected = engine.output_volumes().0 * 0.25 + 0.5;
        let frame: [f32; 4] = std::array::from_fn(|_| output.next().unwrap());
        assert!((frame[0] - expected).abs() < 1e-5);
        assert_eq!(frame[0], frame[1]);
        assert!((frame[2] - 0.25).abs() < 1e-5 && (frame[3] - 0.25).abs() < 1e-5);
        engine
            .set_monitor_settings(crate::output_routing::MonitorSettings {
                gain: 1.,
                mix: 1.,
                split: false,
            })
            .unwrap();
        output.by_ref().take(24000).for_each(drop);
        let frame: [f32; 4] = std::array::from_fn(|_| output.next().unwrap());
        assert!((frame[2] - expected).abs() < 1e-5 && (frame[3] - expected).abs() < 1e-5);
        let timer = std::time::Instant::now();
        let heap = crate::looping::measured_heap(|| {
            for _ in 0..19200 {
                assert!(output.next().unwrap().is_finite());
            }
        });
        let elapsed = timer.elapsed();
        assert_eq!(
            (heap.allocations, heap.reallocations, heap.deallocations),
            (0, 0, 0)
        );
        if !cfg!(debug_assertions) {
            assert!(elapsed < Duration::from_millis(100), "{elapsed:?}");
        }
        eprintln!("Sampler complete engine4 voices/4ch/48kHz100ms: {elapsed:?}; heap {heap:?}");
        let gain = engine.output_volumes().0;
        shared.set_gain(0.).unwrap();
        output.by_ref().take(24000).for_each(drop);
        assert!((output.next().unwrap() - gain * 0.25).abs() < 1e-5);
        assert!(engine.snapshot(DeckId::A).playing);
        assert!(!engine.snapshot(DeckId::B).loaded);
        assert!((engine.master_peak().unwrap() - gain * 0.25).abs() < 1e-5);
    }
    #[test]
    fn s15_combined_two_deck_fx_sampler_offline_qualification() {
        use crate::fx_chain::{Kind, Slot};
        let (mixer, mut output) = rodio::mixer::mixer(4, 48000);
        let engine = DualDeckEngine::from_mixer(mixer, 4, 48000);
        let file = wav_file(4096, 48000 * 3);
        engine.load_a(file.path()).unwrap();
        engine.load_b(file.path()).unwrap();
        for id in [DeckId::A, DeckId::B] {
            engine
                .restore_loop(id, Duration::ZERO, Duration::from_secs(2))
                .unwrap();
            engine.activate_loop(id).unwrap();
            for slot in 0..3 {
                engine
                    .set_fx_slot(
                        id,
                        slot,
                        Slot {
                            delay: crate::delay_fx::DelaySettings {
                                enabled: true,
                                time_ms: 20,
                                feedback: 0.8,
                                wet: 0.5,
                            },
                            ..Default::default()
                        },
                    )
                    .unwrap();
            }
            engine.set_headphone_cue(id, true).unwrap();
            engine.play(id);
        }
        let shared = engine.sampler();
        for slot in 0..4 {
            let path = file.path().to_path_buf();
            let job = crate::sampler::Load::start(
                shared.clone(),
                slot,
                Arc::new(move || Some(path.clone())),
            )
            .unwrap();
            assert!(job
                .result
                .recv_timeout(Duration::from_secs(10))
                .unwrap()
                .unwrap()
                .is_some());
            shared.play(slot).unwrap();
        }
        output.by_ref().take(19200).for_each(drop);
        let mut worst = Duration::ZERO;
        for block in 0..100 {
            // Control-plane changes between blocks; render/atomic sampler commands
            // inside the measured scope must neither allocate nor free memory.
            if block % 25 == 0 {
                let before = engine.fx_slot(DeckId::A, 1);
                engine
                    .set_fx_slot(
                        DeckId::A,
                        1,
                        Slot {
                            kind: match block {
                                25 => Kind::LowPass,
                                50 => Kind::HighPass,
                                _ => Kind::Delay,
                            },
                            ..before
                        },
                    )
                    .unwrap();
            }
            let start = std::time::Instant::now();
            let heap = crate::looping::measured_heap(|| {
                if block % 5 == 0 {
                    for slot in 0..4 {
                        shared.play(slot).unwrap();
                    }
                }
                if block % 7 == 0 {
                    shared.stop(block % 4);
                }
                shared
                    .set_gain(if block % 2 == 0 { 0.5 } else { 1. })
                    .unwrap();
                for _ in 0..19200 {
                    assert!(output.next().unwrap().is_finite());
                }
            });
            let elapsed = start.elapsed();
            worst = worst.max(elapsed);
            assert_eq!(
                (heap.allocations, heap.reallocations, heap.deallocations),
                (0, 0, 0)
            );
            if !cfg!(debug_assertions) {
                assert!(
                    elapsed < Duration::from_millis(100),
                    "block {block}: {elapsed:?}"
                );
            }
        }
        assert!(engine.snapshot(DeckId::A).playing && engine.snapshot(DeckId::B).playing);
        shared.stop_all();
        output.by_ref().take(19200).for_each(drop);
        assert!((0..4).all(|slot| !shared.active(slot)));
        eprintln!("S15 offline10s, two looped decks/six FX/four sampler voices/4ch48kHz: worst100ms block {worst:?}; zero render heap operations in all100 blocks");
    }

    #[test]
    fn fx_chain_full_engine_heap_deadline_isolation_and_handoff() {
        use crate::fx_chain::{Kind, Slot};
        let (mixer, mut output) = rodio::mixer::mixer(4, 48000);
        let engine = DualDeckEngine::from_mixer(mixer, 4, 48000);
        let file = wav_file(4096, 48000 * 3);
        engine.load_a(file.path()).unwrap();
        engine.load_b(file.path()).unwrap();
        for id in [DeckId::A, DeckId::B] {
            for slot in 0..3 {
                engine
                    .set_fx_slot(
                        id,
                        slot,
                        Slot {
                            delay: crate::delay_fx::DelaySettings {
                                enabled: true,
                                time_ms: 20,
                                feedback: 0.8,
                                wet: 0.5,
                            },
                            ..Default::default()
                        },
                    )
                    .unwrap();
            }
            engine.play(id);
        }
        output.by_ref().take(38400).for_each(drop);
        let before = engine.fx_slot(DeckId::A, 1);
        let timer = std::time::Instant::now();
        let heap = crate::looping::measured_heap(|| {
            for sample in 0..19200 {
                if sample == 2400 {
                    engine
                        .set_fx_slot(
                            DeckId::A,
                            1,
                            Slot {
                                kind: Kind::LowPass,
                                ..before
                            },
                        )
                        .unwrap();
                }
                if sample == 7200 {
                    engine
                        .set_fx_slot(
                            DeckId::A,
                            1,
                            Slot {
                                kind: Kind::HighPass,
                                ..before
                            },
                        )
                        .unwrap();
                }
                assert!(output.next().unwrap().is_finite());
            }
        });
        let elapsed = timer.elapsed();
        assert_eq!(
            (heap.allocations, heap.reallocations, heap.deallocations),
            (0, 0, 0)
        );
        if !cfg!(debug_assertions) {
            assert!(elapsed < Duration::from_millis(100), "{elapsed:?}");
        }
        eprintln!("FX chain six active slots/4ch/48kHz100ms: {elapsed:?}; heap {heap:?}");
        assert_eq!(engine.fx_slot(DeckId::B, 1), before);
        assert!(engine.set_fx_slot(DeckId::A, 3, before).is_err());
        let mut invalid = before;
        invalid.delay.wet = f32::NAN;
        assert!(engine.set_fx_slot(DeckId::A, 1, invalid).is_err());
        assert_eq!(engine.fx_slot(DeckId::A, 1).kind, Kind::HighPass);
        for id in [DeckId::A, DeckId::B] {
            engine.pause(id);
        }
        let (mixer2, _output2) = rodio::mixer::mixer(4, 48000);
        let next = DualDeckEngine::from_mixer(mixer2, 4, 48000);
        next.inherit_paused_decks(&engine).unwrap();
        for id in [DeckId::A, DeckId::B] {
            for slot in 0..3 {
                assert_eq!(next.fx_slot(id, slot), engine.fx_slot(id, slot));
            }
        }
    }
    #[test]
    fn censor_engine_tempo_loop_transport_conflicts_and_keylock_pitch() {
        let rate = 48000;
        let input: Vec<i16> = (0..rate * 5)
            .map(|i| ((std::f32::consts::TAU * 440. * i as f32 / rate as f32).sin() * 8000.) as i16)
            .collect();
        let file = crate::test_support::wav_samples(&input, rate, 1);
        for (id, tempo, keylock) in [
            (DeckId::A, 0.8, false),
            (DeckId::B, 1.25, false),
            (DeckId::B, 1.25, true),
        ] {
            let (mixer, mut output) = rodio::mixer::mixer(1, rate);
            let engine = DualDeckEngine::from_mixer(mixer, 1, rate);
            engine.load_a(file.path()).unwrap();
            engine.load_b(file.path()).unwrap();
            assert!(engine.censor(id, true).is_err());
            if keylock {
                let samples: Vec<f32> = input.iter().map(|v| f32::from(*v) / 32768.).collect();
                let clip =
                    drdj_keylock::PreparedKeylock::prepare(&samples, 1, rate, tempo).unwrap();
                engine.adopt_keylock(id, Some((tempo, clip))).unwrap();
            } else {
                engine.set_speed(id, tempo).unwrap();
            }
            engine.seek_position(id, Duration::from_secs(2)).unwrap();
            engine.play(id);
            output.by_ref().take(4800).for_each(drop);
            engine.censor(id, true).unwrap();
            assert!(engine.platter_touch(id, true).is_err());
            assert!(engine
                .schedule_cue(id, Duration::ZERO, crate::beatgrid::QuantizeStep::Beat)
                .is_err());
            assert!(engine.tempo_match_factor(id).is_err());
            assert!(engine.apply_sync_factor(id, 1.01).is_err());
            let start = engine.snapshot(id).position;
            let reversed: Vec<f32> = output.by_ref().take(24000).collect();
            let elapsed = engine.snapshot(id).position - start;
            assert!((elapsed.as_secs_f64() - 0.5 * tempo).abs() < 0.0001);
            let hz = reversed[2400..21600]
                .windows(2)
                .filter(|w| w[0] <= 0. && w[1] > 0.)
                .count() as f64
                / 0.4;
            let expected_hz = if keylock { 440. } else { 440. * tempo };
            assert!(
                (hz - expected_hz).abs() < 8.,
                "{hz}, expected {expected_hz}"
            );
            engine.censor(id, false).unwrap();
            assert_eq!(engine.snapshot(id).position, start + elapsed);
            assert_eq!(engine.keylock_factor(id).is_some(), keylock);
            engine.censor(id, true).unwrap();
            let timer = std::time::Instant::now();
            let heap = crate::looping::measured_heap(|| {
                for i in 0..4800 {
                    if i == 2400 {
                        engine.censor(id, false).unwrap();
                    }
                    assert!(output.next().unwrap().is_finite());
                }
            });
            let elapsed = timer.elapsed();
            assert_eq!(
                (heap.allocations, heap.reallocations, heap.deallocations),
                (0, 0, 0)
            );
            if !cfg!(debug_assertions) {
                assert!(elapsed < Duration::from_millis(100), "{elapsed:?}");
            }
            eprintln!("Censor full engine 100ms mono/48kHz, tempo {tempo}, Keylock {keylock}: {elapsed:?}; heap {heap:?}");
            assert_eq!(
                engine
                    .snapshot(if id == DeckId::A {
                        DeckId::B
                    } else {
                        DeckId::A
                    })
                    .position,
                Duration::ZERO
            );
            engine.censor(id, true).unwrap();
            engine.pause(id);
            let paused = engine.snapshot(id).position;
            engine.censor(id, false).unwrap();
            output.by_ref().take(4800).for_each(drop);
            assert!(!engine.censoring(id));
            assert!(!engine.snapshot(id).playing);
            assert_eq!(engine.snapshot(id).position, paused);
            engine.seek_position(id, Duration::from_secs(1)).unwrap();
            engine.set_loop_in(id, Duration::from_secs(1)).unwrap();
            engine
                .set_loop_out(id, Duration::from_millis(1500))
                .unwrap();
            engine.activate_loop(id).unwrap();
            engine.play(id);
            output.by_ref().take(4800).for_each(drop);
            engine.censor(id, true).unwrap();
            output.by_ref().take(48000).for_each(drop);
            assert!(engine.snapshot(id).loop_active);
            assert!((Duration::from_secs(1)..Duration::from_millis(1500))
                .contains(&engine.snapshot(id).position));
            engine.censor(id, false).unwrap();
            engine.censor(id, true).unwrap();
            engine.seek_position(id, Duration::from_secs(3)).unwrap();
            engine.censor(id, false).unwrap();
            assert!(!engine.censoring(id));
            engine.inject_output_failure();
            assert!(engine.censor(id, true).is_err());
            engine.censor(id, false).unwrap();
        }
    }
    #[test]
    fn keylock_replacement_keeps_stems_and_cue_only_for_the_same_recording() {
        use crate::stem_control::{Audio, Mix};
        use drdjpro_ui_spike::prepared_stems::{PreparedStems, StemProfile};
        let rate = 44100;
        let raw = vec![3200; 12000];
        let song = crate::test_support::wav_samples(&raw, rate, 1);
        let other = crate::test_support::wav_samples(&[8; 2000], rate, 1);
        let cache = tempfile::tempdir().unwrap();
        crate::portable_set::fixture_frames(cache.path(), song.path(), raw.len() as u64);
        let hit = PreparedStems::cached_for(
            &mut std::fs::File::open(song.path()).unwrap(),
            cache.path(),
            &StemProfile::LOSSLESS,
            || false,
        )
        .unwrap();
        let audio = Arc::new(Audio::load(hit, || false).unwrap());
        for (id, playing) in [(DeckId::A, true), (DeckId::B, false)] {
            let (mixer, mut output) = rodio::mixer::mixer(4, rate);
            let engine = DualDeckEngine::from_mixer(mixer, 4, rate);
            let load = |path: &std::path::Path| match id {
                DeckId::A => engine.load_a(path).unwrap(),
                DeckId::B => engine.load_b(path).unwrap(),
            };
            load(song.path());
            let control = engine.stem_control(id).unwrap();
            assert!(control.audio.set(audio.clone()).is_ok());
            let mut mix = Mix {
                enabled: true,
                cue: 1,
                ..Default::default()
            };
            mix.strips[1].solo = true;
            engine.set_stem_mix(id, mix).unwrap();
            if playing {
                engine.play(id);
            }
            for _ in 0..4000 {
                let _ = output.next();
            }
            let samples: Vec<_> = raw.iter().map(|&x| f32::from(x) / 32768.).collect();
            let clip = drdj_keylock::PreparedKeylock::prepare(&samples, 1, rate, 1.25).unwrap();
            for prepared in [Some((1.25, clip)), None] {
                engine.adopt_keylock(id, prepared).unwrap();
                let next = engine.stem_control(id).unwrap();
                assert!(Arc::ptr_eq(&control, &next));
                assert!(next.cued() && next.mix().strips[1].solo);
                assert_eq!(engine.snapshot(id).playing, playing);
                assert!(engine.set_output_pair(1).is_err());
                engine.set_stem_mix(id, mix).unwrap();
                for _ in 0..4000 {
                    let _ = output.next();
                }
            }
            load(other.path());
            let next = engine.stem_control(id).unwrap();
            assert!(!Arc::ptr_eq(&control, &next));
            assert!(next.audio.get().is_none() && !next.active() && !next.cued());
            assert!(engine.set_output_pair(1).is_ok());
        }
    }

    #[test]
    fn keylock_preserves_pitch_source_position_and_transport_on_both_decks() {
        use std::time::Instant;
        let rate = 48000_u32;
        let input: Vec<_> = (0..rate * 3)
            .map(|i| {
                ((std::f32::consts::TAU * 440.0 * i as f32 / rate as f32).sin() * 8000.0) as i16
            })
            .collect();
        let file = crate::test_support::wav_samples(&input, rate, 1);
        for (id, tempo) in [(DeckId::A, 1.25), (DeckId::B, 0.8)] {
            let (mixer, mut output) = rodio::mixer::mixer(1, rate);
            let engine = DualDeckEngine::from_mixer(mixer, 1, rate);
            engine.load_a(file.path()).unwrap();
            engine.load_b(file.path()).unwrap();
            let job = engine.prepare_keylock(id, 1, tempo).unwrap();
            let deadline = Instant::now() + Duration::from_secs(10);
            let prepared = loop {
                if let Some(result) = job.poll().unwrap() {
                    break result.unwrap();
                }
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            };
            // A nudge arriving during preparation must not leak into the adopted renderer.
            engine.play(id);
            engine.set_nudge(id, 1).unwrap();
            let previous = output.by_ref().take(9600).last().unwrap();
            let before = engine.snapshot(id).position.as_secs_f64();
            engine
                .adopt_keylock(id, Some((tempo, prepared.clip)))
                .unwrap();
            engine.play(id);
            let pcm: Vec<_> = output.by_ref().take(rate as usize).collect();
            assert!((pcm[0] - previous).abs() < 1e-6, "Keylock enable handoff");
            let hz = pcm[12000..36000]
                .windows(2)
                .filter(|s| s[0] <= 0.0 && s[1] > 0.0)
                .count() as f64
                * 2.0;
            assert!((hz - 440.0).abs() < 3.0, "{hz}");
            assert!((engine.snapshot(id).position.as_secs_f64() - before - tempo).abs() < 0.02);
            assert!((engine.snapshot(id).duration.as_secs_f64() - 3.0).abs() < 0.001);
            for direction in [-1, 1] {
                engine
                    .seek_position(id, Duration::from_millis(250))
                    .unwrap();
                let position = engine.snapshot(id).position.as_secs_f64();
                engine.set_nudge(id, direction).unwrap();
                let nudged: Vec<_> = output.by_ref().take(24000).collect();
                let hz = nudged[4800..24000]
                    .windows(2)
                    .filter(|s| s[0] <= 0. && s[1] > 0.)
                    .count() as f64
                    / 0.4;
                assert!((hz - 440.).abs() < 3., "Keylock nudge pitch: {hz}");
                let expected = tempo * (1. + f64::from(direction) * 0.02) * 0.5;
                assert!(
                    (engine.snapshot(id).position.as_secs_f64() - position - expected).abs()
                        < 0.001
                );
                assert_eq!(engine.snapshot(id).requested_speed, tempo);
                engine.set_nudge(id, 0).unwrap();
                output.by_ref().take(4800).for_each(drop);
                assert_eq!(engine.snapshot(id).nudge_direction, 0);
                assert!((engine.snapshot(id).effective_speed - tempo).abs() < 1e-10);
            }
            engine
                .seek_position(id, Duration::from_millis(250))
                .unwrap();
            engine.apply_sync_factor(id, 1.02).unwrap();
            let corrected: Vec<_> = output.by_ref().take(24000).collect();
            assert_eq!(
                engine.snapshot(id).sync_factor,
                1.,
                "Render deadline must expire without GUI ticks"
            );
            let expected = 0.25 + tempo * (0.1 * 1.02 + 0.4);
            assert!((engine.snapshot(id).position.as_secs_f64() - expected).abs() < 0.001);
            let hz = corrected[4800..24000]
                .windows(2)
                .filter(|s| s[0] <= 0. && s[1] > 0.)
                .count() as f64
                / 0.4;
            assert!((hz - 440.).abs() < 3., "Keylock Sync deadline pitch: {hz}");
            assert_eq!(engine.snapshot(id).requested_speed, tempo);
            let changed_tempo = if tempo > 1. { 0.8 } else { 1.25 };
            let job = engine.prepare_keylock(id, 2, changed_tempo).unwrap();
            let deadline = Instant::now() + Duration::from_secs(10);
            let changed = loop {
                if let Some(result) = job.poll().unwrap() {
                    break result.unwrap();
                }
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            };
            let previous = output.next().unwrap();
            // The intermediate disabled renderer is deliberately never pulled.
            engine.adopt_keylock(id, None).unwrap();
            engine
                .adopt_keylock(id, Some((changed_tempo, changed.clip)))
                .unwrap();
            let handoff: Vec<_> = output.by_ref().take(300).collect();
            assert!(
                (handoff[0] - previous).abs() < 1e-6,
                "Keylock tempo handoff"
            );
            engine
                .seek_position(id, Duration::from_millis(1500))
                .unwrap();
            assert!((engine.snapshot(id).position.as_secs_f64() - 1.5).abs() < 0.001);
            engine.pause(id);
            output.by_ref().take(1000).for_each(drop);
            let paused = engine.snapshot(id).position;
            output.by_ref().take(1000).for_each(drop);
            assert_eq!(engine.snapshot(id).position, paused);
            engine.cue(id);
            assert_eq!(engine.snapshot(id).position, Duration::ZERO);
            engine.seek_position(id, Duration::from_secs(3)).unwrap();
            output.by_ref().take(1000).for_each(drop);
            assert!(!engine.snapshot(id).playing);
            engine.play(id);
            output.by_ref().take(1000).for_each(drop);
            assert!(engine.snapshot(id).playing);
            engine
                .restore_loop(id, Duration::from_millis(250), Duration::from_millis(500))
                .unwrap();
            engine.activate_loop(id).unwrap();
            let last_keylocked = output.by_ref().take(48000).last().unwrap();
            let looped = engine.snapshot(id);
            assert!(looped.loop_active);
            assert!(
                looped.position >= Duration::from_millis(250)
                    && looped.position < Duration::from_millis(500)
            );
            engine.adopt_keylock(id, None).unwrap();
            assert!(
                (output.next().unwrap() - last_keylocked).abs() < 1e-6,
                "Keylock disable handoff"
            );
            assert_eq!(engine.keylock_factor(id), None);
            assert!(engine.snapshot(id).loop_active);
            assert_eq!(engine.snapshot(id).loop_in, looped.loop_in);
            assert_eq!(engine.snapshot(id).loop_out, looped.loop_out);
        }
    }
    #[test]
    fn continuous_bar_observation_detects_whole_beat_offset_without_mutating_decks() {
        let (mixer, mut output) = rodio::mixer::mixer(1, 48000);
        let clock = std::rc::Rc::new(std::cell::Cell::new(std::time::Instant::now()));
        let source_clock = std::rc::Rc::clone(&clock);
        let engine = DualDeckEngine::from_mixer_with_clock(
            mixer,
            1,
            48000,
            Box::new(move || source_clock.get()),
        );
        let file = wav_file(4096, 192000);
        engine.load_a(file.path()).unwrap();
        engine.load_b(file.path()).unwrap();
        for id in [DeckId::A, DeckId::B] {
            engine
                .set_grid(
                    id,
                    Some(crate::beatgrid::BeatGrid::new(120., Duration::ZERO).unwrap()),
                )
                .unwrap();
            engine.play(id);
        }
        engine
            .seek_position(DeckId::A, Duration::from_millis(500))
            .unwrap();
        let beat = crate::phase_sync::Alignment::Beat;
        let bar = crate::phase_sync::Alignment::Bar4;
        assert!(engine.sync_observation(DeckId::A, beat).is_none());
        for _ in 0..1000 {
            output.next();
        }
        clock.set(clock.get() + Duration::from_millis(1));
        let a = engine.snapshot(DeckId::A);
        let b = engine.snapshot(DeckId::B);
        assert!(engine.sync_observation(DeckId::A, beat).unwrap().0.abs() < 1e-8);
        assert!((engine.sync_observation(DeckId::A, bar).unwrap().0 + 1.).abs() < 1e-8);
        assert!((engine.sync_observation(DeckId::B, bar).unwrap().0 - 1.).abs() < 1e-8);
        assert_eq!(engine.snapshot(DeckId::A).position, a.position);
        assert_eq!(engine.snapshot(DeckId::B).position, b.position);
        assert_eq!(
            engine.snapshot(DeckId::A).requested_speed,
            a.requested_speed
        );
        assert_eq!(
            engine.snapshot(DeckId::B).requested_speed,
            b.requested_speed
        );
    }
    #[test]
    fn bar_phase_sync_seeks_matching_bar_and_renders_expected_pcm_without_touching_reference() {
        let (mixer, mut output) = rodio::mixer::mixer(1, 48000);
        let engine = DualDeckEngine::from_mixer(mixer, 1, 48000);
        let samples: Vec<i16> = (0..192000).map(|i| (i % 10000) as i16).collect();
        let a = crate::test_support::wav_samples(&samples, 48000, 1);
        let b = wav_file(0, 192000);
        engine.load_a(a.path()).unwrap();
        engine.load_b(b.path()).unwrap();
        for id in [DeckId::A, DeckId::B] {
            engine
                .set_grid(
                    id,
                    Some(crate::beatgrid::BeatGrid::new(120., Duration::ZERO).unwrap()),
                )
                .unwrap();
            engine.play(id);
        }
        engine.set_levels(MixerLevels {
            channel_a: 1.,
            channel_b: 0.,
            crossfader: 0.,
        });
        engine
            .seek_position(DeckId::A, Duration::from_secs(1))
            .unwrap();
        engine
            .phase_sync_once(DeckId::A, crate::phase_sync::Alignment::Beat)
            .unwrap();
        assert_eq!(engine.snapshot(DeckId::A).position, Duration::from_secs(1));
        engine
            .phase_sync_once(DeckId::A, crate::phase_sync::Alignment::Bar4)
            .unwrap();
        assert_eq!(engine.snapshot(DeckId::A).position, Duration::from_secs(2));
        assert_eq!(engine.snapshot(DeckId::B).position, Duration::ZERO);
        assert_eq!(engine.snapshot(DeckId::B).requested_speed, 1.);
        assert!((output.next().unwrap() - 6000. / 32768.).abs() < 1e-7);
    }
    #[test]
    fn sync_correction_is_separate_bounded_and_expires_without_control_ticks() {
        let (mixer, mut output) = rodio::mixer::mixer(1, 48000);
        let engine = DualDeckEngine::from_mixer(mixer, 1, 48000);
        let file = wav_file(8192, 192000);
        engine.load_a(file.path()).unwrap();
        engine.load_b(file.path()).unwrap();
        engine.set_speed(DeckId::A, 1.1).unwrap();
        engine.play(DeckId::A);
        engine.play(DeckId::B);
        let position = engine.snapshot(DeckId::A).position;
        engine.apply_sync_factor(DeckId::A, 1.02).unwrap();
        assert_eq!(engine.snapshot(DeckId::A).requested_speed, 1.1);
        assert_eq!(engine.snapshot(DeckId::A).nudge_direction, 0);
        assert_eq!(engine.snapshot(DeckId::A).position, position);
        assert!((engine.snapshot(DeckId::A).effective_speed - 1.122).abs() < 1e-9);
        assert_eq!(engine.snapshot(DeckId::B).effective_speed, 1.);
        assert!(engine.apply_sync_factor(DeckId::A, 1.021).is_err());
        for _ in 0..4800 {
            output.next();
        }
        assert_eq!(engine.snapshot(DeckId::A).sync_factor, 1.02);
        output.next();
        assert_eq!(engine.snapshot(DeckId::A).sync_factor, 1.);
        assert!((engine.snapshot(DeckId::A).effective_speed - 1.1).abs() < 1e-9);
        let render = engine.decks[0].borrow().render.as_ref().unwrap().clone();
        let before = render.rendered_stamp().unwrap().phase_units;
        output.next();
        assert_eq!(render.rendered_stamp().unwrap().phase_units - before, 52800);
        engine.apply_sync_factor(DeckId::A, 0.99).unwrap();
        engine.set_speed(DeckId::A, 1.1).unwrap();
        assert_eq!(engine.snapshot(DeckId::A).sync_factor, 1.);
        engine.apply_sync_factor(DeckId::A, 1.01).unwrap();
        engine.pause(DeckId::A);
        assert_eq!(engine.snapshot(DeckId::A).sync_factor, 1.);
        assert!(!engine.snapshot(DeckId::A).playing);
        engine.play(DeckId::A);
        engine.apply_sync_factor(DeckId::A, 1.01).unwrap();
        engine.set_nudge(DeckId::A, 1).unwrap();
        assert_eq!(engine.snapshot(DeckId::A).sync_factor, 1.);
        assert_eq!(engine.snapshot(DeckId::A).nudge_direction, 1);
        engine.set_nudge(DeckId::A, 0).unwrap();
        engine.set_speed(DeckId::A, 2.).unwrap();
        assert!(engine.apply_sync_factor(DeckId::A, 1.02).is_err());
        assert_eq!(engine.snapshot(DeckId::A).requested_speed, 2.);
        assert_eq!(engine.snapshot(DeckId::A).sync_factor, 1.);
    }
    #[test]
    fn fresh_pair_rechecks_wall_time_after_a_suspended_read_with_stalled_bus() {
        let (mixer, mut output) = rodio::mixer::mixer(1, 48000);
        let engine = DualDeckEngine::from_mixer(mixer, 1, 48000);
        let file = wav_file(4096, 192000);
        engine.load_a(file.path()).unwrap();
        engine.load_b(file.path()).unwrap();
        engine.play(DeckId::A);
        engine.play(DeckId::B);
        let start = std::time::Instant::now();
        let pair = |begin, end| {
            engine.fresh_phase_positions_at(
                &engine.decks[0].borrow(),
                &engine.decks[1].borrow(),
                begin,
                || end,
            )
        };
        assert!(pair(start, start).is_none());
        output.next();
        assert!(pair(
            start + Duration::from_millis(1),
            start + Duration::from_millis(1)
        )
        .is_some());
        // Still-current stamps cannot disguise a long suspended control-plane read.
        assert!(pair(
            start + Duration::from_millis(2),
            start + Duration::from_millis(103)
        )
        .is_none());
        assert!(pair(
            start + Duration::from_millis(104),
            start + Duration::from_millis(104)
        )
        .is_none());
        output.next();
        assert!(pair(
            start + Duration::from_millis(105),
            start + Duration::from_millis(110)
        )
        .is_some());
        assert!(pair(
            start + Duration::from_millis(111),
            start + Duration::from_millis(117)
        )
        .is_none());
    }
    #[test]
    fn fresh_phase_pairs_require_live_bus_equal_frames_and_acknowledged_commands() {
        let (mixer, mut output) = rodio::mixer::mixer(2, 48000);
        let engine = DualDeckEngine::from_mixer(mixer, 2, 48000);
        let file = wav_file(4096, 192000);
        engine.load_a(file.path()).unwrap();
        engine.load_b(file.path()).unwrap();
        engine.play(DeckId::A);
        engine.play(DeckId::B);
        let start = std::time::Instant::now();
        let pair = |now| {
            engine.fresh_phase_positions_at(
                &engine.decks[0].borrow(),
                &engine.decks[1].borrow(),
                now,
                || now,
            )
        };
        assert!(pair(start).is_none());
        output.next();
        output.next();
        assert!(pair(start + Duration::from_millis(1)).is_some());
        // A half stereo frame retains the last complete, matching and still-fresh pair.
        output.next();
        assert!(pair(start + Duration::from_millis(2)).is_some());
        output.next();
        assert!(pair(start + Duration::from_millis(3)).is_some());
        engine.set_speed(DeckId::A, 1.1).unwrap();
        assert!(pair(start + Duration::from_millis(4)).is_none());
        output.next();
        assert!(pair(start + Duration::from_millis(5)).is_none());
        output.next();
        assert!(pair(start + Duration::from_millis(6)).is_some());
        assert!(pair(start + Duration::from_millis(106)).is_some());
        assert!(
            pair(start + Duration::from_millis(107)).is_none(),
            "stalled bus must expire even if stamp frames match"
        );
        output.next();
        output.next();
        assert!(pair(start + Duration::from_millis(108)).is_some());
        // A long observation gap must reacquire progress, not revive a newly-seen old pair.
        assert!(pair(start + Duration::from_millis(500)).is_none());
        assert!(pair(start + Duration::from_millis(501)).is_none());
        output.next();
        output.next();
        assert!(pair(start + Duration::from_millis(502)).is_some());
        engine
            .seek_position(DeckId::A, Duration::from_secs(1))
            .unwrap();
        assert!(pair(start + Duration::from_millis(503)).is_none());
        output.next();
        output.next();
        assert!(pair(start + Duration::from_millis(504)).is_some());
        engine.pause(DeckId::A);
        assert!(pair(start + Duration::from_millis(505)).is_none());
        engine.load_a(file.path()).unwrap();
        assert!(pair(start + Duration::from_millis(506)).is_none());
    }
    #[test]
    fn coherent_render_stamps_follow_full_frames_and_invalidate_on_commands_and_replacement() {
        let (mixer, mut output) = rodio::mixer::mixer(2, 48000);
        let engine = DualDeckEngine::from_mixer(mixer, 2, 48000);
        let file = wav_file(4096, 192000);
        engine.load_a(file.path()).unwrap();
        engine.load_b(file.path()).unwrap();
        let a = engine.decks[0].borrow().render.as_ref().unwrap().clone();
        let b = engine.decks[1].borrow().render.as_ref().unwrap().clone();
        engine.play(DeckId::A);
        engine.play(DeckId::B);
        assert!(a.rendered_stamp().is_none());
        output.next();
        assert!(
            a.rendered_stamp().is_none(),
            "half stereo frame must not publish a stamp"
        );
        output.next();
        let first = a.rendered_stamp().unwrap();
        assert_eq!(first, b.rendered_stamp().unwrap());
        assert_eq!(first.output_frame, 1);
        assert_eq!(first.phase_units, 48000);
        assert_eq!(engine.render_clock.completed.load(Ordering::Acquire), 1);
        engine
            .seek_position(DeckId::A, Duration::from_secs(1))
            .unwrap();
        assert!(a.rendered_stamp().is_none());
        output.next();
        assert!(a.rendered_stamp().is_none());
        output.next();
        let sought = a.rendered_stamp().unwrap();
        assert_eq!(sought.output_frame, 2);
        assert_eq!(sought.phase_units, 48001 * 48000);
        engine.set_speed(DeckId::A, 1.25).unwrap();
        assert!(a.rendered_stamp().is_none());
        output.next();
        output.next();
        let sped = a.rendered_stamp().unwrap();
        assert_eq!(sped.phase_units, sought.phase_units + 60000);
        engine.pause(DeckId::A);
        assert!(a.rendered_stamp().is_none());
        engine.play(DeckId::A);
        for _ in 0..1000 {
            output.next();
        }
        assert!(a.rendered_stamp().is_some());
        let before_end = engine.render_clock.completed.load(Ordering::Acquire);
        engine.seek_percent(DeckId::A, 100.).unwrap();
        assert!(a.rendered_stamp().is_none());
        output.next();
        assert!(a.rendered_stamp().is_none());
        output.next();
        let end = a.rendered_stamp().unwrap();
        assert_eq!(end.phase_units, 192000 * 48000);
        assert_eq!(end.output_frame, before_end + 1);
        assert_eq!(
            end.output_frame,
            engine.render_clock.completed.load(Ordering::Acquire)
        );
        // The gate freezes the last real render stamp when transport is paused at the end.
        for _ in 0..1000 {
            output.next();
        }
        assert_eq!(a.rendered_stamp().unwrap(), end);
        // A second EOF seek arriving halfway through a frame invalidates the first.
        let before_repeat = engine.render_clock.completed.load(Ordering::Acquire);
        engine.seek_percent(DeckId::A, 100.).unwrap();
        output.next();
        engine.seek_percent(DeckId::A, 100.).unwrap();
        output.next();
        assert!(a.rendered_stamp().is_none());
        output.next();
        assert!(a.rendered_stamp().is_none());
        output.next();
        let repeated = a.rendered_stamp().unwrap();
        assert_eq!(repeated.phase_units, end.phase_units);
        assert_eq!(repeated.output_frame, before_repeat + 2);
        engine.play(DeckId::A);
        for _ in 0..1000 {
            output.next();
        }
        let restarted = a.rendered_stamp().unwrap();
        assert!(restarted.output_frame > repeated.output_frame);
        assert!(restarted.phase_units < sought.phase_units);
        // A newer playing seek wins before the pending terminal frame is rendered.
        engine.seek_percent(DeckId::A, 100.).unwrap();
        engine.play(DeckId::A);
        engine
            .seek_position(DeckId::A, Duration::from_secs(1))
            .unwrap();
        output.next();
        assert!(a.rendered_stamp().is_none());
        output.next();
        assert!((48000 * 48000..end.phase_units).contains(&a.rendered_stamp().unwrap().phase_units));
        engine.pause(DeckId::A);
        engine.load_a(file.path()).unwrap();
        assert!(
            a.rendered_stamp().is_none(),
            "stopped source rejects its old stamp"
        );
        let next = engine.decks[0].borrow().render.as_ref().unwrap().clone();
        assert!(!Arc::ptr_eq(&a, &next));
        assert!(next.rendered_stamp().is_none());
    }
    #[test]
    fn concurrent_render_stamp_reads_are_coherent() {
        let (mixer, mut output) = rodio::mixer::mixer(1, 48000);
        let engine = DualDeckEngine::from_mixer(mixer, 1, 48000);
        let file = wav_file(4096, 192000);
        engine.load_a(file.path()).unwrap();
        engine.play(DeckId::A);
        let render = engine.decks[0].borrow().render.as_ref().unwrap().clone();
        for _ in 0..1000 {
            output.next();
        }
        let (start, wait) = std::sync::mpsc::channel();
        let finished = Arc::new(AtomicBool::new(false));
        let done = Arc::clone(&finished);
        let worker = std::thread::spawn(move || {
            wait.recv().unwrap();
            for _ in 0..100000 {
                output.next();
            }
            done.store(true, Ordering::Release);
            // Return ownership so the injected audio source drops before engine buffer owners.
            output
        });
        start.send(()).unwrap();
        let mut accepted = 0;
        let mut mismatch = None;
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !finished.load(Ordering::Acquire) && std::time::Instant::now() < deadline {
            if let Some(stamp) = render.rendered_stamp() {
                if stamp.phase_units != stamp.output_frame * 48000 {
                    mismatch = Some(stamp);
                    break;
                }
                accepted += 1;
            }
        }
        let output = worker.join().unwrap();
        drop(output);
        assert_eq!(mismatch, None);
        assert!(accepted > 0);
    }
    #[test]
    fn shared_bus_clock_survives_late_loading_pause_eof_and_track_replacement() {
        let (mixer, mut output) = rodio::mixer::mixer(2, 48000);
        let engine = DualDeckEngine::from_mixer(mixer, 2, 48000);
        for _ in 0..20 {
            assert_eq!(output.next(), Some(0.));
        }
        assert_eq!(engine.render_clock.completed.load(Ordering::Acquire), 10);
        let track = wav_file(8192, 4800);
        engine.load_a(track.path()).unwrap();
        engine.load_b(track.path()).unwrap();
        engine.play(DeckId::A);
        engine.play(DeckId::B);
        for _ in 0..200 {
            output.next();
        }
        assert_eq!(engine.render_clock.completed.load(Ordering::Acquire), 110);
        let a = engine.snapshot(DeckId::A).position;
        let b = engine.snapshot(DeckId::B).position;
        assert_eq!(a, b);
        engine.pause(DeckId::A);
        // Check the paused position across successive output windows.
        for _ in 0..1000 {
            output.next();
        }
        let paused = engine.snapshot(DeckId::A).position;
        for _ in 0..1000 {
            output.next();
        }
        assert_eq!(engine.snapshot(DeckId::A).position, paused);
        assert!(engine.snapshot(DeckId::B).position > b);
        engine.seek_percent(DeckId::B, 100.).unwrap();
        for _ in 0..1000 {
            output.next();
        }
        assert!(!engine.snapshot(DeckId::B).playing);
        engine.load_b(track.path()).unwrap();
        engine.play(DeckId::B);
        let before = engine.render_clock.completed.load(Ordering::Acquire);
        for _ in 0..1000 {
            output.next();
        }
        assert_eq!(
            engine.render_clock.completed.load(Ordering::Acquire),
            before + 500
        );
        assert!(engine.snapshot(DeckId::B).position > Duration::ZERO);
        engine.collect_retired();
        assert!(engine.retired.borrow().is_empty());
    }
    #[test]
    fn one_shot_phase_sync_publishes_rate_and_seek_together_and_renders_target_samples() {
        let (mixer, mut output) = rodio::mixer::mixer(1, 48000);
        let engine = DualDeckEngine::from_mixer(mixer, 1, 48000);
        let ramp: Vec<i16> = (0..192000).map(|i| (i % 10000) as i16).collect();
        let a = crate::test_support::wav_samples(&ramp, 48000, 1);
        let b = wav_file(0, 192000);
        engine.load_a(a.path()).unwrap();
        engine.load_b(b.path()).unwrap();
        for (id, bpm) in [(DeckId::A, 120.), (DeckId::B, 128.)] {
            engine
                .set_grid(
                    id,
                    Some(crate::beatgrid::BeatGrid::new(bpm, Duration::ZERO).unwrap()),
                )
                .unwrap();
            engine.play(id);
        }
        engine.set_levels(MixerLevels {
            channel_a: 1.,
            channel_b: 0.,
            crossfader: 0.,
        });
        engine
            .seek_position(DeckId::A, Duration::from_millis(100))
            .unwrap();
        engine
            .seek_position(DeckId::B, Duration::from_nanos(117187500))
            .unwrap();
        let renderer = engine.decks[0].borrow().render.as_ref().unwrap().clone();
        let reference = engine.snapshot(DeckId::B);
        engine
            .phase_sync_once(DeckId::A, crate::phase_sync::Alignment::Beat)
            .unwrap();
        let snapshot = engine.snapshot(DeckId::A);
        assert_eq!(snapshot.position, Duration::from_millis(125));
        assert_eq!(snapshot.requested_speed, 128. / 120.);
        assert!(snapshot.playing);
        assert!(Arc::ptr_eq(
            &renderer,
            engine.decks[0].borrow().render.as_ref().unwrap()
        ));
        assert_eq!(engine.snapshot(DeckId::B).position, reference.position);
        assert_eq!(
            engine.snapshot(DeckId::B).requested_speed,
            reference.requested_speed
        );
        assert!((output.next().unwrap() - 6000. / 32768.).abs() < 1e-7);
        assert!((output.next().unwrap() - (6001. + 1. / 15.) / 32768.).abs() < 1e-7);
        engine
            .restore_loop(DeckId::A, Duration::ZERO, Duration::from_secs(1))
            .unwrap();
        engine.activate_loop(DeckId::A).unwrap();
        let before = engine.snapshot(DeckId::A);
        assert!(engine
            .phase_sync_once(DeckId::A, crate::phase_sync::Alignment::Beat)
            .is_err());
        assert!(engine
            .phase_sync_once(DeckId::B, crate::phase_sync::Alignment::Beat)
            .is_err());
        assert_eq!(engine.snapshot(DeckId::A).position, before.position);
        assert_eq!(
            engine.snapshot(DeckId::A).requested_speed,
            before.requested_speed
        );
        engine.exit_loop(DeckId::A).unwrap();
        engine.pause(DeckId::B);
        assert!(engine
            .phase_sync_once(DeckId::A, crate::phase_sync::Alignment::Beat)
            .is_err());
        assert!(!engine.snapshot(DeckId::B).playing);
        engine.play(DeckId::B);
        engine.seek_percent(DeckId::A, 100.).unwrap();
        assert!(engine
            .phase_sync_once(DeckId::A, crate::phase_sync::Alignment::Beat)
            .is_err());
        assert!(!engine.snapshot(DeckId::A).playing);
    }
    #[test]
    fn tempo_matching_uses_manual_grids_effective_rate_and_rejects_invalid_state() {
        let (mixer, _output) = rodio::mixer::mixer(1, 48000);
        let engine = DualDeckEngine::from_mixer(mixer, 1, 48000);
        assert!(engine.tempo_match_factor(DeckId::A).is_err());
        let a = crate::test_support::wav_samples(&vec![4096; 192000], 192000, 1);
        let b = crate::test_support::wav_samples(&vec![4096; 176400], 44100, 1);
        engine.load_a(a.path()).unwrap();
        engine.load_b(b.path()).unwrap();
        let grid = |bpm| Some(crate::beatgrid::BeatGrid::new(bpm, Duration::ZERO).unwrap());
        engine.set_grid(DeckId::A, grid(120.)).unwrap();
        assert!(engine.tempo_match_factor(DeckId::A).is_err());
        engine.set_grid(DeckId::B, grid(127.)).unwrap();
        engine.set_speed(DeckId::B, 1.03123456).unwrap();
        let expected_bpm = 127. * engine.snapshot(DeckId::B).effective_speed;
        let factor = engine.tempo_match_factor(DeckId::A).unwrap();
        assert_eq!(factor, expected_bpm / 120.);
        engine.set_speed(DeckId::A, factor).unwrap();
        assert!(
            (120. * engine.snapshot(DeckId::A).effective_speed - expected_bpm).abs()
                <= 120. / 48000. / 2. + 1e-10
        );
        engine.play(DeckId::B);
        engine.set_nudge(DeckId::B, 1).unwrap();
        assert!(engine.tempo_match_factor(DeckId::A).is_err());
        assert!(engine.tempo_match_factor(DeckId::B).is_err());
        engine.set_nudge(DeckId::B, 0).unwrap();
        engine.set_grid(DeckId::A, grid(40.)).unwrap();
        engine.set_grid(DeckId::B, grid(240.)).unwrap();
        let before = engine.snapshot(DeckId::A).requested_speed;
        assert!(engine.tempo_match_factor(DeckId::A).is_err());
        assert!(engine.tempo_match_factor(DeckId::B).is_err());
        assert_eq!(engine.snapshot(DeckId::A).requested_speed, before);
        engine.set_grid(DeckId::A, grid(120.)).unwrap();
        engine.set_grid(DeckId::B, grid(240.)).unwrap();
        engine.set_speed(DeckId::B, 1.).unwrap();
        assert_eq!(engine.tempo_match_factor(DeckId::A).unwrap(), 2.);
        engine
            .set_grid(
                DeckId::A,
                Some(
                    crate::beatgrid::BeatGrid::new(120., Duration::ZERO)
                        .unwrap()
                        .with_tempo_change(1, 110.)
                        .unwrap(),
                ),
            )
            .unwrap();
        assert!(engine
            .tempo_match_factor(DeckId::A)
            .unwrap_err()
            .contains("constant-tempo"));
        engine.set_speed(DeckId::A, 1.).unwrap();
        engine.set_grid(DeckId::A, grid(120.)).unwrap();
        assert_eq!(engine.tempo_match_factor(DeckId::B).unwrap(), 0.5);
    }
    #[test]
    fn loop_enable_preserves_inside_phase_reloop_restarts_and_both_preserve_transport() {
        let (mixer, mut output) = rodio::mixer::mixer(1, 48000);
        let engine = DualDeckEngine::from_mixer(mixer, 1, 48000);
        let samples: Vec<i16> = (0..192000).map(|i| (i % 10000) as i16).collect();
        let a = crate::test_support::wav_samples(&samples, 48000, 1);
        let b = wav_file(4096, 192000);
        engine.load_a(a.path()).unwrap();
        engine.load_b(b.path()).unwrap();
        engine.set_levels(MixerLevels {
            crossfader: 0.,
            channel_a: 1.,
            channel_b: 1.,
        });
        engine.play(DeckId::A);
        engine.play(DeckId::B);
        engine
            .restore_loop(DeckId::A, Duration::from_secs(1), Duration::from_secs(3))
            .unwrap();
        engine
            .seek_position(DeckId::A, Duration::from_secs(2))
            .unwrap();
        let before = engine.snapshot(DeckId::A).position;
        let volumes = engine.output_volumes();
        engine.activate_loop(DeckId::A).unwrap();
        assert_eq!(engine.snapshot(DeckId::A).position, before);
        assert!(engine.snapshot(DeckId::A).playing);
        assert!((output.next().unwrap() - 6000. / 32768.).abs() < 1e-6);
        engine.reloop(DeckId::A).unwrap();
        assert_eq!(engine.snapshot(DeckId::A).position, Duration::from_secs(1));
        assert!((output.next().unwrap() - 8000. / 32768.).abs() < 1e-6);
        engine.pause(DeckId::A);
        engine
            .seek_position(DeckId::A, Duration::from_millis(2250))
            .unwrap();
        engine.activate_loop(DeckId::A).unwrap();
        assert_eq!(
            engine.snapshot(DeckId::A).position,
            Duration::from_millis(2250)
        );
        assert!(!engine.snapshot(DeckId::A).playing);
        engine.reloop(DeckId::A).unwrap();
        assert_eq!(engine.snapshot(DeckId::A).position, Duration::from_secs(1));
        assert!(!engine.snapshot(DeckId::A).playing);
        engine.seek_percent(DeckId::A, 100.).unwrap();
        engine.activate_loop(DeckId::A).unwrap();
        assert!(
            !engine.snapshot(DeckId::A).playing,
            "enabling at EOF must not resume"
        );
        assert_eq!(engine.snapshot(DeckId::A).position, Duration::from_secs(1));
        assert!(engine.snapshot(DeckId::B).playing);
        assert_eq!(engine.output_volumes(), volumes);
    }
    #[test]
    fn pcm_decode_reserves_bounded_memory_and_shared_transfer_avoids_a_second_buffer() {
        let cancel = crate::cancellation::Cancellation::default();
        let mut source = None;
        let stats = crate::looping::measured_heap(|| {
            let pcm = collect_pcm(
                std::iter::repeat_n(0.25, 1000000),
                1000000,
                2000000,
                &cancel,
            )
            .unwrap();
            source = Some(PcmSource::new(1, 48000, pcm));
        });
        assert_eq!(source.unwrap().frames(), 1000000);
        assert_eq!(stats.reallocations, 0);
        assert_eq!(stats.allocations, 2);
        assert!(
            stats.peak_bytes >= 4000000 && stats.peak_bytes <= 4001024,
            "{stats:?}"
        );
        assert_eq!(stats.deallocations, 0);
        let small = collect_pcm(std::iter::repeat_n(0.5, 3), usize::MAX, 10, &cancel).unwrap();
        assert_eq!(small.len(), 3);
        assert!(small.capacity() <= 10);
        assert!(collect_pcm(std::iter::repeat_n(0.5, 11), 0, 10, &cancel).is_err());
        println!("isolated1M-sample decode/shared ownership: {stats:?}");
    }
    #[test]
    fn cancelled_decode_stops_midstream_and_never_opens_pre_cancelled_paths() {
        let cancel = crate::cancellation::Cancellation::default();
        let consumed = Cell::new(0);
        let iterator = (0..100000).map(|i| {
            consumed.set(i + 1);
            if i == 5000 {
                cancel.request();
            }
            0.25
        });
        assert!(collect_pcm(iterator, 0, 100000, &cancel)
            .unwrap_err()
            .contains("cancelled"));
        assert!((5001..=9096).contains(&consumed.get()));
        assert!(
            PreparedTrack::open_cancellable(Path::new("does-not-exist.wav"), &cancel)
                .err()
                .unwrap()
                .contains("cancelled")
        );
    }
    #[test]
    fn cli_completion_wait_uses_render_eof_while_installed_queues_remain_alive() {
        let (mixer, mut output) = rodio::mixer::mixer(1, 48000);
        let engine = DualDeckEngine::from_mixer(mixer, 1, 48000);
        engine.wait_for_end(); // No loaded decks must not block.
        let a = wav_file(8192, 480);
        let b = wav_file(4096, 960);
        engine.load_a(a.path()).unwrap();
        engine.load_b(b.path()).unwrap();
        engine.set_speed(DeckId::A, 2.).unwrap();
        engine.play(DeckId::A);
        engine.play(DeckId::B);
        let returned = Arc::new(AtomicBool::new(false));
        let observe = Arc::clone(&returned);
        let (done, wait) = std::sync::mpsc::channel();
        let audio = std::thread::spawn(move || {
            for _ in 0..240 {
                output.next();
            }
            assert!(!observe.load(Ordering::Acquire), "B is still rendering");
            for _ in 0..2000 {
                output.next();
            }
            // Keep the output graph alive until wait returns; waiting for retirement would time out.
            let completed = wait.recv_timeout(Duration::from_secs(5)).is_ok();
            if completed {
                Some(output)
            } else {
                drop(output);
                None
            }
        });
        engine.wait_for_end();
        returned.store(true, Ordering::Release);
        for id in [DeckId::A, DeckId::B] {
            let state = engine.snapshot(id);
            assert_eq!(state.position, state.duration);
            assert!(!state.playing);
            let deck = engine.decks[id.index()].borrow();
            assert!(
                !deck
                    .source_retired
                    .as_ref()
                    .unwrap()
                    .load(Ordering::Acquire),
                "the output graph must still own the renderer at EOF"
            );
        }
        done.send(()).unwrap();
        let output = audio.join().unwrap();
        assert!(output.is_some(), "completion depended on queue destruction");
        drop(output);
    }
    #[test]
    fn loop_commands_preserve_nonintegral_frame_and_fractional_render_phase() {
        fn track(rate: u32) -> PreparedTrack {
            let samples: Vec<_> = (0..1024).map(|i| i as f32 / 1000.).collect();
            PreparedTrack {
                disk_stamp: None,
                keylock: None,
                path: Arc::from(Path::new("frame-loop.wav")),
                title: "frame loop".into(),
                overview: crate::waveform::peak_overview(&samples, 1).into(),
                detail: Arc::new(crate::waveform::DetailPeaks::new(&samples, 1, rate)),
                tempo: None,
                samples: PcmSource::new(1, rate, samples),
            }
        }
        let (mixer, mut output) = rodio::mixer::mixer(1, 48000);
        let engine = DualDeckEngine::from_mixer(mixer, 1, 48000);
        engine.install(DeckId::A, track(48000));
        engine.set_levels(MixerLevels {
            crossfader: 0.,
            channel_a: 1.,
            channel_b: 1.,
        });
        engine.play(DeckId::A);
        output.next();
        output.next();
        let at_two = engine.snapshot(DeckId::A).position;
        assert_eq!(at_two, frame_time(2, 48000));
        engine.set_loop_in(DeckId::A, at_two).unwrap();
        assert_eq!(engine.snapshot(DeckId::A).loop_in, Some(at_two));
        output.next();
        engine
            .set_loop_out(DeckId::A, engine.snapshot(DeckId::A).position)
            .unwrap();
        assert_eq!(
            engine.snapshot(DeckId::A).loop_out,
            Some(frame_time(3, 48000))
        );
        engine
            .restore_loop(DeckId::A, Duration::ZERO, frame_time(8, 48000))
            .unwrap();
        engine.reloop(DeckId::A).unwrap();
        for _ in 0..2 {
            output.next();
        }
        engine.resize_loop(DeckId::A, false).unwrap();
        assert_eq!(engine.snapshot(DeckId::A).position, at_two);
        assert!((output.next().unwrap() - 0.002).abs() < 1e-8);
        engine.resize_loop(DeckId::A, true).unwrap();
        engine.reloop(DeckId::A).unwrap();
        for _ in 0..6 {
            output.next();
        }
        engine.resize_loop(DeckId::A, false).unwrap();
        engine.resize_loop(DeckId::A, true).unwrap();
        assert_eq!(
            engine.snapshot(DeckId::A).position,
            at_two,
            "back-to-back controls retain mapped pending phase"
        );
        assert!((output.next().unwrap() - 0.002).abs() < 1e-8);
        engine.install(DeckId::A, track(44100));
        engine
            .restore_loop(DeckId::A, Duration::ZERO, frame_time(128, 44100))
            .unwrap();
        engine.reloop(DeckId::A).unwrap();
        engine.play(DeckId::A);
        for _ in 0..37 {
            output.next();
        }
        let fractional = engine.snapshot(DeckId::A).position;
        engine.resize_loop(DeckId::A, false).unwrap();
        assert_eq!(engine.snapshot(DeckId::A).position, fractional);
        let expected = 37. * 44100. / 48000. / 1000.;
        assert!(
            (f64::from(output.next().unwrap()) - expected).abs() < 1e-8,
            "resize must not floor fractional source frame"
        );
        let after = engine.snapshot(DeckId::A).position;
        engine.exit_loop(DeckId::A).unwrap();
        assert_eq!(engine.snapshot(DeckId::A).position, after);
        engine.pause(DeckId::A);
        assert_eq!(engine.snapshot(DeckId::A).position, after);
        for _ in 0..1000 {
            output.next();
        }
        assert_eq!(engine.snapshot(DeckId::A).position, after);
    }
    #[test]
    fn short_nudge_flanks_preserve_rendered_ramp_and_exact_output_frame_phase() {
        for (source_rate, output_rate, channels) in
            [(44100, 48000, 2), (48000, 48000, 1), (96000, 44100, 2)]
        {
            let (mixer, mut output) = rodio::mixer::mixer(channels, output_rate);
            let engine = DualDeckEngine::from_mixer(mixer, channels, output_rate);
            let samples: Vec<_> = (0..source_rate)
                .flat_map(|frame| {
                    let v = frame as f32 / 100000.;
                    [v, -v]
                })
                .collect();
            engine.install(
                DeckId::A,
                PreparedTrack {
                    disk_stamp: None,
                    keylock: None,
                    path: Arc::from(Path::new("ramp-nudge.wav")),
                    title: "ramp".into(),
                    overview: crate::waveform::peak_overview(&samples, 2).into(),
                    detail: Arc::new(crate::waveform::DetailPeaks::new(&samples, 2, source_rate)),
                    tempo: None,
                    samples: PcmSource::new(2, source_rate, samples),
                },
            );
            engine.set_levels(MixerLevels {
                crossfader: 0.,
                channel_a: 1.,
                channel_b: 1.,
            });
            engine.play(DeckId::A);
            let installed = Arc::clone(engine.decks[0].borrow().render.as_ref().unwrap());
            let mut phase = 0u128;
            for step in 0..50 {
                let before = engine.snapshot(DeckId::A).position;
                engine
                    .set_nudge(DeckId::A, [1, 0, -1, 0][step % 4])
                    .unwrap();
                if step == 25 {
                    engine.set_speed(DeckId::A, 1.1).unwrap();
                }
                assert_eq!(engine.snapshot(DeckId::A).position, before);
                let rate = engine.decks[0].borrow().speed.unwrap().output_rate().get();
                for _ in 0..37 {
                    let expected = (phase as f64 / f64::from(output_rate) / 100000.) as f32;
                    let left = output.next().unwrap();
                    assert!(
                        (left - expected).abs() < 0.0000002,
                        "source{source_rate} output{output_rate} step{step}: {left} vs {expected}"
                    );
                    if channels == 2 {
                        assert!((output.next().unwrap() + left).abs() < 0.0000002);
                    }
                    phase += u128::from(rate);
                    let expected_ns = (phase * 1_000_000_000)
                        .div_ceil(u128::from(source_rate) * u128::from(output_rate))
                        as u64;
                    assert_eq!(
                        engine.snapshot(DeckId::A).position,
                        Duration::from_nanos(expected_ns)
                    );
                }
                assert!(Arc::ptr_eq(
                    &installed,
                    engine.decks[0].borrow().render.as_ref().unwrap()
                ));
                assert!(
                    engine.retired.borrow().is_empty(),
                    "rate gestures must not replace the source"
                );
            }
            engine.set_nudge(DeckId::A, 0).unwrap();
            assert_eq!(engine.snapshot(DeckId::A).requested_speed, 1.1);
        }
    }
    #[test]
    fn replaced_pcm_survives_audio_queue_drop_until_control_plane_reclamation() {
        for warmup in [0, 1000] {
            let (mixer, mut output) = rodio::mixer::mixer(1, 48000);
            let engine = DualDeckEngine::from_mixer(mixer, 1, 48000);
            let file = wav_file(8192, 48000);
            let next = wav_file(4096, 48000);
            let track = PreparedTrack::open(file.path()).unwrap();
            let storage = track.samples.storage_weak();
            engine.install(DeckId::A, track);
            let meter_storage = Arc::downgrade(engine.decks[0].borrow().meter.as_ref().unwrap());
            let released = Arc::clone(engine.decks[0].borrow().source_retired.as_ref().unwrap());
            engine.play(DeckId::A);
            for _ in 0..warmup {
                output.next();
            }
            engine.load_a(next.path()).unwrap();
            if warmup == 0 {
                // No renderer took the first installation. Superseding it on the control thread
                // destroys its source immediately, then collection releases the retained owners.
                assert!(released.load(Ordering::Acquire));
                assert_eq!(storage.strong_count(), 1);
                assert_eq!(meter_storage.strong_count(), 1);
                engine.collect_retired();
                assert!(engine.retired.borrow().is_empty());
                assert_eq!(storage.strong_count(), 0);
                assert_eq!(meter_storage.strong_count(), 0);
                continue;
            }
            assert!(!released.load(Ordering::Acquire));
            engine.collect_retired();
            assert_eq!(engine.retired.borrow().len(), 1);
            assert!(storage.strong_count() >= 2);
            let observe = storage.clone();
            let observe_meter = meter_storage.clone();
            let audio = std::thread::spawn(move || {
                for _ in 0..1000 {
                    output.next();
                }
                // Destruction of the mixer also exercises retirement of a still queued source.
                drop(output);
                assert_eq!(
                    observe_meter.strong_count(),
                    1,
                    "control plane retains retired meter allocation"
                );
                assert_eq!(
                    observe.strong_count(),
                    1,
                    "control-plane owner must retain PCM after audio queue destruction"
                );
                std::thread::current().id()
            });
            assert_ne!(audio.join().unwrap(), std::thread::current().id());
            assert_eq!(storage.strong_count(), 1);
            assert!(engine.retired.borrow()[0].released.load(Ordering::Acquire));
            engine.collect_retired();
            assert_eq!(storage.strong_count(), 0);
            assert_eq!(meter_storage.strong_count(), 0);
            assert!(engine.retired.borrow().is_empty());
        }
    }
    #[test]
    fn injected_output_outlives_engine_and_releases_the_last_deck_at_shutdown() {
        let (mixer, mut output) = rodio::mixer::mixer(2, 48_000);
        let engine = DualDeckEngine::from_mixer(mixer, 2, 48_000);
        let file = wav_file(8192, 4800);
        let track = PreparedTrack::open(file.path()).unwrap();
        let storage = track.samples.storage_weak();
        engine.install(DeckId::A, track);
        engine.play(DeckId::A);
        assert_eq!(output.next(), Some(0.125));
        drop(engine);
        assert_eq!(output.next(), Some(0.125));
        let heap = crate::test_alloc::measured_heap(|| {
            for _ in 0..8 {
                assert_eq!(output.next(), Some(0.));
            }
        });
        assert_eq!((heap.allocations, heap.deallocations), (0, 0));
        assert_ne!(storage.strong_count(), 0);
        drop(output);
        assert_eq!(storage.strong_count(), 0);
    }
    #[test]
    fn nudge_release_tracks_latest_base_and_transport_cancels_without_state_loss() {
        let (mixer, mut output) = rodio::mixer::mixer(1, 48000);
        let engine = DualDeckEngine::from_mixer(mixer, 1, 48000);
        engine.set_nudge(DeckId::A, 0).unwrap();
        assert!(engine.set_nudge(DeckId::A, 1).is_err());
        let file = wav_file(8192, 48000 * 8);
        let other = wav_file(4096, 48000 * 8);
        engine.load_a(file.path()).unwrap();
        engine.load_b(other.path()).unwrap();
        engine.set_speed(DeckId::A, 1.1).unwrap();
        assert!(engine.set_nudge(DeckId::A, 1).is_err());
        let grid = crate::beatgrid::BeatGrid::new(120., Duration::ZERO).unwrap();
        engine.set_grid(DeckId::A, Some(grid)).unwrap();
        engine.set_levels(MixerLevels {
            channel_a: 0.6,
            channel_b: 0.8,
            crossfader: 0.3,
        });
        let volumes = engine.output_volumes();
        engine
            .restore_loop(
                DeckId::A,
                Duration::from_millis(500),
                Duration::from_millis(1500),
            )
            .unwrap();
        engine.activate_loop(DeckId::A).unwrap();
        engine.play(DeckId::A);
        engine.play(DeckId::B);
        engine.set_nudge(DeckId::A, 1).unwrap();
        let active = engine.snapshot(DeckId::A);
        assert_eq!(active.requested_speed, 1.1);
        assert_eq!(active.nudge_direction, 1);
        assert!((active.effective_speed - 1.122).abs() < 1e-9);
        assert!(active.loop_active && active.playing);
        output.by_ref().take(12000).for_each(drop);
        assert!((engine.snapshot(DeckId::A).position.as_secs_f64() - 0.7805).abs() < 0.025);
        let phase = engine.snapshot(DeckId::A).position;
        engine.set_speed(DeckId::A, 1.2).unwrap();
        assert_eq!(engine.snapshot(DeckId::A).position, phase);
        assert!((engine.snapshot(DeckId::A).effective_speed - 1.224).abs() < 1e-9);
        let before = engine.snapshot(DeckId::A);
        assert!(engine.set_speed(DeckId::A, 2.).is_err());
        assert!(engine.set_nudge(DeckId::A, 2).is_err());
        assert_eq!(
            engine.snapshot(DeckId::A).requested_speed,
            before.requested_speed
        );
        assert_eq!(engine.snapshot(DeckId::A).position, before.position);
        engine.set_nudge(DeckId::A, 0).unwrap();
        let released = engine.snapshot(DeckId::A);
        assert_eq!(released.requested_speed, 1.2);
        assert_eq!(released.effective_speed, 1.2);
        assert_eq!(released.position, phase);
        assert!(released.loop_active && released.playing);
        engine.set_nudge(DeckId::A, -1).unwrap();
        engine.pause(DeckId::A);
        let paused = engine.snapshot(DeckId::A);
        assert_eq!(paused.nudge_direction, 0);
        assert_eq!(paused.effective_speed, 1.2);
        assert!(paused.loop_active && !paused.playing);
        engine.play(DeckId::A);
        engine.set_nudge(DeckId::A, -1).unwrap();
        engine.seek_percent(DeckId::A, 50.).unwrap();
        assert_eq!(engine.snapshot(DeckId::A).nudge_direction, 0);
        assert_eq!(engine.snapshot(DeckId::A).position, Duration::from_secs(4));
        engine.set_nudge(DeckId::A, 1).unwrap();
        engine.cue(DeckId::A);
        assert_eq!(engine.snapshot(DeckId::A).nudge_direction, 0);
        assert_eq!(engine.snapshot(DeckId::A).requested_speed, 1.2);
        assert!(!engine.snapshot(DeckId::A).playing);
        engine.play(DeckId::A);
        engine.set_nudge(DeckId::A, -1).unwrap();
        assert!(engine.load_a(Path::new("missing-nudge.wav")).is_err());
        assert_eq!(engine.snapshot(DeckId::A).nudge_direction, -1);
        engine.load_a(other.path()).unwrap();
        assert_eq!(engine.snapshot(DeckId::A).nudge_direction, 0);
        assert_eq!(engine.snapshot(DeckId::A).requested_speed, 1.);
        assert!(engine.snapshot(DeckId::B).playing);
        assert_eq!(engine.snapshot(DeckId::B).requested_speed, 1.);
        assert_eq!(engine.output_volumes(), volumes);
        engine.seek_percent(DeckId::A, 99.).unwrap();
        engine.play(DeckId::A);
        engine.set_nudge(DeckId::A, 1).unwrap();
        output.by_ref().take(24000).for_each(drop);
        assert!(!engine.snapshot(DeckId::A).playing);
        engine.set_nudge(DeckId::A, 0).unwrap();
        assert_eq!(engine.snapshot(DeckId::A).nudge_direction, 0);
        assert_eq!(engine.snapshot(DeckId::A).position, Duration::from_secs(8));
        assert!(!engine.snapshot(DeckId::A).playing);
        engine.play(DeckId::A);
        assert_eq!(engine.snapshot(DeckId::A).nudge_direction, 0);
    }
    #[test]
    fn nudge_steady_signal_pitch_returns_to_updated_base_on_release() {
        let (mixer, mut output) = rodio::mixer::mixer(2, 48000);
        let engine = DualDeckEngine::from_mixer(mixer, 2, 48000);
        let samples: Vec<_> = (0..96000)
            .flat_map(|frame| {
                let value = 0.25 * (std::f32::consts::TAU * 440. * frame as f32 / 48000.).sin();
                [value, -value]
            })
            .collect();
        engine.install(
            DeckId::A,
            PreparedTrack {
                disk_stamp: None,
                keylock: None,
                path: Arc::from(Path::new("nudge-tone.wav")),
                title: "nudge tone".into(),
                overview: crate::waveform::peak_overview(&samples, 2).into(),
                detail: Arc::new(crate::waveform::DetailPeaks::new(&samples, 2, 48000)),
                tempo: None,
                samples: PcmSource::new(2, 48000, samples),
            },
        );
        engine.set_levels(MixerLevels {
            channel_a: 1.,
            channel_b: 1.,
            crossfader: 0.,
        });
        engine.play(DeckId::A);
        for (direction, base) in [(1, 1.), (0, 1.), (-1, 1.), (1, 1.05), (0, 1.05)] {
            engine.set_speed(DeckId::A, base).unwrap();
            engine.set_nudge(DeckId::A, direction).unwrap();
            output.by_ref().take(8192).for_each(drop);
            let rendered: Vec<_> = output.by_ref().take(19200).collect();
            assert_eq!(rendered.len(), 19200);
            let left: Vec<_> = rendered
                .as_chunks::<2>()
                .0
                .iter()
                .map(|frame| {
                    assert!((frame[0] + frame[1]).abs() < 1e-5);
                    frame[0]
                })
                .collect();
            let crossings = left.windows(2).filter(|w| w[0] <= 0. && w[1] > 0.).count();
            let measured = crossings as f64 * 48000. / left.len() as f64;
            let expected = 440. * engine.snapshot(DeckId::A).effective_speed;
            assert!(
                (measured - expected).abs() <= 5.1,
                "direction{direction}, base{base}, measured{measured}"
            );
            assert_eq!(engine.snapshot(DeckId::A).requested_speed, base);
        }
    }
    #[test]
    fn changed_rate_loop_wraps_and_resizes_render_only_region_samples_after_settling() {
        let (mixer, mut output) = rodio::mixer::mixer(2, 48000);
        let engine = DualDeckEngine::from_mixer(mixer, 2, 48000);
        let samples: Vec<_> = (0..48000)
            .flat_map(|frame| {
                let value = if (12000..24000).contains(&frame) {
                    0.4
                } else {
                    0.8
                };
                [value, -value]
            })
            .collect();
        engine.install(
            DeckId::A,
            PreparedTrack {
                disk_stamp: None,
                keylock: None,
                path: Arc::from(Path::new("speed-loop.wav")),
                title: "speed loop".into(),
                overview: crate::waveform::peak_overview(&samples, 2).into(),
                detail: Arc::new(crate::waveform::DetailPeaks::new(&samples, 2, 48000)),
                tempo: None,
                samples: PcmSource::new(2, 48000, samples),
            },
        );
        engine.set_levels(MixerLevels {
            channel_a: 0.5,
            channel_b: 1.,
            crossfader: 0.,
        });
        engine
            .restore_loop(
                DeckId::A,
                Duration::from_millis(250),
                Duration::from_millis(500),
            )
            .unwrap();
        engine.activate_loop(DeckId::A).unwrap();
        engine.set_speed(DeckId::A, 1.5).unwrap();
        engine.play(DeckId::A);
        for stage in 0..3 {
            if stage == 1 {
                engine.resize_loop(DeckId::A, false).unwrap();
            }
            if stage == 2 {
                engine.set_speed(DeckId::A, 0.75).unwrap();
            }
            // Control-plane replacement has an existing queue/control settling interval.
            // Steady-state assertions deliberately do not qualify the transition itself.
            output.by_ref().take(8192).for_each(drop);
            let rendered: Vec<_> = output.by_ref().take(48000 * 2 * 2).collect();
            assert_eq!(rendered.len(), 48000 * 2 * 2);
            for frame in rendered.as_chunks::<2>().0 {
                assert!((frame[0] - 0.2).abs() < 1e-6, "stage{stage}: {frame:?}");
                assert!((frame[1] + 0.2).abs() < 1e-6);
            }
            let snapshot = engine.snapshot(DeckId::A);
            assert!(snapshot.playing && snapshot.loop_active);
            assert!((snapshot.loop_in.unwrap()..snapshot.loop_out.unwrap())
                .contains(&snapshot.position));
        }
    }
    #[test]
    fn speed_offline_render_measures_pitch_duration_stereo_and_source_time() {
        for (base, factor) in [
            (48000, 0.5),
            (48000, 1.),
            (48000, 1.25),
            (48000, 2.),
            (44100, 1.333333),
        ] {
            let effective = (f64::from(base) * factor).round() / f64::from(base);
            let (mixer, mut output) = rodio::mixer::mixer(2, 48000);
            let engine = DualDeckEngine::from_mixer(mixer, 2, 48000);
            let samples: Vec<_> = (0..base)
                .flat_map(|frame| {
                    let value =
                        0.25 * (std::f32::consts::TAU * 440. * frame as f32 / base as f32).sin();
                    [value, -value]
                })
                .collect();
            engine.install(
                DeckId::A,
                PreparedTrack {
                    disk_stamp: None,
                    keylock: None,
                    path: Arc::from(Path::new("speed-tone.wav")),
                    title: "speed tone".into(),
                    overview: crate::waveform::peak_overview(&samples, 2).into(),
                    detail: Arc::new(crate::waveform::DetailPeaks::new(&samples, 2, base)),
                    tempo: None,
                    samples: PcmSource::new(2, base, samples),
                },
            );
            engine.set_levels(MixerLevels {
                channel_a: 1.,
                channel_b: 1.,
                crossfader: 0.,
            });
            engine.set_speed(DeckId::A, factor).unwrap();
            engine.play(DeckId::A);
            let mut rendered: Vec<_> = output.by_ref().take(19200).collect();

            let left: Vec<_> = rendered
                .as_chunks::<2>()
                .0
                .iter()
                .map(|frame| {
                    assert!((frame[0] + frame[1]).abs() < 1e-5);
                    frame[0]
                })
                .collect();
            let first_signal = left.iter().position(|sample| sample.abs() > 1e-5).unwrap();
            let signal = &left[first_signal..];
            let expected_source_time = signal.len() as f64 / 48000. * effective;
            // Measure from the first audible sample to exclude any lead-in.
            let position = engine.snapshot(DeckId::A).position.as_secs_f64();
            assert!(
                (position - expected_source_time).abs() <= 0.005 * effective + 2. / f64::from(base),
                "factor {factor}: source time {position}, expected near {expected_source_time}"
            );
            let crossings = signal
                .windows(2)
                .filter(|w| w[0] <= 0. && w[1] > 0.)
                .count();
            let frequency = crossings as f64 * 48000. / signal.len() as f64;
            // A finite zero-crossing window has one-crossing frequency resolution.
            let resolution = 48000. / signal.len() as f64;
            assert!(
                (frequency - 440. * effective).abs() <= resolution + 0.01,
                "factor {factor}, measured {frequency} Hz"
            );
            rendered.extend(output.by_ref().take(48000 * 6));
            let last = rendered
                .as_chunks::<2>()
                .0
                .iter()
                .rposition(|frame| frame[0].abs() > 1e-5)
                .unwrap()
                + 1;
            let first = rendered
                .as_chunks::<2>()
                .0
                .iter()
                .position(|frame| frame[0].abs() > 1e-5)
                .unwrap();
            let span = last - first;
            assert!(
                (span as f64 - 48000. / effective).abs() <= 4.,
                "factor {factor}, signal span {span}, leading silent frames {first}"
            );
            eprintln!(
                "source {base} Hz speed {factor} (effective {effective}): leading silence {first} output frames, signal span {span} frames"
            );
            assert!(!engine.snapshot(DeckId::A).playing);
            assert_eq!(engine.snapshot(DeckId::A).position, Duration::from_secs(1));
        }
    }
    #[test]
    fn speed_controls_preserve_loop_phase_transport_grid_gains_and_reset_on_new_track() {
        let (mixer, mut output) = rodio::mixer::mixer(1, 48000);
        let engine = DualDeckEngine::from_mixer(mixer, 1, 48000);
        assert!(engine.set_speed(DeckId::A, 1.25).is_err());
        let file = wav_file(8192, 48000 * 8);
        let other = wav_file(4096, 48000 * 8);
        engine.load_a(file.path()).unwrap();
        engine.load_b(other.path()).unwrap();
        let grid = crate::beatgrid::BeatGrid::new(120., Duration::ZERO).unwrap();
        engine.set_grid(DeckId::A, Some(grid)).unwrap();
        engine.set_levels(MixerLevels {
            channel_a: 0.6,
            channel_b: 0.8,
            crossfader: 0.3,
        });
        let volumes = engine.output_volumes();
        engine
            .seek_position(DeckId::A, Duration::from_secs(2))
            .unwrap();
        engine.set_speed(DeckId::A, 1.25).unwrap();
        assert_eq!(engine.snapshot(DeckId::A).position, Duration::from_secs(2));
        assert!(!engine.snapshot(DeckId::A).playing);
        engine
            .restore_loop(
                DeckId::A,
                Duration::from_millis(500),
                Duration::from_millis(1500),
            )
            .unwrap();
        engine.activate_loop(DeckId::A).unwrap();
        engine.play(DeckId::A);
        engine.play(DeckId::B);
        output.by_ref().take(24000).for_each(drop);
        let before = engine.snapshot(DeckId::A);
        assert!((before.position.as_secs_f64() - 1.125).abs() < 0.02);
        engine.set_speed(DeckId::A, 0.5).unwrap();
        let after = engine.snapshot(DeckId::A);
        assert_eq!(after.position, before.position);
        assert_eq!(after.loop_out, before.loop_out);
        assert!(after.playing && after.loop_active);
        assert_eq!(engine.snapshot(DeckId::A).grid, Some(grid));
        assert_eq!(engine.output_volumes(), volumes);
        assert!(engine.snapshot(DeckId::B).playing);
        assert_eq!(engine.snapshot(DeckId::B).requested_speed, 1.);
        for value in [f64::NAN, f64::INFINITY, 0., 0.49, 2.01] {
            assert!(engine.set_speed(DeckId::A, value).is_err());
            assert_eq!(engine.snapshot(DeckId::A).position, after.position);
            assert_eq!(engine.snapshot(DeckId::A).requested_speed, 0.5);
        }
        engine.pause(DeckId::A);
        let paused = engine.snapshot(DeckId::A).position;
        output.by_ref().take(4096).for_each(drop);
        assert_eq!(engine.snapshot(DeckId::A).position, paused);
        engine.seek_percent(DeckId::A, 50.).unwrap();
        assert_eq!(engine.snapshot(DeckId::A).position, Duration::from_secs(4));
        assert_eq!(engine.snapshot(DeckId::A).requested_speed, 0.5);
        engine.cue(DeckId::A);
        assert_eq!(engine.snapshot(DeckId::A).position, Duration::ZERO);
        assert_eq!(engine.snapshot(DeckId::A).requested_speed, 0.5);
        assert!(engine.load_a(Path::new("missing-speed.wav")).is_err());
        assert_eq!(engine.snapshot(DeckId::A).requested_speed, 0.5);
        engine.load_a(other.path()).unwrap();
        assert_eq!(engine.snapshot(DeckId::A).requested_speed, 1.);
        assert_eq!(engine.output_volumes(), volumes);
    }
    #[test]
    fn aligned_auto_loop_is_optional_and_validated_before_active_state_changes() {
        let (mixer, _output) = rodio::mixer::mixer(1, 48000);
        let engine = DualDeckEngine::from_mixer(mixer, 1, 48000);
        let file = wav_file(8192, 48000 * 8);
        engine.load_a(file.path()).unwrap();
        engine.load_b(file.path()).unwrap();
        assert!(engine.auto_loop(DeckId::A, 8, true).is_err());
        let grid = crate::beatgrid::BeatGrid::new(120., Duration::from_millis(250)).unwrap();
        engine.set_grid(DeckId::A, Some(grid)).unwrap();
        engine
            .seek_position(DeckId::A, Duration::from_millis(850))
            .unwrap();
        engine.auto_loop(DeckId::A, 8, false).unwrap();
        assert_eq!(
            engine.snapshot(DeckId::A).loop_in,
            Some(Duration::from_millis(850))
        );
        engine
            .seek_position(DeckId::A, Duration::from_millis(850))
            .unwrap();
        engine.auto_loop(DeckId::A, 8, true).unwrap();
        let snapshot = engine.snapshot(DeckId::A);
        assert_eq!(snapshot.loop_in, Some(Duration::from_millis(750)));
        assert_eq!(snapshot.loop_out, Some(Duration::from_millis(1250)));
        assert!(snapshot.loop_active);
        assert!(!snapshot.playing);
        let volumes = engine.output_volumes();
        engine.play(DeckId::A);
        engine.play(DeckId::B);
        engine
            .restore_loop(
                DeckId::A,
                Duration::from_millis(7400),
                Duration::from_millis(7900),
            )
            .unwrap();
        engine.activate_loop(DeckId::A).unwrap();
        let before = engine.snapshot(DeckId::A);
        assert!(engine.auto_loop(DeckId::A, 32, true).is_err());
        let after = engine.snapshot(DeckId::A);
        assert_eq!(after.position, before.position);
        assert_eq!(after.loop_in, before.loop_in);
        assert_eq!(after.loop_out, before.loop_out);
        assert!(after.playing && after.loop_active);
        assert_eq!(after.grid, Some(grid));
        assert_eq!(engine.output_volumes(), volumes);
        assert!(engine.snapshot(DeckId::B).playing);
        assert!(engine.snapshot(DeckId::B).loop_in.is_none());
        engine.seek_percent(DeckId::A, 100.).unwrap();
        assert!(engine.auto_loop(DeckId::A, 1, true).is_err());
        assert_eq!(engine.snapshot(DeckId::A).position, Duration::from_secs(8));
    }
    #[test]
    fn auto_loop_resize_preserves_play_state_phase_grid_gains_and_other_deck() {
        let (mixer, mut output) = rodio::mixer::mixer(1, 48000);
        let engine = DualDeckEngine::from_mixer(mixer, 1, 48000);
        assert!(engine.auto_loop(DeckId::A, 32, false).is_err());
        let file = wav_file(8192, 48000 * 12);
        engine.load_a(file.path()).unwrap();
        engine.load_b(file.path()).unwrap();
        assert!(engine.auto_loop(DeckId::A, 32, false).is_err());
        let grid = crate::beatgrid::BeatGrid::new(120., Duration::from_millis(250)).unwrap();
        engine.set_grid(DeckId::A, Some(grid)).unwrap();
        engine
            .seek_position(DeckId::A, Duration::from_millis(1250))
            .unwrap();
        engine.auto_loop(DeckId::A, 32, false).unwrap();
        assert!(!engine.snapshot(DeckId::A).playing);
        assert_eq!(
            engine.snapshot(DeckId::A).loop_in,
            Some(Duration::from_millis(1250))
        );
        assert_eq!(
            engine.snapshot(DeckId::A).loop_out,
            Some(Duration::from_millis(3250))
        );
        engine.set_levels(MixerLevels {
            channel_a: 0.6,
            channel_b: 0.8,
            crossfader: 0.3,
        });
        let volumes = engine.output_volumes();
        engine.play(DeckId::A);
        engine.play(DeckId::B);
        output.by_ref().take(48000 * 3 / 2).for_each(drop);
        let before_half = engine.snapshot(DeckId::A).position;
        let start = Duration::from_millis(1250);
        assert!(before_half > Duration::from_millis(2250));
        let expected =
            start + Duration::from_nanos(((before_half - start).as_nanos() % 1_000_000_000) as u64);
        engine.resize_loop(DeckId::A, false).unwrap();
        let snapshot = engine.snapshot(DeckId::A);
        assert!(snapshot.playing && snapshot.loop_active);
        assert!(
            (Duration::from_millis(1250)..Duration::from_millis(2250)).contains(&snapshot.position)
        );
        assert_eq!(
            snapshot.position, expected,
            "Halving must wrap phase, not reset to In"
        );
        assert_ne!(snapshot.position, start);
        engine.resize_loop(DeckId::A, true).unwrap();
        assert_eq!(
            engine.snapshot(DeckId::A).position,
            expected,
            "Doubling must retain the mapped phase"
        );
        assert_eq!(
            engine.snapshot(DeckId::A).loop_out,
            Some(Duration::from_millis(3250))
        );
        assert_eq!(engine.snapshot(DeckId::A).grid, Some(grid));
        assert_eq!(engine.output_volumes(), volumes);
        assert!(engine.snapshot(DeckId::B).playing);
        assert!(engine.snapshot(DeckId::B).loop_in.is_none());
        let before = engine.snapshot(DeckId::A);
        assert!(engine.auto_loop(DeckId::A, 256, false).is_err());
        let after = engine.snapshot(DeckId::A);
        assert_eq!(before.loop_out, after.loop_out);
        assert_eq!(before.position, after.position);
        assert!(after.loop_active);
        engine.exit_loop(DeckId::A).unwrap();
        let before = engine.snapshot(DeckId::A).position;
        engine.resize_loop(DeckId::A, false).unwrap();
        assert_eq!(engine.snapshot(DeckId::A).position, before);
        assert!(!engine.snapshot(DeckId::A).loop_active);
        engine.pause(DeckId::A);
        engine
            .restore_loop(
                DeckId::A,
                Duration::ZERO,
                crate::looping::frame_time(1, 48000),
            )
            .unwrap();
        assert!(engine.resize_loop(DeckId::A, false).is_err());
    }
    #[test]
    fn saved_bounds_validation_is_atomic_and_frame_aligned_eof_round_trips() {
        let (mixer, _output) = rodio::mixer::mixer(1, 44100);
        let engine = DualDeckEngine::from_mixer(mixer, 1, 44100);
        assert!(engine
            .restore_loop(DeckId::A, Duration::ZERO, Duration::from_secs(1))
            .is_err());
        let file = wav_file(8192, 44101);
        engine.load_a(file.path()).unwrap();
        let end = engine.snapshot(DeckId::A).duration;
        engine.restore_loop(DeckId::A, Duration::ZERO, end).unwrap();
        let saved = engine.snapshot(DeckId::A);
        assert_eq!(saved.loop_out, Some(end));
        engine
            .restore_loop(DeckId::A, saved.loop_in.unwrap(), saved.loop_out.unwrap())
            .unwrap();
        engine.activate_loop(DeckId::A).unwrap();
        engine.play(DeckId::A);
        for (start, end) in [
            (Duration::ZERO, end + Duration::from_nanos(1)),
            (Duration::from_nanos(1), Duration::from_nanos(2)),
            (end, Duration::ZERO),
        ] {
            assert!(engine.restore_loop(DeckId::A, start, end).is_err());
            assert!(engine.snapshot(DeckId::A).loop_active);
            assert_eq!(engine.snapshot(DeckId::A).loop_in, saved.loop_in);
        }
        engine.restore_loop(DeckId::A, Duration::ZERO, end).unwrap();
        assert!(!engine.snapshot(DeckId::A).loop_active);
        assert!(engine.snapshot(DeckId::A).playing);
    }
    #[test]
    fn loop_lifecycle_offline_audio_position_exit_seek_and_track_replacement() {
        let (mixer, mut output) = rodio::mixer::mixer(2, 48_000);
        let engine = DualDeckEngine::from_mixer(mixer, 2, 48_000);
        assert!(engine.set_loop_in(DeckId::A, Duration::ZERO).is_err());
        let samples: Vec<_> = (0..48_000)
            .flat_map(|frame| {
                let v = if frame < 12_000 {
                    0.1
                } else if frame < 24_000 {
                    0.4
                } else {
                    0.8
                };
                [v, -v]
            })
            .collect();
        engine.install(
            DeckId::A,
            PreparedTrack {
                disk_stamp: None,
                keylock: None,
                path: Arc::from(Path::new("loop-test.wav")),
                title: "loop test".into(),
                overview: crate::waveform::peak_overview(&samples, 2).into(),
                detail: Arc::new(crate::waveform::DetailPeaks::new(&samples, 2, 48_000)),
                tempo: None,
                samples: PcmSource::new(2, 48_000, samples),
            },
        );
        let other = wav_file(4096, 48_000 * 4);
        engine.load_b(other.path()).unwrap();
        engine.set_levels(MixerLevels {
            crossfader: 0.,
            channel_a: 0.5,
            channel_b: 0.8,
        });
        let volumes = engine.output_volumes();
        let grid = crate::beatgrid::BeatGrid::new(120., Duration::ZERO).unwrap();
        engine.set_grid(DeckId::A, Some(grid)).unwrap();
        assert!(engine.activate_loop(DeckId::A).is_err());
        assert!(engine
            .set_loop_out(DeckId::A, Duration::from_millis(500))
            .is_err());
        engine
            .set_loop_in(DeckId::A, Duration::from_millis(250))
            .unwrap();
        assert!(engine
            .set_loop_out(DeckId::A, Duration::from_millis(250))
            .is_err());
        assert!(engine
            .set_loop_out(DeckId::A, Duration::from_secs(2))
            .is_err());
        engine
            .set_loop_out(DeckId::A, Duration::from_millis(500))
            .unwrap();
        engine.activate_loop(DeckId::A).unwrap();
        assert!(!engine.snapshot(DeckId::A).playing);
        assert_eq!(
            engine.snapshot(DeckId::A).position,
            Duration::from_millis(250)
        );
        engine.play(DeckId::A);
        for _ in 0..5 {
            // More than the entire one-second track: every emitted frame must stay in the loop.
            for frame in output
                .by_ref()
                .take(48_000)
                .collect::<Vec<_>>()
                .as_chunks::<2>()
                .0
            {
                assert!((frame[0] - 0.2).abs() < 1e-6);
                assert!((frame[1] + 0.2).abs() < 1e-6);
            }
            let position = engine.snapshot(DeckId::A).position;
            assert!((Duration::from_millis(250)..Duration::from_millis(500)).contains(&position));
        }
        assert_eq!(engine.snapshot(DeckId::A).grid, Some(grid));
        assert_eq!(engine.output_volumes(), volumes);
        assert_eq!(engine.snapshot(DeckId::B).position, Duration::ZERO);
        engine.pause(DeckId::A);
        let paused = engine.snapshot(DeckId::A).position;
        output.by_ref().take(4096).for_each(drop);
        assert_eq!(engine.snapshot(DeckId::A).position, paused);
        assert!(engine
            .load_a(Path::new("missing-loop-fixture.wav"))
            .is_err());
        assert!(engine.decks[0].borrow().loop_active);
        engine.play(DeckId::A);
        let before = engine.snapshot(DeckId::A).position;
        engine.exit_loop(DeckId::A).unwrap();
        assert!(!engine.decks[0].borrow().loop_active);
        assert_eq!(engine.snapshot(DeckId::A).position, before);
        assert!(engine.snapshot(DeckId::A).playing);
        output.by_ref().take(96_000).for_each(drop);
        assert!(!engine.snapshot(DeckId::A).playing);
        engine.activate_loop(DeckId::A).unwrap();
        assert!(!engine.snapshot(DeckId::A).playing);
        engine.seek_percent(DeckId::A, 75.).unwrap();
        assert!(!engine.decks[0].borrow().loop_active);
        engine.activate_loop(DeckId::A).unwrap();
        engine.cue(DeckId::A);
        assert!(!engine.decks[0].borrow().loop_active);
        assert!(engine.decks[0].borrow().loop_region.is_some());
        engine.activate_loop(DeckId::A).unwrap();
        let original = engine.decks[0].borrow().loop_region;
        assert!(engine
            .set_loop_in(DeckId::A, Duration::from_secs(1))
            .is_err());
        assert_eq!(engine.decks[0].borrow().loop_region, original);
        assert!(engine.decks[0].borrow().loop_active);
        engine.set_loop_in(DeckId::A, Duration::ZERO).unwrap();
        assert!(engine.decks[0].borrow().loop_region.is_none());
        engine
            .set_loop_out(DeckId::A, Duration::from_secs(1))
            .unwrap();
        engine.activate_loop(DeckId::A).unwrap();
        engine.load_a(other.path()).unwrap();
        assert!(engine.decks[0].borrow().loop_region.is_none());
        assert!(!engine.decks[0].borrow().loop_active);
    }
    #[test]
    fn absolute_cue_seek_preserves_transport_grid_other_deck_and_rejects_outside_source() {
        let (mixer, _output) = rodio::mixer::mixer(1, 48_000);
        let engine = DualDeckEngine::from_mixer(mixer, 1, 48_000);
        assert!(engine.seek_position(DeckId::A, Duration::ZERO).is_err());
        let file = wav_file(8192, 48_000 * 4);
        engine.load_a(file.path()).unwrap();
        engine.load_b(file.path()).unwrap();
        engine.set_levels(MixerLevels {
            crossfader: 0.3,
            channel_a: 0.6,
            channel_b: 0.8,
        });
        let gains = engine.output_volumes();
        let grid = crate::beatgrid::BeatGrid::new(128.5, Duration::ZERO).unwrap();
        engine.set_grid(DeckId::A, Some(grid)).unwrap();
        let target = Duration::new(1, 123456789);
        engine.seek_position(DeckId::A, target).unwrap();
        assert_eq!(engine.snapshot(DeckId::A).position, target);
        assert!(!engine.snapshot(DeckId::A).playing);
        engine.play(DeckId::A);
        engine.play(DeckId::B);
        engine.seek_position(DeckId::A, target).unwrap();
        assert!(engine.snapshot(DeckId::A).playing);
        assert!(engine.snapshot(DeckId::B).playing);
        assert_eq!(engine.snapshot(DeckId::B).position, Duration::ZERO);
        assert_eq!(engine.snapshot(DeckId::A).grid, Some(grid));
        assert_eq!(engine.output_volumes(), gains);
        assert!(engine
            .seek_position(DeckId::A, Duration::from_secs(5))
            .is_err());
        assert_eq!(engine.snapshot(DeckId::A).position, target);
        assert!(engine.snapshot(DeckId::A).playing);
    }
    #[test]
    fn manual_grid_belongs_to_its_track_and_survives_transport_but_not_reload() {
        let (mixer, _output) = rodio::mixer::mixer(1, 48_000);
        let engine = DualDeckEngine::from_mixer(mixer, 1, 48_000);
        assert!(engine.set_grid_here(DeckId::A, 120.0).is_err());
        let wav = wav_file(8192, 48_000);
        engine.load_a(wav.path()).unwrap();
        engine.load_b(wav.path()).unwrap();
        engine.seek_percent(DeckId::A, 50.0).unwrap();
        engine.set_grid_here(DeckId::A, 120.0).unwrap();
        engine.set_grid_here(DeckId::B, 90.0).unwrap();
        let left = engine.snapshot(DeckId::A).grid;
        let right = engine.snapshot(DeckId::B).grid;
        engine.play(DeckId::A);
        assert!(engine.set_grid_here(DeckId::A, f64::NAN).is_err());
        assert_eq!(engine.snapshot(DeckId::A).grid, left);
        assert!(engine.snapshot(DeckId::A).playing);
        engine.seek_percent(DeckId::A, 75.0).unwrap();
        assert_eq!(engine.snapshot(DeckId::A).grid, left);
        engine.cue(DeckId::A);
        assert_eq!(engine.snapshot(DeckId::A).grid, left);
        engine.seek_percent(DeckId::A, 100.0).unwrap();
        engine.play(DeckId::A);
        assert_eq!(engine.snapshot(DeckId::A).grid, left);
        assert_eq!(engine.snapshot(DeckId::A).position, Duration::ZERO);
        assert!(engine.load_a(Path::new("missing.wav")).is_err());
        assert_eq!(engine.snapshot(DeckId::A).grid, left);
        engine.load_a(wav.path()).unwrap();
        assert!(engine.snapshot(DeckId::A).grid.is_none());
        assert_eq!(engine.snapshot(DeckId::B).grid, right);
        engine.clear_grid(DeckId::B);
        assert!(engine.snapshot(DeckId::B).grid.is_none());
    }
    #[test]
    fn seek_preserves_state_clamps_bounds_and_rejects_nonfinite_input() {
        let (mixer, mut output) = rodio::mixer::mixer(1, 48_000);
        let engine = DualDeckEngine::from_mixer(mixer, 1, 48_000);
        assert!(engine.seek_percent(DeckId::A, 25.0).is_err());
        let wav = wav_file(8192, 48_000);
        engine.load_a(wav.path()).unwrap();
        engine.load_b(&fixture()).unwrap();
        engine.play(DeckId::B);
        let start = std::time::Instant::now();
        // No audio consumer is running: seek must complete without audio-thread feedback.
        engine.seek_percent(DeckId::A, 50.0).unwrap();
        eprintln!("control-plane PCM seek completed in {:?}", start.elapsed());
        assert_eq!(
            engine.snapshot(DeckId::A).position,
            Duration::from_millis(500)
        );
        assert!(!engine.snapshot(DeckId::A).playing);
        assert!(engine.snapshot(DeckId::B).playing);
        assert_eq!(engine.snapshot(DeckId::B).position, Duration::ZERO);
        for invalid in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert!(engine.seek_percent(DeckId::A, invalid).is_err());
            assert_eq!(engine.snapshot(DeckId::A).percent(), 50.0);
        }
        engine.seek_percent(DeckId::A, -25.0).unwrap();
        assert_eq!(engine.snapshot(DeckId::A).position, Duration::ZERO);
        engine.play(DeckId::A);
        engine.seek_percent(DeckId::A, 125.0).unwrap();
        assert_eq!(engine.snapshot(DeckId::A).percent(), 100.0);
        assert!(!engine.snapshot(DeckId::A).playing);
        // Play must restart even before an audio consumer observes the empty end source.
        engine.play(DeckId::A);
        assert!(engine.snapshot(DeckId::A).playing);
        assert_eq!(engine.snapshot(DeckId::A).percent(), 0.0);
        output.by_ref().take(50_000).for_each(drop);
        assert!(!engine.snapshot(DeckId::A).playing);
        engine.seek_percent(DeckId::A, 25.0).unwrap();
        assert!(!engine.snapshot(DeckId::A).playing);
        assert_eq!(engine.snapshot(DeckId::A).percent(), 25.0);
        engine.cue(DeckId::A);
        assert_eq!(engine.snapshot(DeckId::A).position, Duration::ZERO);
        engine.seek_percent(DeckId::A, 50.0).unwrap();
        engine.load_a(wav.path()).unwrap();
        assert_eq!(engine.snapshot(DeckId::A).position, Duration::ZERO);
        engine.seek_percent(DeckId::B, 70.0).unwrap();
        assert!(engine.snapshot(DeckId::B).playing);
        assert!((engine.snapshot(DeckId::B).percent() - 70.0).abs() < 0.001);
    }

    #[test]
    fn seeking_changes_rendered_stereo_samples_and_keeps_gain_and_position_offset() {
        let (mixer, mut output) = rodio::mixer::mixer(2, 48_000);
        let engine = DualDeckEngine::from_mixer(mixer, 2, 48_000);
        let samples: Vec<_> = (0..48_000)
            .flat_map(|frame| {
                let value = if frame < 24_000 { 0.25 } else { 0.5 };
                [value, -value]
            })
            .collect();
        engine.install(
            DeckId::A,
            PreparedTrack {
                disk_stamp: None,
                keylock: None,
                path: Arc::from(Path::new("synthetic-test.wav")),
                title: "stereo step".into(),
                overview: crate::waveform::peak_overview(&samples, 2).into(),
                detail: Arc::new(crate::waveform::DetailPeaks::new(&samples, 2, 48_000)),
                tempo: None,
                samples: PcmSource::new(2, 48_000, samples),
            },
        );
        engine.set_levels(MixerLevels {
            crossfader: 0.0,
            channel_a: 0.6,
            channel_b: 0.8,
        });
        engine.play(DeckId::A);
        engine.seek_percent(DeckId::A, 75.0).unwrap();
        assert!(engine.snapshot(DeckId::A).playing);
        assert_eq!(
            engine.snapshot(DeckId::A).position,
            Duration::from_millis(750)
        );
        let rendered: Vec<_> = output.by_ref().take(4800).collect();
        assert_eq!(rendered.len(), 4800);
        for frame in rendered.as_chunks::<2>().0 {
            assert!((frame[0] - 0.3).abs() < 1e-6, "frame: {frame:?}");
            assert!((frame[1] + 0.3).abs() < 1e-6, "frame: {frame:?}");
        }
        assert!((79.0..=81.0).contains(&engine.snapshot(DeckId::A).percent()));
        engine.seek_percent(DeckId::A, 25.0).unwrap();
        // Check that the chosen passage continues to render after the seek.
        output.by_ref().take(1000).for_each(drop);
        let rendered: Vec<_> = output.by_ref().take(1000).collect();
        for frame in rendered.as_chunks::<2>().0 {
            assert!((frame[0] - 0.15).abs() < 1e-6);
            assert!((frame[1] + 0.15).abs() < 1e-6);
        }
        engine.pause(DeckId::A);
        engine.seek_percent(DeckId::A, 60.0).unwrap();
        output.by_ref().take(2000).for_each(drop);
        let paused = engine.snapshot(DeckId::A).position;
        output.by_ref().take(2000).for_each(drop);
        assert_eq!(engine.snapshot(DeckId::A).position, paused);
        assert_eq!(paused, Duration::from_millis(600));
    }
    #[test]
    fn gains_are_linear_clamped_and_finite() {
        for (x, expected) in [(0.0, (1.0, 0.0)), (0.5, (0.5, 0.5)), (1.0, (0.0, 1.0))] {
            let actual = MixerLevels {
                crossfader: x,
                ..MixerLevels::default()
            }
            .volumes();
            assert_eq!(actual, expected);
        }
        assert_eq!(
            MixerLevels {
                crossfader: 2.0,
                channel_a: -1.0,
                channel_b: 0.25
            }
            .volumes(),
            (0.0, 0.25)
        );
        assert_eq!(
            MixerLevels {
                crossfader: -2.0,
                channel_a: 2.0,
                channel_b: 1.0
            }
            .volumes(),
            (1.0, 0.0)
        );
        assert_eq!(
            MixerLevels {
                crossfader: f32::NAN,
                channel_a: f32::INFINITY,
                channel_b: f32::NAN
            }
            .volumes(),
            (0.0, 0.0)
        );
    }
    #[test]
    fn loads_mp3_wav_and_rejects_invalid_missing_and_oversized_tracks() {
        let wav = wav_file(8192, 4800);
        let track = PreparedTrack::open(wav.path()).unwrap();
        assert_eq!(track.duration(), Duration::from_millis(100));
        assert_eq!(&*track.overview, &[0.25; crate::waveform::OVERVIEW_BINS]);
        let mp3 = PreparedTrack::open(&fixture()).unwrap();
        assert!(
            mp3.tempo.is_none(),
            "steady MP3 tone must not invent a tempo"
        );
        assert!((8.9..9.2).contains(&mp3.duration().as_secs_f64()));
        assert_eq!(mp3.overview.len(), crate::waveform::OVERVIEW_BINS);
        assert!(mp3
            .overview
            .iter()
            .all(|p| p.is_finite() && *p > 0.0 && *p < 0.2));
        assert!(PreparedTrack::open_with_limit(wav.path(), 10).is_err());
        assert!(PreparedTrack::open(Path::new("missing.wav")).is_err());
        assert!(PreparedTrack::open(Path::new("unsupported.txt")).is_err());
        let bad = crate::test_support::TempFile::new("mp3", b"invalid");
        assert!(PreparedTrack::open(bad.path()).is_err());
    }
    #[test]
    #[ignore = "opt-in timed A1 headless soak with the external ORT load example"]
    fn a1_headless_render_with_inference_load() {
        let binary = std::env::var_os("DRDJ_A1_LOAD_BIN").expect("set DRDJ_A1_LOAD_BIN");
        compare_render_load(
            std::process::Command::new(binary),
            "cache-miss jobs of 256 chunks",
        );
    }

    #[test]
    #[ignore = "opt-in full-track Slice B headless playback qualification"]
    fn b_headless_render_with_full_track_load() {
        let mut command = std::process::Command::new("python");
        command.arg("-B").arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tools/beat_full_load.py"
        ));
        compare_render_load(command, "complete track analyses");
    }

    mod ai_provider_performance;
    mod chord_performance;
    mod clip_check_audio;
    mod gig_performance;
    mod import_review_performance;
    mod key_reference;
    mod metadata_diagnosis_performance;
    mod preparation_performance;
    pub(super) mod render_bench;
    mod sample_preview;
    mod tempo_preview;
    mod timeline_performance;
    mod video_scene_performance;

    fn compare_render_load(mut command: std::process::Command, unit: &str) {
        use std::process::Child;
        use std::time::Instant;

        struct Worker(Child, std::path::PathBuf);
        impl Drop for Worker {
            fn drop(&mut self) {
                // On early exit let the supervisor reap the decoder and tracker.
                if self.0.try_wait().is_ok_and(|status| status.is_none()) {
                    let _ = std::fs::write(self.1.join("stop"), []);
                    let deadline = Instant::now() + Duration::from_secs(8);
                    while Instant::now() < deadline {
                        if self.0.try_wait().is_ok_and(|status| status.is_some()) {
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(25));
                    }
                    #[cfg(windows)]
                    if self.0.try_wait().is_ok_and(|status| status.is_none()) {
                        let _ = std::process::Command::new("taskkill.exe")
                            .args(["/PID", &self.0.id().to_string(), "/T", "/F"])
                            .output();
                    }
                }
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }

        let seconds = std::env::var("DRDJ_A1_SOAK_SECONDS")
            .map_or(600, |value| value.parse::<u64>().unwrap());
        assert!((1..=600).contains(&seconds));
        let baseline = render_bench::measure(seconds, || {});
        let dir = tempfile::tempdir().unwrap();
        command.arg(dir.path());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let mut worker = Worker(command.spawn().unwrap(), dir.path().to_owned());
        let deadline = Instant::now() + Duration::from_secs(20);
        while !dir.path().join("ready").exists() {
            assert!(worker.0.try_wait().unwrap().is_none() && Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        let loaded = render_bench::measure(seconds, || {
            assert!(
                worker.0.try_wait().unwrap().is_none(),
                "load process exited early"
            );
        });
        std::fs::write(dir.path().join("stop"), []).unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(status) = worker.0.try_wait().unwrap() {
                assert!(status.success());
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        let jobs = std::fs::read_to_string(dir.path().join("completed"))
            .unwrap()
            .parse::<u64>()
            .unwrap();
        assert!(jobs > 1);
        eprintln!("ORT completed {jobs} {unit}");
        assert_eq!(baseline, (0, 0, 0, 0), "baseline timing and output");
        assert_eq!(loaded, (0, 0, 0, 0), "timing and output under ORT load");
    }

    #[test]
    fn offline_render_checks_real_sink_mix_and_position() {
        for (x, a, b, expected) in [
            (0.0, 1.0, 1.0, 0.25),
            (1.0, 1.0, 1.0, -0.125),
            (0.5, 1.0, 1.0, 0.0625),
            (0.5, 0.4, 0.8, 0.0),
            (0.5, 0.0, 0.0, 0.0),
        ] {
            let (mixer, mut output) = rodio::mixer::mixer(1, 48_000);
            let engine = DualDeckEngine::from_mixer(mixer, 1, 48_000);
            let left = wav_file(8192, 4800);
            let right = wav_file(-4096, 4800);
            engine.load_a(left.path()).unwrap();
            engine.load_b(right.path()).unwrap();
            // Playback must no longer depend on the files remaining open/present.
            drop(left);
            drop(right);
            engine.set_levels(MixerLevels {
                crossfader: x,
                channel_a: a,
                channel_b: b,
            });
            engine.play(DeckId::A);
            engine.play(DeckId::B);
            let start = std::time::Instant::now();
            let rendered: Vec<_> = output.by_ref().take(2400).collect();
            assert_eq!(rendered.len(), 2400);
            assert!(rendered.iter().all(|s| (s - expected).abs() < 1e-5));
            let snapshot = engine.snapshot(DeckId::A);
            assert!((40.0..=55.0).contains(&snapshot.percent()));
            eprintln!("offline 50ms mix rendered in {:?}", start.elapsed());
            engine.pause(DeckId::A);
            engine.pause(DeckId::B);
            let position = engine.snapshot(DeckId::A).position;
            // Allow Rodio's 5 ms control propagation, then a paused position must freeze.
            output.by_ref().take(1000).for_each(drop);
            let paused = engine.snapshot(DeckId::A).position;
            output.by_ref().take(1000).for_each(drop);
            assert_eq!(engine.snapshot(DeckId::A).position, paused);
            assert!(paused >= position);
        }
    }
    #[test]
    fn reload_cue_eof_and_restart_preserve_other_deck_and_gains() {
        let (mixer, mut output) = rodio::mixer::mixer(1, 48_000);
        let engine = DualDeckEngine::from_mixer(mixer, 1, 48_000);
        let wav = wav_file(8192, 4800);
        engine.play(DeckId::A);
        assert!(!engine.snapshot(DeckId::A).playing);
        engine.load_a(wav.path()).unwrap();
        engine.load_b(wav.path()).unwrap();
        engine.set_levels(MixerLevels {
            crossfader: 0.25,
            channel_a: 0.8,
            channel_b: 0.4,
        });
        engine.play(DeckId::B);
        engine.load_a(wav.path()).unwrap(); // No audio consumer needed for reload/cue.
        engine.cue(DeckId::A);
        assert!(!engine.snapshot(DeckId::A).playing);
        assert!(engine.snapshot(DeckId::B).playing);
        assert_eq!(engine.snapshot(DeckId::A).percent(), 0.0);
        assert!((engine.output_volumes().0 - 0.6).abs() < 1e-6);
        assert_eq!(engine.output_volumes().1, 0.1);
        let previous = engine.snapshot(DeckId::A).title;
        assert!(engine.load_a(Path::new("missing.wav")).is_err());
        assert_eq!(engine.snapshot(DeckId::A).title, previous);
        engine.play(DeckId::A);
        output.by_ref().take(10_000).for_each(drop);
        assert!(!engine.snapshot(DeckId::A).playing);
        assert_eq!(engine.snapshot(DeckId::A).percent(), 100.0);
        engine.play(DeckId::A);
        assert!(engine.snapshot(DeckId::A).playing);
        assert_eq!(engine.snapshot(DeckId::A).percent(), 0.0);
        engine.cue(DeckId::A);
        assert_eq!(engine.snapshot(DeckId::A).position, Duration::ZERO);
    }
    #[test]
    fn eject_stops_and_clears_only_the_selected_deck() {
        let (mixer, _output) = rodio::mixer::mixer(1, 48_000);
        let engine = DualDeckEngine::from_mixer(mixer, 1, 48_000);
        let wav = wav_file(8192, 48_000 * 8);
        engine.load_a(wav.path()).unwrap();
        engine.load_b(wav.path()).unwrap();
        engine.set_levels(MixerLevels {
            channel_a: 0.3,
            channel_b: 0.7,
            crossfader: 0.4,
        });
        let volumes = engine.output_volumes();
        engine.play(DeckId::A);
        engine.play(DeckId::B);
        assert!(engine.snapshot(DeckId::A).playing);
        assert!(engine.snapshot(DeckId::B).playing);

        assert!(engine.eject(DeckId::A));
        let a = engine.snapshot(DeckId::A);
        let b = engine.snapshot(DeckId::B);
        assert!(!a.loaded);
        assert!(!a.playing);
        assert!(a.path.is_none());
        assert_eq!(a.title, "No track loaded");
        assert!(a.duration.is_zero());
        assert!(b.loaded);
        assert!(b.playing);
        assert_eq!(engine.output_volumes(), volumes);
        assert!(!engine.eject(DeckId::A));
    }
    #[test]
    fn explicit_grid_commit_preserves_source_transport_and_mixer_levels() {
        let (mixer, _output) = rodio::mixer::mixer(1, 48_000);
        let engine = DualDeckEngine::from_mixer(mixer, 1, 48_000);
        let file = crate::test_support::wav_file(8192, 48_000 * 2);
        engine.load_a(file.path()).unwrap();
        let levels = MixerLevels {
            crossfader: 0.3,
            channel_a: 0.6,
            channel_b: 0.8,
        };
        engine.set_levels(levels);
        engine.seek_percent(DeckId::A, 25.).unwrap();
        engine.play(DeckId::A);
        let before = engine.snapshot(DeckId::A);
        let grid = crate::beatgrid::BeatGrid::new(128.5, Duration::from_millis(510)).unwrap();
        engine.set_grid(DeckId::A, Some(grid)).unwrap();
        let after = engine.snapshot(DeckId::A);
        assert_eq!(after.position, before.position);
        assert!(after.playing);
        assert!(Arc::ptr_eq(
            after.detail.as_ref().unwrap(),
            before.detail.as_ref().unwrap()
        ));
        assert_eq!(after.path, before.path);
        assert_eq!(engine.levels.get().volumes(), levels.volumes());
        assert!(engine.snapshot(DeckId::B).grid.is_none());
        assert!(engine
            .set_grid(
                DeckId::A,
                Some(crate::beatgrid::BeatGrid::new(120., Duration::from_secs(3)).unwrap())
            )
            .is_err());
        assert_eq!(engine.snapshot(DeckId::A).grid, Some(grid));
        engine.set_grid(DeckId::A, None).unwrap();
        assert!(engine.snapshot(DeckId::A).playing);
    }
}
