//! Regex-based fallback parser.
//!
//! Used when a tree-sitter parse fails, and for `language_overrides` that name a language
//! with no registered grammar.
//!
use super::Parser;
use crate::types::{ParseResult, Symbol, SymbolKind};
use tracing::warn;

/// Language-specific definition keywords for the regex fallback parser.
fn definition_keywords_for_ext(ext: &str) -> &'static [&'static str] {
    match ext {
        "sh" | "bash" => &["function "],
        "erl" | "hrl" => &[], // Erlang uses module-level patterns; no simple keyword prefix
        "rb" => &["def ", "class ", "module "],
        "php" => &["function ", "class ", "interface ", "trait "],
        "lua" => &["function "],
        "pl" | "pm" => &["sub "],
        "r" => &["function "],
        "jl" => &["function ", "struct ", "mutable struct "],
        "hs" => &[], // Haskell definitions don't use keyword prefixes
        _ => &[
            "def ",
            "class ",
            "fn ",
            "function ",
            "func ",
            "sub ",
            "proc ",
        ],
    }
}

/// Regex-based fallback parser for unrecognized file types.
pub struct RegexFallbackParser;

impl Parser for RegexFallbackParser {
    fn language_name(&self) -> &str {
        "unknown"
    }

    fn supported_extensions(&self) -> Vec<String> {
        Vec::new()
    }

    fn parse(&self, code: &str, file_path: &str) -> ParseResult {
        self.parse_cancellable(code, file_path, &|| false)
            .unwrap_or_else(|| ParseResult::error("parse cancelled".to_string()))
    }

    fn parse_cancellable(
        &self,
        code: &str,
        file_path: &str,
        is_cancelled: &dyn Fn() -> bool,
    ) -> Option<ParseResult> {
        warn!(file = file_path, "using regex fallback parser");

        // Determine language-specific definition keywords from file extension
        let ext = std::path::Path::new(file_path)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();
        let def_keywords = definition_keywords_for_ext(&ext);

        let mut symbols = Vec::new();

        for (i, line) in code.lines().enumerate() {
            if is_cancelled() {
                return None;
            }
            let line_num = (i + 1) as u32;
            let trimmed = line.trim();

            // Heuristic: lines starting with a definition keyword are definitions
            let is_def = def_keywords.iter().any(|kw| trimmed.starts_with(kw));

            if is_def {
                // Extract the name: word after the keyword
                if let Some(name) = extract_identifier_after_keyword(trimmed) {
                    symbols.push(Symbol {
                        line: line_num,
                        name,
                        kind: SymbolKind::Definition,
                        metadata: None,
                    });
                }
            } else {
                // Extract all identifiers as references
                for name in extract_identifiers(trimmed) {
                    symbols.push(Symbol {
                        line: line_num,
                        name,
                        kind: SymbolKind::Reference,
                        metadata: None,
                    });
                }
            }
        }

        Some(ParseResult {
            success: true,
            symbols,
            errors: vec![],
        })
    }
}

fn extract_identifier_after_keyword(line: &str) -> Option<String> {
    let parts: Vec<&str> = line.splitn(2, ' ').collect();
    if parts.len() < 2 {
        return None;
    }
    let rest = parts[1].trim();
    // Take until non-identifier char
    let name: String = rest
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect();
    if name.is_empty() { None } else { Some(name) }
}

fn extract_identifiers(line: &str) -> Vec<String> {
    let mut result = Vec::new();
    let mut current = String::new();

    let flush = |current: &mut String, result: &mut Vec<String>| {
        if current.len() > 1 && !current.starts_with(|c: char| c.is_ascii_digit()) {
            result.push(std::mem::take(current));
        } else {
            current.clear();
        }
    };

    for ch in line.chars() {
        if ch.is_alphanumeric() || ch == '_' {
            current.push(ch);
        } else {
            flush(&mut current, &mut result);
        }
    }
    flush(&mut current, &mut result);
    result
}
