//! High-level service operations that tie all pipeline stages together.
//!
//! Each public function corresponds to one CLI command and follows the same pattern:
//! validate the workspace path, open the cache, run the pipeline, return a response.
//!
//! The pipeline for [`generate::service_generate_map`] is:
//! `index → build graph → compute rankings → generate map`
//!
//! All other commands are simpler: they open the cache and perform a single operation.
use crate::cache;
use crate::config::{GlobalConfig, WorkspaceConfig};
use crate::parser::registry::ParserRegistry;
use crate::traversal::RealFileMetadata;
use crate::types::IndexConfig;
use rusqlite::Connection;
use std::collections::HashMap;
use std::path::Path;

pub mod cache_ops;
pub mod generate;
pub mod index;
pub mod query;
pub mod types;
pub mod util;

pub use cache_ops::{service_clear_cache, service_get_cache_status};
pub use generate::service_generate_map;
pub use index::service_index_repository;
pub use query::service_query_symbols;
pub use types::*;

// ─── Shared workspace helpers ─────────────────────────────────────────────────

pub(super) fn open_workspace_cache(workspace_path: &Path, cache_dir: &str) -> Connection {
    let db_path = if std::path::Path::new(cache_dir).is_absolute() {
        std::path::PathBuf::from(cache_dir)
    } else {
        workspace_path.join(cache_dir)
    };
    match cache::open_cache_at(&db_path) {
        Ok(conn) => conn,
        Err(e) => {
            // Strategy 4: disable cache on corruption — fall back to in-memory.
            tracing::warn!(error = %e, "cache corrupt or unreadable — falling back to in-memory cache");
            cache::open_memory_cache().expect("in-memory SQLite must always succeed")
        }
    }
}

pub(super) fn validate_workspace(
    workspace_path: &str,
) -> Result<std::path::PathBuf, ErrorResponse> {
    let path = std::path::PathBuf::from(workspace_path);
    if !path.exists() || !path.is_dir() {
        return Err(ErrorResponse::new(
            ErrorCode::InvalidWorkspace,
            format!("workspace path does not exist: {workspace_path}"),
        ));
    }
    Ok(path)
}

pub(super) fn load_all_symbols(
    conn: &Connection,
) -> Result<HashMap<String, crate::types::CachedSymbols>, ErrorResponse> {
    cache::get_all_cached_symbols(conn)
        .map(|v| v.into_iter().collect())
        .map_err(|e| ErrorResponse::new(ErrorCode::CacheCorrupt, e.to_string()))
}

/// Common workspace setup: validated path + global config + open cache connection.
pub(super) struct WorkspaceContext {
    pub(super) workspace: std::path::PathBuf,
    pub(super) global_config: GlobalConfig,
    pub(super) conn: Connection,
}

impl WorkspaceContext {
    pub(super) fn open(workspace_path: &str) -> Result<Self, ErrorResponse> {
        let workspace = validate_workspace(workspace_path)?;
        let global_config = GlobalConfig::load();
        let conn = open_workspace_cache(&workspace, &global_config.cache_directory);
        Ok(Self {
            workspace,
            global_config,
            conn,
        })
    }
}

/// Extension trait to convert rusqlite errors into IO_ERROR responses.
pub(super) trait IntoIoError<T> {
    fn io_err(self) -> Result<T, ErrorResponse>;
}

impl<T> IntoIoError<T> for rusqlite::Result<T> {
    fn io_err(self) -> Result<T, ErrorResponse> {
        self.map_err(|e| ErrorResponse::new(ErrorCode::IoError, e.to_string()))
    }
}

/// Build the base index config and parser registry from global + workspace config.
///
/// Global config provides system-wide defaults; workspace config overrides
/// them for the specific workspace.
pub(super) fn workspace_setup_with_config(
    workspace: &std::path::Path,
    global_config: &GlobalConfig,
) -> (
    WorkspaceConfig,
    IndexConfig,
    ParserRegistry,
    RealFileMetadata,
) {
    let ws_config = WorkspaceConfig::load(workspace);
    let mut index_config = IndexConfig::default();
    // Workspace exclude_patterns extend global defaults
    index_config
        .exclude_patterns
        .extend(global_config.exclude_patterns.clone());
    index_config
        .exclude_patterns
        .extend(ws_config.exclude_patterns.clone());
    index_config.index_submodules = global_config.index_submodules;
    index_config.max_file_size_bytes = global_config.max_file_size_bytes;
    index_config.parse_timeout_ms = u64::from(global_config.parser_timeout_seconds) * 1000;
    let mut registry = ParserRegistry::new();
    registry.apply_language_overrides(&ws_config.language_overrides);
    (ws_config, index_config, registry, RealFileMetadata)
}
