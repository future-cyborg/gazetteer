/// Map generation output and caching tests.
use gazetteer_core::cache;
use gazetteer_core::graph::build_graph;
use gazetteer_core::mapgen::{
    CachedMap, MapFormat, MapRequest, OutputMap, collect_special_files, generate_map,
    is_special_file,
};
use gazetteer_core::ranking::{
    CachedRankings, RankedSymbol, RankingContext, compute_rankings, compute_symbol_rankings,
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

/// (file, definitions as (name, line), references as (name, line))
type CacheEntrySpec<'a> = (&'a str, &'a [(&'a str, u32)], &'a [(&'a str, u32)]);

fn make_cache(entries: &[CacheEntrySpec<'_>]) -> HashMap<String, CachedSymbols> {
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

fn count_tokens(s: &str) -> usize {
    s.len().div_ceil(4)
}

// ─── Token Budget Tests ───────────────────────────────────────────────────────

#[test]
fn test_count_tokens_edge_cases() {
    assert_eq!(gazetteer_core::mapgen::count_tokens(""), 0);
    assert_eq!(gazetteer_core::mapgen::count_tokens("a"), 1);
    assert_eq!(gazetteer_core::mapgen::count_tokens("abcd"), 1);
    assert_eq!(gazetteer_core::mapgen::count_tokens("abcde"), 2);
}

#[test]
fn test_generate_map_empty_workspace() {
    let symbol_cache: HashMap<String, CachedSymbols> = HashMap::new();
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = vec![];
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &ranked,
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100,
        format: MapFormat::Tree,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &HashMap::new(),
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    assert!(
        output.map.is_empty(),
        "empty workspace should yield empty map"
    );
    assert_eq!(output.symbols_included, 0);
    assert_eq!(output.files_included, 0);
}

#[test]
fn test_generate_map_max_tokens_zero() {
    let symbol_cache = make_cache(&[("main.py", &[("main", 1)], &[])]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &compute_symbol_rankings(&rankings, &graph, &symbol_cache),
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 0,
        format: MapFormat::Tree,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &HashMap::new(),
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    assert_eq!(
        output.symbols_included, 0,
        "max_tokens=0 should include no symbols"
    );
    assert!(
        output.map.is_empty(),
        "max_tokens=0 should yield an empty map"
    );
}

#[test]
fn test_generate_map_all_entries_exceed_budget() {
    let symbol_cache = make_cache(&[
        ("main.py", &[("very_long_symbol_name_one", 1)], &[]),
        ("utils.py", &[("very_long_symbol_name_two", 1)], &[]),
    ]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let active_files = vec!["main.py".to_string()];

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &compute_symbol_rankings(&rankings, &graph, &symbol_cache),
        active_files: &active_files,
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 1,
        format: MapFormat::Tree,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &HashMap::new(),
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    assert_eq!(
        output.symbols_included, 0,
        "budget too small should include no symbols"
    );
    assert!(
        output.map.is_empty(),
        "budget too small should yield an empty map"
    );
}

#[test]
fn test_map_respects_token_budget() {
    let symbol_cache = make_cache(&[
        (
            "main.py",
            &[("main", 1), ("run", 5), ("setup", 10)],
            &[("foo", 15)],
        ),
        ("utils.py", &[("foo", 1), ("bar", 5), ("baz", 10)], &[]),
        ("helpers.py", &[("helper", 1)], &[]),
    ]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &compute_symbol_rankings(&rankings, &graph, &symbol_cache),
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 50,
        format: MapFormat::Tree,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &std::collections::HashMap::new(),
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    let tokens = count_tokens(&output.map);
    // active_files is empty, so the effective budget is max_tokens * no_active_files_multiplier = 50 * 8 = 400
    let effective_budget = 50 * 8;
    assert!(
        tokens <= effective_budget,
        "map should fit within effective token budget of {effective_budget}, got {tokens} tokens ({} chars)",
        output.map.len()
    );
}

#[test]
fn test_map_includes_all_symbols_when_budget_is_large() {
    let symbol_cache = make_cache(&[
        ("main.py", &[("main", 1)], &[]),
        ("utils.py", &[("foo", 1)], &[]),
    ]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &compute_symbol_rankings(&rankings, &graph, &symbol_cache),
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Tree,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &std::collections::HashMap::new(),
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    // Both files should appear in the map
    assert!(output.map.contains("main.py"), "main.py should be in map");
    assert!(output.map.contains("utils.py"), "utils.py should be in map");
}

#[test]
fn test_map_higher_ranked_symbols_included_over_lower() {
    // utils.py is heavily referenced (high rank), helpers.py is not.
    // With a tight budget, utils.py should be included over helpers.py.
    let symbol_cache = make_cache(&[
        (
            "main.py",
            &[],
            &[("foo", 1), ("foo", 2), ("foo", 3), ("foo", 4), ("foo", 5)],
        ),
        ("utils.py", &[("foo", 1)], &[]),
        ("helpers.py", &[("helper", 1)], &[]),
    ]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);

    // Very tight budget — should only fit one file
    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &compute_symbol_rankings(&rankings, &graph, &symbol_cache),
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 10,
        format: MapFormat::Tree,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &std::collections::HashMap::new(),
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    // utils.py is more referenced, so it should be included if anything is
    if output.map.contains("helpers.py") {
        assert!(
            output.map.contains("utils.py"),
            "if helpers.py is included, utils.py (higher ranked) must also be included"
        );
    }
}

/// A special file with no symbols must appear as just the filename
/// (no colon suffix, no │ excerpt lines) in tree format output.
#[test]
fn test_special_file_no_symbols_appears_as_filename_only() {
    // README.md is a special file with no symbols — should render as "README.md\n" only.
    let symbol_cache = make_cache(&[("main.py", &[("main", 1)], &[])]);
    let mut all_files: Vec<String> = symbol_cache.keys().cloned().collect();
    all_files.push("README.md".to_string());

    let graph = build_graph(&symbol_cache);
    let rankings = compute_rankings(&graph, &RankingContext::default(), &all_files);

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &compute_symbol_rankings(&rankings, &graph, &symbol_cache),
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Tree,
        line_truncation: 100,
        workspace_files: &all_files,
        file_contents: &HashMap::new(),
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    // README.md must appear in the map
    assert!(
        output.map.contains("README.md"),
        "README.md should appear in map"
    );

    // The README.md entry must NOT have a colon suffix (that would indicate it has symbols)
    assert!(
        !output.map.contains("README.md:"),
        "symbol-less special file must not have a colon suffix; got:\n{}",
        output.map
    );

    // There must be no │ lines immediately following README.md
    let lines: Vec<&str> = output.map.lines().collect();
    let readme_pos = lines
        .iter()
        .position(|l| *l == "README.md")
        .expect("README.md header line should exist without colon");
    let next_line = lines.get(readme_pos + 1).copied().unwrap_or("");
    assert!(
        !next_line.starts_with('│'),
        "symbol-less special file must have no │ excerpt lines; got next line: {:?}",
        next_line
    );
}

#[test]
fn test_special_file_readme_appears_in_map() {
    // README.md is a special file and should be prepended to the ranked list.
    let symbol_cache = make_cache(&[
        ("main.py", &[("main", 1)], &[]),
        ("utils.py", &[("foo", 1)], &[]),
    ]);
    // Add README.md as a workspace file (no symbols)
    let mut all_files: Vec<String> = symbol_cache.keys().cloned().collect();
    all_files.push("README.md".to_string());

    let graph = build_graph(&symbol_cache);
    let rankings = compute_rankings(&graph, &RankingContext::default(), &all_files);

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &compute_symbol_rankings(&rankings, &graph, &symbol_cache),
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Tree,
        line_truncation: 100,
        workspace_files: &all_files,
        file_contents: &std::collections::HashMap::new(),
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    assert!(
        output.map.contains("README.md"),
        "README.md should appear in map as special file"
    );
}

#[test]
fn test_special_file_not_duplicated() {
    // Special files with symbols should appear in natural rank order; symbol-less
    // special files should still be prepended as header-only entries.
    let symbol_cache = make_cache(&[
        ("main.py", &[("main", 1)], &[]),
        ("setup.py", &[("setup", 1)], &[]),
    ]);

    let mut all_files: Vec<String> = symbol_cache.keys().cloned().collect();
    // README.md is special but has no symbols.
    all_files.push("README.md".to_string());

    let graph = build_graph(&symbol_cache);
    let rankings = compute_rankings(
        &graph,
        &RankingContext {
            active_files: vec!["main.py".to_string()],
            ..Default::default()
        },
        &all_files,
    );

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &compute_symbol_rankings(&rankings, &graph, &symbol_cache),
        active_files: &["main.py".to_string()],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Tree,
        line_truncation: 100,
        workspace_files: &all_files,
        file_contents: &std::collections::HashMap::new(),
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    let readme_pos = output
        .map
        .find("README.md")
        .expect("README.md should be present");
    let main_pos = output
        .map
        .find("main.py")
        .expect("main.py should be present");
    let setup_pos = output
        .map
        .find("setup.py")
        .expect("setup.py should be present");

    assert!(
        readme_pos < main_pos,
        "README.md should appear before main.py"
    );
    assert!(
        readme_pos < setup_pos,
        "README.md should appear before setup.py"
    );
    assert!(
        main_pos < setup_pos,
        "setup.py should follow main.py in rank order"
    );

    let count = output.map.matches("setup.py").count();
    assert_eq!(count, 1, "setup.py should appear exactly once, got {count}");
}

// ─── Output Format Tests ──────────────────────────────────────────────────────

#[test]
fn test_tree_format_produces_nonempty_output() {
    let symbol_cache = make_cache(&[("main.py", &[("main", 1), ("run", 5)], &[])]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &compute_symbol_rankings(&rankings, &graph, &symbol_cache),
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Tree,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &std::collections::HashMap::new(),
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    assert!(
        !output.map.is_empty(),
        "tree format should produce non-empty output"
    );
    assert!(
        output.map.contains("main.py"),
        "tree format should include file name"
    );
}

#[test]
fn test_json_format_produces_valid_json() {
    let symbol_cache = make_cache(&[("main.py", &[("main", 1)], &[])]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &compute_symbol_rankings(&rankings, &graph, &symbol_cache),
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Json,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &std::collections::HashMap::new(),
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    assert!(
        !output.map.is_empty(),
        "JSON format should produce non-empty output"
    );
    let parsed: serde_json::Value =
        serde_json::from_str(&output.map).expect("JSON format should produce valid JSON");
    assert!(
        parsed.get("files").is_some(),
        "JSON output should have 'files' key"
    );
}

#[test]
fn test_markdown_format_produces_nonempty_output() {
    let symbol_cache = make_cache(&[("main.py", &[("main", 1)], &[])]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &compute_symbol_rankings(&rankings, &graph, &symbol_cache),
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Markdown,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &std::collections::HashMap::new(),
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    assert!(
        !output.map.is_empty(),
        "markdown format should produce non-empty output"
    );
    assert!(
        output.map.contains("main.py"),
        "markdown format should include file name"
    );
}

#[test]
fn test_tree_format_uses_pipe_prefix() {
    let symbol_cache = make_cache(&[("main.py", &[("main", 1)], &[])]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &compute_symbol_rankings(&rankings, &graph, &symbol_cache),
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Tree,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &std::collections::HashMap::new(),
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    // Tree format uses │ prefix for shown lines
    assert!(
        output.map.contains('│'),
        "tree format should use │ prefix for code lines"
    );
}

#[test]
fn test_tree_format_line_truncation() {
    // Lines longer than line_truncation should be truncated
    let long_name = "a".repeat(200);
    let symbol_cache = make_cache(&[("main.py", &[(&long_name, 1)], &[])]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &compute_symbol_rankings(&rankings, &graph, &symbol_cache),
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Tree,
        line_truncation: 50,
        workspace_files: &files,
        file_contents: &std::collections::HashMap::new(),
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    // No line in the output (excluding the file header) should exceed line_truncation + prefix
    for line in output.map.lines() {
        if let Some(content) = line.strip_prefix('│') {
            // strip_prefix removes the `│` (3 bytes) and leaves the following space
            assert!(
                content.len() <= 50,
                "line content should be truncated to 50 chars, got {} chars: {line:?}",
                content.len()
            );
        }
    }
}

// ─── Map Cache Tests ──────────────────────────────────────────────────────────

#[test]
fn test_map_cache_stores_and_retrieves() {
    let conn = cache::open_memory_cache().unwrap();

    let entry = CachedMap {
        ranking_fingerprint: "fp123".to_string(),
        active_files: vec!["a.py".to_string()],
        mentioned_files: vec![],
        mentioned_identifiers: vec![],
        max_tokens: 1024,
        map: "README.md\n\nmain.py:\n│def main():\n".to_string(),
        included_file_paths: vec![],
        symbols_included: 0,
        included_symbols_per_file: std::collections::HashMap::new(),
        generated_at: 1000,
        output_format: "tree".to_string(),
        line_truncation: 100,
    };

    cache::put_cached_map(&conn, "/ws", &entry).unwrap();

    let cached = cache::get_cached_map(
        &conn,
        &cache::MapCacheKey {
            workspace_path: "/ws",
            ranking_fingerprint: "fp123",
            active_files: &["a.py".to_string()],
            mentioned_files: &[],
            mentioned_identifiers: &[],
            max_tokens: 1024,
            output_format: "tree",
            line_truncation: 100,
        },
    )
    .unwrap()
    .expect("should be a cache hit");

    assert_eq!(cached.map, entry.map);
    assert_eq!(cached.max_tokens, 1024);
}

#[test]
fn test_map_cache_miss_on_ranking_fingerprint_change() {
    let conn = cache::open_memory_cache().unwrap();

    let entry = CachedMap {
        ranking_fingerprint: "fp123".to_string(),
        active_files: vec![],
        mentioned_files: vec![],
        mentioned_identifiers: vec![],
        max_tokens: 1024,
        map: "test map".to_string(),
        included_file_paths: vec![],
        symbols_included: 0,
        included_symbols_per_file: std::collections::HashMap::new(),
        generated_at: 1000,
        output_format: "tree".to_string(),
        line_truncation: 100,
    };
    cache::put_cached_map(&conn, "/ws", &entry).unwrap();

    let result = cache::get_cached_map(
        &conn,
        &cache::MapCacheKey {
            workspace_path: "/ws",
            ranking_fingerprint: "different-fp",
            active_files: &[],
            mentioned_files: &[],
            mentioned_identifiers: &[],
            max_tokens: 1024,
            output_format: "tree",
            line_truncation: 100,
        },
    )
    .unwrap();
    assert!(
        result.is_none(),
        "different ranking fingerprint should be a cache miss"
    );
}

#[test]
fn test_map_cache_miss_on_token_budget_change() {
    let conn = cache::open_memory_cache().unwrap();

    let entry = CachedMap {
        ranking_fingerprint: "fp123".to_string(),
        active_files: vec![],
        mentioned_files: vec![],
        mentioned_identifiers: vec![],
        max_tokens: 1024,
        map: "test map".to_string(),
        included_file_paths: vec![],
        symbols_included: 0,
        included_symbols_per_file: std::collections::HashMap::new(),
        generated_at: 1000,
        output_format: "tree".to_string(),
        line_truncation: 100,
    };
    cache::put_cached_map(&conn, "/ws", &entry).unwrap();

    let result = cache::get_cached_map(
        &conn,
        &cache::MapCacheKey {
            workspace_path: "/ws",
            ranking_fingerprint: "fp123",
            active_files: &[],
            mentioned_files: &[],
            mentioned_identifiers: &[],
            max_tokens: 2048,
            output_format: "tree",
            line_truncation: 100,
        },
    )
    .unwrap();
    assert!(
        result.is_none(),
        "different max_tokens should be a cache miss"
    );
}

#[test]
fn test_map_cache_last_result_semantics() {
    // Map cache has single-entry per workspace — second write overwrites first.
    let conn = cache::open_memory_cache().unwrap();

    let entry1 = CachedMap {
        ranking_fingerprint: "fp1".to_string(),
        active_files: vec![],
        mentioned_files: vec![],
        mentioned_identifiers: vec![],
        max_tokens: 1024,
        map: "first map".to_string(),
        included_file_paths: vec![],
        symbols_included: 0,
        included_symbols_per_file: std::collections::HashMap::new(),
        generated_at: 1000,
        output_format: "tree".to_string(),
        line_truncation: 100,
    };
    let entry2 = CachedMap {
        ranking_fingerprint: "fp2".to_string(),
        active_files: vec![],
        mentioned_files: vec![],
        mentioned_identifiers: vec![],
        max_tokens: 2048,
        map: "second map".to_string(),
        included_file_paths: vec![],
        symbols_included: 0,
        included_symbols_per_file: std::collections::HashMap::new(),
        generated_at: 2000,
        output_format: "tree".to_string(),
        line_truncation: 100,
    };

    cache::put_cached_map(&conn, "/ws", &entry1).unwrap();
    cache::put_cached_map(&conn, "/ws", &entry2).unwrap();

    // First entry should be gone
    let r1 = cache::get_cached_map(
        &conn,
        &cache::MapCacheKey {
            workspace_path: "/ws",
            ranking_fingerprint: "fp1",
            active_files: &[],
            mentioned_files: &[],
            mentioned_identifiers: &[],
            max_tokens: 1024,
            output_format: "tree",
            line_truncation: 100,
        },
    )
    .unwrap();
    assert!(r1.is_none(), "first entry should be overwritten");

    // Second entry should be present
    let r2 = cache::get_cached_map(
        &conn,
        &cache::MapCacheKey {
            workspace_path: "/ws",
            ranking_fingerprint: "fp2",
            active_files: &[],
            mentioned_files: &[],
            mentioned_identifiers: &[],
            max_tokens: 2048,
            output_format: "tree",
            line_truncation: 100,
        },
    )
    .unwrap();
    assert!(r2.is_some(), "second entry should be present");
    assert_eq!(r2.unwrap().map, "second map");
}

#[test]
fn test_map_cache_hit_on_unchanged_inputs() {
    let conn = cache::open_memory_cache().unwrap();

    let entry = CachedMap {
        ranking_fingerprint: "fp123".to_string(),
        active_files: vec!["a.py".to_string()],
        mentioned_files: vec!["b.py".to_string()],
        mentioned_identifiers: vec!["foo".to_string()],
        max_tokens: 1024,
        map: "cached map content".to_string(),
        included_file_paths: vec![],
        symbols_included: 0,
        included_symbols_per_file: std::collections::HashMap::new(),
        generated_at: 1000,
        output_format: "tree".to_string(),
        line_truncation: 100,
    };
    cache::put_cached_map(&conn, "/ws", &entry).unwrap();

    let cached = cache::get_cached_map(
        &conn,
        &cache::MapCacheKey {
            workspace_path: "/ws",
            ranking_fingerprint: "fp123",
            active_files: &["a.py".to_string()],
            mentioned_files: &["b.py".to_string()],
            mentioned_identifiers: &["foo".to_string()],
            max_tokens: 1024,
            output_format: "tree",
            line_truncation: 100,
        },
    )
    .unwrap();
    assert!(cached.is_some(), "same inputs should be a cache hit");
}

// ─── Metadata Tests ───────────────────────────────────────────────────────────

#[test]
fn test_output_metadata_tokens_used() {
    let symbol_cache = make_cache(&[("main.py", &[("main", 1)], &[])]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &compute_symbol_rankings(&rankings, &graph, &symbol_cache),
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Tree,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &std::collections::HashMap::new(),
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    let expected_tokens = count_tokens(&output.map);
    assert_eq!(
        output.tokens_used, expected_tokens as u32,
        "tokens_used should match actual token count"
    );
}

#[test]
fn test_output_metadata_files_included() {
    let symbol_cache = make_cache(&[
        ("main.py", &[("main", 1)], &[]),
        ("utils.py", &[("foo", 1)], &[]),
    ]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &compute_symbol_rankings(&rankings, &graph, &symbol_cache),
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Tree,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &std::collections::HashMap::new(),
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    assert!(
        output.files_included >= 1,
        "at least one file should be included"
    );
}

// ─── Symbol Ranking Tests ─────────────────────────────────────────

#[test]
fn test_symbol_ranking_distributes_file_rank_to_symbols() {
    // Setup: many files reference "foo" from b.py, making b.py high-ranked.
    // "foo" in b.py should receive a high symbol rank via edge distribution.
    // "baz" in c.py is never referenced, so it gets only residual rank.
    let symbol_cache = make_cache(&[
        ("ref1.py", &[], &[("foo", 1)]),
        ("ref2.py", &[], &[("foo", 1)]),
        ("ref3.py", &[], &[("foo", 1)]),
        ("ref4.py", &[], &[("foo", 1)]),
        ("ref5.py", &[], &[("foo", 1)]),
        ("b.py", &[("foo", 1), ("bar", 10)], &[]),
        ("c.py", &[("baz", 1)], &[]),
    ]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    // "foo" in b.py should rank higher than "baz" in c.py (unreferenced)
    let foo_rank = ranked
        .iter()
        .find(|s| s.file == "b.py" && s.name == "foo")
        .map(|s| s.rank)
        .expect("foo in b.py should be in ranked symbols");
    let baz_rank = ranked
        .iter()
        .find(|s| s.file == "c.py" && s.name == "baz")
        .map(|s| s.rank)
        .expect("baz in c.py should be in ranked symbols");

    assert!(
        foo_rank > baz_rank,
        "foo (heavily referenced) should rank higher than baz (unreferenced): foo={foo_rank}, baz={baz_rank}"
    );
}

#[test]
fn test_symbol_ranking_sorted_descending() {
    let symbol_cache = make_cache(&[
        ("a.py", &[], &[("foo", 1), ("foo", 2), ("foo", 3)]),
        ("b.py", &[("foo", 1), ("bar", 5)], &[]),
    ]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    // Verify sorted descending by rank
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
fn test_symbol_ranking_all_definitions_included() {
    let symbol_cache = make_cache(&[
        ("a.py", &[("alpha", 1), ("beta", 5)], &[("gamma", 10)]),
        ("b.py", &[("delta", 1)], &[]),
    ]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    // All definition symbols should appear; references should not
    let names: Vec<&str> = ranked.iter().map(|s| s.name.as_str()).collect();
    assert!(
        names.contains(&"alpha"),
        "alpha (definition) should be in ranked symbols"
    );
    assert!(
        names.contains(&"beta"),
        "beta (definition) should be in ranked symbols"
    );
    assert!(
        names.contains(&"delta"),
        "delta (definition) should be in ranked symbols"
    );
    assert!(
        !names.contains(&"gamma"),
        "gamma (reference) should NOT be in ranked symbols"
    );
}

#[test]
fn test_symbol_level_budget_cuts_within_file() {
    // With symbol-level ranking, a tight budget should include only the top-ranked
    // symbol from a file rather than all-or-nothing at the file level.
    let symbol_cache = make_cache(&[
        // a.py references only "foo" from b.py — so "foo" in b.py has high rank
        ("a.py", &[], &[("foo", 1), ("foo", 2), ("foo", 3)]),
        // b.py has two symbols: "foo" (highly ranked) and "bar" (unreferenced)
        ("b.py", &[("foo", 1), ("bar", 50)], &[]),
    ]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    // Use a budget tight enough to include only a few symbols
    // The map should include "foo" before "bar" since foo has higher rank
    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &ranked,
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 10, // very tight
        format: MapFormat::Tree,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &std::collections::HashMap::new(),
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    // If anything is included, it should be the higher-ranked symbol
    if output.map.contains("b.py") && output.symbols_included < 2 {
        // Only one symbol from b.py — it should be "foo" (higher rank), not "bar"
        // We can't easily assert this without file_contents, but we can assert
        // that the map is non-empty and within budget
        let tokens = output.map.len().div_ceil(4);
        assert!(
            tokens <= 10,
            "map should fit within budget of 10 tokens, got {tokens}"
        );
    }
}

// ─── Leading ⋮ Tests ────────────────────────────────────

#[test]
fn test_tree_no_leading_gap_marker_when_line1_shown() {
    // If line 1 is a shown line, no leading ⋮ should appear before it.
    let content = "def foo():\n    pass\n";
    let symbol_cache = make_cache(&[("f.py", &[("foo", 1)], &[])]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    let mut file_contents = HashMap::new();
    file_contents.insert("f.py".to_string(), content.to_string());

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &ranked,
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Tree,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &file_contents,
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    // The first content line after "f.py:\n" should be "│def foo():" not "⋮"
    let lines: Vec<&str> = output.map.lines().collect();
    let header_pos = lines
        .iter()
        .position(|l| *l == "f.py:")
        .expect("file header should exist");
    let first_content = lines.get(header_pos + 1).copied().unwrap_or("");
    assert!(
        !first_content.starts_with('⋮'),
        "no leading ⋮ when line 1 is shown; got: {:?}",
        first_content
    );
    assert!(
        first_content.starts_with('│'),
        "first content line should start with │; got: {:?}",
        first_content
    );
}

#[test]
fn test_tree_leading_gap_marker_when_line1_not_shown() {
    // If line 1 is NOT shown (symbol is at line 3), a leading ⋮ should appear.
    let content = "# comment\n# comment\ndef foo():\n    pass\n";
    let symbol_cache = make_cache(&[("f.py", &[("foo", 3)], &[])]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    let mut file_contents = HashMap::new();
    file_contents.insert("f.py".to_string(), content.to_string());

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &ranked,
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Tree,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &file_contents,
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    let lines: Vec<&str> = output.map.lines().collect();
    let header_pos = lines
        .iter()
        .position(|l| *l == "f.py:")
        .expect("file header should exist");
    let first_content = lines.get(header_pos + 1).copied().unwrap_or("");
    assert!(
        first_content.starts_with('⋮'),
        "leading ⋮ expected when line 1 is not shown; got: {:?}",
        first_content
    );
}

// ─── Scope Expansion Tests ──────────────────────────────

#[test]
fn test_tree_scope_expansion_shows_enclosing_class() {
    // A method defined inside a class should show the class header above it.
    let content =
        "class Foo:\n    def bar(self):\n        pass\n    def baz(self):\n        pass\n";
    // Symbol: "bar" at line 2, "baz" at line 4
    let symbol_cache = make_cache(&[("foo.py", &[("bar", 2), ("baz", 4)], &[])]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    let mut file_contents = HashMap::new();
    file_contents.insert("foo.py".to_string(), content.to_string());

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &ranked,
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Tree,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &file_contents,
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    // The class header "class Foo:" should appear in the output
    assert!(
        output.map.contains("class Foo:"),
        "scope expansion should include enclosing class header; got:\n{}",
        output.map
    );
    // The method definitions should also appear
    assert!(
        output.map.contains("def bar(self):"),
        "bar definition should appear"
    );
    assert!(
        output.map.contains("def baz(self):"),
        "baz definition should appear"
    );
}

#[test]
fn test_tree_scope_expansion_gap_closing() {
    // Two shown lines separated by exactly one hidden line — that line should be included.
    // Symbols at lines 1 and 5 — line 2 is between them but not adjacent
    // Lines 1 and 5 are NOT separated by exactly one line, so no gap closing there.
    // But if we have symbols at lines 1 and 3 (separated by line 2), line 2 should be included.
    let symbol_cache = make_cache(&[("g.py", &[("foo", 1), ("bar", 3)], &[])]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    let content2 = "def foo():\n    x = 1\ndef bar():\n    pass\n";
    let mut file_contents = HashMap::new();
    file_contents.insert("g.py".to_string(), content2.to_string());

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &ranked,
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Tree,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &file_contents,
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    // Lines 1 and 3 are shown; line 2 is the single gap — should be included (no ⋮ between them)
    // The output should NOT have ⋮ between "def foo():" and "def bar():"
    let lines: Vec<&str> = output.map.lines().collect();
    let foo_pos = lines.iter().position(|l| l.contains("def foo():"));
    let bar_pos = lines.iter().position(|l| l.contains("def bar():"));
    if let (Some(fp), Some(bp)) = (foo_pos, bar_pos) {
        // There should be no ⋮ between foo and bar (gap closed)
        let between: Vec<&&str> = lines[fp + 1..bp].iter().collect();
        let has_gap_marker = between.iter().any(|l| l.contains('⋮'));
        assert!(
            !has_gap_marker,
            "single-line gap between foo and bar should be closed (no ⋮); got:\n{}",
            output.map
        );
    }
}

#[test]
fn test_tree_no_scope_expansion_without_file_contents() {
    // Without file_contents, the renderer falls back to symbol names — no crash.
    let symbol_cache = make_cache(&[("x.py", &[("alpha", 5), ("beta", 10)], &[])]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &ranked,
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Tree,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &HashMap::new(), // no contents
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    assert!(
        !output.map.is_empty(),
        "should produce output even without file contents"
    );
    assert!(output.map.contains("x.py"), "file name should appear");
}

// ─── Trailing ⋮ Tests ───────────────────────────────────

#[test]
fn test_tree_trailing_gap_marker_when_last_shown_not_last_line() {
    // File has 5 lines; only line 2 is a definition.
    // Lines 3-5 are hidden → trailing ⋮ should appear after │line2.
    let content = "# header\ndef foo():\n    pass\n\n# end\n";
    // "foo" is at line 2
    let symbol_cache = make_cache(&[("f.py", &[("foo", 2)], &[])]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    let mut file_contents = HashMap::new();
    file_contents.insert("f.py".to_string(), content.to_string());

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &ranked,
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Tree,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &file_contents,
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    let map = &output.map;
    // The map should contain a trailing ⋮ after the last shown line
    // because lines 3-5 are hidden.
    let lines: Vec<&str> = map.lines().collect();
    let header_pos = lines
        .iter()
        .position(|l| *l == "f.py:")
        .expect("file header");
    // Find the │ line for foo
    let foo_pos = lines[header_pos..]
        .iter()
        .position(|l| l.starts_with('│'))
        .map(|p| p + header_pos)
        .expect("should have a │ line for foo");
    let after_foo = lines.get(foo_pos + 1).copied().unwrap_or("");
    assert!(
        after_foo.starts_with('⋮'),
        "trailing ⋮ expected after last shown line when file has more lines; got: {:?}",
        after_foo
    );
}

#[test]
fn test_tree_no_trailing_gap_marker_when_last_shown_is_last_line() {
    // File has 2 lines; line 2 is the definition AND the last line.
    // No trailing ⋮ should appear.
    let content = "# header\ndef foo():\n";
    // "foo" is at line 2 (last line)
    let symbol_cache = make_cache(&[("f.py", &[("foo", 2)], &[])]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    let mut file_contents = HashMap::new();
    file_contents.insert("f.py".to_string(), content.to_string());

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &ranked,
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Tree,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &file_contents,
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    let map = &output.map;
    let lines: Vec<&str> = map.lines().collect();
    let header_pos = lines
        .iter()
        .position(|l| *l == "f.py:")
        .expect("file header");
    let foo_pos = lines[header_pos..]
        .iter()
        .position(|l| l.starts_with('│'))
        .map(|p| p + header_pos)
        .expect("should have a │ line for foo");
    let after_foo = lines.get(foo_pos + 1).copied().unwrap_or("");
    // After the last shown line (which is the last file line), next line should be
    // blank (file separator) not ⋮
    assert!(
        !after_foo.starts_with('⋮'),
        "no trailing ⋮ expected when last shown line is last file line; got: {:?}",
        after_foo
    );
}

// ─── Active files budget as-is ────────────────────────────────────

#[test]
fn test_active_files_budget_used_as_is() {
    // When active_files is non-empty, max_tokens is used as-is (no multiplier).
    // We use a budget of 1 token — too small for any symbol.
    // With active files, nothing should be included.
    let symbol_cache = make_cache(&[
        ("main.py", &[("main_func", 1)], &[]),
        ("utils.py", &[("helper", 1)], &[]),
    ]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        ranked_symbols: &ranked,
        rankings: &rankings,
        active_files: &["main.py".to_string()],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 1, // too small for any symbol
        format: MapFormat::Tree,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &HashMap::new(),
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };
    let output = generate_map(&req);
    // With active files, budget is 1 token (no multiplier) — nothing should fit
    let tokens = count_tokens(&output.map);
    assert!(
        tokens <= 1,
        "with active files, budget should be used as-is (1 token), got {tokens} tokens"
    );
}

// ─── Binary search finds maximum fitting prefix ───────────────────

#[test]
fn test_binary_search_finds_maximum_fitting_prefix() {
    // Build a workspace with many symbols. Use a budget that fits exactly N symbols.
    // Verify that the output includes the maximum number of symbols that fit.
    let symbol_cache = make_cache(&[(
        "a.py",
        &[("f1", 1), ("f2", 2), ("f3", 3), ("f4", 4), ("f5", 5)],
        &[],
    )]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    // First, find out how many tokens the full map uses
    let req_full = MapRequest {
        symbol_cache: &symbol_cache,
        ranked_symbols: &ranked,
        rankings: &rankings,
        active_files: &["a.py".to_string()], // active so no multiplier
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Tree,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &HashMap::new(),
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };
    let full_output = generate_map(&req_full);
    let full_tokens = count_tokens(&full_output.map);

    // Use a budget that is exactly the full token count — should include all symbols
    let req_exact = MapRequest {
        max_tokens: full_tokens as u32,
        ..req_full
    };
    let exact_output = generate_map(&req_exact);
    assert_eq!(
        exact_output.symbols_included, full_output.symbols_included,
        "binary search should find maximum fitting prefix: exact budget should include all symbols"
    );

    // Use a budget one less than full — should include strictly fewer symbols
    if full_tokens > 0 {
        let req_minus1 = MapRequest {
            max_tokens: (full_tokens as u32).saturating_sub(1),
            ..req_full
        };
        let minus1_output = generate_map(&req_minus1);
        assert!(
            minus1_output.symbols_included < full_output.symbols_included,
            "budget one less than full should include strictly fewer symbols (maximality proof): \
             got {} symbols with budget {}, same as full budget {}",
            minus1_output.symbols_included,
            full_tokens - 1,
            full_tokens
        );
    }
}

// ─── multiplier_when_no_active_files Tests ─────────────────

#[test]
fn test_no_active_files_budget_multiplier_applied() {
    // When no active files are provided, the token budget should be multiplied by
    // no_active_files_multiplier (default 8) to provide a broader overview.
    // We verify this by using a tight budget that would fit 0 symbols without the
    // multiplier but fits symbols with the multiplier.
    let symbol_cache = make_cache(&[
        ("main.py", &[("main_func", 1)], &[("helper", 5)]),
        ("utils.py", &[("helper", 1)], &[]),
    ]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    // Use a budget of 1 token (too small for any symbol without multiplier).
    // With multiplier=8, effective budget = 8 tokens, which should fit at least one symbol.
    let req_no_active = MapRequest {
        symbol_cache: &symbol_cache,
        ranked_symbols: &ranked,
        rankings: &rankings,
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 1,
        format: MapFormat::Tree,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &HashMap::new(),
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };
    let output_no_active = generate_map(&req_no_active);

    // With active files, budget is used as-is (1 token — too small for any symbol).
    let req_with_active = MapRequest {
        active_files: &["main.py".to_string()],
        ..req_no_active
    };
    let output_with_active = generate_map(&req_with_active);

    // No active files: multiplier applied, should include more symbols
    // With active files: no multiplier, tight budget, should include fewer
    assert!(
        output_no_active.symbols_included >= output_with_active.symbols_included,
        "no-active-files path should include at least as many symbols due to budget multiplier, \
         no_active={}, with_active={}",
        output_no_active.symbols_included,
        output_with_active.symbols_included
    );
}

// ─── Multi-level scope chain ────────────────────────────

#[test]
fn test_tree_multi_level_scope_chain_three_levels() {
    // A method nested 3 levels deep: module → class → inner class → method.
    // The output should include all three enclosing scope headers.
    let content = "class Outer:\n    class Inner:\n        def method(self):\n            pass\n";
    // "method" is at line 3
    let symbol_cache = make_cache(&[("deep.py", &[("method", 3)], &[])]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    let mut file_contents = HashMap::new();
    file_contents.insert("deep.py".to_string(), content.to_string());

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &ranked,
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Tree,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &file_contents,
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    assert!(
        output.map.contains("class Outer:"),
        "outermost class header should appear in 3-level scope chain; got:\n{}",
        output.map
    );
    assert!(
        output.map.contains("class Inner:"),
        "middle class header should appear in 3-level scope chain; got:\n{}",
        output.map
    );
    assert!(
        output.map.contains("def method(self):"),
        "method definition should appear; got:\n{}",
        output.map
    );
}

// ─── Adjacent blank line pulling ──────────────────────

#[test]
fn test_tree_adjacent_blank_line_after_shown_line_pulled_in() {
    // A shown non-blank line followed by a blank line — the blank line should be included.
    let content = "def foo():\n\n    pass\n";
    // "foo" at line 1; line 2 is blank and adjacent — should be pulled in
    let symbol_cache = make_cache(&[("b.py", &[("foo", 1)], &[])]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    let mut file_contents = HashMap::new();
    file_contents.insert("b.py".to_string(), content.to_string());

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &ranked,
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Tree,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &file_contents,
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    let lines: Vec<&str> = output.map.lines().collect();
    let header_pos = lines
        .iter()
        .position(|l| *l == "b.py:")
        .expect("file header");
    // After "│def foo():" there should be "│" (blank line shown) not "⋮"
    let foo_pos = lines[header_pos..]
        .iter()
        .position(|l| l.contains("def foo():"))
        .map(|p| p + header_pos)
        .expect("foo line should appear");
    let after_foo = lines.get(foo_pos + 1).copied().unwrap_or("");
    assert!(
        !after_foo.starts_with('⋮'),
        "blank line adjacent to shown non-blank line should be pulled in (no ⋮); got: {:?}\nfull map:\n{}",
        after_foo,
        output.map
    );
}

// ─── Multi-line scope header continuation ──────────────

#[test]
fn test_tree_multi_line_scope_header_continuation() {
    // A function with a multi-line signature — all continuation lines should be included.
    let content = "def long_function(\n    arg1,\n    arg2,\n):\n    body_line = 1\n    def inner():\n        pass\n";
    // "inner" is at line 6; its enclosing scope is "long_function" starting at line 1
    let symbol_cache = make_cache(&[("ml.py", &[("inner", 6)], &[])]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    let mut file_contents = HashMap::new();
    file_contents.insert("ml.py".to_string(), content.to_string());

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &ranked,
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Tree,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &file_contents,
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    // The opening line of the multi-line signature should appear
    assert!(
        output.map.contains("def long_function("),
        "multi-line scope header opening line should appear; got:\n{}",
        output.map
    );
}

// ─── Tree renderer correctness ─────────────────────────────────

#[test]
fn test_tree_multi_line_signature_continuation_lines() {
    // Symbol is on the last line of a multi-line signature; all signature lines should appear.
    let content = "def long_function(\n    arg1,\n    arg2):\n    pass\n";
    let symbol_cache = make_cache(&[("sig.py", &[("long_function", 3)], &[])]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    let mut file_contents = HashMap::new();
    file_contents.insert("sig.py".to_string(), content.to_string());

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &ranked,
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Tree,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &file_contents,
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    assert!(output.map.contains("def long_function("));
    assert!(output.map.contains("    arg1,"));
    assert!(output.map.contains("    arg2):"));
}

#[test]
fn test_tree_no_padding_lines_added() {
    // Only lines with symbols should appear (no padding lines 2-9).
    let content = "def foo():\nhidden_line_2\nhidden_line_3\nhidden_line_4\nhidden_line_5\nhidden_line_6\nhidden_line_7\nhidden_line_8\nhidden_line_9\ndef bar():\n";
    let symbol_cache = make_cache(&[("pad.py", &[("foo", 1), ("bar", 10)], &[])]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    let mut file_contents = HashMap::new();
    file_contents.insert("pad.py".to_string(), content.to_string());

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &ranked,
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Tree,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &file_contents,
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    assert!(output.map.contains("def foo():"));
    assert!(output.map.contains("def bar():"));
    for hidden in [
        "hidden_line_2",
        "hidden_line_3",
        "hidden_line_4",
        "hidden_line_5",
        "hidden_line_6",
        "hidden_line_7",
        "hidden_line_8",
        "hidden_line_9",
    ] {
        assert!(
            !output.map.contains(hidden),
            "hidden line should not appear in output: {hidden}\nmap:\n{}",
            output.map
        );
    }
}

#[test]
fn test_tree_ellipsis_between_two_shown_lines() {
    let content = "def foo():\nline2\nline3\nline4\ndef bar():\n";
    let symbol_cache = make_cache(&[("gap.py", &[("foo", 1), ("bar", 5)], &[])]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    let mut file_contents = HashMap::new();
    file_contents.insert("gap.py".to_string(), content.to_string());

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &ranked,
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Tree,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &file_contents,
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    let lines: Vec<&str> = output.map.lines().collect();
    let foo_pos = lines
        .iter()
        .position(|l| l.contains("def foo():"))
        .expect("foo line should appear");
    let bar_pos = lines
        .iter()
        .position(|l| l.contains("def bar():"))
        .expect("bar line should appear");
    assert!(bar_pos > foo_pos, "bar line should appear after foo line");
    let has_gap = lines[foo_pos + 1..bar_pos]
        .iter()
        .any(|l| l.starts_with('⋮'));
    assert!(
        has_gap,
        "ellipsis (⋮) should appear between non-adjacent shown lines; map:\n{}",
        output.map
    );
}

#[test]
fn test_tree_truncates_multibyte_unicode() {
    let content = "αβγδε\n";
    let symbol_cache = make_cache(&[("uni.py", &[("alpha", 1)], &[])]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    let mut file_contents = HashMap::new();
    file_contents.insert("uni.py".to_string(), content.to_string());

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &ranked,
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Tree,
        line_truncation: 3,
        workspace_files: &files,
        file_contents: &file_contents,
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    assert!(
        output.map.contains("│αβγ"),
        "unicode line should be truncated by chars"
    );
    assert!(
        !output.map.contains("αβγδε"),
        "full unicode line should be truncated in output; map:\n{}",
        output.map
    );
}

#[test]
fn test_tree_scope_signature_10_line_cap() {
    let mut content = String::new();
    content.push_str("def long_function(\n");
    for i in 1..=14 {
        content.push_str(&format!("    arg{},\n", i));
    }
    content.push_str("):\n    def inner():\n        pass\n");

    let symbol_cache = make_cache(&[("cap.py", &[("inner", 17)], &[])]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    let mut file_contents = HashMap::new();
    file_contents.insert("cap.py".to_string(), content);

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &ranked,
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Tree,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &file_contents,
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    assert!(
        output.map.contains("arg9"),
        "line 10 of signature should appear"
    );
    assert!(
        !output.map.contains("arg10"),
        "signature expansion should cap at 10 lines; map:\n{}",
        output.map
    );
}

// ─── JSON format field verification ────────────────────────────

#[test]
fn test_json_format_fields_and_reference_exclusion() {
    let content = "def foo():\n    pass\ndef bar():\n    pass\n";
    let symbol_cache = make_cache(&[("src.py", &[("foo", 1), ("bar", 3)], &[("ref_only", 5)])]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    let mut file_contents = HashMap::new();
    file_contents.insert("src.py".to_string(), content.to_string());

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &ranked,
        active_files: &["src.py".to_string()],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Json,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &file_contents,
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    let parsed: serde_json::Value =
        serde_json::from_str(&output.map).expect("JSON format should produce valid JSON");

    let files_arr = parsed["files"]
        .as_array()
        .expect("'files' should be an array");
    assert!(!files_arr.is_empty(), "files array should not be empty");

    let file_entry = &files_arr[0];
    assert!(
        file_entry.get("path").is_some(),
        "each file entry should have 'path'"
    );
    assert_eq!(file_entry["path"], "src.py");

    let symbols = file_entry["symbols"]
        .as_array()
        .expect("'symbols' should be an array");
    assert!(!symbols.is_empty(), "symbols array should not be empty");

    let sym = &symbols[0];
    assert!(sym.get("name").is_some(), "symbol should have 'name'");
    assert!(sym.get("line").is_some(), "symbol should have 'line'");
    assert!(sym.get("context").is_some(), "symbol should have 'context'");

    // References should not appear in JSON output
    let all_names: Vec<&str> = symbols.iter().filter_map(|s| s["name"].as_str()).collect();
    assert!(
        !all_names.contains(&"ref_only"),
        "reference-kind symbols should not appear in JSON output; got: {:?}",
        all_names
    );
}

#[test]
fn test_json_context_field_content() {
    let content = "# header\ndef foo():\n    pass\n";
    let symbol_cache = make_cache(&[("ctx.py", &[("foo", 2)], &[])]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    let mut file_contents = HashMap::new();
    file_contents.insert("ctx.py".to_string(), content.to_string());

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &ranked,
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Json,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &file_contents,
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    let parsed: serde_json::Value =
        serde_json::from_str(&output.map).expect("JSON format should produce valid JSON");
    let files_arr = parsed["files"]
        .as_array()
        .expect("'files' should be an array");
    let file_entry = files_arr
        .iter()
        .find(|entry| entry["path"] == "ctx.py")
        .expect("ctx.py should appear in JSON output");
    let symbols = file_entry["symbols"]
        .as_array()
        .expect("'symbols' should be an array");
    let sym = symbols
        .iter()
        .find(|s| s["name"] == "foo")
        .expect("foo symbol should appear in JSON output");
    let context = sym["context"].as_str().expect("context should be a string");
    assert!(
        context.contains("def foo():"),
        "context should include actual source line; got: {context:?}"
    );
}

#[test]
fn test_json_special_file_no_symbols() {
    let symbol_cache = make_cache(&[("main.py", &[("main", 1)], &[])]);
    let mut all_files: Vec<String> = symbol_cache.keys().cloned().collect();
    all_files.push("README.md".to_string());
    let graph = build_graph(&symbol_cache);
    let rankings = compute_rankings(&graph, &RankingContext::default(), &all_files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &ranked,
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Json,
        line_truncation: 100,
        workspace_files: &all_files,
        file_contents: &HashMap::new(),
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    let parsed: serde_json::Value =
        serde_json::from_str(&output.map).expect("JSON format should produce valid JSON");
    let files_arr = parsed["files"]
        .as_array()
        .expect("'files' should be an array");
    let readme = files_arr
        .iter()
        .find(|entry| entry["path"] == "README.md")
        .expect("README.md entry should exist");
    let symbols = readme["symbols"]
        .as_array()
        .expect("'symbols' should be an array");
    assert!(symbols.is_empty(), "README.md should have no symbols");
}

#[test]
fn test_json_empty_file_contents() {
    let symbol_cache = make_cache(&[("empty.py", &[("foo", 1)], &[])]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &ranked,
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Json,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &HashMap::new(),
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    let parsed: serde_json::Value =
        serde_json::from_str(&output.map).expect("JSON format should produce valid JSON");
    let files_arr = parsed["files"]
        .as_array()
        .expect("'files' should be an array");
    let file_entry = files_arr
        .iter()
        .find(|entry| entry["path"] == "empty.py")
        .expect("empty.py should appear in JSON output");
    let symbols = file_entry["symbols"]
        .as_array()
        .expect("'symbols' should be an array");
    assert!(
        !symbols.is_empty(),
        "symbols should still be present even without file contents"
    );
    let context = symbols[0]["context"]
        .as_str()
        .expect("context should be a string");
    assert_eq!(context, "foo", "context should fall back to symbol name");
}

// ─── Markdown format structure ─────────────────────────────────

#[test]
fn test_markdown_format_structure_and_reference_exclusion() {
    let content = "def foo():\n    pass\ndef bar():\n    pass\n";
    let symbol_cache = make_cache(&[("src.py", &[("foo", 1), ("bar", 3)], &[("ref_only", 5)])]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    let mut file_contents = HashMap::new();
    file_contents.insert("src.py".to_string(), content.to_string());

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &ranked,
        active_files: &["src.py".to_string()],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Markdown,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &file_contents,
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    let map = &output.map;

    // Must start with "# Repository Map"
    assert!(
        map.starts_with("# Repository Map"),
        "markdown should start with '# Repository Map'; got:\n{}",
        map
    );

    // Must have "## src.py" section header
    assert!(
        map.contains("## src.py"),
        "markdown should have '## src.py' section; got:\n{}",
        map
    );

    // Must have bold symbol name format: **`foo`** (line N)
    assert!(
        map.contains("**`foo`**"),
        "markdown should have bold symbol name **`foo`**; got:\n{}",
        map
    );
    assert!(
        map.contains("(line 1)"),
        "markdown should include line number; got:\n{}",
        map
    );

    // Must have fenced code block
    assert!(
        map.contains("```python"),
        "markdown should have fenced code block with language; got:\n{}",
        map
    );

    // References should not appear
    assert!(
        !map.contains("ref_only"),
        "reference-kind symbols should not appear in markdown output; got:\n{}",
        map
    );
}

#[test]
fn test_markdown_code_fence_content() {
    let content = "def foo():\n    pass\n";
    let symbol_cache = make_cache(&[("src.py", &[("foo", 1)], &[])]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    let mut file_contents = HashMap::new();
    file_contents.insert("src.py".to_string(), content.to_string());

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &ranked,
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Markdown,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &file_contents,
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    assert!(
        output.map.contains("```python\ndef foo():"),
        "markdown should include code fence with content; got:\n{}",
        output.map
    );
    assert!(
        output.map.contains("    pass"),
        "code fence should include full context"
    );
}

#[test]
fn test_markdown_special_file_no_symbols() {
    let symbol_cache: HashMap<String, CachedSymbols> = HashMap::new();
    let files = vec!["README.md".to_string()];
    let graph = build_graph(&symbol_cache);
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &ranked,
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Markdown,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &HashMap::new(),
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    assert!(
        output.map.contains("## README.md"),
        "README.md section should appear"
    );
}

/// A special file with no symbols should produce a section header but no code fences.
#[test]
fn test_markdown_special_file_no_symbols_no_code_fences() {
    let symbol_cache: HashMap<String, CachedSymbols> = HashMap::new();
    let files = vec!["README.md".to_string()];
    let graph = build_graph(&symbol_cache);
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &ranked,
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Markdown,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &HashMap::new(),
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    assert!(
        output.map.contains("## README.md"),
        "README.md section should appear"
    );
    assert!(
        !output.map.contains("```"),
        "no code fences should be emitted for a special file with no symbols; got:\n{}",
        output.map
    );
}

#[test]
fn test_markdown_language_identifier_in_fence() {
    let symbol_cache = make_cache(&[
        ("main.rs", &[("main", 1)], &[]),
        ("app.py", &[("app", 1)], &[]),
        ("index.ts", &[("index", 1)], &[]),
    ]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    let mut file_contents = HashMap::new();
    file_contents.insert("main.rs".to_string(), "fn main() {}\n".to_string());
    file_contents.insert("app.py".to_string(), "def app():\n    pass\n".to_string());
    file_contents.insert("index.ts".to_string(), "function index() {}\n".to_string());

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &ranked,
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Markdown,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &file_contents,
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    assert!(
        output.map.contains("```rust"),
        "rust fence should be used for .rs files"
    );
    assert!(
        output.map.contains("```python"),
        "python fence should be used for .py files"
    );
    assert!(
        output.map.contains("```typescript"),
        "typescript fence should be used for .ts files"
    );
}

// ─── Special file: .github/workflows/*.yml ───────────────────────

#[test]
fn test_github_workflows_yml_is_special() {
    let symbol_cache = make_cache(&[("src/main.py", &[("main", 1)], &[])]);
    let mut all_files: Vec<String> = symbol_cache.keys().cloned().collect();
    all_files.push(".github/workflows/ci.yml".to_string());

    let graph = build_graph(&symbol_cache);
    let rankings = compute_rankings(&graph, &RankingContext::default(), &all_files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &ranked,
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Tree,
        line_truncation: 100,
        workspace_files: &all_files,
        file_contents: &HashMap::new(),
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    assert!(
        output.map.contains(".github/workflows/ci.yml"),
        ".github/workflows/ci.yml should be treated as a special file and appear in map; got:\n{}",
        output.map
    );
}

// ─── Special file handling ───────────────────────────────────────

#[test]
fn test_special_file_tree_rendering_shape() {
    let symbol_cache: HashMap<String, CachedSymbols> = HashMap::new();
    let files = vec!["README.md".to_string()];
    let graph = build_graph(&symbol_cache);
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &ranked,
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Tree,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &HashMap::new(),
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    assert_eq!(
        output.map, "README.md\n\n",
        "special file should render as header-only"
    );
}

#[test]
fn test_special_files_ordering_follows_spec() {
    let workspace_files = vec![
        "Cargo.toml".to_string(),
        "README.md".to_string(),
        ".gitignore".to_string(),
    ];
    let special = collect_special_files(&workspace_files);
    assert_eq!(
        special,
        vec![
            ".gitignore".to_string(),
            "README.md".to_string(),
            "Cargo.toml".to_string(),
        ],
        "special files should follow SPECIAL_FILENAMES ordering"
    );
}

#[test]
fn test_multiple_github_workflow_files() {
    let workspace_files = vec![
        ".github/workflows/ci.yml".to_string(),
        ".github/workflows/release.yml".to_string(),
    ];
    let special = collect_special_files(&workspace_files);
    assert!(
        special.contains(&".github/workflows/ci.yml".to_string()),
        "ci.yml should be recognized as special"
    );
    assert!(
        special.contains(&".github/workflows/release.yml".to_string()),
        "release.yml should be recognized as special"
    );
    assert_eq!(special.len(), 2, "both workflow files should be included");
}

#[test]
fn test_special_filenames_list_contains_key_entries() {
    for path in [
        "README.md",
        "Cargo.toml",
        ".gitignore",
        "package.json",
        "Dockerfile",
        ".github/workflows/ci.yml",
    ] {
        assert!(
            is_special_file(path),
            "{path} should be recognized as a special file"
        );
    }
}

// ─── Special file path-suffix matching ───────────────────────────

#[test]
fn test_special_file_path_suffix_matching() {
    // Patterns containing '/' must match as path suffixes, not just filenames.
    // E.g. ".circleci/config.yml" should match "repo/.circleci/config.yml" but
    // NOT a bare "config.yml" at the root.
    assert!(
        is_special_file(".circleci/config.yml"),
        "exact path .circleci/config.yml should be special"
    );
    assert!(
        is_special_file("project/.circleci/config.yml"),
        "path ending with /.circleci/config.yml should be special"
    );
    assert!(
        is_special_file(".github/dependabot.yml"),
        "exact path .github/dependabot.yml should be special"
    );
    assert!(
        is_special_file("repo/.github/dependabot.yml"),
        "path ending with /.github/dependabot.yml should be special"
    );
    // A bare filename that happens to share the leaf name must NOT match.
    assert!(
        !is_special_file("config.yml"),
        "bare config.yml should NOT be special (only .circleci/config.yml is)"
    );
}

// ─── Special file dropped when budget too small ──────────────────

#[test]
fn test_special_file_dropped_when_budget_too_small() {
    // With a budget of 0 tokens, even special files should be dropped.
    let symbol_cache = make_cache(&[("src/main.py", &[("main", 1)], &[])]);
    let mut all_files: Vec<String> = symbol_cache.keys().cloned().collect();
    all_files.push("README.md".to_string());

    let graph = build_graph(&symbol_cache);
    let rankings = compute_rankings(&graph, &RankingContext::default(), &all_files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &ranked,
        active_files: &["src/main.py".to_string()], // active so no multiplier
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 0, // zero budget — nothing should fit
        format: MapFormat::Tree,
        line_truncation: 100,
        workspace_files: &all_files,
        file_contents: &HashMap::new(),
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    assert!(
        output.map.is_empty(),
        "with zero token budget, even special files should be dropped; got:\n{}",
        output.map
    );
}

// ─── Group 8: Missing output-format correctness tests ────────────────────────

/// JSON context window is 5 lines; verify exact window and EOF handling.
#[test]
fn test_json_context_window_five_lines_and_eof() {
    // File has 8 lines; symbol at line 1 → context should be lines 1-5 (5 lines).
    // Symbol at line 6 → context should be lines 6-8 (3 lines, EOF clamp).
    let content = "line1\nline2\nline3\nline4\nline5\nline6\nline7\nline8\n";
    let symbol_cache = make_cache(&[("ctx.py", &[("sym_at_1", 1), ("sym_at_6", 6)], &[])]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    let mut file_contents = HashMap::new();
    file_contents.insert("ctx.py".to_string(), content.to_string());

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &ranked,
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Json,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &file_contents,
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    let parsed: serde_json::Value = serde_json::from_str(&output.map).expect("valid JSON");
    let files_arr = parsed["files"].as_array().expect("files array");
    let file_entry = files_arr
        .iter()
        .find(|e| e["path"] == "ctx.py")
        .expect("ctx.py");
    let symbols = file_entry["symbols"].as_array().expect("symbols array");

    let sym1 = symbols
        .iter()
        .find(|s| s["name"] == "sym_at_1")
        .expect("sym_at_1");
    let ctx1 = sym1["context"].as_str().expect("context string");
    let lines1: Vec<&str> = ctx1.lines().collect();
    assert_eq!(
        lines1.len(),
        5,
        "context window should be exactly 5 lines from line 1; got: {ctx1:?}"
    );
    assert_eq!(lines1[0], "line1");
    assert_eq!(lines1[4], "line5");

    let sym6 = symbols
        .iter()
        .find(|s| s["name"] == "sym_at_6")
        .expect("sym_at_6");
    let ctx6 = sym6["context"].as_str().expect("context string");
    let lines6: Vec<&str> = ctx6.lines().collect();
    assert_eq!(
        lines6.len(),
        3,
        "context window at EOF should be clamped to 3 lines; got: {ctx6:?}"
    );
    assert_eq!(lines6[0], "line6");
    assert_eq!(lines6[2], "line8");
}

/// JSON output files appear in ranked order (highest rank first).
#[test]
fn test_json_output_files_in_ranked_order() {
    // b.py is heavily referenced → high rank; c.py is unreferenced → low rank.
    let symbol_cache = make_cache(&[
        (
            "a.py",
            &[],
            &[("foo", 1), ("foo", 2), ("foo", 3), ("foo", 4), ("foo", 5)],
        ),
        ("b.py", &[("foo", 1)], &[]),
        ("c.py", &[("bar", 1)], &[]),
    ]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &ranked,
        active_files: &["a.py".to_string()], // active so no multiplier
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Json,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &HashMap::new(),
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    let parsed: serde_json::Value = serde_json::from_str(&output.map).expect("valid JSON");
    let files_arr = parsed["files"].as_array().expect("files array");
    let paths: Vec<&str> = files_arr
        .iter()
        .filter_map(|e| e["path"].as_str())
        .collect();

    let b_pos = paths
        .iter()
        .position(|&p| p == "b.py")
        .expect("b.py in output");
    let c_pos = paths
        .iter()
        .position(|&p| p == "c.py")
        .expect("c.py in output");
    assert!(
        b_pos < c_pos,
        "b.py (heavily referenced, high rank) should appear before c.py (unreferenced) in JSON output; \
         got order: {paths:?}"
    );
}

/// Markdown output files appear in ranked order (highest rank first).
#[test]
fn test_markdown_output_files_in_ranked_order() {
    let symbol_cache = make_cache(&[
        (
            "a.py",
            &[],
            &[("foo", 1), ("foo", 2), ("foo", 3), ("foo", 4), ("foo", 5)],
        ),
        ("b.py", &[("foo", 1)], &[]),
        ("c.py", &[("bar", 1)], &[]),
    ]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &ranked,
        active_files: &["a.py".to_string()],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Markdown,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &HashMap::new(),
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    let b_pos = output
        .map
        .find("## b.py")
        .expect("b.py section in markdown");
    let c_pos = output
        .map
        .find("## c.py")
        .expect("c.py section in markdown");
    assert!(
        b_pos < c_pos,
        "b.py (heavily referenced, high rank) should appear before c.py (unreferenced) in markdown output"
    );
}

/// Markdown context window is 5 lines; verify exact window and EOF handling.
#[test]
fn test_markdown_context_window_five_lines_and_eof() {
    let content = "line1\nline2\nline3\nline4\nline5\nline6\nline7\nline8\n";
    let symbol_cache = make_cache(&[("ctx.py", &[("sym_at_1", 1), ("sym_at_6", 6)], &[])]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    let mut file_contents = HashMap::new();
    file_contents.insert("ctx.py".to_string(), content.to_string());

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &ranked,
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Markdown,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &file_contents,
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    let map = &output.map;

    // Find the code fence for sym_at_1 and verify it contains exactly 5 lines
    let sym1_pos = map.find("sym_at_1").expect("sym_at_1 in markdown");
    let fence_after_sym1 = map[sym1_pos..]
        .find("```")
        .expect("code fence after sym_at_1");
    let fence_content_start = sym1_pos + fence_after_sym1 + 3;
    // Skip the language identifier line (e.g. "python\n")
    let newline_after_fence = map[fence_content_start..]
        .find('\n')
        .expect("newline after fence open");
    let code_start = fence_content_start + newline_after_fence + 1;
    let fence_end = map[code_start..].find("```").expect("closing fence");
    let code_block = &map[code_start..code_start + fence_end];
    let code_lines: Vec<&str> = code_block.lines().collect();

    assert_eq!(
        code_lines.len(),
        5,
        "markdown context window should be exactly 5 lines for sym_at_1; got {} lines: {code_block:?}",
        code_lines.len()
    );
    assert_eq!(code_lines[0], "line1");
    assert_eq!(code_lines[4], "line5");
}

// ─── JSON line_truncation ──────────────────────────────────────

#[test]
fn test_json_line_truncation_applied() {
    // Each line is 20 chars; with line_truncation=10 each context line should be truncated.
    let long_line = "a".repeat(20);
    let content = format!("{long_line}\n{long_line}\n{long_line}\n");
    let symbol_cache = make_cache(&[("src.py", &[("foo", 1)], &[])]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    let mut file_contents = HashMap::new();
    file_contents.insert("src.py".to_string(), content);

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &ranked,
        active_files: &["src.py".to_string()],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Json,
        line_truncation: 10,
        workspace_files: &files,
        file_contents: &file_contents,
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    let parsed: serde_json::Value = serde_json::from_str(&output.map).expect("valid JSON");
    let context = parsed["files"][0]["symbols"][0]["context"]
        .as_str()
        .expect("context string");
    // Each line in context should be at most 10 chars
    for line in context.lines() {
        assert!(
            line.len() <= 10,
            "JSON context line should be truncated to 10 chars, got {} chars: {:?}",
            line.len(),
            line
        );
    }
}

// ─── Markdown fallback to symbol name when file contents unavailable ──

#[test]
fn test_markdown_fallback_to_symbol_name_when_no_file_contents() {
    let symbol_cache = make_cache(&[("src.py", &[("my_function", 1)], &[])]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &ranked,
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Markdown,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &HashMap::new(),
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    // The code fence should contain the symbol name as fallback content
    assert!(
        output.map.contains("my_function"),
        "markdown should fall back to symbol name in code fence when file contents unavailable; got:\n{}",
        output.map
    );
    // Should still have a code fence
    assert!(
        output.map.contains("```"),
        "markdown should still emit code fences even without file contents; got:\n{}",
        output.map
    );
}

// ─── Markdown language identifier fallback for extensionless file ──

#[test]
fn test_markdown_language_identifier_fallback_no_extension() {
    // A file with no extension (e.g. "Makefile") should use an empty string as the language
    // identifier, producing a plain ``` fence (no language tag).
    let symbol_cache = make_cache(&[("Makefile", &[("all", 1)], &[])]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    let mut file_contents = HashMap::new();
    file_contents.insert("Makefile".to_string(), "all:\n\techo done\n".to_string());

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &ranked,
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Markdown,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &file_contents,
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    // The fence should open with ``` followed immediately by a newline (no language tag),
    // since "Makefile" has no extension and ext_to_language("") returns "".
    assert!(
        output.map.contains("```\n"),
        "extensionless file should produce a plain ``` fence with no language tag; got:\n{}",
        output.map
    );
}

// ─── Group 7 NEEDS_TEST: no ⋮ when no shown lines ──────────────

/// Trailing ⋮ must NOT be emitted when there are no shown lines at
/// all for a file (e.g. the file has only reference-kind symbols, so LOI is empty).
#[test]
fn test_tree_no_trailing_dots_when_no_shown_lines() {
    // "refs_only.py" has only reference symbols — LOI is empty, no lines shown.
    // The renderer must not emit a stray ⋮ for this file.
    let content = "import os\nimport sys\n";
    let symbol_cache = make_cache(&[("refs_only.py", &[], &[("os", 1), ("sys", 2)])]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    let mut file_contents = HashMap::new();
    file_contents.insert("refs_only.py".to_string(), content.to_string());

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &ranked,
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Tree,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &file_contents,
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    // refs_only.py has no definition symbols, so it should not appear in the map at all
    // (generate_map only includes files with at least one ranked definition symbol).
    // If it does appear, it must not have a stray ⋮ with no │ lines.
    if output.map.contains("refs_only.py") {
        let lines: Vec<&str> = output.map.lines().collect();
        let file_pos = lines
            .iter()
            .position(|l| l.contains("refs_only.py"))
            .expect("refs_only.py header should exist");
        // Collect lines belonging to this file entry (until blank line or end)
        let file_section: Vec<&&str> = lines[file_pos + 1..]
            .iter()
            .take_while(|l| !l.is_empty())
            .collect();
        let has_pipe = file_section.iter().any(|l| l.starts_with('│'));
        let has_dots = file_section.iter().any(|l| **l == "⋮");
        assert!(
            !has_dots || has_pipe,
            "⋮ must not appear without any │ shown lines; got section:\n{}",
            output.map
        );
    }
}

// ─── Group 7 NEEDS_TEST: flat indentation (C/Java) ─────────────

/// Scope expansion should surface enclosing scope headers even for
/// C/Java-style code where all methods are at indent level 0 inside a class.
/// With indent-based heuristics, a method at indent 0 has no parent at lower
/// indent — the class header at indent 0 is not found.
#[test]
fn test_tree_scope_expansion_flat_indentation_c_style() {
    // C-style: class and method both at indent 0 (brace-based, not indent-based).
    // The method "do_work" is at line 4; the class "MyClass" opens at line 1.
    let content = "class MyClass {\npublic:\n    int x;\nvoid do_work() {\n    x = 1;\n}\n};\n";
    // Symbol: "do_work" at line 4
    let symbol_cache = make_cache(&[("myclass.cpp", &[("do_work", 4)], &[])]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    let mut file_contents = HashMap::new();
    file_contents.insert("myclass.cpp".to_string(), content.to_string());

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &ranked,
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Tree,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &file_contents,
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    // The class header "class MyClass {" should appear above "void do_work()"
    // This tests whether the heuristic can find a same-indent enclosing scope.
    // With indent-based heuristics this will fail (do_work is at indent 0,
    // class MyClass is also at indent 0 — no lower-indent parent exists).
    assert!(
        output.map.contains("class MyClass {"),
        "scope expansion should include enclosing class header for C-style flat indentation; got:\n{}",
        output.map
    );
}

// ─── Group 7 NEEDS_TEST: decorator lines ───────────────────────

/// Decorator lines immediately above a function/class definition
/// should be included as part of the scope header context.
#[test]
fn test_tree_scope_expansion_decorator_above_function() {
    // Python decorator: "@property" at line 1, "def foo" at line 2.
    // The decorator is part of the function's signature context.
    let content = "@property\ndef foo(self):\n    return self._x\n";
    // Symbol: "foo" at line 2
    let symbol_cache = make_cache(&[("decorated.py", &[("foo", 2)], &[])]);
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    let mut file_contents = HashMap::new();
    file_contents.insert("decorated.py".to_string(), content.to_string());

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &ranked,
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Tree,
        line_truncation: 100,
        workspace_files: &files,
        file_contents: &file_contents,
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    // The decorator "@property" should appear above "def foo(self):"
    assert!(
        output.map.contains("@property"),
        "decorator line above function definition should be included in scope context; got:\n{}",
        output.map
    );
}

// ─── Symbol Reservation Tests ─────────────────────────────────────────────────

fn ranked_sym(file: &str, name: &str, line: u32, rank: f64) -> RankedSymbol {
    RankedSymbol {
        file: file.to_string(),
        name: name.to_string(),
        line,
        kind: SymbolKind::Definition,
        rank,
    }
}

/// Eight high-ranked symbols in `big.py`; with an 80-token budget these fill the map
/// and push anything ranked below them out of the budget.
fn crowding_symbols() -> Vec<RankedSymbol> {
    (0..20)
        .map(|i| {
            ranked_sym(
                "big.py",
                &format!("big_function_with_long_name_{i:02}"),
                i + 1,
                1.0 - f64::from(i) * 0.01,
            )
        })
        .collect()
}

/// Build and run a map from handcrafted ranked symbols (no symbol cache needed).
fn map_with(
    ranked: &[RankedSymbol],
    workspace: &[&str],
    active: &[&str],
    mentioned: &[&str],
    max_tokens: u32,
    reserved: u32,
) -> OutputMap {
    let symbol_cache: HashMap<String, CachedSymbols> = HashMap::new();
    let rankings: CachedRankings = compute_rankings(
        &build_graph(&symbol_cache),
        &RankingContext::default(),
        &[],
    );
    let workspace: Vec<String> = workspace.iter().map(|s| s.to_string()).collect();
    let active: Vec<String> = active.iter().map(|s| s.to_string()).collect();
    let mentioned: Vec<String> = mentioned.iter().map(|s| s.to_string()).collect();

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: ranked,
        active_files: &active,
        mentioned_files: &[],
        mentioned_identifiers: &mentioned,
        max_tokens,
        format: MapFormat::Tree,
        line_truncation: 100,
        workspace_files: &workspace,
        file_contents: &HashMap::new(),
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: reserved,
    };
    generate_map(&req)
}

fn included_names(output: &OutputMap, file: &str) -> Vec<String> {
    output
        .included_symbols_per_file
        .get(file)
        .map(|v| v.iter().map(|(name, _, _)| name.clone()).collect())
        .unwrap_or_default()
}

#[test]
fn test_active_file_symbols_survive_tight_budget_via_reservation() {
    // Mirrors the real gap: active file hot.py has symbols that all rank below every
    // symbol in big.py, so a tight budget normally cuts all of hot.py out of the map.
    let mut ranked = crowding_symbols();
    ranked.push(ranked_sym("hot.py", "hot_alpha", 1, 0.001));
    ranked.push(ranked_sym("hot.py", "hot_beta", 2, 0.0005));
    let workspace = ["big.py", "hot.py"];

    let baseline = map_with(&ranked, &workspace, &["hot.py"], &[], 80, 0);
    assert!(
        !baseline.included_symbols_per_file.contains_key("hot.py"),
        "precondition: without reservation the tight budget must exclude hot.py entirely"
    );

    let reserved = map_with(&ranked, &workspace, &["hot.py"], &[], 80, 2);
    assert_eq!(
        included_names(&reserved, "hot.py"),
        vec!["hot_alpha".to_string(), "hot_beta".to_string()],
        "active file's top symbols must be reserved ahead of the rank cutoff"
    );
    assert!(
        !included_names(&reserved, "big.py").is_empty(),
        "remaining budget should still be spent on the general ranking"
    );
}

#[test]
fn test_active_files_reservation_round_robin_interleaves() {
    // a.py outranks b.py overall, so a plain rank-order cutoff would take all of a.py first.
    let ranked = vec![
        ranked_sym("a.py", "a_one", 1, 0.9),
        ranked_sym("a.py", "a_two", 2, 0.8),
        ranked_sym("a.py", "a_three", 3, 0.7),
        ranked_sym("b.py", "b_one", 1, 0.3),
        ranked_sym("b.py", "b_two", 2, 0.2),
        ranked_sym("b.py", "b_three", 3, 0.1),
    ];
    let workspace = ["a.py", "b.py"];
    let active = ["a.py", "b.py"];

    // Smallest budget that fits exactly two symbols: round-robin must give one to each file.
    let two = (0..=2000)
        .map(|b| map_with(&ranked, &workspace, &active, &[], b, 3))
        .find(|o| o.symbols_included >= 2)
        .expect("some budget should fit two symbols");
    assert_eq!(two.symbols_included, 2);
    assert_eq!(included_names(&two, "a.py"), vec!["a_one".to_string()]);
    assert_eq!(included_names(&two, "b.py"), vec!["b_one".to_string()]);

    // Smallest budget that fits four symbols: two from each file, interleaved.
    let four = (0..=2000)
        .map(|b| map_with(&ranked, &workspace, &active, &[], b, 3))
        .find(|o| o.symbols_included >= 4)
        .expect("some budget should fit four symbols");
    assert_eq!(four.symbols_included, 4);
    assert_eq!(
        included_names(&four, "a.py"),
        vec!["a_one".to_string(), "a_two".to_string()]
    );
    assert_eq!(
        included_names(&four, "b.py"),
        vec!["b_one".to_string(), "b_two".to_string()]
    );
}

#[test]
fn test_mentioned_identifier_overlapping_reserved_symbol_not_duplicated() {
    // shared_name is reserved via the active-file round-robin (a.py, cap 2) and is also
    // an exact mentioned identifier. It must appear exactly once.
    let ranked = vec![
        ranked_sym("a.py", "a_top", 1, 0.9),
        ranked_sym("a.py", "shared_name", 2, 0.5),
        ranked_sym("a.py", "a_low", 3, 0.1),
        ranked_sym("c.py", "c_top", 1, 0.8),
    ];
    let out = map_with(
        &ranked,
        &["a.py", "c.py"],
        &["a.py"],
        &["shared_name"],
        100_000,
        2,
    );

    assert_eq!(
        out.symbols_included, 4,
        "each ranked symbol should be listed exactly once"
    );
    let a_names = included_names(&out, "a.py");
    assert_eq!(
        a_names.iter().filter(|n| *n == "shared_name").count(),
        1,
        "shared_name must not be duplicated: {a_names:?}"
    );
    assert_eq!(a_names.len(), 3);
}

#[test]
fn test_active_file_without_definitions_gets_header_placeholder() {
    // stub.py is active and exists in the workspace, but has no symbols at all.
    let ranked = vec![ranked_sym("main.py", "main_fn", 1, 0.5)];
    let workspace = ["main.py", "stub.py"];

    // With a budget that fits only one entry, the front-tier placeholder wins over the symbol.
    let first = (0..=2000)
        .map(|b| map_with(&ranked, &workspace, &["stub.py"], &[], b, 4))
        .find(|o| !o.map.is_empty())
        .expect("some budget should fit one entry");
    assert_eq!(first.included_file_paths, vec!["stub.py".to_string()]);
    assert_eq!(first.symbols_included, 0);

    // Placeholder is still emitted when symbol reservation is disabled.
    let disabled = map_with(&ranked, &workspace, &["stub.py"], &[], 100_000, 0);
    assert_eq!(
        disabled
            .included_file_paths
            .iter()
            .filter(|f| *f == "stub.py")
            .count(),
        1,
        "stub.py should appear exactly once"
    );
}

#[test]
fn test_special_file_with_symbols_gets_top_symbols_reserved() {
    // setup.py is a special file with ranked symbols that rank below big.py's symbols.
    // Before reservation it had no inclusion guarantee at all.
    let mut ranked = crowding_symbols();
    ranked.push(ranked_sym("setup.py", "setup_alpha", 1, 0.001));
    ranked.push(ranked_sym("setup.py", "setup_beta", 2, 0.0005));
    let workspace = ["big.py", "setup.py"];
    // No active files: the budget is multiplied by 8, so 10 tokens is an effective 80.

    let baseline = map_with(&ranked, &workspace, &[], &[], 10, 0);
    assert!(
        !baseline.included_symbols_per_file.contains_key("setup.py"),
        "precondition: without reservation the tight budget must exclude setup.py"
    );

    let reserved = map_with(&ranked, &workspace, &[], &[], 10, 2);
    assert_eq!(
        included_names(&reserved, "setup.py"),
        vec!["setup_alpha".to_string(), "setup_beta".to_string()],
    );
}

#[test]
fn test_mentioned_identifier_exact_match_reserved() {
    // parse_config lives in a non-active, non-special file ranked below big.py.
    let mut ranked = crowding_symbols();
    ranked.push(ranked_sym("utils.py", "parse_config", 1, 0.001));
    ranked.push(ranked_sym("utils.py", "unrelated_helper", 2, 0.0005));
    let workspace = ["big.py", "utils.py"];
    // No active files: the budget is multiplied by 8, so 10 tokens is an effective 80.

    let baseline = map_with(&ranked, &workspace, &[], &["parse_config"], 10, 0);
    assert!(
        !baseline.included_symbols_per_file.contains_key("utils.py"),
        "precondition: reservation disabled means the tight budget excludes utils.py"
    );

    let reserved = map_with(&ranked, &workspace, &[], &["parse_config"], 10, 2);
    assert_eq!(
        included_names(&reserved, "utils.py"),
        vec!["parse_config".to_string()],
        "only the exactly-mentioned symbol should be reserved"
    );

    // Substring matches do not count as mentions.
    let substring = map_with(&ranked, &workspace, &[], &["parse"], 10, 2);
    assert!(
        !substring.included_symbols_per_file.contains_key("utils.py"),
        "partial name 'parse' must not reserve parse_config"
    );
}
