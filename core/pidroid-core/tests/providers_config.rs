//! Custom providers in `config/providers.json`, their save rules, collisions and keys, and the
//! provider calls of the Settings API (plan 2g Task 4; spec "Custom providers (Rust)", C3, C16,
//! C18, C20, C21). Built-in rows come from the table fixture (`common::keyed_row`,
//! `common::other_row`, Decision 12), never by name.

use crate::common;

use common::{
    config_without_key, keyed_row, other_row, shared_rows, test_cipher, test_config, within,
};
use common::{Unwritable, TEST_KEY};

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use pidroid_core::app::{App, AppConfig, AppError, AppStatus};
use pidroid_core::datadir::DataDir;
use pidroid_core::egress::routes::ModelRoute;
use pidroid_core::egress::SecretBinding;
use pidroid_core::mcp::McpError;
use pidroid_core::policy::PolicyStore;
use pidroid_core::providers::custom::{
    normalize_base_url, CustomModel, CustomProvider, CustomStore, ProvidersError,
};
use pidroid_core::providers::oauth::CHATGPT;
use pidroid_core::providers::registry::{ProviderStatus, Registry};
use pidroid_core::providers::{builtin, builtin_binding, method_binding, oauth_binding};
use pidroid_core::secrets::{Credential, OAuthCredential, SecretCipher, SecretError, SecretStore};
use pidroid_core::ui::api::types::{
    UiAuthKind, UiAuthMethod, UiMcpServerInput, UiProvider, UiProviderStatus,
};
use pidroid_core::waker::RecordingPlatform;
use zeroize::Zeroizing;

/// A loopback origin nothing listens on: these tests send no model request.
const NO_SERVER: &str = "http://127.0.0.1:9";

const NAME_RULE: &str = "Name must be 1–32 letters, digits, - or _";
const URL_RULE: &str = "Enter an http or https URL";
const HTTP_RULE: &str = "A plain http URL needs On my local network";
const MODEL_ID_RULE: &str = "Model id: 1–128 letters, digits and . _ : / @ ~ -";
const DISPLAY_RULE: &str = "Display name must be one line of at most 64 characters";
const CONTEXT_RULE: &str = "Context window must be a whole number from 1024 to 10000000";
const KEY_RULE: &str = "The key must be at most 8 KiB of visible ASCII characters";

/// An app over `dir` with the keyed row's key stored, started (running).
async fn running(dir: &Path) -> Arc<App> {
    let app = App::new(AppConfig::new(
        test_config(dir, NO_SERVER),
        RecordingPlatform::new(),
    ));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    app
}

/// An app over `dir` that is never started: every call works on the data directory itself.
fn stopped(dir: &Path) -> Arc<App> {
    App::new(AppConfig::new(
        config_without_key(dir, NO_SERVER),
        RecordingPlatform::new(),
    ))
}

fn provider(name: &str, base_url: &str) -> CustomProvider {
    CustomProvider {
        name: name.into(),
        base_url: base_url.into(),
        local_network: false,
        key: false,
        models: Vec::new(),
    }
}

fn keyed(name: &str, base_url: &str) -> CustomProvider {
    CustomProvider {
        key: true,
        models: vec![model("m")],
        ..provider(name, base_url)
    }
}

fn model(id: &str) -> CustomModel {
    CustomModel {
        id: id.into(),
        name: None,
        context_window: None,
        input: None,
    }
}

fn key(k: &str) -> Option<Zeroizing<String>> {
    Some(Zeroizing::new(k.into()))
}

/// The text of a refused save.
#[track_caller]
fn invalid<T: std::fmt::Debug>(r: Result<T, AppError>) -> String {
    match r {
        Err(AppError::Providers(ProvidersError::Invalid(m))) => m,
        other => panic!("expected an invalid refusal, got {other:?}"),
    }
}

/// The text of a store-level refusal.
#[track_caller]
fn refused<T: std::fmt::Debug>(r: Result<T, ProvidersError>) -> String {
    match r {
        Err(ProvidersError::Invalid(m)) => m,
        other => panic!("expected an invalid refusal, got {other:?}"),
    }
}

/// Saves `p` straight into `store` (no other owners' origins).
fn store_save(store: &mut CustomStore, p: CustomProvider, original: Option<&str>) {
    let prepared = store.prepare(p, original, &[], &[]).unwrap();
    store.commit_prepared(prepared).unwrap();
}

async fn ui(app: &App, id: &str) -> UiProvider {
    app.providers()
        .await
        .unwrap()
        .into_iter()
        .find(|p| p.id == id)
        .unwrap_or_else(|| panic!("no provider {id}"))
}

async fn secret_names(app: &App) -> Vec<String> {
    app.secrets()
        .await
        .unwrap()
        .into_iter()
        .map(|s| s.name)
        .collect()
}

async fn routes(app: &App) -> Vec<ModelRoute> {
    app.with_agent(async |a| a.debug_model_routes())
        .await
        .unwrap()
}

async fn broker_list(app: &App) -> Vec<String> {
    app.with_agent(async |a| a.debug_model_providers())
        .await
        .unwrap()
}

/// The registry as the data directory holds it now (the agent must not run).
fn registry_of(dir: &Path) -> Registry {
    let dd = Arc::new(DataDir::open(dir.to_path_buf()).unwrap());
    let policy = PolicyStore::in_data_dir(dd.clone()).unwrap();
    let secrets = SecretStore::open(dd.secrets_file(), test_cipher(dir), policy);
    let customs = CustomStore::open(&dd.config_dir()).unwrap();
    Registry::new(
        customs.providers().to_vec(),
        Vec::new(),
        secrets.list().unwrap(),
    )
}

fn mcp_input(name: &str, url: &str) -> UiMcpServerInput {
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

#[test]
fn round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config");
    let mut store = CustomStore::open(&config).unwrap();
    assert!(store.providers().is_empty());
    let lan = CustomProvider {
        name: "ollama".into(),
        base_url: "http://192.168.1.20:11434/v1".into(),
        local_network: true,
        key: false,
        models: vec![
            model("qwen2.5-coder:7b"),
            CustomModel {
                id: "library/llava@q4".into(),
                name: Some("LLaVA".into()),
                context_window: Some(32768),
                input: Some(vec!["text".into(), "image".into()]),
            },
        ],
    };
    let cloud = CustomProvider {
        name: "my_llm".into(),
        base_url: "https://llm.example.com".into(),
        local_network: false,
        key: true,
        models: vec![CustomModel {
            id: "hf.co/u/r:Q4_K_M".into(),
            name: None,
            context_window: Some(1024),
            input: Some(vec!["text".into()]),
        }],
    };
    store_save(&mut store, lan.clone(), None);
    store_save(&mut store, cloud.clone(), None);
    let reopened = CustomStore::open(&config).unwrap();
    assert_eq!(reopened.providers(), [lan.clone(), cloud.clone()]);
    assert_eq!(reopened.get("my_llm"), Some(&cloud));
    assert_eq!(reopened.get("nope"), None);
    let raw: serde_json::Value =
        serde_json::from_slice(&std::fs::read(config.join("providers.json")).unwrap()).unwrap();
    assert_eq!(
        raw,
        serde_json::json!({"version": 1, "providers": [
            {"name": "ollama", "baseUrl": "http://192.168.1.20:11434/v1", "localNetwork": true,
             "key": false, "models": [
                {"id": "qwen2.5-coder:7b"},
                {"id": "library/llava@q4", "name": "LLaVA", "contextWindow": 32768,
                 "input": ["text", "image"]}]},
            {"name": "my_llm", "baseUrl": "https://llm.example.com", "localNetwork": false,
             "key": true, "models": [
                {"id": "hf.co/u/r:Q4_K_M", "contextWindow": 1024, "input": ["text"]}]}
        ]})
    );
    // The derived values (Decision 7 for the env name).
    assert_eq!(lan.id(), "custom-ollama");
    assert_eq!(lan.env(), "PIDROID_PROVIDER_6F6C6C616D61");
    assert_eq!(lan.origin(), "http://192.168.1.20:11434");
    assert_eq!(lan.path_prefix(), "/v1/");
    assert_eq!(cloud.path_prefix(), "/");
    let b = cloud.binding();
    assert_eq!(b.name, "provider-custom-my_llm");
    assert_eq!(b.origins, ["https://llm.example.com"]);
    assert_eq!(
        (
            b.auths.len(),
            b.auths[0].header.as_str(),
            b.auths[0].prefix.as_str()
        ),
        (1, "authorization", "Bearer ")
    );
    assert_eq!(b.method, "api_key");
    // Removing returns the entry and writes the file.
    let mut store = reopened;
    assert_eq!(store.remove("ollama").unwrap(), lan);
    assert_eq!(CustomStore::open(&config).unwrap().providers(), [cloud]);
    assert!(matches!(
        store.remove("ollama"),
        Err(ProvidersError::Invalid(_))
    ));
}

#[tokio::test]
async fn version_and_garbage_refused() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config");
    std::fs::create_dir_all(&config).unwrap();
    let file = config.join("providers.json");
    let v2 = br#"{"version":2,"providers":[]}"#;
    std::fs::write(&file, v2).unwrap();
    let e = CustomStore::open(&config).unwrap_err();
    assert_eq!(e, ProvidersError::Unsupported(2));
    assert_eq!(
        e.to_string(),
        "providers.json version 2 is not supported; clear PiDroid's storage (Android Settings → Apps → PiDroid → Storage & cache → Clear storage)"
    );
    // The Settings call reports it too, and nothing is written.
    let app = stopped(dir.path());
    match app.providers().await {
        Err(AppError::Providers(ProvidersError::Unsupported(2))) => {}
        other => panic!("{other:?}"),
    }
    let r = app
        .save_custom_provider(provider("x", "https://x.example"), None, None)
        .await;
    assert!(
        matches!(r, Err(AppError::Providers(ProvidersError::Unsupported(2)))),
        "{r:?}"
    );
    assert_eq!(std::fs::read(&file).unwrap(), v2);

    for garbage in [
        &b"not json"[..],
        br#"{"providers":[]}"#,
        br#"{"version":1,"providers":[{"name":"a b","baseUrl":"https://h","localNetwork":false,"key":false,"models":[]}]}"#,
        br#"{"version":1,"providers":[],"extra":1}"#,
    ] {
        std::fs::write(&file, garbage).unwrap();
        let e = CustomStore::open(&config).unwrap_err();
        assert!(matches!(e, ProvidersError::Corrupt(_)), "{e:?}");
        assert!(
            e.to_string().ends_with("; clear PiDroid's storage (Android Settings → Apps → PiDroid → Storage & cache → Clear storage)"),
            "{e}"
        );
        assert_eq!(std::fs::read(&file).unwrap(), garbage);
    }
}

/// Every Save error of the Copy table, in the spec's order: name; on edit, the name exists and
/// is unchanged; base URL; http needs local network; MCP and built-in origins; models; caps (the 16-provider
/// cap is `caps_16_and_200`'s). A key that breaks its rule is refused before anything is saved.
#[tokio::test]
async fn save_errors() {
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path()).await;
    let save = |p: CustomProvider, original: Option<&str>| {
        app.save_custom_provider(p, original.map(str::to_string), None)
    };
    let mut bad_model = provider("a b", "ftp://h");
    bad_model.models = vec![model("a b")];
    assert_eq!(invalid(save(bad_model.clone(), None).await), NAME_RULE);
    assert_eq!(
        invalid(save(provider("", "https://h.example"), None).await),
        NAME_RULE
    );
    assert_eq!(
        invalid(save(provider(&"n".repeat(33), "https://h.example"), None).await),
        NAME_RULE
    );
    save(provider("x", "https://x.example/v1"), None)
        .await
        .unwrap();
    assert_eq!(
        invalid(save(provider("x", "https://other.example"), None).await),
        "Another custom provider is named x"
    );
    assert_eq!(
        invalid(save(provider("y", "ftp://h"), Some("x")).await),
        "A provider's name cannot be changed; delete it and add it again"
    );
    bad_model.name = "y".into();
    assert_eq!(invalid(save(bad_model.clone(), None).await), URL_RULE);
    bad_model.base_url = "http://h.example/v1".into();
    assert_eq!(invalid(save(bad_model.clone(), None).await), HTTP_RULE);
    bad_model.base_url = "https://X.example/v2".into();
    // Another provider's origin is no refusal: the next rule broken (the model id) is.
    assert_eq!(invalid(save(bad_model.clone(), None).await), MODEL_ID_RULE);
    let mut y = provider("y", "https://y.example/v1");
    y.models = vec![model("a b")];
    assert_eq!(invalid(save(y.clone(), None).await), MODEL_ID_RULE);
    y.models = vec![model("m"), model("m")];
    assert_eq!(
        invalid(save(y.clone(), None).await),
        "Another model has the id m"
    );
    for name in ["one\ntwo", &"d".repeat(65), "a\u{202E}b"] {
        y.models = vec![CustomModel {
            name: Some(name.into()),
            ..model("m")
        }];
        assert_eq!(
            invalid(save(y.clone(), None).await),
            DISPLAY_RULE,
            "{name:?}"
        );
    }
    for cw in [0, 1023, 10_000_001] {
        y.models = vec![CustomModel {
            context_window: Some(cw),
            ..model("m")
        }];
        assert_eq!(invalid(save(y.clone(), None).await), CONTEXT_RULE, "{cw}");
    }
    // The models' cap comes after their rules: a bad id in 201 reports the id.
    y.models = (0..201).map(|i| model(&format!("m{i}"))).collect();
    assert_eq!(invalid(save(y.clone(), None).await), "At most 200 models");
    y.models[200] = model("a b");
    assert_eq!(invalid(save(y.clone(), None).await), MODEL_ID_RULE);
    // The key's rule: checked first of all, so nothing is saved.
    y.models = vec![model("m")];
    y.key = true;
    for k in ["a b", "é", &"k".repeat(8 * 1024 + 1)] {
        let r = app.save_custom_provider(y.clone(), None, key(k)).await;
        assert_eq!(invalid(r), KEY_RULE);
    }
    let r = app
        .save_custom_provider(provider("a b", "ftp://h"), None, key("a b"))
        .await;
    assert_eq!(invalid(r), KEY_RULE, "the key is checked before the rest");
    let customs: Vec<String> = app
        .providers()
        .await
        .unwrap()
        .into_iter()
        .filter(|p| p.kind == "custom")
        .map(|p| p.id)
        .collect();
    assert_eq!(customs, ["custom-x"]);
    assert_eq!(
        invalid(app.set_provider_key("custom-x", "a b").await),
        KEY_RULE
    );
    app.shutdown().await.unwrap();
}

#[test]
fn base_url_normalization_table() {
    let ok = |raw: &str, local: bool| normalize_base_url(raw, local).unwrap();
    let no = |raw: &str, local: bool| refused(normalize_base_url(raw, local));
    let n = ok("https://Example.COM:443/v1/", false);
    assert_eq!(n, "https://example.com/v1");
    let p = provider("x", &n);
    assert_eq!(p.origin(), "https://example.com");
    assert_eq!(p.path_prefix(), "/v1/");
    assert_eq!(
        p.route(),
        ModelRoute {
            tool: false,
            provider: "custom-x".into(),
            origin: "https://example.com".into(),
            path_prefix: Some("/v1/".into()),
            methods: Some(vec!["GET".into(), "POST".into()]),
            local_network: false,
        }
    );
    assert_eq!(
        ok("https://bücher.example/v1", false),
        "https://xn--bcher-kva.example/v1"
    );
    let v6 = ok("http://[fd00::1]:8080/v1", true);
    assert_eq!(v6, "http://[fd00::1]:8080/v1");
    let lan = CustomProvider {
        local_network: true,
        ..provider("lan", &v6)
    };
    assert_eq!(lan.origin(), "http://[fd00::1]:8080");
    assert!(lan.route().local_network);
    assert_eq!(ok("  https://h/v1/../x  ", false), "https://h/x");
    assert_eq!(ok("https://h", false), "https://h");
    assert_eq!(ok("https://h/", false), "https://h");
    assert_eq!(provider("x", "https://h").path_prefix(), "/");
    assert_eq!(ok("http://h.example/v1", true), "http://h.example/v1");
    for raw in [
        "https://u:p@h/v1",
        "https://u@h/v1",
        "https://h/v1?x=1",
        "https://h/v1?",
        "https://h/v1#f",
        "ftp://h",
        "https://",
        "not a url",
        "https://h/v1//",
        "https://h/a%2fb",
        "https://h/a%2E%2E/b",
        "https://h/a%5Cb",
    ] {
        assert_eq!(no(raw, true), URL_RULE, "{raw}");
    }
    let long = format!("https://h/{}", "a".repeat(2049 - "https://h/".len()));
    assert_eq!(long.len(), 2049);
    assert_eq!(no(&long, false), URL_RULE);
    let fits = format!("https://h/{}", "a".repeat(2048 - "https://h/".len()));
    assert_eq!(ok(&fits, false), fits);
    assert_eq!(no("http://h/v1", false), HTTP_RULE);
    assert_eq!(no("http://127.0.0.1:11434/v1", false), HTTP_RULE);
}

#[test]
fn caps_16_and_200() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = CustomStore::open(dir.path()).unwrap();
    for i in 0..16 {
        store_save(
            &mut store,
            provider(&format!("p{i}"), &format!("https://p{i}.example")),
            None,
        );
    }
    let r = store.prepare(provider("p16", "https://p16.example"), None, &[], &[]);
    assert_eq!(refused(r), "At most 16 custom providers");
    // Editing at the cap is not adding; 200 models fit, 201 do not.
    let mut edit = provider("p0", "https://p0.example");
    edit.models = (0..200).map(|i| model(&format!("m{i}"))).collect();
    store_save(&mut store, edit.clone(), Some("p0"));
    edit.models.push(model("m200"));
    assert_eq!(
        refused(store.prepare(edit, Some("p0"), &[], &[])),
        "At most 200 models"
    );
    assert_eq!(store.providers().len(), 16);
}

/// Providers may share an origin; an MCP server shares none with a provider (either save
/// order); local network is refused on a built-in row's origin.
#[tokio::test]
async fn shared_origin_rules() {
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path()).await;
    let taken =
        |owner: &str| format!("{owner} already uses this server; use it, or change the URL");
    if let Some(row) = keyed_row() {
        let url = format!("{}/v1", row.origin);
        app.save_custom_provider(provider("b", &url), None, None)
            .await
            .unwrap();
        let mut lan = provider("bl", &url);
        lan.local_network = true;
        assert_eq!(
            invalid(app.save_custom_provider(lan, None, None).await),
            format!(
                "On my local network can't be used with {}'s server",
                row.name
            )
        );
    }
    for name in ["a", "c"] {
        app.save_custom_provider(provider(name, "https://a.example/v1"), None, None)
            .await
            .unwrap();
    }
    app.save_custom_provider(provider("d", "https://a.example/other"), None, None)
        .await
        .unwrap();
    // Editing a provider on a shared origin saves.
    app.save_custom_provider(
        provider("a", "https://a.example/v2"),
        Some("a".into()),
        None,
    )
    .await
    .unwrap();
    app.save_mcp_server(mcp_input("docs", "https://mcp.example.com/mcp"))
        .await
        .unwrap();
    let r = app
        .save_custom_provider(provider("e", "https://mcp.example.com/v1"), None, None)
        .await;
    assert_eq!(invalid(r), taken("MCP server docs"));
    // The reverse order: the provider first, then the MCP server.
    match app
        .save_mcp_server(mcp_input("other", "https://a.example/mcp"))
        .await
    {
        Err(AppError::Mcp(McpError::Invalid(m))) => assert_eq!(m, taken("a")),
        other => panic!("{other:?}"),
    }
    app.shutdown().await.unwrap();
}

/// Review focus 6: an MCP server on the origin two shipped rows share
/// ([`common::shared_rows`]) is refused naming the first of them, the same each time.
#[tokio::test]
async fn mcp_on_shared_origin_names_first_row() {
    let Some((first, _)) = shared_rows() else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path()).await;
    let url = format!("{}/mcp", first.origin);
    let taken = format!(
        "{} already uses this server; use it, or change the URL",
        first.name
    );
    for _ in 0..2 {
        match app.save_mcp_server(mcp_input("shared", &url)).await {
            Err(AppError::Mcp(McpError::Invalid(m))) => assert_eq!(m, taken),
            other => panic!("{other:?}"),
        }
    }
    app.shutdown().await.unwrap();
}

/// A stored `providers.json` with two providers on one origin opens, and its bytes pass the
/// restore check.
#[test]
fn providers_json_shared_origin_loads() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config");
    std::fs::create_dir_all(&config).unwrap();
    let bytes = serde_json::to_vec(&serde_json::json!({"version": 1, "providers": [
        {"name": "a", "baseUrl": "https://a.example/v1", "localNetwork": false, "key": false,
         "models": []},
        {"name": "c", "baseUrl": "https://a.example/v1", "localNetwork": false, "key": false,
         "models": []}]}))
    .unwrap();
    std::fs::write(config.join("providers.json"), &bytes).unwrap();
    let store = CustomStore::open(&config).unwrap();
    assert_eq!(store.providers().len(), 2);
}

/// Local network is refused on a built-in row's server however the URL is spelled, on every
/// origin a row lists (Review focus 3, 4).
#[test]
fn local_network_refusal_sees_normalized_origin() {
    let store = CustomStore::open(&tempfile::tempdir().unwrap().path().join("c")).unwrap();
    let builtins = pidroid_core::providers::builtin_owners();
    let lan = |url: &str| CustomProvider {
        local_network: true,
        ..provider("z", url)
    };
    if let Some(row) = keyed_row() {
        let text = format!(
            "On my local network can't be used with {}'s server",
            row.name
        );
        let host = row.origin.trim_start_matches("https://").to_string();
        for url in [
            format!("HTTPS://{}:443/v1/", host.to_ascii_uppercase()),
            format!("https://{host}/"),
        ] {
            assert_eq!(
                refused(store.prepare(lan(&url), None, &[], &builtins)),
                text,
                "{url}"
            );
        }
        store
            .prepare(
                lan(&format!("https://{host}:8443/v1")),
                None,
                &[],
                &builtins,
            )
            .unwrap();
    }
    // Every origin a row lists beyond its api_key one.
    for b in pidroid_core::providers::BUILTINS {
        for o in pidroid_core::providers::row_origins(b).into_iter().skip(1) {
            let got = refused(store.prepare(lan(&format!("{o}/v1")), None, &[], &builtins));
            assert!(
                got.starts_with("On my local network can't be used with "),
                "{o}: {got}"
            );
        }
    }
}

/// Edits on a shared origin: turning local network on there is refused; two providers on one
/// URL stay editable.
#[test]
fn edit_rules_shared_origin() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = CustomStore::open(&dir.path().join("c")).unwrap();
    let builtins = pidroid_core::providers::builtin_owners();
    if let Some(row) = keyed_row() {
        let f = provider("f", &format!("{}/v1", row.origin));
        store_save_with(&mut store, f.clone(), None, &builtins);
        let mut lan = f;
        lan.local_network = true;
        assert_eq!(
            refused(store.prepare(lan, Some("f"), &[], &builtins)),
            format!(
                "On my local network can't be used with {}'s server",
                row.name
            )
        );
    }
    for n in ["g", "h"] {
        store_save_with(
            &mut store,
            provider(n, "https://g.example/v1"),
            None,
            &builtins,
        );
    }
    let mut g = provider("g", "https://g.example/v1");
    g.models = vec![model("m1")];
    store_save_with(&mut store, g, Some("g"), &builtins);
    assert_eq!(store.get("g").unwrap().models.len(), 1);
}

fn store_save_with(
    store: &mut CustomStore,
    p: CustomProvider,
    original: Option<&str>,
    builtins: &[(String, String)],
) {
    let prepared = store.prepare(p, original, &[], builtins).unwrap();
    store.commit_prepared(prepared).unwrap();
}

/// A save whose config write fails changes nothing: the file and the list stay as they were.
#[tokio::test]
async fn atomic_write() {
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path()).await;
    app.save_custom_provider(provider("x", "https://x.example/v1"), None, None)
        .await
        .unwrap();
    let file = dir.path().join("config/providers.json");
    let before = std::fs::read(&file).unwrap();
    let config = dir.path().join("config");
    let Some(guard) = Unwritable::new(&config) else {
        eprintln!("skipped: cannot make {} unwritable here", config.display());
        app.shutdown().await.unwrap();
        return;
    };
    let mut edit = provider("x", "https://x.example/v1");
    edit.models = vec![model("m")];
    let r = app.save_custom_provider(edit, Some("x".into()), None).await;
    let added = app
        .save_custom_provider(provider("y", "https://y.example"), None, None)
        .await;
    drop(guard);
    assert!(
        matches!(r, Err(AppError::Providers(ProvidersError::Io(_)))),
        "{r:?}"
    );
    assert!(matches!(
        added,
        Err(AppError::Providers(ProvidersError::Io(_)))
    ));
    assert_eq!(std::fs::read(&file).unwrap(), before);
    let x = ui(&app, "custom-x").await;
    assert_eq!(x.model_count, 0);
    assert!(app
        .providers()
        .await
        .unwrap()
        .iter()
        .all(|p| p.id != "custom-y"));
    assert!(routes(&app).await.iter().all(|r| r.provider != "custom-y"));
    app.shutdown().await.unwrap();
}

#[tokio::test]
async fn base_url_change_drops_key() {
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path()).await;
    app.save_custom_provider(keyed("x", "https://x.example/v1"), None, key(TEST_KEY))
        .await
        .unwrap();
    assert_eq!(
        ui(&app, "custom-x").await.status,
        UiProviderStatus::KeyStored
    );
    assert!(secret_names(&app)
        .await
        .contains(&"provider-custom-x".to_string()));
    app.save_custom_provider(
        keyed("x", "https://moved.example/v1"),
        Some("x".into()),
        None,
    )
    .await
    .unwrap();
    let x = ui(&app, "custom-x").await;
    assert_eq!((x.status, x.has_key), (UiProviderStatus::KeyNeeded, false));
    assert!(!secret_names(&app)
        .await
        .contains(&"provider-custom-x".to_string()));
    // A new key with the URL change is stored for the new URL.
    app.save_custom_provider(
        keyed("x", "https://again.example/v1"),
        Some("x".into()),
        key(TEST_KEY),
    )
    .await
    .unwrap();
    let s = app
        .secrets()
        .await
        .unwrap()
        .into_iter()
        .find(|s| s.name == "provider-custom-x")
        .unwrap();
    assert_eq!(s.origins, ["https://again.example"]);
    app.shutdown().await.unwrap();
}

#[tokio::test]
async fn models_and_local_network_edit_keep_key() {
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path()).await;
    let mut x = keyed("x", "https://x.example/v1");
    app.save_custom_provider(x.clone(), None, key(TEST_KEY))
        .await
        .unwrap();
    x.models.push(model("n"));
    x.local_network = true;
    app.save_custom_provider(x, Some("x".into()), None)
        .await
        .unwrap();
    let ux = ui(&app, "custom-x").await;
    assert_eq!(
        (ux.status, ux.model_count),
        (UiProviderStatus::KeyStored, 2)
    );
    assert_eq!(ux.local_network, Some(true));
    app.shutdown().await.unwrap();
}

#[tokio::test]
async fn empty_key_field_keeps_key() {
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path()).await;
    let x = keyed("x", "https://x.example/v1");
    app.save_custom_provider(x.clone(), None, key(TEST_KEY))
        .await
        .unwrap();
    app.save_custom_provider(x.clone(), Some("x".into()), key(""))
        .await
        .unwrap();
    assert_eq!(
        ui(&app, "custom-x").await.status,
        UiProviderStatus::KeyStored
    );
    app.save_custom_provider(x, Some("x".into()), None)
        .await
        .unwrap();
    assert_eq!(
        ui(&app, "custom-x").await.status,
        UiProviderStatus::KeyStored
    );
    app.shutdown().await.unwrap();
}

#[tokio::test]
async fn takes_key_off_removes_key() {
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path()).await;
    let mut x = keyed("x", "https://x.example/v1");
    app.save_custom_provider(x.clone(), None, key(TEST_KEY))
        .await
        .unwrap();
    x.key = false;
    app.save_custom_provider(x, Some("x".into()), None)
        .await
        .unwrap();
    let ux = ui(&app, "custom-x").await;
    assert_eq!(
        (ux.status, ux.has_key, ux.takes_key),
        (UiProviderStatus::NoKeyNeeded, false, false)
    );
    assert!(!secret_names(&app)
        .await
        .contains(&"provider-custom-x".to_string()));
    app.shutdown().await.unwrap();
}

#[tokio::test]
async fn key_rule_failure_saves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let app = stopped(dir.path());
    let r = app
        .save_custom_provider(keyed("x", "https://x.example/v1"), None, key("a b"))
        .await;
    assert_eq!(invalid(r), KEY_RULE);
    assert!(!dir.path().join("config/providers.json").exists());
    // An edit with a bad key leaves the saved provider and its key as they were.
    let x = keyed("x", "https://x.example/v1");
    app.save_custom_provider(x.clone(), None, key(TEST_KEY))
        .await
        .unwrap();
    let before = std::fs::read(dir.path().join("config/providers.json")).unwrap();
    let moved = keyed("x", "https://moved.example/v1");
    let r = app
        .save_custom_provider(moved, Some("x".into()), key("bad\nkey"))
        .await;
    assert_eq!(invalid(r), KEY_RULE);
    assert_eq!(
        std::fs::read(dir.path().join("config/providers.json")).unwrap(),
        before
    );
    assert_eq!(
        ui(&app, "custom-x").await.status,
        UiProviderStatus::KeyStored
    );
}

/// C18: the config is written, then the key; a key write that fails leaves the provider saved
/// (and routed), showing `Key needed`, and the save reports it.
#[tokio::test]
async fn failed_key_write_leaves_key_needed() {
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path()).await;
    let keys = dir.path().join("keys");
    let Some(guard) = Unwritable::new(&keys) else {
        eprintln!("skipped: cannot make {} unwritable here", keys.display());
        app.shutdown().await.unwrap();
        return;
    };
    let r = app
        .save_custom_provider(keyed("x", "https://x.example/v1"), None, key(TEST_KEY))
        .await;
    drop(guard);
    match r {
        Err(AppError::Failed(m)) => {
            assert!(
                m.starts_with("Provider saved, but the key could not be stored: "),
                "{m}"
            );
            assert!(m.ends_with(". Enter it again."), "{m}");
            assert!(!m.contains(TEST_KEY), "{m}");
            // The reason names no device path (C18).
            assert!(!m.contains('/'), "{m}");
        }
        other => panic!("{other:?}"),
    }
    let x = ui(&app, "custom-x").await;
    assert_eq!((x.status, x.has_key), (UiProviderStatus::KeyNeeded, false));
    assert_eq!(x.status_text, "Key needed");
    assert!(routes(&app).await.iter().any(|r| r.provider == "custom-x"));
    app.shutdown().await.unwrap();
}

/// A cipher that seals with `inner` until `fail` is set, then refuses to seal; opening always
/// works. A key write then fails while a removal (no sealing) still succeeds.
struct SealGate {
    inner: Arc<dyn SecretCipher>,
    fail: Arc<AtomicBool>,
}

impl SecretCipher for SealGate {
    fn seal(&self, plain: &[u8], aad: &[u8]) -> Result<Vec<u8>, SecretError> {
        if self.fail.load(Ordering::SeqCst) {
            return Err(SecretError::Cipher("sealing refused (test)".into()));
        }
        self.inner.seal(plain, aad)
    }

    fn open(&self, sealed: &[u8], aad: &[u8]) -> Result<Zeroizing<Vec<u8>>, SecretError> {
        self.inner.open(sealed, aad)
    }
}

/// C8, C18: an edit that moves a keyed provider to another base path on the same origin drops
/// its key before the new one is written, so a failed write leaves no key (`Key needed`), not
/// the old key still bound to the origin and sent on the new route.
#[tokio::test]
async fn failed_key_write_on_base_path_edit_drops_old_key() {
    let dir = tempfile::tempdir().unwrap();
    let fail = Arc::new(AtomicBool::new(false));
    let mut cfg = test_config(dir.path(), NO_SERVER);
    cfg.cipher = Arc::new(SealGate {
        inner: cfg.cipher.clone(),
        fail: fail.clone(),
    });
    let app = App::new(AppConfig::new(cfg, RecordingPlatform::new()));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    app.save_custom_provider(keyed("x", "https://x.example/v1"), None, key(TEST_KEY))
        .await
        .unwrap();
    assert_eq!(
        ui(&app, "custom-x").await.status,
        UiProviderStatus::KeyStored
    );
    fail.store(true, Ordering::SeqCst);
    let r = app
        .save_custom_provider(
            keyed("x", "https://x.example/v2"),
            Some("x".into()),
            key("new-key"),
        )
        .await;
    fail.store(false, Ordering::SeqCst);
    match r {
        Err(AppError::Failed(m)) => {
            assert!(
                m.starts_with("Provider saved, but the key could not be stored: "),
                "{m}"
            );
            assert!(m.ends_with(". Enter it again."), "{m}");
            assert!(!m.contains('/'), "{m}");
        }
        other => panic!("{other:?}"),
    }
    let x = ui(&app, "custom-x").await;
    assert_eq!(x.base_url.as_deref(), Some("https://x.example/v2"));
    assert_eq!((x.status, x.has_key), (UiProviderStatus::KeyNeeded, false));
    assert!(
        !secret_names(&app)
            .await
            .contains(&"provider-custom-x".to_string()),
        "the old key is gone"
    );
    app.shutdown().await.unwrap();
}

#[tokio::test]
async fn failed_config_write_leaves_key_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path()).await;
    app.save_custom_provider(keyed("x", "https://x.example/v1"), None, key(TEST_KEY))
        .await
        .unwrap();
    let config = dir.path().join("config");
    let Some(guard) = Unwritable::new(&config) else {
        eprintln!("skipped: cannot make {} unwritable here", config.display());
        app.shutdown().await.unwrap();
        return;
    };
    let r = app
        .save_custom_provider(
            keyed("x", "https://moved.example/v1"),
            Some("x".into()),
            None,
        )
        .await;
    let d = app.delete_custom_provider("x").await;
    drop(guard);
    assert!(
        matches!(r, Err(AppError::Providers(ProvidersError::Io(_)))),
        "{r:?}"
    );
    assert!(
        matches!(d, Err(AppError::Providers(ProvidersError::Io(_)))),
        "{d:?}"
    );
    let x = ui(&app, "custom-x").await;
    assert_eq!(x.base_url.as_deref(), Some("https://x.example/v1"));
    assert_eq!(x.status, UiProviderStatus::KeyStored);
    assert!(secret_names(&app)
        .await
        .contains(&"provider-custom-x".to_string()));
    app.shutdown().await.unwrap();
}

#[tokio::test]
async fn delete_removes_key() {
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path()).await;
    app.save_custom_provider(keyed("x", "https://x.example/v1"), None, key(TEST_KEY))
        .await
        .unwrap();
    app.delete_custom_provider("x").await.unwrap();
    assert!(app
        .providers()
        .await
        .unwrap()
        .iter()
        .all(|p| p.id != "custom-x"));
    assert!(!secret_names(&app)
        .await
        .contains(&"provider-custom-x".to_string()));
    assert!(routes(&app).await.iter().all(|r| r.provider != "custom-x"));
    let r = app.delete_custom_provider("x").await;
    assert!(
        matches!(r, Err(AppError::Providers(ProvidersError::Invalid(_)))),
        "{r:?}"
    );
    // Re-added on the same server, it does not find an old key.
    app.save_custom_provider(keyed("x", "https://x.example/v1"), None, None)
        .await
        .unwrap();
    assert_eq!(
        ui(&app, "custom-x").await.status,
        UiProviderStatus::KeyNeeded
    );
    app.shutdown().await.unwrap();
}

#[tokio::test]
async fn statuses() {
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path()).await;
    app.save_custom_provider(provider("a", "https://a.example"), None, None)
        .await
        .unwrap();
    app.save_custom_provider(keyed("b", "https://b.example"), None, None)
        .await
        .unwrap();
    app.save_custom_provider(keyed("c", "https://c.example"), None, key(TEST_KEY))
        .await
        .unwrap();
    let mut d = provider("d", "https://d.example");
    d.models = vec![model("m")];
    app.save_custom_provider(d, None, None).await.unwrap();
    let want = [
        ("custom-a", UiProviderStatus::NoModels, "No models"),
        ("custom-b", UiProviderStatus::KeyNeeded, "Key needed"),
        ("custom-c", UiProviderStatus::KeyStored, "Key stored"),
        ("custom-d", UiProviderStatus::NoKeyNeeded, "No key needed"),
    ];
    for (id, status, text) in want {
        let p = ui(&app, id).await;
        assert_eq!((p.status, p.status_text.as_str()), (status, text), "{id}");
        assert_eq!(p.kind, "custom");
        assert_eq!(p.name, &id["custom-".len()..]);
        assert_eq!((p.key_hint, p.key_help), (None, None));
    }
    let c = ui(&app, "custom-c").await;
    assert_eq!(c.origin_host, "c.example");
    assert_eq!(c.base_url.as_deref(), Some("https://c.example"));
    assert_eq!(c.models.as_ref().map(Vec::len), Some(1));
    if let Some(row) = keyed_row() {
        let p = ui(&app, &row.id).await;
        assert_eq!(
            (
                p.status,
                p.status_text.as_str(),
                p.kind.as_str(),
                p.name.as_str()
            ),
            (
                UiProviderStatus::KeyStored,
                "Key stored",
                "builtin",
                row.name.as_str()
            )
        );
        assert!(p.has_key && p.takes_key);
        assert_eq!(
            Some(p.origin_host.as_str()),
            row.origin.strip_prefix("https://")
        );
        let b = builtin(&row.id).unwrap();
        assert_eq!(p.key_hint.as_deref(), b.key_hint);
        assert_eq!(p.key_help, Some(b.key_help()));
        assert_eq!((p.base_url, p.local_network, p.models), (None, None, None));
    }
    if let Some(row) = other_row() {
        let p = ui(&app, &row.id).await;
        assert_eq!(
            (p.status, p.status_text.as_str(), p.has_key),
            (UiProviderStatus::NoKey, "No key", false)
        );
    }
    // Built-ins in table order, then custom providers by name, then the built-in extensions'
    // providers.
    let ids: Vec<String> = app
        .providers()
        .await
        .unwrap()
        .into_iter()
        .map(|p| p.id)
        .collect();
    let mut want: Vec<String> = common::builtin_rows().into_iter().map(|r| r.id).collect();
    want.extend(
        [
            "custom-a",
            "custom-b",
            "custom-c",
            "custom-d",
            "ext-tinfoil",
        ]
        .map(String::from),
    );
    assert_eq!(ids, want);
    app.shutdown().await.unwrap();
}

/// An `oauth` credential bound to a method the row does not list is no credential.
#[tokio::test]
async fn oauth_credential_not_usable() {
    let Some(row) = keyed_row() else { return };
    let dir = tempfile::tempdir().unwrap();
    {
        let dd = Arc::new(DataDir::open(dir.path().to_path_buf()).unwrap());
        let policy = PolicyStore::in_data_dir(dd.clone()).unwrap();
        let secrets = SecretStore::open(dd.secrets_file(), test_cipher(dir.path()), policy);
        let mut binding = builtin_binding(builtin(&row.id).unwrap()).unwrap();
        binding.method = "unlisted_oauth".into();
        let oauth = Credential::Oauth(OAuthCredential {
            method: "unlisted_oauth".into(),
            access: Zeroizing::new("test-access".into()),
            refresh: Zeroizing::new("test-refresh".into()),
            expires_ms: i64::MAX,
            account: None,
            scopes: None,
            meta: None,
        });
        secrets.debug_put_credential(binding, oauth).unwrap();
    }
    let reg = registry_of(dir.path());
    assert!(!reg.has_usable_credential(&row.id));
    assert!(!reg.usable().contains(&row.id));
    assert!(!reg.routed().contains(&row.id));
    assert!(reg.routes().iter().all(|r| r.provider != row.id));
    let app = stopped(dir.path());
    let p = ui(&app, &row.id).await;
    assert_eq!(
        (p.status, p.has_key, p.active_method),
        (UiProviderStatus::NoKey, false, None)
    );
}

/// Settings' methods: a built-in's OAuth methods in table order, then `API key`; a row without
/// one, and every custom provider, has `API key` alone.
#[tokio::test]
async fn ui_methods_order() {
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path()).await;
    app.save_custom_provider(keyed("x", "https://x.example"), None, key(TEST_KEY))
        .await
        .unwrap();
    app.save_custom_provider(keyed("y", "https://y.example"), None, None)
        .await
        .unwrap();
    let method = |id: &str, kind, label: &str| UiAuthMethod {
        id: id.into(),
        kind,
        label: label.into(),
    };
    let api_key = method("api_key", UiAuthKind::ApiKey, "API key");
    let list = app.providers().await.unwrap();
    for p in &list {
        match p.id.as_str() {
            "openai" => assert_eq!(
                p.methods,
                [
                    method("chatgpt", UiAuthKind::OAuth, "Sign in with ChatGPT"),
                    api_key.clone()
                ]
            ),
            "openrouter" => assert_eq!(
                p.methods,
                [
                    method(
                        "openrouter_oauth",
                        UiAuthKind::OAuth,
                        "Sign in with OpenRouter"
                    ),
                    api_key.clone()
                ]
            ),
            _ => assert_eq!(p.methods, std::slice::from_ref(&api_key), "{}", p.id),
        }
        let active = p.has_key.then(|| "api_key".to_string());
        assert_eq!(p.active_method, active, "{}", p.id);
        assert_eq!(p.account_label, None);
    }
    let anthropic = list.iter().find(|p| p.id == "anthropic").unwrap();
    assert_eq!(anthropic.methods, [api_key]);
    app.shutdown().await.unwrap();
}

/// A `Registry` of `customs`-free state with `credential` stored under `binding`.
fn registry_with(binding: SecretBinding, credential: Credential) -> Registry {
    let dir = tempfile::tempdir().unwrap();
    let dd = Arc::new(DataDir::open(dir.path().to_path_buf()).unwrap());
    let policy = PolicyStore::in_data_dir(dd.clone()).unwrap();
    let secrets = SecretStore::open(dd.secrets_file(), test_cipher(dir.path()), policy);
    secrets.put_credential(binding, credential).unwrap();
    Registry::new(Vec::new(), Vec::new(), secrets.list().unwrap())
}

fn chatgpt_tokens(refresh: &str) -> Credential {
    Credential::Oauth(OAuthCredential {
        method: "chatgpt".into(),
        access: Zeroizing::new("test-access".into()),
        refresh: Zeroizing::new(refresh.into()),
        expires_ms: i64::MAX,
        account: None,
        scopes: None,
        meta: None,
    })
}

#[test]
fn signed_in_credential_counted() {
    let b = builtin("openai").unwrap();
    let reg = registry_with(oauth_binding(b, &CHATGPT), chatgpt_tokens("test-refresh"));
    let s = reg.status("openai").unwrap();
    assert_eq!((s, s.text()), (ProviderStatus::SignedIn, "Signed in"));
    assert!(reg.has_usable_credential("openai"));
    assert!(!reg.is_expired("openai"));
    assert_eq!(reg.active_method("openai"), Some("chatgpt"));
    let route = reg.routes().into_iter().find(|r| r.provider == "openai");
    assert_eq!(route.unwrap().origin, "https://api.openai.com");
    assert!(reg.routed().contains(&"openai".to_string()));
}

#[test]
fn openrouter_key_from_sign_in() {
    let b = builtin("openrouter").unwrap();
    let reg = registry_with(
        method_binding(b, "openrouter_oauth").unwrap(),
        Credential::ApiKey {
            key: Zeroizing::new(TEST_KEY.into()),
        },
    );
    assert_eq!(reg.status("openrouter"), Some(ProviderStatus::SignedIn));
    assert!(reg.has_usable_credential("openrouter"));
    assert_eq!(reg.active_method("openrouter"), Some("openrouter_oauth"));
}

#[test]
fn expired_credential() {
    let b = builtin("openai").unwrap();
    let reg = registry_with(
        oauth_binding(b, &CHATGPT),
        Credential::Oauth(OAuthCredential::expired_shape("chatgpt", None)),
    );
    let s = reg.status("openai").unwrap();
    assert_eq!((s, s.text()), (ProviderStatus::Expired, "Sign in again"));
    assert!(reg.is_expired("openai"));
    assert!(!reg.has_usable_credential("openai"));
    assert!(reg.routes().iter().all(|r| r.provider != "openai"));
    assert!(!reg.routed().contains(&"openai".to_string()));
}

/// A method the row does not list, or a kind that does not fit the method, counts for nothing.
#[test]
fn unlisted_method_ignored() {
    let anthropic = builtin("anthropic").unwrap();
    let mut b = builtin_binding(anthropic).unwrap();
    b.method = "chatgpt".into();
    let reg = registry_with(b.clone(), chatgpt_tokens("test-refresh"));
    assert_eq!(reg.status("anthropic"), Some(ProviderStatus::NoKey));
    let reg = registry_with(
        b,
        Credential::ApiKey {
            key: Zeroizing::new(TEST_KEY.into()),
        },
    );
    assert_eq!(reg.status("anthropic"), Some(ProviderStatus::NoKey));
    assert!(!reg.has_usable_credential("anthropic"));
}

/// C16 and Decision 3: a saved custom provider has its route, and `model:` for it is allowed,
/// from the moment it is saved; it is usable only with a model and (if it takes one) its key.
#[tokio::test]
async fn routes_from_save() {
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path()).await;
    app.save_custom_provider(provider("x", "https://x.example/v1"), None, None)
        .await
        .unwrap();
    app.save_custom_provider(keyed("y", "https://y.example"), None, None)
        .await
        .unwrap();
    let all = routes(&app).await;
    let x = provider("x", "https://x.example/v1").route();
    assert!(all.contains(&x), "{all:?}");
    assert!(
        all.contains(&keyed("y", "https://y.example").route()),
        "{all:?}"
    );
    let list = broker_list(&app).await;
    for id in ["custom-x", "custom-y"] {
        assert!(list.contains(&id.to_string()), "{list:?}");
    }
    app.shutdown().await.unwrap();
    let reg = registry_of(dir.path());
    for id in ["custom-x", "custom-y"] {
        assert!(reg.routed().contains(&id.to_string()));
        assert!(!reg.usable().contains(&id.to_string()));
    }
    assert_eq!(
        reg.provider_origins()
            .into_iter()
            .filter(|(o, _)| o == "https://x.example")
            .collect::<Vec<_>>(),
        [("https://x.example".to_string(), "x".to_string())]
    );
}

/// C4: with the agent running, provider saves, deletes and key changes apply without a
/// restart, and all build routes and the broker list from one registry: a key change keeps
/// every saved custom provider's route.
#[tokio::test]
async fn live_apply() {
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path()).await;
    let boots = app.with_agent(async |a| a.debug_boots()).await.unwrap();
    let x = provider("x", "https://x.example/v1");
    app.save_custom_provider(x.clone(), None, None)
        .await
        .unwrap();
    assert!(routes(&app).await.contains(&x.route()));
    assert!(broker_list(&app).await.contains(&"custom-x".to_string()));

    if let Some(row) = other_row() {
        app.set_provider_key(&row.id, TEST_KEY).await.unwrap();
        let after = routes(&app).await;
        assert!(
            after.contains(&x.route()),
            "a key change kept the custom route"
        );
        assert!(after.iter().any(|r| r.provider == row.id), "{after:?}");
        assert!(broker_list(&app).await.contains(&row.id));
        app.remove_provider_credential(&row.id).await.unwrap();
        let after = routes(&app).await;
        assert!(after.contains(&x.route()));
        assert!(after.iter().all(|r| r.provider != row.id));
        assert!(!broker_list(&app).await.contains(&row.id));
    }
    // A key for the custom provider itself, then its deletion.
    let y = keyed("y", "https://y.example/v1");
    app.save_custom_provider(y.clone(), None, None)
        .await
        .unwrap();
    app.set_provider_key("custom-y", TEST_KEY).await.unwrap();
    assert_eq!(
        ui(&app, "custom-y").await.status,
        UiProviderStatus::KeyStored
    );
    assert!(routes(&app).await.contains(&y.route()));
    app.delete_custom_provider("x").await.unwrap();
    let after = routes(&app).await;
    assert!(!after.contains(&x.route()));
    assert!(after.contains(&y.route()));
    assert!(!broker_list(&app).await.contains(&"custom-x".to_string()));
    assert_eq!(
        app.with_agent(async |a| a.debug_boots()).await.unwrap(),
        boots,
        "no restart"
    );
    // A key for a provider that is not a built-in or a saved keyed custom one is refused.
    for id in ["custom-x", "custom-ghost", "nope"] {
        let r = app.set_provider_key(id, TEST_KEY).await;
        assert!(matches!(r, Err(AppError::Invalid(_))), "{id}: {r:?}");
    }
    app.shutdown().await.unwrap();
}

#[tokio::test]
async fn remove_secret_refuses_provider_keys() {
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path()).await;
    app.save_custom_provider(keyed("x", "https://x.example"), None, key(TEST_KEY))
        .await
        .unwrap();
    let mut cases = vec![("provider-custom-x".to_string(), "x".to_string())];
    if let Some(row) = keyed_row() {
        cases.push((format!("provider-{}", row.id), row.name));
    }
    for (secret, name) in cases {
        match app.remove_secret(&secret).await {
            Err(AppError::ProviderKey(m)) => assert_eq!(
                m,
                format!("This is the {name} provider key; remove it in Settings → Providers")
            ),
            other => panic!("{other:?}"),
        }
        assert!(secret_names(&app).await.contains(&secret));
    }
    app.shutdown().await.unwrap();
}

#[tokio::test]
async fn remove_provider_credential_removes_key() {
    let dir = tempfile::tempdir().unwrap();
    let app = running(dir.path()).await;
    if let Some(row) = keyed_row() {
        app.remove_provider_credential(&row.id).await.unwrap();
        let p = ui(&app, &row.id).await;
        assert_eq!((p.status, p.has_key), (UiProviderStatus::NoKey, false));
        assert!(!secret_names(&app)
            .await
            .contains(&format!("provider-{}", row.id)));
    }
    app.save_custom_provider(keyed("x", "https://x.example"), None, key(TEST_KEY))
        .await
        .unwrap();
    app.remove_provider_credential("custom-x").await.unwrap();
    assert_eq!(
        ui(&app, "custom-x").await.status,
        UiProviderStatus::KeyNeeded
    );
    let r = app.remove_provider_credential("custom-ghost").await;
    assert!(matches!(r, Err(AppError::Invalid(_))), "{r:?}");
    app.shutdown().await.unwrap();
}

/// Without a running agent, the calls work on the data directory; a key for a built-in boots
/// the agent (Task 3's gate), and so does a custom provider saved usable (Task 8, Decision 8).
#[tokio::test]
async fn saves_while_stopped_and_key_boots() {
    let dir = tempfile::tempdir().unwrap();
    let app = stopped(dir.path());
    assert_eq!(
        within("start", app.start(false)).await,
        AppStatus::MissingKey
    );
    app.save_custom_provider(
        CustomProvider {
            models: Vec::new(),
            ..keyed("x", "https://x.example")
        },
        None,
        key(TEST_KEY),
    )
    .await
    .unwrap();
    assert_eq!(
        ui(&app, "custom-x").await.status,
        UiProviderStatus::NoModels
    );
    assert_eq!(
        app.status(),
        AppStatus::MissingKey,
        "a custom provider without models is not usable"
    );
    let status = within(
        "save usable",
        app.save_custom_provider(keyed("x", "https://x.example"), Some("x".into()), None),
    )
    .await
    .unwrap();
    assert_eq!(status, AppStatus::Running, "a usable custom provider boots");
    assert_eq!(
        ui(&app, "custom-x").await.status,
        UiProviderStatus::KeyStored
    );
    let Some(row) = keyed_row() else { return };
    let status = within("key", app.set_provider_key(&row.id, TEST_KEY))
        .await
        .unwrap();
    assert_eq!(status, AppStatus::Running);
    let all = routes(&app).await;
    assert!(
        all.contains(&keyed("x", "https://x.example").route()),
        "{all:?}"
    );
    assert!(all.iter().any(|r| r.provider == row.id));
    app.shutdown().await.unwrap();
}

/// Task 8 review: while `Failed` with the failed agent still in the slot, a custom provider save
/// first recovers as `set_provider_key` does: the failed agent is closed and, with a usable
/// provider, the core boots again with the saved provider.
#[tokio::test(flavor = "multi_thread")]
async fn save_custom_provider_recovers_failed() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = test_config(dir.path(), NO_SERVER);
    cfg.close_timeout = std::time::Duration::from_secs(1);
    let app = App::new(AppConfig::new(cfg, RecordingPlatform::new()));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    // A resume held past the close timeout makes the shutdown time out: `Failed`, its agent
    // left in the slot.
    let settled = within("resumes settle", async {
        let mut last = app.debug_resume_calls();
        loop {
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            let now = app.debug_resume_calls();
            if now == last && now > 0 {
                return now;
            }
            last = now;
        }
    })
    .await;
    let gate = Arc::new(tokio::sync::Notify::new());
    let g = gate.clone();
    app.with_agent(async move |a| a.debug_hold_resume(Some(g)))
        .await
        .unwrap();
    app.alarm();
    within("held resume", async {
        while app.debug_resume_calls() < settled + 1 {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(app.shutdown().await.is_err());
    assert!(
        matches!(app.status(), AppStatus::Failed(_)),
        "{:?}",
        app.status()
    );
    gate.notify_one();

    let saved = within(
        "save",
        app.save_custom_provider(
            CustomProvider {
                local_network: true,
                ..provider("lan", "http://127.0.0.1:11434/v1")
            },
            None,
            None,
        ),
    )
    .await
    .unwrap();
    assert_eq!(saved, AppStatus::Running);
    assert_eq!(app.status(), AppStatus::Running);
    let ids = app
        .with_agent(async |a| a.debug_model_providers())
        .await
        .unwrap();
    assert!(ids.contains(&"custom-lan".to_string()), "{ids:?}");
    app.shutdown().await.unwrap();
}

/// `boot_providers` tells the runtime how a signed-in built-in's credential arrives (C19): `oauth` for tokens,
/// `api_key` for a key (an OpenRouter sign-in is a key), and neither placeholder nor kind once expired.
#[test]
fn boot_providers_credential_kind() {
    let entry = |reg: &Registry, id: &str| {
        reg.boot_providers()
            .into_iter()
            .find(|p| p["id"] == id)
            .unwrap()
    };
    let openai = builtin("openai").unwrap();
    let reg = registry_with(
        oauth_binding(openai, &CHATGPT),
        chatgpt_tokens("test-refresh"),
    );
    let p = entry(&reg, "openai");
    assert_eq!(p["credential"], "oauth");
    assert_eq!(p["placeholder"], "pidroid-secret:provider-openai");

    let router = builtin("openrouter").unwrap();
    let reg = registry_with(
        method_binding(router, "openrouter_oauth").unwrap(),
        Credential::ApiKey {
            key: Zeroizing::new(TEST_KEY.into()),
        },
    );
    let p = entry(&reg, "openrouter");
    assert_eq!(p["credential"], "api_key");
    assert!(p["placeholder"].is_string());

    let reg = registry_with(
        oauth_binding(openai, &CHATGPT),
        Credential::Oauth(OAuthCredential::expired_shape("chatgpt", None)),
    );
    let p = entry(&reg, "openai");
    assert!(
        p.get("placeholder").is_none() && p.get("credential").is_none() && p.get("env").is_none()
    );
}
