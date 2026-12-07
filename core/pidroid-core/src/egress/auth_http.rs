//! The sign-in HTTP client (plan 2h Task 5, spec C15): one POST to a provider's token endpoint.
//!
//! It is not the runtime's `fetch`: tokens and codes are built in Rust and never reach JS. It
//! follows no redirect, reaches only the origins of the built-in OAuth methods
//! ([`auth_origins`]), uses the SSRF-filtering resolver, times out after 30 s in total and reads
//! at most 64 KiB. It sets `accept` and `content-type` and no other identity header, so no user
//! agent beyond reqwest's own. It is not metered, and it takes no audit sink: callers audit
//! through the current `PolicyStore` (F2). Poll it only on the core runtime (Decision 2, F3).

use std::net::IpAddr;
use std::time::Duration;

use reqwest::header::{HeaderValue, ACCEPT, CONTENT_TYPE};
use zeroize::Zeroizing;

use super::{client, rewrites, secrets, ssrf, tls_config};
use crate::providers::auth_origins;
use crate::providers::oauth::EXCHANGE_TIMEOUT;

/// The largest answer read; a bigger one is [`AuthHttpError::TooLarge`] (Decision 2).
pub const MAX_ANSWER: usize = 64 * 1024;

/// A request body, encoded here because the workspace's reqwest has no `form` or `json` feature.
pub enum AuthBody {
    /// `application/x-www-form-urlencoded`.
    Form(Vec<(&'static str, String)>),
    /// `application/json`.
    Json(serde_json::Value),
}

impl std::fmt::Debug for AuthBody {
    // The body holds codes, verifiers and refresh tokens.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AuthBody(<redacted>)")
    }
}

/// A status and its body, which may hold tokens.
pub struct AuthAnswer {
    pub status: u16,
    pub body: Zeroizing<Vec<u8>>,
}

impl std::fmt::Debug for AuthAnswer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuthAnswer")
            .field("status", &self.status)
            .field("body", &"<redacted>")
            .finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AuthHttpError {
    #[error("the address is not an auth server")]
    OriginNotAllowed,
    #[error("timed out")]
    Timeout,
    #[error("the network failed")]
    Network,
    /// The answer passed 64 KiB.
    #[error("the answer was not understood")]
    TooLarge,
}

pub struct AuthHttp {
    client: reqwest::Client,
    rewrites: std::collections::HashMap<String, url::Url>,
    allowed: Vec<String>,
    timeout: Duration,
}

impl AuthHttp {
    /// `origin_rewrites` and `dns_overrides` are test-only and ignored (with an error log)
    /// unless built with `test-hooks`.
    ///
    /// # Panics
    /// If the HTTP client cannot be built.
    pub fn new(
        origin_rewrites: Vec<(String, String)>,
        dns_overrides: Vec<(String, IpAddr)>,
    ) -> Self {
        // Ignore the error: a provider may already be installed.
        let _ = rustls::crypto::ring::default_provider().install_default();
        let resolver = ssrf::SsrfResolver::new(dns_overrides);
        Self {
            client: client(&tls_config(), &resolver, None).expect("auth HTTP client"),
            rewrites: rewrites(origin_rewrites),
            allowed: auth_origins()
                .iter()
                .filter_map(|o| secrets::normalize_origin(o))
                .collect(),
            timeout: EXCHANGE_TIMEOUT,
        }
    }

    /// Test-only: a shorter total timeout (F13).
    #[cfg(feature = "test-hooks")]
    #[must_use]
    pub fn with_timeout(mut self, d: Duration) -> Self {
        self.timeout = d;
        self
    }

    /// POSTs `body` to `url`, which must be on an auth origin (rewrites apply after the check).
    /// A 3xx comes back as an answer; it is never followed.
    pub async fn post(&self, url: &str, body: AuthBody) -> Result<AuthAnswer, AuthHttpError> {
        let parsed = url::Url::parse(url).map_err(|_| AuthHttpError::OriginNotAllowed)?;
        let origin = secrets::normalize_origin(url).ok_or(AuthHttpError::OriginNotAllowed)?;
        if !self.allowed.contains(&origin) {
            return Err(AuthHttpError::OriginNotAllowed);
        }
        let target = match self.rewrites.get(&origin) {
            Some(to) => {
                let mut t = to.clone();
                t.set_path(parsed.path());
                t.set_query(parsed.query());
                t
            }
            None => parsed,
        };
        let (content_type, bytes) = match body {
            AuthBody::Form(pairs) => {
                let mut ser = form_urlencoded::Serializer::new(String::new());
                for (k, v) in &pairs {
                    ser.append_pair(k, v);
                }
                (
                    "application/x-www-form-urlencoded",
                    Zeroizing::new(ser.finish().into_bytes()),
                )
            }
            AuthBody::Json(v) => (
                "application/json",
                Zeroizing::new(serde_json::to_vec(&v).map_err(|_| AuthHttpError::Network)?),
            ),
        };
        let mut resp = self
            .client
            .post(target)
            .timeout(self.timeout)
            .header(ACCEPT, HeaderValue::from_static("application/json"))
            .header(CONTENT_TYPE, HeaderValue::from_static(content_type))
            .body(bytes.to_vec())
            .send()
            .await
            .map_err(classify)?;
        let status = resp.status().as_u16();
        let mut out = Zeroizing::new(Vec::new());
        while let Some(chunk) = resp.chunk().await.map_err(classify)? {
            if out.len() + chunk.len() > MAX_ANSWER {
                return Err(AuthHttpError::TooLarge);
            }
            out.extend_from_slice(&chunk);
        }
        Ok(AuthAnswer { status, body: out })
    }
}

fn classify(e: reqwest::Error) -> AuthHttpError {
    if e.is_timeout() {
        AuthHttpError::Timeout
    } else {
        AuthHttpError::Network
    }
}
