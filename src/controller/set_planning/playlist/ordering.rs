//! Pairwise scoring and selection for a bounded playlist preview.
use super::*;
use crate::{cancellation::Cancellation, library_store::smart_playlists::MixVotes};
use drdjpro_ui_spike::{compare_catalog_pair, PairFeatures};

const NO_PAIR: &str = "No compatible pair. Relax filters or add more tracks.";

#[derive(Clone, Copy, PartialEq, Eq)]
struct Options {
    flow: RequestedEnergyFlow,
    same_genre: bool,
    seconds: i32,
    require_keys: bool,
    auto_tempo: bool,
}

impl Options {
    fn read(panel: &crate::PlanningDialog<'_>, draft: &Draft) -> Self {
        Self {
            flow: RequestedEnergyFlow::from_code(panel.get_auto_flow()).unwrap_or_default(),
            same_genre: panel.get_auto_same_genre(),
            seconds: panel.get_auto_seconds().clamp(15, 60),
            require_keys: draft.filters.match_keys,
            auto_tempo: panel.get_auto_tempo(),
        }
    }
}

pub(super) struct Order {
    options: Options,
    entries: Vec<Entry>,
    original_count: usize,
}

fn current(storage: &Storage) -> Option<&Draft> {
    storage
        .draft
        .as_ref()
        .or_else(|| storage.opened.as_ref().map(|saved| &saved.draft))
}

pub(super) fn features(library: &crate::library::Library, e: &Entry) -> PairFeatures {
    let legacy = track_details::legacy_track(library, e);
    let genre = e
        .details
        .as_ref()
        .map(|d| d.genre.as_str())
        .or(e.generated_genre.as_deref())
        .or_else(|| legacy.map(|track| track.metadata.genre.as_str()))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase);
    PairFeatures {
        bpm: (e.bpm.is_finite() && e.bpm > 0.).then_some(e.bpm),
        energy: e.energy.filter(|v| (0.0..=1.0).contains(v)).map(f64::from),
        key: e.key.clone().or_else(|| {
            legacy
                .and_then(|t| t.effective_key())
                .map(|k| k.to_string())
        }),
        genre,
    }
}

fn plan(
    entries: Vec<Entry>,
    features: Vec<PairFeatures>,
    votes: &MixVotes,
    options: Options,
    anchor: Option<usize>,
    cancel: &Cancellation,
) -> Result<Order, String> {
    let n = entries.len();
    let fade = options.seconds as u64 * 1000;
    let mut scores = vec![None; n * n];
    // Eligibility is symmetric. Overrides are directional and cannot relax a hard limit.
    for i in 0..n {
        cancel.check()?;
        for j in i + 1..n {
            let (a, b) = (&features[i], &features[j]);
            if options.same_genre && (a.genre.is_none() || a.genre != b.genre) {
                continue;
            }
            let pair = compare_catalog_pair(a, b);
            if pair.exceeds_tempo_limit
                || (options.auto_tempo && pair.bpm.is_none())
                || pair.key.is_some_and(|k| k < 0.8)
                || (options.require_keys && pair.key.is_none())
            {
                continue;
            }
            let Some(score) = pair.overall else { continue };
            let known = [pair.bpm, pair.key, pair.energy, pair.genre]
                .iter()
                .flatten()
                .count();
            // A single known field should not outrank a well-supported match.
            let evidence = score - 0.045 * (4 - known) as f64;
            for (from, to) in [(i, j), (j, i)] {
                let key = (entries[from].track_id, entries[to].track_id);
                let learned = match votes.get(&key) {
                    Some(true) => 0.15,
                    Some(false) => -0.20,
                    None => 0.,
                };
                scores[from * n + to] = Some(evidence + learned);
            }
        }
    }

    let mut best = Vec::new();
    let mut best_quality = f64::NEG_INFINITY;
    for start in 0..n {
        cancel.check()?;
        if anchor.is_some_and(|a| start != a) {
            continue;
        }
        let mut path = vec![start];
        let mut used = vec![false; n];
        used[start] = true;
        let mut quality = 0.;
        let mut last_energy = features[start].energy;
        let mut from = start;
        loop {
            let needed = if path.len() == 1 { fade } else { 2 * fade };
            if entries[from]
                .duration_ms
                .is_some_and(|ms| ms <= needed + 500)
            {
                break;
            }
            let mut next = None;
            let mut high = f64::NEG_INFINITY;
            for j in 0..n {
                if used[j] || entries[j].duration_ms.is_some_and(|ms| ms <= fade + 500) {
                    continue;
                }
                let Some(mut score) = scores[from * n + j] else {
                    continue;
                };
                if let Some((a, b)) = last_energy.zip(features[j].energy) {
                    let delta = b - a;
                    match options.flow {
                        RequestedEnergyFlow::Buildup if delta < 0. => continue,
                        RequestedEnergyFlow::Cooldown if delta > 0. => continue,
                        RequestedEnergyFlow::Plateau => score -= 0.8 * delta.abs(),
                        RequestedEnergyFlow::Wave => {
                            // Four-track rise and fall, with smooth intermediate steps.
                            let peak = (path.len() % 8) as f64 / 4.;
                            let target = 0.2 + 0.65 * (1. - (peak - 1.).abs());
                            score -= 0.85 * (target - b).abs();
                        }
                        _ => score -= 0.4 * delta.abs(),
                    }
                }
                if score > high {
                    high = score;
                    next = Some(j);
                }
            }
            let Some(j) = next else { break };
            path.push(j);
            used[j] = true;
            quality += high;
            last_energy = features[j].energy.or(last_energy);
            from = j;
        }
        if path.len() > best.len() || (path.len() == best.len() && quality > best_quality) {
            best = path;
            best_quality = quality;
        }
    }
    if best.len() < 2 {
        return Err(NO_PAIR.into());
    }
    let mut slots: Vec<_> = entries.into_iter().map(Some).collect();
    let entries = best.into_iter().filter_map(|i| slots[i].take()).collect();
    Ok(Order {
        entries,
        original_count: n,
        options,
    })
}

impl AudioController {
    pub(super) fn wire_order(self: &Rc<Self>, view: &AppWindow) {
        let weak = Rc::downgrade(self);
        view.planning_dialog().on_plan_automix(move || {
            let Some(c) = weak.upgrade() else { return };
            c.poll_set_planning();
            let mut state = c.set_planning.borrow_mut();
            let state = &mut *state;
            let Some(session) = &state.session else {
                return;
            };
            let panel = session.view.planning_dialog();
            let storage = &mut state.stored_playlists;
            if storage.busy()
                || c.auto_queue.borrow().is_some()
                || panel.get_auto_play()
                || session.generation != c.library_generation.get()
            {
                return;
            }
            let Some(draft) = current(storage) else {
                return;
            };
            if !(2..=200).contains(&draft.entries.len()) {
                panel.set_playlist_storage_status(NO_PAIR.into());
                return;
            }
            let library = c.library.borrow();
            if draft.entries.iter().any(|e| {
                library.track_by_id(e.track_id).is_none_or(|t| {
                    !t.available || t.path != e.path || e.live_track_id != Some(t.id)
                })
            }) {
                panel.set_playlist_storage_status(
                    "Remove unavailable tracks before saving the mix plan.".into(),
                );
                return;
            }
            let engine = c.engine.borrow();
            let mut playing = [DeckId::A, DeckId::B]
                .into_iter()
                .map(|id| engine.snapshot(id))
                .filter(|deck| deck.playing);
            let anchor = playing
                .next()
                .filter(|_| playing.next().is_none())
                .and_then(|deck| {
                    draft
                        .entries
                        .iter()
                        .position(|e| Some(e.path.as_path()) == deck.path.as_deref())
                });
            let store = match c.playlist_store() {
                Ok(store) => store,
                Err(e) => {
                    panel.set_playlist_storage_status(e.into());
                    return;
                }
            };
            let options = Options::read(&panel, draft);
            let entries = draft.entries.clone();
            let features = entries.iter().map(|e| features(&library, e)).collect();
            panel.set_playlist_storage_busy(true);
            panel.set_playlist_storage_status("Generating preview…".into());
            storage.order.submit(Box::new(move |cancel| {
                cancel.check()?;
                let votes = store.mix_votes(entries.iter().map(|e| e.track_id).collect())?;
                plan(entries, features, &votes, options, anchor, cancel)
            }));
        });
    }
}

pub(super) fn poll(
    storage: &mut Storage,
    panel: &crate::PlanningDialog<'_>,
    library: &crate::library::Library,
) {
    let Some(result) = storage.order.poll() else {
        return;
    };
    let applied = result.and_then(|order| {
        if panel.get_auto_play()
            || current(storage).is_none_or(|d| Options::read(panel, d) != order.options)
        {
            return Err("Settings changed. Plan Automix again.".to_string());
        }
        let count = order.entries.len();
        editor::replace_order(storage, panel, library, order.entries)?;
        if count < order.original_count {
            panel.set_playlist_storage_status(
                "Only compatible tracks were included. Review the draft before saving.".into(),
            );
        }
        Ok(())
    });
    if let Err(message) = applied {
        panel.set_playlist_storage_status(message.into());
    }
}
