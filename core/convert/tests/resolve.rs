//! `Op::Resolve`, from records to the answer.

use pidroid_convert::{run_stream, Op};
use pidroid_convert_wire::{decode_resolved, write_resolve_record, ResolveRecord, Resolved};
use serde_json::{json, Value};

/// A `package.json` asking for `dependencies`.
fn root(dependencies: Value) -> ResolveRecord {
    package_json(json!({"name": "ext", "version": "1.0.0", "dependencies": dependencies}))
}

fn package_json(value: Value) -> ResolveRecord {
    ResolveRecord::Root(value.to_string().into_bytes())
}

/// The registry's abbreviated document of `name`: each version with the fields given for it. The
/// last version is `latest`.
fn document(name: &str, versions: &[(&str, Value)]) -> ResolveRecord {
    let entries: serde_json::Map<String, Value> = versions
        .iter()
        .map(|(version, fields)| {
            let mut entry = json!({
                "name": name,
                "version": version,
                "dist": {
                    "integrity": format!("sha512-{name}-{version}"),
                    "tarball": format!("https://registry.npmjs.org/{name}/-/{name}-{version}.tgz"),
                },
            });
            let entry_fields = entry.as_object_mut().unwrap();
            entry_fields.extend(fields.as_object().unwrap().clone());
            (version.to_string(), entry)
        })
        .collect();
    let latest = versions.last().unwrap().0;
    let body = json!({"name": name, "dist-tags": {"latest": latest}, "versions": entries});
    ResolveRecord::Document {
        name: name.into(),
        body: body.to_string().into_bytes(),
    }
}

/// A package on the phone.
fn stored(package_json: Value) -> ResolveRecord {
    let name = package_json["name"].as_str().unwrap_or("x").to_string();
    let version = package_json["version"].as_str().unwrap_or("0").to_string();
    ResolveRecord::Stored {
        integrity: format!("sha512-{name}-{version}"),
        package_json: package_json.to_string().into_bytes(),
    }
}

fn shared(name: &str, version: &str) -> ResolveRecord {
    ResolveRecord::Shared {
        name: name.into(),
        version: version.into(),
    }
}

fn not_found(name: &str) -> ResolveRecord {
    ResolveRecord::NotFound { name: name.into() }
}

fn resolve(records: &[ResolveRecord]) -> Resolved {
    let mut input = Vec::new();
    for record in records {
        write_resolve_record(&mut input, record).unwrap();
    }
    write_resolve_record(&mut input, &ResolveRecord::End).unwrap();
    let mut output = Vec::new();
    run_stream(Op::Resolve { memory: 0 }, input.as_slice(), &mut output).unwrap();
    decode_resolved(output).unwrap()
}

fn lock(records: &[ResolveRecord]) -> Value {
    match resolve(records) {
        Resolved::Lock(text) => serde_json::from_str(&text).unwrap(),
        other => panic!("no lock: {other:?}"),
    }
}

fn missing(records: &[ResolveRecord]) -> Vec<String> {
    match resolve(records) {
        Resolved::Missing(names) => names,
        other => panic!("nothing missing: {other:?}"),
    }
}

fn refused(records: &[ResolveRecord]) -> String {
    match resolve(records) {
        Resolved::Refused(why) => why,
        other => panic!("not refused: {other:?}"),
    }
}

#[test]
fn a_package_with_no_document_is_missing() {
    let records = [root(json!({"yaml": "^2", "a": "1", "@s/n": "*"}))];
    assert_eq!(missing(&records), ["@s/n", "a", "yaml"]);
}

#[test]
fn with_its_documents_the_root_gets_a_lock() {
    let lock = lock(&[
        root(json!({"yaml": "^2"})),
        document("yaml", &[("2.0.0", json!({}))]),
    ]);
    assert_eq!(lock["lockfileVersion"], 3);
    assert_eq!(lock["name"], "ext");
    assert_eq!(lock["version"], "1.0.0");
    assert_eq!(lock["requires"], true);
    assert_eq!(lock["packages"][""]["dependencies"], json!({"yaml": "^2"}));
}

#[test]
fn a_tree_takes_a_round_for_each_level() {
    let top = document(
        "a",
        &[("1.0.0", json!({"dependencies": {"b": "^1", "c": "^1"}}))],
    );
    let records = [root(json!({"a": "^1"}))];
    assert_eq!(missing(&records), ["a"]);
    let records = [root(json!({"a": "^1"})), top.clone()];
    assert_eq!(missing(&records), ["b", "c"]);
    let records = [
        root(json!({"a": "^1"})),
        top,
        document("b", &[("1.0.0", json!({}))]),
        document("c", &[("1.0.0", json!({}))]),
    ];
    lock(&records);
}

/// Documents already given are followed, so a round asks for everything at the next level below.
#[test]
fn a_round_asks_below_every_document_it_has() {
    let records = [
        root(json!({"a": "1", "x": "1"})),
        document("a", &[("1.0.0", json!({"dependencies": {"b": "1"}}))]),
        document(
            "b",
            &[(
                "1.0.0",
                json!({"dependencies": {"c": "1"}, "peerDependencies": {"p": "1"}}),
            )],
        ),
    ];
    assert_eq!(missing(&records), ["c", "p", "x"]);
}

#[test]
fn an_alias_asks_for_its_target() {
    let records = [root(json!({"short": "npm:long-name@^1"}))];
    assert_eq!(missing(&records), ["long-name"]);
    lock(&[
        root(json!({"short": "npm:long-name@^1"})),
        document("long-name", &[("1.0.0", json!({}))]),
    ]);
}

#[test]
fn a_shared_package_is_never_asked_for() {
    let records = [
        root(json!({"a": "1", "react": "^17"})),
        shared("react", "18.3.1"),
        document(
            "a",
            &[(
                "1.0.0",
                json!({"dependencies": {"react": "^16"}, "peerDependencies": {"react": "^16"}}),
            )],
        ),
    ];
    lock(&records);
}

#[test]
fn a_name_npm_does_not_have_is_refused() {
    let records = [root(json!({"gone": "1"})), not_found("gone")];
    assert_eq!(refused(&records), "gone is not on npm.");
    let records = [
        root(json!({"a": "1"})),
        document("a", &[("1.0.0", json!({"dependencies": {"gone": "1"}}))]),
        not_found("gone"),
    ];
    assert_eq!(refused(&records), "gone is not on npm.");
}

#[test]
fn a_document_of_another_package_is_refused() {
    let ResolveRecord::Document { body, .. } = document("other", &[("1.0.0", json!({}))]) else {
        unreachable!()
    };
    let records = [
        root(json!({"a": "1"})),
        ResolveRecord::Document {
            name: "a".into(),
            body,
        },
    ];
    assert!(refused(&records).contains('a'));
}

#[test]
fn a_range_nothing_satisfies_is_refused_with_both() {
    let why = refused(&[
        root(json!({"a": "^9"})),
        document("a", &[("1.0.0", json!({}))]),
    ]);
    assert!(why.contains("'a'") && why.contains("^9"), "{why}");
}

#[test]
fn a_package_that_bundles_its_own_copies_is_refused() {
    for field in [
        json!({"bundleDependencies": ["b"]}),
        json!({"bundledDependencies": ["b"]}),
        json!({"bundleDependencies": true}),
    ] {
        let why = refused(&[root(json!({"a": "1"})), document("a", &[("1.0.0", field)])]);
        assert_eq!(
            why,
            "a carries its own copies of other packages, which the card could not show."
        );
    }
}

#[test]
fn stored_packages_resolve_without_a_document() {
    lock(&[
        root(json!({"a": "^1"})),
        stored(json!({"name": "a", "version": "1.0.0", "dependencies": {"b": "1"}})),
        stored(json!({"name": "a", "version": "1.2.0", "dependencies": {"b": "1"}})),
        stored(json!({"name": "b", "version": "1.0.0"})),
    ]);
}

#[test]
fn stored_packages_that_do_not_satisfy_are_not_enough() {
    let have = stored(json!({"name": "a", "version": "1.0.0"}));
    refused(&[root(json!({"a": "^2"})), have.clone()]);
    assert_eq!(missing(&[root(json!({"a": "1", "b": "1"})), have]), ["b"]);
}

#[test]
fn hostile_documents_are_refused_and_do_not_crash() {
    let deep = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
    for body in [
        deep.as_str(),
        "",
        "null",
        "[]",
        r#"{"name":"a","versions":[]}"#,
        r#"{"name":"a","versions":{"not-a-version":{}}}"#,
        r#"{"name":5}"#,
    ] {
        let records = [
            root(json!({"a": "1"})),
            ResolveRecord::Document {
                name: "a".into(),
                body: body.as_bytes().to_vec(),
            },
        ];
        refused(&records);
    }
}

/// `deno_npm` reads a field of another type as empty, which the core's check of the lock sees.
#[test]
fn a_field_of_another_type_is_read_as_empty() {
    let body = r#"{"name":"a","versions":{"1.0.0":{"version":"1.0.0","dependencies":5}}}"#;
    lock(&[
        root(json!({"a": "1"})),
        ResolveRecord::Document {
            name: "a".into(),
            body: body.as_bytes().to_vec(),
        },
    ]);
}

#[test]
fn a_root_that_cannot_be_read_is_refused() {
    for text in [
        "",
        "[]",
        r#"{"dependencies": []}"#,
        r#"{"dependencies": {"a": 1}}"#,
    ] {
        refused(&[ResolveRecord::Root(text.as_bytes().to_vec())]);
    }
    refused(&[]);
}
