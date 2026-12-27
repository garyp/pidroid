//! Model providers (plan 2g): the built-in table ([`builtin`]), the model routes derived
//! from it ([`builtin_route`]) and where each provider's key may go ([`builtin_binding`]); the
//! user's custom providers in `config/providers.json` ([`custom`]); and the [`registry`] that
//! derives routes, the broker's list, usability and statuses from both and the stored
//! credentials; [`fetch`] lists a saved custom provider's models from its server. A built-in
//! provider is a table row and a custom one a config entry, never code of their own (OD-25,
//! C21).
//!
//! A provider's credential is the secret `provider-<pi-ai id>` ([`secret_name`]); its
//! placeholder is `pidroid-secret:provider-<id>`. MCP tokens are `mcp-<server>`, so the two never
//! collide.

pub mod builtin;
// Generated (runtime-js/scripts/gen-builtins.mjs writes its own layout and checks it is fresh);
// scripts/test.sh's rustfmt check of the `frb_hidden!` modules leaves it alone.
#[rustfmt::skip]
mod builtin_table;
pub mod custom;
pub mod extension;
pub mod fetch;
pub mod oauth;
pub mod registry;

pub use builtin::{
    builtin, table_json, ApiKeyMethod, AuthMethod, BuiltinProvider, OAuthFlow, OAuthMethod,
    OAuthResult, Redirect, RedirectPort, TokenBody, BUILTINS,
};

use crate::egress::routes::ModelRoute;
use crate::egress::{AuthSlot, SecretBinding};

/// The prefix of every provider credential's secret name.
pub const PROVIDER_SECRET_PREFIX: &str = "provider-";

/// The secret that holds provider `provider_id`'s credential: `provider-<id>`.
pub fn secret_name(provider_id: &str) -> String {
    format!("{PROVIDER_SECRET_PREFIX}{provider_id}")
}

/// Whether secret `name` is a provider's credential (`provider-<id>`, a non-empty id). Only the
/// provider calls write or remove one.
pub fn is_provider_secret(name: &str) -> bool {
    name.strip_prefix(PROVIDER_SECRET_PREFIX)
        .is_some_and(|id| !id.is_empty())
}

/// Every origin built-in `b` sends a credential to: its `api_key` origin, then each OAuth
/// method's, deduplicated, in method order.
pub fn row_origins(b: &BuiltinProvider) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    let key = b.api_key().map(|m| m.origin);
    for o in key
        .into_iter()
        .chain(b.oauth_methods().flat_map(|m| m.origins.iter().copied()))
    {
        if !out.contains(&o) {
            out.push(o);
        }
    }
    out
}

/// `(origin, row name)` for each row and each of its [`row_origins`], in table order. An origin
/// two rows share appears once per row.
pub fn builtin_owners() -> Vec<(String, String)> {
    BUILTINS
        .iter()
        .flat_map(|b| {
            row_origins(b)
                .into_iter()
                .map(|o| (o.to_owned(), b.name.to_owned()))
        })
        .collect()
}

/// Every built-in row's origins ([`row_origins`]), deduplicated, in table order.
pub fn builtin_origins() -> impl Iterator<Item = &'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    for o in BUILTINS.iter().flat_map(row_origins) {
        if !out.contains(&o) {
            out.push(o);
        }
    }
    out.into_iter()
}

/// The origins of every listed OAuth method's authorize and token URLs, deduplicated.
pub fn auth_origins() -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for m in BUILTINS.iter().flat_map(|b| b.oauth_methods()) {
        for url in [m.authorize_url, m.token_url] {
            if let Ok(u) = url::Url::parse(url) {
                let o = u.origin().ascii_serialization();
                if !out.contains(&o) {
                    out.push(o);
                }
            }
        }
    }
    out
}

/// Where credential method `method_id` of built-in `b` goes: [`builtin_binding`] for `api_key`,
/// [`oauth_binding`] for one of its OAuth ids, `None` for a method the row does not list.
pub fn method_binding(b: &BuiltinProvider, method_id: &str) -> Option<SecretBinding> {
    match b.method(method_id)? {
        AuthMethod::ApiKey(_) => builtin_binding(b),
        AuthMethod::OAuth(m) => Some(oauth_binding(b, m)),
    }
}

/// Where built-in `b`'s API key goes: the secret `provider-<id>`, toward its `api_key` method's
/// origin, in that method's slots ([`ApiKeyMethod::auth_slots`]). `None` for a row without an
/// `api_key` method.
pub fn builtin_binding(b: &BuiltinProvider) -> Option<SecretBinding> {
    let m = b.api_key()?;
    Some(SecretBinding {
        name: secret_name(b.id),
        origins: vec![m.origin.to_string()],
        auths: m.auth_slots(),
        method: "api_key".into(),
    })
}

/// Where an OAuth sign-in's token for built-in `b` goes (C20): the same secret,
/// toward the method's own origins, in its own slots, recording the method.
pub fn oauth_binding(b: &BuiltinProvider, m: &OAuthMethod) -> SecretBinding {
    SecretBinding {
        name: secret_name(b.id),
        origins: m.origins.iter().map(|o| (*o).to_string()).collect(),
        auths: m
            .auths
            .iter()
            .map(|(header, prefix)| AuthSlot {
                user: None,
                header: (*header).to_string(),
                prefix: (*prefix).to_string(),
            })
            .collect(),
        method: m.id.to_string(),
    }
}

/// The route of built-in `b`: its `api_key` method's origin, any path, any method, never the
/// local network. `None` for a row without an `api_key` method. (Once OAuth exists, the
/// signed-in method's origins.)
pub fn builtin_route(b: &BuiltinProvider) -> Option<ModelRoute> {
    let m = b.api_key()?;
    Some(ModelRoute {
        tool: false,
        provider: b.id.to_string(),
        origin: m.origin.to_string(),
        path_prefix: None,
        methods: None,
        local_network: false,
    })
}
