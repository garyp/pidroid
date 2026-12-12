//! The mock OAuth server (plan 2h Task 3, C9): stands in for `auth.openai.com` (Sign in with
//! ChatGPT) and `openrouter.ai` (the OpenRouter key flow) on loopback, so no sign-in test touches a
//! real account. The wire shapes are upstream's (pi-ai 1.8.0 `auth/oauth/openai-chatgpt.js` and
//! `openrouter.js`) and the core's method table (`providers/oauth.rs`, `CHATGPT`,
//! `OPENROUTER_OAUTH`).
//!
//! - `GET /api/accounts/authorize`: a static HTML page with `Allow` and `Deny` links (the browser
//!   step); `Allow` carries `code`, `state` and the issued client id back to the `redirect_uri`.
//! - `POST /api/accounts/oauth/token` (form): the `authorization_code` exchange (PKCE S256 checked)
//!   and the rotating `refresh_token` grant.
//! - `GET /auth`: OpenRouter's page; `POST /api/v1/auth/keys` (JSON) exchanges its code for a key.
//!
//! Every token is an obvious fake (`mock-access-<n>`, `mock-refresh-<n>`, `mock-or-key-<n>`), and
//! a live access token or key authorizes a model request ([`State::bearer_live`], Decision 16).
//! Failures are scripted with [`OAuthArm`].
use super::{reply, Resp};
use base64::Engine as _;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::Duration;

/// The client id the authorize page requires (the core's test-hooks SIWC client id).
pub const MOCK_TEST_CLIENT_ID: &str = "pidroid-test-client";
/// The client id the authorize page hands back, which the token endpoint then requires (the real
/// service issues one per agent).
pub const MOCK_ISSUED_CLIENT_ID: &str = "pidroid-test-issued";

/// `CHATGPT.scopes` (`providers/oauth.rs`), which the token answer grants.
const SCOPES: [&str; 6] = [
    "openid",
    "profile",
    "email",
    "offline_access",
    "resource.invoke",
    "chatgpt.tokens.use.direct",
];
const DIRECT_SCOPE: &str = "chatgpt.tokens.use.direct";
const HTML: &str = "text/html; charset=utf-8";
const JSON: &str = "application/json";

/// A scripted misbehaviour ([`MockProvider::arm_oauth`](super::MockProvider::arm_oauth)). Each
/// applies to the next matching request once, except `ExpiresIn`, which holds until re-armed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum OAuthArm {
    /// The next token request (any grant, or the OpenRouter key exchange): `400 invalid_grant`.
    InvalidGrant,
    /// The next authorize page's `Allow` leads to `?error=not_eligible&state=…`.
    NotEligible,
    /// The next token answer (exchange or refresh) grants no `chatgpt.tokens.use.direct`.
    MissingScope,
    /// The next code exchange answers without `id_token`.
    MissingIdToken,
    /// The next refresh answers without `refresh_token` and keeps the old one live.
    NoRefreshToken,
    /// The next token request: `503`.
    ServerError,
    /// The next token request waits this long before answering.
    Stall(Duration),
    /// Token answers say `expires_in: <n>` (seconds) from now on.
    ExpiresIn(i64),
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    ChatGpt,
    OpenRouter,
}

struct Code {
    kind: Kind,
    challenge: String,
    /// The ChatGPT `redirect_uri` the exchange must repeat.
    redirect_uri: String,
}

#[derive(Default)]
struct Inner {
    codes: HashMap<String, Code>,
    refresh: HashSet<String>,
    access: HashSet<String>,
    keys: HashSet<String>,
    issued: Vec<String>,
    arms: Vec<OAuthArm>,
    expires_in: Option<i64>,
    n_code: u64,
    n_access: u64,
    n_refresh: u64,
    n_key: u64,
    exchanges: u64,
    refreshes: u64,
    /// The live tokens model requests carried ([`OAuthState::bearers`]).
    bearers: Vec<String>,
}

/// What the OAuth routes keep between requests.
#[derive(Default)]
pub(crate) struct OAuthState(Mutex<Inner>);

impl OAuthState {
    pub(crate) fn arm(&self, arm: OAuthArm) {
        let mut s = self.0.lock().unwrap();
        match arm {
            OAuthArm::ExpiresIn(n) => s.expires_in = Some(n),
            other => s.arms.push(other),
        }
    }

    pub(crate) fn exchanges(&self) -> u64 {
        self.0.lock().unwrap().exchanges
    }

    pub(crate) fn refreshes(&self) -> u64 {
        self.0.lock().unwrap().refreshes
    }

    pub(crate) fn issued(&self) -> Vec<String> {
        self.0.lock().unwrap().issued.clone()
    }

    /// Whether the request carries a live access token or key (`Authorization: Bearer <t>`, or the
    /// token in `x-api-key`).
    /// Each live one is recorded ([`OAuthState::bearers`]).
    pub(crate) fn bearer_live(&self, headers: &HashMap<String, String>) -> bool {
        let mut s = self.0.lock().unwrap();
        let candidates = [
            headers
                .get("authorization")
                .and_then(|v| v.strip_prefix("Bearer ")),
            headers.get("x-api-key").map(String::as_str),
        ];
        let found = candidates
            .into_iter()
            .flatten()
            .find(|t| s.access.contains(*t) || s.keys.contains(*t))
            .map(str::to_string);
        match found {
            Some(t) => {
                s.bearers.push(t);
                true
            }
            None => false,
        }
    }

    /// Takes the first armed arm `pick` accepts.
    fn take(&self, pick: impl Fn(&OAuthArm) -> bool) -> Option<OAuthArm> {
        take_in(&mut self.0.lock().unwrap(), pick)
    }

    /// The live access tokens and keys model requests carried, in order.
    pub(crate) fn bearers(&self) -> Vec<String> {
        self.0.lock().unwrap().bearers.clone()
    }
}

/// [`OAuthState::take`] under a guard the caller holds.
fn take_in(s: &mut Inner, pick: impl Fn(&OAuthArm) -> bool) -> Option<OAuthArm> {
    let i = s.arms.iter().position(pick)?;
    Some(s.arms.remove(i))
}

/// Answers an OAuth route, or None when `path` is not one.
pub(crate) async fn serve(
    state: &OAuthState,
    method: &str,
    path: &str,
    query: &str,
    body: &str,
) -> Option<Resp> {
    Some(match (method, path) {
        ("GET", "/api/accounts/authorize") => authorize(state, query),
        ("GET", "/auth") => openrouter_page(state, query),
        ("POST", "/api/accounts/oauth/token") => token(state, body).await,
        ("POST", "/api/v1/auth/keys") => keys(state, body).await,
        _ => return None,
    })
}

pub(super) fn params(text: &str) -> HashMap<String, String> {
    form_urlencoded::parse(text.as_bytes())
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect()
}

fn bad_request(why: &str) -> Resp {
    reply(
        400,
        Some(JSON),
        &[],
        json!({"error": "invalid_request", "error_description": why}).to_string(),
    )
}

fn invalid_grant() -> Resp {
    reply(
        400,
        Some(JSON),
        &[],
        json!({"error": "invalid_grant"}).to_string(),
    )
}

pub(super) fn s256(verifier: &str) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// `<base>?<query>` (or `&` when `base` already has a query).
pub(super) fn with_query(base: &str, query: &str) -> String {
    format!(
        "{base}{}{query}",
        if base.contains('?') { '&' } else { '?' }
    )
}

pub(super) fn enc(v: &str) -> String {
    form_urlencoded::byte_serialize(v.as_bytes()).collect()
}

fn escape(v: &str) -> String {
    v.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub(super) fn page(provider: &str, allow: &str, deny: &str) -> Resp {
    reply(
        200,
        Some(HTML),
        &[("cache-control", "no-store".into())],
        format!(
            "<!doctype html><html><head><title>Mock {provider}</title></head><body>\
             <p>Mock {provider} sign-in. PiDroid asks for access.</p>\
             <p><a href=\"{}\">Allow</a> <a href=\"{}\">Deny</a></p></body></html>",
            escape(allow),
            escape(deny)
        ),
    )
}

fn new_code(s: &mut Inner, kind: Kind, challenge: &str, redirect_uri: &str) -> String {
    s.n_code += 1;
    let code = format!("mock-code-{}", s.n_code);
    s.codes.insert(
        code.clone(),
        Code {
            kind,
            challenge: challenge.to_string(),
            redirect_uri: redirect_uri.to_string(),
        },
    );
    code
}

/// `GET /api/accounts/authorize`.
fn authorize(state: &OAuthState, query: &str) -> Resp {
    let q = params(query);
    let get = |k: &str| q.get(k).map(String::as_str).unwrap_or("");
    if get("client_id") != MOCK_TEST_CLIENT_ID {
        return bad_request("unknown client_id");
    }
    if get("response_type") != "code" || get("code_challenge_method") != "S256" {
        return bad_request("response_type=code and code_challenge_method=S256 required");
    }
    let (redirect, st, challenge) = (get("redirect_uri"), get("state"), get("code_challenge"));
    if redirect.is_empty() || st.is_empty() || challenge.is_empty() {
        return bad_request("redirect_uri, state and code_challenge required");
    }
    let not_eligible = state.take(|a| *a == OAuthArm::NotEligible).is_some();
    let allow = if not_eligible {
        with_query(redirect, &format!("error=not_eligible&state={}", enc(st)))
    } else {
        let code = new_code(
            &mut state.0.lock().unwrap(),
            Kind::ChatGpt,
            challenge,
            redirect,
        );
        with_query(
            redirect,
            &format!(
                "code={code}&state={}&client_id={MOCK_ISSUED_CLIENT_ID}",
                enc(st)
            ),
        )
    };
    let deny = with_query(redirect, &format!("error=access_denied&state={}", enc(st)));
    page("ChatGPT", &allow, &deny)
}

/// `GET /auth` (OpenRouter).
fn openrouter_page(state: &OAuthState, query: &str) -> Resp {
    let q = params(query);
    let get = |k: &str| q.get(k).map(String::as_str).unwrap_or("");
    let (callback, challenge) = (get("callback_url"), get("code_challenge"));
    if callback.is_empty() || challenge.is_empty() || get("code_challenge_method") != "S256" {
        return bad_request("callback_url, code_challenge and code_challenge_method=S256 required");
    }
    let code = new_code(
        &mut state.0.lock().unwrap(),
        Kind::OpenRouter,
        challenge,
        "",
    );
    page(
        "OpenRouter",
        &with_query(callback, &format!("code={code}")),
        &with_query(callback, "error=access_denied"),
    )
}

/// The arms every token request honours first: stall, then an error answer.
async fn pre_arms(state: &OAuthState) -> Option<Resp> {
    let any = |a: &OAuthArm| {
        matches!(
            a,
            OAuthArm::InvalidGrant | OAuthArm::ServerError | OAuthArm::Stall(_)
        )
    };
    let stall = state.take(|a| matches!(a, OAuthArm::Stall(_)));
    if let Some(OAuthArm::Stall(d)) = stall {
        tokio::time::sleep(d).await;
    }
    match state.take(any) {
        Some(OAuthArm::InvalidGrant) => Some(invalid_grant()),
        Some(OAuthArm::ServerError) => Some(reply(
            503,
            Some(JSON),
            &[],
            json!({"error": "server_error"}).to_string(),
        )),
        _ => None,
    }
}

/// `POST /api/accounts/oauth/token`. After the stall and error arms, the request is answered under
/// one lock guard, so two requests spending one code or refresh token cannot both succeed.
async fn token(state: &OAuthState, body: &str) -> Resp {
    let f = params(body);
    let get = |k: &str| f.get(k).map(String::as_str).unwrap_or("");
    let grant = get("grant_type");
    {
        let mut s = state.0.lock().unwrap();
        match grant {
            "authorization_code" => s.exchanges += 1,
            "refresh_token" => s.refreshes += 1,
            _ => {}
        }
    }
    if let Some(r) = pre_arms(state).await {
        return r;
    }
    if get("client_id") != MOCK_ISSUED_CLIENT_ID {
        return invalid_grant();
    }
    let mut s = state.0.lock().unwrap();
    let (id_token, rotate) = match grant {
        "authorization_code" => {
            // A code is single use: spent by any attempt.
            let Some(code) = s.codes.remove(get("code")) else {
                return invalid_grant();
            };
            if code.kind != Kind::ChatGpt
                || s256(get("code_verifier")) != code.challenge
                || get("redirect_uri") != code.redirect_uri
            {
                return invalid_grant();
            }
            let skip = take_in(&mut s, |a| *a == OAuthArm::MissingIdToken).is_some();
            (!skip, true)
        }
        "refresh_token" => {
            if !s.refresh.contains(get("refresh_token")) {
                return invalid_grant();
            }
            let keep = take_in(&mut s, |a| *a == OAuthArm::NoRefreshToken).is_some();
            if !keep {
                s.refresh.remove(get("refresh_token"));
            }
            (false, !keep)
        }
        _ => return bad_request("unsupported grant_type"),
    };
    let no_scope = take_in(&mut s, |a| *a == OAuthArm::MissingScope).is_some();
    s.n_access += 1;
    let access = format!("mock-access-{}", s.n_access);
    s.access.insert(access.clone());
    s.issued.push(access.clone());
    let scope: Vec<&str> = SCOPES
        .iter()
        .copied()
        .filter(|sc| !(no_scope && *sc == DIRECT_SCOPE))
        .collect();
    let mut out = json!({
        "access_token": access,
        "scope": scope.join(" "),
        "expires_in": s.expires_in.unwrap_or(3600),
    });
    if id_token {
        out["id_token"] = json!("mock-id-token");
    }
    if rotate {
        s.n_refresh += 1;
        let refresh = format!("mock-refresh-{}", s.n_refresh);
        s.refresh.insert(refresh.clone());
        s.issued.push(refresh.clone());
        out["refresh_token"] = json!(refresh);
    }
    reply(200, Some(JSON), &[], out.to_string())
}

/// `POST /api/v1/auth/keys` (OpenRouter's code exchange).
async fn keys(state: &OAuthState, body: &str) -> Resp {
    state.0.lock().unwrap().exchanges += 1;
    if let Some(r) = pre_arms(state).await {
        return r;
    }
    let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let text = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let mut s = state.0.lock().unwrap();
    let Some(code) = s.codes.remove(&text("code")) else {
        return invalid_grant();
    };
    if code.kind != Kind::OpenRouter
        || text("code_challenge_method") != "S256"
        || s256(&text("code_verifier")) != code.challenge
    {
        return invalid_grant();
    }
    s.n_key += 1;
    let key = format!("mock-or-key-{}", s.n_key);
    s.keys.insert(key.clone());
    s.issued.push(key.clone());
    reply(200, Some(JSON), &[], json!({"key": key}).to_string())
}
