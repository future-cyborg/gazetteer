use gazetteer_core::parser::Parser;
/// Parser registry and symbol extraction tests.
use gazetteer_core::parser::registry::ParserRegistry;
use gazetteer_core::traversal::FileMetadata;
#[cfg(feature = "lang-python")]
use gazetteer_core::types::Symbol;
use gazetteer_core::types::SymbolKind;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

// ─── Helpers ──────────────────────────────────────────────────────────────────

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
}

fn fixture_path(name: &str) -> PathBuf {
    fixtures_dir().join(name)
}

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

/// A counting parser that wraps a real parser and tracks invocation count.
#[allow(dead_code)]
struct CountingParser {
    inner: Box<dyn Parser>,
    call_count: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    extensions: Vec<&'static str>,
}

#[allow(dead_code)]
impl CountingParser {
    fn new(inner: Box<dyn Parser>) -> (Self, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        let count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        (
            Self {
                inner,
                call_count: count.clone(),
                extensions: vec![],
            },
            count,
        )
    }

    fn with_extensions(mut self, exts: Vec<&'static str>) -> Self {
        self.extensions = exts;
        self
    }
}

#[allow(dead_code)]
impl Parser for CountingParser {
    fn language_name(&self) -> &str {
        self.inner.language_name()
    }

    fn supported_extensions(&self) -> Vec<String> {
        self.extensions.iter().map(|e| (*e).to_string()).collect()
    }

    fn parse(&self, code: &str, file_path: &str) -> gazetteer_core::types::ParseResult {
        self.call_count
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.inner.parse(code, file_path)
    }
}

// ─── Symbol Extraction Tests ──────────────────────────────────────────────────

#[cfg(feature = "lang-python")]
#[test]
fn test_python_extracts_class_definition() {
    let registry = ParserRegistry::new();
    let path = fixture_path("utils.py");
    let parser = registry
        .get_parser_for_extension("py")
        .expect("python parser should be registered");

    let code = fixture_content("utils.py");
    let result = parser.parse(&code, path.to_str().unwrap());

    assert!(result.success, "parse should succeed");

    let defs: Vec<&Symbol> = result
        .symbols
        .iter()
        .filter(|s| s.kind == SymbolKind::Definition)
        .collect();

    let def_names: Vec<&str> = defs.iter().map(|s| s.name.as_str()).collect();
    assert!(
        def_names.contains(&"calculate_score"),
        "should extract calculate_score definition, got: {def_names:?}"
    );
    assert!(
        def_names.contains(&"format_output"),
        "should extract format_output definition"
    );
    assert!(
        def_names.contains(&"validate_input"),
        "should extract validate_input definition"
    );
}

#[cfg(feature = "lang-python")]
#[test]
fn test_python_extracts_function_line_numbers() {
    let registry = ParserRegistry::new();
    let parser = registry
        .get_parser_for_extension("py")
        .expect("python parser should be registered");

    let code = fixture_content("utils.py");
    let result = parser.parse(&code, "utils.py");

    assert!(result.success);

    // calculate_score is defined at line 4 in utils.py
    let calc = result
        .symbols
        .iter()
        .find(|s| s.name == "calculate_score" && s.kind == SymbolKind::Definition);
    assert!(calc.is_some(), "calculate_score definition not found");
    let calc = calc.unwrap();
    assert_eq!(
        calc.line, 4,
        "calculate_score should be at line 4, got {}",
        calc.line
    );
}

#[cfg(feature = "lang-python")]
#[test]
fn test_python_extracts_references() {
    let registry = ParserRegistry::new();
    let parser = registry
        .get_parser_for_extension("py")
        .expect("python parser should be registered");

    let code = fixture_content("main.py");
    let result = parser.parse(&code, "main.py");

    assert!(result.success);

    let refs: Vec<&Symbol> = result
        .symbols
        .iter()
        .filter(|s| s.kind == SymbolKind::Reference)
        .collect();

    let ref_names: Vec<&str> = refs.iter().map(|s| s.name.as_str()).collect();
    // main.py calls calculate_score, format_output, validate_input, log_message, retry
    assert!(
        ref_names.contains(&"calculate_score"),
        "should have calculate_score reference, got: {ref_names:?}"
    );
    assert!(
        ref_names.contains(&"validate_input"),
        "should have validate_input reference"
    );
}

#[cfg(feature = "lang-python")]
#[test]
fn test_python_extracts_class_definition_from_models() {
    let registry = ParserRegistry::new();
    let parser = registry
        .get_parser_for_extension("py")
        .expect("python parser should be registered");

    let code = fixture_content("models.py");
    let result = parser.parse(&code, "models.py");

    assert!(result.success);

    let class_def = result
        .symbols
        .iter()
        .find(|s| s.name == "DataModel" && s.kind == SymbolKind::Definition);
    assert!(class_def.is_some(), "DataModel class definition not found");
}

#[test]
fn test_unknown_extension_uses_regex_fallback() {
    let registry = ParserRegistry::new();
    let parser = registry.get_parser_for_extension("xyz");
    // .xyz has no tree-sitter parser — should return None (no parser registered)
    // The traversal layer will skip it, but we can test the fallback directly
    assert!(
        parser.is_none(),
        "xyz extension should have no registered parser"
    );

    // Test the regex fallback directly
    let fallback = gazetteer_core::parser::regex_fallback::RegexFallbackParser;
    let code = fixture_content("unknown.xyz");
    let result = fallback.parse(&code, "unknown.xyz");

    assert!(result.success, "regex fallback should succeed");
    // Should extract some symbols
    assert!(
        !result.symbols.is_empty(),
        "regex fallback should extract some symbols"
    );

    // Should find "some_function" as a definition
    let defs: Vec<&str> = result
        .symbols
        .iter()
        .filter(|s| s.kind == SymbolKind::Definition)
        .map(|s| s.name.as_str())
        .collect();
    assert!(
        defs.contains(&"some_function"),
        "should extract some_function as definition, got: {defs:?}"
    );
}

#[cfg(feature = "lang-python")]
#[test]
fn test_all_fixture_python_files_parse_successfully() {
    let registry = ParserRegistry::new();
    let parser = registry
        .get_parser_for_extension("py")
        .expect("python parser should be registered");

    let py_fixtures = [
        "main.py",
        "utils.py",
        "helpers.py",
        "_internal.py",
        "models.py",
        "models_a.py",
        "models_b.py",
        "models_c.py",
        "models_d.py",
        "models_e.py",
    ];

    for fixture in &py_fixtures {
        let code = fixture_content(fixture);
        let result = parser.parse(&code, fixture);
        assert!(
            result.success,
            "parse of {fixture} should succeed, errors: {:?}",
            result.errors
        );
        assert!(
            !result.symbols.is_empty(),
            "{fixture} should yield at least one symbol"
        );
    }
}

#[test]
fn test_private_identifier_detection() {
    use gazetteer_core::parser::{is_long_meaningful_name, is_private_identifier};

    assert!(is_private_identifier("_load_config"));
    assert!(is_private_identifier("_parse_args"));
    assert!(!is_private_identifier("calculate_score"));
    assert!(!is_private_identifier("DataModel"));

    assert!(is_long_meaningful_name("calculate_score")); // snake_case, >=8 chars
    assert!(is_long_meaningful_name("calculateScore")); // camelCase, >=8 chars
    assert!(!is_long_meaningful_name("foo")); // too short
    assert!(!is_long_meaningful_name("foobar")); // no case pattern, <8 chars
    assert!(!is_long_meaningful_name("longname")); // 8 chars but no snake_case or camelCase pattern
}

// ─── Language Override Tests ──────────────────────────────────────

#[cfg(feature = "lang-c")]
#[test]
fn test_language_overrides_map_extension_to_parser() {
    // "*.inc" → "c" should make .inc files parsed by the C parser
    let mut registry = ParserRegistry::new();
    let mut overrides = std::collections::HashMap::new();
    overrides.insert("*.inc".to_string(), "c".to_string());
    registry.apply_language_overrides(&overrides);

    let path = std::path::Path::new("foo.inc");
    let parser = registry.get_parser_for_path(path);
    assert!(
        parser.is_some(),
        "*.inc should be routed to a parser after override"
    );
    let parser_ref = parser.unwrap();
    let lang = parser_ref.language_name();
    assert_eq!(lang, "c", "*.inc should be routed to the C parser");
}

#[test]
fn test_language_overrides_unknown_language_uses_fallback() {
    // "*.xyz" → "nonexistent" should fall back to regex parser (not None)
    let mut registry = ParserRegistry::new();
    let mut overrides = std::collections::HashMap::new();
    overrides.insert("*.xyz".to_string(), "nonexistent_language".to_string());
    registry.apply_language_overrides(&overrides);

    let path = std::path::Path::new("foo.xyz");
    let parser = registry.get_parser_for_path(path);
    assert!(
        parser.is_some(),
        "*.xyz should be routed to fallback parser"
    );
    let parser_ref = parser.unwrap();
    let lang = parser_ref.language_name();
    assert_eq!(
        lang, "unknown",
        "unknown language override should use regex fallback"
    );
}

#[test]
fn test_language_overrides_without_overrides_unknown_ext_returns_none() {
    // Without overrides, .inc should return None (no parser registered)
    let registry = ParserRegistry::new();
    let path = std::path::Path::new("foo.inc");
    assert!(
        registry.get_parser_for_path(path).is_none(),
        ".inc should have no parser by default"
    );
}

// ─── Special File Tests ───────────────────────────────────────────────────────

#[test]
fn test_special_file_path_containing_entry_matches() {
    // Path-containing entries like ".circleci/config.yml" should match absolute paths
    // that end with "/.circleci/config.yml".
    use gazetteer_core::mapgen::is_special_file;

    assert!(
        is_special_file("/home/user/project/.circleci/config.yml"),
        ".circleci/config.yml should be detected as special via path suffix"
    );
    assert!(
        is_special_file("/repo/.github/dependabot.yml"),
        ".github/dependabot.yml should be detected as special via path suffix"
    );
    // Basename-only entries still work
    assert!(
        is_special_file("/repo/Dockerfile"),
        "Dockerfile should be detected as special"
    );
    // Non-special file
    assert!(
        !is_special_file("/repo/src/main.rs"),
        "main.rs should not be special"
    );
}

#[test]
fn test_special_file_new_entries_detected() {
    use gazetteer_core::mapgen::is_special_file;

    // Entries added in GAP 1 fix
    assert!(
        is_special_file("/project/Pipfile.lock"),
        "Pipfile.lock should be special"
    );
    assert!(
        is_special_file("/project/Gemfile.lock"),
        "Gemfile.lock should be special"
    );
    assert!(
        is_special_file("/project/composer.lock"),
        "composer.lock should be special"
    );
    assert!(
        is_special_file("/project/Cargo.lock"),
        "Cargo.lock should be special"
    );
    assert!(
        is_special_file("/project/kubernetes.yaml"),
        "kubernetes.yaml should be special"
    );
    assert!(
        is_special_file("/project/phpunit.xml"),
        "phpunit.xml should be special"
    );
    assert!(
        is_special_file("/project/.eslintignore"),
        ".eslintignore should be special"
    );
    assert!(
        is_special_file("/project/gatsby-config.js"),
        "gatsby-config.js should be special"
    );
    assert!(
        is_special_file("/project/readthedocs.yml"),
        "readthedocs.yml should be special"
    );
    assert!(
        is_special_file("/project/.npmignore"),
        ".npmignore should be special"
    );
    assert!(
        is_special_file("/project/.gitpod.yml"),
        ".gitpod.yml should be special"
    );
    assert!(
        is_special_file("/project/.codeclimate.yml"),
        ".codeclimate.yml should be special"
    );
}

#[test]
fn test_special_file_github_workflows_still_works() {
    use gazetteer_core::mapgen::is_special_file;

    assert!(
        is_special_file("/repo/.github/workflows/ci.yml"),
        ".github/workflows/*.yml should be special"
    );
    assert!(
        is_special_file("/repo/.github/workflows/release.yml"),
        ".github/workflows/*.yml should be special"
    );
    assert!(
        is_special_file("/repo/.github/workflows/ci.yaml"),
        ".github/workflows/*.yaml should be special"
    );
    assert!(
        !is_special_file("/repo/.github/workflows/ci.json"),
        ".github/workflows/*.json should NOT be special"
    );
}

// ─── Regex Fallback: language-specific keyword tests ─────────────────────────

#[test]
fn test_regex_fallback_class_and_fn_produce_definitions() {
    use gazetteer_core::parser::regex_fallback::RegexFallbackParser;

    let code = "class MyClass:\n    pass\n\ndef my_function():\n    pass\n";
    let fallback = RegexFallbackParser;
    let result = fallback.parse(code, "sample.py");

    assert!(result.success);
    let def_names: Vec<&str> = result
        .symbols
        .iter()
        .filter(|s| s.kind == SymbolKind::Definition)
        .map(|s| s.name.as_str())
        .collect();
    assert!(
        def_names.contains(&"MyClass"),
        "class keyword should produce Definition, got: {def_names:?}"
    );
    assert!(
        def_names.contains(&"my_function"),
        "def keyword should produce Definition, got: {def_names:?}"
    );
}

#[test]
fn test_regex_fallback_bash_uses_function_keyword() {
    use gazetteer_core::parser::regex_fallback::RegexFallbackParser;

    let code = "function greet() {\n    echo hello\n}\n\nfunction add() {\n    echo done\n}\n";
    let fallback = RegexFallbackParser;
    let result = fallback.parse(code, "sample.sh");

    assert!(result.success);
    let def_names: Vec<&str> = result
        .symbols
        .iter()
        .filter(|s| s.kind == SymbolKind::Definition)
        .map(|s| s.name.as_str())
        .collect();
    assert!(
        def_names.contains(&"greet"),
        "bash function keyword should produce Definition, got: {def_names:?}"
    );
    assert!(
        def_names.contains(&"add"),
        "bash function keyword should produce Definition, got: {def_names:?}"
    );
}

// ─── Registry: no default routing for non-tree-sitter languages ──────────────

/// Languages without a tree-sitter grammar (bash, erlang) get no default
/// routing. Their extensions are unregistered and must be silently excluded.
#[test]
fn test_non_tree_sitter_extensions_have_no_default_parser() {
    let registry = ParserRegistry::new();

    for ext in ["sh", "bash", "erl", "hrl"] {
        let path = PathBuf::from(format!("sample.{ext}"));
        assert!(
            registry.get_parser_for_path(&path).is_none(),
            ".{ext} must not be routed by default (no tree-sitter grammar)"
        );
    }
}

// ─── Tree-sitter: success: false on set_language failure ─────────────────────

#[test]
fn test_treesitter_parser_returns_failure_on_bad_language() {
    // Build a TreeSitterParser with a mismatched language (python grammar with rust extensions)
    // We can simulate a failure by using an invalid/empty query that causes a query compile error.
    // Actually, the easiest way is to use a valid language but an invalid query string.
    #[cfg(feature = "lang-python")]
    {
        use gazetteer_core::parser::Parser as ParserTrait;
        use gazetteer_core::parser::treesitter::TreeSitterParser;
        use tree_sitter_python::LANGUAGE;
        let parser = TreeSitterParser::new(
            "python-bad-query",
            vec!["py"],
            LANGUAGE.into(),
            "(this_is_not_valid_scm_syntax", // malformed query
        );
        let result = parser.parse("def foo(): pass", "test.py");
        assert!(
            !result.success,
            "TreeSitterParser should return success: false when query compilation fails"
        );
        assert!(
            !result.errors.is_empty(),
            "errors should be populated on query failure"
        );
    }
    #[cfg(not(feature = "lang-python"))]
    {
        // Skip if python feature not enabled
        let _ = ();
    }
}

// ─── Tree-sitter: TypeScript and TSX parsers ─────────────────────────────────

#[test]
#[cfg(feature = "lang-ts")]
fn test_typescript_parser_extracts_definitions() {
    let registry = ParserRegistry::new();
    let parser = registry
        .get_parser_for_extension("ts")
        .expect("TypeScript parser should be registered with lang-ts feature");

    let code = fixture_content("sample.ts");
    let result = parser.parse(&code, "sample.ts");

    assert!(result.success, "TypeScript parse should succeed");
    assert!(
        !result.symbols.is_empty(),
        "TypeScript parser should extract symbols"
    );

    let def_names: Vec<&str> = result
        .symbols
        .iter()
        .filter(|s| s.kind == SymbolKind::Definition)
        .map(|s| s.name.as_str())
        .collect();
    assert!(
        def_names.contains(&"Circle")
            || def_names.contains(&"createCircle")
            || def_names.contains(&"Shape")
            || !def_names.is_empty(),
        "should extract at least one definition from TypeScript, got: {def_names:?}"
    );
}

#[test]
#[cfg(feature = "lang-ts")]
fn test_tsx_parser_extracts_definitions() {
    let registry = ParserRegistry::new();
    let parser = registry
        .get_parser_for_extension("tsx")
        .expect("TSX parser should be registered with lang-ts feature");

    let code = fixture_content("sample.tsx");
    let result = parser.parse(&code, "sample.tsx");

    assert!(result.success, "TSX parse should succeed");
    assert!(
        !result.symbols.is_empty(),
        "TSX parser should extract symbols"
    );
}

// ─── Tree-sitter: JS, Rust, Go, C, C++ parsers ───────────────────────────────

#[test]
#[cfg(feature = "lang-js")]
fn test_javascript_parser_extracts_definitions() {
    let registry = ParserRegistry::new();
    let parser = registry
        .get_parser_for_extension("js")
        .expect("JavaScript parser should be registered with lang-js feature");

    let code = fixture_content("sample.js");
    let result = parser.parse(&code, "sample.js");

    assert!(result.success, "JavaScript parse should succeed");
    let def_names: Vec<&str> = result
        .symbols
        .iter()
        .filter(|s| s.kind == SymbolKind::Definition)
        .map(|s| s.name.as_str())
        .collect();
    assert!(
        def_names.contains(&"greet") || def_names.contains(&"Calculator"),
        "should extract greet or Calculator definition, got: {def_names:?}"
    );
}

#[test]
#[cfg(feature = "lang-rust")]
fn test_rust_parser_extracts_definitions() {
    let registry = ParserRegistry::new();
    let parser = registry
        .get_parser_for_extension("rs")
        .expect("Rust parser should be registered with lang-rust feature");

    let code = fixture_content("sample.rs");
    let result = parser.parse(&code, "sample.rs");

    assert!(result.success, "Rust parse should succeed");
    let def_names: Vec<&str> = result
        .symbols
        .iter()
        .filter(|s| s.kind == SymbolKind::Definition)
        .map(|s| s.name.as_str())
        .collect();
    assert!(
        def_names.contains(&"Point") || def_names.contains(&"origin") || def_names.contains(&"new"),
        "should extract Point, origin, or new definition, got: {def_names:?}"
    );
}

#[test]
#[cfg(feature = "lang-rust")]
fn test_rust_parser_does_not_duplicate_impl_methods() {
    // Methods inside `impl` bodies match two tags.scm patterns; each syntactic
    // occurrence must still yield exactly one symbol.
    let registry = ParserRegistry::new();
    let parser = registry
        .get_parser_for_extension("rs")
        .expect("Rust parser should be registered with lang-rust feature");

    let code = fixture_content("sample.rs");
    let result = parser.parse(&code, "sample.rs");
    assert!(result.success, "Rust parse should succeed");

    let new_count = result
        .symbols
        .iter()
        .filter(|s| s.name == "new" && s.kind == SymbolKind::Definition)
        .count();
    assert_eq!(
        new_count, 1,
        "method `new` should be extracted exactly once"
    );

    let mut seen = std::collections::HashSet::new();
    for sym in &result.symbols {
        assert!(
            seen.insert((sym.name.clone(), sym.line, format!("{:?}", sym.kind))),
            "duplicate symbol emitted: {sym:?}"
        );
    }
}

#[test]
#[cfg(feature = "lang-go")]
fn test_go_parser_extracts_definitions() {
    let registry = ParserRegistry::new();
    let parser = registry
        .get_parser_for_extension("go")
        .expect("Go parser should be registered with lang-go feature");

    let code = fixture_content("sample.go");
    let result = parser.parse(&code, "sample.go");

    assert!(result.success, "Go parse should succeed");
    let def_names: Vec<&str> = result
        .symbols
        .iter()
        .filter(|s| s.kind == SymbolKind::Definition)
        .map(|s| s.name.as_str())
        .collect();
    assert!(
        def_names.contains(&"Rectangle")
            || def_names.contains(&"NewRectangle")
            || def_names.contains(&"Area"),
        "should extract Rectangle, NewRectangle, or Area definition, got: {def_names:?}"
    );
}

#[test]
#[cfg(feature = "lang-c")]
fn test_c_parser_extracts_definitions() {
    let registry = ParserRegistry::new();
    let parser = registry
        .get_parser_for_extension("c")
        .expect("C parser should be registered with lang-c feature");

    let code = fixture_content("sample.c");
    let result = parser.parse(&code, "sample.c");

    assert!(result.success, "C parse should succeed");
    let def_names: Vec<&str> = result
        .symbols
        .iter()
        .filter(|s| s.kind == SymbolKind::Definition)
        .map(|s| s.name.as_str())
        .collect();
    assert!(
        def_names.contains(&"distance")
            || def_names.contains(&"main")
            || def_names.contains(&"Point"),
        "should extract distance, main, or Point definition, got: {def_names:?}"
    );
}

#[test]
#[cfg(feature = "lang-cpp")]
fn test_cpp_parser_extracts_definitions() {
    let registry = ParserRegistry::new();
    let parser = registry
        .get_parser_for_extension("cpp")
        .expect("C++ parser should be registered with lang-cpp feature");

    let code = fixture_content("sample.cpp");
    let result = parser.parse(&code, "sample.cpp");

    assert!(result.success, "C++ parse should succeed");
    let def_names: Vec<&str> = result
        .symbols
        .iter()
        .filter(|s| s.kind == SymbolKind::Definition)
        .map(|s| s.name.as_str())
        .collect();
    assert!(
        def_names.contains(&"Vector2D")
            || def_names.contains(&"dot_product")
            || def_names.contains(&"length"),
        "should extract Vector2D, dot_product, or length definition, got: {def_names:?}"
    );
}

// ─── Tree-sitter failure → regex fallback recovery ───────────────────────────

#[test]
fn test_treesitter_failure_falls_back_to_regex() {
    use gazetteer_core::parser::regex_fallback::RegexFallbackParser;

    // Simulate tree-sitter failure by using the regex fallback directly on code
    // that would normally be parsed by tree-sitter. The fallback should still
    // extract some symbols.
    let code = "def my_function():\n    pass\nclass MyClass:\n    pass\n";
    let fallback = RegexFallbackParser;
    let result = fallback.parse(code, "test.py");

    assert!(
        result.success,
        "regex fallback should succeed even on tree-sitter-parseable code"
    );
    let def_names: Vec<&str> = result
        .symbols
        .iter()
        .filter(|s| s.kind == SymbolKind::Definition)
        .map(|s| s.name.as_str())
        .collect();
    assert!(
        def_names.contains(&"my_function"),
        "regex fallback should extract my_function as definition, got: {def_names:?}"
    );
    assert!(
        def_names.contains(&"MyClass"),
        "regex fallback should extract MyClass as definition, got: {def_names:?}"
    );
}

// ─── CountingParser: cache-hit asserts parser not called ─────────────────────

#[test]
#[cfg(feature = "lang-python")]
fn test_cache_hit_does_not_invoke_parser() {
    use gazetteer_core::indexer::index_workspace;
    use gazetteer_core::types::IndexConfig;
    use std::sync::atomic::Ordering;

    // Build a registry with a CountingParser wrapping the regex fallback parser.
    // We use the regex fallback as the inner parser since it's simple and doesn't need cloning.
    use gazetteer_core::parser::regex_fallback::RegexFallbackParser;
    let inner: Box<dyn gazetteer_core::parser::Parser> = Box::new(RegexFallbackParser);
    let (counting, call_count) = CountingParser::new(inner);
    let counting = counting.with_extensions(vec!["py"]);

    let mut registry = ParserRegistry::new();
    // Register counting parser for .py extension (overrides the real python parser)
    registry.register(Box::new(counting));

    let conn = gazetteer_core::cache::open_memory_cache().expect("in-memory db");

    let tmp = tempfile::tempdir().expect("tempdir");
    let py_file = tmp.path().join("test.py");
    std::fs::write(&py_file, "def foo():\n    pass\n").expect("write fixture");

    let config = IndexConfig::default();
    let meta = gazetteer_core::traversal::RealFileMetadata;

    // First index: parser should be called once
    index_workspace(tmp.path(), &config, &conn, &registry, &meta, false);
    let count_after_first = call_count.load(Ordering::SeqCst);
    assert!(
        count_after_first >= 1,
        "parser should be called on first index, got count={count_after_first}"
    );

    // Second index (no force_reindex): cache hit, parser should NOT be called again
    index_workspace(tmp.path(), &config, &conn, &registry, &meta, false);
    let count_after_second = call_count.load(Ordering::SeqCst);
    assert_eq!(
        count_after_second, count_after_first,
        "parser should NOT be called on cache hit (second index)"
    );
}

#[test]
#[cfg(feature = "lang-c")]
fn test_h_extension_routes_to_c_parser() {
    let registry = ParserRegistry::new();
    let parser = registry
        .get_parser_for_extension("h")
        .expect(".h extension should be registered");
    assert_eq!(
        parser.language_name(),
        "c",
        ".h files should route to the C parser"
    );
}

#[test]
#[cfg(feature = "lang-js")]
fn test_mjs_cjs_extensions_route_to_js_parser() {
    let registry = ParserRegistry::new();
    for ext in &["mjs", "cjs"] {
        let parser = registry
            .get_parser_for_extension(ext)
            .unwrap_or_else(|| panic!(".{ext} extension should be registered"));
        assert_eq!(
            parser.language_name(),
            "javascript",
            ".{ext} files should route to the JavaScript parser"
        );
    }
}

#[test]
#[cfg(feature = "lang-ts")]
fn test_mts_cts_extensions_route_to_ts_parser() {
    let registry = ParserRegistry::new();
    for ext in &["mts", "cts"] {
        let parser = registry
            .get_parser_for_extension(ext)
            .unwrap_or_else(|| panic!(".{ext} extension should be registered"));
        assert_eq!(
            parser.language_name(),
            "typescript",
            ".{ext} files should route to the TypeScript parser"
        );
    }
}

#[test]
#[cfg(feature = "lang-python")]
fn test_pyw_extension_routes_to_python_parser() {
    let registry = ParserRegistry::new();
    let parser = registry
        .get_parser_for_extension("pyw")
        .expect(".pyw extension should be registered");
    assert_eq!(
        parser.language_name(),
        "python",
        ".pyw files should route to the Python parser"
    );
}

#[test]
#[cfg(feature = "lang-elixir")]
fn test_elixir_parser_extracts_definitions() {
    let registry = ParserRegistry::new();
    let parser = registry
        .get_parser_for_extension("ex")
        .expect("Elixir parser should be registered with lang-elixir feature");

    let code = fixture_content("sample.ex");
    let result = parser.parse(&code, "sample.ex");

    assert!(result.success, "Elixir parse should succeed");
    assert!(
        !result.symbols.is_empty(),
        "Elixir parse should extract symbols"
    );
    let def_names: Vec<&str> = result
        .symbols
        .iter()
        .filter(|s| s.kind == SymbolKind::Definition)
        .map(|s| s.name.as_str())
        .collect();
    assert!(
        def_names.iter().any(|n| *n == "add" || n.contains("add")),
        "should extract 'add' function, got: {def_names:?}"
    );
}

#[test]
#[cfg(feature = "lang-swift")]
fn test_swift_parser_extracts_definitions() {
    let registry = ParserRegistry::new();
    let parser = registry
        .get_parser_for_extension("swift")
        .expect("Swift parser should be registered with lang-swift feature");

    let code = fixture_content("sample.swift");
    let result = parser.parse(&code, "sample.swift");

    assert!(result.success, "Swift parse should succeed");
    assert!(
        !result.symbols.is_empty(),
        "Swift parse should extract symbols"
    );
    let def_names: Vec<&str> = result
        .symbols
        .iter()
        .filter(|s| s.kind == SymbolKind::Definition)
        .map(|s| s.name.as_str())
        .collect();
    assert!(
        !def_names.is_empty(),
        "Swift parse should extract at least one definition, got: {def_names:?}"
    );
}

#[test]
fn test_language_overrides_non_glob_pattern() {
    // A pattern like "Makefile" (no *.ext prefix) should map the whole name as extension key.
    let mut registry = ParserRegistry::new();
    let mut overrides = std::collections::HashMap::new();
    overrides.insert("Makefile".to_string(), "python".to_string());
    registry.apply_language_overrides(&overrides);

    // "Makefile" (lowercased) should now route to python parser
    let parser = registry.get_parser_for_extension("makefile");
    // If lang-python is enabled, it should route to python; otherwise fallback
    #[cfg(feature = "lang-python")]
    assert!(
        parser.is_some(),
        "Makefile should be registered after override"
    );
    #[cfg(feature = "lang-python")]
    assert_eq!(
        parser.unwrap().language_name(),
        "python",
        "Makefile should route to python parser after override"
    );
    #[cfg(not(feature = "lang-python"))]
    let _ = parser;
}

#[test]
fn test_feature_flag_exclusion_lang_c() {
    // When lang-c feature is disabled, .c extension should not be registered.
    // When lang-c feature is enabled, .c extension should be registered.
    let registry = ParserRegistry::new();
    let parser = registry.get_parser_for_extension("c");
    #[cfg(feature = "lang-c")]
    assert!(
        parser.is_some(),
        ".c extension should be registered when lang-c feature is enabled"
    );
    #[cfg(not(feature = "lang-c"))]
    assert!(
        parser.is_none(),
        ".c extension should NOT be registered when lang-c feature is disabled"
    );
}

// ─── Regex fallback: single-char identifier filtering ────────────────────────

#[test]
fn test_regex_fallback_discards_single_char_identifiers() {
    use gazetteer_core::parser::regex_fallback::RegexFallbackParser;

    // Single-character tokens like 'x', 'i', 'n' should be silently discarded
    // by the `len > 1` guard in `extract_identifiers`. Only identifiers with
    // 2+ characters should appear as references.
    let code = "x = foo(i, n)\n";
    let fallback = RegexFallbackParser;
    let result = fallback.parse(code, "sample.py");

    assert!(result.success, "fallback should succeed");
    let ref_names: Vec<&str> = result
        .symbols
        .iter()
        .filter(|s| s.kind == SymbolKind::Reference)
        .map(|s| s.name.as_str())
        .collect();

    // 'x', 'i', 'n' are single-char — must not appear
    assert!(
        !ref_names.contains(&"x"),
        "single-char 'x' should be discarded, got: {ref_names:?}"
    );
    assert!(
        !ref_names.contains(&"i"),
        "single-char 'i' should be discarded, got: {ref_names:?}"
    );
    assert!(
        !ref_names.contains(&"n"),
        "single-char 'n' should be discarded, got: {ref_names:?}"
    );
    // 'foo' is multi-char — must appear
    assert!(
        ref_names.contains(&"foo"),
        "multi-char 'foo' should be kept, got: {ref_names:?}"
    );
}

// ─── Regex fallback: empty input produces empty symbol list ──────────────────

#[test]
fn test_regex_fallback_empty_input_produces_no_symbols() {
    use gazetteer_core::parser::regex_fallback::RegexFallbackParser;

    let fallback = RegexFallbackParser;
    let result = fallback.parse("", "empty.py");

    assert!(
        result.success,
        "regex fallback should succeed on empty input"
    );
    assert!(
        result.symbols.is_empty(),
        "empty input should produce no symbols, got: {:?}",
        result.symbols
    );
    assert!(
        result.errors.is_empty(),
        "empty input should produce no errors, got: {:?}",
        result.errors
    );
}

// ─── Regex fallback: Erlang empty keyword list → all identifiers are references

#[test]
fn test_regex_fallback_erlang_all_identifiers_are_references() {
    use gazetteer_core::parser::regex_fallback::RegexFallbackParser;

    // Erlang has an empty definition keyword list, so every identifier on every
    // line is extracted as a reference (no definitions are produced).
    let code = "-module(mymod).\n-export([start/0]).\nstart() -> ok.\n";
    let fallback = RegexFallbackParser;
    let result = fallback.parse(code, "sample.erl");

    assert!(result.success, "fallback should succeed for Erlang");

    let defs: Vec<&str> = result
        .symbols
        .iter()
        .filter(|s| s.kind == SymbolKind::Definition)
        .map(|s| s.name.as_str())
        .collect();
    assert!(
        defs.is_empty(),
        "Erlang fallback should produce no definitions (empty keyword list), got: {defs:?}"
    );

    let refs: Vec<&str> = result
        .symbols
        .iter()
        .filter(|s| s.kind == SymbolKind::Reference)
        .map(|s| s.name.as_str())
        .collect();
    assert!(
        !refs.is_empty(),
        "Erlang fallback should produce references for all identifiers, got none"
    );
    // 'module' and 'mymod' are multi-char identifiers that should appear as references
    assert!(
        refs.contains(&"module"),
        "'module' should appear as a reference, got: {refs:?}"
    );
    assert!(
        refs.contains(&"mymod"),
        "'mymod' should appear as a reference, got: {refs:?}"
    );
}

// ─── TreeSitterParser: parse() returning None produces success:false ──────────

#[test]
#[cfg(feature = "lang-python")]
fn test_treesitter_parse_none_produces_error_result() {
    // tree-sitter's Parser::parse() returns None when a timeout is set and exceeded,
    // or when parsing is cancelled. We verify the ParseResult::error constructor
    // produces the expected shape (success: false, no symbols) that triggers the
    // fallback path in the indexer.
    use gazetteer_core::types::ParseResult;

    let err_result = ParseResult::error("parse returned None".to_string());
    assert!(!err_result.success, "error result must have success: false");
    assert!(
        err_result.symbols.is_empty(),
        "error result must have no symbols"
    );
    assert!(
        err_result
            .errors
            .iter()
            .any(|e| e.contains("parse returned None")),
        "error result must carry the error message, got: {:?}",
        err_result.errors
    );
}

// ─── SymbolMetadata: always None (deferred feature) ──────────────────────────

/// SymbolMetadata is defined but not yet populated by any parser.
///
/// All call sites set `metadata: None`. This test documents that current
/// behaviour is intentional — metadata population is deferred to a future
/// implementation phase. If this test starts failing, it means metadata
/// has been wired up and the test should be updated to assert the new values.
#[test]
#[cfg(feature = "lang-python")]
fn test_symbol_metadata_is_none_for_all_parsed_symbols() {
    let registry = ParserRegistry::default();
    let content = fixture_content("main.py");
    let path = fixture_path("main.py");
    let parser = registry
        .get_parser_for_path(&path)
        .expect("Python parser should be registered");
    let path_str = path.to_string_lossy();
    let result = parser.parse(&content, &path_str);
    assert!(result.success, "parse should succeed");
    assert!(!result.symbols.is_empty(), "should have symbols");
    for sym in &result.symbols {
        assert!(
            sym.metadata.is_none(),
            "symbol '{}' has metadata {:?} — expected None (metadata population is deferred)",
            sym.name,
            sym.metadata
        );
    }
}

// ─── All default languages are registered and routable ───────────────────────

#[allow(dead_code)]
fn assert_routable(registry: &ParserRegistry, ext: &str, lang: &str) {
    let path = PathBuf::from(format!("sample.{ext}"));
    assert!(
        registry.get_parser_for_path(&path).is_some(),
        "no parser registered for .{ext} ({lang})"
    );
}

/// Every language enabled in the build must be registered in the default
/// registry and routable by its primary file extension.
///
/// The tree-sitter languages are checked only when their `lang-*` feature is on.
/// Bash and erlang have no tree-sitter grammar and are not routed by default.
#[test]
fn test_all_default_languages_are_registered_and_routable() {
    let registry = ParserRegistry::default();

    // Tree-sitter languages — each check is gated on its language feature
    #[cfg(feature = "lang-python")]
    assert_routable(&registry, "py", "python");
    #[cfg(feature = "lang-js")]
    assert_routable(&registry, "js", "javascript");
    #[cfg(feature = "lang-rust")]
    assert_routable(&registry, "rs", "rust");
    #[cfg(feature = "lang-go")]
    assert_routable(&registry, "go", "go");
    #[cfg(feature = "lang-c")]
    assert_routable(&registry, "c", "c");
    #[cfg(feature = "lang-cpp")]
    assert_routable(&registry, "cpp", "cpp");
    #[cfg(feature = "lang-elixir")]
    assert_routable(&registry, "ex", "elixir");
    #[cfg(feature = "lang-swift")]
    assert_routable(&registry, "swift", "swift");
    #[cfg(feature = "lang-java")]
    assert_routable(&registry, "java", "java");
    #[cfg(feature = "lang-ruby")]
    assert_routable(&registry, "rb", "ruby");
    #[cfg(feature = "lang-php")]
    assert_routable(&registry, "php", "php");
    #[cfg(feature = "lang-csharp")]
    assert_routable(&registry, "cs", "csharp");
    #[cfg(feature = "lang-lua")]
    assert_routable(&registry, "lua", "lua");
    #[cfg(feature = "lang-ocaml")]
    {
        assert_routable(&registry, "ml", "ocaml");
        assert_routable(&registry, "mli", "ocaml-interface");
    }
    #[cfg(feature = "lang-r")]
    assert_routable(&registry, "r", "r");
    #[cfg(feature = "lang-solidity")]
    assert_routable(&registry, "sol", "solidity");
    #[cfg(feature = "lang-scala")]
    assert_routable(&registry, "scala", "scala");
    #[cfg(feature = "lang-dart")]
    assert_routable(&registry, "dart", "dart");
    #[cfg(feature = "lang-nix")]
    assert_routable(&registry, "nix", "nix");

    // TypeScript — gated on lang-ts feature
    #[cfg(feature = "lang-ts")]
    {
        assert_routable(&registry, "ts", "typescript");
        assert_routable(&registry, "tsx", "tsx");
    }

    // Unknown extension must return None
    let unknown = PathBuf::from("sample.xyz");
    assert!(
        registry.get_parser_for_path(&unknown).is_none(),
        "unknown extension .xyz should not have a parser"
    );
}

/// The default registry must contain exactly one tree-sitter parser per enabled
/// language feature. lang-ts registers two parsers (typescript + tsx). The regex
/// fallback is not a registered parser and is not counted in parser_count().
#[test]
fn test_parser_registry_parser_count_matches_compiled_languages() {
    let registry = ParserRegistry::new();

    let expected = usize::from(cfg!(feature = "lang-python"))
        + usize::from(cfg!(feature = "lang-js"))
        + usize::from(cfg!(feature = "lang-rust"))
        + usize::from(cfg!(feature = "lang-go"))
        + usize::from(cfg!(feature = "lang-c"))
        + usize::from(cfg!(feature = "lang-cpp"))
        + usize::from(cfg!(feature = "lang-elixir"))
        + usize::from(cfg!(feature = "lang-swift"))
        + usize::from(cfg!(feature = "lang-java"))
        + usize::from(cfg!(feature = "lang-ruby"))
        + usize::from(cfg!(feature = "lang-php"))
        + usize::from(cfg!(feature = "lang-csharp"))
        + usize::from(cfg!(feature = "lang-lua"))
        + usize::from(cfg!(feature = "lang-r"))
        + usize::from(cfg!(feature = "lang-solidity"))
        + usize::from(cfg!(feature = "lang-scala"))
        + usize::from(cfg!(feature = "lang-dart"))
        + usize::from(cfg!(feature = "lang-nix"))
        + 2 * usize::from(cfg!(feature = "lang-ts"))
        + 2 * usize::from(cfg!(feature = "lang-ocaml"));

    assert_eq!(
        registry.parser_count(),
        expected,
        "ParserRegistry should have {expected} tree-sitter parsers compiled in"
    );
}

// ─── Parser identity ──────────────────────────────────────────────────────────

/// The tree-sitter parser id is stable for the same grammar and tags query, and
/// changes when the tags query text changes (a grammar-revision proxy).
#[cfg(feature = "lang-python")]
#[test]
fn test_tree_sitter_parser_id_stable_and_sensitive_to_query() {
    use gazetteer_core::parser::treesitter::TreeSitterParser;

    let lang: tree_sitter::Language = tree_sitter_python::LANGUAGE.into();
    let tags = tree_sitter_python::TAGS_QUERY;

    let base = TreeSitterParser::new("python", vec!["py"], lang.clone(), tags);
    let same = TreeSitterParser::new("python", vec!["py"], lang.clone(), tags);
    // The constructor takes `&'static str`, so the edited query text is leaked (test-only).
    let edited_tags: &'static str =
        Box::leak(format!("{tags}\n; revision marker").into_boxed_str());
    let edited = TreeSitterParser::new("python", vec!["py"], lang, edited_tags);

    assert!(base.parser_id().starts_with("tree-sitter:python:"));
    assert_eq!(base.parser_id(), same.parser_id());
    assert_ne!(base.parser_id(), edited.parser_id());
}

// ─── Tree-sitter: cooperative cancellation and reusable compiled query ───────

/// Large enough that tree-sitter reaches its progress-callback interval.
#[cfg(feature = "lang-python")]
fn large_python_source() -> String {
    (0..20_000)
        .map(|i| format!("def func_{i}(a, b):\n    return a + b\n"))
        .collect()
}

#[cfg(feature = "lang-python")]
fn python_parser() -> gazetteer_core::parser::treesitter::TreeSitterParser {
    gazetteer_core::parser::treesitter::TreeSitterParser::new(
        "python",
        vec!["py"],
        tree_sitter_python::LANGUAGE.into(),
        tree_sitter_python::TAGS_QUERY,
    )
}

/// A cancellation check that has already fired must abort the real parse and
/// yield None (not a partial or fallback result).
#[test]
#[cfg(feature = "lang-python")]
fn test_treesitter_parse_cancellable_returns_none_when_cancelled() {
    let parser = python_parser();
    let code = large_python_source();
    let result = parser.parse_cancellable(&code, "big.py", &|| true);
    assert!(
        result.is_none(),
        "a cancelled tree-sitter parse must return None"
    );
}

/// A cancelled parse must not leave the parser unusable: the next uncancelled
/// parse on the same instance (reusing the compiled query) still extracts symbols.
#[test]
#[cfg(feature = "lang-python")]
fn test_treesitter_parser_usable_after_cancelled_parse() {
    let parser = python_parser();
    let code = large_python_source();
    assert!(
        parser
            .parse_cancellable(&code, "big.py", &|| true)
            .is_none()
    );

    let fixture = fixture_content("main.py");
    let result = parser.parse(&fixture, "main.py");
    assert!(result.success, "parse after cancellation should succeed");
    assert!(!result.symbols.is_empty(), "should still extract symbols");
}

/// With no cancellation, `parse_cancellable` must produce exactly what `parse`
/// produces.
#[test]
#[cfg(feature = "lang-python")]
fn test_treesitter_parse_cancellable_matches_parse_when_not_cancelled() {
    let parser = python_parser();
    let fixture = fixture_content("main.py");
    let expected = parser.parse(&fixture, "main.py");
    let actual = parser
        .parse_cancellable(&fixture, "main.py", &|| false)
        .expect("uncancelled parse must complete");
    assert_eq!(actual.success, expected.success);
    assert_eq!(actual.symbols, expected.symbols);
}

/// Repeated parses on one parser instance (which reuses the query compiled on
/// first use) must produce identical symbols.
#[test]
#[cfg(feature = "lang-python")]
fn test_treesitter_repeated_parse_on_same_instance_is_identical() {
    let parser = python_parser();
    let fixture = fixture_content("main.py");
    let first = parser.parse(&fixture, "main.py");
    let second = parser.parse(&fixture, "main.py");
    assert!(first.success);
    assert!(!first.symbols.is_empty());
    assert_eq!(first.symbols, second.symbols);
}

// ─── Tree-sitter: additional languages (PUBLISHING_TODO item 10) ─────────────

/// Route `ext` to its parser, check the language name, parse `fixture`, and
/// assert every name in `expected` is extracted as a definition. Guards against
/// a missing registration, a wrong route, or a tags query that silently
/// produces zero symbols.
#[allow(dead_code)]
fn assert_extracts_definitions(ext: &str, fixture: &str, language: &str, expected: &[&str]) {
    let registry = ParserRegistry::new();
    let parser = registry
        .get_parser_for_extension(ext)
        .unwrap_or_else(|| panic!(".{ext} should have a registered parser"));
    assert_eq!(
        parser.language_name(),
        language,
        ".{ext} should route to the {language} parser"
    );

    let code = fixture_content(fixture);
    let result = parser.parse(&code, fixture);
    assert!(
        result.success,
        "{language} parse should succeed, errors: {:?}",
        result.errors
    );

    let defs: Vec<&str> = result
        .symbols
        .iter()
        .filter(|s| s.kind == SymbolKind::Definition)
        .map(|s| s.name.as_str())
        .collect();
    for name in expected {
        assert!(
            defs.contains(name),
            "{language} should extract definition {name}, got: {defs:?}"
        );
    }
}

#[test]
#[cfg(feature = "lang-java")]
fn test_java_parser_extracts_definitions() {
    assert_extracts_definitions("java", "sample.java", "java", &["Calculator", "add"]);
}

#[test]
#[cfg(feature = "lang-ruby")]
fn test_ruby_parser_extracts_definitions() {
    assert_extracts_definitions("rb", "sample.rb", "ruby", &["Greeter", "greet"]);
}

#[test]
#[cfg(feature = "lang-php")]
fn test_php_parser_extracts_definitions() {
    assert_extracts_definitions("php", "sample.php", "php", &["Calculator", "add"]);
}

#[test]
#[cfg(feature = "lang-csharp")]
fn test_csharp_parser_extracts_definitions() {
    assert_extracts_definitions("cs", "sample.cs", "csharp", &["Calculator", "Add"]);
}

#[test]
#[cfg(feature = "lang-lua")]
fn test_lua_parser_extracts_definitions() {
    assert_extracts_definitions("lua", "sample.lua", "lua", &["add", "multiply"]);
}

#[test]
#[cfg(feature = "lang-ocaml")]
fn test_ocaml_parser_extracts_definitions() {
    assert_extracts_definitions("ml", "sample.ml", "ocaml", &["add", "Calculator"]);
}

#[test]
#[cfg(feature = "lang-ocaml")]
fn test_ocaml_interface_parser_extracts_definitions() {
    assert_extracts_definitions("mli", "sample.mli", "ocaml-interface", &["point", "Shape"]);
}

#[test]
#[cfg(feature = "lang-r")]
fn test_r_parser_extracts_definitions() {
    assert_extracts_definitions("r", "sample.r", "r", &["add", "multiply"]);
}

#[test]
#[cfg(feature = "lang-solidity")]
fn test_solidity_parser_extracts_definitions() {
    assert_extracts_definitions("sol", "sample.sol", "solidity", &["Calculator", "add"]);
}

#[test]
#[cfg(feature = "lang-scala")]
fn test_scala_parser_extracts_definitions() {
    // Vendored tags query (src/parser/queries/scala_tags.scm), not a TAGS_QUERY constant.
    assert_extracts_definitions(
        "scala",
        "sample.scala",
        "scala",
        &["Calculator", "add", "Util"],
    );
}

#[test]
#[cfg(feature = "lang-dart")]
fn test_dart_parser_extracts_definitions() {
    assert_extracts_definitions(
        "dart",
        "sample.dart",
        "dart",
        &["Calculator", "add", "square"],
    );
}

#[test]
#[cfg(feature = "lang-nix")]
fn test_nix_parser_extracts_definitions() {
    // Vendored tags query (src/parser/queries/nix_tags.scm), not a TAGS_QUERY constant.
    assert_extracts_definitions("nix", "sample.nix", "nix", &["add"]);
}
