# Contributing to Gazetteer

Thanks for your interest in contributing! This guide covers setup, the checks every PR must pass, and the conventions the codebase follows.

## Setup

1. Clone the repository:

   ```sh
   git clone https://github.com/future-cyborg/gazetteer.git
   cd gazetteer
   ```

2. Install Rust stable via [rustup](https://rustup.rs). The workspace uses edition 2024 and has an MSRV of **Rust 1.85** (`rust-version` in `Cargo.toml`), so any stable toolchain at or above that version works.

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

## Security

Please do not report security vulnerabilities through public issues or PRs. See [SECURITY.md](SECURITY.md).
