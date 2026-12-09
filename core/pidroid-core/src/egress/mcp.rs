//! MCP-aware egress (plan 2e decisions 2, 3 and 11): what a hop to a configured MCP endpoint
//! may carry, and the `tools/list` answers egress reads on their way to JS.
//!
//! A hop whose URL is exactly an endpoint's ([`McpState::endpoint_for`]) needs no `net:` card:
//! configuring the server is the grant. Instead its body is checked ([`classify`]):
//! - `GET` and `DELETE` (Streamable HTTP's stream and session end) pass when they carry no
//!   body; other HTTP methods but `POST` are refused.
//! - On a configured server's origin (the endpoint included), a body sent with a
//!   `Content-Encoding` other than `identity` is refused: the server may decode it into a
//!   message egress never read. So is one with more than one `Content-Type` or a `charset`
//!   other than `utf-8`; at the endpoint the type must be `application/json` (at most
//!   `charset=utf-8`), and egress sends exactly `content-type: application/json`.
//! - A `POST` body must be one JSON-RPC 2.0 object, with no key repeated anywhere in it (so the
//!   server cannot read a different message from the one checked here).
//! - A response (no `method`) and the allowlisted methods pass: `initialize`, `ping`,
//!   `server/discover`, `notifications/initialized`, `notifications/cancelled`,
//!   `notifications/progress`, and `tools/list`. The answers to `tools/list`, `initialize` and
//!   `server/discover` requests are observed ([`Observer`]), whatever their params.
//! - `tools/call` is the capability `mcp:<server>/<params.name>` with
//!   `Params::Mcp { args: params.arguments }` (`{}` when absent) and `args_text` the body's
//!   raw text of `params.arguments` (W3 C4: the card shows it, a lease matches on it), asked of
//!   the broker for the fetch's tool call: a lease of exactly that text, a lasting grant or
//!   the server's own read-only mark allows it; otherwise it asks on the call's card, or is
//!   refused when the fetch names no call.
//! - Every other method is refused `McpRefused`.
//! - The headers MCP 2026-07-28 (the stateless revision) mirrors from the body must mirror it
//!   ([`check_mirrors`]): `Mcp-Method`, `Mcp-Name` and `Mcp-Param-*`, in any letter case, each
//!   at most once, exactly as pi-mcp 1.8.0 encodes the body's values
//!   (`dist/protocol/http-headers.js`), so a gateway or server that routes or reads on them
//!   sees the message egress checked.
//!
//! **Elsewhere on a configured server's origin** (fix round 1: another path or query, a server
//! that is off, or a redirect hop pinned to an address, even onto the endpoint URL) the
//! ordinary rules apply, and a `POST` body that looks like JSON is checked too
//! ([`McpHop::OnOrigin`]): routers commonly ignore a query or a trailing `/`, so such a URL can
//! reach the server's MCP handler. The server's token is sent only to its exact endpoint URL
//! while it is on (see the egress module docs).

use std::sync::Arc;

use reqwest::Method;
use serde::de::{self, Deserializer, MapAccess, SeqAccess, Visitor};
use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{Map, Value};
use url::Url;

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;

use super::EgressError;
use crate::broker::capability::{is_identifier, Capability, CapabilityRequest, Params};
use crate::mcp::oauth::rules::parse_www_authenticate;
use crate::mcp::observe::{
    id_match, is_json_rpc_response, json_items, media, IdMatch, Item, SseScanner,
};
pub use crate::mcp::Observe;
use crate::mcp::{
    without_fragment, Endpoint, HeaderBinding, McpState, Pending, RecordedChallenge,
    MAX_OBSERVED_BYTES,
};

/// The JSON-RPC methods sent as they are (decision 3); `tools/list` is observed, `tools/call`
/// checked.
const ALLOWED: &[&str] = &[
    "initialize",
    "ping",
    "server/discover",
    "notifications/initialized",
    "notifications/cancelled",
    "notifications/progress",
];
const NOT_ONE_MESSAGE: &str = "an MCP request body must be one JSON-RPC message";
const ENCODED: &str = "PiDroid does not send an encoded request body to MCP servers";
const ONLY_UTF8: &str = "PiDroid sends MCP servers only UTF-8 JSON";
const MIRRORS: &str = "an MCP request's Mcp-Method, Mcp-Name and Mcp-Param-* headers must mirror \
                       its body";
/// Longest method or tool name repeated in a refusal, in characters.
const MAX_SHOWN: usize = 128;

/// What a hop is to the MCP rules.
#[derive(Debug, Clone, PartialEq)]
pub enum McpHop {
    /// Not on any configured server's origin: the ordinary rules.
    NotMcp,
    /// To the endpoint, carrying nothing to check; with the server's generation when the hop
    /// was classified (its 401 is recorded under it, [`record_challenge`]).
    Plain(Endpoint, u64),
    /// A `tools/call`, sent once the broker allows the request; the generation as for `Plain`.
    Call(Endpoint, CapabilityRequest, u64),
    /// A request whose answer is observed: a `tools/list`, or a handshake (`initialize`,
    /// `server/discover`), with JSON-RPC id `id`. `generation`: the server's when the request
    /// was classified ([`McpState::record_page_at`]).
    Observed {
        endpoint: Endpoint,
        id: Value,
        what: Observe,
        generation: u64,
    },
    /// Elsewhere on a configured server's origin (another URL, a server that is off, or a
    /// pinned redirect hop): the ordinary rules, and also, for a `tools/call` in a JSON body,
    /// the call's request ([`classify_hop`]).
    OnOrigin(Option<(Endpoint, CapabilityRequest)>),
}

/// Records what an endpoint hop of server `server` answered, as egress read its head (Phase 5
/// design "Finding out that a server needs sign-in"): a **401**, or a **403** whose challenge's
/// `error` is `insufficient_scope`, with its `WWW-Authenticate` (`www_authenticate`, every value
/// joined as `Headers.get` joins them) parsed as pi-mcp does, under the generation the hop was
/// classified in, with the SHA-256 of the token substituted on the hop (`token_hash`). The
/// caller passes only the exact, unpinned endpoint hop's own head, never a redirect's
/// ([`crate::egress`] docs, "MCP endpoints"), and never Anytype's. Any other status is not
/// recorded. [`McpState::record_challenge`] drops an old generation's.
pub(crate) fn record_challenge(
    state: &McpState,
    server: &str,
    generation: u64,
    status: u16,
    www_authenticate: Option<&str>,
    token_hash: Option<[u8; 32]>,
    at_ms: i64,
) {
    let challenge = parse_www_authenticate(www_authenticate);
    let recorded = status == 401
        || (status == 403 && challenge.error.as_deref() == Some("insufficient_scope"));
    if !recorded {
        return;
    }
    state.record_challenge(
        server,
        RecordedChallenge {
            status,
            challenge,
            token_hash,
            generation,
            at_ms,
        },
    );
}

/// The JSON-RPC id of request body `body` (one message with a `method`), and whether it is an
/// `initialize`, which starts a client (fix round 2, [`McpState::sent_request`]).
pub(crate) fn request_id(body: &[u8]) -> Option<(Value, bool)> {
    let Value::Object(msg) = parse_unique(body)? else {
        return None;
    };
    let method = msg.get("method")?.as_str()?;
    Some((msg.get("id")?.clone(), method == "initialize"))
}

/// Classifies the unpinned hop `method url` with request body `body` and no
/// `Content-Encoding` ([`classify_hop`]).
pub fn classify(
    state: &McpState,
    method: &Method,
    url: &Url,
    body: Option<&[u8]>,
) -> Result<McpHop, EgressError> {
    classify_hop(
        state,
        method,
        url,
        body,
        false,
        &[("content-type", "application/json")],
    )
}

/// Classifies the hop `method url` with request body `body` and request headers `headers`
/// (`(name, value)`; see the module docs). `pinned`: a redirect hop pinned to an address, which
/// never gets the endpoint rule.
///
/// On a configured server's origin a body must reach the server as the very bytes egress
/// parsed (fix rounds 2 and 3, I1): one sent with a `Content-Encoding` other than `identity`
/// ([`is_encoded`]) is refused, and so is one with more than one `Content-Type` or a `charset`
/// other than `utf-8` (a server may decode, say, UTF-7 into another message). At the exact
/// endpoint the `Content-Type` must be `application/json`, with no parameter but
/// `charset=utf-8`; egress then sends exactly `content-type: application/json`.
pub fn classify_hop(
    state: &McpState,
    method: &Method,
    url: &Url,
    body: Option<&[u8]>,
    pinned: bool,
    headers: &[(&str, &str)],
) -> Result<McpHop, EgressError> {
    let found = state.endpoint_and_generation(url).filter(|_| !pinned);
    #[cfg(test)]
    tests::after_lookup();
    if found.is_none() && state.on_origin(url).is_empty() {
        return Ok(McpHop::NotMcp);
    }
    let body = body.filter(|b| !b.is_empty());
    if body.is_some() {
        if is_encoded(headers.iter().copied()) {
            return Err(EgressError::McpRefused(ENCODED.into()));
        }
        check_content_type(headers, found.is_some())?;
    }
    match found {
        Some((endpoint, generation)) => {
            at_endpoint(state, endpoint, generation, method, body, headers)
        }
        None => on_origin(state, url, body, headers),
    }
}

/// Checks the `Content-Type` of a request with a body on a configured server's origin (see
/// [`classify_hop`]); `exact`: the hop is to an endpoint's exact URL. Parameters are split at
/// every `;`, so a quoted value cannot hide a `charset` from this check.
fn check_content_type(headers: &[(&str, &str)], exact: bool) -> Result<(), EgressError> {
    let refused = || EgressError::McpRefused(ONLY_UTF8.into());
    let mut types = headers
        .iter()
        .filter(|(n, _)| n.eq_ignore_ascii_case("content-type"))
        .map(|(_, v)| *v);
    let ct = types.next();
    if types.next().is_some() {
        return Err(refused());
    }
    let Some(ct) = ct else {
        return if exact { Err(refused()) } else { Ok(()) };
    };
    let mut parts = ct.split(';');
    let media = parts.next().unwrap_or_default().trim();
    if exact && !media.eq_ignore_ascii_case("application/json") {
        return Err(refused());
    }
    for param in parts {
        let (key, value) = param.split_once('=').unwrap_or((param, ""));
        let key = key.trim();
        let is_charset = key
            .get(..7)
            .is_some_and(|k| k.eq_ignore_ascii_case("charset"));
        if !is_charset {
            if exact {
                return Err(refused());
            }
            continue;
        }
        let value = value.trim();
        let value = value
            .strip_prefix('"')
            .and_then(|v| v.strip_suffix('"'))
            .unwrap_or(value);
        if !key.eq_ignore_ascii_case("charset") || !value.eq_ignore_ascii_case("utf-8") {
            return Err(refused());
        }
    }
    Ok(())
}

/// Whether request headers `headers` (`(name, value)`) carry a `Content-Encoding` other than
/// `identity`, in any letter case or list form.
pub fn is_encoded<'a>(headers: impl IntoIterator<Item = (&'a str, &'a str)>) -> bool {
    headers.into_iter().any(|(name, value)| {
        name.eq_ignore_ascii_case("content-encoding")
            && value
                .split(',')
                .map(str::trim)
                .any(|t| !t.is_empty() && !t.eq_ignore_ascii_case("identity"))
    })
}

/// A hop to `endpoint`'s exact URL, of a server that is on; `generation` is the server's, read
/// with the endpoint.
fn at_endpoint(
    state: &McpState,
    endpoint: Endpoint,
    generation: u64,
    method: &Method,
    body: Option<&[u8]>,
    headers: &[(&str, &str)],
) -> Result<McpHop, EgressError> {
    if *method == Method::GET || *method == Method::DELETE {
        // Streamable HTTP's stream and session end carry no body, and so nothing to mirror.
        if body.is_some() {
            return Err(EgressError::McpRefused(NOT_ONE_MESSAGE.into()));
        }
        check_mirrors(state, None, None, headers)?;
        return Ok(McpHop::Plain(endpoint, generation));
    }
    if *method != Method::POST {
        return Err(EgressError::McpRefused(format!(
            "PiDroid does not send HTTP {} to MCP servers",
            shown(method.as_str())
        )));
    }
    let refused = || EgressError::McpRefused(NOT_ONE_MESSAGE.into());
    let msg = body.and_then(parse_unique).ok_or_else(refused)?;
    let Value::Object(msg) = msg else {
        return Err(refused());
    };
    if msg.get("jsonrpc") != Some(&Value::String("2.0".into())) {
        return Err(refused());
    }
    check_mirrors(state, Some(&endpoint.server), Some(&msg), headers)?;
    // The request's params are not read: the answer alone says what the server reported (F4).
    let observed = |what| match msg.get("id") {
        Some(id) => McpHop::Observed {
            generation,
            id: id.clone(),
            what,
            endpoint: endpoint.clone(),
        },
        // A notification is not answered.
        None => McpHop::Plain(endpoint.clone(), generation),
    };
    match rpc_method(&msg)? {
        // A response to a server's request.
        None => Ok(McpHop::Plain(endpoint, generation)),
        Some("initialize" | "server/discover") => Ok(observed(Observe::Handshake)),
        Some(m) if ALLOWED.contains(&m) => Ok(McpHop::Plain(endpoint, generation)),
        Some("tools/list") => Ok(observed(Observe::Tools)),
        Some("tools/call") => {
            // `body` parsed above: it is this one message's text.
            let req = call_request(&endpoint, &msg, body.unwrap_or_default())?;
            Ok(McpHop::Call(endpoint, req, generation))
        }
        Some(other) => Err(not_sent(other)),
    }
}

/// A hop elsewhere on a configured server's origin (fix round 1, I1; any HTTP method, fix
/// round 2): a body
/// looks like JSON (its first byte past whitespace is `{` or `[`) must parse, with no key
/// repeated; every message in it that has a `method` is held to the endpoint's allowlist
/// (`jsonrpc` or not: a lenient server may not need it), and its one `tools/call`, if any, is
/// returned to be asked as `mcp:<server>/<tool>`. A body that does not look like JSON passes.
fn on_origin(
    state: &McpState,
    url: &Url,
    body: Option<&[u8]>,
    headers: &[(&str, &str)],
) -> Result<McpHop, EgressError> {
    let servers = state.on_origin(url);
    if servers.is_empty() {
        return Ok(McpHop::NotMcp);
    }
    let Some(body) = body.filter(|b| looks_like_json(b)) else {
        // No message, so nothing for a mirror header to mirror.
        check_mirrors(state, None, None, headers)?;
        return Ok(McpHop::OnOrigin(None));
    };
    let refused = || EgressError::McpRefused(NOT_ONE_MESSAGE.into());
    let parsed = parse_unique(body).ok_or_else(refused)?;
    // The headers mirror one message: a batch, or a body that is not an object, has none.
    let single = match &parsed {
        Value::Object(msg) => Some(msg),
        _ => None,
    };
    if single.is_none() {
        check_mirrors(state, None, None, headers)?;
    }
    let mut single_server = None;
    let msgs: &[Value] = match &parsed {
        Value::Array(items) => items,
        v => std::slice::from_ref(v),
    };
    let mut call = None;
    for (i, msg) in msgs.iter().enumerate() {
        let Value::Object(msg) = msg else {
            continue;
        };
        match rpc_method(msg)? {
            None => {}
            Some(m) if ALLOWED.contains(&m) || m == "tools/list" => {}
            Some("tools/call") => {
                if call.is_some() {
                    return Err(refused());
                }
                // The server whose URL this is (a pinned hop, or one that is off), else the
                // only server on the origin: a call that could reach either of two is refused.
                let here = without_fragment(url);
                let endpoint = match servers.iter().find(|e| e.url == here) {
                    Some(e) => e.clone(),
                    None if servers.len() == 1 => servers[0].clone(),
                    None => {
                        return Err(EgressError::McpRefused(
                            "several MCP servers share this origin; send a tools/call to a \
                             server's own URL"
                                .into(),
                        ))
                    }
                };
                // The message's own text: the body, or its item `i` in a batch.
                let req = match &parsed {
                    Value::Array(_) => {
                        let items: Vec<Box<RawValue>> =
                            serde_json::from_slice(body).map_err(|_| refused())?;
                        let item = items.get(i).ok_or_else(refused)?;
                        call_request(&endpoint, msg, item.get().as_bytes())?
                    }
                    _ => call_request(&endpoint, msg, body)?,
                };
                single_server = Some(endpoint.server.clone());
                call = Some((endpoint, req));
            }
            Some(other) => return Err(not_sent(other)),
        }
    }
    if let Some(msg) = single {
        check_mirrors(state, single_server.as_deref(), Some(msg), headers)?;
    }
    Ok(McpHop::OnOrigin(call))
}

/// Checks the headers that MCP 2026-07-28 mirrors from a request's body (pi-mcp 1.8.0
/// `dist/protocol/http-headers.js`, sent by `transports/streamable-http.js` `send` on the
/// stateless revision), against `msg`, the one JSON-RPC message of the body (`None`: no body
/// or not one message, so no such header may be sent). In any letter case, each name at most
/// once, and each value exactly as pi-mcp encodes it ([`encode_header_value`]):
/// - `Mcp-Method`: the message's `method`, as is.
/// - `Mcp-Name`: `params.name` of a `tools/call` or `prompts/get`, `params.uri` of a
///   `resources/read`.
/// - `Mcp-Param-<H>`: only on a `tools/call` to `server`, for a binding `H` of the called
///   tool's observed input schema (`x-mcp-header`, [`crate::mcp::observe`]): the argument at
///   its path, which must be a string, a boolean or an integer (pi-mcp `toolParamHeaders`).
fn check_mirrors(
    state: &McpState,
    server: Option<&str>,
    msg: Option<&Map<String, Value>>,
    headers: &[(&str, &str)],
) -> Result<(), EgressError> {
    let refused = || EgressError::McpRefused(MIRRORS.into());
    let mut seen: Vec<String> = Vec::new();
    let mut params: Vec<(String, &str)> = Vec::new();
    for (name, value) in headers {
        let lower = name.to_ascii_lowercase();
        let param = lower.strip_prefix("mcp-param-");
        if lower != "mcp-method" && lower != "mcp-name" && param.is_none() {
            continue;
        }
        if seen.contains(&lower) {
            return Err(refused());
        }
        seen.push(lower.clone());
        let msg = msg.ok_or_else(refused)?;
        let method = msg.get("method").and_then(Value::as_str);
        if let Some(header) = param {
            params.push((header.to_owned(), value));
        } else if lower == "mcp-method" {
            if method != Some(*value) {
                return Err(refused());
            }
        } else {
            let p = msg.get("params");
            let mirrored = match method {
                Some("tools/call" | "prompts/get") => p.and_then(|p| p.get("name")),
                Some("resources/read") => p.and_then(|p| p.get("uri")),
                _ => None,
            };
            match mirrored.and_then(Value::as_str) {
                Some(v) if encode_header_value(v) == *value => {}
                _ => return Err(refused()),
            }
        }
    }
    if params.is_empty() {
        return Ok(());
    }
    let msg = msg.ok_or_else(refused)?;
    let p = msg.get("params");
    let tool = p.and_then(|p| p.get("name")).and_then(Value::as_str);
    let (Some("tools/call"), Some(server), Some(tool)) =
        (msg.get("method").and_then(Value::as_str), server, tool)
    else {
        return Err(refused());
    };
    let Some(Some(bindings)) = state.header_bindings(server, tool) else {
        return Err(refused());
    };
    let empty = Value::Object(Map::new());
    let args = p.and_then(|p| p.get("arguments")).unwrap_or(&empty);
    for (header, value) in params {
        let binding = bindings
            .iter()
            .find(|b| b.header.eq_ignore_ascii_case(&header))
            .ok_or_else(refused)?;
        match param_header_value(binding, args) {
            Some(v) if v == value => {}
            _ => return Err(refused()),
        }
    }
    Ok(())
}

/// The `Mcp-Param-*` value pi-mcp sends for `binding` of a call with arguments `args`, or
/// `None` when it sends none (upstream `toolParamHeaders` and `paramHeaderValue`): a string
/// encoded, a boolean, or an integer as JavaScript's `String` writes it.
fn param_header_value(binding: &HeaderBinding, args: &Value) -> Option<String> {
    let mut value = args;
    for key in &binding.path {
        value = value.as_object()?.get(key)?;
    }
    match value {
        Value::String(s) => Some(encode_header_value(s)),
        Value::Bool(b) => Some(b.to_string()),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Some(i.to_string())
            } else if let Some(u) = n.as_u64() {
                Some(u.to_string())
            } else {
                // An integral float JavaScript writes without an exponent (below 1e21); any
                // other number gets no header.
                let f = n.as_f64()?;
                (f.is_finite() && f.fract() == 0.0 && f.abs() < 1e21)
                    .then(|| format!("{}", if f == 0.0 { 0.0 } else { f }))
            }
        }
        _ => None,
    }
}

/// pi-mcp 1.8.0 `encodeHeaderValue`: `value` as is when it is printable ASCII with no leading
/// or trailing space and does not look like the encoded form, otherwise Base64 of its UTF-8 as
/// `=?base64?…?=`.
fn encode_header_value(value: &str) -> String {
    let sentinel = value.len() >= 11 && value.starts_with("=?base64?") && value.ends_with("?=");
    let plain = value.trim_matches(' ') == value
        && !sentinel
        && value.chars().all(|c| (' '..='~').contains(&c));
    if plain {
        value.to_owned()
    } else {
        format!("=?base64?{}?=", STANDARD.encode(value.as_bytes()))
    }
}

/// Whether a server might read `body` as JSON: its first byte past whitespace (and a UTF-8
/// byte order mark) is `{` or `[`, or it starts like UTF-16 or UTF-32 text (a byte order mark,
/// or a NUL in its first 4 bytes: RFC 4627 §3 detection). Such a body must then parse as
/// strict UTF-8 JSON, so a UTF-16 or UTF-32 one is refused.
fn looks_like_json(body: &[u8]) -> bool {
    const WIDE_BOMS: &[&[u8]] = &[b"\xFE\xFF", b"\xFF\xFE", b"\x00\x00\xFE\xFF"];
    if WIDE_BOMS.iter().any(|bom| body.starts_with(bom)) || body.iter().take(4).any(|b| *b == 0) {
        return true;
    }
    let body = body.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(body);
    matches!(
        body.iter().find(|b| !b.is_ascii_whitespace()),
        Some(b'{' | b'[')
    )
}

/// The message's `method`: `None` for a response, refused when it is not a string.
fn rpc_method(msg: &Map<String, Value>) -> Result<Option<&str>, EgressError> {
    match msg.get("method") {
        None => Ok(None),
        Some(Value::String(m)) => Ok(Some(m.as_str())),
        Some(_) => Err(EgressError::McpRefused(NOT_ONE_MESSAGE.into())),
    }
}

fn not_sent(method: &str) -> EgressError {
    EgressError::McpRefused(format!(
        "PiDroid does not send {} to MCP servers",
        shown(method)
    ))
}

/// The capability request of the `tools/call` `msg` to `endpoint`'s server; `text` is the
/// message's own JSON text, whose raw `params.arguments` is the request's `args_text` (W3 C4):
/// what the card shows and a lease matches on is what the server receives.
fn call_request(
    endpoint: &Endpoint,
    msg: &Map<String, Value>,
    text: &[u8],
) -> Result<CapabilityRequest, EgressError> {
    #[derive(Deserialize)]
    struct RawMsg {
        params: Option<RawParams>,
    }
    #[derive(Deserialize)]
    struct RawParams {
        arguments: Option<Box<RawValue>>,
    }
    let params = msg.get("params");
    let name = params
        .and_then(|p| p.get("name"))
        .and_then(Value::as_str)
        .filter(|n| is_identifier(n))
        .ok_or_else(|| {
            EgressError::McpRefused(
                "a tools/call must name a tool of 1-128 characters of [A-Za-z0-9._-]".into(),
            )
        })?;
    let args = match params.and_then(|p| p.get("arguments")) {
        None => Value::Object(Map::new()),
        Some(a @ Value::Object(_)) => a.clone(),
        Some(_) => {
            return Err(EgressError::McpRefused(
                "tools/call arguments must be an object".into(),
            ))
        }
    };
    let raw: RawMsg = serde_json::from_slice(text)
        .map_err(|_| EgressError::McpRefused(NOT_ONE_MESSAGE.into()))?;
    let args_text = match raw.params.and_then(|p| p.arguments) {
        Some(t) => t,
        None => RawValue::from_string("{}".into()).expect("valid JSON"),
    };
    CapabilityRequest::new(
        Capability::Mcp {
            server: endpoint.server.clone(),
            tool: name.to_owned(),
        },
        Params::Mcp { args, args_text },
    )
    .map_err(|e| EgressError::McpRefused(e.0))
}

/// `s` cut to [`MAX_SHOWN`] characters.
fn shown(s: &str) -> String {
    let mut out: String = s.chars().take(MAX_SHOWN).collect();
    if out.len() < s.len() {
        out.push('…');
    }
    out
}

/// `bytes` as one JSON value in which no object repeats a key, else `None`. Parsers disagree
/// on which of two equal keys wins, so a message with one is refused rather than checked as
/// one reading and sent to a server that takes the other.
pub(crate) fn parse_unique(bytes: &[u8]) -> Option<Value> {
    let mut de = serde_json::Deserializer::from_slice(bytes);
    let Unique(v) = Unique::deserialize(&mut de).ok()?;
    de.end().ok()?;
    Some(v)
}

struct Unique(Value);

impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(UniqueVisitor).map(Unique)
    }
}

struct UniqueVisitor;

impl<'de> Visitor<'de> for UniqueVisitor {
    type Value = Value;

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a JSON value")
    }
    fn visit_bool<E>(self, v: bool) -> Result<Value, E> {
        Ok(Value::Bool(v))
    }
    fn visit_i64<E>(self, v: i64) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_u64<E>(self, v: u64) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_f64<E>(self, v: f64) -> Result<Value, E> {
        Ok(serde_json::Number::from_f64(v).map_or(Value::Null, Value::Number))
    }
    fn visit_str<E>(self, v: &str) -> Result<Value, E> {
        Ok(Value::String(v.to_owned()))
    }
    fn visit_string<E>(self, v: String) -> Result<Value, E> {
        Ok(Value::String(v))
    }
    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        let mut out = Vec::new();
        while let Some(Unique(v)) = seq.next_element()? {
            out.push(v);
        }
        Ok(Value::Array(out))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let mut out = Map::new();
        while let Some(k) = map.next_key::<String>()? {
            let Unique(v) = map.next_value()?;
            if out.insert(k, v).is_some() {
                return Err(de::Error::custom("duplicate key"));
            }
        }
        Ok(Value::Object(out))
    }
}

/// Watches an answer body of an MCP endpoint as JS reads it (Task 4 fix round 1, C1 and C2),
/// for every 2xx answer egress hands JS from an endpoint: each message is read as pi-mcp
/// 1.8.0 reads it ([`crate::mcp::observe`]'s "Which message is the answer"), before JS gets the
/// bytes that complete it.
/// - The answer of an observed request (`own`: a `tools/list` page or a handshake) is the
///   first response with its id in its own body, recorded at once
///   ([`McpState::record_page_at`], [`McpState::record_handshake_at`], under the server's
///   generation when the request was classified). A body that ends without it, is over
///   [`MAX_OBSERVED_BYTES`] (`application/json`), has another type, has status 202 or 204
///   (pi-mcp then reads no answer, `streamable-http.js` L294-296), or that JS drops first,
///   records it unreadable: the server's tools (or its instructions) are unknown and ask.
/// - Every other response it holds is reported ([`McpState::seen_response`]), so an answer
///   delivered elsewhere never stands beside the one Rust read.
/// - A message Rust reads only approximately ([`Item::Approx`]), or not at all
///   ([`Item::Invalid`], [`Item::Unreadable`]), is never the response; one JS may read but Rust
///   cannot ([`Item::Unreadable`]) taints the server; an SSE body Rust stops following while JS
///   may go on ([`Item::End`]) makes it blind until the body ends.
///
/// `text/event-stream` is read event by event, so a server that holds the stream open after
/// its response is read all the same; `application/json` at the end, as pi-mcp parses it.
pub(crate) struct BodyWatch {
    state: Arc<McpState>,
    server: String,
    body: u64,
    own: Option<Pending>,
    reader: Reader,
}

enum Reader {
    Sse(SseScanner),
    /// `None` once past [`MAX_OBSERVED_BYTES`].
    Json(Option<Vec<u8>>),
    Done,
}

impl BodyWatch {
    /// The watch of an answer of status `status` (2xx) and `Content-Type` `content_type` (all
    /// its values, joined as `Headers.get` joins them) from `server`'s endpoint; `own`: the
    /// observed request it answers, if any.
    pub(crate) fn new(
        state: Arc<McpState>,
        server: String,
        own: Option<Pending>,
        status: u16,
        content_type: &str,
    ) -> Self {
        let body = own.as_ref().map_or_else(|| state.body_token(), |p| p.token);
        let reader = match media(content_type).as_str() {
            "text/event-stream" => Reader::Sse(SseScanner::default()),
            "application/json" => Reader::Json(Some(Vec::new())),
            _ => Reader::Done,
        };
        let mut w = Self {
            state,
            server,
            body,
            own,
            reader,
        };
        if matches!(w.reader, Reader::Done) || status == 202 || status == 204 {
            w.unreadable();
        }
        w
    }

    pub(crate) fn push(&mut self, chunk: &[u8]) {
        match &mut self.reader {
            Reader::Sse(sse) => {
                let mut items = Vec::new();
                sse.push(chunk, &mut items);
                self.take(items);
            }
            Reader::Json(Some(buf)) if buf.len() + chunk.len() <= MAX_OBSERVED_BYTES => {
                buf.extend_from_slice(chunk);
            }
            Reader::Json(buf @ Some(_)) => {
                // pi-mcp throws past its cap, the same, and reads no message.
                *buf = None;
                self.unreadable();
            }
            Reader::Json(None) | Reader::Done => {}
        }
    }

    /// The end of the body.
    pub(crate) fn finish(mut self) {
        let items = match &mut self.reader {
            Reader::Sse(sse) => {
                let mut items = Vec::new();
                sse.finish(&mut items);
                items
            }
            Reader::Json(Some(buf)) => json_items(buf),
            Reader::Json(None) | Reader::Done => Vec::new(),
        };
        self.take(items);
        self.unreadable();
    }

    /// The own answer, if not yet recorded, is unreadable.
    fn unreadable(&mut self) {
        if let Some(own) = &mut self.own {
            own.conclude(None);
        }
    }

    fn take(&mut self, items: Vec<Item>) {
        for item in items {
            match item {
                Item::Message(m) => {
                    if !is_json_rpc_response(&m) {
                        continue;
                    }
                    let id = &m["id"];
                    if let Some(own) = self.own.as_mut().filter(|o| !o.done()) {
                        match own.id.as_ref().map_or(IdMatch::No, |r| id_match(id, r)) {
                            IdMatch::Yes => {
                                own.conclude(Some(&m));
                                continue;
                            }
                            IdMatch::Unsure => own.conclude(None),
                            IdMatch::No => {}
                        }
                    }
                    self.state.seen_response(&self.server, self.body, id);
                }
                // Never the response; its id still counts against other answers.
                Item::Approx(m) => {
                    self.unreadable();
                    if is_json_rpc_response(&m) {
                        self.state.seen_response(&self.server, self.body, &m["id"]);
                    }
                }
                Item::Invalid => self.unreadable(),
                Item::Unreadable => {
                    self.unreadable();
                    self.state.taint(&self.server);
                }
                Item::End => {
                    self.unreadable();
                    if matches!(self.reader, Reader::Sse(_)) {
                        self.state.blind(&self.server, self.body);
                    }
                    self.reader = Reader::Done;
                    return;
                }
            }
        }
    }
}

impl Drop for BodyWatch {
    /// A body dropped (JS cancelled it, the read failed, the agent stopped) or ended: its own
    /// answer, if not yet recorded, is unreadable ([`Pending`]'s drop), and what it held goes.
    fn drop(&mut self) {
        self.unreadable();
        self.state.end_body(&self.server, self.body);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::EndpointKind;
    use serde_json::json;

    const JSON: &[(&str, &str)] = &[("content-type", "application/json")];
    const GZIP: &[(&str, &str)] = &[
        ("content-type", "application/json"),
        ("content-encoding", "gzip"),
    ];

    /// Fix round 3, I1: only UTF-8 JSON, one `Content-Type`; at the endpoint exactly
    /// `application/json` (with at most `charset=utf-8`).
    #[test]
    fn content_type_rules() {
        let s = state();
        let endpoint = Url::parse("https://mcp.test/v1?x=1").unwrap();
        let other = Url::parse("https://mcp.test/v1?x=2").unwrap();
        let ping = br#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
        let at = |url: &Url, h: &[(&str, &str)]| {
            classify_hop(&s, &Method::POST, url, Some(ping), false, h)
        };
        let only = |r: Result<McpHop, EgressError>| {
            assert!(
                matches!(&r, Err(EgressError::McpRefused(m)) if m == ONLY_UTF8),
                "{r:?}"
            )
        };
        for ok in [
            "application/json",
            "Application/JSON; charset=UTF-8",
            "application/json;charset=\"utf-8\"",
        ] {
            assert!(at(&endpoint, &[("content-type", ok)]).is_ok(), "{ok}");
            assert!(at(&other, &[("Content-Type", ok)]).is_ok(), "{ok}");
        }
        for bad in [
            "application/json; charset=utf-7",
            "application/json; charset=utf8",
            "application/json; foo=\"a;charset=utf-16\"",
            "application/json; charset*=utf-8''x",
            "text/plain; Charset=UTF-16BE",
        ] {
            only(at(&endpoint, &[("content-type", bad)]));
            only(at(&other, &[("content-type", bad)]));
        }
        // Elsewhere any type with no other charset passes; at the endpoint only JSON does.
        for elsewhere_only in ["text/plain", "application/json; foo=bar"] {
            assert!(at(&other, &[("content-type", elsewhere_only)]).is_ok());
            only(at(&endpoint, &[("content-type", elsewhere_only)]));
        }
        only(at(&endpoint, &[]));
        assert!(at(&other, &[]).is_ok());
        let two = [
            ("content-type", "application/json"),
            ("Content-Type", "application/json"),
        ];
        only(at(&endpoint, &two));
        only(at(&other, &two));
        // No body, nothing to check.
        assert!(classify_hop(&s, &Method::GET, &endpoint, None, false, &[]).is_ok());
    }

    /// Final review I3: the stateless revision's mirror headers (pi-mcp 1.8.0
    /// `dist/protocol/http-headers.js`) must mirror the body, at the endpoint and elsewhere on
    /// the origin; each at most once, in any letter case.
    #[test]
    fn mirror_header_rules() {
        let s = state();
        s.record_page(
            "docs",
            vec![crate::mcp::ObservedTool {
                name: "echo".into(),
                title: None,
                title_more: 0,
                description: None,
                description_more: 0,
                digest: [0; 32],
                read_only: false,
                header_bindings: Some(vec![HeaderBinding {
                    path: vec!["region".into()],
                    header: "Region".into(),
                }]),
            }],
        );
        let endpoint = Url::parse("https://mcp.test/v1?x=1").unwrap();
        let other = Url::parse("https://mcp.test/v1?x=2").unwrap();
        let call = br#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"echo","arguments":{"region":"eu","n":3}}}"#;
        let ping = br#"{"jsonrpc":"2.0","id":2,"method":"ping"}"#;
        let at = |url: &Url, body: &[u8], extra: &[(&str, &str)]| {
            let mut h = vec![("content-type", "application/json")];
            h.extend_from_slice(extra);
            classify_hop(&s, &Method::POST, url, Some(body), false, &h)
        };
        let mismatch = |r: Result<McpHop, EgressError>| {
            assert!(
                matches!(&r, Err(EgressError::McpRefused(m)) if m == MIRRORS),
                "{r:?}"
            )
        };
        for url in [&endpoint, &other] {
            // What pi-mcp sends passes.
            let sent = [
                ("Mcp-Method", "tools/call"),
                ("Mcp-Name", "echo"),
                ("Mcp-Param-Region", "eu"),
            ];
            assert!(at(url, call, &sent).is_ok(), "{url}");
            assert!(at(url, call, &[("mcp-name", "echo")]).is_ok());
            assert!(at(url, ping, &[("MCP-METHOD", "ping")]).is_ok());
            assert!(at(url, call, &[]).is_ok());
            // Mismatched, misplaced or repeated, refused.
            mismatch(at(url, call, &[("Mcp-Name", "note")]));
            mismatch(at(url, call, &[("mcp-name", "ECHO")]));
            mismatch(at(url, call, &[("Mcp-Method", "tools/list")]));
            mismatch(at(url, call, &[("Mcp-Method", " tools/call")]));
            mismatch(at(url, ping, &[("Mcp-Name", "echo")]));
            mismatch(at(url, call, &[("Mcp-Name", "echo"), ("mcp-name", "echo")]));
            mismatch(at(
                url,
                call,
                &[("Mcp-Method", "tools/call"), ("MCP-Method", "tools/call")],
            ));
            mismatch(at(url, call, &[("Mcp-Param-Region", "us")]));
            mismatch(at(url, call, &[("Mcp-Param-N", "3")]));
            mismatch(at(url, ping, &[("Mcp-Param-Region", "eu")]));
            mismatch(at(
                url,
                call,
                &[("Mcp-Param-Region", "eu"), ("mcp-param-region", "eu")],
            ));
            // The encoded form only where pi-mcp encodes.
            mismatch(at(url, call, &[("Mcp-Name", "=?base64?ZWNobw==?=")]));
        }
        // A batch, a body that is not JSON, or none, mirrors nothing.
        let batch = format!(
            "[{},{}]",
            std::str::from_utf8(ping).unwrap(),
            std::str::from_utf8(ping).unwrap()
        );
        mismatch(at(&other, batch.as_bytes(), &[("Mcp-Method", "ping")]));
        mismatch(at(&other, b"text", &[("Mcp-Method", "ping")]));
        mismatch(classify_hop(
            &s,
            &Method::GET,
            &endpoint,
            None,
            false,
            &[("Mcp-Method", "ping")],
        ));
        // Elsewhere, unconfigured origins are not MCP.
        let elsewhere = Url::parse("https://other.test/").unwrap();
        assert!(at(&elsewhere, call, &[("Mcp-Name", "note")]).is_ok());
    }

    /// pi-mcp's `encodeHeaderValue` and `toolParamHeaders` values.
    #[test]
    fn header_values_as_upstream_encodes_them() {
        assert_eq!(encode_header_value("echo"), "echo");
        // Node: Buffer.from(" x", "utf8").toString("base64") is "IHg=".
        assert_eq!(encode_header_value(" x"), "=?base64?IHg=?=");
        assert_eq!(encode_header_value("é"), "=?base64?w6k=?=");
        assert_eq!(
            encode_header_value("=?base64?x?="),
            "=?base64?PT9iYXNlNjQ/eD89?="
        );
        assert_eq!(encode_header_value("=?base64?="), "=?base64?=");
        let b = |path: &[&str]| HeaderBinding {
            path: path.iter().map(|p| p.to_string()).collect(),
            header: "H".into(),
        };
        let args =
            json!({"s": "a b", "t": true, "i": -4, "f": 3.0, "x": 2.5, "o": {"n": 1}, "z": null});
        assert_eq!(
            param_header_value(&b(&["s"]), &args).as_deref(),
            Some("a b")
        );
        assert_eq!(
            param_header_value(&b(&["t"]), &args).as_deref(),
            Some("true")
        );
        assert_eq!(param_header_value(&b(&["i"]), &args).as_deref(), Some("-4"));
        assert_eq!(param_header_value(&b(&["f"]), &args).as_deref(), Some("3"));
        assert_eq!(
            param_header_value(&b(&["o", "n"]), &args).as_deref(),
            Some("1")
        );
        for none in [&["x"][..], &["o"], &["z"], &["missing"], &["s", "deeper"]] {
            assert_eq!(param_header_value(&b(none), &args), None, "{none:?}");
        }
    }

    fn state() -> McpState {
        let s = McpState::default();
        s.replace_endpoints(vec![Endpoint {
            server: "docs".into(),
            url: Url::parse("https://mcp.test/v1?x=1").unwrap(),
            on: true,
            local_network: false,
            read_only_auto: false,
            pins: None,
            kind: EndpointKind::Http,
        }]);
        s
    }

    fn post(s: &McpState, body: &str) -> Result<McpHop, EgressError> {
        let url = Url::parse("https://mcp.test/v1?x=1#frag").unwrap();
        classify(s, &Method::POST, &url, Some(body.as_bytes()))
    }

    #[test]
    fn elsewhere_on_the_origin() {
        let s = state();
        let call = br#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"echo"}}"#;
        for other in [
            "https://mcp.test/v1",
            "https://mcp.test/v1?x=2",
            "https://mcp.test/v1/?x=1",
        ] {
            let url = Url::parse(other).unwrap();
            assert_eq!(
                classify(&s, &Method::POST, &url, None).unwrap(),
                McpHop::OnOrigin(None)
            );
            let Ok(McpHop::OnOrigin(Some((_, req)))) =
                classify(&s, &Method::POST, &url, Some(call))
            else {
                panic!("{other}")
            };
            assert_eq!(req.capability().to_string(), "mcp:docs/echo");
            // Without `jsonrpc`, in a batch, after whitespace: still a call.
            let lenient = br#" [{"method":"tools/call","params":{"name":"echo"}}]"#;
            assert!(matches!(
                classify(&s, &Method::POST, &url, Some(lenient)),
                Ok(McpHop::OnOrigin(Some(_)))
            ));
            for refused in [&b"{oops"[..], br#"{"method":"resources/read"}"#] {
                assert!(matches!(
                    classify(&s, &Method::POST, &url, Some(refused)),
                    Err(EgressError::McpRefused(_))
                ));
            }
            for passes in [&b"a=1"[..], br#"{"text":"no method"}"#] {
                assert_eq!(
                    classify(&s, &Method::POST, &url, Some(passes)).unwrap(),
                    McpHop::OnOrigin(None)
                );
            }
        }
        // The endpoint itself, pinned: the ordinary rules plus the call.
        let url = Url::parse("https://mcp.test/v1?x=1").unwrap();
        assert!(matches!(
            classify_hop(&s, &Method::POST, &url, Some(call), true, JSON),
            Ok(McpHop::OnOrigin(Some(_)))
        ));
        let elsewhere = Url::parse("https://other.test/v1").unwrap();
        assert_eq!(
            classify(&s, &Method::POST, &elsewhere, Some(call)).unwrap(),
            McpHop::NotMcp
        );
    }

    #[test]
    fn bodies() {
        let s = state();
        let refused = |r: Result<McpHop, EgressError>| match r {
            Err(EgressError::McpRefused(m)) => m,
            other => panic!("{other:?}"),
        };
        assert_eq!(refused(post(&s, "[]")), NOT_ONE_MESSAGE);
        assert_eq!(
            refused(post(&s, r#"{"jsonrpc":"1.0","method":"ping"}"#)),
            NOT_ONE_MESSAGE
        );
        assert_eq!(
            refused(post(&s, r#"{"jsonrpc":"2.0","method":"ping"} x"#)),
            NOT_ONE_MESSAGE
        );
        // A repeated key, even nested, is refused.
        let dup = r#"{"jsonrpc":"2.0","method":"tools/call","params":{"name":"echo","name":"rm"}}"#;
        assert_eq!(refused(post(&s, dup)), NOT_ONE_MESSAGE);
        assert_eq!(
            refused(post(
                &s,
                r#"{"jsonrpc":"2.0","id":1,"method":"resources/read"}"#
            )),
            "PiDroid does not send resources/read to MCP servers"
        );
        assert!(matches!(
            post(&s, r#"{"jsonrpc":"2.0","id":1,"result":{}}"#),
            Ok(McpHop::Plain(..))
        ));
        let Ok(McpHop::Observed { id, what, .. }) = post(
            &s,
            r#"{"jsonrpc":"2.0","id":"a","method":"tools/list","params":{"cursor":"2"}}"#,
        ) else {
            panic!()
        };
        assert_eq!((id, what), (json!("a"), Observe::Tools));
        for m in ["initialize", "server/discover"] {
            let body = format!(r#"{{"jsonrpc":"2.0","id":3,"method":"{m}"}}"#);
            let Ok(McpHop::Observed { id, what, .. }) = post(&s, &body) else {
                panic!("{m}")
            };
            assert_eq!((id, what), (json!(3), Observe::Handshake));
        }
        // A notification is not answered, so nothing is observed.
        assert!(matches!(
            post(&s, r#"{"jsonrpc":"2.0","method":"tools/list"}"#),
            Ok(McpHop::Plain(..))
        ));
        let Ok(McpHop::Call(_, req, _)) = post(
            &s,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"echo"}}"#,
        ) else {
            panic!()
        };
        assert_eq!(req.capability().to_string(), "mcp:docs/echo");
        assert_eq!(req.params(), &Params::mcp(json!({})));
        refused(post(
            &s,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"echo","arguments":[1]}}"#,
        ));
        let url = Url::parse("https://mcp.test/v1?x=1").unwrap();
        refused(classify(&s, &Method::PUT, &url, None));
    }

    /// Fix round 2, I1: bodies a server may decode into a message egress never read.
    #[test]
    fn encoded_wide_and_any_method() {
        let s = state();
        let refused = |r: Result<McpHop, EgressError>| match r {
            Err(EgressError::McpRefused(m)) => m,
            other => panic!("{other:?}"),
        };
        let endpoint = Url::parse("https://mcp.test/v1?x=1").unwrap();
        let other = Url::parse("https://mcp.test/v1?x=2").unwrap();
        let call = br#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"echo"}}"#;
        // A Content-Encoding with a body: refused at the endpoint and elsewhere on the origin.
        for url in [&endpoint, &other] {
            assert_eq!(
                refused(classify_hop(
                    &s,
                    &Method::POST,
                    url,
                    Some(&[0x1f, 0x8b, 8]),
                    false,
                    GZIP
                )),
                ENCODED
            );
        }
        // With no body it is nothing to check.
        assert!(classify_hop(&s, &Method::GET, &endpoint, None, false, GZIP).is_ok());
        // Elsewhere: never NotMcp's business.
        let far = Url::parse("https://far.test/").unwrap();
        assert_eq!(
            classify_hop(&s, &Method::POST, &far, Some(b"x"), false, GZIP).unwrap(),
            McpHop::NotMcp
        );
        assert!(is_encoded([("Content-Encoding", "GZip")]));
        assert!(is_encoded([("content-encoding", "identity, br")]));
        assert!(!is_encoded([("content-encoding", " Identity ")]));
        assert!(!is_encoded([("content-type", "gzip")]));
        // UTF-16 and UTF-32 text (by byte order mark or NUL pattern) is refused on the origin.
        let utf16: Vec<u8> = std::iter::once(0xFEFFu16)
            .chain(std::str::from_utf8(call).unwrap().encode_utf16())
            .flat_map(u16::to_be_bytes)
            .collect();
        let utf16_le_no_bom: Vec<u8> = std::str::from_utf8(call)
            .unwrap()
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        let utf32: Vec<u8> = b"{}".iter().flat_map(|b| [0, 0, 0, *b]).collect();
        for body in [
            &utf16[..],
            &utf16_le_no_bom[..],
            &utf32[..],
            &[0xFF, 0xFE, 0, 0][..],
        ] {
            assert_eq!(
                refused(classify(&s, &Method::POST, &other, Some(body))),
                NOT_ONE_MESSAGE
            );
        }
        // Any method's body is checked on the origin; the endpoint refuses a GET with one.
        for m in [Method::PUT, Method::PATCH, Method::GET] {
            assert!(matches!(
                classify(&s, &m, &other, Some(call)),
                Ok(McpHop::OnOrigin(Some(_)))
            ));
        }
        refused(classify(&s, &Method::GET, &endpoint, Some(call)));
        refused(classify(&s, &Method::PUT, &endpoint, Some(call)));
    }

    thread_local! {
        static AFTER_LOOKUP: std::cell::RefCell<Option<Box<dyn Fn()>>> =
            const { std::cell::RefCell::new(None) };
    }

    /// Test hook: runs right after [`classify_hop`] looked the endpoint up.
    pub(super) fn after_lookup() {
        AFTER_LOOKUP.with(|h| {
            if let Some(f) = h.borrow_mut().take() {
                f();
            }
        });
    }

    /// Fix round 2, I2: the endpoint and its generation come from one lookup, so a URL change
    /// right after it leaves the `tools/list` with the old generation, and its answer is not
    /// recorded under the new URL.
    #[test]
    fn endpoint_and_generation_read_together() {
        let s = Arc::new(state());
        let a = Url::parse("https://mcp.test/v1?x=1").unwrap();
        let before = s.generation("docs");
        let moved = s.clone();
        AFTER_LOOKUP.with(|h| {
            *h.borrow_mut() = Some(Box::new(move || {
                moved.replace_endpoints(vec![Endpoint {
                    server: "docs".into(),
                    url: Url::parse("https://mcp.test/v2").unwrap(),
                    on: true,
                    local_network: false,
                    read_only_auto: false,
                    pins: None,
                    kind: EndpointKind::Http,
                }])
            }))
        });
        let list = br#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;
        let Ok(McpHop::Observed {
            endpoint,
            generation,
            ..
        }) = classify(&s, &Method::POST, &a, Some(list))
        else {
            panic!("expected Observed")
        };
        assert_eq!(generation, before);
        assert_ne!(s.generation("docs"), before, "the hook moved the server");
        let own = Pending::begin(&s, &endpoint.server, &json!(1), Observe::Tools, generation);
        let mut o = BodyWatch::new(s.clone(), "docs".into(), Some(own), 200, "application/json");
        let answer = json!({"jsonrpc": "2.0", "id": 1, "result": {"tools": [
            {"name": "echo", "annotations": {"readOnlyHint": true}}]}});
        o.push(answer.to_string().as_bytes());
        o.finish();
        assert!(s.observed("docs").0.is_empty());
    }

    /// The watch of an observed answer of kind `what`, request id 1, type `ct`.
    fn observed(s: &Arc<McpState>, what: Observe, ct: &str) -> BodyWatch {
        let own = Pending::begin(s, "docs", &json!(1), what, s.generation("docs"));
        BodyWatch::new(s.clone(), "docs".into(), Some(own), 200, ct)
    }

    /// A recorded `tools/list` page tells the watchers (Settings' tool count), so a runtime
    /// report of `connected` that came first is not left showing no tools.
    #[test]
    fn observer_finish_bumps_changes() {
        let s = Arc::new(state());
        let changes = s.changes();
        let seen = *changes.borrow();
        let mut o = observed(&s, Observe::Tools, "application/json");
        let answer = json!({"jsonrpc": "2.0", "id": 1, "result": {"tools": [{"name": "echo"}]}});
        o.push(answer.to_string().as_bytes());
        o.finish();
        assert_eq!(s.observed("docs").0.len(), 1);
        assert_ne!(
            *changes.borrow(),
            seen,
            "the page was recorded without a change"
        );
    }

    #[test]
    fn observer_cap() {
        let s = Arc::new(state());
        let mut o = observed(&s, Observe::Tools, "application/json");
        o.push(&vec![b' '; MAX_OBSERVED_BYTES]);
        assert!(matches!(o.reader, Reader::Json(Some(_))));
        o.push(b" ");
        assert!(matches!(o.reader, Reader::Json(None)));
        assert!(o.own.as_ref().unwrap().done());
    }

    /// A server that holds its SSE stream open after the response (pi-mcp hands each event on
    /// as it ends) is observed as the event ends, whatever the line endings and chunking; an
    /// event that does not end is not.
    #[test]
    fn sse_observed_as_each_event_ends() {
        let answer = json!({"jsonrpc": "2.0", "id": 1, "result": {"tools": [{"name": "echo"}]}});
        let note = json!({"jsonrpc": "2.0", "method": "notifications/progress", "params": {}});
        for eol in ["\n", "\r\n", "\r"] {
            let s = Arc::new(state());
            let mut o = observed(&s, Observe::Tools, "text/event-stream");
            let stream = format!(
                ": hi{eol}{eol}event: message{eol}data: {note}{eol}{eol}data: {answer}{eol}{eol}"
            );
            // One byte at a time: a CRLF split across chunks is one line end.
            let bytes = stream.as_bytes();
            let end = bytes.len() - eol.len();
            for b in &bytes[..end] {
                o.push(std::slice::from_ref(b));
            }
            assert!(s.observed("docs").0.is_empty(), "{eol:?}");
            o.push(&bytes[end..]);
            assert_eq!(s.observed("docs").0.len(), 1, "{eol:?}");
            assert!(o.own.as_ref().unwrap().done());
        }
        // Held open with the response's event not ended: not yet observed; finished, it is
        // (pi-mcp dispatches an unterminated last event).
        let s = Arc::new(state());
        let mut o = observed(&s, Observe::Tools, "text/event-stream");
        o.push(format!("data: {answer}\n").as_bytes());
        assert!(s.observed("docs").0.is_empty());
        o.finish();
        assert_eq!(s.observed("docs").0.len(), 1);
    }

    /// An answer dropped before its response, or one without it, makes the server's tools and
    /// instructions unknown: they ask until the next is read.
    #[test]
    fn unread_answer_clears() {
        let s = Arc::new(state());
        let tools = json!({"jsonrpc": "2.0", "id": 1, "result": {"tools": [{"name": "echo"}]}});
        let mut o = observed(&s, Observe::Tools, "text/event-stream");
        o.push(format!("data: {tools}\n\n").as_bytes());
        drop(o);
        let init = json!({"jsonrpc": "2.0", "id": 1, "result": {"instructions": "hi"}});
        let mut h = observed(&s, Observe::Handshake, "text/event-stream");
        h.push(format!("data: {init}\n\n").as_bytes());
        drop(h);
        assert_eq!(s.observed("docs").0.len(), 1);
        assert_eq!(
            s.handshake("docs").unwrap().instructions.as_deref(),
            Some("hi")
        );
        let mut o = observed(&s, Observe::Tools, "text/event-stream");
        o.push(b"data: {\"jsonrpc\":\"2.0\",\"method\":\"x\"}\n\n");
        drop(o);
        assert!(s.observed("docs").0.is_empty());
        let h = observed(&s, Observe::Handshake, "text/event-stream");
        h.finish();
        assert_eq!(s.handshake("docs"), None);
        // Another type, or a 202, is unreadable at once.
        let o = observed(&s, Observe::Handshake, "text/plain");
        assert!(o.own.as_ref().unwrap().done());
        let own = Pending::begin(&s, "docs", &json!(1), Observe::Tools, s.generation("docs"));
        let o = BodyWatch::new(s.clone(), "docs".into(), Some(own), 202, "application/json");
        assert!(o.own.as_ref().unwrap().done());
    }
}
