//! The sealed secret store, its cipher and the binding presets (Phase 1a Task 12a).

use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use pidroid_core::egress::{check_and_substitute, PreparedHeader, PreparedRequest, SecretBinding};
use pidroid_core::policy::PolicyStore;
use pidroid_core::secrets::{
    ApiPreset, FileKeyCipher, KeyWrapper, PlainKey, SecretError, SecretStore, KEY_FILE,
    SECRETS_FILE,
};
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

/// `err` refuses old data and says to delete the data directory.
fn assert_delete_hint(err: &SecretError) {
    assert!(matches!(err, SecretError::Cipher(_)), "{err}");
    assert!(
        err.to_string().contains("delete the data directory"),
        "{err}"
    );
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
        assert_eq!(sealed_json(root)["format"], 2);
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
    v["format"] = 3.into();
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
    assert_eq!(sealed_json(root)["format"], 3);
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
    assert_eq!(store.list().unwrap(), vec![binding("a")]);
}

#[test]
fn secrets_file_format_2() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let (_policy, store) = store_at(root, "keys");
    store.set(binding("a"), "value-a").unwrap();
    let text = std::fs::read_to_string(sealed_path(root)).unwrap();
    assert!(text.contains(r#""format":2"#), "{text}");

    // A 1a secrets file is refused, never rewritten.
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let (_policy, store) = store_at(root, "keys");
    write_json(root, &serde_json::json!({"format": 1, "secrets": {}}));
    let before = snapshot(root);
    assert_delete_hint(&store.list().unwrap_err());
    assert_delete_hint(&store.set(binding("a"), "value-a").unwrap_err());
    assert_eq!(snapshot(root), before);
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
