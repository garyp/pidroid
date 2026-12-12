//! The built-in provider table (spec "Built-in providers", C20, C21, C23).
//!
//! The rows ([`BUILTINS`], in `builtin_table.rs`) are generated from pi-ai 1.8.0's own provider
//! factories by `runtime-js/scripts/gen-builtins.mjs` (`dist/providers/all.js`; each row's env
//! name and origin from its factory), with `key_hint` from `scripts/builtin-overrides.json`;
//! `runtime-js/test/fixtures/providers/builtin-table.json` is generated with them, and
//! [`table_json`] must equal it. Order is display order only, alphabetical by name: no row is a
//! default, a fallback or required (C21).
//!
//! Each row lists its ways to authenticate ([`AuthMethod`], C20): any OAuth sign-ins
//! ([`OAuthMethod`], defined in `oauth.rs` and named by `scripts/builtin-overrides.json`), then
//! the API key.

use serde_json::{json, Value};

use crate::egress::AuthSlot;
use crate::secrets::ApiPreset;

/// A built-in provider: one pi-ai provider factory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuiltinProvider {
    /// The pi-ai provider id (`KnownProvider`).
    pub id: &'static str,
    /// The display name (trusted Rust text).
    pub name: &'static str,
    /// Where to get a key (a host and path), plain text, never checked; `None` without an
    /// override.
    pub key_hint: Option<&'static str>,
    /// The ways to authenticate; every 2g row has exactly one [`AuthMethod::ApiKey`].
    pub auth_methods: &'static [AuthMethod],
}

/// A way to authenticate to a built-in provider (C20).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthMethod {
    ApiKey(ApiKeyMethod),
    OAuth(OAuthMethod),
}

/// An API key the user enters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ApiKeyMethod {
    /// The pi-ai APIs the factory uses; each has a header preset.
    pub apis: &'static [&'static str],
    /// The one origin the key goes to and the route reaches.
    pub origin: &'static str,
    /// The environment name pi-ai's `envApiKeyAuth` asks for.
    pub env: &'static str,
}

/// How an OAuth sign-in runs (a later phase).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OAuthFlow {
    AuthCodePkce,
    DeviceCode,
    CopyCode,
}

/// What a sign-in leaves behind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OAuthResult {
    /// A permanent API key (OpenRouter).
    Key,
    /// An access and refresh token pair (ChatGPT).
    Tokens,
}

/// How the token request's body is encoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenBody {
    Form,
    Json,
}

/// The loopback port of a sign-in's redirect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RedirectPort {
    Fixed(u16),
    Any,
}

/// The loopback redirect of a sign-in: `http://127.0.0.1:<port><path>[<random suffix>]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Redirect {
    pub port: RedirectPort,
    pub path: &'static str,
    /// Whether a random suffix follows `path`.
    pub random_suffix: bool,
}

/// An OAuth sign-in (C20), from pi-ai's flow of the same name (`oauth.rs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OAuthMethod {
    pub id: &'static str,
    pub label: &'static str,
    pub flow: OAuthFlow,
    pub result: OAuthResult,
    pub client_id: Option<&'static str>,
    pub authorize_url: &'static str,
    pub token_url: &'static str,
    pub scopes: &'static [&'static str],
    /// A scope the granted ones must include.
    pub required_scope: Option<&'static str>,
    /// Extra authorize-URL parameters.
    pub extra_params: &'static [(&'static str, &'static str)],
    /// The OAuth `resource` the token is for.
    pub resource: Option<&'static str>,
    pub token_body: TokenBody,
    pub redirect: Redirect,
    /// Where the access token goes and the route reaches.
    pub origins: &'static [&'static str],
    /// The `(header, prefix)` slots the token is sent in.
    pub auths: &'static [(&'static str, &'static str)],
}

impl OAuthMethod {
    /// The redirect URI on loopback `port`, with `suffix` after the path when the method uses a
    /// random one.
    pub fn redirect_uri(&self, port: u16, suffix: Option<&str>) -> String {
        let suffix = if self.redirect.random_suffix {
            suffix.unwrap_or("")
        } else {
            ""
        };
        format!("http://127.0.0.1:{port}{}{suffix}", self.redirect.path)
    }
}

impl ApiKeyMethod {
    /// The header slots of the key: the preset of each of [`Self::apis`] ([`ApiPreset`]), one
    /// per header, in API order. An API without a preset gives no slot (the table test checks
    /// every shipped API has one). A row has one to `MAX_AUTH_SLOTS` slots (P19).
    pub fn auth_slots(&self) -> Vec<AuthSlot> {
        let mut slots: Vec<AuthSlot> = Vec::new();
        for slot in self
            .apis
            .iter()
            .filter_map(|a| ApiPreset::from_api(a))
            .map(|p| p.slot())
        {
            if !slots.iter().any(|s| s.header == slot.header) {
                slots.push(slot);
            }
        }
        slots
    }
}

impl BuiltinProvider {
    /// The built-in page's key help (Copy): `Get a key at <hint>.`, else `Paste your <name> API
    /// key.`
    pub fn key_help(&self) -> String {
        match self.key_hint {
            Some(hint) => format!("Get a key at {hint}."),
            None => format!("Paste your {} API key.", self.name),
        }
    }

    /// The row's API key method.
    pub fn api_key(&self) -> Option<&ApiKeyMethod> {
        self.auth_methods.iter().find_map(|m| match m {
            AuthMethod::ApiKey(k) => Some(k),
            AuthMethod::OAuth(_) => None,
        })
    }

    /// The row's OAuth methods, in list order.
    pub fn oauth_methods(&self) -> impl Iterator<Item = &OAuthMethod> {
        self.auth_methods.iter().filter_map(|m| match m {
            AuthMethod::OAuth(o) => Some(o),
            AuthMethod::ApiKey(_) => None,
        })
    }

    /// The method `id`: `"api_key"` is the API key method, else an OAuth method's id.
    pub fn method(&self, id: &str) -> Option<&AuthMethod> {
        self.auth_methods.iter().find(|m| match m {
            AuthMethod::ApiKey(_) => id == "api_key",
            AuthMethod::OAuth(o) => o.id == id,
        })
    }
}

/// The shipped built-ins, alphabetical by name, generated from pi-ai's catalog
/// (`builtin_table.rs`, C23).
pub use super::builtin_table::BUILTINS;

/// The built-in with pi-ai id `id`.
pub fn builtin(id: &str) -> Option<&'static BuiltinProvider> {
    BUILTINS.iter().find(|b| b.id == id)
}

/// The table in the shape of Task 1's fixture: `[{id, name, origin, env, apis}]` from each
/// row's `api_key` method, in table order.
pub fn table_json() -> Value {
    Value::Array(
        BUILTINS
            .iter()
            .filter_map(|b| {
                let m = b.api_key()?;
                Some(json!({
                    "id": b.id,
                    "name": b.name,
                    "origin": m.origin,
                    "env": m.env,
                    "apis": m.apis,
                }))
            })
            .collect(),
    )
}
