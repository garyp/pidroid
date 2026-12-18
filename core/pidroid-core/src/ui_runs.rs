//! Extension runs: a tap on an extension's slot surface (and, through the same path, a command)
//! runs one extension handler in the runtime's `pidroid.ext-run` task (spec §5.6, "One runner
//! task"), never a model turn.
//!
//! Rust decides which extension a run belongs to (spec §5.7). When it routes a tap it records a
//! pending route `{extension, pseudo-tool, conversation}` under a fresh token and hands the
//! runtime only the token ([`RunRoutes::route`]). The runner task's first gate check
//! (`broker_check`) presents it; the broker then binds the route to that Durable task
//! ([`RunRoutes::bind`]) and mints the run's lease under the route's pseudo-tool
//! (`run:<ext>/action` or `run:<ext>/<command>`), which [`crate::broker::Broker::lease_ext`]
//! attributes to `<ext>`. A token binds one task only, and a route nobody binds within
//! [`ROUTE_TTL_MS`] is gone. Pending routes are in memory; a bound run is stored in `policy.db`
//! (`ext_runs`, with its token's hash) until the run ends, so its rerun after the agent closed or
//! the process died binds the same record again.
//!
//! The run reports its failures and its `ctx.ui.notify` messages with the `ui_run_notice` host
//! function, which sends a transient message naming the run's extension ([`RunNotices`]); the
//! extension is the route's, found from the call's lease, never the runtime's claim.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::sync::broadcast;

use crate::broker::Broker;
use crate::policy::{PolicyError, PolicyStore};
use crate::runtime::{json_host_fn, HostFn};
pub use crate::ui::api::types::UiRunNotice;

/// How long a route waits for its runner task to bind it, in milliseconds.
pub const ROUTE_TTL_MS: u64 = 60_000;
/// Most notices one run sends (its `notify` messages and its failure together).
pub const MAX_RUN_NOTICES: u32 = 3;
/// Longest notice message kept, in characters; longer ones are cut and end with `…`.
pub const MAX_NOTICE_CHARS: usize = 300;
/// The prefix of a run's pseudo-tool name.
pub const RUN_TOOL_PREFIX: &str = "run:";

/// What a run is asked to do.
#[derive(Debug, Clone, PartialEq)]
pub enum RunRequest {
    /// A tap on extension `ext`'s surface under `key` in `slot`: `action` is the A2UI action
    /// (its `name` and `context` reach the handler).
    Action {
        ext: String,
        slot: String,
        key: String,
        action: Value,
    },
    /// Command `command` of extension `ext`, with the text typed after it.
    Command {
        ext: String,
        command: String,
        args: String,
    },
}

impl RunRequest {
    /// The extension the run belongs to.
    pub fn ext(&self) -> &str {
        match self {
            Self::Action { ext, .. } | Self::Command { ext, .. } => ext,
        }
    }

    /// The name the run's lease and approval cards carry: `run:<ext>/action` or
    /// `run:<ext>/<command>`.
    pub fn pseudo_tool(&self) -> String {
        match self {
            Self::Action { ext, .. } => format!("{RUN_TOOL_PREFIX}{ext}/action"),
            Self::Command { ext, command, .. } => format!("{RUN_TOOL_PREFIX}{ext}/{command}"),
        }
    }

    /// The request as the runtime's `runExtension` takes it, with the extension's `version`.
    pub(crate) fn to_wire(&self, version: &str) -> Value {
        match self {
            Self::Action {
                ext,
                slot,
                key,
                action,
            } => json!({
                "kind": "action", "ext": ext, "version": version, "slot": slot, "key": key,
                "action": action,
            }),
            Self::Command { ext, command, args } => json!({
                "kind": "command", "ext": ext, "version": version, "command": command,
                "args": args,
            }),
        }
    }
}

/// A run the runtime started: its Durable task id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunStarted {
    pub task_id: String,
}

/// What Rust recorded for a run when it routed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunRecord {
    pub ext: String,
    /// The extension's version the run records ([`crate::agent::Agent::run_extension`]).
    pub version: String,
    /// `run:<ext>/action` or `run:<ext>/<command>`.
    pub tool: String,
    pub conversation: String,
    /// The conversation's thread root, which "This conversation" grants key on.
    pub thread: String,
}

/// The pending routes and the bound runs of one data directory (module doc). Pending routes
/// live in memory; a bound run is a `policy.db` row (`ext_runs`), so a run's rerun after the
/// agent closed, the runtime restarted or the process died finds its record.
pub struct RunRoutes {
    /// Route token → the route, until a task binds it or it expires.
    pending: Mutex<HashMap<String, Pending>>,
    policy: Arc<PolicyStore>,
}

struct Pending {
    record: RunRecord,
    expires_ms: u64,
}

/// The stored form of a route token: its SHA-256, hex, so `policy.db` holds nothing that binds a
/// run.
fn token_hash(token: &str) -> String {
    Sha256::digest(token.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

impl RunRoutes {
    /// The routes of the data directory whose policy database is `policy`.
    pub fn new(policy: Arc<PolicyStore>) -> Self {
        Self {
            pending: Mutex::default(),
            policy,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Pending>> {
        self.pending.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Records a route for run `record` at `now_ms` and returns its token (128 random bits, 32
    /// hex digits). Routes past their time are dropped.
    pub fn route(&self, record: RunRecord, now_ms: u64) -> Result<String, String> {
        let mut b = [0u8; 16];
        getrandom::fill(&mut b).map_err(|e| format!("no randomness for a route token: {e}"))?;
        let token: String = b.iter().map(|x| format!("{x:02x}")).collect();
        let mut pending = self.lock();
        pending.retain(|_, p| p.expires_ms >= now_ms);
        pending.insert(
            token.clone(),
            Pending {
                record,
                expires_ms: now_ms.saturating_add(ROUTE_TTL_MS),
            },
        );
        Ok(token)
    }

    /// Drops route `token` (the runtime did not start its run).
    pub fn forget_route(&self, token: &str) {
        self.lock().remove(token);
    }

    /// Binds route `token` to task `task_id` and returns the run's record: a pending route not
    /// past its time (stored as the task's run), or the run this task already bound with this
    /// token (a rerun of its phase, in this agent or a later one). `None` for anything else: an
    /// unknown, expired or used token, or a token another task bound.
    pub fn bind(
        &self,
        token: &str,
        task_id: &str,
        now_ms: u64,
    ) -> Result<Option<RunRecord>, PolicyError> {
        if let Some((record, hash)) = self.stored(task_id)? {
            return Ok((hash == token_hash(token)).then_some(record));
        }
        let Some(pending) = self.lock().remove(token) else {
            return Ok(None);
        };
        if pending.expires_ms < now_ms {
            return Ok(None);
        }
        let r = &pending.record;
        self.policy.with_tx(|tx| {
            tx.execute(
                "INSERT INTO ext_runs(task_id, ext, version, tool, conversation, thread, \
                 token_hash, notices, created_ms) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, ?8)",
                params![
                    task_id,
                    r.ext,
                    r.version,
                    r.tool,
                    r.conversation,
                    r.thread,
                    token_hash(token),
                    i64::try_from(now_ms).unwrap_or(i64::MAX),
                ],
            )?;
            Ok(())
        })?;
        Ok(Some(pending.record))
    }

    /// Task `task_id`'s run and its token's hash, if it is live.
    fn stored(&self, task_id: &str) -> Result<Option<(RunRecord, String)>, PolicyError> {
        self.policy.with_tx(|tx| {
            Ok(tx
                .query_row(
                    "SELECT ext, version, tool, conversation, thread, token_hash FROM ext_runs \
                     WHERE task_id = ?1",
                    [task_id],
                    |r| {
                        Ok((
                            RunRecord {
                                ext: r.get(0)?,
                                version: r.get(1)?,
                                tool: r.get(2)?,
                                conversation: r.get(3)?,
                                thread: r.get(4)?,
                            },
                            r.get(5)?,
                        ))
                    },
                )
                .optional()?)
        })
    }

    /// The run task `task_id` is bound to, if it is live.
    pub fn run(&self, task_id: &str) -> Result<Option<RunRecord>, PolicyError> {
        Ok(self.stored(task_id)?.map(|(record, _)| record))
    }

    /// Forgets the run of task `task_id` (it ended) in `tx`, the caller's transaction.
    pub(crate) fn end_in(tx: &rusqlite::Transaction<'_>, task_id: &str) -> Result<(), PolicyError> {
        tx.execute("DELETE FROM ext_runs WHERE task_id = ?1", [task_id])?;
        Ok(())
    }

    /// Counts one notice of task `task_id`'s run: its record while it has sent fewer than
    /// [`MAX_RUN_NOTICES`], else (or for no run) `Err` with the reason.
    fn take_notice(&self, task_id: &str) -> Result<RunRecord, String> {
        let counted = self
            .policy
            .with_tx(|tx| {
                Ok(tx.execute(
                    "UPDATE ext_runs SET notices = notices + 1 WHERE task_id = ?1 AND notices < ?2",
                    params![task_id, MAX_RUN_NOTICES],
                )?)
            })
            .map_err(|e| format!("SqlError: {e}"))?;
        let run = self
            .run(task_id)
            .map_err(|e| format!("SqlError: {e}"))?
            .ok_or("BadHandle: the call is not an extension run")?;
        if counted == 0 {
            return Err(format!(
                "LimitExceeded: a run sends at most {MAX_RUN_NOTICES} notices"
            ));
        }
        Ok(run)
    }
}

/// `message` made card-safe and cut to [`MAX_NOTICE_CHARS`] characters.
fn notice_message(message: &str) -> String {
    let cleaned = crate::ext::proposal::clean(message.trim());
    if cleaned.chars().count() <= MAX_NOTICE_CHARS {
        return cleaned;
    }
    let mut cut: String = cleaned.chars().take(MAX_NOTICE_CHARS - 1).collect();
    cut.push('…');
    cut
}

/// The transient messages of extension runs ([`UiRunNotice`]): one hub per app, shared by every
/// agent it starts ([`crate::agent::AgentConfig::run_notices`]), so a watcher keeps its stream
/// across agent restarts. A message nobody watches when it is sent is lost.
#[derive(Clone)]
pub struct RunNotices(broadcast::Sender<UiRunNotice>);

impl Default for RunNotices {
    fn default() -> Self {
        Self(broadcast::channel(RUN_NOTICE_BACKLOG).0)
    }
}

impl RunNotices {
    /// The messages sent from now on.
    pub fn subscribe(&self) -> broadcast::Receiver<UiRunNotice> {
        self.0.subscribe()
    }

    fn send(&self, notice: UiRunNotice) {
        // No watcher: the message is dropped, as a snackbar nobody sees would be.
        let _ = self.0.send(notice);
    }
}

/// How many run messages a slow watcher may fall behind before it loses the oldest.
const RUN_NOTICE_BACKLOG: usize = 16;

#[derive(serde::Deserialize)]
struct NoticeArgs {
    call: String,
    message: String,
    #[serde(default)]
    level: Option<String>,
    #[serde(default)]
    failed: bool,
}

/// Host function `ui_run_notice` `{call, message, level?, failed?}` -> `{}`: run `call` (its
/// lease token) shows a `ctx.ui.notify` message (`level` `info`, `warning` or `error`; default
/// `info`), or, with `failed`, why it ended (shown as an `error`). Sends a [`UiRunNotice`] on
/// `notices` naming the run's extension and conversation, as Rust routed them, for the app to
/// show as a transient message. At most [`MAX_RUN_NOTICES`] per run (`LimitExceeded` after); a
/// call that is not a live run's is `BadHandle`.
pub(crate) fn notice_host_fn(broker: Arc<Broker>, notices: RunNotices) -> HostFn {
    json_host_fn(move |json: String| {
        let broker = broker.clone();
        let notices = notices.clone();
        async move {
            let args: NoticeArgs = serde_json::from_str(&json)
                .map_err(|e| format!("BadHandle: bad ui_run_notice arguments: {e}"))?;
            let level = match (args.failed, args.level.as_deref()) {
                (true, _) => "error",
                (false, None) => "info",
                (false, Some(l @ ("info" | "warning" | "error"))) => l,
                (false, Some(_)) => return Err("invalid: level is info, warning or error".into()),
            };
            let task = broker
                .lease_task(&args.call)
                .ok_or("BadHandle: the call is not an extension run")?;
            let run = broker.runs().take_notice(&task)?;
            let message = notice_message(&args.message);
            notices.send(UiRunNotice {
                conversation_id: run.conversation,
                ext: run.ext,
                level: level.to_owned(),
                message: if args.failed {
                    format!("Failed: {message}")
                } else {
                    message
                },
            });
            Ok("{}".to_string())
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pseudo_tools_name_the_extension() {
        let tap = RunRequest::Action {
            ext: "acme".into(),
            slot: "status".into(),
            key: "k".into(),
            action: json!({}),
        };
        assert_eq!(tap.pseudo_tool(), "run:acme/action");
        let cmd = RunRequest::Command {
            ext: "acme".into(),
            command: "review".into(),
            args: "x".into(),
        };
        assert_eq!(cmd.pseudo_tool(), "run:acme/review");
        assert_eq!(cmd.to_wire("1.0.0")["version"], "1.0.0");
    }

    #[test]
    fn notices_are_capped_per_run() {
        let dir = tempfile::tempdir().unwrap();
        let policy = PolicyStore::open(&dir.path().join("policy.db")).unwrap();
        let routes = RunRoutes::new(policy.clone());
        let record = RunRecord {
            ext: "acme".into(),
            version: "1.0.0".into(),
            tool: "run:acme/action".into(),
            conversation: "2".into(),
            thread: "2".into(),
        };
        let token = routes.route(record, 0).unwrap();
        assert!(routes.bind(&token, "7", 1).unwrap().is_some());
        for _ in 0..MAX_RUN_NOTICES {
            assert_eq!(routes.take_notice("7").unwrap().ext, "acme");
        }
        assert!(routes
            .take_notice("7")
            .unwrap_err()
            .starts_with("LimitExceeded"));
        policy.with_tx(|tx| RunRoutes::end_in(tx, "7")).unwrap();
        assert!(routes.take_notice("7").is_err());
    }

    #[test]
    fn long_messages_are_cut() {
        let long = "x".repeat(MAX_NOTICE_CHARS + 10);
        let cut = notice_message(&long);
        assert_eq!(cut.chars().count(), MAX_NOTICE_CHARS);
        assert!(cut.ends_with('…'));
        assert_eq!(notice_message("a\u{202E}b"), "a\u{FFFD}b");
    }
}
