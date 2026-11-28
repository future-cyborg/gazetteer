//! Cache status and clear service operations.
use super::types::*;
use super::{IntoIoError, WorkspaceContext, util};
use crate::cache;

/// Report cache location, size, per-table entry counts, and timestamps for a workspace. Backs `gazetteer cache status`.
pub fn service_get_cache_status(
    req: GetCacheStatusRequest,
) -> Result<GetCacheStatusResponse, ErrorResponse> {
    let WorkspaceContext {
        workspace,
        global_config,
        conn,
    } = WorkspaceContext::open(&req.workspace_path)?;
    let db_path = if std::path::Path::new(&global_config.cache_directory).is_absolute() {
        std::path::PathBuf::from(&global_config.cache_directory)
    } else {
        workspace.join(&global_config.cache_directory)
    };

    let size_bytes = {
        let main = std::fs::metadata(&db_path).map(|m| m.len()).unwrap_or(0);
        let wal = std::fs::metadata(db_path.with_extension("db-wal"))
            .map(|m| m.len())
            .unwrap_or(0);
        let shm = std::fs::metadata(db_path.with_extension("db-shm"))
            .map(|m| m.len())
            .unwrap_or(0);
        main + wal + shm
    };

    let sym_stats = cache::symbols_stats(&conn).unwrap_or_default();
    let graph_stats = cache::graph_stats(&conn).unwrap_or_default();
    let rank_stats = cache::rankings_stats(&conn).unwrap_or_default();
    let map_stats = cache::maps_stats(&conn).unwrap_or_default();

    Ok(GetCacheStatusResponse {
        cache_path: db_path.to_string_lossy().to_string(),
        size_bytes,
        symbols: CacheTableStatus {
            entries: sym_stats.entries,
            oldest_entry: util::ts_to_str(sym_stats.oldest_entry),
            newest_entry: util::ts_to_str(sym_stats.newest_entry),
        },
        graph: GraphCacheStatus {
            entries: graph_stats.entries,
            built_at: util::ts_to_str(graph_stats.newest_entry),
        },
        rankings: RankingsCacheStatus {
            entries: rank_stats.entries,
            ranked_at: util::ts_to_str(rank_stats.newest_entry),
        },
        maps: CacheTableStatus {
            entries: map_stats.entries,
            oldest_entry: util::ts_to_str(map_stats.oldest_entry),
            newest_entry: util::ts_to_str(map_stats.newest_entry),
        },
        version: crate::types::CACHE_VERSION,
    })
}

/// Clear part or all of a workspace's cache according to `scope`. Backs `gazetteer cache clear`.
///
/// Returns `InvalidRequest` when `scope` is `file` and `file_path` is missing.
pub fn service_clear_cache(req: ClearCacheRequest) -> Result<ClearCacheResponse, ErrorResponse> {
    let WorkspaceContext {
        workspace, conn, ..
    } = WorkspaceContext::open(&req.workspace_path)?;

    match req.scope {
        ClearScope::All => {
            cache::clear_all(&conn).io_err()?;
        }
        ClearScope::Stale => {
            let deleted = cache::delete_stale_symbols(&conn, workspace.as_ref()).io_err()?;
            // If any stale symbols were removed, the graph/rankings/maps caches are
            // now inconsistent — clear them so the fingerprint chain stays valid.
            if deleted > 0 {
                cache::clear_downstream_caches(&conn).io_err()?;
            }
        }
        ClearScope::File => {
            match req.file_path {
                Some(ref file_path) => {
                    let file_path = crate::paths::normalize_path_str(file_path);
                    let deleted = cache::delete_cached_symbols(&conn, &file_path).io_err()?;
                    // Only cascade to downstream caches if the file was actually cached.
                    // If the file was not in the symbols cache, the downstream caches are
                    // already consistent — clearing them unnecessarily would discard valid
                    // graph/rankings/maps data.
                    if deleted > 0 {
                        cache::clear_downstream_caches(&conn).io_err()?;
                    }
                }
                None => {
                    return Err(ErrorResponse::new(
                        ErrorCode::InvalidRequest,
                        "scope \"file\" requires a file_path parameter",
                    ));
                }
            }
        }
    }

    Ok(ClearCacheResponse {
        status: "ok".to_string(),
        scope: req.scope.as_str().to_string(),
    })
}
