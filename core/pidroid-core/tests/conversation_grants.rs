//! "This conversation" (Phase 6a Task 6; design "Scopes per conversation", "Conversation
//! attribution"; B6–B8, B36, B37; P10, P25): the gate reports a call's conversation and thread
//! with `broker_check`, Rust stores both with the call's lease token and its cards, attributes
//! each host call to its token's thread, and matches `conversation` grants on that thread only.

use std::path::Path;
use std::sync::Arc;

use pidroid_core::broker::capability::{Defaults, Mode};
use pidroid_core::broker::path::{self, Match, Verb};
use pidroid_core::broker::GrantKind;
use pidroid_core::broker::{
    ApprovalAnswer, ApprovalId, Broker, BrokerError, CapabilityError, GrantScope, GrantSpec,
    ManualClock, Request,
};
use pidroid_core::policy::{NoticeKind, PolicyStore};
use serde_json::{json, Value};

/// 2026-11-25T12:00:00Z.
const NOON: u64 = 1_795_608_000_000;

/// The Copy text for "This conversation" on a card of no conversation.
const THREAD_LESS: &str =
    "invalid grant: this card is not part of a conversation: allow it once or always.";

struct Fixture {
    _dir: tempfile::TempDir,
    store: Arc<PolicyStore>,
    broker: Arc<Broker>,
}

fn open(path: &Path) -> (Arc<PolicyStore>, Arc<Broker>) {
    let store = PolicyStore::open(path).unwrap();
    let broker = Broker::new(
        store.clone(),
        Defaults::default(),
        Arc::new(ManualClock::new(NOON)),
    );
    (store, broker)
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let (store, broker) = open(&dir.path().join("policy.db"));
    Fixture {
        _dir: dir,
        store,
        broker,
    }
}

/// `write` on the VFS path `vfs` (it asks by default under `/files`).
fn write(vfs: &str) -> Request {
    Request::fs(Verb::Write, vfs).unwrap()
}

/// Scheduling in conversation 5, labelled `label`.
fn schedule(label: &str) -> Request {
    Request::schedule("5", json!({"label": label, "when": "in 2h"})).unwrap()
}

/// One `broker_check` of task `task` (tool `write`) in conversation `conv` and thread
/// `thread`, declaring `reqs`, as the runtime's gate sends it.
fn check(
    b: &Broker,
    task: &str,
    conv: Option<&str>,
    thread: Option<&str>,
    reqs: &[Request],
) -> Value {
    let mut args = json!({
        "taskId": task,
        "tool": "write",
        "requests": reqs.iter().map(wire).collect::<Vec<_>>(),
    });
    if let Some(c) = conv {
        args["conversationId"] = json!(c);
    }
    if let Some(t) = thread {
        args["threadId"] = json!(t);
    }
    b.broker_check_for_test(&args.to_string()).unwrap()
}

/// `req` as the runtime declares it: `{verb, path, args?}`.
fn wire(req: &Request) -> Value {
    let mut v = json!({"verb": req.verb().as_str(), "path": req.path().as_str()});
    if !req.args().is_empty() {
        v["args"] = Value::Object(req.args().clone());
    }
    v
}

/// The lease token of an `allow` verdict.
fn lease(v: &Value) -> String {
    assert_eq!(v["verdict"], "allow", "{v}");
    v["lease"].as_str().unwrap().to_owned()
}

/// The approval id of an `ask` verdict.
fn asked(v: &Value) -> ApprovalId {
    assert_eq!(v["verdict"], "ask", "{v}");
    ApprovalId(v["approvalId"].as_str().unwrap().to_owned())
}

/// A `conversation` grant of `verb path` (prefix) in `mode` for `thread`, from Settings.
fn conversation_spec(verb: Verb, p: &str, mode: Mode, thread: &str) -> GrantSpec {
    GrantSpec {
        verb,
        path: path::parse(p).unwrap(),
        matching: Match::Prefix,
        kind: GrantKind::Plain,
        mode,
        scope: GrantScope::Conversation,
        conversation: Some(thread.into()),
        label: None,
    }
}

fn capability_notices(store: &PolicyStore) -> usize {
    store
        .notices()
        .unwrap()
        .iter()
        .filter(|n| n.kind == NoticeKind::CapabilityRequired)
        .count()
}

/// The newest audit row of `kind`.
fn audited(store: &PolicyStore, kind: &str) -> Value {
    store
        .audit_tail(100)
        .unwrap()
        .into_iter()
        .find(|r| r.kind == kind)
        .unwrap_or_else(|| panic!("no {kind} row"))
        .detail
}

/// Files task `task`'s card for `req` in thread `thread` (its own conversation) and answers it.
fn answer_in(b: &Broker, task: &str, thread: &str, req: &Request, answer: ApprovalAnswer) {
    let id = asked(&check(
        b,
        task,
        Some(thread),
        Some(thread),
        std::slice::from_ref(req),
    ));
    b.answer(&id, answer).unwrap();
}

#[test]
fn this_conversation_covers_thread_only() {
    let f = fixture();
    let b = &f.broker;
    let req = write("/files/notes.md");

    let id = asked(&check(
        b,
        "t1",
        Some("5"),
        Some("5"),
        std::slice::from_ref(&req),
    ));
    let card = b
        .pending()
        .unwrap()
        .into_iter()
        .find(|p| p.id == id)
        .unwrap();
    assert!(card.conversation_allowed, "{card:?}");
    b.answer(&id, ApprovalAnswer::Allow(GrantScope::Conversation))
        .unwrap();
    let grants = b.admin().list().unwrap();
    assert_eq!(grants.len(), 1, "{grants:?}");
    assert_eq!(grants[0].scope, GrantScope::Conversation);
    assert_eq!(grants[0].conversation.as_deref(), Some("5"));

    // The call reruns in thread 5 and its host call runs on the grant.
    let token = lease(&check(
        b,
        "t1",
        Some("5"),
        Some("5"),
        std::slice::from_ref(&req),
    ));
    let auth = b.authorize(&req, None, Some(&token)).unwrap();
    assert_eq!(auth.grant_id, Some(grants[0].id));
    // Another call in thread 5 runs with no card.
    let token = lease(&check(
        b,
        "t2",
        Some("5"),
        Some("5"),
        std::slice::from_ref(&req),
    ));
    assert!(b.authorize(&req, None, Some(&token)).is_ok());

    // The same request in thread 6 asks.
    asked(&check(
        b,
        "t3",
        Some("6"),
        Some("6"),
        std::slice::from_ref(&req),
    ));
    let other = lease(&check(b, "t4", Some("6"), Some("6"), &[]));
    assert!(matches!(
        b.authorize(&req, None, Some(&other)),
        Err(CapabilityError::Required(_))
    ));

    // A host call with no live token (a hook) has no thread: refused, with its notice.
    assert_eq!(capability_notices(&f.store), 0);
    let err = b.authorize(&req, None, None).unwrap_err();
    assert!(matches!(err, CapabilityError::Required(_)), "{err}");
    assert_eq!(capability_notices(&f.store), 1);
    assert_eq!(b.check(&req, None), Mode::Ask);
}

#[test]
fn alt_branch_same_thread() {
    let f = fixture();
    let b = &f.broker;
    let req = write("/files/notes.md");
    answer_in(
        b,
        "t1",
        "5",
        &req,
        ApprovalAnswer::Allow(GrantScope::Conversation),
    );

    // A retry or an edit of thread 5 runs in conversation 8 and reports thread 5.
    let token = lease(&check(
        b,
        "t2",
        Some("8"),
        Some("5"),
        std::slice::from_ref(&req),
    ));
    assert!(b.authorize(&req, None, Some(&token)).is_ok());
    assert_eq!(b.check(&req, Some(&token)), Mode::Allow);

    // A fork, a sub-agent's child or a scheduled run is its own thread (B8, B37): it asks.
    asked(&check(
        b,
        "t3",
        Some("9"),
        Some("9"),
        std::slice::from_ref(&req),
    ));
}

#[test]
fn deny_in_thread_a_not_b() {
    let f = fixture();
    let b = &f.broker;
    let req = write("/files/notes.md");
    answer_in(
        b,
        "t1",
        "5",
        &req,
        ApprovalAnswer::Deny(GrantScope::Conversation),
    );
    let grants = b.admin().list().unwrap();
    assert_eq!(grants.len(), 1, "{grants:?}");
    assert_eq!(grants[0].mode, Mode::Deny);
    assert_eq!(grants[0].path.as_str(), "/fs/files");
    assert_eq!(grants[0].conversation.as_deref(), Some("5"));

    let v = check(b, "t2", Some("5"), Some("5"), std::slice::from_ref(&req));
    assert_eq!(v["verdict"], "deny", "{v}");
    assert_eq!(v["reason"], "grant", "{v}");
    let token = lease(&check(b, "t3", Some("5"), Some("5"), &[]));
    assert!(matches!(
        b.authorize(&write("/files/other.md"), None, Some(&token)),
        Err(CapabilityError::Denied(_))
    ));

    // Thread 6, and a host call of no conversation, only ask.
    asked(&check(
        b,
        "t4",
        Some("6"),
        Some("6"),
        std::slice::from_ref(&req),
    ));
    assert!(matches!(
        b.authorize(&req, None, None),
        Err(CapabilityError::Required(_))
    ));
}

#[test]
fn lasting_before_lease_in_thread() {
    let f = fixture();
    let b = &f.broker;
    let req = write("/files/notes.md");
    let in5 = asked(&check(
        b,
        "t1",
        Some("5"),
        Some("5"),
        std::slice::from_ref(&req),
    ));
    let in6 = asked(&check(
        b,
        "t2",
        Some("6"),
        Some("6"),
        std::slice::from_ref(&req),
    ));
    // Thread 5's grant, older than the leases the answers mint next.
    let lasting = b
        .admin()
        .set(conversation_spec(
            Verb::Write,
            "/fs/files",
            Mode::Allow,
            "5",
        ))
        .unwrap();
    b.answer(&in5, ApprovalAnswer::Allow(GrantScope::Once))
        .unwrap();
    b.answer(&in6, ApprovalAnswer::Allow(GrantScope::Once))
        .unwrap();
    let lease_of = |id: &ApprovalId| {
        b.admin()
            .list()
            .unwrap()
            .into_iter()
            .find(|g| g.approval.as_ref() == Some(id))
            .unwrap()
            .id
    };

    // In thread 5 the lasting grant decides, though the lease is newer.
    let t5 = lease(&check(
        b,
        "t1",
        Some("5"),
        Some("5"),
        std::slice::from_ref(&req),
    ));
    assert_eq!(
        b.authorize(&req, None, Some(&t5)).unwrap().grant_id,
        Some(lasting)
    );
    assert!(lease_of(&in5) > lasting);
    // In thread 6, thread 5's grant does not apply: its own lease decides.
    let t6 = lease(&check(
        b,
        "t2",
        Some("6"),
        Some("6"),
        std::slice::from_ref(&req),
    ));
    assert_eq!(
        b.authorize(&req, None, Some(&t6)).unwrap().grant_id,
        Some(lease_of(&in6))
    );
}

#[test]
fn global_scopes_cover_every_thread_and_none() {
    let f = fixture();
    let b = &f.broker;
    let always = b
        .admin()
        .set(GrantSpec {
            verb: Verb::Write,
            path: path::parse("/fs/files").unwrap(),
            matching: Match::Prefix,
            kind: GrantKind::Plain,
            mode: Mode::Allow,
            scope: GrantScope::Always,
            conversation: None,
            label: None,
        })
        .unwrap();
    let page = Request::net("GET", "https://example.com/a").unwrap();
    let net = b
        .admin()
        .set(GrantSpec {
            verb: Verb::Read,
            path: path::parse("/net/https/com.example/").unwrap(),
            matching: Match::Prefix,
            kind: GrantKind::Plain,
            mode: Mode::Allow,
            scope: GrantScope::Always,
            conversation: None,
            label: None,
        })
        .unwrap();
    let req = write("/files/notes.md");
    let both = [req.clone(), page.clone()];
    for (task, conv, thread) in [
        ("t1", Some("5"), Some("5")),
        ("t2", Some("8"), Some("6")),
        ("t3", None, None),
        ("t4", Some("1"), Some("1")),
    ] {
        let token = lease(&check(b, task, conv, thread, &both));
        assert_eq!(
            b.authorize(&req, None, Some(&token)).unwrap().grant_id,
            Some(always)
        );
        assert_eq!(
            b.authorize(&page, None, Some(&token)).unwrap().grant_id,
            Some(net)
        );
    }
    // A host call of no conversation (no token) too.
    assert_eq!(
        b.authorize(&req, None, None).unwrap().grant_id,
        Some(always)
    );
    assert_eq!(b.authorize(&page, None, None).unwrap().grant_id, Some(net));
}

/// Review Focus 2: a card answered "This conversation" while PiDroid was stopped, then the
/// call's rerun after the restart: `ensureBound`'s gate pass (no requests, the same ids)
/// attributes the rerun's host call to the same thread, and it runs with no second card.
#[test]
fn rerun_keeps_thread() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("policy.db");
    let req = write("/files/notes.md");
    let id = {
        let (_store, b) = open(&db);
        asked(&check(
            &b,
            "t1",
            Some("8"),
            Some("5"),
            std::slice::from_ref(&req),
        ))
    };
    // Stopped: the answer is recorded offline, and no call waits for it.
    {
        let (_store, b) = open(&db);
        b.answer(&id, ApprovalAnswer::Allow(GrantScope::Conversation))
            .unwrap();
    }
    let (_store, b) = open(&db);
    let token = lease(&check(&b, "t1", Some("8"), Some("5"), &[]));
    assert_eq!(b.check(&req, Some(&token)), Mode::Allow);
    assert!(b.authorize(&req, None, Some(&token)).is_ok());
    assert!(b.pending().unwrap().is_empty());
    // A rerun that reported no thread would not have it.
    let bare = lease(&check(&b, "t2", None, None, &[]));
    assert_eq!(b.check(&req, Some(&bare)), Mode::Ask);
}

#[test]
fn no_conversation_no_scope() {
    let f = fixture();
    let b = &f.broker;
    let req = write("/files/notes.md");
    let thread_less = [
        ("t1", None, None),
        ("t2", Some("1"), Some("1")),
        ("t3", Some("1"), None),
    ];
    for (task, conv, thread) in thread_less {
        let id = asked(&check(b, task, conv, thread, std::slice::from_ref(&req)));
        let card = b
            .pending()
            .unwrap()
            .into_iter()
            .find(|p| p.id == id)
            .unwrap();
        assert!(!card.conversation_allowed, "{task}: {card:?}");
        let err = b
            .answer(&id, ApprovalAnswer::Allow(GrantScope::Conversation))
            .unwrap_err();
        assert!(matches!(err, BrokerError::InvalidGrant(_)), "{err}");
        assert_eq!(err.to_string(), THREAD_LESS, "{task}");
        assert!(b.admin().list().unwrap().is_empty());
    }

    // H17: a once-only card (share) never offers it, though it has a thread, and the answer
    // is refused.
    let share = Request::device("/device/share", json!({"op": "share", "text": "hi"})).unwrap();
    let id = asked(&check(
        b,
        "t4",
        Some("5"),
        Some("5"),
        std::slice::from_ref(&share),
    ));
    let card = b
        .pending()
        .unwrap()
        .into_iter()
        .find(|p| p.id == id)
        .unwrap();
    assert!(!card.conversation_allowed, "{card:?}");
    let err = b
        .answer(&id, ApprovalAnswer::Allow(GrantScope::Conversation))
        .unwrap_err();
    assert!(matches!(err, BrokerError::InvalidGrant(_)), "{err}");
    assert!(err.to_string().contains("allow it once"), "{err}");
    assert!(b.admin().list().unwrap().is_empty());
}

#[test]
fn malformed_ids_invalid() {
    let f = fixture();
    let b = &f.broker;
    let req = write("/files/notes.md");
    for (conv, thread) in [
        (Some("01"), Some("01")),
        (Some("x"), Some("x")),
        (Some("5"), Some("01")),
        (Some("5"), Some("")),
        (Some("-5"), None),
        (None, Some("5")),
    ] {
        let v = check(b, "t1", conv, thread, std::slice::from_ref(&req));
        assert_eq!(v["verdict"], "invalid", "{conv:?} {thread:?}: {v}");
    }
    assert!(b.pending().unwrap().is_empty());
}

#[test]
fn revoke_thread_grants_only_that_thread() {
    let f = fixture();
    let b = &f.broker;
    let admin = b.admin();
    let a1 = admin
        .set(conversation_spec(
            Verb::Write,
            "/fs/files/a",
            Mode::Allow,
            "5",
        ))
        .unwrap();
    let a2 = admin
        .set(conversation_spec(Verb::Write, "/fs/files", Mode::Deny, "5"))
        .unwrap();
    let b1 = admin
        .set(conversation_spec(
            Verb::Write,
            "/fs/files/a",
            Mode::Allow,
            "6",
        ))
        .unwrap();
    let global = admin
        .set(GrantSpec {
            verb: Verb::Write,
            path: path::parse("/fs/files/b").unwrap(),
            matching: Match::Prefix,
            kind: GrantKind::Plain,
            mode: Mode::Allow,
            scope: GrantScope::Always,
            conversation: None,
            label: None,
        })
        .unwrap();

    assert_eq!(admin.revoke_thread("5").unwrap(), 2);
    let left: Vec<i64> = admin.list().unwrap().iter().map(|g| g.id).collect();
    assert_eq!(left, vec![b1, global]);
    let revoked: Vec<Value> = f
        .store
        .audit_tail(100)
        .unwrap()
        .into_iter()
        .filter(|r| r.kind == "GrantRevoked")
        .map(|r| r.detail)
        .collect();
    assert_eq!(revoked.len(), 2, "{revoked:?}");
    for r in &revoked {
        assert_eq!(r["conversation"], "5", "{r}");
        assert_eq!(r["scope"], "conversation", "{r}");
    }
    let mut paths: Vec<&str> = revoked
        .iter()
        .map(|r| r["path"].as_str().unwrap())
        .collect();
    paths.sort();
    assert_eq!(paths, ["/fs/files", "/fs/files/a"]);
    let _ = (a1, a2);
    // Nothing left in thread 5: a second revoke removes nothing.
    assert_eq!(admin.revoke_thread("5").unwrap(), 0);
}

/// Final review M4: a `request_grant` card never offers "This conversation" (it asks for hooks
/// and background tasks, which no `conversation` grant covers), though its call has a thread;
/// the answer is refused, and a lasting one works.
#[test]
fn request_grant_offers_no_conversation() {
    let f = fixture();
    let b = &f.broker;
    let args = json!({"taskId": "t1", "tool": "request_grant", "conversationId": "5",
                      "threadId": "5", "requests": [wire(&write("/files/notes.md"))]});
    let id = asked(&b.broker_check_for_test(&args.to_string()).unwrap());
    let card = b
        .pending()
        .unwrap()
        .into_iter()
        .find(|p| p.id == id)
        .unwrap();
    assert!(!card.conversation_allowed, "{card:?}");
    assert!(!card.once_allowed, "{card:?}");
    let err = b
        .answer(&id, ApprovalAnswer::Allow(GrantScope::Conversation))
        .unwrap_err();
    assert!(matches!(err, BrokerError::InvalidGrant(_)), "{err}");
    assert_eq!(
        err.to_string(),
        "invalid grant: request_grant asks for hooks and background tasks, which no \
         conversation covers: allow it always."
    );
    assert!(b.admin().list().unwrap().is_empty());
    b.answer(&id, ApprovalAnswer::Allow(GrantScope::Always))
        .unwrap();
    assert_eq!(b.admin().list().unwrap().len(), 1);
}

#[test]
fn audit_carries_thread() {
    let f = fixture();
    let b = &f.broker;
    let req = write("/files/notes.md");
    asked(&check(
        b,
        "t1",
        Some("8"),
        Some("5"),
        std::slice::from_ref(&req),
    ));
    let row = audited(&f.store, "ApprovalRequested");
    assert_eq!(row["conversation"], "8", "{row}");
    assert_eq!(row["thread"], "5", "{row}");

    // A host call of the call, refused: attributed by its token.
    let token = lease(&check(b, "t2", Some("8"), Some("5"), &[]));
    assert!(b.authorize(&req, None, Some(&token)).is_err());
    let row = audited(&f.store, "CapabilityRequired");
    assert_eq!(row["conversation"], "8", "{row}");
    assert_eq!(row["thread"], "5", "{row}");

    // The gate's own refusal.
    let v = check(b, "t3", Some("8"), Some("5"), &[write("/inbox/a")]);
    assert_eq!(v["verdict"], "deny", "{v}");
    let row = audited(&f.store, "CapabilityDenied");
    assert_eq!(row["conversation"], "8", "{row}");
    assert_eq!(row["thread"], "5", "{row}");

    // A host call with no token has neither.
    assert!(b.authorize(&req, None, None).is_err());
    let row = audited(&f.store, "CapabilityRequired");
    assert_eq!(row["conversation"], Value::Null, "{row}");
    assert_eq!(row["thread"], Value::Null, "{row}");

    // A `conversation` grant's row names its thread root.
    b.admin()
        .set(conversation_spec(
            Verb::Write,
            "/fs/files",
            Mode::Allow,
            "5",
        ))
        .unwrap();
    let row = audited(&f.store, "GrantSet");
    assert_eq!(row["conversation"], "5", "{row}");
    assert_eq!(row["scope"], "conversation", "{row}");
}

/// A `GET` of `url`.
fn page(url: &str) -> Request {
    Request::net("GET", url).unwrap()
}

/// A lasting grant of `read` on `p` (prefix) in `mode`, of `scope` (`thread` for a
/// `conversation` grant), from Settings.
fn net_grant(b: &Arc<Broker>, p: &str, mode: Mode, scope: GrantScope, thread: Option<&str>) -> i64 {
    b.admin()
        .set(GrantSpec {
            verb: Verb::Read,
            path: path::parse(p).unwrap(),
            matching: Match::Prefix,
            kind: GrantKind::Plain,
            mode,
            scope,
            conversation: thread.map(Into::into),
            label: None,
        })
        .unwrap()
}

/// Fix round 1, I1: a redirect hop is checked in its call's thread, so a "This conversation"
/// deny still wins over a broader lasting allow that covered the first hop.
#[test]
fn redirect_hop_sees_thread_deny() {
    let f = fixture();
    let b = &f.broker;
    net_grant(
        b,
        "/net/https/com.example",
        Mode::Allow,
        GrantScope::Always,
        None,
    );
    net_grant(
        b,
        "/net/https/com.example.evil/",
        Mode::Deny,
        GrantScope::Conversation,
        Some("5"),
    );
    let first = page("https://a.example.com/start");
    let hop = page("https://evil.example.com/x");

    let in5 = lease(&check(b, "t1", Some("5"), Some("5"), &[]));
    let auth = b.authorize(&first, None, Some(&in5)).unwrap();
    assert!(!b.covered_by(&auth, &hop, false, Some(&in5)));
    assert!(b.authorize(&hop, None, Some(&in5)).is_err());

    // Thread 6 holds no deny: the domain allow covers the hop there.
    let in6 = lease(&check(b, "t2", Some("6"), Some("6"), &[]));
    let auth = b.authorize(&first, None, Some(&in6)).unwrap();
    assert!(b.covered_by(&auth, &hop, false, Some(&in6)));

    // A token that is no longer live covers nothing.
    b.cancel_task("t2").unwrap();
    assert!(!b.covered_by(&auth, &hop, false, Some(&in6)));
}

/// Fix round 1, m5: a hop covered by the "This conversation" allow its first hop ran on is
/// covered in that thread, as with an Always or 1-hour allow, and not in another thread.
#[test]
fn redirect_hop_covered_by_thread_allow() {
    let f = fixture();
    let b = &f.broker;
    let first = page("https://a.example.com/start");
    let hop = page("https://b.example.com/x");
    for (scope, thread) in [
        (GrantScope::Always, None),
        (GrantScope::OneHour, Some("5")),
        (GrantScope::Conversation, Some("5")),
    ] {
        let id = net_grant(b, "/net/https/com.example", Mode::Allow, scope, thread);
        let in5 = lease(&check(b, "t1", Some("5"), Some("5"), &[]));
        let auth = b.authorize(&first, None, Some(&in5)).unwrap();
        assert_eq!(auth.grant_id, Some(id), "{scope:?}");
        assert!(b.covered_by(&auth, &hop, false, Some(&in5)), "{scope:?}");
        // Never for a pinned hop.
        assert!(!b.covered_by(&auth, &hop, true, Some(&in5)), "{scope:?}");
        // The same authorization does not cover the hop under a call in thread 6, unless the
        // grant is global.
        let in6 = lease(&check(b, "t2", Some("6"), Some("6"), &[]));
        assert_eq!(
            b.covered_by(&auth, &hop, false, Some(&in6)),
            thread.is_none(),
            "{scope:?}"
        );
        b.admin().revoke(id).unwrap();
        b.cancel_task("t1").unwrap();
        b.cancel_task("t2").unwrap();
    }
}

#[test]
fn one_hour_covers_its_conversation_only() {
    let f = fixture();
    let b = &f.broker;
    let req = write("/files/notes.md");
    answer_in(
        b,
        "t1",
        "5",
        &req,
        ApprovalAnswer::Allow(GrantScope::OneHour),
    );
    let grants = b.admin().list().unwrap();
    assert_eq!(grants.len(), 1, "{grants:?}");
    assert_eq!(grants[0].conversation.as_deref(), Some("5"));

    let token = lease(&check(
        b,
        "t2",
        Some("5"),
        Some("5"),
        std::slice::from_ref(&req),
    ));
    assert!(b.authorize(&req, None, Some(&token)).is_ok());
    asked(&check(
        b,
        "t3",
        Some("6"),
        Some("6"),
        std::slice::from_ref(&req),
    ));

    // "Revoke all" for the conversation takes its hour too.
    assert_eq!(b.admin().revoke_thread("5").unwrap(), 1);
    assert!(b.admin().list().unwrap().is_empty());
}

#[test]
fn scheduling_is_allowed_for_this_conversation_never_everywhere() {
    for scope in [GrantScope::Conversation, GrantScope::OneHour] {
        let f = fixture();
        let b = &f.broker;
        let req = schedule("first");
        let id = asked(&check(
            b,
            "t1",
            Some("5"),
            Some("5"),
            std::slice::from_ref(&req),
        ));
        let card = b.pending().unwrap().remove(0);
        assert!(card.conversation_allowed, "{card:?}");
        assert!(!card.always_allowed, "{card:?}");
        assert!(matches!(
            b.answer(&id, ApprovalAnswer::Allow(GrantScope::Always)),
            Err(BrokerError::InvalidGrant(_))
        ));
        b.answer(&id, ApprovalAnswer::Allow(scope)).unwrap();

        // The next schedule, with other arguments, runs in that conversation and asks elsewhere.
        let next = schedule("second");
        lease(&check(
            b,
            "t2",
            Some("5"),
            Some("5"),
            std::slice::from_ref(&next),
        ));
        asked(&check(
            b,
            "t3",
            Some("6"),
            Some("6"),
            std::slice::from_ref(&next),
        ));
    }
}

#[test]
fn a_card_of_no_conversation_offers_no_hour() {
    let f = fixture();
    let b = &f.broker;
    let req = write("/files/notes.md");
    let id = asked(&check(b, "t1", None, None, std::slice::from_ref(&req)));
    let card = b.pending().unwrap().remove(0);
    assert!(
        !card.conversation_allowed && card.always_allowed,
        "{card:?}"
    );
    assert!(matches!(
        b.answer(&id, ApprovalAnswer::Allow(GrantScope::OneHour)),
        Err(BrokerError::InvalidGrant(_))
    ));
}

/// A 1 hour grant stored with no conversation (an earlier release's) applies in every
/// conversation until it expires.
#[test]
fn a_stored_hour_grant_of_no_conversation_still_applies() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("policy.db");
    let (_store, b) = open(&db);
    rusqlite::Connection::open(&db)
        .unwrap()
        .execute(
            "INSERT INTO grants (verb, path, match_kind, mode, scope, created_ms, expires_ms) \
             VALUES ('write', '/fs/files', 'prefix', 'allow', '1h', ?1, ?2)",
            [NOON as i64, NOON as i64 + 3_600_000],
        )
        .unwrap();
    let req = write("/files/notes.md");
    lease(&check(
        &b,
        "t1",
        Some("5"),
        Some("5"),
        std::slice::from_ref(&req),
    ));
}

/// Scheduling is never allowed everywhere, but it can always be denied.
#[test]
fn scheduling_can_be_denied_always() {
    let f = fixture();
    let b = &f.broker;
    let req = schedule("first");
    let id = asked(&check(
        b,
        "t1",
        Some("5"),
        Some("5"),
        std::slice::from_ref(&req),
    ));
    b.answer(&id, ApprovalAnswer::Deny(GrantScope::Always))
        .unwrap();
    let grants = b.admin().list().unwrap();
    assert_eq!(grants.len(), 1, "{grants:?}");
    assert_eq!(grants[0].mode, Mode::Deny);
}

/// A pending approval carries the thread it is filed under, which the card names.
#[test]
fn a_pending_approval_names_its_thread() {
    let f = fixture();
    let b = &f.broker;
    asked(&check(
        b,
        "t1",
        Some("7"),
        Some("5"),
        &[write("/files/a.md")],
    ));
    asked(&check(b, "t2", None, None, &[write("/files/b.md")]));
    let threads: Vec<_> = b.pending().unwrap().into_iter().map(|p| p.thread).collect();
    assert_eq!(threads, [Some("5".to_owned()), None]);
}

/// Scheduling an agent run in conversation 5: a schedule with a `prompt`.
fn run_schedule(label: &str) -> Request {
    Request::schedule("5", json!({"label": label, "when": "in 2h", "prompt": "p"})).unwrap()
}

/// Every shape of schedule that runs the agent in conversation 5.
fn run_schedules() -> Vec<Request> {
    [
        json!({"label": "a", "when": "in 2h", "prompt": "p"}),
        json!({"label": "b", "when": "in 2h", "prompt": "p", "report": true}),
        json!({"label": "c", "when": "in 2h", "message": "m", "prompt": "p"}),
        json!({"label": "d", "when": "in 2h", "message": "m", "prompt": "p", "start": "on_open"}),
    ]
    .into_iter()
    .map(|args| Request::schedule("5", args).unwrap())
    .collect()
}

/// Whether task `task` of thread 5 is asked about `req`, or runs.
fn verdict(b: &Broker, task: &str, req: &Request) -> String {
    let v = check(b, task, Some("5"), Some("5"), std::slice::from_ref(req));
    v["verdict"].as_str().unwrap().to_owned()
}

const LASTING: [GrantScope; 2] = [GrantScope::Conversation, GrantScope::OneHour];

#[test]
fn a_reminder_permission_does_not_cover_an_agent_run() {
    for scope in LASTING {
        let f = fixture();
        let b = &f.broker;
        answer_in(b, "t1", "5", &schedule("a"), ApprovalAnswer::Allow(scope));
        assert_eq!(verdict(b, "t2", &schedule("b")), "allow", "{scope:?}");
        for (n, run) in run_schedules().iter().enumerate() {
            assert_eq!(
                verdict(b, &format!("r{n}"), run),
                "ask",
                "{scope:?} {run:?}"
            );
        }
    }
}

#[test]
fn an_agent_run_permission_covers_agent_runs_only() {
    for scope in LASTING {
        let f = fixture();
        let b = &f.broker;
        answer_in(
            b,
            "t1",
            "5",
            &run_schedule("a"),
            ApprovalAnswer::Allow(scope),
        );
        for (n, run) in run_schedules().iter().enumerate() {
            assert_eq!(verdict(b, &format!("r{n}"), run), "allow", "{scope:?}");
        }
        assert_eq!(verdict(b, "t2", &schedule("b")), "ask", "{scope:?}");
    }
}

#[test]
fn an_agent_run_is_allowed_once_on_its_card() {
    let f = fixture();
    let b = &f.broker;
    let run = run_schedule("a");
    answer_in(b, "t1", "5", &run, ApprovalAnswer::Allow(GrantScope::Once));
    assert_eq!(verdict(b, "t1", &run), "allow");
    assert_eq!(verdict(b, "t2", &run), "ask");
}

const DENIALS: [GrantScope; 3] = [
    GrantScope::Conversation,
    GrantScope::OneHour,
    GrantScope::Always,
];

#[test]
fn a_lasting_deny_on_a_reminder_card_refuses_both() {
    for scope in DENIALS {
        let f = fixture();
        let b = &f.broker;
        answer_in(b, "t1", "5", &schedule("a"), ApprovalAnswer::Deny(scope));
        assert_eq!(verdict(b, "t2", &schedule("b")), "deny", "{scope:?}");
        for (n, run) in run_schedules().iter().enumerate() {
            assert_eq!(verdict(b, &format!("r{n}"), run), "deny", "{scope:?}");
        }
    }
}

#[test]
fn a_lasting_deny_on_an_agent_run_card_refuses_agent_runs_only() {
    for scope in DENIALS {
        let f = fixture();
        let b = &f.broker;
        answer_in(
            b,
            "t1",
            "5",
            &run_schedule("a"),
            ApprovalAnswer::Deny(scope),
        );
        for (n, run) in run_schedules().iter().enumerate() {
            assert_eq!(verdict(b, &format!("r{n}"), run), "deny", "{scope:?}");
        }
        assert_eq!(verdict(b, "t2", &schedule("b")), "ask", "{scope:?}");
        // A reminder allowed afterwards runs; the agent runs stay denied.
        answer_in(
            b,
            "t3",
            "5",
            &schedule("c"),
            ApprovalAnswer::Allow(GrantScope::Conversation),
        );
        assert_eq!(verdict(b, "t4", &schedule("d")), "allow", "{scope:?}");
        assert_eq!(verdict(b, "t5", &run_schedule("b")), "deny", "{scope:?}");
    }
}

#[test]
fn a_deny_once_on_an_agent_run_card_refuses_that_call_s_runs_only() {
    let f = fixture();
    let b = &f.broker;
    let run = run_schedule("a");
    answer_in(b, "t1", "5", &run, ApprovalAnswer::Deny(GrantScope::Once));
    assert_eq!(verdict(b, "t1", &run), "deny");
    assert_eq!(verdict(b, "t1", &schedule("b")), "ask");
    assert_eq!(verdict(b, "t2", &run), "ask");
}

/// The grants release 2.2.0 stored for schedules: by prefix on `/schedules/<conversation>`,
/// whichever card was answered.
#[test]
fn a_2_2_0_schedule_grant_allows_reminders_only_and_denies_both() {
    let f = fixture();
    let b = &f.broker;
    let spec = |mode| conversation_spec(Verb::Write, "/schedules/5", mode, "5");
    b.admin().set(spec(Mode::Allow)).unwrap();
    assert_eq!(verdict(b, "t1", &schedule("a")), "allow");
    assert_eq!(verdict(b, "t2", &run_schedule("a")), "ask");

    let f = fixture();
    let b = &f.broker;
    b.admin().set(spec(Mode::Deny)).unwrap();
    assert_eq!(verdict(b, "t1", &schedule("a")), "deny");
    assert_eq!(verdict(b, "t2", &run_schedule("a")), "deny");
}

/// The run path is Rust's: a request is declared on the conversation's path alone, and its
/// `prompt` decides which grants it takes.
#[test]
fn the_run_path_is_derived_from_the_prompt() {
    let run = path::parse("/schedules/5/run").unwrap();
    assert_eq!(run_schedule("a").target(), &run);
    assert_eq!(run_schedule("a").path().as_str(), "/schedules/5");
    assert_eq!(schedule("a").target().as_str(), "/schedules/5");
    assert!(Request::new(
        Verb::Write,
        run.clone(),
        Some(json!({"label": "x", "when": "in 2h"}))
    )
    .is_err());
    for bad in ["/schedules/5/x", "/schedules/5/run/x", "/schedules/run"] {
        assert!(path::parse(bad).is_err(), "{bad}");
    }
    // Of the grants below the family root, only a deny is taken.
    let f = fixture();
    let below = |mode| conversation_spec(Verb::Write, "/schedules/5/run", mode, "5");
    assert!(f.broker.admin().set(below(Mode::Ask)).is_err());
    f.broker.admin().set(below(Mode::Deny)).unwrap();
}

#[test]
fn schedule_cards_and_grant_sentences_name_what_they_cover() {
    use pidroid_core::broker::card::grant_sentence;
    let f = fixture();
    let b = &f.broker;
    for (task, req) in [("t1", schedule("a")), ("t2", run_schedule("a"))] {
        let id = asked(&check(
            b,
            task,
            Some("5"),
            Some("5"),
            std::slice::from_ref(&req),
        ));
        let card = b
            .pending()
            .unwrap()
            .into_iter()
            .find(|p| p.id == id)
            .unwrap();
        let what = match task {
            "t1" => "write wants to schedule a reminder for later in this conversation",
            _ => {
                "write wants to schedule an AI run for later in this conversation, which may \
                 cost money"
            }
        };
        assert_eq!(card.what, what);
        b.answer(&id, ApprovalAnswer::Allow(GrantScope::Conversation))
            .unwrap();
    }
    b.admin()
        .set(conversation_spec(
            Verb::Write,
            "/schedules/6",
            Mode::Deny,
            "6",
        ))
        .unwrap();
    b.admin()
        .set(conversation_spec(
            Verb::Write,
            "/schedules/7/run",
            Mode::Deny,
            "7",
        ))
        .unwrap();
    let mut sentences: Vec<String> = b
        .admin()
        .list()
        .unwrap()
        .iter()
        .map(grant_sentence)
        .collect();
    sentences.sort();
    assert_eq!(
        sentences,
        [
            "Schedule AI runs for later, which may cost money",
            "Schedule AI runs for later, which may cost money",
            "Schedule reminders and AI runs for later",
            "Schedule reminders for later",
        ]
    );
}
