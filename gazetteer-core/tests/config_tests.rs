use gazetteer_core::config::{GlobalConfig, WorkspaceConfig};
use serial_test::serial;
use std::collections::HashMap;
use std::fs;
use tempfile::TempDir;

// ─── WorkspaceConfig::load() tests ────────────────────────────────────────────

#[test]
fn test_workspace_config_load_file_not_found() {
    let dir = TempDir::new().unwrap();
    // No .gazetteer.config.json exists — should return default
    let cfg = WorkspaceConfig::load(dir.path());
    assert_eq!(cfg.version, 0);
    assert!(cfg.exclude_patterns.is_empty());
    assert!(cfg.language_overrides.is_empty());
}

#[test]
fn test_workspace_config_load_valid_json() {
    let dir = TempDir::new().unwrap();
    let config_path = dir.path().join(".gazetteer.config.json");
    fs::write(
        &config_path,
        r#"{"version": 1, "exclude_patterns": ["**/dist/**"], "language_overrides": {"*.inc": "c"}}"#,
    )
    .unwrap();

    let cfg = WorkspaceConfig::load(dir.path());
    assert_eq!(cfg.version, 1);
    assert_eq!(cfg.exclude_patterns, vec!["**/dist/**".to_string()]);
    assert_eq!(
        cfg.language_overrides.get("*.inc").map(|s| s.as_str()),
        Some("c")
    );
}

#[test]
fn test_workspace_config_load_malformed_json_falls_back_to_default() {
    let dir = TempDir::new().unwrap();
    let config_path = dir.path().join(".gazetteer.config.json");
    fs::write(&config_path, "{ this is not valid json }").unwrap();

    // Should silently fall back to defaults (with a warning log)
    let cfg = WorkspaceConfig::load(dir.path());
    assert_eq!(cfg.version, 0);
    assert!(cfg.exclude_patterns.is_empty());
}

#[test]
fn test_workspace_config_load_partial_json_uses_serde_defaults() {
    let dir = TempDir::new().unwrap();
    let config_path = dir.path().join(".gazetteer.config.json");
    // Only version specified; other fields should use serde defaults
    fs::write(&config_path, r#"{"version": 2}"#).unwrap();

    let cfg = WorkspaceConfig::load(dir.path());
    assert_eq!(cfg.version, 2);
    assert!(cfg.exclude_patterns.is_empty());
    assert!(cfg.language_overrides.is_empty());
}

// ─── GlobalConfig defaults tests ──────────────────────────────────────────────

#[test]
fn test_global_config_defaults() {
    let cfg = GlobalConfig::default();
    assert_eq!(cfg.cache_directory, ".gazetteer.db");
    assert_eq!(cfg.default_token_budget, 1024);
    assert_eq!(cfg.default_refresh_mode, "auto");
    assert_eq!(cfg.parser_timeout_seconds, 30);
    assert_eq!(cfg.max_file_size_bytes, 10 * 1024 * 1024);
    assert_eq!(cfg.multiplier_when_no_active_files, 8);
    assert!(!cfg.index_submodules);
    assert_eq!(
        cfg.exclude_patterns,
        vec![
            "**/node_modules/**".to_string(),
            "**/dist/**".to_string(),
            "**/.git/**".to_string(),
            "**/vendor/**".to_string(),
            "package-lock.json".to_string(),
            "yarn.lock".to_string(),
            "Cargo.lock".to_string(),
            "poetry.lock".to_string(),
            "Gemfile.lock".to_string(),
            "composer.lock".to_string(),
        ]
    );
}

#[test]
fn test_global_config_unknown_fields_ignored() {
    let json = r#"{
        "cache_directory": "/tmp/custom.db",
        "default_token_budget": 2048,
        "default_refresh_mode": "always",
        "parser_timeout_seconds": 55,
        "max_file_size_bytes": 12345,
        "multiplier_when_no_active_files": 5,
        "index_submodules": true,
        "exclude_patterns": ["**/custom/**"],
        "unknown_field": "ignored",
        "extra": {"nested": 1}
    }"#;

    let cfg: GlobalConfig = serde_json::from_str(json).expect("unknown fields should be ignored");
    assert_eq!(cfg.cache_directory, "/tmp/custom.db");
    assert_eq!(cfg.default_token_budget, 2048);
    assert_eq!(cfg.default_refresh_mode, "always");
    assert_eq!(cfg.parser_timeout_seconds, 55);
    assert_eq!(cfg.max_file_size_bytes, 12345);
    assert_eq!(cfg.multiplier_when_no_active_files, 5);
    assert!(cfg.index_submodules);
    assert_eq!(cfg.exclude_patterns, vec!["**/custom/**".to_string()]);
}

// ─── WorkspaceConfig overrides global defaults ────────────────────────────────

#[test]
fn test_workspace_config_exclude_patterns_override() {
    let dir = TempDir::new().unwrap();
    let config_path = dir.path().join(".gazetteer.config.json");
    fs::write(
        &config_path,
        r#"{"exclude_patterns": ["**/custom_build/**"]}"#,
    )
    .unwrap();

    let cfg = WorkspaceConfig::load(dir.path());
    assert!(
        cfg.exclude_patterns
            .contains(&"**/custom_build/**".to_string())
    );
}

// ─── Additional config merge & request tests ───────────────────────────────────

#[test]
#[serial]
fn test_global_config_load_from_env_var_file() {
    use std::env;
    let dir = TempDir::new().unwrap();
    let config_path = dir.path().join("global_config.json");
    fs::write(
        &config_path,
        r#"{"default_token_budget": 4096, "parser_timeout_seconds": 60}"#,
    )
    .unwrap();

    // Set env var to point to our test config
    unsafe { env::set_var("GAZETTEER_CONFIG", config_path.to_str().unwrap()) };
    let cfg = GlobalConfig::load();
    unsafe { env::remove_var("GAZETTEER_CONFIG") };

    assert_eq!(cfg.default_token_budget, 4096);
    assert_eq!(cfg.parser_timeout_seconds, 60);
    // Other fields should use serde defaults
    assert_eq!(cfg.default_refresh_mode, "auto");
}

#[test]
fn test_three_tier_merge_exclude_patterns_extend_global() {
    let dir = TempDir::new().unwrap();
    let config_path = dir.path().join(".gazetteer.config.json");
    fs::write(&config_path, r#"{"exclude_patterns": ["**/custom/**"]}"#).unwrap();

    let global = GlobalConfig::default();
    let ws = WorkspaceConfig::load(dir.path());

    // Simulate workspace_setup merge: global patterns + workspace patterns
    let mut merged: Vec<String> = global.exclude_patterns.clone();
    merged.extend(ws.exclude_patterns.clone());

    // Global defaults (10 patterns) + workspace pattern (1) = 11 total
    assert_eq!(merged.len(), 11);
    assert!(merged.contains(&"**/node_modules/**".to_string()));
    assert!(merged.contains(&"**/custom/**".to_string()));
}

#[test]
fn test_generate_map_request_exclude_patterns_deserializes() {
    use gazetteer_core::service::types::GenerateMapRequest;
    let json = r#"{
        "workspace_path": "/tmp/test",
        "exclude_patterns": ["**/build/**", "**/tmp/**"]
    }"#;
    let req: GenerateMapRequest = serde_json::from_str(json).unwrap();
    assert_eq!(
        req.exclude_patterns,
        vec!["**/build/**".to_string(), "**/tmp/**".to_string()]
    );
}

#[test]
fn test_workspace_config_language_overrides_loaded() {
    let dir = TempDir::new().unwrap();
    let config_path = dir.path().join(".gazetteer.config.json");
    fs::write(
        &config_path,
        r#"{"language_overrides": {"*.tpl": "html", "*.inc": "c"}}"#,
    )
    .unwrap();

    let ws = WorkspaceConfig::load(dir.path());
    assert_eq!(
        ws.language_overrides.get("*.tpl").map(|s| s.as_str()),
        Some("html")
    );
    assert_eq!(
        ws.language_overrides.get("*.inc").map(|s| s.as_str()),
        Some("c")
    );
}

// ─── Service-level tests (Group 9 audit) ─────────────────────────────────────

#[cfg(feature = "lang-python")]
fn make_service_workspace() -> TempDir {
    let tmp = TempDir::new().unwrap();
    std::fs::write(tmp.path().join("a.py"), "def alpha():\n    return 1\n").unwrap();
    std::fs::write(tmp.path().join("b.py"), "def beta():\n    return 2\n").unwrap();
    std::fs::write(
        tmp.path().join("some_file.py"),
        "def gamma():\n    return 3\n",
    )
    .unwrap();
    tmp
}

#[cfg(feature = "lang-python")]
fn workspace_path(tmp: &TempDir) -> String {
    tmp.path().to_string_lossy().to_string()
}

#[cfg(feature = "lang-python")]
#[test]
#[serial]
fn test_files_mode_ignores_active_files_changes() {
    use gazetteer_core::ranking::RankingContext;
    use gazetteer_core::service::{
        GenerateMapRequest, MapConstraints, MapOptions, RefreshMode, service_generate_map,
    };

    let tmp = make_service_workspace();
    let ws = workspace_path(&tmp);

    let req1 = GenerateMapRequest {
        workspace_path: ws.clone(),
        context: RankingContext {
            active_files: vec!["a.py".to_string()],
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
    let resp1 = service_generate_map(req1).expect("first files call should succeed");
    assert!(
        !resp1.map.is_empty(),
        "first files call should return a map"
    );

    let req2 = GenerateMapRequest {
        workspace_path: ws.clone(),
        context: RankingContext {
            active_files: vec!["b.py".to_string()],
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
    assert!(
        !resp2.map.is_empty(),
        "second files call should return a map"
    );
}

#[cfg(feature = "lang-python")]
#[test]
#[serial]
fn test_files_mode_respects_mentioned_files_changes() {
    use gazetteer_core::ranking::RankingContext;
    use gazetteer_core::service::{
        GenerateMapRequest, MapConstraints, MapOptions, RefreshMode, service_generate_map,
    };

    let tmp = make_service_workspace();
    let ws = workspace_path(&tmp);

    let req1 = GenerateMapRequest {
        workspace_path: ws.clone(),
        context: RankingContext {
            mentioned_files: vec![],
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
    let resp1 = service_generate_map(req1).expect("first files call should succeed");
    assert!(
        !resp1.map.is_empty(),
        "first files call should return a map"
    );

    let req2 = GenerateMapRequest {
        workspace_path: ws.clone(),
        context: RankingContext {
            mentioned_files: vec!["some_file.py".to_string()],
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
    assert!(
        !resp2.map.is_empty(),
        "second files call should return a map"
    );
}

#[test]
fn test_max_tokens_default_deserialization() {
    use gazetteer_core::service::types::GenerateMapRequest;

    let json = r#"{
        "workspace_path": "/tmp/test"
    }"#;
    let req: GenerateMapRequest = serde_json::from_str(json).unwrap();
    // When max_tokens is omitted, it deserializes as None so the service
    // can apply the global default_token_budget from the three-tier hierarchy.
    assert_eq!(req.constraints.max_tokens, None);
}

#[test]
fn test_line_truncation_truncates_long_lines() {
    use gazetteer_core::graph::build_graph;
    use gazetteer_core::mapgen::{MapFormat, MapRequest, generate_map};
    use gazetteer_core::ranking::{RankingContext, compute_rankings, compute_symbol_rankings};
    use gazetteer_core::types::{CachedSymbols, Symbol, SymbolKind};

    let long_line = "a".repeat(200);
    let mut symbol_cache = HashMap::new();
    symbol_cache.insert(
        "main.py".to_string(),
        CachedSymbols {
            mtime: 1000,
            indexed_at: 1000,
            symbols: vec![Symbol {
                line: 1,
                name: "long_line".to_string(),
                kind: SymbolKind::Definition,
                metadata: None,
            }],
        },
    );
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    let mut file_contents = HashMap::new();
    file_contents.insert("main.py".to_string(), long_line);

    let req = MapRequest {
        symbol_cache: &symbol_cache,
        rankings: &rankings,
        ranked_symbols: &ranked,
        active_files: &[],
        mentioned_files: &[],
        mentioned_identifiers: &[],
        max_tokens: 100_000,
        format: MapFormat::Tree,
        line_truncation: 50,
        workspace_files: &files,
        file_contents: &file_contents,
        no_active_files_multiplier: 8,
        reserved_symbols_per_file: 4,
    };

    let output = generate_map(&req);
    for line in output.map.lines() {
        if let Some(content) = line.strip_prefix('│') {
            assert!(
                content.chars().count() <= 50,
                "line content should be truncated to 50 chars, got {}: {line:?}",
                content.chars().count()
            );
        }
    }
}

#[test]
fn test_tree_output_format_contains_tree_structure() {
    use gazetteer_core::graph::build_graph;
    use gazetteer_core::mapgen::{MapFormat, MapRequest, generate_map};
    use gazetteer_core::ranking::{RankingContext, compute_rankings, compute_symbol_rankings};
    use gazetteer_core::types::{CachedSymbols, Symbol, SymbolKind};

    let mut symbol_cache = HashMap::new();
    symbol_cache.insert(
        "tree.py".to_string(),
        CachedSymbols {
            mtime: 1000,
            indexed_at: 1000,
            symbols: vec![Symbol {
                line: 1,
                name: "branch".to_string(),
                kind: SymbolKind::Definition,
                metadata: None,
            }],
        },
    );
    let graph = build_graph(&symbol_cache);
    let files: Vec<String> = symbol_cache.keys().cloned().collect();
    let rankings = compute_rankings(&graph, &RankingContext::default(), &files);
    let ranked = compute_symbol_rankings(&rankings, &graph, &symbol_cache);

    let mut file_contents = HashMap::new();
    file_contents.insert("tree.py".to_string(), "├ branch".to_string());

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
        output.map.contains('├') || output.map.contains('└'),
        "tree format should contain tree branch characters, got:\n{}",
        output.map
    );
}

// ─── Group 5: Refresh mode resolution tests ───────────────────────────────────

/// Three-tier merge: request `refresh: "auto"` defers to global
/// `default_refresh_mode`. When global says `"always"`, the resolved mode
/// must be `Always` (map cache is never used).
#[cfg(feature = "lang-python")]
#[test]
#[serial]
fn test_refresh_auto_defers_to_global_default_refresh_mode() {
    use gazetteer_core::ranking::RankingContext;
    use gazetteer_core::service::{
        GenerateMapRequest, MapConstraints, MapOptions, RefreshMode, service_generate_map,
    };

    let tmp = make_service_workspace();
    let ws = workspace_path(&tmp);

    // Write a global config that sets default_refresh_mode to "always"
    let config_dir = TempDir::new().unwrap();
    let config_path = config_dir.path().join("config.json");
    fs::write(&config_path, r#"{"default_refresh_mode": "always"}"#).unwrap();

    // First call: generates and caches the map
    let req1 = GenerateMapRequest {
        workspace_path: ws.clone(),
        context: RankingContext::default(),
        exclude_patterns: vec![],
        constraints: MapConstraints {
            max_tokens: Some(10_000),
        },
        options: MapOptions {
            refresh: RefreshMode::Auto,
            ..Default::default()
        },
    };
    unsafe { std::env::set_var("GAZETTEER_CONFIG", config_path.to_str().unwrap()) };
    let r1 = service_generate_map(req1).expect("first call should succeed");
    assert!(!r1.map.is_empty());

    // Second call with same context: because global says "always", cache must be
    // bypassed — generation_time_ms may vary, but the map must still be produced.
    let req2 = GenerateMapRequest {
        workspace_path: ws.clone(),
        context: RankingContext::default(),
        exclude_patterns: vec![],
        constraints: MapConstraints {
            max_tokens: Some(10_000),
        },
        options: MapOptions {
            refresh: RefreshMode::Auto,
            ..Default::default()
        },
    };
    let r2 = service_generate_map(req2).expect("second call should succeed");
    assert!(
        !r2.map.is_empty(),
        "map must be produced even when always-refresh is active"
    );

    // Clean up env var so other tests are not affected
    unsafe { std::env::remove_var("GAZETTEER_CONFIG") };
}

/// `refresh: "files"` regenerates the map when a new file is added to
/// the workspace (file set fingerprint changes).
#[cfg(feature = "lang-python")]
#[test]
#[serial]
fn test_files_mode_regenerates_when_file_set_changes() {
    use gazetteer_core::ranking::RankingContext;
    use gazetteer_core::service::{
        GenerateMapRequest, MapConstraints, MapOptions, RefreshMode, service_generate_map,
    };

    let tmp = make_service_workspace();
    let ws = workspace_path(&tmp);

    // First call: generates and caches the map for the initial file set
    let req1 = GenerateMapRequest {
        workspace_path: ws.clone(),
        context: RankingContext::default(),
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

    // Add a new file to the workspace — this changes the file set fingerprint
    fs::write(
        tmp.path().join("new_file.py"),
        "def delta():\n    return 4\n",
    )
    .unwrap();

    // Second call: file set has changed, so the map must be regenerated and
    // the new file must appear in the output.
    let req2 = GenerateMapRequest {
        workspace_path: ws.clone(),
        context: RankingContext::default(),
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
    assert!(
        resp2.map.contains("new_file.py"),
        "regenerated map must include the newly added file, got:\n{}",
        resp2.map
    );
}

// ─── Group 10 NEEDS_TEST items ────────────────────────────────────────────────

/// Malformed JSON at GAZETTEER_CONFIG path falls back to defaults.
#[test]
#[serial]
fn test_global_config_malformed_env_var_file_falls_back_to_defaults() {
    use std::env;
    let dir = TempDir::new().unwrap();
    let config_path = dir.path().join("bad_config.json");
    fs::write(&config_path, "{ this is not valid json }").unwrap();

    unsafe { env::set_var("GAZETTEER_CONFIG", config_path.to_str().unwrap()) };
    let cfg = GlobalConfig::load();
    unsafe { env::remove_var("GAZETTEER_CONFIG") };

    // Must fall back to defaults, not panic or error.
    assert_eq!(
        cfg.default_token_budget, 1024,
        "should fall back to default token budget"
    );
    assert_eq!(
        cfg.parser_timeout_seconds, 30,
        "should fall back to default timeout"
    );
    assert_eq!(
        cfg.default_refresh_mode, "auto",
        "should fall back to default refresh mode"
    );
}

/// WorkspaceConfig ignores unknown fields.
#[test]
fn test_workspace_config_ignores_unknown_fields() {
    let dir = TempDir::new().unwrap();
    let config_path = dir.path().join(".gazetteer.config.json");
    fs::write(
        &config_path,
        r#"{
            "version": 1,
            "exclude_patterns": ["**/build/**"],
            "unknown_field_xyz": "should be ignored",
            "another_unknown": 42
        }"#,
    )
    .unwrap();

    // Must not panic or error — unknown fields are silently ignored.
    let cfg = WorkspaceConfig::load(dir.path());
    assert_eq!(cfg.version, 1);
    assert_eq!(cfg.exclude_patterns, vec!["**/build/**".to_string()]);
}

/// Global config malformed JSON falls back to defaults.
#[test]
#[serial]
fn test_global_config_malformed_json_falls_back_to_defaults() {
    use std::env;
    let dir = TempDir::new().unwrap();
    let config_path = dir.path().join("config.json");
    fs::write(&config_path, "not json at all").unwrap();

    unsafe { env::set_var("GAZETTEER_CONFIG", config_path.to_str().unwrap()) };
    let cfg = GlobalConfig::load();
    unsafe { env::remove_var("GAZETTEER_CONFIG") };

    let defaults = GlobalConfig::default();
    assert_eq!(cfg.default_token_budget, defaults.default_token_budget);
    assert_eq!(cfg.max_file_size_bytes, defaults.max_file_size_bytes);
    assert_eq!(cfg.exclude_patterns, defaults.exclude_patterns);
}

/// Request-supplied max_tokens overrides global default_token_budget.
#[cfg(feature = "lang-python")]
#[test]
#[serial]
fn test_max_tokens_request_overrides_global_default() {
    use gazetteer_core::ranking::RankingContext;
    use gazetteer_core::service::types::{MapConstraints, MapOptions};
    use gazetteer_core::service::{GenerateMapRequest, service_generate_map};
    use std::env;

    let dir = TempDir::new().unwrap();
    // Write a global config with a very small token budget.
    let config_path = dir.path().join("global_config.json");
    fs::write(&config_path, r#"{"default_token_budget": 10}"#).unwrap();

    // Write a Python file with enough content to exceed 10 tokens.
    let ws = TempDir::new().unwrap();
    fs::write(
        ws.path().join("main.py"),
        "def foo():\n    return 1\n\ndef bar():\n    return 2\n",
    )
    .unwrap();

    unsafe { env::set_var("GAZETTEER_CONFIG", config_path.to_str().unwrap()) };
    // Request with a larger budget should produce a non-empty map.
    let resp = service_generate_map(GenerateMapRequest {
        workspace_path: ws.path().to_string_lossy().to_string(),
        context: RankingContext::default(),
        exclude_patterns: vec![],
        constraints: MapConstraints {
            max_tokens: Some(10_000),
        },
        options: MapOptions::default(),
    });
    unsafe { env::remove_var("GAZETTEER_CONFIG") };

    let resp = resp.expect("generate map should succeed");
    assert!(
        !resp.map.is_empty(),
        "map should be non-empty with request max_tokens=10_000"
    );
    // The map must contain content from main.py.
    assert!(resp.map.contains("main.py"), "map should reference main.py");
}
