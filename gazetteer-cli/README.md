# gazetteer-cli

Gazetteer is a language-agnostic codebase mapping tool for AI coding agents. It parses source files with tree-sitter, ranks symbols by importance with a PageRank-style dependency graph, and renders a token-budgeted map of the parts of a codebase that matter most for the task at hand.

The interface is a single binary, `gazetteer`, that reads a JSON request on stdin and writes a JSON response on stdout.

## Install

```sh
cargo install gazetteer-cli
```

Requires a C compiler toolchain (`cc`/`gcc`/`clang` + `make`): tree-sitter grammars and the bundled SQLite are compiled from source. MSRV is Rust 1.89 (edition 2024).

To build with only the languages you need:

```sh
cargo install gazetteer-cli --no-default-features --features lang-rust,lang-python
```

## For coding agents

The protocol, commands, request/response shapes, and error codes are documented in [`skills/gazetteer/SKILL.md`](https://github.com/future-cyborg/gazetteer/blob/main/skills/gazetteer/SKILL.md). For the schema of the installed binary, run:

```sh
gazetteer schema
```

## Documentation

Supported languages, feature flags, configuration (global and workspace), cache behaviour, and design notes are in the [main repository README](https://github.com/future-cyborg/gazetteer#readme).

## License

Dual-licensed under [MIT](https://github.com/future-cyborg/gazetteer/blob/main/LICENSE-MIT) or [Apache-2.0](https://github.com/future-cyborg/gazetteer/blob/main/LICENSE-APACHE), at your option.
