//! The broker: grants, scopes, checks and approvals (Phase 1a Task 8, spec §7.3), in verbs and
//! paths (Phase 6 design "Requests", "Grants", "Answers mint", "Inbox notices").

use std::path::Path;
use std::sync::{Arc, Barrier};

use pidroid_core::broker::capability::{Defaults, Mode};
use pidroid_core::broker::card::{card_description, card_details, card_what};
use pidroid_core::broker::path::{self, Match, ResourcePath, Verb};
use pidroid_core::broker::site::{domain_of, subdomain_origin};
use pidroid_core::broker::GrantKind;
use pidroid_core::broker::{
    local_day, ApprovalAnswer, ApprovalChannel, ApprovalId, Authorized, Broker, BrokerError,
    CapabilityError, Clock, DenyReason, GateVerdict, GrantScope, GrantSpec, HopPin, ManualClock,
    Request, ENDED_BEFORE_ANSWER, MAX_CAPABILITY_NOTICES,
};
use pidroid_core::policy::{NoticeKind, PolicyStore};
use proptest::prelude::*;
use serde_json::{json, Value};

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

fn p(s: &str) -> ResourcePath {
    path::parse(s).unwrap_or_else(|e| panic!("{s}: {e:?}"))
}

/// `verb` on the VFS path `vfs`.
fn fs(verb: Verb, vfs: &str) -> Request {
    Request::fs(verb, vfs).unwrap()
}

fn files_write(vfs: &str) -> Request {
    fs(Verb::Write, vfs)
}

/// `read` on the origin path of `origin` (origin scope, as `request_grant` asks for it).
fn net_origin(origin: &str) -> Request {
    Request::net_origin(Verb::Read, origin).unwrap()
}

/// A `GET` of `url`.
fn page(url: &str) -> Request {
    Request::net("GET", url).unwrap()
}

/// A grant spec with no conversation or label.
fn spec(verb: Verb, path: &str, matching: Match, mode: Mode, scope: GrantScope) -> GrantSpec {
    GrantSpec {
        verb,
        path: p(path),
        matching,
        kind: GrantKind::Plain,
        mode,
        scope,
        conversation: None,
        label: None,
    }
}

/// Stores an `Always` grant of `verb` on `path` (prefix) in `mode`.
fn grant(b: &Arc<Broker>, verb: Verb, path: &str, mode: Mode) -> i64 {
    b.admin()
        .set(spec(verb, path, Match::Prefix, mode, GrantScope::Always))
        .unwrap()
}

/// Gates `req` for `task` and answers the approval it creates.
fn approve(b: &Broker, task: &str, req: &Request, answer: ApprovalAnswer) -> ApprovalId {
    let GateVerdict::Ask { approval_id } = b
        .gate(task, None, None, "write", std::slice::from_ref(req), None)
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
    assert_eq!(b.check(&fs(Verb::Write, "/workspace/a"), None), Mode::Allow);
    assert_eq!(b.check(&fs(Verb::Read, "/files/a"), None), Mode::Allow);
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
fn lease_with_id(b: &Broker, task: &str, req: &Request) -> (ApprovalId, String) {
    let id = approve(b, task, req, ApprovalAnswer::Allow(GrantScope::Once));
    let token = allowed(
        b.gate(task, None, None, "write", std::slice::from_ref(req), None)
            .unwrap(),
    );
    (id, token)
}

/// [`lease_with_id`]'s lease token.
fn lease(b: &Broker, task: &str, req: &Request) -> String {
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
        b.gate("t1", None, None, "write", std::slice::from_ref(&req), None)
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
        .gate("t1", None, None, "write", std::slice::from_ref(&req), None)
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
        b.gate("t1", None, None, "write", std::slice::from_ref(&req), None)
            .unwrap(),
    );
    f.clock.advance_ms(10 * MIN - 1_000);
    b.authorize(&req, None, Some(&k)).unwrap();
    // A later gate for the same call does not extend it.
    allowed(
        b.gate("t1", None, None, "write", std::slice::from_ref(&req), None)
            .unwrap(),
    );
    f.clock.advance_ms(2_000);
    assert!(required(b.authorize(&req, None, Some(&k))));
}

/// A deny at the family root wins over a lease.
#[test]
fn family_root_deny_beats_lease() {
    let f = fixture();
    let b = &f.broker;
    let req = files_write("/files/a.md");
    let k = lease(b, "t1", &req);
    grant(b, Verb::Write, "/fs/files", Mode::Deny);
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
            admin.set(spec(
                Verb::Write,
                "/fs/files",
                Match::Prefix,
                mode,
                GrantScope::Once
            )),
            Err(BrokerError::InvalidGrant(_))
        ));
    }
    assert!(admin.list().unwrap().is_empty());
}

/// A Once lease covers its card's exact request only: a redirect hop to another page asks on
/// its own card. "Allow this site" once is a lease on the origin, which covers the hops.
#[test]
fn lease_covers_redirect_hops() {
    let f = fixture();
    let b = &f.broker;
    let first = page("https://a.example/start");
    let hop = page("https://a.example/next");
    let k = lease(b, "t1", &first);
    let auth = b.authorize(&first, None, Some(&k)).unwrap();
    assert!(!b.covered_by(&auth, &hop, false, Some(&k)));
    assert!(required(b.authorize(&hop, None, Some(&k))));

    approve(b, "t2", &first, ApprovalAnswer::AllowSite(GrantScope::Once));
    let k = allowed(
        b.gate(
            "t2",
            None,
            None,
            "write",
            std::slice::from_ref(&first),
            None,
        )
        .unwrap(),
    );
    let auth = b.authorize(&first, None, Some(&k)).unwrap();
    assert!(b.covered_by(&auth, &hop, false, Some(&k)));
    assert!(!b.covered_by(&auth, &page("https://b.example/x"), false, Some(&k)));
    b.authorize(&hop, None, Some(&k)).unwrap();
    assert!(required(b.authorize(&hop, None, None)));
}

#[test]
fn one_hour_expires() {
    let f = fixture();
    let b = &f.broker;
    let req = files_write("/files/a.md");
    let answer = ApprovalAnswer::Allow(GrantScope::OneHour);
    minted(b, "t1", "write", &req, answer);
    let again = |task: &str| {
        b.gate(
            task,
            Some("42"),
            Some("42"),
            "write",
            std::slice::from_ref(&req),
            None,
        )
        .unwrap()
    };
    f.clock.advance_ms(59 * MIN);
    allowed(again("t2"));
    allowed(again("t3"));
    f.clock.advance_ms(2 * MIN);
    assert!(matches!(again("t4"), GateVerdict::Ask { .. }));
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
    admin
        .set(spec(
            Verb::Write,
            "/fs/files/a.md",
            Match::Exact,
            Mode::Allow,
            GrantScope::Always,
        ))
        .unwrap();
    assert_eq!(b.check(&files_write("/files/a.md"), None), Mode::Allow);
    assert_eq!(b.check(&files_write("/files/a.md/x"), None), Mode::Ask);
    assert_eq!(b.check(&files_write("/files/b.md"), None), Mode::Ask);
    admin
        .set(spec(
            Verb::Write,
            "/fs/files/a",
            Match::Prefix,
            Mode::Allow,
            GrantScope::Always,
        ))
        .unwrap();
    assert_eq!(b.check(&files_write("/files/a"), None), Mode::Allow);
    assert_eq!(b.check(&files_write("/files/a/x"), None), Mode::Allow);
    assert_eq!(b.check(&files_write("/files/ab"), None), Mode::Ask);
    // Another verb is another grant.
    assert_eq!(b.check(&fs(Verb::Read, "/files/a/x"), None), Mode::Allow);
    assert_eq!(b.check(&fs(Verb::Read, "/shared/a/x"), None), Mode::Ask);
}

#[test]
fn family_root_deny_beats_exact_allow() {
    let f = fixture();
    let b = &f.broker;
    b.admin()
        .set(spec(
            Verb::Write,
            "/fs/files/a.md",
            Match::Exact,
            Mode::Allow,
            GrantScope::Always,
        ))
        .unwrap();
    grant(b, Verb::Write, "/fs/files", Mode::Deny);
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
    grant(b, Verb::Write, "/fs/files/proj", Mode::Allow);
    assert_eq!(
        b.check(&files_write("/files/proj/a/b.md"), None),
        Mode::Allow
    );
    assert_eq!(b.check(&files_write("/files/projx"), None), Mode::Ask);
}

/// A use whose default is `Deny` is never allowed: no grant of it can be set, and it stays
/// denied.
#[test]
fn always_allow_cannot_open_default_deny_capabilities() {
    let f = fixture();
    let b = &f.broker;
    for (root, vfs) in [
        ("/fs/inbox", "/inbox/a.md"),
        ("/fs/extensions", "/extensions/x/manifest.json"),
        ("/fs/resources", "/resources/a"),
    ] {
        assert!(matches!(
            b.admin().set(spec(
                Verb::Write,
                root,
                Match::Prefix,
                Mode::Allow,
                GrantScope::Always
            )),
            Err(BrokerError::InvalidGrant(_))
        ));
        let req = files_write(vfs);
        assert_eq!(b.check(&req, None), Mode::Deny, "{vfs}");
        assert!(matches!(
            b.authorize(&req, None, None),
            Err(CapabilityError::Denied(_))
        ));
    }
    assert!(b.admin().list().unwrap().is_empty());
}

#[test]
fn allow_beats_family_root_ask() {
    let f = fixture();
    let b = &f.broker;
    grant(b, Verb::Write, "/fs/workspace", Mode::Ask);
    grant(b, Verb::Write, "/fs/workspace/ok", Mode::Allow);
    let ws = |v: &str| fs(Verb::Write, v);
    assert_eq!(b.check(&ws("/workspace/ok/x"), None), Mode::Allow);
    assert_eq!(b.check(&ws("/workspace/other"), None), Mode::Ask);
}

#[test]
fn lasting_allow_used_before_once() {
    let f = fixture();
    let b = &f.broker;
    let req = files_write("/files/a.md");
    let k = lease(b, "t1", &req);
    let lasting = grant(b, Verb::Write, "/fs/files", Mode::Allow);
    let auth = b.authorize(&req, None, Some(&k)).unwrap();
    assert_eq!(auth.grant_id, Some(lasting));
}

#[test]
fn gate_idempotent_and_attempts() {
    let f = fixture();
    let b = &f.broker;
    let req = files_write("/files/a.md");
    let reqs = std::slice::from_ref(&req);
    let first = b.gate("t1", None, None, "write", reqs, None).unwrap();
    let again = b.gate("t1", None, None, "write", reqs, None).unwrap();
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
    let k = allowed(b.gate("t1", None, None, "write", reqs, None).unwrap());
    b.authorize(&req, None, Some(&k)).unwrap();
    b.cancel_task("t1").unwrap();
    let GateVerdict::Ask { approval_id: id2 } =
        b.gate("t1", None, None, "write", reqs, None).unwrap()
    else {
        panic!("expected a new Ask");
    };
    assert_ne!(id1, id2);
}

#[test]
fn gate_creates_one_approval_per_unallowed_request() {
    let f = fixture();
    let b = &f.broker;
    let reqs = [
        fs(Verb::Write, "/workspace/x"),
        files_write("/files/a.md"),
        files_write("/files/b.md"),
    ];
    let GateVerdict::Ask { approval_id } = b.gate("t1", None, None, "write", &reqs, None).unwrap()
    else {
        panic!("expected Ask");
    };
    let pending = b.pending().unwrap();
    assert_eq!(pending.len(), 2);
    assert_eq!(pending[0].id, approval_id);
    assert_eq!(pending[0].request, reqs[1]);
    b.answer(&approval_id, ApprovalAnswer::Allow(GrantScope::Once))
        .unwrap();
    let GateVerdict::Ask { approval_id: next } =
        b.gate("t1", None, None, "write", &reqs, None).unwrap()
    else {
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
    // A deny lease of the call, at the family root: no lasting grant.
    assert!(b
        .admin()
        .list()
        .unwrap()
        .iter()
        .all(|g| g.scope == GrantScope::Once));
    let reqs = std::slice::from_ref(&req);
    assert_eq!(
        b.gate("t1", None, None, "write", reqs, None).unwrap(),
        GateVerdict::Deny {
            capability: "write /fs/files/a.md".into(),
            reason: DenyReason::Answer,
        }
    );
    assert!(b.pending().unwrap().is_empty());
    assert!(matches!(
        b.gate("t2", None, None, "write", reqs, None).unwrap(),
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
    assert_eq!(grants[0].path, p("/fs/files"));
    assert_eq!(grants[0].matching, Match::Prefix);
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
        let GateVerdict::Ask { approval_id } =
            b.gate("t1", None, None, "write", &reqs, None).unwrap()
        else {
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
    let GateVerdict::Allow { lease } = b.gate("t1", None, None, "write", &[], None).unwrap() else {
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
    let GateVerdict::Allow { lease } = b.gate("t2", None, None, "write", &[], None).unwrap() else {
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
            .gate(
                &format!("t{i}"),
                None,
                None,
                "write",
                std::slice::from_ref(&req),
                None,
            )
            .unwrap();
        assert!(matches!(v, GateVerdict::Ask { .. }), "{v:?}");
    }
    let GateVerdict::Allow { lease } = b.gate("live", None, None, "write", &[], None).unwrap()
    else {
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
        let GateVerdict::Allow { lease } = b.gate(task, None, None, "write", &[], None).unwrap()
        else {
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
    let GateVerdict::Allow { lease } = b
        .gate("t1", None, None, "render_ui", &[Request::surface()], None)
        .unwrap()
    else {
        panic!("expected Allow");
    };
    let req = page("https://a.example/x");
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
    let req = page("https://a.example/x");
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

/// The request a refusal names, past the deny reason (Task 5 M2; `media.rs` reads it).
#[test]
fn refused_capability_skips_the_deny_reason() {
    for what in [
        "read /net/http/test.a/x",
        "Denied by the user: read /net/http/test.a/x",
        "Blocked by a permission setting: read /net/http/test.a/x",
        "Not allowed: read /net/http/test.a/x",
    ] {
        assert_eq!(
            DenyReason::refused_capability(what),
            "read /net/http/test.a/x",
            "{what}"
        );
    }
}

#[test]
fn unknown_denied() {
    let f = fixture();
    let req = files_write("/extensions/x");
    let err = f.broker.authorize(&req, None, None).unwrap_err();
    assert!(matches!(err, CapabilityError::Denied(_)));
    assert_eq!(
        err.to_string(),
        "CapabilityDenied: Not allowed: write /fs/extensions/x"
    );
}

#[test]
fn pending_capped() {
    let f = fixture();
    let b = &f.broker;
    let reqs = [files_write("/files/a.md")];
    for i in 0..100 {
        let v = b
            .gate(&format!("t{i}"), None, None, "write", &reqs, None)
            .unwrap();
        assert!(matches!(v, GateVerdict::Ask { .. }));
    }
    assert_eq!(
        b.gate("t100", None, None, "write", &reqs, None).unwrap(),
        GateVerdict::Required {
            capability: "write /fs/files/a.md".into()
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
    b.gate(
        "t1",
        None,
        None,
        "write",
        &[files_write("/files/a.md")],
        Some(says),
    )
    .unwrap();
    let p = &b.pending().unwrap()[0];
    assert_eq!(p.agent_says.as_ref().unwrap().chars().count(), 500);
    assert_eq!(p.tool, "write");
    assert_eq!(p.task_id, "t1");
    assert_eq!(p.created_ms, NOON);
    assert_eq!(p.description, "Change or delete files at /files/a.md");
}

#[test]
fn answers_are_delivered_once_and_not_twice() {
    let f = fixture();
    let b = &f.broker;
    let req = files_write("/files/a.md");
    let GateVerdict::Ask { approval_id } = b.gate("t1", None, None, "write", &[req], None).unwrap()
    else {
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
        .gate("t1", None, None, "write", std::slice::from_ref(&req), None)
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
    let id = grant(b, Verb::Read, "/net/https/example.a/", Mode::Allow);
    assert_eq!(b.check(&net_origin("https://a.example"), None), Mode::Allow);
    assert_eq!(b.check(&page("https://a.example/x"), None), Mode::Allow);
    admin.revoke(id).unwrap();
    assert_eq!(b.check(&net_origin("https://a.example"), None), Mode::Ask);
    let revoked = f
        .store
        .audit_tail(10)
        .unwrap()
        .into_iter()
        .find(|r| r.kind == "GrantRevoked")
        .unwrap();
    assert_eq!(revoked.detail["verb"], "read");
    assert_eq!(revoked.detail["path"], "/net/https/example.a/");
    assert_eq!(revoked.detail["match"], "prefix");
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
        .set(spec(
            Verb::Write,
            "/ui/surfaces",
            Match::Prefix,
            Mode::Deny,
            GrantScope::Always,
        ))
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
    // A relative path, an unknown mount. A traversal is resolved before the mount is read, so
    // the request names the mount it ends in.
    assert_eq!(
        Request::fs(Verb::Write, "/files/a/../../workspace/x")
            .unwrap()
            .path(),
        &p("/fs/workspace/x")
    );
    assert!(Request::fs(Verb::Write, "relative").is_err());
    assert!(Request::fs(Verb::Write, "/sdcard/a").is_err());
    // A non-canonical path given whole.
    for bad in [
        "/fs/files//a",
        "/fs/files/./a",
        "/fs/files/a//",
        "/fs/files/",
        "/net/https/A.example/",
    ] {
        assert!(path::parse(bad).is_err(), "{bad}");
    }
    // A URL whose path is not the request's.
    assert!(Request::new(
        Verb::Read,
        p("/net/https/example.a/x"),
        Some(json!({"method": "GET", "url": "https://b.example/x"}))
    )
    .is_err());
    // In-mount paths are normalized, net URLs and methods too.
    assert_eq!(
        Request::fs(Verb::Write, "/files//a/./b/../c")
            .unwrap()
            .path(),
        &p("/fs/files/a/c")
    );
    let r = Request::net("post", "HTTPS://A.EXAMPLE/x/../y").unwrap();
    assert_eq!(r.path(), &p("/net/https/example.a/y"));
    assert_eq!(r.method(), Some("POST"));
    assert_eq!(r.url(), Some("https://a.example/y"));
    assert_eq!(r.verb(), Verb::Call);
}

#[test]
fn nested_gate_honours_deny_once() {
    let f = fixture();
    let b = &f.broker;
    let req = files_write("/files/a.md");
    approve(b, "t1", &req, ApprovalAnswer::Deny(GrantScope::Once));
    assert_eq!(
        b.gate("t1", None, None, "write", std::slice::from_ref(&req), None)
            .unwrap(),
        GateVerdict::Deny {
            capability: "write /fs/files/a.md".into(),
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
    let gate = |task: &str, req: Request| {
        b.gate(task, None, None, "write", std::slice::from_ref(&req), None)
            .unwrap()
    };
    assert_eq!(
        gate("t1", files_write("/extensions/a")),
        GateVerdict::Deny {
            capability: "write /fs/extensions/a".into(),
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
            capability: "write /fs/files/b.md".into(),
            reason: DenyReason::Answer,
        }
    );

    grant(b, Verb::Write, "/fs/files", Mode::Deny);
    assert_eq!(
        gate("t1", files_write("/files/a")),
        GateVerdict::Deny {
            capability: "write /fs/files/a".into(),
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
            b.gate(task, None, None, "write", std::slice::from_ref(&req), None)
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
        .gate(
            "t1",
            None,
            None,
            "write",
            &[files_write("/files/a.md")],
            None,
        )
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

proptest! {
    #[test]
    fn prop_prefix_never_covers_sibling(s in "[a-zA-Z0-9._-]{1,20}", t in "[^/\u{0}][^\u{0}]{0,20}") {
        let grant = format!("/fs/files/{s}");
        // A request's path is normalized: only paths that already are say anything here.
        let request = |vfs: String| {
            Request::fs(Verb::Read, &vfs)
                .ok()
                .filter(|r| r.path().vfs_path() == Some(vfs.as_str()))
        };
        let sibling = request(format!("/files/{s}{t}"));
        let child = request(format!("/files/{s}/{t}"));
        prop_assume!(sibling.is_some() && child.is_some());
        let (sibling, child) = (sibling.unwrap(), child.unwrap());
        let Ok(grant) = path::parse(&grant) else { return Ok(()) };
        prop_assert!(!path::covers(&grant, Match::Prefix, sibling.path()), "covers sibling {:?}", sibling);
        prop_assert!(path::covers(&grant, Match::Prefix, child.path()), "misses child {:?}", child);
    }
}

/// Creating, answering and cancelling approvals each bump the broker's change counter.
#[test]
fn subscribe_bumps_on_approval_changes() {
    let f = fixture();
    let mut rx = f.broker.subscribe();
    rx.borrow_and_update();
    let req = files_write("/files/a");
    let GateVerdict::Ask { approval_id } = f
        .broker
        .gate("t1", None, None, "write", std::slice::from_ref(&req), None)
        .unwrap()
    else {
        panic!("expected ask")
    };
    assert!(rx.has_changed().unwrap());
    rx.borrow_and_update();
    // The same gate again creates nothing.
    f.broker
        .gate("t1", None, None, "write", std::slice::from_ref(&req), None)
        .unwrap();
    assert!(!rx.has_changed().unwrap());
    f.broker
        .answer(&approval_id, ApprovalAnswer::Deny(GrantScope::Once))
        .unwrap();
    assert!(rx.has_changed().unwrap());
    rx.borrow_and_update();
    f.broker
        .gate("t2", None, None, "write", &[req], None)
        .unwrap();
    rx.borrow_and_update();
    assert_eq!(f.broker.cancel_task("t2").unwrap(), 1);
    assert!(rx.has_changed().unwrap());
}

/// A denial (by default or by a deny grant) needs no prompt: it is audited, never noticed.
#[test]
fn denials_add_no_notice() {
    let f = fixture();
    let b = &f.broker;
    assert!(matches!(
        b.authorize(&Request::model("other").unwrap(), None, None),
        Err(CapabilityError::Denied(_))
    ));
    grant(b, Verb::Read, "/net/https/example.a/", Mode::Deny);
    assert!(matches!(
        b.authorize(&page("https://a.example/x"), None, None),
        Err(CapabilityError::Denied(_))
    ));
    assert!(f.store.notices().unwrap().is_empty());
    let denied: Vec<_> = f
        .store
        .audit_tail(10)
        .unwrap()
        .into_iter()
        .filter(|r| r.kind == "CapabilityDenied")
        .collect();
    assert_eq!(denied.len(), 2);
    // The audit names the verb and the target path (no query), newest first.
    assert_eq!(denied[0].detail["verb"], "read");
    assert_eq!(denied[0].detail["path"], "/net/https/example.a/x");
    assert_eq!(denied[1].detail["verb"], "call");
    assert_eq!(denied[1].detail["path"], "/model/other");
}

/// At most `MAX_CAPABILITY_NOTICES` capability notices a day, then one overflow notice; the
/// next day starts again.
#[test]
fn capability_notices_capped_per_day() {
    let f = fixture();
    let b = &f.broker;
    let refuse = |i: usize| {
        let o = format!("https://a{i}.example");
        let req = page(&format!("{o}/x"));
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

/// "Allow this site": a page request's answer grants `read` on its origin path, so another
/// task's request for another page of it is allowed with no card.
#[test]
fn allow_site_mints_origin_grant() {
    let f = fixture();
    let b = &f.broker;
    approve(
        b,
        "t1",
        &page("https://a.example/a"),
        ApprovalAnswer::AllowSite(GrantScope::Always),
    );
    assert!(matches!(
        b.gate(
            "t2",
            None,
            None,
            "write",
            &[page("https://a.example/b")],
            None
        )
        .unwrap(),
        GateVerdict::Allow { .. }
    ));
    let grants = b.admin().list().unwrap();
    assert_eq!(grants.len(), 1, "{grants:?}");
    assert_eq!(grants[0].verb, Verb::Read);
    assert_eq!(grants[0].path, p("/net/https/example.a/"));
    assert_eq!(grants[0].matching, Match::Prefix);
    assert_eq!(grants[0].mode, Mode::Allow);
    assert_eq!(grants[0].scope, GrantScope::Always);
    // A read grant: a POST to the site still asks.
    let post = Request::net("POST", "https://a.example/b").unwrap();
    assert_eq!(b.check(&post, None), Mode::Ask);
}

/// `AllowSite(Once)` is a lease on the call for the whole origin; other tasks still ask.
#[test]
fn allow_site_once_lease_covers_origin() {
    let f = fixture();
    let b = &f.broker;
    let a = page("https://a.example/a");
    approve(b, "t1", &a, ApprovalAnswer::AllowSite(GrantScope::Once));
    let k = allowed(
        b.gate("t1", None, None, "write", std::slice::from_ref(&a), None)
            .unwrap(),
    );
    let other_page = page("https://a.example/b");
    assert!(b.authorize(&other_page, None, Some(&k)).is_ok());
    assert!(required(b.authorize(&other_page, None, None)));
    // No wider than the origin.
    assert!(required(b.authorize(
        &page("https://b.example/a"),
        None,
        Some(&k)
    )));
}

/// Only a page request (`read /net/…` with a URL) can be allowed for its site; anything else
/// is refused before anything is written, and the card stays pending.
#[test]
fn allow_site_refused_for_non_page_request() {
    let f = fixture();
    let b = &f.broker;
    let reqs = [
        files_write("/files/a.md"),
        net_origin("https://a.example"),
        Request::net("POST", "https://a.example/a").unwrap(),
    ];
    for (i, req) in reqs.iter().enumerate() {
        let task = format!("t{i}");
        let GateVerdict::Ask { approval_id } = b
            .gate(&task, None, None, "write", std::slice::from_ref(req), None)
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
    let req = page("https://a.example/a");
    let GateVerdict::Ask { approval_id } = b
        .gate(
            "t1",
            None,
            None,
            "request_grant",
            std::slice::from_ref(&req),
            None,
        )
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
        page("https://a.example/a"),
        net_origin(o),
        files_write("/files/a.md"),
    ];
    for (i, req) in reqs.iter().enumerate() {
        b.gate(
            &format!("t{i}"),
            None,
            None,
            "write",
            std::slice::from_ref(req),
            None,
        )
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
/// The domain form of `duckduckgo.com`: the site and its subdomains.
const DDG_DOMAIN: &str = "/net/https/com.duckduckgo";

/// The verdict of a fresh task `task` that declares `req`.
fn verdict(b: &Broker, task: &str, req: &Request) -> GateVerdict {
    b.gate(task, None, None, "write", std::slice::from_ref(req), None)
        .unwrap()
}

fn asks(v: GateVerdict) -> bool {
    matches!(v, GateVerdict::Ask { .. })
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

/// `AllowSubdomains` on a page card grants `read` on the registrable domain's domain form
/// (prefix): every subdomain's page, and the domain's own, is allowed with no card.
#[test]
fn allow_subdomains_covers_registrable_domain() {
    let f = fixture();
    let b = &f.broker;
    approve(
        b,
        "t1",
        &page("https://duckduckgo.com/?q=a"),
        ApprovalAnswer::AllowSubdomains(GrantScope::Always),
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
    assert_eq!(grants[0].verb, Verb::Read);
    assert_eq!(grants[0].path, p(DDG_DOMAIN));
    assert_eq!(grants[0].matching, Match::Prefix);
    assert_eq!(grants[0].mode, Mode::Allow);
    assert_eq!(grants[0].scope, GrantScope::Always);
    assert_eq!(grants[0].scope.as_str(), "always");
    // Never a sibling name that only starts the same.
    assert!(asks(verdict(
        b,
        "t9",
        &page("https://duckduckgo.community/")
    )));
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
    assert_eq!(grants[0].path, p("/net/https/io.github.alice"));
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

/// A deny at the subdomain's own origin wins over the domain grant.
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
    grant(b, Verb::Read, "/net/https/com.duckduckgo.html/", Mode::Deny);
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

/// Preflight P1: only a domain-form grant reaches a subdomain. "Allow this site" and a deny on
/// `duckduckgo.com` stay on that exact origin.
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
    grant(b, Verb::Read, "/net/https/com.duckduckgo/", Mode::Deny);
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
    assert!(b.covered_by(&auth, &html, false, Some(&k)));
    // Never for a hop pinned to a device's address (Task 5 review, Important 1).
    assert!(!b.covered_by(&auth, &html, true, Some(&k)));
    assert!(!b.covered_by(&auth, &page("https://duckduckgo.net/"), false, Some(&k)));
    assert!(required(b.authorize(&html, None, None)));
    assert!(required(b.authorize(
        &page("https://duckduckgo.net/"),
        None,
        Some(&k)
    )));
    assert!(asks(verdict(b, "t2", &html)));
}

/// A live call `task` whose host call `req` asks on a card pinned to `ip` (`local`: a
/// local-network hop), as egress's redirect loop files it; returns once the card is pending.
async fn pinned_card(
    b: &Arc<Broker>,
    task: &str,
    req: &Request,
    local: bool,
) -> tokio::task::JoinHandle<Result<Authorized, CapabilityError>> {
    let GateVerdict::Allow { lease } = b.gate(task, None, None, "write", &[], None).unwrap() else {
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
    let post = Request::net("POST", "https://duckduckgo.com/a").unwrap();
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
    assert_eq!(grants[0].path, p(DDG_DOMAIN));
    assert_eq!(
        pidroid_core::broker::card::grant_sentence(&grants[0]),
        "Open pages on duckduckgo.com and its subdomains"
    );
    assert_eq!(domain_of(DDG).as_deref(), Some("duckduckgo.com"));
    assert_eq!(domain_of("https://html.duckduckgo.com"), None);
}

/// Task 5 review, Important 1: a `Subdomains` grant never applies to a hop pinned to a
/// device's address: a pinned (not local) hop asks on its own card, and once its pin is stored
/// on the task's approval, even a check that names no pin does not count the grant.
#[tokio::test]
async fn subdomain_grant_never_applies_to_pinned_hop() {
    let f = fixture();
    let b = &f.broker;
    grant(b, Verb::Read, DDG_DOMAIN, Mode::Allow);
    let lan = page("https://lan.duckduckgo.com/x");
    let GateVerdict::Allow { lease } = b.gate("t1", None, None, "write", &[], None).unwrap() else {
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

fn mcp(args: serde_json::Value) -> Request {
    Request::new(Verb::Call, p("/mcp/docs/search"), Some(args)).unwrap()
}

/// A threaded schedule card offers no "This conversation"; the whole prompt is on the card.
#[test]
fn schedule_card_in_a_thread_and_whole_text() {
    let f = fixture();
    let b = &f.broker;
    let prompt = format!("{}END-OF-PROMPT", "p".repeat(3_987));
    let args = json!({"label": "x", "when": "in 2h", "message": "m", "prompt": prompt});
    let r = Request::schedule("42", args).unwrap();
    let GateVerdict::Ask { approval_id } = b
        .gate("s2", Some("42"), Some("42"), "schedule_create", &[r], None)
        .unwrap()
    else {
        panic!("a schedule asks");
    };
    let card = b.pending().unwrap().pop().unwrap();
    assert!(card.once_allowed && card.conversation_allowed && !card.always_allowed);
    let rows = pidroid_core::broker::card::card_details(&card.request, None);
    let shown = &rows.iter().find(|(k, _)| k == "Prompt").unwrap().1;
    assert_eq!(shown.chars().count(), 4_000);
    assert!(shown.ends_with("END-OF-PROMPT"));
    assert!(matches!(
        b.answer(&approval_id, ApprovalAnswer::Allow(GrantScope::Always)),
        Err(BrokerError::InvalidGrant(_))
    ));
    // With no message or prompt the card has no such rows.
    let bare = Request::schedule("42", json!({"label": "x", "when": "in 2h"})).unwrap();
    let rows = pidroid_core::broker::card::card_details(&bare, None);
    let names: Vec<&str> = rows.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(names, ["Label", "When", "Starts", "Reports back"]);
    assert_eq!(rows[2].1, "when due");
    assert_eq!(rows[3].1, "no");
    // An empty message or prompt is no schedule request.
    for k in ["message", "prompt"] {
        let args = json!({"label": "x", "when": "in 2h", k: ""});
        assert!(Request::schedule("42", args).is_err(), "{k}");
    }
}

/// A schedule's optional `zone` must be a known IANA zone of at most 64 characters; the card's rows are unchanged.
#[test]
fn schedule_zone_is_checked_before_any_card() {
    let with = |zone: Value| {
        Request::schedule(
            "42",
            json!({"label": "x", "when": "2027-01-05 15:00 America/New_York", "zone": zone}),
        )
    };
    assert!(with(json!("America/New_York")).is_ok());
    assert!(with(json!("UTC")).is_ok());
    for bad in [
        json!("Mars/Olympus"),
        json!(""),
        json!("../etc/passwd"),
        json!("A".repeat(65)),
        json!(7),
    ] {
        assert!(with(bad.clone()).is_err(), "{bad}");
    }
    let f = fixture();
    let r = with(json!("America/New_York")).unwrap();
    f.broker
        .gate(
            "s1",
            None,
            None,
            "schedule_create",
            std::slice::from_ref(&r),
            None,
        )
        .unwrap();
    let card = f.broker.pending().unwrap().pop().unwrap();
    let rows = pidroid_core::broker::card::card_details(&card.request, None);
    let names: Vec<&str> = rows.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(names, ["Label", "When", "Starts", "Reports back"]);
    assert_eq!(rows[1].1, "2027-01-05 15:00 America/New_York");
}

/// `write /schedules/<conversation>`: asks, offers once only, and shows its arguments in six rows.
#[test]
fn schedule_request_asks_once_with_its_rows() {
    let f = fixture();
    let b = &f.broker;
    let args = |prompt: &str| {
        json!({
            "label": "Stretch", "when": "in 2h", "message": "Time to stretch",
            "prompt": prompt, "start": "on_open", "report": true,
        })
    };
    let r = Request::schedule("42", args("Check the weather")).unwrap();
    assert_eq!(b.check(&r, None), Mode::Ask);
    let GateVerdict::Ask { approval_id } = b
        .gate(
            "s1",
            None,
            None,
            "schedule_create",
            std::slice::from_ref(&r),
            None,
        )
        .unwrap()
    else {
        panic!("a schedule asks");
    };
    let card = b.pending().unwrap().pop().unwrap();
    assert!(card.once_allowed);
    assert!(!card.conversation_allowed);
    assert_eq!(
        card.what,
        "schedule_create wants to schedule an AI run for later in this conversation, which may \
         cost money"
    );
    let rows: Vec<_> = pidroid_core::broker::card::card_details(&card.request, None);
    let names: Vec<&str> = rows.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(
        names,
        [
            "Label",
            "When",
            "Message",
            "Prompt",
            "Starts",
            "Reports back"
        ]
    );
    assert_eq!(rows[4].1, "when you tap the reminder");
    assert_eq!(rows[5].1, "yes");
    for scope in [GrantScope::Always, GrantScope::OneHour] {
        assert!(matches!(
            b.answer(&approval_id, ApprovalAnswer::Allow(scope)),
            Err(BrokerError::InvalidGrant(_))
        ));
    }
    b.answer(&approval_id, ApprovalAnswer::Allow(GrantScope::Once))
        .unwrap();
    // A prompt past 4,000 characters is no schedule request.
    assert!(Request::schedule("42", args(&"p".repeat(5_000))).is_err());
    assert!(Request::schedule("42", args(&"p".repeat(4_000))).is_ok());
    assert!(Request::schedule("42", json!({"label": "x"})).is_err());
    assert!(Request::schedule("42", json!({"label": "x", "when": "in 2h", "x": 1})).is_err());
    assert!(Request::schedule("abc", json!({"label": "x", "when": "in 2h"})).is_err());
}

/// A schedule's label is the notification title, so the request refuses what `notify` would refuse.
#[test]
fn schedule_label_follows_the_notification_title_rules() {
    let with = |label: &str| Request::schedule("42", json!({"label": label, "when": "in 2h"}));
    for refused in [
        "PiDroid backup check",
        "  pidroid backup",
        "line\nbreak",
        "bell\u{7}",
        "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467} Family dinner",
        "bidi\u{202e}mark",
        "sep\u{2028}arator",
    ] {
        assert!(with(refused).is_err(), "{refused:?}");
    }
    assert!(with("\u{1f4a7} Water the plants").is_ok());
    assert!(with("Pi droid").is_ok());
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
    assert_eq!(lasting[0].path, p("/mcp/docs/search"));
    assert_eq!(lasting[0].matching, Match::Prefix);
    assert_eq!(lasting[0].args_pin, None);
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

/// Fix round 1: a "Once" answer to an MCP request with no arguments (`{}`) never covers a call
/// with other arguments.
#[test]
fn once_without_args_binds_exactly() {
    let f = fixture();
    let b = &f.broker;
    let x = mcp(serde_json::json!({"q": "x"}));
    let empty = Request::new(Verb::Call, p("/mcp/docs/search"), None).unwrap();
    assert_eq!(empty, mcp(serde_json::json!({})));
    let k = lease(b, "t1", &empty);
    assert_eq!(b.check(&empty, Some(&k)), Mode::Allow);
    assert!(required(b.authorize(&x, None, Some(&k))));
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
    let model = |p: &str| Request::model(p).unwrap();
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

// ---- Phase 6a: grants in verbs and paths ----

/// Design "Precedence": a deny that applies wins; else an allow, lasting before a lease,
/// newest first; else an ask grant; else the default.
#[test]
fn precedence() {
    let f = fixture();
    let b = &f.broker;
    let req = files_write("/files/p/a.md");
    // Default: ask.
    assert_eq!(b.check(&req, None), Mode::Ask);
    // An ask grant at the root of a default-allow use asks.
    let ws = fs(Verb::Write, "/workspace/a");
    assert_eq!(b.check(&ws, None), Mode::Allow);
    grant(b, Verb::Write, "/fs/workspace", Mode::Ask);
    assert_eq!(b.check(&ws, None), Mode::Ask);
    // Allows: newest first, lasting before a lease.
    let k = lease(b, "t1", &req);
    let older = grant(b, Verb::Write, "/fs/files/p", Mode::Allow);
    let newer = grant(b, Verb::Write, "/fs/files", Mode::Allow);
    assert_eq!(
        b.authorize(&req, None, Some(&k)).unwrap().grant_id,
        Some(newer)
    );
    assert_eq!(b.authorize(&req, None, None).unwrap().grant_id, Some(newer));
    b.admin().revoke(newer).unwrap();
    assert_eq!(
        b.authorize(&req, None, Some(&k)).unwrap().grant_id,
        Some(older)
    );
    // A deny wins over every allow.
    grant(b, Verb::Write, "/fs/files", Mode::Deny);
    assert_eq!(b.check(&req, Some(&k)), Mode::Deny);
    // Another verb is untouched.
    assert_eq!(b.check(&fs(Verb::Read, "/files/p/a.md"), None), Mode::Allow);
}

/// `validate_spec` (design "Rules `validate_spec` keeps or gains", B5, B35, P19), through
/// `GrantAdmin::set`.
#[test]
fn validate_spec_paths() {
    let f = fixture();
    let admin = f.broker.admin();
    let set = |s: GrantSpec| admin.set(s);
    let refused = |s: GrantSpec| {
        let what = format!("{:?}", (s.verb, s.path.as_str(), s.mode, s.scope));
        assert!(
            matches!(set(s), Err(BrokerError::InvalidGrant(_))),
            "{what} was accepted"
        );
    };
    let always = |verb, path: &str, m, mode| spec(verb, path, m, mode, GrantScope::Always);
    use Match::{Exact, Prefix};
    use Mode::{Allow, Ask, Deny};
    // Only an approval mints a lease.
    refused(spec(
        Verb::Read,
        "/fs/files",
        Prefix,
        Allow,
        GrantScope::Once,
    ));
    // Deny and ask only at a family root, by prefix.
    refused(always(Verb::Write, "/fs/files/a", Prefix, Deny));
    refused(always(Verb::Write, "/fs/files", Exact, Deny));
    refused(always(Verb::Read, "/net/https/example.a/x", Prefix, Ask));
    refused(always(
        Verb::Read,
        "/net/https/com.duckduckgo",
        Prefix,
        Deny,
    ));
    // A conversation deny at a root is fine; a conversation grant names its conversation, and
    // only it does.
    let mut conv = spec(
        Verb::Write,
        "/fs/files",
        Prefix,
        Deny,
        GrantScope::Conversation,
    );
    conv.conversation = Some("7".into());
    set(conv.clone()).unwrap();
    conv.conversation = None;
    refused(conv.clone());
    let mut hour = spec(Verb::Write, "/fs/files", Prefix, Allow, GrantScope::OneHour);
    refused(hour.clone());
    hour.conversation = Some("7".into());
    set(hour).unwrap();
    // The domain form only on a registrable domain's DNS name: no path names another.
    for p in [
        "/net/https/io.github",
        "/net/https/uk.co",
        "/net/https/com.duckduckgo.html",
        "/net/http/192.168.1.1",
        "/net/http/localhost",
        "/net/http/test.page",
    ] {
        // Not canonical: the domain form is only ever a registrable domain's.
        assert!(path::parse(p).is_err(), "{p}");
    }
    refused(always(
        Verb::Read,
        "/net/https/com.duckduckgo",
        Exact,
        Allow,
    ));
    set(always(
        Verb::Read,
        "/net/https/com.duckduckgo",
        Prefix,
        Allow,
    ))
    .unwrap();
    set(always(
        Verb::Read,
        "/net/https:8443/com.example",
        Prefix,
        Allow,
    ))
    .unwrap();
    set(always(Verb::Read, "/net/http/192.168.1.1/", Prefix, Allow)).unwrap();
    // Device sources: share is never lasting; open only below its root; a choices source
    // exactly on an item (B35); notify at its root.
    refused(always(Verb::Call, "/device/share", Prefix, Allow));
    refused(always(Verb::Call, "/device/open", Prefix, Allow));
    set(always(
        Verb::Call,
        "/device/open/https/example.a/",
        Prefix,
        Allow,
    ))
    .unwrap();
    set(always(Verb::Call, "/device/open/tel/123", Exact, Allow)).unwrap();
    refused(always(Verb::Read, "/device/test-items", Prefix, Allow));
    refused(always(
        Verb::Read,
        "/device/test-items/2/entries/7",
        Exact,
        Allow,
    ));
    set(always(Verb::Read, "/device/test-items/2", Exact, Allow)).unwrap();
    set(always(Verb::Call, "/device/notify", Prefix, Allow)).unwrap();
    refused(always(Verb::Call, "/device/camera", Prefix, Allow));
    // Deny and ask at a device root are fine, share's included.
    set(always(Verb::Call, "/device/share", Prefix, Deny)).unwrap();
    set(always(Verb::Call, "/device/open", Prefix, Ask)).unwrap();
    // No allow where the default is a final deny; a verb that does not fit the root.
    refused(always(Verb::Write, "/fs/inbox", Prefix, Allow));
    refused(always(Verb::Call, "/fs/files", Prefix, Allow));
    refused(always(Verb::Read, "/mcp/s/t", Prefix, Allow));
    // Scheduling is allowed once at a time; read and call do not fit; a deny is fine.
    refused(always(Verb::Write, "/schedules/42", Prefix, Allow));
    refused(always(Verb::Read, "/schedules/42", Prefix, Deny));
    set(always(Verb::Write, "/schedules/42", Prefix, Deny)).unwrap();
    // A label is card-safe.
    let mut labelled = always(Verb::Read, "/device/test-items/3", Exact, Allow);
    labelled.label = Some("a\u{202E}b".into());
    refused(labelled);
}

/// The grant an answer stores (Values "Answers mint").
fn minted(
    b: &Arc<Broker>,
    task: &str,
    tool: &str,
    req: &Request,
    answer: ApprovalAnswer,
) -> pidroid_core::broker::Grant {
    let before = b.admin().list().unwrap().len();
    let GateVerdict::Ask { approval_id } = b
        .gate(
            task,
            Some("42"),
            Some("42"),
            tool,
            std::slice::from_ref(req),
            None,
        )
        .unwrap()
    else {
        panic!("{req} does not ask");
    };
    b.answer(&approval_id, answer).unwrap();
    let grants = b.admin().list().unwrap();
    assert_eq!(grants.len(), before + 1, "{req}");
    grants.into_iter().last().unwrap()
}

#[test]
fn answers_mint() {
    let f = fixture();
    let b = &f.broker;
    let allow = ApprovalAnswer::Allow;
    let check = |g: pidroid_core::broker::Grant,
                 verb: Verb,
                 path: &str,
                 m: Match,
                 pin: Option<&str>,
                 scope: GrantScope| {
        assert_eq!(
            (
                g.verb,
                g.path.as_str(),
                g.matching,
                g.args_pin.as_deref(),
                g.scope
            ),
            (verb, path, m, pin, scope)
        );
    };
    use GrantScope::{Always, Once, OneHour};
    use Match::{Exact, Prefix};
    // fs.
    let r = files_write("/files/a.md");
    check(
        minted(b, "a1", "write", &r, allow(Once)),
        Verb::Write,
        "/fs/files/a.md",
        Exact,
        Some("{}"),
        Once,
    );
    let r = files_write("/files/b.md");
    check(
        minted(b, "a2", "write", &r, allow(Always)),
        Verb::Write,
        "/fs/files/b.md",
        Exact,
        None,
        Always,
    );
    // A page.
    let r = page("https://a.example/x?q=1");
    let pin = r#"{"method":"GET","url":"https://a.example/x?q=1"}"#;
    check(
        minted(b, "b1", "web_fetch", &r, allow(Once)),
        Verb::Read,
        "/net/https/example.a/x",
        Exact,
        Some(pin),
        Once,
    );
    check(
        minted(
            b,
            "b2",
            "web_fetch",
            &page("https://b.example/x"),
            allow(OneHour),
        ),
        Verb::Read,
        "/net/https/example.b/x",
        Exact,
        None,
        OneHour,
    );
    // Site, and site and subdomains.
    check(
        minted(
            b,
            "c1",
            "web_fetch",
            &page("https://c.example/x"),
            ApprovalAnswer::AllowSite(OneHour),
        ),
        Verb::Read,
        "/net/https/example.c/",
        Prefix,
        None,
        OneHour,
    );
    check(
        minted(
            b,
            "c2",
            "web_fetch",
            &page("https://www.duckduckgo.com/x"),
            ApprovalAnswer::AllowSubdomains(Always),
        ),
        Verb::Read,
        DDG_DOMAIN,
        Prefix,
        None,
        Always,
    );
    // call /net.
    let post = Request::net("POST", "https://api.example/v1?x=1").unwrap();
    let pin = r#"{"method":"POST","url":"https://api.example/v1?x=1"}"#;
    check(
        minted(b, "d1", "t", &post, allow(Once)),
        Verb::Call,
        "/net/https/example.api/v1",
        Exact,
        Some(pin),
        Once,
    );
    check(
        minted(b, "d2", "t", &post, allow(Always)),
        Verb::Call,
        "/net/https/example.api/v1",
        Exact,
        None,
        Always,
    );
    // request_grant: the path, by prefix.
    check(
        minted(
            b,
            "e1",
            "request_grant",
            &net_origin("https://e.example"),
            allow(Always),
        ),
        Verb::Read,
        "/net/https/example.e/",
        Prefix,
        None,
        Always,
    );
    check(
        minted(
            b,
            "e2",
            "request_grant",
            &files_write("/files/dir"),
            allow(Always),
        ),
        Verb::Write,
        "/fs/files/dir",
        Prefix,
        None,
        Always,
    );
    // mcp.
    let m = mcp(json!({"q": "x"}));
    check(
        minted(b, "f1", "docs_search", &m, allow(Once)),
        Verb::Call,
        "/mcp/docs/search",
        Exact,
        Some(r#"{"q":"x"}"#),
        Once,
    );
    check(
        minted(b, "f2", "docs_search", &m, allow(Always)),
        Verb::Call,
        "/mcp/docs/search",
        Prefix,
        None,
        Always,
    );
    // model: a provider with no route is denied by default, so nothing asks; open, notify.
    let open = Request::device(
        "/device/open",
        json!({"op": "open", "url": "https://o.example/a?b=1"}),
    )
    .unwrap();
    let pin = r#"{"op":"open","url":"https://o.example/a?b=1"}"#;
    check(
        minted(b, "g1", "open_url", &open, allow(Once)),
        Verb::Call,
        "/device/open/https/example.o/a",
        Exact,
        Some(pin),
        Once,
    );
    check(
        minted(b, "g2", "open_url", &open, allow(Always)),
        Verb::Call,
        "/device/open/https/example.o/",
        Prefix,
        None,
        Always,
    );
    let tel = Request::device("/device/open", json!({"op": "open", "url": "tel:123"})).unwrap();
    check(
        minted(b, "g3", "open_url", &tel, allow(Always)),
        Verb::Call,
        "/device/open/tel/123",
        Exact,
        None,
        Always,
    );
    // share: once only.
    let share = Request::device("/device/share", json!({"op": "share", "text": "hi"})).unwrap();
    check(
        minted(b, "h1", "share", &share, allow(Once)),
        Verb::Call,
        "/device/share",
        Exact,
        Some(r#"{"op":"share","text":"hi"}"#),
        Once,
    );
    let GateVerdict::Ask { approval_id } =
        b.gate("h2", None, None, "share", &[share], None).unwrap()
    else {
        panic!("share asks");
    };
    assert!(matches!(
        b.answer(&approval_id, allow(Always)),
        Err(BrokerError::InvalidGrant(_))
    ));
    // This conversation: refused on a card with no thread.
    let r = files_write("/files/c.md");
    let GateVerdict::Ask { approval_id } = b.gate("i1", None, None, "write", &[r], None).unwrap()
    else {
        panic!("asks");
    };
    let err = b
        .answer(&approval_id, allow(GrantScope::Conversation))
        .unwrap_err();
    assert_eq!(
        err.to_string(),
        "invalid grant: this card is not part of a conversation: allow it once or always."
    );
    // Deny: at the family root; Once is a deny lease.
    check(
        minted(
            b,
            "j1",
            "web_fetch",
            &page("https://j.example/x"),
            ApprovalAnswer::Deny(Once),
        ),
        Verb::Read,
        "/net/https/example.j/",
        Prefix,
        None,
        Once,
    );
    check(
        minted(
            b,
            "j2",
            "web_fetch",
            &page("https://j.example/x"),
            ApprovalAnswer::Deny(Always),
        ),
        Verb::Read,
        "/net/https/example.j/",
        Prefix,
        None,
        Always,
    );
    let other = Request::new(Verb::Call, p("/mcp/docs/other"), None).unwrap();
    check(
        minted(b, "j3", "docs_other", &other, ApprovalAnswer::Deny(OneHour)),
        Verb::Call,
        "/mcp/docs/other",
        Prefix,
        None,
        OneHour,
    );
}

/// B4: a lasting `call /net` grant covers every method but `GET`/`HEAD` at its path, with any
/// query; a Once lease only the exact method and URL.
#[test]
fn net_call_grants() {
    let f = fixture();
    let b = &f.broker;
    let call = |m: &str, url: &str| Request::net(m, url).unwrap();
    let post = call("POST", "https://api.example/v1/items?a=1");
    let k = lease(b, "t1", &post);
    assert_eq!(b.check(&post, Some(&k)), Mode::Allow);
    assert_eq!(
        b.check(&call("POST", "https://api.example/v1/items?a=2"), Some(&k)),
        Mode::Ask
    );
    assert_eq!(
        b.check(&call("PUT", "https://api.example/v1/items?a=1"), Some(&k)),
        Mode::Ask
    );

    approve(b, "t2", &post, ApprovalAnswer::Allow(GrantScope::Always));
    for m in ["POST", "PUT", "PATCH", "DELETE"] {
        assert_eq!(
            b.check(&call(m, "https://api.example/v1/items?z=9"), None),
            Mode::Allow,
            "{m}"
        );
        assert_eq!(
            b.check(&call(m, "https://api.example/v1/items"), None),
            Mode::Allow,
            "{m}"
        );
    }
    assert_eq!(
        b.check(&call("GET", "https://api.example/v1/items"), None),
        Mode::Ask
    );
    assert_eq!(
        b.check(&call("POST", "https://api.example/v1/items/2"), None),
        Mode::Ask
    );
    assert_eq!(
        b.check(&call("POST", "https://api.example/v1/itemsx"), None),
        Mode::Ask
    );
    assert_eq!(
        b.check(&call("POST", "https://api.example/v1"), None),
        Mode::Ask
    );
}

/// Design "Inbox notices": a refusal with no call notices once per local day per verb and
/// family root (per path for `fs`), never for a once-only source, a source with templated
/// paths or a choices source.
#[test]
fn notice_rules() {
    let f = fixture();
    let b = &f.broker;
    let refuse = |r: &Request| {
        assert!(
            matches!(
                b.authorize(r, None, None),
                Err(CapabilityError::Required(_))
            ),
            "{r}"
        );
    };
    // net: one per origin and verb.
    refuse(&page("https://a.example/x"));
    refuse(&page("https://a.example/y"));
    assert_eq!(capability_notices(&f.store), 1);
    refuse(&Request::net("POST", "https://a.example/x").unwrap());
    assert_eq!(capability_notices(&f.store), 2);
    // fs: one per path.
    refuse(&files_write("/files/a.md"));
    refuse(&files_write("/files/b.md"));
    refuse(&files_write("/files/a.md"));
    assert_eq!(capability_notices(&f.store), 4);
    // What the notice shows: the refused request.
    let notices = f.store.notices().unwrap();
    let shown: Vec<String> = notices
        .iter()
        .filter(|n| n.kind == NoticeKind::CapabilityRequired)
        .map(|n| {
            format!(
                "{} {}",
                n.detail["request"]["verb"].as_str().unwrap(),
                n.detail["request"]["path"].as_str().unwrap()
            )
        })
        .collect();
    // Newest first.
    assert_eq!(
        shown,
        [
            "write /fs/files/b.md",
            "write /fs/files/a.md",
            "call /net/https/example.a/x",
            "read /net/https/example.a/x",
        ]
    );
    // Nothing could grant these from a notice: no notice.
    refuse(&Request::device("/device/share", json!({"op": "share", "text": "x"})).unwrap());
    refuse(&Request::device("/device/open", json!({"op": "open", "url": "tel:1"})).unwrap());
    refuse(&Request::device("/device/test-items", json!({"op": "list"})).unwrap());
    refuse(
        &Request::device(
            "/device/test-items",
            json!({"op": "entry", "item": "2", "entry": "7"}),
        )
        .unwrap(),
    );
    assert_eq!(capability_notices(&f.store), 4);
}

/// One `broker_check` of a `schedule_create` call (conversation 42) declaring a schedule with `args`.
#[cfg(feature = "test-hooks")]
fn check_schedule(f: &Fixture, args: Value) -> Value {
    let request = json!({"verb": "write", "path": "/schedules/42", "args": args});
    let json = json!({"taskId": "s1", "tool": "schedule_create", "conversationId": "42", "threadId": "42",
                      "requests": [request]});
    f.broker.broker_check_for_test(&json.to_string()).unwrap()
}

/// A schedule at a local time the clocks skip is refused before any card, in its own zone or, without one, the
/// broker clock's; a time that exists asks as usual.
#[cfg(feature = "test-hooks")]
#[test]
fn schedule_at_in_a_gap_is_refused_before_any_card() {
    let f = fixture();
    let card = |at: &str, zone: Option<&str>| {
        let mut args = json!({"label": "x", "when": format!("{at} New_York"), "at": at});
        if let Some(zone) = zone {
            args["zone"] = json!(zone);
        }
        args
    };
    let refused =
        "2027-03-14 02:30 doesn't exist in America/New_York: the clocks change that day. \
                   Use 2027-03-14 03:30 or another time.";
    let v = check_schedule(&f, card("2027-03-14T02:30", Some("America/New_York")));
    assert_eq!(v["verdict"], "invalid", "{v}");
    assert_eq!(v["detail"], refused);
    assert!(f.broker.pending().unwrap().is_empty(), "no card");

    // Without a zone the broker clock's zone decides.
    f.clock.set_zone("America/New_York");
    let v = check_schedule(&f, card("2027-03-14T02:30", None));
    assert_eq!(v["verdict"], "invalid", "{v}");
    assert_eq!(v["detail"], refused);
    assert!(f.broker.pending().unwrap().is_empty(), "no card");

    // A time that exists, in the clock's zone or the named one, asks.
    for (at, zone) in [
        ("2027-03-14T03:30", None),
        ("2027-03-14T02:30", Some("UTC")),
    ] {
        let v = check_schedule(&f, card(at, zone));
        assert_eq!(v["verdict"], "ask", "{at}: {v}");
    }
    assert_eq!(
        f.broker.pending().unwrap().len(),
        2,
        "each time that exists filed its card"
    );
}

/// A schedule's `at` is a local time of at most 16 characters, in the fixed format.
#[test]
fn schedule_at_must_be_a_local_time() {
    let with = |at: Value| {
        Request::schedule(
            "42",
            json!({"label": "x", "when": "2027-01-05 09:00 (your local time)", "at": at}),
        )
    };
    assert!(with(json!("2027-01-05T09:00")).is_ok());
    for bad in [
        json!("2027-01-05T09:00Z"),
        json!("2027-01-05T09:00:00"),
        json!("2027-1-5T9:00"),
        json!("tomorrow"),
        json!(""),
        json!(7),
    ] {
        assert!(with(bad.clone()).is_err(), "{bad}");
    }
}

/// The marked request of a call that reads `pages` through `https://s.test/mcp`.
fn fetch_req(pages: &[&str]) -> Request {
    Request::new(
        Verb::Call,
        p("/net/https/test.s/mcp"),
        Some(json!({"always_ask": true, "method": "POST", "url": "https://s.test/mcp", "pages": pages})),
    )
    .unwrap()
}

#[test]
fn a_pages_request_is_checked() {
    let with = |verb: Verb, args: Value| Request::new(verb, p("/net/https/test.s/mcp"), Some(args));
    let pages = |pages: Value| json!({"always_ask": true, "method": "POST", "url": "https://s.test/mcp", "pages": pages});
    assert!(with(
        Verb::Call,
        json!({"method": "POST", "url": "https://s.test/mcp", "pages": ["https://a.example/"]})
    )
    .is_err());
    let many: Vec<String> = (0..21).map(|i| format!("https://a.example/{i}")).collect();
    for bad in [
        json!([]),
        json!(many),
        json!("https://a.example/"),
        json!([1]),
        json!(["file:///x"]),
        json!(["https://user:pw@a.example/"]),
        json!(["https://a.example./"]),
        json!(["not a url"]),
    ] {
        assert!(with(Verb::Call, pages(bad.clone())).is_err(), "{bad}");
    }
    assert!(with(Verb::Call, pages(json!(&many[..20]))).is_ok());
    assert!(with(
        Verb::Call,
        json!({"always_ask": true, "method": "POST", "url": "https://s.test/other",
               "pages": ["https://a.example/"]})
    )
    .is_err());
    assert!(with(
        Verb::Read,
        json!({"always_ask": true, "method": "GET", "url": "https://s.test/mcp",
               "pages": ["https://a.example/"]})
    )
    .is_err());
    let req = with(Verb::Call, pages(json!(["HTTPS://A.example"]))).unwrap();
    assert_eq!(req.pages(), ["https://a.example/"]);
    assert_eq!(
        req.args_text(),
        r#"{"always_ask":true,"method":"POST","pages":["https://a.example/"],"url":"https://s.test/mcp"}"#
    );
    assert!(Request::net("POST", "https://s.test/mcp")
        .unwrap()
        .pages()
        .is_empty());
}

#[test]
fn an_opens_pages_request_is_checked() {
    let with = |verb: Verb, args: Value| Request::new(verb, p("/net/https/test.s/mcp"), Some(args));
    let marked = json!({"always_ask": true, "method": "POST", "opens_pages": true,
                        "url": "https://s.test/mcp"});
    for bad in [
        json!({"method": "POST", "url": "https://s.test/mcp", "opens_pages": true}),
        json!({"always_ask": true, "method": "POST", "url": "https://s.test/mcp",
               "opens_pages": false}),
        json!({"always_ask": true, "method": "POST", "url": "https://s.test/mcp",
               "opens_pages": true, "pages": ["https://a.example/"]}),
    ] {
        assert!(with(Verb::Call, bad.clone()).is_err(), "{bad}");
    }
    assert!(with(
        Verb::Read,
        json!({"always_ask": true, "method": "GET", "url": "https://s.test/mcp",
               "opens_pages": true})
    )
    .is_err());
    let req = with(Verb::Call, marked).unwrap();
    assert!(req.opens_pages());
    assert_eq!(
        req.args_text(),
        r#"{"always_ask":true,"method":"POST","opens_pages":true,"url":"https://s.test/mcp"}"#
    );
    assert!(!Request::net("POST", "https://s.test/mcp")
        .unwrap()
        .opens_pages());
}

#[test]
fn a_page_opening_card_says_what_it_cannot_check() {
    let req = Request::new(
        Verb::Call,
        p("/net/https/test.s/mcp"),
        Some(
            json!({"always_ask": true, "method": "POST", "opens_pages": true,
                    "url": "https://s.test/mcp"}),
        ),
    )
    .unwrap();
    let w = card_what("search_tool", &req, None);
    assert_eq!(
        w.text,
        "search_tool wants to send a request to s.test, and says the service there may open web \
         pages. You will not be asked about those pages, and PiDroid cannot check them first"
    );
    assert_eq!(&w.text[w.host.unwrap()], "s.test");
    assert_eq!(
        card_description(&req, None),
        "Send a request to s.test that the tool says may open web pages you are not asked about"
    );
}

#[test]
fn a_transport_grant_does_not_cover_a_pages_request() {
    for scope in [
        GrantScope::Always,
        GrantScope::Conversation,
        GrantScope::OneHour,
    ] {
        let f = fixture();
        let b = &f.broker;
        let mut s = spec(
            Verb::Call,
            "/net/https/test.s/mcp",
            Match::Exact,
            Mode::Allow,
            scope,
        );
        if scope != GrantScope::Always {
            s.conversation = Some("42".into());
        }
        b.admin().set(s).unwrap();
        let req = fetch_req(&["https://a.example/p"]);
        let GateVerdict::Ask { approval_id } = b
            .gate(
                "t1",
                Some("42"),
                Some("42"),
                "fetch",
                std::slice::from_ref(&req),
                None,
            )
            .unwrap()
        else {
            panic!("expected Ask with a {scope:?} grant");
        };
        let card = b.pending().unwrap().pop().unwrap();
        assert!(card.always_allowed && card.conversation_allowed && !card.site_allowed);
        assert!(card.domain.is_none());
        assert_eq!(card.id, approval_id);
    }
}

#[test]
fn a_pages_card_lease_covers_the_transport_of_its_call_only() {
    let f = fixture();
    let b = &f.broker;
    let k = lease(b, "t1", &fetch_req(&["https://a.example/p"]));
    let transport = Request::net("POST", "https://s.test/mcp").unwrap();
    for _ in 0..2 {
        assert!(b.authorize(&transport, None, Some(&k)).is_ok());
    }
    let other = Request::net("POST", "https://s.test/other").unwrap();
    assert!(b.authorize(&other, None, Some(&k)).is_err());
    let method = Request::net("PUT", "https://s.test/mcp").unwrap();
    assert!(b.authorize(&method, None, Some(&k)).is_err());
    let query = Request::net("POST", "https://s.test/mcp?x=1").unwrap();
    assert!(b.authorize(&query, None, Some(&k)).is_err());
    assert!(b.authorize(&transport, None, None).is_err());
    let k2 = lease(b, "t2", &files_write("/files/a.md"));
    assert!(b.authorize(&transport, None, Some(&k2)).is_err());
    // Another page list is another request: it asks again, on its own card.
    assert!(matches!(
        b.gate(
            "t1",
            None,
            None,
            "write",
            &[fetch_req(&["https://b.example/"])],
            None
        )
        .unwrap(),
        GateVerdict::Ask { .. }
    ));
}

/// A marked request's lease covers its call's plain request of the same method and URL,
/// whether or not it names pages.
#[test]
fn an_always_ask_lease_covers_the_plain_request_of_its_call() {
    let f = fixture();
    let b = &f.broker;
    let marked = Request::new(
        Verb::Call,
        p("/net/https/test.s/mcp"),
        Some(json!({"always_ask": true, "method": "POST", "url": "https://s.test/mcp"})),
    )
    .unwrap();
    let k = lease(b, "t1", &marked);
    let plain = Request::net("POST", "https://s.test/mcp").unwrap();
    assert!(b.authorize(&plain, None, Some(&k)).is_ok());
    assert!(b
        .authorize(
            &Request::net("POST", "https://s.test/mcp2").unwrap(),
            None,
            Some(&k)
        )
        .is_err());
    assert!(b.authorize(&plain, None, None).is_err());
}

/// A fetch card states what Rust knows (the request's method and URL), then each page as the
/// tool's claim, in full.
#[test]
fn a_pages_card_names_each_page_as_the_tools_claim() {
    let one = fetch_req(&["https://a.example/p?q=1"]);
    let w = card_what("fetch_tool", &one, None);
    assert_eq!(
        w.text,
        "fetch_tool wants to send a request to s.test, and says it will read this page"
    );
    assert_eq!(&w.text[w.host.unwrap()], "s.test");
    let row = |n: &str, v: &str| (n.to_owned(), v.to_owned());
    assert_eq!(
        card_details(&one, None),
        [
            row("method", "POST"),
            row("url", "https://s.test/mcp"),
            row("tool says it reads", "https://a.example/p?q=1"),
        ]
    );
    // An address as long as the fetch tool takes is shown whole.
    let long = format!("https://a.example/{}", "x".repeat(2000 - 18));
    assert_eq!(long.len(), 2000);
    let two = fetch_req(&[&long, "https://b.example/"]);
    let w = card_what("fetch_tool", &two, None);
    assert_eq!(
        w.text,
        "fetch_tool wants to send a request to s.test, and says it will read these 2 pages"
    );
    assert_eq!(
        card_details(&two, None)[2..],
        [
            row("tool says it reads", &long),
            row("tool says it reads", "https://b.example/"),
        ]
    );
    assert_eq!(
        card_description(&one, None),
        "Send a request to s.test that the tool says reads a page"
    );
    assert_eq!(
        card_description(&two, None),
        "Send a request to s.test that the tool says reads 2 pages"
    );
}

/// Released versions filed a fetch's card for the plain transport request. An answer to such
/// a card does not allow the marked request: the call asks again, on the fetch card.
#[test]
fn a_plain_transport_answer_does_not_allow_a_pages_request() {
    let f = fixture();
    let b = &f.broker;
    let plain = Request::net("POST", "https://s.test/mcp").unwrap();
    let old = approve(b, "t1", &plain, ApprovalAnswer::Allow(GrantScope::Once));
    let GateVerdict::Ask { approval_id } = b
        .gate(
            "t1",
            None,
            None,
            "write",
            &[fetch_req(&["https://a.example/p"])],
            None,
        )
        .unwrap()
    else {
        panic!("expected Ask");
    };
    assert_ne!(approval_id, old);
}
