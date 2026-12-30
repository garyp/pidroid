//! The Chats list's search of message text (`App::search_conversations`).

use crate::common;

use common::{script, within};

use common::{inline, install, test_config};
use pidroid_core::app::{App, AppConfig, AppStatus};
use pidroid_core::runtime::Message;
use pidroid_core::ui::api::types::{UiItemKind, UiRendererMessage};
use pidroid_core::waker::RecordingPlatform;
use serde_json::json;
use std::path::Path;
use std::sync::Arc;
use test_support::ScriptedServer;

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");

#[tokio::test]
async fn a_phrase_from_a_reply_finds_its_conversation_with_an_excerpt() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let dir = tempfile::tempdir().unwrap();
    let app = App::new(AppConfig::new(
        test_config(dir.path(), &server.origin()),
        RecordingPlatform::new(),
    ));
    app.set_ui_visible(true);
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    // A bidi override the user typed comes back in no excerpt.
    within(
        "submit",
        app.submit_text("plant\u{202e} the medlar", vec![]),
    )
    .await
    .unwrap();

    let found = within("reply", app.search_conversations("THERE hello"))
        .await
        .unwrap();
    assert!(!found.partial);
    assert_eq!(found.hits.len(), 1, "{found:?}");
    assert_eq!(found.hits[0].who, "assistant");
    assert_eq!(found.hits[0].excerpt, "Hello there.");
    // The hit names the message that matched: its item's key.
    let mut conv = app.watch_conversation();
    let shown = within("the reply", conv.wait_for(|c| c.items.len() == 2))
        .await
        .unwrap()
        .clone();
    assert_eq!(found.hits[0].entry_id, shown.items[1].key);
    assert!(within(
        "show",
        app.show_entry(&shown.conversation_id, &found.hits[0].entry_id)
    )
    .await
    .unwrap());

    // The title is the first message, so this one matches by its title too, and keeps its hit.
    let titled = within("title", app.search_conversations("medlar"))
        .await
        .unwrap();
    assert_eq!(titled.hits.len(), 1, "{titled:?}");
    assert_eq!(titled.hits[0].entry_id, shown.items[0].key);

    // A query of any length is searched for.
    let long = "there ".repeat(60);
    let found = within("long", app.search_conversations(&long))
        .await
        .unwrap();
    assert_eq!(found.hits.len(), 1, "{found:?}");

    for none in ["", "   ", "absent", &"x".repeat(201)] {
        let found = within("none", app.search_conversations(none))
            .await
            .unwrap();
        assert!(found.hits.is_empty(), "{none:?}: {found:?}");
    }
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A question a tool asked is found as the assistant's words and its answer as the user's, both in
/// the one entry the chat shows them in.
#[tokio::test]
async fn a_question_and_its_answer_are_found_in_their_entry() {
    let call = common::tool_call_sse(
        "ask_user",
        &json!({"question": "Which colour?", "options": ["red", "green"]}),
    );
    let server =
        ScriptedServer::start(vec![("/v1/messages", vec![script(&call), script(HELLO)])]).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server, None).await;
    common::ask_and_answer(&app, dir.path()).await;
    let shown = app.watch_conversation().borrow().clone();
    let entry = shown
        .items
        .iter()
        .find(|i| i.kind == UiItemKind::Exchange)
        .expect("the question is shown");
    let exchange = entry.exchange.as_ref().unwrap();
    assert_eq!(
        (&exchange.asker, exchange.question.as_str()),
        (&None, "Which colour?")
    );
    let answer = exchange.answer.as_ref().unwrap();
    assert_eq!(answer.button.as_deref(), Some("green"));
    assert!(entry.at_ms.is_some());
    for (phrase, who) in [("which colour", "assistant"), ("green", "user")] {
        let found = within("search", app.search_conversations(phrase))
            .await
            .unwrap();
        assert_eq!(found.hits.len(), 1, "{phrase}: {found:?}");
        assert_eq!(found.hits[0].who, who, "{phrase}");
        assert_eq!(found.hits[0].entry_id, entry.key, "{phrase}");
    }
    assert!(within("show", app.show_entry(FIRST, &entry.key))
        .await
        .unwrap());
    within("shutdown", app.shutdown()).await.unwrap();
}

/// The first conversation a data dir has.
const FIRST: &str = "2";

/// A running app over `dir` whose feed window holds at least `window_min` entries.
async fn running(dir: &Path, server: &ScriptedServer, window_min: Option<u32>) -> Arc<App> {
    let mut cfg = test_config(dir, &server.origin());
    cfg.debug_ui_window_min = window_min;
    let app = App::new(AppConfig::new(cfg, RecordingPlatform::new()));
    app.set_ui_visible(true);
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    app
}

/// Writes `turns` turns into the first conversation, the second one about a medlar, and returns
/// the entry id a search gives for it. The app is shut down again.
async fn history(dir: &Path, server: &ScriptedServer, turns: usize) -> String {
    let app = running(dir, server, None).await;
    for n in 1..=turns {
        let text = if n == 2 {
            "the medlar".to_owned()
        } else {
            format!("turn {n}")
        };
        within("submit", app.submit_text(&text, vec![]))
            .await
            .unwrap();
    }
    let found = within("search", app.search_conversations("medlar"))
        .await
        .unwrap();
    assert_eq!(found.hits.len(), 1, "{found:?}");
    within("shutdown", app.shutdown()).await.unwrap();
    found.hits[0].entry_id.clone()
}

#[tokio::test]
async fn a_match_several_pages_back_is_paged_in() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let dir = tempfile::tempdir().unwrap();
    let medlar = history(dir.path(), &server, 60).await;
    let app = running(dir.path(), &server, Some(2)).await;
    within("open", app.open_conversation(FIRST)).await.unwrap();
    // At once: the window may not have reached the feed yet.
    assert!(within("show", app.show_entry(FIRST, &medlar))
        .await
        .unwrap());
    let shown = app.watch_conversation().borrow().clone();
    let at = shown.items.iter().position(|i| i.key == medlar);
    assert_eq!(
        shown.items[at.expect("the match is shown")].text,
        "the medlar"
    );
    // The pages around the match, not all that follows it.
    assert!(shown.has_later && !shown.has_earlier, "{shown:?}");
    // Held now, so shown again without a page.
    assert!(within("again", app.show_entry(FIRST, &medlar))
        .await
        .unwrap());

    // An id the history passes without holding, another conversation, and what is no id.
    assert!(!within("passed", app.show_entry(FIRST, "0")).await.unwrap());
    assert!(!within("other", app.show_entry("999", &medlar))
        .await
        .unwrap());
    for (conversation, entry) in [("x", "5"), (FIRST, "x"), (FIRST, "")] {
        assert!(app.show_entry(conversation, entry).await.is_err());
    }
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A hit counts the other matching messages, and each is listed, newest first, and can be shown.
#[tokio::test]
async fn the_other_matches_of_a_conversation_are_counted_listed_and_shown() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server, None).await;
    for text in ["turn 1", "the medlar", "a medlar", "one more medlar"] {
        within("submit", app.submit_text(text, vec![]))
            .await
            .unwrap();
    }
    let found = within("search", app.search_conversations("medlar"))
        .await
        .unwrap();
    assert_eq!(found.hits.len(), 1, "{found:?}");
    let hit = &found.hits[0];
    assert_eq!(hit.excerpt, "one more medlar");
    assert_eq!((hit.others, hit.uncounted), (2, false));

    let page = within(
        "matches",
        app.search_conversation("medlar", &hit.id, &hit.entry_id),
    )
    .await
    .unwrap();
    assert_eq!(page.next, None);
    let listed: Vec<_> = page
        .matches
        .iter()
        .map(|m| (m.who.as_str(), m.excerpt.as_str()))
        .collect();
    assert_eq!(listed, [("user", "a medlar"), ("user", "the medlar")]);
    assert!(
        within("show", app.show_entry(FIRST, &page.matches[1].entry_id))
            .await
            .unwrap()
    );

    for (conversation, entry) in [("x", "5"), (FIRST, "x"), (FIRST, "")] {
        assert!(app
            .search_conversation("medlar", conversation, entry)
            .await
            .is_err());
    }
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn a_switch_while_paging_ends_the_jump() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let dir = tempfile::tempdir().unwrap();
    let medlar = history(dir.path(), &server, 3).await;
    let app = running(dir.path(), &server, Some(2)).await;
    let other = within("new", app.new_conversation(None)).await.unwrap();
    within("open", app.open_conversation(FIRST)).await.unwrap();
    let (jumping, id) = (app.clone(), medlar.clone());
    let jump = tokio::spawn(async move { jumping.show_entry(FIRST, &id).await });
    // The jump runs up to its page request.
    tokio::task::yield_now().await;
    within("switch", app.open_conversation(&other))
        .await
        .unwrap();
    assert!(!within("jump", jump).await.unwrap().unwrap());
    let shown = app.watch_conversation().borrow().clone();
    assert_eq!(shown.conversation_id, other);
    assert!(shown.items.is_empty(), "{shown:?}");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// The held entries are at most 1,000: a match before them is reached all the same.
#[tokio::test]
async fn a_match_beyond_the_held_limit_is_reached() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let dir = tempfile::tempdir().unwrap();
    let medlar = history(dir.path(), &server, 3).await;
    let app = running(dir.path(), &server, None).await;
    let mut conv = app.watch_conversation();
    let mut before = 999;
    for push in 0..5 {
        let first = 1000 + push * 200;
        let entries: Vec<_> = (first..first + 200)
            .map(|i| json!({"id": i.to_string(), "role": "user", "text": "x"}))
            .collect();
        let push = json!({"conversationId": FIRST, "before": before.to_string(), "entries": entries,
            "live": {"busy": false, "slots": []}});
        app.with_agent(async |a| {
            a.debug_host_call("ui_conversation", Message::json(push.to_string()))
                .await
        })
        .await
        .unwrap()
        .unwrap();
        before = first + 199;
        let newest = before.to_string();
        within(
            "the push",
            conv.wait_for(|c| c.items.last().is_some_and(|i| i.key == newest)),
        )
        .await
        .unwrap();
    }
    assert!(within("show", app.show_entry(FIRST, &medlar))
        .await
        .unwrap());
    let shown = app.watch_conversation().borrow().clone();
    assert!(shown.items.iter().any(|i| i.key == medlar), "{shown:?}");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A jump far back leaves the newest end: later pages load, "latest" returns there, and a
/// submit goes there first.
#[tokio::test]
async fn a_detached_window_pages_back_to_the_newest_end() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let dir = tempfile::tempdir().unwrap();
    let medlar = history(dir.path(), &server, 60).await;
    let app = running(dir.path(), &server, Some(2)).await;
    within("open", app.open_conversation(FIRST)).await.unwrap();
    let shown = || app.watch_conversation().borrow().clone();
    assert!(within("show", app.show_entry(FIRST, &medlar))
        .await
        .unwrap());
    assert!(shown().has_later);
    let mut loads = 0;
    while shown().has_later {
        assert!(within("later", app.load_later()).await.unwrap());
        loads += 1;
        assert!(loads < 10, "load_later never reaches the end");
    }
    assert_eq!(shown().items.last().unwrap().text, "Hello there.");
    assert!(shown().items.iter().any(|i| i.key == medlar));
    assert!(!within("none", app.load_later()).await.unwrap());

    // Back at the start of the history, then straight to the newest end.
    within("open", app.open_conversation(FIRST)).await.unwrap();
    assert!(within("show", app.show_entry(FIRST, &medlar))
        .await
        .unwrap());
    app.show_latest();
    assert!(!shown().has_later);
    assert!(!shown().items.iter().any(|i| i.key == medlar));

    assert!(within("show", app.show_entry(FIRST, &medlar))
        .await
        .unwrap());
    within("open", app.open_conversation(FIRST)).await.unwrap();
    assert!(within("show", app.show_entry(FIRST, &medlar))
        .await
        .unwrap());
    assert!(shown().has_later);
    within("submit", app.submit_text("newest words", vec![]))
        .await
        .unwrap();
    assert!(!shown().has_later);
    let mut conv = app.watch_conversation();
    within(
        "the turn",
        conv.wait_for(|c| c.items.iter().any(|i| i.text == "newest words")),
    )
    .await
    .unwrap();
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A tap on a surface and a `/` command, made while away from the newest end, show it: what
/// they start is there.
#[tokio::test]
async fn a_tap_and_a_command_show_the_newest_end() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let dir = tempfile::tempdir().unwrap();
    let medlar = history(dir.path(), &server, 60).await;
    install(
        dir.path(),
        &[inline(
            "pinger",
            r#"import { definePiDroidExtension } from "pidroid:extension";
export default definePiDroidExtension({ name: "pinger", commands: {
  ping: { description: "Ping", handler: async () => {} },
} });
"#,
        )],
    );
    let app = running(dir.path(), &server, Some(2)).await;
    within("commands", async {
        while app.commands().is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
    within("open", app.open_conversation(FIRST)).await.unwrap();
    let shown = || app.watch_conversation().borrow().clone();

    assert!(within("show", app.show_entry(FIRST, &medlar))
        .await
        .unwrap());
    assert!(shown().has_later);
    within("command", app.run_command(FIRST, "pinger/ping", ""))
        .await
        .unwrap();
    assert!(!shown().has_later);

    within("open", app.open_conversation(FIRST)).await.unwrap();
    assert!(within("show", app.show_entry(FIRST, &medlar))
        .await
        .unwrap());
    assert!(shown().has_later);
    let action = json!({"version": "1.0", "action": {"name": "save", "surfaceId": "form",
        "sourceComponentId": "b", "timestamp": "2026-11-28T10:00:00.000Z", "context": {}}});
    within(
        "tap",
        app.submit_ui_message(UiRendererMessage {
            surface_key: "form".into(),
            conversation_id: Some(FIRST.into()),
            message_json: action.to_string(),
            render_id: None,
        }),
    )
    .await
    .unwrap();
    assert!(!shown().has_later);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// A message over the feed's cap says what it cut, and its whole text reads in pieces.
#[tokio::test]
async fn a_cut_message_reads_whole_in_pieces() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server, None).await;
    let long = format!("start {} end", "x\u{1F600}".repeat(120_000));
    within("submit", app.submit_text(&long, vec![]))
        .await
        .unwrap();
    let mut conv = app.watch_conversation();
    let shown = within("the turn", conv.wait_for(|c| c.items.len() == 2))
        .await
        .unwrap()
        .clone();
    let item = &shown.items[0];
    assert!(item.truncated_bytes > 0 && item.text.len() < long.len());
    let mut whole = String::new();
    let mut offset = 0;
    loop {
        let piece = within("piece", app.entry_text(&item.key, offset))
            .await
            .unwrap();
        whole.push_str(&piece.text);
        match piece.next {
            Some(next) => offset = next,
            None => break,
        }
    }
    assert_eq!(whole, long);
    assert!(app.entry_text("999999", 0).await.is_err());

    // The reading goes on after the message has left what is shown.
    let next = within("first", app.entry_text(&item.key, 0))
        .await
        .unwrap()
        .next
        .unwrap();
    within("new", app.new_conversation(None)).await.unwrap();
    let piece = within("after", app.entry_text(&item.key, next))
        .await
        .unwrap();
    assert!(!piece.text.is_empty());
    within("shutdown", app.shutdown()).await.unwrap();
}
