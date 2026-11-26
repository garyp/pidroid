//! `policy.db` schema migrations, applied in order by `PRAGMA user_version`.
//!
//! Migration `n` (1-based) is `MIGRATIONS[n - 1]`. Never edit one that has shipped: append a
//! new one instead.

use rusqlite::Connection;

use super::PolicyError;

pub(crate) const MIGRATIONS: &[&str] = &[
    // 1: the append-only audit log, notices and settings.
    r#"
    CREATE TABLE audit (
        id INTEGER PRIMARY KEY,
        at_ms INTEGER NOT NULL,
        ext TEXT,
        kind TEXT NOT NULL,
        detail_json TEXT NOT NULL
    );
    CREATE TRIGGER audit_no_update BEFORE UPDATE ON audit
    BEGIN SELECT RAISE(ABORT, 'audit is append-only'); END;
    CREATE TRIGGER audit_no_delete BEFORE DELETE ON audit
    BEGIN SELECT RAISE(ABORT, 'audit is append-only'); END;

    CREATE TABLE notices (
        id INTEGER PRIMARY KEY,
        at_ms INTEGER NOT NULL,
        kind TEXT NOT NULL,
        dedupe_key TEXT,
        detail_json TEXT NOT NULL,
        dismissed INTEGER NOT NULL DEFAULT 0
    );
    CREATE UNIQUE INDEX notices_dedupe ON notices(dedupe_key) WHERE dedupe_key IS NOT NULL;

    CREATE TABLE settings (
        key TEXT PRIMARY KEY,
        value_json TEXT NOT NULL
    );
    "#,
    // 2: the broker's grants and approvals (Task 8).
    r#"
    CREATE TABLE grants (
        id INTEGER PRIMARY KEY,
        capability TEXT NOT NULL,
        target_json TEXT NOT NULL,
        mode TEXT NOT NULL,
        scope TEXT NOT NULL,
        created_ms INTEGER NOT NULL,
        expires_ms INTEGER,
        consumed INTEGER NOT NULL DEFAULT 0,
        approval TEXT
    );
    CREATE INDEX grants_capability ON grants(capability);

    CREATE TABLE approvals (
        id TEXT PRIMARY KEY,
        task_id TEXT NOT NULL,
        tool TEXT NOT NULL,
        request_json TEXT NOT NULL,
        attempt INTEGER NOT NULL,
        created_ms INTEGER NOT NULL,
        agent_says TEXT,
        answer TEXT,
        scope TEXT,
        answered_ms INTEGER,
        delivered INTEGER NOT NULL DEFAULT 0
    );
    CREATE INDEX approvals_pair ON approvals(task_id, request_json, attempt);
    CREATE INDEX approvals_pending ON approvals(answer) WHERE answer IS NULL;
    "#,
    // 3: sealed secrets (Task 12a). `sealed` is a `SecretCipher` output whose AAD is `name`.
    r#"
    CREATE TABLE secrets (
        name TEXT PRIMARY KEY,
        binding_json TEXT NOT NULL,
        sealed BLOB NOT NULL
    );
    "#,
    // 4: deny and ask grants are capability-wide (ruling O3); drop narrower ones, auditing
    // each as `GrantRevoked` (the shape `AuditKind::GrantRevoked` records).
    r#"
    INSERT INTO audit(at_ms, ext, kind, detail_json)
    SELECT CAST((julianday('now') - 2440587.5) * 86400000 AS INTEGER), NULL, 'GrantRevoked',
           json_object('capability', capability)
    FROM grants WHERE mode <> 'allow' AND json_extract(target_json, '$.kind') <> 'any'
    ORDER BY id;
    DELETE FROM grants WHERE mode <> 'allow' AND json_extract(target_json, '$.kind') <> 'any';
    "#,
];

/// Brings `c` up to the latest schema, one transaction per migration. A database from a newer
/// build (a `user_version` past the last migration) is refused as corrupt.
pub(crate) fn migrate(c: &mut Connection) -> Result<(), PolicyError> {
    let current: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    let latest = MIGRATIONS.len() as i64;
    if !(0..=latest).contains(&current) {
        return Err(PolicyError::Corrupt(format!(
            "schema version {current} is not one this build knows (latest {latest})"
        )));
    }
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(current as usize) {
        let tx = c.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", i as i64 + 1)?;
        tx.commit()?;
    }
    Ok(())
}
