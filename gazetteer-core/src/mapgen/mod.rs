//! Map generation with token-budget optimization.
//!
//! The main entry point is [`generate_map`], which takes pre-computed symbol rankings
//! and produces a map string that fits within a token budget. The algorithm:
//!
//! 1. Special files that have no ranked symbols (README, package.json, CI configs, etc.)
//!    are prepended to the ranked symbol list so they always appear first. Special
//!    files with ranked symbols appear in their natural rank position.
//! 2. A binary search finds the maximum prefix of the combined list that fits within
//!    the token budget (`max_tokens`, approximated as 4 chars = 1 token).
//! 3. The selected entries are rendered in the requested [`MapFormat`]:
//!    [`MapFormat::Tree`] (default), [`MapFormat::Json`], or [`MapFormat::Markdown`].
//!
//! When no active files are provided, the budget is multiplied by
//! `no_active_files_multiplier` (default 8) to produce a broader overview map.
use crate::ranking::{CachedRankings, RankedSymbol};
use crate::types::{CachedSymbols, SymbolKind};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

mod render_json;
mod render_md;
mod render_tree;
mod render_util;
mod special_files;

use render_json::render_json_grouped;
use render_md::render_markdown_grouped;
use render_tree::render_tree_grouped;

pub use special_files::{collect_special_files, is_special_file};

/// A cached map entry (single entry per workspace — last result semantics).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CachedMap {
    /// Fingerprint of the rankings the map was built from. In `Files` refresh mode, the workspace file-list fingerprint is used instead.
    pub ranking_fingerprint: String,
    /// Active files at generation time.
    pub active_files: Vec<String>,
    /// Mentioned files at generation time.
    pub mentioned_files: Vec<String>,
    /// Mentioned identifiers at generation time.
    pub mentioned_identifiers: Vec<String>,
    /// Token budget the request asked for, before the no-active-files multiplier.
    pub max_tokens: u32,
    /// The rendered map text.
    pub map: String,
    /// When the map was generated, as Unix seconds.
    pub generated_at: i64,
    /// Files included in the map (in order). Stored so cache hits can return accurate metadata.
    #[serde(default)]
    pub included_file_paths: Vec<String>,
    /// Number of definition symbols included in the map.
    #[serde(default)]
    pub symbols_included: u32,
    /// Per-file list of (name, line, kind) for definition symbols actually included in the map.
    #[serde(default)]
    pub included_symbols_per_file: HashMap<String, Vec<(String, u32, String)>>,
    /// Output format used when generating this map (tree/json/markdown).
    #[serde(default)]
    pub output_format: String,
    /// Line truncation length used when generating this map.
    #[serde(default)]
    pub line_truncation: usize,
}

/// Output format for the generated map.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum MapFormat {
    /// Indented tree outline grouped by file. The default.
    #[default]
    Tree,
    /// JSON rendering, grouped by file.
    Json,
    /// Markdown rendering, grouped by file.
    Markdown,
}

impl MapFormat {
    /// Return the canonical lowercase string name for this format.
    pub fn as_str(self) -> &'static str {
        match self {
            MapFormat::Tree => "tree",
            MapFormat::Json => "json",
            MapFormat::Markdown => "markdown",
        }
    }
}

/// Input to map generation.
pub struct MapRequest<'a> {
    /// Parsed symbols keyed by workspace-relative file path. Not read by the current renderers.
    pub symbol_cache: &'a HashMap<String, CachedSymbols>,
    /// Pre-computed symbol-level rankings. Symbols are sorted by rank descending.
    pub ranked_symbols: &'a [RankedSymbol],
    /// File-level rankings — used only for special-file ordering and `included_files` rank lookup.
    pub rankings: &'a CachedRankings,
    /// Files the user is actively working on. An empty list means there are no active files, which applies `no_active_files_multiplier` to the budget.
    pub active_files: &'a [String],
    /// Files explicitly mentioned by the request.
    pub mentioned_files: &'a [String],
    /// Identifiers explicitly mentioned by the request.
    pub mentioned_identifiers: &'a [String],
    /// Token budget, before the no-active-files multiplier is applied.
    pub max_tokens: u32,
    /// Output format to render.
    pub format: MapFormat,
    /// Maximum characters kept per rendered line. `0` disables truncation.
    pub line_truncation: usize,
    /// All files in the workspace (for special file detection).
    pub workspace_files: &'a [String],
    /// File contents keyed by workspace-relative path, the same keys as `symbol_cache` (for tree rendering).
    /// If a file is absent, the renderer falls back to symbol names.
    pub file_contents: &'a HashMap<String, String>,
    /// Token budget multiplier when no active files are provided.
    pub no_active_files_multiplier: u32,
}

/// Output of map generation.
pub struct OutputMap {
    /// The rendered map text.
    pub map: String,
    /// Approximate token count of `map` (4 characters = 1 token).
    pub tokens_used: u32,
    /// Number of distinct files in `map`.
    pub files_included: u32,
    /// Number of definition symbols listed in `map`.
    pub symbols_included: u32,
    /// Ordered list of file paths included in the map.
    pub included_file_paths: Vec<String>,
    /// Per-file list of (name, line, kind) for definition symbols actually included in the map.
    pub included_symbols_per_file: HashMap<String, Vec<(String, u32, String)>>,
}

/// Count tokens using the 4-chars = 1 token approximation.
pub fn count_tokens(s: &str) -> u32 {
    s.len().div_ceil(4) as u32
}

/// Generate a map from ranked symbols, fitting within the token budget.
///
/// The binary search operates on the ranked symbol list:
///   1. Special files without ranked symbols are prepended (as symbol-less entries).
///   2. Binary search finds the maximum prefix of ranked_symbols that fits.
///   3. The renderer groups the selected symbols by file and renders each file.
pub fn generate_map(req: &MapRequest<'_>) -> OutputMap {
    // Step 1: Collect special files and identify which lack ranked symbols.
    let special = collect_special_files(req.workspace_files);
    let special_set: HashSet<&str> = special.iter().map(|s| s.as_str()).collect();

    // Step 2: Build the combined list for binary search.
    // Layout: symbol-less special file headers first; then all ranked symbols in rank order.
    let mut entries: Vec<Entry> = Vec::new();
    let special_files_with_symbols: HashSet<&str> = req
        .ranked_symbols
        .iter()
        .filter(|s| special_set.contains(s.file.as_str()))
        .map(|s| s.file.as_str())
        .collect();

    for sf in &special {
        if !special_files_with_symbols.contains(sf.as_str()) {
            entries.push(Entry::SpecialFile(sf.clone()));
        }
    }
    for sym in req.ranked_symbols {
        entries.push(Entry::Symbol(sym.clone()));
    }

    let effective_budget = if req.active_files.is_empty() {
        req.max_tokens
            .saturating_mul(req.no_active_files_multiplier)
    } else {
        req.max_tokens
    };

    if entries.is_empty() {
        return OutputMap {
            map: String::new(),
            tokens_used: 0,
            files_included: 0,
            symbols_included: 0,
            included_file_paths: vec![],
            included_symbols_per_file: HashMap::new(),
        };
    }

    // Step 3: Binary search on the entries slice.
    let mut best_map = String::new();
    let mut best_count = 0usize;
    let mut lower = 0usize;
    let mut upper = entries.len();

    while lower <= upper {
        let mid = (lower + upper) / 2;
        let candidate = render_entries(&entries[..mid], req);
        let tokens = count_tokens(&candidate);
        if tokens <= effective_budget {
            best_map = candidate;
            best_count = mid;
            lower = mid + 1;
        } else {
            if mid == 0 {
                break;
            }
            upper = mid - 1;
        }
    }

    // Count files and symbols included
    let mut files_seen: HashSet<&str> = HashSet::new();
    let mut files_ordered: Vec<String> = Vec::new();
    let mut symbols_included = 0u32;
    let mut included_symbols_per_file: HashMap<String, Vec<(String, u32, String)>> = HashMap::new();
    for entry in &entries[..best_count] {
        match entry {
            Entry::SpecialFile(f) => {
                if files_seen.insert(f.as_str()) {
                    files_ordered.push(f.clone());
                }
            }
            Entry::Symbol(s) => {
                if files_seen.insert(s.file.as_str()) {
                    files_ordered.push(s.file.clone());
                }
                if s.kind == SymbolKind::Definition {
                    symbols_included += 1;
                    included_symbols_per_file
                        .entry(s.file.clone())
                        .or_default()
                        .push((s.name.clone(), s.line, s.kind.to_string()));
                }
            }
        }
    }

    OutputMap {
        tokens_used: count_tokens(&best_map),
        files_included: files_seen.len() as u32,
        symbols_included,
        map: best_map,
        included_file_paths: files_ordered,
        included_symbols_per_file,
    }
}

/// Render a map for a given slice of entries.
fn render_entries(entries: &[impl AsEntry], req: &MapRequest<'_>) -> String {
    // Group entries into per-file symbol lists, preserving file order.
    // A SpecialFile entry opens a file slot; Symbol entries append to the current file.
    let mut file_order: Vec<String> = Vec::new();
    let mut file_symbols: HashMap<String, Vec<RankedSymbol>> = HashMap::new();

    for entry in entries {
        match entry.as_entry() {
            EntryRef::SpecialFile(f) => {
                if !file_symbols.contains_key(f) {
                    file_order.push(f.to_string());
                    file_symbols.insert(f.to_string(), Vec::new());
                }
            }
            EntryRef::Symbol(sym) => {
                if !file_symbols.contains_key(&sym.file) {
                    file_order.push(sym.file.clone());
                    file_symbols.insert(sym.file.clone(), Vec::new());
                }
                file_symbols.get_mut(&sym.file).unwrap().push(sym.clone());
            }
        }
    }

    match req.format {
        MapFormat::Tree => render_tree_grouped(&file_order, &file_symbols, req),
        MapFormat::Json => render_json_grouped(&file_order, &file_symbols, req),
        MapFormat::Markdown => render_markdown_grouped(&file_order, &file_symbols, req),
    }
}

// ─── Entry trait (to avoid monomorphisation issues with the enum) ─────────────

enum EntryRef<'a> {
    SpecialFile(&'a str),
    Symbol(&'a RankedSymbol),
}

trait AsEntry {
    fn as_entry(&self) -> EntryRef<'_>;
}

#[derive(Clone)]
enum Entry {
    SpecialFile(String),
    Symbol(RankedSymbol),
}

impl AsEntry for Entry {
    fn as_entry(&self) -> EntryRef<'_> {
        match self {
            Entry::SpecialFile(f) => EntryRef::SpecialFile(f.as_str()),
            Entry::Symbol(s) => EntryRef::Symbol(s),
        }
    }
}
