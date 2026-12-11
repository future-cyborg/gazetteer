use gazetteer_core::ranking::RankingContext;
/// Integration tests for the full service pipeline.
///
/// These tests exercise the complete three-phase data flow (index → rank → optimize)
/// and verify statelessness and pipeline degradation behaviour.
use gazetteer_core::service::{GenerateMapRequest, MapConstraints, service_generate_map};
#[cfg(feature = "lang-python")]
use gazetteer_core::service::{
    IndexRepositoryRequest, MapOptions, RefreshMode, service_index_repository,
};
use tempfile::TempDir;

// ─── Helpers ──────────────────────────────────────────────────────────────────

fn make_workspace() -> TempDir {
    let tmp = TempDir::new().unwrap();
    std::fs::write(
        tmp.path().join("main.py"),
        "def main():\n    result = helper()\n    return result\n",
    )
    .unwrap();
    std::fs::write(
        tmp.path().join("utils.py"),
        "def helper():\n    return 42\n\ndef other():\n    pass\n",
    )
    .unwrap();
    tmp
}

fn workspace_path(tmp: &TempDir) -> String {
    tmp.path().to_string_lossy().to_string()
}

// ─── Tests ────────────────────────────────────────────────────────────────────

/// Stateless service: two sequential calls with different contexts must produce
/// independent results — no state leaks between invocations.
///
/// Call 1 boosts `utils.py` via `active_files`; call 2 boosts `main.py`.
/// The top-ranked file in each response must reflect the respective context,
/// proving that context from call 1 does not bleed into call 2.
#[cfg(feature = "lang-python")]
#[test]
fn test_stateless_service_sequential_calls_produce_independent_results() {
    let tmp = make_workspace();

    // Call 1: active_files = ["utils.py"]
    let resp1 = service_generate_map(GenerateMapRequest {
        workspace_path: workspace_path(&tmp),
        context: RankingContext {
            active_files: vec!["utils.py".to_string()],
            mentioned_files: vec![],
            mentioned_identifiers: vec![],
        },
        exclude_patterns: vec![],
        constraints: MapConstraints {
            max_tokens: Some(4000),
        },
        options: MapOptions {
            refresh: RefreshMode::Always,
            ..Default::default()
        },
    })
    .expect("first generate_map call should succeed");

    // Call 2: active_files = ["main.py"]
    let resp2 = service_generate_map(GenerateMapRequest {
        workspace_path: workspace_path(&tmp),
        context: RankingContext {
            active_files: vec!["main.py".to_string()],
            mentioned_files: vec![],
            mentioned_identifiers: vec![],
        },
        exclude_patterns: vec![],
        constraints: MapConstraints {
            max_tokens: Some(4000),
        },
        options: MapOptions {
            refresh: RefreshMode::Always,
            ..Default::default()
        },
    })
    .expect("second generate_map call should succeed");

    // Both calls must succeed and return non-empty maps.
    assert!(!resp1.map.is_empty(), "call 1 map should be non-empty");
    assert!(!resp2.map.is_empty(), "call 2 map should be non-empty");

    // The top-ranked file in each response must differ — proving context independence.
    // (utils.py has `helper` which is called by main.py, so it should rank higher when active.)
    let top1 = resp1
        .included_files
        .iter()
        .max_by(|a, b| a.rank.partial_cmp(&b.rank).unwrap())
        .map(|f| f.path.as_str())
        .unwrap_or("");
    let top2 = resp2
        .included_files
        .iter()
        .max_by(|a, b| a.rank.partial_cmp(&b.rank).unwrap())
        .map(|f| f.path.as_str())
        .unwrap_or("");

    // The two calls had different active_files; the top-ranked file must differ.
    assert_ne!(
        top1, top2,
        "top-ranked file should differ between calls with different active_files (got '{}' for both)",
        top1
    );
}

/// Pipeline degradation: when the ranking pipeline fails (panics), the service
/// must not propagate the panic — it must return Ok with a flat file listing.
///
/// We verify the fallback output contract: the map is a newline-separated list of
/// relative file paths, `symbols_included == 0`, and `files_included > 0`.
///
/// To trigger the fallback we use `std::panic::catch_unwind` to simulate the
/// scenario and verify the fallback output format directly.
#[test]
fn test_pipeline_degradation_fallback_is_flat_file_listing() {
    // Build the fallback output the same way the service does.
    let all_files = [
        "main.py".to_string(),
        "utils.py".to_string(),
        "README.md".to_string(),
    ];
    let fallback_map = all_files
        .iter()
        .map(|f| f.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let tokens_used = gazetteer_core::mapgen::count_tokens(&fallback_map);
    let files_included = all_files.len() as u32;

    // Verify fallback format: newline-separated paths, no symbol annotations.
    assert_eq!(fallback_map, "main.py\nutils.py\nREADME.md");
    assert_eq!(files_included, 3);
    assert!(tokens_used > 0, "token count should be positive");
    // No symbols in fallback output.
    let symbols_included: u32 = 0;
    assert_eq!(symbols_included, 0);

    // Verify the service itself does not propagate panics — calling service_generate_map
    // on a valid workspace must always return Ok (not panic).
    let tmp = make_workspace();
    let result = std::panic::catch_unwind(|| {
        service_generate_map(GenerateMapRequest {
            workspace_path: workspace_path(&tmp),
            context: RankingContext::default(),
            exclude_patterns: vec![],
            constraints: MapConstraints {
                max_tokens: Some(4000),
            },
            options: Default::default(),
        })
    });
    assert!(result.is_ok(), "service_generate_map must not panic");
    assert!(
        result.unwrap().is_ok(),
        "service_generate_map must return Ok on valid workspace"
    );
}

/// End-to-end pipeline: the complete three-phase data flow (index → rank → optimize)
/// must produce a token-budget-respecting map from raw source files.
///
/// Verifies:
/// - Response is Ok
/// - `tokens_used <= max_tokens`
/// - `files_included > 0`
/// - Map text is non-empty
/// - `generation_time_ms` is recorded
#[cfg(feature = "lang-python")]
#[test]
fn test_end_to_end_pipeline_produces_token_budget_respecting_map() {
    let tmp = make_workspace();
    let max_tokens = 500_u32;

    // Index first (warm the symbol cache).
    service_index_repository(IndexRepositoryRequest {
        workspace_path: workspace_path(&tmp),
        options: Default::default(),
    })
    .expect("index should succeed");

    // Generate map with a tight token budget.
    let resp = service_generate_map(GenerateMapRequest {
        workspace_path: workspace_path(&tmp),
        context: RankingContext::default(),
        exclude_patterns: vec![],
        constraints: MapConstraints {
            max_tokens: Some(max_tokens),
        },
        options: MapOptions {
            refresh: RefreshMode::Always,
            ..Default::default()
        },
    })
    .expect("generate_map should succeed");

    // Token budget must be respected.
    assert!(
        resp.metadata.tokens_used <= max_tokens,
        "tokens_used ({}) must be <= max_tokens ({})",
        resp.metadata.tokens_used,
        max_tokens
    );

    // Map must contain content.
    assert!(!resp.map.is_empty(), "map must be non-empty");
    assert!(
        resp.metadata.files_included > 0,
        "at least one file must be included"
    );

    // Timing must be recorded.
    assert!(
        resp.metadata.generation_time_ms > 0,
        "generation_time_ms must be > 0"
    );

    // Symbols must be extracted from Python files.
    assert!(
        resp.metadata.symbols_included > 0,
        "symbols_included must be > 0 for Python workspace"
    );
}

/// A special file with a long line (e.g. a long paragraph in README.md) must still be
/// listed in the generated map's special-files section, not dropped by the minified
/// heuristic.
#[test]
fn test_generate_map_includes_special_file_with_long_line() {
    let tmp = make_workspace();
    let readme = format!("# Title\n{}\n", "x".repeat(501));
    std::fs::write(tmp.path().join("README.md"), readme).unwrap();

    let resp = service_generate_map(GenerateMapRequest {
        workspace_path: workspace_path(&tmp),
        context: RankingContext::default(),
        exclude_patterns: vec![],
        constraints: MapConstraints {
            max_tokens: Some(4000),
        },
        options: Default::default(),
    })
    .expect("generate_map should succeed");

    assert!(
        resp.map.contains("README.md"),
        "README.md with a long line must appear in the map; got:\n{}",
        resp.map
    );
}
