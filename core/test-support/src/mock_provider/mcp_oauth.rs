//! The mock MCP authorization server and the OAuth-protected MCP endpoints (Phase 5 Task 1), on the
//! mock's one origin: the debug core (test-hooks) rewrites both `https://mcp.test` (the protected
//! resource) and `https://as.test` (its authorization server) to it, so every path below answers
//! on either name.
//!
//! - `GET /.well-known/oauth-protected-resource/<resource>` and `/.well-known/oauth-protected-resource`
//!   (RFC 9728), per [`Prm`].
//! - The AS metadata (RFC 8414 and OpenID Connect Discovery), per [`Meta`] and
//!   [`McpOAuthConfig::issuer_path`]: only the configured mode's one URL answers.
//! - `POST /oauth/register` (RFC 7591 DCR), `GET /oauth/authorize` (an `Allow` page whose link
//!   carries `code`, `state` and, per [`Iss`], `iss`, RFC 9207) and `POST /oauth/token` (the
//!   `authorization_code` exchange with PKCE S256, `resource` (RFC 8707), `client_id` and the
//!   exact `redirect_uri` checked; the rotating `refresh_token` grant).
//! - `/mcp-oauth` and `/mcp-oauth-2` ([`RESOURCES`]): `/mcp`'s MCP answers (`echo`, `add_note`)
//!   for a request carrying a live access token issued for that resource; 401 with a `Bearer`
//!   challenge otherwise.
//! - Edge routes for the sign-in client's own tests: `GET /oauth/test/redirect` (a 302),
//!   `/oauth/test/big` (a 65 KiB answer) and `/oauth/test/stall?ms=<n>` (answers `{}` after `n` ms,
//!   default 10 s).
//!
//! Every token is an obvious fake (`mcp-access-<n>`, `mcp-refresh-<n>`, `mcp-client-<n>`).
//! Failures are scripted with [`McpOAuthArm`]; [`McpOAuthCounts`] records what the client sent.
use super::oauth::{enc, params, s256, with_query};
use super::{mcp, reply, Resp, State};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

/// The protected resources' paths. Each one's resource is `https://mcp.test<path>`; the second
/// shares the first's authorization server (two servers, one AS).
pub const RESOURCES: [&str; 2] = ["/mcp-oauth", "/mcp-oauth-2"];
/// The protected resources' origin, as the client names it.
const RESOURCE_ORIGIN: &str = "https://mcp.test";
/// A client id the authorize page and the token route accept with any redirect URI (a "preset"
/// client id the user typed).
pub const MCP_PRESET_CLIENT_ID: &str = "pidroid-mcp-preset";
const JSON: &str = "application/json";
const PRM_ROOT: &str = "/.well-known/oauth-protected-resource";
const OAUTH_AS: &str = "/.well-known/oauth-authorization-server";
const OIDC: &str = "/.well-known/openid-configuration";
/// The size of the oversized answers ([`McpOAuthConfig::oversize_prm`], `/oauth/test/big`): over
/// the sign-in client's 64 KiB cap.
const OVERSIZE: usize = 65 * 1024;
/// `/oauth/test/stall`'s default pause.
const STALL_DEFAULT_MS: u64 = 10_000;

/// Where the protected-resource metadata answers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Prm {
    /// At `/.well-known/oauth-protected-resource/<resource path>` only.
    AtPath,
    /// At `/.well-known/oauth-protected-resource` only (naming `/mcp-oauth`).
    AtRoot,
    /// Nowhere: every PRM URL is 404.
    None,
    /// At the path URL, as a 200 whose body is not JSON.
    Garbage,
}

/// Which AS metadata URL answers, for an issuer `https://as.test<p>`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Meta {
    /// `/.well-known/oauth-authorization-server<p>` (RFC 8414 path insertion).
    Rfc8414,
    /// `/.well-known/openid-configuration<p>` (path insertion).
    Oidc,
    /// `<p>/.well-known/openid-configuration` (OIDC Discovery's own, appended).
    OidcAppend,
}

/// The `iss` of the authorization response (RFC 9207).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Iss {
    /// The issuer, and the metadata says it is sent.
    On,
    /// None, and the metadata says none is sent.
    Off,
    /// `https://evil.test`, while the metadata says the issuer is sent.
    Wrong,
}

/// How the mock AS and its protected resources behave
/// ([`MockProvider::configure_mcp_oauth`](super::MockProvider::configure_mcp_oauth)).
#[derive(Debug, Clone)]
pub struct McpOAuthConfig {
    pub prm: Prm,
    /// The issuer's path (`Some("/t")`: issuer `https://as.test/t`); `None`: no path.
    pub issuer_path: Option<String>,
    pub metadata: Meta,
    pub iss: Iss,
    /// `client_id_metadata_document_supported`; the authorize page then also takes an `https://`
    /// client id (the CIMD URL) as is.
    pub cimd: bool,
    /// A `registration_endpoint`; `false`: none, and `POST /oauth/register` is 404.
    pub dcr: bool,
    /// `code_challenge_methods_supported`; `None`: absent.
    pub pkce: Option<Vec<String>>,
    /// The PRM's and the metadata's `scopes_supported`, and the granted scope when the authorize
    /// request names none.
    pub scopes_supported: Vec<String>,
    /// A `scope="…"` in the resources' 401 challenge.
    pub challenge_scope: Option<String>,
    /// A `resource_metadata="…"` in the resources' 401 challenge.
    pub challenge_resource_metadata: bool,
    /// The AS's origin: the PRM's `authorization_servers` (with `issuer_path`), the metadata's
    /// `issuer` and its endpoints. `https://mcp.test` makes the resource its own AS.
    pub as_origin: String,
    /// The metadata's `issuer` alone (e.g. `https://as.test/`, against a listed `https://as.test`).
    pub issuer_override: Option<String>,
    /// The PRM's `authorization_servers` alone.
    pub authorization_servers_override: Option<Vec<String>>,
    /// The metadata's `token_endpoint` alone (e.g. an `http://` one).
    pub token_endpoint_override: Option<String>,
    /// The metadata's `authorization_endpoint` alone (e.g. on another host, with a port).
    pub authorization_endpoint_override: Option<String>,
    /// The PRM's `resource` alone (a resource that is not the server's).
    pub prm_resource_override: Option<String>,
    /// The PRM answer is padded to 65 KiB (still JSON).
    pub oversize_prm: bool,
    /// The AS metadata answers 200 with a body that is not JSON.
    pub metadata_garbage: bool,
    /// The registration answer carries a `client_secret` (`mock-client-secret`).
    pub registration_secret: bool,
}

impl Default for McpOAuthConfig {
    fn default() -> Self {
        McpOAuthConfig {
            prm: Prm::AtPath,
            issuer_path: None,
            metadata: Meta::Rfc8414,
            iss: Iss::On,
            cimd: false,
            dcr: true,
            pkce: Some(vec!["S256".into()]),
            scopes_supported: vec!["mcp.read".into(), "offline_access".into()],
            challenge_scope: None,
            challenge_resource_metadata: true,
            as_origin: "https://as.test".into(),
            issuer_override: None,
            authorization_servers_override: None,
            token_endpoint_override: None,
            authorization_endpoint_override: None,
            prm_resource_override: None,
            oversize_prm: false,
            metadata_garbage: false,
            registration_secret: false,
        }
    }
}

impl McpOAuthConfig {
    /// The issuer the PRM lists: the AS origin and the issuer path.
    fn listed_issuer(&self) -> String {
        format!(
            "{}{}",
            self.as_origin,
            self.issuer_path.as_deref().unwrap_or("")
        )
    }

    /// The metadata's `issuer` (and the `iss` of [`Iss::On`]).
    fn issuer(&self) -> String {
        self.issuer_override
            .clone()
            .unwrap_or_else(|| self.listed_issuer())
    }

    /// The one metadata path that answers.
    fn metadata_path(&self) -> String {
        let p = self.issuer_path.as_deref().unwrap_or("");
        match self.metadata {
            Meta::Rfc8414 => format!("{OAUTH_AS}{p}"),
            Meta::Oidc => format!("{OIDC}{p}"),
            Meta::OidcAppend => format!("{p}{OIDC}"),
        }
    }
}

/// A scripted misbehaviour ([`MockProvider::arm_mcp_oauth`](super::MockProvider::arm_mcp_oauth)).
/// Each applies once, except `ExpiresIn` and `NoExpiresIn`, which hold until re-armed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum McpOAuthArm {
    /// The next token request: `400 invalid_grant`.
    InvalidGrant,
    /// The next token request: `401 invalid_client`.
    InvalidClient,
    /// The next token request: `503 server_error`.
    ServerError,
    /// The next token request waits this long first.
    Stall(Duration),
    /// The next token answer says `token_type: "mac"`.
    WrongTokenType,
    /// Token answers say `expires_in: <n>` from now on.
    ExpiresIn(i64),
    /// Token answers carry no `expires_in` from now on.
    NoExpiresIn,
    /// The next token answer carries no `refresh_token` (a refresh keeps the old one live).
    NoRefreshToken,
    /// The next request to a protected resource with a live token: 403 `insufficient_scope`,
    /// scope `mcp.write`.
    InsufficientScope,
    /// Every live access token stops working now.
    Revoke,
    /// The next request to the AS metadata URL that answers ([`Meta`]) waits this long first.
    StallMetadata(Duration),
}

/// What the mock AS saw ([`MockProvider::mcp_oauth_counts`](super::MockProvider::mcp_oauth_counts)).
#[derive(Debug, Clone, Default)]
pub struct McpOAuthCounts {
    /// `POST /oauth/register` requests while DCR is on, answered or not.
    pub registrations: u64,
    /// `authorization_code` token requests, answered or not.
    pub exchanges: u64,
    /// `refresh_token` token requests, answered or not.
    pub refreshes: u64,
    /// Every `/.well-known/` path requested (PRM and AS metadata), in order, answered or not.
    pub metadata_paths: Vec<String>,
    /// The last registration request's JSON body.
    pub last_registration: Option<Value>,
    /// The last token request's form, `code`, `code_verifier` and `refresh_token` as `<set>`.
    pub last_token_form: Option<HashMap<String, String>>,
    /// The last token request's `code_verifier` itself, for a test that scans what the core
    /// shows for it (Phase 5 Task 8 review: the token-exposure scan).
    pub last_code_verifier: Option<String>,
    /// The headers (lowercase names) of the last discovery request: a `/.well-known/` path or an
    /// `/oauth/test/` route.
    pub last_discovery_headers: Option<HashMap<String, String>>,
}

#[derive(Clone, Copy, PartialEq)]
enum Expiry {
    Default,
    In(i64),
    Absent,
}

struct Code {
    client_id: String,
    challenge: String,
    redirect_uri: String,
    resource: Option<String>,
    scope: Option<String>,
}

struct Grant {
    client_id: String,
    resource: String,
    scope: String,
}

struct Inner {
    cfg: McpOAuthConfig,
    arms: Vec<McpOAuthArm>,
    expiry: Expiry,
    /// Registered clients and their redirect URIs.
    clients: HashMap<String, Vec<String>>,
    codes: HashMap<String, Code>,
    /// Live access tokens and the resource each was issued for.
    access: HashMap<String, String>,
    refresh: HashMap<String, Grant>,
    n_client: u64,
    n_code: u64,
    n_access: u64,
    n_refresh: u64,
    counts: McpOAuthCounts,
}

impl Default for Inner {
    fn default() -> Self {
        Inner {
            cfg: McpOAuthConfig::default(),
            arms: Vec::new(),
            expiry: Expiry::Default,
            clients: HashMap::new(),
            codes: HashMap::new(),
            access: HashMap::new(),
            refresh: HashMap::new(),
            n_client: 0,
            n_code: 0,
            n_access: 0,
            n_refresh: 0,
            counts: McpOAuthCounts::default(),
        }
    }
}

impl Inner {
    fn take(&mut self, pick: impl Fn(&McpOAuthArm) -> bool) -> Option<McpOAuthArm> {
        let i = self.arms.iter().position(pick)?;
        Some(self.arms.remove(i))
    }
}

/// What the MCP OAuth routes keep between requests.
#[derive(Default)]
pub(crate) struct McpOAuthState(Mutex<Inner>);

impl McpOAuthState {
    /// Replaces the configuration; clients, codes and tokens stay.
    pub(crate) fn configure(&self, cfg: McpOAuthConfig) {
        self.0.lock().unwrap().cfg = cfg;
    }

    pub(crate) fn arm(&self, arm: McpOAuthArm) {
        let mut s = self.0.lock().unwrap();
        match arm {
            McpOAuthArm::ExpiresIn(n) => s.expiry = Expiry::In(n),
            McpOAuthArm::NoExpiresIn => s.expiry = Expiry::Absent,
            McpOAuthArm::Revoke => s.access.clear(),
            other => s.arms.push(other),
        }
    }

    pub(crate) fn counts(&self) -> McpOAuthCounts {
        self.0.lock().unwrap().counts.clone()
    }
}

/// Answers an MCP OAuth route, or None when `path` is not one.
pub(super) async fn serve(
    state: &State,
    method: &str,
    path: &str,
    query: &str,
    headers: &HashMap<String, String>,
    body: &str,
) -> Option<Resp> {
    let st = &state.mcp_oauth;
    if path.contains("/.well-known/") || path.starts_with("/oauth/test/") {
        st.0.lock().unwrap().counts.last_discovery_headers = Some(headers.clone());
    }
    if path.contains("/.well-known/") {
        return Some(if method == "GET" {
            well_known(st, path).await
        } else {
            reply(405, None, &[], String::new())
        });
    }
    if RESOURCES.contains(&path) {
        return Some(resource(state, path, method, headers, body));
    }
    Some(match (method, path) {
        ("POST", "/oauth/register") => register(st, body),
        ("GET", "/oauth/authorize") => authorize(st, query),
        ("POST", "/oauth/token") => token(st, body).await,
        ("GET", "/oauth/test/redirect") => reply(
            302,
            None,
            &[("location", format!("https://as.test{OAUTH_AS}"))],
            String::new(),
        ),
        ("GET", "/oauth/test/big") => reply(200, Some(JSON), &[], "x".repeat(OVERSIZE)),
        ("GET", "/oauth/test/stall") => {
            let ms = params(query)
                .get("ms")
                .and_then(|v| v.parse().ok())
                .unwrap_or(STALL_DEFAULT_MS);
            tokio::time::sleep(Duration::from_millis(ms)).await;
            reply(200, Some(JSON), &[], "{}".into())
        }
        _ => return None,
    })
}

fn json_reply(status: u16, v: Value) -> Resp {
    reply(status, Some(JSON), &[], v.to_string())
}

fn not_found() -> Resp {
    reply(404, None, &[], String::new())
}

fn oauth_error(status: u16, code: &str, why: Option<&str>) -> Resp {
    let mut v = json!({"error": code});
    if let Some(w) = why {
        v["error_description"] = json!(w);
    }
    json_reply(status, v)
}

fn resource_url(path: &str) -> String {
    format!("{RESOURCE_ORIGIN}{path}")
}

fn prm_url(path: &str) -> String {
    format!("{RESOURCE_ORIGIN}{PRM_ROOT}{path}")
}

/// A `/.well-known/` path: the PRM or the AS metadata, per the configuration.
async fn well_known(st: &McpOAuthState, path: &str) -> Resp {
    let (cfg, stall) = {
        let mut s = st.0.lock().unwrap();
        s.counts.metadata_paths.push(path.to_string());
        let stall = if path == s.cfg.metadata_path() {
            s.take(|a| matches!(a, McpOAuthArm::StallMetadata(_)))
        } else {
            None
        };
        (s.cfg.clone(), stall)
    };
    if let Some(McpOAuthArm::StallMetadata(d)) = stall {
        tokio::time::sleep(d).await;
    }
    if let Some(res) = path.strip_prefix(PRM_ROOT) {
        let at_path = RESOURCES.contains(&res);
        let resource = match (cfg.prm, at_path, res.is_empty()) {
            (Prm::AtPath, true, _) => res,
            (Prm::AtRoot, _, true) => RESOURCES[0],
            (Prm::Garbage, true, _) => {
                return reply(200, Some(JSON), &[], "<html>not json".into());
            }
            _ => return not_found(),
        };
        return prm(&cfg, resource);
    }
    if path != cfg.metadata_path() {
        return not_found();
    }
    if cfg.metadata_garbage {
        return reply(200, Some(JSON), &[], "<html>not json".into());
    }
    let base = &cfg.as_origin;
    let mut v = json!({
        "issuer": cfg.issuer(),
        "authorization_endpoint": cfg
            .authorization_endpoint_override
            .clone()
            .unwrap_or_else(|| format!("{base}/oauth/authorize")),
        "token_endpoint": cfg
            .token_endpoint_override
            .clone()
            .unwrap_or_else(|| format!("{base}/oauth/token")),
        "response_types_supported": ["code"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "token_endpoint_auth_methods_supported": ["none"],
        "client_id_metadata_document_supported": cfg.cimd,
        "authorization_response_iss_parameter_supported": cfg.iss != Iss::Off,
        "scopes_supported": cfg.scopes_supported,
    });
    if cfg.dcr {
        v["registration_endpoint"] = json!(format!("{base}/oauth/register"));
    }
    if let Some(m) = &cfg.pkce {
        v["code_challenge_methods_supported"] = json!(m);
    }
    json_reply(200, v)
}

/// The PRM of the resource at `path`.
fn prm(cfg: &McpOAuthConfig, path: &str) -> Resp {
    let mut v = json!({
        "resource": cfg.prm_resource_override.clone().unwrap_or_else(|| resource_url(path)),
        "authorization_servers": cfg
            .authorization_servers_override
            .clone()
            .unwrap_or_else(|| vec![cfg.listed_issuer()]),
        "scopes_supported": cfg.scopes_supported,
        "bearer_methods_supported": ["header"],
    });
    if cfg.oversize_prm {
        let len = v.to_string().len();
        v["padding"] = json!("x".repeat(OVERSIZE.saturating_sub(len)));
    }
    json_reply(200, v)
}

/// `POST /oauth/register`.
fn register(st: &McpOAuthState, body: &str) -> Resp {
    let mut s = st.0.lock().unwrap();
    if !s.cfg.dcr {
        return not_found();
    }
    s.counts.registrations += 1;
    let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    s.counts.last_registration = Some(v.clone());
    let uris: Vec<String> = v
        .get("redirect_uris")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if uris.is_empty() {
        return oauth_error(
            400,
            "invalid_redirect_uri",
            Some("redirect_uris must list at least one URI"),
        );
    }
    s.n_client += 1;
    let id = format!("mcp-client-{}", s.n_client);
    s.clients.insert(id.clone(), uris.clone());
    let mut out = json!({
        "client_id": id,
        "client_name": v.get("client_name").cloned().unwrap_or(Value::Null),
        "redirect_uris": uris,
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
    });
    if s.cfg.registration_secret {
        out["client_secret"] = json!("mock-client-secret");
    }
    json_reply(201, out)
}

/// Whether `client_id` may use `redirect_uri`: a registered client with that exact URI, the
/// preset client id, or (with CIMD on) an `https://` client id.
fn client_ok(s: &Inner, client_id: &str, redirect_uri: &str) -> bool {
    match s.clients.get(client_id) {
        Some(uris) => uris.iter().any(|u| u == redirect_uri),
        None => {
            client_id == MCP_PRESET_CLIENT_ID || (s.cfg.cimd && client_id.starts_with("https://"))
        }
    }
}

/// `GET /oauth/authorize`: the `Allow` / `Deny` page.
fn authorize(st: &McpOAuthState, query: &str) -> Resp {
    let q = params(query);
    let get = |k: &str| q.get(k).map(String::as_str).unwrap_or("");
    if get("response_type") != "code" || get("code_challenge_method") != "S256" {
        return oauth_error(
            400,
            "invalid_request",
            Some("response_type=code and code_challenge_method=S256 required"),
        );
    }
    let (client_id, redirect, state, challenge) = (
        get("client_id"),
        get("redirect_uri"),
        get("state"),
        get("code_challenge"),
    );
    if redirect.is_empty() || state.is_empty() || challenge.is_empty() {
        return oauth_error(
            400,
            "invalid_request",
            Some("redirect_uri, state and code_challenge required"),
        );
    }
    let mut s = st.0.lock().unwrap();
    if !client_ok(&s, client_id, redirect) {
        return oauth_error(
            400,
            "invalid_client",
            Some("unknown client_id or redirect_uri"),
        );
    }
    s.n_code += 1;
    let code = format!("mcp-code-{}", s.n_code);
    s.codes.insert(
        code.clone(),
        Code {
            client_id: client_id.to_string(),
            challenge: challenge.to_string(),
            redirect_uri: redirect.to_string(),
            resource: q.get("resource").cloned(),
            scope: q.get("scope").cloned().filter(|v| !v.is_empty()),
        },
    );
    let iss = match s.cfg.iss {
        Iss::On => format!("&iss={}", enc(&s.cfg.issuer())),
        Iss::Off => String::new(),
        Iss::Wrong => format!("&iss={}", enc("https://evil.test")),
    };
    let allow = with_query(redirect, &format!("code={code}&state={}{iss}", enc(state)));
    let deny = with_query(
        redirect,
        &format!("error=access_denied&state={}{iss}", enc(state)),
    );
    super::oauth::page("MCP authorization server", &allow, &deny)
}

/// `POST /oauth/token`. After the stall and error arms, the request is answered under one lock
/// guard, so two requests spending one code or refresh token cannot both succeed.
async fn token(st: &McpOAuthState, body: &str) -> Resp {
    let f = params(body);
    let get = |k: &str| f.get(k).map(String::as_str).unwrap_or("");
    let stall = {
        let mut s = st.0.lock().unwrap();
        match get("grant_type") {
            "authorization_code" => s.counts.exchanges += 1,
            "refresh_token" => s.counts.refreshes += 1,
            _ => {}
        }
        if let Some(v) = f.get("code_verifier") {
            s.counts.last_code_verifier = Some(v.clone());
        }
        let mut shown = f.clone();
        for k in ["code", "code_verifier", "refresh_token"] {
            if let Some(v) = shown.get_mut(k) {
                *v = "<set>".into();
            }
        }
        s.counts.last_token_form = Some(shown);
        s.take(|a| matches!(a, McpOAuthArm::Stall(_)))
    };
    if let Some(McpOAuthArm::Stall(d)) = stall {
        tokio::time::sleep(d).await;
    }
    let mut s = st.0.lock().unwrap();
    let failure = s.take(|a| {
        matches!(
            a,
            McpOAuthArm::InvalidGrant | McpOAuthArm::InvalidClient | McpOAuthArm::ServerError
        )
    });
    match failure {
        Some(McpOAuthArm::InvalidGrant) => return oauth_error(400, "invalid_grant", None),
        Some(McpOAuthArm::InvalidClient) => return oauth_error(401, "invalid_client", None),
        Some(McpOAuthArm::ServerError) => return oauth_error(503, "server_error", None),
        _ => {}
    }
    let resource = get("resource");
    let known = RESOURCES.iter().any(|p| resource_url(p) == resource);
    let (grant, old_refresh) = match get("grant_type") {
        "authorization_code" => {
            // A code is single use: spent by any attempt.
            let Some(code) = s.codes.remove(get("code")) else {
                return oauth_error(400, "invalid_grant", Some("unknown code"));
            };
            if s256(get("code_verifier")) != code.challenge
                || get("redirect_uri") != code.redirect_uri
                || get("client_id") != code.client_id
                || !known
                || code.resource.as_deref().is_some_and(|r| r != resource)
            {
                return oauth_error(400, "invalid_grant", None);
            }
            let scope = code
                .scope
                .unwrap_or_else(|| s.cfg.scopes_supported.join(" "));
            let grant = Grant {
                client_id: code.client_id,
                resource: resource.to_string(),
                scope,
            };
            (grant, None)
        }
        "refresh_token" => {
            let rt = get("refresh_token");
            let ok = s
                .refresh
                .get(rt)
                .is_some_and(|g| g.client_id == get("client_id") && g.resource == resource);
            if !ok {
                return oauth_error(400, "invalid_grant", None);
            }
            let g = s.refresh.remove(rt).expect("checked above");
            (g, Some(rt.to_string()))
        }
        _ => return oauth_error(400, "unsupported_grant_type", None),
    };
    let wrong_type = s.take(|a| *a == McpOAuthArm::WrongTokenType).is_some();
    let no_refresh = s.take(|a| *a == McpOAuthArm::NoRefreshToken).is_some();
    s.n_access += 1;
    let access = format!("mcp-access-{}", s.n_access);
    s.access.insert(access.clone(), grant.resource.clone());
    let mut out = json!({
        "access_token": access,
        "token_type": if wrong_type { "mac" } else { "Bearer" },
        "scope": grant.scope,
    });
    match s.expiry {
        Expiry::Default => out["expires_in"] = json!(3600),
        Expiry::In(n) => out["expires_in"] = json!(n),
        Expiry::Absent => {}
    }
    if no_refresh {
        // A refresh without a new refresh token keeps the old one live.
        if let Some(old) = old_refresh {
            s.refresh.insert(old, grant);
        }
    } else {
        s.n_refresh += 1;
        let refresh = format!("mcp-refresh-{}", s.n_refresh);
        out["refresh_token"] = json!(refresh);
        s.refresh.insert(refresh, grant);
    }
    json_reply(200, out)
}

/// A protected resource (`/mcp-oauth`, `/mcp-oauth-2`).
fn resource(
    state: &State,
    path: &str,
    method: &str,
    headers: &HashMap<String, String>,
    body: &str,
) -> Resp {
    let res = resource_url(path);
    let insufficient = {
        let mut s = state.mcp_oauth.0.lock().unwrap();
        let live = headers
            .get("authorization")
            .and_then(|v| v.strip_prefix("Bearer "))
            .is_some_and(|t| s.access.get(t) == Some(&res));
        if !live {
            let mut parts = Vec::new();
            if s.cfg.challenge_resource_metadata {
                parts.push(format!("resource_metadata=\"{}\"", prm_url(path)));
            }
            if let Some(sc) = &s.cfg.challenge_scope {
                parts.push(format!("scope=\"{sc}\""));
            }
            let challenge = if parts.is_empty() {
                "Bearer".to_string()
            } else {
                format!("Bearer {}", parts.join(", "))
            };
            return reply(401, None, &[("www-authenticate", challenge)], String::new());
        }
        s.take(|a| *a == McpOAuthArm::InsufficientScope).is_some()
    };
    if insufficient {
        let challenge = format!(
            "Bearer error=\"insufficient_scope\", scope=\"mcp.write\", resource_metadata=\"{}\"",
            prm_url(path)
        );
        return reply(403, None, &[("www-authenticate", challenge)], String::new());
    }
    mcp::answer(state, method, headers, body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock_provider::MockProvider;
    use std::io::{Read, Write};
    use std::net::TcpStream;
    use std::time::Instant;

    struct Answer {
        status: u16,
        /// Lowercase names.
        headers: HashMap<String, String>,
        body: String,
    }

    impl Answer {
        fn json(&self) -> Value {
            serde_json::from_str(&self.body).unwrap_or_else(|e| panic!("{e}: {}", self.body))
        }
    }

    /// One HTTP/1.1 exchange with the mock, the connection closed after it.
    fn http(
        m: &MockProvider,
        method: &str,
        target: &str,
        extra: &[(&str, &str)],
        body: &str,
    ) -> Answer {
        let addr = m.origin().trim_start_matches("http://").to_string();
        let mut s = TcpStream::connect(addr).unwrap();
        let mut req = format!("{method} {target} HTTP/1.1\r\nhost: x\r\nconnection: close\r\n");
        for (k, v) in extra {
            req.push_str(&format!("{k}: {v}\r\n"));
        }
        req.push_str(&format!("content-length: {}\r\n\r\n{body}", body.len()));
        s.write_all(req.as_bytes()).unwrap();
        let mut raw = Vec::new();
        s.read_to_end(&mut raw).unwrap();
        let raw = String::from_utf8_lossy(&raw).into_owned();
        let (head, body) = raw.split_once("\r\n\r\n").expect("a head");
        let mut lines = head.split("\r\n");
        let status = lines
            .next()
            .unwrap()
            .split(' ')
            .nth(1)
            .unwrap()
            .parse()
            .unwrap();
        let headers = lines
            .filter_map(|l| l.split_once(':'))
            .map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_string()))
            .collect();
        Answer {
            status,
            headers,
            body: body.to_string(),
        }
    }

    fn get(m: &MockProvider, target: &str) -> Answer {
        http(m, "GET", target, &[], "")
    }

    fn form(m: &MockProvider, path: &str, fields: &[(&str, &str)]) -> Answer {
        let body: String = form_urlencoded::Serializer::new(String::new())
            .extend_pairs(fields)
            .finish();
        http(
            m,
            "POST",
            path,
            &[("content-type", "application/x-www-form-urlencoded")],
            &body,
        )
    }

    const REDIRECT: &str = "http://127.0.0.1:4567/callback";
    const VERIFIER: &str = "verifier-0123456789-0123456789-0123456789";

    fn mock() -> MockProvider {
        MockProvider::start(0).unwrap()
    }

    fn register(m: &MockProvider) -> String {
        let body = json!({"client_name": "PiDroid", "redirect_uris": [REDIRECT],
            "token_endpoint_auth_method": "none"});
        let a = http(
            m,
            "POST",
            "/oauth/register",
            &[("content-type", "application/json")],
            &body.to_string(),
        );
        assert_eq!(a.status, 201, "{}", a.body);
        a.json()["client_id"].as_str().unwrap().to_string()
    }

    /// The `Allow` link of an authorize page.
    fn allow_link(page: &str) -> String {
        let start = page.find("href=\"").expect("a link") + 6;
        let end = start + page[start..].find('"').unwrap();
        page[start..end].replace("&amp;", "&")
    }

    fn query_of(link: &str) -> HashMap<String, String> {
        params(link.split_once('?').map(|(_, q)| q).unwrap_or(""))
    }

    /// Registers, authorizes for `resource` and returns `(client_id, code)`.
    fn code_for(m: &MockProvider, resource: &str) -> (String, String) {
        let client = register(m);
        let q: String = form_urlencoded::Serializer::new(String::new())
            .extend_pairs([
                ("response_type", "code"),
                ("client_id", client.as_str()),
                ("redirect_uri", REDIRECT),
                ("state", "st-1"),
                ("code_challenge", s256(VERIFIER).as_str()),
                ("code_challenge_method", "S256"),
                ("scope", "mcp.read offline_access"),
                ("resource", resource),
            ])
            .finish();
        let page = get(m, &format!("/oauth/authorize?{q}"));
        assert_eq!(page.status, 200, "{}", page.body);
        let link = allow_link(&page.body);
        assert!(link.starts_with(REDIRECT), "{link}");
        (client, query_of(&link)["code"].clone())
    }

    fn exchange(m: &MockProvider, client: &str, code: &str, resource: &str) -> Answer {
        form(
            m,
            "/oauth/token",
            &[
                ("grant_type", "authorization_code"),
                ("code", code),
                ("code_verifier", VERIFIER),
                ("redirect_uri", REDIRECT),
                ("client_id", client),
                ("resource", resource),
            ],
        )
    }

    /// A full sign-in for `resource`: `(client_id, token answer)`.
    fn sign_in(m: &MockProvider, resource: &str) -> (String, Value) {
        let (client, code) = code_for(m, resource);
        let a = exchange(m, &client, &code, resource);
        assert_eq!(a.status, 200, "{}", a.body);
        (client, a.json())
    }

    fn refresh(m: &MockProvider, client: &str, token: &str, resource: &str) -> Answer {
        form(
            m,
            "/oauth/token",
            &[
                ("grant_type", "refresh_token"),
                ("refresh_token", token),
                ("client_id", client),
                ("resource", resource),
            ],
        )
    }

    fn initialize(m: &MockProvider, path: &str, token: Option<&str>) -> Answer {
        let bearer = token.map(|t| format!("Bearer {t}"));
        let mut headers = vec![("content-type", "application/json")];
        if let Some(b) = &bearer {
            headers.push(("authorization", b.as_str()));
        }
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}});
        http(m, "POST", path, &headers, &body.to_string())
    }

    const RES: &str = "https://mcp.test/mcp-oauth";
    const RES_2: &str = "https://mcp.test/mcp-oauth-2";

    #[test]
    fn metadata_paths_follow_issuer() {
        let m = mock();
        m.configure_mcp_oauth(McpOAuthConfig {
            issuer_path: Some("/t".into()),
            metadata: Meta::OidcAppend,
            ..Default::default()
        });
        let prm = get(&m, "/.well-known/oauth-protected-resource/mcp-oauth");
        assert_eq!(prm.status, 200);
        assert_eq!(
            prm.json()["authorization_servers"],
            json!(["https://as.test/t"])
        );
        for p in [
            "/.well-known/oauth-authorization-server/t",
            "/.well-known/openid-configuration/t",
            "/.well-known/oauth-authorization-server",
            "/.well-known/openid-configuration",
        ] {
            assert_eq!(get(&m, p).status, 404, "{p}");
        }
        let meta = get(&m, "/t/.well-known/openid-configuration");
        assert_eq!(meta.status, 200);
        let v = meta.json();
        assert_eq!(v["issuer"], "https://as.test/t");
        assert_eq!(
            v["authorization_endpoint"],
            "https://as.test/oauth/authorize"
        );
        assert_eq!(v["token_endpoint"], "https://as.test/oauth/token");
        assert_eq!(v["registration_endpoint"], "https://as.test/oauth/register");
        assert_eq!(v["code_challenge_methods_supported"], json!(["S256"]));
        assert_eq!(v["authorization_response_iss_parameter_supported"], true);
        assert_eq!(v["client_id_metadata_document_supported"], false);
        assert_eq!(
            m.mcp_oauth_counts().metadata_paths,
            vec![
                "/.well-known/oauth-protected-resource/mcp-oauth",
                "/.well-known/oauth-authorization-server/t",
                "/.well-known/openid-configuration/t",
                "/.well-known/oauth-authorization-server",
                "/.well-known/openid-configuration",
                "/t/.well-known/openid-configuration",
            ]
        );
        // Without a path, RFC 8414 and OIDC each have one place.
        m.configure_mcp_oauth(McpOAuthConfig {
            metadata: Meta::Oidc,
            pkce: None,
            dcr: false,
            ..Default::default()
        });
        assert_eq!(
            get(&m, "/.well-known/oauth-authorization-server").status,
            404
        );
        let v = get(&m, "/.well-known/openid-configuration").json();
        assert_eq!(v["issuer"], "https://as.test");
        assert!(v.get("code_challenge_methods_supported").is_none());
        assert!(v.get("registration_endpoint").is_none());
    }

    #[test]
    fn token_checks_pkce_resource_redirect() {
        let m = mock();
        let bad = |fields: &[(&str, &str)]| {
            let a = form(&m, "/oauth/token", fields);
            assert_eq!(a.status, 400, "{fields:?}: {}", a.body);
            assert_eq!(a.json()["error"], "invalid_grant", "{fields:?}");
        };
        let (client, code) = code_for(&m, RES);
        let base = [
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("code_verifier", "wrong-verifier"),
            ("redirect_uri", REDIRECT),
            ("client_id", client.as_str()),
            ("resource", RES),
        ];
        bad(&base);
        let (client, code) = code_for(&m, RES);
        bad(&[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("code_verifier", VERIFIER),
            ("redirect_uri", REDIRECT),
            ("client_id", &client),
        ]);
        let (client, code) = code_for(&m, RES);
        bad(&[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("code_verifier", VERIFIER),
            ("redirect_uri", "http://127.0.0.1:4568/callback"),
            ("client_id", &client),
            ("resource", RES),
        ]);
        let (client, code) = code_for(&m, RES);
        let ok = exchange(&m, &client, &code, RES);
        assert_eq!(ok.status, 200, "{}", ok.body);
        let v = ok.json();
        assert!(v["access_token"]
            .as_str()
            .unwrap()
            .starts_with("mcp-access-"));
        assert!(v["refresh_token"]
            .as_str()
            .unwrap()
            .starts_with("mcp-refresh-"));
        assert_eq!(v["token_type"], "Bearer");
        assert_eq!(v["expires_in"], 3600);
        assert_eq!(v["scope"], "mcp.read offline_access");
        // A code is single use.
        assert_eq!(exchange(&m, &client, &code, RES).status, 400);
        let c = m.mcp_oauth_counts();
        assert_eq!(c.exchanges, 5);
        assert_eq!(c.registrations, 4);
        let f = c.last_token_form.unwrap();
        assert_eq!(f["code"], "<set>");
        assert_eq!(f["code_verifier"], "<set>");
        assert_eq!(f["client_id"], client);
        assert_eq!(f["resource"], RES);
        assert_eq!(f["redirect_uri"], REDIRECT);
        assert_eq!(
            c.last_registration.unwrap()["redirect_uris"],
            json!([REDIRECT])
        );
    }

    #[test]
    fn refresh_rotates() {
        let m = mock();
        let (client, t) = sign_in(&m, RES);
        let old = t["refresh_token"].as_str().unwrap();
        let a = refresh(&m, &client, old, RES);
        assert_eq!(a.status, 200, "{}", a.body);
        let v = a.json();
        assert_eq!(v["access_token"], "mcp-access-2");
        assert_eq!(v["refresh_token"], "mcp-refresh-2");
        assert_eq!(v["scope"], "mcp.read offline_access");
        let again = refresh(&m, &client, old, RES);
        assert_eq!(again.status, 400);
        assert_eq!(again.json()["error"], "invalid_grant");
        // Another client, or another resource, cannot spend it either.
        assert_eq!(refresh(&m, "other", "mcp-refresh-2", RES).status, 400);
        assert_eq!(refresh(&m, &client, "mcp-refresh-2", RES_2).status, 400);
        assert_eq!(refresh(&m, &client, "mcp-refresh-2", RES).status, 200);
        let c = m.mcp_oauth_counts();
        assert_eq!(c.refreshes, 5);
        assert_eq!(c.last_token_form.unwrap()["refresh_token"], "<set>");
    }

    #[test]
    fn resource_needs_live_token() {
        let m = mock();
        let none = initialize(&m, "/mcp-oauth", None);
        assert_eq!(none.status, 401);
        assert_eq!(
            none.headers["www-authenticate"],
            r#"Bearer resource_metadata="https://mcp.test/.well-known/oauth-protected-resource/mcp-oauth""#
        );
        assert_eq!(
            initialize(&m, "/mcp-oauth", Some("mcp-access-9")).status,
            401
        );
        let (_, t) = sign_in(&m, RES);
        let access = t["access_token"].as_str().unwrap();
        let ok = initialize(&m, "/mcp-oauth", Some(access));
        assert_eq!(ok.status, 200, "{}", ok.body);
        assert_eq!(
            ok.json()["result"]["serverInfo"]["name"],
            "pidroid-mock-mcp"
        );
        assert!(ok.headers.contains_key("mcp-session-id"));
        // A token for this resource does not open the second one.
        assert_eq!(initialize(&m, "/mcp-oauth-2", Some(access)).status, 401);
        m.arm_mcp_oauth(McpOAuthArm::Revoke);
        assert_eq!(initialize(&m, "/mcp-oauth", Some(access)).status, 401);
        // With a challenge scope, and without resource_metadata.
        m.configure_mcp_oauth(McpOAuthConfig {
            challenge_scope: Some("mcp.admin".into()),
            challenge_resource_metadata: false,
            ..Default::default()
        });
        assert_eq!(
            initialize(&m, "/mcp-oauth", None).headers["www-authenticate"],
            r#"Bearer scope="mcp.admin""#
        );
        m.configure_mcp_oauth(McpOAuthConfig {
            challenge_scope: Some("mcp.admin".into()),
            ..Default::default()
        });
        assert_eq!(
            initialize(&m, "/mcp-oauth-2", None).headers["www-authenticate"],
            r#"Bearer resource_metadata="https://mcp.test/.well-known/oauth-protected-resource/mcp-oauth-2", scope="mcp.admin""#
        );
    }

    #[test]
    fn iss_modes() {
        let m = mock();
        for (iss, want) in [
            (Iss::On, Some("https://as.test")),
            (Iss::Off, None),
            (Iss::Wrong, Some("https://evil.test")),
        ] {
            m.configure_mcp_oauth(McpOAuthConfig {
                iss,
                ..Default::default()
            });
            let supported = get(&m, "/.well-known/oauth-authorization-server").json()
                ["authorization_response_iss_parameter_supported"]
                .clone();
            assert_eq!(supported, json!(iss != Iss::Off), "{iss:?}");
            let client = register(&m);
            let q: String = form_urlencoded::Serializer::new(String::new())
                .extend_pairs([
                    ("response_type", "code"),
                    ("client_id", client.as_str()),
                    ("redirect_uri", REDIRECT),
                    ("state", "st-9"),
                    ("code_challenge", "abc"),
                    ("code_challenge_method", "S256"),
                    ("resource", RES),
                ])
                .finish();
            let link = allow_link(&get(&m, &format!("/oauth/authorize?{q}")).body);
            let got = query_of(&link);
            assert_eq!(got["state"], "st-9");
            assert!(got.contains_key("code"));
            assert_eq!(got.get("iss").map(String::as_str), want, "{iss:?}: {link}");
        }
    }

    #[test]
    fn authorize_checks_client_and_redirect() {
        let m = mock();
        let client = register(&m);
        let page = |client: &str, redirect: &str| {
            let q: String = form_urlencoded::Serializer::new(String::new())
                .extend_pairs([
                    ("response_type", "code"),
                    ("client_id", client),
                    ("redirect_uri", redirect),
                    ("state", "s"),
                    ("code_challenge", "abc"),
                    ("code_challenge_method", "S256"),
                    ("resource", RES),
                ])
                .finish();
            get(&m, &format!("/oauth/authorize?{q}")).status
        };
        assert_eq!(page(&client, REDIRECT), 200);
        assert_eq!(page(&client, "http://127.0.0.1:1/callback"), 400);
        assert_eq!(page("unknown", REDIRECT), 400);
        assert_eq!(
            page(MCP_PRESET_CLIENT_ID, "http://127.0.0.1:1/callback"),
            200
        );
        assert_eq!(page("https://app.example/cimd.json", REDIRECT), 400);
        m.configure_mcp_oauth(McpOAuthConfig {
            cimd: true,
            ..Default::default()
        });
        assert_eq!(page("https://app.example/cimd.json", REDIRECT), 200);
        let meta = get(&m, "/.well-known/oauth-authorization-server").json();
        assert_eq!(meta["client_id_metadata_document_supported"], true);
    }

    #[test]
    fn registration_knobs() {
        let m = mock();
        let body = json!({"redirect_uris": [REDIRECT]}).to_string();
        let ct = [("content-type", "application/json")];
        let a = http(&m, "POST", "/oauth/register", &ct, &body);
        assert_eq!(a.status, 201);
        assert!(a.json().get("client_secret").is_none());
        assert_eq!(
            http(
                &m,
                "POST",
                "/oauth/register",
                &ct,
                r#"{"redirect_uris":[]}"#
            )
            .status,
            400
        );
        m.configure_mcp_oauth(McpOAuthConfig {
            registration_secret: true,
            ..Default::default()
        });
        let a = http(&m, "POST", "/oauth/register", &ct, &body);
        assert_eq!(a.json()["client_secret"], "mock-client-secret");
        m.configure_mcp_oauth(McpOAuthConfig {
            dcr: false,
            ..Default::default()
        });
        assert_eq!(http(&m, "POST", "/oauth/register", &ct, &body).status, 404);
        assert_eq!(m.mcp_oauth_counts().registrations, 3);
    }

    #[test]
    fn arms() {
        let m = mock();
        let (client, t) = sign_in(&m, RES);
        let mut rt = t["refresh_token"].as_str().unwrap().to_string();
        let next = |m: &MockProvider, rt: &mut String| {
            let a = refresh(m, &client, rt, RES);
            if let Some(r) = a.json().get("refresh_token").and_then(Value::as_str) {
                *rt = r.to_string();
            }
            a
        };
        m.arm_mcp_oauth(McpOAuthArm::InvalidGrant);
        assert_eq!(next(&m, &mut rt).json()["error"], "invalid_grant");
        m.arm_mcp_oauth(McpOAuthArm::InvalidClient);
        let a = next(&m, &mut rt);
        assert_eq!(
            (a.status, a.json()["error"].clone()),
            (401, json!("invalid_client"))
        );
        m.arm_mcp_oauth(McpOAuthArm::ServerError);
        assert_eq!(next(&m, &mut rt).status, 503);
        m.arm_mcp_oauth(McpOAuthArm::WrongTokenType);
        assert_eq!(next(&m, &mut rt).json()["token_type"], "mac");
        assert_eq!(next(&m, &mut rt).json()["token_type"], "Bearer");
        m.arm_mcp_oauth(McpOAuthArm::ExpiresIn(31));
        assert_eq!(next(&m, &mut rt).json()["expires_in"], 31);
        assert_eq!(next(&m, &mut rt).json()["expires_in"], 31);
        m.arm_mcp_oauth(McpOAuthArm::NoExpiresIn);
        assert!(next(&m, &mut rt).json().get("expires_in").is_none());
        assert!(next(&m, &mut rt).json().get("expires_in").is_none());
        m.arm_mcp_oauth(McpOAuthArm::ExpiresIn(3600));
        assert_eq!(next(&m, &mut rt).json()["expires_in"], 3600);
        // Without a new refresh token the old one stays live.
        let kept = rt.clone();
        m.arm_mcp_oauth(McpOAuthArm::NoRefreshToken);
        assert!(next(&m, &mut rt).json().get("refresh_token").is_none());
        assert_eq!(rt, kept);
        let a = next(&m, &mut rt);
        assert_eq!(a.status, 200, "{}", a.body);
        let access = a.json()["access_token"].as_str().unwrap().to_string();
        m.arm_mcp_oauth(McpOAuthArm::Stall(Duration::from_millis(300)));
        let t0 = Instant::now();
        assert_eq!(next(&m, &mut rt).status, 200);
        assert!(t0.elapsed() >= Duration::from_millis(290));
        // InsufficientScope: one 403 on the resource, then normal again.
        m.arm_mcp_oauth(McpOAuthArm::InsufficientScope);
        let a = initialize(&m, "/mcp-oauth", Some(&access));
        assert_eq!(a.status, 403);
        assert_eq!(
            a.headers["www-authenticate"],
            r#"Bearer error="insufficient_scope", scope="mcp.write", resource_metadata="https://mcp.test/.well-known/oauth-protected-resource/mcp-oauth""#
        );
        // A refresh leaves the earlier access tokens live.
        assert_eq!(initialize(&m, "/mcp-oauth", Some(&access)).status, 200);
    }

    #[test]
    fn overrides() {
        let m = mock();
        m.configure_mcp_oauth(McpOAuthConfig {
            prm: Prm::AtRoot,
            as_origin: "https://mcp.test".into(),
            ..Default::default()
        });
        assert_eq!(
            get(&m, "/.well-known/oauth-protected-resource/mcp-oauth").status,
            404
        );
        let prm = get(&m, "/.well-known/oauth-protected-resource").json();
        assert_eq!(prm["authorization_servers"], json!(["https://mcp.test"]));
        assert_eq!(prm["resource"], RES);
        assert_eq!(
            prm["scopes_supported"],
            json!(["mcp.read", "offline_access"])
        );
        let meta = get(&m, "/.well-known/oauth-authorization-server").json();
        assert_eq!(meta["issuer"], "https://mcp.test");
        assert_eq!(meta["token_endpoint"], "https://mcp.test/oauth/token");
        m.configure_mcp_oauth(McpOAuthConfig {
            issuer_override: Some("https://as.test/".into()),
            authorization_servers_override: Some(vec!["https://10.0.0.1/".into()]),
            token_endpoint_override: Some("http://as.test/oauth/token".into()),
            prm_resource_override: Some("https://other.test/mcp".into()),
            ..Default::default()
        });
        let prm = get(&m, "/.well-known/oauth-protected-resource/mcp-oauth").json();
        assert_eq!(prm["authorization_servers"], json!(["https://10.0.0.1/"]));
        assert_eq!(prm["resource"], "https://other.test/mcp");
        let meta = get(&m, "/.well-known/oauth-authorization-server").json();
        assert_eq!(meta["issuer"], "https://as.test/");
        assert_eq!(meta["token_endpoint"], "http://as.test/oauth/token");
        assert_eq!(
            meta["authorization_endpoint"],
            "https://as.test/oauth/authorize"
        );
    }

    #[test]
    fn prm_modes_and_bad_answers() {
        let m = mock();
        m.configure_mcp_oauth(McpOAuthConfig {
            prm: Prm::None,
            ..Default::default()
        });
        assert_eq!(
            get(&m, "/.well-known/oauth-protected-resource/mcp-oauth").status,
            404
        );
        assert_eq!(get(&m, "/.well-known/oauth-protected-resource").status, 404);
        m.configure_mcp_oauth(McpOAuthConfig {
            prm: Prm::Garbage,
            metadata_garbage: true,
            ..Default::default()
        });
        let prm = get(&m, "/.well-known/oauth-protected-resource/mcp-oauth");
        assert_eq!(prm.status, 200);
        assert!(serde_json::from_str::<Value>(&prm.body).is_err());
        let meta = get(&m, "/.well-known/oauth-authorization-server");
        assert_eq!(meta.status, 200);
        assert!(serde_json::from_str::<Value>(&meta.body).is_err());
        m.configure_mcp_oauth(McpOAuthConfig {
            oversize_prm: true,
            ..Default::default()
        });
        let big = get(&m, "/.well-known/oauth-protected-resource/mcp-oauth");
        assert!(big.body.len() >= 65 * 1024, "{}", big.body.len());
        assert_eq!(big.json()["resource"], RES);
    }

    #[test]
    fn stall_metadata_once() {
        let m = mock();
        m.arm_mcp_oauth(McpOAuthArm::StallMetadata(Duration::from_millis(300)));
        // The PRM is not metadata: no stall.
        let t0 = Instant::now();
        get(&m, "/.well-known/oauth-protected-resource/mcp-oauth");
        assert!(t0.elapsed() < Duration::from_millis(250));
        let t0 = Instant::now();
        assert_eq!(
            get(&m, "/.well-known/oauth-authorization-server").status,
            200
        );
        assert!(t0.elapsed() >= Duration::from_millis(290));
        let t0 = Instant::now();
        get(&m, "/.well-known/oauth-authorization-server");
        assert!(t0.elapsed() < Duration::from_millis(250));
    }

    #[test]
    fn edge_routes_and_headers() {
        let m = mock();
        let r = get(&m, "/oauth/test/redirect");
        assert_eq!(r.status, 302);
        assert_eq!(
            r.headers["location"],
            "https://as.test/.well-known/oauth-authorization-server"
        );
        let big = get(&m, "/oauth/test/big");
        assert_eq!(big.status, 200);
        assert_eq!(big.body.len(), 65 * 1024);
        let t0 = Instant::now();
        let s = get(&m, "/oauth/test/stall?ms=300");
        assert_eq!(s.status, 200);
        assert!(t0.elapsed() >= Duration::from_millis(290));
        http(
            &m,
            "GET",
            "/.well-known/oauth-authorization-server",
            &[
                ("accept", "application/json"),
                ("mcp-protocol-version", "2025-11-25"),
            ],
            "",
        );
        let h = m.mcp_oauth_counts().last_discovery_headers.unwrap();
        assert_eq!(h["accept"], "application/json");
        assert_eq!(h["mcp-protocol-version"], "2025-11-25");
        assert!(!h.contains_key("authorization"));
    }

    #[test]
    fn second_resource() {
        let m = mock();
        let prm = get(&m, "/.well-known/oauth-protected-resource/mcp-oauth-2").json();
        assert_eq!(prm["resource"], RES_2);
        assert_eq!(prm["authorization_servers"], json!(["https://as.test"]));
        let (_, t2) = sign_in(&m, RES_2);
        let a2 = t2["access_token"].as_str().unwrap();
        assert_eq!(initialize(&m, "/mcp-oauth-2", Some(a2)).status, 200);
        assert_eq!(initialize(&m, "/mcp-oauth", Some(a2)).status, 401);
        // An unknown resource gets no token.
        let (client, code) = code_for(&m, "https://mcp.test/elsewhere");
        assert_eq!(
            exchange(&m, &client, &code, "https://mcp.test/elsewhere").status,
            400
        );
    }
}
