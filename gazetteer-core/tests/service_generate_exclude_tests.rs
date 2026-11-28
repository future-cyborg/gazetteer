#![cfg(feature = "lang-python")]
/// Regression tests: request-level `exclude_patterns` on `service_generate_map` must
/// scope the request's view of the cache (graph, rankings, map, file list), not only
/// the write path. Persisted symbol rows must survive so later requests still hit.
use gazetteer_core::ranking::RankingContext;
use gazetteer_core::service::types::GenerateMapResponse;
use gazetteer_core::service::{
    GenerateMapRequest, MapConstraints, MapOptions, service_generate_map,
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

fn generate(tmp: &TempDir, exclude: &[&str]) -> GenerateMapResponse {
    service_generate_map(GenerateMapRequest {
        workspace_path: tmp.path().to_string_lossy().to_string(),
        context: RankingContext::default(),
        exclude_patterns: exclude.iter().map(|s| s.to_string()).collect(),
        constraints: MapConstraints {
            max_tokens: Some(4000),
        },
        options: MapOptions::default(),
    })
    .expect("generate_map should succeed")
}

fn included_paths(resp: &GenerateMapResponse) -> Vec<&str> {
    resp.included_files
        .iter()
        .map(|f| f.path.as_str())
        .collect()
}

fn rank_of(resp: &GenerateMapResponse, path: &str) -> f64 {
    resp.included_files
        .iter()
        .find(|f| f.path == path)
        .unwrap_or_else(|| panic!("{path} should be included"))
        .rank
}

// ─── Tests ────────────────────────────────────────────────────────────────────

#[test]
fn test_generate_without_excludes_includes_all_indexed_files() {
    let tmp = make_workspace();
    let resp = generate(&tmp, &[]);
    let paths = included_paths(&resp);
    assert!(paths.contains(&"main.py"), "main.py missing: {paths:?}");
    assert!(paths.contains(&"utils.py"), "utils.py missing: {paths:?}");
}

/// Regenerating against the same cache with an exclude pattern must drop the matching
/// file from the response while leaving the other file in place.
#[test]
fn test_generate_request_exclude_removes_file_from_cached_results() {
    let tmp = make_workspace();
    generate(&tmp, &[]); // warm the cache with both files

    let resp = generate(&tmp, &["utils.py"]);
    let paths = included_paths(&resp);
    assert!(
        !paths.contains(&"utils.py"),
        "excluded utils.py must not appear: {paths:?}"
    );
    assert!(paths.contains(&"main.py"), "main.py missing: {paths:?}");
}

/// Exclusion is request-scoped: the persisted row survives, so a later request without
/// the exclude gets the file back from cache (no reparse).
#[test]
fn test_excluded_file_returns_from_cache_on_next_unfiltered_request() {
    let tmp = make_workspace();
    generate(&tmp, &[]);
    generate(&tmp, &["utils.py"]);

    let resp = generate(&tmp, &[]);
    assert!(
        included_paths(&resp).contains(&"utils.py"),
        "utils.py should return once the exclude is dropped"
    );
    assert_eq!(
        resp.metadata.cache_hit_rate, 1.0,
        "utils.py row should still be cached (no reparse)"
    );
}

/// A file deleted from disk but still cached must not be resurrected into the response.
#[test]
fn test_deleted_cached_file_does_not_reappear() {
    let tmp = make_workspace();
    generate(&tmp, &[]);
    std::fs::remove_file(tmp.path().join("utils.py")).unwrap();

    let resp = generate(&tmp, &[]);
    let paths = included_paths(&resp);
    assert!(
        !paths.contains(&"utils.py"),
        "deleted utils.py must not reappear: {paths:?}"
    );
    assert!(paths.contains(&"main.py"), "main.py missing: {paths:?}");
}

/// Excluding a file must yield the same result as if that file never existed.
/// Guards against a stale graph/rankings cache keeping edges or nodes for the excluded file.
#[test]
fn test_exclude_matches_fresh_workspace_without_file() {
    // `.gazetteer.db*` is excluded in both runs so the SQLite WAL file (which can pass
    // traversal as a zero-filled text file while the cache is open) does not add a node.
    const CACHE_FILES: &str = ".gazetteer.db*";
    let excluded = make_workspace();
    generate(&excluded, &[CACHE_FILES]); // cache both files, building graph + rankings
    let resp_excluded = generate(&excluded, &["utils.py", CACHE_FILES]);

    let fresh = TempDir::new().unwrap();
    std::fs::write(
        fresh.path().join("main.py"),
        "def main():\n    result = helper()\n    return result\n",
    )
    .unwrap();
    let resp_fresh = generate(&fresh, &[CACHE_FILES]);

    let rank_excluded = rank_of(&resp_excluded, "main.py");
    let rank_fresh = rank_of(&resp_fresh, "main.py");
    assert!(
        (rank_excluded - rank_fresh).abs() < 1e-9,
        "main.py rank with utils.py excluded ({rank_excluded}) must match fresh workspace ({rank_fresh})"
    );
}

/// An excluded file with no graph edges leaves the graph fingerprint unchanged, but it is
/// still a ranking node. Rankings must be keyed on the file set too, or the excluded file's
/// stale rank leaks into the result.
#[test]
fn test_exclude_edgeless_file_matches_fresh_workspace_without_file() {
    const CACHE_FILES: &str = ".gazetteer.db*";
    let write_base = |dir: &TempDir| {
        std::fs::write(
            dir.path().join("main.py"),
            "def main():\n    result = helper()\n    return result\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("utils.py"),
            "def helper():\n    return 42\n\ndef other():\n    pass\n",
        )
        .unwrap();
    };

    let excluded = TempDir::new().unwrap();
    write_base(&excluded);
    // Unreferenced definitions: no edges in or out of this file.
    std::fs::write(
        excluded.path().join("notes.py"),
        "def lonely():\n    pass\n",
    )
    .unwrap();
    generate(&excluded, &[CACHE_FILES]); // cache all three files
    let resp_excluded = generate(&excluded, &["notes.py", CACHE_FILES]);

    let fresh = TempDir::new().unwrap();
    write_base(&fresh);
    let resp_fresh = generate(&fresh, &[CACHE_FILES]);

    assert!(
        !included_paths(&resp_excluded).contains(&"notes.py"),
        "excluded notes.py must not appear"
    );
    let rank_excluded = rank_of(&resp_excluded, "main.py");
    let rank_fresh = rank_of(&resp_fresh, "main.py");
    assert!(
        (rank_excluded - rank_fresh).abs() < 1e-9,
        "main.py rank with notes.py excluded ({rank_excluded}) must match fresh workspace ({rank_fresh})"
    );
}
