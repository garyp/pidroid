//! MCP-aware egress (plan 2e decisions 2, 3 and 11): what a hop to a configured MCP endpoint
//! may carry, and the `tools/list` answers egress reads on their way to JS.
//!
//! A hop whose URL is exactly an endpoint's ([`McpState::endpoint_for`]) needs no `net:` card:
//! configuring the server is the grant. Instead its body is checked ([`classify`]):
//! - `GET` and `DELETE` (Streamable HTTP's stream and session end) pass; other HTTP methods
//!   but `POST` are refused.
//! - A `POST` body must be one JSON-RPC 2.0 object, with no key repeated anywhere in it (so the
//!   server cannot read a different message from the one checked here).
//! - A response (no `method`) and the allowlisted methods pass: `initialize`, `ping`,
//!   `server/discover`, `notifications/initialized`, `notifications/cancelled`,
//!   `notifications/progress`, and `tools/list`, whose answer is observed.
//! - `tools/call` is the capability `mcp:<server>/<params.name>` with
//!   `Params::Mcp { args: params.arguments }` (`{}` when absent), asked of the broker for the
//!   fetch's tool call: a lease of exactly those arguments, a lasting grant or the server's own
//!   read-only mark allows it; otherwise it asks on the call's card, or is refused when the
//!   fetch names no call.
//! - Every other method is refused `McpRefused`.

use std::sync::Arc;

use reqwest::Method;
use serde::de::{self, Deserializer, MapAccess, SeqAccess, Visitor};
use serde::Deserialize;
use serde_json::{Map, Value};
use url::Url;

use super::EgressError;
use crate::broker::capability::{is_identifier, Capability, CapabilityRequest, Params};
use crate::mcp::{parse_tools_list, Endpoint, McpState, MAX_OBSERVED_BYTES};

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
/// Longest method or tool name repeated in a refusal, in characters.
const MAX_SHOWN: usize = 128;

/// What a hop is to the MCP rules.
#[derive(Debug, Clone, PartialEq)]
pub enum McpHop {
    /// Not an endpoint's URL: the ordinary rules.
    NotMcp,
    /// To the endpoint, carrying nothing to check.
    Plain(Endpoint),
    /// A `tools/call`, sent once the broker allows the request.
    Call(Endpoint, CapabilityRequest),
    /// A `tools/list` with JSON-RPC id `id`; `first_page`: no `params.cursor`.
    ListTools {
        endpoint: Endpoint,
        id: Value,
        first_page: bool,
    },
}

/// Classifies the hop `method url` with request body `body` (see the module docs).
pub fn classify(
    state: &McpState,
    method: &Method,
    url: &Url,
    body: Option<&[u8]>,
) -> Result<McpHop, EgressError> {
    let Some(endpoint) = state.endpoint_for(url) else {
        return Ok(McpHop::NotMcp);
    };
    if *method == Method::GET || *method == Method::DELETE {
        return Ok(McpHop::Plain(endpoint));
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
    let method = match msg.get("method") {
        // A response to a server's request.
        None => return Ok(McpHop::Plain(endpoint)),
        Some(Value::String(m)) => m.as_str(),
        Some(_) => return Err(refused()),
    };
    let params = msg.get("params");
    match method {
        m if ALLOWED.contains(&m) => Ok(McpHop::Plain(endpoint)),
        "tools/list" => Ok(McpHop::ListTools {
            endpoint,
            id: msg.get("id").cloned().unwrap_or(Value::Null),
            first_page: params.and_then(|p| p.get("cursor")).is_none(),
        }),
        "tools/call" => {
            let name = params
                .and_then(|p| p.get("name"))
                .and_then(Value::as_str)
                .filter(|n| is_identifier(n))
                .ok_or_else(|| {
                    EgressError::McpRefused(
                        "a tools/call must name a tool of 1-128 characters of [A-Za-z0-9._-]"
                            .into(),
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
            let req = CapabilityRequest::new(
                Capability::Mcp {
                    server: endpoint.server.clone(),
                    tool: name.to_owned(),
                },
                Params::Mcp { args },
            )
            .map_err(|e| EgressError::McpRefused(e.0))?;
            Ok(McpHop::Call(endpoint, req))
        }
        other => Err(EgressError::McpRefused(format!(
            "PiDroid does not send {} to MCP servers",
            shown(other)
        ))),
    }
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
fn parse_unique(bytes: &[u8]) -> Option<Value> {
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

/// Collects the body of a `tools/list` answer as JS reads it, and records its tools when JS
/// reaches the end ([`McpState::record_page`]). A body over [`MAX_OBSERVED_BYTES`] is dropped
/// unread; a body JS never finishes is never observed.
pub(crate) struct Observer {
    state: Arc<McpState>,
    endpoint: Endpoint,
    id: Value,
    first_page: bool,
    content_type: String,
    /// `None` once past [`MAX_OBSERVED_BYTES`].
    buf: Option<Vec<u8>>,
}

impl Observer {
    pub(crate) fn new(
        state: Arc<McpState>,
        endpoint: Endpoint,
        id: Value,
        first_page: bool,
        content_type: String,
    ) -> Self {
        Self {
            state,
            endpoint,
            id,
            first_page,
            content_type,
            buf: Some(Vec::new()),
        }
    }

    pub(crate) fn push(&mut self, chunk: &[u8]) {
        if let Some(buf) = &mut self.buf {
            if buf.len() + chunk.len() > MAX_OBSERVED_BYTES {
                self.buf = None;
            } else {
                buf.extend_from_slice(chunk);
            }
        }
    }

    /// The end of the body: records the page, unless the server's endpoint changed meanwhile.
    /// A first page that cannot be read (too large, malformed, an error) leaves the server
    /// with no observed tools, so they all ask.
    pub(crate) fn finish(self) {
        let current = self
            .state
            .endpoint_for(&self.endpoint.url)
            .is_some_and(|e| e.server == self.endpoint.server);
        if !current {
            return;
        }
        let tools = self
            .buf
            .as_deref()
            .and_then(|b| parse_tools_list(&self.content_type, b, &self.id));
        match tools {
            Some(tools) => self
                .state
                .record_page(&self.endpoint.server, self.first_page, tools),
            None if self.first_page => {
                self.state
                    .record_page(&self.endpoint.server, true, Vec::new())
            }
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn state() -> McpState {
        let s = McpState::default();
        s.replace_endpoints(vec![Endpoint {
            server: "docs".into(),
            url: Url::parse("https://mcp.test/v1?x=1").unwrap(),
            local_network: false,
            ask_always: false,
        }]);
        s
    }

    fn post(s: &McpState, body: &str) -> Result<McpHop, EgressError> {
        let url = Url::parse("https://mcp.test/v1?x=1#frag").unwrap();
        classify(s, &Method::POST, &url, Some(body.as_bytes()))
    }

    #[test]
    fn exact_url_only() {
        let s = state();
        for other in [
            "https://mcp.test/v1",
            "https://mcp.test/v1?x=2",
            "https://mcp.test/v1/?x=1",
        ] {
            let url = Url::parse(other).unwrap();
            assert_eq!(
                classify(&s, &Method::POST, &url, None).unwrap(),
                McpHop::NotMcp
            );
        }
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
            Ok(McpHop::Plain(_))
        ));
        let Ok(McpHop::ListTools { id, first_page, .. }) = post(
            &s,
            r#"{"jsonrpc":"2.0","id":"a","method":"tools/list","params":{"cursor":"2"}}"#,
        ) else {
            panic!()
        };
        assert_eq!((id, first_page), (json!("a"), false));
        let Ok(McpHop::Call(_, req)) = post(
            &s,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"echo"}}"#,
        ) else {
            panic!()
        };
        assert_eq!(req.capability().to_string(), "mcp:docs/echo");
        assert_eq!(req.params(), &Params::Mcp { args: json!({}) });
        refused(post(
            &s,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"echo","arguments":[1]}}"#,
        ));
        let url = Url::parse("https://mcp.test/v1?x=1").unwrap();
        refused(classify(&s, &Method::PUT, &url, None));
    }

    #[test]
    fn observer_cap() {
        let s = Arc::new(state());
        let mut o = Observer::new(
            s,
            state()
                .endpoint_for(&Url::parse("https://mcp.test/v1?x=1").unwrap())
                .unwrap(),
            json!(1),
            true,
            "application/json".into(),
        );
        o.push(&vec![b' '; MAX_OBSERVED_BYTES]);
        assert!(o.buf.is_some());
        o.push(b" ");
        assert!(o.buf.is_none());
    }
}
