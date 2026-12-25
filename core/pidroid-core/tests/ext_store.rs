//! Plan 2a Task 6: the extension store in `policy.db` (versions, pins, proposals, staging); plan
//! 2b Task 6: the API stamp each version's tests passed under.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use pidroid_core::datadir::DataDir;
use pidroid_core::ext::{read_draft, ExtError, ExtensionStore, Snapshot, MAX_PENDING};
use pidroid_core::policy::PolicyStore;
use serde_json::Value;

fn greeter_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ext/greeter")
}

/// The greeter fixture, renamed `name` at `version`.
fn snapshot(name: &str, version: &str) -> Snapshot {
    let mut s = read_draft(&greeter_dir()).unwrap();
    let mut pkg: Value = serde_json::from_slice(&s.files["package.json"]).unwrap();
    pkg["name"] = name.into();
    pkg["version"] = version.into();
    s.files
        .insert("package.json".into(), serde_json::to_vec(&pkg).unwrap());
    s
}

struct Fixture {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    policy: Arc<PolicyStore>,
    store: ExtensionStore,
}

fn fixture() -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("data");
    let dir = Arc::new(DataDir::open(root.clone()).unwrap());
    let policy = PolicyStore::in_data_dir(dir.clone()).unwrap();
    let store = ExtensionStore::new(dir, policy.clone()).unwrap();
    Fixture {
        _tmp: tmp,
        root,
        policy,
        store,
    }
}

fn staging_entries(root: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(root.join("ext-staging"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

fn audit_kinds(policy: &PolicyStore) -> Vec<String> {
    let mut v: Vec<String> = policy
        .audit_tail(100)
        .unwrap()
        .into_iter()
        .map(|r| r.kind)
        .collect();
    v.reverse();
    v
}

#[test]
fn install_copies_exactly_the_stage() {
    let f = fixture();
    let snap = snapshot("greeter", "1.0.0");
    let id = f.store.stage(&snap, "{}", "s").unwrap();
    assert!(f.root.join("ext-staging").join(&id).is_dir());
    let v = f.store.install(&id).unwrap();
    assert_eq!((v.name.as_str(), v.version.as_str()), ("greeter", "1.0.0"));
    assert!(!v.active);
    assert_eq!(v.load_error, None);
    assert_eq!(v.manifest.name, "greeter");
    let dir = f.root.join("vfs/extensions/greeter/1.0.0");
    assert_eq!(pidroid_core::ext::read_installed(&dir).unwrap(), snap);
    assert_eq!(v.digest, hex(&snap.digest()));
    assert_eq!(f.store.versions().unwrap(), vec![v.clone()]);
    assert!(staging_entries(&f.root).is_empty());
    assert_eq!(f.store.verify(&v).unwrap(), snap);
    assert_eq!(
        audit_kinds(&f.policy),
        ["ExtensionProposed", "ExtensionInstalled"]
    );
    let tail = f.policy.audit_tail(1).unwrap();
    assert_eq!(tail[0].ext.as_deref(), Some("greeter"));
    assert_eq!(tail[0].detail["digest"], v.digest.as_str());
    // A used proposal is gone.
    assert!(matches!(f.store.install(&id), Err(ExtError::NotFound(_))));
}

/// Plan 2b Task 6: the stamp a proposal was staged with is the installed version's, and
/// `set_tests_stamp` changes it.
#[test]
fn stamp_survives_install() {
    let f = fixture();
    let id = f
        .store
        .stage(&snapshot("greeter", "1.0.0"), "{}", "s1")
        .unwrap();
    let v = f.store.install(&id).unwrap();
    assert_eq!(v.tests_stamp.as_deref(), Some("s1"));
    f.store.set_tests_stamp("greeter", "1.0.0", "s2").unwrap();
    assert_eq!(
        f.store.versions().unwrap()[0].tests_stamp.as_deref(),
        Some("s2")
    );
    assert!(matches!(
        f.store.set_tests_stamp("greeter", "9.9.9", "s3"),
        Err(ExtError::NotFound(_))
    ));
}

#[test]
fn version_is_immutable() {
    let f = fixture();
    let id = f
        .store
        .stage(&snapshot("greeter", "1.0.0"), "{}", "s")
        .unwrap();
    f.store.install(&id).unwrap();
    let err = f
        .store
        .stage(&snapshot("greeter", "1.0.0"), "{}", "s")
        .unwrap_err();
    assert!(
        err.to_string()
            .contains("version 1.0.0 of greeter is already installed"),
        "{err}"
    );
    assert!(staging_entries(&f.root).is_empty());
}

#[test]
fn one_active_version_per_name() {
    let f = fixture();
    for version in ["1.0.0", "1.0.1"] {
        let id = f
            .store
            .stage(&snapshot("greeter", version), "{}", "s")
            .unwrap();
        f.store.install(&id).unwrap();
    }
    let id = f.store.stage(&snapshot("aaa", "2.0.0"), "{}", "s").unwrap();
    f.store.install(&id).unwrap();
    f.store.set_active("greeter", Some("1.0.0")).unwrap();
    f.store.set_active("aaa", Some("2.0.0")).unwrap();
    f.store.set_active("greeter", Some("1.0.1")).unwrap();
    let active: Vec<_> = f
        .store
        .active()
        .unwrap()
        .into_iter()
        .map(|v| format!("{} {}", v.name, v.version))
        .collect();
    // In the order of each name's first install.
    assert_eq!(active, ["greeter 1.0.1", "aaa 2.0.0"]);
    let versions: Vec<_> = f
        .store
        .versions()
        .unwrap()
        .into_iter()
        .map(|v| format!("{} {} {}", v.name, v.version, v.active))
        .collect();
    assert_eq!(
        versions,
        [
            "aaa 2.0.0 true",
            "greeter 1.0.0 false",
            "greeter 1.0.1 true"
        ]
    );
    f.store.set_active("greeter", None).unwrap();
    assert_eq!(f.store.active().unwrap().len(), 1);
    assert!(matches!(
        f.store.set_active("greeter", Some("9.9.9")),
        Err(ExtError::NotFound(_))
    ));
    f.store
        .set_load_error("greeter", "1.0.1", Some("boom"))
        .unwrap();
    let v = f.store.versions().unwrap();
    assert_eq!(v[2].load_error.as_deref(), Some("boom"));
    f.store.set_load_error("greeter", "1.0.1", None).unwrap();
    assert_eq!(f.store.versions().unwrap()[2].load_error, None);
    let kinds = audit_kinds(&f.policy);
    assert!(kinds.ends_with(&[
        "ExtensionEnabled".into(),
        "ExtensionEnabled".into(),
        "ExtensionEnabled".into(),
        "ExtensionDisabled".into(),
    ]));
}

#[test]
fn tampered_files_fail_the_pin() {
    let f = fixture();
    let id = f
        .store
        .stage(&snapshot("greeter", "1.0.0"), "{}", "s")
        .unwrap();
    let v = f.store.install(&id).unwrap();
    let file = f.root.join("vfs/extensions/greeter/1.0.0/index.ts");
    let mut bytes = std::fs::read(&file).unwrap();
    bytes[0] ^= 1;
    std::fs::write(&file, &bytes).unwrap();
    let err = f.store.verify(&v).unwrap_err();
    assert!(matches!(err, ExtError::PinMismatch { .. }), "{err}");
    assert!(err.to_string().contains("no longer match"), "{err}");
    // A missing directory, or an extra file, fails the same way.
    std::fs::write(f.root.join("vfs/extensions/greeter/1.0.0/x.md"), "x").unwrap();
    assert!(matches!(
        f.store.verify(&v),
        Err(ExtError::PinMismatch { .. })
    ));
    std::fs::remove_dir_all(f.root.join("vfs/extensions/greeter")).unwrap();
    assert!(matches!(
        f.store.verify(&v),
        Err(ExtError::PinMismatch { .. })
    ));
}

#[test]
fn pending_cap_and_replacement() {
    let f = fixture();
    let mut ids = vec![];
    for i in 0..MAX_PENDING {
        ids.push(
            f.store
                .stage(&snapshot(&format!("ext-{i}"), "1.0.0"), "{}", "s")
                .unwrap(),
        );
    }
    let err = f
        .store
        .stage(&snapshot("ninth", "1.0.0"), "{}", "s")
        .unwrap_err();
    assert!(err.to_string().contains("at most 8"), "{err}");
    // A second proposal for a pending name replaces the first, staging dir included.
    let again = f
        .store
        .stage(&snapshot("ext-0", "1.0.1"), r#"{"card":2}"#, "s")
        .unwrap();
    assert_ne!(again, ids[0]);
    assert!(!f.root.join("ext-staging").join(&ids[0]).exists());
    assert!(matches!(
        f.store.install(&ids[0]),
        Err(ExtError::NotFound(_))
    ));
    assert_eq!(staging_entries(&f.root).len(), MAX_PENDING);
    // A rejection frees a slot and removes the staging dir.
    f.store.reject(&ids[1]).unwrap();
    assert!(!f.root.join("ext-staging").join(&ids[1]).exists());
    assert!(audit_kinds(&f.policy).ends_with(&["ExtensionRejected".into()]));
    f.store
        .stage(&snapshot("ninth", "1.0.0"), "{}", "s")
        .unwrap();
    assert!(matches!(
        f.store.reject(&ids[1]),
        Err(ExtError::NotFound(_))
    ));
    // The card is stored as given.
    assert_eq!(f.store.proposal_card(&again).unwrap(), r#"{"card":2}"#);
}

#[test]
fn stale_tmp_and_orphans_swept_at_start() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("data");
    {
        let dir = Arc::new(DataDir::open(root.clone()).unwrap());
        let policy = PolicyStore::in_data_dir(dir.clone()).unwrap();
        let store = ExtensionStore::new(dir, policy).unwrap();
        let id = store
            .stage(&snapshot("greeter", "1.0.0"), "{}", "s")
            .unwrap();
        store.install(&id).unwrap();
        store.stage(&snapshot("other", "1.0.0"), "{}", "s").unwrap();
    }
    let ext = root.join("vfs/extensions");
    for d in [
        ext.join("greeter/1.0.1.tmp"),
        ext.join("greeter/1.0.2"),
        ext.join("ghost/1.0.0"),
        root.join("ext-staging/abc.tmp"),
        root.join("ext-staging/orphan"),
    ] {
        std::fs::create_dir_all(&d).unwrap();
    }
    let dir = Arc::new(DataDir::open(root.clone()).unwrap());
    let policy = PolicyStore::in_data_dir(dir.clone()).unwrap();
    let store = ExtensionStore::new(dir, policy).unwrap();
    let mut left: Vec<_> = std::fs::read_dir(ext.join("greeter"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    left.sort();
    assert_eq!(left, ["1.0.0"]);
    assert!(!ext.join("ghost").exists());
    assert_eq!(staging_entries(&root).len(), 1);
    assert_eq!(store.versions().unwrap().len(), 1);
    // The pending proposal is still there to answer, with its files.
    assert_eq!(store.proposals().unwrap().len(), 1);
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

/// An installed version's files are never replaced, even when a proposal for it reaches
/// `install` (here, a row added behind the store's back).
#[test]
fn install_never_touches_an_installed_version() {
    let f = fixture();
    let id = f
        .store
        .stage(&snapshot("greeter", "1.0.0"), "{}", "s")
        .unwrap();
    let dest = f.root.join("vfs/extensions/greeter/1.0.0");
    std::fs::create_dir_all(&dest).unwrap();
    std::fs::write(dest.join("marker.txt"), "kept").unwrap();
    let c = rusqlite::Connection::open(f.root.join("policy/policy.db")).unwrap();
    c.execute(
        "INSERT INTO extensions(name, version, digest, manifest_json, installed_ms, seq) \
         VALUES ('greeter', '1.0.0', 'x', '{}', 0, 1)",
        [],
    )
    .unwrap();
    let err = f.store.install(&id).unwrap_err();
    assert!(err.to_string().contains("already installed"), "{err}");
    assert_eq!(
        std::fs::read_to_string(dest.join("marker.txt")).unwrap(),
        "kept"
    );
}

/// Review M2/M3: disabling an unknown name is `NotFound` with no audit row; a card over 64 KiB
/// is refused.
#[test]
fn unknown_name_and_card_cap() {
    let f = fixture();
    let before = audit_kinds(&f.policy);
    assert!(matches!(
        f.store.set_active("nobody", None),
        Err(ExtError::NotFound(_))
    ));
    assert_eq!(audit_kinds(&f.policy), before);
    let big = format!(
        "\"{}\"",
        "x".repeat(pidroid_core::ext::store::MAX_CARD_BYTES)
    );
    let err = f
        .store
        .stage(&snapshot("greeter", "1.0.0"), &big, "s")
        .unwrap_err();
    assert!(err.to_string().contains("the install card is "), "{err}");
    assert!(staging_entries(&f.root).is_empty());
}

/// Review I1: a row whose name or version is not a valid path component, or does not match its
/// manifest, or whose digest is not hex, reads as corrupt; `verify` never builds a path from an
/// invalid name or version.
#[test]
fn bad_rows_fail_closed() {
    let f = fixture();
    let id = f
        .store
        .stage(&snapshot("greeter", "1.0.0"), "{}", "s")
        .unwrap();
    let good = f.store.install(&id).unwrap();
    // A file outside vfs/extensions that a `..` row would point at.
    std::fs::create_dir_all(f.root.join("vfs/workspace/x")).unwrap();
    let mut bad = good.clone();
    bad.name = "../workspace/x".into();
    assert!(matches!(
        f.store.verify(&bad),
        Err(ExtError::PinMismatch { .. })
    ));
    let mut bad = good.clone();
    bad.version = "../../files".into();
    assert!(matches!(
        f.store.verify(&bad),
        Err(ExtError::PinMismatch { .. })
    ));
    let c = rusqlite::Connection::open(f.root.join("policy/policy.db")).unwrap();
    for sql in [
        "UPDATE extensions SET name = '../workspace/x'",
        "UPDATE extensions SET version = '../../files/y'",
        "UPDATE extensions SET version = '2.0.0'",
        "UPDATE extensions SET digest = upper(digest)",
    ] {
        c.execute_batch(sql).unwrap();
        let err = f.store.versions().unwrap_err();
        assert!(err.to_string().contains("extension"), "{sql}: {err}");
        c.execute(
            "UPDATE extensions SET name = 'greeter', version = '1.0.0', digest = ?1",
            [&good.digest],
        )
        .unwrap();
    }
    assert_eq!(f.store.versions().unwrap(), vec![good]);
}

/// The greeter fixture as extension `name` declaring provider `id` (its origin `https://p.example`).
fn with_provider(name: &str, version: &str, id: &str) -> Snapshot {
    let mut s = snapshot(name, version);
    let mut pkg: Value = serde_json::from_slice(&s.files["package.json"]).unwrap();
    pkg["pidroid"]["providers"] = serde_json::json!({
        id: {"name": "P", "origins": [{"origin": "https://p.example"}]}
    });
    s.files
        .insert("package.json".into(), serde_json::to_vec(&pkg).unwrap());
    s
}

/// Two installed extensions never declare the same provider id: the second's proposal is
/// refused naming the first, whether the first is on or off; another version of the first is not
/// a clash.
#[test]
fn duplicate_provider_id_across_extensions_refused() {
    let f = fixture();
    let stamp = pidroid_core::ext::api_stamp();
    let id = f
        .store
        .stage(&with_provider("first", "1.0.0", "ext-p"), "{}", &stamp)
        .unwrap();
    f.store.install(&id).unwrap();
    for _ in 0..2 {
        let err = f
            .store
            .stage(&with_provider("second", "1.0.0", "ext-p"), "{}", &stamp)
            .unwrap_err();
        assert_eq!(
            err.to_string(),
            "pidroid.providers.ext-p: extension first already declares this provider"
        );
        // Now on.
        f.store.set_active("first", Some("1.0.0")).unwrap();
    }
    f.store
        .stage(&with_provider("first", "2.0.0", "ext-p"), "{}", &stamp)
        .unwrap();
    f.store
        .stage(&with_provider("second", "1.0.0", "ext-q"), "{}", &stamp)
        .unwrap();
}

/// A provider never shares an origin with a saved MCP server: staging refuses it, and so does
/// installing a version staged before the server was saved.
#[test]
fn provider_on_an_mcp_servers_origin_refused() {
    use pidroid_core::mcp::{McpServer, McpStore};
    let f = fixture();
    let stamp = pidroid_core::ext::api_stamp();
    let staged = f
        .store
        .stage(&with_provider("first", "1.0.0", "ext-p"), "{}", &stamp)
        .unwrap();
    let mut mcp = McpStore::open(&f.root.join("config")).unwrap();
    mcp.save(
        McpServer {
            name: "docs".into(),
            url: Some("https://p.example/mcp".into()),
            description: String::new(),
            on: true,
            local_network: false,
            read_only_auto: false,
            pins: None,
            auth: None,
        },
        None,
    )
    .unwrap();
    let want = "pidroid.providers.ext-p: MCP server docs already uses this server; use it, or change the URL";
    let err = f
        .store
        .stage(&with_provider("second", "1.0.0", "ext-q"), "{}", &stamp)
        .unwrap_err();
    assert_eq!(err.to_string(), want.replace("ext-p", "ext-q"));
    assert_eq!(f.store.install(&staged).unwrap_err().to_string(), want);
}

fn install(f: &Fixture, name: &str, version: &str) {
    let id = f.store.stage(&snapshot(name, version), "{}", "s").unwrap();
    f.store.install(&id).unwrap();
}

fn listed(f: &Fixture) -> Vec<String> {
    f.store
        .versions()
        .unwrap()
        .into_iter()
        .map(|v| format!("{} {}", v.name, v.version))
        .collect()
}

fn installed_path(f: &Fixture, rel: &str) -> PathBuf {
    f.root.join("vfs/extensions").join(rel)
}

#[test]
fn delete_removes_one_version() {
    let f = fixture();
    install(&f, "greeter", "1.0.0");
    install(&f, "greeter", "1.0.1");
    f.store.delete("greeter", Some("1.0.0")).unwrap();
    assert_eq!(listed(&f), ["greeter 1.0.1"]);
    assert!(!installed_path(&f, "greeter/1.0.0").exists());
    assert!(installed_path(&f, "greeter/1.0.1").exists());
    assert_eq!(
        audit_kinds(&f.policy).last().map(String::as_str),
        Some("ExtensionDeleted")
    );
}

#[test]
fn delete_removes_every_version() {
    let f = fixture();
    install(&f, "greeter", "1.0.0");
    install(&f, "greeter", "1.0.1");
    install(&f, "other", "1.0.0");
    f.store.delete("greeter", None).unwrap();
    assert_eq!(listed(&f), ["other 1.0.0"]);
    assert!(!installed_path(&f, "greeter").exists());
}

#[test]
fn deleting_the_last_version_removes_the_name() {
    let f = fixture();
    install(&f, "greeter", "1.0.0");
    f.store.delete("greeter", Some("1.0.0")).unwrap();
    assert!(listed(&f).is_empty());
    assert!(!installed_path(&f, "greeter").exists());
}

#[test]
fn delete_of_nothing_is_not_found() {
    let f = fixture();
    install(&f, "greeter", "1.0.0");
    for (name, version) in [("absent", None), ("greeter", Some("9.0.0"))] {
        let got = f.store.delete(name, version);
        assert!(matches!(got, Err(ExtError::NotFound(_))), "{got:?}");
    }
    assert_eq!(listed(&f), ["greeter 1.0.0"]);
}

#[test]
fn a_deleted_version_installs_again() {
    let f = fixture();
    install(&f, "greeter", "1.0.0");
    f.store.delete("greeter", Some("1.0.0")).unwrap();
    install(&f, "greeter", "1.0.0");
    let v = f.store.versions().unwrap().remove(0);
    f.store.verify(&v).unwrap();
}
