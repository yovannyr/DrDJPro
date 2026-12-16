//! Bounded preparation of a source excerpt on the library worker.
use crate::cancellation::Cancellation;
use crate::library::import_review::Stamp;
use crate::looping::{frame_at, frame_time};
use rodio::Source;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

pub(crate) const PREVIEW_DURATION: Duration = Duration::from_secs(8);
const SAMPLE_DURATION: Duration = Duration::from_secs(3);

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct SampleVersion {
    path: PathBuf,
    start: Duration,
    stamp: Stamp,
    changed: (i64, i64),
}

impl SampleVersion {
    pub(crate) fn read(path: &Path, start: Duration) -> Result<Option<Self>, String> {
        let file = crate::media_input::open_regular(path)
            .map_err(|e| format!("Cannot inspect sample: {e}"))?;
        Ok(Stamp::for_cache(&file)
            .zip(change_time(&file))
            .map(|(stamp, changed)| Self {
                path: path.to_owned(),
                start,
                stamp,
                changed,
            }))
    }
}

#[cfg(unix)]
fn change_time(file: &std::fs::File) -> Option<(i64, i64)> {
    use std::os::unix::fs::MetadataExt;
    let metadata = file.metadata().ok()?;
    let time = (metadata.ctime(), metadata.ctime_nsec());
    (time != (0, 0)).then_some(time)
}

#[cfg(windows)]
fn change_time(file: &std::fs::File) -> Option<(i64, i64)> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{FileBasicInfo, GetFileInformationByHandleEx, FILE_BASIC_INFO},
    };
    let mut info = FILE_BASIC_INFO::default();
    // SAFETY: file owns the handle for the call; the output pointer and size describe info.
    unsafe {
        GetFileInformationByHandleEx(
            HANDLE(file.as_raw_handle() as isize),
            FileBasicInfo,
            std::ptr::from_mut(&mut info).cast(),
            std::mem::size_of::<FILE_BASIC_INFO>() as u32,
        )
    }
    .ok()?;
    (info.ChangeTime != 0).then_some((info.ChangeTime, 0))
}

#[derive(Clone)]
pub(crate) struct PreviewClip {
    pub(super) pcm: Arc<Vec<f32>>,
    pub(super) channels: u16,
    pub(super) rate: u32,
    pub(super) start: Duration,
    sample_version: Option<Arc<SampleVersion>>,
}

// Rodio 0.21 rounds the in-packet seek distance up after converting it to f32
// seconds. For mono PCM a rounding error can therefore discard a whole frame.
// The RIFF reader packetizes PCM in fixed blocks. Use its reported packet size,
// never a guessed block size for compressed audio recovered from a WAV wrapper.
fn mono_wav_packet_frames(path: &Path, rate: u32) -> Option<usize> {
    if !path.extension()?.to_str()?.eq_ignore_ascii_case("wav") {
        return None;
    }
    let (probe, warning) =
        crate::media_input::probe(path, &crate::track_metadata::header_options()).ok()?;
    let params = &probe.format.default_track()?.codec_params;
    if warning.is_some()
        || params.frames_per_block != Some(1)
        || params.sample_rate != Some(rate)
        || params.channels?.count() != 1
    {
        return None;
    }
    usize::try_from(params.max_frames_per_packet?)
        .ok()
        .filter(|&n| n > 0)
}

fn rodio_clip(
    path: &Path,
    start: Duration,
    duration: Duration,
    cancel: &Cancellation,
) -> Result<PreviewClip, String> {
    let mut decoder = super::open_pcm_decoder(path)?;
    let channels = decoder.channels();
    let rate = decoder.sample_rate();
    if !(1..=2).contains(&channels) || !(1..=192_000).contains(&rate) {
        return Err("Preview supports mono/stereo sources up to 192 kHz".into());
    }
    if decoder.total_duration().is_some_and(|end| start >= end) {
        return Err("Preview starts after the end of this track".into());
    }
    let frame = frame_at(start, rate);
    let start = frame_time(frame, rate);
    let mut skip = 0;
    let mut seek = start;
    if channels == 1 && frame > 0 {
        if let Some(packet) = mono_wav_packet_frames(path, rate) {
            skip = frame % packet;
            // Stay inside the packet's first frame even if conversion to a
            // fractional second rounds down. Advance the rest in integer frames.
            seek = if frame == skip {
                Duration::ZERO
            } else {
                frame_time(frame - skip, rate) + Duration::from_nanos(1)
            };
        }
    }
    if !seek.is_zero() && decoder.try_seek(seek).is_err() {
        // Some supported codecs cannot seek. Skip on the worker without retaining PCM.
        decoder = super::open_pcm_decoder(path)?;
        skip = frame.saturating_mul(usize::from(channels));
    }
    for sample in 0..skip {
        if sample.is_multiple_of(4096) {
            cancel.check()?;
        }
        decoder
            .next()
            .ok_or("Preview starts after the end of this track")?;
    }
    cancel.check()?;
    let limit = frame_at(duration, rate) * usize::from(channels);
    let mut pcm = Vec::with_capacity(limit);
    for (index, sample) in decoder.take(limit).enumerate() {
        if index.is_multiple_of(4096) {
            cancel.check()?;
        }
        if !sample.is_finite() {
            return Err("Non-finite audio sample".into());
        }
        pcm.push(sample);
    }
    finish(pcm, channels, rate, start, cancel)
}

fn opus_clip(
    path: &Path,
    start: Duration,
    duration: Duration,
    cancel: &Cancellation,
) -> Result<PreviewClip, String> {
    const RATE: u32 = 48_000;
    let first = frame_at(start, RATE);
    let limit = frame_at(duration, RATE);
    let mut skipped = 0;
    let mut channels = 1;
    let mut pcm = Vec::new();
    crate::opus_audio::decode_stream_until(path, cancel, |ch, _, samples| {
        channels = ch;
        let width = usize::from(ch);
        let skip = (first - skipped).min(samples.len() / width);
        skipped += skip;
        let samples = &samples[skip * width..];
        if !samples.is_empty() {
            if pcm.is_empty() {
                pcm.reserve_exact(limit * width);
            }
            let count = samples.len().min(limit * width - pcm.len());
            pcm.extend_from_slice(&samples[..count]);
        }
        Ok(pcm.len() == limit * width)
    })?;
    finish(pcm, channels, RATE, frame_time(first, RATE), cancel)
}

pub(crate) fn finish(
    pcm: Vec<f32>,
    channels: u16,
    rate: u32,
    start: Duration,
    cancel: &Cancellation,
) -> Result<PreviewClip, String> {
    cancel.check()?;
    if pcm.is_empty() || !pcm.len().is_multiple_of(usize::from(channels)) {
        return Err("Preview has no complete audio excerpt at that position".into());
    }
    Ok(PreviewClip {
        pcm: Arc::new(pcm),
        channels,
        rate,
        start,
        sample_version: None,
    })
}

impl PreviewClip {
    #[cfg(test)]
    pub(crate) fn test_pcm(&self) -> &[f32] {
        &self.pcm
    }
    pub(crate) fn pad_sequence(
        pcm: Vec<f32>,
        rate: u32,
        cancel: &Cancellation,
    ) -> Result<Self, String> {
        finish(pcm, 2, rate, Duration::ZERO, cancel)
    }
    /// One second of concert-pitch reference audio, with a quiet level and five-ms end ramps.
    pub(crate) fn pad_reference(note: i32) -> Result<Self, String> {
        if !(0..=127).contains(&note) {
            return Err("Choose a MIDI note from 0 to 127".into());
        }
        let rate = 32_000u32;
        let hz = 440. * 2_f64.powf(f64::from(note - 69) / 12.);
        let pcm = (0..rate)
            .map(|i| {
                let gain = f64::from(i.min(rate - 1 - i).min(160)) / 160.;
                (0.16 * gain * (std::f64::consts::TAU * hz * f64::from(i) / f64::from(rate)).sin())
                    as f32
            })
            .collect();
        finish(pcm, 1, rate, Duration::ZERO, &Cancellation::default())
    }
    /// Allocated PCM bytes. Renderer and cache handles share the same backing allocation.
    pub(super) fn pcm_bytes(&self) -> usize {
        self.pcm.capacity() * size_of::<f32>()
    }

    /// Decode at most three seconds of a local sample on the worker.
    pub(crate) fn open_sample(
        path: &Path,
        start: Duration,
        cancel: &Cancellation,
    ) -> Result<Self, String> {
        cancel.check()?;
        let before = SampleVersion::read(path, start)?;
        let mut clip = Self::decode(path, start, SAMPLE_DURATION, cancel)?;
        if before != SampleVersion::read(path, start)? {
            return Err("Sample changed while reading. Select it again.".into());
        }
        // Short samples initially reserve the maximum excerpt. Compact the sole owner off the audio thread.
        if let Some(pcm) = Arc::get_mut(&mut clip.pcm) {
            pcm.shrink_to_fit();
        }
        clip.sample_version = before.map(Arc::new);
        cancel.check()?;
        Ok(clip)
    }

    /// Validate file identity and the OS change time as well as size, mtime and excerpt position.
    /// Filesystems without this evidence always decode again. This metadata check is not a content hash.
    pub(crate) fn open_sample_or_cached(
        path: &Path,
        start: Duration,
        cancel: &Cancellation,
        cached: Option<Self>,
    ) -> Result<Self, String> {
        cancel.check()?;
        if let Some(clip) = cached {
            if let Some(version) = &clip.sample_version {
                if SampleVersion::read(path, start)?.as_ref() == Some(version.as_ref()) {
                    cancel.check()?;
                    return Ok(clip);
                }
            }
        }
        Self::open_sample(path, start, cancel)
    }

    /// Load only the selected excerpt. The retained PCM is shared between interpretations.
    pub(crate) fn open(
        path: &Path,
        start: Duration,
        cancel: &Cancellation,
    ) -> Result<Self, String> {
        Self::decode(path, start, PREVIEW_DURATION, cancel)
    }

    fn decode(
        path: &Path,
        start: Duration,
        duration: Duration,
        cancel: &Cancellation,
    ) -> Result<Self, String> {
        cancel.check()?;
        if !crate::audio_formats::supported(path) {
            return Err("Select a supported audio file".into());
        }
        if crate::opus_audio::is_opus(path)? {
            opus_clip(path, start, duration, cancel)
        } else {
            rodio_clip(path, start, duration, cancel)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mono_wav_preview_starts_on_requested_frame_through_packet_boundaries_and_eof() {
        let cancel = Cancellation::default();
        for rate in [44_100, 48_000, 96_000] {
            let samples: Vec<_> = (0..rate * 2)
                .map(|i| (i % 30_011) as i16 - 15_000)
                .collect();
            let file = crate::test_support::wav_samples(&samples, rate, 1);
            let packet = mono_wav_packet_frames(file.path(), rate).unwrap();
            for frame in [
                1,
                packet - 1,
                packet,
                packet + 1,
                rate as usize / 2,
                rate as usize,
                samples.len() - 1,
            ] {
                let at = frame_time(frame, rate);
                let clip = PreviewClip::open_sample(file.path(), at, &cancel).unwrap();
                assert_eq!(clip.start, at);
                assert_eq!(clip.pcm.len(), samples.len() - frame);
                assert!(
                    clip.pcm
                        .iter()
                        .zip(&samples[frame..])
                        .all(|(&v, &s)| v == f32::from(s) / 32768.),
                    "{rate} Hz, frame {frame}"
                );
            }
        }
    }
}
