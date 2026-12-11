#[cfg(feature = "lang-python")]
use gazetteer_core::service::IndexOptions;
/// Tests for the IndexRepository service command.
use gazetteer_core::service::{IndexRepositoryRequest, service_index_repository};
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

// ─── IndexRepository Tests ────────────────────────────────────────────────────

#[cfg(feature = "lang-python")]
#[test]
fn test_index_repository_returns_completed() {
    let tmp = make_workspace();
    let req = IndexRepositoryRequest {
        workspace_path: workspace_path(&tmp),
        options: Default::default(),
    };

    let resp = service_index_repository(req).expect("index should succeed");
    assert_eq!(resp.status, "completed");
    assert!(
        resp.statistics.files_indexed >= 1,
        "should index at least one file"
    );
    assert!(resp.statistics.total_symbols > 0, "should extract symbols");
}

#[test]
fn test_index_repository_duration_ms_positive() {
    let tmp = TempDir::new().unwrap();
    for file_idx in 0..50 {
        let mut content = String::new();
        for line_idx in 0..200 {
            content.push_str(&format!(
                "def func_{file_idx}_{line_idx}():\n    return {line_idx}\n\n"
            ));
        }
        fs::write(tmp.path().join(format!("file_{file_idx}.py")), content).unwrap();
    }

    let req = IndexRepositoryRequest {
        workspace_path: workspace_path(&tmp),
        options: Default::default(),
    };

    let resp = service_index_repository(req).expect("index should succeed");
    assert!(
        resp.statistics.duration_ms > 0,
        "duration_ms should be > 0, got {}",
        resp.statistics.duration_ms
    );
}

#[test]
fn test_index_repository_files_scanned_equals_sum() {
    let tmp = make_workspace();
    let req = IndexRepositoryRequest {
        workspace_path: workspace_path(&tmp),
        options: Default::default(),
    };

    let resp = service_index_repository(req).expect("index should succeed");
    let stats = resp.statistics;
    assert_eq!(
        stats.files_scanned,
        stats.files_indexed + stats.files_skipped,
        "files_scanned should equal indexed + skipped (files_cached ⊆ files_indexed)"
    );
}

#[test]
fn test_index_repository_invalid_workspace() {
    let req = IndexRepositoryRequest {
        workspace_path: "/no/such/path".to_string(),
        options: Default::default(),
    };

    let err = service_index_repository(req).expect_err("should fail");
    assert_eq!(err.error.code, "INVALID_WORKSPACE");
}

#[cfg(feature = "lang-python")]
#[test]
fn test_index_repository_force_reindex() {
    let tmp = make_workspace();
    let ws = workspace_path(&tmp);

    // First index
    let req1 = IndexRepositoryRequest {
        workspace_path: ws.clone(),
        options: Default::default(),
    };
    let r1 = service_index_repository(req1).unwrap();
    assert!(r1.statistics.files_indexed >= 1);

    // Second index without force — should use cache
    let req2 = IndexRepositoryRequest {
        workspace_path: ws.clone(),
        options: Default::default(),
    };
    let r2 = service_index_repository(req2).unwrap();
    // files_cached ⊆ files_indexed — cache hits still count toward files_indexed
    assert!(
        r2.statistics.files_indexed >= 1,
        "second run: cache hits count toward files_indexed"
    );
    assert!(
        r2.statistics.files_cached >= 1,
        "second run should have cache hits"
    );
    assert_eq!(
        r2.statistics.files_indexed, r2.statistics.files_cached,
        "on a warm run all indexed files are cache hits"
    );

    // Third index with force — should re-index
    let req3 = IndexRepositoryRequest {
        workspace_path: ws.clone(),
        options: IndexOptions {
            force_reindex: true,
            ..Default::default()
        },
    };
    let r3 = service_index_repository(req3).unwrap();
    assert!(
        r3.statistics.files_indexed >= 1,
        "force_reindex should re-index all files"
    );
}

#[cfg(feature = "lang-python")]
#[test]
fn test_index_repository_file_patterns_filtering() {
    let tmp = TempDir::new().unwrap();
    // Write one Python file and one Rust file
    fs::write(tmp.path().join("main.py"), "def main():\n    pass\n").unwrap();
    fs::write(tmp.path().join("lib.rs"), "fn lib() {}\n").unwrap();

    let req = IndexRepositoryRequest {
        workspace_path: workspace_path(&tmp),
        options: IndexOptions {
            file_patterns: vec!["**/*.py".to_string()],
            ..Default::default()
        },
    };

    let resp = service_index_repository(req).expect("index should succeed");
    assert_eq!(resp.status, "completed");
    // Only the Python file should be indexed; the Rust file should be skipped
    assert!(
        resp.statistics.files_indexed >= 1,
        "Python file should be indexed"
    );
    // files_scanned should include both files; files_skipped should include lib.rs
    assert!(
        resp.statistics.files_scanned >= 2,
        "both files should be scanned"
    );
    assert!(
        resp.statistics.files_skipped >= 1,
        "lib.rs should be skipped due to file_patterns filter"
    );
}

#[cfg(feature = "lang-python")]
#[test]
fn test_index_repository_exclude_patterns_filtering() {
    // Control workspace: only the in-scope file. The service creates `.gazetteer.db`
    // (plus WAL/SHM files) in the workspace, and those count as NoParser skips, so the
    // control run gives the baseline stats for that unavoidable overhead.
    let control = TempDir::new().unwrap();
    fs::create_dir(control.path().join("src")).unwrap();
    fs::write(
        control.path().join("src").join("main.py"),
        "def main():\n    pass\n",
    )
    .unwrap();

    // Test workspace: the same in-scope file, plus an excluded vendor file.
    let tmp = TempDir::new().unwrap();
    fs::create_dir(tmp.path().join("src")).unwrap();
    fs::create_dir(tmp.path().join("vendor")).unwrap();
    fs::write(
        tmp.path().join("src").join("main.py"),
        "def main():\n    pass\n",
    )
    .unwrap();
    fs::write(
        tmp.path().join("vendor").join("dep.py"),
        "def dep():\n    pass\n",
    )
    .unwrap();

    let options = || IndexOptions {
        exclude_patterns: vec!["vendor/**".to_string()],
        ..Default::default()
    };
    let control_resp = service_index_repository(IndexRepositoryRequest {
        workspace_path: workspace_path(&control),
        options: options(),
    })
    .expect("control index should succeed");
    let resp = service_index_repository(IndexRepositoryRequest {
        workspace_path: workspace_path(&tmp),
        options: options(),
    })
    .expect("index should succeed");
    assert_eq!(resp.status, "completed");
    // src/main.py should be indexed.
    assert!(
        resp.statistics.files_indexed >= 1,
        "src/main.py should be indexed"
    );
    // vendor/dep.py is excluded before it is considered for indexing, so it must have
    // no effect on the stats: they match the control workspace that lacks it.
    assert_eq!(
        resp.statistics.files_scanned, control_resp.statistics.files_scanned,
        "excluded vendor/dep.py must not be counted in files_scanned"
    );
    assert_eq!(
        resp.statistics.files_skipped, control_resp.statistics.files_skipped,
        "excluded vendor/dep.py must not be counted in files_skipped"
    );
}

#[test]
fn test_index_repository_errors_array_present_in_response() {
    // Verify that the `errors` field is always present in the statistics response
    // and serializes as a JSON array. The unit-level test
    // `test_indexer_skips_unreadable_file_and_continues` covers the populated case.
    let tmp = make_workspace();
    let req = IndexRepositoryRequest {
        workspace_path: workspace_path(&tmp),
        options: Default::default(),
    };

    let resp = service_index_repository(req).expect("index should succeed");
    assert_eq!(resp.status, "completed");
    // Serialize to JSON and verify the "errors" key is present as an array
    let json = serde_json::to_value(&resp).expect("response should serialize");
    assert!(
        json["statistics"]["errors"].is_array(),
        "statistics.errors should be a JSON array, got: {}",
        json["statistics"]["errors"]
    );
    // Each error entry (if any) must have "file" and "error" string fields
    for err in json["statistics"]["errors"].as_array().unwrap() {
        assert!(
            err["file"].is_string(),
            "each error must have a 'file' field"
        );
        assert!(
            err["error"].is_string(),
            "each error must have an 'error' field"
        );
    }
}

#[test]
#[cfg(unix)]
fn test_index_repository_per_file_error_populates_errors_field() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = TempDir::new().unwrap();
    // Write a readable Python file and an unreadable one
    fs::write(tmp.path().join("good.py"), "def good():\n    pass\n").unwrap();
    let bad_path = tmp.path().join("bad.py");
    fs::write(&bad_path, "def bad():\n    pass\n").unwrap();
    // Make bad.py unreadable
    fs::set_permissions(&bad_path, fs::Permissions::from_mode(0o000)).unwrap();

    let req = IndexRepositoryRequest {
        workspace_path: workspace_path(&tmp),
        options: Default::default(),
    };

    let resp = service_index_repository(req).expect("index should succeed overall");
    assert_eq!(resp.status, "completed");

    // Restore permissions so TempDir cleanup can delete the file
    fs::set_permissions(&bad_path, fs::Permissions::from_mode(0o644)).unwrap();

    // The unreadable file should appear in statistics.errors
    assert!(
        !resp.statistics.errors.is_empty(),
        "statistics.errors should be non-empty when a file cannot be read"
    );
    let err_entry = &resp.statistics.errors[0];
    assert!(
        !err_entry.file.is_empty(),
        "error entry 'file' field should be non-empty"
    );
    assert!(
        !err_entry.error.is_empty(),
        "error entry 'error' field should be non-empty"
    );
    // The errored file should be bad.py
    assert!(
        err_entry.file.contains("bad.py"),
        "error entry should reference bad.py, got: {}",
        err_entry.file
    );
}

/// Counter invariant on a warm run: files_scanned == files_indexed + files_skipped,
/// and files_indexed == files_cached (all indexed files are cache hits on second run).
#[cfg(feature = "lang-python")]
#[test]
fn test_index_repository_warm_run_invariant() {
    let tmp = make_workspace();
    let ws = workspace_path(&tmp);

    // Cold run — populate the cache
    let req1 = IndexRepositoryRequest {
        workspace_path: ws.clone(),
        options: Default::default(),
    };
    service_index_repository(req1).expect("cold index should succeed");

    // Warm run — all files should be served from cache
    let req2 = IndexRepositoryRequest {
        workspace_path: ws.clone(),
        options: Default::default(),
    };
    let r2 = service_index_repository(req2).expect("warm index should succeed");
    let stats = r2.statistics;

    assert_eq!(
        stats.files_scanned,
        stats.files_indexed + stats.files_skipped,
        "warm run: files_scanned must equal files_indexed + files_skipped: {stats:?}"
    );
    assert_eq!(
        stats.files_indexed, stats.files_cached,
        "warm run: all indexed files should be cache hits: {stats:?}"
    );
    assert!(
        stats.files_indexed >= 1,
        "warm run: at least one file should be indexed (from cache): {stats:?}"
    );
}
