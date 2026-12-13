//! Command-line interface for Gazetteer, a JSON-over-stdio codebase mapper for AI agents.
//!
//! This library holds the clap command definitions and the `schema` builder. The
//! `gazetteer` binary (`src/main.rs`) parses these definitions and dispatches each
//! command to [`gazetteer_core::service`].
//!
//! Every command except `schema` reads one JSON request object from stdin and writes
//! one JSON response object to stdout. Logs go to stderr. Run `gazetteer schema` for
//! the exact request and response shapes.
//!
//! Most users run the binary (`cargo install gazetteer-cli`) rather than depend on this
//! library directly.
//!
#![warn(missing_docs)]

use clap::{CommandFactory, Parser, Subcommand};
use gazetteer_core::service::types::{
    ClearCacheRequest, ClearCacheResponse, ErrorCode, ErrorResponse, GenerateMapRequest,
    GenerateMapResponse, GetCacheStatusRequest, GetCacheStatusResponse, IndexRepositoryRequest,
    IndexRepositoryResponse, QuerySymbolsRequest, QuerySymbolsResponse,
};
use schemars::{JsonSchema, schema_for};
use serde::Serialize;
use std::collections::HashMap;
use strum::IntoEnumIterator;

/// A single command's schema entry.
#[derive(Debug, Serialize)]
pub struct CommandSchema {
    /// Short description of the command (from clap `about`).
    pub description: String,
    /// JSON Schema for the stdin request object.
    pub stdin_schema: serde_json::Value,
    /// JSON Schema for the stdout response object.
    pub stdout_schema: serde_json::Value,
}

/// The full machine-readable schema emitted by `gazetteer schema`.
#[derive(Debug, Serialize)]
pub struct SchemaOutput {
    /// Gazetteer version (`CARGO_PKG_VERSION`) that produced this schema.
    pub version: String,
    /// Wire protocol identifier. Currently `json-stdin-stdout`: one JSON request object on stdin, one JSON response object on stdout.
    pub protocol: String,
    /// Map from command name to its schema. Cache subcommands use "cache status" / "cache clear".
    pub commands: HashMap<String, CommandSchema>,
    /// Exit code (as a string key: `"0"`, `"1"`, `"2"`) mapped to its meaning.
    pub exit_codes: HashMap<String, String>,
    /// Every `ErrorCode` wire string, in declaration order. These are the valid values for `error.code` in error responses.
    pub error_codes: Vec<String>,
    /// JSON Schema for the error response object returned on stdout when exit code is 1.
    pub error_schema: serde_json::Value,
}

// ─── CLI definition (canonical; imported by main.rs) ─────────────────────────

/// Gazetteer — language-agnostic codebase mapping for AI agents.
#[derive(Parser)]
#[command(name = "gazetteer", version = env!("GAZETTEER_VERSION"), about)]
pub struct Cli {
    /// Log level for stderr tracing output (global `--log-level`). Parsed as a `tracing` `EnvFilter` directive; an unparseable value falls back to `warn`.
    #[arg(long, global = true, default_value = "warn")]
    pub log_level: String,
    /// The subcommand to run.
    #[command(subcommand)]
    pub command: Commands,
}

/// Top-level subcommands. Except for `schema`, each reads one JSON request object from stdin.
#[derive(Subcommand)]
pub enum Commands {
    /// Generate an optimized codebase map
    ///
    /// Reads a `GenerateMapRequest` JSON object on stdin (no CLI flags).
    /// Run `gazetteer schema` for the exact stdin and stdout shapes.
    Generate,
    /// Explicitly trigger symbol extraction and caching
    ///
    /// Reads an `IndexRepositoryRequest` JSON object on stdin (no CLI flags).
    /// Run `gazetteer schema` for the exact stdin and stdout shapes.
    Index,
    /// Search for specific symbols without generating a full map
    ///
    /// Reads a `QuerySymbolsRequest` JSON object on stdin (no CLI flags).
    /// Run `gazetteer schema` for the exact stdin and stdout shapes.
    Query,
    /// Cache management subcommands
    ///
    /// Each action reads its JSON request object on stdin (no CLI flags).
    /// Run `gazetteer schema` for the exact stdin and stdout shapes.
    Cache {
        /// The cache operation to run.
        #[command(subcommand)]
        action: CacheAction,
    },
    /// Emit machine-readable JSON schema describing every command's stdin request and stdout response shapes
    ///
    /// Primary discovery mechanism for agents: run this before invoking other
    /// commands to learn the exact request and response JSON shapes.
    Schema,
}

/// Subcommands of `gazetteer cache`. Each reads one JSON request object from stdin.
#[derive(Subcommand)]
pub enum CacheAction {
    /// Report cache state for a workspace
    ///
    /// Reads a `GetCacheStatusRequest` JSON object on stdin (no CLI flags).
    /// Run `gazetteer schema` for the exact stdin and stdout shapes.
    Status,
    /// Clear part or all of the cache for a workspace
    ///
    /// Reads a `ClearCacheRequest` JSON object on stdin (no CLI flags).
    /// Run `gazetteer schema` for the exact stdin and stdout shapes.
    Clear,
}

// ─── Schema builder ───────────────────────────────────────────────────────────

fn schema_value<T: JsonSchema>() -> serde_json::Value {
    serde_json::to_value(schema_for!(T)).unwrap_or(serde_json::Value::Null)
}

fn cmd_about(cmd: &clap::Command) -> String {
    cmd.get_about().map(|s| s.to_string()).unwrap_or_default()
}

/// Build the machine-readable JSON schema for all Gazetteer commands.
///
/// Command names and descriptions come from clap subcommand metadata.
/// Field shapes and descriptions come from `#[derive(JsonSchema)]` on the
/// request/response structs. This ensures the schema stays in sync with the
/// actual implementation.
pub fn build_schema() -> SchemaOutput {
    let cli_cmd = Cli::command();

    // Collect top-level subcommand descriptions by name
    let mut cmd_map: HashMap<String, &clap::Command> = HashMap::new();
    let mut cache_cmd_map: HashMap<String, &clap::Command> = HashMap::new();

    for sub in cli_cmd.get_subcommands() {
        let name = sub.get_name();
        if name == "cache" {
            for cache_sub in sub.get_subcommands() {
                cache_cmd_map.insert(cache_sub.get_name().to_string(), cache_sub);
            }
        }
        cmd_map.insert(name.to_string(), sub);
    }

    let mut commands: HashMap<String, CommandSchema> = HashMap::new();

    // Top-level commands: (lookup_key, insert_key, req_schema_fn, resp_schema_fn)
    type SchemaFn = fn() -> serde_json::Value;
    let top_level: &[(&str, SchemaFn, SchemaFn)] = &[
        (
            "generate",
            schema_value::<GenerateMapRequest>,
            schema_value::<GenerateMapResponse>,
        ),
        (
            "index",
            schema_value::<IndexRepositoryRequest>,
            schema_value::<IndexRepositoryResponse>,
        ),
        (
            "query",
            schema_value::<QuerySymbolsRequest>,
            schema_value::<QuerySymbolsResponse>,
        ),
    ];
    for &(name, req_fn, resp_fn) in top_level {
        if let Some(cmd) = cmd_map.get(name) {
            commands.insert(
                name.into(),
                CommandSchema {
                    description: cmd_about(cmd),
                    stdin_schema: req_fn(),
                    stdout_schema: resp_fn(),
                },
            );
        }
    }

    // Cache subcommands: (lookup_key, insert_key, req_schema_fn, resp_schema_fn)
    let cache_cmds: &[(&str, &str, SchemaFn, SchemaFn)] = &[
        (
            "status",
            "cache status",
            schema_value::<GetCacheStatusRequest>,
            schema_value::<GetCacheStatusResponse>,
        ),
        (
            "clear",
            "cache clear",
            schema_value::<ClearCacheRequest>,
            schema_value::<ClearCacheResponse>,
        ),
    ];
    for &(lookup, insert, req_fn, resp_fn) in cache_cmds {
        if let Some(cmd) = cache_cmd_map.get(lookup) {
            commands.insert(
                insert.into(),
                CommandSchema {
                    description: cmd_about(cmd),
                    stdin_schema: req_fn(),
                    stdout_schema: resp_fn(),
                },
            );
        }
    }

    let mut exit_codes = HashMap::new();
    exit_codes.insert("0".into(), "Success".into());
    exit_codes.insert(
        "1".into(),
        "Application error — JSON error object on stdout".into(),
    );
    exit_codes.insert("2".into(), "Usage error — message on stderr".into());

    SchemaOutput {
        version: env!("CARGO_PKG_VERSION").to_string(),
        protocol: "json-stdin-stdout".to_string(),
        commands,
        exit_codes,
        error_codes: ErrorCode::iter().map(|c| c.as_str().to_string()).collect(),
        error_schema: schema_value::<ErrorResponse>(),
    }
}
