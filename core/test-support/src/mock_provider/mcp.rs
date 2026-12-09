//! `/mcp` and `/mcp-down` of the mock (journeys J32–J33; the debug core rewrites `http://mcp.test`
//! to the mock), ported from the Kotlin `MockServer.serveMcp`. Not [`crate::McpTestServer`]: that
//! one has its own port, one live session and other tool names (`note` → `noted <text>`), while
//! J32 expects this server's `echo` / `add_note` (`Noted: <text>`) and `pidroid-mock-mcp`.
//!
//! One request is answered as `McpTestServer` answers it with `require_bearer` ([`MCP_TOKEN`]),
//! `session` and `list_as_sse`: 401 without the token; POST `initialize` as JSON with a new
//! `Mcp-Session-Id: j-<n>`; later requests need a live session id (404 otherwise); a notification
//! 202; `tools/list` as one SSE `message` event; `tools/call` as JSON (`echo` returns its `text`,
//! `add_note` `Noted: <text>`). GET is 405 (no server-to-client stream), DELETE ends the session
//! (200). `/mcp-down` is 503 always.
use super::{api::opt_str, reply, Resp, State};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::Ordering;

/// The bearer token `/mcp` requires (journey J32).
pub const MCP_TOKEN: &str = "j32-token";

/// The `tools` of `/mcp`'s `tools/list`: `echo` (read-only) and `add_note` (no hints).
fn tools() -> Value {
    let schema =
        json!({"type": "object", "properties": {"text": {"type": "string"}}, "required": ["text"]});
    json!([
        {"name": "echo", "description": "Returns its text unchanged.", "inputSchema": schema,
            "annotations": {"readOnlyHint": true}},
        {"name": "add_note", "description": "Adds a note to the notebook.", "inputSchema": schema},
    ])
}

fn result(id: &Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn error(id: &Value, code: i64, text: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": text}})
}

fn json_reply(msg: &Value, extra: &[(&'static str, String)]) -> Resp {
    reply(200, Some("application/json"), extra, msg.to_string())
}

fn empty(status: u16) -> Resp {
    reply(status, None, &[], String::new())
}

pub(super) fn serve(
    state: &State,
    method: &str,
    path: &str,
    headers: &HashMap<String, String>,
    body: &str,
) -> Resp {
    if path == "/mcp-down" {
        return empty(503);
    }
    if headers.get("authorization").map(String::as_str) != Some(&format!("Bearer {MCP_TOKEN}")) {
        return empty(401);
    }
    answer(state, method, headers, body)
}

/// One authorized request to an MCP endpoint of the mock: `/mcp`'s, and `/mcp-oauth`'s once its
/// access token passed ([`super::mcp_oauth`]). The sessions are shared.
pub(super) fn answer(
    state: &State,
    method: &str,
    headers: &HashMap<String, String>,
    body: &str,
) -> Resp {
    let session = headers.get("mcp-session-id");
    let session_ok = session.is_some_and(|s| state.mcp_sessions.lock().unwrap().contains(s));
    match method {
        "POST" => {}
        "DELETE" => {
            if !session_ok {
                return empty(404);
            }
            state.mcp_sessions.lock().unwrap().remove(session.unwrap());
            return empty(200);
        }
        _ => return empty(405),
    }
    if !headers
        .get("content-type")
        .is_some_and(|t| t.starts_with("application/json"))
    {
        return empty(415);
    }
    let Some(msg) = serde_json::from_str::<Value>(body)
        .ok()
        .filter(Value::is_object)
    else {
        return json_reply(&error(&Value::Null, -32700, "parse error"), &[]);
    };
    let rpc = opt_str(&msg, "method");
    let Some(id) = msg.get("id") else {
        // A notification (or a response): accepted.
        if !session_ok && rpc != "notifications/initialized" {
            return empty(404);
        }
        return empty(202);
    };
    if rpc == "initialize" {
        let sid = format!(
            "j-{}",
            state.mcp_sessions_issued.fetch_add(1, Ordering::SeqCst) + 1
        );
        state.mcp_sessions.lock().unwrap().insert(sid.clone());
        log::info!("mcp: initialize, session {sid}");
        let init = json!({
            "protocolVersion": "2025-11-25",
            "capabilities": {"tools": {"listChanged": false}},
            "serverInfo": {"name": "pidroid-mock-mcp", "version": "1.0.0"},
        });
        return json_reply(&result(id, init), &[("mcp-session-id", sid)]);
    }
    if !session_ok {
        return empty(404);
    }
    match rpc.as_str() {
        "ping" => json_reply(&result(id, json!({})), &[]),
        "tools/list" => reply(
            200,
            Some("text/event-stream"),
            &[],
            format!(
                "event: message\ndata: {}\n\n",
                result(id, json!({"tools": tools()}))
            ),
        ),
        "tools/call" => {
            let params = msg.get("params").filter(|p| p.is_object());
            let name = params.map(|p| opt_str(p, "name")).unwrap_or_default();
            let text = params
                .and_then(|p| p.get("arguments"))
                .filter(|a| a.is_object())
                .map(|a| opt_str(a, "text"))
                .unwrap_or_default();
            state.mcp_calls.fetch_add(1, Ordering::SeqCst);
            log::info!("mcp: tools/call {name}");
            let content = |t: String| json!({"content": [{"type": "text", "text": t}]});
            let out = match name.as_str() {
                "echo" => result(id, content(text)),
                "add_note" => result(id, content(format!("Noted: {text}"))),
                _ => error(id, -32602, &format!("unknown tool: {name}")),
            };
            json_reply(&out, &[])
        }
        _ => json_reply(&error(id, -32601, &format!("method not found: {rpc}")), &[]),
    }
}
