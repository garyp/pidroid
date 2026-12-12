//! Discovery (design "Discovery", D5; plan P2, P3): from the server URL the user typed, find its
//! protected resource metadata (RFC 9728), its authorization server and that server's metadata
//! (RFC 8414, OpenID Connect Discovery), then the `resource` and `scope` to request. pi-mcp
//! 1.8.0's order (`PMO/discovery.js` `discoverOAuthServerInfo`), stricter where the spec says
//! MUST (design, "Where PiDroid is stricter than pi-mcp"):
//!
//! - an invalid PRM fails the sign-in instead of falling back to the origin (P3);
//! - the issuer must be identical to the listed one, without trimming a slash (D15);
//! - `code_challenge_methods_supported` must be present and list `S256`;
//! - the endpoints must be https;
//! - the `resource` is always sent, the canonical server URI without a PRM.
//!
//! Every request goes through one [`DiscoveredHttp`], which DCR then reuses (preflight F30).
//! No URL with userinfo is requested or kept (controller ruling, Task 5).

use serde_json::Value;
use url::Url;

use super::rules::{
    as_metadata_urls, canonical_resource, pick_scope, prm_urls, select_resource, step_up_scope,
    Challenge,
};
use crate::egress::auth_http::{has_userinfo, AuthHttpError, DiscoveredHttp};

/// The authorization server's metadata, validated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AsMetadata {
    /// Identical to the expected issuer.
    pub issuer: String,
    pub authorization_endpoint: Url,
    pub token_endpoint: Url,
    pub registration_endpoint: Option<Url>,
    pub scopes_supported: Option<Vec<String>>,
    /// `token_endpoint_auth_methods_supported`.
    pub token_auth_methods: Option<Vec<String>>,
    /// `client_id_metadata_document_supported: true`.
    pub cimd_supported: bool,
    /// `authorization_response_iss_parameter_supported: true` (RFC 9207).
    pub iss_supported: bool,
}

/// What a sign-in needs from discovery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Discovered {
    /// The expected issuer: the PRM's first authorization server as listed, or the server's
    /// origin without a trailing slash when there is no PRM (P2).
    pub issuer: String,
    pub metadata: AsMetadata,
    /// The `resource` of every authorization and token request (RFC 8707).
    pub resource: String,
    /// The `scope` to request; `None`: none.
    pub scope: Option<String>,
    /// The PRM's `scopes_supported`.
    pub prm_scopes: Option<Vec<String>>,
}

/// Why an MCP sign-in failed. [`Self::reason`] gives the design's Copy text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignInFail {
    /// No PRM and no metadata at the origin, or no metadata URL of the issuer answered.
    NoSignInPage,
    /// A PRM or metadata document failed a check.
    DetailsInvalid,
    /// `code_challenge_methods_supported` is absent or lacks `S256`.
    NoPkce,
    /// http, a private address, an IP literal or userinfo.
    NotContacted,
    CannotRegister,
    /// The authorization response's `iss` is not the issuer.
    OtherService,
    /// An OAuth error code from `host`.
    Answered {
        host: String,
        code: String,
    },
    Http(u16),
    TimedOut,
    /// Not JSON, or over 64 KiB.
    NotUnderstood,
    /// The connection failed (no DNS answer, refused, reset): 2h's `the network failed`. Not in
    /// the plan's list, which has no reason for it (Task 5 decision).
    Network,
    /// The user cancelled. The app shows `Sign-in cancelled.` (P8) rather than this reason.
    Cancelled,
}

impl SignInFail {
    /// The Copy reason after `Sign-in failed: `.
    pub fn reason(&self, server: &str) -> String {
        match self {
            Self::NoSignInPage => format!("{server} does not say where to sign in"),
            Self::DetailsInvalid => "the sign-in service's details are not valid".into(),
            Self::NoPkce => "the sign-in service does not support PKCE".into(),
            Self::NotContacted => format!("{server} {}", AuthHttpError::NotPublic),
            Self::CannotRegister => format!(
                "{server} does not let PiDroid register. Enter a client ID in the server's settings."
            ),
            Self::OtherService => "the answer came from another sign-in service".into(),
            Self::Answered { host, code } => format!("{host} answered {code}"),
            Self::Http(status) => format!("HTTP {status}"),
            Self::TimedOut => "timed out".into(),
            Self::NotUnderstood => "the answer was not understood".into(),
            Self::Network => AuthHttpError::Network.to_string(),
            Self::Cancelled => "cancelled".into(),
        }
    }
}

impl From<AuthHttpError> for SignInFail {
    fn from(e: AuthHttpError) -> Self {
        match e {
            // An origin discovery did not allow: only a URL that does not parse gets here.
            AuthHttpError::NotPublic | AuthHttpError::OriginNotAllowed => Self::NotContacted,
            AuthHttpError::Timeout => Self::TimedOut,
            AuthHttpError::TooLarge => Self::NotUnderstood,
            AuthHttpError::Network => Self::Network,
        }
    }
}

/// The PRM fields discovery uses (`PMO/types.js` `parseProtectedResourceMetadata`).
struct Prm {
    resource: String,
    /// Never empty.
    authorization_servers: Vec<String>,
    scopes_supported: Option<Vec<String>>,
}

/// A GET's outcome: a 2xx body, or a miss (a 4xx or 502: "not here", `PMO/discovery.js`
/// `isDiscoveryMiss`). Any other status fails with [`SignInFail::Http`].
enum Fetched {
    Found(Value),
    Miss,
}

/// GETs `url` and reads a 2xx answer as JSON; `bad_json` is the failure for a body that is not.
async fn fetch(
    http: &DiscoveredHttp,
    url: &Url,
    bad_json: SignInFail,
) -> Result<Fetched, SignInFail> {
    let answer = http.get_json(url.as_str()).await?;
    match answer.status {
        200..=299 => serde_json::from_slice(&answer.body)
            .map(Fetched::Found)
            .map_err(|_| bad_json),
        400..=499 | 502 => Ok(Fetched::Miss),
        status => Err(SignInFail::Http(status)),
    }
}

/// Runs discovery's steps 1–6 for `server`. `challenge` is the 401's recorded for the server's
/// current generation; `step_up_from` is the granted scope of a step-up sign-in.
pub async fn discover(
    http: &mut DiscoveredHttp,
    server: &Url,
    challenge: Option<&Challenge>,
    step_up_from: Option<&str>,
) -> Result<Discovered, SignInFail> {
    if server.scheme() != "https" || has_userinfo(server) {
        return Err(SignInFail::NotContacted);
    }
    // 1. The PRM: the challenged URL alone, else the path-inserted then the root well-known URL.
    let challenged = challenge.and_then(|c| c.resource_metadata.as_ref());
    http.allow(server);
    if let Some(url) = challenged {
        http.allow(url);
    }
    let mut prm = None;
    for url in prm_urls(server, challenged) {
        // P3: a PRM that is not JSON fails like any other invalid PRM.
        if let Fetched::Found(v) = fetch(http, &url, SignInFail::DetailsInvalid).await? {
            prm = Some(parse_prm(&v).ok_or(SignInFail::DetailsInvalid)?);
            break;
        }
    }
    // 5. The resource, checked now so a PRM naming another server fails before any AS request.
    let resource = match &prm {
        Some(p) => select_resource(server, &p.resource).map_err(|()| SignInFail::DetailsInvalid)?,
        None => canonical_resource(server),
    };

    // 2. The first listed authorization server, kept as listed; with no PRM at all (every
    // candidate a miss), the origin (D5, `PMO/discovery.js` L125) without a trailing slash (P2).
    let issuer = match &prm {
        Some(p) => p.authorization_servers[0].clone(),
        None => server.origin().ascii_serialization(),
    };
    let issuer_url = Url::parse(&issuer).map_err(|_| SignInFail::DetailsInvalid)?;
    if issuer_url.scheme() != "https" || has_userinfo(&issuer_url) {
        return Err(SignInFail::NotContacted);
    }
    // Every metadata URL stays on the issuer's origin: an issuer path such as `//host` would make
    // the appended OIDC URL scheme-relative (controller ruling, Task 5).
    let metadata_urls = as_metadata_urls(&issuer).ok_or(SignInFail::DetailsInvalid)?;
    if metadata_urls
        .iter()
        .any(|u| u.origin() != issuer_url.origin() || has_userinfo(u))
    {
        return Err(SignInFail::DetailsInvalid);
    }
    http.allow(&issuer_url);

    // 3. The metadata URLs in order; a miss tries the next.
    let mut found = None;
    for url in &metadata_urls {
        if let Fetched::Found(v) = fetch(http, url, SignInFail::NotUnderstood).await? {
            found = Some(v);
            break;
        }
    }
    let metadata = check_metadata(&issuer, &found.ok_or(SignInFail::NoSignInPage)?)?;

    // 4. Registration (DCR) shares this client; the exchange and refresh get their own (F30).
    http.allow(&metadata.token_endpoint);
    if let Some(r) = &metadata.registration_endpoint {
        http.allow(r);
    }

    // 6. The scope: the challenge's (a step-up's union with the granted scope), else the PRM's.
    let challenged_scope = challenge.and_then(|c| c.scope.as_deref());
    let asked = match step_up_from {
        Some(granted) => step_up_scope(Some(granted), challenged_scope),
        None => challenged_scope.map(str::to_owned),
    };
    let prm_scopes = prm.and_then(|p| p.scopes_supported);
    let scope = pick_scope(
        asked.as_deref(),
        prm_scopes.as_deref(),
        metadata.scopes_supported.as_deref(),
    );
    Ok(Discovered {
        issuer,
        metadata,
        resource,
        scope,
        prm_scopes,
    })
}

/// `None` and `""` count as absent, as pi-mcp's `absent` does (`PMO/types.js`).
fn absent(v: Option<&Value>) -> bool {
    matches!(v, None | Some(Value::Null)) || v.and_then(Value::as_str) == Some("")
}

/// An optional list of strings: absent or `null` is `Some(None)`; any other non-list is `None`.
fn strings(v: Option<&Value>) -> Option<Option<Vec<String>>> {
    match v {
        None | Some(Value::Null) => Some(None),
        Some(Value::Array(a)) => a
            .iter()
            .map(|s| s.as_str().map(str::to_owned))
            .collect::<Option<Vec<_>>>()
            .map(Some),
        Some(_) => None,
    }
}

/// An http(s) URL string, as pi-mcp's `safeUrl`.
fn http_url(s: &str) -> Option<Url> {
    let url = Url::parse(s).ok()?;
    matches!(url.scheme(), "http" | "https").then_some(url)
}

/// An https endpoint without userinfo (`SPEC/security-considerations.mdx` L42).
fn endpoint(v: Option<&Value>) -> Option<Url> {
    let url = http_url(v?.as_str()?)?;
    (url.scheme() == "https" && !has_userinfo(&url)).then_some(url)
}

/// `parseProtectedResourceMetadata`: an object, an http(s) `resource` (kept as listed, as
/// `selectResource` returns it), `authorization_servers` a non-empty list of http(s) URLs (stricter
/// than pi-mcp, which falls back to the origin without one: the PRM MUST name one,
/// `SPEC/authorization-server-discovery.mdx` L13–L15, and P3 falls back only on a miss),
/// `scopes_supported` a list of strings.
fn parse_prm(v: &Value) -> Option<Prm> {
    let o = v.as_object()?;
    let resource = o.get("resource")?.as_str()?;
    http_url(resource)?;
    let authorization_servers = strings(o.get("authorization_servers"))??;
    if authorization_servers.is_empty()
        || !authorization_servers.iter().all(|s| http_url(s).is_some())
    {
        return None;
    }
    Some(Prm {
        resource: resource.to_owned(),
        authorization_servers,
        scopes_supported: strings(o.get("scopes_supported"))?,
    })
}

/// Step 4: the metadata's checks, then its fields.
fn check_metadata(expected_issuer: &str, v: &Value) -> Result<AsMetadata, SignInFail> {
    use SignInFail::DetailsInvalid as Bad;
    let o = v.as_object().ok_or(Bad)?;
    // Identical, byte for byte (`SPEC/authorization-server-discovery.mdx` L94, D15).
    if o.get("issuer").and_then(Value::as_str) != Some(expected_issuer) {
        return Err(Bad);
    }
    let response_types = strings(o.get("response_types_supported"))
        .flatten()
        .ok_or(Bad)?;
    if !response_types.iter().any(|t| t == "code") {
        return Err(Bad);
    }
    let authorization_endpoint = endpoint(o.get("authorization_endpoint")).ok_or(Bad)?;
    let token_endpoint = endpoint(o.get("token_endpoint")).ok_or(Bad)?;
    let registration_endpoint = if absent(o.get("registration_endpoint")) {
        None
    } else {
        Some(endpoint(o.get("registration_endpoint")).ok_or(Bad)?)
    };
    let scopes_supported = strings(o.get("scopes_supported")).ok_or(Bad)?;
    let token_auth_methods = strings(o.get("token_endpoint_auth_methods_supported")).ok_or(Bad)?;
    let pkce = strings(o.get("code_challenge_methods_supported")).ok_or(Bad)?;
    // `SPEC/security-considerations.mdx` L55–L59: refuse without S256, and without the list too.
    if !pkce.is_some_and(|m| m.iter().any(|m| m == "S256")) {
        return Err(SignInFail::NoPkce);
    }
    let flag = |k: &str| o.get(k).and_then(Value::as_bool) == Some(true);
    Ok(AsMetadata {
        issuer: expected_issuer.to_owned(),
        authorization_endpoint,
        token_endpoint,
        registration_endpoint,
        scopes_supported,
        token_auth_methods,
        cimd_supported: flag("client_id_metadata_document_supported"),
        iss_supported: flag("authorization_response_iss_parameter_supported"),
    })
}
