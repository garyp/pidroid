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
mod builtin_table;
pub mod custom;
pub mod fetch;
pub mod registry;

pub use builtin::{
    builtin, table_json, ApiKeyMethod, AuthMethod, BuiltinProvider, OAuthFlow, OAuthMethod,
    BUILTINS,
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

/// Every built-in row's `api_key` origin, in table order.
pub fn builtin_origins() -> impl Iterator<Item = &'static str> {
    BUILTINS.iter().filter_map(|b| b.api_key().map(|m| m.origin))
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

/// Where an OAuth sign-in's token for built-in `b` goes (C20, a later phase): the same secret,
/// toward the method's own origins, in its own slots, recording the method.
pub fn oauth_binding(b: &BuiltinProvider, m: &OAuthMethod) -> SecretBinding {
    SecretBinding {
        name: secret_name(b.id),
        origins: m.origins.iter().map(|o| (*o).to_string()).collect(),
        auths: m
            .auths
            .iter()
            .map(|(header, prefix)| AuthSlot {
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
        provider: b.id.to_string(),
        origin: m.origin.to_string(),
        path_prefix: None,
        methods: None,
        local_network: false,
    })
}
