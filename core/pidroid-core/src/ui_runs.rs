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
//!
//! A run its gate refuses (its route expired, was lost with the process or does not match) has no
//! lease and no record, so the runtime reports it with `ui_run_refused`, and Rust words the
//! message. It names the extension only if it is a built-in or an installed one. A gate call that
//! fails, which can be a rerun's after the handler did some of its work, gets words that leave
//! open what ran. A process that
//! starts again can refuse a run before the UI watches, so such a message waits for a watcher.
//!
//! A run's dialog (`ctx.ui.custom` and the dialogs built on it) is stored as an ask
//! (`ui_custom_show`, [`RunRoutes::show_input`]; [`crate::asks`]) while the run sleeps on it, so it outlives
//! the agent and the process. A conversation shows one at a time, the oldest request first
//! ([`read_custom_input`]); the others queue behind it. Rust takes an answer only to the
//! dialog its conversation shows ([`RunRoutes::answer_input`]), stores it with the dialog, and ends the dialog once
//! the runtime has the answer, so an answer survives the process too. What a tool asked and the user did stays in the
//! chat, as an entry that the runtime stores with the answer ([`RunRoutes::exchange`]). A run's row, and
//! its dialogs, go when the run ends, and Rust aborts the runs of an extension that
//! is turned off or replaced, and a conversation's runs on Stop
//! ([`crate::agent::Agent::stop_turn`]).
//!
//! The runtime holds the commands each extension declares (`commands` of its extension object)
//! and reports the whole list whenever it changes (`ui_commands`, [`ExtCommands`]). The composer's `/` sheet
//! lists them in extension load order; a name that two or more extensions share is suffixed on
//! each of them in that order (`review:1`, `review:2`), and each listed command's id names its extension, so running
//! it (`App::run_command`) starts a command run of the extension that registered it.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use jiff::fmt::temporal::{DateTimeParser, DateTimePrinter};
use jiff::tz::TimeZone;
use rusqlite::{params, OpenFlags, OptionalExtension};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::sync::{broadcast, watch};

use crate::agent::DialogEnd;
use crate::asks::{self, Refusal};
use crate::broker::Broker;
use crate::exchange::{self, Exchange};
use crate::ext::ExtTools;
use crate::policy::{PolicyError, PolicyStore};
use crate::runtime::{json_host_fn, HostFn};
pub use crate::ui::api::types::{UiAsk, UiCommand, UiCustomInput, UiRunNotice};
use crate::ui_slots::SlotSurfaceIn;

/// How long a route waits for its runner task to bind it, in milliseconds.
pub const ROUTE_TTL_MS: u64 = 60_000;
/// Most `notify` messages one run sends. Its failure notice is not counted: it always goes, once,
/// and nothing follows it.
pub const MAX_RUN_NOTICES: u32 = 3;
/// Longest notice message kept, in characters; longer ones are cut and end with `…`.
pub const MAX_NOTICE_CHARS: usize = 300;
/// The prefix of a run's pseudo-tool name.
pub const RUN_TOOL_PREFIX: &str = "run:";
/// Longest dialog title kept, in characters; longer ones are cut and end with `…`.
pub const MAX_TITLE_CHARS: usize = 80;

/// Whose row of `ext_runs` this is: a dialog-showing tool call shares the table with extension
/// runs, and its gate, its sweeps and the run rows treat the two apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallKind {
    /// An extension run (a command or a tap), whose pseudo-tool starts [`RUN_TOOL_PREFIX`].
    Run,
    /// A tool call that shows a dialog. Its row is made when it first shows one and has no
    /// route token.
    Tool,
}

impl CallKind {
    fn of(tool: &str) -> Self {
        if tool.starts_with(RUN_TOOL_PREFIX) {
            Self::Run
        } else {
            Self::Tool
        }
    }
}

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
    /// Bumped on every change of a stored dialog (shown, answered, or gone with its run) and when
    /// a run starts or ends, which the app's run rows show.
    inputs: watch::Sender<u64>,
}

impl RunRecord {
    /// Whether this is an extension run's record or a tool call's.
    pub fn kind(&self) -> CallKind {
        CallKind::of(&self.tool)
    }
}

/// A stored run or dialog-showing tool call, as the boot sweep sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredRun {
    pub task_id: String,
    pub ext: String,
    pub version: String,
    pub conversation: String,
    pub kind: CallKind,
}

/// A dialog the user answered, whose run has not been told.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AnsweredInput {
    pub(crate) task_id: String,
    pub(crate) n: u32,
    pub(crate) ext: String,
    pub(crate) version: String,
    pub(crate) kind: CallKind,
    /// The tapped button's action; `None`: dismissed.
    pub(crate) action: Option<Value>,
    /// When the user answered.
    pub(crate) at_ms: i64,
    /// The device's time zone when the user answered.
    pub(crate) zone: TimeZone,
}

/// An answer as its ask stores it (`asks.answer_json`).
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredAnswer {
    action: Option<Value>,
    at_ms: i64,
    zone: String,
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
            inputs: watch::Sender::new(0),
        }
    }

    /// Ticks on every change of a stored dialog and when a run starts or ends (any
    /// conversation's).
    pub fn subscribe_inputs(&self) -> watch::Receiver<u64> {
        self.inputs.subscribe()
    }

    /// A stored dialog changed, or a run (perhaps with one) ended.
    pub(crate) fn inputs_changed(&self) {
        self.inputs.send_modify(|n| *n = n.wrapping_add(1));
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

    /// Drops every pending route whose record `drop` picks (its extension was turned off or
    /// replaced): a run started for it then finds no route at its gate and ends.
    pub(crate) fn forget_routes_where(&self, drop: impl Fn(&RunRecord) -> bool) {
        self.lock().retain(|_, p| !drop(&p.record));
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
        self.inputs_changed();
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

    /// The extension of the run or tool call stored under task `task_id`.
    pub(crate) fn ext_of(&self, task_id: &str) -> Result<Option<String>, PolicyError> {
        Ok(self.stored(task_id)?.map(|(r, _)| r.ext))
    }

    /// The extension run task `task_id` is bound to, if it is live; `None` for a tool call.
    pub fn run(&self, task_id: &str) -> Result<Option<RunRecord>, PolicyError> {
        Ok(self
            .stored(task_id)?
            .map(|(record, _)| record)
            .filter(|r| r.kind() == CallKind::Run))
    }

    /// Stores tool call `task_id`'s record, so it can show a dialog; a task that has a row
    /// keeps it. The empty token hash matches no route token.
    pub(crate) fn record_call(&self, task_id: &str, r: &RunRecord) -> Result<(), PolicyError> {
        self.policy.with_tx(|tx| {
            tx.execute(
                "INSERT OR IGNORE INTO ext_runs(task_id, ext, version, tool, conversation, \
                 thread, token_hash, notices, created_ms) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, '', 0, 0)",
                params![task_id, r.ext, r.version, r.tool, r.conversation, r.thread,],
            )?;
            Ok(())
        })
    }

    /// Forgets the run of task `task_id` (it ended) in `tx`, the caller's transaction; how many
    /// rows went (0 or 1). The caller ticks [`RunRoutes::inputs_changed`] when one did.
    pub(crate) fn end_in(
        tx: &rusqlite::Transaction<'_>,
        task_id: &str,
    ) -> Result<usize, PolicyError> {
        Ok(tx.execute("DELETE FROM ext_runs WHERE task_id = ?1", [task_id])?)
    }

    /// Every stored run and dialog-showing tool call.
    pub fn stored_runs(&self) -> Result<Vec<StoredRun>, PolicyError> {
        self.policy.with_tx(|tx| {
            let mut stmt =
                tx.prepare("SELECT task_id, ext, version, conversation, tool FROM ext_runs")?;
            let rows = stmt.query_map([], |r| {
                Ok(StoredRun {
                    task_id: r.get(0)?,
                    ext: r.get(1)?,
                    version: r.get(2)?,
                    conversation: r.get(3)?,
                    kind: CallKind::of(&r.get::<_, String>(4)?),
                })
            })?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })
    }

    /// Stores `surface` (checked as a slot entry is, [`crate::ui_slots::check_entry`]) with
    /// `title` as dialog `n` of task `task_id`'s run: its conversation's custom input once
    /// the dialogs requested before it are answered. Showing the dialog the run already shows
    /// again (a rerun of its phase) replaces it in its place; a new one joins the back of the
    /// queue. `Err` with the reason (`invalid: …`, `LimitExceeded: …`, `BadHandle: …`).
    pub(crate) fn show_input(
        &self,
        task_id: &str,
        n: u32,
        surface: &SlotSurfaceIn,
        title: Option<&str>,
        asker: Option<&str>,
        now_ms: u64,
    ) -> Result<(), String> {
        if n == 0 {
            return Err("invalid: dialogs are numbered from 1".into());
        }
        let (components, data) =
            crate::ui_slots::check_entry(surface).map_err(crate::agent::surface_error)?;
        let title = title.map(|t| cut(&crate::ext::proposal::clean(t.trim()), MAX_TITLE_CHARS));
        let stored = json!({
            "catalogId": surface.catalog_id,
            "components": components,
            "data": data,
            "title": title,
            "asker": asker,
        })
        .to_string();
        let shown = self
            .policy
            .with_tx(|tx| {
                let conversation: Option<String> = tx
                    .query_row(
                        "SELECT conversation FROM ext_runs WHERE task_id = ?1",
                        [task_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                let Some(conversation) = conversation else {
                    return Ok(false);
                };
                asks::asked(
                    tx,
                    asks::New {
                        kind: asks::Kind::Dialog,
                        id: &asks::dialog_id(task_id, n),
                        task: Some(task_id),
                        conversation: Some(&conversation),
                        created_ms: Some(i64::try_from(now_ms).unwrap_or(i64::MAX)),
                        surface: Some(&stored),
                    },
                )?;
                Ok(true)
            })
            .map_err(|e| format!("SqlError: {e}"))?;
        if !shown {
            return Err("BadHandle: the call has no dialogs".into());
        }
        self.inputs_changed();
        Ok(())
    }

    /// The numbers of the dialogs of task `task_id`, waiting or answered and not delivered.
    pub(crate) fn open_inputs(&self, task_id: &str) -> Result<Vec<u32>, PolicyError> {
        self.policy.with_tx(|tx| {
            let mut stmt = tx.prepare_cached(
                "SELECT id FROM asks WHERE task_id = ?1 AND kind = 'dialog' ORDER BY seq",
            )?;
            let ids = stmt
                .query_map([task_id], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(ids
                .iter()
                .filter_map(|id| Some(asks::parse_dialog_id(id)?.1))
                .collect())
        })
    }

    /// Whether dialog `n` of task `task_id`'s run is the one its conversation shows.
    pub fn is_shown(&self, task_id: &str, n: u32) -> Result<bool, PolicyError> {
        self.policy.with_tx(|tx| {
            let first: Option<String> = tx
                .query_row(
                    "SELECT id FROM asks WHERE kind = 'dialog' AND state = 'waiting' AND \
                     conversation = (SELECT conversation FROM ext_runs WHERE task_id = ?1) \
                     ORDER BY seq LIMIT 1",
                    [task_id],
                    |r| r.get(0),
                )
                .optional()?;
            Ok(first.is_some_and(|id| id == asks::dialog_id(task_id, n)))
        })
    }

    /// Whether `id` is a button of dialog `n` of task `task_id`'s run, as its surface is stored.
    pub(crate) fn has_button(&self, task_id: &str, n: u32, id: &str) -> Result<bool, PolicyError> {
        let surface: Option<String> = self.policy.with_tx(|tx| {
            Ok(tx
                .query_row(
                    "SELECT surface_json FROM asks WHERE kind = 'dialog' AND id = ?1",
                    [asks::dialog_id(task_id, n)],
                    |r| r.get(0),
                )
                .optional()?)
        })?;
        let Some(surface) = surface else {
            return Ok(false);
        };
        let surface = stored_json(&surface)?;
        let components = stored_json(surface["components"].as_str().unwrap_or_default())?;
        Ok(exchange::is_button(&components, id))
    }

    /// Stores the user's answer at `at_ms`, with the device in time zone `tz`, to dialog `n` of task `task_id`'s run: the tapped button's `action`, or
    /// `None` for a dismissal. Refused unless the dialog waits and is the one its conversation shows.
    ///
    /// The watchers are not told: the caller does once it knows whether the runtime took the answer, so that a
    /// refused one leaves the dialog on screen with what the user typed.
    pub(crate) fn answer_input(
        &self,
        task_id: &str,
        n: u32,
        action: Option<&Value>,
        at_ms: u64,
        tz: &TimeZone,
    ) -> Result<Result<(), Refusal>, PolicyError> {
        // Its IANA name, or the offset of a zone without one.
        let zone = DateTimePrinter::new()
            .time_zone_to_string(tz)
            .unwrap_or_else(|_| "UTC".to_owned());
        let answer = json!({"action": action, "atMs": at_ms, "zone": zone}).to_string();
        self.policy.with_tx(|tx| {
            asks::answered(
                tx,
                asks::Kind::Dialog,
                &asks::dialog_id(task_id, n),
                Some(&answer),
            )
        })
    }

    /// What the chat keeps of dialog `n` of task `task_id`, which ended as `end`: the question and what the user did.
    /// `None` unless a tool asked it in a conversation and the user answered or dismissed it.
    pub(crate) fn exchange(
        &self,
        task_id: &str,
        n: u32,
        end: &DialogEnd,
    ) -> Result<Option<Exchange>, PolicyError> {
        let (action, at_ms, tz) = match end {
            DialogEnd::Answered {
                action,
                at_ms,
                zone,
            } => (Some(action), *at_ms, zone.clone()),
            // No answer, so no time to tell.
            DialogEnd::Dismissed { at_ms } => (None, *at_ms, TimeZone::UTC),
            DialogEnd::Lost => return Ok(None),
        };
        let row: Option<(String, String, String)> = self.policy.with_tx(|tx| {
            Ok(tx
                .query_row(
                    "SELECT a.surface_json, r.ext, r.tool FROM asks a \
                     JOIN ext_runs r ON r.task_id = a.task_id \
                     WHERE a.kind = 'dialog' AND a.id = ?1 AND a.conversation IS NOT NULL",
                    [asks::dialog_id(task_id, n)],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?)
        })?;
        let Some((surface, ext, tool)) = row else {
            return Ok(None);
        };
        if CallKind::of(&tool) != CallKind::Tool {
            return Ok(None);
        }
        let stored = stored_json(&surface)?;
        exchange::read(&asker_of(&stored, &ext), &stored, action, at_ms, &tz)
            .map(Some)
            .map_err(|e| PolicyError::Corrupt(format!("a stored dialog: {e}")))
    }

    /// The answer to dialog `n` could not be delivered: it waits again, in its place.
    pub(crate) fn reopen_input(&self, task_id: &str, n: u32) -> Result<(), PolicyError> {
        self.change(|tx| asks::reopened(tx, asks::Kind::Dialog, &asks::dialog_id(task_id, n)))
    }

    /// Ends dialog `n` of task `task_id`'s run (the runtime has its answer); a later dialog of the run
    /// stays.
    pub(crate) fn end_input(&self, task_id: &str, n: u32) -> Result<(), PolicyError> {
        self.change(|tx| asks::ended(tx, asks::Kind::Dialog, &asks::dialog_id(task_id, n)))
    }

    /// Runs `f` in a transaction, and tells the watchers when it changed something.
    fn change(
        &self,
        f: impl FnOnce(&rusqlite::Transaction<'_>) -> Result<bool, PolicyError>,
    ) -> Result<(), PolicyError> {
        if self.policy.with_tx(f)? {
            self.inputs_changed();
        }
        Ok(())
    }

    /// The dialogs that were answered and whose run has not been told, oldest first.
    pub(crate) fn undelivered_inputs(&self) -> Result<Vec<AnsweredInput>, PolicyError> {
        let rows = self.policy.with_tx(|tx| {
            let mut stmt = tx.prepare_cached(
                "SELECT a.id, r.ext, r.version, r.tool, a.answer_json FROM asks a \
                 JOIN ext_runs r ON r.task_id = a.task_id \
                 WHERE a.kind = 'dialog' AND a.state = 'answered' ORDER BY a.seq",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                ))
            })?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })?;
        rows.into_iter()
            .map(|(id, ext, version, tool, answer)| {
                let (task, n) = asks::parse_dialog_id(&id)
                    .ok_or_else(|| PolicyError::Corrupt(format!("dialog id {id:?}")))?;
                let answer: StoredAnswer = serde_json::from_str(&answer)
                    .map_err(|_| PolicyError::Corrupt("a stored answer".into()))?;
                Ok(AnsweredInput {
                    task_id: task.to_owned(),
                    n,
                    ext,
                    version,
                    kind: CallKind::of(&tool),
                    action: answer.action,
                    at_ms: answer.at_ms,
                    zone: DateTimeParser::new()
                        .parse_time_zone(&answer.zone)
                        .unwrap_or(TimeZone::UTC),
                })
            })
            .collect()
    }

    /// Counts one notice of task `task_id`'s run: its record while it has sent fewer than
    /// [`MAX_RUN_NOTICES`] messages, else (or for no run) `Err` with the reason. A `failed`
    /// notice goes whatever the count, unless the run already sent one; it takes the count past
    /// the cap, so nothing follows it.
    fn take_notice(&self, task_id: &str, failed: bool) -> Result<RunRecord, String> {
        let after_failure = MAX_RUN_NOTICES + 1;
        let counted = self
            .policy
            .with_tx(|tx| {
                Ok(if failed {
                    tx.execute(
                        "UPDATE ext_runs SET notices = ?2 WHERE task_id = ?1 AND notices < ?2",
                        params![task_id, after_failure],
                    )?
                } else {
                    tx.execute(
                        "UPDATE ext_runs SET notices = notices + 1 WHERE task_id = ?1 AND notices < ?2",
                        params![task_id, MAX_RUN_NOTICES],
                    )?
                })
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

/// `text` cut to `max` characters, the last one `…` when it was longer.
pub(crate) fn cut(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max - 1).collect();
    out.push('…');
    out
}

/// A run's notice: `message` made card-safe, `Failed: ` before it when `failed`, the whole cut
/// to [`MAX_NOTICE_CHARS`] characters.
fn notice_message(message: &str, failed: bool) -> String {
    let cleaned = crate::ext::proposal::clean(message.trim());
    let text = if failed {
        format!("Failed: {cleaned}")
    } else {
        cleaned
    };
    cut(&text, MAX_NOTICE_CHARS)
}

/// The custom input `conversation` shows ([`UiCustomInput`]): the dialog requested first among
/// its runs' waiting ones. Read from the policy database at `policy_db` with a fresh read-only
/// connection, so it works while no agent runs; a missing file shows none.
pub fn read_custom_input(
    policy_db: &Path,
    conversation: &str,
) -> Result<Option<UiCustomInput>, PolicyError> {
    read_custom_input_answering(policy_db, conversation, &BTreeSet::new())
}

/// [`read_custom_input`], counting the dialogs `answering` names (ask ids) as waiting: those whose answer the runtime
/// is taking, which stay on screen until the outcome is known.
pub(crate) fn read_custom_input_answering(
    policy_db: &Path,
    conversation: &str,
    answering: &BTreeSet<String>,
) -> Result<Option<UiCustomInput>, PolicyError> {
    let Some(c) = open_read_only(policy_db)? else {
        return Ok(None);
    };
    let row: Option<(String, String, String, String)> = c
        .query_row(
            "SELECT a.id, r.ext, a.surface_json, r.tool FROM asks a \
             JOIN ext_runs r ON r.task_id = a.task_id \
             WHERE a.kind = 'dialog' AND (a.state = 'waiting' OR a.id IN (SELECT value FROM json_each(?2))) \
             AND a.conversation = ?1 ORDER BY a.seq LIMIT 1",
            [conversation, &json!(answering).to_string()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    row.map(|(id, ext, stored, tool)| stored_input(&id, ext, &stored, &tool))
        .transpose()
}

/// The JSON that `stored`, part of a dialog, holds.
fn stored_json(stored: &str) -> Result<Value, PolicyError> {
    serde_json::from_str(stored).map_err(|e| PolicyError::Corrupt(format!("a stored dialog: {e}")))
}

/// Who asks the stored dialog `stored` of `ext`'s run or tool call.
fn asker_of(stored: &Value, ext: &str) -> String {
    stored["asker"]
        .as_str()
        .map_or_else(|| extension_asker(ext), str::to_owned)
}

/// The dialog with ask id `id` that `stored` holds.
fn stored_input(
    id: &str,
    ext: String,
    stored: &str,
    tool: &str,
) -> Result<UiCustomInput, PolicyError> {
    let (run_id, n) = asks::parse_dialog_id(id)
        .ok_or_else(|| PolicyError::Corrupt(format!("dialog id {id:?}")))?;
    let v = stored_json(stored)?;
    let text = |k: &str| v[k].as_str().unwrap_or_default().to_owned();
    Ok(UiCustomInput {
        run_id: run_id.to_owned(),
        asker: asker_of(&v, &ext),
        ext,
        from_tool: CallKind::of(tool) == CallKind::Tool,
        n,
        catalog_id: text("catalogId"),
        components_json: text("components"),
        data_json: text("data"),
        title: v["title"].as_str().map(str::to_owned),
    })
}

/// The dialog each conversation shows now, as an ask, newest first, read as [`read_custom_input`] reads.
pub fn read_dialogs(policy_db: &Path) -> Result<Vec<UiAsk>, PolicyError> {
    read_dialogs_answering(policy_db, &BTreeSet::new())
}

/// [`read_dialogs`], counting `answering` as [`read_custom_input_answering`] does.
pub(crate) fn read_dialogs_answering(
    policy_db: &Path,
    answering: &BTreeSet<String>,
) -> Result<Vec<UiAsk>, PolicyError> {
    let Some(c) = open_read_only(policy_db)? else {
        return Ok(vec![]);
    };
    let mut stmt = c.prepare(
        "SELECT a.conversation, a.id, r.ext, a.surface_json, r.tool, a.created_ms FROM asks a \
         JOIN ext_runs r ON r.task_id = a.task_id \
         WHERE a.kind = 'dialog' AND (a.state = 'waiting' OR a.id IN (SELECT value FROM json_each(?1))) \
         ORDER BY a.conversation, a.seq",
    )?;
    let rows = stmt
        .query_map([json!(answering).to_string()], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, Option<i64>>(5)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut out: Vec<UiAsk> = Vec::new();
    for (conversation_id, id, ext, stored, tool, at_ms) in rows {
        if out
            .iter()
            .any(|a| a.conversation_id.as_ref() == Some(&conversation_id))
        {
            continue;
        }
        let dialog = stored_input(&id, ext, &stored, &tool)?;
        out.push(UiAsk {
            id,
            conversation_id: Some(conversation_id),
            at_ms,
            approval: None,
            dialog: Some(dialog),
            review: None,
        });
    }
    // A dialog with no time goes last.
    out.sort_by_key(|a| std::cmp::Reverse(a.at_ms));
    Ok(out)
}

/// The conversations with a dialog showing or queued ([`UiCustomInput`]), read as
/// [`read_custom_input`] reads: with a fresh read-only connection, so it works while no agent
/// runs. A missing file has none.
pub fn read_waiting_conversations(policy_db: &Path) -> Result<HashSet<String>, PolicyError> {
    let Some(c) = open_read_only(policy_db)? else {
        return Ok(HashSet::new());
    };
    let mut stmt = c.prepare(
        "SELECT DISTINCT conversation FROM asks WHERE kind = 'dialog' AND state = 'waiting'",
    )?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    Ok(rows.collect::<rusqlite::Result<HashSet<_>>>()?)
}

/// A read-only connection to the policy database at `policy_db`; `None` when it is missing, not
/// created yet, or still at a release's version (the store migrates it when it opens, before the agent runs),
/// `Corrupt` when it is another schema version.
fn open_read_only(policy_db: &Path) -> Result<Option<rusqlite::Connection>, PolicyError> {
    if !policy_db.exists() {
        return Ok(None);
    }
    let c = rusqlite::Connection::open_with_flags(
        policy_db,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    c.busy_timeout(std::time::Duration::from_secs(5))?;
    let version: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    match version {
        0
        | crate::policy::RELEASE_2_0_0
        | crate::policy::RELEASE_2_1_0
        | crate::policy::RELEASE_2_3_0
        | crate::policy::RELEASE_2_4_0
        | crate::policy::RELEASE_2_5_0 => Ok(None),
        crate::policy::SCHEMA_VERSION => Ok(Some(c)),
        v => Err(PolicyError::Corrupt(format!(
            "policy.db is version {v}, not {}",
            crate::policy::schema_version()
        ))),
    }
}

/// The transient messages of extension runs ([`UiRunNotice`]): one hub per app, shared by every
/// agent it starts ([`crate::agent::AgentConfig::run_notices`]), so a watcher keeps its stream
/// across agent restarts. A message sent while nothing subscribes is lost, except a refused run's
/// and one a watcher could not hand on ([`RunNotices::hand_back`]), which wait for the next.
#[derive(Clone)]
pub struct RunNotices {
    live: broadcast::Sender<UiRunNotice>,
    /// Messages kept for the next watcher. Locked around every subscribe and hold, so none falls
    /// between the two.
    held: Arc<Mutex<VecDeque<UiRunNotice>>>,
}

impl Default for RunNotices {
    fn default() -> Self {
        Self {
            live: broadcast::channel(RUN_NOTICE_BACKLOG).0,
            held: Arc::default(),
        }
    }
}

impl RunNotices {
    /// The messages sent from now on, after any held ones.
    pub fn subscribe(&self) -> broadcast::Receiver<UiRunNotice> {
        let mut held = self.held.lock().unwrap_or_else(|e| e.into_inner());
        let rx = self.live.subscribe();
        for notice in held.drain(..) {
            self.send(notice);
        }
        rx
    }

    fn send(&self, notice: UiRunNotice) {
        // No watcher: the message is dropped, as a snackbar nobody sees would be.
        let _ = self.live.send(notice);
    }

    /// Sends `notice`, or, with no watcher, keeps it for the next one.
    fn send_or_hold(&self, notice: UiRunNotice) {
        let mut held = self.held.lock().unwrap_or_else(|e| e.into_inner());
        if let Err(broadcast::error::SendError(notice)) = self.live.send(notice) {
            hold(&mut held, notice);
        }
    }

    /// A watcher received `notice` on `rx` and could not hand it on (its UI is gone). With no
    /// other watcher, which would have them, `notice` and all still queued on `rx` are held.
    /// `rx` is dropped before the lock goes, so no send or subscribe falls in between.
    pub(crate) fn hand_back(&self, notice: UiRunNotice, mut rx: broadcast::Receiver<UiRunNotice>) {
        let mut held = self.held.lock().unwrap_or_else(|e| e.into_inner());
        if self.live.receiver_count() > 1 {
            return;
        }
        hold(&mut held, notice);
        loop {
            match rx.try_recv() {
                Ok(notice) => hold(&mut held, notice),
                Err(broadcast::error::TryRecvError::Lagged(_)) => {}
                Err(_) => break,
            }
        }
        drop(rx);
    }
}

/// Keeps `notice` for the next watcher, the newest [`RUN_NOTICE_BACKLOG`] of them.
fn hold(held: &mut VecDeque<UiRunNotice>, notice: UiRunNotice) {
    if held.len() == RUN_NOTICE_BACKLOG {
        held.pop_front();
    }
    held.push_back(notice);
}

/// How many run messages a slow watcher may fall behind before it loses the oldest, and how many
/// are held while none watches.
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
/// show as a transient message. At most [`MAX_RUN_NOTICES`] messages per run (`LimitExceeded`
/// after), plus one failure, which the cap never drops; a call that is not a live run's is
/// `BadHandle`.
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
            let run = broker.runs().take_notice(&task, args.failed)?;
            notices.send(UiRunNotice {
                conversation_id: run.conversation,
                ext: run.ext,
                level: level.to_owned(),
                message: notice_message(&args.message, args.failed),
            });
            Ok("{}".to_string())
        }
    })
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RefusedArgs {
    conversation_id: String,
    ext: String,
    /// The gate call failed, so Rust gave no verdict.
    #[serde(default)]
    unanswered: bool,
}

/// The message for a run of `ext` in `conversation` whose gate did not let it go on. `known`:
/// whether `ext` is a built-in or an installed extension; any other name is not shown (`ext` is
/// then empty). `unanswered`: the gate call failed rather than refused the run, which may be a
/// rerun whose handler already acted, so the words do not say that nothing ran.
fn refused_notice(conversation: String, ext: String, known: bool, unanswered: bool) -> UiRunNotice {
    let ext = if known { ext } else { String::new() };
    let message = match (unanswered, known) {
        (false, true) => "Didn't run. Try again.",
        (false, false) => "An extension's action didn't run. Try again.",
        (true, true) => "May not have finished. Check before trying again.",
        (true, false) => "An extension's action may not have finished. Check before trying again.",
    };
    UiRunNotice {
        conversation_id: conversation,
        ext,
        level: "error".to_owned(),
        message: message.to_owned(),
    }
}

/// Host function `ui_run_refused` `{conversationId, ext, unanswered?}` -> `{}`: the gate of a run
/// of `ext` in that conversation refused it, or, `unanswered`, its call failed. Such a run has no
/// lease, so all are the runtime's claim: `known`
/// says whether `ext` may be named. Sends the message on `notices`, holding it until a watcher
/// takes it.
pub(crate) fn refused_host_fn(
    notices: RunNotices,
    known: impl Fn(&str) -> bool + Send + Sync + 'static,
) -> HostFn {
    let known = Arc::new(known);
    json_host_fn(move |json: String| {
        let notices = notices.clone();
        let known = known.clone();
        async move {
            let args: RefusedArgs = serde_json::from_str(&json)
                .map_err(|e| format!("BadHandle: bad ui_run_refused arguments: {e}"))?;
            if !crate::ui::conversation::valid_conversation_id(&args.conversation_id) {
                return Err("invalid: conversationId is not a conversation id".into());
            }
            let known = known(&args.ext);
            notices.send_or_hold(refused_notice(
                args.conversation_id,
                args.ext,
                known,
                args.unanswered,
            ));
            Ok("{}".to_string())
        }
    })
}

#[derive(serde::Deserialize)]
struct ShowArgs {
    call: String,
    n: u32,
    surface: ShowSurface,
    #[serde(default)]
    title: Option<String>,
    /// The installed extensions behind a tool call besides its tool's owner, as the runtime
    /// reports them (`asked-by.ts`).
    #[serde(default)]
    by: Vec<String>,
}

#[derive(serde::Deserialize)]
struct ShowSurface {
    #[serde(rename = "catalogId")]
    catalog_id: String,
    components: Value,
    #[serde(default)]
    data: Option<Value>,
}

/// Host function `ui_custom_show` `{call, n, surface: {catalogId, components, data?},
/// title?, by?}` -> `{}`: the run or tool call `call` (its lease token) shows `surface` as its dialog
/// `n`, in place of its conversation's composer ([`RunRoutes::show_input`]), and its task then
/// sleeps until the answer comes. Authorized as a slot surface is (`write /ui/surfaces`, for the
/// run's extension or the tool's owner). An unknown or ended token, or a call of no
/// conversation or of a tool no extension owns, is `BadHandle`; a bad surface `invalid` or
/// `LimitExceeded`.
/// `version_of` gives the version a tool call's row records: its installed extension's, or
/// none for a built-in.
pub(crate) fn custom_show_host_fn(
    broker: Arc<Broker>,
    tools: ExtTools,
    version_of: impl Fn(&str) -> String + Send + Sync + 'static,
) -> HostFn {
    let version_of = Arc::new(version_of);
    json_host_fn(move |json: String| {
        let broker = broker.clone();
        let tools = tools.clone();
        let version_of = version_of.clone();
        async move {
            let args: ShowArgs = serde_json::from_str(&json)
                .map_err(|e| format!("BadHandle: bad ui_custom_show arguments: {e}"))?;
            const UNKNOWN: &str = "BadHandle: no such extension run or tool call";
            let call = broker.lease_call(&args.call).ok_or(UNKNOWN)?;
            let task = call.task;
            let run = broker
                .runs()
                .run(&task)
                .map_err(|e| format!("SqlError: {e}"))?;
            // A tool call's row is made here, the first time it shows a dialog.
            let (run, of_tool) = match run {
                Some(run) => (run, false),
                None => {
                    let ext = tools.owner(&call.tool).ok_or(UNKNOWN)?;
                    let conversation = call.conversation.ok_or(UNKNOWN)?;
                    let record = RunRecord {
                        version: version_of(&ext),
                        ext,
                        tool: call.tool,
                        thread: call.thread.unwrap_or_else(|| conversation.clone()),
                        conversation,
                    };
                    if record.kind() != CallKind::Tool {
                        return Err(UNKNOWN.to_string());
                    }
                    (record, true)
                }
            };
            broker
                .ask_until(
                    &crate::broker::Request::surface(),
                    Some(&run.ext),
                    Some(&args.call),
                    None,
                    None,
                )
                .await
                .map_err(|e| e.to_string())?;
            let surface = SlotSurfaceIn {
                catalog_id: args.surface.catalog_id,
                components: args.surface.components,
                data: args.surface.data.unwrap_or_else(|| json!({})),
            };
            if of_tool {
                broker
                    .runs()
                    .record_call(&task, &run)
                    .map_err(|e| format!("SqlError: {e}"))?;
            }
            let asker = header_asker(&run, &args.by);
            broker.runs().show_input(
                &task,
                args.n,
                &surface,
                args.title.as_deref(),
                Some(&asker),
                broker.clock().now_ms(),
            )?;
            // Stop may have ended the call while this waited: its row and dialog go with it.
            if broker.lease_call(&args.call).is_none() {
                broker
                    .cancel_task(&task)
                    .map_err(|e| format!("SqlError: {e}"))?;
            }
            Ok("{}".to_string())
        }
    })
}

/// Who the header of a dialog of `run` says asks. A tool call is the assistant asking: each
/// installed extension behind it is named beside it, the owner of its tool and those in `by`,
/// and a built-in is part of the assistant. A command's or tap's dialog is the extension's own
/// ([`extension_asker`]).
fn header_asker(run: &RunRecord, by: &[String]) -> String {
    if run.kind() != CallKind::Tool {
        return extension_asker(&run.ext);
    }
    let derived = crate::jsbuild::derived::current();
    let named: BTreeSet<&String> = by
        .iter()
        .chain([&run.ext])
        .filter(|e| crate::ext::manifest::is_name(e) && !derived.builtins.contains_key(*e))
        .collect();
    if named.is_empty() {
        return "Assistant".to_string();
    }
    let named: Vec<String> = named.into_iter().map(|e| extension_asker(e)).collect();
    format!("Assistant ({})", named.join(", "))
}

/// Extension `ext` as the one asking. The word `extension` keeps a name such as `pidroid` or
/// `assistant` from reading as the app or the assistant.
fn extension_asker(ext: &str) -> String {
    format!("{ext} extension")
}

/// Why [`crate::app::App::run_command`] refuses a command the list does not hold (its
/// extension was turned off, or no longer registers it).
pub const NO_COMMAND: &str = "That command is not available any more";

/// Longest text [`crate::app::App::run_command`] passes to a command, in bytes.
pub const MAX_COMMAND_ARGS: usize = 64 * 1024;

/// Most commands the runtime may report.
pub const MAX_COMMANDS: usize = 256;
/// Longest command description kept, in characters; longer ones are cut and end with `…`.
pub const MAX_COMMAND_DESCRIPTION_CHARS: usize = 200;

/// A command as the runtime reported it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ReportedCommand {
    pub ext: String,
    pub name: String,
    pub description: String,
}

/// The commands the runtime's extensions registered, as it last reported them (`ui_commands`):
/// one list per app, shared by every agent it starts ([`crate::agent::AgentConfig::ext_commands`]),
/// so the `/` sheet lists them while the agent is suspended and, stored in a file with the
/// extensions' load order ([`ExtCommands::stored`]), before it first boots. A new runtime keeps
/// the list until it reports its own or finishes booting with none. Which extension a command
/// belongs to is the runtime's report, advisory as the tool table is ([`crate::ext::ExtTools`]);
/// a command run's own extension is Rust's route record.
#[derive(Clone, Default)]
pub struct ExtCommands(Arc<Mutex<CommandList>>);

/// Called after the list changes.
type OnChange = Arc<dyn Fn() + Send + Sync>;

#[derive(Default)]
struct CommandList {
    commands: Vec<ReportedCommand>,
    /// The load order of the last boot.
    order: Vec<String>,
    /// A runtime is booting: its extensions are still loading.
    booting: bool,
    /// What the booting runtime has reported so far. Until it has booted, `commands` also
    /// keeps an earlier runtime's for the extensions it has not reported.
    reported: Option<Vec<ReportedCommand>>,
    path: Option<PathBuf>,
    on_change: Option<OnChange>,
}

/// What [`ExtCommands::stored`] keeps.
#[derive(Default, serde::Serialize, serde::Deserialize)]
struct StoredCommands {
    commands: Vec<ReportedCommand>,
    order: Vec<String>,
}

impl CommandList {
    /// Best effort: a list that is not stored is only missing until the next boot.
    fn save(&self) {
        let Some(path) = &self.path else { return };
        let stored = StoredCommands {
            commands: self.commands.clone(),
            order: self.order.clone(),
        };
        let written = serde_json::to_vec(&stored)
            .map_err(std::io::Error::from)
            .and_then(|json| {
                let temp = path.with_extension("tmp");
                std::fs::write(&temp, json)?;
                std::fs::rename(&temp, path)
            });
        if let Err(e) = written {
            log::warn!(target: "pidroid::ui", "storing the extension commands: {e}");
        }
    }
}

impl ExtCommands {
    /// The list stored in file `path`, which later changes are written to. A missing or
    /// unreadable file holds none.
    pub fn stored(path: PathBuf) -> Self {
        let stored: StoredCommands = std::fs::read(&path)
            .ok()
            .and_then(|json| serde_json::from_slice(&json).ok())
            .unwrap_or_default();
        Self(Arc::new(Mutex::new(CommandList {
            commands: stored.commands,
            order: stored.order,
            booting: false,
            reported: None,
            path: Some(path),
            on_change: None,
        })))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, CommandList> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Has `changed` called after each change of the listed commands or of the load order a
    /// boot reports. It runs on the thread
    /// that made the change, outside the list's lock.
    pub fn on_change(&self, changed: impl Fn() + Send + Sync + 'static) {
        self.lock().on_change = Some(Arc::new(changed));
    }

    /// Releases `list`, and tells the listener if `changed`.
    fn release(list: std::sync::MutexGuard<'_, CommandList>, changed: bool) {
        let on_change = changed.then(|| list.on_change.clone());
        drop(list);
        if let Some(changed) = on_change.flatten() {
            changed();
        }
    }

    /// A new runtime boots: it reports its own list as its extensions load.
    pub fn booting(&self) {
        let mut list = self.lock();
        list.booting = true;
        list.reported = None;
    }

    /// Whether a runtime is between [`ExtCommands::booting`] and [`ExtCommands::booted`].
    pub fn is_booting(&self) -> bool {
        self.lock().booting
    }

    /// The runtime finished loading its extensions, in `load_order`. One that reported no list
    /// has no commands.
    pub fn booted(&self, load_order: Vec<String>) {
        let mut list = self.lock();
        let before = list.commands.clone();
        list.booting = false;
        list.commands = list.reported.take().unwrap_or_default();
        // The labels' `:n` suffixes follow the order.
        let reordered = list.order != load_order;
        list.order = load_order;
        list.save();
        let changed = reordered || list.commands != before;
        Self::release(list, changed);
    }

    /// The load order of the last boot, empty before the first one.
    pub fn load_order(&self) -> Vec<String> {
        self.lock().order.clone()
    }

    /// Replaces the list with `commands`, the runtime's whole report, checked: every name
    /// matches `^[a-z][a-z0-9-]{0,31}$` and every extension name `^[a-z0-9-]{1,64}$`, at most
    /// [`MAX_COMMANDS`], an extension's name once each; descriptions are made card-safe and cut
    /// to [`MAX_COMMAND_DESCRIPTION_CHARS`]. A bad report changes nothing (`invalid: …`).
    pub fn replace(&self, commands: Vec<ReportedCommand>) -> Result<(), String> {
        if commands.len() > MAX_COMMANDS {
            return Err(format!("invalid: at most {MAX_COMMANDS} commands"));
        }
        let mut seen = std::collections::HashSet::new();
        let mut checked = Vec::with_capacity(commands.len());
        for c in commands {
            if !valid_command_name(&c.name) {
                return Err(format!("invalid: bad command name {:?}", c.name));
            }
            if !valid_ext_name(&c.ext) {
                return Err(format!("invalid: bad extension name {:?}", c.ext));
            }
            if !seen.insert((c.ext.clone(), c.name.clone())) {
                return Err(format!("invalid: {}/{} is listed twice", c.ext, c.name));
            }
            let description = cut(
                &crate::ext::proposal::clean(c.description.trim()),
                MAX_COMMAND_DESCRIPTION_CHARS,
            );
            checked.push(ReportedCommand { description, ..c });
        }
        let mut list = self.lock();
        let before = list.commands.clone();
        for c in &checked {
            if !list.order.contains(&c.ext) {
                list.order.push(c.ext.clone());
            }
        }
        if list.booting {
            list.commands
                .retain(|old| !checked.iter().any(|c| c.ext == old.ext));
            list.commands.extend(checked.iter().cloned());
            list.reported = Some(checked);
        } else {
            list.commands = checked;
        }
        list.save();
        let changed = list.commands != before;
        Self::release(list, changed);
        Ok(())
    }

    /// The commands of the extensions in `load_order` (others are not loaded), in that order
    /// and, within an extension, in the order it registered them. A name only one of them
    /// registers is labelled `/<name>`; a name two or more register is labelled `/<name>:<n>` on
    /// every one, `n` counting from 1 in that order, as Pi numbers clashing commands
    /// (spec docs/superpowers/specs/2026-12-17-pidroid-v2-phase8-extension-surfaces-design.md
    /// §5.6). The id is `<ext>/<name>`.
    pub fn list(&self, load_order: &[String]) -> Vec<UiCommand> {
        let commands = self.lock().commands.clone();
        let listed: Vec<&ReportedCommand> = load_order
            .iter()
            .flat_map(|ext| commands.iter().filter(move |c| &c.ext == ext))
            .collect();
        let mut total: HashMap<&str, usize> = HashMap::new();
        for c in &listed {
            *total.entry(c.name.as_str()).or_default() += 1;
        }
        let mut out = Vec::new();
        let mut uses: HashMap<&str, usize> = HashMap::new();
        for c in listed {
            let n = uses.entry(c.name.as_str()).or_default();
            *n += 1;
            let label = if total[c.name.as_str()] == 1 {
                format!("/{}", c.name)
            } else {
                format!("/{}:{n}", c.name)
            };
            out.push(UiCommand {
                id: format!("{}/{}", c.ext, c.name),
                label,
                description: c.description.clone(),
                ext: c.ext.clone(),
            });
        }
        out
    }

    /// The extension and command name of listed command `id` (`<ext>/<name>`), if the list holds
    /// it for an extension in `load_order`.
    pub fn find(&self, id: &str, load_order: &[String]) -> Option<(String, String)> {
        let (ext, name) = id.split_once('/')?;
        let listed = load_order.iter().any(|e| e == ext)
            && self
                .lock()
                .commands
                .iter()
                .any(|c| c.ext == ext && c.name == name);
        listed.then(|| (ext.to_owned(), name.to_owned()))
    }
}

/// A command name: a lowercase letter, then up to 31 of `a-z`, `0-9` and `-`.
fn valid_command_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && name.len() <= 32
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// An extension name: 1-64 of `a-z`, `0-9` and `-`.
fn valid_ext_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

#[derive(serde::Deserialize)]
struct CommandsArgs {
    commands: Vec<ReportedCommand>,
}

/// Host function `ui_commands` `{commands: [{ext, name, description}]}` -> `{}`: the runtime's
/// whole list of registered commands, which replaces the one before ([`ExtCommands::replace`]).
pub(crate) fn commands_host_fn(commands: ExtCommands) -> HostFn {
    json_host_fn(move |json: String| {
        let commands = commands.clone();
        async move {
            let args: CommandsArgs = serde_json::from_str(&json)
                .map_err(|e| format!("invalid: bad ui_commands arguments: {e}"))?;
            commands.replace(args.commands)?;
            Ok("{}".to_string())
        }
    })
}

/// The task ids of `conversation`'s live extension runs, read from the policy database at
/// `policy_db` with a fresh read-only connection, as [`read_custom_input`] reads; a missing file
/// has none.
pub fn read_live_runs(policy_db: &Path, conversation: &str) -> Result<Vec<String>, PolicyError> {
    let Some(c) = open_read_only(policy_db)? else {
        return Ok(vec![]);
    };
    let mut stmt = c.prepare(
        "SELECT task_id, tool FROM ext_runs WHERE conversation = ?1 ORDER BY created_ms",
    )?;
    let rows = stmt
        .query_map([conversation], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?
        .filter(|row| !matches!(row, Ok((_, tool)) if CallKind::of(tool) != CallKind::Run))
        .map(|row| row.map(|(task_id, _)| task_id));
    Ok(rows.collect::<rusqlite::Result<Vec<String>>>()?)
}

/// The task ids of `conversation`'s tool calls that wait on a dialog, shown or queued behind
/// another, oldest request first, read as [`read_custom_input`] reads.
pub fn read_asking_tasks(policy_db: &Path, conversation: &str) -> Result<Vec<String>, PolicyError> {
    let Some(c) = open_read_only(policy_db)? else {
        return Ok(vec![]);
    };
    let mut stmt = c.prepare(
        "SELECT a.task_id, r.tool FROM asks a JOIN ext_runs r ON r.task_id = a.task_id \
         WHERE a.kind = 'dialog' AND a.state = 'waiting' AND a.conversation = ?1 ORDER BY a.seq",
    )?;
    let rows = stmt
        .query_map([conversation], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?
        .filter(|row| !matches!(row, Ok((_, tool)) if CallKind::of(tool) != CallKind::Tool))
        .map(|row| row.map(|(task_id, _)| task_id));
    Ok(rows.collect::<rusqlite::Result<Vec<String>>>()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A command's or tap's dialog never shows a bare extension name, which could read as the
    /// assistant or the app.
    #[test]
    fn a_command_or_tap_dialog_is_asked_by_the_named_extension() {
        for ext in ["quiz", "pidroid", "assistant", "status-line"] {
            for what in ["action", "go"] {
                let run = RunRecord {
                    ext: ext.into(),
                    version: "1.0.0".into(),
                    tool: format!("{RUN_TOOL_PREFIX}{ext}/{what}"),
                    conversation: "1".into(),
                    thread: "1".into(),
                };
                assert_eq!(header_asker(&run, &[]), format!("{ext} extension"));
            }
        }
    }

    /// A stored dialog without an `asker` (a released build's) is not headed by a bare name.
    #[test]
    fn a_stored_dialog_without_an_asker_names_the_extension_as_one() {
        let stored = r#"{"asker":null}"#;
        let input = stored_input("7:1", "pidroid".into(), stored, "run:pidroid/go")
            .expect("a stored dialog");
        assert_eq!(input.asker, "pidroid extension");
    }

    fn message(n: usize) -> UiRunNotice {
        refused_notice("2".into(), format!("ext{n}"), true, false)
    }

    fn drained(rx: &mut broadcast::Receiver<UiRunNotice>) -> Vec<UiRunNotice> {
        std::iter::from_fn(|| rx.try_recv().ok()).collect()
    }

    #[test]
    fn a_held_message_goes_once_to_the_next_watcher() {
        let notices = RunNotices::default();
        for n in 0..=RUN_NOTICE_BACKLOG {
            notices.send_or_hold(message(n));
        }
        // The newest are kept.
        let got = drained(&mut notices.subscribe());
        assert_eq!(got.len(), RUN_NOTICE_BACKLOG);
        assert_eq!(got[0], message(1));
        assert!(drained(&mut notices.subscribe()).is_empty());
    }

    /// A watcher whose UI is gone still subscribes until a message reaches it.
    #[test]
    fn an_undelivered_message_is_held_unless_another_watcher_has_it() {
        let notices = RunNotices::default();
        let mut gone = notices.subscribe();
        notices.send_or_hold(message(1));
        notices.send_or_hold(message(2));
        notices.hand_back(gone.try_recv().unwrap(), gone);
        assert_eq!(drained(&mut notices.subscribe()), [message(1), message(2)]);

        let mut gone = notices.subscribe();
        let mut live = notices.subscribe();
        notices.send_or_hold(message(3));
        notices.hand_back(gone.try_recv().unwrap(), gone);
        assert_eq!(drained(&mut live), [message(3)]);
        assert!(drained(&mut notices.subscribe()).is_empty());
    }

    /// A watcher that fell behind still hands back the newest.
    #[test]
    fn a_lagged_watcher_hands_back_what_is_still_queued() {
        let notices = RunNotices::default();
        let mut gone = notices.subscribe();
        notices.send_or_hold(message(0));
        let first = gone.try_recv().unwrap();
        for n in 1..=RUN_NOTICE_BACKLOG + 1 {
            notices.send_or_hold(message(n));
        }
        notices.hand_back(first, gone);
        let got = drained(&mut notices.subscribe());
        assert_eq!(got.last(), Some(&message(RUN_NOTICE_BACKLOG + 1)));
        assert_eq!(got.len(), RUN_NOTICE_BACKLOG);
    }

    /// A name Rust does not know is not shown.
    #[test]
    fn refused_notice_names_only_a_known_extension() {
        let named = refused_notice("2".into(), "acme".into(), true, false);
        assert_eq!(
            (named.ext.as_str(), named.message.as_str()),
            ("acme", "Didn't run. Try again.")
        );
        let unnamed = refused_notice("2".into(), "not one".into(), false, false);
        assert_eq!(unnamed.ext, "");
        assert_eq!(
            unnamed.message,
            "An extension's action didn't run. Try again."
        );
        // A failed gate call claims neither way.
        let named = refused_notice("2".into(), "acme".into(), true, true);
        assert_eq!(
            (named.ext.as_str(), named.message.as_str()),
            ("acme", "May not have finished. Check before trying again.")
        );
        let unnamed = refused_notice("2".into(), "not one".into(), false, true);
        assert_eq!(unnamed.ext, "");
        assert_eq!(
            unnamed.message,
            "An extension's action may not have finished. Check before trying again."
        );
    }

    /// 2.0.0's `policy.db` (the release fixture's) has no runs until the store migrates it.
    #[test]
    fn release_2_0_0_policy_db_has_no_runs() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("policy.db");
        std::fs::copy(
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/datadir-2.0.0/data/policy/policy.db"
            ),
            &db,
        )
        .unwrap();
        assert_eq!(read_custom_input(&db, "c1").unwrap(), None);
        assert!(read_waiting_conversations(&db).unwrap().is_empty());
        assert!(read_live_runs(&db, "c1").unwrap().is_empty());
    }

    fn reported(ext: &str, name: &str) -> ReportedCommand {
        ReportedCommand {
            ext: ext.into(),
            name: name.into(),
            description: format!("{ext}'s {name}"),
        }
    }

    #[test]
    fn command_reports_are_checked() {
        let commands = ExtCommands::default();
        for bad in ["", "Review", "9x", "a_b", &"x".repeat(33)] {
            assert!(
                commands.replace(vec![reported("acme", bad)]).is_err(),
                "{bad}"
            );
        }
        assert!(commands.replace(vec![reported("Acme", "x")]).is_err());
        assert!(commands
            .replace(vec![reported("acme", "x"), reported("acme", "x")])
            .is_err());
        let long = ReportedCommand {
            description: format!(" {}\u{202E} ", "d".repeat(300)),
            ..reported("acme", "x")
        };
        commands.replace(vec![long]).unwrap();
        let listed = commands.list(&["acme".into()]);
        assert_eq!(
            listed[0].description.chars().count(),
            MAX_COMMAND_DESCRIPTION_CHARS
        );
        // A bad report keeps the list it found.
        assert!(commands.replace(vec![reported("acme", "Bad")]).is_err());
        assert_eq!(commands.list(&["acme".into()]).len(), 1);
    }

    /// A name one extension registers stays bare; a name two or more register is suffixed on
    /// every one of them, `:1` up, in extension load order (Pi's numbering).
    #[test]
    fn clashing_names_are_all_suffixed_in_load_order() {
        let commands = ExtCommands::default();
        commands
            .replace(vec![
                reported("beta", "review"),
                reported("alpha", "review"),
                reported("alpha", "plan"),
                reported("gamma", "review"),
                reported("off", "plan"),
            ])
            .unwrap();
        let order: Vec<String> = ["gamma", "alpha", "beta"].map(String::from).into();
        let labels: Vec<(String, String)> = commands
            .list(&order)
            .into_iter()
            .map(|c| (c.id, c.label))
            .collect();
        let want = [
            ("gamma/review", "/review:1"),
            ("alpha/review", "/review:2"),
            ("alpha/plan", "/plan"),
            ("beta/review", "/review:3"),
        ]
        .map(|(a, b)| (a.to_owned(), b.to_owned()));
        assert_eq!(labels, want);
    }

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
            assert_eq!(routes.take_notice("7", false).unwrap().ext, "acme");
        }
        assert!(routes
            .take_notice("7", false)
            .unwrap_err()
            .starts_with("LimitExceeded"));
        // The run's failure is not counted against the cap: it always goes, once.
        assert_eq!(routes.take_notice("7", true).unwrap().ext, "acme");
        assert!(routes
            .take_notice("7", true)
            .unwrap_err()
            .starts_with("LimitExceeded"));
        assert!(routes.take_notice("7", false).is_err());
        // A failure with no message before it goes too, and nothing follows it.
        bound(&routes, "8", "2");
        assert_eq!(routes.take_notice("8", true).unwrap().ext, "acme");
        assert!(routes.take_notice("8", false).is_err());
        assert!(routes.take_notice("8", true).is_err());
        policy.with_tx(|tx| RunRoutes::end_in(tx, "7")).unwrap();
        assert!(routes.take_notice("7", true).is_err());
    }

    #[test]
    fn long_messages_are_cut() {
        let long = "x".repeat(MAX_NOTICE_CHARS + 10);
        let cut = notice_message(&long, false);
        assert_eq!(cut.chars().count(), MAX_NOTICE_CHARS);
        assert!(cut.ends_with('…'));
        assert_eq!(notice_message("a\u{202E}b", false), "a\u{FFFD}b");
        // A failure's prefix counts toward the cut.
        let failed = notice_message(&long, true);
        assert_eq!(failed.chars().count(), MAX_NOTICE_CHARS);
        assert!(failed.starts_with("Failed: x"));
        assert_eq!(notice_message("kaput", true), "Failed: kaput");
    }

    fn surface(text: &str) -> SlotSurfaceIn {
        SlotSurfaceIn {
            catalog_id: crate::ui_slots::PIDROID_APP_CATALOG.into(),
            components: json!([{"id": "root", "component": "Text", "text": text}]),
            data: json!({}),
        }
    }

    /// Binds a route of `ext` in conversation `conversation` to task `task`.
    fn bound(routes: &RunRoutes, task: &str, conversation: &str) {
        let record = RunRecord {
            ext: "acme".into(),
            version: "1.0.0".into(),
            tool: "run:acme/action".into(),
            conversation: conversation.into(),
            thread: conversation.into(),
        };
        let token = routes.route(record, 0).unwrap();
        assert!(routes.bind(&token, task, 1).unwrap().is_some());
    }

    #[test]
    fn a_tool_call_shows_a_dialog_without_being_a_run() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("policy.db");
        let routes = RunRoutes::new(PolicyStore::open(&db).unwrap());
        let record = RunRecord {
            ext: "ask-user".into(),
            version: String::new(),
            tool: "ask_user".into(),
            conversation: "2".into(),
            thread: "2".into(),
        };
        assert_eq!(record.kind(), CallKind::Tool);
        routes.record_call("5", &record).unwrap();
        routes
            .show_input("5", 1, &surface("q"), None, None, 0)
            .unwrap();
        let shown = read_custom_input(&db, "2").unwrap().unwrap();
        assert_eq!(
            (shown.run_id.as_str(), shown.ext.as_str()),
            ("5", "ask-user")
        );
        // Recorded and shown again (the call ran again), it is one dialog in its place.
        routes.record_call("5", &record).unwrap();
        routes
            .show_input("5", 1, &surface("q"), None, None, 0)
            .unwrap();
        assert_eq!(routes.open_inputs("5").unwrap(), [1]);
        assert_eq!(routes.stored_runs().unwrap().len(), 1);
        assert_eq!(routes.stored_runs().unwrap()[0].kind, CallKind::Tool);
        // It is no run: the call's next gate finds none, the run rows skip it, and no token
        // binds it.
        assert_eq!(routes.run("5").unwrap(), None);
        assert!(read_live_runs(&db, "2").unwrap().is_empty());
        assert_eq!(routes.bind("", "5", 0).unwrap(), None);
    }

    #[test]
    fn the_answer_is_stored_with_its_time() {
        for (action, at_ms) in [
            (Some(json!({"name": "ok", "context": {}})), 5_u64),
            (None, 6),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let db = dir.path().join("policy.db");
            let routes = RunRoutes::new(PolicyStore::open(&db).unwrap());
            bound(&routes, "7", "2");
            routes
                .show_input("7", 1, &surface("a"), None, None, 0)
                .unwrap();
            routes
                .answer_input(
                    "7",
                    1,
                    action.as_ref(),
                    at_ms,
                    &TimeZone::get("Europe/Berlin").unwrap(),
                )
                .unwrap()
                .unwrap();
            let stored: String = rusqlite::Connection::open(&db)
                .unwrap()
                .query_row("SELECT answer_json FROM asks", [], |r| r.get(0))
                .unwrap();
            assert_eq!(
                serde_json::from_str::<Value>(&stored).unwrap(),
                json!({"action": action, "atMs": at_ms, "zone": "Europe/Berlin"})
            );
            let waiting = routes.undelivered_inputs().unwrap();
            assert_eq!(waiting.len(), 1);
            assert_eq!(waiting[0].action, action);
            assert_eq!(waiting[0].at_ms, i64::try_from(at_ms).unwrap());
            assert_eq!(waiting[0].zone.iana_name(), Some("Europe/Berlin"));
        }
    }

    /// A zone without a name, as a fixed offset has none, is kept too.
    #[test]
    fn the_answer_keeps_an_offset_zone() {
        let dir = tempfile::tempdir().unwrap();
        let routes = RunRoutes::new(PolicyStore::open(&dir.path().join("policy.db")).unwrap());
        bound(&routes, "7", "2");
        routes
            .show_input("7", 1, &surface("a"), None, None, 0)
            .unwrap();
        let zone = TimeZone::fixed(jiff::tz::offset(-7));
        routes
            .answer_input("7", 1, None, 5, &zone)
            .unwrap()
            .unwrap();
        assert_eq!(routes.undelivered_inputs().unwrap()[0].zone, zone);
    }

    #[test]
    fn dialogs_queue_per_conversation() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("policy.db");
        let policy = PolicyStore::open(&db).unwrap();
        let routes = RunRoutes::new(policy);
        for (task, conv) in [("7", "2"), ("8", "2"), ("9", "3")] {
            bound(&routes, task, conv);
        }
        assert_eq!(read_custom_input(&db, "2").unwrap(), None);
        routes
            .show_input("7", 1, &surface("a"), Some(" Pick\u{202E} "), None, 0)
            .unwrap();
        routes
            .show_input("8", 1, &surface("b"), None, None, 0)
            .unwrap();
        routes
            .show_input("9", 1, &surface("c"), None, None, 0)
            .unwrap();
        let shown = read_custom_input(&db, "2").unwrap().unwrap();
        assert_eq!((shown.run_id.as_str(), shown.n), ("7", 1));
        assert_eq!(shown.title.as_deref(), Some("Pick\u{FFFD}"));
        assert!(shown.components_json.contains("\"a\""));
        assert!(routes.is_shown("7", 1).unwrap());
        assert!(!routes.is_shown("8", 1).unwrap());
        assert!(!routes.is_shown("7", 2).unwrap());
        // Another conversation has its own.
        assert!(routes.is_shown("9", 1).unwrap());
        // Shown again (a rerun), it keeps its place.
        routes
            .show_input("7", 1, &surface("a2"), None, None, 0)
            .unwrap();
        assert_eq!(read_custom_input(&db, "2").unwrap().unwrap().run_id, "7");
        // Answered, the next request shows; the run's next dialog queues behind it.
        routes.end_input("7", 1).unwrap();
        routes
            .show_input("7", 2, &surface("a3"), None, None, 0)
            .unwrap();
        assert_eq!(read_custom_input(&db, "2").unwrap().unwrap().run_id, "8");
        routes.end_input("8", 1).unwrap();
        let next = read_custom_input(&db, "2").unwrap().unwrap();
        assert_eq!((next.run_id.as_str(), next.n), ("7", 2));
        // A bad surface or an unknown run is refused.
        let bad = SlotSurfaceIn {
            catalog_id: "other".into(),
            ..surface("x")
        };
        assert!(routes
            .show_input("7", 3, &bad, None, None, 0)
            .unwrap_err()
            .starts_with("invalid"));
        assert!(routes
            .show_input("6", 1, &surface("x"), None, None, 0)
            .unwrap_err()
            .starts_with("BadHandle"));
        assert!(routes
            .show_input("7", 0, &surface("x"), None, None, 0)
            .unwrap_err()
            .starts_with("invalid"));
    }

    #[test]
    fn a_booting_runtime_replaces_the_list_as_it_loads() {
        let command = |ext: &str| ReportedCommand {
            ext: ext.into(),
            name: "go".into(),
            description: String::new(),
        };
        let order = ["a".to_owned(), "b".to_owned()];
        let exts = |l: &ExtCommands| -> Vec<String> {
            l.list(&order).into_iter().map(|c| c.ext).collect()
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ext-commands.json");
        let list = ExtCommands::stored(path.clone());
        list.replace(vec![command("a"), command("b")]).unwrap();

        list.booting();
        list.replace(vec![command("a")]).unwrap();
        assert_eq!(exts(&list), order);
        assert_eq!(exts(&ExtCommands::stored(path.clone())), order);
        list.booted(order.to_vec());
        assert_eq!(exts(&list), ["a"]);

        list.booting();
        list.booted(order.to_vec());
        assert!(exts(&ExtCommands::stored(path)).is_empty());
    }

    /// The labels' `:n` suffixes follow the load order, so a boot that only changes the order
    /// is a change of the list too.
    #[test]
    fn a_new_load_order_is_a_change() {
        let command = |ext: &str| ReportedCommand {
            ext: ext.into(),
            name: "go".into(),
            description: String::new(),
        };
        let order = ["a".to_owned(), "b".to_owned()];
        let list = ExtCommands::default();
        list.booted(order.to_vec());
        list.replace(vec![command("a"), command("b")]).unwrap();
        let changes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let seen = changes.clone();
        list.on_change(move || {
            seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        });
        let boot = |order: &[String]| {
            list.booting();
            list.replace(vec![command("a"), command("b")]).unwrap();
            list.booted(order.to_vec());
            changes.load(std::sync::atomic::Ordering::SeqCst)
        };
        assert_eq!(boot(&order), 0);
        assert_eq!(boot(&[order[1].clone(), order[0].clone()]), 1);
    }
}
