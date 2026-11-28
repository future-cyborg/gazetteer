//! Symbol query service operation.
use super::types::*;
use super::{WorkspaceContext, load_all_symbols};
use crate::service::util;

/// Search cached symbols by name, kind, and file glob. Backs `gazetteer query`.
///
/// Reads the symbol cache only. Run an index first so it is populated.
pub fn service_query_symbols(
    req: QuerySymbolsRequest,
) -> Result<QuerySymbolsResponse, ErrorResponse> {
    let WorkspaceContext {
        workspace, conn, ..
    } = WorkspaceContext::open(&req.workspace_path)?;

    let symbol_cache = load_all_symbols(&conn)?;

    let mut results = Vec::new();

    let mut file_paths: Vec<&String> = symbol_cache.keys().collect();
    file_paths.sort();
    for file_path in file_paths {
        let cached = &symbol_cache[file_path];
        // Apply file_pattern filter
        if let Some(ref pattern) = req.query.file_pattern {
            // Real glob matching via the `ignore` crate (supports **/*.py, etc.)
            if !util::glob_match(pattern, file_path) {
                continue;
            }
        }

        // Read file once per file, not once per symbol (file_path is workspace-relative)
        let abs_file = workspace.join(file_path);
        let file_lines: Option<Vec<String>> = std::fs::read_to_string(&abs_file)
            .ok()
            .map(|content| content.lines().map(|l| l.to_string()).collect());

        for sym in &cached.symbols {
            // Filter by symbol_name
            if let Some(ref name) = req.query.symbol_name {
                if !sym.name.contains(name.as_str()) {
                    continue;
                }
            }
            // Filter by kind
            if let Some(ref kind) = req.query.kind {
                if sym.kind.to_string() != *kind {
                    continue;
                }
            }

            // Multi-line context: up to 5 lines starting at the symbol's line
            let context = file_lines
                .as_ref()
                .map(|lines| {
                    let start = (sym.line as usize).saturating_sub(1);
                    let end = (start + 5).min(lines.len());
                    lines[start..end].join("\n")
                })
                .unwrap_or_else(|| format!("{}:{}", file_path, sym.line));

            results.push(SymbolResult {
                file: file_path.clone(),
                line: sym.line,
                name: sym.name.clone(),
                kind: sym.kind.to_string(),
                context,
            });
        }
    }

    Ok(QuerySymbolsResponse { results })
}
