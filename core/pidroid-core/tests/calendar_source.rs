//! The calendar source (Phase 6b Task 3; design "The calendar source"; B26–B29, B40, B41, B44;
//! P9, P12, P16, P28, P31; preflight H1, H4, H11, H17): `/device/calendar` declared in
//! `core/schema/device-sources.json` with JSCalendar and JMAP schemas, run on the generic rails
//! against a `RecordingDevice` that answers like Kotlin. Its calendars are 2 (`Work`), 5
//! (`Personal`) and 7 (`Team`, hidden).

use crate::common;

use common::{spec, test_config, within};

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use pidroid_core::agent::{Agent, AgentError};
use pidroid_core::broker::capability::Mode;
use pidroid_core::broker::card::{card_details, grant_sentence};
use pidroid_core::broker::path::{self, Match, Verb};
use pidroid_core::broker::{ApprovalId, Grant, GrantScope, ManualClock, PendingApproval};
use pidroid_core::device::decl::{lint, sources};
use pidroid_core::device::result::{self, DeviceError, ANOTHER_ITEM};
use pidroid_core::device::RecordingDevice;
use pidroid_core::policy::NoticeKind;
use pidroid_core::runtime::Message;
use serde_json::{json, Value};
use test_support::ScriptedServer;

/// 2026-11-27 12:00 UTC.
const NOON: u64 = 1_795_780_800_000;
const SOURCE: &str = "/device/calendar";
const MAPPED: &str = include_str!("../../schema/tests/device/calendar/fixtures/mapped.json");

/// A JMAP `Calendar` as Kotlin maps it: `myRights` from an owner's access level.
fn calendar(id: &str, name: &str, account: &str, visible: bool) -> Value {
    json!({
        "id": id, "name": name, "color": "#1e88e5", "isVisible": visible, "isSubscribed": true,
        "isDefault": id == "2", "timeZone": "Europe/Berlin",
        "myRights": {
            "mayReadFreeBusy": true, "mayReadItems": true, "mayWriteAll": true,
            "mayWriteOwn": true, "mayUpdatePrivate": true, "mayRSVP": true, "mayShare": true,
            "mayDelete": true,
        },
        "pidroid.app:accountName": account,
        "pidroid.app:account_type": "com.example.sync",
    })
}

fn calendars() -> Vec<Value> {
    vec![
        calendar("2", "Work", "work@example.com", true),
        calendar("5", "Personal", "home@example.com", true),
        calendar("7", "Team", "work@example.com", false),
    ]
}

/// A JSCalendar `Event` `id` in calendar `cal`.
fn event(id: &str, cal: &str) -> Value {
    json!({
        "@type": "Event", "id": id, "uid": format!("event-{id}@example.com"),
        "calendarIds": {cal: true}, "title": format!("Event {id}"),
        "start": "2027-01-07T09:00:00", "timeZone": "Europe/Berlin", "duration": "PT1H",
        "utcStart": "2027-01-07T08:00:00Z", "utcEnd": "2027-01-07T09:00:00Z",
    })
}

/// Kotlin's calendar source: `list` lists [`calendars`]; `events` and `search` answer one
/// event per calendar named; `event` answers the event asked for, in the calendar asked for.
fn kotlin(op: &str, args: &Value) -> String {
    match op {
        "list" => json!({"calendars": calendars(), "truncated": false, "notes": []}),
        "events" | "search" => {
            let events: Vec<Value> = args["calendars"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(|cal| event(&format!("1{cal}"), cal))
                .collect();
            json!({"events": events, "truncated": false, "notes": []})
        }
        "event" => json!({"event": event(
            args["eventId"].as_str().unwrap(),
            args["calendarId"].as_str().unwrap(),
        )}),
        _ => json!({"error": "unsupported"}),
    }
    .to_string()
}

/// A started agent whose device answers `/device/calendar` with `reply`, on a manual clock,
/// with Always grants on calendars `granted`.
async fn agent_with(
    dir: &Path,
    model: &ScriptedServer,
    granted: &[&str],
    reply: impl Fn(&str, &Value) -> String + Send + Sync + 'static,
) -> (Agent, Arc<RecordingDevice>, Arc<ManualClock>) {
    let device = Arc::new(RecordingDevice::default().with_source(SOURCE, reply));
    let clock = Arc::new(ManualClock::new(NOON));
    let mut cfg = test_config(dir, &model.origin());
    cfg.device = Some(device.clone());
    cfg.clock = clock.clone();
    let agent = within("start", async {
        loop {
            match Agent::start(cfg.clone()).await {
                Err(AgentError::DataDirLocked) => {
                    tokio::time::sleep(Duration::from_millis(20)).await
                }
                res => return res.unwrap(),
            }
        }
    })
    .await;
    for id in granted {
        agent
            .grants()
            .set(spec(
                Verb::Read,
                path::parse(&format!("{SOURCE}/{id}")).unwrap(),
                Mode::Allow,
                GrantScope::Always,
            ))
            .unwrap();
    }
    (agent, device, clock)
}

/// A read through the generic flow, for tool call lease token `call`.
async fn read(agent: &Agent, call: Option<&str>, args: Value) -> Result<Value, DeviceError> {
    agent
        .debug_device_host()
        .await
        .run_for_test(Verb::Read, call, SOURCE, args)
        .await
}

/// The gate for tool call `task` of tool `tool` with `requests`.
async fn gate(agent: &Agent, task: &str, tool: &str, requests: Value) -> Value {
    let args = json!({"taskId": task, "tool": tool, "requests": requests});
    let out = agent
        .debug_host_call("broker_check", Message::json(args.to_string()))
        .await
        .unwrap();
    serde_json::from_str(&out.json).unwrap()
}

fn request(args: Value) -> Value {
    json!({"verb": "read", "path": SOURCE, "args": args})
}

fn asked(v: &Value) -> ApprovalId {
    assert_eq!(v["verdict"], "ask", "{v}");
    ApprovalId(v["approvalId"].as_str().unwrap().to_owned())
}

fn lease(v: &Value) -> String {
    assert_eq!(v["verdict"], "allow", "{v}");
    v["lease"].as_str().unwrap().to_owned()
}

fn pending(agent: &Agent) -> Vec<PendingApproval> {
    agent.approvals().pending().unwrap()
}

/// The one pending card.
async fn one_card(agent: &Agent) -> PendingApproval {
    within("a card", async {
        loop {
            let p = pending(agent);
            if let Some(card) = p.first() {
                assert_eq!(p.len(), 1, "{p:?}");
                return card.clone();
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
}

/// The picker's option ids and titles, and its default.
fn options(card: &PendingApproval) -> (Vec<(String, String)>, Value) {
    let picker = card.picker.as_ref().expect("a picker card");
    let items = &picker.schema["properties"]["items"];
    let opts = items["items"]["anyOf"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| {
            (
                o["const"].as_str().unwrap().to_owned(),
                o["title"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    (opts, items["default"].clone())
}

async fn pick(agent: &Agent, id: &ApprovalId, ids: &[&str]) {
    let ids: Vec<String> = ids.iter().map(|s| s.to_string()).collect();
    agent
        .approvals()
        .answer_picked(id, GrantScope::Always, &ids)
        .await
        .unwrap();
}

/// The grants under `/device/calendar`, oldest first.
fn calendar_grants(agent: &Agent) -> Vec<Grant> {
    agent
        .grants()
        .list()
        .unwrap()
        .into_iter()
        .filter(|g| g.path.as_str().starts_with(SOURCE))
        .collect()
}

fn calls(device: &RecordingDevice) -> Vec<(String, Value)> {
    device
        .calls
        .lock()
        .unwrap()
        .iter()
        .map(|(_, op, args)| (op.clone(), args.clone()))
        .collect()
}

fn day(cals: &[&str]) -> Value {
    json!({"op": "events", "from": "2027-01-07", "to": "2027-01-07", "calendars": cals})
}

async fn close(agent: Agent) {
    within("close", agent.close()).await.unwrap();
}

/// The release declaration and its schemas lint clean, and the calendar is declared as Values
/// says: `askUser` is the `askArg` of `list` (Task 2's lint accepts it there only).
#[test]
fn calendar_lints_clean() {
    let s = sources();
    assert_eq!(lint(s), Vec::<String>::new());
    let src = s.get(SOURCE).expect("the calendar is declared");
    assert!(s.release().any(|r| r.path == SOURCE));
    assert_eq!(src.title, "Calendar");
    let c = src.choices.as_ref().unwrap();
    assert_eq!(
        (c.op.as_str(), c.items_arg.as_str(), c.ask_arg.as_deref()),
        ("list", "calendars", Some("askUser"))
    );
    let ops: Vec<&str> = src.ops.keys().map(String::as_str).collect();
    assert_eq!(ops, ["event", "events", "list", "search"]);
}

/// Preflight H17: `mapped.json` is one line of sorted, compact JSON naming the fixtures; each
/// `Event` is valid against `jscalendar-event.json` (and as an `events` and an `event` result),
/// each calendar against `jmap-calendar.json` (and as a `list` result).
#[test]
fn calendar_fixtures_validate() {
    let mapped: Value = serde_json::from_str(MAPPED).unwrap();
    assert_eq!(
        serde_json::to_string(&mapped).unwrap(),
        MAPPED,
        "JsonOut text"
    );
    let names: Vec<&str> = mapped
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        names,
        [
            "all_day",
            "calendar_freebusy",
            "calendar_owner",
            "end_time_zone",
            "exception_occurrence",
            "extended_properties",
            "no_uid",
            "performer_attendee",
            "private_confidential",
            "sms_and_default_reminders",
            "tentative_availability",
            "timed_berlin",
            "unparseable_rule",
            "weekly_occurrence",
        ]
    );
    for (name, v) in mapped.as_object().unwrap() {
        let valid = |schema: &str, v: &Value| {
            let errors: Vec<String> = result::validator(schema)
                .unwrap()
                .iter_errors(v)
                .map(|e| format!("{} at {}", e, e.instance_path().as_str()))
                .collect();
            assert!(errors.is_empty(), "{name} against {schema}: {errors:?}");
        };
        if v["@type"] == "Event" {
            valid("calendar/jscalendar-event.json", v);
            valid(
                "calendar/events.json",
                &json!({"events": [v], "truncated": false, "notes": []}),
            );
            valid("calendar/event.json", &json!({"event": v}));
        } else {
            valid("calendar/jmap-calendar.json", v);
            valid(
                "calendar/list.json",
                &json!({"calendars": [v], "notAllowed": 0, "truncated": false, "notes": []}),
            );
        }
    }
}

/// P16 (RFC 8984 §4.3.1, §4.3.2): an occurrence carries `recurrenceIdTimeZone` and none of
/// `recurrenceRules`, `excludedRecurrenceRules`, `recurrenceOverrides`; the typed properties
/// refuse the wrong type.
#[test]
fn event_schema_enforces_rfc8984() {
    let mapped: Value = serde_json::from_str(MAPPED).unwrap();
    let occurrence = &mapped["weekly_occurrence"];
    let single = &mapped["timed_berlin"];
    let schema = result::validator("calendar/jscalendar-event.json").unwrap();
    let rule = json!([{"@type": "RecurrenceRule", "frequency": "weekly"}]);
    let with = |base: &Value, key: &str, v: Value| {
        let mut e = base.clone();
        e[key] = v;
        e
    };
    let without = |base: &Value, key: &str| {
        let mut e = base.clone();
        e.as_object_mut().unwrap().remove(key);
        e
    };
    let refused = [
        with(occurrence, "recurrenceRules", rule.clone()),
        with(occurrence, "excludedRecurrenceRules", rule.clone()),
        with(occurrence, "recurrenceOverrides", json!({})),
        without(occurrence, "recurrenceIdTimeZone"),
        without(occurrence, "pidroid.app:seriesRecurrenceRules"),
        with(single, "recurrenceIdTimeZone", json!("Europe/Berlin")),
        without(single, "uid"),
        without(single, "start"),
        with(single, "@type", json!("Task")),
        with(single, "start", json!("2027-01-07T09:00:00Z")),
        with(single, "utcStart", json!("2027-01-07T08:00:00")),
        with(single, "duration", json!("1 hour")),
        with(single, "calendarIds", json!({"2": false})),
        with(single, "status", json!("maybe")),
        with(single, "privacy", json!("confidential")),
        with(
            single,
            "recurrenceRules",
            json!([{"@type": "RecurrenceRule", "frequency": "fortnightly"}]),
        ),
        with(
            single,
            "alerts",
            json!({"1": {"@type": "Alert", "trigger": {"@type": "OffsetTrigger"}}}),
        ),
        with(
            single,
            "participants",
            json!({"1": {"@type": "Participant", "name": "No roles"}}),
        ),
        with(
            single,
            "alerts",
            json!({"1": {"@type": "Alert", "trigger": {"@type": "AbsoluteTrigger",
                                                       "when": "2027-01-07T08:00:00"}}}),
        ),
    ];
    for e in &refused {
        assert!(!schema.is_valid(e), "{e}");
    }
    // A series may carry its rules and overrides; an occurrence may carry a null zone.
    assert!(schema.is_valid(&with(single, "recurrenceRules", rule)));
    assert!(schema.is_valid(&with(
        single,
        "recurrenceOverrides",
        json!({"2027-01-28T09:30:00": {"excluded": true}})
    )));
    assert!(schema.is_valid(&with(occurrence, "recurrenceIdTimeZone", Value::Null)));
    // An occurrence of a series of RDATEs only carries its dates; one whose rule the parser
    // cannot read carries the text (the unparseable_rule fixture).
    let mut dates_only = without(occurrence, "pidroid.app:seriesRecurrenceRules");
    dates_only["pidroid.app:seriesRecurrenceDates"] = json!(["2027-01-30T09:30:00"]);
    assert!(schema.is_valid(&dates_only));
    assert!(schema.is_valid(&mapped["unparseable_rule"]));
    assert!(schema.is_valid(&with(
        single,
        "alerts",
        json!({"1": {"@type": "Alert", "trigger": {"@type": "AbsoluteTrigger",
                                                   "when": "2027-01-07T08:00:00Z"}}})
    )));
    let calendar = result::validator("calendar/jmap-calendar.json").unwrap();
    let mut no_rights = mapped["calendar_owner"].clone();
    no_rights["myRights"]
        .as_object_mut()
        .unwrap()
        .remove("mayDelete");
    assert!(!calendar.is_valid(&no_rights));
    assert!(!calendar.is_valid(&without(&mapped["calendar_owner"], "name")));
}

/// `list` is a directory read: with calendar 2 allowed it returns calendar 2 and counts the two
/// others in `notAllowed`, with no card; Kotlin is given no ids.
#[tokio::test]
async fn list_only_allowed_with_count() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (agent, device, _) = agent_with(dir.path(), &model, &["2"], kotlin).await;
    let out = read(&agent, None, json!({"op": "list"})).await.unwrap();
    assert_eq!(
        out,
        json!({"calendars": [calendars()[0]], "notAllowed": 2, "truncated": false, "notes": []})
    );
    assert!(pending(&agent).is_empty());
    assert_eq!(calls(&device), vec![("list".to_string(), json!({}))]);
    close(agent).await;
}

/// A date-time with no offset reaches Kotlin as an instant in the clock's zone, across a DST
/// change; dates, offsets and the zone's own fall-back hour are left or resolved as documented.
#[tokio::test]
async fn local_bounds_reach_kotlin_in_the_phones_zone() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (agent, device, clock) = agent_with(dir.path(), &model, &["2"], kotlin).await;
    clock.set_zone("America/New_York");
    let events =
        |from: &str, to: &str| json!({"op": "events", "from": from, "to": to, "calendars": ["2"]});
    // Across the 2027-03-14 spring-forward: 01:30 is EST, 03:30 is EDT (only 1 hour apart).
    read(&agent, None, events("2027-03-14T01:30", "2027-03-14T03:30"))
        .await
        .unwrap();
    // Offsets and dates are not touched.
    read(
        &agent,
        None,
        events("2027-03-14T01:30:00Z", "2027-03-14T03:30:00+01:00"),
    )
    .await
    .unwrap();
    read(&agent, None, events("2027-03-14", "2027-03-15"))
        .await
        .unwrap();
    let sent: Vec<(Value, Value)> = calls(&device)
        .into_iter()
        .map(|(_, a)| (a["from"].clone(), a["to"].clone()))
        .collect();
    assert_eq!(
        sent,
        vec![
            (
                json!("2027-03-14T01:30:00-05:00"),
                json!("2027-03-14T03:30:00-04:00")
            ),
            (
                json!("2027-03-14T01:30:00Z"),
                json!("2027-03-14T03:30:00+01:00")
            ),
            (json!("2027-03-14"), json!("2027-03-15")),
        ]
    );
    close(agent).await;
}

/// A local range whose resolved instants are not in order is refused before Kotlin is called:
/// across the spring-forward gap (02:30 runs at 03:30, after 03:00), and a range of 366 wall-clock
/// days that is an hour longer in instants because it crosses the fall-back change.
#[tokio::test]
async fn local_range_is_checked_on_resolved_instants() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (agent, device, clock) = agent_with(dir.path(), &model, &["2"], kotlin).await;
    clock.set_zone("America/New_York");
    for (from, to) in [
        ("2027-03-14T02:30", "2027-03-14T03:00"),
        ("2027-11-06T12:00", "2028-11-06T12:00"),
    ] {
        let args = json!({"op": "events", "from": from, "to": to, "calendars": ["2"]});
        let err = read(&agent, None, args).await.unwrap_err();
        assert!(
            matches!(&err, DeviceError::InvalidArgs { arg, rule } if arg == "from" && rule == "range"),
            "{from}..{to}: {err:?}"
        );
    }
    // Inside the repeated hour a range reads forward: 01:15 and 01:45 both take their first occurrence.
    read(
        &agent,
        None,
        json!({"op": "events", "from": "2027-11-07T01:15", "to": "2027-11-07T01:45", "calendars": ["2"]}),
    )
    .await
    .unwrap();
    assert_eq!(calls(&device).len(), 1);
    close(agent).await;
}

/// No grant: `events` on 2 and 5 files the picker `Calendars it may read`, each option
/// `<name> · <account>`; picking 2 lets the call run with Kotlin given only 2, and the grant is
/// labelled `Work`.
#[tokio::test]
async fn events_picker_then_intersection() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (agent, device, _) = agent_with(dir.path(), &model, &[], kotlin).await;
    let req = request(day(&["2", "5"]));
    let id = asked(&gate(&agent, "t1", "calendar_events", json!([req])).await);
    let card = one_card(&agent).await;
    assert_eq!(card.picker.as_ref().unwrap().title, "Calendars it may read");
    let (opts, default) = options(&card);
    assert_eq!(
        opts,
        [
            ("2", "Work · work@example.com"),
            ("5", "Personal · home@example.com"),
            ("7", "Team · work@example.com"),
        ]
        .map(|(a, b)| (a.to_string(), b.to_string()))
    );
    assert_eq!(default, json!(["2", "5"]));
    pick(&agent, &id, &["2"]).await;
    let grants = calendar_grants(&agent);
    assert_eq!(grants.len(), 1, "{grants:?}");
    assert_eq!(
        (
            grants[0].path.as_str(),
            grants[0].matching,
            grants[0].label.as_deref()
        ),
        ("/device/calendar/2", Match::Prefix, Some("Work"))
    );
    let token = lease(&gate(&agent, "t1", "calendar_events", json!([req])).await);
    let out = read(&agent, Some(&token), day(&["2", "5"])).await.unwrap();
    assert_eq!(
        out,
        json!({"events": [event("12", "2")], "truncated": false, "notes": []})
    );
    assert_eq!(
        calls(&device),
        vec![
            ("list".to_string(), json!({})),
            (
                "events".to_string(),
                json!({"from": "2027-01-07", "to": "2027-01-07", "calendars": ["2"]})
            ),
        ]
    );
    assert!(pending(&agent).is_empty());
    close(agent).await;
}

/// An event with every mapped property, vendor properties, an unknown property, a 20 000
/// character description, 300 participants, alerts and extended properties comes back
/// unchanged (design Testing 6b; B27).
#[tokio::test]
async fn full_pass_through() {
    let mapped: Value = serde_json::from_str(MAPPED).unwrap();
    let mut big = mapped["performer_attendee"].clone();
    big["calendarIds"] = json!({"2": true});
    big["description"] = json!("d".repeat(20_000));
    big["x-extra"] = json!({"nested": [1, 2, {"k": "v"}]});
    big["alerts"] = mapped["sms_and_default_reminders"]["alerts"].clone();
    big["pidroid.app:extendedProperties"] =
        mapped["extended_properties"]["pidroid.app:extendedProperties"].clone();
    big["recurrenceId"] = json!("2027-01-12T19:00:00");
    big["recurrenceIdTimeZone"] = json!("Europe/Berlin");
    big["pidroid.app:seriesRecurrenceRules"] =
        mapped["weekly_occurrence"]["pidroid.app:seriesRecurrenceRules"].clone();
    big["pidroid.app:seriesExcludedDates"] =
        mapped["weekly_occurrence"]["pidroid.app:seriesExcludedDates"].clone();
    big["pidroid.app:seriesRecurrenceDates"] = json!(["2027-01-30T19:00:00"]);
    big["baseEventId"] = json!("109");
    big["id"] = json!("109:1799776800000");
    big["locations"] = mapped["end_time_zone"]["locations"].clone();
    big["privacy"] = mapped["private_confidential"]["privacy"].clone();
    big["pidroid.app:accessLevel"] = json!(1);
    big["status"] = json!("tentative");
    big["pidroid.app:availability"] = json!(2);
    big["showWithoutTime"] = json!(false);
    for (k, v) in mapped["extended_properties"].as_object().unwrap() {
        if k.starts_with("pidroid.app:") {
            big[k] = v.clone();
        }
    }
    for k in ["pidroid.app:original_id", "pidroid.app:originalAllDay"] {
        big[k] = mapped["exception_occurrence"][k].clone();
    }
    let participants = big["participants"].as_object_mut().unwrap();
    for i in 0..300 {
        participants.insert(
            format!("p{i}"),
            json!({"@type": "Participant", "name": format!("Guest {i}"),
                   "email": format!("guest{i}@example.com"), "roles": {"attendee": true},
                   "participationStatus": "needs-action", "pidroid.app:attendeeType": 1}),
        );
    }
    let reply = json!({"event": big}).to_string();
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let sent = reply.clone();
    let (agent, _, _) = agent_with(dir.path(), &model, &["2"], move |_, _| sent.clone()).await;
    let out = read(
        &agent,
        None,
        json!({"op": "event", "calendarId": "2", "eventId": "109",
               "begin": "2027-01-12T18:00:00Z"}),
    )
    .await
    .unwrap();
    assert_eq!(out, serde_json::from_str::<Value>(&reply).unwrap());
    close(agent).await;
}

/// B40: excluded columns go at any depth, plain or vendor-prefixed (`*` names by prefix, the
/// others exactly); look-alikes stay.
#[tokio::test]
async fn excluded_columns_dropped() {
    let mut sent = event("9", "2");
    sent["cal_sync1"] = json!("x");
    sent["pidroid.app:sync_data3"] = json!("token");
    sent["deleted"] = json!(0);
    sent["deletedAt"] = json!(5);
    sent["dirtyish"] = json!(1);
    sent["participants"] = json!({"1": {"@type": "Participant", "roles": {"attendee": true},
                                        "dirty": 1, "pidroid.app:_sync_id": "s", "name": "A"}});
    let mut kept = event("9", "2");
    kept["deletedAt"] = json!(5);
    kept["dirtyish"] = json!(1);
    kept["participants"] =
        json!({"1": {"@type": "Participant", "roles": {"attendee": true}, "name": "A"}});
    let reply = json!({"event": sent}).to_string();
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (agent, _, _) = agent_with(dir.path(), &model, &["2"], move |_, _| reply.clone()).await;
    let out = read(
        &agent,
        None,
        json!({"op": "event", "calendarId": "2", "eventId": "9",
               "begin": "2027-01-07T08:00:00Z"}),
    )
    .await
    .unwrap();
    assert_eq!(out, json!({"event": kept}));
    close(agent).await;
}

/// Review Focus 2: allowed calendars Kotlin found gone or hidden come back as notes, with an
/// empty `events`, never an error.
#[tokio::test]
async fn gone_and_hidden_notes_pass() {
    let reply = json!({"events": [], "truncated": false, "notes": [
        {"kind": "gone", "items": ["5"]}, {"kind": "hidden", "items": ["7"]},
    ]});
    let sent = reply.to_string();
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (agent, device, _) = agent_with(dir.path(), &model, &["2", "5", "7"], move |_, _| {
        sent.clone()
    })
    .await;
    let out = read(&agent, None, day(&["5", "7"])).await.unwrap();
    assert_eq!(out, reply);
    assert_eq!(calls(&device)[0].1["calendars"], json!(["5", "7"]));
    close(agent).await;
}

/// B35: an uncovered `event` files the picker with only its calendar ticked; the answer mints
/// `read /device/calendar/5`, which covers the next event in 5 with no card.
#[tokio::test]
async fn event_path_preticks_calendar() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (agent, device, _) = agent_with(dir.path(), &model, &[], kotlin).await;
    let args = |id: &str| {
        json!({"op": "event", "calendarId": "5", "eventId": id,
               "begin": "2027-01-07T08:00:00Z"})
    };
    let id = asked(&gate(&agent, "t1", "calendar_event", json!([request(args("9"))])).await);
    let card = one_card(&agent).await;
    assert_eq!(options(&card).1, json!(["5"]));
    pick(&agent, &id, &["5"]).await;
    let grants = calendar_grants(&agent);
    assert_eq!(
        grants
            .iter()
            .map(|g| (g.verb, g.path.as_str(), g.label.as_deref()))
            .collect::<Vec<_>>(),
        [(Verb::Read, "/device/calendar/5", Some("Personal"))]
    );
    let first = lease(&gate(&agent, "t1", "calendar_event", json!([request(args("9"))])).await);
    let out = read(&agent, Some(&first), args("9")).await.unwrap();
    assert_eq!(out, json!({"event": event("9", "5")}));
    let next = lease(&gate(&agent, "t2", "calendar_event", json!([request(args("10"))])).await);
    let out = read(&agent, Some(&next), args("10")).await.unwrap();
    assert_eq!(out, json!({"event": event("10", "5")}));
    assert!(pending(&agent).is_empty());
    let ops: Vec<String> = calls(&device).into_iter().map(|(op, _)| op).collect();
    assert_eq!(ops, ["list", "event", "event"]);
    close(agent).await;
}

/// P9: an `event` reply in another calendar than the call's is `device_error`, even when that
/// calendar is allowed too.
#[tokio::test]
async fn event_reply_other_calendar_refused() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (agent, _, _) = agent_with(dir.path(), &model, &["2", "5"], |_, args| {
        json!({"event": event(args["eventId"].as_str().unwrap(), "2")}).to_string()
    })
    .await;
    let err = read(
        &agent,
        None,
        json!({"op": "event", "calendarId": "5", "eventId": "9",
               "begin": "2027-01-07T08:00:00Z"}),
    )
    .await
    .unwrap_err();
    assert_eq!(err, DeviceError::failed(ANOTHER_ITEM));
    close(agent).await;
}

/// B29: a reply over `replyBytes` (1 MiB) is `device_error`.
#[tokio::test]
async fn reply_over_cap_is_device_error() {
    let mut huge = event("12", "2");
    huge["description"] = json!("x".repeat(1_048_576));
    let reply = json!({"events": [huge], "truncated": false, "notes": []}).to_string();
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (agent, _, _) = agent_with(dir.path(), &model, &["2"], move |_, _| reply.clone()).await;
    let err = read(&agent, None, day(&["2"])).await.unwrap_err();
    assert_eq!(err, DeviceError::failed("reply too large"));
    close(agent).await;
}

/// P10: Kotlin's own `truncated` (its `replyBytes` stop) passes.
#[tokio::test]
async fn kotlin_truncated_passes() {
    let reply = json!({"events": [event("12", "2")], "truncated": true, "notes": []});
    let sent = reply.to_string();
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (agent, _, _) = agent_with(dir.path(), &model, &["2"], move |_, _| sent.clone()).await;
    let out = read(&agent, None, day(&["2"])).await.unwrap();
    assert_eq!(out, reply);
    close(agent).await;
}

/// B29: 60 reads an hour; the 61st is `rate_limited`. The picker's own `list` call is not
/// counted.
#[tokio::test]
async fn rate_sixty_an_hour() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (agent, device, _) = agent_with(dir.path(), &model, &[], kotlin).await;
    let req = request(day(&["2"]));
    let id = asked(&gate(&agent, "t1", "calendar_events", json!([req])).await);
    pick(&agent, &id, &["2"]).await;
    let token = lease(&gate(&agent, "t1", "calendar_events", json!([req])).await);
    read(&agent, Some(&token), day(&["2"])).await.unwrap();
    for _ in 1..60 {
        read(&agent, None, day(&["2"])).await.unwrap();
    }
    let err = read(&agent, None, day(&["2"])).await.unwrap_err();
    assert_eq!(
        err,
        DeviceError::RateLimited {
            source: SOURCE.into(),
            retry_after_ms: 3_600_000
        }
    );
    let ops: Vec<String> = calls(&device).into_iter().map(|(op, _)| op).collect();
    assert_eq!(ops.len(), 61, "the picker's list and 60 reads");
    assert_eq!(ops[0], "list");
    close(agent).await;
}

/// Android's Calendar permission is off: `permission_off` naming `READ_CALENDAR`, one
/// `DevicePermissionOff` notice for two calls, whose text is the Copy `noticeText`.
#[tokio::test]
async fn permission_off_notice_once() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (agent, _, _) = agent_with(dir.path(), &model, &["2"], |_, _| {
        r#"{"error":"permission"}"#.into()
    })
    .await;
    for _ in 0..2 {
        let err = read(&agent, None, day(&["2"])).await.unwrap_err();
        assert_eq!(
            err,
            DeviceError::PermissionOff {
                source: SOURCE.into(),
                permission: "android.permission.READ_CALENDAR".into()
            }
        );
    }
    let notices: Vec<Value> = agent
        .notices()
        .unwrap()
        .into_iter()
        .filter(|n| n.kind == NoticeKind::DevicePermissionOff)
        .map(|n| n.detail)
        .collect();
    assert_eq!(notices, vec![json!({"source": SOURCE})]);
    let permission = sources()
        .get(SOURCE)
        .unwrap()
        .android_permission
        .as_ref()
        .unwrap();
    assert_eq!(
        permission.notice_text,
        "The agent tried to read your calendar, but Android's Calendar permission is off for \
         PiDroid. Turn it on in Settings → Device access."
    );
    assert_eq!(
        permission.disclosure,
        "PiDroid can let the agent read the calendars you choose. What it reads is sent to your \
         model provider. The agent cannot change your calendar. Android will ask you next."
    );
    assert!(pending(&agent).is_empty());
    close(agent).await;
}

/// The card reads "`calendar_events` wants to read your calendar" with the fields `from` and
/// `to`; the item grant's Settings sentence is `Read your calendar: Work`.
#[tokio::test]
async fn card_line_and_fields() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (agent, _, _) = agent_with(dir.path(), &model, &[], kotlin).await;
    let args = json!({"op": "events", "from": "2027-01-07", "to": "2027-01-08",
                      "calendars": ["2"], "limit": 10});
    let id = asked(&gate(&agent, "t1", "calendar_events", json!([request(args)])).await);
    let card = one_card(&agent).await;
    assert_eq!(card.what, "calendar_events wants to read your calendar");
    assert_eq!(&card.what[card.what_tool.clone()], "calendar_events");
    assert_eq!(
        card_details(&card.request, None),
        [("from", "2027-01-07"), ("to", "2027-01-08")].map(|(a, b)| (a.to_string(), b.to_string()))
    );
    pick(&agent, &id, &["2"]).await;
    let grants = calendar_grants(&agent);
    assert_eq!(grants.len(), 1, "{grants:?}");
    assert_eq!(grant_sentence(&grants[0]), "Read your calendar: Work");
    close(agent).await;
}

/// P12: `search` takes `from` and `to` both or neither; `events` needs both.
#[tokio::test]
async fn search_range_both_or_neither() {
    let dir = tempfile::tempdir().unwrap();
    let model = ScriptedServer::start(vec![]).await;
    let (agent, device, _) = agent_with(dir.path(), &model, &["2"], kotlin).await;
    let invalid = |arg: &str, rule: &str| DeviceError::InvalidArgs {
        arg: arg.into(),
        rule: rule.into(),
    };
    let one_sided = json!({"op": "search", "query": "x", "from": "2027-01-01"});
    assert_eq!(
        read(&agent, None, one_sided).await.unwrap_err(),
        invalid("from", "range")
    );
    let no_to = json!({"op": "events", "from": "2027-01-01"});
    assert_eq!(
        read(&agent, None, no_to).await.unwrap_err(),
        invalid("to", "required")
    );
    assert!(calls(&device).is_empty(), "refused before Kotlin");
    read(&agent, None, json!({"op": "search", "query": "x"}))
        .await
        .unwrap();
    read(
        &agent,
        None,
        json!({"op": "search", "query": "x", "from": "2027-01-01", "to": "2027-01-31"}),
    )
    .await
    .unwrap();
    assert_eq!(
        calls(&device),
        vec![
            (
                "search".to_string(),
                json!({"query": "x", "calendars": ["2"]})
            ),
            (
                "search".to_string(),
                json!({"query": "x", "from": "2027-01-01", "to": "2027-01-31",
                       "calendars": ["2"]})
            ),
        ]
    );
    close(agent).await;
}
