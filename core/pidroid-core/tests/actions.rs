//! A2UI actions and renderer errors become turns (plan 1d Task 16), on upstream's
//! renderer→agent path: the renderer's `ActionMessage`/`ErrorMessage` crosses as JSON with the
//! host context, Rust checks its size and shape, and the runtime's
//! `RendererToAgentMessageProcessor` makes it a turn framed as data in that surface's own
//! conversation.

use crate::common;

use common::{script, within};

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use common::test_config;
use pidroid_core::agent::SubmitOutcome;
use pidroid_core::app::{App, AppConfig, AppError, AppStatus};
use pidroid_core::surfaces::BASIC_CATALOG_V1;
use pidroid_core::ui::api::types::{UiConversation, UiItemKind, UiRendererMessage, UiSurfaceInput};
use pidroid_core::waker::RecordingPlatform;
use serde_json::{json, Value};
use test_support::ScriptedServer;
use tokio::sync::watch;

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
/// The first listed conversation (Durable's root, 1, is hidden: plan 2a Task 0).
const FIRST: &str = "2";

/// Request 0 gets `first`, every later request the hello fixture.
async fn server(first: &str) -> ScriptedServer {
    ScriptedServer::start(vec![("/v1/messages", vec![script(first), script(HELLO)])]).await
}

/// Request `i` gets `answers[i]`; requests past the last get the last.
async fn server_seq(answers: &[String]) -> ScriptedServer {
    ScriptedServer::start(vec![(
        "/v1/messages",
        answers.iter().map(|a| script(a)).collect(),
    )])
    .await
}

/// A model answer that draws surface `form` with `render_ui` as call `id`.
fn render(id: &str) -> String {
    let ui = "<a2ui>\nsurface(\"form\")\nroot = Text(\"hi\")\n</a2ui>";
    tool_call_sse_id("render_ui", id, &json!({ "ui": ui }))
}

/// A model answer that draws surface `form` again with `render_ui` as call `id`: a conversation
/// is a canvas (Task 4), so it deletes the surface first (creating an id that exists fails with
/// "already exists"). Each redraw is a new render, a new result (P5).
fn redraw(id: &str) -> String {
    let ui = "<a2ui>\ndeleteSurface(\"form\")\n</a2ui>\n<a2ui>\nsurface(\"form\")\nroot = Text(\"hi\")\n</a2ui>";
    tool_call_sse_id("render_ui", id, &json!({ "ui": ui }))
}

async fn running(dir: &Path, server: &ScriptedServer) -> Arc<App> {
    let cfg = test_config(dir, &server.origin());
    let app = App::new(AppConfig::new(cfg, RecordingPlatform::new()));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    app
}

/// One Anthropic SSE answer that calls `tool` with `input`.
fn tool_call_sse(tool: &str, input: &Value) -> String {
    tool_call_sse_id(tool, "toolu_1", input)
}

/// One Anthropic SSE answer that calls `tool` with `input` as call `id`.
fn tool_call_sse_id(tool: &str, id: &str, input: &Value) -> String {
    let ev = |t: &str, d: Value| format!("event: {t}\ndata: {d}\n\n");
    [
        ev(
            "message_start",
            json!({"type":"message_start","message":{"id":"msg_0","type":"message","role":"assistant","model":"claude-haiku-5-5","content":[],"stop_reason":null,"stop_sequence":null,"usage":{"input_tokens":10,"output_tokens":0}}}),
        ),
        ev(
            "content_block_start",
            json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":id,"name":tool,"input":{}}}),
        ),
        ev(
            "content_block_delta",
            json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":input.to_string()}}),
        ),
        ev("content_block_stop", json!({"type":"content_block_stop","index":0})),
        ev(
            "message_delta",
            json!({"type":"message_delta","delta":{"stop_reason":"tool_use","stop_sequence":null},"usage":{"output_tokens":12}}),
        ),
        ev("message_stop", json!({"type":"message_stop"})),
    ]
    .concat()
}

/// An A2UI v1.0 `ActionMessage`, as a2ui_core's `toJson()` writes it.
fn action(name: &str, context: Value, user_message: Option<&str>) -> Value {
    let mut a = json!({
        "name": name,
        "surfaceId": "form",
        "sourceComponentId": "saveButton",
        "timestamp": "2026-11-28T10:00:00.000Z",
        "context": context,
    });
    if let Some(m) = user_message {
        a["userMessage"] = json!(m);
    }
    json!({"version": "1.0", "action": a})
}

/// An A2UI v1.0 `ErrorMessage` (a path error) about `path` of surface `form`.
fn error(path: &str) -> Value {
    error_of("form", path)
}

/// An A2UI v1.0 `ErrorMessage` (a path error) about `path` of surface `surface`.
fn error_of(surface: &str, path: &str) -> Value {
    json!({"version": "1.0", "error": {
        "code": "VALIDATION_FAILED", "surfaceId": surface, "path": path, "message": "Bad binding."
    }})
}

fn msg(key: &str, conversation: Option<&str>, message: &Value) -> UiRendererMessage {
    UiRendererMessage {
        surface_key: key.into(),
        conversation_id: conversation.map(str::to_owned),
        message_json: message.to_string(),
        render_id: None,
    }
}

/// Error `message` from surface `form` of the conversation shown, as render `render` (a
/// `render_ui` result's entry id) drew it.
fn err_msg(message: &Value, render: &str) -> UiRendererMessage {
    UiRendererMessage {
        render_id: Some(render.into()),
        ..msg("form", None, message)
    }
}

/// The renders of the conversation shown (each successful `render_ui` result's entry id,
/// oldest first), once there are at least `n`.
async fn renders(app: &App, n: usize) -> Vec<String> {
    let ids = |c: &UiConversation| -> Vec<String> {
        c.items
            .iter()
            .filter_map(|i| i.tool.as_ref())
            .filter(|t| t.name == "render_ui" && t.done && !t.is_error)
            .filter_map(|t| t.result_id.clone())
            .collect()
    };
    let c = until_conv(&mut app.watch_conversation(), |c| ids(c).len() >= n).await;
    ids(&c)
}

async fn transcript_of(app: &App, id: &str) -> Vec<(String, String)> {
    app.with_agent(async |a| a.transcript_of(Some(id)).await)
        .await
        .unwrap()
        .unwrap()
}

/// The JSON framed in `<tag>…</tag>`.
fn framed(tag: &str, text: &str) -> Option<Value> {
    let inner = text
        .strip_prefix(&format!("<{tag}>"))?
        .strip_suffix(&format!("</{tag}>"))?;
    serde_json::from_str(inner).ok()
}

/// The user texts of `id`'s transcript framed in `<tag>`.
async fn framed_turns(app: &App, id: &str, tag: &str) -> Vec<Value> {
    transcript_of(app, id)
        .await
        .into_iter()
        .filter(|(role, _)| role == "user")
        .filter_map(|(_, text)| framed(tag, &text))
        .collect()
}

async fn until_conv(
    rx: &mut watch::Receiver<Arc<UiConversation>>,
    ok: impl Fn(&UiConversation) -> bool,
) -> Arc<UiConversation> {
    let res = tokio::time::timeout(Duration::from_secs(10), rx.wait_for(|v| ok(v)))
        .await
        .map(|r| r.map(|v| v.clone()));
    match res {
        Ok(Ok(v)) => v,
        _ => panic!("not seen within 10 s; last {:?}", *rx.borrow()),
    }
}

#[tokio::test]
async fn action_starts_turn() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    let save = action("save", json!({"n": 1}), Some("Saved it"));
    let out = within("action", app.submit_ui_message(msg("form", None, &save)))
        .await
        .unwrap();
    assert_eq!(out, SubmitOutcome::Answered);
    // The model got upstream's turn JSON, framed as data.
    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    let body: Value = serde_json::from_slice(&requests[0].body).unwrap();
    let messages = body["messages"].as_array().unwrap();
    let content = &messages.last().unwrap()["content"];
    let text = content
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| content[0]["text"].as_str().unwrap().to_owned());
    assert_eq!(
        framed("ui_action", &text),
        Some(json!({"a2ui": {"messages": [save]}})),
        "{text}"
    );
    // The feed shows the action's userMessage, not the framed JSON.
    let c = until_conv(&mut app.watch_conversation(), |c| c.items.len() == 2).await;
    assert_eq!(
        (c.items[0].kind, c.items[0].text.as_str()),
        (UiItemKind::User, "Saved it")
    );
    assert_eq!(c.items[0].origin.as_deref(), Some("action"));
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn message_caps() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    let save = action("save", json!({}), None);
    let big = action("save", json!({"pad": "x".repeat(17 * 1024)}), None);
    let mut old = save.clone();
    old["version"] = json!("0.9");
    let mut both = save.clone();
    both["error"] = error("/components/0")["error"].clone();
    let long_name = action(&"n".repeat(129), json!({}), None);
    let long_key = format!("tool:{}", "c".repeat(17 + 257));
    let call = json!({"version": "1.0", "callAgentFunction": {
        "surfaceId": "form", "functionCallId": "f1", "callFunction": {"call": "lookup", "args": {}}
    }});
    let cases = [
        // M5: an action names the surface it comes from (save's surfaceId is "form").
        ("other", save.clone()),
        // An error names the render that drew its surface, by its result's entry id.
        ("form", error("/components/0")),
        ("form", big),
        ("form", old),
        ("form", both),
        ("form", long_name),
        (long_key.as_str(), save.clone()),
        ("bad key!", save.clone()),
        ("tool:", save.clone()),
        ("form", call),
    ];
    for (key, m) in &cases {
        let err = within("refused", app.submit_ui_message(msg(key, None, m)))
            .await
            .unwrap_err();
        assert!(
            matches!(err, AppError::Invalid(_) | AppError::Surface(_)),
            "{key}: {err:?}"
        );
    }
    // A render named by a call id, or by nothing, is not an entry id.
    for render in ["toolu_1", ""] {
        let err = within(
            "refused",
            app.submit_ui_message(err_msg(&error("/components/0"), render)),
        )
        .await
        .unwrap_err();
        assert!(matches!(err, AppError::Invalid(_)), "{render:?}: {err:?}");
    }
    assert!(server.requests().is_empty(), "a refusal started a turn");
    let out = within(
        "tool view",
        app.submit_ui_message(msg("tool:2:call_1", None, &save)),
    )
    .await
    .unwrap();
    assert_eq!(out, SubmitOutcome::Answered);
    let turns = framed_turns(&app, FIRST, "ui_action").await;
    assert_eq!(turns, [json!({"a2ui": {"messages": [save]}})]);
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn home_action_goes_to_its_conversation() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    let b = within("new", app.new_conversation(None)).await.unwrap();
    within("open A", app.open_conversation(FIRST))
        .await
        .unwrap();
    app.pin_surface(UiSurfaceInput {
        catalog_id: BASIC_CATALOG_V1.into(),
        components_json: json!([{"id": "root", "component": "Text", "text": "hi"}]).to_string(),
        data_json: "{}".into(),
        surface_key: "form".into(),
        conversation_id: b.clone(),
    })
    .await
    .unwrap();
    let save = action("save", json!({"n": 1}), None);
    let out = within(
        "action",
        app.submit_ui_message(msg("form", Some(&b), &save)),
    )
    .await
    .unwrap();
    assert_eq!(out, SubmitOutcome::Answered);
    assert_eq!(framed_turns(&app, &b, "ui_action").await.len(), 1);
    assert!(transcript_of(&app, FIRST).await.is_empty());
    assert_eq!(app.selected_conversation().as_deref(), Some(FIRST));
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn error_turns_capped() {
    // The model answers each error by drawing `form` again, and the redraw fails again.
    let hello = HELLO.to_owned();
    let answers = [
        render("r1"),
        hello.clone(),
        redraw("r2"),
        hello.clone(),
        redraw("r3"),
        hello,
    ];
    let server = server_seq(&answers).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    within("draw", app.submit_text("show a form", vec![]))
        .await
        .unwrap();
    use SubmitOutcome::{Answered, Dropped};
    let e = error("/components/0");
    let mut outcomes = vec![];
    for n in 1..=3 {
        let r = renders(&app, n).await[n - 1].clone();
        let out = within("error", app.submit_ui_message(err_msg(&e, &r)))
            .await
            .unwrap();
        outcomes.push(out);
    }
    assert_eq!(outcomes, [Answered, Answered, Dropped]);
    let turns = framed_turns(&app, FIRST, "ui_error").await;
    assert_eq!(turns.len(), 2, "{turns:?}");
    assert_eq!(turns[0], json!({"a2ui": {"messages": [e]}}));
    let c = until_conv(&mut app.watch_conversation(), |c| {
        c.items.iter().any(|i| i.origin.is_some())
    })
    .await;
    let item = c.items.iter().find(|i| i.origin.is_some()).unwrap();
    assert_eq!(
        (item.text.as_str(), item.origin.as_deref()),
        ("Surface error: VALIDATION_FAILED", Some("error"))
    );
    // The user's own turn resets the count: r3, never reported, may report now.
    within("submit", app.submit_text("try again", vec![]))
        .await
        .unwrap();
    let r3 = renders(&app, 3).await[2].clone();
    let out = within("error", app.submit_ui_message(err_msg(&e, &r3)))
        .await
        .unwrap();
    assert_eq!(out, Answered);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// I1 (upstream's `_reported`, tied to the render): the surface a render drew, mounted again
/// (the conversation reopened, the app restarted), does not report again; the model's redraw
/// (a new call) may; an older render (stale) never does.
#[tokio::test]
async fn error_reported_once() {
    let hello = HELLO.to_owned();
    let answers = [
        render("r1"),
        hello.clone(),
        hello.clone(),
        hello.clone(),
        redraw("r2"),
        hello,
    ];
    let server = server_seq(&answers).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    within("draw", app.submit_text("show a form", vec![]))
        .await
        .unwrap();
    let e = error("/components/0");
    let r1 = renders(&app, 1).await[0].clone();
    let out = within("error", app.submit_ui_message(err_msg(&e, &r1)))
        .await
        .unwrap();
    assert_eq!(out, SubmitOutcome::Answered);
    within("submit", app.submit_text("thanks", vec![]))
        .await
        .unwrap();
    let mut again = error("/components/3");
    again["error"]["message"] = json!("Reworded.");
    for m in [&e, &again] {
        let out = within("remount", app.submit_ui_message(err_msg(m, &r1)))
            .await
            .unwrap();
        assert_eq!(out, SubmitOutcome::Dropped);
    }
    within("shutdown", app.shutdown()).await.unwrap();
    drop(app);
    let app = running(dir.path(), &server).await;
    let out = within("after restart", app.submit_ui_message(err_msg(&e, &r1)))
        .await
        .unwrap();
    assert_eq!(out, SubmitOutcome::Dropped);
    // The model draws `form` again (r2): r1 is stale now, r2 reports.
    within("redraw", app.submit_text("draw it again", vec![]))
        .await
        .unwrap();
    let out = within("stale", app.submit_ui_message(err_msg(&e, &r1)))
        .await
        .unwrap();
    assert_eq!(out, SubmitOutcome::Dropped);
    let r2 = renders(&app, 2).await[1].clone();
    let out = within("redrawn", app.submit_ui_message(err_msg(&e, &r2)))
        .await
        .unwrap();
    assert_eq!(out, SubmitOutcome::Answered);
    assert_eq!(framed_turns(&app, FIRST, "ui_error").await.len(), 2);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A render is its `render_ui` result's entry, not its call id: call ids repeat across turns
/// and can be empty (pi-ai's openai-completions writes `""` for a missing id). Two renders of
/// `form` under the same empty call id: the redraw's error reports though the first render's
/// already did, and the first render is stale.
#[tokio::test]
async fn reused_call_id_reports_the_redraw() {
    let hello = HELLO.to_owned();
    let answers = [render(""), hello.clone(), redraw(""), hello];
    let server = server_seq(&answers).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    within("draw", app.submit_text("show a form", vec![]))
        .await
        .unwrap();
    let e = error("/components/0");
    let first = renders(&app, 1).await[0].clone();
    // Its turn's answer draws `form` again, under the same call id.
    let out = within("error", app.submit_ui_message(err_msg(&e, &first)))
        .await
        .unwrap();
    assert_eq!(out, SubmitOutcome::Answered);
    let ids = renders(&app, 2).await;
    assert_ne!(ids[0], ids[1]);
    let out = within("redraw", app.submit_ui_message(err_msg(&e, &ids[1])))
        .await
        .unwrap();
    assert_eq!(out, SubmitOutcome::Answered);
    let out = within("stale", app.submit_ui_message(err_msg(&e, &first)))
        .await
        .unwrap();
    assert_eq!(out, SubmitOutcome::Dropped);
    assert_eq!(framed_turns(&app, FIRST, "ui_error").await.len(), 2);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Errors only from inline surfaces of the conversation shown: a tool view's, or another
/// conversation's (a Home surface), make no turn.
#[tokio::test]
async fn error_sources() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    let b = within("new", app.new_conversation(None)).await.unwrap();
    within("open A", app.open_conversation(FIRST))
        .await
        .unwrap();
    let e = error("/components/0");
    // A tool view's, another conversation's, and one naming a render (an entry id) that drew
    // nothing here.
    for m in [
        msg("tool:2:call_1", None, &e),
        msg("form", Some(&b), &e),
        err_msg(&e, "999999"),
    ] {
        let out = within("error", app.submit_ui_message(m)).await.unwrap();
        assert_eq!(out, SubmitOutcome::Dropped);
    }
    assert!(server.requests().is_empty());
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn agent_function_call_is_not_a_turn() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    let call = json!({"version": "1.0", "callAgentFunction": {
        "surfaceId": "form", "functionCallId": "f1", "callFunction": {"call": "lookup", "args": {}}
    }});
    let err = within("call", app.submit_ui_message(msg("form", None, &call)))
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::Invalid(_)), "{err:?}");
    // Past Rust's shape check, a message upstream's processor refuses (no sourceComponentId)
    // is dropped by the runtime.
    let mut bad = action("save", json!({}), None);
    bad["action"]
        .as_object_mut()
        .unwrap()
        .remove("sourceComponentId");
    let out = within("bad", app.submit_ui_message(msg("form", None, &bad)))
        .await
        .unwrap();
    assert_eq!(out, SubmitOutcome::Dropped);
    assert!(server.requests().is_empty());
    assert!(transcript_of(&app, FIRST).await.is_empty());
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Two quick taps are two turns: actions need real taps, so Rust filters no repeats (M2).
#[tokio::test]
async fn quick_taps_both_go_through() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    let first = action("save", json!({"n": 1}), None);
    let mut again = first.clone();
    again["action"]["timestamp"] = json!("2026-11-28T10:00:00.300Z");
    for m in [&first, &again] {
        let out = within("tap", app.submit_ui_message(msg("form", None, m)))
            .await
            .unwrap();
        assert_eq!(out, SubmitOutcome::Answered);
    }
    assert_eq!(framed_turns(&app, FIRST, "ui_action").await.len(), 2);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// F12: `render_ui`'s update in conversation A changes A's pins of that `surfaceId` only, not
/// conversation B's pin of the same id (Task 4).
#[tokio::test]
async fn render_ui_update_scoped() {
    let hello = HELLO.to_owned();
    let draw = "<a2ui>\nsurface(\"main\")\nroot = Text($/t)\n$/t = \"1\"\n</a2ui>";
    let set = "<a2ui>\nsurface(\"main\")\n$/t = \"2\"\n</a2ui>";
    let answers = [
        tool_call_sse("render_ui", &json!({ "ui": draw })),
        hello.clone(),
        tool_call_sse("render_ui", &json!({ "ui": set })),
        hello,
    ];
    let server = server_seq(&answers).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    let b = within("new", app.new_conversation(None)).await.unwrap();
    within("open A", app.open_conversation(FIRST))
        .await
        .unwrap();
    let out = within("draw", app.submit_text("show it", vec![]))
        .await
        .unwrap();
    assert_eq!(out, SubmitOutcome::Answered);
    let pin = |conversation: &str| UiSurfaceInput {
        catalog_id: BASIC_CATALOG_V1.into(),
        components_json: json!([{"id": "root", "component": "Text", "text": {"@path": "/t"}}])
            .to_string(),
        data_json: json!({"t": "1"}).to_string(),
        surface_key: "main".into(),
        conversation_id: conversation.to_owned(),
    };
    let in_a = app.pin_surface(pin(FIRST)).await.unwrap();
    let in_b = app.pin_surface(pin(&b)).await.unwrap();
    let out = within("update", app.submit_text("set it to 2", vec![]))
        .await
        .unwrap();
    assert_eq!(out, SubmitOutcome::Answered);
    let mut home = app.watch_home();
    let res = tokio::time::timeout(
        Duration::from_secs(5),
        home.wait_for(|h| {
            h.iter()
                .any(|s| s.id == in_a && s.data_json == r#"{"t":"2"}"#)
        }),
    )
    .await
    .map(|r| r.is_ok());
    assert_eq!(res, Ok(true), "A's pin unchanged: {:?}", *home.borrow());
    let h = home.borrow().clone();
    let b_pin = h.iter().find(|s| s.id == in_b).unwrap();
    assert_eq!(b_pin.data_json, r#"{"t":"1"}"#, "B's pin changed");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A notification's tap reaches the runtime's `deliverNotificationTap`: the runtime answers for a
/// task that does not exist (a stale or forged tap) without an error, and a malformed task or key
/// is refused before the runtime is called.
#[tokio::test]
async fn notification_tapped_reaches_the_runtime() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    let key = "0123456789abcdef";
    assert_eq!(
        within("tap", app.notification_tapped("999999", key))
            .await
            .unwrap(),
        "not_found"
    );
    for (task, key) in [
        ("x", key),
        ("042", key),
        ("7", "short"),
        ("7", "a/b0123456789abcd"),
    ] {
        let e = within("tap", app.notification_tapped(task, key))
            .await
            .unwrap_err();
        assert!(matches!(e, AppError::Invalid(_)), "{task} {key}: {e:?}");
    }
    assert!(server.requests().is_empty(), "no model request");
}
