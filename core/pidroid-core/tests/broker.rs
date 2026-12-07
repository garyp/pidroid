//! The capability broker: grants, scopes, checks and approvals (Phase 1a Task 8, spec §7.3).

use std::path::Path;
use std::sync::{Arc, Barrier};

use pidroid_core::broker::capability::{
    card_fields, Capability, CapabilityRequest, Defaults, FsOp, Mode, Mount, Params,
};
use pidroid_core::broker::site::{domain_of, subdomain_origin, subdomains_text};
use pidroid_core::broker::{
    local_day, ApprovalAnswer, ApprovalChannel, ApprovalId, Authorized, Broker, BrokerError,
    CapabilityError, Clock, DenyReason, GateVerdict, GrantScope, GrantSpec, HopPin, ManualClock,
    Target, ENDED_BEFORE_ANSWER, MAX_CAPABILITY_NOTICES,
};
use pidroid_core::policy::{NoticeKind, PolicyStore};
use proptest::prelude::*;

/// 2026-11-25T12:00:00Z.
const NOON: u64 = 1_795_608_000_000;
const MIN: u64 = 60_000;

struct Fixture {
    dir: tempfile::TempDir,
    store: Arc<PolicyStore>,
    clock: Arc<ManualClock>,
    broker: Arc<Broker>,
}

fn open(path: &Path, clock: Arc<ManualClock>) -> (Arc<PolicyStore>, Arc<Broker>) {
    let store = PolicyStore::open(path).unwrap();
    let broker = Broker::new(store.clone(), Defaults::default(), clock);
    (store, broker)
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(ManualClock::new(NOON));
    let (store, broker) = open(&dir.path().join("policy.db"), clock.clone());
    Fixture {
        dir,
        store,
        clock,
        broker,
    }
}

fn fs(mount: Mount, op: FsOp, path: &str) -> CapabilityRequest {
    CapabilityRequest::new(
        Capability::Fs { mount, op },
        Params::Fs { path: path.into() },
    )
    .unwrap()
}

fn files_write(path: &str) -> CapabilityRequest {
    fs(Mount::Files, FsOp::Write, path)
}

fn net_origin(origin: &str) -> CapabilityRequest {
    CapabilityRequest::new(
        Capability::Net {
            origin: origin.into(),
        },
        Params::None,
    )
    .unwrap()
}

fn net_url(origin: &str, url: &str) -> CapabilityRequest {
    CapabilityRequest::new(
        Capability::Net {
            origin: origin.into(),
        },
        Params::Net {
            method: "GET".into(),
            url: url.into(),
        },
    )
    .unwrap()
}

/// Gates `req` for `task` and answers the approval it creates.
fn approve(b: &Broker, task: &str, req: &CapabilityRequest, answer: ApprovalAnswer) -> ApprovalId {
    let GateVerdict::Ask { approval_id } = b
        .gate(task, "write", std::slice::from_ref(req), None)
        .unwrap()
    else {
        panic!("expected Ask");
    };
    b.answer(&approval_id, answer).unwrap();
    approval_id
}

fn capability_notices(store: &PolicyStore) -> usize {
    store
        .notices()
        .unwrap()
        .iter()
        .filter(|n| n.kind == NoticeKind::CapabilityRequired)
        .count()
}

#[test]
fn defaults_apply_without_grants() {
    let f = fixture();
    let b = &f.broker;
    assert_eq!(
        b.check(&fs(Mount::Workspace, FsOp::Write, "/workspace/a"), None),
        Mode::Allow
    );
    assert_eq!(
        b.check(&fs(Mount::Files, FsOp::Read, "/files/a"), None),
        Mode::Allow
    );
    assert_eq!(b.check(&files_write("/files/a"), None), Mode::Ask);
    assert_eq!(b.check(&net_origin("https://a.example"), None), Mode::Ask);
}

/// The lease token of an `Allow` verdict.
fn allowed(v: GateVerdict) -> String {
    match v {
        GateVerdict::Allow { lease } => lease,
        v => panic!("expected Allow, got {v:?}"),
    }
}

/// Answers `Allow(Once)` on `task`'s approval for `req`, then opens the lease with a second
/// gate for `task`: the tool call runs. Returns the approval and the call's lease token.
fn lease_with_id(b: &Broker, task: &str, req: &CapabilityRequest) -> (ApprovalId, String) {
    let id = approve(b, task, req, ApprovalAnswer::Allow(GrantScope::Once));
    let token = allowed(
        b.gate(task, "write", std::slice::from_ref(req), None)
            .unwrap(),
    );
    (id, token)
}

/// [`lease_with_id`]'s lease token.
fn lease(b: &Broker, task: &str, req: &CapabilityRequest) -> String {
    lease_with_id(b, task, req).1
}

fn required(r: Result<Authorized, CapabilityError>) -> bool {
    matches!(r, Err(CapabilityError::Required(_)))
}

#[test]
fn lease_covers_every_host_call_of_its_tool_call() {
    let f = fixture();
    let b = &f.broker;
    let req = files_write("/files/a.md");
    let k = lease(b, "t1", &req);
    for _ in 0..3 {
        assert!(b
            .authorize(&req, None, Some(&k))
            .unwrap()
            .grant_id
            .is_some());
    }
    assert_eq!(b.check(&req, Some(&k)), Mode::Allow);
    assert_eq!(b.check(&req, None), Mode::Ask);
    // No wider than the card it was answered on.
    assert!(required(b.authorize(
        &files_write("/files/b.md"),
        None,
        Some(&k)
    )));
}

/// The lease token is 128 random bits (32 hex digits), minted by Rust: the task id it stands
/// for names nothing, so code that knows only the task id gets no lease.
#[test]
fn lease_token_is_unguessable_and_task_ids_match_nothing() {
    let f = fixture();
    let b = &f.broker;
    let req = files_write("/files/a.md");
    let k = lease(b, "t1", &req);
    assert_eq!(k.len(), 32, "{k}");
    assert!(
        k.chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
        "{k}"
    );
    assert_eq!(b.lease_task(&k).as_deref(), Some("t1"));
    b.authorize(&req, None, Some(&k)).unwrap();
    assert!(required(b.authorize(&req, None, Some("t1"))));
    assert_eq!(b.check(&req, Some("t1")), Mode::Ask);
    // A later gate of the same call returns the same token; another call gets its own.
    let again = allowed(
        b.gate("t1", "write", std::slice::from_ref(&req), None)
            .unwrap(),
    );
    assert_eq!(again, k);
    let other = lease(b, "t2", &files_write("/files/b.md"));
    assert_ne!(other, k);
}

#[test]
fn lease_token_ends_with_task() {
    let f = fixture();
    let b = &f.broker;
    let req = files_write("/files/a.md");
    let k = lease(b, "t1", &req);
    b.cancel_task("t1").unwrap();
    assert!(required(b.authorize(&req, None, Some(&k))));
    assert_eq!(b.lease_task(&k), None);
}

/// Replaces `once_grant_consumed_by_exactly_one_racer` (Review Focus 2).
#[test]
fn lease_serves_only_its_tool_call() {
    let f = fixture();
    let req = files_write("/files/race.md");
    let k = lease(&f.broker, "t1", &req);
    let k2 = lease(&f.broker, "t2", &files_write("/files/other.md"));
    let barrier = Arc::new(Barrier::new(8));
    let handles: Vec<_> = (0..8)
        .map(|_| {
            let (b, req, barrier, k) = (f.broker.clone(), req.clone(), barrier.clone(), k.clone());
            std::thread::spawn(move || {
                barrier.wait();
                b.authorize(&req, None, Some(&k)).is_ok()
            })
        })
        .collect();
    for h in handles {
        assert!(h.join().unwrap());
    }
    assert!(required(f.broker.authorize(&req, None, Some(&k2))));
    assert!(required(f.broker.authorize(&req, None, None)));
}

#[test]
fn unopened_lease_unusable() {
    let f = fixture();
    let b = &f.broker;
    let req = files_write("/files/a.md");
    approve(b, "t1", &req, ApprovalAnswer::Allow(GrantScope::Once));
    assert!(required(b.authorize(&req, None, Some("t1"))));
    assert_eq!(b.check(&req, Some("t1")), Mode::Ask);
}

#[test]
fn lease_ends_with_its_tool_call() {
    let f = fixture();
    let b = &f.broker;
    let req = files_write("/files/a.md");
    let (first, k) = lease_with_id(b, "t1", &req);
    b.authorize(&req, None, Some(&k)).unwrap();
    b.cancel_task("t1").unwrap();
    assert!(required(b.authorize(&req, None, Some(&k))));
    let GateVerdict::Ask { approval_id } = b
        .gate("t1", "write", std::slice::from_ref(&req), None)
        .unwrap()
    else {
        panic!("expected a new attempt");
    };
    assert_ne!(approval_id, first);
}

#[test]
fn lease_expires_after_ten_minutes() {
    let f = fixture();
    let b = &f.broker;
    let req = files_write("/files/a.md");
    approve(b, "t1", &req, ApprovalAnswer::Allow(GrantScope::Once));
    // The ten minutes start when the gate lets the call run, not at the answer.
    f.clock.advance_ms(5 * MIN);
    let k = allowed(
        b.gate("t1", "write", std::slice::from_ref(&req), None)
            .unwrap(),
    );
    f.clock.advance_ms(10 * MIN - 1_000);
    b.authorize(&req, None, Some(&k)).unwrap();
    // A later gate for the same call does not extend it.
    allowed(
        b.gate("t1", "write", std::slice::from_ref(&req), None)
            .unwrap(),
    );
    f.clock.advance_ms(2_000);
    assert!(required(b.authorize(&req, None, Some(&k))));
}

#[test]
fn capability_wide_deny_beats_lease() {
    let f = fixture();
    let b = &f.broker;
    let req = files_write("/files/a.md");
    let k = lease(b, "t1", &req);
    b.admin()
        .set(GrantSpec {
            capability: req.capability().clone(),
            target: Target::Any,
            mode: Mode::Deny,
            scope: GrantScope::Always,
        })
        .unwrap();
    assert!(matches!(
        b.authorize(&req, None, Some(&k)),
        Err(CapabilityError::Denied(_))
    ));
}

#[test]
fn admin_once_refused() {
    let f = fixture();
    let admin = f.broker.admin();
    for mode in [Mode::Allow, Mode::Deny, Mode::Ask] {
        assert!(matches!(
            admin.set(GrantSpec {
                capability: Capability::Fs {
                    mount: Mount::Files,
                    op: FsOp::Write,
                },
                target: Target::Any,
                mode,
                scope: GrantScope::Once,
            }),
            Err(BrokerError::InvalidGrant(_))
        ));
    }
    assert!(admin.list().unwrap().is_empty());
}

/// A lease on an origin covers every hop of every fetch of its tool call.
#[test]
fn lease_covers_redirect_hops() {
    let f = fixture();
    let b = &f.broker;
    let origin = "https://a.example";
    let k = lease(b, "t1", &net_origin(origin));
    let first = net_url(origin, "https://a.example/start");
    let auth = b.authorize(&first, None, Some(&k)).unwrap();
    let hop = net_url(origin, "https://a.example/next");
    assert!(b.covered_by(&auth, &hop, false));
    assert!(!b.covered_by(
        &auth,
        &net_url("https://b.example", "https://b.example/x"),
        false
    ));
    b.authorize(&hop, None, Some(&k)).unwrap();
    assert!(required(b.authorize(&hop, None, None)));
}

#[test]
fn one_hour_expires() {
    let f = fixture();
    let b = &f.broker;
    let req = files_write("/files/a.md");
    approve(b, "t1", &req, ApprovalAnswer::Allow(GrantScope::OneHour));
    f.clock.advance_ms(59 * MIN);
    assert_eq!(b.check(&req, None), Mode::Allow);
    assert!(b.authorize(&req, None, None).is_ok());
    assert!(b.authorize(&req, None, None).is_ok(), "1 h is not consumed");
    f.clock.advance_ms(2 * MIN);
    assert_eq!(b.check(&req, None), Mode::Ask);
}

#[test]
fn always_survives_reopen() {
    let f = fixture();
    let req = files_write("/files/a.md");
    approve(
        &f.broker,
        "t1",
        &req,
        ApprovalAnswer::Allow(GrantScope::Always),
    );
    let path = f.dir.path().join("policy.db");
    let clock = f.clock.clone();
    drop(f.broker);
    drop(f.store);
    let (_store, broker) = open(&path, clock);
    assert_eq!(broker.check(&req, None), Mode::Allow);
    assert!(broker.authorize(&req, None, None).is_ok());
    assert!(broker.authorize(&req, None, None).is_ok());
}

#[test]
fn exact_grant_does_not_widen() {
    let f = fixture();
    let b = &f.broker;
    let admin = b.admin();
    let cap = Capability::Fs {
        mount: Mount::Files,
        op: FsOp::Write,
    };
    admin
        .set(GrantSpec {
            capability: cap.clone(),
            target: Target::Exact(Params::Fs {
                path: "/files/a.md".into(),
            }),
            mode: Mode::Allow,
            scope: GrantScope::Always,
        })
        .unwrap();
    assert_eq!(b.check(&files_write("/files/a.md"), None), Mode::Allow);
    assert_eq!(b.check(&files_write("/files/b.md"), None), Mode::Ask);
    admin
        .set(GrantSpec {
            capability: cap,
            target: Target::FsPrefix("/files/a".into()),
            mode: Mode::Allow,
            scope: GrantScope::Always,
        })
        .unwrap();
    assert_eq!(b.check(&files_write("/files/a"), None), Mode::Allow);
    assert_eq!(b.check(&files_write("/files/a/x"), None), Mode::Allow);
    assert_eq!(b.check(&files_write("/files/ab"), None), Mode::Ask);
}

#[test]
fn capability_wide_deny_beats_exact_allow() {
    let f = fixture();
    let b = &f.broker;
    let cap = Capability::Fs {
        mount: Mount::Files,
        op: FsOp::Write,
    };
    let admin = b.admin();
    admin
        .set(GrantSpec {
            capability: cap.clone(),
            target: Target::Exact(Params::Fs {
                path: "/files/a.md".into(),
            }),
            mode: Mode::Allow,
            scope: GrantScope::Always,
        })
        .unwrap();
    admin
        .set(GrantSpec {
            capability: cap,
            target: Target::Any,
            mode: Mode::Deny,
            scope: GrantScope::Always,
        })
        .unwrap();
    assert_eq!(b.check(&files_write("/files/a.md"), None), Mode::Deny);
    assert!(matches!(
        b.authorize(&files_write("/files/a.md"), None, None),
        Err(CapabilityError::Denied(_))
    ));
}

#[test]
fn folder_allow_covers_subtree() {
    let f = fixture();
    let b = &f.broker;
    b.admin()
        .set(GrantSpec {
            capability: Capability::Fs {
                mount: Mount::Files,
                op: FsOp::Write,
            },
            target: Target::FsPrefix("/files/proj".into()),
            mode: Mode::Allow,
            scope: GrantScope::Always,
        })
        .unwrap();
    assert_eq!(
        b.check(&files_write("/files/proj/a/b.md"), None),
        Mode::Allow
    );
    assert_eq!(b.check(&files_write("/files/projx"), None), Mode::Ask);
}

/// A capability whose default is `Deny` stays denied even under a capability-wide `Always`
/// allow: the default short-circuits before any grant is consulted.
#[test]
fn always_allow_cannot_open_default_deny_capabilities() {
    let f = fixture();
    let b = &f.broker;
    for (mount, op, path) in [
        (Mount::Inbox, FsOp::Write, "/inbox/a.md"),
        (
            Mount::Extensions,
            FsOp::Write,
            "/extensions/x/manifest.json",
        ),
    ] {
        b.admin()
            .set(GrantSpec {
                capability: Capability::Fs { mount, op },
                target: Target::Any,
                mode: Mode::Allow,
                scope: GrantScope::Always,
            })
            .unwrap();
        let req = fs(mount, op, path);
        assert_eq!(b.check(&req, None), Mode::Deny, "{path}");
        assert!(
            matches!(
                b.authorize(&req, None, None),
                Err(CapabilityError::Denied(_))
            ),
            "{path}"
        );
    }
}

#[test]
fn allow_beats_capability_wide_ask() {
    let f = fixture();
    let b = &f.broker;
    let admin = b.admin();
    let cap = Capability::Fs {
        mount: Mount::Workspace,
        op: FsOp::Write,
    };
    admin
        .set(GrantSpec {
            capability: cap.clone(),
            target: Target::Any,
            mode: Mode::Ask,
            scope: GrantScope::Always,
        })
        .unwrap();
    admin
        .set(GrantSpec {
            capability: cap,
            target: Target::FsPrefix("/workspace/ok".into()),
            mode: Mode::Allow,
            scope: GrantScope::Always,
        })
        .unwrap();
    let ws = |p: &str| fs(Mount::Workspace, FsOp::Write, p);
    assert_eq!(b.check(&ws("/workspace/ok/x"), None), Mode::Allow);
    assert_eq!(b.check(&ws("/workspace/other"), None), Mode::Ask);
}

#[test]
fn lasting_allow_used_before_once() {
    let f = fixture();
    let b = &f.broker;
    let req = files_write("/files/a.md");
    let k = lease(b, "t1", &req);
    let lasting = b
        .admin()
        .set(GrantSpec {
            capability: req.capability().clone(),
            target: Target::FsPrefix("/files".into()),
            mode: Mode::Allow,
            scope: GrantScope::Always,
        })
        .unwrap();
    let auth = b.authorize(&req, None, Some(&k)).unwrap();
    assert_eq!(auth.grant_id, Some(lasting));
}

#[test]
fn gate_idempotent_and_attempts() {
    let f = fixture();
    let b = &f.broker;
    let req = files_write("/files/a.md");
    let reqs = std::slice::from_ref(&req);
    let first = b.gate("t1", "write", reqs, None).unwrap();
    let again = b.gate("t1", "write", reqs, None).unwrap();
    let GateVerdict::Ask { approval_id: id1 } = first else {
        panic!("expected Ask, got {first:?}");
    };
    assert_eq!(
        again,
        GateVerdict::Ask {
            approval_id: id1.clone()
        }
    );
    assert!(id1.0.starts_with("apr_") && id1.0.len() == 20, "{}", id1.0);
    assert_eq!(b.pending().unwrap().len(), 1);
    b.answer(&id1, ApprovalAnswer::Allow(GrantScope::Once))
        .unwrap();
    let k = allowed(b.gate("t1", "write", reqs, None).unwrap());
    b.authorize(&req, None, Some(&k)).unwrap();
    b.cancel_task("t1").unwrap();
    let GateVerdict::Ask { approval_id: id2 } = b.gate("t1", "write", reqs, None).unwrap() else {
        panic!("expected a new Ask");
    };
    assert_ne!(id1, id2);
}

#[test]
fn gate_creates_one_approval_per_unallowed_request() {
    let f = fixture();
    let b = &f.broker;
    let reqs = [
        fs(Mount::Workspace, FsOp::Write, "/workspace/x"),
        files_write("/files/a.md"),
        files_write("/files/b.md"),
    ];
    let GateVerdict::Ask { approval_id } = b.gate("t1", "write", &reqs, None).unwrap() else {
        panic!("expected Ask");
    };
    let pending = b.pending().unwrap();
    assert_eq!(pending.len(), 2);
    assert_eq!(pending[0].id, approval_id);
    assert_eq!(pending[0].request, reqs[1]);
    b.answer(&approval_id, ApprovalAnswer::Allow(GrantScope::Once))
        .unwrap();
    let GateVerdict::Ask { approval_id: next } = b.gate("t1", "write", &reqs, None).unwrap() else {
        panic!("expected Ask");
    };
    assert_eq!(next, pending[1].id);
}

#[test]
fn deny_once_blocks_without_reask() {
    let f = fixture();
    let b = &f.broker;
    let req = files_write("/files/a.md");
    approve(b, "t1", &req, ApprovalAnswer::Deny(GrantScope::Once));
    assert!(b.admin().list().unwrap().is_empty());
    let reqs = std::slice::from_ref(&req);
    assert_eq!(
        b.gate("t1", "write", reqs, None).unwrap(),
        GateVerdict::Deny {
            capability: "fs:/files:write".into(),
            reason: DenyReason::Answer,
        }
    );
    assert!(b.pending().unwrap().is_empty());
    assert!(matches!(
        b.gate("t2", "write", reqs, None).unwrap(),
        GateVerdict::Ask { .. }
    ));
}

#[test]
fn deny_always_mints_deny_grant() {
    let f = fixture();
    let b = &f.broker;
    let req = files_write("/files/a.md");
    approve(b, "t1", &req, ApprovalAnswer::Deny(GrantScope::Always));
    let grants = b.admin().list().unwrap();
    assert_eq!(grants.len(), 1);
    assert_eq!(grants[0].mode, Mode::Deny);
    assert_eq!(grants[0].target, Target::Any);
    assert_eq!(b.check(&req, None), Mode::Deny);
    assert_eq!(b.check(&files_write("/files/b.md"), None), Mode::Deny);
}

/// A tool call made from inside another call (a codemode script's call) is gated like any:
/// it parks on one card, gating it again finds the same card, and no Inbox notice is added.
#[test]
fn nested_call_parks_like_any() {
    let f = fixture();
    let b = &f.broker;
    let reqs = [files_write("/files/a.md")];
    let mut ids = Vec::new();
    for _ in 0..2 {
        let GateVerdict::Ask { approval_id } = b.gate("t1", "write", &reqs, None).unwrap() else {
            panic!("expected Ask");
        };
        ids.push(approval_id);
    }
    assert_eq!(ids[0], ids[1]);
    assert_eq!(b.pending().unwrap().len(), 1);
    assert_eq!(capability_notices(&f.store), 0);
}

/// A live call's host call that asks files its own card and waits for the answer; an allow
/// lets it run, and the call's later identical host calls run on that lease.
#[tokio::test]
async fn ask_files_card_and_waits() {
    let f = fixture();
    let b = f.broker.clone();
    let GateVerdict::Allow { lease } = b.gate("t1", "write", &[], None).unwrap() else {
        panic!("expected Allow");
    };
    let req = files_write("/files/a.md");
    let mut waiting = b.subscribe_waiting();
    let asker = {
        let (b, req, lease) = (b.clone(), req.clone(), lease.clone());
        tokio::spawn(async move { b.ask(&req, None, Some(&lease), None).await })
    };
    waiting
        .wait_for(|t| t == &["t1".to_string()])
        .await
        .unwrap();
    let pending = b.pending().unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].tool, "write");
    assert!(!asker.is_finished());
    b.answer(&pending[0].id, ApprovalAnswer::Allow(GrantScope::Once))
        .unwrap();
    asker.await.unwrap().unwrap();
    assert!(b.waiting_tasks().is_empty());
    assert_eq!(capability_notices(&f.store), 0);
    // The lease covers the call's next identical host call, without a card.
    b.ask(&req, None, Some(&lease), None).await.unwrap();
    assert!(b.pending().unwrap().is_empty());

    // Another call's card, denied: `CapabilityDenied`, still no notice.
    let GateVerdict::Allow { lease } = b.gate("t2", "write", &[], None).unwrap() else {
        panic!("expected Allow");
    };
    let asker = {
        let (b, req) = (b.clone(), req.clone());
        tokio::spawn(async move { b.ask(&req, None, Some(&lease), None).await })
    };
    waiting
        .wait_for(|t| t == &["t2".to_string()])
        .await
        .unwrap();
    let card = b.pending().unwrap().pop().unwrap();
    assert_eq!(card.task_id, "t2");
    b.answer(&card.id, ApprovalAnswer::Deny(GrantScope::Once))
        .unwrap();
    let err = asker.await.unwrap().unwrap_err();
    assert!(matches!(err, CapabilityError::Denied(_)), "{err}");
    assert_eq!(capability_notices(&f.store), 0);
}

/// With no live call there is no card to ask on: the refusal comes back at once, with a
/// notice.
#[tokio::test]
async fn ask_without_call_refuses_with_notice() {
    let f = fixture();
    let b = &f.broker;
    let req = files_write("/files/a.md");
    for call in [None, Some("not-a-token")] {
        let err = b.ask(&req, None, call, None).await.unwrap_err();
        assert!(matches!(err, CapabilityError::Required(_)), "{err}");
    }
    assert!(b.pending().unwrap().is_empty());
    assert_eq!(capability_notices(&f.store), 1);
}

/// Past the pending cap a host call is refused `CapabilityRequired` without filing a card or
/// a notice.
#[tokio::test]
async fn ask_past_max_pending_is_required() {
    let f = fixture();
    let b = &f.broker;
    for i in 0..100 {
        let req = files_write(&format!("/files/{i}.md"));
        let v = b
            .gate(&format!("t{i}"), "write", std::slice::from_ref(&req), None)
            .unwrap();
        assert!(matches!(v, GateVerdict::Ask { .. }), "{v:?}");
    }
    let GateVerdict::Allow { lease } = b.gate("live", "write", &[], None).unwrap() else {
        panic!("expected Allow");
    };
    let err = b
        .ask(&files_write("/files/x.md"), None, Some(&lease), None)
        .await
        .unwrap_err();
    assert!(matches!(err, CapabilityError::Required(_)), "{err}");
    assert_eq!(b.pending().unwrap().len(), 100);
    assert_eq!(capability_notices(&f.store), 0);
    assert!(b.waiting_tasks().is_empty());
}

/// A waiting host call ends `CapabilityRequired` when its call is stopped (`cancel_task`) or
/// the runtime closes (`release_waiters`), and stops waiting when its future is dropped (an
/// abort). Stop cancels the card; abort and close leave it pending for a rerun.
#[tokio::test]
async fn waiter_released_on_stop_abort_and_close() {
    let f = fixture();
    let b = f.broker.clone();
    let mut waiting = b.subscribe_waiting();
    let start = |task: &str, path: &str| {
        let GateVerdict::Allow { lease } = b.gate(task, "write", &[], None).unwrap() else {
            panic!("expected Allow");
        };
        let (b, req) = (b.clone(), files_write(path));
        tokio::spawn(async move { b.ask(&req, None, Some(&lease), None).await })
    };
    let ended = |r: Result<Authorized, CapabilityError>| match r {
        Err(CapabilityError::Required(m)) => assert_eq!(m, ENDED_BEFORE_ANSWER),
        other => panic!("expected the wait to end: {other:?}"),
    };

    // Stop.
    let stop = start("stop", "/files/stop.md");
    waiting
        .wait_for(|t| t == &["stop".to_string()])
        .await
        .unwrap();
    b.cancel_task("stop").unwrap();
    ended(stop.await.unwrap());
    assert!(b.pending().unwrap().is_empty());

    // Abort: the future is dropped.
    let abort = start("abort", "/files/abort.md");
    waiting
        .wait_for(|t| t == &["abort".to_string()])
        .await
        .unwrap();
    abort.abort();
    assert!(abort.await.unwrap_err().is_cancelled());
    waiting.wait_for(|t| t.is_empty()).await.unwrap();
    assert_eq!(b.pending().unwrap().len(), 1);

    // Close.
    let close = start("close", "/files/close.md");
    waiting
        .wait_for(|t| t == &["close".to_string()])
        .await
        .unwrap();
    b.release_waiters();
    ended(close.await.unwrap());
    assert!(b.waiting_tasks().is_empty());
    assert_eq!(b.pending().unwrap().len(), 2);
}

/// A host call refused for a live tool call (its lease token names a task) adds no notice:
/// the call asks on its own card. With no call, it notices.
#[test]
fn authorize_refusal_in_call_adds_no_notice() {
    let f = fixture();
    let b = &f.broker;
    let surface = CapabilityRequest::new(Capability::Surface, Params::None).unwrap();
    let GateVerdict::Allow { lease } = b.gate("t1", "render_ui", &[surface], None).unwrap() else {
        panic!("expected Allow");
    };
    let o = "https://a.example";
    let req = net_url(o, "https://a.example/x");
    assert!(matches!(
        b.authorize(&req, None, Some(&lease)),
        Err(CapabilityError::Required(_))
    ));
    assert_eq!(capability_notices(&f.store), 0);
    assert!(b.authorize(&req, None, None).is_err());
    assert_eq!(capability_notices(&f.store), 1);
}

#[test]
fn authorize_refusal_notices() {
    let f = fixture();
    let b = &f.broker;
    let req = net_url("https://a.example", "https://a.example/x");
    for _ in 0..2 {
        assert!(matches!(
            b.authorize(&req, Some("demo"), None),
            Err(CapabilityError::Required(_))
        ));
    }
    assert_eq!(capability_notices(&f.store), 1);
    // The next local day notices again.
    f.clock.advance_ms(24 * 60 * MIN);
    assert!(b.authorize(&req, None, None).is_err());
    assert_eq!(capability_notices(&f.store), 2);
}

/// The capability a refusal names, past the deny reason (Task 5 M2; `media.rs` reads it).
#[test]
fn refused_capability_skips_the_deny_reason() {
    for what in [
        "net:http://a.test GET http://a.test/x",
        "Denied by the user: net:http://a.test GET http://a.test/x",
        "Blocked by a permission setting: net:http://a.test GET http://a.test/x",
        "Not allowed: net:http://a.test GET http://a.test/x",
    ] {
        assert_eq!(
            DenyReason::refused_capability(what),
            "net:http://a.test",
            "{what}"
        );
    }
}

#[test]
fn unknown_denied() {
    let f = fixture();
    let req = fs(Mount::Extensions, FsOp::Write, "/extensions/x");
    let err = f.broker.authorize(&req, None, None).unwrap_err();
    assert!(matches!(err, CapabilityError::Denied(_)));
    assert!(
        err.to_string()
            .starts_with("CapabilityDenied: Not allowed: fs:/extensions:write"),
        "{err}"
    );
}

#[test]
fn pending_capped() {
    let f = fixture();
    let b = &f.broker;
    let reqs = [files_write("/files/a.md")];
    for i in 0..100 {
        let v = b.gate(&format!("t{i}"), "write", &reqs, None).unwrap();
        assert!(matches!(v, GateVerdict::Ask { .. }));
    }
    assert_eq!(
        b.gate("t100", "write", &reqs, None).unwrap(),
        GateVerdict::Required {
            capability: "fs:/files:write".into()
        }
    );
    assert_eq!(b.pending().unwrap().len(), 100);
    assert_eq!(capability_notices(&f.store), 0);
}

#[test]
fn agent_says_is_cut() {
    let f = fixture();
    let b = &f.broker;
    let says = "é".repeat(600);
    b.gate("t1", "write", &[files_write("/files/a.md")], Some(says))
        .unwrap();
    let p = &b.pending().unwrap()[0];
    assert_eq!(p.agent_says.as_ref().unwrap().chars().count(), 500);
    assert_eq!(p.tool, "write");
    assert_eq!(p.task_id, "t1");
    assert_eq!(p.created_ms, NOON);
    assert_eq!(p.description, "Write files at /files/a.md");
}

#[test]
fn answers_are_delivered_once_and_not_twice() {
    let f = fixture();
    let b = &f.broker;
    let req = files_write("/files/a.md");
    let GateVerdict::Ask { approval_id } = b.gate("t1", "write", &[req], None).unwrap() else {
        panic!("expected Ask");
    };
    let answered = b
        .answer(&approval_id, ApprovalAnswer::Allow(GrantScope::Once))
        .unwrap();
    assert!(answered.allow);
    assert_eq!(answered.task_id, "t1");
    assert!(matches!(
        b.answer(&approval_id, ApprovalAnswer::Deny(GrantScope::Once)),
        Err(pidroid_core::broker::BrokerError::AlreadyAnswered(_))
    ));
    assert!(matches!(
        b.answer(
            &pidroid_core::broker::ApprovalId("apr_0000000000000000".into()),
            ApprovalAnswer::Deny(GrantScope::Once)
        ),
        Err(pidroid_core::broker::BrokerError::UnknownApproval(_))
    ));
    assert_eq!(b.undelivered().unwrap(), vec![answered]);
    b.mark_delivered(&approval_id).unwrap();
    assert!(b.undelivered().unwrap().is_empty());
}

#[tokio::test]
async fn offline_channel_answers() {
    let f = fixture();
    let channel = ApprovalChannel::offline(f.broker.clone());
    let req = files_write("/files/a.md");
    f.broker
        .gate("t1", "write", std::slice::from_ref(&req), None)
        .unwrap();
    let pending = channel.pending().unwrap();
    assert_eq!(pending.len(), 1);
    channel
        .answer(&pending[0].id, ApprovalAnswer::Allow(GrantScope::Always))
        .await
        .unwrap();
    assert_eq!(f.broker.check(&req, None), Mode::Allow);
}

#[test]
fn revoke_removes_grant() {
    let f = fixture();
    let b = &f.broker;
    let admin = b.admin();
    let id = admin
        .set(GrantSpec {
            capability: Capability::Net {
                origin: "https://a.example".into(),
            },
            target: Target::Any,
            mode: Mode::Allow,
            scope: GrantScope::Always,
        })
        .unwrap();
    assert_eq!(b.check(&net_origin("https://a.example"), None), Mode::Allow);
    admin.revoke(id).unwrap();
    assert_eq!(b.check(&net_origin("https://a.example"), None), Mode::Ask);
    assert!(f
        .store
        .audit_tail(10)
        .unwrap()
        .iter()
        .any(|r| r.kind == "GrantRevoked"));
}

#[test]
fn audit_written() {
    let f = fixture();
    let b = &f.broker;
    approve(
        b,
        "t1",
        &files_write("/files/a.md"),
        ApprovalAnswer::Allow(GrantScope::Once),
    );
    let _ = b.authorize(&net_origin("https://a.example"), None, None);
    b.admin()
        .set(GrantSpec {
            capability: Capability::Surface,
            target: Target::Any,
            mode: Mode::Deny,
            scope: GrantScope::Always,
        })
        .unwrap();
    let kinds: Vec<String> = f
        .store
        .audit_tail(100)
        .unwrap()
        .into_iter()
        .map(|r| r.kind)
        .collect();
    for k in [
        "ApprovalRequested",
        "ApprovalAnswered",
        "CapabilityRequired",
        "GrantSet",
    ] {
        assert!(kinds.iter().any(|x| x == k), "{k} missing from {kinds:?}");
    }
}

#[test]
fn local_day_uses_offset() {
    // 2026-11-25T23:30:00Z.
    let clock = ManualClock::new(1_795_649_400_000);
    assert_eq!(local_day(&clock), "2026-11-25");
    clock.set_offset_secs(3_600);
    assert_eq!(local_day(&clock), "2026-11-26");
    clock.set_offset_secs(-24 * 3_600);
    assert_eq!(local_day(&clock), "2026-11-24");
    clock.set_ms(0);
    clock.set_offset_secs(0);
    assert_eq!(local_day(&clock), "1970-01-01");
    clock.set_ms(951_782_400_000); // 2000-02-29T00:00:00Z
    assert_eq!(local_day(&clock), "2000-02-29");
}

#[test]
fn system_clock_is_sane() {
    let c = pidroid_core::broker::SystemClock;
    let now = c.now_ms();
    assert!(now > NOON - 365 * 24 * 60 * MIN);
    assert!(c.local_offset_secs(now).abs() <= 14 * 3_600);
}

#[test]
fn non_normalized_requests_are_refused() {
    let fs_write = |mount, path: &str| {
        CapabilityRequest::new(
            Capability::Fs {
                mount,
                op: FsOp::Write,
            },
            Params::Fs { path: path.into() },
        )
    };
    // A traversal that would slip past FsPrefix("/files/a").
    assert!(fs_write(Mount::Files, "/files/a/../../workspace/x").is_err());
    // A path outside the capability's own mount (would get /workspace's default Allow).
    assert!(fs_write(Mount::Workspace, "/files/secret").is_err());
    // A URL on another origin than the capability's (would ride an Any grant on A).
    assert!(CapabilityRequest::new(
        Capability::Net {
            origin: "https://a.example".into()
        },
        Params::Net {
            method: "GET".into(),
            url: "https://b.example/x".into()
        }
    )
    .is_err());
    // A non-canonical capability, and parameters of the wrong kind.
    assert!(CapabilityRequest::new(
        Capability::Net {
            origin: "HTTPS://A.example".into()
        },
        Params::None
    )
    .is_err());
    assert!(CapabilityRequest::new(
        Capability::Surface,
        Params::Fs {
            path: "/files".into()
        }
    )
    .is_err());
    assert!(fs_write(Mount::Files, "relative").is_err());
    assert!(CapabilityRequest::new(
        Capability::Fs {
            mount: Mount::Files,
            op: FsOp::Write
        },
        Params::None
    )
    .is_err());
    // In-mount paths are normalized, net URLs and methods too.
    assert_eq!(
        fs_write(Mount::Files, "/files//a/./b/../c")
            .unwrap()
            .params(),
        &Params::Fs {
            path: "/files/a/c".into()
        }
    );
    let r = CapabilityRequest::new(
        Capability::Net {
            origin: "https://a.example".into(),
        },
        Params::Net {
            method: "post".into(),
            url: "HTTPS://A.EXAMPLE/x/../y".into(),
        },
    )
    .unwrap();
    assert_eq!(
        r.params(),
        &Params::Net {
            method: "POST".into(),
            url: "https://a.example/y".into()
        }
    );
}

#[test]
fn nested_gate_honours_deny_once() {
    let f = fixture();
    let b = &f.broker;
    let req = files_write("/files/a.md");
    approve(b, "t1", &req, ApprovalAnswer::Deny(GrantScope::Once));
    assert_eq!(
        b.gate("t1", "write", std::slice::from_ref(&req), None)
            .unwrap(),
        GateVerdict::Deny {
            capability: "fs:/files:write".into(),
            reason: DenyReason::Answer,
        }
    );
}

/// R4: a `Deny` verdict says what decided it: the default, a deny grant, or a deny answer to
/// this task's approval.
#[test]
fn deny_reasons() {
    let f = fixture();
    let b = &f.broker;
    let gate = |task: &str, req: CapabilityRequest| {
        b.gate(task, "write", std::slice::from_ref(&req), None)
            .unwrap()
    };
    assert_eq!(
        gate("t1", fs(Mount::Extensions, FsOp::Write, "/extensions/a")),
        GateVerdict::Deny {
            capability: "fs:/extensions:write".into(),
            reason: DenyReason::Default,
        }
    );
    assert_eq!(DenyReason::Default.as_str(), "default");
    assert_eq!(DenyReason::Grant.as_str(), "grant");
    assert_eq!(DenyReason::Answer.as_str(), "answer");

    let req = files_write("/files/b.md");
    approve(b, "t2", &req, ApprovalAnswer::Deny(GrantScope::Once));
    assert_eq!(
        gate("t2", req),
        GateVerdict::Deny {
            capability: "fs:/files:write".into(),
            reason: DenyReason::Answer,
        }
    );

    b.admin()
        .set(GrantSpec {
            capability: Capability::Fs {
                mount: Mount::Files,
                op: FsOp::Write,
            },
            target: Target::Any,
            mode: Mode::Deny,
            scope: GrantScope::Always,
        })
        .unwrap();
    assert_eq!(
        gate("t1", files_write("/files/a")),
        GateVerdict::Deny {
            capability: "fs:/files:write".into(),
            reason: DenyReason::Grant,
        }
    );
}

#[test]
fn gate_deny_is_audited_not_noticed() {
    let f = fixture();
    let b = &f.broker;
    let req = files_write("/files/a.md");
    approve(b, "t1", &req, ApprovalAnswer::Deny(GrantScope::Always));
    for task in ["t1", "t2"] {
        assert!(matches!(
            b.gate(task, "write", std::slice::from_ref(&req), None)
                .unwrap(),
            GateVerdict::Deny { .. }
        ));
    }
    assert_eq!(capability_notices(&f.store), 0);
    let denied = f
        .store
        .audit_tail(100)
        .unwrap()
        .iter()
        .filter(|r| r.kind == "CapabilityDenied")
        .count();
    assert_eq!(denied, 2);
}

#[test]
fn mark_delivered_refuses_unknown_and_unanswered() {
    let f = fixture();
    let b = &f.broker;
    assert!(b
        .mark_delivered(&pidroid_core::broker::ApprovalId(
            "apr_0000000000000000".into()
        ))
        .is_err());
    let GateVerdict::Ask { approval_id } = b
        .gate("t1", "write", &[files_write("/files/a.md")], None)
        .unwrap()
    else {
        panic!("expected Ask");
    };
    assert!(b.mark_delivered(&approval_id).is_err());
    b.answer(&approval_id, ApprovalAnswer::Allow(GrantScope::Once))
        .unwrap();
    b.mark_delivered(&approval_id).unwrap();
    assert!(b.undelivered().unwrap().is_empty());
}

#[test]
fn admin_set_refuses_bad_specs() {
    let f = fixture();
    let admin = f.broker.admin();
    let files = Capability::Fs {
        mount: Mount::Files,
        op: FsOp::Write,
    };
    assert!(admin
        .set(GrantSpec {
            capability: Capability::Net {
                origin: "HTTPS://A.example".into()
            },
            target: Target::Any,
            mode: Mode::Allow,
            scope: GrantScope::Always,
        })
        .is_err());
    assert!(admin
        .set(GrantSpec {
            capability: files.clone(),
            target: Target::Exact(Params::Fs {
                path: "/workspace/x".into()
            }),
            mode: Mode::Allow,
            scope: GrantScope::Always,
        })
        .is_err());
    let narrow = [
        (
            files.clone(),
            Target::FsPrefix("/files/a".into()),
            Mode::Deny,
        ),
        (
            files.clone(),
            Target::Exact(Params::Fs {
                path: "/files/a.md".into(),
            }),
            Mode::Ask,
        ),
        (
            Capability::Net {
                origin: "https://a.example".into(),
            },
            Target::Exact(Params::Net {
                method: "GET".into(),
                url: "https://a.example/x".into(),
            }),
            Mode::Deny,
        ),
    ];
    for (capability, target, mode) in narrow {
        assert!(matches!(
            admin.set(GrantSpec {
                capability,
                target,
                mode,
                scope: GrantScope::Always,
            }),
            Err(BrokerError::InvalidGrant(_))
        ));
    }
    assert!(admin.list().unwrap().is_empty());
}

proptest! {
    #[test]
    fn prop_prefix_never_covers_sibling(s in "[a-zA-Z0-9._-]{1,20}", t in "[^/\u{0}][^\u{0}]{0,20}") {
        let target = Target::FsPrefix(format!("/files/{s}"));
        let cap = Capability::Fs { mount: Mount::Files, op: FsOp::Read };
        // A request's path is normalized: only paths that already are say anything here.
        let request = |path: String| {
            CapabilityRequest::new(cap.clone(), Params::Fs { path: path.clone() })
                .ok()
                .filter(|r| *r.params() == Params::Fs { path })
        };
        let sibling = request(format!("/files/{s}{t}"));
        let child = request(format!("/files/{s}/{t}"));
        prop_assume!(sibling.is_some() && child.is_some());
        let (sibling, child) = (sibling.unwrap(), child.unwrap());
        prop_assert!(!target.covers(&sibling, &cap), "covers sibling {:?}", sibling);
        prop_assert!(target.covers(&child, &cap), "misses child {:?}", child);
    }
}

fn fields(req: &CapabilityRequest) -> Vec<(&'static str, String)> {
    card_fields(req)
}

#[test]
fn card_fields_net_origin_first() {
    let req = CapabilityRequest::new(
        Capability::Net {
            origin: "https://api.example.com".into(),
        },
        Params::Net {
            method: "POST".into(),
            url: "https://api.example.com/v1/x?q=1".into(),
        },
    )
    .unwrap();
    assert_eq!(
        fields(&req),
        [
            ("origin", "https://api.example.com".to_string()),
            ("method", "POST".to_string()),
            ("url", "https://api.example.com/v1/x?q=1".to_string()),
        ]
    );
}

#[test]
fn card_fields_fs() {
    let req = CapabilityRequest::new(
        Capability::Fs {
            mount: Mount::Files,
            op: FsOp::Write,
        },
        Params::Fs {
            path: "/files/notes.md".into(),
        },
    )
    .unwrap();
    assert_eq!(
        fields(&req),
        [
            ("path", "/files/notes.md".to_string()),
            ("op", "write".to_string()),
            ("mount", "/files".to_string()),
        ]
    );
}

/// Creating, answering and cancelling approvals each bump the broker's change counter.
#[test]
fn subscribe_bumps_on_approval_changes() {
    let f = fixture();
    let mut rx = f.broker.subscribe();
    rx.borrow_and_update();
    let req = CapabilityRequest::new(
        Capability::Fs {
            mount: Mount::Files,
            op: FsOp::Write,
        },
        Params::Fs {
            path: "/files/a".into(),
        },
    )
    .unwrap();
    let GateVerdict::Ask { approval_id } = f
        .broker
        .gate("t1", "write", std::slice::from_ref(&req), None)
        .unwrap()
    else {
        panic!("expected ask")
    };
    assert!(rx.has_changed().unwrap());
    rx.borrow_and_update();
    // The same gate again creates nothing.
    f.broker
        .gate("t1", "write", std::slice::from_ref(&req), None)
        .unwrap();
    assert!(!rx.has_changed().unwrap());
    f.broker
        .answer(&approval_id, ApprovalAnswer::Deny(GrantScope::Once))
        .unwrap();
    assert!(rx.has_changed().unwrap());
    rx.borrow_and_update();
    f.broker.gate("t2", "write", &[req], None).unwrap();
    rx.borrow_and_update();
    assert_eq!(f.broker.cancel_task("t2").unwrap(), 1);
    assert!(rx.has_changed().unwrap());
}

/// A denial (by default or by a deny grant) needs no prompt: it is audited, never noticed.
#[test]
fn denials_add_no_notice() {
    let f = fixture();
    let b = &f.broker;
    let model = CapabilityRequest::new(
        Capability::Model {
            provider: "other".into(),
        },
        Params::None,
    )
    .unwrap();
    assert!(matches!(
        b.authorize(&model, None, None),
        Err(CapabilityError::Denied(_))
    ));
    b.admin()
        .set(GrantSpec {
            capability: Capability::Net {
                origin: "https://a.example".into(),
            },
            target: Target::Any,
            mode: Mode::Deny,
            scope: GrantScope::Always,
        })
        .unwrap();
    let req = net_url("https://a.example", "https://a.example/x");
    assert!(matches!(
        b.authorize(&req, None, None),
        Err(CapabilityError::Denied(_))
    ));
    assert!(f.store.notices().unwrap().is_empty());
    let denied = f
        .store
        .audit_tail(10)
        .unwrap()
        .iter()
        .filter(|r| r.kind == "CapabilityDenied")
        .count();
    assert_eq!(denied, 2);
}

/// At most `MAX_CAPABILITY_NOTICES` capability notices a day, then one overflow notice; the
/// next day starts again.
#[test]
fn capability_notices_capped_per_day() {
    let f = fixture();
    let b = &f.broker;
    let refuse = |i: usize| {
        let o = format!("https://a{i}.example");
        let req = net_url(&o, &format!("{o}/x"));
        assert!(matches!(
            b.authorize(&req, None, None),
            Err(CapabilityError::Required(_))
        ));
    };
    for i in 0..MAX_CAPABILITY_NOTICES + 10 {
        refuse(i);
    }
    let overflow = |store: &PolicyStore| {
        store
            .notices()
            .unwrap()
            .iter()
            .filter(|n| n.kind == NoticeKind::CapabilityOverflow)
            .count()
    };
    assert_eq!(capability_notices(&f.store), MAX_CAPABILITY_NOTICES);
    assert_eq!(overflow(&f.store), 1);
    // A capability already noticed today adds nothing, not even the overflow.
    refuse(0);
    assert_eq!(overflow(&f.store), 1);
    f.clock.advance_ms(24 * 60 * MIN);
    refuse(0);
    assert_eq!(capability_notices(&f.store), MAX_CAPABILITY_NOTICES + 1);
}

/// A card-only capability (`device:intents.open`, `device:share`) is approved one use at a
/// time: no capability-wide allow (the CLI's `grants set` goes through `GrantAdmin::set`);
/// a capability-wide deny or ask, and an origin allow for links, are fine.
#[test]
fn card_only_never_allowed_capability_wide() {
    use pidroid_core::broker::capability::DeviceOp;
    let f = fixture();
    let admin = f.broker.admin();
    let spec = |op, target, mode| GrantSpec {
        capability: Capability::Device { op },
        target,
        mode,
        scope: GrantScope::Always,
    };
    for op in [DeviceOp::IntentsOpen, DeviceOp::Share] {
        assert!(matches!(
            admin.set(spec(op, Target::Any, Mode::Allow)),
            Err(BrokerError::InvalidGrant(_))
        ));
    }
    assert!(admin.list().unwrap().is_empty());
    for op in [DeviceOp::IntentsOpen, DeviceOp::Share] {
        for mode in [Mode::Deny, Mode::Ask] {
            admin.set(spec(op, Target::Any, mode)).unwrap();
        }
    }
    let origin = Target::Origin("https://a.example".into());
    admin
        .set(spec(DeviceOp::IntentsOpen, origin, Mode::Allow))
        .unwrap();
    admin
        .set(spec(DeviceOp::NotifyPost, Target::Any, Mode::Allow))
        .unwrap();
}

/// "Allow this site": a page request's answer grants `net:<origin>` for the whole origin, so
/// another task's request for another page of it is allowed with no card.
#[test]
fn allow_site_mints_origin_grant() {
    let f = fixture();
    let b = &f.broker;
    let o = "https://a.example";
    approve(
        b,
        "t1",
        &net_url(o, "https://a.example/a"),
        ApprovalAnswer::AllowSite(GrantScope::OneHour),
    );
    assert!(matches!(
        b.gate("t2", "write", &[net_url(o, "https://a.example/b")], None,)
            .unwrap(),
        GateVerdict::Allow { .. }
    ));
    let grants = b.admin().list().unwrap();
    assert_eq!(grants.len(), 1, "{grants:?}");
    assert_eq!(grants[0].capability.to_string(), format!("net:{o}"));
    assert_eq!(grants[0].target, Target::Any);
    assert_eq!(grants[0].mode, Mode::Allow);
    assert_eq!(grants[0].scope, GrantScope::OneHour);
}

/// `AllowSite(Once)` is a lease on the call for the whole origin; other tasks still ask.
#[test]
fn allow_site_once_lease_covers_origin() {
    let f = fixture();
    let b = &f.broker;
    let o = "https://a.example";
    let a = net_url(o, "https://a.example/a");
    approve(b, "t1", &a, ApprovalAnswer::AllowSite(GrantScope::Once));
    let k = allowed(
        b.gate("t1", "write", std::slice::from_ref(&a), None)
            .unwrap(),
    );
    let other_page = net_url(o, "https://a.example/b");
    assert!(b.authorize(&other_page, None, Some(&k)).is_ok());
    assert!(required(b.authorize(&other_page, None, None)));
    // No wider than the origin.
    assert!(required(b.authorize(
        &net_url("https://b.example", "https://b.example/a"),
        None,
        Some(&k)
    )));
}

/// Only a page request (`net` with a URL, GET) can be allowed for its site; anything else is
/// refused before anything is written, and the card stays pending.
#[test]
fn allow_site_refused_for_non_page_request() {
    let f = fixture();
    let b = &f.broker;
    let post = CapabilityRequest::new(
        Capability::Net {
            origin: "https://a.example".into(),
        },
        Params::Net {
            method: "POST".into(),
            url: "https://a.example/a".into(),
        },
    )
    .unwrap();
    let reqs = [
        files_write("/files/a.md"),
        net_origin("https://a.example"),
        post,
    ];
    for (i, req) in reqs.iter().enumerate() {
        let task = format!("t{i}");
        let GateVerdict::Ask { approval_id } = b
            .gate(&task, "write", std::slice::from_ref(req), None)
            .unwrap()
        else {
            panic!("expected Ask");
        };
        let err = b
            .answer(&approval_id, ApprovalAnswer::AllowSite(GrantScope::Always))
            .unwrap_err();
        let want = format!(
            "approval {} is not for a web page: it cannot be allowed for its site",
            approval_id.0
        );
        assert!(
            matches!(&err, BrokerError::InvalidGrant(m) if *m == want),
            "{err}"
        );
    }
    assert_eq!(b.pending().unwrap().len(), 3);
    assert!(b.admin().list().unwrap().is_empty());
}

/// As for `Allow`, a `request_grant` card takes no `Once`.
#[test]
fn allow_site_once_refused_on_request_grant() {
    let f = fixture();
    let b = &f.broker;
    let req = net_url("https://a.example", "https://a.example/a");
    let GateVerdict::Ask { approval_id } = b
        .gate("t1", "request_grant", std::slice::from_ref(&req), None)
        .unwrap()
    else {
        panic!("expected Ask");
    };
    let err = b
        .answer(&approval_id, ApprovalAnswer::AllowSite(GrantScope::Once))
        .unwrap_err();
    assert!(matches!(err, BrokerError::OnceNotAllowed(_)), "{err}");
    assert_eq!(b.pending().unwrap().len(), 1);
}

/// `site_allowed` marks the cards that can offer "Allow this site".
#[test]
fn pending_marks_page_requests() {
    let f = fixture();
    let b = &f.broker;
    let o = "https://a.example";
    let reqs = [
        net_url(o, "https://a.example/a"),
        net_origin(o),
        files_write("/files/a.md"),
    ];
    for (i, req) in reqs.iter().enumerate() {
        b.gate(&format!("t{i}"), "write", std::slice::from_ref(req), None)
            .unwrap();
    }
    let marks: Vec<bool> = b
        .pending()
        .unwrap()
        .iter()
        .map(|p| p.site_allowed)
        .collect();
    assert_eq!(marks, [true, false, false]);
}

// ---- "Site and subdomains" (app-test fix-ups Task 5): a site's registrable domain and every
// subdomain of it, bounded by the Public Suffix List ----

const DDG: &str = "https://duckduckgo.com";

/// The verdict of a fresh task `task` that declares `req`.
fn verdict(b: &Broker, task: &str, req: &CapabilityRequest) -> GateVerdict {
    b.gate(task, "write", std::slice::from_ref(req), None)
        .unwrap()
}

fn asks(v: GateVerdict) -> bool {
    matches!(v, GateVerdict::Ask { .. })
}

/// `https://<host>/...`'s page request.
fn page(url: &str) -> CapabilityRequest {
    let origin = url::Url::parse(url).unwrap().origin().ascii_serialization();
    net_url(&origin, url)
}

#[test]
fn subdomain_origin_cases() {
    let origin = |u: &str| subdomain_origin(&url::Url::parse(u).unwrap());
    let some = [
        ("https://html.duckduckgo.com/x", "https://duckduckgo.com"),
        ("https://news.bbc.co.uk", "https://bbc.co.uk"),
        ("https://alice.github.io", "https://alice.github.io"),
        ("https://example.com:8443/", "https://example.com:8443"),
    ];
    for (url, want) in some {
        assert_eq!(origin(url).as_deref(), Some(want), "{url}");
    }
    for url in [
        "https://github.io/",
        "https://co.uk/",
        "http://127.0.0.1/",
        "http://[::1]/",
        "http://192.168.1.2/",
        "http://nas.local/",
        "http://router.home.arpa/",
        "http://page.test/",
        "ftp://example.com/",
    ] {
        assert_eq!(origin(url), None, "{url}");
    }
}

/// `AllowSubdomains` on a page card grants `net:<registrable domain>` with
/// `Target::Subdomains`: every subdomain's page, and the domain's own, is allowed with no card.
#[test]
fn allow_subdomains_covers_registrable_domain() {
    let f = fixture();
    let b = &f.broker;
    approve(
        b,
        "t1",
        &page("https://duckduckgo.com/?q=a"),
        ApprovalAnswer::AllowSubdomains(GrantScope::OneHour),
    );
    for (i, url) in [
        "https://html.duckduckgo.com/x",
        "https://duckduckgo.com/y",
        "https://a.b.duckduckgo.com/",
    ]
    .iter()
    .enumerate()
    {
        assert!(
            matches!(
                verdict(b, &format!("t{}", i + 2), &page(url)),
                GateVerdict::Allow { .. }
            ),
            "{url}"
        );
    }
    let grants = b.admin().list().unwrap();
    assert_eq!(grants.len(), 1, "{grants:?}");
    assert_eq!(grants[0].capability.to_string(), format!("net:{DDG}"));
    assert_eq!(grants[0].target, Target::Subdomains);
    assert_eq!(grants[0].mode, Mode::Allow);
    assert_eq!(grants[0].scope, GrantScope::OneHour);
    assert_eq!(grants[0].scope.as_str(), "1h");
}

/// A grant never spans a public suffix: `alice.github.io` is its own registrable domain.
#[test]
fn subdomain_grant_never_covers_public_suffix() {
    let f = fixture();
    let b = &f.broker;
    approve(
        b,
        "t1",
        &page("https://alice.github.io/"),
        ApprovalAnswer::AllowSubdomains(GrantScope::Always),
    );
    let grants = b.admin().list().unwrap();
    assert_eq!(
        grants[0].capability.to_string(),
        "net:https://alice.github.io"
    );
    assert!(asks(verdict(b, "t2", &page("https://bob.github.io/"))));
    assert!(asks(verdict(b, "t3", &page("https://github.io/"))));
}

#[test]
fn subdomain_grant_scheme_and_port_must_match() {
    let f = fixture();
    let b = &f.broker;
    approve(
        b,
        "t1",
        &page("https://duckduckgo.com/"),
        ApprovalAnswer::AllowSubdomains(GrantScope::Always),
    );
    assert!(asks(verdict(b, "t2", &page("http://www.duckduckgo.com/"))));
    assert!(asks(verdict(
        b,
        "t3",
        &page("https://www.duckduckgo.com:8443/")
    )));
    assert!(matches!(
        verdict(b, "t4", &page("https://www.duckduckgo.com/")),
        GateVerdict::Allow { .. }
    ));
}

/// A capability-wide deny on the subdomain's own origin wins over the subdomain grant.
#[test]
fn deny_beats_subdomain_grant() {
    let f = fixture();
    let b = &f.broker;
    approve(
        b,
        "t1",
        &page("https://duckduckgo.com/"),
        ApprovalAnswer::AllowSubdomains(GrantScope::Always),
    );
    grant(
        b,
        Capability::Net {
            origin: "https://html.duckduckgo.com".into(),
        },
        Target::Any,
        Mode::Deny,
    );
    assert!(matches!(
        verdict(b, "t2", &page("https://html.duckduckgo.com/x")),
        GateVerdict::Deny {
            reason: DenyReason::Grant,
            ..
        }
    ));
    assert_eq!(
        b.check(&page("https://html.duckduckgo.com/x"), None),
        Mode::Deny
    );
}

/// Preflight P1: only a `Subdomains` grant of the registrable domain's capability reaches a
/// subdomain. "Allow this site" and a deny on `duckduckgo.com` stay on that exact origin.
#[test]
fn registrable_origin_grants_stay_on_their_origin() {
    let f = fixture();
    let b = &f.broker;
    approve(
        b,
        "t1",
        &page("https://duckduckgo.com/"),
        ApprovalAnswer::AllowSite(GrantScope::Always),
    );
    assert!(asks(verdict(
        b,
        "t2",
        &page("https://html.duckduckgo.com/x")
    )));
    grant(b, net(DDG), Target::Any, Mode::Deny);
    assert!(matches!(
        verdict(b, "t3", &page("https://duckduckgo.com/x")),
        GateVerdict::Deny { .. }
    ));
    assert!(asks(verdict(
        b,
        "t4",
        &page("https://html.duckduckgo.com/x")
    )));
}

/// `AllowSubdomains(Once)` is a lease on the call for the domain and its subdomains; another
/// task still asks.
#[test]
fn allow_subdomains_once_is_lease() {
    let f = fixture();
    let b = &f.broker;
    let a = page("https://duckduckgo.com/?q=a");
    approve(
        b,
        "t1",
        &a,
        ApprovalAnswer::AllowSubdomains(GrantScope::Once),
    );
    let k = allowed(verdict(b, "t1", &a));
    let html = page("https://html.duckduckgo.com/?q=a");
    assert!(b.authorize(&html, None, Some(&k)).is_ok());
    let auth = b.authorize(&a, None, Some(&k)).unwrap();
    assert!(b.covered_by(&auth, &html, false));
    // Never for a hop pinned to a device's address (Task 5 review, Important 1).
    assert!(!b.covered_by(&auth, &html, true));
    assert!(!b.covered_by(&auth, &page("https://duckduckgo.net/"), false));
    assert!(required(b.authorize(&html, None, None)));
    assert!(required(b.authorize(
        &page("https://duckduckgo.net/"),
        None,
        Some(&k)
    )));
    assert!(asks(verdict(b, "t2", &html)));
}

fn net(origin: &str) -> Capability {
    Capability::Net {
        origin: origin.into(),
    }
}

/// Stores a capability-wide (or `target`) grant in `mode`, always.
fn grant(b: &Arc<Broker>, capability: Capability, target: Target, mode: Mode) {
    b.admin()
        .set(GrantSpec {
            capability,
            target,
            mode,
            scope: GrantScope::Always,
        })
        .unwrap();
}

/// A live call `task` whose host call `req` asks on a card pinned to `ip` (`local`: a
/// local-network hop), as egress's redirect loop files it; returns once the card is pending.
async fn pinned_card(
    b: &Arc<Broker>,
    task: &str,
    req: &CapabilityRequest,
    local: bool,
) -> tokio::task::JoinHandle<Result<Authorized, CapabilityError>> {
    let GateVerdict::Allow { lease } = b.gate(task, "write", &[], None).unwrap() else {
        panic!("expected Allow");
    };
    let mut waiting = b.subscribe_waiting();
    let pin = HopPin {
        ip: "192.168.1.2".parse().unwrap(),
        local,
    };
    let asker = {
        let (b, req) = (b.clone(), req.clone());
        tokio::spawn(async move { b.ask(&req, None, Some(&lease), Some(pin)).await })
    };
    waiting
        .wait_for(|t| t.iter().any(|t| t == task))
        .await
        .unwrap();
    asker
}

/// The cards that must not offer "site and subdomains", by task: a POST, a local-network hop,
/// a hop pinned to a LAN device, a `page.test` page (no known public suffix) and an `fs`
/// write. Each would have a registrable domain but for the reason it is listed.
async fn no_domain_cards(
    b: &Arc<Broker>,
) -> Vec<tokio::task::JoinHandle<Result<Authorized, CapabilityError>>> {
    let post = CapabilityRequest::new(
        net(DDG),
        Params::Net {
            method: "POST".into(),
            url: "https://duckduckgo.com/a".into(),
        },
    )
    .unwrap();
    assert!(asks(verdict(b, "post", &post)));
    let lan = page("https://lan.duckduckgo.com/x");
    let local = pinned_card(b, "local", &lan, true).await;
    let pinned = pinned_card(b, "pinned", &lan, false).await;
    assert!(asks(verdict(b, "test", &page("http://page.test/a"))));
    assert!(asks(verdict(b, "fs", &files_write("/files/a.md"))));
    vec![local, pinned]
}

/// Preflight P2: `answer` takes `AllowSubdomains` exactly where `pending` offers it; elsewhere
/// it is `InvalidGrant`, nothing is written and the card stays pending.
#[tokio::test]
async fn allow_subdomains_refused_without_domain() {
    let f = fixture();
    let b = &f.broker;
    let _askers = no_domain_cards(b).await;
    let cards = b.pending().unwrap();
    let tasks: Vec<&str> = cards.iter().map(|c| c.task_id.as_str()).collect();
    assert_eq!(tasks, ["post", "local", "pinned", "test", "fs"]);
    for card in &cards {
        for scope in [GrantScope::Once, GrantScope::Always] {
            let err = b
                .answer(&card.id, ApprovalAnswer::AllowSubdomains(scope))
                .unwrap_err();
            assert!(
                matches!(err, BrokerError::InvalidGrant(_)),
                "{}: {err}",
                card.task_id
            );
        }
    }
    assert_eq!(b.pending().unwrap().len(), 5);
    assert!(b.admin().list().unwrap().is_empty());
}

/// `domain` marks the cards that offer "site and subdomains".
#[tokio::test]
async fn pending_marks_domain() {
    let f = fixture();
    let b = &f.broker;
    assert!(asks(verdict(
        b,
        "ddg",
        &page("https://duckduckgo.com/?q=a")
    )));
    let _askers = no_domain_cards(b).await;
    let marks: Vec<(String, Option<String>)> = b
        .pending()
        .unwrap()
        .into_iter()
        .map(|p| (p.task_id, p.domain))
        .collect();
    let want: Vec<(String, Option<String>)> = [
        ("ddg", Some("duckduckgo.com")),
        ("post", None),
        ("local", None),
        ("pinned", None),
        ("test", None),
        ("fs", None),
    ]
    .into_iter()
    .map(|(t, d)| (t.to_string(), d.map(str::to_string)))
    .collect();
    assert_eq!(marks, want);
}

/// What Settings shows for a subdomain grant.
#[test]
fn subdomain_grant_text() {
    let f = fixture();
    let b = &f.broker;
    approve(
        b,
        "t1",
        &page("https://html.duckduckgo.com/"),
        ApprovalAnswer::AllowSubdomains(GrantScope::Always),
    );
    let grants = b.admin().list().unwrap();
    assert_eq!(grants[0].capability.to_string(), format!("net:{DDG}"));
    assert_eq!(
        subdomains_text(&grants[0].capability),
        "duckduckgo.com and its subdomains"
    );
    assert_eq!(domain_of(DDG).as_deref(), Some("duckduckgo.com"));
    assert_eq!(domain_of("https://html.duckduckgo.com"), None);
}

/// A Settings or restored grant cannot put `Subdomains` on anything but a registrable
/// domain's `net:` origin.
#[test]
fn subdomains_target_only_on_registrable_origin() {
    let f = fixture();
    let admin = f.broker.admin();
    let spec = |capability: Capability, mode: Mode| GrantSpec {
        capability,
        target: Target::Subdomains,
        mode,
        scope: GrantScope::Always,
    };
    for origin in [
        "https://github.io",
        "https://co.uk",
        "https://html.duckduckgo.com",
        "http://page.test",
        "http://127.0.0.1",
    ] {
        assert!(
            matches!(
                admin.set(spec(net(origin), Mode::Allow)),
                Err(BrokerError::InvalidGrant(_))
            ),
            "{origin}"
        );
    }
    assert!(matches!(
        admin.set(spec(net(DDG), Mode::Deny)),
        Err(BrokerError::InvalidGrant(_))
    ));
    assert!(matches!(
        admin.set(spec(
            Capability::Fs {
                mount: Mount::Files,
                op: FsOp::Write
            },
            Mode::Allow
        )),
        Err(BrokerError::InvalidGrant(_))
    ));
    assert!(admin.list().unwrap().is_empty());
    admin.set(spec(net(DDG), Mode::Allow)).unwrap();
    admin
        .set(spec(net("https://example.com:8443"), Mode::Allow))
        .unwrap();
}

/// Task 5 review, Important 1: a `Subdomains` grant never applies to a hop pinned to a
/// device's address: a pinned (not local) hop asks on its own card, and once its pin is stored
/// on the task's approval, even a check that names no pin does not count the grant.
#[tokio::test]
async fn subdomain_grant_never_applies_to_pinned_hop() {
    let f = fixture();
    let b = &f.broker;
    grant(b, net(DDG), Target::Subdomains, Mode::Allow);
    let lan = page("https://lan.duckduckgo.com/x");
    let GateVerdict::Allow { lease } = b.gate("t1", "write", &[], None).unwrap() else {
        panic!("expected Allow");
    };
    assert_eq!(
        b.check(&lan, Some(&lease)),
        Mode::Allow,
        "unpinned: covered"
    );
    let mut waiting = b.subscribe_waiting();
    let pin = HopPin {
        ip: "192.168.1.2".parse().unwrap(),
        local: false,
    };
    let _asker = {
        let (b, req, lease) = (b.clone(), lan.clone(), lease.clone());
        tokio::spawn(async move { b.ask(&req, None, Some(&lease), Some(pin)).await })
    };
    waiting
        .wait_for(|t| t == &["t1".to_string()])
        .await
        .unwrap();
    let cards = b.pending().unwrap();
    assert_eq!(cards.len(), 1, "{cards:?}");
    assert_eq!(cards[0].request, lan);
    assert_eq!(
        b.check(&lan, Some(&lease)),
        Mode::Ask,
        "the stored pin counts"
    );
}

fn mcp(args: serde_json::Value) -> CapabilityRequest {
    CapabilityRequest::new(
        Capability::Mcp {
            server: "docs".into(),
            tool: "search".into(),
        },
        Params::mcp(args),
    )
    .unwrap()
}

/// Plan 2e decision 2: "Once" covers exactly the card's arguments (as text; built from a `Value`, key order aside); "Always"
/// covers the tool with any arguments.
#[test]
fn once_exact_args_lasting_any() {
    let f = fixture();
    let b = &f.broker;
    let x = mcp(serde_json::json!({"q": "x", "n": 1}));
    let x_reordered: serde_json::Value = serde_json::from_str(r#"{"n":1,"q":"x"}"#).unwrap();
    let y = mcp(serde_json::json!({"q": "y"}));
    assert_eq!(b.check(&x, None), Mode::Ask);
    let k = lease(b, "t1", &x);
    assert_eq!(b.check(&x, Some(&k)), Mode::Allow);
    assert_eq!(b.check(&mcp(x_reordered), Some(&k)), Mode::Allow);
    assert_eq!(b.check(&y, Some(&k)), Mode::Ask);
    assert!(required(b.authorize(&y, None, Some(&k))));
    approve(b, "t2", &y, ApprovalAnswer::Allow(GrantScope::Always));
    assert_eq!(b.check(&x, None), Mode::Allow);
    assert_eq!(b.check(&y, None), Mode::Allow);
    assert_eq!(
        b.check(&mcp(serde_json::json!({"q": "z"})), None),
        Mode::Allow
    );
    let grants = b.admin().list().unwrap();
    let lasting: Vec<_> = grants
        .iter()
        .filter(|g| g.scope == GrantScope::Always)
        .collect();
    assert_eq!(lasting.len(), 1);
    assert_eq!(lasting[0].target, Target::Any);
}

/// The read-only defaults are set at run time: a tool the server marks read-only is allowed
/// until the server is forgotten.
#[test]
fn read_only_defaults_dynamic() {
    let f = fixture();
    let b = &f.broker;
    let req = mcp(serde_json::json!({"q": "x"}));
    assert_eq!(b.check(&req, None), Mode::Ask);
    b.set_mcp_read_only("docs", vec!["search".into()]);
    assert_eq!(b.check(&req, None), Mode::Allow);
    // Replacing the server's set drops its other tools.
    b.set_mcp_read_only("docs", vec!["other".into()]);
    assert_eq!(b.check(&req, None), Mode::Ask);
    b.set_mcp_read_only("docs", vec!["search".into()]);
    b.set_mcp_read_only("wiki", vec!["search".into()]);
    b.forget_mcp("docs");
    assert_eq!(b.check(&req, None), Mode::Ask);
}

/// Fix round 1: a "Once" answer to an MCP request with no arguments (`{}`, or capability scope
/// built by Rust) never covers a call with other arguments.
#[test]
fn once_without_args_binds_exactly() {
    let f = fixture();
    let b = &f.broker;
    let x = mcp(serde_json::json!({"q": "x"}));
    let empty = mcp(serde_json::json!({}));
    let k = lease(b, "t1", &empty);
    assert_eq!(b.check(&empty, Some(&k)), Mode::Allow);
    assert!(required(b.authorize(&x, None, Some(&k))));
    let scope = CapabilityRequest::new(
        Capability::Mcp {
            server: "docs".into(),
            tool: "search".into(),
        },
        Params::None,
    )
    .unwrap();
    let k = lease(b, "t2", &scope);
    assert_eq!(b.check(&scope, Some(&k)), Mode::Allow);
    assert!(required(b.authorize(&x, None, Some(&k))));
    assert!(required(b.authorize(&empty, None, Some(&k))));
}

/// C19: the broker's provider list is swapped whole; a concurrent reader never sees half an
/// update, and `model:<p>` is allowed for exactly the providers listed.
#[test]
fn model_providers_swap_atomic() {
    let f = fixture();
    let ab = vec!["a".to_string(), "b".to_string()];
    let cd = vec!["c".to_string(), "d".to_string()];
    f.broker.set_model_providers(ab.clone());
    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    // The swaps start once the reader is reading: under load they could all finish before the
    // reader thread first ran.
    let reading = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let reader = {
        let (broker, done, reading) = (f.broker.clone(), done.clone(), reading.clone());
        let (ab, cd) = (ab.clone(), cd.clone());
        std::thread::spawn(move || {
            let mut reads = 0u64;
            while !done.load(std::sync::atomic::Ordering::Relaxed) {
                let list = broker.model_providers();
                reading.store(true, std::sync::atomic::Ordering::Relaxed);
                assert!(*list == ab || *list == cd, "half an update: {list:?}");
                reads += 1;
            }
            reads
        })
    };
    while !reading.load(std::sync::atomic::Ordering::Relaxed) {
        std::thread::yield_now();
    }
    let model = |p: &str| {
        CapabilityRequest::new(
            Capability::Model {
                provider: p.to_string(),
            },
            Params::None,
        )
        .unwrap()
    };
    for i in 0..10_000 {
        let list = if i % 2 == 0 { &cd } else { &ab };
        f.broker.set_model_providers(list.clone());
        if i % 500 == 0 {
            for p in ["a", "b", "c", "d", "e"] {
                let want = if list.iter().any(|l| l == p) {
                    Mode::Allow
                } else {
                    Mode::Deny
                };
                assert_eq!(f.broker.check(&model(p), None), want, "{p} after {list:?}");
            }
        }
    }
    done.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(reader.join().unwrap() > 0);
}
