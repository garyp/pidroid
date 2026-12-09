//! `Target::Calendars`: the calendar grant the approval card's picker mints, its coverage and
//! storage, the calendar answers, and the refusals that keep a calendar read on its card
//! (Phase 6 Task 2; P3–P7, R19, R25).

mod common;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use common::{script, test_config, within};
use pidroid_core::app::{App, AppConfig, AppStatus};
use pidroid_core::broker::capability::{
    Capability, CapabilityRequest, Defaults, DeviceOp, Mode, Params,
};
use pidroid_core::broker::{
    ApprovalAnswer, ApprovalId, Authorized, Broker, BrokerError, CapabilityError, DenyReason,
    GateVerdict, GrantScope, GrantSpec, ManualClock, Target,
};
use pidroid_core::calendar::{CalendarChoice, CalendarSet};
use pidroid_core::policy::PolicyStore;
use pidroid_core::waker::RecordingPlatform;
use serde_json::{json, Value};
use test_support::ScriptedServer;
use tokio::task::JoinHandle;

/// 2026-11-25T12:00:00Z.
const NOON: u64 = 1_795_608_000_000;
const HELLO: &str = include_str!("fixtures/anthropic_hello.sse");

fn open(path: &Path) -> (Arc<PolicyStore>, Arc<Broker>) {
    let store = PolicyStore::open(path).unwrap();
    let clock = Arc::new(ManualClock::new(NOON));
    let broker = Broker::new(store.clone(), Defaults::default(), clock);
    (store, broker)
}

struct Fixture {
    dir: tempfile::TempDir,
    store: Arc<PolicyStore>,
    broker: Arc<Broker>,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let (store, broker) = open(&dir.path().join("policy.db"));
    Fixture { dir, store, broker }
}

fn calendar_cap() -> Capability {
    Capability::Device {
        op: DeviceOp::CalendarRead,
    }
}

fn calendar(args: Value) -> CapabilityRequest {
    CapabilityRequest::new(calendar_cap(), Params::Device { args }).unwrap()
}

fn events(calendars: Option<&[&str]>) -> CapabilityRequest {
    let mut args = json!({"tool": "events", "from": "2027-01-07", "to": "2027-01-14"});
    if let Some(ids) = calendars {
        args["calendars"] = json!(ids);
    }
    calendar(args)
}

fn share() -> CapabilityRequest {
    CapabilityRequest::new(
        Capability::Device {
            op: DeviceOp::Share,
        },
        Params::Device {
            args: json!({"text": "hello"}),
        },
    )
    .unwrap()
}

fn set(pairs: &[(&str, &str)]) -> CalendarSet {
    CalendarSet(
        pairs
            .iter()
            .map(|(id, name)| (id.to_string(), name.to_string()))
            .collect::<BTreeMap<_, _>>(),
    )
}

fn choice(id: &str, name: &str, selected: bool) -> CalendarChoice {
    CalendarChoice {
        id: id.into(),
        name: name.into(),
        account: "me@example.org".into(),
        selected,
        free_busy: false,
    }
}

fn spec(capability: Capability, target: Target, mode: Mode) -> GrantSpec {
    GrantSpec {
        capability,
        target,
        mode,
        scope: GrantScope::Always,
    }
}

fn invalid(r: Result<i64, BrokerError>) -> bool {
    matches!(r, Err(BrokerError::InvalidGrant(_)))
}

/// A live call of `calendar_events` for `task`: its lease token.
fn live(b: &Broker, task: &str) -> String {
    match b.gate(task, "calendar_events", &[], None).unwrap() {
        GateVerdict::Allow { lease } => lease,
        v => panic!("expected Allow, got {v:?}"),
    }
}

/// Files `req`'s calendar card with `choices` from a live call of `task` (as Task 3's device
/// host does), and returns the card's id and the waiting host call.
async fn file_card(
    b: &Arc<Broker>,
    task: &str,
    req: &CapabilityRequest,
    choices: Vec<CalendarChoice>,
) -> (ApprovalId, JoinHandle<Result<Authorized, CapabilityError>>) {
    let lease = live(b, task);
    let mut waiting = b.subscribe_waiting();
    let asker = {
        let (b, req) = (b.clone(), req.clone());
        tokio::spawn(async move {
            b.ask_calendar(&req, None, Some(&lease), None, choices)
                .await
        })
    };
    within(
        "the card",
        waiting.wait_for(|t| t.iter().any(|x| x == task)),
    )
    .await
    .unwrap();
    let card = b
        .pending()
        .unwrap()
        .into_iter()
        .find(|p| p.task_id == task)
        .expect("a card");
    (card.id, asker)
}

/// The grant approval `id`'s answer minted.
fn minted(b: &Arc<Broker>, id: &ApprovalId) -> pidroid_core::broker::Grant {
    let grants: Vec<_> = b
        .admin()
        .list()
        .unwrap()
        .into_iter()
        .filter(|g| g.approval.as_ref() == Some(id))
        .collect();
    assert_eq!(grants.len(), 1, "{grants:?}");
    grants.into_iter().next().unwrap()
}

#[test]
fn calendars_cover_subset_not_superset() {
    let t = Target::Calendars(set(&[("2", "Work"), ("3", "Personal")]));
    let cap = calendar_cap();
    assert!(t.covers(&events(None), &cap));
    assert!(t.covers(&events(Some(&["2"])), &cap));
    assert!(t.covers(&events(Some(&["2", "3"])), &cap));
    assert!(t.covers(&calendar(json!({"tool": "list"})), &cap));
    assert!(!t.covers(&events(Some(&["2", "4"])), &cap));
    assert!(!t.covers(&events(Some(&["4"])), &cap));
    assert!(!t.covers(&share(), &cap));
    let share_cap = Capability::Device {
        op: DeviceOp::Share,
    };
    assert!(!t.covers(&share(), &share_cap));
}

/// G12: the spec's line is about `covers`; P4 makes such a grant un-storable.
#[test]
fn exact_covers_only_its_args() {
    let req = events(Some(&["2"]));
    let t = Target::Exact(req.params().clone());
    let cap = calendar_cap();
    assert!(t.covers(&req, &cap));
    assert!(!t.covers(&events(Some(&["3"])), &cap));
    assert!(!t.covers(&events(None), &cap));
    assert!(!t.covers(&calendar(json!({"tool": "list"})), &cap));
    let f = fixture();
    assert!(invalid(f.broker.admin().set(spec(cap, t, Mode::Allow))));
}

#[test]
fn validate_spec_calendars() {
    let f = fixture();
    let admin = f.broker.admin();
    let cap = calendar_cap();
    let work = set(&[("2", "Work")]);
    assert!(admin
        .set(spec(
            cap.clone(),
            Target::Calendars(work.clone()),
            Mode::Allow
        ))
        .is_ok());
    // Only on `device:calendar.read`.
    assert!(invalid(admin.set(spec(
        Capability::Device {
            op: DeviceOp::Share
        },
        Target::Calendars(work.clone()),
        Mode::Allow
    ))));
    // An allow of the calendar is always scoped to calendars (P4).
    assert!(invalid(admin.set(spec(
        cap.clone(),
        Target::Any,
        Mode::Allow
    ))));
    // A deny or ask stays capability-wide.
    assert!(invalid(admin.set(spec(
        cap.clone(),
        Target::Calendars(work),
        Mode::Deny
    ))));
    // 1–200 decimal ids, card-safe names of at most 100 characters.
    let many = CalendarSet(
        (1..=201)
            .map(|i| (i.to_string(), format!("C{i}")))
            .collect(),
    );
    let most = CalendarSet(
        (1..=200)
            .map(|i| (i.to_string(), format!("C{i}")))
            .collect(),
    );
    let long = "n".repeat(100);
    for (bad, target) in [
        (true, CalendarSet(BTreeMap::new())),
        (true, many),
        (false, most),
        (true, set(&[("x", "Work")])),
        (true, set(&[("02", "Work")])),
        (true, set(&[("2", "Wo\u{202E}rk")])),
        (true, set(&[("2", "Wo\nrk")])),
        (true, set(&[("2", format!("{long}n").as_str())])),
        (false, set(&[("2", long.as_str())])),
    ] {
        let r = admin.set(spec(
            cap.clone(),
            Target::Calendars(target.clone()),
            Mode::Allow,
        ));
        assert_eq!(invalid(r), bad, "{target:?}");
    }
    assert!(admin.set(spec(cap, Target::Any, Mode::Deny)).is_ok());
}

/// P6: `{"kind":"calendars","calendars":{"<id>":"<name>",…}}`, read back as stored.
#[test]
fn target_json_round_trip() {
    let f = fixture();
    let t = Target::Calendars(set(&[("2", "Work"), ("10", "Personal")]));
    let id = f
        .broker
        .admin()
        .set(spec(calendar_cap(), t.clone(), Mode::Allow))
        .unwrap();
    let stored: String = rusqlite::Connection::open(f.dir.path().join("policy.db"))
        .unwrap()
        .query_row("SELECT target_json FROM grants WHERE id = ?1", [id], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&stored).unwrap(),
        json!({"kind": "calendars", "calendars": {"2": "Work", "10": "Personal"}})
    );
    let g = f.broker.grant_by_id(id).unwrap().expect("the grant");
    assert_eq!(g.target, t);
    assert_eq!(f.broker.grant_by_id(id + 1).unwrap(), None);
    // A grant of that target covers by id.
    assert_eq!(f.broker.check(&events(Some(&["10"])), None), Mode::Allow);
    assert_eq!(f.broker.check(&events(Some(&["11"])), None), Mode::Ask);
}

#[tokio::test]
async fn picker_stored_and_read_back() {
    let f = fixture();
    let choices = vec![choice("2", "Work", true), {
        let mut c = choice("3", "Personal", false);
        c.free_busy = true;
        c
    }];
    let (id, asker) = file_card(&f.broker, "t1", &events(None), choices.clone()).await;
    let card = f.broker.pending().unwrap().pop().unwrap();
    assert_eq!(card.id, id);
    assert_eq!(card.calendars, choices);
    // The host call stops waiting; the card stays for a rerun.
    asker.abort();
    let _ = asker.await;
    let path = f.dir.path().join("policy.db");
    drop(f.broker);
    drop(f.store);
    let (_store, broker) = open(&path);
    let pending = broker.pending().unwrap();
    assert_eq!(pending.len(), 1, "{pending:?}");
    assert_eq!(pending[0].id, id);
    assert_eq!(pending[0].calendars, choices);
    // Any other card has none.
    let lease = live(&broker, "t2");
    let req = CapabilityRequest::new(
        Capability::Net {
            origin: "https://a.example".into(),
        },
        Params::None,
    )
    .unwrap();
    let asker = {
        let (b, lease) = (broker.clone(), lease.clone());
        tokio::spawn(async move { b.ask(&req, None, Some(&lease), None).await })
    };
    let mut waiting = broker.subscribe_waiting();
    within("the net card", waiting.wait_for(|t| t.len() == 1))
        .await
        .unwrap();
    let net = broker
        .pending()
        .unwrap()
        .into_iter()
        .find(|p| p.task_id == "t2")
        .unwrap();
    assert!(net.calendars.is_empty());
    asker.abort();
}

#[tokio::test]
async fn answer_calendars_rules() {
    let f = fixture();
    let b = &f.broker;
    let choices = vec![choice("2", "Work", true), choice("3", "Personal", false)];
    let (id, asker) = file_card(b, "t1", &events(None), choices.clone()).await;
    for picked in [vec!["9".to_string()], vec![]] {
        assert!(
            matches!(
                b.answer_calendars(&id, GrantScope::OneHour, &picked),
                Err(BrokerError::InvalidGrant(_))
            ),
            "{picked:?}"
        );
    }
    b.answer_calendars(&id, GrantScope::OneHour, &["2".to_string()])
        .unwrap();
    let g = minted(b, &id);
    assert_eq!(g.target, Target::Calendars(set(&[("2", "Work")])));
    assert_eq!(g.scope, GrantScope::OneHour);
    assert_eq!(g.mode, Mode::Allow);
    assert_eq!(g.capability, calendar_cap());
    let auth = within("the host call", asker).await.unwrap().unwrap();
    assert_eq!(auth.grant_id, Some(g.id));
    // Answered once only.
    assert!(matches!(
        b.answer_calendars(&id, GrantScope::OneHour, &["2".to_string()]),
        Err(BrokerError::AlreadyAnswered(_))
    ));
    let answered = f
        .store
        .audit_tail(100)
        .unwrap()
        .into_iter()
        .find(|r| r.kind == "ApprovalAnswered")
        .expect("an ApprovalAnswered row");
    assert_eq!(
        answered.detail,
        json!({"id": id.0, "decision": "allow", "scope": "1h", "answer": "allow"})
    );

    // `Once`: a lease on the call, of the same target.
    let (id, asker) = file_card(b, "t2", &events(Some(&["3"])), choices).await;
    b.answer_calendars(&id, GrantScope::Once, &["3".to_string()])
        .unwrap();
    let g = minted(b, &id);
    assert_eq!(g.target, Target::Calendars(set(&[("3", "Personal")])));
    assert_eq!(g.scope, GrantScope::Once);
    let auth = within("the host call", asker).await.unwrap().unwrap();
    assert_eq!(auth.grant_id, Some(g.id));

    // A card without calendars takes no calendar answer.
    let lease = live(b, "t3");
    let req = CapabilityRequest::new(
        Capability::Net {
            origin: "https://a.example".into(),
        },
        Params::None,
    )
    .unwrap();
    let asker = {
        let b = b.clone();
        tokio::spawn(async move { b.ask(&req, None, Some(&lease), None).await })
    };
    let mut waiting = b.subscribe_waiting();
    within("the net card", waiting.wait_for(|t| t.len() == 1))
        .await
        .unwrap();
    let net = b.pending().unwrap().pop().unwrap();
    assert!(matches!(
        b.answer_calendars(&net.id, GrantScope::OneHour, &["2".to_string()]),
        Err(BrokerError::InvalidGrant(_))
    ));
    asker.abort();
}

fn assert_refused_default(v: GateVerdict) {
    assert_eq!(
        v,
        GateVerdict::Deny {
            capability: "device:calendar.read".into(),
            reason: DenyReason::Default,
        }
    );
}

/// R19: an extension's `declareCapabilities` entry files no pickerless card.
#[test]
fn gate_refuses_calendar_declaration() {
    let f = fixture();
    let v = f
        .broker
        .gate("t1", "calendar_events", &[events(None)], None)
        .unwrap();
    assert_refused_default(v);
    assert!(f.broker.pending().unwrap().is_empty());
    assert!(f.store.notices().unwrap().is_empty());
}

/// R19, G14: neither does `request_grant`; a request a grant already covers still runs.
#[test]
fn request_grant_refuses_calendar() {
    let f = fixture();
    let v = f
        .broker
        .gate(
            "t1",
            "request_grant",
            &[calendar(json!({"tool": "list"}))],
            None,
        )
        .unwrap();
    assert_refused_default(v);
    assert!(f.broker.pending().unwrap().is_empty());
    assert!(f.store.notices().unwrap().is_empty());
    f.broker
        .admin()
        .set(spec(
            calendar_cap(),
            Target::Calendars(set(&[("2", "Work")])),
            Mode::Allow,
        ))
        .unwrap();
    assert!(matches!(
        f.broker
            .gate("t2", "calendar_events", &[events(Some(&["2"]))], None)
            .unwrap(),
        GateVerdict::Allow { .. }
    ));
    assert!(f.broker.pending().unwrap().is_empty());
}

/// P5: an answer without the picker (the shade's Allow) applies the card's default selection.
#[tokio::test]
async fn plain_allow_uses_defaults() {
    let f = fixture();
    let b = &f.broker;
    let choices = vec![
        choice("2", "Work", true),
        choice("3", "Personal", false),
        choice("5", "Family", true),
    ];
    let (id, asker) = file_card(b, "t1", &events(None), choices).await;
    for site in [
        ApprovalAnswer::AllowSite(GrantScope::OneHour),
        ApprovalAnswer::AllowSubdomains(GrantScope::OneHour),
    ] {
        assert!(matches!(
            b.answer(&id, site),
            Err(BrokerError::InvalidGrant(_))
        ));
    }
    b.answer(&id, ApprovalAnswer::Allow(GrantScope::Always))
        .unwrap();
    let g = minted(b, &id);
    assert_eq!(
        g.target,
        Target::Calendars(set(&[("2", "Work"), ("5", "Family")]))
    );
    assert_eq!(g.scope, GrantScope::Always);
    within("the host call", asker).await.unwrap().unwrap();
    let answered = f
        .store
        .audit_tail(100)
        .unwrap()
        .into_iter()
        .find(|r| r.kind == "ApprovalAnswered")
        .unwrap();
    assert_eq!(answered.detail["answer"], "allow");

    // None selected: the user must choose in PiDroid.
    let (id, asker) = file_card(
        b,
        "t2",
        &events(Some(&["3"])),
        vec![choice("3", "Personal", false)],
    )
    .await;
    match b.answer(&id, ApprovalAnswer::Allow(GrantScope::OneHour)) {
        Err(BrokerError::InvalidGrant(why)) => assert_eq!(why, "choose calendars in PiDroid"),
        other => panic!("expected InvalidGrant, got {other:?}"),
    }
    assert_eq!(b.pending().unwrap().len(), 1);
    // A deny is unchanged.
    b.answer(&id, ApprovalAnswer::Deny(GrantScope::Once))
        .unwrap();
    let err = within("the host call", asker).await.unwrap().unwrap_err();
    assert!(matches!(err, CapabilityError::Denied(_)), "{err}");
}

/// P4: a refusal with no live call adds no notice: nothing in the Inbox could grant it.
#[test]
fn no_notice_for_calendar_refusal() {
    let f = fixture();
    let err = f.broker.authorize(&events(None), None, None).unwrap_err();
    assert!(matches!(err, CapabilityError::Required(_)), "{err}");
    assert!(f.store.notices().unwrap().is_empty());
}

#[tokio::test]
async fn settings_target_text() {
    let server = ScriptedServer::start(vec![("/v1/messages", vec![script(HELLO)])]).await;
    let dir = tempfile::tempdir().unwrap();
    let app = App::new(AppConfig::new(
        test_config(dir.path(), &server.origin()),
        RecordingPlatform::new(),
    ));
    assert_eq!(within("start", app.start(false)).await, AppStatus::Running);
    let id = app
        .grant(spec(
            calendar_cap(),
            Target::Calendars(set(&[("2", "Work"), ("3", "Personal")])),
            Mode::Allow,
        ))
        .await
        .unwrap();
    let grants = app.grants().await.unwrap();
    let g = grants.iter().find(|g| g.id == id).expect("the grant");
    assert_eq!(g.capability, "device:calendar.read");
    assert_eq!(g.target, "Calendar: Work, Personal");
    within("shutdown", app.shutdown()).await.unwrap();
}
