//! Delta-stepping: a bucket-based variant of Dijkstra's algorithm.
//!
//! Unlike the heaps in this crate, Delta-stepping is not a priority queue but
//! an alternative relaxation strategy. It is included because its bucket
//! structure is what makes Dijkstra amenable to parallelisation; this module
//! provides the sequential baseline.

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
/// The bucket width `delta` is chosen automatically as the average edge
/// weight (at least 1), following the guidance in the delta-stepping
/// literature for typical instances. Use [`dijkstra_delta_with_delta`] to
/// experiment with a custom bucket width.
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
///     vec![(2, 1), (3, 3)],  // Node 1 -> Node 2 (weight 1), Node 1 -> Node 3 (weight 3)
///     vec![(3, 2)],          // Node 2 -> Node 3 (weight 2)
///     vec![],                // Node 3 (no outgoing edges)
/// ];
///
/// let (path, distance) = dijkstra_delta(0, 3, &graph);
///
/// assert_eq!(path, vec![0, 1, 3]);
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
/// split into light (weight <= `delta`) and heavy (weight > `delta`) classes,
/// and therefore the performance profile.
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
    // [i * delta, (i + 1) * delta). Buckets are created on demand.
    let mut buckets: Vec<Vec<usize>> = vec![vec![start]];
    let delta_units = u64::from(delta);

    let mut phase: usize = 0;

    'phases: while phase < buckets.len() {
        if buckets[phase].is_empty() {
            phase += 1;
            continue;
        }

        // Process the current bucket until it is empty. Light-edge
        // relaxations may re-insert nodes into this bucket with improved
        // distances, so the batches are repeated.
        let mut settled: Vec<usize> = Vec::new();

        while !buckets[phase].is_empty() {
            let batch = std::mem::take(&mut buckets[phase]);

            for node in batch {
                let node_distance = distances[node];

                settled.push(node);

                // Relax light edges (weight <= delta). Improvements always
                // land in the current bucket or a later one, never behind it.
                for &(neighbour, weight) in &graph[node] {
                    if weight <= delta {
                        let new_distance = node_distance + weight;
                        if new_distance < distances[neighbour] {
                            distances[neighbour] = new_distance;
                            previous[neighbour] = Some(node);
                            push_to_bucket(
                                &mut buckets,
                                (u64::from(new_distance) / delta_units) as usize,
                                neighbour,
                            );
                        }
                    }
                }
            }
        }

        // The bucket is empty: relax the heavy edges (weight > delta) of the
        // settled nodes. Heavy relaxations always land in later buckets, so
        // they cannot interfere with the current phase. Stale duplicates in
        // `settled` are harmless: they re-relax with the node's final
        // distance, which cannot improve anything.
        for node in settled {
            let node_distance = distances[node];

            for &(neighbour, weight) in &graph[node] {
                if weight > delta {
                    let new_distance = node_distance + weight;
                    if new_distance < distances[neighbour] {
                        distances[neighbour] = new_distance;
                        previous[neighbour] = Some(node);
                        push_to_bucket(
                            &mut buckets,
                            (u64::from(new_distance) / delta_units) as usize,
                            neighbour,
                        );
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
        if u64::from(distances[end]) < u64::from(phase) * delta_units {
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

/// Choose a default bucket width: the average edge weight (at least 1),
/// following the guidance in the delta-stepping literature for typical
/// instances. Falls back to 1 for edge-less graphs.
fn default_delta(graph: &[Vec<(usize, u32)>]) -> u32 {
    let mut total_weight: u64 = 0;
    let mut edge_count: u64 = 0;

    for edges in graph {
        for &(_, weight) in edges {
            total_weight += u64::from(weight);
            edge_count += 1;
        }
    }

    if edge_count == 0 {
        return 1;
    }

    (total_weight / edge_count).max(1) as u32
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
}
