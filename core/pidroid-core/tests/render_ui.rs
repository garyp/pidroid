//! The a2ui built-in (plan 1d Task 5): `render_ui` compiles one A2UI Express block with
//! upstream's `parseResponse` and returns the wire messages as its details; the `a2ui` skill is
//! listed in the system prompt and read from `/resources/skills/a2ui/`, never inlined.

use crate::common;

use common::{script, tool_results, within};

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use common::test_config;
use pidroid_core::agent::{Agent, AgentConfig, AgentError, SubmitOutcome};
use pidroid_core::app::{App, AppConfig, AppStatus};
use pidroid_core::broker::capability::Mode;
use pidroid_core::broker::path::{schedule_runs, Verb};
use pidroid_core::broker::{GrantScope, GrantSpec};
use pidroid_core::runtime::Message;
use pidroid_core::surfaces::BASIC_CATALOG_V1;
use pidroid_core::ui::api::types::{UiConversation, UiItem, UiItemKind, UiSurfaceInput};
use pidroid_core::waker::RecordingPlatform;
use serde_json::{json, Value};
use test_support::ScriptedServer;
use tokio::sync::watch;

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
/// A `render_ui` call whose `ui` is upstream e2e `login_form_action`'s first-turn Express
/// (`core/schema/tests/a2ui/upstream/e2e/login_form_action.yaml`; `runtime-js/test/a2ui.test.mjs`
/// checks that it still is).
const RENDER_UI: &str = include_str!("fixtures/anthropic_render_ui.sse");
/// That scenario's `expectWire` messages (also checked by `a2ui.test.mjs`).
const LOGIN_WIRE: &str = r####"[{"version":"1.0","createSurface":{"surfaceId":"login","catalogId":"https://a2ui.org/specification/v1_0/catalogs/basic/catalog.json","sendDataModel":true,"components":[{"id":"root","component":"Card","child":"form"},{"id":"form","component":"Column","children":["heading","emailField","passwordField","signInButton"]},{"id":"heading","component":"Text","text":"### Sign in to your account"},{"id":"emailField","component":"TextField","label":"Email","value":{"@path":"/email"}},{"id":"passwordField","component":"TextField","label":"Password","value":{"@path":"/password"},"variant":"obscured"},{"id":"signInButton","component":"Button","variant":"primary","child":"signInLabel","action":{"event":{"name":"sign_in","context":{"email":{"@path":"/email"}}}}},{"id":"signInLabel","component":"Text","text":"Sign In"}],"dataModel":{"email":"","password":""}}}]"####;

/// One Anthropic SSE answer that calls `tool` with `input`.
fn tool_call_sse(tool: &str, input: &Value) -> String {
    tool_calls_sse(&[(tool, input.clone())])
}

/// One Anthropic SSE answer that makes `calls`, in order, each a `tool_use` block of its own.
fn tool_calls_sse(calls: &[(&str, Value)]) -> String {
    let ev = |t: &str, d: Value| format!("event: {t}\ndata: {d}\n\n");
    let mut out = vec![ev(
        "message_start",
        json!({"type":"message_start","message":{"id":"msg_0","type":"message","role":"assistant","model":"claude-haiku-5-5","content":[],"stop_reason":null,"stop_sequence":null,"usage":{"input_tokens":10,"output_tokens":0}}}),
    )];
    for (index, (tool, input)) in calls.iter().enumerate() {
        out.push(ev(
            "content_block_start",
            json!({"type":"content_block_start","index":index,"content_block":{"type":"tool_use","id":format!("toolu_{}", index + 1),"name":tool,"input":{}}}),
        ));
        out.push(ev(
            "content_block_delta",
            json!({"type":"content_block_delta","index":index,"delta":{"type":"input_json_delta","partial_json":input.to_string()}}),
        ));
        out.push(ev(
            "content_block_stop",
            json!({"type":"content_block_stop","index":index}),
        ));
    }
    out.push(ev(
        "message_delta",
        json!({"type":"message_delta","delta":{"stop_reason":"tool_use","stop_sequence":null},"usage":{"output_tokens":12}}),
    ));
    out.push(ev("message_stop", json!({"type":"message_stop"})));
    out.concat()
}

/// Request 0 gets `first`, every later request the hello fixture.
async fn server(first: &str) -> ScriptedServer {
    let mut scripts = vec![script(first)];
    scripts.extend((0..3).map(|_| script(HELLO)));
    ScriptedServer::start(vec![("/v1/messages", scripts)]).await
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

/// Request `i` gets `answers[i]`; requests past the last get the hello fixture.
async fn server_seq(answers: &[String]) -> ScriptedServer {
    let mut scripts: Vec<_> = answers.iter().map(|a| script(a)).collect();
    scripts.extend((0..3).map(|_| script(HELLO)));
    ScriptedServer::start(vec![("/v1/messages", scripts)]).await
}

/// The done `render_ui` items of the conversation shown, once there are `n` and an answer after the last.
async fn render_items(app: &App, n: usize) -> Vec<UiItem> {
    let renders = |c: &UiConversation| -> Vec<UiItem> {
        c.items
            .iter()
            .filter(|i| {
                i.tool
                    .as_ref()
                    .is_some_and(|t| t.name == "render_ui" && t.done)
            })
            .cloned()
            .collect()
    };
    let mut rx = app.watch_conversation();
    let res = tokio::time::timeout(
        Duration::from_secs(10),
        rx.wait_for(|c| {
            renders(c).len() == n
                && c.items
                    .last()
                    .is_some_and(|i| i.kind == UiItemKind::Assistant)
        }),
    )
    .await
    .map(|r| r.map(|c| renders(&c)));
    match res {
        Ok(Ok(items)) => items,
        _ => panic!("no {n} render_ui items; last {:?}", *rx.borrow()),
    }
}

/// Task 4, the owner's bug: an update the model makes with `render_ui` (an update scope on the
/// surface an earlier call created) reaches the copy the user pinned to Home.
#[tokio::test]
async fn render_ui_update_reaches_pin() {
    let create =
        "<a2ui>\nsurface(\"tracker\")\nroot = Column([title, list])\ntitle = Text(\"Tasks\")\n\
                  list = List(_template($/tasks, row))\nrow = Text($title)\n\
                  $/tasks = [{\"title\": \"One\", \"done\": false}]\n</a2ui>";
    let update =
        "<a2ui>\nsurface(\"tracker\")\n$/tasks/1 = {\"title\": \"Two\", \"done\": false}\n</a2ui>";
    let answers = [
        tool_call_sse("render_ui", &json!({ "ui": create })),
        HELLO.to_owned(),
        tool_call_sse("render_ui", &json!({ "ui": update })),
    ];
    let server = server_seq(&answers).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    let outcome = within("draw", app.submit_text("track my tasks", vec![]))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    let first = render_items(&app, 1).await.remove(0);
    assert_eq!(first.text, "Shown: tracker.", "{first:?}");
    // The user pins it as the chat shows it (`pinInput`: the components and data the surface holds).
    let details: Value = serde_json::from_str(
        first
            .tool
            .as_ref()
            .unwrap()
            .details_json
            .as_deref()
            .unwrap(),
    )
    .unwrap();
    let created = &details["messages"][0]["createSurface"];
    let conversation = app.selected_conversation().unwrap();
    let id = app
        .pin_surface(UiSurfaceInput {
            catalog_id: BASIC_CATALOG_V1.into(),
            components_json: created["components"].to_string(),
            data_json: created["dataModel"].to_string(),
            surface_key: "tracker".into(),
            conversation_id: conversation,
        })
        .await
        .unwrap();
    let outcome = within("update", app.submit_text("add a task", vec![]))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    let second = render_items(&app, 2).await.remove(1);
    let t = second.tool.as_ref().unwrap();
    assert!(!t.is_error, "{second:?}");
    assert_eq!(
        second.text,
        "Updated in place: tracker. Pinned copies on Home updated: 1."
    );
    let details: Value = serde_json::from_str(t.details_json.as_deref().unwrap()).unwrap();
    assert_eq!(details["surfaceIds"], json!([]));
    assert_eq!(details["updatedIds"], json!(["tracker"]));
    assert_eq!(
        details["messages"],
        json!([{"version": "1.0", "updateDataModel": {
            "surfaceId": "tracker", "path": "/tasks/1", "value": {"title": "Two", "done": false}
        }}])
    );
    let mut home = app.watch_home();
    let res = tokio::time::timeout(
        Duration::from_secs(5),
        home.wait_for(|h| h.iter().any(|s| s.id == id && s.data_json.contains("Two"))),
    )
    .await
    .map(|r| r.is_ok());
    assert_eq!(res, Ok(true), "home: {:?}", *home.borrow());
    within("shutdown", app.shutdown()).await.unwrap();
    // On disk, as Home reads it before any agent starts.
    let pinned = pidroid_core::surfaces::read_home(&dir.path().join("db")).unwrap();
    let data: Value = serde_json::from_str(&pinned[0].data_json).unwrap();
    assert_eq!(
        data["tasks"],
        json!([{"title": "One", "done": false}, {"title": "Two", "done": false}])
    );
}

/// Task 4 fix round 1: two `render_ui` calls in one model answer, a create of `tracker` and then
/// an update of it. The update must see the create (`executionMode: "sequential"`): run in
/// parallel, it rebuilt its canvas before the create's result existed and failed with "Surface
/// not found".
#[tokio::test]
async fn render_ui_calls_in_one_answer_see_each_other() {
    let create = "<a2ui>\nsurface(\"tracker\")\nroot = Column([list])\n\
                  list = List(_template($/tasks, row))\nrow = Text($title)\n\
                  $/tasks = [{\"title\": \"One\", \"done\": false}]\n</a2ui>";
    let update =
        "<a2ui>\nsurface(\"tracker\")\n$/tasks/1 = {\"title\": \"Two\", \"done\": false}\n</a2ui>";
    let answer = tool_calls_sse(&[
        ("render_ui", json!({ "ui": create })),
        ("render_ui", json!({ "ui": update })),
    ]);
    let server = server(&answer).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    let outcome = within("draw", app.submit_text("track my tasks", vec![]))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    let items = render_items(&app, 2).await;
    assert_eq!(items[0].text, "Shown: tracker.", "{items:?}");
    assert!(!items[1].tool.as_ref().unwrap().is_error, "{items:?}");
    assert_eq!(items[1].text, "Updated in place: tracker.", "{items:?}");
    within("shutdown", app.shutdown()).await.unwrap();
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
    assert!(tools.contains(&"render_ui"), "{tools:?}");
    // One update path (D2): `render_ui` updates surfaces in place.
    assert!(!tools.contains(&"update_surface_data"), "{tools:?}");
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
        "charts.md",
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

/// One model answer calling `codemode` with `code`.
fn codemode_call_sse(code: &str) -> String {
    tool_call_sse("codemode", &json!({ "code": code }))
}

/// A turn whose model makes one `codemode` call with `code`; returns the app and the finished `codemode` item.
async fn codemode_turn(dir: &Path, code: &str) -> (Arc<App>, UiItem) {
    let server = server_seq(&[codemode_call_sse(code)]).await;
    let app = running(dir, &server).await;
    let outcome = within("draw", app.submit_text("show tasks", vec![]))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    let mut rx = app.watch_conversation();
    let item = tool_item(&mut rx).await;
    assert_eq!(item.tool.as_ref().unwrap().name, "codemode", "{item:?}");
    (app, item)
}

/// The `renders` a finished `codemode` item carries.
fn renders_of(item: &UiItem) -> Vec<Value> {
    let details: Value =
        serde_json::from_str(item.tool.as_ref().unwrap().details_json.as_deref().unwrap()).unwrap();
    details["renders"].as_array().cloned().unwrap_or_default()
}

/// The owner's bug: a `render_ui` a script makes (`tools.render_ui`) is a nested call, whose result returns to the
/// script and never enters the transcript, so the chat showed nothing while the script saw "Shown: ...". The surface
/// must reach the feed (the `codemode` item's `details.renders`, which Flutter's `codemodeRenders` shows like a direct
/// call's details), a later call of the same script must see it (an update of the surface it created), and the
/// built-in stamp stays out of it.
#[tokio::test(flavor = "multi_thread")]
async fn render_ui_from_codemode_reaches_feed() {
    let create =
        "<a2ui>\nsurface(\"tracker\")\nroot = Column([title])\ntitle = Text(\"Tasks\")\n</a2ui>";
    let update = "<a2ui>\nsurface(\"tracker\")\ntitle = Text(\"Tasks (2)\")\n</a2ui>";
    let code = format!(
        "const a = await tools.render_ui({{ ui: {} }}); const b = await tools.render_ui({{ ui: {} }}); return a + ' / ' + b;",
        json!(create),
        json!(update)
    );
    let dir = tempfile::tempdir().unwrap();
    let (app, item) = codemode_turn(dir.path(), &code).await;
    let t = item.tool.as_ref().unwrap();
    assert!(!t.is_error, "{item:?}");
    assert!(
        item.text
            .contains("Shown: tracker. / Updated in place: tracker."),
        "{item:?}"
    );
    let renders = renders_of(&item);
    assert_eq!(renders.len(), 2, "{item:?}");
    assert_eq!(renders[0]["surfaceIds"], json!(["tracker"]));
    assert!(renders[0]["messages"][0].get("createSurface").is_some());
    assert_eq!(renders[1]["updatedIds"], json!(["tracker"]));
    assert!(renders[1]["messages"][0].get("updateComponents").is_some());
    assert!(renders[0].get("_pidroid").is_none(), "{renders:?}");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Error handling: UI a script draws that the chat could not hold is an error to the script, never a normal-looking
/// success. One script's renders share what one direct call may hold, so the render that would pass it is refused
/// (the script sees the rejection and may catch it), and only the renders that fit reach the feed.
#[tokio::test(flavor = "multi_thread")]
async fn render_ui_from_codemode_too_large_is_error() {
    let big = |id: &str| {
        let text = "x".repeat(28_000);
        format!("<a2ui>\nsurface(\"{id}\")\nroot = Text(\"{text}\")\n</a2ui>")
    };
    let code = format!(
        "const out = []; for (const id of ['a', 'b', 'c']) {{ \
           const ui = {{ a: {}, b: {}, c: {} }}[id]; \
           try {{ out.push(await tools.render_ui({{ ui }})); }} catch (e) {{ out.push('refused: ' + e.message); }} \
         }} return out.join('\\n');",
        json!(big("a")),
        json!(big("b")),
        json!(big("c"))
    );
    let dir = tempfile::tempdir().unwrap();
    let (app, item) = codemode_turn(dir.path(), &code).await;
    assert!(item.text.contains("Shown: a."), "{}", item.text);
    assert!(item.text.contains("Shown: b."), "{}", item.text);
    assert!(
        item.text.contains("refused:") && item.text.contains("UI not shown"),
        "{}",
        item.text
    );
    assert!(!item.text.contains("Shown: c."), "{}", item.text);
    let ids: Vec<Value> = renders_of(&item)
        .iter()
        .map(|r| r["surfaceIds"][0].clone())
        .collect();
    assert_eq!(ids, [json!("a"), json!("b")], "{item:?}");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A script that draws and then throws: what it drew is on screen (the feed's `renders`, with the call an error), as the
/// script's own result says; the agent is told the script failed, never that it succeeded.
#[tokio::test(flavor = "multi_thread")]
async fn render_ui_then_script_throws_still_shows_and_reports_error() {
    let ui = "<a2ui>\nsurface(\"tracker\")\nroot = Text(\"Tasks\")\n</a2ui>";
    let code = format!(
        "await tools.render_ui({{ ui: {} }}); throw new Error('boom');",
        json!(ui)
    );
    let dir = tempfile::tempdir().unwrap();
    let (app, item) = codemode_turn(dir.path(), &code).await;
    let t = item.tool.as_ref().unwrap();
    assert!(t.is_error, "{item:?}");
    assert!(item.text.contains("boom"), "{}", item.text);
    let renders = renders_of(&item);
    assert_eq!(renders.len(), 1, "{item:?}");
    assert_eq!(renders[0]["surfaceIds"], json!(["tracker"]));
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Reopening the conversation (a new app over the same data dir) rebuilds the canvas from the stored `codemode` entry's
/// `renders`: a direct `render_ui` update of the surface the script drew succeeds, and the feed still carries the renders.
#[tokio::test(flavor = "multi_thread")]
async fn codemode_surface_is_rebuilt_after_reopening() {
    let create =
        "<a2ui>\nsurface(\"tracker\")\nroot = Column([title])\ntitle = Text(\"Tasks\")\n</a2ui>";
    let update = "<a2ui>\nsurface(\"tracker\")\ntitle = Text(\"Tasks (2)\")\n</a2ui>";
    let code = format!("return await tools.render_ui({{ ui: {} }});", json!(create));
    let answers = [
        codemode_call_sse(&code),
        HELLO.to_owned(),
        tool_call_sse("render_ui", &json!({ "ui": update })),
    ];
    let server = server_seq(&answers).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    within("draw", app.submit_text("show tasks", vec![]))
        .await
        .unwrap();
    let mut rx = app.watch_conversation();
    let item = tool_item(&mut rx).await;
    assert_eq!(renders_of(&item).len(), 1, "{item:?}");
    within("shutdown", app.shutdown()).await.unwrap();

    let app = running(dir.path(), &server).await;
    within("update", app.submit_text("add one", vec![]))
        .await
        .unwrap();
    let direct = render_items(&app, 1).await.remove(0);
    assert_eq!(direct.text, "Updated in place: tracker.", "{direct:?}");
    assert!(!direct.tool.as_ref().unwrap().is_error);
    let conv = app.watch_conversation().borrow().clone();
    let script = conv
        .items
        .iter()
        .find(|i| i.tool.as_ref().is_some_and(|t| t.name == "codemode"))
        .expect("the script's row is still in the feed");
    assert_eq!(renders_of(script).len(), 1);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A `render_ui` input that creates surface `tracker` with title `Tasks`, and a script that renames it.
const PINNED_CREATE: &str =
    "<a2ui>\nsurface(\"tracker\")\nroot = Column([title])\ntitle = Text($/title)\n$/title = \"Old\"\n</a2ui>";

fn update_script(title: &str) -> String {
    let ui = format!("<a2ui>\nsurface(\"tracker\")\n$/title = \"{title}\"\n</a2ui>");
    format!("return await tools.render_ui({{ ui: {} }});", json!(ui))
}

/// Draws `tracker` in the selected conversation (one `render_ui` turn) and pins it to Home.
async fn draw_and_pin(app: &App) -> String {
    let outcome = within("draw", app.submit_text("track it", vec![]))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    render_items(app, 1).await;
    app.pin_surface(UiSurfaceInput {
        catalog_id: BASIC_CATALOG_V1.into(),
        components_json: json!([
            {"id": "root", "component": "Column", "children": ["title"]},
            {"id": "title", "component": "Text", "text": {"@path": "/title"}},
        ])
        .to_string(),
        data_json: json!({"title": "Old"}).to_string(),
        surface_key: "tracker".into(),
        conversation_id: app.selected_conversation().unwrap(),
    })
    .await
    .unwrap()
}

/// Waits (at most `limit`) for pin `id` to hold the title `title`, and for the finished `codemode` item, which
/// must not report that Home was left behind.
async fn pin_reaches(app: &App, id: &str, title: &str, limit: Duration) {
    let mut conversation = app.watch_conversation();
    let item = tokio::time::timeout(
        limit,
        conversation.wait_for(|c| {
            c.items.iter().any(|i| {
                i.tool
                    .as_ref()
                    .is_some_and(|t| t.name == "codemode" && t.done)
            })
        }),
    )
    .await
    .expect("a finished codemode call")
    .unwrap()
    .items
    .iter()
    .find(|i| i.tool.as_ref().is_some_and(|t| t.name == "codemode"))
    .cloned()
    .unwrap();
    assert!(!item.text.contains("Home copies not updated"), "{item:?}");
    let mut home = app.watch_home();
    let want = json!({"title": title}).to_string();
    let res = tokio::time::timeout(
        Duration::from_secs(5),
        home.wait_for(|h| h.iter().any(|s| s.id == id && s.data_json == want)),
    )
    .await
    .map(|r| r.is_ok());
    assert_eq!(res, Ok(true), "home: {:?}, item: {item:?}", *home.borrow());
}

/// A script's update of a pinned surface reaches its copy on Home, as a direct `render_ui` call's does.
#[tokio::test(flavor = "multi_thread")]
async fn render_ui_from_codemode_updates_pin() {
    let answers = [
        tool_call_sse("render_ui", &json!({ "ui": PINNED_CREATE })),
        HELLO.to_owned(),
        codemode_call_sse(&update_script("New")),
    ];
    let server = server_seq(&answers).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    let id = draw_and_pin(&app).await;
    let outcome = within("update", app.submit_text("refresh it", vec![]))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    pin_reaches(&app, &id, "New", Duration::from_secs(10)).await;
    within("shutdown", app.shutdown()).await.unwrap();
}

/// The same from a scheduled run, with no user message behind the update. The schedule is due in a minute, the
/// soonest the `schedule` built-in accepts.
#[tokio::test(flavor = "multi_thread")]
async fn render_ui_from_scheduled_codemode_updates_pin() {
    let schedule = json!({"label": "Refresh", "prompt": "refresh the tracker", "after": "1m"});
    let answers = [
        tool_call_sse("render_ui", &json!({ "ui": PINNED_CREATE })),
        HELLO.to_owned(),
        tool_call_sse("schedule_create", &schedule),
        HELLO.to_owned(),
        codemode_call_sse(&update_script("Scheduled")),
    ];
    let server = server_seq(&answers).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    let id = draw_and_pin(&app).await;
    let conversation = app.selected_conversation().unwrap();
    // The user's answer to the schedule's card, given ahead.
    app.with_agent(async move |a| {
        a.grants()
            .set(GrantSpec {
                conversation: Some(conversation.clone()),
                ..common::spec(
                    Verb::Write,
                    schedule_runs(&conversation).unwrap(),
                    Mode::Allow,
                    GrantScope::Conversation,
                )
            })
            .unwrap();
    })
    .await
    .unwrap();
    let outcome = within("schedule", app.submit_text("refresh it daily", vec![]))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    pin_reaches(&app, &id, "Scheduled", Duration::from_secs(100)).await;
    within("shutdown", app.shutdown()).await.unwrap();
}
