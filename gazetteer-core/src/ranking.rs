//! PageRank-based file and symbol importance scoring.
//!
//! Files are ranked using a weighted PageRank algorithm where edge weights are
//! computed from the request context (active files, mentioned files/identifiers).
//! Symbol-level ranks are then distributed from file ranks proportionally to
//! outgoing edge weights.
//!
//! # Entry points
//!
//! - [`compute_rankings_with_symbols`] — compute file-level PageRank scores.
//! - [`compute_rankings`] — convenience wrapper with no symbol cache (uses graph approximation).
//! - [`compute_symbol_rankings_with_context`] — distribute file ranks to individual symbols.
//! - [`compute_symbol_rankings`] — convenience wrapper with no context.
use crate::graph::GraphEdge;
use crate::parser::{is_long_meaningful_name, is_private_identifier};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// A file's computed PageRank score.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileRank {
    /// Workspace-relative path of the file.
    pub file: String,
    /// PageRank score. Scores across all files sum to approximately 1.0.
    pub rank: f64,
}

/// A symbol with its distributed rank score.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RankedSymbol {
    /// Workspace-relative path of the file that defines the symbol.
    pub file: String,
    /// Symbol name.
    pub name: String,
    /// Line of the definition (1-indexed).
    pub line: u32,
    /// Symbol kind. Always `Definition`, since only definitions are ranked.
    pub kind: crate::types::SymbolKind,
    /// Score distributed from the defining file's rank, in proportion to the weight of the references pointing at it. Symbols with no incoming references share their file's rank evenly across its definitions.
    pub rank: f64,
}

/// Cached ranking result.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CachedRankings {
    /// Fingerprint of the graph these rankings were computed from. The service also folds in the file list.
    pub graph_fingerprint: String,
    /// Active files these rankings were computed with.
    pub active_files: Vec<String>,
    /// Mentioned files these rankings were computed with.
    pub mentioned_files: Vec<String>,
    /// Mentioned identifiers these rankings were computed with.
    pub mentioned_identifiers: Vec<String>,
    /// File ranks, sorted by rank descending.
    pub rankings: Vec<FileRank>,
    /// When the rankings were computed, as Unix seconds.
    pub ranked_at: i64,
}

/// Context for ranking computation.
#[derive(Debug, Clone, Default, serde::Deserialize, JsonSchema)]
#[serde(default)]
pub struct RankingContext {
    /// Files the user is currently working on. Outgoing edges from these files are weighted ×50, and they receive a personalization boost.
    pub active_files: Vec<String>,
    /// Files explicitly mentioned. Outgoing edges from these files are weighted ×10, and they receive a personalization boost.
    pub mentioned_files: Vec<String>,
    /// Identifiers explicitly mentioned. References to these identifiers are weighted ×10.
    pub mentioned_identifiers: Vec<String>,
}

impl RankingContext {
    /// Normalize client-supplied file paths to the forward-slash form used by cache keys.
    ///
    /// Must run before any cache lookup or ranking so that `\`-separated and
    /// `/`-separated requests for the same file are treated identically.
    pub(crate) fn normalize_file_paths(&mut self) {
        for path in self
            .active_files
            .iter_mut()
            .chain(self.mentioned_files.iter_mut())
        {
            *path = crate::paths::normalize_path_str(path);
        }
    }

    /// Convert context vecs to borrowed HashSets for edge weight computation.
    fn to_sets(&self) -> (HashSet<&str>, HashSet<&str>, HashSet<&str>) {
        (
            self.active_files.iter().map(|s| s.as_str()).collect(),
            self.mentioned_files.iter().map(|s| s.as_str()).collect(),
            self.mentioned_identifiers
                .iter()
                .map(|s| s.as_str())
                .collect(),
        )
    }
}

/// Context sets used for edge weight computation.
struct EdgeWeightContext<'a> {
    active_set: &'a HashSet<&'a str>,
    mentioned_file_set: &'a HashSet<&'a str>,
    mentioned_id_set: &'a HashSet<&'a str>,
    def_site_counts: HashMap<String, usize>,
}

impl<'a> EdgeWeightContext<'a> {
    fn new(
        active_set: &'a HashSet<&'a str>,
        mentioned_file_set: &'a HashSet<&'a str>,
        mentioned_id_set: &'a HashSet<&'a str>,
        symbol_cache: Option<&HashMap<String, crate::types::CachedSymbols>>,
        graph_edges: Option<&[GraphEdge]>,
    ) -> Self {
        Self {
            active_set,
            mentioned_file_set,
            mentioned_id_set,
            def_site_counts: build_def_site_counts(symbol_cache, graph_edges),
        }
    }
}

/// Compute the weight of a single graph edge given the ranking context.
///
/// Multipliers (applied to sqrt(reference_count)):
/// - mentioned identifier: ×10
/// - edge from a mentioned file: ×10
/// - long meaningful name: ×10
/// - edge from an active file: ×50
/// - private identifier: ×0.1
/// - defined in >5 files: ×0.1
fn compute_edge_weight(edge: &GraphEdge, ctx: &EdgeWeightContext<'_>) -> f64 {
    let base = (edge.reference_count as f64).sqrt();
    let mut multiplier = 1.0_f64;
    if ctx.mentioned_id_set.contains(edge.identifier.as_str()) {
        multiplier *= 10.0;
    }
    if ctx.mentioned_file_set.contains(edge.from.as_str()) {
        multiplier *= 10.0;
    }
    if is_long_meaningful_name(&edge.identifier) {
        multiplier *= 10.0;
    }
    if ctx.active_set.contains(edge.from.as_str()) {
        multiplier *= 50.0;
    }
    if is_private_identifier(&edge.identifier) {
        multiplier *= 0.1;
    }
    if ctx
        .def_site_counts
        .get(edge.identifier.as_str())
        .copied()
        .unwrap_or(0)
        > 5
    {
        multiplier *= 0.1;
    }
    base * multiplier
}

/// Count the number of distinct files that define each identifier.
/// Uses the symbol cache if available; otherwise approximates from graph edges.
/// Aggregate (identifier, file) pairs into a count of distinct files per identifier.
fn count_distinct_files<'a>(
    pairs: impl Iterator<Item = (&'a str, &'a str)>,
) -> HashMap<String, usize> {
    let mut map: HashMap<&str, HashSet<&str>> = HashMap::new();
    for (id, file) in pairs {
        map.entry(id).or_default().insert(file);
    }
    map.into_iter()
        .map(|(k, v)| (k.to_string(), v.len()))
        .collect()
}

fn build_def_site_counts(
    symbol_cache: Option<&HashMap<String, crate::types::CachedSymbols>>,
    graph_edges: Option<&[GraphEdge]>,
) -> HashMap<String, usize> {
    if let Some(cache) = symbol_cache {
        count_distinct_files(cache.iter().flat_map(|(file, cached)| {
            cached
                .symbols
                .iter()
                .filter(|s| s.kind == crate::types::SymbolKind::Definition)
                .map(move |s| (s.name.as_str(), file.as_str()))
        }))
    } else if let Some(edges) = graph_edges {
        count_distinct_files(edges.iter().map(|e| (e.identifier.as_str(), e.to.as_str())))
    } else {
        HashMap::new()
    }
}

/// Compute file rankings without a symbol cache. Equivalent to [`compute_rankings_with_symbols`] with `None`, so the defined-in-many-places penalty is approximated from graph edges.
pub fn compute_rankings(
    graph: &crate::graph::WorkspaceGraph,
    context: &RankingContext,
    all_files: &[String],
) -> CachedRankings {
    compute_rankings_with_symbols(graph, context, all_files, None)
}

/// Compute PageRank-based file rankings, optionally using the symbol cache for
/// accurate `defined_in_many_places` penalty computation.
pub fn compute_rankings_with_symbols(
    graph: &crate::graph::WorkspaceGraph,
    context: &RankingContext,
    all_files: &[String],
    symbol_cache: Option<&HashMap<String, crate::types::CachedSymbols>>,
) -> CachedRankings {
    use crate::graph::graph_edges_fingerprint;

    let graph_fp = graph_edges_fingerprint(graph);

    // Collect all unique file nodes
    let mut file_set: HashSet<&str> = HashSet::new();
    for f in all_files {
        file_set.insert(f.as_str());
    }
    for edge in &graph.edges {
        file_set.insert(edge.from.as_str());
        file_set.insert(edge.to.as_str());
    }

    let files: Vec<&str> = {
        let mut v: Vec<&str> = file_set.into_iter().collect();
        v.sort();
        v
    };
    let n = files.len();

    if n == 0 {
        return CachedRankings {
            graph_fingerprint: graph_fp,
            active_files: context.active_files.clone(),
            mentioned_files: context.mentioned_files.clone(),
            mentioned_identifiers: context.mentioned_identifiers.clone(),
            rankings: vec![],
            ranked_at: crate::cache::now_secs(),
        };
    }

    // Build index
    let file_idx: HashMap<&str, usize> = files.iter().enumerate().map(|(i, &f)| (f, i)).collect();

    let (active_set, mentioned_file_set, mentioned_id_set) = context.to_sets();

    // Count definition sites per identifier (for defined-in-many-places penalty)
    // Use the symbol cache if available for accurate counts; otherwise approximate from graph edges.
    let ew_ctx = EdgeWeightContext::new(
        &active_set,
        &mentioned_file_set,
        &mentioned_id_set,
        symbol_cache,
        Some(&graph.edges),
    );

    // Build weighted adjacency: edges[from_idx] = Vec<(to_idx, weight)>
    let mut adj: Vec<Vec<(usize, f64)>> = vec![vec![]; n];
    let mut out_weight_sum: Vec<f64> = vec![0.0; n];

    for edge in &graph.edges {
        let Some(&from_idx) = file_idx.get(edge.from.as_str()) else {
            continue;
        };
        let Some(&to_idx) = file_idx.get(edge.to.as_str()) else {
            continue;
        };

        let weight = compute_edge_weight(edge, &ew_ctx);
        adj[from_idx].push((to_idx, weight));
        out_weight_sum[from_idx] += weight;
    }

    // Personalization vector: boost active and mentioned files.
    // Each boosted file gets weight 100/n (a large relative boost), then the
    // vector is normalized to sum to 1.0 so PageRank ranks sum to 1.0.
    let boosted: HashSet<&str> = active_set
        .iter()
        .chain(mentioned_file_set.iter())
        .copied()
        .collect();
    let boost_value = if n > 0 { 100.0 / n as f64 } else { 0.0 };

    let mut personalization: Vec<f64> = vec![0.0; n];
    for &f in &boosted {
        if let Some(&idx) = file_idx.get(f) {
            personalization[idx] = boost_value;
        }
    }
    // If no boosted files, use uniform personalization
    if boosted.is_empty() {
        for p in &mut personalization {
            *p = 1.0 / n as f64;
        }
    } else {
        // Normalize so the personalization vector sums to 1.0
        let total: f64 = personalization.iter().sum();
        if total > 0.0 {
            for p in &mut personalization {
                *p /= total;
            }
        } else {
            // All boosted files are absent from the workspace — fall back to uniform
            // personalization so teleportation is preserved and PageRank remains valid.
            for p in &mut personalization {
                *p = 1.0 / n as f64;
            }
        }
    }

    // Iterative PageRank
    const DAMPING: f64 = 0.85;
    const MAX_ITER: usize = 100;
    const TOLERANCE: f64 = 1e-6;

    let mut rank: Vec<f64> = vec![1.0 / n as f64; n];

    for _ in 0..MAX_ITER {
        let mut new_rank: Vec<f64> = vec![0.0; n];

        // Dangling nodes (no outgoing edges) contribute to personalization
        let dangling_sum: f64 = rank
            .iter()
            .enumerate()
            .filter(|(i, _)| out_weight_sum[*i] == 0.0)
            .map(|(_, &r)| r)
            .sum();

        for i in 0..n {
            // Contribution from dangling nodes (distributed via personalization)
            new_rank[i] += DAMPING * dangling_sum * personalization[i];
            // Contribution from personalization (teleportation)
            new_rank[i] += (1.0 - DAMPING) * personalization[i];
        }

        // Contribution from edges
        for from_idx in 0..n {
            if out_weight_sum[from_idx] == 0.0 {
                continue;
            }
            for &(to_idx, weight) in &adj[from_idx] {
                new_rank[to_idx] += DAMPING * rank[from_idx] * (weight / out_weight_sum[from_idx]);
            }
        }

        // Check convergence
        let delta: f64 = rank
            .iter()
            .zip(new_rank.iter())
            .map(|(a, b)| (a - b).abs())
            .sum();
        rank = new_rank;
        if delta < TOLERANCE {
            break;
        }
    }

    let mut rankings: Vec<FileRank> = files
        .iter()
        .enumerate()
        .map(|(i, &f)| FileRank {
            file: f.to_string(),
            rank: rank[i],
        })
        .collect();
    rankings.sort_by(|a, b| {
        b.rank
            .partial_cmp(&a.rank)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    CachedRankings {
        graph_fingerprint: graph_fp,
        active_files: context.active_files.clone(),
        mentioned_files: context.mentioned_files.clone(),
        mentioned_identifiers: context.mentioned_identifiers.clone(),
        rankings,
        ranked_at: crate::cache::now_secs(),
    }
}

/// Distribute file-level PageRank scores to individual symbols.
///
/// For each file F with rank R:
///   total_edge_weight = sum(weight of all outgoing edges from F)
///   For each outgoing edge E to file T with identifier I:
///     symbol_rank[(T, I)] += R * (E.weight / total_edge_weight)
///
/// Returns symbols sorted by rank descending. Symbols with no incoming edge
/// weight (unreferenced definitions) receive a small residual rank from their
/// file's rank divided equally among all definitions in that file.
pub fn compute_symbol_rankings(
    file_rankings: &CachedRankings,
    graph: &crate::graph::WorkspaceGraph,
    symbol_cache: &HashMap<String, crate::types::CachedSymbols>,
) -> Vec<RankedSymbol> {
    compute_symbol_rankings_with_context(file_rankings, graph, symbol_cache, None)
}

/// Like `compute_symbol_rankings` but applies the same context-dependent edge
/// weights used in PageRank so that symbol proportions match file-level weights.
pub fn compute_symbol_rankings_with_context(
    file_rankings: &CachedRankings,
    graph: &crate::graph::WorkspaceGraph,
    symbol_cache: &HashMap<String, crate::types::CachedSymbols>,
    context: Option<&RankingContext>,
) -> Vec<RankedSymbol> {
    use crate::types::SymbolKind;

    // Build file rank lookup
    let file_rank: HashMap<&str, f64> = file_rankings
        .rankings
        .iter()
        .map(|r| (r.file.as_str(), r.rank))
        .collect();

    // Build context sets for weight multipliers (same as compute_rankings_with_symbols)
    let (active_set, mentioned_file_set, mentioned_id_set) =
        context.map(|ctx| ctx.to_sets()).unwrap_or_default();

    // Count definition sites per identifier (for defined_in_many_places penalty).
    // A "site" is a distinct file — multiple definitions of the same name in one file count as 1.
    let ew_ctx = EdgeWeightContext::new(
        &active_set,
        &mentioned_file_set,
        &mentioned_id_set,
        Some(symbol_cache),
        None,
    );

    // Compute total outgoing edge weight per file
    let mut out_weight_sum: HashMap<&str, f64> = HashMap::new();
    for edge in &graph.edges {
        *out_weight_sum.entry(edge.from.as_str()).or_insert(0.0) +=
            compute_edge_weight(edge, &ew_ctx);
    }

    // Accumulate symbol_rank[(file, name)] from each outgoing edge
    let mut sym_rank: HashMap<(&str, &str), f64> = HashMap::new();
    for edge in &graph.edges {
        let r = file_rank.get(edge.from.as_str()).copied().unwrap_or(0.0);
        let total = out_weight_sum
            .get(edge.from.as_str())
            .copied()
            .unwrap_or(1.0);
        let w = compute_edge_weight(edge, &ew_ctx);
        let contribution = r * (w / total);
        *sym_rank
            .entry((edge.to.as_str(), edge.identifier.as_str()))
            .or_insert(0.0) += contribution;
    }

    // Build the final list: for each definition symbol in each file, look up its rank.
    // Symbols with no incoming edge weight get a residual share of their file's rank.
    let mut result: Vec<RankedSymbol> = Vec::new();

    for (file, cached) in symbol_cache {
        let defs: Vec<&crate::types::Symbol> = cached
            .symbols
            .iter()
            .filter(|s| s.kind == SymbolKind::Definition)
            .collect();

        if defs.is_empty() {
            continue;
        }

        let file_r = file_rank.get(file.as_str()).copied().unwrap_or(0.0);
        let residual_per_sym = file_r / defs.len() as f64;

        for sym in &defs {
            let edge_rank = sym_rank
                .get(&(file.as_str(), sym.name.as_str()))
                .copied()
                .unwrap_or(0.0);
            // Use edge-based rank if available, otherwise residual
            let rank = if edge_rank > 0.0 {
                edge_rank
            } else {
                residual_per_sym
            };
            result.push(RankedSymbol {
                file: file.clone(),
                name: sym.name.clone(),
                line: sym.line,
                kind: sym.kind.clone(),
                rank,
            });
        }
    }

    result.sort_by(|a, b| {
        b.rank
            .partial_cmp(&a.rank)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.file.cmp(&b.file))
            .then(a.line.cmp(&b.line))
    });

    result
}
