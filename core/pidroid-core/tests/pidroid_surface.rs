//! `pidroid:surface`: data refreshes of pinned surfaces through the `surface_update` host
//! function, checked against `surface:write`, scoped to a conversation (F12), capped and all
//! or nothing (plan 1d Task 3; Review Focus 4).

use crate::common;

use common::within;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use common::{config_without_key, TEST_KEY};
use pidroid_core::app::{App, AppConfig, AppStatus};
use pidroid_core::broker::capability::Mode;
use pidroid_core::broker::GrantKind;
use pidroid_core::broker::{GrantScope, GrantSpec};
use pidroid_core::runtime::Message;
use pidroid_core::surfaces::{BASIC_CATALOG_V1, MAX_SURFACE_BYTES};
use pidroid_core::ui::api::types::{UiSurface, UiSurfaceInput};
use pidroid_core::waker::RecordingPlatform;
use serde_json::{json, Value};

/// No request reaches it: nothing here makes a model call.
const NO_SERVER: &str = "http://127.0.0.1:9";

/// An app with a running agent (the key stored through the app).
async fn running(dir: &Path) -> Arc<App> {
    let app = App::new(AppConfig::new(
        config_without_key(dir, NO_SERVER),
        RecordingPlatform::new(),
    ));
    let status = within(
        "set key",
        app.set_provider_key(&common::keyed_row().expect("a built-in ships").id, TEST_KEY),
    )
    .await
    .unwrap();
    assert_eq!(status, AppStatus::Running);
    app
}

fn surface(key: &str, conversation: Option<&str>, data: &Value) -> UiSurfaceInput {
    let components = json!([
        {"id": "root", "component": "Column", "children": ["t"]},
        {"id": "t", "component": "Text", "text": {"@path": "/t"}},
    ]);
    UiSurfaceInput {
        catalog_id: BASIC_CATALOG_V1.into(),
        components_json: components.to_string(),
        data_json: data.to_string(),
        surface_key: key.into(),
        // A pin always names its conversation (Task 16); "1" is root.
        conversation_id: conversation.unwrap_or("1").to_owned(),
    }
}

/// One raw `surface_update` host call, as `pidroid:surface` makes it; `Err` is what JS sees.
async fn update(app: &App, args: Value) -> Result<Value, String> {
    let out = app
        .with_agent(async |a| {
            a.debug_host_call("surface_update", Message::json(args.to_string()))
                .await
        })
        .await
        .unwrap()?;
    Ok(serde_json::from_str(&out.json).unwrap())
}

fn assert_code(res: Result<Value, String>, code: &str) {
    match res {
        Err(msg) => assert!(
            msg.starts_with(&format!("{code}:")),
            "expected {code}, got {msg}"
        ),
        Ok(v) => panic!("expected {code}, got Ok({v})"),
    }
}

fn home(app: &App) -> Vec<UiSurface> {
    app.watch_home().borrow().to_vec()
}

fn data_of(app: &App, id: &str) -> Value {
    let home = home(app);
    let s = home.iter().find(|s| s.id == id).expect("pinned");
    serde_json::from_str(&s.data_json).unwrap()
}

#[tokio::test]
async fn update_refreshes_pinned_data() {
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path()).await;
    let id = app
        .pin_surface(surface("weather", None, &json!({"t": 1})))
        .await
        .unwrap();
    let mut rx = app.watch_home();
    rx.borrow_and_update();
    // Through the runtime: `bind("a2ui").update(...)`.
    let out = app
        .with_agent(async |a| {
            a.debug_call(
                "agent",
                "debugSurfaceUpdate",
                &json!(["weather", "/t", 2]).to_string(),
            )
            .await
        })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&out).unwrap(),
        json!({"updated": 1})
    );
    // Published to Home by the store's change watch, not by the caller.
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if rx
                .borrow_and_update()
                .iter()
                .any(|s| s.id == id && s.data_json == r#"{"t":2}"#)
            {
                return;
            }
            rx.changed().await.unwrap();
        }
    })
    .await
    .expect("Home shows the new data within 2 s");
    // A raw host call, with a nested path.
    let out = update(
        &app,
        json!({"ext": "a2ui", "surfaceId": "weather", "path": "/w/speed", "value": 7}),
    )
    .await
    .unwrap();
    assert_eq!(out, json!({"updated": 1}));
    tokio::time::timeout(Duration::from_secs(2), async {
        while data_of(&app, &id) != json!({"t": 2, "w": {"speed": 7}}) {
            rx.changed().await.unwrap();
        }
    })
    .await
    .expect("Home shows the nested update within 2 s");
    let stored = &home(&app)[0];
    assert_eq!(stored.surface_key, "weather");
    assert_eq!(stored.conversation_id.as_deref(), Some("1"));
}

#[tokio::test]
async fn update_scoped_to_conversation() {
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path()).await;
    let a = app
        .pin_surface(surface("main", Some("11"), &json!({"t": 0})))
        .await
        .unwrap();
    let b = app
        .pin_surface(surface("main", Some("12"), &json!({"t": 0})))
        .await
        .unwrap();
    let out = update(
        &app,
        json!({"ext": "a2ui", "conversationId": "11", "surfaceId": "main", "path": "/t", "value": 1}),
    )
    .await
    .unwrap();
    assert_eq!(out, json!({"updated": 1}));
    app.with_agent(async |_| ()).await.unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        let mut rx = app.watch_home();
        while data_of(&app, &a) != json!({"t": 1}) {
            rx.changed().await.unwrap();
        }
    })
    .await
    .expect("A's row changes");
    assert_eq!(data_of(&app, &b), json!({"t": 0}));
    // Another conversation matches nothing; no conversation matches every pin with the key.
    let out = update(
        &app,
        json!({"ext": "a2ui", "conversationId": "13", "surfaceId": "main", "path": "/t", "value": 9}),
    )
    .await
    .unwrap();
    assert_eq!(out, json!({"updated": 0}));
    let out = update(
        &app,
        json!({"ext": "a2ui", "surfaceId": "main", "path": "/t", "value": 5}),
    )
    .await
    .unwrap();
    assert_eq!(out, json!({"updated": 2}));
}

#[tokio::test]
async fn unknown_key_updates_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path()).await;
    app.pin_surface(surface("weather", None, &json!({"t": 1})))
        .await
        .unwrap();
    let before = home(&app);
    let out = update(
        &app,
        json!({"ext": "a2ui", "surfaceId": "nope", "path": "/t", "value": 2}),
    )
    .await
    .unwrap();
    assert_eq!(out, json!({"updated": 0}));
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(home(&app), before);
}

#[tokio::test]
async fn surface_update_over_cap_refused() {
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path()).await;
    let data = json!({"big": "x".repeat(100 * 1024)});
    let id = app
        .pin_surface(surface("weather", None, &data))
        .await
        .unwrap();
    let before = home(&app);
    let stored = before[0].data_json.clone();
    // A 200 KiB value: over the 64 KiB value cap, and the surface would pass its pin cap.
    let res = update(
        &app,
        json!({"ext": "a2ui", "surfaceId": "weather", "path": "/more", "value": "y".repeat(200 * 1024)}),
    )
    .await;
    assert_code(res, "LimitExceeded");
    // Within the value cap, but the surface would pass its pin cap: also refused.
    let fill = MAX_SURFACE_BYTES - stored.len() - before[0].components_json.len();
    for i in 0..3 {
        let res = update(
            &app,
            json!({"ext": "a2ui", "surfaceId": "weather", "path": format!("/f{i}"), "value": "z".repeat(fill / 3 + 1)}),
        )
        .await;
        if i < 2 {
            assert_eq!(res.unwrap(), json!({"updated": 1}));
        } else {
            assert_code(res, "LimitExceeded");
        }
    }
    let after = home(&app);
    let now = &after.iter().find(|s| s.id == id).unwrap().data_json;
    let v: Value = serde_json::from_str(now).unwrap();
    assert!(v.get("more").is_none() && v.get("f2").is_none());
    assert!(now.starts_with(&stored[..stored.len() - 1]));
    // The refused updates left the data byte-identical to the last accepted one.
    let res = update(
        &app,
        json!({"ext": "a2ui", "surfaceId": "weather", "path": "/more", "value": "y".repeat(200 * 1024)}),
    )
    .await;
    assert_code(res, "LimitExceeded");
    assert_eq!(&home(&app)[0].data_json, now);
}

#[tokio::test]
async fn surface_update_bad_pointer_refused() {
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path()).await;
    app.pin_surface(surface("weather", None, &json!({"t": 1})))
        .await
        .unwrap();
    let before = home(&app);
    for (path, value) in [
        ("t", json!(2)),
        ("/", json!([1, 2])),
        ("/t/x", json!(2)),
        ("", json!(2)),
        ("/a~2", json!(2)),
    ] {
        let res = update(
            &app,
            json!({"ext": "a2ui", "surfaceId": "weather", "path": path, "value": value}),
        )
        .await;
        assert_code(res, "invalid");
    }
    // Pointers too long, with too many segments, or nesting too deep with their value
    // (Review: a deep `walk` could overflow the stack or store data serde cannot read back).
    let mut deep = json!(1);
    for _ in 0..40 {
        deep = json!([deep]);
    }
    let started = std::time::Instant::now();
    for (path, value) in [
        ("/a".repeat(512 * 1024), json!(1)),
        ("/a".repeat(33), json!(1)),
        ("/a".repeat(30), deep),
    ] {
        let res = update(
            &app,
            json!({"ext": "a2ui", "surfaceId": "weather", "path": path, "value": value}),
        )
        .await;
        assert_code(res, "invalid");
    }
    assert!(started.elapsed() < Duration::from_secs(5));
    // A bad surface id or conversation id, or no value, is refused too.
    for args in [
        json!({"ext": "a2ui", "surfaceId": "no spaces", "path": "/t", "value": 2}),
        json!({"ext": "a2ui", "surfaceId": "", "path": "/t", "value": 2}),
        json!({"ext": "a2ui", "surfaceId": "weather", "conversationId": "../x", "path": "/t", "value": 2}),
        json!({"ext": "a2ui", "surfaceId": "weather", "path": "/t"}),
    ] {
        let res = update(&app, args.clone()).await;
        assert!(
            res.as_ref()
                .is_err_and(|e| e.starts_with("invalid:") || e.starts_with("BadHandle:")),
            "{args}: {res:?}"
        );
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(home(&app), before);
}

#[tokio::test]
async fn surface_write_denied() {
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path()).await;
    app.pin_surface(surface("weather", None, &json!({"t": 1})))
        .await
        .unwrap();
    let before = home(&app);
    app.with_agent(async |a| {
        a.grants()
            .set(GrantSpec {
                verb: pidroid_core::broker::path::Verb::Write,
                path: pidroid_core::broker::path::surfaces(),
                matching: pidroid_core::broker::path::Match::Prefix,
                kind: GrantKind::Plain,
                mode: Mode::Deny,
                scope: GrantScope::Always,
                conversation: None,
                label: None,
            })
            .unwrap();
    })
    .await
    .unwrap();
    let res = update(
        &app,
        json!({"ext": "a2ui", "surfaceId": "weather", "path": "/t", "value": 2}),
    )
    .await;
    assert_code(res, "CapabilityDenied");
    assert_eq!(home(&app), before);
}

// Host function `surface_apply` (Task 4): `render_ui`'s updates reach the pins of its
// conversation, for the a2ui built-in only.

/// One raw `surface_apply` host call, as `pidroid:surface` `apply()` makes it.
async fn apply(app: &App, args: Value) -> Result<Value, String> {
    let out = app
        .with_agent(async |a| {
            a.debug_host_call("surface_apply", Message::json(args.to_string()))
                .await
        })
        .await
        .unwrap()?;
    Ok(serde_json::from_str(&out.json).unwrap())
}

fn set_t(value: Value) -> Value {
    json!([{"version": "1.0", "updateDataModel": {"surfaceId": "weather", "path": "/t", "value": value}}])
}

#[tokio::test]
async fn surface_apply_updates_pins_of_its_conversation() {
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path()).await;
    let a = app
        .pin_surface(surface("weather", Some("2"), &json!({"t": 1})))
        .await
        .unwrap();
    let b = app
        .pin_surface(surface("weather", Some("3"), &json!({"t": 1})))
        .await
        .unwrap();
    // Through the runtime: `bind("a2ui").apply(...)`.
    let out = app
        .with_agent(async |agent| {
            agent
                .debug_call(
                    "agent",
                    "debugSurfaceApply",
                    &json!([set_t(json!(2)), {"conversationId": "2"}]).to_string(),
                )
                .await
        })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&out).unwrap(),
        json!({"updated": 1})
    );
    let mut rx = app.watch_home();
    tokio::time::timeout(
        Duration::from_secs(2),
        rx.wait_for(|h| h.iter().any(|s| s.id == a && s.data_json == r#"{"t":2}"#)),
    )
    .await
    .expect("Home shows the new data within 2 s")
    .unwrap();
    assert_eq!(data_of(&app, &b), json!({"t": 1}));
}

#[tokio::test]
async fn surface_apply_only_for_a2ui() {
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path()).await;
    app.pin_surface(surface("weather", Some("2"), &json!({"t": 1})))
        .await
        .unwrap();
    let before = home(&app);
    for ext in ["device", "web-fetch"] {
        let res = apply(
            &app,
            json!({"ext": ext, "conversationId": "2", "messages": set_t(json!(2))}),
        )
        .await;
        assert_eq!(
            res,
            Err("CapabilityDenied: surface_apply is only for the a2ui built-in".into()),
            "{ext}"
        );
    }
    let res = apply(
        &app,
        json!({"ext": "nope", "conversationId": "2", "messages": set_t(json!(2))}),
    )
    .await;
    assert_code(res, "BadHandle");
    assert_eq!(home(&app), before);
}

#[tokio::test]
async fn surface_apply_over_cap_refused() {
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path()).await;
    app.pin_surface(surface("weather", Some("2"), &json!({"t": 1})))
        .await
        .unwrap();
    let before = home(&app);
    let big = set_t(json!("x".repeat(64 * 1024)));
    let res = apply(
        &app,
        json!({"ext": "a2ui", "conversationId": "2", "messages": big}),
    )
    .await;
    assert_code(res, "LimitExceeded");
    // A bad message: nothing changes.
    let bad = json!([
        {"version": "1.0", "updateDataModel": {"surfaceId": "weather", "path": "/t", "value": 2}},
        {"version": "1.0", "updateComponents": {"surfaceId": "weather", "components": [{"id": "x"}]}},
    ]);
    let res = apply(
        &app,
        json!({"ext": "a2ui", "conversationId": "2", "messages": bad}),
    )
    .await;
    assert_code(res, "invalid");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(home(&app), before);
}

#[tokio::test]
async fn surface_apply_denied() {
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path()).await;
    app.pin_surface(surface("weather", Some("2"), &json!({"t": 1})))
        .await
        .unwrap();
    let before = home(&app);
    app.with_agent(async |a| {
        a.grants()
            .set(GrantSpec {
                verb: pidroid_core::broker::path::Verb::Write,
                path: pidroid_core::broker::path::surfaces(),
                matching: pidroid_core::broker::path::Match::Prefix,
                kind: GrantKind::Plain,
                mode: Mode::Deny,
                scope: GrantScope::Always,
                conversation: None,
                label: None,
            })
            .unwrap();
    })
    .await
    .unwrap();
    let res = apply(
        &app,
        json!({"ext": "a2ui", "conversationId": "2", "messages": set_t(json!(2))}),
    )
    .await;
    assert_code(res, "CapabilityDenied");
    assert_eq!(home(&app), before);
}
