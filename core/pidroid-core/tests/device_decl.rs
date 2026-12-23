//! Declared device sources, argument kinds, the result contract and the lint (Phase 6a Task 2;
//! design "The declaration", "The result contract", "The lint"; B17, B43, B46; P6–P8, P29,
//! P32; preflight H5, H6, H16).

use std::collections::BTreeMap;

use pidroid_core::broker::capability::Mount;
use pidroid_core::broker::path;
use pidroid_core::device::decl::{
    self, item_of, lint, named_items, sources, templated_path, validate_args, wire, Sources,
};
use pidroid_core::device::kinds::{self, TextRule};
use pidroid_core::device::result::{self, check_reply, strip_excluded, DeviceError};
use serde_json::{json, Value};

const RELEASE: &str = include_str!("../../schema/device-sources.json");
const TEST: &str = include_str!("../../schema/tests/device-sources.test.json");
const TEST_ITEMS: &str = "/device/test-items";

fn json_of(text: &str) -> Value {
    serde_json::from_str(text).expect("JSON")
}

/// The lint's messages for the declarations and schemas after `edit` changed a copy of them:
/// the release file, the test file and the schema files (name → JSON).
fn lint_after(
    edit: impl FnOnce(&mut Value, &mut Value, &mut BTreeMap<String, Value>),
) -> Vec<String> {
    let (mut release, mut test) = (json_of(RELEASE), json_of(TEST));
    let mut schemas: BTreeMap<String, Value> = result::schema_files()
        .into_iter()
        .map(|(name, text)| (name, json_of(&text)))
        .collect();
    edit(&mut release, &mut test, &mut schemas);
    let schemas = schemas
        .into_iter()
        .map(|(name, v)| (name, v.to_string()))
        .collect();
    let s = Sources::parse(&release.to_string(), Some(&test.to_string()), schemas)
        .expect("the edited declarations still parse");
    lint(&s)
}

/// The test source's declaration in the test file.
fn items_source(test: &mut Value) -> &mut Value {
    &mut test["sources"][0]
}

/// The calendar's declaration in the release file.
fn calendar_source(release: &mut Value) -> &mut Value {
    let sources = release["sources"].as_array_mut().unwrap();
    sources
        .iter_mut()
        .find(|s| s["path"] == "/device/calendar")
        .unwrap()
}

#[test]
fn release_and_test_sources_lint_clean() {
    let s = sources();
    assert_eq!(lint(s), Vec::<String>::new());
    let release: Vec<&str> = s.release().map(|src| src.path.as_str()).collect();
    assert_eq!(
        release,
        [
            "/device/share",
            "/device/notify",
            "/device/open",
            "/device/calendar"
        ]
    );
    assert!(
        s.get(TEST_ITEMS).is_some(),
        "test hooks compile the test source in"
    );
    assert!(lint_after(|_, _, _| {}).is_empty());
}

#[test]
fn lint_catches_each_rule() {
    type Edit = Box<dyn FnOnce(&mut Value, &mut Value, &mut BTreeMap<String, Value>)>;
    let cases: Vec<(&str, Edit)> = vec![
        (
            "/device/share share: text argument text has no cap (max or maxBytes)",
            Box::new(|r, _, _| {
                r["sources"][0]["ops"]["share"]["args"]["text"]
                    .as_object_mut()
                    .unwrap()
                    .remove("maxBytes");
            }),
        ),
        (
            "/device/test-items list: a list with no maxRows",
            Box::new(|_, t, _| {
                items_source(t)["ops"]["list"]["result"]["list"]
                    .as_object_mut()
                    .unwrap()
                    .remove("maxRows");
            }),
        ),
        (
            "/device/test-items entry: schema file test-items/missing.json does not exist",
            Box::new(|_, t, _| {
                items_source(t)["ops"]["entry"]["result"]["schema"] = json!("test-items/missing.json");
            }),
        ),
        (
            "result schema test-items/entry.json: $ref \"https://example.com/text.json\" is not a \
             local schema file (no remote or file references)",
            Box::new(|_, _, s| {
                s.get_mut("test-items/entry.json").unwrap()["properties"]["text"] =
                    json!({"$ref": "https://example.com/text.json"});
            }),
        ),
        (
            "result schema test-items/items.json: $ref \"file:///etc/items.json\" is not a local \
             schema file (no remote or file references)",
            Box::new(|_, _, s| {
                s.get_mut("test-items/items.json").unwrap()["properties"]["read"] =
                    json!({"$ref": "file:///etc/items.json"});
            }),
        ),
        (
            "/device/test-items list: test-items/list.json declares no boolean truncated at the top",
            Box::new(|_, _, s| {
                s.get_mut("test-items/list.json").unwrap()["properties"]
                    .as_object_mut()
                    .unwrap()
                    .remove("truncated");
            }),
        ),
        (
            "/device/test-items list: test-items/list.json declares no notes referencing notes.json \
             at the top",
            Box::new(|_, _, s| {
                s.get_mut("test-items/list.json").unwrap()["properties"]["notes"] =
                    json!({"type": "array"});
            }),
        ),
        (
            "/device/test-items list: list.uncoveredCount \"/notAllowed\" is not an integer \
             property at the top of test-items/list.json",
            Box::new(|_, _, s| {
                s.get_mut("test-items/list.json").unwrap()["properties"]["notAllowed"] =
                    json!({"type": "string"});
            }),
        ),
        (
            "/device/test-items list: list.uncoveredCount \"/items/0\" is not an integer property \
             at the top of test-items/list.json",
            Box::new(|_, t, _| {
                items_source(t)["ops"]["list"]["result"]["list"]["uncoveredCount"] =
                    json!("/items/0");
            }),
        ),
        (
            "/device/share share: result.item on an op that is not a path op of a choices source",
            Box::new(|r, _, _| {
                r["sources"][0]["ops"]["share"]["result"]["item"] =
                    json!({"pointer": "/shown", "form": "value"});
            }),
        ),
        (
            "/device/test-items list: result.item on a list result (list.item names each entry's \
             item)",
            Box::new(|_, t, _| {
                items_source(t)["ops"]["list"]["result"]["item"] =
                    json!({"pointer": "/items", "form": "value"});
            }),
        ),
        (
            "/device/test-items entry: result.item \"/nope\" resolves nowhere in \
             test-items/entry.json",
            Box::new(|_, t, _| {
                items_source(t)["ops"]["entry"]["result"]["item"]["pointer"] = json!("/nope");
            }),
        ),
        (
            "/device/test-items list: test-items/list.json does not require truncated and notes",
            Box::new(|_, _, s| {
                let list = s.get_mut("test-items/list.json").unwrap();
                list["required"] = json!(["items", "notAllowed", "truncated"]);
            }),
        ),
        (
            "/device/test-items rows: test-items/rows.json does not require truncated and notes",
            Box::new(|_, _, s| {
                let rows = s.get_mut("test-items/rows.json").unwrap();
                rows["required"] = json!(["rows", "notes"]);
            }),
        ),
        (
            "/device/test-items: choices.label \"/nope\" resolves nowhere in the list's entry schema",
            Box::new(|_, t, _| items_source(t)["choices"]["label"] = json!("/nope")),
        ),
        (
            "/device/test-items: choices.askArg \"nope\" is not a bool argument of list",
            Box::new(|_, t, _| items_source(t)["choices"]["askArg"] = json!("nope")),
        ),
        (
            "/device/test-items: choices.askArg \"ask\" is not a bool argument of list",
            Box::new(|_, t, _| {
                items_source(t)["ops"]["list"]["args"]["ask"] = json!({"kind": "id"});
            }),
        ),
        (
            "/device/test-items rows: choices.askArg \"ask\" is an argument of an op other than \
             choices.op",
            Box::new(|_, t, _| {
                items_source(t)["ops"]["rows"]["args"]["ask"] = json!({"kind": "bool"});
            }),
        ),
        (
            "/device/calendar events: choices.askArg \"askUser\" is an argument of an op other \
             than choices.op",
            Box::new(|r, _, _| {
                calendar_source(r)["ops"]["events"]["args"]["askUser"] = json!({"kind": "bool"});
            }),
        ),
        (
            "/device/calendar: choices.detail \"/pidroid.app:accountName\" resolves nowhere in \
             the list's entry schema",
            Box::new(|_, _, s| {
                s.get_mut("calendar/jmap-calendar.json").unwrap()["properties"]
                    .as_object_mut()
                    .unwrap()
                    .remove("pidroid.app:accountName");
            }),
        ),
        (
            "/device/calendar event: result.item \"/event/calendarIds\" resolves nowhere in \
             calendar/event.json",
            Box::new(|_, _, s| {
                s.get_mut("calendar/jscalendar-event.json").unwrap()["properties"]
                    .as_object_mut()
                    .unwrap()
                    .remove("calendarIds");
            }),
        ),
        (
            "/device/test-items entry: a file result (not built)",
            Box::new(|_, t, _| {
                items_source(t)["ops"]["entry"]["result"] =
                    json!({"kind": "file", "maxBytes": 1024, "mimes": ["text/plain"]});
            }),
        ),
        (
            "/device/test-items items: choices.itemsArg \"items\" is not an items argument of this op",
            Box::new(|_, t, _| {
                let op = &mut items_source(t)["ops"]["items"];
                op["args"].as_object_mut().unwrap().remove("items");
                op["card"]["fields"] = json!([]);
            }),
        ),
        (
            "/device/test-items list: a list of an items source with no item",
            Box::new(|_, t, _| {
                items_source(t)["ops"]["list"]["result"]["list"]
                    .as_object_mut()
                    .unwrap()
                    .remove("item");
            }),
        ),
        (
            "/device/notify post: card field \"nothing\" names no argument or rule",
            Box::new(|r, _, _| {
                r["sources"][1]["ops"]["post"]["card"]["fields"] = json!(["title", "nothing"]);
            }),
        ),
        (
            "/device/test-items entry: a write op (no device.write exists yet)",
            Box::new(|_, t, _| items_source(t)["ops"]["entry"]["verb"] = json!("write")),
        ),
        (
            "/device/test-items entry: notifiesOthers on an op that is not a write",
            Box::new(|_, t, _| items_source(t)["ops"]["entry"]["notifiesOthers"] = json!(true)),
        ),
        (
            "/device/test-items items: lasting: false with a resource other than root",
            Box::new(|_, t, _| items_source(t)["lasting"] = json!(false)),
        ),
        (
            "/device/test-items entry: resource \"/device/test-items/x/{item}/entries/{entry}\" \
             does not start with choices.itemPath \"/device/test-items/{id}\", {id} an id argument",
            Box::new(|_, t, _| {
                items_source(t)["ops"]["entry"]["resource"] =
                    json!({"path": "/device/test-items/x/{item}/entries/{entry}"});
            }),
        ),
        (
            "/device/open open: resource \"/device/openx/{url}\" is not below the source root",
            Box::new(|r, _, _| {
                r["sources"][2]["ops"]["open"]["resource"] = json!({"path": "/device/openx/{url}"});
            }),
        ),
        (
            "/device/test-items entry: resource \"/device/test-items/{item}/entries/{entry}\": \
             {entry} is not a required id argument (or the one uri argument of /device/open)",
            Box::new(|_, t, _| {
                items_source(t)["ops"]["entry"]["args"]["entry"] = json!({"kind": "id"});
            }),
        ),
    ];
    for (expected, edit) in cases {
        let messages = lint_after(edit);
        assert!(
            messages.iter().any(|m| m == expected),
            "expected {expected:?}, got {messages:#?}"
        );
    }
}

/// Preflight H4: the lint's pointers follow local `$ref`s, to another schema file or to a
/// fragment of one, as the calendar's schemas compose; a pointer through a `$ref` that lacks
/// the property still resolves nowhere.
#[test]
fn lint_follows_local_refs() {
    fn entry(s: &BTreeMap<String, Value>) -> Value {
        s["test-items/list.json"]["properties"]["items"]["items"].clone()
    }
    // The entry in its own file, the list's items a reference to it.
    let to_file = lint_after(|_, _, s| {
        let e = entry(s);
        s.insert(
            "test-items/list-entry.json".into(),
            json!({"$schema": "https://json-schema.org/draft/2020-12/schema", "$ref": "#/$defs/row",
                   "$defs": {"row": e}}),
        );
        s.get_mut("test-items/list.json").unwrap()["properties"]["items"]["items"] =
            json!({"$ref": "list-entry.json"});
    });
    assert_eq!(to_file, Vec::<String>::new());
    // The array itself and the top-level fields behind fragment references in the same file.
    let to_fragment = lint_after(|_, _, s| {
        let list = s.get_mut("test-items/list.json").unwrap();
        let items = list["properties"]["items"].clone();
        let truncated = list["properties"]["truncated"].clone();
        list["$defs"] = json!({"items": items, "flag": truncated});
        list["properties"]["items"] = json!({"$ref": "#/$defs/items"});
        list["properties"]["truncated"] = json!({"$ref": "#/$defs/flag"});
    });
    assert_eq!(to_fragment, Vec::<String>::new());
    // A nested pointer through a reference: the entry's `name` lives in a referenced object.
    let nested = lint_after(|_, t, s| {
        let list = s.get_mut("test-items/list.json").unwrap();
        list["$defs"] =
            json!({"names": {"type": "object", "properties": {"name": {"type": "string"}}}});
        list["properties"]["items"]["items"]["properties"]["names"] =
            json!({"$ref": "#/$defs/names"});
        items_source(t)["choices"]["label"] = json!("/names/name");
    });
    assert_eq!(nested, Vec::<String>::new());
    let missing = lint_after(|_, t, s| {
        let list = s.get_mut("test-items/list.json").unwrap();
        list["$defs"] = json!({"names": {"type": "object", "properties": {}}});
        list["properties"]["items"]["items"]["properties"]["names"] =
            json!({"$ref": "#/$defs/names"});
        items_source(t)["choices"]["label"] = json!("/names/name");
    });
    assert_eq!(
        missing,
        [
            "/device/test-items: choices.label \"/names/name\" resolves nowhere in the list's \
             entry schema"
        ]
    );
    // A reference cycle ends.
    let cycle = lint_after(|_, t, s| {
        let list = s.get_mut("test-items/list.json").unwrap();
        list["$defs"] = json!({"a": {"$ref": "#/$defs/b"}, "b": {"$ref": "#/$defs/a"}});
        list["properties"]["items"]["items"]["properties"]["names"] = json!({"$ref": "#/$defs/a"});
        items_source(t)["choices"]["label"] = json!("/names/name");
    });
    assert!(
        cycle
            .iter()
            .any(|m| m.contains("choices.label \"/names/name\" resolves nowhere")),
        "{cycle:#?}"
    );
}

fn test_items() -> &'static decl::Source {
    sources().get(TEST_ITEMS).expect("the test source")
}

fn entry_reply(raw: &str) -> Result<Value, DeviceError> {
    let src = test_items();
    check_reply(&src.ops["entry"], src, raw, None)
}

fn detail(e: DeviceError) -> String {
    match e {
        DeviceError::DeviceError { detail } => detail,
        other => panic!("not device_error: {other:?}"),
    }
}

#[test]
fn result_contract() {
    // 1. Size: at most replyBytes (65 536 for entry).
    let big = json!({"item": "1", "id": "1", "text": "x".repeat(65_536)}).to_string();
    assert_eq!(
        entry_reply(&big).unwrap_err(),
        DeviceError::DeviceError {
            detail: "reply too large".into()
        }
    );
    // 2. JSON.
    assert!(detail(entry_reply("not json").unwrap_err()).starts_with("reply is not JSON"));
    // 5. The schema: the failing schema path is named.
    let missing = detail(entry_reply(r#"{"item":"1","id":"1"}"#).unwrap_err());
    assert!(
        missing.contains("test-items/entry.json") && missing.contains("/required"),
        "{missing}"
    );
    let wrong_type = detail(entry_reply(r#"{"item":"1","id":"1","text":7}"#).unwrap_err());
    assert!(wrong_type.contains("/properties/text/type"), "{wrong_type}");
    // Additional properties and long strings pass unchanged, byte for byte.
    let full =
        json!({"extra": {"nested": [1, "two"]}, "id": "7", "item": "1", "text": "é".repeat(20_000)})
            .to_string();
    assert_eq!(entry_reply(&full).unwrap().to_string(), full);
    // Kotlin's error replies.
    assert_eq!(
        entry_reply(r#"{"error":"permission"}"#).unwrap_err(),
        DeviceError::PermissionOff {
            source: TEST_ITEMS.into(),
            permission: "app.pidroid.permission.TEST_ITEMS".into()
        }
    );
    assert_eq!(
        entry_reply(r#"{"error":"unsupported"}"#).unwrap_err(),
        DeviceError::Unsupported {
            source: TEST_ITEMS.into()
        }
    );
    assert_eq!(detail(entry_reply(r#"{"error":"x"}"#).unwrap_err()), "x");
    let long = json!({ "error": "é".repeat(900) }).to_string();
    assert_eq!(
        detail(entry_reply(&long).unwrap_err()),
        "é".repeat(result::MAX_DETAIL_CHARS)
    );
    assert_eq!(result::MAX_DETAIL_CHARS, 500);
    // H16: a source with no Android permission reports "permission" as a device error.
    let share = sources().get("/device/share").unwrap();
    assert_eq!(
        check_reply(
            &share.ops["share"],
            share,
            r#"{"error":"permission"}"#,
            None
        )
        .unwrap_err(),
        DeviceError::DeviceError {
            detail: "permission".into()
        }
    );
    // 3. Excluded columns go before the schema check.
    let with_secret =
        json!({"item": "1", "id": "7", "text": "t", "secret": "s", "pidroid.app:sync_1": 1});
    assert_eq!(
        entry_reply(&with_secret.to_string()).unwrap(),
        json!({"item": "1", "id": "7", "text": "t"})
    );
}

#[test]
fn exclude_columns() {
    let exclude = ["secret".to_owned(), "sync_*".to_owned()];
    let mut v = json!({
        "secret": 1, "sync_1": 2, "pidroid.app:sync_2": 3, "syncing": 4, "my_secret": 5,
        "nested": {"secret": 1, "sync_1": 2, "pidroid.app:sync_2": 3, "syncing": 4, "my_secret": 5},
        "rows": [{"secret": 1, "pidroid.app:sync_2": 3, "syncing": 4, "my_secret": 5}],
        "other.vendor:secret": 6
    });
    strip_excluded(&mut v, &exclude);
    assert_eq!(
        v,
        json!({
            "syncing": 4, "my_secret": 5,
            "nested": {"syncing": 4, "my_secret": 5},
            "rows": [{"syncing": 4, "my_secret": 5}],
            "other.vendor:secret": 6
        })
    );
}

/// `e`'s code. The match is exhaustive, so a new variant fails to compile until it is listed in
/// [`error_codes_serialize`].
fn variant(e: &DeviceError) -> &'static str {
    match e {
        DeviceError::CapabilityRequired { .. } => "capability_required",
        DeviceError::CapabilityDenied { .. } => "capability_denied",
        DeviceError::NoneAllowed { .. } => "none_allowed",
        DeviceError::PermissionOff { .. } => "permission_off",
        DeviceError::RateLimited { .. } => "rate_limited",
        DeviceError::InvalidArgs { .. } => "invalid_args",
        DeviceError::Unsupported { .. } => "unsupported",
        DeviceError::DeviceError { .. } => "device_error",
    }
}

#[test]
fn error_codes_serialize() {
    let s = |v: &str| v.to_owned();
    let cases = [
        (
            DeviceError::CapabilityRequired {
                verb: s("call"),
                path: s("/device/share"),
            },
            json!({"code": "capability_required", "verb": "call", "path": "/device/share"}),
        ),
        (
            DeviceError::CapabilityDenied {
                verb: s("read"),
                path: s("/device/test-items/2"),
            },
            json!({"code": "capability_denied", "verb": "read", "path": "/device/test-items/2"}),
        ),
        (
            DeviceError::NoneAllowed {
                items: vec![s("2"), s("3")],
            },
            json!({"code": "none_allowed", "items": ["2", "3"]}),
        ),
        (
            DeviceError::PermissionOff {
                source: s(TEST_ITEMS),
                permission: s("app.pidroid.permission.TEST_ITEMS"),
            },
            json!({"code": "permission_off", "source": TEST_ITEMS,
                   "permission": "app.pidroid.permission.TEST_ITEMS"}),
        ),
        (
            DeviceError::RateLimited {
                source: s("/device/notify"),
                retry_after_ms: 1_000,
            },
            json!({"code": "rate_limited", "source": "/device/notify", "retryAfterMs": 1000}),
        ),
        (
            DeviceError::InvalidArgs {
                arg: s("op"),
                rule: s("verb"),
            },
            json!({"code": "invalid_args", "arg": "op", "rule": "verb"}),
        ),
        (
            DeviceError::Unsupported {
                source: s(TEST_ITEMS),
            },
            json!({"code": "unsupported", "source": TEST_ITEMS}),
        ),
        (
            DeviceError::DeviceError { detail: s("x") },
            json!({"code": "device_error", "detail": "x"}),
        ),
    ];
    // H8: every variant is listed above once, and each serializes valid against error.json, the
    // error branch of the generated tool schemas; a missing field or an unknown code does not.
    let listed: Vec<&'static str> = cases.iter().map(|(e, _)| variant(e)).collect();
    assert_eq!(
        listed,
        [
            "capability_required",
            "capability_denied",
            "none_allowed",
            "permission_off",
            "rate_limited",
            "invalid_args",
            "unsupported",
            "device_error"
        ]
    );
    let schema = result::validator("error.json").unwrap();
    for (e, expected) in &cases {
        assert!(
            schema.is_valid(&serde_json::to_value(e).unwrap()),
            "{expected}"
        );
        for field in expected.as_object().unwrap().keys() {
            let mut missing = expected.clone();
            missing.as_object_mut().unwrap().remove(field);
            assert!(!schema.is_valid(&missing), "{expected} without {field}");
        }
    }
    assert!(!schema.is_valid(&json!({"code": "something_new"})));
    assert!(schema.is_valid(&json!({"code": "device_error", "detail": "x", "extra": 1})));
    for (e, expected) in cases {
        assert_eq!(serde_json::to_value(&e).unwrap(), expected);
        let text = e.to_host_error();
        let body = text.strip_prefix("DeviceError ").expect("the P29 prefix");
        assert_eq!(json_of(body), expected);
        assert_eq!(serde_json::from_value::<DeviceError>(expected).unwrap(), e);
    }
}

#[test]
fn kinds_at_their_edges() {
    // `when`: the date and offset forms.
    for ok in [
        "2026-12-08",
        "2026-12-08T09:00",
        "2026-12-08T09:00:30",
        "2026-12-08T09:00Z",
        "2026-12-08T09:00+01:00",
        "2026-12-08T09:00-18:00",
    ] {
        assert!(kinds::parse_when(ok).is_ok(), "{ok}");
    }
    for bad in [
        "2026-02-30",
        "2026-12-08 09:00",
        "2026-12-08T09:00:30.5Z",
        "2026-12-08t09:00",
        "2026-12-08T09:00z",
        "2026-12-08T09:00+19:00",
        "2026-12-08T09:00+0100",
        "2026-12-08Z",
        "+2026-12-08",
        "２026-12-08",
        "",
    ] {
        assert!(kinds::parse_when(bad).is_err(), "{bad}");
    }
    // `range`: dates inclusive, date-times exclusive, one form; 366 days at most.
    let range = |f: &str, t: &str| kinds::check_range(f, t, 366);
    assert!(range("2026-12-10", "2026-12-10").is_ok());
    assert!(range("2026-12-11", "2026-12-10").is_err());
    assert!(range("2026-01-01", "2027-01-01").is_ok());
    assert!(range("2026-01-01", "2027-01-02").is_err());
    assert!(range("2026-12-10T09:00", "2026-12-10T09:00").is_err());
    assert!(range("2026-12-10", "2026-12-11T00:00").is_err());
    assert!(range("2026-12-10T00:00", "2026-12-11T00:00Z").is_err());
    // 366 days exactly, then 366 days and 1 hour, across two offsets (measured in instants).
    assert!(range("2027-03-13T00:00-08:00", "2028-03-13T01:00-07:00").is_ok());
    assert!(range("2027-03-13T00:00-08:00", "2028-03-13T02:00-07:00").is_err());
    // `id`: 19 digits fit, 20 do not; no leading zero.
    assert!(kinds::decimal_id("9223372036854775807").is_ok());
    assert!(kinds::decimal_id("9223372036854775808").is_err());
    assert!(kinds::decimal_id("12345678901234567890").is_err());
    assert!(kinds::decimal_id("0").is_ok());
    assert!(kinds::decimal_id("07").is_err());
    assert!(kinds::decimal_id("2a").is_err());
    assert!(kinds::decimal_id("").is_err());
    // `int`.
    assert_eq!(kinds::check_int(&json!(200), 1, 200), Ok(200));
    for bad in [json!(0), json!(201), json!(-1), json!(1.5), json!("5")] {
        assert!(kinds::check_int(&bad, 1, 200).is_err(), "{bad}");
    }
    // `items`: 1 to max decimal ids.
    assert_eq!(
        kinds::check_items(&json!(["1", "2", "3"]), 3),
        Ok(vec!["1".to_owned(), "2".to_owned(), "3".to_owned()])
    );
    for bad in [
        json!(["1", "2", "3", "4"]),
        json!([]),
        json!([2]),
        json!(["-1"]),
        json!("2"),
    ] {
        assert!(kinds::check_items(&bad, 3).is_err(), "{bad}");
    }
    // `text`: min, max, maxBytes, cardSafe, cardTitle.
    let rule = |min, max, max_bytes, card_safe, card_title| TextRule {
        min,
        max,
        max_bytes,
        card_safe,
        card_title,
    };
    let query = rule(1, Some(200), None, true, false);
    assert!(kinds::check_text(&"é".repeat(200), query).is_ok());
    assert!(kinds::check_text(&"a".repeat(201), query).is_err());
    assert!(kinds::check_text("", query).is_err());
    assert!(kinds::check_text("  ", query).is_err());
    assert!(kinds::check_text("a\u{202E}b", query).is_err());
    assert!(kinds::check_text("a\nb", query).is_err());
    let bytes = rule(0, None, Some(4), false, false);
    assert!(kinds::check_text("éé", bytes).is_ok());
    assert!(kinds::check_text("ééa", bytes).is_err());
    let title = rule(0, Some(100), None, false, true);
    assert!(kinds::check_text("a\nb", title).is_ok());
    assert!(kinds::check_text("a\u{202E}b", title).is_err());
    assert!(kinds::check_text("PiDroi", title).is_ok());
    assert!(kinds::check_text("PIDROID!", title).is_err());
    assert!(kinds::check_text("  PiDroid says", title).is_err());
    // `uri`: absolute, at most max bytes, an http(s) URL in its parsed form.
    assert!(kinds::check_uri("https://a.example/x", 8192).is_ok());
    assert!(kinds::check_uri("mailto:a@b", 8192).is_ok());
    assert!(kinds::check_uri("/relative/x", 8192).is_err());
    assert!(kinds::check_uri("x/y", 8192).is_err());
    let long = format!(
        "https://a.example/{}",
        "x".repeat(8192 - "https://a.example/".len())
    );
    assert!(kinds::check_uri(&long, 8192).is_ok());
    assert!(kinds::check_uri(&format!("{long}x"), 8192).is_err());
    assert!(kinds::check_uri("HTTPS://A.example:443/x", 8192).is_err());
    assert!(kinds::check_uri("https://a.example", 8192).is_err());
    // `vfsFile`: inside the mounts, not a mount itself, normalized.
    let mounts = [Mount::Files, Mount::Workspace, Mount::Inbox];
    assert!(kinds::check_vfs_file("/files/a.txt", &mounts).is_ok());
    assert!(kinds::check_vfs_file("/shared/t/a.txt", &mounts).is_err());
    assert!(kinds::check_vfs_file("/extensions/a.js", &mounts).is_err());
    assert!(kinds::check_vfs_file("/files", &mounts).is_err());
    assert!(kinds::check_vfs_file("/files/./a", &mounts).is_err());
    // Card text.
    assert_eq!(kinds::card_title("a\nb"), Some("a b".to_owned()));
    assert_eq!(kinds::card_title("a\u{202E}b"), None);
    assert_eq!(kinds::one_line("a\u{202E}\tb"), "a b");
    assert_eq!(kinds::cut("abcd", 3), "ab…");
}

/// `validate_args` on `source` with `op` added: whether it accepts `args`.
fn accepts(source: &str, op: &str, mut args: Value) -> bool {
    args["op"] = json!(op);
    validate_args(sources().get(source).unwrap(), &args).is_ok()
}

/// A notification's `tap` names the task it signals and the nonce it signals under; it needs the
/// conversation the tap opens.
#[test]
fn notify_tap_kind() {
    let notify = |tap: Value, conversation: bool| {
        let mut a = json!({"title": "t", "text": "x", "tap": tap});
        if conversation {
            a["conversationId"] = json!("12");
        }
        accepts("/device/notify", "post", a)
    };
    let key = "0123456789abcdef";
    assert!(notify(json!({"taskId": "42", "key": key}), true));
    assert!(notify(
        json!({"taskId": "42", "key": "A-_".repeat(21) + "A"}),
        true
    ));
    // The key: 16-64 characters of [A-Za-z0-9_-].
    assert!(!notify(json!({"taskId": "42", "key": "01234567"}), true));
    assert!(!notify(
        json!({"taskId": "42", "key": "a".repeat(65)}),
        true
    ));
    assert!(!notify(
        json!({"taskId": "42", "key": "0123456789ab/def"}),
        true
    ));
    assert!(!notify(
        json!({"taskId": "42", "key": "0123456789abcde "}),
        true
    ));
    // The task: a canonical decimal id.
    assert!(!notify(json!({"taskId": "x", "key": key}), true));
    assert!(!notify(json!({"taskId": "042", "key": key}), true));
    assert!(!notify(json!({"taskId": 42, "key": key}), true));
    assert!(notify(
        json!({"taskId": "9007199254740991", "key": key}),
        true
    ));
    assert!(!notify(
        json!({"taskId": "9007199254740992", "key": key}),
        true
    ));
    // Exactly those two fields.
    assert!(!notify(json!({"taskId": "42"}), true));
    assert!(!notify(
        json!({"taskId": "42", "key": key, "extra": 1}),
        true
    ));
    assert!(!notify(json!("0123456789abcdef"), true));
    // A tap opens a conversation.
    assert!(!notify(json!({"taskId": "42", "key": key}), false));
}

#[test]
fn share_notify_open_rules_unchanged() {
    // Every case of device.rs's `validate_rules` lib test, through the declarations.
    let share = |a: Value| accepts("/device/share", "share", a);
    assert!(share(json!({"path": "/files/a.txt"})));
    assert!(share(json!({"path": "/workspace/d/a"})));
    assert!(share(json!({"path": "/inbox/x"})));
    assert!(!share(json!({"path": "/files/a", "text": "x"})));
    assert!(!share(json!({"path": "/files/a", "title": "x"})));
    assert!(!share(json!({"path": "/files/./a"})));
    assert!(!share(json!({})));
    assert!(!share(json!({"text": "x", "title": "t".repeat(101)})));
    assert!(share(json!({"text": "x", "title": "a\nb"})));
    let notify = |a: Value| accepts("/device/notify", "post", a);
    assert!(notify(json!({"title": "PiDroi", "text": ""})));
    assert!(!notify(json!({"title": "PIDROID!", "text": ""})));
    assert!(notify(
        json!({"title": "é", "text": "x", "conversationId": "12"})
    ));
    assert!(!notify(
        json!({"title": "é", "text": "x", "conversationId": "c_1-A"})
    ));
    assert!(!notify(json!({"title": "t", "text": 1})));
    let open = |a: Value| accepts("/device/open", "open", a);
    for url in [
        "https://a.example/x",
        "mailto:a@b",
        "tel:1",
        "geo:0,0",
        "intent://x#Intent;end",
    ] {
        assert!(open(json!({ "url": url })), "{url}");
    }
    for url in [
        "x/y",
        " https://a.example/",
        "https://a.example/\u{202E}",
        "https://bank.example@evil.example/",
        "http://u:p@a.example/",
    ] {
        assert!(!open(json!({ "url": url })), "{url}");
    }
    assert!(!open(
        json!({ "url": format!("https://a.example/{}", "x".repeat(8 * 1024)) })
    ));
    assert!(!open(json!({})));
    assert!(!open(json!({"url": "tel:1", "x": 1})));
    // The op itself, and what a refusal names (invalid_args {arg, rule}).
    let notify_src = sources().get("/device/notify").unwrap();
    let err = |args: Value| validate_args(notify_src, &args).unwrap_err();
    let e = err(json!({"title": "t", "text": "x"}));
    assert_eq!((e.arg.as_str(), e.rule.as_str()), ("op", "required"));
    let e = err(json!({"op": "notify.post", "title": "t", "text": "x"}));
    assert_eq!((e.arg.as_str(), e.rule.as_str()), ("op", "op"));
    let e = err(json!({"op": "post", "title": "t", "text": "x", "extra": 1}));
    assert_eq!((e.arg.as_str(), e.rule.as_str()), ("extra", "unknown"));
    let e = err(json!({"op": "post", "text": "x"}));
    assert_eq!((e.arg.as_str(), e.rule.as_str()), ("title", "required"));
    let e = err(json!({"op": "post", "title": "PiDroid", "text": "x"}));
    assert_eq!((e.arg.as_str(), e.rule.as_str()), ("title", "text"));
    assert_eq!(
        DeviceError::from(e),
        DeviceError::InvalidArgs {
            arg: "title".into(),
            rule: "text".into()
        }
    );
    let share_src = sources().get("/device/share").unwrap();
    let e = validate_args(
        share_src,
        &json!({"op": "share", "path": "/files/a", "title": "x"}),
    )
    .unwrap_err();
    assert_eq!((e.arg.as_str(), e.rule.as_str()), ("title", "together"));
    let (name, op) =
        validate_args(notify_src, &json!({"op": "post", "title": "t", "text": ""})).unwrap();
    assert_eq!(name, "post");
    assert_eq!(op.card.line, "post a notification");
}

/// `templated_path` of `op` on `source` with validated `args`.
fn filled(source: &str, args: Value) -> Option<String> {
    let src = sources().get(source).unwrap();
    let (_, op) = validate_args(src, &args).unwrap();
    templated_path(src, op, &args)
        .unwrap()
        .map(|p| p.as_str().to_owned())
}

#[test]
fn templated_paths() {
    // Task 1's deviceOpen vectors.
    for (url, expected) in [
        (
            "https://www.example.com/p?q",
            "/device/open/https/com.example.www/p",
        ),
        (
            "https://example.com:8443/a//b#f",
            "/device/open/https:8443/com.example/a//b",
        ),
        (
            "mailto:a@b.c?subject=x y",
            "/device/open/mailto/a%40b.c%3Fsubject%3Dx%20y",
        ),
    ] {
        assert_eq!(
            filled("/device/open", json!({"op": "open", "url": url})).as_deref(),
            Some(expected)
        );
        assert_eq!(path::device_open(url).unwrap().as_str(), expected);
    }
    // Root and items resources name no template.
    assert_eq!(
        filled(
            "/device/notify",
            json!({"op": "post", "title": "t", "text": "x"})
        ),
        None
    );
    assert_eq!(
        filled(TEST_ITEMS, json!({"op": "items", "items": ["2"]})),
        None
    );
    // The test source's entry, under its item.
    let entry = json!({"op": "entry", "item": "2", "entry": "7"});
    assert_eq!(
        filled(TEST_ITEMS, entry.clone()).as_deref(),
        Some("/device/test-items/2/entries/7")
    );
    let src = test_items();
    let p = path::parse("/device/test-items/2/entries/7").unwrap();
    assert_eq!(item_of(src, &p).as_deref(), Some("2"));
    assert_eq!(
        item_of(src, &path::parse("/device/test-items/2").unwrap()).as_deref(),
        Some("2")
    );
    assert_eq!(
        item_of(src, &path::parse("/device/test-items").unwrap()),
        None
    );
    assert_eq!(item_of(src, &path::parse("/device/notify").unwrap()), None);
    // The items a request names.
    assert_eq!(
        named_items(src, &src.ops["entry"], &entry),
        Some(vec!["2".to_owned()])
    );
    let items = json!({"op": "items", "items": ["3", "4"]});
    assert_eq!(
        named_items(src, &src.ops["items"], &items),
        Some(vec!["3".to_owned(), "4".to_owned()])
    );
    assert_eq!(
        named_items(src, &src.ops["items"], &json!({"op": "items"})),
        None
    );
    assert_eq!(
        named_items(src, &src.ops["list"], &json!({"op": "list"})),
        None
    );
    // `items` over its max, an entry id that is not decimal.
    assert!(!accepts(
        TEST_ITEMS,
        "items",
        json!({"items": ["1", "2", "3", "4"]})
    ));
    assert!(!accepts(
        TEST_ITEMS,
        "entry",
        json!({"item": "../x", "entry": "7"})
    ));
}

/// An optional property written as `null` reads as absent.
#[test]
fn null_optional_properties_read_as_absent() {
    let mut release = json_of(RELEASE);
    let source = &mut release["sources"][0];
    source["androidPermission"] = Value::Null;
    source["ratePerHour"] = Value::Null;
    let w: wire::DeviceSources = serde_json::from_value(release).expect("null is accepted");
    assert!(w.sources[0].android_permission.is_none());
    assert!(w.sources[0].rate_per_hour.is_none());
}

#[test]
fn schema_round_trip() {
    for text in [RELEASE, TEST] {
        let original = json_of(text);
        let w: wire::DeviceSources = serde_json::from_str(text).expect("the wire types read it");
        assert_eq!(serde_json::to_value(&w).unwrap(), original);
    }
    for (name, text) in result::schema_files() {
        assert_eq!(
            json_of(&text)["$schema"],
            "https://json-schema.org/draft/2020-12/schema",
            "{name}"
        );
        result::validator(&name).unwrap_or_else(|e| panic!("{name}: {e}"));
    }
    // H6: shown.json keeps its two values and allows other properties.
    let shown = result::validator("shown.json").unwrap();
    assert!(shown.is_valid(&json!({"shown": "activity"})));
    assert!(shown.is_valid(&json!({"shown": "notification"})));
    assert!(!shown.is_valid(&json!({"shown": "x"})));
    assert!(!shown.is_valid(&json!({})));
    assert!(shown.is_valid(&json!({"shown": "activity", "extra": 1})));
    let share = sources().get("/device/share").unwrap();
    let extra = json!({"extra": 1, "shown": "activity"}).to_string();
    assert_eq!(
        check_reply(&share.ops["share"], share, &extra, None)
            .unwrap()
            .to_string(),
        extra
    );
    // A list result references the shared notes schema.
    let list = result::validator("test-items/list.json").unwrap();
    assert!(
        list.is_valid(&json!({"items": [], "notAllowed": 0, "truncated": false,
                                  "notes": [{"kind": "gone", "items": ["5"]}]}))
    );
    assert!(
        !list.is_valid(&json!({"items": [], "notAllowed": 0, "truncated": false,
                                   "notes": [{"kind": "gone"}]}))
    );
    assert!(result::validator("nope.json").is_err());
}
