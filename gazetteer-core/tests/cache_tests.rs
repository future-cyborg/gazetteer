/// SQLite symbols cache behavior tests.
use gazetteer_core::cache;
use gazetteer_core::graph::{
    GraphEdge, WorkspaceGraph, compute_symbols_fingerprint, rankings_fingerprint,
};
use gazetteer_core::mapgen::CachedMap;
use gazetteer_core::ranking::{CachedRankings, FileRank};
use gazetteer_core::types::{CachedSymbols, Symbol, SymbolKind};
use std::collections::HashMap;
use tempfile::TempDir;

// ─── SQLite Cache Tests ───────────────────────────────────────────────────────

#[test]
fn test_cache_schema_creates_tables() {
    let conn = cache::open_memory_cache().expect("in-memory cache should open");

    // Verify all four tables exist
    for table in &["symbols", "graph", "rankings", "maps"] {
        let count: i64 = conn
            .query_row(
                &format!(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='{table}'"
                ),
                [],
                |row| row.get(0),
            )
            .expect("query should succeed");
        assert_eq!(count, 1, "table {table} should exist");
    }
}

#[test]
fn test_cache_miss_on_empty_db() {
    let conn = cache::open_memory_cache().expect("in-memory cache should open");

    let result = cache::get_cached_symbols(&conn, "/some/file.py", 12345, "test-parser")
        .expect("cache lookup should not error");
    assert!(result.is_none(), "empty cache should return None");
}

#[test]
fn test_cache_hit_on_same_mtime() {
    let conn = cache::open_memory_cache().expect("in-memory cache should open");

    let symbols = vec![
        Symbol {
            line: 1,
            name: "foo".to_string(),
            kind: SymbolKind::Definition,
            metadata: None,
        },
        Symbol {
            line: 5,
            name: "bar".to_string(),
            kind: SymbolKind::Reference,
            metadata: None,
        },
    ];

    cache::put_cached_symbols(&conn, "/file.py", 1000, "test-parser", &symbols)
        .expect("put should succeed");

    let cached = cache::get_cached_symbols(&conn, "/file.py", 1000, "test-parser")
        .expect("get should succeed")
        .expect("should be a cache hit");

    assert_eq!(cached.symbols.len(), 2);
    assert_eq!(cached.symbols[0].name, "foo");
    assert_eq!(cached.symbols[1].name, "bar");
    assert_eq!(cached.mtime, 1000);
}

#[test]
fn test_cache_miss_on_changed_mtime() {
    let conn = cache::open_memory_cache().expect("in-memory cache should open");

    let symbols = vec![Symbol {
        line: 1,
        name: "foo".to_string(),
        kind: SymbolKind::Definition,
        metadata: None,
    }];

    cache::put_cached_symbols(&conn, "/file.py", 1000, "test-parser", &symbols)
        .expect("put should succeed");

    // Query with a different mtime
    let result = cache::get_cached_symbols(&conn, "/file.py", 9999, "test-parser")
        .expect("get should succeed");
    assert!(result.is_none(), "changed mtime should be a cache miss");
}

#[test]
fn test_cache_overwrite_on_reindex() {
    let conn = cache::open_memory_cache().expect("in-memory cache should open");

    let symbols_v1 = vec![Symbol {
        line: 1,
        name: "old_func".to_string(),
        kind: SymbolKind::Definition,
        metadata: None,
    }];
    let symbols_v2 = vec![
        Symbol {
            line: 1,
            name: "new_func".to_string(),
            kind: SymbolKind::Definition,
            metadata: None,
        },
        Symbol {
            line: 5,
            name: "another".to_string(),
            kind: SymbolKind::Definition,
            metadata: None,
        },
    ];

    cache::put_cached_symbols(&conn, "/file.py", 1000, "test-parser", &symbols_v1).unwrap();
    cache::put_cached_symbols(&conn, "/file.py", 2000, "test-parser", &symbols_v2).unwrap();

    let cached = cache::get_cached_symbols(&conn, "/file.py", 2000, "test-parser")
        .unwrap()
        .unwrap();
    assert_eq!(cached.symbols.len(), 2);
    assert_eq!(cached.symbols[0].name, "new_func");
}

#[test]
fn test_cache_version_bump_clears_data() {
    // Simulate a version mismatch by writing data with version 0 then opening with version 1
    let tmp = TempDir::new().unwrap();
    let db_path = tmp.path().join("test.db");

    // Write data with version 0 by manually inserting
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS cache_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS symbols (
                 file_path TEXT PRIMARY KEY, mtime INTEGER NOT NULL,
                 data BLOB NOT NULL, indexed_at INTEGER NOT NULL
             );",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO cache_meta (key, value) VALUES ('version', '0')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO symbols (file_path, mtime, data, indexed_at) VALUES ('/old.py', 1, '[]', 1)",
            [],
        )
        .unwrap();
    }

    // Now open with the real cache (any CACHE_VERSION != 0) — should clear old data
    let conn = cache::open_cache_at(&db_path).unwrap();

    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM symbols", [], |row| row.get(0))
        .unwrap();
    assert_eq!(count, 0, "version bump should clear all symbols");
}

#[test]
fn test_cache_clear_all() {
    let conn = cache::open_memory_cache().unwrap();

    let symbols = vec![Symbol {
        line: 1,
        name: "foo".to_string(),
        kind: SymbolKind::Definition,
        metadata: None,
    }];
    cache::put_cached_symbols(&conn, "/file.py", 1000, "test-parser", &symbols).unwrap();

    cache::clear_all(&conn).unwrap();

    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM symbols", [], |row| row.get(0))
        .unwrap();
    assert_eq!(count, 0, "clear_all should remove all symbols");
}

#[test]
fn test_delete_stale_symbols_uses_workspace_root() {
    // Symbols stored with workspace-relative paths must be resolved against the
    // workspace root when checking for existence.
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    // Create one real file and one that will be "deleted"
    let real_file = workspace.join("real.py");
    std::fs::write(&real_file, b"x = 1").unwrap();

    let conn = cache::open_memory_cache().unwrap();

    let sym = Symbol {
        line: 1,
        name: "x".to_string(),
        kind: SymbolKind::Definition,
        metadata: None,
    };
    // Store both as workspace-relative paths
    cache::put_cached_symbols(
        &conn,
        "real.py",
        1000,
        "test-parser",
        std::slice::from_ref(&sym),
    )
    .unwrap();
    cache::put_cached_symbols(&conn, "deleted.py", 1000, "test-parser", &[sym]).unwrap();

    let deleted = cache::delete_stale_symbols(&conn, workspace).unwrap();

    assert_eq!(deleted, 1, "only the missing file should be deleted");

    // real.py should still be in cache
    let still_there = cache::get_cached_symbols(&conn, "real.py", 1000, "test-parser").unwrap();
    assert!(still_there.is_some(), "real.py should remain in cache");

    // deleted.py should be gone
    let gone = cache::get_cached_symbols(&conn, "deleted.py", 1000, "test-parser").unwrap();
    assert!(
        gone.is_none(),
        "deleted.py should have been removed from cache"
    );
}

// ─── Moving a reference to a different line does NOT invalidate graph cache ───

#[test]
fn test_moving_reference_line_does_not_invalidate_graph() {
    // The graph is invalidated only when references are added or removed,
    // not when a reference moves to a different line number.
    let mut cache_v1: std::collections::HashMap<String, CachedSymbols> =
        std::collections::HashMap::new();
    cache_v1.insert(
        "a.py".to_string(),
        CachedSymbols {
            mtime: 1000,
            indexed_at: 1000,
            symbols: vec![Symbol {
                line: 3,
                name: "foo".to_string(),
                kind: SymbolKind::Reference,
                metadata: None,
            }],
        },
    );

    let fp_v1 = compute_symbols_fingerprint(&cache_v1);

    // Simulate moving the reference from line 3 to line 10 (same name, same file)
    let mut cache_v2 = cache_v1.clone();
    cache_v2.get_mut("a.py").unwrap().symbols[0].line = 10;

    let fp_v2 = compute_symbols_fingerprint(&cache_v2);

    assert_eq!(
        fp_v1, fp_v2,
        "moving a reference to a different line must not change the symbols fingerprint (graph cache must not be invalidated)"
    );
}

// ─── Increasing reference_count DOES invalidate graph cache ──────────────────

#[test]
fn test_increasing_reference_count_invalidates_graph() {
    // The fingerprint captures reference_count so that calling `foo`
    // more times (3 calls instead of 2) correctly invalidates the graph cache.
    let mut cache_v1: std::collections::HashMap<String, CachedSymbols> =
        std::collections::HashMap::new();
    cache_v1.insert(
        "a.py".to_string(),
        CachedSymbols {
            mtime: 1000,
            indexed_at: 1000,
            symbols: vec![
                Symbol {
                    line: 1,
                    name: "foo".to_string(),
                    kind: SymbolKind::Reference,
                    metadata: None,
                },
                Symbol {
                    line: 5,
                    name: "foo".to_string(),
                    kind: SymbolKind::Reference,
                    metadata: None,
                },
            ],
        },
    );

    let fp_v1 = compute_symbols_fingerprint(&cache_v1);

    // Add a third call to `foo` — reference_count goes from 2 to 3
    let mut cache_v2 = cache_v1.clone();
    cache_v2.get_mut("a.py").unwrap().symbols.push(Symbol {
        line: 9,
        name: "foo".to_string(),
        kind: SymbolKind::Reference,
        metadata: None,
    });

    let fp_v2 = compute_symbols_fingerprint(&cache_v2);

    assert_ne!(
        fp_v1, fp_v2,
        "increasing reference_count (3 calls instead of 2) must change the symbols fingerprint (graph cache must be invalidated)"
    );
}

// ─── Graph cache round-trip ───────────────────────────────────────────────────

#[test]
fn test_graph_cache_round_trip() {
    let conn = cache::open_memory_cache().unwrap();

    let graph = WorkspaceGraph {
        symbols_fingerprint: "fp-abc123".to_string(),
        edges: vec![
            GraphEdge {
                from: "src/main.py".to_string(),
                to: "src/utils.py".to_string(),
                identifier: "helper".to_string(),
                reference_count: 3,
            },
            GraphEdge {
                from: "src/main.py".to_string(),
                to: "src/models.py".to_string(),
                identifier: "User".to_string(),
                reference_count: 1,
            },
        ],
        built_at: 1000,
    };

    cache::put_cached_graph(&conn, "/workspace", &graph).unwrap();

    // Hit: same fingerprint
    let cached = cache::get_cached_graph(&conn, "/workspace", "fp-abc123")
        .unwrap()
        .expect("should be a cache hit");
    assert_eq!(cached.symbols_fingerprint, "fp-abc123");
    assert_eq!(cached.edges.len(), 2);
    assert_eq!(cached.edges[0].from, "src/main.py");
    assert_eq!(cached.edges[0].to, "src/utils.py");
    assert_eq!(cached.edges[0].identifier, "helper");
    assert_eq!(cached.edges[0].reference_count, 3);
    assert_eq!(cached.built_at, 1000);

    // Miss: different fingerprint
    let miss = cache::get_cached_graph(&conn, "/workspace", "fp-different").unwrap();
    assert!(
        miss.is_none(),
        "different fingerprint should be a cache miss"
    );
}

// ─── Rankings cache round-trip ────────────────────────────────────────────────

#[test]
fn test_rankings_cache_round_trip() {
    let conn = cache::open_memory_cache().unwrap();

    let rankings = CachedRankings {
        graph_fingerprint: "gfp-xyz".to_string(),
        active_files: vec!["src/main.py".to_string()],
        mentioned_files: vec!["config.json".to_string()],
        mentioned_identifiers: vec!["helper".to_string()],
        rankings: vec![
            FileRank {
                file: "src/main.py".to_string(),
                rank: 0.5,
            },
            FileRank {
                file: "src/utils.py".to_string(),
                rank: 0.3,
            },
        ],
        ranked_at: 2000,
    };

    cache::put_cached_rankings(&conn, "/workspace", &rankings).unwrap();

    // Hit: matching fingerprint and context
    let cached = cache::get_cached_rankings(
        &conn,
        "/workspace",
        "gfp-xyz",
        &["src/main.py".to_string()],
        &["config.json".to_string()],
        &["helper".to_string()],
    )
    .unwrap()
    .expect("should be a cache hit");

    assert_eq!(cached.graph_fingerprint, "gfp-xyz");
    assert_eq!(cached.rankings.len(), 2);
    assert_eq!(cached.rankings[0].file, "src/main.py");
    assert!((cached.rankings[0].rank - 0.5).abs() < 1e-9);
    assert_eq!(cached.ranked_at, 2000);

    // Miss: different graph fingerprint
    let miss = cache::get_cached_rankings(
        &conn,
        "/workspace",
        "gfp-other",
        &["src/main.py".to_string()],
        &[],
        &[],
    )
    .unwrap();
    assert!(miss.is_none(), "different graph fingerprint should miss");

    // Miss: different active_files
    let miss2 = cache::get_cached_rankings(
        &conn,
        "/workspace",
        "gfp-xyz",
        &["src/other.py".to_string()],
        &["config.json".to_string()],
        &["helper".to_string()],
    )
    .unwrap();
    assert!(miss2.is_none(), "different active_files should miss");
}

// ─── Map cache round-trip ─────────────────────────────────────────────────────

#[test]
fn test_map_cache_round_trip() {
    let conn = cache::open_memory_cache().unwrap();

    let entry = CachedMap {
        ranking_fingerprint: "rfp-123".to_string(),
        active_files: vec!["src/main.py".to_string()],
        mentioned_files: vec![],
        mentioned_identifiers: vec![],
        max_tokens: 1024,
        map: "src/main.py\n│ def foo():".to_string(),
        generated_at: 3000,
        included_file_paths: vec!["src/main.py".to_string()],
        symbols_included: 1,
        included_symbols_per_file: HashMap::new(),
        output_format: "tree".to_string(),
        line_truncation: 100,
    };

    cache::put_cached_map(&conn, "/workspace", &entry).unwrap();

    // Hit: all inputs match
    let cached = cache::get_cached_map(
        &conn,
        &cache::MapCacheKey {
            workspace_path: "/workspace",
            ranking_fingerprint: "rfp-123",
            active_files: &["src/main.py".to_string()],
            mentioned_files: &[],
            mentioned_identifiers: &[],
            max_tokens: 1024,
            output_format: "tree",
            line_truncation: 100,
        },
    )
    .unwrap()
    .expect("should be a cache hit");

    assert_eq!(cached.ranking_fingerprint, "rfp-123");
    assert_eq!(cached.map, "src/main.py\n│ def foo():");
    assert_eq!(cached.max_tokens, 1024);
    assert_eq!(cached.generated_at, 3000);

    // Miss: different ranking fingerprint
    let miss = cache::get_cached_map(
        &conn,
        &cache::MapCacheKey {
            workspace_path: "/workspace",
            ranking_fingerprint: "rfp-other",
            active_files: &["src/main.py".to_string()],
            mentioned_files: &[],
            mentioned_identifiers: &[],
            max_tokens: 1024,
            output_format: "tree",
            line_truncation: 100,
        },
    )
    .unwrap();
    assert!(miss.is_none(), "different ranking fingerprint should miss");

    // Miss: different max_tokens
    let miss2 = cache::get_cached_map(
        &conn,
        &cache::MapCacheKey {
            workspace_path: "/workspace",
            ranking_fingerprint: "rfp-123",
            active_files: &["src/main.py".to_string()],
            mentioned_files: &[],
            mentioned_identifiers: &[],
            max_tokens: 2048,
            output_format: "tree",
            line_truncation: 100,
        },
    )
    .unwrap();
    assert!(miss2.is_none(), "different max_tokens should miss");
}

// ─── Map cache last-result semantics ─────────────────────────────────────────

#[test]
fn test_map_cache_last_result_semantics() {
    let conn = cache::open_memory_cache().unwrap();

    let entry_v1 = CachedMap {
        ranking_fingerprint: "rfp-v1".to_string(),
        active_files: vec![],
        mentioned_files: vec![],
        mentioned_identifiers: vec![],
        max_tokens: 512,
        map: "first map".to_string(),
        generated_at: 1000,
        included_file_paths: vec![],
        symbols_included: 0,
        included_symbols_per_file: HashMap::new(),
        output_format: "tree".to_string(),
        line_truncation: 100,
    };

    let entry_v2 = CachedMap {
        ranking_fingerprint: "rfp-v2".to_string(),
        active_files: vec![],
        mentioned_files: vec![],
        mentioned_identifiers: vec![],
        max_tokens: 512,
        map: "second map".to_string(),
        generated_at: 2000,
        included_file_paths: vec![],
        symbols_included: 0,
        included_symbols_per_file: HashMap::new(),
        output_format: "tree".to_string(),
        line_truncation: 100,
    };

    cache::put_cached_map(&conn, "/workspace", &entry_v1).unwrap();
    cache::put_cached_map(&conn, "/workspace", &entry_v2).unwrap();

    // Only the latest entry should be retrievable
    let count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM maps WHERE workspace_path = '/workspace'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        count, 1,
        "map cache should have exactly one entry per workspace"
    );

    // The stored entry should be v2
    let cached = cache::get_cached_map(
        &conn,
        &cache::MapCacheKey {
            workspace_path: "/workspace",
            ranking_fingerprint: "rfp-v2",
            active_files: &[],
            mentioned_files: &[],
            mentioned_identifiers: &[],
            max_tokens: 512,
            output_format: "tree",
            line_truncation: 100,
        },
    )
    .unwrap()
    .expect("v2 should be retrievable");
    assert_eq!(cached.map, "second map");

    // v1 should no longer be retrievable
    let miss = cache::get_cached_map(
        &conn,
        &cache::MapCacheKey {
            workspace_path: "/workspace",
            ranking_fingerprint: "rfp-v1",
            active_files: &[],
            mentioned_files: &[],
            mentioned_identifiers: &[],
            max_tokens: 512,
            output_format: "tree",
            line_truncation: 100,
        },
    )
    .unwrap();
    assert!(miss.is_none(), "v1 should have been overwritten by v2");
}

// ─── ClearCache scope: "file" with uncached file preserves downstream caches ──

#[test]
fn test_clear_file_uncached_preserves_downstream_caches() {
    // Clearing a file that is not in the symbols cache must not
    // cascade to downstream caches (graph/rankings/maps must remain intact).
    let conn = cache::open_memory_cache().unwrap();

    // Populate downstream caches
    let graph = WorkspaceGraph {
        symbols_fingerprint: "fp-stable".to_string(),
        edges: vec![],
        built_at: 1000,
    };
    cache::put_cached_graph(&conn, "/ws", &graph).unwrap();

    let rankings = CachedRankings {
        graph_fingerprint: "fp-stable".to_string(),
        active_files: vec![],
        mentioned_files: vec![],
        mentioned_identifiers: vec![],
        rankings: vec![FileRank {
            file: "a.py".to_string(),
            rank: 0.5,
        }],
        ranked_at: 2000,
    };
    cache::put_cached_rankings(&conn, "/ws", &rankings).unwrap();

    // Delete a file that was never cached — should return 0 rows deleted
    let deleted = cache::delete_cached_symbols(&conn, "nonexistent.py").unwrap();
    assert_eq!(
        deleted, 0,
        "deleting an uncached file should return 0 rows deleted"
    );

    // Downstream caches must still be intact
    let graph_hit = cache::get_cached_graph(&conn, "/ws", "fp-stable").unwrap();
    assert!(
        graph_hit.is_some(),
        "graph cache must be preserved when uncached file is cleared"
    );

    let rankings_hit =
        cache::get_cached_rankings(&conn, "/ws", "fp-stable", &[], &[], &[]).unwrap();
    assert!(
        rankings_hit.is_some(),
        "rankings cache must be preserved when uncached file is cleared"
    );
}

// ─── ClearCache scope: "stale" with no deleted files preserves downstream ─────

#[test]
fn test_clear_stale_no_deletions_preserves_downstream_caches() {
    // When scope "stale" finds no stale entries, downstream caches
    // must not be cleared.
    let tmp = tempfile::TempDir::new().unwrap();
    let workspace = tmp.path();

    // Create a real file and cache it
    let real_file = workspace.join("real.py");
    std::fs::write(&real_file, b"def foo(): pass").unwrap();

    let conn = cache::open_memory_cache().unwrap();

    let sym = Symbol {
        line: 1,
        name: "foo".to_string(),
        kind: SymbolKind::Definition,
        metadata: None,
    };
    cache::put_cached_symbols(&conn, "real.py", 1000, "test-parser", &[sym]).unwrap();

    // Populate downstream caches
    let graph = WorkspaceGraph {
        symbols_fingerprint: "fp-stale-test".to_string(),
        edges: vec![],
        built_at: 1000,
    };
    cache::put_cached_graph(&conn, "/ws", &graph).unwrap();

    // Run delete_stale_symbols — real.py exists, so nothing should be deleted
    let deleted = cache::delete_stale_symbols(&conn, workspace).unwrap();
    assert_eq!(deleted, 0, "no stale symbols should be found");

    // Downstream caches must still be intact
    let graph_hit = cache::get_cached_graph(&conn, "/ws", "fp-stale-test").unwrap();
    assert!(
        graph_hit.is_some(),
        "graph cache must be preserved when no stale symbols are deleted"
    );
}

// ─── ClearCache scope: "stale" with deleted files clears downstream caches ────

#[test]
fn test_clear_stale_with_deletions_clears_downstream_caches() {
    // When stale symbol entries are removed, the downstream caches
    // (graph/rankings/maps) must be cleared to keep the fingerprint chain valid.
    let tmp = tempfile::TempDir::new().unwrap();
    let workspace = tmp.path();

    // Create one real file; "deleted.py" will not exist on disk
    let real_file = workspace.join("real.py");
    std::fs::write(&real_file, b"def foo(): pass").unwrap();

    let conn = cache::open_memory_cache().unwrap();

    let sym = Symbol {
        line: 1,
        name: "foo".to_string(),
        kind: SymbolKind::Definition,
        metadata: None,
    };
    cache::put_cached_symbols(
        &conn,
        "real.py",
        1000,
        "test-parser",
        std::slice::from_ref(&sym),
    )
    .unwrap();
    cache::put_cached_symbols(&conn, "deleted.py", 1000, "test-parser", &[sym]).unwrap();

    // Populate downstream caches
    let graph = WorkspaceGraph {
        symbols_fingerprint: "fp-stale-del".to_string(),
        edges: vec![],
        built_at: 1000,
    };
    cache::put_cached_graph(&conn, "/ws", &graph).unwrap();

    let rankings = CachedRankings {
        graph_fingerprint: "fp-stale-del".to_string(),
        active_files: vec![],
        mentioned_files: vec![],
        mentioned_identifiers: vec![],
        rankings: vec![FileRank {
            file: "real.py".to_string(),
            rank: 0.5,
        }],
        ranked_at: 2000,
    };
    cache::put_cached_rankings(&conn, "/ws", &rankings).unwrap();

    // Run delete_stale_symbols — deleted.py is missing, so 1 row should be removed
    let deleted = cache::delete_stale_symbols(&conn, workspace).unwrap();
    assert_eq!(deleted, 1, "one stale symbol entry should be deleted");

    // Caller (service layer) is responsible for clearing downstream caches when deleted > 0.
    // Here we verify that after clearing downstream caches, they are indeed gone.
    cache::clear_downstream_caches(&conn).unwrap();

    let graph_miss = cache::get_cached_graph(&conn, "/ws", "fp-stale-del").unwrap();
    assert!(
        graph_miss.is_none(),
        "graph cache must be cleared after stale symbol deletion"
    );

    let rankings_miss =
        cache::get_cached_rankings(&conn, "/ws", "fp-stale-del", &[], &[], &[]).unwrap();
    assert!(
        rankings_miss.is_none(),
        "rankings cache must be cleared after stale symbol deletion"
    );
}

#[test]
fn test_cache_schema_has_all_indexes() {
    let conn = cache::open_memory_cache().unwrap();

    let required_indexes = [
        "idx_mtime",
        "idx_indexed_at",
        "idx_built_at",
        "idx_ranked_at",
        "idx_generated_at",
    ];

    for idx in &required_indexes {
        let count: i64 = conn
            .query_row(
                &format!("SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name='{idx}'"),
                [],
                |row| row.get(0),
            )
            .expect("query should succeed");
        assert_eq!(count, 1, "index {idx} should exist");
    }
}

// ─── Definition-only change does NOT invalidate graph cache ───────────────────

#[test]
fn test_definition_only_change_does_not_invalidate_graph() {
    // Build a symbol cache with one reference (A references B)
    let mut cache_v1: std::collections::HashMap<String, CachedSymbols> =
        std::collections::HashMap::new();
    cache_v1.insert(
        "a.py".to_string(),
        CachedSymbols {
            mtime: 1000,
            indexed_at: 1000,
            symbols: vec![Symbol {
                line: 1,
                name: "foo".to_string(),
                kind: SymbolKind::Reference,
                metadata: None,
            }],
        },
    );
    cache_v1.insert(
        "b.py".to_string(),
        CachedSymbols {
            mtime: 1000,
            indexed_at: 1000,
            symbols: vec![Symbol {
                line: 1,
                name: "foo".to_string(),
                kind: SymbolKind::Definition,
                metadata: None,
            }],
        },
    );

    let fp_v1 = compute_symbols_fingerprint(&cache_v1);

    // Simulate a definition-only change: add a new definition in b.py without adding references
    let mut cache_v2 = cache_v1.clone();
    cache_v2.get_mut("b.py").unwrap().symbols.push(Symbol {
        line: 10,
        name: "bar".to_string(),
        kind: SymbolKind::Definition,
        metadata: None,
    });

    let fp_v2 = compute_symbols_fingerprint(&cache_v2);

    assert_eq!(
        fp_v1, fp_v2,
        "definition-only change must not change the symbols fingerprint (graph cache must not be invalidated)"
    );
}

// ─── Adding a reference DOES invalidate graph cache ──────────────────────────

#[test]
fn test_adding_reference_invalidates_graph() {
    let mut cache_v1: std::collections::HashMap<String, CachedSymbols> =
        std::collections::HashMap::new();
    cache_v1.insert(
        "a.py".to_string(),
        CachedSymbols {
            mtime: 1000,
            indexed_at: 1000,
            symbols: vec![Symbol {
                line: 1,
                name: "foo".to_string(),
                kind: SymbolKind::Reference,
                metadata: None,
            }],
        },
    );

    let fp_v1 = compute_symbols_fingerprint(&cache_v1);

    // Add a new reference
    let mut cache_v2 = cache_v1.clone();
    cache_v2.get_mut("a.py").unwrap().symbols.push(Symbol {
        line: 5,
        name: "bar".to_string(),
        kind: SymbolKind::Reference,
        metadata: None,
    });

    let fp_v2 = compute_symbols_fingerprint(&cache_v2);

    assert_ne!(
        fp_v1, fp_v2,
        "adding a reference must change the symbols fingerprint (graph cache must be invalidated)"
    );
}

// ─── rankings_fingerprint changes when file ranks change ─────────────────────

#[test]
fn test_rankings_fingerprint_changes_when_ranks_change() {
    let ranks_v1 = vec![
        FileRank {
            file: "a.py".to_string(),
            rank: 0.6,
        },
        FileRank {
            file: "b.py".to_string(),
            rank: 0.4,
        },
    ];
    let ranks_v2 = vec![
        FileRank {
            file: "a.py".to_string(),
            rank: 0.3,
        },
        FileRank {
            file: "b.py".to_string(),
            rank: 0.7,
        },
    ];

    let fp_v1 = rankings_fingerprint(&ranks_v1);
    let fp_v2 = rankings_fingerprint(&ranks_v2);

    assert_ne!(
        fp_v1, fp_v2,
        "rankings_fingerprint must change when file rank scores change"
    );
}

// ─── Reordering active_files does NOT cause rankings cache miss ───────────────

#[test]
fn test_reordering_active_files_does_not_cause_rankings_cache_miss() {
    let conn = cache::open_memory_cache().unwrap();

    let rankings = CachedRankings {
        graph_fingerprint: "gfp-order".to_string(),
        active_files: vec!["src/a.py".to_string(), "src/b.py".to_string()],
        mentioned_files: vec![],
        mentioned_identifiers: vec![],
        rankings: vec![FileRank {
            file: "src/a.py".to_string(),
            rank: 0.5,
        }],
        ranked_at: 5000,
    };

    cache::put_cached_rankings(&conn, "/ws", &rankings).unwrap();

    // Query with active_files in reversed order — should still hit
    let hit = cache::get_cached_rankings(
        &conn,
        "/ws",
        "gfp-order",
        &["src/b.py".to_string(), "src/a.py".to_string()],
        &[],
        &[],
    )
    .unwrap();

    assert!(
        hit.is_some(),
        "reordering active_files must not cause a rankings cache miss (context_matches is order-independent)"
    );
}

// ─── Changing active_files invalidates rankings but NOT graph ─────────────────

#[test]
fn test_changing_active_files_invalidates_rankings_not_graph() {
    // The graph fingerprint is based on reference symbols only — active_files are not part of it.
    // Changing active_files should cause a rankings cache miss but leave the graph cache intact.
    let conn = cache::open_memory_cache().unwrap();

    // Store a graph
    let graph = WorkspaceGraph {
        symbols_fingerprint: "gfp-stable".to_string(),
        edges: vec![],
        built_at: 1000,
    };
    cache::put_cached_graph(&conn, "/ws", &graph).unwrap();

    // Store rankings with active_files = ["a.py"]
    let rankings = CachedRankings {
        graph_fingerprint: "gfp-stable".to_string(),
        active_files: vec!["a.py".to_string()],
        mentioned_files: vec![],
        mentioned_identifiers: vec![],
        rankings: vec![FileRank {
            file: "a.py".to_string(),
            rank: 0.8,
        }],
        ranked_at: 2000,
    };
    cache::put_cached_rankings(&conn, "/ws", &rankings).unwrap();

    // Graph cache should still hit with the same fingerprint
    let graph_hit = cache::get_cached_graph(&conn, "/ws", "gfp-stable").unwrap();
    assert!(
        graph_hit.is_some(),
        "graph cache must still hit after active_files change"
    );

    // Rankings cache should miss with different active_files
    let rankings_miss = cache::get_cached_rankings(
        &conn,
        "/ws",
        "gfp-stable",
        &["b.py".to_string()], // different active_files
        &[],
        &[],
    )
    .unwrap();
    assert!(
        rankings_miss.is_none(),
        "rankings cache must miss when active_files change"
    );
}

#[test]
fn test_rankings_cache_miss_on_changed_mentioned_files() {
    let conn = cache::open_memory_cache().unwrap();

    let rankings = CachedRankings {
        graph_fingerprint: "gfp-mentions".to_string(),
        active_files: vec![],
        mentioned_files: vec!["config.json".to_string()],
        mentioned_identifiers: vec![],
        rankings: vec![FileRank {
            file: "src/main.py".to_string(),
            rank: 0.5,
        }],
        ranked_at: 1000,
    };

    cache::put_cached_rankings(&conn, "/ws", &rankings).unwrap();

    let miss = cache::get_cached_rankings(
        &conn,
        "/ws",
        "gfp-mentions",
        &[],
        &["other.json".to_string()],
        &[],
    )
    .unwrap();

    assert!(
        miss.is_none(),
        "changed mentioned_files should cause a rankings cache miss"
    );
}

#[test]
fn test_rankings_cache_miss_on_changed_mentioned_identifiers() {
    let conn = cache::open_memory_cache().unwrap();

    let rankings = CachedRankings {
        graph_fingerprint: "gfp-idents".to_string(),
        active_files: vec![],
        mentioned_files: vec![],
        mentioned_identifiers: vec!["foo".to_string()],
        rankings: vec![FileRank {
            file: "src/main.py".to_string(),
            rank: 0.5,
        }],
        ranked_at: 1000,
    };

    cache::put_cached_rankings(&conn, "/ws", &rankings).unwrap();

    let miss =
        cache::get_cached_rankings(&conn, "/ws", "gfp-idents", &[], &[], &["bar".to_string()])
            .unwrap();

    assert!(
        miss.is_none(),
        "changed mentioned_identifiers should cause a rankings cache miss"
    );
}

#[test]
fn test_map_cache_miss_on_changed_active_files() {
    let conn = cache::open_memory_cache().unwrap();

    let entry = CachedMap {
        ranking_fingerprint: "rfp-test".to_string(),
        active_files: vec!["a.py".to_string()],
        mentioned_files: vec![],
        mentioned_identifiers: vec![],
        max_tokens: 1024,
        map: "test map".to_string(),
        generated_at: 1000,
        included_file_paths: vec![],
        symbols_included: 0,
        included_symbols_per_file: HashMap::new(),
        output_format: "tree".to_string(),
        line_truncation: 100,
    };

    cache::put_cached_map(&conn, "/ws", &entry).unwrap();

    let miss = cache::get_cached_map(
        &conn,
        &cache::MapCacheKey {
            workspace_path: "/ws",
            ranking_fingerprint: "rfp-test",
            active_files: &["b.py".to_string()],
            mentioned_files: &[],
            mentioned_identifiers: &[],
            max_tokens: 1024,
            output_format: "tree",
            line_truncation: 100,
        },
    )
    .unwrap();

    assert!(miss.is_none(), "changed active_files should miss map cache");
}

#[test]
fn test_map_cache_miss_on_changed_mentioned_files() {
    let conn = cache::open_memory_cache().unwrap();

    let entry = CachedMap {
        ranking_fingerprint: "rfp-test".to_string(),
        active_files: vec![],
        mentioned_files: vec!["config.json".to_string()],
        mentioned_identifiers: vec![],
        max_tokens: 1024,
        map: "test map".to_string(),
        generated_at: 1000,
        included_file_paths: vec![],
        symbols_included: 0,
        included_symbols_per_file: HashMap::new(),
        output_format: "tree".to_string(),
        line_truncation: 100,
    };

    cache::put_cached_map(&conn, "/ws", &entry).unwrap();

    let miss = cache::get_cached_map(
        &conn,
        &cache::MapCacheKey {
            workspace_path: "/ws",
            ranking_fingerprint: "rfp-test",
            active_files: &[],
            mentioned_files: &["other.json".to_string()],
            mentioned_identifiers: &[],
            max_tokens: 1024,
            output_format: "tree",
            line_truncation: 100,
        },
    )
    .unwrap();

    assert!(
        miss.is_none(),
        "changed mentioned_files should miss map cache"
    );
}

#[test]
fn test_map_cache_miss_on_changed_mentioned_identifiers() {
    let conn = cache::open_memory_cache().unwrap();

    let entry = CachedMap {
        ranking_fingerprint: "rfp-test".to_string(),
        active_files: vec![],
        mentioned_files: vec![],
        mentioned_identifiers: vec!["foo".to_string()],
        max_tokens: 1024,
        map: "test map".to_string(),
        generated_at: 1000,
        included_file_paths: vec![],
        symbols_included: 0,
        included_symbols_per_file: HashMap::new(),
        output_format: "tree".to_string(),
        line_truncation: 100,
    };

    cache::put_cached_map(&conn, "/ws", &entry).unwrap();

    let miss = cache::get_cached_map(
        &conn,
        &cache::MapCacheKey {
            workspace_path: "/ws",
            ranking_fingerprint: "rfp-test",
            active_files: &[],
            mentioned_files: &[],
            mentioned_identifiers: &["bar".to_string()],
            max_tokens: 1024,
            output_format: "tree",
            line_truncation: 100,
        },
    )
    .unwrap();

    assert!(
        miss.is_none(),
        "changed mentioned_identifiers should miss map cache"
    );
}

#[test]
fn test_map_cache_miss_on_changed_output_format() {
    let conn = cache::open_memory_cache().unwrap();

    let entry = CachedMap {
        ranking_fingerprint: "rfp-test".to_string(),
        active_files: vec![],
        mentioned_files: vec![],
        mentioned_identifiers: vec![],
        max_tokens: 1024,
        map: "test map".to_string(),
        generated_at: 1000,
        included_file_paths: vec![],
        symbols_included: 0,
        included_symbols_per_file: HashMap::new(),
        output_format: "tree".to_string(),
        line_truncation: 100,
    };

    cache::put_cached_map(&conn, "/ws", &entry).unwrap();

    let miss = cache::get_cached_map(
        &conn,
        &cache::MapCacheKey {
            workspace_path: "/ws",
            ranking_fingerprint: "rfp-test",
            active_files: &[],
            mentioned_files: &[],
            mentioned_identifiers: &[],
            max_tokens: 1024,
            output_format: "json",
            line_truncation: 100,
        },
    )
    .unwrap();

    assert!(
        miss.is_none(),
        "changed output_format should miss map cache"
    );
}

#[test]
fn test_map_cache_miss_on_changed_line_truncation() {
    let conn = cache::open_memory_cache().unwrap();

    let entry = CachedMap {
        ranking_fingerprint: "rfp-test".to_string(),
        active_files: vec![],
        mentioned_files: vec![],
        mentioned_identifiers: vec![],
        max_tokens: 1024,
        map: "test map".to_string(),
        generated_at: 1000,
        included_file_paths: vec![],
        symbols_included: 0,
        included_symbols_per_file: HashMap::new(),
        output_format: "tree".to_string(),
        line_truncation: 100,
    };

    cache::put_cached_map(&conn, "/ws", &entry).unwrap();

    let miss = cache::get_cached_map(
        &conn,
        &cache::MapCacheKey {
            workspace_path: "/ws",
            ranking_fingerprint: "rfp-test",
            active_files: &[],
            mentioned_files: &[],
            mentioned_identifiers: &[],
            max_tokens: 1024,
            output_format: "tree",
            line_truncation: 80,
        },
    )
    .unwrap();

    assert!(
        miss.is_none(),
        "changed line_truncation should miss map cache"
    );
}

#[test]
fn test_cache_version_bump_clears_graph_rankings_maps() {
    let tmp = TempDir::new().unwrap();
    let db_path = tmp.path().join("test.db");

    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS cache_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS symbols (
                 file_path TEXT PRIMARY KEY, mtime INTEGER NOT NULL,
                 data BLOB NOT NULL, indexed_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS graph (
                 workspace_path TEXT PRIMARY KEY,
                 symbols_fingerprint TEXT NOT NULL,
                 data BLOB NOT NULL,
                 built_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS rankings (
                 workspace_path TEXT PRIMARY KEY,
                 graph_fingerprint TEXT NOT NULL,
                 active_files TEXT NOT NULL,
                 mentioned_files TEXT NOT NULL,
                 mentioned_identifiers TEXT NOT NULL,
                 data BLOB NOT NULL,
                 ranked_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS maps (
                 workspace_path TEXT PRIMARY KEY,
                 ranking_fingerprint TEXT NOT NULL,
                 active_files TEXT NOT NULL,
                 mentioned_files TEXT NOT NULL,
                 mentioned_identifiers TEXT NOT NULL,
                 max_tokens INTEGER NOT NULL,
                 data BLOB NOT NULL,
                 generated_at INTEGER NOT NULL
             );",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO cache_meta (key, value) VALUES ('version', '0')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO symbols (file_path, mtime, data, indexed_at) VALUES ('/old.py', 1, '[]', 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO graph (workspace_path, symbols_fingerprint, data, built_at) VALUES ('/ws', 'fp', '[]', 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO rankings (workspace_path, graph_fingerprint, active_files, mentioned_files, mentioned_identifiers, data, ranked_at)
             VALUES ('/ws', 'gfp', '[]', '[]', '[]', '[]', 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO maps (workspace_path, ranking_fingerprint, active_files, mentioned_files, mentioned_identifiers, max_tokens, data, generated_at)
             VALUES ('/ws', 'rfp', '[]', '[]', '[]', 10, 'map', 1)",
            [],
        )
        .unwrap();
    }

    let conn = cache::open_cache_at(&db_path).unwrap();

    for table in &["symbols", "graph", "rankings", "maps"] {
        let count: i64 = conn
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(count, 0, "version bump should clear {table}");
    }
}

// ─── Parser identity in the symbols cache ─────────────────────────────────────

fn one_symbol(name: &str) -> Vec<Symbol> {
    vec![Symbol {
        line: 1,
        name: name.to_string(),
        kind: SymbolKind::Definition,
        metadata: None,
    }]
}

#[test]
fn test_symbols_parser_id_mismatch_is_cache_miss() {
    let conn = cache::open_memory_cache().unwrap();
    cache::put_cached_symbols(&conn, "/file.py", 1000, "parser-a", &one_symbol("a")).unwrap();

    let other = cache::get_cached_symbols(&conn, "/file.py", 1000, "parser-b").unwrap();
    assert!(other.is_none(), "different parser_id must miss the cache");

    let same = cache::get_cached_symbols(&conn, "/file.py", 1000, "parser-a").unwrap();
    assert!(same.is_some(), "matching parser_id must hit the cache");
}

#[test]
fn test_symbols_put_replaces_entry_for_new_parser() {
    let conn = cache::open_memory_cache().unwrap();
    cache::put_cached_symbols(&conn, "/file.py", 1000, "parser-a", &one_symbol("a")).unwrap();
    cache::put_cached_symbols(&conn, "/file.py", 1000, "parser-b", &one_symbol("b")).unwrap();

    let cached = cache::get_cached_symbols(&conn, "/file.py", 1000, "parser-b")
        .unwrap()
        .expect("new parser entry should be cached");
    assert_eq!(cached.symbols[0].name, "b");

    let old = cache::get_cached_symbols(&conn, "/file.py", 1000, "parser-a").unwrap();
    assert!(
        old.is_none(),
        "single entry per file: old parser entry is gone"
    );
}

/// A cache written by version 2 has a `symbols` table without `parser_id`.
/// Opening it with the current version must recreate the table rather than
/// fail on the new column.
#[test]
fn test_cache_upgrade_from_version_2_recreates_symbols_table() {
    let tmp = TempDir::new().unwrap();
    let db_path = tmp.path().join("v2.db");

    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE cache_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE symbols (
                 file_path TEXT PRIMARY KEY, mtime INTEGER NOT NULL,
                 data BLOB NOT NULL, indexed_at INTEGER NOT NULL
             );
             INSERT INTO cache_meta (key, value) VALUES ('version', '2');
             INSERT INTO symbols (file_path, mtime, data, indexed_at)
                 VALUES ('/old.py', 1000, '[]', 1);",
        )
        .unwrap();
    }

    let conn = cache::open_cache_at(&db_path).expect("upgrade must not fail");
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM symbols", [], |row| row.get(0))
        .unwrap();
    assert_eq!(count, 0, "version 2 entries must be dropped");

    cache::put_cached_symbols(&conn, "/new.py", 1000, "parser-a", &one_symbol("new")).unwrap();
    let cached = cache::get_cached_symbols(&conn, "/new.py", 1000, "parser-a")
        .unwrap()
        .expect("post-upgrade entries should round-trip");
    assert_eq!(cached.symbols[0].name, "new");
}
