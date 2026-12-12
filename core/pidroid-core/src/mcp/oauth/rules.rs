//! The pure rules of an MCP sign-in, ported from pi-mcp 1.8.0 (`PMO/discovery.js`, `PMO/flow.js`)
//! and pinned to it by the shared vectors in `tests/fixtures/mcp-oauth-vectors.json`
//! (`runtime-js/test/mcp-oauth-parity.test.mjs` runs pi-mcp's own functions on them). Where PiDroid is
//! stricter (design, "Where PiDroid is stricter than pi-mcp"), the vectors' `differences` say so.
//! No I/O here: discovery and the flow call these.

use url::Url;

/// What a `WWW-Authenticate` header asks for (`PMO/discovery.js` L20–L45).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Challenge {
    /// The scheme is `Bearer`. A `DPoP` challenge is parsed as pi-mcp does but is not one PiDroid
    /// answers, so it makes no server need a sign-in (P4).
    pub bearer: bool,
    /// Where the server's protected resource metadata is, when the value is a URL.
    pub resource_metadata: Option<Url>,
    /// The scope the server asks for.
    pub scope: Option<String>,
    /// The OAuth error code, such as `insufficient_scope`.
    pub error: Option<String>,
}

/// JavaScript's `\s` (WhiteSpace and LineTerminator), which pi-mcp's regular expressions,
/// `trimStart` and `split` use. It differs from [`char::is_whitespace`] at U+0085 and U+FEFF.
fn js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{0B}' | '\u{0C}' | '\r' | ' ' | '\u{A0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200A}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202F}'
                | '\u{205F}'
                | '\u{3000}'
                | '\u{FEFF}'
    )
}

/// The value of the first `<name>=` in `header` that starts the header or follows a comma or
/// space, quoted or bare; an empty value is absent. A port of pi-mcp's
/// `/(?:^|[,\s])name=(?:"([^"]*)"|([^\s,]+))/i` (`PMO/discovery.js` L20–L24), including its quirks:
/// the first match wins even when its value is empty, and an unclosed quote is part of a bare value.
fn field(header: &str, name: &str) -> Option<String> {
    let mut prev: Option<char> = None;
    for (i, c) in header.char_indices() {
        let starts = prev.is_none_or(|p| p == ',' || js_space(p));
        prev = Some(c);
        if !starts {
            continue;
        }
        let rest = &header[i..];
        let Some(key) = rest.get(..name.len()) else {
            continue;
        };
        if !key.eq_ignore_ascii_case(name) {
            continue;
        }
        let Some(value) = rest[name.len()..].strip_prefix('=') else {
            continue;
        };
        if let Some(quoted) = value.strip_prefix('"') {
            if let Some(end) = quoted.find('"') {
                return Some(quoted[..end].to_owned()).filter(|v| !v.is_empty());
            }
        }
        let end = value
            .find(|c: char| c == ',' || js_space(c))
            .unwrap_or(value.len());
        if end > 0 {
            return Some(value[..end].to_owned());
        }
    }
    None
}

/// Parses a `WWW-Authenticate` header as pi-mcp's `parseWwwAuthenticate` does: a scheme other than
/// `Bearer` or `DPoP` (in any case) gives nothing; field names match in any case; a
/// `resource_metadata` that is not a URL is absent.
pub fn parse_www_authenticate(h: Option<&str>) -> Challenge {
    let Some(header) = h.filter(|h| !h.is_empty()) else {
        return Challenge::default();
    };
    let scheme = header
        .trim_start_matches(js_space)
        .split(js_space)
        .next()
        .unwrap_or("")
        .to_lowercase();
    if scheme != "bearer" && scheme != "dpop" {
        return Challenge::default();
    }
    Challenge {
        bearer: scheme == "bearer",
        resource_metadata: field(header, "resource_metadata").and_then(|u| Url::parse(&u).ok()),
        scope: field(header, "scope"),
        error: field(header, "error"),
    }
}

/// `/.well-known/<kind><path>`'s path part: the path without one trailing slash, empty for `/`
/// (`PMO/discovery.js` L17–L19).
fn path_suffix(path: &str) -> &str {
    path.strip_suffix('/').unwrap_or(path)
}

/// `reference` resolved against `url`'s origin, as `new URL(reference, url.origin)` does.
fn on_origin(url: &Url, reference: &str) -> Option<Url> {
    Url::parse(&url.origin().ascii_serialization())
        .ok()?
        .join(reference)
        .ok()
}

/// The protected resource metadata URLs to try, in order (`PMO/discovery.js` L52–L62): the
/// challenged URL alone; else the path-inserted well-known URL, then the root one when the
/// server's path is not `/`.
pub fn prm_urls(server: &Url, challenged: Option<&Url>) -> Vec<Url> {
    if let Some(url) = challenged {
        return vec![url.clone()];
    }
    let path = server.path();
    let mut refs = vec![format!(
        "/.well-known/oauth-protected-resource{}",
        path_suffix(path)
    )];
    if path != "/" {
        refs.push("/.well-known/oauth-protected-resource".to_owned());
    }
    refs.iter().filter_map(|r| on_origin(server, r)).collect()
}

/// The authorization server metadata URLs for `issuer`, in order
/// (`buildAuthorizationServerDiscoveryUrls`, `PMO/discovery.js` L69–L79): RFC 8414 and OIDC with
/// path insertion, then OIDC path appending when the issuer has a path. `None` when `issuer` is not
/// a URL.
pub fn as_metadata_urls(issuer: &str) -> Option<Vec<Url>> {
    let issuer = Url::parse(issuer).ok()?;
    let path = path_suffix(issuer.path());
    let mut refs = vec![
        format!("/.well-known/oauth-authorization-server{path}"),
        format!("/.well-known/openid-configuration{path}"),
    ];
    if !path.is_empty() {
        refs.push(format!("{path}/.well-known/openid-configuration"));
    }
    refs.iter().map(|r| on_origin(&issuer, r)).collect()
}

/// `path` with one trailing slash, for a segment-wise prefix test.
fn with_slash(path: &str) -> String {
    if path.ends_with('/') {
        path.to_owned()
    } else {
        format!("{path}/")
    }
}

/// The `resource` to request, from the PRM's `resource` (`selectResource`, `PMO/discovery.js`
/// L141–L155): it must have the server's origin, and the server's path must start with its path.
/// The PRM's string is returned as listed.
/// The error carries nothing: the caller has one message for every invalid PRM (P3).
#[allow(clippy::result_unit_err)]
pub fn select_resource(server: &Url, prm_resource: &str) -> Result<String, ()> {
    let mut requested = server.clone();
    requested.set_fragment(None);
    let configured = Url::parse(prm_resource).map_err(|_| ())?;
    if requested.origin().ascii_serialization() != configured.origin().ascii_serialization() {
        return Err(());
    }
    if !with_slash(requested.path()).starts_with(&with_slash(configured.path())) {
        return Err(());
    }
    Ok(prm_resource.to_owned())
}

/// The `resource` for a server without a PRM: its URL without the fragment, and without a trailing
/// slash unless the path is `/` (`SPEC/index.mdx` L217–L252). pi-mcp sends none here (a difference
/// in the vectors).
pub fn canonical_resource(server: &Url) -> String {
    let mut url = server.clone();
    url.set_fragment(None);
    if url.path() != "/" {
        if let Some(path) = url.path().strip_suffix('/').map(str::to_owned) {
            url.set_path(&path);
        }
    }
    url.into()
}

/// The space-separated scopes in `scope`, split as JavaScript's `split(/\s+/)` with empties dropped.
fn scopes(scope: &str) -> impl Iterator<Item = &str> {
    scope.split(js_space).filter(|s| !s.is_empty())
}

/// The scope of a step-up sign-in: the granted scopes then the challenged ones, without repeats
/// (`stepUpScope`, `PMO/flow.js` L164–L169). `None` without a challenged scope.
pub fn step_up_scope(granted: Option<&str>, challenged: Option<&str>) -> Option<String> {
    let challenged = challenged.filter(|c| !c.is_empty())?;
    let mut out: Vec<&str> = Vec::new();
    for s in granted.into_iter().chain([challenged]).flat_map(scopes) {
        if !out.contains(&s) {
            out.push(s);
        }
    }
    Some(out.join(" "))
}

/// The scope to request: the challenge's, else the PRM's `scopes_supported` joined (an empty one
/// falls through, as `||` does in `PMO/flow.js` L201), else none. Then `offline_access` is added
/// when the authorization server lists it and the scope lacks it (D11), so a phone gets a refresh
/// token.
pub fn pick_scope(
    challenged: Option<&str>,
    prm_scopes: Option<&[String]>,
    as_scopes: Option<&[String]>,
) -> Option<String> {
    const OFFLINE: &str = "offline_access";
    let scope = challenged
        .filter(|c| !c.is_empty())
        .map(str::to_owned)
        .or_else(|| prm_scopes.map(|s| s.join(" ")).filter(|s| !s.is_empty()));
    let as_lists = as_scopes.is_some_and(|s| s.iter().any(|s| s == OFFLINE));
    match scope {
        Some(s) if as_lists && !scopes(&s).any(|s| s == OFFLINE) => Some(format!("{s} {OFFLINE}")),
        None if as_lists => Some(OFFLINE.to_owned()),
        other => other,
    }
}

/// Why an authorization response's `iss` fails the RFC 9207 check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssError {
    /// `iss` is not the expected issuer, or appears more than once.
    Mismatch,
    /// The authorization server advertises `iss` but the response has none.
    Missing,
}

/// The RFC 9207 `iss` check (design, "The `iss` check"): any `iss` must be the expected issuer
/// byte for byte (the values are already form-decoded; no case, port, slash or percent
/// normalization); a repeated `iss` is a mismatch; a missing one fails only when the authorization
/// server advertises `authorization_response_iss_parameter_supported`.
pub fn check_iss(expected: &str, advertised: bool, iss: &[&str]) -> Result<(), IssError> {
    match iss {
        [] if advertised => Err(IssError::Missing),
        [] => Ok(()),
        [one] if *one == expected => Ok(()),
        _ => Err(IssError::Mismatch),
    }
}
