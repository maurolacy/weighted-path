//! Randomized and structured stress tests for sequential and parallel delta-stepping.
//!
//! Run in release mode:
//!   cargo run --release --example delta_stress -- --quick
//!   cargo run --release --example delta_stress -- --seed 12345 --threads 8
//!
//! Registered in Cargo.toml with path = "stress/delta_stress.rs" so normal tests
//! compile this target without executing its heavy loops. Failures print
//! deterministic parameters and write `delta_stress_failure.txt`.

use rayon::ThreadPool;
use rayon::ThreadPoolBuilder;
use std::time::Instant;
use weighted_path::delta::{
    dijkstra_delta, dijkstra_delta_parallel, dijkstra_delta_parallel_with_delta,
    dijkstra_delta_with_delta,
};
use weighted_path::dijkstra::dijkstra_binary;

const DEFAULT_SEED: u64 = 0x05ee_dd3e_7ad1_7001;

struct Config {
    seed: u64,
    threads: usize,
    quick: bool,
}

struct SmallRng(u64);

impl SmallRng {
    fn new(seed: u64) -> Self {
        Self(seed ^ 0x9e37_79b9_7f4a_7c15 | 1)
    }
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn usize(&mut self, range: std::ops::Range<usize>) -> usize {
        range.start + (self.next() as usize % (range.end - range.start))
    }
    fn u32(&mut self, range: std::ops::RangeInclusive<u32>) -> u32 {
        let span = *range.end() as u64 - *range.start() as u64 + 1;
        range.start() + (self.next() % span) as u32
    }
}

fn parse_args() -> Config {
    let mut cfg = Config {
        seed: DEFAULT_SEED,
        threads: std::thread::available_parallelism()
            .map(|n| n.get().max(2))
            .unwrap_or(4),
        quick: false,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--quick" => cfg.quick = true,
            "--seed" => {
                cfg.seed = args
                    .next()
                    .expect("--seed needs a value")
                    .parse()
                    .expect("u64");
            }
            "--threads" => {
                cfg.threads = args
                    .next()
                    .expect("--threads needs a value")
                    .parse::<usize>()
                    .expect("usize")
                    .max(1);
            }
            "--help" | "-h" => {
                println!("Usage: delta_stress [--quick] [--seed <u64>] [--threads <usize>]");
                std::process::exit(0);
            }
            other => panic!("unknown argument {other:?}; pass --help for usage"),
        }
    }
    cfg
}

/// Check endpoints, simplicity, edge existence, and exact path cost.
fn validate_path(
    graph: &[Vec<(usize, u32)>],
    start: usize,
    end: usize,
    path: &[usize],
    distance: Option<u32>,
) -> Result<(), String> {
    let Some(distance) = distance else {
        return if path.is_empty() {
            Ok(())
        } else {
            Err(format!("unreachable target returned path {path:?}"))
        };
    };
    if path.first() != Some(&start) || path.last() != Some(&end) {
        return Err(format!(
            "bad path endpoints: {path:?}, expected {start}..={end}"
        ));
    }
    if path.len() > graph.len() {
        return Err(format!("path longer than node count (cycle?): {path:?}"));
    }
    let mut cost = 0u64;
    for pair in path.windows(2) {
        let (u, v) = (pair[0], pair[1]);
        let weight = graph[u]
            .iter()
            .filter(|&&(to, _)| to == v)
            .map(|&(_, weight)| weight)
            .min()
            .ok_or_else(|| format!("path uses missing edge {u} -> {v}: {path:?}"))?;
        cost += u64::from(weight);
    }
    if cost != u64::from(distance) {
        return Err(format!(
            "path cost {cost} != distance {distance}; path={path:?}"
        ));
    }
    Ok(())
}

fn check_variants(
    label: &str,
    graph: &[Vec<(usize, u32)>],
    start: usize,
    end: usize,
    deltas: &[u32],
    pool: &ThreadPool,
) -> Result<(), String> {
    let (_, expected) = dijkstra_binary(start, end, graph);

    for &delta in deltas {
        let (seq_path, seq_dist) = dijkstra_delta_with_delta(start, end, graph, delta);
        let (par_path, par_dist) =
            pool.install(|| dijkstra_delta_parallel_with_delta(start, end, graph, delta));
        if seq_dist != expected || par_dist != expected {
            return Err(format!(
                "{label}: fixed delta={delta}: seq={seq_dist:?}, par={par_dist:?}, expected={expected:?}"
            ));
        }
        validate_path(graph, start, end, &seq_path, seq_dist)
            .map_err(|e| format!("{label} seq delta={delta}: {e}"))?;
        validate_path(graph, start, end, &par_path, par_dist)
            .map_err(|e| format!("{label} par delta={delta}: {e}"))?;
    }

    let (seq_path, seq_dist) = dijkstra_delta(start, end, graph);
    let (par_path, par_dist) = pool.install(|| dijkstra_delta_parallel(start, end, graph));
    if seq_dist != expected || par_dist != expected {
        return Err(format!(
            "{label}: adaptive: seq={seq_dist:?}, par={par_dist:?}, expected={expected:?}"
        ));
    }
    validate_path(graph, start, end, &seq_path, seq_dist)
        .map_err(|e| format!("{label} seq adaptive: {e}"))?;
    validate_path(graph, start, end, &par_path, par_dist)
        .map_err(|e| format!("{label} par adaptive: {e}"))?;
    Ok(())
}

fn report_failure(
    label: &str,
    seed: u64,
    iteration: usize,
    detail: &str,
    graph: &[Vec<(usize, u32)>],
) -> ! {
    let mut dump = format!(
        "label={label} seed={seed} iteration={iteration}\nn={}\n",
        graph.len()
    );
    for (u, edges) in graph.iter().enumerate() {
        for &(v, weight) in edges {
            dump.push_str(&format!("{u} {v} {weight}\n"));
        }
    }
    let file = "delta_stress_failure.txt";
    match std::fs::write(file, dump) {
        Ok(()) => eprintln!("wrote failing adjacency list to {file}"),
        Err(err) => eprintln!("could not write {file}: {err}"),
    }
    panic!("{label} failed (seed={seed}, iteration={iteration}): {detail}");
}

fn small_directed_cases(cfg: &Config, pool: &ThreadPool) {
    let cases = if cfg.quick { 150 } else { 2_000 };
    for i in 0..cases {
        let seed = cfg.seed.wrapping_add(i as u64);
        let mut rng = SmallRng::new(seed);
        let n = rng.usize(2..18);
        let max_w = [2u32, 8, 32, 500][i % 4];
        let density = [35, 20][i % 2];
        let mut graph = vec![Vec::new(); n];
        for (u, edges) in graph.iter_mut().enumerate() {
            for v in 0..n {
                if u != v && rng.usize(0..100) < density {
                    edges.push((v, rng.u32(1..=max_w)));
                }
            }
        }
        let end = rng.usize(0..n);
        if let Err(e) = check_variants(
            "small-directed",
            &graph,
            0,
            end,
            &[1, 2, 3, 7, 16, 64],
            pool,
        ) {
            report_failure("small-directed", seed, i, &e, &graph);
        }
    }
    println!("ok  small directed cases ({cases})");
}

fn parallel_batch_cases(cfg: &Config, pool: &ThreadPool) {
    let cases = if cfg.quick { 10 } else { 80 };
    for i in 0..cases {
        let seed = cfg.seed.wrapping_add(0x1_0000 + i as u64);
        let mut rng = SmallRng::new(seed);
        let n = 5_000;
        let max_w = [4u32, 16, 64, 500][i % 4];
        let mut graph = vec![Vec::new(); n];
        // Parallel edges and duplicates are intentional; they exercise CAS
        // contention and require path validation to consider parallel weights.
        for (u, edges) in graph.iter_mut().enumerate() {
            for _ in 0..10 {
                let v = rng.usize(0..n);
                if v != u {
                    edges.push((v, rng.u32(1..=max_w)));
                }
            }
        }
        let targets = [rng.usize(0..n), n - 1];
        for end in targets {
            if let Err(e) = check_variants(
                "parallel-batch",
                &graph,
                0,
                end,
                &[1, 2, 3, 4, 8, 16, 64, 512],
                pool,
            ) {
                report_failure("parallel-batch", seed, i, &e, &graph);
            }
        }
        // Repeat adaptive parallel on ties to exercise different schedules.
        let (_, expected) = dijkstra_binary(0, n - 1, &graph);
        for _ in 0..4 {
            let (path, dist) = pool.install(|| dijkstra_delta_parallel(0, n - 1, &graph));
            if dist != expected {
                report_failure(
                    "parallel-repeat",
                    seed,
                    i,
                    "non-deterministic distance",
                    &graph,
                );
            }
            if let Err(e) = validate_path(&graph, 0, n - 1, &path, dist) {
                report_failure("parallel-repeat", seed, i, &e, &graph);
            }
        }
    }
    println!("ok  parallel batch cases (n=5000, {} cases)", cases);
}

fn grow_shrink_cases(cfg: &Config, pool: &ThreadPool) {
    let cases = if cfg.quick { 20 } else { 300 };
    for i in 0..cases {
        let seed = cfg.seed.wrapping_add(0x2_0000 + i as u64);
        let mut rng = SmallRng::new(seed);
        let n = 400;
        let mut graph = vec![Vec::new(); n];
        // Sparse long jumps drive adaptive growth; dense suffix drives shrink.
        let mut chain: Vec<usize> = (0..20).map(|j| 1 + j * 3).collect();
        chain.push(100);
        for j in 0..20 {
            let gap = rng.u32(400..=1_200);
            graph[chain[j]].push((chain[j + 1], gap));
            let other = if j + 2 < chain.len() {
                chain[j + 2]
            } else {
                150
            };
            graph[chain[j]].push((other, gap + rng.u32(0..=1_000)));
        }
        for (u, edges) in graph.iter_mut().enumerate() {
            for _ in 0..40 {
                let v = rng.usize(100..n);
                if u != v {
                    edges.push((v, rng.u32(1..=100)));
                }
            }
        }
        for edges in graph.iter_mut().take(20) {
            edges.push((rng.usize(100..n), rng.u32(100..=3_000)));
        }

        for end in [50, 100, 150, 250, 399] {
            if let Err(e) = check_variants(
                "grow-shrink",
                &graph,
                0,
                end,
                &[1, 2, 4, 8, 16, 32, 64, 128],
                pool,
            ) {
                report_failure("grow-shrink", seed, i, &e, &graph);
            }
        }
    }
    println!("ok  grow/shrink structured cases ({cases})");
}

fn boundary_cases(pool: &ThreadPool) {
    let disconnected = vec![
        vec![(1, 3), (2, 10)],
        vec![(2, 2)],
        Vec::new(),
        vec![(0, 1)],
        vec![(0, 1)],
    ];
    for end in 0..disconnected.len() {
        for start in [0, 3] {
            if let Err(e) = check_variants(
                "boundary",
                &disconnected,
                start,
                end,
                &[1, 2, 3, 7, 64],
                pool,
            ) {
                report_failure("boundary", 0, end * 10 + start, &e, &disconnected);
            }
        }
    }
    println!("ok  start==end and disconnected boundary cases");
}

fn main() {
    let cfg = parse_args();
    let pool = ThreadPoolBuilder::new()
        .num_threads(cfg.threads)
        .build()
        .expect("failed to build Rayon pool");
    let started = Instant::now();
    println!(
        "delta_stress: seed={} threads={} quick={} (fixed widths <= 128/512 keep dense Δ=1 buckets bounded)",
        cfg.seed, cfg.threads, cfg.quick
    );

    let work = Instant::now();
    small_directed_cases(&cfg, &pool);
    let small_t = work.elapsed();

    let work = Instant::now();
    grow_shrink_cases(&cfg, &pool);
    let grow_t = work.elapsed();

    let work = Instant::now();
    parallel_batch_cases(&cfg, &pool);
    let par_t = work.elapsed();

    boundary_cases(&pool);
    println!(
        "ALL PASSED in {:?} (small={:?}, grow={:?}, parallel={:?})",
        started.elapsed(),
        small_t,
        grow_t,
        par_t
    );
}
