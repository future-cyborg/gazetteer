//! Language parsers.
//!
//! Defines the [`Parser`] trait that all parsers implement. Submodules:
//!
//! - [`treesitter`]: grammar-backed parsers that use a bundled `tags.scm` query.
//! - [`registry`]: maps file extensions to parsers and applies `language_overrides`.
//! - [`regex_fallback`]: line-based parser used when tree-sitter fails.
//!
use crate::types::ParseResult;

#[cfg(test)]
use crate::types::{Symbol, SymbolKind};

pub mod regex_fallback;
pub mod registry;
pub mod treesitter;

/// Abstract parser interface. Injectable for testing.
pub trait Parser: Send + Sync {
    /// Returns the language name (e.g. "python").
    fn language_name(&self) -> &str;

    /// Returns file extensions this parser handles (e.g. ["py"]).
    fn supported_extensions(&self) -> Vec<String>;

    /// Identity of the effective parser, used as part of the symbols cache key.
    ///
    /// Two parsers with the same id must produce the same symbols for the same
    /// source. Defaults to the language name; override when the output can change
    /// without the name changing (e.g. a grammar upgrade).
    fn parser_id(&self) -> &str {
        self.language_name()
    }

    /// Parse source code and extract symbols.
    fn parse(&self, code: &str, file_path: &str) -> ParseResult;

    /// Parse source code, aborting early when `is_cancelled` returns true.
    ///
    /// Implementations poll `is_cancelled` at safe points during parsing. Returns
    /// `None` when the parse was cancelled, `Some(result)` otherwise. Parsers that
    /// cannot be interrupted keep this default, which never cancels.
    fn parse_cancellable(
        &self,
        code: &str,
        file_path: &str,
        is_cancelled: &dyn Fn() -> bool,
    ) -> Option<ParseResult> {
        let _ = is_cancelled;
        Some(self.parse(code, file_path))
    }
}

/// A boxed, heap-allocated parser.
pub type BoxedParser = Box<dyn Parser>;

/// Determine if a name looks like a "long meaningful name" (snake_case or camelCase, ≥8 chars).
pub fn is_long_meaningful_name(name: &str) -> bool {
    if name.len() < 8 {
        return false;
    }
    // snake_case: contains underscore
    if name.contains('_') {
        return true;
    }
    // camelCase: contains an uppercase letter that is not the first character
    let chars: Vec<char> = name.chars().collect();
    chars[1..].iter().any(|c| c.is_uppercase())
}

/// Determine if a name is a private identifier (starts with `_`).
pub fn is_private_identifier(name: &str) -> bool {
    name.starts_with('_')
}

/// Build a `ParseResult` from a list of (line, name, kind) tuples.
#[cfg(test)]
pub fn make_parse_result(symbols: Vec<(u32, &str, SymbolKind)>) -> ParseResult {
    ParseResult {
        success: true,
        symbols: symbols
            .into_iter()
            .map(|(line, name, kind)| Symbol {
                line,
                name: name.to_string(),
                kind,
                metadata: None,
            })
            .collect(),
        errors: vec![],
    }
}
