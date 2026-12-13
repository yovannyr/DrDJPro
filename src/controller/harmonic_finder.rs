use super::{set_planning::Lane, *};
use crate::cancellation::Cancellation;
use crate::library::PlanningCatalog;
use crate::{DialogPage, FinderRow, HarmonicFinderDialog, KeyRelationView};
use drdjpro_ui_spike::analysis::keys::{CamelotKey, HarmonicRating, KeyMode};
use std::{collections::BTreeMap, time::Instant};

const LIMIT: usize = 100;
const CACHE_SIZE: usize = 4;

struct Hit {
    id: i32,
    path: PathBuf,
    key: CamelotKey,
    bpm: Option<f64>,
}

#[derive(Clone)]
struct Matches {
    total: i32,
    hits: Arc<[Hit]>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Context {
    source: i32,
    id: Option<i32>,
    generation: u64,
    revision: u64,
    expanded: bool,
    exact: bool,
}

// Different decks can share a ranking. Exclude the current track only when
// presenting the result, keeping one spare candidate to fill the final slot.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Query {
    key: CamelotKey,
    tempo_bits: Option<u64>,
    generation: u64,
    revision: u64,
    expanded: bool,
    exact: bool,
}

fn visible_hits(hits: &[Hit], excluded: Option<i32>) -> impl Iterator<Item = &Hit> {
    hits.iter()
        .filter(move |hit| Some(hit.id) != excluded)
        .take(LIMIT)
}

#[derive(Default)]
pub(super) struct State {
    open: bool,
    source: i32,
    preferred_source: Option<i32>,
    expanded: bool,
    exact: bool,
    context: Option<Context>,
    query: Option<Query>,
    excluded: Option<i32>,
    last_poll: Option<Instant>,
    epoch: i32,
    hits: Arc<[Hit]>,
    cache: std::collections::VecDeque<(Query, Matches)>,
    lane: Lane<Matches>,
}

fn key_label(key: CamelotKey) -> slint::SharedString {
    let suffix = if key.mode == KeyMode::Minor { "m" } else { "" };
    format!("{key} · {}{suffix}", key.display_tonic()).into()
}

fn rank(source: CamelotKey, target: CamelotKey, expanded: bool) -> Option<u8> {
    let relation = source.relationship_to(target)?;
    let difficulty = relation.mix_transition().difficulty();
    let include = matches!(
        relation.rating,
        HarmonicRating::Perfect | HarmonicRating::Good
    ) || (expanded && relation.rating == HarmonicRating::Fair)
        || (difficulty == 1 && (source.mode == target.mode || expanded));
    include.then_some(difficulty)
}

fn search(
    catalog: PlanningCatalog,
    query: Query,
    cancel: &Cancellation,
) -> Result<Matches, String> {
    let bpm = query.tempo_bits.map(f64::from_bits);
    let priorities: [Option<u8>; 24] = std::array::from_fn(|i| {
        let target = super::camelot_wheel::key_at(i as i32)?;
        if query.exact && target != query.key {
            return None;
        }
        rank(query.key, target, query.expanded)
    });
    let mut best = BTreeMap::new();
    let mut total = 0;
    for row in catalog.rows() {
        cancel.check()?;
        if !row.available || row.avoid {
            continue;
        }
        let Some(target) = row.key else { continue };
        let Some(priority) = target.wheel_index().and_then(|i| priorities[i]) else {
            continue;
        };
        total += 1;
        // Absolute differences are nonnegative: their bit pattern sorts in numerical order.
        let distance = bpm
            .zip(row.bpm)
            .map_or(u64::MAX, |(a, b)| (a - b).abs().to_bits());
        let order = (priority, distance, row.id);
        if best.len() == LIMIT + 1 {
            if best
                .last_key_value()
                .is_some_and(|(worst, _)| *worst <= order)
            {
                continue;
            }
            best.pop_last();
        }
        best.insert(order, (row, target));
    }
    let hits = best
        .into_values()
        .map(|(row, key)| Hit {
            id: row.id,
            path: row.path.to_owned(),
            key,
            bpm: row.bpm,
        })
        .collect();
    Ok(Matches { total, hits })
}

impl AudioController {
    pub(super) fn find_wheel_key(&self, index: i32) {
        if super::camelot_wheel::key_at(index).is_none() {
            return;
        }
        let Some(ui) = self.ui.upgrade() else { return };
        ui.close_dialog(DialogPage::CamelotWheel);
        let mut state = self.harmonic_finder.borrow_mut();
        let open = state.open;
        state.preferred_source = Some(index + 3);
        state.source = index + 3;
        state.exact = true;
        drop(state);
        if open {
            self.poll_harmonic_finder(true);
        } else {
            ui.global::<HarmonicFinderDialog>().invoke_open_finder();
        }
    }

    pub(super) fn wire_harmonic_finder(self: &Rc<Self>, ui: &AppWindow) {
        let dialog = ui.global::<HarmonicFinderDialog>();
        let weak = Rc::downgrade(self);
        dialog.on_open_finder(move || {
            let Some(c) = weak.upgrade() else { return };
            let Some(ui) = c.ui.upgrade() else { return };
            if c.harmonic_finder.borrow().open || !c.storage_ready.get() {
                return;
            }
            let engine = c.engine.borrow();
            let a = engine.snapshot(DeckId::A);
            let b = engine.snapshot(DeckId::B);
            drop(engine);
            let library = c.library.borrow();
            let has_key = |path: Option<&Path>| {
                path.and_then(|p| library.track_id_for_path(p))
                    .and_then(|id| library.track_by_id(id))
                    .and_then(|t| t.effective_key())
                    .is_some()
            };
            let a_key = has_key(a.path.as_deref());
            let b_key = has_key(b.path.as_deref());
            let fallback = if b_key && (b.playing && !a.playing || !a_key) {
                1
            } else if a_key {
                0
            } else if library.selected_id() > 0 {
                2
            } else if b.loaded && !a.loaded {
                1
            } else {
                0
            };
            drop(library);
            let (source, expanded) = {
                let mut state = c.harmonic_finder.borrow_mut();
                state.open = true;
                state.source = state.preferred_source.unwrap_or(fallback);
                state.context = None;
                (state.source, state.expanded)
            };
            let dialog = ui.global::<HarmonicFinderDialog>();
            ui.global::<crate::HarmonyViews>().set_mode(1);
            dialog.set_expanded(expanded);
            dialog.set_source(source);
            ui.open_dialog(DialogPage::HarmonicFinder);
            c.poll_harmonic_finder(true);
        });
        let weak = Rc::downgrade(self);
        dialog.on_change_source(move |source| {
            if let Some(c) = weak.upgrade() {
                if (0..=26).contains(&source) {
                    let mut state = c.harmonic_finder.borrow_mut();
                    state.source = source;
                    state.preferred_source = Some(source);
                    state.exact = source >= 3;
                    drop(state);
                    c.poll_harmonic_finder(true);
                }
            }
        });
        let weak = Rc::downgrade(self);
        dialog.on_exact_only(move |exact| {
            if let Some(c) = weak.upgrade() {
                let mut state = c.harmonic_finder.borrow_mut();
                if state.source >= 3 && state.exact != exact {
                    state.exact = exact;
                    drop(state);
                    c.poll_harmonic_finder(true);
                }
            }
        });
        let weak = Rc::downgrade(self);
        dialog.on_expand(move |expanded| {
            if let Some(c) = weak.upgrade() {
                c.harmonic_finder.borrow_mut().expanded = expanded;
                c.poll_harmonic_finder(true);
            }
        });
        let weak = Rc::downgrade(self);
        dialog.on_load_hit(move |id, epoch, destination| {
            if let Some(c) = weak.upgrade() {
                c.load_finder_hit(id, epoch, destination);
            }
        });
        let weak = Rc::downgrade(self);
        dialog.on_dismiss(move || {
            if let Some(c) = weak.upgrade() {
                c.close_harmonic_finder();
            }
        });
    }

    pub(super) fn close_harmonic_finder(&self) {
        let mut state = self.harmonic_finder.borrow_mut();
        if !state.open {
            return;
        }
        state.lane.cancel();
        state.hits = Arc::default();
        state.open = false;
        drop(state);
        if let Some(ui) = self.ui.upgrade() {
            ui.global::<HarmonicFinderDialog>()
                .set_rows(Default::default());
            ui.close_dialog(DialogPage::HarmonicFinder);
        }
    }

    pub(super) fn poll_harmonic_finder(&self, force: bool) {
        let mut state = self.harmonic_finder.borrow_mut();
        if !state.open {
            return;
        }
        if !self.storage_ready.get() {
            drop(state);
            self.close_harmonic_finder();
            return;
        }
        if !force
            && state
                .last_poll
                .is_some_and(|t| t.elapsed() < Duration::from_millis(100))
        {
            return;
        }
        state.last_poll = Some(Instant::now());
        let Some(ui) = self.ui.upgrade() else { return };
        let dialog = ui.global::<HarmonicFinderDialog>();
        let engine = self.engine.borrow();
        let a = engine.snapshot(DeckId::A);
        let b = engine.snapshot(DeckId::B);
        drop(engine);
        let can_load = self.pending.borrow().is_none() && self.pending_import.borrow().is_none();
        dialog.set_can_load_a(can_load && !a.playing);
        dialog.set_can_load_b(can_load && !b.playing);
        let library = self.library.borrow();
        let id = match state.source {
            0 => a
                .path
                .as_deref()
                .and_then(|path| library.track_id_for_path(path)),
            1 => b
                .path
                .as_deref()
                .and_then(|path| library.track_id_for_path(path)),
            2 => Some(ui.get_selected_track()).filter(|id| *id > 0 && *id == library.selected_id()),
            _ => None,
        };
        let context = Context {
            source: state.source,
            id,
            revision: library.revision(),
            generation: self.library_generation.get(),
            expanded: state.expanded && !state.exact,
            exact: state.exact && state.source >= 3,
        };
        let mut cached = None;
        if state.context != Some(context) {
            state.context = Some(context);
            state.epoch = state.epoch.wrapping_add(1);
            state.lane.cancel();
            state.hits = Arc::default();
            state.cache.retain(|(old, _)| {
                old.revision == context.revision && old.generation == context.generation
            });
            dialog.set_rows(Default::default());
            dialog.set_total(0);
            dialog.set_source(state.source);
            dialog.set_expanded(context.expanded);
            dialog.set_exact(context.exact);
            let origin = id
                .and_then(|id| library.planning_track(id))
                .filter(|track| track.available);
            dialog.set_origin(
                origin
                    .as_ref()
                    .map_or_else(Default::default, |s| s.name.as_str().into()),
            );
            let reference = super::camelot_wheel::key_at(state.source - 3)
                .or_else(|| origin.as_ref().and_then(|track| track.key));
            state.excluded = origin
                .as_ref()
                .filter(|track| !track.avoid)
                .map(|track| track.id);
            state.query = reference.map(|key| Query {
                key,
                tempo_bits: origin
                    .as_ref()
                    .and_then(|track| track.bpm)
                    .map(f64::to_bits),
                revision: context.revision,
                generation: context.generation,
                expanded: context.expanded,
                exact: context.exact,
            });
            dialog.set_origin_key(reference.map_or_else(Default::default, key_label));
            let Some(query) = state.query else {
                dialog
                    .set_status("Choose a source track with an analyzed or confirmed key.".into());
                return;
            };
            if let Some(index) = state.cache.iter().position(|(old, _)| *old == query) {
                cached = state.cache.remove(index).map(|(_, matches)| Ok(matches));
            } else {
                let catalog = library.whole_planning_catalog();
                state
                    .lane
                    .submit(Box::new(move |cancel| search(catalog, query, cancel)));
                dialog.set_status("Finding compatible tracks…".into());
            }
        }
        let Some(result) = cached.or_else(|| state.lane.poll()) else {
            return;
        };
        let matches = match result {
            Ok(result) => result,
            Err(error) => {
                dialog.set_status(error.into());
                return;
            }
        };
        let Some(query) = state.query else {
            return;
        };
        let reference = query.key;
        let mut rows = Vec::with_capacity(matches.hits.len().min(LIMIT));
        if state.cache.len() == CACHE_SIZE {
            state.cache.pop_front();
        }
        state.cache.push_back((query, matches.clone()));
        for hit in visible_hits(&matches.hits, state.excluded) {
            let Some(track) = library.track_by_id(hit.id) else {
                continue;
            };
            let relation = KeyRelationView::between_keys(Some(reference), Some(hit.key));
            rows.push(FinderRow {
                id: hit.id,
                epoch: state.epoch,
                title: track.display_title().into(),
                artist: track.metadata.artist.as_str().into(),
                genre: track.metadata.genre.as_str().into(),
                bpm: hit
                    .bpm
                    .map_or_else(Default::default, |v| format!("{v:.1}").into()),
                key: key_label(hit.key),
                tint: super::camelot_wheel::tint(hit.key),
                relative: reference.number == hit.key.number && reference.mode != hit.key.mode,
                major: hit.key.mode == KeyMode::Major,
                relation,
            });
        }
        // An eligible origin always matches its own key, even outside the top 101.
        dialog.set_total(
            matches
                .total
                .saturating_sub(i32::from(state.excluded.is_some())),
        );
        dialog.set_status(if rows.is_empty() && query.exact {
            "No matches for this key. Turn off the exact key filter to find compatible tracks."
                .into()
        } else if rows.is_empty() {
            "No matches. Analyze more tracks or expand the search.".into()
        } else {
            Default::default()
        });
        dialog.set_rows(Rc::new(VecModel::from(rows)).into());
        state.hits = matches.hits;
    }

    fn load_finder_hit(&self, id: i32, epoch: i32, destination: i32) {
        self.poll_harmonic_finder(true);
        let Some(ui) = self.ui.upgrade() else { return };
        let dialog = ui.global::<HarmonicFinderDialog>();
        let state = self.harmonic_finder.borrow();
        if !state.open || epoch != state.epoch {
            return;
        }
        let Some(hit) = visible_hits(&state.hits, state.excluded).find(|hit| hit.id == id) else {
            return;
        };
        let library = self.library.borrow();
        let Some(track) = library.track_by_id(id).filter(|track| {
            track.available && track.path == hit.path && track.effective_key() == Some(hit.key)
        }) else {
            dialog.set_status("This match changed. Choose a current result.".into());
            return;
        };
        let deck = match destination {
            0 => DeckId::A,
            1 => DeckId::B,
            -1 if state.source == 0 => DeckId::B,
            -1 if state.source == 1 || dialog.get_can_load_a() => DeckId::A,
            -1 => DeckId::B,
            _ => return,
        };
        if !(if deck == DeckId::A {
            dialog.get_can_load_a()
        } else {
            dialog.get_can_load_b()
        }) {
            dialog.set_status("Pause the destination deck and wait for any active load.".into());
            return;
        }
        let bpm = track.metadata.analysis.as_ref().map_or(0.0, |a| a.bpm);
        let path = track.path.clone();
        drop(library);
        drop(state);
        self.start_load(deck, Arc::new(move || Some(path.clone())), bpm);
        if self.pending.borrow().is_some() {
            self.close_harmonic_finder();
        }
    }
}
