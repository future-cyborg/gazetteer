# Gazetteer

[![crates.io](https://img.shields.io/crates/v/gazetteer-cli.svg)](https://crates.io/crates/gazetteer-cli)
[![license](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)

Gazetteer is a language-agnostic codebase mapping tool for AI coding agents. It parses source files with tree-sitter, ranks symbols by importance with a PageRank-style dependency graph, and renders a token-budgeted map of the parts of a codebase that matter most for the task at hand — instead of an agent burning its context window reading files to find its bearings.

The interface is a single CLI binary, `gazetteer`, that reads a JSON request on stdin and writes a JSON response on stdout.

## For coding agents

If you're an AI agent (or configuring one), read **[`skills/gazetteer/SKILL.md`](skills/gazetteer/SKILL.md)** — it documents the full protocol, all commands, request/response shapes, error codes, and worked examples in agent-usable form. This README is written for the human installing and configuring the tool; it deliberately doesn't enumerate CLI operations.

For the authoritative, always-current machine-readable schema straight from the binary (useful if the installed version is newer than the skill file), run:

```sh
gazetteer schema
```

## Install

```sh
cargo install gazetteer-cli
```

Requires a C compiler toolchain (`cc`/`gcc`/`clang` + `make`) — tree-sitter grammars and the bundled SQLite (via `rusqlite`'s `bundled` feature) are compiled from source. MSRV is Rust 1.89 (edition 2024).

## Supported languages

Tree-sitter grammars are included for: C, C#, C++, Dart, Elixir, Go, Java, JavaScript/TypeScript/TSX, Lua, Nix, OCaml, PHP, Python, R, Ruby, Rust, Scala, Solidity, Swift.

Each language is gated behind a Cargo feature, all enabled by default. To build a smaller binary with only the languages you need, pass `--no-default-features` plus the exact feature name(s) for your languages:

```sh
cargo install gazetteer-cli --no-default-features --features lang-rust,lang-python
```

| Language | Feature flag |
|---|---|
| C | `lang-c` |
| C# | `lang-csharp` |
| C++ | `lang-cpp` |
| Dart | `lang-dart` |
| Elixir | `lang-elixir` |
| Go | `lang-go` |
| Java | `lang-java` |
| JavaScript | `lang-js` |
| Lua | `lang-lua` |
| Nix | `lang-nix` |
| OCaml | `lang-ocaml` |
| PHP | `lang-php` |
| Python | `lang-python` |
| R | `lang-r` |
| Ruby | `lang-ruby` |
| Rust | `lang-rust` |
| Scala | `lang-scala` |
| Solidity | `lang-solidity` |
| Swift | `lang-swift` |
| TypeScript / TSX | `lang-ts` |

(This table mirrors `gazetteer-cli/Cargo.toml`'s `[features]` table directly — if in doubt, that file is the source of truth.)

A file is only indexed if its extension belongs to one of the languages in the table above *and* that language's feature is enabled in the build you're running (e.g. `.rs` needs `lang-rust`, `.py` needs `lang-python`). Any other extension — unsupported entirely, or disabled via `--no-default-features` — is skipped during traversal, not parsed by anything, by default. A lightweight regex-based fallback parser (keyword matching for common definition forms) exists but only runs automatically when (a) a tree-sitter parse of a *recognized* extension fails, or (b) a workspace `language_overrides` entry explicitly maps an unrecognized extension to an unregistered language name. A parse that times out is skipped, not retried with the fallback.

## Configuration

Gazetteer reads two optional config layers, both JSON:

- **Global**: `$GAZETTEER_CONFIG` if set, otherwise your OS config directory (`~/.config/gazetteer/config.json` on Linux, `~/Library/Application Support/gazetteer/config.json` on macOS).
- **Workspace**: `.gazetteer.config.json` at the repository root. Supports `exclude_patterns` (workspace-local, additive to the global list) and `language_overrides` (map a file extension to a language name — including an unregistered name, to force the regex fallback for that extension).

| Global config field | Default | Meaning |
|---|---|---|
| `cache_directory` | `.gazetteer.db` | SQLite cache file path, relative to the workspace root. |
| `default_token_budget` | `1024` | Token budget used when a request omits `constraints.max_tokens`. |
| `default_refresh_mode` | `"auto"` | `refresh` mode used when a request omits `options.refresh`. |
| `parser_timeout_seconds` | `30` | Per-file tree-sitter parse timeout. |
| `max_file_size_bytes` | `10485760` (10 MB) | Files larger than this are skipped during traversal. |
| `multiplier_when_no_active_files` | `8` | Token budget multiplier applied when `context.active_files` is empty. |
| `index_submodules` | `false` | Whether to index git submodules. |
| `exclude_patterns` | `**/node_modules/**`, `**/dist/**`, `**/.git/**`, `**/vendor/**`, plus common lock files (`package-lock.json`, `yarn.lock`, `Cargo.lock`, `poetry.lock`, `Gemfile.lock`, `composer.lock`) | Glob patterns excluded from traversal; workspace and request-level excludes add to this list. |

A `.gazetteerignore` file (same syntax as `.gitignore`) excludes paths from indexing on top of `.gitignore` itself.

Run `gazetteer schema` for the authoritative, version-accurate field list straight from the installed binary.

## Cache

Gazetteer caches parsed symbols, the dependency graph, and rankings in a single SQLite file in WAL mode: `.gazetteer.db` plus `.gazetteer.db-wal`/`.gazetteer.db-shm`, written to the workspace root by default (configurable via `cache_directory` in the global config). **Add `.gazetteer.db*` to your project's `.gitignore`** — these are derived artifacts, not something to commit.

## Design and scope

- CLI-only, JSON-over-stdio. Agents invoke the binary directly or wrap it (e.g. behind an MCP server); there's no HTTP transport and none is planned.
- One SQLite cache file per workspace; indexing is sequential (no parallel file processing).
- Token counts are estimated at 4 characters ≈ 1 token — a fast approximation, not an exact tokenizer.

## Project structure

```
gazetteer/
├── gazetteer-core/   # pipeline logic: traversal, parsing, graph, ranking, map generation
├── gazetteer-cli/    # thin CLI transport: stdin → core → stdout
└── skills/gazetteer/ # SKILL.md for coding agents
```

## License

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
