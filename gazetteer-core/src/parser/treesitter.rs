//! Tree-sitter parser backed by a grammar crate's bundled `tags.scm` query.
//!
use super::Parser;
use crate::types::{ParseResult, Symbol, SymbolKind};
use std::ops::ControlFlow;
use std::sync::OnceLock;
use tracing::{debug, warn};
use tree_sitter::{
    Language, ParseOptions, ParseState, Query, QueryCursor, QueryError, StreamingIterator,
};

/// A tree-sitter based parser that uses the bundled tags.scm query.
pub struct TreeSitterParser {
    language_name: String,
    parser_id: String,
    extensions: Vec<String>,
    language: Language,
    /// The tags query text, compiled lazily on first use.
    tags_query: &'static str,
    /// The compiled tags query, filled on first parse and reused afterwards.
    /// A compile failure is kept here and reported on each parse.
    query: OnceLock<Result<Query, QueryError>>,
}

/// Build the parser identity used as part of the symbols cache key.
///
/// Combines the language name, the bundled tags query text (SHA-256, truncated),
/// and the grammar's ABI version and node-kind count. A grammar upgrade that
/// leaves all of these unchanged is not detected; if that ever matters, bump
/// `CACHE_VERSION`.
fn tree_sitter_parser_id(language_name: &str, language: &Language, tags_query: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(tags_query.as_bytes());
    format!(
        "tree-sitter:{language_name}:abi{}:kinds{}:{}",
        language.abi_version(),
        language.node_kind_count(),
        hex::encode(&digest[..8]),
    )
}

impl TreeSitterParser {
    /// Build a parser for one language.
    ///
    /// `language_name` and `extensions` identify it, `language` is the grammar, and
    /// `tags_query` is the grammar crate's bundled `tags.scm`. The query is compiled
    /// lazily on the first parse and reused afterwards. A compile failure is reported
    /// on each parse instead of panicking.
    ///
    /// The parser id hashes the language name, grammar ABI, node kind count, and the
    /// query text, so a grammar or query upgrade invalidates cached symbols.
    pub fn new(
        language_name: &str,
        extensions: impl IntoIterator<Item = impl Into<String>>,
        language: Language,
        tags_query: &'static str,
    ) -> Self {
        let parser_id = tree_sitter_parser_id(language_name, &language, tags_query);
        Self {
            language_name: language_name.to_string(),
            parser_id,
            extensions: extensions.into_iter().map(Into::into).collect(),
            language,
            tags_query,
            query: OnceLock::new(),
        }
    }
}

impl Parser for TreeSitterParser {
    fn language_name(&self) -> &str {
        &self.language_name
    }

    fn supported_extensions(&self) -> Vec<String> {
        self.extensions.clone()
    }

    fn parser_id(&self) -> &str {
        &self.parser_id
    }

    fn parse(&self, code: &str, file_path: &str) -> ParseResult {
        self.parse_cancellable(code, file_path, &|| false)
            .unwrap_or_else(|| ParseResult::error("parse returned None".to_string()))
    }

    fn parse_cancellable(
        &self,
        code: &str,
        file_path: &str,
        is_cancelled: &dyn Fn() -> bool,
    ) -> Option<ParseResult> {
        let mut ts_parser = tree_sitter::Parser::new();
        if let Err(e) = ts_parser.set_language(&self.language) {
            warn!(file = file_path, error = %e, "failed to set tree-sitter language");
            return Some(ParseResult::error(format!("failed to set language: {e}")));
        }

        let code_bytes = code.as_bytes();
        // tree-sitter checks this callback periodically and aborts the parse
        // (returning None) when it breaks. The language is set above, so a
        // None from `parse_with_options` can only mean cancellation.
        let mut progress = |_: &ParseState| {
            if is_cancelled() {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        };
        let tree = ts_parser.parse_with_options(
            &mut |byte_offset: usize, _: tree_sitter::Point| {
                code_bytes.get(byte_offset..).unwrap_or_default()
            },
            None,
            Some(ParseOptions::new().progress_callback(&mut progress)),
        )?;

        let query = match self
            .query
            .get_or_init(|| Query::new(&self.language, self.tags_query))
        {
            Ok(q) => q,
            Err(e) => {
                warn!(file = file_path, error = %e, "failed to compile tags query");
                return Some(ParseResult::error(format!("query error: {e}")));
            }
        };

        let mut cursor = QueryCursor::new();
        let mut matches = cursor.matches(query, tree.root_node(), code_bytes);

        let mut symbols = Vec::new();
        // Some tags.scm files have overlapping patterns (e.g. Rust matches a
        // method inside an `impl` body via two patterns), so one syntactic
        // occurrence can produce several matches. Keep only the first match
        // per `@name` node. Node ids are unique within this tree.
        let mut seen_name_nodes = std::collections::HashSet::new();

        while let Some(m) = matches.next() {
            // Each match has captures. We look for @name captures paired with
            // @definition.* or @reference.* captures.
            let mut name_node = None;
            let mut kind = None;

            for capture in m.captures() {
                let capture_name = &query.capture_names()[capture.index as usize];
                if *capture_name == "name" {
                    name_node = Some(capture.node);
                } else if capture_name.starts_with("definition.") {
                    kind = Some(SymbolKind::Definition);
                } else if capture_name.starts_with("reference.") {
                    kind = Some(SymbolKind::Reference);
                }
            }

            if let (Some(node), Some(k)) = (name_node, kind) {
                if !seen_name_nodes.insert(node.id()) {
                    continue;
                }
                let name = match node.utf8_text(code_bytes) {
                    Ok(n) => n.to_string(),
                    Err(_) => continue,
                };
                // line is 0-indexed in tree-sitter, convert to 1-indexed
                let line = node.start_position().row as u32 + 1;
                debug!(file = file_path, name = %name, line = line, kind = ?k, "extracted symbol");
                symbols.push(Symbol {
                    line,
                    name,
                    kind: k,
                    metadata: None,
                });
            }
        }

        Some(ParseResult {
            success: true,
            symbols,
            errors: vec![],
        })
    }
}

macro_rules! register_ts_parser {
    ($parsers:expr, $feature:literal, $module:ident, $lang_name:expr, $exts:expr) => {
        #[cfg(feature = $feature)]
        {
            use $module::{LANGUAGE, TAGS_QUERY};
            $parsers.push(Box::new(TreeSitterParser::new(
                $lang_name,
                $exts,
                LANGUAGE.into(),
                TAGS_QUERY,
            )));
        }
    };
}

/// Build all tree-sitter parsers enabled by feature flags.
pub fn build_language_parsers() -> Vec<Box<dyn super::Parser>> {
    // `mut` is unused when no lang-* feature is enabled.
    #[allow(unused_mut)]
    let mut parsers: Vec<Box<dyn super::Parser>> = Vec::new();

    register_ts_parser!(
        parsers,
        "lang-python",
        tree_sitter_python,
        "python",
        vec!["py", "pyw"]
    );

    register_ts_parser!(
        parsers,
        "lang-js",
        tree_sitter_javascript,
        "javascript",
        vec!["js", "jsx", "mjs", "cjs"]
    );

    #[cfg(feature = "lang-ts")]
    {
        use tree_sitter_typescript::{LANGUAGE_TSX, LANGUAGE_TYPESCRIPT, TAGS_QUERY};
        parsers.push(Box::new(TreeSitterParser::new(
            "typescript",
            vec!["ts", "mts", "cts"],
            LANGUAGE_TYPESCRIPT.into(),
            TAGS_QUERY,
        )));
        parsers.push(Box::new(TreeSitterParser::new(
            "tsx",
            vec!["tsx"],
            LANGUAGE_TSX.into(),
            TAGS_QUERY,
        )));
    }

    register_ts_parser!(parsers, "lang-rust", tree_sitter_rust, "rust", vec!["rs"]);

    register_ts_parser!(parsers, "lang-go", tree_sitter_go, "go", vec!["go"]);

    register_ts_parser!(parsers, "lang-c", tree_sitter_c, "c", vec!["c", "h"]);

    register_ts_parser!(
        parsers,
        "lang-cpp",
        tree_sitter_cpp,
        "cpp",
        vec!["cpp", "cc", "cxx", "hpp", "hxx", "h++"]
    );

    register_ts_parser!(
        parsers,
        "lang-elixir",
        tree_sitter_elixir,
        "elixir",
        vec!["ex", "exs"]
    );

    register_ts_parser!(
        parsers,
        "lang-swift",
        tree_sitter_swift,
        "swift",
        vec!["swift"]
    );

    register_ts_parser!(parsers, "lang-java", tree_sitter_java, "java", vec!["java"]);

    register_ts_parser!(parsers, "lang-ruby", tree_sitter_ruby, "ruby", vec!["rb"]);

    register_ts_parser!(
        parsers,
        "lang-csharp",
        tree_sitter_c_sharp,
        "csharp",
        vec!["cs"]
    );

    register_ts_parser!(parsers, "lang-lua", tree_sitter_lua, "lua", vec!["lua"]);

    register_ts_parser!(parsers, "lang-r", tree_sitter_r, "r", vec!["r"]);

    register_ts_parser!(
        parsers,
        "lang-solidity",
        tree_sitter_solidity,
        "solidity",
        vec!["sol"]
    );

    register_ts_parser!(parsers, "lang-dart", tree_sitter_dart, "dart", vec!["dart"]);

    #[cfg(feature = "lang-php")]
    {
        use tree_sitter_php::{LANGUAGE_PHP, TAGS_QUERY};
        parsers.push(Box::new(TreeSitterParser::new(
            "php",
            vec!["php"],
            LANGUAGE_PHP.into(),
            TAGS_QUERY,
        )));
    }

    #[cfg(feature = "lang-ocaml")]
    {
        use tree_sitter_ocaml::{LANGUAGE_OCAML, LANGUAGE_OCAML_INTERFACE, TAGS_QUERY};
        parsers.push(Box::new(TreeSitterParser::new(
            "ocaml",
            vec!["ml"],
            LANGUAGE_OCAML.into(),
            TAGS_QUERY,
        )));
        parsers.push(Box::new(TreeSitterParser::new(
            "ocaml-interface",
            vec!["mli"],
            LANGUAGE_OCAML_INTERFACE.into(),
            TAGS_QUERY,
        )));
    }

    // The grammar crates below ship a `queries/tags.scm` but do not export it
    // as a `TAGS_QUERY` constant. The file is vendored verbatim under
    // `parser/queries/` (see the header comment in each file).
    // The scala and nix grammar crates are exact-pinned in Cargo.toml and their
    // vendored queries must stay in sync with that pin: bump both together.
    // Enforced by tests/vendored_queries_tests.rs.
    #[cfg(feature = "lang-scala")]
    {
        use tree_sitter_scala::LANGUAGE;
        parsers.push(Box::new(TreeSitterParser::new(
            "scala",
            vec!["scala"],
            LANGUAGE.into(),
            include_str!("queries/scala_tags.scm"),
        )));
    }

    #[cfg(feature = "lang-nix")]
    {
        use tree_sitter_nix::LANGUAGE;
        parsers.push(Box::new(TreeSitterParser::new(
            "nix",
            vec!["nix"],
            LANGUAGE.into(),
            include_str!("queries/nix_tags.scm"),
        )));
    }

    parsers
}
