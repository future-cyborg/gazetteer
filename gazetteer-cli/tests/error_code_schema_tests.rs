use gazetteer_cli::build_schema;
use gazetteer_core::service::types::ErrorCode;
use strum::IntoEnumIterator;

/// The `error_codes` list in `gazetteer schema` must be exactly the wire strings
/// of the `ErrorCode` enum, in declaration order, with nothing hard-coded.
#[test]
fn schema_error_codes_derived_from_enum() {
    let schema = build_schema();
    let derived: Vec<String> = ErrorCode::iter().map(|c| c.as_str().to_string()).collect();
    assert_eq!(schema.error_codes, derived);
}

/// Pins the exact published list and order, so the schema output is unchanged.
#[test]
fn schema_error_codes_exact_list() {
    let schema = build_schema();
    assert_eq!(
        schema.error_codes,
        vec![
            "INVALID_WORKSPACE",
            "TOKEN_BUDGET_TOO_SMALL",
            "CACHE_CORRUPT",
            "PARSE_TIMEOUT",
            "INVALID_REQUEST",
            "IO_ERROR",
        ]
    );
}
