# gazetteer-core

Core indexing, PageRank ranking, and token-budgeted map-generation pipeline for [Gazetteer](https://github.com/future-cyborg/gazetteer).

This is the library behind the `gazetteer` CLI. It handles file traversal, tree-sitter parsing, the dependency graph, PageRank symbol ranking, SQLite caching, and map rendering.

**Status:** internal library split out of `gazetteer-cli`. It has no semver stability guarantees while the crate is pre-1.0; breaking changes bump the minor version. If you want to use Gazetteer as a tool rather than as a library, install `gazetteer-cli` instead.

For the project overview, CLI usage, configuration, and supported languages, see the [main repository README](https://github.com/future-cyborg/gazetteer#readme).

## License

Dual-licensed under [MIT](https://github.com/future-cyborg/gazetteer/blob/main/LICENSE-MIT) or [Apache-2.0](https://github.com/future-cyborg/gazetteer/blob/main/LICENSE-APACHE), at your option.
