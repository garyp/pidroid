//! `surfaces.db`, Home read before the agent starts, and trusted pin/unpin (plan 1c Task 2).

mod common;

use std::future::Future;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use common::{config_without_key, test_config, TEST_KEY};
use pidroid_core::app::{App, AppConfig, AppError, AppStatus};
use pidroid_core::surfaces::{
    read_home, StoredSurface, SurfaceError, SurfaceInput, SurfaceStore, BASIC_CATALOG_V1,
    MAX_SURFACES, MAX_SURFACE_BYTES, SURFACES_DB,
};
use pidroid_core::ui::api::types::UiSurfaceInput;
use pidroid_core::waker::RecordingPlatform;
use serde_json::{json, Value};

/// No request reaches it: nothing here makes a model call.
const NO_SERVER: &str = "http://127.0.0.1:9";

async fn within<T>(what: &str, f: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(60), f)
        .await
        .unwrap_or_else(|_| panic!("{what} did not finish within 60 s"))
}

fn app(dir: &Path) -> Arc<App> {
    App::new(AppConfig::new(
        config_without_key(dir, NO_SERVER),
        RecordingPlatform::new(),
    ))
}

/// An app with a running agent (the key stored through the app).
async fn running(dir: &Path) -> Arc<App> {
    let app = app(dir);
    let status = within("set key", app.set_provider_key(TEST_KEY))
        .await
        .unwrap();
    assert_eq!(status, AppStatus::Running);
    app
}

fn surface(text: &str) -> UiSurfaceInput {
    let components = serde_json::json!([
        {"id": "root", "component": "Column", "children": ["t"]},
        {"id": "t", "component": "Text", "text": text},
    ]);
    UiSurfaceInput {
        catalog_id: BASIC_CATALOG_V1.into(),
        components_json: components.to_string(),
        data_json: r#"{"n":1}"#.into(),
        surface_key: "main".into(),
        conversation_id: "1".into(),
    }
}

fn home_ids(app: &App) -> Vec<String> {
    app.watch_home()
        .borrow()
        .iter()
        .map(|s| s.id.clone())
        .collect()
}

#[tokio::test]
async fn home_before_boot() {
    let dir = tempfile::tempdir().unwrap();
    let first = running(dir.path()).await;
    let a = first.pin_surface(surface("a")).await.unwrap();
    let b = first.pin_surface(surface("b")).await.unwrap();
    assert!(a.starts_with("srf_") && a.len() == 20, "{a}");
    assert_ne!(a, b);
    assert_eq!(home_ids(&first), [a.clone(), b.clone()]);
    within("shutdown", first.shutdown()).await.unwrap();
    drop(first);

    let second = app(dir.path());
    assert_eq!(second.start(true).await, AppStatus::Paused);
    let home = second.watch_home().borrow().clone();
    assert_eq!(home.len(), 2);
    assert_eq!((home[0].id.as_str(), home[1].id.as_str()), (&*a, &*b));
    let want = surface("a");
    assert_eq!(home[0].catalog_id, want.catalog_id);
    assert_eq!(home[0].components_json, want.components_json);
    assert_eq!(home[0].data_json, want.data_json);
}

#[tokio::test]
async fn missing_db_is_empty_home() {
    let dir = tempfile::tempdir().unwrap();
    let app = app(dir.path());
    assert_eq!(app.start(true).await, AppStatus::Paused);
    assert!(app.watch_home().borrow().is_empty());
    assert!(!dir.path().join("db").join(SURFACES_DB).exists());
}

/// Components `[{"id":"root","component":"Text","text":"<pad>"}]` sized so that they and
/// `data_json` total `total` bytes.
fn sized_components(total: usize, data_json: &str) -> String {
    let frame = r#"[{"id":"root","component":"Text","text":""}]"#.len();
    let s = format!(
        r#"[{{"id":"root","component":"Text","text":"{}"}}]"#,
        "x".repeat(total - data_json.len() - frame)
    );
    assert_eq!(s.len() + data_json.len(), total);
    s
}

#[tokio::test]
async fn pin_checks() {
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path()).await;
    let with = |f: &dyn Fn(&mut UiSurfaceInput)| {
        let mut s = surface("ok");
        f(&mut s);
        s
    };
    let comps = |c: &'static str| with(&move |s| s.components_json = c.into());
    let data = |d: &'static str| with(&move |s| s.data_json = d.into());
    let big = sized_components(MAX_SURFACE_BYTES + 1, &surface("ok").data_json);
    let cases: Vec<(&str, UiSurfaceInput, &str)> = vec![
        (
            "other catalog",
            with(&|s| s.catalog_id = "https://example.com/catalog.json".into()),
            "is not the basic catalog",
        ),
        (
            "no root",
            comps(r#"[{"id":"a","component":"Text","text":"a"}]"#),
            r#"no component has id "root""#,
        ),
        (
            "duplicate ids",
            comps(
                r#"[{"id":"root","component":"Column","children":[]},{"id":"root","component":"Text","text":"a"}]"#,
            ),
            r#"duplicate component id "root""#,
        ),
        (
            "no component",
            comps(r#"[{"id":"root","text":"hi"}]"#),
            "has no string component",
        ),
        (
            "no id",
            comps(r#"[{"component":"Text"}]"#),
            "component 0 has no string id",
        ),
        (
            "components an object",
            comps(r#"{"id":"root","component":"Text"}"#),
            "components is not a JSON array",
        ),
        (
            "components not JSON",
            comps("[{"),
            "components is not a JSON array",
        ),
        (
            "entry not an object",
            comps(r#"[{"id":"root","component":"Text","text":"a"}, "x"]"#),
            "component 1 is not an object",
        ),
        ("data an array", data("[]"), "data is not a JSON object"),
        ("data not JSON", data("{"), "data is not a JSON object"),
        (
            "bad surface key",
            with(&|s| s.surface_key = "no spaces".into()),
            "surface key",
        ),
        (
            "empty surface key",
            with(&|s| s.surface_key = String::new()),
            "surface key",
        ),
        (
            "bad conversation id",
            with(&|s| s.conversation_id = "../x".into()),
            "conversation id",
        ),
        (
            "no conversation",
            with(&|s| s.conversation_id = String::new()),
            "conversation id",
        ),
        (
            "too big",
            with(&|s| s.components_json = big.clone()),
            "bytes of components and data",
        ),
    ];
    for (what, s, reason) in cases {
        match app.pin_surface(s).await {
            Err(AppError::Surface(SurfaceError::Invalid(why))) => {
                assert!(why.contains(reason), "{what}: {why}")
            }
            res => panic!("{what}: {res:?}"),
        }
    }
    assert!(app.watch_home().borrow().is_empty());
    let id = app.pin_surface(surface("ok")).await.unwrap();
    let exact = with(&|s| s.components_json = sized_components(MAX_SURFACE_BYTES, &s.data_json));
    let exact_id = app.pin_surface(exact).await.unwrap();
    assert_eq!(home_ids(&app), [id, exact_id]);
}

#[tokio::test]
async fn pin_keeps_key_and_conversation() {
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path()).await;
    let mut a = surface("a");
    a.surface_key = "weather_2-x".into();
    a.conversation_id = "7".into();
    let a_id = app.pin_surface(a).await.unwrap();
    let b_id = app.pin_surface(surface("b")).await.unwrap();
    let home = app.watch_home().borrow().clone();
    assert_eq!(home[0].id, a_id);
    assert_eq!(home[0].surface_key, "weather_2-x");
    assert_eq!(home[0].conversation_id.as_deref(), Some("7"));
    assert_eq!(home[1].id, b_id);
    assert_eq!(home[1].surface_key, "main");
    assert_eq!(home[1].conversation_id.as_deref(), Some("1"));
    // Read back from the file, before any agent starts.
    within("shutdown", app.shutdown()).await.unwrap();
    let rows = read_home(&dir.path().join("db")).unwrap();
    assert_eq!(rows[0].surface_key, "weather_2-x");
    assert_eq!(rows[0].conversation_id.as_deref(), Some("7"));
    assert_eq!(rows[1].conversation_id.as_deref(), Some("1"));
}

#[tokio::test]
async fn fifty_surfaces_max() {
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path()).await;
    for i in 0..MAX_SURFACES {
        app.pin_surface(surface(&i.to_string())).await.unwrap();
    }
    let res = app.pin_surface(surface("one more")).await;
    assert!(
        matches!(res, Err(AppError::Surface(SurfaceError::Full))),
        "{res:?}"
    );
    assert!(res.unwrap_err().to_string().starts_with("LimitExceeded"));
    assert_eq!(app.watch_home().borrow().len(), MAX_SURFACES);
}

#[tokio::test]
async fn unpin_publishes() {
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path()).await;
    let a = app.pin_surface(surface("a")).await.unwrap();
    let b = app.pin_surface(surface("b")).await.unwrap();
    let mut home = app.watch_home();
    home.borrow_and_update();
    app.unpin_surface(&a).await.unwrap();
    assert!(home.has_changed().unwrap());
    assert_eq!(home_ids(&app), [b]);
    let res = app.unpin_surface("srf_nope").await;
    assert!(
        matches!(res, Err(AppError::Surface(SurfaceError::NotFound(_)))),
        "{res:?}"
    );
}

#[tokio::test]
async fn pin_needs_a_running_agent() {
    let dir = tempfile::tempdir().unwrap();
    let app = app(dir.path());
    app.start(true).await;
    let res = app.pin_surface(surface("a")).await;
    assert!(matches!(res, Err(AppError::NotRunning(_))), "{res:?}");
}

#[tokio::test]
async fn old_version_refused() {
    let dir = tempfile::tempdir().unwrap();
    // M4: with no key, the start would stop at `MissingKey` before opening any store.
    let cfg = test_config(dir.path(), NO_SERVER);
    let db = dir.path().join("db");
    std::fs::create_dir_all(&db).unwrap();
    rusqlite::Connection::open(db.join(SURFACES_DB))
        .unwrap()
        .pragma_update(None, "user_version", 1)
        .unwrap();
    let app = App::new(AppConfig::new(cfg, RecordingPlatform::new()));
    let status = within("start", app.start(false)).await;
    match status {
        AppStatus::Failed(text) => {
            assert!(text.contains("delete the data directory"), "{text}");
            assert!(text.contains("version 2"), "{text}");
            assert!(text.contains("version 1"), "{text}");
        }
        other => panic!("expected Failed, got {other:?}"),
    }
    assert!(app.watch_home().borrow().is_empty());
}

#[tokio::test]
async fn version_zero_is_empty_home() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("db");
    std::fs::create_dir_all(&db).unwrap();
    rusqlite::Connection::open(db.join(SURFACES_DB))
        .unwrap()
        .execute_batch("CREATE TABLE t(x);")
        .unwrap();
    assert!(read_home(&db).unwrap().is_empty());
    let app = app(dir.path());
    app.start(true).await;
    assert!(app.watch_home().borrow().is_empty());
}

/// Rows written behind the store's back (a restored archive, say) are read defensively: at
/// most [`MAX_SURFACES`], oversized ones skipped.
#[test]
fn read_home_is_bounded() {
    let dir = tempfile::tempdir().unwrap();
    drop(SurfaceStore::open(dir.path()).unwrap());
    let c = rusqlite::Connection::open(dir.path().join(SURFACES_DB)).unwrap();
    let big = "x".repeat(MAX_SURFACE_BYTES);
    c.execute(
        "INSERT INTO surfaces VALUES ('srf_big', 0, 'c', ?1, '{}', 0, 'k', NULL)",
        [&big],
    )
    .unwrap();
    for i in 1..=MAX_SURFACES + 5 {
        c.execute(
            "INSERT INTO surfaces VALUES (?1, ?2, 'c', '[]', '{}', 0, 'k', NULL)",
            rusqlite::params![format!("srf_{i}"), i as i64],
        )
        .unwrap();
    }
    let home = read_home(dir.path()).unwrap();
    assert_eq!(home.len(), MAX_SURFACES);
    assert_eq!(home[0].id, "srf_1");
    assert!(home.iter().all(|s| s.id != "srf_big"));
}

// `SurfaceStore::apply_messages` (Task 4): `render_ui`'s messages reach the pins of their
// conversation's surface, all or nothing.

/// A tracker pinned from conversation `conversation`: a `List` over `/tasks`, two tasks.
fn tracker(conversation: &str) -> SurfaceInput {
    SurfaceInput {
        catalog_id: BASIC_CATALOG_V1.into(),
        components_json: json!([
            {"id": "root", "component": "Column", "children": ["title", "list"]},
            {"id": "title", "component": "Text", "text": "Tasks"},
            {"id": "list", "component": "List", "children": {"path": "/tasks", "componentId": "row"}},
            {"id": "row", "component": "Text", "text": {"@path": "title"}},
        ])
        .to_string(),
        data_json: json!({"tasks": [{"title": "One", "done": false}]}).to_string(),
        surface_key: "tracker".into(),
        conversation_id: Some(conversation.into()),
    }
}

/// A store over a fresh directory with `pins` pinned; their ids.
fn store_with(pins: &[SurfaceInput]) -> (tempfile::TempDir, SurfaceStore, Vec<String>) {
    let dir = tempfile::tempdir().unwrap();
    let store = SurfaceStore::open(dir.path()).unwrap();
    let ids = pins.iter().map(|p| store.pin(p, 1).unwrap()).collect();
    (dir, store, ids)
}

fn row(dir: &tempfile::TempDir, id: &str) -> StoredSurface {
    read_home(dir.path())
        .unwrap()
        .into_iter()
        .find(|s| s.id == id)
        .unwrap()
}

fn data(dir: &tempfile::TempDir, id: &str) -> Value {
    serde_json::from_str(&row(dir, id).data_json).unwrap()
}

fn components(dir: &tempfile::TempDir, id: &str) -> Value {
    serde_json::from_str(&row(dir, id).components_json).unwrap()
}

fn data_update(surface: &str, path: &str, value: Option<Value>) -> Value {
    let mut m = json!({"version": "1.0", "updateDataModel": {"surfaceId": surface, "path": path}});
    if let Some(v) = value {
        m["updateDataModel"]["value"] = v;
    }
    m
}

#[test]
fn apply_messages_updates_pinned_data() {
    let (dir, store, ids) = store_with(&[tracker("2")]);
    let mut changes = store.changes();
    changes.borrow_and_update();
    let two = json!({"title": "Two", "done": false});
    let n = store
        .apply_messages(
            "2",
            &[data_update("tracker", "/tasks/1", Some(two.clone()))],
            5,
        )
        .unwrap();
    assert_eq!(n, 1);
    assert!(changes.has_changed().unwrap());
    assert_eq!(data(&dir, &ids[0])["tasks"][1], two);
    assert_eq!(data(&dir, &ids[0])["tasks"][0]["title"], "One");
    assert_eq!(row(&dir, &ids[0]).updated_ms, 5);
    // No pin with that key: nothing changes, nothing ticks.
    changes.borrow_and_update();
    let n = store
        .apply_messages("2", &[data_update("other", "/x", Some(json!(1)))], 6)
        .unwrap();
    assert_eq!(n, 0);
    assert!(!changes.has_changed().unwrap());
}

#[test]
fn apply_messages_upserts_components() {
    let (dir, store, ids) = store_with(&[tracker("2")]);
    let update = json!({"version": "1.0", "updateComponents": {"surfaceId": "tracker", "components": [
        {"id": "title", "component": "Text", "text": "My tasks"},
        {"id": "root", "component": "Column", "children": ["title", "list", "add"]},
        {"id": "add", "component": "Button", "child": "title", "action": {"event": {"name": "add"}}},
    ]}});
    assert_eq!(store.apply_messages("2", &[update], 5).unwrap(), 1);
    let c = components(&dir, &ids[0]);
    let ids_in: Vec<&str> = c
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    // Replaced in place, in their order; new ones last.
    assert_eq!(ids_in, ["root", "title", "list", "row", "add"]);
    assert_eq!(c[1]["text"], "My tasks");
    assert_eq!(c[0]["children"], json!(["title", "list", "add"]));
}

#[test]
fn apply_messages_removes_absent_value() {
    let (dir, store, ids) = store_with(&[tracker("2")]);
    let msgs = [
        data_update("tracker", "/tasks/0/done", None),
        data_update("tracker", "/missing/deeper", None),
    ];
    assert_eq!(store.apply_messages("2", &msgs, 5).unwrap(), 1);
    assert_eq!(data(&dir, &ids[0]), json!({"tasks": [{"title": "One"}]}));
    // A list item removed keeps the list's length (web_core `DataModel.set`); "/" empties it.
    store
        .apply_messages("2", &[data_update("tracker", "/tasks/0", None)], 6)
        .unwrap();
    assert_eq!(data(&dir, &ids[0]), json!({"tasks": [null]}));
    // `null` removes too, without making the parents it names.
    store
        .apply_messages("2", &[data_update("tracker", "/a/b", Some(Value::Null))], 7)
        .unwrap();
    assert_eq!(data(&dir, &ids[0]), json!({"tasks": [null]}));
    store
        .apply_messages("2", &[data_update("tracker", "/", None)], 8)
        .unwrap();
    assert_eq!(data(&dir, &ids[0]), json!({}));
}

#[test]
fn apply_messages_scoped_to_conversation() {
    let (dir, store, ids) = store_with(&[tracker("2"), tracker("3")]);
    let before = row(&dir, &ids[1]);
    let n = store
        .apply_messages(
            "2",
            &[data_update("tracker", "/tasks/0/done", Some(json!(true)))],
            5,
        )
        .unwrap();
    assert_eq!(n, 1);
    assert_eq!(data(&dir, &ids[0])["tasks"][0]["done"], true);
    assert_eq!(row(&dir, &ids[1]), before);
}

#[test]
fn apply_messages_create_resets_pin() {
    let (dir, store, ids) = store_with(&[tracker("2")]);
    let create = json!({"version": "1.0", "createSurface": {
        "surfaceId": "tracker",
        "catalogId": BASIC_CATALOG_V1,
        "components": [{"id": "root", "component": "Text", "text": "New"}],
    }});
    assert_eq!(store.apply_messages("2", &[create], 5).unwrap(), 1);
    let r = row(&dir, &ids[0]);
    assert_eq!(r.catalog_id, BASIC_CATALOG_V1);
    assert_eq!(
        components(&dir, &ids[0]),
        json!([{"id": "root", "component": "Text", "text": "New"}])
    );
    // The old data went with the old surface.
    assert_eq!(data(&dir, &ids[0]), json!({}));
    // Created then filled in the same call.
    let msgs = [
        json!({"version": "1.0", "createSurface": {"surfaceId": "tracker", "catalogId": BASIC_CATALOG_V1, "dataModel": {"a": 1}}}),
        json!({"version": "1.0", "updateComponents": {"surfaceId": "tracker", "components": [{"id": "root", "component": "Text", "text": {"@path": "/a"}}]}}),
    ];
    assert_eq!(store.apply_messages("2", &msgs, 6).unwrap(), 1);
    assert_eq!(data(&dir, &ids[0]), json!({"a": 1}));
    assert_eq!(components(&dir, &ids[0])[0]["text"], json!({"@path": "/a"}));
    // Another catalog is refused (as `pin` refuses one), and nothing changes.
    let before = row(&dir, &ids[0]);
    let other = json!({"version": "1.0", "createSurface": {
        "surfaceId": "tracker", "catalogId": "https://example.com/catalog.json",
        "components": [{"id": "root", "component": "Text", "text": "x"}],
    }});
    let res = store.apply_messages("2", &[other], 7);
    assert!(matches!(res, Err(SurfaceError::Invalid(_))), "{res:?}");
    assert_eq!(row(&dir, &ids[0]), before);
}

#[test]
fn apply_messages_delete_keeps_pin() {
    let (dir, store, ids) = store_with(&[tracker("2")]);
    let before = row(&dir, &ids[0]);
    let delete = json!({"version": "1.0", "deleteSurface": {"surfaceId": "tracker"}});
    assert_eq!(store.apply_messages("2", &[delete], 5).unwrap(), 0);
    assert_eq!(row(&dir, &ids[0]), before);
}

#[test]
fn apply_messages_all_or_nothing_over_cap() {
    // Pins are written in surface-key order, so `zbig` comes after `tracker`: `tracker`'s row is
    // already written when `zbig` fails, and only the rollback undoes it.
    let mut big = tracker("2");
    big.surface_key = "zbig".into();
    big.components_json = sized_components(MAX_SURFACE_BYTES - 100, &big.data_json);
    let (dir, store, ids) = store_with(&[tracker("2"), big]);
    let before: Vec<_> = ids.iter().map(|id| row(&dir, id)).collect();
    // The first message alone would pass; the second takes `zbig` over its cap.
    let msgs = [
        data_update("tracker", "/tasks/0/done", Some(json!(true))),
        data_update("zbig", "/pad", Some(json!("x".repeat(200)))),
    ];
    let res = store.apply_messages("2", &msgs, 5);
    assert!(matches!(res, Err(SurfaceError::TooLarge(_))), "{res:?}");
    assert!(res.unwrap_err().to_string().starts_with("LimitExceeded"));
    let after: Vec<_> = ids.iter().map(|id| row(&dir, id)).collect();
    assert_eq!(after, before);
}

#[test]
fn apply_messages_refuses_bad_components() {
    let (dir, store, ids) = store_with(&[tracker("2")]);
    let before = row(&dir, &ids[0]);
    let bad: [Value; 4] = [
        // No string component.
        json!({"version": "1.0", "updateComponents": {"surfaceId": "tracker", "components": [{"id": "x"}]}}),
        // Not a list.
        json!({"version": "1.0", "updateComponents": {"surfaceId": "tracker", "components": {"id": "x"}}}),
        // A create with no root and nothing after it.
        json!({"version": "1.0", "createSurface": {"surfaceId": "tracker", "catalogId": BASIC_CATALOG_V1}}),
        // A bad pointer.
        data_update("tracker", "/__proto__/x", Some(json!(1))),
    ];
    for m in bad {
        let res = store.apply_messages("2", &[m.clone()], 5);
        assert!(matches!(res, Err(SurfaceError::Invalid(_))), "{m}: {res:?}");
        assert_eq!(row(&dir, &ids[0]), before, "{m}");
    }
    // Messages that are not A2UI v1.0 surface messages, and bad keys.
    for m in [
        json!({"version": "0.9", "deleteSurface": {"surfaceId": "tracker"}}),
        json!({"version": "1.0", "callRendererFunction": {"surfaceId": "tracker"}}),
        json!({"version": "1.0", "deleteSurface": {"surfaceId": "bad id"}}),
        json!("text"),
    ] {
        let res = store.apply_messages("2", &[m.clone()], 5);
        assert!(matches!(res, Err(SurfaceError::Invalid(_))), "{m}: {res:?}");
    }
    let res = store.apply_messages("bad id", &[], 5);
    assert!(matches!(res, Err(SurfaceError::Invalid(_))), "{res:?}");
}
