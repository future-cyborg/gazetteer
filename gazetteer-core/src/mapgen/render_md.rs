use crate::ranking::RankedSymbol;
use crate::types::SymbolKind;
use std::collections::HashMap;

use super::MapRequest;
use super::render_util::{get_file_lines, symbol_context_lines};

/// Map a file extension to a full language name for Markdown code fences.
fn ext_to_language(ext: &str) -> &str {
    match ext {
        "js" | "mjs" | "cjs" => "javascript",
        "ts" | "mts" | "cts" => "typescript",
        "tsx" => "tsx",
        "jsx" => "jsx",
        "py" => "python",
        "rs" => "rust",
        "go" => "go",
        "c" | "h" => "c",
        "cpp" | "cc" | "cxx" | "hpp" => "cpp",
        "java" => "java",
        "rb" => "ruby",
        "sh" | "bash" => "bash",
        "erl" | "hrl" => "erlang",
        "ex" | "exs" => "elixir",
        "swift" => "swift",
        "kt" | "kts" => "kotlin",
        "cs" => "csharp",
        "php" => "php",
        "yaml" | "yml" => "yaml",
        "json" => "json",
        "toml" => "toml",
        "md" | "markdown" => "markdown",
        other => other,
    }
}

pub(super) fn render_markdown_grouped(
    file_order: &[String],
    file_symbols: &HashMap<String, Vec<RankedSymbol>>,
    req: &MapRequest<'_>,
) -> String {
    let mut out = String::from("# Repository Map\n\n");

    for file in file_order {
        out.push_str(&format!("## {file}\n\n"));

        let syms = &file_symbols[file];
        let file_lines = get_file_lines(req.file_contents, file);

        let ext = std::path::Path::new(file)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("");
        let lang = ext_to_language(ext);

        for sym in syms.iter().filter(|s| s.kind == SymbolKind::Definition) {
            let context = symbol_context_lines(&file_lines, sym, 5, req.line_truncation);
            out.push_str(&format!(
                "**`{}`** (line {})\n```{lang}\n{}\n```\n\n",
                sym.name, sym.line, context
            ));
        }
    }

    out
}
