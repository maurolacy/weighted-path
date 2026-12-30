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
//! fully under `cargo bench --bench delta_bench` (also as part of a plain
//! `cargo bench`). Listing (`cargo bench --bench delta_bench -- --list`)
//! prints the benchmark IDs instantly, without any graph construction.
//!
//! By default every run generates a *fresh* instance (the seed is printed so
//! an interesting result can be reproduced exactly with
//! `generate_graph --seed <S>` and analysed via the `delta_sweep` example).
//! Set `WEIGHTED_PATH_BENCH_SEED` to pin the seed — e.g. for apples-to-apples
//! before/after comparisons across code changes:
//!
//! ```bash
//! WEIGHTED_PATH_BENCH_SEED=12345 cargo bench --bench delta_bench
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

/// Criterion list mode (`cargo bench ... -- --list`): it only wants the
/// registered benchmark IDs printed, no measurements. Criterion's native
/// listing still executes all the setup code around the registrations —
/// here that means the ~2 GB graph construction — so the IDs are printed
/// directly instead (see `list_benchmarks`) and the setup is skipped.
fn list_mode() -> bool {
    std::env::args().any(|arg| arg == "--list")
}

/// Prints benchmark IDs exactly as Criterion's `--list` mode does
/// (`group/name/parameter: benchmark`), honouring the same positional
/// `FILTER` argument (a regular expression matched against the full
/// benchmark ID, or an exact string match under `--exact`) and the trailing
/// group-separator blank line. Used instead of the real registrations so
/// that listing needs none of the benchmark setup.
fn list_benchmarks(group: &str, benchmarks: &[(&str, &str)]) {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let filter = args.iter().find(|arg| !arg.starts_with('-'));
    let exact = args.iter().any(|arg| arg == "--exact");
    let mut any = false;
    for (name, parameter) in benchmarks {
        let full = format!("{group}/{name}/{parameter}");
        let matched = match filter {
            Some(pattern) if exact => *full == *pattern,
            Some(pattern) => regex::Regex::new(pattern)
                .unwrap_or_else(|err| {
                    panic!("Unable to parse '{pattern}' as a regular expression: {err}")
                })
                .is_match(&full),
            None => true,
        };
        if matched {
            println!("{full}: benchmark");
            any = true;
        }
    }
    if any {
        println!();
    }
}

fn benchmark_randomized(c: &mut Criterion) {
    let num_nodes = 20000usize;
    let density = 0.1f64;
    let min_weight = 1u32;
    let max_weight = 100u32;
    let parameter = format!("{num_nodes}_w{min_weight}-{max_weight}");

    // List the benchmark IDs without running any setup (see `list_mode`).
    if list_mode() {
        list_benchmarks(
            "randomized",
            &[
                ("binary_heap", &parameter),
                ("fib_safe", &parameter),
                ("fib_unsafe", &parameter),
                ("pairing", &parameter),
                ("radix", &parameter),
                ("dial", &parameter),
                ("delta", &parameter),
                ("delta_par", &parameter),
            ],
        );
        return;
    }

    if !bench_mode() {
        eprintln!(
            "delta_bench: skipped outside `cargo bench` — constructing the \
             showcase graph holds ~2 GB in memory (run with \
             `cargo bench --bench delta_bench`)"
        );
        return;
    }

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
                 cargo bench --bench delta_bench, or generate_graph {num_nodes} {density} \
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
    let id = |name: &str| BenchmarkId::new(name, parameter.clone());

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
