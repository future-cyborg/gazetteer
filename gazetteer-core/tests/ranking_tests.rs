/// PageRank scoring and rankings cache tests.
use gazetteer_core::cache;
use gazetteer_core::graph::{WorkspaceGraph, build_graph};
use gazetteer_core::ranking::{
    RankingContext, compute_rankings, compute_symbol_rankings, compute_symbol_rankings_with_context,
};
use gazetteer_core::types::{CachedSymbols, Symbol, SymbolKind};
use std::collections::HashMap;

// ─── Helpers ──────────────────────────────────────────────────────────────────

fn make_symbols(defs: &[&str], refs: &[&str]) -> Vec<Symbol> {
    let mut syms = Vec::new();
    for (i, name) in defs.iter().enumerate() {
        syms.push(Symbol {
            line: i as u32 + 1,
            name: name.to_string(),
            kind: SymbolKind::Definition,
            metadata: None,
        });
    }
    for (i, name) in refs.iter().enumerate() {
        syms.push(Symbol {
            line: i as u32 + 100,
            name: name.to_string(),
            kind: SymbolKind::Reference,
            metadata: None,
        });
    }
    syms
}

fn make_cache(entries: &[(&str, &[&str], &[&str])]) -> HashMap<String, CachedSymbols> {
    entries
        .iter()
        .map(|(file, defs, refs)| {
            (
                file.to_string(),
                CachedSymbols {
                    mtime: 1000,
                    indexed_at: 1000,
                    symbols: make_symbols(defs, refs),
                },
            )
        })
        .collect()
}

fn all_files(cache: &HashMap<String, CachedSymbols>) -> Vec<String> {
    cache.keys().cloned().collect()
}

fn no_context() -> RankingContext {
    RankingContext::default()
}

// ─── PageRank Tests ───────────────────────────────────────────────────────────

#[test]
fn test_heavily_referenced_file_ranks_higher() {
    // File B is referenced 5 times by A; file C is unreferenced.
    // B should rank higher than C.
    let cache = make_cache(&[
        ("a.py", &[], &["foo", "foo", "foo", "foo", "foo"]),
        ("b.py", &["foo"], &[]),
        ("c.py", &["bar"], &[]),
    ]);
    let graph = build_graph(&cache);
    let files = all_files(&cache);
    let rankings = compute_rankings(&graph, &no_context(), &files);

    let rank_b = rankings
        .rankings
        .iter()
        .find(|r| r.file == "b.py")
        .map(|r| r.rank)
        .unwrap_or(0.0);
    let rank_c = rankings
        .rankings
        .iter()
        .find(|r| r.file == "c.py")
        .map(|r| r.rank)
        .unwrap_or(0.0);

    assert!(
        rank_b > rank_c,
        "b.py (heavily referenced) should rank higher than c.py (unreferenced), b={rank_b}, c={rank_c}"
    );
}

#[test]
fn test_active_file_referencer_boosts_target() {
    // a.py references foo (defined in b.py).
    // When a.py is active, the edge a→b gets 50x multiplier.
    // b.py should rank higher when a.py is active vs when no file is active.
    let cache = make_cache(&[
        ("a.py", &[], &["foo"]),
        ("b.py", &["foo"], &[]),
        ("c.py", &["bar"], &[]),
        ("d.py", &["bar"], &[]),
    ]);
    let graph = build_graph(&cache);
    let files = all_files(&cache);

    let ctx_a_active = RankingContext {
        active_files: vec!["a.py".to_string()],
        ..Default::default()
    };
    let ctx_no_active = no_context();

    let rankings_a = compute_rankings(&graph, &ctx_a_active, &files);
    let rankings_none = compute_rankings(&graph, &ctx_no_active, &files);

    // a.py itself should rank higher when it is the active file (personalization boost)
    let rank_a_when_active = rankings_a
        .rankings
        .iter()
        .find(|r| r.file == "a.py")
        .map(|r| r.rank)
        .unwrap_or(0.0);
    let rank_a_when_none = rankings_none
        .rankings
        .iter()
        .find(|r| r.file == "a.py")
        .map(|r| r.rank)
        .unwrap_or(0.0);
    assert!(
        rank_a_when_active > rank_a_when_none,
        "a.py should rank higher when it is the active file, active={rank_a_when_active}, none={rank_a_when_none}"
    );

    // b.py (referenced by a.py) should rank higher when a.py is active (50x edge multiplier)
    let rank_b_when_active = rankings_a
        .rankings
        .iter()
        .find(|r| r.file == "b.py")
        .map(|r| r.rank)
        .unwrap_or(0.0);
    let rank_b_when_none = rankings_none
        .rankings
        .iter()
        .find(|r| r.file == "b.py")
        .map(|r| r.rank)
        .unwrap_or(0.0);
    assert!(
        rank_b_when_active > rank_b_when_none,
        "b.py should rank higher when its referencer (a.py) is active, active={rank_b_when_active}, none={rank_b_when_none}"
    );
}

#[test]
fn test_mentioned_identifier_boosts_edge() {
    // A references `calculate_score` (defined in B) and `other` (defined in C).
    // When calculate_score is mentioned, B should rank higher than C.
    let cache = make_cache(&[
        ("a.py", &[], &["calculate_score", "other"]),
        ("b.py", &["calculate_score"], &[]),
        ("c.py", &["other"], &[]),
    ]);
    let graph = build_graph(&cache);
    let files = all_files(&cache);

    let ctx = RankingContext {
        mentioned_identifiers: vec!["calculate_score".to_string()],
        ..Default::default()
    };

    let rankings = compute_rankings(&graph, &ctx, &files);

    let rank_b = rankings
        .rankings
        .iter()
        .find(|r| r.file == "b.py")
        .map(|r| r.rank)
        .unwrap_or(0.0);
    let rank_c = rankings
        .rankings
        .iter()
        .find(|r| r.file == "c.py")
        .map(|r| r.rank)
        .unwrap_or(0.0);

    assert!(
        rank_b > rank_c,
        "b.py (defines mentioned identifier) should rank higher, b={rank_b}, c={rank_c}"
    );
}

#[test]
fn test_mentioned_file_boosts_its_targets() {
    // A references foo (defined in B). When A is a mentioned file, B should rank higher.
    let cache = make_cache(&[
        ("a.py", &[], &["foo"]),
        ("b.py", &["foo"], &[]),
        ("c.py", &["bar"], &[]),
        ("d.py", &["bar"], &[]),
    ]);
    let graph = build_graph(&cache);
    let files = all_files(&cache);

    let ctx_with_mention = RankingContext {
        mentioned_files: vec!["a.py".to_string()],
        ..Default::default()
    };
    let ctx_no_mention = no_context();

    let r_with = compute_rankings(&graph, &ctx_with_mention, &files);
    let r_without = compute_rankings(&graph, &ctx_no_mention, &files);

    let rank_b_with = r_with
        .rankings
        .iter()
        .find(|r| r.file == "b.py")
        .map(|r| r.rank)
        .unwrap_or(0.0);
    let rank_b_without = r_without
        .rankings
        .iter()
        .find(|r| r.file == "b.py")
        .map(|r| r.rank)
        .unwrap_or(0.0);

    assert!(
        rank_b_with > rank_b_without,
        "b.py should rank higher when a.py (its referencer) is mentioned, with={rank_b_with}, without={rank_b_without}"
    );
}

#[test]
fn test_private_identifier_penalty() {
    // A references `_private` (defined in B) and `public_func` (defined in C).
    // C should rank higher due to private identifier penalty on B's edge.
    let cache = make_cache(&[
        ("a.py", &[], &["_private", "public_func"]),
        ("b.py", &["_private"], &[]),
        ("c.py", &["public_func"], &[]),
    ]);
    let graph = build_graph(&cache);
    let files = all_files(&cache);

    let rankings = compute_rankings(&graph, &no_context(), &files);

    let rank_b = rankings
        .rankings
        .iter()
        .find(|r| r.file == "b.py")
        .map(|r| r.rank)
        .unwrap_or(0.0);
    let rank_c = rankings
        .rankings
        .iter()
        .find(|r| r.file == "c.py")
        .map(|r| r.rank)
        .unwrap_or(0.0);

    assert!(
        rank_c > rank_b,
        "c.py (public identifier) should rank higher than b.py (private identifier), c={rank_c}, b={rank_b}"
    );
}

#[test]
fn test_defined_in_many_places_penalty() {
    // `DataModel` is defined in 6 files (>5 threshold). `unique_func` is defined in 1.
    // A references both. The file defining unique_func should rank higher.
    let mut cache: HashMap<String, CachedSymbols> = HashMap::new();

    // 6 files define DataModel
    for i in 0..6 {
        cache.insert(
            format!("model_{i}.py"),
            CachedSymbols {
                mtime: 1000,
                indexed_at: 1000,
                symbols: vec![Symbol {
                    line: 1,
                    name: "DataModel".to_string(),
                    kind: SymbolKind::Definition,
                    metadata: None,
                }],
            },
        );
    }
    // 1 file defines unique_func
    cache.insert(
        "utils.py".to_string(),
        CachedSymbols {
            mtime: 1000,
            indexed_at: 1000,
            symbols: vec![Symbol {
                line: 1,
                name: "unique_func".to_string(),
                kind: SymbolKind::Definition,
                metadata: None,
            }],
        },
    );
    // main.py references both
    cache.insert(
        "main.py".to_string(),
        CachedSymbols {
            mtime: 1000,
            indexed_at: 1000,
            symbols: vec![
                Symbol {
                    line: 5,
                    name: "DataModel".to_string(),
                    kind: SymbolKind::Reference,
                    metadata: None,
                },
                Symbol {
                    line: 6,
                    name: "unique_func".to_string(),
                    kind: SymbolKind::Reference,
                    metadata: None,
                },
            ],
        },
    );

    let graph = build_graph(&cache);
    let files: Vec<String> = cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &no_context(), &files);

    let rank_utils = rankings
        .rankings
        .iter()
        .find(|r| r.file == "utils.py")
        .map(|r| r.rank)
        .unwrap_or(0.0);
    // Average rank of model files
    let avg_model_rank: f64 = (0..6)
        .map(|i| {
            rankings
                .rankings
                .iter()
                .find(|r| r.file == format!("model_{i}.py"))
                .map(|r| r.rank)
                .unwrap_or(0.0)
        })
        .sum::<f64>()
        / 6.0;

    assert!(
        rank_utils > avg_model_rank,
        "utils.py (unique definition) should rank higher than model files (defined in many places), utils={rank_utils}, avg_model={avg_model_rank}"
    );
}

#[test]
fn test_ranking_stability() {
    // Two identical runs should produce identical rankings.
    let cache = make_cache(&[
        ("a.py", &[], &["foo", "bar"]),
        ("b.py", &["foo"], &[]),
        ("c.py", &["bar"], &[]),
    ]);
    let graph = build_graph(&cache);
    let files = all_files(&cache);

    let r1 = compute_rankings(&graph, &no_context(), &files);
    let r2 = compute_rankings(&graph, &no_context(), &files);

    assert_eq!(r1.rankings.len(), r2.rankings.len());
    for (a, b) in r1.rankings.iter().zip(r2.rankings.iter()) {
        assert_eq!(a.file, b.file, "ranking order should be stable");
        assert!(
            (a.rank - b.rank).abs() < 1e-10,
            "rank values should be identical"
        );
    }
}

#[test]
fn test_no_active_files_uses_uniform_personalization() {
    // With no active files, all files should get uniform personalization.
    // Rankings should still be computed without panicking.
    let cache = make_cache(&[("a.py", &[], &["foo"]), ("b.py", &["foo"], &[])]);
    let graph = build_graph(&cache);
    let files = all_files(&cache);

    let rankings = compute_rankings(&graph, &no_context(), &files);
    assert_eq!(rankings.rankings.len(), 2);
    // All ranks should sum to approximately 1.0
    let total: f64 = rankings.rankings.iter().map(|r| r.rank).sum();
    assert!(
        (total - 1.0).abs() < 0.01,
        "ranks should sum to ~1.0, got {total}"
    );
}

#[test]
fn test_empty_graph_rankings() {
    let graph = WorkspaceGraph {
        symbols_fingerprint: "empty".to_string(),
        edges: vec![],
        built_at: 0,
    };
    let rankings = compute_rankings(&graph, &no_context(), &[]);
    assert!(
        rankings.rankings.is_empty(),
        "empty graph should produce empty rankings"
    );
}

// ─── Rankings Cache Tests ─────────────────────────────────────────────────────

#[test]
fn test_rankings_cache_stores_and_retrieves() {
    let conn = cache::open_memory_cache().unwrap();

    let cache_data = make_cache(&[("a.py", &[], &["foo"]), ("b.py", &["foo"], &[])]);
    let graph = build_graph(&cache_data);
    let files = all_files(&cache_data);
    let rankings = compute_rankings(&graph, &no_context(), &files);

    cache::put_cached_rankings(&conn, "/ws", &rankings).unwrap();

    let cached =
        cache::get_cached_rankings(&conn, "/ws", &rankings.graph_fingerprint, &[], &[], &[])
            .unwrap()
            .expect("should be a cache hit");

    assert_eq!(cached.rankings.len(), rankings.rankings.len());
}

#[test]
fn test_rankings_cache_miss_on_graph_fingerprint_change() {
    let conn = cache::open_memory_cache().unwrap();

    let cache_data = make_cache(&[("a.py", &[], &["foo"]), ("b.py", &["foo"], &[])]);
    let graph = build_graph(&cache_data);
    let files = all_files(&cache_data);
    let rankings = compute_rankings(&graph, &no_context(), &files);

    cache::put_cached_rankings(&conn, "/ws", &rankings).unwrap();

    let result =
        cache::get_cached_rankings(&conn, "/ws", "different-fingerprint", &[], &[], &[]).unwrap();
    assert!(
        result.is_none(),
        "different graph fingerprint should be a cache miss"
    );
}

#[test]
fn test_rankings_cache_miss_on_context_change() {
    let conn = cache::open_memory_cache().unwrap();

    let cache_data = make_cache(&[("a.py", &[], &["foo"]), ("b.py", &["foo"], &[])]);
    let graph = build_graph(&cache_data);
    let files = all_files(&cache_data);
    let rankings = compute_rankings(&graph, &no_context(), &files);

    cache::put_cached_rankings(&conn, "/ws", &rankings).unwrap();

    // Same graph fingerprint but different active files
    let result = cache::get_cached_rankings(
        &conn,
        "/ws",
        &rankings.graph_fingerprint,
        &["a.py".to_string()],
        &[],
        &[],
    )
    .unwrap();
    assert!(
        result.is_none(),
        "changed active files should be a cache miss"
    );
}

#[test]
fn test_graph_cache_hit_rankings_recomputed_on_context_change() {
    // Given unchanged graph but changed active files:
    // graph cache should be hit, only rankings recomputed.
    let conn = cache::open_memory_cache().unwrap();

    let cache_data = make_cache(&[("a.py", &[], &["foo"]), ("b.py", &["foo"], &[])]);
    let graph = build_graph(&cache_data);
    let fp = graph.symbols_fingerprint.clone();
    let files = all_files(&cache_data);

    // Store graph
    cache::put_cached_graph(&conn, "/ws", &graph).unwrap();

    // Store rankings with no context
    let r1 = compute_rankings(&graph, &no_context(), &files);
    cache::put_cached_rankings(&conn, "/ws", &r1).unwrap();

    // Graph cache should still be hit (same fingerprint)
    let cached_graph = cache::get_cached_graph(&conn, "/ws", &fp).unwrap();
    assert!(cached_graph.is_some(), "graph cache should be hit");

    // Rankings cache should miss (different active files)
    let ctx_new = RankingContext {
        active_files: vec!["a.py".to_string()],
        ..Default::default()
    };
    let cached_rankings = cache::get_cached_rankings(
        &conn,
        "/ws",
        &fp,
        &ctx_new.active_files,
        &ctx_new.mentioned_files,
        &ctx_new.mentioned_identifiers,
    )
    .unwrap();
    assert!(
        cached_rankings.is_none(),
        "rankings cache should miss on context change"
    );

    // Recompute rankings with new context — should succeed
    let r2 = compute_rankings(&graph, &ctx_new, &files);
    assert_eq!(r2.rankings.len(), 2);
}

#[test]
fn test_rankings_cache_hit_on_same_context() {
    let conn = cache::open_memory_cache().unwrap();

    let cache_data = make_cache(&[("a.py", &[], &["foo"]), ("b.py", &["foo"], &[])]);
    let graph = build_graph(&cache_data);
    let files = all_files(&cache_data);
    let ctx = RankingContext {
        active_files: vec!["a.py".to_string()],
        mentioned_identifiers: vec!["foo".to_string()],
        ..Default::default()
    };
    let rankings = compute_rankings(&graph, &ctx, &files);
    cache::put_cached_rankings(&conn, "/ws", &rankings).unwrap();

    let cached = cache::get_cached_rankings(
        &conn,
        "/ws",
        &rankings.graph_fingerprint,
        &ctx.active_files,
        &ctx.mentioned_files,
        &ctx.mentioned_identifiers,
    )
    .unwrap();
    assert!(cached.is_some(), "same context should be a cache hit");
}

// ─── Symbol Ranking def_site_counts Tests ────────────────────────

#[test]
fn test_symbol_ranking_defined_in_many_places_counts_distinct_files() {
    // "DataModel" is defined twice in the SAME file — should count as 1 site, not 2.
    // "unique_func" is defined in 1 file.
    // Both should NOT trigger the >5 sites penalty.
    use gazetteer_core::ranking::compute_symbol_rankings;
    use gazetteer_core::types::SymbolKind;

    let mut cache: HashMap<String, CachedSymbols> = HashMap::new();
    // One file defines DataModel twice (e.g. overloaded or redefined)
    cache.insert(
        "model.py".to_string(),
        CachedSymbols {
            mtime: 1000,
            indexed_at: 1000,
            symbols: vec![
                Symbol {
                    line: 1,
                    name: "DataModel".to_string(),
                    kind: SymbolKind::Definition,
                    metadata: None,
                },
                Symbol {
                    line: 50,
                    name: "DataModel".to_string(),
                    kind: SymbolKind::Definition,
                    metadata: None,
                },
            ],
        },
    );
    cache.insert(
        "utils.py".to_string(),
        CachedSymbols {
            mtime: 1000,
            indexed_at: 1000,
            symbols: vec![Symbol {
                line: 1,
                name: "unique_func".to_string(),
                kind: SymbolKind::Definition,
                metadata: None,
            }],
        },
    );
    // main.py references both
    cache.insert(
        "main.py".to_string(),
        CachedSymbols {
            mtime: 1000,
            indexed_at: 1000,
            symbols: vec![
                Symbol {
                    line: 5,
                    name: "DataModel".to_string(),
                    kind: SymbolKind::Reference,
                    metadata: None,
                },
                Symbol {
                    line: 6,
                    name: "unique_func".to_string(),
                    kind: SymbolKind::Reference,
                    metadata: None,
                },
            ],
        },
    );

    let graph = build_graph(&cache);
    let files: Vec<String> = cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &no_context(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &cache);

    // DataModel is defined in only 1 file (model.py) — no penalty should apply.
    // Both DataModel and unique_func should have similar treatment (no penalty).
    // The key assertion: DataModel's rank should NOT be penalized to near-zero.
    let dm_rank = ranked
        .iter()
        .filter(|s| s.name == "DataModel")
        .map(|s| s.rank)
        .fold(0.0_f64, f64::max);
    let uf_rank = ranked
        .iter()
        .find(|s| s.name == "unique_func")
        .map(|s| s.rank)
        .unwrap_or(0.0);

    // Both are referenced once from main.py — ranks should be comparable (within 10x)
    assert!(
        dm_rank > 0.0 && uf_rank > 0.0,
        "both symbols should have positive rank"
    );
    // DataModel defined twice in same file should NOT be penalized as if in 6 files
    let ratio = if uf_rank > dm_rank {
        uf_rank / dm_rank
    } else {
        dm_rank / uf_rank
    };
    assert!(
        ratio < 10.0,
        "DataModel (2 defs in 1 file) and unique_func should have similar ranks, ratio={ratio}"
    );
}

// ─── Long Meaningful Name Multiplier ─────────────────────────────────────────

#[test]
fn test_long_meaningful_name_boosts_rank() {
    // Edge with a long meaningful name (≥8 chars, snake_case or camelCase) should
    // receive a ×10 multiplier.
    //
    // Setup: two files each referenced once from main.py.
    //   - "model.py" defines `process_data` (long meaningful name, ≥8 chars, has _)
    //   - "util.py"  defines `fn` (short name, no multiplier)
    // With no active files, the long-name edge gets ×10 weight, so model.py should
    // rank significantly higher than util.py.
    let cache = make_cache(&[
        ("main.py", &[], &["process_data", "fn"]),
        ("model.py", &["process_data"], &[]),
        ("util.py", &["fn"], &[]),
    ]);
    let graph = build_graph(&cache);
    let files: Vec<String> = cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &no_context(), &files);

    let rank_of = |name: &str| {
        rankings
            .rankings
            .iter()
            .find(|r| r.file == name)
            .map(|r| r.rank)
            .unwrap_or(0.0)
    };

    let model_rank = rank_of("model.py");
    let util_rank = rank_of("util.py");

    assert!(
        model_rank > util_rank,
        "model.py (long meaningful name 'process_data') should rank higher than util.py ('fn'), \
         got model={model_rank:.4} util={util_rank:.4}"
    );
}

// ─── Symbol Ranking Output Tests ──────────────────────────────────

#[test]
fn test_symbol_ranking_proportional_distribution_formula() {
    // a.py references foo (→ b.py) and bar (→ c.py) with equal reference_count=1.
    // b.py and c.py should receive equal rank from a.py's outgoing edges.
    let cache = make_cache(&[
        ("a.py", &[], &["foo", "bar"]),
        ("b.py", &["foo"], &[]),
        ("c.py", &["bar"], &[]),
    ]);
    let graph = build_graph(&cache);
    let files = all_files(&cache);
    let rankings = compute_rankings(&graph, &no_context(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &cache);

    let foo_rank = ranked
        .iter()
        .find(|s| s.name == "foo")
        .map(|s| s.rank)
        .unwrap_or(0.0);
    let bar_rank = ranked
        .iter()
        .find(|s| s.name == "bar")
        .map(|s| s.rank)
        .unwrap_or(0.0);

    assert!(foo_rank > 0.0, "foo should have positive rank");
    assert!(bar_rank > 0.0, "bar should have positive rank");
    // With equal edge weights, foo and bar should receive equal rank from a.py
    let ratio = if foo_rank > bar_rank {
        foo_rank / bar_rank
    } else {
        bar_rank / foo_rank
    };
    assert!(
        ratio < 1.01,
        "foo and bar should have equal rank (equal edge weights), ratio={ratio}"
    );
}

#[test]
fn test_ranked_symbols_retain_correct_line_numbers() {
    // Symbols should retain their original line numbers from the symbol cache.
    let cache = make_cache(&[("a.py", &[], &["foo"]), ("b.py", &["foo"], &[])]);
    // b.py defines foo at line 42
    let mut cache = cache;
    cache.insert(
        "b.py".to_string(),
        CachedSymbols {
            mtime: 1000,
            indexed_at: 1000,
            symbols: vec![Symbol {
                line: 42,
                name: "foo".to_string(),
                kind: SymbolKind::Definition,
                metadata: None,
            }],
        },
    );

    let graph = build_graph(&cache);
    let files = all_files(&cache);
    let rankings = compute_rankings(&graph, &no_context(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &cache);

    let foo = ranked
        .iter()
        .find(|s| s.name == "foo" && s.file == "b.py")
        .expect("foo should be in ranked output");
    assert_eq!(
        foo.line, 42,
        "ranked symbol should retain original line number"
    );
}

#[test]
fn test_ranked_symbols_retain_correct_kind_values() {
    // Definition-kind symbols should appear in ranked output with kind=Definition.
    let cache = make_cache(&[("a.py", &[], &["foo"]), ("b.py", &["foo"], &[])]);
    let graph = build_graph(&cache);
    let files = all_files(&cache);
    let rankings = compute_rankings(&graph, &no_context(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &cache);

    let foo = ranked
        .iter()
        .find(|s| s.name == "foo" && s.file == "b.py")
        .expect("foo should be in ranked output");
    assert_eq!(
        foo.kind,
        SymbolKind::Definition,
        "ranked symbol should retain kind=Definition"
    );
}

#[test]
fn test_ranked_symbols_sorted_descending_by_rank() {
    // The ranked symbol list should be sorted by rank descending.
    let cache = make_cache(&[
        ("a.py", &[], &["foo", "foo", "foo", "foo", "foo"]), // 5 refs to foo
        ("b.py", &["foo"], &[]),
        ("c.py", &["bar"], &[]),
        ("d.py", &[], &["bar"]),
    ]);
    let graph = build_graph(&cache);
    let files = all_files(&cache);
    let rankings = compute_rankings(&graph, &no_context(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &cache);

    for window in ranked.windows(2) {
        assert!(
            window[0].rank >= window[1].rank,
            "ranked symbols should be sorted descending: {} ({}) >= {} ({})",
            window[0].name,
            window[0].rank,
            window[1].name,
            window[1].rank
        );
    }
}

#[test]
fn test_both_active_file_mechanisms_apply_simultaneously() {
    // When a.py is active:
    //   1. Edge weight multiplier: edges FROM a.py get 50x
    //   2. Personalization vector: a.py itself gets boosted
    // Both should apply simultaneously — b.py (referenced by a.py) should rank
    // significantly higher than c.py (unreferenced by a.py).
    let cache = make_cache(&[
        ("a.py", &[], &["foo"]),
        ("b.py", &["foo"], &[]),
        ("c.py", &["bar"], &[]),
        ("d.py", &["bar"], &[]),
        ("e.py", &[], &["bar"]),
    ]);
    let graph = build_graph(&cache);
    let files = all_files(&cache);

    let ctx = RankingContext {
        active_files: vec!["a.py".to_string()],
        ..Default::default()
    };
    let rankings = compute_rankings(&graph, &ctx, &files);
    let ranked = compute_symbol_rankings_with_context(&rankings, &graph, &cache, Some(&ctx));

    // a.py should be boosted (personalization)
    let rank_a = rankings
        .rankings
        .iter()
        .find(|r| r.file == "a.py")
        .map(|r| r.rank)
        .unwrap_or(0.0);
    // b.py should be boosted (edge weight from active a.py)
    let rank_b = rankings
        .rankings
        .iter()
        .find(|r| r.file == "b.py")
        .map(|r| r.rank)
        .unwrap_or(0.0);
    // c.py should not be boosted
    let rank_c = rankings
        .rankings
        .iter()
        .find(|r| r.file == "c.py")
        .map(|r| r.rank)
        .unwrap_or(0.0);

    assert!(
        rank_a > rank_c,
        "active file a.py should rank higher than unrelated c.py, a={rank_a}, c={rank_c}"
    );
    assert!(
        rank_b > rank_c,
        "b.py (referenced by active a.py) should rank higher than c.py, b={rank_b}, c={rank_c}"
    );
    // ranked symbols should be non-empty
    assert!(!ranked.is_empty(), "ranked symbols should be non-empty");
}

#[test]
fn test_file_both_active_and_mentioned_gets_both_boosts() {
    // When a.py is both active AND mentioned, it should receive both boosts.
    // Its rank should be higher than when it is only active or only mentioned.
    let cache = make_cache(&[
        ("a.py", &[], &["foo"]),
        ("b.py", &["foo"], &[]),
        ("c.py", &["bar"], &[]),
        ("d.py", &[], &["bar"]),
    ]);
    let graph = build_graph(&cache);
    let files = all_files(&cache);

    let ctx_both = RankingContext {
        active_files: vec!["a.py".to_string()],
        mentioned_files: vec!["a.py".to_string()],
        ..Default::default()
    };
    let ctx_active_only = RankingContext {
        active_files: vec!["a.py".to_string()],
        ..Default::default()
    };
    let ctx_mentioned_only = RankingContext {
        mentioned_files: vec!["a.py".to_string()],
        ..Default::default()
    };

    let r_both = compute_rankings(&graph, &ctx_both, &files);
    let r_active = compute_rankings(&graph, &ctx_active_only, &files);
    let r_mentioned = compute_rankings(&graph, &ctx_mentioned_only, &files);

    let rank_b_both = r_both
        .rankings
        .iter()
        .find(|r| r.file == "b.py")
        .map(|r| r.rank)
        .unwrap_or(0.0);
    let rank_b_active = r_active
        .rankings
        .iter()
        .find(|r| r.file == "b.py")
        .map(|r| r.rank)
        .unwrap_or(0.0);
    let rank_b_mentioned = r_mentioned
        .rankings
        .iter()
        .find(|r| r.file == "b.py")
        .map(|r| r.rank)
        .unwrap_or(0.0);

    // b.py is referenced by a.py; when a.py is both active (50x) and mentioned (10x),
    // the edge weight is 50x * 10x = 500x, so b.py should rank higher than with either alone.
    assert!(
        rank_b_both >= rank_b_active,
        "b.py should rank at least as high when a.py is both active+mentioned vs active-only, both={rank_b_both}, active={rank_b_active}"
    );
    assert!(
        rank_b_both >= rank_b_mentioned,
        "b.py should rank at least as high when a.py is both active+mentioned vs mentioned-only, both={rank_b_both}, mentioned={rank_b_mentioned}"
    );
}

#[test]
fn test_different_active_files_produce_different_ranked_outputs() {
    // Two requests with different active_files should produce different ranked symbol orders.
    let cache = make_cache(&[
        ("a.py", &[], &["foo"]),
        ("b.py", &["foo"], &[]),
        ("c.py", &[], &["bar"]),
        ("d.py", &["bar"], &[]),
    ]);
    let graph = build_graph(&cache);
    let files = all_files(&cache);

    let ctx_a = RankingContext {
        active_files: vec!["a.py".to_string()],
        ..Default::default()
    };
    let ctx_c = RankingContext {
        active_files: vec!["c.py".to_string()],
        ..Default::default()
    };

    let r_a = compute_rankings(&graph, &ctx_a, &files);
    let r_c = compute_rankings(&graph, &ctx_c, &files);

    let ranked_a = compute_symbol_rankings_with_context(&r_a, &graph, &cache, Some(&ctx_a));
    let ranked_c = compute_symbol_rankings_with_context(&r_c, &graph, &cache, Some(&ctx_c));

    // When a.py is active, foo (defined in b.py) should rank higher than bar (defined in d.py)
    let foo_rank_a = ranked_a
        .iter()
        .find(|s| s.name == "foo")
        .map(|s| s.rank)
        .unwrap_or(0.0);
    let bar_rank_a = ranked_a
        .iter()
        .find(|s| s.name == "bar")
        .map(|s| s.rank)
        .unwrap_or(0.0);

    // When c.py is active, bar (defined in d.py) should rank higher than foo (defined in b.py)
    let foo_rank_c = ranked_c
        .iter()
        .find(|s| s.name == "foo")
        .map(|s| s.rank)
        .unwrap_or(0.0);
    let bar_rank_c = ranked_c
        .iter()
        .find(|s| s.name == "bar")
        .map(|s| s.rank)
        .unwrap_or(0.0);

    assert!(
        foo_rank_a > bar_rank_a,
        "when a.py active, foo should rank higher than bar, foo={foo_rank_a}, bar={bar_rank_a}"
    );
    assert!(
        bar_rank_c > foo_rank_c,
        "when c.py active, bar should rank higher than foo, bar={bar_rank_c}, foo={foo_rank_c}"
    );
}

#[test]
fn test_pagerank_converges_within_max_iterations() {
    // 3-file cycle: a -> b -> c -> a
    let cache = make_cache(&[
        ("a.py", &["a_fn"], &["b_fn"]),
        ("b.py", &["b_fn"], &["c_fn"]),
        ("c.py", &["c_fn"], &["a_fn"]),
    ]);
    let graph = build_graph(&cache);
    let files = all_files(&cache);
    let rankings = compute_rankings(&graph, &no_context(), &files);

    assert!(
        !rankings.rankings.is_empty(),
        "rankings should be non-empty"
    );
    for rank in rankings.rankings.iter().map(|r| r.rank) {
        assert!(rank.is_finite(), "rank should be finite, got {rank}");
        assert!(rank > 0.0, "rank should be positive, got {rank}");
    }
}

#[test]
fn test_dangling_node_rank_redistributed() {
    // a.py has no outgoing edges (dangling). b.py references foo in a.py.
    let cache = make_cache(&[("a.py", &["foo"], &[]), ("b.py", &[], &["foo"])]);
    let graph = build_graph(&cache);
    let files = all_files(&cache);
    let rankings = compute_rankings(&graph, &no_context(), &files);

    let rank_a = rankings
        .rankings
        .iter()
        .find(|r| r.file == "a.py")
        .map(|r| r.rank)
        .unwrap_or(0.0);
    assert!(
        rank_a > 0.0,
        "dangling node a.py should have positive rank, got {rank_a}"
    );
}

#[test]
fn test_ranks_sum_to_approximately_one_with_personalization() {
    let cache = make_cache(&[
        ("a.py", &[], &["foo"]),
        ("b.py", &["foo"], &[]),
        ("c.py", &[], &["bar"]),
        ("d.py", &["bar"], &[]),
    ]);
    let graph = build_graph(&cache);
    let files = all_files(&cache);
    let ctx = RankingContext {
        active_files: vec!["a.py".to_string()],
        ..Default::default()
    };
    let rankings = compute_rankings(&graph, &ctx, &files);

    let total: f64 = rankings.rankings.iter().map(|r| r.rank).sum();
    assert!(
        (0.99..=1.01).contains(&total),
        "rank sum should be ~1.0 with personalization, got {total}"
    );
}

#[test]
fn test_mentioned_identifier_boosts_defining_symbol() {
    // a.py references both calculate_total and bar so edge weights compete.
    // c.py references bar and baz to dilute its contribution to bar.
    let cache = make_cache(&[
        ("a.py", &[], &["calculate_total", "bar"]),
        ("b.py", &["calculate_total"], &[]),
        ("c.py", &[], &["bar", "baz"]),
        ("d.py", &["bar"], &[]),
        ("e.py", &["baz"], &[]),
    ]);
    let graph = build_graph(&cache);
    let files = all_files(&cache);
    let ctx = RankingContext {
        mentioned_identifiers: vec!["calculate_total".to_string()],
        ..Default::default()
    };

    let rankings = compute_rankings(&graph, &ctx, &files);
    let ranked = compute_symbol_rankings_with_context(&rankings, &graph, &cache, Some(&ctx));

    let calc_rank = ranked
        .iter()
        .find(|s| s.name == "calculate_total")
        .map(|s| s.rank)
        .unwrap_or(0.0);
    let bar_rank = ranked
        .iter()
        .find(|s| s.name == "bar")
        .map(|s| s.rank)
        .unwrap_or(0.0);

    assert!(
        calc_rank > bar_rank,
        "calculate_total should rank higher than bar when mentioned, calc={calc_rank}, bar={bar_rank}"
    );
}

#[test]
fn test_mentioned_file_boosts_symbols_in_that_file() {
    let cache = make_cache(&[
        ("a.py", &[], &["foo"]),
        ("b.py", &["foo"], &[]),
        ("c.py", &[], &["bar"]),
        ("d.py", &["bar"], &[]),
    ]);
    let graph = build_graph(&cache);
    let files = all_files(&cache);
    let ctx = RankingContext {
        mentioned_files: vec!["a.py".to_string()],
        ..Default::default()
    };

    let rankings = compute_rankings(&graph, &ctx, &files);
    let ranked = compute_symbol_rankings_with_context(&rankings, &graph, &cache, Some(&ctx));

    let foo_rank = ranked
        .iter()
        .find(|s| s.name == "foo")
        .map(|s| s.rank)
        .unwrap_or(0.0);
    let bar_rank = ranked
        .iter()
        .find(|s| s.name == "bar")
        .map(|s| s.rank)
        .unwrap_or(0.0);

    assert!(
        foo_rank > bar_rank,
        "foo should rank higher than bar when a.py is mentioned, foo={foo_rank}, bar={bar_rank}"
    );
}

#[test]
fn test_higher_reference_count_produces_higher_symbol_rank() {
    // a.py references foo 5 times and bar once (different weights from same file).
    // c.py references both foo and bar equally to avoid bias.
    let cache = make_cache(&[
        ("a.py", &[], &["foo", "foo", "foo", "foo", "foo", "bar"]),
        ("b.py", &["foo"], &[]),
        ("c.py", &[], &["bar", "foo"]),
        ("d.py", &["bar"], &[]),
    ]);
    let graph = build_graph(&cache);
    let files = all_files(&cache);
    let rankings = compute_rankings(&graph, &no_context(), &files);
    let ranked = compute_symbol_rankings_with_context(&rankings, &graph, &cache, None);

    let foo_rank = ranked
        .iter()
        .find(|s| s.name == "foo")
        .map(|s| s.rank)
        .unwrap_or(0.0);
    let bar_rank = ranked
        .iter()
        .find(|s| s.name == "bar")
        .map(|s| s.rank)
        .unwrap_or(0.0);

    assert!(
        foo_rank > bar_rank,
        "foo should rank higher than bar with higher reference count, foo={foo_rank}, bar={bar_rank}"
    );
}

/// Within the same file, a referenced definition should receive
/// edge-based rank while an unreferenced definition receives only residual rank.
/// Both code paths must be exercised within the same file.
#[test]
fn test_referenced_and_unreferenced_defs_in_same_file_use_different_rank_paths() {
    use gazetteer_core::types::SymbolKind;

    // b.py defines both `used_fn` (referenced by a.py) and `unused_fn` (never referenced).
    // `used_fn` should receive edge-based rank; `unused_fn` should receive only residual rank.
    // Edge-based rank > residual rank because a.py's rank flows through the edge.
    let mut cache: HashMap<String, CachedSymbols> = HashMap::new();
    cache.insert(
        "a.py".to_string(),
        CachedSymbols {
            mtime: 1000,
            indexed_at: 1000,
            symbols: vec![Symbol {
                line: 1,
                name: "used_fn".to_string(),
                kind: SymbolKind::Reference,
                metadata: None,
            }],
        },
    );
    cache.insert(
        "b.py".to_string(),
        CachedSymbols {
            mtime: 1000,
            indexed_at: 1000,
            symbols: vec![
                Symbol {
                    line: 1,
                    name: "used_fn".to_string(),
                    kind: SymbolKind::Definition,
                    metadata: None,
                },
                Symbol {
                    line: 2,
                    name: "unused_fn".to_string(),
                    kind: SymbolKind::Definition,
                    metadata: None,
                },
            ],
        },
    );

    let graph = build_graph(&cache);
    let files: Vec<String> = cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &no_context(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &cache);

    let used_rank = ranked
        .iter()
        .find(|s| s.name == "used_fn" && s.file == "b.py")
        .map(|s| s.rank)
        .expect("used_fn should be in ranked output");
    let unused_rank = ranked
        .iter()
        .find(|s| s.name == "unused_fn" && s.file == "b.py")
        .map(|s| s.rank)
        .expect("unused_fn should be in ranked output");

    assert!(used_rank > 0.0, "used_fn should have positive rank");
    assert!(
        unused_rank > 0.0,
        "unused_fn should have positive residual rank"
    );
    assert!(
        used_rank > unused_rank,
        "referenced used_fn should rank higher than unreferenced unused_fn in same file, \
         used={used_rank}, unused={unused_rank}"
    );
}

#[test]
fn test_unreferenced_definition_gets_residual_rank() {
    let cache = make_cache(&[
        ("a.py", &[], &["foo"]),
        ("b.py", &["foo"], &[]),
        ("c.py", &["baz"], &[]),
    ]);
    let graph = build_graph(&cache);
    let files = all_files(&cache);
    let rankings = compute_rankings(&graph, &no_context(), &files);
    let ranked = compute_symbol_rankings_with_context(&rankings, &graph, &cache, None);

    let baz_rank = ranked
        .iter()
        .find(|s| s.name == "baz" && s.file == "c.py")
        .map(|s| s.rank);
    assert!(
        baz_rank.unwrap_or(0.0) > 0.0,
        "unreferenced baz should receive residual rank"
    );
}

#[test]
fn test_all_boosted_files_absent_falls_back_to_uniform_personalization() {
    // active_files and mentioned_files reference files that do not exist in the workspace.
    // The personalization vector would be all-zero without the fallback, eliminating
    // teleportation and causing PageRank to converge to zero for all nodes.
    // With the fix, it falls back to uniform personalization and all nodes get positive rank.
    let cache = make_cache(&[("a.py", &["foo"], &["bar"]), ("b.py", &["bar"], &[])]);
    let graph = build_graph(&cache);
    let files = all_files(&cache);
    let ctx = RankingContext {
        active_files: vec!["nonexistent1.py".to_string()],
        mentioned_files: vec!["nonexistent2.py".to_string()],
        ..Default::default()
    };

    let rankings = compute_rankings(&graph, &ctx, &files);

    // All files should have positive rank (teleportation preserved via uniform fallback)
    for fr in &rankings.rankings {
        assert!(
            fr.rank > 0.0,
            "file {} should have positive rank when boosted files are absent, got {}",
            fr.file,
            fr.rank
        );
    }

    // Symbol ranks should also be positive
    let ranked = compute_symbol_rankings_with_context(&rankings, &graph, &cache, Some(&ctx));
    for sym in &ranked {
        assert!(
            sym.rank > 0.0,
            "symbol {} in {} should have positive rank, got {}",
            sym.name,
            sym.file,
            sym.rank
        );
    }
}

/// Group 11: `compute_symbol_rankings_with_context(None)` vs
/// `compute_symbol_rankings_with_context(Some(ctx))` must produce different
/// symbol-level rankings when the context mentions an identifier.
///
/// Setup: a.py references both `foo` (→ b.py) and `bar` (→ c.py) — short names
/// so neither gets the long-meaningful-name multiplier.
/// With no context, both symbols get equal weight.
/// With `mentioned_identifiers: ["foo"]`, the edge to b.py gets ×10,
/// so `foo` should rank strictly higher than `bar`.
#[test]
fn test_compute_symbol_rankings_none_vs_some_context_differ() {
    let cache = make_cache(&[
        ("a.py", &[], &["foo", "bar"]),
        ("b.py", &["foo"], &[]),
        ("c.py", &["bar"], &[]),
    ]);
    let graph = build_graph(&cache);
    let files = all_files(&cache);

    let ctx = RankingContext {
        mentioned_identifiers: vec!["foo".to_string()],
        ..Default::default()
    };

    // Rankings with no context
    let rankings_none = compute_rankings(&graph, &no_context(), &files);
    let ranked_none = compute_symbol_rankings_with_context(&rankings_none, &graph, &cache, None);

    // Rankings with mentioned identifier context
    let rankings_ctx = compute_rankings(&graph, &ctx, &files);
    let ranked_ctx =
        compute_symbol_rankings_with_context(&rankings_ctx, &graph, &cache, Some(&ctx));

    let foo_rank_none = ranked_none
        .iter()
        .find(|s| s.name == "foo")
        .map(|s| s.rank)
        .unwrap_or(0.0);
    let bar_rank_none = ranked_none
        .iter()
        .find(|s| s.name == "bar")
        .map(|s| s.rank)
        .unwrap_or(0.0);

    let foo_rank_ctx = ranked_ctx
        .iter()
        .find(|s| s.name == "foo")
        .map(|s| s.rank)
        .unwrap_or(0.0);
    let bar_rank_ctx = ranked_ctx
        .iter()
        .find(|s| s.name == "bar")
        .map(|s| s.rank)
        .unwrap_or(0.0);

    // With no context, foo and bar should have equal rank (symmetric setup, short names)
    let ratio_none = if foo_rank_none > bar_rank_none {
        foo_rank_none / bar_rank_none
    } else {
        bar_rank_none / foo_rank_none
    };
    assert!(
        ratio_none < 1.01,
        "with no context, foo and bar should have equal rank (symmetric setup), ratio={ratio_none}"
    );

    // With context, foo should rank strictly higher than bar
    assert!(
        foo_rank_ctx > bar_rank_ctx,
        "with mentioned_identifiers=[foo], foo should rank higher than bar, \
         foo={foo_rank_ctx}, bar={bar_rank_ctx}"
    );

    // The context must have actually changed the relative ordering
    assert!(
        foo_rank_ctx / bar_rank_ctx.max(1e-12) > foo_rank_none / bar_rank_none.max(1e-12),
        "context should increase foo's rank relative to bar"
    );
}

// ─── Group 12: PageRank output bounds and multiplier coverage ─────────────────

/// "Output: Rank score per file (0.0 to 1.0)"
/// Every individual file rank must be within [0.0, 1.0].
#[test]
fn test_individual_file_ranks_within_bounds() {
    let cache = make_cache(&[
        ("a.py", &[], &["foo", "bar"]),
        ("b.py", &["foo"], &[]),
        ("c.py", &["bar"], &[]),
        ("d.py", &["baz"], &[]),
    ]);
    let graph = build_graph(&cache);
    let files = all_files(&cache);

    // Test with no context
    let rankings = compute_rankings(&graph, &no_context(), &files);
    for fr in &rankings.rankings {
        assert!(
            fr.rank >= 0.0 && fr.rank <= 1.0,
            "file {} rank {} is outside [0.0, 1.0]",
            fr.file,
            fr.rank
        );
    }

    // Test with active file context (personalization changes distribution)
    let ctx = RankingContext {
        active_files: vec!["a.py".to_string()],
        ..Default::default()
    };
    let rankings_ctx = compute_rankings(&graph, &ctx, &files);
    for fr in &rankings_ctx.rankings {
        assert!(
            fr.rank >= 0.0 && fr.rank <= 1.0,
            "file {} rank {} is outside [0.0, 1.0] with active context",
            fr.file,
            fr.rank
        );
    }
}

/// `long_meaningful_name` multiplier applies to camelCase identifiers
/// (≥8 chars with an uppercase letter after the first character).
#[test]
fn test_long_meaningful_name_camelcase_boosts_rank() {
    // "model.py" defines `processData` (camelCase, ≥8 chars → long_meaningful_name ×10)
    // "util.py"  defines `fn` (short name, no multiplier)
    // Both referenced once from main.py; model.py should rank higher due to ×10 multiplier.
    let cache = make_cache(&[
        ("main.py", &[], &["processData", "fn"]),
        ("model.py", &["processData"], &[]),
        ("util.py", &["fn"], &[]),
    ]);
    let graph = build_graph(&cache);
    let files: Vec<String> = cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &no_context(), &files);

    let rank_of = |name: &str| {
        rankings
            .rankings
            .iter()
            .find(|r| r.file == name)
            .map(|r| r.rank)
            .unwrap_or(0.0)
    };

    let model_rank = rank_of("model.py");
    let util_rank = rank_of("util.py");

    assert!(
        model_rank > util_rank,
        "model.py (camelCase 'processData') should rank higher than util.py ('fn'), \
         got model={model_rank:.4} util={util_rank:.4}"
    );
}

/// A partial `context` object (only `active_files` supplied) must deserialize,
/// with the omitted arrays defaulting to empty instead of a missing-field error.
#[test]
fn test_ranking_context_partial_json_defaults_missing_fields() {
    let ctx: RankingContext = serde_json::from_str(r#"{"active_files": ["src/main.rs"]}"#)
        .expect("partial context should deserialize");
    assert_eq!(ctx.active_files, vec!["src/main.rs".to_string()]);
    assert!(ctx.mentioned_files.is_empty());
    assert!(ctx.mentioned_identifiers.is_empty());
}

/// End-to-end: a generate request whose `context` carries only `active_files`
/// must deserialize without error.
#[test]
fn test_generate_map_request_partial_context_deserializes() {
    let req: gazetteer_core::service::GenerateMapRequest = serde_json::from_str(
        r#"{"workspace_path": "/tmp/ws", "context": {"active_files": ["src/main.rs"]}}"#,
    )
    .expect("request with partial context should deserialize");
    assert_eq!(req.context.active_files, vec!["src/main.rs".to_string()]);
    assert!(req.context.mentioned_files.is_empty());
    assert!(req.context.mentioned_identifiers.is_empty());
}
