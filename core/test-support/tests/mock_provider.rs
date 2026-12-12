//! The debug mock model server (`test_support::mock_provider`, spec C25): its per-API pieces (a
//! one-to-one port of the Kotlin `MockApiTest`), and the server over real HTTP.
use base64::Engine as _;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;
use test_support::mock_provider::{
    api_of, auth, before_last, has_text_delta, images, last_tool_result, last_user_text, text_sse,
    tool_call_sse, Api, Auth, MockProvider, OAuthArm, ToolResult, MOCK_ISSUED_CLIENT_ID, MOCK_PORT,
    MOCK_TEST_CLIENT_ID,
};

// --- The per-API pieces (MockApiTest.kt) ---

/// Each shipped base path (builtin-models.json) with the API's own suffix.
#[test]
fn routes_each_api() {
    let bases = [
        "",
        "/v1",
        "/anthropic",
        "/api",
        "/inference",
        "/openai/v1",
        "/api/v1",
        "/coding/v1",
    ];
    for base in bases {
        assert_eq!(
            api_of("POST", &format!("{base}/v1/messages")),
            Some(Api::AnthropicMessages)
        );
        assert_eq!(
            api_of("POST", &format!("{base}/chat/completions")),
            Some(Api::OpenAiCompletions)
        );
        assert_eq!(
            api_of("POST", &format!("{base}/responses")),
            Some(Api::OpenAiResponses)
        );
    }
    assert_eq!(
        api_of("POST", "/api/coding/paas/v4/chat/completions"),
        Some(Api::OpenAiCompletions)
    );
    assert_eq!(
        api_of("POST", "/compatible-mode/v1/chat/completions"),
        Some(Api::OpenAiCompletions)
    );
    assert_eq!(
        api_of("POST", "/v1beta/models/gemini-x:streamGenerateContent"),
        Some(Api::GoogleGenerativeAi)
    );
    // Mistral's path is OpenAI completions' (`/v1/chat/completions`): the two answer alike.
    assert_eq!(
        api_of("POST", "/v1/chat/completions"),
        Some(Api::OpenAiCompletions)
    );
    assert_eq!(api_of("GET", "/v1/messages"), None);
    assert_eq!(api_of("POST", "/v1/models"), None);
    assert_eq!(api_of("POST", "/mcp"), None);
    assert_eq!(api_of("POST", "/page/article.html"), None);
}

const ANTHROPIC_BODY: &str = r#"{"model":"m","system":"s","messages":[
    {"role":"user","content":"first"},{"role":"assistant","content":[{"type":"text","text":"a"}]},
    {"role":"user","content":[{"type":"text","text":"line one"},{"type":"text","text":"line two"}]},
    {"role":"system","content":[],"output_config":{"effort":"low"}}]}"#;
const COMPLETIONS_BODY: &str = r#"{"model":"m","messages":[{"role":"system","content":"s"},
    {"role":"user","content":"old"},{"role":"assistant","content":"a"},
    {"role":"user","content":[{"type":"text","text":"hello there"}]}]}"#;
const MISTRAL_BODY: &str = r#"{"model":"m","messages":[{"role":"system","content":"s"},
    {"role":"user","content":"mistral text"}]}"#;
const RESPONSES_BODY: &str = r#"{"model":"m","instructions":"s","input":[
    {"role":"user","content":[{"type":"input_text","text":"old"}]},
    {"type":"message","role":"assistant","content":[{"type":"output_text","text":"a"}]},
    {"role":"user","content":[{"type":"input_text","text":"responses text"}]}]}"#;
const GOOGLE_BODY: &str = r#"{"systemInstruction":{"parts":[{"text":"s"}]},"contents":[
    {"role":"user","parts":[{"text":"old"}]},{"role":"model","parts":[{"text":"a"}]},
    {"role":"user","parts":[{"text":"google text"}]}]}"#;

#[test]
fn parses_each_request_format() {
    let s = |v: &str| Some(v.to_string());
    assert_eq!(
        last_user_text(Api::AnthropicMessages, ANTHROPIC_BODY),
        s("line one\nline two")
    );
    assert_eq!(
        last_user_text(Api::OpenAiCompletions, COMPLETIONS_BODY),
        s("hello there")
    );
    assert_eq!(
        last_user_text(Api::MistralConversations, MISTRAL_BODY),
        s("mistral text")
    );
    assert_eq!(
        last_user_text(Api::OpenAiResponses, RESPONSES_BODY),
        s("responses text")
    );
    assert_eq!(
        last_user_text(Api::GoogleGenerativeAi, GOOGLE_BODY),
        s("google text")
    );
    assert_eq!(last_user_text(Api::AnthropicMessages, "not json"), None);
    // A request that ends with a tool result has no user text.
    assert_eq!(
        last_user_text(
            Api::AnthropicMessages,
            r#"{"messages":[{"role":"user","content":[{"type":"tool_result","tool_use_id":"t","content":"x"}]}]}"#
        ),
        None
    );
    assert_eq!(
        last_user_text(
            Api::OpenAiCompletions,
            r#"{"messages":[{"role":"tool","tool_call_id":"c","content":"x"}]}"#
        ),
        None
    );
    assert_eq!(
        last_user_text(
            Api::OpenAiResponses,
            r#"{"input":[{"type":"function_call_output","call_id":"c","output":"x"}]}"#
        ),
        None
    );
    assert_eq!(
        last_user_text(
            Api::GoogleGenerativeAi,
            r#"{"contents":[{"role":"user","parts":[{"functionResponse":{"name":"n","response":{"output":"x"}}}]}]}"#
        ),
        None
    );
}

fn tr(id: &str, text: &str, is_error: bool) -> Option<ToolResult> {
    Some(ToolResult {
        call_id: id.into(),
        text: text.into(),
        is_error,
    })
}

#[test]
fn parses_each_tool_result() {
    assert_eq!(
        last_tool_result(
            Api::AnthropicMessages,
            r#"{"messages":[{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_c1","content":[{"type":"text","text":"out"}]}]}]}"#
        ),
        tr("toolu_c1", "out", false)
    );
    assert_eq!(
        last_tool_result(
            Api::AnthropicMessages,
            r#"{"messages":[{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_c1","is_error":true,"content":"bad"}]}]}"#
        ),
        tr("toolu_c1", "bad", true)
    );
    assert_eq!(
        last_tool_result(
            Api::OpenAiCompletions,
            r#"{"messages":[{"role":"tool","tool_call_id":"toolu_c2","content":"out"}]}"#
        ),
        tr("toolu_c2", "out", false)
    );
    assert_eq!(
        last_tool_result(
            Api::OpenAiResponses,
            r#"{"input":[{"type":"function_call_output","call_id":"toolu_c3|fc_1","output":"out"}]}"#
        ),
        tr("toolu_c3|fc_1", "out", false)
    );
    assert_eq!(
        last_tool_result(
            Api::GoogleGenerativeAi,
            r#"{"contents":[{"role":"model","parts":[{"functionCall":{"id":"toolu_c4","name":"n","args":{}}}]},
            {"role":"user","parts":[{"functionResponse":{"name":"n","response":{"error":"boom"}}}]}]}"#
        ),
        tr("toolu_c4", "boom", true)
    );
    assert_eq!(
        last_tool_result(Api::AnthropicMessages, ANTHROPIC_BODY),
        None
    );
}

#[test]
fn parses_images_and_the_request_before_its_last_message() {
    let one = |t: &str, d: &str| vec![(t.to_string(), d.to_string())];
    let img = r#"{"messages":[{"role":"user","content":[{"type":"image","source":{"type":"base64","media_type":"image/png","data":"QUJD"}}]}]}"#;
    assert_eq!(
        images(Api::AnthropicMessages, img),
        one("image/png", "QUJD")
    );
    let url = r#"{"messages":[{"role":"user","content":[{"type":"image_url","image_url":{"url":"data:image/jpeg;base64,QUJD"}}]}]}"#;
    assert_eq!(
        images(Api::OpenAiCompletions, url),
        one("image/jpeg", "QUJD")
    );
    let resp = r#"{"input":[{"role":"user","content":[{"type":"input_image","image_url":"data:image/png;base64,QUJD"}]}]}"#;
    assert_eq!(images(Api::OpenAiResponses, resp), one("image/png", "QUJD"));
    let goog = r#"{"contents":[{"role":"user","parts":[{"inlineData":{"mimeType":"image/png","data":"QUJD"}}]}]}"#;
    assert_eq!(
        images(Api::GoogleGenerativeAi, goog),
        one("image/png", "QUJD")
    );
    let before = before_last(Api::OpenAiCompletions, COMPLETIONS_BODY);
    assert!(before.contains("old") && before.contains("\"s\""));
    assert!(!before.contains("hello there"));
    assert!(!before_last(Api::AnthropicMessages, ANTHROPIC_BODY).contains("line one"));
    assert!(before_last(Api::AnthropicMessages, ANTHROPIC_BODY).contains("first"));
    assert!(!before_last(Api::GoogleGenerativeAi, GOOGLE_BODY).contains("google text"));
    assert!(!before_last(Api::OpenAiResponses, RESPONSES_BODY).contains("responses text"));
    // A path is searched as sent: no `\/` (the Kotlin mock's org.json wrote one, J31).
    let path = r#"{"system":"<location>/skills/a/SKILL.md</location>","messages":[{"role":"user","content":"x"}]}"#;
    assert!(before_last(Api::AnthropicMessages, path)
        .contains("<location>/skills/a/SKILL.md</location>"));
}

/// The events of an SSE stream: (`event:` name or None, parsed `data:` JSON or the raw text).
fn events(sse: &str) -> Vec<(Option<String>, Value)> {
    sse.split("\n\n")
        .filter(|b| !b.trim().is_empty())
        .map(|block| {
            let name = block
                .lines()
                .find_map(|l| l.strip_prefix("event: "))
                .map(str::to_string);
            let data = block
                .lines()
                .find_map(|l| l.strip_prefix("data: "))
                .expect("a data line");
            let v = if data == "[DONE]" {
                Value::String(data.into())
            } else {
                serde_json::from_str(data).unwrap()
            };
            (name, v)
        })
        .collect()
}

fn objs(sse: &str) -> Vec<Value> {
    events(sse)
        .into_iter()
        .map(|e| e.1)
        .filter(Value::is_object)
        .collect()
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

/// The text an API's stream carries, by that API's own delta shape.
fn text_of(api: Api, sse: &str) -> String {
    let o = objs(sse);
    match api {
        Api::AnthropicMessages => o
            .iter()
            .filter(|e| e["type"] == "content_block_delta")
            .map(|e| s(&e["delta"]["text"]).to_string())
            .collect(),
        Api::OpenAiCompletions | Api::MistralConversations => o
            .iter()
            .map(|c| s(&c["choices"][0]["delta"]["content"]).to_string())
            .collect(),
        Api::OpenAiResponses => o
            .iter()
            .filter(|e| e["type"] == "response.output_text.delta")
            .map(|e| s(&e["delta"]).to_string())
            .collect(),
        Api::GoogleGenerativeAi => o
            .iter()
            .flat_map(|c| {
                c["candidates"][0]["content"]["parts"]
                    .as_array()
                    .unwrap()
                    .clone()
            })
            .map(|p| s(&p["text"]).to_string())
            .collect(),
    }
}

/// The one tool call an API's stream carries: (id, name, input text), by that API's own shape.
fn call_of(api: Api, sse: &str) -> (String, String, String) {
    let o = objs(sse);
    match api {
        Api::AnthropicMessages => {
            let b = &o
                .iter()
                .find(|e| e["type"] == "content_block_start")
                .unwrap()["content_block"];
            let json: String = o
                .iter()
                .filter(|e| e["type"] == "content_block_delta")
                .map(|e| s(&e["delta"]["partial_json"]).to_string())
                .collect();
            assert_eq!(b["type"], "tool_use");
            let stop = &o.iter().find(|e| e["type"] == "message_delta").unwrap()["delta"];
            assert_eq!(stop["stop_reason"], "tool_use");
            (s(&b["id"]).into(), s(&b["name"]).into(), json)
        }
        Api::OpenAiCompletions | Api::MistralConversations => {
            let calls: Vec<Value> = o
                .iter()
                .flat_map(|c| {
                    c["choices"][0]["delta"]["tool_calls"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default()
                })
                .collect();
            let args: String = calls
                .iter()
                .map(|c| s(&c["function"]["arguments"]).to_string())
                .collect();
            assert_eq!(
                o.last().unwrap()["choices"][0]["finish_reason"],
                "tool_calls"
            );
            (
                s(&calls[0]["id"]).into(),
                s(&calls[0]["function"]["name"]).into(),
                args,
            )
        }
        Api::OpenAiResponses => {
            let item = &o
                .iter()
                .find(|e| e["type"] == "response.output_item.added")
                .unwrap()["item"];
            let args = s(&o
                .iter()
                .find(|e| e["type"] == "response.function_call_arguments.done")
                .unwrap()["arguments"])
            .to_string();
            assert_eq!(item["type"], "function_call");
            (s(&item["call_id"]).into(), s(&item["name"]).into(), args)
        }
        Api::GoogleGenerativeAi => {
            let call = &o.last().unwrap()["candidates"][0]["content"]["parts"][0]["functionCall"];
            (
                s(&call["id"]).into(),
                s(&call["name"]).into(),
                call["args"].to_string(),
            )
        }
    }
}

#[test]
fn text_and_tool_call_per_api() {
    let input = r#"{"path":"/files/a.md","n":3}"#;
    let parsed: Value = serde_json::from_str(input).unwrap();
    for api in Api::ALL {
        let text = text_sse(api, "Hello <there> \"q\" é", "m1");
        assert_eq!(text_of(api, &text), "Hello <there> \"q\" é", "{api:?}");
        let (id, name, args) = call_of(api, &tool_call_sse(api, "toolu_c7", "write", input, "m1"));
        assert_eq!(id, "toolu_c7", "{api:?}");
        assert_eq!(name, "write", "{api:?}");
        assert_eq!(
            serde_json::from_str::<Value>(&args).unwrap(),
            parsed,
            "{api:?}"
        );
        // The input travels as written (key order kept), not re-serialized.
        if api != Api::GoogleGenerativeAi {
            assert_eq!(args, input, "{api:?}");
        }
        assert!(text.ends_with("\n\n"), "{api:?}");
    }
    let ant: Vec<Option<String>> = events(&text_sse(Api::AnthropicMessages, "x", "m1"))
        .into_iter()
        .map(|e| e.0)
        .collect();
    let want = [
        "message_start",
        "content_block_start",
        "content_block_delta",
        "content_block_stop",
        "message_delta",
        "message_stop",
    ];
    assert_eq!(
        ant,
        want.iter().map(|w| Some(w.to_string())).collect::<Vec<_>>()
    );
    assert!(text_sse(Api::OpenAiCompletions, "x", "m1").ends_with("data: [DONE]\n\n"));
    assert_eq!(
        events(&text_sse(Api::OpenAiResponses, "x", "m1"))
            .last()
            .unwrap()
            .0
            .as_deref(),
        Some("response.completed")
    );
    let google = objs(&text_sse(Api::GoogleGenerativeAi, "x", "m1"))
        .pop()
        .unwrap();
    assert_eq!(google["candidates"][0]["finishReason"], "STOP");
    // The model name travels in the stream.
    assert!(text_sse(Api::AnthropicMessages, "x", "m1").contains("\"m1\""));
    assert!(text_sse(Api::OpenAiCompletions, "x", "m1").contains("\"m1\""));
}

#[test]
fn text_deltas_are_found_for_the_stall() {
    for api in Api::ALL {
        let text = text_sse(api, "Hi", "m");
        let evs: Vec<&str> = text
            .split("\n\n")
            .filter(|e| !e.trim().is_empty())
            .collect();
        assert_eq!(
            evs.iter().filter(|e| has_text_delta(api, e)).count(),
            1,
            "{api:?}"
        );
        assert!(
            evs.iter()
                .all(|e| !has_text_delta(api, e) || e.contains("Hi")),
            "{api:?}"
        );
        let call = tool_call_sse(api, "c", "t", "{}", "m");
        assert_eq!(
            call.split("\n\n")
                .filter(|e| has_text_delta(api, e))
                .count(),
            0,
            "{api:?}"
        );
    }
}

#[test]
fn auth_shapes() {
    fn h(p: &[(&str, &str)]) -> HashMap<String, String> {
        p.iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }
    let right = [
        (Api::AnthropicMessages, ("x-api-key", "test-key")),
        (Api::OpenAiCompletions, ("authorization", "Bearer test-key")),
        (Api::OpenAiResponses, ("authorization", "Bearer test-key")),
        (
            Api::MistralConversations,
            ("authorization", "Bearer test-key"),
        ),
        (Api::GoogleGenerativeAi, ("x-goog-api-key", "test-key")),
    ];
    for (api, ok) in right {
        assert_eq!(
            auth(api, &h(&[ok, ("content-type", "application/json")])),
            Auth::Ok,
            "{api:?}"
        );
        assert_eq!(
            auth(api, &h(&[("content-type", "application/json")])),
            Auth::None,
            "{api:?}"
        );
        let other = ok.1.replace("test-key", "other");
        assert_eq!(auth(api, &h(&[(ok.0, &other)])), Auth::Wrong, "{api:?}");
        // Another API's slot, even with the right key, is the wrong header.
        for (_, o) in right {
            if o.0 != ok.0 {
                assert_eq!(auth(api, &h(&[o])), Auth::Wrong, "{api:?}");
            }
        }
    }
    let c = Api::OpenAiCompletions;
    assert_eq!(auth(c, &h(&[("authorization", "test-key")])), Auth::Wrong);
    assert_eq!(
        auth(c, &h(&[("authorization", "Basic test-key")])),
        Auth::Wrong
    );
    assert_eq!(
        auth(c, &h(&[("authorization", "Bearer test-key2")])),
        Auth::Wrong
    );
    // OpenRouter-style: both slots sent; the request's own API decides.
    let both = h(&[("x-api-key", "test-key"), ("authorization", "Bearer other")]);
    assert_eq!(auth(Api::AnthropicMessages, &both), Auth::Ok);
    assert_eq!(auth(c, &both), Auth::Wrong);
    assert_eq!(Auth::Ok.to_string(), "ok");
    assert_eq!(Auth::None.to_string(), "none");
    assert_eq!(Auth::Wrong.to_string(), "wrong");
}

// --- The server over real HTTP ---

struct Reply {
    status: u16,
    headers: HashMap<String, String>,
    body: String,
}

/// One request on its own connection (`connection: close`); a chunked body is decoded.
fn request(origin: &str, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> Reply {
    let addr = origin.trim_start_matches("http://");
    let mut s = TcpStream::connect(addr).unwrap();
    let mut req = format!("{method} {path} HTTP/1.1\r\nhost: {addr}\r\nconnection: close\r\n");
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str(&format!("content-length: {}\r\n\r\n{body}", body.len()));
    s.write_all(req.as_bytes()).unwrap();
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).unwrap();
    let raw = String::from_utf8(raw).unwrap();
    let (head, rest) = raw.split_once("\r\n\r\n").unwrap();
    let mut lines = head.split("\r\n");
    let status = lines
        .next()
        .unwrap()
        .split(' ')
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let headers: HashMap<String, String> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_string()))
        .collect();
    let body = if headers
        .get("transfer-encoding")
        .is_some_and(|t| t.contains("chunked"))
    {
        let mut out = String::new();
        let mut rest = rest;
        loop {
            let (size, tail) = rest.split_once("\r\n").unwrap();
            let n = usize::from_str_radix(size.trim(), 16).unwrap();
            if n == 0 {
                break;
            }
            out.push_str(&tail[..n]);
            rest = &tail[n + 2..];
        }
        out
    } else {
        rest.to_string()
    };
    Reply {
        status,
        headers,
        body,
    }
}

/// A model request for `api` whose last user message is `text`, with `key` in that API's slot.
fn model_request(api: Api, text: &str) -> (String, String) {
    let t = json!(text);
    match api {
        Api::AnthropicMessages => (
            "/v1/messages".into(),
            format!(r#"{{"model":"m","messages":[{{"role":"user","content":{t}}}]}}"#),
        ),
        Api::OpenAiCompletions | Api::MistralConversations => (
            "/v1/chat/completions".into(),
            format!(r#"{{"model":"m","messages":[{{"role":"user","content":{t}}}]}}"#),
        ),
        Api::OpenAiResponses => (
            "/v1/responses".into(),
            format!(
                r#"{{"model":"m","input":[{{"role":"user","content":[{{"type":"input_text","text":{t}}}]}}]}}"#
            ),
        ),
        Api::GoogleGenerativeAi => (
            "/v1beta/models/m:streamGenerateContent".into(),
            format!(r#"{{"contents":[{{"role":"user","parts":[{{"text":{t}}}]}}]}}"#),
        ),
    }
}

fn key_header(api: Api) -> (&'static str, &'static str) {
    match api {
        Api::AnthropicMessages => ("x-api-key", "test-key"),
        Api::GoogleGenerativeAi => ("x-goog-api-key", "test-key"),
        _ => ("authorization", "Bearer test-key"),
    }
}

/// The text the reply to a model request carries.
fn answer(api: Api, mock: &MockProvider, text: &str, headers: &[(&str, &str)]) -> String {
    let (path, body) = model_request(api, text);
    let r = request(&mock.origin(), "POST", &path, headers, &body);
    assert_eq!(r.status, 200, "{api:?}: {}", r.body);
    assert_eq!(r.headers["content-type"], "text/event-stream");
    text_of(api, &r.body)
}

const SERVED: [Api; 4] = [
    Api::AnthropicMessages,
    Api::OpenAiCompletions,
    Api::OpenAiResponses,
    Api::GoogleGenerativeAi,
];

#[test]
fn plain_answer_has_auth_suffix() {
    let mock = MockProvider::start(0).unwrap();
    for api in SERVED {
        assert_eq!(
            answer(api, &mock, "hi", &[key_header(api)]),
            "Hello there. (auth ok)",
            "{api:?}"
        );
        assert_eq!(
            answer(api, &mock, "hi", &[]),
            "Hello there. (auth none)",
            "{api:?}"
        );
        let (name, value) = key_header(api);
        let wrong = value.replace("test-key", "nope");
        assert_eq!(
            answer(api, &mock, "hi", &[(name, &wrong)]),
            "Hello there. (auth wrong)",
            "{api:?}"
        );
    }
}

#[test]
fn models_list() {
    let mock = MockProvider::start(0).unwrap();
    let r = request(&mock.origin(), "GET", "/v1/models", &[], "");
    assert_eq!(r.status, 200);
    assert_eq!(r.headers["content-type"], "application/json");
    let ids: Vec<String> = serde_json::from_str::<Value>(&r.body).unwrap()["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| s(&m["id"]).to_string())
        .collect();
    assert_eq!(ids, ["lan-a", "lan-b", "bad id"]);
    assert_eq!(
        request(&mock.origin(), "GET", "/nothing", &[], "").status,
        404
    );
}

#[test]
fn page_and_mcp_served() {
    let mock = MockProvider::start(0).unwrap();
    let o = mock.origin();
    let page = request(&o, "GET", "/page/article.html", &[], "");
    assert_eq!(page.status, 200);
    assert_eq!(page.headers["content-type"], "text/html; charset=utf-8");
    assert!(
        page.body.contains("<h1>Field notes</h1>")
            && page.body.contains("script-text-must-not-show")
    );
    let moved = request(&o, "GET", "/page/moved.html", &[], "");
    assert_eq!(
        (moved.status, moved.headers["location"].as_str()),
        (302, "/page/article.html")
    );
    let lan = request(&o, "GET", "/page/lan.html", &[], "");
    assert_eq!(lan.headers["location"], format!("{o}/page/article.html"));
    let sub = request(&o, "GET", "/page/sub.html", &[], "");
    assert_eq!(
        sub.headers["location"],
        "http://www.example.com/page/article.html"
    );
    assert_eq!(request(&o, "GET", "/page/none.html", &[], "").status, 404);

    let json = ("content-type", "application/json");
    let bearer = ("authorization", "Bearer j32-token");
    let init = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#;
    assert_eq!(request(&o, "POST", "/mcp", &[json], init).status, 401);
    assert_eq!(
        request(&o, "POST", "/mcp-down", &[json, bearer], init).status,
        503
    );
    let r = request(&o, "POST", "/mcp", &[json, bearer], init);
    assert_eq!(r.status, 200);
    let sid = r.headers["mcp-session-id"].clone();
    assert_eq!(sid, "j-1");
    let v: Value = serde_json::from_str(&r.body).unwrap();
    assert_eq!(v["id"], 1);
    assert_eq!(v["result"]["protocolVersion"], "2025-11-25");
    assert_eq!(v["result"]["serverInfo"]["name"], "pidroid-mock-mcp");
    let session = ("mcp-session-id", sid.as_str());
    let notif = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
    assert_eq!(
        request(&o, "POST", "/mcp", &[json, bearer, session], notif).status,
        202
    );
    let list = request(
        &o,
        "POST",
        "/mcp",
        &[json, bearer, session],
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
    );
    assert_eq!(list.headers["content-type"], "text/event-stream");
    let listed = &events(&list.body)[0];
    assert_eq!(listed.0.as_deref(), Some("message"));
    let names: Vec<&str> = listed.1["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| s(&t["name"]))
        .collect();
    assert_eq!(names, ["echo", "add_note"]);
    assert_eq!(
        listed.1["result"]["tools"][0]["annotations"]["readOnlyHint"],
        true
    );
    let call = |name: &str| {
        let body = json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":name,"arguments":{"text":"J32"}}});
        let r = request(
            &o,
            "POST",
            "/mcp",
            &[json, bearer, session],
            &body.to_string(),
        );
        serde_json::from_str::<Value>(&r.body).unwrap()
    };
    assert_eq!(call("echo")["result"]["content"][0]["text"], "J32");
    assert_eq!(
        call("add_note")["result"]["content"][0]["text"],
        "Noted: J32"
    );
    assert_eq!(call("nope")["error"]["code"], -32602);
    // The MCP calls so far, as a model turn sees them.
    assert_eq!(
        answer(Api::AnthropicMessages, &mock, "pidroid-mcp-count", &[]),
        "MCP calls: 3"
    );
    assert_eq!(
        request(
            &o,
            "POST",
            "/mcp",
            &[json, bearer, ("mcp-session-id", "j-9")],
            r#"{"jsonrpc":"2.0","id":4,"method":"ping"}"#
        )
        .status,
        404
    );
    assert_eq!(request(&o, "GET", "/mcp", &[bearer], "").status, 405);
    assert_eq!(
        request(&o, "POST", "/mcp", &[bearer, session], "{}").status,
        415
    );
    assert_eq!(
        request(&o, "DELETE", "/mcp", &[bearer, session], "").status,
        200
    );
    assert_eq!(
        request(
            &o,
            "POST",
            "/mcp",
            &[json, bearer, session],
            r#"{"jsonrpc":"2.0","id":5,"method":"ping"}"#
        )
        .status,
        404
    );
}

#[test]
fn served_counter() {
    let mock = MockProvider::start(0).unwrap();
    assert_eq!(mock.served(), 0);
    answer(Api::AnthropicMessages, &mock, "hi", &[]);
    answer(Api::GoogleGenerativeAi, &mock, "hi", &[]);
    request(&mock.origin(), "GET", "/page/article.html", &[], "");
    request(&mock.origin(), "GET", "/v1/models", &[], "");
    assert_eq!(mock.served(), 2);
    assert_eq!(MOCK_PORT, 18080);
}

#[test]
fn start_reports_a_taken_port() {
    let mock = MockProvider::start(0).unwrap();
    let port: u16 = mock.origin().rsplit(':').next().unwrap().parse().unwrap();
    assert!(MockProvider::start(port).is_err());
}

#[test]
fn scripted_turns_per_api() {
    let mock = MockProvider::start(0).unwrap();
    for api in SERVED {
        let (path, body) = model_request(api, "please pidroid-tool-write now");
        let r = request(&mock.origin(), "POST", &path, &[], &body);
        let (id, name, input) = call_of(api, &r.body);
        assert!(id.starts_with("toolu_s"), "{api:?}: {id}");
        assert_eq!(name, "write", "{api:?}");
        assert_eq!(
            serde_json::from_str::<Value>(&input).unwrap()["path"],
            "/files/notes.md",
            "{api:?}"
        );
    }
    let (path, body) = model_request(Api::AnthropicMessages, "pidroid-grep");
    let (_, name, _) = call_of(
        Api::AnthropicMessages,
        &request(&mock.origin(), "POST", &path, &[], &body).body,
    );
    assert_eq!(name, "grep");
    let (path, body) = model_request(Api::OpenAiCompletions, "pidroid-render-ui");
    let (_, name, _) = call_of(
        Api::OpenAiCompletions,
        &request(&mock.origin(), "POST", &path, &[], &body).body,
    );
    assert_eq!(name, "render_ui");
}

#[test]
fn call_marker_and_its_result() {
    let mock = MockProvider::start(0).unwrap();
    for api in SERVED {
        let (path, body) = model_request(
            api,
            r#"pidroid-call:write {"path":"/files/x.md","content":"hi"}"#,
        );
        let (id, name, input) = call_of(
            api,
            &request(&mock.origin(), "POST", &path, &[], &body).body,
        );
        assert!(id.starts_with("toolu_c"), "{api:?}: {id}");
        assert_eq!(name, "write");
        assert_eq!(
            serde_json::from_str::<Value>(&input).unwrap()["content"],
            "hi"
        );
    }
    // The tool's result comes back: the answer echoes it, Markdown marks dropped.
    let body = r#"{"model":"m","messages":[{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_c1","content":"**Done**   `ok`\n<b>"}]}]}"#;
    let r = request(&mock.origin(), "POST", "/v1/messages", &[], body);
    assert_eq!(
        text_of(Api::AnthropicMessages, &r.body),
        "Tool result: Done ok b"
    );
    let body =
        r#"{"model":"m","messages":[{"role":"tool","tool_call_id":"toolu_c2","content":"fine"}]}"#;
    let r = request(&mock.origin(), "POST", "/v1/chat/completions", &[], body);
    assert_eq!(
        text_of(Api::OpenAiCompletions, &r.body),
        "Tool result: fine"
    );
    let body = r#"{"model":"m","messages":[{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_c3","is_error":true,"content":"bad"}]}]}"#;
    let r = request(&mock.origin(), "POST", "/v1/messages", &[], body);
    assert_eq!(text_of(Api::AnthropicMessages, &r.body), "Tool error: bad");
    // A scripted call's result gets the plain answer.
    let body = r#"{"model":"m","messages":[{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_s1","content":"x"}]}]}"#;
    let r = request(&mock.origin(), "POST", "/v1/messages", &[], body);
    assert_eq!(
        text_of(Api::AnthropicMessages, &r.body),
        "Hello there. (auth none)"
    );
    let (path, body) = model_request(Api::AnthropicMessages, "pidroid-call:write {not json}");
    let t = text_of(
        Api::AnthropicMessages,
        &request(&mock.origin(), "POST", &path, &[], &body).body,
    );
    assert!(t.starts_with("Bad pidroid-call JSON: "), "{t}");
}

#[test]
fn ui_action_frame_carries_the_marker() {
    let mock = MockProvider::start(0).unwrap();
    let frame = json!({"a2ui":{"messages":[{"action":{"name":"go","userMessage":"pidroid-call:echo {\"text\":\"x\"}"}}]}});
    let text = format!("<ui_action>{frame}</ui_action>");
    let (path, body) = model_request(Api::AnthropicMessages, &text);
    let (_, name, _) = call_of(
        Api::AnthropicMessages,
        &request(&mock.origin(), "POST", &path, &[], &body).body,
    );
    assert_eq!(name, "echo");
}

#[test]
fn probes() {
    let mock = MockProvider::start(0).unwrap();
    let body = json!({"model":"m","system":"<location>/skills/s/SKILL.md</location>","messages":[
        {"role":"user","content":"pidroid-probe:<location>/skills/s/SKILL.md"}]})
    .to_string();
    let r = request(&mock.origin(), "POST", "/v1/messages", &[], &body);
    assert_eq!(text_of(Api::AnthropicMessages, &r.body), "Probe found");
    let (path, body) = model_request(Api::AnthropicMessages, "pidroid-probe:elsewhere");
    let r = request(&mock.origin(), "POST", &path, &[], &body);
    assert_eq!(text_of(Api::AnthropicMessages, &r.body), "Probe missing");
    let (path, body) = model_request(
        Api::OpenAiCompletions,
        "skill block NEEDLE\npidroid-probe-user:NEEDLE (x)",
    );
    let r = request(&mock.origin(), "POST", &path, &[], &body);
    assert_eq!(text_of(Api::OpenAiCompletions, &r.body), "Probe found");
    let (path, body) = model_request(Api::OpenAiCompletions, "pidroid-probe-user:NEEDLE");
    let r = request(&mock.origin(), "POST", &path, &[], &body);
    assert_eq!(text_of(Api::OpenAiCompletions, &r.body), "Probe missing");
}

#[test]
fn fail_runs_then_answers() {
    let mock = MockProvider::start(0).unwrap();
    let (path, body) = model_request(Api::AnthropicMessages, "pidroid-fail-runs:alpha");
    for _ in 0..4 {
        let r = request(&mock.origin(), "POST", &path, &[], &body);
        assert_eq!(r.status, 500);
        assert_eq!(
            serde_json::from_str::<Value>(&r.body).unwrap()["error"]["message"],
            "mock failure"
        );
    }
    assert_eq!(
        request(&mock.origin(), "POST", &path, &[], &body).status,
        200
    );
    assert_eq!(mock.served(), 5);
}

#[test]
fn attach_echo() {
    // A 3x2 PNG's first 24 bytes and then some.
    let mut png = vec![
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R',
    ];
    png.extend_from_slice(&[0, 0, 0, 3, 0, 0, 0, 2, 8, 2, 0, 0, 0]);
    let b64 = base64::engine::general_purpose::STANDARD.encode(&png);
    let body = json!({"model":"m","messages":[{"role":"user","content":[
        {"type":"image","source":{"type":"base64","media_type":"image/png","data":b64}},
        {"type":"text","text":"pidroid-attach-echo see /inbox/attachments/a1/photo.jpg, and /inbox/attachments/a2/n.txt."}]}]})
    .to_string();
    let mock = MockProvider::start(0).unwrap();
    let r = request(&mock.origin(), "POST", "/v1/messages", &[], &body);
    assert_eq!(
        text_of(Api::AnthropicMessages, &r.body),
        "Images: 1 (image/png 3x2). Paths: photo.jpg, n.txt"
    );
}

#[test]
fn stall_holds_after_the_first_text_delta() {
    let mock = MockProvider::start(0).unwrap();
    mock.arm_stall_for(std::time::Duration::from_millis(400));
    let (path, body) = model_request(Api::AnthropicMessages, "pidroid-stall-once");
    let t0 = std::time::Instant::now();
    request(&mock.origin(), "POST", &path, &[], &body);
    assert!(t0.elapsed() >= std::time::Duration::from_millis(400));
    // Once only.
    let t0 = std::time::Instant::now();
    request(&mock.origin(), "POST", &path, &[], &body);
    assert!(t0.elapsed() < std::time::Duration::from_millis(400));
}

/// A long stall ends early on `release_stall` (Phase 4 Task 1's probe ends its 12-minute turn so).
#[test]
fn release_stall_ends_a_stall_in_progress() {
    let mock = std::sync::Arc::new(MockProvider::start(0).unwrap());
    mock.arm_stall_for(std::time::Duration::from_secs(60));
    let (path, body) = model_request(Api::AnthropicMessages, "pidroid-stall-once");
    let m = mock.clone();
    let releaser = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(500));
        m.release_stall();
    });
    let t0 = std::time::Instant::now();
    let r = request(&mock.origin(), "POST", &path, &[], &body);
    releaser.join().unwrap();
    assert!(
        t0.elapsed() < std::time::Duration::from_secs(10),
        "{:?}",
        t0.elapsed()
    );
    assert!(!text_of(Api::AnthropicMessages, &r.body).is_empty());
}

/// Release builds do not link the mock: `pidroid-core`'s normal dependencies hold `test-support`
/// only with `test-hooks`.
#[test]
fn release_build_has_no_mock() {
    let manifest = concat!(env!("CARGO_MANIFEST_DIR"), "/../Cargo.toml");
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let tree = |features: &[&str]| {
        let out = std::process::Command::new(&cargo)
            .args([
                "tree",
                "--offline",
                "--manifest-path",
                manifest,
                "-p",
                "pidroid-core",
                "-e",
                "normal",
                "--prefix",
                "none",
            ])
            .args(features)
            .output()
            .expect("cargo tree");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    };
    let has = |t: &str| t.lines().any(|l| l.starts_with("test-support "));
    assert!(
        !has(&tree(&[])),
        "a build without test-hooks links test-support"
    );
    assert!(
        has(&tree(&["--features", "test-hooks"])),
        "test-hooks should pull the mock in"
    );
}

// --- The mock OAuth server (plan 2h Task 3) ---

fn s256(verifier: &str) -> String {
    use sha2::{Digest, Sha256};
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

fn enc(v: &str) -> String {
    form_urlencoded::byte_serialize(v.as_bytes()).collect()
}

const REDIRECT: &str = "http://127.0.0.1:1455/auth/callback";

/// The authorize query of a ChatGPT sign-in.
fn authorize_query(client: &str, verifier: &str, state: &str) -> String {
    format!(
        "client_id={client}&response_type=code&redirect_uri={}&state={}&code_challenge={}&code_challenge_method=S256",
        enc(REDIRECT),
        enc(state),
        s256(verifier)
    )
}

/// The `href` of the page's link named `name`, unescaped.
fn href(page: &str, name: &str) -> String {
    let end = page.find(&format!(">{name}</a>")).unwrap();
    let start = page[..end].rfind("href=\"").unwrap() + 6;
    page[start..end - 1].replace("&amp;", "&")
}

fn query_of(url: &str) -> HashMap<String, String> {
    let q = url.split_once('?').unwrap().1;
    form_urlencoded::parse(q.as_bytes())
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect()
}

/// Runs the authorize page and returns the code the `Allow` link carries.
fn allowed_code(mock: &MockProvider, verifier: &str) -> String {
    let q = authorize_query(MOCK_TEST_CLIENT_ID, verifier, "st1");
    let r = request(
        &mock.origin(),
        "GET",
        &format!("/api/accounts/authorize?{q}"),
        &[],
        "",
    );
    assert_eq!(r.status, 200, "{}", r.body);
    query_of(&href(&r.body, "Allow"))["code"].clone()
}

fn exchange_body(code: &str, verifier: &str) -> String {
    format!(
        "grant_type=authorization_code&client_id={MOCK_ISSUED_CLIENT_ID}&code={code}&code_verifier={verifier}&redirect_uri={}",
        enc(REDIRECT)
    )
}

fn token(mock: &MockProvider, body: &str) -> Reply {
    request(
        &mock.origin(),
        "POST",
        "/api/accounts/oauth/token",
        &[],
        body,
    )
}

fn json_of(r: &Reply) -> Value {
    serde_json::from_str(&r.body).unwrap_or_else(|e| panic!("{e}: {}", r.body))
}

fn refresh_body(refresh: &str) -> String {
    format!("grant_type=refresh_token&client_id={MOCK_ISSUED_CLIENT_ID}&refresh_token={refresh}")
}

/// Signs in once and returns the token answer.
fn sign_in(mock: &MockProvider, verifier: &str) -> Value {
    let code = allowed_code(mock, verifier);
    let r = token(mock, &exchange_body(&code, verifier));
    assert_eq!(r.status, 200, "{}", r.body);
    json_of(&r)
}

#[test]
fn oauth_authorize_page_links() {
    let mock = MockProvider::start(0).unwrap();
    let q = authorize_query(MOCK_TEST_CLIENT_ID, "verifier-1", "state/+=1");
    let r = request(
        &mock.origin(),
        "GET",
        &format!("/api/accounts/authorize?{q}"),
        &[],
        "",
    );
    assert_eq!(r.status, 200);
    assert!(r.headers["content-type"].starts_with("text/html"));
    assert!(!r.body.contains("<script"));
    let allow = href(&r.body, "Allow");
    assert!(allow.starts_with(&format!("{REDIRECT}?")), "{allow}");
    let p = query_of(&allow);
    assert!(p["code"].starts_with("mock-code-"));
    assert_eq!(p["state"], "state/+=1");
    assert_eq!(p["client_id"], "pidroid-test-issued");
    let deny = query_of(&href(&r.body, "Deny"));
    assert_eq!(deny["error"], "access_denied");
    assert_eq!(deny["state"], "state/+=1");
    for bad in [
        authorize_query("other-client", "v", "s"),
        authorize_query(MOCK_TEST_CLIENT_ID, "v", "s")
            .replace("response_type=code", "response_type=token"),
        authorize_query(MOCK_TEST_CLIENT_ID, "v", "s").replace("S256", "plain"),
        authorize_query(MOCK_TEST_CLIENT_ID, "v", "").replace("state=&", ""),
    ] {
        let r = request(
            &mock.origin(),
            "GET",
            &format!("/api/accounts/authorize?{bad}"),
            &[],
            "",
        );
        assert_eq!(r.status, 400, "{bad}");
    }
}

#[test]
fn oauth_code_exchange_checks_pkce() {
    let mock = MockProvider::start(0).unwrap();
    let code = allowed_code(&mock, "right-verifier");
    let r = token(&mock, &exchange_body(&code, "right-verifier"));
    assert_eq!(r.status, 200, "{}", r.body);
    let v = json_of(&r);
    assert_eq!(v["access_token"], "mock-access-1");
    assert_eq!(v["refresh_token"], "mock-refresh-1");
    assert_eq!(v["expires_in"], 3600);
    assert!(v["id_token"].as_str().is_some_and(|t| !t.is_empty()));
    let scope = v["scope"].as_str().unwrap();
    for s in [
        "openid",
        "profile",
        "email",
        "offline_access",
        "resource.invoke",
        "chatgpt.tokens.use.direct",
    ] {
        assert!(scope.split(' ').any(|x| x == s), "{scope}");
    }
    // A reused code is refused.
    let r = token(&mock, &exchange_body(&code, "right-verifier"));
    assert_eq!(
        (r.status, json_of(&r)["error"].clone()),
        (400, json!("invalid_grant"))
    );
    // A wrong verifier is refused.
    let code = allowed_code(&mock, "right-verifier");
    let r = token(&mock, &exchange_body(&code, "wrong-verifier"));
    assert_eq!(
        (r.status, json_of(&r)["error"].clone()),
        (400, json!("invalid_grant"))
    );
    // A wrong redirect_uri or client id is refused too.
    let code = allowed_code(&mock, "v2");
    let body = exchange_body(&code, "v2").replace("1455", "9999");
    assert_eq!(token(&mock, &body).status, 400);
    let code = allowed_code(&mock, "v2");
    let body = exchange_body(&code, "v2").replace(MOCK_ISSUED_CLIENT_ID, MOCK_TEST_CLIENT_ID);
    assert_eq!(token(&mock, &body).status, 400);
}

#[test]
fn oauth_refresh_rotates() {
    let mock = MockProvider::start(0).unwrap();
    let first = sign_in(&mock, "v");
    let old = first["refresh_token"].as_str().unwrap().to_string();
    let r = token(&mock, &refresh_body(&old));
    assert_eq!(r.status, 200, "{}", r.body);
    let v = json_of(&r);
    assert_eq!(v["access_token"], "mock-access-2");
    assert_ne!(v["refresh_token"], first["refresh_token"]);
    assert!(v.get("id_token").is_none());
    assert!(v["scope"]
        .as_str()
        .unwrap()
        .contains("chatgpt.tokens.use.direct"));
    let r = token(&mock, &refresh_body(&old));
    assert_eq!(
        (r.status, json_of(&r)["error"].clone()),
        (400, json!("invalid_grant"))
    );
    let new = v["refresh_token"].as_str().unwrap();
    assert_eq!(token(&mock, &refresh_body(new)).status, 200);
    let bad = refresh_body(new).replace(MOCK_ISSUED_CLIENT_ID, "x");
    assert_eq!(token(&mock, &bad).status, 400);
}

#[test]
fn oauth_arms() {
    let mock = MockProvider::start(0).unwrap();

    mock.arm_oauth(OAuthArm::InvalidGrant);
    let code = allowed_code(&mock, "v");
    let r = token(&mock, &exchange_body(&code, "v"));
    assert_eq!(
        (r.status, json_of(&r)["error"].clone()),
        (400, json!("invalid_grant"))
    );
    // Applied once: the next request is answered normally.
    let code = allowed_code(&mock, "v");
    assert_eq!(token(&mock, &exchange_body(&code, "v")).status, 200);

    mock.arm_oauth(OAuthArm::NotEligible);
    let q = authorize_query(MOCK_TEST_CLIENT_ID, "v", "st9");
    let page = request(
        &mock.origin(),
        "GET",
        &format!("/api/accounts/authorize?{q}"),
        &[],
        "",
    )
    .body;
    let allow = query_of(&href(&page, "Allow"));
    assert_eq!(allow["error"], "not_eligible");
    assert_eq!(allow["state"], "st9");
    assert!(!allow.contains_key("code"));
    assert!(query_of(&href(
        &request(
            &mock.origin(),
            "GET",
            &format!("/api/accounts/authorize?{q}"),
            &[],
            ""
        )
        .body,
        "Allow"
    ))
    .contains_key("code"));

    mock.arm_oauth(OAuthArm::MissingScope);
    let v = sign_in(&mock, "v");
    assert!(!v["scope"]
        .as_str()
        .unwrap()
        .contains("chatgpt.tokens.use.direct"));
    assert!(sign_in(&mock, "v")["scope"]
        .as_str()
        .unwrap()
        .contains("chatgpt.tokens.use.direct"));

    mock.arm_oauth(OAuthArm::MissingIdToken);
    assert!(sign_in(&mock, "v").get("id_token").is_none());
    assert!(sign_in(&mock, "v").get("id_token").is_some());

    // NoRefreshToken: the next refresh has none, and the old refresh token still works.
    let refresh = sign_in(&mock, "v")["refresh_token"]
        .as_str()
        .unwrap()
        .to_string();
    mock.arm_oauth(OAuthArm::NoRefreshToken);
    let r = token(&mock, &refresh_body(&refresh));
    assert_eq!(r.status, 200);
    assert!(json_of(&r).get("refresh_token").is_none());
    let r = token(&mock, &refresh_body(&refresh));
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(json_of(&r).get("refresh_token").is_some());
    assert_eq!(token(&mock, &refresh_body(&refresh)).status, 400);

    mock.arm_oauth(OAuthArm::ServerError);
    let code = allowed_code(&mock, "v");
    assert_eq!(token(&mock, &exchange_body(&code, "v")).status, 503);
    // The code was not spent by the failed request.
    assert_eq!(token(&mock, &exchange_body(&code, "v")).status, 200);

    mock.arm_oauth(OAuthArm::Stall(Duration::from_millis(200)));
    let t = std::time::Instant::now();
    let code = allowed_code(&mock, "v");
    assert_eq!(token(&mock, &exchange_body(&code, "v")).status, 200);
    assert!(t.elapsed() >= Duration::from_millis(200));

    // ExpiresIn holds until re-armed.
    mock.arm_oauth(OAuthArm::ExpiresIn(60));
    assert_eq!(sign_in(&mock, "v")["expires_in"], 60);
    assert_eq!(sign_in(&mock, "v")["expires_in"], 60);
    mock.arm_oauth(OAuthArm::ExpiresIn(3600));
    assert_eq!(sign_in(&mock, "v")["expires_in"], 3600);
}

#[test]
fn openrouter_key_exchange() {
    let mock = MockProvider::start(0).unwrap();
    let cb = "http://127.0.0.1:5555/oauth/callback/abc";
    let page = |verifier: &str| {
        let q = format!(
            "callback_url={}&code_challenge={}&code_challenge_method=S256",
            enc(cb),
            s256(verifier)
        );
        let r = request(&mock.origin(), "GET", &format!("/auth?{q}"), &[], "");
        assert_eq!(r.status, 200, "{}", r.body);
        let allow = href(&r.body, "Allow");
        assert!(allow.starts_with(&format!("{cb}?code=")), "{allow}");
        query_of(&allow)["code"].clone()
    };
    let exchange = |code: &str, verifier: &str| {
        let body =
            json!({"code": code, "code_verifier": verifier, "code_challenge_method": "S256"});
        request(
            &mock.origin(),
            "POST",
            "/api/v1/auth/keys",
            &[],
            &body.to_string(),
        )
    };
    let code = page("orv");
    let r = exchange(&code, "orv");
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(json_of(&r)["key"], "mock-or-key-1");
    assert_eq!(exchange(&code, "orv").status, 400);
    let code = page("orv");
    assert_eq!(exchange(&code, "nope").status, 400);
    let r = request(&mock.origin(), "GET", "/auth?callback_url=x", &[], "");
    assert_eq!(r.status, 400);
}

#[test]
fn issued_token_authorizes_model() {
    let mock = MockProvider::start(0).unwrap();
    let v = sign_in(&mock, "v");
    assert_eq!(v["access_token"], "mock-access-1");
    let say = |bearer: &str| {
        answer(
            Api::OpenAiResponses,
            &mock,
            "hi",
            &[("authorization", bearer)],
        )
    };
    assert_eq!(say("Bearer mock-access-1"), "Hello there. (auth ok)");
    assert_eq!(say("Bearer mock-access-999"), "Hello there. (auth wrong)");
    assert_eq!(say("Bearer test-key"), "Hello there. (auth ok)");
}

#[test]
fn oauth_counters() {
    let mock = MockProvider::start(0).unwrap();
    assert_eq!((mock.oauth_exchanges(), mock.oauth_refreshes()), (0, 0));
    let v = sign_in(&mock, "v");
    assert_eq!((mock.oauth_exchanges(), mock.oauth_refreshes()), (1, 0));
    let refresh = v["refresh_token"].as_str().unwrap();
    assert_eq!(token(&mock, &refresh_body(refresh)).status, 200);
    assert_eq!((mock.oauth_exchanges(), mock.oauth_refreshes()), (1, 1));
    assert_eq!(
        mock.issued_tokens(),
        vec![
            "mock-access-1",
            "mock-refresh-1",
            "mock-access-2",
            "mock-refresh-2"
        ]
    );
}
