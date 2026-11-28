use clap::CommandFactory;
use gazetteer_cli::{Cli, build_schema};
use std::collections::HashSet;

/// Assert that the set of commands in the schema output exactly
/// matches the set of clap subcommands (excluding `schema` itself, which is a
/// developer tool with no stdin/stdout contract).
///
/// Expected commands are derived from `Cli::command()` at test time so that
/// adding a new clap subcommand without updating the schema is caught automatically.
#[test]
fn schema_covers_all_commands() {
    let schema = build_schema();

    // Derive expected command names from the live clap definition.
    // `schema` and `help` are excluded — they have no JSON stdin/stdout contract.
    let mut expected: HashSet<String> = HashSet::new();
    for sub in Cli::command().get_subcommands() {
        let name = sub.get_name();
        if name == "schema" || name == "help" {
            continue;
        }
        if name == "cache" {
            for cache_sub in sub.get_subcommands() {
                expected.insert(format!("cache {}", cache_sub.get_name()));
            }
        } else {
            expected.insert(name.to_string());
        }
    }

    let actual: HashSet<String> = schema.commands.keys().cloned().collect();

    assert_eq!(
        actual, expected,
        "Schema commands do not match CLI subcommands.\nExpected: {:?}\nActual: {:?}",
        expected, actual
    );
}

/// Each command entry must have non-empty description, stdin_schema, and stdout_schema.
#[test]
fn schema_entries_are_non_empty() {
    let schema = build_schema();

    for (name, cmd) in &schema.commands {
        assert!(
            !cmd.description.is_empty(),
            "Command '{}' has empty description",
            name
        );
        assert!(
            cmd.stdin_schema != serde_json::Value::Null,
            "Command '{}' has null stdin_schema",
            name
        );
        assert!(
            cmd.stdout_schema != serde_json::Value::Null,
            "Command '{}' has null stdout_schema",
            name
        );
    }
}

/// Exit codes must include 0, 1, and 2.
#[test]
fn schema_exit_codes_complete() {
    let schema = build_schema();
    assert!(schema.exit_codes.contains_key("0"), "Missing exit code 0");
    assert!(schema.exit_codes.contains_key("1"), "Missing exit code 1");
    assert!(schema.exit_codes.contains_key("2"), "Missing exit code 2");
}

/// Error codes must include all documented error codes.
#[test]
fn schema_error_codes_complete() {
    let schema = build_schema();
    let required = [
        "INVALID_WORKSPACE",
        "TOKEN_BUDGET_TOO_SMALL",
        "CACHE_CORRUPT",
        "PARSE_TIMEOUT",
        "INVALID_REQUEST",
        "IO_ERROR",
    ];
    for code in &required {
        assert!(
            schema.error_codes.iter().any(|c| c == code),
            "Missing error code: {}",
            code
        );
    }
}
