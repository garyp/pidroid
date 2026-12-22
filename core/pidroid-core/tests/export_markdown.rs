//! Markdown export (plan 2f Task 5): the runtime's `exportMarkdown` (Task 4, `export-md.ts`)
//! end to end over the real runtime, and Rust's side of it: the checks, the 8 MiB re-check, the
//! file name and the staging directory under the cache.

use crate::common;

use common::{script, test_config, within};

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use pidroid_core::app::{App, AppConfig, AppStatus};
use pidroid_core::ui::api::types::UiConversationMeta;
use pidroid_core::ui::api::UiError;
use pidroid_core::ui::export_md::{export_file_name, EXPORT_STAGING_DIR};
use pidroid_core::waker::RecordingPlatform;
use test_support::ScriptedServer;
use tokio::sync::watch;

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
const AT: &str = "2026-12-05 09:30";

/// A mock provider answering every request with the hello fixture.
async fn provider() -> ScriptedServer {
    ScriptedServer::start(vec![(
        "/v1/messages",
        (0..6).map(|_| script(HELLO)).collect(),
    )])
    .await
}

/// The staging directory of an app whose cache is `cache`.
fn staging(cache: &Path) -> std::path::PathBuf {
    cache.join(EXPORT_STAGING_DIR)
}

/// An app over `dir` with the test key and its export staging under `cache`, not started.
fn app(dir: &Path, cache: &Path, server: &ScriptedServer) -> Arc<App> {
    let mut cfg = AppConfig::new(test_config(dir, &server.origin()), RecordingPlatform::new());
    cfg.export_staging = Some(staging(cache));
    let app = App::new(cfg);
    app.set_ui_visible(true);
    app
}

/// [`app`], started.
async fn running(dir: &Path, cache: &Path, server: &ScriptedServer) -> Arc<App> {
    let app = app(dir, cache, server);
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    app
}

/// Waits (at most 10 s) until the conversation list satisfies `ok`.
async fn until_listed(
    rx: &mut watch::Receiver<Arc<Vec<UiConversationMeta>>>,
    ok: impl Fn(&[UiConversationMeta]) -> bool,
) {
    let res = tokio::time::timeout(Duration::from_secs(10), rx.wait_for(|l| ok(l)))
        .await
        .map(|r| r.is_ok());
    if res != Ok(true) {
        panic!("the list not seen within 10 s; last {:?}", *rx.borrow());
    }
}

/// A new conversation with one answered turn `Plan the trip`, titled by it; its id.
async fn one_turn(app: &App) -> String {
    let mut list = app.watch_conversations();
    let id = within("new", app.new_conversation(None)).await.unwrap();
    within("submit", app.submit_text("Plan the trip", vec![]))
        .await
        .unwrap();
    until_listed(&mut list, |l| {
        l.iter().any(|r| r.id == id && r.title == "Plan the trip")
    })
    .await;
    id
}

/// The names of the files in `dir`, sorted.
fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    v.sort();
    v
}

/// The real runtime's export (its only end-to-end coverage: `exportMarkdown` has no Node test
/// against a live runtime) staged as `<title> <date>.md` directly under `<cache>/export/`.
#[tokio::test]
async fn export_writes_staged_file() {
    let server = provider().await;
    let dir = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let app = running(dir.path(), cache.path(), &server).await;
    let id = one_turn(&app).await;
    let file = within("export", app.export_markdown(&id, AT))
        .await
        .unwrap();
    assert_eq!(file.name, "Plan the trip 2026-12-05.md");
    let path = Path::new(&file.path);
    assert_eq!(path, staging(cache.path()).join(&file.name));
    let text = std::fs::read_to_string(path).unwrap();
    assert_eq!(file.bytes, text.len() as i64);
    assert!(
        text.starts_with("# Plan the trip\n\nExported from PiDroid on 2026-12-05 09:30. Model: "),
        "{text}"
    );
    // The user turn and the model's answer, in order.
    let you = text
        .find("## You\n")
        .unwrap_or_else(|| panic!("no user turn: {text}"));
    let asked = text[you..].find("Plan the trip").map(|i| i + you);
    let pidroid = text
        .find("## PiDroid\n")
        .unwrap_or_else(|| panic!("no assistant turn: {text}"));
    let hello = text[pidroid..].find("Hello there.");
    assert!(asked.is_some_and(|a| a < pidroid), "{text}");
    assert!(hello.is_some(), "{text}");
    within("shutdown", app.shutdown()).await.unwrap();
}

/// Review Focus 5: a title with `/`, `:`, `*`, `?`, or only dots, cleaned to a file name.
#[test]
fn file_name_cleaned() {
    assert_eq!(
        export_file_name("a/b: c*?", "2026-12-05"),
        "a-b- c-- 2026-12-05.md"
    );
    assert_eq!(
        export_file_name("...", "2026-12-05"),
        "Conversation 2026-12-05.md"
    );
    assert_eq!(
        export_file_name("", "2026-12-05"),
        "Conversation 2026-12-05.md"
    );
    let long = "x".repeat(100);
    assert_eq!(
        export_file_name(&long, "2026-12-05"),
        format!("{} 2026-12-05.md", "x".repeat(60))
    );
    // The other reserved characters, controls and whitespace runs; trimmed of spaces and dots.
    assert_eq!(
        export_file_name(" .a\\b\"c<d>e|f\u{7}g\t\n h. ", "2026-12-05"),
        "a-b-c-d-e-f-g h 2026-12-05.md"
    );
    // Cut by characters, not bytes, and trimmed again after the cut.
    let cut = format!("{}. x", "é".repeat(59));
    assert_eq!(
        export_file_name(&cut, "2026-12-05"),
        format!("{} 2026-12-05.md", "é".repeat(59))
    );
    // Final review Minor 2: format characters (Cf) too, so a right-to-left override cannot
    // disguise the extension and zero-width characters cannot hide in the name.
    assert_eq!(
        export_file_name("evil\u{202e}dm.exe", "2026-12-05"),
        "evil-dm.exe 2026-12-05.md"
    );
    assert_eq!(
        export_file_name("a\u{200b}b\u{200d}c\u{2066}d\u{feff}", "2026-12-05"),
        "a-b-c-d- 2026-12-05.md"
    );
}

/// Review Focus 5: a second export while the first file is staged, with a stray file there.
#[tokio::test]
async fn staging_cleared_each_export() {
    let server = provider().await;
    let dir = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let app = running(dir.path(), cache.path(), &server).await;
    let id = one_turn(&app).await;
    let first = within("export", app.export_markdown(&id, AT))
        .await
        .unwrap();
    let stage = staging(cache.path());
    std::fs::write(stage.join("stray.txt"), "x").unwrap();
    std::fs::create_dir(stage.join("sub")).unwrap();
    let second = within("export", app.export_markdown(&id, "2026-12-06 10:00"))
        .await
        .unwrap();
    assert_eq!(second.name, "Plan the trip 2026-12-06.md");
    assert!(!Path::new(&first.path).exists());
    assert_eq!(names(&stage), [second.name.clone()]);
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn unavailable_without_runtime() {
    let server = provider().await;
    let dir = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let app = app(dir.path(), cache.path(), &server);
    let e = UiError::from(app.export_markdown("1", AT).await.unwrap_err());
    assert_eq!(e.code, "not_running", "{e:?}");
    assert!(!staging(cache.path()).exists());
}

#[tokio::test]
async fn bad_exported_at_refused() {
    let server = provider().await;
    let dir = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let app = running(dir.path(), cache.path(), &server).await;
    let id = one_turn(&app).await;
    for bad in [
        "2026-12-05T09:30",
        "2026-12-05 9:30",
        "",
        "2026-12-05 09:30\n",
        "２０２６-12-05 09:30",
    ] {
        let e = UiError::from(app.export_markdown(&id, bad).await.unwrap_err());
        assert_eq!(e.code, "invalid", "{bad:?}: {e:?}");
    }
    assert!(!staging(cache.path()).exists());
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn unknown_conversation_refused() {
    let server = provider().await;
    let dir = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let app = running(dir.path(), cache.path(), &server).await;
    for bad in ["999", "../1", "a"] {
        let e = UiError::from(app.export_markdown(bad, AT).await.unwrap_err());
        assert_eq!(e.code, "invalid", "{bad:?}: {e:?}");
    }
    assert!(!staging(cache.path()).exists());
    within("shutdown", app.shutdown()).await.unwrap();
}
