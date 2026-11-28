//! Tool views (plan 1d Task 13): the built-ins' views, embedded from `runtime-js/dist/tool-views.json`
//! and checked here, and the `{ext, ver}` stamp on every built-in tool row, the results the
//! Harness writes itself (a call the gate blocked) included.

mod common;

use std::future::Future;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use common::test_config;
use pidroid_core::a2ui::{validate_components, TOOL_VIEW_ICONS};
use pidroid_core::agent::SubmitOutcome;
use pidroid_core::app::{App, AppConfig, AppStatus};
use pidroid_core::broker::capability::{Capability, FsOp, Mode, Mount};
use pidroid_core::broker::{GrantScope, GrantSpec, Target};
use pidroid_core::surfaces::MAX_SURFACE_BYTES;
use pidroid_core::ui::api::types::{UiConversation, UiItem, UiItemKind};
use pidroid_core::waker::RecordingPlatform;
use test_support::{ScriptedServer, Step};
use tokio::sync::watch;

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
const TOOL_WRITE: &str = include_str!("fixtures/anthropic_tool_write.sse");

/// The placeholders of a summary pattern (`{…}`); `Err` for an unclosed one.
fn placeholders(summary: &str) -> Result<Vec<&str>, String> {
    let mut out = Vec::new();
    let mut rest = summary;
    while let Some(i) = rest.find('{') {
        let Some(j) = rest[i..].find('}') else {
            return Err(format!("unclosed placeholder in {summary:?}"));
        };
        out.push(&rest[i + 1..i + j]);
        rest = &rest[i + j + 1..];
    }
    Ok(out)
}

#[test]
fn embedded_views_valid() {
    let app_views = pidroid_core::a2ui::tool_views();
    assert!(
        app_views
            .iter()
            .any(|v| (v.ext.as_str(), v.ver.as_str(), v.tool.as_str())
                == ("fs-tools", "1.0.0", "write")),
        "{app_views:?}"
    );
    for v in app_views.iter() {
        let what = format!("{}@{} {}", v.ext, v.ver, v.tool);
        assert!(!v.display_name.is_empty(), "{what}");
        assert!(
            TOOL_VIEW_ICONS.contains(&v.icon.as_str()),
            "{what}: icon {:?}",
            v.icon
        );
        for p in placeholders(&v.summary).unwrap() {
            let key = p
                .strip_prefix("args.")
                .or_else(|| p.strip_prefix("details."));
            assert!(
                key.is_some_and(|k| !k.is_empty()),
                "{what}: placeholder {p:?}"
            );
        }
        if let Some(c) = &v.components_json {
            assert!(c.len() <= MAX_SURFACE_BYTES, "{what}: {} bytes", c.len());
            let components = serde_json::from_str(c).unwrap();
            validate_components(&components).unwrap_or_else(|e| panic!("{what}: {e}"));
        }
    }
    let fetch = app_views.iter().find(|v| v.tool == "web_fetch").unwrap();
    assert!(fetch.components_json.is_some(), "{fetch:?}");
}

fn script(fixture: &str) -> Vec<Step> {
    let mut steps: Vec<Step> = fixture
        .split_inclusive("\n\n")
        .map(|ev| Step::Chunk(ev.as_bytes().to_vec()))
        .collect();
    steps.push(Step::End);
    steps
}

async fn within<T>(what: &str, f: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(60), f)
        .await
        .unwrap_or_else(|_| panic!("{what} did not finish within 60 s"))
}

/// A running app over `dir` whose first model request writes `/files/notes.md` and whose
/// later ones answer, with `/files` writes granted as `mode`; returns the finished `write` row.
async fn write_row(dir: &Path, mode: Mode) -> UiItem {
    let server = ScriptedServer::start(vec![(
        "/v1/messages",
        vec![script(TOOL_WRITE), script(HELLO)],
    )])
    .await;
    let app = App::new(AppConfig::new(
        test_config(dir, &server.origin()),
        RecordingPlatform::new(),
    ));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    app.grant(GrantSpec {
        capability: Capability::Fs {
            mount: Mount::Files,
            op: FsOp::Write,
        },
        target: Target::Any,
        mode,
        scope: GrantScope::Always,
    })
    .await
    .unwrap();
    let outcome = within("submit", app.submit_text("write it", vec![]))
        .await
        .unwrap();
    assert_eq!(outcome, SubmitOutcome::Answered);
    let mut conv: watch::Receiver<Arc<UiConversation>> = app.watch_conversation();
    let c = within(
        "the write row",
        conv.wait_for(|c| {
            c.items
                .iter()
                .any(|i| i.kind == UiItemKind::Tool && i.tool.as_ref().is_some_and(|t| t.done))
        }),
    )
    .await
    .unwrap()
    .clone();
    within("shutdown", app.shutdown()).await.unwrap();
    c.items
        .iter()
        .find(|i| i.kind == UiItemKind::Tool)
        .unwrap()
        .clone()
}

#[tokio::test]
async fn write_row_carries_stamp() {
    let dir = tempfile::tempdir().unwrap();
    let row = write_row(dir.path(), Mode::Allow).await;
    let t = row.tool.as_ref().unwrap();
    assert!(!t.is_error, "{row:?}");
    assert_eq!(
        (t.ext.as_deref(), t.ver.as_deref()),
        (Some("fs-tools"), Some("1.0.0")),
        "{row:?}"
    );
}

#[tokio::test]
async fn blocked_row_carries_stamp() {
    let dir = tempfile::tempdir().unwrap();
    let row = write_row(dir.path(), Mode::Deny).await;
    let t = row.tool.as_ref().unwrap();
    assert!(
        t.is_error && row.text.contains("CapabilityDenied"),
        "{row:?}"
    );
    assert_eq!(
        (t.ext.as_deref(), t.ver.as_deref()),
        (Some("fs-tools"), Some("1.0.0")),
        "{row:?}"
    );
}
