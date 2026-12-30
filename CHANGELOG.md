# Changelog

All notable changes to this project will be documented in this file.

The format is loosely inspired by [Keep a Changelog](https://keepachangelog.com/),
and the project follows Semantic Versioning.

## [Unreleased]

## [0.7.4] - 2026-12-31

### Fixed

- Switch to black background, noenhanced output, and png format for performance plots.

## [0.7.3] - 2026-12-30

### Added

- **Performance scaling plots in the README** (`assets/*.png`, rendered by
  `scripts/perf_plots.gp` with gnuplot/pngcairo): time vs graph size, vs
  edge density, vs weight range, and parallel thread scaling. Data comes
  from the new `perf_sweep` example — fixed-seed generated graphs, pre-built
  adjacency lists, median of repeated runs with a BFS-farthest target so
  scaling is not confounded by early termination, distances cross-checked
  against the binary heap on every point. The plots make the radix heap's
  super-linear degradation on small weight ranges and Dial's distance-range
  blow-up (including its 10M bucket guard) directly visible.

## [0.7.2] - 2026-12-30

### Fixed

- Delta-stepping bucket storage no longer grows with the distance range.
  Previously the buckets were a dense `Vec` indexed by the absolute bucket
  number, so a single huge edge weight at Δ = 1 allocated one empty bucket
  header (~24 bytes) per distance unit before the adaptive width ever had a
  chance to widen: a weight of 10⁸ implied ~2.4 GB, a weight near u32::MAX
  far more — an availability/OOM risk for perfectly legal weights. Buckets
  now live in a small dense array (indices below a fixed cap, the common
  case) plus a sparse map that only holds *occupied* buckets, both drivers
  jump directly to the next occupied bucket instead of scanning empty ones,
  and empty phases still feed the adaptive width tracker. Bucket memory is
  now bounded by the fixed cap plus the number of occupied buckets, never
  by the distance range. Verified against the binary heap on huge-weight
  chains, and a near-u32-weight edge with an unreachable target now
  completes at sub-MB peak RSS instead of tens of GB of allocations.
- Both Delta-stepping drivers now assert that node ids fit in 32 bits
  (`num_nodes <= u32::MAX`): the parallel variant packs the predecessor into
  the low 32 bits of the packed `(distance, predecessor)` word, so larger
  graphs previously risked silently corrupting distances in release builds.

### Changed

- The randomized showcase bench target was renamed from `delta_showcase` to
  `delta_bench` (run it with `cargo bench --bench delta_bench`). Its
  criterion group and results directory remain `randomized`.
- `cargo bench --bench delta_bench -- --list` now prints the benchmark IDs
  instantly, without generating the ~2 GB showcase graph: Criterion's native
  list mode executes all the setup code around the registrations, which here
  meant the full graph construction even for a plain listing. The listing
  honours the same positional filter (a regular expression, or an exact
  match under `--exact`) and output format as Criterion itself.
- The fixed-width Delta-stepping docs now state that `delta` is capped at
  2^31 (larger values behave as 2^31, the widest width whose bucket indices
  stay in `u32` range).

## [0.7.1] - 2026-12-30

### Fixed

- Delta-stepping (both the sequential and the parallel variant) now relaxes
  **zero-weight edges** correctly at every bucket width. Previously an edge of
  weight 0 was silently skipped while the width was 1 (the starting width of
  the adaptive mode, and the smallest fixed width): such an edge was neither
  light (`weight < width`) nor heavy (`weight >= width`). At width 1 the
  heavy pass now also relaxes weight-0 edges — as a worklist, so a node
  improved back into the current bucket has its own edges relaxed again with
  the better distance — while at larger widths they remain part of the light
  pass, as before.
- Corrected the weight parse error message: `parse_graph` has always accepted
  weight `0` (weights are non-negative integers), but the error for
  unparseable weights claimed a *positive* integer was expected.

### Changed

- The delta-stepping docs now state the weight contract explicitly: edge
  weights may be any non-negative `u32`, and the light/heavy classification
  is `weight < Δ` / `weight >= Δ` (the doc comments previously said
  `<=` / `>`).

### Changed

- **Benchmark baselines fixed:** the `reference` and
  `heap_comparison` groups timed the binary heap through
  `find_shortest_path`, which re-parses the graph text and rebuilds the node
  hash maps on every iteration, while every other implementation ran on a
  pre-built adjacency list — ~98 % of the binary baseline's runtime was
  parsing, inflating all published speedups (e.g. "~40×/130× faster than the
  binary heap"). The binary heap now runs on the same pre-built adjacency
  list as the rest, and parse-inclusive comparisons moved to a new
  `end_to_end` group where every implementation pays for parsing equally.
  README performance claims and tables were re-measured and corrected: with
  honest baselines the small-scale picture is that binary, Dial and
  delta-stepping are all in the same ballpark, with no implementation
  dominating.
- **The ~2 GB randomized showcase moved to its own bench target**
  (`delta_showcase`): it no longer runs during `cargo test --all-targets`
  (which previously timed out constructing the graph), and its seed can be
  pinned via the `WEIGHTED_PATH_BENCH_SEED` environment variable for
  reproducible before/after comparisons. By default it still generates a
  fresh random instance per run (seed logged).
- Graph generators shared by the bench targets moved into
  `benches/support/mod.rs`.
- **Parallel Delta-stepping internal improvements**:
  - the adaptive width tracker now receives the *deduplicated* settled count
    per phase (previously raw batch entries, including stale duplicates, were
    counted), matching what the sequential variant reports;
  - the width-1 fast path no longer dispatches a Rayon round that performs no
    relaxation and only shuffles nodes between buffers;
  - both drivers now check for early termination *before* the final bucket's
    heavy pass (once the target's tentative distance is below
    `(phase + 1) · Δ`, every remaining relaxation can only produce
    candidates at or above that threshold, so the target is final), skipping
    the last heavy pass and the `start == end` work entirely;
  - the lock-free relaxation loads a node's distance once per expansion
    instead of once per edge.
  - Measured impact on the reference cases: sequential delta −18 % (sparse) /
    −52 % (dense), parallel delta −33 % / −63 %. With the corrected
    (parse-free) baselines, sequential delta is now the fastest implementation
    on the dense reference case (~2.4× vs the binary heap) and tied with it on
    the sparse one. On the 20k-node pinned-seed showcase the effect is larger
    still: sequential delta ~10× faster than the binary heap and ~6× faster
    than Dial (the early exit cuts the phase count to the target's bucket, and
    the parallel variant's per-phase machinery no longer pays off at that
    scale).

## [0.7.0] - 2026-12-29

### Added

- Implement **Delta-stepping** (Meyer & Sanders, 2003) in a new top-level
  `delta` module (`weighted_path::delta::…`). Delta-stepping is a shortest-path
  algorithm in its own right rather than a Dijkstra heap variant (it departs
  from Dijkstra's monotone settlement order), so it lives outside the
  `dijkstra` module, which keeps the strict Dijkstra family (generic core,
  heap wrappers, parsing):
  - `delta::dijkstra_delta` with an **adaptive, dynamic bucket width**: starts
    at the finest granularity (Δ = 1) and doubles when phases pass with little
    work (sparsely occupied distances, e.g. huge distance ranges) or halves on
    excessive in-bucket cascades. Widths are powers of two, so re-bucketing is
    a cheap merge/split of the bucket list.
  - `delta::dijkstra_delta_with_delta` for a fixed, caller-chosen width.
  - `delta::find_shortest_path_delta` high-level helper.
- Implement a **parallel Delta-stepping** variant on rayon:
  - `delta::dijkstra_delta_parallel` /
    `delta::dijkstra_delta_parallel_with_delta` and the
    `delta::find_shortest_path_delta_parallel` helper.
  - Parallel rounds drain each bucket concurrently with lock-free CAS
    relaxation on packed `(distance, predecessor)` atomic words; per-task
    insertion buffers are merged at the round boundary, which acts as the
    barrier between rounds. Heavy edges are relaxed in a second parallel pass.
    Batches below a size threshold fall back to sequential relaxation.
  - Distances are deterministic; paths may differ from the sequential variant
    on ties.
- Add `rayon` as the crate's first substantive dependency (for the parallel
  Delta-stepping variant only).
- Extend the `weighted_path` binary with `--heap delta` and `--heap delta-par`
  (normal and profile modes).
- Add both Delta-stepping variants to the Criterion reference and
  heap-comparison benchmark groups, including distance cross-checks against
  the other implementations.
- Add a `delta_sweep` analysis example (bucket-width sweep + cross-implementation
  timings on a given graph) and `--min-weight <W>` / `--max-weight <W>` /
  `--seed <S>` flags to `generate_graph`.
- Add a `randomized` benchmark group: a single large case — a freshly
  generated random-seed graph at 20k nodes (weights 1..=100), chosen as the
  scenario in which parallel Delta-stepping wins decisively (measured:
  delta_par ~15.3 ms vs dial ~25.2 ms and binary ~33.3 ms). Seeds are printed
  on each run so interesting/pathological results can be reproduced exactly
  with `generate_graph --seed`, and every implementation is cross-checked
  against the binary heap on each random instance.

### Changed

- Bucket widths are rounded up to powers of two, so bucket indices are
  computed with a bit shift instead of a division; batches reuse their buffers
  across rounds; settled nodes are de-duplicated per phase via epoch stamps.
- Light edges are those strictly lighter than the width (`weight < Δ`), which
  makes the light set empty at Δ = 1: the in-bucket light pass is then skipped
  entirely, removing a full edge scan in the dominant regime (measured −23 %
  to −40 % on the Δ = 1 paths). Boundary edges (weight == Δ) are classified as
  heavy, which preserves both bucket-placement invariants.

### Fixed

- **Safe Fibonacci heap panic** (`RefCell already borrowed` in
  `FibonacciHeap::link`): `extract_min` of a *singleton* root that had several
  children left the first child's sibling pointers stale, corrupting the
  root-list ring; a later `link` on the corrupted node then borrowed it twice
  and panicked. The first child of an emptied root list is now initialised as
  a proper singleton. Found by the randomized benchmark's cross-check on a
  seeded instance (1000 nodes, weights 1..=100000, seed 11005243875594096472,
  reproducible via `generate_graph 1000 0.1 --seed 11005243875594096472`);
  a deterministic regression test guards it. The unsafe variant uses a
  different extraction order and was not affected.
- The initial average-edge-width default for Delta-stepping was pathological at
  scale: on 10k–20k-node generated graphs it ran 20–40× slower than the binary
  heap (in-bucket light-edge cascades grow super-linearly on small-diameter
  graphs). The adaptive width eliminates this failure mode: it stays at Δ = 1
  where that is optimal and ramps up when distances are sparsely occupied.
- `generate_graph` wrote one unbuffered syscall per output line: generating a
  5k-node graph took ~12.8 s (11.4 s of it in sys time). Output is now
  buffered: ~0.34 s, byte-for-byte identical output.

### Fixed

- Correctness of the Delta-stepping early termination: a node's distance is
  only final once its bucket has been fully processed (nodes within the same
  bucket can still improve each other); termination now happens after each
  phase instead of at pop time.

## [0.6.0] - 2026-01-22

### Changed

- Add comprehensive "Library Usage" section with examples for:
  - Basic usage with high-level helpers.
  - Different heap implementations.
  - Parsing graphs and using the low-level API.
  - Directed vs undirected graphs.
  - Generic Dijkstra function with custom heaps.
- Update `Cargo.toml`:
  - Add explicit `[lib]` section.
  - Add `keywords` and `categories` for better crates.io discoverability.

### Documentation

- Add doc tests for working / tested examples.
- Add example showing the full workflow: parsing graph strings with `parse_graph`, calling underlying Dijkstra functions, and converting path indices back to node names.
- Clarify separation between library API (returns `Result` types) and command-line tool concerns (file I/O, argument parsing).

## [0.5.1] - 2026-02-05

### Changed

- Doc / package adjustments.

## [0.5.0] - 2026-01-28

### Breaking

- Change the core Dijkstra API to return both **path and distance**:
  `dijkstra<Q: PriorityQueue>(...) -> (Vec<usize>, Option<u32>)` instead of just a path.
- Update all heap-specific wrappers (`dijkstra_binary`, `dijkstra_fibonacci`,
  `dijkstra_fibonacci_unsafe`, `dijkstra_pairing`, `dijkstra_radix`, `dijkstra_dial`) to
  return `(path, distance)` as well.

### Added

- Extend the high-level helpers (`find_shortest_path*`) to return
  `(String, Option<u32>)`, so callers get the human-readable path **and** total
  distance in one call.

### Changed

- `weighted_path` binary now uses the helpers and reports:
  `Node0-…-NodeN (weight: X)` in normal mode.
- Benchmarks and tests updated to:
  - use the new `(path, distance)` / `(String, Option<u32>)` signatures,
  - compare heaps by **distance** (paths may legitimately differ when multiple
    shortest paths exist).

## [0.4.2] - 2026-01-28

### Fixed

- Fix radix heap bucket indexing bug: use MSB of `key ^ min_key` (XOR) instead of
  `key - min_key` (subtraction) to maintain the radix heap invariant. This ensures
  correctness on large graphs where the subtraction-based approach could place nodes
  in incorrect buckets, leading to suboptimal shortest paths.

### Changed

- Standardise spelling to British English throughout documentation and code comments.

## [0.4.1] - 2026-01-26

### Fixed

- Add an explicit upper bound to Dial's bucket count and panic with a clear
  message when a distance would exceed that (`MAX_BUCKETS` guard), instead of
  risking huge allocations or silent misbehaviour.

### Changed

- Simplify `DialHeap` internals (position updates / bookkeeping) while keeping
  behaviour and benchmarks intact.

## [0.4.0] - 2026-01-26

### Added

- Implement **Dial's algorithm** as `DialHeap`.
- Integrate Dial-based Dijkstra into:
  - the core `dijkstra` module,
  - the `weighted_path` binary (`--heap dial`),
  - the Criterion benchmarks.

### Documentation

- Extend `README.md` with Dial heap details, complexity, and benchmark numbers.

## [0.3.1] - 2026-01-25

### Added

- `--profile` / `-p` flag in the `weighted_path` binary to run Dijkstra
  repeatedly on the same graph for profiling.

### Changed

- Minor code-style and documentation polish (iterator syntax, README bullets).

## [0.3.0] - 2026-01-24

### Added

- Implement **radix heap** and a Dijkstra variant using it.
- Integrate the radix-heap Dijkstra into:
  - the `weighted_path` binary (`--heap radix`),
  - the benchmarking suite.
- Add an MIT `LICENSE`.

### Performance

- Replace `HashMap` node-position tracking in the radix heap with a
  `Vec<Option<(bucket_idx, pos)>>` for dense node IDs.
- Pre-allocate node positions with `with_capacity` to avoid resizes.
- Use `swap_remove` inside buckets to avoid O(n) removals.

### Documentation

- Update `README.md` with radix heap description and benchmark results.

## [0.2.0] - 2026-01-22

### Added

- **Generic Dijkstra** over an abstract `PriorityQueue` trait, so all heap
  implementations can share a single Dijkstra core.

### Changed

- Implement `PriorityQueue` directly for the existing heaps instead of wrapping
  them in adapter structs.
- Remove the old `generic` module and rename `dijkstra_generic` to just
  `dijkstra`.
- Update `README.md` to reflect the new structure and heap abstraction.

### Maintenance

- `cargo update` and `cargo clippy` cleanups.

## [0.1.1] - 2026-01-22

### Changed

- Small documentation and README tweaks.

### Maintenance

- `cargo update` and `cargo clippy` to keep dependencies and linting fresh.

## [0.1.0] - 2026-01-22

Initial tagged release.

### Added

- Core **weighted shortest path** functionality using Dijkstra's algorithm.
- Graph parsing utilities and simple CLI (`weighted_path`) that:
  - reads graphs from a file,
  - prints shortest paths between nodes.
- Initial **BinaryHeap-based** Dijkstra implementation.
- **Fibonacci heap** implementations:
  - an unsafe/raw-pointer version,
  - a safe `Rc<RefCell<…>>` version.
- Dijkstra variants using both Fibonacci heaps.
- Reference benchmarks and random graph generators (sparse / dense) for
  comparing heap variants.
- A basic `README.md` describing usage and early benchmark results.

