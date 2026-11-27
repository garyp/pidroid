//! `surfaces.db`, Home read before the agent starts, and trusted pin/unpin (plan 1c Task 2).

mod common;

use std::future::Future;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use common::{config_without_key, test_config, TEST_KEY};
use pidroid_core::app::{App, AppConfig, AppError, AppStatus};
use pidroid_core::surfaces::{
    read_home, SurfaceError, SurfaceStore, BASIC_CATALOG_V1, MAX_SURFACES, MAX_SURFACE_BYTES,
    SURFACES_DB,
};
use pidroid_core::ui::api::types::UiSurfaceInput;
use pidroid_core::waker::RecordingPlatform;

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
        conversation_id: None,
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
            "catalog schema",
            comps(r#"[{"id":"root","component":"Text"}]"#),
            r#"component "root" (Text)"#,
        ),
        (
            "not in the catalog",
            comps(r#"[{"id":"root","component":"Chart","data":[1,2]}]"#),
            r#""Chart" is not in the catalog"#,
        ),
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
            with(&|s| s.conversation_id = Some("../x".into())),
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
    a.conversation_id = Some("conv-1_A".into());
    let a_id = app.pin_surface(a).await.unwrap();
    let b_id = app.pin_surface(surface("b")).await.unwrap();
    let home = app.watch_home().borrow().clone();
    assert_eq!(home[0].id, a_id);
    assert_eq!(home[0].surface_key, "weather_2-x");
    assert_eq!(home[0].conversation_id.as_deref(), Some("conv-1_A"));
    assert_eq!(home[1].id, b_id);
    assert_eq!(home[1].surface_key, "main");
    assert_eq!(home[1].conversation_id, None);
    // Read back from the file, before any agent starts.
    within("shutdown", app.shutdown()).await.unwrap();
    let rows = read_home(&dir.path().join("db")).unwrap();
    assert_eq!(rows[0].surface_key, "weather_2-x");
    assert_eq!(rows[0].conversation_id.as_deref(), Some("conv-1_A"));
    assert_eq!(rows[1].conversation_id, None);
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
