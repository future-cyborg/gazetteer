//! Guards the vendored tags queries against drift from their grammar crates.
//!
//! `scala_tags.scm` and `nix_tags.scm` are verbatim copies of the upstream
//! `queries/tags.scm` from `tree-sitter-scala` / `tree-sitter-nix`. Those
//! crates don't export a `TAGS_QUERY` constant, so the query text is loaded
//! via `include_str!`. The grammar dependency must therefore stay exactly
//! pinned, and the vendored header must name the same version.

const CARGO_TOML: &str = include_str!("../Cargo.toml");
const SCALA_TAGS: &str = include_str!("../src/parser/queries/scala_tags.scm");
const NIX_TAGS: &str = include_str!("../src/parser/queries/nix_tags.scm");

/// True if Cargo.toml has a `<name> = { version = "=<version>" ... }` line,
/// tolerating column-alignment whitespace.
fn has_exact_pin(name: &str, version: &str) -> bool {
    CARGO_TOML.lines().any(|line| {
        let line = line.trim_start();
        line.starts_with(name)
            && line[name.len()..].trim_start().starts_with('=')
            && line.contains(&format!("version = \"={version}\""))
    })
}

#[test]
fn scala_grammar_is_exactly_pinned_and_matches_vendored_query() {
    assert!(
        has_exact_pin("tree-sitter-scala", "0.26.14"),
        "tree-sitter-scala must be an exact pin in gazetteer-core/Cargo.toml"
    );
    assert!(
        SCALA_TAGS.contains("tree-sitter-scala 0.26.14"),
        "scala_tags.scm header must name the pinned version"
    );
}

#[test]
fn nix_grammar_is_exactly_pinned_and_matches_vendored_query() {
    assert!(
        has_exact_pin("tree-sitter-nix", "0.3.0"),
        "tree-sitter-nix must be an exact pin in gazetteer-core/Cargo.toml"
    );
    assert!(
        NIX_TAGS.contains("tree-sitter-nix 0.3.0"),
        "nix_tags.scm header must name the pinned version"
    );
}
