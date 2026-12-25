//! Tool views: the built-ins' views, derived from the running build (`Derived::tool_views`)
//! and checked here, and the `{ext, ver}` stamp on every built-in tool row, the results the
//! Harness writes itself (a call the gate blocked) included.

use crate::common;

use common::{script, within};

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use common::test_config;
use pidroid_core::a2ui::check_tool_view;
use pidroid_core::agent::SubmitOutcome;
use pidroid_core::app::{App, AppConfig, AppStatus};
use pidroid_core::broker::capability::Mode;
use pidroid_core::broker::path::{self, Match, Verb};
use pidroid_core::broker::GrantKind;
use pidroid_core::broker::{GrantScope, GrantSpec};
use pidroid_core::surfaces::MAX_SURFACE_BYTES;
use pidroid_core::ui::api::types::{UiConversation, UiItem, UiItemKind};
use pidroid_core::waker::RecordingPlatform;
use serde_json::{json, Value};
use test_support::ScriptedServer;
use tokio::sync::watch;

const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");
const TOOL_WRITE: &str = include_str!("fixtures/anthropic_tool_write.sse");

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
    let all: BTreeMap<String, BTreeMap<String, Value>> =
        serde_json::from_value(pidroid_core::jsbuild::derived::current().tool_views.clone())
            .unwrap();
    for (key, views) in &all {
        for (tool, view) in views {
            check_tool_view(view).unwrap_or_else(|e| panic!("{key} {tool}: {e}"));
        }
    }
    let fetch = app_views.iter().find(|v| v.tool == "web_fetch").unwrap();
    assert!(fetch.components_json.is_some(), "{fetch:?}");
}

/// Plan 2c Task 8: codemode's view lists the script's calls (`details.calls`, a `List` over a
/// template `ChildList`, A2UI basic catalog v1) under `Run script` with the call count.
#[test]
fn builtin_codemode_view_valid() {
    let all: BTreeMap<String, BTreeMap<String, Value>> =
        serde_json::from_value(pidroid_core::jsbuild::derived::current().tool_views.clone())
            .unwrap();
    let view = &all["codemode@1.0.0"]["codemode"];
    check_tool_view(view).unwrap();
    assert_eq!(
        *view,
        json!({ "displayName": "Run script", "icon": "code", "summary": "{details.callSummary}",
          "components": [
            { "id": "root", "component": "List", "children": { "componentId": "call", "path": "/details/calls" } },
            { "id": "call", "component": "Column", "children": ["head", "args"] },
            { "id": "head", "component": "Row", "children": ["name", "status"] },
            { "id": "name", "component": "Text", "text": { "@path": "name" } },
            { "id": "status", "component": "Text", "text": { "@path": "status" } },
            { "id": "args", "component": "Text", "text": { "@path": "args" } } ] })
    );
    let views = pidroid_core::a2ui::tool_views();
    let v = views.iter().find(|v| v.tool == "codemode").unwrap();
    assert_eq!((v.ext.as_str(), v.ver.as_str()), ("codemode", "1.0.0"));
    assert!(v.builtin && v.components_json.is_some(), "{v:?}");
}

/// Phase 6b Task 6 (preflight H6): the calendar built-in's four views use the generic `event`
/// icon, which the closed icon list accepts.
#[test]
fn builtin_calendar_views_valid() {
    let all: BTreeMap<String, BTreeMap<String, Value>> =
        serde_json::from_value(pidroid_core::jsbuild::derived::current().tool_views.clone())
            .unwrap();
    let views = &all["calendar@1.0.0"];
    assert_eq!(
        views.keys().map(String::as_str).collect::<Vec<_>>(),
        [
            "calendar_event",
            "calendar_events",
            "calendar_list",
            "calendar_search"
        ]
    );
    for (tool, view) in views {
        check_tool_view(view).unwrap_or_else(|e| panic!("{tool}: {e}"));
        assert_eq!(view["icon"], "event", "{tool}");
    }
    assert_eq!(
        views["calendar_events"]["summary"],
        "{args.from} – {args.to}"
    );
    assert!(pidroid_core::a2ui::TOOL_VIEW_ICONS.contains(&"event"));
}

#[test]
fn tool_view_checks_name_the_field() {
    let ok = json!({"displayName": "Greet", "icon": "tool", "summary": "{args.name} {details.n}"});
    check_tool_view(&ok).unwrap();
    let cases = [
        (
            json!({"displayName": "", "icon": "tool", "summary": ""}),
            "displayName",
        ),
        (
            json!({"displayName": "x".repeat(65), "icon": "tool", "summary": ""}),
            "displayName",
        ),
        (
            json!({"displayName": "G", "icon": "rocket", "summary": ""}),
            "icon",
        ),
        (
            json!({"displayName": "G", "icon": "tool", "summary": "{name}"}),
            "summary",
        ),
        (
            json!({"displayName": "G", "icon": "tool", "summary": "{args."}),
            "summary",
        ),
        (
            json!({"displayName": "G", "icon": "tool", "summary": "", "x": 1}),
            "unknown field `x`",
        ),
        (
            json!({"displayName": "G", "icon": "tool", "summary": "", "components": [{"id": "a", "component": "Text"}]}),
            "components",
        ),
        (
            json!({"displayName": "G", "icon": "tool", "summary": "",
                   "components": [{"id": "root", "component": "Text", "text": "x".repeat(MAX_SURFACE_BYTES)}]}),
            "components",
        ),
    ];
    for (view, field) in cases {
        let e = check_tool_view(&view).unwrap_err();
        assert!(e.starts_with(field), "{view}: {e}");
    }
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
        verb: Verb::Write,
        path: path::parse("/fs/files").unwrap(),
        matching: Match::Prefix,
        kind: GrantKind::Plain,
        mode,
        scope: GrantScope::Always,
        conversation: None,
        label: None,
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

/// Every extension the runtime installs (debug tools included) is in the booted registry (`Derived::builtins`, from
/// the build's own `describeDerived`), with the same tools, so an installed extension can take neither its name nor
/// its tools. `tool-search` is installed at boot (the built-in `git` is deferred); the servers' own `mcp__<server>`
/// extensions are reserved by their prefix instead (`ext/manifest.rs` `mcp_reserved`).
#[tokio::test]
async fn registry_names_are_reserved_against_the_booted_registry() {
    let dir = tempfile::tempdir().unwrap();
    let server = ScriptedServer::start(vec![]).await;
    let mut agent = test_config(dir.path(), &server.origin());
    agent.debug_tools = true;
    let app = App::new(AppConfig::new(agent, RecordingPlatform::new()));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    within(
        "save",
        app.save_mcp_server(pidroid_core::ui::api::types::UiMcpServerInput {
            original_name: None,
            name: "docs".into(),
            url: "https://docs.test/mcp".into(),
            description: String::new(),
            on: true,
            local_network: false,
            auth_kind: "none".into(),
            auth_header: None,
            client_id: None,
            token: None,
            clear_token: false,
        }),
    )
    .await
    .unwrap();
    let mut installed = app
        .with_agent(async |a| a.debug_extensions().await.unwrap())
        .await
        .unwrap();
    assert!(installed.contains_key("mcp__docs"), "{installed:?}");
    installed.retain(|name, _| !name.starts_with("mcp__"));
    assert_eq!(installed, pidroid_core::ext::builtin_extensions());
    within("shutdown", app.shutdown()).await.unwrap();
}

/// The greeter fixture at `version`, with `greet`'s view summary `summary`.
fn greeter_at(version: &str, summary: &str) -> pidroid_core::ext::Snapshot {
    let mut snap = pidroid_core::ext::read_draft(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ext/greeter"),
    )
    .unwrap();
    let mut pkg: Value = serde_json::from_slice(&snap.files["package.json"]).unwrap();
    pkg["version"] = json!(version);
    pkg["pidroid"]["toolViews"]["greet"]["summary"] = json!(summary);
    snap.files
        .insert("package.json".into(), serde_json::to_vec(&pkg).unwrap());
    snap
}

/// Plan 2a Task 9: `App::tool_views()` holds the built-ins' views plus every installed
/// version's (active or not), keyed `<ext>@<ver>`; only the built-ins' are marked `builtin`.
#[tokio::test]
async fn installed_views_merge() {
    use pidroid_core::datadir::DataDir;
    use pidroid_core::ext::ExtensionStore;
    use pidroid_core::policy::PolicyStore;
    let dir = tempfile::tempdir().unwrap();
    {
        let data = Arc::new(DataDir::open(dir.path().to_path_buf()).unwrap());
        let policy = PolicyStore::in_data_dir(data.clone()).unwrap();
        let store = ExtensionStore::new(data, policy).unwrap();
        for (version, summary) in [("1.0.0", "old {args.name}"), ("1.0.1", "new {args.name}")] {
            let id = store
                .stage(
                    &greeter_at(version, summary),
                    "{}",
                    &pidroid_core::ext::api_stamp(),
                )
                .unwrap();
            store.install(&id).unwrap();
        }
        store.set_active("greeter", Some("1.0.1")).unwrap();
    }
    let server = ScriptedServer::start(vec![]).await;
    let app = App::new(AppConfig::new(
        test_config(dir.path(), &server.origin()),
        RecordingPlatform::new(),
    ));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    let views = app.tool_views().await;
    let builtins = pidroid_core::a2ui::tool_views();
    for b in builtins.iter() {
        assert!(views.contains(b), "{b:?} missing");
        assert!(b.builtin, "{b:?}");
    }
    let greet: Vec<_> = views
        .iter()
        .filter(|v| v.ext == "greeter")
        .map(|v| {
            (
                v.ver.as_str(),
                v.tool.as_str(),
                v.summary.as_str(),
                v.builtin,
            )
        })
        .collect();
    assert_eq!(
        greet,
        vec![
            ("1.0.0", "greet", "old {args.name}", false),
            ("1.0.1", "greet", "new {args.name}", false),
        ]
    );
    assert_eq!(views.len(), builtins.len() + 2);
    within("shutdown", app.shutdown()).await.unwrap();
    // Not running: the built-ins only.
    assert_eq!(*app.tool_views().await, *builtins);
}

/// Fix wave item 3: after an in-process re-boot, `watch_extensions` fires again (its list
/// unchanged), so a page that read the built-ins' views alone while the agent was down reads
/// the installed ones again.
#[tokio::test]
async fn reboot_republishes_installed() {
    use pidroid_core::datadir::DataDir;
    use pidroid_core::ext::ExtensionStore;
    use pidroid_core::policy::PolicyStore;
    let dir = tempfile::tempdir().unwrap();
    {
        let data = Arc::new(DataDir::open(dir.path().to_path_buf()).unwrap());
        let policy = PolicyStore::in_data_dir(data.clone()).unwrap();
        let store = ExtensionStore::new(data, policy).unwrap();
        let id = store
            .stage(
                &greeter_at("1.0.0", "{args.name}"),
                "{}",
                &pidroid_core::ext::api_stamp(),
            )
            .unwrap();
        store.install(&id).unwrap();
        store.set_active("greeter", Some("1.0.0")).unwrap();
    }
    let server = ScriptedServer::start(vec![]).await;
    let app = App::new(AppConfig::new(
        test_config(dir.path(), &server.origin()),
        RecordingPlatform::new(),
    ));
    let mut installed = app.watch_extensions();
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    within("installed", installed.wait_for(|l| !l.is_empty()))
        .await
        .unwrap();
    within("shutdown", app.shutdown()).await.unwrap();
    // A page reading now gets the built-ins' alone.
    assert!(app.tool_views().await.iter().all(|v| v.builtin));
    installed.borrow_and_update();
    assert_eq!(within("reboot", app.app_opened()).await, AppStatus::Running);
    within("republished", installed.changed()).await.unwrap();
    assert!(app.tool_views().await.iter().any(|v| v.ext == "greeter"));
    within("shutdown", app.shutdown()).await.unwrap();
}

/// P17: an installed version's view goes through `check_tool_view` again when merged; one
/// that fails is dropped (its rows get the fallback row), the version's others stay.
#[test]
fn installed_view_failing_checks_dropped() {
    let snap = greeter_at("1.0.0", "{args.name}");
    let mut manifest = snap.manifest().unwrap();
    manifest.tool_views = json!({
        "greet": {"displayName": "Greet", "icon": "tool", "summary": "{args.name}"},
        "bad_icon": {"displayName": "Bad", "icon": "rocket", "summary": ""},
        "bad_components": {"displayName": "Bad", "icon": "tool", "summary": "",
                           "components": [{"id": "a", "component": "Text"}]},
    });
    let v = pidroid_core::ext::ExtensionVersion {
        name: "greeter".into(),
        version: "1.0.0".into(),
        digest: "0".repeat(64),
        manifest,
        installed_ms: 0,
        active: true,
        load_error: None,
        tests_stamp: None,
    };
    let views = pidroid_core::a2ui::installed_tool_views(&[v]);
    let tools: Vec<_> = views.iter().map(|v| v.tool.as_str()).collect();
    assert_eq!(tools, vec!["greet"]);
    assert!(!views[0].builtin);
}
