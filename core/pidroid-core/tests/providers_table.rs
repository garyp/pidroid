//! The built-in provider table (plan 2g Tasks 2 and 5): Rust's rows, generated from pi-ai's
//! catalog (`builtin_table.rs`), equal the generated fixture.

mod common;

use common::{keyed_row, BUILTIN_TABLE};
use pidroid_core::egress::{AuthSlot, SecretBinding};
use pidroid_core::providers::{
    builtin, builtin_binding, is_provider_secret, oauth_binding, secret_name, table_json,
    AuthMethod, OAuthFlow, OAuthMethod, BUILTINS, PROVIDER_SECRET_PREFIX,
};
use pidroid_core::secrets::ApiPreset;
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

/// One origin, one owner (spec C3; final review M2): no two built-in rows reach the same origin,
/// so egress never has two built-in routes, keys or `model:` decisions for one origin. The
/// generator skips a later row on a taken origin (`origin already owned by <id>`).
#[test]
fn origins_have_one_owner() {
    let origins_of = |b: &pidroid_core::providers::BuiltinProvider| -> Vec<&'static str> {
        b.auth_methods
            .iter()
            .flat_map(|m| match m {
                AuthMethod::ApiKey(k) => vec![k.origin],
                AuthMethod::OAuth(o) => o.origins.to_vec(),
            })
            .collect()
    };
    for (i, b) in BUILTINS.iter().enumerate() {
        for o in origins_of(b) {
            for other in &BUILTINS[..i] {
                assert!(
                    !origins_of(other).contains(&o),
                    "{} and {} share {o}",
                    other.id,
                    b.id
                );
            }
        }
    }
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
        assert!(b.key_hint.is_none_or(|h| !h.is_empty()), "{}", b.id);
    }
}

/// Each row's key slots are the header presets of its APIs, one per header, in API order (C1:
/// OpenRouter's two APIs give two slots).
#[test]
fn slots_follow_presets() {
    for b in BUILTINS {
        let m = b.api_key().unwrap();
        let mut want: Vec<AuthSlot> = Vec::new();
        for api in m.apis {
            let preset =
                ApiPreset::from_api(api).unwrap_or_else(|| panic!("{}: no preset for {api}", b.id));
            if !want.iter().any(|s| s.header == preset.slot().header) {
                want.push(preset.slot());
            }
        }
        assert_eq!(m.auth_slots(), want, "{}", b.id);
        assert!((1..=2).contains(&want.len()), "{}", b.id);
    }
}

#[test]
fn builtin_binding_shape() {
    let Some(row) = keyed_row() else { return };
    let b = builtin(&row.id).unwrap();
    assert_eq!(
        builtin_binding(b),
        Some(SecretBinding {
            name: format!("provider-{}", row.id),
            origins: vec![row.origin.clone()],
            auths: b.api_key().unwrap().auth_slots(),
            method: "api_key".into(),
        })
    );
    assert_eq!(secret_name(&row.id), format!("provider-{}", row.id));
    assert_eq!(PROVIDER_SECRET_PREFIX, "provider-");
    assert!(is_provider_secret(&secret_name(&row.id)));
    assert!(is_provider_secret("provider-custom-ollama"));
    for other in [
        "mcp-docs",
        &row.id,
        "providerx",
        "provider-",
        "x-provider-a",
    ] {
        assert!(!is_provider_secret(other), "{other}");
    }
}

/// C20: an OAuth method brings its own origins and header slots, and the binding records it.
#[test]
fn oauth_method_overrides() {
    let Some(row) = keyed_row() else { return };
    let b = builtin(&row.id).unwrap();
    let m = OAuthMethod {
        id: "test-oauth",
        label: "Sign in (test)",
        flow: OAuthFlow::DeviceCode,
        authorize_url: "https://auth.example.com/authorize",
        token_url: "https://auth.example.com/token",
        client_id: "test-client",
        scopes: &["a"],
        redirect: "http://127.0.0.1:1455/cb",
        origins: &["https://chatgpt.com"],
        auths: &[("authorization", "Bearer ")],
    };
    assert_eq!(
        oauth_binding(b, &m),
        SecretBinding {
            name: format!("provider-{}", row.id),
            origins: vec!["https://chatgpt.com".into()],
            auths: vec![AuthSlot {
                header: "authorization".into(),
                prefix: "Bearer ".into(),
            }],
            method: "test-oauth".into(),
        }
    );
}

/// Every API of every row has a header preset (C23: the generator ships only supported APIs).
#[test]
fn every_row_api_has_preset() {
    for b in BUILTINS {
        for api in b.api_key().unwrap().apis {
            assert!(ApiPreset::from_api(api).is_some(), "{}: {api}", b.id);
        }
    }
}

/// The built-in page's key help (Copy): the override's hint when the row has one, else the
/// generic text with the row's name.
#[test]
fn key_help_text() {
    let hinted = BUILTINS.iter().find(|b| b.key_hint.is_some());
    let plain = BUILTINS.iter().find(|b| b.key_hint.is_none());
    if let Some(b) = hinted {
        assert_eq!(
            b.key_help(),
            format!("Get a key at {}.", b.key_hint.unwrap())
        );
    }
    if let Some(b) = plain {
        assert_eq!(b.key_help(), format!("Paste your {} API key.", b.name));
    }
    assert!(hinted.is_some() || plain.is_some(), "no built-in ships");
}
