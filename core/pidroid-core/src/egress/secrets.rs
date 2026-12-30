//! Header-only secret placeholder binding (OD-30, spec §7.3).
//!
//! JS only ever sees the placeholder `pidroid-secret:<name>`. [`check_and_substitute`] swaps
//! it for `<prefix><value>` when, and only when, all of these hold:
//! - the header name matches one of the binding's slot headers (case-insensitive);
//! - the header value is exactly `<slot prefix>pidroid-secret:<name>`;
//! - no other header of the request holds the same placeholder (C1: never in both slots);
//! - the request origin is one of the binding's origins.
//!
//! A slot whose prefix is exactly `"Basic "` (case-sensitive) sends HTTP Basic credentials: the substituted value is
//! `Basic <base64(<user>:<value>)>` with the slot's user name ([`AuthSlot::basic_user`]). Any other
//! prefix is kept as is, followed by the raw value.
//!
//! The substring `pidroid-secret:` anywhere else (method, URL, any other header name or value,
//! body) refuses the request with `PlaceholderMisuse` before any byte is sent.
//!
//! A sign-in whose method gives tokens (`chatgpt`, or an MCP server's `mcp_oauth`: [`token_kind`])
//! is substituted by the same rule; its value is the access token. Before the substitution egress
//! asks its [`TokenSource`](super::TokenSource) for that token, only for a slot the placeholder
//! fills toward one of the binding's origins, and the source renews a token that is about to
//! expire (C5). An expired sign-in has an empty value in egress, which is never sent: egress
//! refuses it `sign_in_expired` (a provider's) or `mcp_sign_in_needed` (an MCP server's), and
//! without a token source it is `PlaceholderMisuse`.

use std::fmt;

use serde::{Deserialize, Serialize};
use url::Url;

use super::{origin_of, EgressError, PROVIDER_TAG};

/// Marks a placeholder; `pidroid-secret:<name>` stands for the secret bound as `<name>`.
pub const PLACEHOLDER_MARKER: &str = "pidroid-secret:";

/// The user name of a `"Basic "` slot that names none. A binding sealed without one was sent with this name, so it
/// reads as this.
pub const DEFAULT_BASIC_USER: &str = "x-access-token";

/// The prefix that makes a slot send HTTP Basic credentials.
pub const BASIC_PREFIX: &str = "Basic ";

/// Most header slots one binding has (C1: OpenRouter's `x-api-key` and `authorization`; A15:
/// OpenCode's three).
pub const MAX_AUTH_SLOTS: usize = 3;

/// A header that may carry a secret, and the text before it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthSlot {
    /// The header name, matched case-insensitively.
    pub header: String,
    /// Text before the placeholder in the header value (e.g. `"Bearer "`), kept on substitution.
    pub prefix: String,
    /// The user name a `"Basic "` slot sends with the value ([`Self::basic_user`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
}

impl AuthSlot {
    pub fn basic_user(&self) -> &str {
        self.user.as_deref().unwrap_or(DEFAULT_BASIC_USER)
    }
}

/// Where a named secret may be sent. Sealed with its value in `keys/secrets.sealed`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretBinding {
    /// The `<name>` in `pidroid-secret:<name>`.
    pub name: String,
    /// Origins (`scheme://host[:port]`) the secret may be sent to.
    pub origins: Vec<String>,
    /// The 1–[`MAX_AUTH_SLOTS`] headers that may carry it, one per request.
    pub auths: Vec<AuthSlot>,
    /// How the credential was obtained (C20): the auth method's id; `"api_key"` in 2g.
    pub method: String,
}

impl SecretBinding {
    /// The placeholder JS uses for this secret.
    pub fn placeholder(&self) -> String {
        format!("{PLACEHOLDER_MARKER}{}", self.name)
    }

    /// The slot header `name: value` fills: the header matches (case-insensitively) and the
    /// value is exactly the slot's prefix and this binding's placeholder.
    pub fn slot_for(&self, name: &str, value: &str) -> Option<&AuthSlot> {
        let placeholder = self.placeholder();
        self.auths.iter().find(|s| {
            name.eq_ignore_ascii_case(&s.header)
                && value
                    .strip_prefix(s.prefix.as_str())
                    .is_some_and(|rest| rest == placeholder)
        })
    }

    /// The provider whose key this is: `<id>` for the secret `provider-<id>`
    /// ([`crate::providers::is_provider_secret`]).
    pub(super) fn provider(&self) -> Option<&str> {
        self.name
            .strip_prefix(crate::providers::PROVIDER_SECRET_PREFIX)
            .filter(|_| crate::providers::is_provider_secret(&self.name))
    }
}

/// The kind of sign-in whose access token egress substitutes for a binding (Phase 5 Task 10):
/// the [`TokenSource`](super::TokenSource) renews it, and an empty value means it expired.
pub(crate) enum TokenKind {
    /// A built-in provider's sign-in whose method gives tokens ([`tokens_method`]).
    Provider(
        &'static crate::providers::BuiltinProvider,
        &'static crate::providers::OAuthMethod,
    ),
    /// An MCP server's sign-in: the secret `mcp-<server>` with method
    /// [`crate::mcp::oauth::MCP_OAUTH_METHOD`]. An `mcp-*` secret of another method (a token,
    /// Anytype's `anytype_bridge` key) is none.
    Mcp { server: String },
}

/// The kind of sign-in `b` is, when egress substitutes an access token for it.
pub(crate) fn token_kind(b: &SecretBinding) -> Option<TokenKind> {
    if let Some((row, m)) = tokens_method(b) {
        return Some(TokenKind::Provider(row, m));
    }
    let server = b.name.strip_prefix("mcp-")?;
    (b.method == crate::mcp::oauth::MCP_OAUTH_METHOD && crate::mcp::secret_name(server) == b.name)
        .then(|| TokenKind::Mcp {
            server: server.to_owned(),
        })
}

/// The built-in row and OAuth method of `b` when it is a sign-in whose method gives tokens
/// ([`crate::providers::OAuthResult::Tokens`]): the secret `provider-<id>` of a built-in row that
/// lists `b.method` as such a method. [`token_kind`]'s provider arm.
pub(crate) fn tokens_method(
    b: &SecretBinding,
) -> Option<(
    &'static crate::providers::BuiltinProvider,
    &'static crate::providers::OAuthMethod,
)> {
    let row = crate::providers::builtin(b.provider()?)?;
    match row.method(&b.method)? {
        crate::providers::AuthMethod::OAuth(m)
            if matches!(m.result, crate::providers::OAuthResult::Tokens) =>
        {
            Some((row, m))
        }
        _ => None,
    }
}

/// The names a `net:` card, grant row or notice lists (spec C22): the bindings with an origin
/// that `covers` accepts once normalized as egress compares it ([`normalize_origin`]),
/// `provider-*` left out (a provider key never rides a card: on its route it needs
/// none, and off it its placeholder is refused), [card-unsafe] characters replaced by U+FFFD
/// (2e ruling 10), sorted and deduplicated. Names only, never a value.
///
/// [card-unsafe]: crate::broker::capability::card_unsafe
pub fn key_note_names(bindings: &[SecretBinding], covers: impl Fn(&str) -> bool) -> Vec<String> {
    use crate::broker::capability::card_unsafe;
    let mut names: Vec<String> = bindings
        .iter()
        .filter(|b| {
            b.provider().is_none()
                && b.origins
                    .iter()
                    .filter_map(|o| normalize_origin(o))
                    .any(|o| covers(&o))
        })
        .map(|b| {
            b.name
                .chars()
                .map(|c| if card_unsafe(c) { '\u{FFFD}' } else { c })
                .collect()
        })
        .collect();
    names.sort();
    names.dedup();
    names
}

/// The line under a `net:` card's request and a `net:` grant row (spec C22, Copy): `None`
/// when `names` ([`key_note_names`]) is empty.
pub fn keys_note(names: &[String]) -> Option<String> {
    match names {
        [] => None,
        [one] => Some(format!("Requests here can use your saved key {one}.")),
        many => Some(format!(
            "Requests here can use your saved keys {}.",
            many.join(", ")
        )),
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
    /// `Some(provider)` once the value holds a model provider's key (the secret
    /// `provider-<provider>`): egress drops the header on a later hop that matches none of that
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

impl Drop for PreparedHeader {
    /// A substituted secret is zeroized with its header, a hop's dry-run copy included (Phase
    /// 4b carry i).
    fn drop(&mut self) {
        if self.secret_origins.is_some() {
            zeroize::Zeroize::zeroize(&mut self.value);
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
    /// The body is made while it is sent, and `body` is empty. A hop whose body has to be read first refuses it.
    pub streamed: bool,
    /// The provider the request names in its tag header ([`PROVIDER_TAG`]), removed from
    /// `headers` by the first hop's check ([`hop_claim`]); later hops keep it. Never sent.
    pub provider_tag: Option<String>,
}

/// The placeholder found at the first marker in `hay` (`pidroid-secret:` plus the name
/// characters after it), for naming it in an error. Never contains anything but the
/// placeholder itself, so a secret cannot end up in the message.
pub(super) fn placeholder_in(hay: &[u8]) -> Option<String> {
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

/// Refuses a provider key's placeholder (the secret `provider-<id>`) in a header of `req`
/// unless `on_route(id)`: the hop matches one of that provider's model routes. A provider's key
/// goes only on its route (spec "Model routes and egress"), whatever `net:` grants the hop has.
pub(super) fn check_provider_keys(
    req: &PreparedRequest,
    bindings: &[(SecretBinding, String)],
    on_route: impl Fn(&str) -> bool,
) -> Result<(), EgressError> {
    for h in req.headers.iter().filter(|h| h.secret_origins.is_none()) {
        let off_route = bindings.iter().find_map(|(b, _)| {
            let provider = b.provider().filter(|p| !on_route(p))?;
            b.slot_for(&h.name, &h.value).map(|_| (b, provider))
        });
        if let Some((b, provider)) = off_route {
            return Err(misuse(
                b.placeholder(),
                format!("header:{}", h.name),
                format_args!("is a model provider's key, sent only on {provider}'s model route"),
            ));
        }
    }
    Ok(())
}

/// A hop's claim (Phase 2i spec "The request names its provider"): the provider whose keys it
/// carries and the provider its tag names.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Claim {
    /// The one provider whose key the hop carries, kept from an earlier hop or about to be
    /// substituted.
    pub key: Option<String>,
    /// The provider the request's tag names ([`PreparedRequest::provider_tag`]).
    pub tag: Option<String>,
    /// The tag names a provider with a binding (a saved key or sign-in) for the hop's origin and
    /// the hop carries no key: a tag-only claim to a bound provider, which the origin rule refuses on that
    /// provider's route (Phase 4 Task 9, preflight F3(c)).
    pub tag_only_bound: bool,
    /// The hop carries provider `P`'s key ([`Claim::key`]) and also a credential that is not
    /// `P`'s (Phase 4 Task 9, fix round 1): the place of the first such part
    /// ([`stray_credential`]), which the origin rule refuses on `P`'s route.
    pub stray_credential: Option<String>,
}

/// Header names that carry a credential on some API (any case), besides a binding's own slot
/// headers ([`stray_credential`]).
pub(super) const CREDENTIAL_HEADERS: &[&str] = &[
    "authorization",
    "proxy-authorization",
    "x-api-key",
    "api-key",
    "x-goog-api-key",
    "cookie",
];

/// Query parameter names that carry a credential on some API (any case).
pub(super) const CREDENTIAL_PARAMS: &[&str] = &["key", "api_key", "access_token"];

/// The first part of `req` that carries a credential other than provider `p`'s own key, as a
/// place (`header:<name>` or `query:<name>`): a header named as one of `p`'s binding slots or
/// one of [`CREDENTIAL_HEADERS`] (any case) that is neither `p`'s key kept from an earlier hop
/// nor an unsent fill of one of `p`'s slots; a second header of such a name (a duplicate slot);
/// or a query parameter named one of [`CREDENTIAL_PARAMS`] (any case; a slot is never a query
/// parameter). `None` when the request carries `p`'s key alone.
pub(super) fn stray_credential(
    req: &PreparedRequest,
    bindings: &[(SecretBinding, String)],
    p: &str,
) -> Option<String> {
    let own: Vec<&SecretBinding> = bindings
        .iter()
        .map(|(b, _)| b)
        .filter(|b| b.provider() == Some(p))
        .collect();
    let credential_name = |name: &str| {
        CREDENTIAL_HEADERS
            .iter()
            .any(|c| name.eq_ignore_ascii_case(c))
            || own
                .iter()
                .any(|b| b.auths.iter().any(|s| name.eq_ignore_ascii_case(&s.header)))
    };
    let mut seen: Vec<String> = Vec::new();
    for h in req.headers.iter().filter(|h| credential_name(&h.name)) {
        let name = h.name.to_ascii_lowercase();
        let ours = match (&h.secret_origins, &h.provider_key) {
            (Some(_), key) => key.as_deref() == Some(p),
            (None, _) => own.iter().any(|b| b.slot_for(&h.name, &h.value).is_some()),
        };
        if !ours || seen.contains(&name) {
            return Some(format!("header:{name}"));
        }
        seen.push(name);
    }
    req.url
        .query_pairs()
        .find(|(k, _)| CREDENTIAL_PARAMS.iter().any(|c| k.eq_ignore_ascii_case(c)))
        .map(|(k, _)| format!("query:{k}"))
}

/// Reads the claim of `req`'s hop, before any value is read. Refuses a placeholder in a tag
/// header (`PlaceholderMisuse` at `header:x-pidroid-provider`, whatever case it was sent in)
/// first. Removes every tag header
/// ([`PROVIDER_TAG`], any case) into `req.provider_tag`, so the tag is never sent; a hop
/// without one keeps the tag an earlier hop read. Refuses, in this order:
/// - the keys of two providers (`PlaceholderMisuse`, Q3). A header is provider `p`'s key when
///   it was substituted with `p`'s key on an earlier hop, or it is unsent and a binding of `p`
///   fills it (as [`check_provider_keys`] reads it);
/// - two tag headers, or one that is not a single provider id (`names two providers`);
/// - a tag that is not the key's provider (`provider <T> does not match the key of <K>`).
///
/// A tag with no key that names a provider with a binding in `bindings` (a saved key or
/// sign-in) for this origin is marked [`Claim::tag_only_bound`], and a hop with provider `P`'s key that also
/// carries another credential gets [`Claim::stray_credential`]; the origin rule refuses both on
/// that provider's route (Phase 4 Task 9, preflight F3(c) and its fix round 1).
///
/// Every refusal but a `PlaceholderMisuse` is `CapabilityDenied`, a refusal of the claim
/// itself; the caller audits it as such.
pub(super) fn hop_claim(
    req: &mut PreparedRequest,
    bindings: &[(SecretBinding, String)],
) -> Result<Claim, EgressError> {
    // A placeholder never rides the tag: refused as misplaced before the tag is read.
    let tag_misuse = req.headers.iter().find_map(|h| {
        h.name
            .eq_ignore_ascii_case(PROVIDER_TAG)
            .then(|| placeholder_in(h.value.as_bytes()))
            .flatten()
    });
    if let Some(p) = tag_misuse {
        return Err(misuse(
            p,
            format!("header:{PROVIDER_TAG}"),
            "is not allowed in the provider tag",
        ));
    }
    let mut tags = Vec::new();
    req.headers.retain(|h| {
        let tag = h.name.eq_ignore_ascii_case(PROVIDER_TAG);
        if tag {
            tags.push(h.value.clone());
        }
        !tag
    });
    let origin = origin_of(&req.url).unwrap_or_else(|| "null".into());
    let mut key: Option<&str> = None;
    for h in &req.headers {
        let provider = match (&h.secret_origins, &h.provider_key) {
            (Some(_), Some(p)) => Some(p.as_str()),
            (Some(_), None) => None,
            (None, _) => bindings
                .iter()
                .find_map(|(b, _)| b.slot_for(&h.name, &h.value).and_then(|_| b.provider())),
        };
        match (key, provider) {
            (_, None) => {}
            (None, Some(p)) => key = Some(p),
            (Some(k), Some(p)) if k == p => {}
            (Some(_), Some(p)) => {
                return Err(misuse(
                    format!("{PLACEHOLDER_MARKER}{}", crate::providers::secret_name(p)),
                    format!("header:{}", h.name),
                    "carries the keys of two providers",
                ));
            }
        }
    }
    match tags.as_slice() {
        [] => {}
        [t] if !t.is_empty() && !t.contains(',') && !t.chars().any(char::is_whitespace) => {
            req.provider_tag = Some(t.clone());
        }
        _ => {
            return Err(EgressError::CapabilityDenied(format!(
                "{origin}: names two providers"
            )))
        }
    }
    // Only on an origin the named provider's key may go to: elsewhere no request could carry
    // the key, so a keyless one (an extension provider's model list on another origin) is allowed.
    let tag_only_bound = key.is_none()
        && req.provider_tag.as_deref().is_some_and(|t| {
            bindings
                .iter()
                .any(|(b, _)| b.provider() == Some(t) && b.origins.contains(&origin))
        });
    let stray_credential = key.and_then(|p| stray_credential(req, bindings, p));
    let claim = Claim {
        key: key.map(str::to_owned),
        tag: req.provider_tag.clone(),
        tag_only_bound,
        stray_credential,
    };
    if let (Some(k), Some(t)) = (&claim.key, &claim.tag) {
        if k != t {
            return Err(EgressError::CapabilityDenied(format!(
                "{origin}: provider {t} does not match the key of {k}"
            )));
        }
    }
    Ok(claim)
}

/// A refusal for a placeholder found at `place` (`"body"`, `"url"`, `"header:<name>"`,
/// `"location"` or `"method"`).
fn misuse(placeholder: String, place: impl Into<String>, where_: impl fmt::Display) -> EgressError {
    EgressError::PlaceholderMisuse {
        place: place.into(),
        detail: format!("{placeholder} {where_}"),
    }
}

/// The refusal of a streamed body in which `placeholder` was found after its first bytes had been sent.
pub(super) fn body_misuse(placeholder: String) -> EgressError {
    misuse(
        placeholder,
        "body",
        "is not allowed in the request body. The request was ended there; the server may have acted on what it got",
    )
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
    // A placeholder goes in one header of a request, never two (C1: not in both slots).
    let unsent = |h: &&PreparedHeader| h.secret_origins.is_none();
    for (i, h) in req.headers.iter().enumerate().filter(|(_, h)| unsent(h)) {
        let twice = req.headers[i + 1..].iter().filter(unsent).find(|later| {
            bindings.iter().any(|(b, _)| {
                b.slot_for(&h.name, &h.value).is_some()
                    && b.slot_for(&later.name, &later.value).is_some()
            })
        });
        if let Some(later) = twice {
            return Err(misuse(
                placeholder_in(h.value.as_bytes()).unwrap_or_default(),
                format!("header:{}", later.name),
                format_args!(
                    "is sent in one header of a request, not in both \"{}\" and \"{}\"",
                    h.name, later.name
                ),
            ));
        }
    }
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
        let candidates: Vec<(&SecretBinding, &AuthSlot, &String)> = bindings
            .iter()
            .filter_map(|(b, secret)| b.slot_for(&h.name, &h.value).map(|s| (b, s, secret)))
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
        let bound = candidates.into_iter().find_map(|(b, slot, secret)| {
            let origins: Vec<String> = b
                .origins
                .iter()
                .filter_map(|o| normalize_origin(o))
                .collect();
            (origin.is_some() && origins.iter().any(|o| Some(o) == origin.as_ref()))
                .then_some((b, slot, secret, origins))
        });
        let Some((b, slot, secret, origins)) = bound else {
            return Err(misuse(
                p,
                format!("header:{}", h.name),
                format_args!(
                    "is not bound to origin {}",
                    origin.as_deref().unwrap_or("null")
                ),
            ));
        };
        // An expired sign-in's binding has no value; nothing is ever sent in its place.
        if secret.is_empty() {
            return Err(misuse(p, format!("header:{}", h.name), "has no value"));
        }
        h.value = if slot.prefix == BASIC_PREFIX {
            use base64::Engine as _;
            let creds = format!("{}:{secret}", slot.basic_user());
            format!(
                "{BASIC_PREFIX}{}",
                base64::engine::general_purpose::STANDARD.encode(creds)
            )
        } else {
            format!("{}{}", slot.prefix, secret)
        };
        h.secret_origins = Some(origins);
        h.provider_key = b.provider().map(str::to_string);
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

    fn slot(header: &str, prefix: &str) -> AuthSlot {
        AuthSlot {
            user: None,
            header: header.into(),
            prefix: prefix.into(),
        }
    }

    /// A secret with a `Bearer ` and a `Basic ` slot toward two origins, as the `github-token` declaration of the
    /// git built-ins binds it.
    fn github_binding() -> SecretBinding {
        SecretBinding {
            name: "github-token".into(),
            origins: vec!["https://api.github.com".into(), "https://github.com".into()],
            auths: vec![
                slot("authorization", "Bearer "),
                slot("authorization", "Basic "),
            ],
            method: "api_key".into(),
        }
    }

    fn bindings() -> Vec<(SecretBinding, String)> {
        vec![(
            SecretBinding {
                name: "provider-a".into(),
                origins: vec!["https://api.provider-a.test:443/".into()],
                auths: vec![slot("x-api-key", "")],
                method: "api_key".into(),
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
            streamed: false,
            provider_tag: None,
        }
    }

    /// As [`code`], for the GitHub test's fake value.
    fn r_code(r: Result<(), EgressError>) -> String {
        let msg = r.unwrap_err().to_string();
        assert!(!msg.contains("test-key"), "{msg}");
        msg
    }

    fn code(r: Result<(), EgressError>) -> String {
        let msg = r.unwrap_err().to_string();
        assert!(!msg.contains("sk-secret"), "{msg}");
        msg
    }

    #[test]
    fn substitutes_bound_header_case_insensitively() {
        let mut r = req(
            "https://api.provider-a.test/v1/messages",
            &[("X-API-Key", "pidroid-secret:provider-a")],
            None,
        );
        check_and_substitute(&mut r, &bindings()).unwrap();
        assert_eq!(r.headers[0].value, "sk-secret");
        assert_eq!(
            r.headers[0].secret_origins,
            Some(vec!["https://api.provider-a.test".to_string()])
        );
        assert!(!format!("{r:?}").contains("sk-secret"));
        // Idempotent on a second scan.
        check_and_substitute(&mut r, &bindings()).unwrap();
        assert_eq!(r.headers[0].value, "sk-secret");
    }

    #[test]
    fn refuses_misplaced_placeholders() {
        let b = bindings();
        let url = "https://api.provider-a.test/";
        let cases = [
            req(
                "https://api.provider-a.test/?k=pidroid-secret:provider-a",
                &[],
                None,
            ),
            req(url, &[], Some(b"{\"k\":\"pidroid-secret:provider-a\"}")),
            req(url, &[("x-other", "pidroid-secret:provider-a")], None),
            req(
                url,
                &[("x-api-key", "Bearer pidroid-secret:provider-a")],
                None,
            ),
            req(url, &[("x-api-key", "pidroid-secret:provider-ax")], None),
            req(url, &[("pidroid-secret:provider-a", "v")], None),
            req(
                "https://evil.example/",
                &[("x-api-key", "pidroid-secret:provider-a")],
                None,
            ),
            req(
                "http://api.provider-a.test/",
                &[("x-api-key", "pidroid-secret:provider-a")],
                None,
            ),
        ];
        for mut c in cases {
            let msg = code(check_and_substitute(&mut c, &b));
            assert!(
                msg.starts_with("PlaceholderMisuse: pidroid-secret:provider-a"),
                "{msg}"
            );
        }
        // The placeholder in two headers of one request, even both in its slot's header.
        let mut twice = req(
            url,
            &[
                ("x-api-key", "pidroid-secret:provider-a"),
                ("X-Api-Key", "pidroid-secret:provider-a"),
            ],
            None,
        );
        assert!(code(check_and_substitute(&mut twice, &b))
            .starts_with("PlaceholderMisuse: pidroid-secret:provider-a"));
        assert!(twice.headers.iter().all(|h| h.secret_origins.is_none()));
        let mut m = req(url, &[], None);
        m.method = "pidroid-secret:x".into();
        assert!(code(check_and_substitute(&mut m, &b)).starts_with("PlaceholderMisuse:"));
    }

    #[test]
    fn prefix_must_match_exactly() {
        let b = vec![(
            SecretBinding {
                name: "provider-a".into(),
                origins: vec!["https://api.provider-a.test".into()],
                auths: vec![slot("Authorization", "Bearer ")],
                method: "api_key".into(),
            },
            "sk-secret".into(),
        )];
        let mut ok = req(
            "https://api.provider-a.test/",
            &[("authorization", "Bearer pidroid-secret:provider-a")],
            None,
        );
        check_and_substitute(&mut ok, &b).unwrap();
        assert_eq!(ok.headers[0].value, "Bearer sk-secret");
        let mut bad = req(
            "https://api.provider-a.test/",
            &[("authorization", "pidroid-secret:provider-a")],
            None,
        );
        assert!(code(check_and_substitute(&mut bad, &b)).starts_with("PlaceholderMisuse:"));
    }

    /// The GitHub token is bound to `https://api.github.com` and `https://github.com` only: its placeholder is
    /// substituted there, and a request to any other origin (another host, another scheme, another port, a look-alike)
    /// is refused before a byte is sent, with no value in the message.
    #[test]
    fn github_binding_is_bound_to_its_two_origins_only() {
        let b = vec![(github_binding(), "test-key".to_string())];
        let header = [("authorization", "Bearer pidroid-secret:github-token")];
        let mut ok = req(
            "https://api.github.com/repos/garyp/pidroid/pulls",
            &header,
            Some(b"{}"),
        );
        check_and_substitute(&mut ok, &b).unwrap();
        assert_eq!(ok.headers[0].value, "Bearer test-key");
        assert_eq!(
            ok.headers[0].secret_origins,
            Some(vec![
                "https://api.github.com".to_string(),
                "https://github.com".to_string()
            ])
        );
        for url in [
            "https://uploads.github.com/",
            "https://api.github.com.evil.example/",
            "https://evil.example/https://api.github.com/",
            "https://api.github.com:8443/",
            "http://api.github.com/",
            "https://example.com/",
        ] {
            let mut r = req(url, &header, None);
            let msg = r_code(check_and_substitute(&mut r, &b));
            assert!(
                msg.starts_with("PlaceholderMisuse: pidroid-secret:github-token"),
                "{url}: {msg}"
            );
            assert!(r.headers[0].secret_origins.is_none(), "{url}");
            assert_eq!(r.headers[0].value, "Bearer pidroid-secret:github-token");
        }
        // The header it fills is `authorization` only.
        let mut other = req(
            "https://api.github.com/",
            &[("x-api-key", "pidroid-secret:github-token")],
            None,
        );
        assert!(r_code(check_and_substitute(&mut other, &b)).starts_with("PlaceholderMisuse:"));
        // Without a stored token the placeholder is refused everywhere, api.github.com included.
        let mut none = req("https://api.github.com/", &header, None);
        assert!(r_code(check_and_substitute(&mut none, &[])).starts_with("PlaceholderMisuse:"));
    }

    /// Provider `p`'s key in `authorization: Bearer` and `q`'s in `x-api-key`, both bound to
    /// `https://m.test`.
    fn two_bindings() -> Vec<(SecretBinding, String)> {
        let b = |provider: &str, header: &str, prefix: &str| {
            (
                SecretBinding {
                    name: format!("provider-{provider}"),
                    origins: vec!["https://m.test".into()],
                    auths: vec![slot(header, prefix)],
                    method: "api_key".into(),
                },
                "sk-secret".into(),
            )
        };
        vec![b("p", "authorization", "Bearer "), b("q", "x-api-key", "")]
    }

    /// A header substituted on an earlier hop: provider `provider`'s key, its value kept.
    fn kept(name: &str, provider: &str) -> PreparedHeader {
        let mut h = PreparedHeader::new(name, "sk-secret");
        h.secret_origins = Some(vec!["https://m.test".into()]);
        h.provider_key = Some(provider.into());
        h
    }

    fn claim_err(r: Result<Claim, EgressError>) -> EgressError {
        let e = r.unwrap_err();
        assert!(!e.to_string().contains("sk-secret"), "{e}");
        e
    }

    #[test]
    fn hop_claim_keys() {
        let b = two_bindings();
        let url = "https://m.test/v1/x";
        let p_fresh = ("authorization", "Bearer pidroid-secret:provider-p");
        let q_fresh = ("x-api-key", "pidroid-secret:provider-q");
        // No keyed header: no key.
        let mut r = req(url, &[("x-other", "v")], None);
        assert_eq!(hop_claim(&mut r, &b).unwrap(), Claim::default());
        // A fresh placeholder of `p` beside a kept key of `p`.
        let mut r = req(url, &[p_fresh], None);
        r.headers.push(kept("x-kept", "p"));
        let c = hop_claim(&mut r, &b).unwrap();
        assert_eq!(c.key.as_deref(), Some("p"));
        assert_eq!(c.tag, None);
        // A fresh placeholder of `p` beside a kept key of `q`.
        let mut r = req(url, &[p_fresh], None);
        r.headers.push(kept("x-kept", "q"));
        match claim_err(hop_claim(&mut r, &b)) {
            EgressError::PlaceholderMisuse { place, detail } => {
                assert_eq!(place, "header:x-kept");
                assert_eq!(
                    detail,
                    "pidroid-secret:provider-q carries the keys of two providers"
                );
            }
            e => panic!("{e:?}"),
        }
        // Two fresh placeholders, `p`'s and `q`'s.
        let mut r = req(url, &[p_fresh, q_fresh], None);
        match claim_err(hop_claim(&mut r, &b)) {
            EgressError::PlaceholderMisuse { place, detail } => {
                assert_eq!(place, "header:x-api-key");
                assert_eq!(
                    detail,
                    "pidroid-secret:provider-q carries the keys of two providers"
                );
            }
            e => panic!("{e:?}"),
        }
        // Nothing was substituted: no value is read.
        assert!(r.headers.iter().all(|h| h.secret_origins.is_none()));
    }

    #[test]
    fn hop_claim_tag() {
        let b = two_bindings();
        let url = "https://m.test/v1/x";
        let mut r = req(
            url,
            &[("X-PiDroid-Provider", "custom-a"), ("x-other", "v")],
            None,
        );
        let c = hop_claim(&mut r, &b).unwrap();
        assert_eq!(c.tag.as_deref(), Some("custom-a"));
        assert_eq!(c.key, None);
        assert_eq!(r.provider_tag.as_deref(), Some("custom-a"));
        let names: Vec<&str> = r.headers.iter().map(|h| h.name.as_str()).collect();
        assert_eq!(names, ["x-other"]);
        // A later hop: no header, the request's tag kept.
        let c = hop_claim(&mut r, &b).unwrap();
        assert_eq!(c.tag.as_deref(), Some("custom-a"));
        assert_eq!(r.provider_tag.as_deref(), Some("custom-a"));
        // Two headers (any case), an empty value, a list: not one provider.
        for headers in [
            vec![("x-pidroid-provider", "a"), ("X-PIDROID-PROVIDER", "a")],
            vec![("x-pidroid-provider", "")],
            vec![("x-pidroid-provider", "a, b")],
            vec![("x-pidroid-provider", "a,b")],
            vec![("x-pidroid-provider", "a b")],
        ] {
            let mut r = req(url, &headers, None);
            assert_eq!(
                claim_err(hop_claim(&mut r, &b)),
                EgressError::CapabilityDenied("https://m.test: names two providers".into()),
                "{headers:?}"
            );
        }
        // A placeholder in the tag is misplaced, not a provider id: refused, the tag not read.
        let mut r = req(
            url,
            &[("X-PiDroid-Provider", "pidroid-secret:provider-p")],
            None,
        );
        match claim_err(hop_claim(&mut r, &b)) {
            EgressError::PlaceholderMisuse { place, detail } => {
                assert_eq!(place, "header:x-pidroid-provider");
                assert_eq!(
                    detail,
                    "pidroid-secret:provider-p is not allowed in the provider tag"
                );
            }
            e => panic!("{e:?}"),
        }
        assert_eq!(r.provider_tag, None);
        // Key `p` with tag `p` passes; with tag `q` it is refused.
        let p_fresh = ("authorization", "Bearer pidroid-secret:provider-p");
        let mut r = req(url, &[p_fresh, ("x-pidroid-provider", "p")], None);
        let c = hop_claim(&mut r, &b).unwrap();
        assert_eq!((c.key.as_deref(), c.tag.as_deref()), (Some("p"), Some("p")));
        let mut r = req(url, &[p_fresh, ("x-pidroid-provider", "q")], None);
        assert_eq!(
            claim_err(hop_claim(&mut r, &b)),
            EgressError::CapabilityDenied(
                "https://m.test: provider q does not match the key of p".into()
            )
        );
    }

    /// Phase 4 Task 9 (preflight F3(c)): a tag with no key that names a provider with a saved
    /// key or sign-in is marked a tag-only claim to a bound provider, with or without a literal
    /// credential of the sender's own; the provider's own key, or a provider with no binding (a
    /// keyless custom provider, the residual), is not.
    #[test]
    fn hop_claim_tag_only_to_bound_provider() {
        let b = two_bindings();
        let url = "https://m.test/v1/files";
        for headers in [
            vec![("x-pidroid-provider", "p")],
            vec![
                ("x-pidroid-provider", "p"),
                ("authorization", "Bearer attacker-key"),
            ],
            vec![("X-PiDroid-Provider", "q"), ("x-api-key", "attacker-key")],
        ] {
            let mut r = req(url, &headers, None);
            let c = hop_claim(&mut r, &b).unwrap();
            assert_eq!(c.key, None, "{headers:?}");
            assert_eq!(c.tag.as_deref(), Some(headers[0].1), "{headers:?}");
            assert!(c.tag_only_bound, "{headers:?}");
        }
        // A key carried from an earlier hop is the provider's key.
        let mut r = req(url, &[("x-pidroid-provider", "p")], None);
        r.headers.push(kept("authorization", "p"));
        let c = hop_claim(&mut r, &b).unwrap();
        assert_eq!((c.key.as_deref(), c.tag.as_deref()), (Some("p"), Some("p")));
        assert!(!c.tag_only_bound);
        // A fresh placeholder of the provider's key.
        let p_fresh = ("authorization", "Bearer pidroid-secret:provider-p");
        let mut r = req(url, &[p_fresh, ("x-pidroid-provider", "p")], None);
        assert!(!hop_claim(&mut r, &b).unwrap().tag_only_bound);
        // On an origin the provider's key may not go to, no request could carry the key: the tag
        // alone names it there (an extension provider's keyless second origin).
        let mut r = req(
            "https://cdn.test/models",
            &[("x-pidroid-provider", "p")],
            None,
        );
        let c = hop_claim(&mut r, &b).unwrap();
        assert_eq!((c.tag.as_deref(), c.tag_only_bound), (Some("p"), false));
        // A provider with no binding: the tag alone names it.
        let mut r = req(
            url,
            &[
                ("x-pidroid-provider", "custom-a"),
                ("authorization", "Bearer x"),
            ],
            None,
        );
        let c = hop_claim(&mut r, &b).unwrap();
        assert_eq!(
            (c.key, c.tag.as_deref(), c.tag_only_bound),
            (None, Some("custom-a"), false)
        );
    }

    /// Phase 4 Task 9 review Minor 1: a sign-in (a `provider-<id>` binding whose method is a
    /// sign-in's) binds its provider as a key does, so its tag alone is marked.
    #[test]
    fn hop_claim_tag_only_to_signed_in_provider() {
        let b = vec![(
            SecretBinding {
                name: "provider-s".into(),
                origins: vec!["https://m.test".into()],
                auths: vec![slot("authorization", "Bearer ")],
                method: "chatgpt".into(),
            },
            "access-token".to_string(),
        )];
        let mut r = req(
            "https://m.test/v1/files",
            &[
                ("x-pidroid-provider", "s"),
                ("authorization", "Bearer attacker-key"),
            ],
            None,
        );
        let c = hop_claim(&mut r, &b).unwrap();
        assert!(c.tag_only_bound && c.key.is_none(), "{c:?}");
    }

    /// Phase 4 Task 9 fix round 1: a hop with provider `p`'s key that also carries another
    /// credential (a credential-named header that is not `p`'s fill, a duplicate slot header,
    /// a credential query parameter) gets that part's place; `p`'s key alone, fresh or kept,
    /// beside other headers, gets none.
    #[test]
    fn hop_claim_stray_credential_beside_key() {
        let b = two_bindings();
        let p_fresh = ("authorization", "Bearer pidroid-secret:provider-p");
        let cases: [(&str, Vec<(&str, &str)>, Option<&str>); 9] = [
            ("https://m.test/v1/x", vec![p_fresh, ("x-other", "v")], None),
            ("https://m.test/v1/x?alt=sse", vec![p_fresh], None),
            (
                "https://m.test/v1/x",
                vec![p_fresh, ("X-Api-Key", "attacker")],
                Some("header:x-api-key"),
            ),
            (
                "https://m.test/v1/x",
                vec![p_fresh, ("Authorization", "Bearer attacker")],
                Some("header:authorization"),
            ),
            (
                "https://m.test/v1/x",
                vec![("Authorization", "Bearer attacker"), p_fresh],
                Some("header:authorization"),
            ),
            (
                "https://m.test/v1/x",
                vec![p_fresh, ("cookie", "session=attacker")],
                Some("header:cookie"),
            ),
            (
                "https://m.test/v1/x",
                vec![p_fresh, ("x-goog-api-key", "attacker")],
                Some("header:x-goog-api-key"),
            ),
            (
                "https://m.test/v1/x?KEY=attacker",
                vec![p_fresh],
                Some("query:KEY"),
            ),
            (
                "https://m.test/v1/x?a=1&access_token=attacker",
                vec![p_fresh],
                Some("query:access_token"),
            ),
        ];
        for (url, headers, want) in cases {
            let mut r = req(url, &headers, None);
            let c = hop_claim(&mut r, &b).unwrap();
            assert_eq!(c.key.as_deref(), Some("p"), "{url} {headers:?}");
            assert_eq!(c.stray_credential.as_deref(), want, "{url} {headers:?}");
        }
        // A key kept from an earlier hop: alone it is `p`'s; beside a literal, not.
        let mut r = req("https://m.test/v1/x", &[("x-other", "v")], None);
        r.headers.push(kept("authorization", "p"));
        assert_eq!(hop_claim(&mut r, &b).unwrap().stray_credential, None);
        let mut r = req("https://m.test/v1/x", &[("api-key", "attacker")], None);
        r.headers.push(kept("authorization", "p"));
        assert_eq!(
            hop_claim(&mut r, &b).unwrap().stray_credential.as_deref(),
            Some("header:api-key")
        );
        // No key: nothing to compare (the tag-only rule applies instead).
        let mut r = req(
            "https://m.test/v1/x",
            &[("authorization", "Bearer attacker")],
            None,
        );
        assert_eq!(hop_claim(&mut r, &b).unwrap().stray_credential, None);
    }

    /// Phase 5 Task 10 (Anytype amendment): only an `mcp-*` secret with method `mcp_oauth` is an
    /// MCP sign-in; a token's (`api_key`) and Anytype's key (`anytype_bridge`, memory-only, never
    /// renewed) are not, and neither is `mcp_oauth` under another name.
    #[test]
    fn token_kind_mcp_only_for_mcp_oauth() {
        let b = |name: &str, method: &str| SecretBinding {
            name: name.into(),
            origins: vec!["https://mcp.test".into()],
            auths: vec![slot("authorization", "Bearer ")],
            method: method.into(),
        };
        let mcp = |k: Option<TokenKind>| match k {
            Some(TokenKind::Mcp { server }) => Some(server),
            _ => None,
        };
        assert_eq!(
            mcp(token_kind(&b("mcp-docs", "mcp_oauth"))),
            Some("docs".into())
        );
        for (name, method) in [
            ("mcp-docs", "api_key"),
            ("mcp-anytype", "anytype_bridge"),
            ("provider-docs", "mcp_oauth"),
            ("docs", "mcp_oauth"),
        ] {
            assert!(token_kind(&b(name, method)).is_none(), "{name} {method}");
        }
        assert!(token_kind(&crate::anytype::secret_binding(
            "anytype",
            "127.0.0.1:31009".parse().unwrap()
        ))
        .is_none());
    }

    /// A store's worth of bindings holding just the GitHub token `token`.
    fn github_with(token: &str) -> Vec<(SecretBinding, String)> {
        vec![(github_binding(), token.to_string())]
    }

    /// A `Basic ` slot sends `Basic base64("x-access-token:<value>")` to github.com.
    #[test]
    fn basic_slot_sends_base64_user_and_secret() {
        let b = github_with("test-key");
        let mut r = req(
            "https://github.com/garyp/pidroid.git/info/refs?service=git-upload-pack",
            &[("authorization", "Basic pidroid-secret:github-token")],
            None,
        );
        check_and_substitute(&mut r, &b).unwrap();
        assert_eq!(r.headers[0].value, "Basic eC1hY2Nlc3MtdG9rZW46dGVzdC1rZXk=");
    }

    /// The `Bearer ` slot of the same binding still sends the raw token.
    #[test]
    fn bearer_slot_unchanged_beside_basic() {
        let b = github_with("test-key");
        let mut r = req(
            "https://api.github.com/user",
            &[("authorization", "Bearer pidroid-secret:github-token")],
            None,
        );
        check_and_substitute(&mut r, &b).unwrap();
        assert_eq!(r.headers[0].value, "Bearer test-key");
    }

    /// The Basic placeholder is refused toward an origin the binding does not list.
    #[test]
    fn basic_placeholder_to_other_origin_refused() {
        let b = github_with("test-key");
        for url in [
            "https://evil.example/",
            "http://github.com/",
            "https://gist.github.com/",
        ] {
            let mut r = req(
                url,
                &[("authorization", "Basic pidroid-secret:github-token")],
                None,
            );
            let msg = r_code(check_and_substitute(&mut r, &b));
            assert!(msg.starts_with("PlaceholderMisuse:"), "{url}: {msg}");
            assert_eq!(r.headers[0].value, "Basic pidroid-secret:github-token");
        }
    }
}
