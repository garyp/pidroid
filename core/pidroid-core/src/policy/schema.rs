//! The one current `policy.db` schema, tagged by `PRAGMA user_version`.
//!
//! A database at [`VERSION`] is opened as it is; one at a version a release shipped
//! ([`RELEASE_2_0_0`], [`RELEASE_2_1_0`], [`RELEASE_2_3_0`]) is migrated to [`VERSION`] when the
//! store opens it; any other version is refused with an error that says to clear PiDroid's
//! storage (`AGENTS.md`, "Data compatibility"). A later change to the schema adds a batch after
//! [`SINCE_2_1_0`], which is frozen as 2.3.0 wrote it.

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
/// update notice is stored under its own name, `SourceUpdate`. 15: the pending source and skill
/// proposals (`source_proposals`, `skill_proposals`) and the composer drafts (`composer_drafts`, `crate::ui::drafts`), so
/// they outlive the process. 16: `approvals.input_digest`, the input a call's card was asked for
/// (`crate::broker`). 17: the permissions an extension names (`crate::broker::named`); the
/// schema is 16's, its stored permissions rewritten ([`name_permissions`]).
pub(crate) const VERSION: i64 = 17;

/// The version PiDroid 2.2.0 and 2.3.0 write: [`SCHEMA`], [`SINCE_2_0_0`] and [`SINCE_2_1_0`].
pub const RELEASE_2_3_0: i64 = 16;

/// The version PiDroid 2.1.0 writes: [`SCHEMA`] and [`SINCE_2_0_0`].
pub const RELEASE_2_1_0: i64 = 13;

/// The version PiDroid 2.0.0 writes: [`SCHEMA`] alone, with source update notices stored as
/// `SourceEditsParked`.
pub const RELEASE_2_0_0: i64 = 10;

/// The schema of [`RELEASE_2_0_0`], exactly as 2.0.0 wrote it: never edit it, not even the
/// whitespace inside a statement; a change goes in [`SINCE_2_0_0`] and the migration. Secrets are
/// not here: they live in `keys/secrets.sealed`. A fresh database runs it and then
/// the later additions, as the migration does, so both store the same schema text (the restore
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

/// What [`RELEASE_2_1_0`] adds to [`RELEASE_2_0_0`]'s schema: never edit it, as [`SCHEMA`].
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

/// What [`RELEASE_2_3_0`] adds to [`RELEASE_2_1_0`]'s schema: never edit it, as [`SCHEMA`].
const SINCE_2_1_0: &str = r#"
    -- The pending source change, at most one (crate::jsbuild::proposal): `evaluating` while its
    -- candidate is built and tested, `waiting` while its card waits for the user, `approved`
    -- while the install waits. Its files are not stored: they are read again from Rust's own
    -- copy of the repository at `commit_id` and checked against `digest` (hex). `card_json`
    -- and `card_id` are NULL until the card shows.
    CREATE TABLE source_proposals (
        slot INTEGER PRIMARY KEY CHECK (slot = 1),
        state TEXT NOT NULL,
        description TEXT NOT NULL,
        commit_id TEXT NOT NULL,
        digest TEXT NOT NULL,
        based_on INTEGER,
        base_commit TEXT NOT NULL,
        messages_json TEXT NOT NULL,
        outside_src INTEGER NOT NULL,
        card_id TEXT,
        card_json TEXT
    );

    -- Skills the agent proposed and the user has not answered (crate::skills), one per name,
    -- with the card as shown and the files Add would write. `digest` (hex) is theirs.
    CREATE TABLE skill_proposals (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL UNIQUE,
        view_json TEXT NOT NULL,
        digest TEXT NOT NULL,
        replaces INTEGER NOT NULL,
        created_ms INTEGER NOT NULL
    );
    CREATE TABLE skill_proposal_files (
        proposal TEXT NOT NULL,
        path TEXT NOT NULL,
        bytes BLOB NOT NULL,
        PRIMARY KEY (proposal, path)
    );

    -- What each conversation's composer holds and has not sent (crate::ui::drafts). `attachments_json`
    -- is a JSON array of {name, vfsPath, mime}.
    CREATE TABLE composer_drafts (
        conversation TEXT PRIMARY KEY,
        text TEXT NOT NULL,
        attachments_json TEXT NOT NULL,
        skill TEXT,
        template TEXT,
        template_hint TEXT
    );

    -- The SHA-256 of the input of the call that filed the approval (crate::broker), so a restart
    -- keeps it bound. NULL: the call reported none.
    ALTER TABLE approvals ADD COLUMN input_digest BLOB;
"#;

/// The statements that make the schema of `version`, one a release or this build writes.
fn statements(version: i64) -> Option<&'static [&'static str]> {
    match version {
        RELEASE_2_0_0 => Some(&[SCHEMA]),
        RELEASE_2_1_0 => Some(&[SCHEMA, SINCE_2_0_0]),
        RELEASE_2_3_0 | VERSION => Some(&[SCHEMA, SINCE_2_0_0, SINCE_2_1_0]),
        _ => None,
    }
}

/// Creates the schema in a fresh database (version 0) and migrates one at a release's version,
/// each in one transaction, and accepts one at [`VERSION`]. Any other version, older or newer, is
/// refused as corrupt and left untouched.
pub(crate) fn open_schema(c: &mut Connection) -> Result<(), PolicyError> {
    let current: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if current == VERSION {
        return Ok(());
    }
    let have = match current {
        0 => 0,
        v => statements(v)
            .ok_or_else(|| {
                PolicyError::Corrupt(format!(
                    "policy.db has schema version {v}, but this build reads only version {VERSION}; \
                     clear PiDroid's storage (Android Settings → Apps → PiDroid → Storage & cache → Clear storage) and start again"
                ))
            })?
            .len(),
    };
    let tx = c.transaction()?;
    for batch in &[SCHEMA, SINCE_2_0_0, SINCE_2_1_0][have..] {
        tx.execute_batch(batch)?;
    }
    if current == RELEASE_2_0_0 {
        tx.execute(
            "UPDATE notices SET kind = 'SourceUpdate' WHERE kind = 'SourceEditsParked'",
            [],
        )?;
    }
    if current != 0 {
        name_permissions(&tx)?;
    }
    tx.pragma_update(None, "user_version", VERSION)?;
    tx.commit()?;
    Ok(())
}

/// The arguments a release's requests carried that no request has: a stored request or pin
/// holding one does not read.
const RETIRED_ARGS: [&str; 4] = ["pages", "opens_pages", "covers", "push"];

/// Whether the arguments `args` (a request's stored text) of a request on `path` are of a
/// permission that is a named one here: a marked git push that deletes or overwrites, page
/// read or page opening. `false` for text that does not read.
fn is_renamed(path: &str, args: &str) -> bool {
    let Ok(serde_json::Value::Object(args)) = serde_json::from_str(args) else {
        return false;
    };
    args.contains_key("always_ask")
        && (path.ends_with("/force-push") || RETIRED_ARGS.iter().any(|k| args.contains_key(*k)))
}

/// The releases' stored permissions for a git push, page reads and page opening as named ones
/// of the built-ins that ask for them, with a title for Settings; path, mode, scope,
/// conversation and expiry stay. What was not used or answered yet is dropped, so the call
/// asks again: an unused Once grant is deleted, and a waiting approval is cancelled but left
/// undelivered, which wakes its parked call (it sleeps until signalled).
fn name_permissions(c: &Connection) -> Result<(), PolicyError> {
    for (matched, kind, title) in [
        (
            "match_kind = 'marked' AND path LIKE '/net/%/force-push'",
            "named:git:force-push",
            "Delete or overwrite branches and tags",
        ),
        (
            "match_kind = 'pages'",
            "named:tinfoil:fetch-pages",
            "Read web pages",
        ),
        (
            "match_kind = 'opens'",
            "named:tinfoil:open-pages",
            "Open web pages",
        ),
    ] {
        c.execute(
            &format!("UPDATE grants SET match_kind = ?1, label = ?2 WHERE {matched}"),
            [kind, title],
        )?;
    }

    let mut stmt = c.prepare(
        "SELECT id, path, args_pin FROM grants \
         WHERE scope = 'once' AND consumed = 0 AND args_pin IS NOT NULL",
    )?;
    let leases = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (id, path, pin) in leases {
        if is_renamed(&path, &pin) {
            c.execute("DELETE FROM grants WHERE id = ?1", [id])?;
        }
    }

    let mut stmt = c.prepare("SELECT id, request_json FROM approvals WHERE answer IS NULL")?;
    let waiting = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (id, request) in waiting {
        let request: serde_json::Value = serde_json::from_str(&request).unwrap_or_default();
        let field = |k: &str| request.get(k).and_then(serde_json::Value::as_str);
        if field("path")
            .zip(field("args"))
            .is_some_and(|(path, args)| is_renamed(path, args))
        {
            c.execute(
                "UPDATE approvals SET answer = 'cancelled', answered_ms = created_ms, \
                 delivered = 0 WHERE id = ?1",
                [id],
            )?;
        }
    }
    Ok(())
}

/// Checks an untrusted `policy.db` (an archive's): its version must be [`VERSION`] or a release's
/// (an export made by that release, migrated when the store first opens it) and its
/// `sqlite_schema` rows exactly those of a fresh database of that version, so it carries no extra
/// table, index, view or trigger that the trusted [`PolicyStore`](super::PolicyStore) would then
/// run.
pub(crate) fn check_schema(c: &Connection) -> Result<(), PolicyError> {
    let version: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    let Some(batches) = statements(version) else {
        return Err(PolicyError::Corrupt(format!(
            "policy.db has schema version {version}, but this build restores only versions \
             {RELEASE_2_0_0}, {RELEASE_2_1_0}, {RELEASE_2_3_0} and {VERSION}"
        )));
    };
    let fresh = Connection::open_in_memory()?;
    for batch in batches {
        fresh.execute_batch(batch)?;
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
    fn release_2_1_0_is_migrated_and_keeps_its_rows() {
        let mut c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        c.execute_batch(SINCE_2_0_0).unwrap();
        c.execute(
            "INSERT INTO ext_proposals VALUES ('i', 'n', '1', 'd', '{}', 's', 1)",
            [],
        )
        .unwrap();
        c.execute(
            "INSERT INTO approvals (id, task_id, tool, request_json, attempt, created_ms) \
             VALUES ('a', '1', 'write', '{}', 0, 1)",
            [],
        )
        .unwrap();
        c.pragma_update(None, "user_version", RELEASE_2_1_0)
            .unwrap();
        check_schema(&c).unwrap();
        open_schema(&mut c).unwrap();
        let kept: String = c
            .query_row("SELECT name FROM ext_proposals", [], |r| r.get(0))
            .unwrap();
        assert_eq!(kept, "n");
        let bound: Option<Vec<u8>> = c
            .query_row("SELECT input_digest FROM approvals", [], |r| r.get(0))
            .unwrap();
        assert_eq!(bound, None);
        let mut fresh = Connection::open_in_memory().unwrap();
        open_schema(&mut fresh).unwrap();
        assert_eq!(schema_rows(&c).unwrap(), schema_rows(&fresh).unwrap());
        check_schema(&c).unwrap();
    }

    /// Permissions 2.3.0 stored for a git push that deletes or overwrites, for page reads and
    /// for page opening become named ones; what was not yet used or answered is dropped, its
    /// call woken to ask again.
    #[test]
    fn release_2_3_0_permissions_become_named() {
        let mut c = Connection::open_in_memory().unwrap();
        for batch in [SCHEMA, SINCE_2_0_0, SINCE_2_1_0] {
            c.execute_batch(batch).unwrap();
        }
        let grant = |path: &str, kind: &str, scope: &str, pin: Option<&str>, consumed: bool| {
            c.execute(
                "INSERT INTO grants(verb, path, match_kind, args_pin, mode, scope, conversation, \
                 created_ms, expires_ms, consumed) \
                 VALUES ('call', ?1, ?2, ?3, 'allow', ?4, \
                 CASE ?4 WHEN '1h' THEN '7' END, 1, CASE ?4 WHEN '1h' THEN 9 END, ?5)",
                rusqlite::params![path, kind, pin, scope, consumed],
            )
            .unwrap();
        };
        let repo = "/net/https/com.github/o/r.git/force-push";
        let push =
            r#"{"always_ask":true,"method":"POST","url":"https://github.com/o/r.git/force-push"}"#;
        let pages = r#"{"always_ask":true,"method":"POST","pages":["https://a.test/"],"url":"https://s.test/mcp"}"#;
        let opens =
            r#"{"always_ask":true,"method":"POST","opens_pages":true,"url":"https://m.test/c"}"#;
        let marked = r#"{"always_ask":true,"method":"POST","url":"https://s.test/other"}"#;
        grant(repo, "marked", "always", None, false);
        grant("/net/https/test.s/mcp", "pages", "1h", None, false);
        grant("/net/https/test.m/c", "opens", "always", None, false);
        grant("/net/https/test.s/other", "marked", "always", None, false);
        grant(repo, "exact", "once", Some(push), false);
        grant("/net/https/test.s/mcp", "exact", "once", Some(pages), false);
        grant("/net/https/test.m/c", "exact", "once", Some(opens), false);
        grant(repo, "exact", "once", Some(push), true);
        grant(
            "/net/https/test.s/other",
            "exact",
            "once",
            Some(marked),
            false,
        );
        let approval = |id: &str, path: &str, args: &str, answer: Option<&str>| {
            let request =
                serde_json::json!({"verb": "call", "path": path, "args": args}).to_string();
            c.execute(
                "INSERT INTO approvals(id, task_id, tool, request_json, attempt, created_ms, \
                 answer, delivered) VALUES (?1, ?1, 't', ?2, 0, 5, ?3, ?4)",
                rusqlite::params![id, request, answer, answer.is_some()],
            )
            .unwrap();
        };
        approval("push", repo, push, None);
        approval("pages", "/net/https/test.s/mcp", pages, None);
        approval("opens", "/net/https/test.m/c", opens, None);
        approval("marked", "/net/https/test.s/other", marked, None);
        approval("answered", repo, push, Some("allow"));
        c.execute(
            "INSERT INTO approvals(id, task_id, tool, request_json, attempt, created_ms) \
             VALUES ('unreadable', 'u', 't', 'not json', 0, 5)",
            [],
        )
        .unwrap();
        c.pragma_update(None, "user_version", RELEASE_2_3_0)
            .unwrap();
        check_schema(&c).unwrap();
        open_schema(&mut c).unwrap();

        let rows = |sql: &str| -> Vec<String> {
            let mut stmt = c.prepare(sql).unwrap();
            let rows = stmt.query_map([], |r| r.get(0)).unwrap();
            rows.collect::<rusqlite::Result<_>>().unwrap()
        };
        assert_eq!(
            rows(
                "SELECT path || ' ' || match_kind || ' ' || scope || ' ' || consumed || ' ' || \
                 ifnull(conversation, '-') || ' ' || ifnull(expires_ms, '-') || ' ' || \
                 ifnull(label, '-') FROM grants ORDER BY id"
            ),
            [
                format!("{repo} named:git:force-push always 0 - - Delete or overwrite branches and tags"),
                "/net/https/test.s/mcp named:tinfoil:fetch-pages 1h 0 7 9 Read web pages".into(),
                "/net/https/test.m/c named:tinfoil:open-pages always 0 - - Open web pages".into(),
                "/net/https/test.s/other marked always 0 - - -".into(),
                format!("{repo} exact once 1 - - -"),
                "/net/https/test.s/other exact once 0 - - -".into(),
            ]
        );
        assert_eq!(
            rows(
                "SELECT id || ' ' || ifnull(answer, '-') || ' ' || delivered FROM approvals \
                 ORDER BY rowid"
            ),
            [
                "push cancelled 0",
                "pages cancelled 0",
                "opens cancelled 0",
                "marked - 0",
                "answered allow 1",
                "unreadable - 0",
            ]
        );
        let version: i64 = c
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, VERSION);
        check_schema(&c).unwrap();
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
