//! Header-only secret placeholder binding (OD-30, spec §7.3).
//!
//! JS only ever sees the placeholder `pidroid-secret:<name>`. [`check_and_substitute`] swaps
//! it for `<prefix><value>` when, and only when, all of these hold:
//! - the header name matches the binding's header (case-insensitive);
//! - the header value is exactly `<prefix>pidroid-secret:<name>`;
//! - the request origin is one of the binding's origins.
//!
//! The substring `pidroid-secret:` anywhere else (method, URL, any other header name or value,
//! body) refuses the request with `PlaceholderMisuse` before any byte is sent.

use std::fmt;

use serde::{Deserialize, Serialize};
use url::Url;

use super::{origin_of, EgressError};

/// Marks a placeholder; `pidroid-secret:<name>` stands for the secret bound as `<name>`.
pub const PLACEHOLDER_MARKER: &str = "pidroid-secret:";

/// Where a named secret may be sent. Sealed with its value in `keys/secrets.sealed`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretBinding {
    /// The `<name>` in `pidroid-secret:<name>`.
    pub name: String,
    /// Origins (`scheme://host[:port]`) the secret may be sent to.
    pub origins: Vec<String>,
    /// The only header that may carry it, matched case-insensitively.
    pub header: String,
    /// Text before the placeholder in the header value (e.g. `"Bearer "`), kept on substitution.
    pub prefix: String,
    /// `Some(provider)` marks a model-provider credential; its origins fall under the model
    /// gateway's daily budget (Task 15).
    #[serde(default)]
    pub provider: Option<String>,
}

impl SecretBinding {
    /// The placeholder JS uses for this secret.
    pub fn placeholder(&self) -> String {
        format!("{PLACEHOLDER_MARKER}{}", self.name)
    }
}

/// One request header.
#[derive(Clone)]
pub struct PreparedHeader {
    pub name: String,
    pub value: String,
    /// `Some(origins)` once the value holds a substituted secret: the normalised origins of
    /// its binding, the only ones it may be sent to.
    pub secret_origins: Option<Vec<String>>,
    /// `Some((url, secret))` once the value holds an MCP server's token (the secret
    /// `mcp-<name>`): the exact endpoint URL (no fragment) it may be sent to. Egress drops the
    /// header on a later hop to any other URL, a pinned hop, or once the server is off.
    pub mcp_token: Option<(Url, String)>,
    /// `Some(provider)` once the value holds a model provider's key (a binding marked
    /// `provider`): egress drops the header on a later hop that matches none of that
    /// provider's model routes.
    pub provider_key: Option<String>,
}

impl PreparedHeader {
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            value: value.into(),
            secret_origins: None,
            mcp_token: None,
            provider_key: None,
        }
    }
}

impl fmt::Debug for PreparedHeader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let value = if self.secret_origins.is_some() {
            "<secret>"
        } else {
            self.value.as_str()
        };
        f.debug_struct("PreparedHeader")
            .field("name", &self.name)
            .field("value", &value)
            .field("secret_origins", &self.secret_origins)
            .finish()
    }
}

/// A request as Rust will send it, checked hop by hop.
#[derive(Debug, Clone)]
pub struct PreparedRequest {
    pub method: String,
    /// The real URL: policy checks always see this, never an origin rewrite.
    pub url: Url,
    pub headers: Vec<PreparedHeader>,
    pub body: Option<Vec<u8>>,
}

/// The placeholder found at the first marker in `hay` (`pidroid-secret:` plus the name
/// characters after it), for naming it in an error. Never contains anything but the
/// placeholder itself, so a secret cannot end up in the message.
fn placeholder_in(hay: &[u8]) -> Option<String> {
    let marker = PLACEHOLDER_MARKER.as_bytes();
    let at = hay.windows(marker.len()).position(|w| w == marker)?;
    let name: String = hay[at + marker.len()..]
        .iter()
        .take(64)
        .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        .map(|&b| b as char)
        .collect();
    Some(format!("{PLACEHOLDER_MARKER}{name}"))
}

/// Refuses a provider key's placeholder (a binding marked `provider`) in a header of `req`
/// unless `on_route(provider)`: the hop matches one of that provider's model routes. A
/// provider's key goes only on its route (spec "Model routes and egress"), whatever `net:`
/// grants the hop has.
pub(super) fn check_provider_keys(
    req: &PreparedRequest,
    bindings: &[(SecretBinding, String)],
    on_route: impl Fn(&str) -> bool,
) -> Result<(), EgressError> {
    for h in req.headers.iter().filter(|h| h.secret_origins.is_none()) {
        let off_route = bindings.iter().find(|(b, _)| {
            b.provider.as_deref().is_some_and(|p| !on_route(p))
                && h.name.eq_ignore_ascii_case(&b.header)
                && h.value == format!("{}{}", b.prefix, b.placeholder())
        });
        if let Some((b, _)) = off_route {
            return Err(misuse(
                b.placeholder(),
                format!("header:{}", h.name),
                format_args!(
                    "is a model provider's key, sent only on {}'s model route",
                    b.provider.as_deref().unwrap_or_default()
                ),
            ));
        }
    }
    Ok(())
}

/// A refusal for a placeholder found at `place` (`"body"`, `"url"`, `"header:<name>"`,
/// `"location"` or `"method"`).
fn misuse(placeholder: String, place: impl Into<String>, where_: impl fmt::Display) -> EgressError {
    EgressError::PlaceholderMisuse {
        place: place.into(),
        detail: format!("{placeholder} {where_}"),
    }
}

/// Applies the placeholder rule to `req` for its current origin, substituting bound header
/// placeholders in place. Headers already substituted (on an earlier hop) are left alone, so
/// calling it again after a redirect re-scans everything else.
///
/// Errors name the placeholder, never a secret value.
pub fn check_and_substitute(
    req: &mut PreparedRequest,
    bindings: &[(SecretBinding, String)],
) -> Result<(), EgressError> {
    if let Some(p) = placeholder_in(req.method.as_bytes()) {
        return Err(misuse(p, "method", "is not allowed in the request method"));
    }
    if let Some(p) = placeholder_in(req.url.as_str().as_bytes()) {
        return Err(misuse(p, "url", "is not allowed in the request URL"));
    }
    if let Some(p) = req.body.as_deref().and_then(placeholder_in) {
        return Err(misuse(p, "body", "is not allowed in the request body"));
    }
    let origin = origin_of(&req.url);
    for h in &mut req.headers {
        if let Some(p) = placeholder_in(h.name.as_bytes()) {
            return Err(misuse(
                p,
                format!("header:{}", h.name),
                "is not allowed in a header name",
            ));
        }
        if h.secret_origins.is_some() {
            continue;
        }
        let Some(p) = placeholder_in(h.value.as_bytes()) else {
            continue;
        };
        let candidates: Vec<&(SecretBinding, String)> = bindings
            .iter()
            .filter(|(b, _)| {
                h.name.eq_ignore_ascii_case(&b.header)
                    && h.value == format!("{}{}", b.prefix, b.placeholder())
            })
            .collect();
        if candidates.is_empty() {
            return Err(misuse(
                p,
                format!("header:{}", h.name),
                format_args!(
                    "is only allowed as the whole value of its bound header, not in header \"{}\"",
                    h.name
                ),
            ));
        }
        let bound = candidates.into_iter().find_map(|(b, secret)| {
            let origins: Vec<String> = b
                .origins
                .iter()
                .filter_map(|o| normalize_origin(o))
                .collect();
            (origin.is_some() && origins.iter().any(|o| Some(o) == origin.as_ref()))
                .then_some((b, secret, origins))
        });
        let Some((b, secret, origins)) = bound else {
            return Err(misuse(
                p,
                format!("header:{}", h.name),
                format_args!(
                    "is not bound to origin {}",
                    origin.as_deref().unwrap_or("null")
                ),
            ));
        };
        h.value = format!("{}{}", b.prefix, secret);
        h.secret_origins = Some(origins);
        h.provider_key = b.provider.clone();
    }
    Ok(())
}

/// Refuses a redirect `Location` that holds a placeholder, before the next hop is built.
pub(super) fn check_location(location: &[u8]) -> Result<(), EgressError> {
    match placeholder_in(location) {
        Some(p) => Err(misuse(
            p,
            "location",
            "is not allowed in a redirect location",
        )),
        None => Ok(()),
    }
}

/// `scheme://host[:port]` of an `http`/`https` origin string, default port dropped.
pub(super) fn normalize_origin(s: &str) -> Option<String> {
    origin_of(&Url::parse(s).ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bindings() -> Vec<(SecretBinding, String)> {
        vec![(
            SecretBinding {
                name: "anthropic".into(),
                origins: vec!["https://api.anthropic.com:443/".into()],
                header: "x-api-key".into(),
                prefix: String::new(),
                provider: None,
            },
            "sk-secret".into(),
        )]
    }

    fn req(url: &str, headers: &[(&str, &str)], body: Option<&[u8]>) -> PreparedRequest {
        PreparedRequest {
            method: "POST".into(),
            url: Url::parse(url).unwrap(),
            headers: headers
                .iter()
                .map(|(n, v)| PreparedHeader::new(*n, *v))
                .collect(),
            body: body.map(<[u8]>::to_vec),
        }
    }

    fn code(r: Result<(), EgressError>) -> String {
        let msg = r.unwrap_err().to_string();
        assert!(!msg.contains("sk-secret"), "{msg}");
        msg
    }

    #[test]
    fn substitutes_bound_header_case_insensitively() {
        let mut r = req(
            "https://api.anthropic.com/v1/messages",
            &[("X-API-Key", "pidroid-secret:anthropic")],
            None,
        );
        check_and_substitute(&mut r, &bindings()).unwrap();
        assert_eq!(r.headers[0].value, "sk-secret");
        assert_eq!(
            r.headers[0].secret_origins,
            Some(vec!["https://api.anthropic.com".to_string()])
        );
        assert!(!format!("{r:?}").contains("sk-secret"));
        // Idempotent on a second scan.
        check_and_substitute(&mut r, &bindings()).unwrap();
        assert_eq!(r.headers[0].value, "sk-secret");
    }

    #[test]
    fn refuses_misplaced_placeholders() {
        let b = bindings();
        let url = "https://api.anthropic.com/";
        let cases = [
            req(
                "https://api.anthropic.com/?k=pidroid-secret:anthropic",
                &[],
                None,
            ),
            req(url, &[], Some(b"{\"k\":\"pidroid-secret:anthropic\"}")),
            req(url, &[("x-other", "pidroid-secret:anthropic")], None),
            req(
                url,
                &[("x-api-key", "Bearer pidroid-secret:anthropic")],
                None,
            ),
            req(url, &[("x-api-key", "pidroid-secret:anthropicx")], None),
            req(url, &[("pidroid-secret:anthropic", "v")], None),
            req(
                "https://evil.example/",
                &[("x-api-key", "pidroid-secret:anthropic")],
                None,
            ),
            req(
                "http://api.anthropic.com/",
                &[("x-api-key", "pidroid-secret:anthropic")],
                None,
            ),
        ];
        for mut c in cases {
            let msg = code(check_and_substitute(&mut c, &b));
            assert!(
                msg.starts_with("PlaceholderMisuse: pidroid-secret:anthropic"),
                "{msg}"
            );
        }
        let mut m = req(url, &[], None);
        m.method = "pidroid-secret:x".into();
        assert!(code(check_and_substitute(&mut m, &b)).starts_with("PlaceholderMisuse:"));
    }

    #[test]
    fn prefix_must_match_exactly() {
        let b = vec![(
            SecretBinding {
                name: "anthropic".into(),
                origins: vec!["https://api.anthropic.com".into()],
                header: "Authorization".into(),
                prefix: "Bearer ".into(),
                provider: None,
            },
            "sk-secret".into(),
        )];
        let mut ok = req(
            "https://api.anthropic.com/",
            &[("authorization", "Bearer pidroid-secret:anthropic")],
            None,
        );
        check_and_substitute(&mut ok, &b).unwrap();
        assert_eq!(ok.headers[0].value, "Bearer sk-secret");
        let mut bad = req(
            "https://api.anthropic.com/",
            &[("authorization", "pidroid-secret:anthropic")],
            None,
        );
        assert!(code(check_and_substitute(&mut bad, &b)).starts_with("PlaceholderMisuse:"));
    }
}
