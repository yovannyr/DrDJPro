//! Order, transport-independent deadlines and beat-aligned transition scheduling.
use crate::{BeatSource, Id};
use rand::{rngs::StdRng, seq::SliceRandom, SeedableRng};
use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Step {
    Next,
    Previous,
    Direct,
}

/// Only commit after the first successful live frame. Failed preparations
/// and private previews never advance the shuffled bag or the history.
pub struct Order {
    pool: Vec<Id>,
    shuffled: bool,
    bag: Vec<Id>,
    back: Vec<Id>,
    forward: Vec<Id>,
    current: Option<Id>,
    rng: StdRng,
}
impl Default for Order {
    fn default() -> Self {
        Self::seed(rand::random())
    }
}
impl Order {
    pub fn seed(seed: u64) -> Self {
        Self {
            pool: vec![],
            shuffled: false,
            bag: vec![],
            back: vec![],
            forward: vec![],
            current: None,
            rng: StdRng::seed_from_u64(seed),
        }
    }
    pub fn current(&self) -> Option<&Id> {
        self.current.as_ref()
    }
    pub fn clear_session(&mut self) {
        self.current = None;
        self.forward.clear();
        self.back.clear();
        self.refill()
    }
    pub fn remap(&mut self, moved: &HashMap<Id, Id>) {
        for id in self
            .current
            .iter_mut()
            .chain(&mut self.bag)
            .chain(&mut self.back)
            .chain(&mut self.forward)
            .chain(&mut self.pool)
        {
            if let Some(new) = moved.get(id) {
                id.clone_from(new)
            }
        }
    }
    pub fn update(&mut self, pool: Vec<Id>, shuffled: bool, reset: bool) {
        let old = std::mem::replace(&mut self.pool, pool);
        if reset || self.shuffled != shuffled {
            self.back.clear();
            self.forward.clear();
            self.shuffled = shuffled;
            self.refill();
            return;
        }
        let available: HashSet<_> = self.pool.iter().collect();
        self.back.retain(|i| available.contains(i));
        self.forward.retain(|i| available.contains(i));
        self.bag.retain(|i| available.contains(i));
        if shuffled {
            let old: HashSet<_> = old.iter().collect();
            let n = self.bag.len();
            self.bag.extend(
                self.pool
                    .iter()
                    .filter(|i| !old.contains(i) && Some(*i) != self.current.as_ref())
                    .cloned(),
            );
            if self.bag.len() != n {
                self.bag.shuffle(&mut self.rng)
            }
        }
    }
    fn refill(&mut self) {
        self.bag.clear();
        if self.shuffled {
            self.bag.extend(
                self.pool
                    .iter()
                    .filter(|i| Some(*i) != self.current.as_ref())
                    .cloned(),
            );
            self.bag.shuffle(&mut self.rng);
        }
    }
    pub fn pool(&self) -> &[Id] {
        &self.pool
    }
    /// One stable pass. Never scan the file system to decide the next preset.
    pub fn candidates(&mut self, step: Step) -> Vec<Id> {
        if self.shuffled {
            if self.bag.is_empty() {
                self.bag.clone_from(&self.pool);
                self.bag.shuffle(&mut self.rng);
            }
            let mut seen = HashSet::new();
            let history = if step == Step::Previous {
                &self.back
            } else {
                &self.forward
            };
            return history
                .iter()
                .rev()
                .chain(self.bag.iter().filter(|_| step != Step::Previous))
                .filter(|i| Some(*i) != self.current.as_ref() && seen.insert(*i))
                .cloned()
                .collect();
        }
        let n = self.pool.len();
        let at = self
            .current
            .as_ref()
            .and_then(|id| self.pool.iter().position(|v| v == id));
        (0..n)
            .map(|offset| {
                let i = if step == Step::Previous {
                    (at.unwrap_or(0) + n - 1 - offset) % n
                } else {
                    (at.map_or(0, |i| i + 1) + offset) % n
                };
                &self.pool[i]
            })
            .filter(|i| Some(*i) != self.current.as_ref())
            .cloned()
            .collect()
    }
    pub fn commit(&mut self, id: Option<Id>, step: Step) {
        if self.current == id {
            return;
        }
        if self.shuffled {
            let (from, to) = if step == Step::Previous {
                (&mut self.back, &mut self.forward)
            } else {
                (&mut self.forward, &mut self.back)
            };
            if step == Step::Direct {
                from.clear()
            } else if let Some(i) = from.iter().rposition(|v| Some(v) == id.as_ref()) {
                from.truncate(i)
            } else {
                from.clear()
            }
            if let Some(previous) = self.current.take().filter(|old| self.pool.contains(old)) {
                if to.len() >= 1024 {
                    to.remove(0);
                }
                to.push(previous);
            }
            self.bag.retain(|v| Some(v) != id.as_ref());
        }
        self.current = id;
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Beat {
    /// Monotonic time of a known nearby beat, including known output latency.
    pub at: Instant,
    pub period: Duration,
    pub level: f32,
    pub leader: bool,
}
impl Beat {
    fn valid(&self) -> bool {
        self.level.is_finite()
            && self.level > 0.0001
            && (0.1..=2.).contains(&self.period.as_secs_f64())
    }
}
pub fn reference(
    decks: [Option<Beat>; 2],
    choice: BeatSource,
    last: Option<usize>,
) -> Option<(usize, Beat)> {
    let [a, b] = decks.map(|d| d.filter(Beat::valid));
    match (choice, a, b) {
        (BeatSource::A, _, _) => a.map(|x| (0, x)),
        (BeatSource::B, _, _) => b.map(|x| (1, x)),
        (_, Some(x), Some(y)) => {
            let right = if x.leader != y.leader {
                y.leader
            } else if x.level == y.level {
                last == Some(1)
            } else {
                y.level > x.level
            };
            Some(if right { (1, y) } else { (0, x) })
        }
        (_, Some(x), None) => Some((0, x)),
        (_, None, Some(y)) => Some((1, y)),
        _ => None,
    }
}

/// A prepared frame may wait at most two seconds beyond its due time.
/// Reproject while waiting, including after seek, tempo or leader changes.
#[derive(Default)]
pub struct Gate {
    target: Option<(usize, Instant, Duration)>,
}
impl Gate {
    pub fn ready(
        &mut self,
        now: Instant,
        due: Instant,
        beat: Option<(usize, Beat)>,
        lead: Duration,
    ) -> bool {
        let present = now + lead.min(Duration::from_millis(50));

        if present >= due + Duration::from_secs(2) {
            return true;
        }
        let Some((i, b)) = beat.filter(|(_, b)| b.valid()) else {
            self.target = None;
            return present >= due;
        };
        let min = present
            .checked_sub(Duration::from_millis(16))
            .unwrap_or(present)
            .max(due);
        let project = |time: Instant| {
            let step = b.period.as_nanos();
            if time <= b.at {
                b.at - Duration::from_nanos(((b.at - time).as_nanos() / step * step) as u64)
            } else {
                b.at + Duration::from_nanos(((time - b.at).as_nanos().div_ceil(step) * step) as u64)
            }
        };
        let target = match self.target {
            Some((prev, t, period))
                if prev == i && period.abs_diff(b.period) < Duration::from_millis(2) && {
                    let p = project(t.checked_sub(Duration::from_millis(12)).unwrap_or(t));
                    p.max(t) - p.min(t)
                }
                    <= Duration::from_millis(12) =>
            {
                t
            }
            _ => project(min),
        };
        self.target = Some((i, target, b.period));
        present >= target
    }
}

#[derive(Default)]
pub struct Clock {
    deadline: Option<Instant>,
}
impl Clock {
    pub fn start(&mut self, now: Instant, seconds: u32) {
        self.deadline = Some(now + Duration::from_secs(seconds.into()));
    }
    pub fn stop(&mut self) {
        self.deadline = None;
    }
    pub fn due(&self) -> Option<Instant> {
        self.deadline
    }
    pub fn restart_if_running(&mut self, now: Instant, seconds: u32) {
        if self.deadline.is_some() {
            self.start(now, seconds)
        }
    }
    pub fn remaining(&self, now: Instant) -> Option<Duration> {
        self.deadline.map(|d| d.saturating_duration_since(now))
    }
}

/// Composite tightly packed frames. Never resize or reinterpret a stale surface.
pub fn blend(a: &[u8], b: &[u8], elapsed: Duration, duration: Duration, out: &mut Vec<u8>) -> bool {
    if a.len() != b.len() || a.is_empty() {
        return false;
    }
    let weight = if duration.is_zero() {
        256
    } else {
        (elapsed.min(duration).as_secs_f64() / duration.as_secs_f64() * 256.).round() as u32
    };
    out.resize(a.len(), 0);
    for ((d, x), y) in out.iter_mut().zip(a).zip(b) {
        *d = ((u32::from(*x) * (256 - weight) + u32::from(*y) * weight + 128) >> 8) as u8
    }
    true
}
