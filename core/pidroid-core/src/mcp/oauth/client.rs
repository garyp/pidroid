//! Client identity (design "Client identity", D1–D3): which `client_id` a sign-in presents to the
//! authorization server, in the order of `SPEC/client-registration.mdx` L13–L18. A client id the
//! user entered; else PiDroid's Client ID Metadata Document, only when the server sends `iss`
//! (Approaches 2); else a stored DCR client of the same issuer and port (`PMO/loopback.js`
//! L9–L36); else Dynamic Client Registration (`PMO/flow.js` L126–L143); else the user must enter a
//! client id. Every client is public: a `client_secret` is never kept (D3).

use serde_json::{json, Value};
use url::Url;

use super::discovery::{Discovered, SignInFail};
use super::meta::{McpMeta, Registration};
use crate::egress::auth_http::{AuthBody, DiscoveredHttp};
use crate::mcp::config::valid_client_id;

/// The client a sign-in uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientChoice {
    pub client_id: String,
    pub registration: Registration,
    /// The exact redirect URI of the authorization and token requests.
    pub redirect_uri: String,
}

/// The loopback redirect URI on `port`.
fn loopback(port: u16) -> String {
    format!("http://127.0.0.1:{port}/callback")
}

/// The port of `stored`'s redirect URI when it is a DCR client of `issuer` (identical strings)
/// whose redirect URI is the loopback form; the sign-in binds it again to reuse the client.
pub fn reusable_port(stored: Option<&McpMeta>, issuer: &str) -> Option<u16> {
    let s = stored.filter(|s| s.registration == Registration::Dcr && s.issuer == issuer)?;
    let port: u16 = s
        .redirect_uri
        .strip_prefix("http://127.0.0.1:")?
        .strip_suffix("/callback")?
        .parse()
        .ok()?;
    // `parse` takes a `+`; only the URI this module writes counts.
    (port != 0 && loopback(port) == s.redirect_uri).then_some(port)
}

/// Picks the client for a sign-in that listens on `port`, registering one (DCR) through `http`,
/// discovery's own instance (preflight F30), when nothing else applies.
pub async fn choose_client(
    http: &DiscoveredHttp,
    d: &Discovered,
    preset: Option<&str>,
    cimd_url: Option<&str>,
    stored: Option<&McpMeta>,
    port: u16,
) -> Result<ClientChoice, SignInFail> {
    let redirect_uri = loopback(port);
    let choice = |client_id: &str, registration| ClientChoice {
        client_id: client_id.to_owned(),
        registration,
        redirect_uri: redirect_uri.clone(),
    };
    // 1. Pre-registered (D2): a public client on any loopback port.
    if let Some(id) = preset.filter(|p| !p.is_empty()) {
        return Ok(choice(id, Registration::Preset));
    }
    // 2. CIMD: pi's two checks, plus `iss` (Approaches 2b: one public client id needs it).
    let m = &d.metadata;
    let public = m
        .token_auth_methods
        .as_ref()
        .is_some_and(|a| a.iter().any(|a| a == "none"));
    if let Some(url) = cimd_url.filter(|u| !u.is_empty()) {
        if m.cimd_supported && public && m.iss_supported {
            return Ok(choice(url, Registration::Cimd));
        }
    }
    // 3. A stored DCR client registered for this issuer with this port's redirect URI.
    if let Some(s) = stored.filter(|_| reusable_port(stored, &d.issuer) == Some(port)) {
        return Ok(choice(&s.client_id, Registration::Dcr));
    }
    // 4. DCR.
    let endpoint = m
        .registration_endpoint
        .as_ref()
        .ok_or(SignInFail::CannotRegister)?;
    let client_id = register(http, endpoint, &redirect_uri, d.scope.as_deref()).await?;
    Ok(choice(&client_id, Registration::Dcr))
}

/// The registration request's body (`PMO/flow.js` L14–L25, `PMO/provider.js` defaults), with
/// `application_type: "native"` for a loopback redirect.
fn registration_body(redirect_uri: &str, scope: Option<&str>) -> Value {
    let mut body = json!({
        "client_name": "PiDroid",
        "redirect_uris": [redirect_uri],
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
        "application_type": "native",
    });
    if let Some(scope) = scope {
        body["scope"] = json!(scope);
    }
    body
}

/// Registers a public client; its `client_id` (`PMO/types.js` `parseClientInformation`: a
/// non-empty string; PiDroid also holds it to the preset's rule, at most 256 visible ASCII
/// characters). Anything else in the answer, a `client_secret` included (D3), is dropped.
async fn register(
    http: &DiscoveredHttp,
    endpoint: &Url,
    redirect_uri: &str,
    scope: Option<&str>,
) -> Result<String, SignInFail> {
    let answer = http
        .post(
            endpoint.as_str(),
            AuthBody::Json(registration_body(redirect_uri, scope)),
        )
        .await?;
    let body: Option<Value> = serde_json::from_slice(&answer.body).ok();
    if !(200..=299).contains(&answer.status) {
        // RFC 7591 §3.2.2: a 400 names an `error` code. Shown only in 2h's shape
        // (`signin/exchange.rs` `parse`): `[a-z_]{1,64}`, so the server writes no other text.
        let code = body
            .as_ref()
            .filter(|_| matches!(answer.status, 400 | 401))
            .and_then(|b| b.get("error"))
            .and_then(Value::as_str)
            .filter(|c| (1..=64).contains(&c.len()))
            .filter(|c| c.bytes().all(|b| b == b'_' || b.is_ascii_lowercase()));
        return Err(match code {
            Some(code) => SignInFail::Answered {
                host: endpoint.host_str().unwrap_or_default().to_owned(),
                code: code.to_owned(),
            },
            None => SignInFail::Http(answer.status),
        });
    }
    // The issued id reaches the credential's `meta` and Settings: the preset's rule (D2).
    body.as_ref()
        .and_then(|b| b.get("client_id"))
        .and_then(Value::as_str)
        .filter(|id| valid_client_id(id))
        .map(str::to_owned)
        .ok_or(SignInFail::NotUnderstood)
}
