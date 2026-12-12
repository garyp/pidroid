//! The model APIs the mock answers, one per `apis` entry of the shipped provider table: each API's
//! request path, how its request body holds the conversation, the SSE stream it answers with and
//! the header that carries the key. The paths, header slots and stream shapes are the Task 1
//! spike record (`docs/superpowers/plans/2026-12-06-pidroid-v2-phase2g-providers-rulings.md`; the
//! Rust fixtures `core/pidroid-core/tests/fixtures/providers/<api>/{text,tool}.sse`). Ported from
//! the Kotlin `MockApi` (plan 2g Task 11, commit e8456f7).
//!
//! A row's base path varies (`/v1`, `/openai/v1`, `/api/coding/paas/v4`, none), so [`api_of`]
//! routes by the API's own path suffix. Mistral posts to `<base>/chat/completions` too, so
//! [`api_of`] cannot tell it from OpenAI completions; [`Api::MistralConversations`] answers in the
//! same shape and is kept for completeness.
//!
//! JSON is written by `serde_json` (compact; `/` not escaped, keys sorted). A tool call's input is
//! passed as JSON text and sent as written, so its key order is the caller's.
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fmt;
use std::sync::LazyLock;

use regex::Regex;

/// The only key the mock accepts.
pub const KEY: &str = "test-key";

/// The headers any API carries a key in.
const SLOTS: [&str; 3] = ["x-api-key", "authorization", "x-goog-api-key"];
const TEXT_TYPES: [&str; 2] = ["text", "input_text"];
const DONE: &str = "data: [DONE]\n\n";
static NONEMPTY_CONTENT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#""content":"[^"]"#).unwrap());
static NONEMPTY_TEXT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""text":"[^"]"#).unwrap());

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Api {
    AnthropicMessages,
    OpenAiCompletions,
    OpenAiResponses,
    GoogleGenerativeAi,
    MistralConversations,
}

impl Api {
    pub const ALL: [Api; 5] = [
        Api::AnthropicMessages,
        Api::OpenAiCompletions,
        Api::OpenAiResponses,
        Api::GoogleGenerativeAi,
        Api::MistralConversations,
    ];

    /// The key [`auth`] expects behind this API's header slot: (header, prefix).
    fn slot(self) -> (&'static str, &'static str) {
        match self {
            Api::AnthropicMessages => ("x-api-key", ""),
            Api::GoogleGenerativeAi => ("x-goog-api-key", ""),
            _ => ("authorization", "Bearer "),
        }
    }

    /// The body field that holds the conversation.
    fn key(self) -> &'static str {
        match self {
            Api::AnthropicMessages | Api::OpenAiCompletions | Api::MistralConversations => {
                "messages"
            }
            Api::OpenAiResponses => "input",
            Api::GoogleGenerativeAi => "contents",
        }
    }
}

/// Whether a request's own API's key header held [`KEY`] (the plain answer's `(auth <…>)`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Auth {
    Ok,
    None,
    Wrong,
}

impl fmt::Display for Auth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Auth::Ok => "ok",
            Auth::None => "none",
            Auth::Wrong => "wrong",
        })
    }
}

/// A tool's result in a request: the call it answers, its text, whether it is an error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolResult {
    pub call_id: String,
    pub text: String,
    pub is_error: bool,
}

/// The API a request to `path` (no query) speaks, by the API's own path suffix (a row's base path
/// comes before it), or None: only POST is a model call.
pub fn api_of(method: &str, path: &str) -> Option<Api> {
    if method != "POST" {
        return None;
    }
    if path.ends_with("/messages") {
        Some(Api::AnthropicMessages)
    } else if path.ends_with("/chat/completions") {
        Some(Api::OpenAiCompletions)
    } else if path.ends_with("/responses") {
        Some(Api::OpenAiResponses)
    } else if path.ends_with(":streamGenerateContent") {
        Some(Api::GoogleGenerativeAi)
    } else {
        None
    }
}

/// `ok` when this API's own header holds [`KEY`] (with its prefix), `none` when the request carries
/// no credential header at all, else `wrong`: a wrong key, a wrong prefix, or the key in another
/// API's header. `headers` has lowercase names.
pub fn auth(api: Api, headers: &HashMap<String, String>) -> Auth {
    let (name, prefix) = api.slot();
    if let Some(own) = headers.get(name) {
        return if *own == format!("{prefix}{KEY}") {
            Auth::Ok
        } else {
            Auth::Wrong
        };
    }
    if SLOTS.iter().any(|s| headers.contains_key(*s)) {
        Auth::Wrong
    } else {
        Auth::None
    }
}

/// A field as text, as org.json's `optString` read it: a string as is, another value as its JSON,
/// missing or null as empty.
pub(crate) fn opt_str(v: &Value, key: &str) -> String {
    match v.get(key) {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
    }
}

fn parse(body: &str) -> Option<Value> {
    serde_json::from_str::<Value>(body)
        .ok()
        .filter(Value::is_object)
}

fn messages(api: Api, body: &str) -> Option<Vec<Value>> {
    parse(body)?.get(api.key())?.as_array().cloned()
}

/// The index of `a`'s last message before any trailing `system` ones (pi-ai 1.8.0 ends a request
/// to a mid-conversation-effort model with an effort marker
/// `{"role":"system","content":[],"output_config":{...}}`), or None.
fn last_index(a: &[Value]) -> Option<usize> {
    a.iter()
        .rposition(|m| m.get("role").and_then(Value::as_str) != Some("system"))
}

fn last_message(api: Api, body: &str) -> Option<Value> {
    let a = messages(api, body)?;
    let m = a.get(last_index(&a)?)?;
    m.is_object().then(|| m.clone())
}

/// The text of a message's `content`: a string, or its text blocks joined with newlines.
fn text_of(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a
            .iter()
            .filter(|b| b.is_object() && TEXT_TYPES.contains(&opt_str(b, "type").as_str()))
            .map(|b| opt_str(b, "text"))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

fn parts(m: &Value) -> &[Value] {
    m.get("parts")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn google_text(m: &Value) -> String {
    parts(m)
        .iter()
        .filter(|p| p.get("text").is_some())
        .map(|p| opt_str(p, "text"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn has_part(m: &Value, name: &str) -> bool {
    parts(m).iter().any(|p| p.get(name).is_some())
}

/// The text of the request's last message, when it is a user message and not a tool result, else
/// None (also for a body that is not JSON). `system` messages after it (effort markers) are skipped.
pub fn last_user_text(api: Api, body: &str) -> Option<String> {
    let m = last_message(api, body)?;
    if opt_str(&m, "role") != "user" {
        return None;
    }
    match api {
        Api::GoogleGenerativeAi => (!has_part(&m, "functionResponse")).then(|| google_text(&m)),
        Api::AnthropicMessages => {
            let c = m.get("content");
            let tool_result = c.and_then(Value::as_array).is_some_and(|a| {
                a.iter()
                    .any(|b| b.get("type").and_then(Value::as_str) == Some("tool_result"))
            });
            (!tool_result).then(|| text_of(c))
        }
        _ => Some(text_of(m.get("content"))),
    }
}

/// The tool result the request's last message carries, or None.
pub fn last_tool_result(api: Api, body: &str) -> Option<ToolResult> {
    let a = messages(api, body)?;
    let i = last_index(&a)?;
    let m = a.get(i).filter(|m| m.is_object())?;
    match api {
        Api::AnthropicMessages => m
            .get("content")?
            .as_array()?
            .iter()
            .find(|b| b.get("type").and_then(Value::as_str) == Some("tool_result"))
            .map(|b| ToolResult {
                call_id: opt_str(b, "tool_use_id"),
                text: text_of(b.get("content")),
                is_error: b.get("is_error").and_then(Value::as_bool).unwrap_or(false),
            }),
        Api::OpenAiCompletions | Api::MistralConversations => {
            (opt_str(m, "role") == "tool").then(|| ToolResult {
                call_id: opt_str(m, "tool_call_id"),
                text: text_of(m.get("content")),
                is_error: false,
            })
        }
        Api::OpenAiResponses => {
            (opt_str(m, "type") == "function_call_output").then(|| ToolResult {
                call_id: opt_str(m, "call_id"),
                text: opt_str(m, "output"),
                is_error: false,
            })
        }
        Api::GoogleGenerativeAi => {
            let r = parts(m)
                .iter()
                .find_map(|p| p.get("functionResponse").filter(|r| r.is_object()))?;
            let response = r.get("response").filter(|r| r.is_object());
            let failed = response.is_some_and(|r| r.get("error").is_some());
            // A functionResponse may carry no id: then the call is the previous turn's.
            let mut id = opt_str(r, "id");
            if id.is_empty() {
                id = i
                    .checked_sub(1)
                    .and_then(|j| a.get(j))
                    .and_then(|prev| {
                        parts(prev)
                            .iter()
                            .find_map(|p| p.get("functionCall").filter(|c| c.is_object()))
                    })
                    .map(|c| opt_str(c, "id"))
                    .unwrap_or_default();
            }
            Some(ToolResult {
                call_id: id,
                text: response
                    .map(|r| opt_str(r, if failed { "error" } else { "output" }))
                    .unwrap_or_default(),
                is_error: failed,
            })
        }
    }
}

/// A `data:<type>;base64,<data>` URL as (type, data).
fn data_url(url: &str) -> Option<(String, String)> {
    let (head, data) = url.split_once(";base64,")?;
    Some((head.strip_prefix("data:")?.to_string(), data.to_string()))
}

/// The images of the request's last message as (media type, base64), in block order.
pub fn images(api: Api, body: &str) -> Vec<(String, String)> {
    let Some(m) = last_message(api, body) else {
        return Vec::new();
    };
    let blocks = m
        .get(if api == Api::GoogleGenerativeAi {
            "parts"
        } else {
            "content"
        })
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut out = Vec::new();
    for b in blocks.iter().filter(|b| b.is_object()) {
        let found = match opt_str(b, "type").as_str() {
            "image" => b
                .get("source")
                .filter(|s| s.is_object())
                .map(|s| (opt_str(s, "media_type"), opt_str(s, "data"))),
            "image_url" => match b.get("image_url") {
                Some(u @ Value::Object(_)) => data_url(&opt_str(u, "url")),
                Some(Value::String(u)) => data_url(u),
                _ => None,
            },
            "input_image" => data_url(&opt_str(b, "image_url")),
            _ => None,
        };
        out.extend(found);
        if let Some(d) = b.get("inlineData").filter(|d| d.is_object()) {
            out.push((opt_str(d, "mimeType"), opt_str(d, "data")));
        }
    }
    out
}

/// The request without its last message (and with the effort markers after it): the system prompt
/// and the earlier messages, as JSON text, for the probe journey. `serde_json` writes `/` as is, so
/// a needle may hold a path (J31); the Kotlin mock's org.json wrote `\/`, which it read back.
pub fn before_last(api: Api, body: &str) -> String {
    let Some(mut request) = parse(body) else {
        return String::new();
    };
    if let Some(a) = request.get_mut(api.key()).and_then(Value::as_array_mut) {
        if let Some(i) = last_index(a) {
            a.remove(i);
        }
    }
    request.to_string()
}

/// Whether the SSE `event` (one `\n\n`-ended block of a stream) carries answer text.
pub fn has_text_delta(api: Api, event: &str) -> bool {
    match api {
        Api::AnthropicMessages => event.contains("\"text_delta\""),
        Api::OpenAiCompletions | Api::MistralConversations => NONEMPTY_CONTENT.is_match(event),
        Api::OpenAiResponses => event.contains("event: response.output_text.delta"),
        Api::GoogleGenerativeAi => NONEMPTY_TEXT.is_match(event),
    }
}

fn data(o: &Value) -> String {
    format!("data: {o}\n\n")
}

fn sse(kind: &str, o: &Value) -> String {
    format!("event: {kind}\ndata: {o}\n\n")
}

fn responses_event(kind: &str, mut o: Value) -> String {
    o["type"] = json!(kind);
    sse(kind, &o)
}

fn anthropic_start(model: &str) -> String {
    sse(
        "message_start",
        &json!({"type": "message_start", "message": {
            "id": "msg_j", "type": "message", "role": "assistant", "model": model,
            "content": [], "stop_reason": null, "stop_sequence": null,
            "usage": {"input_tokens": 10, "output_tokens": 0}}}),
    )
}

fn anthropic_end(stop: &str) -> String {
    sse(
        "message_delta",
        &json!({"type": "message_delta", "delta": {"stop_reason": stop, "stop_sequence": null},
            "usage": {"output_tokens": 12}}),
    ) + &sse("message_stop", &json!({"type": "message_stop"}))
}

/// A chat completion chunk (OpenAI completions, Mistral).
fn chunk(model: &str, delta: Value, finish: Option<&str>, usage: bool) -> String {
    let mut o = json!({"id": "chatcmpl-mock", "object": "chat.completion.chunk", "created": 1795608000,
        "model": model, "choices": [{"index": 0, "delta": delta, "finish_reason": finish}]});
    if usage {
        o["usage"] = json!({"prompt_tokens": 10, "completion_tokens": 12, "total_tokens": 22});
    }
    data(&o)
}

fn response_obj(model: &str, status: &str, output: Value, usage: bool) -> Value {
    let mut o = json!({"id": "resp_mock", "object": "response", "created_at": 1795608000,
        "status": status, "model": model, "output": output});
    if usage {
        o["usage"] = json!({"input_tokens": 10, "output_tokens": 12, "total_tokens": 22,
            "input_tokens_details": {"cached_tokens": 0},
            "output_tokens_details": {"reasoning_tokens": 0}});
    }
    o
}

fn google_chunk(model: &str, part: Value, finish: &str) -> Value {
    json!({
        "candidates": [{"content": {"parts": [part], "role": "model"}, "finishReason": finish, "index": 0}],
        "usageMetadata": {"promptTokenCount": 10, "candidatesTokenCount": 12, "totalTokenCount": 22},
        "modelVersion": model, "responseId": "resp_mock",
    })
}

/// One answer of `text`, as `api`'s SSE stream.
pub fn text_sse(api: Api, text: &str, model: &str) -> String {
    match api {
        Api::AnthropicMessages => {
            anthropic_start(model)
                + &sse(
                    "content_block_start",
                    &json!({"type": "content_block_start", "index": 0,
                        "content_block": {"type": "text", "text": ""}}),
                )
                + &sse(
                    "content_block_delta",
                    &json!({"type": "content_block_delta", "index": 0,
                        "delta": {"type": "text_delta", "text": text}}),
                )
                + &sse(
                    "content_block_stop",
                    &json!({"type": "content_block_stop", "index": 0}),
                )
                + &anthropic_end("end_turn")
        }
        Api::OpenAiCompletions | Api::MistralConversations => {
            chunk(
                model,
                json!({"role": "assistant", "content": ""}),
                None,
                false,
            ) + &chunk(model, json!({"content": text}), None, false)
                + &chunk(model, json!({}), Some("stop"), true)
                + DONE
        }
        Api::OpenAiResponses => {
            let msg = |status: &str, content: Value| json!({"type": "message", "id": "msg_mock", "status": status, "role": "assistant", "content": content});
            let part = json!({"type": "output_text", "text": text, "annotations": []});
            responses_event(
                "response.created",
                json!({"response": response_obj(model, "in_progress", json!([]), false)}),
            ) + &responses_event(
                "response.output_item.added",
                json!({"output_index": 0, "item": msg("in_progress", json!([]))}),
            ) + &responses_event(
                "response.content_part.added",
                json!({"item_id": "msg_mock", "output_index": 0, "content_index": 0,
                        "part": {"type": "output_text", "text": "", "annotations": []}}),
            ) + &responses_event(
                "response.output_text.delta",
                json!({"item_id": "msg_mock", "output_index": 0, "content_index": 0, "delta": text}),
            ) + &responses_event(
                "response.output_text.done",
                json!({"item_id": "msg_mock", "output_index": 0, "content_index": 0, "text": text}),
            ) + &responses_event(
                "response.output_item.done",
                json!({"output_index": 0, "item": msg("completed", json!([part.clone()]))}),
            ) + &responses_event(
                "response.completed",
                json!({"response": response_obj(model, "completed", json!([msg("completed", json!([part]))]), true)}),
            )
        }
        Api::GoogleGenerativeAi => data(&google_chunk(model, json!({"text": text}), "STOP")),
    }
}

/// A token no JSON text holds, swapped for a tool call's raw input in Google's stream.
const RAW_ARGS: &str = "\u{1}pidroid-mock-raw-args\u{1}";

/// One answer that calls `tool` with `input` (a JSON object's text, sent as written) as call `id`,
/// as `api`'s SSE stream.
pub fn tool_call_sse(api: Api, id: &str, tool: &str, input: &str, model: &str) -> String {
    match api {
        Api::AnthropicMessages => {
            anthropic_start(model)
                + &sse(
                    "content_block_start",
                    &json!({"type": "content_block_start", "index": 0,
                        "content_block": {"type": "tool_use", "id": id, "name": tool, "input": {}}}),
                )
                + &sse(
                    "content_block_delta",
                    &json!({"type": "content_block_delta", "index": 0,
                        "delta": {"type": "input_json_delta", "partial_json": input}}),
                )
                + &sse(
                    "content_block_stop",
                    &json!({"type": "content_block_stop", "index": 0}),
                )
                + &anthropic_end("tool_use")
        }
        Api::OpenAiCompletions | Api::MistralConversations => {
            chunk(
                model,
                json!({"role": "assistant", "content": null, "tool_calls": [
                    {"index": 0, "id": id, "type": "function", "function": {"name": tool, "arguments": ""}}]}),
                None,
                false,
            ) + &chunk(
                model,
                json!({"tool_calls": [{"index": 0, "function": {"arguments": input}}]}),
                None,
                false,
            ) + &chunk(model, json!({}), Some("tool_calls"), true)
                + DONE
        }
        Api::OpenAiResponses => {
            let item = |status: &str, arguments: &str| {
                json!({"type": "function_call", "id": "fc_mock", "call_id": id, "name": tool,
                    "arguments": arguments, "status": status})
            };
            responses_event(
                "response.created",
                json!({"response": response_obj(model, "in_progress", json!([]), false)}),
            ) + &responses_event(
                "response.output_item.added",
                json!({"output_index": 0, "item": item("in_progress", "")}),
            ) + &responses_event(
                "response.function_call_arguments.delta",
                json!({"item_id": "fc_mock", "output_index": 0, "delta": input}),
            ) + &responses_event(
                "response.function_call_arguments.done",
                json!({"item_id": "fc_mock", "output_index": 0, "arguments": input}),
            ) + &responses_event(
                "response.output_item.done",
                json!({"output_index": 0, "item": item("completed", input)}),
            ) + &responses_event(
                "response.completed",
                json!({"response": response_obj(model, "completed", json!([item("completed", input)]), true)}),
            )
        }
        Api::GoogleGenerativeAi => {
            let o = google_chunk(
                model,
                json!({"functionCall": {"id": id, "name": tool, "args": RAW_ARGS}}),
                "STOP",
            );
            data(&o).replace(&json!(RAW_ARGS).to_string(), input)
        }
    }
}

/// One event of a perf stream ([`perf_sse`]): its SSE text, and the perf chunk index it carries.
pub type PerfEvent = (String, Option<usize>);

/// A paced perf reply (`pidroid-perf:`, Phase 4 Task 11) as `api`'s SSE events: `count` text
/// deltas, chunk `i` carrying `[<tag>.<i>] ` for `i` from `first`, one event each; then, when `calls` is
/// not empty, those tool calls `(id, tool, input)` and a `tool_use` stop. Anthropic messages and
/// OpenAI completions only (the desktop tests' API and the debug APK's); any other API gets one
/// text event of the whole reply.
pub fn perf_sse(
    api: Api,
    tag: &str,
    first: usize,
    count: usize,
    calls: &[(String, String, String)],
    model: &str,
) -> Vec<PerfEvent> {
    let text = |i: usize| format!("[{tag}.{i}] ");
    let mut out: Vec<PerfEvent> = Vec::new();
    match api {
        Api::AnthropicMessages => {
            out.push((anthropic_start(model), None));
            out.push((
                sse(
                    "content_block_start",
                    &json!({"type": "content_block_start", "index": 0,
                        "content_block": {"type": "text", "text": ""}}),
                ),
                None,
            ));
            for i in first..first + count {
                out.push((
                    sse(
                        "content_block_delta",
                        &json!({"type": "content_block_delta", "index": 0,
                            "delta": {"type": "text_delta", "text": text(i)}}),
                    ),
                    Some(i),
                ));
            }
            out.push((
                sse(
                    "content_block_stop",
                    &json!({"type": "content_block_stop", "index": 0}),
                ),
                None,
            ));
            for (k, (id, tool, input)) in calls.iter().enumerate() {
                let index = k + 1;
                let ev = sse(
                    "content_block_start",
                    &json!({"type": "content_block_start", "index": index,
                        "content_block": {"type": "tool_use", "id": id, "name": tool, "input": {}}}),
                ) + &sse(
                    "content_block_delta",
                    &json!({"type": "content_block_delta", "index": index,
                        "delta": {"type": "input_json_delta", "partial_json": input}}),
                ) + &sse(
                    "content_block_stop",
                    &json!({"type": "content_block_stop", "index": index}),
                );
                out.push((ev, None));
            }
            let stop = if calls.is_empty() {
                "end_turn"
            } else {
                "tool_use"
            };
            out.push((anthropic_end(stop), None));
        }
        Api::OpenAiCompletions | Api::MistralConversations => {
            out.push((
                chunk(
                    model,
                    json!({"role": "assistant", "content": ""}),
                    None,
                    false,
                ),
                None,
            ));
            for i in first..first + count {
                out.push((
                    chunk(model, json!({"content": text(i)}), None, false),
                    Some(i),
                ));
            }
            for (k, (id, tool, input)) in calls.iter().enumerate() {
                out.push((
                    chunk(
                        model,
                        json!({"tool_calls": [{"index": k, "id": id, "type": "function",
                            "function": {"name": tool, "arguments": input}}]}),
                        None,
                        false,
                    ),
                    None,
                ));
            }
            let finish = if calls.is_empty() {
                "stop"
            } else {
                "tool_calls"
            };
            out.push((chunk(model, json!({}), Some(finish), true) + DONE, None));
        }
        _ => {
            let all: String = (first..first + count).map(text).collect();
            out.push((text_sse(api, &all, model), None));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// OpenCode's rows put a gateway prefix before each API's own path (`/inference/go/...`);
    /// [`api_of`] routes them by the suffix alone, so the in-app mock answers J46's paths.
    #[test]
    fn api_of_prefixed_paths() {
        for (path, api) in [
            ("/inference/anthropic/v1/messages", Api::AnthropicMessages),
            (
                "/inference/go/anthropic/v1/messages",
                Api::AnthropicMessages,
            ),
            (
                "/inference/openai/v1/chat/completions",
                Api::OpenAiCompletions,
            ),
            ("/inference/go/openai/v1/responses", Api::OpenAiResponses),
            (
                "/inference/google/v1beta/models/m:streamGenerateContent",
                Api::GoogleGenerativeAi,
            ),
        ] {
            assert_eq!(api_of("POST", path), Some(api), "{path}");
        }
    }
}
