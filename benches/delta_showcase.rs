//! The randomized Delta-stepping showcase: a single large generated graph
//! (20k nodes, density ~0.1, weights 1..=100) — the scenario chosen (from a
//! five-case experiment, see ROADMAP.md) as the one where parallel
//! Delta-stepping wins. Every run cross-checks all implementations against
//! the binary heap, so each invocation doubles as a randomized correctness
//! test.
//!
//! This lives in its own bench target because constructing the graph holds
//! ~2 GB (text + adjacency) in memory; the target is skipped when cargo runs
//! it outside benchmark mode (e.g. `cargo test --all-targets`), and runs
//! fully under `cargo bench --bench delta_showcase` (also as part of a plain
//! `cargo bench`).
//!
//! By default every run generates a *fresh* instance (the seed is printed so
//! an interesting result can be reproduced exactly with
//! `generate_graph --seed <S>` and analysed via the `delta_sweep` example).
//! Set `WEIGHTED_PATH_BENCH_SEED` to pin the seed — e.g. for apples-to-apples
//! before/after comparisons across code changes:
//!
//! ```bash
//! WEIGHTED_PATH_BENCH_SEED=12345 cargo bench --bench delta_showcase
//! ```

use criterion::{BenchmarkId, Criterion, black_box, criterion_group, criterion_main};
use weighted_path::delta::{dijkstra_delta, dijkstra_delta_parallel};
use weighted_path::dijkstra::{
    dijkstra_binary, dijkstra_dial, dijkstra_fibonacci, dijkstra_fibonacci_unsafe,
    dijkstra_pairing, dijkstra_radix, parse_graph,
};

mod support;
use support::generate_test_graph_with_weight_range;

/// Benchmark mode detection: `cargo bench` appends `--bench` to the binary's
/// arguments; `cargo test --all-targets` executes this binary too (harness-
/// free bench targets are run as part of "all targets"), and we must not pay
/// the multi-GB construction there.
fn bench_mode() -> bool {
    std::env::args().any(|arg| arg == "--bench")
}

fn benchmark_randomized(c: &mut Criterion) {
    if !bench_mode() {
        eprintln!(
            "delta_showcase: skipped outside `cargo bench` — constructing the \
             showcase graph holds ~2 GB in memory (run with \
             `cargo bench --bench delta_showcase`)"
        );
        return;
    }

    let num_nodes = 20000usize;
    let density = 0.1f64;
    let min_weight = 1u32;
    let max_weight = 100u32;

    // Random seed per run by default (fresh instance, printed for
    // reproduction); pin via WEIGHTED_PATH_BENCH_SEED for comparisons.
    let seed = match std::env::var("WEIGHTED_PATH_BENCH_SEED")
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
    {
        Some(s) => {
            eprintln!("randomized: using pinned seed {s} (WEIGHTED_PATH_BENCH_SEED)");
            s
        }
        None => {
            let s = fastrand::u64(..);
            eprintln!(
                "randomized: random seed {s} (reproduce with: WEIGHTED_PATH_BENCH_SEED={s} \
                 cargo bench --bench delta_showcase, or generate_graph {num_nodes} {density} \
                 --min-weight {min_weight} --max-weight {max_weight} --seed {s})"
            );
            s
        }
    };

    let graph = generate_test_graph_with_weight_range(
        num_nodes,
        density,
        false,
        Some(seed),
        min_weight,
        max_weight,
    );
    let graph_refs: Vec<&str> = graph.iter().map(|s| s.as_str()).collect();
    let parsed = parse_graph(&graph_refs, true).expect("Failed to parse generated graph");
    let adj_list = parsed.graph;
    let n = adj_list.len();
    let id = |name: &str| BenchmarkId::new(name, format!("{num_nodes}_w{min_weight}-{max_weight}"));

    let mut group = c.benchmark_group("randomized");
    group.sample_size(20);

    // Cross-check: every implementation must agree on the shortest-path
    // distance for this random instance, so each randomized bench run is
    // also a randomized correctness test. The seed is included in the
    // message so a failing instance is exactly reproducible.
    let (_p_ref, dist_ref) = dijkstra_binary(0, n - 1, &adj_list);
    for (name, dist) in [
        ("fib_safe", dijkstra_fibonacci(0, n - 1, &adj_list).1),
        (
            "fib_unsafe",
            dijkstra_fibonacci_unsafe(0, n - 1, &adj_list).1,
        ),
        ("pairing", dijkstra_pairing(0, n - 1, &adj_list).1),
        ("radix", dijkstra_radix(0, n - 1, &adj_list).1),
        ("dial", dijkstra_dial(0, n - 1, &adj_list).1),
        ("delta", dijkstra_delta(0, n - 1, &adj_list).1),
        ("delta_par", dijkstra_delta_parallel(0, n - 1, &adj_list).1),
    ] {
        assert_eq!(
            dist, dist_ref,
            "distance mismatch for impl {name} (seed {seed}, n {num_nodes}, \
             density {density}, weights {min_weight}..={max_weight})"
        );
    }

    // All implementations run on the same pre-built adjacency list, so this
    // group is algorithm-vs-algorithm (parsing happens once, outside the
    // timed region).
    group.bench_function(id("binary_heap"), |b| {
        b.iter(|| black_box(dijkstra_binary(0, n - 1, &adj_list)))
    });
    group.bench_function(id("fib_safe"), |b| {
        b.iter(|| black_box(dijkstra_fibonacci(0, n - 1, &adj_list)))
    });
    group.bench_function(id("fib_unsafe"), |b| {
        b.iter(|| black_box(dijkstra_fibonacci_unsafe(0, n - 1, &adj_list)))
    });
    group.bench_function(id("pairing"), |b| {
        b.iter(|| black_box(dijkstra_pairing(0, n - 1, &adj_list)))
    });
    group.bench_function(id("radix"), |b| {
        b.iter(|| black_box(dijkstra_radix(0, n - 1, &adj_list)))
    });
    group.bench_function(id("dial"), |b| {
        b.iter(|| black_box(dijkstra_dial(0, n - 1, &adj_list)))
    });
    group.bench_function(id("delta"), |b| {
        b.iter(|| black_box(dijkstra_delta(0, n - 1, &adj_list)))
    });
    group.bench_function(id("delta_par"), |b| {
        b.iter(|| black_box(dijkstra_delta_parallel(0, n - 1, &adj_list)))
    });

    group.finish();
}

criterion_group!(randomized, benchmark_randomized);
criterion_main!(randomized);
