//! `policy.db`: the trusted store for grants, the audit log and notices (spec §7.3, §7.4).
//!
//! Only Rust writes it. It lives at [`DataDir::policy_db`](crate::datadir::DataDir::policy_db),
//! outside every facade's directory, and the storage facade refuses its name. Its authorizer
//! limits the trusted side's statements alone (`statements.rs`). The `audit` table is
//! append-only: triggers abort every `UPDATE` and `DELETE`.
//!
//! Calls are synchronous and short.

mod audit;
mod schema;
mod statements;

/// The `policy.db` schema version this build reads and writes.
pub fn schema_version() -> i64 {
    schema::VERSION
}

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;
use tokio::sync::watch;

use crate::broker::{Clock, SystemClock};
use crate::datadir::DataDir;

#[cfg(any(test, feature = "test-hooks"))]
pub use audit::RecordingSink;
pub use audit::{AuditEvent, AuditKind, AuditSink};
pub(crate) use schema::check_schema;
/// The `policy.db` schema version PiDroid 2.0.0 writes, which this build migrates.
pub use schema::RELEASE_2_0_0;
/// The `policy.db` schema version PiDroid 2.1.0 writes, which this build migrates.
pub use schema::RELEASE_2_1_0;
/// The `policy.db` schema version PiDroid 2.2.0 and 2.3.0 write, which this build migrates.
pub use schema::RELEASE_2_3_0;
/// The `policy.db` schema version PiDroid 2.4.0 writes, which this build migrates.
pub use schema::RELEASE_2_4_0;
/// The `policy.db` schema version PiDroid 2.5.0 writes, which this build migrates.
pub use schema::RELEASE_2_5_0;
/// The `policy.db` schema version this build writes (`PRAGMA user_version`); it also migrates
/// every release's.
pub const SCHEMA_VERSION: i64 = schema::VERSION;

/// How long a statement waits for another connection's lock (an export snapshot, say).
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);
/// Most undismissed notices [`PolicyStore::notices`] returns (the newest).
pub const MAX_NOTICES: usize = 100;

#[derive(Debug, thiserror::Error)]
pub enum PolicyError {
    #[error("policy storage: {0}")]
    Sqlite(String),
    #[error("policy data corrupt: {0}")]
    Corrupt(String),
}

impl From<rusqlite::Error> for PolicyError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Sqlite(e.to_string())
    }
}

/// One stored audit row.
#[derive(Debug, Clone, PartialEq)]
pub struct AuditRecord {
    pub id: i64,
    pub at_ms: u64,
    pub ext: Option<String>,
    /// The [`AuditKind`] variant name.
    pub kind: String,
    /// The variant's fields as an object.
    pub detail: Value,
}

/// What a notice in the Inbox is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NoticeKind {
    CapabilityRequired,
    /// More capabilities were refused on a local day than get a `CapabilityRequired` notice.
    CapabilityOverflow,
    BudgetWarning,
    BudgetCap,
    StorageTerminal,
    /// A conversation's run ended without an answer for crashes or a fault (`pi.live.runFailure`),
    /// and can be retried; one per failed run.
    RunFailed,
    /// Background work stayed awake [`crate::waker::AWAKE_CAP_MS`] with no UI attached and was
    /// paused; dismissed when the pause clears.
    AwakePaused,
    /// An installed extension was turned off at load (it failed, used too much time or memory,
    /// or its files no longer match the pin); `{name, version, reason}`. With `stopped`, it is
    /// on, and `reason` says what of it the runtime ignores.
    ExtensionFailed,
    /// A task of an installed active extension kept failing (Durable's `restart_limit`) and was
    /// stopped; the notice can turn the extension off (spec §7.10 step 5).
    /// `{name, version, taskId}`.
    ExtensionFaulted,
    /// A proposal waiting for the user was withdrawn (`crate::review`): what it changes is no longer as its card
    /// showed it, or its files are damaged. `{noun, name, version?, reason}`.
    ReviewWithdrawn,
    /// Tasks cannot run because the extension that defines them is off (Durable's
    /// `missing_task`, plan 2a P21); one notice for all of them, whose action aborts them
    /// ([`crate::agent::Agent::stop_blocked_tasks`]). `{count}`.
    TasksBlocked,
    /// A configured MCP server could not be connected to (plan 2e decision 5); one per failure
    /// episode, dismissed when it connects. `{server}`: a configured server's name only; why it is
    /// not reachable is the runtime's text, which stays in Settings (`mcp_status`, [`crate::mcp`]).
    McpUnreachable,
    /// A server whose read-only tools ran without asking reported other tools or instructions
    /// than the user allowed (Phase 4 W3 C1, a "rug pull"): its read-only auto-allow was turned
    /// off. `{server, changed}`: a configured server's name, and Rust's text naming the changed
    /// tools (identifiers, capped) or `its instructions` ([`crate::mcp`]).
    McpChanged,
    /// The Anytype server was connected while an agent ran, and a reconnect found that Anytype
    /// no longer allows PiDroid (the user revoked it); one while open, dismissed when it is
    /// `Ready` again. `{server}`: the configured Anytype server's name ([`crate::anytype`]).
    AnytypeApprovalNeeded,
    /// A configured MCP server needs the user to sign in (Phase 5 design "Finding out that a
    /// server needs sign-in", P12): its sign-in state changed into `NeedsSignIn` while an agent
    /// ran; one while open, dismissed by a sign-in. `{server, need}`: a configured server's
    /// name, and `sign-in`, `sign-in-again` or `more-access` ([`crate::mcp::McpNeed`]).
    McpSignInNeeded,
    /// A device source's Android runtime permission is off (Phase 6 design "Android runtime
    /// permissions (shared)", P24): one a local day per source. `{source}`: the source's root,
    /// whose declaration's `noticeText` the card shows ([`crate::device::decl`]).
    DevicePermissionOff,
    /// A source change the user approved could not be installed, or PiDroid could not start with it.
    /// `{reason}`: Rust's text, ready to show.
    SourceInstallFailed,
    /// A proposed source change kept from before a restart was dropped: the source changed, or it could not be
    /// read or checked again. `{reason}`: Rust's text, ready to show.
    SourceProposalDropped,
    /// An overlay generation of PiDroid's own code kept the app from starting twice in a row, so the boot watchdog set it
    /// aside and the original code runs. `{generation}`.
    SourceBootFallback,
    /// An APK update brought a new version of PiDroid's code, and the user's installed commits were replayed onto it
    /// ([`crate::jsbuild::StartReport::notice_detail`]): carried over, in conflict with it, or failing its check.
    /// `{result, base, rebased, subject, files, count, reason}`.
    SourceUpdate,
}

impl NoticeKind {
    /// Every kind, as stored by name.
    pub const ALL: [NoticeKind; 20] = [
        Self::CapabilityRequired,
        Self::CapabilityOverflow,
        Self::BudgetWarning,
        Self::BudgetCap,
        Self::StorageTerminal,
        Self::RunFailed,
        Self::AwakePaused,
        Self::ExtensionFailed,
        Self::ExtensionFaulted,
        Self::TasksBlocked,
        Self::McpUnreachable,
        Self::McpChanged,
        Self::AnytypeApprovalNeeded,
        Self::McpSignInNeeded,
        Self::DevicePermissionOff,
        Self::SourceInstallFailed,
        Self::SourceProposalDropped,
        Self::SourceBootFallback,
        Self::SourceUpdate,
        Self::ReviewWithdrawn,
    ];

    /// The stored name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CapabilityRequired => "CapabilityRequired",
            Self::CapabilityOverflow => "CapabilityOverflow",
            Self::BudgetWarning => "BudgetWarning",
            Self::BudgetCap => "BudgetCap",
            Self::StorageTerminal => "StorageTerminal",
            Self::RunFailed => "RunFailed",
            Self::AwakePaused => "AwakePaused",
            Self::ExtensionFailed => "ExtensionFailed",
            Self::ExtensionFaulted => "ExtensionFaulted",
            Self::ReviewWithdrawn => "ReviewWithdrawn",
            Self::TasksBlocked => "TasksBlocked",
            Self::McpUnreachable => "McpUnreachable",
            Self::McpChanged => "McpChanged",
            Self::AnytypeApprovalNeeded => "AnytypeApprovalNeeded",
            Self::McpSignInNeeded => "McpSignInNeeded",
            Self::DevicePermissionOff => "DevicePermissionOff",
            Self::SourceInstallFailed => "SourceInstallFailed",
            Self::SourceProposalDropped => "SourceProposalDropped",
            Self::SourceBootFallback => "SourceBootFallback",
            Self::SourceUpdate => "SourceUpdate",
        }
    }

    pub(crate) fn parse(s: &str) -> Result<Self, PolicyError> {
        Self::ALL
            .into_iter()
            .find(|k| k.as_str() == s)
            .ok_or_else(|| PolicyError::Corrupt(format!("unknown notice kind {s:?}")))
    }
}

/// An undismissed notice.
#[derive(Debug, Clone, PartialEq)]
pub struct Notice {
    pub id: i64,
    pub at_ms: u64,
    pub kind: NoticeKind,
    pub detail: Value,
}

pub struct PolicyStore {
    conn: Mutex<Connection>,
    access: statements::Access,
    /// Bumped when a notice is added or dismissed ([`PolicyStore::subscribe_notices`]).
    notice_changes: watch::Sender<u64>,
    /// The data directory's lock, held while any handle on this store (a broker, grant admin,
    /// approval channel or model budget) lives, so a restore cannot swap `policy/` under it.
    /// Declared last so it is dropped after `conn`.
    _data_dir: Option<Arc<DataDir>>,
}

impl PolicyStore {
    /// Opens `data_dir`'s policy database ([`DataDir::policy_db`]) and keeps the data
    /// directory (and its lock) open while the store lives.
    pub fn in_data_dir(data_dir: Arc<DataDir>) -> Result<Arc<Self>, PolicyError> {
        let (conn, access) = Self::open_conn(&data_dir.policy_db())?;
        Ok(Arc::new(Self {
            conn: Mutex::new(conn),
            access,
            notice_changes: watch::Sender::new(0),
            _data_dir: Some(data_dir),
        }))
    }

    /// Opens (creating it and its directory if needed) the policy database at `path` in WAL
    /// mode and checks its schema. It holds no data-directory lock: for a store inside a data
    /// directory use [`PolicyStore::in_data_dir`].
    pub fn open(path: &Path) -> Result<Arc<Self>, PolicyError> {
        let (conn, access) = Self::open_conn(path)?;
        Ok(Arc::new(Self {
            conn: Mutex::new(conn),
            access,
            notice_changes: watch::Sender::new(0),
            _data_dir: None,
        }))
    }

    fn open_conn(path: &Path) -> Result<(Connection, statements::Access), PolicyError> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|e| PolicyError::Sqlite(format!("cannot create {dir:?}: {e}")))?;
        }
        let mut c = Connection::open(path)?;
        let mode: String = c.query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))?;
        if !mode.eq_ignore_ascii_case("wal") {
            return Err(PolicyError::Sqlite(format!(
                "could not enable WAL (journal_mode is {mode})"
            )));
        }
        c.execute_batch("PRAGMA synchronous=NORMAL")?;
        c.busy_timeout(BUSY_TIMEOUT)?;
        schema::open_schema(&mut c)?;
        let access = statements::Access::install(&mut c)?;
        Ok((c, access))
    }

    /// The newest `limit` audit rows, newest first.
    pub fn audit_tail(&self, limit: usize) -> Result<Vec<AuditRecord>, PolicyError> {
        self.audit_page(None, limit)
    }

    /// [`PolicyStore::audit_tail`] of the rows with an id below `before`.
    pub fn audit_page(
        &self,
        before: Option<i64>,
        limit: usize,
    ) -> Result<Vec<AuditRecord>, PolicyError> {
        let c = self.lock();
        let mut stmt = c.prepare_cached(
            "SELECT id, at_ms, ext, kind, detail_json FROM audit \
             WHERE ?2 IS NULL OR id < ?2 ORDER BY id DESC LIMIT ?1",
        )?;
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let rows = stmt.query_map(rusqlite::params![limit, before], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
            ))
        })?;
        rows.map(|row| {
            let (id, at_ms, ext, kind, detail) = row?;
            Ok(AuditRecord {
                id,
                at_ms: at_ms as u64,
                ext,
                kind,
                detail: parse_json(&detail)?,
            })
        })
        .collect()
    }

    /// A counter bumped whenever the undismissed notices change: one is added or dismissed.
    /// The value means nothing; read [`PolicyStore::notices`] on a change.
    pub fn subscribe_notices(&self) -> watch::Receiver<u64> {
        self.notice_changes.subscribe()
    }

    pub(crate) fn notices_changed(&self) {
        self.notice_changes.send_modify(|n| *n = n.wrapping_add(1));
    }

    /// Adds a notice and returns its id.
    pub fn add_notice(&self, kind: NoticeKind, detail: Value) -> Result<i64, PolicyError> {
        let id = {
            let c = self.lock();
            c.execute(
                "INSERT INTO notices(at_ms, kind, dedupe_key, detail_json) \
                 VALUES (?1, ?2, NULL, ?3)",
                params![now_ms(), kind.as_str(), detail.to_string()],
            )?;
            c.last_insert_rowid()
        };
        self.notices_changed();
        Ok(id)
    }

    /// Adds a `SourceUpdate` notice. One that says what became of the user's changes (any result but `behind`, which
    /// is about the source folder) replaces an open notice that an earlier update carried them over, which would send
    /// the user to a version this one supersedes.
    pub fn add_source_update_notice(&self, detail: Value) -> Result<i64, PolicyError> {
        let kind = NoticeKind::SourceUpdate.as_str();
        let id = self.with_tx(|tx| {
            if detail["result"] != "behind" {
                tx.execute(
                    "UPDATE notices SET dismissed = 1 WHERE kind = ?1 AND dismissed = 0 \
                     AND json_extract(detail_json, '$.result') = 'applied'",
                    [kind],
                )?;
            }
            tx.execute(
                "INSERT INTO notices(at_ms, kind, dedupe_key, detail_json) \
                 VALUES (?1, ?2, NULL, ?3)",
                params![now_ms(), kind, detail.to_string()],
            )?;
            Ok(tx.last_insert_rowid())
        })?;
        self.notices_changed();
        Ok(id)
    }

    /// Adds a notice unless one of the same `kind` and `key` was already added on
    /// `local_day` (the caller's local calendar date, e.g. `"2026-11-25"`), dismissed or not.
    /// Returns the new notice's id, or `None` if it was a duplicate.
    pub fn add_notice_once_per_day(
        &self,
        kind: NoticeKind,
        key: &str,
        local_day: &str,
        detail: Value,
    ) -> Result<Option<i64>, PolicyError> {
        let id = insert_notice_once_per_day(&self.lock(), kind, key, local_day, &detail)?;
        if id.is_some() {
            self.notices_changed();
        }
        Ok(id)
    }

    /// Keeps the one `TasksBlocked` notice (`{count}`) in step with `count` blocked tasks (fix
    /// wave M3): the newest one holds the count it stands for. An open one takes `count`; with
    /// none, or a dismissed one standing for fewer than `count`, a new one is added; a
    /// dismissed one standing for more drops to `count`, so it comes back only when more tasks
    /// are blocked than when the user dismissed it. With `count` 0, every open one is dismissed
    /// and the newest stands for 0. Returns the new notice's id, if one was added.
    pub fn sync_blocked_notice(&self, count: u64) -> Result<Option<i64>, PolicyError> {
        let kind = NoticeKind::TasksBlocked.as_str();
        let detail = serde_json::json!({ "count": count }).to_string();
        let (changed, added) = self.with_tx(|tx| {
            let newest = tx
                .query_row(
                    "SELECT id, dismissed, detail_json FROM notices WHERE kind = ?1 \
                     ORDER BY id DESC LIMIT 1",
                    [kind],
                    |r| {
                        Ok((
                            r.get::<_, i64>(0)?,
                            r.get::<_, bool>(1)?,
                            r.get::<_, String>(2)?,
                        ))
                    },
                )
                .optional()?;
            let newest = match newest {
                Some((id, dismissed, d)) => Some((
                    id,
                    dismissed,
                    parse_json(&d)?["count"].as_u64().unwrap_or(0),
                )),
                None => None,
            };
            match newest {
                Some((id, dismissed, shown)) if !dismissed || count <= shown => {
                    let closed = if count == 0 {
                        tx.execute(
                            "UPDATE notices SET dismissed = 1 WHERE kind = ?1 AND dismissed = 0",
                            [kind],
                        )?
                    } else {
                        0
                    };
                    if count != shown {
                        tx.execute(
                            "UPDATE notices SET detail_json = ?2 WHERE id = ?1",
                            params![id, detail],
                        )?;
                    }
                    Ok((closed > 0 || (!dismissed && count != shown), None))
                }
                None if count == 0 => Ok((false, None)),
                _ => {
                    tx.execute(
                        "INSERT INTO notices(at_ms, kind, dedupe_key, detail_json) \
                         VALUES (?1, ?2, NULL, ?3)",
                        params![now_ms(), kind, detail],
                    )?;
                    Ok((true, Some(tx.last_insert_rowid())))
                }
            }
        })?;
        if changed {
            self.notices_changed();
        }
        Ok(added)
    }

    /// Adds the `RunFailed` notice `detail` for task `task` of conversation `conversation`, unless
    /// one for `task` was ever added (dismissed or not). It replaces the conversation's open
    /// `RunFailed` notice (dismissed in the same transaction), so a conversation has at most one,
    /// for its newest failed run. Returns the new notice's id, or `None` when nothing was added.
    pub fn add_run_failed_notice(
        &self,
        conversation: &str,
        task: &str,
        detail: Value,
    ) -> Result<Option<i64>, PolicyError> {
        let kind = NoticeKind::RunFailed;
        let key = dedupe_key(kind, task, "");
        let id = self.with_tx(|tx| {
            let seen: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM notices WHERE dedupe_key = ?1)",
                [&key],
                |r| r.get(0),
            )?;
            if seen {
                return Ok(None);
            }
            tx.execute(
                "UPDATE notices SET dismissed = 1 WHERE kind = ?1 AND dismissed = 0 \
                 AND json_extract(detail_json, '$.conversationId') = ?2",
                params![kind.as_str(), conversation],
            )?;
            tx.execute(
                "INSERT INTO notices(at_ms, kind, dedupe_key, detail_json) \
                 VALUES (?1, ?2, ?3, ?4)",
                params![now_ms(), kind.as_str(), key, detail.to_string()],
            )?;
            Ok(Some(tx.last_insert_rowid()))
        })?;
        if id.is_some() {
            self.notices_changed();
        }
        Ok(id)
    }

    /// Adds the `CapabilityRequired` notice `detail`, once per `key` (the broker's: the
    /// capability, or `"<capability> <path>"` for `fs`) and `local_day`, and at most `per_day`
    /// of them a day. Past that, one `CapabilityOverflow` notice for the day stands for the
    /// rest. Returns the new notice's id, or `None` when nothing was added.
    pub fn add_capability_notice(
        &self,
        key: &str,
        local_day: &str,
        per_day: usize,
        detail: Value,
    ) -> Result<Option<i64>, PolicyError> {
        let required = NoticeKind::CapabilityRequired;
        let own = dedupe_key(required, key, local_day);
        let id = self.with_tx(|tx| {
            let exists: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM notices WHERE dedupe_key = ?1)",
                [&own],
                |r| r.get(0),
            )?;
            if exists {
                return Ok(None);
            }
            // Every dedupe key of the day ends `,"<day>"]`: the key before it is JSON-escaped,
            // so no key can fake that ending (and a day has no LIKE wildcards).
            let today: i64 = tx.query_row(
                "SELECT COUNT(*) FROM notices WHERE kind = ?1 AND dedupe_key LIKE ?2",
                params![required.as_str(), format!("%,\"{local_day}\"]")],
                |r| r.get(0),
            )?;
            let (kind, key, detail) = if usize::try_from(today).unwrap_or(usize::MAX) < per_day {
                (required, own, detail)
            } else {
                let overflow = NoticeKind::CapabilityOverflow;
                (
                    overflow,
                    dedupe_key(overflow, "", local_day),
                    serde_json::json!({}),
                )
            };
            let added = tx.execute(
                "INSERT OR IGNORE INTO notices(at_ms, kind, dedupe_key, detail_json) \
                 VALUES (?1, ?2, ?3, ?4)",
                params![now_ms(), kind.as_str(), key, detail.to_string()],
            )?;
            Ok((added == 1).then(|| tx.last_insert_rowid()))
        })?;
        if id.is_some() {
            self.notices_changed();
        }
        Ok(id)
    }

    /// At most [`MAX_NOTICES`] undismissed notices: every kind but `CapabilityRequired` first,
    /// then newest first, so refusal notices never push a `StorageTerminal` or `BudgetCap`
    /// notice out of the read.
    pub fn notices(&self) -> Result<Vec<Notice>, PolicyError> {
        let c = self.lock();
        let mut stmt = c.prepare_cached(
            "SELECT id, at_ms, kind, detail_json FROM notices WHERE dismissed = 0 \
             ORDER BY kind = ?2, id DESC LIMIT ?1",
        )?;
        let kind = NoticeKind::CapabilityRequired.as_str();
        let rows = stmt.query_map(params![MAX_NOTICES as i64, kind], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?;
        rows.map(|row| {
            let (id, at_ms, kind, detail) = row?;
            Ok(Notice {
                id,
                at_ms: at_ms as u64,
                kind: NoticeKind::parse(&kind)?,
                detail: parse_json(&detail)?,
            })
        })
        .collect()
    }

    /// Dismisses notice `id`. Dismissing an unknown or already dismissed notice does nothing.
    pub fn dismiss_notice(&self, id: i64) -> Result<(), PolicyError> {
        let n = self.lock().execute(
            "UPDATE notices SET dismissed = 1 WHERE id = ?1 AND dismissed = 0",
            [id],
        )?;
        if n > 0 {
            self.notices_changed();
        }
        Ok(())
    }

    /// Dismisses the `ExtensionFailed` notices of a version that was removed again, as its review's card says why.
    pub fn dismiss_failed_notices(&self, name: &str, version: &str) -> Result<(), PolicyError> {
        for n in self.notices()? {
            if n.kind == NoticeKind::ExtensionFailed
                && n.detail["name"] == name
                && n.detail["version"] == version
            {
                self.dismiss_notice(n.id)?;
            }
        }
        Ok(())
    }

    /// Dismisses the open notices saying extension `name` is off for being written for an older
    /// PiDroid.
    pub fn dismiss_old_style_notices(&self, name: &str) -> Result<(), PolicyError> {
        for n in self.notices()? {
            if n.kind == NoticeKind::ExtensionFailed
                && n.detail["oldStyle"] == true
                && n.detail["name"] == name
            {
                self.dismiss_notice(n.id)?;
            }
        }
        Ok(())
    }

    /// Appends report `json` of `kind` to the `reports` ring, dropping all but the newest
    /// [`REPORT_RING`](crate::diag::REPORT_RING) rows.
    pub fn add_report(&self, kind: &str, json: &Value) -> Result<(), PolicyError> {
        self.with_tx(|tx| {
            tx.execute(
                "INSERT INTO reports(at_ms, kind, json) VALUES (?1, ?2, ?3)",
                params![now_ms(), kind, json.to_string()],
            )?;
            tx.execute(
                "DELETE FROM reports WHERE id <= ?1",
                [tx.last_insert_rowid() - crate::diag::REPORT_RING],
            )?;
            Ok(())
        })
    }

    /// The newest `limit` reports, newest first.
    pub fn reports(&self, limit: usize) -> Result<Vec<Value>, PolicyError> {
        let c = self.lock();
        let mut stmt = c.prepare_cached("SELECT json FROM reports ORDER BY id DESC LIMIT ?1")?;
        let rows = stmt.query_map([i64::try_from(limit).unwrap_or(i64::MAX)], |r| {
            r.get::<_, String>(0)
        })?;
        rows.map(|row| parse_json(&row?)).collect()
    }

    /// Runs `f` in one transaction, committed only if `f` returns `Ok`.
    pub(crate) fn with_tx<T>(
        &self,
        f: impl FnOnce(&rusqlite::Transaction<'_>) -> Result<T, PolicyError>,
    ) -> Result<T, PolicyError> {
        let mut c = self.lock();
        let tx = c.transaction()?;
        let out = f(&tx)?;
        tx.commit()?;
        Ok(out)
    }

    /// Test-only: runs `sql` on the store's own connection and returns the changed row count.
    #[cfg(feature = "test-hooks")]
    pub fn execute_for_test(&self, sql: &str) -> Result<usize, PolicyError> {
        Ok(self.lock().execute(sql, [])?)
    }

    /// Records `event`, failing the caller if it cannot be stored (unlike
    /// [`AuditSink::record`]).
    pub(crate) fn try_record(&self, event: &AuditEvent) -> Result<(), PolicyError> {
        self.insert_audit(event)
    }

    fn insert_audit(&self, event: &AuditEvent) -> Result<(), PolicyError> {
        let (kind, detail) = event.kind.split();
        self.insert_audit_row(event.ext.as_deref(), &kind, &detail)
    }

    /// Appends an audit row given as its stored parts.
    pub(crate) fn insert_audit_row(
        &self,
        ext: Option<&str>,
        kind: &str,
        detail: &Value,
    ) -> Result<(), PolicyError> {
        self.lock().execute(
            "INSERT INTO audit(at_ms, ext, kind, detail_json) VALUES (?1, ?2, ?3, ?4)",
            params![now_ms(), ext, kind, detail.to_string()],
        )?;
        Ok(())
    }

    fn lock(&self) -> MutexGuard<'_, Connection> {
        // A panic mid-statement leaves SQLite itself consistent; keep serving the connection.
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl AuditSink for PolicyStore {
    fn record(&self, event: AuditEvent) {
        if let Err(e) = self.insert_audit(&event) {
            log::error!(target: "pidroid::policy", "audit record lost ({:?}): {e}", event.kind.split().0);
        }
    }
}

/// [`PolicyStore::add_notice_once_per_day`] on `c`, which may be a transaction; the caller
/// tells [`PolicyStore::notices_changed`] once a new notice is committed.
pub(crate) fn insert_notice_once_per_day(
    c: &Connection,
    kind: NoticeKind,
    key: &str,
    local_day: &str,
    detail: &Value,
) -> Result<Option<i64>, PolicyError> {
    let added = c.execute(
        "INSERT OR IGNORE INTO notices(at_ms, kind, dedupe_key, detail_json) \
         VALUES (?1, ?2, ?3, ?4)",
        params![
            now_ms(),
            kind.as_str(),
            dedupe_key(kind, key, local_day),
            detail.to_string()
        ],
    )?;
    Ok((added == 1).then(|| c.last_insert_rowid()))
}

/// A notice's dedupe key: JSON-encoded, so no choice of `key` can collide with another kind or
/// day.
fn dedupe_key(kind: NoticeKind, key: &str, local_day: &str) -> String {
    serde_json::to_string(&(kind.as_str(), key, local_day)).expect("strings serialize")
}

pub(crate) fn now_ms() -> i64 {
    i64::try_from(SystemClock.now_ms()).unwrap_or(i64::MAX)
}

fn parse_json(s: &str) -> Result<Value, PolicyError> {
    serde_json::from_str(s).map_err(|e| PolicyError::Corrupt(format!("bad detail JSON: {e}")))
}

#[cfg(test)]
mod tests {
    use super::NoticeKind;

    #[test]
    fn notice_kinds_round_trip() {
        assert_eq!(NoticeKind::ALL.len(), 20);
        for k in NoticeKind::ALL {
            assert_eq!(NoticeKind::parse(k.as_str()).unwrap(), k);
        }
        assert_eq!(
            NoticeKind::parse("AnytypeApprovalNeeded").unwrap(),
            NoticeKind::AnytypeApprovalNeeded
        );
        assert_eq!(
            NoticeKind::parse("McpSignInNeeded").unwrap(),
            NoticeKind::McpSignInNeeded
        );
        assert_eq!(
            NoticeKind::parse("DevicePermissionOff").unwrap(),
            NoticeKind::DevicePermissionOff
        );
        assert!(NoticeKind::parse("Nope").is_err());
    }

    #[test]
    fn a_later_update_notice_replaces_the_carried_over_one() {
        let dir = tempfile::tempdir().unwrap();
        let store = super::PolicyStore::open(&dir.path().join("policy.db")).unwrap();
        let add = |result: &str| {
            store
                .add_source_update_notice(serde_json::json!({ "result": result }))
                .unwrap()
        };
        let open = || -> Vec<i64> { store.notices().unwrap().iter().map(|n| n.id).collect() };
        let first = add("applied");
        let behind = add("behind");
        assert_eq!(open(), [behind, first]);
        let second = add("applied");
        assert_eq!(open(), [second, behind]);
        let conflict = add("conflict");
        assert_eq!(open(), [conflict, behind]);
    }
}
