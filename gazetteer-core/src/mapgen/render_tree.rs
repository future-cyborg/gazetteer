use crate::ranking::RankedSymbol;
use crate::types::SymbolKind;
use std::collections::{HashMap, HashSet};

use super::MapRequest;
use super::render_util::{expand_loi, get_file_lines, truncate_str};

pub(super) fn render_tree_grouped(
    file_order: &[String],
    file_symbols: &HashMap<String, Vec<RankedSymbol>>,
    req: &MapRequest<'_>,
) -> String {
    let mut out = String::new();

    for file in file_order {
        let syms = &file_symbols[file];

        if syms.is_empty() {
            // Special file with no symbols — just the filename
            out.push_str(file);
            out.push('\n');
            out.push('\n');
            continue;
        }

        out.push_str(file);
        out.push_str(":\n");

        // Lines of interest: definition line numbers (1-indexed)
        let loi: HashSet<u32> = syms
            .iter()
            .filter(|s| s.kind == SymbolKind::Definition)
            .map(|s| s.line)
            .collect();

        // Get actual file lines
        let file_lines = get_file_lines(req.file_contents, file);

        // Phase 1 — Context expansion: expand LOI with parent scope headers
        let show_lines = if let Some(ref lines) = file_lines {
            expand_loi(&loi, lines)
        } else {
            loi.clone()
        };

        let max_line = show_lines.iter().copied().max().unwrap_or(0);
        // Total lines in the file — needed to emit a trailing ⋮ if the last shown
        // line is not the last line of the file.
        let total_lines = file_lines
            .as_ref()
            .map(|l| l.len() as u32)
            .unwrap_or(max_line);

        // Phase 2 — Rendering algorithm
        // dots = true means "a ⋮ gap marker is needed before the next shown line"
        // Initialize: if line 1 is not shown, we start with a leading gap.
        let mut dots = !show_lines.contains(&1u32);

        for line_num in 1..=total_lines {
            if show_lines.contains(&line_num) {
                if dots {
                    out.push_str("⋮\n");
                }
                dots = false;

                let content = if let Some(ref lines) = file_lines {
                    let idx = (line_num as usize).saturating_sub(1);
                    lines.get(idx).copied().unwrap_or("")
                } else {
                    syms.iter()
                        .find(|s| s.line == line_num)
                        .map(|s| s.name.as_str())
                        .unwrap_or("")
                };
                let truncated = truncate_str(content, req.line_truncation);
                out.push('│');
                out.push_str(&truncated);
                out.push('\n');
            } else {
                // Hidden line: mark that a gap exists (next shown line needs ⋮)
                dots = true;
            }
        }

        // Emit trailing ⋮ if the last shown line is not the last line of the file
        if dots && max_line < total_lines {
            out.push_str("⋮\n");
        }

        out.push('\n');
    }

    out
}
