//! Canonical forward-slash path strings.
//!
//! Every path string that is used as a cache key, or compared against one,
//! must go through these helpers so that the same file produces the same string
//! on every host OS (no native `\` separators on Windows).

use std::path::Path;

/// Join `path`'s components with `/`.
///
/// Built from `Path::components()`, so redundant separators and `.` components
/// are dropped. Non-UTF-8 components are rendered lossily, one component at a time.
pub(crate) fn join_components(path: &Path) -> String {
    use std::path::Component;

    let mut out = String::new();
    for component in path.components() {
        match component {
            // Root (`/`) is already followed by a separator; don't double it.
            Component::RootDir => out.push('/'),
            Component::CurDir => {}
            other => {
                if !out.is_empty() && !out.ends_with('/') {
                    out.push('/');
                }
                out.push_str(&other.as_os_str().to_string_lossy());
            }
        }
    }
    out
}

/// Normalize a path string supplied by a client or config (for example a
/// `active_files` entry, or a `file_path` in a cache-clear request) to the same
/// form as cache keys.
///
/// Both `\` and `/` are treated as separators, so a Windows-style `src\foo.rs`
/// and a Unix-style `src/foo.rs` normalize identically on every host OS.
///
/// Known trade-off: on Unix a literal `\` in a file name is also treated as a
/// separator here, so such files will not match client-supplied paths.
pub(crate) fn normalize_path_str(raw: &str) -> String {
    join_components(Path::new(&raw.replace('\\', "/")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_join_components_uses_forward_slash() {
        let mut p = std::path::PathBuf::from("sub");
        p.push("dir");
        p.push("file.rs");
        assert_eq!(join_components(&p), "sub/dir/file.rs");
    }

    #[test]
    fn test_join_components_drops_redundant_and_current_dir_components() {
        assert_eq!(join_components(Path::new("sub//dir/")), "sub/dir");
        assert_eq!(join_components(Path::new("./sub/file.rs")), "sub/file.rs");
        assert_eq!(join_components(Path::new("/abs/file.rs")), "/abs/file.rs");
    }

    #[test]
    fn test_normalize_path_str_treats_backslash_as_separator() {
        assert_eq!(normalize_path_str(r"src\foo.rs"), "src/foo.rs");
        assert_eq!(normalize_path_str(r"a\b\c.py"), "a/b/c.py");
    }

    #[test]
    fn test_normalize_path_str_mixed_separators_match_forward_slash_form() {
        assert_eq!(normalize_path_str(r"src\sub/foo.rs"), "src/sub/foo.rs");
        assert_eq!(normalize_path_str("src/sub/foo.rs"), "src/sub/foo.rs");
    }

    #[test]
    fn test_normalize_path_str_leaves_plain_relative_paths_unchanged() {
        assert_eq!(normalize_path_str("utils.py"), "utils.py");
        assert_eq!(normalize_path_str(""), "");
    }

    #[test]
    fn test_normalize_path_str_windows_drive_prefix() {
        assert_eq!(normalize_path_str(r"C:\ws\src\foo.rs"), "C:/ws/src/foo.rs");
    }
}
