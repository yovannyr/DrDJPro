use super::*;
use crate::library_store::phrase_guide::GuideData;
use analysis::{BarEnergy, Phrase};
use drdjpro_ui_spike::analysis::keys::HarmonicRating;

const LIMIT: usize = 20;
const ENERGY_WARNING_PERCENT: u8 = 40;

#[derive(Default)]
pub(super) struct Ranked {
    pub hits: Vec<Suggestion>,
    pub energy_gap: bool,
    pub rejected: [usize; 5],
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
    pub energy_warning: bool,
    pub levels: Option<(f32, f32)>,
    pub keys: [Option<measurements::Tonality>; 2],
    pub smoothness: f32,
    pub description: &'static str,
}
pub(super) fn pair(a: Phrase, b: Phrase) -> String {
    format!("{:?}/{:?}", a.kind, b.kind)
}

#[derive(Clone, Copy)]
struct Edge {
    adjacent: Option<BarEnergy>,
    average: f32,
    slope: f32,
}

// The jump lands on the two starts. The outgoing sound immediately before
// that boundary can differ substantially from the next phrase's average.
fn edge(map: &Map, phrase: Phrase, outgoing: bool) -> Edge {
    let start = phrase.bar.saturating_sub(1) as usize;
    let bars = if phrase.bar == 0 || start > map.energies.len() {
        &[][..]
    } else if outgoing {
        &map.energies[start.saturating_sub(4)..start]
    } else {
        &map.energies[start..(start + phrase.bars.min(4) as usize).min(map.energies.len())]
    };
    let (Some(&first), Some(&last)) = (bars.first(), bars.last()) else {
        return Edge {
            adjacent: None,
            average: phrase.energy,
            slope: 0.,
        };
    };
    Edge {
        adjacent: Some(if outgoing { last } else { first }),
        average: bars.iter().map(|bar| bar.level()).sum::<f32>() / bars.len() as f32,
        slope: (last.level() - first.level()) / (bars.len() - 1).max(1) as f32,
    }
}

fn flow(out: Edge, incoming: Edge) -> (f32, f32, f32) {
    let jump = incoming.adjacent.map_or(incoming.average, BarEnergy::level)
        - out.adjacent.map_or(out.average, BarEnergy::level);
    let level = incoming.average - out.average;
    let trend = (out.slope - incoming.slope).abs() * 0.5;
    // Floating point is only for scoring and display. Thresholds use the peak totals.
    let gap = jump.abs();
    let smoothness = 1. - (0.5 * jump.abs() + 0.3 * level.abs() + 0.2 * trend);
    (gap, jump, smoothness.clamp(0., 1.))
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

fn candidates<'a>(deck: &'a Deck, map: &'a Map) -> std::borrow::Cow<'a, [Phrase]> {
    if !deck.structure.section_view {
        return std::borrow::Cow::Borrowed(&map.phrases);
    }
    let input = deck
        .structure
        .list
        .iter()
        .filter(|s| s.bars != 0 && s.kind != "Trim")
        .filter_map(|s| {
            if map.grid.bar_start_ms(s.bar) != Some(s.start) {
                return None;
            }
            let kind = match s.kind.as_str() {
                "Intro" => PhraseType::Intro,
                "Outro" => PhraseType::Outro,
                "Break" | "Breakdown" => PhraseType::Break,
                "Buildup" | "PreChorus" => PhraseType::Buildup,
                "Verse" => PhraseType::Verse,
                "Chorus" | "PostChorus" => PhraseType::Chorus,
                "Drop" => PhraseType::Drop,
                "Bridge" => PhraseType::Bridge,
                _ => PhraseType::Custom,
            };
            let evidence = map.at(s.start).map(|(_, p)| p);
            Some(Phrase {
                kind,
                bar: s.bar,
                bars: s.bars,
                start: s.start,
                end: s.end,
                confidence: evidence.map_or(0., |p| p.confidence),
                energy: evidence.map_or(0., |p| p.energy),
            })
        })
        .collect();
    std::borrow::Cow::Owned(input)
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
    let floor = |v: u8| 1. - f32::from(v) / 100.;
    let mut ranked = Ranked {
        hits: Vec::with_capacity(LIMIT + 1),
        ..Default::default()
    };
    let from = candidates(source, am);
    let to = candidates(target, bm);
    let remaining_ms = bm.duration.saturating_sub(bpos) as f64 / matched_rate;
    for &a in from.iter() {
        let wait_ms = a.start.saturating_sub(apos) as f64 / reference_rate;
        // Allow one 250 ms redraw interval, the renderer lead and the jump fade.
        if wait_ms < 350. || wait_ms + 15. >= remaining_ms {
            continue;
        }
        let follower_at_jump = bpos as f64 + wait_ms * matched_rate;
        let out = edge(am, a, true);
        let outgoing = measurements::key_at(source, a.start.saturating_sub(1), reference_rate);
        for &b in to.iter() {
            if bm.duration.saturating_sub(b.start) as f64 / matched_rate < 15. {
                continue;
            }
            let incoming = measurements::key_at(target, b.start, matched_rate);
            let key = outgoing
                .zip(incoming)
                .and_then(|(left, right)| left.key.relationship_to(right.key))
                .map(|r| match r.rating {
                    HarmonicRating::Perfect => 1.,
                    HarmonicRating::Good => 0.75,
                    HarmonicRating::Fair => 0.45,
                    HarmonicRating::Poor => 0.15,
                });
            if o.key && key.is_none_or(|k| k < floor(o.key_tol)) {
                ranked.rejected[0] += 1;
                continue;
            }
            let entry = edge(bm, b, false);
            let levels = out.adjacent.zip(entry.adjacent);
            let energy_warning = o.energy
                && levels.is_some_and(|(a, b)| a.gap_cmp(b, ENERGY_WARNING_PERCENT).is_ge());
            if o.energy && levels.is_none_or(|(a, b)| a.gap_cmp(b, o.energy_tol).is_gt()) {
                ranked.energy_gap |= energy_warning;
                ranked.rejected[if levels.is_some() { 1 } else { 2 }] += 1;
                continue;
            }
            let (gap, energy_delta, smoothness) = flow(out, entry);
            let energy = 1. - gap;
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
                ranked.rejected[3] += 1;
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
                ranked.rejected[4] += 1;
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
                energy_warning,
                levels: levels.map(|(a, b)| (a.level(), b.level())),
                keys: [outgoing, incoming],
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

#[cfg(test)]
mod tests {
    use super::*;

    // At 120 BPM one bar has 40 peak bins. One peak unit changes its
    // normalized energy by 1/10200, far below the displayed precision.
    fn deck(total: usize, bins: usize, outgoing: bool) -> Deck {
        let bar: Vec<_> = (0..bins)
            .map(|i| (total / bins + usize::from(i < total % bins)) as u8)
            .collect();
        let mut map = analysis::analyze(
            Input {
                grid: BeatGrid::new(120., Duration::ZERO).unwrap(),
                duration: 16_000,
                measured: 16_000,
                peaks: bar.repeat(8),
                boundaries: vec![8_000],
            },
            &Default::default(),
        )
        .unwrap();
        // Isolate one exit and one entry so the aggregate warning is unambiguous.
        map.phrases.retain(|p| (p.start == 8_000) == outgoing);
        assert_eq!(map.phrases.len(), 1);
        Deck {
            map: Some(map),
            ..Default::default()
        }
    }

    #[test]
    fn energy_tolerance_includes_equality_and_warning_starts_at_forty() {
        let mut data = GuideData::default();
        data.options.key = false;
        data.options.global = 100;
        data.options.phrase_tol = 100;
        for (from, to) in [(40, 70), (40, 10), (40, 80), (20, 60), (50, 10)] {
            let gap = usize::abs_diff(from, to) as u8;
            data.options.energy_tol = gap;
            for step in [-1, 0, 1] {
                let a = deck(from * 102, 40, true);
                let b = deck((to * 102).checked_add_signed(step).unwrap(), 40, false);
                let result = rank(&a, &b, 0, 0, &data, (1., 1.));
                let above = (to > from && step > 0) || (to < from && step < 0);
                assert_eq!(
                    result.hits.len(),
                    usize::from(!above),
                    "{from} → {to} {step}"
                );
                assert_eq!(result.energy_gap, above && gap == 40);
                if let Some(hit) = result.hits.first() {
                    assert_eq!(hit.energy_warning, gap == 40 && step == 0);
                }
            }
        }
    }

    #[test]
    fn energy_warning_uses_the_same_gap_for_unequal_bar_lengths_and_filter_toggle() {
        let a = deck(20 * 102, 40, true);
        let b = deck(60 * 51, 20, false);
        let mut data = GuideData::default();
        data.options.key = false;
        data.options.global = 100;
        data.options.phrase_tol = 100;
        for (enabled, tolerance, kept, warning) in [
            (false, 0, true, false),
            (true, 39, false, true),
            (true, 40, true, true),
            (true, 100, true, true),
            (false, 40, true, false),
        ] {
            data.options.energy = enabled;
            data.options.energy_tol = tolerance;
            let result = rank(&a, &b, 0, 0, &data, (1., 1.));
            assert_eq!(result.hits.len(), usize::from(kept));
            assert_eq!(result.energy_gap, !kept && warning);
            if let Some(hit) = result.hits.first() {
                assert_eq!(hit.energy_warning, warning);
            }
        }
    }
}
