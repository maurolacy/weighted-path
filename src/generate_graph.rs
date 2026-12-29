use std::env;
use std::io::{self, Write};

fn main() {
    let args: Vec<String> = env::args().collect();

    if args.len() < 2 {
        eprintln!(
            "Usage: generate_graph <num_nodes> [edge_density] [output_file] [--directed] [--min-weight <W>] [--max-weight <W>]"
        );
        eprintln!("  num_nodes: Number of nodes in the graph (required)");
        eprintln!("  edge_density: Probability of edge between nodes (0.0-1.0, default: 0.1)");
        eprintln!("  output_file: Output file path (default: stdout)");
        eprintln!("  --directed: Generate directed graph (default: undirected/bidirectional)");
        eprintln!("  --min-weight <W>: Lower bound for edge weights (default: 1)");
        eprintln!("  --max-weight <W>: Upper bound for edge weights, 1..=W (default: 100)");
        eprintln!(
            "  --seed <S>: Seed for the RNG (default: random); makes the output reproducible"
        );
        std::process::exit(1);
    }

    let num_nodes: usize = args[1]
        .parse()
        .expect("Number of nodes must be a positive integer");

    // Check for --directed flag
    let is_directed = args.iter().any(|arg| arg == "--directed");

    // Parse the optional --max-weight flag (value follows the flag)
    let max_weight: u32 = args
        .iter()
        .position(|arg| arg == "--max-weight")
        .and_then(|pos| args.get(pos + 1))
        .map(|s| s.parse().expect("Max weight must be a positive integer"))
        .unwrap_or(100);

    // Parse the optional --min-weight flag (value follows the flag)
    let min_weight: u32 = args
        .iter()
        .position(|arg| arg == "--min-weight")
        .and_then(|pos| args.get(pos + 1))
        .map(|s| {
            s.parse()
                .expect("Min weight must be a non-negative integer")
        })
        .unwrap_or(1);

    if min_weight > max_weight {
        eprintln!("Error: --min-weight ({min_weight}) must not exceed --max-weight ({max_weight})");
        std::process::exit(1);
    }

    // Parse the optional --seed flag (value follows the flag)
    let seed: Option<u64> = args
        .iter()
        .position(|arg| arg == "--seed")
        .and_then(|pos| args.get(pos + 1))
        .map(|s| s.parse().expect("Seed must be a non-negative integer"));

    // Parse positional arguments, skipping flags and their values
    let mut skip_next = false;
    let positional: Vec<&String> = args
        .iter()
        .skip(2)
        .filter(|arg| {
            if *arg == "--directed"
                || *arg == "--max-weight"
                || *arg == "--seed"
                || *arg == "--min-weight"
            {
                skip_next = *arg != "--directed";
                return false;
            }
            if skip_next {
                skip_next = false;
                return false;
            }
            true
        })
        .collect();

    let mut arg_iter = positional.into_iter();

    let edge_density: f64 = arg_iter
        .next()
        .map(|s| {
            s.parse::<f64>()
                .expect("Edge density must be a number between 0.0 and 1.0")
        })
        .unwrap_or(0.1)
        .clamp(0.0, 1.0);

    let output_file = arg_iter.next();

    let mut output: Box<dyn Write> = match output_file {
        Some(path) => Box::new(io::BufWriter::new(
            std::fs::File::create(path)
                .unwrap_or_else(|_| panic!("Failed to create file: {}", path)),
        )),
        // Buffered stdout too: one syscall per line dominated generation time.
        None => Box::new(io::BufWriter::new(io::stdout().lock())),
    };

    // Write number of nodes
    writeln!(output, "{}", num_nodes).unwrap();

    // Write node names (Node0, Node1, ...)
    for i in 0..num_nodes {
        writeln!(output, "Node{}", i).unwrap();
    }

    // Generate edges
    let mut rng = match seed {
        Some(s) => fastrand::Rng::with_seed(s),
        None => fastrand::Rng::new(),
    };
    let mut edge_count = 0;

    if is_directed {
        // For directed graphs, generate edges in both directions independently
        for i in 0..num_nodes {
            for j in 0..num_nodes {
                if i != j && rng.f64() < edge_density {
                    let weight = rng.u32(min_weight..=max_weight);
                    writeln!(output, "Node{}|Node{}|{}", i, j, weight).unwrap();
                    edge_count += 1;
                }
            }
        }
    } else {
        // For undirected graphs, only generate edges in one direction (upper triangle)
        // The parser will automatically make them bidirectional
        for i in 0..num_nodes {
            for j in (i + 1)..num_nodes {
                if rng.f64() < edge_density {
                    let weight = rng.u32(min_weight..=max_weight);
                    writeln!(output, "Node{}|Node{}|{}", i, j, weight).unwrap();
                    edge_count += 1;
                }
            }
        }
    }

    let graph_type = if is_directed {
        "directed"
    } else {
        "undirected"
    };
    if let Some(output_file) = output_file {
        eprintln!(
            "Generated {} graph with {} nodes and {} edges to {}",
            graph_type, num_nodes, edge_count, output_file
        );
    } else {
        eprintln!(
            "\nGenerated {} graph with {} nodes and {} edges",
            graph_type, num_nodes, edge_count
        );
    }
}
