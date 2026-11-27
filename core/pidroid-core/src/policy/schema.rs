//! The one current `policy.db` schema, tagged by `PRAGMA user_version`.
//!
//! Pre-release, there are no migrations (ruling O11): a change to the schema edits [`SCHEMA`]
//! and bumps [`VERSION`] when it breaks what is stored, and a database of any other version is
//! refused with an error that says to delete the data directory.

use rusqlite::Connection;

use super::PolicyError;

/// The schema version this build writes and reads. 2: `budget_usage` and `reports` (Tasks 15
/// and 16). 3: no `db:<namespace>` capability (plan 1d Task R), so a stored `db:` grant,
/// approval or notice would no longer read.
pub(crate) const VERSION: i64 = 3;

/// The whole schema. Secrets are not here: they live in `keys/secrets.sealed` (ruling O7).
const SCHEMA: &str = r#"
    -- The append-only audit log, notices and settings.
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

    -- The broker's grants and approvals. Deny and ask grants are capability-wide (ruling O3).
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

    -- The model gateway's counts per local calendar day ("YYYY-MM-DD"; spec §7.5).
    CREATE TABLE budget_usage (
        day TEXT PRIMARY KEY,
        requests INTEGER NOT NULL DEFAULT 0,
        bytes INTEGER NOT NULL DEFAULT 0
    );

    -- Durable's reports (onReport), a ring of the newest 10,000 rows (spec §7.11).
    CREATE TABLE reports (
        id INTEGER PRIMARY KEY,
        at_ms INTEGER NOT NULL,
        kind TEXT NOT NULL,
        json TEXT NOT NULL
    );
"#;

/// Creates the schema in a fresh database (version 0) in one transaction, and accepts one at
/// [`VERSION`]. Any other version, older or newer, is refused as corrupt and left untouched.
pub(crate) fn open_schema(c: &mut Connection) -> Result<(), PolicyError> {
    let current: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    match current {
        VERSION => Ok(()),
        0 => {
            let tx = c.transaction()?;
            tx.execute_batch(SCHEMA)?;
            tx.pragma_update(None, "user_version", VERSION)?;
            tx.commit()?;
            Ok(())
        }
        other => Err(PolicyError::Corrupt(format!(
            "policy.db has schema version {other}, but this build reads only version {VERSION}; \
             there is no migration before release, so delete the data directory and start again"
        ))),
    }
}

/// Checks an untrusted `policy.db` (an archive's): its version must be [`VERSION`] and its
/// `sqlite_schema` rows exactly those of a fresh database, so it carries no extra table, index,
/// view or trigger that the trusted [`PolicyStore`](super::PolicyStore) would then run.
pub(crate) fn check_schema(c: &Connection) -> Result<(), PolicyError> {
    let version: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version != VERSION {
        return Err(PolicyError::Corrupt(format!(
            "policy.db has schema version {version}, but this build restores only version \
             {VERSION}"
        )));
    }
    let mut fresh = Connection::open_in_memory()?;
    open_schema(&mut fresh)?;
    if schema_rows(c)? != schema_rows(&fresh)? {
        return Err(PolicyError::Corrupt(
            "policy.db schema differs from this build's".into(),
        ));
    }
    Ok(())
}

type SchemaRow = (String, String, String, Option<String>);

fn schema_rows(c: &Connection) -> Result<Vec<SchemaRow>, PolicyError> {
    let mut stmt =
        c.prepare("SELECT type, name, tbl_name, sql FROM sqlite_schema ORDER BY type, name")?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}
