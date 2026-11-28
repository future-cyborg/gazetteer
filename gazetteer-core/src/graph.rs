//! Dependency graph construction and fingerprinting.
//!
//! Builds a directed graph where nodes are file paths and edges go from the
//! referencing file to the defining file. Only reference-kind symbols create edges;
//! definition-only changes do not invalidate the graph.
//!
//! SHA-256 fingerprints are used at each pipeline stage to detect when downstream
//! caches need to be invalidated:
//!
//! - [`compute_symbols_fingerprint`] — detects when the graph needs rebuilding.
//! - [`graph_edges_fingerprint`] — detects when rankings need recomputing.
//! - [`rankings_fingerprint`] — detects when the map needs regenerating.
//! - [`files_list_fingerprint`] — used for the `files` refresh mode.
use crate::types::{CachedSymbols, SymbolKind};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;

/// Finalize a SHA-256 hasher and return the hex-encoded digest.
fn finalize_hex(hasher: sha2::Sha256) -> String {
    hex::encode(hasher.finalize())
}

/// Hash a string field (bytes + null separator) into the hasher.
#[inline]
fn hash_field(hasher: &mut Sha256, field: &[u8]) {
    hasher.update(field);
    hasher.update(b"\x00");
}

/// A directed edge in the file dependency graph.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GraphEdge {
    /// The file that contains the reference (referencing file).
    pub from: String,
    /// The file that contains the definition (defining file).
    #[serde(rename = "target")]
    pub to: String,
    /// The symbol name that creates this edge.
    pub identifier: String,
    /// Number of times this symbol is referenced in `from`.
    pub reference_count: u32,
}

/// The built dependency graph for a workspace.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceGraph {
    /// SHA-256 fingerprint of all reference-kind symbols across all files.
    /// Used to detect when the graph needs to be rebuilt.
    pub symbols_fingerprint: String,
    /// All directed edges in the graph.
    pub edges: Vec<GraphEdge>,
    /// Unix timestamp when this graph was built.
    pub built_at: i64,
}

/// Compute a fingerprint of all reference-kind symbols across all files.
/// Used to detect when the graph needs to be rebuilt.
/// Only references are included — pure definition changes do not invalidate the graph.
///
/// The fingerprint captures both the set of (file, name) pairs AND the count of
/// each pair, so that changes to reference_count (e.g. calling `foo` more times)
/// correctly invalidate the graph cache.
pub fn compute_symbols_fingerprint(symbol_cache: &HashMap<String, CachedSymbols>) -> String {
    // Hash (file, name, count) — not line numbers. Moving a reference to a different
    // line does not add or remove an edge, so it must not invalidate the graph cache.
    // Invalidated only when symbol references change … i.e. when
    // edges are added or removed (or their reference_count changes)".
    let mut ref_entries: Vec<(&str, &str)> = Vec::new();
    for (file, cached) in symbol_cache {
        for sym in &cached.symbols {
            if sym.kind == SymbolKind::Reference {
                ref_entries.push((file.as_str(), sym.name.as_str()));
            }
        }
    }
    ref_entries.sort_unstable();

    // Count occurrences of each (file, name) pair so that reference_count changes
    // are captured in the fingerprint.
    let mut counted: Vec<(&str, &str, usize)> = Vec::new();
    let mut i = 0;
    while i < ref_entries.len() {
        let mut j = i + 1;
        while j < ref_entries.len() && ref_entries[j] == ref_entries[i] {
            j += 1;
        }
        counted.push((ref_entries[i].0, ref_entries[i].1, j - i));
        i = j;
    }

    let mut hasher = Sha256::new();
    for (file, name, count) in &counted {
        hash_field(&mut hasher, file.as_bytes());
        hash_field(&mut hasher, name.as_bytes());
        hash_field(&mut hasher, &count.to_le_bytes());
    }
    finalize_hex(hasher)
}

/// Build a directed dependency graph from the symbol cache.
///
/// Nodes are file paths. Edges go from the referencing file to the defining file.
/// Only reference-kind symbols are used to build edges; definition-kind symbols
/// are used to resolve which file owns a given name.
///
/// The `symbols_fingerprint` is computed from reference-kind symbols only, so
/// pure definition changes (adding a new function without new references) do not
/// invalidate the graph.
pub fn build_graph(symbol_cache: &HashMap<String, CachedSymbols>) -> WorkspaceGraph {
    // Step 1: Build a map from symbol name → set of files that define it.
    let mut definitions: HashMap<&str, Vec<&str>> = HashMap::new();
    for (file, cached) in symbol_cache {
        for sym in &cached.symbols {
            if sym.kind == SymbolKind::Definition {
                definitions
                    .entry(sym.name.as_str())
                    .or_default()
                    .push(file.as_str());
            }
        }
    }

    // Step 2: Compute fingerprint from reference-kind symbols only.
    let fingerprint = compute_symbols_fingerprint(symbol_cache);

    // Step 3: Build edges.
    // For each file, for each reference, find the defining file(s) and create edges.
    // Accumulate reference_count for (from, to, identifier) triples.
    let mut edge_counts: HashMap<(String, String, String), u32> = HashMap::new();

    for (from_file, cached) in symbol_cache {
        for sym in &cached.symbols {
            if sym.kind != SymbolKind::Reference {
                continue;
            }
            let Some(def_files) = definitions.get(sym.name.as_str()) else {
                continue;
            };
            for &to_file in def_files {
                // Skip self-edges
                if to_file == from_file.as_str() {
                    continue;
                }
                let key = (from_file.clone(), to_file.to_string(), sym.name.clone());
                *edge_counts.entry(key).or_insert(0) += 1;
            }
        }
    }

    let mut edges: Vec<GraphEdge> = edge_counts
        .into_iter()
        .map(|((from, to, identifier), reference_count)| GraphEdge {
            from,
            to,
            identifier,
            reference_count,
        })
        .collect();

    // Sort for determinism
    edges.sort_by(|a, b| {
        a.from
            .cmp(&b.from)
            .then(a.to.cmp(&b.to))
            .then(a.identifier.cmp(&b.identifier))
    });

    WorkspaceGraph {
        symbols_fingerprint: fingerprint,
        edges,
        built_at: crate::cache::now_secs(),
    }
}

/// Compute a fingerprint of the graph edges (used to detect ranking cache invalidation).
pub fn graph_edges_fingerprint(graph: &WorkspaceGraph) -> String {
    let mut hasher = Sha256::new();
    for edge in &graph.edges {
        hash_field(&mut hasher, edge.from.as_bytes());
        hash_field(&mut hasher, edge.to.as_bytes());
        hash_field(&mut hasher, edge.identifier.as_bytes());
        hash_field(&mut hasher, &edge.reference_count.to_le_bytes());
    }
    finalize_hex(hasher)
}

/// Compute a fingerprint of a set of file rankings (used to detect map cache invalidation).
pub fn rankings_fingerprint(rankings: &[crate::ranking::FileRank]) -> String {
    let mut hasher = Sha256::new();
    for r in rankings {
        hash_field(&mut hasher, r.file.as_bytes());
        hash_field(&mut hasher, &r.rank.to_le_bytes());
    }
    finalize_hex(hasher)
}

/// Compute a fingerprint of a sorted list of file paths (used for `files` refresh mode).
pub fn files_list_fingerprint(files: &[String]) -> String {
    let mut sorted = files.to_vec();
    sorted.sort();
    let mut hasher = Sha256::new();
    for f in &sorted {
        hash_field(&mut hasher, f.as_bytes());
    }
    finalize_hex(hasher)
}
