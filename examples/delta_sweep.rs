//! Analysis tool: sweep the bucket width Δ for sequential Delta-stepping on
//! the given graphs, and compare against the binary heap, Dial's algorithm,
//! and parallel Delta-stepping. Graphs are parsed once; timings cover the
//! shortest-path computation only.
//!
//! Usage: cargo run --release --example delta_sweep -- <graph.txt> [...]

use std::time::Instant;
use weighted_path::delta::{dijkstra_delta, dijkstra_delta_parallel, dijkstra_delta_with_delta};
use weighted_path::dijkstra::{dijkstra_binary, dijkstra_dial, parse_graph};

/// Run `f` `reps` times, return the best time in µs (least noise).
fn best_us<F: FnMut()>(mut f: F, reps: usize) -> f64 {
    let mut best = f64::MAX;
    for _ in 0..reps {
        let t = Instant::now();
        f();
        best = best.min(t.elapsed().as_secs_f64() * 1e6);
    }
    best
}

fn main() {
    let paths: Vec<String> = std::env::args().skip(1).collect();
    if paths.is_empty() {
        eprintln!("usage: delta_sweep <graph.txt> [...]");
        std::process::exit(2);
    }

    for path in &paths {
        let content = std::fs::read_to_string(path).expect("failed to read graph file");
        let lines: Vec<&str> = content.lines().collect();
        let parsed = parse_graph(&lines, true).expect("parse failed");
        let graph = parsed.graph;
        let n = graph.len();
        let num_edges: usize = graph.iter().map(|e| e.len()).sum();

        // Reference distance (binary heap).
        let (ref_path, dist_bin) = dijkstra_binary(0, n - 1, &graph);
        let binary_us = best_us(
            || {
                dijkstra_binary(0, n - 1, &graph);
            },
            3,
        );
        let dial_us = best_us(
            || {
                dijkstra_dial(0, n - 1, &graph);
            },
            3,
        );
        let par_us = best_us(
            || {
                dijkstra_delta_parallel(0, n - 1, &graph);
            },
            3,
        );
        let adaptive_us = best_us(
            || {
                dijkstra_delta(0, n - 1, &graph);
            },
            3,
        );

        println!("== {} (n={}, m={} directed entries) ==", path, n, num_edges);
        println!(
            "  binary: {:>10.1} µs   dial: {:>10.1} µs   delta (adaptive): {:>10.1} µs   delta-par (adaptive): {:>10.1} µs",
            binary_us, dial_us, adaptive_us, par_us
        );

        for delta in [1u32, 2, 4, 8, 16, 32, 64, 128, 256, 512, 1024] {
            let mut best = f64::MAX;
            for _ in 0..3 {
                let t = Instant::now();
                let (_p, d) = dijkstra_delta_with_delta(0, n - 1, &graph, delta);
                best = best.min(t.elapsed().as_secs_f64() * 1e6);
                assert_eq!(d, dist_bin, "distance mismatch at delta={delta}");
            }
            println!("  delta  Δ={:>4}: {:>10.1} µs", delta, best);
        }
        let _ = ref_path;
    }
}
