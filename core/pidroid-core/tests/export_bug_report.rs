//! The bug-report export end to end over the real runtime and stores: a thread whose provider
//! has a key and whose MCP server has a token, exported; neither value appears anywhere in the
//! zip (its bytes, or any file's text), and the thread's rows are there.

use crate::common;

use common::{script, test_config, within, TEST_KEY};

use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use pidroid_core::app::{App, AppConfig, AppStatus};
use pidroid_core::ui::api::types::{UiConversationMeta, UiMcpServerInput};
use pidroid_core::ui::api::UiError;
use pidroid_core::ui::debug_info::{HostInfo, GIT_COMMIT};
use pidroid_core::ui::export_md::EXPORT_STAGING_DIR;
use pidroid_core::waker::RecordingPlatform;
use test_support::ScriptedServer;
use tokio::sync::watch;

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
const AT: &str = "2026-12-11 09:30";
const MCP_TOKEN: &str = "mcp-token-0123456789-SECRET";

fn host() -> HostInfo {
    HostInfo {
        version_name: "9.9.9".into(),
        version_code: 99,
        platform: "Android 16 test".into(),
    }
}

async fn running(dir: &Path, cache: &Path, server: &ScriptedServer) -> Arc<App> {
    let mut cfg = AppConfig::new(test_config(dir, &server.origin()), RecordingPlatform::new());
    cfg.export_staging = Some(cache.join(EXPORT_STAGING_DIR));
    let app = App::new(cfg);
    app.set_ui_visible(true);
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    app
}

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

/// A conversation with one answered turn whose text holds `text`; its id.
async fn turn(app: &App, text: &str, title: &str) -> String {
    let mut list = app.watch_conversations();
    let id = within("new", app.new_conversation(None)).await.unwrap();
    within("submit", app.submit_text(text, vec![]))
        .await
        .unwrap();
    until_listed(&mut list, |l| {
        l.iter()
            .any(|r| r.id == id && r.title.starts_with(&title[..10]))
    })
    .await;
    id
}

#[tokio::test]
async fn no_saved_secret_is_in_the_zip() {
    let server = ScriptedServer::start(vec![(
        "/v1/messages",
        (0..6).map(|_| script(HELLO)).collect(),
    )])
    .await;
    let dir = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let app = running(dir.path(), cache.path(), &server).await;
    // An MCP server with a token (sealed with the provider's test key).
    let mut mcp = UiMcpServerInput {
        original_name: None,
        name: "docs".into(),
        url: "https://mcp.example.com/v1/mcp".into(),
        description: String::new(),
        on: true,
        local_network: false,
        auth_kind: "token".into(),
        auth_header: None,
        client_id: None,
        token: Some(MCP_TOKEN.into()),
        clear_token: false,
    };
    app.save_mcp_server(mcp.clone()).await.unwrap();
    mcp.token = None;
    // The user pastes both secrets into the thread; another thread must stay out.
    let text = format!("my provider key is {TEST_KEY} and my token {MCP_TOKEN}");
    let id = turn(&app, &text, &text).await;
    let other = turn(&app, "Another thread entirely", "Another thread entirely").await;
    assert_ne!(id, other);

    let file = within("export", app.export_bug_report(&id, AT, host()))
        .await
        .unwrap();
    assert!(
        file.name.ends_with(" 2026-12-11 bug report.zip"),
        "{}",
        file.name
    );
    assert_eq!(
        Path::new(&file.path),
        cache.path().join(EXPORT_STAGING_DIR).join(&file.name)
    );
    let raw = std::fs::read(&file.path).unwrap();
    assert_eq!(file.bytes, raw.len() as i64);

    let mut z = zip::ZipArchive::new(std::io::Cursor::new(&raw)).unwrap();
    let mut all = String::new();
    let mut names = vec![];
    for i in 0..z.len() {
        let mut f = z.by_index(i).unwrap();
        names.push(f.name().unwrap().to_string());
        for secret in [TEST_KEY, MCP_TOKEN] {
            assert!(
                !f.name().unwrap().contains(secret),
                "an entry name holds a secret"
            );
        }
        f.read_to_string(&mut all).unwrap();
    }
    for secret in [TEST_KEY, MCP_TOKEN] {
        assert!(!all.contains(secret), "a secret is in the zip's text");
        assert!(!raw.windows(secret.len()).any(|w| w == secret.as_bytes()));
    }
    assert!(
        !all.contains("Another thread entirely"),
        "another thread is in the zip"
    );
    assert!(
        names.contains(&"harness/entries.jsonl".to_string()),
        "{names:?}"
    );
    assert!(
        all.contains("Hello there."),
        "the model's answer is not in the zip"
    );
    assert!(all.contains("my provider key is [redacted] and my token [redacted]"));
    let manifest = {
        let mut s = String::new();
        z.by_name("manifest.json")
            .unwrap()
            .read_to_string(&mut s)
            .unwrap();
        serde_json::from_str::<serde_json::Value>(&s).unwrap()
    };
    assert_eq!(manifest["threadId"], id.as_str());
    assert_eq!(manifest["build"]["gitCommit"], GIT_COMMIT);
    assert_eq!(manifest["build"]["appVersionName"], "9.9.9");
    assert!(manifest["redacted"]
        .as_array()
        .is_some_and(|r| !r.is_empty()));

    // A title cut inside the token: nothing of it in the file name, the subject or the manifest,
    // which says that the title was redacted.
    let text = format!("{} {MCP_TOKEN} and more after it to be cut", "a".repeat(40));
    let cut = turn(&app, &text, &text).await;
    let file = within("export", app.export_bug_report(&cut, AT, host()))
        .await
        .unwrap();
    let piece = &MCP_TOKEN[..8];
    for shared in [&file.name, &file.subject] {
        assert!(!shared.contains(piece), "{shared}");
    }
    let mut z = zip::ZipArchive::new(File::open(&file.path).unwrap()).unwrap();
    let mut s = String::new();
    z.by_name("manifest.json")
        .unwrap()
        .read_to_string(&mut s)
        .unwrap();
    let manifest = serde_json::from_str::<serde_json::Value>(&s).unwrap();
    assert!(!s.contains(piece), "{s}");
    assert!(
        manifest["title"].as_str().unwrap().ends_with("[redacted]…"),
        "{}",
        manifest["title"]
    );
    assert!(manifest["redacted"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["file"] == "manifest.json"));
    within("shutdown", app.shutdown()).await.unwrap();
}

#[tokio::test]
async fn refuses_an_unknown_conversation_and_a_missing_runtime() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let dir = tempfile::tempdir().unwrap();
    let cache = tempfile::tempdir().unwrap();
    let app = running(dir.path(), cache.path(), &server).await;
    let e = UiError::from(app.export_bug_report("999", AT, host()).await.unwrap_err());
    assert_eq!(e.code, "invalid", "{e:?}");
    let e = UiError::from(app.export_bug_report("1", "bad", host()).await.unwrap_err());
    assert_eq!(e.code, "invalid", "{e:?}");
    within("shutdown", app.shutdown()).await.unwrap();
}
