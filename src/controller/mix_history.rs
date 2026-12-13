use super::*;
use crate::library_store::mix_history::{Cursor, PageReply, SessionQuery, PAGE_SIZE};
mod archive;
use crate::library_store::mix_history::{Handoff, SessionHeader, TrackLoad};
use crate::library_store::mix_history::{TimelinePage, TransitionDetails};
use drdjpro_ui_spike::analysis::keys::{CamelotKey, HarmonicRating};
use std::time::Instant;

/// Time on the horizontal axis, fader position from left (bottom) to right (top).
fn curve_image(points: &[(i64, f32)], duration_ms: i64) -> slint::Image {
    const W: usize = 160;
    const H: usize = 36;
    let mut buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(W as u32, H as u32);
    let pixels = buffer.make_mut_bytes();
    let mut last = None;
    for &(ms, value) in points {
        let x = (ms
            .clamp(0, duration_ms.max(0))
            .saturating_mul((W - 1) as i64)
            / duration_ms.max(1)) as usize;
        let y = ((1. - value.clamp(0., 1.)) * (H - 1) as f32).round() as usize;
        let (x0, y0) = last.unwrap_or((x, y));
        let steps = x.abs_diff(x0).max(y.abs_diff(y0)).max(1);
        for i in 0..=steps {
            let px = (x0 * (steps - i) + x * i) / steps;
            let py = (y0 * (steps - i) + y * i) / steps;
            let offset = (py * W + px) * 4;
            pixels[offset..offset + 4].copy_from_slice(&[116, 219, 255, 255]);
        }
        last = Some((x, y));
    }
    slint::Image::from_rgba8(buffer)
}

fn transition_row(event: TransitionDetails) -> crate::MixTransitionRow {
    let when = chrono::DateTime::from_timestamp_millis(event.time_ms)
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S%.3f")
                .to_string()
        })
        .unwrap_or_default();
    let description = |i: usize| {
        let mut fields = vec![["A", "B", "C", "D"]
            .get(event.decks[i])
            .copied()
            .unwrap_or("?")
            .to_owned()];
        if !event.artists[i].is_empty() {
            fields.push(event.artists[i].clone());
        }
        fields.push(event.titles[i].clone());
        if let Some(bpm) = event.bpms[i] {
            fields.push(format!("{bpm:.1} BPM"));
        }
        if !event.keys[i].is_empty() {
            fields.push(event.keys[i].clone());
        }
        if !event.genres[i].is_empty() {
            fields.push(event.genres[i].clone());
        }
        fields.join(" · ")
    };
    let relation = CamelotKey::parse(&event.keys[0])
        .zip(CamelotKey::parse(&event.keys[1]))
        .and_then(|(a, b)| a.relationship_to(b));
    let difference = event.tempo_delta;
    crate::MixTransitionRow {
        curve: curve_image(&event.curve, event.duration_ms),
        fader: event
            .curve
            .last()
            .map_or(-1, |(_, value)| (value * 100.).round() as i32),
        energy_from: event.energies[0].map_or(-1, i32::from),
        energy_to: event.energies[1].map_or(-1, i32::from),
        phrase: event.phrase_aligned.map_or(-1, i32::from),
        overload: event.overloaded.map_or(-1, i32::from),
        balance: event
            .balance_db
            .map(|v| format!("{v:.1} dB").into())
            .unwrap_or_default(),
        heading: format!(
            "#{} · {} · {:.1} s",
            event.sequence,
            when,
            event.duration_ms as f64 / 1000.
        )
        .into(),
        tracks: format!("{} → {}", description(0), description(1)).into(),
        kind: match event.kind.as_str() {
            "instant" => 1,
            "crossfade" => 2,
            "overlap" => 3,
            "echo" => 4,
            "spin" => 5,
            "brake" => 6,
            _ => 0,
        },
        delta: difference
            .map(|v| format!("Δ {v:.1} BPM"))
            .unwrap_or_default()
            .into(),
        warning: difference.is_some_and(|v| v > 5.),
        quality: event.quality.map(i32::from).unwrap_or(-1),
        harmony: relation.map_or(-1, |r| {
            i32::from(matches!(
                r.rating,
                HarmonicRating::Perfect | HarmonicRating::Good
            ))
        }),
    }
}

struct Live {
    header: SessionHeader,
    clock: Instant,
    dirty: bool,
    deck_tracks: [u32; 4],
    heard: [u32; 4],
    previous_tracks: [u32; 4],
    previous_measures: [DeckMeasure; 4],
    keys: [Option<CamelotKey>; 4],
    phrases: [Vec<u32>; 4],
    overlap: Option<Overlap>,
    handoff_seq: u32,
}

struct Overlap {
    incoming: usize,
    began: Instant,
    curve: Vec<(i64, f32)>,
    evidence: [Option<Evidence>; 4],
    outgoing_style: [Option<&'static str>; 4],
}

#[derive(Default)]
struct Gesture {
    last_seen: Option<Instant>,
    platter: Option<(Instant, Duration)>,
    reverse_since: Option<Instant>,
    normal_at: Option<Instant>,
    slowing: bool,
    recent: Option<(Instant, &'static str)>,
}

impl Gesture {
    // Sample on the UI timer. Only an engaged platter or a signed external timecode
    // rate supplies motion evidence, so ordinary seek and loop jumps are excluded.
    fn observe(
        &mut self,
        now: Instant,
        position: Duration,
        held: bool,
        timecode: Option<f64>,
    ) -> Option<&'static str> {
        if self
            .last_seen
            .is_some_and(|then| now.duration_since(then) > Duration::from_millis(250))
        {
            *self = Self::default();
        }
        self.last_seen = Some(now);
        let last = self.platter.take();
        let mut speed = timecode;
        if held && speed.is_none() {
            self.platter = Some((now, position));
            if let Some((then, old)) = last {
                let elapsed = now.duration_since(then).as_secs_f64();
                if (0.008..=0.25).contains(&elapsed) {
                    speed = Some((position.as_secs_f64() - old.as_secs_f64()) / elapsed);
                }
            }
        }
        if let Some(rate) = speed.filter(|n| n.is_finite()) {
            if rate < -1.25 {
                let since = *self.reverse_since.get_or_insert(now);
                if now.duration_since(since) >= Duration::from_millis(100) {
                    self.recent = Some((now, "spin"));
                }
            } else {
                self.reverse_since = None;
            }
            if rate >= 0.85 {
                self.normal_at = Some(now);
                self.slowing = false;
            } else if rate < 0.
                || self
                    .normal_at
                    .is_none_or(|t| now.duration_since(t) > Duration::from_millis(1500))
            {
                self.normal_at = None;
                self.slowing = false;
            } else if rate > 0.18 {
                self.slowing = true;
            } else if self.slowing
                && self
                    .normal_at
                    .is_some_and(|t| now.duration_since(t) >= Duration::from_millis(120))
            {
                self.recent = Some((now, "brake"));
                self.normal_at = None;
                self.slowing = false;
            }
        } else {
            self.reverse_since = None;
            self.normal_at = None;
            self.slowing = false;
        }
        self.recent
            .filter(|(t, _)| now.duration_since(*t) <= Duration::from_millis(350))
            .map(|(_, s)| s)
    }
}

// Physical observations survive between sessions. Keys and phrase markers
// are resolved against the load IDs assigned by the new session.
#[derive(Clone, Copy)]
struct RouteSample {
    bpm: Option<f64>,
    position: Duration,
    peak: Option<f32>,
    gain: f32,
    style: Option<&'static str>,
}

#[derive(Clone, Copy, Default)]
struct DeckMeasure {
    bpm: Option<f64>,
    key: Option<CamelotKey>,
    phrase_edge: Option<bool>,
    peak: Option<f32>,
    gain: f32,
    style: Option<&'static str>,
}

#[derive(Clone, Copy)]
struct Evidence {
    delta: Option<f64>,
    harmony: Option<f32>,
    phrase: Option<bool>,
    overload: Option<bool>,
    balance_db: Option<f32>,
    balance_weight: f32,
}

impl Evidence {
    fn from_pair(a: DeckMeasure, b: DeckMeasure) -> Self {
        let harmony = a
            .key
            .zip(b.key)
            .and_then(|(a, b)| a.relationship_to(b))
            .map(|r| match r.rating {
                HarmonicRating::Perfect => 1.0,
                HarmonicRating::Good => 0.8,
                HarmonicRating::Fair => 0.5,
                HarmonicRating::Poor => 0.0,
            });
        Self {
            delta: a.bpm.zip(b.bpm).map(|(a, b)| (a - b).abs()),
            harmony,
            phrase: a.phrase_edge.zip(b.phrase_edge).map(|(a, b)| a && b),
            overload: None,
            balance_db: None,
            balance_weight: 0.,
        }
        .with_peaks(a.peak, b.peak)
    }

    fn with_peaks(mut self, a: Option<f32>, b: Option<f32>) -> Self {
        if a.is_some_and(|v| v >= 1.) || b.is_some_and(|v| v >= 1.) {
            self.overload = Some(true);
        } else if a.is_some() && b.is_some() && self.overload.is_none() {
            self.overload = Some(false);
        }
        self
    }

    fn score(self, duration_ms: i64) -> Option<u8> {
        let score = drdjpro_ui_spike::sessions::mix_history_analytics::SessionRecord::measured_quality_score(
            self.delta?, self.harmony?, Duration::from_millis(duration_ms.max(0) as u64), self.phrase, self.overload, self.balance_db);
        Some((score.0 * 100.).round() as u8)
    }

    fn observe_overlap(&mut self, a: DeckMeasure, b: DeckMeasure) {
        if self.delta.is_none() {
            self.delta = a.bpm.zip(b.bpm).map(|(a, b)| (a - b).abs());
        }
        *self = self.with_peaks(a.peak, b.peak);
        let weight = a.gain.min(b.gain) / a.gain.max(b.gain);
        if weight < 0.8 || weight <= self.balance_weight {
            return;
        }
        if let Some((ap, bp)) = a.peak.zip(b.peak) {
            let (left, right) = (ap * a.gain, bp * b.gain);
            if left > 0.001 && right > 0.001 {
                self.balance_db = Some((20. * (left / right).log10()).abs());
                self.balance_weight = weight;
            }
        }
    }
}

impl Overlap {
    fn observe(&mut self, tracks: &[u32; 4], measures: &[DeckMeasure; 4]) {
        let target = measures[self.incoming];
        for (i, &source) in measures.iter().enumerate() {
            if i == self.incoming || tracks[i] == 0 {
                continue;
            }
            self.outgoing_style[i] = source.style.or(self.outgoing_style[i]);
            self.evidence[i]
                .get_or_insert_with(|| Evidence::from_pair(source, target))
                .observe_overlap(source, target);
        }
    }

    fn sample(&mut self, elapsed_ms: i64, value: f32, final_point: bool) {
        if let Some((at, previous)) = self.curve.last_mut() {
            if *at == elapsed_ms {
                *previous = value;
                return;
            }
            if *previous == value && !final_point {
                return;
            }
        }
        if self.curve.len() == 64 {
            let mut i = 0;
            self.curve.retain(|_| {
                i += 1;
                i % 2 == 1
            });
        }
        self.curve.push((elapsed_ms, value));
    }
}

impl Live {
    /// Deck slots stay fixed, and each load has its own sequence number. During
    /// overlap, keep evidence for every potential outgoing deck until one leaves.
    fn observe_handoff(
        &mut self,
        now: Instant,
        tracks: [u32; 4],
        measures: [DeckMeasure; 4],
        fader: f32,
    ) {
        let previous = std::mem::replace(&mut self.previous_tracks, tracks);
        let last = std::mem::replace(&mut self.previous_measures, measures);
        let (mut entered, mut left) = (None, None);
        for i in 0..4 {
            if tracks[i] == previous[i] {
                continue;
            }
            if (previous[i] != 0 && left.replace(i).is_some())
                || (tracks[i] != 0 && entered.replace(i).is_some())
            {
                // Multiple simultaneous sources or destinations have no unique pairing.
                self.overlap = None;
                return;
            }
        }
        let (source, destination, duration_ms, curve, kind, evidence) = match (left, entered) {
            (None, incoming) => {
                if let Some(i) = incoming {
                    // A new arrival supersedes any unresolved previous destination.
                    self.overlap = previous.iter().any(|&seq| seq != 0).then(|| Overlap {
                        incoming: i,
                        began: now,
                        curve: Vec::new(),
                        evidence: [None; 4],
                        outgoing_style: [None; 4],
                    });
                }
                if let Some(overlap) = self.overlap.as_mut() {
                    overlap.observe(&tracks, &measures);
                    overlap.sample(
                        now.duration_since(overlap.began).as_millis() as i64,
                        fader,
                        false,
                    );
                }
                return;
            }
            (Some(out), Some(input)) => {
                self.overlap = None;
                (
                    previous[out],
                    tracks[input],
                    0,
                    vec![(0, fader)],
                    last[out].style.unwrap_or("instant"),
                    Evidence::from_pair(last[out], measures[input]),
                )
            }
            (Some(out), None) => {
                let Some(mut overlap) = self.overlap.take() else {
                    return;
                };
                let Some(evidence) = overlap.evidence[out] else {
                    return;
                };
                let elapsed = now.duration_since(overlap.began).as_millis() as i64;
                overlap.sample(elapsed, fader, true);
                let moved = overlap.curve.windows(2).any(|p| p[0].1 != p[1].1);
                let kind = if moved { "crossfade" } else { "overlap" };
                (
                    previous[out],
                    tracks[overlap.incoming],
                    elapsed,
                    overlap.curve,
                    overlap.outgoing_style[out].unwrap_or(kind),
                    evidence,
                )
            }
        };
        self.handoff_seq = self.handoff_seq.saturating_add(1);
        self.header.handoffs.push(Handoff {
            sequence: self.handoff_seq,
            source,
            destination,
            time_ms: chrono::Utc::now().timestamp_millis(),
            duration_ms,
            curve,
            kind,
            tempo_delta: evidence.delta,
            quality: evidence.score(duration_ms),
            phrase_aligned: evidence.phrase,
            overloaded: evidence.overload,
            balance_db: evidence.balance_db,
        });
        self.dirty = true;
    }
}

#[derive(Default)]
pub(super) struct Capture {
    restore: archive::Restore,
    export: super::set_planning::Lane<Option<PathBuf>>,
    paths: [Option<Arc<std::path::Path>>; 2],
    audible: [Option<RouteSample>; 4],
    gestures: [Gesture; 2],
    live: Option<Live>,
    pending: Option<Receiver<Result<(), String>>>,
    retry_after: Option<Instant>,
    displayed: Option<(u32, i64)>,
    page: Option<Receiver<PageReply>>,
    older: Option<Cursor>,
    query: SessionQuery,
    page_visible: bool,
    // Keep capturing the next session while the worker commits its predecessor.
    waiting: Option<Box<Live>>,
    sent_through: u32,
    sent_handoff: u32,
    sent_plays: usize,
    totals: Option<Receiver<crate::library_store::mix_history::TotalsReply>>,
    load_page: Option<Receiver<crate::library_store::mix_history::LoadReply>>,
    selected_session: String,
    breakdown: Option<(
        i32,
        u32,
        Receiver<crate::library_store::mix_history::BreakdownReply>,
    )>,
    breakdown_offset: u32,
    delete_id: Option<String>,
    deleting: bool,
    load_paths: Vec<(PathBuf, f32)>,
    replay: Option<Receiver<crate::library_store::mix_history::ReplayReply>>,
    replay_needed: bool,
    replay_points: Vec<crate::library_store::mix_history::ReplayPoint>,
    after_load: u32,
}

impl Live {
    fn add_load(&mut self, mut event: TrackLoad) {
        self.header.loads = self.header.loads.saturating_add(1);
        event.sequence = self.header.loads;
        self.deck_tracks[event.deck] = event.sequence;
        self.keys[event.deck] = CamelotKey::parse(&event.key);
        self.phrases[event.deck] = std::mem::take(&mut event.phrase_markers);
        self.header.unsaved_tracks.push(event);
        self.dirty = true;
    }

    fn observed_routes(
        &mut self,
        routes: &[Option<RouteSample>; 4],
    ) -> Option<([u32; 4], [DeckMeasure; 4])> {
        let mut tracks = [0; 4];
        let mut measures = [DeckMeasure::default(); 4];
        for (slot, sample) in routes.iter().enumerate() {
            let Some(sample) = sample else { continue };
            let seq = self.deck_tracks[slot];
            if seq == 0 {
                return None;
            }
            tracks[slot] = seq;
            if self.heard[slot] != seq {
                self.heard[slot] = seq;
                self.header
                    .plays
                    .push((seq, chrono::Utc::now().timestamp_millis()));
                self.dirty = true;
            }
            let phrase_edge = sample
                .bpm
                .filter(|_| !self.phrases[slot].is_empty())
                .map(|bpm| {
                    let tolerance_ms = (30000. / bpm) as u128;
                    self.phrases[slot].iter().any(|ms| {
                        sample.position.as_millis().abs_diff(u128::from(*ms)) <= tolerance_ms
                    })
                });
            measures[slot] = DeckMeasure {
                bpm: sample.bpm,
                key: self.keys[slot],
                phrase_edge,
                peak: sample.peak,
                gain: sample.gain,
                style: sample.style,
            };
        }
        Some((tracks, measures))
    }

    fn new(name: &str) -> Self {
        let now = chrono::Local::now();
        Self {
            header: SessionHeader {
                id: format!("{:032x}", rand::random::<u128>()),
                name: if name.trim().is_empty() {
                    now.format("Mix %Y-%m-%d %H:%M").to_string()
                } else {
                    name.trim().chars().take(128).collect()
                },
                started_ms: now.timestamp_millis(),
                ended_ms: None,
                elapsed_ms: 0,
                loads: 0,
                venue: None,
                listeners: None,
                unsaved_tracks: Vec::new(),
                plays: Vec::new(),
                recorded: false,
                interrupted: false,
                handoffs: Vec::new(),
            },
            clock: Instant::now(),
            dirty: true,
            deck_tracks: [0; 4],
            heard: [0; 4],
            previous_tracks: [0; 4],
            previous_measures: [DeckMeasure::default(); 4],
            keys: [None; 4],
            phrases: Default::default(),
            overlap: None,
            handoff_seq: 0,
        }
    }
}

impl Capture {
    fn clear_route(&mut self, slot: usize) {
        self.audible[slot] = None;
        if let Some(gesture) = self.gestures.get_mut(slot) {
            *gesture = Gesture::default();
        }
    }

    fn active_mut(&mut self) -> Option<&mut Live> {
        self.waiting
            .as_deref_mut()
            .or_else(|| self.live.as_mut().filter(|s| s.header.ended_ms.is_none()))
    }

    fn advance(&mut self) {
        self.live = self.waiting.take().map(|next| *next);
        self.pending = None;
        self.retry_after = None;
        self.page_visible = false;
        if self.live.is_some() {
            self.displayed = None;
        }
    }

    fn end(&mut self) {
        if let Some(live) = &mut self.live {
            if live.header.ended_ms.is_none() {
                live.header.ended_ms = Some(chrono::Utc::now().timestamp_millis());
                live.header.elapsed_ms =
                    live.clock.elapsed().as_millis().min(i64::MAX as u128) as i64;
                live.dirty = true;
            }
        }
    }
}

impl AudioController {
    pub(super) fn wire_mix_history(self: &Rc<Self>, ui: &AppWindow) {
        self.wire_mix_restore(ui);
        let weak = Rc::downgrade(self);
        ui.on_request_mix_breakdown(move |kind, direction| {
            use crate::library_store::mix_history::Breakdown;
            let Some(c) = weak.upgrade() else { return };
            let Some(ui) = c.ui.upgrade() else { return };
            let mut capture = c.mix_capture.borrow_mut();
            if kind < 0 {
                capture.breakdown = None;
                ui.set_mix_breakdown_open(false);
                return;
            }
            if !ui.get_mix_tracks_open() || capture.selected_session.is_empty() {
                return;
            }
            let group = match kind {
                0 => Breakdown::Genres,
                1 => Breakdown::Techniques,
                2 => Breakdown::Tracks,
                _ => return,
            };
            let offset = match direction {
                1 if ui.get_mix_breakdown_next() => {
                    capture.breakdown_offset.saturating_add(PAGE_SIZE as u32)
                }
                -1 => capture.breakdown_offset.saturating_sub(PAGE_SIZE as u32),
                0 => 0,
                _ => return,
            };
            let persistence = c.persistence.borrow();
            let Some(worker) = persistence.as_ref() else {
                return;
            };
            match worker.mix_breakdown(capture.selected_session.clone(), group, offset) {
                Ok(rx) => capture.breakdown = Some((kind, offset, rx)),
                Err(e) => ui.set_status(e.into()),
            }
        });
        let dialog = ui.global::<crate::MixDeleteDialog>();
        let weak = Rc::downgrade(self);
        dialog.on_request(move |id| {
            let Some(c) = weak.upgrade() else { return };
            let Some(ui) = c.ui.upgrade() else { return };
            if !c.storage_ready.get()
                || ui.get_dialog_stack().row_count() != 0
                || ui.get_mix_page_busy()
            {
                return;
            }
            let Some(row) = ui
                .get_mix_sessions()
                .iter()
                .find(|r| r.session_id == id && r.completed)
            else {
                return;
            };
            if c.recording_session_in_use(&id) {
                ui.set_status("Stop the recording before deleting its session.".into());
                return;
            }
            c.mix_capture.borrow_mut().delete_id = Some(id.to_string());
            let dialog = ui.global::<crate::MixDeleteDialog>();
            dialog.set_name(row.name);
            dialog.set_recorded(row.recorded);
            dialog.set_keep_audio(true);
            dialog.set_busy(false);
            dialog.set_error(Default::default());
            ui.open_dialog(crate::DialogPage::MixDelete);
        });
        let weak = Rc::downgrade(self);
        dialog.on_resolve(move |confirmed| {
            let Some(c) = weak.upgrade() else { return };
            let Some(ui) = c.ui.upgrade() else { return };
            let mut capture = c.mix_capture.borrow_mut();
            if capture.deleting {
                return;
            }
            let Some(id) = capture.delete_id.clone() else {
                return;
            };
            if !confirmed {
                capture.delete_id = None;
                ui.close_dialog(crate::DialogPage::MixDelete);
                return;
            }
            let dialog = ui.global::<crate::MixDeleteDialog>();
            if c.recording_session_in_use(&id) {
                dialog.set_error("Stop the recording before deleting its session.".into());
                return;
            }
            let root = if dialog.get_recorded() && !dialog.get_keep_audio() {
                match c.recording_root() {
                    Ok(root) => Some(root),
                    Err(e) => {
                        dialog.set_error(e.into());
                        return;
                    }
                }
            } else {
                None
            };
            let persistence = c.persistence.borrow();
            let Some(worker) = persistence.as_ref() else {
                return;
            };
            match worker.delete_mix_session(id, root, capture.query.clone()) {
                Ok(rx) => {
                    capture.page = Some(rx);
                    capture.deleting = true;
                    ui.set_mix_page_busy(true);
                    dialog.set_busy(true);
                }
                Err(e) => dialog.set_error(e.into()),
            }
        });
        let weak = Rc::downgrade(self);
        ui.on_seek_mix_replay(move |index, transitions| {
            let Some(c) = weak.upgrade() else { return };
            let Some(ui) = c.ui.upgrade() else { return };
            let mut capture = c.mix_capture.borrow_mut();
            if !ui.get_mix_tracks_open() || capture.load_page.is_some() {
                return;
            }
            let Some(point) = usize::try_from(index)
                .ok()
                .and_then(|i| capture.replay_points.get(i))
            else {
                return;
            };
            let seq = if transitions {
                point.first_transition
            } else {
                point.first_load
            };
            let Some(seq) = seq else { return };
            capture.after_load = seq.saturating_sub(1);
            capture.load_paths.clear();
            drop(capture);
            ui.set_mix_track_rows(Default::default());
            ui.set_mix_transition_rows(Default::default());
            ui.set_mix_show_transitions(transitions);
            c.request_mix_loads("", true, transitions);
        });
        let weak = Rc::downgrade(self);
        ui.on_load_mix_track(move |index, destination| {
            let Some(c) = weak.upgrade() else { return };
            let Some(ui) = c.ui.upgrade() else { return };
            if !ui.get_mix_tracks_open() || ui.get_mix_show_transitions() {
                return;
            }
            let deck = match destination {
                0 => DeckId::A,
                1 => DeckId::B,
                _ => return,
            };
            let capture = c.mix_capture.borrow();
            let Some((path, bpm)) = usize::try_from(index)
                .ok()
                .and_then(|i| capture.load_paths.get(i))
                .cloned()
            else {
                return;
            };
            drop(capture);
            if !c.storage_ready.get()
                || c.pending.borrow().is_some()
                || c.pending_import.borrow().is_some()
                || c.pending_device_switch.borrow().is_some()
                || c.engine.borrow().snapshot(deck).playing
            {
                ui.set_status("Pause the destination deck and wait for any active load.".into());
                return;
            }
            if !path.is_absolute() || !crate::audio_formats::supported(&path) {
                ui.set_status("The history entry has no supported local audio path.".into());
                return;
            }
            c.start_load(deck, Arc::new(move || Some(path.clone())), bpm);
        });
        let weak = Rc::downgrade(self);
        ui.on_export_mix_history(move |choice| {
            use crate::library_store::mix_export::{choose_and_export, Format};
            let Some(c) = weak.upgrade() else { return };
            let Some(ui) = c.ui.upgrade() else { return };
            if !c.storage_ready.get() || ui.get_mix_export_busy() {
                return;
            }
            let mut capture = c.mix_capture.borrow_mut();
            let format = match choice {
                0 | 3 => Format::Json,
                1 => Format::Csv,
                2 => Format::Pdf,
                _ => return,
            };
            let session = if choice == 3 {
                None
            } else {
                if capture.selected_session.is_empty() {
                    return;
                }
                Some(capture.selected_session.clone())
            };
            let storage = c.persistence.borrow();
            let Some(worker) = storage.as_ref() else {
                return;
            };
            let files = match worker.mix_export_paths() {
                Ok(files) => files,
                Err(e) => {
                    ui.set_status(e.into());
                    return;
                }
            };
            let picker = ui.file_dialog();
            let include_personal = ui.get_mix_include_personal();
            ui.set_mix_export_busy(true);
            capture.export.submit(Box::new(move |cancel| {
                choose_and_export(files, session, format, picker, cancel, include_personal)
            }));
        });
        let weak = Rc::downgrade(self);
        ui.on_request_mix_totals(move |year| {
            let Some(c) = weak.upgrade() else { return };
            let mut capture = c.mix_capture.borrow_mut();
            if capture.totals.is_some() {
                return;
            }
            let persistence = c.persistence.borrow();
            let Some(worker) = persistence.as_ref() else {
                return;
            };
            match worker.mix_totals(year) {
                Ok(rx) => capture.totals = Some(rx),
                Err(e) => {
                    if let Some(ui) = c.ui.upgrade() {
                        ui.set_status(e.into());
                    }
                }
            }
        });
        let weak = Rc::downgrade(self);
        ui.on_apply_mix_query(move |form| {
            let Some(c) = weak.upgrade() else { return };
            let Some(ui) = c.ui.upgrade() else { return };
            let date = |value: &str| -> Result<String, ()> {
                let value = value.trim();
                if value.is_empty() {
                    return Ok(String::new());
                }
                chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d")
                    .map(|day| day.format("%Y-%m-%d").to_string())
                    .map_err(|_| ())
            };
            let (Ok(from), Ok(until)) = (date(&form.from_date), date(&form.until_date)) else {
                ui.set_status("Use YYYY-MM-DD for session dates.".into());
                return;
            };
            if !from.is_empty() && !until.is_empty() && from > until {
                ui.set_status("The end date must be on or after the start date.".into());
                return;
            }
            let mut capture = c.mix_capture.borrow_mut();
            if capture.page.is_some() {
                return;
            }
            capture.query = SessionQuery {
                from,
                until,
                genre: form.genre.trim().to_owned(),
                venue: form.venue.trim().to_owned(),
                min_tracks: form.min_tracks.max(0),
                min_quality: form.min_quality.clamp(0, 100),
                sort: form.sort.clamp(0, 3),
                recording: form.recording.clamp(0, 2),
                ascending: form.ascending,
            };
            capture.older = None;
            capture.load_page = None;
            capture.selected_session.clear();
            drop(capture);
            ui.set_mix_query(form);
            ui.set_mix_tracks_open(false);
            ui.set_mix_sessions_older(false);
            ui.set_mix_sessions(Default::default());
            c.request_mix_page(false);
        });
        let weak = Rc::downgrade(self);
        ui.on_close_mix_timeline(move || {
            let Some(controller) = weak.upgrade() else {
                return;
            };
            let mut capture = controller.mix_capture.borrow_mut();
            capture.load_page = None;
            capture.selected_session.clear();
            if let Some(ui) = controller.ui.upgrade() {
                ui.set_mix_tracks_open(false);
            }
        });
        let weak = Rc::downgrade(self);
        ui.on_show_mix_loads(move |id, next, transitions| {
            if let Some(c) = weak.upgrade() {
                c.request_mix_loads(&id, next, transitions);
            }
        });
        let weak = Rc::downgrade(self);
        ui.on_apply_mix_limit(move |limit| {
            let Some(c) = weak.upgrade() else { return };
            let persistence = c.persistence.borrow();
            let Some(worker) = persistence.as_ref() else {
                return;
            };
            let mut capture = c.mix_capture.borrow_mut();
            if capture.page.is_some() {
                return;
            }
            match worker.set_mix_limit(limit, capture.query.clone()) {
                Ok(reply) => {
                    capture.page = Some(reply);
                    if let Some(ui) = c.ui.upgrade() {
                        ui.set_mix_page_busy(true);
                    }
                }
                Err(error) => {
                    if let Some(ui) = c.ui.upgrade() {
                        ui.set_status(error.into());
                    }
                }
            }
        });
        let weak = Rc::downgrade(self);
        ui.on_set_mix_details(move |venue, listeners| {
            if let Some(c) = weak.upgrade() {
                if let Err(message) = c.set_mix_details(&venue, &listeners) {
                    if let Some(ui) = c.ui.upgrade() {
                        ui.set_status(message.into());
                    }
                }
            }
        });
        let weak = Rc::downgrade(self);
        ui.on_browse_mix_sessions(move |older| {
            if let Some(controller) = weak.upgrade() {
                controller.request_mix_page(older);
            }
        });
        let weak = Rc::downgrade(self);
        ui.on_toggle_mix_capture(move |name| {
            let Some(c) = weak.upgrade() else { return };
            if !c.storage_ready.get() {
                return;
            }
            if c.mix_capture.borrow().live.is_some() {
                if let Some(ui) = c.ui.upgrade() {
                    if let Err(message) =
                        c.set_mix_details(&ui.get_mix_venue(), &ui.get_mix_listeners())
                    {
                        ui.set_status(message.into());
                        return;
                    }
                }
            }
            let mut capture = c.mix_capture.borrow_mut();
            if capture.live.is_some() {
                capture.end();
            } else {
                c.begin_mix(&mut capture, &name, None);
            }
        });
    }

    fn begin_mix(&self, capture: &mut Capture, name: &str, trigger: Option<(usize, &Path)>) {
        let mut live = Live::new(name);
        let engine = self.engine.borrow();
        // A load starts the session only once. Seed the other slots even when
        // the same file is loaded on multiple decks or a previous mix knew it.
        let triggering_slot = trigger.map(|(slot, _)| slot);
        for id in [DeckId::A, DeckId::B] {
            let slot = Self::grid_index(id);
            if triggering_slot == Some(slot) {
                continue;
            }
            let path = engine.snapshot(id).path;
            if capture.paths[slot] != path {
                capture.clear_route(slot);
                capture.paths[slot] = path;
            }
            if let Some(path) = &capture.paths[slot] {
                live.add_load(self.mix_load_event(slot, path));
            }
        }
        for i in 0..2 {
            if triggering_slot != Some(i + 2) {
                if let Some(path) = engine.extra_track_path(i) {
                    live.add_load(self.mix_load_event(i + 2, &path));
                } else {
                    capture.clear_route(i + 2);
                }
            }
        }
        if let Some((slot, path)) = trigger {
            live.add_load(self.mix_load_event(slot, path));
        }
        // A hard cut before the next timer tick still needs both sides.
        if let Some((tracks, measures)) = live.observed_routes(&capture.audible) {
            live.previous_tracks = tracks;
            live.previous_measures = measures;
        }
        if capture.live.is_some() {
            capture.waiting = Some(Box::new(live));
        } else {
            capture.displayed = None;
            capture.live = Some(live);
        }
    }

    fn register_mix_load(&self, capture: &mut Capture, slot: usize, path: &Path) {
        if let Some(live) = capture.active_mut() {
            live.add_load(self.mix_load_event(slot, path));
        } else {
            self.begin_mix(capture, "", Some((slot, path)));
        }
    }

    fn set_mix_details(&self, venue: &str, listeners: &str) -> Result<(), &'static str> {
        let listeners = listeners.trim();
        let count =
            if listeners.is_empty() {
                None
            } else {
                Some(
                    listeners.parse::<i32>().ok().filter(|n| *n >= 0).ok_or(
                        "Enter a nonnegative whole listener count or leave the field empty.",
                    )?,
                )
            };
        let mut capture = self.mix_capture.borrow_mut();
        if let Some(live) = capture
            .live
            .as_mut()
            .filter(|s| s.header.ended_ms.is_none())
        {
            let venue = venue.trim();
            if venue.chars().count() > 128 {
                return Err("Venue name exceeds 128 characters.");
            }
            live.header.venue = (!venue.is_empty()).then(|| venue.to_owned());
            live.header.listeners = count;
            live.dirty = true;
        }
        Ok(())
    }

    pub(super) fn note_mix_install(&self, id: DeckId) {
        // A real installation includes reloads and same-file Instant Doubles.
        let path = self.engine.borrow().snapshot(id).path;
        self.update_mix_track(id, path.as_ref(), true);
    }

    pub(super) fn note_extra_mix_install(&self, slot: usize) {
        if slot >= 2 || !self.storage_ready.get() {
            return;
        }
        if let Some(path) = self.engine.borrow().extra_track_path(slot) {
            let mut capture = self.mix_capture.borrow_mut();
            capture.clear_route(slot + 2);
            self.register_mix_load(&mut capture, slot + 2, &path);
        }
    }

    fn mix_load_event(&self, deck: usize, path: &Path) -> TrackLoad {
        let library = self.library.borrow();
        let track = library
            .track_id_for_path(path)
            .and_then(|id| library.track_by_id(id));
        let meta = track.map(|t| &t.metadata);
        let analysis = meta.and_then(|m| m.analysis.as_ref());
        TrackLoad {
            sequence: 0,
            time_ms: chrono::Utc::now().timestamp_millis(),
            deck,
            title: meta
                .map(|m| m.title.as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    path.file_stem()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned()
                }),
            artist: meta.map(|m| m.artist.clone()).unwrap_or_default(),
            genre: meta.map(|m| m.genre.clone()).unwrap_or_default(),
            bpm: track
                .and_then(|t| t.catalog_bpm())
                .map(|bpm| bpm as f32)
                .filter(|b| b.is_finite() && *b > 0.0),
            key: track
                .and_then(|t| t.effective_key())
                .map(|key| key.to_string())
                .unwrap_or_default(),
            path: path.to_string_lossy().into_owned(),
            phrase_markers: analysis
                .map(|a| a.phrase_boundaries_ms.clone())
                .unwrap_or_default(),
            energy: analysis
                .and_then(|a| a.energy_percent)
                .filter(|e| *e <= 100),
        }
    }

    fn save_mix_now(&self, header: &SessionHeader) -> Result<(), String> {
        self.persistence
            .borrow()
            .as_ref()
            .ok_or("Mix history storage unavailable.")?
            .save_mix_header(header.clone(), true)?
            .recv()
            .map_err(|e| e.to_string())?
    }

    pub(super) fn mix_recording_started(&self) -> Option<String> {
        if !self.storage_ready.get() {
            return None;
        }
        let mut capture = self.mix_capture.borrow_mut();
        if let Some(ended) = capture
            .live
            .as_ref()
            .filter(|s| s.header.ended_ms.is_some())
        {
            if let Err(e) = self.save_mix_now(&ended.header) {
                if let Some(ui) = self.ui.upgrade() {
                    ui.set_status(e.into());
                }
                return None;
            }
            capture.advance();
            if let Some(ui) = self.ui.upgrade() {
                ui.set_mix_venue(Default::default());
                ui.set_mix_listeners(Default::default());
            }
        }
        if capture.live.is_none() {
            self.begin_mix(&mut capture, "", None);
        }
        let header = &capture.live.as_ref()?.header;
        match self.save_mix_now(header) {
            Ok(()) => Some(header.id.clone()),
            Err(error) => {
                if let Some(ui) = self.ui.upgrade() {
                    ui.set_status(error.into());
                }
                None
            }
        }
    }

    pub(super) fn mix_recording_saved(&self, session_id: &str, path: &Path) {
        let persistence = self.persistence.borrow();
        let result = persistence
            .as_ref()
            .ok_or_else(|| "Mix history storage unavailable.".to_owned())
            .and_then(|worker| worker.link_mix_recording(session_id.to_owned(), path.to_owned()));
        match result {
            Ok(()) => self.mix_capture.borrow_mut().page_visible = false,
            Err(error) => {
                if let Some(ui) = self.ui.upgrade() {
                    ui.set_status(error.into());
                }
            }
        }
    }

    pub(super) fn observe_mix_track(&self, id: DeckId, path: Option<&Arc<std::path::Path>>) {
        self.update_mix_track(id, path, false);
    }

    fn update_mix_track(&self, id: DeckId, path: Option<&Arc<Path>>, installed: bool) {
        if !self.storage_ready.get() {
            return;
        }
        let i = Self::grid_index(id);
        let mut capture = self.mix_capture.borrow_mut();
        if !installed && capture.paths[i].as_ref() == path {
            return;
        }
        capture.paths[i] = path.cloned();
        capture.clear_route(i);
        if let Some(path) = path {
            self.register_mix_load(&mut capture, i, path);
        }
    }

    pub(super) fn observe_mix_routes(&self, ab: [bool; 2], timing: [(Option<f64>, Duration); 2]) {
        if !self.storage_ready.get() {
            return;
        }
        let mut capture = self.mix_capture.borrow_mut();
        let engine = self.engine.borrow();
        let routes = [
            ab[0],
            ab[1],
            engine.extra_playing(0),
            engine.extra_playing(1),
        ];
        let gains = engine.routed_gains();
        let now = Instant::now();
        let mut samples = [None; 4];
        if !engine.output_failed() && engine.master_volume() > 0. {
            for (slot, active) in routes.into_iter().enumerate() {
                if active && gains[slot] > 0. {
                    let (bpm, pos, peak) = if slot < 2 {
                        (
                            timing[slot].0,
                            timing[slot].1,
                            engine.channel_peak([DeckId::A, DeckId::B][slot]),
                        )
                    } else {
                        engine.extra_mix_measurement(slot - 2).unwrap_or_default()
                    };
                    let bpm = bpm.filter(|v| v.is_finite() && *v > 0.);
                    let style = if slot < 2 {
                        let deck = [DeckId::A, DeckId::B][slot];
                        capture.gestures[slot]
                            .observe(
                                now,
                                pos,
                                engine.platter_touched(deck),
                                engine.mix_timecode_speed(deck),
                            )
                            .or_else(|| {
                                (0..3)
                                    .any(|i| {
                                        let fx = engine.fx_slot(deck, i);
                                        fx.kind == crate::fx_chain::Kind::Delay
                                            && fx.delay.enabled
                                            && fx.delay.wet > 0.
                                    })
                                    .then_some("echo")
                            })
                    } else {
                        None
                    };
                    samples[slot] = Some(RouteSample {
                        bpm,
                        position: pos,
                        peak,
                        gain: gains[slot],
                        style,
                    });
                }
            }
        }
        capture.audible = samples;
        let Some(live) = capture.active_mut() else {
            return;
        };
        let Some((audible, measured)) = live.observed_routes(&samples) else {
            live.previous_tracks = [0; 4];
            live.overlap = None;
            return;
        };
        let fader = self
            .ui
            .upgrade()
            .map(|ui| ui.get_crossfader())
            .unwrap_or_default();
        live.observe_handoff(now, audible, measured, fader);
    }

    pub(super) fn poll_mix_history(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        self.poll_mix_page(&ui);
        let mut capture = self.mix_capture.borrow_mut();
        if let Some(reply) = &capture.pending {
            let result = match reply.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => Err("Mix history worker disconnected.".into()),
            };
            capture.pending = None;
            if result.is_ok() {
                let through = capture.sent_through;
                let sent_handoff = capture.sent_handoff;
                let sent_plays = capture.sent_plays;
                if let Some(live) = &mut capture.live {
                    live.header.unsaved_tracks.retain(|e| e.sequence > through);
                    live.header.handoffs.retain(|e| e.sequence > sent_handoff);
                    live.header.plays.drain(..sent_plays);
                }
            }
            match result {
                // A failed background save is transient (worker busy): the
                // dirty flag and retry_after already schedule another attempt,
                // so it must not overwrite user-facing status such as the
                // session-restore summary shown by the previous load.
                Err(_error) => {
                    if let Some(live) = &mut capture.live {
                        live.dirty = true;
                    }
                    capture.retry_after = Some(Instant::now() + Duration::from_secs(5));
                }
                Ok(())
                    if capture
                        .live
                        .as_ref()
                        .is_some_and(|s| s.header.ended_ms.is_some() && !s.dirty) =>
                {
                    capture.advance();
                    ui.set_mix_venue(Default::default());
                    ui.set_mix_listeners(Default::default());
                }
                _ => {}
            }
        }
        ui.set_mix_capture_active(capture.live.is_some());
        let retry = capture.retry_after.is_some_and(|at| Instant::now() < at);
        let Some(live) = &capture.live else {
            if capture.displayed.take().is_some() {
                ui.set_mix_capture_summary(Default::default());
            }
            return;
        };
        let elapsed = if live.header.ended_ms.is_some() {
            live.header.elapsed_ms
        } else {
            live.clock.elapsed().as_millis().min(i64::MAX as u128) as i64
        };
        let seconds = elapsed / 1000;
        let state = (live.header.loads, seconds);
        if ui.get_library_tab() == 3 && capture.displayed != Some(state) {
            ui.set_mix_capture_summary(
                format!(
                    "{} · {}:{:02}:{:02}",
                    live.header.name,
                    seconds / 3600,
                    seconds / 60 % 60,
                    seconds % 60
                )
                .into(),
            );
            ui.set_mix_capture_loads(live.header.loads.min(i32::MAX as u32) as i32);
            capture.displayed = Some(state);
        }
        let Some(live) = capture.live.as_mut() else {
            return;
        };
        if retry || (!live.dirty && elapsed - live.header.elapsed_ms < 30_000) {
            return;
        }
        let persistence = self.persistence.borrow();
        let Some(store) = persistence.as_ref() else {
            return;
        };
        live.header.elapsed_ms = elapsed;
        match store.save_mix_header(live.header.clone(), false) {
            Ok(rx) => {
                live.dirty = false;
                let loaded = live.header.loads;
                let handoff = live.handoff_seq;
                capture.sent_plays = live.header.plays.len();
                capture.sent_handoff = handoff;
                capture.sent_through = loaded;
                capture.pending = Some(rx);
                capture.retry_after = None;
            }
            Err(_error) => {
                live.dirty = true;
                capture.retry_after = Some(Instant::now() + Duration::from_secs(5));
            }
        }
    }

    fn request_mix_page(&self, older: bool) {
        let mut capture = self.mix_capture.borrow_mut();
        if capture.page.is_some() {
            return;
        }
        let before = if older {
            let Some(cursor) = capture.older.clone() else {
                return;
            };
            Some(cursor)
        } else {
            None
        };
        let persistence = self.persistence.borrow();
        let Some(worker) = persistence.as_ref() else {
            return;
        };
        match worker.mix_page(capture.query.clone(), before) {
            Ok(reply) => {
                capture.page = Some(reply);
                if let Some(ui) = self.ui.upgrade() {
                    ui.set_mix_page_busy(true);
                }
            }
            Err(error) => {
                if let Some(ui) = self.ui.upgrade() {
                    ui.set_status(error.into());
                }
            }
        }
    }

    fn request_mix_loads(&self, id: &str, next: bool, transitions: bool) {
        let Some(ui) = self.ui.upgrade() else { return };
        let mut capture = self.mix_capture.borrow_mut();
        if !next {
            if !id.is_empty() {
                capture.selected_session = id.to_owned();
                capture.breakdown = None;
                capture.breakdown_offset = 0;
                ui.set_mix_breakdown_open(false);
                capture.replay = None;
                capture.replay_needed = true;
                capture.replay_points.clear();
                ui.set_mix_replay(Default::default());
            }
            capture.after_load = 0;
            capture.load_paths.clear();
            capture.load_page = None;
            ui.set_mix_track_rows(Default::default());
            ui.set_mix_transition_rows(Default::default());
            ui.set_mix_show_transitions(transitions);
            ui.set_mix_more_tracks(false);
            ui.set_mix_tracks_open(!capture.selected_session.is_empty());
        }
        if capture.selected_session.is_empty() || capture.load_page.is_some() {
            return;
        }
        let persistence = self.persistence.borrow();
        let Some(worker) = persistence.as_ref() else {
            return;
        };
        match worker.mix_loads(
            capture.selected_session.clone(),
            capture.after_load,
            transitions,
        ) {
            Ok(rx) => capture.load_page = Some(rx),
            Err(e) => ui.set_status(e.into()),
        }
    }

    fn poll_mix_loads(&self, ui: &AppWindow) {
        let mut capture = self.mix_capture.borrow_mut();
        let Some(reply) = &capture.load_page else {
            return;
        };
        let result = match reply.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("Mix history worker disconnected.".into()),
        };
        capture.load_page = None;
        match result {
            Err(e) => ui.set_status(e.into()),
            Ok(TimelinePage::Transitions(mut rows)) => {
                ui.set_mix_more_tracks(rows.len() > PAGE_SIZE);
                rows.truncate(PAGE_SIZE);
                if let Some(last) = rows.last() {
                    capture.after_load = last.sequence;
                }
                ui.set_mix_transition_rows(ModelRc::new(VecModel::from(
                    rows.into_iter().map(transition_row).collect::<Vec<_>>(),
                )));
            }
            Ok(TimelinePage::Loads(mut rows)) => {
                ui.set_mix_more_tracks(rows.len() > PAGE_SIZE);
                rows.truncate(PAGE_SIZE);
                capture.load_paths = rows
                    .iter()
                    .map(|r| (PathBuf::from(&r.path), r.bpm.unwrap_or(0.)))
                    .collect();
                if let Some(last) = rows.last() {
                    capture.after_load = last.sequence;
                }
                let display = rows
                    .into_iter()
                    .map(|r| {
                        let when = chrono::DateTime::from_timestamp_millis(r.time_ms)
                            .map(|t| {
                                t.with_timezone(&chrono::Local)
                                    .format("%H:%M:%S")
                                    .to_string()
                            })
                            .unwrap_or_default();
                        let deck = ["A", "B", "C", "D"].get(r.deck).copied().unwrap_or("?");
                        let mut fields = vec![format!("{} · {when} · {deck}", r.sequence), r.title];
                        if !r.artist.is_empty() {
                            fields.push(r.artist);
                        }
                        if let Some(bpm) = r.bpm {
                            fields.push(format!("{bpm:.1} BPM"));
                        }
                        if !r.key.is_empty() {
                            fields.push(r.key);
                        }
                        if !r.genre.is_empty() {
                            fields.push(r.genre);
                        }
                        slint::SharedString::from(fields.join(" · "))
                    })
                    .collect::<Vec<_>>();
                ui.set_mix_track_rows(ModelRc::new(VecModel::from(display)));
            }
        }
    }

    fn poll_mix_page(&self, ui: &AppWindow) {
        self.poll_mix_restore(ui);
        if let Some(result) = self.mix_capture.borrow_mut().export.poll() {
            ui.set_mix_export_busy(false);
            match result {
                Ok(Some(path)) => {
                    ui.set_status(format!("Mix history exported to {}", path.display()).into())
                }
                Ok(None) => {}
                Err(e) => ui.set_status(e.into()),
            }
        }
        self.poll_mix_totals(ui);
        self.poll_mix_loads(ui);
        self.poll_replay(ui);
        self.poll_breakdown(ui);
        let mut capture = self.mix_capture.borrow_mut();
        if ui.get_library_tab() != 3 || !self.storage_ready.get() {
            capture.page_visible = false;
            return;
        }
        if !capture.page_visible {
            capture.page_visible = true;
            drop(capture);
            self.request_mix_page(false);
            return;
        }
        let Some(reply) = &capture.page else { return };
        let result = match reply.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("Mix history worker disconnected.".into()),
        };
        capture.page = None;
        ui.set_mix_page_busy(false);
        if std::mem::take(&mut capture.deleting) {
            let dialog = ui.global::<crate::MixDeleteDialog>();
            dialog.set_busy(false);
            if let Err(e) = &result {
                dialog.set_error(e.as_str().into());
                return;
            }
            if capture.delete_id.take().as_deref() == Some(capture.selected_session.as_str()) {
                capture.selected_session.clear();
                capture.load_page = None;
                capture.replay = None;
                capture.load_paths.clear();
                ui.set_mix_tracks_open(false);
            }
            ui.close_dialog(crate::DialogPage::MixDelete);
            if ui.get_mix_totals().ready {
                if let Some(worker) = self.persistence.borrow().as_ref() {
                    capture.totals = worker.mix_totals(ui.get_mix_totals().year).ok();
                }
            }
        }
        match result {
            Err(error) => ui.set_status(error.into()),
            Ok((mut rows, limit)) => {
                ui.set_mix_limit(limit);
                let more = rows.len() > PAGE_SIZE;
                rows.truncate(PAGE_SIZE);
                capture.older = rows
                    .last()
                    .filter(|_| more)
                    .map(|row| (row.sort_value, row.header.id.clone()));
                ui.set_mix_sessions_older(more);
                let entries = rows
                    .into_iter()
                    .map(|entry| {
                        let h = entry.header;
                        let when = chrono::DateTime::from_timestamp_millis(h.started_ms)
                            .map(|t| {
                                t.with_timezone(&chrono::Local)
                                    .format("%a · %Y-%m-%d %H:%M")
                                    .to_string()
                            })
                            .unwrap_or_default();
                        let seconds = h.elapsed_ms / 1000;
                        crate::MixHistoryRow {
                            session_id: h.id.into(),
                            name: h.name.into(),
                            started: when.into(),
                            duration: format!(
                                "{}:{:02}:{:02}",
                                seconds / 3600,
                                seconds / 60 % 60,
                                seconds % 60
                            )
                            .into(),
                            loads: h.loads.min(i32::MAX as u32) as i32,
                            venue: h.venue.unwrap_or_default().into(),
                            listeners: h.listeners.unwrap_or(-1),
                            recorded: h.recorded,
                            completed: h.ended_ms.is_some() || h.interrupted,
                            interrupted: h.interrupted,
                            bpm: entry
                                .average_bpm
                                .map(|v| format!("{v:.1}"))
                                .unwrap_or_default()
                                .into(),
                            peak: entry.peak_energy.map(i32::from).unwrap_or(-1),
                            genre: entry.top_genre.unwrap_or_default().into(),
                            quality: entry.mean_quality.map(|v| v.round() as i32).unwrap_or(-1),
                        }
                    })
                    .collect::<Vec<_>>();
                ui.set_mix_sessions(ModelRc::new(VecModel::from(entries)));
            }
        }
    }

    fn poll_breakdown(&self, ui: &AppWindow) {
        let mut capture = self.mix_capture.borrow_mut();
        let Some((kind, offset, rx)) = &capture.breakdown else {
            return;
        };
        let result = match rx.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("Mix history worker disconnected.".into()),
        };
        let (kind, offset) = (*kind, *offset);
        capture.breakdown = None;
        if !ui.get_mix_tracks_open() {
            return;
        }
        match result {
            Err(e) => ui.set_status(e.into()),
            Ok(mut rows) => {
                ui.set_mix_breakdown_next(rows.len() > PAGE_SIZE);
                rows.truncate(PAGE_SIZE);
                let display = rows
                    .into_iter()
                    .map(|r| crate::MixBreakdownRow {
                        label: r.label.into(),
                        count: r.uses.to_string().into(),
                        share: format!("{:.1}%", r.percent).into(),
                    })
                    .collect::<Vec<_>>();
                capture.breakdown_offset = offset;
                ui.set_mix_breakdown_kind(kind);
                ui.set_mix_breakdown_previous(offset > 0);
                ui.set_mix_breakdown_rows(ModelRc::new(VecModel::from(display)));
                ui.set_mix_breakdown_open(true);
            }
        }
    }

    fn poll_replay(&self, ui: &AppWindow) {
        if !ui.get_mix_tracks_open() || ui.get_library_tab() != 3 {
            return;
        }
        let mut capture = self.mix_capture.borrow_mut();
        if capture.replay_needed && capture.load_page.is_none() {
            capture.replay_needed = false;
            let storage = self.persistence.borrow();
            let Some(worker) = storage.as_ref() else {
                return;
            };
            match worker.mix_replay(capture.selected_session.clone()) {
                Ok(rx) => capture.replay = Some(rx),
                Err(e) => ui.set_status(e.into()),
            }
        }
        let Some(rx) = &capture.replay else { return };
        let result = match rx.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("Mix history worker disconnected.".into()),
        };
        capture.replay = None;
        match result {
            Err(e) => ui.set_status(e.into()),
            Ok(points) => {
                let display = points
                    .iter()
                    .map(|p| {
                        let sec = p.offset_ms / 1000;
                        crate::MixReplayPoint {
                            energy: p.energy.map(|n| n.round() as i32).unwrap_or(-1),
                            quality: p.quality.map(|n| n.round() as i32).unwrap_or(-1),
                            has_load: p.first_load.is_some(),
                            has_transition: p.first_transition.is_some(),
                            time: format!("{}:{:02}:{:02}", sec / 3600, sec / 60 % 60, sec % 60)
                                .into(),
                        }
                    })
                    .collect::<Vec<_>>();
                capture.replay_points = points;
                ui.set_mix_replay(ModelRc::new(VecModel::from(display)));
            }
        }
    }

    fn poll_mix_totals(&self, ui: &AppWindow) {
        let mut capture = self.mix_capture.borrow_mut();
        let Some(rx) = &capture.totals else { return };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("Mix history worker disconnected.".into()),
        };
        capture.totals = None;
        match result {
            Err(e) => ui.set_status(e.into()),
            Ok(t) => {
                let sec = t.duration_ms / 1000;
                let score = |value: Option<f64>| value.map(|v| v.round() as i32).unwrap_or(-1);
                let months = t
                    .months
                    .into_iter()
                    .map(|m| {
                        let length = m
                            .mean_ms
                            .map(|v| {
                                let s = (v / 1000.).round() as i64;
                                format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
                            })
                            .unwrap_or_default();
                        crate::MixMonthView {
                            month: m.month.into(),
                            sessions: m.sessions.to_string().into(),
                            mean_duration: length.into(),
                            plays: m.plays.to_string().into(),
                            unique_tracks: m.distinct_tracks.to_string().into(),
                            genre: m.genre.unwrap_or_default().into(),
                            quality: score(m.quality),
                            rated: m.rated.to_string().into(),
                            fade: score(m.technique_scores[0]),
                            cut: score(m.technique_scores[1]),
                            overlap: score(m.technique_scores[2]),
                            echo: score(m.technique_scores[3]),
                            spin: score(m.technique_scores[4]),
                            brake: score(m.technique_scores[5]),
                        }
                    })
                    .collect::<Vec<_>>();
                ui.set_mix_totals(crate::MixTotalsView {
                    techniques: ModelRc::new(VecModel::from(
                        t.techniques
                            .map(|n| n.min(i64::from(i32::MAX)) as i32)
                            .to_vec(),
                    )),
                    quality_bands: ModelRc::new(VecModel::from(
                        t.quality_bands
                            .map(|n| n.min(i64::from(i32::MAX)) as i32)
                            .to_vec(),
                    )),
                    ready: true,
                    year: t.year,
                    first_year: t.first_year,
                    current_year: t.current_year,
                    months: ModelRc::new(VecModel::from(months)),
                    sessions: t.sessions.to_string().into(),
                    duration: format!("{}:{:02}:{:02}", sec / 3600, sec / 60 % 60, sec % 60).into(),
                    tracks: t.unique_tracks.to_string().into(),
                    quality: t.mean_quality.map(|v| v.round() as i32).unwrap_or(-1),
                    week: t.last_week.to_string().into(),
                    month: t.last_month.to_string().into(),
                    genres: t.genres.join(" · ").into(),
                });
            }
        }
    }

    pub(super) fn finish_mix_history(&self) -> Result<(), String> {
        if !self.storage_ready.get() || self.persistence.borrow().is_none() {
            // No worker available: discard the capture instead of failing the
            // caller (e.g. close_library) so session-only operation still works.
            *self.mix_capture.borrow_mut() = Capture::default();
            return Ok(());
        }
        let mut capture = self.mix_capture.borrow_mut();
        while capture.live.is_some() {
            capture.end();
            let Some(live) = &capture.live else { break };
            self.save_mix_now(&live.header)?;
            capture.advance();
        }
        *capture = Capture::default();
        if let Some(ui) = self.ui.upgrade() {
            ui.set_mix_sessions(Default::default());
            ui.set_mix_track_rows(Default::default());
            ui.set_mix_transition_rows(Default::default());
            ui.set_mix_tracks_open(false);
            ui.set_mix_more_tracks(false);
            ui.set_mix_sessions_older(false);
            ui.set_mix_page_busy(false);
            ui.set_mix_limit(0);
            ui.close_dialog(crate::DialogPage::MixDelete);
            ui.set_mix_export_busy(false);
            ui.set_mix_include_personal(false);
            ui.set_mix_query(Default::default());
            ui.set_mix_totals(Default::default());
            ui.set_mix_capture_active(false);
            ui.set_mix_venue(Default::default());
            ui.set_mix_listeners(Default::default());
            ui.set_mix_capture_summary(Default::default());
        }
        Ok(())
    }
}
