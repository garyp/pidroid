//! The a2ui built-in (plan 1d Task 5): `render_ui` compiles one A2UI Express block with
//! upstream's `parseResponse` and returns the wire messages as its details; the `a2ui` skill is
//! listed in the system prompt and read from `/resources/skills/a2ui/`, never inlined.

mod common;

use std::future::Future;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use common::test_config;
use pidroid_core::agent::{Agent, AgentConfig, AgentError, SubmitOutcome};
use pidroid_core::app::{App, AppConfig, AppStatus};
use pidroid_core::runtime::Message;
use pidroid_core::surfaces::BASIC_CATALOG_V1;
use pidroid_core::ui::api::types::{UiConversation, UiItem, UiItemKind, UiSurfaceInput};
use pidroid_core::waker::RecordingPlatform;
use serde_json::{json, Value};
use test_support::{ScriptedServer, Step};
use tokio::sync::watch;

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
/// A `render_ui` call whose `ui` is upstream e2e `login_form_action`'s first-turn Express
/// (`core/schema/a2ui/upstream/e2e/login_form_action.yaml`; `runtime-js/test/a2ui.test.mjs`
/// checks that it still is).
const RENDER_UI: &str = include_str!("fixtures/anthropic_render_ui.sse");
/// That scenario's `expectWire` messages (also checked by `a2ui.test.mjs`).
const LOGIN_WIRE: &str = r####"[{"version":"1.0","createSurface":{"surfaceId":"login","catalogId":"https://a2ui.org/specification/v1_0/catalogs/basic/catalog.json","sendDataModel":true,"components":[{"id":"root","component":"Card","child":"form"},{"id":"form","component":"Column","children":["heading","emailField","passwordField","signInButton"]},{"id":"heading","component":"Text","text":"### Sign in to your account"},{"id":"emailField","component":"TextField","label":"Email","value":{"@path":"/email"}},{"id":"passwordField","component":"TextField","label":"Password","value":{"@path":"/password"},"variant":"obscured"},{"id":"signInButton","component":"Button","variant":"primary","child":"signInLabel","action":{"event":{"name":"sign_in","context":{"email":{"@path":"/email"}}}}},{"id":"signInLabel","component":"Text","text":"Sign In"}],"dataModel":{"email":"","password":""}}}]"####;

/// A fixture as one `Chunk` per SSE event, then `End`.
fn script(fixture: &str) -> Vec<Step> {
    let mut steps: Vec<Step> = fixture
        .split_inclusive("\n\n")
        .map(|ev| Step::Chunk(ev.as_bytes().to_vec()))
        .collect();
    steps.push(Step::End);
    steps
}

/// One Anthropic SSE answer that calls `tool` with `input`.
fn tool_call_sse(tool: &str, input: &Value) -> String {
    let ev = |t: &str, d: Value| format!("event: {t}\ndata: {d}\n\n");
    [
        ev(
            "message_start",
            json!({"type":"message_start","message":{"id":"msg_0","type":"message","role":"assistant","model":"claude-haiku-5-5","content":[],"stop_reason":null,"stop_sequence":null,"usage":{"input_tokens":10,"output_tokens":0}}}),
        ),
        ev(
            "content_block_start",
            json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"toolu_1","name":tool,"input":{}}}),
        ),
        ev(
            "content_block_delta",
            json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":input.to_string()}}),
        ),
        ev(
            "content_block_stop",
            json!({"type":"content_block_stop","index":0}),
        ),
        ev(
            "message_delta",
            json!({"type":"message_delta","delta":{"stop_reason":"tool_use","stop_sequence":null},"usage":{"output_tokens":12}}),
        ),
        ev("message_stop", json!({"type":"message_stop"})),
    ]
    .concat()
}

/// Request 0 gets `first`, every later request the hello fixture.
async fn server(first: &str) -> ScriptedServer {
    let mut scripts = vec![script(first)];
    scripts.extend((0..3).map(|_| script(HELLO)));
    ScriptedServer::start(vec![("/v1/messages", scripts)]).await
}

async fn within<T>(what: &str, f: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(60), f)
        .await
        .unwrap_or_else(|_| panic!("{what} did not finish within 60 s"))
}

/// A running app over `dir` with the test key, its model requests going to `server`.
async fn running(dir: &Path, server: &ScriptedServer) -> Arc<App> {
    running_with(test_config(dir, &server.origin())).await
}

async fn running_with(cfg: AgentConfig) -> Arc<App> {
    let app = App::new(AppConfig::new(cfg, RecordingPlatform::new()));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    app
}

/// Starts an agent on `dir`, waiting for an earlier one's lock to go.
async fn start(dir: &Path, server: &ScriptedServer) -> Agent {
    within("start", async {
        loop {
            match Agent::start(test_config(dir, &server.origin())).await {
                Err(AgentError::DataDirLocked) => {
                    tokio::time::sleep(Duration::from_millis(20)).await
                }
                res => return res.unwrap(),
            }
        }
    })
    .await
}

/// Waits (at most 10 s) until the conversation holds a finished tool item and the answer after it.
async fn tool_item(rx: &mut watch::Receiver<Arc<UiConversation>>) -> UiItem {
    let res = tokio::time::timeout(
        Duration::from_secs(10),
        rx.wait_for(|c| {
            c.items.len() == 3
                && c.items[1].tool.as_ref().is_some_and(|t| t.done)
                && c.items[2].kind == UiItemKind::Assistant
        }),
    )
    .await
    .map(|r| r.map(|c| c.items[1].clone()));
    match res {
        Ok(Ok(item)) => item,
        _ => panic!("no finished tool item; last {:?}", *rx.borrow()),
    }
}

#[tokio::test]
async fn render_ui_turn() {
    let server = server(RENDER_UI).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    let outcome = within("submit", app.submit_text("show a login form", vec![]))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    let item = tool_item(&mut app.watch_conversation()).await;
    assert_eq!(item.kind, UiItemKind::Tool);
    let t = item.tool.as_ref().unwrap();
    assert_eq!(t.name, "render_ui");
    assert!(t.done && !t.is_error, "{item:?}");
    assert_eq!(item.text, "Shown: login.");
    let details: Value = serde_json::from_str(t.details_json.as_deref().unwrap()).unwrap();
    let wire: Value = serde_json::from_str(LOGIN_WIRE).unwrap();
    assert_eq!(details["messages"], wire);
    assert_eq!(details["surfaceIds"], json!(["login"]));
    // The feed lifts the stamp into `ext`/`ver` and drops it from the details (app-test item 2).
    assert!(details.get("_pidroid").is_none(), "{details}");
    assert_eq!(
        (t.ext.as_deref(), t.ver.as_deref()),
        (Some("a2ui"), Some("1.0.0"))
    );
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn render_ui_too_large_is_error() {
    // Under `MAX_UI_INPUT` (32 KiB), but dense components: each short `Text` line grows into a
    // longer wire component, so the details pass their cap.
    let mut items = String::new();
    let mut ids = Vec::new();
    for i in 0..1_250 {
        items.push_str(&format!("t{i} = Text(\"{i}\")\n"));
        ids.push(format!("t{i}"));
    }
    let ui = format!(
        "<a2ui>\nsurface(\"big\")\nroot = Column([{}])\n{items}</a2ui>",
        ids.join(", ")
    );
    assert!(ui.len() <= 32 * 1024, "{} bytes", ui.len());
    let call = tool_call_sse("render_ui", &json!({ "ui": ui }));
    let server = server(&call).await;
    let dir = tempfile::tempdir().unwrap();
    // This checks the details cap, not CPU speed: parsing 32 KiB of dense components takes
    // about 1.25 s of thread CPU on the desktop test host alone (0.7 s on the emulator,
    // `renderUiProbe`), and parallel tests on a shared host have pushed it past the 2 s
    // slice. The slice itself is covered by tests/runtime_limits.rs.
    let mut cfg = test_config(dir.path(), &server.origin());
    cfg.limits.cpu_slice = Duration::from_secs(20);
    let app = running_with(cfg).await;
    let outcome = within("submit", app.submit_text("show a big text", vec![]))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    let item = tool_item(&mut app.watch_conversation()).await;
    let t = item.tool.as_ref().unwrap();
    assert_eq!(t.name, "render_ui");
    assert!(t.is_error, "{item:?}");
    assert!(
        item.text.starts_with("UI too large: ") && item.text.ends_with(" bytes (at most 65280)."),
        "{}",
        item.text
    );
    // Only the stamp was left, which the feed drops: no details (app-test item 2).
    assert_eq!(t.details_json, None, "{item:?}");
    assert_eq!(t.ext.as_deref(), Some("a2ui"));
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn update_surface_data_refreshes_pin() {
    let call = tool_call_sse(
        "update_surface_data",
        &json!({"surfaceId": "weather", "path": "/t", "value": 2}),
    );
    let server = server(&call).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    let components = json!([
        {"id": "root", "component": "Column", "children": ["t"]},
        {"id": "t", "component": "Text", "text": {"@path": "/t"}},
    ]);
    let id = app
        .pin_surface(UiSurfaceInput {
            catalog_id: BASIC_CATALOG_V1.into(),
            components_json: components.to_string(),
            data_json: json!({"t": 1}).to_string(),
            surface_key: "weather".into(),
            // Pinned from the first conversation, which refreshes it (F12: scoped to its pins).
            conversation_id: "2".into(),
        })
        .await
        .unwrap();
    let outcome = within("submit", app.submit_text("refresh the weather", vec![]))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    let item = tool_item(&mut app.watch_conversation()).await;
    let t = item.tool.as_ref().unwrap();
    assert_eq!(t.name, "update_surface_data");
    assert!(!t.is_error, "{item:?}");
    assert_eq!(item.text, "Updated 1 pinned surface(s).");
    let mut home = app.watch_home();
    let res = tokio::time::timeout(
        Duration::from_secs(5),
        home.wait_for(|h| h.iter().any(|s| s.id == id && s.data_json == r#"{"t":2}"#)),
    )
    .await
    .map(|r| r.is_ok());
    assert_eq!(res, Ok(true), "home: {:?}", *home.borrow());
    within("shutdown", app.shutdown()).await.unwrap();
}

/// The tool results the model got, through the agent's debug export.
async fn tool_results(agent: &Agent) -> Vec<String> {
    let out = agent
        .debug_call("agent", "debugToolResults", "[]")
        .await
        .unwrap();
    serde_json::from_str(&out).unwrap()
}

/// The one tool result of a turn whose model calls `render_ui` with `ui`, then answers.
async fn render_ui_result(ui: &str) -> String {
    let call = tool_call_sse("render_ui", &json!({ "ui": ui }));
    let server = server(&call).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = start(dir.path(), &server).await;
    let outcome = within("submit", agent.submit("show it", "r1", None))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    let results = tool_results(&agent).await;
    within("close", agent.close()).await.unwrap();
    assert_eq!(results.len(), 1, "{results:?}");
    results.into_iter().next().unwrap()
}

#[tokio::test]
async fn render_ui_error_text_capped() {
    // Upstream's error quotes the 30 KB identifier (under `MAX_UI_INPUT`); the model gets its
    // first 2 KiB.
    let ui = format!(
        "<a2ui>\nsurface(\"s\")\nroot = {}(\"x\")\n</a2ui>",
        "Q".repeat(30_000)
    );
    let text = render_ui_result(&ui).await;
    assert!(text.ends_with(" […]"), "{}", &text[..200.min(text.len())]);
    assert!(
        text.len() <= 2048 + " […]".len() + 64,
        "{} bytes",
        text.len()
    );
    assert!(text.contains("QQQQ"), "{text}");
}

#[tokio::test]
async fn render_ui_input_too_large_refused() {
    let ui = format!(
        "<a2ui>\nsurface(\"s\")\nroot = Text(\"{}\")\n</a2ui>",
        "x".repeat(40 * 1024)
    );
    let text = render_ui_result(&ui).await;
    assert!(
        text.contains("UI too large: ") && text.contains(" bytes of input (at most 32768)."),
        "{}",
        &text[..200.min(text.len())]
    );
    assert!(text.len() < 200, "{text}");
}

/// Every string anywhere in `v`.
fn strings(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(s) => out.push(s.clone()),
        Value::Array(a) => a.iter().for_each(|x| strings(x, out)),
        Value::Object(o) => o.values().for_each(|x| strings(x, out)),
        _ => {}
    }
}

#[tokio::test]
async fn skill_listed_not_inlined() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = start(dir.path(), &server).await;
    within("submit", agent.submit("hello", "r1", None))
        .await
        .unwrap();
    let requests = server.requests();
    let first: Value = serde_json::from_slice(&requests[0].body).unwrap();
    let mut texts = vec![];
    strings(&first["system"], &mut texts);
    let system = texts.join("\n");
    assert!(system.contains("<name>a2ui</name>"), "{system}");
    assert!(
        system.contains("<location>/resources/skills/a2ui/SKILL.md</location>"),
        "{system}"
    );
    assert!(!system.contains("Positional Component Signatures"));
    assert!(!system.contains("A2UI Express DSL Output Contract"));
    // The tools are offered; the instructions are not.
    let tools: Vec<&str> = first["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert!(
        tools.contains(&"render_ui") && tools.contains(&"update_surface_data"),
        "{tools:?}"
    );
    within("close", agent.close()).await.unwrap();
}

#[tokio::test]
async fn skill_files_readable() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let agent = start(dir.path(), &server).await;
    for name in [
        "SKILL.md",
        "core.md",
        "components.md",
        "functions.md",
        "guidelines.md",
    ] {
        let path = format!("/resources/skills/a2ui/{name}");
        let out = agent
            .debug_host_call(
                "vfs_info",
                Message {
                    json: json!({ "path": path }).to_string(),
                    bufs: vec![],
                },
            )
            .await
            .unwrap();
        let v: Value = serde_json::from_str(&out.json).unwrap();
        assert_eq!(v["ok"], json!(true), "{path}: {v}");
        assert_eq!(v["value"]["kind"], "file", "{path}");
    }
    within("close", agent.close()).await.unwrap();
}
