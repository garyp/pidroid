//! Taps on extension slot surfaces run the owner's `onAction` in a `pidroid.ext-run` task, not
//! a model turn (spec §5.6 "Routing", "One runner task"); the run's lease is bound by Rust's
//! own route record and attributed to the extension (spec §5.7).

mod common;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use common::{inline, install, script, test_config, within};
use pidroid_core::agent::SubmitOutcome;
use pidroid_core::app::{App, AppConfig, AppStatus};
use pidroid_core::broker::capability::Defaults;
use pidroid_core::broker::{Broker, ManualClock};
use pidroid_core::ext::ExtTools;
use pidroid_core::policy::{NoticeKind, PolicyStore};
use pidroid_core::surfaces::BASIC_CATALOG_V1;
use pidroid_core::ui::api::types::UiRendererMessage;
use pidroid_core::ui_runs::ROUTE_TTL_MS;
use pidroid_core::ui_slots::{read_slots, SlotEntry, SlotName, SlotSurfaceIn};
use pidroid_core::waker::RecordingPlatform;
use serde_json::{json, Value};
use test_support::ScriptedServer;

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
/// The first listed conversation (Durable's root, 1, is hidden).
const FIRST: &str = "2";

// ---- The run's lease, on the broker ----

fn broker() -> (tempfile::TempDir, Arc<ManualClock>, Arc<Broker>) {
    let dir = tempfile::tempdir().unwrap();
    let store = PolicyStore::open(&dir.path().join("policy.db")).unwrap();
    let clock = Arc::new(ManualClock::new(1_000_000));
    let broker = Broker::new(store, Defaults::default(), clock.clone());
    (dir, clock, broker)
}

fn check(b: &Broker, args: Value) -> Value {
    b.broker_check_for_test(&args.to_string()).unwrap()
}

#[test]
fn run_lease_attributes_to_ext() {
    let (_dir, clock, b) = broker();
    let token = b
        .runs()
        .route("acme", "run:acme/action", FIRST, clock.now())
        .unwrap();
    // The runner's first gate presents the route token; the tool and conversation it claims
    // do not count: Rust's route record names them.
    let v = check(
        &b,
        json!({"taskId": "7", "tool": "run:other/action", "conversationId": "3",
               "routeToken": token, "requests": []}),
    );
    assert_eq!(v["verdict"], "allow", "{v}");
    let lease = v["lease"].as_str().unwrap();
    assert_eq!(b.lease_tool(lease).as_deref(), Some("run:acme/action"));
    assert_eq!(
        b.lease_ext(lease, &ExtTools::default()).as_deref(),
        Some("acme")
    );
    assert_eq!(b.lease_thread(lease).as_deref(), Some(FIRST));
    // A rerun of the same task (its phase after a crash) gets the same lease back.
    let again = check(
        &b,
        json!({"taskId": "7", "tool": "run:acme/action", "routeToken": token, "requests": []}),
    );
    assert_eq!(again["lease"], v["lease"], "{again}");
    // The token is single-use: another task cannot bind it.
    let other = check(
        &b,
        json!({"taskId": "8", "tool": "run:acme/action", "routeToken": token, "requests": []}),
    );
    assert_eq!(other["verdict"], "invalid", "{other}");
    // A run pseudo-tool without a route is refused: no JS call picks its own attribution.
    let forged = check(
        &b,
        json!({"taskId": "9", "tool": "run:acme/action", "requests": []}),
    );
    assert_eq!(forged["verdict"], "invalid", "{forged}");
    // The run's end ends its lease and its record.
    b.cancel_task("7").unwrap();
    assert!(b.lease_tool(lease).is_none());
    assert!(b.runs().run("7").is_none());
}

#[test]
fn route_token_expires() {
    let (_dir, clock, b) = broker();
    let token = b
        .runs()
        .route("acme", "run:acme/action", FIRST, clock.now())
        .unwrap();
    clock.advance_ms(ROUTE_TTL_MS + 1);
    let v = check(
        &b,
        json!({"taskId": "7", "tool": "run:acme/action", "routeToken": token, "requests": []}),
    );
    assert_eq!(v["verdict"], "invalid", "{v}");
}

/// The clock's time, as the route takes it.
trait Now {
    fn now(&self) -> u64;
}

impl Now for ManualClock {
    fn now(&self) -> u64 {
        pidroid_core::broker::Clock::now_ms(self)
    }
}

// ---- Taps, through the App ----

/// Extension `tapper`: its `onAction` records each tap in its own status entry `tapped`, and
/// its tool `wait_here` parks until a signal that never comes.
fn tapper() -> pidroid_core::ext::Snapshot {
    inline(
        "tapper",
        r#"import { defineExtension, defineSignal, defineTool } from "@earendil-works/pi-durable";
import { obj } from "@earendil-works/pi-schema";
import { onAction, setSlot } from "pidroid:ui";
const Never = defineSignal({ name: "tapper.never", version: 1, schema: obj({}) });
export const E = defineExtension({ name: "tapper", tools: [defineTool({
  name: "wait_here", description: "x", parameters: obj({}), replay: "safe",
  execute: async () => ({ kind: "sleep", signals: [Never.key("never")] }),
})] });
let taps = 0;
onAction(async (action, ctx) => {
  taps += 1;
  const seen = { taps, name: action.name, slot: action.slot, key: action.key, context: action.context,
    conversationId: ctx.conversationId, signal: ctx.signal instanceof AbortSignal };
  await setSlot("status", "tapped", { components: [{ id: "root", component: "Text", text: JSON.stringify(seen) }] });
  if (action.name === "boom") throw new Error("kaput");
});
"#,
    )
}

fn text(t: &str) -> SlotSurfaceIn {
    SlotSurfaceIn {
        catalog_id: BASIC_CATALOG_V1.into(),
        components: json!([{"id": "root", "component": "Text", "text": t}]),
        data: json!({}),
    }
}

/// An A2UI v1.0 `ActionMessage` named `name` from surface `surface`.
fn action(surface: &str, name: &str, context: Value) -> Value {
    json!({"version": "1.0", "action": {
        "name": name,
        "surfaceId": surface,
        "sourceComponentId": "go",
        "timestamp": "2026-12-18T10:00:00.000Z",
        "context": context,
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

async fn running(dir: &Path, server: &ScriptedServer) -> Arc<App> {
    let mut cfg = test_config(dir, &server.origin());
    cfg.debug_wake_recheck_ms = Some(200);
    let app = App::new(AppConfig::new(cfg, RecordingPlatform::new()));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    app
}

/// What `tapper`'s `onAction` recorded in its `tapped` entry, once it is there.
async fn tapped(dir: &Path) -> Value {
    within("the tap's run", async {
        loop {
            let entries: Vec<SlotEntry> = read_slots(&dir.join("db"), FIRST, &[]).unwrap();
            if let Some(e) = entries.iter().find(|e| e.key == "tapped") {
                assert_eq!(e.ext, "tapper");
                return serde_json::from_str(e.components[0]["text"].as_str().unwrap()).unwrap();
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
}

#[tokio::test]
async fn slot_tap_routes_to_owner_not_model() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[tapper()]);
    let app = running(dir.path(), &server).await;
    app.debug_slot_set(
        SlotName::AboveComposer,
        "tapper",
        "btn",
        None,
        Some(text("go")),
    )
    .await
    .unwrap();
    let key = "slot:aboveComposer:tapper:btn";
    let out = within(
        "tap",
        app.submit_ui_message(msg(key, Some(FIRST), &action(key, "go", json!({"n": 1})))),
    )
    .await
    .unwrap();
    assert_eq!(out, SubmitOutcome::Answered);
    assert_eq!(
        tapped(dir.path()).await,
        json!({"taps": 1, "name": "go", "slot": "aboveComposer", "key": "btn",
               "context": {"n": 1}, "conversationId": FIRST, "signal": true})
    );
    // No model turn: the conversation is as it was.
    assert!(server.requests().is_empty());
    let transcript = app
        .with_agent(async |a| a.transcript_of(Some(FIRST)).await)
        .await
        .unwrap()
        .unwrap();
    assert!(transcript.is_empty(), "{transcript:?}");
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn tap_on_unknown_slot_key_is_dropped() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[tapper()]);
    let app = running(dir.path(), &server).await;
    app.debug_slot_set(
        SlotName::AboveComposer,
        "tapper",
        "btn",
        None,
        Some(text("go")),
    )
    .await
    .unwrap();
    // No entry under that extension and key: the key names its owner, and the store does not
    // know it, so nothing runs.
    for key in [
        "slot:aboveComposer:a2ui:btn",
        "slot:aboveComposer:tapper:gone",
        "slot:status:tapper:btn",
    ] {
        let out = within(
            "tap",
            app.submit_ui_message(msg(key, Some(FIRST), &action(key, "go", json!({})))),
        )
        .await
        .unwrap();
        assert_eq!(out, SubmitOutcome::Dropped, "{key}");
    }
    // A malformed slot key is refused.
    for key in [
        "slot:footer:tapper:btn",
        "slot:aboveComposer:tapper",
        "slot:aboveComposer:tapper:b:c",
        "slot:aboveComposer::btn",
    ] {
        let err = app
            .submit_ui_message(msg(key, Some(FIRST), &action(key, "go", json!({}))))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("slot"), "{key}: {err}");
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    let entries = read_slots(&dir.path().join("db"), FIRST, &[]).unwrap();
    assert!(entries.iter().all(|e| e.key != "tapped"), "{entries:?}");
    assert!(server.requests().is_empty());
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn throwing_handler_adds_notice_naming_ext() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[tapper()]);
    let app = running(dir.path(), &server).await;
    app.debug_slot_set(SlotName::Status, "tapper", "btn", None, Some(text("go")))
        .await
        .unwrap();
    let key = "slot:status:tapper:btn";
    within(
        "tap",
        app.submit_ui_message(msg(key, Some(FIRST), &action(key, "boom", json!({})))),
    )
    .await
    .unwrap();
    let kind = NoticeKind::ExtensionMessage.as_str();
    let mut rx = app.watch_inbox();
    let inbox = within(
        "the run's notice",
        rx.wait_for(|i| i.notices.iter().any(|n| n.kind == kind)),
    )
    .await
    .unwrap()
    .clone();
    let notice = inbox.notices.iter().find(|n| n.kind == kind).unwrap();
    assert!(notice.body.starts_with("tapper: "), "{notice:?}");
    assert!(notice.body.contains("kaput"), "{notice:?}");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// One Anthropic SSE answer that calls `tool` with no arguments.
fn tool_call_sse(tool: &str) -> String {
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
            json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{}"}}),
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

/// The agent closed while it waits only on a parked call (no UI attached): a tap reopens it and
/// runs the handler.
#[tokio::test]
async fn slot_tap_wakes_closed_agent() {
    let server = ScriptedServer::start(vec![(
        "/v1/messages",
        vec![script(&tool_call_sse("wait_here"))],
    )])
    .await;
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[tapper()]);
    let app = running(dir.path(), &server).await;
    app.debug_slot_set(SlotName::Status, "tapper", "btn", None, Some(text("go")))
        .await
        .unwrap();
    let out = within("submit", app.submit("wait", "r1")).await.unwrap();
    assert_eq!(out, SubmitOutcome::Parked);
    within("suspended", async {
        while !app.debug_suspended() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    let key = "slot:status:tapper:btn";
    within(
        "tap",
        app.submit_ui_message(msg(key, Some(FIRST), &action(key, "go", json!({})))),
    )
    .await
    .unwrap();
    assert_eq!(tapped(dir.path()).await["taps"], 1);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A tap on a chat surface still becomes a model turn.
#[tokio::test]
async fn chat_tap_still_makes_a_turn() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[tapper()]);
    let app = running(dir.path(), &server).await;
    let out = within(
        "tap",
        app.submit_ui_message(msg("form", None, &action("form", "go", json!({})))),
    )
    .await
    .unwrap();
    assert_eq!(out, SubmitOutcome::Answered);
    assert_eq!(server.requests().len(), 1);
    within("shutdown", app.shutdown()).await.unwrap();
}
