//! The conversation feed (plan 1c Task 3): the runtime pushes the root conversation through
//! `ui_conversation`; the app merges it, joins tool calls to their results, pages older history
//! and publishes it with the live state.

mod common;

use std::future::Future;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use common::test_config;
use pidroid_core::agent::SubmitOutcome;
use pidroid_core::app::{App, AppConfig, AppStatus};
use pidroid_core::broker::capability::{Capability, FsOp, Mode, Mount};
use pidroid_core::broker::{GrantScope, GrantSpec, Target};
use pidroid_core::runtime::Message;
use pidroid_core::ui::api::types::{UiConversation, UiItemKind, UiLive};
use pidroid_core::ui::conversation::MAX_UI_TEXT;
use pidroid_core::waker::RecordingPlatform;
use serde_json::json;
use test_support::{ScriptedServer, Step};
use tokio::sync::watch;

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
const TOOL_WRITE: &str = include_str!("fixtures/anthropic_tool_write.sse");
/// A `thinking` block (`Plan: greet.`), a `redacted_thinking` block, then the hello answer.
const THINKING: &str = include_str!("fixtures/anthropic_thinking.sse");
/// The hello fixture's answer.
const HELLO_TEXT: &str = "Hello there.";

/// A fixture as one `Chunk` per SSE event, then `End`.
fn script(fixture: &str) -> Vec<Step> {
    let mut steps: Vec<Step> = fixture
        .split_inclusive("\n\n")
        .map(|ev| Step::Chunk(ev.as_bytes().to_vec()))
        .collect();
    steps.push(Step::End);
    steps
}

/// Request 0 gets `first`, every later request the hello fixture.
async fn server(first: &str) -> ScriptedServer {
    ScriptedServer::start(vec![("/v1/messages", vec![script(first), script(HELLO)])]).await
}

async fn within<T>(what: &str, f: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(60), f)
        .await
        .unwrap_or_else(|_| panic!("{what} did not finish within 60 s"))
}

/// A running app over `dir` with the test key, its model requests going to `server`.
async fn running(dir: &Path, server: &ScriptedServer, window_min: Option<u32>) -> Arc<App> {
    let mut cfg = test_config(dir, &server.origin());
    cfg.debug_ui_window_min = window_min;
    let app = App::new(AppConfig::new(cfg, RecordingPlatform::new()));
    // The conversation is on screen: with no UI, a turn parked on its card would be closed at
    // once (`pidroid_core::app` "Waiting on the user").
    app.set_ui_visible(true);
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    app
}

/// Waits (at most 5 s) until `rx`'s value satisfies `ok`, and returns it.
async fn until<T: std::fmt::Debug>(
    what: &str,
    rx: &mut watch::Receiver<Arc<T>>,
    ok: impl Fn(&T) -> bool,
) -> Arc<T> {
    let res = tokio::time::timeout(Duration::from_secs(5), rx.wait_for(|v| ok(v)))
        .await
        .map(|r| r.map(|v| v.clone()));
    match res {
        Ok(Ok(v)) => v,
        _ => panic!("{what}: not seen within 5 s; last {:?}", *rx.borrow()),
    }
}

fn kinds_texts(c: &UiConversation) -> Vec<(UiItemKind, &str)> {
    c.items.iter().map(|i| (i.kind, i.text.as_str())).collect()
}

#[tokio::test]
async fn turn_appears_in_feed() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server, None).await;
    let outcome = within("submit", app.submit_text("hi", vec![]))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    let mut conv = app.watch_conversation();
    let want = [
        (UiItemKind::User, "hi"),
        (UiItemKind::Assistant, HELLO_TEXT),
    ];
    let c = until("the turn", &mut conv, |c| kinds_texts(c) == want).await;
    assert!(!c.has_earlier);
    assert!(c
        .items
        .iter()
        .all(|i| i.error.is_none() && i.truncated_bytes == 0));
    let mut live = app.watch_live();
    until("idle", &mut live, |l: &UiLive| !l.busy).await;
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn tool_row_joined() {
    let server = server(TOOL_WRITE).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server, None).await;
    app.grant(GrantSpec {
        capability: Capability::Fs {
            mount: Mount::Files,
            op: FsOp::Write,
        },
        target: Target::Any,
        mode: Mode::Allow,
        scope: GrantScope::Always,
    })
    .await
    .unwrap();
    let outcome = within("submit", app.submit_text("write it", vec![]))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    let mut conv = app.watch_conversation();
    let c = until("three items", &mut conv, |c| c.items.len() == 3).await;
    assert_eq!(c.items[0].kind, UiItemKind::User);
    assert_eq!(c.items[0].text, "write it");
    let tool = &c.items[1];
    assert_eq!(tool.kind, UiItemKind::Tool);
    assert!(
        tool.key.starts_with("tool:") && tool.key.ends_with(":toolu_1"),
        "{}",
        tool.key
    );
    let t = tool.tool.as_ref().unwrap();
    assert_eq!(t.name, "write");
    assert!(
        t.args_json.as_deref().unwrap().contains("/files/notes.md"),
        "{t:?}"
    );
    assert!(t.done && !t.is_error, "{t:?}");
    assert!(!tool.text.is_empty());
    assert_eq!(
        (c.items[2].kind, c.items[2].text.as_str()),
        (UiItemKind::Assistant, HELLO_TEXT)
    );
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn parked_slot_carries_task() {
    let server = server(TOOL_WRITE).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server, None).await;
    let outcome = within("submit", app.submit_text("write it", vec![]))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Parked);
    let pending = app.pending_approvals().await.unwrap();
    assert_eq!(pending.len(), 1, "{pending:?}");
    let mut live = app.watch_live();
    // Durable 1.6.1 parks a call at its `beforeTool` gate as `sleeping` (on the approval
    // signal), not `waiting` (`parkAtGate` in `dist/harness/tool.js`).
    let l = until("the parked slot", &mut live, |l: &UiLive| {
        l.slots.len() == 1 && l.slots[0].status == "sleeping"
    })
    .await;
    assert!(l.busy);
    let slot = &l.slots[0];
    assert_eq!(slot.name, "write");
    assert_eq!(slot.call_id, "toolu_1");
    assert_eq!(slot.task_id.as_deref(), Some(pending[0].task_id.as_str()));
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn earlier_pages_after_restart() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let first = running(dir.path(), &server, None).await;
    for n in 1..=3 {
        let outcome = within("submit", first.submit_text(&format!("turn {n}"), vec![]))
            .await
            .unwrap();
        assert_eq!(outcome, SubmitOutcome::Answered);
    }
    within("shutdown", first.shutdown()).await.unwrap();
    drop(first);

    let app = running(dir.path(), &server, Some(2)).await;
    let mut conv = app.watch_conversation();
    let c = until("the window", &mut conv, |c| !c.items.is_empty()).await;
    assert_eq!(
        kinds_texts(&c),
        [
            (UiItemKind::User, "turn 3"),
            (UiItemKind::Assistant, HELLO_TEXT)
        ]
    );
    assert!(c.has_earlier);
    let mut loads = 0;
    while within("load earlier", app.load_earlier()).await.unwrap() {
        loads += 1;
        assert!(loads < 10, "load_earlier never stops");
    }
    let c = app.watch_conversation().borrow().clone();
    assert!(!c.has_earlier);
    let texts: Vec<_> = kinds_texts(&c);
    assert_eq!(texts.len(), 6, "{texts:?}");
    assert_eq!(texts[0], (UiItemKind::User, "turn 1"));
    assert_eq!(texts[2], (UiItemKind::User, "turn 2"));
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn oversized_push_refused() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server, None).await;
    within("submit", app.submit_text("hi", vec![]))
        .await
        .unwrap();
    let mut conv = app.watch_conversation();
    let before = until("the turn", &mut conv, |c| c.items.len() == 2).await;
    let entries: Vec<_> = (0..201)
        .map(|i| json!({"id": format!("x{i}"), "role": "user", "text": "spam"}))
        .collect();
    let push = json!({"conversationId": "2", "before": null, "entries": entries, "live": {"busy": false, "slots": []}});
    let res = app
        .with_agent(async |a| {
            a.debug_host_call("ui_conversation", Message::json(push.to_string()))
                .await
        })
        .await
        .unwrap();
    let err = res.unwrap_err();
    assert!(err.starts_with("LimitExceeded:"), "{err}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(*app.watch_conversation().borrow(), before);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A live-only push right after a window push keeps the window: the forward task may not have
/// taken the window yet, and the live state must not overwrite it.
#[tokio::test]
async fn live_only_push_keeps_window() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server, None).await;
    within("submit", app.submit_text("hi", vec![]))
        .await
        .unwrap();
    let mut conv = app.watch_conversation();
    until("the turn", &mut conv, |c| c.items.len() == 2).await;
    let entries = json!([
        {"id": "900001", "role": "user", "text": "injected 1"},
        {"id": "900002", "role": "assistant", "text": "injected 2", "toolCalls": []},
    ]);
    let window = json!({"conversationId": "2", "before": null, "entries": entries, "live": {"busy": true, "slots": []}});
    let live = json!({"conversationId": "2", "before": null, "live": {"busy": false, "slots": []}});
    app.with_agent(async |a| {
        for push in [&window, &live] {
            a.debug_host_call("ui_conversation", Message::json(push.to_string()))
                .await
                .unwrap();
        }
        let last = a.ui_window().borrow().clone().unwrap();
        assert_eq!(last.entries.as_ref().map(|e| e.len()), Some(2));
        assert!(!last.live.busy);
    })
    .await
    .unwrap();
    let c = until("the window held", &mut conv, |c| {
        c.items.iter().any(|i| i.text == "injected 2")
    })
    .await;
    assert_eq!(c.items.last().unwrap().text, "injected 2");
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn push_carries_agent_stats() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server, None).await;
    within("submit", app.submit_text("hi", vec![]))
        .await
        .unwrap();
    let mut live = app.watch_live();
    // Before the reply the count is an estimate of the messages alone (as Durable's); the reply's usage makes it 13.
    let first = until("stats", &mut live, |l: &UiLive| {
        l.agent
            .as_ref()
            .is_some_and(|a| a.context_tokens == Some(13))
    })
    .await;
    let a = first.agent.clone().unwrap();
    assert_eq!(
        (
            a.model_id.as_str(),
            a.model_name.as_str(),
            a.thinking_level.as_str()
        ),
        ("claude-haiku-5-5", "Claude Haiku 5.5", "off")
    );
    assert_eq!(
        (a.context_tokens, a.context_window),
        (Some(13), Some(1_000_000))
    );
    let id = app.selected_conversation().unwrap();
    within(
        "configure",
        app.configure_conversation(&id, "claude-sonnet-5-5", "high"),
    )
    .await
    .unwrap();
    let after = until("sonnet", &mut live, |l: &UiLive| {
        l.agent
            .as_ref()
            .is_some_and(|a| a.model_id == "claude-sonnet-5-5")
    })
    .await;
    let a = after.agent.clone().unwrap();
    assert_eq!(a.thinking_level, "high");
    within("shutdown", app.shutdown()).await.unwrap();
}

fn kinds_texts_redacted(c: &UiConversation) -> Vec<(UiItemKind, &str, bool)> {
    c.items
        .iter()
        .map(|i| (i.kind, i.text.as_str(), i.redacted))
        .collect()
}

/// Shows `entries` as the conversation's window, as the runtime would push it, after a first
/// turn (so the runtime's own pushes are done), and returns the conversation once `ok`.
async fn shown(
    app: &App,
    entries: serde_json::Value,
    ok: impl Fn(&UiConversation) -> bool,
) -> Arc<UiConversation> {
    within("submit", app.submit_text("hi", vec![]))
        .await
        .unwrap();
    let mut conv = app.watch_conversation();
    until("the turn", &mut conv, |c| c.items.len() == 2).await;
    let push = json!({"conversationId": "2", "before": null, "entries": entries, "live": {"busy": false, "slots": []}});
    app.with_agent(async |a| {
        a.debug_host_call("ui_conversation", Message::json(push.to_string()))
            .await
            .unwrap();
    })
    .await
    .unwrap();
    until("the pushed window", &mut conv, ok).await
}

/// App-test fix-ups Task 3: an assistant entry's reasoning is a thinking item before its
/// answer, marked when some of it was redacted.
#[tokio::test]
async fn thinking_item_before_answer() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server, None).await;
    let entries = json!([{
        "id": "900001", "role": "assistant", "text": HELLO_TEXT, "thinking": "Plan: greet.",
        "thinkingRedacted": true, "toolCalls": [{"id": "toolu_9", "name": "write", "args": {}}],
    }]);
    let c = shown(&app, entries, |c| {
        c.items.first().is_some_and(|i| i.key == "thinking:900001")
    })
    .await;
    assert_eq!(
        kinds_texts_redacted(&c),
        [
            (UiItemKind::Thinking, "Plan: greet.", true),
            (UiItemKind::Assistant, HELLO_TEXT, false),
            (UiItemKind::Tool, "", false),
        ]
    );
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Rust re-applies `MAX_UI_TEXT` to thinking and counts the cut on the entry; U+202E stays
/// text (the UI draws it as agent content). Lone surrogates cannot reach Rust (the runtime
/// replaces them; `ui-feed.test.mjs` `assistant_thinking_shaped`). Thinking counts against the
/// snapshot's byte budget (preflight P12): 32 entries of `MAX_UI_TEXT` thinking are over
/// `MAX_SNAPSHOT_BYTES` (8 MiB), so the oldest is left out.
#[tokio::test]
async fn thinking_capped_and_well_formed() {
    let server = server(HELLO).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server, None).await;
    let big = format!("\u{202E}{}", "x".repeat(1024 * 1024));
    let entries = json!([{"id": "900001", "role": "assistant", "text": "ok", "thinking": big, "toolCalls": []}]);
    let c = shown(&app, entries, |c| {
        c.items.first().is_some_and(|i| i.key == "thinking:900001")
    })
    .await;
    let thinking = &c.items[0];
    assert_eq!(thinking.kind, UiItemKind::Thinking);
    assert_eq!(thinking.text.len(), MAX_UI_TEXT);
    assert!(thinking.text.starts_with('\u{202E}'));
    assert!(!thinking.redacted);
    let answer = &c.items[1];
    assert_eq!(
        (answer.kind, answer.text.as_str()),
        (UiItemKind::Assistant, "ok")
    );
    assert_eq!(answer.truncated_bytes, (big.len() - MAX_UI_TEXT) as i64);

    let full = "y".repeat(MAX_UI_TEXT);
    let entries: Vec<_> = (0..32)
        .map(|n| json!({"id": format!("{}", 910_000 + n), "role": "assistant", "text": "", "thinking": full, "thinkingRedacted": false, "toolCalls": []}))
        .collect();
    let push = json!({"conversationId": "2", "before": null, "entries": entries, "live": {"busy": false, "slots": []}});
    app.with_agent(async |a| {
        a.debug_host_call("ui_conversation", Message::json(push.to_string()))
            .await
            .unwrap();
    })
    .await
    .unwrap();
    let mut conv = app.watch_conversation();
    let c = until("the big window", &mut conv, |c| {
        c.items.last().is_some_and(|i| i.key == "910031")
    })
    .await;
    let thoughts = c
        .items
        .iter()
        .filter(|i| i.kind == UiItemKind::Thinking)
        .count();
    assert_eq!(thoughts, 31);
    assert_eq!(c.items[0].key, "thinking:910001");
    assert!(c.has_earlier && c.can_load_earlier);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A desktop turn: pi-ai's `thinking` and `redacted_thinking` blocks reach the feed as one
/// thinking item, marked redacted, before the answer (preflight P11: here, not in `turn.rs`).
#[tokio::test]
async fn thinking_shows_in_feed() {
    let server = server(THINKING).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server, None).await;
    let outcome = within("submit", app.submit_text("hi", vec![]))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    let mut conv = app.watch_conversation();
    let c = until("the turn", &mut conv, |c| c.items.len() == 3).await;
    assert_eq!(
        kinds_texts_redacted(&c),
        [
            (UiItemKind::User, "hi", false),
            (UiItemKind::Thinking, "Plan: greet.", true),
            (UiItemKind::Assistant, HELLO_TEXT, false),
        ]
    );
    assert!(
        c.items[1].key.starts_with("thinking:"),
        "{}",
        c.items[1].key
    );
    assert_eq!(c.items[1].key, format!("thinking:{}", c.items[2].key));
    within("shutdown", app.shutdown()).await.unwrap();
}
