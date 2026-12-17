use super::*;
use crate::{cancellation::Cancellation, local_harmony::KeySection};
use drdjpro_ui_spike::analysis::keys::CamelotKey;
use ebur128::{EbuR128, Mode};

#[derive(Default)]
pub(super) struct Passages {
    lane: set_planning::Lane<Report>,
    requested: bool,
    report: Option<Report>,
    failed: bool,
    shown: Option<DisplayState>,
}

#[derive(PartialEq)]
struct DisplayState {
    key_segment: usize,
    passage: usize,
    bar: i64,
    trim: f64,
    speed: f64,
    locked: bool,
    revision: u64,
}

struct Report {
    keys: Vec<KeySection>,
    levels: Vec<(u64, u64, Option<f64>)>,
    integrated: Option<f64>,
    peak_db: Option<f64>,
}

fn measure(
    pcm: &[f32],
    channels: usize,
    rate: u32,
    phrases: &[analysis::Phrase],
    cancel: &Cancellation,
) -> Result<Report, String> {
    if !(1..=32).contains(&channels) || rate == 0 {
        return Err("Invalid audio format.".into());
    }
    let keys = crate::local_harmony::loaded_sections(pcm, channels as u16, rate, cancel)
        .unwrap_or_default();
    cancel.check()?;
    let meter = |mode| EbuR128::new(channels as u32, rate, mode).map_err(|e| e.to_string());
    let read = |m: &EbuR128| {
        m.loudness_global()
            .ok()
            .filter(|v| v.is_finite() && *v >= -70.)
    };
    let feed = |data: &[f32], m: &mut EbuR128| -> Result<(), String> {
        for chunk in data.chunks(8192 * channels) {
            cancel.check()?;
            m.add_frames_f32(chunk).map_err(|e| e.to_string())?;
        }
        Ok(())
    };
    let mut full = meter(Mode::I | Mode::TRUE_PEAK)?;
    feed(pcm, &mut full)?;
    let integrated = read(&full);
    let peak_db = (0..channels as u32)
        .filter_map(|ch| full.true_peak(ch).ok())
        .filter(|v| v.is_finite() && *v > 0.)
        .reduce(f64::max)
        .map(|p| 20. * p.log10());
    let offset =
        |ms: u64| ((ms * u64::from(rate) / 1000) as usize).min(pcm.len() / channels) * channels;
    let mut levels = Vec::with_capacity(phrases.len());
    for phrase in phrases {
        let mut segment = meter(Mode::I)?;
        feed(&pcm[offset(phrase.start)..offset(phrase.end)], &mut segment)?;
        levels.push((phrase.start, phrase.end, read(&segment)));
    }
    Ok(Report {
        keys,
        levels,
        integrated,
        peak_db,
    })
}

impl Passages {
    pub(super) fn ready(&self) -> bool {
        self.report.is_some()
    }
    pub(super) fn invalidate_display(&mut self) {
        self.shown = None;
    }
}

#[derive(Clone, Copy)]
pub(super) struct Tonality {
    pub key: CamelotKey,
    origin: &'static str,
}

impl Tonality {
    pub(super) fn describe(self, tr: &dyn Fn(&str) -> String) -> String {
        format!("{} ({})", self.key, tr(self.origin))
    }
}

pub(super) fn key_at(deck: &Deck, ms: u64, rate: f64) -> Option<Tonality> {
    let local = || {
        let sections = &deck.measurements.report.as_ref()?.keys;
        let ix = sections.partition_point(|s| s.end_ms <= ms);
        let s = sections.get(ix).filter(|s| s.start_ms <= ms)?;
        CamelotKey::parse(s.key.as_deref()?)
    };
    let (mut key, origin) = if deck.manual_key {
        (deck.key?, "Manual")
    } else if let Some(key) = local() {
        (key, "Local")
    } else {
        (
            deck.key.or(deck.map.as_ref()?.detected_key)?,
            "Track fallback",
        )
    };
    if !deck.locked_pitch {
        if !rate.is_finite() || rate <= 0. {
            return None;
        }
        let shift = (12. * rate.log2()).round() as i32;
        key.number = ((i32::from(key.number) - 1 + 7 * shift).rem_euclid(12) + 1) as u8;
    }
    Some(Tonality { key, origin })
}

fn pretty(value: Option<f64>) -> String {
    value.map_or_else(|| "—".into(), |v| format!("{v:+.1}"))
}

pub(super) fn passage_level(deck: &Deck, ms: u64) -> String {
    pretty(deck.measurements.report.as_ref().and_then(|r| {
        r.levels
            .iter()
            .find(|(start, end, _)| *start <= ms && ms < *end)
            .and_then(|v| v.2)
    }))
}

pub(super) fn update(c: &AudioController, id: DeckId, deck: &mut Deck, p: &PhraseGuide<'_>) {
    let Some(map) = &deck.map else { return };
    let engine = c.engine.borrow();
    let snap = engine.snapshot(id);
    let at = snap.position.as_millis() as u64;
    let trim = engine.eq_settings(id).trim;
    let data = &mut deck.measurements;
    if !data.requested {
        if let Some((pcm, channels, rate)) = engine.waveform_source(id) {
            let phrases = map.phrases.clone();
            data.lane.submit(Box::new(move |cancel| {
                measure(&pcm, channels, rate, &phrases, cancel)
            }));
            data.requested = true;
        }
    }
    if let Some(result) = data.lane.poll() {
        data.failed = result.is_err();
        data.report = result.ok();
        data.shown = None;
    }
    let passage = map.phrases.partition_point(|phrase| phrase.end <= at);
    let key_segment = data
        .report
        .as_ref()
        .map_or(0, |r| r.keys.partition_point(|key| key.end_ms <= at));
    let bar = crate::track_structure::source_bar(map.grid, at);
    let sig = DisplayState {
        key_segment,
        passage,
        bar,
        trim,
        speed: snap.effective_speed,
        locked: deck.locked_pitch,
        revision: deck.epoch,
    };
    if data.shown.as_ref() == Some(&sig) {
        return;
    }
    data.shown = Some(sig);
    let key = key_at(deck, at, snap.effective_speed);
    let report = deck.measurements.report.as_ref();
    let loudness = report.and_then(|r| r.integrated);
    let peak = report.and_then(|r| r.peak_db);
    let correction = loudness
        .zip(peak)
        .map(|(l, p)| (crate::audio_analyzer::TARGET_LUFS - l).min(-p));
    let grid = map.grid;
    let (beats, denominator) = grid
        .meter_changes()
        .iter()
        .rev()
        .find(|m| i64::from(m.bar) <= bar)
        .map_or((grid.beats_per_bar(), grid.meter_denominator()), |m| {
            (m.beats, m.denominator)
        });
    let text = crate::message_text::detail(|tr| {
        let status = if report.is_some() {
            ""
        } else if deck.measurements.failed {
            "Unavailable"
        } else {
            "Analyzing…"
        };
        let timing = format!(
            "{} · {:.2} BPM · {} {:.3} s · {beats}/{denominator} · {} {} · {} {} · {} {}",
            tr(deck.origin),
            grid.bpm_at_position(snap.position),
            tr("Downbeat"),
            grid.anchor().as_secs_f64(),
            tr("Tempo changes"),
            grid.tempo_changes().len(),
            tr("Meter changes"),
            grid.meter_changes().len(),
            tr("Warp markers"),
            grid.warp_markers().len()
        );
        format!("{timing}\n{} · {} · {} {} LUFS · {} {} LUFS · {} dBTP · {} {} dB · {} {trim:+.1} dB · {}",
            key.map_or_else(||tr("Unknown"),|k| k.describe(tr)),
            if deck.locked_pitch { tr("Keylock") } else { format!("{:+.2} st", 12.*snap.effective_speed.max(0.001).log2()) },
            tr("Track"), pretty(loudness), tr("Passage"), passage_level(deck,at), pretty(peak),
            tr("Suggested gain"), pretty(correction), tr("Applied trim"), tr(status))
    });
    if id == DeckId::A {
        p.set_left_analysis(text);
    } else {
        p.set_right_analysis(text);
    }
}
