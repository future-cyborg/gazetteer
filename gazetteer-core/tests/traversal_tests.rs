/// Workspace file traversal behavior tests.
use gazetteer_core::parser::registry::ParserRegistry;
use gazetteer_core::traversal::{FileMetadata, SkipReason};
use gazetteer_core::types::IndexConfig;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tempfile::TempDir;

// ─── Helpers ──────────────────────────────────────────────────────────────────

/// A fake FileMetadata that returns controlled sizes and content.
#[allow(dead_code)]
struct FakeFileMetadata {
    sizes: HashMap<PathBuf, u64>,
    contents: HashMap<PathBuf, String>,
    /// Default content for paths not in the map
    default_content: Option<String>,
}

#[allow(dead_code)]
impl FakeFileMetadata {
    fn new() -> Self {
        Self {
            sizes: HashMap::new(),
            contents: HashMap::new(),
            default_content: None,
        }
    }

    fn with_size(mut self, path: impl Into<PathBuf>, size: u64) -> Self {
        self.sizes.insert(path.into(), size);
        self
    }

    fn with_content(mut self, path: impl Into<PathBuf>, content: impl Into<String>) -> Self {
        let p = path.into();
        let c = content.into();
        self.sizes.insert(p.clone(), c.len() as u64);
        self.contents.insert(p, c);
        self
    }
}

#[allow(dead_code)]
impl FileMetadata for FakeFileMetadata {
    fn file_size(&self, path: &Path) -> std::io::Result<u64> {
        if let Some(&size) = self.sizes.get(path) {
            return Ok(size);
        }
        // Fall back to real filesystem
        Ok(std::fs::metadata(path)?.len())
    }

    fn read_to_string(&self, path: &Path) -> std::io::Result<String> {
        if let Some(content) = self.contents.get(path) {
            return Ok(content.clone());
        }
        if let Some(ref default) = self.default_content {
            return Ok(default.clone());
        }
        std::fs::read_to_string(path)
    }
}

/// A FileMetadata that can make selected paths fail on stat or on read, and records how
/// many times each path was stat'd and how many times its content was read. Paths without
/// an override fall back to the real filesystem.
#[derive(Default)]
struct TrackingMeta {
    sizes: HashMap<PathBuf, u64>,
    stat_fails: HashSet<PathBuf>,
    unreadable: HashSet<PathBuf>,
    stats: Mutex<HashMap<PathBuf, usize>>,
    reads: Mutex<HashMap<PathBuf, usize>>,
}

impl TrackingMeta {
    fn with_size(mut self, path: impl Into<PathBuf>, size: u64) -> Self {
        self.sizes.insert(path.into(), size);
        self
    }

    fn with_failing_stat(mut self, path: impl Into<PathBuf>) -> Self {
        self.stat_fails.insert(path.into());
        self
    }

    fn with_permission_denied_read(mut self, path: impl Into<PathBuf>) -> Self {
        self.unreadable.insert(path.into());
        self
    }

    fn reads_of(&self, path: &Path) -> usize {
        self.reads.lock().unwrap().get(path).copied().unwrap_or(0)
    }

    fn stats_of(&self, path: &Path) -> usize {
        self.stats.lock().unwrap().get(path).copied().unwrap_or(0)
    }
}

impl FileMetadata for TrackingMeta {
    fn file_size(&self, path: &Path) -> std::io::Result<u64> {
        *self
            .stats
            .lock()
            .unwrap()
            .entry(path.to_path_buf())
            .or_insert(0) += 1;
        if self.stat_fails.contains(path) {
            return Err(std::io::Error::other("simulated stat failure"));
        }
        if let Some(&size) = self.sizes.get(path) {
            return Ok(size);
        }
        Ok(std::fs::metadata(path)?.len())
    }

    fn read_to_string(&self, path: &Path) -> std::io::Result<String> {
        *self
            .reads
            .lock()
            .unwrap()
            .entry(path.to_path_buf())
            .or_insert(0) += 1;
        if self.unreadable.contains(path) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "simulated permission denied",
            ));
        }
        std::fs::read_to_string(path)
    }
}

// ─── File Traversal Tests ─────────────────────────────────────────────────────

#[cfg(feature = "lang-python")]
#[test]
fn test_traversal_skips_lock_files() {
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    std::fs::write(workspace.join("main.py"), "def foo(): pass\n").unwrap();
    std::fs::write(workspace.join("package-lock.json"), "{}").unwrap();
    std::fs::write(workspace.join("Cargo.lock"), "# lock").unwrap();

    let config = IndexConfig::default();
    let meta = FakeFileMetadata::new();
    let registry = ParserRegistry::new();

    let result =
        gazetteer_core::traversal::traverse_workspace(workspace, &config, &meta, false, |path| {
            registry.get_parser_for_path(path).is_some()
        });

    let skipped_names: Vec<&str> = result
        .skipped
        .iter()
        .filter(|(_, r)| *r == SkipReason::LockFile)
        .map(|(p, _)| p.file_name().unwrap().to_str().unwrap())
        .collect();

    assert!(
        skipped_names.contains(&"package-lock.json"),
        "package-lock.json should be skipped"
    );
    assert!(
        skipped_names.contains(&"Cargo.lock"),
        "Cargo.lock should be skipped"
    );

    let file_names: Vec<&str> = result
        .files
        .iter()
        .map(|p| p.file_name().unwrap().to_str().unwrap())
        .collect();
    assert!(
        file_names.contains(&"main.py"),
        "main.py should be included"
    );
}

#[test]
fn test_traversal_skips_minified_by_name() {
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    std::fs::write(workspace.join("app.js"), "function foo() {}").unwrap();
    std::fs::write(workspace.join("bundle.min.js"), "function foo(){}").unwrap();

    let config = IndexConfig::default();
    let meta = FakeFileMetadata::new();
    let registry = ParserRegistry::new();

    let result =
        gazetteer_core::traversal::traverse_workspace(workspace, &config, &meta, false, |path| {
            registry.get_parser_for_path(path).is_some()
        });

    let skipped_names: Vec<&str> = result
        .skipped
        .iter()
        .filter(|(_, r)| *r == SkipReason::Minified)
        .map(|(p, _)| p.file_name().unwrap().to_str().unwrap())
        .collect();

    assert!(
        skipped_names.contains(&"bundle.min.js"),
        "bundle.min.js should be skipped as minified"
    );

    // Edge case: ".min.js" has no prefix before ".min." — should NOT be skipped
    let files_names: Vec<&str> = result
        .files
        .iter()
        .map(|p| p.file_name().unwrap().to_str().unwrap())
        .collect();
    assert!(
        !skipped_names.contains(&"app.js"),
        "app.js should not be skipped"
    );
    let _ = files_names; // used above indirectly via skipped_names check
}

#[test]
fn test_traversal_does_not_skip_dotmin_prefix() {
    // ".min.js" has no content before ".min." — documented pattern is *.min.* so it should NOT be skipped
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    std::fs::write(workspace.join(".min.js"), "function foo() {}").unwrap();

    let config = IndexConfig::default();
    let meta = FakeFileMetadata::new();
    let registry = ParserRegistry::new();

    let result =
        gazetteer_core::traversal::traverse_workspace(workspace, &config, &meta, false, |path| {
            registry.get_parser_for_path(path).is_some()
        });

    let minified_skipped: Vec<_> = result
        .skipped
        .iter()
        .filter(|(_, r)| *r == SkipReason::Minified)
        .collect();

    assert!(
        minified_skipped.is_empty(),
        ".min.js should NOT be skipped as minified (no prefix before .min.)"
    );
}

#[test]
fn test_traversal_skips_minified_by_long_lines() {
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    // Create a file with a very long line (>500 chars)
    let long_line = "x".repeat(501);
    std::fs::write(workspace.join("minified.js"), &long_line).unwrap();
    std::fs::write(workspace.join("normal.js"), "function foo() {}").unwrap();

    let config = IndexConfig::default();
    let meta = FakeFileMetadata::new();
    let registry = ParserRegistry::new();

    let result =
        gazetteer_core::traversal::traverse_workspace(workspace, &config, &meta, false, |path| {
            registry.get_parser_for_path(path).is_some()
        });

    let skipped_names: Vec<&str> = result
        .skipped
        .iter()
        .filter(|(_, r)| *r == SkipReason::Minified)
        .map(|(p, _)| p.file_name().unwrap().to_str().unwrap())
        .collect();

    assert!(
        skipped_names.contains(&"minified.js"),
        "file with long lines should be skipped as minified"
    );
}

#[test]
fn test_traversal_does_not_skip_file_with_one_long_outlier_line() {
    // Regression: a many-line file with one long outlier line is not minified.
    // Real-indexing path (exempt_special_files=false), non-special filename.
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    let mut notes = "normal line of text\n".repeat(20);
    notes.push_str(&"x".repeat(600));
    notes.push('\n');
    std::fs::write(workspace.join("notes.md"), notes).unwrap();

    // `|_| true`: notes.md has no tree-sitter parser, so a registry-backed predicate
    // would route it to NoParser and it could never reach `files`.
    let config = IndexConfig::default();
    let meta = FakeFileMetadata::new();
    let result =
        gazetteer_core::traversal::traverse_workspace(workspace, &config, &meta, false, |_| true);

    assert!(
        !result
            .skipped
            .iter()
            .any(|(p, r)| p.file_name().unwrap() == "notes.md" && *r == SkipReason::Minified),
        "notes.md with one long outlier line must not be skipped as minified"
    );
    assert!(
        file_names_in(&result.files).contains(&"notes.md"),
        "notes.md with one long outlier line must reach files, got: {:?}",
        file_names_in(&result.files)
    );
}

#[test]
fn test_traversal_skips_binary_files() {
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    // Write a binary file (contains null bytes)
    std::fs::write(
        workspace.join("image.png"),
        b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR",
    )
    .unwrap();
    std::fs::write(workspace.join("main.py"), "def foo(): pass\n").unwrap();

    // `|_| true`: image.png has no parser, and the NoParser check runs before the
    // content read, so a registry-backed predicate would never reach binary detection.
    let config = IndexConfig::default();
    let meta = FakeFileMetadata::new();
    let result =
        gazetteer_core::traversal::traverse_workspace(workspace, &config, &meta, false, |_| true);

    let skipped_names: Vec<&str> = result
        .skipped
        .iter()
        .filter(|(_, r)| *r == SkipReason::Binary)
        .map(|(p, _)| p.file_name().unwrap().to_str().unwrap())
        .collect();

    assert!(
        skipped_names.contains(&"image.png"),
        "binary file should be skipped"
    );
}

#[test]
fn test_traversal_skips_large_files() {
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    let large_file = workspace.join("large.py");
    std::fs::write(&large_file, "def foo(): pass\n").unwrap();

    let config = IndexConfig {
        max_file_size_bytes: 10, // very small limit
        ..Default::default()
    };

    // Use fake metadata to report a large size without creating a real large file
    let meta = FakeFileMetadata::new().with_size(large_file.clone(), 1_000_000);
    let registry = ParserRegistry::new();

    let result =
        gazetteer_core::traversal::traverse_workspace(workspace, &config, &meta, false, |path| {
            registry.get_parser_for_path(path).is_some()
        });

    let skipped_names: Vec<&str> = result
        .skipped
        .iter()
        .filter(|(_, r)| *r == SkipReason::TooLarge)
        .map(|(p, _)| p.file_name().unwrap().to_str().unwrap())
        .collect();

    assert!(
        skipped_names.contains(&"large.py"),
        "large file should be skipped"
    );
}

#[cfg(feature = "lang-python")]
#[test]
fn test_traversal_respects_gitignore() {
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    // Initialize a git repo so .gitignore is respected
    std::process::Command::new("git")
        .args(["init"])
        .current_dir(workspace)
        .output()
        .ok();

    std::fs::write(workspace.join(".gitignore"), "ignored.py\n").unwrap();
    std::fs::write(workspace.join("ignored.py"), "def foo(): pass\n").unwrap();
    std::fs::write(workspace.join("included.py"), "def bar(): pass\n").unwrap();

    let config = IndexConfig::default();
    let meta = FakeFileMetadata::new();
    let registry = ParserRegistry::new();

    let result =
        gazetteer_core::traversal::traverse_workspace(workspace, &config, &meta, false, |path| {
            registry.get_parser_for_path(path).is_some()
        });

    let file_names: Vec<&str> = result
        .files
        .iter()
        .map(|p| p.file_name().unwrap().to_str().unwrap())
        .collect();

    assert!(
        !file_names.contains(&"ignored.py"),
        "gitignored file should not be traversed"
    );
    assert!(
        file_names.contains(&"included.py"),
        "non-ignored file should be included"
    );
}

#[cfg(feature = "lang-python")]
#[test]
fn test_traversal_respects_gazetteerignore() {
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    std::fs::write(workspace.join(".gazetteerignore"), "secret.py\n").unwrap();
    std::fs::write(workspace.join("secret.py"), "def secret(): pass\n").unwrap();
    std::fs::write(workspace.join("public.py"), "def public(): pass\n").unwrap();

    let config = IndexConfig::default();
    let meta = FakeFileMetadata::new();
    let registry = ParserRegistry::new();

    let result =
        gazetteer_core::traversal::traverse_workspace(workspace, &config, &meta, false, |path| {
            registry.get_parser_for_path(path).is_some()
        });

    let file_names: Vec<&str> = result
        .files
        .iter()
        .map(|p| p.file_name().unwrap().to_str().unwrap())
        .collect();

    assert!(
        !file_names.contains(&"secret.py"),
        ".gazetteerignore should exclude secret.py"
    );
    assert!(
        file_names.contains(&"public.py"),
        "public.py should be included"
    );
}

#[test]
fn test_traversal_skips_submodule_git_file() {
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    // Create a subdirectory with a .git FILE (submodule marker)
    let submod = workspace.join("submodule");
    std::fs::create_dir_all(&submod).unwrap();
    std::fs::write(submod.join(".git"), "gitdir: ../.git/modules/submodule\n").unwrap();
    std::fs::write(submod.join("sub.py"), "def sub(): pass\n").unwrap();
    std::fs::write(workspace.join("main.py"), "def main(): pass\n").unwrap();

    let config = IndexConfig {
        index_submodules: false,
        ..Default::default()
    };
    let meta = FakeFileMetadata::new();
    let registry = ParserRegistry::new();

    let result =
        gazetteer_core::traversal::traverse_workspace(workspace, &config, &meta, false, |path| {
            registry.get_parser_for_path(path).is_some()
        });

    let file_names: Vec<String> = result
        .files
        .iter()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .collect();

    assert!(
        !file_names.iter().any(|f| f.contains("submodule")),
        "submodule files should be skipped when index_submodules=false"
    );
}

#[test]
fn test_traversal_empty_workspace() {
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    let config = IndexConfig::default();
    let meta = FakeFileMetadata::new();
    let registry = ParserRegistry::new();

    let result =
        gazetteer_core::traversal::traverse_workspace(workspace, &config, &meta, false, |path| {
            registry.get_parser_for_path(path).is_some()
        });

    assert!(
        result.files.is_empty(),
        "empty workspace should yield no files"
    );
}

// ─── file_patterns Traversal Filter Tests ───────────────────────

#[cfg(feature = "lang-python")]
#[test]
fn test_traversal_file_patterns_allowlist_filters_non_matching() {
    // With file_patterns = ["**/*.py"], only .py files should be included.
    let dir = TempDir::new().unwrap();
    let py_file = dir.path().join("main.py");
    let rs_file = dir.path().join("lib.rs");
    std::fs::write(&py_file, "def foo():\n    pass\n").unwrap();
    std::fs::write(&rs_file, "fn bar() {}\n").unwrap();

    let config = IndexConfig {
        file_patterns: vec!["**/*.py".to_string()],
        ..Default::default()
    };

    let registry = ParserRegistry::new();
    let meta = gazetteer_core::traversal::RealFileMetadata;
    let result =
        gazetteer_core::traversal::traverse_workspace(dir.path(), &config, &meta, false, |path| {
            registry.get_parser_for_path(path).is_some()
        });

    let file_names: Vec<String> = result
        .files
        .iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().to_string())
        .collect();

    assert!(
        file_names.contains(&"main.py".to_string()),
        "main.py should be included"
    );
    assert!(
        !file_names.contains(&"lib.rs".to_string()),
        "lib.rs should be excluded by file_patterns"
    );

    // lib.rs should appear in skipped with FilePattern reason
    let skipped_names: Vec<_> = result
        .skipped
        .iter()
        .filter(|(_, r)| *r == gazetteer_core::traversal::SkipReason::FilePattern)
        .map(|(p, _)| p.file_name().unwrap().to_string_lossy().to_string())
        .collect();
    assert!(
        skipped_names.contains(&"lib.rs".to_string()),
        "lib.rs should be in skipped with FilePattern reason"
    );
}

#[cfg(all(feature = "lang-python", feature = "lang-rust"))]
#[test]
fn test_traversal_file_patterns_empty_includes_all() {
    // With no file_patterns, all parseable files should be included.
    let dir = TempDir::new().unwrap();
    let py_file = dir.path().join("main.py");
    let rs_file = dir.path().join("lib.rs");
    std::fs::write(&py_file, "def foo():\n    pass\n").unwrap();
    std::fs::write(&rs_file, "fn bar() {}\n").unwrap();

    let config = IndexConfig::default();
    let registry = ParserRegistry::new();
    let meta = gazetteer_core::traversal::RealFileMetadata;
    let result =
        gazetteer_core::traversal::traverse_workspace(dir.path(), &config, &meta, false, |path| {
            registry.get_parser_for_path(path).is_some()
        });

    let file_names: Vec<String> = result
        .files
        .iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().to_string())
        .collect();

    assert!(
        file_names.contains(&"main.py".to_string()),
        "main.py should be included"
    );
    assert!(
        file_names.contains(&"lib.rs".to_string()),
        "lib.rs should be included when no file_patterns"
    );
}

#[cfg(feature = "lang-python")]
#[cfg(unix)]
#[test]
fn test_traversal_symlink_circular_loop() {
    let dir = TempDir::new().unwrap();
    let workspace = dir.path();

    std::fs::write(workspace.join("main.py"), "def foo(): pass\n").unwrap();

    // Create a circular symlink pointing back to the workspace.
    std::os::unix::fs::symlink(workspace, workspace.join("loop_link")).unwrap();

    let config = IndexConfig::default();
    let meta = FakeFileMetadata::new();
    let registry = ParserRegistry::new();

    let result =
        gazetteer_core::traversal::traverse_workspace(workspace, &config, &meta, false, |path| {
            registry.get_parser_for_path(path).is_some()
        });

    let file_names: Vec<&str> = result
        .files
        .iter()
        .map(|p| p.file_name().unwrap().to_str().unwrap())
        .collect();

    assert!(
        file_names.contains(&"main.py"),
        "main.py should be included"
    );
}

#[cfg(feature = "lang-python")]
#[test]
fn test_traversal_index_submodules_true() {
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    // Create a subdirectory with a .git FILE (submodule marker)
    let submod = workspace.join("submodule");
    std::fs::create_dir_all(&submod).unwrap();
    std::fs::write(submod.join(".git"), "gitdir: ../.git/modules/submodule\n").unwrap();
    std::fs::write(submod.join("sub.py"), "def sub(): pass\n").unwrap();
    std::fs::write(workspace.join("main.py"), "def main(): pass\n").unwrap();

    let registry = ParserRegistry::new();
    let meta = FakeFileMetadata::new();

    let include_config = IndexConfig {
        index_submodules: true,
        ..Default::default()
    };
    let include_result = gazetteer_core::traversal::traverse_workspace(
        workspace,
        &include_config,
        &meta,
        false,
        |path| registry.get_parser_for_path(path).is_some(),
    );

    let include_files: Vec<String> = include_result
        .files
        .iter()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .collect();

    assert!(
        include_files.iter().any(|p| p.contains("submodule")),
        "submodule files should be included when index_submodules=true"
    );

    let exclude_config = IndexConfig {
        index_submodules: false,
        ..Default::default()
    };
    let exclude_result = gazetteer_core::traversal::traverse_workspace(
        workspace,
        &exclude_config,
        &meta,
        false,
        |path| registry.get_parser_for_path(path).is_some(),
    );

    let exclude_files: Vec<String> = exclude_result
        .files
        .iter()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .collect();

    assert!(
        !exclude_files.iter().any(|p| p.contains("submodule")),
        "submodule files should be skipped when index_submodules=false"
    );
}

#[cfg(feature = "lang-python")]
#[test]
fn test_traversal_nested_gazetteerignore_respected() {
    // A .gazetteerignore in a subdirectory should exclude files within that subdirectory.
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    let subdir = workspace.join("subdir");
    std::fs::create_dir_all(&subdir).unwrap();
    std::fs::write(subdir.join(".gazetteerignore"), "secret.py\n").unwrap();
    std::fs::write(subdir.join("secret.py"), "def secret(): pass\n").unwrap();
    std::fs::write(subdir.join("public.py"), "def public(): pass\n").unwrap();
    std::fs::write(workspace.join("root.py"), "def root(): pass\n").unwrap();

    let config = IndexConfig::default();
    let meta = FakeFileMetadata::new();
    let registry = ParserRegistry::new();

    let result =
        gazetteer_core::traversal::traverse_workspace(workspace, &config, &meta, false, |path| {
            registry.get_parser_for_path(path).is_some()
        });

    let file_names: Vec<String> = result
        .files
        .iter()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .collect();

    assert!(
        !file_names.iter().any(|f| f.ends_with("subdir/secret.py")),
        "nested .gazetteerignore should exclude secret.py in that subdirectory"
    );
    assert!(
        file_names.iter().any(|f| f.ends_with("subdir/public.py")),
        "public.py in subdirectory should still be included"
    );
    assert!(
        file_names.iter().any(|f| f.ends_with("root.py")),
        "root.py should be included"
    );
}

#[cfg(feature = "lang-python")]
#[test]
fn test_traversal_nested_gitignore_respected() {
    // A .gitignore in a subdirectory should exclude files within that subdirectory.
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    // Initialize a git repo so .gitignore files are respected
    std::process::Command::new("git")
        .args(["init"])
        .current_dir(workspace)
        .output()
        .ok();

    let subdir = workspace.join("subdir");
    std::fs::create_dir_all(&subdir).unwrap();
    std::fs::write(subdir.join(".gitignore"), "ignored.py\n").unwrap();
    std::fs::write(subdir.join("ignored.py"), "def ignored(): pass\n").unwrap();
    std::fs::write(subdir.join("included.py"), "def included(): pass\n").unwrap();
    std::fs::write(workspace.join("root.py"), "def root(): pass\n").unwrap();

    let config = IndexConfig::default();
    let meta = FakeFileMetadata::new();
    let registry = ParserRegistry::new();

    let result =
        gazetteer_core::traversal::traverse_workspace(workspace, &config, &meta, false, |path| {
            registry.get_parser_for_path(path).is_some()
        });

    let file_names: Vec<String> = result
        .files
        .iter()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .collect();

    assert!(
        !file_names.iter().any(|f| f.ends_with("subdir/ignored.py")),
        "nested .gitignore should exclude ignored.py in that subdirectory"
    );
    assert!(
        file_names.iter().any(|f| f.ends_with("subdir/included.py")),
        "included.py in subdirectory should still be included"
    );
}

#[cfg(feature = "lang-python")]
#[test]
fn test_traversal_workspace_subdirectory_of_git_repo() {
    // When workspace_path is a subdirectory of a git repo, the ignore crate
    // walks up to the git root and applies .gitignore rules from there.
    let tmp = TempDir::new().unwrap();
    let git_root = tmp.path();

    // Initialize git repo at the root
    std::process::Command::new("git")
        .args(["init"])
        .current_dir(git_root)
        .output()
        .ok();

    // .gitignore at git root ignores a file in the subdir
    std::fs::write(git_root.join(".gitignore"), "ignored.py\n").unwrap();

    let subdir = git_root.join("subdir");
    std::fs::create_dir_all(&subdir).unwrap();
    std::fs::write(subdir.join("ignored.py"), "def ignored(): pass\n").unwrap();
    std::fs::write(subdir.join("included.py"), "def included(): pass\n").unwrap();

    // Traverse only the subdir, not the git root
    let config = IndexConfig::default();
    let meta = FakeFileMetadata::new();
    let registry = ParserRegistry::new();

    let result =
        gazetteer_core::traversal::traverse_workspace(&subdir, &config, &meta, false, |path| {
            registry.get_parser_for_path(path).is_some()
        });

    let file_names: Vec<String> = result
        .files
        .iter()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .collect();

    assert!(
        !file_names.iter().any(|f| f.ends_with("ignored.py")),
        "parent .gitignore rules should apply when workspace is a subdirectory of a git repo"
    );
    assert!(
        file_names.iter().any(|f| f.ends_with("included.py")),
        "included.py should be traversed"
    );
}

#[cfg(feature = "lang-python")]
#[test]
fn test_traversal_workspace_not_in_git_repo() {
    // When workspace_path is not inside any git repo, traversal should work
    // normally without any .gitignore walking (no git root to walk up to).
    // We use /tmp/opencode as a directory that is not a git repo.
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    // Ensure there is no .git directory here (TempDir creates in /tmp which is not a git repo)
    std::fs::write(workspace.join("main.py"), "def main(): pass\n").unwrap();
    std::fs::write(workspace.join("utils.py"), "def util(): pass\n").unwrap();

    let config = IndexConfig::default();
    let meta = FakeFileMetadata::new();
    let registry = ParserRegistry::new();

    let result =
        gazetteer_core::traversal::traverse_workspace(workspace, &config, &meta, false, |path| {
            registry.get_parser_for_path(path).is_some()
        });

    let file_names: Vec<&str> = result
        .files
        .iter()
        .map(|p| p.file_name().unwrap().to_str().unwrap())
        .collect();

    assert!(
        file_names.contains(&"main.py"),
        "main.py should be included when workspace is not in a git repo"
    );
    assert!(
        file_names.contains(&"utils.py"),
        "utils.py should be included when workspace is not in a git repo"
    );
}

#[cfg(feature = "lang-python")]
#[test]
fn test_traversal_multiple_independent_git_repos() {
    // A workspace containing multiple independent git repos (each with a .git/ directory)
    // should traverse all repos and respect each repo's .gitignore independently.
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    // repo_a: ignores ignored_a.py
    let repo_a = workspace.join("repo_a");
    std::fs::create_dir_all(&repo_a).unwrap();
    std::process::Command::new("git")
        .args(["init"])
        .current_dir(&repo_a)
        .output()
        .ok();
    std::fs::write(repo_a.join(".gitignore"), "ignored_a.py\n").unwrap();
    std::fs::write(repo_a.join("ignored_a.py"), "def ignored_a(): pass\n").unwrap();
    std::fs::write(repo_a.join("included_a.py"), "def included_a(): pass\n").unwrap();

    // repo_b: ignores ignored_b.py
    let repo_b = workspace.join("repo_b");
    std::fs::create_dir_all(&repo_b).unwrap();
    std::process::Command::new("git")
        .args(["init"])
        .current_dir(&repo_b)
        .output()
        .ok();
    std::fs::write(repo_b.join(".gitignore"), "ignored_b.py\n").unwrap();
    std::fs::write(repo_b.join("ignored_b.py"), "def ignored_b(): pass\n").unwrap();
    std::fs::write(repo_b.join("included_b.py"), "def included_b(): pass\n").unwrap();

    let config = IndexConfig::default();
    let meta = FakeFileMetadata::new();
    let registry = ParserRegistry::new();

    let result =
        gazetteer_core::traversal::traverse_workspace(workspace, &config, &meta, false, |path| {
            registry.get_parser_for_path(path).is_some()
        });

    let file_names: Vec<String> = result
        .files
        .iter()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .collect();

    assert!(
        file_names
            .iter()
            .any(|f| f.ends_with("repo_a/included_a.py")),
        "included_a.py from repo_a should be traversed"
    );
    assert!(
        file_names
            .iter()
            .any(|f| f.ends_with("repo_b/included_b.py")),
        "included_b.py from repo_b should be traversed"
    );
    assert!(
        !file_names
            .iter()
            .any(|f| f.ends_with("repo_a/ignored_a.py")),
        "ignored_a.py should be excluded by repo_a's .gitignore"
    );
    assert!(
        !file_names
            .iter()
            .any(|f| f.ends_with("repo_b/ignored_b.py")),
        "ignored_b.py should be excluded by repo_b's .gitignore"
    );
}

#[cfg(feature = "lang-python")]
#[test]
fn test_traversal_git_directory_always_traversed() {
    // A directory containing a .git/ DIRECTORY (independent repo, not a submodule)
    // should always be traversed regardless of index_submodules setting.
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    // Create a subdirectory with a .git/ DIRECTORY (independent repo)
    let repo = workspace.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    std::process::Command::new("git")
        .args(["init"])
        .current_dir(&repo)
        .output()
        .ok();
    std::fs::write(repo.join("repo.py"), "def repo_func(): pass\n").unwrap();
    std::fs::write(workspace.join("main.py"), "def main(): pass\n").unwrap();

    let registry = ParserRegistry::new();
    let meta = FakeFileMetadata::new();

    // With index_submodules=false, .git/ DIRECTORY repos should still be traversed
    let config = IndexConfig {
        index_submodules: false,
        ..Default::default()
    };
    let result =
        gazetteer_core::traversal::traverse_workspace(workspace, &config, &meta, false, |path| {
            registry.get_parser_for_path(path).is_some()
        });

    let file_names: Vec<String> = result
        .files
        .iter()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .collect();

    assert!(
        file_names.iter().any(|f| f.ends_with("repo/repo.py")),
        "repo.py inside a .git/ directory repo should be traversed even with index_submodules=false"
    );
    assert!(
        file_names.iter().any(|f| f.ends_with("main.py")),
        "main.py should be included"
    );
}

#[cfg(feature = "lang-python")]
#[test]
fn test_traversal_exclude_patterns() {
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    let src_dir = workspace.join("src");
    let tests_dir = workspace.join("tests");
    std::fs::create_dir_all(&src_dir).unwrap();
    std::fs::create_dir_all(&tests_dir).unwrap();

    std::fs::write(src_dir.join("main.py"), "def main(): pass\n").unwrap();
    std::fs::write(tests_dir.join("test_main.py"), "def test_main(): pass\n").unwrap();

    let config = IndexConfig {
        exclude_patterns: vec!["tests/**".to_string()],
        ..Default::default()
    };
    let meta = FakeFileMetadata::new();
    let registry = ParserRegistry::new();

    let result =
        gazetteer_core::traversal::traverse_workspace(workspace, &config, &meta, false, |path| {
            registry.get_parser_for_path(path).is_some()
        });

    let file_names: Vec<String> = result
        .files
        .iter()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .collect();

    assert!(
        file_names.iter().any(|p| p.contains("src/main.py")),
        "src/main.py should be included"
    );
    assert!(
        !file_names.iter().any(|p| p.contains("tests/test_main.py")),
        "tests/test_main.py should be excluded by exclude_patterns"
    );
}

// ─── Skip Reason Accounting Tests ─────────────────────────────────

#[cfg(feature = "lang-python")]
#[test]
fn test_traversal_skipped_contains_gitignore_reason() {
    // Verifies that gitignored files appear in `skipped` with SkipReason::Gitignore.
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    // Initialize a git repo so .gitignore is respected.
    std::process::Command::new("git")
        .args(["init"])
        .current_dir(workspace)
        .output()
        .ok();

    std::fs::write(workspace.join(".gitignore"), "ignored.py\n").unwrap();
    std::fs::write(workspace.join("ignored.py"), "def foo(): pass\n").unwrap();
    std::fs::write(workspace.join("included.py"), "def bar(): pass\n").unwrap();

    let config = IndexConfig::default();
    let meta = FakeFileMetadata::new();
    let registry = ParserRegistry::new();

    let result =
        gazetteer_core::traversal::traverse_workspace(workspace, &config, &meta, false, |path| {
            registry.get_parser_for_path(path).is_some()
        });

    let gitignore_skipped: Vec<&str> = result
        .skipped
        .iter()
        .filter(|(_, r)| *r == SkipReason::Gitignore)
        .map(|(p, _)| p.file_name().unwrap().to_str().unwrap())
        .collect();

    assert!(
        gitignore_skipped.contains(&"ignored.py"),
        "ignored.py should appear in skipped with SkipReason::Gitignore"
    );

    let file_names: Vec<&str> = result
        .files
        .iter()
        .map(|p| p.file_name().unwrap().to_str().unwrap())
        .collect();
    assert!(
        file_names.contains(&"included.py"),
        "included.py should still be traversed"
    );
}

#[cfg(feature = "lang-python")]
#[test]
fn test_traversal_skipped_contains_gazetteerignore_reason() {
    // Verifies that .gazetteerignore-filtered files appear in `skipped` with SkipReason::GazetteerIgnore.
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    std::fs::write(workspace.join(".gazetteerignore"), "secret.py\n").unwrap();
    std::fs::write(workspace.join("secret.py"), "def secret(): pass\n").unwrap();
    std::fs::write(workspace.join("public.py"), "def public(): pass\n").unwrap();

    let config = IndexConfig::default();
    let meta = FakeFileMetadata::new();
    let registry = ParserRegistry::new();

    let result =
        gazetteer_core::traversal::traverse_workspace(workspace, &config, &meta, false, |path| {
            registry.get_parser_for_path(path).is_some()
        });

    let gazetteerignore_skipped: Vec<&str> = result
        .skipped
        .iter()
        .filter(|(_, r)| *r == SkipReason::GazetteerIgnore)
        .map(|(p, _)| p.file_name().unwrap().to_str().unwrap())
        .collect();

    assert!(
        gazetteerignore_skipped.contains(&"secret.py"),
        "secret.py should appear in skipped with SkipReason::GazetteerIgnore"
    );

    let file_names: Vec<&str> = result
        .files
        .iter()
        .map(|p| p.file_name().unwrap().to_str().unwrap())
        .collect();
    assert!(
        file_names.contains(&"public.py"),
        "public.py should still be traversed"
    );
}

#[cfg(feature = "lang-python")]
#[test]
fn test_traversal_skipped_contains_exclude_pattern_reason() {
    // Verifies that exclude_pattern-filtered files appear in `skipped` with SkipReason::ExcludePattern.
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    let tests_dir = workspace.join("tests");
    std::fs::create_dir_all(&tests_dir).unwrap();
    std::fs::write(tests_dir.join("test_foo.py"), "def test_foo(): pass\n").unwrap();
    std::fs::write(workspace.join("main.py"), "def main(): pass\n").unwrap();

    let config = IndexConfig {
        exclude_patterns: vec!["tests/**".to_string()],
        ..Default::default()
    };
    let meta = FakeFileMetadata::new();
    let registry = ParserRegistry::new();

    let result =
        gazetteer_core::traversal::traverse_workspace(workspace, &config, &meta, false, |path| {
            registry.get_parser_for_path(path).is_some()
        });

    let exclude_skipped: Vec<String> = result
        .skipped
        .iter()
        .filter(|(_, r)| *r == SkipReason::ExcludePattern)
        .map(|(p, _)| p.to_string_lossy().to_string())
        .collect();

    assert!(
        exclude_skipped.iter().any(|p| p.contains("test_foo.py")),
        "test_foo.py should appear in skipped with SkipReason::ExcludePattern"
    );

    let file_names: Vec<&str> = result
        .files
        .iter()
        .map(|p| p.file_name().unwrap().to_str().unwrap())
        .collect();
    assert!(
        file_names.contains(&"main.py"),
        "main.py should still be traversed"
    );
}

#[cfg(feature = "lang-python")]
#[test]
fn test_traversal_large_text_file_rejected_without_full_buffering() {
    // Verifies that a large text file is rejected by the size filter.
    // Uses FakeFileMetadata to report a large size without creating a real large file,
    // confirming the size check runs before full content buffering.
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    let large_file = workspace.join("large.py");
    // Write a small file on disk — FakeFileMetadata will report a large size.
    std::fs::write(&large_file, "def foo(): pass\n").unwrap();
    std::fs::write(workspace.join("small.py"), "def bar(): pass\n").unwrap();

    let config = IndexConfig {
        max_file_size_bytes: 100,
        ..Default::default()
    };

    // FakeFileMetadata reports large.py as 10 MB without actually creating a large file.
    let meta = FakeFileMetadata::new().with_size(large_file.clone(), 10_000_000);
    let registry = ParserRegistry::new();

    let result =
        gazetteer_core::traversal::traverse_workspace(workspace, &config, &meta, false, |path| {
            registry.get_parser_for_path(path).is_some()
        });

    let too_large_skipped: Vec<&str> = result
        .skipped
        .iter()
        .filter(|(_, r)| *r == SkipReason::TooLarge)
        .map(|(p, _)| p.file_name().unwrap().to_str().unwrap())
        .collect();

    assert!(
        too_large_skipped.contains(&"large.py"),
        "large.py should be skipped with SkipReason::TooLarge"
    );

    let file_names: Vec<&str> = result
        .files
        .iter()
        .map(|p| p.file_name().unwrap().to_str().unwrap())
        .collect();
    assert!(
        file_names.contains(&"small.py"),
        "small.py should still be traversed"
    );
}

#[cfg(feature = "lang-python")]
#[test]
fn test_traversal_git_info_exclude_skips_file() {
    // Files listed in .git/info/exclude should be skipped with SkipReason::Gitignore.
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    std::process::Command::new("git")
        .args(["init"])
        .current_dir(workspace)
        .output()
        .ok();

    // Write to .git/info/exclude
    let git_info = workspace.join(".git").join("info");
    std::fs::create_dir_all(&git_info).unwrap();
    std::fs::write(git_info.join("exclude"), "excluded_local.py\n").unwrap();
    std::fs::write(workspace.join("excluded_local.py"), "def foo(): pass\n").unwrap();
    std::fs::write(workspace.join("included.py"), "def bar(): pass\n").unwrap();

    let config = IndexConfig::default();
    let meta = FakeFileMetadata::new();
    let registry = ParserRegistry::new();

    let result =
        gazetteer_core::traversal::traverse_workspace(workspace, &config, &meta, false, |path| {
            registry.get_parser_for_path(path).is_some()
        });

    let gitignore_skipped: Vec<&str> = result
        .skipped
        .iter()
        .filter(|(_, r)| *r == SkipReason::Gitignore)
        .map(|(p, _)| p.file_name().unwrap().to_str().unwrap())
        .collect();

    assert!(
        gitignore_skipped.contains(&"excluded_local.py"),
        "file in .git/info/exclude should be skipped with SkipReason::Gitignore"
    );

    let file_names: Vec<&str> = result
        .files
        .iter()
        .map(|p| p.file_name().unwrap().to_str().unwrap())
        .collect();
    assert!(
        file_names.contains(&"included.py"),
        "included.py should be traversed"
    );
}

#[test]
fn test_traversal_gazetteerignore_wins_over_exclude_patterns() {
    // A file matching both .gazetteerignore and exclude_patterns should be reported
    // as SkipReason::GazetteerIgnore (gazetteerignore has higher priority).
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    std::fs::write(workspace.join(".gazetteerignore"), "both.py\n").unwrap();
    std::fs::write(workspace.join("both.py"), "def both(): pass\n").unwrap();

    let config = IndexConfig {
        exclude_patterns: vec!["both.py".to_string()],
        ..Default::default()
    };
    let meta = FakeFileMetadata::new();
    let registry = ParserRegistry::new();

    let result =
        gazetteer_core::traversal::traverse_workspace(workspace, &config, &meta, false, |path| {
            registry.get_parser_for_path(path).is_some()
        });

    let skip_reason = result
        .skipped
        .iter()
        .find(|(p, _)| p.file_name().unwrap().to_str().unwrap() == "both.py")
        .map(|(_, r)| r.clone());

    assert_eq!(
        skip_reason,
        Some(SkipReason::GazetteerIgnore),
        "file matching both .gazetteerignore and exclude_patterns should report GazetteerIgnore"
    );
}

#[test]
fn test_traversal_too_large_wins_over_binary() {
    // A file that is both binary (non-UTF-8) and exceeds max_file_size_bytes should
    // be reported as SkipReason::TooLarge: the size check (stat only) runs before the
    // content read, so the binary file is rejected without ever being read.
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    let binary_file = workspace.join("binary_large.bin");
    // Write actual binary content (non-UTF-8)
    std::fs::write(&binary_file, b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR").unwrap();

    let config = IndexConfig {
        max_file_size_bytes: 5, // very small limit — file exceeds it
        ..Default::default()
    };

    // file_size reports the file as large; the real binary content would fail
    // read_to_string, but the size check rejects it first.
    let meta = FakeFileMetadata::new().with_size(binary_file.clone(), 1_000_000);
    let registry = ParserRegistry::new();

    let result =
        gazetteer_core::traversal::traverse_workspace(workspace, &config, &meta, false, |path| {
            registry.get_parser_for_path(path).is_some()
        });

    let skip_reason = result
        .skipped
        .iter()
        .find(|(p, _)| p.file_name().unwrap().to_str().unwrap() == "binary_large.bin")
        .map(|(_, r)| r.clone());

    assert_eq!(
        skip_reason,
        Some(SkipReason::TooLarge),
        "oversized file should be reported as TooLarge even if its content is also binary"
    );
}

#[test]
fn test_traversal_skips_all_lock_files() {
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    let lock_files = [
        "package-lock.json",
        "yarn.lock",
        "Cargo.lock",
        "poetry.lock",
        "Gemfile.lock",
        "composer.lock",
    ];

    for name in &lock_files {
        std::fs::write(workspace.join(name), "# lock content").unwrap();
    }
    std::fs::write(workspace.join("main.py"), "def foo(): pass\n").unwrap();

    let config = IndexConfig::default();
    let meta = FakeFileMetadata::new();
    let registry = ParserRegistry::new();

    let result =
        gazetteer_core::traversal::traverse_workspace(workspace, &config, &meta, false, |path| {
            registry.get_parser_for_path(path).is_some()
        });

    let lock_skipped: Vec<&str> = result
        .skipped
        .iter()
        .filter(|(_, r)| *r == SkipReason::LockFile)
        .map(|(p, _)| p.file_name().unwrap().to_str().unwrap())
        .collect();

    for name in &lock_files {
        assert!(
            lock_skipped.contains(name),
            "{} should be skipped as a lock file",
            name
        );
    }
}

// ─── .gazetteerignore in non-git workspace ─────────────────────────────────────

#[cfg(feature = "lang-python")]
#[test]
fn test_gazetteerignore_respected_in_non_git_workspace() {
    // When the workspace is not inside any git repo, .gazetteerignore should still
    // be honoured.
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    // No .git directory — this is a plain directory, not a git repo.
    std::fs::write(workspace.join("main.py"), "def main(): pass\n").unwrap();
    std::fs::write(workspace.join("secret.py"), "PASSWORD = 'hunter2'\n").unwrap();
    std::fs::write(workspace.join(".gazetteerignore"), "secret.py\n").unwrap();

    let config = IndexConfig::default();
    let meta = FakeFileMetadata::new();
    let registry = ParserRegistry::new();

    let result =
        gazetteer_core::traversal::traverse_workspace(workspace, &config, &meta, false, |path| {
            registry.get_parser_for_path(path).is_some()
        });

    let file_names: Vec<&str> = result
        .files
        .iter()
        .map(|p| p.file_name().unwrap().to_str().unwrap())
        .collect();

    assert!(
        file_names.contains(&"main.py"),
        "main.py should be included, got: {file_names:?}"
    );
    assert!(
        !file_names.contains(&"secret.py"),
        "secret.py should be excluded by .gazetteerignore in non-git workspace, got: {file_names:?}"
    );

    let gazetteerignore_skipped: Vec<&str> = result
        .skipped
        .iter()
        .filter(|(_, r)| *r == SkipReason::GazetteerIgnore)
        .map(|(p, _)| p.file_name().unwrap().to_str().unwrap())
        .collect();
    assert!(
        gazetteerignore_skipped.contains(&"secret.py"),
        "secret.py should appear in skipped with GazetteerIgnore reason, got: {gazetteerignore_skipped:?}"
    );
}

// ─── Special files bypass the minified / lock-file heuristics ──────────────────

/// Traverse with every parse-capable file accepted (`has_parser` always true), as
/// `service::generate` does for its in-scope enumeration. `exempt_special_files`
/// is passed explicitly by each caller.
fn traverse_parseable(
    workspace: &Path,
    exempt_special_files: bool,
) -> gazetteer_core::traversal::TraversalResult {
    let config = IndexConfig::default();
    let meta = FakeFileMetadata::new();
    gazetteer_core::traversal::traverse_workspace(
        workspace,
        &config,
        &meta,
        exempt_special_files,
        |_| true,
    )
}

fn file_names_in(paths: &[PathBuf]) -> Vec<&str> {
    paths
        .iter()
        .map(|p| p.file_name().unwrap().to_str().unwrap())
        .collect()
}

#[test]
fn test_special_file_with_long_line_is_not_skipped_as_minified() {
    // README.md is a well-known special file; a long paragraph line must not
    // knock it out of the in-scope file list when the caller opts in.
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    // Single-line, minified-shaped content: trips the heuristic absent the exemption.
    std::fs::write(workspace.join("README.md"), "x".repeat(501)).unwrap();

    let result = traverse_parseable(workspace, true);

    assert!(
        !result
            .skipped
            .iter()
            .any(|(p, r)| p.file_name().unwrap() == "README.md" && *r == SkipReason::Minified),
        "README.md (special) must not be skipped as minified"
    );
    assert!(
        file_names_in(&result.files).contains(&"README.md"),
        "README.md (special) with a long line must reach files, got: {:?}",
        file_names_in(&result.files)
    );
}

#[test]
fn test_special_lock_file_is_not_skipped_as_lock_file() {
    // Cargo.lock is both a LOCK_FILES entry and a SPECIAL_FILENAMES entry.
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    std::fs::write(workspace.join("Cargo.lock"), "# lock content\n").unwrap();

    let result = traverse_parseable(workspace, true);

    assert!(
        !result
            .skipped
            .iter()
            .any(|(p, r)| p.file_name().unwrap() == "Cargo.lock" && *r == SkipReason::LockFile),
        "Cargo.lock (special) must not be skipped as a lock file"
    );
    assert!(
        file_names_in(&result.files).contains(&"Cargo.lock"),
        "Cargo.lock (special) must reach files, got: {:?}",
        file_names_in(&result.files)
    );
}

#[test]
fn test_non_special_long_line_file_still_skipped_as_minified() {
    // Regression guard: the bypass is scoped to special files only, whatever the flag.
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    std::fs::write(workspace.join("vendor.js"), "x".repeat(501)).unwrap();

    for exempt in [false, true] {
        let result = traverse_parseable(workspace, exempt);

        assert!(
            result
                .skipped
                .iter()
                .any(|(p, r)| p.file_name().unwrap() == "vendor.js" && *r == SkipReason::Minified),
            "exempt_special_files={exempt}: non-special vendor.js with a long line must still be skipped as minified"
        );
        assert!(
            !file_names_in(&result.files).contains(&"vendor.js"),
            "exempt_special_files={exempt}: non-special vendor.js with a long line must not reach files"
        );
    }
}

#[test]
fn test_non_special_lock_file_still_skipped_as_lock_file() {
    // poetry.lock is in LOCK_FILES but not in SPECIAL_FILENAMES: must stay skipped.
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    std::fs::write(workspace.join("poetry.lock"), "# lock content\n").unwrap();

    for exempt in [false, true] {
        let result = traverse_parseable(workspace, exempt);

        assert!(
            result
                .skipped
                .iter()
                .any(|(p, r)| p.file_name().unwrap() == "poetry.lock" && *r == SkipReason::LockFile),
            "exempt_special_files={exempt}: non-special poetry.lock must still be skipped as a lock file"
        );
    }
}

#[test]
fn test_special_file_with_long_line_reports_no_parser_before_minified() {
    // Real-indexing equivalent: registry-backed has_parser, exempt_special_files=false.
    // README.md has no parser, and the NoParser check runs before the content read
    // (and so before the long-lines check), so the recorded reason is NoParser.
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    // Single-line, minified-shaped content: trips the heuristic with the flag off.
    std::fs::write(workspace.join("README.md"), "x".repeat(501)).unwrap();

    let config = IndexConfig::default();
    let meta = FakeFileMetadata::new();
    let registry = ParserRegistry::new();
    let result =
        gazetteer_core::traversal::traverse_workspace(workspace, &config, &meta, false, |path| {
            registry.get_parser_for_path(path).is_some()
        });

    assert!(
        result
            .skipped
            .iter()
            .any(|(p, r)| p.file_name().unwrap() == "README.md" && *r == SkipReason::NoParser),
        "README.md without a parser must be skipped as NoParser (checked before the long-lines heuristic)"
    );
    assert!(
        !result
            .skipped
            .iter()
            .any(|(p, r)| p.file_name().unwrap() == "README.md" && *r == SkipReason::Minified),
        "README.md without a parser must not be reported as Minified"
    );
}

#[test]
fn test_special_file_with_parser_and_long_line_still_minified_without_flag() {
    // Edge case: setup.py / mix.exs are special files that DO have a registered
    // tree-sitter parser. Real indexing (exempt_special_files=false) must keep
    // skipping them as Minified; only the explicit generate opt-in exempts them.
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    let long = "x".repeat(501);
    std::fs::write(workspace.join("setup.py"), &long).unwrap();
    std::fs::write(workspace.join("mix.exs"), &long).unwrap();

    let config = IndexConfig::default();
    let meta = FakeFileMetadata::new();
    let result =
        gazetteer_core::traversal::traverse_workspace(workspace, &config, &meta, false, |_| true);

    for name in ["setup.py", "mix.exs"] {
        assert!(
            result
                .skipped
                .iter()
                .any(|(p, r)| p.file_name().unwrap() == name && *r == SkipReason::Minified),
            "{name} with a long line must stay Minified when exempt_special_files=false"
        );
        assert!(
            !file_names_in(&result.files).contains(&name),
            "{name} must not reach files when exempt_special_files=false"
        );
    }

    // Same workspace with the opt-in: the exemption now applies, proving the flag
    // (not the parser) is what decides.
    let opted_in = traverse_parseable(workspace, true);
    for name in ["setup.py", "mix.exs"] {
        assert!(
            file_names_in(&opted_in.files).contains(&name),
            "{name} must reach files when exempt_special_files=true"
        );
    }
}

#[test]
fn test_special_file_binary_still_skipped_as_binary() {
    // Other filters still apply to special files: non-UTF-8 content is still Binary,
    // with the flag off and on.
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    std::fs::write(workspace.join("README.md"), [0xffu8, 0xfe, 0x00, 0x81]).unwrap();

    for exempt in [false, true] {
        let result = traverse_parseable(workspace, exempt);

        assert!(
            result
                .skipped
                .iter()
                .any(|(p, r)| p.file_name().unwrap() == "README.md" && *r == SkipReason::Binary),
            "exempt_special_files={exempt}: binary special file must still be skipped as Binary"
        );
        assert!(!file_names_in(&result.files).contains(&"README.md"));
    }
}

// ─── Ignored directory contents are not enumerated ────────────────────────────

#[test]
fn test_traversal_gitignored_directory_nested_files_not_reported() {
    // Contract: a file nested several levels inside a gitignored directory is not
    // enumerated at all, so it appears in neither `files` nor `skipped`. Only direct
    // children of in-scope directories get individual skip-reason attribution.
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    std::process::Command::new("git")
        .args(["init"])
        .current_dir(workspace)
        .output()
        .ok();

    std::fs::write(workspace.join(".gitignore"), "build/\nignored.py\n").unwrap();
    let nested = workspace.join("build").join("deep").join("nested");
    std::fs::create_dir_all(&nested).unwrap();
    std::fs::write(nested.join("x.py"), "def x(): pass\n").unwrap();
    std::fs::write(workspace.join("ignored.py"), "def ignored(): pass\n").unwrap();
    std::fs::write(workspace.join("included.py"), "def included(): pass\n").unwrap();

    let result = traverse_parseable(workspace, false);

    let build_dir = workspace.join("build");
    assert!(
        !result.files.iter().any(|p| p.starts_with(&build_dir)),
        "files nested under gitignored build/ must not be in files, got: {:?}",
        result.files
    );
    assert!(
        !result
            .skipped
            .iter()
            .any(|(p, _)| p.starts_with(&build_dir)),
        "files nested under gitignored build/ must not appear in skipped, got: {:?}",
        result.skipped
    );
    assert!(
        result
            .skipped
            .iter()
            .any(|(p, r)| p.file_name().unwrap() == "ignored.py" && *r == SkipReason::Gitignore),
        "shallow gitignored ignored.py must still be reported as Gitignore, got: {:?}",
        result.skipped
    );
    assert!(
        file_names_in(&result.files).contains(&"included.py"),
        "included.py must reach files, got: {:?}",
        file_names_in(&result.files)
    );
}

// ─── Rejection ordering: path/stat checks run before the content read ─────────

#[test]
fn test_traversal_unreadable_rejected_file_is_skipped_not_errored() {
    // A file already rejected on size or parser grounds is never read, so an unreadable
    // (permission-denied) one is recorded as a plain skip, not as an IO error.
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    let big = workspace.join("big.py");
    let unparsed = workspace.join("unparsed.bin");
    std::fs::write(&big, "def big(): pass\n").unwrap();
    std::fs::write(&unparsed, "opaque").unwrap();

    let config = IndexConfig::default();
    let meta = TrackingMeta::default()
        .with_size(big.clone(), 100_000_000)
        .with_permission_denied_read(big.clone())
        .with_permission_denied_read(unparsed.clone());

    let result =
        gazetteer_core::traversal::traverse_workspace(workspace, &config, &meta, false, |path| {
            !path.ends_with("unparsed.bin")
        });

    assert!(
        result
            .skipped
            .iter()
            .any(|(p, r)| p.file_name().unwrap() == "big.py" && *r == SkipReason::TooLarge),
        "unreadable oversized file must be skipped as TooLarge, got: {:?}",
        result.skipped
    );
    assert!(
        result
            .skipped
            .iter()
            .any(|(p, r)| p.file_name().unwrap() == "unparsed.bin" && *r == SkipReason::NoParser),
        "unreadable no-parser file must be skipped as NoParser, got: {:?}",
        result.skipped
    );
    assert!(
        result.errors.is_empty(),
        "rejected files must not be read, so no IO error should be recorded, got: {:?}",
        result.errors
    );
}

#[test]
fn test_traversal_rejected_files_are_not_read() {
    // Oversized, no-parser, and file_patterns-excluded files are rejected before the
    // content read. The accepted file is read exactly once (positive control, which
    // also guards the path-key lookups below).
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    let big = workspace.join("big.py");
    let unparsed = workspace.join("unparsed.bin");
    let excluded = workspace.join("lib.rs");
    let accepted = workspace.join("ok.py");
    for path in [&big, &unparsed, &excluded, &accepted] {
        std::fs::write(path, "def f(): pass\n").unwrap();
    }

    let config = IndexConfig {
        file_patterns: vec!["**/*.py".to_string()],
        ..Default::default()
    };
    let meta = TrackingMeta::default().with_size(big.clone(), 100_000_000);

    let result =
        gazetteer_core::traversal::traverse_workspace(workspace, &config, &meta, false, |path| {
            !path.ends_with("unparsed.bin")
        });

    let reason_of = |name: &str| {
        result
            .skipped
            .iter()
            .find(|(p, _)| p.file_name().unwrap() == name)
            .map(|(_, r)| r.clone())
    };
    assert_eq!(reason_of("big.py"), Some(SkipReason::TooLarge));
    assert_eq!(reason_of("unparsed.bin"), Some(SkipReason::NoParser));
    assert_eq!(reason_of("lib.rs"), Some(SkipReason::FilePattern));

    assert_eq!(meta.reads_of(&big), 0, "oversized file must not be read");
    assert_eq!(
        meta.reads_of(&unparsed),
        0,
        "no-parser file must not be read"
    );
    assert_eq!(
        meta.reads_of(&excluded),
        0,
        "file_patterns-excluded file must not be read"
    );
    assert_eq!(
        meta.reads_of(&accepted),
        1,
        "accepted file must be read exactly once"
    );
}

#[test]
fn test_traversal_stat_failure_is_recorded_as_error() {
    // If the size stat fails, the file is reported in `errors` (not silently dropped),
    // and every enumerated file lands in exactly one of files / skipped / errors.
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    let flaky = workspace.join("flaky.py");
    let accepted = workspace.join("ok.py");
    std::fs::write(&flaky, "def flaky(): pass\n").unwrap();
    std::fs::write(&accepted, "def ok(): pass\n").unwrap();

    let config = IndexConfig::default();
    let meta = TrackingMeta::default().with_failing_stat(flaky.clone());

    let result =
        gazetteer_core::traversal::traverse_workspace(workspace, &config, &meta, false, |_| true);

    assert!(
        result
            .errors
            .iter()
            .any(|(p, msg)| p.file_name().unwrap() == "flaky.py"
                && msg.contains("simulated stat failure")),
        "stat failure must be recorded in errors, got: {:?}",
        result.errors
    );
    assert!(
        !file_names_in(&result.files).contains(&"flaky.py"),
        "stat-failed file must not reach files"
    );
    assert!(
        !result
            .skipped
            .iter()
            .any(|(p, _)| p.file_name().unwrap() == "flaky.py"),
        "stat-failed file must not be reported as skipped"
    );
    assert_eq!(
        file_names_in(&result.files),
        vec!["ok.py"],
        "unaffected file must still be accepted"
    );
    assert_eq!(
        result.files.len() + result.skipped.len() + result.errors.len(),
        2,
        "files + skipped + errors must account for every enumerated file"
    );
}

// ─── Single-walk map scope: index view and map view ───────────────

/// Parseable extensions for the map-scope tests: `.py` and `.md`. Anything else has no parser.
fn py_or_md(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|e| e.to_str()),
        Some("py") | Some("md")
    )
}

/// Parseable extensions for the read-count test: `.py` only.
fn py_only(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "py")
}

fn sorted_paths(paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut sorted = paths.to_vec();
    sorted.sort();
    sorted
}

fn sorted_skips(skipped: &[(PathBuf, SkipReason)]) -> Vec<(PathBuf, SkipReason)> {
    let mut sorted = skipped.to_vec();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    sorted
}

fn sorted_errors(errors: &[(PathBuf, String)]) -> Vec<(PathBuf, String)> {
    let mut sorted = errors.to_vec();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    sorted
}

/// The skip reason recorded for `name` in `skipped`, if any.
fn skip_reason_for(skipped: &[(PathBuf, SkipReason)], name: &str) -> Option<SkipReason> {
    skipped
        .iter()
        .find(|(p, _)| p.file_name().unwrap() == name)
        .map(|(_, r)| r.clone())
}

#[test]
fn test_map_scope_views_match_direct_traversals() {
    // One fixture that exercises every rejection path, plus accepted files, so the
    // combined single-walk result is checked against both direct traversals.
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    std::fs::write(workspace.join(".gitignore"), "ignored.py\n").unwrap();
    std::fs::write(workspace.join("ignored.py"), "def ignored(): pass\n").unwrap();
    std::fs::write(workspace.join("main.py"), "def main(): pass\n").unwrap();
    // Special lock file, readable: LockFile in the index view, kept in the map view.
    std::fs::write(workspace.join("package-lock.json"), "{}\n").unwrap();
    // Special lock file, unreadable: the lock-file check is name-only and runs before any
    // read, so the index view reports LockFile and records no error.
    std::fs::write(workspace.join("Cargo.lock"), "# lock\n").unwrap();
    // Special by the `.github/workflows/` rule and minified by name.
    let workflows = workspace.join(".github").join("workflows");
    std::fs::create_dir_all(&workflows).unwrap();
    std::fs::write(workflows.join("build.min.yml"), "x: 1\n").unwrap();
    // Special, single 501-character line: minified by long lines in the index view only.
    std::fs::write(workspace.join("README.md"), "x".repeat(501)).unwrap();
    // No parser in the index view; the map view accepts it, but file_patterns does not.
    std::fs::write(workspace.join("notes.txt"), "plain notes\n").unwrap();
    // Parseable and not matched by file_patterns: FilePattern in both views.
    std::fs::write(workspace.join("notes.md"), "# notes\n").unwrap();
    // Non-UTF-8 content with a parseable extension: Binary in both views.
    std::fs::write(workspace.join("data.py"), [0xffu8, 0xfe, 0x00, 0x81]).unwrap();
    // Stat reports a size over the limit: TooLarge in both views.
    std::fs::write(workspace.join("big.py"), "def big(): pass\n").unwrap();
    // Inside a submodule: Submodule in both views.
    let submodule = workspace.join("vendor");
    std::fs::create_dir_all(&submodule).unwrap();
    std::fs::write(submodule.join(".git"), "gitdir: ../.git/modules/vendor\n").unwrap();
    std::fs::write(submodule.join("dep.py"), "def dep(): pass\n").unwrap();

    let config = IndexConfig {
        file_patterns: vec![
            "**/*.py".to_string(),
            "**/README.md".to_string(),
            "**/Cargo.lock".to_string(),
            "**/package-lock.json".to_string(),
            "**/build.min.yml".to_string(),
        ],
        ..Default::default()
    };
    let meta = TrackingMeta::default()
        .with_size(workspace.join("big.py"), 100_000_000)
        .with_permission_denied_read(workspace.join("Cargo.lock"));

    let scoped = gazetteer_core::traversal::traverse_workspace_with_map_scope(
        workspace, &config, &meta, py_or_md,
    );
    let direct_index =
        gazetteer_core::traversal::traverse_workspace(workspace, &config, &meta, false, py_or_md);
    let direct_map =
        gazetteer_core::traversal::traverse_workspace(workspace, &config, &meta, true, |_| true);

    assert_eq!(
        sorted_paths(&scoped.index.files),
        sorted_paths(&direct_index.files),
        "index view files must match a direct traverse_workspace(exempt=false)"
    );
    assert_eq!(
        sorted_skips(&scoped.index.skipped),
        sorted_skips(&direct_index.skipped),
        "index view skipped must match a direct traverse_workspace(exempt=false)"
    );
    assert_eq!(
        sorted_errors(&scoped.index.errors),
        sorted_errors(&direct_index.errors),
        "index view errors must match a direct traverse_workspace(exempt=false)"
    );
    assert_eq!(
        sorted_paths(&scoped.map_files),
        sorted_paths(&direct_map.files),
        "map view files must match a direct traverse_workspace(exempt=true, accept-all)"
    );

    // Coverage: the fixture really hits each rejection path, so the equivalence above is
    // not vacuous.
    let skipped = &scoped.index.skipped;
    assert_eq!(
        skip_reason_for(skipped, "ignored.py"),
        Some(SkipReason::Gitignore)
    );
    assert_eq!(
        skip_reason_for(skipped, "package-lock.json"),
        Some(SkipReason::LockFile)
    );
    assert_eq!(
        skip_reason_for(skipped, "Cargo.lock"),
        Some(SkipReason::LockFile)
    );
    assert_eq!(
        skip_reason_for(skipped, "build.min.yml"),
        Some(SkipReason::Minified)
    );
    assert_eq!(
        skip_reason_for(skipped, "README.md"),
        Some(SkipReason::Minified)
    );
    assert_eq!(
        skip_reason_for(skipped, "notes.txt"),
        Some(SkipReason::NoParser)
    );
    assert_eq!(
        skip_reason_for(skipped, "notes.md"),
        Some(SkipReason::FilePattern)
    );
    assert_eq!(
        skip_reason_for(skipped, "data.py"),
        Some(SkipReason::Binary)
    );
    assert_eq!(
        skip_reason_for(skipped, "big.py"),
        Some(SkipReason::TooLarge)
    );
    assert_eq!(
        skip_reason_for(skipped, "dep.py"),
        Some(SkipReason::Submodule)
    );
    assert!(
        scoped.index.errors.is_empty(),
        "an unreadable special lock file must not surface as an index error, got: {:?}",
        scoped.index.errors
    );

    // The map view keeps the special files the index view rejected, and nothing else.
    let map_names = file_names_in(&scoped.map_files);
    for name in ["main.py", "package-lock.json", "build.min.yml", "README.md"] {
        assert!(
            map_names.contains(&name),
            "{name} must be in map_files, got: {map_names:?}"
        );
    }
    for name in [
        "Cargo.lock",
        "ignored.py",
        "notes.txt",
        "notes.md",
        "data.py",
        "big.py",
        "dep.py",
    ] {
        assert!(
            !map_names.contains(&name),
            "{name} must not be in map_files, got: {map_names:?}"
        );
    }
}

#[test]
fn test_map_scope_reads_and_stats_each_file_at_most_once() {
    // A file classified by both views is stat'd and read once; the second view reuses the
    // result. README.md and notes.txt have no parser in the index view, so only the map view
    // reads them.
    let tmp = TempDir::new().unwrap();
    let workspace = tmp.path();

    let main = workspace.join("main.py");
    let readme = workspace.join("README.md");
    let notes = workspace.join("notes.txt");
    std::fs::write(&main, "def main(): pass\n").unwrap();
    std::fs::write(&readme, "# readme\n").unwrap();
    std::fs::write(&notes, "plain notes\n").unwrap();

    let config = IndexConfig::default();
    let meta = TrackingMeta::default();

    let scoped = gazetteer_core::traversal::traverse_workspace_with_map_scope(
        workspace, &config, &meta, py_only,
    );

    assert!(
        scoped.index.files.contains(&main),
        "main.py must be accepted by the index view"
    );
    assert!(
        scoped.map_files.contains(&main),
        "main.py must be in map_files"
    );
    assert!(
        scoped.map_files.contains(&readme),
        "README.md must be in map_files"
    );
    assert!(
        scoped.map_files.contains(&notes),
        "notes.txt must be in map_files"
    );

    for path in [&main, &readme, &notes] {
        assert_eq!(
            meta.stats_of(path),
            1,
            "{} must be stat'd exactly once across both views",
            path.display()
        );
        assert_eq!(
            meta.reads_of(path),
            1,
            "{} must be read exactly once across both views",
            path.display()
        );
    }
}
