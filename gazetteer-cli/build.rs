//! Build script: composes the `--version` string as `<semver> (<short-sha>[-dirty])`.
//!
//! Falls back to the plain crate version when the workspace is not a git
//! checkout (e.g. a published crate or source tarball). Never fails the build.

use std::path::Path;
use std::process::Command;

fn main() {
    let pkg_version = std::env::var("CARGO_PKG_VERSION").expect("cargo sets CARGO_PKG_VERSION");
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR");
    let workspace_root = Path::new(&manifest_dir).join("..");

    let version = match git_short_sha(&workspace_root) {
        Some(sha) => {
            let suffix = if git_is_dirty(&workspace_root) {
                "-dirty"
            } else {
                ""
            };
            format!("{pkg_version} ({sha}{suffix})")
        }
        None => pkg_version,
    };

    emit_git_rerun_triggers(&workspace_root);
    println!("cargo:rustc-env=GAZETTEER_VERSION={version}");
}

/// Runs `git <args>` in `dir` and returns trimmed-end stdout, or `None` if git
/// cannot be spawned or exits non-zero.
fn git_stdout(dir: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout).ok()
}

/// Returns the short HEAD SHA, or `None` if the workspace is not a git checkout
/// or git is unavailable. Requires `<root>/.git` to exist so that a source tree
/// nested inside some unrelated parent repository does not pick up that repo's SHA.
fn git_short_sha(workspace_root: &Path) -> Option<String> {
    if !workspace_root.join(".git").exists() {
        return None;
    }
    let sha = git_stdout(workspace_root, &["rev-parse", "--short", "HEAD"])?;
    let sha = sha.trim();
    (!sha.is_empty()).then(|| sha.to_string())
}

/// Any staged, unstaged, or untracked change counts as dirty. If `git status`
/// itself fails, treat the worktree as clean.
fn git_is_dirty(workspace_root: &Path) -> bool {
    git_stdout(workspace_root, &["status", "--porcelain"]).is_some_and(|out| !out.is_empty())
}

/// Registers the inputs that can change the version string, so Cargo reruns this script:
/// - `.git/HEAD`, `.git/index`, `packed-refs`, and the branch ref HEAD points to
///   (a new commit moves `refs/heads/<branch>`, not `.git/HEAD`).
/// - Every tracked file: a content edit changes `git status` without touching the index,
///   and reverting it (`git checkout -- <file>`) bumps the mtime again.
///
/// Git-state paths are registered only if they exist, since a missing path forces a rerun
/// on every build. Tracked paths are registered even if deleted, because a deleted tracked
/// file is a dirty change.
fn emit_git_rerun_triggers(workspace_root: &Path) {
    let git_dir = workspace_root.join(".git");
    let mut git_paths = vec![
        git_dir.join("HEAD"),
        git_dir.join("index"),
        git_dir.join("packed-refs"),
    ];
    if let Ok(head) = std::fs::read_to_string(git_dir.join("HEAD"))
        && let Some(reference) = head.strip_prefix("ref: ")
    {
        git_paths.push(git_dir.join(reference.trim()));
    }
    for path in git_paths.iter().filter(|p| p.exists()) {
        println!("cargo:rerun-if-changed={}", path.display());
    }

    if !git_dir.exists() {
        return;
    }
    if let Some(listing) = git_stdout(workspace_root, &["ls-files", "-z"]) {
        for name in listing.split('\0').filter(|name| !name.is_empty()) {
            println!(
                "cargo:rerun-if-changed={}",
                workspace_root.join(name).display()
            );
        }
    }
}
