//! Puts a restore together from the backup and the device, part by part
//! (`docs/superpowers/specs/2026-12-23-selective-restore-design.md`): a ticked part is the
//! backup's, an unticked one stays the device's.

use std::collections::BTreeSet;
use std::path::Path;

use rusqlite::{Connection, OptionalExtension};

use super::ExportError;
use crate::gateway::{BudgetLimits, LIMITS_KEY};
use crate::models::{check_choice, AgentChoice, DEFAULT_AGENT_KEY};
use crate::policy::PolicyStore;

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
    ExportError::Io(format!("putting the restored policy together: {e}"))
}

/// Refuses a backup whose settings this build cannot read.
pub(super) fn check_settings(policy: &PolicyStore) -> Result<(), ExportError> {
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
    if let Some(v) = stored(LIMITS_KEY)? {
        serde_json::from_str::<BudgetLimits>(&v).map_err(|e| bad(LIMITS_KEY, e.to_string()))?;
    }
    if let Some(v) = stored(DEFAULT_AGENT_KEY)? {
        let c: AgentChoice =
            serde_json::from_str(&v).map_err(|e| bad(DEFAULT_AGENT_KEY, e.to_string()))?;
        check_choice(&c.provider, &c.model_id, &c.thinking_level)
            .map_err(|e| bad(DEFAULT_AGENT_KEY, e))?;
    }
    Ok(())
}

/// Writes `staged`, the filtered `policy.db` of the backup, as the restore of `parts` leaves
/// it, with the rows of the other parts from `device`, a copy of the live one (which this
/// consumes). Neither file may be open.
pub(super) fn policy_db(staged: &Path, device: &Path, parts: &Parts) -> Result<(), ExportError> {
    use Part::{Conversations, Extensions, Permissions, Settings};
    // The append-only audit log is never edited: the database that owns it is the base.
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
        take(
            "grants",
            "verb, path, match_kind, args_pin, mode, scope, conversation, label, created_ms, \
             expires_ms, consumed, approval",
            "scope = 'always'",
        )?;
    }
    if elsewhere(Extensions) {
        take(
            "extensions",
            "name, version, digest, manifest_json, installed_ms, seq, active, load_error, \
             tests_stamp",
            "true",
        )?;
        take(
            "ext_proposals",
            "id, name, version, digest, card_json, tests_stamp, created_ms",
            "true",
        )?;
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
            "DELETE FROM main.approvals WHERE (answer IS NULL OR delivered = 0)
               AND task_id IN (SELECT task_id FROM main.ext_runs);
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
                     INSERT INTO approvals(id, task_id, tool, request_json, attempt, created_ms,
                         answer, delivered)
                       VALUES ('{who}-done', '{who}-other', 't', '{{}}', 1, 1, 'allow', 1);
                     INSERT INTO ext_runs(task_id, ext, version, tool, conversation, thread,
                         token_hash, created_ms)
                       VALUES ('{who}-task', 'e', '1', 't', '1', '1', 'h', 1);
                     INSERT INTO extensions(name, version, digest, manifest_json, installed_ms, seq)
                       VALUES ('{who}', '1', 'd', '{{}}', 1, 1);
                     INSERT INTO ext_proposals(id, name, version, digest, card_json, tests_stamp,
                         created_ms)
                       VALUES ('{who}', '{who}', '1', 'd', '{{}}', 's', 1);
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
                     DELETE FROM approvals WHERE answer IS NULL;
                     DELETE FROM settings WHERE key = 'install_id';
                     DELETE FROM budget_usage; DELETE FROM ext_proposals; DELETE FROM ext_runs;",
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
            ("runs", "SELECT task_id FROM ext_runs"),
            ("extensions", "SELECT name FROM extensions"),
            ("proposals", "SELECT id FROM ext_proposals"),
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

    fn row(v: &[&str; 12]) -> Vec<(&'static str, String)> {
        [
            "audit",
            "notices",
            "reports",
            "always",
            "scoped",
            "approvals",
            "runs",
            "extensions",
            "proposals",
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
            row(&["a", "a", "a", "a", "", "a-done", "", "a", "", "\"a\"", "\"d\"", "d"]),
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
                "d-task",
                "d",
                "d",
                "\"d\"",
                "\"d\"",
                "d"
            ]),
        );
        assert_eq!(
            composed(&[Conversations]),
            row(&["a", "a", "a", "d", "", "a-done", "", "d", "d", "\"d\"", "\"d\"", "d"]),
        );
        assert_eq!(
            composed(&[Extensions]),
            row(&["d", "d", "d", "d", "d", "d-done", "", "a", "", "\"d\"", "\"d\"", "d"]),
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
                "d-task",
                "d",
                "d",
                "\"a\"",
                "\"d\"",
                "d"
            ]),
        );
    }

    #[test]
    fn parts_are_named() {
        for p in Part::ALL {
            assert_eq!(Part::parse(p.as_str()), Some(p));
        }
        assert_eq!(Part::parse("everything"), None);
    }
}
