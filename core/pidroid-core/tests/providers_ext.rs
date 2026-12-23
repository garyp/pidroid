//! Settings → Providers for extension providers: where `App::set_provider_key` sends a key
//! (the declaration's binding, nothing else), and that an id the registry does not know gets
//! none. The built-in extensions' declarations come from the process-wide derived facts, which
//! these tests set.

use crate::common;

use std::sync::Arc;

use common::{config_without_key, test_cipher, within, TEST_KEY};
use pidroid_core::app::{App, AppConfig, AppError};
use pidroid_core::datadir::DataDir;
use pidroid_core::ext::{ExtKey, ExtOrigin, ExtProviderDecl};
use pidroid_core::jsbuild::derived::{Derived, DerivedRegistry};
use pidroid_core::policy::PolicyStore;
use pidroid_core::secrets::SecretStore;
use pidroid_core::ui::api::UiError;
use pidroid_core::waker::RecordingPlatform;

/// The tests share the process-wide derived facts: one at a time.
static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// A loopback origin nothing listens on: these tests send no model request.
const NO_SERVER: &str = "http://127.0.0.1:9";

fn decl(id: &str) -> ExtProviderDecl {
    ExtProviderDecl {
        tool_origins: vec![],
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
    let _serial = SERIAL.lock().await;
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

/// A built-in's provider is known before any boot: the derived facts are not set yet, and the
/// declaration comes from the embedded base. The key goes to Tinfoil's origin and no other.
#[tokio::test]
async fn tinfoil_key_can_be_set_before_a_boot() {
    let _serial = SERIAL.lock().await;
    let dir = tempfile::tempdir().unwrap();
    DerivedRegistry::global().set(Arc::new(Derived::default()));
    let app = stopped(dir.path());
    within("key", app.set_provider_key("ext-tinfoil", TEST_KEY))
        .await
        .unwrap();
    app.shutdown().await.unwrap();
    let bindings = stored(dir.path());
    assert_eq!(bindings.len(), 1);
    assert_eq!(bindings[0].name, "provider-ext-tinfoil");
    assert_eq!(
        bindings[0].origins,
        [
            "https://inference.tinfoil.sh",
            "https://websearch.tinfoil.sh"
        ]
    );
    assert_eq!(bindings[0].auths.len(), 1);
    assert_eq!(bindings[0].auths[0].header, "authorization");
    assert_eq!(bindings[0].auths[0].prefix, "Bearer ");

    // The key can be removed again, still before a boot.
    let app = stopped(dir.path());
    app.remove_provider_credential("ext-tinfoil").await.unwrap();
    app.shutdown().await.unwrap();
    assert!(stored(dir.path()).is_empty());
}

#[tokio::test]
async fn set_key_refused_for_unknown_ext_id() {
    let _serial = SERIAL.lock().await;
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

/// A provider on the plain-http LAN origin `http://192.168.1.5:9` whose key goes there.
fn lan_decl(id: &str, local_network: bool) -> ExtProviderDecl {
    let origin = "http://192.168.1.5:9".to_owned();
    ExtProviderDecl {
        tool_origins: vec![],
        id: id.into(),
        name: "Lan".into(),
        key_hint: None,
        key: Some(ExtKey {
            origins: vec![origin.clone()],
            header: "authorization".into(),
            prefix: "Bearer ".into(),
        }),
        origins: vec![ExtOrigin {
            origin,
            path_prefix: None,
            methods: None,
            local_network,
        }],
    }
}

#[tokio::test]
async fn key_on_plain_http_origin_needs_local_network() {
    let _serial = SERIAL.lock().await;
    for (flag, ok) in [(true, true), (false, false)] {
        let dir = tempfile::tempdir().unwrap();
        let d = lan_decl("ext-lan", flag);
        DerivedRegistry::global().set(Arc::new(Derived {
            providers: [("example".to_owned(), vec![d.clone()])].into(),
            ..Derived::default()
        }));
        let app = stopped(dir.path());
        let r = within("key", app.set_provider_key("ext-lan", TEST_KEY)).await;
        app.shutdown().await.unwrap();
        assert_eq!(r.is_ok(), ok, "localNetwork {flag}: {r:?}");
        let bindings = stored(dir.path());
        if ok {
            assert_eq!(bindings, [d.binding().unwrap()]);
        } else {
            assert!(bindings.is_empty());
        }
    }
}

#[tokio::test]
async fn remove_key_while_extension_off() {
    let _serial = SERIAL.lock().await;
    // A stamp and a built-in name, so the store takes an install (with none, every name is
    // reserved); no built-in declares a provider.
    DerivedRegistry::global().set(Arc::new(Derived {
        api_stamp: "test-stamp".into(),
        builtins: [("alpha".to_owned(), Vec::new())].into(),
        ..Derived::default()
    }));
    let dir = tempfile::tempdir().unwrap();
    // An installed extension that declares `ext-off`, then turned off.
    let mut draft = pidroid_core::ext::read_draft(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ext/greeter"),
    )
    .unwrap();
    let pkg = String::from_utf8(draft.files["package.json"].clone())
        .unwrap()
        .replace(
            "\"capabilities\"",
            "\"providers\": { \"ext-off\": { \"name\": \"Off\", \
             \"key\": { \"origins\": [\"https://off.example.test\"], \"header\": \"x-api-key\", \"prefix\": \"\" }, \
             \"origins\": [{ \"origin\": \"https://off.example.test\" }] } },\n    \"capabilities\"",
        );
    draft.files.insert("package.json".into(), pkg.into_bytes());
    let dd = Arc::new(DataDir::open(dir.path().to_path_buf()).unwrap());
    let policy = PolicyStore::in_data_dir(dd.clone()).unwrap();
    let decl = {
        let store = pidroid_core::ext::ExtensionStore::new(dd.clone(), policy.clone()).unwrap();
        let id = store
            .stage(&draft, "{}", &pidroid_core::ext::api_stamp())
            .unwrap();
        let v = store.install(&id).unwrap();
        store.set_active("greeter", None).unwrap();
        v.manifest.providers[0].clone()
    };
    SecretStore::open(dd.secrets_file(), test_cipher(dir.path()), policy)
        .set(decl.binding().unwrap(), TEST_KEY)
        .unwrap();
    drop(dd);

    let app = stopped(dir.path());
    let row = app
        .providers()
        .await
        .unwrap()
        .into_iter()
        .find(|p| p.id == "ext-off")
        .expect("the extension's provider is listed while it is off");
    assert_eq!(row.status_text, "Extension off");
    assert!(row.has_key);
    app.remove_provider_credential("ext-off").await.unwrap();
    app.shutdown().await.unwrap();
    assert!(stored(dir.path()).is_empty());
}

#[tokio::test]
async fn secrets_removes_a_deleted_extensions_key() {
    let _serial = SERIAL.lock().await;
    // A stamp and a built-in name, so the store takes an install (with none, every name is
    // reserved); no built-in declares a provider.
    DerivedRegistry::global().set(Arc::new(Derived {
        api_stamp: "test-stamp".into(),
        builtins: [("alpha".to_owned(), Vec::new())].into(),
        ..Derived::default()
    }));
    let dir = tempfile::tempdir().unwrap();
    // An installed extension that declares `ext-off`, then turned off.
    let mut draft = pidroid_core::ext::read_draft(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ext/greeter"),
    )
    .unwrap();
    let pkg = String::from_utf8(draft.files["package.json"].clone())
        .unwrap()
        .replace(
            "\"capabilities\"",
            "\"providers\": { \"ext-off\": { \"name\": \"Off\", \
             \"key\": { \"origins\": [\"https://off.example.test\"], \"header\": \"x-api-key\", \"prefix\": \"\" }, \
             \"origins\": [{ \"origin\": \"https://off.example.test\" }] } },\n    \"capabilities\"",
        );
    draft.files.insert("package.json".into(), pkg.into_bytes());
    let dd = Arc::new(DataDir::open(dir.path().to_path_buf()).unwrap());
    let policy = PolicyStore::in_data_dir(dd.clone()).unwrap();
    let decl = {
        let store = pidroid_core::ext::ExtensionStore::new(dd.clone(), policy.clone()).unwrap();
        let id = store
            .stage(&draft, "{}", &pidroid_core::ext::api_stamp())
            .unwrap();
        let v = store.install(&id).unwrap();
        store.set_active("greeter", None).unwrap();
        v.manifest.providers[0].clone()
    };
    SecretStore::open(dd.secrets_file(), test_cipher(dir.path()), policy)
        .set(decl.binding().unwrap(), TEST_KEY)
        .unwrap();
    drop(dd);

    // While the provider is listed, only Providers removes its key.
    let app = stopped(dir.path());
    let refused = app.remove_secret("provider-ext-off").await.unwrap_err();
    assert_eq!(UiError::from(refused).code, "provider_key");
    app.shutdown().await.unwrap();
    {
        let dd = Arc::new(DataDir::open(dir.path().to_path_buf()).unwrap());
        let policy = PolicyStore::in_data_dir(dd.clone()).unwrap();
        let store = pidroid_core::ext::ExtensionStore::new(dd, policy).unwrap();
        store.delete("greeter", None).unwrap();
    }
    let app = stopped(dir.path());
    app.remove_secret("provider-ext-off").await.unwrap();
    app.shutdown().await.unwrap();
    assert!(stored(dir.path()).is_empty());
}

/// With no agent running, an MCP save is still refused on an extension provider's origin: here
/// Tinfoil's, from the embedded base.
#[tokio::test]
async fn mcp_save_refused_on_a_provider_origin_with_no_agent() {
    use pidroid_core::mcp::McpError;
    use pidroid_core::ui::api::types::UiMcpServerInput;
    let _serial = SERIAL.lock().await;
    let dir = tempfile::tempdir().unwrap();
    DerivedRegistry::global().set(Arc::new(Derived::default()));
    let app = stopped(dir.path());
    let input = |url: &str| UiMcpServerInput {
        original_name: None,
        name: "docs".into(),
        url: url.into(),
        description: String::new(),
        on: true,
        local_network: false,
        auth_kind: "none".into(),
        auth_header: None,
        client_id: None,
        token: None,
        clear_token: false,
    };
    match app
        .save_mcp_server(input("https://inference.tinfoil.sh/mcp"))
        .await
    {
        Err(AppError::Mcp(McpError::Invalid(m))) => {
            assert!(
                m.ends_with("already uses this server; use it, or change the URL"),
                "{m}"
            );
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
    app.save_mcp_server(input("https://mcp.example.test/mcp"))
        .await
        .unwrap();
    app.shutdown().await.unwrap();
}
