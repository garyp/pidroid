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

use super::{ObservedTool, MAX_MCP_TOOLS};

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
