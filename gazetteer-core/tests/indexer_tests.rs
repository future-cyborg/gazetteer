/// Workspace indexing and cache interaction tests.
use gazetteer_core::cache;
use gazetteer_core::indexer;
use gazetteer_core::parser::registry::ParserRegistry;
use gazetteer_core::traversal::FileMetadata;
use gazetteer_core::types::{IndexConfig, Symbol, SymbolKind};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

// ─── Helpers ──────────────────────────────────────────────────────────────────

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
}

#[allow(dead_code)]
fn fixture_path(name: &str) -> PathBuf {
    fixtures_dir().join(name)
}

#[allow(dead_code)]
fn fixture_content(name: &str) -> String {
    std::fs::read_to_string(fixture_path(name))
        .unwrap_or_else(|e| panic!("could not read fixture {name}: {e}"))
}

/// A fake FileMetadata that returns controlled sizes and content.
#[allow(dead_code)]
struct FakeFileMetadata {
    sizes: HashMap<PathBuf, u64>,
    contents: HashMap<PathBuf, String>,
    /// Default content for paths not in the map
    default_content: Option<String>,
}

#[allow(dead_code)]
impl FakeFileMetadata {
    fn new() -> Self {
        Self {
            sizes: HashMap::new(),
            contents: HashMap::new(),
            default_content: None,
        }
    }

    fn with_size(mut self, path: impl Into<PathBuf>, size: u64) -> Self {
        self.sizes.insert(path.into(), size);
        self
    }

    fn with_content(mut self, path: impl Into<PathBuf>, content: impl Into<String>) -> Self {
        let p = path.into();
        let c = content.into();
        self.sizes.insert(p.clone(), c.len() as u64);
        self.contents.insert(p, c);
        self
    }
}

#[allow(dead_code)]
impl FileMetadata for FakeFileMetadata {
    fn file_size(&self, path: &Path) -> std::io::Result<u64> {
        if let Some(&size) = self.sizes.get(path) {
            return Ok(size);
        }
        // Fall back to real filesystem
        Ok(std::fs::metadata(path)?.len())
    }

    fn read_to_string(&self, path: &Path) -> std::io::Result<String> {
        if let Some(content) = self.contents.get(path) {
            return Ok(content.clone());
        }
        if let Some(ref default) = self.default_content {
            return Ok(default.clone());
        }
        std::fs::read_to_string(path)
    }
}

// ─── Cache-hit / parser-not-called Tests ─────────────────────────────────────

/// Parser identity the default registry assigns to `.py` files.
#[cfg(feature = "lang-python")]
fn default_python_parser_id() -> String {
    ParserRegistry::new()
        .get_parser_for_extension("py")
        .expect("python parser must be registered")
        .parser_id()
        .to_string()
}

#[cfg(feature = "lang-python")]
#[test]
fn test_indexer_uses_cache_on_same_mtime() {
    // Given a file that has not changed (same mtime), the parser should NOT be called again.
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    // Create a real Python file
    let py_file = workspace.join("test.py");
    std::fs::write(&py_file, "def hello():\n    pass\n").unwrap();

    let conn = cache::open_memory_cache().unwrap();
    let config = IndexConfig::default();

    // Pre-populate cache with the current mtime
    let mtime = indexer::get_mtime(&py_file).unwrap();
    let symbols = vec![Symbol {
        line: 1,
        name: "hello".to_string(),
        kind: SymbolKind::Definition,
        metadata: None,
    }];
    let parser_id = default_python_parser_id();
    cache::put_cached_symbols(&conn, "test.py", mtime, &parser_id, &symbols).unwrap();

    // Build a registry with a counting parser
    let registry = ParserRegistry::new();
    // We can't easily inject a counting parser into the registry without refactoring,
    // so we verify indirectly: files_cached should be 1, files_indexed should be 1
    // (cache hits count toward files_indexed: files_cached ⊆ files_indexed).
    let meta = FakeFileMetadata::new();
    let stats = indexer::index_workspace(workspace, &config, &conn, &registry, &meta, false);

    assert_eq!(
        stats.files_cached, 1,
        "file should be served from cache, got stats: {stats:?}"
    );
    assert_eq!(
        stats.files_indexed, 1,
        "cache hit must count toward files_indexed (files_cached ⊆ files_indexed)"
    );
}

#[cfg(feature = "lang-python")]
#[test]
fn test_indexer_reindexes_on_changed_mtime() {
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    let py_file = workspace.join("test.py");
    std::fs::write(&py_file, "def hello():\n    pass\n").unwrap();

    let conn = cache::open_memory_cache().unwrap();
    let config = IndexConfig::default();

    // Pre-populate cache with a STALE mtime
    let stale_mtime = 1i64; // very old
    let symbols = vec![Symbol {
        line: 1,
        name: "old_hello".to_string(),
        kind: SymbolKind::Definition,
        metadata: None,
    }];
    cache::put_cached_symbols(&conn, "test.py", stale_mtime, "test-parser", &symbols).unwrap();

    let registry = ParserRegistry::new();
    let meta = FakeFileMetadata::new();
    let stats = indexer::index_workspace(workspace, &config, &conn, &registry, &meta, false);

    assert_eq!(
        stats.files_indexed, 1,
        "file should be re-indexed when mtime changed"
    );
    assert_eq!(stats.files_cached, 0, "cache should be stale");
}

#[cfg(feature = "lang-python")]
#[test]
fn test_indexer_force_reindex_ignores_cache() {
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    let py_file = workspace.join("test.py");
    std::fs::write(&py_file, "def hello():\n    pass\n").unwrap();

    let conn = cache::open_memory_cache().unwrap();
    let config = IndexConfig::default();

    // Pre-populate cache with current mtime
    let mtime = indexer::get_mtime(&py_file).unwrap();
    let symbols = vec![Symbol {
        line: 1,
        name: "hello".to_string(),
        kind: SymbolKind::Definition,
        metadata: None,
    }];
    cache::put_cached_symbols(
        &conn,
        py_file.to_str().unwrap(),
        mtime,
        "test-parser",
        &symbols,
    )
    .unwrap();

    let registry = ParserRegistry::new();
    let meta = FakeFileMetadata::new();
    // force_reindex = true
    let stats = indexer::index_workspace(workspace, &config, &conn, &registry, &meta, true);

    assert_eq!(stats.files_indexed, 1, "force_reindex should bypass cache");
}

#[test]
fn test_indexer_empty_workspace_does_not_panic() {
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    let conn = cache::open_memory_cache().unwrap();
    let config = IndexConfig::default();
    let registry = ParserRegistry::new();
    let meta = FakeFileMetadata::new();

    // Should not panic
    let stats = indexer::index_workspace(workspace, &config, &conn, &registry, &meta, false);
    assert_eq!(stats.files_indexed, 0);
    assert_eq!(stats.total_symbols, 0);
}

#[cfg(feature = "lang-python")]
#[test]
fn test_indexer_indexes_fixture_files() {
    let workspace = fixtures_dir();
    let conn = cache::open_memory_cache().unwrap();
    let config = IndexConfig::default();
    let registry = ParserRegistry::new();
    let meta = FakeFileMetadata::new();

    let stats = indexer::index_workspace(&workspace, &config, &conn, &registry, &meta, false);

    // Should index the Python files (main.py, utils.py, helpers.py, _internal.py, models*.py)
    assert!(
        stats.files_indexed >= 5,
        "should index at least 5 Python files, got {}",
        stats.files_indexed
    );
    assert!(
        stats.total_symbols > 0,
        "should extract symbols from Python files"
    );
}

#[cfg(feature = "lang-python")]
#[test]
fn test_indexer_indexes_python_file_with_one_long_outlier_line() {
    // Regression: a normal many-line Python file with one line over 500 chars must
    // still be indexed end-to-end (not dropped as minified).
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    let mut source = String::new();
    for i in 0..20 {
        source.push_str(&format!("def func_{i}(x):\n    return x + {i}\n"));
    }
    source.push_str(&format!("# {}\n", "x".repeat(600)));
    std::fs::write(workspace.join("module.py"), &source).unwrap();

    let conn = cache::open_memory_cache().unwrap();
    let config = IndexConfig::default();
    let registry = ParserRegistry::new();
    let meta = FakeFileMetadata::new();

    let stats = indexer::index_workspace(workspace, &config, &conn, &registry, &meta, false);

    assert_eq!(
        stats.files_indexed, 1,
        "module.py with one long outlier line must be indexed, got stats: {stats:?}"
    );
    assert!(
        stats.total_symbols > 0,
        "module.py must yield symbols despite one long outlier line, got stats: {stats:?}"
    );
}

#[cfg(feature = "lang-python")]
#[test]
fn test_cache_stores_symbols_after_indexing() {
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    let py_file = workspace.join("test.py");
    std::fs::write(&py_file, "def greet(name):\n    return f'hello {name}'\n").unwrap();

    let conn = cache::open_memory_cache().unwrap();
    let config = IndexConfig::default();
    let registry = ParserRegistry::new();
    let meta = FakeFileMetadata::new();

    indexer::index_workspace(workspace, &config, &conn, &registry, &meta, false);

    let mtime = indexer::get_mtime(&py_file).unwrap();
    let parser_id = default_python_parser_id();
    let cached = cache::get_cached_symbols(&conn, "test.py", mtime, &parser_id)
        .unwrap()
        .expect("symbols should be cached after indexing");

    assert!(
        !cached.symbols.is_empty(),
        "cached symbols should not be empty"
    );
    let def_names: Vec<&str> = cached
        .symbols
        .iter()
        .filter(|s| s.kind == SymbolKind::Definition)
        .map(|s| s.name.as_str())
        .collect();
    assert!(
        def_names.contains(&"greet"),
        "greet should be in cached symbols"
    );
}

// ─── Error Handling Tests ─────────────────────────────────────────────────────

/// Given a file that fails to read at index time, assert it is
/// skipped (files_skipped incremented) and does not halt indexing of other files.
#[cfg(feature = "lang-python")]
#[test]
fn test_indexer_skips_unreadable_file_and_continues() {
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    // Create two Python files
    let good_file = workspace.join("good.py");
    let bad_file = workspace.join("bad.py");
    std::fs::write(&good_file, "def good():\n    pass\n").unwrap();
    std::fs::write(&bad_file, "def bad():\n    pass\n").unwrap();

    let conn = cache::open_memory_cache().unwrap();
    let config = IndexConfig::default();
    let registry = ParserRegistry::new();

    // A meta that fails to read bad.py on the SECOND call (first call is traversal binary check,
    // second call is the indexer's actual read). We use a per-path call counter.
    struct CountingMeta {
        bad_path: PathBuf,
        call_counts: std::sync::Mutex<HashMap<PathBuf, usize>>,
    }
    impl FileMetadata for CountingMeta {
        fn file_size(&self, path: &Path) -> std::io::Result<u64> {
            Ok(std::fs::metadata(path)?.len())
        }
        fn read_to_string(&self, path: &Path) -> std::io::Result<String> {
            if path == self.bad_path {
                let mut counts = self.call_counts.lock().unwrap();
                let count = counts.entry(path.to_path_buf()).or_insert(0);
                *count += 1;
                if *count > 1 {
                    // Second call (indexer read) — simulate failure
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        "simulated read error",
                    ));
                }
            }
            std::fs::read_to_string(path)
        }
    }

    let meta = CountingMeta {
        bad_path: bad_file.clone(),
        call_counts: std::sync::Mutex::new(HashMap::new()),
    };

    let stats = indexer::index_workspace(workspace, &config, &conn, &registry, &meta, false);

    // good.py should be indexed, bad.py should be skipped due to read error
    assert_eq!(stats.files_indexed, 1, "good.py should be indexed");
    assert_eq!(
        stats.files_skipped, 1,
        "bad.py should be counted as skipped"
    );
    assert_eq!(stats.errors.len(), 1, "one error should be recorded");
    assert!(
        stats.errors[0].error.contains("simulated read error") || !stats.errors[0].error.is_empty(),
        "error message should be recorded"
    );
}

/// Counter invariant: files_scanned == files_indexed + files_skipped.
/// Also verifies files_cached ⊆ files_indexed: on a warm-cache second run,
/// files_indexed == files_cached (all indexed files were cache hits).
#[cfg(feature = "lang-python")]
#[test]
fn test_index_stats_invariant_scanned_equals_indexed_plus_skipped() {
    use gazetteer_core::cache;
    use gazetteer_core::indexer;
    use gazetteer_core::parser::registry::ParserRegistry;
    use gazetteer_core::types::IndexConfig;
    use tempfile::TempDir;

    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    // Two indexable Python files + one binary file (will be skipped by traversal)
    std::fs::write(workspace.join("a.py"), "def foo():\n    pass\n").unwrap();
    std::fs::write(workspace.join("b.py"), "def bar():\n    pass\n").unwrap();
    // A binary file: traversal will skip it
    std::fs::write(workspace.join("img.bin"), b"\x00\x01\x02\x03").unwrap();

    let conn = cache::open_memory_cache().unwrap();
    let config = IndexConfig::default();
    let registry = ParserRegistry::new();
    let meta = FakeFileMetadata::new();

    // First run: both .py files are freshly indexed
    let stats1 = indexer::index_workspace(workspace, &config, &conn, &registry, &meta, false);
    assert_eq!(
        stats1.files_scanned,
        stats1.files_indexed + stats1.files_skipped,
        "files_scanned must equal files_indexed + files_skipped (first run): {stats1:?}"
    );
    assert_eq!(stats1.files_indexed, 2, "both .py files should be indexed");
    assert_eq!(stats1.files_cached, 0, "no cache hits on first run");

    // Second run: both .py files are cache hits — files_cached ⊆ files_indexed
    let stats2 = indexer::index_workspace(workspace, &config, &conn, &registry, &meta, false);
    assert_eq!(
        stats2.files_scanned,
        stats2.files_indexed + stats2.files_skipped,
        "files_scanned must equal files_indexed + files_skipped (second run): {stats2:?}"
    );
    assert_eq!(
        stats2.files_indexed, 2,
        "both .py files should be counted as indexed (cache hits)"
    );
    assert_eq!(
        stats2.files_cached, 2,
        "both .py files should be cache hits"
    );
}

/// Files excluded by `.gitignore` or `exclude_patterns` are never considered for
/// indexing, so they must not inflate `files_scanned` or `files_skipped`. A real
/// skip (here: a too-large file) must still be counted.
#[cfg(feature = "lang-python")]
#[test]
fn test_index_stats_excluded_files_not_counted_as_scanned_or_skipped() {
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    std::fs::write(workspace.join(".gitignore"), "ignored/\n").unwrap();
    std::fs::write(workspace.join("a.py"), "def a():\n    pass\n").unwrap();
    std::fs::write(workspace.join("b.py"), "def b():\n    pass\n").unwrap();
    // Real skip: larger than max_file_size_bytes below, so counted in files_skipped.
    std::fs::write(
        workspace.join("large.py"),
        "def large():\n    pass\n# padding padding padding\n",
    )
    .unwrap();

    // Gitignored subtree with many files: none of them may be counted.
    std::fs::create_dir(workspace.join("ignored")).unwrap();
    for i in 0..10 {
        std::fs::write(
            workspace.join("ignored").join(format!("gen_{i}.py")),
            "def gen():\n    pass\n",
        )
        .unwrap();
    }

    // Excluded via exclude_patterns (no file on disk needed): must not be counted either.
    std::fs::create_dir(workspace.join("vendor")).unwrap();
    for i in 0..5 {
        std::fs::write(
            workspace.join("vendor").join(format!("dep_{i}.py")),
            "def dep():\n    pass\n",
        )
        .unwrap();
    }

    let conn = cache::open_memory_cache().unwrap();
    let config = IndexConfig {
        max_file_size_bytes: 32,
        exclude_patterns: vec!["vendor/**".to_string()],
        ..IndexConfig::default()
    };
    let registry = ParserRegistry::new();
    let meta = FakeFileMetadata::new();

    let stats = indexer::index_workspace(workspace, &config, &conn, &registry, &meta, false);

    assert_eq!(stats.files_indexed, 2, "a.py and b.py should be indexed");
    // Counted skips: large.py (TooLarge) and .gitignore itself (no parser for a
    // dotfile with no extension, a NoParser skip like any other unregistered file).
    // The 10 gitignored files and 5 excluded files contribute nothing.
    assert_eq!(
        stats.files_skipped, 2,
        "only real skips count (large.py, .gitignore), got: {stats:?}"
    );
    assert_eq!(
        stats.files_scanned, 4,
        "files_scanned = eligible files + counted skips, got: {stats:?}"
    );
    assert_eq!(
        stats.files_scanned,
        stats.files_indexed + stats.files_skipped,
        "files_scanned must equal files_indexed + files_skipped: {stats:?}"
    );
}

// ─── Non-tree-sitter languages: silently excluded, not indexed or errored ────

#[test]
fn test_index_workspace_does_not_index_files_with_no_registered_parser() {
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    // Real fixture files for languages with no tree-sitter grammar.
    for name in ["sample.sh", "sample.bash", "sample.erl", "sample.hrl"] {
        std::fs::copy(fixture_path(name), workspace.join(name))
            .unwrap_or_else(|e| panic!("could not copy fixture {name}: {e}"));
    }

    let conn = cache::open_memory_cache().unwrap();
    let config = IndexConfig::default();
    let registry = ParserRegistry::new();
    let meta = FakeFileMetadata::new();

    let stats = indexer::index_workspace(workspace, &config, &conn, &registry, &meta, false);
    assert_eq!(
        stats.files_indexed, 0,
        "files with no registered parser must not be indexed, got: {stats:?}"
    );
    // Same convention as any unregistered extension: traversal records them as
    // SkipReason::NoParser, counted in files_skipped. They are never errored.
    assert_eq!(
        stats.files_skipped, 4,
        "unregistered extensions are skipped as NoParser, got: {stats:?}"
    );
    assert!(
        stats.errors.is_empty(),
        "unregistered extensions must not produce errors, got: {stats:?}"
    );

    let cached: Vec<String> = cache::get_all_cached_symbols(&conn)
        .unwrap()
        .into_iter()
        .map(|(path, _)| path)
        .collect();
    for name in ["sample.sh", "sample.bash", "sample.erl", "sample.hrl"] {
        assert!(
            !cached.iter().any(|p| p == name),
            "{name} must not appear in the symbols cache, got: {cached:?}"
        );
    }
}

// ─── Parser-identity cache invalidation ──────────────────────────────────────

/// Test parser that reports a fixed language name and returns one definition
/// named `symbol`, so cached output reveals which parser produced it.
/// `id` overrides the parser identity (as a grammar upgrade would); `None` keeps
/// the default, which is the language name.
struct NamedParser {
    language: &'static str,
    symbol: &'static str,
    id: Option<&'static str>,
}

impl gazetteer_core::parser::Parser for NamedParser {
    fn language_name(&self) -> &str {
        self.language
    }

    fn parser_id(&self) -> &str {
        self.id.unwrap_or(self.language)
    }

    fn supported_extensions(&self) -> Vec<String> {
        vec!["foo".to_string()]
    }

    fn parse(&self, _code: &str, _file_path: &str) -> gazetteer_core::types::ParseResult {
        gazetteer_core::types::ParseResult {
            success: true,
            symbols: vec![Symbol {
                line: 1,
                name: self.symbol.to_string(),
                kind: SymbolKind::Definition,
                metadata: None,
            }],
            errors: vec![],
        }
    }
}

/// Changing the effective parser for an unchanged file (e.g. a `language_override`
/// added in config) must miss the symbols cache and reparse, not serve symbols
/// produced by the previous parser.
#[test]
fn test_parser_change_on_unchanged_file_invalidates_symbols_cache() {
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();
    let file = workspace.join("sample.foo");
    std::fs::write(&file, "anything\n").unwrap();
    let mtime = indexer::get_mtime(&file).unwrap();

    let conn = cache::open_memory_cache().unwrap();
    let config = IndexConfig::default();
    let meta = FakeFileMetadata::new();

    // First run: parser "alpha" indexes the file and populates the cache.
    let mut registry_a = ParserRegistry::new();
    registry_a.register(Box::new(NamedParser {
        language: "alpha",
        symbol: "from_alpha",
        id: None,
    }));
    indexer::index_workspace(workspace, &config, &conn, &registry_a, &meta, false);

    // Second run: same file, same mtime, but the effective parser is now "beta".
    let mut registry_b = ParserRegistry::new();
    registry_b.register(Box::new(NamedParser {
        language: "beta",
        symbol: "from_beta",
        id: None,
    }));
    let stats = indexer::index_workspace(workspace, &config, &conn, &registry_b, &meta, false);

    assert_eq!(
        stats.files_cached, 0,
        "parser change must not be served from cache: {stats:?}"
    );
    let cached = cache::get_cached_symbols(&conn, "sample.foo", mtime, "beta")
        .unwrap()
        .expect("reparsed symbols should be cached");
    let names: Vec<&str> = cached.symbols.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, vec!["from_beta"], "stale symbols served from cache");
}

/// Common case: an unchanged file with an unchanged parser still hits the cache.
#[test]
fn test_unchanged_parser_on_unchanged_file_hits_symbols_cache() {
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();
    std::fs::write(workspace.join("sample.foo"), "anything\n").unwrap();

    let conn = cache::open_memory_cache().unwrap();
    let config = IndexConfig::default();
    let meta = FakeFileMetadata::new();

    let mut registry = ParserRegistry::new();
    registry.register(Box::new(NamedParser {
        language: "alpha",
        symbol: "from_alpha",
        id: None,
    }));
    indexer::index_workspace(workspace, &config, &conn, &registry, &meta, false);
    let stats = indexer::index_workspace(workspace, &config, &conn, &registry, &meta, false);

    assert_eq!(stats.files_cached, 1, "unchanged parser should hit cache");
}

/// A grammar upgrade keeps the language name but changes the parser identity.
/// Cached symbols from the old grammar must not be reused.
#[test]
fn test_grammar_version_change_invalidates_symbols_cache() {
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();
    let file = workspace.join("sample.foo");
    std::fs::write(&file, "anything\n").unwrap();
    let mtime = indexer::get_mtime(&file).unwrap();

    let conn = cache::open_memory_cache().unwrap();
    let config = IndexConfig::default();
    let meta = FakeFileMetadata::new();

    let mut old_grammar = ParserRegistry::new();
    old_grammar.register(Box::new(NamedParser {
        language: "foo-lang",
        symbol: "from_grammar_v1",
        id: Some("foo-lang:grammar-v1"),
    }));
    indexer::index_workspace(workspace, &config, &conn, &old_grammar, &meta, false);

    let mut new_grammar = ParserRegistry::new();
    new_grammar.register(Box::new(NamedParser {
        language: "foo-lang",
        symbol: "from_grammar_v2",
        id: Some("foo-lang:grammar-v2"),
    }));
    let stats = indexer::index_workspace(workspace, &config, &conn, &new_grammar, &meta, false);

    assert_eq!(
        stats.files_cached, 0,
        "grammar change must reparse: {stats:?}"
    );
    let cached = cache::get_cached_symbols(&conn, "sample.foo", mtime, "foo-lang:grammar-v2")
        .unwrap()
        .expect("reparsed symbols should be cached under the new parser id");
    let names: Vec<&str> = cached.symbols.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, vec!["from_grammar_v2"]);
}

// ─── Parse timeout: cancelled parse is recorded as PARSE_TIMEOUT ─────────────

/// A parser whose cancellable parse always reports that it was cancelled, as a
/// parse that ran past its timeout does.
struct AlwaysCancelledParser;

impl gazetteer_core::parser::Parser for AlwaysCancelledParser {
    fn language_name(&self) -> &str {
        "always_cancelled"
    }

    fn supported_extensions(&self) -> Vec<String> {
        vec!["foo".to_string()]
    }

    fn parse(&self, _code: &str, _file_path: &str) -> gazetteer_core::types::ParseResult {
        gazetteer_core::types::ParseResult::error("unexpected uncancellable parse".to_string())
    }

    fn parse_cancellable(
        &self,
        _code: &str,
        _file_path: &str,
        _is_cancelled: &dyn Fn() -> bool,
    ) -> Option<gazetteer_core::types::ParseResult> {
        None
    }
}

/// When the parser reports cancellation, the file must be skipped with a
/// PARSE_TIMEOUT error and must NOT be retried via the regex fallback.
#[test]
fn test_cancelled_parse_is_recorded_as_parse_timeout_without_fallback() {
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();
    std::fs::write(workspace.join("sample.foo"), "def hello():\n    pass\n").unwrap();

    let conn = cache::open_memory_cache().unwrap();
    let config = IndexConfig {
        parse_timeout_ms: 1_000,
        ..IndexConfig::default()
    };
    let mut registry = ParserRegistry::new();
    registry.register(Box::new(AlwaysCancelledParser));
    let meta = FakeFileMetadata::new();

    let stats = indexer::index_workspace(workspace, &config, &conn, &registry, &meta, false);

    assert_eq!(stats.files_indexed, 0, "timed-out file must not be indexed");
    assert_eq!(stats.files_skipped, 1, "timed-out file must be skipped");
    assert_eq!(stats.errors.len(), 1, "exactly one error: {stats:?}");
    assert_eq!(stats.errors[0].error, "PARSE_TIMEOUT");
}

// ─── Indexing a caller-supplied traversal ───────────────────────────

/// Assert two runs produced the same counts and per-file errors. `duration_ms` is wall-clock
/// time and is not compared.
#[cfg(feature = "lang-python")]
fn assert_same_index_stats(
    expected: &gazetteer_core::types::IndexStats,
    actual: &gazetteer_core::types::IndexStats,
) {
    assert_eq!(
        actual.files_scanned, expected.files_scanned,
        "files_scanned"
    );
    assert_eq!(
        actual.files_indexed, expected.files_indexed,
        "files_indexed"
    );
    assert_eq!(actual.files_cached, expected.files_cached, "files_cached");
    assert_eq!(
        actual.files_skipped, expected.files_skipped,
        "files_skipped"
    );
    assert_eq!(
        actual.total_symbols, expected.total_symbols,
        "total_symbols"
    );
    let errors = |s: &gazetteer_core::types::IndexStats| -> Vec<(String, String)> {
        s.errors
            .iter()
            .map(|e| (e.file.clone(), e.error.clone()))
            .collect()
    };
    assert_eq!(errors(actual), errors(expected), "errors");
}

#[cfg(feature = "lang-python")]
#[test]
fn test_index_traversal_matches_index_workspace_stats() {
    use gazetteer_core::traversal::{RealFileMetadata, traverse_workspace};

    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    std::fs::write(workspace.join(".gitignore"), "ignored.py\n").unwrap();
    std::fs::write(workspace.join("ignored.py"), "def ignored():\n    pass\n").unwrap();
    std::fs::write(workspace.join("a.py"), "def a():\n    pass\n").unwrap();
    std::fs::write(workspace.join("b.py"), "class B:\n    pass\n").unwrap();
    // Non-UTF-8 content with a parseable extension: a Binary skip.
    std::fs::write(workspace.join("data.py"), [0xffu8, 0xfe, 0x00, 0x81]).unwrap();
    // No registered parser: a NoParser skip.
    std::fs::write(workspace.join("notes.txt"), "plain notes\n").unwrap();

    let config = IndexConfig::default();
    let registry = ParserRegistry::new();
    let meta = RealFileMetadata;

    // Cold run: the same traversal fed to the split entry point must match index_workspace.
    let direct_conn = cache::open_memory_cache().unwrap();
    let direct =
        indexer::index_workspace(workspace, &config, &direct_conn, &registry, &meta, false);

    let split_conn = cache::open_memory_cache().unwrap();
    let traversal = traverse_workspace(workspace, &config, &meta, false, |path| {
        registry.get_parser_for_path(path).is_some()
    });
    let split = indexer::index_traversal(
        workspace,
        &traversal,
        &config,
        &split_conn,
        &registry,
        &meta,
        false,
    );

    assert_eq!(
        direct.files_indexed, 2,
        "a.py and b.py should be indexed: {direct:?}"
    );
    assert_same_index_stats(&direct, &split);

    // Warm run on the same connections: cache hits must also agree.
    let direct_warm =
        indexer::index_workspace(workspace, &config, &direct_conn, &registry, &meta, false);
    let split_warm = indexer::index_traversal(
        workspace,
        &traversal,
        &config,
        &split_conn,
        &registry,
        &meta,
        false,
    );

    assert_eq!(
        direct_warm.files_cached, 2,
        "warm run should hit the cache for both files"
    );
    assert_same_index_stats(&direct_warm, &split_warm);
}
