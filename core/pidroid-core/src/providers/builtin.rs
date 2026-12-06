//! The built-in provider table (spec "Built-in providers", C20, C21).
//!
//! The rows are the pi-ai provider factories Task 1 shipped
//! (`runtime-js/test/fixtures/providers/builtin-table.json`, which [`table_json`] must equal;
//! pi-ai 1.8.0 `dist/providers/*.js` for each row's env name and origin). Order is display order
//! only, alphabetical by name: no row is a default, a fallback or required (C21).
//!
//! Each row lists its ways to authenticate ([`AuthMethod`], C20). 2g ships only API keys;
//! [`OAuthMethod`] is the shape a later phase's sign-in fills in, and no row uses it yet.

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
    /// Where to get a key: plain text, never checked.
    pub key_hint: &'static str,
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

/// An OAuth sign-in (C20): defined for the formats, used by no row in 2g.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OAuthMethod {
    pub id: &'static str,
    pub label: &'static str,
    pub flow: OAuthFlow,
    pub authorize_url: &'static str,
    pub token_url: &'static str,
    pub client_id: &'static str,
    pub scopes: &'static [&'static str],
    pub redirect: &'static str,
    /// Where the access token goes and the route reaches.
    pub origins: &'static [&'static str],
    /// The `(header, prefix)` slots the token is sent in.
    pub auths: &'static [(&'static str, &'static str)],
}

impl ApiKeyMethod {
    /// The header slots of the key: the preset of each of [`Self::apis`] ([`ApiPreset`]), one
    /// per header, in API order. An API without a preset gives no slot (the table test checks
    /// every shipped API has one).
    pub fn auth_slots(&self) -> Vec<AuthSlot> {
        let mut slots: Vec<AuthSlot> = Vec::new();
        for slot in self.apis.iter().filter_map(|a| ApiPreset::from_api(a)).map(|p| p.slot()) {
            if !slots.iter().any(|s| s.header == slot.header) {
                slots.push(slot);
            }
        }
        slots
    }
}

impl BuiltinProvider {
    /// The row's API key method.
    pub fn api_key(&self) -> Option<&ApiKeyMethod> {
        self.auth_methods.iter().find_map(|m| match m {
            AuthMethod::ApiKey(k) => Some(k),
            AuthMethod::OAuth(_) => None,
        })
    }
}

/// The shipped built-ins, alphabetical by name.
pub const BUILTINS: &[BuiltinProvider] = &[
    BuiltinProvider {
        id: "anthropic",
        name: "Anthropic",
        key_hint: "console.anthropic.com",
        auth_methods: &[AuthMethod::ApiKey(ApiKeyMethod {
            apis: &["anthropic-messages"],
            origin: "https://api.anthropic.com",
            env: "ANTHROPIC_API_KEY",
        })],
    },
    BuiltinProvider {
        id: "groq",
        name: "Groq",
        key_hint: "console.groq.com",
        auth_methods: &[AuthMethod::ApiKey(ApiKeyMethod {
            apis: &["openai-completions"],
            origin: "https://api.groq.com",
            env: "GROQ_API_KEY",
        })],
    },
    BuiltinProvider {
        id: "mistral",
        name: "Mistral",
        key_hint: "console.mistral.ai",
        auth_methods: &[AuthMethod::ApiKey(ApiKeyMethod {
            apis: &["mistral-conversations"],
            origin: "https://api.mistral.ai",
            env: "MISTRAL_API_KEY",
        })],
    },
    BuiltinProvider {
        id: "openai",
        name: "OpenAI",
        key_hint: "platform.openai.com",
        auth_methods: &[AuthMethod::ApiKey(ApiKeyMethod {
            apis: &["openai-responses"],
            origin: "https://api.openai.com",
            env: "OPENAI_API_KEY",
        })],
    },
    BuiltinProvider {
        id: "openrouter",
        name: "OpenRouter",
        key_hint: "openrouter.ai/keys",
        auth_methods: &[AuthMethod::ApiKey(ApiKeyMethod {
            apis: &["anthropic-messages", "openai-completions"],
            origin: "https://openrouter.ai",
            env: "OPENROUTER_API_KEY",
        })],
    },
    BuiltinProvider {
        id: "xai",
        name: "xAI",
        key_hint: "console.x.ai",
        auth_methods: &[AuthMethod::ApiKey(ApiKeyMethod {
            apis: &["openai-responses"],
            origin: "https://api.x.ai",
            env: "XAI_API_KEY",
        })],
    },
];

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
