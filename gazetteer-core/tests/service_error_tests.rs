/// Service-level error handling tests (Group 19).
use gazetteer_core::cache;
use gazetteer_core::service::{
    ClearCacheRequest, ClearScope, GenerateMapRequest, MapConstraints, service_clear_cache,
    service_generate_map,
};
use gazetteer_core::types::{Symbol, SymbolKind};
use serial_test::serial;
use std::env;
use std::fs;
use tempfile::TempDir;

// ─── Helpers ──────────────────────────────────────────────────────────────────

fn workspace_path(tmp: &TempDir) -> String {
    tmp.path().to_string_lossy().to_string()
}

struct EnvVarGuard {
    key: String,
    previous: Option<String>,
}

impl EnvVarGuard {
    fn set(key: &str, value: &str) -> Self {
        let previous = env::var(key).ok();
        unsafe { env::set_var(key, value) };
        Self {
            key: key.to_string(),
            previous,
        }
    }
}

impl Drop for EnvVarGuard {
    fn drop(&mut self) {
        if let Some(value) = &self.previous {
            unsafe { env::set_var(&self.key, value) };
        } else {
            unsafe { env::remove_var(&self.key) };
        }
    }
}

// ─── Tests ────────────────────────────────────────────────────────────────────

#[test]
#[serial]
fn test_io_error_response() {
    let tmp = TempDir::new().unwrap();
    let ws = tmp.path();

    // Configure cache path under this workspace.
    let cache_path = ws.join("cache.db");
    let conn = cache::open_cache_at(&cache_path).expect("cache should open");
    cache::put_cached_symbols(
        &conn,
        "good.py",
        1,
        "test-parser",
        &[Symbol {
            line: 1,
            name: "good".to_string(),
            kind: SymbolKind::Definition,
            metadata: None,
        }],
    )
    .unwrap();
    // Force DELETE to fail so clear_all returns an IO error.
    conn.execute_batch(
        "CREATE TRIGGER deny_delete_symbols BEFORE DELETE ON symbols\n         BEGIN\n             SELECT RAISE(ABORT, 'blocked');\n         END;",
    )
    .unwrap();
    drop(conn);

    let config_dir = TempDir::new().unwrap();
    let config_path = config_dir.path().join("global_config.json");
    fs::write(&config_path, r#"{"cache_directory":"cache.db"}"#).unwrap();
    let _guard = EnvVarGuard::set("GAZETTEER_CONFIG", config_path.to_str().unwrap());

    let err = service_clear_cache(ClearCacheRequest {
        workspace_path: workspace_path(&tmp),
        scope: ClearScope::All,
        file_path: None,
    })
    .expect_err("clear all should fail with IO_ERROR");

    assert_eq!(err.error.code, "IO_ERROR");
}

#[cfg(feature = "lang-python")]
#[test]
#[serial]
fn test_parser_success_false_file_skipped_others_continue() {
    let tmp = TempDir::new().unwrap();
    fs::write(tmp.path().join("good.py"), "def good():\n    return 1\n").unwrap();
    fs::write(tmp.path().join("bad.py"), "def bad(:\n    ???\n").unwrap();

    let resp = service_generate_map(GenerateMapRequest {
        workspace_path: workspace_path(&tmp),
        context: Default::default(),
        exclude_patterns: vec![],
        constraints: MapConstraints {
            max_tokens: Some(10_000),
        },
        options: Default::default(),
    })
    .expect("generate_map should succeed even with a bad file");

    let good_file = resp
        .included_files
        .iter()
        .find(|f| f.path == "good.py")
        .expect("good.py should be included");
    assert!(
        good_file.symbols.iter().any(|sym| sym.name == "good"),
        "good.py symbols should include 'good'"
    );
}

#[cfg(feature = "lang-python")]
#[test]
#[serial]
fn test_ranking_fallback_to_file_listing() {
    let tmp = TempDir::new().unwrap();
    fs::write(
        tmp.path().join("edge.py"),
        "def edge_case_aaaaaaaaaaaaaaaaaaaaaaaaaaaa():\n    return 0\n",
    )
    .unwrap();
    fs::write(tmp.path().join("empty.py"), "").unwrap();

    let resp = service_generate_map(GenerateMapRequest {
        workspace_path: workspace_path(&tmp),
        context: Default::default(),
        exclude_patterns: vec![],
        constraints: MapConstraints {
            max_tokens: Some(10_000),
        },
        options: Default::default(),
    })
    .expect("generate_map should succeed on edge-case workspace");

    assert!(
        resp.map.contains("edge.py") || resp.map.contains("empty.py"),
        "map should include workspace files"
    );
    assert!(resp.metadata.files_included >= 1, "should include files");
}

#[test]
#[serial]
fn test_invalid_workspace_returns_error() {
    let err = service_generate_map(GenerateMapRequest {
        workspace_path: "/no/such/workspace".to_string(),
        context: Default::default(),
        exclude_patterns: vec![],
        constraints: Default::default(),
        options: Default::default(),
    })
    .expect_err("invalid workspace should fail");

    assert_eq!(err.error.code, "INVALID_WORKSPACE");
}

#[test]
#[serial]
fn test_token_budget_too_small_returns_error() {
    let tmp = TempDir::new().unwrap();
    fs::write(tmp.path().join("main.py"), "def main():\n    return 1\n").unwrap();

    let err = service_generate_map(GenerateMapRequest {
        workspace_path: workspace_path(&tmp),
        context: Default::default(),
        exclude_patterns: vec![],
        constraints: MapConstraints {
            max_tokens: Some(50),
        },
        options: Default::default(),
    })
    .expect_err("token budget too small should fail");

    assert_eq!(err.error.code, "TOKEN_BUDGET_TOO_SMALL");
}
