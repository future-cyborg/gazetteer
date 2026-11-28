use crate::ranking::RankedSymbol;
use crate::types::SymbolKind;
use std::collections::HashMap;

use super::MapRequest;
use super::render_util::{get_file_lines, symbol_context_lines};

pub(super) fn render_json_grouped(
    file_order: &[String],
    file_symbols: &HashMap<String, Vec<RankedSymbol>>,
    req: &MapRequest<'_>,
) -> String {
    let file_entries: Vec<serde_json::Value> = file_order
        .iter()
        .map(|file| {
            let syms = &file_symbols[file];
            let file_lines = get_file_lines(req.file_contents, file);

            let symbols: Vec<serde_json::Value> = syms
                .iter()
                .filter(|s| s.kind == SymbolKind::Definition)
                .map(|s| {
                    let context = symbol_context_lines(&file_lines, s, 5, req.line_truncation);
                    serde_json::json!({
                        "name": s.name,
                        "line": s.line,
                        "context": context,
                    })
                })
                .collect();

            serde_json::json!({
                "path": file,
                "symbols": symbols,
            })
        })
        .collect();

    serde_json::to_string_pretty(&serde_json::json!({ "files": file_entries })).unwrap_or_default()
}
