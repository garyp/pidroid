//! The built-in provider table (plan 2g Tasks 2 and 5): Rust's rows, generated from pi-ai's
//! catalog (`builtin_table.rs`), equal the generated fixture.

use crate::common;

use common::{
    builtin_rows, key_only_rows, keyed_row, row_models, text_sse, BUILTIN_TABLE, CHAT_APIS,
};
use pidroid_core::egress::{AuthSlot, SecretBinding, MAX_AUTH_SLOTS};
use pidroid_core::providers::oauth::{CHATGPT, OPENROUTER_OAUTH, SIWC_CLIENT_ID};
use pidroid_core::providers::registry::Registry;
use pidroid_core::providers::{
    auth_origins, builtin, builtin_binding, builtin_origins, is_provider_secret, method_binding,
    oauth_binding, row_origins, secret_name, table_json, AuthMethod, BuiltinProvider, OAuthFlow,
    OAuthMethod, OAuthResult, Redirect, RedirectPort, TokenBody, BUILTINS, PROVIDER_SECRET_PREFIX,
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

/// Rows may share an origin (Phase 2i, A12): egress tells them apart by key and tag, so two rows
/// whose origins meet still have their own id, secret and placeholder, and each row's binding
/// names its own secret. At least one such pair ships (pi-ai 1.8.0's OpenCode and Qwen rows).
#[test]
fn shared_origins_have_distinct_bindings() {
    let binding = |b: &BuiltinProvider| {
        let s = builtin_binding(b).unwrap_or_else(|| panic!("{} has no binding", b.id));
        assert_eq!(
            s.name,
            secret_name(b.id),
            "{}: its binding names its own secret",
            b.id
        );
        s
    };
    let mut pairs = 0;
    for (i, a) in BUILTINS.iter().enumerate() {
        binding(a);
        let a_origins = row_origins(a);
        for b in &BUILTINS[..i] {
            if !row_origins(b).iter().any(|o| a_origins.contains(o)) {
                continue;
            }
            pairs += 1;
            assert_ne!(a.id, b.id);
            assert_ne!(
                secret_name(a.id),
                secret_name(b.id),
                "{} and {}",
                b.id,
                a.id
            );
            assert_ne!(
                binding(a).placeholder(),
                binding(b).placeholder(),
                "{} and {}",
                b.id,
                a.id
            );
        }
    }
    assert!(pairs > 0, "no two shipped rows share an origin");
}

/// [`CHAT_APIS`] stays in step with the helpers: each has a `text_sse` fixture, and every chat
/// model of the models fixture speaks one of them.
#[test]
fn chat_apis_have_fixtures() {
    for api in CHAT_APIS {
        assert!(text_sse(api).contains("data:"), "{api}: a text fixture");
    }
    for r in builtin_rows() {
        for m in row_models(&r.id).into_iter().filter(|m| m.kind == "chat") {
            assert!(CHAT_APIS.contains(&m.api.as_str()), "{}: {}", r.id, m.api);
        }
    }
}

/// A key-only row (Q17: pi-ai's classifier-only providers) ships, and lists no chat API.
#[test]
fn key_only_rows_exist() {
    let rows = key_only_rows();
    assert!(!rows.is_empty(), "no key-only row ships");
    for r in rows {
        assert!(
            r.apis.iter().all(|a| !CHAT_APIS.contains(&a.as_str())),
            "{}: {:?}",
            r.id,
            r.apis
        );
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
        assert!((1..=MAX_AUTH_SLOTS).contains(&want.len()), "{}", b.id);
    }
}

/// Q13: the classifier and image APIs send their key as a Bearer token (pi-ai
/// `dist/api/json-request.js` L48), so each has a preset with that slot.
#[test]
fn non_chat_presets_bearer() {
    for api in [
        "typesafe-system-one",
        "openai-decisions",
        "openrouter-images",
        "openrouter-chat-images",
    ] {
        let preset = ApiPreset::from_api(api).unwrap_or_else(|| panic!("no preset for {api}"));
        let slot = preset.slot();
        assert_eq!(slot.header, "authorization", "{api}");
        assert_eq!(slot.prefix, "Bearer ", "{api}");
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
    let m = synthetic_oauth("https://chatgpt.com");
    assert_eq!(
        oauth_binding(b, &m),
        SecretBinding {
            name: format!("provider-{}", row.id),
            origins: vec!["https://chatgpt.com".into()],
            auths: vec![AuthSlot {
                user: None,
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

/// A synthetic OAuth method toward `origin` (the shipped table has no row whose OAuth origin
/// differs from its API-key origin, Decision 11).
fn synthetic_oauth(origin: &'static str) -> OAuthMethod {
    OAuthMethod {
        id: "test-oauth",
        label: "Sign in (test)",
        flow: OAuthFlow::AuthCodePkce,
        result: OAuthResult::Tokens,
        client_id: Some("test-client"),
        authorize_url: "https://auth.example.com/authorize",
        token_url: "https://auth.example.com/token",
        scopes: &["a"],
        required_scope: None,
        extra_params: &[],
        resource: None,
        token_body: TokenBody::Form,
        redirect: Redirect {
            port: RedirectPort::Fixed(1455),
            path: "/cb",
            random_suffix: false,
        },
        origins: std::slice::from_ref(Box::leak(Box::new(origin))),
        auths: &[("authorization", "Bearer ")],
    }
}

/// Exactly OpenRouter and OpenAI list an OAuth method, before their `ApiKey` (C3: Anthropic
/// keeps one method).
#[test]
fn oauth_rows() {
    for b in BUILTINS {
        let ids: Vec<&str> = b
            .auth_methods
            .iter()
            .map(|m| match m {
                AuthMethod::ApiKey(_) => "api_key",
                AuthMethod::OAuth(o) => o.id,
            })
            .collect();
        let want: &[&str] = match b.id {
            "openrouter" => &["openrouter_oauth", "api_key"],
            "openai" => &["chatgpt", "api_key"],
            _ => &["api_key"],
        };
        assert_eq!(ids, want, "{}", b.id);
        assert_eq!(b.oauth_methods().count(), want.len() - 1, "{}", b.id);
    }
    let openai = builtin("openai").unwrap();
    assert!(matches!(
        openai.method("api_key"),
        Some(AuthMethod::ApiKey(_))
    ));
    assert!(matches!(
        openai.method("chatgpt"),
        Some(AuthMethod::OAuth(_))
    ));
    assert!(openai.method("nope").is_none());
}

/// Decision 11: a shipped OAuth method's binding is the row's API-key binding with its method
/// replaced.
#[test]
fn table_oauth_bindings_match_api_key() {
    for b in BUILTINS {
        for m in b.oauth_methods() {
            let mut want = builtin_binding(b).unwrap();
            want.method = m.id.to_string();
            assert_eq!(method_binding(b, m.id), Some(want), "{}", m.id);
        }
    }
}

#[test]
fn method_binding_unknown_none() {
    let openai = builtin("openai").unwrap();
    assert_eq!(method_binding(openai, "openrouter_oauth"), None);
    assert_eq!(method_binding(openai, "api_key"), builtin_binding(openai));
}

#[test]
fn redirect_uris() {
    assert_eq!(
        CHATGPT.redirect_uri(1455, None),
        "http://127.0.0.1:1455/auth/callback"
    );
    assert_eq!(
        OPENROUTER_OAUTH.redirect_uri(41234, Some("u")),
        "http://127.0.0.1:41234/oauth/callback/u"
    );
}

/// Rust lists Sign in with ChatGPT under `test-hooks` (Decision 17, F17): the debug build and the
/// desktop tests keep it; a release build without `PIDROID_OPENAI_SIWC_CLIENT_ID` compiles it out
/// (`oauth.rs`'s `chatgpt_absent_without_client_id`).
#[test]
fn chatgpt_listed_under_hooks() {
    let openai = builtin("openai").unwrap();
    let ids: Vec<&str> = openai
        .auth_methods
        .iter()
        .filter_map(|m| match m {
            AuthMethod::OAuth(o) => Some(o.id),
            AuthMethod::ApiKey(_) => None,
        })
        .collect();
    assert_eq!(ids, ["chatgpt"]);
}

#[test]
fn siwc_client_id_default() {
    if option_env!("PIDROID_OPENAI_SIWC_CLIENT_ID").is_none() {
        assert_eq!(SIWC_CLIENT_ID, "dynamic_agent_client");
    }
    assert_eq!(CHATGPT.client_id, Some(SIWC_CLIENT_ID));
    assert_eq!(OPENROUTER_OAUTH.client_id, None);
}

#[test]
fn auth_origins_listed() {
    let o = auth_origins();
    assert!(o.contains(&"https://auth.openai.com".to_string()));
    assert!(o.contains(&"https://openrouter.ai".to_string()));
    let mut dedup = o.clone();
    dedup.sort();
    dedup.dedup();
    assert_eq!(dedup.len(), o.len());
}

/// F8: a row's origins are its `api_key` origin, then each OAuth method's, once each.
#[test]
fn row_origins_union() {
    let b = builtin("anthropic").unwrap();
    let key_origin = b.api_key().unwrap().origin;
    let methods: &'static [AuthMethod] = Box::leak(Box::new([
        AuthMethod::OAuth(synthetic_oauth("https://chat.example.com")),
        AuthMethod::OAuth(synthetic_oauth(key_origin)),
        AuthMethod::ApiKey(*b.api_key().unwrap()),
    ]));
    let row = BuiltinProvider {
        auth_methods: methods,
        ..*b
    };
    assert_eq!(
        row_origins(&row),
        vec![key_origin, "https://chat.example.com"]
    );
    // The shipped rows list their one origin once.
    for b in BUILTINS {
        assert_eq!(
            row_origins(b),
            vec![b.api_key().unwrap().origin],
            "{}",
            b.id
        );
    }
}

#[test]
fn provider_origins_one_per_row() {
    let owners = Registry::new(Vec::new(), Vec::new(), Vec::new()).provider_origins();
    let mut want: Vec<(String, String)> = Vec::new();
    for b in BUILTINS {
        for o in row_origins(b) {
            want.push((o.to_string(), b.name.to_string()));
        }
    }
    assert_eq!(owners, want);
    let mut distinct: Vec<&str> = Vec::new();
    for (o, _) in &owners {
        if !distinct.contains(&o.as_str()) {
            distinct.push(o);
        }
    }
    assert_eq!(distinct, builtin_origins().collect::<Vec<_>>());
}
