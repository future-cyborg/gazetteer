//! Service-level tests proving client-supplied file paths are normalized to the
//! same forward-slash form as cache keys, so `\`-separated (Windows-style) paths
//! reach the same cache entries and ranking boosts as `/`-separated ones.
#![cfg(feature = "lang-python")]

use gazetteer_core::ranking::RankingContext;
use gazetteer_core::service::{
    ClearCacheRequest, ClearScope, GenerateMapRequest, GetCacheStatusRequest,
    IndexRepositoryRequest, MapConstraints, MapOptions, service_clear_cache, service_generate_map,
    service_get_cache_status, service_index_repository,
};
use tempfile::TempDir;

// ─── Helpers ──────────────────────────────────────────────────────────────────

/// `pkg/caller.py` references `compute_value`, which is defined in
/// `pkg/callee.py`, so the graph has a `caller -> callee` edge. Activating or
/// mentioning `caller` therefore boosts `callee`.
fn make_workspace() -> TempDir {
    let tmp = TempDir::new().unwrap();
    std::fs::create_dir_all(tmp.path().join("pkg")).unwrap();
    std::fs::write(
        tmp.path().join("pkg").join("caller.py"),
        "from pkg.callee import compute_value\n\ndef run_everything():\n    return compute_value()\n",
    )
    .unwrap();
    std::fs::write(
        tmp.path().join("pkg").join("callee.py"),
        "def compute_value():\n    return 42\n",
    )
    .unwrap();
    std::fs::write(tmp.path().join("main.py"), "def main():\n    return 0\n").unwrap();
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

/// Generate a map with the given context and return `(path, rank)` for every
/// included file, sorted by path, so runs can be compared for equality.
fn ranks_for_context(tmp: &TempDir, context: RankingContext) -> Vec<(String, f64)> {
    let resp = service_generate_map(GenerateMapRequest {
        workspace_path: workspace_path(tmp),
        context,
        exclude_patterns: vec![],
        constraints: MapConstraints {
            max_tokens: Some(4000),
        },
        options: MapOptions::default(),
    })
    .expect("generate_map should succeed");
    let mut ranks: Vec<(String, f64)> = resp
        .included_files
        .into_iter()
        .map(|f| (f.path, f.rank))
        .collect();
    ranks.sort_by(|a, b| a.0.cmp(&b.0));
    ranks
}

fn rank_of(ranks: &[(String, f64)], path: &str) -> f64 {
    ranks
        .iter()
        .find(|(p, _)| p == path)
        .unwrap_or_else(|| panic!("{path} missing from included files: {ranks:?}"))
        .1
}

fn symbol_entries(tmp: &TempDir) -> u64 {
    service_get_cache_status(GetCacheStatusRequest {
        workspace_path: workspace_path(tmp),
    })
    .expect("cache status should succeed")
    .symbols
    .entries
}

// ─── Tests ────────────────────────────────────────────────────────────────────

/// A `\`-separated `active_files` entry must produce the same ranking as the
/// `/`-separated form, and must actually boost the file it refers to.
#[test]
fn test_active_files_backslash_path_matches_forward_slash_path() {
    let tmp = make_workspace();
    index_workspace(&tmp);

    let baseline = ranks_for_context(&tmp, RankingContext::default());
    let forward = ranks_for_context(
        &tmp,
        RankingContext {
            active_files: vec!["pkg/caller.py".to_string()],
            ..Default::default()
        },
    );
    let backslash = ranks_for_context(
        &tmp,
        RankingContext {
            active_files: vec![r"pkg\caller.py".to_string()],
            ..Default::default()
        },
    );

    assert_eq!(
        backslash, forward,
        "backslash active_files must rank identically to forward-slash"
    );
    assert_ne!(
        rank_of(&forward, "pkg/callee.py"),
        rank_of(&baseline, "pkg/callee.py"),
        "activating caller.py must change callee.py's rank (fixture sanity check)"
    );
}

/// Same guarantee for `mentioned_files`.
#[test]
fn test_mentioned_files_backslash_path_matches_forward_slash_path() {
    let tmp = make_workspace();
    index_workspace(&tmp);

    let baseline = ranks_for_context(&tmp, RankingContext::default());
    let forward = ranks_for_context(
        &tmp,
        RankingContext {
            mentioned_files: vec!["pkg/caller.py".to_string()],
            ..Default::default()
        },
    );
    let backslash = ranks_for_context(
        &tmp,
        RankingContext {
            mentioned_files: vec![r"pkg\caller.py".to_string()],
            ..Default::default()
        },
    );

    assert_eq!(
        backslash, forward,
        "backslash mentioned_files must rank identically to forward-slash"
    );
    assert_ne!(
        rank_of(&forward, "pkg/callee.py"),
        rank_of(&baseline, "pkg/callee.py"),
        "mentioning caller.py must change callee.py's rank (fixture sanity check)"
    );
}

/// `ClearScope::File` with a `\`-separated path must delete the cache entry
/// stored under the forward-slash key.
#[test]
fn test_clear_cache_file_scope_backslash_path_clears_matching_entry() {
    let tmp = make_workspace();
    index_workspace(&tmp);
    assert_eq!(symbol_entries(&tmp), 3, "fixture should index 3 files");

    service_clear_cache(ClearCacheRequest {
        workspace_path: workspace_path(&tmp),
        scope: ClearScope::File,
        file_path: Some(r"pkg\callee.py".to_string()),
    })
    .expect("clear file should succeed");

    assert_eq!(
        symbol_entries(&tmp),
        2,
        "backslash file_path must clear the pkg/callee.py entry"
    );
}
