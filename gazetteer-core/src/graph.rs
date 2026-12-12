//! Dependency graph construction and fingerprinting.
//!
//! Builds a directed graph where nodes are file paths and edges go from the
//! referencing file to the defining file. Reference-kind symbols create edges, and
//! definitions resolve which file an edge points to. A definition change only matters
//! to the graph when it changes which file defines a name that some file references.
//!
//! SHA-256 fingerprints are used at each pipeline stage to detect when downstream
//! caches need to be invalidated:
//!
//! - [`compute_symbols_fingerprint`] — detects when the graph needs rebuilding: reference
//!   counts, plus definition names/counts for names that are referenced somewhere.
//! - [`graph_edges_fingerprint`] — detects when rankings need recomputing.
//! - [`rankings_fingerprint`] — part of the map cache key (with the content fingerprint).
//! - [`symbol_sources_fingerprint`] — part of the map cache key: detects when a
//!   source file changed, since the rendered map embeds raw source lines.
//! - [`files_list_fingerprint`] — used for the `files` refresh mode.
use crate::types::{CachedSymbols, SymbolKind};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};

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
    /// SHA-256 fingerprint of the reference symbols and the referenced-name definitions
    /// across all files (see [`compute_symbols_fingerprint`]).
    /// Used to detect when the graph needs to be rebuilt.
    pub symbols_fingerprint: String,
    /// All directed edges in the graph.
    pub edges: Vec<GraphEdge>,
    /// Unix timestamp when this graph was built.
    pub built_at: i64,
}

/// Compute a fingerprint of the symbols that determine the graph's edges.
/// Used to detect when the graph needs to be rebuilt.
///
/// Two sections are hashed, each prefixed by its entry count so they cannot run together:
///
/// 1. Reference symbols as `(file, name, count)`. This captures the set of referencing
///    files and each `reference_count`, so calling `foo` more times invalidates the graph.
/// 2. Definition symbols as `(file, name, count)`, restricted to names that appear as a
///    reference in any file. `build_graph` resolves each reference to the files that define
///    its name, so renaming such a definition, adding a new defining file, or removing one
///    changes the edges even when no reference changes. Definitions of names nobody
///    references never create an edge, so they are excluded.
///
/// Line numbers are excluded from both sections. Moving a reference or definition to a
/// different line does not change any edge, so it must not invalidate the graph cache.
/// Body-only edits that leave these names unchanged are therefore cache hits.
pub fn compute_symbols_fingerprint(symbol_cache: &HashMap<String, CachedSymbols>) -> String {
    let mut ref_entries: Vec<(&str, &str)> = Vec::new();
    let mut def_entries: Vec<(&str, &str)> = Vec::new();
    for (file, cached) in symbol_cache {
        for sym in &cached.symbols {
            match sym.kind {
                SymbolKind::Reference => ref_entries.push((file.as_str(), sym.name.as_str())),
                SymbolKind::Definition => def_entries.push((file.as_str(), sym.name.as_str())),
            }
        }
    }

    let referenced_names: HashSet<&str> = ref_entries.iter().map(|&(_, name)| name).collect();
    def_entries.retain(|&(_, name)| referenced_names.contains(name));

    let refs = count_runs(ref_entries);
    let defs = count_runs(def_entries);

    let mut hasher = Sha256::new();
    hash_field(&mut hasher, &(refs.len() as u64).to_le_bytes());
    for (file, name, count) in &refs {
        hash_field(&mut hasher, file.as_bytes());
        hash_field(&mut hasher, name.as_bytes());
        hash_field(&mut hasher, &count.to_le_bytes());
    }
    hash_field(&mut hasher, &(defs.len() as u64).to_le_bytes());
    for (file, name, count) in &defs {
        hash_field(&mut hasher, file.as_bytes());
        hash_field(&mut hasher, name.as_bytes());
        hash_field(&mut hasher, &count.to_le_bytes());
    }
    finalize_hex(hasher)
}

/// Sort `(file, name)` pairs and collapse duplicates into `(file, name, occurrences)`.
fn count_runs<'a>(mut entries: Vec<(&'a str, &'a str)>) -> Vec<(&'a str, &'a str, usize)> {
    entries.sort_unstable();
    let mut counted: Vec<(&str, &str, usize)> = Vec::new();
    let mut i = 0;
    while i < entries.len() {
        let mut j = i + 1;
        while j < entries.len() && entries[j] == entries[i] {
            j += 1;
        }
        counted.push((entries[i].0, entries[i].1, j - i));
        i = j;
    }
    counted
}

/// Compute a fingerprint of the source files behind a symbol cache, from each file's path
/// and mtime.
///
/// Used in the map cache key. The rendered map embeds raw source lines, which can change
/// without any change to rankings, names, or line-independent graph inputs. This is
/// deliberately mtime-based: it reads no file contents and reuses the mtime already held
/// in the symbol cache.
pub fn symbol_sources_fingerprint(symbol_cache: &HashMap<String, CachedSymbols>) -> String {
    let mut entries: Vec<(&str, i64)> = symbol_cache
        .iter()
        .map(|(file, cached)| (file.as_str(), cached.mtime))
        .collect();
    entries.sort_unstable();
    let mut hasher = Sha256::new();
    for (file, mtime) in &entries {
        hash_field(&mut hasher, file.as_bytes());
        hash_field(&mut hasher, &mtime.to_le_bytes());
    }
    finalize_hex(hasher)
}

/// Build a directed dependency graph from the symbol cache.
///
/// Nodes are file paths. Edges go from the referencing file to the defining file.
/// Only reference-kind symbols are used to build edges; definition-kind symbols
/// are used to resolve which file owns a given name.
///
/// The `symbols_fingerprint` covers references plus the definitions of referenced names
/// (see [`compute_symbols_fingerprint`]). Adding a definition nobody references does not
/// invalidate the graph; adding, removing, or renaming a definition that a reference resolves
/// to does.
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

    // Step 2: Compute the fingerprint of the symbols that determine the edges.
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
