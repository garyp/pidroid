use std::io::Write as _;

use super::super::store::Meta;
use super::super::{CheckedEntry, Integrity, LockedPackage, STORE_FORMAT};
use super::*;
use crate::disk_space::DiskSpace;
use crate::jsbuild::packages::RegistryFact;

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
        install_script: false,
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
        left_out: Vec::new(),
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
        &Facts::new(),
        0,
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
        left_out: Vec::new(),
        packages: vec![
            locked("node_modules/a", "a", "1.0.0", &[]),
            locked("node_modules/gone", "gone", "1.0.0", &[]),
            locked("node_modules/same", "same", "1.0.0", &[]),
        ],
    };
    let new = Lock {
        left_out: Vec::new(),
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
        &Facts::new(),
        0,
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
            &Facts::new(),
            0,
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
        left_out: Vec::new(),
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
        &Facts::new(),
        0,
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
        left_out: Vec::new(),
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
        &Facts::new(),
        0,
    );
    assert_eq!((s.stored_bytes, s.to_download), (1234, 1));
}

const DAY: u64 = 86_400_000;

#[test]
fn what_is_not_stored_is_sized_and_what_is_new_is_said() {
    let (_dir, store) = store();
    put(&store, "kept", "1.0.0", 10);
    let now = 100 * DAY;
    let fact = |bytes, days_ago: u64| RegistryFact {
        bytes,
        modified_ms: Some(now - days_ago * DAY),
    };
    let lock = Lock {
        packages: ["new", "today", "yesterday", "old", "kept"]
            .map(|name| locked(&format!("node_modules/{name}"), name, "1.0.0", &[]))
            .into(),
        left_out: Vec::new(),
    };
    let facts: Facts = [
        ("new@1.0.0".to_string(), fact(100, 2)),
        ("today@1.0.0".to_string(), fact(20, 0)),
        ("yesterday@1.0.0".to_string(), fact(3, 1)),
        ("old@1.0.0".to_string(), fact(4000, 30)),
        ("kept@1.0.0".to_string(), fact(50_000, 0)),
    ]
    .into();
    let declared = declared(r#"{"dependencies":{"new":"1"}}"#);
    let s = summarize(&declared, &lock, None, &store, &running(), &facts, now);
    assert_eq!(
        (s.to_download, s.download_bytes, s.unsized_count),
        (4, 4123, 0)
    );
    assert!(s.warnings.is_empty(), "{:?}", s.warnings);
    assert_eq!(
        s.recent,
        [
            "new 1.0.0 was published about 2 days ago.",
            "today 1.0.0 was published today.",
            "yesterday 1.0.0 was published about 1 day ago.",
        ]
    );
    assert_eq!(s.registry, facts);

    // With no date, that it has none is said.
    let undated: Facts = [(
        "new@1.0.0".to_string(),
        RegistryFact {
            bytes: 100,
            modified_ms: None,
        },
    )]
    .into();
    let dateless = summarize(&declared, &lock, None, &store, &running(), &undated, now);
    assert_eq!(
        dateless.undated,
        ["The publish date of new 1.0.0 is unknown."]
    );

    let s = summarize(
        &declared,
        &lock,
        None,
        &store,
        &running(),
        &Facts::new(),
        now,
    );
    assert_eq!((s.download_bytes, s.unsized_count), (0, 4));
}

#[test]
fn what_is_left_out_and_what_has_an_install_script_is_said() {
    let (_dir, store) = store();
    let mut with_script = locked("node_modules/a", "a", "1.0.0", &[]);
    with_script.install_script = true;
    let lock = Lock {
        packages: vec![with_script],
        left_out: vec!["@esbuild/linux-x64".into()],
    };
    let s = summarize(
        &declared(r#"{"dependencies":{"a":"1"}}"#),
        &lock,
        None,
        &store,
        &running(),
        &Facts::new(),
        0,
    );
    assert_eq!(
        s.warnings,
        [
            "Left out: @esbuild/linux-x64, a native build for another system.",
            "a has an install script. PiDroid does not run install scripts.",
        ]
    );
}

// Needs the build's derived facts, which only a test-hooks build has without a boot.
#[cfg(feature = "test-hooks")]
#[test]
fn an_optional_dependency_with_no_entry_is_said_to_be_left_out() {
    let (_dir, store) = store();
    let lock = Lock {
        packages: vec![locked("node_modules/a", "a", "1.0.0", &[])],
        left_out: vec!["fsevents".into()],
    };
    let s = summarize(
        &declared(
            r#"{"dependencies":{"a":"1"},
                "optionalDependencies":{"a":"1","fsevents":"2","opt":"1",
                    "@earendil-works/pi-durable":"*"}}"#,
        ),
        &lock,
        None,
        &store,
        &running(),
        &Facts::new(),
        0,
    );
    assert_eq!(
        s.warnings,
        [
            "Left out: fsevents, a native build for another system.",
            "Left out: opt, an optional package PiDroid could not get.",
        ]
    );
}
