//! The one current `policy.db` schema, tagged by `PRAGMA user_version`.
//!
//! A database at [`VERSION`] is opened as it is; one at [`RELEASE_2_0_0`], the version 2.0.0
//! shipped, is migrated to [`VERSION`] when the store opens it; any other version is refused with
//! an error that says to clear PiDroid's storage (`AGENTS.md`, "Data compatibility"). A later
//! change to the schema adds to the migration from the last release's version.

use rusqlite::Connection;

use super::PolicyError;

/// The schema version this build writes and reads. 2: `budget_usage` and `reports` (Tasks 15
/// and 16). 3: no `db:<namespace>` capability (plan 1d Task R), so a stored `db:` grant,
/// approval or notice would no longer read. 4 (plan 2a, P4): the extension tables, and every
/// other stored-format change of plan 2a with them: attachments per conversation
/// (`inbox/attachments/<conversation id>/…`) and the `request` detail of capability notices.
/// 5 (plan 2b Task 6): the API stamp each proposal's tests passed under, kept by the version
/// it installs (`tests_stamp`). 6 (single-path approvals): `approvals.local_network` and
/// `pinned_ip`, the card of a redirect hop to a device on the user's local network. 7 (plan 2g):
/// `approvals.uses_keys`, the saved keys a `net` card names (C22, Task 6), and the rest of 2g's
/// stored-format changes with it: the `agent.default` setting names its provider
/// (`{provider, modelId, thinkingLevel}`, Task 7). 8 (Phase 4 Task 6): an `mcp` request's
/// stored params carry `args_text`, the arguments' source text (approvals and grants). 9 (Phase 6
/// Task 2): a card's picker and its grant target (P6/P7). 10 (Phase 6a, permissions as paths): every request, grant,
/// approval and notice in the `{verb, path, args}` shape; `grants` keyed by verb and path with
/// `match_kind`, `args_pin`, `conversation` and `label`; `approvals.conversation`, `thread`,
/// `choices` and `covered` in place of version 9's picker. 11: `ext_runs`, the extension runs
/// bound to a Durable task (`crate::ui_runs`). 12: the dialog each run shows (`ext_runs.input_*`). 13: the source
/// update notice is stored under its own name, `SourceUpdate`.
pub(crate) const VERSION: i64 = 13;

/// The version PiDroid 2.0.0 writes: [`SCHEMA`] alone, with source update notices stored as
/// `SourceEditsParked`.
pub const RELEASE_2_0_0: i64 = 10;

/// The schema of [`RELEASE_2_0_0`], exactly as 2.0.0 wrote it: never edit it, not even the
/// whitespace inside a statement; a change goes in [`SINCE_2_0_0`] and the migration. Secrets are
/// not here: they live in `keys/secrets.sealed`. A fresh database runs it and then
/// [`SINCE_2_0_0`], as the migration does, so both store the same schema text (the restore
/// compares it).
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

    -- The broker's grants and approvals. A grant is a verb and a path, matched by prefix or
    -- exactly (`match_kind`: MATCH is an SQLite keyword); deny and ask grants are only at a
    -- family root (B5). `args_pin`: a Once lease's card arguments. `conversation`: the thread
    -- root id of a `conversation` grant. `label`: an item grant's display name.
    CREATE TABLE grants (
        id INTEGER PRIMARY KEY,
        verb TEXT NOT NULL,
        path TEXT NOT NULL,
        match_kind TEXT NOT NULL,
        args_pin TEXT,
        mode TEXT NOT NULL,
        scope TEXT NOT NULL,
        conversation TEXT,
        label TEXT,
        created_ms INTEGER NOT NULL,
        expires_ms INTEGER,
        consumed INTEGER NOT NULL DEFAULT 0,
        approval TEXT
    );
    CREATE INDEX grants_verb_path ON grants(verb, path);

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
        delivered INTEGER NOT NULL DEFAULT 0,
        -- 1: a redirect hop to a private address (Broker::gate), answered once or denied only.
        local_network INTEGER NOT NULL DEFAULT 0,
        -- The address such a hop was pinned to, so a restart keeps it local (and pinned).
        pinned_ip TEXT,
        -- A `net` card's saved key names (JSON array), read once when it was filed (C22).
        uses_keys TEXT,
        -- The conversation the call ran in and its thread root id (Phase 6 attribution).
        conversation TEXT,
        thread TEXT,
        -- A picker card's choices: an MCP elicitation request schema (JSON), Rust-built.
        choices TEXT,
        -- The items a picker card shows as already allowed: JSON [{id, title, scope}].
        covered TEXT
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

    -- Installed extension versions (plan 2a Task 6). `digest` is the pin: the snapshot's
    -- SHA-256, hex. `manifest_json` is the version's package.json. `seq` is the install order.
    -- A version is immutable; at most one version of a name is active. `tests_stamp` is the
    -- API stamp (`ext::api_stamp()`) its tests last passed under; NULL: they never passed.
    CREATE TABLE extensions (
        name TEXT NOT NULL,
        version TEXT NOT NULL,
        digest TEXT NOT NULL,
        manifest_json TEXT NOT NULL,
        installed_ms INTEGER NOT NULL,
        seq INTEGER NOT NULL,
        active INTEGER NOT NULL DEFAULT 0,
        load_error TEXT,
        tests_stamp TEXT,
        PRIMARY KEY (name, version)
    );
    CREATE UNIQUE INDEX extensions_active ON extensions(name) WHERE active = 1;

    -- Pending proposals, one per name; their files are in <data>/ext-staging/<id>. Its tests
    -- passed before it was staged, under `tests_stamp`.
    CREATE TABLE ext_proposals (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL UNIQUE,
        version TEXT NOT NULL,
        digest TEXT NOT NULL,
        card_json TEXT NOT NULL,
        tests_stamp TEXT NOT NULL,
        created_ms INTEGER NOT NULL
    );
"#;

/// What [`VERSION`] adds to [`RELEASE_2_0_0`]'s schema.
const SINCE_2_0_0: &str = r#"
    -- Extension runs bound to their Durable task (crate::ui_runs), until the run ends: the
    -- extension and version Rust routed the run to, its pseudo-tool, the conversation and thread
    -- root it runs in, the SHA-256 (hex) of its route token, and how many messages it has sent.
    -- While the run waits on a dialog: its number, its surface ({catalogId, components, data,
    -- title?}) and its place in the conversation's queue (the lowest shows).
    CREATE TABLE ext_runs (
        task_id TEXT PRIMARY KEY,
        ext TEXT NOT NULL,
        version TEXT NOT NULL,
        tool TEXT NOT NULL,
        conversation TEXT NOT NULL,
        thread TEXT NOT NULL,
        token_hash TEXT NOT NULL,
        notices INTEGER NOT NULL DEFAULT 0,
        created_ms INTEGER NOT NULL,
        input_n INTEGER,
        input_json TEXT,
        input_seq INTEGER
    );
"#;

/// Creates the schema in a fresh database (version 0) and migrates one at [`RELEASE_2_0_0`],
/// each in one transaction, and accepts one at [`VERSION`]. Any other version, older or newer, is
/// refused as corrupt and left untouched.
pub(crate) fn open_schema(c: &mut Connection) -> Result<(), PolicyError> {
    let current: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    match current {
        VERSION => Ok(()),
        0 => {
            let tx = c.transaction()?;
            tx.execute_batch(SCHEMA)?;
            tx.execute_batch(SINCE_2_0_0)?;
            tx.pragma_update(None, "user_version", VERSION)?;
            tx.commit()?;
            Ok(())
        }
        RELEASE_2_0_0 => {
            let tx = c.transaction()?;
            tx.execute_batch(SINCE_2_0_0)?;
            tx.execute(
                "UPDATE notices SET kind = 'SourceUpdate' WHERE kind = 'SourceEditsParked'",
                [],
            )?;
            tx.pragma_update(None, "user_version", VERSION)?;
            tx.commit()?;
            Ok(())
        }
        other => Err(PolicyError::Corrupt(format!(
            "policy.db has schema version {other}, but this build reads only version {VERSION}; \
             clear PiDroid's storage (Android Settings → Apps → PiDroid → Storage & cache → Clear storage) and start again"
        ))),
    }
}

/// Checks an untrusted `policy.db` (an archive's): its version must be [`VERSION`] or
/// [`RELEASE_2_0_0`] (an export made by 2.0.0, migrated when the store first opens it) and its
/// `sqlite_schema` rows exactly those of a fresh database of that version, so it carries no extra
/// table, index, view or trigger that the trusted [`PolicyStore`](super::PolicyStore) would then
/// run.
pub(crate) fn check_schema(c: &Connection) -> Result<(), PolicyError> {
    let version: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    let fresh = Connection::open_in_memory()?;
    match version {
        VERSION => fresh.execute_batch(&format!("{SCHEMA}{SINCE_2_0_0}"))?,
        RELEASE_2_0_0 => fresh.execute_batch(SCHEMA)?,
        _ => {
            return Err(PolicyError::Corrupt(format!(
                "policy.db has schema version {version}, but this build restores only versions \
                 {RELEASE_2_0_0} and {VERSION}"
            )))
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A database as 2.0.0 left it, with a source update notice under 2.0.0's name.
    fn release_2_0_0() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        c.execute(
            "INSERT INTO notices (at_ms, kind, detail_json) VALUES (1, 'SourceEditsParked', '{}')",
            [],
        )
        .unwrap();
        c.pragma_update(None, "user_version", RELEASE_2_0_0)
            .unwrap();
        c
    }

    #[test]
    fn release_2_0_0_is_migrated() {
        let mut c = release_2_0_0();
        open_schema(&mut c).unwrap();
        let version: i64 = c
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, VERSION);
        let kind: String = c
            .query_row("SELECT kind FROM notices", [], |r| r.get(0))
            .unwrap();
        assert_eq!(kind, "SourceUpdate");
        let mut fresh = Connection::open_in_memory().unwrap();
        open_schema(&mut fresh).unwrap();
        assert_eq!(schema_rows(&c).unwrap(), schema_rows(&fresh).unwrap());
        check_schema(&c).unwrap();
    }

    #[test]
    fn release_2_0_0_archive_is_checked_against_its_own_schema() {
        let c = release_2_0_0();
        check_schema(&c).unwrap();
        c.execute_batch("CREATE TABLE extra (x)").unwrap();
        assert!(matches!(check_schema(&c), Err(PolicyError::Corrupt(_))));
    }

    #[test]
    fn other_versions_are_refused() {
        for v in [RELEASE_2_0_0 - 1, VERSION + 1] {
            let mut c = Connection::open_in_memory().unwrap();
            c.pragma_update(None, "user_version", v).unwrap();
            assert!(matches!(open_schema(&mut c), Err(PolicyError::Corrupt(_))));
            assert!(matches!(check_schema(&c), Err(PolicyError::Corrupt(_))));
        }
    }
}
