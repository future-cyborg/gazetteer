/// Tests for the QuerySymbols service command.
use gazetteer_core::service::{
    IndexRepositoryRequest, QuerySymbolsRequest, SymbolQuery, service_index_repository,
    service_query_symbols,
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

// ─── QuerySymbols Tests ───────────────────────────────────────────────────────

#[cfg(feature = "lang-python")]
#[test]
fn test_query_symbols_finds_definition() {
    let tmp = make_workspace();
    let ws = workspace_path(&tmp);

    // Index first
    service_index_repository(IndexRepositoryRequest {
        workspace_path: ws.clone(),
        options: Default::default(),
    })
    .unwrap();

    let req = QuerySymbolsRequest {
        workspace_path: ws,
        query: SymbolQuery {
            symbol_name: Some("helper".to_string()),
            kind: Some("definition".to_string()),
            file_pattern: None,
        },
    };

    let resp = service_query_symbols(req).expect("query should succeed");
    assert!(!resp.results.is_empty(), "should find 'helper' definition");
    assert!(
        resp.results
            .iter()
            .any(|r| r.name == "helper" && r.kind == "definition")
    );
}

#[test]
fn test_query_symbols_empty_result_for_unknown() {
    let tmp = make_workspace();
    let ws = workspace_path(&tmp);

    service_index_repository(IndexRepositoryRequest {
        workspace_path: ws.clone(),
        options: Default::default(),
    })
    .unwrap();

    let req = QuerySymbolsRequest {
        workspace_path: ws,
        query: SymbolQuery {
            symbol_name: Some("nonexistent_symbol_xyz".to_string()),
            kind: None,
            file_pattern: None,
        },
    };

    let resp = service_query_symbols(req).expect("query should succeed");
    assert!(
        resp.results.is_empty(),
        "should return empty results for unknown symbol"
    );
}

#[test]
fn test_query_symbols_invalid_workspace() {
    let req = QuerySymbolsRequest {
        workspace_path: "/no/such/path".to_string(),
        query: SymbolQuery {
            symbol_name: None,
            kind: None,
            file_pattern: None,
        },
    };

    let err = service_query_symbols(req).expect_err("should fail");
    assert_eq!(err.error.code, "INVALID_WORKSPACE");
}

/// QuerySymbols response must use `file` field (not `file_path`).
#[cfg(feature = "lang-python")]
#[test]
fn test_query_symbols_response_has_file_path_field() {
    let tmp = make_workspace();
    let ws = workspace_path(&tmp);

    service_index_repository(IndexRepositoryRequest {
        workspace_path: ws.clone(),
        options: Default::default(),
    })
    .unwrap();

    let req = QuerySymbolsRequest {
        workspace_path: ws,
        query: SymbolQuery {
            symbol_name: Some("helper".to_string()),
            kind: Some("definition".to_string()),
            file_pattern: None,
        },
    };

    let resp = service_query_symbols(req).expect("query should succeed");
    assert!(!resp.results.is_empty(), "should find 'helper'");
    // Verify the field is named `file` in the serialized JSON output
    let json = serde_json::to_value(&resp).unwrap();
    let first = &json["results"][0];
    assert!(
        first.get("file").is_some(),
        "result should have 'file' field, got: {first}"
    );
    assert!(
        first.get("file_path").is_none(),
        "result must NOT have legacy 'file_path' field"
    );
}

/// file_pattern glob filter restricts results to matching files.
#[cfg(feature = "lang-python")]
#[test]
fn test_query_symbols_file_pattern_filter() {
    let tmp = make_workspace();
    let ws = workspace_path(&tmp);

    // Add a Rust file so we have two languages
    std::fs::write(tmp.path().join("lib.rs"), "fn rust_fn() {}\n").unwrap();

    service_index_repository(IndexRepositoryRequest {
        workspace_path: ws.clone(),
        options: Default::default(),
    })
    .unwrap();

    // Query with **/*.py pattern — should only return symbols from .py files
    let req = QuerySymbolsRequest {
        workspace_path: ws.clone(),
        query: SymbolQuery {
            symbol_name: None,
            kind: None,
            file_pattern: Some("**/*.py".to_string()),
        },
    };

    let resp = service_query_symbols(req).expect("query should succeed");
    assert!(!resp.results.is_empty(), "should find symbols in .py files");
    for result in &resp.results {
        assert!(
            result.file.ends_with(".py"),
            "file_pattern **/*.py should only return .py files, got: {}",
            result.file
        );
    }

    // Query with **/*.rs pattern — should only return symbols from .rs files
    let req_rs = QuerySymbolsRequest {
        workspace_path: ws,
        query: SymbolQuery {
            symbol_name: None,
            kind: None,
            file_pattern: Some("**/*.rs".to_string()),
        },
    };

    let resp_rs = service_query_symbols(req_rs).expect("query should succeed");
    for result in &resp_rs.results {
        assert!(
            result.file.ends_with(".rs"),
            "file_pattern **/*.rs should only return .rs files, got: {}",
            result.file
        );
    }
}

/// Kind filter alone (without symbol_name) restricts results by kind.
#[cfg(feature = "lang-python")]
#[test]
fn test_query_symbols_kind_filter_alone() {
    let tmp = make_workspace();
    let ws = workspace_path(&tmp);

    service_index_repository(IndexRepositoryRequest {
        workspace_path: ws.clone(),
        options: Default::default(),
    })
    .unwrap();

    // Filter by kind=definition only
    let req = QuerySymbolsRequest {
        workspace_path: ws.clone(),
        query: SymbolQuery {
            symbol_name: None,
            kind: Some("definition".to_string()),
            file_pattern: None,
        },
    };

    let resp = service_query_symbols(req).expect("query should succeed");
    assert!(!resp.results.is_empty(), "should find definition symbols");
    for result in &resp.results {
        assert_eq!(
            result.kind, "definition",
            "kind filter should only return definitions, got: {}",
            result.kind
        );
    }
}

/// Context field must be a non-empty code snippet.
#[cfg(feature = "lang-python")]
#[test]
fn test_query_symbols_context_is_nonempty_snippet() {
    let tmp = make_workspace();
    let ws = workspace_path(&tmp);

    service_index_repository(IndexRepositoryRequest {
        workspace_path: ws.clone(),
        options: Default::default(),
    })
    .unwrap();

    let req = QuerySymbolsRequest {
        workspace_path: ws,
        query: SymbolQuery {
            symbol_name: Some("helper".to_string()),
            kind: Some("definition".to_string()),
            file_pattern: None,
        },
    };

    let resp = service_query_symbols(req).expect("query should succeed");
    assert!(!resp.results.is_empty(), "should find 'helper'");
    for result in &resp.results {
        assert!(
            !result.context.is_empty(),
            "context field must be a non-empty code snippet"
        );
        // Context should contain actual code, not just a file:line fallback
        assert!(
            result.context.contains("def ") || result.context.contains("helper"),
            "context should contain code snippet, got: {:?}",
            result.context
        );
    }
}

/// Symbol metadata field is optional; when parsers don't populate it,
/// the field must be absent (not null) in the JSON response.
#[cfg(feature = "lang-python")]
#[test]
fn test_query_symbols_metadata_absent_when_not_populated() {
    let tmp = make_workspace();
    let ws = workspace_path(&tmp);

    service_index_repository(IndexRepositoryRequest {
        workspace_path: ws.clone(),
        options: Default::default(),
    })
    .unwrap();

    let req = QuerySymbolsRequest {
        workspace_path: ws,
        query: SymbolQuery {
            symbol_name: Some("helper".to_string()),
            kind: None,
            file_pattern: None,
        },
    };

    let resp = service_query_symbols(req).expect("query should succeed");
    assert!(!resp.results.is_empty());
    let json = serde_json::to_value(&resp).unwrap();
    let first = &json["results"][0];
    // When metadata is None, skip_serializing_if omits the key entirely
    if let Some(meta) = first.get("metadata") {
        assert!(
            !meta.is_null(),
            "metadata field must not be null when present"
        );
    }
    // file must always be present
    assert!(first.get("file").is_some());
}

/// All three query fields (symbol_name, kind, file_pattern) can be combined;
/// the result must satisfy all three constraints simultaneously.
#[cfg(feature = "lang-python")]
#[test]
fn test_query_symbols_combined_filters() {
    let tmp = make_workspace();
    let ws = workspace_path(&tmp);

    service_index_repository(IndexRepositoryRequest {
        workspace_path: ws.clone(),
        options: Default::default(),
    })
    .unwrap();

    // Ask for symbol_name="helper", kind="definition", file_pattern="utils.py"
    let req = QuerySymbolsRequest {
        workspace_path: ws,
        query: SymbolQuery {
            symbol_name: Some("helper".to_string()),
            kind: Some("definition".to_string()),
            file_pattern: Some("utils.py".to_string()),
        },
    };

    let resp = service_query_symbols(req).expect("combined query should succeed");
    // Must find exactly the helper definition in utils.py
    assert!(
        !resp.results.is_empty(),
        "combined filter should find helper definition in utils.py"
    );
    for result in &resp.results {
        assert!(
            result.file.ends_with("utils.py"),
            "file_pattern filter must restrict to utils.py, got: {}",
            result.file
        );
        assert_eq!(result.name, "helper", "symbol_name filter must match");
        assert_eq!(result.kind, "definition", "kind filter must match");
    }
}

/// All three query fields are optional; an empty query must return all indexed symbols.
#[cfg(feature = "lang-python")]
#[test]
fn test_query_symbols_all_fields_optional() {
    let tmp = make_workspace();
    let ws = workspace_path(&tmp);

    service_index_repository(IndexRepositoryRequest {
        workspace_path: ws.clone(),
        options: Default::default(),
    })
    .unwrap();

    // Empty query — no filters at all
    let req = QuerySymbolsRequest {
        workspace_path: ws,
        query: SymbolQuery {
            symbol_name: None,
            kind: None,
            file_pattern: None,
        },
    };

    let resp = service_query_symbols(req).expect("empty query should succeed");
    // Should return all symbols from both files (main, helper, other, plus references)
    assert!(
        resp.results.len() >= 3,
        "empty query should return all indexed symbols, got {}",
        resp.results.len()
    );
}
