//! The sealed secret store, its cipher and the binding presets (Phase 1a Task 12a).

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;

use pidroid_core::egress::{check_and_substitute, PreparedHeader, PreparedRequest, SecretBinding};
use pidroid_core::policy::PolicyStore;
use pidroid_core::secrets::{ApiPreset, FileKeyCipher, SecretError, SecretStore};

/// A test value only; never a real key.
const VALUE: &str = "test-secret-value-0123456789";

fn store_at(root: &Path, keys: &str) -> (Arc<PolicyStore>, SecretStore) {
    let policy = PolicyStore::open(&root.join("policy/policy.db")).unwrap();
    let cipher = FileKeyCipher::open_or_create(&root.join(keys)).unwrap();
    (policy.clone(), SecretStore::new(policy, Arc::new(cipher)))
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

/// Every byte of the policy database and its WAL.
fn db_bytes(root: &Path) -> Vec<u8> {
    let mut out = std::fs::read(root.join("policy/policy.db")).unwrap();
    if let Ok(wal) = std::fs::read(root.join("policy/policy.db-wal")) {
        out.extend(wal);
    }
    out
}

#[test]
fn sealed_at_rest() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    {
        let (policy, store) = store_at(root, "keys");
        store.set(binding("anthropic"), VALUE).unwrap();
        assert!(!contains(&db_bytes(root), VALUE.as_bytes()));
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
    assert!(!contains(&db_bytes(root), VALUE.as_bytes()));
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
        // Listing needs no key.
        assert_eq!(store.list().unwrap(), vec![binding("anthropic")]);
    }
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
    let (policy, store) = store_at(tmp.path(), "keys");
    store.set(binding("a"), "value-a").unwrap();
    store.set(binding("b"), "value-b").unwrap();
    let changed = policy
        .execute_for_test(
            "UPDATE secrets SET sealed = (SELECT sealed FROM secrets WHERE name = 'a') \
             WHERE name = 'b'",
        )
        .unwrap();
    assert_eq!(changed, 1);
    assert!(matches!(
        store.bindings_with_values_for_test(),
        Err(SecretError::Cipher(_))
    ));
}

/// The sealed blob of the only stored secret, read through a separate connection.
fn sealed_blob(root: &Path) -> Vec<u8> {
    rusqlite::Connection::open(root.join("policy/policy.db"))
        .unwrap()
        .query_row("SELECT sealed FROM secrets", [], |r| r.get(0))
        .unwrap()
}

#[test]
fn remove_secure_deletes() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let (policy, store) = store_at(root, "keys");
    store.set(binding("anthropic"), VALUE).unwrap();
    let sealed = sealed_blob(root);
    // The nonce prefix is random, so it identifies this sealed value on disk.
    assert!(contains(&db_bytes(root), &sealed[..16]));
    store.remove("anthropic").unwrap();
    // While the store is still open: neither policy.db nor its WAL holds the sealed bytes.
    assert!(!contains(&db_bytes(root), &sealed[..16]));
    assert!(store.list().unwrap().is_empty());
    let tail = policy.audit_tail(1).unwrap();
    assert_eq!(
        tail[0].detail,
        serde_json::json!({"name": "anthropic", "removed": true})
    );
    drop((policy, store));
    assert!(!contains(&db_bytes(root), &sealed[..16]));
}

#[test]
fn replace_scrubs_old_value() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let (_policy, store) = store_at(root, "keys");
    store.set(binding("anthropic"), VALUE).unwrap();
    let old = sealed_blob(root);
    store.set(binding("anthropic"), "test-replacement").unwrap();
    let new = sealed_blob(root);
    assert_ne!(old, new);
    let bytes = db_bytes(root);
    assert!(!contains(&bytes, &old[..16]));
    assert!(contains(&bytes, &new[..16]));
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
    let bytes = db_bytes(root);
    assert!(!contains(&bytes, b"userinfo-x") && !contains(&bytes, b"pw-x"));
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
    // http (not only https) is a valid origin scheme.
    store
        .set(
            preset.binding("local", vec!["http://localhost:8080".into()], None),
            VALUE,
        )
        .unwrap();
}
