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
    stored_as(&name, &version, package_json.to_string().into_bytes())
}

/// A package on the phone stored as `name` `version`, whatever its `package.json` says.
fn stored_as(name: &str, version: &str, package_json: Vec<u8>) -> ResolveRecord {
    ResolveRecord::Stored {
        name: name.into(),
        version: version.into(),
        integrity: format!("sha512-{name}-{version}"),
        package_json,
    }
}

fn shared(name: &str, version: &str) -> ResolveRecord {
    ResolveRecord::Shared {
        name: name.into(),
        version: version.into(),
    }
}

/// The package on the phone that is `document`'s `version` of `name`.
fn held(name: &str, version: &str) -> ResolveRecord {
    ResolveRecord::Held {
        integrity: format!("sha512-{name}-{version}"),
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
        Resolved::Refused(why) | Resolved::Unmet { why, .. } => why,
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

/// The place Node takes `name` from for the package at `from` (`""`: the root).
fn found_from(lock: &Value, from: &str, name: &str) -> Option<String> {
    let mut at = from.to_string();
    loop {
        let place = if at.is_empty() {
            format!("node_modules/{name}")
        } else {
            format!("{at}/node_modules/{name}")
        };
        if lock["packages"].get(&place).is_some() {
            return Some(place);
        }
        if at.is_empty() {
            return None;
        }
        at.truncate(at.rfind("/node_modules/").unwrap_or(0));
    }
}

/// Every entry's place with its version, and every dependency of every entry found from its place
/// at a version of its major.
fn places(lock: &Value) -> Vec<String> {
    let packages = lock["packages"].as_object().unwrap();
    for (place, entry) in packages {
        for field in ["dependencies", "optionalDependencies", "peerDependencies"] {
            let Some(wanted) = entry[field].as_object() else {
                continue;
            };
            for (name, range) in wanted {
                let found = found_from(lock, place, name)
                    .unwrap_or_else(|| panic!("{place} does not find {name}"));
                let version = packages[&found]["version"].as_str().unwrap();
                let major = range.as_str().unwrap().trim_start_matches('^');
                assert!(
                    version.split('.').next() == major.split('.').next(),
                    "{place} finds {name} {version}, not {range}"
                );
            }
        }
    }
    packages
        .iter()
        .filter(|(place, _)| !place.is_empty())
        .map(|(place, entry)| format!("{place} {}", entry["version"].as_str().unwrap()))
        .collect()
}

fn needs(dependencies: Value) -> Value {
    json!({"dependencies": dependencies})
}

#[test]
fn a_range_takes_its_highest_version_whatever_latest_says() {
    let lock = lock(&[
        root(json!({"a": "^1"})),
        document(
            "a",
            &[
                ("1.0.0", json!({})),
                ("1.4.0", json!({})),
                ("2.0.0", json!({})),
            ],
        ),
    ]);
    assert_eq!(places(&lock), ["node_modules/a 1.4.0"]);
}

#[test]
fn an_entry_says_what_the_registry_said() {
    let lock = lock(&[
        root(json!({"short": "npm:a@^1", "react": "^18"})),
        shared("react", "18.3.1"),
        document(
            "a",
            &[(
                "1.0.0",
                json!({
                    "dependencies": {"b": "^1"},
                    "peerDependencies": {"react": "^18"},
                    "peerDependenciesMeta": {"react": {"optional": true}},
                    "hasInstallScript": true,
                }),
            )],
        ),
        document("b", &[("1.0.0", json!({}))]),
    ]);
    assert_eq!(
        lock["packages"]["node_modules/short"],
        json!({
            "name": "a",
            "version": "1.0.0",
            "resolved": "https://registry.npmjs.org/a/-/a-1.0.0.tgz",
            "integrity": "sha512-a-1.0.0",
            "dependencies": {"b": "^1"},
            "peerDependencies": {"react": "^18"},
            "peerDependenciesMeta": {"react": {"optional": true}},
            "hasInstallScript": true,
        })
    );
    // The shared package has no entry, and the root's maps are the `package.json`'s.
    assert!(lock["packages"].get("node_modules/react").is_none());
    assert_eq!(
        lock["packages"][""]["dependencies"],
        json!({"short": "npm:a@^1", "react": "^18"})
    );
}

#[test]
fn a_version_that_differs_is_nested_under_who_asks_for_it() {
    let lock = lock(&[
        root(json!({"a": "^1", "c": "^1"})),
        document("a", &[("1.0.0", needs(json!({"c": "^2"})))]),
        document("c", &[("1.0.0", json!({})), ("2.0.0", json!({}))]),
    ]);
    assert_eq!(
        places(&lock),
        [
            "node_modules/a 1.0.0",
            "node_modules/a/node_modules/c 2.0.0",
            "node_modules/c 1.0.0",
        ]
    );
}

#[test]
fn a_peer_is_the_copy_its_dependents_parent_sees() {
    let lock = lock(&[
        root(json!({"host": "^1", "p": "^1"})),
        document(
            "host",
            &[("1.0.0", needs(json!({"plugin": "^1", "p": "^2"})))],
        ),
        document(
            "plugin",
            &[("1.0.0", json!({"peerDependencies": {"p": "^2"}}))],
        ),
        document("p", &[("1.0.0", json!({})), ("2.0.0", json!({}))]),
    ]);
    let plugin = found_from(&lock, "node_modules/host", "plugin").unwrap();
    let p = found_from(&lock, &plugin, "p").unwrap();
    assert_eq!(lock["packages"][&p]["version"], "2.0.0");
    // The one copy its host has, not a second of the same version.
    assert_eq!(Some(p), found_from(&lock, "node_modules/host", "p"));
    assert_eq!(places(&lock).len(), 4);
}

/// The package between the host and the plugin needs the peer only through the plugin.
#[test]
fn a_peer_needed_from_further_down_is_the_same_copy() {
    let lock = lock(&[
        root(json!({"host": "^1", "p": "^1"})),
        document("host", &[("1.0.0", needs(json!({"mid": "^1", "p": "^2"})))]),
        document("mid", &[("1.0.0", needs(json!({"plugin": "^1"})))]),
        document(
            "plugin",
            &[("1.0.0", json!({"peerDependencies": {"p": "^2"}}))],
        ),
        document("p", &[("1.0.0", json!({})), ("2.0.0", json!({}))]),
    ]);
    let mid = found_from(&lock, "node_modules/host", "mid").unwrap();
    let plugin = found_from(&lock, &mid, "plugin").unwrap();
    let p = found_from(&lock, &plugin, "p");
    assert_eq!(p, found_from(&lock, "node_modules/host", "p"));
    assert_eq!(places(&lock).len(), 5);
}

/// The copy of `plugin` at the top sees the top's `p`, and `deep` needs one of its own: reusing that
/// copy would give `deep` a second `p` through it.
#[test]
fn a_placed_copy_that_sees_another_copy_of_its_peer_is_not_reused() {
    let dependencies = json!({"deep": "^1", "n": "^1", "p": "^2", "plugin": "^1"});
    let documents = [
        document(
            "deep",
            &[
                ("1.0.0", json!({})),
                ("2.0.0", needs(json!({"plugin": "^1", "p": "^2"}))),
            ],
        ),
        document("n", &[("1.0.0", needs(json!({"deep": "^2", "p": "^1"})))]),
        document("p", &[("1.0.0", json!({})), ("2.0.0", json!({}))]),
        document(
            "plugin",
            &[("1.0.0", json!({"peerDependencies": {"p": "^2"}}))],
        ),
    ];
    let first = lock(&[&[root(dependencies.clone())], documents.as_slice()].concat());
    // And from that lock again.
    let second = again(&first.to_string(), dependencies, &documents);
    for lock in [first, second] {
        let deep = found_from(&lock, "node_modules/n", "deep").unwrap();
        let plugin = found_from(&lock, &deep, "plugin").unwrap();
        assert_eq!(
            found_from(&lock, &plugin, "p"),
            found_from(&lock, &deep, "p"),
            "{:?}",
            places(&lock)
        );
    }
}

#[test]
fn a_cycle_that_a_tree_can_hold_ends() {
    let lock = lock(&[
        root(json!({"a": "^1"})),
        document("a", &[("1.0.0", needs(json!({"b": "^1"})))]),
        document("b", &[("1.0.0", needs(json!({"a": "^1"})))]),
    ]);
    assert_eq!(
        places(&lock),
        ["node_modules/a 1.0.0", "node_modules/b 1.0.0"]
    );
}

/// Two versions of each of two packages that need each other in turn nest without end: npm's
/// layout has no links to close the circle with.
#[test]
fn a_cycle_that_no_tree_can_hold_is_refused() {
    let why = refused(&[
        root(json!({"a": "^1"})),
        document(
            "a",
            &[
                ("1.0.0", needs(json!({"b": "^1"}))),
                ("2.0.0", needs(json!({"b": "^2"}))),
            ],
        ),
        document(
            "b",
            &[
                ("1.0.0", needs(json!({"a": "^2"}))),
                ("2.0.0", needs(json!({"a": "^1"}))),
            ],
        ),
    ]);
    assert!(why.contains("depend on each other"), "{why}");
}

#[test]
fn what_only_an_optional_dependency_reaches_is_optional() {
    let lock = lock(&[
        root(json!({"a": "^1"})),
        document(
            "a",
            &[(
                "1.0.0",
                json!({"dependencies": {"both": "^1"}, "optionalDependencies": {"native": "^1"}}),
            )],
        ),
        document(
            "native",
            &[(
                "1.0.0",
                json!({"os": ["linux"], "cpu": ["arm64"], "dependencies": {"only": "^1", "both": "^1"}}),
            )],
        ),
        document("only", &[("1.0.0", json!({}))]),
        document("both", &[("1.0.0", json!({}))]),
    ]);
    let entry = |name: &str| lock["packages"][format!("node_modules/{name}")].clone();
    assert_eq!(entry("native")["optional"], true);
    assert_eq!(entry("native")["os"], json!(["linux"]));
    assert_eq!(entry("native")["cpu"], json!(["arm64"]));
    assert_eq!(entry("only")["optional"], true);
    assert!(entry("both").get("optional").is_none());
    assert!(entry("a").get("optional").is_none());
}

#[test]
fn the_lock_is_indented_with_its_keys_sorted() {
    let Resolved::Lock(text) = resolve(&[
        root(json!({"z": "1", "a": "1"})),
        document("z", &[("1.0.0", json!({}))]),
        document("a", &[("1.0.0", json!({}))]),
    ]) else {
        panic!("no lock")
    };
    assert!(text.starts_with("{\n  \"lockfileVersion\": 3,"), "{text}");
    let at = |place: &str| text.find(place).unwrap();
    assert!(at("\"node_modules/a\"") < at("\"node_modules/z\""));
    assert!(at("\"integrity\"") < at("\"resolved\""));
}

#[test]
fn a_stored_package_keeps_that_it_has_an_install_script() {
    let lock = lock(&[
        root(json!({"a": "1"})),
        stored(json!({"name": "a", "version": "1.0.0", "scripts": {"postinstall": "x"}})),
    ]);
    let entry = &lock["packages"]["node_modules/a"];
    assert_eq!(entry["hasInstallScript"], true);
    assert_eq!(entry["integrity"], "sha512-a-1.0.0");
    assert_eq!(
        entry["resolved"],
        "https://registry.npmjs.org/a/-/a-1.0.0.tgz"
    );
}

/// The lock of `dependencies` over `documents`, starting from `previous`.
fn again(previous: &str, dependencies: Value, documents: &[ResolveRecord]) -> Value {
    let mut records = vec![
        root(dependencies),
        ResolveRecord::Previous(previous.as_bytes().to_vec()),
    ];
    records.extend_from_slice(documents);
    lock(&records)
}

/// A lock of `a` 1.0.0 (which needs `c` 1.0.0), made when nothing newer was there.
fn locked_at_the_first_versions() -> String {
    let Resolved::Lock(text) = resolve(&[
        root(json!({"a": "^1"})),
        document("a", &[("1.0.0", needs(json!({"c": "^1"})))]),
        document("c", &[("1.0.0", json!({}))]),
    ]) else {
        panic!("no lock")
    };
    text
}

/// The same registry later, with a newer `a` and `c`, and a `b`.
fn later() -> Vec<ResolveRecord> {
    vec![
        document(
            "a",
            &[
                ("1.0.0", needs(json!({"c": "^1"}))),
                ("1.1.0", needs(json!({"c": "^1"}))),
            ],
        ),
        document("b", &[("1.0.0", needs(json!({"c": "^1"})))]),
        document("c", &[("1.0.0", json!({})), ("1.2.0", json!({}))]),
    ]
}

#[test]
fn a_new_dependency_leaves_the_locked_versions() {
    let lock = again(
        &locked_at_the_first_versions(),
        json!({"a": "^1", "b": "^1"}),
        &later(),
    );
    assert_eq!(
        places(&lock),
        [
            "node_modules/a 1.0.0",
            "node_modules/b 1.0.0",
            "node_modules/c 1.0.0",
        ]
    );
}

#[test]
fn a_raised_range_moves_its_package() {
    let lock = again(
        &locked_at_the_first_versions(),
        json!({"a": "^1.1"}),
        &later(),
    );
    assert_eq!(lock["packages"]["node_modules/a"]["version"], "1.1.0");
}

#[test]
fn a_removed_dependency_leaves_no_entry() {
    let lock = again(
        &locked_at_the_first_versions(),
        json!({"b": "^1"}),
        &later(),
    );
    assert!(lock["packages"].get("node_modules/a").is_none());
    assert_eq!(lock["packages"][""]["dependencies"], json!({"b": "^1"}));
}

#[test]
fn a_locked_package_with_no_document_is_missing() {
    let records = [
        root(json!({"a": "^1"})),
        ResolveRecord::Previous(locked_at_the_first_versions().into_bytes()),
    ];
    assert_eq!(missing(&records), ["a", "c"]);
}

#[test]
fn a_shared_package_in_a_locked_entry_keeps_the_lock() {
    let records = [
        root(json!({"a": "^1"})),
        shared("react", "18.3.1"),
        document(
            "a",
            &[("1.0.0", json!({"peerDependencies": {"react": "^18"}}))],
        ),
    ];
    let Resolved::Lock(previous) = resolve(&records) else {
        panic!("no lock")
    };
    let mut later = vec![ResolveRecord::Previous(previous.into_bytes())];
    later.push(records[0].clone());
    later.push(records[1].clone());
    later.push(document(
        "a",
        &[
            ("1.0.0", json!({"peerDependencies": {"react": "^18"}})),
            ("1.1.0", json!({})),
        ],
    ));
    let lock = lock(&later);
    assert_eq!(lock["packages"]["node_modules/a"]["version"], "1.0.0");
}

/// A lock that cannot be read, or names what is no longer there, is as none.
#[test]
fn a_previous_lock_that_gives_nothing_is_left_aside() {
    let without = lock(&[&[root(json!({"a": "^1"}))], later().as_slice()].concat());
    let gone = locked_at_the_first_versions().replace("\"1.0.0\"", "\"0.9.0\"");
    for previous in [
        "",
        "[]",
        "{}",
        r#"{"packages": {"": 1}}"#,
        r#"{"packages": {"": {"dependencies": {"a": "^1"}}, "node_modules/a": 5}}"#,
        r#"{"packages": {"": {"dependencies": {"a": "^1"}}, "node_modules/a": {"version": "x"}}}"#,
        gone.as_str(),
    ] {
        assert_eq!(
            again(previous, json!({"a": "^1"}), &later()),
            without,
            "{previous}"
        );
    }
}

/// The version of `yaml` a lock for `range` holds, with `versions` listed and `held` on the phone.
fn yaml_of(range: &str, versions: &[&str], on_phone: &[ResolveRecord]) -> String {
    let versions: Vec<(&str, Value)> = versions.iter().map(|v| (*v, json!({}))).collect();
    let mut records = vec![root(json!({"yaml": range})), document("yaml", &versions)];
    records.extend_from_slice(on_phone);
    let lock = lock(&records);
    lock["packages"]["node_modules/yaml"]["version"]
        .as_str()
        .unwrap()
        .to_string()
}

#[test]
fn a_held_version_that_satisfies_is_taken_before_a_newer_one() {
    let listed = ["1.0.0", "2.9.1", "2.10.0"];
    assert_eq!(yaml_of("^2", &listed, &[held("yaml", "2.9.1")]), "2.9.1");
    let two = [held("yaml", "2.9.1"), held("yaml", "2.10.0")];
    assert_eq!(yaml_of("^2", &listed, &two), "2.10.0");
    assert_eq!(yaml_of("^2", &listed, &[held("yaml", "1.0.0")]), "2.10.0");
    assert_eq!(yaml_of("^2", &listed, &[held("yaml", "9.9.9")]), "2.10.0");
}

/// A range takes no prerelease it does not name, held or not.
#[test]
fn a_held_prerelease_is_not_preferred() {
    let listed = ["2.0.0", "2.1.0-rc.1"];
    assert_eq!(
        yaml_of("^2", &listed, &[held("yaml", "2.1.0-rc.1")]),
        "2.0.0"
    );
}

/// The preference reaches the packages below the root's own.
#[test]
fn a_held_version_is_preferred_below_the_root_too() {
    let records = [
        root(json!({"a": "1"})),
        document("a", &[("1.0.0", json!({"dependencies": {"b": "^1"}}))]),
        document("b", &[("1.0.0", json!({})), ("1.1.0", json!({}))]),
        held("b", "1.0.0"),
    ];
    assert_eq!(
        lock(&records)["packages"]["node_modules/b"]["version"],
        "1.0.0"
    );
}

/// A locked version is kept before one that is merely on the phone, also for a new dependent of
/// that package.
#[test]
fn a_locked_version_is_kept_before_a_held_one() {
    let listed = [("1.0.0", json!({})), ("1.1.0", json!({}))];
    let first = lock(&[root(json!({"b": "^1"})), document("b", &listed[..1])]);
    let records = [
        root(json!({"b": "^1", "a": "1"})),
        ResolveRecord::Previous(first.to_string().into_bytes()),
        document("a", &[("1.0.0", json!({"dependencies": {"b": "^1"}}))]),
        document("b", &listed),
        held("b", "1.1.0"),
    ];
    let next = lock(&records);
    assert_eq!(next["packages"]["node_modules/b"]["version"], "1.0.0");
    assert!(next["packages"]
        .get("node_modules/a/node_modules/b")
        .is_none());
}

/// A range raised past what the lock holds takes what is on the phone.
#[test]
fn a_raised_range_takes_a_held_version() {
    let listed = [
        ("1.0.0", json!({})),
        ("2.0.0", json!({})),
        ("2.1.0", json!({})),
    ];
    let first = lock(&[root(json!({"b": "^1"})), document("b", &listed[..1])]);
    let records = [
        root(json!({"b": "^2"})),
        ResolveRecord::Previous(first.to_string().into_bytes()),
        document("b", &listed),
        held("b", "2.0.0"),
    ];
    assert_eq!(
        lock(&records)["packages"]["node_modules/b"]["version"],
        "2.0.0"
    );
}

/// The places of the lock's entries.
fn entries(lock: &Value) -> Vec<String> {
    lock["packages"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect()
}

/// A `package.json` entry of `ws`, whose peer `bufferutil` may be left out.
fn optional_peer() -> Value {
    json!({
        "peerDependencies": {"bufferutil": "^4"},
        "peerDependenciesMeta": {"bufferutil": {"optional": true}},
    })
}

#[test]
fn an_optional_peer_there_is_none_of_is_left_out() {
    let mut ws = optional_peer();
    ws["name"] = json!("ws");
    ws["version"] = json!("8.0.0");
    let records = [
        root(json!({"ws": "^8"})),
        stored(ws),
        not_found("bufferutil"),
    ];
    assert_eq!(entries(&lock(&records)), ["", "node_modules/ws"]);
    // As a root peer too.
    let records = [package_json(optional_peer()), not_found("bufferutil")];
    assert_eq!(entries(&lock(&records)), [""]);
}

#[test]
fn an_optional_dependency_there_is_none_of_is_left_out() {
    let records = [
        root(json!({"chokidar": "^3"})),
        stored(json!({
            "name": "chokidar",
            "version": "3.0.0",
            "optionalDependencies": {"fsevents": "~2"},
        })),
        not_found("fsevents"),
    ];
    let lock_of = lock(&records);
    assert_eq!(entries(&lock_of), ["", "node_modules/chokidar"]);
    // The entry still says what its package declares.
    assert_eq!(
        lock_of["packages"]["node_modules/chokidar"]["optionalDependencies"],
        json!({"fsevents": "~2"})
    );
    // As the registry lists it, and asked for by the root itself.
    let records = [
        package_json(json!({
            "dependencies": {"a": "^1"},
            "optionalDependencies": {"gone": "^1"},
        })),
        document(
            "a",
            &[(
                "1.0.0",
                json!({"dependencies": {"x": "^1"}, "optionalDependencies": {"x": "^1"}}),
            )],
        ),
        not_found("gone"),
        not_found("x"),
    ];
    assert_eq!(entries(&lock(&records)), ["", "node_modules/a"]);
}

#[test]
fn a_required_dependency_there_is_none_of_is_named() {
    let records = [
        root(json!({"a": "^1"})),
        document("a", &[("1.0.0", needs(json!({"gone": "^1"})))]),
        not_found("gone"),
    ];
    match resolve(&records) {
        Resolved::Unmet { package, why } => {
            assert_eq!(package, "gone");
            assert!(why.contains("gone is not on npm"), "{why}");
        }
        other => panic!("{other:?}"),
    }
}

/// A previous lock that holds an optional package there is none of now still gives its versions.
#[test]
fn a_previous_lock_keeps_its_versions_without_its_optional_package() {
    let a = |version: &str| {
        (
            version.to_string(),
            json!({"optionalDependencies": {"fsevents": "~2"}}),
        )
    };
    let previous = match resolve(&[
        root(json!({"a": "^1"})),
        document("a", &[("1.0.0", a("1.0.0").1)]),
        document("fsevents", &[("2.0.0", json!({"os": ["darwin"]}))]),
    ]) {
        Resolved::Lock(text) => text,
        other => panic!("{other:?}"),
    };
    let stored_a = |version: &str| {
        stored(json!({
            "name": "a",
            "version": version,
            "optionalDependencies": {"fsevents": "~2"},
        }))
    };
    let records = [
        root(json!({"a": "^1"})),
        ResolveRecord::Previous(previous.into_bytes()),
        stored_a("1.0.0"),
        stored_a("1.1.0"),
        not_found("fsevents"),
    ];
    let locked = lock(&records);
    assert_eq!(entries(&locked), ["", "node_modules/a"]);
    assert_eq!(locked["packages"]["node_modules/a"]["version"], "1.0.0");
}

#[test]
fn a_stored_package_is_the_one_it_was_stored_as() {
    let claim = json!({"name": "other", "version": "9.9.9"});
    let records = [
        root(json!({"lib": "^1"})),
        stored_as("lib", "1.0.0", claim.to_string().into_bytes()),
    ];
    assert_eq!(places(&lock(&records)), ["node_modules/lib 1.0.0"]);
}

#[test]
fn a_byte_order_mark_is_not_part_of_a_package_json() {
    let text = json!({"dependencies": {"dep": "^1"}}).to_string();
    let records = [
        root(json!({"lib": "^1"})),
        stored_as(
            "lib",
            "1.0.0",
            [&b"\xef\xbb\xbf"[..], text.as_bytes()].concat(),
        ),
        stored(json!({"name": "dep", "version": "1.0.0"})),
    ];
    assert_eq!(
        places(&lock(&records)),
        ["node_modules/dep 1.0.0", "node_modules/lib 1.0.0"]
    );
}

fn optional(dependencies: Value) -> Value {
    json!({"optionalDependencies": dependencies})
}

#[test]
fn an_optional_dependency_no_version_satisfies_is_left_out() {
    let records = [
        package_json(json!({
            "dependencies": {"a": "^1"},
            "optionalDependencies": {"old": "^9"},
        })),
        document("a", &[("1.0.0", optional(json!({"old": "^2"})))]),
        document("old", &[("1.0.0", json!({}))]),
    ];
    assert_eq!(entries(&lock(&records)), ["", "node_modules/a"]);
}

/// Nothing that only a left-out optional dependency reaches stays.
#[test]
fn an_optional_dependency_that_lacks_a_dependency_is_left_out_with_what_it_alone_needs() {
    for (lacked, record) in [
        ("gone", not_found("gone")),
        ("old", document("old", &[("1.0.0", json!({}))])),
    ] {
        let mut deeper = serde_json::Map::new();
        deeper.insert(lacked.into(), "^2".into());
        let records = [
            package_json(json!({
                "dependencies": {"a": "^1"},
                "optionalDependencies": {"opt": "^1"},
            })),
            document(
                "a",
                &[(
                    "1.0.0",
                    json!({"dependencies": {"both": "^1"}, "optionalDependencies": {"opt": "^1"}}),
                )],
            ),
            document(
                "opt",
                &[("1.0.0", needs(json!({"both": "^1", "mid": "^1"})))],
            ),
            // The circle back to `opt` ends.
            document(
                "mid",
                &[(
                    "1.0.0",
                    json!({"dependencies": {"opt": "^1"}, "peerDependencies": deeper}),
                )],
            ),
            document("both", &[("1.0.0", json!({}))]),
            record,
        ];
        let lock = lock(&records);
        assert_eq!(
            entries(&lock),
            ["", "node_modules/a", "node_modules/both"],
            "{lacked}"
        );
        assert!(lock["packages"]["node_modules/both"]
            .get("optional")
            .is_none());
    }
}

/// A version on the phone is taken from a list of its own, which is judged the same.
#[test]
fn a_version_on_the_phone_loses_its_uninstallable_optional_dependency() {
    let records = [
        root(json!({"a": "^1"})),
        document("a", &[("1.0.0", optional(json!({"old": "^2"})))]),
        document("old", &[("1.0.0", json!({}))]),
        held("a", "1.0.0"),
    ];
    assert_eq!(entries(&lock(&records)), ["", "node_modules/a"]);
}

/// Each level of the tree is asked for before an optional dependency is judged.
#[test]
fn what_an_optional_dependency_needs_is_asked_for() {
    let records = [
        package_json(json!({"optionalDependencies": {"opt": "^1"}})),
        document("opt", &[("1.0.0", needs(json!({"deep": "^1"})))]),
    ];
    assert_eq!(missing(&records), ["deep"]);
}

#[test]
fn a_required_path_to_what_cannot_be_had_still_fails() {
    let records = [
        package_json(json!({
            "dependencies": {"a": "^1"},
            "optionalDependencies": {"opt": "^1"},
        })),
        document("a", &[("1.0.0", needs(json!({"opt": "^1"})))]),
        document("opt", &[("1.0.0", needs(json!({"old": "^2"})))]),
        document("old", &[("1.0.0", json!({}))]),
    ];
    assert!(refused(&records).contains("old"));
}

/// `node_modules` at the top would give the root another version than it asks for.
#[test]
fn another_version_of_a_left_out_root_dependency_stays_below_its_dependent() {
    let records = [
        package_json(json!({
            "dependencies": {"a": "^1"},
            "optionalDependencies": {"c": "^9"},
        })),
        document("a", &[("1.0.0", needs(json!({"c": "^1"})))]),
        document("c", &[("1.0.0", json!({}))]),
    ];
    assert_eq!(
        entries(&lock(&records)),
        ["", "node_modules/a", "node_modules/a/node_modules/c"]
    );
}

/// Stored packages are not all of a name's versions: the registry may have one that does.
#[test]
fn stored_packages_alone_do_not_rule_out_a_nested_optional_dependency() {
    let records = [
        root(json!({"a": "^1"})),
        stored(json!({"name": "a", "version": "1.0.0", "optionalDependencies": {"old": "^2"}})),
        stored(json!({"name": "old", "version": "1.0.0"})),
    ];
    match resolve(&records) {
        Resolved::Unmet { package, .. } => assert_eq!(package, "old"),
        other => panic!("{other:?}"),
    }
    // The root's own is left out, which the core sees in the lock.
    let records = [
        package_json(json!({"optionalDependencies": {"old": "^2"}})),
        stored(json!({"name": "old", "version": "1.0.0"})),
    ];
    assert_eq!(entries(&lock(&records)), [""]);
}
