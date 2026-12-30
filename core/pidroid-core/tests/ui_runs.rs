//! Taps on extension slot surfaces run the owner's `onAction` in a `pidroid.ext-run` task, not
//! a model turn (spec §5.6 "Routing", "One runner task"); the run's lease is bound by Rust's
//! own route record and attributed to the extension (spec §5.7). A run's dialogs show as its
//! conversation's custom input, one at a time, and survive the agent closing and the process
//! restarting; turning the extension off or replacing it, and Stop, abort its runs. Commands
//! extensions register list in the `/` sheet with clash suffixes and run in their own runs,
//! each with a row in its conversation that holds its approval cards.

use crate::common;
use crate::common::ByKind;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use common::{inline, install, script, test_config, within, Answers};
use pidroid_core::agent::{BootGate, SubmitOutcome};
use pidroid_core::app::{App, AppConfig, AppError, AppStatus};
use pidroid_core::broker::capability::Defaults;
use pidroid_core::broker::{ApprovalAnswer, Broker, Clock, GrantScope, ManualClock, SystemClock};
use pidroid_core::datadir::DataDir;
use pidroid_core::ext::{ExtTools, ExtensionStore};
use pidroid_core::policy::PolicyStore;
use pidroid_core::runtime::Message;
use pidroid_core::surfaces::BASIC_CATALOG_V1;
use pidroid_core::ui::api::types::{UiCommand, UiCustomInput, UiItemKind, UiRunRow};
use pidroid_core::ui::api::types::{UiConversationMeta, UiRendererMessage, UiSlots};
use pidroid_core::ui::Answer;
use pidroid_core::ui_runs::{
    read_custom_input, read_dialogs, read_live_runs, RunRecord, UiRunNotice, ROUTE_TTL_MS,
};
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

/// The route of a tap on `acme`'s surface in the first conversation.
fn acme_tap() -> RunRecord {
    RunRecord {
        ext: "acme".into(),
        version: "1.0.0".into(),
        tool: "run:acme/action".into(),
        conversation: FIRST.into(),
        thread: FIRST.into(),
    }
}

fn check(b: &Broker, args: Value) -> Value {
    b.broker_check_for_test(&args.to_string()).unwrap()
}

#[test]
fn run_lease_attributes_to_ext() {
    let (_dir, clock, b) = broker();
    let token = b.runs().route(acme_tap(), clock.now()).unwrap();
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
    // A gate of the run's task without the token is refused, whatever tool it names: nothing
    // reaches the run's lease by naming its task.
    let tokenless = check(&b, json!({"taskId": "7", "tool": "write", "requests": []}));
    assert_eq!(tokenless["verdict"], "invalid", "{tokenless}");
    // The run's end ends its lease and its record.
    b.cancel_task("7").unwrap();
    assert!(b.lease_tool(lease).is_none());
    assert!(b.runs().run("7").unwrap().is_none());
    let ended = check(
        &b,
        json!({"taskId": "7", "tool": "run:acme/action", "routeToken": token, "requests": []}),
    );
    assert_eq!(ended["verdict"], "invalid", "{ended}");
}

/// A run asks for its own extension's paths only: Rust's route names the extension, whatever
/// tool the gate claims.
#[test]
fn a_run_asks_for_its_own_extensions_paths_only() {
    let (_dir, clock, b) = broker();
    let ask = |task: &str, path: &str| {
        let token = b.runs().route(acme_tap(), clock.now()).unwrap();
        check(
            &b,
            json!({"taskId": task, "tool": "run:other/action", "routeToken": token, "requests": [
                {"verb": "read", "path": path, "args": {"card": {"title": "T", "rows": []}}}]}),
        )
    };
    let other = ask("7", "/ext/other/notes");
    assert_eq!(other["verdict"], "invalid", "{other}");
    assert!(b.pending().unwrap().is_empty());
    let own = ask("8", "/ext/acme/notes");
    assert_eq!(own["verdict"], "ask", "{own}");
}

/// A bound run is stored: after the agent closes (or the runtime or the process restarts), a
/// new broker over the same `policy.db` binds the rerun's gate to the same record, and only
/// with the run's token.
#[test]
fn bound_run_survives_a_new_broker() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("policy.db");
    let clock = Arc::new(ManualClock::new(1_000_000));
    let token = {
        let b = Broker::new(
            PolicyStore::open(&db).unwrap(),
            Defaults::default(),
            clock.clone(),
        );
        let token = b.runs().route(acme_tap(), clock.now()).unwrap();
        let v = check(
            &b,
            json!({"taskId": "7", "tool": "run:acme/action", "routeToken": token, "requests": []}),
        );
        assert_eq!(v["verdict"], "allow", "{v}");
        token
    };
    // Past the route's time too: the stored run does not expire.
    clock.advance_ms(ROUTE_TTL_MS * 10);
    let b = Broker::new(
        PolicyStore::open(&db).unwrap(),
        Defaults::default(),
        clock.clone(),
    );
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
    assert_eq!(b.runs().run("7").unwrap(), Some(acme_tap()));
    let wrong = check(
        &b,
        json!({"taskId": "7", "tool": "run:acme/action", "routeToken": "0".repeat(32),
               "requests": []}),
    );
    assert_eq!(wrong["verdict"], "invalid", "{wrong}");
    let tokenless = check(&b, json!({"taskId": "7", "tool": "write", "requests": []}));
    assert_eq!(tokenless["verdict"], "invalid", "{tokenless}");
}

#[test]
fn route_token_expires() {
    let (_dir, clock, b) = broker();
    let token = b.runs().route(acme_tap(), clock.now()).unwrap();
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
        r#"import { defineSignal, defineTool } from "@earendil-works/pi-durable";
import { obj } from "@earendil-works/pi-schema";
import { definePiDroidExtension } from "pidroid:extension";
import { setSlot } from "pidroid:ui";
const Never = defineSignal({ name: "tapper.never", version: 1, schema: obj({}) });
const waitHere = defineTool({
  name: "wait_here", description: "x", parameters: obj({}), replay: "safe",
  execute: async () => ({ kind: "sleep", signals: [Never.key("never")] }),
});
let taps = 0;
const tap = async (action, ctx) => {
  taps += 1;
  const seen = { taps, name: action.name, slot: action.slot, key: action.key, context: action.context,
    conversationId: ctx.conversationId, signal: ctx.signal instanceof AbortSignal };
  await setSlot("status", "tapped", { components: [{ id: "root", component: "Text", text: JSON.stringify(seen) }] });
  if (action.name === "boom") throw new Error("kaput");
  if (action.name === "say") ctx.ui.notify("hi there", "warning");
};
export default definePiDroidExtension({ name: "tapper", tools: [waitHere], onAction: tap });
"#,
    )
}

/// `snap` with `version` in its package.json.
fn at_version(mut snap: pidroid_core::ext::Snapshot, version: &str) -> pidroid_core::ext::Snapshot {
    let pkg = snap.files.get_mut("package.json").unwrap();
    let mut v: Value = serde_json::from_slice(pkg).unwrap();
    v["version"] = json!(version);
    *pkg = serde_json::to_vec(&v).unwrap();
    snap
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

/// The next run message `rx` receives.
async fn next_notice(rx: &mut tokio::sync::broadcast::Receiver<UiRunNotice>) -> UiRunNotice {
    within("the run's message", rx.recv()).await.unwrap()
}

#[tokio::test]
async fn throwing_handler_sends_message_naming_ext() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[tapper()]);
    let app = running(dir.path(), &server).await;
    app.debug_slot_set(SlotName::Status, "tapper", "btn", None, Some(text("go")))
        .await
        .unwrap();
    let mut rx = app.watch_run_notices();
    let key = "slot:status:tapper:btn";
    within(
        "tap",
        app.submit_ui_message(msg(key, Some(FIRST), &action(key, "boom", json!({})))),
    )
    .await
    .unwrap();
    assert_eq!(
        next_notice(&mut rx).await,
        UiRunNotice {
            conversation_id: FIRST.into(),
            ext: "tapper".into(),
            level: "error".into(),
            message: "Failed: kaput".into(),
        }
    );
    // Nothing is stored: the Inbox has no notice of it.
    let inbox = app.watch_inbox().borrow().clone();
    assert!(inbox.notices.is_empty(), "{:?}", inbox.notices);
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn notify_sends_transient_message() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[tapper()]);
    let app = running(dir.path(), &server).await;
    app.debug_slot_set(SlotName::Status, "tapper", "btn", None, Some(text("go")))
        .await
        .unwrap();
    let mut rx = app.watch_run_notices();
    let key = "slot:status:tapper:btn";
    within(
        "tap",
        app.submit_ui_message(msg(key, Some(FIRST), &action(key, "say", json!({})))),
    )
    .await
    .unwrap();
    assert_eq!(
        next_notice(&mut rx).await,
        UiRunNotice {
            conversation_id: FIRST.into(),
            ext: "tapper".into(),
            level: "warning".into(),
            message: "hi there".into(),
        }
    );
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A hot reinstall to a version that sets no `onAction` drops the old version's handler: a tap
/// then fails for want of one.
#[tokio::test]
async fn reinstall_without_handler_drops_old_handler() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let dir = tempfile::tempdir().unwrap();
    let bare = inline(
        "tapper",
        r#"import { defineExtension } from "@earendil-works/pi-durable";
export const E = defineExtension({ name: "tapper", tools: [] });
"#,
    );
    // The later install is the active one: 1.0.0, with its handler.
    install(dir.path(), &[at_version(bare, "1.0.1"), tapper()]);
    let app = running(dir.path(), &server).await;
    within(
        "activate",
        app.with_agent(async |a| a.activate("tapper", "1.0.1").await),
    )
    .await
    .unwrap()
    .unwrap();
    app.debug_slot_set(SlotName::Status, "tapper", "btn", None, Some(text("go")))
        .await
        .unwrap();
    let mut rx = app.watch_run_notices();
    let key = "slot:status:tapper:btn";
    within(
        "tap",
        app.submit_ui_message(msg(key, Some(FIRST), &action(key, "go", json!({})))),
    )
    .await
    .unwrap();
    let notice = next_notice(&mut rx).await;
    assert_eq!(notice.ext, "tapper");
    assert!(notice.message.contains("no handler"), "{notice:?}");
    let entries = read_slots(&dir.path().join("db"), FIRST, &[]).unwrap();
    assert!(entries.iter().all(|e| e.key != "tapped"), "{entries:?}");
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

// ---- Dialogs ----

/// Extension `asker`: a tap on `ask` asks for a colour and a name, then shows both in its
/// status entry `answered`; each pass of the handler counts itself in `passes`.
fn asker() -> pidroid_core::ext::Snapshot {
    inline(
        "asker",
        r#"import { definePiDroidExtension } from "pidroid:extension";
import { setSlot } from "pidroid:ui";
const tap = async (action, ctx) => {
  if (action.name !== "ask") return;
  const colour = await ctx.ui.select("Colour", ["red", "green"]);
  const name = await ctx.ui.input("Name");
  await setSlot("status", "answered", { components: [{ id: "root", component: "Text", text: JSON.stringify({ colour, name }) }] });
};
export default definePiDroidExtension({ name: "asker", onAction: tap });
"#,
    )
}

fn policy_db(dir: &Path) -> std::path::PathBuf {
    dir.join("policy").join("policy.db")
}

/// The custom input the first conversation shows now.
fn shown(dir: &Path) -> Option<UiCustomInput> {
    read_custom_input(&policy_db(dir), FIRST).unwrap()
}

/// Waits until the first conversation shows dialog `n` (of any run), and returns it.
async fn shows(dir: &Path, n: u32) -> UiCustomInput {
    within("the dialog", async {
        loop {
            if let Some(c) = shown(dir).filter(|c| c.n == n) {
                return c;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
}

/// How many dialogs wait in the first conversation, the one shown included.
fn waiting(dir: &Path) -> i64 {
    let c = rusqlite::Connection::open(policy_db(dir)).unwrap();
    c.query_row(
        "SELECT COUNT(*) FROM asks WHERE conversation = ?1 AND kind = 'dialog' AND state = 'waiting'",
        [FIRST],
        |r| r.get(0),
    )
    .unwrap()
}

/// Sets the tests stamp of the installed `name` 1.0.0 (no agent running).
fn set_tests_stamp(dir: &Path, name: &str, stamp: &str) {
    let data = Arc::new(DataDir::open(dir.to_path_buf()).unwrap());
    let policy = PolicyStore::in_data_dir(data.clone()).unwrap();
    let store = ExtensionStore::new(data, policy).unwrap();
    store.set_tests_stamp(name, "1.0.0", stamp).unwrap();
}

/// The stored runs.
fn runs(dir: &Path) -> i64 {
    let c = rusqlite::Connection::open(policy_db(dir)).unwrap();
    c.query_row("SELECT COUNT(*) FROM ext_runs", [], |r| r.get(0))
        .unwrap()
}

/// Taps `asker`'s status button with action `ask`.
async fn ask(app: &App) {
    let key = "slot:status:asker:btn";
    let out = within(
        "tap",
        app.submit_ui_message(msg(key, Some(FIRST), &action(key, "ask", json!({})))),
    )
    .await
    .unwrap();
    assert_eq!(out, SubmitOutcome::Answered);
}

/// What `asker` recorded in its `answered` entry, once it is there.
async fn answered(dir: &Path) -> Value {
    within("the run's end", async {
        loop {
            let entries: Vec<SlotEntry> = read_slots(&dir.join("db"), FIRST, &[]).unwrap();
            if let Some(e) = entries.iter().find(|e| e.key == "answered") {
                return serde_json::from_str(e.components[0]["text"].as_str().unwrap()).unwrap();
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
}

/// Run `id`'s Durable status.
async fn task_status(app: &App, id: &str) -> String {
    let out = app
        .with_agent_reopened(async |a| {
            a.debug_call("agent", "debugTaskStatus", &json!([id]).to_string())
                .await
        })
        .await
        .unwrap()
        .unwrap();
    serde_json::from_str(&out).unwrap()
}

async fn with_button(app: &App) {
    app.debug_slot_set(SlotName::Status, "asker", "btn", None, Some(text("ask")))
        .await
        .unwrap();
}

/// A dialog answered after the agent closed, and another after the process restarted, reach
/// the right `await`s: the run finishes with both answers, and an answered dialog does not
/// show again.
#[tokio::test]
async fn answer_after_agent_close_resumes_run() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[asker()]);
    let app = running(dir.path(), &server).await;
    with_button(&app).await;
    ask(&app).await;
    let first = shows(dir.path(), 1).await;
    assert_eq!(first.ext, "asker");
    // Not a tool call: the extension itself asks.
    assert_eq!(first.asker, "asker extension");
    assert_eq!(first.title.as_deref(), Some("Colour"));
    assert_eq!(first.catalog_id, BASIC_CATALOG_V1);
    assert!(first.components_json.contains("green"), "{first:?}");
    // The run sleeps on its signal: the agent closes for real.
    within("suspended", async {
        while !app.debug_suspended() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    within(
        "answer",
        app.answer_custom_input(
            &first.run_id,
            1,
            Some(
                json!({"name": "select", "context": {"index": 1}, "sourceComponentId": "option_1"}),
            ),
        ),
    )
    .await
    .unwrap();
    let second = shows(dir.path(), 2).await;
    assert_eq!(second.run_id, first.run_id);
    assert_eq!(second.title.as_deref(), Some("Name"));
    // An answered dialog is gone: answering it again is refused.
    let again = app
        .answer_custom_input(
            &first.run_id,
            1,
            Some(json!({"name": "select", "context": {}, "sourceComponentId": "option_1"})),
        )
        .await
        .unwrap_err();
    assert!(again.to_string().contains("not showing"), "{again}");
    within("shutdown", app.shutdown()).await.unwrap();

    // The process restarts: the dialog still shows, and its answer reaches the run.
    let app = running(dir.path(), &server).await;
    assert_eq!(shown(dir.path()), Some(second.clone()));
    within(
        "answer",
        app.answer_custom_input(
            &second.run_id,
            2,
            Some(json!({"name": "submit", "context": {"value": "Ann"}, "sourceComponentId": "ok"})),
        ),
    )
    .await
    .unwrap();
    assert_eq!(
        answered(dir.path()).await,
        json!({"colour": "green", "name": "Ann"})
    );
    within("the run's record ends", async {
        while runs(dir.path()) > 0 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert_eq!(shown(dir.path()), None);
    assert!(server.requests().is_empty());
    within("shutdown", app.shutdown()).await.unwrap();
}

/// An answer the runtime refuses leaves the dialog in every slot push, so the view holding what
/// the user typed stays.
#[cfg(feature = "test-hooks")]
#[tokio::test]
async fn refused_answer_keeps_dialog_in_every_push() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[asker()]);
    let app = running(dir.path(), &server).await;
    with_button(&app).await;
    ask(&app).await;
    let first = shows(dir.path(), 1).await;
    let (tx, mut pushes) = tokio::sync::mpsc::unbounded_channel();
    app.watch_ui_slots(FIRST, &tokio::runtime::Handle::current(), move |s| {
        tx.send(s).is_ok()
    })
    .unwrap();
    let shown_first = within("the slots", pushes.recv()).await.unwrap();
    assert!(shown_first.custom_input.is_some());
    // The Inbox shows the dialog too: every value it takes is collected.
    let mut inbox = app.watch_inbox();
    within("the dialog", inbox.wait_for(|i| !i.dialogs().is_empty()))
        .await
        .unwrap();
    let (inbox_tx, mut inboxes) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        while inbox.changed().await.is_ok() {
            let _ = inbox_tx.send(inbox.borrow_and_update().clone());
        }
    });
    within(
        "the fault",
        app.with_agent_reopened(async |a| a.debug_fail_storage_commits(1)),
    )
    .await
    .unwrap();
    // As the UI answers it: through the app, which keeps the dialog on screen meanwhile.
    let refused = within("answer", app.answer_custom_input(&first.run_id, 1, None)).await;
    assert!(refused.is_err(), "{refused:?}");
    assert_eq!(shown(dir.path()).as_ref(), Some(&first));
    tokio::time::sleep(Duration::from_millis(500)).await;
    while let Ok(push) = pushes.try_recv() {
        assert!(push.custom_input.is_some(), "a push without the dialog");
    }
    while let Ok(value) = inboxes.try_recv() {
        assert!(!value.dialogs().is_empty(), "an Inbox without the dialog");
    }
    within("shutdown", app.shutdown()).await.unwrap();
}

/// One custom input per conversation: a second run's dialog waits behind the first, and each
/// next dialog joins the back of the queue. A tap inside the custom input is its answer.
#[tokio::test]
async fn second_dialog_queues() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[asker()]);
    let app = running(dir.path(), &server).await;
    with_button(&app).await;
    ask(&app).await;
    let a = shows(dir.path(), 1).await;
    ask(&app).await;
    within("the second run's dialog", async {
        while waiting(dir.path()) < 2 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    // The first still shows.
    assert_eq!(shown(dir.path()).unwrap().run_id, a.run_id);
    // Only a tool call's dialog is reported as asking.
    assert!(ui_slots(&app).await.asking_tasks.is_empty());
    // Only the dialog shown can be answered.
    let b_id = {
        let c = rusqlite::Connection::open(policy_db(dir.path())).unwrap();
        c.query_row(
            "SELECT task_id FROM ext_runs WHERE task_id <> ?1",
            [&a.run_id],
            |r| r.get::<_, String>(0),
        )
        .unwrap()
    };
    let early = app.answer_custom_input(&b_id, 1, None).await.unwrap_err();
    assert!(early.to_string().contains("not showing"), "{early}");
    // A cancel of the first: its run asks its second dialog, behind the other run's first.
    within("cancel", app.answer_custom_input(&a.run_id, 1, None))
        .await
        .unwrap();
    within("the queue moves", async {
        loop {
            match shown(dir.path()) {
                Some(c) if c.run_id == b_id && waiting(dir.path()) == 2 => return,
                _ => tokio::time::sleep(Duration::from_millis(50)).await,
            }
        }
    })
    .await;
    // A tap inside the custom input answers it.
    let key = format!("custom:{b_id}:1");
    let select = |index: u32| {
        let mut tap = action(&key, "select", json!({"index": index}));
        tap["action"]["sourceComponentId"] = json!(format!("option_{index}"));
        tap
    };
    let out = within(
        "tap",
        app.submit_ui_message(msg(&key, Some(FIRST), &select(0))),
    )
    .await
    .unwrap();
    assert_eq!(out, SubmitOutcome::Answered);
    let next = shows(dir.path(), 2).await;
    assert_eq!(next.run_id, a.run_id);
    // A stale tap is dropped.
    let out = app
        .submit_ui_message(msg(&key, Some(FIRST), &select(1)))
        .await
        .unwrap();
    assert_eq!(out, SubmitOutcome::Dropped);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Waits until the first conversation's list row has `waiting` `want`.
async fn listed_waiting(
    list: &mut tokio::sync::watch::Receiver<Arc<Vec<UiConversationMeta>>>,
    want: bool,
) {
    within(&format!("the row waits: {want}"), async {
        loop {
            if list
                .borrow_and_update()
                .iter()
                .any(|r| r.id == FIRST && r.waiting == want)
            {
                return;
            }
            if list.changed().await.is_err() {
                panic!("the list ended");
            }
        }
    })
    .await;
}

/// A conversation's list row is `waiting` from its first dialog until its run has none left,
/// and the list follows each change without a reload.
#[tokio::test]
async fn conversation_meta_waiting_follows_custom_input() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[asker()]);
    let app = running(dir.path(), &server).await;
    let mut list = app.watch_conversations();
    listed_waiting(&mut list, false).await;
    with_button(&app).await;
    ask(&app).await;
    let first = shows(dir.path(), 1).await;
    listed_waiting(&mut list, true).await;
    // Answering the first dialog leaves the run's second one waiting.
    within("answer", app.answer_custom_input(&first.run_id, 1, None))
        .await
        .unwrap();
    shows(dir.path(), 2).await;
    listed_waiting(&mut list, true).await;
    // Cancelling the last dialog ends the wait.
    within("cancel", app.answer_custom_input(&first.run_id, 2, None))
        .await
        .unwrap();
    listed_waiting(&mut list, false).await;
    // A run aborted while it waits ends the wait too.
    ask(&app).await;
    shows(dir.path(), 1).await;
    listed_waiting(&mut list, true).await;
    within("stop", app.stop_turn(FIRST)).await.unwrap();
    listed_waiting(&mut list, false).await;
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A new version of an extension made active, or the extension turned off, aborts its parked
/// runs and clears their custom input: a rerun never replays answers into changed code.
#[tokio::test]
async fn reinstall_aborts_parked_run_and_clears_input() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let dir = tempfile::tempdir().unwrap();
    // The later install is the active one: 1.0.0.
    install(dir.path(), &[at_version(asker(), "1.0.1"), asker()]);
    let app = running(dir.path(), &server).await;
    with_button(&app).await;
    ask(&app).await;
    let first = shows(dir.path(), 1).await;
    within(
        "activate",
        // The parked run lets the agent close: reopened, as the Settings screen's call is.
        app.with_agent_reopened(async |a| a.activate("asker", "1.0.1").await),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(shown(dir.path()), None);
    assert_eq!(runs(dir.path()), 0);
    within("aborted", async {
        while task_status(&app, &first.run_id).await != "terminal:aborted" {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    let late = app
        .answer_custom_input(&first.run_id, 1, None)
        .await
        .unwrap_err();
    assert!(late.to_string().contains("not showing"), "{late}");

    // The same for turning it off.
    with_button(&app).await;
    ask(&app).await;
    let second = shows(dir.path(), 1).await;
    within(
        "deactivate",
        app.with_agent_reopened(async |a| a.deactivate("asker").await),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(shown(dir.path()), None);
    assert_eq!(runs(dir.path()), 0);
    within("aborted", async {
        while task_status(&app, &second.run_id).await != "terminal:aborted" {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Stop aborts the conversation's runs and clears their custom input.
#[tokio::test]
async fn stop_cancels_runs() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[asker()]);
    let app = running(dir.path(), &server).await;
    with_button(&app).await;
    ask(&app).await;
    let first = shows(dir.path(), 1).await;
    within("stop", app.stop_turn(FIRST)).await.unwrap();
    assert_eq!(shown(dir.path()), None);
    assert_eq!(runs(dir.path()), 0);
    within("aborted", async {
        while task_status(&app, &first.run_id).await != "terminal:aborted" {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    within("shutdown", app.shutdown()).await.unwrap();
}

/// At agent open, a stored run whose Durable task is gone is forgotten.
#[tokio::test]
async fn open_sweeps_runs_whose_task_is_gone() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[asker()]);
    {
        let clock = Arc::new(ManualClock::new(1_000_000));
        let b = Broker::new(
            PolicyStore::open(&policy_db(dir.path())).unwrap(),
            Defaults::default(),
            clock.clone(),
        );
        let mut record = acme_tap();
        record.ext = "asker".into();
        record.tool = "run:asker/action".into();
        let token = b.runs().route(record, clock.now()).unwrap();
        let v = check(
            &b,
            json!({"taskId": "999", "tool": "run:asker/action", "routeToken": token,
                   "requests": []}),
        );
        assert_eq!(v["verdict"], "allow", "{v}");
    }
    assert_eq!(runs(dir.path()), 1);
    let app = running(dir.path(), &server).await;
    assert_eq!(runs(dir.path()), 0);
    within("shutdown", app.shutdown()).await.unwrap();
}

// ---- Runs refused at their gate ----

/// What a watcher gets for a run of `ext` whose gate refused it.
fn did_not_run(ext: &str) -> UiRunNotice {
    UiRunNotice {
        conversation_id: FIRST.into(),
        ext: ext.into(),
        level: "error".into(),
        message: "Didn't run. Try again.".into(),
    }
}

/// An app on `clock` with `tapper`'s button, its scheduling paused, after a tap on it: the run's
/// task is stored and has not reached its gate.
async fn tapped_while_paused(
    dir: &Path,
    server: &ScriptedServer,
    clock: Arc<ManualClock>,
) -> Arc<App> {
    let mut cfg = test_config(dir, &server.origin());
    cfg.clock = clock;
    let app = App::new(AppConfig::new(cfg, RecordingPlatform::new()));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    app.debug_slot_set(SlotName::Status, "tapper", "btn", None, Some(text("go")))
        .await
        .unwrap();
    within("pause", app.debug_awake_pause()).await;
    let key = "slot:status:tapper:btn";
    within(
        "tap",
        app.submit_ui_message(msg(key, Some(FIRST), &action(key, "go", json!({})))),
    )
    .await
    .unwrap();
    app
}

/// The one message `rx` gets, and no `onAction` ran.
async fn refused_once(dir: &Path, rx: &mut tokio::sync::broadcast::Receiver<UiRunNotice>) {
    assert_eq!(next_notice(rx).await, did_not_run("tapper"));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(rx.try_recv().is_err());
    let entries = read_slots(&dir.join("db"), FIRST, &[]).unwrap();
    assert!(entries.iter().all(|e| e.key != "tapped"), "{entries:?}");
}

#[tokio::test]
async fn expired_route_says_the_run_did_not_run() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[tapper()]);
    let clock = Arc::new(ManualClock::new(1_000_000));
    let app = tapped_while_paused(dir.path(), &server, clock.clone()).await;
    let mut rx = app.watch_run_notices();
    clock.advance_ms(ROUTE_TTL_MS + 1);
    within("keep going", app.keep_going()).await;
    refused_once(dir.path(), &mut rx).await;
    within("shutdown", app.shutdown()).await.unwrap();
}

/// The route is in memory, so a run whose process ended before its gate is refused when the next
/// one starts, which is before the UI watches: the message waits for the first watcher.
#[tokio::test]
async fn route_lost_with_the_process_says_the_run_did_not_run() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[tapper()]);
    let clock = Arc::new(ManualClock::new(1_000_000));
    let app = tapped_while_paused(dir.path(), &server, clock).await;
    within("shutdown", app.shutdown()).await.unwrap();

    let app = running(dir.path(), &server).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let mut rx = app.watch_run_notices();
    refused_once(dir.path(), &mut rx).await;
    within("shutdown", app.shutdown()).await.unwrap();
}

// ---- Commands ----

/// Extension `name` registering `review` (and, for `alpha`, `plan` too): each run records the
/// extension and its args in its own status entry `ran-<name>`.
fn reviewer(name: &str) -> pidroid_core::ext::Snapshot {
    let plan = if name == "alpha" {
        r#"plan: { description: "Plan first", handler: async () => {} },"#
    } else {
        ""
    };
    inline(
        name,
        &format!(
            r#"import {{ definePiDroidExtension }} from "pidroid:extension";
import {{ setSlot }} from "pidroid:ui";
export default definePiDroidExtension({{ name: "{name}", commands: {{ review: {{
  description: "{name} reviews",
  handler: async (args, ctx) => {{
    const seen = {{ ext: "{name}", args, conversationId: ctx.conversationId }};
    await setSlot("status", "ran-{name}", {{ components: [{{ id: "root", component: "Text", text: JSON.stringify(seen) }}] }});
  }},
}}, {plan} }} }});
"#
        ),
    )
}

/// What extension `ext`'s command recorded in its `ran-<ext>` entry, once it is there.
async fn ran(dir: &Path, ext: &str) -> Value {
    let key = format!("ran-{ext}");
    within("the command's run", async {
        loop {
            let entries: Vec<SlotEntry> = read_slots(&dir.join("db"), FIRST, &[]).unwrap();
            if let Some(e) = entries.iter().find(|e| e.key == key) {
                return serde_json::from_str(e.components[0]["text"].as_str().unwrap()).unwrap();
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
}

/// The app's command list once it holds `n` commands.
async fn commands(app: &App, n: usize) -> Vec<UiCommand> {
    within("the command list", async {
        loop {
            let list = app.commands();
            if list.len() == n {
                return list;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
}

/// The shown conversation's run rows, once `pick` accepts them.
async fn run_rows(app: &App, pick: impl Fn(&[UiRunRow]) -> bool) -> Vec<UiRunRow> {
    let mut rx = app.watch_conversation();
    within("the run rows", async {
        loop {
            let rows: Vec<UiRunRow> = rx
                .borrow_and_update()
                .items
                .iter()
                .filter(|i| i.kind == UiItemKind::Run)
                .filter_map(|i| i.run.clone())
                .collect();
            if pick(&rows) {
                return rows;
            }
            rx.changed().await.unwrap();
        }
    })
    .await
}

/// Two extensions registering `review` both stay runnable: the one loaded first lists as
/// `/review:1`, the other as `/review:2`, and each id runs its own extension's handler. A name
/// only one extension registers stays bare.
#[tokio::test]
async fn clashing_commands_get_suffixes_and_route_correctly() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[reviewer("alpha"), reviewer("beta")]);
    let app = running(dir.path(), &server).await;
    let list = commands(&app, 3).await;
    let order = app.with_agent(async |a| a.ext_load_order()).await.unwrap();
    let alpha_first =
        order.iter().position(|e| e == "alpha") < order.iter().position(|e| e == "beta");
    let (first, second) = if alpha_first {
        ("alpha", "beta")
    } else {
        ("beta", "alpha")
    };
    let labels: Vec<(&str, &str, &str)> = list
        .iter()
        .map(|c| (c.id.as_str(), c.label.as_str(), c.ext.as_str()))
        .collect();
    let review = |ext: &str| format!("{ext}/review");
    assert!(
        labels.contains(&(review(first).as_str(), "/review:1", first)),
        "{labels:?}"
    );
    assert!(
        labels.contains(&(review(second).as_str(), "/review:2", second)),
        "{labels:?}"
    );
    assert!(
        labels.contains(&("alpha/plan", "/plan", "alpha")),
        "{labels:?}"
    );
    let beta = list.iter().find(|c| c.id == "beta/review").unwrap();
    assert_eq!(beta.description, "beta reviews");

    within("run", app.run_command(FIRST, "beta/review", "the diff"))
        .await
        .unwrap();
    assert_eq!(
        ran(dir.path(), "beta").await,
        json!({"ext": "beta", "args": "the diff", "conversationId": FIRST})
    );
    within("run", app.run_command(FIRST, "alpha/review", ""))
        .await
        .unwrap();
    assert_eq!(ran(dir.path(), "alpha").await["ext"], "alpha");
    // An id the list does not hold runs nothing.
    let err = within("run", app.run_command(FIRST, "gamma/review", ""))
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::Invalid(_)), "{err:?}");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A page labels run rows from the command list, which it reads again on each
/// `watch_extensions` event: a change of the list alone fires one.
#[tokio::test]
async fn command_list_change_republishes_installed() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let dir = tempfile::tempdir().unwrap();
    let grower = inline(
        "grower",
        r#"import { definePiDroidExtension } from "pidroid:extension";
export default definePiDroidExtension({
  name: "grower",
  commands: { grow: { description: "Adds a command", handler: async () => {} } },
});
"#,
    );
    install(dir.path(), &[grower]);
    let app = running(dir.path(), &server).await;
    commands(&app, 1).await;
    let mut installed = app.watch_extensions();
    within("installed", installed.wait_for(|l| !l.is_empty()))
        .await
        .unwrap();
    installed.mark_unchanged();
    // The runtime reports a longer list, and nothing in the store changes.
    let grown = |name: &str| serde_json::json!({"ext": "grower", "name": name, "description": "d"});
    let args = serde_json::json!({"commands": [grown("grow"), grown("grown")]});
    app.with_agent(async |a| {
        a.debug_host_call("ui_commands", Message::json(args.to_string()))
            .await
            .map(|_| ())
    })
    .await
    .unwrap()
    .unwrap();
    within("republished", installed.changed()).await.unwrap();
    assert_eq!(app.commands().len(), 2);
    // There is no cap on the number of commands: one report carries them all.
    let many: Vec<_> = (0..600).map(|i| grown(&format!("c{i}"))).collect();
    let args = serde_json::json!({ "commands": many });
    app.with_agent(async |a| {
        a.debug_host_call("ui_commands", Message::json(args.to_string()))
            .await
            .map(|_| ())
    })
    .await
    .unwrap()
    .unwrap();
    assert_eq!(app.commands().len(), 600);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A command run gets its args and its conversation, shows as a run row there (the model sees
/// nothing: no turn), and the list stays while the agent is suspended.
#[tokio::test]
async fn run_command_starts_run_with_args() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[reviewer("beta")]);
    let app = running(dir.path(), &server).await;
    commands(&app, 1).await;
    within("run", app.run_command(FIRST, "beta/review", "  two words "))
        .await
        .unwrap();
    assert_eq!(ran(dir.path(), "beta").await["args"], "  two words ");
    let rows = run_rows(&app, |r| !r.is_empty()).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].ext, "beta");
    assert_eq!(rows[0].command.as_deref(), Some("review"));
    assert_eq!(rows[0].args, "  two words ");
    assert_eq!(rows[0].action, None);
    assert!(
        server.requests().is_empty(),
        "a command makes no model turn"
    );
    // The run ended: no live run is left.
    within("the run's end", async {
        while runs(dir.path()) > 0 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    // Over-long args are refused.
    let long = "x".repeat(pidroid_core::ui_runs::MAX_COMMAND_ARGS + 1);
    assert!(matches!(
        within("run", app.run_command(FIRST, "beta/review", &long)).await,
        Err(AppError::Invalid(_))
    ));
    within("shutdown", app.shutdown()).await.unwrap();
}

/// The first pending approval card, once there is one. Read through the App, which reopens an
/// agent closed while the run waits only on that card.
async fn first_card(app: &App) -> pidroid_core::broker::PendingApproval {
    within("the card", async {
        loop {
            if let Ok(pending) = app.pending_approvals().await {
                if let Some(c) = pending.into_iter().next() {
                    return c;
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
}

/// The page origin `checker`'s command fetches, rewritten to a loopback mock.
const PAGE: &str = "http://page.test";

/// Extension `checker`: its command `check` fetches `PAGE/a` with the run's signal.
fn checker() -> pidroid_core::ext::Snapshot {
    inline(
        "checker",
        &format!(
            r#"import {{ definePiDroidExtension }} from "pidroid:extension";
export default definePiDroidExtension({{ name: "checker", commands: {{ check: {{
  description: "Checks the page",
  handler: async (_args, ctx) => {{ await fetch("{PAGE}/a", {{ signal: ctx.signal }}); }},
}} }} }});
"#
        ),
    )
}

/// A command's gated request asks on a card of the run's own task, which the run's row in the
/// conversation names, under the run's pseudo-tool; the run stays live until it is answered.
#[tokio::test]
async fn gated_request_in_command_asks_on_its_row() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[checker()]);
    let mut cfg = test_config(dir.path(), &server.origin());
    cfg.debug_wake_recheck_ms = Some(200);
    cfg.origin_rewrites.push((PAGE.into(), server.origin()));
    let app = App::new(AppConfig::new(cfg, RecordingPlatform::new()));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    commands(&app, 1).await;
    within("run", app.run_command(FIRST, "checker/check", ""))
        .await
        .unwrap();
    let card = first_card(&app).await;
    assert_eq!(card.tool, "run:checker/check");
    let rows = run_rows(&app, |r| !r.is_empty()).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].task_id, card.task_id);
    assert_eq!(rows[0].command.as_deref(), Some("check"));
    // The run is live while it waits on its card: the row shows it running.
    assert_eq!(
        read_live_runs(&policy_db(dir.path()), FIRST).unwrap(),
        vec![card.task_id.clone()]
    );
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Extension `prober`: a tap on its status button fetches `PAGE/a` with the run's signal.
fn prober() -> pidroid_core::ext::Snapshot {
    inline(
        "prober",
        &format!(
            r#"import {{ definePiDroidExtension }} from "pidroid:extension";
export default definePiDroidExtension({{ name: "prober", onAction: async (_action, ctx) => {{ await fetch("{PAGE}/a", {{ signal: ctx.signal }}); }} }});
"#
        ),
    )
}

/// A tap's gated request asks on a card of the run's task, and the run writes its row then
/// (the broker reports the task waiting on the card): exactly one row, which names the card's
/// task, and it stays after the card is answered and the run ends.
#[tokio::test]
async fn asking_tap_gets_one_row_with_its_card() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[prober()]);
    let mut cfg = test_config(dir.path(), &server.origin());
    cfg.debug_wake_recheck_ms = Some(200);
    cfg.origin_rewrites.push((PAGE.into(), server.origin()));
    let app = App::new(AppConfig::new(cfg, RecordingPlatform::new()));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    app.debug_slot_set(SlotName::Status, "prober", "btn", None, Some(text("probe")))
        .await
        .unwrap();
    let key = "slot:status:prober:btn";
    let out = within(
        "tap",
        app.submit_ui_message(msg(key, Some(FIRST), &action(key, "probe", json!({})))),
    )
    .await
    .unwrap();
    assert_eq!(out, SubmitOutcome::Answered);
    let card = first_card(&app).await;
    assert_eq!(card.tool, "run:prober/action");
    let rows = run_rows(&app, |r| !r.is_empty()).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].task_id, card.task_id);
    assert_eq!(rows[0].ext, "prober");
    assert_eq!(rows[0].action.as_deref(), Some("probe"));
    assert_eq!(rows[0].command, None);
    within(
        "answer",
        app.answer_approval(&card.id.0, ApprovalAnswer::Deny(GrantScope::Once)),
    )
    .await
    .unwrap();
    within("the run's end", async {
        while !read_live_runs(&policy_db(dir.path()), FIRST)
            .unwrap()
            .is_empty()
        {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    let rows = run_rows(&app, |_| true).await;
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].task_id, card.task_id);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Extension `waiter`: its command `get` fetches `PAGE/a` with the run's signal, then records
/// the page's text in its status entry `got`; each pass counts itself.
fn waiter() -> pidroid_core::ext::Snapshot {
    inline(
        "waiter",
        &format!(
            r#"import {{ definePiDroidExtension }} from "pidroid:extension";
import {{ setSlot }} from "pidroid:ui";
export default definePiDroidExtension({{ name: "waiter", commands: {{ get: {{
  description: "Gets the page",
  handler: async (_args, ctx) => {{
    const res = await fetch("{PAGE}/a", {{ signal: ctx.signal }});
    const text = await res.text();
    await setSlot("status", "got", {{ components: [{{ id: "root", component: "Text", text }}] }});
  }},
}} }} }});
"#
        ),
    )
}

/// A run whose request waits on its approval card waits only on the user: the agent closes
/// (no UI is attached), and the answer reopens it; the run reruns, its request finds the
/// answered card, and the run finishes.
#[tokio::test]
async fn run_waiting_on_card_releases_agent_and_resumes_on_answer() {
    let server = ScriptedServer::start(vec![
        ("/v1/messages", vec![script(HELLO)]),
        (
            "/a",
            vec![vec![
                test_support::Step::Header("content-type", "text/plain".into()),
                test_support::Step::Chunk(b"the page".to_vec()),
                test_support::Step::End,
            ]],
        ),
    ])
    .await;
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[waiter()]);
    let mut cfg = test_config(dir.path(), &server.origin());
    cfg.debug_wake_recheck_ms = Some(200);
    cfg.origin_rewrites.push((PAGE.into(), server.origin()));
    let app = App::new(AppConfig::new(cfg, RecordingPlatform::new()));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    commands(&app, 1).await;
    within("run", app.run_command(FIRST, "waiter/get", ""))
        .await
        .unwrap();
    let card = first_card(&app).await;
    assert_eq!(card.tool, "run:waiter/get");
    within("suspended", async {
        while !app.debug_suspended() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    // The run is still live while the agent is closed, and its card still pending.
    assert_eq!(
        read_live_runs(&policy_db(dir.path()), FIRST).unwrap(),
        vec![card.task_id.clone()]
    );
    within(
        "answer",
        app.answer_approval(&card.id.0, ApprovalAnswer::Allow(GrantScope::Once)),
    )
    .await
    .unwrap();
    let got = within("the run's end", async {
        loop {
            let entries: Vec<SlotEntry> = read_slots(&dir.path().join("db"), FIRST, &[]).unwrap();
            if let Some(e) = entries.iter().find(|e| e.key == "got") {
                return e.components[0]["text"].as_str().unwrap().to_owned();
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert_eq!(got, "the page");
    within("the run's record ends", async {
        while runs(dir.path()) > 0 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Extension `hanger`: its command `hang` awaits a promise that never settles and ignores its
/// signal.
fn hanger() -> pidroid_core::ext::Snapshot {
    inline(
        "hanger",
        r#"import { definePiDroidExtension } from "pidroid:extension";
export default definePiDroidExtension({ name: "hanger", commands: { hang: { description: "Hangs", handler: async () => { await new Promise(() => {}); } } } });
"#,
    )
}

/// Stop with no send running stops the runs of the conversation it names
/// (spec §5.6): a run parked on a dialog, and a run whose handler hangs and ignores its signal
/// (its task ends `aborted`, so it no longer holds the runtime). Runs of another conversation
/// are left alone.
#[tokio::test]
async fn stop_with_no_turn_cancels_shown_conversations_runs() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[asker(), hanger()]);
    let app = running(dir.path(), &server).await;
    with_button(&app).await;
    ask(&app).await;
    let first = shows(dir.path(), 1).await;
    // Another conversation's Stop leaves this one's run.
    let other = within("new", app.new_conversation(None)).await.unwrap();
    within("stop elsewhere", app.stop_turn(&other))
        .await
        .unwrap();
    assert_eq!(
        shown(dir.path()).map(|c| c.run_id),
        Some(first.run_id.clone())
    );
    within("stop", app.stop_turn(FIRST)).await.unwrap();
    assert_eq!(shown(dir.path()), None);
    assert_eq!(runs(dir.path()), 0);
    within("aborted", async {
        while task_status(&app, &first.run_id).await != "terminal:aborted" {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;

    commands(&app, 1).await;
    within("run", app.run_command(FIRST, "hanger/hang", ""))
        .await
        .unwrap();
    let hung = within("the hung run", async {
        loop {
            if let Some(id) = read_live_runs(&policy_db(dir.path()), FIRST)
                .unwrap()
                .into_iter()
                .next()
            {
                return id;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    within("stop", app.stop_turn(FIRST)).await.unwrap();
    within("aborted", async {
        while task_status(&app, &hung).await != "terminal:aborted" {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert_eq!(runs(dir.path()), 0);
    within("shutdown", app.shutdown()).await.unwrap();
}

// ---- `ask_user` ----

/// What the first conversation's slots show now.
async fn ui_slots(app: &App) -> Arc<UiSlots> {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    app.watch_ui_slots(FIRST, &tokio::runtime::Handle::current(), move |s| {
        tx.send(s).is_ok()
    })
    .unwrap();
    within("the slots", rx.recv()).await.unwrap()
}

/// A model that calls `ask_user` and, once it has the result, answers.
async fn asking_server() -> ScriptedServer {
    let call = common::tool_call_sse(
        "ask_user",
        &json!({"question": "Which colour?", "options": ["red", "green"]}),
    );
    ScriptedServer::start(vec![("/v1/messages", vec![script(&call), script(HELLO)])]).await
}

/// Asks, and returns the dialog once it shows with the turn parked on it.
async fn asked(dir: &Path, app: &App) -> UiCustomInput {
    let out = within("submit", app.submit("pick a colour", "r1"))
        .await
        .unwrap();
    assert_eq!(out, SubmitOutcome::Parked);
    shows(dir, 1).await
}

/// The tool result the model got in its second request.
async fn told(server: &ScriptedServer) -> String {
    within("the model's next request", async {
        while server.requests().len() < 2 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    String::from_utf8_lossy(&server.requests()[1].body).into_owned()
}

/// A tap on option `index` of `ask_user`'s dialog.
fn choose(index: u32) -> Option<Value> {
    let button = format!("option_{index}");
    Some(json!({"name": "choose", "context": {"index": index}, "sourceComponentId": button}))
}

/// A tap on the button of `quiz`'s dialog.
fn go() -> Option<Value> {
    Some(json!({"name": "choose", "context": {"index": 1}, "sourceComponentId": "root"}))
}

/// The dialog waits across a restart of the whole app, and its answer reaches the model.
#[tokio::test]
async fn ask_user_is_answered_after_a_restart() {
    let server = asking_server().await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    let dialog = asked(dir.path(), &app).await;
    assert_eq!(dialog.ext, "ask-user");
    assert_eq!(dialog.asker, "Assistant");
    assert!(dialog.from_tool);
    let listed = read_dialogs(&policy_db(dir.path())).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].conversation_id.as_deref(), Some(FIRST));
    assert_eq!(listed[0].dialog.as_ref(), Some(&dialog));
    assert!(listed[0].at_ms > Some(0));
    within("the Inbox", async {
        let mut inbox = app.watch_inbox();
        while inbox.borrow_and_update().dialogs() != listed {
            inbox.changed().await.unwrap();
        }
    })
    .await;
    assert!(
        dialog.components_json.contains("Which colour?"),
        "{dialog:?}"
    );
    within("shutdown", app.shutdown()).await.unwrap();
    drop(app);
    let app = running(dir.path(), &server).await;
    assert_eq!(shows(dir.path(), 1).await, dialog);
    within(
        "answer",
        app.answer_custom_input(&dialog.run_id, 1, choose(1)),
    )
    .await
    .unwrap();
    assert!(told(&server).await.contains("The user answered: green"));
    assert_eq!(shown(dir.path()), None);
    within("the call's end", async {
        while runs(dir.path()) != 0 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn ask_user_takes_typed_text_and_a_cancel() {
    for (answer, told_text) in [
        (
            Some(
                json!({"name": "send", "context": {"value": " blue "}, "sourceComponentId": "send"}),
            ),
            "The user answered: blue",
        ),
        (None, "The user dismissed the question."),
    ] {
        let server = asking_server().await;
        let dir = tempfile::tempdir().unwrap();
        let app = running(dir.path(), &server).await;
        let dialog = asked(dir.path(), &app).await;
        within("answer", app.answer_custom_input(&dialog.run_id, 1, answer))
            .await
            .unwrap();
        let got = told(&server).await;
        assert!(got.contains(told_text), "{got}");
        within("shutdown", app.shutdown()).await.unwrap();
    }
}

#[tokio::test]
async fn stop_drops_a_dialog() {
    let server = asking_server().await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    let dialog = asked(dir.path(), &app).await;
    within("stop", app.stop_turn(FIRST)).await.unwrap();
    assert_eq!(shown(dir.path()), None);
    assert_eq!(runs(dir.path()), 0);
    let late = app.answer_custom_input(&dialog.run_id, 1, choose(0)).await;
    assert!(late.is_err(), "{late:?}");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A dialog whose stored dialog was lost while the app was closed (a restore drops it) can no
/// longer be answered: the call is told the user dismissed it, rather than wait for ever.
#[tokio::test]
async fn a_dialog_with_no_stored_dialog_is_dismissed_at_start() {
    let server = asking_server().await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    asked(dir.path(), &app).await;
    within("shutdown", app.shutdown()).await.unwrap();
    drop(app);
    rusqlite::Connection::open(policy_db(dir.path()))
        .unwrap()
        .execute_batch("DELETE FROM ext_runs; DELETE FROM asks;")
        .unwrap();
    let app = running(dir.path(), &server).await;
    let got = told(&server).await;
    assert!(got.contains("The user dismissed the question."), "{got}");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Extension `quiz`, whose `quiz` tool asks one dialog as an installed extension's tool does,
/// and reports which button was tapped.
fn quiz() -> pidroid_core::ext::Snapshot {
    let mut snap = inline(
        "quiz",
        r#"import { defineExtension, defineTool } from "@earendil-works/pi-durable";
import { obj } from "@earendil-works/pi-schema";
import { ask } from "pidroid:ui";
const surface = {
  components: [
    { id: "root", component: "Button", child: "label", action: { event: { name: "choose", context: { index: 1 } } } },
    { id: "label", component: "Text", text: "Go" },
  ],
};
export const E = defineExtension({ name: "quiz", tools: [defineTool({
  name: "quiz",
  description: "Asks",
  parameters: obj({}),
  replay: "safe",
  execute: async (_args, api, context) => {
    const asked = await ask(surface, {}, api, context);
    if (asked.park) return asked.park;
    const text = asked.answer ? `picked ${asked.answer.context.index}` : "no answer";
    return { output: [{ type: "text", text }] };
  },
})] });
"#,
    );
    // An installed version is re-tested after an app update, which needs a test case.
    snap.files.insert(
        "test.ts".into(),
        br#"import { describe, expect, it } from "vitest";
import { E } from "./index.ts";
describe("quiz", () => {
  it("has its tool", () => expect(E.name).toBe("quiz"));
});
"#
        .to_vec(),
    );
    snap
}

/// A model that makes `calls` in one response and then answers.
async fn calling(calls: &[(&str, Value)]) -> ScriptedServer {
    let calls = common::tool_calls_sse(calls);
    ScriptedServer::start(vec![("/v1/messages", vec![script(&calls), script(HELLO)])]).await
}

/// An installed extension's tool asks through the assistant, and the header names the extension.
#[tokio::test]
async fn an_installed_extension_s_dialog_names_it() {
    let server = calling(&[("quiz", json!({}))]).await;
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[quiz()]);
    let app = running(dir.path(), &server).await;
    let dialog = asked(dir.path(), &app).await;
    assert_eq!(dialog.ext, "quiz");
    assert_eq!(dialog.asker, "Assistant (quiz extension)");
    within("answer", app.answer_custom_input(&dialog.run_id, 1, go()))
        .await
        .unwrap();
    assert!(told(&server).await.contains("picked 1"));
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Turning an extension off, or making another version active, while its dialog waits
/// cancels the dialog, and the model is told there was no answer.
#[tokio::test]
async fn turning_off_or_updating_an_extension_cancels_its_dialog() {
    for update in [false, true] {
        let server = calling(&[("quiz", json!({}))]).await;
        let dir = tempfile::tempdir().unwrap();
        install(dir.path(), &[at_version(quiz(), "1.0.1"), quiz()]);
        let app = running(dir.path(), &server).await;
        asked(dir.path(), &app).await;
        within(
            "change",
            app.with_agent_reopened(async |a| {
                if update {
                    a.activate("quiz", "1.0.1").await
                } else {
                    a.deactivate("quiz").await
                }
            }),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(shown(dir.path()), None, "update: {update}");
        let got = told(&server).await;
        assert!(!got.contains("picked"), "update: {update}: {got}");
        within("shutdown", app.shutdown()).await.unwrap();
    }
}

/// After an app update an installed extension loads only once its tests pass again. An answer
/// given before that is refused and the dialog stays, so it is not lost.
#[tokio::test]
async fn an_answer_before_the_extension_has_loaded_is_refused_and_kept() {
    let server = calling(&[("quiz", json!({}))]).await;
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[quiz()]);
    let app = running(dir.path(), &server).await;
    let dialog = asked(dir.path(), &app).await;
    within("shutdown", app.shutdown()).await.unwrap();
    drop(app);

    // The update: the version's tests passed against other packages.
    set_tests_stamp(dir.path(), "quiz", "old");
    let gate = BootGate::default();
    let mut cfg = test_config(dir.path(), &server.origin());
    cfg.debug_ext_tests_hold = Some(gate.clone());
    let app = App::new(AppConfig::new(cfg, RecordingPlatform::new()));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    // The user is looking at the dialog, so the agent stays open.
    app.set_ui_visible(true);
    within("the held re-test", gate.reached.notified()).await;

    let early = app
        .answer_custom_input(&dialog.run_id, 1, go())
        .await
        .unwrap_err();
    assert_eq!(
        early.to_string(),
        "quiz isn't loaded yet. Try again in a moment."
    );
    assert_eq!(shown(dir.path()), Some(dialog.clone()));

    gate.release.notify_one();
    within("the re-test", async {
        while let Err(e) = app.answer_custom_input(&dialog.run_id, 1, go()).await {
            assert!(e.to_string().contains("loaded yet"), "{e}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert!(told(&server).await.contains("picked 1"));
    within("shutdown", app.shutdown()).await.unwrap();
}

/// The time of the answers of [`answer_stored`].
const ANSWERED_MS: i64 = 1_798_000_000_000;

/// Stores `answer` to the dialog shown as a process that died before it told the runtime leaves it (no agent
/// running).
fn answer_stored(dir: &Path, answer: &Value) {
    let c = rusqlite::Connection::open(policy_db(dir)).unwrap();
    let n = c
        .execute(
            "UPDATE asks SET state = 'answered', answer_json = ?1 WHERE kind = 'dialog'",
            [json!({"action": answer, "atMs": ANSWERED_MS, "zone": "UTC"}).to_string()],
        )
        .unwrap();
    assert_eq!(n, 1);
}

/// How many rows `asks` has.
fn asks(dir: &Path) -> i64 {
    let c = rusqlite::Connection::open(policy_db(dir)).unwrap();
    c.query_row("SELECT COUNT(*) FROM asks", [], |r| r.get(0))
        .unwrap()
}

async fn no_asks(dir: &Path) {
    within("nothing waiting", async {
        while asks(dir) != 0 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
}

/// An answer the last process stored and did not deliver reaches the run at the next start, once; the dialog does
/// not show again.
#[tokio::test]
async fn a_stored_answer_is_delivered_at_the_next_start() {
    for (answer, told_text) in [
        (
            json!({"name": "choose", "context": {"index": 1}, "sourceComponentId": "option_1"}),
            "The user answered: green",
        ),
        (Value::Null, "The user dismissed the question."),
    ] {
        let server = asking_server().await;
        let dir = tempfile::tempdir().unwrap();
        let app = running(dir.path(), &server).await;
        asked(dir.path(), &app).await;
        within("shutdown", app.shutdown()).await.unwrap();
        drop(app);
        answer_stored(dir.path(), &answer);
        assert_eq!(shown(dir.path()), None);

        let app = running(dir.path(), &server).await;
        let got = told(&server).await;
        assert!(got.contains(told_text), "{got}");
        assert!(!got.contains("option_1"), "{got}");
        no_asks(dir.path()).await;
        within("shutdown", app.shutdown()).await.unwrap();
        drop(app);
        let app = running(dir.path(), &server).await;
        within("shutdown", app.shutdown()).await.unwrap();
        assert_eq!(server.requests().len(), 2, "told once");
    }
}

/// An answer the runtime has, whose process died before it ended the dialog, is not taken twice: the run stays at its
/// next dialog.
#[tokio::test]
async fn an_answer_delivered_before_the_process_died_changes_nothing() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[asker()]);
    let app = running(dir.path(), &server).await;
    with_button(&app).await;
    ask(&app).await;
    let first = shows(dir.path(), 1).await;
    within("answer", app.answer_custom_input(&first.run_id, 1, None))
        .await
        .unwrap();
    let second = shows(dir.path(), 2).await;
    within("shutdown", app.shutdown()).await.unwrap();
    drop(app);
    rusqlite::Connection::open(policy_db(dir.path()))
        .unwrap()
        .execute(
            "INSERT INTO asks(id, kind, state, task_id, conversation, surface_json, answer_json) \
             VALUES (?1 || ':1', 'dialog', 'answered', ?1, ?2, '{}', ?3)",
            [
                first.run_id.as_str(),
                FIRST,
                &json!({"action": {"name": "late", "context": {}}, "atMs": ANSWERED_MS, "zone": "UTC"})
                    .to_string(),
            ],
        )
        .unwrap();

    let app = running(dir.path(), &server).await;
    within("the delivered answer's end", async {
        while asks(dir.path()) != 1 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert_eq!(shown(dir.path()), Some(second));
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A stored answer waits for an installed extension that is tested again first, and reaches it then.
#[tokio::test]
async fn a_stored_answer_waits_for_its_extension() {
    let server = calling(&[("quiz", json!({}))]).await;
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[quiz()]);
    let app = running(dir.path(), &server).await;
    asked(dir.path(), &app).await;
    within("shutdown", app.shutdown()).await.unwrap();
    drop(app);
    answer_stored(dir.path(), &go().unwrap());
    set_tests_stamp(dir.path(), "quiz", "old");
    let gate = BootGate::default();
    let mut cfg = test_config(dir.path(), &server.origin());
    cfg.debug_ext_tests_hold = Some(gate.clone());
    let app = App::new(AppConfig::new(cfg, RecordingPlatform::new()));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    app.set_ui_visible(true);
    within("the held re-test", gate.reached.notified()).await;
    assert_eq!((asks(dir.path()), server.requests().len()), (1, 1));

    gate.release.notify_one();
    let got = told(&server).await;
    assert!(got.contains("picked 1"), "{got}");
    no_asks(dir.path()).await;
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A stored answer to a dialog whose extension was turned off meanwhile is not given to anything: the call is told
/// there was none.
#[tokio::test]
async fn a_stored_answer_to_a_turned_off_extension_is_lost() {
    let server = calling(&[("quiz", json!({}))]).await;
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[quiz()]);
    let app = running(dir.path(), &server).await;
    asked(dir.path(), &app).await;
    within("shutdown", app.shutdown()).await.unwrap();
    drop(app);
    answer_stored(dir.path(), &go().unwrap());
    rusqlite::Connection::open(policy_db(dir.path()))
        .unwrap()
        .execute("UPDATE extensions SET active = 0", [])
        .unwrap();
    let app = running(dir.path(), &server).await;
    let got = told(&server).await;
    assert!(!got.contains("picked"), "{got}");
    no_asks(dir.path()).await;
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A runtime that refuses an answer did not store it: the user sees the error, and the dialog waits again.
#[tokio::test]
async fn an_answer_the_runtime_refuses_leaves_the_dialog_waiting() {
    let server = asking_server().await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    let dialog = asked(dir.path(), &app).await;
    let refused = within(
        "the refused answer",
        app.with_agent(async |a| {
            a.answer_custom_input(
                &dialog.run_id,
                1,
                Some(&json!({"context": {}, "sourceComponentId": "send"})),
            )
            .await
            .map_err(|e| e.to_string())
        }),
    )
    .await
    .unwrap();
    assert!(
        refused
            .as_ref()
            .is_err_and(|e| e.contains("an answer is an action with a name")),
        "{refused:?}"
    );
    assert_eq!(shown(dir.path()), Some(dialog.clone()));
    within(
        "answer",
        app.answer_custom_input(&dialog.run_id, 1, choose(1)),
    )
    .await
    .unwrap();
    assert!(told(&server).await.contains("The user answered: green"));
    within("shutdown", app.shutdown()).await.unwrap();
}

/// An answer says which button was tapped, and one that names none of the dialog's is not taken.
#[tokio::test]
async fn an_answer_from_no_button_is_refused() {
    let server = asking_server().await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    let dialog = asked(dir.path(), &app).await;
    for id in [Value::Null, json!("nothing"), json!("question")] {
        let answer = json!({"name": "choose", "context": {"index": 1}, "sourceComponentId": id});
        let refused = within(
            "the refused answer",
            app.answer_custom_input(&dialog.run_id, 1, Some(answer)),
        )
        .await
        .unwrap_err();
        assert_eq!(
            refused.to_string(),
            "That button isn't part of the question.",
            "{id}"
        );
        assert_eq!(shown(dir.path()), Some(dialog.clone()), "{id}");
    }
    within(
        "answer",
        app.answer_custom_input(&dialog.run_id, 1, choose(1)),
    )
    .await
    .unwrap();
    assert!(told(&server).await.contains("The user answered: green"));
    within("shutdown", app.shutdown()).await.unwrap();
}

/// An ask is named by its kind and id: an answer of another kind to a dialog's id answers nothing.
#[tokio::test]
async fn an_answer_of_another_kind_is_refused() {
    let server = asking_server().await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    let dialog = asked(dir.path(), &app).await;
    let id = format!("{}:1", dialog.run_id);
    for answer in [
        Answer::Approval(ApprovalAnswer::Allow(GrantScope::Always)),
        Answer::Picked {
            scope: GrantScope::Always,
            ids: vec!["1".into()],
        },
        Answer::Review {
            accept: true,
            card_digest: String::new(),
        },
    ] {
        let refused = within("the answer", app.answer_ask(&id, answer.clone())).await;
        assert!(refused.is_err(), "{answer:?}");
    }
    assert_eq!(shown(dir.path()), Some(dialog));
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A dialog 2.5.0 left waiting shows after the update and takes its answer.
#[tokio::test]
async fn a_2_5_0_dialog_is_answered_after_the_update() {
    let server = asking_server().await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    let dialog = asked(dir.path(), &app).await;
    let listed = read_dialogs(&policy_db(dir.path())).unwrap();
    within("shutdown", app.shutdown()).await.unwrap();
    drop(app);
    common::as_2_5_0(&policy_db(dir.path()));
    let app = running(dir.path(), &server).await;
    assert_eq!(shows(dir.path(), 1).await, dialog);
    assert_eq!(read_dialogs(&policy_db(dir.path())).unwrap(), listed);
    within(
        "answer",
        app.answer_custom_input(&dialog.run_id, 1, choose(1)),
    )
    .await
    .unwrap();
    assert!(told(&server).await.contains("The user answered: green"));
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A script's call of `ask_user` asks and gets the answer.
#[tokio::test]
async fn ask_user_from_codemode() {
    let server = calling(&[asking_script()]).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    let dialog = asked(dir.path(), &app).await;
    assert_eq!(dialog.asker, "Assistant");
    within(
        "answer",
        app.answer_custom_input(&dialog.run_id, 1, choose(1)),
    )
    .await
    .unwrap();
    let got = told(&server).await;
    assert!(got.contains("The user answered: green"), "{got}");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Two dialogs asked in one response show one at a time, and each call gets its own answer.
#[tokio::test]
async fn parallel_dialogs_are_answered_one_at_a_time() {
    let server = calling(&[
        (
            "ask_user",
            json!({"question": "Which colour?", "options": ["red", "green"]}),
        ),
        (
            "ask_user",
            json!({"question": "Which size?", "options": ["small", "large"]}),
        ),
    ])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    let first = asked(dir.path(), &app).await;
    within("both waiting", async {
        while waiting(dir.path()) < 2 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    // Both calls ask: the one whose dialog shows, and the one queued behind it.
    let asking = ui_slots(&app).await.asking_tasks.clone();
    assert_eq!(asking.len(), 2, "{asking:?}");
    assert_eq!(asking[0], first.run_id);
    assert_ne!(asking[1], first.run_id);
    let index = |q: &UiCustomInput| u32::from(q.components_json.contains("Which size?"));
    within(
        "first answer",
        app.answer_custom_input(&first.run_id, 1, choose(index(&first))),
    )
    .await
    .unwrap();
    let second = shows(dir.path(), 1).await;
    assert_ne!(second.run_id, first.run_id);
    assert_eq!(ui_slots(&app).await.asking_tasks, [second.run_id.as_str()]);
    within(
        "second answer",
        app.answer_custom_input(&second.run_id, 1, choose(index(&second))),
    )
    .await
    .unwrap();
    let got = told(&server).await;
    assert!(got.contains("The user answered: red"), "{got}");
    assert!(got.contains("The user answered: large"), "{got}");
    within("shutdown", app.shutdown()).await.unwrap();
}

// ---- The question and its answer in the transcript ----

/// The entries that tell a question and its answer, oldest first, as `harness.db` stores them.
fn exchange_entries(dir: &Path) -> Vec<Value> {
    let c = rusqlite::Connection::open(dir.join("db/harness.db")).unwrap();
    let mut stmt = c
        .prepare(
            "SELECT record FROM entries WHERE json_extract(record, '$.kind') = 'pidroid.exchange' \
             ORDER BY id",
        )
        .unwrap();
    let rows = stmt.query_map([], |r| r.get::<_, String>(0)).unwrap();
    rows.map(|r| serde_json::from_str(&r.unwrap()).unwrap())
        .collect()
}

/// The data of the one exchange entry, checked to be the core's own and in the first conversation.
fn one_exchange(dir: &Path) -> Value {
    let entries = exchange_entries(dir);
    assert_eq!(entries.len(), 1, "{entries:?}");
    let entry = &entries[0];
    assert_eq!(entry["conversationId"].to_string(), FIRST, "{entry}");
    assert!(entry.get("byTaskId").is_none(), "{entry}");
    assert!(entry.get("model").is_none(), "{entry}");
    entry["data"].clone()
}

/// `exchange` without its time, which has to be about now.
fn just_now(mut exchange: Value) -> Value {
    let at = exchange.as_object_mut().unwrap().remove("atMs");
    let now = i64::try_from(SystemClock.now_ms()).unwrap();
    let at = at.and_then(|at| at.as_i64()).unwrap();
    assert!((now - 120_000..=now).contains(&at), "{at}");
    exchange
}

/// A script that calls `ask_user`.
fn asking_script() -> (&'static str, Value) {
    let code = "const r = await tools.ask_user({question: \"Which colour?\", options: [\"red\", \"green\"]}); text(r);";
    ("codemode", json!({ "code": code }))
}

/// Whichever tool asked, the question and the answer become one entry in the chat, and the model gets the answer
/// once, in the tool's result.
#[tokio::test]
async fn an_answered_question_leaves_one_entry() {
    let ask = json!({"question": "Which colour?", "options": ["red", "green"]});
    for (call, answer, asker, question, button, result) in [
        (
            ("ask_user", ask),
            choose(1),
            "Assistant",
            "Which colour?",
            "green",
            "The user answered: green",
        ),
        (
            asking_script(),
            choose(1),
            "Assistant",
            "Which colour?",
            "green",
            "The user answered: green",
        ),
        (
            ("quiz", json!({})),
            go(),
            "Assistant (quiz extension)",
            "Asked a question",
            "Go",
            "picked 1",
        ),
    ] {
        let tool = call.0;
        let server = calling(&[call]).await;
        let dir = tempfile::tempdir().unwrap();
        install(dir.path(), &[quiz()]);
        let app = running(dir.path(), &server).await;
        let dialog = asked(dir.path(), &app).await;
        assert!(exchange_entries(dir.path()).is_empty(), "{tool}");
        within("answer", app.answer_custom_input(&dialog.run_id, 1, answer))
            .await
            .unwrap();
        let got = told(&server).await;
        assert_eq!(got.matches(result).count(), 1, "{tool}: {got}");
        assert!(!got.contains("pidroid.exchange"), "{tool}: {got}");
        within("shutdown", app.shutdown()).await.unwrap();
        assert_eq!(
            just_now(one_exchange(dir.path())),
            json!({"asker": asker, "question": question, "answer": {"fields": [], "button": button}}),
            "{tool}"
        );
    }
}

#[tokio::test]
async fn a_dismissed_question_leaves_an_entry_without_an_answer() {
    let server = asking_server().await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    let dialog = asked(dir.path(), &app).await;
    within("dismiss", app.answer_custom_input(&dialog.run_id, 1, None))
        .await
        .unwrap();
    told(&server).await;
    within("shutdown", app.shutdown()).await.unwrap();
    assert_eq!(
        just_now(one_exchange(dir.path())),
        json!({"asker": "Assistant", "question": "Which colour?"})
    );
}

/// The process died between the tap and the delivery: the entry has the time of the tap, and later starts add none.
#[tokio::test]
async fn a_stored_answer_leaves_one_entry_at_the_next_start() {
    for (answer, want) in [
        (
            choose(1).unwrap(),
            json!({"asker": "Assistant", "question": "Which colour?", "atMs": ANSWERED_MS,
                   "answer": {"fields": [], "button": "green"}}),
        ),
        (
            Value::Null,
            json!({"asker": "Assistant", "question": "Which colour?", "atMs": ANSWERED_MS}),
        ),
    ] {
        let server = asking_server().await;
        let dir = tempfile::tempdir().unwrap();
        let app = running(dir.path(), &server).await;
        asked(dir.path(), &app).await;
        within("shutdown", app.shutdown()).await.unwrap();
        drop(app);
        answer_stored(dir.path(), &answer);
        for _ in 0..2 {
            let app = running(dir.path(), &server).await;
            told(&server).await;
            no_asks(dir.path()).await;
            within("shutdown", app.shutdown()).await.unwrap();
            assert_eq!(one_exchange(dir.path()), want);
        }
    }
}

/// An answer whose surface cannot be read still reaches the call; only the entry is missing.
#[tokio::test]
async fn an_unreadable_question_is_answered_without_an_entry() {
    let server = asking_server().await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    asked(dir.path(), &app).await;
    within("shutdown", app.shutdown()).await.unwrap();
    drop(app);
    answer_stored(dir.path(), &choose(1).unwrap());
    rusqlite::Connection::open(policy_db(dir.path()))
        .unwrap()
        .execute("UPDATE asks SET surface_json = '{}'", [])
        .unwrap();
    let app = running(dir.path(), &server).await;
    assert!(told(&server).await.contains("The user answered: green"));
    within("shutdown", app.shutdown()).await.unwrap();
    assert!(exchange_entries(dir.path()).is_empty());
}

/// Two questions asked in one response: each entry has the answer to its own.
#[tokio::test]
async fn parallel_questions_keep_their_answers() {
    let ask =
        |question: &str, options: [&str; 2]| json!({"question": question, "options": options});
    let server = calling(&[
        ("ask_user", ask("Which colour?", ["red", "green"])),
        ("ask_user", ask("Which size?", ["small", "large"])),
    ])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    let first = asked(dir.path(), &app).await;
    within("both waiting", async {
        while waiting(dir.path()) < 2 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    let index = |q: &UiCustomInput| u32::from(q.components_json.contains("Which size?"));
    within(
        "first answer",
        app.answer_custom_input(&first.run_id, 1, choose(index(&first))),
    )
    .await
    .unwrap();
    let second = shows(dir.path(), 1).await;
    within(
        "second answer",
        app.answer_custom_input(&second.run_id, 1, choose(index(&second))),
    )
    .await
    .unwrap();
    told(&server).await;
    within("shutdown", app.shutdown()).await.unwrap();
    let mut pairs: Vec<(String, String)> = exchange_entries(dir.path())
        .iter()
        .map(|e| {
            let text = |v: &Value| v.as_str().unwrap().to_owned();
            (
                text(&e["data"]["question"]),
                text(&e["data"]["answer"]["button"]),
            )
        })
        .collect();
    pairs.sort();
    let want = [("Which colour?", "red"), ("Which size?", "large")];
    assert_eq!(pairs, want.map(|(q, a)| (q.to_owned(), a.to_owned())));
}

/// Only what the user did to a tool's question is told: not a tap's or a command's dialog, a Stop, or an extension
/// that was turned off while it asked, whether or not the user had answered by then.
#[tokio::test]
async fn nothing_is_left_by_a_command_a_stop_or_a_turned_off_extension() {
    // An extension's own dialog, answered and dismissed.
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[asker()]);
    let app = running(dir.path(), &server).await;
    with_button(&app).await;
    ask(&app).await;
    let first = shows(dir.path(), 1).await;
    let tap = json!({"name": "select", "context": {"index": 1}, "sourceComponentId": "option_1"});
    within(
        "answer",
        app.answer_custom_input(&first.run_id, 1, Some(tap)),
    )
    .await
    .unwrap();
    shows(dir.path(), 2).await;
    within("dismiss", app.answer_custom_input(&first.run_id, 2, None))
        .await
        .unwrap();
    answered(dir.path()).await;
    within("shutdown", app.shutdown()).await.unwrap();
    assert!(exchange_entries(dir.path()).is_empty(), "a tap's dialog");

    // Stop.
    let server = asking_server().await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    asked(dir.path(), &app).await;
    within("stop", app.stop_turn(FIRST)).await.unwrap();
    within("shutdown", app.shutdown()).await.unwrap();
    assert!(exchange_entries(dir.path()).is_empty(), "a Stop");

    // Turned off while it asks.
    let server = calling(&[("quiz", json!({}))]).await;
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[quiz()]);
    let app = running(dir.path(), &server).await;
    asked(dir.path(), &app).await;
    within(
        "turning it off",
        app.with_agent_reopened(async |a| a.deactivate("quiz").await),
    )
    .await
    .unwrap()
    .unwrap();
    told(&server).await;
    within("shutdown", app.shutdown()).await.unwrap();
    assert!(exchange_entries(dir.path()).is_empty(), "turned off");

    // Turned off after the answer was stored and before it was delivered.
    let server = calling(&[("quiz", json!({}))]).await;
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[quiz()]);
    let app = running(dir.path(), &server).await;
    asked(dir.path(), &app).await;
    within("shutdown", app.shutdown()).await.unwrap();
    drop(app);
    answer_stored(dir.path(), &go().unwrap());
    rusqlite::Connection::open(policy_db(dir.path()))
        .unwrap()
        .execute("UPDATE extensions SET active = 0", [])
        .unwrap();
    let app = running(dir.path(), &server).await;
    told(&server).await;
    within("shutdown", app.shutdown()).await.unwrap();
    assert!(
        exchange_entries(dir.path()).is_empty(),
        "answered, then turned off"
    );
}

/// Extension `vault`, whose `vault` tool asks for a password, filled in with an old one.
fn vault() -> pidroid_core::ext::Snapshot {
    inline(
        "vault",
        r#"import { defineExtension, defineTool } from "@earendil-works/pi-durable";
import { obj } from "@earendil-works/pi-schema";
import { ask } from "pidroid:ui";
const pw = { "@path": "/pw" };
const surface = {
  components: [
    { id: "root", component: "Column", children: ["why", "echo", "field", "save"] },
    { id: "why", component: "Text", text: "Unlock the vault" },
    { id: "echo", component: "Text", text: pw },
    { id: "field", component: "TextField", label: "Password", variant: "obscured", value: pw },
    { id: "save", component: "Button", child: "label", action: { event: { name: "save", context: { pw } } } },
    { id: "label", component: "Text", text: "Save" },
  ],
  data: { pw: "old-hunter2" },
};
export const E = defineExtension({ name: "vault", tools: [defineTool({
  name: "vault",
  description: "Asks",
  parameters: obj({}),
  replay: "safe",
  execute: async (_args, api, context) => {
    const asked = await ask(surface, {}, api, context);
    if (asked.park) return asked.park;
    return { output: [{ type: "text", text: `got ${String(asked.answer?.context.pw).length}` }] };
  },
})] });
"#,
    )
}

#[tokio::test]
async fn a_typed_secret_is_not_in_the_entry() {
    let server = calling(&[("vault", json!({}))]).await;
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[vault()]);
    let app = running(dir.path(), &server).await;
    let dialog = asked(dir.path(), &app).await;
    let save =
        json!({"name": "save", "context": {"pw": "new-hunter2"}, "sourceComponentId": "save"});
    within(
        "answer",
        app.answer_custom_input(&dialog.run_id, 1, Some(save)),
    )
    .await
    .unwrap();
    // The tool itself gets the value.
    assert!(told(&server).await.contains("got 11"));
    within("shutdown", app.shutdown()).await.unwrap();
    assert_eq!(
        just_now(one_exchange(dir.path())),
        json!({"asker": "Assistant (vault extension)", "question": "Unlock the vault",
               "answer": {"fields": [{"label": "Password", "value": "entered"}]}})
    );
}

/// The `/` sheet lists the commands of the last run before this process's runtime has booted.
#[tokio::test]
async fn commands_are_listed_before_the_runtime_boots() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), &[reviewer("beta")]);
    let app = running(dir.path(), &server).await;
    let listed = commands(&app, 1).await;
    within("shutdown", app.shutdown()).await.unwrap();
    drop(app);

    let cfg = test_config(dir.path(), &server.origin());
    let app = App::new(AppConfig::new(cfg, RecordingPlatform::new()));
    assert_eq!(app.commands(), listed);
}
