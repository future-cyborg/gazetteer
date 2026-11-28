use gazetteer_core::service::types::{ErrorCode, ErrorResponse};
use strum::IntoEnumIterator;

/// The error code strings users see on stdout. Spelled out literally here,
/// independent of the enum, so a rename or serde-attribute change cannot
/// silently alter the public output.
const EXPECTED_WIRE_CODES: &[&str] = &[
    "INVALID_WORKSPACE",
    "TOKEN_BUDGET_TOO_SMALL",
    "CACHE_CORRUPT",
    "PARSE_TIMEOUT",
    "INVALID_REQUEST",
    "IO_ERROR",
];

#[test]
fn serde_serializes_variants_to_expected_screaming_snake_case() {
    assert_eq!(
        serde_json::to_string(&ErrorCode::InvalidWorkspace).unwrap(),
        "\"INVALID_WORKSPACE\""
    );
    assert_eq!(
        serde_json::to_string(&ErrorCode::TokenBudgetTooSmall).unwrap(),
        "\"TOKEN_BUDGET_TOO_SMALL\""
    );
    assert_eq!(
        serde_json::to_string(&ErrorCode::CacheCorrupt).unwrap(),
        "\"CACHE_CORRUPT\""
    );
    assert_eq!(
        serde_json::to_string(&ErrorCode::ParseTimeout).unwrap(),
        "\"PARSE_TIMEOUT\""
    );
    assert_eq!(
        serde_json::to_string(&ErrorCode::InvalidRequest).unwrap(),
        "\"INVALID_REQUEST\""
    );
    assert_eq!(
        serde_json::to_string(&ErrorCode::IoError).unwrap(),
        "\"IO_ERROR\""
    );
}

#[test]
fn every_variant_serializes_to_a_known_wire_code() {
    for code in ErrorCode::iter() {
        let json = serde_json::to_value(code).unwrap();
        let s = json
            .as_str()
            .expect("error code must serialize as a string");
        assert!(
            EXPECTED_WIRE_CODES.contains(&s),
            "unexpected wire code {s:?} for {code:?}"
        );
    }
}

#[test]
fn enum_covers_exactly_the_expected_wire_codes() {
    let mut actual: Vec<String> = ErrorCode::iter()
        .map(|c| {
            serde_json::to_value(c)
                .unwrap()
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect();
    let mut expected: Vec<String> = EXPECTED_WIRE_CODES.iter().map(|s| s.to_string()).collect();
    actual.sort();
    expected.sort();
    assert_eq!(actual, expected);
}

#[test]
fn as_str_matches_serde_serialization() {
    for code in ErrorCode::iter() {
        let serde_str = serde_json::to_value(code).unwrap();
        assert_eq!(serde_str.as_str().unwrap(), code.as_str());
    }
}

#[test]
fn error_response_json_is_unchanged() {
    let resp = ErrorResponse::new(ErrorCode::IoError, "boom");
    let json = serde_json::to_value(&resp).unwrap();
    assert_eq!(
        json,
        serde_json::json!({
            "error": { "code": "IO_ERROR", "message": "boom" }
        })
    );
}

#[test]
fn error_response_new_accepts_every_variant() {
    for code in ErrorCode::iter() {
        let resp = ErrorResponse::new(code, "msg");
        assert_eq!(resp.error.code, code.as_str());
        assert_eq!(resp.error.message, "msg");
    }
}
