use crate::ranking::RankedSymbol;
use std::collections::{HashMap, HashSet};

/// Get the lines of a file from the file_contents map.
pub(super) fn get_file_lines<'a>(
    file_contents: &'a HashMap<String, String>,
    file: &str,
) -> Option<Vec<&'a str>> {
    file_contents
        .get(file)
        .map(|content| content.lines().collect())
}

/// Get the source lines for a symbol, returning up to `window` lines starting at the symbol's
/// line. Falls back to the symbol name if file contents are unavailable.
/// Each line is truncated to `line_truncation` characters.
///
/// This is used by JSON and Markdown renderers to provide multi-line context.
pub(super) fn symbol_context_lines(
    file_lines: &Option<Vec<&str>>,
    sym: &RankedSymbol,
    window: usize,
    line_truncation: usize,
) -> String {
    if let Some(lines) = file_lines {
        let start = (sym.line as usize).saturating_sub(1);
        let end = (start + window).min(lines.len());
        lines[start..end]
            .iter()
            .map(|line| {
                if line_truncation > 0 && line.len() > line_truncation {
                    &line[..line_truncation]
                } else {
                    line
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    } else {
        sym.name.clone()
    }
}

/// Phase 1 context expansion.
///
/// Starting from the raw LOI line numbers, expand to include:
/// 1. Parent scope headers: for each LOI line, walk up the AST scope chain.
///    For each enclosing scope (function, class, block), include its opening
///    signature lines (up to 10 lines). This walks the full chain — not just
///    the immediate parent — so grandparent and deeper scopes are included.
/// 2. Gap closing: if two shown lines are separated by exactly one hidden line,
///    include that hidden line. Adjacent blank lines after a shown non-blank line
///    are also pulled in.
pub(super) fn expand_loi(loi: &HashSet<u32>, lines: &[&str]) -> HashSet<u32> {
    let mut show: HashSet<u32> = loi.clone();

    // Include decorator lines (@...) immediately preceding each LOI line.
    for &loi_line in loi {
        let loi_idx = (loi_line as usize).saturating_sub(1);
        include_decorators_before(loi_idx, lines, &mut show);
    }

    // Phase 1a: parent scope headers — walk the full scope chain upward.
    for &loi_line in loi {
        let loi_idx = (loi_line as usize).saturating_sub(1);
        if loi_idx >= lines.len() {
            continue;
        }

        // Walk up the full scope chain: each iteration finds the next enclosing scope.
        // `current_indent` tracks the indent level we're looking for a parent of.
        let mut current_indent = indent_level(lines[loi_idx]);
        let mut search_from = loi_idx.saturating_sub(1);
        let mut at_start = loi_idx == 0;

        while !at_start {
            let mut found_scope = false;
            let mut i = search_from;
            loop {
                let line = lines[i];
                let trimmed = line.trim();

                if !trimmed.is_empty() {
                    let ind = indent_level(line);
                    // A scope opener is a parent if it has strictly lower indent, OR if both
                    // are at indent 0 (brace-based languages like C/Java/Go where the class
                    // and its members are all at column 0).
                    let is_enclosing =
                        (ind < current_indent) || (ind == 0 && current_indent == 0 && i < loi_idx);
                    if is_enclosing && is_scope_opener(trimmed) {
                        // Walk backward to find the actual start of the signature.
                        // Multi-line signatures have preceding lines ending with `(` or `,`.
                        let mut sig_start = i;
                        while sig_start > 0 {
                            let prev = lines[sig_start - 1].trim();
                            if prev.ends_with('(') || prev.ends_with(',') || prev.ends_with(')') {
                                sig_start -= 1;
                            } else {
                                break;
                            }
                        }
                        // Include decorator lines immediately preceding the signature.
                        include_decorators_before(sig_start, lines, &mut show);
                        // Include from sig_start through the closing line of the signature
                        // (up to 10 lines total from sig_start)
                        #[allow(clippy::needless_range_loop)]
                        for k in sig_start..=(sig_start + 9).min(lines.len().saturating_sub(1)) {
                            show.insert((k + 1) as u32);
                            let kline = lines[k].trim();
                            if kline.ends_with('{') || kline.ends_with(':') || kline.ends_with(')')
                            {
                                break;
                            }
                            if kline.is_empty() {
                                break;
                            }
                        }
                        // Continue walking up from the actual signature start
                        let sig_indent = indent_level(lines[sig_start]);
                        current_indent = sig_indent;
                        if sig_start == 0 {
                            at_start = true;
                        } else {
                            search_from = sig_start - 1;
                        }
                        found_scope = true;
                        break;
                    }
                    if ind < current_indent {
                        // Lower indent but not a scope opener — stop this chain
                        at_start = true;
                        break;
                    }
                }

                if i == 0 {
                    at_start = true;
                    break;
                }
                i -= 1;
            }
            if !found_scope {
                break;
            }
        }
    }

    // Phase 1b: gap closing
    // Collect sorted shown lines, then fill single-line gaps and trailing blank lines.
    let mut sorted: Vec<u32> = show.iter().copied().collect();
    sorted.sort_unstable();

    let mut extra: HashSet<u32> = HashSet::new();
    for window in sorted.windows(2) {
        let a = window[0];
        let b = window[1];
        if b == a + 2 {
            // Single hidden line between a and b — include it
            extra.insert(a + 1);
        }
    }

    // Adjacent blank lines after a shown non-blank line
    for &shown in &show {
        let idx = shown as usize; // 0-indexed next line
        if idx < lines.len() && lines[idx].trim().is_empty() {
            extra.insert(shown + 1);
        }
    }

    show.extend(extra);
    show
}

/// Walks backward from `idx` (0-based) and adds any decorator lines (`@...`)
/// immediately preceding that index into `show` (1-based line numbers).
pub(super) fn include_decorators_before(idx: usize, lines: &[&str], show: &mut HashSet<u32>) {
    let mut k = idx;
    while k > 0 {
        k -= 1;
        let trimmed = lines[k].trim();
        if trimmed.starts_with('@') {
            show.insert((k + 1) as u32);
        } else {
            break;
        }
    }
}

/// Truncate a string to `max_len` Unicode characters.
/// If `max_len` is 0, no truncation is applied.
pub(super) fn truncate_str(s: &str, max_len: usize) -> String {
    if max_len == 0 {
        return s.to_string();
    }
    let char_count = s.chars().count();
    if char_count <= max_len {
        s.to_string()
    } else {
        s.chars().take(max_len).collect()
    }
}

/// Returns the indentation level (number of leading spaces, tabs count as 4).
pub(super) fn indent_level(line: &str) -> usize {
    let mut count = 0;
    for ch in line.chars() {
        match ch {
            ' ' => count += 1,
            '\t' => count += 4,
            _ => break,
        }
    }
    count
}

/// Returns true if this line looks like it opens a scope.
pub(super) fn is_scope_opener(trimmed: &str) -> bool {
    // Python: def, class, if, for, while, with, try, except, elif, else, finally, async def
    // JS/TS/Rust/Go/Java/C: lines ending with { or (
    // Also: lines ending with : (Python)
    if trimmed.ends_with('{') || trimmed.ends_with(':') {
        return true;
    }
    // Multi-line signatures that end with ( or ,
    if trimmed.ends_with('(') || trimmed.ends_with(',') {
        return true;
    }
    // Common keywords
    let keywords = [
        "def ",
        "class ",
        "fn ",
        "func ",
        "function ",
        "async def ",
        "async fn ",
        "impl ",
        "trait ",
        "struct ",
        "enum ",
        "interface ",
        "public ",
        "private ",
        "protected ",
        "static ",
        "abstract ",
        "match ",
        "mod ",
        "if let ",
        "while let ",
    ];
    keywords.iter().any(|kw| trimmed.starts_with(kw))
}

#[cfg(test)]
mod tests {
    use super::expand_loi;
    use std::collections::HashSet;

    #[test]
    fn expand_loi_kr_regression() {
        let src = "void foo() {\n    body;\n}";
        let lines: Vec<&str> = src.lines().collect();
        let loi = HashSet::from([2u32]);

        let show = expand_loi(&loi, &lines);
        let expected = HashSet::from([1u32, 2u32]);

        for line in expected {
            assert!(show.contains(&line), "expected line {}", line);
        }
    }

    #[test]
    fn expand_loi_allman_single_line_sig() {
        let src = "void foo()\n{\n    body;\n}";
        let lines: Vec<&str> = src.lines().collect();
        let loi = HashSet::from([3u32]);

        let show = expand_loi(&loi, &lines);
        let expected = HashSet::from([1u32, 2u32, 3u32]);

        for line in expected {
            assert!(show.contains(&line), "expected line {}", line);
        }
    }

    #[test]
    fn expand_loi_allman_multi_line_params() {
        let src = "void foo(\n    int a,\n    int b\n)\n{\n    body;\n}";
        let lines: Vec<&str> = src.lines().collect();
        let loi = HashSet::from([6u32]);

        let show = expand_loi(&loi, &lines);
        let expected = HashSet::from([1u32, 2u32, 3u32, 4u32, 5u32, 6u32]);

        for line in expected {
            assert!(show.contains(&line), "expected line {}", line);
        }
    }

    #[test]
    fn expand_loi_no_parens_allman() {
        let src = "struct Foo\n{\n    int x;\n}";
        let lines: Vec<&str> = src.lines().collect();
        let loi = HashSet::from([3u32]);

        let show = expand_loi(&loi, &lines);
        let expected = HashSet::from([1u32, 2u32, 3u32]);

        for line in expected {
            assert!(show.contains(&line), "expected line {}", line);
        }
    }
}
