//! Extension-to-parser registry.
//!
//! Built from the compiled-in grammars. Workspace `language_overrides` can remap extensions.
//!
use super::treesitter::build_language_parsers;
use super::{BoxedParser, Parser};
use std::collections::HashMap;

/// Registry mapping file extensions to parsers.
pub struct ParserRegistry {
    /// Map from lowercase extension to parser index
    ext_map: HashMap<String, usize>,
    parsers: Vec<BoxedParser>,
    fallback: Box<dyn Parser>,
}

impl ParserRegistry {
    /// Build the default registry with all compiled-in language parsers.
    pub fn new() -> Self {
        let mut registry = Self {
            ext_map: HashMap::new(),
            parsers: Vec::new(),
            fallback: Box::new(super::regex_fallback::RegexFallbackParser),
        };

        for parser in build_language_parsers() {
            registry.register(parser);
        }

        registry
    }

    /// Apply language overrides from workspace config.
    ///
    /// Each entry maps a glob pattern (e.g. `"*.inc"`) to a language name (e.g. `"c"`).
    /// The extension is extracted from the glob pattern and mapped to the parser for
    /// the given language name. If the language is not registered, the extension is
    /// mapped to the regex fallback parser.
    pub fn apply_language_overrides(&mut self, overrides: &HashMap<String, String>) {
        // Build a map from language name → parser index for quick lookup
        let lang_to_idx: HashMap<String, usize> = self
            .parsers
            .iter()
            .enumerate()
            .map(|(i, p)| (p.language_name().to_lowercase(), i))
            .collect();

        for (pattern, lang) in overrides {
            // Extract extension from pattern like "*.inc" → "inc"
            let ext = if let Some(stripped) = pattern.strip_prefix("*.") {
                stripped.to_lowercase()
            } else {
                // Use the whole pattern as extension (e.g. "Makefile")
                pattern.to_lowercase()
            };

            let lang_lower = lang.to_lowercase();
            if let Some(&idx) = lang_to_idx.get(&lang_lower) {
                self.ext_map.insert(ext, idx);
            } else {
                // Language not registered — use regex fallback
                self.ext_map.insert(ext, usize::MAX);
            }
        }
    }

    /// Register a parser and map its extensions to it.
    pub fn register(&mut self, parser: BoxedParser) {
        let idx = self.parsers.len();
        for ext in parser.supported_extensions() {
            self.ext_map.insert(ext.to_lowercase(), idx);
        }
        self.parsers.push(parser);
    }

    /// Look up a parser by file extension. Returns None if no parser found.
    pub fn get_parser_for_extension(&self, ext: &str) -> Option<&dyn Parser> {
        let ext_lower = ext.to_lowercase();
        match self.ext_map.get(&ext_lower) {
            Some(&usize::MAX) => Some(&*self.fallback),
            Some(&idx) => Some(&*self.parsers[idx]),
            None => None,
        }
    }

    /// Returns the number of distinct language parsers registered (excluding the fallback).
    pub fn parser_count(&self) -> usize {
        self.parsers.len()
    }

    /// Get the regex fallback parser directly.
    pub fn get_fallback_parser(&self) -> &dyn Parser {
        &*self.fallback
    }

    /// Look up a parser by file path (uses extension).
    pub fn get_parser_for_path(&self, path: &std::path::Path) -> Option<&dyn Parser> {
        let ext = path.extension()?.to_str()?;
        self.get_parser_for_extension(ext)
    }
}

impl Default for ParserRegistry {
    fn default() -> Self {
        Self::new()
    }
}
