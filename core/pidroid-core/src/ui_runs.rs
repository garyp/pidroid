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
//! [`ROUTE_TTL_MS`] is gone. Both maps are in memory, like the broker's lease tokens: a new agent
//! starts with none.
//!
//! The run reports its failures and its `ctx.ui.notify` messages with the `ui_run_notice` host
//! function, which adds an Inbox notice naming the run's extension ([`NoticeKind::ExtensionMessage`]);
//! the extension is the route's, found from the call's lease, never the runtime's claim.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use crate::broker::Broker;
use crate::policy::{NoticeKind, PolicyStore};
use crate::runtime::{json_host_fn, HostFn};

/// How long a route waits for its runner task to bind it, in milliseconds.
pub const ROUTE_TTL_MS: u64 = 60_000;
/// Most notices one run adds (its `notify` messages and its failure together).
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
    /// `run:<ext>/action` or `run:<ext>/<command>`.
    pub tool: String,
    pub conversation: String,
}

/// The pending routes and the bound runs of one agent (module doc).
#[derive(Default)]
pub struct RunRoutes(Mutex<Routes>);

#[derive(Default)]
struct Routes {
    /// Route token → the route, until a task binds it or it expires.
    pending: HashMap<String, Pending>,
    /// Task id → its run, until the task ends.
    runs: HashMap<String, Run>,
}

struct Pending {
    record: RunRecord,
    expires_ms: u64,
}

struct Run {
    record: RunRecord,
    token: String,
    notices: u32,
}

impl RunRoutes {
    fn lock(&self) -> std::sync::MutexGuard<'_, Routes> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Records a route for a run of `tool` by extension `ext` in `conversation` at `now_ms` and
    /// returns its token (128 random bits, 32 hex digits). Routes past their time are dropped.
    pub fn route(
        &self,
        ext: &str,
        tool: &str,
        conversation: &str,
        now_ms: u64,
    ) -> Result<String, String> {
        let mut b = [0u8; 16];
        getrandom::fill(&mut b).map_err(|e| format!("no randomness for a route token: {e}"))?;
        let token: String = b.iter().map(|x| format!("{x:02x}")).collect();
        let mut routes = self.lock();
        routes.pending.retain(|_, p| p.expires_ms >= now_ms);
        routes.pending.insert(
            token.clone(),
            Pending {
                record: RunRecord {
                    ext: ext.to_owned(),
                    tool: tool.to_owned(),
                    conversation: conversation.to_owned(),
                },
                expires_ms: now_ms.saturating_add(ROUTE_TTL_MS),
            },
        );
        Ok(token)
    }

    /// Drops route `token` (the runtime did not start its run).
    pub fn forget_route(&self, token: &str) {
        self.lock().pending.remove(token);
    }

    /// Binds route `token` to task `task_id` and returns the run's record: a pending route not
    /// past its time, or the run this task already bound with this token (a rerun of its
    /// phase). `None` for anything else: an unknown, expired or used token, or a token another
    /// task bound.
    pub fn bind(&self, token: &str, task_id: &str, now_ms: u64) -> Option<RunRecord> {
        let mut routes = self.lock();
        if let Some(run) = routes.runs.get(task_id) {
            return (run.token == token).then(|| run.record.clone());
        }
        let pending = routes.pending.remove(token)?;
        if pending.expires_ms < now_ms {
            return None;
        }
        routes.runs.insert(
            task_id.to_owned(),
            Run {
                record: pending.record.clone(),
                token: token.to_owned(),
                notices: 0,
            },
        );
        Some(pending.record)
    }

    /// The run task `task_id` is bound to, if it is live.
    pub fn run(&self, task_id: &str) -> Option<RunRecord> {
        self.lock().runs.get(task_id).map(|r| r.record.clone())
    }

    /// Forgets the run of task `task_id` (it ended).
    pub fn end(&self, task_id: &str) {
        self.lock().runs.remove(task_id);
    }

    /// Counts one notice of task `task_id`'s run: its record while it has added fewer than
    /// [`MAX_RUN_NOTICES`], else (or for no run) `Err` with the reason.
    fn take_notice(&self, task_id: &str) -> Result<RunRecord, String> {
        let mut routes = self.lock();
        let run = routes
            .runs
            .get_mut(task_id)
            .ok_or("BadHandle: the call is not an extension run")?;
        if run.notices >= MAX_RUN_NOTICES {
            return Err(format!(
                "LimitExceeded: a run adds at most {MAX_RUN_NOTICES} notices"
            ));
        }
        run.notices += 1;
        Ok(run.record.clone())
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
/// lease token) reports a `ctx.ui.notify` message (`level` `info`, `warning` or `error`;
/// default `info`), or, with `failed`, why it ended. Adds an [`NoticeKind::ExtensionMessage`]
/// notice `{name, message, level, failed}` naming the run's extension, as Rust routed it. At
/// most [`MAX_RUN_NOTICES`] per run (`LimitExceeded` after); a call that is not a live run's is
/// `BadHandle`.
pub(crate) fn notice_host_fn(broker: Arc<Broker>, policy: Arc<PolicyStore>) -> HostFn {
    json_host_fn(move |json: String| {
        let broker = broker.clone();
        let policy = policy.clone();
        async move {
            let args: NoticeArgs = serde_json::from_str(&json)
                .map_err(|e| format!("BadHandle: bad ui_run_notice arguments: {e}"))?;
            let level = match args.level.as_deref() {
                None => "info",
                Some(l @ ("info" | "warning" | "error")) => l,
                Some(_) => return Err("invalid: level is info, warning or error".into()),
            };
            let task = broker
                .lease_task(&args.call)
                .ok_or("BadHandle: the call is not an extension run")?;
            let run = broker.runs().take_notice(&task)?;
            let detail = json!({
                "name": run.ext,
                "message": notice_message(&args.message),
                "level": level,
                "failed": args.failed,
            });
            policy
                .add_notice(NoticeKind::ExtensionMessage, detail)
                .map_err(|e| format!("SqlError: {e}"))?;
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
        let routes = RunRoutes::default();
        let token = routes.route("acme", "run:acme/action", "2", 0).unwrap();
        assert!(routes.bind(&token, "7", 1).is_some());
        for _ in 0..MAX_RUN_NOTICES {
            assert_eq!(routes.take_notice("7").unwrap().ext, "acme");
        }
        assert!(routes
            .take_notice("7")
            .unwrap_err()
            .starts_with("LimitExceeded"));
        routes.end("7");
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
