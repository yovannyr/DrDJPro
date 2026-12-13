use super::*;
use drdjpro_ui_spike::preparation::smart_playlist::{BpmProfile, EnergyProfile};

fn measured_flow(entries: &[Entry]) -> &'static str {
    if entries.len() < 3 {
        return "Unknown";
    }
    let mut previous: Option<f32> = None;
    let mut direction = std::cmp::Ordering::Equal;
    let mut turns = 0;
    for entry in entries {
        let Some(value) = entry.energy.filter(|v| (0.0..=1.0).contains(v)) else {
            return "Unknown";
        };
        if let Some(last) = previous {
            if value != last {
                let next = value.total_cmp(&last);
                if direction != std::cmp::Ordering::Equal && direction != next {
                    turns += 1;
                }
                direction = next;
            }
        }
        previous = Some(value);
    }
    let levels = || entries.iter().map(|e| e.energy);
    if RequestedEnergyFlow::Plateau.accepts(levels()) {
        "Plateau"
    } else if turns == 0 {
        if direction.is_gt() {
            "Buildup"
        } else {
            "Cooldown"
        }
    } else if turns >= 2 && RequestedEnergyFlow::Wave.accepts(levels()) {
        "Wave"
    } else {
        "Variable"
    }
}

#[derive(Default)]
struct Ratings {
    measured: usize,
    sum: i32,
    weak: usize,
    worst: Option<(usize, i32)>,
}

impl Ratings {
    fn from_scores(scores: impl Iterator<Item = i32>) -> Self {
        let mut ratings = Self::default();
        for (i, score) in scores.enumerate() {
            if !(0..=100).contains(&score) {
                continue;
            }
            ratings.measured += 1;
            ratings.sum += score;
            if score < 70 {
                ratings.weak += 1;
                if ratings.worst.is_none_or(|(_, worst)| score < worst) {
                    ratings.worst = Some((i + 1, score));
                }
            }
        }
        ratings
    }
}

// Saved lists already show the tempo and energy profiles in their description.
pub(super) fn preview_analysis(
    library: &crate::library::Library,
    entries: &[Entry],
    transitions: &ModelRc<crate::PlaylistTransitionView>,
) -> crate::LocalizedDetail {
    describe(library, entries, transitions, true)
}

pub(super) fn analysis(
    library: &crate::library::Library,
    entries: &[Entry],
    transitions: &ModelRc<crate::PlaylistTransitionView>,
) -> crate::LocalizedDetail {
    describe(library, entries, transitions, false)
}

fn describe(
    library: &crate::library::Library,
    entries: &[Entry],
    transitions: &ModelRc<crate::PlaylistTransitionView>,
    preview: bool,
) -> crate::LocalizedDetail {
    let ratings = Ratings::from_scores(transitions.iter().map(|t| t.score));
    let mut genres = BTreeMap::new();
    for e in entries {
        let genre = e
            .details
            .as_ref()
            .map(|d| d.genre.as_str())
            .or_else(|| legacy_track(library, e).map(|t| t.metadata.genre.as_str()))
            .unwrap_or("")
            .trim();
        if !genre.is_empty() {
            *genres.entry(genre.to_lowercase()).or_insert(0_u32) += 1;
        }
    }
    let flow = measured_flow(entries);
    let profiles = preview.then(|| {
        let tempo = BpmProfile::from_bpms(entries.iter().map(|e| e.bpm));
        let energy = EnergyProfile::from_energies(entries.iter().map(|e| e.energy));
        let tagged = genres.values().sum::<u32>();
        let diversity = (tagged >= 2).then(|| {
            let same = genres.values().map(|&n| n * (n - 1)).sum::<u32>();
            100.0 * (1.0 - f64::from(same) / f64::from(tagged * (tagged - 1)))
        });
        (tempo, energy, tagged, diversity)
    });
    crate::message_text::detail(|tr| {
        use std::fmt::Write;
        let measured = ratings.measured;
        let total = entries.len().saturating_sub(1);
        let mut result = if measured == 0 {
            format!(
                "{} {} (0/{total})",
                tr("Mean transition quality"),
                tr("Unknown")
            )
        } else {
            let smooth = measured - ratings.weak;
            format!(
                "{} {:.0}/100 ({measured}/{total}) · {} {:.0}% ({smooth}/{measured} ≥70) · {} {}",
                tr("Mean transition quality"),
                f64::from(ratings.sum) / measured as f64,
                tr("Set suitability"),
                100.0 * smooth as f64 / measured as f64,
                tr("Weak transitions"),
                ratings.weak
            )
        };
        if let Some((from, score)) = ratings.worst {
            let _ = write!(
                result,
                " · {} {from} → {} ({score}/100)",
                tr("Weakest transition"),
                from + 1
            );
        }
        if let Some((tempo, energy, tagged, diversity)) = profiles {
            result.push('\n');
            if let Some(p) = tempo {
                let _ = write!(
                    result,
                    "Ø {:.1} BPM · {:.1}–{:.1} BPM · {} {:.2} BPM²",
                    p.mean,
                    p.min,
                    p.max,
                    tr("Variance"),
                    p.variance
                );
            } else {
                result.push_str(&tr("Tempo unavailable"));
            }
            if let Some(p) = energy {
                let level = |e: f32| 1.0 + e * 9.0;
                let _ = write!(
                    result,
                    " · {} {:.0}–{:.0}/10 · Ø {:.1}/10 ({}/{})",
                    tr("Energy"),
                    level(p.min),
                    level(p.max),
                    level(p.mean),
                    p.measured,
                    entries.len()
                );
            } else {
                let _ = write!(result, " · {}", tr("Energy unavailable"));
            }
            let _ = write!(
                result,
                " · {} {} ({tagged}/{})",
                tr("Genre diversity"),
                diversity.map_or_else(|| tr("Unknown"), |pct| format!("{pct:.0}%")),
                entries.len()
            );
        }
        let distribution = if genres.is_empty() {
            tr("Unknown")
        } else {
            genres
                .iter()
                .map(|(genre, count)| format!("{genre} ({count})"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let _ = write!(
            result,
            "\n{} {} · {} {distribution}",
            tr("Measured energy flow"),
            tr(flow),
            tr("Genre distribution")
        );
        result
    })
}

pub(super) fn legacy_track<'a>(
    library: &'a crate::library::Library,
    entry: &Entry,
) -> Option<&'a crate::library::Track> {
    if entry.details.is_some() {
        return None;
    }
    entry
        .live_track_id
        .filter(|&id| id == entry.track_id)
        .and_then(|id| library.track_by_id(id))
        .filter(|track| track.path == entry.path)
}

pub(super) fn rows(
    library: &crate::library::Library,
    entries: &[Entry],
) -> ModelRc<crate::LocalizedDetail> {
    let rows = entries
        .iter()
        .map(|entry| {
            let legacy = legacy_track(library, entry);
            let (artist, genre, rating) = if let Some(details) = &entry.details {
                (
                    details.artist.as_str(),
                    details.genre.as_str(),
                    details.rating_percent,
                )
            } else if let Some(track) = legacy {
                (
                    track.metadata.artist.as_str(),
                    track.metadata.genre.as_str(),
                    track.metadata.rating_percent,
                )
            } else {
                ("", "", None)
            };
            let key = entry.key.clone().or_else(|| {
                legacy
                    .and_then(|t| t.effective_key())
                    .map(|k| k.to_string())
            });
            let moods = entry
                .details
                .as_ref()
                .and_then(|details| details.moods.as_deref())
                .or_else(|| legacy.map(|track| track.metadata.moods.as_str()))
                .filter(|s| !s.trim().is_empty());
            crate::message_text::detail(|tr| {
                let unknown = tr("Unknown");
                let rating = rating.map_or_else(
                    || unknown.clone(),
                    |value| format!("{:.2} ★/5", f32::from(value) / 20.0),
                );
                let mut text = format!(
                    "{} {} · {:.1} BPM · {} {} · {} {} · {} {}",
                    tr("Artist"),
                    if artist.is_empty() { &unknown } else { artist },
                    entry.bpm,
                    tr("Key"),
                    key.as_deref().unwrap_or(&unknown),
                    tr("Genre"),
                    if genre.is_empty() { &unknown } else { genre },
                    tr("Rating"),
                    rating
                );
                let energy = entry
                    .energy
                    .filter(|e| (0.0..=1.0).contains(e))
                    .map(|value| {
                        tr(if value < 1. / 3. {
                            "Low"
                        } else if value < 2. / 3. {
                            "Medium"
                        } else {
                            "High"
                        })
                    })
                    .unwrap_or_else(|| unknown.clone());
                text.push_str(&format!(" · {} {energy}", tr("Energy")));
                if let Some(tags) = moods {
                    use std::fmt::Write;
                    let _ = write!(text, " · {} {}", tr("Moods"), tags);
                }
                text
            })
        })
        .collect::<Vec<_>>();
    ModelRc::new(VecModel::from(rows))
}
