/// Service-level tests for cache clearing and cache status.
use gazetteer_core::service::{
    ClearCacheRequest, ClearScope, GetCacheStatusRequest, IndexRepositoryRequest,
    service_clear_cache, service_get_cache_status, service_index_repository,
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

fn index_workspace(tmp: &TempDir) {
    service_index_repository(IndexRepositoryRequest {
        workspace_path: workspace_path(tmp),
        options: Default::default(),
    })
    .expect("index should succeed");
}

// ─── Tests ────────────────────────────────────────────────────────────────────

#[test]
fn test_clear_cache_scope_field_in_response() {
    let tmp = make_workspace();
    index_workspace(&tmp);
    let resp = service_clear_cache(ClearCacheRequest {
        workspace_path: workspace_path(&tmp),
        scope: ClearScope::All,
        file_path: None,
    })
    .expect("clear all should succeed");
    assert_eq!(resp.scope, "all");

    let tmp = make_workspace();
    index_workspace(&tmp);
    let resp = service_clear_cache(ClearCacheRequest {
        workspace_path: workspace_path(&tmp),
        scope: ClearScope::Stale,
        file_path: None,
    })
    .expect("clear stale should succeed");
    assert_eq!(resp.scope, "stale");

    let tmp = make_workspace();
    index_workspace(&tmp);
    let resp = service_clear_cache(ClearCacheRequest {
        workspace_path: workspace_path(&tmp),
        scope: ClearScope::File,
        file_path: Some("utils.py".to_string()),
    })
    .expect("clear file should succeed");
    assert_eq!(resp.scope, "file");
}

#[test]
fn test_clear_cache_file_scope_nonexistent_file() {
    let tmp = make_workspace();
    index_workspace(&tmp);

    let resp = service_clear_cache(ClearCacheRequest {
        workspace_path: workspace_path(&tmp),
        scope: ClearScope::File,
        file_path: Some("does_not_exist.py".to_string()),
    })
    .expect("clearing a missing file should be a no-op");
    assert_eq!(resp.status, "ok");
}

#[test]
fn test_clear_cache_stale_no_deleted_files() {
    let tmp = make_workspace();
    index_workspace(&tmp);

    let resp = service_clear_cache(ClearCacheRequest {
        workspace_path: workspace_path(&tmp),
        scope: ClearScope::Stale,
        file_path: None,
    })
    .expect("clearing stale with no deletions should succeed");
    assert_eq!(resp.status, "ok");
}

// ─── Cache status tests ───────────────────────────────────────────────────────

/// Empty cache: symbols.oldest_entry and symbols.newest_entry must be null (not absent).
#[test]
fn test_cache_status_empty_symbols_timestamps_are_null() {
    let tmp = make_workspace();
    // Do NOT index — symbols table is empty.
    let resp = service_get_cache_status(GetCacheStatusRequest {
        workspace_path: workspace_path(&tmp),
    })
    .expect("cache status should succeed on empty cache");

    assert_eq!(resp.symbols.entries, 0);
    assert!(
        resp.symbols.oldest_entry.is_none(),
        "oldest_entry should be None when symbols table is empty"
    );
    assert!(
        resp.symbols.newest_entry.is_none(),
        "newest_entry should be None when symbols table is empty"
    );
}

/// After indexing, maps.oldest_entry must be a valid ISO 8601 string when maps.entries > 0.
#[test]
fn test_cache_status_maps_oldest_entry_is_iso8601_when_populated() {
    use gazetteer_core::service::{GenerateMapRequest, service_generate_map};

    let tmp = make_workspace();
    index_workspace(&tmp);
    // Generate a map so the maps table has an entry.
    service_generate_map(GenerateMapRequest {
        workspace_path: workspace_path(&tmp),
        context: Default::default(),
        exclude_patterns: vec![],
        constraints: Default::default(),
        options: Default::default(),
    })
    .expect("generate map should succeed");

    let resp = service_get_cache_status(GetCacheStatusRequest {
        workspace_path: workspace_path(&tmp),
    })
    .expect("cache status should succeed");

    assert!(
        resp.maps.entries > 0,
        "maps table should have at least one entry"
    );
    let oldest = resp
        .maps
        .oldest_entry
        .as_deref()
        .expect("oldest_entry should be Some");
    // ISO 8601 basic check: must contain 'T' and end with 'Z'.
    assert!(
        oldest.contains('T'),
        "oldest_entry should contain 'T': {oldest}"
    );
    assert!(
        oldest.ends_with('Z'),
        "oldest_entry should end with 'Z': {oldest}"
    );
}

/// open_cache creates the DB at {workspace}/.gazetteer.db.
#[test]
fn test_open_cache_creates_db_at_workspace_dot_gazetteer_db() {
    use gazetteer_core::cache;

    let tmp = TempDir::new().unwrap();
    let expected = tmp.path().join(".gazetteer.db");
    assert!(!expected.exists(), "DB should not exist before open_cache");

    cache::open_cache(tmp.path()).expect("open_cache should succeed");

    assert!(
        expected.exists(),
        "DB should be created at {{workspace}}/.gazetteer.db"
    );
}

/// size_bytes is non-zero after indexing and reflects the DB file on disk.
/// The implementation also sums WAL/SHM auxiliary files when present.
#[test]
fn test_cache_status_size_bytes_nonzero_after_indexing() {
    let tmp = make_workspace();

    // Before indexing: DB is created but empty — size_bytes may be small but non-zero
    // (SQLite always writes a header page).
    let resp_empty = service_get_cache_status(GetCacheStatusRequest {
        workspace_path: workspace_path(&tmp),
    })
    .expect("cache status should succeed on fresh workspace");
    // DB file exists (created by open_cache), so size_bytes > 0.
    assert!(
        resp_empty.size_bytes > 0,
        "size_bytes should be > 0 even for empty DB"
    );

    index_workspace(&tmp);

    let resp = service_get_cache_status(GetCacheStatusRequest {
        workspace_path: workspace_path(&tmp),
    })
    .expect("cache status should succeed after indexing");

    // After indexing the DB must still be non-zero.
    assert!(
        resp.size_bytes > 0,
        "size_bytes should be > 0 after indexing"
    );
}

/// Gazetteer's own cache files (`.gazetteer.db` and its `-wal`/`-shm` siblings) live at
/// the workspace root. They are not source, so they must be out of scope: neither walked
/// nor counted in `files_scanned` or `files_skipped` (they would otherwise be NoParser skips).
#[cfg(feature = "lang-python")]
#[test]
fn test_index_stats_do_not_count_own_cache_files() {
    let tmp = make_workspace();
    // First run creates the real .gazetteer.db at the workspace root.
    index_workspace(&tmp);
    // Siblings SQLite creates while the cache is open.
    std::fs::write(tmp.path().join(".gazetteer.db-wal"), b"").unwrap();
    std::fs::write(tmp.path().join(".gazetteer.db-shm"), b"").unwrap();
    assert!(tmp.path().join(".gazetteer.db").exists());

    let resp = service_index_repository(IndexRepositoryRequest {
        workspace_path: workspace_path(&tmp),
        options: Default::default(),
    })
    .expect("index should succeed");
    let stats = resp.statistics;

    assert_eq!(stats.files_indexed, 2, "main.py and utils.py: {stats:?}");
    assert_eq!(
        stats.files_skipped, 0,
        "cache files must not be counted as skipped: {stats:?}"
    );
    assert_eq!(
        stats.files_scanned, 2,
        "cache files must not be counted as scanned: {stats:?}"
    );
}

/// The cache exclusion is anchored to the workspace root. A same-named file in a
/// subdirectory is an ordinary file and must still be counted as a NoParser skip.
#[cfg(feature = "lang-python")]
#[test]
fn test_index_cache_exclusion_is_anchored_to_workspace_root() {
    let tmp = make_workspace();
    index_workspace(&tmp);
    std::fs::create_dir(tmp.path().join("sub")).unwrap();
    std::fs::write(tmp.path().join("sub").join(".gazetteer.db"), b"not a cache").unwrap();

    let resp = service_index_repository(IndexRepositoryRequest {
        workspace_path: workspace_path(&tmp),
        options: Default::default(),
    })
    .expect("index should succeed");
    let stats = resp.statistics;

    assert_eq!(
        stats.files_skipped, 1,
        "sub/.gazetteer.db is a regular unparsed file and must be counted: {stats:?}"
    );
    assert_eq!(
        stats.files_scanned,
        stats.files_indexed + stats.files_skipped
    );
}
