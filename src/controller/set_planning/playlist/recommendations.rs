use super::*;
use crate::{library::PlanningCatalog, set_planner::PlanningRef, PlaylistRecommendation};
use std::collections::{BTreeMap, HashMap};

#[derive(Default)]
pub(super) struct Recommendations {
    feedback: Option<Receiver<Result<(u64, u64), String>>>,
    totals_loaded: bool,
    key: Option<(i32, u64, u16, bool, u64, bool)>,
    last_poll: Option<std::time::Instant>,
    lane: Lane<Vec<Hit>>,
}

struct Hit {
    id: i32,
    title: String,
    score: i32,
    key: bool,
    bpm: bool,
    energy: bool,
    genre: bool,
    plays: u32,
    bpm_delta: Option<f64>,
    energy_delta: Option<u8>,
    rating: Option<u8>,
    preference: Option<bool>,
    breakdown: Option<drdjpro_ui_spike::PairComparison>,
}

fn score(a: PlanningRef<'_>, b: PlanningRef<'_>, plays: u32, similar: bool) -> Option<(f64, Hit)> {
    let harmonic = a
        .key
        .zip(b.key)
        .is_some_and(|(x, y)| x.harmonic_mix_with(y));
    let bpm = a.bpm.zip(b.bpm).map(|(x, y)| (x - y).abs());
    if !similar && bpm.is_some_and(|delta| delta > 10.) {
        return None;
    }
    let energy = a
        .energy
        .zip(b.energy)
        .filter(|(x, y)| (1..=10).contains(x) && (1..=10).contains(y))
        .map(|(x, y)| x.abs_diff(y));
    let genre = !a.genre.trim().is_empty()
        && a.genre.trim().to_lowercase() == b.genre.trim().to_lowercase();
    let musical = 30. * f64::from(harmonic)
        + bpm.map_or(0., |delta| ((10. - delta) * 2.5).max(0.))
        + energy.map_or(0., |delta| 20. * (1. - f64::from(delta) / 9.))
        + 15. * f64::from(genre);
    if musical <= 0. {
        return None;
    }
    let total = if similar {
        musical + 10. * f64::from(a.key.is_some() && a.key == b.key)
    } else {
        musical + b.rating_percent.map_or(0., |r| f64::from(r) / 10.)
    };
    Some((
        total,
        Hit {
            id: b.id,
            title: String::new(),
            score: total.round() as i32,
            key: harmonic,
            bpm: bpm.is_some_and(|d| d <= 5.),
            energy: energy.is_some_and(|d| d <= 1),
            genre,
            plays,
            bpm_delta: bpm,
            energy_delta: energy,
            rating: b.rating_percent,
            preference: None,
            breakdown: None,
        },
    ))
}

fn components(track: PlanningRef<'_>) -> drdjpro_ui_spike::PairFeatures {
    drdjpro_ui_spike::PairFeatures {
        bpm: track.bpm,
        key: track.key.map(|k| k.to_string()),
        energy: track
            .energy
            .filter(|e| (1..=10).contains(e))
            .map(|e| f64::from(e - 1) / 9.),
        genre: (!track.genre.trim().is_empty()).then(|| track.genre.trim().to_owned()),
    }
}

#[derive(Default)]
struct RankOptions {
    same_genre: bool,
    footer: bool,
    library: bool,
    similar: bool,
    loaded: [Option<i32>; 2],
}

fn rank(
    catalog: PlanningCatalog,
    source: i32,
    history: HashMap<i32, (u64, u32)>,
    cutoff: u64,
    preferences: HashMap<i32, bool>,
    RankOptions {
        same_genre,
        footer,
        library,
        similar,
        loaded,
    }: RankOptions,
    cancel: &Cancellation,
) -> Result<Vec<Hit>, String> {
    let mut origin = None;
    for row in catalog.rows() {
        cancel.check()?;
        if row.id == source {
            origin = Some(row);
            break;
        }
    }
    let anchor = origin.ok_or("Choose a deck with a library track.")?;
    let mut best = BTreeMap::new();
    for row in catalog.rows() {
        cancel.check()?;
        if row.id == source || !row.available || row.avoid || loaded.contains(&Some(row.id)) {
            continue;
        }
        let history = history.get(&row.id);
        if history.is_some_and(|&(last, _)| last >= cutoff) {
            continue;
        }
        let plays = history.map_or(0, |h| h.1);
        let Some((score, mut hit)) = score(anchor, row, plays, similar) else {
            continue;
        };
        if (same_genre && !hit.genre)
            || (footer
                && (hit.bpm_delta.is_none()
                    || (anchor.key.is_some() && row.key.is_some() && !hit.key)))
        {
            continue;
        }
        hit.preference = preferences.get(&row.id).copied();
        let adjusted = (score
            + match hit.preference {
                Some(true) => 6.,
                Some(false) => -6.,
                None => 0.,
            })
        .clamp(0., 100.);
        hit.score = adjusted.round() as i32;
        let key = (Reverse(adjusted.to_bits()), plays, row.id);
        if best.len() == 10
            && best
                .last_key_value()
                .is_some_and(|(worst, _)| *worst <= key)
        {
            continue;
        }
        if library && !row.path.is_file() {
            continue;
        }
        hit.title = row.name.to_owned();
        if !footer && !library {
            hit.breakdown = Some(drdjpro_ui_spike::compare_catalog_pair(
                &components(anchor),
                &components(row),
            ));
        }
        best.insert(key, hit);
        if best.len() > 10 {
            best.pop_last();
        }
    }
    Ok(best.into_values().collect())
}

impl AudioController {
    /// The library's local top ten share the planner's evidence. Only a live
    /// transition applies history, availability of both decks and DJ feedback.
    pub(in crate::controller) fn local_track_matches(
        &self,
        source: i32,
        similar: bool,
        loaded: [Option<i32>; 2],
    ) -> super::super::Task<Vec<(i32, String)>> {
        let library = self.library.borrow();
        let catalog = library.whole_planning_catalog();
        let history = if similar {
            HashMap::new()
        } else {
            library.recommendation_history()
        };
        let store = self.playlist_store();
        let cutoff =
            (chrono::Utc::now().timestamp_millis().max(0) as u64).saturating_sub(86_400_000);
        Box::new(move |cancel| {
            cancel.check()?;
            let preferences = match store {
                Ok(store) if !similar => store.preferences(source)?,
                _ => HashMap::new(),
            };
            let hits = rank(
                catalog,
                source,
                history,
                cutoff,
                preferences,
                RankOptions {
                    library: true,
                    similar,
                    loaded,
                    ..Default::default()
                },
                cancel,
            )?;
            Ok(hits
                .into_iter()
                .map(|h| {
                    let mut facts = vec![format!("{}%", h.score)];
                    if let Some(delta) = h.bpm_delta {
                        facts.push(format!("Δ {delta:.1} BPM"));
                    }
                    if let Some(delta) = h.energy_delta {
                        facts.push(format!(
                            "Δ {} {delta}/10",
                            crate::message_text::native("Energy")
                        ));
                    }
                    if h.key {
                        facts.push(crate::message_text::native("Key"));
                    }
                    if h.genre {
                        facts.push(crate::message_text::native("Genre"));
                    }
                    if let Some(vote) = h.preference {
                        facts.push(if vote { "Feedback +6" } else { "Feedback −6" }.into());
                    }
                    (h.id, format!("{} · {}", h.title, facts.join(" · ")))
                })
                .collect())
        })
    }

    pub(super) fn wire_recommendation_feedback(self: &Rc<Self>, panel: &crate::PlanningDialog<'_>) {
        panel.set_feedback_total(0);
        panel.set_feedback_accepted(0);
        panel.set_feedback_busy(false);
        let weak = Rc::downgrade(self);
        panel.on_vote_recommendation(move |source, target, accepted| {
            let Some(c) = weak.upgrade() else { return };
            let mut guard = c.set_planning.borrow_mut();
            let state = &mut *guard;
            let Some(session) = &state.session else {
                return;
            };
            let panel = session.view.planning_dialog();
            let rec = &mut state.stored_playlists.recommendations;
            let library = c.library.borrow();
            let valid = rec.feedback.is_none()
                && rec
                    .key
                    .is_some_and(|(id, rev, _, genre, generation, footer)| {
                        id == source
                            && rev == library.revision()
                            && !footer
                            && genre == (panel.get_auto_same_genre() && !panel.get_auto_play())
                            && generation == c.library_generation.get()
                    })
                && panel
                    .get_recommendations()
                    .iter()
                    .any(|row| row.source == source && row.target == target);
            if !valid {
                panel.set_recommendation_status(
                    "This match changed. Choose a current result.".into(),
                );
                return;
            }
            let (Some(a), Some(b)) = (library.track_by_id(source), library.track_by_id(target))
            else {
                return;
            };
            let vote = crate::library_store::smart_playlists::Vote {
                source,
                target,
                source_path: a.path.clone(),
                target_path: b.path.clone(),
                accepted,
            };
            match c
                .playlist_store()
                .and_then(|store| store.begin_feedback(Some(vote)))
            {
                Ok(rx) => {
                    rec.feedback = Some(rx);
                    panel.set_feedback_busy(true);
                }
                Err(error) => panel.set_recommendation_status(error.into()),
            }
        });
    }

    pub(in crate::controller::set_planning) fn poll_recommendations(&self, state: &mut State) {
        let Some(view) = self.ui.upgrade() else {
            return;
        };
        let panel = view.planning_dialog();
        let rec = &mut state.stored_playlists.recommendations;
        let footer = state.session.is_none() || !panel.get_recommendations_open();
        if !footer && !rec.totals_loaded && rec.feedback.is_none() {
            rec.totals_loaded = true;
            match self
                .playlist_store()
                .and_then(|store| store.begin_feedback(None))
            {
                Ok(rx) => {
                    rec.feedback = Some(rx);
                    panel.set_feedback_busy(true);
                }
                Err(error) => panel.set_recommendation_status(error.into()),
            }
        }
        if let Some(result) = take_reply(&mut rec.feedback) {
            panel.set_feedback_busy(false);
            match result {
                Ok((accepted, total)) => {
                    if panel.get_feedback_total() != total.min(i32::MAX as u64) as i32
                        || panel.get_feedback_accepted() != accepted.min(i32::MAX as u64) as i32
                    {
                        rec.key = None;
                    }
                    panel.set_feedback_accepted(accepted.min(i32::MAX as u64) as i32);
                    panel.set_feedback_total(total.min(i32::MAX as u64) as i32);
                }
                Err(error) => panel.set_recommendation_status(error.into()),
            }
        }
        let lib = self.library.borrow();
        if rec
            .last_poll
            .is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(150))
        {
            return;
        }
        rec.last_poll = Some(std::time::Instant::now());
        let engine = self.engine.borrow();
        let a = engine.snapshot(DeckId::A);
        let b = engine.snapshot(DeckId::B);
        let selector = if footer {
            0
        } else {
            panel.get_recommendation_source()
        };
        let source = match selector {
            1 => &a,
            2 => &b,
            _ if b.playing && !a.playing => &b,
            _ if a.playing => &a,
            _ => &b,
        };
        let automatic = selector == 0;
        if footer {
            let remaining = source
                .duration
                .saturating_sub(source.position)
                .as_secs_f64()
                / source.effective_speed.max(0.01);
            let lead = f64::from((panel.get_auto_seconds() + 15).max(60));
            if a.playing == b.playing
                || panel.get_auto_active()
                || !self.storage_ready.get()
                || remaining > lead
                || remaining <= 0.
                || source.path.is_none()
            {
                if rec.key.take().is_some() {
                    rec.lane.cancel();
                }
                if !view.get_auto_next().is_empty() {
                    view.set_auto_next(Default::default());
                }
                return;
            }
        }
        let id = if automatic && !source.playing {
            None
        } else {
            source
                .path
                .as_deref()
                .and_then(|path| lib.track_id_for_path(path))
        };
        let days = panel.get_recommendation_days().clamp(1, 365) as u16;
        let same_genre = panel.get_auto_same_genre() && !panel.get_auto_play();
        let context = (
            id.unwrap_or_default(),
            lib.revision(),
            days,
            same_genre,
            self.library_generation.get(),
            footer,
        );
        if rec.key != Some(context) {
            view.set_auto_next(Default::default());
            panel.set_recommendation_anchor(
                id.and_then(|id| lib.planning_track(id))
                    .map(|t| t.name)
                    .unwrap_or_default()
                    .into(),
            );
            rec.lane.cancel();
            rec.key = Some(context);
            panel.set_recommendations(Default::default());
            let Some(id) = id else {
                panel.set_recommendation_status("Choose a deck with a library track.".into());
                return;
            };
            let catalog = lib.whole_planning_catalog();
            let history = lib.recommendation_history();
            let cutoff = (chrono::Utc::now().timestamp_millis().max(0) as u64)
                .saturating_sub(u64::from(days) * 86_400_000);
            panel.set_recommendation_status("Finding recommendations…".into());
            let store = self.playlist_store();
            rec.lane.submit(Box::new(move |cancel| {
                cancel.check()?;
                let preferences = match store {
                    Ok(store) => store.preferences(id)?,
                    Err(_) => HashMap::new(),
                };
                rank(
                    catalog,
                    id,
                    history,
                    cutoff,
                    preferences,
                    RankOptions {
                        same_genre,
                        footer,
                        ..Default::default()
                    },
                    cancel,
                )
            }));
        }
        if let Some(result) = rec.lane.poll() {
            if footer {
                let text = match result {
                    Ok(hits) => hits.first().map_or_else(
                        || {
                            crate::message_text::native(
                                "No compatible pair. Relax filters or add more tracks.",
                            )
                        },
                        |h| format!("{} · {}%", h.title, h.score),
                    ),
                    Err(_) => String::new(),
                };
                view.set_auto_next(text.into());
                return;
            }
            match result {
                Err(error) => panel.set_recommendation_status(error.into()),
                Ok(hits) => {
                    panel.set_recommendation_status(
                        if hits.is_empty() {
                            "No compatible pair. Relax filters or add more tracks."
                        } else {
                            ""
                        }
                        .into(),
                    );
                    let rows = hits
                        .into_iter()
                        .map(|h| {
                            let evidence = crate::message_text::detail(|tr| {
                                let mut parts = Vec::new();
                                if let Some(accepted) = h.preference {
                                    parts.push(
                                        if accepted {
                                            "Feedback +6"
                                        } else {
                                            "Feedback −6"
                                        }
                                        .to_owned(),
                                    );
                                }
                                if let Some(delta) = h.bpm_delta {
                                    parts.push(format!("Δ {delta:.1} BPM"));
                                }
                                if let Some(delta) = h.energy_delta {
                                    parts.push(format!("Δ {} {delta}/10", tr("Energy")));
                                }
                                if let Some(rating) = h.rating {
                                    parts.push(format!(
                                        "{} {:.1}/5",
                                        tr("Rating"),
                                        f32::from(rating) / 20.
                                    ));
                                }
                                parts.join(" · ")
                            });
                            let breakdown = h
                                .breakdown
                                .as_ref()
                                .map(transitions::mix_message)
                                .unwrap_or_default();
                            PlaylistRecommendation {
                                breakdown,
                                source: context.0,
                                target: h.id,
                                title: h.title.into(),
                                evidence,
                                score: h.score,
                                key_match: h.key,
                                bpm_match: h.bpm,
                                energy_match: h.energy,
                                genre_match: h.genre,
                                plays: h.plays.min(i32::MAX as u32) as i32,
                            }
                        })
                        .collect::<Vec<_>>();
                    panel.set_recommendations(ModelRc::new(VecModel::from(rows)));
                }
            }
        }
    }
}
