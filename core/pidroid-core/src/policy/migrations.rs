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
