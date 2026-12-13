use crate::harmonie_wheel::{CamelotKey, KeyMode};
use std::{cmp::Reverse, collections::VecDeque, sync::LazyLock};

const N: usize = 24;
static EDGES: LazyLock<[u32; N]> = LazyLock::new(|| {
    let keys: [CamelotKey; N] = std::array::from_fn(|i| CamelotKey {
        number: (i % 12 + 1) as u8,
        mode: if i < 12 {
            KeyMode::Minor
        } else {
            KeyMode::Major
        },
    });
    std::array::from_fn(|i| {
        (0..N)
            .filter(|&j| i != j && keys[i].harmonic_mix_with(keys[j]))
            .fold(0, |mask, j| mask | (1 << j))
    })
});

/// Search the 24-key graph, allowing a return through a key only when another
/// track in that key is available. The search cost is independent of crate size.
fn route(
    counts: &[usize; N],
    start: usize,
    limit: usize,
    by_size: bool,
) -> (Vec<usize>, usize, usize) {
    let mut visit_count = [0; N];
    visit_count[start] = 1;
    let mut path = vec![start];
    let mut at = start;
    let mut capacity = counts[start];
    let mut distinct = 1;
    while path.len() < limit {
        let mut parent = [N; N];
        let mut distance = [0; N];
        parent[at] = at;
        let mut queue = VecDeque::from([at]);
        while let Some(u) = queue.pop_front() {
            let mut neighbors = EDGES[u];
            while neighbors != 0 {
                let v = neighbors.trailing_zeros() as usize;
                neighbors &= neighbors - 1;
                if parent[v] != N || visit_count[v] >= counts[v] {
                    continue;
                }
                parent[v] = u;
                distance[v] = distance[u] + 1;
                if visit_count[v] > 0 {
                    queue.push_back(v);
                }
            }
        }
        let next = (0..N)
            .filter(|&i| parent[i] != N && visit_count[i] == 0 && distance[i] <= limit - path.len())
            .min_by_key(|&i| {
                let onward = (0..N)
                    .filter(|&j| EDGES[i] & (1 << j) != 0 && visit_count[j] < counts[j])
                    .count();
                if by_size {
                    (usize::MAX - counts[i], distance[i], onward, i)
                } else {
                    (onward, distance[i], usize::MAX - counts[i], i)
                }
            });
        let Some(next) = next else { break };
        let begin = path.len();
        let mut node = next;
        while node != at {
            path.push(node);
            visit_count[node] += 1;
            node = parent[node];
        }
        path[begin..].reverse();
        at = next;
        distinct += 1;
        capacity += counts[next];
    }
    (path, capacity.min(limit), distinct)
}

pub(super) fn sequence<T: Ord + Copy>(
    tracks: impl Iterator<Item = (CamelotKey, T)>,
    limit: usize,
) -> Vec<T> {
    if limit == 0 {
        return Vec::new();
    }
    let mut groups: [Vec<T>; N] = std::array::from_fn(|_| Vec::new());
    for (key, id) in tracks {
        if let Some(i) = key.wheel_index() {
            groups[i].push(id);
        }
    }
    let counts = std::array::from_fn(|i| groups[i].len());
    let mut best = (Vec::new(), 0, 0);
    for start in (0..N).filter(|&i| counts[i] > 0) {
        for by_size in [false, true] {
            let candidate = route(&counts, start, limit, by_size);
            if (candidate.1, candidate.2) > (best.1, best.2) {
                best = candidate;
            }
        }
    }
    let (path, length, _) = best;
    let mut remaining_visits = [0; N];
    for &i in &path {
        remaining_visits[i] += 1;
    }
    let mut extra = [0; N];
    let mut spare = length - path.len();
    while spare > 0 {
        for i in 0..N {
            if remaining_visits[i] > 0 && remaining_visits[i] + extra[i] < counts[i] {
                extra[i] += 1;
                spare -= 1;
                if spare == 0 {
                    break;
                }
            }
        }
    }
    for group in &mut groups {
        group.sort_unstable_by_key(|value| Reverse(*value));
    }
    let mut order = Vec::with_capacity(length);
    for i in path {
        remaining_visits[i] -= 1;
        let count = 1 + if remaining_visits[i] == 0 {
            extra[i]
        } else {
            0
        };
        for _ in 0..count {
            order.push(
                groups[i]
                    .pop()
                    .expect("route reserves a distinct track for each visit"),
            );
        }
    }
    order
}
