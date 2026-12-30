use serde_json::json;

use super::super::tarball_url;
use super::*;

fn shared() -> BTreeSet<String> {
    ["@earendil-works/pi-schema".to_owned()].into()
}

fn sri(n: u8) -> String {
    use base64::Engine as _;
    format!(
        "sha512-{}",
        base64::engine::general_purpose::STANDARD.encode([n; 64])
    )
}

/// A lock entry for `name@version` as npm writes it.
fn entry(name: &str, version: &str, n: u8) -> Value {
    json!({"version": version, "resolved": tarball_url(name, version), "integrity": sri(n)})
}

/// The lock of a consumer with `package` as its package.json and these other entries.
fn parse(package: Value, others: Value) -> Result<Lock, NpmLockError> {
    let declared = Declared::parse(package.to_string().as_bytes()).unwrap();
    let mut packages = others.as_object().unwrap().clone();
    packages.insert("".into(), package);
    let lock = json!({"lockfileVersion": 3, "packages": packages});
    Lock::parse(lock.to_string().as_bytes(), &declared, &shared())
}

fn one(others: Value) -> Result<Lock, NpmLockError> {
    parse(json!({"dependencies": {"a": "1.0.0"}}), others)
}

fn places(lock: &Lock) -> Vec<String> {
    lock.packages
        .iter()
        .map(|p| format!("{} {}@{}", p.place, p.entry.name, p.entry.version))
        .collect()
}

#[test]
fn a_lock_as_npm_writes_it_holds_only_what_is_needed() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/npm-lock");
    let declared = Declared::parse(&std::fs::read(dir.join("package.json")).unwrap()).unwrap();
    let lock = Lock::parse(
        &std::fs::read(dir.join(LOCK_FILE)).unwrap(),
        &declared,
        &shared(),
    )
    .unwrap();
    assert_eq!(
        places(&lock),
        [
            "node_modules/leftpad left-pad@1.3.0",
            "node_modules/yaml yaml@2.9.1",
        ]
    );
    assert!(declared.needs_packages(&shared()));
}

#[test]
fn a_name_is_found_as_node_finds_it() {
    let lock = one(json!({
        "node_modules/a": {
            "version": "1.0.0", "resolved": tarball_url("a", "1.0.0"), "integrity": sri(1),
            "dependencies": {"b": "1.0.0", "c": "1.0.0"}
        },
        "node_modules/b": entry("b", "2.0.0", 2),
        "node_modules/a/node_modules/b": {
            "version": "1.0.0", "resolved": tarball_url("b", "1.0.0"), "integrity": sri(3),
            "dependencies": {"c": "1.0.0"}
        },
        "node_modules/c": entry("c", "1.0.0", 4),
    }))
    .unwrap();
    assert_eq!(
        places(&lock),
        [
            "node_modules/a a@1.0.0",
            "node_modules/a/node_modules/b b@1.0.0",
            "node_modules/c c@1.0.0",
        ]
    );
    assert_eq!(lock.entries().len(), 3);
}

#[test]
fn one_file_in_two_places_is_one_entry() {
    let lock = one(json!({
        "node_modules/a": {
            "version": "1.0.0", "resolved": tarball_url("a", "1.0.0"), "integrity": sri(1),
            "dependencies": {"b": "1.0.0"}
        },
        "node_modules/a/node_modules/b": entry("b", "1.0.0", 2),
        "node_modules/b": entry("b", "1.0.0", 2),
    }))
    .unwrap();
    assert_eq!(lock.packages.len(), 2);
    assert_eq!(lock.entries().len(), 2);
}

#[test]
fn a_cycle_ends() {
    let lock = one(json!({
        "node_modules/a": {
            "version": "1.0.0", "resolved": tarball_url("a", "1.0.0"), "integrity": sri(1),
            "peerDependencies": {"a": "1.0.0"}
        },
    }))
    .unwrap();
    assert_eq!(lock.packages.len(), 1);
}

#[test]
fn a_shared_package_is_never_entered() {
    let lock = parse(
        json!({"dependencies": {"@earendil-works/pi-schema": "1.0.0"}}),
        json!({}),
    )
    .unwrap();
    assert!(lock.packages.is_empty());
}

#[test]
fn another_name_for_a_shared_package_is_refused() {
    let mut aliased = entry("@earendil-works/pi-schema", "1.0.0", 1);
    aliased["name"] = "@earendil-works/pi-schema".into();
    let err = one(json!({"node_modules/a": aliased})).unwrap_err();
    assert!(err.0.contains("PiDroid provides"), "{err}");
}

#[test]
fn what_cannot_be_installed_is_left_out_when_it_is_optional() {
    let mut native = entry("n", "1.0.0", 2);
    native["optional"] = true.into();
    native["os"] = json!(["darwin"]);
    let lock = parse(
        json!({"optionalDependencies": {"n": "1.0.0", "gone": "1.0.0"},
               "peerDependencies": {"peer": "1.0.0"}}),
        json!({"node_modules/n": native}),
    )
    .unwrap();
    assert!(lock.packages.is_empty());
}

#[test]
fn each_thing_a_lock_may_not_hold_is_refused() {
    let with = |key: &str, value: Value| {
        let mut e = entry("a", "1.0.0", 1);
        e[key] = value;
        json!({"node_modules/a": e})
    };
    for (lock, says) in [
        (json!({}), "incomplete"),
        (with("link", true.into()), "link"),
        (with("inBundle", true.into()), "inside another package"),
        (
            with("resolved", "https://evil.test/a.tgz".into()),
            "registry",
        ),
        (with("integrity", "".into()), "sha512"),
        (with("version", "^1".into()), "exact version"),
        (with("dependencies", json!({"b": "file:../b"})), "registry"),
        (
            with("dependencies", json!({"b": "git+ssh://x"})),
            "registry",
        ),
        (with("dependencies", json!({"b": "github:x/y"})), "registry"),
        (
            with("dependencies", json!({"b": "https://x/y.tgz"})),
            "registry",
        ),
        (
            with("dependencies", json!({"b": "workspace:*"})),
            "registry",
        ),
        (with("dependencies", json!({"b": "link:../b"})), "registry"),
        (
            with("dependencies", json!({"../b": "1"})),
            "not a package name",
        ),
        (with("dependencies", json!({"b": 1})), "map of versions"),
    ] {
        let err = one(lock.clone()).unwrap_err().0;
        assert!(err.contains(says), "{lock}: {err}");
        assert!(
            err.contains('a') || err.contains('b'),
            "names no package: {err}"
        );
    }
}

#[test]
fn a_lock_for_another_package_json_or_another_format_is_refused() {
    let declared = Declared::parse(br#"{"dependencies":{"a":"1"}}"#).unwrap();
    for (lock, says) in [
        (
            json!({"lockfileVersion": 3, "packages": {"": {"dependencies": {"a": "2"}}}}),
            "not made from this",
        ),
        (
            json!({"lockfileVersion": 2, "packages": {}}),
            "lockfileVersion",
        ),
        (json!({"lockfileVersion": 3}), "lists no packages"),
        (
            json!({"lockfileVersion": 3, "packages": {}}),
            "its own package",
        ),
    ] {
        let err = Lock::parse(lock.to_string().as_bytes(), &declared, &shared()).unwrap_err();
        assert!(err.0.contains(says), "{lock}: {err}");
    }
    assert!(Lock::parse(b"not json", &declared, &shared()).is_err());
}

#[test]
fn only_shared_packages_or_none_need_nothing() {
    for package in [
        "{}",
        r#"{"dependencies":{}}"#,
        r#"{"peerDependencies":{"@earendil-works/pi-schema":"^1"}}"#,
    ] {
        let declared = Declared::parse(package.as_bytes()).unwrap();
        assert!(!declared.needs_packages(&shared()), "{package}");
    }
    assert!(Declared::parse(br#"{"dependencies":{"a":1}}"#).is_err());
    assert!(Declared::parse(br#"{"dependencies":["a"]}"#).is_err());
}

#[test]
fn a_spec_belongs_to_its_package() {
    for (spec, package) in [
        ("yaml", "yaml"),
        ("yaml/util", "yaml"),
        ("@s/n", "@s/n"),
        ("@s/n/sub/deep", "@s/n"),
    ] {
        assert_eq!(package_of(spec), package);
    }
}

#[test]
fn a_native_build_left_out_and_an_install_script_are_noted() {
    let mut a = entry("a", "1.0.0", 1);
    a["hasInstallScript"] = json!(true);
    a["optionalDependencies"] = json!({"native-linux": "1", "native-mac": "1"});
    let native = |name: &str, n| {
        let mut e = entry(name, "1.0.0", n);
        e["optional"] = json!(true);
        e["os"] = json!(["linux"]);
        e
    };
    let lock = one(json!({
        "node_modules/a": a,
        "node_modules/native-linux": native("native-linux", 2),
        "node_modules/native-mac": native("native-mac", 3),
    }))
    .unwrap();
    assert!(lock.packages[0].install_script);
    assert_eq!(lock.left_out, ["native-linux", "native-mac"]);
}
