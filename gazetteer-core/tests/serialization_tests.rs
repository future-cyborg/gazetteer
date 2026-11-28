/// Serialization shape and round-trip tests for core types.
use gazetteer_core::types::{Symbol, SymbolKind, SymbolMetadata, Tag};

#[test]
fn test_symbol_serializes_to_spec_shape() {
    let symbol = Symbol {
        line: 12,
        name: "example".to_string(),
        kind: SymbolKind::Definition,
        metadata: Some(SymbolMetadata {
            language: Some("python".to_string()),
            r#type: Some("function".to_string()),
        }),
    };

    let json = serde_json::to_value(&symbol).expect("symbol should serialize");
    assert_eq!(json["line"], 12);
    assert_eq!(json["name"], "example");
    assert_eq!(json["kind"], "definition");
    assert_eq!(json["metadata"]["language"], "python");
    assert_eq!(json["metadata"]["type"], "function");
}

#[test]
fn test_symbol_metadata_none_omitted() {
    let symbol = Symbol {
        line: 3,
        name: "noop".to_string(),
        kind: SymbolKind::Reference,
        metadata: None,
    };

    let json = serde_json::to_value(&symbol).expect("symbol should serialize");
    assert!(
        json.get("metadata").is_none(),
        "metadata should be omitted when None"
    );
}

#[test]
fn test_tag_serializes_with_kind_lowercased() {
    let tag = Tag {
        relative_path: "src/main.py".to_string(),
        absolute_path: "/tmp/workspace/src/main.py".to_string(),
        line: 1,
        name: "main".to_string(),
        kind: SymbolKind::Definition,
    };

    let json = serde_json::to_value(&tag).expect("tag should serialize");
    assert_eq!(json["kind"], "definition");
}

/// Tag round-trip: serialize to JSON and deserialize back; all fields must survive.
#[test]
fn test_tag_round_trip_serialization() {
    let original = Tag {
        relative_path: "src/lib.rs".to_string(),
        absolute_path: "/workspace/src/lib.rs".to_string(),
        line: 99,
        name: "process_data".to_string(),
        kind: SymbolKind::Reference,
    };

    let json = serde_json::to_string(&original).expect("tag should serialize");
    let restored: Tag = serde_json::from_str(&json).expect("tag should deserialize");

    assert_eq!(restored.relative_path, original.relative_path);
    assert_eq!(restored.absolute_path, original.absolute_path);
    assert_eq!(restored.line, original.line);
    assert_eq!(restored.name, original.name);
    assert_eq!(restored.kind, original.kind);
}
