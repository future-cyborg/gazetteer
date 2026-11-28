# AGENTS.md — Gazetteer Developer Guide

See `README.md` for a project overview, crate structure, and CLI usage.

This file is guidance for agents making changes to this codebase: settled architecture decisions, dos/don'ts, cache invalidation semantics, testing conventions, and local toolchain setup.

---

## Architecture Decisions (Do Not Revisit)

These are settled. Work within them; do not propose alternatives.

- **Language:** Rust stable, Cargo workspace.
- **Parsing:** tree-sitter via `tree-sitter-<language>` crates. Use the `.scm` query files bundled with each crate — **do not write custom query files**.
- **Language eligibility:** a language can only get a tree-sitter parser if its official `tree-sitter-<language>` grammar crate ships a `tags.scm`/`TAGS_QUERY`. Languages without one (currently bash and erlang) are not indexed by default: their extensions are unregistered and silently excluded by the traversal filter (no special-casing). The regex fallback parser (`gazetteer-core/src/parser/regex_fallback.rs`) is used only (a) as an automatic retry when a real tree-sitter parse fails, and (b) for user-configured `language_overrides` pointing at an unregistered language name. This bounds the realistic total of tree-sitter languages to roughly 15–20.
- **Graph data structures:** `Vec<GraphEdge>` + `HashMap` for the dependency graph. PageRank is implemented from scratch (iterative algorithm).
- **Cache:** SQLite via `rusqlite`, four tables: `symbols`, `graph`, `rankings`, `maps`.
- **Token counting:** 4 chars = 1 token approximation.
- **Indexing:** Sequential file processing only. No parallel indexing.
- **Logging:** Structured JSON via `tracing` + `tracing-subscriber`. Default level `WARN` for CLI.
- **File traversal:** `ignore` crate for `.gitignore` and `exclude_patterns`. `.gazetteerignore` uses the same syntax.

---

## Key Dos and Don'ts

**Do:**
- Check [crates.io](https://crates.io) for the latest stable version of a crate before adding or bumping a dependency in `Cargo.toml`.
- Apply edge weight multipliers at **ranking time**, not during graph construction. The graph is context-independent and cached separately.
- Store only raw structural data in the graph cache (edges with `reference_count`). Weights are computed from `reference_count` at ranking time.
- Use the 4-layer fingerprint chain for cache invalidation: file mtimes → symbols → graph edges → rankings → map. Each layer is only invalidated when its direct input changes.
- Prepend special files to the ranked symbol list **before** binary search.
- Emit all errors as JSON on stdout (not stderr). Logs go to stderr.
- If `git status` ever turns up `.gazetteer.db`, `.gazetteer.db-wal`, or `.gazetteer.db-shm` as untracked (no need to check proactively — just notice if they show up), add them to `.gitignore`. They're SQLite cache files, not source.

**Don't:**
- Write custom `.scm` tree-sitter query files. Use the ones bundled with each `tree-sitter-<language>` crate.
- Invalidate the graph cache on definition-only changes (e.g. editing a function body without adding/removing references). Only reference changes invalidate the graph.
- Parallelize file indexing. The symbol cache makes warm runs fast enough; parallelism adds complexity for no meaningful benefit.
- Mix log output into stdout. Stdout is exclusively for JSON responses.
- Implement HTTP transport. It is explicitly out of scope.

---

## Testing Conventions

- Write tests before implementing a change; derive them from expected behavior, not from the implementation itself.
- Use real source fixtures (`gazetteer-core/tests/fixtures/`) rather than mocks.
- SQLite cache tests use an in-memory database (`:memory:`).
- The parser is injectable so tests can assert cache hits by verifying the parser was not called.
- File metadata (size checks) is injectable so large-file tests don't require actual large files.

---

## Cache Invalidation Quick Reference

```
file mtime changes     → invalidate symbols cache for that file
symbol references change (any file) → invalidate graph cache
graph structure changes OR context changes (active/mentioned files/identifiers) → invalidate rankings cache
rankings change OR any map input changes → overwrite map cache entry (single entry per workspace)
CACHE_VERSION bumps    → invalidate all caches
```

The map cache uses "last result" semantics: one entry per workspace, overwritten on each regeneration.

---

## Rust Toolchain

Requires Rust stable, edition 2024 (rust-version 1.85 — see `Cargo.toml`'s `[workspace.package]`). A C compiler (gcc/clang) and libc headers are required for build scripts (bundled SQLite via `rusqlite`, tree-sitter grammar compilation).

If `cargo` is not on your PATH, install Rust via https://rustup.rs.

See `CONTRIBUTING.md` for the full build/test/lint workflow.
