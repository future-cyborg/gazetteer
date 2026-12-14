# Contributing to Gazetteer

Thanks for your interest in contributing! This guide covers setup, the checks every PR must pass, and the conventions the codebase follows.

## Setup

1. Clone the repository:

   ```sh
   git clone https://github.com/future-cyborg/gazetteer.git
   cd gazetteer
   ```

2. Install Rust stable via [rustup](https://rustup.rs). The workspace uses edition 2024 and has an MSRV of **Rust 1.90** (`rust-version` in `Cargo.toml`), so any stable toolchain at or above that version works.

3. Install a C compiler and libc headers. Tree-sitter grammars and the bundled SQLite (via `rusqlite`'s `bundled` feature) are compiled from source during the build.
   - Debian/Ubuntu: `sudo apt-get install -y build-essential`
   - macOS: `xcode-select --install`
   - Fedora/RHEL: `sudo dnf groupinstall "Development Tools"`

## Before opening a PR

All four of these must pass locally:

```sh
cargo build --workspace
cargo test --workspace
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
```

## Conventions

### Read AGENTS.md first

For any non-trivial change, read [`AGENTS.md`](AGENTS.md) first. It records settled architecture decisions that PRs are expected to respect rather than re-litigate, including:

- tree-sitter parsing only, with no custom `.scm` query files
- no parallel file indexing (sequential processing only)
- no HTTP transport (the CLI is JSON-over-stdio)
- a four-table SQLite cache (`symbols`, `graph`, `rankings`, `maps`) with the cache invalidation rules described there
- edge weight multipliers applied at ranking time, not during graph construction

If you think one of these should change, please open an issue to discuss it before writing code.

### Test-first

- Write tests before the implementation, derived from the expected behavior rather than from the implementation itself.
- Use real source fixtures in `gazetteer-core/tests/fixtures/` rather than mocks.
- SQLite cache tests use an in-memory database (`:memory:`).
- The parser and file metadata (size checks) are injectable, so tests can assert cache hits (parser not called) and large-file behavior without creating large files.

### Adding a new language

A language can get a tree-sitter parser only if its official `tree-sitter-<language>` grammar crate ships a `tags.scm` / `TAGS_QUERY`. Use the query files bundled with that crate. Do not write custom `.scm` query files. Languages without such a query are not indexed by default.

## Pull requests

There is no mandated commit message format or PR template. Keep PRs focused, describe what changed and why, and make sure the checks above pass.

## Releasing

Version bumps use [`cargo-release`](https://github.com/crate-ci/cargo-release) (`cargo install cargo-release`), but only for its version-bump step — tagging, publishing, and pushing are disabled in `release.toml` and done manually afterward. This repo only allows PRs to land via rebase-merge (squash and merge-commit are disabled), so a release tag must point at a commit that's actually on `main` — it can never be the tip of an unmerged branch. `cargo-release`'s normal one-shot commit+tag+push pipeline would create the tag before the PR is ever merged, which is exactly backwards for this workflow.

1. On a feature branch: `cargo release <level|X.Y.Z> --execute`. This bumps `[workspace.package].version`, updates every internal dependent's version requirement to match (e.g. `gazetteer-cli`'s `gazetteer-core` dependency in `[workspace.dependencies]`) — the thing plain `cargo` has no built-in way to keep in sync — refreshes `Cargo.lock`, and commits as `chore: release X.Y.Z`.
2. Push the branch, open a PR, wait for CI, and merge it via rebase-merge.
3. Only now, tag the merged commit on `main` and push the tag:
   ```sh
   git fetch origin main
   git tag -a vX.Y.Z origin/main -m vX.Y.Z
   git push origin vX.Y.Z
   ```
4. The tag push triggers `.github/workflows/release.yml` (prebuilt binaries via cargo-dist) and `.github/workflows/publish-crates.yml` (crates.io).

## Security

Please do not report security vulnerabilities through public issues or PRs. See [SECURITY.md](SECURITY.md).
