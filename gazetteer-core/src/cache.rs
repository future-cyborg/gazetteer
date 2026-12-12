//! SQLite cache layer with a 4-layer pipeline.
//!
//! Each layer caches the output of one pipeline stage and is invalidated when
//! its upstream input changes, detected via SHA-256 fingerprints:
//!
//! 1. **Symbols** — per-file parsed symbols, invalidated when the file's mtime changes.
//! 2. **Graph** — workspace dependency graph, invalidated when reference-kind symbols change,
//!    or when the definitions that a reference resolves to change.
//! 3. **Rankings** — PageRank scores, invalidated when the graph or request context changes.
//! 4. **Maps** — generated output maps, invalidated when rankings or context change.
//!
//! The database is stored at `{workspace}/.gazetteer.db`. Use [`open_cache`] to open it,
//! or [`open_memory_cache`] for an in-memory instance in tests.
use crate::types::{CACHE_VERSION, CachedSymbols};
use rusqlite::{Connection, params};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};
use tracing::{debug, warn};

/// Returns true if the two context vectors match (order-independent).
fn context_matches(req: &[String], cached: &[String]) -> bool {
    let mut a = req.to_vec();
    a.sort();
    let mut b = cached.to_vec();
    b.sort();
    a == b
}

/// Deserialize and validate context fields from JSON strings.
/// Returns `Some((af, mf, mi))` if context matches, `None` otherwise.
fn deserialize_and_check_context(
    af_json: &str,
    mf_json: &str,
    mi_json: &str,
    active_files: &[String],
    mentioned_files: &[String],
    mentioned_identifiers: &[String],
) -> Option<(Vec<String>, Vec<String>, Vec<String>)> {
    let cached_af: Vec<String> = serde_json::from_str(af_json).unwrap_or_default();
    let cached_mf: Vec<String> = serde_json::from_str(mf_json).unwrap_or_default();
    let cached_mi: Vec<String> = serde_json::from_str(mi_json).unwrap_or_default();
    if !context_matches(active_files, &cached_af)
        || !context_matches(mentioned_files, &cached_mf)
        || !context_matches(mentioned_identifiers, &cached_mi)
    {
        return None;
    }
    Some((cached_af, cached_mf, cached_mi))
}

/// Serialize context fields to JSON strings.
fn serialize_context(
    active_files: &[String],
    mentioned_files: &[String],
    mentioned_identifiers: &[String],
) -> (String, String, String) {
    (
        serde_json::to_string(active_files).unwrap(),
        serde_json::to_string(mentioned_files).unwrap(),
        serde_json::to_string(mentioned_identifiers).unwrap(),
    )
}

/// Convert a rusqlite result into an Option, treating QueryReturnedNoRows as Ok(None).
fn optional_row<T>(result: rusqlite::Result<T>) -> rusqlite::Result<Option<T>> {
    match result {
        Ok(v) => Ok(Some(v)),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Deserialize JSON bytes, logging a warning and returning None on failure.
fn deserialize_or_warn<T: DeserializeOwned>(data: &[u8], label: &str, key: &str) -> Option<T> {
    match serde_json::from_slice(data) {
        Ok(v) => Some(v),
        Err(e) => {
            warn!(key = key, error = %e, "failed to deserialize {label}");
            None
        }
    }
}

/// Open (or create) the SQLite cache at `{workspace}/.gazetteer.db`.
pub fn open_cache(workspace_path: &Path) -> rusqlite::Result<Connection> {
    let db_path = workspace_path.join(".gazetteer.db");
    open_cache_at(&db_path)
}

/// Open (or create) a SQLite cache at the given path. Pass `:memory:` for in-memory.
pub fn open_cache_at(db_path: &Path) -> rusqlite::Result<Connection> {
    let conn = Connection::open(db_path)?;
    initialize_schema(&conn)?;
    Ok(conn)
}

/// Open an in-memory SQLite cache (for testing).
pub fn open_memory_cache() -> rusqlite::Result<Connection> {
    let conn = Connection::open_in_memory()?;
    initialize_schema(&conn)?;
    Ok(conn)
}

/// Create all tables and indexes if they don't exist.
/// Also validates the cache version. On mismatch (or no stored version), the data
/// tables are dropped and recreated so a version bump may change their columns.
fn initialize_schema(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch("PRAGMA journal_mode=WAL;")?;

    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS cache_meta (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );",
    )?;

    // Read the stored version before touching the data tables. Dropping (rather
    // than only clearing rows) is required when a version bump changes a table's
    // columns; otherwise an old-schema table would survive and break inserts.
    let stored_version: Option<u32> = conn
        .query_row(
            "SELECT value FROM cache_meta WHERE key = 'version'",
            [],
            |row| {
                let v: String = row.get(0)?;
                Ok(v.parse::<u32>().unwrap_or(0))
            },
        )
        .ok();
    let version_matches = stored_version == Some(CACHE_VERSION);

    if !version_matches {
        if let Some(v) = stored_version {
            warn!(
                stored = v,
                current = CACHE_VERSION,
                "cache version mismatch, clearing all caches"
            );
        }
        conn.execute_batch(
            "DROP TABLE IF EXISTS symbols;
             DROP TABLE IF EXISTS graph;
             DROP TABLE IF EXISTS rankings;
             DROP TABLE IF EXISTS maps;",
        )?;
    }

    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS symbols (
            file_path TEXT PRIMARY KEY,
            mtime INTEGER NOT NULL,
            parser_id TEXT NOT NULL,
            data BLOB NOT NULL,
            indexed_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS graph (
            workspace_path TEXT PRIMARY KEY,
            symbols_fingerprint TEXT NOT NULL,
            data BLOB NOT NULL,
            built_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS rankings (
            workspace_path TEXT PRIMARY KEY,
            graph_fingerprint TEXT NOT NULL,
            active_files TEXT NOT NULL,
            mentioned_files TEXT NOT NULL,
            mentioned_identifiers TEXT NOT NULL,
            data BLOB NOT NULL,
            ranked_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS maps (
            workspace_path TEXT PRIMARY KEY,
            ranking_fingerprint TEXT NOT NULL,
            active_files TEXT NOT NULL,
            mentioned_files TEXT NOT NULL,
            mentioned_identifiers TEXT NOT NULL,
            max_tokens INTEGER NOT NULL,
            output_format TEXT NOT NULL DEFAULT 'tree',
            line_truncation INTEGER NOT NULL DEFAULT 100,
            data BLOB NOT NULL,
            generated_at INTEGER NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_mtime ON symbols(mtime);
        CREATE INDEX IF NOT EXISTS idx_indexed_at ON symbols(indexed_at);
        CREATE INDEX IF NOT EXISTS idx_built_at ON graph(built_at);
        CREATE INDEX IF NOT EXISTS idx_ranked_at ON rankings(ranked_at);
        CREATE INDEX IF NOT EXISTS idx_generated_at ON maps(generated_at);
        ",
    )?;

    // Add new columns for existing databases (ignore if already present)
    let _ = conn.execute(
        "ALTER TABLE maps ADD COLUMN output_format TEXT NOT NULL DEFAULT 'tree'",
        [],
    );
    let _ = conn.execute(
        "ALTER TABLE maps ADD COLUMN line_truncation INTEGER NOT NULL DEFAULT 100",
        [],
    );

    if !version_matches {
        conn.execute(
            "INSERT OR REPLACE INTO cache_meta (key, value) VALUES ('version', ?1)",
            params![CACHE_VERSION.to_string()],
        )?;
    }

    Ok(())
}

/// Get the current Unix timestamp in seconds.
pub fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

// ─── Symbols cache ────────────────────────────────────────────────────────────

/// Look up cached symbols for a file.
///
/// Returns `None` if not cached, if the mtime changed, or if the cached entry was
/// produced by a different parser (`parser_id` mismatch).
pub fn get_cached_symbols(
    conn: &Connection,
    file_path: &str,
    current_mtime: i64,
    parser_id: &str,
) -> rusqlite::Result<Option<CachedSymbols>> {
    let result = conn.query_row(
        "SELECT mtime, parser_id, data, indexed_at FROM symbols WHERE file_path = ?1",
        params![file_path],
        |row| {
            let mtime: i64 = row.get(0)?;
            let stored_parser_id: String = row.get(1)?;
            let data: Vec<u8> = row.get(2)?;
            let indexed_at: i64 = row.get(3)?;
            Ok((mtime, stored_parser_id, data, indexed_at))
        },
    );

    let (mtime, stored_parser_id, data, indexed_at) = match optional_row(result)? {
        Some(r) => r,
        None => {
            debug!(file = file_path, "symbols cache miss: not found");
            return Ok(None);
        }
    };
    if mtime != current_mtime {
        debug!(file = file_path, "symbols cache miss: mtime changed");
        return Ok(None);
    }
    if stored_parser_id != parser_id {
        debug!(file = file_path, "symbols cache miss: parser changed");
        return Ok(None);
    }
    let symbols: Vec<crate::types::Symbol> =
        match deserialize_or_warn(&data, "cached symbols", file_path) {
            Some(s) => s,
            None => return Ok(None),
        };
    Ok(Some(CachedSymbols {
        mtime,
        indexed_at,
        symbols,
    }))
}

/// Store symbols for a file in the cache, tagged with the `parser_id` that produced them.
pub fn put_cached_symbols(
    conn: &Connection,
    file_path: &str,
    mtime: i64,
    parser_id: &str,
    symbols: &[crate::types::Symbol],
) -> rusqlite::Result<()> {
    let data = serde_json::to_vec(symbols).expect("symbols serialization failed");
    let indexed_at = now_secs();
    conn.execute(
        "INSERT OR REPLACE INTO symbols (file_path, mtime, parser_id, data, indexed_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![file_path, mtime, parser_id, data, indexed_at],
    )?;
    Ok(())
}

/// Delete the symbols cache entry for a specific file.
/// Returns the number of rows deleted (0 if the file was not cached, 1 if it was).
pub fn delete_cached_symbols(conn: &Connection, file_path: &str) -> rusqlite::Result<usize> {
    let deleted = conn.execute(
        "DELETE FROM symbols WHERE file_path = ?1",
        params![file_path],
    )?;
    Ok(deleted)
}

/// Delete symbols cache entries for files that no longer exist.
///
/// `workspace_root` is used to resolve workspace-relative paths stored in the
/// symbols table to absolute filesystem paths before checking existence.
pub fn delete_stale_symbols(
    conn: &Connection,
    workspace_root: &std::path::Path,
) -> rusqlite::Result<usize> {
    let paths: Vec<String> = {
        let mut stmt = conn.prepare("SELECT file_path FROM symbols")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };

    let mut deleted = 0;
    for path in paths {
        let abs_path = workspace_root.join(&path);
        if !abs_path.exists() {
            conn.execute("DELETE FROM symbols WHERE file_path = ?1", params![path])?;
            deleted += 1;
        }
    }
    Ok(deleted)
}

/// Get all cached symbol entries (file_path → CachedSymbols).
pub fn get_all_cached_symbols(conn: &Connection) -> rusqlite::Result<Vec<(String, CachedSymbols)>> {
    let mut stmt = conn.prepare("SELECT file_path, mtime, data, indexed_at FROM symbols")?;
    let rows = stmt.query_map([], |row| {
        let file_path: String = row.get(0)?;
        let mtime: i64 = row.get(1)?;
        let data: Vec<u8> = row.get(2)?;
        let indexed_at: i64 = row.get(3)?;
        Ok((file_path, mtime, data, indexed_at))
    })?;

    let mut result = Vec::new();
    for row in rows {
        let (file_path, mtime, data, indexed_at) = row?;
        let symbols: Vec<crate::types::Symbol> = serde_json::from_slice(&data).unwrap_or_default();
        result.push((
            file_path,
            CachedSymbols {
                mtime,
                indexed_at,
                symbols,
            },
        ));
    }
    Ok(result)
}

/// Clear all tables.
pub fn clear_all(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "DELETE FROM symbols; DELETE FROM graph; DELETE FROM rankings; DELETE FROM maps;",
    )
}

/// Clear the downstream caches (graph, rankings, maps) without touching symbols.
/// Used after stale symbol entries are removed to ensure the fingerprint chain is consistent.
pub fn clear_downstream_caches(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch("DELETE FROM graph; DELETE FROM rankings; DELETE FROM maps;")
}

// ─── Graph cache ──────────────────────────────────────────────────────────────

/// Store a workspace graph in the cache.
pub fn put_cached_graph(
    conn: &Connection,
    workspace_path: &str,
    graph: &crate::graph::WorkspaceGraph,
) -> rusqlite::Result<()> {
    let data = serde_json::to_vec(&graph.edges).expect("graph serialization failed");
    conn.execute(
        "INSERT OR REPLACE INTO graph (workspace_path, symbols_fingerprint, data, built_at)
         VALUES (?1, ?2, ?3, ?4)",
        params![
            workspace_path,
            graph.symbols_fingerprint,
            data,
            graph.built_at
        ],
    )?;
    Ok(())
}

/// Retrieve a cached graph if the fingerprint matches.
pub fn get_cached_graph(
    conn: &Connection,
    workspace_path: &str,
    symbols_fingerprint: &str,
) -> rusqlite::Result<Option<crate::graph::WorkspaceGraph>> {
    let result = conn.query_row(
        "SELECT symbols_fingerprint, data, built_at FROM graph WHERE workspace_path = ?1",
        params![workspace_path],
        |row| {
            let fp: String = row.get(0)?;
            let data: Vec<u8> = row.get(1)?;
            let built_at: i64 = row.get(2)?;
            Ok((fp, data, built_at))
        },
    );

    let (fp, data, built_at) = match optional_row(result)? {
        Some(r) => r,
        None => return Ok(None),
    };
    if fp != symbols_fingerprint {
        debug!(
            workspace = workspace_path,
            "graph cache miss: fingerprint changed"
        );
        return Ok(None);
    }
    let edges: Vec<crate::graph::GraphEdge> =
        match deserialize_or_warn(&data, "graph", workspace_path) {
            Some(e) => e,
            None => return Ok(None),
        };
    Ok(Some(crate::graph::WorkspaceGraph {
        symbols_fingerprint: fp,
        edges,
        built_at,
    }))
}

// ─── Rankings cache ───────────────────────────────────────────────────────────

/// Store rankings in the cache.
pub fn put_cached_rankings(
    conn: &Connection,
    workspace_path: &str,
    rankings: &crate::ranking::CachedRankings,
) -> rusqlite::Result<()> {
    let data = serde_json::to_vec(&rankings.rankings).expect("rankings serialization failed");
    let (active_files, mentioned_files, mentioned_identifiers) = serialize_context(
        &rankings.active_files,
        &rankings.mentioned_files,
        &rankings.mentioned_identifiers,
    );
    conn.execute(
        "INSERT OR REPLACE INTO rankings
         (workspace_path, graph_fingerprint, active_files, mentioned_files,
          mentioned_identifiers, data, ranked_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            workspace_path,
            rankings.graph_fingerprint,
            active_files,
            mentioned_files,
            mentioned_identifiers,
            data,
            rankings.ranked_at,
        ],
    )?;
    Ok(())
}

/// Retrieve cached rankings if graph fingerprint and context match.
pub fn get_cached_rankings(
    conn: &Connection,
    workspace_path: &str,
    graph_fingerprint: &str,
    active_files: &[String],
    mentioned_files: &[String],
    mentioned_identifiers: &[String],
) -> rusqlite::Result<Option<crate::ranking::CachedRankings>> {
    let result = conn.query_row(
        "SELECT graph_fingerprint, active_files, mentioned_files, mentioned_identifiers, data, ranked_at
         FROM rankings WHERE workspace_path = ?1",
        params![workspace_path],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Vec<u8>>(4)?,
                row.get::<_, i64>(5)?,
            ))
        },
    );

    let (fp, af_json, mf_json, mi_json, data, ranked_at) = match optional_row(result)? {
        Some(r) => r,
        None => return Ok(None),
    };
    if fp != graph_fingerprint {
        return Ok(None);
    }
    let (cached_af, cached_mf, cached_mi) = match deserialize_and_check_context(
        &af_json,
        &mf_json,
        &mi_json,
        active_files,
        mentioned_files,
        mentioned_identifiers,
    ) {
        Some(ctx) => ctx,
        None => return Ok(None),
    };

    let rankings: Vec<crate::ranking::FileRank> =
        match deserialize_or_warn(&data, "cached rankings", workspace_path) {
            Some(r) => r,
            None => return Ok(None),
        };

    Ok(Some(crate::ranking::CachedRankings {
        graph_fingerprint: fp,
        active_files: cached_af,
        mentioned_files: cached_mf,
        mentioned_identifiers: cached_mi,
        rankings,
        ranked_at,
    }))
}

// ─── Maps cache ───────────────────────────────────────────────────────────────

#[derive(Debug, Serialize, Deserialize)]
struct CachedMapBlob {
    map: String,
    included_file_paths: Vec<String>,
    symbols_included: u32,
    included_symbols_per_file: HashMap<String, Vec<(String, u32, String)>>,
}

/// Key inputs for map cache lookups.
pub struct MapCacheKey<'a> {
    /// Workspace path the map is cached under.
    pub workspace_path: &'a str,
    /// Combined fingerprint of the rankings (or, in `Files` refresh mode, the workspace
    /// file-list) and the source content (see `symbol_sources_fingerprint`) the map was
    /// built from.
    pub ranking_fingerprint: &'a str,
    /// Active files from the request context. Empty for `Files` refresh mode lookups.
    pub active_files: &'a [String],
    /// Mentioned files from the request context.
    pub mentioned_files: &'a [String],
    /// Mentioned identifiers from the request context.
    pub mentioned_identifiers: &'a [String],
    /// Token budget the request asked for, before the no-active-files multiplier.
    pub max_tokens: u32,
    /// Output format name: `tree`, `json`, or `markdown`.
    pub output_format: &'a str,
    /// Line truncation length the map is generated with.
    pub line_truncation: usize,
}

/// Store a generated map in the cache (single entry per workspace — last result semantics).
pub fn put_cached_map(
    conn: &Connection,
    workspace_path: &str,
    entry: &crate::mapgen::CachedMap,
) -> rusqlite::Result<()> {
    let (active_files, mentioned_files, mentioned_identifiers) = serialize_context(
        &entry.active_files,
        &entry.mentioned_files,
        &entry.mentioned_identifiers,
    );
    let data = serde_json::to_vec(&CachedMapBlob {
        map: entry.map.clone(),
        included_file_paths: entry.included_file_paths.clone(),
        symbols_included: entry.symbols_included,
        included_symbols_per_file: entry.included_symbols_per_file.clone(),
    })
    .expect("map serialization failed");
    conn.execute(
        "INSERT OR REPLACE INTO maps
         (workspace_path, ranking_fingerprint, active_files, mentioned_files,
          mentioned_identifiers, max_tokens, output_format, line_truncation, data, generated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            workspace_path,
            entry.ranking_fingerprint,
            active_files,
            mentioned_files,
            mentioned_identifiers,
            entry.max_tokens as i64,
            &entry.output_format,
            entry.line_truncation as i64,
            data,
            entry.generated_at,
        ],
    )?;
    Ok(())
}

/// Retrieve a cached map if all inputs match (including format and line_truncation).
pub fn get_cached_map(
    conn: &Connection,
    key: &MapCacheKey<'_>,
) -> rusqlite::Result<Option<crate::mapgen::CachedMap>> {
    let result = conn.query_row(
        "SELECT ranking_fingerprint, active_files, mentioned_files, mentioned_identifiers,
                max_tokens, output_format, line_truncation, data, generated_at
         FROM maps WHERE workspace_path = ?1",
        params![key.workspace_path],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, i64>(6)?,
                row.get::<_, Vec<u8>>(7)?,
                row.get::<_, i64>(8)?,
            ))
        },
    );

    let (
        fp,
        af_json,
        mf_json,
        mi_json,
        stored_tokens,
        stored_format,
        stored_line_truncation,
        data,
        generated_at,
    ) = match optional_row(result)? {
        Some(r) => r,
        None => return Ok(None),
    };
    if fp != key.ranking_fingerprint || stored_tokens as u32 != key.max_tokens {
        return Ok(None);
    }
    if stored_format != key.output_format || stored_line_truncation as usize != key.line_truncation
    {
        return Ok(None);
    }
    let (cached_af, cached_mf, cached_mi) = match deserialize_and_check_context(
        &af_json,
        &mf_json,
        &mi_json,
        key.active_files,
        key.mentioned_files,
        key.mentioned_identifiers,
    ) {
        Some(ctx) => ctx,
        None => return Ok(None),
    };

    let blob: CachedMapBlob = match deserialize_or_warn(&data, "cached map", key.workspace_path) {
        Some(b) => b,
        None => return Ok(None),
    };

    Ok(Some(crate::mapgen::CachedMap {
        ranking_fingerprint: fp,
        active_files: cached_af,
        mentioned_files: cached_mf,
        mentioned_identifiers: cached_mi,
        max_tokens: key.max_tokens,
        map: blob.map,
        generated_at,
        included_file_paths: blob.included_file_paths,
        symbols_included: blob.symbols_included,
        included_symbols_per_file: blob.included_symbols_per_file,
        output_format: stored_format,
        line_truncation: stored_line_truncation as usize,
    }))
}

// ─── Cache status ─────────────────────────────────────────────────────────────

/// Row count and timestamp range for one cache table.
#[derive(Debug, Default)]
pub struct TableStats {
    /// Number of rows in the table.
    pub entries: u64,
    /// Oldest value of the table's timestamp column (Unix seconds), or `None` if the table is empty.
    pub oldest_entry: Option<i64>,
    /// Newest value of the table's timestamp column (Unix seconds), or `None` if the table is empty.
    pub newest_entry: Option<i64>,
}

fn table_stats(conn: &Connection, table: &str, ts_col: &str) -> rusqlite::Result<TableStats> {
    let sql = format!("SELECT COUNT(*), MIN({ts_col}), MAX({ts_col}) FROM {table}");
    let (count, oldest, newest): (i64, Option<i64>, Option<i64>) =
        conn.query_row(&sql, [], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
    Ok(TableStats {
        entries: count as u64,
        oldest_entry: oldest,
        newest_entry: newest,
    })
}

/// Row count and timestamp range for the `symbols` table (timestamp column: `indexed_at`).
pub fn symbols_stats(conn: &Connection) -> rusqlite::Result<TableStats> {
    table_stats(conn, "symbols", "indexed_at")
}

/// Row count and timestamp range for the `graph` table (timestamp column: `built_at`).
pub fn graph_stats(conn: &Connection) -> rusqlite::Result<TableStats> {
    table_stats(conn, "graph", "built_at")
}

/// Row count and timestamp range for the `rankings` table (timestamp column: `ranked_at`).
pub fn rankings_stats(conn: &Connection) -> rusqlite::Result<TableStats> {
    table_stats(conn, "rankings", "ranked_at")
}

/// Row count and timestamp range for the `maps` table (timestamp column: `generated_at`).
pub fn maps_stats(conn: &Connection) -> rusqlite::Result<TableStats> {
    table_stats(conn, "maps", "generated_at")
}
