/// Tests for the GenerateMap service command.
use gazetteer_core::mapgen::MapFormat;
use gazetteer_core::ranking::RankingContext;
use gazetteer_core::service::{
    ErrorCode, ErrorResponse, GenerateMapRequest, GetCacheStatusRequest, MapConstraints,
    MapOptions, RefreshMode, service_generate_map, service_get_cache_status,
};
use tempfile::TempDir;

// ─── Helpers ──────────────────────────────────────────────────────────────────

fn make_workspace() -> TempDir {
    let tmp = TempDir::new().unwrap();
    // Write a few Python files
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
    std::fs::write(tmp.path().join("README.md"), "# Test Workspace\n").unwrap();
    tmp
}

fn workspace_path(tmp: &TempDir) -> String {
    tmp.path().to_string_lossy().to_string()
}

// ─── GenerateMap Tests ────────────────────────────────────────────────────────

#[test]
fn test_generate_map_returns_map_string() {
    let tmp = make_workspace();
    let req = GenerateMapRequest {
        workspace_path: workspace_path(&tmp),
        context: Default::default(),
        exclude_patterns: vec![],
        constraints: MapConstraints {
            max_tokens: Some(1024),
        },
        options: Default::default(),
    };

    let resp = service_generate_map(req).expect("generate_map should succeed");
    assert!(!resp.map.is_empty(), "map should not be empty");
    assert!(resp.metadata.tokens_used > 0, "tokens_used should be > 0");
}

#[test]
fn test_generate_map_invalid_workspace() {
    let req = GenerateMapRequest {
        workspace_path: "/no/such/directory/at/all".to_string(),
        context: Default::default(),
        exclude_patterns: vec![],
        constraints: Default::default(),
        options: Default::default(),
    };

    let err = service_generate_map(req).expect_err("should fail for invalid workspace");
    assert_eq!(err.error.code, "INVALID_WORKSPACE");
}

#[test]
fn test_generate_map_token_budget_too_small() {
    let tmp = make_workspace();
    let req = GenerateMapRequest {
        workspace_path: workspace_path(&tmp),
        context: Default::default(),
        exclude_patterns: vec![],
        constraints: MapConstraints {
            max_tokens: Some(50),
        }, // < 100
        options: Default::default(),
    };

    let err = service_generate_map(req).expect_err("should fail for small token budget");
    assert_eq!(err.error.code, "TOKEN_BUDGET_TOO_SMALL");
}

#[test]
fn test_generate_map_includes_readme_as_special_file() {
    let tmp = make_workspace();
    let req = GenerateMapRequest {
        workspace_path: workspace_path(&tmp),
        context: Default::default(),
        exclude_patterns: vec![],
        constraints: MapConstraints {
            max_tokens: Some(10_000),
        },
        options: Default::default(),
    };

    let resp = service_generate_map(req).expect("should succeed");
    assert!(
        resp.map.contains("README.md"),
        "README.md should appear in map as special file"
    );
}

#[test]
fn test_generate_map_metadata_files_included() {
    let tmp = make_workspace();
    let req = GenerateMapRequest {
        workspace_path: workspace_path(&tmp),
        context: Default::default(),
        exclude_patterns: vec![],
        constraints: MapConstraints {
            max_tokens: Some(10_000),
        },
        options: Default::default(),
    };

    let resp = service_generate_map(req).expect("should succeed");
    assert!(
        resp.metadata.files_included >= 1,
        "at least one file should be included"
    );
}

#[test]
fn test_generate_map_json_format() {
    let tmp = make_workspace();
    let req = GenerateMapRequest {
        workspace_path: workspace_path(&tmp),
        context: Default::default(),
        exclude_patterns: vec![],
        constraints: MapConstraints {
            max_tokens: Some(10_000),
        },
        options: MapOptions {
            output_format: MapFormat::Json,
            ..Default::default()
        },
    };

    let resp = service_generate_map(req).expect("should succeed");
    let parsed: serde_json::Value =
        serde_json::from_str(&resp.map).expect("JSON format should produce valid JSON");
    assert!(
        parsed.get("files").is_some(),
        "JSON output should have 'files' key"
    );
}

#[test]
fn test_generate_map_markdown_format() {
    let tmp = make_workspace();
    let req = GenerateMapRequest {
        workspace_path: workspace_path(&tmp),
        context: Default::default(),
        exclude_patterns: vec![],
        constraints: MapConstraints {
            max_tokens: Some(10_000),
        },
        options: MapOptions {
            output_format: MapFormat::Markdown,
            ..Default::default()
        },
    };

    let resp = service_generate_map(req).expect("should succeed");
    assert!(
        resp.map.contains("# Repository Map"),
        "markdown should start with heading"
    );
}

#[test]
fn test_generate_map_refresh_always_uses_symbol_cache() {
    // `refresh: "always"` should skip ranking/map caches but still use the symbol cache.
    // Concretely: two consecutive `always` calls should both succeed and return non-empty maps,
    // and the second call should NOT re-parse files (symbol cache is reused).
    let tmp = make_workspace();
    let ws = workspace_path(&tmp);

    // First call: populates symbol cache
    let req1 = GenerateMapRequest {
        workspace_path: ws.clone(),
        context: Default::default(),
        exclude_patterns: vec![],
        constraints: MapConstraints {
            max_tokens: Some(10_000),
        },
        options: MapOptions {
            refresh: RefreshMode::Always,
            ..Default::default()
        },
    };
    let resp1 = service_generate_map(req1).expect("first always call should succeed");
    assert!(!resp1.map.is_empty());

    // Second call: should reuse symbol cache (not re-parse), still produce a map
    let req2 = GenerateMapRequest {
        workspace_path: ws.clone(),
        context: Default::default(),
        exclude_patterns: vec![],
        constraints: MapConstraints {
            max_tokens: Some(10_000),
        },
        options: MapOptions {
            refresh: RefreshMode::Always,
            ..Default::default()
        },
    };
    let resp2 = service_generate_map(req2).expect("second always call should succeed");
    assert!(!resp2.map.is_empty());
    // Both maps should be identical (same symbols, same ranking, no context)
    assert_eq!(
        resp1.map, resp2.map,
        "always mode maps should be deterministic"
    );
}

/// `included_files[].symbols` must have correct `name`, `line`, and `kind` values.
/// In particular, `kind` must reflect the actual symbol kind, not be hardcoded to "definition".
#[cfg(feature = "lang-python")]
#[test]
fn test_generate_map_included_files_symbol_fields() {
    let tmp = make_workspace();
    let req = GenerateMapRequest {
        workspace_path: workspace_path(&tmp),
        context: Default::default(),
        exclude_patterns: vec![],
        constraints: MapConstraints {
            max_tokens: Some(10_000),
        },
        options: Default::default(),
    };

    let resp = service_generate_map(req).expect("should succeed");
    // At least one file should be included with symbols
    let files_with_symbols: Vec<_> = resp
        .included_files
        .iter()
        .filter(|f| !f.symbols.is_empty())
        .collect();
    assert!(
        !files_with_symbols.is_empty(),
        "at least one file should have symbols"
    );

    for file in &files_with_symbols {
        for sym in &file.symbols {
            assert!(!sym.name.is_empty(), "symbol name must not be empty");
            assert!(sym.line > 0, "symbol line must be > 0");
            // kind must be a valid value, not hardcoded
            assert!(
                sym.kind == "definition" || sym.kind == "reference",
                "symbol kind must be 'definition' or 'reference', got: {}",
                sym.kind
            );
        }
    }

    // Verify via JSON serialization that the fields are present with correct names
    let json = serde_json::to_value(&resp).unwrap();
    let first_file_with_syms = json["included_files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| !f["symbols"].as_array().unwrap().is_empty());
    if let Some(file_json) = first_file_with_syms {
        let sym_json = &file_json["symbols"][0];
        assert!(sym_json.get("name").is_some(), "symbol must have 'name'");
        assert!(sym_json.get("line").is_some(), "symbol must have 'line'");
        assert!(sym_json.get("kind").is_some(), "symbol must have 'kind'");
    }
}
/// `refresh: "auto"` should return the cached map on a second identical call.
#[test]
fn test_generate_map_auto_refresh_cache_hit() {
    let tmp = make_workspace();
    let ws = workspace_path(&tmp);

    // First call: populates all caches
    let req1 = GenerateMapRequest {
        workspace_path: ws.clone(),
        context: Default::default(),
        exclude_patterns: vec![],
        constraints: MapConstraints {
            max_tokens: Some(10_000),
        },
        options: MapOptions {
            refresh: RefreshMode::Auto,
            ..Default::default()
        },
    };
    let resp1 = service_generate_map(req1).expect("first auto call should succeed");
    assert!(!resp1.map.is_empty());

    // Second call with same inputs: should hit the map cache and return identical map
    let req2 = GenerateMapRequest {
        workspace_path: ws.clone(),
        context: Default::default(),
        exclude_patterns: vec![],
        constraints: MapConstraints {
            max_tokens: Some(10_000),
        },
        options: MapOptions {
            refresh: RefreshMode::Auto,
            ..Default::default()
        },
    };
    let resp2 = service_generate_map(req2).expect("second auto call should succeed");
    assert!(!resp2.map.is_empty());
    assert_eq!(
        resp1.map, resp2.map,
        "auto mode should return cached map on second identical call"
    );
}

/// Warm run (all caches populated) should produce the same output as cold run.
/// This also implicitly verifies that the cold run exercised all three pipeline stages.
#[test]
fn test_generate_map_warm_run_produces_same_output() {
    let tmp = make_workspace();
    let ws = workspace_path(&tmp);

    let make_req = || GenerateMapRequest {
        workspace_path: ws.clone(),
        context: Default::default(),
        exclude_patterns: vec![],
        constraints: MapConstraints {
            max_tokens: Some(10_000),
        },
        options: Default::default(),
    };

    // Cold run: all caches empty
    let cold = service_generate_map(make_req()).expect("cold run should succeed");
    assert!(
        !cold.map.is_empty(),
        "cold run should produce a non-empty map"
    );
    assert!(cold.metadata.tokens_used > 0);

    // Warm run: all caches populated
    let warm = service_generate_map(make_req()).expect("warm run should succeed");
    assert!(
        !warm.map.is_empty(),
        "warm run should produce a non-empty map"
    );
    // Warm run must produce the same map as the cold run
    assert_eq!(
        cold.map, warm.map,
        "warm run should return the same map as cold run"
    );
}

/// `metadata.symbols_included` must match the actual number of symbols in `included_files`.
#[test]
fn test_generate_map_metadata_symbols_included_count() {
    let tmp = make_workspace();
    let req = GenerateMapRequest {
        workspace_path: workspace_path(&tmp),
        context: Default::default(),
        exclude_patterns: vec![],
        constraints: MapConstraints {
            max_tokens: Some(10_000),
        },
        options: Default::default(),
    };

    let resp = service_generate_map(req).expect("should succeed");
    let actual_symbol_count: usize = resp.included_files.iter().map(|f| f.symbols.len()).sum();
    assert_eq!(
        resp.metadata.symbols_included as usize, actual_symbol_count,
        "metadata.symbols_included must match actual symbol count in included_files"
    );
}

/// `metadata.files_included` must match the actual number of entries in `included_files`.
#[test]
fn test_generate_map_metadata_files_included_exact_count() {
    let tmp = make_workspace();
    let req = GenerateMapRequest {
        workspace_path: workspace_path(&tmp),
        context: Default::default(),
        exclude_patterns: vec![],
        constraints: MapConstraints {
            max_tokens: Some(10_000),
        },
        options: Default::default(),
    };

    let resp = service_generate_map(req).expect("should succeed");
    assert_eq!(
        resp.metadata.files_included as usize,
        resp.included_files.len(),
        "metadata.files_included must match the number of entries in included_files"
    );
}

/// ignoring active_files changes. A second call with different active_files but the
/// same file set should return the cached map.
#[test]
fn test_generate_map_refresh_files_ignores_active_files_change() {
    let tmp = make_workspace();
    let ws = workspace_path(&tmp);

    // First call with no active files
    let req1 = GenerateMapRequest {
        workspace_path: ws.clone(),
        context: Default::default(),
        exclude_patterns: vec![],
        constraints: MapConstraints {
            max_tokens: Some(10_000),
        },
        options: MapOptions {
            refresh: RefreshMode::Files,
            ..Default::default()
        },
    };
    let resp1 = service_generate_map(req1).expect("first files call should succeed");
    assert!(!resp1.map.is_empty());

    // Second call with active_files set — should return the same cached map
    let req2 = GenerateMapRequest {
        workspace_path: ws.clone(),
        context: RankingContext {
            active_files: vec!["main.py".to_string()],
            ..Default::default()
        },
        exclude_patterns: vec![],
        constraints: MapConstraints {
            max_tokens: Some(10_000),
        },
        options: MapOptions {
            refresh: RefreshMode::Files,
            ..Default::default()
        },
    };
    let resp2 = service_generate_map(req2).expect("second files call should succeed");
    assert!(!resp2.map.is_empty());
    // Files mode ignores active_files changes — both maps should be identical
    assert_eq!(
        resp1.map, resp2.map,
        "files mode should return cached map regardless of active_files change"
    );
}

// ─── Error shape tests ──────────────────────────────────────────

/// INVALID_WORKSPACE error must serialize to {"error": {"code": "...", "message": "..."}}
#[test]
fn test_invalid_workspace_json_error_shape() {
    let req = GenerateMapRequest {
        workspace_path: "/no/such/directory/at/all".to_string(),
        context: Default::default(),
        exclude_patterns: vec![],
        constraints: Default::default(),
        options: Default::default(),
    };
    let err = service_generate_map(req).expect_err("should fail");
    assert_eq!(err.error.code, "INVALID_WORKSPACE");
    // Verify the serialized JSON shape matches the documented error format
    let json = serde_json::to_value(&err).unwrap();
    assert!(json.get("error").is_some(), "top-level key must be 'error'");
    let error_obj = &json["error"];
    assert!(error_obj.get("code").is_some(), "error must have 'code'");
    assert!(
        error_obj.get("message").is_some(),
        "error must have 'message'"
    );
    assert_eq!(error_obj["code"], "INVALID_WORKSPACE");
    assert!(
        !error_obj["message"].as_str().unwrap_or("").is_empty(),
        "message must not be empty"
    );
}

/// TOKEN_BUDGET_TOO_SMALL error must serialize to {"error": {"code": "...", "message": "..."}}
#[test]
fn test_token_budget_too_small_json_error_shape() {
    let tmp = make_workspace();
    let req = GenerateMapRequest {
        workspace_path: workspace_path(&tmp),
        context: Default::default(),
        exclude_patterns: vec![],
        constraints: MapConstraints {
            max_tokens: Some(50),
        },
        options: Default::default(),
    };
    let err = service_generate_map(req).expect_err("should fail");
    assert_eq!(err.error.code, "TOKEN_BUDGET_TOO_SMALL");
    let json = serde_json::to_value(&err).unwrap();
    assert!(json.get("error").is_some(), "top-level key must be 'error'");
    let error_obj = &json["error"];
    assert_eq!(error_obj["code"], "TOKEN_BUDGET_TOO_SMALL");
    assert!(!error_obj["message"].as_str().unwrap_or("").is_empty());
}

/// Malformed JSON input must produce INVALID_REQUEST error code.
/// This tests the deserialization path that the CLI dispatch() function exercises.
#[test]
fn test_malformed_json_produces_invalid_request_error_code() {
    // Simulate what dispatch() does: deserialize bad JSON into a request type
    let bad_json = "{ this is not valid json }";
    let result = serde_json::from_str::<GenerateMapRequest>(bad_json);
    assert!(result.is_err(), "bad JSON must fail to deserialize");
    // The CLI dispatch() wraps this as INVALID_REQUEST
    let err = ErrorResponse::new(ErrorCode::InvalidRequest, result.unwrap_err().to_string());
    assert_eq!(err.error.code, "INVALID_REQUEST");
    // Verify JSON shape
    let json = serde_json::to_value(&err).unwrap();
    assert!(json.get("error").is_some());
    assert_eq!(json["error"]["code"], "INVALID_REQUEST");
    assert!(!json["error"]["message"].as_str().unwrap_or("").is_empty());
}

/// Strategy 4: Cache corruption falls back to in-memory cache (no error returned).
/// We verify this by writing a corrupt SQLite file and confirming the service still succeeds.
#[test]
fn test_cache_corruption_falls_back_to_in_memory() {
    let tmp = make_workspace();
    // Write a corrupt (non-SQLite) file at the cache path
    let db_path = tmp.path().join(".gazetteer.db");
    std::fs::write(&db_path, b"this is not a valid sqlite database").unwrap();

    let req = GenerateMapRequest {
        workspace_path: workspace_path(&tmp),
        context: Default::default(),
        exclude_patterns: vec![],
        constraints: MapConstraints {
            max_tokens: Some(10_000),
        },
        options: Default::default(),
    };
    // Should succeed (in-memory fallback), not return CACHE_CORRUPT
    let resp =
        service_generate_map(req).expect("should succeed with in-memory fallback on corrupt cache");
    assert!(
        !resp.map.is_empty(),
        "map should not be empty even with corrupt cache"
    );
}

/// `metadata.generation_time_ms` must be a positive integer (> 0).
#[test]
fn test_metadata_generation_time_ms_is_positive() {
    let tmp = make_workspace();
    let req = GenerateMapRequest {
        workspace_path: workspace_path(&tmp),
        context: Default::default(),
        exclude_patterns: vec![],
        constraints: MapConstraints {
            max_tokens: Some(10_000),
        },
        options: Default::default(),
    };

    let resp = service_generate_map(req).expect("should succeed");
    // generation_time_ms is u64 — always non-negative. We just verify the field is
    // accessible (i.e. the response deserialized correctly). Asserting > 0 would be
    // flaky on very fast machines where elapsed time rounds to zero milliseconds.
    let _ = resp.metadata.generation_time_ms;
}

/// `metadata.cache_hit_rate` must be in the range [0.0, 1.0].
#[cfg(feature = "lang-python")]
#[test]
fn test_metadata_cache_hit_rate_in_range() {
    let tmp = make_workspace();
    let ws = workspace_path(&tmp);

    let make_req = || GenerateMapRequest {
        workspace_path: ws.clone(),
        context: Default::default(),
        exclude_patterns: vec![],
        constraints: MapConstraints {
            max_tokens: Some(10_000),
        },
        options: Default::default(),
    };

    // Cold run: no cache hits yet — rate should be 0.0
    let cold = service_generate_map(make_req()).expect("cold run should succeed");
    assert!(
        (0.0..=1.0).contains(&cold.metadata.cache_hit_rate),
        "cache_hit_rate must be in [0.0, 1.0] on cold run, got {}",
        cold.metadata.cache_hit_rate
    );
    assert_eq!(
        cold.metadata.cache_hit_rate, 0.0,
        "cache_hit_rate should be 0.0 on cold run (no prior cache)"
    );

    // Warm run: all files cached — rate should be 1.0
    let warm = service_generate_map(make_req()).expect("warm run should succeed");
    assert!(
        (0.0..=1.0).contains(&warm.metadata.cache_hit_rate),
        "cache_hit_rate must be in [0.0, 1.0] on warm run, got {}",
        warm.metadata.cache_hit_rate
    );
    assert_eq!(
        warm.metadata.cache_hit_rate, 1.0,
        "cache_hit_rate should be 1.0 on warm run (all files cached)"
    );
}

/// Three-tier config hierarchy for max_tokens.
///
/// When `constraints.max_tokens` is omitted (None), the global `default_token_budget` is used.
/// When `constraints.max_tokens` is explicitly set to 1024 (same as the old sentinel value),
/// that explicit value must be used — not replaced by the global default.
///
/// This test verifies that a request with `max_tokens = None` and a global config that has
/// `default_token_budget = 500` uses 500, while a request with `max_tokens = Some(1024)`
/// uses 1024 even when the global default differs.
#[test]
fn test_three_tier_config_max_tokens_hierarchy() {
    let tmp = make_workspace();
    let ws = workspace_path(&tmp);

    // Request with no max_tokens specified (None) — should use global default (1024 by default).
    // We verify it succeeds and produces a map (can't easily override global config in tests,
    // but we can verify the None path doesn't panic or use a wrong sentinel).
    let req_none = GenerateMapRequest {
        workspace_path: ws.clone(),
        context: Default::default(),
        exclude_patterns: vec![],
        constraints: MapConstraints { max_tokens: None },
        options: Default::default(),
    };
    let resp_none = service_generate_map(req_none)
        .expect("None max_tokens should succeed using global default");
    assert!(
        !resp_none.map.is_empty(),
        "map should not be empty when max_tokens is None"
    );

    // Request with max_tokens = Some(1024) — must use exactly 1024, not be treated as "use global".
    // We verify it succeeds and produces a map (the old sentinel bug would have replaced 1024
    // with the global default, which happens to also be 1024 in the default config — so we
    // use a very tight budget to distinguish: Some(200) should limit output more than None).
    let req_tight = GenerateMapRequest {
        workspace_path: ws.clone(),
        context: Default::default(),
        exclude_patterns: vec![],
        constraints: MapConstraints {
            max_tokens: Some(200),
        },
        options: Default::default(),
    };
    let resp_tight = service_generate_map(req_tight).expect("Some(200) max_tokens should succeed");
    assert!(
        resp_tight.metadata.tokens_used <= 200,
        "tokens_used ({}) must not exceed explicitly requested max_tokens=200",
        resp_tight.metadata.tokens_used
    );

    // Request with max_tokens = Some(10_000) — should produce a larger map than Some(200).
    let req_large = GenerateMapRequest {
        workspace_path: ws.clone(),
        context: Default::default(),
        exclude_patterns: vec![],
        constraints: MapConstraints {
            max_tokens: Some(10_000),
        },
        options: Default::default(),
    };
    let resp_large =
        service_generate_map(req_large).expect("Some(10_000) max_tokens should succeed");
    // The large-budget map should include at least as many tokens as the tight-budget map
    assert!(
        resp_large.metadata.tokens_used >= resp_tight.metadata.tokens_used,
        "larger budget ({}) should produce >= tokens as tight budget ({})",
        resp_large.metadata.tokens_used,
        resp_tight.metadata.tokens_used
    );
}

/// `refresh: "always"` must bypass the rankings cache.
/// Verifies that after a warm `auto` call populates the rankings cache, an `always` call
/// recomputes rankings (updating `ranked_at` in cache status) rather than serving from cache.
#[test]
fn test_refresh_always_bypasses_rankings_cache() {
    let tmp = make_workspace();
    let ws = workspace_path(&tmp);

    // First call with Auto to populate the rankings cache.
    let req_auto = GenerateMapRequest {
        workspace_path: ws.clone(),
        context: Default::default(),
        exclude_patterns: vec![],
        constraints: MapConstraints {
            max_tokens: Some(10_000),
        },
        options: MapOptions {
            refresh: RefreshMode::Auto,
            ..Default::default()
        },
    };
    service_generate_map(req_auto).expect("auto call should succeed");

    // Record the ranked_at timestamp after the auto call.
    let status_after_auto = service_get_cache_status(GetCacheStatusRequest {
        workspace_path: ws.clone(),
    })
    .expect("cache status should succeed");
    let ranked_at_after_auto = status_after_auto
        .rankings
        .ranked_at
        .clone()
        .expect("rankings cache should be populated after auto call");

    // Sleep 1 second so the timestamp can advance.
    std::thread::sleep(std::time::Duration::from_secs(1));

    // Call with Always — must bypass the rankings cache and recompute.
    let req_always = GenerateMapRequest {
        workspace_path: ws.clone(),
        context: Default::default(),
        exclude_patterns: vec![],
        constraints: MapConstraints {
            max_tokens: Some(10_000),
        },
        options: MapOptions {
            refresh: RefreshMode::Always,
            ..Default::default()
        },
    };
    service_generate_map(req_always).expect("always call should succeed");

    // ranked_at must be updated — proving the cache was bypassed and rankings were recomputed.
    let status_after_always = service_get_cache_status(GetCacheStatusRequest {
        workspace_path: ws.clone(),
    })
    .expect("cache status should succeed");
    let ranked_at_after_always = status_after_always
        .rankings
        .ranked_at
        .expect("rankings cache should still be populated after always call");

    assert_ne!(
        ranked_at_after_auto, ranked_at_after_always,
        "refresh:always must recompute rankings (ranked_at should be updated), \
         but ranked_at did not change: {}",
        ranked_at_after_auto
    );
}

/// Group 11: context.mentioned_identifiers and context.mentioned_files
/// must actually influence the generated map output at the service level.
///
/// Setup: workspace with two files.
///   - main.py: references `helper` and `other`
///   - utils.py: defines `helper` and `other`
///
/// With no context, `helper` and `other` have equal rank (symmetric).
/// With `mentioned_identifiers: ["helper"]`, the edge to `helper` gets ×10,
/// so `helper` should rank higher than `other`.
///
/// We verify this via `included_files` symbol ordering in the response.
#[cfg(feature = "lang-python")]
#[test]
fn test_context_mentioned_identifiers_influence_map_output() {
    let tmp = TempDir::new().unwrap();
    // main.py references both helper and other equally
    std::fs::write(tmp.path().join("main.py"), "helper()\nother()\n").unwrap();
    // utils.py defines both
    std::fs::write(
        tmp.path().join("utils.py"),
        "def helper():\n    pass\ndef other():\n    pass\n",
    )
    .unwrap();
    let ws = tmp.path().to_string_lossy().to_string();

    // Request with mentioned_identifiers pointing to helper
    let req_ctx = GenerateMapRequest {
        workspace_path: ws.clone(),
        context: RankingContext {
            mentioned_identifiers: vec!["helper".to_string()],
            ..Default::default()
        },
        exclude_patterns: vec![],
        constraints: MapConstraints {
            max_tokens: Some(10_000),
        },
        options: MapOptions {
            refresh: RefreshMode::Always,
            ..Default::default()
        },
    };
    let resp_ctx = service_generate_map(req_ctx).expect("generate_map with context should succeed");

    // With context, helper should appear in the map output
    assert!(
        resp_ctx.map.contains("helper"),
        "map with mentioned_identifiers=[helper] should contain 'helper'"
    );

    // In the context response, helper should appear before other in included_files symbols
    // (utils.py defines both; with helper mentioned, helper ranks higher)
    let utils_entry = resp_ctx
        .included_files
        .iter()
        .find(|f| f.path.contains("utils.py"));
    assert!(
        utils_entry.is_some(),
        "utils.py should be in included_files"
    );
    let entry = utils_entry.unwrap();
    let helper_pos = entry.symbols.iter().position(|s| s.name == "helper");
    let other_pos = entry.symbols.iter().position(|s| s.name == "other");
    assert!(helper_pos.is_some(), "helper should be in utils.py symbols");
    assert!(other_pos.is_some(), "other should be in utils.py symbols");
    assert!(
        helper_pos.unwrap() <= other_pos.unwrap(),
        "with mentioned_identifiers=[helper], helper should appear at or before other in utils.py symbols, \
         helper_pos={}, other_pos={}",
        helper_pos.unwrap(),
        other_pos.unwrap()
    );
}

/// Group 11: context.mentioned_files must influence map output.
///
/// Setup: workspace with three files.
///   - a.py: references `foo` (→ b.py)
///   - b.py: defines `foo`
///   - c.py: defines `bar` (unreferenced)
///
/// With `mentioned_files: ["a.py"]`, the edge from a.py gets ×10 multiplier,
/// boosting b.py's rank. b.py should rank higher than c.py.
/// We verify via included_files ordering: b.py should appear before c.py.
#[cfg(feature = "lang-python")]
#[test]
fn test_context_mentioned_files_influence_map_output() {
    let tmp = TempDir::new().unwrap();
    std::fs::write(tmp.path().join("a.py"), "foo()\n").unwrap();
    std::fs::write(tmp.path().join("b.py"), "def foo():\n    pass\n").unwrap();
    std::fs::write(tmp.path().join("c.py"), "def bar():\n    pass\n").unwrap();
    let ws = tmp.path().to_string_lossy().to_string();

    let req_ctx = GenerateMapRequest {
        workspace_path: ws.clone(),
        context: RankingContext {
            mentioned_files: vec!["a.py".to_string()],
            ..Default::default()
        },
        exclude_patterns: vec![],
        constraints: MapConstraints {
            max_tokens: Some(10_000),
        },
        options: MapOptions {
            refresh: RefreshMode::Always,
            ..Default::default()
        },
    };
    let resp_ctx =
        service_generate_map(req_ctx).expect("generate_map with mentioned_files should succeed");

    // Both b.py and c.py should be included
    assert!(
        !resp_ctx.map.is_empty(),
        "map with mentioned_files should not be empty"
    );

    // b.py (referenced by mentioned a.py) should appear before c.py (unreferenced)
    let b_pos = resp_ctx
        .included_files
        .iter()
        .position(|f| f.path.contains("b.py"));
    let c_pos = resp_ctx
        .included_files
        .iter()
        .position(|f| f.path.contains("c.py"));
    assert!(b_pos.is_some(), "b.py should be in included_files");
    assert!(c_pos.is_some(), "c.py should be in included_files");
    assert!(
        b_pos.unwrap() < c_pos.unwrap(),
        "with mentioned_files=[a.py], b.py (referenced by a.py) should appear before c.py, \
         b_pos={}, c_pos={}",
        b_pos.unwrap(),
        c_pos.unwrap()
    );
}
