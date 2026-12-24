//! Prompt templates (plan 2f Task 2): the list the composer's sheet shows, capped and cleaned
//! by Rust, and a turn submitted from a template, over the real runtime and a temporary VFS.

use crate::common;

use common::{script, test_config, within};

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use pidroid_core::agent::{AgentError, SubmitOutcome};
use pidroid_core::app::{App, AppConfig, AppError, AppStatus};
use pidroid_core::templates::{
    cap_templates, is_template_name, MAX_ARGUMENT_HINT_CHARS, MAX_TEMPLATES,
    MAX_TEMPLATE_DESCRIPTION_CHARS,
};
use pidroid_core::ui::api::types::{UiConversation, UiItemKind};
use pidroid_core::ui::api::UiError;
use pidroid_core::waker::RecordingPlatform;
use serde_json::{json, Value};
use test_support::ScriptedServer;
use tokio::sync::watch;

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");

/// A mock provider answering every request with the hello fixture.
async fn provider() -> ScriptedServer {
    ScriptedServer::start(vec![(
        "/v1/messages",
        (0..6).map(|_| script(HELLO)).collect(),
    )])
    .await
}

/// A running app over `dir` with the test key, its model requests going to `server`.
async fn running(dir: &Path, server: &ScriptedServer) -> Arc<App> {
    let app = App::new(AppConfig::new(
        test_config(dir, &server.origin()),
        RecordingPlatform::new(),
    ));
    app.set_ui_visible(true);
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    app
}

/// Writes `/files/prompts/<name>` holding `text`.
fn prompt(dir: &Path, name: &str, text: &str) {
    let p = dir.join("vfs/files/prompts");
    std::fs::create_dir_all(&p).unwrap();
    std::fs::write(p.join(name), text).unwrap();
}

/// The text of request `i`'s last user message (its text blocks joined).
fn last_user_text(server: &ScriptedServer, i: usize) -> String {
    let body: Value = serde_json::from_slice(&server.requests()[i].body).unwrap();
    let last = body["messages"]
        .as_array()
        .unwrap()
        .iter()
        .rev()
        .find(|m| m["role"] == "user")
        .unwrap_or_else(|| panic!("request {i} has no user message: {body}"))
        .clone();
    match &last["content"] {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter_map(|b| b["text"].as_str())
            .collect::<Vec<_>>()
            .join(""),
        other => panic!("content {other}"),
    }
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

/// The UI error of a refused submission, with nothing sent to the model.
async fn refused(app: &App, server: &ScriptedServer, text: &str, template: &str) -> UiError {
    let before = server.requests().len();
    let e = within(
        "submit",
        app.submit_composer("2", text, vec![], None, Some(template.into())),
    )
    .await
    .unwrap_err();
    assert_eq!(server.requests().len(), before);
    UiError::from(e)
}

/// Review Focus 3: names, descriptions and hints are untrusted display text that Rust cuts and
/// cleans, and the list is capped and sorted whatever the runtime sends.
#[tokio::test]
async fn template_list_capped_and_cleaned() {
    let server = provider().await;
    let dir = tempfile::tempdir().unwrap();
    let long = "d".repeat(2000);
    prompt(
        dir.path(),
        "a.md",
        &format!("---\ndescription: x\u{202e}{long}\n---\nBody A\n"),
    );
    prompt(
        dir.path(),
        "b.md",
        &format!("---\nargument-hint: {}\n---\nBody B\n", "h".repeat(300)),
    );
    prompt(dir.path(), "a b.md", "skipped");
    let app = running(dir.path(), &server).await;
    let list = within("list", app.prompt_templates()).await.unwrap();
    assert_eq!(
        list.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(),
        ["a", "b"]
    );
    let a = &list[0];
    assert_eq!(
        a.description.chars().count(),
        MAX_TEMPLATE_DESCRIPTION_CHARS
    );
    assert!(
        a.description.starts_with("x\u{FFFD}d"),
        "{:?}",
        &a.description[..8]
    );
    assert!(!a.description.contains('\u{202e}'));
    assert_eq!(a.argument_hint, None);
    let b = &list[1];
    assert_eq!(b.description, "Body B");
    assert_eq!(
        b.argument_hint.as_deref().map(|h| h.chars().count()),
        Some(MAX_ARGUMENT_HINT_CHARS)
    );
    within("shutdown", app.shutdown()).await.unwrap();

    // By hand: bad and repeated names dropped, newlines and controls cleaned, sorted.
    let v = json!({
        "templates": [
            {"name": "z", "description": "line\nbreak\u{7}", "argumentHint": "<x>"},
            {"name": "a b", "description": "space"},
            {"name": "..", "description": "dots"},
            {"name": "x".repeat(65), "description": "long"},
            {"name": "m", "description": "first"},
            {"name": "m", "description": "again"},
            {"name": 7, "description": "not a name"},
        ],
        "diagnostics": [{"message": "m", "path": "/files/prompts/q.md"}],
    });
    let got = cap_templates(&v).unwrap();
    assert_eq!(
        got.iter()
            .map(|t| (
                t.name.as_str(),
                t.description.as_str(),
                t.argument_hint.as_deref()
            ))
            .collect::<Vec<_>>(),
        [
            ("m", "first", None),
            ("z", "line break\u{FFFD}", Some("<x>"))
        ]
    );
    // 201 good names: the first 200 by name.
    let many: Vec<Value> = (0..201)
        .rev()
        .map(|i| json!({"name": format!("t{i:03}"), "description": ""}))
        .collect();
    let got = cap_templates(&json!({"templates": many, "diagnostics": []})).unwrap();
    assert_eq!(got.len(), MAX_TEMPLATES);
    assert_eq!(got[0].name, "t000");
    assert_eq!(got[199].name, "t199");
    // Not the runtime's shape.
    assert!(cap_templates(&json!({"templates": "no"})).is_err());
    assert!(cap_templates(&json!([])).is_err());
    assert!(is_template_name("A.b-c_1"));
    assert!(!is_template_name("a/b"));
}

#[tokio::test]
async fn submit_with_template_expands_and_labels() {
    let server = provider().await;
    let dir = tempfile::tempdir().unwrap();
    prompt(dir.path(), "t.md", "Do $1 then $2");
    let app = running(dir.path(), &server).await;
    let out = within(
        "submit",
        app.submit_composer("2", "\"x y\" z", vec![], None, Some("t".into())),
    )
    .await
    .unwrap();
    assert_eq!(out, SubmitOutcome::Answered);
    assert_eq!(last_user_text(&server, 0), "Do x y then z");
    let mut conv = app.watch_conversation();
    let c = until("the turn", &mut conv, |c: &UiConversation| {
        c.items.len() >= 2
    })
    .await;
    let item = &c.items[0];
    assert_eq!(item.kind, UiItemKind::User);
    assert_eq!(item.text, "Do x y then z");
    assert_eq!(item.template.as_deref(), Some("t"));
    assert_eq!(item.skill, None);
    // A plain turn has no template.
    within("submit", app.submit_text("plain", vec![]))
        .await
        .unwrap();
    let c = until("the second turn", &mut conv, |c: &UiConversation| {
        c.items.len() >= 4
    })
    .await;
    assert_eq!(c.items[2].text, "plain");
    assert_eq!(c.items[2].template, None);
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Review Focus 4: a skill and a template together keep both; the skill block comes first and
/// the expansion takes the place of its arguments.
#[tokio::test]
async fn template_and_skill_together() {
    let server = provider().await;
    let dir = tempfile::tempdir().unwrap();
    let skill = dir.path().join("vfs/files/skills/notes");
    std::fs::create_dir_all(&skill).unwrap();
    std::fs::write(
        skill.join("SKILL.md"),
        "---\nname: notes\ndescription: Notes skill.\n---\n\nNOTES-BODY\n",
    )
    .unwrap();
    prompt(dir.path(), "t.md", "Do $1 then $2");
    let app = running(dir.path(), &server).await;
    let mut skills = app.watch_skills();
    until("notes listed", &mut skills, |l| {
        l.iter().any(|s| s.name == "notes")
    })
    .await;
    app.debug_approve_skill("user/notes").await.unwrap();
    until("notes on", &mut skills, |l| {
        l.iter().any(|s| s.name == "notes" && s.state == "on")
    })
    .await;
    within(
        "submit",
        app.submit_composer("2", "a b", vec![], Some("notes".into()), Some("t".into())),
    )
    .await
    .unwrap();
    assert_eq!(
        last_user_text(&server, 0),
        "<skill name=\"notes\" location=\"/files/skills/notes/SKILL.md\">\nReferences are relative to /files/skills/notes.\n\nNOTES-BODY\n</skill>\n\nDo a then b"
    );
    let mut conv = app.watch_conversation();
    let c = until("the turn", &mut conv, |c: &UiConversation| {
        c.items.len() >= 2
    })
    .await;
    let item = &c.items[0];
    assert_eq!(item.text, "Do a then b");
    assert_eq!(item.skill.as_deref(), Some("notes"));
    assert_eq!(item.template.as_deref(), Some("t"));
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Review Focus 4: a template that is gone refuses the turn (nothing is admitted), and a name
/// that is no template name is refused by Rust before any runtime call.
#[tokio::test]
async fn missing_template_refuses_turn() {
    let server = provider().await;
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path(), &server).await;
    let e = refused(&app, &server, "go", "gone").await;
    assert_eq!(e.code, "invalid");
    assert_eq!(e.message, "NotFound: no prompt named gone");
    let e = refused(&app, &server, "go", "a/b").await;
    assert_eq!(e.code, "invalid");
    assert_eq!(e.message, "NotFound: no prompt named a/b");
    // From Rust, before any runtime call: Rust checks the template name before the skill, and
    // the skill before calling the runtime, so with a skill that is not on the bad name is what
    // is refused, while a well-formed name gets as far as the skill check.
    let bad = within(
        "submit",
        app.submit_composer("2", "go", vec![], Some("nope".into()), Some("a/b".into())),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(bad, AppError::Agent(AgentError::Templates(_))),
        "{bad:?}"
    );
    let fine = within(
        "submit",
        app.submit_composer("2", "go", vec![], Some("nope".into()), Some("fine".into())),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(fine, AppError::Agent(AgentError::Skills(_))),
        "{fine:?}"
    );
    assert!(server.requests().is_empty());
    let c = app.watch_conversation().borrow().clone();
    assert!(c.items.is_empty(), "{:?}", c.items);
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn oversize_expansion_refused() {
    let server = provider().await;
    let dir = tempfile::tempdir().unwrap();
    prompt(dir.path(), "t.md", "$@ $@ $@ $@ $@");
    let app = running(dir.path(), &server).await;
    let typed = "x".repeat(60 * 1024);
    let e = refused(&app, &server, &typed, "t").await;
    assert_eq!(e.code, "limit");
    let n = 5 * 60 * 1024 + 4;
    assert_eq!(
        e.message,
        format!("LimitExceeded: the prompt expands to {n} bytes; at most 262144")
    );
    assert!(server.requests().is_empty());
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Plan 2f Decision 4: the list is the runtime's, so it is not running until the runtime is.
#[tokio::test]
async fn templates_not_running() {
    let dir = tempfile::tempdir().unwrap();
    let app = App::new(AppConfig::new(
        test_config(dir.path(), "http://127.0.0.1:9"),
        RecordingPlatform::new(),
    ));
    assert!(matches!(
        app.prompt_templates().await,
        Err(AppError::NotRunning(_))
    ));
}
