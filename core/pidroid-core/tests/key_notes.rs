//! A `net:` card and a `net:` grant row name the saved keys requests to their origin can use
//! (plan 2g Task 6; spec C22 and its Copy row). Rust writes the names and the line; provider
//! keys never ride a card, so `provider-*` names are never listed; values never appear.
//!
//! Each card is filed by a raw `fetch_open` of a live tool call, as an extension's `fetch`
//! would, to `https://svc.test` (rewritten to a loopback origin nothing listens on: every card
//! is denied, so no request is sent).

use crate::common;

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use common::{gate, test_config, within};
use pidroid_core::agent::Agent;
use pidroid_core::app::{App, AppConfig, AppStatus};
use pidroid_core::broker::capability::Mode;
use pidroid_core::broker::GrantKind;
use pidroid_core::broker::{ApprovalAnswer, GrantScope, GrantSpec};
use pidroid_core::egress::{AuthSlot, SecretBinding};
use pidroid_core::providers::custom::{CustomModel, CustomProvider};
use pidroid_core::runtime::Message;
use pidroid_core::ui::api::types::{UiApproval, UiGrant, UiNotice};
use pidroid_core::waker::RecordingPlatform;
use serde_json::{json, Value};
use zeroize::Zeroizing;

/// A loopback origin nothing listens on.
const NO_SERVER: &str = "http://127.0.0.1:9";
const ORIGIN: &str = "https://svc.test";
const OTHER: &str = "https://other.test";
/// A test token, never a real one.
const TOKEN: &str = "test-token";

const ONE_KEY: &str = "Requests here can use your saved key svc-token.";

/// An app over `dir`, running, with [`ORIGIN`] and [`OTHER`] rewritten to [`NO_SERVER`].
async fn running(dir: &Path) -> Arc<App> {
    let mut cfg = test_config(dir, NO_SERVER);
    cfg.origin_rewrites.push((ORIGIN.into(), NO_SERVER.into()));
    cfg.origin_rewrites.push((OTHER.into(), NO_SERVER.into()));
    cfg.debug_mcp_off = true;
    let app = App::new(AppConfig::new(cfg, RecordingPlatform::new()));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    app
}

fn binding(name: &str, origin: &str) -> SecretBinding {
    SecretBinding {
        name: name.into(),
        origins: vec![origin.into()],
        auths: vec![AuthSlot {
            user: None,
            header: "authorization".into(),
            prefix: "Bearer ".into(),
        }],
        method: "api_key".into(),
    }
}

/// Saves secret `name` bound to `origin`, as Settings → Secrets (or an MCP server's key) would.
async fn save_secret(app: &App, name: &str, origin: &str) {
    app.with_agent(async |a| a.secrets().set(binding(name, origin), TOKEN))
        .await
        .unwrap()
        .unwrap();
}

async fn remove_secret(app: &App, name: &str) {
    app.with_agent(async |a| a.secrets().remove(name))
        .await
        .unwrap()
        .unwrap();
}

/// The lease token of a live tool call `task` that declared nothing.
async fn live_call(agent: &Agent, task: &str) -> String {
    let v = gate(agent, task, json!([])).await;
    assert_eq!(v["verdict"], "allow", "{v}");
    v["lease"].as_str().unwrap().to_string()
}

/// A raw `fetch_open` of `GET url` naming live call `call`: what JS sees.
async fn fetch_open(agent: &Agent, url: &str, call: &str) -> Result<Value, String> {
    let args = json!({"method": "GET", "url": url, "headers": [], "body": null, "call": call});
    let r = agent
        .debug_host_call("fetch_open", Message::json(args.to_string()))
        .await?;
    Ok(serde_json::from_str(&r.json).unwrap())
}

/// The Inbox's first card, once there is one.
async fn inbox_card(app: &App) -> UiApproval {
    let mut rx = app.watch_inbox();
    let inbox = within("a card", rx.wait_for(|i| !i.approvals.is_empty()))
        .await
        .unwrap()
        .clone();
    inbox.approvals[0].clone()
}

/// Files the `net:` card of a fetch of `GET url` by a new live tool call (a task's denied
/// request is denied again without a card), runs `look` on the card (as the Inbox shows it)
/// while the fetch waits, then denies the card. Returns what `look` returned.
async fn with_card<T>(app: &Arc<App>, url: &str, look: impl AsyncFnOnce(UiApproval) -> T) -> T {
    static TASKS: AtomicUsize = AtomicUsize::new(0);
    let task = format!("t{}", TASKS.fetch_add(1, Ordering::Relaxed));
    app.with_agent(async |a| {
        let k = live_call(a, &task).await;
        let (res, out) = tokio::join!(fetch_open(a, url, &k), async {
            let card = inbox_card(app).await;
            assert!(card.what.contains("svc.test"), "{}", card.what);
            let out = look(card.clone()).await;
            app.answer_approval(&card.id, ApprovalAnswer::Deny(GrantScope::Once))
                .await
                .unwrap();
            out
        });
        let m = res.unwrap_err();
        assert!(m.starts_with("CapabilityDenied:"), "{m}");
        out
    })
    .await
    .unwrap()
}

/// The card of a fetch of `GET url`, as the Inbox showed it.
async fn card(app: &Arc<App>, url: &str) -> UiApproval {
    with_card(app, url, async |c| c).await
}

async fn grant(app: &App, origin: &str, mode: Mode) -> i64 {
    app.with_agent(async |a| common::set_origin(&a.grants(), origin, mode, GrantScope::Always))
        .await
        .unwrap()
        .unwrap()
}

async fn grant_row(app: &App, id: i64) -> UiGrant {
    app.grants()
        .await
        .unwrap()
        .into_iter()
        .find(|g| g.id == id)
        .unwrap_or_else(|| panic!("no grant {id}"))
}

#[tokio::test]
async fn net_card_without_binding_has_no_note() {
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path()).await;
    // A key on another origin is not this card's.
    save_secret(&app, "other-token", OTHER).await;
    let c = card(&app, &format!("{ORIGIN}/a")).await;
    assert!(c.uses_keys.is_empty(), "{:?}", c.uses_keys);
    assert_eq!(c.keys_note, None);
}

#[tokio::test]
async fn net_card_one_binding() {
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path()).await;
    save_secret(&app, "svc-token", ORIGIN).await;
    let c = card(&app, &format!("{ORIGIN}/a")).await;
    assert_eq!(c.uses_keys, ["svc-token"]);
    assert_eq!(c.keys_note.as_deref(), Some(ONE_KEY));
    // Names only, never a value.
    assert!(!format!("{c:?}").contains(TOKEN));
}

#[tokio::test]
async fn net_card_two_bindings_sorted() {
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path()).await;
    save_secret(&app, "svc-token", ORIGIN).await;
    // An MCP server's key on the same origin.
    save_secret(&app, "mcp-docs", ORIGIN).await;
    let c = card(&app, &format!("{ORIGIN}/a")).await;
    assert_eq!(c.uses_keys, ["mcp-docs", "svc-token"]);
    assert_eq!(
        c.keys_note.as_deref(),
        Some("Requests here can use your saved keys mcp-docs, svc-token.")
    );
}

#[tokio::test]
async fn provider_binding_never_listed() {
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path()).await;
    let svc = CustomProvider {
        name: "svc".into(),
        base_url: format!("{ORIGIN}/v1"),
        local_network: false,
        key: true,
        models: vec![CustomModel {
            id: "m".into(),
            name: None,
            context_window: None,
            input: None,
        }],
    };
    app.save_custom_provider(svc, None, Some(Zeroizing::new("test-key".into())))
        .await
        .unwrap();
    let names: Vec<String> = app
        .secrets()
        .await
        .unwrap()
        .into_iter()
        .map(|s| s.name)
        .collect();
    assert!(
        names.contains(&"provider-custom-svc".to_string()),
        "{names:?}"
    );
    // Outside the provider's prefix: a `net:` card, which never lists the provider's key.
    let c = card(&app, &format!("{ORIGIN}/other")).await;
    assert!(c.uses_keys.is_empty(), "{:?}", c.uses_keys);
    assert_eq!(c.keys_note, None);
    // With a user secret on the origin too, only that one is listed.
    save_secret(&app, "svc-token", ORIGIN).await;
    let c = card(&app, &format!("{ORIGIN}/other")).await;
    assert_eq!(c.uses_keys, ["svc-token"]);
    assert_eq!(c.keys_note.as_deref(), Some(ONE_KEY));
}

#[tokio::test]
async fn name_cleaned() {
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path()).await;
    // The store refuses such a name; the hook puts it straight into the live bindings.
    app.with_agent(async |a| {
        a.debug_put_egress_binding(binding("svc\u{202E}token", ORIGIN), TOKEN)
    })
    .await
    .unwrap();
    let c = card(&app, &format!("{ORIGIN}/a")).await;
    assert_eq!(c.uses_keys, ["svc\u{FFFD}token"]);
    assert_eq!(
        c.keys_note.as_deref(),
        Some("Requests here can use your saved key svc\u{FFFD}token.")
    );
}

#[tokio::test]
async fn card_note_fixed_at_creation() {
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path()).await;
    save_secret(&app, "svc-token", ORIGIN).await;
    let (shown, after) = with_card(&app, &format!("{ORIGIN}/a"), async |c| {
        remove_secret(&app, "svc-token").await;
        let after = app
            .with_agent(async |a| a.approvals().pending().unwrap())
            .await
            .unwrap();
        (c, after)
    })
    .await;
    assert_eq!(shown.uses_keys, ["svc-token"]);
    let [p] = &after[..] else { panic!("{after:?}") };
    assert_eq!(p.id.0, shown.id);
    assert_eq!(p.uses_keys, ["svc-token"]);
}

#[tokio::test]
async fn grant_row_follows_bindings() {
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path()).await;
    save_secret(&app, "svc-token", ORIGIN).await;
    let id = grant(&app, ORIGIN, Mode::Allow).await;
    let row = grant_row(&app, id).await;
    assert_eq!(row.uses_keys, ["svc-token"]);
    assert_eq!(row.keys_note.as_deref(), Some(ONE_KEY));
    remove_secret(&app, "svc-token").await;
    let row = grant_row(&app, id).await;
    assert!(row.uses_keys.is_empty(), "{:?}", row.uses_keys);
    assert_eq!(row.keys_note, None);
}

#[tokio::test]
async fn grant_any_lists_every_non_provider_key() {
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path()).await;
    let svc = CustomProvider {
        name: "svc".into(),
        base_url: format!("{ORIGIN}/v1"),
        local_network: false,
        key: true,
        models: Vec::new(),
    };
    app.save_custom_provider(svc, None, Some(Zeroizing::new("test-key".into())))
        .await
        .unwrap();
    save_secret(&app, "svc-token", ORIGIN).await;
    save_secret(&app, "mcp-docs", ORIGIN).await;
    save_secret(&app, "other-token", OTHER).await;
    let any = grant(&app, ORIGIN, Mode::Allow).await;
    let row = grant_row(&app, any).await;
    assert_eq!(row.uses_keys, ["mcp-docs", "svc-token"]);
    assert_eq!(
        row.keys_note.as_deref(),
        Some("Requests here can use your saved keys mcp-docs, svc-token.")
    );
    // A deny lets no request use a key.
    let deny = grant(&app, OTHER, Mode::Deny).await;
    let row = grant_row(&app, deny).await;
    assert!(row.uses_keys.is_empty(), "{:?}", row.uses_keys);
    assert_eq!(row.keys_note, None);
    // A grant of another capability names no key.
    let fs = app
        .with_agent(async |a| {
            a.grants().set(GrantSpec {
                verb: pidroid_core::broker::path::Verb::Write,
                path: pidroid_core::broker::path::surfaces(),
                matching: pidroid_core::broker::path::Match::Prefix,
                kind: GrantKind::Plain,
                mode: Mode::Allow,
                scope: GrantScope::Always,
                conversation: None,
                label: None,
            })
        })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(grant_row(&app, fs).await.keys_note, None);
}

#[tokio::test]
async fn non_net_cards_have_no_note() {
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path()).await;
    save_secret(&app, "svc-token", ORIGIN).await;
    let asked = app
        .with_agent(async |a| {
            gate(
                a,
                "t1",
                json!([{"verb": "write", "path": "/fs/files/a.md"}]),
            )
            .await
        })
        .await
        .unwrap();
    assert_eq!(asked["verdict"], "ask", "{asked}");
    let c = inbox_card(&app).await;
    assert!(c.what.contains("/files/a.md"), "{}", c.what);
    assert!(c.uses_keys.is_empty(), "{:?}", c.uses_keys);
    assert_eq!(c.keys_note, None);
}

/// The Inbox's first notice with a key note, once there is one (`note`: whether to wait for a
/// note or for none).
async fn inbox_notice(app: &App, note: bool) -> UiNotice {
    let mut rx = app.watch_inbox();
    let inbox = within(
        "a notice",
        rx.wait_for(|i| {
            i.notices
                .iter()
                .any(|n| n.kind == "CapabilityRequired" && n.keys_note.is_some() == note)
        }),
    )
    .await
    .unwrap()
    .clone();
    inbox
        .notices
        .iter()
        .find(|n| n.kind == "CapabilityRequired")
        .unwrap()
        .clone()
}

/// A `net:` request refused for want of a chat leaves a notice that offers the grant: it names
/// the user's key on the origin (never the provider's), and follows the bindings.
#[tokio::test]
async fn net_notice_names_keys_and_follows_bindings() {
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path()).await;
    let svc = CustomProvider {
        name: "svc".into(),
        base_url: format!("{ORIGIN}/v1"),
        local_network: false,
        key: true,
        models: Vec::new(),
    };
    app.save_custom_provider(svc, None, Some(Zeroizing::new("test-key".into())))
        .await
        .unwrap();
    save_secret(&app, "svc-token", ORIGIN).await;
    let refused = app
        .with_agent(async |a| {
            let args = json!({"method": "GET", "url": format!("{ORIGIN}/a"), "headers": [],
                              "body": null});
            a.debug_host_call("fetch_open", Message::json(args.to_string()))
                .await
        })
        .await
        .unwrap();
    let m = refused.unwrap_err();
    assert!(m.starts_with("CapabilityRequired:"), "{m}");
    let n = inbox_notice(&app, true).await;
    assert!(
        n.request
            .as_deref()
            .is_some_and(|c| c.starts_with("read /net/")),
        "{n:?}"
    );
    assert_eq!(n.uses_keys, ["svc-token"]);
    assert_eq!(n.keys_note.as_deref(), Some(ONE_KEY));
    // The key removed: the Inbox is read again and the note goes.
    remove_secret(&app, "svc-token").await;
    let n = inbox_notice(&app, false).await;
    assert!(n.uses_keys.is_empty(), "{:?}", n.uses_keys);
}
