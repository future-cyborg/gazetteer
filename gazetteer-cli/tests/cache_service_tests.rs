/// Tests for the GetCacheStatus and ClearCache service commands.
use gazetteer_core::service::{
    ClearCacheRequest, ClearScope, GenerateMapRequest, GetCacheStatusRequest,
    IndexRepositoryRequest, MapConstraints, service_clear_cache, service_generate_map,
    service_get_cache_status, service_index_repository,
};
#[cfg(feature = "lang-python")]
use std::fs;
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

// ─── GetCacheStatus Tests ─────────────────────────────────────────────────────

#[test]
fn test_cache_status_returns_version() {
    let tmp = make_workspace();
    let req = GetCacheStatusRequest {
        workspace_path: workspace_path(&tmp),
    };

    let resp = service_get_cache_status(req).expect("cache status should succeed");
    assert_eq!(resp.version, gazetteer_core::types::CACHE_VERSION);
}

#[cfg(feature = "lang-python")]
#[test]
fn test_cache_status_after_indexing() {
    let tmp = make_workspace();
    let ws = workspace_path(&tmp);

    service_index_repository(IndexRepositoryRequest {
        workspace_path: ws.clone(),
        options: Default::default(),
    })
    .unwrap();

    let req = GetCacheStatusRequest { workspace_path: ws };
    let resp = service_get_cache_status(req).expect("cache status should succeed");
    assert!(
        resp.symbols.entries >= 1,
        "should have symbol cache entries after indexing"
    );
}

#[test]
fn test_cache_status_invalid_workspace() {
    let req = GetCacheStatusRequest {
        workspace_path: "/no/such/path".to_string(),
    };
    let err = service_get_cache_status(req).expect_err("should fail");
    assert_eq!(err.error.code, "INVALID_WORKSPACE");
}

#[test]
fn test_clear_cache_all() {
    let tmp = make_workspace();
    let ws = workspace_path(&tmp);

    // Index first to populate cache
    service_index_repository(IndexRepositoryRequest {
        workspace_path: ws.clone(),
        options: Default::default(),
    })
    .unwrap();

    // Clear all
    let resp = service_clear_cache(ClearCacheRequest {
        workspace_path: ws.clone(),
        scope: ClearScope::All,
        file_path: None,
    })
    .expect("clear should succeed");
    assert_eq!(resp.status, "ok");

    // Cache should be empty
    let status = service_get_cache_status(GetCacheStatusRequest { workspace_path: ws }).unwrap();
    assert_eq!(status.symbols.entries, 0, "symbols should be cleared");
}

#[test]
fn test_clear_cache_file_scope_requires_file_path() {
    let tmp = make_workspace();
    let err = service_clear_cache(ClearCacheRequest {
        workspace_path: workspace_path(&tmp),
        scope: ClearScope::File,
        file_path: None,
    })
    .expect_err("scope=file with no file_path should fail");
    assert_eq!(
        err.error.code, "INVALID_REQUEST",
        "should return INVALID_REQUEST when file_path is missing for scope=file"
    );
}

#[test]
fn test_clear_cache_invalid_workspace() {
    let err = service_clear_cache(ClearCacheRequest {
        workspace_path: "/no/such/path".to_string(),
        scope: ClearScope::All,
        file_path: None,
    })
    .expect_err("should fail");
    assert_eq!(err.error.code, "INVALID_WORKSPACE");
}

#[test]
fn test_cache_status_graph_has_built_at_field() {
    let tmp = make_workspace();
    let ws = workspace_path(&tmp);

    // Index to populate graph cache
    service_index_repository(IndexRepositoryRequest {
        workspace_path: ws.clone(),
        options: Default::default(),
    })
    .unwrap();

    // Generate map to populate graph
    service_generate_map(GenerateMapRequest {
        workspace_path: ws.clone(),
        context: Default::default(),
        exclude_patterns: vec![],
        constraints: MapConstraints {
            max_tokens: Some(10_000),
        },
        options: Default::default(),
    })
    .unwrap();

    let resp = service_get_cache_status(GetCacheStatusRequest { workspace_path: ws }).unwrap();
    // The graph status should serialize with `built_at`, not `oldest_entry`/`newest_entry`
    let json = serde_json::to_value(&resp).unwrap();
    assert!(
        json["graph"].get("built_at").is_some(),
        "graph should have built_at field"
    );
    assert!(
        json["graph"].get("oldest_entry").is_none(),
        "graph should NOT have oldest_entry"
    );
    assert!(
        json["rankings"].get("ranked_at").is_some(),
        "rankings should have ranked_at field"
    );
    assert!(
        json["rankings"].get("oldest_entry").is_none(),
        "rankings should NOT have oldest_entry"
    );
}

// ─── scope: "stale" removes deleted file entries ──────────────────────────────

#[cfg(feature = "lang-python")]
#[test]
fn test_clear_cache_stale_removes_deleted_file_entries() {
    let tmp = make_workspace();
    let ws = workspace_path(&tmp);

    // Index to populate symbols cache
    service_index_repository(IndexRepositoryRequest {
        workspace_path: ws.clone(),
        options: Default::default(),
    })
    .unwrap();

    let status_before = service_get_cache_status(GetCacheStatusRequest {
        workspace_path: ws.clone(),
    })
    .unwrap();
    assert!(
        status_before.symbols.entries >= 1,
        "should have symbols before stale clear"
    );

    // Delete one of the source files
    fs::remove_file(tmp.path().join("utils.py")).unwrap();

    // Clear stale entries
    let resp = service_clear_cache(ClearCacheRequest {
        workspace_path: ws.clone(),
        scope: ClearScope::Stale,
        file_path: None,
    })
    .expect("stale clear should succeed");
    assert_eq!(resp.status, "ok");

    // The deleted file's entry should be gone
    let status_after =
        service_get_cache_status(GetCacheStatusRequest { workspace_path: ws }).unwrap();
    assert!(
        status_after.symbols.entries < status_before.symbols.entries,
        "stale clear should remove the deleted file's symbol entry"
    );
}

// ─── scope: "stale" cascades to graph/rankings/maps ──────────────────────────

#[cfg(feature = "lang-python")]
#[test]
fn test_clear_cache_stale_cascades_to_downstream_caches() {
    let tmp = make_workspace();
    let ws = workspace_path(&tmp);

    // Index and generate map to populate all cache layers
    service_index_repository(IndexRepositoryRequest {
        workspace_path: ws.clone(),
        options: Default::default(),
    })
    .unwrap();
    service_generate_map(GenerateMapRequest {
        workspace_path: ws.clone(),
        context: Default::default(),
        exclude_patterns: vec![],
        constraints: MapConstraints {
            max_tokens: Some(10_000),
        },
        options: Default::default(),
    })
    .unwrap();

    let status_before = service_get_cache_status(GetCacheStatusRequest {
        workspace_path: ws.clone(),
    })
    .unwrap();
    assert!(
        status_before.graph.entries >= 1,
        "graph should be populated"
    );
    assert!(
        status_before.rankings.entries >= 1,
        "rankings should be populated"
    );
    assert!(status_before.maps.entries >= 1, "maps should be populated");

    // Delete a file so stale clear has something to remove
    fs::remove_file(tmp.path().join("utils.py")).unwrap();

    service_clear_cache(ClearCacheRequest {
        workspace_path: ws.clone(),
        scope: ClearScope::Stale,
        file_path: None,
    })
    .unwrap();

    let status_after =
        service_get_cache_status(GetCacheStatusRequest { workspace_path: ws }).unwrap();
    assert_eq!(
        status_after.graph.entries, 0,
        "stale clear should cascade to graph cache"
    );
    assert_eq!(
        status_after.rankings.entries, 0,
        "stale clear should cascade to rankings cache"
    );
    assert_eq!(
        status_after.maps.entries, 0,
        "stale clear should cascade to maps cache"
    );
}

// ─── scope: "file" removes specific file entry ───────────────────────────────

#[cfg(feature = "lang-python")]
#[test]
fn test_clear_cache_file_scope_removes_specific_file() {
    let tmp = make_workspace();
    let ws = workspace_path(&tmp);

    service_index_repository(IndexRepositoryRequest {
        workspace_path: ws.clone(),
        options: Default::default(),
    })
    .unwrap();

    let status_before = service_get_cache_status(GetCacheStatusRequest {
        workspace_path: ws.clone(),
    })
    .unwrap();
    assert!(
        status_before.symbols.entries >= 2,
        "should have at least 2 symbol entries"
    );

    // Clear just utils.py
    let resp = service_clear_cache(ClearCacheRequest {
        workspace_path: ws.clone(),
        scope: ClearScope::File,
        file_path: Some("utils.py".to_string()),
    })
    .expect("file scope clear should succeed");
    assert_eq!(resp.status, "ok");

    let status_after =
        service_get_cache_status(GetCacheStatusRequest { workspace_path: ws }).unwrap();
    assert_eq!(
        status_after.symbols.entries,
        status_before.symbols.entries - 1,
        "file scope clear should remove exactly one symbol entry"
    );
}

// ─── cache_path format ──────────────────────────────────────────────

#[test]
fn test_cache_status_cache_path_equals_workspace_dot_gazetteer_db() {
    let tmp = make_workspace();
    let ws = workspace_path(&tmp);

    let resp = service_get_cache_status(GetCacheStatusRequest {
        workspace_path: ws.clone(),
    })
    .expect("cache status should succeed");

    let expected = std::path::Path::new(&ws)
        .join(".gazetteer.db")
        .to_string_lossy()
        .to_string();
    assert_eq!(
        resp.cache_path, expected,
        "cache_path must equal {{workspace}}/.gazetteer.db (OS-native separator)"
    );
}

// ─── size_bytes > 0 after indexing ──────────────────────────────────

#[test]
fn test_cache_status_size_bytes_positive_after_indexing() {
    let tmp = make_workspace();
    let ws = workspace_path(&tmp);

    service_index_repository(IndexRepositoryRequest {
        workspace_path: ws.clone(),
        options: Default::default(),
    })
    .unwrap();

    let resp = service_get_cache_status(GetCacheStatusRequest { workspace_path: ws })
        .expect("cache status should succeed");

    assert!(resp.size_bytes > 0, "size_bytes must be > 0 after indexing");
}

// ─── ISO 8601 timestamps ────────────────────────────────────────────

fn is_iso8601(s: &Option<String>) -> bool {
    match s {
        None => true, // absent is acceptable when no entries
        Some(ts) => {
            // Must match ISO 8601 UTC format: "YYYY-MM-DDTHH:MM:SSZ"
            let bytes = ts.as_bytes();
            bytes.len() == 20
                && bytes[4] == b'-'
                && bytes[7] == b'-'
                && bytes[10] == b'T'
                && bytes[13] == b':'
                && bytes[16] == b':'
                && bytes[19] == b'Z'
                && ts[..4].chars().all(|c| c.is_ascii_digit())
                && ts[5..7].chars().all(|c| c.is_ascii_digit())
                && ts[8..10].chars().all(|c| c.is_ascii_digit())
        }
    }
}

fn is_timestamp_like(ts: &Option<String>) -> bool {
    match ts {
        None => false,
        Some(value) => !value.is_empty() && value.contains('T') && value.ends_with('Z'),
    }
}

#[test]
fn test_cache_status_timestamps_are_iso8601_after_indexing() {
    let tmp = make_workspace();
    let ws = workspace_path(&tmp);

    service_index_repository(IndexRepositoryRequest {
        workspace_path: ws.clone(),
        options: Default::default(),
    })
    .unwrap();

    let resp = service_get_cache_status(GetCacheStatusRequest { workspace_path: ws })
        .expect("cache status should succeed");

    assert!(
        is_iso8601(&resp.symbols.oldest_entry),
        "symbols.oldest_entry must be ISO 8601, got: {:?}",
        resp.symbols.oldest_entry
    );
    assert!(
        is_iso8601(&resp.symbols.newest_entry),
        "symbols.newest_entry must be ISO 8601, got: {:?}",
        resp.symbols.newest_entry
    );
}

#[test]
fn test_cache_status_built_at_is_iso8601() {
    let tmp = make_workspace();
    let ws = workspace_path(&tmp);

    service_index_repository(IndexRepositoryRequest {
        workspace_path: ws.clone(),
        options: Default::default(),
    })
    .unwrap();

    service_generate_map(GenerateMapRequest {
        workspace_path: ws.clone(),
        context: Default::default(),
        exclude_patterns: vec![],
        constraints: MapConstraints {
            max_tokens: Some(10_000),
        },
        options: Default::default(),
    })
    .unwrap();

    let resp = service_get_cache_status(GetCacheStatusRequest { workspace_path: ws }).unwrap();
    assert!(
        is_timestamp_like(&resp.graph.built_at),
        "graph.built_at must be ISO 8601-like, got: {:?}",
        resp.graph.built_at
    );
}

#[test]
fn test_cache_status_ranked_at_is_iso8601() {
    let tmp = make_workspace();
    let ws = workspace_path(&tmp);

    service_index_repository(IndexRepositoryRequest {
        workspace_path: ws.clone(),
        options: Default::default(),
    })
    .unwrap();

    service_generate_map(GenerateMapRequest {
        workspace_path: ws.clone(),
        context: Default::default(),
        exclude_patterns: vec![],
        constraints: MapConstraints {
            max_tokens: Some(10_000),
        },
        options: Default::default(),
    })
    .unwrap();

    let resp = service_get_cache_status(GetCacheStatusRequest { workspace_path: ws }).unwrap();
    assert!(
        is_timestamp_like(&resp.rankings.ranked_at),
        "rankings.ranked_at must be ISO 8601-like, got: {:?}",
        resp.rankings.ranked_at
    );
}

// ─── maps.entries after generate ────────────────────────────────────

#[test]
fn test_cache_status_maps_entries_after_generate_map() {
    let tmp = make_workspace();
    let ws = workspace_path(&tmp);

    // Before generate: maps should be empty
    let before = service_get_cache_status(GetCacheStatusRequest {
        workspace_path: ws.clone(),
    })
    .unwrap();
    assert_eq!(
        before.maps.entries, 0,
        "maps should be empty before generate"
    );

    // Generate map
    service_generate_map(GenerateMapRequest {
        workspace_path: ws.clone(),
        context: Default::default(),
        exclude_patterns: vec![],
        constraints: MapConstraints {
            max_tokens: Some(10_000),
        },
        options: Default::default(),
    })
    .unwrap();

    // After generate: maps should have at least one entry
    let after = service_get_cache_status(GetCacheStatusRequest {
        workspace_path: ws.clone(),
    })
    .unwrap();
    assert!(
        after.maps.entries >= 1,
        "maps.entries must be >= 1 after generate_map"
    );

    // newest_entry timestamp must be a valid ISO 8601 string
    assert!(
        is_iso8601(&after.maps.newest_entry),
        "maps.newest_entry must be ISO 8601, got: {:?}",
        after.maps.newest_entry
    );
}

// ─── scope: "all" clears graph, rankings, and maps ───────────────────────────

#[test]
fn test_clear_cache_all_clears_all_tables() {
    let tmp = make_workspace();
    let ws = workspace_path(&tmp);

    // Populate all cache layers
    service_index_repository(IndexRepositoryRequest {
        workspace_path: ws.clone(),
        options: Default::default(),
    })
    .unwrap();
    service_generate_map(GenerateMapRequest {
        workspace_path: ws.clone(),
        context: Default::default(),
        exclude_patterns: vec![],
        constraints: MapConstraints {
            max_tokens: Some(10_000),
        },
        options: Default::default(),
    })
    .unwrap();

    let status_before = service_get_cache_status(GetCacheStatusRequest {
        workspace_path: ws.clone(),
    })
    .unwrap();
    assert!(
        status_before.graph.entries >= 1,
        "graph should be populated before clear"
    );
    assert!(
        status_before.rankings.entries >= 1,
        "rankings should be populated before clear"
    );
    assert!(
        status_before.maps.entries >= 1,
        "maps should be populated before clear"
    );

    service_clear_cache(ClearCacheRequest {
        workspace_path: ws.clone(),
        scope: ClearScope::All,
        file_path: None,
    })
    .unwrap();

    let status_after =
        service_get_cache_status(GetCacheStatusRequest { workspace_path: ws }).unwrap();
    assert_eq!(
        status_after.symbols.entries, 0,
        "all clear should wipe symbols"
    );
    assert_eq!(status_after.graph.entries, 0, "all clear should wipe graph");
    assert_eq!(
        status_after.rankings.entries, 0,
        "all clear should wipe rankings"
    );
    assert_eq!(status_after.maps.entries, 0, "all clear should wipe maps");
}

#[test]
fn test_clear_cache_file_scope_nonexistent_file_succeeds_silently() {
    // scope:"file" with a file_path that was never indexed should succeed with
    // status "ok" and not return an error (DELETE on zero rows is a no-op).
    let tmp = make_workspace();
    let ws = workspace_path(&tmp);

    // Index so the workspace cache exists.
    service_index_repository(IndexRepositoryRequest {
        workspace_path: ws.clone(),
        options: Default::default(),
    })
    .unwrap();

    let resp = service_clear_cache(ClearCacheRequest {
        workspace_path: ws.clone(),
        scope: ClearScope::File,
        file_path: Some("does_not_exist.py".to_string()),
    })
    .expect("clearing a non-cached file should succeed silently");

    assert_eq!(resp.status, "ok");
    assert_eq!(resp.scope, "file");
}
