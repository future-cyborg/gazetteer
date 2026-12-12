/// Workspace graph construction and caching tests.
use gazetteer_core::cache;
use gazetteer_core::graph::{
    GraphEdge, build_graph, compute_symbols_fingerprint, symbol_sources_fingerprint,
};
use gazetteer_core::types::{CachedSymbols, Symbol, SymbolKind};
use std::collections::HashMap;

// ─── Helpers ──────────────────────────────────────────────────────────────────

fn make_symbols(defs: &[(&str, u32)], refs: &[(&str, u32)]) -> Vec<Symbol> {
    let mut syms = Vec::new();
    for (name, line) in defs {
        syms.push(Symbol {
            line: *line,
            name: name.to_string(),
            kind: SymbolKind::Definition,
            metadata: None,
        });
    }
    for (name, line) in refs {
        syms.push(Symbol {
            line: *line,
            name: name.to_string(),
            kind: SymbolKind::Reference,
            metadata: None,
        });
    }
    syms
}

fn make_cache_entry(
    file: &str,
    defs: &[(&str, u32)],
    refs: &[(&str, u32)],
) -> (String, CachedSymbols) {
    (
        file.to_string(),
        CachedSymbols {
            mtime: 1000,
            indexed_at: 1000,
            symbols: make_symbols(defs, refs),
        },
    )
}

// ─── Graph Construction Tests ─────────────────────────────────────────────────

#[test]
fn test_graph_builds_edge_when_file_references_another() {
    // main.py references `calculate_score` which is defined in utils.py
    // → edge from main.py to utils.py with identifier=calculate_score
    let symbol_cache: HashMap<String, CachedSymbols> = [
        make_cache_entry("main.py", &[("main", 1)], &[("calculate_score", 5)]),
        make_cache_entry("utils.py", &[("calculate_score", 1)], &[]),
    ]
    .into_iter()
    .collect();

    let graph = build_graph(&symbol_cache);

    let edges: Vec<&GraphEdge> = graph
        .edges
        .iter()
        .filter(|e| e.from == "main.py" && e.to == "utils.py")
        .collect();

    assert!(
        !edges.is_empty(),
        "should have edge from main.py to utils.py"
    );
    let edge = edges.iter().find(|e| e.identifier == "calculate_score");
    assert!(
        edge.is_some(),
        "edge should have identifier=calculate_score"
    );
}

#[test]
fn test_graph_reference_count_accumulates() {
    // main.py references `calculate_score` 3 times
    let symbol_cache: HashMap<String, CachedSymbols> = [
        make_cache_entry(
            "main.py",
            &[],
            &[
                ("calculate_score", 5),
                ("calculate_score", 10),
                ("calculate_score", 15),
            ],
        ),
        make_cache_entry("utils.py", &[("calculate_score", 1)], &[]),
    ]
    .into_iter()
    .collect();

    let graph = build_graph(&symbol_cache);

    let edge = graph
        .edges
        .iter()
        .find(|e| e.from == "main.py" && e.to == "utils.py" && e.identifier == "calculate_score");
    assert!(edge.is_some(), "edge should exist");
    assert_eq!(
        edge.unwrap().reference_count,
        3,
        "reference_count should be 3"
    );
}

#[test]
fn test_graph_no_edge_for_undefined_reference() {
    // main.py references `mystery` but no file defines it
    let symbol_cache: HashMap<String, CachedSymbols> = [
        make_cache_entry("main.py", &[], &[("mystery", 5)]),
        make_cache_entry("utils.py", &[("calculate_score", 1)], &[]),
    ]
    .into_iter()
    .collect();

    let graph = build_graph(&symbol_cache);

    let edges: Vec<&GraphEdge> = graph
        .edges
        .iter()
        .filter(|e| e.identifier == "mystery")
        .collect();
    assert!(edges.is_empty(), "no edge for undefined reference");
}

#[test]
fn test_graph_no_self_edges() {
    // utils.py defines and references calculate_score internally
    let symbol_cache: HashMap<String, CachedSymbols> = [make_cache_entry(
        "utils.py",
        &[("calculate_score", 1)],
        &[("calculate_score", 10)],
    )]
    .into_iter()
    .collect();

    let graph = build_graph(&symbol_cache);

    let self_edges: Vec<&GraphEdge> = graph.edges.iter().filter(|e| e.from == e.to).collect();
    assert!(self_edges.is_empty(), "no self-edges should be created");
}

#[test]
fn test_graph_multiple_files_referencing_same_symbol() {
    // Both main.py and helpers.py reference `calculate_score` from utils.py
    let symbol_cache: HashMap<String, CachedSymbols> = [
        make_cache_entry("main.py", &[], &[("calculate_score", 5)]),
        make_cache_entry("helpers.py", &[], &[("calculate_score", 3)]),
        make_cache_entry("utils.py", &[("calculate_score", 1)], &[]),
    ]
    .into_iter()
    .collect();

    let graph = build_graph(&symbol_cache);

    let main_edge = graph
        .edges
        .iter()
        .find(|e| e.from == "main.py" && e.to == "utils.py");
    let helpers_edge = graph
        .edges
        .iter()
        .find(|e| e.from == "helpers.py" && e.to == "utils.py");

    assert!(main_edge.is_some(), "main.py → utils.py edge should exist");
    assert!(
        helpers_edge.is_some(),
        "helpers.py → utils.py edge should exist"
    );
}

#[test]
fn test_graph_fingerprint_changes_when_references_change() {
    let cache_v1: HashMap<String, CachedSymbols> = [
        make_cache_entry("main.py", &[], &[("foo", 1)]),
        make_cache_entry("utils.py", &[("foo", 1)], &[]),
    ]
    .into_iter()
    .collect();

    let cache_v2: HashMap<String, CachedSymbols> = [
        make_cache_entry("main.py", &[], &[("foo", 1), ("bar", 2)]),
        make_cache_entry("utils.py", &[("foo", 1), ("bar", 5)], &[]),
    ]
    .into_iter()
    .collect();

    let g1 = build_graph(&cache_v1);
    let g2 = build_graph(&cache_v2);

    assert_ne!(
        g1.symbols_fingerprint, g2.symbols_fingerprint,
        "fingerprint should change when references change"
    );
}

#[test]
fn test_graph_fingerprint_stable_on_definition_only_change() {
    // Only the definition body changes (no new references added/removed)
    // The reference fingerprint should be the same
    let cache_v1: HashMap<String, CachedSymbols> = [
        make_cache_entry("main.py", &[], &[("foo", 1)]),
        make_cache_entry("utils.py", &[("foo", 1)], &[]),
    ]
    .into_iter()
    .collect();

    // Same references, but utils.py now has an extra definition (new function added)
    let cache_v2: HashMap<String, CachedSymbols> = [
        make_cache_entry("main.py", &[], &[("foo", 1)]),
        make_cache_entry("utils.py", &[("foo", 1), ("bar", 10)], &[]),
    ]
    .into_iter()
    .collect();

    let g1 = build_graph(&cache_v1);
    let g2 = build_graph(&cache_v2);

    assert_eq!(
        g1.symbols_fingerprint, g2.symbols_fingerprint,
        "fingerprint should NOT change when only definitions change (no new references)"
    );
}

#[test]
fn test_graph_fingerprint_stable_on_same_input() {
    let symbol_cache: HashMap<String, CachedSymbols> = [
        make_cache_entry("main.py", &[], &[("foo", 1)]),
        make_cache_entry("utils.py", &[("foo", 1)], &[]),
    ]
    .into_iter()
    .collect();

    let g1 = build_graph(&symbol_cache);
    let g2 = build_graph(&symbol_cache);

    assert_eq!(
        g1.symbols_fingerprint, g2.symbols_fingerprint,
        "fingerprint should be stable"
    );
    assert_eq!(g1.edges.len(), g2.edges.len());
}

// ─── Edge Case Tests ──────────────────────────────────────────────────────────

#[test]
fn test_graph_symbol_defined_in_multiple_files_fan_out() {
    // `shared_util` is defined in BOTH lib_a.py and lib_b.py.
    // main.py references it → two edges: main.py→lib_a.py and main.py→lib_b.py.
    let symbol_cache: HashMap<String, CachedSymbols> = [
        make_cache_entry("main.py", &[], &[("shared_util", 5)]),
        make_cache_entry("lib_a.py", &[("shared_util", 1)], &[]),
        make_cache_entry("lib_b.py", &[("shared_util", 1)], &[]),
    ]
    .into_iter()
    .collect();

    let graph = build_graph(&symbol_cache);

    let edge_to_a = graph
        .edges
        .iter()
        .find(|e| e.from == "main.py" && e.to == "lib_a.py" && e.identifier == "shared_util");
    let edge_to_b = graph
        .edges
        .iter()
        .find(|e| e.from == "main.py" && e.to == "lib_b.py" && e.identifier == "shared_util");

    assert!(
        edge_to_a.is_some(),
        "should have edge main.py → lib_a.py for shared_util"
    );
    assert!(
        edge_to_b.is_some(),
        "should have edge main.py → lib_b.py for shared_util"
    );
    assert_eq!(
        graph.edges.iter().filter(|e| e.from == "main.py").count(),
        2,
        "main.py should have exactly two outgoing edges (one per defining file)"
    );
}

#[test]
fn test_graph_cycles_do_not_cause_infinite_loop() {
    // a.py references `b_func` defined in b.py
    // b.py references `a_func` defined in a.py
    // → two edges: a.py→b.py and b.py→a.py (a cycle)
    let symbol_cache: HashMap<String, CachedSymbols> = [
        make_cache_entry("a.py", &[("a_func", 1)], &[("b_func", 5)]),
        make_cache_entry("b.py", &[("b_func", 1)], &[("a_func", 5)]),
    ]
    .into_iter()
    .collect();

    let graph = build_graph(&symbol_cache);

    let edge_a_to_b = graph
        .edges
        .iter()
        .find(|e| e.from == "a.py" && e.to == "b.py" && e.identifier == "b_func");
    let edge_b_to_a = graph
        .edges
        .iter()
        .find(|e| e.from == "b.py" && e.to == "a.py" && e.identifier == "a_func");

    assert!(edge_a_to_b.is_some(), "should have edge a.py → b.py");
    assert!(edge_b_to_a.is_some(), "should have edge b.py → a.py");
    assert_eq!(
        graph.edges.len(),
        2,
        "should have exactly two edges (one in each direction)"
    );
}

// ─── Graph Cache Tests ────────────────────────────────────────────────────────

#[test]
fn test_graph_cache_stores_and_retrieves() {
    let conn = cache::open_memory_cache().unwrap();

    let symbol_cache: HashMap<String, CachedSymbols> = [
        make_cache_entry("main.py", &[], &[("foo", 1)]),
        make_cache_entry("utils.py", &[("foo", 1)], &[]),
    ]
    .into_iter()
    .collect();

    let graph = build_graph(&symbol_cache);
    let fingerprint = graph.symbols_fingerprint.clone();

    cache::put_cached_graph(&conn, "/workspace", &graph).unwrap();

    let cached = cache::get_cached_graph(&conn, "/workspace", &fingerprint)
        .unwrap()
        .expect("graph should be cached");

    assert_eq!(cached.edges.len(), graph.edges.len());
    assert_eq!(cached.symbols_fingerprint, fingerprint);
}

#[test]
fn test_graph_cache_miss_on_fingerprint_change() {
    let conn = cache::open_memory_cache().unwrap();

    let symbol_cache: HashMap<String, CachedSymbols> = [
        make_cache_entry("main.py", &[], &[("foo", 1)]),
        make_cache_entry("utils.py", &[("foo", 1)], &[]),
    ]
    .into_iter()
    .collect();

    let graph = build_graph(&symbol_cache);
    cache::put_cached_graph(&conn, "/workspace", &graph).unwrap();

    // Query with a different fingerprint
    let result = cache::get_cached_graph(&conn, "/workspace", "different-fingerprint").unwrap();
    assert!(
        result.is_none(),
        "different fingerprint should be a cache miss"
    );
}

#[test]
fn test_graph_cache_hit_avoids_rebuild() {
    // Given unchanged references since last graph build, graph cache should be hit.
    let conn = cache::open_memory_cache().unwrap();

    let symbol_cache: HashMap<String, CachedSymbols> = [
        make_cache_entry("a.py", &[], &[("foo", 1)]),
        make_cache_entry("b.py", &[("foo", 1)], &[]),
    ]
    .into_iter()
    .collect();

    let graph = build_graph(&symbol_cache);
    let fp = graph.symbols_fingerprint.clone();
    cache::put_cached_graph(&conn, "/ws", &graph).unwrap();

    // Rebuild with same symbol cache — fingerprint should match → cache hit
    let graph2 = build_graph(&symbol_cache);
    assert_eq!(graph2.symbols_fingerprint, fp);

    let cached = cache::get_cached_graph(&conn, "/ws", &fp).unwrap();
    assert!(
        cached.is_some(),
        "should be a cache hit on same fingerprint"
    );
}

#[test]
fn test_graph_empty_workspace() {
    let symbol_cache: HashMap<String, CachedSymbols> = HashMap::new();
    let graph = build_graph(&symbol_cache);
    assert!(
        graph.edges.is_empty(),
        "empty workspace should produce empty graph"
    );
}

#[test]
fn test_graph_fingerprint_changes_when_reference_count_increases() {
    // Graph cache is invalidated when reference_count changes.
    // If main.py goes from calling `foo` once to calling it 3 times, the
    // fingerprint must change so the graph cache is invalidated.
    let cache_v1: HashMap<String, CachedSymbols> = [
        make_cache_entry("main.py", &[], &[("foo", 1)]),
        make_cache_entry("utils.py", &[("foo", 1)], &[]),
    ]
    .into_iter()
    .collect();

    // Same (file, name) pair but now referenced 3 times (3 Reference symbols)
    let cache_v2: HashMap<String, CachedSymbols> = [
        make_cache_entry("main.py", &[], &[("foo", 1), ("foo", 5), ("foo", 9)]),
        make_cache_entry("utils.py", &[("foo", 1)], &[]),
    ]
    .into_iter()
    .collect();

    let g1 = build_graph(&cache_v1);
    let g2 = build_graph(&cache_v2);

    // The edge reference_count should differ
    let edge1 = g1
        .edges
        .iter()
        .find(|e| e.from == "main.py" && e.to == "utils.py")
        .unwrap();
    let edge2 = g2
        .edges
        .iter()
        .find(|e| e.from == "main.py" && e.to == "utils.py")
        .unwrap();
    assert_eq!(edge1.reference_count, 1);
    assert_eq!(edge2.reference_count, 3);

    // The symbols fingerprint must also differ so the graph cache is invalidated
    assert_ne!(
        g1.symbols_fingerprint, g2.symbols_fingerprint,
        "fingerprint must change when reference_count increases (same symbol, more calls)"
    );
}

#[test]
fn test_graph_multi_edge_same_file_pair_different_identifiers() {
    // main.py references both `foo` and `bar`, both defined in utils.py.
    // The graph must produce TWO separate edges (one per identifier) between
    // the same (from, to) pair — i.e. it is a multi-graph, not a simple graph.
    let symbol_cache: HashMap<String, CachedSymbols> = [
        make_cache_entry("main.py", &[], &[("foo", 5), ("bar", 10)]),
        make_cache_entry("utils.py", &[("foo", 1), ("bar", 2)], &[]),
    ]
    .into_iter()
    .collect();

    let graph = build_graph(&symbol_cache);

    let edges_between: Vec<&GraphEdge> = graph
        .edges
        .iter()
        .filter(|e| e.from == "main.py" && e.to == "utils.py")
        .collect();

    assert_eq!(
        edges_between.len(),
        2,
        "should have two edges between main.py and utils.py (one per identifier)"
    );

    let has_foo = edges_between.iter().any(|e| e.identifier == "foo");
    let has_bar = edges_between.iter().any(|e| e.identifier == "bar");
    assert!(has_foo, "edge with identifier=foo should exist");
    assert!(has_bar, "edge with identifier=bar should exist");
}

#[test]
fn test_graph_fingerprint_stable_when_reference_moves_lines() {
    // A reference to `foo` moves from line 5 to line 20 — no references are
    // added or removed. The symbols fingerprint must NOT change, because the
    // graph cache is only invalidated when edges are added/removed or their
    // reference_count changes.
    let cache_v1: HashMap<String, CachedSymbols> = [
        make_cache_entry("main.py", &[], &[("foo", 5)]),
        make_cache_entry("utils.py", &[("foo", 1)], &[]),
    ]
    .into_iter()
    .collect();

    // Same reference, different line number
    let cache_v2: HashMap<String, CachedSymbols> = [
        make_cache_entry("main.py", &[], &[("foo", 20)]),
        make_cache_entry("utils.py", &[("foo", 1)], &[]),
    ]
    .into_iter()
    .collect();

    let g1 = build_graph(&cache_v1);
    let g2 = build_graph(&cache_v2);

    assert_eq!(
        g1.symbols_fingerprint, g2.symbols_fingerprint,
        "fingerprint must NOT change when a reference only moves lines (no structural change)"
    );
    // The edge itself should also be identical
    assert_eq!(g1.edges.len(), g2.edges.len());
    let e1 = g1
        .edges
        .iter()
        .find(|e| e.from == "main.py" && e.to == "utils.py")
        .unwrap();
    let e2 = g2
        .edges
        .iter()
        .find(|e| e.from == "main.py" && e.to == "utils.py")
        .unwrap();
    assert_eq!(e1.reference_count, e2.reference_count);
}

// ─── Definition-name fingerprint coverage ─────────────────────────────────────

#[test]
fn test_graph_fingerprint_changes_when_referenced_definition_is_renamed() {
    // utils.py defines `foo`, which main.py references. Renaming the definition changes
    // which edges exist even though no reference changed.
    let cache_v1: HashMap<String, CachedSymbols> = [
        make_cache_entry("main.py", &[], &[("foo", 1)]),
        make_cache_entry("utils.py", &[("foo", 1)], &[]),
    ]
    .into_iter()
    .collect();
    let cache_v2: HashMap<String, CachedSymbols> = [
        make_cache_entry("main.py", &[], &[("foo", 1)]),
        make_cache_entry("utils.py", &[("renamed", 1)], &[]),
    ]
    .into_iter()
    .collect();

    assert_ne!(
        compute_symbols_fingerprint(&cache_v1),
        compute_symbols_fingerprint(&cache_v2),
        "renaming a definition of a referenced name must change the graph fingerprint"
    );
}

#[test]
fn test_graph_fingerprint_changes_when_new_file_defines_referenced_name() {
    // The new file has zero references, so only its definition can change the fingerprint.
    let cache_v1: HashMap<String, CachedSymbols> = [
        make_cache_entry("main.py", &[], &[("foo", 1)]),
        make_cache_entry("utils.py", &[("foo", 1)], &[]),
    ]
    .into_iter()
    .collect();
    let mut cache_v2 = cache_v1.clone();
    cache_v2.insert(
        "extra.py".to_string(),
        make_cache_entry("extra.py", &[("foo", 1)], &[]).1,
    );

    assert_ne!(
        compute_symbols_fingerprint(&cache_v1),
        compute_symbols_fingerprint(&cache_v2),
        "a new file defining a referenced name must change the graph fingerprint"
    );
}

#[test]
fn test_graph_fingerprint_stable_when_referenced_definition_moves_lines() {
    // Line numbers never create or remove edges, so a moved definition must not
    // invalidate the graph cache.
    let cache_v1: HashMap<String, CachedSymbols> = [
        make_cache_entry("main.py", &[], &[("foo", 1)]),
        make_cache_entry("utils.py", &[("foo", 1)], &[]),
    ]
    .into_iter()
    .collect();
    let cache_v2: HashMap<String, CachedSymbols> = [
        make_cache_entry("main.py", &[], &[("foo", 1)]),
        make_cache_entry("utils.py", &[("foo", 40)], &[]),
    ]
    .into_iter()
    .collect();

    assert_eq!(
        compute_symbols_fingerprint(&cache_v1),
        compute_symbols_fingerprint(&cache_v2),
        "moving a definition's line must not change the graph fingerprint"
    );
}

// ─── Source fingerprint (map cache key) ───────────────────────────────────────

fn cache_with_mtimes(entries: &[(&str, i64)]) -> HashMap<String, CachedSymbols> {
    entries
        .iter()
        .map(|(file, mtime)| {
            (
                file.to_string(),
                CachedSymbols {
                    mtime: *mtime,
                    indexed_at: 1000,
                    symbols: vec![],
                },
            )
        })
        .collect()
}

#[test]
fn test_symbol_sources_fingerprint_stable_on_same_input() {
    let cache = cache_with_mtimes(&[("a.py", 1000), ("b.py", 2000)]);
    assert_eq!(
        symbol_sources_fingerprint(&cache),
        symbol_sources_fingerprint(&cache.clone()),
    );
}

#[test]
fn test_symbol_sources_fingerprint_changes_when_mtime_changes() {
    let v1 = cache_with_mtimes(&[("a.py", 1000), ("b.py", 2000)]);
    let v2 = cache_with_mtimes(&[("a.py", 1000), ("b.py", 2001)]);
    assert_ne!(
        symbol_sources_fingerprint(&v1),
        symbol_sources_fingerprint(&v2),
        "an mtime change must change the source fingerprint"
    );
}

#[test]
fn test_symbol_sources_fingerprint_changes_when_file_added() {
    let v1 = cache_with_mtimes(&[("a.py", 1000)]);
    let v2 = cache_with_mtimes(&[("a.py", 1000), ("b.py", 1000)]);
    assert_ne!(
        symbol_sources_fingerprint(&v1),
        symbol_sources_fingerprint(&v2),
    );
}
