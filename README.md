# Weighted Path

A Rust library for finding shortest paths in weighted graphs using Dijkstra's algorithm with multiple heap implementations. Includes a command-line tool for convenience.

## Description

This library provides multiple implementations of Dijkstra's shortest path algorithm, allowing you to choose the optimal heap data structure for your use case. The library supports both directed and undirected graphs with positive edge weights.

## Library Usage

Add this to your `Cargo.toml`:

```toml
[dependencies]
weighted_path = "0.7"
```

### Basic Example

```rust
use weighted_path::dijkstra;

// Parse graph from lines
let lines = vec![
    "4",
    "A", "B", "C", "D",
    "A|B|2",
    "C|B|11",
    "C|D|3",
    "B|D|2",
];

// Find shortest path using binary heap (default)
let (path, distance) = dijkstra::find_shortest_path(lines.clone())
    .expect("Failed to parse graph");

println!("Path: {}, Distance: {:?}", path, distance);
// Output: Path: A-B-D, Distance: Some(4)
```

### Using Different Heap Implementations

```rust
use weighted_path::delta;
use weighted_path::dijkstra;

let lines = vec![/* ... */];

// Binary heap (default, good general-purpose choice)
let (path, distance) = dijkstra::find_shortest_path(lines.clone())?;

// Fibonacci heap (faster for dense graphs)
let (path, distance) = dijkstra::find_shortest_path_fibonacci(lines.clone())?;

// Unsafe Fibonacci heap (fastest, uses unsafe code)
let (path, distance) = dijkstra::find_shortest_path_fibonacci_unsafe(lines.clone())?;

// Pairing heap (often faster than Fibonacci in practice)
let (path, distance) = dijkstra::find_shortest_path_pairing(lines.clone())?;

// Radix heap (excellent for integer weights)
let (path, distance) = dijkstra::find_shortest_path_radix(lines.clone())?;

// Dial's algorithm (optimal for small integer weights)
let (path, distance) = dijkstra::find_shortest_path_dial(lines.clone())?;

// Delta-stepping (bucket-based, parallelisable; its own module — it is a
// shortest-path algorithm in its own right rather than a Dijkstra heap variant)
let (path, distance) = delta::find_shortest_path_delta(lines.clone())?;

// Parallel Delta-stepping (shared-memory, rayon-based)
let (path, distance) = delta::find_shortest_path_delta_parallel(lines.clone())?;
```

### Parsing and Using the Low-Level API

For more control, you can parse the graph yourself and then call the underlying Dijkstra functions:

```rust
use weighted_path::dijkstra;

// Start with graph in string format
let graph_str = "4
A
B
C
D
A|B|2
C|B|11
C|D|3
B|D|2";

let lines: Vec<&str> = graph_str.lines().collect();

// Parse the graph (bidirectional/undirected)
let parsed = dijkstra::parse_graph(&lines, true)
    .expect("Failed to parse graph");

// Now you have access to:
// - parsed.graph: adjacency list Vec<Vec<(usize, u32)>>
// - parsed.nodes_reverse: HashMap<usize, &str> mapping indices to node names

// Find shortest path from first node (index 0) to last node (index 3)
let (path_indices, distance) = dijkstra::dijkstra_binary(0, 3, &parsed.graph);

// Convert path indices back to node names
let path_names: Vec<&str> = path_indices
    .iter()
    .map(|&idx| *parsed.nodes_reverse.get(&idx).unwrap())
    .collect();

println!("Path: {:?}, Distance: {:?}", path_names, distance);
// Output: Path: ["A", "B", "D"], Distance: Some(4)
```

### Low-Level API with Pre-built Graph

You can also use the heap-specific Dijkstra functions directly with a pre-built adjacency list, e.g. using the `dijkstra_binary` function:

```rust
use weighted_path::dijkstra;

// Build adjacency list: graph[u] contains (v, weight) edges
let graph = vec![
    vec![(1, 2), (2, 5)],  // Node 0 -> Node 1 (weight 2), Node 0 -> Node 2 (weight 5)
    vec![(2, 1), (3, 3)],  // Node 1 -> Node 2 (weight 1), Node 1 -> Node 3 (weight 3)
    vec![(3, 2)],          // Node 2 -> Node 3 (weight 2)
    vec![],                 // Node 3 (no outgoing edges)
];

// Find shortest path from node 0 to node 3
let (path, distance) = dijkstra::dijkstra_binary(0, 3, &graph);
// path: [0, 1, 3]
// distance: Some(5)
```

### Directed Graphs

```rust
use weighted_path::dijkstra;

let lines = vec![/* ... */];

// Process as directed graph (edges are one-way only)
let (path, distance) = dijkstra::find_shortest_path_directed(lines, false)?;

// Process as undirected graph (edges are bidirectional)
let (path, distance) = dijkstra::find_shortest_path_directed(lines, true)?;
```

### Generic Dijkstra Function

For maximum flexibility, use the generic `dijkstra` function with any heap implementing the `PriorityQueue` trait:

```rust
use weighted_path::dijkstra;
use weighted_path::radix::RadixHeap;

// Build adjacency list: graph[u] contains (v, weight) edges
let graph = vec![
    vec![(1, 2), (2, 5)],  // Node 0 -> Node 1 (weight 2), Node 0 -> Node 2 (weight 5)
    vec![(2, 1), (3, 3)],  // Node 1 -> Node 2 (weight 1), Node 1 -> Node 3 (weight 3)
    vec![(3, 2)],          // Node 2 -> Node 3 (weight 2)
    vec![],                 // Node 3 (no outgoing edges)
];

// Use generic dijkstra with a RadixHeap
let mut heap = RadixHeap::new();
let (path, distance) = dijkstra::dijkstra(0, 3, &graph, heap);

assert_eq!(path, vec![0, 1, 3]);
assert_eq!(distance, Some(5));
```

## Command-Line Tool

The library includes a command-line binary for convenience and experimentation:

### Building the Binary

```bash
cargo build --release
```

### Running the Binary

```bash
cargo run --bin weighted_path <input_file>
```

Or using the compiled binary:

```bash
./target/release/weighted_path <input_file>
```

By default, the binary uses the **binary heap** implementation of Dijkstra.

**Note:** The command-line tool is primarily intended for testing, benchmarking, and experimentation. For production use, prefer the library API shown above.

### Selecting the Dijkstra / heap implementation (lab mode)

The binary exposes a "lab mode" flag that lets you choose which
underlying Dijkstra / heap implementation to use. This is mainly intended for
experimentation, benchmarking, and regression checks; for typical one-off runs
you will not notice a visible difference, because **file I/O and graph parsing
dominate the total runtime**.

Usage:

```bash
weighted_path [--heap <binary|bin|fib|fib-unsafe|pairing|pair|radix|dial|delta|delta-par>] <input_file>
```

- `binary` / `bin`: Standard binary-heap Dijkstra (default).
- `fib`: Fibonacci heap (`dijkstra_fibonacci`, `Rc<RefCell>`-based).
- `fib-unsafe`: Unsafe Fibonacci heap (`dijkstra_fibonacci_unsafe`, raw pointers).
- `pairing` / `pair`: Pairing heap (`dijkstra_pairing`).
- `radix`: Radix heap (`dijkstra_radix`).
- `dial`: Dial's algorithm (`dijkstra_dial`, bucket-based).
- `delta`: Delta-stepping (`delta::dijkstra_delta`, bucket-based).
- `delta-par`: Parallel Delta-stepping (`delta::dijkstra_delta_parallel`, rayon-based).

Examples:

```bash
# Default (binary heap)
weighted_path graph.txt

# Explicit binary heap
weighted_path --heap binary graph.txt

# Fibonacci heap
weighted_path --heap fib graph.txt

# Unsafe Fibonacci heap
weighted_path --heap fib-unsafe graph.txt

# Pairing heap
weighted_path --heap pairing graph.txt

# Radix heap
weighted_path --heap radix graph.txt

# Dial's algorithm
weighted_path --heap dial graph.txt

# Delta-stepping
weighted_path --heap delta graph.txt

# Parallel Delta-stepping
weighted_path --heap delta-par graph.txt
```

## Input Format

The input file should follow this format:

1. **First line**: Number of nodes (N) as a positive integer.
2. **Next N lines**: Node names (one per line).
3. **Remaining lines**: Edges in the format `node1|node2|weight`.
   - `node1` and `node2` are node names (must match nodes defined above).
   - `weight` is a non-negative integer representing the edge weight.
   - Edges are bidirectional.

### Example Input

```text
4
A
B
C
D
A|B|2
C|B|11
C|D|3
B|D|2
```

## Output Format

The library functions return a tuple `(path_string, distance)` where:

- `path_string` is a dash-separated string of node names (e.g., `"A-B-D"`), or `"-1"` if no path exists.
- `distance` is an `Option<u32>` containing the total shortest-path distance, or `None` if no path exists.

The command-line tool outputs the path string followed by the total distance in parentheses, or `-1` if no path exists.

### Example Output

```text
A-B-D (weight: 4)
```

This means the shortest path from node `A` to node `D` goes through node `B` and has total
weight `4`.

## Running Tests

```bash
cargo test --lib
```

This runs unit tests, including file-based test cases in `testdata/` (when present).

## Algorithm

The library implements Dijkstra's algorithm to find shortest paths:

1. Parse the graph and build an adjacency list.
2. Use Dijkstra's algorithm to find the shortest path from the source node to the target node and
   compute its total distance.
3. Return the path as a vector of node indices together with the total distance, or `None` if no
   path exists. The high-level helper functions format this as a dash-separated string.

## Edge Cases

- **Single node**: Returns the node name itself with distance 0 (e.g. `A (weight: 0)`).
- **No path exists**: Returns `-1`.
- **Empty input**: Returns `-1`.
- **Zero nodes**: Returns `-1`.

## Test Data

Test cases are located in the `testdata/` directory:

- `input0.txt` through `input18.txt`: Test input files.
- `output0.txt` through `output18.txt`: Expected output files.

## Error Handling

The library validates input and returns `Result` types with clear error messages for:

- Invalid number format.
- Missing nodes in edge definitions.
- Malformed edge lines.
- Duplicate node names.
- Empty or invalid graph structure.

The command-line tool additionally handles:

- Missing command-line arguments.
- File not found or unreadable.

## Benchmarking

The project includes benchmarking support using Criterion.rs to measure performance across different graph sizes, edge densities, and heap impls.

### Generating Test Graphs

A graph generator utility is included to create large graphs for benchmarking.

**Graph Generator Usage:**

```bash
cargo run --bin generate_graph <num_nodes> [edge_density] [output_file] [--directed] [--min-weight <W>] [--max-weight <W>] [--seed <S>]
```

- `num_nodes`: Number of nodes in the graph (required).
- `edge_density`: Probability of edge between nodes (0.0-1.0, default: 0.1).
- `output_file`: Output file path (default: stdout).
- `--directed`: Generate a directed graph (default: undirected/bidirectional).
- `--min-weight <W>`: Lower bound for edge weights (default: 1).
- `--max-weight <W>`: Upper bound for edge weights, min..=W (default: 100). Use
  large values to exercise graph families with huge distance ranges.
- `--seed <S>`: Seed the RNG for byte-for-byte reproducible output (default:
  random). Useful for reproducing benchmark runs and pathological cases.

**Examples:**

```bash
# Generate undirected graph with 1000 nodes
cargo run --bin generate_graph 1000 0.1 large_graph.txt

# Generate directed graph with 500 nodes
cargo run --bin generate_graph 500 0.1 directed_graph.txt --directed
```

**Note on Directed vs Undirected:**

- **Default behaviour**: By default, edges are treated as bidirectional (undirected). When an edge `A|B|w` is specified, both `A→B` and `B→A` are created with weight `w`.
- **Directed graphs**: The `find_shortest_path_directed` function accepts a `bidirectional` boolean parameter. When `false`, edges are one-way only (A→B exists, but B→A does not unless explicitly specified).
- **Input format**: The same input can be processed as either directed or undirected by using `find_shortest_path_directed(lines, bidirectional)`. If a directed graph is processed with `bidirectional=true`, reverse edges will be created.
- **Benchmarking**: This allows testing the same graph structure in both modes for fair performance comparison. The benchmark suite includes a `directed_vs_undirected` benchmark that tests the same graph with both settings.
- **Performance**: Directed graphs typically have fewer edges (only forward direction), while undirected graphs have symmetric edges. The same input processed as undirected will have more edges and may be slightly slower.

### Running Benchmarks

```bash
# Run all benchmarks (long: expect ~1 h; the delta_bench target adds
# ~3 min and holds ~2 GB during its run)
cargo bench

# Run the main bench target (all groups)
cargo bench --bench dijkstra_bench

# Run one group (a regex matched against benchmark IDs, e.g. "group/param/impl")
cargo bench --bench dijkstra_bench -- reference

# Run only some implementations within a group
cargo bench --bench dijkstra_bench -- '^reference/delta/'
cargo bench --bench dijkstra_bench -- '^reference/dial/'

# Quick pass with a smaller sample size and shorter warm-up
cargo bench --bench dijkstra_bench -- reference --sample-size 10 --warm-up-time 0.5

# List all benchmark IDs without running them
cargo bench --bench dijkstra_bench -- --list

# Record a baseline, then compare later runs against it
cargo bench --bench dijkstra_bench -- reference --save-baseline v0.7.0
cargo bench --bench dijkstra_bench -- reference --baseline v0.7.0

# The randomized Delta-stepping showcase lives in its own bench target
# (~2 GB in memory; skipped automatically under `cargo test --all-targets`)
cargo bench --bench delta_bench

# Pin the showcase's random seed for apples-to-apples before/after runs
WEIGHTED_PATH_BENCH_SEED=12345 cargo bench --bench delta_bench
```

Groups (rough per-group cost, on a recent laptop):

- `reference` (~2 min): fixed-seed 500/1000-node graphs, all implementations on
  a pre-built adjacency list — the quick, stable health check.
- `end_to_end` (~1 min): the same fixed-seed graphs, but every implementation
  goes through the public line-based API (parse + search), so parsing cost is
  included equally. Parsing dominates these timings.
- `dijkstra_algorithm` (~15 min): end-to-end (parse + solve) at 10–2000 nodes.
- `edge_density`, `directed_vs_undirected`, `directed_graphs`: density and
  directionality studies.
- `heap_comparison`, `fibonacci_heap_comparison`: full heap-vs-heap matrices on
  pre-built adjacency lists, including distance cross-checks between
  implementations.
- `delta_bench` (separate target, ~3 min + ~2 GB): a single large case — a
  freshly generated random-seed graph at **20k nodes** (weights 1..=100), all
  implementations on a pre-built adjacency list. Chosen (from a five-case
  experiment) as the scenario in which Delta-stepping wins. Each run exercises
  a *different*
  instance by default, which helps surface worst cases; the seed is printed on
  every run, and `WEIGHTED_PATH_BENCH_SEED=<S>` pins it for reproducible
  comparisons. An interesting result can be reproduced exactly with
  `generate_graph --seed <S>` and analysed with the `delta_sweep` example.
  Implementations are cross-checked against the binary heap on every random
  instance.

Baseline comparisons (`--baseline`) are only apples-to-apples for groups with
fixed inputs (`reference`, `heap_comparison`, …); `randomized` numbers
vary per run by design — pin the seed with `WEIGHTED_PATH_BENCH_SEED` for
before/after comparisons, and investigate outliers via the logged seed instead.
Results, including HTML reports, are written to `target/criterion/`.

The benchmarks test:

- **Graph parsing performance** across different graph sizes (10, 50, 100, 500, 1000 nodes).
- **Dijkstra algorithm performance** across different graph sizes (10, 50, 100, 500, 1000, 2000 nodes).
- **Edge density impact** on performance (0.01, 0.05, 0.1, 0.2, 0.5 density with 500 nodes).
- **Directed vs Undirected graphs** comparison: Same graph structure tested with `bidirectional=true` (undirected) and `bidirectional=false` (directed) for fair comparison.
- **Directed graph performance** across different sizes (100, 500, 1000 nodes).
- **Real-world graph performance** using actual test files.
- **Randomised graphs** (`delta_bench` bench target): a single large case —
  a freshly generated random-seed graph at 20k nodes (weights 1..=100), the
  scenario in which Delta-stepping wins. Different
  instances on every run help surface worst cases; the seed is printed on each
  run (and can be pinned via `WEIGHTED_PATH_BENCH_SEED`) so an interesting
  result can be reproduced exactly with `generate_graph --seed`. Every
  implementation is also cross-checked against the binary heap on each random
  instance, making every run a randomized correctness test as well.

Benchmark results are saved in `target/criterion/` and include HTML reports with detailed statistics and graphs.

### Performance Characteristics

The current implementation uses:

- **Adjacency list**: O(V + E) space complexity where V is vertices and E is edges (much better for sparse graphs).
- **Dijkstra's algorithm**: O((V + E) log V) time complexity with binary heap.
- **Binary heap priority queue**: Used for efficient minimum distance extraction.
- **Efficient priority queue**: Uses `Reverse` wrapper to convert BinaryHeap (max-heap) into a min-heap (zero-cost in release builds).

### Advanced Heap Implementations

**Multiple heap implementations are available:**

- **Binary heap** (`dijkstra_binary`): Standard implementation, good general-purpose choice.
- **Fibonacci heap** implementations:
  - `dijkstra_fibonacci`: `Rc<RefCell>`-based heap (memory-safe but slower).
  - `dijkstra_fibonacci_unsafe`: raw-pointer heap (fastest, but uses `unsafe`).
- **Pairing heap** (`dijkstra_pairing`): Simpler than Fibonacci, often faster in practice.
- **Radix heap** (`dijkstra_radix`): Specialized for non-decreasing integer keys, excellent for Dijkstra's algorithm.
- **Dial's algorithm** (`dijkstra_dial`): Bucket-based algorithm optimised for small integer edge weights (1..=100). Very efficient for dense graphs.
- **Delta-stepping** (`delta::dijkstra_delta`): Bucket-based variant (Meyer & Sanders, 2003) that splits edges into light (weight < Δ) and heavy (weight ≥ Δ) classes. The bucket structure is what makes Dijkstra amenable to parallelisation. The bucket width **adapts dynamically** during the run: it starts at the finest granularity (Δ = 1 — Dial-like behaviour, optimal for small-diameter graphs) and doubles when phases pass with little work (huge distance ranges) or halves on excessive in-bucket cascades. A fixed width can be pinned via `delta::dijkstra_delta_with_delta`.
- **Parallel Delta-stepping** (`delta::dijkstra_delta_parallel`): Shared-memory parallel variant on rayon. The current bucket is drained in parallel *rounds* (lock-free CAS relaxation on packed `(distance, predecessor)` atomic words, per-task insertion buffers merged at the round boundary, which acts as the barrier); heavy edges are relaxed in a second parallel pass. Batches below a size threshold are relaxed sequentially. Distances are deterministic; paths may differ from the sequential variant on ties. The width adapts like the sequential variant (or is pinned via `delta::dijkstra_delta_parallel_with_delta`).

**Complexity:**

- Binary heap: O((V + E) log V).
- Fibonacci heap: O(E + V log V) amortized.
- Pairing heap: O(E + V log V) amortized.
- Radix heap: O(E + V log C) amortized, where C is the key range (for integer keys).
- Dial's algorithm: O(V + E + C), where C is the maximum distance. Optimal when C is small compared to V log V.
- Delta-stepping: O(V + E + C/Δ) bucket operations plus the relaxation work, where Δ is the bucket width. Sequential baseline; designed for parallel extension. Bucket memory is bounded by a fixed cap plus the number of *occupied* buckets — never by the distance range, so huge edge weights cannot inflate it.

**Performance characteristics:**

- Fibonacci and Pairing heaps provide significant speedups on dense graphs.
- Pairing heap often outperforms Fibonacci heap in practice due to lower constant factors.
- The unsafe Fibonacci variant is fastest but requires careful memory management.
- Radix heap: its O(E + V log C) complexity favours *large* key ranges; with small bounded weight ranges it was measured to degrade super-linearly at scale — see the scaling plots below (under audit investigation).
- Dial's algorithm excels with small integer edge weights and dense graphs. Its bucket-based approach avoids priority queue overhead, making it competitive with or faster than advanced heap structures for this use case.
- Sequential Delta-stepping with the adaptive width sits in the leading performance pack on small graphs: on the reference cases it is on par with the binary heap on the sparse graph and ~2.4× faster on the dense one — the fastest implementation measured there. On the 20k-node showcase instance it is ~10× faster than the binary heap and ~6× faster than Dial's algorithm (single pinned-seed instance; early termination benefits depend on how far the target is from the source). The width stays at Δ = 1 on these small-diameter graphs, which measurements show is optimal there; at Δ = 1 the in-bucket light pass is skipped entirely (no edge can weigh less than 1), removing a full edge scan. Larger fixed widths cause redundant in-bucket cascades that grow super-linearly with scale (the original average-edge-weight default was measured at 20–40× *slower* than the binary heap on 10k–20k-node graphs — the adaptive selector exists to make that failure mode impossible by default).
- Parallel Delta-stepping is slower than the sequential variant at small scales (fixed machinery overhead, batches below the parallel threshold) but still ahead of the binary heap on the dense reference case (~1.7×). On the 20k-node showcase instance it is ~3× faster than the binary heap and ~2× faster than Dial's algorithm — but note that the early-exit optimisation shrinks the phase count so much that the *sequential* variant is currently the fastest implementation measured at that scale (the per-phase parallel machinery no longer pays off there). On sparse graphs (m ≈ 2–3n) the parallel variant also loses to the sequential one across thread counts.
- The `delta_sweep` example reproduces these comparisons and sweeps the bucket width: `cargo run --release --example delta_sweep -- <graph.txt> [...]`.

For very large graphs, measure rather than assume: the bucket-based
implementations (Dial, Delta-stepping) and the unsafe Fibonacci heap are the
strongest performers in our benchmarks, and the winner is workload-dependent
(distance range, target distance, density).

**Summary of benchmark results (indicative):**

These numbers come from the Criterion benchmark suite in this repository and are
intended as an order-of-magnitude guide rather than exact guarantees. All
implementations run on the same pre-built adjacency list, so the ratios are
algorithm-vs-algorithm (parsing is timed separately in the `end_to_end` group,
where it dominates: ~1.4 ms parse+solve vs ~23 µs solve-only on the sparse case):

| **Graph type**        | **Nodes** | **Density** | **Binary heap (baseline)** | **Fib heap (`fib`)** | **Unsafe Fib heap (`fib-unsafe`)** | **Pairing heap (`pairing`)** | **Radix heap (`radix`)** | **Dial's algorithm (`dial`)** | **Delta-stepping (`delta`)** | **Parallel Delta (`delta-par`)** |
|-----------------------|-----------|-------------|----------------------------|----------------------|------------------------------------|------------------------------|--------------------------|-------------------------------|------------------------------|----------------------------------|
| Sparse graph          | 500       | 0.1         | 1× (median ~23 µs)         | ~10.6× slower        | ~3.0× slower                       | ~5.6× slower                 | ~2.2× slower             | ≈ tied                        | ≈ tied                       | ~1.4× slower                     |
| Dense graph           | 1000      | 0.3         | 1× (median ~143 µs)        | ~3.0× slower         | ~1.2× faster                       | ~2.8× slower                 | ~1.1× faster             | ~1.8× faster                  | ~2.4× faster                 | ~1.7× faster                     |

At these small scales binary, Dial and the Delta variants form the leading pack;
the Fibonacci and pairing heaps pay for their complexity on such small inputs.
Note that the Delta columns benefit from early termination (the run stops as
soon as the target's distance is provably final); the binary heap early-exits
on target extraction as well, so the comparison stays apples-to-apples. The
parallel variant still pays its fixed machinery overhead at these scales
without crossing the parallel-batch threshold. The picture
changes with scale — see below.

The Delta-stepping columns were measured with the adaptive bucket width in a
separate benchmark run and are indicative only. At larger scales the picture
shifts again: on 10k–20k-node generated graphs the parallel variant is ~2×
faster than the binary heap and on par with Dial's algorithm (sometimes ahead,
depending on the instance). And on
dense graphs with a huge weight range (1..=100k; distances stay modest because
low-weight paths are abundant) the ordering changes yet again — the binary
heap was fastest in our sweep. On such edge-dominated inputs Delta-stepping's
two-pass edge scan (~2× edge visits) is the main handicap; see the
light/heavy edge pre-partitioning idea in `ROADMAP.md`. There is no universal
winner; pick per workload and measure.

Exact timings may vary by machine and compiler version; for precise numbers,
run the benchmarks locally:

```bash
cargo bench --bench dijkstra_bench -- reference
```

Criterion will generate detailed HTML reports (including plots) under
`target/criterion/`, which you can open in a browser for full performance
breakdowns.

### Measured Scaling (Plots)

The plots below come from the `perf_sweep` example: for every sweep point it
generates a fixed-seed random graph, parses it once, and times every
implementation on the pre-built adjacency list (median of repeated runs,
1 warm-up). The target is the BFS-farthest node from the source, so every
implementation settles essentially the whole graph; density and weight-range
points are medians over three seeds. Distances are cross-checked against the
binary heap on every point, so every run doubles as a randomized correctness
test. Measured on one Apple M1 Pro — absolute times are machine-dependent;
the shapes and ratios are what matter. Reproduce with:

```bash
cargo run --release --example perf_sweep -- all
gnuplot scripts/perf_plots.gp
```

![Time vs graph size](assets/size_sweep.svg)

*Time vs graph size (density 0.1, weights 1..=100, log–log).* The bucket-based
implementations and the binary heap form the leading pack; parallel
Delta-stepping takes over at scale. The radix heap degrades super-linearly on
these bounded-weight graphs (253 ms vs 14 ms for the binary heap at 20k
nodes) — under audit investigation.

![Time vs edge density](assets/density_sweep.svg)

*Time vs edge density (n = 2000, weights 1..=100, log y).* Times grow
sub-linearly with density and the curves are intentionally *not* smoothed
into monotonicity: on denser graphs the diameter shrinks, so even the
farthest target sits geodesically close and every implementation terminates
early — a real effect of target queries, not measurement noise.

![Time vs weight range](assets/weight_sweep.svg)

*Time vs maximum edge weight (n = 1000, density 0.05, log–log).* The
heap-based variants are flat (their cost depends on comparisons, not key
magnitude). Dial's algorithm grows linearly with the distance range and
disappears past its 10M bucket guard (`nan`); the adaptive Delta-stepping
variants grow far more slowly because the bucket width widens with the
range. The radix heap shows the opposite sensitivity: it is fast for large
ranges but pathological for tiny ones (13× slower than the binary heap at
weights 1..=10).

![Thread scaling](assets/thread_sweep.svg)

*Thread scaling (n = 20 000, density 0.1, weights 1..=100).* Parallel
Delta-stepping improves ~2.4× from one to eight threads but stays above the
sequential variant, whose per-phase machinery cost the parallel round
structure does not amortise at this workload (sparse per-phase batches below
the parallel threshold; see `ROADMAP.md`).

## Module Layout

- `src/dijkstra/`: Core Dijkstra implementation and heap-specific wrappers.
  - `mod.rs`: Generic `dijkstra<Q: PriorityQueue>` function (works with any heap).
  - `heap_trait.rs`: `PriorityQueue` trait for abstracting over heap implementations.
  - `binary.rs`: Binary heap wrapper (`dijkstra_binary`).
  - `fib.rs`: Fibonacci heap wrapper (`dijkstra_fibonacci`).
  - `fib_unsafe.rs`: Unsafe Fibonacci heap wrapper (`dijkstra_fibonacci_unsafe`).
  - `pairing.rs`: Pairing heap wrapper (`dijkstra_pairing`).
  - `radix.rs`: Radix heap wrapper (`dijkstra_radix`).
  - `dial.rs`: Dial's algorithm wrapper (`dijkstra_dial`).
  - Also contains graph parsing, validation, and tests.
- `src/fibonacci/`: Fibonacci heap implementations.
  - `heap.rs`: `Rc<RefCell>`-based heap (`Node`, `FibonacciHeap`).
  - `heap_unsafe.rs`: unsafe heap (`UnsafeNode`, `UnsafeFibonacciHeap`).
- `src/pairing/`: Pairing heap implementation.
  - `heap.rs`: pairing heap (`Node`, `PairingHeap`).
- `src/radix/`: Radix heap implementation.
  - `heap.rs`: radix heap (`RadixHeap`, `RadixHandle`).
- `src/dial/`: Dial's algorithm implementation.
  - `heap.rs`: bucket-based heap (`DialHeap`, `DialHandle`).
- `src/delta.rs`: Delta-stepping — a shortest-path algorithm in its own right
  rather than a Dijkstra heap variant. Sequential (`dijkstra_delta`,
  `dijkstra_delta_with_delta`) and parallel (`dijkstra_delta_parallel`,
  `dijkstra_delta_parallel_with_delta`, rayon-based) implementations, plus the
  `find_shortest_path_delta*` helpers.

**Architecture:**

The project uses a trait-based design where all heap types implement the `PriorityQueue` trait, allowing a single generic Dijkstra implementation to work with any heap type.

## Correctness, bugs, and security

This project aims to be **correct and well-tested**, but it is still an experimental “lab”
for comparing heap implementations.

- **Correctness**: All heaps are exercised by unit tests and cross-checked in benchmarks so
  that they produce the same shortest-path **distance** on the same graphs. The unsafe
  Fibonacci heap is kept in sync with the safe variant via these tests.
- **Bugs**: If you find a bug (wrong path, wrong distance, panic, etc.), please open an
  issue with:
  - the exact input file (or a minimal reproducer),
  - which heap you were using (`--heap` value),
  - the observed output and the expected one.
  This makes it much easier to reproduce and fix the problem.
- **Security**: The code is intended for offline graph experiments, not for processing
  untrusted input in production services. There is an `unsafe` Fibonacci heap implementation;
  it is tested and benchmarked, but should be treated with the usual care that any `unsafe`
  code deserves.

If you believe you have found a **security-relevant** issue, please avoid posting full
exploits publicly; instead, report the details privately (for example via the repository’s
security contact or a private issue if available).
