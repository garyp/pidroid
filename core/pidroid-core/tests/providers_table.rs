//! The built-in provider table (plan 2g Task 2): Rust's rows equal the table Task 1 shipped.

mod common;

use common::BUILTIN_TABLE;
use pidroid_core::providers::{builtin, table_json, AuthMethod, BUILTINS};
use serde_json::Value;

#[test]
fn table_matches_fixture() {
    let fixture: Value = serde_json::from_str(BUILTIN_TABLE).unwrap();
    assert_eq!(table_json(), fixture);
}

#[test]
fn table_alphabetical() {
    let names: Vec<&str> = BUILTINS.iter().map(|b| b.name).collect();
    let mut sorted = names.clone();
    sorted.sort_by_key(|n| n.to_lowercase());
    assert_eq!(names, sorted);
}

#[test]
fn ids_unique_and_not_custom() {
    for (i, b) in BUILTINS.iter().enumerate() {
        assert!(!b.id.starts_with("custom-"), "{}", b.id);
        assert!(
            BUILTINS[..i].iter().all(|o| o.id != b.id),
            "duplicate id {}",
            b.id
        );
        assert_eq!(builtin(b.id).map(|f| f.name), Some(b.name));
    }
    assert!(builtin("custom-x").is_none());
}

#[test]
fn every_row_has_api_key_method() {
    for b in BUILTINS {
        let keys = b
            .auth_methods
            .iter()
            .filter(|m| matches!(m, AuthMethod::ApiKey(_)))
            .count();
        assert_eq!(keys, 1, "{}", b.id);
        let m = b
            .api_key()
            .unwrap_or_else(|| panic!("{} has no api_key", b.id));
        assert!(!m.apis.is_empty() && !m.origin.is_empty() && !m.env.is_empty());
        assert!(!b.key_hint.is_empty(), "{}", b.id);
    }
}
