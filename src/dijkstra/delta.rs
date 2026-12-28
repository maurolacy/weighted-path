//! Delta-stepping: a bucket-based variant of Dijkstra's algorithm.
//!
//! Unlike the heaps in this crate, Delta-stepping is not a priority queue but
//! an alternative relaxation strategy. It is included because its bucket
//! structure is what makes Dijkstra amenable to parallelisation; this module
//! provides both a sequential baseline and a shared-memory parallel variant
//! built on rayon.

use rayon::prelude::*;
use std::sync::atomic::{AtomicU64, Ordering};

/// Delta-stepping implementation of Dijkstra's shortest path algorithm.
///
/// Delta-stepping (Meyer & Sanders, 2003) generalises Dial's algorithm by
/// splitting the edges into *light* edges (weight <= `delta`) and *heavy*
/// edges (weight > `delta`), and keeping tentative distances in buckets of
/// width `delta`. Nodes whose tentative distances fall into the same bucket
/// are processed together, and heavy edges are only relaxed once the current
/// bucket has been exhausted. This structure is what makes the algorithm
/// amenable to parallelisation (buckets can be processed concurrently); this
/// implementation is the sequential baseline.
///
/// The bucket width `delta` is chosen automatically as the finest
/// granularity (Δ = 1), the safest default per this crate's benchmarks; use
/// [`dijkstra_delta_with_delta`] to tune the width for graphs whose distance
/// range is huge (e.g. road-like graphs). The width is rounded up to the next
/// power of two, so bucket indices are computed with a bit shift.
///
/// Time complexity: `O(V + E + C / delta)` bucket operations plus the
/// relaxation work, where `C` is the maximum tentative distance.
///
/// # Example
///
/// ```
/// use weighted_path::dijkstra::dijkstra_delta;
///
/// // Build adjacency list: graph[u] contains (v, weight) edges
/// let graph = vec![
///     vec![(1, 2), (2, 5)],  // Node 0 -> Node 1 (weight 2), Node 0 -> Node 2 (weight 5)
///     vec![(2, 1), (3, 4)],  // Node 1 -> Node 2 (weight 1), Node 1 -> Node 3 (weight 4)
///     vec![(3, 2)],          // Node 2 -> Node 3 (weight 2)
///     vec![],                // Node 3 (no outgoing edges)
/// ];
///
/// let (path, distance) = dijkstra_delta(0, 3, &graph);
///
/// assert_eq!(path, vec![0, 1, 2, 3]);
/// assert_eq!(distance, Some(5));
/// ```
pub fn dijkstra_delta(
    start: usize,
    end: usize,
    graph: &[Vec<(usize, u32)>],
) -> (Vec<usize>, Option<u32>) {
    let delta = default_delta(graph);
    dijkstra_delta_with_delta(start, end, graph, delta)
}

/// Delta-stepping with an explicit bucket width.
///
/// Identical to [`dijkstra_delta`], but with a caller-chosen `delta`. Any
/// `delta >= 1` yields correct results; the value only affects how edges are
/// split into light (weight <= Δ) and heavy (weight > Δ) classes — where Δ is
/// `delta` rounded up to the next power of two — and therefore the
/// performance profile. Larger widths suit graphs with a huge distance range;
/// on small-diameter graphs they cause redundant in-bucket work.
///
/// # Panics
///
/// Panics if `delta` is 0.
///
/// # Example
///
/// ```
/// use weighted_path::dijkstra::dijkstra_delta_with_delta;
///
/// let graph = vec![vec![(1, 3)], vec![(2, 4)], vec![]];
///
/// // A large delta makes every edge "light"; a delta of 1 makes every
/// // edge "heavy". Both must find the same shortest path.
/// let (path, distance) = dijkstra_delta_with_delta(0, 2, &graph, 100);
/// assert_eq!(path, vec![0, 1, 2]);
/// assert_eq!(distance, Some(7));
///
/// let (path, distance) = dijkstra_delta_with_delta(0, 2, &graph, 1);
/// assert_eq!(path, vec![0, 1, 2]);
/// assert_eq!(distance, Some(7));
/// ```
pub fn dijkstra_delta_with_delta(
    start: usize,
    end: usize,
    graph: &[Vec<(usize, u32)>],
    delta: u32,
) -> (Vec<usize>, Option<u32>) {
    assert!(delta >= 1, "delta must be at least 1");

    let num_nodes = graph.len();
    let mut distances = vec![u32::MAX; num_nodes];
    let mut previous: Vec<Option<usize>> = vec![None; num_nodes];

    distances[start] = 0;

    // Bucket i holds nodes whose tentative distance lies in
    // [i * delta_eff, (i + 1) * delta_eff), where delta_eff is `delta`
    // rounded up to the next power of two; bucket indices are then computed
    // with a bit shift instead of a division. Buckets are created on demand.
    let shift = bucket_shift(delta);
    let delta_eff = 1u64 << shift;
    let width = delta_eff as u32;

    let mut buckets: Vec<Vec<usize>> = vec![vec![start]];
    let mut batch_buffer: Vec<usize> = Vec::new();
    let mut settled_buffer: Vec<usize> = Vec::new();
    let mut settled_epoch = vec![usize::MAX; num_nodes];

    let mut phase: usize = 0;

    'phases: while phase < buckets.len() {
        if buckets[phase].is_empty() {
            phase += 1;
            continue;
        }

        // Process the current bucket until it is empty. Light-edge
        // relaxations may re-insert nodes into this bucket with improved
        // distances, so the batches are repeated.
        settled_buffer.clear();

        while !buckets[phase].is_empty() {
            // Swap the bucket out so the batch's buffer capacity is reused
            // on the next round.
            batch_buffer.clear();
            std::mem::swap(&mut batch_buffer, &mut buckets[phase]);

            for &node in &batch_buffer {
                let node_distance = distances[node];

                // Record each node once per phase, so the heavy pass does not
                // redo work for stale duplicate drains.
                if settled_epoch[node] != phase {
                    settled_epoch[node] = phase;
                    settled_buffer.push(node);
                }

                // Relax light edges (weight <= delta_eff). Improvements always
                // land in the current bucket or a later one, never behind it.
                for &(neighbour, weight) in &graph[node] {
                    if weight <= width {
                        let new_distance = node_distance + weight;
                        if new_distance < distances[neighbour] {
                            distances[neighbour] = new_distance;
                            previous[neighbour] = Some(node);
                            push_to_bucket(
                                &mut buckets,
                                (new_distance >> shift) as usize,
                                neighbour,
                            );
                        }
                    }
                }
            }
        }

        // The bucket is empty: relax the heavy edges (weight > delta_eff) of
        // the settled nodes. Heavy relaxations always land in later buckets,
        // so they cannot interfere with the current phase. Stale duplicates
        // are removed via the epoch stamps; any remaining duplicates are
        // harmless: they re-relax with the node's final distance, which
        // cannot improve anything.
        for &node in &settled_buffer {
            let node_distance = distances[node];

            for &(neighbour, weight) in &graph[node] {
                if weight > width {
                    let new_distance = node_distance + weight;
                    if new_distance < distances[neighbour] {
                        distances[neighbour] = new_distance;
                        previous[neighbour] = Some(node);
                        push_to_bucket(&mut buckets, (new_distance >> shift) as usize, neighbour);
                    }
                }
            }
        }

        phase += 1;

        // Early termination: bucket `phase - 1` (and all earlier buckets) has
        // been fully processed, so every node whose tentative distance is
        // below `phase * delta` is settled. If `end`'s distance falls below
        // that threshold, it is final: any remaining candidate path would
        // have to pass through a node with tentative distance >= phase *
        // delta, and can only be longer.
        if u64::from(distances[end]) < (phase as u64) << shift {
            break 'phases;
        }
    }

    if distances[end] == u32::MAX {
        return (Vec::new(), None);
    }

    // Reconstruct the path.
    let mut path = Vec::new();
    let mut current = end;
    while let Some(prev) = previous[current] {
        path.push(current);
        current = prev;
    }
    path.push(start);
    path.reverse();

    (path, Some(distances[end]))
}

/// Push a node into the given bucket, creating buckets on demand.
fn push_to_bucket(buckets: &mut Vec<Vec<usize>>, index: usize, node: usize) {
    while buckets.len() <= index {
        buckets.push(Vec::new());
    }
    buckets[index].push(node);
}

/// Number of shift bits for the bucket width: `delta` rounded up to the next
/// power of two (clamped to 2^31 so the shift stays in range for u32
/// distances).
fn bucket_shift(delta: u32) -> u32 {
    let delta = delta.min(1 << 31);
    32 - (delta - 1).leading_zeros()
}

/// Choose a default bucket width.
///
/// The safest default is the finest granularity, Δ = 1: every edge is then
/// "heavy", each node is settled exactly once, and the algorithm behaves like
/// Dial's algorithm. Larger widths reduce the bucket count (useful when the
/// distance range is huge, e.g. road-like graphs) but introduce redundant
/// in-bucket relaxation work that dominates on small-diameter graphs —
/// measurements across this crate's benchmark families show Δ = 1 is optimal
/// at every scale tested. Callers working with graphs whose distances span a
/// huge range should tune the width via `dijkstra_delta_with_delta` /
/// `dijkstra_delta_parallel_with_delta`.
fn default_delta(_graph: &[Vec<(usize, u32)>]) -> u32 {
    1
}

/// Insertions collected during a parallel round: `(bucket_index, node)`.
type Insertions = Vec<(usize, usize)>;

/// Batches smaller than this are relaxed sequentially in the parallel
/// variant: rayon's per-round scheduling overhead would outweigh the work.
const PARALLEL_THRESHOLD: usize = 1024;

/// Delta-stepping, parallel variant (shared memory, rayon-based).
///
/// Same algorithm and bucket structure as [`dijkstra_delta`], but the nodes
/// of each batch are relaxed in parallel with rayon, one *round* at a time:
/// every round processes the current bucket's nodes concurrently, collects
/// insertions in per-task buffers, and merges them at the round boundary,
/// which acts as the barrier between rounds. Heavy edges are relaxed in a
/// second parallel pass once the bucket has drained. Batches smaller than
/// `PARALLEL_THRESHOLD` nodes are relaxed sequentially, as rayon's
/// scheduling overhead would outweigh the work.
///
/// Distances are deterministic. Paths may differ from the sequential
/// implementation (and from the heap-based variants) when several optimal
/// paths exist, per this crate's usual convention.
///
/// Limitations: node IDs must fit in 32 bits, since each node's
/// (distance, predecessor) pair is packed into a single atomic word. Uses
/// rayon's global thread pool; for small graphs the sequential
/// [`dijkstra_delta`] is likely to be faster.
///
/// # Example
///
/// ```
/// use weighted_path::dijkstra::dijkstra_delta_parallel;
///
/// // Build adjacency list: graph[u] contains (v, weight) edges
/// let graph = vec![
///     vec![(1, 2), (2, 5)],  // Node 0 -> Node 1 (weight 2), Node 0 -> Node 2 (weight 5)
///     vec![(2, 1), (3, 4)],  // Node 1 -> Node 2 (weight 1), Node 1 -> Node 3 (weight 4)
///     vec![(3, 2)],          // Node 2 -> Node 3 (weight 2)
///     vec![],                // Node 3 (no outgoing edges)
/// ];
///
/// let (path, distance) = dijkstra_delta_parallel(0, 3, &graph);
///
/// assert_eq!(path, vec![0, 1, 2, 3]);
/// assert_eq!(distance, Some(5));
/// ```
pub fn dijkstra_delta_parallel(
    start: usize,
    end: usize,
    graph: &[Vec<(usize, u32)>],
) -> (Vec<usize>, Option<u32>) {
    let delta = default_delta(graph);
    dijkstra_delta_parallel_with_delta(start, end, graph, delta)
}

/// Parallel Delta-stepping with an explicit bucket width.
///
/// Identical to [`dijkstra_delta_parallel`], but with a caller-chosen
/// `delta`. See [`dijkstra_delta_with_delta`] for the semantics of `delta`.
///
/// # Panics
///
/// Panics if `delta` is 0.
pub fn dijkstra_delta_parallel_with_delta(
    start: usize,
    end: usize,
    graph: &[Vec<(usize, u32)>],
    delta: u32,
) -> (Vec<usize>, Option<u32>) {
    assert!(delta >= 1, "delta must be at least 1");

    let num_nodes = graph.len();

    // Packed (distance, predecessor) per node: distance in the high 32 bits,
    // predecessor in the low 32 bits. A single atomic word keeps the pair
    // consistent under concurrent relaxation.
    let mut initial = vec![pack(u32::MAX, 0); num_nodes];
    initial[start] = pack(0, start);
    let state: Vec<AtomicU64> = initial.into_iter().map(AtomicU64::new).collect();

    // Bucket i holds nodes whose tentative distance lies in
    // [i * delta_eff, (i + 1) * delta_eff), where delta_eff is `delta`
    // rounded up to the next power of two; bucket indices are computed with a
    // bit shift. Buckets are created on demand.
    let shift = bucket_shift(delta);
    let delta_eff = 1u64 << shift;
    let width = delta_eff as u32;

    let mut buckets: Vec<Vec<usize>> = vec![vec![start]];
    let mut batch_buffer: Vec<usize> = Vec::new();
    let mut settled_epoch = vec![usize::MAX; num_nodes];

    let mut phase: usize = 0;
    let mut settled_all: Vec<usize> = Vec::new();

    'phases: while phase < buckets.len() {
        if buckets[phase].is_empty() {
            phase += 1;
            continue;
        }

        // Drain the current bucket in parallel rounds. Each round relaxes
        // the light edges of every node in the batch concurrently; improved
        // nodes re-enter the current bucket (or spill into the next one),
        // and the fold/reduce boundary acts as the barrier between rounds.
        loop {
            if buckets[phase].is_empty() {
                break;
            }
            // Swap the bucket out so the batch's buffer capacity is reused on
            // the next round.
            batch_buffer.clear();
            std::mem::swap(&mut batch_buffer, &mut buckets[phase]);

            let (insertions, settled): (Insertions, Vec<usize>) =
                if batch_buffer.len() >= PARALLEL_THRESHOLD {
                    batch_buffer
                        .par_iter()
                        .fold(
                            || (Vec::new(), Vec::new()),
                            |mut acc, &node| {
                                relax_light_node(&state, graph, node, width, shift, &mut acc.0);
                                acc.1.push(node);
                                acc
                            },
                        )
                        .reduce(
                            || (Vec::new(), Vec::new()),
                            |mut a, b| {
                                a.0.extend(b.0);
                                a.1.extend(b.1);
                                a
                            },
                        )
                } else {
                    // Small batches: the parallel scheduling overhead would
                    // outweigh the work, so relax sequentially.
                    let mut acc = (Vec::new(), Vec::new());
                    for &node in &batch_buffer {
                        relax_light_node(&state, graph, node, width, shift, &mut acc.0);
                        acc.1.push(node);
                    }
                    acc
                };

            // Record each node once per phase, so the heavy pass does not redo
            // work for stale duplicate drains.
            for node in settled {
                if settled_epoch[node] != phase {
                    settled_epoch[node] = phase;
                    settled_all.push(node);
                }
            }

            // Single-threaded merge between rounds: re-entries stay in the
            // current bucket, everything else lands in its future bucket.
            for (bucket_index, node) in insertions {
                if bucket_index == phase {
                    buckets[phase].push(node);
                } else {
                    push_to_bucket(&mut buckets, bucket_index, node);
                }
            }
        }

        // Heavy pass happens next.
        //
        // The bucket is empty: relax the heavy edges (weight > delta_eff) of
        // the settled nodes in parallel. Heavy relaxations always land in
        // later buckets, so they cannot interfere with the current phase.
        // Stale duplicates are removed via the epoch stamps; any remaining
        // duplicates are harmless: they re-relax with the node's final
        // distance, which cannot improve anything.
        let heavy_insertions: Insertions = if settled_all.len() >= PARALLEL_THRESHOLD {
            std::mem::take(&mut settled_all)
                .par_iter()
                .fold(Vec::new, |mut acc, &node| {
                    relax_heavy_node(&state, graph, node, width, shift, &mut acc);
                    acc
                })
                .reduce(Vec::new, |mut a, b| {
                    a.extend(b);
                    a
                })
        } else {
            let mut acc = Vec::new();
            for node in std::mem::take(&mut settled_all) {
                relax_heavy_node(&state, graph, node, width, shift, &mut acc);
            }
            acc
        };

        for (bucket_index, node) in heavy_insertions {
            push_to_bucket(&mut buckets, bucket_index, node);
        }

        phase += 1;

        // Early termination: bucket `phase - 1` (and all earlier buckets) has
        // been fully processed, so every node whose tentative distance is
        // below `phase * delta` is settled. If `end`'s distance falls below
        // that threshold, it is final: any remaining candidate path would
        // have to pass through a node with tentative distance >= phase *
        // delta, and can only be longer.
        if u64::from(unpack_dist(state[end].load(Ordering::Acquire))) < (phase as u64) << shift {
            break 'phases;
        }
    }

    let final_state = state[end].load(Ordering::Acquire);
    if unpack_dist(final_state) == u32::MAX {
        return (Vec::new(), None);
    }

    // Reconstruct the path. The predecessor is packed into the same atomic
    // word as the distance, so the pair is always consistent; the walk
    // terminates at the start node (the only node at distance 0, and the
    // sentinel value of its own predecessor).
    let mut path = Vec::new();
    let mut current = end;
    while current != start {
        path.push(current);
        current = unpack_prev(state[current].load(Ordering::Acquire));
    }
    path.push(start);
    path.reverse();

    (path, Some(unpack_dist(final_state)))
}

/// Pack a (distance, predecessor) pair into a single atomic word.
#[inline]
fn pack(dist: u32, prev: usize) -> u64 {
    (u64::from(dist) << 32) | prev as u64
}

/// Unpack the distance from a packed (distance, predecessor) word.
#[inline]
fn unpack_dist(packed: u64) -> u32 {
    (packed >> 32) as u32
}

/// Unpack the predecessor from a packed (distance, predecessor) word.
#[inline]
fn unpack_prev(packed: u64) -> usize {
    (packed & 0xFFFF_FFFF) as usize
}

/// Attempt to relax one edge with a lock-free compare-and-swap on the packed
/// (distance, predecessor) state. On success, records the target bucket and
/// node in `insertions`.
fn try_relax(
    state: &[AtomicU64],
    from: usize,
    neighbour: usize,
    weight: u32,
    shift: u32,
    insertions: &mut Insertions,
) {
    let from_dist = unpack_dist(state[from].load(Ordering::Acquire));
    let new_distance = from_dist + weight;

    let mut current = state[neighbour].load(Ordering::Acquire);
    loop {
        if new_distance >= unpack_dist(current) {
            return;
        }
        let next = pack(new_distance, from);
        match state[neighbour].compare_exchange_weak(
            current,
            next,
            Ordering::Release,
            Ordering::Acquire,
        ) {
            Ok(_) => {
                let bucket_index = (new_distance >> shift) as usize;
                insertions.push((bucket_index, neighbour));
                return;
            }
            Err(actual) => current = actual,
        }
    }
}

/// Relax the light edges (weight <= `width`) of one node.
fn relax_light_node(
    state: &[AtomicU64],
    graph: &[Vec<(usize, u32)>],
    node: usize,
    width: u32,
    shift: u32,
    insertions: &mut Insertions,
) {
    for &(neighbour, weight) in &graph[node] {
        if weight <= width {
            try_relax(state, node, neighbour, weight, shift, insertions);
        }
    }
}

/// Relax the heavy edges (weight > `width`) of one node.
fn relax_heavy_node(
    state: &[AtomicU64],
    graph: &[Vec<(usize, u32)>],
    node: usize,
    width: u32,
    shift: u32,
    insertions: &mut Insertions,
) {
    for &(neighbour, weight) in &graph[node] {
        if weight > width {
            try_relax(state, node, neighbour, weight, shift, insertions);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dijkstra::dijkstra_binary;

    #[test]
    fn test_simple_path() {
        let graph = vec![vec![(1, 2)], vec![(2, 3)], vec![]];
        let (path, distance) = dijkstra_delta(0, 2, &graph);
        assert_eq!(path, vec![0, 1, 2]);
        assert_eq!(distance, Some(5));
    }

    #[test]
    fn test_disconnected() {
        let graph = vec![vec![], vec![]];
        let (path, distance) = dijkstra_delta(0, 1, &graph);
        assert_eq!(path, Vec::<usize>::new());
        assert_eq!(distance, None);
    }

    #[test]
    fn test_single_node() {
        let graph = vec![vec![]];
        let (path, distance) = dijkstra_delta(0, 0, &graph);
        assert_eq!(path, vec![0]);
        assert_eq!(distance, Some(0));
    }

    #[test]
    fn test_matches_binary_on_cases() {
        // Same case set as the Fibonacci cross-check tests: distances must
        // always match; paths must match the expected optimal ones.
        let test_cases = vec![
            // Simple path
            (
                vec![vec![(1, 1)], vec![(2, 1)], vec![]],
                0,
                2,
                vec![0, 1, 2],
            ),
            // Disconnected nodes
            (vec![vec![], vec![]], 0, 1, vec![]),
            // Single node
            (vec![vec![]], 0, 0, vec![0]),
            // Complex graph
            (
                vec![
                    vec![(1, 4), (2, 2)],          // node 0
                    vec![(2, 1), (3, 5)],          // node 1
                    vec![(1, 1), (3, 8), (4, 10)], // node 2
                    vec![(4, 2)],                  // node 3
                    vec![],                        // node 4
                ],
                0,
                4,
                vec![0, 2, 1, 3, 4],
            ),
            // Graph with multiple paths
            (
                vec![
                    vec![(1, 1), (2, 5)], // node 0
                    vec![(2, 1), (3, 2)], // node 1
                    vec![(3, 3)],         // node 2
                    vec![],               // node 3
                ],
                0,
                3,
                vec![0, 1, 3],
            ),
        ];

        for (graph, start, end, expected_path) in test_cases {
            let (_path_binary, dist_binary) = dijkstra_binary(start, end, &graph);
            let (path_delta, dist_delta) = dijkstra_delta(start, end, &graph);

            assert_eq!(
                dist_binary, dist_delta,
                "Distance mismatch: start={}, end={}, binary={:?}, delta={:?}",
                start, end, dist_binary, dist_delta
            );

            if !expected_path.is_empty() {
                assert_eq!(
                    path_delta, expected_path,
                    "Path doesn't match expected: got {:?}, expected {:?}",
                    path_delta, expected_path
                );
            }
        }
    }

    #[test]
    fn test_various_delta_values() {
        // The result must be independent of the chosen bucket width.
        let graph = vec![
            vec![(1, 4), (2, 2)],
            vec![(2, 1), (3, 5)],
            vec![(1, 1), (3, 8), (4, 10)],
            vec![(4, 2)],
            vec![],
        ];

        let (expected_path, expected_distance) = dijkstra_binary(0, 4, &graph);

        for delta in [1u32, 2, 3, 5, 7, 10, 50, 1000] {
            let (path, distance) = dijkstra_delta_with_delta(0, 4, &graph, delta);
            assert_eq!(
                distance, expected_distance,
                "Distance mismatch for delta={}",
                delta
            );
            assert_eq!(path, expected_path, "Path mismatch for delta={}", delta);
        }
    }

    #[test]
    fn test_heavy_edges() {
        // Heavy edges dominate: forces the heavy-relaxation path of the
        // algorithm.
        let graph = vec![
            vec![(1, 100), (2, 101)],
            vec![(3, 100)],
            vec![(3, 1)],
            vec![],
        ];
        let (path, distance) = dijkstra_delta(0, 3, &graph);
        assert_eq!(path, vec![0, 2, 3]);
        assert_eq!(distance, Some(102));
    }

    #[test]
    #[should_panic(expected = "delta must be at least 1")]
    fn test_zero_delta_panics() {
        let graph = vec![vec![(1, 1)], vec![]];
        let _ = dijkstra_delta_with_delta(0, 1, &graph, 0);
    }

    #[test]
    fn test_parallel_matches_binary_and_sequential() {
        // Same case set as above: distances must match the binary heap and
        // the sequential Delta-stepping on all of them; paths must match the
        // expected ones where the optimum is unique.
        let test_cases = vec![
            // (graph, start, end, unique expected path or empty)
            (
                vec![vec![(1, 1)], vec![(2, 1)], vec![]],
                0,
                2,
                vec![0, 1, 2],
            ),
            (vec![vec![], vec![]], 0, 1, vec![]),
            (vec![vec![]], 0, 0, vec![0]),
            (
                vec![
                    vec![(1, 4), (2, 2)],
                    vec![(2, 1), (3, 5)],
                    vec![(1, 1), (3, 8), (4, 10)],
                    vec![(4, 2)],
                    vec![],
                ],
                0,
                4,
                vec![0, 2, 1, 3, 4],
            ),
            // Multiple optimal paths: compare distances only.
            (
                vec![
                    vec![(1, 1), (2, 5)],
                    vec![(2, 1), (3, 2)],
                    vec![(3, 3)],
                    vec![],
                ],
                0,
                3,
                vec![],
            ),
        ];

        for (graph, start, end, unique_expected_path) in test_cases {
            let (_p_bin, dist_bin) = dijkstra_binary(start, end, &graph);
            let (_p_seq, dist_seq) = dijkstra_delta(start, end, &graph);
            let (path_par, dist_par) = dijkstra_delta_parallel(start, end, &graph);

            assert_eq!(dist_bin, dist_par, "binary vs parallel distance mismatch");
            assert_eq!(
                dist_seq, dist_par,
                "sequential vs parallel distance mismatch"
            );

            if !unique_expected_path.is_empty() {
                assert_eq!(path_par, unique_expected_path);
            }
        }
    }

    #[test]
    fn test_parallel_various_delta_values() {
        // The result must be independent of the chosen bucket width.
        let graph = vec![
            vec![(1, 4), (2, 2)],
            vec![(2, 1), (3, 5)],
            vec![(1, 1), (3, 8), (4, 10)],
            vec![(4, 2)],
            vec![],
        ];

        let (expected_path, expected_distance) = dijkstra_binary(0, 4, &graph);

        for delta in [1u32, 2, 3, 5, 7, 10, 50, 1000] {
            let (path, distance) = dijkstra_delta_parallel_with_delta(0, 4, &graph, delta);
            assert_eq!(
                distance, expected_distance,
                "Distance mismatch for delta={}",
                delta
            );
            assert_eq!(path, expected_path, "Path mismatch for delta={}", delta);
        }
    }

    #[test]
    fn test_parallel_random_graph_cross_check() {
        // Deterministic random graph: all implementations must agree on the
        // distances for a set of targets.
        let mut rng = fastrand::Rng::with_seed(42);
        let num_nodes = 150;
        let mut graph = vec![Vec::new(); num_nodes];

        for i in 0..num_nodes {
            for j in (i + 1)..num_nodes {
                if rng.f64() < 0.05 {
                    let weight = rng.u32(1..=100);
                    graph[i].push((j, weight));
                    graph[j].push((i, weight));
                }
            }
        }

        for &end in &[num_nodes / 4, num_nodes / 2, num_nodes - 1] {
            let (_p_bin, dist_bin) = dijkstra_binary(0, end, &graph);
            let (_p_seq, dist_seq) = dijkstra_delta(0, end, &graph);
            let (_p_par, dist_par) = dijkstra_delta_parallel(0, end, &graph);

            assert_eq!(dist_bin, dist_seq, "binary vs sequential, end={}", end);
            assert_eq!(dist_bin, dist_par, "binary vs parallel, end={}", end);
        }
    }

    #[test]
    #[should_panic(expected = "delta must be at least 1")]
    fn test_parallel_zero_delta_panics() {
        let graph = vec![vec![(1, 1)], vec![]];
        let _ = dijkstra_delta_parallel_with_delta(0, 1, &graph, 0);
    }
}
