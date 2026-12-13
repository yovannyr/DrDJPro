use crate::harmonie_wheel::{CamelotKey, HarmonicRating};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet, VecDeque},
};

/// Allocate real group capacities round-robin, favoring well-represented genres on ties.
pub fn genre_quotas(counts: &BTreeMap<String, usize>, limit: usize) -> BTreeMap<String, usize> {
    let mut groups: Vec<_> = counts.iter().filter(|(_, count)| **count > 0).collect();
    groups.sort_unstable_by(|(a, ac), (b, bc)| bc.cmp(ac).then(a.cmp(b)));
    groups.truncate(limit);
    let mut active: VecDeque<_> = groups
        .into_iter()
        .map(|(name, &count)| (name, count))
        .collect();
    let mut quotas = BTreeMap::new();
    for _ in 0..limit {
        let Some((name, left)) = active.pop_front() else {
            break;
        };
        *quotas.entry(name.clone()).or_default() += 1;
        if left > 1 {
            active.push_back((name, left - 1));
        }
    }
    quotas
}

#[derive(Clone, Copy)]
pub(super) struct TaggedTrack<'a> {
    pub id: &'a str,
    pub genre: &'a str,
    pub moods: &'a [String],
    pub bpm: f64,
    pub key: Option<CamelotKey>,
    pub energy: Option<f32>,
}

fn boundary(a: TaggedTrack<'_>, b: TaggedTrack<'_>) -> (u64, Reverse<u8>) {
    let tempo_change = (a.bpm - b.bpm).abs() / a.bpm.min(b.bpm);
    let mut cost = 0.5 * (tempo_change / 0.20).min(1.0);
    let mut weight = 0.5;
    let mut evidence = 1;
    if let Some(relation) = a.key.zip(b.key).and_then(|(a, b)| a.relationship_to(b)) {
        cost += 0.3
            * match relation.rating {
                HarmonicRating::Perfect => 0.,
                HarmonicRating::Good => 1. / 3.,
                HarmonicRating::Fair => 2. / 3.,
                HarmonicRating::Poor => 1.,
            };
        weight += 0.3;
        evidence += 1;
    }
    if let Some((a, b)) = a
        .energy
        .zip(b.energy)
        .filter(|(a, b)| (0.0..=1.0).contains(a) && (0.0..=1.0).contains(b))
    {
        cost += 0.2 * f64::from((a - b).abs());
        weight += 0.2;
        evidence += 1;
    }
    ((cost / weight).to_bits(), Reverse(evidence))
}

/// Choose candidates in input rank order, then orient and join contiguous genre blocks.
pub(super) fn sequence<'a>(
    tracks: Vec<TaggedTrack<'a>>,
    limit: usize,
    by_mood: bool,
) -> Vec<&'a str> {
    let mut groups: BTreeMap<String, Vec<TaggedTrack<'a>>> = BTreeMap::new();
    for track in tracks {
        let genre = if by_mood {
            mood_signature(track.moods)
        } else {
            track.genre.trim().to_lowercase()
        };
        if !genre.is_empty() {
            groups.entry(genre).or_default().push(track);
        }
    }
    let counts = groups
        .iter()
        .map(|(name, rows)| (name.clone(), rows.len()))
        .collect();
    let quotas = genre_quotas(&counts, limit);
    let labels: Vec<Vec<_>> = if by_mood {
        quotas
            .keys()
            .map(|name| name.split(';').collect())
            .collect()
    } else {
        Vec::new()
    };
    let mut blocks: Vec<_> = groups
        .into_iter()
        .filter_map(|(name, mut rows)| {
            let quota = *quotas.get(&name)?;
            rows.truncate(quota);
            rows.sort_unstable_by(|a, b| a.bpm.total_cmp(&b.bpm).then(a.id.cmp(b.id)));
            Some(rows)
        })
        .collect();
    let Some(first) = (0..blocks.len()).min_by_key(|&i| (Reverse(blocks[i].len()), i)) else {
        return Vec::new();
    };
    let mut ends = BTreeSet::new();
    let mut mood_ends: BTreeMap<&str, BTreeSet<_>> = BTreeMap::new();
    for (i, rows) in blocks.iter().enumerate() {
        for endpoint in [
            (rows[0].bpm.to_bits(), i, false),
            (rows[rows.len() - 1].bpm.to_bits(), i, true),
        ] {
            ends.insert(endpoint);
            if by_mood {
                for &label in &labels[i] {
                    mood_ends.entry(label).or_default().insert(endpoint);
                }
            }
        }
    }
    let mut next = Some((first, false));
    let mut order = Vec::new();
    while let Some((i, reverse)) = next.take() {
        let mut rows = std::mem::take(&mut blocks[i]);
        for endpoint in [
            (rows[0].bpm.to_bits(), i, false),
            (rows[rows.len() - 1].bpm.to_bits(), i, true),
        ] {
            ends.remove(&endpoint);
            if by_mood {
                for &label in &labels[i] {
                    if let Some(set) = mood_ends.get_mut(label) {
                        set.remove(&endpoint);
                    }
                }
            }
        }
        if reverse {
            rows.reverse();
        }
        let tail = rows[rows.len() - 1];
        order.extend(rows.into_iter().map(|t| t.id));
        // Compare all ends at desktop sizes; bound the work for large programmatic limits.
        let pivot = (tail.bpm.to_bits(), 0, false);
        let per_side = if ends.len() <= 200 { 200 } else { 32 };
        let mut candidates: BTreeSet<_> = ends
            .range(..pivot)
            .rev()
            .take(per_side)
            .chain(ends.range(pivot..).take(per_side))
            .copied()
            .collect();
        if by_mood && ends.len() > 200 {
            for label in &labels[i] {
                if let Some(set) = mood_ends.get(*label) {
                    candidates.extend(
                        set.range(..pivot)
                            .rev()
                            .take(16)
                            .chain(set.range(pivot..).take(16))
                            .copied(),
                    );
                }
            }
        }
        next = candidates
            .iter()
            .map(|&(_, j, reverse)| {
                let rows = &blocks[j];
                let head = rows[if reverse { rows.len() - 1 } else { 0 }];
                let affinity = if by_mood {
                    shared_ratio(&labels[i], &labels[j])
                } else {
                    0.0
                };
                (
                    Reverse(affinity.to_bits()),
                    boundary(tail, head),
                    j,
                    reverse,
                )
            })
            .min()
            .map(|(_, _, i, reverse)| (i, reverse));
    }
    order
}

/// Read explicit label lists. No textual or audio features are used to invent moods.
pub fn mood_labels(raw: &str) -> Vec<String> {
    let mut labels: Vec<_> = raw
        .split([';', ',', '\0'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
        .collect();
    labels.sort_unstable();
    labels.dedup();
    labels
}

/// Canonical set identity; input order and repeated spellings do not form new clusters.
pub fn mood_signature(tags: &[String]) -> String {
    let mut labels: Vec<_> = tags.iter().flat_map(|tag| mood_labels(tag)).collect();
    labels.sort_unstable();
    labels.dedup();
    labels.join(";")
}

fn shared_ratio(a: &[&str], b: &[&str]) -> f64 {
    let (mut i, mut j, mut shared) = (0, 0, 0);
    while i < a.len() && j < b.len() {
        match a[i].cmp(b[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                shared += 1;
                i += 1;
                j += 1;
            }
        }
    }
    let union = a.len() + b.len() - shared;
    if union == 0 {
        0.0
    } else {
        shared as f64 / union as f64
    }
}
