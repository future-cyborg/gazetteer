//! Global and workspace configuration.
//!
//! [`GlobalConfig`] is loaded from `~/.config/gazetteer/config.json` (or the path in
//! `GAZETTEER_CONFIG`). [`WorkspaceConfig`] is loaded from `.gazetteer.config.json` in
//! the workspace root. A malformed file logs a warning and falls back to defaults.
//!
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use tracing::warn;

/// Global configuration with system-wide defaults.
///
/// These values apply to all workspaces unless overridden by workspace config
/// or request-level parameters.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GlobalConfig {
    /// Path to the SQLite cache file (default: `.gazetteer.db` relative to workspace).
    #[serde(default = "default_cache_directory")]
    pub cache_directory: String,
    /// Default token budget when not specified in the request.
    #[serde(default = "default_token_budget")]
    pub default_token_budget: u32,
    /// Default refresh mode when not specified in the request.
    #[serde(default = "default_refresh_mode")]
    pub default_refresh_mode: String,
    /// Maximum seconds allowed for parsing a single file before timing out.
    #[serde(default = "default_parser_timeout_seconds")]
    pub parser_timeout_seconds: u32,
    /// Maximum file size in bytes; larger files are skipped during traversal.
    #[serde(default = "default_max_file_size_bytes")]
    pub max_file_size_bytes: u64,
    /// Token budget multiplier applied when no active files are provided.
    #[serde(default = "default_multiplier_when_no_active_files")]
    pub multiplier_when_no_active_files: u32,
    /// Number of top-ranked symbols reserved per active file, per exact
    /// `mentioned_identifiers` match, and per special file that has ranked
    /// symbols — guaranteeing they appear in the generated map ahead of the
    /// general rank-based budget cutoff, even if their individual symbol
    /// ranks would otherwise be cut.
    #[serde(default = "default_reserved_symbols_per_file")]
    pub reserved_symbols_per_file: u32,
    /// Whether to index git submodules.
    #[serde(default)]
    pub index_submodules: bool,
    /// Glob patterns to exclude from traversal.
    #[serde(default = "default_exclude_patterns")]
    pub exclude_patterns: Vec<String>,
}

/// Load a JSON config file, returning `T::default()` if the file is absent or malformed.
/// Logs a warning on malformed JSON.
fn load_json_config<T: Default + DeserializeOwned>(path: &Path, label: &str) -> T {
    match std::fs::read_to_string(path) {
        Ok(content) => match serde_json::from_str(&content) {
            Ok(cfg) => cfg,
            Err(e) => {
                warn!(path = %path.display(), error = %e, "malformed {label} — using defaults");
                T::default()
            }
        },
        Err(_) => T::default(),
    }
}

fn default_cache_directory() -> String {
    ".gazetteer.db".to_string()
}
fn default_token_budget() -> u32 {
    1024
}
fn default_refresh_mode() -> String {
    "auto".to_string()
}
fn default_parser_timeout_seconds() -> u32 {
    30
}
fn default_max_file_size_bytes() -> u64 {
    10 * 1024 * 1024
} // 10 MB
fn default_multiplier_when_no_active_files() -> u32 {
    8
}
fn default_reserved_symbols_per_file() -> u32 {
    4
}
fn default_exclude_patterns() -> Vec<String> {
    let mut patterns = vec![
        "**/node_modules/**".to_string(),
        "**/dist/**".to_string(),
        "**/.git/**".to_string(),
        "**/vendor/**".to_string(),
    ];
    patterns.extend(crate::traversal::LOCK_FILES.iter().map(|s| s.to_string()));
    patterns
}

impl Default for GlobalConfig {
    fn default() -> Self {
        Self {
            cache_directory: default_cache_directory(),
            default_token_budget: default_token_budget(),
            default_refresh_mode: default_refresh_mode(),
            parser_timeout_seconds: default_parser_timeout_seconds(),
            max_file_size_bytes: default_max_file_size_bytes(),
            multiplier_when_no_active_files: default_multiplier_when_no_active_files(),
            reserved_symbols_per_file: default_reserved_symbols_per_file(),
            index_submodules: false,
            exclude_patterns: default_exclude_patterns(),
        }
    }
}

impl GlobalConfig {
    /// Load global config from `~/.config/gazetteer/config.json`, returning
    /// defaults if the file does not exist.
    ///
    /// If the file exists but contains malformed JSON, a warning is logged and
    /// the default config is returned.
    pub fn load() -> Self {
        let config_path = if let Ok(env_path) = std::env::var("GAZETTEER_CONFIG") {
            std::path::PathBuf::from(env_path)
        } else {
            let Some(path) = dirs::config_dir().map(|d| d.join("gazetteer").join("config.json"))
            else {
                return Self::default();
            };
            path
        };
        load_json_config(&config_path, "~/.config/gazetteer/config.json")
    }
}

/// Workspace-level configuration loaded from `{workspace}/.gazetteer.config.json`.
///
/// Overrides global config for the specific workspace. Only the fields listed
/// below are supported here; global-only fields live in [`GlobalConfig`].
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WorkspaceConfig {
    /// Config file format version. Read from `.gazetteer.config.json` but not currently acted on.
    #[serde(default)]
    pub version: u32,
    /// Extra glob patterns excluded from traversal for this workspace. Added to the global `exclude_patterns`; request-level patterns are added on top.
    #[serde(default)]
    pub exclude_patterns: Vec<String>,
    /// Map from a glob pattern (e.g. `"*.inc"`, `"Makefile"`) to a language name. The pattern's extension is routed to that language's parser, or to the regex fallback if the language is not registered.
    #[serde(default)]
    pub language_overrides: HashMap<String, String>,
}

impl WorkspaceConfig {
    /// Load config from `{workspace}/.gazetteer.config.json`, returning default if not found.
    ///
    /// If the file exists but contains malformed JSON, a warning is logged and
    /// the default config is returned.
    pub fn load(workspace_path: &std::path::Path) -> Self {
        let config_path = workspace_path.join(".gazetteer.config.json");
        load_json_config(&config_path, ".gazetteer.config.json")
    }
}
