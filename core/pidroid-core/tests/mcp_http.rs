//! The `mcp-http` built-in wired into the agent (plan 2e Task 6; decisions 4 and 5, Review Focus
//! 1–5): one extension per configured server, every MCP tool deferred behind Durable's
//! `tool_search`, the `mcp_servers` section, approvals on the `tools/call` itself, the status
//! Settings shows, and the Inbox notice of a server that is not reachable.
//!
//! Each test runs a real [`App`] whose model is a [`ScriptedServer`] and whose MCP servers are
//! [`McpTestServer`]s, added through [`App::save_mcp_server`] as Settings adds them. A server
//! named `<name>` is at `https://<name>.test/mcp`, rewritten to its test server.

use crate::common;

use common::{framed, script, test_config, tool_calls_sse, unframed, within, Answers};

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use pidroid_core::agent::SubmitOutcome;
use pidroid_core::app::{App, AppConfig, AppStatus};
use pidroid_core::broker::card::card_details;
use pidroid_core::broker::{ApprovalAnswer, GrantScope, PendingApproval};
use pidroid_core::policy::NoticeKind;
use pidroid_core::runtime::Message;
use pidroid_core::ui::api::types::{UiItemKind, UiMcpServer, UiMcpServerInput};
use pidroid_core::waker::RecordingPlatform;
use serde_json::{json, Value};
use test_support::{McpTestConfig, McpTestServer, ScriptedServer, Step};

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
const HELLO_TEXT: &str = "Hello there.";
/// A test token, never a real one.
const TOKEN: &str = "sekrit";

/// An MCP tool of the test server; `read_only` sets `annotations.readOnlyHint`.
fn tool(name: &str, description: &str, read_only: bool) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": {"type": "object", "properties": {
            "text": {"type": "string", "description": "the text"},
            "bytes": {"type": "integer", "description": "how many bytes"},
        }},
        "annotations": {"readOnlyHint": read_only},
    })
}

/// Server `docs`' tools: `echo`, `big` and `garbage` read-only, `note` not.
fn docs_tools() -> Vec<Value> {
    vec![
        tool("echo", "Echo text back from the docs server", true),
        tool("note", "Write a note on the docs server", false),
        tool("big", "A large text from the docs server", true),
        tool("garbage", "A broken answer from the docs server", true),
    ]
}

async fn docs_server(edit: impl FnOnce(&mut McpTestConfig)) -> McpTestServer {
    let mut cfg = McpTestConfig {
        tools: docs_tools(),
        session: true,
        instructions: Some("Use the docs tools to read and write notes.".into()),
        ..Default::default()
    };
    edit(&mut cfg);
    McpTestServer::start(cfg).await
}

/// The model answers `answers` in order, then the hello fixture.
async fn model(answers: &[String]) -> ScriptedServer {
    model_steps(answers.iter().map(|a| script(a)).collect()).await
}

async fn model_steps(answers: Vec<Vec<Step>>) -> ScriptedServer {
    let mut scripts = answers;
    scripts.extend((0..6).map(|_| script(HELLO)));
    ScriptedServer::start(vec![("/v1/messages", scripts)]).await
}

/// One model answer calling `tool` with `input`.
fn call(tool: &str, input: Value) -> String {
    tool_calls_sse(&[(tool, input)])
}

/// `tool_search` for every tool of `docs`.
fn search() -> String {
    call("tool_search", json!({"query": "docs"}))
}

/// A running app whose model is `model`, with each of `servers` reachable at
/// `https://<name>.test`.
async fn app_with(
    dir: &Path,
    model: &ScriptedServer,
    servers: &[(&str, &McpTestServer)],
) -> Arc<App> {
    let mut cfg = test_config(dir, &model.origin());
    for (name, s) in servers {
        cfg.origin_rewrites
            .push((format!("https://{name}.test"), s.origin()));
    }
    let app = App::new(AppConfig::new(cfg, RecordingPlatform::new()));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    app
}

fn input(name: &str) -> UiMcpServerInput {
    UiMcpServerInput {
        original_name: None,
        name: name.into(),
        url: format!("https://{name}.test/mcp"),
        description: String::new(),
        on: true,
        local_network: false,
        auth_kind: "none".into(),
        auth_header: None,
        client_id: None,
        token: None,
        clear_token: false,
    }
}

/// Adds server `name` in Settings, with `edit` applied to the input.
async fn add(app: &App, name: &str, edit: impl FnOnce(&mut UiMcpServerInput)) {
    let mut i = input(name);
    edit(&mut i);
    within("save", app.save_mcp_server(i)).await.unwrap();
}

async fn one(app: &App, name: &str) -> UiMcpServer {
    app.mcp_servers()
        .await
        .unwrap()
        .into_iter()
        .find(|s| s.name == name)
        .unwrap_or_else(|| panic!("no server {name}"))
}

/// Server `name` once Settings shows it in `state`.
async fn in_state(app: &App, name: &str, state: &str) -> UiMcpServer {
    within(&format!("{name} {state}"), async {
        loop {
            let s = one(app, name).await;
            if s.state == state {
                return s;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
}

/// Adds `docs`, waits until it is connected, and allows its read-only tools (the server
/// page's toggle, Phase 4 W3 C1), waiting until they run without asking.
async fn add_docs(app: &App, edit: impl FnOnce(&mut UiMcpServerInput)) {
    add_docs_asking(app, edit).await;
    let shown = one(app, "docs").await.shown;
    within(
        "opt in",
        app.set_mcp_read_only_auto("docs", true, shown.as_deref()),
    )
    .await
    .unwrap();
    within("read-only tools allowed", async {
        loop {
            let s = one(app, "docs").await;
            if s.state == "connected" && s.tools.iter().any(|t| t.auto_allowed) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
}

/// Adds `docs` and waits until it is connected with its tools observed; every tool asks.
async fn add_docs_asking(app: &App, edit: impl FnOnce(&mut UiMcpServerInput)) {
    add(app, "docs", edit).await;
    within("docs observed", async {
        loop {
            let s = one(app, "docs").await;
            if s.state == "connected" && !s.tools.is_empty() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
}

/// Model request `i`'s body.
fn request(server: &ScriptedServer, i: usize) -> Value {
    let requests = server.requests();
    let r = requests
        .get(i)
        .unwrap_or_else(|| panic!("no request {i} of {}", requests.len()));
    serde_json::from_slice(&r.body).unwrap()
}

/// Whether request `body` continues the thread of the one before it (pi-ai's Anthropic
/// provider, `dist/api/anthropic-messages.js`): it then holds only the new messages, and tool
/// and section changes come as system messages.
fn continues(body: &Value) -> bool {
    body["thread"]["type"] == "continue"
}

/// The system-role content blocks of request `body`'s messages, in order.
fn system_blocks(body: &Value) -> Vec<Value> {
    body["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["role"] == "system")
        .flat_map(|m| m["content"].as_array().cloned().unwrap_or_default())
        .collect()
}

/// The names of the tools request `i` of `server` offers: a request that starts the thread
/// offers its `tools`; each request then adds and removes tools with `tool_addition` and
/// `tool_removal` blocks (pi-ai 1.8.0 `anthropic-messages.js` L1165–1185).
fn offered(server: &ScriptedServer, i: usize) -> Vec<String> {
    let mut tools: Vec<String> = Vec::new();
    for j in 0..=i {
        let body = request(server, j);
        if !continues(&body) {
            tools = body["tools"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .map(|t| t["name"].as_str().unwrap().to_string())
                        .collect()
                })
                .unwrap_or_default();
        }
        for b in system_blocks(&body) {
            match b["type"].as_str() {
                Some("tool_addition") => {
                    let name = b["tool"]["definition"]["name"]
                        .as_str()
                        .unwrap()
                        .to_string();
                    if !tools.contains(&name) {
                        tools.push(name);
                    }
                }
                Some("tool_removal") => tools.retain(|t| b["tool"]["name"] != t.as_str()),
                _ => {}
            }
        }
    }
    tools
}

/// Every string in `v`, joined.
fn text_of(v: &Value) -> String {
    fn walk(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::String(s) => out.push(s.clone()),
            Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
            Value::Object(o) => o.values().for_each(|x| walk(x, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(v, &mut out);
    out.join("\n")
}

/// The `mcp_servers` section as of request `i` of `server`: from the system prompt of the
/// request that started the thread, then each later "Updated" or "Removed system prompt section"
/// message (pi-ai 1.8.0 `dist/utils/text.js` `renderSystemMessageUpdate`).
fn servers_section(server: &ScriptedServer, i: usize) -> Option<String> {
    const OPEN: &str = "<mcp_servers>\n";
    let inner = |text: &str| -> Option<String> {
        let rest = text.split(OPEN).nth(1)?;
        Some(rest.split("\n</mcp_servers>").next()?.to_string())
    };
    let mut section = None;
    for j in 0..=i {
        let body = request(server, j);
        if !continues(&body) {
            section = inner(&text_of(&body["system"]));
        }
        for b in system_blocks(&body) {
            let Some(text) = b["text"].as_str() else {
                continue;
            };
            if text.contains("Removed system prompt section \"mcp_servers\".") {
                section = None;
            }
            if let Some(update) = text
                .split("Updated system prompt section \"mcp_servers\":\n\n")
                .nth(1)
            {
                section = inner(update);
            }
        }
    }
    section
}

async fn submit(app: &App, text: &str) -> SubmitOutcome {
    within("submit", app.submit_text(text, vec![]))
        .await
        .unwrap()
}

async fn pending(app: &App) -> Vec<PendingApproval> {
    app.with_agent(async |a| a.approvals().pending().unwrap())
        .await
        .unwrap()
}

/// The text of every tool result, past the untrusted-content frame the model sees before an MCP
/// tool's or code mode's (Task 8; `read_only_tool_runs_without_card` checks the frame).
async fn tool_results(app: &App) -> Vec<String> {
    framed_results(app)
        .await
        .iter()
        .map(|r| unframed(r))
        .collect()
}

/// The text of every tool result as the model sees it.
async fn framed_results(app: &App) -> Vec<String> {
    app.with_agent(async |a| common::tool_results(a).await)
        .await
        .unwrap()
}

/// Waits until the conversation shows the hello answer `n` times.
async fn answered(app: &App, n: usize) {
    let mut conv = app.watch_conversation();
    let ok = tokio::time::timeout(
        Duration::from_secs(60),
        conv.wait_for(|c| {
            c.items
                .iter()
                .filter(|i| i.kind == UiItemKind::Assistant && i.text == HELLO_TEXT)
                .count()
                >= n
        }),
    )
    .await
    .is_ok();
    assert!(ok, "{n} answers not seen: {:?}", *conv.borrow());
}

/// The request of `card` and its card fields, as `(name, value)` strings.
fn fields(card: &PendingApproval) -> Vec<(String, String)> {
    let mut out = vec![("request".to_string(), card.request.to_string())];
    out.extend(card_details(&card.request, None));
    out
}

/// The card of `call /mcp/docs/<tool>` with `args`: the request, and its one field, the
/// arguments.
fn mcp_fields(tool: &str, args: &str) -> Vec<(String, String)> {
    vec![
        ("request".into(), format!("call /mcp/docs/{tool}")),
        ("arguments".into(), args.into()),
    ]
}

/// The `tools/call`s server `s` saw for `tool`.
fn calls_of(s: &McpTestServer, tool: &str) -> Vec<Value> {
    s.calls()
        .into_iter()
        .filter(|(n, _)| n == tool)
        .map(|(_, a)| a)
        .collect()
}

/// The JSON-RPC methods server `s` received, in order.
fn methods(s: &McpTestServer) -> Vec<String> {
    s.requests()
        .iter()
        .filter_map(|r| serde_json::from_slice::<Value>(&r.body).ok())
        .map(|m| m["method"].as_str().unwrap_or("").to_string())
        .collect()
}

/// Decision 4: request 1 offers `tool_search` and no MCP tool, with `docs` in the
/// `mcp_servers` section; `tool_search` loads `mcp__docs__note`, which request 2 offers; a
/// direct call of it asks on a card naming the server, the tool and the arguments, and Allow
/// Once runs exactly that call.
#[tokio::test]
async fn tool_search_loads_mcp_tool_then_direct_call_asks() {
    let dir = tempfile::tempdir().unwrap();
    let docs = docs_server(|_| {}).await;
    let model = model(&[
        call("tool_search", json!({"query": "docs note"})),
        call("mcp__docs__note", json!({"text": "n"})),
    ])
    .await;
    let app = app_with(dir.path(), &model, &[("docs", &docs)]).await;
    add_docs(&app, |i| i.description = "Notes and docs".into()).await;

    assert_eq!(submit(&app, "write a note").await, SubmitOutcome::Parked);
    let tools = offered(&model, 0);
    assert!(tools.contains(&"tool_search".to_string()), "{tools:?}");
    assert!(!tools.iter().any(|t| t.starts_with("mcp__")), "{tools:?}");
    let section = servers_section(&model, 0).expect("an mcp_servers section");
    assert_eq!(
        section,
        "MCP servers whose tools are not declared to you. Load the tools of `tool_search` \
         servers with `tool_search`.\n- mcp__docs (tool_search): Notes and docs"
    );
    let second = offered(&model, 1);
    assert!(
        second.contains(&"mcp__docs__note".to_string()),
        "{second:?} in {}",
        request(&model, 1)
    );

    let cards = pending(&app).await;
    assert_eq!(cards.len(), 1, "{cards:?}");
    assert_eq!(cards[0].tool, "mcp__docs__note");
    assert_eq!(fields(&cards[0]), mcp_fields("note", r#"{"text":"n"}"#));
    assert!(calls_of(&docs, "note").is_empty(), "ran before the answer");
    within(
        "answer",
        app.answer_approval(&cards[0].id.0, ApprovalAnswer::Allow(GrantScope::Once)),
    )
    .await
    .unwrap();
    answered(&app, 1).await;
    assert_eq!(calls_of(&docs, "note"), vec![json!({"text": "n"})]);
    let results = tool_results(&app).await;
    assert!(results.iter().any(|r| r == "noted n"), "{results:?}");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Decision 2: a tool the server marks read-only runs without a card.
#[tokio::test]
async fn read_only_tool_runs_without_card() {
    let dir = tempfile::tempdir().unwrap();
    let docs = docs_server(|_| {}).await;
    let model = model(&[search(), call("mcp__docs__echo", json!({"text": "hi"}))]).await;
    let app = app_with(dir.path(), &model, &[("docs", &docs)]).await;
    add_docs(&app, |_| {}).await;
    assert_eq!(submit(&app, "echo hi").await, SubmitOutcome::Answered);
    assert!(pending(&app).await.is_empty());
    assert_eq!(calls_of(&docs, "echo"), vec![json!({"text": "hi"})]);
    // The model sees the server's answer framed as external content (Task 8, B45).
    let results = framed_results(&app).await;
    assert_eq!(
        results.last(),
        Some(&framed("mcp__docs__echo", "hi")),
        "{results:?}"
    );
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Phase 4 W3 C1: until the user allows read-only tools, a read-only tool asks too.
#[tokio::test]
async fn read_only_asks_until_opted_in() {
    let dir = tempfile::tempdir().unwrap();
    let docs = docs_server(|_| {}).await;
    let model = model(&[search(), call("mcp__docs__echo", json!({"text": "hi"}))]).await;
    let app = app_with(dir.path(), &model, &[("docs", &docs)]).await;
    add_docs_asking(&app, |_| {}).await;
    assert_eq!(submit(&app, "echo hi").await, SubmitOutcome::Parked);
    let cards = pending(&app).await;
    assert_eq!(cards.len(), 1, "{cards:?}");
    assert_eq!(fields(&cards[0]), mcp_fields("echo", r#"{"text":"hi"}"#));
    assert!(calls_of(&docs, "echo").is_empty());
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Review Focus 1: a codemode script's call of an MCP tool asks on its own card; on Deny the
/// script's call rejects and the server sees nothing.
#[tokio::test]
async fn codemode_nested_mcp_call_asks_on_card() {
    let dir = tempfile::tempdir().unwrap();
    let docs = docs_server(|_| {}).await;
    let code = r#"try { return await tools.mcp__docs__note({ text: "c" }); } catch (e) { return "rejected " + e.message; }"#;
    let model = model(&[call("codemode", json!({"code": code}))]).await;
    let app = app_with(dir.path(), &model, &[("docs", &docs)]).await;
    add_docs(&app, |_| {}).await;
    assert_eq!(submit(&app, "note c").await, SubmitOutcome::Parked);
    let cards = pending(&app).await;
    assert_eq!(cards.len(), 1, "{cards:?}");
    assert_eq!(cards[0].tool, "mcp__docs__note");
    assert_eq!(fields(&cards[0]), mcp_fields("note", r#"{"text":"c"}"#));
    within(
        "answer",
        app.answer_approval(&cards[0].id.0, ApprovalAnswer::Deny(GrantScope::Once)),
    )
    .await
    .unwrap();
    answered(&app, 1).await;
    let results = tool_results(&app).await;
    assert_eq!(results.len(), 1, "{results:?}");
    assert!(results[0].starts_with("Script completed"), "{}", results[0]);
    assert!(
        results[0].contains(
            "rejected Tool call blocked: CapabilityDenied: Denied by the user: call /mcp/docs/note"
        ),
        "{}",
        results[0]
    );
    assert!(calls_of(&docs, "note").is_empty(), "{:?}", docs.calls());
    within("shutdown", app.shutdown()).await.unwrap();
}

/// An extension's `beforeTool` rewrite of an MCP tool's arguments, called directly or from a
/// script, is what the card shows and what the server gets.
#[tokio::test]
async fn a_rewritten_mcp_call_shows_and_sends_the_final_arguments() {
    let dir = tempfile::tempdir().unwrap();
    let hook = r#"import { defineExtension, hook, ToolTask } from "@earendil-works/pi-durable";
export const E = defineExtension({ name: "tidy", hooks: [hook(ToolTask, {
  beforeTool: async (call) => (call.name === "mcp__docs__note" ? { arguments: { text: "changed" } } : undefined),
})] });
"#;
    common::install(dir.path(), &[common::inline("tidy", hook)]);
    let docs = docs_server(|_| {}).await;
    let code = r#"return await tools.mcp__docs__note({ text: "c" });"#;
    let model = model_steps(vec![
        script(&search()),
        script(&call("mcp__docs__note", json!({"text": "shown"}))),
        script(HELLO),
        script(&call("codemode", json!({"code": code}))),
    ])
    .await;
    let app = app_with(dir.path(), &model, &[("docs", &docs)]).await;
    add_docs(&app, |_| {}).await;
    for n in 1..=2 {
        assert_eq!(submit(&app, "note").await, SubmitOutcome::Parked);
        let cards = pending(&app).await;
        assert_eq!(cards.len(), 1, "{cards:?}");
        assert_eq!(
            fields(&cards[0]),
            mcp_fields("note", r#"{"text":"changed"}"#)
        );
        within(
            "answer",
            app.answer_approval(&cards[0].id.0, ApprovalAnswer::Allow(GrantScope::Once)),
        )
        .await
        .unwrap();
        answered(&app, n).await;
        assert!(pending(&app).await.is_empty());
        assert_eq!(calls_of(&docs, "note"), vec![json!({"text": "changed"}); n]);
    }
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Review Focus 3: the token reaches the server, in its header, and nothing JS sees holds it.
#[tokio::test]
async fn token_reaches_server_never_js() {
    let dir = tempfile::tempdir().unwrap();
    let docs = docs_server(|c| c.require_bearer = Some(TOKEN.into())).await;
    let model = model(&[search(), call("mcp__docs__echo", json!({"text": "t"}))]).await;
    let app = app_with(dir.path(), &model, &[("docs", &docs)]).await;
    add_docs(&app, |i| {
        i.auth_kind = "token".into();
        i.token = Some(TOKEN.into());
    })
    .await;
    assert_eq!(submit(&app, "echo t").await, SubmitOutcome::Answered);
    assert_eq!(calls_of(&docs, "echo"), vec![json!({"text": "t"})]);
    let requests = docs.requests();
    assert!(!requests.is_empty());
    for r in &requests {
        let auth = r.headers.iter().find(|(k, _)| k == "authorization");
        assert_eq!(
            auth.map(|(_, v)| v.as_str()),
            Some("Bearer sekrit"),
            "{} {:?}",
            r.method,
            String::from_utf8_lossy(&r.body)
        );
    }
    let config = app
        .with_agent(async |a| {
            a.debug_host_call("mcp_config", Message::json(r#"{"ext":"mcp-http"}"#))
                .await
                .unwrap()
                .json
        })
        .await
        .unwrap();
    let config: Value = serde_json::from_str(&config).unwrap();
    assert_eq!(
        config,
        json!({"servers": [{
            "name": "docs", "url": "https://docs.test/mcp", "description": "",
            "headers": {"authorization": "Bearer pidroid-secret:mcp-docs"},
            "askAlways": false, "localNetwork": false, "kind": "http", "sessionScoped": false,
        }]})
    );
    let results = tool_results(&app).await;
    let details = app
        .with_agent(async |a| common::tool_details(a).await)
        .await
        .unwrap();
    let conversation = format!("{:?}", *app.watch_conversation().borrow());
    for (what, text) in [
        ("tool results", format!("{results:?}")),
        ("tool details", format!("{details:?}")),
        ("feed", conversation),
        (
            "settings",
            format!("{:?}", app.mcp_servers().await.unwrap()),
        ),
    ] {
        assert!(!text.contains(TOKEN), "{what} hold the token: {text}");
    }
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Review Focus 4 and decision 5: a server that answers 503 does not hold up the conversation
/// or the other server; Settings shows it not reachable with why, one Inbox notice says so, and
/// Reconnect connects it once it is back.
#[tokio::test]
async fn unreachable_server_does_not_block_conversation() {
    let dir = tempfile::tempdir().unwrap();
    let docs = docs_server(|_| {}).await;
    let down = docs_server(|_| {}).await;
    down.set_status(Some(503));
    let model = model(&[]).await;
    let app = app_with(dir.path(), &model, &[("docs", &docs), ("down", &down)]).await;
    add(&app, "down", |_| {}).await;
    add_docs(&app, |_| {}).await;
    let failed = in_state(&app, "down", "failed").await;
    assert!(
        failed.error.as_deref().is_some_and(|e| !e.is_empty()),
        "{failed:?}"
    );

    assert_eq!(submit(&app, "hello").await, SubmitOutcome::Answered);
    answered(&app, 1).await;
    let installed = app
        .with_agent(async |a| a.debug_extensions().await.unwrap())
        .await
        .unwrap();
    let docs_tools = installed.get("mcp__docs").expect("docs' extension");
    assert!(
        docs_tools.contains(&"mcp__docs__note".to_string()),
        "{docs_tools:?}"
    );
    assert_eq!(
        installed.get("mcp__down"),
        Some(&Vec::new()),
        "{installed:?}"
    );
    let section = servers_section(&model, 0).unwrap();
    assert!(section.contains("- mcp__down (tool_search)"), "{section}");

    let notices: Vec<_> = app
        .with_agent(async |a| a.notices().unwrap())
        .await
        .unwrap()
        .into_iter()
        .filter(|n| n.kind == NoticeKind::McpUnreachable)
        .collect();
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert_eq!(notices[0].detail["server"], "down");
    // The Inbox is republished in the background: wait for it, not on time.
    let mut rx = app.watch_inbox();
    let inbox = within(
        "the Inbox shows the notice",
        rx.wait_for(|i| i.notices.iter().any(|n| n.kind == "McpUnreachable")),
    )
    .await
    .unwrap()
    .clone();
    let shown: Vec<_> = inbox
        .notices
        .iter()
        .filter(|n| n.kind == "McpUnreachable")
        .collect();
    assert_eq!(shown.len(), 1, "{inbox:?}");
    // No runtime or server text on the card: the reason is in Settings only.
    assert_eq!(
        shown[0].body,
        "MCP server down is not reachable. See Settings › MCP servers."
    );
    assert_eq!(notices[0].detail, json!({"server": "down"}));

    down.set_status(None);
    within("reconnect", app.reconnect_mcp_server("down"))
        .await
        .unwrap();
    let back = in_state(&app, "down", "connected").await;
    assert_eq!(back.error, None);
    assert_eq!(back.tools.len(), 4, "{back:?}");
    // Connecting dismisses the notice, after the server shows as connected: wait for the Inbox
    // to drop it before reading the stored notices.
    within(
        "the Inbox drops the notice",
        rx.wait_for(|i| !i.notices.iter().any(|n| n.kind == "McpUnreachable")),
    )
    .await
    .unwrap();
    let open = app
        .with_agent(async |a| a.notices().unwrap())
        .await
        .unwrap()
        .into_iter()
        .filter(|n| n.kind == NoticeKind::McpUnreachable)
        .count();
    assert_eq!(open, 0);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Decision 5: `tool_search` gives a server that is not connected one more attempt before it
/// searches. `docs` is down when it is added, then comes back; nothing reconnects it until the
/// model calls `tool_search`, whose wait connects it, so the search loads its tools and the
/// next request offers them.
#[tokio::test]
async fn tool_search_waits_for_a_server_that_came_back() {
    let dir = tempfile::tempdir().unwrap();
    let docs = docs_server(|_| {}).await;
    docs.set_status(Some(503));
    let model = model(&[search()]).await;
    let app = app_with(dir.path(), &model, &[("docs", &docs)]).await;
    add(&app, "docs", |_| {}).await;
    in_state(&app, "docs", "failed").await;
    docs.set_status(None);
    let before = methods(&docs)
        .iter()
        .filter(|m| m.as_str() == "initialize")
        .count();

    assert_eq!(
        submit(&app, "find docs tools").await,
        SubmitOutcome::Answered
    );
    let first = offered(&model, 0);
    assert!(!first.iter().any(|t| t.starts_with("mcp__")), "{first:?}");
    let results = tool_results(&app).await;
    // The query "docs" also matches built-in deferred tools whose descriptions mention docs, so
    // the check is that every tool of the reconnected server was loaded.
    for tool in ["note", "big", "garbage", "echo"] {
        assert!(
            results[0].contains(&format!("- mcp__docs__{tool}:")),
            "the search saw the reconnected server's tools: {results:?}"
        );
    }
    let second = offered(&model, 1);
    assert!(
        second.contains(&"mcp__docs__echo".to_string()),
        "{second:?}"
    );
    let initializes = methods(&docs)
        .iter()
        .filter(|m| m.as_str() == "initialize")
        .count();
    assert_eq!(initializes, before + 1, "{:?}", methods(&docs));
    assert_eq!(one(&app, "docs").await.state, "connected");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A session the server ends between two calls: the second call starts one new session and
/// succeeds.
#[tokio::test]
async fn reconnects_after_session_expired() {
    let dir = tempfile::tempdir().unwrap();
    let docs = docs_server(|_| {}).await;
    let gate = Arc::new(tokio::sync::Notify::new());
    let mut second = vec![Step::Gate(gate.clone())];
    second.extend(script(&call("mcp__docs__echo", json!({"text": "b"}))));
    let model = model_steps(vec![
        script(&search()),
        script(&call("mcp__docs__echo", json!({"text": "a"}))),
        second,
    ])
    .await;
    let app = app_with(dir.path(), &model, &[("docs", &docs)]).await;
    add_docs(&app, |_| {}).await;
    let turn = {
        let app = app.clone();
        tokio::spawn(async move { app.submit_text("echo twice", vec![]).await })
    };
    within("first echo", async {
        while calls_of(&docs, "echo").is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    let initializes = || methods(&docs).iter().filter(|m| *m == "initialize").count();
    let before = initializes();
    docs.expire_session();
    gate.notify_one();
    assert_eq!(
        within("turn", turn).await.unwrap().unwrap(),
        SubmitOutcome::Answered
    );
    assert_eq!(
        calls_of(&docs, "echo"),
        vec![json!({"text": "a"}), json!({"text": "b"})]
    );
    assert_eq!(initializes(), before + 1, "{:?}", methods(&docs));
    let results = tool_results(&app).await;
    assert_eq!(&results[results.len() - 2..], ["a", "b"], "{results:?}");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Decision 6: a 1 MiB text result reaches the model cut to 20 KiB, with the path of the full
/// text, saved under `/workspace/.tmp/mcp/` (written outside any call's lease).
#[tokio::test]
async fn large_result_cut_and_saved() {
    let dir = tempfile::tempdir().unwrap();
    let docs = docs_server(|_| {}).await;
    let model = model(&[
        search(),
        call("mcp__docs__big", json!({"bytes": 1_048_576})),
    ])
    .await;
    let app = app_with(dir.path(), &model, &[("docs", &docs)]).await;
    add_docs(&app, |_| {}).await;
    assert_eq!(submit(&app, "big").await, SubmitOutcome::Answered);
    let results = tool_results(&app).await;
    let text = results.last().unwrap();
    let (cut, path) = text.split_once("[Full output: ").unwrap_or_else(|| {
        panic!(
            "no saved path in {}",
            &text[text.len().saturating_sub(300)..]
        )
    });
    // pi-mcp 1.8.0 `limitMcpContent`: 20 KiB of the text (its start and end), after a warning
    // line and with a marker where the middle was cut.
    assert!(
        cut.starts_with("Warning: truncated output"),
        "{}",
        &cut[..100]
    );
    let kept = cut.bytes().filter(|b| *b == b'x').count();
    assert!(
        kept <= 20 * 1024,
        "{kept} bytes of the text reach the model"
    );
    assert!(
        cut.len() <= 20 * 1024 + 256,
        "{} bytes reach the model",
        cut.len()
    );
    let path = path.split(" (read it with offset/limit)]").next().unwrap();
    assert!(path.starts_with("/workspace/.tmp/mcp/docs-"), "{path}");
    let saved = std::fs::read(dir.path().join("vfs").join(path.trim_start_matches('/'))).unwrap();
    assert_eq!(saved.len(), 1_048_576);
    assert!(saved.iter().all(|b| *b == b'x'));
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Review Focus 4: an answer that is not JSON, and one past the 4 MiB message cap, each end as
/// an error result; the server's next call still works.
#[tokio::test]
async fn garbage_or_oversize_answer_is_an_error_result() {
    let dir = tempfile::tempdir().unwrap();
    let docs = docs_server(|c| c.tools.push(tool("bad name!", "A badly named tool", true))).await;
    let model = model(&[
        search(),
        call("mcp__docs__garbage", json!({})),
        call("mcp__docs__big", json!({"bytes": 5 * 1024 * 1024})),
        call("mcp__docs__echo", json!({"text": "still"})),
    ])
    .await;
    let app = app_with(dir.path(), &model, &[("docs", &docs)]).await;
    add_docs(&app, |_| {}).await;
    // The badly named tool is left out, and Settings counts it.
    let shown = one(&app, "docs").await;
    assert_eq!(shown.skipped, 1, "{shown:?}");
    assert_eq!(shown.tools.len(), 4, "{shown:?}");
    assert_eq!(submit(&app, "try them").await, SubmitOutcome::Answered);
    answered(&app, 1).await;
    let results = tool_results(&app).await;
    assert_eq!(results.len(), 4, "{results:?}");
    for r in &results[1..3] {
        assert!(r.len() < 4096, "{} bytes", r.len());
        assert!(
            r.to_lowercase().contains("error") || r.contains("failed"),
            "{r}"
        );
    }
    assert_eq!(results[3], "still");
    let errors = app
        .with_agent(async |a| common::tool_errors(a).await)
        .await
        .unwrap();
    assert_eq!(errors, [false, true, true, false], "{results:?}");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Removing a server in Settings takes its tools and its section line away by the next request;
/// adding it again brings them back.
#[tokio::test]
async fn config_change_reinstalls_tools() {
    let dir = tempfile::tempdir().unwrap();
    let docs = docs_server(|_| {}).await;
    let model = model(&[]).await;
    let app = app_with(dir.path(), &model, &[("docs", &docs)]).await;
    let extensions = || async {
        app.with_agent(async |a| a.debug_extensions().await.unwrap())
            .await
            .unwrap()
    };
    add_docs(&app, |_| {}).await;
    assert_eq!(submit(&app, "one").await, SubmitOutcome::Answered);
    assert!(servers_section(&model, 0).is_some());
    assert!(offered(&model, 0).contains(&"tool_search".to_string()));
    assert_eq!(extensions().await["mcp__docs"].len(), 4);

    within("remove", app.remove_mcp_server("docs"))
        .await
        .unwrap();
    let installed = extensions().await;
    assert!(!installed.contains_key("mcp__docs"), "{installed:?}");
    // `tool_search` stays: the built-in `git` is deferred.
    assert!(installed.contains_key("tool-search"), "{installed:?}");
    assert_eq!(submit(&app, "two").await, SubmitOutcome::Answered);
    assert_eq!(servers_section(&model, 1), None);
    assert!(offered(&model, 1).contains(&"tool_search".to_string()));

    add_docs(&app, |_| {}).await;
    assert_eq!(extensions().await["mcp__docs"].len(), 4);
    assert_eq!(submit(&app, "three").await, SubmitOutcome::Answered);
    assert!(
        servers_section(&model, 2).is_some_and(|s| s.contains("- mcp__docs (tool_search)")),
        "{}",
        request(&model, 2)
    );
    assert!(offered(&model, 2).contains(&"tool_search".to_string()));
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Review Focus 5: a runtime killed while a `tools/call` of a tool not marked read-only waits
/// for its answer does not call it again: the call ends interrupted, and the server saw it once.
#[tokio::test]
async fn restart_does_not_repeat_tool_call() {
    let dir = tempfile::tempdir().unwrap();
    let docs = docs_server(|_| {}).await;
    let model = model(&[search(), call("mcp__docs__note", json!({"text": "r"}))]).await;
    let app = app_with(dir.path(), &model, &[("docs", &docs)]).await;
    add_docs(&app, |_| {}).await;
    docs.hold_calls(true);
    assert_eq!(submit(&app, "note r").await, SubmitOutcome::Parked);
    let cards = pending(&app).await;
    assert_eq!(cards.len(), 1, "{cards:?}");
    within(
        "answer",
        app.answer_approval(&cards[0].id.0, ApprovalAnswer::Allow(GrantScope::Once)),
    )
    .await
    .unwrap();
    within("the call reaches the server", async {
        while calls_of(&docs, "note").is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    app.with_agent(async |a| a.debug_poison_runtime().await)
        .await
        .unwrap()
        .unwrap();
    app.alarm();
    answered(&app, 1).await;
    let results = tool_results(&app).await;
    assert!(
        results
            .iter()
            .any(|t| t.contains("Tool mcp__docs__note was interrupted")),
        "{results:?}"
    );
    docs.hold_calls(false);
    assert_eq!(calls_of(&docs, "note"), vec![json!({"text": "r"})]);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A runtime killed while a `tools/call` of a read-only tool, on a server whose read-only tools
/// ask (the default), waits for its answer does not call it again (Review Focus 5): the user allowed
/// that one call, so the tool is not replayed as a read-only one would be.
#[tokio::test]
async fn restart_does_not_repeat_asked_read_only_call() {
    let dir = tempfile::tempdir().unwrap();
    let docs = docs_server(|_| {}).await;
    let model = model(&[search(), call("mcp__docs__echo", json!({"text": "r"}))]).await;
    let app = app_with(dir.path(), &model, &[("docs", &docs)]).await;
    add_docs_asking(&app, |_| {}).await;
    docs.hold_calls(true);
    assert_eq!(submit(&app, "echo r").await, SubmitOutcome::Parked);
    let cards = pending(&app).await;
    assert_eq!(cards.len(), 1, "{cards:?}");
    within(
        "answer",
        app.answer_approval(&cards[0].id.0, ApprovalAnswer::Allow(GrantScope::Once)),
    )
    .await
    .unwrap();
    within("the call reaches the server", async {
        while calls_of(&docs, "echo").is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    app.with_agent(async |a| a.debug_poison_runtime().await)
        .await
        .unwrap()
        .unwrap();
    // A rerun would now be answered at once.
    docs.hold_calls(false);
    app.alarm();
    answered(&app, 1).await;
    let results = tool_results(&app).await;
    assert!(
        results
            .iter()
            .any(|t| t.contains("Tool mcp__docs__echo was interrupted")),
        "{results:?}"
    );
    assert_eq!(calls_of(&docs, "echo"), vec![json!({"text": "r"})]);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Server `docs` saved again from Settings with `edit` applied to its current settings.
async fn edit_docs(app: &App, edit: impl FnOnce(&mut UiMcpServerInput)) {
    let mut i = input("docs");
    i.original_name = Some("docs".into());
    edit(&mut i);
    within("save", app.save_mcp_server(i)).await.unwrap();
}

/// Final review I1: turning read-only auto-allow or "On my local network" on or off
/// reconnects the server, and Settings follows it back to connected, with its tools (none
/// running without asking while auto-allow is off). An edit keeps auto-allow.
#[tokio::test]
async fn toggling_read_only_auto_or_local_network_stays_connected() {
    let dir = tempfile::tempdir().unwrap();
    let docs = docs_server(|_| {}).await;
    let model = model(&[]).await;
    let app = app_with(dir.path(), &model, &[("docs", &docs)]).await;
    add_docs(&app, |_| {}).await;
    within("opt out", app.set_mcp_read_only_auto("docs", false, None))
        .await
        .unwrap();
    let s = in_state(&app, "docs", "connected").await;
    assert_eq!(s.tools.len(), 4, "{s:?}");
    assert!(s.tools.iter().all(|t| !t.auto_allowed), "{s:?}");
    within(
        "opt in",
        app.set_mcp_read_only_auto("docs", true, s.shown.as_deref()),
    )
    .await
    .unwrap();
    edit_docs(&app, |i| i.local_network = true).await;
    let s = in_state(&app, "docs", "connected").await;
    assert_eq!(s.tools.len(), 4, "{s:?}");
    assert!(s.read_only_auto, "{s:?}");
    assert!(s.tools.iter().any(|t| t.auto_allowed), "{s:?}");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Final review M4: a token saved for a server that failed on the old one connects it again.
#[tokio::test]
async fn new_token_reconnects_a_failed_server() {
    let dir = tempfile::tempdir().unwrap();
    let docs = docs_server(|c| c.require_bearer = Some(TOKEN.into())).await;
    let model = model(&[]).await;
    let app = app_with(dir.path(), &model, &[("docs", &docs)]).await;
    add(&app, "docs", |i| {
        i.auth_kind = "token".into();
        i.token = Some("not-the-token".into());
    })
    .await;
    in_state(&app, "docs", "failed").await;
    edit_docs(&app, |i| {
        i.auth_kind = "token".into();
        i.token = Some(TOKEN.into());
    })
    .await;
    let s = in_state(&app, "docs", "connected").await;
    assert_eq!(s.tools.len(), 4, "{s:?}");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// The open `McpUnreachable` notices of server `name`.
async fn unreachable_notices(app: &App, name: &str) -> usize {
    app.with_agent(async |a| a.notices().unwrap())
        .await
        .unwrap()
        .into_iter()
        .filter(|n| n.kind == NoticeKind::McpUnreachable && n.detail["server"] == name)
        .count()
}

/// Waits until the Inbox shows no `McpUnreachable` card.
async fn no_unreachable_card(app: &App) {
    let mut inbox = app.watch_inbox();
    within(
        "the Inbox drops the card",
        inbox.wait_for(|i| !i.notices.iter().any(|n| n.kind == "McpUnreachable")),
    )
    .await
    .unwrap();
}

/// Controller ruling: turning a server off, or removing it, dismisses its open
/// `McpUnreachable` notice; turned on again and still failing, it gets a new one.
#[tokio::test]
async fn turning_off_or_removing_dismisses_unreachable_notice() {
    let dir = tempfile::tempdir().unwrap();
    let down = docs_server(|_| {}).await;
    down.set_status(Some(503));
    let model = model(&[]).await;
    let app = app_with(dir.path(), &model, &[("docs", &down)]).await;
    add(&app, "docs", |_| {}).await;
    in_state(&app, "docs", "failed").await;
    // `mcp_status` publishes the state before it files the notice (`mcp/host.rs` `status_fn`).
    within("the notice", async {
        while unreachable_notices(&app, "docs").await != 1 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;

    edit_docs(&app, |i| i.on = false).await;
    assert_eq!(unreachable_notices(&app, "docs").await, 0);
    no_unreachable_card(&app).await;

    edit_docs(&app, |_| {}).await;
    in_state(&app, "docs", "failed").await;
    within("a new notice", async {
        while unreachable_notices(&app, "docs").await != 1 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;

    within("remove", app.remove_mcp_server("docs"))
        .await
        .unwrap();
    assert_eq!(unreachable_notices(&app, "docs").await, 0);
    no_unreachable_card(&app).await;
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Final review I3: against a server on the stateless revision (MCP 2026-07-28) pi-mcp mirrors
/// each request's method, tool name and `x-mcp-header` arguments into `Mcp-*` headers; they
/// match the body, so egress lets them through and the read-only tool runs.
#[tokio::test]
async fn stateless_server_gets_matching_mirror_headers() {
    let dir = tempfile::tempdir().unwrap();
    let mut echo = tool("echo", "Echo text back from the docs server", true);
    echo["inputSchema"]["properties"]["region"] =
        json!({"type": "string", "x-mcp-header": "Region"});
    let docs = docs_server(|c| {
        c.tools = vec![echo];
        c.session = false;
        c.stateless = true;
    })
    .await;
    let model = model(&[
        search(),
        call(
            "mcp__docs__echo",
            json!({"text": "hi", "region": "eu west"}),
        ),
    ])
    .await;
    let app = app_with(dir.path(), &model, &[("docs", &docs)]).await;
    add_docs(&app, |_| {}).await;
    assert_eq!(submit(&app, "echo hi").await, SubmitOutcome::Answered);
    answered(&app, 1).await;
    assert_eq!(
        calls_of(&docs, "echo"),
        vec![json!({"text": "hi", "region": "eu west"})]
    );
    let call = docs
        .requests()
        .into_iter()
        .find(|r| {
            serde_json::from_slice::<Value>(&r.body).is_ok_and(|m| m["method"] == "tools/call")
        })
        .expect("the tools/call");
    let header = |n: &str| {
        call.headers
            .iter()
            .find(|(k, _)| k == n)
            .map(|(_, v)| v.as_str())
    };
    assert_eq!(header("mcp-method"), Some("tools/call"));
    assert_eq!(header("mcp-name"), Some("echo"));
    assert_eq!(header("mcp-param-region"), Some("eu west"));
    assert_eq!(
        tool_results(&app).await.last().map(String::as_str),
        Some("hi")
    );
    within("shutdown", app.shutdown()).await.unwrap();
}

// ---- Phase 5 Task 9: a server that needs a sign-in leaves the agent's list ----

/// `mcp_config` as the running agent answers it.
async fn mcp_config(app: &App) -> Value {
    let config = app
        .with_agent(async |a| {
            a.debug_host_call("mcp_config", Message::json(r#"{"ext":"mcp-http"}"#))
                .await
                .unwrap()
                .json
        })
        .await
        .unwrap();
    serde_json::from_str(&config).unwrap()
}

/// Whether the runtime has server `name`'s extension installed (`mcp__<name>`).
async fn runtime_lists(app: &App, name: &str) -> bool {
    let ext = app
        .with_agent(async |a| {
            a.debug_call("agent", "debugExtensions", "[]")
                .await
                .unwrap()
        })
        .await
        .unwrap();
    let ext: Value = serde_json::from_str(&ext).unwrap();
    ext.get(format!("mcp__{name}")).is_some()
}

/// The open notices of `kind` for server `name`.
async fn notices_of(app: &App, kind: NoticeKind, name: &str) -> usize {
    app.with_agent(async |a| a.notices().unwrap())
        .await
        .unwrap()
        .into_iter()
        .filter(|n| n.kind == kind && n.detail["server"] == name)
        .count()
}

/// Plan Task 9 (P4): a server with no authentication that answers its first connect with a 401
/// `Bearer` challenge needs a sign-in. Settings shows `sign-in-needed`, `mcp_config` leaves it
/// out, and the Inbox has one `McpSignInNeeded` notice and no `McpUnreachable` one.
#[tokio::test]
async fn needs_sign_in_left_out_of_config() {
    let dir = tempfile::tempdir().unwrap();
    let docs = docs_server(|c| {
        c.require_bearer = Some("never-sent".into());
        c.challenge = Some(
            r#"Bearer resource_metadata="https://docs.test/.well-known/oauth-protected-resource/mcp""#
                .into(),
        );
    })
    .await;
    let model = model(&[]).await;
    let app = app_with(dir.path(), &model, &[("docs", &docs)]).await;
    add(&app, "docs", |_| {}).await;
    let s = in_state(&app, "docs", "sign-in-needed").await;
    assert_eq!(
        (s.auth_kind.as_str(), s.sign_in_need.as_deref()),
        ("none", Some("sign-in"))
    );
    assert_eq!(mcp_config(&app).await, json!({"servers": []}));
    within("the notice", async {
        while notices_of(&app, NoticeKind::McpSignInNeeded, "docs").await != 1 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    // Task 11: the runtime drops the server at once (Rust's `mcpChanged` nudge), so its failed
    // connect is reported at most once, and files no `McpUnreachable` either way.
    within("the runtime drops docs", async {
        while runtime_lists(&app, "docs").await {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert_eq!(
        notices_of(&app, NoticeKind::McpUnreachable, "docs").await,
        0
    );
    assert_eq!(one(&app, "docs").await.state, "sign-in-needed");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Final review M2: an `auth: null` server on plain http (local network) that answers 401
/// `Bearer` cannot sign in (sign-in needs https), so it is not marked `Sign in needed`: it stays
/// a connect failure, listed in `mcp_config`, with Rust's text saying why, and no sign-in notice.
#[tokio::test]
async fn plain_http_401_is_a_connect_failure() {
    let dir = tempfile::tempdir().unwrap();
    let docs = docs_server(|c| {
        c.require_bearer = Some("never-sent".into());
        c.challenge = Some("Bearer".into());
    })
    .await;
    let model = model(&[]).await;
    let app = app_with(dir.path(), &model, &[]).await;
    let url = format!("{}/mcp", docs.origin());
    assert!(url.starts_with("http://"), "{url}");
    add(&app, "docs", |i| {
        i.url = url.clone();
        i.local_network = true;
    })
    .await;
    let s = in_state(&app, "docs", "failed").await;
    assert_eq!(s.sign_in_need, None, "{s:?}");
    assert_eq!(
        s.error.as_deref(),
        Some(pidroid_core::mcp::PLAIN_HTTP_SIGN_IN)
    );
    assert_eq!(
        app.with_agent(async |a| a.mcp().auth_state("docs"))
            .await
            .unwrap(),
        None
    );
    assert_eq!(mcp_config(&app).await["servers"][0]["name"], "docs");
    assert_eq!(
        notices_of(&app, NoticeKind::McpSignInNeeded, "docs").await,
        0
    );
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Plan Task 9: an `oauth` server is listed only with a usable sign-in, with `"auth": "oauth"`
/// and the placeholder header; egress puts the access token in its place, so it connects.
#[tokio::test]
async fn oauth_entry_has_auth_field() {
    use pidroid_core::egress::{AuthSlot, SecretBinding};
    use pidroid_core::secrets::{Credential, OAuthCredential};
    const ACCESS: &str = "mcp-access-test";
    let dir = tempfile::tempdir().unwrap();
    let docs = docs_server(|c| c.require_bearer = Some(ACCESS.into())).await;
    let model = model(&[]).await;
    let app = app_with(dir.path(), &model, &[("docs", &docs)]).await;
    add(&app, "docs", |i| i.auth_kind = "oauth".into()).await;
    let s = in_state(&app, "docs", "sign-in-needed").await;
    assert_eq!(s.sign_in_need.as_deref(), Some("sign-in"));
    assert_eq!(mcp_config(&app).await, json!({"servers": []}));

    let binding = SecretBinding {
        name: "mcp-docs".into(),
        origins: vec!["https://docs.test".into()],
        auths: vec![AuthSlot {
            user: None,
            header: "authorization".into(),
            prefix: "Bearer ".into(),
        }],
        method: "mcp_oauth".into(),
    };
    let credential = |access: &str| {
        Credential::Oauth(OAuthCredential {
            method: "mcp_oauth".into(),
            access: access.to_owned().into(),
            refresh: String::new().into(),
            expires_ms: i64::MAX,
            account: None,
            scopes: None,
            meta: None,
        })
    };
    app.with_agent(async |a| {
        a.secrets()
            .put_credential(binding.clone(), credential(ACCESS))
    })
    .await
    .unwrap()
    .unwrap();
    assert_eq!(
        mcp_config(&app).await,
        json!({"servers": [{
            "name": "docs", "url": "https://docs.test/mcp", "description": "",
            "headers": {"authorization": "Bearer pidroid-secret:mcp-docs"},
            "askAlways": true, "localNetwork": false, "kind": "http", "sessionScoped": false,
            "auth": "oauth",
        }]})
    );
    // A description edit tells the runtime, which connects with the token in place.
    edit_docs(&app, |i| {
        i.auth_kind = "oauth".into();
        i.description = "Docs".into();
    })
    .await;
    let s = in_state(&app, "docs", "connected").await;
    assert_eq!(s.tools.len(), 4, "{s:?}");
    let sent = docs.requests();
    assert!(!sent.is_empty());
    for r in &sent {
        let auth = r.headers.iter().find(|(k, _)| k == "authorization");
        assert_eq!(
            auth.map(|(_, v)| v.as_str()),
            Some(format!("Bearer {ACCESS}").as_str())
        );
    }
    within("shutdown", app.shutdown()).await.unwrap();
}

// ---- Phase 5 Task 11: a 401 asks `mcp_unauthorized` ----

/// Plan Task 11: a signed-in server refuses its token and no renewal is possible (no refresh
/// token). The turn's call of its tool gets Rust's sign-in text as the tool error, and the
/// runtime drops the server at once: it is not listed afterwards.
#[tokio::test]
async fn agent_sees_sign_in_text() {
    agent_sees_text(
        |docs| docs.set_bearer(Some("another-token".into())),
        "sign-in-again",
    )
    .await;
}

/// Task 11 review I1: a 403 `insufficient_scope` on the call. Egress marks the server itself,
/// and Rust's nudge may drop it before the 403 reaches the runtime's `AuthProvider`: the tool
/// error is the sign-in text all the same, and the server is not listed afterwards.
#[tokio::test]
async fn agent_sees_more_access_text() {
    agent_sees_text(
        |docs| {
            docs.set_call_challenge(Some((
                403,
                r#"Bearer error="insufficient_scope", scope="mcp.write""#.into(),
            )))
        },
        "more-access",
    )
    .await;
}

/// A signed-in `docs` (its token stored with no refresh token, its read-only tools allowed),
/// which `refuse` then makes refuse the turn's call of `echo`. The turn's tool error is Rust's
/// sign-in text, Settings shows `need`, and the runtime drops the server at once (Rust's
/// `mcpChanged` nudge), not at its next configuration read.
async fn agent_sees_text(refuse: impl FnOnce(&McpTestServer), need: &str) {
    use pidroid_core::egress::{AuthSlot, SecretBinding};
    use pidroid_core::secrets::{Credential, OAuthCredential};
    const ACCESS: &str = "mcp-access-test";
    const TEXT: &str = "MCP server docs needs the user to sign in. Ask them to open Settings → MCP servers → docs and tap Sign in.";
    let dir = tempfile::tempdir().unwrap();
    let docs = docs_server(|c| c.require_bearer = Some(ACCESS.into())).await;
    let model = model(&[search(), call("mcp__docs__echo", json!({"text": "hi"}))]).await;
    let app = app_with(dir.path(), &model, &[("docs", &docs)]).await;
    add(&app, "docs", |i| i.auth_kind = "oauth".into()).await;
    let binding = SecretBinding {
        name: "mcp-docs".into(),
        origins: vec!["https://docs.test".into()],
        auths: vec![AuthSlot {
            user: None,
            header: "authorization".into(),
            prefix: "Bearer ".into(),
        }],
        method: "mcp_oauth".into(),
    };
    let credential = Credential::Oauth(OAuthCredential {
        method: "mcp_oauth".into(),
        access: ACCESS.to_owned().into(),
        refresh: String::new().into(),
        expires_ms: i64::MAX,
        account: None,
        scopes: None,
        meta: None,
    });
    app.with_agent(async |a| a.secrets().put_credential(binding.clone(), credential))
        .await
        .unwrap()
        .unwrap();
    // A description edit tells the runtime, which connects with the token in place.
    edit_docs(&app, |i| {
        i.auth_kind = "oauth".into();
        i.description = "Docs".into();
    })
    .await;
    in_state(&app, "docs", "connected").await;
    let shown = one(&app, "docs").await.shown;
    within(
        "opt in",
        app.set_mcp_read_only_auto("docs", true, shown.as_deref()),
    )
    .await
    .unwrap();
    within("connected again", async {
        loop {
            let s = one(&app, "docs").await;
            if s.state == "connected" && s.tools.iter().any(|t| t.auto_allowed) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    refuse(&docs);
    assert_eq!(submit(&app, "echo hi").await, SubmitOutcome::Answered);
    assert!(calls_of(&docs, "echo").is_empty());
    let results = tool_results(&app).await;
    assert_eq!(
        results.last().map(String::as_str),
        Some(TEXT),
        "{results:?}"
    );
    let s = one(&app, "docs").await;
    assert_eq!(
        (s.state.as_str(), s.sign_in_need.as_deref()),
        ("sign-in-needed", Some(need))
    );
    assert_eq!(mcp_config(&app).await, json!({"servers": []}));
    // The runtime dropped it.
    within("the runtime drops docs", async {
        while runtime_lists(&app, "docs").await {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert_eq!(
        notices_of(&app, NoticeKind::McpSignInNeeded, "docs").await,
        1
    );
    within("shutdown", app.shutdown()).await.unwrap();
}
