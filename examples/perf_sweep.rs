//! Performance sweep harness for the README plots.
//!
//! For each sweep point this generates a fixed-seed random graph, parses it
//! once, and times every implementation on the pre-built adjacency list
//! (best-of-N, median reported). All distances are cross-checked against the
//! binary heap on every point, so every run doubles as a randomized
//! correctness test; Dial is skipped (recorded as `nan`) where its 10M
//! bucket guard would panic.
//!
//! Writes one CSV per sweep into `assets/data/`; render the README plots
//! with `gnuplot scripts/perf_plots.gp` (run from the repo root).
//!
//! Usage:
//!
//! ```bash
//! cargo run --release --example perf_sweep -- [sizes|density|weights|threads|all]
//! ```
//!
//! A full run takes a couple of minutes; the fixed seeds make the CSVs
//! byte-reproducible apart from timing noise.

use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind, set_hook, take_hook};
use std::time::Instant;

use weighted_path::delta::{dijkstra_delta, dijkstra_delta_parallel};
use weighted_path::dijkstra::{
    dijkstra_binary, dijkstra_dial, dijkstra_fibonacci, dijkstra_fibonacci_unsafe,
    dijkstra_pairing, dijkstra_radix, parse_graph,
};

type Adj = Vec<Vec<(usize, u32)>>;
type Algo = fn(usize, usize, &[Vec<(usize, u32)>]) -> (Vec<usize>, Option<u32>);

/// Fixed implementation order: also the CSV column order and the gnuplot
/// column indices — keep in sync with `scripts/perf_plots.gp`.
const NAMES: [&str; 8] = [
    "binary",
    "fib_safe",
    "fib_unsafe",
    "pairing",
    "radix",
    "dial",
    "delta",
    "delta_par",
];
const IMPLS: [Algo; 8] = [
    dijkstra_binary,
    dijkstra_fibonacci,
    dijkstra_fibonacci_unsafe,
    dijkstra_pairing,
    dijkstra_radix,
    dijkstra_dial,
    dijkstra_delta,
    dijkstra_delta_parallel,
];

const SEED: u64 = 42;

fn main() {
    let what = std::env::args().nth(1).unwrap_or_else(|| "all".to_string());
    fs::create_dir_all("assets/data").expect("create assets/data");
    if what == "all" || what == "sizes" {
        sweep_sizes();
    }
    if what == "all" || what == "density" {
        sweep_density();
    }
    if what == "all" || what == "weights" {
        sweep_weights();
    }
    if what == "all" || what == "threads" {
        sweep_threads();
    }
}

/// Generates the same graphs as the bench support module (fixed seed).
fn generate_graph(
    num_nodes: usize,
    edge_density: f64,
    directed: bool,
    seed: Option<u64>,
    min_weight: u32,
    max_weight: u32,
) -> Vec<String> {
    let mut lines = Vec::new();
    lines.push(num_nodes.to_string());
    for i in 0..num_nodes {
        lines.push(format!("Node{i}"));
    }
    let mut rng = if let Some(s) = seed {
        fastrand::Rng::with_seed(s)
    } else {
        fastrand::Rng::new()
    };
    if directed {
        for i in 0..num_nodes {
            for j in 0..num_nodes {
                if i != j && rng.f64() < edge_density {
                    let weight = rng.u32(min_weight..=max_weight);
                    lines.push(format!("Node{i}|Node{j}|{weight}"));
                }
            }
        }
    } else {
        for i in 0..num_nodes {
            for j in (i + 1)..num_nodes {
                if rng.f64() < edge_density {
                    let weight = rng.u32(min_weight..=max_weight);
                    lines.push(format!("Node{i}|Node{j}|{weight}"));
                }
            }
        }
    }
    lines
}

fn parse_adj(lines: &[String]) -> Adj {
    let refs: Vec<&str> = lines.iter().map(|s| s.as_str()).collect();
    parse_graph(&refs, true)
        .expect("failed to parse generated graph")
        .graph
}

/// Runs `algo` once with panic output silenced; `None` if it panicked
/// (expected only for Dial beyond its 10M bucket guard).
fn guarded(algo: Algo, target: usize, adj: &Adj) -> Option<(f64, Option<u32>)> {
    let default = take_hook();
    set_hook(Box::new(|_| {}));
    let result = catch_unwind(AssertUnwindSafe(|| {
        let start = Instant::now();
        let (_, dist) = algo(0, target, adj);
        (start.elapsed().as_nanos() as f64 / 1e6, dist)
    }))
    .ok();
    set_hook(default);
    result
}

/// One warm-up run (its distance feeds the cross-check), then `runs` timed
/// runs. Returns the median time in ms and the observed distance.
fn measure(
    algo: Algo,
    target: usize,
    adj: &Adj,
    runs: usize,
) -> (Option<f64>, Option<Option<u32>>) {
    let first = guarded(algo, target, adj);
    let dist = first.as_ref().map(|(_, d)| *d);
    let median = first.and_then(|_| {
        let mut samples = Vec::with_capacity(runs);
        for _ in 0..runs {
            match guarded(algo, target, adj) {
                Some((ms, _)) => samples.push(ms),
                None => return None,
            }
        }
        samples.sort_unstable_by(|a, b| a.partial_cmp(b).expect("finite times"));
        Some(samples[runs / 2])
    });
    (median, dist)
}

/// The node with the largest BFS hop distance from node 0. Used as the sweep
/// target so every implementation settles essentially the whole graph:
/// scaling plots must not be confounded by early termination (a randomly
/// chosen target can sit arbitrarily close to the source, making one point
/// artificially cheap — visible as non-monotonic curves).
fn bfs_farthest(adj: &Adj) -> usize {
    let n = adj.len();
    let mut level = vec![usize::MAX; n];
    let mut queue = Vec::with_capacity(n);
    level[0] = 0;
    queue.push(0);
    let mut farthest = 0;
    let mut head = 0;
    while head < queue.len() {
        let node = queue[head];
        head += 1;
        for &(neighbour, _) in &adj[node] {
            if level[neighbour] == usize::MAX {
                level[neighbour] = level[node] + 1;
                if level[neighbour] > level[farthest] {
                    farthest = neighbour;
                }
                queue.push(neighbour);
            }
        }
    }
    farthest
}

/// Times every implementation on `adj`, cross-checks distances, and returns
/// the per-implementation medians (ms) in [`NAMES`] order.
fn run_point(adj: &Adj, target: usize, label: &str) -> [Option<f64>; 8] {
    let runs = if adj.len() >= 10_000 { 3 } else { 5 };
    let mut medians = [None; 8];
    let mut reference: Option<u32> = None;
    for (i, &algo) in IMPLS.iter().enumerate() {
        let (median, dist) = measure(algo, target, adj, runs);
        let dist = dist.flatten();
        if i == 0 {
            reference = dist;
        } else if let (Some(dist), Some(reference)) = (dist, reference) {
            assert_eq!(
                dist, reference,
                "distance mismatch for {} at {label}",
                NAMES[i]
            );
        }
        medians[i] = median;
    }
    medians
}

/// Element-wise median across per-seed results. An implementation only gets
/// a value if it completed on *every* seed (a partial result — e.g. Dial
/// passing its bucket guard on one instance only — is recorded as `nan`).
fn median_of_seeds(results: &[[Option<f64>; 8]]) -> [Option<f64>; 8] {
    let mut out = [None; 8];
    for (i, slot) in out.iter_mut().enumerate() {
        let mut vals: Vec<f64> = results.iter().filter_map(|r| r[i]).collect();
        if vals.len() == results.len() {
            vals.sort_unstable_by(|a, b| a.partial_cmp(b).expect("finite times"));
            *slot = Some(vals[vals.len() / 2]);
        }
    }
    out
}

fn fmt_row(x: &str, medians: &[Option<f64>; 8]) -> String {
    let cells: Vec<String> = std::iter::once(x.to_string())
        .chain(
            medians
                .iter()
                .map(|m| m.map_or("nan".to_string(), |v| format!("{v:.3}"))),
        )
        .collect();
    cells.join(",")
}

fn csv_header() -> String {
    let mut header = "x,".to_string();
    header.push_str(&NAMES.join(","));
    header
}

fn write_csv(path: &str, header: &str, rows: &[String]) {
    fs::write(path, format!("{header}\n{}\n", rows.join("\n"))).expect("write sweep CSV");
    eprintln!("wrote {path}");
}

/// Time vs graph size: n in 250..=20 000 at density 0.1, weights 1..=100.
fn sweep_sizes() {
    eprintln!("sweep: sizes");
    let mut rows = Vec::new();
    for n in [250usize, 500, 1000, 2000, 5000, 10000, 20000] {
        eprintln!("  n={n}");
        let adj = parse_adj(&generate_graph(n, 0.1, false, Some(SEED), 1, 100));
        let target = bfs_farthest(&adj);
        rows.push(fmt_row(
            &n.to_string(),
            &run_point(&adj, target, &format!("n={n}")),
        ));
    }
    write_csv("assets/data/size_sweep.csv", &csv_header(), &rows);
}

/// Time vs edge density: n = 2000, densities 0.01..0.5, weights 1..=100.
/// Median across three seeds per point (single instances are noisy here:
/// on dense graphs the diameter shrinks, so even the farthest target sits
/// geodesically close and every implementation terminates early).
fn sweep_density() {
    eprintln!("sweep: density");
    let mut rows = Vec::new();
    for density in [0.01f64, 0.02, 0.05, 0.1, 0.2, 0.3, 0.5] {
        eprintln!("  density={density}");
        let mut per_seed = Vec::new();
        for seed in [SEED, SEED + 1, SEED + 2] {
            let adj = parse_adj(&generate_graph(2000, density, false, Some(seed), 1, 100));
            let target = bfs_farthest(&adj);
            per_seed.push(run_point(&adj, target, &format!("density={density}")));
        }
        rows.push(fmt_row(
            &format!("{density:.2}"),
            &median_of_seeds(&per_seed),
        ));
    }
    write_csv("assets/data/density_sweep.csv", &csv_header(), &rows);
}

/// Time vs weight range: n = 1000, density 0.05, weights 1..=W (median of
/// three seeds per point).
/// Dial drops out (nan) once distances approach its 10M bucket guard; the
/// adaptive Delta-stepping variants are expected to stay flat instead.
fn sweep_weights() {
    eprintln!("sweep: weights");
    let mut rows = Vec::new();
    for max_weight in [
        10u32,
        100,
        1_000,
        10_000,
        100_000,
        1_000_000,
        10_000_000,
        100_000_000,
    ] {
        eprintln!("  max_weight={max_weight}");
        let mut per_seed = Vec::new();
        for seed in [SEED, SEED + 1, SEED + 2] {
            let adj = parse_adj(&generate_graph(
                1000,
                0.05,
                false,
                Some(seed),
                1,
                max_weight,
            ));
            let target = bfs_farthest(&adj);
            per_seed.push(run_point(&adj, target, &format!("max_weight={max_weight}")));
        }
        rows.push(fmt_row(
            &max_weight.to_string(),
            &median_of_seeds(&per_seed),
        ));
    }
    write_csv("assets/data/weight_sweep.csv", &csv_header(), &rows);
}

/// Parallel scaling: n = 20 000, density 0.1, weights 1..=100; the parallel
/// Delta-stepping variant runs in explicit 1/2/4/8-thread pools, next to the
/// sequential Delta-stepping and binary-heap references.
fn sweep_threads() {
    eprintln!("sweep: threads");
    let adj = parse_adj(&generate_graph(20000, 0.1, false, Some(SEED), 1, 100));
    let target = bfs_farthest(&adj);
    let mut rows = Vec::new();
    for threads in [1usize, 2, 4, 8] {
        eprintln!("  threads={threads}");
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .expect("build rayon pool");
        let par = pool.install(|| measure(dijkstra_delta_parallel, target, &adj, 3).0);
        let seq = measure(dijkstra_delta, target, &adj, 3).0;
        let binary = measure(dijkstra_binary, target, &adj, 3).0;
        let cell = |v: Option<f64>| v.map_or("nan".to_string(), |v| format!("{v:.3}"));
        rows.push(format!(
            "{},{},{},{}",
            threads,
            cell(binary),
            cell(seq),
            cell(par)
        ));
    }
    write_csv(
        "assets/data/thread_sweep.csv",
        "threads,binary,delta,delta_par",
        &rows,
    );
}
