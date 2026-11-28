/// Service-level tests for query symbols.
use gazetteer_core::service::{
    IndexOptions, IndexRepositoryRequest, QuerySymbolsRequest, SymbolQuery,
    service_index_repository, service_query_symbols,
};
use std::path::PathBuf;
use tempfile::TempDir;

// ─── Helpers ──────────────────────────────────────────────────────────────────

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
}

const PY_FIXTURES: &[&str] = &[
    "main.py",
    "utils.py",
    "helpers.py",
    "_internal.py",
    "models.py",
    "models_a.py",
    "models_b.py",
    "models_c.py",
    "models_d.py",
    "models_e.py",
];

fn make_fixtures_workspace() -> TempDir {
    let tmp = TempDir::new().unwrap();
    for fixture in PY_FIXTURES {
        let src = fixtures_dir().join(fixture);
        let dst = tmp.path().join(fixture);
        std::fs::copy(&src, &dst).unwrap();
    }
    tmp
}

fn workspace_path(tmp: &TempDir) -> String {
    tmp.path().to_string_lossy().to_string()
}

fn setup_indexed_workspace() -> TempDir {
    let tmp = make_fixtures_workspace();
    let req = IndexRepositoryRequest {
        workspace_path: workspace_path(&tmp),
        options: IndexOptions::default(),
    };
    service_index_repository(req).expect("index should succeed");
    tmp
}

fn query_symbols(tmp: &TempDir, query: SymbolQuery) -> Vec<gazetteer_core::service::SymbolResult> {
    let req = QuerySymbolsRequest {
        workspace_path: workspace_path(tmp),
        query,
    };
    service_query_symbols(req)
        .expect("query should succeed")
        .results
}

// ─── Tests ────────────────────────────────────────────────────────────────────

#[cfg(feature = "lang-python")]
#[test]
fn test_query_symbols_by_kind_reference() {
    let tmp = setup_indexed_workspace();
    let results = query_symbols(
        &tmp,
        SymbolQuery {
            symbol_name: None,
            kind: Some("reference".to_string()),
            file_pattern: None,
        },
    );

    assert!(!results.is_empty(), "expected reference results");
    assert!(
        results.iter().all(|r| r.kind == "reference"),
        "all results should be references"
    );
}

#[cfg(feature = "lang-python")]
#[test]
fn test_query_symbols_empty_filters_returns_all() {
    let tmp = setup_indexed_workspace();
    let results = query_symbols(
        &tmp,
        SymbolQuery {
            symbol_name: None,
            kind: None,
            file_pattern: None,
        },
    );

    assert!(!results.is_empty(), "expected non-empty results");
}

#[cfg(feature = "lang-python")]
#[test]
fn test_query_symbols_combined_filters() {
    let tmp = setup_indexed_workspace();
    let results = query_symbols(
        &tmp,
        SymbolQuery {
            symbol_name: Some("calculate_score".to_string()),
            kind: Some("reference".to_string()),
            file_pattern: None,
        },
    );

    assert!(!results.is_empty(), "expected results for combined filters");
    assert!(
        results
            .iter()
            .all(|r| r.kind == "reference" && r.name.contains("calculate_score")),
        "all results should match name substring and kind"
    );
}

#[cfg(feature = "lang-python")]
#[test]
fn test_query_symbols_line_field_is_correct() {
    let tmp = setup_indexed_workspace();
    let results = query_symbols(
        &tmp,
        SymbolQuery {
            symbol_name: Some("calculate_score".to_string()),
            kind: Some("definition".to_string()),
            file_pattern: Some("utils.py".to_string()),
        },
    );

    assert!(!results.is_empty(), "expected calculate_score definition");
    for result in results {
        assert!(result.line > 0, "line should be > 0");
        assert_eq!(
            result.line, 4,
            "calculate_score should be at line 4, got {}",
            result.line
        );
    }
}

#[cfg(feature = "lang-python")]
#[test]
fn test_query_symbols_context_bounded_to_5_lines() {
    let tmp = setup_indexed_workspace();
    let results = query_symbols(
        &tmp,
        SymbolQuery {
            symbol_name: None,
            kind: None,
            file_pattern: None,
        },
    );

    assert!(!results.is_empty(), "expected non-empty results");
    for result in results {
        assert!(
            result.context.lines().count() <= 5,
            "context should be bounded to 5 lines"
        );
    }
}

#[cfg(feature = "lang-python")]
#[test]
fn test_query_symbols_symbol_name_substring_match() {
    let tmp = setup_indexed_workspace();
    let results = query_symbols(
        &tmp,
        SymbolQuery {
            symbol_name: Some("cal".to_string()),
            kind: None,
            file_pattern: None,
        },
    );

    assert!(!results.is_empty(), "expected substring match for 'cal'");
}

#[test]
fn test_query_symbols_invalid_glob_falls_back_gracefully() {
    // An invalid/malformed glob pattern should not return an error or panic;
    // it should fall back to substring matching and return some results or empty.
    let tmp = setup_indexed_workspace();
    let req = QuerySymbolsRequest {
        workspace_path: workspace_path(&tmp),
        query: SymbolQuery {
            symbol_name: None,
            kind: None,
            // A pattern with unbalanced brackets is malformed for strict glob parsers
            file_pattern: Some("[invalid".to_string()),
        },
    };
    // Must not panic or return an Err — graceful fallback is required
    let result = service_query_symbols(req);
    assert!(
        result.is_ok(),
        "invalid glob pattern should not return an error"
    );
}

#[cfg(feature = "lang-python")]
#[test]
fn test_query_symbols_context_exact_line_count() {
    // When the file has >= 5 lines after the symbol, context should be exactly 5 lines.
    // When the file has fewer lines remaining, context should be capped at what's available.
    let tmp = setup_indexed_workspace();

    // utils.py has 33 lines; calculate_score is at line 4 — plenty of lines after it.
    let results = query_symbols(
        &tmp,
        SymbolQuery {
            symbol_name: Some("calculate_score".to_string()),
            kind: Some("definition".to_string()),
            file_pattern: Some("utils.py".to_string()),
        },
    );
    assert!(!results.is_empty(), "expected calculate_score definition");
    for result in &results {
        let line_count = result.context.lines().count();
        assert_eq!(
            line_count, 5,
            "context should be exactly 5 lines when file has enough lines, got {}",
            line_count
        );
    }

    // For a symbol near the end of a short file, context should be fewer than 5 lines.
    // helpers.py — check its last symbol
    let all_results = query_symbols(
        &tmp,
        SymbolQuery {
            symbol_name: None,
            kind: None,
            file_pattern: Some("helpers.py".to_string()),
        },
    );
    assert!(!all_results.is_empty(), "expected results from helpers.py");
    // Find the result with the highest line number (closest to EOF)
    let last = all_results.iter().max_by_key(|r| r.line).unwrap();
    let line_count = last.context.lines().count();
    assert!(
        (1..=5).contains(&line_count),
        "context near EOF should be between 1 and 5 lines, got {}",
        line_count
    );
}

// ─── All three filters simultaneously ────────────────────────────────────────

/// Combining all three filters (symbol_name + kind + file_pattern) must
/// return only results that satisfy all three constraints simultaneously.
#[cfg(feature = "lang-python")]
#[test]
fn test_query_all_three_filters_combined() {
    let tmp = setup_indexed_workspace();

    // "main" is defined in main.py; filter by name + kind=definition + file_pattern=main.py
    let results = query_symbols(
        &tmp,
        SymbolQuery {
            symbol_name: Some("main".to_string()),
            kind: Some("definition".to_string()),
            file_pattern: Some("main.py".to_string()),
        },
    );

    assert!(
        !results.is_empty(),
        "should find 'main' definition in main.py"
    );
    for r in &results {
        assert!(
            r.name.contains("main"),
            "symbol name should contain 'main', got '{}'",
            r.name
        );
        assert_eq!(r.kind, "definition", "kind should be 'definition'");
        assert!(
            r.file.contains("main.py"),
            "file should be main.py, got '{}'",
            r.file
        );
    }

    // Filtering for a name that exists in main.py but with kind=reference should
    // return no definitions.
    let def_results = query_symbols(
        &tmp,
        SymbolQuery {
            symbol_name: Some("calculate_score".to_string()),
            kind: Some("definition".to_string()),
            file_pattern: Some("main.py".to_string()),
        },
    );
    // calculate_score is referenced in main.py but defined in utils.py — no definition in main.py
    assert!(
        def_results.is_empty(),
        "calculate_score should not be a definition in main.py, got: {def_results:?}"
    );
}

// ─── line field correctness ───────────────────────────────────────────────────

/// The `line` field in SymbolResult must match the actual line number
/// where the symbol is defined in the source file.
#[cfg(feature = "lang-python")]
#[test]
fn test_query_line_field_is_correct() {
    let tmp = setup_indexed_workspace();

    // `main` is defined at line 8 in main.py (1-indexed).
    let results = query_symbols(
        &tmp,
        SymbolQuery {
            symbol_name: Some("main".to_string()),
            kind: Some("definition".to_string()),
            file_pattern: Some("main.py".to_string()),
        },
    );

    let main_result = results
        .iter()
        .find(|r| r.name == "main" && r.file.contains("main.py"));
    assert!(
        main_result.is_some(),
        "should find 'main' definition in main.py"
    );
    let r = main_result.unwrap();
    assert_eq!(
        r.line, 8,
        "main() is defined at line 8 in main.py, got line {}",
        r.line
    );
}

// ─── Un-indexed workspace returns empty results ───────────────────────────────

/// Querying an un-indexed workspace must return empty results, not an error.
#[test]
fn test_query_unindexed_workspace_returns_empty() {
    // Create a workspace with Python files but do NOT index it.
    let tmp = make_fixtures_workspace();

    let results = query_symbols(
        &tmp,
        SymbolQuery {
            symbol_name: None,
            kind: None,
            file_pattern: None,
        },
    );

    assert!(
        results.is_empty(),
        "un-indexed workspace should return empty results, got {} results",
        results.len()
    );
}

// ─── kind: "reference" filter ────────────────────────────────────────────────

/// Filtering by `kind: "reference"` must return only reference symbols,
/// not definitions.
#[cfg(feature = "lang-python")]
#[test]
fn test_query_kind_reference_filter() {
    let tmp = setup_indexed_workspace();

    let results = query_symbols(
        &tmp,
        SymbolQuery {
            symbol_name: None,
            kind: Some("reference".to_string()),
            file_pattern: Some("main.py".to_string()),
        },
    );

    assert!(!results.is_empty(), "main.py should have reference symbols");
    for r in &results {
        assert_eq!(
            r.kind, "reference",
            "all results should have kind 'reference', got '{}' for symbol '{}'",
            r.kind, r.name
        );
    }

    // Verify that known references from main.py are present.
    let names: Vec<&str> = results.iter().map(|r| r.name.as_str()).collect();
    assert!(
        names.contains(&"calculate_score")
            || names.contains(&"validate_input")
            || names.contains(&"format_output"),
        "expected known references from main.py, got: {names:?}"
    );
}
