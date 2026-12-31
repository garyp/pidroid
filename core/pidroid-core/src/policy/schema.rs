//! The one current `policy.db` schema, tagged by `PRAGMA user_version`.
//!
//! A database at [`VERSION`] is opened as it is; one at a version a release shipped
//! ([`RELEASE_2_0_0`], [`RELEASE_2_1_0`], [`RELEASE_2_3_0`], [`RELEASE_2_4_0`]) is migrated to [`VERSION`] when the
//! store opens it; any other version is refused with an error that says to clear PiDroid's
//! storage (`AGENTS.md`, "Data compatibility"). A later change to the schema adds a batch after
//! [`SINCE_2_1_0`], which is frozen as 2.3.0 wrote it.

use rusqlite::Connection;

use super::PolicyError;
use crate::broker::ext_card::{is_ext, is_key};
use crate::broker::path;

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
/// (`crate::broker`). 17: the permissions an extension names; the schema is 16's, its stored
/// permissions rewritten ([`name_permissions`]). 18: an extension's permissions on paths of its
/// own (`crate::broker::ext_card`); the schema is 16's, 17's names rewritten ([`own_paths`]). 21: the `reviews` table
/// (`crate::review`) holds what `ext_proposals` and `source_proposals` held, and the `asks` table (`crate::asks`) says
/// what waits for the user. 22: `extensions.bundled`, whether a version runs from a build with its packages
/// ([`SINCE_2_5_0`]). 23: `approvals.note`, the lines PiDroid wrote on a card ([`SINCE_2_5_0`]).
pub(crate) const VERSION: i64 = 23;

/// The version PiDroid 2.5.0 writes: [`RELEASE_2_3_0`]'s schema.
pub const RELEASE_2_5_0: i64 = 18;

/// The version PiDroid 2.4.0 writes: [`RELEASE_2_3_0`]'s schema, with an extension's permission
/// stored as `named:<extension>:<key>` in `grants.match_kind`.
pub const RELEASE_2_4_0: i64 = 17;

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
    -- family root (B5). `args_pin`: the only request arguments the grant covers, on a Once lease
    -- its card's, and on a lasting grant of the package look-up the look-up's `heldBy`. `conversation`: the thread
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

/// What this build adds to [`RELEASE_2_5_0`]'s schema. A waiting extension proposal becomes a review without a card,
/// with the conversation and call it came from: the card is built anew from its staged files, and is asked about then.
/// What waited, and what was answered and not delivered, moves to `asks`, each kind in its order.
const SINCE_2_5_0: &str = r#"
    -- What the user is asked to review (crate::review), one row each; a review that ends is deleted. Whether it
    -- waits or is being applied is its row in `asks`; it has none while `preparing`, nor while its card has still
    -- to be built from its staged files (`card_json` is NULL then). `base` is what the card compares with.
    CREATE TABLE reviews (
        id TEXT PRIMARY KEY,
        kind TEXT NOT NULL,
        item TEXT NOT NULL,
        preparing INTEGER NOT NULL DEFAULT 0,
        version TEXT NOT NULL,
        digest TEXT NOT NULL,
        card_json TEXT,
        base TEXT NOT NULL DEFAULT '',
        stamp TEXT NOT NULL DEFAULT '',
        reason TEXT,
        retry INTEGER NOT NULL DEFAULT 0,
        blocked INTEGER NOT NULL DEFAULT 0,
        replaced INTEGER NOT NULL DEFAULT 0,
        -- How often the user has said yes, so a card that failed the same way twice still changes.
        attempts INTEGER NOT NULL DEFAULT 0,
        conversation TEXT,
        call_id TEXT,
        created_ms INTEGER NOT NULL
    );
    -- What a conversation has still to be told about a review it proposed. `id` is the delivery's request id.
    CREATE TABLE review_notes (
        id TEXT PRIMARY KEY,
        conversation TEXT NOT NULL,
        text TEXT NOT NULL,
        line TEXT NOT NULL
    );

    INSERT INTO reviews(id, kind, item, version, digest, stamp, conversation, call_id, created_ms)
        SELECT id, 'extension', name, version, digest, tests_stamp,
            CASE WHEN json_valid(card_json) THEN json_extract(card_json, '$.anchor.conversation_id') END,
            CASE WHEN json_valid(card_json) THEN json_extract(card_json, '$.anchor.call_id') END,
            created_ms
        FROM ext_proposals;
    DROP TABLE ext_proposals;

    -- An own-code proposal of an earlier release. `base` '2.5.0' marks it as one, which has no card and names no
    -- base: start-up withdraws it (crate::jsbuild::proposal_recovery).
    INSERT INTO reviews(id, kind, item, version, digest, base, created_ms)
        SELECT 'source-2.5.0', 'source', 'source', commit_id, digest, '2.5.0', 0 FROM source_proposals;
    DROP TABLE source_proposals;

    -- What waits for the user (crate::asks): one row for each approval, dialog and review, until its answer was
    -- carried out. `kind` is approval, dialog or review, and `id` the approval's, the review's, or `<task>:<n>` for
    -- a dialog. `state` is waiting or answered. `seq` is the order of asking: a conversation's dialogs show by it.
    -- `task_id` is the call or run that asks (NULL: a review). `surface_json` is a dialog's surface, and
    -- `answer_json` its answer until it was delivered, `{action, atMs, zone}` (`action` is `null`: dismissed; `zone` is
    -- the device's time zone at the answer). `created_ms` is NULL for a dialog stored by a release that kept no time.
    CREATE TABLE asks (
        seq INTEGER PRIMARY KEY,
        id TEXT NOT NULL,
        kind TEXT NOT NULL,
        state TEXT NOT NULL,
        task_id TEXT,
        conversation TEXT,
        created_ms INTEGER,
        surface_json TEXT,
        answer_json TEXT,
        UNIQUE (kind, id)
    );
    CREATE INDEX asks_task ON asks(task_id);

    INSERT INTO asks(id, kind, state, task_id, conversation, created_ms)
        SELECT id, 'approval', CASE WHEN answer IS NULL THEN 'waiting' ELSE 'answered' END, task_id, conversation,
            created_ms
        FROM approvals WHERE answer IS NULL OR delivered = 0 ORDER BY created_ms, rowid;
    INSERT INTO asks(id, kind, state, task_id, conversation, created_ms, surface_json)
        SELECT task_id || ':' || input_n, 'dialog', 'waiting', task_id, conversation,
            CASE WHEN json_valid(input_json) THEN json_extract(input_json, '$.atMs') END, input_json
        FROM ext_runs WHERE input_n IS NOT NULL ORDER BY input_seq;
    DROP INDEX approvals_pending;
    ALTER TABLE approvals DROP COLUMN delivered;
    ALTER TABLE ext_runs DROP COLUMN input_n;
    ALTER TABLE ext_runs DROP COLUMN input_json;
    ALTER TABLE ext_runs DROP COLUMN input_seq;
    -- Whether the version was installed with packages of its own, and runs from its build (crate::ext::bundle).
    ALTER TABLE extensions ADD COLUMN bundled INTEGER NOT NULL DEFAULT 0;
    -- The lines PiDroid wrote on the card under its request (a JSON array of strings); NULL: none.
    ALTER TABLE approvals ADD COLUMN note TEXT;
"#;

/// The statements that make the schema of `version`, one a release or this build writes.
fn statements(version: i64) -> Option<&'static [&'static str]> {
    match version {
        RELEASE_2_0_0 => Some(&[SCHEMA]),
        RELEASE_2_1_0 => Some(&[SCHEMA, SINCE_2_0_0]),
        RELEASE_2_3_0 | RELEASE_2_4_0 | RELEASE_2_5_0 => Some(&[SCHEMA, SINCE_2_0_0, SINCE_2_1_0]),
        VERSION => Some(&[SCHEMA, SINCE_2_0_0, SINCE_2_1_0, SINCE_2_5_0]),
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
    let ours = statements(VERSION).expect("this build's own version");
    // The rewrites below read and write 2.5.0's form of the tables, so they run before what this build adds.
    let shipped = statements(RELEASE_2_5_0)
        .expect("a release's version")
        .len();
    let tx = c.transaction()?;
    for batch in &ours[have..shipped] {
        tx.execute_batch(batch)?;
    }
    if current == RELEASE_2_0_0 {
        tx.execute(
            "UPDATE notices SET kind = 'SourceUpdate' WHERE kind = 'SourceEditsParked'",
            [],
        )?;
    }
    if (1..=RELEASE_2_3_0).contains(&current) {
        name_permissions(&tx)?;
    }
    if (1..=RELEASE_2_4_0).contains(&current) {
        own_paths(&tx)?;
    }
    for batch in &ours[shipped..] {
        tx.execute_batch(batch)?;
    }
    tx.pragma_update(None, "user_version", VERSION)?;
    tx.commit()?;
    Ok(())
}

/// The arguments a release's requests carried that no request has: a stored request or pin
/// holding one does not read.
const RETIRED_ARGS: [&str; 4] = ["pages", "opens_pages", "covers", "push"];

/// Whether the arguments `args` (a request's stored text) of a request on `path` are of a
/// permission that 2.4.0 names: a marked git push that deletes or overwrites, page
/// read or page opening. `false` for text that does not read.
fn is_renamed(path: &str, args: &str) -> bool {
    let Ok(serde_json::Value::Object(args)) = serde_json::from_str(args) else {
        return false;
    };
    args.contains_key("always_ask")
        && (path.ends_with("/force-push") || RETIRED_ARGS.iter().any(|k| args.contains_key(*k)))
}

/// The stored permissions of releases up to 2.3.0 for a git push, page reads and page opening as 2.4.0's named
/// ones of the built-ins that ask for them, with a title for Settings; path, mode, scope,
/// conversation and expiry stay. What was not used or answered yet is dropped
/// ([`drop_unsettled`]).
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

    drop_unsettled(c, is_renamed)
}

/// Drops the answers that no call has used yet and the approvals that wait, among the requests
/// `stale` picks by their stored path and arguments: an unused Once grant is deleted, and a
/// waiting approval is cancelled but left undelivered, which wakes its parked call to ask again.
fn drop_unsettled(c: &Connection, stale: fn(&str, &str) -> bool) -> Result<(), PolicyError> {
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
        if stale(&path, &pin) {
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
            .is_some_and(|(path, args)| stale(path, args))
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

/// Whether a stored request on `path` with arguments `args` is one that asks on its own card in
/// 2.4.0's form: marked `always_ask`, or naming a permission (`named`).
fn asks_apart(path: &str, args: &str) -> bool {
    (path.starts_with("/net/") || path.starts_with("/ext/"))
        && matches!(serde_json::from_str(args),
            Ok(serde_json::Value::Object(args)) if args.contains_key("named") || args.contains_key("always_ask"))
}

/// Where a named grant of 2.4.0 goes: its verb, path and match here, and a new label (`None`
/// keeps the stored one).
struct OwnPath {
    verb: &'static str,
    path: path::ResourcePath,
    matching: path::Match,
    label: Option<String>,
}

/// 2.4.0's named permission `key` of extension `ext`, stored on `at`, as one on a path of the
/// extension's own (design `docs/superpowers/specs/2026-12-28-extension-permission-paths-design.md`,
/// section 7). It covers what its 2.4.0 card said, and nothing more; `None` for one with no
/// such path.
fn own_path(ext: &str, key: &str, at: &str) -> Option<OwnPath> {
    if !is_ext(ext) || !is_key(key) {
        return None;
    }
    let bare = at == format!("/ext/{ext}/{key}");
    let own = |verb, path, matching, label: Option<&str>| {
        Some(OwnPath {
            verb,
            path,
            matching,
            label: label.map(str::to_owned),
        })
    };
    match (ext, key) {
        // Its card said that a lasting answer is for any past conversation.
        ("past-conversations", "read") if bare => own(
            "read",
            path::ext(ext, &["conversations"]).ok()?,
            path::Match::Prefix,
            Some("Read all past conversations"),
        ),
        ("past-conversations", "search") if bare => own(
            "read",
            path::ext(ext, &["search"]).ok()?,
            path::Match::Exact,
            Some("Search past conversations"),
        ),
        ("git", "force-push") => {
            let (path, repository) = force_push(at)?;
            let label = clipped(&format!(
                "Delete or overwrite branches and tags in {repository}"
            ));
            own("call", path, path::Match::Exact, Some(&label))
        }
        ("past-conversations", "read" | "search") => None,
        _ if bare => own(
            "call",
            path::ext(ext, &[key]).ok()?,
            path::Match::Exact,
            None,
        ),
        _ => {
            let address = at.strip_prefix("/net/")?;
            let path = path::parse(&format!("/ext/{ext}/{key}/@net/{address}")).ok()?;
            own("call", path, path::Match::Exact, None)
        }
    }
}

/// The path of a git force push, and its repository's address, from where 2.4.0 stored it: the
/// `net` path of `<repository>/force-push`. The git extension builds the same path from the
/// repository's address; both pass the `forcePush` rows of `core/schema/tests/path-vectors.json`.
fn force_push(at: &str) -> Option<(path::ResourcePath, String)> {
    let stored = path::parse(at).ok()?;
    let origin = stored.display_origin()?;
    let (scheme, host) = origin.split_once("://")?;
    // `/net/<scheme>/<host>` and then the URL's own path.
    let (at, _) = at.match_indices('/').nth(3)?;
    let repository = stored.as_str()[at..].strip_suffix("/force-push")?;
    let mut segments = vec!["force-push", scheme, host];
    segments.extend(repository.split('/').skip(1));
    let path = path::ext("git", &segments).ok()?;
    Some((path, format!("{origin}{repository}")))
}

/// `label` as a grant can hold it: cut to its limit, with an ellipsis.
fn clipped(label: &str) -> String {
    let max = crate::broker::MAX_LABEL_CHARS;
    if label.chars().count() <= max {
        return label.to_owned();
    }
    label.chars().take(max - 1).chain(['…']).collect()
}

/// 2.4.0's named permissions (`match_kind` `named:<extension>:<key>`) as grants on the
/// extension's own paths ([`own_path`]), each with its mode, scope, conversation, times and
/// approval as they were. One that no path stands for is deleted, so the user is asked again; so are
/// the grants of requests marked `always_ask`, and what was not used or answered yet
/// ([`drop_unsettled`]).
fn own_paths(c: &Connection) -> Result<(), PolicyError> {
    let mut stmt = c.prepare(
        "SELECT id, verb, path, match_kind FROM grants WHERE substr(match_kind, 1, 6) = 'named:'",
    )?;
    let named = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (id, verb, at, kind) in named {
        let own = kind
            .strip_prefix("named:")
            .and_then(|k| k.split_once(':'))
            .filter(|_| verb == "call")
            .and_then(|(ext, key)| own_path(ext, key, &at));
        match own {
            Some(own) => c.execute(
                "UPDATE grants SET verb = ?2, path = ?3, match_kind = ?4, \
                 label = ifnull(?5, label) WHERE id = ?1",
                rusqlite::params![
                    id,
                    own.verb,
                    own.path.as_str(),
                    own.matching.as_str(),
                    own.label
                ],
            )?,
            None => c.execute("DELETE FROM grants WHERE id = ?1", [id])?,
        };
    }
    // A lasting allow of the requests an extension marked `always_ask`: none is marked here.
    c.execute("DELETE FROM grants WHERE match_kind = 'marked'", [])?;
    drop_unsettled(c, asks_apart)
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
             {RELEASE_2_0_0}, {RELEASE_2_1_0}, {RELEASE_2_3_0}, {RELEASE_2_4_0}, {RELEASE_2_5_0} and {VERSION}"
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
            .query_row("SELECT item FROM reviews", [], |r| r.get(0))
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
    /// for page opening become the built-ins' own; what was not yet used or answered is dropped,
    /// its call woken to ask again.
    #[test]
    fn release_2_3_0_permissions_become_own_paths() {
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
                "/ext/git/force-push/https/github.com/o/r.git exact always 0 - - Delete or \
                 overwrite branches and tags in https://github.com/o/r.git"
                    .to_owned(),
                "/ext/tinfoil/fetch-pages/@net/https/test.s/mcp exact 1h 0 7 9 Read web pages"
                    .into(),
                "/ext/tinfoil/open-pages/@net/https/test.m/c exact always 0 - - Open web pages"
                    .into(),
                format!("{repo} exact once 1 - - -"),
            ]
        );
        assert_eq!(
            rows(
                "SELECT a.id || ' ' || ifnull(answer, '-') || ' ' || ifnull(state, '-') FROM approvals a \
                 LEFT JOIN asks ON asks.kind = 'approval' AND asks.id = a.id AND asks.task_id = a.task_id \
                 ORDER BY a.rowid"
            ),
            [
                "push cancelled answered",
                "pages cancelled answered",
                "opens cancelled answered",
                "marked cancelled answered",
                "answered allow -",
                "unreadable - waiting",
            ]
        );
        let version: i64 = c
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, VERSION);
        check_schema(&c).unwrap();
    }

    /// A database as 2.4.0 left it, empty.
    fn release_2_4_0() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        for batch in [SCHEMA, SINCE_2_0_0, SINCE_2_1_0] {
            c.execute_batch(batch).unwrap();
        }
        c.pragma_update(None, "user_version", RELEASE_2_4_0)
            .unwrap();
        check_schema(&c).unwrap();
        c
    }

    fn all(c: &Connection, sql: &str) -> Vec<String> {
        let mut stmt = c.prepare(sql).unwrap();
        let rows = stmt.query_map([], |r| r.get(0)).unwrap();
        rows.collect::<rusqlite::Result<_>>().unwrap()
    }

    /// Each named grant moves to a path of its extension's own that covers exactly what it did;
    /// everything else about it stays.
    #[test]
    fn release_2_4_0_names_become_own_paths() {
        let mut c = release_2_4_0();
        let grant = |path: &str, kind: &str, mode: &str, scope: &str| {
            c.execute(
                "INSERT INTO grants(verb, path, match_kind, mode, scope, conversation, label, \
                 created_ms, expires_ms, approval) VALUES ('call', ?1, ?2, ?3, ?4, \
                 CASE ?4 WHEN 'always' THEN NULL ELSE '7' END, 'L', 5, \
                 CASE ?4 WHEN '1h' THEN 9 END, 'apr')",
                [path, kind, mode, scope],
            )
            .unwrap();
        };
        let read = "/ext/past-conversations/read";
        let push = "/net/http:8080/org.example.git/a%20b/c/force-push";
        for (path, kind, mode, scope) in [
            (read, "named:past-conversations:read", "allow", "always"),
            (read, "named:past-conversations:read", "allow", "1h"),
            (
                read,
                "named:past-conversations:read",
                "deny",
                "conversation",
            ),
            (
                "/ext/past-conversations/search",
                "named:past-conversations:search",
                "allow",
                "always",
            ),
            (push, "named:git:force-push", "deny", "always"),
            ("/ext/site/publish", "named:site:publish", "allow", "always"),
            (
                "/net/https:8443/org.example.site/deploy/",
                "named:site:replace-site",
                "allow",
                "always",
            ),
            // For requests asked about every time, which none is: deleted.
            ("/net/https/org.example.site/x", "marked", "allow", "always"),
            // Not named: as it is.
            ("/net/https/org.example.site/", "prefix", "allow", "always"),
        ] {
            grant(path, kind, mode, scope);
        }
        open_schema(&mut c).unwrap();
        let moved = all(
            &c,
            "SELECT verb || ' ' || path || ' ' || match_kind || ' ' || mode || ' ' || scope || ' ' || \
             ifnull(conversation, '-') || ' ' || created_ms || ' ' || ifnull(expires_ms, '-') || \
             ' ' || approval || ' ' || consumed || ' ' || label FROM grants ORDER BY id",
        );
        let all_read = "read /ext/past-conversations/conversations prefix";
        assert_eq!(
            moved,
            [
                format!("{all_read} allow always - 5 - apr 0 Read all past conversations"),
                format!("{all_read} allow 1h 7 5 9 apr 0 Read all past conversations"),
                format!("{all_read} deny conversation 7 5 - apr 0 Read all past conversations"),
                "read /ext/past-conversations/search exact allow always - 5 - apr 0 Search past \
                 conversations"
                    .into(),
                "call /ext/git/force-push/http/git.example.org%3A8080/a%2520b/c exact deny \
                 always - 5 - apr 0 Delete or overwrite branches and tags in \
                 http://git.example.org:8080/a%20b/c"
                    .into(),
                "call /ext/site/publish exact allow always - 5 - apr 0 L".into(),
                "call /ext/site/replace-site/@net/https:8443/org.example.site/deploy/ exact allow \
                 always - 5 - apr 0 L"
                    .into(),
                "call /net/https/org.example.site/ prefix allow always - 5 - apr 0 L".into(),
            ]
        );
        // A second open changes nothing.
        open_schema(&mut c).unwrap();
        assert_eq!(
            all(&c, "SELECT path FROM grants ORDER BY id").len(),
            moved.len()
        );
        check_schema(&c).unwrap();
    }

    /// A named grant that no path stands for exactly is deleted, never widened or guessed at.
    #[test]
    fn a_named_grant_with_no_own_path_is_deleted() {
        let mut c = release_2_4_0();
        for (verb, path, kind) in [
            // The built-ins' names anywhere else than where 2.4.0 kept them.
            (
                "call",
                "/net/https/test.a/",
                "named:past-conversations:read",
            ),
            (
                "call",
                "/net/https/test.a/",
                "named:past-conversations:search",
            ),
            ("call", "/ext/git/force-push", "named:git:force-push"),
            (
                "call",
                "/net/https/com.github/o/r.git",
                "named:git:force-push",
            ),
            (
                "call",
                "/net/https/com.github/o//r/force-push",
                "named:git:force-push",
            ),
            (
                "call",
                "/net/https/com.github/o/r//force-push",
                "named:git:force-push",
            ),
            ("call", "/net/https/com.github", "named:git:force-push"),
            // Another extension's path, another key's, another root, and what is no path.
            ("call", "/ext/other/publish", "named:site:publish"),
            ("call", "/ext/site/other", "named:site:publish"),
            ("call", "/ext/site/publish/below", "named:site:publish"),
            ("call", "/fs/files/a", "named:site:publish"),
            ("call", "/net/https/org.example", "named:site:publish"),
            ("call", "/net/https/ORG.example/", "named:site:publish"),
            ("read", "/ext/site/publish", "named:site:publish"),
            ("call", "/ext/site/publish", "named:site"),
            ("call", "/ext/site/publish", "named:"),
            ("call", "/ext/site/Publish", "named:site:Publish"),
            ("call", "/ext/../publish", "named:..:publish"),
        ] {
            c.execute(
                "INSERT INTO grants(verb, path, match_kind, mode, scope, created_ms) \
                 VALUES (?1, ?2, ?3, 'allow', 'always', 1)",
                [verb, path, kind],
            )
            .unwrap();
        }
        open_schema(&mut c).unwrap();
        assert_eq!(all(&c, "SELECT match_kind || path FROM grants"), [""; 0]);
    }

    /// An answer nothing has used and a card nobody has answered are for requests this build
    /// does not make: the answer goes, and the card's call is woken to ask again.
    #[test]
    fn release_2_4_0_unsettled_names_are_dropped() {
        let mut c = release_2_4_0();
        let named = r#"{"always_ask":true,"named":{"ext":"demo","key":"k","rows":[],"title":"T"}}"#;
        let plain = r#"{"always_ask":true,"method":"POST","url":"https://s.test/"}"#;
        let tool = r#"{"always_ask":true,"named":"x"}"#;
        for (path, pin, consumed) in [
            ("/ext/demo/k", named, false),
            ("/net/https/test.s/", named, false),
            ("/ext/demo/k", named, true),
            ("/net/https/test.s/", plain, false),
            // An MCP tool with arguments of those names.
            ("/mcp/s/t", tool, false),
        ] {
            c.execute(
                "INSERT INTO grants(verb, path, match_kind, args_pin, mode, scope, created_ms, \
                 consumed) VALUES ('call', ?1, 'exact', ?2, 'allow', 'once', 1, ?3)",
                rusqlite::params![path, pin, consumed],
            )
            .unwrap();
        }
        for (id, path, args, answer) in [
            ("bare", "/ext/demo/k", named, None),
            ("net", "/net/https/test.s/", named, None),
            ("answered", "/ext/demo/k", named, Some("allow")),
            ("marked", "/net/https/test.s/", plain, None),
            ("mcp", "/mcp/s/t", tool, None),
        ] {
            let request =
                serde_json::json!({"verb": "call", "path": path, "args": args}).to_string();
            c.execute(
                "INSERT INTO approvals(id, task_id, tool, request_json, attempt, created_ms, \
                 answer, delivered) VALUES (?1, ?1, 't', ?2, 0, 5, ?3, ?4)",
                rusqlite::params![id, request, answer, answer.is_some()],
            )
            .unwrap();
        }
        open_schema(&mut c).unwrap();
        assert_eq!(
            all(&c, "SELECT path || ' ' || consumed FROM grants ORDER BY id"),
            ["/ext/demo/k 1", "/mcp/s/t 0"]
        );
        assert_eq!(
            all(
                &c,
                "SELECT a.id || ' ' || ifnull(answer, '-') || ' ' || ifnull(state, '-') FROM approvals a \
                 LEFT JOIN asks ON asks.kind = 'approval' AND asks.id = a.id AND asks.task_id = a.task_id \
                 ORDER BY a.rowid"
            ),
            [
                "bare cancelled answered",
                "net cancelled answered",
                "answered allow -",
                "marked cancelled answered",
                "mcp - waiting"
            ]
        );
    }

    /// The git extension's path for a repository is the one its 2.4.0 grant moves to.
    #[test]
    fn force_push_vectors() {
        let vectors: serde_json::Value =
            serde_json::from_str(include_str!("../../../schema/tests/path-vectors.json")).unwrap();
        for row in vectors["forcePush"].as_array().unwrap() {
            let moved = force_push(row["from"].as_str().unwrap());
            let want = row["path"]
                .as_str()
                .map(|p| (p.to_owned(), row["repository"].as_str().unwrap().to_owned()));
            assert_eq!(
                moved.map(|(p, repository)| (p.to_string(), repository)),
                want,
                "{row}"
            );
        }
    }

    /// Settings' line for a repository with a long address is cut, not refused.
    #[test]
    fn a_long_repository_label_is_clipped() {
        let long = format!("/net/https/test.git/{}/force-push", "r".repeat(300));
        let label = own_path("git", "force-push", &long).unwrap().label.unwrap();
        assert_eq!(label.chars().count(), crate::broker::MAX_LABEL_CHARS);
        assert!(label.ends_with('…'), "{label}");
    }

    /// A database as 2.5.0 left it, with waiting proposals, a grant and an unanswered approval.
    fn release_2_5_0() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        for batch in [SCHEMA, SINCE_2_0_0, SINCE_2_1_0] {
            c.execute_batch(batch).unwrap();
        }
        c.execute_batch(
            r#"INSERT INTO ext_proposals VALUES ('i', 'greeter', '1.0.0', 'd',
                   '{"anchor":{"conversation_id":"7","call_id":"toolu_1"}}', 's', 5);
               INSERT INTO ext_proposals VALUES ('j', 'plain', '2', 'e', '{"anchor":null}', 't', 6);
               INSERT INTO ext_proposals VALUES ('k', 'damaged', '3', 'f', 'not json', 'u', 7);
               INSERT INTO grants(verb, path, match_kind, mode, scope, conversation, label, created_ms)
                   VALUES ('call', '/ext/greeter/send', 'prefix', 'allow', 'conversation', '7', 'L', 5);
               INSERT INTO approvals (id, task_id, tool, request_json, attempt, created_ms, conversation, answer, delivered)
                   VALUES ('late', '1', 'write', '{}', 0, 9, '7', NULL, 0), ('a', '1', 'write', '{}', 0, 1, NULL, NULL, 0),
                       ('allowed', '2', 'write', '{}', 0, 2, '7', 'allow', 0), ('denied', '2', 'write', '{}', 1, 3, '7', 'deny', 0),
                       ('done', '3', 'write', '{}', 0, 4, '7', 'allow', 1), ('gone', '3', 'write', '{}', 1, 5, '7', 'cancelled', 1);
               INSERT INTO ext_runs(task_id, ext, version, tool, conversation, thread, token_hash, notices, created_ms,
                       input_n, input_json, input_seq)
                   VALUES ('10', 'e', '1', 'run:e/x', '7', '7', 'h', 3, 5, 2, '{"catalogId":"c","atMs":80}', 4),
                       ('11', 'e', '1', 'ask_user', '7', '7', '', 0, 6, 1, '{"catalogId":"d"}', 3),
                       ('12', 'e', '1', 'run:e/y', '7', '7', 'h', 0, 7, NULL, NULL, NULL);"#,
        )
        .unwrap();
        c.pragma_update(None, "user_version", RELEASE_2_5_0)
            .unwrap();
        check_schema(&c).unwrap();
        c
    }

    /// An own-code proposal of 2.5.0, in any state, becomes one review that says only that it is one.
    #[test]
    fn release_2_5_0_own_code_proposal_becomes_a_marked_review() {
        for state in ["evaluating", "waiting", "approved"] {
            let mut c = release_2_5_0();
            c.execute(
                "INSERT INTO source_proposals(slot, state, description, commit_id, digest, base_commit, \
                 messages_json, outside_src) VALUES (1, ?1, 'd', 'abc', 'ff', 'b', '[]', 0)",
                [state],
            )
            .unwrap();
            open_schema(&mut c).unwrap();
            assert_eq!(
                all(
                    &c,
                    "SELECT concat_ws('|', id, kind, item, preparing, version, digest, base, \
                     ifnull(card_json, '-')) FROM reviews WHERE kind = 'source'"
                ),
                ["source-2.5.0|source|source|0|abc|ff|2.5.0|-"],
                "{state}"
            );
            assert!(all(&c, "SELECT id FROM asks WHERE kind = 'review'").is_empty());
            check_schema(&c).unwrap();
        }
    }

    #[test]
    fn release_2_5_0_data_gains_bundled_false() {
        let mut c = release_2_5_0();
        c.execute(
            "INSERT INTO extensions(name, version, digest, manifest_json, installed_ms, seq) \
             VALUES ('e', '1', 'd', '{}', 1, 1)",
            [],
        )
        .unwrap();
        open_schema(&mut c).unwrap();
        assert_eq!(
            all(&c, "SELECT CAST(bundled AS TEXT) FROM extensions"),
            ["0"]
        );
    }

    #[test]
    fn release_2_5_0_approvals_gain_no_note() {
        let mut c = release_2_5_0();
        open_schema(&mut c).unwrap();
        assert_eq!(
            all(
                &c,
                "SELECT DISTINCT CAST(note IS NULL AS TEXT) FROM approvals"
            ),
            ["1"]
        );
    }

    /// Every column of every row of `table`, as text.
    fn rows_of(c: &Connection, table: &str) -> Vec<String> {
        let mut stmt = c.prepare(&format!("SELECT * FROM {table}")).unwrap();
        let columns = stmt.column_count();
        let rows = stmt
            .query_map([], |r| {
                let mut out = vec![];
                for i in 0..columns {
                    out.push(format!("{:?}", r.get::<_, rusqlite::types::Value>(i)?));
                }
                Ok(out.join("|"))
            })
            .unwrap();
        rows.collect::<rusqlite::Result<_>>().unwrap()
    }

    #[test]
    fn release_2_5_0_proposals_become_reviews_without_a_card() {
        let mut c = release_2_5_0();
        let before = rows_of(&c, "grants");
        open_schema(&mut c).unwrap();
        assert_eq!(rows_of(&c, "grants"), before);
        assert_eq!(
            all(
                &c,
                "SELECT concat_ws('|', id, kind, item, preparing, version, digest, stamp, \
                 ifnull(conversation, '-'), ifnull(call_id, '-'), created_ms, ifnull(card_json, '-'), base, blocked, \
                 retry, replaced) FROM reviews ORDER BY created_ms"
            ),
            [
                "i|extension|greeter|0|1.0.0|d|s|7|toolu_1|5|-||0|0|0",
                "j|extension|plain|0|2|e|t|-|-|6|-||0|0|0",
                "k|extension|damaged|0|3|f|u|-|-|7|-||0|0|0",
            ]
        );
        let mut fresh = Connection::open_in_memory().unwrap();
        open_schema(&mut fresh).unwrap();
        assert_eq!(schema_rows(&c).unwrap(), schema_rows(&fresh).unwrap());
        check_schema(&c).unwrap();
    }

    /// What waits, and what was answered and not delivered, moves to `asks`, once and in its order; what is over does
    /// not. A proposal is asked about once its card is built, so it has no row yet.
    #[test]
    fn release_2_5_0_asks_move_with_their_state() {
        let mut c = release_2_5_0();
        let kept = "SELECT concat_ws('|', id, task_id, created_ms, ifnull(answer, '-')) FROM approvals ORDER BY rowid";
        let runs = "SELECT concat_ws('|', task_id, ext, version, tool, conversation, thread, token_hash, notices, \
                    created_ms) FROM ext_runs ORDER BY rowid";
        let before = (all(&c, kept), all(&c, runs));
        open_schema(&mut c).unwrap();
        assert_eq!((all(&c, kept), all(&c, runs)), before);
        assert_eq!(
            all(
                &c,
                "SELECT concat_ws('|', kind, id, state, task_id, ifnull(conversation, '-'), ifnull(created_ms, '-'), \
                 ifnull(surface_json, '-'), ifnull(answer_json, '-')) FROM asks ORDER BY seq"
            ),
            [
                "approval|a|waiting|1|-|1|-|-",
                "approval|allowed|answered|2|7|2|-|-",
                "approval|denied|answered|2|7|3|-|-",
                "approval|late|waiting|1|7|9|-|-",
                r#"dialog|11:1|waiting|11|7|-|{"catalogId":"d"}|-"#,
                r#"dialog|10:2|waiting|10|7|80|{"catalogId":"c","atMs":80}|-"#,
            ]
        );
    }

    /// 19, 20 and 22 are versions of builds between 2.5.0 and this one, which no release wrote.
    #[test]
    fn other_versions_are_refused() {
        for v in [RELEASE_2_0_0 - 1, 19, 20, 22, VERSION + 1] {
            let mut c = Connection::open_in_memory().unwrap();
            c.pragma_update(None, "user_version", v).unwrap();
            assert!(matches!(open_schema(&mut c), Err(PolicyError::Corrupt(_))));
            assert!(matches!(check_schema(&c), Err(PolicyError::Corrupt(_))));
        }
    }
}
