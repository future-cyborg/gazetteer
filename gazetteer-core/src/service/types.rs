//! Request and response types for each CLI command.
//!
//! These types derive `JsonSchema`, so their doc comments become the field descriptions
//! in `gazetteer schema` output. Keep them accurate when changing behavior.
//!
use crate::mapgen::MapFormat;
use crate::ranking::RankingContext;
use crate::types::IndexStats;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

// ─── Request / Response types ─────────────────────────────────────────────────

/// Request to generate an optimized codebase map.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct GenerateMapRequest {
    /// Absolute path to the repository root.
    pub workspace_path: String,
    /// Files, identifiers, and mentions that bias ranking toward what the caller is working on. See `RankingContext`.
    #[serde(default)]
    pub context: RankingContext,
    /// Glob patterns to exclude from traversal (extends global and workspace patterns).
    #[serde(default)]
    pub exclude_patterns: Vec<String>,
    /// Budget limits for the map. Defaults apply when omitted.
    #[serde(default)]
    pub constraints: MapConstraints,
    /// Output and cache-behavior options. Defaults apply when omitted.
    #[serde(default)]
    pub options: MapOptions,
}

/// Token budget and other map constraints.
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct MapConstraints {
    /// Maximum number of tokens in the generated map.
    /// When omitted, the global `default_token_budget` is used.
    #[serde(default)]
    pub max_tokens: Option<u32>,
}

/// Options controlling map generation behavior.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct MapOptions {
    /// Cache behavior for this request. See `RefreshMode`.
    #[serde(default)]
    pub refresh: RefreshMode,
    /// Rendering format for the map: `tree` (default), `json`, or `markdown`.
    #[serde(default)]
    pub output_format: MapFormat,
    /// Maximum line length before truncation (default: 100).
    #[serde(default = "default_line_truncation")]
    pub line_truncation: usize,
}

impl Default for MapOptions {
    fn default() -> Self {
        Self {
            refresh: RefreshMode::default(),
            output_format: MapFormat::default(),
            line_truncation: default_line_truncation(),
        }
    }
}

fn default_line_truncation() -> usize {
    100
}

/// Cache refresh strategy.
#[derive(Debug, Default, Clone, Deserialize, PartialEq, Eq, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum RefreshMode {
    /// Reuse cached rankings and maps while their inputs are unchanged (default).
    /// Defers to the global `default_refresh_mode` when left at `auto`.
    #[default]
    Auto,
    /// Recompute rankings and maps. The symbol cache is still used.
    Always,
    /// Key the map cache on the file list alone, so the map is reused across active-file changes. Rankings are cached as in `auto`.
    Files,
}

/// Response from the generate command.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GenerateMapResponse {
    /// The generated map text.
    pub map: String,
    /// Summary statistics for the generated map.
    pub metadata: MapMetadata,
    /// Files in the map, in map order, each with its rank and the definition symbols listed under it.
    pub included_files: Vec<IncludedFile>,
}

/// Metadata about the generated map.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MapMetadata {
    /// Approximate token count of `map` (4 characters = 1 token).
    pub tokens_used: u32,
    /// Number of distinct files in `map`.
    pub files_included: u32,
    /// Number of definition symbols listed in `map`. Reference symbols are never listed.
    pub symbols_included: u32,
    /// Wall-clock time for the whole request in milliseconds: cache open, the indexing pass,
    /// ranking and rendering. Always exceeds an `index` run's `duration_ms` on the same
    /// workspace; don't compare the two as speed measures.
    pub generation_time_ms: u64,
    /// Fraction of files indexed this request whose symbols came from the cache (0.0 to 1.0). `0.0` when no files were indexed.
    pub cache_hit_rate: f64,
}

/// A file included in the generated map.
#[derive(Debug, Serialize, JsonSchema)]
pub struct IncludedFile {
    /// Workspace-relative path of the file.
    pub path: String,
    /// File-level PageRank score. `0.0` when no ranking is available, such as after the fallback file listing.
    pub rank: f64,
    /// Definition symbols listed under this file in the map. Empty for files included without symbols, such as README files.
    pub symbols: Vec<IncludedSymbol>,
}

/// A symbol included in the generated map.
#[derive(Debug, Serialize, JsonSchema)]
pub struct IncludedSymbol {
    /// Symbol name.
    pub name: String,
    /// Definition line (1-indexed).
    pub line: u32,
    /// Symbol kind. Always `definition`, since only definitions are listed.
    pub kind: String,
}

// ─── IndexRepository ──────────────────────────────────────────────────────────

/// Request to explicitly trigger symbol extraction and caching.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct IndexRepositoryRequest {
    /// Absolute path to the repository root.
    pub workspace_path: String,
    /// Indexing options.
    #[serde(default)]
    pub options: IndexOptions,
}

/// Options for the index command.
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct IndexOptions {
    /// Force re-indexing even if cache is valid (default: false).
    #[serde(default)]
    pub force_reindex: bool,
    /// Only index files matching these glob patterns.
    #[serde(default)]
    pub file_patterns: Vec<String>,
    /// Exclude files matching these glob patterns.
    #[serde(default)]
    pub exclude_patterns: Vec<String>,
}

/// Response from the index command.
#[derive(Debug, Serialize, JsonSchema)]
pub struct IndexRepositoryResponse {
    /// Run status. Always `completed` on success.
    pub status: String,
    /// Statistics from this indexing run.
    pub statistics: IndexStats,
}

// ─── QuerySymbols ─────────────────────────────────────────────────────────────

/// Request to search for specific symbols.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct QuerySymbolsRequest {
    /// Absolute path to the repository root.
    pub workspace_path: String,
    /// Filters to apply to the cached symbols. See `SymbolQuery`.
    pub query: SymbolQuery,
}

/// Symbol search query parameters.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct SymbolQuery {
    /// Filter by symbol name (substring match).
    #[serde(default)]
    pub symbol_name: Option<String>,
    /// Filter by kind: "definition" or "reference".
    #[serde(default)]
    pub kind: Option<String>,
    /// Filter by file glob pattern.
    #[serde(default)]
    pub file_pattern: Option<String>,
}

/// Response from the query command.
#[derive(Debug, Serialize, JsonSchema)]
pub struct QuerySymbolsResponse {
    /// Matching symbols, ordered by file path.
    pub results: Vec<SymbolResult>,
}

/// A single symbol search result.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SymbolResult {
    /// Workspace-relative path of the file containing the symbol.
    pub file: String,
    /// Line of the symbol (1-indexed).
    pub line: u32,
    /// Symbol name.
    pub name: String,
    /// `definition` or `reference`.
    pub kind: String,
    /// Up to 5 source lines starting at the symbol's line, joined with newlines. If the file cannot be read, this is `file:line` instead.
    pub context: String,
}

// ─── GetCacheStatus ───────────────────────────────────────────────────────────

/// Request to get cache status for a workspace.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetCacheStatusRequest {
    /// Absolute path to the repository root.
    pub workspace_path: String,
}

/// Response from the cache status command.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GetCacheStatusResponse {
    /// Path to the SQLite cache database, with `cache_directory` resolved against the workspace.
    pub cache_path: String,
    /// Total on-disk size in bytes of the database file plus its WAL and SHM sidecar files.
    pub size_bytes: u64,
    /// Status of the `symbols` table.
    pub symbols: CacheTableStatus,
    /// Status of the `graph` table.
    pub graph: GraphCacheStatus,
    /// Status of the `rankings` table.
    pub rankings: RankingsCacheStatus,
    /// Status of the `maps` table.
    pub maps: CacheTableStatus,
    /// Cache schema version (`CACHE_VERSION`). A version change invalidates all cache entries.
    pub version: u32,
}

/// Status of a generic cache table.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CacheTableStatus {
    /// Number of entries in the table.
    pub entries: u64,
    /// Timestamp of the oldest entry as ISO 8601 UTC (`YYYY-MM-DDTHH:MM:SSZ`), or `null` if the table is empty.
    pub oldest_entry: Option<String>,
    /// Timestamp of the newest entry as ISO 8601 UTC (`YYYY-MM-DDTHH:MM:SSZ`), or `null` if the table is empty.
    pub newest_entry: Option<String>,
}

/// Status of the graph cache table.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GraphCacheStatus {
    /// Number of entries in the graph table.
    pub entries: u64,
    /// When the most recent graph was built, as ISO 8601 UTC, or `null` if none.
    pub built_at: Option<String>,
}

/// Status of the rankings cache table.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RankingsCacheStatus {
    /// Number of entries in the rankings table.
    pub entries: u64,
    /// When the most recent rankings were computed, as ISO 8601 UTC, or `null` if none.
    pub ranked_at: Option<String>,
}

// ─── ClearCache ───────────────────────────────────────────────────────────────

/// Request to clear part or all of the cache for a workspace.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ClearCacheRequest {
    /// Absolute path to the repository root.
    pub workspace_path: String,
    /// What to clear. See `ClearScope`.
    pub scope: ClearScope,
    /// Required when scope is "file".
    #[serde(default)]
    pub file_path: Option<String>,
}

/// Scope of cache clearing.
#[derive(Debug, Deserialize, PartialEq, Eq, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ClearScope {
    /// Clear all cache entries: symbols, graph, rankings, and maps.
    All,
    /// Clear symbol entries for files that no longer exist, then the downstream caches if any were removed.
    Stale,
    /// Clear the symbol entry for one file (`file_path`), then the downstream caches if it was cached.
    File,
}

impl ClearScope {
    /// Lowercase wire name of this scope: `all`, `stale`, or `file`.
    pub fn as_str(&self) -> &'static str {
        match self {
            ClearScope::All => "all",
            ClearScope::Stale => "stale",
            ClearScope::File => "file",
        }
    }
}

/// Response from the cache clear command.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ClearCacheResponse {
    /// Always `ok` on success.
    pub status: String,
    /// The scope that was cleared, as its wire name.
    pub scope: String,
}

// ─── Error types ──────────────────────────────────────────────────────────────

/// Machine-readable error code. Serialized as SCREAMING_SNAKE_CASE; these wire
/// strings are part of the public JSON contract and must not change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, strum::EnumIter, strum::IntoStaticStr)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[strum(serialize_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    /// The workspace path does not exist or is not a directory.
    InvalidWorkspace,
    /// `max_tokens` is below the minimum of 100.
    TokenBudgetTooSmall,
    /// Cached symbols could not be read from the cache database.
    CacheCorrupt,
    /// A file's parse exceeded `parser_timeout_seconds`. Reported per file in `IndexStats.errors`; it does not fail the request.
    ParseTimeout,
    /// The request is malformed, or a field required for the chosen operation is missing (for example, `file_path` with scope `file`).
    InvalidRequest,
    /// A SQLite operation failed while reading or writing the cache.
    IoError,
}

impl ErrorCode {
    /// The wire string for this code. Identical to the serde serialization.
    pub fn as_str(self) -> &'static str {
        self.into()
    }
}

/// Error response written to stdout when a command fails. The process exits with code 1.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ErrorResponse {
    /// The error details.
    pub error: ErrorDetail,
}

/// Details of an error response.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ErrorDetail {
    /// Machine-readable error code: one of the `ErrorCode` wire strings.
    pub code: String,
    /// Human-readable description of the error.
    pub message: String,
}

impl ErrorResponse {
    /// Build an error response with the given code and message.
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            error: ErrorDetail {
                code: code.as_str().to_string(),
                message: message.into(),
            },
        }
    }
}
