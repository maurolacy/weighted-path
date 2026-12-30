//! Shared graph generators for the benchmark targets.
//!
//! Each bench target includes this module and uses only the generators it
//! needs, so unused re-exports here are expected.
#![allow(dead_code)]

/// Generate a test graph with edge weights drawn from `min_weight..=max_weight`.
pub fn generate_test_graph_with_weight_range(
    num_nodes: usize,
    edge_density: f64,
    directed: bool,
    seed: Option<u64>,
    min_weight: u32,
    max_weight: u32,
) -> Vec<String> {
    let mut lines = Vec::new();
    lines.push(num_nodes.to_string());

    // Add node names
    for i in 0..num_nodes {
        lines.push(format!("Node{}", i));
    }

    // Generate edges with optional fixed seed
    let mut rng = if let Some(s) = seed {
        fastrand::Rng::with_seed(s)
    } else {
        fastrand::Rng::new()
    };
    if directed {
        // For directed graphs, generate edges in both directions independently
        for i in 0..num_nodes {
            for j in 0..num_nodes {
                if i != j && rng.f64() < edge_density {
                    let weight = rng.u32(min_weight..=max_weight);
                    lines.push(format!("Node{}|Node{}|{}", i, j, weight));
                }
            }
        }
    } else {
        // For undirected graphs, only generate edges in one direction (upper triangle)
        // The parser will make them bidirectional
        for i in 0..num_nodes {
            for j in (i + 1)..num_nodes {
                if rng.f64() < edge_density {
                    let weight = rng.u32(min_weight..=max_weight);
                    lines.push(format!("Node{}|Node{}|{}", i, j, weight));
                }
            }
        }
    }

    lines
}

/// Generate a test graph with weights 1..=100 and an optional fixed seed.
pub fn generate_test_graph_with_seed(
    num_nodes: usize,
    edge_density: f64,
    directed: bool,
    seed: Option<u64>,
) -> Vec<String> {
    generate_test_graph_with_weight_range(num_nodes, edge_density, directed, seed, 1, 100)
}

/// Generate a test graph with weights 1..=100 and a random seed.
pub fn generate_test_graph(num_nodes: usize, edge_density: f64, directed: bool) -> Vec<String> {
    generate_test_graph_with_seed(num_nodes, edge_density, directed, None)
}
