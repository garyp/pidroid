//! The sealed secret store, its cipher and the binding presets (Phase 1a Task 12a).

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;

use pidroid_core::egress::{check_and_substitute, PreparedHeader, PreparedRequest, SecretBinding};
use pidroid_core::policy::PolicyStore;
use pidroid_core::secrets::{ApiPreset, FileKeyCipher, SecretError, SecretStore, SECRETS_FILE};

/// A test value only; never a real key.
const VALUE: &str = "test-secret-value-0123456789";

/// A store over `<root>/keys/secrets.sealed`, keyed by a `FileKeyCipher` in `<root>/<keys>`,
/// auditing to `<root>/policy/policy.db`.
fn store_at(root: &Path, keys: &str) -> (Arc<PolicyStore>, SecretStore) {
    let policy = PolicyStore::open(&root.join("policy/policy.db")).unwrap();
    let cipher = FileKeyCipher::open_or_create(&root.join(keys)).unwrap();
    let store = SecretStore::open(sealed_path(root), Arc::new(cipher), policy.clone());
    (policy, store)
}

fn sealed_path(root: &Path) -> std::path::PathBuf {
    root.join("keys").join(SECRETS_FILE)
}

fn binding(name: &str) -> SecretBinding {
    ApiPreset::AnthropicMessages.binding(
        name,
        vec!["https://api.anthropic.com".into()],
        Some("anthropic".into()),
    )
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// The sealed file, parsed.
fn sealed_json(root: &Path) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(sealed_path(root)).unwrap()).unwrap()
}

fn write_json(root: &Path, v: &serde_json::Value) {
    std::fs::write(sealed_path(root), serde_json::to_vec(v).unwrap()).unwrap();
}

#[test]
fn sealed_at_rest() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    {
        let (policy, store) = store_at(root, "keys");
        store.set(binding("anthropic"), VALUE).unwrap();
        let bytes = std::fs::read(sealed_path(root)).unwrap();
        assert!(!contains(&bytes, VALUE.as_bytes()));
        assert!(!contains(&bytes, b"api.anthropic.com"));
        assert_eq!(sealed_json(root)["format"], 1);
        let listed = store.list().unwrap();
        assert_eq!(listed, vec![binding("anthropic")]);
        assert!(!format!("{listed:?}").contains(VALUE));
        let tail = policy.audit_tail(1).unwrap();
        assert_eq!(tail[0].kind, "SecretChanged");
        assert_eq!(
            tail[0].detail,
            serde_json::json!({"name": "anthropic", "removed": false})
        );
    }
    {
        let (_policy, store) = store_at(root, "keys");
        let got = store.bindings_with_values_for_test().unwrap();
        assert_eq!(got, vec![(binding("anthropic"), VALUE.to_string())]);
    }
    {
        let (_policy, store) = store_at(root, "other-keys");
        assert!(matches!(
            store.bindings_with_values_for_test(),
            Err(SecretError::Cipher(_))
        ));
        // The binding is sealed too, so listing needs the key.
        assert!(matches!(store.list(), Err(SecretError::Cipher(_))));
    }
}

#[test]
fn missing_file_holds_no_secrets() {
    let tmp = tempfile::tempdir().unwrap();
    let (_policy, store) = store_at(tmp.path(), "keys");
    assert!(store.list().unwrap().is_empty());
    assert!(store.bindings_with_values_for_test().unwrap().is_empty());
    store.remove("absent").unwrap();
    assert!(!sealed_path(tmp.path()).exists());
}

#[test]
fn unknown_format_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let (_policy, store) = store_at(root, "keys");
    store.set(binding("a"), "value-a").unwrap();
    let mut v = sealed_json(root);
    v["format"] = 2.into();
    write_json(root, &v);
    let err = store.list().unwrap_err();
    assert!(matches!(err, SecretError::Cipher(_)), "{err}");
    assert!(
        err.to_string().contains("delete the data directory"),
        "{err}"
    );
    // A later change refuses too, rather than overwriting what it cannot read.
    assert!(matches!(
        store.set(binding("b"), "value-b"),
        Err(SecretError::Cipher(_))
    ));
    assert_eq!(sealed_json(root)["format"], 2);
}

#[test]
fn secrets_file_mode() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let (_policy, store) = store_at(root, "keys");
    store.set(binding("anthropic"), VALUE).unwrap();
    let meta = std::fs::metadata(sealed_path(root)).unwrap();
    assert_eq!(meta.permissions().mode() & 0o777, 0o600);
    assert!(!root.join("keys/secrets.sealed.tmp").exists());
}

#[test]
fn key_file_mode() {
    let tmp = tempfile::tempdir().unwrap();
    let keys = tmp.path().join("keys");
    FileKeyCipher::open_or_create(&keys).unwrap();
    let file = keys.join("secret.key");
    let meta = std::fs::metadata(&file).unwrap();
    assert_eq!(meta.permissions().mode() & 0o777, 0o600);
    assert_eq!(meta.len(), 32);
    let dir_mode = std::fs::metadata(&keys).unwrap().permissions().mode() & 0o777;
    assert_eq!(dir_mode, 0o700);
    // Reopening keeps the same key.
    let first = std::fs::read(&file).unwrap();
    FileKeyCipher::open_or_create(&keys).unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), first);
    // A key file of the wrong length is refused, never replaced.
    std::fs::write(&file, [7u8; 31]).unwrap();
    assert!(matches!(
        FileKeyCipher::open_or_create(&keys),
        Err(SecretError::Cipher(_))
    ));
    assert_eq!(std::fs::read(&file).unwrap(), vec![7u8; 31]);
    // An empty key file (a crash between create and write) sealed nothing: it is replaced.
    std::fs::write(&file, []).unwrap();
    FileKeyCipher::open_or_create(&keys).unwrap();
    let meta = std::fs::metadata(&file).unwrap();
    assert_eq!(meta.len(), 32);
    assert_eq!(meta.permissions().mode() & 0o777, 0o600);
}

#[test]
fn aad_binds_name() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let (_policy, store) = store_at(root, "keys");
    store.set(binding("a"), "value-a").unwrap();
    store.set(binding("b"), "value-b").unwrap();
    let mut v = sealed_json(root);
    v["secrets"]["b"] = v["secrets"]["a"].clone();
    write_json(root, &v);
    assert!(matches!(
        store.bindings_with_values_for_test(),
        Err(SecretError::Cipher(_))
    ));
}

#[test]
fn stale_temp_ignored() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let (_policy, store) = store_at(root, "keys");
    store.set(binding("a"), "value-a").unwrap();
    let tmp_file = root.join("keys/secrets.sealed.tmp");
    std::fs::write(&tmp_file, b"garbage {not json").unwrap();
    assert_eq!(store.list().unwrap(), vec![binding("a")]);
    store.set(binding("b"), "value-b").unwrap();
    assert_eq!(store.list().unwrap(), vec![binding("a"), binding("b")]);
    assert!(!tmp_file.exists());
    // The planted temp file's looser mode does not carry over.
    let mode = std::fs::metadata(sealed_path(root))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn open_removes_stale_temp() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    std::fs::create_dir_all(root.join("keys")).unwrap();
    let tmp_file = root.join("keys/secrets.sealed.tmp");
    std::fs::write(&tmp_file, b"left by a crash").unwrap();
    let (_policy, _store) = store_at(root, "keys");
    assert!(!tmp_file.exists());
}

#[test]
fn remove_and_replace() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let (policy, store) = store_at(root, "keys");
    store.set(binding("a"), "test-v1").unwrap();
    store.set(binding("a"), "test-v2").unwrap();
    assert_eq!(
        store.bindings_with_values_for_test().unwrap(),
        vec![(binding("a"), "test-v2".to_string())]
    );
    assert_eq!(
        policy.audit_tail(1).unwrap()[0].detail,
        serde_json::json!({"name": "a", "removed": false})
    );
    store.remove("a").unwrap();
    assert!(store.list().unwrap().is_empty());
    assert!(sealed_json(root)["secrets"].get("a").is_none());
    let tail = policy.audit_tail(1).unwrap();
    assert_eq!(tail[0].kind, "SecretChanged");
    assert_eq!(
        tail[0].detail,
        serde_json::json!({"name": "a", "removed": true})
    );
    // Removing a missing name does nothing, and audits nothing.
    let rows = policy.audit_tail(100).unwrap().len();
    store.remove("a").unwrap();
    assert_eq!(policy.audit_tail(100).unwrap().len(), rows);
}

#[test]
fn origins_stored_normalized() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let (_policy, store) = store_at(root, "keys");
    let b = ApiPreset::AnthropicMessages.binding(
        "n",
        vec!["HTTPS://userinfo-x:pw-x@API.Example.com:443/some/path".into()],
        None,
    );
    store.set(b, VALUE).unwrap();
    assert_eq!(
        store.list().unwrap()[0].origins,
        vec!["https://api.example.com".to_string()]
    );
}

#[test]
fn presets_bind() {
    let origins = vec!["https://api.example.com".to_string()];
    for (api, preset, header, prefix) in [
        (
            "anthropic-messages",
            ApiPreset::AnthropicMessages,
            "x-api-key",
            "",
        ),
        (
            "openai-completions",
            ApiPreset::OpenAiCompletions,
            "authorization",
            "Bearer ",
        ),
        (
            "google-generative-ai",
            ApiPreset::GoogleGenerativeAi,
            "x-goog-api-key",
            "",
        ),
    ] {
        assert_eq!(ApiPreset::from_api(api), Some(preset));
        let b = preset.binding("n", origins.clone(), None);
        assert_eq!(
            b,
            SecretBinding {
                name: "n".into(),
                origins: origins.clone(),
                header: header.into(),
                prefix: prefix.into(),
                provider: None,
            }
        );
    }
    assert_eq!(ApiPreset::from_api("bedrock-converse-stream"), None);

    let b = ApiPreset::OpenAiCompletions.binding(
        "openai",
        vec!["https://api.openai.com".into()],
        Some("openai".into()),
    );
    let mut req = PreparedRequest {
        method: "POST".into(),
        url: "https://api.openai.com/v1/chat/completions"
            .parse()
            .unwrap(),
        headers: vec![PreparedHeader::new(
            "Authorization",
            "Bearer pidroid-secret:openai",
        )],
        body: None,
    };
    check_and_substitute(&mut req, &[(b, "v".into())]).unwrap();
    assert_eq!(req.headers[0].value, "Bearer v");
}

#[test]
fn invalid_binding_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let (_policy, store) = store_at(tmp.path(), "keys");
    let preset = ApiPreset::AnthropicMessages;
    let bad = [
        preset.binding("x", vec![], None),
        preset.binding("x", vec!["ftp://api.example.com".into()], None),
        preset.binding("x", vec!["file:///etc".into()], None),
        preset.binding("x", vec!["not an origin".into()], None),
        // Plain http would send the key in the clear.
        preset.binding("x", vec!["http://api.example.com".into()], None),
        preset.binding("x", vec!["http://10.0.0.2:8080".into()], None),
        preset.binding("", vec!["https://api.example.com".into()], None),
        preset.binding("a b", vec!["https://api.example.com".into()], None),
    ];
    for b in bad {
        let err = store.set(b.clone(), VALUE).unwrap_err();
        assert!(
            matches!(err, SecretError::InvalidBinding(_)),
            "{b:?}: {err}"
        );
        assert!(!err.to_string().contains(VALUE));
    }
    // A value that cannot be a header value is refused without echoing it.
    let err = store
        .set(binding("x"), "line\r\nX-Injected: 1")
        .unwrap_err();
    assert!(matches!(err, SecretError::InvalidBinding(_)), "{err}");
    assert!(!err.to_string().contains("Injected"));
    assert!(store.list().unwrap().is_empty());
    // Plain http is allowed for loopback only.
    for o in [
        "http://localhost:8080",
        "http://127.0.0.1:9",
        "http://[::1]:9",
    ] {
        store
            .set(preset.binding("local", vec![o.into()], None), VALUE)
            .unwrap();
    }
}
