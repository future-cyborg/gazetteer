//! Repository indexing service operation.
use crate::indexer::index_workspace;

use super::types::*;
use super::{WorkspaceContext, workspace_setup_with_config};

/// Index a workspace's symbols into the cache without generating a map. Backs `gazetteer index`.
pub fn service_index_repository(
    req: IndexRepositoryRequest,
) -> Result<IndexRepositoryResponse, ErrorResponse> {
    let WorkspaceContext {
        workspace,
        global_config,
        conn,
    } = WorkspaceContext::open(&req.workspace_path)?;
    let (_ws_config, mut index_config, registry, meta) =
        workspace_setup_with_config(&workspace, &global_config);
    index_config
        .exclude_patterns
        .extend(req.options.exclude_patterns);
    index_config.file_patterns.extend(req.options.file_patterns);

    let stats = index_workspace(
        &workspace,
        &index_config,
        &conn,
        &registry,
        &meta,
        req.options.force_reindex,
    );

    Ok(IndexRepositoryResponse {
        status: "completed".to_string(),
        statistics: stats,
    })
}
