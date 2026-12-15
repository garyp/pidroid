//! Restoring a backup in a process that has not booted the agent, as the app's restore screen does: the build's
//! derived facts (its built-in names) are not set yet. Its own test binary, because it empties this process's
//! registry.

use std::path::Path;
use std::sync::Arc;

use pidroid_core::datadir::DataDir;
use pidroid_core::export::{self, RestoreConfirm, RestoredExtension};
use pidroid_core::ext::{read_draft, ExtensionStore};
use pidroid_core::jsbuild::derived::{Derived, DerivedRegistry};
use pidroid_core::policy::PolicyStore;

/// Test passphrase only.
const PASS: &str = "test-passphrase";

#[test]
fn restore_brings_back_extensions_before_the_first_boot() {
    export::debug_set_work_factor(Some(10));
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
        store.set_active("greeter", Some("1.0.0")).unwrap();
    }
    let out = tmp.path().join("out.age");
    export::export_dir(&root, &out, PASS).unwrap();

    // A fresh process: no boot has set the build's facts.
    DerivedRegistry::global().set(Arc::new(Derived::default()));

    let inspected = export::inspect_archive(&out, PASS).unwrap();
    assert_eq!(
        inspected.extensions,
        vec![RestoredExtension {
            name: "greeter".into(),
            version: "1.0.0".into(),
            active: true,
        }]
    );
    let fresh = tmp.path().join("fresh");
    export::restore(&fresh, &out, PASS, RestoreConfirm::Digest(inspected.digest)).unwrap();
    assert!(fresh
        .join("vfs/extensions/greeter/1.0.0/package.json")
        .is_file());
}
