//! The token requests of a sign-in (plan 2h Task 5, spec C15): the OpenRouter key exchange, the
//! ChatGPT code exchange and the ChatGPT refresh. Request shapes and answer checks follow
//! pi-ai 1.8.0 (`OA/` is `runtime-js/node_modules/@earendil-works/pi-ai/dist/auth/oauth/`).
//!
//! An error never carries body text: only a status, or an OAuth `error` code matching
//! `[a-z_]{1,64}`.

use serde::Deserialize;
use zeroize::Zeroizing;

use crate::egress::auth_http::{AuthAnswer, AuthBody, AuthHttp, AuthHttpError};
use crate::providers::builtin::OAuthMethod;
use crate::providers::custom::check_key;

/// The tokens of a ChatGPT sign-in or refresh.
pub struct TokenAnswer {
    pub access: Zeroizing<String>,
    /// `None` when a refresh answer keeps the old refresh token.
    pub refresh: Option<Zeroizing<String>>,
    pub expires_in: i64,
    pub scopes: Vec<String>,
}

impl std::fmt::Debug for TokenAnswer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TokenAnswer")
            .field("access", &"<redacted>")
            .field("refresh", &self.refresh.as_ref().map(|_| "<redacted>"))
            .field("expires_in", &self.expires_in)
            .field("scopes", &self.scopes)
            .finish()
    }
}

/// The key of an OpenRouter sign-in.
pub struct KeyAnswer {
    pub key: Zeroizing<String>,
}

impl std::fmt::Debug for KeyAnswer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KeyAnswer")
            .field("key", &"<redacted>")
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExchangeError {
    /// A 400 or 401 whose `error` is an OAuth code (`[a-z_]{1,64}`).
    Provider(String),
    /// Any other non-2xx status, a 3xx included.
    Http(u16),
    NotUnderstood,
    MissingScope,
    Net(AuthHttpError),
}

impl ExchangeError {
    /// The Copy reason after `Sign-in failed: `.
    pub fn reason(&self, provider: &str) -> String {
        match self {
            Self::Provider(code) => format!("{provider} answered {code}"),
            Self::Http(s) => format!("HTTP {s}"),
            Self::NotUnderstood => "the answer was not understood".into(),
            Self::MissingScope => "the plan lacks API access (chatgpt.tokens.use.direct)".into(),
            Self::Net(e) => e.to_string(),
        }
    }

    /// The provider rejected the code or refresh token itself: a 400 or 401 `invalid_grant`.
    pub fn is_invalid_grant(&self) -> bool {
        matches!(self, Self::Provider(c) if c == "invalid_grant")
    }
}

impl From<AuthHttpError> for ExchangeError {
    fn from(e: AuthHttpError) -> Self {
        Self::Net(e)
    }
}

/// `OA/openrouter.js` L63-67: the code and verifier as JSON.
pub async fn exchange_key(
    http: &AuthHttp,
    m: &OAuthMethod,
    code: &str,
    verifier: &str,
) -> Result<KeyAnswer, ExchangeError> {
    #[derive(Deserialize)]
    struct Raw {
        key: Option<Zeroizing<String>>,
    }
    let body = serde_json::json!({
        "code": code,
        "code_verifier": verifier,
        "code_challenge_method": crate::providers::oauth::CODE_CHALLENGE_METHOD,
    });
    let answer = http.post(m.token_url, AuthBody::Json(body)).await?;
    let raw: Raw = parse(answer)?;
    // OA/openrouter.js L97-99: `key` must be a non-empty string.
    let key = raw.key.ok_or(ExchangeError::NotUnderstood)?;
    check_key(&key).map_err(|_| ExchangeError::NotUnderstood)?;
    Ok(KeyAnswer { key })
}

/// `OA/openai-chatgpt.js` L158-169: the authorization code grant.
pub async fn exchange_tokens(
    http: &AuthHttp,
    m: &OAuthMethod,
    code: &str,
    verifier: &str,
    issued_client_id: &str,
    redirect_uri: &str,
) -> Result<TokenAnswer, ExchangeError> {
    let mut form = vec![
        ("grant_type", "authorization_code".to_string()),
        ("client_id", issued_client_id.to_string()),
        ("code", code.to_string()),
        ("code_verifier", verifier.to_string()),
        ("redirect_uri", redirect_uri.to_string()),
    ];
    if let Some(r) = m.resource {
        form.push(("resource", r.to_string()));
    }
    let answer = http.post(m.token_url, AuthBody::Form(form)).await?;
    let raw: RawTokens = parse(answer)?;
    // L170-173: an ID token must be present, though it is not used.
    if !present(&raw.id_token) {
        return Err(ExchangeError::NotUnderstood);
    }
    // L132-135: a refresh token is required at sign-in.
    if !present(&raw.refresh_token) {
        return Err(ExchangeError::NotUnderstood);
    }
    raw.into_answer(m)
}

/// `OA/openai-chatgpt.js` L174-184: the refresh grant. Unlike upstream (L134), a missing
/// `refresh_token` is allowed: the stored one stays (spec).
pub async fn refresh_tokens(
    http: &AuthHttp,
    m: &OAuthMethod,
    issued_client_id: &str,
    refresh: &str,
) -> Result<TokenAnswer, ExchangeError> {
    let mut form = vec![
        ("grant_type", "refresh_token".to_string()),
        ("client_id", issued_client_id.to_string()),
        ("refresh_token", refresh.to_string()),
    ];
    if let Some(r) = m.resource {
        form.push(("resource", r.to_string()));
    }
    let answer = http.post(m.token_url, AuthBody::Form(form)).await?;
    let raw: RawTokens = parse(answer)?;
    raw.into_answer(m)
}

#[derive(Deserialize)]
struct RawTokens {
    id_token: Option<Zeroizing<String>>,
    access_token: Option<Zeroizing<String>>,
    refresh_token: Option<Zeroizing<String>>,
    scope: Option<String>,
    expires_in: Option<f64>,
}

fn present(v: &Option<Zeroizing<String>>) -> bool {
    v.as_ref().is_some_and(|s| !s.trim().is_empty())
}

impl RawTokens {
    /// `OA/openai-chatgpt.js` L136-154, in its order: tokens, `expires_in`, then the scope.
    fn into_answer(self, m: &OAuthMethod) -> Result<TokenAnswer, ExchangeError> {
        if !present(&self.access_token) {
            return Err(ExchangeError::NotUnderstood);
        }
        let expires = self.expires_in.unwrap_or(0.0);
        if !expires.is_finite() || expires <= 0.0 {
            return Err(ExchangeError::NotUnderstood);
        }
        let scopes: Vec<String> = self
            .scope
            .as_deref()
            .unwrap_or("")
            .split_whitespace()
            .map(str::to_string)
            .collect();
        if let Some(req) = m.required_scope {
            if !scopes.iter().any(|s| s == req) {
                return Err(ExchangeError::MissingScope);
            }
        }
        Ok(TokenAnswer {
            access: self.access_token.ok_or(ExchangeError::NotUnderstood)?,
            refresh: self.refresh_token.filter(|r| !r.trim().is_empty()),
            expires_in: expires.ceil() as i64,
            scopes,
        })
    }
}

/// Maps a non-2xx answer to an error and parses a 2xx body as `T`.
fn parse<T: for<'de> Deserialize<'de>>(answer: AuthAnswer) -> Result<T, ExchangeError> {
    let AuthAnswer { status, body } = answer;
    if (200..300).contains(&status) {
        return serde_json::from_slice(&body).map_err(|_| ExchangeError::NotUnderstood);
    }
    if status == 400 || status == 401 {
        if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&body) {
            if let Some(code) = v.get("error").and_then(|e| e.as_str()) {
                if (1..=64).contains(&code.len())
                    && code.bytes().all(|b| b == b'_' || b.is_ascii_lowercase())
                {
                    return Err(ExchangeError::Provider(code.to_string()));
                }
            }
        }
    }
    Err(ExchangeError::Http(status))
}
