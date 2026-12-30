use criterion::{BenchmarkId, Criterion, black_box, criterion_group, criterion_main};
use std::fs;
use weighted_path::delta::{
    dijkstra_delta, dijkstra_delta_parallel, find_shortest_path_delta,
    find_shortest_path_delta_parallel,
};
use weighted_path::dijkstra::{
    dijkstra_binary, dijkstra_dial, dijkstra_fibonacci, dijkstra_fibonacci_unsafe,
    dijkstra_pairing, dijkstra_radix, find_shortest_path, find_shortest_path_dial,
    find_shortest_path_directed, parse_graph,
};

mod support;
use support::{generate_test_graph, generate_test_graph_with_seed};

fn benchmark_dijkstra_algorithm(c: &mut Criterion) {
    let mut group = c.benchmark_group("dijkstra_algorithm");

    for size in [10, 50, 100, 500, 1000, 2000].iter() {
        let graph = generate_test_graph(*size, 0.1, false);
        let graph_refs: Vec<&str> = graph.iter().map(|s| s.as_str()).collect();

        group.bench_with_input(
            BenchmarkId::from_parameter(size),
            &graph_refs,
            |b, graph| b.iter(|| black_box(find_shortest_path(graph.clone()))),
        );
    }

    group.finish();
}

fn benchmark_different_densities(c: &mut Criterion) {
    let mut group = c.benchmark_group("edge_density");
    let num_nodes = 500;

    for density in [0.01, 0.05, 0.1, 0.2, 0.5].iter() {
        let graph = generate_test_graph(num_nodes, *density, false);
        let graph_refs: Vec<&str> = graph.iter().map(|s| s.as_str()).collect();

        group.bench_with_input(
            BenchmarkId::new("density", format!("{:.2}", density)),
            &graph_refs,
            |b, graph| b.iter(|| black_box(find_shortest_path(graph.clone()))),
        );
    }

    group.finish();
}

fn benchmark_real_world_graphs(c: &mut Criterion) {
    let mut group = c.benchmark_group("real_world_graphs");

    // Test with actual test files if they exist
    let test_files = [
        "testdata/input1.txt",
        "testdata/input12.txt",
        "testdata/input17.txt",
    ];

    for file_path in test_files.iter() {
        if let Ok(content) = fs::read_to_string(file_path) {
            let lines: Vec<&str> = content.lines().collect();

            group.bench_with_input(
                BenchmarkId::from_parameter(file_path),
                &lines,
                |b, graph| b.iter(|| black_box(find_shortest_path(graph.clone()))),
            );
        }
    }

    group.finish();
}

fn benchmark_directed_vs_undirected(c: &mut Criterion) {
    let mut group = c.benchmark_group("directed_vs_undirected");
    let num_nodes = 500;
    let edge_density = 0.1;

    // Generate a single graph and test it in both modes
    let graph = generate_test_graph(num_nodes, edge_density, false);
    let graph_refs: Vec<&str> = graph.iter().map(|s| s.as_str()).collect();

    // Benchmark as undirected (bidirectional = true)
    group.bench_with_input(
        BenchmarkId::new("graph_type", "undirected"),
        &graph_refs,
        |b, graph| b.iter(|| black_box(find_shortest_path_directed(graph.clone(), true))),
    );

    // Benchmark as directed (bidirectional = false) - same input!
    group.bench_with_input(
        BenchmarkId::new("graph_type", "directed"),
        &graph_refs,
        |b, graph| b.iter(|| black_box(find_shortest_path_directed(graph.clone(), false))),
    );

    group.finish();
}

fn benchmark_directed_different_sizes(c: &mut Criterion) {
    let mut group = c.benchmark_group("directed_graphs");
    let edge_density = 0.05; // Lower density for directed graphs to keep edge count reasonable

    for size in [100, 500, 1000].iter() {
        let graph = generate_test_graph(*size, edge_density, true);
        let graph_refs: Vec<&str> = graph.iter().map(|s| s.as_str()).collect();

        group.bench_with_input(
            BenchmarkId::from_parameter(size),
            &graph_refs,
            |b, graph| b.iter(|| black_box(find_shortest_path(graph.clone()))),
        );
    }

    group.finish();
}

// End-to-end benchmark: every implementation goes through the public
// line-based API (parse + shortest path), so parsing cost is included
// equally for all of them. Use this group when the total cost of turning
// graph text into an answer is what matters; for algorithm-vs-algorithm
// comparisons on pre-built adjacency lists, use the `reference` group
// (whose per-implementation timings exclude parsing by construction).
fn benchmark_end_to_end(c: &mut Criterion) {
    let mut group = c.benchmark_group("end_to_end");
    group.sample_size(80);

    let test_cases = vec![
        (500usize, 0.1f64, "sparse_500_d0.1"),
        (1000, 0.3, "dense_1000_d0.3"),
    ];

    for (nodes, density, name) in test_cases {
        // Same fixed-seed graphs as the `reference` group.
        let graph = generate_test_graph_with_seed(nodes, density, false, Some(42));
        let graph_refs: Vec<&str> = graph.iter().map(|s| s.as_str()).collect();

        group.bench_with_input(BenchmarkId::new("binary", name), &graph_refs, |b, lines| {
            b.iter(|| black_box(find_shortest_path(lines.clone())))
        });

        group.bench_with_input(BenchmarkId::new("dial", name), &graph_refs, |b, lines| {
            b.iter(|| black_box(find_shortest_path_dial(lines.clone())))
        });

        group.bench_with_input(BenchmarkId::new("delta", name), &graph_refs, |b, lines| {
            b.iter(|| black_box(find_shortest_path_delta(lines.clone())))
        });

        group.bench_with_input(
            BenchmarkId::new("delta_par", name),
            &graph_refs,
            |b, lines| b.iter(|| black_box(find_shortest_path_delta_parallel(lines.clone()))),
        );
    }

    group.finish();
}

// Reference benchmark for quick performance checks
// Uses fixed seed (42) for reproducible results on specific scenarios:
// - Sparse graph: 500 nodes, density 0.1
// - Dense graph: 1000 nodes, density 0.3
// Each benchmark runs the three Dijkstra variants on the *same* generated graph.
fn benchmark_reference(c: &mut Criterion) {
    let mut group = c.benchmark_group("reference");
    group.sample_size(80); // Smaller sample for faster runs, but enough for stable ratios

    let test_cases = vec![
        (500, 0.1, "sparse_500_d0.1"),
        (1000, 0.3, "dense_1000_d0.3"),
    ];

    for (nodes, density, name) in test_cases {
        // Generate a reproducible graph for this (nodes, density) pair
        let graph = generate_test_graph_with_seed(nodes, density, false, Some(42));
        let graph_refs: Vec<&str> = graph.iter().map(|s| s.as_str()).collect();

        // Build adjacency list once, then reuse it for the Fibonacci variants
        let parsed =
            parse_graph(&graph_refs, true).expect("Failed to parse generated graph for benchmark");
        let adj_list = parsed.graph;

        // Binary heap: Dijkstra over the pre-built adjacency list — the same
        // work as every other implementation in this group. Parse-inclusive
        // timings live in the separate `end_to_end` group, where every
        // implementation pays for parsing.
        group.bench_with_input(
            BenchmarkId::new("binary_heap", name),
            &adj_list,
            |b, graph| b.iter(|| black_box(dijkstra_binary(0, graph.len() - 1, graph))),
        );

        // Safe Fibonacci heap: Dijkstra over pre-built adjacency list
        group.bench_with_input(BenchmarkId::new("fib_safe", name), &adj_list, |b, graph| {
            b.iter(|| black_box(dijkstra_fibonacci(0, graph.len() - 1, graph)))
        });

        // Unsafe Fibonacci heap: Dijkstra over same adjacency list
        group.bench_with_input(
            BenchmarkId::new("fib_unsafe", name),
            &adj_list,
            |b, graph| b.iter(|| black_box(dijkstra_fibonacci_unsafe(0, graph.len() - 1, graph))),
        );

        // Pairing heap: Dijkstra over same adjacency list
        group.bench_with_input(BenchmarkId::new("pairing", name), &adj_list, |b, graph| {
            b.iter(|| black_box(dijkstra_pairing(0, graph.len() - 1, graph)))
        });

        // Radix heap: Dijkstra over same adjacency list
        group.bench_with_input(BenchmarkId::new("radix", name), &adj_list, |b, graph| {
            b.iter(|| black_box(dijkstra_radix(0, graph.len() - 1, graph)))
        });

        // Dial's algorithm: Dijkstra over same adjacency list
        group.bench_with_input(BenchmarkId::new("dial", name), &adj_list, |b, graph| {
            b.iter(|| black_box(dijkstra_dial(0, graph.len() - 1, graph)))
        });

        // Delta-stepping: Dijkstra over same adjacency list
        group.bench_with_input(BenchmarkId::new("delta", name), &adj_list, |b, graph| {
            b.iter(|| black_box(dijkstra_delta(0, graph.len() - 1, graph)))
        });

        // Parallel Delta-stepping over same adjacency list
        group.bench_with_input(
            BenchmarkId::new("delta_par", name),
            &adj_list,
            |b, graph| b.iter(|| black_box(dijkstra_delta_parallel(0, graph.len() - 1, graph))),
        );
    }

    group.finish();
}

// Benchmark comparing binary heap vs Fibonacci heap
fn benchmark_heap_comparison(c: &mut Criterion) {
    let mut group = c.benchmark_group("heap_comparison");

    // Test with different graph sizes and densities
    let test_cases = vec![
        (500, 0.1, "sparse_500"),
        (1000, 0.1, "sparse_1000"),
        (500, 0.3, "dense_500"),
        (1000, 0.3, "dense_1000"),
    ];

    for (nodes, density, name) in test_cases {
        let graph = generate_test_graph_with_seed(nodes, density, false, Some(42));
        let graph_refs: Vec<&str> = graph.iter().map(|s| s.as_str()).collect();

        // Build adjacency list for direct Dijkstra calls using the shared parser
        let parsed =
            parse_graph(&graph_refs, true).expect("Failed to parse generated graph for benchmark");
        let adj_list = parsed.graph;

        // Benchmark binary heap over the same pre-built adjacency list
        group.bench_with_input(
            BenchmarkId::new("binary_heap", name),
            &adj_list,
            |b, graph| b.iter(|| black_box(dijkstra_binary(0, graph.len() - 1, graph))),
        );

        // Benchmark Fibonacci heap
        group.bench_with_input(
            BenchmarkId::new("fibonacci_heap", name),
            &adj_list,
            |b, graph| b.iter(|| black_box(dijkstra_fibonacci(0, graph.len() - 1, graph))),
        );

        // Benchmark Pairing heap
        group.bench_with_input(
            BenchmarkId::new("pairing_heap", name),
            &adj_list,
            |b, graph| b.iter(|| black_box(dijkstra_pairing(0, graph.len() - 1, graph))),
        );

        // Benchmark Radix heap
        group.bench_with_input(
            BenchmarkId::new("radix_heap", name),
            &adj_list,
            |b, graph| b.iter(|| black_box(dijkstra_radix(0, graph.len() - 1, graph))),
        );
    }

    group.finish();
}

fn benchmark_fibonacci_heap_comparison(c: &mut Criterion) {
    let mut group = c.benchmark_group("fibonacci_heap_comparison");

    let test_cases = vec![
        (500, 0.1, "sparse_500"),
        (1000, 0.1, "sparse_1000"),
        (500, 0.3, "dense_500"),
        (1000, 0.3, "dense_1000"),
    ];

    for (nodes, density, name) in test_cases {
        let graph = generate_test_graph_with_seed(nodes, density, false, Some(42));
        let graph_refs: Vec<&str> = graph.iter().map(|s| s.as_str()).collect();

        // Build adjacency list using the shared parser
        let parsed =
            parse_graph(&graph_refs, true).expect("Failed to parse generated graph for benchmark");
        let adj_list = parsed.graph;

        // Verify all implementations produce the same result
        let res_safe = dijkstra_fibonacci(0, adj_list.len() - 1, &adj_list);
        let res_unsafe = dijkstra_fibonacci_unsafe(0, adj_list.len() - 1, &adj_list);
        let res_pairing = dijkstra_pairing(0, adj_list.len() - 1, &adj_list);
        let res_radix = dijkstra_radix(0, adj_list.len() - 1, &adj_list);
        let res_dial = dijkstra_dial(0, adj_list.len() - 1, &adj_list);
        let res_delta = dijkstra_delta(0, adj_list.len() - 1, &adj_list);
        let res_delta_par = dijkstra_delta_parallel(0, adj_list.len() - 1, &adj_list);

        // Different heaps may produce different (but equally optimal) paths.
        // We only require the total distance to match.
        assert_eq!(
            res_unsafe.1, res_safe.1,
            "Distance mismatch for {} (unsafe vs safe)",
            name
        );
        assert_eq!(
            res_pairing.1, res_safe.1,
            "Distance mismatch for {} (pairing vs safe)",
            name
        );
        assert_eq!(
            res_radix.1, res_safe.1,
            "Distance mismatch for {} (radix vs safe)",
            name
        );
        assert_eq!(
            res_dial.1, res_safe.1,
            "Distance mismatch for {} (dial vs safe)",
            name
        );
        assert_eq!(
            res_delta.1, res_safe.1,
            "Distance mismatch for {} (delta vs safe)",
            name
        );
        assert_eq!(
            res_delta_par.1, res_safe.1,
            "Distance mismatch for {} (delta_par vs safe)",
            name
        );

        // Benchmark unsafe (raw pointers) version
        group.bench_with_input(
            BenchmarkId::new("unsafe_raw_pointers", name),
            &adj_list,
            |b, graph| b.iter(|| black_box(dijkstra_fibonacci_unsafe(0, graph.len() - 1, graph))),
        );

        // Benchmark safe (Rc<RefCell>) version
        group.bench_with_input(
            BenchmarkId::new("safe_rc_refcell", name),
            &adj_list,
            |b, graph| b.iter(|| black_box(dijkstra_fibonacci(0, graph.len() - 1, graph))),
        );

        // Benchmark Pairing heap
        group.bench_with_input(
            BenchmarkId::new("pairing_heap", name),
            &adj_list,
            |b, graph| b.iter(|| black_box(dijkstra_pairing(0, graph.len() - 1, graph))),
        );

        // Benchmark Radix heap
        group.bench_with_input(
            BenchmarkId::new("radix_heap", name),
            &adj_list,
            |b, graph| b.iter(|| black_box(dijkstra_radix(0, graph.len() - 1, graph))),
        );

        // Benchmark Dial's algorithm
        group.bench_with_input(BenchmarkId::new("dial", name), &adj_list, |b, graph| {
            b.iter(|| black_box(dijkstra_dial(0, graph.len() - 1, graph)))
        });

        // Benchmark Delta-stepping
        group.bench_with_input(BenchmarkId::new("delta", name), &adj_list, |b, graph| {
            b.iter(|| black_box(dijkstra_delta(0, graph.len() - 1, graph)))
        });

        // Benchmark parallel Delta-stepping
        group.bench_with_input(
            BenchmarkId::new("delta_par", name),
            &adj_list,
            |b, graph| b.iter(|| black_box(dijkstra_delta_parallel(0, graph.len() - 1, graph))),
        );
    }

    group.finish();
}

criterion_group!(
    benches,
    benchmark_dijkstra_algorithm,
    benchmark_different_densities,
    benchmark_real_world_graphs,
    benchmark_directed_vs_undirected,
    benchmark_directed_different_sizes
);

// Reference benchmark group for quick checks
criterion_group!(reference, benchmark_reference);

// Heap comparison benchmark group
criterion_group!(
    heap_compare,
    benchmark_heap_comparison,
    benchmark_fibonacci_heap_comparison
);

// End-to-end benchmark group (parse + search for every implementation)
criterion_group!(end_to_end, benchmark_end_to_end);

// The randomized showcase (single ~2 GB large case) lives in its own bench
// target, `delta_showcase`, so it only runs under `cargo bench` and never
// during `cargo test --all-targets`.
criterion_main!(benches, reference, heap_compare, end_to_end);
