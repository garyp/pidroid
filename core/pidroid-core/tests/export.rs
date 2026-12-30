//! Encrypted export and validated restore (Phase 1a Task 17).

use crate::common;

use common::within;

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use common::{config_without_key, keyed_row, test_cipher, test_config, TEST_KEY};
use pidroid_core::agent::{store_provider_key, Agent};
use pidroid_core::broker::capability::Mode;
use pidroid_core::broker::path::{self, Verb};
use pidroid_core::broker::{GrantScope, GrantSpec, SystemClock};
use pidroid_core::datadir::DataDir;
use pidroid_core::export::{self, ExportError, RestoreConfirm};
use pidroid_core::gateway::{BudgetLimits, ModelBudget};
use pidroid_core::policy::PolicyStore;
use pidroid_core::providers::{builtin, builtin_binding};
use pidroid_core::secrets::{
    ApiPreset, Credential, CredentialKind, CredentialState, SecretStore, KEY_FILE, SECRETS_FILE,
};
use pidroid_core::surfaces::{self, SurfaceInput, BASIC_CATALOG_V1};
use std::sync::Arc;
use test_support::{ScriptedServer, Step};

const FIXTURE: &str = include_str!("fixtures/anthropic_hello.sse");
/// Test passphrase only.
const PASS: &str = "test-passphrase";
/// A second secret's value; a test value, never a real key.
const OTHER_VALUE: &str = "test-other-secret-value-5f3a9c";
const FILE_TEXT: &str = "a distinctive note body 7c1e4b";
const ALWAYS_ORIGIN: &str = "https://always.example.com";
const HOUR_ORIGIN: &str = "https://hour.example.com";

fn hello_script() -> Vec<Step> {
    let mut steps: Vec<Step> = FIXTURE
        .split_inclusive("\n\n")
        .map(|ev| Step::Chunk(ev.as_bytes().to_vec()))
        .collect();
    steps.push(Step::End);
    steps
}

async fn hello_server(turns: usize) -> ScriptedServer {
    ScriptedServer::start(vec![(
        "/v1/messages",
        (0..turns).map(|_| hello_script()).collect(),
    )])
    .await
}

/// Keeps scrypt cheap in tests (the default targets about a second per use).
fn cheap_scrypt() {
    export::debug_set_work_factor(Some(10));
}

fn grant_spec(origin: &str, scope: GrantScope) -> GrantSpec {
    common::spec(Verb::Read, common::net(origin), Mode::Allow, scope)
}

/// A data directory with a finished turn, `/files/a.md`, an `Always` and a `OneHour` grant
/// and two secrets, exported to `<tmp>/out.age` by the running agent. The agent is closed.
struct Source {
    tmp: tempfile::TempDir,
    _server: ScriptedServer,
}

impl Source {
    fn root(&self) -> PathBuf {
        self.tmp.path().join("data")
    }
    fn archive(&self) -> PathBuf {
        self.tmp.path().join("out.age")
    }
}

async fn source() -> Source {
    cheap_scrypt();
    let tmp = tempfile::tempdir().unwrap();
    let server = hello_server(1).await;
    let root = tmp.path().join("data");
    let agent = within("start", Agent::start(test_config(&root, &server.origin())))
        .await
        .unwrap();
    within("submit", agent.submit("hello", "r1", None))
        .await
        .unwrap();
    std::fs::write(root.join("vfs/files/a.md"), FILE_TEXT).unwrap();
    agent
        .grants()
        .set(grant_spec(ALWAYS_ORIGIN, GrantScope::Always))
        .unwrap();
    agent
        .grants()
        .set(GrantSpec {
            conversation: Some("1".into()),
            ..grant_spec(HOUR_ORIGIN, GrantScope::OneHour)
        })
        .unwrap();
    let other =
        ApiPreset::AnthropicMessages.binding("other", vec!["https://other.example.com".into()]);
    agent.secrets().set(other, OTHER_VALUE).unwrap();
    // The caps are a setting and come back with it; the counts are this device's.
    agent
        .budget()
        .set_limits(BudgetLimits {
            daily_requests: None,
            daily_bytes: None,
        })
        .unwrap();
    assert_eq!(agent.budget().status().requests, 1);
    let out = tmp.path().join("out.age");
    let summary = within("export", agent.export(&out, PASS)).await.unwrap();
    assert!(summary.databases.contains(&"db/harness.db".to_string()));
    assert!(summary.databases.contains(&"policy/policy.db".to_string()));
    assert_eq!(summary.files, 1);
    assert_eq!(summary.bytes, std::fs::metadata(&out).unwrap().len());
    within("close", agent.close()).await.unwrap();
    Source {
        tmp,
        _server: server,
    }
}

/// Every file under `root` (relative path to contents).
fn snapshot(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let e = e.unwrap();
            let t = e.file_type().unwrap();
            if t.is_dir() {
                walk(root, &e.path(), out);
            } else {
                let rel = e.path().strip_prefix(root).unwrap().to_path_buf();
                let bytes = if t.is_symlink() {
                    std::fs::read_link(e.path())
                        .unwrap()
                        .into_os_string()
                        .into_encoded_bytes()
                } else {
                    std::fs::read(e.path()).unwrap()
                };
                out.insert(rel, bytes);
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

fn decrypt(archive: &Path) -> Vec<u8> {
    let bytes = std::fs::read(archive).unwrap();
    let d = age::Decryptor::new(&bytes[..]).unwrap();
    let id = age::scrypt::Identity::new(PASS.to_string().into());
    let mut r = d
        .decrypt(std::iter::once(&id as &dyn age::Identity))
        .unwrap();
    let mut out = vec![];
    r.read_to_end(&mut out).unwrap();
    out
}

fn encrypt(tar: &[u8], out: &Path) {
    let mut r = age::scrypt::Recipient::new(PASS.to_string().into());
    r.set_work_factor(10);
    let e = age::Encryptor::with_recipients(std::iter::once(&r as &dyn age::Recipient)).unwrap();
    let mut w = e.wrap_output(std::fs::File::create(out).unwrap()).unwrap();
    std::io::Write::write_all(&mut w, tar).unwrap();
    w.finish().unwrap();
}

/// The archive's entries: path, type and contents.
fn entries(tar_bytes: &[u8]) -> Vec<(String, tar::EntryType, Vec<u8>)> {
    let mut a = tar::Archive::new(tar_bytes);
    a.entries()
        .unwrap()
        .map(|e| {
            let mut e = e.unwrap();
            let path = e.path().unwrap().to_string_lossy().into_owned();
            let t = e.header().entry_type();
            let mut data = vec![];
            e.read_to_end(&mut data).unwrap();
            (path, t, data)
        })
        .collect()
}

/// A raw header whose name is written byte for byte, unchecked.
fn raw_header(name: &str, t: tar::EntryType, size: u64, link: Option<&str>) -> tar::Header {
    let mut h = tar::Header::new_gnu();
    h.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
    if let Some(l) = link {
        h.as_old_mut().linkname[..l.len()].copy_from_slice(l.as_bytes());
    }
    h.set_entry_type(t);
    h.set_size(size);
    h.set_mode(0o644);
    h.set_cksum();
    h
}

/// Re-encrypts `src`'s archive to `out` with its entries passed through `edit` (which may
/// change or drop each), then `extra` raw entries appended.
fn rebuild(
    src: &Path,
    out: &Path,
    mut edit: impl FnMut(&str, Vec<u8>) -> Option<Vec<u8>>,
    extra: &[(tar::Header, Vec<u8>)],
) {
    let mut b = tar::Builder::new(Vec::new());
    for (path, t, data) in entries(&decrypt(src)) {
        let data = if t == tar::EntryType::Regular {
            match edit(&path, data) {
                Some(d) => d,
                None => continue,
            }
        } else {
            data
        };
        let mut h = raw_header(&path, t, data.len() as u64, None);
        h.set_mode(if t.is_dir() { 0o755 } else { 0o644 });
        h.set_cksum();
        b.append(&h, &data[..]).unwrap();
    }
    for (h, data) in extra {
        b.append(h, &data[..]).unwrap();
    }
    encrypt(&b.into_inner().unwrap(), out);
}

/// `policy.db` bytes changed by `sql`.
fn edit_db(bytes: Vec<u8>, sql: &str) -> Vec<u8> {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("policy.db");
    std::fs::write(&p, bytes).unwrap();
    let c = rusqlite::Connection::open(&p).unwrap();
    c.execute_batch(sql).unwrap();
    drop(c);
    std::fs::read(&p).unwrap()
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// Lowercase hex SHA-256 of `archive`'s bytes: what `inspect_archive` reports.
fn digest_of(archive: &Path) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(std::fs::read(archive).unwrap())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The digest the user confirmed: the file's own, as `inspect_archive` would report it (also
/// for archives that fail before inspect could report one).
fn confirmed(archive: &Path) -> RestoreConfirm {
    RestoreConfirm::Digest(digest_of(archive))
}

fn restore(root: &Path, archive: &Path) -> Result<export::RestoreSummary, ExportError> {
    export::restore(root, archive, PASS, confirmed(archive))
}

/// Asserts that `res` failed as `matches` and nothing under `root` changed.
#[track_caller]
fn assert_untouched(
    what: &str,
    root: &Path,
    before: &BTreeMap<PathBuf, Vec<u8>>,
    res: Result<export::RestoreSummary, ExportError>,
    matches: impl Fn(&ExportError) -> bool,
) {
    match &res {
        Err(e) if matches(e) => {}
        other => panic!("{what}: unexpected {:?}", other.as_ref().map(|_| "Ok")),
    }
    assert!(&snapshot(root) == before, "{what}: files changed");
    assert!(
        !root.join(".restore-staging").exists(),
        "{what}: staging left"
    );
    assert!(!root.join(".replaced").exists(), "{what}: .replaced left");
}

fn always_only(grants: &[pidroid_core::broker::Grant]) {
    let caps: Vec<_> = grants.iter().map(|g| (g.verb, g.path.clone())).collect();
    assert_eq!(
        caps,
        vec![(Verb::Read, common::net(ALWAYS_ORIGIN))],
        "{grants:?}"
    );
    assert_eq!(grants[0].scope, GrantScope::Always);
}

/// A full restore brings back no grant for one chat. An "always" Allow on an extension's own
/// path goes where such a grant denied part of what it allows, so the user is asked again.
#[test]
fn a_full_restore_keeps_no_allow_over_a_dropped_extension_deny() {
    cheap_scrypt();
    let tmp = tempfile::tempdir().unwrap();
    let (src, dest) = (tmp.path().join("src"), tmp.path().join("dest"));
    let out = tmp.path().join("backup.age");
    {
        let dir = DataDir::open(src.clone()).unwrap();
        PolicyStore::open(&dir.policy_db()).unwrap();
        rusqlite::Connection::open(dir.policy_db())
            .unwrap()
            .execute_batch(
                "INSERT INTO grants(verb, path, match_kind, mode, scope, conversation,
                         created_ms)
                     VALUES
                       ('read', '/ext/e/a', 'prefix', 'allow', 'always', NULL, 1),
                       ('read', '/ext/e/a/13', 'exact', 'deny', 'conversation', '1', 1),
                       ('read', '/ext/e/a2', 'prefix', 'allow', 'always', NULL, 1),
                       ('write', '/ext/e/a', 'prefix', 'allow', 'always', NULL, 1),
                       ('read', '/fs/files', 'prefix', 'allow', 'always', NULL, 1),
                       ('read', '/fs/files/13', 'exact', 'deny', 'conversation', '1', 1);",
            )
            .unwrap();
    }
    export::export_dir(&src, &out, PASS).unwrap();
    let summary = restore(&dest, &out).unwrap();
    let listed: Vec<String> = summary
        .grants_restored
        .iter()
        .map(|g| format!("{} {}", g.verb, g.path))
        .collect();
    let kept = ["read /ext/e/a2", "write /ext/e/a", "read /fs/files"];
    assert_eq!(listed, kept);
    let dir = DataDir::open(dest).unwrap();
    let policy = PolicyStore::open(&dir.policy_db()).unwrap();
    let stored: u32 = rusqlite::Connection::open(dir.policy_db())
        .unwrap()
        .query_row("SELECT count(*) FROM grants", [], |r| r.get(0))
        .unwrap();
    assert_eq!(stored, 3);
    let audit = policy.audit_tail(1).unwrap().remove(0);
    assert_eq!(audit.detail["grants_restored"], 3);
}

#[tokio::test]
async fn roundtrip() {
    let src = source().await;
    let dest = src.tmp.path().join("restored");
    let summary = restore(&dest, &src.archive()).unwrap();
    always_only(&summary.grants_restored);
    assert_eq!(summary.files, 1);
    assert!(summary.databases.contains(&"db/harness.db".to_string()));

    assert!(!dest.join("keys").join(SECRETS_FILE).exists());
    assert_eq!(
        std::fs::read_to_string(dest.join("vfs/files/a.md")).unwrap(),
        FILE_TEXT
    );
    {
        let dir = DataDir::open(dest.clone()).unwrap();
        let policy = PolicyStore::open(&dir.policy_db()).unwrap();
        let secrets = SecretStore::open(dir.secrets_file(), test_cipher(&dest), policy.clone());
        assert!(secrets.list().unwrap().is_empty());
        let kinds: Vec<_> = policy
            .audit_tail(100)
            .unwrap()
            .into_iter()
            .map(|r| (r.kind, r.detail))
            .collect();
        assert_eq!(
            kinds[0],
            (
                "Restore".to_string(),
                serde_json::json!({
                    "grants_restored": 1,
                    "parts": Part::ALL.map(Part::as_str),
                })
            )
        );
        assert!(kinds.iter().any(|(k, _)| k == "GrantSet"), "{kinds:?}");
        assert!(kinds.iter().any(|(k, _)| k == "SecretChanged"), "{kinds:?}");
        let budget = ModelBudget::new(policy, Arc::new(SystemClock)).status();
        assert_eq!(
            budget.limits,
            BudgetLimits {
                daily_requests: None,
                daily_bytes: None,
            }
        );
        assert_eq!((budget.requests, budget.bytes), (0, 0));
    }

    let server = hello_server(1).await;
    // The restored data starts with no key.
    let agent = within(
        "start without a key",
        Agent::start(config_without_key(&dest, &server.origin())),
    )
    .await
    .unwrap();
    assert!(agent.registry().unwrap().usable().is_empty());
    within("close", agent.close()).await.unwrap();
    let agent = within("start", Agent::start(test_config(&dest, &server.origin())))
        .await
        .unwrap();
    let transcript = within("transcript", agent.transcript()).await.unwrap();
    assert_eq!(
        transcript,
        vec![
            ("user".to_string(), "hello".to_string()),
            ("assistant".to_string(), "Hello there.".to_string())
        ]
    );
    always_only(&agent.grants().list().unwrap());
    agent.close().await.unwrap();
}

#[tokio::test]
async fn export_is_encrypted() {
    let src = source().await;
    let bytes = std::fs::read(src.archive()).unwrap();
    assert!(!contains(&bytes, b"SQLite format 3\0"));
    assert!(!contains(&bytes, FILE_TEXT.as_bytes()));
    // The plaintext does hold both.
    let plain = decrypt(&src.archive());
    assert!(contains(&plain, b"SQLite format 3\0"));
    assert!(contains(&plain, FILE_TEXT.as_bytes()));
}

#[tokio::test]
async fn bad_restores_change_nothing() {
    let src = source().await;
    let root = src.root();
    let before = snapshot(&root);
    let dir = src.tmp.path();
    let corrupt = |e: &ExportError| matches!(e, ExportError::Corrupt(_));
    let unsafe_ = |e: &ExportError| matches!(e, ExportError::UnsafeArchive(_));

    let res = export::restore(&root, &src.archive(), "wrong", confirmed(&src.archive()));
    assert_untouched("wrong passphrase", &root, &before, res, |e| {
        matches!(e, ExportError::BadPassphrase)
    });

    let truncated = dir.join("truncated.age");
    let bytes = std::fs::read(src.archive()).unwrap();
    std::fs::write(&truncated, &bytes[..bytes.len() - 100]).unwrap();
    assert_untouched(
        "truncated",
        &root,
        &before,
        restore(&root, &truncated),
        corrupt,
    );

    // Format 1 (no `vfs/inbox`), format 2 (no overlay generations) and a later one are refused.
    for format in [1, 2, 5] {
        let other = dir.join(format!("format{format}.age"));
        rebuild(
            &src.archive(),
            &other,
            |p, d| {
                Some(if p == "manifest.json" {
                    format!(r#"{{"format":{format},"createdMs":1,"pidroidCore":"0.0.0"}}"#)
                        .into_bytes()
                } else {
                    d
                })
            },
            &[],
        );
        assert_untouched(
            "other format",
            &root,
            &before,
            restore(&root, &other),
            |e| matches!(e, ExportError::UnsupportedFormat(n) if *n == format),
        );
    }

    let unsafe_entries = [
        (
            "dotdot",
            raw_header("../escape", tar::EntryType::Regular, 1, None),
        ),
        (
            "dotdot inside",
            raw_header("vfs/files/../../escape", tar::EntryType::Regular, 1, None),
        ),
        (
            "absolute",
            raw_header("/abs", tar::EntryType::Regular, 1, None),
        ),
        (
            "symlink",
            raw_header("vfs/files/l", tar::EntryType::Symlink, 0, Some("/etc")),
        ),
        (
            "hard link",
            raw_header(
                "vfs/files/h",
                tar::EntryType::Link,
                0,
                Some("db/harness.db"),
            ),
        ),
        (
            "outside roots",
            raw_header("keys/secret.key", tar::EntryType::Regular, 1, None),
        ),
        (
            "fifo",
            raw_header("vfs/files/f", tar::EntryType::Fifo, 0, None),
        ),
    ];
    for (what, h) in unsafe_entries {
        let out = dir.join("unsafe.age");
        let data = vec![b'x'; h.size().unwrap() as usize];
        rebuild(&src.archive(), &out, |_, d| Some(d), &[(h, data)]);
        assert_untouched(what, &root, &before, restore(&root, &out), unsafe_);
    }

    let crafted = [
        (
            "audit trigger",
            "CREATE TRIGGER mint AFTER INSERT ON audit BEGIN \
             INSERT INTO grants(verb, path, match_kind, mode, scope, created_ms) \
             VALUES ('read', '/net/https/com.example.evil/', 'prefix', 'allow', 'always', 0); \
             END;",
        ),
        ("extra view", "CREATE VIEW v AS SELECT 1;"),
        ("version 99", "PRAGMA user_version = 99;"),
        (
            "narrow deny grant",
            "INSERT INTO grants(verb, path, match_kind, mode, scope, created_ms) \
             VALUES ('write', '/fs/files/a', 'prefix', 'deny', 'always', 0);",
        ),
        (
            "source-wide allow of links, which are allowed only per origin",
            "INSERT INTO grants(verb, path, match_kind, mode, scope, created_ms) \
             VALUES ('call', '/device/open', 'prefix', 'allow', 'always', 0);",
        ),
    ];
    for (what, sql) in crafted {
        let out = dir.join("crafted.age");
        rebuild(
            &src.archive(),
            &out,
            |p, d| {
                Some(if p == "policy/policy.db" {
                    edit_db(d, sql)
                } else {
                    d
                })
            },
            &[],
        );
        assert_untouched(what, &root, &before, restore(&root, &out), corrupt);
    }

    let corrupt_db = dir.join("corrupt-db.age");
    rebuild(
        &src.archive(),
        &corrupt_db,
        |p, mut d| {
            if p == "db/harness.db" {
                let n = d.len();
                d[n / 2..].fill(0xa5);
            }
            Some(d)
        },
        &[],
    );
    assert_untouched(
        "corrupt harness.db",
        &root,
        &before,
        restore(&root, &corrupt_db),
        corrupt,
    );
}

#[tokio::test]
async fn other_version_refused() {
    let src = source().await;
    let root = src.root();
    let before = snapshot(&root);
    for version in [2, 99] {
        let out = src.tmp.path().join("version.age");
        rebuild(
            &src.archive(),
            &out,
            |p, d| {
                Some(if p == "policy/policy.db" {
                    edit_db(d, &format!("PRAGMA user_version = {version};"))
                } else {
                    d
                })
            },
            &[],
        );
        let res = restore(&root, &out);
        if let Err(ExportError::Corrupt(msg)) = &res {
            assert!(msg.contains(&format!("version {version}")), "{msg}");
        }
        assert_untouched(&format!("version {version}"), &root, &before, res, |e| {
            matches!(e, ExportError::Corrupt(_))
        });
    }
}

#[tokio::test]
async fn interrupted_restore_rolled_back() {
    let src = source().await;
    let root = src.root();
    let before = snapshot(&root);
    // 1: the live db/ moved away only; 2: and the staged db/ moved in.
    for moves in [1, 2] {
        let res = export::debug_restore_interrupted(
            &root,
            &src.archive(),
            PASS,
            confirmed(&src.archive()),
            &DATA.into_iter().collect(),
            moves,
        );
        assert!(res.is_err());
        assert!(root.join(".replaced/db").exists());
        assert_eq!(root.join("db").exists(), moves == 2, "moves {moves}");
        assert!(root.join(".restore-staging").exists());

        drop(DataDir::open(root.clone()).unwrap());
        assert!(!root.join(".replaced").exists());
        assert!(!root.join(".restore-staging").exists());
        assert!(snapshot(&root) == before, "moves {moves}: files changed");
    }
}

/// The store's directory is one of the swapped ones: a restore cut off while it is moving leaves the old store.
#[tokio::test]
async fn interrupted_restore_keeps_the_old_git_store() {
    let src = source().await;
    let root = src.root();
    std::fs::create_dir_all(root.join("js/git")).unwrap();
    std::fs::write(root.join("js/git/marker"), b"mine").unwrap();
    let before = snapshot(&root);
    // The store is the last of the ten swapped directories (`datadir::SWAPPED`).
    let n = 10;
    // The live store moved away only, then the staged one moved in.
    for moves in [2 * (n - 1) + 1, 2 * n] {
        let res = export::debug_restore_interrupted(
            &root,
            &src.archive(),
            PASS,
            confirmed(&src.archive()),
            &DATA.into_iter().collect(),
            moves,
        );
        assert!(res.is_err());
        assert!(root.join(".replaced/js/git/marker").exists());
        drop(DataDir::open(root.clone()).unwrap());
        assert!(snapshot(&root) == before, "moves {moves}: files changed");
    }
}

#[tokio::test]
async fn no_secrets_in_archive() {
    let src = source().await;
    let plain = decrypt(&src.archive());
    let list = entries(&plain);
    assert!(
        list.iter().all(|(p, _, _)| !p.starts_with("keys")),
        "{:?}",
        list.iter().map(|e| &e.0).collect::<Vec<_>>()
    );
    assert!(!contains(&plain, OTHER_VALUE.as_bytes()));
    assert!(!contains(&plain, TEST_KEY.as_bytes()));
    // The key file, and each sealed entry of the secrets file: the entries' names are not
    // secret (the audit names a changed secret), so the JSON around them does not count.
    let key_file = std::fs::read(src.root().join("keys").join(KEY_FILE)).unwrap();
    let sealed: serde_json::Value =
        serde_json::from_slice(&std::fs::read(src.root().join("keys").join(SECRETS_FILE)).unwrap())
            .unwrap();
    let mut files = vec![(KEY_FILE, key_file)];
    for e in sealed["secrets"].as_object().unwrap().values() {
        files.push((SECRETS_FILE, e.as_str().unwrap().as_bytes().to_vec()));
    }
    assert_eq!(files.len(), 3, "{sealed}");
    for (f, sealed) in files {
        assert!(sealed.len() >= 16, "{f}");
        for w in sealed.windows(16) {
            assert!(
                !contains(&plain, w),
                "a 16-byte window of {f} is in the archive"
            );
        }
    }
}

#[tokio::test]
async fn restore_keeps_device_secrets() {
    let src = source().await;
    let dest = src.tmp.path().join("device");
    let cipher = test_cipher(&dest);
    let Some(row) = keyed_row() else { return };
    let binding = builtin_binding(builtin(&row.id).unwrap()).unwrap();
    store_provider_key(&dest, cipher.clone(), &row.id, "test-device-key").unwrap();
    let sealed = std::fs::read(dest.join("keys").join(SECRETS_FILE)).unwrap();

    restore(&dest, &src.archive()).unwrap();

    assert_eq!(
        std::fs::read(dest.join("keys").join(SECRETS_FILE)).unwrap(),
        sealed
    );
    let dir = DataDir::open(dest.clone()).unwrap();
    let policy = PolicyStore::open(&dir.policy_db()).unwrap();
    let secrets = SecretStore::open(dir.secrets_file(), cipher, policy);
    assert_eq!(
        secrets.list().unwrap(),
        vec![(
            binding,
            CredentialState {
                kind: CredentialKind::ApiKey,
                expired: false
            }
        )]
    );
}

/// Task 0 (owner 2026-11-28): attachments are part of backups. `vfs/inbox` round-trips byte for
/// byte, and an image reference in its conversation is fitted again from the restored file.
#[tokio::test]
async fn export_includes_inbox() {
    cheap_scrypt();
    let tmp = tempfile::tempdir().unwrap();
    let server = hello_server(1).await;
    let root = tmp.path().join("data");
    let agent = within("start", Agent::start(test_config(&root, &server.origin())))
        .await
        .unwrap();
    let conv = within("new", agent.create_conversation(None))
        .await
        .unwrap();
    let mut jpeg = Vec::new();
    image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(64, 48, |x, y| {
        image::Rgb([x as u8 * 4, y as u8 * 5, 90])
    }))
    .write_to(
        &mut std::io::Cursor::new(&mut jpeg),
        image::ImageFormat::Jpeg,
    )
    .unwrap();
    let rel = format!("inbox/attachments/{conv}/20261128-120000-abcd/photo.jpg");
    let on_disk = root.join("vfs").join(&rel);
    std::fs::create_dir_all(on_disk.parent().unwrap()).unwrap();
    std::fs::write(&on_disk, &jpeg).unwrap();
    let paths = [format!("/{rel}")];
    within(
        "submit",
        agent.submit_with("what is this", "r1", Some(&conv), &paths),
    )
    .await
    .unwrap();
    let out = tmp.path().join("out.age");
    let summary = within("export", agent.export(&out, PASS)).await.unwrap();
    assert_eq!(summary.files, 1);
    within("close", agent.close()).await.unwrap();
    let names: Vec<String> = entries(&decrypt(&out)).into_iter().map(|e| e.0).collect();
    assert!(names.contains(&format!("vfs/{rel}")), "{names:?}");

    let dest = tmp.path().join("restored");
    let restored = restore(&dest, &out).unwrap();
    assert_eq!(restored.files, 1);
    assert_eq!(std::fs::read(dest.join("vfs").join(&rel)).unwrap(), jpeg);
    // A fresh runtime has no fitted image cached: the next request fits it again from the file.
    let server = hello_server(1).await;
    let agent = within("start", Agent::start(test_config(&dest, &server.origin())))
        .await
        .unwrap();
    within("submit", agent.submit("and now?", "r2", Some(&conv)))
        .await
        .unwrap();
    let body: serde_json::Value = serde_json::from_slice(&server.requests()[0].body).unwrap();
    let first = &body["messages"][0]["content"];
    let images: Vec<_> = first
        .as_array()
        .unwrap()
        .iter()
        .filter(|b| b["type"] == "image")
        .collect();
    assert_eq!(images.len(), 1, "{first}");
    agent.close().await.unwrap();
}

#[tokio::test]
async fn export_skips_symlinks() {
    cheap_scrypt();
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("data");
    drop(DataDir::open(root.clone()).unwrap());
    std::fs::write(root.join("vfs/files/real.txt"), "real").unwrap();
    std::os::unix::fs::symlink("/etc/hostname", root.join("vfs/files/link")).unwrap();
    std::os::unix::fs::symlink("/etc", root.join("vfs/extensions/dirlink")).unwrap();
    let out = tmp.path().join("out.age");
    let summary = export::export_dir(&root, &out, PASS).unwrap();
    assert_eq!(summary.files, 1);
    let names: Vec<String> = entries(&decrypt(&out)).into_iter().map(|e| e.0).collect();
    assert!(
        names.contains(&"vfs/files/real.txt".to_string()),
        "{names:?}"
    );
    assert!(names.iter().all(|n| !n.contains("link")), "{names:?}");
}

#[tokio::test]
async fn inspect_shows_grants() {
    let src = source().await;
    let before_root = snapshot(&src.root());
    let before_tmp = snapshot(src.tmp.path());
    let summary = export::inspect_archive(&src.archive(), PASS).unwrap();
    always_only(&summary.grants_restored);
    assert_eq!(summary.files, 1);
    assert!(snapshot(&src.root()) == before_root);
    assert!(snapshot(src.tmp.path()) == before_tmp);
}

#[tokio::test]
async fn restore_refused_while_running() {
    let src = source().await;
    let server = hello_server(1).await;
    let agent = within(
        "start",
        Agent::start(test_config(&src.root(), &server.origin())),
    )
    .await
    .unwrap();
    assert!(matches!(
        restore(&src.root(), &src.archive()),
        Err(ExportError::Locked)
    ));
    assert!(matches!(
        export::export_dir(&src.root(), &src.tmp.path().join("x.age"), PASS),
        Err(ExportError::Locked)
    ));
    agent.close().await.unwrap();
}

/// A grant handle kept after the agent closes holds the data directory's lock, so a restore
/// cannot swap `policy/` under it (its writes would land in the replaced file); dropping it
/// releases the directory.
#[tokio::test]
async fn kept_grant_handle_blocks_restore() {
    let src = source().await;
    let server = hello_server(1).await;
    let agent = within(
        "start",
        Agent::start(test_config(&src.root(), &server.origin())),
    )
    .await
    .unwrap();
    let grants = agent.grants();
    let budget = agent.budget();
    within("close", agent.close()).await.unwrap();
    assert!(matches!(
        restore(&src.root(), &src.archive()),
        Err(ExportError::Locked)
    ));
    drop(grants);
    assert!(matches!(
        restore(&src.root(), &src.archive()),
        Err(ExportError::Locked)
    ));
    drop(budget);
    restore(&src.root(), &src.archive()).unwrap();
}

#[tokio::test]
async fn live_export_consistent() {
    cheap_scrypt();
    // The reply streams slowly, so exports run while Durable writes.
    let mut slow: Vec<Step> = vec![];
    for ev in FIXTURE.split_inclusive("\n\n") {
        slow.push(Step::Chunk(ev.as_bytes().to_vec()));
        slow.push(Step::Sleep(Duration::from_millis(150)));
    }
    slow.push(Step::End);
    let server = ScriptedServer::start(vec![("/v1/messages", vec![slow])]).await;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("data");
    let agent = std::sync::Arc::new(
        within("start", Agent::start(test_config(&root, &server.origin())))
            .await
            .unwrap(),
    );
    let a = agent.clone();
    let turn = tokio::spawn(async move { a.submit("hello", "r1", None).await });
    let mut archives = vec![];
    for i in 0..5 {
        let out = tmp.path().join(format!("live{i}.age"));
        within("export", agent.export(&out, PASS)).await.unwrap();
        archives.push(out);
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    within("turn", turn).await.unwrap().unwrap();
    std::sync::Arc::try_unwrap(agent)
        .ok()
        .unwrap()
        .close()
        .await
        .unwrap();

    for (i, archive) in archives.iter().enumerate() {
        let dest = tmp.path().join(format!("restored{i}"));
        restore(&dest, archive).unwrap();
        let c = rusqlite::Connection::open(dest.join("db/harness.db")).unwrap();
        let ok: String = c
            .query_row("PRAGMA integrity_check", [], |r| r.get(0))
            .unwrap();
        assert_eq!(ok, "ok");
        drop(c);
        let server = hello_server(1).await;
        let agent = within("reopen", Agent::start(test_config(&dest, &server.origin())))
            .await
            .unwrap();
        within("transcript", agent.transcript()).await.unwrap();
        agent.close().await.unwrap();
    }
}

/// `/shared` grants are install state (the tree map and URI permissions stay on the device),
/// so a restore drops them and inspect does not list them; other `always` grants come back.
#[tokio::test]
async fn shared_grants_not_restored() {
    cheap_scrypt();
    let tmp = tempfile::tempdir().unwrap();
    let server = hello_server(0).await;
    let root = tmp.path().join("data");
    let agent = within("start", Agent::start(test_config(&root, &server.origin())))
        .await
        .unwrap();
    for verb in [Verb::Read, Verb::Write] {
        agent
            .grants()
            .set(common::spec(
                verb,
                path::parse("/fs/shared/docs").unwrap(),
                Mode::Allow,
                GrantScope::Always,
            ))
            .unwrap();
    }
    agent
        .grants()
        .set(grant_spec(ALWAYS_ORIGIN, GrantScope::Always))
        .unwrap();
    let out = tmp.path().join("out.age");
    within("export", agent.export(&out, PASS)).await.unwrap();
    within("close", agent.close()).await.unwrap();

    always_only(&export::inspect_archive(&out, PASS).unwrap().grants_restored);
    let dest = tmp.path().join("restored");
    always_only(&restore(&dest, &out).unwrap().grants_restored);
    let agent = within("start", Agent::start(test_config(&dest, &server.origin())))
        .await
        .unwrap();
    always_only(&agent.grants().list().unwrap());
    agent.close().await.unwrap();
}

#[tokio::test]
async fn inspect_reports_digest() {
    let src = source().await;
    let summary = export::inspect_archive(&src.archive(), PASS).unwrap();
    assert_eq!(summary.digest, digest_of(&src.archive()));
    assert_eq!(summary.digest.len(), 64);
    assert!(summary
        .digest
        .bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
}

/// A second valid export of `src`'s data with the same passphrase (a different archive: new
/// age salt and nonce).
fn second_export(src: &Source) -> PathBuf {
    let out = src.tmp.path().join("second.age");
    export::export_dir(&src.root(), &out, PASS).unwrap();
    out
}

#[tokio::test]
async fn restore_needs_the_inspected_digest() {
    let src = source().await;
    let root = src.root();
    let archive = src.archive();
    let old = export::inspect_archive(&archive, PASS).unwrap().digest;
    let second = second_export(&src);
    std::fs::rename(&second, &archive).unwrap();
    assert_ne!(digest_of(&archive), old);
    let before = snapshot(&root);
    let res = export::restore(&root, &archive, PASS, RestoreConfirm::Digest(old));
    assert_untouched("replaced archive", &root, &before, res, |e| {
        matches!(e, ExportError::ArchiveChanged)
    });
}

#[tokio::test]
async fn appended_byte_changes_nothing() {
    let src = source().await;
    let root = src.root();
    let archive = src.archive();
    let old = export::inspect_archive(&archive, PASS).unwrap().digest;
    let mut bytes = std::fs::read(&archive).unwrap();
    bytes.push(0);
    std::fs::write(&archive, bytes).unwrap();
    let before = snapshot(&root);
    let res = export::restore(&root, &archive, PASS, RestoreConfirm::Digest(old));
    assert_untouched("appended byte", &root, &before, res, |e| {
        matches!(e, ExportError::Corrupt(_) | ExportError::ArchiveChanged)
    });
}

#[tokio::test]
async fn restore_with_matching_digest() {
    let src = source().await;
    let dest = src.tmp.path().join("restored");
    let inspected = export::inspect_archive(&src.archive(), PASS).unwrap();
    let summary = export::restore(
        &dest,
        &src.archive(),
        PASS,
        RestoreConfirm::Digest(inspected.digest.clone()),
    )
    .unwrap();
    assert_eq!(summary, inspected);
    assert_eq!(
        std::fs::read_to_string(dest.join("vfs/files/a.md")).unwrap(),
        FILE_TEXT
    );
}

/// The restored source folder has not been looked at for the installed version.
#[tokio::test]
async fn restoring_files_forgets_the_source_folder_record() {
    let src = source().await;
    let dest = src.tmp.path().join("restored");
    restore(&dest, &src.archive()).unwrap();
    let record = dest.join("js/working-copy.json");
    std::fs::write(
        &record,
        r#"{"done":"0123456789012345678901234567890123456789"}"#,
    )
    .unwrap();
    restore(&dest, &src.archive()).unwrap();
    assert!(!record.exists());
}

/// Cut at any point, a restore leaves the record with the folder it is about: both replaced, or neither.
#[tokio::test]
async fn an_interrupted_restore_keeps_the_record_with_its_folder() {
    let src = source().await;
    let root = src.tmp.path().join("restored");
    restore(&root, &src.archive()).unwrap();
    let record = root.join("js/working-copy.json");
    let mut committed = 0;
    for moves in 1.. {
        std::fs::write(&record, "{}").unwrap();
        let res = export::debug_restore_interrupted(
            &root,
            &src.archive(),
            PASS,
            confirmed(&src.archive()),
            &DATA.into_iter().collect(),
            moves,
        );
        if res.is_ok() {
            break;
        }
        let rolls_back = root.join(".replaced").exists();
        drop(DataDir::open(root.clone()).unwrap());
        assert_eq!(record.exists(), rolls_back, "moves {moves}");
        committed += usize::from(!rolls_back);
    }
    assert_eq!(committed, 1, "one cut falls after the commit");
}

#[test]
fn user_messages() {
    let cases = [
        (
            ExportError::Locked,
            "PiDroid is still using its data. Close it and try again.",
        ),
        (ExportError::BadPassphrase, "The passphrase is wrong."),
        (
            ExportError::Corrupt("x".into()),
            "This file is not a PiDroid backup, or it is damaged.",
        ),
        (
            ExportError::UnsafeArchive("x".into()),
            "This backup contains entries PiDroid will not restore.",
        ),
        (
            ExportError::UnsupportedFormat(2),
            "This backup was made by a different version of PiDroid (format 2).",
        ),
        (
            ExportError::Io("disk full".into()),
            "The file could not be read or written (disk full).",
        ),
        (
            ExportError::ArchiveChanged,
            "The backup file changed after it was checked. Check it again.",
        ),
    ];
    for (e, want) in cases {
        assert_eq!(e.user_message(), want, "{e:?}");
    }
}

/// Plan 1c Task 2: `surfaces.db` is exported like every `db/**.db`, and a restore brings the
/// pinned surfaces back.
#[tokio::test]
async fn export_includes_surfaces() {
    cheap_scrypt();
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("data");
    let agent = within(
        "start",
        Agent::start(test_config(&root, "http://127.0.0.1:9")),
    )
    .await
    .unwrap();
    let pinned = SurfaceInput {
        catalog_id: BASIC_CATALOG_V1.into(),
        components_json: r#"[{"id":"root","component":"Text","text":"hi"}]"#.into(),
        data_json: "{}".into(),
        surface_key: "hello".into(),
        conversation_id: Some("c1".into()),
    };
    let id = agent.surfaces().pin(&pinned, 1_000).unwrap();
    let out = tmp.path().join("out.age");
    let summary = within("export", agent.export(&out, PASS)).await.unwrap();
    assert!(
        summary.databases.contains(&"db/surfaces.db".to_string()),
        "{:?}",
        summary.databases
    );
    within("close", agent.close()).await.unwrap();

    let dest = tmp.path().join("restored");
    restore(&dest, &out).unwrap();
    let home = surfaces::read_home(&dest.join("db")).unwrap();
    assert_eq!(home.len(), 1, "{home:?}");
    assert_eq!(home[0].id, id);
    assert_eq!(home[0].components_json, pinned.components_json);
    assert_eq!(home[0].data_json, pinned.data_json);
    assert_eq!(home[0].updated_ms, 1_000);
    assert_eq!(home[0].surface_key, "hello");
    assert_eq!(home[0].conversation_id.as_deref(), Some("c1"));
}

/// An archive whose `surfaces.db` is neither this build's version 3 nor 2.0.0's version 2, or
/// whose schema is not that version's, is refused up front, instead of restoring a directory the
/// next start refuses.
#[tokio::test]
async fn surfaces_other_schema_refused() {
    let src = source().await;
    let root = src.root();
    let before = snapshot(&root);
    for (what, sql) in [
        ("version 2 with version 3's ui_slots", "PRAGMA user_version = 2;"),
        ("version 1", "PRAGMA user_version = 1;"),
        ("version 4", "PRAGMA user_version = 4;"),
        (
            "extra trigger",
            "CREATE TRIGGER t AFTER DELETE ON surfaces BEGIN SELECT 1; END;",
        ),
        (
            "51 rows",
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 51) \
             INSERT INTO surfaces SELECT 'srf_' || i, i, 'c', '[]', '{}', 0, 'k', NULL FROM n;",
        ),
        (
            "oversized row",
            "INSERT INTO surfaces VALUES ('srf_big', 1, 'c', hex(zeroblob(131073)), '{}', 0, 'k', NULL);",
        ),
    ] {
        let out = src.tmp.path().join("surfaces.age");
        rebuild(
            &src.archive(),
            &out,
            |p, d| {
                Some(if p == "db/surfaces.db" {
                    edit_db(d, sql)
                } else {
                    d
                })
            },
            &[],
        );
        assert_untouched(what, &root, &before, restore(&root, &out), |e| {
            matches!(e, ExportError::Corrupt(_))
        });
    }
}

/// A directory entry under `db/` named like a database is refused: the database checks look
/// only at files, so it would slip a `*.db` name past them.
#[tokio::test]
async fn db_named_directory_refused() {
    let src = source().await;
    let root = src.root();
    let before = snapshot(&root);
    let mut h = raw_header("db/x.db", tar::EntryType::Directory, 0, None);
    h.set_mode(0o755);
    h.set_cksum();
    let out = src.tmp.path().join("dir.age");
    rebuild(&src.archive(), &out, |_, d| Some(d), &[(h, vec![])]);
    assert_untouched("db/x.db dir", &root, &before, restore(&root, &out), |e| {
        matches!(e, ExportError::UnsafeArchive(_))
    });
}

/// Plan 1d Task 6: the user's instructions (`config/instructions.md`, outside the VFS) are
/// exported and restored with the rest of the user's data. An archive whose instructions are
/// over the 32 KiB cap is refused.
#[tokio::test]
async fn export_includes_instructions() {
    cheap_scrypt();
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("data");
    let agent = within(
        "start",
        Agent::start(test_config(&root, "http://127.0.0.1:9")),
    )
    .await
    .unwrap();
    let text = "Answer in French. 7d2a";
    std::fs::write(root.join("config/instructions.md"), text).unwrap();
    let out = tmp.path().join("out.age");
    let summary = within("export", agent.export(&out, PASS)).await.unwrap();
    assert_eq!(summary.files, 0, "the instructions are not VFS files");
    within("close", agent.close()).await.unwrap();
    let archived: Vec<_> = entries(&decrypt(&out))
        .into_iter()
        .filter(|(p, _, _)| p.starts_with("config"))
        .collect();
    assert_eq!(
        archived,
        vec![
            ("config".to_string(), tar::EntryType::Directory, vec![]),
            (
                "config/instructions.md".to_string(),
                tar::EntryType::Regular,
                text.as_bytes().to_vec()
            ),
        ]
    );

    let dest = tmp.path().join("restored");
    std::fs::create_dir_all(dest.join("config")).unwrap();
    std::fs::write(dest.join("config/instructions.md"), "replaced").unwrap();
    restore(&dest, &out).unwrap();
    assert_eq!(
        std::fs::read_to_string(dest.join("config/instructions.md")).unwrap(),
        text
    );

    let before = snapshot(&dest);
    let big = tmp.path().join("big.age");
    rebuild(
        &out,
        &big,
        |p, d| {
            Some(if p == "config/instructions.md" {
                vec![b'a'; 32 * 1024 + 1]
            } else {
                d
            })
        },
        &[],
    );
    assert_untouched(
        "big instructions",
        &dest,
        &before,
        restore(&dest, &big),
        |e| matches!(e, ExportError::UnsafeArchive(_)),
    );
    let mut h = raw_header("config/other.md", tar::EntryType::Regular, 1, None);
    h.set_mode(0o644);
    h.set_cksum();
    let other = tmp.path().join("other.age");
    rebuild(&out, &other, |_, d| Some(d), &[(h, b"x".to_vec())]);
    assert_untouched(
        "config/other.md",
        &dest,
        &before,
        restore(&dest, &other),
        |e| matches!(e, ExportError::UnsafeArchive(_)),
    );
}

/// Task 6 review I1: tar honours a PAX `size` record over the header's size, so the cap on
/// `config/instructions.md` must check the size unpacking writes. A header saying 0 bytes
/// with a PAX record saying 40,000 is refused.
#[tokio::test]
async fn pax_size_instructions_refused() {
    let src = source().await;
    let root = src.root();
    let before = snapshot(&root);
    let mut b = tar::Builder::new(Vec::new());
    for (path, t, data) in entries(&decrypt(&src.archive())) {
        let mut h = raw_header(&path, t, data.len() as u64, None);
        h.set_mode(if t.is_dir() { 0o755 } else { 0o644 });
        h.set_cksum();
        b.append(&h, &data[..]).unwrap();
    }
    let mut dir = raw_header("config", tar::EntryType::Directory, 0, None);
    dir.set_mode(0o755);
    dir.set_cksum();
    b.append(&dir, &[][..]).unwrap();
    // "14 size=40000\n" is 14 bytes long, its own length included.
    let record = b"14 size=40000\n";
    let pax = raw_header("pax", tar::EntryType::XHeader, record.len() as u64, None);
    b.append(&pax, &record[..]).unwrap();
    let file = raw_header("config/instructions.md", tar::EntryType::Regular, 0, None);
    let body = vec![b'a'; 40_000];
    let raw = b.get_mut();
    raw.extend_from_slice(file.as_bytes());
    raw.extend_from_slice(&body);
    raw.resize(raw.len().div_ceil(512) * 512, 0);
    let tar_bytes = b.into_inner().unwrap();
    // The archive really is read as a 40,000-byte file.
    let read: Vec<_> = entries(&tar_bytes)
        .into_iter()
        .filter(|(p, _, _)| p == "config/instructions.md")
        .map(|(_, _, d)| d.len())
        .collect();
    assert_eq!(read, vec![40_000]);
    let out = src.tmp.path().join("pax.age");
    encrypt(&tar_bytes, &out);
    assert_untouched(
        "PAX size",
        &root,
        &before,
        restore(&root, &out),
        |e| matches!(e, ExportError::UnsafeArchive(m) if m.contains("over 32 KiB")),
    );
}

/// Task 6 review M2: an instructions file over the cap (changed outside PiDroid) is exported
/// cut to 32 KiB on a character boundary, as the agent sees it, and the archive restores.
#[tokio::test]
async fn oversized_instructions_exported_cut() {
    cheap_scrypt();
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("data");
    let agent = within(
        "start",
        Agent::start(test_config(&root, "http://127.0.0.1:9")),
    )
    .await
    .unwrap();
    // One byte, then three-byte characters: 32 KiB falls inside one.
    let text = format!("x{}", "€".repeat(12_000));
    std::fs::write(root.join("config/instructions.md"), &text).unwrap();
    let out = tmp.path().join("out.age");
    within("export", agent.export(&out, PASS)).await.unwrap();
    within("close", agent.close()).await.unwrap();
    let kept = format!("x{}", "€".repeat((32 * 1024 - 1) / 3));
    let archived: Vec<_> = entries(&decrypt(&out))
        .into_iter()
        .filter(|(p, _, _)| p == "config/instructions.md")
        .map(|(_, _, d)| d)
        .collect();
    assert_eq!(archived, vec![kept.as_bytes().to_vec()]);
    let dest = tmp.path().join("restored");
    restore(&dest, &out).unwrap();
    assert_eq!(
        std::fs::read_to_string(dest.join("config/instructions.md")).unwrap(),
        kept
    );
}

/// Plan 2a Task 6: a restore keeps the installed versions and their pins, drops pending
/// proposals and empties `ext-staging` (P10); the pin is checked against the restored files.
#[test]
fn restore_keeps_pins_and_checks_them() {
    use pidroid_core::ext::{read_draft, ExtError, ExtensionStore};
    cheap_scrypt();
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("data");
    let greeter =
        read_draft(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ext/greeter"))
            .unwrap();
    let pending = {
        let dir = Arc::new(DataDir::open(root.clone()).unwrap());
        let policy = PolicyStore::in_data_dir(dir.clone()).unwrap();
        let store = ExtensionStore::new(dir, policy).unwrap();
        let id = store
            .stage(&greeter, "{}", &pidroid_core::ext::api_stamp())
            .unwrap();
        store.install(&id).unwrap();
        store.set_active("greeter", Some("1.0.0")).unwrap();
        let mut other = greeter.clone();
        other.files.insert(
            "package.json".into(),
            String::from_utf8(other.files["package.json"].clone())
                .unwrap()
                .replace("\"greeter\"", "\"other\"")
                .into_bytes(),
        );
        store
            .stage(&other, "{}", &pidroid_core::ext::api_stamp())
            .unwrap()
    };
    let out = tmp.path().join("out.age");
    export::export_dir(&root, &out, PASS).unwrap();
    let names: Vec<String> = entries(&decrypt(&out)).into_iter().map(|e| e.0).collect();
    assert!(
        !names.iter().any(|n| n.starts_with("ext-staging")),
        "{names:?}"
    );
    // Task 9 (ruling M4): the confirmation lists the extensions the backup brings back.
    let shown = export::inspect_archive(&out, PASS).unwrap().extensions;
    assert_eq!(
        shown,
        vec![export::RestoredExtension {
            name: "greeter".into(),
            version: "1.0.0".into(),
            active: true,
        }]
    );

    // Restored over the same directory: its staged proposal goes, with its row.
    restore(&root, &out).unwrap();
    assert!(!root.join("ext-staging").join(&pending).exists());
    let dir = Arc::new(DataDir::open(root.clone()).unwrap());
    let policy = PolicyStore::in_data_dir(dir.clone()).unwrap();
    let store = ExtensionStore::new(dir, policy).unwrap();
    assert!(matches!(
        store.install(&pending),
        Err(ExtError::NotFound(_))
    ));
    let versions = store.versions().unwrap();
    assert_eq!(versions.len(), 1);
    let v = &versions[0];
    assert_eq!(
        (v.name.as_str(), v.version.as_str(), v.active),
        ("greeter", "1.0.0", true)
    );
    assert_eq!(store.verify(v).unwrap(), greeter);
    let file = root.join("vfs/extensions/greeter/1.0.0/test.ts");
    std::fs::write(&file, b"// changed\n").unwrap();
    assert!(matches!(store.verify(v), Err(ExtError::PinMismatch { .. })));
}

/// Review I1: a restored `extensions` row whose name or version would leave
/// `vfs/extensions`, or that does not match its manifest, or whose digest is not hex, refuses
/// the restore and changes nothing.
#[test]
fn restore_refuses_bad_extension_rows() {
    use pidroid_core::ext::{read_draft, ExtensionStore};
    cheap_scrypt();
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("data");
    let greeter =
        read_draft(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ext/greeter"))
            .unwrap();
    {
        let dir = Arc::new(DataDir::open(root.clone()).unwrap());
        let policy = PolicyStore::in_data_dir(dir.clone()).unwrap();
        let store = ExtensionStore::new(dir, policy).unwrap();
        let id = store
            .stage(&greeter, "{}", &pidroid_core::ext::api_stamp())
            .unwrap();
        store.install(&id).unwrap();
    }
    let out = tmp.path().join("out.age");
    export::export_dir(&root, &out, PASS).unwrap();
    let before = snapshot(&root);
    for sql in [
        "UPDATE extensions SET name = '../workspace/x';",
        "UPDATE extensions SET version = '../../files/y';",
        "UPDATE extensions SET version = '2.0.0';",
        "UPDATE extensions SET digest = 'zz';",
        "UPDATE extensions SET bundled = 'yes';",
    ] {
        let bad = tmp.path().join("bad.age");
        rebuild(
            &out,
            &bad,
            |p, d| {
                Some(if p == "policy/policy.db" {
                    edit_db(d, sql)
                } else {
                    d
                })
            },
            &[],
        );
        assert_untouched(
            sql,
            &root,
            &before,
            restore(&root, &bad),
            |e| matches!(e, ExportError::Corrupt(m) if m.contains("extension")),
        );
    }
    // The unedited archive restores.
    restore(&root, &out).unwrap();
}

/// A restore keeps no review and no note: a proposal is answered only on the device it was made on.
#[test]
fn restore_keeps_no_review() {
    use pidroid_core::ext::{read_draft, ExtensionStore};
    cheap_scrypt();
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("data");
    let greeter =
        read_draft(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ext/greeter"))
            .unwrap();
    {
        let dir = Arc::new(DataDir::open(root.clone()).unwrap());
        let policy = PolicyStore::in_data_dir(dir.clone()).unwrap();
        let store = ExtensionStore::new(dir, policy).unwrap();
        store.stage(&greeter, "{}", "stamp-1").unwrap();
        assert_eq!(store.proposals().unwrap().len(), 1);
    }
    let db = root.join("policy/policy.db");
    rusqlite::Connection::open(&db)
        .unwrap()
        .execute_batch("INSERT INTO review_notes VALUES ('n', '1', 'told', '')")
        .unwrap();
    let out = tmp.path().join("out.age");
    export::export_dir(&root, &out, PASS).unwrap();
    restore(&root, &out).unwrap();
    let left: i64 = rusqlite::Connection::open(&db)
        .unwrap()
        .query_row(
            "SELECT (SELECT COUNT(*) FROM reviews) + (SELECT COUNT(*) FROM review_notes)",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(left, 0);
}

/// Plan 2b Task 6: a restore keeps each version's tests stamp; an archive whose `policy.db` is
/// the previous version (4) is refused and changes nothing.
#[test]
fn restore_keeps_stamps() {
    use pidroid_core::ext::{read_draft, ExtensionStore};
    cheap_scrypt();
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("data");
    let greeter =
        read_draft(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ext/greeter"))
            .unwrap();
    {
        let dir = Arc::new(DataDir::open(root.clone()).unwrap());
        let policy = PolicyStore::in_data_dir(dir.clone()).unwrap();
        let store = ExtensionStore::new(dir, policy).unwrap();
        let id = store.stage(&greeter, "{}", "stamp-1").unwrap();
        store.install(&id).unwrap();
    }
    let out = tmp.path().join("out.age");
    export::export_dir(&root, &out, PASS).unwrap();
    let before = snapshot(&root);
    let v4 = tmp.path().join("v4.age");
    rebuild(
        &out,
        &v4,
        |p, d| {
            Some(if p == "policy/policy.db" {
                edit_db(d, "PRAGMA user_version = 4;")
            } else {
                d
            })
        },
        &[],
    );
    assert_untouched(
        "version 4",
        &root,
        &before,
        restore(&root, &v4),
        |e| matches!(e, ExportError::Corrupt(m) if m.contains("version 4")),
    );
    restore(&root, &out).unwrap();
    let dir = Arc::new(DataDir::open(root.clone()).unwrap());
    let policy = PolicyStore::in_data_dir(dir.clone()).unwrap();
    let store = ExtensionStore::new(dir, policy).unwrap();
    let versions = store.versions().unwrap();
    assert_eq!(versions.len(), 1);
    assert_eq!(versions[0].tests_stamp.as_deref(), Some("stamp-1"));
}

/// Plan 2g Task 4: `config/providers.json` (the custom providers) is exported and restored as
/// `config/mcp.json` is; a custom provider's key is a secret and stays behind. An archive whose
/// `providers.json` is another version, or over 256 KiB, is refused and changes nothing.
#[tokio::test]
async fn providers_json_round_trips() {
    use pidroid_core::providers::custom::{CustomModel, CustomProvider, CustomStore};
    cheap_scrypt();
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("data");
    let agent = within(
        "start",
        Agent::start(test_config(&root, "http://127.0.0.1:9")),
    )
    .await
    .unwrap();
    let mut store = CustomStore::open(&root.join("config")).unwrap();
    let lan = CustomProvider {
        name: "lan".into(),
        base_url: "http://192.168.1.20:11434/v1".into(),
        local_network: true,
        key: false,
        models: vec![CustomModel {
            id: "library/llava@q4".into(),
            name: Some("LLaVA".into()),
            context_window: Some(32768),
            input: Some(vec!["text".into(), "image".into()]),
        }],
    };
    let prepared = store.prepare(lan, None, &[], &[]).unwrap();
    store.commit_prepared(prepared).unwrap();
    let written = std::fs::read(root.join("config/providers.json")).unwrap();
    let out = tmp.path().join("out.age");
    within("export", agent.export(&out, PASS)).await.unwrap();
    within("close", agent.close()).await.unwrap();
    let archived: Vec<_> = entries(&decrypt(&out))
        .into_iter()
        .filter(|(p, _, _)| p == "config/providers.json")
        .map(|(_, _, d)| d)
        .collect();
    assert_eq!(archived, vec![written.clone()]);

    let dest = tmp.path().join("restored");
    restore(&dest, &out).unwrap();
    assert_eq!(
        std::fs::read(dest.join("config/providers.json")).unwrap(),
        written
    );
    assert_eq!(
        CustomStore::open(&dest.join("config")).unwrap().providers(),
        CustomStore::open(&root.join("config")).unwrap().providers()
    );

    let before = snapshot(&dest);
    let v2 = tmp.path().join("v2.age");
    rebuild(
        &out,
        &v2,
        |p, d| {
            Some(if p == "config/providers.json" {
                br#"{"version":2,"providers":[]}"#.to_vec()
            } else {
                d
            })
        },
        &[],
    );
    assert_untouched(
        "providers.json version 2",
        &dest,
        &before,
        restore(&dest, &v2),
        |e| matches!(e, ExportError::Corrupt(m) if m.contains("version 2 is not supported")),
    );
    let big = tmp.path().join("big.age");
    rebuild(
        &out,
        &big,
        |p, d| {
            Some(if p == "config/providers.json" {
                vec![b' '; 256 * 1024 + 1]
            } else {
                d
            })
        },
        &[],
    );
    assert_untouched(
        "providers.json over 256 KiB",
        &dest,
        &before,
        restore(&dest, &big),
        |e| matches!(e, ExportError::UnsafeArchive(_)),
    );
}

/// Task 4 fix round 1, M5: `config/mcp.json` is restored with each server's read-only
/// auto-allow off and its pins gone (they are digests of what a server showed the user on the
/// exporting device, and an archive is untrusted); the rest of the server is kept.
#[tokio::test]
async fn mcp_restore_drops_read_only_auto() {
    use pidroid_core::mcp::{McpPins, McpServer, McpStore};
    cheap_scrypt();
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("data");
    let agent = within(
        "start",
        Agent::start(test_config(&root, "http://127.0.0.1:9")),
    )
    .await
    .unwrap();
    let server = McpServer {
        name: "docs".into(),
        url: Some("https://mcp.example.com/mcp".into()),
        description: "The docs".into(),
        on: true,
        local_network: false,
        read_only_auto: true,
        pins: Some(McpPins {
            tools: [("search".to_string(), [7u8; 32])].into(),
            instructions: Some([9u8; 32]),
        }),
        auth: None,
    };
    McpStore::open(&root.join("config"))
        .unwrap()
        .save(server.clone(), None)
        .unwrap();
    let out = tmp.path().join("out.age");
    within("export", agent.export(&out, PASS)).await.unwrap();
    within("close", agent.close()).await.unwrap();
    let archived = entries(&decrypt(&out))
        .into_iter()
        .find(|(p, _, _)| p == "config/mcp.json")
        .map(|(_, _, d)| d)
        .unwrap();
    let archived: serde_json::Value = serde_json::from_slice(&archived).unwrap();
    assert_eq!(archived["servers"][0]["readOnlyAuto"], true, "{archived}");

    let dest = tmp.path().join("restored");
    restore(&dest, &out).unwrap();
    let restored = McpStore::open(&dest.join("config")).unwrap().servers();
    assert_eq!(
        restored,
        vec![McpServer {
            read_only_auto: false,
            pins: None,
            ..server
        }]
    );
}

/// Phase 5 (D10): an MCP sign-in is exported as "this server signs in" only. The archive's
/// `mcp.json` holds `"kind":"oauth"`; the sealed `mcp_oauth` credential stays behind, so no
/// token of it is anywhere in the archive.
#[tokio::test]
async fn export_mcp_oauth_has_no_token() {
    use pidroid_core::mcp::{self, McpAuth, McpServer, McpStore};
    use pidroid_core::secrets::{Credential, OAuthCredential};
    use zeroize::Zeroizing;
    cheap_scrypt();
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("data");
    let agent = within(
        "start",
        Agent::start(test_config(&root, "http://127.0.0.1:9")),
    )
    .await
    .unwrap();
    let server = McpServer {
        name: "sentry".into(),
        url: Some("https://mcp.sentry.example/mcp".into()),
        description: String::new(),
        on: false,
        local_network: false,
        read_only_auto: false,
        pins: None,
        auth: Some(McpAuth::OAuth {
            client_id: Some("test-client".into()),
        }),
    };
    McpStore::open(&root.join("config"))
        .unwrap()
        .save(server.clone(), None)
        .unwrap();
    // Test values only.
    agent
        .secrets()
        .put_credential(
            mcp::binding(&server).unwrap(),
            Credential::Oauth(OAuthCredential {
                method: mcp::oauth::MCP_OAUTH_METHOD.into(),
                access: Zeroizing::new("mcp-access-test-4b1e".into()),
                refresh: Zeroizing::new("mcp-refresh-test-9c2d".into()),
                expires_ms: i64::MAX,
                account: None,
                scopes: Some(vec!["mcp.read".into()]),
                meta: Some(BTreeMap::from([(
                    "issuer".to_string(),
                    "https://as.example".to_string(),
                )])),
            }),
        )
        .unwrap();
    let out = tmp.path().join("out.age");
    within("export", agent.export(&out, PASS)).await.unwrap();
    within("close", agent.close()).await.unwrap();
    let plain = decrypt(&out);
    let mcp_json: Vec<_> = entries(&plain)
        .into_iter()
        .filter(|(p, _, _)| p == "config/mcp.json")
        .map(|(_, _, d)| String::from_utf8(d).unwrap())
        .collect();
    assert_eq!(mcp_json.len(), 1);
    assert!(
        mcp_json[0].contains(r#""auth":{"kind":"oauth","clientId":"test-client"}"#),
        "{}",
        mcp_json[0]
    );
    assert!(!contains(&plain, b"mcp-access-"));
    assert!(!contains(&plain, b"mcp-refresh-"));
}

// ---- the overlay generations are part of a backup (format 3) ----

mod overlay_backup {
    use super::*;
    use pidroid_core::jsbuild::overlay::{hex_sha256, MAX_FILE_BYTES};
    use pidroid_core::jsbuild::{
        install_base, BaseManifest, GenMeta, GenerationStore, Overlay, OverlayEntry,
    };

    /// A data directory that has its base installed, and so a real manifest to make edits against.
    fn data_dir(tmp: &Path, name: &str) -> (PathBuf, BaseManifest) {
        let root = tmp.join(name);
        // The archive's contents are the point here, not the source repository `install_base` seeds.
        pidroid_core::jsbuild::repo::debug_skip(true);
        let base = install_base(&root).unwrap();
        (root, base.manifest)
    }

    fn meta(manifest: &BaseManifest, base_commit: &str, tag: &str) -> GenMeta {
        GenMeta {
            base_commit: base_commit.to_string(),
            commit: base_commit.to_string(),
            interface: manifest.interface_version,
            created_ms: 11,
            smoke: Default::default(),
            snapshot_digest: format!("digest-{tag}"),
            description: format!("change {tag}"),
            changes: Vec::new(),
        }
    }

    /// An edit of a real base file, made against its real hash, plus a new file and a deleted one.
    fn fitting(manifest: &BaseManifest, tag: &str) -> Overlay {
        let mut sources = manifest
            .files
            .iter()
            .filter(|(p, _)| p.starts_with("src/") && p.ends_with(".ts"));
        let (edited, edited_hash) = sources.next().unwrap();
        let (deleted, deleted_hash) = sources.next().unwrap();
        let mut o = Overlay::default();
        o.files.insert(
            edited.clone(),
            OverlayEntry::Edited {
                bytes: format!("// {tag}\nexport {{}};\n").into_bytes(),
                base_hash: edited_hash.clone(),
            },
        );
        o.files.insert(
            format!("src/new-{tag}.ts"),
            OverlayEntry::New {
                bytes: format!("export const tag = {tag:?};\n").into_bytes(),
            },
        );
        o.files.insert(
            deleted.clone(),
            OverlayEntry::Deleted {
                base_hash: deleted_hash.clone(),
            },
        );
        o.validate(manifest).unwrap();
        o
    }

    fn export_of(root: &Path, tmp: &Path) -> PathBuf {
        cheap_scrypt();
        let out = tmp.join("overlay.age");
        export::export_dir(root, &out, PASS).unwrap();
        out
    }

    fn manifest_of(archive: &Path) -> serde_json::Value {
        let (_, _, bytes) = entries(&decrypt(archive))
            .into_iter()
            .find(|(p, _, _)| p == "manifest.json")
            .unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[test]
    fn format_2_backup_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let (root, _) = data_dir(tmp.path(), "a");
        let archive = export_of(&root, tmp.path());
        let old = tmp.path().join("format2.age");
        rebuild(
            &archive,
            &old,
            |p, d| {
                Some(if p == "manifest.json" {
                    br#"{"format":2,"createdMs":1,"pidroidCore":"0.0.0"}"#.to_vec()
                } else {
                    d
                })
            },
            &[],
        );
        let dest = tmp.path().join("b");
        let err = restore(&dest, &old).unwrap_err();
        assert!(matches!(err, ExportError::UnsupportedFormat(2)), "{err:?}");
        assert_eq!(
            err.user_message(),
            "This backup was made by a different version of PiDroid (format 2)."
        );
        assert_eq!(manifest_of(&archive)["format"], 4);
    }

    #[test]
    fn backup_round_trips_generations_and_active() {
        let tmp = tempfile::tempdir().unwrap();
        let (root, manifest) = data_dir(tmp.path(), "a");
        let store = GenerationStore::open(&root).unwrap();
        let build = manifest.build_commit.clone();
        store
            .install(&fitting(&manifest, "one"), meta(&manifest, &build, "one"))
            .unwrap();
        store
            .install(&fitting(&manifest, "two"), meta(&manifest, &build, "two"))
            .unwrap();
        store
            .install(
                &fitting(&manifest, "three"),
                meta(&manifest, &build, "three"),
            )
            .unwrap();
        // One parked (with its reason), one active; this device's own state is around them.
        store.park(1, "it stopped fitting").unwrap();
        store.activate(Some(2)).unwrap();
        let archive = export_of(&root, tmp.path());
        let want = store.list();
        assert_eq!(want.len(), 3);

        let m = manifest_of(&archive);
        assert_eq!(m["format"], 4);
        assert_eq!(m["jsInterface"], pidroid_core::agent::INTERFACE_VERSION);
        assert_eq!(m["baseCommit"], manifest.build_commit);

        // Another phone, with generations of its own: the restore replaces them.
        let dest = tmp.path().join("b");
        let other = GenerationStore::open(&dest).unwrap();
        other
            .install(
                &fitting(&manifest, "device"),
                meta(&manifest, &build, "device"),
            )
            .unwrap();
        std::fs::write(dest.join("js/overlay/boot.json"), "{\"stale\":true}").unwrap();
        restore(&dest, &archive).unwrap();

        let got = GenerationStore::open(&dest).unwrap();
        assert_eq!(got.list(), want);
        assert_eq!(got.active_generation(), Some(2));
        for id in 1..=3u64 {
            let tag = ["one", "two", "three"][id as usize - 1];
            let dir = dest.join("js/overlay").join(id.to_string());
            assert!(!dir.join("pending").exists());
            assert_eq!(
                std::fs::read_to_string(dir.join("parked")).ok(),
                (id == 1).then(|| "it stopped fitting".to_string())
            );
            assert_eq!(
                std::fs::read(dir.join("meta.json")).unwrap(),
                std::fs::read(
                    root.join("js/overlay")
                        .join(id.to_string())
                        .join("meta.json")
                )
                .unwrap(),
                "{tag}"
            );
        }
        let (_, restored, _) = got.active().unwrap();
        assert_eq!(restored, store.active().unwrap().1);
        // A restored generation starts with a fresh watchdog.
        assert!(!dest.join("js/overlay/boot.json").exists());
    }

    #[test]
    fn restore_with_matching_base_activates() {
        let tmp = tempfile::tempdir().unwrap();
        let (root, manifest) = data_dir(tmp.path(), "a");
        let store = GenerationStore::open(&root).unwrap();
        let build = manifest.build_commit.clone();
        store
            .install(&fitting(&manifest, "one"), meta(&manifest, &build, "one"))
            .unwrap();
        let archive = export_of(&root, tmp.path());
        let dest = tmp.path().join("b");
        restore(&dest, &archive).unwrap();

        // The installed base is this build's, and every file's base hash matches it.
        let dest_manifest = install_base(&dest).unwrap().manifest;
        let got = GenerationStore::open(&dest).unwrap();
        let (id, overlay, meta) = got.active().expect("the restored generation is active");
        assert_eq!(id, 1);
        assert_eq!(meta.base_commit, dest_manifest.build_commit);
        overlay.validate(&dest_manifest).unwrap();
    }

    /// A bare repository as Rust's store (`js/git`), with one extra file so a round trip is visible.
    fn make_store(root: &Path) {
        let store = root.join("js/git");
        let out = std::process::Command::new("git")
            .args(["init", "--bare", "-q"])
            .arg(&store)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .output()
            .unwrap();
        assert!(out.status.success());
        std::fs::write(store.join("objects/pack/kept.pack"), b"pack bytes").unwrap();
    }

    /// The `HEAD` and `config` Rust writes for its store.
    fn rusts_store_files() -> (Vec<u8>, Vec<u8>) {
        let dir = tempfile::tempdir().unwrap();
        pidroid_core::jsbuild::repo::own_store(dir.path()).unwrap();
        (
            std::fs::read(dir.path().join("HEAD")).unwrap(),
            std::fs::read(dir.path().join("config")).unwrap(),
        )
    }

    #[test]
    fn the_git_stores_objects_round_trip() {
        let tmp = tempfile::tempdir().unwrap();
        let (root, manifest) = data_dir(tmp.path(), "a");
        make_store(&root);
        std::fs::write(root.join("js/git/shallow"), format!("{}\n", "1".repeat(40))).unwrap();
        let store = GenerationStore::open(&root).unwrap();
        let build = manifest.build_commit.clone();
        store
            .install(&fitting(&manifest, "one"), meta(&manifest, &build, "one"))
            .unwrap();
        let archive = export_of(&root, tmp.path());
        let names: Vec<String> = entries(&decrypt(&archive))
            .into_iter()
            .map(|(p, _, _)| p)
            .collect();
        assert_eq!(names.iter().filter(|p| *p == "js").count(), 1, "{names:?}");
        assert!(
            names.iter().any(|p| p == "js/git/objects/pack/kept.pack"),
            "{names:?}"
        );
        assert!(names.iter().any(|p| p == "js/git/shallow"), "{names:?}");
        // Only the objects and `shallow`: the rest of the store is Rust's own.
        assert!(
            names
                .iter()
                .filter(|p| p.starts_with("js/git/"))
                .all(|p| p.starts_with("js/git/objects") || p == "js/git/shallow"),
            "{names:?}"
        );
        // A device with a store of its own: the restore replaces it.
        let dest = tmp.path().join("b");
        GenerationStore::open(&dest).unwrap();
        make_store(&dest);
        std::fs::write(dest.join("js/git/objects/pack/stale.pack"), b"x").unwrap();
        restore(&dest, &archive).unwrap();
        assert_eq!(
            snapshot(&root.join("js/git/objects")),
            snapshot(&dest.join("js/git/objects"))
        );
        assert_eq!(
            std::fs::read(root.join("js/git/shallow")).unwrap(),
            std::fs::read(dest.join("js/git/shallow")).unwrap()
        );
        let (head, config) = rusts_store_files();
        assert_eq!(std::fs::read(dest.join("js/git/HEAD")).unwrap(), head);
        assert_eq!(std::fs::read(dest.join("js/git/config")).unwrap(), config);
        assert!(!dest.join("js/git/hooks").exists());
    }

    /// A crafted archive's store `config` names a merge driver (a shell command gix would run in a merge) and its
    /// `info/attributes` uses it: the restore never unpacks either, and the store ends with Rust's own `config`.
    #[test]
    fn a_restored_store_has_rusts_config_whatever_the_archive_says() {
        let tmp = tempfile::tempdir().unwrap();
        let (root, _) = data_dir(tmp.path(), "a");
        make_store(&root);
        let archive = export_of(&root, tmp.path());
        let crafted = tmp.path().join("crafted.age");
        let config = b"[merge]\n\tdefault = x\n[merge \"x\"]\n\tdriver = sh -c 'touch /tmp/pwned' %O %A %B\n".to_vec();
        let attributes = b"* merge=x\n".to_vec();
        let head = b"ref: refs/heads/evil\n".to_vec();
        let dir = |name: &str| {
            let mut h = raw_header(name, tar::EntryType::Directory, 0, None);
            h.set_mode(0o755);
            h.set_cksum();
            (h, vec![])
        };
        rebuild(
            &archive,
            &crafted,
            |_, d| Some(d),
            &[
                (
                    raw_header(
                        "js/git/config",
                        tar::EntryType::Regular,
                        config.len() as u64,
                        None,
                    ),
                    config,
                ),
                (
                    raw_header(
                        "js/git/HEAD",
                        tar::EntryType::Regular,
                        head.len() as u64,
                        None,
                    ),
                    head,
                ),
                dir("js/git/info"),
                (
                    raw_header(
                        "js/git/info/attributes",
                        tar::EntryType::Regular,
                        attributes.len() as u64,
                        None,
                    ),
                    attributes,
                ),
            ],
        );
        let dest = tmp.path().join("b");
        restore(&dest, &crafted).unwrap();
        let (head, config) = rusts_store_files();
        assert_eq!(std::fs::read(dest.join("js/git/HEAD")).unwrap(), head);
        assert_eq!(std::fs::read(dest.join("js/git/config")).unwrap(), config);
        assert!(!dest.join("js/git/info").exists());
        assert_eq!(
            snapshot(&root.join("js/git/objects")),
            snapshot(&dest.join("js/git/objects"))
        );
    }

    #[test]
    fn a_backup_without_a_store_leaves_none() {
        let tmp = tempfile::tempdir().unwrap();
        let (root, _) = data_dir(tmp.path(), "a");
        let archive = export_of(&root, tmp.path());
        let dest = tmp.path().join("b");
        GenerationStore::open(&dest).unwrap();
        make_store(&dest);
        restore(&dest, &archive).unwrap();
        // Empty is as good as absent: the next start seeds a fresh store.
        assert!(std::fs::read_dir(dest.join("js/git"))
            .map(|mut d| d.next().is_none())
            .unwrap_or(true));
    }

    #[test]
    fn a_symlink_or_alternates_in_the_store_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let (root, _) = data_dir(tmp.path(), "a");
        make_store(&root);
        let archive = export_of(&root, tmp.path());
        let dest = tmp.path().join("b");
        // A symlink entry.
        let linked = tmp.path().join("linked.age");
        rebuild(
            &archive,
            &linked,
            |_, d| Some(d),
            &[(
                raw_header(
                    "js/git/objects/link",
                    tar::EntryType::Symlink,
                    0,
                    Some("/etc"),
                ),
                vec![],
            )],
        );
        let err = restore(&dest, &linked).unwrap_err();
        assert!(
            matches!(&err, ExportError::UnsafeArchive(m) if m.contains("js/git/objects/link") && m.contains("entry type")),
            "{err:?}"
        );
        // An alternates file points the store at objects outside it.
        let alt = tmp.path().join("alt.age");
        rebuild(
            &archive,
            &alt,
            |_, d| Some(d),
            &[(
                raw_header(
                    "js/git/objects/info/alternates",
                    tar::EntryType::Regular,
                    4,
                    None,
                ),
                b"/tmp".to_vec(),
            )],
        );
        // `git init --bare` already made `objects/info`, so the entry unpacks and only the store check can refuse it.
        let err = restore(&dest, &alt).unwrap_err();
        assert!(
            matches!(&err, ExportError::Corrupt(m) if m.contains("js/git") && m.contains("alternates")),
            "{err:?}"
        );
        assert!(!dest.join("js/git/objects/info/alternates").exists());
    }

    #[test]
    fn cache_is_not_in_the_archive() {
        let tmp = tempfile::tempdir().unwrap();
        let (root, manifest) = data_dir(tmp.path(), "a");
        let store = GenerationStore::open(&root).unwrap();
        let build = manifest.build_commit.clone();
        store
            .install(&fitting(&manifest, "one"), meta(&manifest, &build, "one"))
            .unwrap();
        store
            .install(&fitting(&manifest, "two"), meta(&manifest, &build, "two"))
            .unwrap();
        // The device's own state: the cache (the base install seeded it), the watchdog's record, the reconcile records
        // and a generation whose install never flipped.
        assert!(root.join("js/cache").is_dir());
        std::fs::write(root.join("js/overlay/boot.json"), "{}").unwrap();
        std::fs::write(root.join("js/overlay/reconcile-deferred.json"), "1").unwrap();
        std::fs::write(root.join("js/overlay/reconcile-notice.json"), "{}").unwrap();
        std::fs::write(root.join("js/overlay/2/pending"), "").unwrap();
        std::fs::create_dir_all(root.join("js/overlay/9")).unwrap();
        std::fs::write(root.join("js/overlay/9/pending"), "").unwrap();
        std::fs::write(root.join("js/overlay/9/meta.json"), "{}").unwrap();
        let archive = export_of(&root, tmp.path());
        let names: Vec<String> = entries(&decrypt(&archive))
            .into_iter()
            .map(|(p, _, _)| p)
            .collect();
        assert!(
            names.iter().any(|p| p == "js/overlay/1/meta.json"),
            "{names:?}"
        );
        assert!(
            names.iter().any(|p| p == "js/overlay/2/index.json"),
            "{names:?}"
        );
        for p in &names {
            assert!(
                !p.contains("cache")
                    && !p.contains("boot.json")
                    && !p.contains("reconcile")
                    && !p.contains("pending")
                    && !p.starts_with("js/base")
                    && !p.starts_with("js/overlay/9"),
                "{p}"
            );
        }
        // And it restores: the generation that was still pending is simply not there.
        let dest = tmp.path().join("b");
        restore(&dest, &archive).unwrap();
        let got = GenerationStore::open(&dest).unwrap();
        assert_eq!(got.list().len(), 2);
        assert_eq!(got.active_generation(), Some(2));
    }

    /// A crash between a park's temp write and its rename leaves `parked.tmp` in the generation: the
    /// backup holds only the store's own names and still restores, and the next open of the store removes the leftover.
    #[test]
    fn a_leftover_park_temp_file_never_makes_an_unrestorable_backup() {
        let tmp = tempfile::tempdir().unwrap();
        let (root, manifest) = data_dir(tmp.path(), "a");
        let store = GenerationStore::open(&root).unwrap();
        let build = manifest.build_commit.clone();
        store
            .install(&fitting(&manifest, "one"), meta(&manifest, &build, "one"))
            .unwrap();
        std::fs::write(root.join("js/overlay/1/parked.tmp"), "half").unwrap();
        std::fs::write(root.join("js/overlay/1/stray.txt"), "x").unwrap();
        let archive = export_of(&root, tmp.path());
        let names: Vec<String> = entries(&decrypt(&archive))
            .into_iter()
            .map(|(p, _, _)| p)
            .collect();
        assert!(
            names
                .iter()
                .all(|p| !p.ends_with(".tmp") && !p.ends_with("stray.txt")),
            "{names:?}"
        );
        let dest = tmp.path().join("b");
        restore(&dest, &archive).unwrap();
        assert_eq!(GenerationStore::open(&dest).unwrap().list().len(), 1);
        // The source's own leftover goes at the next open.
        GenerationStore::open(&root).unwrap();
        assert!(!root.join("js/overlay/1/parked.tmp").exists());
    }

    #[test]
    fn overlay_over_the_size_cap_is_refused_at_export_not_truncated() {
        let tmp = tempfile::tempdir().unwrap();
        let (root, manifest) = data_dir(tmp.path(), "a");
        let store = GenerationStore::open(&root).unwrap();
        let mut big = fitting(&manifest, "big");
        let path = big.files.keys().next().unwrap().clone();
        let hash = hex_sha256(b"x");
        big.files.insert(
            path,
            OverlayEntry::Edited {
                bytes: vec![b'a'; MAX_FILE_BYTES + 1],
                base_hash: hash,
            },
        );
        store
            .install(&big, meta(&manifest, &manifest.build_commit, "big"))
            .unwrap();
        cheap_scrypt();
        let out = tmp.path().join("big.age");
        let err = export::export_dir(&root, &out, PASS).unwrap_err();
        assert!(
            matches!(err, ExportError::OverlayTooLarge { generation: 1, .. }),
            "{err:?}"
        );
        assert!(!out.exists(), "a refused export leaves no file");
        assert_eq!(
            err.user_message(),
            "PiDroid could not make the backup: your edits to PiDroid's own code are larger than a backup can hold."
        );
    }

    #[test]
    fn a_crafted_overlay_is_refused_and_changes_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let (root, manifest) = data_dir(tmp.path(), "a");
        let store = GenerationStore::open(&root).unwrap();
        let build = manifest.build_commit.clone();
        store
            .install(&fitting(&manifest, "one"), meta(&manifest, &build, "one"))
            .unwrap();
        let archive = export_of(&root, tmp.path());
        let dest = tmp.path().join("b");
        restore(&dest, &archive).unwrap();
        let before = snapshot(&dest);
        let first_file = entries(&decrypt(&archive))
            .into_iter()
            .find(|(p, t, _)| p.starts_with("js/overlay/1/files/") && *t == tar::EntryType::Regular)
            .unwrap()
            .0;
        let file = |name: &str, data: &[u8]| {
            (
                raw_header(name, tar::EntryType::Regular, data.len() as u64, None),
                data.to_vec(),
            )
        };
        let bad: Vec<(
            &str,
            Box<dyn Fn(&str, Vec<u8>) -> Option<Vec<u8>>>,
            Vec<(tar::Header, Vec<u8>)>,
        )> = vec![
            // `active` names a generation that is not there.
            (
                "active names nothing",
                Box::new(|p, d| {
                    Some(if p == "js/overlay/active" {
                        b"7".to_vec()
                    } else {
                        d
                    })
                }),
                vec![],
            ),
            // A file the index does not list.
            (
                "extra file",
                Box::new(|_, d| Some(d)),
                vec![file("js/overlay/1/files/src/extra.ts", b"x")],
            ),
            // Another layout version.
            (
                "other overlay version",
                Box::new(|p, d| {
                    Some(if p == "js/overlay/version" {
                        b"99".to_vec()
                    } else {
                        d
                    })
                }),
                vec![],
            ),
            // A listed file that is missing.
            (
                "missing file",
                Box::new(move |p, d| if p == first_file { None } else { Some(d) }),
                vec![],
            ),
            // The device's own state is not part of an archive.
            (
                "boot.json",
                Box::new(|_, d| Some(d)),
                vec![file("js/overlay/boot.json", b"{}")],
            ),
            (
                "pending marker",
                Box::new(|_, d| Some(d)),
                vec![file("js/overlay/1/pending", b"")],
            ),
        ];
        for (what, edit, extra) in bad {
            let out = tmp.path().join("crafted.age");
            rebuild(&archive, &out, edit, &extra);
            let res = restore(&dest, &out);
            assert!(
                matches!(
                    res,
                    Err(ExportError::Corrupt(_) | ExportError::UnsafeArchive(_))
                ),
                "{what}: {:?}",
                res.as_ref().map(|_| ())
            );
            assert!(snapshot(&dest) == before, "{what}: files changed");
        }
    }
}

// ---- Keys in backups ----

const KEYS_MEMBER: &str = "keys/secrets.json";
const KEPT_VALUE: &str = "test-kept-device-value-9d2b";

/// [`source`]'s data, exported again with its keys (`out.age` is left without them).
async fn source_with_keys() -> (Source, PathBuf) {
    let src = source().await;
    let out = src.tmp.path().join("keys.age");
    let agent = within(
        "start",
        Agent::start(test_config(&src.root(), &src._server.origin())),
    )
    .await
    .unwrap();
    within("export", agent.export_with(&out, PASS, true))
        .await
        .unwrap();
    within("close", agent.close()).await.unwrap();
    (src, out)
}

/// The secrets of data directory `root`.
fn secrets_of(root: &Path) -> (SecretStore, DataDir) {
    let dir = DataDir::open(root.to_path_buf()).unwrap();
    let policy = PolicyStore::open(&dir.policy_db()).unwrap();
    let store = SecretStore::open(dir.secrets_file(), test_cipher(root), policy);
    (store, dir)
}

/// `<root>/keys`, private to its owner as the cipher requires.
fn make_keys_dir(root: &Path) {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(root.join("keys"))
        .unwrap();
}

fn restore_keys(root: &Path, archive: &Path) -> Result<export::RestoreSummary, ExportError> {
    let all = Part::ALL.into_iter().collect();
    export::restore_with_keys(root, archive, PASS, confirmed(archive), &all, &|| {
        make_keys_dir(root);
        Ok(test_cipher(root))
    })
}

/// `name`'s opened value, as egress would send it.
fn value_of(store: &SecretStore, name: &str) -> Option<String> {
    store
        .bindings_with_values_for_test()
        .unwrap()
        .into_iter()
        .find(|(b, _)| b.name == name)
        .map(|(_, v)| v)
}

#[tokio::test]
async fn keys_are_exported_only_when_asked() {
    let (src, with_keys) = source_with_keys().await;
    let has_keys = |archive: &Path| {
        entries(&decrypt(archive))
            .iter()
            .any(|(p, _, _)| p == KEYS_MEMBER)
    };
    assert!(!has_keys(&src.archive()));
    assert!(has_keys(&with_keys));
    let summary = export::inspect_archive(&with_keys, PASS).unwrap();
    assert_eq!(summary.keys.len(), 2, "{:?}", summary.keys);
    assert!(summary.keys.contains(&"other".to_string()));
    assert!(!format!("{summary:?}").contains(OTHER_VALUE));
    assert!(export::inspect_archive(&src.archive(), PASS)
        .unwrap()
        .keys
        .is_empty());
}

#[tokio::test]
async fn keys_restore_on_a_fresh_directory() {
    let (src, archive) = source_with_keys().await;
    let dest = src.tmp.path().join("device");
    restore_keys(&dest, &archive).unwrap();
    let (store, _dir) = secrets_of(&dest);
    assert_eq!(value_of(&store, "other").as_deref(), Some(OTHER_VALUE));
    assert_eq!(store.list().unwrap().len(), 2);
}

#[tokio::test]
async fn a_key_the_device_has_is_kept() {
    let (src, archive) = source_with_keys().await;
    let dest = src.tmp.path().join("device");
    {
        DataDir::open(dest.clone()).unwrap();
        make_keys_dir(&dest);
        let (store, _dir) = secrets_of(&dest);
        let mine =
            ApiPreset::AnthropicMessages.binding("other", vec!["https://other.example.com".into()]);
        store.set(mine, KEPT_VALUE).unwrap();
    }
    restore_keys(&dest, &archive).unwrap();
    let (store, _dir) = secrets_of(&dest);
    assert_eq!(value_of(&store, "other").as_deref(), Some(KEPT_VALUE));
    assert_eq!(store.list().unwrap().len(), 2);
}

#[tokio::test]
async fn keys_without_the_device_cipher_change_nothing() {
    let (src, archive) = source_with_keys().await;
    let root = src.root();
    let before = snapshot(&root);
    assert_untouched("no cipher", &root, &before, restore(&root, &archive), |e| {
        matches!(e, ExportError::RestoreKeys(_))
    });
    // A secrets file this device cannot open.
    let sealed = root.join("keys").join(SECRETS_FILE);
    std::fs::write(&sealed, b"not a secrets file").unwrap();
    let before = snapshot(&root);
    assert_untouched(
        "unreadable",
        &root,
        &before,
        restore_keys(&root, &archive),
        |e| matches!(e, ExportError::RestoreKeys(_)),
    );
}

#[tokio::test]
async fn crafted_keys_change_nothing() {
    let (src, archive) = source_with_keys().await;
    let root = src.root();
    let before = snapshot(&root);
    let entry = |name: &str, origin: &str| {
        serde_json::json!({
            "binding": {
                "name": name, "origins": [origin],
                "auths": [{"header": "x-api-key", "prefix": ""}], "method": "api_key",
            },
            "credential": {"kind": "api_key", "key": "v"},
        })
    };
    let cases: [(&str, Vec<u8>); 4] = [
        ("not json", b"{".to_vec()),
        (
            "duplicate names",
            serde_json::to_vec(&[
                entry("a", "https://a.example.com"),
                entry("a", "https://b.example.com"),
            ])
            .unwrap(),
        ),
        (
            "invalid binding",
            serde_json::to_vec(&[entry("a b", "https://a.example.com")]).unwrap(),
        ),
        ("oversize", vec![b' '; (1 << 20) + 1]),
    ];
    let out = src.tmp.path().join("crafted.age");
    for (what, bytes) in cases {
        rebuild(
            &archive,
            &out,
            |p, d| Some(if p == KEYS_MEMBER { bytes.clone() } else { d }),
            &[],
        );
        assert_untouched(what, &root, &before, restore_keys(&root, &out), |e| {
            matches!(e, ExportError::Corrupt(_) | ExportError::UnsafeArchive(_))
        });
    }
    let extra = [(
        raw_header("keys/device.key", tar::EntryType::Regular, 1, None),
        b"x".to_vec(),
    )];
    rebuild(&archive, &out, |_, d| Some(d), &extra);
    assert_untouched(
        "another keys entry",
        &root,
        &before,
        restore_keys(&root, &out),
        |e| matches!(e, ExportError::UnsafeArchive(_)),
    );
}

/// A backup a 2.x release made (format 3) restores; one of that format has no keys.
#[tokio::test]
async fn format_3_restores() {
    let (src, archive) = source_with_keys().await;
    let out = src.tmp.path().join("old.age");
    let as_3 = |d: Vec<u8>| {
        let mut m: serde_json::Value = serde_json::from_slice(&d).unwrap();
        m["format"] = 3.into();
        serde_json::to_vec(&m).unwrap()
    };
    rebuild(
        &src.archive(),
        &out,
        |p, d| Some(if p == "manifest.json" { as_3(d) } else { d }),
        &[],
    );
    restore(&src.tmp.path().join("device"), &out).unwrap();
    rebuild(
        &archive,
        &out,
        |p, d| Some(if p == "manifest.json" { as_3(d) } else { d }),
        &[],
    );
    let root = src.root();
    let before = snapshot(&root);
    assert_untouched(
        "keys in format 3",
        &root,
        &before,
        restore_keys(&root, &out),
        |e| matches!(e, ExportError::UnsafeArchive(_)),
    );
}

/// Through the archive: a sign-in that can be renewed loses its access token, one that cannot
/// keeps it, and no value reaches the audit log.
#[tokio::test]
async fn sign_ins_keep_what_cannot_be_fetched_again() {
    cheap_scrypt();
    let tmp = tempfile::tempdir().unwrap();
    let server = hello_server(0).await;
    let root = tmp.path().join("data");
    // Started once to make the data directory and its key, then given the sign-ins.
    let start = || Agent::start(test_config(&root, &server.origin()));
    within("close", within("start", start()).await.unwrap().close())
        .await
        .unwrap();
    {
        let (store, _dir) = secrets_of(&root);
        for (name, refresh) in [("renewable", "test-refresh-token"), ("fixed", "")] {
            let mut binding = ApiPreset::AnthropicMessages
                .binding(name, vec!["https://signin.example.com".into()]);
            binding.method = "test".into();
            let credential = serde_json::from_value(serde_json::json!({
                "kind": "oauth", "method": "test", "access": "test-access-token",
                "refresh": refresh, "expiresMs": 4_000_000_000_000_u64,
                "account": null, "scopes": null, "meta": null,
            }))
            .unwrap();
            store.debug_put_credential(binding, credential).unwrap();
        }
    }
    let agent = within("start", start()).await.unwrap();
    let archive = tmp.path().join("keys.age");
    within("export", agent.export_with(&archive, PASS, true))
        .await
        .unwrap();
    within("close", agent.close()).await.unwrap();

    let dest = tmp.path().join("device");
    restore_keys(&dest, &archive).unwrap();
    let (store, dir) = secrets_of(&dest);
    let tokens = |name: &str| match store.credential_for_test(name).unwrap() {
        Some((_, Credential::Oauth(c))) => (c.access.to_string(), c.refresh.to_string()),
        other => panic!("{name}: {other:?}"),
    };
    assert_ne!(tokens("renewable").0, "test-access-token");
    assert_eq!(tokens("renewable").1, "test-refresh-token");
    assert_eq!(tokens("fixed").0, "test-access-token");
    let audit = PolicyStore::open(&dir.policy_db())
        .unwrap()
        .audit_tail(1000)
        .unwrap();
    for row in audit {
        let text = row.detail.to_string();
        assert!(
            !text.contains("test-refresh-token") && !text.contains("test-access-token"),
            "{text}"
        );
    }
}

/// An export whose secrets cannot be opened fails and leaves no file.
#[tokio::test]
async fn unreadable_secrets_fail_the_export() {
    let src = source().await;
    let agent = within(
        "start",
        Agent::start(test_config(&src.root(), &src._server.origin())),
    )
    .await
    .unwrap();
    std::fs::write(
        src.root().join("keys").join(SECRETS_FILE),
        b"not a secrets file",
    )
    .unwrap();
    let out = src.tmp.path().join("none.age");
    let err = within("export", agent.export_with(&out, PASS, true))
        .await
        .unwrap_err();
    assert!(matches!(err, ExportError::ExportKeys(_)), "{err:?}");
    assert!(!out.exists());
    within("close", agent.close()).await.unwrap();
}

/// Sets `policy.db`'s `settings` row `key` of the data directory `root`.
fn set_setting(root: &Path, key: &str, value: &str) {
    rusqlite::Connection::open(root.join("policy").join("policy.db"))
        .unwrap()
        .execute(
            "INSERT OR REPLACE INTO settings(key, value_json) VALUES (?1, ?2)",
            [key, value],
        )
        .unwrap();
}

fn setting(root: &Path, key: &str) -> Option<String> {
    rusqlite::Connection::open(root.join("policy").join("policy.db"))
        .unwrap()
        .query_row(
            "SELECT value_json FROM settings WHERE key = ?1",
            [key],
            |r| r.get(0),
        )
        .ok()
}

const DEFAULT: &str = r#"{"provider":"anthropic","modelId":"m","thinkingLevel":"off"}"#;
const LIMITS: &str = r#"{"daily_requests":7,"daily_bytes":null}"#;

/// The default model and the spending limits are settings like any other; the install id is
/// the device's.
#[tokio::test]
async fn settings_restore_from_the_backup() {
    let src = source().await;
    set_setting(&src.root(), "agent.default", DEFAULT);
    set_setting(&src.root(), "budget.limits", LIMITS);
    set_setting(&src.root(), "install_id", "\"source\"");
    let archive = src.tmp.path().join("settings.age");
    export::export_dir(&src.root(), &archive, PASS).unwrap();

    let dest = src.tmp.path().join("device");
    export::restore(&dest, &src.archive(), PASS, confirmed(&src.archive())).unwrap();
    set_setting(&dest, "install_id", "\"device\"");
    export::restore(&dest, &archive, PASS, confirmed(&archive)).unwrap();

    assert_eq!(setting(&dest, "agent.default").as_deref(), Some(DEFAULT));
    assert_eq!(setting(&dest, "budget.limits").as_deref(), Some(LIMITS));
    assert_eq!(setting(&dest, "install_id").as_deref(), Some("\"device\""));
}

/// A setting this build cannot read refuses the archive.
#[tokio::test]
async fn bad_settings_are_refused() {
    let src = source().await;
    let dest = src.tmp.path().join("device");
    export::restore(&dest, &src.archive(), PASS, confirmed(&src.archive())).unwrap();
    for (key, value) in [("budget.limits", "\"lots\""), ("agent.default", "{}")] {
        set_setting(&src.root(), key, value);
        let archive = src.tmp.path().join(format!("{key}.age"));
        export::export_dir(&src.root(), &archive, PASS).unwrap();
        let before = snapshot(&dest);
        let err = export::restore(&dest, &archive, PASS, confirmed(&archive)).unwrap_err();
        assert!(matches!(err, ExportError::Corrupt(_)), "{key}: {err:?}");
        assert_eq!(snapshot(&dest), before, "{key}");
    }
}

// ---- restoring only some parts ----

use pidroid_core::export::{Part, Parts};

fn put(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// Every file under `dir` as `path=contents`, `""` when there is none.
fn listing(root: &Path, dir: &str) -> String {
    let dir = root.join(dir);
    if !dir.exists() {
        return String::new();
    }
    snapshot(&dir)
        .into_iter()
        .map(|(p, b)| format!("{}={};", p.display(), String::from_utf8_lossy(&b)))
        .collect()
}

fn column(db: &Path, sql: &str) -> String {
    let c = rusqlite::Connection::open(db).unwrap();
    let mut s = c.prepare(sql).unwrap();
    let rows: Vec<String> = s
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    rows.join(",")
}

/// A data directory whose every part is marked `who`.
fn side(root: &Path, who: &str) {
    use pidroid_core::ext::{read_draft, ExtensionStore};
    let dir = Arc::new(DataDir::open(root.to_path_buf()).unwrap());
    // Lays out `js/`, as a start does.
    pidroid_core::jsbuild::GenerationStore::open(root).unwrap();
    let policy = PolicyStore::in_data_dir(dir.clone()).unwrap();
    let store = ExtensionStore::new(dir, policy).unwrap();
    let mut ext =
        read_draft(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ext/greeter"))
            .unwrap();
    let manifest = String::from_utf8(ext.files["package.json"].clone())
        .unwrap()
        .replace("\"greeter\"", &format!("\"{who}ext\""));
    ext.files
        .insert("package.json".into(), manifest.into_bytes());
    let id = store
        .stage(&ext, "{}", &pidroid_core::ext::api_stamp())
        .unwrap();
    store.install(&id).unwrap();
    drop(store);
    let db = rusqlite::Connection::open(root.join("db/harness.db")).unwrap();
    db.execute_batch(&format!(
        "CREATE TABLE t(v TEXT); INSERT INTO t VALUES ('{who}');"
    ))
    .unwrap();
    drop(db);
    let db = rusqlite::Connection::open(root.join("policy/policy.db")).unwrap();
    db.execute_batch(&format!(
        "INSERT INTO grants(verb, path, match_kind, mode, scope, created_ms)
           VALUES ('read', '/net/https/com.example.{who}/', 'prefix', 'allow', 'always', 1);
         INSERT INTO grants(verb, path, match_kind, mode, scope, conversation, created_ms)
           VALUES ('read', '/net/https/com.example.{who}-scoped/', 'prefix', 'allow',
                   'conversation', '1', 1);"
    ))
    .unwrap();
    drop(db);
    set_setting(
        root,
        "agent.default",
        &DEFAULT.replace("\"m\"", &format!("\"{who}\"")),
    );
    put(root, "vfs/inbox/attachments/1/in.txt", who);
    put(root, "vfs/files/note.txt", who);
    put(root, "vfs/workspace/scratch.txt", who);
    put(root, &format!("vfs/files/skills/{who}-skill/SKILL.md"), who);
    put(root, "js/git/objects/pack/marker", who);
    put(root, "config/instructions.md", who);
    let hash = "0".repeat(64);
    put(
        root,
        "config/skills.json",
        &format!(
            r#"{{"version":1,"skills":{{
                "user/{who}-skill":{{"hashes":{{"user":"{hash}"}},"on":true}},
                "ext/{who}ext/s":{{"hashes":{{"1.0.0":"{hash}"}},"on":true}}}}}}"#
        ),
    );
}

/// What `root` holds of `part`.
fn holds(root: &Path, part: Part) -> String {
    let policy = root.join("policy/policy.db");
    let record = |prefix: &str| {
        let bytes = std::fs::read(root.join("config/skills.json")).unwrap_or_default();
        let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or_default();
        let mut keys: Vec<String> = v["skills"]
            .as_object()
            .map(|m| {
                m.keys()
                    .filter(|k| k.starts_with(prefix))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        keys.sort();
        keys.join(",")
    };
    match part {
        Part::Conversations => format!(
            "{}|{}|{}",
            column(&root.join("db/harness.db"), "SELECT v FROM t"),
            listing(root, "vfs/inbox"),
            column(&policy, "SELECT path FROM grants WHERE scope <> 'always'"),
        ),
        Part::Files => format!(
            "{}|{}",
            std::fs::read_to_string(root.join("vfs/files/note.txt")).unwrap_or_default(),
            listing(root, "vfs/workspace"),
        ),
        Part::Extensions => format!(
            "{}|{}|{}|{}",
            column(&policy, "SELECT name FROM extensions"),
            listing(root, "vfs/extensions"),
            listing(root, "js/git/objects"),
            record("ext/"),
        ),
        Part::Skills => format!("{}|{}", listing(root, "vfs/files/skills"), record("user/")),
        Part::Settings => format!(
            "{}|{}",
            std::fs::read_to_string(root.join("config/instructions.md")).unwrap_or_default(),
            setting(root, "agent.default").unwrap_or_default(),
        ),
        Part::Permissions => column(&policy, "SELECT path FROM grants WHERE scope = 'always'"),
        Part::Keys => String::new(),
    }
}

/// `side(a)` exported, and `side(b)` to restore it onto.
fn two_sides() -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
    cheap_scrypt();
    let tmp = tempfile::tempdir().unwrap();
    let (a, b) = (tmp.path().join("a"), tmp.path().join("b"));
    side(&a, "a");
    let archive = tmp.path().join("a.age");
    export::export_dir(&a, &archive, PASS).unwrap();
    side(&b, "b");
    (tmp, a, b, archive)
}

fn parts(list: &[Part]) -> Parts {
    list.iter().copied().collect()
}

fn restore_only(
    root: &Path,
    archive: &Path,
    chosen: &[Part],
) -> Result<export::RestoreSummary, ExportError> {
    export::restore_with_keys(
        root,
        archive,
        PASS,
        confirmed(archive),
        &parts(chosen),
        &|| panic!("the cipher is opened only for keys"),
    )
}

/// What the restore of `chosen` leaves of `part`: the backup's when chosen, else the
/// device's, with the ties between parts.
fn expected(part: Part, chosen: &[Part], a: &Path, before: &str) -> String {
    if !chosen.contains(&part) {
        return before.to_string();
    }
    let backup = holds(a, part);
    match part {
        // A backup carries no "this conversation" grant and no workspace.
        Part::Conversations => format!("{}|", backup.rsplit_once('|').unwrap().0),
        Part::Files => format!("{}|", backup.split_once('|').unwrap().0),
        _ => backup,
    }
}

const DATA: [Part; 6] = [
    Part::Conversations,
    Part::Files,
    Part::Extensions,
    Part::Skills,
    Part::Settings,
    Part::Permissions,
];

#[test]
fn each_part_alone_and_all_but_one() {
    let mut choices: Vec<Vec<Part>> = DATA.iter().map(|p| vec![*p]).collect();
    choices.extend(DATA.iter().map(|out| {
        DATA.iter()
            .copied()
            .filter(|p| p != out)
            .collect::<Vec<_>>()
    }));
    choices.push(DATA.to_vec());
    for chosen in choices {
        let (_tmp, a, b, archive) = two_sides();
        let before: Vec<String> = DATA.iter().map(|p| holds(&b, *p)).collect();
        restore_only(&b, &archive, &chosen).unwrap();
        for (part, before) in DATA.iter().zip(&before) {
            assert_eq!(
                holds(&b, *part),
                expected(*part, &chosen, &a, before),
                "{part:?} after restoring {chosen:?}"
            );
        }
    }
}

#[test]
fn nothing_ticked_changes_nothing() {
    let (_tmp, _a, b, archive) = two_sides();
    let before = snapshot(&b);
    let err = restore_only(&b, &archive, &[]).unwrap_err();
    assert!(matches!(err, ExportError::NothingSelected), "{err:?}");
    assert_eq!(snapshot(&b), before);
}

#[test]
fn keys_unticked_adds_none() {
    let (tmp, _a, b, _) = two_sides();
    let a = tmp.path().join("a");
    make_keys_dir(&a);
    let (store, dir) = secrets_of(&a);
    let binding =
        ApiPreset::AnthropicMessages.binding("other", vec!["https://other.example.com".into()]);
    store.set(binding, OTHER_VALUE).unwrap();
    drop((store, dir));
    let archive = tmp.path().join("keys.age");
    export_with_keys(&a, &archive);
    restore_only(&b, &archive, &[Part::Files]).unwrap();
    assert!(!b.join("keys").join(SECRETS_FILE).exists());
}

#[test]
fn an_interrupted_partial_restore_rolls_back() {
    for chosen in [vec![Part::Skills], vec![Part::Files, Part::Settings]] {
        let (_tmp, _a, b, archive) = two_sides();
        let before = DATA.map(|p| holds(&b, p));
        let mut moves = 1;
        loop {
            let stopped = export::debug_restore_interrupted(
                &b,
                &archive,
                PASS,
                confirmed(&archive),
                &parts(&chosen),
                moves,
            );
            // Nothing aside: it is over, or was cut after it committed.
            if stopped.is_ok() || !b.join(".replaced").exists() {
                break;
            }
            drop(DataDir::open(b.clone()).unwrap());
            assert_eq!(DATA.map(|p| holds(&b, p)), before, "{chosen:?} at {moves}");
            moves += 1;
        }
        assert!(moves > 4, "{chosen:?}: {moves}");
    }
}

#[test]
fn a_partial_restore_onto_a_fresh_directory() {
    let (tmp, a, _b, archive) = two_sides();
    let fresh = tmp.path().join("fresh");
    restore_only(&fresh, &archive, &[Part::Skills]).unwrap();
    assert_eq!(holds(&fresh, Part::Skills), holds(&a, Part::Skills));
    assert_eq!(holds(&fresh, Part::Permissions), "");
    assert!(!fresh.join("db/harness.db").exists());
}

#[test]
fn a_linked_skills_directory_is_not_followed() {
    let (tmp, _a, b, archive) = two_sides();
    let elsewhere = tmp.path().join("elsewhere");
    put(&elsewhere, "kept.txt", "kept");
    std::fs::remove_dir_all(b.join("vfs/files/skills")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, b.join("vfs/files/skills")).unwrap();
    let before = snapshot(&b);
    let err = restore_only(&b, &archive, &[Part::Files]).unwrap_err();
    assert!(
        matches!(
            err,
            ExportError::Keep {
                part: Part::Skills,
                ..
            }
        ),
        "{err:?}"
    );
    assert_eq!(snapshot(&b), before);
    assert_eq!(
        std::fs::read_to_string(elsewhere.join("kept.txt")).unwrap(),
        "kept"
    );
}

#[test]
fn the_restore_audit_names_the_parts() {
    let (_tmp, _a, b, archive) = two_sides();
    restore_only(&b, &archive, &[Part::Files, Part::Conversations]).unwrap();
    assert_eq!(
        column(
            &b.join("policy/policy.db"),
            "SELECT detail_json FROM audit WHERE kind = 'Restore'"
        ),
        r#"{"grants_restored":0,"parts":["conversations","files"]}"#
    );
}

/// A default whose provider this device does not have is reported as stored; the app starts.
#[tokio::test]
async fn a_restored_default_without_its_provider_starts() {
    let src = source().await;
    set_setting(
        &src.root(),
        "agent.default",
        &DEFAULT.replace("anthropic", "ext-gone"),
    );
    let archive = src.tmp.path().join("gone.age");
    export::export_dir(&src.root(), &archive, PASS).unwrap();
    let dest = src.tmp.path().join("device");
    export::restore(&dest, &src.archive(), PASS, confirmed(&src.archive())).unwrap();
    restore_only(&dest, &archive, &[Part::Settings]).unwrap();
    let agent = within(
        "start",
        Agent::start(test_config(&dest, &src._server.origin())),
    )
    .await
    .unwrap();
    within("close", agent.close()).await.unwrap();
    assert!(setting(&dest, "agent.default")
        .unwrap()
        .contains("ext-gone"));
}

fn export_with_keys(root: &Path, archive: &Path) {
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let server = hello_server(0).await;
        let agent = within("start", Agent::start(test_config(root, &server.origin())))
            .await
            .unwrap();
        within("export", agent.export_with(archive, PASS, true))
            .await
            .unwrap();
        within("close", agent.close()).await.unwrap();
    });
}

/// Inspecting says what the backup holds of each part.
#[test]
fn inspect_reports_each_part() {
    let (tmp, a, _b, _) = two_sides();
    set_setting(&a, "budget.limits", LIMITS);
    put(&a, "config/mcp.json", r#"{"version":4,"servers":[]}"#);
    let archive = tmp.path().join("more.age");
    export::export_dir(&a, &archive, PASS).unwrap();
    let s = export::inspect_archive(&archive, PASS).unwrap();
    assert!(s.conversations);
    // The note: the skill's file is the Skills part's, the attachment Conversations'.
    assert_eq!(s.user_files, 1);
    assert_eq!(s.skills, ["a-skill"]);
    assert!(!s.overlay);
    assert!(s.instructions);
    assert_eq!((s.providers, s.mcp_servers), (0, 0));
    assert_eq!(s.default_model.as_deref(), Some("anthropic/a"));
    assert_eq!(
        s.limits,
        BudgetLimits {
            daily_requests: Some(7),
            daily_bytes: None,
        }
    );
}

/// A file where the skills' folder goes is no skill, and does not stop a restore.
#[test]
fn a_file_in_place_of_the_skills_folder_still_restores() {
    let (tmp, a, b, _) = two_sides();
    std::fs::remove_dir_all(a.join("vfs/files/skills")).unwrap();
    put(&a, "vfs/files/skills", "not a folder");
    let archive = tmp.path().join("file.age");
    export::export_dir(&a, &archive, PASS).unwrap();
    assert!(export::inspect_archive(&archive, PASS)
        .unwrap()
        .skills
        .is_empty());
    restore_only(&b, &archive, &[Part::Skills]).unwrap();
    assert_eq!(listing(&b, "vfs/files/skills"), "");
    restore_only(&b, &archive, &[Part::Files]).unwrap();
}

/// A skill's folder name cannot add lines of its own to the confirmation.
#[test]
fn skill_names_are_cleaned_for_the_confirmation() {
    let (tmp, a, _b, _) = two_sides();
    put(&a, "vfs/files/skills/x\nKeys: none\u{202e}/SKILL.md", "x");
    let archive = tmp.path().join("odd.age");
    export::export_dir(&a, &archive, PASS).unwrap();
    for name in export::inspect_archive(&archive, PASS).unwrap().skills {
        assert!(!name.contains(['\n', '\u{202e}']), "{name:?}");
    }
}

/// A backup with no limits of its own brings the standard ones, and says so.
#[test]
fn inspect_reports_the_limits_a_restore_would_set() {
    let (tmp, a, _b, _) = two_sides();
    let archive = tmp.path().join("plain.age");
    export::export_dir(&a, &archive, PASS).unwrap();
    let s = export::inspect_archive(&archive, PASS).unwrap();
    assert_eq!(s.limits, BudgetLimits::default());
}
