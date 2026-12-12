//! Symbol extraction for a workspace.
//!
//! Traverses files, parses each one that is not already cached, and writes the results
//! to the per-file symbol cache. Entries are reused while the file's mtime is unchanged.
//!
use crate::cache;
use crate::parser::registry::ParserRegistry;
use crate::service::types::ErrorCode;
use crate::traversal::{FileMetadata, SkipReason, TraversalResult, traverse_workspace};
use crate::types::{FileError, IndexConfig, IndexStats, ParseResult};
use rusqlite::Connection;
use std::path::Path;
use std::time::{Duration, Instant};
use tracing::{debug, info, warn};

/// Return the workspace-relative path string, falling back to the full path if strip fails.
///
/// The result is rebuilt from `Path::components()` joined with `/`, so it is the
/// same on every host OS (no native `\` separators on Windows). Redundant
/// separators and `.` components are dropped. Non-UTF-8 components are rendered
/// lossily, one component at a time.
pub(crate) fn relative_path_str(path: &std::path::Path, workspace: &std::path::Path) -> String {
    crate::paths::join_components(path.strip_prefix(workspace).unwrap_or(path))
}

/// Whether a traversal skip is an ignore-rule exclusion (gitignore, `.gazetteerignore`,
/// or `exclude_patterns`). Such files are out of scope and never counted in
/// `files_scanned` or `files_skipped`; every other skip reason is a file that was
/// considered and rejected, and is counted.
fn is_out_of_scope(reason: &SkipReason) -> bool {
    matches!(
        reason,
        SkipReason::Gitignore | SkipReason::GazetteerIgnore | SkipReason::ExcludePattern
    )
}

/// Default parse timeout: 30 seconds per file.
pub const DEFAULT_PARSE_TIMEOUT_MS: u64 = 30_000;

/// Run a parse that can be cancelled, with a deadline `timeout` from now.
///
/// `parse_fn` receives a cancellation check that turns true once the deadline
/// has passed. The parser polls it at safe points and aborts, so a slow file
/// stops at the deadline instead of running to completion. Returns `None` when
/// the parse was cancelled, which the caller reports as a parse timeout.
fn parse_with_timeout(
    parse_fn: impl FnOnce(&dyn Fn() -> bool) -> Option<ParseResult>,
    timeout: Duration,
) -> Option<ParseResult> {
    let deadline = Instant::now() + timeout;
    parse_fn(&|| Instant::now() >= deadline)
}

/// Index a workspace: traverse files, parse symbols, update the SQLite cache.
///
/// The `parser_registry` and `meta` are injectable for testing.
pub fn index_workspace(
    workspace_path: &Path,
    config: &IndexConfig,
    conn: &Connection,
    registry: &ParserRegistry,
    meta: &dyn FileMetadata,
    force_reindex: bool,
) -> IndexStats {
    let start = Instant::now();

    let traversal = traverse_workspace(workspace_path, config, meta, false, |path| {
        registry.get_parser_for_path(path).is_some()
    });
    let mut stats = index_traversal(
        workspace_path,
        &traversal,
        config,
        conn,
        registry,
        meta,
        force_reindex,
    );

    // Reported duration covers the traversal too.
    stats.duration_ms = start.elapsed().as_millis() as u64;
    info!(
        files_indexed = stats.files_indexed,
        files_cached = stats.files_cached,
        files_skipped = stats.files_skipped,
        total_symbols = stats.total_symbols,
        duration_ms = stats.duration_ms,
        "indexing complete"
    );

    stats
}

/// Index the files of an already-computed traversal: per-file cache lookup, parse, and
/// cache write, plus the traversal-level counts and errors.
///
/// `traversal` must come from [`crate::traversal::traverse_workspace`] over the same
/// `workspace_path` and `config`, with the registry's parser check. `config` is read only
/// for `parse_timeout_ms`. The returned `duration_ms` is left at zero for the caller to fill
/// in, since the caller decides what time to report.
pub fn index_traversal(
    workspace_path: &Path,
    traversal: &TraversalResult,
    config: &IndexConfig,
    conn: &Connection,
    registry: &ParserRegistry,
    meta: &dyn FileMetadata,
    force_reindex: bool,
) -> IndexStats {
    let mut stats = IndexStats::default();

    // Files excluded by .gitignore, .gazetteerignore, or exclude_patterns were never in
    // scope for indexing (the traversal only attributes the reason for direct children of
    // in-scope directories, so nested files in excluded directories are not reported at
    // all), so they are not counted as scanned or skipped.
    let counted_skips = traversal
        .skipped
        .iter()
        .filter(|(_, reason)| !is_out_of_scope(reason))
        .count() as u64;
    stats.files_skipped = counted_skips + traversal.errors.len() as u64;
    stats.files_scanned = traversal.files.len() as u64 + stats.files_skipped;

    // Traversal-level IO errors (e.g. permission denied) go directly into stats.errors.
    for (path, error) in &traversal.errors {
        let rel = relative_path_str(path, workspace_path);
        stats.errors.push(crate::types::FileError {
            file: rel,
            error: error.clone(),
        });
    }

    for file_path in &traversal.files {
        // Use workspace-relative path as the canonical key.
        let rel_path = relative_path_str(file_path, workspace_path);

        // Resolve the parser first: its identity is part of the symbols cache key.
        let parser = match registry.get_parser_for_path(file_path) {
            Some(p) => p,
            None => {
                warn!(file = %rel_path, "no parser found (should not happen after traversal filter)");
                continue;
            }
        };

        // Get file mtime
        let mtime = match get_mtime(file_path) {
            Ok(m) => m,
            Err(e) => {
                warn!(file = %rel_path, error = %e, "could not read mtime");
                stats.errors.push(FileError {
                    file: rel_path,
                    error: e.to_string(),
                });
                stats.files_skipped += 1;
                continue;
            }
        };

        // Check cache (unless force_reindex)
        if !force_reindex {
            match cache::get_cached_symbols(conn, &rel_path, mtime, parser.parser_id()) {
                Ok(Some(cached)) => {
                    debug!(file = %rel_path, "symbols cache hit");
                    stats.files_cached += 1;
                    stats.files_indexed += 1;
                    stats.total_symbols += cached.symbols.len() as u64;
                    continue;
                }
                Ok(None) => {}
                Err(e) => {
                    warn!(file = %rel_path, error = %e, "cache lookup error");
                }
            }
        }

        // Read file content
        let content = match meta.read_to_string(file_path) {
            Ok(c) => c,
            Err(e) => {
                warn!(file = %rel_path, error = %e, "could not read file");
                stats.errors.push(FileError {
                    file: rel_path,
                    error: e.to_string(),
                });
                stats.files_skipped += 1;
                continue;
            }
        };

        // Parse (with optional timeout)
        let mut result = if config.parse_timeout_ms > 0 {
            let timeout = Duration::from_millis(config.parse_timeout_ms);
            match parse_with_timeout(
                |is_cancelled| parser.parse_cancellable(&content, &rel_path, is_cancelled),
                timeout,
            ) {
                Some(r) => r,
                None => {
                    warn!(file = %rel_path, timeout_ms = config.parse_timeout_ms, "parse timed out");
                    stats.files_skipped += 1;
                    stats.errors.push(FileError {
                        file: rel_path,
                        error: ErrorCode::ParseTimeout.as_str().to_string(),
                    });
                    continue;
                }
            }
        } else {
            parser.parse(&content, &rel_path)
        };

        if !result.success {
            warn!(file = %rel_path, "tree-sitter parse failed, retrying with regex fallback");
            let fallback_parser = registry.get_fallback_parser();
            let fallback_result = fallback_parser.parse(&content, &rel_path);

            if !fallback_result.success || fallback_result.symbols.is_empty() {
                warn!(file = %rel_path, "regex fallback also failed, skipping");
                let error = if !fallback_result.errors.is_empty() {
                    fallback_result.errors.join("; ")
                } else {
                    result.errors.join("; ")
                };
                stats.files_skipped += 1;
                stats.errors.push(FileError {
                    file: rel_path,
                    error,
                });
                continue;
            }

            warn!(file = %rel_path, "tree-sitter parse failed, regex fallback succeeded");
            result = fallback_result;
        }

        // Store in cache under the primary parser's id. A regex-fallback result is
        // deterministic for a given (path, content), and the fallback's code is
        // covered by CACHE_VERSION, so the primary id is sufficient.
        if let Err(e) =
            cache::put_cached_symbols(conn, &rel_path, mtime, parser.parser_id(), &result.symbols)
        {
            warn!(file = %rel_path, error = %e, "failed to write symbols cache");
        }

        stats.total_symbols += result.symbols.len() as u64;
        stats.files_indexed += 1;
        debug!(file = %rel_path, symbols = result.symbols.len(), "indexed file");
    }

    stats
}

/// Get the mtime of a file as Unix seconds.
pub fn get_mtime(path: &Path) -> std::io::Result<i64> {
    use std::time::UNIX_EPOCH;
    let meta = std::fs::metadata(path)?;
    let mtime = meta
        .modified()?
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    Ok(mtime)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Multi-component workspace-relative paths render as `/`-joined components,
    /// built from `Path::components()` (never the host-native separator).
    #[test]
    fn test_relative_path_str_joins_components_with_forward_slash() {
        let ws = Path::new("/ws");

        let mut built = ws.to_path_buf();
        built.push("sub");
        built.push("dir");
        built.push("file.rs");
        assert_eq!(relative_path_str(&built, ws), "sub/dir/file.rs");

        assert_eq!(
            relative_path_str(Path::new("/ws/sub/dir/file.rs"), ws),
            "sub/dir/file.rs"
        );
    }

    /// Redundant separators, trailing separators, and `.` components must not
    /// leak into the canonical key — they are normalized away by `components()`.
    #[test]
    fn test_relative_path_str_normalizes_redundant_components() {
        let ws = Path::new("/ws");

        assert_eq!(
            relative_path_str(Path::new("/ws/sub//dir/file.rs"), ws),
            "sub/dir/file.rs"
        );
        assert_eq!(relative_path_str(Path::new("/ws/sub/dir/"), ws), "sub/dir");
        assert_eq!(
            relative_path_str(Path::new("/ws/./sub/file.rs"), ws),
            "sub/file.rs"
        );
    }

    /// When the path is not under the workspace, the full path is returned
    /// (still rebuilt from components, so it stays `/`-separated).
    #[test]
    fn test_relative_path_str_falls_back_to_full_path_outside_workspace() {
        let ws = Path::new("/ws");
        assert_eq!(
            relative_path_str(Path::new("/elsewhere/file.rs"), ws),
            "/elsewhere/file.rs"
        );
    }

    /// `parse_with_timeout` hands the parse a cancellation check that fires once
    /// the timeout elapses; a parse that honours it returns None.
    #[test]
    fn test_parse_with_timeout_returns_none_when_cancelled() {
        use crate::types::ParseResult;

        // A cooperative parse that polls the check between steps. The loop bound
        // keeps a broken implementation from hanging the test.
        let cooperative_parse = |is_cancelled: &dyn Fn() -> bool| -> Option<ParseResult> {
            for _ in 0..10_000 {
                if is_cancelled() {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            panic!("cancellation check never fired within the timeout");
        };

        let result = parse_with_timeout(cooperative_parse, Duration::from_millis(5));
        assert!(
            result.is_none(),
            "parse_with_timeout must return None once the parse is cancelled"
        );
    }

    /// `parse_with_timeout` returns Some when the parse completes before the
    /// deadline, and the cancellation check stays false until the deadline.
    #[test]
    fn test_parse_with_timeout_returns_some_when_fast() {
        use crate::types::{ParseResult, Symbol};

        let fast_parse = |is_cancelled: &dyn Fn() -> bool| -> Option<ParseResult> {
            assert!(!is_cancelled(), "check must not fire before the deadline");
            Some(ParseResult {
                symbols: vec![Symbol {
                    name: "bar".to_string(),
                    line: 1,
                    kind: crate::types::SymbolKind::Definition,
                    metadata: None,
                }],
                success: true,
                errors: vec![],
            })
        };

        let result = parse_with_timeout(fast_parse, Duration::from_secs(30));
        assert!(
            result.is_some(),
            "parse_with_timeout must return Some when parse completes within timeout"
        );
        assert_eq!(result.unwrap().symbols[0].name, "bar");
    }

    #[test]
    fn test_indexer_uses_fallback_when_parser_fails() {
        use crate::cache;
        use crate::parser::Parser;
        use crate::traversal::RealFileMetadata;
        use crate::types::{ParseResult, SymbolKind};

        struct FailingParser;

        impl Parser for FailingParser {
            fn language_name(&self) -> &str {
                "failing"
            }

            fn supported_extensions(&self) -> Vec<String> {
                vec!["foo".to_string()]
            }

            fn parse(&self, _code: &str, _file_path: &str) -> ParseResult {
                ParseResult {
                    success: false,
                    symbols: vec![],
                    errors: vec!["simulated parse failure".to_string()],
                }
            }
        }

        let tmp = tempfile::TempDir::new().unwrap();
        let workspace = tmp.path();
        let file_path = workspace.join("sample.foo");
        std::fs::write(&file_path, "def hello():\n    pass\n").unwrap();

        let conn = cache::open_memory_cache().unwrap();
        let config = IndexConfig::default();

        let mut registry = ParserRegistry::new();
        registry.register(Box::new(FailingParser));

        let meta = RealFileMetadata;
        let stats = index_workspace(workspace, &config, &conn, &registry, &meta, false);

        assert_eq!(
            stats.files_indexed, 1,
            "file should be indexed via fallback"
        );
        assert_eq!(stats.files_skipped, 0, "file should not be skipped");
        assert!(stats.errors.is_empty(), "no errors should be recorded");

        let mtime = get_mtime(&file_path).unwrap();
        let cached = cache::get_cached_symbols(&conn, "sample.foo", mtime, "failing")
            .unwrap()
            .expect("symbols should be cached after fallback parse");
        assert!(
            cached
                .symbols
                .iter()
                .any(|s| s.name == "hello" && s.kind == SymbolKind::Definition),
            "fallback symbols should include definition 'hello'"
        );
    }
}
