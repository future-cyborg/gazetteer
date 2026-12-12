//! Core indexing, ranking, and map-generation pipeline for the `gazetteer` CLI.
//!
//! This crate is published to crates.io only because `gazetteer-cli` needs a
//! versioned path dependency for `cargo install` to work — it was never meant
//! as a public library API. No semver stability promises are made here while
//! the crate stays pre-1.0 (standard SemVer: version 0.x means any change may
//! be breaking; this crate bumps the minor version, not the patch version,
//! for breaking changes).
//!
//! # Pipeline
//!
//! Each map request runs these stages in order:
//!
//! 1. [`indexer`] traverses the workspace ([`traversal`]) and extracts symbols
//!    with a [`parser`], caching them per file in [`cache`].
//! 2. [`graph`] builds a dependency graph from reference symbols and the definitions
//!    they resolve to.
//! 3. [`ranking`] runs PageRank over that graph, biased by the request's
//!    [`ranking::RankingContext`].
//! 4. [`mapgen`] renders the highest-ranked symbols into a map that fits a
//!    token budget.
//!
//! [`service`] wires these stages together, with one function per CLI command.
//! Its request and response types ([`service::types`]) define the JSON protocol
//! that `gazetteer schema` describes.
//!
//! # Consumers
//!
//! The intended consumer is the `gazetteer` binary in `gazetteer-cli`, which
//! deserializes JSON from stdin and calls the [`service`] functions. Other Rust
//! code can call those functions directly, but the API is unstable.
//!
#![warn(missing_docs)]

pub mod cache;
pub mod config;
pub mod graph;
pub mod indexer;
pub mod mapgen;
pub mod parser;
mod paths;
pub mod ranking;
pub mod service;
pub mod traversal;
pub mod types;

pub use types::*;
