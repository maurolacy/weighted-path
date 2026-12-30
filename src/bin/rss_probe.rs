//! Temporary RSS probe for AUDIT.md Section 2. Not intended to be committed.

use weighted_path::delta::{dijkstra_delta, dijkstra_delta_parallel};

fn main() {
    // Single huge edge: the old dense bucket array allocated ~24 bytes of
    // Vec header per bucket index, i.e. ~1.2 GB for this weight alone.
    let graph = vec![vec![(1, 50_000_000)], vec![]];
    let (_, d1) = dijkstra_delta(0, 1, &graph);
    let (_, d2) = dijkstra_delta_parallel(0, 1, &graph);
    assert_eq!(d1, Some(50_000_000));
    assert_eq!(d2, Some(50_000_000));

    // Near-u32 weight with an unreachable target: worst case for the old
    // dense array (~96 GB of headers).
    let graph = vec![vec![(1, 4_000_000_000u32)], vec![], vec![]];
    assert_eq!(dijkstra_delta(0, 2, &graph).1, None);
    assert_eq!(dijkstra_delta_parallel(0, 2, &graph).1, None);

    println!("ok: {d1:?} {d2:?}");
}
