//! Map generation with token-budget optimization.
//!
//! The main entry point is [`generate_map`], which takes pre-computed symbol rankings
//! and produces a map string that fits within a token budget. The algorithm:
//!
//! 1. Special files that have no ranked symbols (README, package.json, CI configs, etc.)
//!    are prepended to the ranked symbol list as header-only entries so they always
//!    appear first.
//! 2. Reservation: each active file, and each special file that has ranked symbols,
//!    gets up to `reserved_symbols_per_file` of its own top-ranked symbols placed ahead
//!    of the general ranking cutoff. Reserved symbols are interleaved round-robin
//!    across files (1st symbol of each file, then 2nd of each, ...). Active files
//!    that have no definition symbols get a header-only placeholder in the same tier.
//!    Symbols whose name exactly matches a mentioned identifier are reserved too
//!    (capped at `reserved_symbols_per_file` in total).
//! 3. All remaining ranked symbols follow in global rank order, minus anything reserved.
//! 4. A binary search finds the maximum prefix of the combined list that fits within
//!    the token budget (`max_tokens`, approximated as 4 chars = 1 token). Budget
//!    cutoff is applied generically over this list, so reserved entries are only
//!    dropped if the budget cannot hold the front tier itself.
//! 5. The selected entries are rendered in the requested [`MapFormat`]:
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
    /// Number of top-ranked symbols reserved per active file (and per special
    /// file that has ranked symbols), placed ahead of the general rank-based
    /// cutoff. The same count caps the mentioned-identifier reservation in total.
    /// `0` disables symbol reservation (active files with no definitions still get a
    /// header-only placeholder). See `GlobalConfig::reserved_symbols_per_file`.
    pub reserved_symbols_per_file: u32,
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
/// The binary search operates on the entry list built by [`build_entries`]:
///   1. A front tier guarantees visibility for active files and special files
///      (see [`build_entries`] for the exact layout).
///   2. Binary search finds the maximum prefix of the entry list that fits.
///   3. The renderer groups the selected entries by file and renders each file.
pub fn generate_map(req: &MapRequest<'_>) -> OutputMap {
    let entries = build_entries(req);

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

/// Build the ordered entry list that the budget search runs over.
///
/// Layout, front to back:
///   1. Header-only `SpecialFile` entries for special files with no ranked symbols.
///   2. Header-only `SpecialFile` placeholders for active files that exist in the
///      workspace but have no definition symbols.
///   3. Round-robin reservation: up to `reserved_symbols_per_file` top-ranked symbols
///      for each file in the reservation set (deduped active files, then special
///      files that have ranked symbols), interleaved across files
///      (1st symbol of each file, then 2nd of each file, ...).
///   4. Capped reservation of symbols whose name exactly matches a
///      `mentioned_identifiers` entry, in global rank order, not already reserved.
///   5. All remaining ranked symbols in global rank order, skipping any reserved above.
///
/// Reserved symbols are tracked by their index in `req.ranked_symbols`, so
/// the dedup in step 5 is exact even if two rankings share `(file, name, line)`.
fn build_entries(req: &MapRequest<'_>) -> Vec<Entry> {
    let cap = req.reserved_symbols_per_file as usize;
    let special = collect_special_files(req.workspace_files);
    let special_set: HashSet<&str> = special.iter().map(|s| s.as_str()).collect();
    let workspace_set: HashSet<&str> = req.workspace_files.iter().map(|s| s.as_str()).collect();

    let special_files_with_symbols: HashSet<&str> = req
        .ranked_symbols
        .iter()
        .filter(|s| special_set.contains(s.file.as_str()))
        .map(|s| s.file.as_str())
        .collect();
    let files_with_definitions: HashSet<&str> = req
        .ranked_symbols
        .iter()
        .filter(|s| s.kind == SymbolKind::Definition)
        .map(|s| s.file.as_str())
        .collect();

    // Deduped active files, in request order.
    let mut active_unique: Vec<&str> = Vec::new();
    let mut seen_active: HashSet<&str> = HashSet::new();
    for f in req.active_files {
        if seen_active.insert(f.as_str()) {
            active_unique.push(f.as_str());
        }
    }

    // Reservation set: active files first, then special files with symbols (workspace order).
    let mut reservation_files: Vec<&str> = active_unique.clone();
    for sf in &special {
        if special_files_with_symbols.contains(sf.as_str()) && !seen_active.contains(sf.as_str()) {
            reservation_files.push(sf.as_str());
        }
    }

    let mut entries: Vec<Entry> = Vec::new();
    // Files that already have a header entry in the front tier.
    let mut headed: HashSet<&str> = HashSet::new();

    // Step 1: symbol-less special file headers.
    for sf in &special {
        if !special_files_with_symbols.contains(sf.as_str()) {
            entries.push(Entry::SpecialFile(sf.clone()));
            headed.insert(sf.as_str());
        }
    }

    // Step 2: header-only placeholders for active files with no definitions.
    for &f in &active_unique {
        if workspace_set.contains(f) && !files_with_definitions.contains(f) && headed.insert(f) {
            entries.push(Entry::SpecialFile(f.to_string()));
        }
    }

    // Step 3: round-robin reservation of each reserved file's top symbols.
    // `ranked_symbols` is sorted by rank descending, so the first `cap` indices
    // per file are that file's highest-ranked symbols.
    let file_pos: HashMap<&str, usize> = reservation_files
        .iter()
        .enumerate()
        .map(|(i, f)| (*f, i))
        .collect();
    let mut per_file: Vec<Vec<usize>> = vec![Vec::new(); reservation_files.len()];
    if cap > 0 {
        for (idx, sym) in req.ranked_symbols.iter().enumerate() {
            if let Some(&pos) = file_pos.get(sym.file.as_str())
                && per_file[pos].len() < cap
            {
                per_file[pos].push(idx);
            }
        }
    }

    let mut reserved: HashSet<usize> = HashSet::new();
    let rounds = per_file.iter().map(Vec::len).max().unwrap_or(0);
    for round in 0..rounds {
        for queue in &per_file {
            if let Some(&idx) = queue.get(round) {
                reserved.insert(idx);
                entries.push(Entry::Symbol(req.ranked_symbols[idx].clone()));
            }
        }
    }

    // Step 4: capped exact-name reservation for mentioned identifiers (global rank order).
    if cap > 0 && !req.mentioned_identifiers.is_empty() {
        let mentioned: HashSet<&str> = req
            .mentioned_identifiers
            .iter()
            .map(|s| s.as_str())
            .collect();
        let mut taken = 0usize;
        for (idx, sym) in req.ranked_symbols.iter().enumerate() {
            if taken >= cap {
                break;
            }
            if reserved.contains(&idx) || !mentioned.contains(sym.name.as_str()) {
                continue;
            }
            reserved.insert(idx);
            entries.push(Entry::Symbol(sym.clone()));
            taken += 1;
        }
    }

    // Step 5: remaining symbols in global rank order.
    for (idx, sym) in req.ranked_symbols.iter().enumerate() {
        if !reserved.contains(&idx) {
            entries.push(Entry::Symbol(sym.clone()));
        }
    }

    entries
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
