//! Puts a restore together from the backup and the device, part by part
//! (`docs/superpowers/specs/2026-12-23-selective-restore-design.md`): a ticked part is the
//! backup's, an unticked one stays the device's.

use std::collections::BTreeSet;
use std::io;
use std::path::Path;

use rusqlite::{Connection, OptionalExtension};

use super::ExportError;
use crate::broker::capability::Mode;
use crate::broker::path::{covers, Match, Root};
use crate::broker::Grant;
use crate::datadir::{CONFIG, INSTRUCTIONS, MCP_CONFIG, PROVIDERS_CONFIG, SKILLS_RECORD, SWAPPED};
use crate::gateway::{BudgetLimits, LIMITS_KEY};
use crate::mcp::McpStore;
use crate::models::{check_choice, AgentChoice, DEFAULT_AGENT_KEY};
use crate::policy::PolicyStore;
use crate::providers::custom::CustomStore;
use crate::skills::{clean, merge_records};

/// Most characters of a skill's folder name the confirmation shows.
const MAX_SHOWN_NAME: usize = 64;

/// A part of the data a restore can take from a backup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Part {
    Conversations,
    Files,
    Extensions,
    Skills,
    Settings,
    Permissions,
    Keys,
}

impl Part {
    /// Every part, in the order the restore screen lists them.
    pub const ALL: [Part; 7] = [
        Part::Conversations,
        Part::Files,
        Part::Extensions,
        Part::Skills,
        Part::Settings,
        Part::Permissions,
        Part::Keys,
    ];

    /// The part's id, as the restore screen names it.
    pub fn as_str(self) -> &'static str {
        match self {
            Part::Conversations => "conversations",
            Part::Files => "files",
            Part::Extensions => "extensions",
            Part::Skills => "skills",
            Part::Settings => "settings",
            Part::Permissions => "permissions",
            Part::Keys => "keys",
        }
    }

    pub fn parse(s: &str) -> Option<Part> {
        Part::ALL.into_iter().find(|p| p.as_str() == s)
    }
}

/// The parts a restore takes from the backup.
pub type Parts = BTreeSet<Part>;

/// The `settings` rows of the backup's that the user's settings are; every other row is this
/// device's state.
pub(super) const USER_SETTINGS: [&str; 2] = [DEFAULT_AGENT_KEY, LIMITS_KEY];

fn sql(e: rusqlite::Error) -> ExportError {
    match e.sqlite_error_code() {
        Some(rusqlite::ErrorCode::DiskFull) => ExportError::NoSpace,
        _ => ExportError::Io(format!("putting the restored policy together: {e}")),
    }
}

/// Why `part`, which stays the device's, could not be copied.
fn cannot_keep(part: Part, e: io::Error) -> ExportError {
    match e.kind() {
        io::ErrorKind::StorageFull => ExportError::NoSpace,
        _ => ExportError::Keep {
            part,
            what: e.to_string(),
        },
    }
}

/// Why the device's `policy.db` could not be copied (SQLite's words).
pub(super) fn cannot_read_records(what: String) -> ExportError {
    match what.contains("disk is full") {
        true => ExportError::NoSpace,
        false => ExportError::KeepRecords(what),
    }
}

/// The stored spending limits and default model, refusing ones this build cannot read.
pub(super) fn settings(
    policy: &PolicyStore,
) -> Result<(Option<BudgetLimits>, Option<AgentChoice>), ExportError> {
    let bad = |key: &str, e: String| ExportError::Corrupt(format!("{key}: {e}"));
    let stored = |key: &str| -> Result<Option<String>, ExportError> {
        policy
            .with_tx(|tx| {
                Ok(tx
                    .query_row(
                        "SELECT value_json FROM settings WHERE key = ?1",
                        [key],
                        |r| r.get(0),
                    )
                    .optional()?)
            })
            .map_err(|e| bad(key, e.to_string()))
    };
    let limits = stored(LIMITS_KEY)?
        .map(|v| {
            serde_json::from_str::<BudgetLimits>(&v).map_err(|e| bad(LIMITS_KEY, e.to_string()))
        })
        .transpose()?;
    let default = stored(DEFAULT_AGENT_KEY)?
        .map(|v| {
            let c: AgentChoice =
                serde_json::from_str(&v).map_err(|e| bad(DEFAULT_AGENT_KEY, e.to_string()))?;
            check_choice(&c.provider, &c.model_id, &c.thinking_level)
                .map_err(|e| bad(DEFAULT_AGENT_KEY, e))?;
            Ok::<_, ExportError>(c)
        })
        .transpose()?;
    Ok((limits, default))
}

/// The directories a restore of `parts` swaps in, as `datadir::SWAPPED` names them.
pub(super) fn swaps(parts: &Parts) -> Vec<(&'static str, &'static str)> {
    let has = |p: Part| parts.contains(&p);
    SWAPPED
        .into_iter()
        .filter(|(rel, _)| match *rel {
            "db" | "vfs/inbox" => has(Part::Conversations),
            "vfs/extensions" | "js/overlay" | "js/git" => has(Part::Extensions),
            "vfs/files" | "vfs/workspace" => has(Part::Files),
            "vfs/files/skills" => has(Part::Skills) && !has(Part::Files),
            // `policy` and `config` hold several parts: composed, then swapped whole.
            _ => true,
        })
        .collect()
}

/// Puts into `staging` the device's share of the directories that hold several parts and are
/// swapped whole: `vfs/files` (with the user's skills) and `config`.
pub(super) fn files_and_config(
    root: &Path,
    staging: &Path,
    parts: &Parts,
) -> Result<(), ExportError> {
    let has = |p: Part| parts.contains(&p);
    let keep = |part: Part| move |e: io::Error| cannot_keep(part, e);
    let skills = "vfs/files/skills";
    // Swapped alone, the skills need a folder: a file the backup has there is no skill.
    if has(Part::Skills) && !has(Part::Files) {
        let staged = staging.join(skills);
        if kind(&staged)
            .map_err(keep(Part::Skills))?
            .is_some_and(|t| !t.is_dir())
        {
            remove(&staged).map_err(keep(Part::Skills))?;
        }
    }
    if has(Part::Files) && !has(Part::Skills) {
        let staged = staging.join(skills);
        remove(&staged).map_err(keep(Part::Skills))?;
        match kind(&root.join(skills)).map_err(keep(Part::Skills))? {
            None => {}
            Some(t) if t.is_dir() => {
                copy_tree(&root.join(skills), &staged).map_err(keep(Part::Skills))?;
            }
            Some(_) => {
                return Err(ExportError::Keep {
                    part: Part::Skills,
                    what: format!("{skills} is not a folder"),
                })
            }
        }
    }
    if !has(Part::Settings) {
        for rel in [INSTRUCTIONS, MCP_CONFIG, PROVIDERS_CONFIG] {
            let bytes = device_file(&root.join(rel)).map_err(keep(Part::Settings))?;
            set(&staging.join(rel), bytes.as_deref()).map_err(keep(Part::Settings))?;
        }
    }
    let side = |part: Part| -> Result<Option<Vec<u8>>, ExportError> {
        let from = if has(part) { staging } else { root };
        device_file(&from.join(SKILLS_RECORD)).map_err(keep(part))
    };
    let (user, ext) = (side(Part::Skills)?, side(Part::Extensions)?);
    let merged = merge_records(user.as_deref(), ext.as_deref()).map_err(|e| ExportError::Keep {
        part: match has(Part::Skills) {
            true => Part::Extensions,
            false => Part::Skills,
        },
        what: e.to_string(),
    })?;
    let record = staging.join(SKILLS_RECORD);
    set(&record, merged.as_deref()).map_err(keep(Part::Skills))
}

/// What is at `path`, not following a link.
fn kind(path: &Path) -> io::Result<Option<std::fs::FileType>> {
    match path.symlink_metadata() {
        Ok(m) => Ok(Some(m.file_type())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn remove(path: &Path) -> io::Result<()> {
    match kind(path)? {
        None => Ok(()),
        Some(t) if t.is_dir() => std::fs::remove_dir_all(path),
        Some(_) => std::fs::remove_file(path),
    }
}

/// The contents of the device's file `path`, which must be a plain file if it is there.
fn device_file(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match kind(path)? {
        None => Ok(None),
        Some(t) if t.is_file() => std::fs::read(path).map(Some),
        Some(_) => Err(io::Error::other(format!(
            "{} is not a file",
            path.display()
        ))),
    }
}

/// Makes `path` hold `bytes`, or nothing.
fn set(path: &Path, bytes: Option<&[u8]>) -> io::Result<()> {
    remove(path)?;
    let Some(bytes) = bytes else { return Ok(()) };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, bytes)
}

/// Copies the directory `from` to `to`, keeping links as links.
fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let (from, to) = (entry.path(), to.join(entry.file_name()));
        let t = entry.file_type()?;
        if t.is_dir() {
            copy_tree(&from, &to)?;
        } else if t.is_symlink() {
            std::os::unix::fs::symlink(std::fs::read_link(&from)?, &to)?;
        } else {
            std::fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

/// What the unpacked backup holds of the parts that are not counted as it is unpacked.
pub(super) struct Held {
    pub skills: Vec<String>,
    pub overlay: bool,
    pub instructions: bool,
    pub providers: u32,
    pub mcp_servers: u32,
    pub default_model: Option<String>,
    /// The limits in force after a restore of the backup's settings.
    pub limits: BudgetLimits,
}

/// Reads [`Held`] from `staging`, whose files and settings have been checked.
pub(super) fn held(staging: &Path, policy: &PolicyStore) -> Result<Held, ExportError> {
    let io = |e: io::Error| ExportError::Io(e.to_string());
    let corrupt = |e: String| ExportError::Corrupt(e);
    // The names of the directories in `rel`, sorted.
    let folders = |rel: &str| -> Result<Vec<String>, ExportError> {
        let mut names = Vec::new();
        match std::fs::read_dir(staging.join(rel)) {
            Ok(entries) => {
                for entry in entries {
                    let entry = entry.map_err(io)?;
                    if entry.file_type().map_err(io)?.is_dir() {
                        names.push(entry.file_name().to_string_lossy().into_owned());
                    }
                }
            }
            // A file where a folder goes holds nothing.
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) => {}
            Err(e) => return Err(io(e)),
        }
        names.sort();
        Ok(names)
    };
    let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    let providers = CustomStore::open(&staging.join(CONFIG)).map_err(|e| corrupt(e.to_string()))?;
    let mcp = McpStore::open(&staging.join(CONFIG)).map_err(|e| corrupt(e.to_string()))?;
    let (limits, default) = settings(policy)?;
    Ok(Held {
        // Names a person reads on the confirmation: none may add a line or reorder one.
        skills: folders("vfs/files/skills")?
            .iter()
            .map(|name| clean(name, MAX_SHOWN_NAME))
            .collect(),
        overlay: !folders("js/overlay")?.is_empty(),
        instructions: staging.join(INSTRUCTIONS).is_file(),
        providers: count(providers.providers().len()),
        mcp_servers: count(mcp.servers().len()),
        default_model: default.map(|c| format!("{}/{}", c.provider, c.model_id)),
        limits: limits.unwrap_or_default(),
    })
}

/// Whether `g` is for one exact path of an extension's own, which may hold an id that means
/// something only in the database of conversations it was made with.
fn is_exact_own(g: &Grant) -> bool {
    g.path.root() == Root::Ext && g.matching == Match::Exact
}

/// Removes from `grants`, all of them "always", what a restore that takes only one of the
/// permissions and the conversations leaves out: each grant on an exact path of an extension's
/// own, and each prefix Allow that covers the path of a Deny left out that way. Without the
/// Deny, the Allow would let through what the user denied.
pub(super) fn drop_unmatched(grants: &mut Vec<Grant>) {
    let (exact, kept): (Vec<Grant>, Vec<Grant>) = grants.drain(..).partition(is_exact_own);
    grants.extend(kept.into_iter().filter(|g| {
        !(g.mode == Mode::Allow
            && g.matching == Match::Prefix
            && exact.iter().any(|d| {
                d.mode == Mode::Deny && d.verb == g.verb && covers(&g.path, g.matching, &d.path)
            }))
    }));
}

/// A grant `d` for one chat that is still in force: a restore never carries one over from the
/// side whose "always" grants it takes. A `once` grant answered a single call, so it says
/// nothing about later ones.
pub(super) const LIVE_FOR_ONE_CHAT: &str = "d.scope IN ('conversation', '1h') \
     AND (d.expires_ms IS NULL OR d.expires_ms > CAST(strftime('%s', 'now') AS INTEGER) * 1000)";

/// An "always" grant `d` on an exact path, which [`drop_unmatched_rows`] leaves out.
const EXACT_ALWAYS: &str = "d.scope = 'always' AND d.match_kind = 'exact'";

/// Removes from `main.grants` each Allow on an extension's own path that overlaps a Deny of
/// `<denies>.grants` matching `gone` (a condition on `d`), which the restore leaves out. Without
/// the Deny, the Allow would let through what the user denied, so the user is asked again.
pub(super) fn drop_allows_over(c: &Connection, denies: &str, gone: &str) -> rusqlite::Result<()> {
    // `covers`, as SQL: the same path, or a prefix above one that adds no address.
    let covers = |g: &str, p: &str| {
        format!(
            "({g}.path = {p}.path
              OR ({g}.match_kind = 'prefix'
                  AND substr({p}.path, 1, length({g}.path) + 1) = {g}.path || '/'
                  AND instr(substr({p}.path, length({g}.path) + 1), '/@net/') = 0))"
        )
    };
    c.execute_batch(&format!(
        "DELETE FROM main.grants AS a
         WHERE a.mode = 'allow' AND a.path LIKE '/ext/%'
           AND EXISTS (SELECT 1 FROM {denies}.grants AS d
                       WHERE d.mode = 'deny' AND d.verb = a.verb AND d.path LIKE '/ext/%'
                         AND {gone}
                         AND ({} OR {}));",
        covers("a", "d"),
        covers("d", "a"),
    ))
}

/// [`drop_unmatched`] for the rows of `main.grants` on the base of a restore, Allows of every
/// scope included.
fn drop_unmatched_rows(tx: &rusqlite::Transaction) -> Result<(), ExportError> {
    drop_allows_over(tx, "main", EXACT_ALWAYS).map_err(sql)?;
    // Extension paths hold no `%` or `_` that `LIKE` would need escaping: the pattern is fixed.
    tx.execute_batch(&format!(
        "DELETE FROM main.grants AS d WHERE {EXACT_ALWAYS} AND d.path LIKE '/ext/%';"
    ))
    .map_err(sql)
}

/// Writes `staged`, the filtered `policy.db` of the backup, as the restore of `parts` leaves
/// it, with the rows of the other parts from `device`, a copy of the live one (which this
/// consumes). Neither file may be open.
pub(super) fn policy_db(staged: &Path, device: &Path, parts: &Parts) -> Result<(), ExportError> {
    use Part::{Conversations, Extensions, Permissions, Settings, Skills};
    // The append-only audit log is never edited: the database that owns it is the base. Composer drafts, which belong
    // to a conversation of one database, come with the base too.
    let base_is_backup = parts.contains(&Conversations);
    let (base, other) = match base_is_backup {
        true => (staged, device),
        false => (device, staged),
    };
    let other = other
        .to_str()
        .ok_or_else(|| ExportError::Io("a data path is not UTF-8".into()))?;
    let mut c = Connection::open(base).map_err(sql)?;
    c.execute("ATTACH DATABASE ?1 AS other", [other])
        .map_err(sql)?;
    let tx = c.transaction().map_err(sql)?;
    let run = |statement: &str| tx.execute_batch(statement).map_err(sql);
    // Takes `table`'s rows matching `filter` from the other side.
    let take = |table: &str, columns: &str, filter: &str| {
        run(&format!(
            "DELETE FROM main.{table} WHERE {filter};
             INSERT INTO main.{table}({columns}) SELECT {columns} FROM other.{table} WHERE {filter};"
        ))
    };
    // Whether a part's rows are in the other database rather than the base.
    let elsewhere = |part: Part| parts.contains(&part) != base_is_backup;
    if elsewhere(Permissions) {
        // The base's "always" Denies go with its "always" grants, and the other side's may not
        // replace them, so the base's Allows over one on an extension's own path go too.
        drop_allows_over(&tx, "main", "d.scope = 'always'").map_err(sql)?;
        take(
            "grants",
            "verb, path, match_kind, args_pin, mode, scope, conversation, label, created_ms, \
             expires_ms, consumed, approval",
            "scope = 'always'",
        )?;
        // The other side's grants for one chat are not taken.
        drop_allows_over(&tx, "other", LIVE_FOR_ONE_CHAT).map_err(sql)?;
        // Those grants and the conversations are of two sides. An exact path of an extension's own may
        // hold the id of a conversation, which names another one there ([`is_exact_own`]).
        drop_unmatched_rows(&tx)?;
    }
    if elsewhere(Extensions) {
        take(
            "extensions",
            "name, version, digest, manifest_json, installed_ms, seq, active, load_error, \
             tests_stamp",
            "true",
        )?;
        take(
            "reviews",
            "id, kind, item, preparing, version, digest, card_json, base, stamp, reason, retry, \
             blocked, replaced, conversation, call_id, created_ms, attempts",
            "kind = 'extension'",
        )?;
        take(
            "asks",
            "id, kind, state, task_id, conversation, created_ms, surface_json, answer_json",
            "kind = 'review'",
        )?;
        if base_is_backup {
            // These conversations are the backup's: an id of the device's names another one there.
            run(
                "UPDATE main.reviews SET conversation = NULL, call_id = NULL;
                 UPDATE main.asks SET conversation = NULL WHERE kind = 'review';",
            )?;
        } else {
            take("review_notes", "id, conversation, text, line", "true")?;
        }
        take(
            "source_proposals",
            "slot, state, description, commit_id, digest, based_on, base_commit, messages_json, \
             outside_src, card_id, card_json",
            "true",
        )?;
    }
    if elsewhere(Skills) {
        take(
            "skill_proposals",
            "id, name, view_json, digest, replaces, created_ms",
            "true",
        )?;
        take("skill_proposal_files", "proposal, path, bytes", "true")?;
    }
    if elsewhere(Settings) {
        take("settings", "key, value_json", "key <> 'install_id'")?;
    }
    if base_is_backup {
        // The install and its usage are the device's, whatever is restored.
        take("settings", "key, value_json", "key = 'install_id'")?;
        take("budget_usage", "day, requests, bytes", "true")?;
    } else if parts.contains(&Extensions) {
        // A run of an extension that is replaced, and what it was asking, end.
        run(
            "DELETE FROM main.approvals WHERE task_id IN (SELECT task_id FROM main.ext_runs)
               AND id IN (SELECT id FROM main.asks WHERE kind = 'approval');
             DELETE FROM main.asks WHERE task_id IN (SELECT task_id FROM main.ext_runs);
             DELETE FROM main.ext_runs;",
        )?;
    }
    tx.commit().map_err(sql)?;
    c.execute_batch("DETACH DATABASE other").map_err(sql)?;
    c.close().map_err(|(_, e)| sql(e))?;
    if !base_is_backup {
        for suffix in ["-wal", "-shm"] {
            let mut name = staged.as_os_str().to_owned();
            name.push(suffix);
            let _ = std::fs::remove_file(name);
        }
        std::fs::rename(device, staged)
            .map_err(|e| ExportError::Io(format!("{}: {e}", staged.display())))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::broker::path::Verb;

    /// A `policy.db` with one row per table (and per kind of grant), each marked `who`.
    fn database(path: &Path, who: &str) {
        let store = PolicyStore::open(path).unwrap();
        store
            .with_tx(|tx| {
                tx.execute_batch(&format!(
                    "INSERT INTO audit(at_ms, kind, detail_json) VALUES (1, '{who}', '{{}}');
                     INSERT INTO notices(at_ms, kind, detail_json) VALUES (1, '{who}', '{{}}');
                     INSERT INTO reports(at_ms, kind, json) VALUES (1, '{who}', '{{}}');
                     INSERT INTO grants(verb, path, match_kind, mode, scope, created_ms)
                       VALUES ('read', '/fs/{who}', 'exact', 'allow', 'always', 1);
                     INSERT INTO grants(verb, path, match_kind, mode, scope, conversation, created_ms)
                       VALUES ('read', '/fs/{who}', 'exact', 'allow', 'conversation', '1', 1);
                     INSERT INTO approvals(id, task_id, tool, request_json, attempt, created_ms)
                       VALUES ('{who}-asked', '{who}-task', 't', '{{}}', 1, 1);
                     INSERT INTO approvals(id, task_id, tool, request_json, attempt, created_ms, answer)
                       VALUES ('{who}-done', '{who}-other', 't', '{{}}', 1, 1, 'allow');
                     INSERT INTO asks(id, kind, state, task_id, conversation)
                       VALUES ('{who}-asked', 'approval', 'waiting', '{who}-task', '1'),
                         ('{who}-task:1', 'dialog', 'waiting', '{who}-task', '1'),
                         ('{who}', 'review', 'waiting', NULL, '1');
                     INSERT INTO ext_runs(task_id, ext, version, tool, conversation, thread,
                         token_hash, created_ms)
                       VALUES ('{who}-task', 'e', '1', 't', '1', '1', 'h', 1);
                     INSERT INTO extensions(name, version, digest, manifest_json, installed_ms, seq)
                       VALUES ('{who}', '1', 'd', '{{}}', 1, 1);
                     INSERT INTO reviews(id, kind, item, version, digest, conversation, created_ms)
                       VALUES ('{who}', 'extension', '{who}', '1', 'd', '1', 1);
                     INSERT INTO source_proposals(slot, state, description, commit_id, digest,
                         base_commit, messages_json, outside_src)
                       VALUES (1, 'waiting', '{who}', 'c', 'd', 'b', '[]', 0);
                     INSERT INTO skill_proposals VALUES ('{who}', '{who}', '{{}}', 'd', 0, 1);
                     INSERT INTO skill_proposal_files VALUES ('{who}', 'SKILL.md', x'00');
                     INSERT INTO composer_drafts(conversation, text, attachments_json)
                       VALUES ('2', '{who}', '[]');
                     INSERT INTO settings(key, value_json) VALUES ('agent.default', '\"{who}\"');
                     INSERT INTO settings(key, value_json) VALUES ('install_id', '\"{who}\"');
                     INSERT INTO budget_usage(day, requests, bytes) VALUES ('{who}', 1, 1);"
                ))?;
                Ok(())
            })
            .unwrap();
    }

    /// Whose rows each query finds after composing `parts`: "a" (the archive's), "d" (the
    /// device's), both or neither.
    fn composed(parts: &[Part]) -> Vec<(&'static str, String)> {
        let tmp = tempfile::tempdir().unwrap();
        let (archive, device) = (tmp.path().join("a.db"), tmp.path().join("d.db"));
        database(&archive, "a");
        database(&device, "d");
        // As `stage` leaves the archive's: only its "always" grants and answered approvals, no
        // usage, install id, proposals or runs.
        PolicyStore::open(&archive)
            .unwrap()
            .with_tx(|tx| {
                tx.execute_batch(
                    "DELETE FROM grants WHERE scope <> 'always';
                     DELETE FROM approvals WHERE answer IS NULL; DELETE FROM asks;
                     DELETE FROM settings WHERE key = 'install_id';
                     DELETE FROM budget_usage; DELETE FROM reviews; DELETE FROM review_notes; DELETE FROM ext_runs;
                     DELETE FROM source_proposals; DELETE FROM skill_proposals;
                     DELETE FROM skill_proposal_files; DELETE FROM composer_drafts;",
                )?;
                Ok(())
            })
            .unwrap();
        policy_db(&archive, &device, &parts.iter().copied().collect()).unwrap();
        let c = Connection::open(&archive).unwrap();
        let rows = |sql: &str| {
            let mut s = c.prepare(sql).unwrap();
            let v: Vec<String> = s
                .query_map([], |r| r.get(0))
                .unwrap()
                .map(Result::unwrap)
                .collect();
            v.join(",")
        };
        [
            ("audit", "SELECT kind FROM audit"),
            ("notices", "SELECT kind FROM notices"),
            ("reports", "SELECT kind FROM reports"),
            (
                "always",
                "SELECT substr(path, 5) FROM grants WHERE scope = 'always' ORDER BY 1",
            ),
            (
                "scoped",
                "SELECT substr(path, 5) FROM grants WHERE scope <> 'always' ORDER BY 1",
            ),
            ("approvals", "SELECT id FROM approvals ORDER BY 1"),
            (
                "asks",
                "SELECT id || ifnull('@' || conversation, '') FROM asks ORDER BY 1",
            ),
            ("runs", "SELECT task_id FROM ext_runs"),
            ("extensions", "SELECT name FROM extensions"),
            ("proposals", "SELECT id FROM reviews"),
            ("source", "SELECT description FROM source_proposals"),
            ("skills", "SELECT name FROM skill_proposals"),
            ("skill files", "SELECT proposal FROM skill_proposal_files"),
            ("drafts", "SELECT text FROM composer_drafts"),
            (
                "default",
                "SELECT value_json FROM settings WHERE key = 'agent.default'",
            ),
            (
                "install",
                "SELECT value_json FROM settings WHERE key = 'install_id'",
            ),
            ("usage", "SELECT day FROM budget_usage"),
        ]
        .into_iter()
        .map(|(name, sql)| (name, rows(sql)))
        .collect()
    }

    fn row(v: &[&str; 17]) -> Vec<(&'static str, String)> {
        [
            "audit",
            "notices",
            "reports",
            "always",
            "scoped",
            "approvals",
            "asks",
            "runs",
            "extensions",
            "proposals",
            "source",
            "skills",
            "skill files",
            "drafts",
            "default",
            "install",
            "usage",
        ]
        .into_iter()
        .zip(v.iter().map(|s| s.to_string()))
        .collect()
    }

    #[test]
    fn each_table_follows_its_part() {
        use Part::*;
        assert_eq!(
            composed(&Part::ALL),
            row(&[
                "a", "a", "a", "a", "", "a-done", "", "", "a", "", "", "", "", "", "\"a\"",
                "\"d\"", "d"
            ]),
        );
        assert_eq!(
            composed(&[Permissions]),
            row(&[
                "d",
                "d",
                "d",
                "a",
                "d",
                "d-asked,d-done",
                "d-asked@1,d-task:1@1,d@1",
                "d-task",
                "d",
                "d",
                "d",
                "d",
                "d",
                "d",
                "\"d\"",
                "\"d\"",
                "d"
            ]),
        );
        assert_eq!(
            composed(&[Conversations]),
            row(&[
                "a", "a", "a", "d", "", "a-done", "d", "", "d", "d", "d", "d", "d", "", "\"d\"",
                "\"d\"", "d"
            ]),
        );
        assert_eq!(
            composed(&[Extensions]),
            row(&[
                "d", "d", "d", "d", "d", "d-done", "", "", "a", "", "", "d", "d", "d", "\"d\"",
                "\"d\"", "d"
            ]),
        );
        assert_eq!(
            composed(&[Settings]),
            row(&[
                "d",
                "d",
                "d",
                "d",
                "d",
                "d-asked,d-done",
                "d-asked@1,d-task:1@1,d@1",
                "d-task",
                "d",
                "d",
                "d",
                "d",
                "d",
                "d",
                "\"a\"",
                "\"d\"",
                "d"
            ]),
        );
    }

    /// The grants left after composing `parts` from an archive and a device that each hold, for
    /// extension paths and others, one grant of every kind, named for their side.
    fn composed_grants(parts: &[Part]) -> Vec<String> {
        let tmp = tempfile::tempdir().unwrap();
        let (archive, device) = (tmp.path().join("a.db"), tmp.path().join("d.db"));
        for (path, who) in [(&archive, "a"), (&device, "d")] {
            let store = PolicyStore::open(path).unwrap();
            store
                .with_tx(|tx| {
                    tx.execute_batch(&format!(
                        "INSERT INTO grants(verb, path, match_kind, mode, scope, created_ms) VALUES
                           ('read', '/ext/e/{who}/12', 'exact', 'allow', 'always', 1),
                           ('read', '/ext/e/{who}/13', 'exact', 'deny', 'always', 1),
                           ('read', '/ext/e/{who}', 'prefix', 'allow', 'always', 1),
                           ('read', '/ext/e/{who}2', 'prefix', 'allow', 'always', 1),
                           ('write', '/ext/e/{who}', 'prefix', 'allow', 'always', 1),
                           ('call', '/ext/e/{who}/13', 'prefix', 'allow', 'always', 1),
                           ('call', '/ext/e/{who}/13', 'exact', 'deny', 'always', 1),
                           ('read', '/fs/files/{who}', 'exact', 'allow', 'always', 1);"
                    ))?;
                    Ok(())
                })
                .unwrap();
        }
        // The device's alone: a backup is staged without grants of one conversation.
        PolicyStore::open(&device)
            .unwrap()
            .with_tx(|tx| {
                tx.execute_batch(
                    "INSERT INTO grants(verb, path, match_kind, mode, scope, conversation,
                         created_ms)
                       VALUES ('read', '/ext/e/d/14', 'exact', 'allow', 'conversation', '1', 1),
                         ('read', '/ext/e/a', 'prefix', 'allow', 'conversation', '1', 1);",
                )?;
                Ok(())
            })
            .unwrap();
        policy_db(&archive, &device, &parts.iter().copied().collect()).unwrap();
        let c = Connection::open(&archive).unwrap();
        let mut s = c
            .prepare("SELECT verb || ' ' || path || ' ' || scope FROM grants ORDER BY path, 1")
            .unwrap();
        let rows = s.query_map([], |r| r.get(0)).unwrap();
        rows.map(Result::unwrap).collect()
    }

    /// An extension's exact path may hold the id of a conversation, which means another one in
    /// another database: it goes when the permissions and the conversations are not of one side.
    /// So does a prefix Allow over a Deny that goes, or the restore would allow what was denied.
    #[test]
    fn exact_extension_grants_stay_with_their_conversations() {
        use Part::*;
        // The backup's permissions, over the device's conversations: the Allows over the
        // backup's denied paths go, the device's for one conversation among them.
        assert_eq!(
            composed_grants(&[Permissions]),
            [
                "write /ext/e/a always",
                "read /ext/e/a2 always",
                "read /ext/e/d/14 conversation",
                "read /fs/files/a always",
            ]
        );
        // The device's permissions, over the backup's conversations.
        assert_eq!(
            composed_grants(&[Conversations]),
            [
                "write /ext/e/d always",
                "read /ext/e/d2 always",
                "read /fs/files/d always",
            ]
        );
        // Both of one side.
        assert_eq!(
            composed_grants(&[Conversations, Permissions]),
            [
                "read /ext/e/a always",
                "write /ext/e/a always",
                "read /ext/e/a/12 always",
                "call /ext/e/a/13 always",
                "call /ext/e/a/13 always",
                "read /ext/e/a/13 always",
                "read /ext/e/a2 always",
                "read /fs/files/a always",
            ]
        );
        assert_eq!(composed_grants(&[Settings]).len(), 10);
    }

    /// The grants left after composing `parts` from an archive holding `archive` and a device
    /// holding `device`, each a list of `(path, match_kind, mode, scope, expires_ms)`.
    fn composed_from(
        parts: &[Part],
        archive: &[(&str, &str, &str, &str, Option<i64>)],
        device: &[(&str, &str, &str, &str, Option<i64>)],
    ) -> Vec<String> {
        let tmp = tempfile::tempdir().unwrap();
        let (a, d) = (tmp.path().join("a.db"), tmp.path().join("d.db"));
        for (path, grants) in [(&a, archive), (&d, device)] {
            let store = PolicyStore::open(path).unwrap();
            store
                .with_tx(|tx| {
                    for (at, matching, mode, scope, expires) in grants {
                        tx.execute(
                            "INSERT INTO grants(verb, path, match_kind, mode, scope,
                                 conversation, expires_ms, created_ms)
                             VALUES ('read', ?1, ?2, ?3, ?4,
                                 CASE WHEN ?4 IN ('conversation', '1h') THEN '1' END, ?5, 1)",
                            rusqlite::params![at, matching, mode, scope, expires],
                        )?;
                    }
                    Ok(())
                })
                .unwrap();
        }
        policy_db(&a, &d, &parts.iter().copied().collect()).unwrap();
        let c = Connection::open(&a).unwrap();
        let mut s = c
            .prepare("SELECT mode || ' ' || path || ' ' || scope FROM grants ORDER BY path, 1")
            .unwrap();
        let rows = s.query_map([], |r| r.get(0)).unwrap();
        rows.map(Result::unwrap).collect()
    }

    /// Permissions alone replace the device's "always" grants. Where that removes a Deny on an
    /// extension's own path, the device's own Allows over it go too.
    #[test]
    fn a_removed_device_deny_takes_the_allows_over_it() {
        let later = Some(i64::MAX);
        let device = [
            ("/ext/e/d/13", "exact", "deny", "always", None),
            ("/ext/e/d", "prefix", "allow", "conversation", None),
            ("/ext/e", "prefix", "allow", "1h", later),
            ("/ext/e/d/13", "exact", "allow", "conversation", None),
            ("/ext/e/d/14", "exact", "allow", "conversation", None),
            ("/ext/e/d2", "prefix", "allow", "conversation", None),
            ("/fs/files/d/13", "exact", "deny", "always", None),
            ("/fs/files/d", "prefix", "allow", "conversation", None),
        ];
        assert_eq!(
            composed_from(&[Part::Permissions], &[], &device),
            [
                "allow /ext/e/d/14 conversation",
                "allow /ext/e/d2 conversation",
                "allow /fs/files/d conversation",
            ]
        );
    }

    /// So does a removed Deny of everything below a path.
    #[test]
    fn a_removed_device_prefix_deny_takes_the_allows_over_it() {
        let device = [
            ("/ext/e/d", "prefix", "deny", "always", None),
            ("/ext/e/d", "prefix", "allow", "conversation", None),
            ("/ext/e/d/13", "exact", "allow", "conversation", None),
        ];
        assert_eq!(
            composed_from(&[Part::Permissions], &[], &device),
            Vec::<String>::new()
        );
    }

    /// Conversations alone keep the device's "always" grants and none of its grants for one
    /// chat. An "always" Allow on an extension's own path goes where such a grant denied part
    /// of what it allows.
    #[test]
    fn a_left_behind_chat_deny_takes_the_allows_over_it() {
        let later = Some(i64::MAX);
        let device = [
            // A Deny of one path below a wider Allow.
            ("/ext/e/a", "prefix", "allow", "always", None),
            ("/ext/e/a/13", "exact", "deny", "conversation", None),
            // A timed Deny of everything below a path, over an Allow of one.
            ("/ext/e/b/1", "exact", "allow", "always", None),
            ("/ext/e/b", "prefix", "deny", "1h", later),
            // Over: an expired Deny, and one answered for a single call.
            ("/ext/e/c", "prefix", "allow", "always", None),
            ("/ext/e/c/1", "exact", "deny", "1h", Some(1)),
            ("/ext/e/c/2", "exact", "deny", "once", None),
            // A prefix never covers an address below it.
            ("/ext/e/n", "prefix", "allow", "always", None),
            (
                "/ext/e/n/@net/https/org.example",
                "exact",
                "deny",
                "conversation",
                None,
            ),
            ("/fs/files", "prefix", "allow", "always", None),
            ("/fs/files/13", "exact", "deny", "conversation", None),
        ];
        assert_eq!(
            composed_from(&[Part::Conversations], &[], &device),
            [
                "allow /ext/e/c always",
                "allow /ext/e/n always",
                "allow /fs/files always",
            ]
        );
    }

    /// The confirmation lists what such a restore brings in, so it leaves out the same ones.
    #[test]
    fn the_summary_leaves_out_the_same_grants() {
        use crate::broker::GrantScope;
        let grant = |verb, path: &str, matching, mode| Grant {
            id: 0,
            verb,
            path: crate::broker::path::parse(path).unwrap(),
            matching,
            args_pin: None,
            mode,
            scope: GrantScope::Always,
            conversation: None,
            label: None,
            created_ms: 1,
            expires_ms: None,
            consumed: false,
            approval: None,
        };
        let mut grants = vec![
            grant(Verb::Read, "/ext/e/a/13", Match::Exact, Mode::Deny),
            grant(Verb::Read, "/ext/e/a", Match::Prefix, Mode::Allow),
            grant(Verb::Read, "/ext/e/a", Match::Prefix, Mode::Deny),
            grant(Verb::Write, "/ext/e/a", Match::Prefix, Mode::Allow),
            grant(Verb::Read, "/ext/e/a2", Match::Prefix, Mode::Allow),
        ];
        drop_unmatched(&mut grants);
        let left: Vec<String> = grants
            .iter()
            .map(|g| format!("{:?} {} {:?}", g.verb, g.path, g.mode))
            .collect();
        assert_eq!(
            left,
            [
                "Read /ext/e/a Deny",
                "Write /ext/e/a Allow",
                "Read /ext/e/a2 Allow"
            ]
        );
    }

    #[test]
    fn a_full_disk_is_not_reported_as_unreadable_data() {
        let full = io::Error::from(io::ErrorKind::StorageFull);
        assert!(matches!(
            cannot_keep(Part::Skills, full),
            ExportError::NoSpace
        ));
        let denied = io::Error::from(io::ErrorKind::PermissionDenied);
        assert!(matches!(
            cannot_keep(Part::Skills, denied),
            ExportError::Keep {
                part: Part::Skills,
                ..
            }
        ));
        assert!(matches!(
            cannot_read_records("database or disk is full".into()),
            ExportError::NoSpace
        ));
        assert!(matches!(
            cannot_read_records("file is not a database".into()),
            ExportError::KeepRecords(_)
        ));
    }

    #[test]
    fn parts_are_named() {
        for p in Part::ALL {
            assert_eq!(Part::parse(p.as_str()), Some(p));
        }
        assert_eq!(Part::parse("everything"), None);
    }
}
