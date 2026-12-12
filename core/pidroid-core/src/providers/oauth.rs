//! The OAuth sign-in methods the built-in table lists (plan 2h Task 1, spec C20).
//!
//! Each constant is one sign-in, taken from pi-ai 1.8.0's own flow; `OA/` is
//! `runtime-js/node_modules/@earendil-works/pi-ai/dist/auth/oauth/`. Where a token or key may go
//! comes only from here (anti-goal: a destination from runtime or server data).
//! `runtime-js/test/oauth-parity.test.mjs` checks the strings and numbers against upstream.
//! `scripts/builtin-overrides.json` names which row lists which constant.

use std::time::Duration;

use super::builtin::{OAuthFlow, OAuthMethod, OAuthResult, Redirect, RedirectPort, TokenBody};

/// The client id of Sign in with ChatGPT: the build's `PIDROID_OPENAI_SIWC_CLIENT_ID`, else
/// upstream's dynamic-registration id. `OA/openai-chatgpt.js` L13. Compiled in only with
/// `test-hooks` or a non-empty client id (`build.rs` sets `pidroid_siwc`; Decision 17, F17).
#[cfg(any(feature = "test-hooks", pidroid_siwc))]
pub const SIWC_CLIENT_ID: &str = match option_env!("PIDROID_OPENAI_SIWC_CLIENT_ID") {
    Some(v) if !v.is_empty() => v,
    _ => "dynamic_agent_client",
};

/// OpenRouter: the code becomes a permanent key (`Key`).
pub const OPENROUTER_OAUTH: OAuthMethod = OAuthMethod {
    id: "openrouter_oauth",
    label: "Sign in with OpenRouter",
    flow: OAuthFlow::AuthCodePkce,
    result: OAuthResult::Key,
    client_id: None,
    // OA/openrouter.js L16
    authorize_url: "https://openrouter.ai/auth",
    // OA/openrouter.js L17
    token_url: "https://openrouter.ai/api/v1/auth/keys",
    scopes: &[],
    required_scope: None,
    extra_params: &[],
    resource: None,
    // OA/openrouter.js L65 (the exchange posts JSON)
    token_body: TokenBody::Json,
    // OA/openrouter.js L110 (`/oauth/callback/${crypto.randomUUID()}` on an ephemeral port)
    redirect: Redirect {
        port: RedirectPort::Any,
        path: "/oauth/callback/",
        random_suffix: true,
    },
    origins: &["https://openrouter.ai"],
    // The OpenRouter row's preset slots, in API order (Decision 11).
    auths: &[("x-api-key", ""), ("authorization", "Bearer ")],
};

/// Sign in with ChatGPT: access and refresh tokens (`Tokens`) used directly at api.openai.com.
/// Under the same `cfg` as [`SIWC_CLIENT_ID`]; `gen-builtins.mjs` copies it onto the table entry.
#[cfg(any(feature = "test-hooks", pidroid_siwc))]
pub const CHATGPT: OAuthMethod = OAuthMethod {
    id: "chatgpt",
    label: "Sign in with ChatGPT",
    flow: OAuthFlow::AuthCodePkce,
    result: OAuthResult::Tokens,
    client_id: Some(SIWC_CLIENT_ID),
    // OA/openai-chatgpt.js L16
    authorize_url: "https://auth.openai.com/api/accounts/authorize",
    // OA/openai-chatgpt.js L17
    token_url: "https://auth.openai.com/api/accounts/oauth/token",
    // OA/openai-chatgpt.js L23-24 (`SCOPE` with `DIRECT_TOKEN_SCOPE` expanded)
    scopes: &[
        "openid",
        "profile",
        "email",
        "offline_access",
        "resource.invoke",
        "chatgpt.tokens.use.direct",
    ],
    // OA/openai-chatgpt.js L23
    required_scope: Some("chatgpt.tokens.use.direct"),
    // OA/openai-chatgpt.js L14 sends "Pi"; PiDroid never claims another product's identity.
    extra_params: &[("agent_name_hint", "PiDroid")],
    // OA/openai-chatgpt.js L18
    resource: Some("https://api.openai.com/v1"),
    token_body: TokenBody::Form,
    // OA/openai-chatgpt.js L20-22
    redirect: Redirect {
        port: RedirectPort::Fixed(1455),
        path: "/auth/callback",
        random_suffix: false,
    },
    origins: &["https://api.openai.com"],
    auths: &[("authorization", "Bearer ")],
};

/// How long a sign-in waits for the browser. `OA/openrouter.js` L18 (`5 * 60 * 1000`).
pub const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(300);
/// The token exchange and refresh timeout. `OA/openrouter.js` L19 (`30_000`).
pub const EXCHANGE_TIMEOUT: Duration = Duration::from_secs(30);
/// A token is renewed this long before its stored expiry.
pub const REFRESH_MARGIN_MS: i64 = 300_000;
/// After a network failure, timeout or 5xx, a provider's refresh waits this long.
pub const REFRESH_BACKOFF: Duration = Duration::from_secs(30);
/// PKCE verifier bytes. `OA/pkce.js` L21.
pub const PKCE_BYTES: usize = 32;
/// The PKCE challenge method. `OA/openrouter.js` L120, `OA/openai-chatgpt.js` L215.
pub const CODE_CHALLENGE_METHOD: &str = "S256";

#[cfg(test)]
mod tests {
    /// Rust compiles Sign in with ChatGPT out of a build with neither `test-hooks` nor
    /// `PIDROID_OPENAI_SIWC_CLIENT_ID` (Decision 17, F17): the OpenAI row lists no sign-in.
    #[cfg(not(any(feature = "test-hooks", pidroid_siwc)))]
    #[test]
    fn chatgpt_absent_without_client_id() {
        use crate::providers::{builtin, AuthMethod};
        let openai = builtin("openai").unwrap();
        assert!(
            openai
                .auth_methods
                .iter()
                .all(|m| !matches!(m, AuthMethod::OAuth(o) if o.id == "chatgpt")),
            "the OpenAI row lists Sign in with ChatGPT"
        );
        assert!(openai
            .auth_methods
            .iter()
            .any(|m| matches!(m, AuthMethod::ApiKey(_))));
    }
}
