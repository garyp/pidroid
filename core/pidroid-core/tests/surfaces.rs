//! `surfaces.db`, Home read before the agent starts, and trusted pin/unpin (plan 1c Task 2).

mod common;

use std::future::Future;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use common::{config_without_key, test_config, TEST_KEY};
use pidroid_core::app::{App, AppConfig, AppError, AppStatus};
use pidroid_core::surfaces::{SurfaceError, BASIC_CATALOG_V1, MAX_SURFACES, SURFACES_DB};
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

#[tokio::test]
async fn pin_checks() {
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path()).await;
    let valid = surface("ok");
    let with = |f: &dyn Fn(&mut UiSurfaceInput)| {
        let mut s = surface("ok");
        f(&mut s);
        s
    };
    let pad = 256 * 1024 + 1
        - valid.data_json.len()
        - r#"[{"id":"root","component":"Text","text":""}]"#.len();
    let big = format!(
        r#"[{{"id":"root","component":"Text","text":"{}"}}]"#,
        "x".repeat(pad)
    );
    assert_eq!(big.len() + valid.data_json.len(), 256 * 1024 + 1);
    let cases: Vec<(&str, UiSurfaceInput)> = vec![
        (
            "other catalog",
            with(&|s| s.catalog_id = "https://example.com/catalog.json".into()),
        ),
        (
            "no root",
            with(&|s| s.components_json = r#"[{"id":"a","component":"Text"}]"#.into()),
        ),
        (
            "duplicate ids",
            with(&|s| {
                s.components_json =
                    r#"[{"id":"root","component":"Column"},{"id":"root","component":"Text"}]"#
                        .into()
            }),
        ),
        (
            "no component",
            with(&|s| s.components_json = r#"[{"id":"root","text":"hi"}]"#.into()),
        ),
        ("data an array", with(&|s| s.data_json = "[]".into())),
        ("too big", with(&|s| s.components_json = big.clone())),
    ];
    for (what, s) in cases {
        let res = app.pin_surface(s).await;
        assert!(
            matches!(res, Err(AppError::Surface(SurfaceError::Invalid(_)))),
            "{what}: {res:?}"
        );
    }
    assert!(app.watch_home().borrow().is_empty());
    let id = app.pin_surface(valid).await.unwrap();
    assert_eq!(home_ids(&app), [id]);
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
        .pragma_update(None, "user_version", 2)
        .unwrap();
    let app = App::new(AppConfig::new(cfg, RecordingPlatform::new()));
    let status = within("start", app.start(false)).await;
    match status {
        AppStatus::Failed(text) => assert!(text.contains("delete the data directory"), "{text}"),
        other => panic!("expected Failed, got {other:?}"),
    }
    assert!(app.watch_home().borrow().is_empty());
}
