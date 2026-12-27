//! The Chats list's search of message text (`App::search_conversations`).

use crate::common;

use common::{script, within};

use common::test_config;
use pidroid_core::app::{App, AppConfig, AppStatus};
use pidroid_core::waker::RecordingPlatform;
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
    within("submit", app.submit_text("plant\u{202e} the medlar", vec![]))
        .await
        .unwrap();

    let found = within("reply", app.search_conversations("THERE hello"))
        .await
        .unwrap();
    assert!(!found.partial);
    assert_eq!(found.hits.len(), 1, "{found:?}");
    assert_eq!(found.hits[0].who.as_deref(), Some("assistant"));
    assert_eq!(found.hits[0].excerpt.as_deref(), Some("Hello there."));

    // The title is the first message, so this one matches by its title and has no excerpt.
    let titled = within("title", app.search_conversations("medlar"))
        .await
        .unwrap();
    assert_eq!(titled.hits.len(), 1, "{titled:?}");
    assert_eq!(titled.hits[0].excerpt, None);

    for none in ["", "   ", "absent", &"x".repeat(201)] {
        let found = within("none", app.search_conversations(none)).await.unwrap();
        assert!(found.hits.is_empty(), "{none:?}: {found:?}");
    }
    within("shutdown", app.shutdown()).await.unwrap();
}
