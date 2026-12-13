---
name: gazetteer
description: Use at the start of a coding task in a repo you haven't explored yet (e.g. "fix bug X", "add feature Y", "how does Z work"), before grepping or reading files, to find which files and symbols are relevant to the task. Returns a ranked, token-budgeted map of the relevant files/symbols, and answers "where is symbol S defined/referenced" lookups. Use it instead of a chain of exploratory grep/glob/read calls, and again when moving into an unfamiliar part of the codebase. Skip it when you already know which file to edit or need a literal text search. Requires the `gazetteer` CLI on PATH (JSON-over-stdio).
---

# Gazetteer

CLI that parses a codebase with tree-sitter, ranks files/symbols with a PageRank-style dependency graph, and returns a token-budgeted map — or answers targeted "where is X defined/referenced" queries more cheaply than a full map. It surfaces structure — which files/symbols exist, where they live, and how they rank — not semantics: it will not explain *why* code behaves a given way. Treat its output as a pointer to where to look, then read the actual file(s) for reasoning and behavior.

## Protocol

Every command: **JSON request on stdin → JSON response on stdout.** No CLI flags carry request data (only `--log-level`, global).

```sh
echo '<json request>' | gazetteer <command>
```

- Success: exit `0`, one JSON line on stdout.
- Application error — including empty or malformed JSON on stdin: exit `1`, JSON on stdout shaped `{"error":{"code":"...","message":"..."}}`.
- Usage error (stdin is a TTY — nothing piped at all): exit `2`, human message on stderr, nothing on stdout.
- Logs are structured JSON on **stderr** only. Expect some WARN noise there on first run (see Gotchas) — never parse stderr for results.

The request/response shapes documented below are accurate as of this writing. If a request still gets `INVALID_REQUEST` after matching them — e.g. the installed binary is a different version — run `gazetteer schema` to check the live, version-accurate JSON Schema for every request/response type plus the error code list, generated directly from the installed binary. It's large (~20KB / ~5k tokens); don't dump the whole thing — scope it with jq to whichever command just failed: `jq '.commands.<command>.stdin_schema'` (top-level commands are keyed by name — `generate`, `index`, `query` — but the cache subcommands use a space in the key and need quoting: `jq '.commands."cache status".stdin_schema'`).

## Workflow

1. Confirm `gazetteer` is on PATH before relying on it (`command -v gazetteer`).
2. Run `cache clear` with `scope: "stale"` once, before your first `generate`/`query` in a session. It's cheap (just a filesystem existence check per cached file) and fixes two things at once: `query` reads the cache raw with no self-correction, so a file deleted or renamed — by you, an earlier session, or another agent — keeps showing up in `query` results indefinitely until the stale row is cleared; and `generate` re-scans the filesystem every call so it won't show deleted files in its map regardless, but it pays a slower full rebuild on the first call until the stale rows are gone. Doing this first avoids paying that rebuild cost on your first `generate`.
3. Orient: `generate` with workspace-relative `context.active_files` / `mentioned_identifiers` and an explicit `constraints.max_tokens` (don't rely on the default budget — see Gotchas), piped through `jq -r .map`.
4. Follow up on a specific symbol with `query`, always setting `query.kind: "definition"` (and `file_pattern` if you can narrow it) — unfiltered queries return everything in the cache (see Gotchas).
5. Don't call `generate` on every turn. It's an orientation/refresh step — reuse its output and prefer `query` for incremental lookups.
6. Both `generate` and `query` stop at structure (signatures, doc comments, rank, line numbers) — once they've pointed you at the right file(s)/symbol(s), read the actual source to understand behavior before editing it.

## Commands — when to use them

| Command | Use it when |
|---|---|
| `gazetteer generate` | Starting work in an unfamiliar repo/area, or you need a refreshed ranked overview. Pass `context.active_files` (workspace-relative paths you're about to touch) and `context.mentioned_files`/`mentioned_identifiers` to bias ranking toward relevant code. Auto-indexes as needed — no need to call `index` first. |
| `gazetteer index` | Prewarm the cache before a batch of `generate`/`query` calls (e.g. right after cloning), or force a full re-scan with `options.force_reindex: true`. |
| `gazetteer query` | You already know a symbol name (or substring) and just want its location(s) — cheaper than a full map, but only if you filter it (see Gotchas). Reads the cache only; it never indexes, so run `generate`/`index` first on a cold cache. Run `cache clear scope: "stale"` once before your first `query` in a session — it never notices deleted/renamed files on its own. |
| `gazetteer cache status` | Check cache size and entry counts. It reports counts/timestamps, not staleness — it won't tell you whether results are out of date. |
| `gazetteer cache clear` | `scope: "stale"` after deleting/renaming files — drops cache entries whose file no longer exists on disk. `scope: "all"` for a full rebuild. `scope: "file"` for one file. |
| `gazetteer schema` | After an `INVALID_REQUEST`, to check exact field names/types. Scope the output with jq rather than reading it whole. |

## Request / response shapes

All `workspace_path` fields are **absolute paths**.

### `generate`

Request (`GenerateMapRequest`):

```jsonc
{
  "workspace_path": "/abs/path/to/repo",       // required
  "context": {                                  // optional, default empty
    "active_files": ["src/main.rs"],            // workspace-relative; files you're about to edit — narrows/boosts ranking
    "mentioned_files": [],                       // workspace-relative; files named in the user's request
    "mentioned_identifiers": ["parse_request"]   // exact symbol names named in the user's request (not a substring match)
  },
  "exclude_patterns": [],                        // optional, extends global/workspace excludes — applies to this request's
                                                  // view of the cache too, even for files cached before the exclude was added
  "constraints": { "max_tokens": 2048 },         // optional; omit to use the configured default (1024) — see Gotchas re: budget multiplier
  "options": {
    "refresh": "auto",                           // "auto" | "always" | "files" — leave on "auto" (see Gotchas)
    "output_format": "tree",                     // "tree" | "json" | "markdown" (default "tree")
    "line_truncation": 100                       // max line length before truncation (default 100)
  }
}
```

Response (`GenerateMapResponse`), shape:

```jsonc
{
  "map": "<rendered text, format per output_format>",
  "metadata": {
    "tokens_used": 1987,
    "files_included": 14,
    "symbols_included": 92,
    "generation_time_ms": 38,
    "cache_hit_rate": 0.93
  },
  "included_files": [
    { "path": "src/main.rs", "rank": 0.041,
      "symbols": [ { "name": "main", "line": 12, "kind": "definition" } ] }
  ]
}
```

Extract the map without wasting tokens re-reading the JSON-escaped string:

```sh
gazetteer generate <<'EOF' | jq -r .map
{"workspace_path": "/abs/path/to/repo", "context": {"active_files": ["src/main.rs"], "mentioned_files": [], "mentioned_identifiers": ["parse_request"]}, "constraints": {"max_tokens": 1024}}
EOF
```

`jq '.included_files[].path'` on the same output gives a compact file list without the rendered map.

### `index`

Request (`IndexRepositoryRequest`):

```jsonc
{
  "workspace_path": "/abs/path/to/repo",
  "options": {
    "force_reindex": false,        // default false
    "file_patterns": [],            // only index files matching these globs
    "exclude_patterns": []
  }
}
```

Response (`IndexRepositoryResponse`):

```jsonc
{
  "status": "completed",
  "statistics": {
    "files_scanned": 122, "files_indexed": 120, "files_cached": 112, "files_skipped": 2,
    "total_symbols": 940, "duration_ms": 210,
    "errors": [ { "file": "src/generated/big.rs", "error": "PARSE_TIMEOUT" } ]
  }
}
```

`files_scanned` equals `files_indexed + files_skipped`. `files_indexed` includes cache hits, so `files_cached` is a subset of it (`files_indexed >= files_cached`). `files_skipped` counts every file that was reached and rejected: too large, binary (non-UTF-8), minified, lock file, inside a submodule, no parser for its extension (`NoParser` — unrecognized extensions are counted here), outside `file_patterns`, unreadable, unparseable or timed out — plus traversal IO `errors`. Files excluded by `.gitignore`, `.gazetteerignore`, `exclude_patterns`, or gazetteer's own cache files are out of scope and counted in neither.

`duration_ms` times only the indexing pass. `generate`'s `generation_time_ms` covers the whole request, including that same pass plus ranking and rendering, so it's always larger. Don't compare the two to judge which command is "faster".

### `query`

Request (`QuerySymbolsRequest`) — `query` fields are all optional, but filter it or you'll get the whole cache back:

```jsonc
{
  "workspace_path": "/abs/path/to/repo",
  "query": {
    "symbol_name": "parse_request",   // case-sensitive substring match
    "kind": "definition",             // "definition" | "reference" — set this for "where is X defined" lookups
    "file_pattern": "src/**/*.rs"     // glob
  }
}
```

Response (`QuerySymbolsResponse`):

```jsonc
{ "results": [ { "file": "src/main.rs", "line": 12, "name": "parse_request", "kind": "definition", "context": "fn parse_request(...) {\n...up to 5 lines" } ] }
```

`context` is up to 5 lines starting at the symbol's line, not a single line. On a cold or stale cache this returns `{"results": []}` rather than erroring — see Gotchas.

### `cache status`

Request: `{ "workspace_path": "/abs/path/to/repo" }`

Response (`GetCacheStatusResponse`) — entry counts and timestamps per cache table, plus `cache_path`, `size_bytes`, and schema `version` (currently `3`). Counts only; it doesn't tell you whether results are stale.

### `cache clear`

Request (`ClearCacheRequest`):

```jsonc
{ "workspace_path": "/abs/path/to/repo", "scope": "file", "file_path": "src/main.rs" }
```

- `scope`: `"all"` | `"stale"` | `"file"`. `"stale"` means cache entries for files that no longer exist on disk — not a time-based notion of "old".
- `file_path` is **required when `scope` is `"file"`**; omitting it is `INVALID_REQUEST`.

Response: `{ "status": "ok", "scope": "file" }`

## Error codes

| Code | Meaning |
|---|---|
| `INVALID_WORKSPACE` | `workspace_path` doesn't exist or isn't a directory. |
| `TOKEN_BUDGET_TOO_SMALL` | `constraints.max_tokens` is below the minimum (100). |
| `CACHE_CORRUPT` | Cached symbol data couldn't be read (rare — a corrupt DB usually falls back to an in-memory cache silently instead). |
| `INVALID_REQUEST` | Malformed/non-UTF-8 JSON on stdin, or a missing required field (e.g. `file_path` for `scope: "file"`). |
| `IO_ERROR` | Failed to read stdin or access the cache database. |
| `PARSE_TIMEOUT` | A file's tree-sitter parse exceeded `parse_timeout_ms`. The file is skipped, recorded per-file in `index`'s `statistics.errors` — never retried with the regex fallback, never a top-level error. |

## Config files gazetteer reads (you usually don't need to touch these)

- `.gazetteerignore` at the workspace root — same syntax as `.gitignore`, additive to it.
- Cache: `.gazetteer.db` plus `.gazetteer.db-wal`/`.gazetteer.db-shm` (SQLite WAL mode) in the workspace root by default. Make sure `.gazetteer.db*` is gitignored.
- Global config and `language_overrides` are documented in the project README — you generally don't need them to use the CLI.

## Gotchas

- **Default budget is bigger than it looks.** If `context.active_files` is empty, the effective token budget is multiplied (×8 by default) since there's no file-proximity signal — a bare `generate` with the stock default produces roughly an 8k-token map. Set `constraints.max_tokens` explicitly when you don't have active files.
- `context.active_files`/`mentioned_files` must be **workspace-relative** paths. Absolute paths are silently ignored for the ranking boost (no error) but still disable the budget multiplier above — you'll quietly get a small, generic map.
- Unsupported/unrecognized file extensions are rejected by the traversal filter (counted in `files_skipped` as `NoParser`) and never reach a parser. The regex fallback only ever runs automatically when (a) a tree-sitter parse of a *recognized* extension fails, or (b) a workspace `language_overrides` entry explicitly maps an extension to an unregistered language name. A parse that times out (`PARSE_TIMEOUT`) is skipped, not retried with the fallback.
- First run in a workspace writes `.gazetteer.db`, `.gazetteer.db-wal`, `.gazetteer.db-shm` into the repo root. Gazetteer excludes them from indexing and stats automatically (via `exclude_patterns`), but keep `.gazetteer.db*` gitignored so they don't show up as untracked files.
- Latency scales with file count: a cold index is roughly ~1s per 60 files (sequential parsing, 30s-per-file timeout cap); warm cache calls are tens of milliseconds. On a large repo, run `index` once up front with a generous tool timeout rather than waiting inside `generate`. Avoid concurrent `gazetteer` calls against the same workspace — they contend for the same SQLite file and don't speed anything up.
- Before the first `generate`/`index` call in a workspace, a cheap `cache status` tells you if the symbol table is empty (first-ever run) or small relative to the repo — if so, mention to the user that indexing may take a bit before calling `index`/`generate`, so a longer-than-usual tool call doesn't read as the agent being stuck. Don't make this check a habit on every call — only when you have reason to think the cache is cold (first task in a workspace, or just after `cache clear scope: "all"`).
- "Special" files (README, LICENSE, package manifests, CI config, …) are included ahead of the ranked cutoff when present, but this isn't a completeness guarantee — they still consume budget, render as bare filenames (or with a handful of top symbols reserved, see below), and nested ones (e.g. `tests/fixtures/README.md`) count too.
- `context.active_files` carries a real inclusion guarantee, not just a ranking nudge: up to a handful of each active file's top-ranked symbols (4 by default, server-configured, not settable per-request) are reserved ahead of the token-budget cutoff, round-robin across multiple active files so one doesn't crowd out another. An active file with no indexed definitions still appears as a bare filename. Exact `mentioned_identifiers` matches get the same reservation treatment. This guarantee does **not** extend to `mentioned_files` — that's still ranking-only, so a mentioned file's symbols can still be fully squeezed out at a tight budget despite a strong aggregate file rank, the same way any non-active/non-special file can. If you need a specific file's symbols to reliably show up, pass it in `active_files`, not just `mentioned_files`.
- Don't call `generate` every turn — see Workflow.
- Excluding files (via `exclude_patterns`) or having a deleted-but-still-cached file in scope means the ranking graph is rebuilt from scratch for that request instead of reusing the cached graph — expect a slower `generate` until you `cache clear scope: "stale"` or drop the exclude.
