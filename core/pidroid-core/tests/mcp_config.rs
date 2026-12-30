//! The MCP server store `config/mcp.json`, its tokens as secrets `mcp-<name>` and the
//! Settings API (plan 2e Task 2; decisions 1, 10–12).

use crate::common;

use common::{test_config, within, Unwritable};

use std::path::Path;
use std::sync::Arc;

use pidroid_core::app::{App, AppConfig, AppError, AppStatus};
use pidroid_core::broker::capability::Mode;
use pidroid_core::broker::{GrantScope, GrantSpec};
use pidroid_core::egress::{AuthSlot, SecretBinding};
use pidroid_core::export::{self, RestoreConfirm};
use pidroid_core::mcp::{self, McpError, McpServer, McpStore};
use pidroid_core::ui::api::types::{UiAnytypeServerInput, UiMcpServer, UiMcpServerInput};
use pidroid_core::waker::RecordingPlatform;

/// Test passphrase only.
const PASS: &str = "test-passphrase";
/// A test token, never a real one.
const TOKEN: &str = "t";
/// A loopback origin nothing listens on: these tests send no model request.
const NO_SERVER: &str = "http://127.0.0.1:9";

async fn app(dir: &Path) -> Arc<App> {
    let app = App::new(AppConfig::new(
        test_config(dir, NO_SERVER),
        RecordingPlatform::new(),
    ));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    app
}

fn input(name: &str, url: &str) -> UiMcpServerInput {
    UiMcpServerInput {
        original_name: None,
        name: name.into(),
        url: url.into(),
        description: String::new(),
        on: true,
        local_network: false,
        auth_kind: "none".into(),
        auth_header: None,
        client_id: None,
        token: None,
        clear_token: false,
    }
}

fn server(name: &str, url: &str) -> McpServer {
    McpServer {
        name: name.into(),
        url: Some(url.into()),
        description: String::new(),
        on: true,
        local_network: false,
        read_only_auto: false,
        pins: None,
        auth: None,
    }
}

/// The text of an `invalid` refusal.
#[track_caller]
fn invalid<T: std::fmt::Debug>(r: Result<T, AppError>) -> String {
    match r {
        Err(AppError::Mcp(McpError::Invalid(m))) => m,
        other => panic!("expected an invalid refusal, got {other:?}"),
    }
}

async fn mcp_secrets(app: &App) -> Vec<(String, Vec<String>, String)> {
    app.secrets()
        .await
        .unwrap()
        .into_iter()
        .filter(|s| s.name.starts_with("mcp-"))
        .map(|s| (s.name, s.origins, s.header))
        .collect()
}

async fn one(app: &App, name: &str) -> UiMcpServer {
    app.mcp_servers()
        .await
        .unwrap()
        .into_iter()
        .find(|s| s.name == name)
        .unwrap_or_else(|| panic!("no server {name}"))
}

#[test]
fn config_roundtrip_and_version_refused() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config");
    let mut store = McpStore::open(&config).unwrap();
    assert!(store.servers().is_empty());
    let mut s = server("docs", "HTTPS://MCP.example.com:443/v1/mcp");
    s.description = "  Search the docs  ".into();
    s.auth = Some(mcp::McpAuth::for_header(None));
    store.save(s, None).unwrap();
    let saved = McpStore::open(&config).unwrap().servers();
    assert_eq!(saved.len(), 1);
    assert_eq!(
        saved[0].url.as_deref(),
        Some("https://mcp.example.com/v1/mcp"),
        "stored normalized"
    );
    assert_eq!(saved[0].description, "Search the docs");
    let raw: serde_json::Value =
        serde_json::from_slice(&std::fs::read(config.join("mcp.json")).unwrap()).unwrap();
    assert_eq!(
        raw,
        serde_json::json!({"version": 4, "servers": [{
            "name": "docs", "url": "https://mcp.example.com/v1/mcp",
            "description": "Search the docs", "on": true, "localNetwork": false,
            "readOnlyAuto": false, "pins": null,
            "auth": {"kind": "token", "header": "authorization", "prefix": "Bearer "}
        }]})
    );

    std::fs::write(config.join("mcp.json"), br#"{"version":5,"servers":[]}"#).unwrap();
    let e = McpStore::open(&config).unwrap_err();
    assert_eq!(e, McpError::Version(5));
    assert_eq!(
        e.to_string(),
        "mcp.json version 5 is not supported; clear PiDroid's storage (Android Settings → Apps → PiDroid → Storage & cache → Clear storage)"
    );
}

/// Phase 4 W3 C1: a server added in Settings asks before every tool: no read-only
/// auto-allow, no pins, on disk and in Settings.
#[tokio::test]
async fn new_server_asks() {
    let dir = tempfile::tempdir().unwrap();
    let app = app(dir.path()).await;
    app.save_mcp_server(input("docs", "https://mcp.example.com/v1/mcp"))
        .await
        .unwrap();
    let stored = McpStore::open(&dir.path().join("config"))
        .unwrap()
        .servers();
    assert!(!stored[0].read_only_auto);
    assert_eq!(stored[0].pins, None);
    assert!(!one(&app, "docs").await.read_only_auto);
    // Nothing was observed of it: turning auto-allow on is refused.
    assert_eq!(
        invalid(app.set_mcp_read_only_auto("docs", true, None).await),
        "Connect the server first."
    );
    assert!(
        !McpStore::open(&dir.path().join("config"))
            .unwrap()
            .servers()[0]
            .read_only_auto
    );
    app.shutdown().await.unwrap();
}

/// Decision 12: a version 1 `mcp.json` (with `askAlways`) is refused, not migrated; so is a
/// pin that is not 64 lowercase hex digits, or pins without auto-allow.
#[test]
fn v1_file_refused() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config");
    std::fs::create_dir_all(&config).unwrap();
    let v1 = serde_json::json!({"version": 1, "servers": [{
        "name": "docs", "url": "https://mcp.example.com/v1/mcp", "description": "",
        "on": true, "localNetwork": false, "askAlways": false, "auth": null
    }]});
    std::fs::write(config.join("mcp.json"), v1.to_string()).unwrap();
    let e = McpStore::open(&config).unwrap_err();
    assert_eq!(e, McpError::Version(1));
    assert_eq!(
        e.to_string(),
        "mcp.json version 1 is not supported; clear PiDroid's storage (Android Settings → Apps → PiDroid → Storage & cache → Clear storage)"
    );
    let pin = "ab".repeat(32);
    let stored = |auto: bool, p: &str| {
        serde_json::json!({"version": 4, "servers": [{
            "name": "docs", "url": "https://mcp.example.com/v1/mcp", "description": "",
            "on": true, "localNetwork": false, "readOnlyAuto": auto,
            "pins": {"tools": {"search": p}, "instructions": null}, "auth": null
        }]})
        .to_string()
    };
    std::fs::write(config.join("mcp.json"), stored(true, &pin)).unwrap();
    let s = McpStore::open(&config).unwrap().servers();
    assert_eq!(s[0].pins.as_ref().unwrap().tools["search"], [0xab; 32]);
    for (auto, p) in [
        (true, pin.to_uppercase()),
        (true, "ab".into()),
        (false, pin.clone()),
    ] {
        std::fs::write(config.join("mcp.json"), stored(auto, &p)).unwrap();
        assert!(
            matches!(McpStore::open(&config), Err(McpError::Io(_))),
            "{auto} {p}"
        );
    }
}

#[test]
fn name_and_url_rules() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = McpStore::open(dir.path()).unwrap();
    let refused = |store: &mut McpStore, s: McpServer| match store.save(s, None) {
        Err(McpError::Invalid(m)) => m,
        other => panic!("expected invalid, got {other:?}"),
    };
    let name_rule = "Name must be 1–32 letters, digits, - or _";
    assert_eq!(
        refused(&mut store, server("a b", "https://a.example/")),
        name_rule
    );
    assert_eq!(
        refused(&mut store, server(&"n".repeat(33), "https://a.example/")),
        name_rule
    );
    assert_eq!(
        refused(&mut store, server("", "https://a.example/")),
        name_rule
    );
    let url_rule = "Enter an http or https URL";
    for url in ["ftp://x", "https://u:p@x/", "https://x/#frag", "not a url"] {
        assert_eq!(refused(&mut store, server("a", url)), url_rule, "{url}");
    }
    store
        .save(server("my_srv", "https://a.example/mcp"), None)
        .unwrap();
    assert_eq!(
        refused(&mut store, server("b", "https://A.example/mcp")),
        "Another server uses this URL"
    );
    assert_eq!(
        refused(&mut store, server("my_srv", "https://b.example/mcp")),
        "Another server is named my_srv"
    );
    assert_eq!(
        refused(&mut store, server("my-srv", "https://b.example/mcp")),
        "my-srv and my_srv would share tool names; rename one"
    );
    let mut two_lines = server("b", "https://b.example/mcp");
    two_lines.description = "one\ntwo".into();
    assert_eq!(
        refused(&mut store, two_lines),
        "Description must be one line of at most 250 characters"
    );
    let mut long = server("b", "https://b.example/mcp");
    long.description = "d".repeat(251);
    assert_eq!(
        refused(&mut store, long),
        "Description must be one line of at most 250 characters"
    );
    for i in 1..16 {
        store
            .save(
                server(&format!("s{i}"), &format!("https://s{i}.example/")),
                None,
            )
            .unwrap();
    }
    assert_eq!(store.servers().len(), 16);
    assert_eq!(
        refused(&mut store, server("s16", "https://s16.example/")),
        "At most 16 servers"
    );
    // Editing at the cap is not adding.
    let mut edit = server("s1", "https://s1.example/");
    edit.on = false;
    store.save(edit, Some("s1")).unwrap();
}

#[tokio::test]
async fn token_binding_origin_and_header() {
    let dir = tempfile::tempdir().unwrap();
    let app = app(dir.path()).await;
    let mut add = input("docs", "https://mcp.example.com/v1/mcp");
    add.token = Some(TOKEN.into());
    add.auth_kind = "token".into();
    app.save_mcp_server(add.clone()).await.unwrap();
    let saved = one(&app, "docs").await;
    assert!(saved.has_token);
    assert_eq!(saved.auth_header.as_deref(), Some("authorization"));
    // Not `token-needed`: the running agent connects to it (it is not reachable here).
    assert!(
        ["connecting", "failed"].contains(&saved.state.as_str()),
        "{saved:?}"
    );
    assert_eq!(
        mcp::binding(
            &McpStore::open(&dir.path().join("config"))
                .unwrap()
                .servers()[0]
        ),
        Some(SecretBinding {
            name: "mcp-docs".into(),
            origins: vec!["https://mcp.example.com".into()],
            auths: vec![AuthSlot {
                user: None,
                header: "authorization".into(),
                prefix: "Bearer ".into(),
            }],
            method: "api_key".into(),
        })
    );
    assert_eq!(
        mcp_secrets(&app).await,
        vec![(
            "mcp-docs".into(),
            vec!["https://mcp.example.com".into()],
            "authorization".into()
        )]
    );

    // A custom header: lowercased, no prefix.
    let mut custom = add.clone();
    custom.original_name = Some("docs".into());
    custom.auth_header = Some("X-Api-Key".into());
    app.save_mcp_server(custom.clone()).await.unwrap();
    let server = McpStore::open(&dir.path().join("config"))
        .unwrap()
        .servers()[0]
        .clone();
    let b = mcp::binding(&server).unwrap();
    assert_eq!(
        (b.auths[0].header.as_str(), b.auths[0].prefix.as_str()),
        ("x-api-key", "")
    );
    assert_eq!(mcp_secrets(&app).await[0].2, "x-api-key");

    // No token in the save: the stored one stays.
    let mut keep = custom.clone();
    keep.token = None;
    keep.description = "Docs search".into();
    app.save_mcp_server(keep.clone()).await.unwrap();
    assert!(one(&app, "docs").await.has_token);
    assert_eq!(mcp_secrets(&app).await.len(), 1);

    // clear_token removes it, and choosing None the server takes none.
    let mut clear = keep;
    clear.clear_token = true;
    clear.auth_kind = "none".into();
    app.save_mcp_server(clear).await.unwrap();
    let cleared = one(&app, "docs").await;
    assert!(!cleared.has_token);
    assert_eq!(cleared.auth_header, None);
    assert!(
        ["connecting", "failed"].contains(&cleared.state.as_str()),
        "{cleared:?}"
    );
    assert!(mcp_secrets(&app).await.is_empty());

    // The token never reaches the UI's view.
    let shown = format!("{:?}", app.mcp_servers().await.unwrap());
    assert!(!shown.contains("pidroid-secret"), "{shown}");
    app.shutdown().await.unwrap();
}

#[tokio::test]
async fn http_token_refused_unless_local() {
    let dir = tempfile::tempdir().unwrap();
    let app = app(dir.path()).await;
    let mut add = input("lan", "http://x.example/mcp");
    add.token = Some(TOKEN.into());
    add.auth_kind = "token".into();
    assert_eq!(
        invalid(app.save_mcp_server(add.clone()).await),
        "A token is sent only over https or to a server on your local network"
    );
    assert!(app.mcp_servers().await.unwrap().is_empty(), "nothing saved");
    assert!(mcp_secrets(&app).await.is_empty());
    // Without a token, plain http is fine.
    let mut plain = add.clone();
    plain.token = None;
    plain.auth_kind = "none".into();
    plain.name = "plain".into();
    plain.url = "http://y.example/mcp".into();
    app.save_mcp_server(plain).await.unwrap();

    add.local_network = true;
    app.save_mcp_server(add).await.unwrap();
    assert!(one(&app, "lan").await.has_token);
    assert_eq!(
        mcp_secrets(&app).await,
        vec![(
            "mcp-lan".into(),
            vec!["http://x.example".into()],
            "authorization".into()
        )]
    );
    app.shutdown().await.unwrap();
}

async fn mcp_grants(app: &App) -> Vec<String> {
    app.grants()
        .await
        .unwrap()
        .into_iter()
        .map(|g| format!("{} {}", g.verb, g.path))
        .filter(|c| c.starts_with("call /mcp/"))
        .collect()
}

async fn grant_search(app: &App, server: &str) {
    app.grant(GrantSpec {
        verb: pidroid_core::broker::path::Verb::Call,
        path: pidroid_core::broker::path::mcp(server, "search").unwrap(),
        matching: pidroid_core::broker::path::Match::Prefix,
        mode: Mode::Allow,
        scope: GrantScope::Always,
        conversation: None,
        label: None,
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn delete_or_url_change_revokes_grants_and_token() {
    let dir = tempfile::tempdir().unwrap();
    let app = app(dir.path()).await;
    let mut add = input("docs", "https://mcp.example.com/v1/mcp");
    add.token = Some(TOKEN.into());
    add.auth_kind = "token".into();
    app.save_mcp_server(add.clone()).await.unwrap();
    app.save_mcp_server(input("docs2", "https://other.example/mcp"))
        .await
        .unwrap();
    grant_search(&app, "docs").await;
    grant_search(&app, "docs2").await;

    // An edit that keeps the URL keeps the grants.
    let mut edit = add.clone();
    edit.original_name = Some("docs".into());
    edit.token = None;
    edit.local_network = true;
    app.save_mcp_server(edit.clone()).await.unwrap();
    assert_eq!(
        mcp_grants(&app).await,
        ["call /mcp/docs/search", "call /mcp/docs2/search"]
    );

    // A URL change revokes them and removes the token: it is needed again.
    edit.url = "https://mcp.example.com/v2/mcp".into();
    app.save_mcp_server(edit.clone()).await.unwrap();
    assert_eq!(mcp_grants(&app).await, ["call /mcp/docs2/search"]);
    let moved = one(&app, "docs").await;
    assert!(!moved.has_token);
    assert_eq!(moved.state, "token-needed");
    assert!(mcp_secrets(&app).await.is_empty());

    // Delete revokes them and removes the token.
    edit.token = Some(TOKEN.into());
    edit.auth_kind = "token".into();
    app.save_mcp_server(edit).await.unwrap();
    grant_search(&app, "docs").await;
    assert_eq!(mcp_secrets(&app).await.len(), 1);
    app.remove_mcp_server("docs").await.unwrap();
    assert_eq!(mcp_grants(&app).await, ["call /mcp/docs2/search"]);
    assert!(mcp_secrets(&app).await.is_empty());
    let names: Vec<_> = app
        .mcp_servers()
        .await
        .unwrap()
        .into_iter()
        .map(|s| s.name)
        .collect();
    assert_eq!(names, ["docs2"]);
    assert!(app.remove_mcp_server("docs").await.is_err());
    app.reconnect_mcp_server("docs2").await.unwrap();
    assert!(app.reconnect_mcp_server("docs").await.is_err());
    app.shutdown().await.unwrap();
}

#[tokio::test]
async fn config_exported_token_not() {
    export::debug_set_work_factor(Some(10));
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("data");
    let source = app(&src).await;
    let mut add = input("docs", "https://mcp.example.com/v1/mcp");
    add.token = Some(TOKEN.into());
    add.auth_kind = "token".into();
    source.save_mcp_server(add).await.unwrap();
    let archive = tmp.path().join("out.age");
    source.export(&archive, PASS).await.unwrap();
    source.shutdown().await.unwrap();

    let digest: String = {
        use sha2::Digest;
        sha2::Sha256::digest(std::fs::read(&archive).unwrap())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    };
    let dest = tmp.path().join("restored");
    export::restore(&dest, &archive, PASS, RestoreConfirm::Digest(digest)).unwrap();
    assert_eq!(
        std::fs::read(dest.join("config/mcp.json")).unwrap(),
        std::fs::read(src.join("config/mcp.json")).unwrap()
    );
    let restored = app(&dest).await;
    let docs = one(&restored, "docs").await;
    assert!(!docs.has_token);
    assert_eq!(docs.auth_header.as_deref(), Some("authorization"));
    assert_eq!(docs.state, "token-needed");
    restored.shutdown().await.unwrap();
}

#[tokio::test]
async fn name_is_fixed() {
    let dir = tempfile::tempdir().unwrap();
    let app = app(dir.path()).await;
    app.save_mcp_server(input("a", "https://a.example/mcp"))
        .await
        .unwrap();
    let mut rename = input("b", "https://a.example/mcp");
    rename.original_name = Some("a".into());
    let e = app.save_mcp_server(rename).await.unwrap_err();
    assert_eq!(pidroid_core::ui::api::UiError::from(e).code, "invalid");
    let names: Vec<_> = app
        .mcp_servers()
        .await
        .unwrap()
        .into_iter()
        .map(|s| s.name)
        .collect();
    assert_eq!(names, ["a"]);
    app.shutdown().await.unwrap();
}

/// Without a running agent the store, tokens and grants are changed in the data directory.
#[tokio::test]
async fn saves_while_the_agent_is_stopped() {
    let dir = tempfile::tempdir().unwrap();
    let app = App::new(AppConfig::new(
        test_config(dir.path(), NO_SERVER),
        RecordingPlatform::new(),
    ));
    assert_eq!(within("start", app.start(true)).await, AppStatus::Paused);
    let mut add = input("docs", "https://mcp.example.com/v1/mcp");
    add.token = Some(TOKEN.into());
    add.auth_kind = "token".into();
    app.save_mcp_server(add).await.unwrap();
    let docs = one(&app, "docs").await;
    assert!(docs.has_token);
    assert_eq!(docs.state, "stopped");
    app.remove_mcp_server("docs").await.unwrap();
    assert!(app.mcp_servers().await.unwrap().is_empty());
}

fn digest_of(archive: &Path) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(std::fs::read(archive).unwrap())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// A restore onto this data directory keeps `keys/`: a token bound to the URL the archive no
/// longer has is not this server's, so it shows `token-needed`.
#[tokio::test]
async fn restore_onto_existing_dir_with_another_url_needs_the_token() {
    export::debug_set_work_factor(Some(10));
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("data");
    let before = app(&root).await;
    let mut add = input("docs", "https://new.example.com/mcp");
    add.token = Some(TOKEN.into());
    add.auth_kind = "token".into();
    before.save_mcp_server(add.clone()).await.unwrap();
    let archive = tmp.path().join("out.age");
    before.export(&archive, PASS).await.unwrap();
    // After the export the server moves to another origin, with a token bound to it.
    let mut moved = add;
    moved.original_name = Some("docs".into());
    moved.url = "https://old.example.com/mcp".into();
    before.save_mcp_server(moved).await.unwrap();
    assert!(one(&before, "docs").await.has_token);
    before.shutdown().await.unwrap();

    export::restore(
        &root,
        &archive,
        PASS,
        RestoreConfirm::Digest(digest_of(&archive)),
    )
    .unwrap();
    let after = app(&root).await;
    let docs = one(&after, "docs").await;
    assert_eq!(docs.url, "https://new.example.com/mcp");
    assert_eq!(
        mcp_secrets(&after).await[0].1,
        vec!["https://old.example.com".to_string()],
        "the old token is still in keys/"
    );
    assert!(!docs.has_token);
    assert_eq!(docs.state, "token-needed");
    after.shutdown().await.unwrap();
}

/// A secret named `mcp-<name>` set elsewhere (the generic Secrets path) with another binding is
/// not the server's token: it shows `token-needed`, and the next save removes it and the
/// server's grants.
#[tokio::test]
async fn hand_set_secret_with_another_binding_is_not_the_token() {
    let dir = tempfile::tempdir().unwrap();
    let app = app(dir.path()).await;
    let mut add = input("docs", "https://mcp.example.com/v1/mcp");
    add.token = Some(TOKEN.into());
    add.auth_kind = "token".into();
    app.save_mcp_server(add.clone()).await.unwrap();
    grant_search(&app, "docs").await;
    let other = SecretBinding {
        name: "mcp-docs".into(),
        origins: vec!["https://elsewhere.example".into()],
        auths: vec![AuthSlot {
            user: None,
            header: "authorization".into(),
            prefix: "Bearer ".into(),
        }],
        method: "api_key".into(),
    };
    app.with_agent(async |a| a.secrets().set(other, TOKEN).unwrap())
        .await
        .unwrap();
    let docs = one(&app, "docs").await;
    assert!(!docs.has_token);
    assert_eq!(docs.state, "token-needed");

    // A save that keeps the URL and brings no token: the stale secret and the grants go.
    let mut keep = add;
    keep.original_name = Some("docs".into());
    keep.token = None;
    app.save_mcp_server(keep).await.unwrap();
    assert!(mcp_secrets(&app).await.is_empty());
    assert!(mcp_grants(&app).await.is_empty());
    assert_eq!(one(&app, "docs").await.state, "token-needed");
    app.shutdown().await.unwrap();
}

/// Final review T2: a URL change whose store write fails has already revoked the server's
/// grants and removed its token, so the server, still at its old URL, inherits nothing it
/// should not: what stays behind is only less access.
#[tokio::test]
async fn failed_url_change_leaves_no_old_grants() {
    let dir = tempfile::tempdir().unwrap();
    let app = app(dir.path()).await;
    let mut add = input("docs", "https://mcp.example.com/v1/mcp");
    add.token = Some(TOKEN.into());
    add.auth_kind = "token".into();
    app.save_mcp_server(add.clone()).await.unwrap();
    grant_search(&app, "docs").await;
    assert_eq!(mcp_secrets(&app).await.len(), 1);

    let config = dir.path().join("config");
    let Some(guard) = Unwritable::new(&config) else {
        eprintln!("skipped: cannot make {} unwritable here", config.display());
        app.shutdown().await.unwrap();
        return;
    };
    let mut edit = add.clone();
    edit.original_name = Some("docs".into());
    edit.token = None;
    edit.url = "https://moved.example.com/mcp".into();
    let r = app.save_mcp_server(edit).await;
    drop(guard);
    assert!(matches!(r, Err(AppError::Mcp(McpError::Io(_)))), "{r:?}");
    assert!(mcp_grants(&app).await.is_empty());
    assert!(mcp_secrets(&app).await.is_empty());
    let kept = one(&app, "docs").await;
    assert_eq!(kept.url, "https://mcp.example.com/v1/mcp");
    assert_eq!(kept.state, "token-needed");
    app.shutdown().await.unwrap();
}

/// Spec C3 (plan 2g Task 4): one origin, one owner. An MCP save on a custom provider's origin
/// (any path) or a built-in row's origin is refused with that provider's name; another origin
/// is fine.
#[tokio::test]
async fn mcp_save_refused_on_provider_origin() {
    use pidroid_core::providers::custom::CustomProvider;
    let dir = tempfile::tempdir().unwrap();
    let app = app(dir.path()).await;
    let lan = CustomProvider {
        name: "lan".into(),
        base_url: "https://llm.example.com/v1".into(),
        local_network: false,
        key: false,
        models: Vec::new(),
    };
    app.save_custom_provider(lan, None, None).await.unwrap();
    assert_eq!(
        invalid(
            app.save_mcp_server(input("docs", "https://LLM.example.com:443/mcp"))
                .await
        ),
        "lan already uses this server; use it, or change the URL"
    );
    if let Some(row) = common::keyed_row() {
        assert_eq!(
            invalid(
                app.save_mcp_server(input("docs", &format!("{}/mcp", row.origin)))
                    .await
            ),
            format!(
                "{} already uses this server; use it, or change the URL",
                row.name
            )
        );
    }
    assert!(app.mcp_servers().await.unwrap().is_empty());
    app.save_mcp_server(input("docs", "https://mcp.example.com/mcp"))
        .await
        .unwrap();
    app.shutdown().await.unwrap();
}

// ---- mcp.json version 4: the tagged `auth` (`token`, `oauth`, `anytype`), a nullable `url` ----

/// One server of each kind, in the byte order the store writes them: a token, a sign-in with
/// and without a client id, the Anytype entry and no credential.
fn v4_file() -> String {
    format!(
        concat!(
            r#"{{"version":4,"servers":["#,
            r#"{{"name":"docs","url":"https://mcp.example.com/mcp","description":"","on":true,"localNetwork":false,"#,
            r#""readOnlyAuto":false,"pins":null,"auth":{{"kind":"token","header":"authorization","prefix":"Bearer "}}}},"#,
            r#"{{"name":"sentry","url":"https://mcp.sentry.example/mcp","description":"","on":true,"localNetwork":false,"#,
            r#""readOnlyAuto":false,"pins":null,"auth":{{"kind":"oauth","clientId":null}}}},"#,
            r#"{{"name":"linear","url":"https://mcp.linear.example/mcp","description":"","on":true,"localNetwork":false,"#,
            r#""readOnlyAuto":false,"pins":null,"auth":{{"kind":"oauth","clientId":"abc"}}}},"#,
            r#"{{"name":"anytype","url":null,"description":"{}","on":true,"localNetwork":false,"#,
            r#""readOnlyAuto":false,"pins":null,"auth":{{"kind":"anytype","package":"io.anytype.app","tier":"small"}}}},"#,
            r#"{{"name":"open","url":"http://a.example/mcp","description":"","on":true,"localNetwork":false,"#,
            r#""readOnlyAuto":false,"pins":null,"auth":null}}]}}"#
        ),
        mcp::config::ANYTYPE_DESCRIPTION
    )
}

/// `server(name, url)` signing in with client id `client_id`.
fn oauth_server(name: &str, url: &str, client_id: Option<&str>) -> McpServer {
    McpServer {
        auth: Some(mcp::McpAuth::OAuth {
            client_id: client_id.map(Into::into),
        }),
        ..server(name, url)
    }
}

#[test]
fn v4_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(config.join("mcp.json"), v4_file()).unwrap();
    let mut store = McpStore::open(&config).unwrap();
    let servers = store.servers();
    assert_eq!(
        servers.iter().map(|s| s.auth.clone()).collect::<Vec<_>>(),
        vec![
            Some(mcp::McpAuth::for_header(None)),
            Some(mcp::McpAuth::OAuth { client_id: None }),
            Some(mcp::McpAuth::OAuth {
                client_id: Some("abc".into())
            }),
            Some(mcp::McpAuth::Anytype {
                package: mcp::ANYTYPE_DEFAULT_PACKAGE.into(),
                tier: mcp::AnytypeTier::Small
            }),
            None,
        ]
    );
    assert_eq!(servers[3].url, None);
    // Any save rewrites the file; it comes back byte-equal, and reads back equal.
    store.set_read_only_auto("docs", None).unwrap();
    assert_eq!(
        std::fs::read_to_string(config.join("mcp.json")).unwrap(),
        v4_file()
    );
    assert_eq!(McpStore::open(&config).unwrap().servers(), servers);
    // Saved one by one through the store, the servers serialize to the same shapes.
    let fresh = dir.path().join("fresh");
    let mut built = McpStore::open(&fresh).unwrap();
    for s in servers {
        built.save(s, None).unwrap();
    }
    assert_eq!(
        std::fs::read_to_string(fresh.join("mcp.json")).unwrap(),
        v4_file()
    );
    assert_eq!(mcp::AnytypeTier::Large.path(), "/mcp/large");
    assert_eq!(mcp::AnytypeTier::Full.name(), "full");
}

#[test]
fn previous_versions_refused() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config");
    std::fs::create_dir_all(&config).unwrap();
    // The Anytype phase's version 3, with its `kind: anytype` entry.
    let v3 = format!(
        concat!(
            r#"{{"version":3,"servers":[{{"name":"anytype","url":null,"description":"{}","on":true,"#,
            r#""localNetwork":false,"readOnlyAuto":false,"pins":null,"#,
            r#""auth":{{"kind":"anytype","package":"io.anytype.app","tier":"small"}}}}]}}"#
        ),
        mcp::config::ANYTYPE_DESCRIPTION
    );
    // Phase 4's version 2, with `readOnlyAuto` and `pins`.
    let v2 = format!(
        concat!(
            r#"{{"version":2,"servers":[{{"name":"docs","url":"https://mcp.example.com/mcp","description":"","on":true,"#,
            r#""localNetwork":false,"readOnlyAuto":true,"pins":{{"tools":{{"search":"{}"}},"instructions":null}},"#,
            r#""auth":{{"header":"authorization","prefix":"Bearer "}}}}]}}"#
        ),
        "ab".repeat(32)
    );
    for (v, body) in [
        (3, v3.as_str()),
        (2, v2.as_str()),
        (1, r#"{"version":1,"servers":[]}"#),
        (5, r#"{"version":5,"servers":[]}"#),
    ] {
        std::fs::write(config.join("mcp.json"), body).unwrap();
        let e = McpStore::open(&config).unwrap_err();
        assert_eq!(e, McpError::Version(v));
        assert!(e.to_string().contains("Clear storage"), "{e}");
    }
}

/// Phase 4's read-only opt-in and pins are kept beside a sign-in.
#[test]
fn v4_keeps_read_only_pins() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = oauth_server("sentry", "https://mcp.sentry.example/mcp", Some("abc"));
    s.read_only_auto = true;
    s.pins = Some(mcp::McpPins {
        tools: [("search".to_string(), [7u8; 32])].into(),
        instructions: Some([9u8; 32]),
    });
    McpStore::open(dir.path())
        .unwrap()
        .save(s.clone(), None)
        .unwrap();
    let raw: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.path().join("mcp.json")).unwrap()).unwrap();
    let stored = &raw["servers"][0];
    assert_eq!(
        stored["auth"],
        serde_json::json!({"kind": "oauth", "clientId": "abc"})
    );
    assert_eq!(stored["readOnlyAuto"], true);
    assert_eq!(stored["pins"]["tools"]["search"], "07".repeat(32));
    assert_eq!(McpStore::open(dir.path()).unwrap().servers(), vec![s]);
}

/// D2: a client id is at most 256 visible ASCII characters.
#[test]
fn client_id_rules() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = McpStore::open(dir.path()).unwrap();
    let url = "https://mcp.example.com/mcp";
    for bad in [
        String::new(),
        "a".repeat(257),
        "a b".into(),
        "é".into(),
        "a\tb".into(),
    ] {
        match store.save(oauth_server("s", url, Some(&bad)), None) {
            Err(McpError::Invalid(m)) => assert_eq!(
                m, "Client ID must be at most 256 visible characters",
                "{bad:?}"
            ),
            other => panic!("{bad:?}: expected invalid, got {other:?}"),
        }
    }
    assert!(store.servers().is_empty());
    store
        .save(oauth_server("s", url, Some(&"a".repeat(256))), None)
        .unwrap();
    store
        .save(
            oauth_server("t", "https://mcp2.example.com/mcp", None),
            None,
        )
        .unwrap();
    // A stored file with a bad client id is corrupt.
    let file = r#"{"version":4,"servers":[{"name":"s","url":"https://mcp.example.com/mcp","description":"","on":true,"localNetwork":false,"readOnlyAuto":false,"pins":null,"auth":{"kind":"oauth","clientId":""}}]}"#;
    std::fs::write(dir.path().join("mcp.json"), file).unwrap();
    assert!(matches!(McpStore::open(dir.path()), Err(McpError::Io(_))));
}

/// The sign-in's binding: the server URL's origin, `authorization: Bearer `, method `mcp_oauth`.
#[test]
fn oauth_binding() {
    let s = oauth_server("sentry", "https://mcp.sentry.example:8443/v1/mcp", None);
    assert_eq!(
        mcp::binding(&s),
        Some(SecretBinding {
            name: "mcp-sentry".into(),
            origins: vec!["https://mcp.sentry.example:8443".into()],
            auths: vec![AuthSlot {
                user: None,
                header: "authorization".into(),
                prefix: "Bearer ".into(),
            }],
            method: "mcp_oauth".into(),
        })
    );
    assert_eq!(mcp::oauth::MCP_OAUTH_METHOD, "mcp_oauth");
    // A token server's binding is unchanged.
    let t = McpServer {
        auth: Some(mcp::McpAuth::for_header(Some("X-Api-Key"))),
        ..server("docs", "https://mcp.example.com/mcp")
    };
    let b = mcp::binding(&t).unwrap();
    assert_eq!(b.method, "api_key");
    assert_eq!(
        b.auths,
        vec![AuthSlot {
            user: None,
            header: "x-api-key".into(),
            prefix: String::new(),
        }]
    );
}

/// Review Focus 2 (P11): what an edit of a signed-in server keeps. Description and
/// "On my local network" keep the sign-in; a URL, kind or client-id change drops it.
#[test]
fn edits_keep_or_drop_sign_in() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = McpStore::open(dir.path()).unwrap();
    let base = oauth_server("s", "https://mcp.example.com/mcp", Some("abc"));
    store.save(base.clone(), None).unwrap();
    let effect =
        |store: &McpStore, s: McpServer, o: &str| store.prepare(s, Some(o), &[]).unwrap().effect;

    let mut described = base.clone();
    described.description = "Other words".into();
    assert_eq!(effect(&store, described, "s"), mcp::SaveEffect::default());
    let mut local = base.clone();
    local.local_network = true;
    assert_eq!(effect(&store, local, "s"), mcp::SaveEffect::default());

    let mut moved = base.clone();
    moved.url = Some("https://other.example.com/mcp".into());
    let e = effect(&store, moved, "s");
    assert!(e.url_changed && !e.auth_changed, "{e:?}");

    for (what, auth) in [
        (
            "client id",
            Some(mcp::McpAuth::OAuth {
                client_id: Some("xyz".into()),
            }),
        ),
        (
            "client id cleared",
            Some(mcp::McpAuth::OAuth { client_id: None }),
        ),
        ("token", Some(mcp::McpAuth::for_header(None))),
        ("none", None),
    ] {
        let e = effect(
            &store,
            McpServer {
                auth,
                ..base.clone()
            },
            "s",
        );
        assert!(e.auth_changed && !e.url_changed, "{what}: {e:?}");
        assert_eq!(e.removed_auth, what == "none", "{what}");
    }

    // A token server: a header edit is not an auth change (the caller binds the token
    // again); turning it into a sign-in is.
    let token = McpServer {
        auth: Some(mcp::McpAuth::for_header(None)),
        ..server("t", "https://t.example.com/mcp")
    };
    store.save(token.clone(), None).unwrap();
    let header = McpServer {
        auth: Some(mcp::McpAuth::for_header(Some("x-api-key"))),
        ..token.clone()
    };
    assert_eq!(effect(&store, header, "t"), mcp::SaveEffect::default());
    let signs_in = McpServer {
        auth: Some(mcp::McpAuth::OAuth { client_id: None }),
        ..token
    };
    let e = effect(&store, signs_in, "t");
    assert!(e.auth_changed && !e.removed_auth, "{e:?}");
}

/// P11 through Settings: an auth change (here the token removed) is a fresh save, and the
/// server's grants, read-only opt-in and pins go; a description edit keeps them all.
#[tokio::test]
async fn auth_change_clears_read_only_and_grants() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config");
    let app = app(dir.path()).await;
    let mut add = input("docs", "https://mcp.example.com/mcp");
    add.token = Some(TOKEN.into());
    add.auth_kind = "token".into();
    app.save_mcp_server(add).await.unwrap();
    grant_search(&app, "docs").await;
    McpStore::open(&config)
        .unwrap()
        .set_read_only_auto(
            "docs",
            Some(mcp::McpPins {
                tools: [("search".to_string(), [3u8; 32])].into(),
                instructions: None,
            }),
        )
        .unwrap();

    let mut edit = input("docs", "https://mcp.example.com/mcp");
    edit.original_name = Some("docs".into());
    edit.auth_kind = "token".into();
    edit.description = "Other words".into();
    app.save_mcp_server(edit.clone()).await.unwrap();
    let s = McpStore::open(&config)
        .unwrap()
        .get("docs")
        .unwrap()
        .clone();
    assert!(s.read_only_auto && s.pins.is_some(), "{s:?}");
    assert_eq!(mcp_grants(&app).await, ["call /mcp/docs/search"]);
    assert_eq!(mcp_secrets(&app).await.len(), 1);

    edit.clear_token = true;
    edit.auth_kind = "none".into();
    app.save_mcp_server(edit).await.unwrap();
    let s = McpStore::open(&config)
        .unwrap()
        .get("docs")
        .unwrap()
        .clone();
    assert_eq!(s.auth, None);
    assert!(!s.read_only_auto && s.pins.is_none(), "{s:?}");
    assert!(mcp_grants(&app).await.is_empty());
    assert!(mcp_secrets(&app).await.is_empty());
    app.shutdown().await.unwrap();
}

/// An edit of a signing-in server that keeps `oauth` and its client id keeps it signing in,
/// with its grants (carry from Task 2: the sheet now names the kind).
#[tokio::test]
async fn sheet_edit_keeps_sign_in() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config");
    let app = app(dir.path()).await;
    app.save_mcp_server(input("s", "https://mcp.example.com/mcp"))
        .await
        .unwrap();
    let signed = oauth_server("s", "https://mcp.example.com/mcp", Some("abc"));
    McpStore::open(&config)
        .unwrap()
        .save(signed.clone(), Some("s"))
        .unwrap();
    grant_search(&app, "s").await;
    let mut edit = input("s", "https://mcp.example.com/mcp");
    edit.original_name = Some("s".into());
    edit.auth_kind = "oauth".into();
    edit.client_id = Some(" abc ".into());
    edit.description = "Other words".into();
    app.save_mcp_server(edit.clone()).await.unwrap();
    let s = McpStore::open(&config).unwrap().get("s").unwrap().clone();
    assert_eq!(s.auth, signed.auth);
    assert_eq!(s.description, "Other words");
    assert_eq!(mcp_grants(&app).await, ["call /mcp/s/search"]);
    let shown = one(&app, "s").await;
    assert_eq!(
        (shown.auth_kind.as_str(), shown.client_id.as_deref()),
        ("oauth", Some("abc"))
    );
    assert_eq!(
        (shown.state.as_str(), shown.sign_in_need.as_deref()),
        ("sign-in-needed", Some("sign-in"))
    );
    // A token is taken only with `token`; an unknown kind (or `anytype`) is refused.
    let mut with_token = edit.clone();
    with_token.token = Some(TOKEN.into());
    assert_eq!(
        invalid(app.save_mcp_server(with_token).await),
        "A token is saved only with Token authentication"
    );
    for kind in ["anytype", "", "OAuth"] {
        let mut odd = edit.clone();
        odd.auth_kind = kind.into();
        assert_eq!(
            invalid(app.save_mcp_server(odd).await),
            "Choose None, Token or Sign in",
            "{kind:?}"
        );
    }
    app.shutdown().await.unwrap();
}

/// Carry from Task 2: a server that signs in needs an https URL, even "On my local network":
/// discovery reaches only https, and the credential store takes a sign-in only for an https
/// origin.
#[tokio::test]
async fn oauth_needs_https() {
    let dir = tempfile::tempdir().unwrap();
    let app = app(dir.path()).await;
    for local in [false, true] {
        let mut add = input("lan", "http://nas.example/mcp");
        add.auth_kind = "oauth".into();
        add.local_network = local;
        assert_eq!(
            invalid(app.save_mcp_server(add).await),
            "A server you sign in to needs an https URL",
            "local network: {local}"
        );
    }
    assert!(app.mcp_servers().await.unwrap().is_empty());
    let mut store = McpStore::open(&dir.path().join("config")).unwrap();
    let mut lan = oauth_server("lan", "http://nas.example/mcp", None);
    lan.local_network = true;
    assert!(matches!(store.save(lan, None), Err(McpError::Invalid(_))));
    let mut add = input("lan", "https://nas.example/mcp");
    add.auth_kind = "oauth".into();
    add.local_network = true;
    app.save_mcp_server(add).await.unwrap();
    assert_eq!(one(&app, "lan").await.auth_kind, "oauth");
    app.shutdown().await.unwrap();
}

fn anytype(name: &str) -> McpServer {
    McpServer {
        url: None,
        description: mcp::config::ANYTYPE_DESCRIPTION.into(),
        auth: Some(mcp::McpAuth::Anytype {
            package: mcp::ANYTYPE_DEFAULT_PACKAGE.into(),
            tier: mcp::AnytypeTier::Small,
        }),
        ..server(name, "https://unused.example/")
    }
}

#[test]
fn anytype_rules() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = McpStore::open(dir.path()).unwrap();
    let refused = |store: &mut McpStore, s: McpServer| match store.save(s, None) {
        Err(McpError::Invalid(m)) => m,
        other => panic!("expected invalid, got {other:?}"),
    };
    let mut with_url = anytype("anytype");
    with_url.url = Some("https://a.example/mcp".into());
    refused(&mut store, with_url);
    let mut local = anytype("anytype");
    local.local_network = true;
    refused(&mut store, local);
    let mut no_url = server("docs", "https://a.example/mcp");
    no_url.url = None;
    assert_eq!(refused(&mut store, no_url), "Enter an http or https URL");
    for package in ["io..x", "1io.x", "io", &"a".repeat(256)] {
        let mut s = anytype("anytype");
        s.auth = Some(mcp::McpAuth::Anytype {
            package: package.into(),
            tier: mcp::AnytypeTier::Small,
        });
        assert_eq!(
            refused(&mut store, s),
            "Not a valid Android package name",
            "{package}"
        );
    }
    store.save(anytype("anytype"), None).unwrap();
    assert_eq!(
        refused(&mut store, anytype("notes")),
        "Only one Anytype server can be added"
    );
    // An unknown tier or kind is a corrupt file.
    for bad in [
        r#"{"kind":"anytype","package":"io.anytype.app","tier":"tiny"}"#,
        r#"{"kind":"bearer"}"#,
        r#"{"kind":"oauth","clientId":null,"issuer":"https://as.example"}"#,
    ] {
        let file = format!(
            r#"{{"version":4,"servers":[{{"name":"anytype","url":null,"description":"","on":true,"localNetwork":false,"readOnlyAuto":false,"pins":null,"auth":{bad}}}]}}"#
        );
        std::fs::write(dir.path().join("mcp.json"), file).unwrap();
        assert!(
            matches!(McpStore::open(dir.path()), Err(McpError::Io(_))),
            "{bad}"
        );
    }
}

#[test]
fn anytype_skips_url_and_token_rules() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = McpStore::open(dir.path()).unwrap();
    // A plain-http server with no token, and an Anytype entry (no URL, no token) beside it.
    store
        .save(server("plain", "http://a.example/mcp"), None)
        .unwrap();
    store.save(anytype("anytype"), None).unwrap();
    assert_eq!(McpStore::open(dir.path()).unwrap().servers().len(), 2);
}

fn anytype_input(original: Option<&str>, tier: &str, description: &str) -> UiAnytypeServerInput {
    UiAnytypeServerInput {
        original_name: original.map(Into::into),
        name: "anytype".into(),
        description: description.into(),
        on: true,
        package: mcp::ANYTYPE_DEFAULT_PACKAGE.into(),
        tier: tier.into(),
    }
}

/// An Anytype server with a grant, read-only auto-allow and pins.
async fn granted_anytype(app: &App, config: &Path) {
    app.save_anytype_server(anytype_input(None, "small", "Notes"))
        .await
        .unwrap();
    grant_find(app).await;
    let pins = mcp::McpPins {
        tools: [("find".to_string(), [3u8; 32])].into(),
        instructions: None,
    };
    McpStore::open(config)
        .unwrap()
        .set_read_only_auto("anytype", Some(pins))
        .unwrap();
}

async fn grant_find(app: &App) {
    app.grant(GrantSpec {
        verb: pidroid_core::broker::path::Verb::Call,
        path: pidroid_core::broker::path::mcp("anytype", "find").unwrap(),
        matching: pidroid_core::broker::path::Match::Prefix,
        mode: Mode::Allow,
        scope: GrantScope::Always,
        conversation: None,
        label: None,
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn tier_or_package_change_is_fresh() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config");
    let app = app(dir.path()).await;
    granted_anytype(&app, &config).await;
    assert_eq!(mcp_grants(&app).await, ["call /mcp/anytype/find"]);
    let prepared = McpStore::open(&config)
        .unwrap()
        .prepare(
            McpServer {
                auth: Some(mcp::McpAuth::Anytype {
                    package: mcp::ANYTYPE_DEFAULT_PACKAGE.into(),
                    tier: mcp::AnytypeTier::Large,
                }),
                ..McpStore::open(&config)
                    .unwrap()
                    .get("anytype")
                    .unwrap()
                    .clone()
            },
            Some("anytype"),
            &[],
        )
        .unwrap();
    assert!(prepared.effect.auth_changed);
    app.save_anytype_server(anytype_input(Some("anytype"), "large", "Notes"))
        .await
        .unwrap();
    assert!(mcp_grants(&app).await.is_empty(), "the grant is gone");
    let s = McpStore::open(&config)
        .unwrap()
        .get("anytype")
        .unwrap()
        .clone();
    assert!(!s.read_only_auto);
    assert!(s.pins.is_none());
    assert_eq!(
        s.auth,
        Some(mcp::McpAuth::Anytype {
            package: mcp::ANYTYPE_DEFAULT_PACKAGE.into(),
            tier: mcp::AnytypeTier::Large
        })
    );
    // Another package is fresh too.
    granted_again(&app, &config).await;
    let mut other = anytype_input(Some("anytype"), "large", "Notes");
    other.package = "io.anytype.fork".into();
    app.save_anytype_server(other).await.unwrap();
    assert!(mcp_grants(&app).await.is_empty());
    app.shutdown().await.unwrap();
}

async fn granted_again(app: &App, config: &Path) {
    grant_find(app).await;
    let pins = mcp::McpPins {
        tools: [("find".to_string(), [3u8; 32])].into(),
        instructions: None,
    };
    McpStore::open(config)
        .unwrap()
        .set_read_only_auto("anytype", Some(pins))
        .unwrap();
}

#[tokio::test]
async fn description_edit_keeps_everything() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config");
    let app = app(dir.path()).await;
    granted_anytype(&app, &config).await;
    let mut edit = anytype_input(Some("anytype"), "small", "Other words");
    edit.on = false;
    app.save_anytype_server(edit).await.unwrap();
    assert_eq!(mcp_grants(&app).await, ["call /mcp/anytype/find"]);
    let s = McpStore::open(&config)
        .unwrap()
        .get("anytype")
        .unwrap()
        .clone();
    assert_eq!(s.description, "Other words");
    assert!(!s.on);
    assert!(s.read_only_auto);
    assert_eq!(s.pins.unwrap().tools["find"], [3u8; 32]);
    app.shutdown().await.unwrap();
}

#[tokio::test]
async fn http_edit_of_anytype_refused() {
    let dir = tempfile::tempdir().unwrap();
    let app = app(dir.path()).await;
    app.save_anytype_server(anytype_input(None, "small", "Notes"))
        .await
        .unwrap();
    let mut edit = input("anytype", "https://a.example/mcp");
    edit.original_name = Some("anytype".into());
    let e = app.save_mcp_server(edit).await.unwrap_err();
    assert!(
        e.to_string()
            .contains("An Anytype server has no address to edit"),
        "{e}"
    );
    let s = McpStore::open(&dir.path().join("config"))
        .unwrap()
        .get("anytype")
        .unwrap()
        .clone();
    assert_eq!(s.url, None);
    app.shutdown().await.unwrap();
}

/// An MCP sign-in's `meta` (plan Values): the seven keys, `shownHost` (final review M3), and
/// back.
#[test]
fn mcp_meta_round_trip() {
    use mcp::oauth::{McpMeta, Registration};
    let meta = McpMeta {
        issuer: "https://as.example".into(),
        token_endpoint: "https://as.example/token".into(),
        client_id: "abc".into(),
        registration: Registration::Dcr,
        redirect_uri: "http://127.0.0.1:43123/callback".into(),
        resource: "https://mcp.example.com/mcp".into(),
        server_url: "https://mcp.example.com/mcp".into(),
        shown_host: "login.example:8443".into(),
    };
    let map = meta.to_map();
    assert_eq!(
        map.keys().map(String::as_str).collect::<Vec<_>>(),
        [
            "clientId",
            "issuer",
            "redirectUri",
            "registration",
            "resource",
            "serverUrl",
            "shownHost",
            "tokenEndpoint"
        ]
    );
    assert_eq!(map["registration"], "dcr");
    assert_eq!(McpMeta::from_map(&map), Some(meta.clone()));
    for (r, name) in [
        (Registration::Preset, "preset"),
        (Registration::Cimd, "cimd"),
    ] {
        let m = McpMeta {
            registration: r,
            ..meta.clone()
        };
        assert_eq!(m.to_map()["registration"], name);
        assert_eq!(McpMeta::from_map(&m.to_map()), Some(m));
    }
    for key in ["tokenEndpoint", "shownHost"] {
        let mut missing = map.clone();
        missing.remove(key);
        assert_eq!(McpMeta::from_map(&missing), None, "{key}");
    }
    let mut unknown = map;
    unknown.insert("registration".into(), "manual".into());
    assert_eq!(McpMeta::from_map(&unknown), None);
}

fn pins(tools: usize) -> mcp::McpPins {
    mcp::McpPins {
        tools: (0..tools)
            .map(|i| (format!("tool_{i:05}"), [0; 32]))
            .collect(),
        instructions: None,
    }
}

/// A server's tools are all kept and pinned, however many; what bounds the pins is the size
/// of `mcp.json`, and a change past it is refused whole.
#[test]
fn many_tools_are_kept_and_pins_past_the_file_bound_are_refused() {
    let listed = serde_json::json!({"jsonrpc": "2.0", "id": 1, "result": {"tools":
        (0..300).map(|i| serde_json::json!({"name": format!("t{i}"), "inputSchema": {"type": "object"}}))
            .collect::<Vec<_>>()}});
    let tools = mcp::parse_tools_list("application/json", listed.to_string().as_bytes(), &1.into())
        .unwrap();
    let state = mcp::McpState::default();
    state.record_page("docs", tools);
    assert_eq!(state.observed("docs").0.len(), 300);

    let dir = tempfile::tempdir().unwrap();
    let mut store = McpStore::open(dir.path()).unwrap();
    store
        .save(server("docs", "https://docs.test/mcp"), None)
        .unwrap();
    store.set_read_only_auto("docs", Some(pins(300))).unwrap();
    let kept = |dir: &Path| {
        let store = McpStore::open(dir).unwrap();
        store
            .get("docs")
            .unwrap()
            .pins
            .as_ref()
            .unwrap()
            .tools
            .len()
    };
    assert_eq!(kept(dir.path()), 300);
    match store.set_read_only_auto("docs", Some(pins(40_000))) {
        Err(McpError::Invalid(m)) => assert_eq!(
            m,
            "PiDroid can't save this: the MCP server settings would pass 2 MB, mostly the record of \
             tools allowed without asking. Nothing changed. To make room, turn off \"Allow read-only \
             tools without asking\" for a server with many tools."
        ),
        other => panic!("expected an invalid refusal, got {other:?}"),
    }
    assert_eq!(kept(dir.path()), 300);
    assert_eq!(
        store
            .get("docs")
            .unwrap()
            .pins
            .as_ref()
            .unwrap()
            .tools
            .len(),
        300
    );
}
