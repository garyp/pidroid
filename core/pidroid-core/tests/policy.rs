//! `policy.db`: the trusted, Rust-only store for the audit log and notices (Phase 1a Task 6).

use pidroid_core::policy::{AuditEvent, AuditKind, AuditSink, NoticeKind, PolicyStore};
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
        kind: AuditKind::Restore { grants_restored: 3 },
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
fn migrations_idempotent() {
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
    assert_eq!(v, 4);
    let mode: String = c
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
}

#[test]
fn migration_prunes_narrow_restrictive_grants() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("policy.db");
    drop(PolicyStore::open(&path).unwrap());
    let c = rusqlite::Connection::open(&path).unwrap();
    let exact = r#"{"kind":"exact","params":{"kind":"fs","path":"/files/a.md"}}"#;
    for (target, mode) in [
        (exact, "deny"),
        (r#"{"kind":"prefix","path":"/files/a"}"#, "ask"),
        (r#"{"kind":"any"}"#, "deny"),
        (exact, "allow"),
    ] {
        c.execute(
            "INSERT INTO grants(capability, target_json, mode, scope, created_ms) \
             VALUES ('fs:/files:write', ?1, ?2, 'always', 0)",
            [target, mode],
        )
        .unwrap();
    }
    c.execute_batch("PRAGMA user_version = 3").unwrap();
    drop(c);
    drop(PolicyStore::open(&path).unwrap());
    let c = rusqlite::Connection::open(&path).unwrap();
    let v: i64 = c
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(v, 4);
    let mut stmt = c
        .prepare("SELECT target_json, mode FROM grants ORDER BY id")
        .unwrap();
    let left: Vec<(String, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        left,
        [
            (r#"{"kind":"any"}"#.to_string(), "deny".to_string()),
            (exact.to_string(), "allow".to_string()),
        ]
    );
    // One `GrantRevoked` audit row per pruned grant (the exact deny and the prefix ask).
    let mut stmt = c
        .prepare("SELECT at_ms, ext, detail_json FROM audit WHERE kind = 'GrantRevoked'")
        .unwrap();
    let revoked: Vec<(i64, Option<String>, String)> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(revoked.len(), 2, "{revoked:?}");
    for (at_ms, ext, detail) in &revoked {
        assert!(*at_ms > 1_600_000_000_000, "at_ms = {at_ms}");
        assert_eq!(*ext, None);
        assert_eq!(detail, r#"{"capability":"fs:/files:write"}"#);
    }
}

#[test]
fn newer_schema_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("policy.db");
    let c = rusqlite::Connection::open(&path).unwrap();
    c.execute_batch("PRAGMA user_version = 99").unwrap();
    drop(c);
    let err = PolicyStore::open(&path).err().expect("newer schema opened");
    assert!(err.to_string().starts_with("policy data corrupt"), "{err}");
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
