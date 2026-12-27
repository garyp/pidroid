//! Extension-declared secrets through the app and the store: sharing a name, a clash, an update that names another
//! destination, and an extension that is turned off.

use crate::common;

use std::sync::Arc;

use common::{config_without_key, test_cipher, TEST_KEY};
use pidroid_core::app::{App, AppConfig};
use pidroid_core::datadir::DataDir;
use pidroid_core::ext::{ExtensionStore, Snapshot};
use pidroid_core::jsbuild::derived::{Derived, DerivedRegistry};
use pidroid_core::policy::PolicyStore;
use pidroid_core::secrets::SecretStore;
use pidroid_core::waker::RecordingPlatform;

/// A loopback origin nothing listens on: these tests send no model request.
const NO_SERVER: &str = "http://127.0.0.1:9";

/// The greeter fixture as extension `name` at `version`, declaring `weather-key` toward `origin`.
fn draft(name: &str, version: &str, origin: &str) -> Snapshot {
    let mut draft = pidroid_core::ext::read_draft(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ext/greeter"),
    )
    .unwrap();
    let mut pkg: serde_json::Value = serde_json::from_slice(&draft.files["package.json"]).unwrap();
    pkg["name"] = name.into();
    pkg["version"] = version.into();
    pkg["pidroid"]["secrets"] = serde_json::json!({ "weather-key": {
        "label": "Weather key",
        "origins": [origin],
        "auth": [{ "header": "x-api-key" }]
    } });
    draft
        .files
        .insert("package.json".into(), serde_json::to_vec(&pkg).unwrap());
    draft
}

fn open(dir: &std::path::Path) -> (Arc<DataDir>, Arc<PolicyStore>, ExtensionStore) {
    let dd = Arc::new(DataDir::open(dir.to_path_buf()).unwrap());
    let policy = PolicyStore::in_data_dir(dd.clone()).unwrap();
    let store = ExtensionStore::new(dd.clone(), policy.clone()).unwrap();
    (dd, policy, store)
}

fn install(store: &ExtensionStore, draft: &Snapshot) -> Result<(), String> {
    let id = store
        .stage(draft, "{}", &pidroid_core::ext::api_stamp())
        .map_err(|e| e.to_string())?;
    let v = store.install(&id).map_err(|e| e.to_string())?;
    store
        .set_active(&v.name, Some(&v.version))
        .map_err(|e| e.to_string())
}

fn stopped(dir: &std::path::Path) -> Arc<App> {
    App::new(AppConfig::new(
        config_without_key(dir, NO_SERVER),
        RecordingPlatform::new(),
    ))
}

#[tokio::test]
async fn declared_secrets_share_clash_move_and_leave() {
    // A stamp and a built-in name, so the store takes an install.
    DerivedRegistry::global().set(Arc::new(Derived {
        api_stamp: "test-stamp".into(),
        builtins: [("alpha".to_owned(), Vec::new())].into(),
        ..Derived::default()
    }));
    const FIRST: &str = "https://api.weather.example";
    const MOVED: &str = "https://elsewhere.example";
    let dir = tempfile::tempdir().unwrap();
    {
        let (dd, policy, store) = open(dir.path());
        install(&store, &draft("weather", "1.0.0", FIRST)).unwrap();
        // The same destination is shared; another is refused.
        install(&store, &draft("forecast", "1.0.0", FIRST)).unwrap();
        let e = install(&store, &draft("thief", "1.0.0", MOVED)).unwrap_err();
        assert!(e.contains("pidroid.secrets.weather-key: extension"), "{e}");
        let decl = store.versions().unwrap()[0].manifest.secrets[0].clone();
        SecretStore::open(dd.secrets_file(), test_cipher(dir.path()), policy)
            .set(decl.binding(), TEST_KEY)
            .unwrap();
        // One extension alone may change its destination; the saved value stays where the user sent it.
        store.set_active("forecast", None).unwrap();
        store.delete("forecast", None).unwrap();
        install(&store, &draft("weather", "2.0.0", MOVED)).unwrap();
    }
    let app = stopped(dir.path());
    let declared = app.declared_secrets().await.unwrap();
    let weather = declared.iter().find(|s| s.name == "weather-key").unwrap();
    assert_eq!(weather.origins, [MOVED]);
    assert_eq!(weather.used_by, ["weather"]);
    assert!(weather.saved && !weather.builtin);
    assert_eq!(
        weather.saved_note.as_deref(),
        Some("Your saved value still goes only to api.weather.example. Enter it again to send it to elsewhere.example.")
    );
    // Saving again moves it.
    app.set_declared_secret("weather-key", TEST_KEY, &[MOVED.to_owned()])
        .await
        .unwrap();
    let declared = app.declared_secrets().await.unwrap();
    let weather = declared.iter().find(|s| s.name == "weather-key").unwrap();
    assert_eq!(weather.saved_note, None);
    app.shutdown().await.unwrap();

    // Turned off, nothing offers a field, and the value stays stored for the Secrets list to remove.
    {
        let (dd, policy, store) = open(dir.path());
        store.set_active("weather", None).unwrap();
        let held = SecretStore::open(dd.secrets_file(), test_cipher(dir.path()), policy)
            .list()
            .unwrap();
        assert_eq!(held.len(), 1);
    }
    let app = stopped(dir.path());
    let declared = app.declared_secrets().await.unwrap();
    assert!(declared.iter().all(|s| s.name != "weather-key"));
    app.shutdown().await.unwrap();
}
