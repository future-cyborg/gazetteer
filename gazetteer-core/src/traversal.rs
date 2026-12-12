//! File traversal.
//!
//! Walks a workspace and applies the ignore, minification, size, and pattern filters.
//! Files that pass are returned for indexing. Files that fail are returned with a
//! [`SkipReason`].
//!
use crate::service::util::glob_match;
use crate::types::IndexConfig;
use ignore::WalkBuilder;
use ignore::overrides::OverrideBuilder;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tracing::{debug, warn};

/// Well-known lock files to skip.
pub(crate) const LOCK_FILES: &[&str] = &[
    "package-lock.json",
    "yarn.lock",
    "Cargo.lock",
    "poetry.lock",
    "Gemfile.lock",
    "composer.lock",
];

/// Injectable file metadata provider for testing.
pub trait FileMetadata: Send + Sync {
    /// Size of the file in bytes.
    fn file_size(&self, path: &Path) -> std::io::Result<u64>;
    /// Read the file as UTF-8 text. Returns an `InvalidData` error for binary (non-UTF-8) content.
    fn read_to_string(&self, path: &Path) -> std::io::Result<String>;
}

/// Real filesystem implementation.
pub struct RealFileMetadata;

impl FileMetadata for RealFileMetadata {
    fn file_size(&self, path: &Path) -> std::io::Result<u64> {
        Ok(std::fs::metadata(path)?.len())
    }

    fn read_to_string(&self, path: &Path) -> std::io::Result<String> {
        std::fs::read_to_string(path)
    }
}

/// Reason a file was skipped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkipReason {
    /// Matched a `.gitignore` rule, including global ignores and `.git/info/exclude`.
    Gitignore,
    /// Matched a `.gazetteerignore` rule.
    GazetteerIgnore,
    /// Matched an `exclude_patterns` glob (global, workspace, or request).
    ExcludePattern,
    /// Looks minified: a `*.min.*` file name, or content compressed onto very few
    /// lines with a high average line length (not merely one long line).
    Minified,
    /// A well-known lock file, such as `Cargo.lock` or `package-lock.json`.
    LockFile,
    /// Not valid UTF-8.
    Binary,
    /// Larger than `max_file_size_bytes`.
    TooLarge,
    /// Inside a git submodule while `index_submodules` is disabled.
    Submodule,
    /// No parser is registered for the file's extension.
    NoParser,
    /// Not matched by the `file_patterns` allowlist. Only applies when `file_patterns` is non-empty.
    FilePattern,
}

/// Result of traversing a workspace.
pub struct TraversalResult {
    /// Files eligible for indexing.
    pub files: Vec<PathBuf>,
    /// Files excluded by a filter, each with the reason. Ignore-rule exclusions
    /// (`Gitignore`, `GazetteerIgnore`, `ExcludePattern`) are reported only for files
    /// directly inside an in-scope directory; files nested inside an already
    /// out-of-scope directory are not enumerated and appear in neither `files` nor here.
    pub skipped: Vec<(PathBuf, SkipReason)>,
    /// Files that could not be read due to IO errors (e.g. permission denied).
    /// These are distinct from binary/skipped files and should be reported in
    /// `statistics.errors` by the indexer.
    pub errors: Vec<(PathBuf, String)>,
}

struct FileCollector<'a> {
    files: &'a mut Vec<PathBuf>,
    skipped: &'a mut Vec<(PathBuf, SkipReason)>,
    errors: &'a mut Vec<(PathBuf, String)>,
}

/// Traverse a workspace directory and return files eligible for indexing.
///
/// Uses the `ignore` crate to respect `.gitignore` and `.gazetteerignore`.
///
/// When `exempt_special_files` is true, special files (see
/// [`crate::mapgen::is_special_file`]) skip the minified-by-name, lock-file, and
/// minified-by-long-lines filters, so they stay in the returned `files` list even
/// when they look minified or are lock files. Real symbol indexing passes `false`;
/// the map's in-scope enumeration passes `true`.
pub fn traverse_workspace(
    workspace_path: &Path,
    config: &IndexConfig,
    meta: &dyn FileMetadata,
    exempt_special_files: bool,
    has_parser: impl Fn(&Path) -> bool,
) -> TraversalResult {
    let mut files = Vec::new();
    let mut skipped = Vec::new();
    let mut errors = Vec::new();

    // Build exclude-pattern override matcher used for attribution.
    let exclude_override = build_exclude_override(workspace_path, &config.exclude_patterns);

    let in_git_repo = workspace_in_git_repo(workspace_path);

    // Walker A: full filtered walker (gitignore + gazetteerignore + exclude_patterns).
    // Its files are the in-scope result; its directories bound the walks below.
    let (full_filtered, mut in_scope_dirs) =
        collect_entries(&build_full_filtered_walker(
            workspace_path,
            &exclude_override,
            in_git_repo,
        ));
    in_scope_dirs.insert(workspace_path.to_path_buf());
    let in_scope_dirs = Arc::new(in_scope_dirs);

    // Walkers B, C, D only need answers for the frontier: entries that are direct children
    // of an in-scope directory. Everything below an out-of-scope directory is never entered.
    let frontier = frontier_filter(Arc::clone(&in_scope_dirs));

    // Walker B: gitignore-only filtered walker (no gazetteerignore, no overrides).
    let mut gitignore_builder = build_gitignore_only_walker(workspace_path, in_git_repo);
    gitignore_builder.filter_entry(frontier.clone());
    let (gitignore_filtered, _) = collect_entries(&gitignore_builder);

    // Walker C: gitignore + gazetteerignore (no exclude_patterns override).
    let mut gazetteerignore_builder = build_full_filtered_walker(
        workspace_path,
        &ignore::overrides::Override::empty(),
        in_git_repo,
    );
    gazetteerignore_builder.filter_entry(frontier.clone());
    let (gazetteerignore_filtered, _) = collect_entries(&gazetteerignore_builder);

    // Walker D: raw walker (all filters disabled) to enumerate the frontier.
    let raw_walker = build_raw_walker(workspace_path, frontier);

    for entry in raw_walker {
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                warn!(error = %e, "traversal error");
                continue;
            }
        };

        let path = entry.path().to_path_buf();

        // Directories are never reported. An ignored directory is a frontier entry whose
        // contents were not enumerated, so it is only logged.
        if entry.file_type().map(|ft| ft.is_dir()).unwrap_or(false) {
            if !in_scope_dirs.contains(&path) {
                debug!(path = %path.display(), "skipping: ignored directory");
            }
            continue;
        }

        // Must be a regular file.
        if !entry.file_type().map(|ft| ft.is_file()).unwrap_or(false) {
            continue;
        }

        if full_filtered.contains(&path) {
            let mut collector = FileCollector {
                files: &mut files,
                skipped: &mut skipped,
                errors: &mut errors,
            };
            process_file(
                &path,
                config,
                meta,
                exempt_special_files,
                &has_parser,
                &mut collector,
                workspace_path,
            );
            continue;
        } else if gitignore_filtered.contains(&path) {
            // Filtered by gazetteerignore or exclude_patterns.
            if !gazetteerignore_filtered.contains(&path) {
                debug!(path = %path.display(), "skipping: gazetteerignored");
                skipped.push((path, SkipReason::GazetteerIgnore));
            } else {
                debug!(path = %path.display(), "skipping: exclude pattern");
                skipped.push((path, SkipReason::ExcludePattern));
            }
        } else {
            // Filtered by gitignore (including global and .git/info/exclude).
            debug!(path = %path.display(), "skipping: gitignored");
            skipped.push((path, SkipReason::Gitignore));
        }
    }

    TraversalResult {
        files,
        skipped,
        errors,
    }
}

/// Build an exclude-pattern override matcher.
fn build_exclude_override(
    workspace_path: &Path,
    patterns: &[String],
) -> ignore::overrides::Override {
    let mut builder = OverrideBuilder::new(workspace_path);
    for pattern in patterns {
        let negated = format!("!{pattern}");
        if let Err(e) = builder.add(&negated) {
            warn!(pattern = %pattern, error = %e, "invalid exclude pattern");
        }
    }
    builder
        .build()
        .unwrap_or_else(|_| ignore::overrides::Override::empty())
}

fn build_full_filtered_walker(
    workspace_path: &Path,
    overrides: &ignore::overrides::Override,
    in_git_repo: bool,
) -> WalkBuilder {
    let mut builder = WalkBuilder::new(workspace_path);
    builder
        .hidden(false)
        .ignore(true)
        .parents(in_git_repo)
        .git_ignore(true)
        .git_global(true)
        .git_exclude(true)
        .require_git(in_git_repo)
        .follow_links(false)
        .add_custom_ignore_filename(".gazetteerignore")
        .overrides(overrides.clone());
    builder
}

fn build_gitignore_only_walker(workspace_path: &Path, in_git_repo: bool) -> WalkBuilder {
    let mut builder = WalkBuilder::new(workspace_path);
    builder
        .hidden(false)
        .ignore(true)
        .parents(in_git_repo)
        .git_ignore(true)
        .git_global(true)
        .git_exclude(true)
        .require_git(in_git_repo)
        .follow_links(false);
    builder
}

fn build_raw_walker(
    workspace_path: &Path,
    frontier: impl Fn(&ignore::DirEntry) -> bool + Send + Sync + 'static,
) -> ignore::Walk {
    let mut builder = WalkBuilder::new(workspace_path);
    builder
        .hidden(false)
        .ignore(false)
        .parents(false)
        .git_ignore(false)
        .git_global(false)
        .git_exclude(false)
        .follow_links(false);
    builder.filter_entry(frontier);
    builder.build()
}

/// Predicate that admits only the walk root and direct children of in-scope directories.
/// Used as a `filter_entry` on the frontier walkers, so an out-of-scope directory is
/// yielded (for attribution) but never descended into.
fn frontier_filter(
    in_scope_dirs: Arc<HashSet<PathBuf>>,
) -> impl Fn(&ignore::DirEntry) -> bool + Clone + Send + Sync + 'static {
    move |e: &ignore::DirEntry| {
        e.depth() == 0 || e.path().parent().is_some_and(|p| in_scope_dirs.contains(p))
    }
}

/// Run a walk to completion, returning the files and directories it yielded.
fn collect_entries(builder: &WalkBuilder) -> (HashSet<PathBuf>, HashSet<PathBuf>) {
    let mut files = HashSet::new();
    let mut dirs = HashSet::new();
    for entry in builder.build() {
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                warn!(error = %e, "traversal error");
                continue;
            }
        };
        let file_type = entry.file_type();
        if file_type.is_some_and(|ft| ft.is_file()) {
            files.insert(entry.path().to_path_buf());
        } else if file_type.is_some_and(|ft| ft.is_dir()) {
            dirs.insert(entry.path().to_path_buf());
        }
    }
    (files, dirs)
}

fn workspace_in_git_repo(workspace_path: &Path) -> bool {
    let mut current = Some(workspace_path);
    while let Some(dir) = current {
        let git_path = dir.join(".git");
        if git_path.exists() {
            return true;
        }
        current = dir.parent();
    }
    false
}

fn process_file(
    path: &Path,
    config: &IndexConfig,
    meta: &dyn FileMetadata,
    exempt_special_files: bool,
    has_parser: &impl Fn(&Path) -> bool,
    collector: &mut FileCollector<'_>,
    workspace_root: &Path,
) {
    // Filter 3: git submodules
    if !config.index_submodules && is_inside_submodule(path, workspace_root) {
        debug!(path = %path.display(), "skipping file inside submodule");
        collector
            .skipped
            .push((path.to_path_buf(), SkipReason::Submodule));
        return;
    }

    let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");

    // Opt-in (`exempt_special_files`): special files (README.md, Cargo.lock, ...) are
    // exempt from the minified-by-name, lock-file, and minified-by-long-lines heuristics,
    // so they stay in scope for the map's special-files section. Every other filter still
    // applies to them. Real indexing never sets the flag, so its behavior is unchanged.
    let exempt_from_heuristics = exempt_special_files && {
        let relative = crate::indexer::relative_path_str(path, workspace_root);
        crate::mapgen::is_special_file(&relative)
    };

    // Filter 5: minified files (name pattern)
    if !exempt_from_heuristics && is_minified_by_name(file_name) {
        warn!(path = %path.display(), "skipping minified file (name)");
        collector
            .skipped
            .push((path.to_path_buf(), SkipReason::Minified));
        return;
    }

    // Filter 6: lock files
    if !exempt_from_heuristics && LOCK_FILES.contains(&file_name) {
        warn!(path = %path.display(), "skipping lock file");
        collector
            .skipped
            .push((path.to_path_buf(), SkipReason::LockFile));
        return;
    }

    // Filter 8: file size (stat only, before any content read)
    match meta.file_size(path) {
        Ok(size) if size > config.max_file_size_bytes => {
            warn!(path = %path.display(), size = size, "skipping file: too large");
            collector
                .skipped
                .push((path.to_path_buf(), SkipReason::TooLarge));
            return;
        }
        Ok(_) => {}
        Err(e) => {
            warn!(path = %path.display(), error = %e, "could not read file size");
            collector.errors.push((path.to_path_buf(), e.to_string()));
            return;
        }
    }

    // Check if we have a parser for this file
    if !has_parser(path) {
        debug!(path = %path.display(), "no parser for extension");
        collector
            .skipped
            .push((path.to_path_buf(), SkipReason::NoParser));
        return;
    }

    // Apply file_patterns allowlist: if non-empty, skip files not matching any pattern
    if !config.file_patterns.is_empty()
        && !matches_file_patterns(&config.file_patterns, &path.to_string_lossy())
    {
        debug!(path = %path.display(), "skipping: does not match file_patterns");
        collector
            .skipped
            .push((path.to_path_buf(), SkipReason::FilePattern));
        return;
    }

    // Filter 7: binary files (non-UTF-8) and minified by long lines. Reads content,
    // so it runs only after every path/stat-only check above has accepted the file.
    let content = match meta.read_to_string(path) {
        Ok(c) => c,
        Err(e) => {
            if e.kind() == std::io::ErrorKind::InvalidData {
                // Actual binary file (invalid UTF-8)
                warn!(path = %path.display(), "skipping binary file");
                collector
                    .skipped
                    .push((path.to_path_buf(), SkipReason::Binary));
            } else {
                // IO error (e.g. permission denied) — report as an error
                warn!(path = %path.display(), error = %e, "could not read file");
                collector.errors.push((path.to_path_buf(), e.to_string()));
            }
            return;
        }
    };

    // Filter 5 (content check): minified by long lines
    if !exempt_from_heuristics && has_long_lines(&content) {
        warn!(path = %path.display(), "skipping minified file (long lines)");
        collector
            .skipped
            .push((path.to_path_buf(), SkipReason::Minified));
        return;
    }

    collector.files.push(path.to_path_buf());
}

/// Whether `path` matches at least one `file_patterns` glob.
///
/// The path is normalized to forward-slash form first, so `/`-style globs match
/// on every host OS. Patterns are used as written: `\` is a glob escape, so
/// patterns are not normalized.
fn matches_file_patterns(patterns: &[String], path: &str) -> bool {
    let normalized = crate::paths::normalize_path_str(path);
    patterns.iter().any(|pat| glob_match(pat, &normalized))
}

fn is_minified_by_name(file_name: &str) -> bool {
    // Match *.min.* pattern: requires content both before and after ".min."
    // e.g. "bundle.min.js" matches, but ".min.js" does not
    file_name.find(".min.").map(|idx| idx > 0).unwrap_or(false)
}

/// Genuine minified bundles compress content onto very few lines with a high
/// average line length. A normal source/doc file with one long outlier line
/// among many normal-length lines does not match this shape and must not be
/// flagged minified just for containing one long line.
const MINIFIED_MAX_LINE_COUNT: usize = 10;
const MINIFIED_AVG_LINE_LEN: usize = 500;

fn has_long_lines(content: &str) -> bool {
    let lines: Vec<&str> = content.lines().collect();
    if lines.is_empty() || lines.len() > MINIFIED_MAX_LINE_COUNT {
        return false;
    }
    let total_len: usize = lines.iter().map(|l| l.len()).sum();
    (total_len / lines.len()) > MINIFIED_AVG_LINE_LEN
}

/// Check if a file path is inside a git submodule.
/// A submodule is identified by a `.git` FILE (not directory) in its root directory.
fn is_inside_submodule(file_path: &Path, workspace_root: &Path) -> bool {
    // Walk up from the file's parent to the workspace root
    // If any intermediate directory has a .git FILE, it's a submodule
    let mut current = file_path.parent();
    while let Some(dir) = current {
        // Stop at or above the workspace root
        if dir == workspace_root {
            break;
        }
        let git_path = dir.join(".git");
        if git_path.exists() && git_path.is_file() {
            return true;
        }
        current = dir.parent();
    }
    false
}

#[cfg(test)]
mod tests {
    use super::matches_file_patterns;

    fn pats(p: &[&str]) -> Vec<String> {
        p.iter().map(|s| s.to_string()).collect()
    }

    /// A Windows-style absolute path (backslash separators) must match a `/`-style
    /// glob. Passed as a plain string so this exercises the normalization on any OS.
    #[test]
    fn test_file_patterns_matches_backslash_path_with_forward_slash_glob() {
        assert!(matches_file_patterns(
            &pats(&["**/src/*.rs"]),
            r"C:\ws\src\foo.rs"
        ));
        assert!(matches_file_patterns(
            &pats(&["**/src/**/*.rs"]),
            r"C:\ws\src\nested\foo.rs"
        ));
    }

    /// Negative control: the normalized path must still be checked against the glob.
    #[test]
    fn test_file_patterns_rejects_backslash_path_outside_glob() {
        assert!(!matches_file_patterns(
            &pats(&["**/tests/*.rs"]),
            r"C:\ws\src\foo.rs"
        ));
    }

    /// Forward-slash paths keep matching exactly as before.
    #[test]
    fn test_file_patterns_forward_slash_path_unchanged() {
        assert!(matches_file_patterns(
            &pats(&["**/*.py"]),
            "/home/u/ws/main.py"
        ));
        assert!(!matches_file_patterns(
            &pats(&["**/*.py"]),
            "/home/u/ws/lib.rs"
        ));
    }
}
