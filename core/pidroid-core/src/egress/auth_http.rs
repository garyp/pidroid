//! The sign-in HTTP client (plan 2h Task 5, spec C15): one POST to a provider's token endpoint.
//!
//! It is not the runtime's `fetch`: tokens and codes are built in Rust and never reach JS. It
//! follows no redirect, reaches only the origins of the built-in OAuth methods
//! ([`auth_origins`]), uses the SSRF-filtering resolver, times out after 30 s in total and reads
//! at most 64 KiB. It sets `accept` and `content-type` and no other identity header, so no user
//! agent beyond reqwest's own. It is not metered, and it takes no audit sink: callers audit
//! through the current `PolicyStore` (F2). Poll it only on the core runtime (Decision 2, F3).
//!
//! [`AuthHttp::discovered`] (Phase 5 design "Auth requests and SSRF", D9) is the MCP sign-in's
//! client: GETs and POSTs to origins found at runtime, each one [`DiscoveredHttp::allow`]ed first,
//! https only, public addresses only (the strict resolver, IP literals checked), 15 s per request
//! and one budget per instance. Discovery and registration share an instance; the exchange and
//! each refresh get their own (preflight F30).

use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use reqwest::header::{HeaderName, HeaderValue, ACCEPT, CONTENT_TYPE};
use url::Url;
use zeroize::Zeroizing;

use super::{client, is_blocked, rewrites, secrets, ssrf, tls_config, SsrfBlockedError};
use crate::providers::auth_origins;
use crate::providers::oauth::EXCHANGE_TIMEOUT;

/// The largest answer read; a bigger one is [`AuthHttpError::TooLarge`] (Decision 2).
pub const MAX_ANSWER: usize = 64 * 1024;

/// One MCP sign-in request's timeout (pi-mcp's `OAUTH_REQUEST_TIMEOUT_MS`).
pub const MCP_REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

/// The time all of one [`DiscoveredHttp`]'s requests may take together.
pub const MCP_BUDGET: Duration = Duration::from_secs(60);

/// The MCP protocol version sent on discovery requests (P1).
pub const MCP_PROTOCOL_VERSION: &str = "2025-11-25";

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
    /// Not https, or a private address (an IP literal or what the name resolves to). The
    /// caller names the server first: `<server> points to an address PiDroid does not contact`.
    #[error("points to an address PiDroid does not contact")]
    NotPublic,
}

pub struct AuthHttp {
    client: reqwest::Client,
    /// The strict resolver's client: every blocked address dropped, `localhost` included.
    strict: reqwest::Client,
    /// Unfiltered: only for a local-network server's own origin (D9).
    open: reqwest::Client,
    rewrites: std::collections::HashMap<String, url::Url>,
    allowed: Vec<String>,
    timeout: Duration,
    mcp_request_timeout: Duration,
    mcp_budget: Duration,
}

/// Whom a [`DiscoveredHttp`] works for: the MCP server's origin and its "On my local network"
/// flag.
#[derive(Debug, Clone)]
pub struct AuthScope {
    pub server_origin: String,
    pub local_network: bool,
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
        #[allow(deprecated)] // ring has no post-quantum key exchange; see rustls 0.23.48
        let _ = rustls::crypto::ring::default_provider().install_default();
        let tls = tls_config();
        let strict = ssrf::SsrfResolver::strict(dns_overrides.clone());
        let resolver = ssrf::SsrfResolver::new(dns_overrides);
        Self {
            client: client(&tls, &resolver, None).expect("auth HTTP client"),
            strict: client(&tls, &strict, None).expect("auth HTTP client"),
            open: client(&tls, &strict.unfiltered(), None).expect("auth HTTP client"),
            rewrites: rewrites(origin_rewrites),
            allowed: auth_origins()
                .iter()
                .filter_map(|o| secrets::normalize_origin(o))
                .collect(),
            timeout: EXCHANGE_TIMEOUT,
            mcp_request_timeout: MCP_REQUEST_TIMEOUT,
            mcp_budget: MCP_BUDGET,
        }
    }

    /// A client for one MCP sign-in phase or one refresh: no origin is allowed until
    /// [`DiscoveredHttp::allow`]ed, and its 60 s budget starts now.
    pub fn discovered(self: &Arc<Self>, scope: AuthScope) -> DiscoveredHttp {
        DiscoveredHttp {
            http: self.clone(),
            server_origin: secrets::normalize_origin(&scope.server_origin),
            local_network: scope.local_network,
            allowed: Vec::new(),
            deadline: Instant::now() + self.mcp_budget,
        }
    }

    /// Test-only: a shorter total timeout (F13).
    #[cfg(feature = "test-hooks")]
    #[must_use]
    pub fn with_timeout(mut self, d: Duration) -> Self {
        self.timeout = d;
        self
    }

    /// Test-only: shorter [`DiscoveredHttp`] timeouts, per request and for the whole budget.
    #[cfg(feature = "test-hooks")]
    #[must_use]
    pub fn with_mcp_timeouts(mut self, per_request: Duration, budget: Duration) -> Self {
        self.mcp_request_timeout = per_request;
        self.mcp_budget = budget;
        self
    }

    /// `url` with its origin rewritten (test-hooks only), path and query kept.
    fn target(&self, origin: &str, parsed: Url) -> Url {
        match self.rewrites.get(origin) {
            Some(to) => {
                let mut t = to.clone();
                t.set_path(parsed.path());
                t.set_query(parsed.query());
                t
            }
            None => parsed,
        }
    }

    /// POSTs `body` to `url`, which must be on an auth origin (rewrites apply after the check).
    /// A 3xx comes back as an answer; it is never followed.
    pub async fn post(&self, url: &str, body: AuthBody) -> Result<AuthAnswer, AuthHttpError> {
        let parsed = url::Url::parse(url).map_err(|_| AuthHttpError::OriginNotAllowed)?;
        let origin = secrets::normalize_origin(url).ok_or(AuthHttpError::OriginNotAllowed)?;
        if !self.allowed.contains(&origin) {
            return Err(AuthHttpError::OriginNotAllowed);
        }
        let target = self.target(&origin, parsed);
        let (content_type, bytes) = encode(body)?;
        let req = self
            .client
            .post(target)
            .timeout(self.timeout)
            .header(CONTENT_TYPE, HeaderValue::from_static(content_type))
            .body(bytes.to_vec());
        send(req, classify).await
    }
}

/// [`AuthHttp::discovered`]'s client: see the module doc. Each request checks, in order: https
/// and no userinfo ([`AuthHttpError::NotPublic`]), an allowed origin ([`AuthHttpError::OriginNotAllowed`]), a
/// blocked IP-literal host (`NotPublic`) and the budget left ([`AuthHttpError::Timeout`]). Then
/// the test-hooks rewrites apply and it sends: no redirect followed (a 3xx is an answer), at most
/// 15 s, at most 64 KiB read, no credential, cookie or user agent.
pub struct DiscoveredHttp {
    http: Arc<AuthHttp>,
    /// `None` when the scope's origin does not parse: then no origin is the server's.
    server_origin: Option<String>,
    local_network: bool,
    allowed: Vec<String>,
    deadline: Instant,
}

impl std::fmt::Debug for DiscoveredHttp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DiscoveredHttp")
            .field("server_origin", &self.server_origin)
            .field("local_network", &self.local_network)
            .field("allowed", &self.allowed)
            .finish_non_exhaustive()
    }
}

impl DiscoveredHttp {
    /// Allows requests to `url`'s origin (scheme, host and port), whatever its path.
    pub fn allow(&mut self, url: &Url) {
        if let Some(origin) = super::origin_of(url) {
            if !self.allowed.contains(&origin) {
                self.allowed.push(origin);
            }
        }
    }

    /// GETs `url`, with `Accept: application/json` and `MCP-Protocol-Version` (P1).
    pub async fn get_json(&self, url: &str) -> Result<AuthAnswer, AuthHttpError> {
        let (client, target, timeout) = self.check(url)?;
        let req = client.get(target).timeout(timeout).header(
            HeaderName::from_static("mcp-protocol-version"),
            HeaderValue::from_static(MCP_PROTOCOL_VERSION),
        );
        send(req, classify_discovered).await
    }

    /// POSTs `body` to `url`.
    pub async fn post(&self, url: &str, body: AuthBody) -> Result<AuthAnswer, AuthHttpError> {
        let (client, target, timeout) = self.check(url)?;
        let (content_type, bytes) = encode(body)?;
        let req = client
            .post(target)
            .timeout(timeout)
            .header(CONTENT_TYPE, HeaderValue::from_static(content_type))
            .body(bytes.to_vec());
        send(req, classify_discovered).await
    }

    /// The checks, in order; then the client, the (rewritten) target and the time it may take.
    fn check(&self, url: &str) -> Result<(&reqwest::Client, Url, Duration), AuthHttpError> {
        let parsed = Url::parse(url).map_err(|_| AuthHttpError::OriginNotAllowed)?;
        // Userinfo would become an `Authorization: Basic` header that the URL's author chose.
        if parsed.scheme() != "https" || has_userinfo(&parsed) {
            return Err(AuthHttpError::NotPublic);
        }
        let origin = super::origin_of(&parsed).ok_or(AuthHttpError::OriginNotAllowed)?;
        if !self.allowed.contains(&origin) {
            return Err(AuthHttpError::OriginNotAllowed);
        }
        // D9: the local-network flag lifts the address filter for the server's own origin only.
        let open = self.local_network && self.server_origin.as_deref() == Some(origin.as_str());
        let literal = match parsed.host() {
            Some(url::Host::Ipv4(ip)) => Some(IpAddr::V4(ip)),
            Some(url::Host::Ipv6(ip)) => Some(IpAddr::V6(ip)),
            _ => None,
        };
        if !open && literal.is_some_and(is_blocked) {
            return Err(AuthHttpError::NotPublic);
        }
        let left = self
            .deadline
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or(AuthHttpError::Timeout)?;
        let client = if open {
            &self.http.open
        } else {
            &self.http.strict
        };
        let timeout = left.min(self.http.mcp_request_timeout);
        Ok((client, self.http.target(&origin, parsed), timeout))
    }
}

/// Whether `url` carries a user name or password (`user:pass@`).
pub fn has_userinfo(url: &Url) -> bool {
    !url.username().is_empty() || url.password().is_some()
}

/// A body's content type and bytes.
fn encode(body: AuthBody) -> Result<(&'static str, Zeroizing<Vec<u8>>), AuthHttpError> {
    Ok(match body {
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
    })
}

/// Sends `req` with `Accept: application/json` and reads at most [`MAX_ANSWER`].
async fn send(
    req: reqwest::RequestBuilder,
    classify: fn(reqwest::Error) -> AuthHttpError,
) -> Result<AuthAnswer, AuthHttpError> {
    let mut resp = req
        .header(ACCEPT, HeaderValue::from_static("application/json"))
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

fn classify(e: reqwest::Error) -> AuthHttpError {
    if e.is_timeout() {
        AuthHttpError::Timeout
    } else {
        AuthHttpError::Network
    }
}

/// [`classify`], and a name the strict resolver refused is [`AuthHttpError::NotPublic`].
fn classify_discovered(e: reqwest::Error) -> AuthHttpError {
    let mut cur: Option<&(dyn std::error::Error + 'static)> = Some(&e);
    while let Some(s) = cur {
        if s.is::<SsrfBlockedError>() {
            return AuthHttpError::NotPublic;
        }
        cur = s.source();
    }
    classify(e)
}
