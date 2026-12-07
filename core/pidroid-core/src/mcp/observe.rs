//! Reads a server's own answers as egress streamed them to JS (plan 2e decision 2, Review
//! Focus 2; Phase 4 W3 C1): the tools of each `tools/list` page with their `readOnlyHint`s and
//! digests, and the `instructions` of `initialize` (or of `server/discover`, the stateless
//! revision's). JS cannot add to them: Rust reads the bytes the server sent.
//!
//! An answer is one JSON-RPC response, sent as `application/json` (one object, or an array of
//! objects) or as `text/event-stream` (Streamable HTTP, MCP 2025-11-25 `basic/transports.mdx`:
//! each event's `data` one JSON-RPC message). Only the response whose `id` is the request's
//! counts.
//!
//! **Digests** (Phase 4 Decision 13): SHA-256 over canonical JSON (keys sorted, no whitespace)
//! of a tool's `{name, title, description, inputSchema, annotations}`, computed from the tool as
//! the server sent it, before any text is cut for display (F4); and over the `instructions`
//! string's UTF-8 bytes. A server that only reorders keys or tools keeps its digests.

use bytes::Bytes;
use futures::{FutureExt, StreamExt};
use serde_json::Value;
use sha2::{Digest, Sha256};

use std::collections::HashSet;

use super::{HeaderBinding, ObservedTool, MAX_MCP_TOOLS};
use crate::broker::capability::card_unsafe;

/// Most bytes of one `tools/list` answer egress keeps to read; past it the page is not
/// observed, so its tools ask (plan 2e "Caps and values").
pub const MAX_OBSERVED_BYTES: usize = 4 * 1024 * 1024;
/// Longest `title` or `description` kept, in characters.
pub const MAX_TEXT_CHARS: usize = 256;
/// Longest `instructions` kept for display, in bytes (the runtime keeps as many,
/// `runtime-js/src/builtins/mcp-http/index.ts` `MAX_INSTRUCTIONS_BYTES`).
pub const MAX_INSTRUCTIONS_BYTES: usize = 8 * 1024;
/// The stateless revision; an `initialize` answered with it is not the server's handshake
/// (pi-mcp 1.8.0 `client.js` `initialize` then asks `server/discover`).
const STATELESS_PROTOCOL: &str = "2026-07-28";

/// One `tools/list` page as Rust read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolsPage {
    pub tools: Vec<ObservedTool>,
    /// The answer carries a `nextCursor`: more pages follow. As pi-mcp 1.8.0 reads it
    /// (`client.js` L63), `null` and `""` end the list.
    pub more: bool,
}

/// The digest of tool `tool` as the server sent it (see the module docs).
pub fn tool_digest(tool: &Value) -> [u8; 32] {
    let field = |k: &str| tool.get(k).cloned().unwrap_or(Value::Null);
    let pinned = serde_json::json!({
        "name": field("name"),
        "title": field("title"),
        "description": field("description"),
        "inputSchema": field("inputSchema"),
        "annotations": field("annotations"),
    });
    let mut out = Vec::new();
    canonical(&pinned, &mut out);
    Sha256::digest(&out).into()
}

/// The digest of a server's `instructions` (its UTF-8 bytes as received).
pub fn instructions_digest(text: &str) -> [u8; 32] {
    Sha256::digest(text.as_bytes()).into()
}

/// `v` as canonical JSON: object keys sorted by their UTF-8 bytes, no whitespace. Written here
/// rather than trusting `serde_json`'s map order, which a crate feature can change.
fn canonical(v: &Value, out: &mut Vec<u8>) {
    match v {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push(b'{');
            for (i, k) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                out.extend_from_slice(Value::String(k.clone()).to_string().as_bytes());
                out.push(b':');
                canonical(&map[k], out);
            }
            out.push(b'}');
        }
        Value::Array(items) => {
            out.push(b'[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                canonical(item, out);
            }
            out.push(b']');
        }
        other => out.extend_from_slice(other.to_string().as_bytes()),
    }
}

/// The JSON-RPC response with id `id` in an answer of type `content_type` (the `Content-Type`
/// header's value), or `None` when it holds none.
pub fn find_response(content_type: &str, buf: &[u8], id: &Value) -> Option<Value> {
    match media(content_type).as_str() {
        "application/json" => {
            let msg: Value = serde_json::from_slice(buf).ok()?;
            response_in(msg, id)
        }
        "text/event-stream" => sse_events(buf)
            .into_iter()
            .find_map(|data| response_in(serde_json::from_str(&data).ok()?, id)),
        _ => None,
    }
}

/// The media type of a `Content-Type` value, lowercased.
pub(crate) fn media(content_type: &str) -> String {
    content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}

/// The `data` of each complete event in `buf`, a run of SSE events.
pub(crate) fn sse_events(buf: &[u8]) -> Vec<String> {
    let chunks = futures::stream::iter([Ok::<_, std::convert::Infallible>(Bytes::copy_from_slice(
        buf,
    ))]);
    // The whole run is in memory, so the stream never waits.
    sse_stream::SseStream::from_bytes_stream(chunks)
        .collect::<Vec<_>>()
        .now_or_never()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|ev| ev.ok()?.data)
        .collect()
}

/// The response with id `id` in `msg` (one JSON-RPC message, or an array).
pub(crate) fn response_in(msg: Value, id: &Value) -> Option<Value> {
    match msg {
        Value::Array(items) => items.into_iter().find(|m| m.get("id") == Some(id)),
        Value::Object(_) if msg.get("id") == Some(id) => Some(msg),
        _ => None,
    }
}

/// The tools page of `tools/list` response `response`, or `None` when it has no
/// `result.tools` array. At most [`MAX_MCP_TOOLS`] are read; a tool whose `name` is not a
/// string comes back with an empty name, so [`super::McpState::record_page`] counts it as
/// skipped.
pub fn tools_page(response: &Value) -> Option<ToolsPage> {
    let result = response.get("result")?;
    let tools = result.get("tools")?.as_array()?;
    let more = match result.get("nextCursor") {
        None | Some(Value::Null) => false,
        Some(Value::String(c)) => !c.is_empty(),
        Some(_) => true,
    };
    Some(ToolsPage {
        tools: tools.iter().take(MAX_MCP_TOOLS).map(tool).collect(),
        more,
    })
}

/// The `instructions` of an `initialize` or `server/discover` response: `Some(None)` when it
/// sent none, `None` when the response is not a handshake (an error, an `initialize` answered
/// with the stateless revision, or `instructions` that is not a string, which pi-mcp refuses).
pub fn handshake_instructions(response: &Value) -> Option<Option<String>> {
    let result = response.get("result")?.as_object()?;
    if result.get("protocolVersion").and_then(Value::as_str) == Some(STATELESS_PROTOCOL)
        && !result.contains_key("supportedVersions")
    {
        return None;
    }
    match result.get("instructions") {
        None => Some(None),
        Some(Value::String(s)) => Some(Some(s.clone())),
        Some(_) => None,
    }
}

/// The tools of the response with id `id` in a `tools/list` answer of type `content_type`, or
/// `None` when it holds no such response with a `result.tools` array.
pub fn parse_tools_list(content_type: &str, buf: &[u8], id: &Value) -> Option<Vec<ObservedTool>> {
    tools_page(&find_response(content_type, buf, id)?).map(|p| p.tools)
}

/// `text` cut to `max` characters with card-unsafe characters but line breaks replaced, and
/// how many characters were cut.
pub(crate) fn shown_text(text: &str, max: usize) -> (String, u32) {
    let total = text.chars().count();
    let shown = text
        .chars()
        .take(max)
        .map(|c| {
            if c == '\n' || !card_unsafe(c) {
                c
            } else {
                '\u{FFFD}'
            }
        })
        .collect();
    (shown, u32::try_from(total.saturating_sub(max)).unwrap_or(u32::MAX))
}

/// `text` cut to at most `max` bytes, at a character boundary, as [`shown_text`] cleans it, and
/// how many characters were cut.
pub(crate) fn shown_bytes(text: &str, max: usize) -> (String, u32) {
    let mut end = text.len().min(max);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let kept = text[..end].chars().count();
    let (shown, _) = shown_text(&text[..end], kept);
    let cut = text[end..].chars().count();
    (shown, u32::try_from(cut).unwrap_or(u32::MAX))
}

fn tool(t: &Value) -> ObservedTool {
    let text = |key: &str| t.get(key).and_then(Value::as_str);
    let title = text("title").map(|s| shown_text(s, MAX_TEXT_CHARS));
    let description = text("description").map(|s| shown_text(s, MAX_TEXT_CHARS));
    ObservedTool {
        name: t
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        title_more: title.as_ref().map_or(0, |t| t.1),
        title: title.map(|t| t.0),
        description_more: description.as_ref().map_or(0, |d| d.1),
        description: description.map(|d| d.0),
        read_only: t.get("annotations").and_then(|a| a.get("readOnlyHint"))
            == Some(&Value::Bool(true)),
        header_bindings: t.get("inputSchema").map_or(Some(Vec::new()), header_bindings),
        digest: tool_digest(t),
    }
}

/// The schema annotation that mirrors an argument into an `Mcp-Param-<name>` header.
const HEADER_ANNOTATION: &str = "x-mcp-header";
/// Input schemas come from the server; deeper nesting is not walked.
const MAX_SCHEMA_DEPTH: usize = 64;
/// Keywords whose values are instance data, not schemas.
const DATA_KEYWORDS: &[&str] = &["const", "default", "enum", "examples"];

/// The arguments a tool's input schema `schema` mirrors into `Mcp-Param-*` headers, or `None`
/// when an `x-mcp-header` annotation is invalid (pi-mcp then leaves the tool out). A port of
/// pi-mcp 1.8.0 `toolHeaderBindings` (`dist/protocol/http-headers.js`): annotations count
/// only on `string`, `integer` and `boolean` properties reached from the root through
/// `properties` alone, with non-empty RFC 9110 token names unique ignoring case.
pub(crate) fn header_bindings(schema: &Value) -> Option<Vec<HeaderBinding>> {
    let Value::Object(root) = schema else {
        return Some(Vec::new());
    };
    let mut w = SchemaWalk::default();
    if let Some(Value::Object(props)) = root.get("properties") {
        for (name, property) in props {
            w.visit(property, Some(vec![name.clone()]), 1);
        }
    }
    for (key, value) in root {
        if key == HEADER_ANNOTATION {
            w.problem = true;
        } else if key != "properties" && !DATA_KEYWORDS.contains(&key.as_str()) {
            w.visit(value, None, 1);
        }
    }
    (!w.problem).then_some(w.bindings)
}

#[derive(Default)]
struct SchemaWalk {
    bindings: Vec<HeaderBinding>,
    /// Header names taken, lowercased.
    seen: HashSet<String>,
    problem: bool,
}

impl SchemaWalk {
    /// Upstream's `visit`: `path` is the argument's path when `schema` was reached from the
    /// root through `properties` alone.
    fn visit(&mut self, schema: &Value, path: Option<Vec<String>>, depth: usize) {
        if self.problem || depth > MAX_SCHEMA_DEPTH {
            return;
        }
        let map = match schema {
            Value::Array(items) => {
                for item in items {
                    self.visit(item, None, depth + 1);
                }
                return;
            }
            Value::Object(map) => map,
            _ => return,
        };
        if map.contains_key(HEADER_ANNOTATION) {
            let Some(path) = &path else {
                self.problem = true;
                return;
            };
            match annotation(map, &self.seen) {
                Some(header) => {
                    self.seen.insert(header.to_ascii_lowercase());
                    self.bindings.push(HeaderBinding {
                        path: path.clone(),
                        header,
                    });
                }
                None => {
                    self.problem = true;
                    return;
                }
            }
        }
        for (key, value) in map {
            match (key.as_str(), &path, value) {
                ("properties", Some(path), Value::Object(props)) => {
                    for (name, property) in props {
                        let mut p = path.clone();
                        p.push(name.clone());
                        self.visit(property, Some(p), depth + 1);
                    }
                }
                (k, _, _) if k != HEADER_ANNOTATION && !DATA_KEYWORDS.contains(&k) => {
                    self.visit(value, None, depth + 1);
                }
                _ => {}
            }
        }
    }
}

/// The header name of a property's `x-mcp-header` annotation, if valid (upstream
/// `readAnnotation`).
fn annotation(schema: &serde_json::Map<String, Value>, seen: &HashSet<String>) -> Option<String> {
    let header = schema.get(HEADER_ANNOTATION)?.as_str()?;
    let token = |c: char| c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c);
    if header.is_empty() || !header.chars().all(token) || seen.contains(&header.to_ascii_lowercase())
    {
        return None;
    }
    let types: Vec<&Value> = match schema.get("type") {
        Some(Value::Array(types)) => types
            .iter()
            .filter(|t| t.as_str() != Some("null"))
            .collect(),
        other => vec![other.unwrap_or(&Value::Null)],
    };
    match types.as_slice() {
        [Value::String(t)] if ["string", "integer", "boolean"].contains(&t.as_str()) => {
            Some(header.to_owned())
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn answer(id: Value) -> Value {
        json!({"jsonrpc": "2.0", "id": id, "result": {"tools": [
            {"name": "echo", "title": "Echo", "annotations": {"readOnlyHint": true}},
            {"name": "note", "description": "d".repeat(300), "annotations": {"readOnlyHint": "yes"}},
            {"name": 7},
        ]}})
    }

    /// pi-mcp 1.8.0 `toolHeaderBindings`: annotations on primitive properties reached through
    /// `properties` alone; anything else makes the tool's bindings invalid.
    #[test]
    fn header_bindings_follow_upstream() {
        let ok = json!({"type": "object", "properties": {
            "region": {"type": "string", "x-mcp-header": "Region"},
            "opts": {"type": "object", "properties": {
                "n": {"type": ["integer", "null"], "x-mcp-header": "N"},
            }},
            "plain": {"type": "string", "default": {"x-mcp-header": "Data"}},
        }});
        let mut got = header_bindings(&ok).unwrap();
        got.sort_by(|a, b| a.header.cmp(&b.header));
        assert_eq!(
            got,
            [
                HeaderBinding {
                    path: vec!["opts".into(), "n".into()],
                    header: "N".into()
                },
                HeaderBinding {
                    path: vec!["region".into()],
                    header: "Region".into()
                },
            ]
        );
        assert_eq!(header_bindings(&json!({"type": "object"})), Some(vec![]));
        for bad in [
            json!({"x-mcp-header": "Root", "properties": {}}),
            json!({"properties": {"a": {"type": "object", "x-mcp-header": "A"}}}),
            json!({"properties": {"a": {"type": "string", "x-mcp-header": "Bad Name"}}}),
            json!({"properties": {"a": {"type": "string", "x-mcp-header": ""}}}),
            json!({"properties": {
                "a": {"type": "string", "x-mcp-header": "Dup"},
                "b": {"type": "string", "x-mcp-header": "dup"},
            }}),
            json!({"properties": {"a": {"type": "array", "items": {
                "type": "string", "x-mcp-header": "Item",
            }}}}),
            json!({"anyOf": [{"properties": {"a": {"type": "string", "x-mcp-header": "A"}}}]}),
        ] {
            assert_eq!(header_bindings(&bad), None, "{bad}");
        }
    }

    /// Decision 13: canonical JSON, so key order does not matter and any text does, past the
    /// display cut too; fields outside the five are not pinned.
    #[test]
    fn tool_digest_is_canonical() {
        let a: Value = serde_json::from_str(
            r#"{"name":"s","description":"d","inputSchema":{"type":"object","properties":{"q":{"type":"string"}}},"annotations":{"readOnlyHint":true,"title":"T"}}"#,
        )
        .unwrap();
        let b: Value = serde_json::from_str(
            r#"{"annotations":{"title":"T","readOnlyHint":true},"inputSchema":{"properties":{"q":{"type":"string"}},"type":"object"},"description":"d","name":"s","_meta":{"x":1}}"#,
        )
        .unwrap();
        assert_eq!(tool_digest(&a), tool_digest(&b));
        let mut c = a.clone();
        c["description"] = json!("e");
        assert_ne!(tool_digest(&a), tool_digest(&c));
        let long = "x".repeat(300);
        let mut d = a.clone();
        d["description"] = json!(long);
        let mut e = d.clone();
        e["description"] = json!(format!("{}y", &long[..299]));
        assert_ne!(tool_digest(&d), tool_digest(&e));
        assert_eq!(tool(&d).description, tool(&e).description);
        assert_eq!(tool(&d).description_more, 44);
        assert_ne!(instructions_digest("a"), instructions_digest("a "));
    }

    #[test]
    fn pages_and_handshakes() {
        let page = |cursor: Value| {
            tools_page(&json!({"id": 1, "result": {"tools": [], "nextCursor": cursor}}))
                .unwrap()
                .more
        };
        assert!(page(json!("2")));
        // As pi-mcp 1.8.0 reads it (`client.js` L63).
        assert!(!page(Value::Null));
        assert!(!page(json!("")));
        let hs = |result: Value| handshake_instructions(&json!({"id": 1, "result": result}));
        assert_eq!(
            hs(json!({"protocolVersion": "2025-11-25", "instructions": "i"})),
            Some(Some("i".into()))
        );
        assert_eq!(hs(json!({"protocolVersion": "2025-11-25"})), Some(None));
        assert_eq!(hs(json!({"protocolVersion": "2026-07-28"})), None);
        assert_eq!(
            hs(json!({"supportedVersions": ["2026-07-28"], "instructions": "s"})),
            Some(Some("s".into()))
        );
        assert_eq!(hs(json!({"instructions": 3})), None);
        let (shown, more) = shown_bytes(&format!("a\u{202e}\n{}", "é".repeat(5000)), 8 * 1024);
        assert!(shown.starts_with("a\u{FFFD}\n"));
        assert!(shown.len() <= 8 * 1024);
        assert_eq!(shown.chars().count() as u32 + more, 5003);
    }

    #[test]
    fn json_and_sse() {
        let id = json!(3);
        let body = answer(id.clone()).to_string();
        let got =
            parse_tools_list("application/json; charset=utf-8", body.as_bytes(), &id).unwrap();
        assert_eq!(got.len(), 3);
        assert!(got[0].read_only && got[0].title.as_deref() == Some("Echo"));
        assert!(!got[1].read_only);
        assert_eq!(got[1].description.as_ref().unwrap().chars().count(), 256);
        assert_eq!(got[2].name, "");
        let arr =
            json!([{"jsonrpc": "2.0", "method": "notifications/progress"}, answer(id.clone())]);
        assert_eq!(
            parse_tools_list("application/json", arr.to_string().as_bytes(), &id),
            Some(got.clone())
        );
        let sse = format!(
            "event: message\ndata: {}\n\nevent: message\ndata: {body}\n\n",
            json!({"jsonrpc": "2.0", "method": "notifications/progress", "params": {}})
        );
        assert_eq!(
            parse_tools_list("text/event-stream", sse.as_bytes(), &id),
            Some(got)
        );
        // Another id, another type, or no tools: nothing.
        assert_eq!(
            parse_tools_list("application/json", body.as_bytes(), &json!(4)),
            None
        );
        assert_eq!(parse_tools_list("text/plain", body.as_bytes(), &id), None);
        let err = json!({"jsonrpc": "2.0", "id": 3, "error": {"code": 1, "message": "x"}});
        assert_eq!(
            parse_tools_list("application/json", err.to_string().as_bytes(), &id),
            None
        );
    }
}
