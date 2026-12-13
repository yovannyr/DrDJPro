use super::*;
use crate::library_store::smart_playlists::history::{Evidence, History};
use drdjpro_ui_spike::analysis::keys::{CamelotKey, HarmonieWheel};
use drdjpro_ui_spike::preparation::smart_playlist::TransitionTrack;

fn audio<'a>(library: &'a crate::library::Library, entry: &'a Entry) -> TransitionTrack<'a> {
    let legacy = track_details::legacy_track(library, entry);
    TransitionTrack {
        bpm: entry.bpm,
        energy: entry.energy,
        key: entry
            .key
            .as_deref()
            .and_then(CamelotKey::parse)
            .or_else(|| legacy.and_then(|t| t.effective_key())),
        genre: entry
            .details
            .as_ref()
            .map(|d| d.genre.as_str())
            .or_else(|| legacy.map(|t| t.metadata.genre.as_str()))
            .unwrap_or(""),
    }
}

fn live(library: &crate::library::Library, entry: &Entry) -> bool {
    entry.live_track_id == Some(entry.track_id)
        && library
            .track_by_id(entry.track_id)
            .is_some_and(|track| track.available && track.path == entry.path)
}

pub(super) fn with_history(
    library: &crate::library::Library,
    entries: &[Entry],
    history: &History,
) -> ModelRc<crate::PlaylistTransitionView> {
    let wheel = HarmonieWheel::new();
    let rows = entries
        .windows(2)
        .enumerate()
        .map(|(index, pair)| {
            let past = history
                .lookup(pair[0].track_id, pair[1].track_id)
                .filter(|_| live(library, &pair[0]) && live(library, &pair[1]));
            let mut row = transition_row(
                index,
                audio(library, &pair[0]),
                audio(library, &pair[1]),
                &wheel,
                past,
            );
            let a = ordering::features(library, &pair[0]);
            let b = ordering::features(library, &pair[1]);
            let score = drdjpro_ui_spike::compare_catalog_pair(&a, &b);
            row.duration_seconds = pair[0]
                .duration_ms
                .map_or(-1, |ms| (ms / 1000).min(i32::MAX as u64) as i32);
            row.incoming_seconds = pair[1]
                .duration_ms
                .map_or(-1, |ms| (ms / 1000).min(i32::MAX as u64) as i32);
            row.same_genre = a.genre.is_some() && a.genre == b.genre;
            row.mix_score = score.overall.map_or(-1, |s| (s * 100.).round() as i32);
            row.tempo_blocked = score.exceeds_tempo_limit;
            row.mix_message = mix_message(&score);
            row
        })
        .collect::<Vec<_>>();
    ModelRc::new(VecModel::from(rows))
}

fn transition_row(
    index: usize,
    a: TransitionTrack<'_>,
    b: TransitionTrack<'_>,
    wheel: &HarmonieWheel,
    past: Option<Evidence>,
) -> crate::PlaylistTransitionView {
    let predicted = a.predict_next(&b, wheel);
    // Keep the musical features dominant even for a frequently played pair.
    // A previous mix alone cannot fill gaps in the current analysis.
    let score = predicted.as_ref().map_or(-1, |p| {
        let base = f64::from(p.overall_score);
        let combined = past.map_or(base, |history| {
            let n = f64::from(history.count);
            let weight = (n / (n + 5.)).min(0.30);
            base + (history.mean - base) * weight
        });
        combined.round().clamp(0., 100.) as i32
    });
    let position = format!("{} → {}", index + 1, index + 2);
    let message = crate::message_text::detail(|tr| {
        let Some(p) = &predicted else {
            let mut missing = Vec::new();
            if a.key.is_none() || b.key.is_none() {
                missing.push(tr("Key"));
            }
            if [a.energy, b.energy]
                .iter()
                .any(|e| e.is_none_or(|v| !(0.0..=1.0).contains(&v)))
            {
                missing.push(tr("Energy"));
            }
            if [a.bpm, b.bpm].iter().any(|v| !v.is_finite() || *v <= 0.0) {
                missing.push("BPM".into());
            }
            return format!(
                "{position} · {} · {} {}",
                tr("Transition unknown"),
                tr("Missing"),
                missing.join(", ")
            );
        };
        let label = match score {
            70.. => tr("Smooth transition"),
            40.. => tr("Weak transition · caution"),
            _ => tr("Weak transition · difficult"),
        };
        let genre = p
            .genre_score
            .map_or_else(|| tr("Unknown"), |g| format!("{:.0}%", g * 100.0));
        let history = past.map_or_else(String::new, |past| {
            format!(
                " · {} {} (Ø {:.0}/100)",
                tr("Past transitions"),
                past.count,
                past.mean
            )
        });
        format!("{position} · {label} · {score}/100{history} · Δ {:.1} BPM · {} {:.0}% · Δ {} {:.2} · {} {genre}",
                p.bpm_delta, tr("Key"), p.key_transition.score() * 100.0, tr("Energy"), p.energy_delta, tr("Genre"))
    });
    crate::PlaylistTransitionView {
        message,
        score,
        ..Default::default()
    }
}

pub(super) fn mix_message(p: &drdjpro_ui_spike::PairComparison) -> crate::LocalizedDetail {
    crate::message_text::detail(|tr| {
        let percent = |value: Option<f64>| {
            value.map_or_else(|| tr("Unknown"), |v| format!("{:.0}%", v * 100.))
        };
        let mut parts = vec![
            format!("BPM {}", percent(p.bpm)),
            format!("{} {}", tr("Key"), percent(p.key)),
            format!("{} {}", tr("Energy"), percent(p.energy)),
            format!("{} {}", tr("Genre"), percent(p.genre)),
        ];
        if p.exceeds_tempo_limit {
            parts.push(tr("Tempo difference exceeds 10 BPM."));
        } else if p.bpm.is_some_and(|s| s < 0.7) {
            parts.push(tr("Tempo difference above 6 BPM."));
        }
        if p.key.is_some_and(|s| s < 0.8) {
            parts.push(tr("Check key compatibility."));
        }
        if p.energy.is_some_and(|s| s < 0.6) {
            parts.push(tr("Large energy change."));
        }
        if p.genre.is_some_and(|s| s < 0.7) {
            parts.push(tr("Different genres."));
        }
        if parts.len() == 4
            && p.overall.is_some_and(|v| v >= 0.9)
            && [p.bpm, p.key, p.energy, p.genre]
                .iter()
                .all(Option::is_some)
        {
            parts.insert(0, tr("Excellent match"));
        }
        parts.join(" · ")
    })
}
