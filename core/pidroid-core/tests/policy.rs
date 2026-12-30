//! `policy.db`: the trusted, Rust-only store for the audit log and notices (Phase 1a Task 6).

use pidroid_core::policy::{
    AuditEvent, AuditKind, AuditSink, NoticeKind, PolicyStore, MAX_NOTICES,
};
use serde_json::json;

fn store() -> (tempfile::TempDir, std::sync::Arc<PolicyStore>) {
    let dir = tempfile::tempdir().unwrap();
    let store = PolicyStore::open(&dir.path().join("policy/policy.db")).unwrap();
    (dir, store)
}

#[test]
fn audit_is_append_only() {
    let (_dir, store) = store();
    store.record(AuditEvent {
        ext: Some("demo".into()),
        kind: AuditKind::SqlDenied {
            db: "a.db".into(),
            detail: "attach".into(),
        },
    });
    for sql in [
        "UPDATE audit SET kind = 'x'",
        "DELETE FROM audit",
        "DELETE FROM audit WHERE id = 1",
    ] {
        let err = store.execute_for_test(sql).unwrap_err();
        assert!(err.to_string().contains("append-only"), "{sql}: {err}");
    }
    let tail = store.audit_tail(10).unwrap();
    assert_eq!(tail.len(), 1);
    assert_eq!(tail[0].ext.as_deref(), Some("demo"));
    assert_eq!(tail[0].kind, "SqlDenied");
    assert_eq!(tail[0].detail, json!({"db": "a.db", "detail": "attach"}));
    assert!(tail[0].at_ms > 0);
}

#[test]
fn audit_tail_newest_first_and_limited() {
    let (_dir, store) = store();
    store.record(AuditEvent {
        ext: None,
        kind: AuditKind::Export,
    });
    store.record(AuditEvent {
        ext: None,
        kind: AuditKind::Restore {
            grants_restored: 3,
            parts: vec![],
        },
    });
    let tail = store.audit_tail(1).unwrap();
    assert_eq!(tail.len(), 1);
    assert_eq!(tail[0].kind, "Restore");
    assert_eq!(tail[0].detail, json!({"grants_restored": 3}));
    let tail = store.audit_tail(10).unwrap();
    assert_eq!(tail[1].kind, "Export");
    assert_eq!(tail[1].detail, json!({}));
}

#[test]
fn schema_reopens() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("policy.db");
    let first = PolicyStore::open(&path).unwrap();
    first.record(AuditEvent {
        ext: None,
        kind: AuditKind::Export,
    });
    drop(first);
    let again = PolicyStore::open(&path).unwrap();
    assert_eq!(again.audit_tail(10).unwrap().len(), 1);
    drop(again);
    let c = rusqlite::Connection::open(&path).unwrap();
    let v: i64 = c
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(v, pidroid_core::policy::schema_version());
    let mode: String = c
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
    // Secrets live in `keys/secrets.sealed` (O7), not here.
    let secrets: i64 = c
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE name = 'secrets'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(secrets, 0);
}

/// Any schema version but this build's is refused, older or newer, with
/// an error that says to clear PiDroid's storage. Nothing is changed.
#[test]
fn other_schema_versions_refused() {
    for version in [1, 2, 3, 4, 5, 6, 8, 9, 99, -1] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("policy.db");
        let c = rusqlite::Connection::open(&path).unwrap();
        c.execute_batch(&format!("PRAGMA user_version = {version}"))
            .unwrap();
        drop(c);
        let Some(err) = PolicyStore::open(&path).err() else {
            panic!("schema version {version} opened");
        };
        let msg = err.to_string();
        assert!(msg.starts_with("policy data corrupt"), "{msg}");
        assert!(msg.contains(&format!("version {version}")), "{msg}");
        assert!(msg.contains("Clear storage"), "{msg}");
        let c = rusqlite::Connection::open(&path).unwrap();
        let v: i64 = c
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(v, version);
    }
}

/// Plan 2g's `policy.db` 7 (the default model row carries its provider): a version 6 database
/// is refused with the existing text and left untouched.
#[test]
fn version_6_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("policy.db");
    let c = rusqlite::Connection::open(&path).unwrap();
    c.execute_batch(
        "CREATE TABLE settings (key TEXT PRIMARY KEY, value_json TEXT NOT NULL); \
         INSERT INTO settings VALUES ('agent.default', '{\"modelId\":\"m\",\"thinkingLevel\":\"off\"}'); \
         PRAGMA user_version = 6",
    )
    .unwrap();
    drop(c);
    let err = PolicyStore::open(&path).err().expect("version 6 opened");
    assert_eq!(
        err.to_string(),
        format!(
            "policy data corrupt: policy.db has schema version 6, but this build reads only version {}; \
             clear PiDroid's storage (Android Settings → \
             Apps → PiDroid → Storage & cache → Clear storage) and start again",
            pidroid_core::policy::schema_version()
        )
    );
    // Its version and rows are as they were (opening it may switch the journal to WAL first).
    let c = rusqlite::Connection::open(&path).unwrap();
    let v: i64 = c
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(v, 6);
    let row: String = c
        .query_row(
            "SELECT value_json FROM settings WHERE key = 'agent.default'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(row, r#"{"modelId":"m","thinkingLevel":"off"}"#);
}

/// Phase 6's `policy.db` 9 (`approvals.calendars` and the `calendars` grant target, R1): a
/// version 8 database is refused with the existing text and left untouched.
#[test]
fn version_8_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("policy.db");
    let c = rusqlite::Connection::open(&path).unwrap();
    c.execute_batch("PRAGMA user_version = 8").unwrap();
    drop(c);
    let err = PolicyStore::open(&path).err().expect("version 8 opened");
    assert_eq!(
        err.to_string(),
        format!(
            "policy data corrupt: policy.db has schema version 8, but this build reads only version {}; \
             clear PiDroid's storage (Android Settings → \
             Apps → PiDroid → Storage & cache → Clear storage) and start again",
            pidroid_core::policy::schema_version()
        )
    );
    let c = rusqlite::Connection::open(&path).unwrap();
    let v: i64 = c
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(v, 8);
}

/// Phase 6a's `policy.db` 10 (grants and approvals in verbs and paths): a version 9 database
/// is refused with the existing text and left untouched.
#[test]
fn version_9_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("policy.db");
    let c = rusqlite::Connection::open(&path).unwrap();
    c.execute_batch(
        "CREATE TABLE grants (id INTEGER PRIMARY KEY, capability TEXT NOT NULL); \
         INSERT INTO grants VALUES (1, 'net:https://a.example'); \
         PRAGMA user_version = 9",
    )
    .unwrap();
    drop(c);
    let err = PolicyStore::open(&path).err().expect("version 9 opened");
    assert_eq!(
        err.to_string(),
        format!(
            "policy data corrupt: policy.db has schema version 9, but this build reads only version {}; \
             clear PiDroid's storage (Android Settings → \
             Apps → PiDroid → Storage & cache → Clear storage) and start again",
            pidroid_core::policy::schema_version()
        )
    );
    let c = rusqlite::Connection::open(&path).unwrap();
    let v: i64 = c
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(v, 9);
    let row: String = c
        .query_row("SELECT capability FROM grants WHERE id = 1", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(row, "net:https://a.example");
}

/// Values: the `grants` and `approvals` columns of `policy.db` 10, and the `(verb, path)`
/// index.
#[test]
fn schema_10_columns() {
    let (dir, store) = store();
    drop(store);
    let c = rusqlite::Connection::open(dir.path().join("policy/policy.db")).unwrap();
    let columns = |table: &str| -> Vec<String> {
        let mut st = c
            .prepare(&format!(
                "SELECT name FROM pragma_table_info('{table}') ORDER BY cid"
            ))
            .unwrap();
        st.query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    assert_eq!(
        columns("grants"),
        [
            "id",
            "verb",
            "path",
            "match_kind",
            "args_pin",
            "mode",
            "scope",
            "conversation",
            "label",
            "created_ms",
            "expires_ms",
            "consumed",
            "approval"
        ]
    );
    let approvals = columns("approvals");
    for col in [
        "conversation",
        "thread",
        "choices",
        "covered",
        "request_json",
    ] {
        assert!(
            approvals.iter().any(|c| c == col),
            "{col} missing: {approvals:?}"
        );
    }
    assert!(!approvals.iter().any(|c| c == "calendars"), "{approvals:?}");
    let index: String = c
        .query_row(
            "SELECT group_concat(name) FROM pragma_index_info('grants_verb_path')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(index, "verb,path");
}

#[test]
fn notices_roundtrip() {
    let (_dir, store) = store();
    let a = store
        .add_notice(NoticeKind::BudgetWarning, json!({"metric": "requests"}))
        .unwrap();
    let b = store
        .add_notice(NoticeKind::StorageTerminal, json!({}))
        .unwrap();
    let list = store.notices().unwrap();
    assert_eq!(
        list.iter().map(|n| n.id).collect::<Vec<_>>(),
        vec![b, a],
        "newest first"
    );
    assert_eq!(list[1].kind, NoticeKind::BudgetWarning);
    assert_eq!(list[1].detail, json!({"metric": "requests"}));
    store.dismiss_notice(a).unwrap();
    store.dismiss_notice(b).unwrap();
    assert!(store.notices().unwrap().is_empty());

    let kind = NoticeKind::CapabilityRequired;
    let day = "2026-11-25";
    let first = store
        .add_notice_once_per_day(kind, "net:https://x.test", day, json!({"c": 1}))
        .unwrap();
    assert!(first.is_some());
    // Same key and day: none, even after the first is dismissed.
    store.dismiss_notice(first.unwrap()).unwrap();
    assert_eq!(
        store
            .add_notice_once_per_day(kind, "net:https://x.test", day, json!({"c": 2}))
            .unwrap(),
        None
    );
    // Another day, another key, or another kind with the same key: a new notice each.
    for (k, key, d) in [
        (kind, "net:https://x.test", "2026-11-26"),
        (kind, "net:https://y.test", day),
        (NoticeKind::BudgetCap, "net:https://x.test", day),
    ] {
        assert!(store
            .add_notice_once_per_day(k, key, d, json!({}))
            .unwrap()
            .is_some());
    }
    assert_eq!(store.notices().unwrap().len(), 3);
}

/// Adding a notice (not a same-day duplicate) and dismissing one bump the notice counter.
#[test]
fn notice_changes_bump() {
    let (_d, s) = store();
    let mut rx = s.subscribe_notices();
    rx.borrow_and_update();
    let id = s
        .add_notice(NoticeKind::StorageTerminal, json!({}))
        .unwrap();
    assert!(rx.has_changed().unwrap());
    rx.borrow_and_update();
    let day = "2026-11-26";
    s.add_notice_once_per_day(NoticeKind::BudgetCap, "cap", day, json!({}))
        .unwrap()
        .unwrap();
    assert!(rx.has_changed().unwrap());
    rx.borrow_and_update();
    assert!(s
        .add_notice_once_per_day(NoticeKind::BudgetCap, "cap", day, json!({}))
        .unwrap()
        .is_none());
    assert!(!rx.has_changed().unwrap());
    s.dismiss_notice(id).unwrap();
    assert!(rx.has_changed().unwrap());
    rx.borrow_and_update();
    s.dismiss_notice(id).unwrap();
    assert!(!rx.has_changed().unwrap());
}

/// The notices read is bounded: the newest `MAX_NOTICES`.
#[test]
fn notices_bounded() {
    let (_d, s) = store();
    let ids: Vec<i64> = (0..MAX_NOTICES + 20)
        .map(|_| {
            s.add_notice(NoticeKind::StorageTerminal, json!({}))
                .unwrap()
        })
        .collect();
    let list = s.notices().unwrap();
    assert_eq!(list.len(), MAX_NOTICES);
    assert_eq!(list[0].id, *ids.last().unwrap());
}

/// Other kinds come before `CapabilityRequired`, then newest first, so a flood of refusals
/// never pushes a `StorageTerminal` or `BudgetCap` notice out of the bounded read.
#[test]
fn notices_keep_other_kinds() {
    let (_d, s) = store();
    let terminal = s
        .add_notice(NoticeKind::StorageTerminal, json!({}))
        .unwrap();
    let cap = s.add_notice(NoticeKind::BudgetCap, json!({})).unwrap();
    let day = "2026-11-27";
    let refusals: Vec<i64> = (0..MAX_NOTICES + 5)
        .map(|i| {
            s.add_notice_once_per_day(
                NoticeKind::CapabilityRequired,
                &format!("net:https://h{i}.test"),
                day,
                json!({}),
            )
            .unwrap()
            .unwrap()
        })
        .collect();
    let list = s.notices().unwrap();
    assert_eq!(list.len(), MAX_NOTICES);
    assert_eq!(list[0].id, cap, "other kinds first, newest first");
    assert_eq!(list[1].id, terminal);
    assert_eq!(list[2].id, *refusals.last().unwrap());
    assert!(list[2..]
        .iter()
        .all(|n| n.kind == NoticeKind::CapabilityRequired));
}

/// Fix wave M3: the one `TasksBlocked` notice follows the blocked count. An open one takes the
/// new count; one the user dismissed comes back only when more tasks are blocked than it
/// stood for (a drop lowers that), and none blocked dismisses it and starts again from zero.
#[test]
fn blocked_notice_comes_back_only_for_more_tasks() {
    let (_dir, s) = store();
    let open = |s: &PolicyStore| -> Vec<(i64, serde_json::Value)> {
        s.notices()
            .unwrap()
            .into_iter()
            .filter(|n| n.kind == NoticeKind::TasksBlocked)
            .map(|n| (n.id, n.detail))
            .collect()
    };
    assert_eq!(s.sync_blocked_notice(0).unwrap(), None);
    assert!(open(&s).is_empty());
    let id = s.sync_blocked_notice(2).unwrap().expect("added");
    assert_eq!(open(&s), [(id, json!({"count": 2}))]);
    // Open: the count follows, no second notice.
    assert_eq!(s.sync_blocked_notice(3).unwrap(), None);
    assert_eq!(open(&s), [(id, json!({"count": 3}))]);
    // Dismissed at 3: not back for 3 or fewer.
    s.dismiss_notice(id).unwrap();
    assert_eq!(s.sync_blocked_notice(3).unwrap(), None);
    assert!(open(&s).is_empty());
    // A drop to 1, then 2: more than the 1 still blocked, so it comes back.
    assert_eq!(s.sync_blocked_notice(1).unwrap(), None);
    assert!(open(&s).is_empty());
    let id = s
        .sync_blocked_notice(2)
        .unwrap()
        .expect("back for more tasks");
    assert_eq!(open(&s), [(id, json!({"count": 2}))]);
    // None blocked: dismissed, and any later block is new.
    assert_eq!(s.sync_blocked_notice(0).unwrap(), None);
    assert!(open(&s).is_empty());
    let id = s.sync_blocked_notice(1).unwrap().expect("a new block");
    assert_eq!(open(&s), [(id, json!({"count": 1}))]);
}

#[test]
fn audit_pages_back_by_row_id_to_the_first_row() {
    let (_dir, store) = store();
    for _ in 0..450 {
        store.record(AuditEvent {
            ext: None,
            kind: AuditKind::Export,
        });
    }
    let (mut before, mut ids) = (None, Vec::new());
    loop {
        let page = store.audit_page(before, 200).unwrap();
        ids.extend(page.iter().map(|r| r.id));
        if page.len() < 200 {
            break;
        }
        before = ids.last().copied();
    }
    assert_eq!(ids.len(), 450);
    assert!(ids.windows(2).all(|w| w[0] == w[1] + 1));
}
