//! Settings → Providers for extension providers: where `App::set_provider_key` sends a key
//! (the declaration's binding, nothing else), and that an id the registry does not know gets
//! none. The built-in extensions' declarations come from the process-wide derived facts, which
//! these tests set.

mod common;

use std::sync::Arc;

use common::{config_without_key, test_cipher, within, TEST_KEY};
use pidroid_core::app::{App, AppConfig, AppError};
use pidroid_core::datadir::DataDir;
use pidroid_core::ext::{ExtKey, ExtOrigin, ExtProviderDecl};
use pidroid_core::jsbuild::derived::{Derived, DerivedRegistry};
use pidroid_core::policy::PolicyStore;
use pidroid_core::secrets::SecretStore;
use pidroid_core::waker::RecordingPlatform;

/// A loopback origin nothing listens on: these tests send no model request.
const NO_SERVER: &str = "http://127.0.0.1:9";

fn decl(id: &str) -> ExtProviderDecl {
    ExtProviderDecl {
        id: id.into(),
        name: "Example".into(),
        key_hint: None,
        key: Some(ExtKey {
            origins: vec!["https://key.example.test".into()],
            header: "x-api-key".into(),
            prefix: String::new(),
        }),
        origins: vec![
            ExtOrigin {
                origin: "https://key.example.test".into(),
                path_prefix: None,
                methods: None,
                local_network: false,
            },
            ExtOrigin {
                origin: "https://other.example.test".into(),
                path_prefix: None,
                methods: None,
                local_network: false,
            },
        ],
    }
}

/// An app over `dir` that is never started.
fn stopped(dir: &std::path::Path) -> Arc<App> {
    App::new(AppConfig::new(
        config_without_key(dir, NO_SERVER),
        RecordingPlatform::new(),
    ))
}

/// The stored secrets' bindings, read from the data directory (no agent may run).
fn stored(dir: &std::path::Path) -> Vec<pidroid_core::egress::SecretBinding> {
    let dd = Arc::new(DataDir::open(dir.to_path_buf()).unwrap());
    let policy = PolicyStore::in_data_dir(dd.clone()).unwrap();
    SecretStore::open(dd.secrets_file(), test_cipher(dir), policy)
        .list()
        .unwrap()
        .into_iter()
        .map(|(b, _)| b)
        .collect()
}

#[tokio::test]
async fn set_key_for_extension_provider() {
    let dir = tempfile::tempdir().unwrap();
    let d = decl("ext-a");
    DerivedRegistry::global().set(Arc::new(Derived {
        providers: [("example".to_owned(), vec![d.clone()])].into(),
        ..Derived::default()
    }));
    let app = stopped(dir.path());
    within("key", app.set_provider_key("ext-a", TEST_KEY))
        .await
        .unwrap();
    app.shutdown().await.unwrap();
    // The key is bound to the declaration's key origin and slot, not to the provider's other
    // origin.
    let bindings = stored(dir.path());
    assert_eq!(bindings, [d.binding().unwrap()]);
    assert_eq!(bindings[0].origins, ["https://key.example.test"]);

    // The key can be removed whatever the provider's state, including once no extension
    // declares it.
    DerivedRegistry::global().set(Arc::new(Derived::default()));
    let app = stopped(dir.path());
    app.remove_provider_credential("ext-a").await.unwrap();
    app.shutdown().await.unwrap();
    assert!(stored(dir.path()).is_empty());
}

#[tokio::test]
async fn set_key_refused_for_unknown_ext_id() {
    let dir = tempfile::tempdir().unwrap();
    let app = stopped(dir.path());
    let err = within("key", app.set_provider_key("ext-nope", TEST_KEY))
        .await
        .unwrap_err();
    assert!(
        matches!(&err, AppError::Invalid(m) if m == "No provider is named ext-nope"),
        "{err:?}"
    );
    assert!(stored(dir.path()).is_empty());
    // Removing a key nothing stored is refused the same way.
    let err = app
        .remove_provider_credential("ext-nope")
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::Invalid(_)), "{err:?}");
}
