use super::*;
use crate::library_store::phrase_guide::GuideData;
use analysis::Phrase;
use drdjpro_ui_spike::analysis::keys::HarmonicRating;

const LIMIT: usize = 20;

#[derive(Default)]
pub(super) struct Ranked {
    pub hits: Vec<Suggestion>,
    pub energy_gap: bool,
}

#[derive(Clone, Copy)]
pub(super) struct Suggestion {
    pub a: Phrase,
    pub b: Phrase,
    pub score: f32,
    pub energy: f32,
    pub key: Option<f32>,
    pub alignment: f32,
    pub energy_delta: f32,
    pub smoothness: f32,
    pub description: &'static str,
}
pub(super) fn pair(a: Phrase, b: Phrase) -> String {
    format!("{:?}/{:?}", a.kind, b.kind)
}

#[derive(Clone, Copy)]
struct Edge {
    adjacent: f32,
    average: f32,
    slope: f32,
}

// The jump lands on the two starts. The outgoing sound immediately before
// that boundary can differ substantially from the next phrase's average.
fn edge(map: &Map, phrase: Phrase, outgoing: bool) -> Edge {
    let start = (phrase.bar.saturating_sub(1) as usize).min(map.energies.len());
    let bars = if outgoing {
        &map.energies[start.saturating_sub(4)..start]
    } else {
        &map.energies[start..(start + phrase.bars.min(4) as usize).min(map.energies.len())]
    };
    let (Some(&first), Some(&last)) = (bars.first(), bars.last()) else {
        return Edge {
            adjacent: phrase.energy,
            average: phrase.energy,
            slope: 0.,
        };
    };
    Edge {
        adjacent: if outgoing { last } else { first },
        average: bars.iter().sum::<f32>() / bars.len() as f32,
        slope: (last - first) / (bars.len() - 1).max(1) as f32,
    }
}

fn flow(out: Edge, incoming: Edge) -> (f32, f32, f32) {
    let jump = incoming.adjacent - out.adjacent;
    let level = incoming.average - out.average;
    let trend = (out.slope - incoming.slope).abs() * 0.5;
    let gap = 0.6 * jump.abs() + 0.4 * level.abs();
    let smoothness = 1. - (0.5 * jump.abs() + 0.3 * level.abs() + 0.2 * trend);
    (gap, 0.6 * jump + 0.4 * level, smoothness.clamp(0., 1.))
}

fn describe(a: Phrase, b: Phrase, delta: f32, smoothness: f32) -> &'static str {
    use PhraseType::*;
    if matches!((a.kind, b.kind), (Buildup, Drop | Chorus)) {
        "Build into the drop"
    } else if b.kind == Break && delta < 0. {
        "Ease into the breakdown"
    } else if delta < -0.2 || a.kind == Outro {
        "Fade the outgoing phrase"
    } else if smoothness >= 0.8 && a.bars.min(b.bars) >= 4 {
        "Blend over four bars"
    } else {
        "Cut on the downbeat"
    }
}

pub(super) fn rank(
    source: &Deck,
    target: &Deck,
    apos: u64,
    bpos: u64,
    data: &GuideData,
    playback: (f64, f64),
) -> Ranked {
    let (Some(am), Some(bm)) = (&source.map, &target.map) else {
        return Ranked::default();
    };
    let o = data.options;
    let (reference_rate, matched_rate) = playback;
    if !o.phrase
        || ![reference_rate, matched_rate]
            .iter()
            .all(|v| v.is_finite() && *v > 0.)
    {
        return Ranked::default();
    }
    let key = source
        .key
        .or(am.detected_key)
        .zip(target.key.or(bm.detected_key))
        .and_then(|(a, b)| a.relationship_to(b))
        .map(|r| match r.rating {
            HarmonicRating::Perfect => 1.,
            HarmonicRating::Good => 0.75,
            HarmonicRating::Fair => 0.45,
            HarmonicRating::Poor => 0.15,
        });
    let floor = |v: u8| 1. - f32::from(v) / 100.;
    if o.key && key.is_none_or(|k| k < floor(o.key_tol)) {
        return Ranked::default();
    }
    let mut ranked = Ranked {
        hits: Vec::with_capacity(LIMIT + 1),
        energy_gap: false,
    };
    let remaining_ms = bm.duration.saturating_sub(bpos) as f64 / matched_rate;
    for &a in &am.phrases {
        let wait_ms = a.start.saturating_sub(apos) as f64 / reference_rate;
        // Allow one 250 ms redraw interval, the renderer lead and the jump fade.
        if wait_ms < 350. || wait_ms + 15. >= remaining_ms {
            continue;
        }
        let follower_at_jump = bpos as f64 + wait_ms * matched_rate;
        let out = edge(am, a, true);
        for &b in &bm.phrases {
            if bm.duration.saturating_sub(b.start) as f64 / matched_rate < 15. {
                continue;
            }
            let (gap, energy_delta, smoothness) = flow(out, edge(bm, b, false));
            let energy = 1. - (a.energy - b.energy).abs().max(gap);
            if o.energy && energy < floor(o.energy_tol) {
                ranked.energy_gap |= energy < 0.6;
                continue;
            }
            let kind = match (a.kind, b.kind) {
                (PhraseType::Custom, _) | (_, PhraseType::Custom) => 0.35,
                (PhraseType::Intro, PhraseType::Outro) | (PhraseType::Outro, PhraseType::Intro) => {
                    0.95
                }
                _ => a.kind.is_compatible_with(b.kind).score(),
            };
            let length = a.bars.min(b.bars) as f32 / a.bars.max(b.bars) as f32;
            let evidence = (a.confidence + b.confidence) * 0.5;
            // Both starts are projected onto measured or user-confirmed downbeats.
            let mut alignment = 0.45 * kind + 0.20 * length + 0.20 * evidence + 0.15;
            if o.energy {
                alignment = 0.85 * alignment + 0.15 * smoothness;
            }
            if !data.outcomes.is_empty() {
                if let Some(&(yes, n)) = data.outcomes.get(&pair(a, b)).filter(|(_, n)| *n > 0) {
                    // Shrink small samples toward the musical estimate.
                    alignment = (alignment * 8. + yes as f32) / (8. + n as f32);
                }
            }
            if alignment < floor(o.phrase_tol) {
                continue;
            }
            let jump_ms = (b.start as f64 - follower_at_jump).abs() / matched_rate;
            let near = 1. / (1. + (wait_ms + jump_ms * 0.25) as f32 / 30_000.);
            let mut sum = 0.50 * alignment + 0.15 * near;
            let mut weight = 0.65;
            if o.key {
                sum += 0.20 * key.unwrap_or_default();
                weight += 0.20;
            }
            if o.energy {
                sum += 0.15 * energy;
                weight += 0.15;
            }
            let score = sum / weight;
            if score < floor(o.global) {
                continue;
            }
            let row = Suggestion {
                a,
                b,
                score,
                energy,
                key,
                alignment,
                energy_delta,
                smoothness,
                description: describe(a, b, energy_delta, smoothness),
            };
            let pos = ranked.hits.partition_point(|p: &Suggestion| {
                p.score > score
                    || (p.score == score && (p.a.start, p.b.start) <= (a.start, b.start))
            });
            if pos < LIMIT {
                ranked.hits.insert(pos, row);
                ranked.hits.truncate(LIMIT);
            }
        }
    }
    ranked
}
