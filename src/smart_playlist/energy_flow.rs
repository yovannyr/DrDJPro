use std::collections::{BTreeMap, VecDeque};

// Two adjacent levels on the library's 1–10 energy scale. Account for f32 rounding.
const STEP: f32 = 2.0 / 9.0 + 1e-6;
const PLATEAU_WIDTH: f32 = 1.0 / 9.0 + 1e-6;

/// Requested flow, independent of the pattern subsequently measured by the analyzer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RequestedEnergyFlow {
    #[default]
    Buildup,
    Cooldown,
    Plateau,
    Wave,
}

impl RequestedEnergyFlow {
    /// User-facing English label, translated at the UI boundary.
    pub fn label(self) -> &'static str {
        match self {
            Self::Buildup => "Buildup",
            Self::Cooldown => "Cooldown",
            Self::Plateau => "Plateau",
            Self::Wave => "Wave",
        }
    }

    /// Stable identifier used by the desktop and persisted settings.
    pub fn code(self) -> i32 {
        match self {
            Self::Buildup => 0,
            Self::Cooldown => 1,
            Self::Plateau => 2,
            Self::Wave => 3,
        }
    }

    pub fn from_code(value: i32) -> Option<Self> {
        Some(match value {
            0 => Self::Buildup,
            1 => Self::Cooldown,
            2 => Self::Plateau,
            3 => Self::Wave,
            _ => return None,
        })
    }

    /// Select a sequence of unique input track IDs using known, normalized energies.
    pub fn sequence<T: Ord + Copy>(self, mut values: Vec<(f32, T)>, limit: usize) -> Vec<T> {
        values.retain(|(energy, _)| (0.0..=1.0).contains(energy));
        if values.is_empty() || limit == 0 {
            return Vec::new();
        }
        values.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        let mut start = 0;
        let mut best = 0..0;
        for end in 0..values.len() {
            if self == Self::Plateau {
                while values[end].0 - values[start].0 > PLATEAU_WIDTH {
                    start += 1;
                }
            } else if end > 0 && values[end].0 - values[end - 1].0 > STEP {
                start = end;
            }
            if end + 1 - start > best.len() {
                best = start..end + 1;
            }
        }
        let points = &mut values[best];
        let count = points.len().min(limit);
        if self == Self::Wave {
            return wave(points, count);
        }
        if self == Self::Cooldown {
            points.reverse();
        }
        let mut order = Vec::with_capacity(count);
        let mut position = 0;
        for i in 0..count {
            if i > 0 {
                let remaining = count - i;
                let last = points.len() - remaining;
                let previous = points[position].0;
                let offset =
                    points[position + 1..=last].partition_point(|p| (p.0 - previous).abs() <= STEP);
                let furthest = position + offset;
                // Distribute selections over the range while preserving enough remaining tracks.
                let aim = ((i as u128 * (points.len() - 1) as u128) / (count - 1) as u128) as usize;
                position = aim.clamp(position + 1, furthest);
            }
            order.push(points[position].1);
        }
        order
    }

    /// Check the permitted transition shape on the actual emitted values.
    pub fn allows_step(self, previous: f32, next: f32) -> bool {
        let delta = next - previous;
        delta.abs() <= STEP
            && match self {
                Self::Buildup => delta >= 0.0,
                Self::Cooldown => delta <= 0.0,
                Self::Plateau => delta.abs() <= PLATEAU_WIDTH,
                Self::Wave => true,
            }
    }

    /// Validate stored sequences, including the total width of a plateau.
    pub fn accepts(self, levels: impl IntoIterator<Item = Option<f32>>) -> bool {
        let mut previous = None;
        let mut min = 1.0_f32;
        let mut max = 0.0_f32;
        for value in levels {
            let Some(v) = value.filter(|v| (0.0..=1.0).contains(v)) else {
                return false;
            };
            if previous.is_some_and(|p| !self.allows_step(p, v)) {
                return false;
            }
            min = min.min(v);
            max = max.max(v);
            previous = Some(v);
        }
        previous.is_some() && (self != Self::Plateau || max - min <= PLATEAU_WIDTH)
    }
}

fn wave<T: Copy>(points: &[(f32, T)], count: usize) -> Vec<T> {
    let low = points[0].0.max(0.0);
    let high = points[points.len() - 1].0;
    let mut bins: BTreeMap<u32, VecDeque<T>> = BTreeMap::new();
    for &(energy, id) in points {
        bins.entry(energy.max(0.0).to_bits())
            .or_default()
            .push_back(id);
    }
    let half = (((high - low) / STEP).ceil() as usize).max(1);
    let mut previous = low;
    let mut order = Vec::with_capacity(count);
    for i in 0..count {
        let phase = i % (half * 2);
        let rise = phase.min(half * 2 - phase) as f32 / half as f32;
        let min = (previous - STEP).max(0.0);
        let max = (previous + STEP).min(1.0);
        let target = (low + (high - low) * rise).clamp(min, max);
        let below = bins
            .range(min.to_bits()..=target.to_bits())
            .next_back()
            .map(|(&k, _)| k);
        let above = bins
            .range(target.to_bits()..=max.to_bits())
            .next()
            .map(|(&k, _)| k);
        let Some(key) = below.into_iter().chain(above).min_by(|a, b| {
            (f32::from_bits(*a) - target)
                .abs()
                .total_cmp(&(f32::from_bits(*b) - target).abs())
        }) else {
            break;
        };
        let energy = f32::from_bits(key);
        if !RequestedEnergyFlow::Wave.allows_step(previous, energy) {
            break;
        }
        let bucket = bins
            .get_mut(&key)
            .expect("key selected from remaining bins");
        order.push(bucket.pop_front().expect("empty bins are removed"));
        if bucket.is_empty() {
            bins.remove(&key);
        }
        previous = energy;
    }
    order
}
