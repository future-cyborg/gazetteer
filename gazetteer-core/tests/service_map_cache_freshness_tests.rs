#![cfg(feature = "lang-python")]
/// Regression tests: the map, graph, and rankings caches must never serve content that no
/// longer matches the workspace, and must still hit when nothing relevant changed.
///
/// Cache hits and rebuilds are observed by planting a sentinel value into a cache row's
/// timestamp column before a second `generate` call. A hit leaves the sentinel in place;
/// a rebuild overwrites it with the current time.
use gazetteer_core::cache;
use gazetteer_core::graph::{build_graph, compute_symbols_fingerprint};
use gazetteer_core::ranking::RankingContext;
use gazetteer_core::service::{
    GenerateMapRequest, GenerateMapResponse, MapConstraints, MapOptions, RefreshMode,
    service_generate_map,
};
use gazetteer_core::types::CachedSymbols;
use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, SystemTime};
use tempfile::TempDir;

// ─── Helpers ──────────────────────────────────────────────────────────────────

const SENTINEL: i64 = 1;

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

fn ws(tmp: &TempDir) -> String {
    tmp.path().to_string_lossy().to_string()
}

/// Overwrite a workspace file and move its mtime forward by `step` minutes.
/// Using an explicit mtime instead of sleeping keeps the test deterministic at
/// second-granularity mtimes. Use a distinct `step` for each edit in a test.
fn edit(tmp: &TempDir, name: &str, content: &str, step: u64) {
    let path = tmp.path().join(name);
    std::fs::write(&path, content).unwrap();
    let mtime = SystemTime::now() + Duration::from_secs(60 * step);
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(mtime)
        .unwrap();
}

fn generate(tmp: &TempDir, refresh: RefreshMode, active: &[&str]) -> GenerateMapResponse {
    service_generate_map(GenerateMapRequest {
        workspace_path: ws(tmp),
        context: RankingContext {
            active_files: active.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        },
        exclude_patterns: vec![],
        constraints: MapConstraints {
            max_tokens: Some(10_000),
        },
        options: MapOptions {
            refresh,
            ..Default::default()
        },
    })
    .expect("generate_map should succeed")
}

fn auto(tmp: &TempDir) -> GenerateMapResponse {
    generate(tmp, RefreshMode::Auto, &[])
}

fn open_db(tmp: &TempDir) -> rusqlite::Connection {
    cache::open_cache(Path::new(&ws(tmp))).expect("cache should open")
}

/// Set `{table}.{column}` for this workspace's row to the sentinel value.
fn plant(tmp: &TempDir, table: &str, column: &str) {
    open_db(tmp)
        .execute(
            &format!("UPDATE {table} SET {column} = ?1 WHERE workspace_path = ?2"),
            rusqlite::params![SENTINEL, ws(tmp)],
        )
        .expect("planting sentinel should succeed");
}

fn stamp(tmp: &TempDir, table: &str, column: &str) -> i64 {
    open_db(tmp)
        .query_row(
            &format!("SELECT {column} FROM {table} WHERE workspace_path = ?1"),
            rusqlite::params![ws(tmp)],
            |row| row.get(0),
        )
        .expect("cache row should exist")
}

fn defined_line(resp: &GenerateMapResponse, name: &str) -> Option<u32> {
    resp.included_files
        .iter()
        .flat_map(|f| f.symbols.iter())
        .find(|s| s.name == name)
        .map(|s| s.line)
}

/// The graph currently in the cache, checked against a fresh build from the same symbols.
/// Returns the cached edges as `(from, to, identifier)` triples.
fn assert_cached_graph_is_current(tmp: &TempDir) -> Vec<(String, String, String)> {
    let conn = open_db(tmp);
    let symbols: HashMap<String, CachedSymbols> = cache::get_all_cached_symbols(&conn)
        .expect("symbols should load")
        .into_iter()
        .collect();
    let fp = compute_symbols_fingerprint(&symbols);
    let cached = cache::get_cached_graph(&conn, &ws(tmp), &fp)
        .expect("graph lookup should succeed")
        .expect("graph cache should hold a graph for the current symbols");

    let fresh = build_graph(&symbols);
    assert_eq!(
        cached.edges, fresh.edges,
        "cached graph edges must match a fresh build from the current sources"
    );
    cached
        .edges
        .iter()
        .map(|e| (e.from.clone(), e.to.clone(), e.identifier.clone()))
        .collect()
}

fn has_edge(edges: &[(String, String, String)], from: &str, to: &str, ident: &str) -> bool {
    edges
        .iter()
        .any(|(f, t, i)| f == from && t == to && i == ident)
}

// ─── Auto mode: map must reflect in-place source changes ──────────────────────

/// A signature edit that keeps the name and line number leaves file-level PageRank unchanged,
/// so the rankings fingerprint alone cannot detect it. The map must still show the new source.
#[test]
fn auto_mode_in_place_signature_edit_is_not_served_stale() {
    let tmp = make_workspace();
    let resp1 = auto(&tmp);
    assert!(resp1.map.contains("def helper():"), "{}", resp1.map);

    edit(
        &tmp,
        "utils.py",
        "def helper(x):\n    return 42\n\ndef other():\n    pass\n",
        1,
    );
    let resp2 = auto(&tmp);

    assert!(
        resp2.map.contains("def helper(x):"),
        "map must reflect the edited signature: {}",
        resp2.map
    );
    assert!(
        !resp2.map.contains("def helper():"),
        "map must not contain the stale signature: {}",
        resp2.map
    );
}

/// Inserting lines above a definition shifts its line number. The map's reported
/// definition line must follow the edit.
#[test]
fn auto_mode_line_shift_above_definition_updates_reported_line() {
    let tmp = make_workspace();
    let resp1 = auto(&tmp);
    assert_eq!(defined_line(&resp1, "helper"), Some(1));

    edit(
        &tmp,
        "utils.py",
        "# first added comment\n# second added comment\ndef helper():\n    return 42\n\ndef other():\n    pass\n",
        1,
    );
    let resp2 = auto(&tmp);

    assert_eq!(
        defined_line(&resp2, "helper"),
        Some(3),
        "helper moved to line 3 and the map must report it there"
    );
}

// ─── Graph cache: definitions of referenced names are part of the key ────────

/// Renaming a definition that another file references must drop the stale edge from the
/// cached graph.
#[test]
fn auto_mode_rename_of_referenced_definition_drops_stale_graph_edge() {
    let tmp = make_workspace();
    auto(&tmp);
    let before = assert_cached_graph_is_current(&tmp);
    assert!(
        has_edge(&before, "main.py", "utils.py", "helper"),
        "precondition: main.py should reference helper in utils.py: {before:?}"
    );

    edit(
        &tmp,
        "utils.py",
        "def renamed_helper():\n    return 42\n\ndef other():\n    pass\n",
        1,
    );
    auto(&tmp);
    let after = assert_cached_graph_is_current(&tmp);

    assert!(
        !after.iter().any(|(_, _, i)| i == "helper"),
        "no edge should still be labelled with the old name: {after:?}"
    );
}

/// A new file that only defines a name another file already references has no references
/// of its own. The graph must still gain an edge to it.
#[test]
fn auto_mode_new_defining_file_adds_graph_edge_for_existing_reference() {
    let tmp = make_workspace();
    auto(&tmp);
    let before = assert_cached_graph_is_current(&tmp);
    assert!(has_edge(&before, "main.py", "utils.py", "helper"));

    std::fs::write(tmp.path().join("extra.py"), "def helper():\n    return 7\n").unwrap();
    auto(&tmp);
    let after = assert_cached_graph_is_current(&tmp);

    assert!(
        has_edge(&after, "main.py", "extra.py", "helper"),
        "graph should gain main.py -> extra.py for helper: {after:?}"
    );
    assert!(
        has_edge(&after, "main.py", "utils.py", "helper"),
        "existing edge to utils.py must remain: {after:?}"
    );
}

// ─── Cache hit / miss behaviour ───────────────────────────────────────────────

/// Repeating an identical request with no workspace edits must hit the map cache.
#[test]
fn auto_mode_zero_edits_hits_map_cache() {
    let tmp = make_workspace();
    let resp1 = auto(&tmp);

    plant(&tmp, "maps", "generated_at");
    let resp2 = auto(&tmp);

    assert_eq!(resp1.map, resp2.map);
    assert_eq!(
        stamp(&tmp, "maps", "generated_at"),
        SENTINEL,
        "map cache must hit when nothing changed"
    );
}

/// A body-only edit with no definition-name or reference change must leave the graph and
/// rankings caches intact, while the map (which embeds source) is regenerated.
#[test]
fn auto_mode_body_only_edit_keeps_graph_and_rankings_cached_but_regenerates_map() {
    let tmp = make_workspace();
    auto(&tmp);

    plant(&tmp, "graph", "built_at");
    plant(&tmp, "rankings", "ranked_at");
    plant(&tmp, "maps", "generated_at");

    edit(
        &tmp,
        "utils.py",
        "def helper():\n    return 43\n\ndef other():\n    pass\n",
        1,
    );
    auto(&tmp);

    assert_eq!(
        stamp(&tmp, "graph", "built_at"),
        SENTINEL,
        "graph must not be rebuilt for a body-only edit"
    );
    assert_eq!(
        stamp(&tmp, "rankings", "ranked_at"),
        SENTINEL,
        "rankings must not be recomputed for a body-only edit"
    );
    assert_ne!(
        stamp(&tmp, "maps", "generated_at"),
        SENTINEL,
        "map must be regenerated because the source changed"
    );
}

// ─── Files refresh mode ───────────────────────────────────────────────────────

/// Files mode ignores active_files, so changing only the context must reuse the cached map.
#[test]
fn files_mode_active_files_change_still_reuses_cached_map() {
    let tmp = make_workspace();
    let resp1 = generate(&tmp, RefreshMode::Files, &[]);

    plant(&tmp, "maps", "generated_at");
    let resp2 = generate(&tmp, RefreshMode::Files, &["main.py"]);

    assert_eq!(resp1.map, resp2.map);
    assert_eq!(
        stamp(&tmp, "maps", "generated_at"),
        SENTINEL,
        "files mode must still hit the map cache when only active_files changed"
    );
}

/// Files mode must still notice a content edit, even though its file set is unchanged.
#[test]
fn files_mode_content_edit_regenerates_map() {
    let tmp = make_workspace();
    let resp1 = generate(&tmp, RefreshMode::Files, &[]);
    assert!(resp1.map.contains("def helper():"), "{}", resp1.map);

    plant(&tmp, "maps", "generated_at");
    edit(
        &tmp,
        "utils.py",
        "def helper(x):\n    return 42\n\ndef other():\n    pass\n",
        1,
    );
    let resp2 = generate(&tmp, RefreshMode::Files, &[]);

    assert!(
        resp2.map.contains("def helper(x):"),
        "files mode must reflect the edited source: {}",
        resp2.map
    );
    assert_ne!(
        stamp(&tmp, "maps", "generated_at"),
        SENTINEL,
        "files mode must regenerate the map after a content edit"
    );
}
