use std::io::Write as _;

use super::super::store::Meta;
use super::super::{CheckedEntry, Integrity, LockedPackage, STORE_FORMAT};
use super::*;
use crate::disk_space::DiskSpace;

fn checked(name: &str, version: &str) -> CheckedEntry {
    let mut digest = [0; 64];
    let text = format!("{name}@{version}");
    digest[..text.len()].copy_from_slice(text.as_bytes());
    CheckedEntry {
        name: name.into(),
        version: version.into(),
        url: url::Url::parse(&super::super::tarball_url(name, version)).unwrap(),
        integrity: Integrity::of(digest),
    }
}

fn locked(place: &str, name: &str, version: &str, deps: &[(&str, &str)]) -> LockedPackage {
    LockedPackage {
        place: place.into(),
        entry: checked(name, version),
        dependencies: deps
            .iter()
            .map(|(n, r)| (n.to_string(), r.to_string()))
            .collect(),
        peer_dependencies: Default::default(),
    }
}

fn declared(json: &str) -> Declared {
    Declared::parse(json.as_bytes()).unwrap()
}

fn store() -> (tempfile::TempDir, PackageStore) {
    let dir = tempfile::tempdir().unwrap();
    let store = PackageStore::open(dir.path().into(), None, DiskSpace::default()).unwrap();
    (dir, store)
}

/// Stores `name@version` with a compressed file of `bytes` bytes.
fn put(store: &PackageStore, name: &str, version: &str, bytes: usize) {
    let staging = store.staging().unwrap();
    std::fs::File::create(staging.tarball())
        .unwrap()
        .write_all(&vec![0; bytes])
        .unwrap();
    std::fs::create_dir(staging.files()).unwrap();
    let meta = Meta {
        format: STORE_FORMAT,
        name: name.into(),
        version: version.into(),
        bytes: 1,
    };
    store
        .commit(staging, &checked(name, version).integrity, meta)
        .unwrap();
}

fn running() -> BTreeMap<String, String> {
    [("@earendil-works/pi-durable".into(), "1.12.0".into())].into()
}

#[test]
fn a_first_version_lists_its_packages_unmarked() {
    let (_dir, store) = store();
    let lock = Lock {
        packages: vec![
            locked("node_modules/a", "a", "1.0.0", &[("b", "1")]),
            locked("node_modules/b", "b", "2.0.0", &[]),
        ],
    };
    let s = summarize(
        &declared(r#"{"dependencies":{"a":"1"}}"#),
        &lock,
        None,
        &store,
        &running(),
    );
    assert_eq!(s.asked, ["a 1.0.0"]);
    assert_eq!(s.others, ["b 2.0.0"]);
    assert_eq!((s.stored_bytes, s.to_download), (0, 2));
    assert!(s.warnings.is_empty());
}

#[test]
fn an_update_marks_what_was_added_removed_and_changed() {
    let (_dir, store) = store();
    let old_declared = declared(r#"{"dependencies":{"a":"1","gone":"1"}}"#);
    let old = Lock {
        packages: vec![
            locked("node_modules/a", "a", "1.0.0", &[]),
            locked("node_modules/gone", "gone", "1.0.0", &[]),
            locked("node_modules/same", "same", "1.0.0", &[]),
        ],
    };
    let new = Lock {
        packages: vec![
            locked("node_modules/a", "a", "1.1.0", &[]),
            locked("node_modules/new", "new", "3.0.0", &[]),
            locked("node_modules/same", "same", "1.0.0", &[]),
            locked("node_modules/new/node_modules/same", "same", "2.0.0", &[]),
        ],
    };
    let s = summarize(
        &declared(r#"{"dependencies":{"a":"1","new":"3"}}"#),
        &new,
        Some((&old_declared, &old)),
        &store,
        &running(),
    );
    assert_eq!(s.asked, ["a 1.0.0 → 1.1.0", "− gone 1.0.0", "+ new 3.0.0"]);
    assert_eq!(s.others, ["same 1.0.0 → 1.0.0, 2.0.0"]);
}

#[test]
fn a_shared_version_is_compared_as_npm_compares_it() {
    let (_dir, store) = store();
    let say = |range: &str| {
        let package =
            format!(r#"{{"peerDependencies":{{"@earendil-works/pi-durable":"{range}"}}}}"#);
        summarize(
            &declared(&package),
            &Lock::default(),
            None,
            &store,
            &running(),
        )
        .warnings
    };
    for range in ["^1.0.0", "1.x", "*", ">=1.10 <2"] {
        assert!(say(range).is_empty(), "{range}");
    }
    for range in ["1.10.0", "^2", "latest", "not a range", "npm:other@1"] {
        assert_eq!(
            say(range),
            [format!(
                "Made for @earendil-works/pi-durable {range}, PiDroid has 1.12.0."
            )]
        );
    }
}

#[test]
fn a_mismatch_of_a_locked_package_names_it() {
    let (_dir, store) = store();
    let lock = Lock {
        packages: vec![
            locked(
                "node_modules/a",
                "a",
                "1.0.0",
                &[("@earendil-works/pi-durable", "1.10.0")],
            ),
            locked(
                "node_modules/a/node_modules/a",
                "a",
                "0.9.0",
                &[("@earendil-works/pi-durable", "1.10.0")],
            ),
        ],
    };
    let s = summarize(
        &declared(r#"{"dependencies":{"a":"1"}}"#),
        &lock,
        None,
        &store,
        &running(),
    );
    assert_eq!(
        s.warnings,
        ["a needs @earendil-works/pi-durable 1.10.0, PiDroid has 1.12.0."]
    );
}

#[test]
fn stored_packages_give_their_size_and_the_rest_are_counted() {
    let (_dir, store) = store();
    put(&store, "a", "1.0.0", 1234);
    let lock = Lock {
        packages: vec![
            locked("node_modules/a", "a", "1.0.0", &[]),
            locked("node_modules/b", "b", "1.0.0", &[]),
        ],
    };
    let s = summarize(
        &declared(r#"{"dependencies":{"a":"1","b":"1"}}"#),
        &lock,
        None,
        &store,
        &running(),
    );
    assert_eq!((s.stored_bytes, s.to_download), (1234, 1));
}
