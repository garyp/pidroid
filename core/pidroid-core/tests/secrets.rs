//! The sealed secret store, its cipher and the binding presets (Phase 1a Task 12a).

use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use std::collections::BTreeMap;

use base64::Engine as _;
use pidroid_core::egress::auth_http::AuthAnswer;
use pidroid_core::egress::{
    check_and_substitute, AuthSlot, PreparedHeader, PreparedRequest, SecretBinding,
};
use pidroid_core::mcp::{McpAuth, McpServer};
use pidroid_core::policy::PolicyStore;
use pidroid_core::secrets::{
    ApiPreset, Credential, CredentialKind, CredentialState, FileKeyCipher, KeyWrapper,
    OAuthAccount, OAuthCredential, PlainKey, SecretCipher, SecretError, SecretStore, KEY_FILE,
    SECRETS_FILE,
};
use pidroid_core::signin::exchange::{KeyAnswer, TokenAnswer};
use pidroid_core::signin::listener::{Callback, Expect, Outcome};
use pidroid_core::signin::pkce::Pkce;
use pidroid_core::signin::session::SignInSession;
use zeroize::Zeroizing;

/// A test value only; never a real key.
const VALUE: &str = "test-secret-value-0123456789";

/// A store over `<root>/keys/secrets.sealed`, keyed by a `FileKeyCipher` in `<root>/<keys>`,
/// auditing to `<root>/policy/policy.db`.
fn store_at(root: &Path, keys: &str) -> (Arc<PolicyStore>, SecretStore) {
    store_with(root, keys, &PlainKey)
}

/// [`store_at`] with the key file wrapped by `wrapper`.
fn store_with(
    root: &Path,
    keys: &str,
    wrapper: &dyn KeyWrapper,
) -> (Arc<PolicyStore>, SecretStore) {
    let policy = PolicyStore::open(&root.join("policy/policy.db")).unwrap();
    let cipher = FileKeyCipher::open_or_create(&root.join(keys), wrapper).unwrap();
    let store = SecretStore::open(sealed_path(root), Arc::new(cipher), policy.clone());
    (policy, store)
}

fn sealed_path(root: &Path) -> std::path::PathBuf {
    root.join("keys").join(SECRETS_FILE)
}

fn binding(name: &str) -> SecretBinding {
    ApiPreset::AnthropicMessages.binding(name, vec!["https://api.example.com".into()])
}

/// `b` listed as an API key.
fn key(b: SecretBinding) -> (SecretBinding, CredentialState) {
    (
        b,
        CredentialState {
            kind: CredentialKind::ApiKey,
            expired: false,
        },
    )
}

/// `binding(name)` recorded as method `method` (an OAuth credential's method is its binding's).
fn method_bound(name: &str, method: &str) -> SecretBinding {
    SecretBinding {
        method: method.into(),
        ..binding(name)
    }
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// The sealed file, parsed.
fn sealed_json(root: &Path) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(sealed_path(root)).unwrap()).unwrap()
}

/// Writes the sealed file as the store would leave it: mode 0600.
fn write_json(root: &Path, v: &serde_json::Value) {
    let path = sealed_path(root);
    std::fs::write(&path, serde_json::to_vec(v).unwrap()).unwrap();
    chmod(&path, 0o600);
}

/// A test wrapper: XOR with 0x5a.
struct XorWrapper;

impl KeyWrapper for XorWrapper {
    fn kind(&self) -> u8 {
        9
    }
    fn wrap(&self, key: &[u8]) -> Result<Vec<u8>, SecretError> {
        Ok(key.iter().map(|b| b ^ 0x5a).collect())
    }
    fn unwrap(&self, wrapped: &[u8]) -> Result<Zeroizing<Vec<u8>>, SecretError> {
        Ok(Zeroizing::new(wrapped.iter().map(|b| b ^ 0x5a).collect()))
    }
}

/// [`XorWrapper`] whose wrapping key is gone: `unwrap` fails.
struct FailingWrapper;

impl KeyWrapper for FailingWrapper {
    fn kind(&self) -> u8 {
        9
    }
    fn wrap(&self, key: &[u8]) -> Result<Vec<u8>, SecretError> {
        XorWrapper.wrap(key)
    }
    fn unwrap(&self, _wrapped: &[u8]) -> Result<Zeroizing<Vec<u8>>, SecretError> {
        Err(SecretError::Cipher("the wrapping key is gone".into()))
    }
}

/// The permission bits of `path` itself (a symlink is not followed).
fn mode(path: &Path) -> u32 {
    std::fs::symlink_metadata(path)
        .unwrap()
        .permissions()
        .mode()
        & 0o7777
}

fn chmod(path: &Path, mode: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// Everything in `<root>/keys`, symlinks not followed: the directory's own mode, then per
/// entry its mode and its contents or link target.
fn snapshot(root: &Path) -> Vec<(PathBuf, u32, Vec<u8>)> {
    let keys = root.join("keys");
    let mut out = vec![(keys.clone(), mode(&keys), vec![])];
    let mut paths: Vec<_> = std::fs::read_dir(&keys)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    paths.sort();
    for p in paths {
        let meta = std::fs::symlink_metadata(&p).unwrap();
        let body = if meta.file_type().is_symlink() {
            std::fs::read_link(&p)
                .unwrap()
                .into_os_string()
                .into_encoded_bytes()
        } else if meta.is_file() {
            std::fs::read(&p).unwrap()
        } else {
            vec![]
        };
        out.push((p.clone(), mode(&p), body));
    }
    out
}

/// `err` refuses old data and says to clear PiDroid's storage.
fn assert_delete_hint(err: &SecretError) {
    assert!(matches!(err, SecretError::Cipher(_)), "{err}");
    assert!(err.to_string().contains("Clear storage"), "{err}");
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
        assert!(!contains(&bytes, b"api.example.com"));
        assert_eq!(sealed_json(root)["format"], 3);
        let listed = store.list().unwrap();
        assert_eq!(listed, vec![key(binding("anthropic"))]);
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
    v["format"] = 4.into();
    write_json(root, &v);
    let err = store.list().unwrap_err();
    assert!(matches!(err, SecretError::Cipher(_)), "{err}");
    assert!(err.to_string().contains("Clear storage"), "{err}");
    // A later change refuses too, rather than overwriting what it cannot read.
    assert!(matches!(
        store.set(binding("b"), "value-b"),
        Err(SecretError::Cipher(_))
    ));
    assert_eq!(sealed_json(root)["format"], 4);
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
fn key_file_format() {
    let tmp = tempfile::tempdir().unwrap();
    let keys = tmp.path().join("keys");
    FileKeyCipher::open_or_create(&keys, &PlainKey).unwrap();
    let file = keys.join(KEY_FILE);
    let bytes = std::fs::read(&file).unwrap();
    assert_eq!(bytes.len(), 34);
    assert_eq!(bytes[..2], [1, 0]);
    assert_eq!(mode(&file), 0o600);
    assert_eq!(mode(&keys), 0o700);
    // Reopening keeps the same key.
    FileKeyCipher::open_or_create(&keys, &PlainKey).unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), bytes);
    // A key of the wrong length is refused, never replaced.
    std::fs::write(&file, [1u8, 0, 7, 7]).unwrap();
    assert!(matches!(
        FileKeyCipher::open_or_create(&keys, &PlainKey),
        Err(SecretError::Cipher(_))
    ));
    assert_eq!(std::fs::read(&file).unwrap(), vec![1u8, 0, 7, 7]);
    // An empty key file (a crash between create and write) sealed nothing: it is replaced.
    std::fs::write(&file, []).unwrap();
    FileKeyCipher::open_or_create(&keys, &PlainKey).unwrap();
    assert_eq!(std::fs::read(&file).unwrap().len(), 34);
    assert_eq!(mode(&file), 0o600);
}

#[test]
fn wrapped_key_roundtrip() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    {
        let (_policy, store) = store_with(root, "keys", &XorWrapper);
        store.set(binding("anthropic"), VALUE).unwrap();
    }
    let bytes = std::fs::read(root.join("keys").join(KEY_FILE)).unwrap();
    assert_eq!(bytes.len(), 34);
    assert_eq!(bytes[..2], [1, 9]);
    // Bytes 2.. are the wrapped key, not the key.
    let key = XorWrapper.unwrap(&bytes[2..]).unwrap();
    assert_ne!(&bytes[2..], &key[..]);
    let (_policy, store) = store_with(root, "keys", &XorWrapper);
    assert_eq!(
        store.bindings_with_values_for_test().unwrap(),
        vec![(binding("anthropic"), VALUE.to_string())]
    );
}

#[test]
fn old_raw_key_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let keys = tmp.path().join("keys");
    FileKeyCipher::open_or_create(&keys, &PlainKey).unwrap();
    let file = keys.join(KEY_FILE);
    // A 1a key file (32 raw bytes), then an unknown key-file format byte.
    for old in [vec![7u8; 32], [&[2u8, 0][..], &[7u8; 32]].concat()] {
        std::fs::write(&file, &old).unwrap();
        let err = FileKeyCipher::open_or_create(&keys, &PlainKey)
            .err()
            .unwrap();
        assert_delete_hint(&err);
        assert_eq!(std::fs::read(&file).unwrap(), old);
        assert_eq!(mode(&file), 0o600);
    }
}

#[test]
fn wrapper_kind_mismatch_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let keys = tmp.path().join("keys");
    FileKeyCipher::open_or_create(&keys, &PlainKey).unwrap();
    let before = std::fs::read(keys.join(KEY_FILE)).unwrap();
    let err = FileKeyCipher::open_or_create(&keys, &XorWrapper)
        .err()
        .unwrap();
    assert_delete_hint(&err);
    assert_eq!(std::fs::read(keys.join(KEY_FILE)).unwrap(), before);
}

/// Review Focus 3: the wrapping key is gone but the data stays. The error names the key file,
/// and nothing is replaced.
#[test]
fn unwrap_failure_keeps_key_file() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    {
        let (_policy, store) = store_with(root, "keys", &XorWrapper);
        store.set(binding("anthropic"), VALUE).unwrap();
    }
    let before = snapshot(root);
    let err = FileKeyCipher::open_or_create(&root.join("keys"), &FailingWrapper)
        .err()
        .unwrap();
    assert!(err.to_string().contains(KEY_FILE), "{err}");
    assert_eq!(snapshot(root), before);
}

#[test]
fn unsafe_modes_refused() {
    /// A data dir with a key file and one stored secret.
    fn fresh() -> tempfile::TempDir {
        let tmp = tempfile::tempdir().unwrap();
        let (_policy, store) = store_at(tmp.path(), "keys");
        store.set(binding("a"), "value-a").unwrap();
        tmp
    }
    /// Opening the cipher of `root` is refused and changes nothing.
    fn refused(root: &Path) {
        let before = snapshot(root);
        let err = FileKeyCipher::open_or_create(&root.join("keys"), &PlainKey)
            .err()
            .unwrap();
        assert!(matches!(err, SecretError::Cipher(_)), "{err}");
        assert_eq!(snapshot(root), before);
    }

    // keys/ open to others.
    let tmp = fresh();
    chmod(&tmp.path().join("keys"), 0o755);
    refused(tmp.path());

    // keys/ a symlink to a valid keys dir.
    let tmp = fresh();
    let keys = tmp.path().join("keys");
    let real = tmp.path().join("real-keys");
    std::fs::rename(&keys, &real).unwrap();
    symlink("real-keys", &keys).unwrap();
    let err = FileKeyCipher::open_or_create(&keys, &PlainKey)
        .err()
        .unwrap();
    assert!(matches!(err, SecretError::Cipher(_)), "{err}");
    assert_eq!(std::fs::read_link(&keys).unwrap(), Path::new("real-keys"));
    assert_eq!(mode(&real), 0o700);

    // secret.key readable by others.
    let tmp = fresh();
    chmod(&tmp.path().join("keys").join(KEY_FILE), 0o644);
    refused(tmp.path());

    // secret.key a symlink to a valid key file.
    let tmp = fresh();
    let file = tmp.path().join("keys").join(KEY_FILE);
    std::fs::rename(&file, tmp.path().join("keys/other.key")).unwrap();
    symlink("other.key", &file).unwrap();
    refused(tmp.path());

    // secrets.sealed a symlink to a valid sealed file, or readable by others.
    for case in ["symlink", "mode 0644"] {
        let tmp = fresh();
        let root = tmp.path();
        let sealed = sealed_path(root);
        if case == "symlink" {
            std::fs::rename(&sealed, root.join("keys/other.sealed")).unwrap();
            symlink("other.sealed", &sealed).unwrap();
        } else {
            chmod(&sealed, 0o644);
        }
        let before = snapshot(root);
        let (_policy, store) = store_at(root, "keys");
        let err = store.list().unwrap_err();
        assert!(matches!(err, SecretError::Cipher(_)), "{case}: {err}");
        assert!(matches!(
            store.set(binding("b"), "value-b"),
            Err(SecretError::Cipher(_))
        ));
        assert!(matches!(store.remove("a"), Err(SecretError::Cipher(_))));
        assert_eq!(snapshot(root), before, "{case}");
    }
}

/// A FIFO planted as the key file or the secrets file is refused at once: the read open does
/// not wait for a writer.
#[test]
fn fifo_refused_without_blocking() {
    for target in [KEY_FILE, SECRETS_FILE] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_path_buf();
        if target == SECRETS_FILE {
            let (_policy, store) = store_at(&root, "keys");
            store.set(binding("a"), "value-a").unwrap();
            std::fs::remove_file(sealed_path(&root)).unwrap();
        } else {
            std::fs::create_dir(root.join("keys")).unwrap();
            chmod(&root.join("keys"), 0o700);
        }
        let fifo = std::ffi::CString::new(
            root.join("keys")
                .join(target)
                .into_os_string()
                .into_encoded_bytes(),
        )
        .unwrap();
        // SAFETY: a valid NUL-terminated path.
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        let (tx, rx) = std::sync::mpsc::channel();
        let dir = root.clone();
        std::thread::spawn(move || {
            let res = if target == KEY_FILE {
                FileKeyCipher::open_or_create(&dir.join("keys"), &PlainKey).map(|_| ())
            } else {
                store_at(&dir, "keys").1.list().map(|_| ())
            };
            let _ = tx.send(res.map_err(|e| e.to_string()));
        });
        let res = rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap_or_else(|_| panic!("{target}: open blocked on a FIFO"));
        let err = res.unwrap_err();
        assert!(err.contains("not a regular file"), "{target}: {err}");
    }
}

/// Android's `/data/user/0` is itself a symlink: an ancestor of `keys/` may be one.
#[test]
fn symlinked_ancestor_allowed() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir(tmp.path().join("real")).unwrap();
    symlink("real", tmp.path().join("link")).unwrap();
    let root = tmp.path().join("link/data");
    {
        let (_policy, store) = store_at(&root, "keys");
        store.set(binding("a"), "value-a").unwrap();
    }
    let (_policy, store) = store_at(&root, "keys");
    assert_eq!(store.list().unwrap(), vec![key(binding("a"))]);
}

#[test]
fn secrets_file_format_3() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let (_policy, store) = store_at(root, "keys");
    store.set(binding("a"), "value-a").unwrap();
    let text = std::fs::read_to_string(sealed_path(root)).unwrap();
    assert!(text.contains(r#""format":3"#), "{text}");
}

/// A secrets file of an older format (1a's 1, 2f's 2) is refused with the delete text and never
/// rewritten.
#[test]
fn format_2_refused_with_delete_text() {
    for format in [1, 2] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let (_policy, store) = store_at(root, "keys");
        store.set(binding("a"), "value-a").unwrap();
        let mut v = sealed_json(root);
        v["format"] = format.into();
        write_json(root, &v);
        let before = snapshot(root);
        assert_delete_hint(&store.list().unwrap_err());
        assert_delete_hint(&store.bindings_with_values_for_test().unwrap_err());
        assert_delete_hint(&store.set(binding("b"), "value-b").unwrap_err());
        assert_eq!(snapshot(root), before, "format {format}");
    }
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
    assert_eq!(store.list().unwrap(), vec![key(binding("a"))]);
    store.set(binding("b"), "value-b").unwrap();
    assert_eq!(
        store.list().unwrap(),
        vec![key(binding("a")), key(binding("b"))]
    );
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
    chmod(&root.join("keys"), 0o700);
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
    );
    store.set(b, VALUE).unwrap();
    assert_eq!(
        store.list().unwrap()[0].0.origins,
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
            "openai-responses",
            ApiPreset::OpenAiResponses,
            "authorization",
            "Bearer ",
        ),
        (
            "mistral-conversations",
            ApiPreset::MistralConversations,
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
        let slot = AuthSlot {
            header: header.into(),
            prefix: prefix.into(),
        };
        assert_eq!(preset.slot(), slot);
        assert_eq!(
            preset.binding("n", origins.clone()),
            SecretBinding {
                name: "n".into(),
                origins: origins.clone(),
                auths: vec![slot],
                method: "api_key".into(),
            }
        );
    }
    assert_eq!(ApiPreset::from_api("bedrock-converse-stream"), None);

    let b = ApiPreset::OpenAiCompletions.binding("k", vec!["https://api.example.com".into()]);
    let mut req = PreparedRequest {
        method: "POST".into(),
        url: "https://api.example.com/v1/chat/completions"
            .parse()
            .unwrap(),
        headers: vec![PreparedHeader::new(
            "Authorization",
            "Bearer pidroid-secret:k",
        )],
        body: None,
        provider_tag: None,
        git_ancestry: Vec::new(),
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
        preset.binding("x", vec![]),
        preset.binding("x", vec!["ftp://api.example.com".into()]),
        preset.binding("x", vec!["file:///etc".into()]),
        preset.binding("x", vec!["not an origin".into()]),
        // Plain http would send the key in the clear.
        preset.binding("x", vec!["http://api.example.com".into()]),
        preset.binding("x", vec!["http://10.0.0.2:8080".into()]),
        preset.binding("", vec!["https://api.example.com".into()]),
        preset.binding("a b", vec!["https://api.example.com".into()]),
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
            .set(preset.binding("local", vec![o.into()]), VALUE)
            .unwrap();
    }
}

fn slot(header: &str, prefix: &str) -> AuthSlot {
    AuthSlot {
        header: header.into(),
        prefix: prefix.into(),
    }
}

/// A binding of `name` toward `https://api.example.com` through `auths`.
fn slotted(name: &str, auths: Vec<AuthSlot>) -> SecretBinding {
    SecretBinding {
        name: name.into(),
        origins: vec!["https://api.example.com".into()],
        auths,
        method: "api_key".into(),
    }
}

fn request(headers: &[(&str, &str)]) -> PreparedRequest {
    PreparedRequest {
        method: "POST".into(),
        url: "https://api.example.com/v1/x".parse().unwrap(),
        headers: headers
            .iter()
            .map(|(n, v)| PreparedHeader::new(*n, *v))
            .collect(),
        body: None,
        provider_tag: None,
        git_ancestry: Vec::new(),
    }
}

/// A binding with two slots (C1): the placeholder substitutes in either slot's header, with
/// that slot's prefix, never in both at once, never with another prefix, and never for another
/// binding's placeholder.
#[test]
fn two_slot_substitution() {
    let two = slotted(
        "k2",
        vec![slot("x-api-key", ""), slot("authorization", "Bearer ")],
    );
    let other = slotted("other", vec![slot("x-other-key", "")]);
    let bindings = vec![(two, VALUE.to_string()), (other, "test-other".to_string())];
    let ok = |headers: &[(&str, &str)]| {
        let mut r = request(headers);
        check_and_substitute(&mut r, &bindings).unwrap();
        r.headers
            .iter()
            .map(|h| (h.name.clone(), h.value.clone()))
            .collect::<Vec<_>>()
    };
    let x_key = |name: &str| vec![(name.to_string(), VALUE.to_string())];
    assert_eq!(
        ok(&[("x-api-key", "pidroid-secret:k2")]),
        x_key("x-api-key")
    );
    assert_eq!(
        ok(&[("X-API-KEY", "pidroid-secret:k2")]),
        x_key("X-API-KEY")
    );
    assert_eq!(
        ok(&[("authorization", "Bearer pidroid-secret:k2")]),
        vec![("authorization".to_string(), format!("Bearer {VALUE}"))]
    );
    let refused = [
        // Both slots in one request.
        request(&[
            ("x-api-key", "pidroid-secret:k2"),
            ("authorization", "Bearer pidroid-secret:k2"),
        ]),
        // One slot's header twice.
        request(&[
            ("x-api-key", "pidroid-secret:k2"),
            ("X-Api-Key", "pidroid-secret:k2"),
        ]),
        // Another prefix.
        request(&[("authorization", "Token pidroid-secret:k2")]),
        // The other slot's prefix.
        request(&[("x-api-key", "Bearer pidroid-secret:k2")]),
        // Another binding's placeholder in a slot.
        request(&[("authorization", "Bearer pidroid-secret:other")]),
        request(&[("x-api-key", "pidroid-secret:other")]),
    ];
    for mut r in refused {
        let err = check_and_substitute(&mut r, &bindings)
            .unwrap_err()
            .to_string();
        assert!(err.starts_with("PlaceholderMisuse:"), "{err}");
        assert!(!err.contains(VALUE), "{err}");
        assert!(
            r.headers.iter().all(|h| !h.value.contains(VALUE)),
            "nothing substituted on a refused request"
        );
    }
}

/// A binding has one or two slots, with distinct header names (case-insensitive).
#[test]
fn binding_slot_rules() {
    let tmp = tempfile::tempdir().unwrap();
    let (_policy, store) = store_at(tmp.path(), "keys");
    let bad = [
        slotted("x", vec![]),
        slotted(
            "x",
            vec![
                slot("x-api-key", ""),
                slot("authorization", "Bearer "),
                slot("x-goog-api-key", ""),
                slot("x-extra", ""),
            ],
        ),
        slotted(
            "x",
            vec![slot("authorization", "Bearer "), slot("authorization", "")],
        ),
        slotted(
            "x",
            vec![slot("authorization", ""), slot("authorization", "Basic ")],
        ),
        slotted(
            "x",
            vec![
                slot("authorization", "Bearer "),
                slot("authorization", "Bearer "),
            ],
        ),
        slotted(
            "x",
            vec![
                slot("authorization", "Bearer "),
                slot("Authorization", "Bearer t"),
            ],
        ),
        slotted(
            "x",
            vec![slot("authorization", "Bearer "), slot("Authorization", "")],
        ),
        slotted("x", vec![slot("bad header", "")]),
        slotted("x", vec![slot("x-api-key", "pidroid-secret:")]),
    ];
    for b in bad {
        let err = store.set(b.clone(), VALUE).unwrap_err();
        assert!(
            matches!(err, SecretError::InvalidBinding(_)),
            "{b:?}: {err}"
        );
    }
    assert!(store.list().unwrap().is_empty());
    for auths in [
        vec![slot("x-api-key", "")],
        vec![slot("x-api-key", ""), slot("authorization", "Bearer ")],
        vec![
            slot("authorization", "Bearer "),
            slot("authorization", "Basic "),
        ],
    ] {
        store.set(slotted("ok", auths.clone()), VALUE).unwrap();
        assert_eq!(store.list().unwrap()[0].0.auths, auths);
    }
}

/// The GitHub token's binding (Bearer and Basic on one header) is accepted and read back whole.
#[test]
fn github_binding_round_trips_through_the_store() {
    let tmp = tempfile::tempdir().unwrap();
    let (_policy, store) = store_at(tmp.path(), "keys");
    let b = pidroid_core::secrets::github_binding();
    store.set(b.clone(), VALUE).unwrap();
    let listed = store.list().unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].0, b);
}

/// An MCP server's token binding has one slot: its auth header and prefix.
#[test]
fn mcp_binding_one_slot() {
    let s = McpServer {
        name: "docs".into(),
        url: Some("https://mcp.example.com/v1/mcp".into()),
        description: String::new(),
        on: true,
        local_network: false,
        read_only_auto: false,
        pins: None,
        auth: Some(McpAuth::Token {
            header: "authorization".into(),
            prefix: "Bearer ".into(),
        }),
    };
    assert_eq!(
        pidroid_core::mcp::binding(&s),
        Some(SecretBinding {
            name: "mcp-docs".into(),
            origins: vec!["https://mcp.example.com".into()],
            auths: vec![slot("authorization", "Bearer ")],
            method: "api_key".into(),
        })
    );
}

fn oauth(full: bool) -> Credential {
    Credential::Oauth(OAuthCredential {
        method: "test-oauth".into(),
        access: Zeroizing::new("test-access".into()),
        refresh: Zeroizing::new("test-refresh".into()),
        expires_ms: 1_800_000_000_000,
        account: full.then(|| OAuthAccount {
            id: Some("acct-1".into()),
            label: Some("someone@example.com".into()),
        }),
        scopes: full.then(|| vec!["a".into(), "b c".into()]),
        meta: full.then(|| BTreeMap::from([("accountId".to_string(), "x-1".to_string())])),
    })
}

/// C20: the `oauth` kind parses and serializes to itself, with every optional field or none.
#[test]
fn oauth_credential_round_trip() {
    for full in [true, false] {
        let c = oauth(full);
        let v = serde_json::to_value(&c).unwrap();
        assert_eq!(v["kind"], "oauth", "{v}");
        assert_eq!(v["expiresMs"], 1_800_000_000_000i64, "{v}");
        assert_eq!(v["access"], "test-access", "{v}");
        let back: Credential = serde_json::from_value(v.clone()).unwrap();
        assert_eq!(back, c, "{v}");
        assert!(!format!("{back:?}").contains("test-access"));
        assert!(!format!("{back:?}").contains("test-refresh"));
    }
    let v = serde_json::to_value(&oauth(true)).unwrap();
    assert_eq!(
        v["account"],
        serde_json::json!({"id": "acct-1", "label": "someone@example.com"})
    );
    assert_eq!(v["meta"], serde_json::json!({"accountId": "x-1"}));
    // Unknown fields are refused.
    let mut extra = v;
    extra["token"] = "x".into();
    assert!(serde_json::from_value::<Credential>(extra).is_err());
}

/// Decision 4: an `oauth` entry is listed as such and egress gets its access token as the value,
/// so its placeholder substitutes like a key's. The file reopens.
#[test]
fn oauth_in_bindings_with_values() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let (_policy, store) = store_at(root, "keys");
    store.set(binding("k"), VALUE).unwrap();
    store
        .debug_put_credential(method_bound("o", "test-oauth"), oauth(true))
        .unwrap();
    assert_eq!(
        store.list().unwrap(),
        vec![
            key(binding("k")),
            (
                method_bound("o", "test-oauth"),
                CredentialState {
                    kind: CredentialKind::Oauth,
                    expired: false
                }
            )
        ]
    );
    let values = store.bindings_with_values_for_test().unwrap();
    assert_eq!(
        values,
        vec![
            (binding("k"), VALUE.to_string()),
            (method_bound("o", "test-oauth"), "test-access".to_string())
        ]
    );
    let mut r = request(&[("x-api-key", "pidroid-secret:o")]);
    check_and_substitute(&mut r, &values).unwrap();
    assert_eq!(r.headers[0].value, "test-access");
    let (_policy, reopened) = store_at(root, "keys");
    assert_eq!(reopened.list().unwrap().len(), 2);
}

/// C20: the expired shape (no tokens) is a valid credential, listed as expired, and gives egress
/// no value; an empty API key is still refused.
#[test]
fn expired_shape_validates() {
    let tmp = tempfile::tempdir().unwrap();
    let (_policy, store) = store_at(tmp.path(), "keys");
    let meta = BTreeMap::from([("clientId".to_string(), "c".to_string())]);
    store
        .put_credential(
            method_bound("provider-openai", "chatgpt"),
            Credential::Oauth(OAuthCredential::expired_shape("chatgpt", Some(meta))),
        )
        .unwrap();
    let listed = store.list().unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(
        listed[0].1,
        CredentialState {
            kind: CredentialKind::Oauth,
            expired: true
        }
    );
    // Egress gets the binding with no value (plan 2h Decision 4, Task 7): never sent, and its
    // placeholder is refused `sign_in_expired`.
    let values = store.bindings_with_values_for_test().unwrap();
    assert_eq!(values.len(), 1);
    assert_eq!(values[0].1, "");
}

/// An MCP server's sign-in binding (`mcp::binding` of an `oauth` server).
fn mcp_oauth_bound(name: &str) -> SecretBinding {
    let s = McpServer {
        name: name.into(),
        url: Some("https://mcp.example.com/mcp".into()),
        description: String::new(),
        on: true,
        local_network: false,
        read_only_auto: false,
        pins: None,
        auth: Some(McpAuth::OAuth { client_id: None }),
    };
    pidroid_core::mcp::binding(&s).unwrap()
}

/// A sign-in credential of method `method` with access token `access` and refresh token
/// `refresh` (test values only).
fn signed_in(method: &str, access: &str, refresh: &str) -> Credential {
    Credential::Oauth(OAuthCredential {
        method: method.into(),
        access: Zeroizing::new(access.into()),
        refresh: Zeroizing::new(refresh.into()),
        expires_ms: i64::MAX,
        account: None,
        scopes: Some(vec!["mcp.read".into()]),
        meta: None,
    })
}

/// Phase 5: an MCP sign-in is an `mcp_oauth` credential on its server's `mcp-*` binding, and
/// only there.
#[test]
fn mcp_oauth_prepare() {
    let tmp = tempfile::tempdir().unwrap();
    let (_policy, store) = store_at(tmp.path(), "keys");
    let b = mcp_oauth_bound("x");
    assert_eq!(b.name, "mcp-x");
    assert_eq!(b.method, "mcp_oauth");
    store
        .put_credential(b.clone(), signed_in("mcp_oauth", "test-mcp-access", ""))
        .unwrap();
    assert_eq!(
        store.list().unwrap(),
        vec![(
            b.clone(),
            CredentialState {
                kind: CredentialKind::Oauth,
                expired: false
            }
        )]
    );
    // Not on a provider's binding, even one that names the method.
    let provider = SecretBinding {
        name: "provider-openai".into(),
        ..b.clone()
    };
    assert!(matches!(
        store.put_credential(provider, signed_in("mcp_oauth", "test-mcp-access", "r")),
        Err(SecretError::InvalidBinding(_))
    ));
    // Nor another sign-in method on an MCP server's binding.
    let other = SecretBinding {
        method: "chatgpt".into(),
        ..b
    };
    assert!(matches!(
        store.put_credential(other, signed_in("chatgpt", "test-access", "r")),
        Err(SecretError::InvalidBinding(_))
    ));
    assert_eq!(store.list().unwrap().len(), 1);
}

/// D16: expired means no access token, for a built-in sign-in and an MCP one. An access token
/// without a refresh token is not expired; the expired shape is. Egress gets an MCP sign-in's
/// access token without a refresh token, but not a built-in's, which its refresher refuses
/// (`signin_refresh` `expired_entry_has_no_egress_value`).
#[test]
fn expired_means_no_access() {
    let tmp = tempfile::tempdir().unwrap();
    let (_policy, store) = store_at(tmp.path(), "keys");
    let usable = |expired: bool| CredentialState {
        kind: CredentialKind::Oauth,
        expired,
    };
    for (b, method, sent) in [
        (method_bound("provider-openai", "chatgpt"), "chatgpt", ""),
        (mcp_oauth_bound("x"), "mcp_oauth", "test-access-only"),
    ] {
        store
            .put_credential(b.clone(), signed_in(method, "test-access-only", ""))
            .unwrap();
        assert_eq!(
            signed_in(method, "test-access-only", "").state(),
            usable(false)
        );
        assert!(
            store.list().unwrap().contains(&(b.clone(), usable(false))),
            "{method}"
        );
        let values = store.bindings_with_values_for_test().unwrap();
        assert!(values.contains(&(b.clone(), sent.to_string())), "{method}");
        let expired = Credential::Oauth(OAuthCredential::expired_shape(method, None));
        assert_eq!(expired.state(), usable(true), "{method}");
        store.put_credential(b.clone(), expired).unwrap();
        let listed = store.list().unwrap();
        assert!(listed.contains(&(b.clone(), usable(true))), "{method}");
        let values = store.bindings_with_values_for_test().unwrap();
        assert!(values.contains(&(b, String::new())), "{method}");
    }
}

#[test]
fn empty_api_key_still_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let (_policy, store) = store_at(tmp.path(), "keys");
    let empty = Credential::ApiKey {
        key: Zeroizing::new(String::new()),
    };
    assert!(matches!(
        store.put_credential(binding("k"), empty),
        Err(SecretError::InvalidBinding(_))
    ));
    assert!(matches!(
        store.set(binding("k"), ""),
        Err(SecretError::InvalidBinding(_))
    ));
    assert!(store.list().unwrap().is_empty());
}

/// `list` reports kind and expiry, never a value.
#[test]
fn list_reports_state_no_value() {
    let tmp = tempfile::tempdir().unwrap();
    let (_policy, store) = store_at(tmp.path(), "keys");
    store.set(binding("a"), "MARK-KEY").unwrap();
    store
        .put_credential(
            method_bound("b", "test-oauth"),
            Credential::Oauth(OAuthCredential {
                access: Zeroizing::new("MARK-ACCESS".into()),
                refresh: Zeroizing::new("MARK-REFRESH".into()),
                ..match oauth(false) {
                    Credential::Oauth(c) => c,
                    _ => unreachable!(),
                }
            }),
        )
        .unwrap();
    let out = format!("{:?} {:#?}", store.list().unwrap(), store.list().unwrap());
    for marker in ["MARK-KEY", "MARK-ACCESS", "MARK-REFRESH"] {
        assert!(!out.contains(marker), "{out}");
    }
}

/// An API key entry replaced by an `oauth` one under the same name: the file holds one entry.
#[test]
fn put_credential_replaces_atomically() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let (_policy, store) = store_at(root, "keys");
    store.set(binding("provider-openai"), VALUE).unwrap();
    store
        .put_credential(method_bound("provider-openai", "test-oauth"), oauth(true))
        .unwrap();
    assert_eq!(sealed_json(root)["secrets"].as_object().unwrap().len(), 1);
    let listed = store.list().unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].1.kind, CredentialKind::Oauth);
    assert!(!root.join("keys").read_dir().unwrap().any(|e| e
        .unwrap()
        .file_name()
        .to_string_lossy()
        .contains("tmp")));
}

/// C22: no marker of a secret reaches `Debug` output, plain or pretty.
#[test]
fn debug_output_redacts_tokens() {
    let o = OAuthCredential {
        method: "m".into(),
        access: Zeroizing::new("MARK-ACCESS".into()),
        refresh: Zeroizing::new("MARK-REFRESH".into()),
        expires_ms: 1,
        account: None,
        scopes: None,
        meta: None,
    };
    let values: Vec<String> = vec![
        format!(
            "{:?}",
            Credential::ApiKey {
                key: Zeroizing::new("MARK-KEY".into())
            }
        ),
        format!(
            "{:#?}",
            Credential::ApiKey {
                key: Zeroizing::new("MARK-KEY".into())
            }
        ),
        format!("{:?}", Credential::Oauth(o.clone())),
        format!("{:#?}", Credential::Oauth(o.clone())),
        format!("{o:?}"),
        format!("{o:#?}"),
    ];
    // Plan 2h Task 4 (F12): the sign-in's PKCE verifier, expected `state` and callback `code`.
    let pkce = Pkce {
        verifier: Zeroizing::new("MARK-VERIFIER".into()),
        challenge: "challenge".into(),
    };
    let expect = Expect {
        path: "/oauth/callback/MARK-PATH".into(),
        state: Some(Zeroizing::new("MARK-STATE".into())),
        need_client_id: true,
        iss: None,
        claimed: Arc::new(AtomicBool::new(false)),
    };
    let callback = Callback {
        code: Zeroizing::new("MARK-CODE".into()),
        client_id: Some("cid".into()),
    };
    let mut values = values;
    values.extend([
        format!("{pkce:?}"),
        format!("{pkce:#?}"),
        format!("{expect:?}"),
        format!("{expect:#?}"),
        format!("{callback:?}"),
        format!("{callback:#?}"),
        format!("{:?}", Outcome::Claimed(callback)),
    ]);
    // Plan 2h Task 5 (F12): the exchange answers and the raw HTTP answer.
    let token = TokenAnswer {
        access: Zeroizing::new("MARK-ACCESS".into()),
        refresh: Some(Zeroizing::new("MARK-REFRESH".into())),
        expires_in: 1,
        scopes: vec![],
    };
    let key = KeyAnswer {
        key: Zeroizing::new("MARK-KEY".into()),
    };
    let raw = AuthAnswer {
        status: 200,
        body: Zeroizing::new(b"MARK-CODE".to_vec()),
    };
    values.extend([
        format!("{token:?}"),
        format!("{token:#?}"),
        format!("{key:?}"),
        format!("{key:#?}"),
        format!("{raw:?}"),
        format!("{raw:#?}"),
    ]);
    // Plan 2h Task 6: a running sign-in holds the verifier, `state`, `nonce` and the random path.
    let session = SignInSession::debug_for_test(
        "MARK-VERIFIER",
        "MARK-STATE",
        "MARK-NONCE",
        "/oauth/callback/MARK-PATH",
    );
    values.extend([format!("{session:?}"), format!("{session:#?}")]);
    for out in values {
        for marker in [
            "MARK-KEY",
            "MARK-ACCESS",
            "MARK-REFRESH",
            "MARK-VERIFIER",
            "MARK-PATH",
            "MARK-STATE",
            "MARK-CODE",
            "MARK-NONCE",
        ] {
            assert!(!out.contains(marker), "{out}");
        }
        assert!(out.contains("<redacted>"), "{out}");
    }
}

/// A `Credential::Oauth` whose method is not its binding's is refused at write, by both writers.
#[test]
fn oauth_method_must_match_binding() {
    let tmp = tempfile::tempdir().unwrap();
    let (_policy, store) = store_at(tmp.path(), "keys");
    // `oauth()` is method "test-oauth"; `binding()` is "api_key".
    let err = store
        .put_credential(binding("provider-openai"), oauth(false))
        .unwrap_err();
    assert!(matches!(err, SecretError::InvalidBinding(_)), "{err}");
    let err = store
        .replace_if_for_test(binding("provider-openai"), oauth(false), |_| true)
        .unwrap_err();
    assert!(matches!(err, SecretError::InvalidBinding(_)), "{err}");
    assert!(!err.to_string().contains("test-access"), "{err}");
    assert!(store.list().unwrap().is_empty());
}

/// F1: `credential` opens one entry with its meta; an absent name is `None`.
#[test]
fn credential_reads_one_entry() {
    let tmp = tempfile::tempdir().unwrap();
    let (_policy, store) = store_at(tmp.path(), "keys");
    let meta = BTreeMap::from([("clientId".to_string(), "c".to_string())]);
    let cred = Credential::Oauth(OAuthCredential {
        meta: Some(meta.clone()),
        ..match oauth(false) {
            Credential::Oauth(c) => c,
            _ => unreachable!(),
        }
    });
    store
        .put_credential(method_bound("provider-openai", "test-oauth"), cred.clone())
        .unwrap();
    store.set(binding("other"), VALUE).unwrap();
    let (b, got) = store
        .credential_for_test("provider-openai")
        .unwrap()
        .unwrap();
    assert_eq!(b.name, "provider-openai");
    assert_eq!(got, cred);
    assert!(store.credential_for_test("absent").unwrap().is_none());
}

/// F1: `replace_if` decides under the write lock.
#[test]
fn replace_if_compares_under_lock() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let (_policy, store) = store_at(root, "keys");
    let store = Arc::new(store);
    let b = || method_bound("provider-openai", "test-oauth");
    store.set(b(), VALUE).unwrap();
    // `keep` false: untouched.
    assert!(!store
        .replace_if_for_test(b(), oauth(false), |_| false)
        .unwrap());
    assert_eq!(store.list().unwrap()[0].1.kind, CredentialKind::ApiKey);
    // `keep` sees the current credential; true writes.
    let seen = store
        .replace_if_for_test(
            b(),
            oauth(false),
            |c| matches!(c, Some(Credential::ApiKey { key }) if key.as_str() == VALUE),
        )
        .unwrap();
    assert!(seen);
    assert_eq!(store.list().unwrap()[0].1.kind, CredentialKind::Oauth);
    // Removed first: `keep` sees `None`.
    store.remove("provider-openai").unwrap();
    let mut saw_none = false;
    assert!(store
        .replace_if_for_test(b(), oauth(false), |c| {
            saw_none = c.is_none();
            true
        })
        .unwrap());
    assert!(saw_none);
    // A `remove` that starts while `keep` runs waits for the write.
    let barrier = Arc::new(std::sync::Barrier::new(2));
    let remover = {
        let (store, barrier) = (store.clone(), barrier.clone());
        std::thread::spawn(move || {
            barrier.wait();
            store.remove("provider-openai").unwrap();
        })
    };
    let wrote = store
        .replace_if_for_test(b(), oauth(true), |_| {
            barrier.wait();
            std::thread::sleep(std::time::Duration::from_millis(200));
            true
        })
        .unwrap();
    assert!(wrote);
    remover.join().unwrap();
    assert!(store.list().unwrap().is_empty());
}

/// `set` writes the `api_key` kind; the sealed entry is `{binding, credential}`.
#[test]
fn api_key_is_only_kind_written() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let (_policy, store) = store_at(root, "keys");
    store.set(binding("k"), VALUE).unwrap();
    let entry = sealed_json(root)["secrets"]["k"]
        .as_str()
        .unwrap()
        .to_string();
    let sealed = base64::engine::general_purpose::STANDARD
        .decode(entry)
        .unwrap();
    let plain = cipher(root).open(&sealed, b"k").unwrap();
    let v: serde_json::Value = serde_json::from_slice(&plain).unwrap();
    assert_eq!(
        v,
        serde_json::json!({
            "binding": serde_json::to_value(binding("k")).unwrap(),
            "credential": {"kind": "api_key", "key": VALUE},
        })
    );
}

/// The `FileKeyCipher` of a store made by [`store_at`] with `keys`.
fn cipher(root: &Path) -> FileKeyCipher {
    FileKeyCipher::open_or_create(&root.join("keys"), &PlainKey).unwrap()
}

/// A sealed entry of an unknown credential kind makes the file unreadable, with the delete text.
#[test]
fn unknown_kind_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let (_policy, store) = store_at(root, "keys");
    store.set(binding("k"), VALUE).unwrap();
    let plain = serde_json::json!({
        "binding": serde_json::to_value(binding("t")).unwrap(),
        "credential": {"kind": "token", "key": VALUE},
    });
    let sealed = cipher(root)
        .seal(&serde_json::to_vec(&plain).unwrap(), b"t")
        .unwrap();
    let mut v = sealed_json(root);
    v["secrets"]["t"] = base64::engine::general_purpose::STANDARD
        .encode(sealed)
        .into();
    write_json(root, &v);
    assert_delete_hint(&store.list().unwrap_err());
    assert_delete_hint(&store.bindings_with_values_for_test().unwrap_err());
}

/// A binding holds one to three header slots: three are stored and listed, a fourth is refused.
#[test]
fn three_slots_stored_four_refused() {
    let slot = |h: &str, p: &str| AuthSlot {
        header: h.into(),
        prefix: p.into(),
    };
    let three = SecretBinding {
        auths: vec![
            slot("x-api-key", ""),
            slot("authorization", "Bearer "),
            slot("x-goog-api-key", ""),
        ],
        ..binding("three")
    };
    let tmp = tempfile::tempdir().unwrap();
    let (_policy, store) = store_at(tmp.path(), "keys");
    store.set(three.clone(), VALUE).unwrap();
    assert_eq!(store.list().unwrap(), vec![key(three.clone())]);

    let mut four = three;
    four.name = "four".into();
    four.auths.push(slot("x-extra", ""));
    let err = store.set(four, VALUE).unwrap_err().to_string();
    assert!(err.contains("needs 1-3 header slots, not 4"), "{err}");
}
