//! Delta-stepping: a bucket-based variant of Dijkstra's algorithm.
//!
//! Unlike the heaps in this crate, Delta-stepping is not a priority queue but
//! an alternative relaxation strategy. It is included because its bucket
//! structure is what makes Dijkstra amenable to parallelisation; this module
//! provides both a sequential baseline and a shared-memory parallel variant
//! built on rayon. Edge weights may be any non-negative `u32`, including
//! zero.

use crate::dijkstra::find_shortest_path_with;
use rayon::prelude::*;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};

/// Delta-stepping implementation of Dijkstra's shortest path algorithm.
///
/// Delta-stepping (Meyer & Sanders, 2003) generalises Dial's algorithm by
/// splitting the edges into *light* edges (weight < `delta`) and *heavy*
/// edges (weight >= `delta`), and keeping tentative distances in buckets of
/// width `delta`. Nodes whose tentative distances fall into the same bucket
/// are processed together, and heavy edges are only relaxed once the current
/// bucket has been exhausted. This structure is what makes the algorithm
/// amenable to parallelisation (buckets can be processed concurrently); this
/// implementation is the sequential baseline.
///
/// The bucket width starts at the finest granularity (Δ = 1) and **adapts
/// dynamically** as the run progresses: it doubles when a window of phases
/// passes with very little work (sparsely occupied distances — the regime
/// where wide windows save bucket scans, e.g. graphs with a huge distance
/// range) and halves when a phase produces excessive in-bucket cascades
/// (redundant re-relaxation work). Widths are powers of two, so re-bucketing
/// is a cheap merge/split of the bucket list. On small-diameter graphs the
/// width simply stays at Δ = 1, which measurements show is optimal there.
///
/// Time complexity: `O(V + E + C / delta)` bucket operations plus the
/// relaxation work, where `C` is the maximum tentative distance. Bucket
/// memory is bounded by `DENSE_CAP` slot headers plus the touched sparse
/// buckets — never by the distance range.
///
/// # Example
///
/// ```
/// use weighted_path::delta::dijkstra_delta;
///
/// // Build adjacency list: graph[u] contains (v, weight) edges
/// let graph = vec![
///     vec![(1, 2), (2, 5)],  // Node 0 -> Node 1 (weight 2), Node 0 -> Node 2 (weight 5)
///     vec![(2, 1), (3, 4)],  // Node 1 -> Node 2 (weight 1), Node 1 -> Node 3 (weight 4)
///     vec![(3, 2)],          // Node 2 -> Node 3 (weight 2)
///     vec![],                // Node 3 (no outgoing edges)
/// ];
///
/// let (path, distance) = dijkstra_delta(0, 3, &graph);
///
/// assert_eq!(path, vec![0, 1, 2, 3]);
/// assert_eq!(distance, Some(5));
/// ```
pub fn dijkstra_delta(
    start: usize,
    end: usize,
    graph: &[Vec<(usize, u32)>],
) -> (Vec<usize>, Option<u32>) {
    delta_core(start, end, graph, None)
}

/// Delta-stepping with a fixed, caller-chosen bucket width.
///
/// Unlike [`dijkstra_delta`], the width does **not** adapt during the run:
/// any `delta >= 1` yields correct results, and the value only affects how
/// edges are split into light (weight < Δ) and heavy (weight >= Δ) classes —
/// where Δ is `delta` rounded up to the next power of two, capped at 2^31
/// (larger values behave as 2^31, the widest width whose bucket indices stay
/// in `u32` range) — and therefore the performance profile. Larger widths
/// suit graphs with a huge distance range; on small-diameter graphs they
/// cause redundant in-bucket work.
///
/// # Panics
///
/// Panics if `delta` is 0.
///
/// # Example
///
/// ```
/// use weighted_path::delta::dijkstra_delta_with_delta;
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
    delta_core(start, end, graph, Some(bucket_shift(delta)))
}

/// Shared sequential driver. With `fixed_shift == None` the bucket width is
/// adaptive: it starts at Δ = 1 and doubles/halves based on measured phase
/// activity (see [`AdaptiveWidth`]). With `Some(shift)` the width is pinned
/// to `1 << shift` for the whole run.
fn delta_core(
    start: usize,
    end: usize,
    graph: &[Vec<(usize, u32)>],
    fixed_shift: Option<u32>,
) -> (Vec<usize>, Option<u32>) {
    let num_nodes = graph.len();
    // The parallel variant packs the predecessor into the low 32 bits of the
    // distance word, so node ids must fit in 32 bits; keep the contract
    // uniform across both drivers and fail loudly instead of corrupting
    // distances in release builds.
    assert!(
        num_nodes <= u32::MAX as usize,
        "delta-stepping requires node ids to fit in 32 bits, but the graph has {num_nodes} nodes"
    );
    let mut distances = vec![u32::MAX; num_nodes];
    let mut previous: Vec<Option<usize>> = vec![None; num_nodes];

    distances[start] = 0;

    // Bucket i holds nodes whose tentative distance lies in
    // [i * delta_eff, (i + 1) * delta_eff), where delta_eff = 1 << shift;
    // bucket indices are computed with a bit shift. Bucket memory is bounded
    // (see `Buckets`), so huge distance ranges cannot blow it up. In
    // adaptive mode the width starts at Δ = 1.
    let adaptive = fixed_shift.is_none();
    let mut shift = fixed_shift.unwrap_or(0);
    let mut width = (1u64 << shift) as u32;

    let mut buckets = Buckets::new(start);
    let mut batch_buffer: Vec<usize> = Vec::new();
    let mut settled_buffer: Vec<usize> = Vec::new();
    let mut settled_epoch = vec![usize::MAX; num_nodes];
    // Monotone stamp for the settled dedup: bumped on every phase and on
    // every re-bucketing (which renumbers the phases), so stale stamps can
    // never collide with a new phase index.
    let mut epoch: usize = 0;
    let mut tracker = AdaptiveWidth::new();

    let mut phase: usize = 0;

    'phases: loop {
        // Jump directly to the next occupied bucket: every index below
        // `phase` is fully processed (or holds stale entries that are
        // intentionally skipped), and empty buckets cost at most a cheap
        // emptiness check, so there is no need to iterate them one by one.
        phase = match buckets.next_key(phase) {
            Some(key) => key,
            None => break,
        };

        // Process the current bucket until it is empty. Light-edge
        // relaxations may re-insert nodes into this bucket with improved
        // distances, so the batches are repeated.
        settled_buffer.clear();
        let mut cascades: usize = 0;
        let relax_light = width > 1;

        while buckets.take_batch(phase, &mut batch_buffer) {
            for &node in &batch_buffer {
                let node_distance = distances[node];

                // Record each node once per phase, so the heavy pass does not
                // redo work for stale duplicate drains.
                if settled_epoch[node] != epoch {
                    settled_epoch[node] = epoch;
                    settled_buffer.push(node);
                }

                // Relax light edges (weight < delta_eff). Improvements always
                // land in the current bucket or a later one, never behind it.
                // When the width is 1 no positive-weight edge can be light, so
                // the scan is skipped entirely; weight-1 edges fall to the
                // heavy pass, which relaxes them with the same final
                // distances, and zero-weight edges are covered there too (see
                // the heavy pass below).
                if relax_light {
                    for &(neighbour, weight) in &graph[node] {
                        if weight < width {
                            let new_distance = node_distance + weight;
                            if new_distance < distances[neighbour] {
                                distances[neighbour] = new_distance;
                                previous[neighbour] = Some(node);
                                let index = (new_distance >> shift) as usize;
                                if index == phase {
                                    cascades += 1;
                                }
                                buckets.push(index, neighbour);
                            }
                        }
                    }
                }
            }
        }

        // Early termination before the heavy pass: the bucket has fully
        // drained, so every node with a tentative distance below
        // `(phase + 1) * delta_eff` has already been expanded with its
        // current distance, and every remaining relaxation (the settled
        // nodes' heavy edges) produces a candidate distance of at least
        // `(phase + 1) * delta_eff`. If `end`'s distance is below that
        // threshold, it is final and the heavy pass can be skipped.
        if u64::from(distances[end]) < (((phase as u64) + 1) << shift) {
            break 'phases;
        }

        // The bucket is empty: relax the heavy edges (weight >= delta_eff) of
        // the settled nodes. Heavy relaxations always land in later buckets,
        // so they cannot interfere with the current phase. The pass runs as a
        // worklist: at width 1 the light class is empty except for weight-0
        // edges (0 < 1), which the skipped light scan would never relax, so
        // they are relaxed here as well; such an improvement re-enters the
        // current bucket, and the improved node is appended to the worklist so
        // its own edges are relaxed again with the better distance. Strict
        // improvements keep the worklist finite. Stale duplicates are removed
        // via the epoch stamps; any remaining duplicates are harmless: they
        // re-relax with the node's final distance, which cannot improve
        // anything.
        let mut heavy_index = 0;
        while heavy_index < settled_buffer.len() {
            let node = settled_buffer[heavy_index];
            heavy_index += 1;
            let node_distance = distances[node];

            for &(neighbour, weight) in &graph[node] {
                if weight >= width || (width == 1 && weight == 0) {
                    let new_distance = node_distance + weight;
                    if new_distance < distances[neighbour] {
                        distances[neighbour] = new_distance;
                        previous[neighbour] = Some(node);
                        let index = (new_distance >> shift) as usize;
                        if index == phase {
                            cascades += 1;
                            settled_buffer.push(neighbour);
                        }
                        buckets.push(index, neighbour);
                    }
                }
            }
        }

        phase += 1;
        epoch += 1;

        // Adapt the bucket width (adaptive mode only). Re-bucketing is a
        // cheap merge (grow) or split (shrink) of the bucket list, and bumps
        // the epoch so the settled dedup stays sound across renumbering.
        if adaptive {
            match tracker.end_of_phase(settled_buffer.len(), cascades) {
                Adapt::Grow if shift < MAX_SHIFT => {
                    widen_buckets(&mut buckets, &mut phase);
                    epoch += 1;
                    shift += 1;
                    width = (1u64 << shift) as u32;
                }
                Adapt::Shrink if shift > 0 => {
                    narrow_buckets(&mut buckets, &mut phase, shift, |node| distances[node]);
                    epoch += 1;
                    shift -= 1;
                    width = (1u64 << shift) as u32;
                }
                _ => {}
            }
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

/// Doubles the bucket width (see [`Buckets::widen`]); the phase index halves
/// accordingly.
fn widen_buckets(buckets: &mut Buckets, phase: &mut usize) {
    buckets.widen();
    *phase /= 2;
}

/// Halves the bucket width (see [`Buckets::narrow`]); the phase index doubles
/// accordingly.
fn narrow_buckets(
    buckets: &mut Buckets,
    phase: &mut usize,
    old_shift: u32,
    dist: impl Fn(usize) -> u32,
) {
    buckets.narrow(old_shift, dist);
    *phase *= 2;
}

/// Outcome of the adaptive bucket-width tracker at the end of a phase.
enum Adapt {
    /// Double the bucket width (merge adjacent buckets).
    Grow,
    /// Halve the bucket width (split buckets by distance).
    Shrink,
    /// Keep the current width.
    None,
}

/// Number of phases in a grow-decision window.
const GROW_WINDOW_PHASES: usize = 16;
/// Maximum total settled nodes in a window for the width to grow.
const GROW_WINDOW_SETTLED: usize = 64;
/// Re-insertions into the current bucket above which the width shrinks.
const CASCADE_THRESHOLD: usize = 4096;
/// Windows to wait after a shrink before growing again.
const GROW_COOLDOWN_WINDOWS: usize = 1;
/// Upper bound on the width shift (keeps `1 << shift` within u32 range).
const MAX_SHIFT: u32 = 31;

/// Tracks per-phase activity to drive the adaptive bucket width.
///
/// The width grows when a window of phases passes with very little work
/// (distances are sparsely occupied — the regime where wide windows save
/// bucket scans, e.g. graphs with a huge distance range). It shrinks when a
/// phase produces excessive in-bucket cascades (redundant re-relaxation work
/// — the regime where fine windows win).
struct AdaptiveWidth {
    window_settled: usize,
    window_phases: usize,
    cooldown_windows: usize,
}

impl AdaptiveWidth {
    fn new() -> Self {
        AdaptiveWidth {
            window_settled: 0,
            window_phases: 0,
            cooldown_windows: 0,
        }
    }

    /// Called at the end of each phase with the number of nodes settled and
    /// the number of cascade re-insertions observed during the phase.
    fn end_of_phase(&mut self, settled: usize, cascades: usize) -> Adapt {
        if cascades > CASCADE_THRESHOLD {
            // Excessive in-bucket cascades: refine the width.
            self.reset_window();
            self.cooldown_windows = GROW_COOLDOWN_WINDOWS;
            return Adapt::Shrink;
        }

        self.window_settled += settled;
        self.window_phases += 1;

        if self.window_phases < GROW_WINDOW_PHASES {
            return Adapt::None;
        }

        let grow = self.cooldown_windows == 0 && self.window_settled <= GROW_WINDOW_SETTLED;
        self.reset_window();
        self.cooldown_windows = self.cooldown_windows.saturating_sub(1);
        if grow { Adapt::Grow } else { Adapt::None }
    }

    fn reset_window(&mut self) {
        self.window_settled = 0;
        self.window_phases = 0;
    }
}

/// Number of shift bits for the bucket width: `delta` rounded up to the next
/// power of two (clamped to 2^31 so the shift stays in range for u32
/// distances).
fn bucket_shift(delta: u32) -> u32 {
    let delta = delta.min(1 << 31);
    32 - (delta - 1).leading_zeros()
}

/// Bucket storage for the Delta-stepping drivers.
///
/// Bucket indices below [`DENSE_CAP`] live in a dense array (plain indexed
/// `Vec` pushes — the common case, since adaptive widths keep indices small);
/// indices at or above the cap live in a sparse map that only holds touched
/// buckets. Memory is therefore bounded by `DENSE_CAP` slot headers plus the
/// touched sparse buckets — never by the distance range, so a single huge
/// edge weight cannot materialise one bucket header per distance unit.
struct Buckets {
    dense: Vec<Vec<usize>>,
    sparse: BTreeMap<usize, Vec<usize>>,
}

/// Bucket indices below this live in the dense array. The cap bounds the
/// dense allocation (~1.5 MB of slot headers) while keeping the common case
/// on plain Vec pushes; larger indices (huge distance ranges at fine widths)
/// spill into the sparse map. As the adaptive width grows, indices shrink
/// and entries migrate back into the dense array.
const DENSE_CAP: usize = 1 << 16;

impl Buckets {
    /// A bucket storage holding only the start node in bucket 0.
    fn new(start: usize) -> Self {
        let mut buckets = Buckets {
            dense: Vec::new(),
            sparse: BTreeMap::new(),
        };
        buckets.push(0, start);
        buckets
    }

    /// Inserts `node` into bucket `index`, creating it on demand.
    fn push(&mut self, index: usize, node: usize) {
        if index < DENSE_CAP {
            if index >= self.dense.len() {
                self.dense.resize(index + 1, Vec::new());
            }
            self.dense[index].push(node);
        } else {
            self.sparse.entry(index).or_default().push(node);
        }
    }

    /// The smallest occupied bucket index `>= from`, or `None` if none.
    /// Empty slots left behind by drained buckets are skipped; the dense
    /// scan is bounded by `DENSE_CAP`.
    fn next_key(&self, from: usize) -> Option<usize> {
        let mut best: Option<usize> = None;
        if from < self.dense.len() {
            for (offset, slot) in self.dense[from..].iter().enumerate() {
                if !slot.is_empty() {
                    best = Some(from + offset);
                    break;
                }
            }
        }
        // All sparse keys are >= DENSE_CAP (see `push`/`widen`/`narrow`).
        let sparse_from = from.max(DENSE_CAP);
        if let Some((&key, _)) = self.sparse.range(sparse_from..).next()
            && best.is_none_or(|b| key < b)
        {
            best = Some(key);
        }
        best
    }

    /// Moves the current content of bucket `index` into `scratch`,
    /// *replacing* whatever `scratch` held, and leaves the slot itself in
    /// place (empty). Both the slot's and `scratch`'s allocated capacities
    /// are retained across rounds: clearing keeps `scratch`'s buffer and
    /// moving the elements out keeps the slot's. This is safe for any
    /// incoming `scratch` state — a leftover batch from an earlier round
    /// must not be swapped back into the bucket, which would ping-pong
    /// between the two buffers forever. Returns `false` if the bucket is
    /// absent or already empty.
    fn take_batch(&mut self, index: usize, scratch: &mut Vec<usize>) -> bool {
        let slot = if index < self.dense.len() {
            Some(&mut self.dense[index])
        } else {
            self.sparse.get_mut(&index)
        };
        match slot {
            Some(slot) if !slot.is_empty() => {
                scratch.clear();
                scratch.append(slot);
                true
            }
            _ => false,
        }
    }

    /// Doubles the bucket width by halving every bucket index (bucket `i`
    /// becomes bucket `i / 2`). Every pending node keeps a bucket at or
    /// after the new phase, so the phase-order invariant is preserved.
    /// Entries that fall below the dense cap migrate into the dense array.
    fn widen(&mut self) {
        let old = std::mem::take(&mut self.dense);
        self.dense = Vec::with_capacity(old.len().div_ceil(2));
        for (i, bucket) in old.into_iter().enumerate() {
            let target = i / 2;
            if target == self.dense.len() {
                self.dense.push(bucket);
            } else {
                self.dense[target].extend(bucket);
            }
        }
        let old = std::mem::take(&mut self.sparse);
        for (key, bucket) in old {
            let target = key / 2;
            if target < DENSE_CAP {
                if target >= self.dense.len() {
                    self.dense.resize(target + 1, Vec::new());
                }
                self.dense[target].extend(bucket);
            } else {
                self.sparse.entry(target).or_default().extend(bucket);
            }
        }
    }

    /// Halves the bucket width by re-placing every node at
    /// `distance >> (old_shift - 1)`. Computing the target index from the
    /// node's *current* distance (rather than from the old bucket's index)
    /// places stale entries — nodes whose distance improved after they were
    /// bucketed — consistently as well.
    fn narrow(&mut self, old_shift: u32, dist: impl Fn(usize) -> u32) {
        let old_dense = std::mem::take(&mut self.dense);
        let old_sparse = std::mem::take(&mut self.sparse);
        for bucket in old_dense.into_iter().chain(old_sparse.into_values()) {
            for node in bucket {
                let index = (dist(node) >> (old_shift - 1)) as usize;
                self.push(index, node);
            }
        }
    }
}

/// Insertions collected during a parallel round: `(bucket_index, node)`.
type Insertions = Vec<(usize, usize)>;

/// Batches smaller than this are relaxed sequentially in the parallel
/// variant: rayon's per-round scheduling overhead would outweigh the work.
const PARALLEL_THRESHOLD: usize = 1024;

/// Delta-stepping, parallel variant (shared memory, rayon-based).
///
/// Same algorithm and bucket structure as [`dijkstra_delta`], but the nodes
/// of each batch are relaxed in parallel with rayon, one *round* at a time:
/// every round processes the current bucket's nodes concurrently, collects
/// insertions in per-task buffers, and merges them at the round boundary,
/// which acts as the barrier between rounds. Heavy edges are relaxed in a
/// second parallel pass once the bucket has drained. Batches smaller than
/// `PARALLEL_THRESHOLD` nodes are relaxed sequentially, as rayon's
/// scheduling overhead would outweigh the work.
///
/// Distances are deterministic. Paths may differ from the sequential
/// implementation (and from the heap-based variants) when several optimal
/// paths exist, per this crate's usual convention. Like the sequential
/// variant, the bucket width starts at Δ = 1 and adapts dynamically during
/// the run (re-bucketing happens on the single-threaded merge paths).
///
/// Limitations: node IDs must fit in 32 bits, since each node's
/// (distance, predecessor) pair is packed into a single atomic word. Uses
/// rayon's global thread pool; for small graphs the sequential
/// [`dijkstra_delta`] is likely to be faster.
///
/// # Example
///
/// ```
/// use weighted_path::delta::dijkstra_delta_parallel;
///
/// // Build adjacency list: graph[u] contains (v, weight) edges
/// let graph = vec![
///     vec![(1, 2), (2, 5)],  // Node 0 -> Node 1 (weight 2), Node 0 -> Node 2 (weight 5)
///     vec![(2, 1), (3, 4)],  // Node 1 -> Node 2 (weight 1), Node 1 -> Node 3 (weight 4)
///     vec![(3, 2)],          // Node 2 -> Node 3 (weight 2)
///     vec![],                // Node 3 (no outgoing edges)
/// ];
///
/// let (path, distance) = dijkstra_delta_parallel(0, 3, &graph);
///
/// assert_eq!(path, vec![0, 1, 2, 3]);
/// assert_eq!(distance, Some(5));
/// ```
pub fn dijkstra_delta_parallel(
    start: usize,
    end: usize,
    graph: &[Vec<(usize, u32)>],
) -> (Vec<usize>, Option<u32>) {
    delta_parallel_core(start, end, graph, None)
}

/// Parallel Delta-stepping with a fixed, caller-chosen bucket width.
///
/// Identical to [`dijkstra_delta_parallel`], but the width does **not**
/// adapt during the run. See [`dijkstra_delta_with_delta`] for the semantics
/// of `delta`.
///
/// # Panics
///
/// Panics if `delta` is 0.
pub fn dijkstra_delta_parallel_with_delta(
    start: usize,
    end: usize,
    graph: &[Vec<(usize, u32)>],
    delta: u32,
) -> (Vec<usize>, Option<u32>) {
    assert!(delta >= 1, "delta must be at least 1");
    delta_parallel_core(start, end, graph, Some(bucket_shift(delta)))
}

/// Shared parallel driver; same `fixed_shift` convention as [`delta_core`].
fn delta_parallel_core(
    start: usize,
    end: usize,
    graph: &[Vec<(usize, u32)>],
    fixed_shift: Option<u32>,
) -> (Vec<usize>, Option<u32>) {
    let num_nodes = graph.len();

    // The parallel variant packs the predecessor into the low 32 bits of the
    // distance word, so node ids must fit in 32 bits; keep the contract
    // uniform across both drivers and fail loudly instead of silently
    // corrupting distances in release builds.
    assert!(
        num_nodes <= u32::MAX as usize,
        "delta-stepping requires node ids to fit in 32 bits, but the graph has {num_nodes} nodes"
    );

    // Packed (distance, predecessor) per node: distance in the high 32 bits,
    // predecessor in the low 32 bits. A single atomic word keeps the pair
    // consistent under concurrent relaxation.
    let mut initial = vec![pack(u32::MAX, 0); num_nodes];
    initial[start] = pack(0, start);
    let state: Vec<AtomicU64> = initial.into_iter().map(AtomicU64::new).collect();

    // Bucket i holds nodes whose tentative distance lies in
    // [i * delta_eff, (i + 1) * delta_eff), where delta_eff = 1 << shift;
    // bucket indices are computed with a bit shift. Bucket memory is bounded
    // (see `Buckets`). In adaptive mode the width starts at Δ = 1.
    let adaptive = fixed_shift.is_none();
    let mut shift = fixed_shift.unwrap_or(0);
    let mut width = (1u64 << shift) as u32;

    let mut buckets = Buckets::new(start);
    let mut batch_buffer: Vec<usize> = Vec::new();
    let mut settled_epoch = vec![usize::MAX; num_nodes];
    // Monotone stamp for the settled dedup: bumped on every phase and on
    // every re-bucketing (which renumbers the phases).
    let mut epoch: usize = 0;
    let mut tracker = AdaptiveWidth::new();

    let mut phase: usize = 0;
    let mut settled_all: Vec<usize> = Vec::new();

    'phases: loop {
        // Jump directly to the next occupied bucket (see `delta_core`).
        phase = match buckets.next_key(phase) {
            Some(key) => key,
            None => break,
        };

        // Drain the current bucket in parallel rounds. Each round relaxes
        // the light edges of every node in the batch concurrently; improved
        // nodes re-enter the current bucket (or spill into the next one),
        // and the fold/reduce boundary acts as the barrier between rounds.
        let mut cascades: usize = 0;
        let relax_light = width > 1;
        while buckets.take_batch(phase, &mut batch_buffer) {
            let (insertions, settled): (Insertions, Vec<usize>) = if !relax_light {
                // Width 1: no edge can be light (weight-0 edges are relaxed
                // by the heavy pass instead), so a Rayon round here would
                // perform no relaxation and only shuffle nodes between
                // buffers. Record the batch as settled directly.
                for &node in &batch_buffer {
                    if settled_epoch[node] != epoch {
                        settled_epoch[node] = epoch;
                        settled_all.push(node);
                    }
                }
                (Insertions::new(), Vec::new())
            } else if batch_buffer.len() >= PARALLEL_THRESHOLD {
                batch_buffer
                    .par_iter()
                    .fold(
                        || (Vec::new(), Vec::new()),
                        |mut acc, &node| {
                            relax_light_node(&state, graph, node, width, shift, &mut acc.0);
                            acc.1.push(node);
                            acc
                        },
                    )
                    .reduce(
                        || (Vec::new(), Vec::new()),
                        |mut a, b| {
                            a.0.extend(b.0);
                            a.1.extend(b.1);
                            a
                        },
                    )
            } else {
                // Small batches: the parallel scheduling overhead would
                // outweigh the work, so relax sequentially.
                let mut acc = (Vec::new(), Vec::new());
                for &node in &batch_buffer {
                    relax_light_node(&state, graph, node, width, shift, &mut acc.0);
                    acc.1.push(node);
                }
                acc
            };

            // Record each node once per phase, so the heavy pass does not redo
            // work for stale duplicate drains.
            for node in settled {
                if settled_epoch[node] != epoch {
                    settled_epoch[node] = epoch;
                    settled_all.push(node);
                }
            }

            // Single-threaded merge between rounds: re-entries stay in the
            // current bucket, everything else lands in its future bucket.
            for (bucket_index, node) in insertions {
                if bucket_index == phase {
                    cascades += 1;
                    buckets.push(phase, node);
                } else {
                    buckets.push(bucket_index, node);
                }
            }
        }

        // The deduped number of nodes settled in this phase, captured before
        // the heavy pass consumes the set (matching what the sequential
        // driver reports to the width tracker).
        let settled_count = settled_all.len();
        let mut requeued_total: usize = 0;

        // Early termination before the heavy pass: the bucket has fully
        // drained (the round barrier merged all re-entries), so every node
        // with a tentative distance below `(phase + 1) * delta_eff` has
        // already been expanded with its current distance, and every
        // remaining relaxation (the settled nodes' heavy edges) produces a
        // candidate distance of at least `(phase + 1) * delta_eff`. If
        // `end`'s distance is below that threshold, it is final and the
        // heavy pass can be skipped.
        if u64::from(unpack_dist(state[end].load(Ordering::Acquire)))
            < (((phase as u64) + 1) << shift)
        {
            break 'phases;
        }

        // Heavy pass happens next.
        //
        // The bucket is empty: relax the heavy edges (weight >= delta_eff) of
        // the settled nodes in parallel. Heavy relaxations always land in
        // later buckets, so they cannot interfere with the current phase. At
        // width 1 the light class is empty except for weight-0 edges (0 < 1),
        // which the skipped light scan would never relax, so
        // `relax_heavy_node` relaxes them here as well; an improvement that
        // re-enters the current bucket re-queues its target for another heavy
        // round, so the improved node's own edges are relaxed again with the
        // better distance (strict improvements keep the rounds finite).
        // Stale duplicates are removed via the epoch stamps; any remaining
        // duplicates are harmless: they re-relax with the node's final
        // distance, which cannot improve anything.
        let mut pending: Vec<usize> = std::mem::take(&mut settled_all);
        loop {
            if pending.is_empty() {
                break;
            }
            let heavy_insertions: Insertions = if pending.len() >= PARALLEL_THRESHOLD {
                pending
                    .par_iter()
                    .fold(Vec::new, |mut acc, &node| {
                        relax_heavy_node(&state, graph, node, width, shift, &mut acc);
                        acc
                    })
                    .reduce(Vec::new, |mut a, b| {
                        a.extend(b);
                        a
                    })
            } else {
                let mut acc = Vec::new();
                for node in &pending {
                    relax_heavy_node(&state, graph, *node, width, shift, &mut acc);
                }
                acc
            };

            // Single-threaded merge of the round's insertions. Re-entries into
            // the current bucket (only possible for zero-weight edges at
            // width 1) are re-queued for another heavy round.
            let mut requeue: Vec<usize> = Vec::new();
            for (bucket_index, node) in heavy_insertions {
                if bucket_index == phase {
                    cascades += 1;
                    buckets.push(phase, node);
                    requeue.push(node);
                } else {
                    buckets.push(bucket_index, node);
                }
            }
            if requeue.is_empty() {
                break;
            }
            requeued_total += requeue.len();
            pending = requeue;
        }

        phase += 1;
        epoch += 1;

        // Adapt the bucket width (adaptive mode only); re-bucketing happens
        // on this single-threaded path and bumps the epoch so the settled
        // dedup stays sound across renumbering.
        if adaptive {
            match tracker.end_of_phase(settled_count + requeued_total, cascades) {
                Adapt::Grow if shift < MAX_SHIFT => {
                    widen_buckets(&mut buckets, &mut phase);
                    epoch += 1;
                    shift += 1;
                    width = (1u64 << shift) as u32;
                }
                Adapt::Shrink if shift > 0 => {
                    let old_shift = shift;
                    shift -= 1;
                    width = (1u64 << shift) as u32;
                    narrow_buckets(&mut buckets, &mut phase, old_shift, |node| {
                        unpack_dist(state[node].load(Ordering::Acquire))
                    });
                    epoch += 1;
                }
                _ => {}
            }
        }
    }

    let final_state = state[end].load(Ordering::Acquire);
    if unpack_dist(final_state) == u32::MAX {
        return (Vec::new(), None);
    }

    // Reconstruct the path. The predecessor is packed into the same atomic
    // word as the distance, so the pair is always consistent; the walk
    // terminates at the start node (the only node at distance 0, and the
    // sentinel value of its own predecessor).
    let mut path = Vec::new();
    let mut current = end;
    while current != start {
        path.push(current);
        current = unpack_prev(state[current].load(Ordering::Acquire));
    }
    path.push(start);
    path.reverse();

    (path, Some(unpack_dist(final_state)))
}

/// Pack a (distance, predecessor) pair into a single atomic word.
#[inline]
fn pack(dist: u32, prev: usize) -> u64 {
    (u64::from(dist) << 32) | prev as u64
}

/// Unpack the distance from a packed (distance, predecessor) word.
#[inline]
fn unpack_dist(packed: u64) -> u32 {
    (packed >> 32) as u32
}

/// Unpack the predecessor from a packed (distance, predecessor) word.
#[inline]
fn unpack_prev(packed: u64) -> usize {
    (packed & 0xFFFF_FFFF) as usize
}

/// Attempt to relax one edge with a lock-free compare-and-swap on the packed
/// (distance, predecessor) state. On success, records the target bucket and
/// node in `insertions`.
///
/// `from_dist` is the caller's snapshot of `from`'s current distance, loaded
/// once per node expansion instead of once per edge: a concurrent improvement
/// to `from` records its own insertion (and re-queues `from`), so a
/// per-expansion snapshot is sufficient.
fn try_relax(
    state: &[AtomicU64],
    from: usize,
    from_dist: u32,
    neighbour: usize,
    weight: u32,
    shift: u32,
    insertions: &mut Insertions,
) {
    let new_distance = from_dist + weight;

    let mut current = state[neighbour].load(Ordering::Acquire);
    loop {
        if new_distance >= unpack_dist(current) {
            return;
        }
        let next = pack(new_distance, from);
        match state[neighbour].compare_exchange_weak(
            current,
            next,
            Ordering::Release,
            Ordering::Acquire,
        ) {
            Ok(_) => {
                let bucket_index = (new_distance >> shift) as usize;
                insertions.push((bucket_index, neighbour));
                return;
            }
            Err(actual) => current = actual,
        }
    }
}

/// Relax the light edges (weight < `width`) of one node.
fn relax_light_node(
    state: &[AtomicU64],
    graph: &[Vec<(usize, u32)>],
    node: usize,
    width: u32,
    shift: u32,
    insertions: &mut Insertions,
) {
    // One distance snapshot per node expansion, not one atomic load per edge.
    let from_dist = unpack_dist(state[node].load(Ordering::Acquire));
    for &(neighbour, weight) in &graph[node] {
        if weight < width {
            try_relax(state, node, from_dist, neighbour, weight, shift, insertions);
        }
    }
}

/// Relax the heavy edges (weight >= `width`) of one node.
///
/// At width 1 the light class is empty except for weight-0 edges (0 < 1),
/// which the skipped light scan would never relax, so they are relaxed here
/// as well; their improvements re-enter the current bucket and are turned
/// into a re-queue by the caller's merge step.
fn relax_heavy_node(
    state: &[AtomicU64],
    graph: &[Vec<(usize, u32)>],
    node: usize,
    width: u32,
    shift: u32,
    insertions: &mut Insertions,
) {
    // One distance snapshot per node expansion, not one atomic load per edge.
    let from_dist = unpack_dist(state[node].load(Ordering::Acquire));
    for &(neighbour, weight) in &graph[node] {
        if weight >= width || (width == 1 && weight == 0) {
            try_relax(state, node, from_dist, neighbour, weight, shift, insertions);
        }
    }
}

/// Find the shortest path using Delta-stepping (bucket-based).
///
/// Convenience wrapper: parses the graph from lines (undirected by default
/// convention, as in the Dijkstra helpers) and runs [`dijkstra_delta`].
pub fn find_shortest_path_delta(lines: Vec<&str>) -> Result<(String, Option<u32>), String> {
    find_shortest_path_with(lines, true, dijkstra_delta)
}

/// Find the shortest path using parallel Delta-stepping (rayon-based).
pub fn find_shortest_path_delta_parallel(
    lines: Vec<&str>,
) -> Result<(String, Option<u32>), String> {
    find_shortest_path_with(lines, true, dijkstra_delta_parallel)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dijkstra::dijkstra_binary;

    /// Validate path endpoints, absence of cycles, edge existence, and total
    /// edge cost. Uses the minimum weight among parallel edges because the
    /// adjacency-list API permits duplicate `(neighbour, weight)` entries.
    fn assert_valid_shortest_path(
        graph: &[Vec<(usize, u32)>],
        start: usize,
        end: usize,
        path: &[usize],
        expected_distance: Option<u32>,
    ) {
        let Some(expected_distance) = expected_distance else {
            assert!(path.is_empty(), "unreachable target returned path {path:?}");
            return;
        };

        assert_eq!(path.first(), Some(&start), "path does not start at source");
        assert_eq!(path.last(), Some(&end), "path does not end at target");
        assert!(
            path.len() <= graph.len(),
            "path has repeated nodes (predecessor cycle?): {path:?}"
        );

        let mut cost = 0u64;
        for pair in path.windows(2) {
            let (u, v) = (pair[0], pair[1]);
            let weight = graph[u]
                .iter()
                .filter(|&&(to, _)| to == v)
                .map(|&(_, weight)| weight)
                .min()
                .unwrap_or_else(|| panic!("path edge {u} -> {v} is not in the graph: {path:?}"));
            cost += u64::from(weight);
        }
        assert_eq!(
            cost,
            u64::from(expected_distance),
            "returned path cost does not match reported distance: {path:?}"
        );
    }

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

    #[test]
    fn test_parallel_matches_binary_and_sequential() {
        // Same case set as above: distances must match the binary heap and
        // the sequential Delta-stepping on all of them; paths must match the
        // expected ones where the optimum is unique.
        let test_cases = vec![
            // (graph, start, end, unique expected path or empty)
            (
                vec![vec![(1, 1)], vec![(2, 1)], vec![]],
                0,
                2,
                vec![0, 1, 2],
            ),
            (vec![vec![], vec![]], 0, 1, vec![]),
            (vec![vec![]], 0, 0, vec![0]),
            (
                vec![
                    vec![(1, 4), (2, 2)],
                    vec![(2, 1), (3, 5)],
                    vec![(1, 1), (3, 8), (4, 10)],
                    vec![(4, 2)],
                    vec![],
                ],
                0,
                4,
                vec![0, 2, 1, 3, 4],
            ),
            // Multiple optimal paths: compare distances only.
            (
                vec![
                    vec![(1, 1), (2, 5)],
                    vec![(2, 1), (3, 2)],
                    vec![(3, 3)],
                    vec![],
                ],
                0,
                3,
                vec![],
            ),
        ];

        for (graph, start, end, unique_expected_path) in test_cases {
            let (_p_bin, dist_bin) = dijkstra_binary(start, end, &graph);
            let (_p_seq, dist_seq) = dijkstra_delta(start, end, &graph);
            let (path_par, dist_par) = dijkstra_delta_parallel(start, end, &graph);

            assert_eq!(dist_bin, dist_par, "binary vs parallel distance mismatch");
            assert_eq!(
                dist_seq, dist_par,
                "sequential vs parallel distance mismatch"
            );

            if !unique_expected_path.is_empty() {
                assert_eq!(path_par, unique_expected_path);
            }
        }
    }

    #[test]
    fn test_parallel_various_delta_values() {
        // The result must be independent of the chosen bucket width.
        let graph = vec![
            vec![(1, 4), (2, 2)],
            vec![(2, 1), (3, 5)],
            vec![(1, 1), (3, 8), (4, 10)],
            vec![(4, 2)],
            vec![],
        ];

        let (_expected_path, expected_distance) = dijkstra_binary(0, 4, &graph);

        for delta in [1u32, 2, 3, 5, 7, 10, 50, 1000] {
            let (path, distance) = dijkstra_delta_parallel_with_delta(0, 4, &graph, delta);
            assert_eq!(
                distance, expected_distance,
                "Distance mismatch for delta={}",
                delta
            );
            assert_valid_shortest_path(&graph, 0, 4, &path, distance);
        }
    }

    #[test]
    fn test_parallel_random_graph_cross_check() {
        // Deterministic random graph: all implementations must agree on the
        // distances for a set of targets.
        let mut rng = fastrand::Rng::with_seed(42);
        let num_nodes = 150;
        let mut graph = vec![Vec::new(); num_nodes];

        for i in 0..num_nodes {
            for j in (i + 1)..num_nodes {
                if rng.f64() < 0.05 {
                    let weight = rng.u32(1..=100);
                    graph[i].push((j, weight));
                    graph[j].push((i, weight));
                }
            }
        }

        for &end in &[num_nodes / 4, num_nodes / 2, num_nodes - 1] {
            let (_p_bin, dist_bin) = dijkstra_binary(0, end, &graph);
            let (_p_seq, dist_seq) = dijkstra_delta(0, end, &graph);
            let (_p_par, dist_par) = dijkstra_delta_parallel(0, end, &graph);

            assert_eq!(dist_bin, dist_seq, "binary vs sequential, end={}", end);
            assert_eq!(dist_bin, dist_par, "binary vs parallel, end={}", end);
        }
    }

    #[test]
    fn test_parallel_forced_multi_threaded_paths() {
        // Dedicated pool guarantees multi-threaded execution even on 1-core CI.
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(4)
            .build()
            .unwrap();
        let mut rng = fastrand::Rng::with_seed(11);
        let num_nodes = 3_000;
        let fanout = 1_800; // > PARALLEL_THRESHOLD (1024)

        let mut graph = vec![Vec::new(); num_nodes];
        // Weight-1 edges from 0: at width 1 they form a >1024-node bucket 1
        // (parallel heavy pass). At width >= 2 they re-enter bucket 0 together
        // (parallel light pass in round 2).
        for node in 1..=fanout {
            graph[0].push((node, 1));
        }
        graph[0].push((num_nodes - 1, 500));
        for (u, edges) in graph.iter_mut().enumerate().take(fanout + 1).skip(1) {
            for _ in 0..8 {
                let v = rng.usize(1..num_nodes);
                if v != u {
                    edges.push((v, rng.u32(1..=24)));
                }
            }
        }

        for &end in &[fanout / 2, num_nodes - 1] {
            let (_, expected) = dijkstra_binary(0, end, &graph);
            for delta in [1u32, 2, 4, 16] {
                let (seq_path, seq_dist) =
                    pool.install(|| dijkstra_delta_with_delta(0, end, &graph, delta));
                let (par_path, par_dist) =
                    pool.install(|| dijkstra_delta_parallel_with_delta(0, end, &graph, delta));
                assert_eq!(seq_dist, expected, "sequential delta={delta}, end={end}");
                assert_eq!(par_dist, expected, "parallel delta={delta}, end={end}");
                assert_valid_shortest_path(&graph, 0, end, &seq_path, seq_dist);
                assert_valid_shortest_path(&graph, 0, end, &par_path, par_dist);
            }

            let (seq_path, seq_dist) = pool.install(|| dijkstra_delta(0, end, &graph));
            assert_eq!(seq_dist, expected);
            assert_valid_shortest_path(&graph, 0, end, &seq_path, seq_dist);

            // Concurrent runs may choose different optimal tie paths; every
            // returned path must be structurally and numerically valid.
            for _ in 0..4 {
                let (par_path, par_dist) = pool.install(|| dijkstra_delta_parallel(0, end, &graph));
                assert_eq!(par_dist, expected);
                assert_valid_shortest_path(&graph, 0, end, &par_path, par_dist);
            }
        }
    }

    #[test]
    fn test_zero_weight_edges_relax_when_light_pass_runs() {
        let graph = vec![vec![(1, 5), (2, 1)], vec![], vec![(1, 0)]];
        for delta in [2, 4] {
            let (ps, ds) = dijkstra_delta_with_delta(0, 1, &graph, delta);
            let (pp, dp) = dijkstra_delta_parallel_with_delta(0, 1, &graph, delta);
            assert_eq!(ds, Some(1));
            assert_eq!(dp, Some(1));
            assert_valid_shortest_path(&graph, 0, 1, &ps, ds);
            assert_valid_shortest_path(&graph, 0, 1, &pp, dp);
        }
    }

    #[test]
    #[should_panic(expected = "delta must be at least 1")]
    fn test_parallel_zero_delta_panics() {
        let graph = vec![vec![(1, 1)], vec![]];
        let _ = dijkstra_delta_parallel_with_delta(0, 1, &graph, 0);
    }

    #[test]
    fn test_adaptive_matches_fixed_and_binary() {
        // The adaptive width must agree with the binary heap and with the
        // fixed Δ = 1 run on every case (distances always; paths where the
        // optimum is unique).
        let test_cases = vec![
            (
                vec![vec![(1, 1)], vec![(2, 1)], vec![]],
                0,
                2,
                vec![0, 1, 2],
            ),
            (vec![vec![], vec![]], 0, 1, vec![]),
            (vec![vec![]], 0, 0, vec![0]),
            (
                vec![
                    vec![(1, 4), (2, 2)],
                    vec![(2, 1), (3, 5)],
                    vec![(1, 1), (3, 8), (4, 10)],
                    vec![(4, 2)],
                    vec![],
                ],
                0,
                4,
                vec![0, 2, 1, 3, 4],
            ),
            // Multiple optimal paths: compare distances only.
            (
                vec![
                    vec![(1, 1), (2, 5)],
                    vec![(2, 1), (3, 2)],
                    vec![(3, 3)],
                    vec![],
                ],
                0,
                3,
                vec![],
            ),
        ];

        for (graph, start, end, unique_expected_path) in test_cases {
            let (_pb, dist_bin) = dijkstra_binary(start, end, &graph);
            let (path_ad, dist_ad) = dijkstra_delta(start, end, &graph);
            let (_pf, dist_fixed) = dijkstra_delta_with_delta(start, end, &graph, 1);
            let (_pp, dist_par_ad) = dijkstra_delta_parallel(start, end, &graph);

            assert_eq!(dist_bin, dist_ad, "binary vs adaptive");
            assert_eq!(dist_fixed, dist_ad, "fixed vs adaptive");
            assert_eq!(dist_bin, dist_par_ad, "binary vs adaptive parallel");

            if !unique_expected_path.is_empty() {
                assert_eq!(path_ad, unique_expected_path);
            }
        }
    }

    #[test]
    fn test_adaptive_huge_distance_range() {
        // Weights spanning 1..=100_000: a fixed Δ = 1 run would need millions
        // of buckets, so the adaptive width must ramp up and still produce
        // correct distances (checked against the binary heap and a
        // well-chosen fixed width).
        let mut rng = fastrand::Rng::with_seed(7);
        let num_nodes = 200;
        let mut graph = vec![Vec::new(); num_nodes];

        for i in 0..num_nodes {
            for j in (i + 1)..num_nodes {
                if rng.f64() < 0.04 {
                    let weight = rng.u32(1..=100_000);
                    graph[i].push((j, weight));
                    graph[j].push((i, weight));
                }
            }
        }

        let (_pb, dist_bin) = dijkstra_binary(0, num_nodes - 1, &graph);
        let (_pa, dist_ad) = dijkstra_delta(0, num_nodes - 1, &graph);
        let (_pp, dist_par) = dijkstra_delta_parallel(0, num_nodes - 1, &graph);
        let (_pf, dist_fixed) = dijkstra_delta_with_delta(0, num_nodes - 1, &graph, 1 << 12);

        assert_eq!(dist_bin, dist_ad, "binary vs adaptive (huge range)");
        assert_eq!(
            dist_bin, dist_par,
            "binary vs adaptive parallel (huge range)"
        );
        assert_eq!(dist_fixed, dist_ad, "fixed vs adaptive (huge range)");
    }

    #[test]
    fn test_adaptive_grow_shrink_matches_binary() {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(4)
            .build()
            .unwrap();
        for seed in 0..12u64 {
            let mut rng = fastrand::Rng::with_seed(seed + 77);
            let num_nodes = 400;
            let mut graph = vec![Vec::new(); num_nodes];
            // Sparse long jumps encourage width growth; the later dense cluster
            // encourages in-bucket cascades and width shrinkage.
            let mut chain: Vec<usize> = (0..20).map(|i| 1 + i * 3).collect();
            chain.push(100);
            for i in 0..20 {
                let gap = rng.u32(400..=1_200);
                graph[chain[i]].push((chain[i + 1], gap));
                let other = if i + 2 < chain.len() {
                    chain[i + 2]
                } else {
                    150
                };
                graph[chain[i]].push((other, gap + rng.u32(0..=1_000)));
            }
            for (u, edges) in graph.iter_mut().enumerate().skip(100) {
                for _ in 0..40 {
                    let v = rng.usize(100..num_nodes);
                    if u != v {
                        edges.push((v, rng.u32(1..=100)));
                    }
                }
            }
            for edges in graph.iter_mut().take(20) {
                edges.push((rng.usize(100..num_nodes), rng.u32(100..=3_000)));
            }

            for &end in &[50, 150, num_nodes - 1] {
                let (_, expected) = dijkstra_binary(0, end, &graph);
                let (seq_path, seq_dist) = pool.install(|| dijkstra_delta(0, end, &graph));
                let (par_path, par_dist) = pool.install(|| dijkstra_delta_parallel(0, end, &graph));
                assert_eq!(seq_dist, expected, "adaptive sequential seed={seed}");
                assert_eq!(par_dist, expected, "adaptive parallel seed={seed}");
                assert_valid_shortest_path(&graph, 0, end, &seq_path, seq_dist);
                assert_valid_shortest_path(&graph, 0, end, &par_path, par_dist);
            }
        }
    }

    /// Regression test for AUDIT.md Section 1: zero-weight edges used to be
    /// silently skipped at width 1 (the starting width of adaptive mode and
    /// the smallest fixed width), because they were neither light
    /// (`weight < width`) nor heavy (`weight >= width`).
    #[test]
    fn test_zero_weight_at_delta_one_regression() {
        let graph = vec![vec![(1, 5), (2, 1)], vec![], vec![(1, 0)]];
        assert_eq!(dijkstra_delta_with_delta(0, 1, &graph, 1).1, Some(1));
        assert_eq!(
            dijkstra_delta_parallel_with_delta(0, 1, &graph, 1).1,
            Some(1)
        );
        assert_eq!(dijkstra_delta(0, 1, &graph).1, Some(1));
        assert_eq!(dijkstra_delta_parallel(0, 1, &graph).1, Some(1));

        // Parser-level repro (AUDIT.md Section 1): the wrapper targets the
        // last node (C), whose optimal distance 5 is only reachable via the
        // zero-weight B|C|0 edge. Before the fix, delta missed that edge at
        // width 1 and returned Some(9) (the direct A|C|9 edge).
        let lines = vec!["3", "A", "B", "C", "A|B|5", "A|C|9", "B|C|0"];
        assert_eq!(
            find_shortest_path_delta(lines.clone()),
            Ok(("A-B-C".to_string(), Some(5)))
        );
        assert_eq!(
            find_shortest_path_delta_parallel(lines),
            Ok(("A-B-C".to_string(), Some(5)))
        );
    }

    #[test]
    fn test_zero_weight_cycles_terminate() {
        // Zero-weight cycles must terminate (relaxation only happens on
        // strict improvements) and must produce correct distances and valid
        // predecessor chains at every width — including width 1, where zero
        // edges are relaxed by the heavy pass worklist instead of the light
        // scan.
        let graph = vec![
            vec![(1, 0), (3, 10)], // 0 -> 1 (0), 0 -> 3 (10)
            vec![(2, 0)],          // 1 -> 2 (0)
            vec![(1, 0), (3, 7)],  // 2 -> 1 (0, cycle back), 2 -> 3 (7)
            vec![],                // node 3
        ];

        let (_, expected) = dijkstra_binary(0, 3, &graph);
        assert_eq!(expected, Some(7));

        for delta in [1u32, 2, 4, 16] {
            let (seq_path, seq_dist) = dijkstra_delta_with_delta(0, 3, &graph, delta);
            let (par_path, par_dist) = dijkstra_delta_parallel_with_delta(0, 3, &graph, delta);
            assert_eq!(seq_dist, Some(7), "sequential delta={delta}");
            assert_eq!(par_dist, Some(7), "parallel delta={delta}");
            assert_valid_shortest_path(&graph, 0, 3, &seq_path, seq_dist);
            assert_valid_shortest_path(&graph, 0, 3, &par_path, par_dist);
        }

        // Adaptive mode starts at width 1, so it exercises the same path.
        let (seq_path, seq_dist) = dijkstra_delta(0, 3, &graph);
        let (par_path, par_dist) = dijkstra_delta_parallel(0, 3, &graph);
        assert_eq!(seq_dist, Some(7));
        assert_eq!(par_dist, Some(7));
        assert_valid_shortest_path(&graph, 0, 3, &seq_path, seq_dist);
        assert_valid_shortest_path(&graph, 0, 3, &par_path, par_dist);

        // A zero-weight edge into an already-settled region must not loop:
        // every node reachable only through the cycle still settles.
        let cyclic = vec![
            vec![(1, 0), (2, 0)], // 0 -> 1 (0), 0 -> 2 (0)
            vec![(2, 0), (3, 5)], // 1 -> 2 (0), 1 -> 3 (5)
            vec![(1, 0), (3, 2)], // 2 -> 1 (0), 2 -> 3 (2)
            vec![],
        ];
        let (_, dist_bin) = dijkstra_binary(0, 3, &cyclic);
        let (_, dist_seq) = dijkstra_delta(0, 3, &cyclic);
        let (_, dist_par) = dijkstra_delta_parallel(0, 3, &cyclic);
        assert_eq!(dist_bin, Some(2));
        assert_eq!(dist_seq, dist_bin, "sequential vs binary (zero cycle)");
        assert_eq!(dist_par, dist_bin, "parallel vs binary (zero cycle)");
    }

    #[test]
    fn test_zero_weight_random_cross_check() {
        // Randomized graphs whose weights include 0: all variants must match
        // the binary heap at fixed width 1 (where zero edges take the heavy
        // worklist path), at a larger fixed width, and in adaptive mode.
        for seed in 0..8u64 {
            let mut rng = fastrand::Rng::with_seed(seed + 900);
            let num_nodes = 120;
            let mut graph = vec![Vec::new(); num_nodes];
            for i in 0..num_nodes {
                for j in (i + 1)..num_nodes {
                    if rng.f64() < 0.04 {
                        let weight = rng.u32(0..=50);
                        graph[i].push((j, weight));
                        graph[j].push((i, weight));
                    }
                }
            }

            for &end in &[num_nodes / 4, num_nodes / 2, num_nodes - 1] {
                let (_, dist_bin) = dijkstra_binary(0, end, &graph);
                let (_, dist_w1) = dijkstra_delta_with_delta(0, end, &graph, 1);
                let (_, dist_w8) = dijkstra_delta_with_delta(0, end, &graph, 8);
                let (_, dist_ad) = dijkstra_delta(0, end, &graph);
                let (_, dist_par) = dijkstra_delta_parallel(0, end, &graph);
                assert_eq!(
                    dist_w1, dist_bin,
                    "fixed Δ=1 vs binary, seed={seed}, end={end}"
                );
                assert_eq!(
                    dist_w8, dist_bin,
                    "fixed Δ=8 vs binary, seed={seed}, end={end}"
                );
                assert_eq!(
                    dist_ad, dist_bin,
                    "adaptive vs binary, seed={seed}, end={end}"
                );
                assert_eq!(
                    dist_par, dist_bin,
                    "parallel vs binary, seed={seed}, end={end}"
                );
            }
        }
    }

    #[test]
    fn test_early_exit_bucket_boundaries() {
        // The early exit before the final bucket's heavy pass uses
        // `dist < (phase + 1) * width`; targets whose distances land exactly
        // on bucket boundaries (or just below them) are the risky cases.
        // With Δ = 4, this graph places optimal distances at 4, 8, 12, 16
        // (exact boundaries) and 3, 5, 7 (just below/above them).
        let graph = vec![
            vec![(1, 3), (2, 4)], // 0 -> 1 (3), 0 -> 2 (4)
            vec![(3, 4), (4, 5)], // 1 -> 3 (4), 1 -> 4 (5)
            vec![(3, 1), (4, 8)], // 2 -> 3 (1), 2 -> 4 (8)
            vec![(4, 4), (5, 7)], // 3 -> 4 (4), 3 -> 5 (7)
            vec![(5, 4), (6, 9)], // 4 -> 5 (4), 4 -> 6 (9)
            vec![(6, 4)],         // 5 -> 6 (4)
            vec![],
        ];
        // Expected distances: 3, 4, 5, 8, 12, 16.
        let expected = [3u32, 4, 5, 8, 12, 16];

        for end in 1..graph.len() {
            let (_, dist_bin) = dijkstra_binary(0, end, &graph);
            assert_eq!(dist_bin, Some(expected[end - 1]), "binary, end={end}");
            for delta in [1u32, 4, 16] {
                let (seq_path, seq_dist) = dijkstra_delta_with_delta(0, end, &graph, delta);
                let (par_path, par_dist) =
                    dijkstra_delta_parallel_with_delta(0, end, &graph, delta);
                assert_eq!(seq_dist, dist_bin, "sequential delta={delta}, end={end}");
                assert_eq!(par_dist, dist_bin, "parallel delta={delta}, end={end}");
                assert_valid_shortest_path(&graph, 0, end, &seq_path, seq_dist);
                assert_valid_shortest_path(&graph, 0, end, &par_path, par_dist);
            }
            let (_, dist_ad) = dijkstra_delta(0, end, &graph);
            let (_, dist_par_ad) = dijkstra_delta_parallel(0, end, &graph);
            assert_eq!(dist_ad, dist_bin, "adaptive, end={end}");
            assert_eq!(dist_par_ad, dist_bin, "adaptive parallel, end={end}");
        }
    }

    #[test]
    fn test_early_exit_all_targets_cross_check() {
        // The early exit before the final bucket's heavy pass must never cut
        // a phase whose relaxations could still improve the target:
        // cross-check EVERY node as a target against the binary heap, across
        // fixed and adaptive widths, sequential and parallel.
        let mut rng = fastrand::Rng::with_seed(4242);
        let num_nodes = 120;
        let mut graph = vec![Vec::new(); num_nodes];
        for i in 0..num_nodes {
            for j in (i + 1)..num_nodes {
                if rng.f64() < 0.05 {
                    let weight = rng.u32(1..=60);
                    graph[i].push((j, weight));
                    graph[j].push((i, weight));
                }
            }
        }

        for end in 0..num_nodes {
            let (_, expected) = dijkstra_binary(0, end, &graph);
            for delta in [1u32, 2, 4, 16] {
                let (_, ds) = dijkstra_delta_with_delta(0, end, &graph, delta);
                let (_, dp) = dijkstra_delta_parallel_with_delta(0, end, &graph, delta);
                assert_eq!(ds, expected, "sequential delta={delta}, end={end}");
                assert_eq!(dp, expected, "parallel delta={delta}, end={end}");
            }
            let (_, da) = dijkstra_delta(0, end, &graph);
            let (_, dap) = dijkstra_delta_parallel(0, end, &graph);
            assert_eq!(da, expected, "adaptive sequential, end={end}");
            assert_eq!(dap, expected, "adaptive parallel, end={end}");
        }
    }

    #[test]
    fn test_sparse_huge_distance_single_edge() {
        // AUDIT.md Section 2: a single huge-weight edge used to allocate one
        // empty Vec per bucket index (~24 bytes each), so a weight of 10^8
        // implied ~2.4 GB of bucket headers before any processing. Bucket
        // memory is now bounded (dense cap + touched sparse buckets).
        let graph = vec![vec![(1, 50_000_000)], vec![]];
        let (path, dist) = dijkstra_delta(0, 1, &graph);
        assert_eq!(dist, Some(50_000_000));
        assert_eq!(path, vec![0, 1]);
        let (path, dist) = dijkstra_delta_parallel(0, 1, &graph);
        assert_eq!(dist, Some(50_000_000));
        assert_eq!(path, vec![0, 1]);

        // Unreachable target past a huge edge: must complete and return None.
        let graph = vec![vec![(1, 50_000_000)], vec![], vec![]];
        assert_eq!(dijkstra_delta(0, 2, &graph).1, None);
        assert_eq!(dijkstra_delta_parallel(0, 2, &graph).1, None);
    }

    #[test]
    #[allow(clippy::needless_range_loop)]
    fn test_sparse_huge_distance_chain_matches_binary() {
        // A chain with ~10^6-weight hops: distances reach ~10^8 while only a
        // few hundred buckets are ever touched, and the adaptive width grows
        // across the quiet phases (migrating entries between the dense and
        // sparse bucket regions). Every variant must match the binary heap.
        let n = 300;
        let mut graph = vec![Vec::new(); n];
        let mut rng = fastrand::Rng::with_seed(7);
        for i in 0..n - 1 {
            graph[i].push((i + 1, rng.u32(500_000..=1_000_000)));
            if i + 7 < n {
                graph[i].push((i + 7, rng.u32(1_000_000..=3_000_000)));
            }
        }
        for end in &[n / 2, n - 1] {
            let (_, expected) = dijkstra_binary(0, *end, &graph);
            for delta in [1u32, 4096, 1 << 20] {
                assert_eq!(
                    dijkstra_delta_with_delta(0, *end, &graph, delta).1,
                    expected,
                    "sequential delta={delta}, end={end}"
                );
                assert_eq!(
                    dijkstra_delta_parallel_with_delta(0, *end, &graph, delta).1,
                    expected,
                    "parallel delta={delta}, end={end}"
                );
            }
            assert_eq!(
                dijkstra_delta(0, *end, &graph).1,
                expected,
                "adaptive, end={end}"
            );
            assert_eq!(
                dijkstra_delta_parallel(0, *end, &graph).1,
                expected,
                "adaptive parallel, end={end}"
            );
        }
    }

    /// Round-trip checks for the bucket storage itself, crossing the
    /// dense/sparse boundary: `next_key` iterates occupied buckets in order,
    /// `take_batch` yields every node exactly once, and a widen/narrow round
    /// trip restores every node to its original bucket.
    #[test]
    fn test_buckets_struct_invariants() {
        let shift = 4u32; // width 16
        // Distances chosen so that `distance >> shift` straddles the dense
        // cap: the first nodes land just below DENSE_CAP (dense region) and
        // the later ones just above it (sparse region).
        let distance = |node: usize| (DENSE_CAP as u32 * 16) - (300 * 16) + (node as u32) * 37;
        let bucket_of = |node: usize| (distance(node) >> shift) as usize;

        let mut buckets = Buckets {
            dense: Vec::new(),
            sparse: BTreeMap::new(),
        };
        let nodes: Vec<usize> = (0..200).collect();
        for &node in &nodes {
            buckets.push(bucket_of(node), node); // straddles the dense cap
        }
        buckets.push((4_000_000u32 >> shift) as usize, 999); // deep sparse region

        // next_key walks every occupied bucket in strictly increasing order.
        let mut seen: Vec<usize> = Vec::new();
        let mut from = 0usize;
        while let Some(key) = buckets.next_key(from) {
            assert!(
                seen.last().is_none_or(|&last| key > last),
                "next_key must be strictly increasing"
            );
            seen.push(key);
            from = key + 1;
        }
        assert!(!seen.is_empty());
        assert!(
            seen.last().unwrap() >= &(DENSE_CAP * 2),
            "sparse key reached"
        );

        // take_batch yields each node exactly once across all its buckets.
        let mut scratch: Vec<usize> = Vec::new();
        let mut drained: Vec<usize> = Vec::new();
        let mut from = 0usize;
        while let Some(key) = buckets.next_key(from) {
            while buckets.take_batch(key, &mut scratch) {
                drained.append(&mut scratch);
            }
            from = key + 1;
        }
        drained.sort_unstable();
        let mut expected = nodes.clone();
        expected.push(999);
        expected.sort_unstable();
        assert_eq!(
            drained, expected,
            "drain must yield every node exactly once"
        );

        // widen halves every index (shifting to `shift + 1`); narrow with the
        // widened shift re-places every node by distance, restoring the
        // original buckets. Entries migrate between the dense and sparse
        // regions in both directions, and placement must not depend on where
        // a node currently lives.
        let mut buckets = Buckets {
            dense: Vec::new(),
            sparse: BTreeMap::new(),
        };
        for &node in &nodes {
            buckets.push(bucket_of(node), node);
        }
        buckets.push((4_000_000u32 >> shift) as usize, 999);
        buckets.widen();
        buckets.narrow(shift + 1, distance);
        for &node in &nodes {
            // Drain the node's expected bucket and confirm it is there.
            let index = bucket_of(node);
            let mut found = false;
            while buckets.take_batch(index, &mut scratch) {
                found |= scratch.contains(&node);
            }
            assert!(
                found,
                "node {node} not in bucket {index} after widen+narrow"
            );
        }
        // Node 999 was re-placed by its distance (bucket 250000), so its old
        // deep sparse slot must now be empty.
        assert!(!buckets.take_batch(DENSE_CAP * 2, &mut scratch));
    }

    #[test]
    fn test_bucket_shift_rounding_and_clamp() {
        assert_eq!(bucket_shift(1), 0);
        assert_eq!(bucket_shift(2), 1);
        assert_eq!(bucket_shift(3), 2);
        assert_eq!(bucket_shift(4), 2);
        assert_eq!(bucket_shift(5), 3);
        assert_eq!(bucket_shift(1 << 31), 31);
        assert_eq!(bucket_shift(u32::MAX), 31);
    }
}
