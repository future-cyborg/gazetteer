//! Core data types shared across the pipeline.
//!
//! Covers symbols and parse results, cache entries, index configuration, and indexing statistics.
//!
use serde::{Deserialize, Serialize};

/// The current cache schema version. Bump this to invalidate all caches.
///
/// - 2: workspace-relative path keys are now built from `Path::components()`
///   joined with `/` (PUBLISHING_TODO item 7), so keys written by version 1 on
///   Windows used `\` separators and must not be reused.
/// - 3: the `symbols` table gains a `parser_id` column (PUBLISHING_TODO item 8).
///   Cached symbols are only reused when the effective parser is unchanged, so
///   `language_override` changes and grammar upgrades reparse. Version 2 tables
///   lack the column and are dropped and recreated on open.
/// - 4: the parser emits one symbol per `@name` node. Version 3 caches can hold
///   duplicate entries for methods inside `impl`/`trait` bodies (Rust), so they
///   must not be reused.
pub const CACHE_VERSION: u32 = 4;

/// Optional metadata attached to a symbol by the parser.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SymbolMetadata {
    /// Programming language of the source file (e.g. "python", "rust").
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// Syntactic type of the symbol (e.g. "function", "class", "method").
    #[serde(skip_serializing_if = "Option::is_none")]
    pub r#type: Option<String>,
}

/// A symbol extracted from a source file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Symbol {
    /// Line number (1-indexed)
    pub line: u32,
    /// Symbol name
    pub name: String,
    /// Whether this is a definition or a reference
    pub kind: SymbolKind,
    /// Optional parser-supplied metadata (language, type).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metadata: Option<SymbolMetadata>,
}

/// Internal representation of a symbol with both relative and absolute file paths.
/// Used during indexing and graph construction before serialization to cache.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tag {
    /// Path relative to the workspace root.
    pub relative_path: String,
    /// Absolute filesystem path.
    pub absolute_path: String,
    /// Line number (1-indexed).
    pub line: u32,
    /// Symbol name.
    pub name: String,
    /// Whether this is a definition or a reference.
    pub kind: SymbolKind,
}

/// Whether a symbol is a definition or a reference.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SymbolKind {
    /// Declares or defines the symbol.
    Definition,
    /// Refers to a symbol defined elsewhere. Reference symbols create dependency-graph edges.
    Reference,
}

impl std::fmt::Display for SymbolKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SymbolKind::Definition => write!(f, "definition"),
            SymbolKind::Reference => write!(f, "reference"),
        }
    }
}

/// Result of parsing a single file.
#[derive(Debug, Clone)]
pub struct ParseResult {
    /// Whether parsing succeeded.
    pub success: bool,
    /// Symbols extracted from the file. Empty when parsing failed.
    pub symbols: Vec<Symbol>,
    /// Parser error messages, if any.
    pub errors: Vec<String>,
}

impl ParseResult {
    /// Build a failed result (`success: false`) carrying one error message.
    pub fn error(msg: String) -> Self {
        Self {
            success: false,
            symbols: vec![],
            errors: vec![msg],
        }
    }
}

/// Cached symbol data for a file.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CachedSymbols {
    /// File modification time (Unix seconds). A changed mtime invalidates the entry.
    pub mtime: i64,
    /// When the entry was written (Unix seconds).
    pub indexed_at: i64,
    /// Symbols extracted from the file.
    pub symbols: Vec<Symbol>,
}

/// Configuration for the indexer.
#[derive(Debug, Clone)]
pub struct IndexConfig {
    /// Maximum file size in bytes before skipping
    pub max_file_size_bytes: u64,
    /// Patterns to exclude (gitignore syntax)
    pub exclude_patterns: Vec<String>,
    /// Whether to traverse git submodules
    pub index_submodules: bool,
    /// If non-empty, only index files matching at least one of these glob patterns.
    pub file_patterns: Vec<String>,
    /// Maximum time in milliseconds to spend parsing a single file.
    /// 0 means no timeout.
    pub parse_timeout_ms: u64,
}

impl Default for IndexConfig {
    fn default() -> Self {
        Self {
            max_file_size_bytes: 10 * 1024 * 1024, // 10 MB
            exclude_patterns: vec![],
            index_submodules: false,
            file_patterns: vec![],
            parse_timeout_ms: crate::indexer::DEFAULT_PARSE_TIMEOUT_MS,
        }
    }
}

/// Statistics from an indexing run.
#[derive(Debug, Clone, Default, Serialize, Deserialize, schemars::JsonSchema)]
pub struct IndexStats {
    /// Files considered for indexing: eligible files, plus files skipped for a content or
    /// config reason, plus traversal errors. Files excluded by `.gitignore`, `.gazetteerignore`,
    /// or `exclude_patterns` are out of scope and not counted.
    pub files_scanned: u64,
    /// Files whose symbols are available after this run, whether freshly parsed or served from the cache.
    pub files_indexed: u64,
    /// Subset of `files_indexed` whose symbols were served from the cache.
    pub files_cached: u64,
    /// Files considered but not indexed: content or config skips (e.g. too large, binary,
    /// minified, no parser), traversal errors, and files that could not be read or parsed.
    /// Files excluded by ignore rules or `exclude_patterns` are not counted.
    pub files_skipped: u64,
    /// Total symbols across all indexed files, cached and freshly parsed.
    pub total_symbols: u64,
    /// Wall-clock time of the indexing pass only (traversal plus per-file cache lookup/parse/write),
    /// in milliseconds. Excludes cache open and config loading. Not comparable to `generate`'s
    /// `generation_time_ms`, which includes this same pass plus map construction.
    pub duration_ms: u64,
    /// Per-file errors encountered during the run.
    pub errors: Vec<FileError>,
}

/// An error encountered while processing a specific file.
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct FileError {
    /// Workspace-relative path of the file.
    pub file: String,
    /// Description of the failure. For a parse timeout this is the `PARSE_TIMEOUT` code.
    pub error: String,
}
