//! Reads a server's own `tools/list` answer as egress streamed it to JS (plan 2e decision 2,
//! Review Focus 2): the tools and their `readOnlyHint`s, which become the broker's read-only
//! defaults. JS cannot add to them: Rust reads the bytes the server sent.
//!
//! The answer is one JSON-RPC response, sent as `application/json` (one object, or an array of
//! objects) or as `text/event-stream` (Streamable HTTP, MCP 2025-11-25 `basic/transports.mdx`:
//! each event's `data` one JSON-RPC message). Only the response whose `id` is the request's
//! counts.

use bytes::Bytes;
use futures::{FutureExt, StreamExt};
use serde_json::Value;

use std::collections::HashSet;

use super::{HeaderBinding, ObservedTool, MAX_MCP_TOOLS};

/// Most bytes of one `tools/list` answer egress keeps to read; past it the page is not
/// observed, so its tools ask (plan 2e "Caps and values").
pub const MAX_OBSERVED_BYTES: usize = 4 * 1024 * 1024;
/// Longest `title` or `description` kept, in characters.
const MAX_TEXT_CHARS: usize = 256;

/// The tools of the response with id `id` in a `tools/list` answer of type `content_type`
/// (the `Content-Type` header's value), or `None` when it holds no such response with a
/// `result.tools` array. At most [`MAX_MCP_TOOLS`] are read; a tool whose `name` is not a
/// string comes back with an empty name, so [`super::McpState::record_page`] counts it as
/// skipped.
pub fn parse_tools_list(content_type: &str, buf: &[u8], id: &Value) -> Option<Vec<ObservedTool>> {
    let media = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    match media.as_str() {
        "application/json" => {
            let msg: Value = serde_json::from_slice(buf).ok()?;
            tools_of(&msg, id)
        }
        "text/event-stream" => {
            let chunks = futures::stream::iter([Ok::<_, std::convert::Infallible>(
                Bytes::copy_from_slice(buf),
            )]);
            // The whole answer is in memory, so the stream never waits.
            let events = sse_stream::SseStream::from_bytes_stream(chunks)
                .collect::<Vec<_>>()
                .now_or_never()?;
            events.into_iter().find_map(|ev| {
                let data = ev.ok()?.data?;
                let msg: Value = serde_json::from_str(&data).ok()?;
                tools_of(&msg, id)
            })
        }
        _ => None,
    }
}

/// The tools of the response with id `id` in `msg` (one JSON-RPC message, or an array).
fn tools_of(msg: &Value, id: &Value) -> Option<Vec<ObservedTool>> {
    let response = match msg {
        Value::Array(items) => items.iter().find(|m| m.get("id") == Some(id))?,
        Value::Object(_) if msg.get("id") == Some(id) => msg,
        _ => return None,
    };
    let tools = response.get("result")?.get("tools")?.as_array()?;
    Some(tools.iter().take(MAX_MCP_TOOLS).map(tool).collect())
}

fn tool(t: &Value) -> ObservedTool {
    let text = |key: &str| {
        t.get(key)
            .and_then(Value::as_str)
            .map(|s| s.chars().take(MAX_TEXT_CHARS).collect())
    };
    ObservedTool {
        name: t
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        title: text("title"),
        description: text("description"),
        read_only: t.get("annotations").and_then(|a| a.get("readOnlyHint"))
            == Some(&Value::Bool(true)),
        header_bindings: t.get("inputSchema").map_or(Some(Vec::new()), header_bindings),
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
