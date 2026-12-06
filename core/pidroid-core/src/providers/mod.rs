//! Model providers (plan 2g): the built-in table ([`builtin`]) and the model routes derived
//! from it ([`builtin_route`]). A built-in provider is a table row, never code of its own
//! (OD-25, C21).

pub mod builtin;

pub use builtin::{
    builtin, table_json, ApiKeyMethod, AuthMethod, BuiltinProvider, OAuthFlow, OAuthMethod,
    BUILTINS,
};

use crate::egress::routes::ModelRoute;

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
