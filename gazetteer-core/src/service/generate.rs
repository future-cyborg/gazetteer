//! Map generation pipeline: index → graph → rankings → map.
use crate::cache;
use crate::graph::{
    build_graph, compute_symbols_fingerprint, files_list_fingerprint, graph_edges_fingerprint,
    rankings_fingerprint, symbol_sources_fingerprint,
};
use crate::indexer::{index_traversal, relative_path_str};
use crate::mapgen::{CachedMap, MapRequest, generate_map};
use crate::ranking::{compute_rankings_with_symbols, compute_symbol_rankings_with_context};
use crate::traversal::traverse_workspace_with_map_scope;
use rusqlite::Connection;
use std::collections::{HashMap, HashSet};
use tracing::info;

use super::types::*;
use super::{WorkspaceContext, load_all_symbols, workspace_setup_with_config};

/// Build an optimized, token-budgeted map of a workspace. Backs `gazetteer generate`.
///
/// Runs index, graph, rankings, and map in order, reusing each cached stage when its
/// fingerprint still matches. If ranking fails, falls back to an alphabetical file
/// listing. Returns `TokenBudgetTooSmall` when the effective `max_tokens` is below 100.
pub fn service_generate_map(req: GenerateMapRequest) -> Result<GenerateMapResponse, ErrorResponse> {
    let start = std::time::Instant::now();
    let WorkspaceContext {
        workspace,
        global_config,
        conn,
    } = WorkspaceContext::open(&req.workspace_path)?;
    let (_ws_config, mut index_config, registry, meta) =
        workspace_setup_with_config(&workspace, &global_config);

    // Three-tier hierarchy: request-level overrides global default; None means "use global".
    let max_tokens = req
        .constraints
        .max_tokens
        .unwrap_or(global_config.default_token_budget);
    let refresh_mode = if req.options.refresh == RefreshMode::Auto {
        match global_config.default_refresh_mode.as_str() {
            "always" => RefreshMode::Always,
            "files" => RefreshMode::Files,
            _ => RefreshMode::Auto,
        }
    } else {
        req.options.refresh.clone()
    };

    if max_tokens < 100 {
        return Err(ErrorResponse::new(
            ErrorCode::TokenBudgetTooSmall,
            "max_tokens must be >= 100",
        ));
    }

    index_config
        .exclude_patterns
        .extend(req.exclude_patterns.clone());
    // `refresh: always` only skips ranking/map caches — symbol cache is still used.
    // Only an explicit `force_reindex` option re-parses all files from scratch.
    let force = false;

    // Traverse workspace once. The indexing view feeds the symbol cache, and the map view
    // gives all in-scope files (including non-indexed like README.md). `index_config` already
    // carries this request's exclude_patterns, so both views honor exclude_patterns,
    // .gazetteerignore, and .gitignore.
    let traversal = traverse_workspace_with_map_scope(&workspace, &index_config, &meta, |path| {
        registry.get_parser_for_path(path).is_some()
    });

    // Index workspace (updates symbol cache)
    let stats = index_traversal(
        &workspace,
        &traversal.index,
        &index_config,
        &conn,
        &registry,
        &meta,
        force,
    );
    info!(
        files_indexed = stats.files_indexed,
        files_cached = stats.files_cached,
        files_skipped = stats.files_skipped,
        total_symbols = stats.total_symbols,
        "indexing complete"
    );

    let in_scope: HashSet<String> = traversal
        .map_files
        .iter()
        .map(|f| relative_path_str(f, &workspace))
        .collect();

    // Request-scoped view of the persisted symbol cache. Rows for files outside this
    // request's scope (excluded, deleted, newly ignored) stay in the DB untouched but
    // do not participate in this request's graph, rankings, or map.
    let cached_symbols = load_all_symbols(&conn)?;
    let total_cached = cached_symbols.len();
    let symbol_cache: HashMap<String, crate::types::CachedSymbols> = cached_symbols
        .into_iter()
        .filter(|(path, _)| in_scope.contains(path))
        .collect();
    // The stored graph is only valid for the full cache; see `build_or_load_graph`.
    let cache_is_full_scope = symbol_cache.len() == total_cached;
    // The map embeds raw source lines, which the rankings and graph fingerprints do not cover.
    let content_fp = symbol_sources_fingerprint(&symbol_cache);

    let all_files: Vec<String> = {
        let mut v: Vec<String> = in_scope.into_iter().collect();
        v.sort();
        v
    };

    // Load file contents for the renderer (only for files in the symbol cache)
    let mut file_contents: HashMap<String, String> = HashMap::new();
    for file_path in symbol_cache.keys() {
        let abs_path = workspace.join(file_path);
        if let Ok(content) = std::fs::read_to_string(&abs_path) {
            file_contents.insert(file_path.clone(), content);
        }
    }

    let mut context = req.context;
    context.normalize_file_paths();

    // Strategy 2: fall back to simple file listings if graph ranking fails.
    // We attempt the full ranking pipeline; if it panics (e.g. due to a corrupt graph),
    // we fall back to an alphabetical file listing with no symbol-level ranking.
    let ranking_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let graph = build_or_load_graph(
            &conn,
            &req.workspace_path,
            &symbol_cache,
            cache_is_full_scope,
        );
        let rankings = compute_or_load_rankings(
            &conn,
            &req.workspace_path,
            &graph,
            &context,
            &all_files,
            &symbol_cache,
            refresh_mode.clone(),
        );
        let mut options = req.options.clone();
        options.refresh = refresh_mode.clone();
        let output = generate_or_load_map(MapGenParams {
            conn: &conn,
            workspace_path: &req.workspace_path,
            graph: &graph,
            context: &context,
            rankings: &rankings,
            symbol_cache: &symbol_cache,
            all_files: &all_files,
            file_contents: &file_contents,
            content_fp: &content_fp,
            options,
            max_tokens,
            no_active_files_multiplier: global_config.multiplier_when_no_active_files,
            reserved_symbols_per_file: global_config.reserved_symbols_per_file,
        });
        (rankings, output)
    }));

    let (rankings_opt, output) = match ranking_result {
        Ok((rankings, output)) => (Some(rankings), output),
        Err(_) => {
            tracing::warn!("graph ranking failed — falling back to simple file listing");
            let fallback_map = all_files
                .iter()
                .map(|f| f.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            let tokens_used = crate::mapgen::count_tokens(&fallback_map);
            let files_included = all_files.len() as u32;
            (
                None,
                crate::mapgen::OutputMap {
                    map: fallback_map,
                    tokens_used,
                    files_included,
                    symbols_included: 0,
                    included_file_paths: all_files.clone(),
                    included_symbols_per_file: HashMap::new(),
                },
            )
        }
    };

    // Build included_files from the actual map content
    let included_files: Vec<IncludedFile> = output
        .included_file_paths
        .iter()
        .map(|path| {
            let rank = rankings_opt
                .as_ref()
                .and_then(|r| r.rankings.iter().find(|rr| rr.file == *path))
                .map(|r| r.rank)
                .unwrap_or(0.0);
            let symbols = output
                .included_symbols_per_file
                .get(path)
                .map(|syms| {
                    syms.iter()
                        .map(|(name, line, kind)| IncludedSymbol {
                            name: name.clone(),
                            line: *line,
                            kind: kind.clone(),
                        })
                        .collect()
                })
                .unwrap_or_default();
            IncludedFile {
                path: path.clone(),
                rank,
                symbols,
            }
        })
        .collect();

    let generation_time_ms = start.elapsed().as_millis() as u64;
    let total_files = stats.files_indexed;
    let cache_hit_rate = if total_files > 0 {
        stats.files_cached as f64 / total_files as f64
    } else {
        0.0
    };

    info!(
        tokens_used = output.tokens_used,
        files_included = output.files_included,
        symbols_included = output.symbols_included,
        generation_time_ms,
        cache_hit_rate,
        "map generated"
    );

    Ok(GenerateMapResponse {
        map: output.map,
        metadata: MapMetadata {
            tokens_used: output.tokens_used,
            files_included: output.files_included,
            symbols_included: output.symbols_included,
            generation_time_ms,
            cache_hit_rate,
        },
        included_files,
    })
}

/// Build the workspace dependency graph, using the cache when the symbol fingerprint matches.
///
/// `cache_is_full_scope` is false when this request's view omits some cached files.
/// The fingerprint covers references and the definitions of referenced names only, so a graph
/// built from the full cache can match a scoped view's fingerprint while still holding edges
/// to/from the omitted files. In that case the stored graph is neither read nor overwritten.
fn build_or_load_graph(
    conn: &Connection,
    workspace_path: &str,
    symbol_cache: &HashMap<String, crate::types::CachedSymbols>,
    cache_is_full_scope: bool,
) -> crate::graph::WorkspaceGraph {
    if !cache_is_full_scope {
        return build_graph(symbol_cache);
    }
    let symbols_fingerprint = compute_symbols_fingerprint(symbol_cache);
    match cache::get_cached_graph(conn, workspace_path, &symbols_fingerprint) {
        Ok(Some(g)) => g,
        _ => {
            let g = build_graph(symbol_cache);
            let _ = cache::put_cached_graph(conn, workspace_path, &g);
            g
        }
    }
}

/// Compute file-level PageRank rankings, using the cache when the graph fingerprint and context match.
fn compute_or_load_rankings(
    conn: &Connection,
    workspace_path: &str,
    graph: &crate::graph::WorkspaceGraph,
    context: &crate::ranking::RankingContext,
    all_files: &[String],
    symbol_cache: &HashMap<String, crate::types::CachedSymbols>,
    refresh: RefreshMode,
) -> crate::ranking::CachedRankings {
    // Rankings have every in-scope file as a node, so the file set is part of the key.
    // Edge fingerprint alone would let an unchanged graph serve rankings that still list
    // a file excluded by this request.
    let graph_fp = format!(
        "{}|{}",
        graph_edges_fingerprint(graph),
        files_list_fingerprint(all_files)
    );
    let compute_and_store = || {
        let mut r = compute_rankings_with_symbols(graph, context, all_files, Some(symbol_cache));
        r.graph_fingerprint = graph_fp.clone();
        let _ = cache::put_cached_rankings(conn, workspace_path, &r);
        r
    };
    if refresh == RefreshMode::Always {
        compute_and_store()
    } else {
        match cache::get_cached_rankings(
            conn,
            workspace_path,
            &graph_fp,
            &context.active_files,
            &context.mentioned_files,
            &context.mentioned_identifiers,
        ) {
            Ok(Some(r)) => r,
            _ => compute_and_store(),
        }
    }
}

struct MapGenParams<'a> {
    conn: &'a Connection,
    workspace_path: &'a str,
    graph: &'a crate::graph::WorkspaceGraph,
    context: &'a crate::ranking::RankingContext,
    rankings: &'a crate::ranking::CachedRankings,
    symbol_cache: &'a HashMap<String, crate::types::CachedSymbols>,
    all_files: &'a [String],
    file_contents: &'a HashMap<String, String>,
    /// Fingerprint of the source files (see `symbol_sources_fingerprint`).
    content_fp: &'a str,
    options: MapOptions,
    max_tokens: u32,
    no_active_files_multiplier: u32,
    reserved_symbols_per_file: u32,
}

/// Bump whenever `generate_map`'s entry-selection/rendering algorithm changes
/// in a way that would make a previously-cached map's content incorrect or
/// stale (e.g. the Option A reserved-symbols change). Folded into the map
/// cache key so old cached maps are treated as a miss instead of served
/// stale, without needing a full `CACHE_VERSION` bump (which would also wipe
/// the symbols/graph/rankings tables for no reason).
const MAP_ALGO_VERSION: u32 = 2;

/// Generate the output map, using the cache when all inputs match.
fn generate_or_load_map(p: MapGenParams<'_>) -> crate::mapgen::OutputMap {
    let MapGenParams {
        conn,
        workspace_path,
        graph,
        context,
        rankings,
        symbol_cache,
        all_files,
        file_contents,
        content_fp,
        options,
        max_tokens,
        no_active_files_multiplier,
        reserved_symbols_per_file,
    } = p;
    let ranking_fp = rankings_fingerprint(&rankings.rankings);
    let files_fp = files_list_fingerprint(all_files);
    // One key for both lookup and store. The rendered map depends on source content as well
    // as on its file set or rankings, so the content fingerprint is always part of the key.
    let files_mode = options.refresh == RefreshMode::Files;
    let map_fp = if files_mode {
        format!("{files_fp}|{content_fp}|algo{MAP_ALGO_VERSION}")
    } else {
        format!("{ranking_fp}|{content_fp}|algo{MAP_ALGO_VERSION}")
    };

    // Check map cache (skip for Always mode)
    let cached_map = match options.refresh {
        RefreshMode::Always => None,
        RefreshMode::Files => cache::get_cached_map(
            conn,
            &cache::MapCacheKey {
                workspace_path,
                ranking_fingerprint: &map_fp,
                active_files: &[],
                mentioned_files: &context.mentioned_files,
                mentioned_identifiers: &context.mentioned_identifiers,
                max_tokens,
                output_format: options.output_format.as_str(),
                line_truncation: options.line_truncation,
            },
        )
        .ok()
        .flatten(),
        RefreshMode::Auto => cache::get_cached_map(
            conn,
            &cache::MapCacheKey {
                workspace_path,
                ranking_fingerprint: &map_fp,
                active_files: &context.active_files,
                mentioned_files: &context.mentioned_files,
                mentioned_identifiers: &context.mentioned_identifiers,
                max_tokens,
                output_format: options.output_format.as_str(),
                line_truncation: options.line_truncation,
            },
        )
        .ok()
        .flatten(),
    };

    if let Some(ref cm) = cached_map {
        return crate::mapgen::OutputMap {
            map: cm.map.clone(),
            tokens_used: crate::mapgen::count_tokens(&cm.map),
            files_included: cm.included_file_paths.len() as u32,
            symbols_included: cm.symbols_included,
            included_file_paths: cm.included_file_paths.clone(),
            included_symbols_per_file: cm.included_symbols_per_file.clone(),
        };
    }

    // Compute symbol-level rankings
    let ranked_symbols =
        compute_symbol_rankings_with_context(rankings, graph, symbol_cache, Some(context));

    let map_req = MapRequest {
        symbol_cache,
        ranked_symbols: &ranked_symbols,
        rankings,
        active_files: &context.active_files,
        mentioned_files: &context.mentioned_files,
        mentioned_identifiers: &context.mentioned_identifiers,
        max_tokens,
        format: options.output_format,
        line_truncation: options.line_truncation,
        workspace_files: all_files,
        file_contents,
        no_active_files_multiplier,
        reserved_symbols_per_file,
    };
    let out = generate_map(&map_req);

    // Store in map cache — Files mode stores an empty active-file context.
    let cache_af = if files_mode {
        vec![]
    } else {
        context.active_files.clone()
    };
    let _ = cache::put_cached_map(
        conn,
        workspace_path,
        &CachedMap {
            ranking_fingerprint: map_fp,
            active_files: cache_af,
            mentioned_files: context.mentioned_files.clone(),
            mentioned_identifiers: context.mentioned_identifiers.clone(),
            max_tokens,
            map: out.map.clone(),
            generated_at: crate::cache::now_secs(),
            included_file_paths: out.included_file_paths.clone(),
            symbols_included: out.symbols_included,
            included_symbols_per_file: out.included_symbols_per_file.clone(),
            output_format: options.output_format.as_str().to_string(),
            line_truncation: options.line_truncation,
        },
    );

    out
}
