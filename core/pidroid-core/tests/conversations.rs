//! Multiple conversations (plan 1d Task 10): the conversation list in conversation-meta's
//! Durable session document, pushed through `ui_conversations`; the feed follows the selected
//! conversation; submissions go to it; titles and admissions are one commit; park detection
//! per conversation (F11).

use crate::common;

use crate::common::ByKind;
use common::{script, within, Answers};

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::test_config;
use pidroid_core::agent::{AgentState, SubmitOutcome};
use pidroid_core::app::{App, AppConfig, AppError, AppStatus};
use pidroid_core::broker::{ApprovalAnswer, GrantScope};
use pidroid_core::runtime::Message;
use pidroid_core::ui::api::types::{
    UiConversation, UiConversationMeta, UiDraft, UiItemKind, UiWaitingState,
};
use pidroid_core::waker::RecordingPlatform;
use serde_json::json;
use test_support::{ScriptedServer, Step};
use tokio::sync::{watch, Notify};

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
const TOOL_WRITE: &str = include_str!("fixtures/anthropic_tool_write.sse");
/// The hello fixture's answer.
const HELLO_TEXT: &str = "Hello there.";
/// The root conversation's id (Durable's `ROOT_CONVERSATION_ID`): hidden, never listed,
/// selected or submitted to (Task 0, owner 2026-11-28).
const ROOT: &str = "1";
/// The first listed conversation, created at first boot.
const FIRST: &str = "2";

/// Request 0 gets `first`, every later request the hello fixture.
async fn server(first: Vec<Step>) -> ScriptedServer {
    ScriptedServer::start(vec![("/v1/messages", vec![first, script(HELLO)])]).await
}

/// A running app over `dir` with the test key, its model requests going to `server`.
async fn running(dir: &Path, server: &ScriptedServer, window_min: Option<u32>) -> Arc<App> {
    let mut cfg = test_config(dir, &server.origin());
    cfg.debug_ui_window_min = window_min;
    let app = App::new(AppConfig::new(cfg, RecordingPlatform::new()));
    // The conversation screens are open: with no UI, a turn parked on its card would be closed
    // at once (`pidroid_core::app` "Waiting on the user").
    app.set_ui_visible(true);
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    app
}

/// Waits (at most 10 s) until `rx`'s value satisfies `ok`, and returns it.
async fn until<T: std::fmt::Debug>(
    what: &str,
    rx: &mut watch::Receiver<Arc<T>>,
    ok: impl Fn(&T) -> bool,
) -> Arc<T> {
    let res = tokio::time::timeout(Duration::from_secs(10), rx.wait_for(|v| ok(v)))
        .await
        .map(|r| r.map(|v| v.clone()));
    match res {
        Ok(Ok(v)) => v,
        _ => panic!("{what}: not seen within 10 s; last {:?}", *rx.borrow()),
    }
}

/// Waits (at most 10 s) until [`App::selected_conversation`] is `id`. It names the conversation
/// of the latest push the feed took, and the feed's forwarding task takes a push one task hop
/// after the runtime sent it: `selectConversation` resolves once its first push is in the agent's
/// window, which can be before that task ran. Every taken push publishes the live state after
/// setting the conversation, under the feed's lock, so waking on `watch_live` misses none.
async fn shown(app: &App, id: &str) {
    let mut live = app.watch_live();
    let wait = async {
        loop {
            live.borrow_and_update();
            if app.selected_conversation().as_deref() == Some(id) {
                return;
            }
            if live.changed().await.is_err() {
                return;
            }
        }
    };
    if tokio::time::timeout(Duration::from_secs(10), wait)
        .await
        .is_err()
        || app.selected_conversation().as_deref() != Some(id)
    {
        panic!(
            "{id} not shown within 10 s; shown {:?}",
            app.selected_conversation()
        );
    }
}

fn kinds_texts(c: &UiConversation) -> Vec<(UiItemKind, String)> {
    c.items.iter().map(|i| (i.kind, i.text.clone())).collect()
}

fn turn(user: &str) -> Vec<(UiItemKind, String)> {
    vec![
        (UiItemKind::User, user.to_owned()),
        (UiItemKind::Assistant, HELLO_TEXT.to_owned()),
    ]
}

fn row<'a>(list: &'a [UiConversationMeta], id: &str) -> Option<&'a UiConversationMeta> {
    list.iter().find(|r| r.id == id)
}

async fn transcript_of(app: &App, id: &str) -> Vec<(String, String)> {
    app.with_agent(async |a| a.transcript_of(Some(id)).await)
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn new_conversation_listed_and_titled() {
    let server = server(script(HELLO)).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server, None).await;
    let mut list = app.watch_conversations();
    let first = until("first listed", &mut list, |l| l.len() == 1).await;
    assert_eq!(
        (first[0].id.as_str(), first[0].title.as_str()),
        (FIRST, "New conversation")
    );

    let id = within("new", app.new_conversation(None)).await.unwrap();
    assert_ne!(id, FIRST);
    let out = within("submit", app.submit_text("Plan the trip\nmore", vec![])).await;
    assert_eq!(out.unwrap(), SubmitOutcome::Answered);
    let l = until("titled", &mut list, |l| {
        row(l, &id).is_some_and(|r| r.title == "Plan the trip")
    })
    .await;
    assert_eq!(l[0].id, id, "the newest first: {l:?}");
    assert!(l[0].updated_ms >= l[0].created_ms);

    within("open first", app.open_conversation(FIRST))
        .await
        .unwrap();
    within("submit", app.submit_text("hi", vec![]))
        .await
        .unwrap();
    let l = until("root titled", &mut list, |l| {
        row(l, FIRST).is_some_and(|r| r.title == "hi")
    })
    .await;
    assert_eq!(l.len(), 2, "{l:?}");
    assert_eq!(l[0].id, FIRST, "updated last: {l:?}");
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn submit_goes_to_selected() {
    let server = server(script(HELLO)).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server, None).await;
    let mut conv = app.watch_conversation();
    within("submit A", app.submit_text("in A", vec![]))
        .await
        .unwrap();
    until("A's turn", &mut conv, |c| kinds_texts(c) == turn("in A")).await;

    let b = within("new", app.new_conversation(None)).await.unwrap();
    let c = until("B empty", &mut conv, |c| c.conversation_id == b).await;
    assert!(c.items.is_empty(), "{c:?}");
    within("submit B", app.submit_text("in B", vec![]))
        .await
        .unwrap();
    until("B's turn", &mut conv, |c| kinds_texts(c) == turn("in B")).await;
    assert_eq!(app.selected_conversation().as_deref(), Some(b.as_str()));

    within("open A", app.open_conversation(FIRST))
        .await
        .unwrap();
    let c = until("A shown", &mut conv, |c| {
        c.conversation_id == FIRST && !c.items.is_empty()
    })
    .await;
    assert_eq!(kinds_texts(&c), turn("in A"));
    within("open B", app.open_conversation(&b)).await.unwrap();
    let c = until("B shown", &mut conv, |c| {
        c.conversation_id == b && !c.items.is_empty()
    })
    .await;
    assert_eq!(kinds_texts(&c), turn("in B"));

    let tb = transcript_of(&app, &b).await;
    assert_eq!(tb[0], ("user".to_string(), "in B".to_string()));
    let ta = transcript_of(&app, FIRST).await;
    assert_eq!(ta.len(), 2, "{ta:?}");
    // Not a listed conversation: refused, nothing changes.
    let err = within("open", app.open_conversation("999"))
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::Invalid(_)), "{err:?}");
    let err = within("open", app.open_conversation("c1"))
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::Invalid(_)), "{err:?}");
    let c = app.watch_conversation().borrow().clone();
    assert_eq!(
        (c.conversation_id.as_str(), kinds_texts(&c)),
        (b.as_str(), turn("in B"))
    );
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Review Focus 5: switching while a turn streams in the old conversation never mixes the two,
/// and the old turn keeps running.
#[tokio::test]
async fn stale_push_after_switch_ignored() {
    let gate = Arc::new(Notify::new());
    // The first answer stalls after its first two events (mid-stream) until released.
    let mut first = script(HELLO);
    first.insert(2, Step::Gate(gate.clone()));
    let server = server(first).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server, None).await;
    let mut live = app.watch_live();
    let app2 = app.clone();
    let turn_a = tokio::spawn(async move { app2.submit_text("in A", vec![]).await });
    until("A busy", &mut live, |l| l.busy).await;

    // Every value the conversation shows from here on.
    let seen: Arc<Mutex<Vec<UiConversation>>> = Arc::default();
    let mut rx = app.watch_conversation();
    let rec = seen.clone();
    let sampler = tokio::spawn(async move {
        loop {
            rec.lock().unwrap().push((**rx.borrow_and_update()).clone());
            if rx.changed().await.is_err() {
                return;
            }
        }
    });
    let b = within("new", app.new_conversation(None)).await.unwrap();
    gate.notify_one();
    let out = within("A's turn", turn_a).await.unwrap().unwrap();
    assert_eq!(out, SubmitOutcome::Answered);
    let ta = transcript_of(&app, FIRST).await;
    assert_eq!(
        ta,
        [
            ("user".to_string(), "in A".to_string()),
            ("assistant".to_string(), HELLO_TEXT.to_string())
        ]
    );
    // Room for any push still in flight.
    tokio::time::sleep(Duration::from_millis(500)).await;
    sampler.abort();
    let seen = std::mem::take(&mut *seen.lock().unwrap());
    let after: Vec<_> = seen.iter().skip_while(|c| c.conversation_id != b).collect();
    assert!(!after.is_empty());
    for c in &after {
        assert_eq!(c.conversation_id, b, "{c:?}");
        assert!(
            c.items.is_empty(),
            "A's entries shown while B is selected: {c:?}"
        );
    }
    assert!(!app.watch_live().borrow().busy, "A's live state shown in B");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// The composer names the conversation it sends to, so a send tapped in one conversation lands
/// there even when another is shown by the time Rust runs it.
#[tokio::test]
async fn composer_submit_goes_to_the_named_conversation() {
    let server = server(script(HELLO)).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server, None).await;
    let b = within("new", app.new_conversation(None)).await.unwrap();
    shown(&app, &b).await;
    let out = within(
        "submit",
        app.submit_composer(FIRST, "in A", vec![], None, None),
    )
    .await
    .unwrap();
    assert_eq!(out, SubmitOutcome::Answered);
    assert_eq!(
        transcript_of(&app, FIRST).await,
        [
            ("user".to_string(), "in A".to_string()),
            ("assistant".to_string(), HELLO_TEXT.to_string())
        ]
    );
    assert!(transcript_of(&app, &b).await.is_empty());
    within("shutdown", app.shutdown()).await.unwrap();
}

/// No conversation and root are refused before anything is admitted.
#[tokio::test]
async fn composer_submit_refuses_root_and_no_conversation() {
    let server = server(script(HELLO)).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server, None).await;
    for id in ["", "1"] {
        let res = within("submit", app.submit_composer(id, "hi", vec![], None, None)).await;
        assert!(matches!(res, Err(AppError::Invalid(_))), "{id:?}: {res:?}");
    }
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Stop touches only the conversation it names: an idle one is a no-op that leaves another's
/// turn running and can be sent to right after.
#[tokio::test]
async fn stop_is_per_conversation() {
    let gate = Arc::new(Notify::new());
    // A's answer stalls after its first two events, never released.
    let mut first = script(HELLO);
    first.insert(2, Step::Gate(gate.clone()));
    let server = server(first).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server, None).await;
    let mut live = app.watch_live();
    let app2 = app.clone();
    let turn_a = tokio::spawn(async move {
        app2.submit_composer(FIRST, "in A", vec![], None, None)
            .await
    });
    until("A busy", &mut live, |l| l.busy).await;
    let b = within("new", app.new_conversation(None)).await.unwrap();
    shown(&app, &b).await;
    within("stop idle B", app.stop_turn(&b)).await.unwrap();
    let out = within(
        "submit B",
        app.submit_composer(&b, "in B", vec![], None, None),
    )
    .await
    .unwrap();
    assert_eq!(out, SubmitOutcome::Answered);
    assert!(!turn_a.is_finished(), "A's turn ended with B's stop");
    within("stop A", app.stop_turn(FIRST)).await.unwrap();
    let out = within("A's turn", turn_a).await.unwrap();
    assert!(
        matches!(&out, Err(e) if format!("{e:?}").contains("Unanswered: aborted")),
        "{out:?}"
    );
    assert_eq!(transcript_of(&app, &b).await.len(), 2);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A message sent during a reply waits; Take back and Stop withdraw it, its send ends as withdrawn, and it is
/// handed back once, until the draft that holds it is stored.
#[tokio::test]
async fn waiting_messages_are_handed_back() {
    let gate = Arc::new(Notify::new());
    let mut first = script(HELLO);
    first.insert(2, Step::Gate(gate.clone()));
    let server = server(first).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server, None).await;
    let mut live = app.watch_live();
    let send = |text: &'static str| {
        let app = app.clone();
        tokio::spawn(async move { app.submit_composer(FIRST, text, vec![], None, None).await })
    };
    let running_turn = send("first");
    until("busy", &mut live, |l| l.busy).await;
    let second = send("second");
    until("second waits", &mut live, |l| l.waiting.len() == 1).await;
    let third = send("third");
    let l = until("third waits", &mut live, |l| l.waiting.len() == 2).await;
    assert!(l.waiting.iter().all(|w| w.state == UiWaitingState::Waiting));
    assert_eq!(l.waiting[0].text, "second");

    assert!(within("take back", app.take_back(FIRST, &l.waiting[0].id))
        .await
        .unwrap());
    assert_eq!(
        within("second ends", second).await.unwrap().unwrap(),
        SubmitOutcome::Withdrawn
    );
    within("stop", app.stop_turn(FIRST)).await.unwrap();
    assert_eq!(
        within("third ends", third).await.unwrap().unwrap(),
        SubmitOutcome::Withdrawn
    );
    assert!(within("first ends", running_turn).await.unwrap().is_err());

    let back = within("returned", app.returned_sends(FIRST)).await.unwrap();
    let texts: Vec<&str> = back.iter().map(|s| s.text.as_str()).collect();
    assert_eq!(texts, ["second", "third"]);
    let draft = UiDraft {
        text: "second\n\nthird".into(),
        ..UiDraft::default()
    };
    let ids = back.iter().map(|s| s.id.clone()).collect();
    within("taken", app.take_returned(FIRST, draft.clone(), ids))
        .await
        .unwrap();
    assert!(within("none left", app.returned_sends(FIRST))
        .await
        .unwrap()
        .is_empty());
    // The draft stored is the one handed over, and no send is left pending to be added to it.
    assert_eq!(app.composer_draft(FIRST).await.unwrap(), Some(draft));
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A message queued behind a run that then fails reads as not sent, and its send ends rather than waiting for a
/// Retry that may never come.
#[tokio::test]
async fn a_send_behind_a_failed_run_ends() {
    let gate = Arc::new(Notify::new());
    let mut first = script(HELLO);
    first.truncate(2);
    first.push(Step::Gate(gate.clone()));
    first.push(Step::End);
    let server = ScriptedServer::start(vec![(
        "/v1/messages",
        vec![first, vec![Step::Status(400), Step::End]],
    )])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server, None).await;
    let mut live = app.watch_live();
    let send = |text: &'static str| {
        let app = app.clone();
        tokio::spawn(async move { app.submit_composer(FIRST, text, vec![], None, None).await })
    };
    let first_turn = send("first");
    until("busy", &mut live, |l| l.busy).await;
    let second = send("second");
    until("second waits", &mut live, |l| l.waiting.len() == 1).await;
    gate.notify_one();
    assert!(within("first fails", first_turn).await.unwrap().is_err());
    assert_eq!(
        within("second ends", second).await.unwrap().unwrap(),
        SubmitOutcome::Parked
    );
    let l = until("not sent", &mut live, |l| !l.busy && l.waiting.len() == 1).await;
    assert_eq!(l.waiting[0].state, UiWaitingState::NotSent);
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn rename_and_pin() {
    let server = server(script(HELLO)).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server, None).await;
    let mut list = app.watch_conversations();
    let b = within("new", app.new_conversation(None)).await.unwrap();
    let l = until("B listed", &mut list, |l| l.len() == 2).await;
    assert_eq!(l[0].id, b);
    within(
        "meta",
        app.set_conversation_meta(FIRST, Some("X".into()), Some(true), None),
    )
    .await
    .unwrap();
    let l = until("X first", &mut list, |l| l[0].title == "X").await;
    assert_eq!((l[0].id.as_str(), l[0].pinned), (FIRST, true));
    // A title must be one plain line of 1 to 200 bytes; an unlisted id is refused.
    for bad in ["", "  ", "a\nb", "a\u{202E}b", &"x".repeat(201)] {
        let err = app
            .set_conversation_meta(FIRST, Some(bad.to_string()), None, None)
            .await
            .unwrap_err();
        assert!(matches!(err, AppError::Invalid(_)), "{bad:?}: {err:?}");
    }
    let err = app
        .set_conversation_meta("999", None, Some(true), None)
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::Invalid(_)), "{err:?}");
    // Unpinned again: the newest first.
    within(
        "unpin",
        app.set_conversation_meta(FIRST, None, Some(false), None),
    )
    .await
    .unwrap();
    let l = until("unpinned", &mut list, |l| l.iter().all(|r| !r.pinned)).await;
    assert_eq!(l[0].id, b);
    assert_eq!(row(&l, FIRST).unwrap().title, "X");
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn list_survives_restart() {
    let server = server(script(HELLO)).await;
    let dir = tempfile::tempdir().unwrap();
    let first = running(dir.path(), &server, None).await;
    let b = within("new", first.new_conversation(None)).await.unwrap();
    within("submit", first.submit_text("Trip", vec![]))
        .await
        .unwrap();
    within(
        "pin",
        first.set_conversation_meta(FIRST, Some("Root".into()), Some(true), None),
    )
    .await
    .unwrap();
    let mut list = first.watch_conversations();
    let before = until("both", &mut list, |l| {
        l.len() == 2 && l[0].title == "Root" && row(l, &b).is_some_and(|r| r.title == "Trip")
    })
    .await;
    within("shutdown", first.shutdown()).await.unwrap();
    drop(first);

    let app = running(dir.path(), &server, None).await;
    let mut list = app.watch_conversations();
    let after = until("the list", &mut list, |l| !l.is_empty()).await;
    assert_eq!(*after, *before);
    within("shutdown", app.shutdown()).await.unwrap();
}

async fn archive(app: &App, id: &str, archived: bool) {
    within(
        "archive",
        app.set_conversation_meta(id, None, None, Some(archived)),
    )
    .await
    .unwrap();
    let mut list = app.watch_conversations();
    until("archived", &mut list, |l| {
        row(l, id).is_some_and(|r| r.archived == archived)
    })
    .await;
}

/// The archived state is kept over a restart, a start shows a conversation that is not archived,
/// and a message the user sends unarchives the one it is sent to.
#[tokio::test]
async fn an_archived_conversation_is_kept_so_until_a_message_is_sent_in_it() {
    let server = server(script(HELLO)).await;
    let dir = tempfile::tempdir().unwrap();
    let first = running(dir.path(), &server, None).await;
    let b = within("new", first.new_conversation(None)).await.unwrap();
    within("submit", first.submit_text("Trip", vec![]))
        .await
        .unwrap();
    let mut list = first.watch_conversations();
    let before = until("titled", &mut list, |l| {
        row(l, &b).is_some_and(|r| r.title == "Trip")
    })
    .await;
    archive(&first, &b, true).await;
    let held = first.watch_conversations().borrow().clone();
    let (was, is) = (row(&before, &b).unwrap(), row(&held, &b).unwrap());
    assert_eq!((is.updated_ms, is.pinned), (was.updated_ms, was.pinned));
    // It stays open.
    assert_eq!(first.selected_conversation().as_deref(), Some(b.as_str()));
    within("shutdown", first.shutdown()).await.unwrap();
    drop(first);

    let app = running(dir.path(), &server, None).await;
    let mut list = app.watch_conversations();
    let l = until("the list", &mut list, |l| l.len() == 2).await;
    assert!(row(&l, &b).unwrap().archived, "{l:?}");
    assert!(!row(&l, FIRST).unwrap().archived, "{l:?}");
    // The latest is archived: the start shows the other.
    shown(&app, FIRST).await;
    within("open", app.open_conversation(&b)).await.unwrap();
    assert!(row(&list.borrow(), &b).unwrap().archived);
    within("submit", app.submit_text("again", vec![]))
        .await
        .unwrap();
    until("unarchived", &mut list, |l| {
        row(l, &b).is_some_and(|r| !r.archived)
    })
    .await;
    within("shutdown", app.shutdown()).await.unwrap();
}

/// With every conversation archived, a start shows the latest of them.
#[tokio::test]
async fn a_start_with_every_conversation_archived_shows_the_latest() {
    let server = server(script(HELLO)).await;
    let dir = tempfile::tempdir().unwrap();
    let first = running(dir.path(), &server, None).await;
    let b = within("new", first.new_conversation(None)).await.unwrap();
    within("submit", first.submit_text("Trip", vec![]))
        .await
        .unwrap();
    archive(&first, FIRST, true).await;
    archive(&first, &b, true).await;
    within("shutdown", first.shutdown()).await.unwrap();
    drop(first);

    let app = running(dir.path(), &server, None).await;
    shown(&app, &b).await;
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Archiving hides nothing that waits for the user: the approval is in the Inbox, and answering it
/// leaves the conversation archived.
#[tokio::test]
async fn an_approval_in_an_archived_conversation_is_in_the_inbox() {
    let server = server(script(TOOL_WRITE)).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server, None).await;
    let out = within("submit", app.submit_text("write it", vec![]))
        .await
        .unwrap();
    assert_eq!(out, SubmitOutcome::Parked);
    archive(&app, FIRST, true).await;
    let mut inbox = app.watch_inbox();
    let seen = within("card", inbox.wait_for(|i| !i.asks.is_empty()))
        .await
        .unwrap()
        .clone();
    assert_eq!(seen.asks[0].conversation_id.as_deref(), Some(FIRST));
    let card = seen.approvals().remove(0);
    within(
        "answer",
        app.answer_approval(&card.id, ApprovalAnswer::Allow(GrantScope::Once)),
    )
    .await
    .unwrap();
    let mut conv = app.watch_conversation();
    until("answered", &mut conv, |c| {
        c.items.iter().any(|i| i.text == HELLO_TEXT)
    })
    .await;
    let held = app.watch_conversations().borrow().clone();
    assert!(row(&held, FIRST).unwrap().archived, "{held:?}");
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn fork_is_listed_task_owned_is_not() {
    let server = server(script(TOOL_WRITE)).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server, None).await;
    // The write call parks on its approval: a live task to own a conversation.
    let out = within("submit", app.submit_text("write it", vec![]))
        .await
        .unwrap();
    assert_eq!(out, SubmitOutcome::Parked);
    let call = |export: &'static str| {
        let app = app.clone();
        async move {
            let out = app
                .with_agent(async |a| a.debug_call("agent", export, "[]").await)
                .await
                .unwrap()
                .unwrap();
            serde_json::from_str::<String>(&out).unwrap()
        }
    };
    let fork = within("fork", call("debugFork")).await;
    let owned = within("owned", call("debugCreateTaskOwned")).await;
    let mut list = app.watch_conversations();
    let l = until("the fork", &mut list, |l| row(l, &fork).is_some()).await;
    assert_eq!(row(&l, &fork).unwrap().title, "New conversation");
    tokio::time::sleep(Duration::from_millis(300)).await;
    let l = app.watch_conversations().borrow().clone();
    assert!(
        row(&l, &owned).is_none(),
        "a task-owned conversation is listed: {l:?}"
    );
    assert_eq!(l.len(), 2, "{l:?}");
    // Nor can it be opened.
    let err = app.open_conversation(&owned).await.unwrap_err();
    assert!(matches!(err, AppError::Invalid(_)), "{err:?}");
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn meta_and_admission_atomic() {
    let server = server(script(HELLO)).await;
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = test_config(dir.path(), &server.origin());
    cfg.storage_backoff = [Duration::from_millis(10); 3];
    let app = App::new(AppConfig::new(cfg, RecordingPlatform::new()));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    let b = within("new", app.new_conversation(None)).await.unwrap();
    let mut list = app.watch_conversations();
    until("B listed", &mut list, |l| row(l, &b).is_some()).await;
    app.with_agent(async |a| a.debug_fail_storage_commits(1))
        .await
        .unwrap();
    let res = within("submit", app.submit_text("Doomed title", vec![])).await;
    assert!(res.is_err(), "{res:?}");
    // The failure is counted, then storage recovers (a new runtime over the same database).
    within("recovery", async {
        loop {
            let (state, attempts) = app
                .with_agent(async |a| (a.state(), a.debug_storage_attempts()))
                .await
                .unwrap();
            if attempts >= 1 || state != AgentState::Running {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        while app.with_agent(async |a| a.state()).await.unwrap() != AgentState::Running {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    within("shutdown", app.shutdown()).await.unwrap();
    drop(app);

    // What storage holds: neither the input nor the title.
    let app = App::new(AppConfig::new(
        test_config(dir.path(), &server.origin()),
        RecordingPlatform::new(),
    ));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    let tb = within("transcript", transcript_of(&app, &b)).await;
    assert!(tb.is_empty(), "the input was stored: {tb:?}");
    let mut list = app.watch_conversations();
    let l = until("the list", &mut list, |l| row(l, &b).is_some()).await;
    let meta = row(&l, &b).unwrap();
    assert_eq!(meta.title, "New conversation");
    assert_eq!(meta.updated_ms, meta.created_ms, "updatedMs was stored");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// F11: a conversation parked on an approval does not make another conversation's turn
/// report `Parked`.
#[tokio::test]
async fn submit_answered_while_other_parked() {
    let server = server(script(TOOL_WRITE)).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server, None).await;
    let b = within("new", app.new_conversation(None)).await.unwrap();
    let out = within("submit B", app.submit_text("write it", vec![]))
        .await
        .unwrap();
    assert_eq!(out, SubmitOutcome::Parked);
    assert_eq!(app.pending_approvals().await.unwrap().len(), 1);
    within("open A", app.open_conversation(FIRST))
        .await
        .unwrap();
    let out = within("submit A", app.submit_text("hello", vec![]))
        .await
        .unwrap();
    assert_eq!(out, SubmitOutcome::Answered);
    // B is still parked, and a second input to it queues behind the park.
    within("open B", app.open_conversation(&b)).await.unwrap();
    let out = within("submit B again", app.submit_text("and more", vec![]))
        .await
        .unwrap();
    assert_eq!(out, SubmitOutcome::Parked);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// P18: "Show older messages" pages the selected conversation only.
#[tokio::test]
async fn load_earlier_pages_selected() {
    let server = server(script(HELLO)).await;
    let dir = tempfile::tempdir().unwrap();
    let first = running(dir.path(), &server, None).await;
    within("root turn", first.submit_text("root turn", vec![]))
        .await
        .unwrap();
    let b = within("new", first.new_conversation(None)).await.unwrap();
    for n in 1..=3 {
        within("submit", first.submit_text(&format!("turn {n}"), vec![]))
            .await
            .unwrap();
    }
    within("shutdown", first.shutdown()).await.unwrap();
    drop(first);

    // At boot the runtime shows the conversation updated last: B.
    let app = running(dir.path(), &server, Some(2)).await;
    let mut conv = app.watch_conversation();
    let c = until("B's window", &mut conv, |c| !c.items.is_empty()).await;
    assert_eq!(c.conversation_id, b);
    assert_eq!(kinds_texts(&c), turn("turn 3"));
    assert!(c.has_earlier);
    let mut loads = 0;
    while within("load earlier", app.load_earlier()).await.unwrap() {
        loads += 1;
        assert!(loads < 10, "load_earlier never stops");
    }
    let c = app.watch_conversation().borrow().clone();
    assert!(!c.has_earlier);
    let mut want = turn("turn 1");
    want.extend(turn("turn 2"));
    want.extend(turn("turn 3"));
    assert_eq!(kinds_texts(&c), want);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// F14: a runtime-reported title never carries card-unsafe characters.
#[tokio::test]
async fn title_stripped() {
    let server = server(script(HELLO)).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server, None).await;
    let b = within("new", app.new_conversation(None)).await.unwrap();
    within(
        "submit",
        app.submit_text("Hi\u{202E}there\nsecond line", vec![]),
    )
    .await
    .unwrap();
    let mut list = app.watch_conversations();
    until("titled", &mut list, |l| {
        row(l, &b).is_some_and(|r| r.title == "Hithere")
    })
    .await;
    // Rust strips them too, whatever the runtime sends.
    let push = json!({"items": [
        {"id": "1", "title": "a\u{2066}b\r\nc\u{0}", "createdMs": 1, "updatedMs": 2, "pinned": false},
    ]});
    app.with_agent(async |a| {
        a.debug_host_call("ui_conversations", Message::json(push.to_string()))
            .await
            .unwrap();
    })
    .await
    .unwrap();
    let l = until("cleaned", &mut list, |l| l.len() == 1).await;
    assert_eq!(l[0].title, "abc");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Review fix 1: overlapping opens (a double tap, a route and a tap) end with the feed and the
/// agent on the same, last-asked conversation, also after a runtime restart.
#[tokio::test]
async fn overlapping_opens_then_restart() {
    let server = server(script(HELLO)).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server, None).await;
    let b = within("new B", app.new_conversation(None)).await.unwrap();
    let c = within("new C", app.new_conversation(None)).await.unwrap();
    within("open first", app.open_conversation(FIRST))
        .await
        .unwrap();
    let mut conv = app.watch_conversation();
    let app_b = app.clone();
    let b2 = b.clone();
    let open_b = tokio::spawn(async move { app_b.open_conversation(&b2).await });
    // B's open holds the selection (its request is applied); C's overlaps it.
    until("B asked for", &mut conv, |v| v.conversation_id == b).await;
    let app_c = app.clone();
    let c2 = c.clone();
    let open_c = tokio::spawn(async move { app_c.open_conversation(&c2).await });
    within("open B", open_b).await.unwrap().unwrap();
    within("open C", open_c).await.unwrap().unwrap();
    until("C shown", &mut conv, |v| v.conversation_id == c).await;
    let agent_sel = app
        .with_agent(async |a| a.selected_conversation())
        .await
        .unwrap();
    assert_eq!(agent_sel.as_deref(), Some(c.as_str()));

    let took = app
        .with_agent(async |a| a.debug_poison_runtime().await)
        .await
        .unwrap();
    took.unwrap();
    let out = within("submit", app.submit_text("after restart", vec![]))
        .await
        .unwrap();
    assert_eq!(out, SubmitOutcome::Answered);
    let v = until("C's turn", &mut conv, |v| {
        kinds_texts(v) == turn("after restart")
    })
    .await;
    assert_eq!(v.conversation_id, c);
    assert_eq!(app.selected_conversation().as_deref(), Some(c.as_str()));
    assert_eq!(transcript_of(&app, &c).await.len(), 2);
    assert!(transcript_of(&app, &b).await.is_empty());
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Review fix 4: a refused open puts back what was shown, pages loaded earlier included.
#[tokio::test]
async fn failed_open_keeps_loaded_pages() {
    let server = server(script(HELLO)).await;
    let dir = tempfile::tempdir().unwrap();
    let first = running(dir.path(), &server, None).await;
    for n in 1..=3 {
        within("submit", first.submit_text(&format!("turn {n}"), vec![]))
            .await
            .unwrap();
    }
    within("shutdown", first.shutdown()).await.unwrap();
    drop(first);
    let app = running(dir.path(), &server, Some(2)).await;
    let mut conv = app.watch_conversation();
    until("the window", &mut conv, |c| !c.items.is_empty()).await;
    while within("load earlier", app.load_earlier()).await.unwrap() {}
    let before = app.watch_conversation().borrow().clone();
    assert_eq!(before.items.len(), 6);
    let err = within("open", app.open_conversation("999"))
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::Invalid(_)), "{err:?}");
    let after = app.watch_conversation().borrow().clone();
    assert_eq!(after.items, before.items);
    assert_eq!(after.conversation_id, FIRST);
    assert!(after.rev > before.rev);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Review fix 5: an App-level agent restart keeps the conversation the user showed, though
/// another was updated later.
#[tokio::test]
async fn selection_survives_agent_restart() {
    let server = server(script(HELLO)).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server, None).await;
    let b = within("new", app.new_conversation(None)).await.unwrap();
    within("submit B", app.submit_text("in B", vec![]))
        .await
        .unwrap();
    within("open first", app.open_conversation(FIRST))
        .await
        .unwrap();
    within("submit root", app.submit_text("in root", vec![]))
        .await
        .unwrap();
    within("open B", app.open_conversation(&b)).await.unwrap();
    within("shutdown", app.shutdown()).await.unwrap();
    assert_eq!(within("reopen", app.app_opened()).await, AppStatus::Running);
    let mut conv = app.watch_conversation();
    let v = until("B again", &mut conv, |v| kinds_texts(v) == turn("in B")).await;
    assert_eq!(v.conversation_id, b);
    within("submit", app.submit_text("more", vec![]))
        .await
        .unwrap();
    assert_eq!(transcript_of(&app, &b).await.len(), 4);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Replaces the conversation list's rows with fresh ones for `ids` (test hook
/// `debugSetConversationRows`, a stand-in for rows lost or written by an older build).
async fn set_rows(app: &App, ids: &[&str]) {
    let args = json!([ids]).to_string();
    app.with_agent(async |a| {
        a.debug_call("agent", "debugSetConversationRows", &args)
            .await
    })
    .await
    .unwrap()
    .unwrap();
}

/// Task 0 (owner 2026-11-28): Durable's root conversation is a hidden system conversation. A
/// fresh data dir lists one conversation, 2, selected; root can be neither opened nor
/// submitted to, and a restart keeps showing 2.
#[tokio::test]
async fn root_is_hidden() {
    let server = server(script(HELLO)).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server, None).await;
    let mut list = app.watch_conversations();
    let l = until("listed", &mut list, |l| !l.is_empty()).await;
    let ids: Vec<&str> = l.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, [FIRST]);
    let mut conv = app.watch_conversation();
    until("2 shown", &mut conv, |c| c.conversation_id == FIRST).await;
    assert_eq!(app.selected_conversation().as_deref(), Some(FIRST));

    let err = within("open root", app.open_conversation(ROOT))
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::Invalid(_)), "{err:?}");
    let res = app
        .with_agent(async |a| a.submit("to root", "r_root", Some(ROOT)).await)
        .await
        .unwrap();
    assert!(res.is_err(), "a submit to root was admitted: {res:?}");
    // The composer's submit goes to 2.
    within("submit", app.submit_text("hi", vec![]))
        .await
        .unwrap();
    assert_eq!(transcript_of(&app, FIRST).await.len(), 2);
    let l = until("titled", &mut list, |l| l[0].title == "hi").await;
    assert_eq!(l.len(), 1, "{l:?}");

    within("shutdown", app.shutdown()).await.unwrap();
    drop(app);
    let app = running(dir.path(), &server, None).await;
    let mut conv = app.watch_conversation();
    let c = until("2 again", &mut conv, |c| !c.items.is_empty()).await;
    assert_eq!(c.conversation_id, FIRST);
    assert_eq!(app.selected_conversation().as_deref(), Some(FIRST));
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A conversation with messages and no row (dropped by an older build) is listed again after a
/// start, with its title.
#[tokio::test]
async fn conversations_without_a_row_come_back() {
    let server = server(script(HELLO)).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server, None).await;
    within("submit", app.submit_text("in two", vec![]))
        .await
        .unwrap();
    let b = within("new", app.new_conversation(None)).await.unwrap();
    within("submit B", app.submit_text("in B", vec![]))
        .await
        .unwrap();
    set_rows(&app, &[&b]).await;
    within("shutdown", app.shutdown()).await.unwrap();
    drop(app);
    let app = running(dir.path(), &server, None).await;
    let mut list = app.watch_conversations();
    let l = until("both", &mut list, |l| l.len() == 2).await;
    let row = l.iter().find(|r| r.id == FIRST).unwrap();
    assert_eq!(row.title, "in two");
    within("open", app.open_conversation(FIRST)).await.unwrap();
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Task 0: when no conversation is listed, boot creates one and shows it, never root.
#[tokio::test]
async fn last_conversation_replaced() {
    let server = server(script(HELLO)).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server, None).await;
    within("submit", app.submit_text("in 2", vec![]))
        .await
        .unwrap();
    set_rows(&app, &[]).await;
    within("shutdown", app.shutdown()).await.unwrap();
    assert_eq!(within("reopen", app.app_opened()).await, AppStatus::Running);
    let mut list = app.watch_conversations();
    // The conversation that lost its row comes back beside the new one.
    let l = until("a new one", &mut list, |l| l.len() == 2).await;
    let id = l.iter().find(|r| r.id != FIRST).unwrap().id.clone();
    assert_ne!(id, ROOT);
    let mut conv = app.watch_conversation();
    until("shown", &mut conv, |c| c.conversation_id == id).await;
    assert_eq!(app.selected_conversation().as_deref(), Some(id.as_str()));
    within("submit", app.submit_text("in the new one", vec![]))
        .await
        .unwrap();
    assert_eq!(transcript_of(&app, &id).await.len(), 2);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A conversation list that names root (an older layout) is refused with a "Clear storage"
/// instruction.
#[tokio::test]
async fn listed_root_refused() {
    let server = server(script(HELLO)).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server, None).await;
    set_rows(&app, &[ROOT, FIRST]).await;
    within("shutdown", app.shutdown()).await.unwrap();
    drop(app);
    let app = App::new(AppConfig::new(
        test_config(dir.path(), &server.origin()),
        RecordingPlatform::new(),
    ));
    match within("start", app.start(false)).await {
        AppStatus::Failed(err) => assert!(err.contains("Clear storage"), "{err}"),
        s => panic!("started: {s:?}"),
    }
}

/// Task 0 review: rows that are listed but name no conversation (here an id never created)
/// count as none: boot creates a conversation and shows it, never root, and never fails.
#[tokio::test]
async fn unresolvable_rows_replaced() {
    let server = server(script(HELLO)).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server, None).await;
    set_rows(&app, &["999"]).await;
    within("shutdown", app.shutdown()).await.unwrap();
    assert_eq!(within("reopen", app.app_opened()).await, AppStatus::Running);
    let mut list = app.watch_conversations();
    let l = until("a new one", &mut list, |l| l.len() == 2).await;
    let id = l.iter().find(|r| r.id != "999").unwrap().id.clone();
    assert!(id != ROOT && id != FIRST, "{l:?}");
    let mut conv = app.watch_conversation();
    until("shown", &mut conv, |c| c.conversation_id == id).await;
    within("submit", app.submit_text("in the new one", vec![]))
        .await
        .unwrap();
    assert_eq!(transcript_of(&app, &id).await.len(), 2);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Conversation `id`'s folder, as the app shows it.
async fn folder(app: &App, id: &str) -> String {
    within("open", app.open_conversation(id)).await.unwrap();
    shown(app, id).await;
    let mut live = app.watch_live();
    let l = until("the agent", &mut live, |l| l.agent.is_some()).await;
    let agent = l.agent.as_ref().unwrap();
    agent.folder.clone().unwrap_or("/workspace".into())
}

/// Waits until conversation `id` shows folder `want`: the feed follows a change.
async fn shows_folder(app: &App, id: &str, want: &str) {
    within("open", app.open_conversation(id)).await.unwrap();
    shown(app, id).await;
    let mut live = app.watch_live();
    until(want, &mut live, |l| {
        l.agent
            .as_ref()
            .is_some_and(|a| a.folder.as_deref().unwrap_or("/workspace") == want)
    })
    .await;
}

/// Whether `folder` is `/workspace/conversations/<date>-<id>`.
fn is_own(folder: &str, id: &str) -> bool {
    folder
        .strip_prefix("/workspace/conversations/")
        .and_then(|name| name.strip_suffix(&format!("-{id}")))
        .is_some_and(|date| date.parse::<jiff::civil::Date>().is_ok())
}

/// Runs a turn of conversation `id` in which the model makes one tool call, and returns the call's
/// result text.
async fn turn_in(app: &App, id: &str) -> String {
    within("open", app.open_conversation(id)).await.unwrap();
    let out = within("submit", app.submit_text("go", vec![])).await;
    assert_eq!(out.unwrap(), SubmitOutcome::Answered);
    let out = app
        .with_agent(async |a| {
            a.debug_call("agent", "debugToolResults", &json!([id]).to_string())
                .await
        })
        .await
        .unwrap()
        .unwrap();
    let results: Vec<String> = serde_json::from_str(&out).unwrap();
    results.last().expect("a tool result").clone()
}

/// A server whose model makes one of `calls` per turn, in order.
async fn calling(calls: &[(&str, serde_json::Value)]) -> ScriptedServer {
    let scripts = calls
        .iter()
        .flat_map(|c| {
            let call = common::tool_calls_sse(std::slice::from_ref(c));
            [script(&call), script(HELLO)]
        })
        .collect();
    ScriptedServer::start(vec![("/v1/messages", scripts)]).await
}

#[tokio::test]
async fn each_new_conversation_works_in_its_own_folder() {
    let write = |text: &str| ("write", json!({"path": "notes.md", "content": text}));
    let server = calling(&[write("one"), write("two")]).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server, None).await;
    let disk = |folder: &str| dir.path().join("vfs").join(&folder[1..]);
    let grants = within("grants", app.grants()).await.unwrap().len();

    // The one boot creates, and one the user starts.
    let second = within("new", app.new_conversation(None)).await.unwrap();
    let folders = [folder(&app, FIRST).await, folder(&app, &second).await];
    assert!(is_own(&folders[0], FIRST), "{folders:?}");
    assert!(is_own(&folders[1], &second), "{folders:?}");
    // Neither folder is made before it is used.
    assert!(!folders.iter().any(|f| disk(f).exists()), "{folders:?}");

    // The same relative name is a file of its own in each, and neither write asks the user.
    turn_in(&app, FIRST).await;
    turn_in(&app, &second).await;
    let read = |f: &str| std::fs::read_to_string(disk(f).join("notes.md")).unwrap();
    assert_eq!([read(&folders[0]), read(&folders[1])], ["one", "two"]);
    assert_eq!(
        within("grants", app.grants()).await.unwrap().len(),
        grants,
        "a permission was added"
    );

    // `/workspace` stays a choice.
    within("folder", app.set_conversation_folder(&second, "/workspace"))
        .await
        .unwrap();
    shows_folder(&app, &second, "/workspace").await;
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn a_conversations_own_folder_comes_back_when_it_is_missing() {
    let ls = || ("ls", json!({"path": "."}));
    let server = calling(&[ls(), ls()]).await;
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join("vfs/workspace");
    let app = running(dir.path(), &server, None).await;
    let own = folder(&app, FIRST).await;
    within("shutdown", app.shutdown()).await.unwrap();
    // What a restore leaves of the workspace.
    std::fs::remove_dir_all(&workspace).ok();
    std::fs::create_dir(&workspace).unwrap();

    let app = running(dir.path(), &server, None).await;
    let listed = turn_in(&app, FIRST).await;
    assert!(!listed.contains("not_found"), "{listed}");
    let on_disk = dir.path().join("vfs").join(&own[1..]);
    assert!(on_disk.is_dir(), "{own} is still missing: {listed}");

    // A folder the user picked stays missing.
    let mine = workspace.join("mine");
    std::fs::create_dir(&mine).unwrap();
    within(
        "pick",
        app.set_conversation_folder(FIRST, "/workspace/mine"),
    )
    .await
    .unwrap();
    std::fs::remove_dir(&mine).unwrap();
    turn_in(&app, FIRST).await;
    assert!(!mine.exists());
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn a_conversations_own_folder_stays_a_choice_and_is_made_only_when_used() {
    let ls = ("ls", json!({"path": "."}));
    let server = calling(std::slice::from_ref(&ls)).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server, None).await;
    let own = folder(&app, FIRST).await;
    let on_disk = dir.path().join("vfs").join(&own[1..]);
    let choices = async |id: &str| within("choices", app.folder_choices(id)).await;
    assert_eq!(choices(FIRST).await, [own.as_str(), "/workspace"]);

    // Another conversation is offered its own, not this one.
    let second = within("new", app.new_conversation(None)).await.unwrap();
    let theirs = choices(&second).await;
    assert!(is_own(&theirs[0], &second), "{theirs:?}");

    // Away and back, before anything used it.
    within("away", app.set_conversation_folder(FIRST, "/files"))
        .await
        .unwrap();
    assert_eq!(choices(FIRST).await, [own.as_str(), "/workspace"]);
    within("back", app.set_conversation_folder(FIRST, &own))
        .await
        .unwrap();
    shows_folder(&app, FIRST, &own).await;
    assert!(!on_disk.exists(), "{own} was made before it was used");
    turn_in(&app, FIRST).await;
    assert!(on_disk.is_dir());

    // A file of that name is not a folder.
    within("away", app.set_conversation_folder(FIRST, "/files"))
        .await
        .unwrap();
    std::fs::remove_dir(&on_disk).unwrap();
    std::fs::write(&on_disk, "").unwrap();
    let refused = within("back", app.set_conversation_folder(FIRST, &own)).await;
    assert!(refused.is_err(), "{refused:?}");

    // A conversation started in a picked folder has none of its own.
    let picked = within(
        "new",
        app.new_conversation_in(None, Some("/workspace".into())),
    )
    .await
    .unwrap();
    assert_eq!(choices(&picked).await, ["/workspace"]);
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn a_fork_works_in_its_parents_folder() {
    let server = server(script(HELLO)).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server, None).await;
    within("submit", app.submit_text("hi", vec![]))
        .await
        .unwrap();
    let own = folder(&app, FIRST).await;
    let out = app
        .with_agent(async |a| a.debug_call("agent", "debugFork", "[]").await)
        .await
        .unwrap()
        .unwrap();
    let fork: String = serde_json::from_str(&out).unwrap();
    assert_eq!(folder(&app, &fork).await, own);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A turn whose runtime is discarded after its message was stored reads interrupted: the message is in the
/// conversation once and is not handed back to the composer.
#[tokio::test]
async fn a_stored_message_survives_a_discarded_runtime() {
    let mut first = script(HELLO);
    first.truncate(3);
    first.push(Step::Sleep(Duration::from_secs(600)));
    let server = server(first).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server, None).await;
    let mut live = app.watch_live();
    let app2 = app.clone();
    let turn_a =
        tokio::spawn(async move { app2.submit_composer(FIRST, "hi", vec![], None, None).await });
    until("busy", &mut live, |l| l.busy).await;
    app.with_agent(async |a| a.debug_poison_runtime().await)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        within("the send", turn_a).await.unwrap().unwrap(),
        SubmitOutcome::Interrupted
    );
    let mut conv = app.watch_conversation();
    let v = until("the feed", &mut conv, |v| !v.items.is_empty()).await;
    assert_eq!(
        v.items
            .iter()
            .filter(|i| i.kind == UiItemKind::User && i.text == "hi")
            .count(),
        1,
        "{:?}",
        kinds_texts(&v)
    );
    assert_eq!(app.composer_draft(FIRST).await.unwrap(), None);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Messages waiting behind a reply stay waiting after the app restarts, and are not handed back.
#[tokio::test]
async fn waiting_messages_survive_a_restart() {
    let stalled = || {
        let mut steps = script(HELLO);
        steps.truncate(2);
        steps.push(Step::Sleep(Duration::from_secs(600)));
        steps
    };
    let server = ScriptedServer::start(vec![("/v1/messages", vec![stalled(), stalled()])]).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server, None).await;
    let mut live = app.watch_live();
    let send = |text: &'static str| {
        let app = app.clone();
        tokio::spawn(async move { app.submit_composer(FIRST, text, vec![], None, None).await })
    };
    let first_turn = send("first");
    until("busy", &mut live, |l| l.busy).await;
    let second = send("second");
    until("second waits", &mut live, |l| l.waiting.len() == 1).await;
    // The process ends with both sends still waiting on their turns: nothing hears how they end, and the close
    // cuts off the stalled request.
    for turn in [first_turn, second] {
        turn.abort();
        let _ = turn.await;
    }
    let _ = within("shutdown", app.shutdown()).await;
    drop((live, app));
    let app = running(dir.path(), &server, None).await;
    let mut live = app.watch_live();
    let l = until("still waiting", &mut live, |l| l.waiting.len() == 1).await;
    assert_eq!(l.waiting[0].text, "second");
    assert!(within("none back", app.returned_sends(FIRST))
        .await
        .unwrap()
        .is_empty());
    assert_eq!(app.composer_draft(FIRST).await.unwrap(), None);
    // The resumed turn is stalled again, so this close cuts it off too.
    let _ = within("shutdown", app.shutdown()).await;
}
