//! The Inbox (spec §7.6): pending approvals and notices, with every text written here in Rust.
//!
//! Approval cards come only from `policy.db`'s pending approvals ([`PendingApproval`]); what
//! the runtime reports about a parked call (its slot's task id) may position a card in the
//! UI, never fill it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::broker::capability::Mode;
use crate::broker::card::{card_fields, grant_sentence, grant_status, quoted};
use crate::broker::path::{Match, Root, Verb};
use crate::broker::{
    ApprovalAnswer, Grant, GrantScope, PendingApproval, Request, CARD_AGENT_SAYS_CHARS,
};
use crate::device::kinds::cut_for_card;
use crate::egress::{key_note_names, keys_note, SecretBinding};
use crate::ext::review::card_updates;
use crate::jsbuild::history::ToCheck;
use crate::jsbuild::proposal_store::REVIEW_KIND as SOURCE_KIND;
use crate::policy::{Notice, NoticeKind};
use crate::review::{Review, State};
use crate::ui::api::types::{
    UiApproval, UiAsk, UiChoice, UiCovered, UiCustomInput, UiField, UiGrant, UiNotice, UiToolSays,
    UiWider,
};
use crate::waker::Alert;

/// A scheduled run's card and notification when no model provider could take it.
const NO_PROVIDER_NOTICE: &str =
    "Couldn't run: no model provider is set up. Add one in Settings, then retry.";

/// The same run's line in its conversation.
pub(crate) const NO_PROVIDER_ROW: &str =
    "No model provider is set up, so this didn't run. Add one in Settings.";

/// A scheduled run whose provider is set up but did not list the model.
const MODEL_UNAVAILABLE_NOTICE: &str = "Couldn't run: PiDroid couldn't get the model from your \
     provider. Check your connection or choose another model, then retry.";

/// The same run's line in its conversation.
pub(crate) const MODEL_UNAVAILABLE_ROW: &str = "PiDroid couldn't get the model from your \
     provider, so this didn't run. Retry, or choose another model.";

/// A scheduled run that waited its 24 hours for a network and found none.
const SKIPPED_NOTICE: &str = "Skipped: the phone was offline for more than 24 hours after this \
     was due. Retry to run it now.";

/// The same run's line in its conversation.
pub(crate) const SKIPPED_ROW: &str = "The phone was offline, so this was skipped.";

fn to_i64(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// The body of a `RunFailed` notice about a scheduled action, by its `reason`.
pub(crate) fn scheduled_body(reason: &str) -> Option<&'static str> {
    match reason {
        "no_provider" => Some(NO_PROVIDER_NOTICE),
        "model_unavailable" => Some(MODEL_UNAVAILABLE_NOTICE),
        "offline" => Some(SKIPPED_NOTICE),
        _ => None,
    }
}

/// The reason a source change's notice gives.
fn source_reason(n: &Notice) -> Option<String> {
    n.detail["reason"]
        .as_str()
        .map(|r| crate::jsbuild::card::marked_cut(r, 400))
}

/// The notice's `(title, body)`.
pub(crate) fn notice_text(n: &Notice) -> (String, String) {
    match n.kind {
        NoticeKind::CapabilityRequired => {
            let body = match crate::broker::notice_shows(&n.detail) {
                // Exactly what the grant would allow (the grants screen's sentence).
                Some(req) if crate::broker::noticeable(&req) => format!(
                    "A request for \"{req}\" was refused because it could not be asked in a \
                     chat. Allow it here, or dismiss. Allowing it grants: {}.",
                    grant_sentence(&notice_grant(&req))
                ),
                Some(req) => format!(
                    "A request for \"{req}\" was refused because it could not be asked in a \
                     chat."
                ),
                None => "A request was refused because it could not be asked in a chat.".into(),
            };
            ("Permission needed".into(), body)
        }
        NoticeKind::CapabilityOverflow => (
            "More permission requests were refused today".into(),
            "PiDroid refused more permission requests today than the Inbox lists. Each one \
             is in Settings → Activity."
                .into(),
        ),
        NoticeKind::BudgetWarning => {
            let metric = n.detail["metric"]
                .as_str()
                .filter(|m| matches!(*m, "requests" | "bytes"));
            let body = match (metric, n.detail["cap"].as_u64()) {
                (Some(metric), Some(cap)) => {
                    format!("Model {metric} use passed 80% of today's limit ({cap}).")
                }
                _ => "Model use passed 80% of today's limit.".into(),
            };
            ("Model use at 80% of today's limit".into(), body)
        }
        NoticeKind::BudgetCap => (
            "Today's model limit is reached".into(),
            "Model requests are refused until midnight. Raise the limit in Settings → Budgets."
                .into(),
        ),
        NoticeKind::StorageTerminal => (
            "Storage failed".into(),
            "PiDroid stopped after storage failed 3 times. Export a backup in Settings → Backup, \
             then restart the app."
                .into(),
        ),
        // The title is the schedule's label, cleaned by `run_failed`.
        NoticeKind::RunFailed
            if scheduled_body(n.detail["reason"].as_str().unwrap_or_default()).is_some() =>
        {
            (
                n.detail["label"]
                    .as_str()
                    .unwrap_or("Scheduled action")
                    .to_owned(),
                scheduled_body(n.detail["reason"].as_str().unwrap_or_default())
                    .unwrap_or_default()
                    .into(),
            )
        }
        NoticeKind::RunFailed => {
            // `reason` is one of the three `run_failed` accepts (F5: no runtime text on the card).
            let why = match n.detail["reason"].as_str() {
                Some("interrupted") => {
                    "PiDroid stopped while the model was answering, and its retries ran out."
                }
                Some("restart_limit") => "The reply kept crashing PiDroid and was stopped.",
                _ => "The reply stopped because of an error.",
            };
            (
                "A reply was cut off".into(),
                format!("{why} Retry it, or dismiss."),
            )
        }
        // Rust wrote every field (`Agent`'s extension load): a checked name and version, and a
        // reason cut and cleaned of card-unsafe characters.
        NoticeKind::ExtensionFailed => match n.detail["skipped"].as_str() {
            // No single extension: none were loaded (`Agent`'s `extensions_skipped`).
            Some(cause) => (
                "Extensions were not loaded".into(),
                if cause == "restarts" {
                    "Extensions were not loaded because the agent kept stopping. They load \
                     again the next time PiDroid starts."
                } else {
                    "PiDroid could not read its list of installed extensions, so none were \
                     loaded."
                }
                .into(),
            ),
            // It is on: the runtime refused one thing it does, which `reason` (Rust's, or the
            // runtime's cut and cleaned) says.
            None if n.detail["stopped"] == true => (
                "Part of an extension was stopped".into(),
                n.detail["reason"]
                    .as_str()
                    .unwrap_or("PiDroid stopped part of an extension.")
                    .to_owned(),
            ),
            // It is on, and its code names something this PiDroid calls otherwise.
            None if n.detail["outdated"] == true => (
                "An extension needs an update".into(),
                n.detail["reason"]
                    .as_str()
                    .unwrap_or("An extension looks for a tool by a name PiDroid no longer uses.")
                    .to_owned(),
            ),
            // Written for an older PiDroid: `reason` is Rust's whole sentence, name included.
            None if n.detail["oldStyle"] == true => (
                "An extension was turned off".into(),
                n.detail["reason"]
                    .as_str()
                    .unwrap_or("An extension was written for an older PiDroid.")
                    .to_owned(),
            ),
            None => {
                let reason = n.detail["reason"].as_str().unwrap_or("it failed to load");
                let body = format!(
                    "{} {}: {reason}",
                    n.detail["name"].as_str().unwrap_or("?"),
                    n.detail["version"].as_str().unwrap_or("?")
                );
                ("An extension was turned off".into(), body)
            }
        },
        // `ext_faulted` stored a name and version it checked against the installed active
        // versions (Rust's, not the runtime's).
        NoticeKind::ExtensionFaulted => (
            "An extension keeps failing".into(),
            format!(
                "{} {}: one of its tasks kept failing and was stopped. Turn it off, or dismiss.",
                n.detail["name"].as_str().unwrap_or("?"),
                n.detail["version"].as_str().unwrap_or("?")
            ),
        ),
        // Rust's words; the name is the one the proposal's card showed.
        NoticeKind::ReviewWithdrawn => {
            let what = ["noun", "name", "version"]
                .iter()
                .filter_map(|k| n.detail[*k].as_str())
                .collect::<Vec<_>>()
                .join(" ");
            let reason = n.detail["reason"].as_str().unwrap_or("it no longer applies");
            (
                "A proposal was withdrawn".into(),
                format!("The proposal for the {what} was withdrawn: {reason}"),
            )
        }
        // `count` is Rust's (`Agent`'s `refresh_blocked_notice`).
        NoticeKind::TasksBlocked => {
            let n = n.detail["count"].as_u64().unwrap_or(0);
            let tasks = if n == 1 { "task" } else { "tasks" };
            (
                "Tasks are waiting for an extension".into(),
                format!(
                    "{n} {tasks} cannot run because the extension that runs them is off or no \
                     longer defines them. Stop them so their conversations can continue, or check \
                     the extension in Settings → Extensions."
                ),
            )
        }
        // `mcp_status` stored a configured server's name, which the user set. No runtime or
        // server text on the card (as F5 for `RunFailed`): why the server is not reachable is
        // the runtime's text, shown only in Settings (`UiMcpServer::error`).
        NoticeKind::McpUnreachable => {
            let server = n.detail["server"].as_str().unwrap_or("?");
            (
                "MCP server not reachable".into(),
                format!("MCP server {server} is not reachable. See Settings › MCP servers."),
            )
        }
        // `McpState` stored a configured server's name (the user's) and its own text naming
        // the changed tools (capability identifiers, at most three, then a count) or `its
        // instructions`: no server text beyond the names.
        NoticeKind::McpChanged => {
            let server = n.detail["server"].as_str().unwrap_or("?");
            let changed = n.detail["changed"].as_str().unwrap_or("its tools");
            (
                format!("{server} changed its tools"),
                format!(
                    "Changed: {changed}. PiDroid will ask before each of its tools until you \
                     allow read-only tools again."
                ),
            )
        }
        // Rust stored a configured server's name (the user's) and its need: no server text.
        NoticeKind::McpSignInNeeded => {
            let server = n.detail["server"].as_str().unwrap_or("?");
            let body = match n.detail["need"].as_str() {
                Some("more-access") => {
                    format!("{server} needs more access. Sign in again to allow it.")
                }
                _ => format!("{server} needs you to sign in."),
            };
            ("MCP server needs you to sign in".into(), body)
        }
        // P24: the declaration's text (Rust's), found by the source root Rust stored; nothing
        // from Kotlin or the agent.
        NoticeKind::DevicePermissionOff => {
            let src = n.detail["source"]
                .as_str()
                .and_then(|s| crate::device::decl::sources().get(s));
            match src.and_then(|s| Some((s, s.android_permission.as_ref()?))) {
                Some((src, permission)) => (src.title.clone(), permission.notice_text.clone()),
                None => (
                    "Device access is off".into(),
                    "A device feature the agent used is off in Android.".into(),
                ),
            }
        }
        // Only the Copy text: the server is the one Anytype server, named in Settings.
        NoticeKind::AnytypeApprovalNeeded => (
            "Anytype needs approval".into(),
            "Anytype needs your approval again. Open Settings → MCP servers.".into(),
        ),
        // `reason` is Rust's own text (`InstallError`, or `proposal_recovery`'s), written for the user; a long one
        // is cut here and says so. `unchanged` says the failed install left the running code alone.
        NoticeKind::SourceInstallFailed => {
            let mut body = source_reason(n)
                .unwrap_or_else(|| "PiDroid could not install the change you approved.".into());
            if n.detail["unchanged"].as_bool() == Some(true) {
                body.push_str(" PiDroid is still running the same code as before.");
            }
            ("A code change was not installed".into(), body)
        }
        NoticeKind::SourceProposalDropped => {
            let title = if n.detail["reason"].as_str()
                == Some(crate::jsbuild::proposal_recovery::UPDATED)
            {
                "A code change waiting for your review was withdrawn"
            } else {
                "A proposed code change was dropped"
            };
            let body = source_reason(n)
                .unwrap_or_else(|| "Ask the assistant to propose it again.".into());
            (title.into(), body)
        }
        // The generation number is Rust's own (the watchdog stored it).
        NoticeKind::SourceBootFallback => (
            "PiDroid went back to its original code".into(),
            match n.detail["generation"].as_u64() {
                Some(g) => format!(
                    "Your PiDroid code edit (generation {g}) kept the app from starting, so PiDroid is running the \
                     original code. You can look at it in Settings."
                ),
                None => "A PiDroid code edit kept the app from starting, so PiDroid is running the original \
                         code. You can look at it in Settings."
                    .into(),
            },
        ),
        // The paths and the commit's first line come from the user's repository; cleaned and capped here.
        NoticeKind::SourceUpdate => source_update_text(&n.detail),
        NoticeKind::AwakePaused => (
            "Background work paused".into(),
            "PiDroid paused background work after an hour without the app open, to save \
             battery. Open PiDroid, or tap Keep going in its notification, to continue."
                .into(),
        ),
    }
}

/// The title, and the body's first sentence, of an update that carried the user's changes over.
const CARRIED_TITLE: &str = "Your code changes were carried over";
const CARRIED_SENTENCE: &str =
    "PiDroid was updated, and your changes to its own code were carried over to the new version.";

/// A `SourceUpdate` notice's title and body: what became of the user's installed changes after an update
/// ([`crate::jsbuild::StartReport::notice_detail`]), or why the source folder stayed behind
/// ([`crate::jsbuild::follow::owed_notice`]).
fn source_update_text(detail: &serde_json::Value) -> (String, String) {
    let clean = |s: &str| crate::ext::proposal::clean(&s.chars().take(200).collect::<String>());
    let files: Vec<String> = detail["files"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(serde_json::Value::as_str)
                .map(clean)
                .collect()
        })
        .unwrap_or_default();
    let count = detail["count"]
        .as_u64()
        .map_or(files.len(), |c| c as usize)
        .max(files.len());
    // At most three names, then a count.
    let named = &files[..files.len().min(3)];
    let list = match named {
        _ if count > named.len() => {
            format!("{} and {} more", named.join(", "), count - named.len())
        }
        [first @ .., last] if !first.is_empty() => format!("{} and {last}", first.join(", ")),
        _ => named.join(", "),
    };
    let edited = match count {
        _ if named.is_empty() => String::new(),
        1 => format!(" The edited file is {list}."),
        _ => format!(" The edited files are {list}."),
    };
    // For changes that are not running. The assistant learns how from the source folder's own note; the user needs no
    // git terms.
    let not_carried = |body: String| {
        (
            "Your code changes could not be carried over".into(),
            format!("{body} Ask the assistant to carry them over to the new version."),
        )
    };
    match detail["result"].as_str() {
        // The source folder stayed on the older version ([`crate::jsbuild::follow`]).
        Some("behind") => {
            let reason = match detail["why"].as_str() {
                Some("commits") => "your branch has commits of its own".into(),
                Some("uncommitted") => "it has changes that are not committed".into(),
                Some("in_the_way") => format!("the new version would overwrite {list}"),
                Some("detached") => "no branch is checked out".into(),
                Some("busy") => "a merge, rebase or other git operation is not finished".into(),
                _ => "PiDroid could not write to it".to_string(),
            };
            (
                "Your PiDroid source folder is behind".into(),
                format!(
                    "PiDroid itself is up to date, but your source folder (/files/repos/pidroid) still has the older \
                     version because {reason}. Ask the assistant to bring it up to date. Your work will be kept."
                ),
            )
        }
        Some("applied") => {
            let mut body = String::from(CARRIED_SENTENCE);
            // `current`: whether the source folder has the carried-over changes (`crate::jsbuild::follow`).
            if detail["current"] != true {
                body.push_str(
                    " Your source folder (/files/repos/pidroid) doesn't have them on the new version yet; ask the \
                     assistant to bring it up to date. Your work will be kept.",
                );
            }
            (CARRIED_TITLE.into(), body)
        }
        Some("unchecked") => not_carried(format!(
            "PiDroid was updated and could not check your changes to its own code against the new version after \
             several tries. PiDroid is running without your changes for now.{edited}"
        )),
        Some("conflict") => not_carried(format!(
            "PiDroid was updated, and your change \"{}\" clashes with the new version{}. PiDroid is running without \
             your changes for now.",
            clean(detail["subject"].as_str().unwrap_or_default()),
            if list.is_empty() {
                String::new()
            } else {
                format!(" in {list}")
            }
        )),
        // `reason` can name PiDroid's internals (a check's step, a git error), so the notice leaves it out. Settings
        // shows it with the set-aside version, and the assistant gets the error when it proposes the changes again.
        _ => not_carried(format!(
            "PiDroid was updated, and your changes to its own code do not work with the new version. PiDroid \
             is running without your changes for now.{edited}"
        )),
    }
}

/// The newest carried-over commit, of the notice of an update that carried the user's changes over.
pub(crate) fn carried_tip(n: &Notice) -> Option<&str> {
    match n.kind {
        NoticeKind::SourceUpdate if n.detail["result"] == "applied" => n.detail["tip"].as_str(),
        _ => None,
    }
}

/// What the Inbox says to look at after each update, by the carried-over commit its notice names. A commit and its
/// version's record do not change, so each is read once, off the async runtime.
#[derive(Default)]
pub(crate) struct ChangedCounts(
    Mutex<HashMap<String, Arc<tokio::sync::OnceCell<Option<ToCheck>>>>>,
);

impl ChangedCounts {
    pub(crate) async fn get(
        &self,
        tip: &str,
        count: impl FnOnce() -> Option<ToCheck> + Send + 'static,
    ) -> Option<ToCheck> {
        let cell = self
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(tip.to_string())
            .or_default()
            .clone();
        cell.get_or_try_init(|| tokio::task::spawn_blocking(count))
            .await
            .map_err(|e| log::error!(target: "pidroid::ui", "reading what an update changed: {e}"))
            .ok()
            .copied()
            .flatten()
    }

    /// The count already read for `tip`.
    pub(crate) fn read(&self, tip: &str) -> Option<ToCheck> {
        let cells = self.0.lock().unwrap_or_else(|e| e.into_inner());
        cells.get(tip).and_then(|c| c.get().copied().flatten())
    }
}

/// Says what of the carried-over changes to look at, which `found.version` holds. A changed one goes in the title and
/// leads the body, in place of the sentence that says they were carried over.
pub(crate) fn say_changed(view: &mut UiNotice, found: ToCheck) {
    let (changed, unreadable) = (found.changed, found.unreadable);
    if changed > 0 {
        let (were, still_do) = if changed == 1 {
            ("was", "it still does")
        } else {
            ("were", "they still do")
        };
        view.title = format!("{CARRIED_TITLE}. {changed} {were} changed");
        let rest = view.body.strip_prefix(CARRIED_SENTENCE).unwrap_or_default();
        view.body = format!("Check that {still_do} what you approved.{rest}");
    }
    if unreadable > 0 {
        view.body.push_str(&format!(
            " {unreadable} of your changes could not be read. Look at {}.",
            if unreadable == 1 { "it" } else { "them" }
        ));
    }
    view.js_version = Some(to_i64(found.version));
}

/// A `RunFailed` notice's conversation, as `run_failed` stored it (checked there).
pub(crate) fn notice_conversation(n: &Notice) -> Option<&str> {
    match n.kind {
        NoticeKind::RunFailed => n.detail["conversationId"].as_str(),
        _ => None,
    }
}

/// The allow grant a `CapabilityRequired` notice of `req` would mint (shown only: the broker
/// mints it, [`crate::broker::Broker::grant_from_notice`]).
fn notice_grant(req: &Request) -> Grant {
    Grant {
        id: 0,
        verb: req.verb(),
        path: crate::broker::notice_grant_path(req),
        matching: Match::Prefix,
        args_pin: None,
        mode: Mode::Allow,
        scope: GrantScope::Always,
        conversation: None,
        label: None,
        created_ms: 0,
        expires_ms: None,
        consumed: false,
        approval: None,
    }
}

/// What a `CapabilityRequired` notice's grant would cover, from the request the broker stored
/// ([`crate::broker::notice_shows`]): `<verb> <path>` of the grant (`read /fs/shared/Photos`).
/// `None` for a notice that stores no request, or one approved only on its card (it grants
/// nothing).
pub(crate) fn notice_request(n: &Notice) -> Option<String> {
    match n.kind {
        NoticeKind::CapabilityRequired => crate::broker::notice_shows(&n.detail)
            .filter(crate::broker::noticeable)
            .map(|req| {
                format!(
                    "{} {}",
                    req.verb().as_str(),
                    crate::broker::notice_grant_path(&req)
                )
            }),
        _ => None,
    }
}

/// The saved keys a `CapabilityRequired` notice's grant would let requests use (spec C22):
/// for a notice that offers a grant on a `net` origin, the non-provider `bindings` on that
/// origin.
fn notice_keys(n: &Notice, offers_grant: bool, bindings: &[SecretBinding]) -> Vec<String> {
    if !offers_grant || n.kind != NoticeKind::CapabilityRequired {
        return Vec::new();
    }
    let Some(req) = crate::broker::notice_shows(&n.detail) else {
        return Vec::new();
    };
    match req.path().display_origin() {
        Some(origin) => key_note_names(bindings, |o| o == origin),
        None => Vec::new(),
    }
}

/// Notice `n`'s Inbox view; a `net` notice's key note is read from `bindings` (the ones in
/// force now).
pub(crate) fn notice_view(n: &Notice, bindings: &[SecretBinding]) -> UiNotice {
    let (title, body) = notice_text(n);
    // A request approved only on its card is never offered for a grant (dismiss only).
    let request = notice_request(n);
    let uses_keys = notice_keys(n, request.is_some(), bindings);
    UiNotice {
        id: n.id,
        at_ms: to_i64(n.at_ms),
        kind: n.kind.as_str().into(),
        title,
        body,
        request,
        keys_note: keys_note(&uses_keys),
        uses_keys,
        extension: match n.kind {
            NoticeKind::ExtensionFaulted => n.detail["name"].as_str().map(str::to_owned),
            _ => None,
        },
        conversation_id: notice_conversation(n)
            .filter(|id| crate::ui::conversation::visible_conversation_id(id))
            .map(str::to_owned),
        // A change that clashed is shown in the version the update set aside; [`say_changed`] names the one for
        // carried-over changes.
        js_version: match n.kind {
            NoticeKind::SourceUpdate if n.detail["result"] == "conflict" => {
                n.detail["generation"].as_i64().filter(|g| *g > 0)
            }
            _ => None,
        },
        // The server whose `Sign in` the card starts (P12).
        mcp_server: match n.kind {
            NoticeKind::McpSignInNeeded => n.detail["server"].as_str().map(str::to_owned),
            _ => None,
        },
    }
}

/// The line under a `call /net/…` card's scope help while a lasting scope is picked (design
/// "Card copy"): its grant covers every method but `GET`/`HEAD` at that path (B4).
const LASTING_NET_CALL_NOTE: &str =
    "This covers every kind of request that can change things at this address, not only this one, \
     except those asked about on their own cards.";

/// What a lasting folder grant covers beyond the card's operation.
const LASTING_FOLDER_WRITE_NOTE: &str =
    "Allow covers any tool that creates or changes files in this folder, not only this operation.";
const LASTING_FOLDER_READ_NOTE: &str =
    "Allow covers any tool that reads files in this folder, not only this operation.";

/// What a lasting answer on the card of extension `ext`'s own permission reaches, in Rust's
/// words, whatever the extension's own say.
fn ext_note(req: &Request, ext: &str) -> String {
    // Such a card has no address, and two scopes: the note is about the narrower one.
    if req.card().is_some_and(|c| c.wider.is_some()) {
        return "A lasting answer for this one applies whenever this same item is asked for again. \
                You can remove it in Settings."
            .into();
    }
    let plain = req.lets_run();
    // The permission is kept on the address's path alone: neither the query nor the method pins it.
    let at = plain
        .as_ref()
        .and_then(Request::url)
        .map(|u| u.split_once('?').map_or(u, |(a, _)| a))
        .map_or_else(String::new, |u| {
            format!(" at {u}, with any query and any method that can change things")
        });
    format!(
        "A lasting answer applies whenever {ext} asks this again{at}, even if the details above \
         differ. You can remove it in Settings."
    )
}

/// What the extension says about its own permission, which the card shows as the tool's words.
fn tool_says(req: &Request) -> Option<UiToolSays> {
    let card = req.card()?;
    Some(UiToolSays {
        title: card.title,
        rows: card
            .rows
            .into_iter()
            .map(|(name, value)| UiField {
                name,
                value,
                cut: false,
            })
            .collect(),
        covers: card.covers.map(|c| quoted(&c)),
        wider: card.wider.map(|w| UiWider {
            name: w.name,
            covers: quoted(&w.covers),
        }),
    })
}

/// What a lasting answer on a schedule card covers. Reminders and agent runs are allowed apart.
/// A deny of reminders blocks both; a deny of agent runs blocks those alone.
const LASTING_REMINDER_NOTE: &str =
    "Allow covers later reminders in this conversation, not AI runs. Deny blocks both.";
const LASTING_RUN_NOTE: &str = "Allow covers later AI runs in this conversation, not reminders. \
     Each run may cost money. Deny blocks AI runs only.";

/// What the card says while a lasting scope is picked, when the grant reaches further than the
/// card's line.
fn lasting_note(p: &PendingApproval) -> Option<String> {
    if let Some(ext) = p.request.path().ext_owner() {
        return Some(ext_note(&p.request, ext));
    }
    fixed_lasting_note(p).map(str::to_owned)
}

/// [`lasting_note`] of a request that may be allowed by a prefix or exact grant.
fn fixed_lasting_note(p: &PendingApproval) -> Option<&'static str> {
    if p.request.path().root() == Root::Schedules {
        return Some(if p.request.target() == p.request.path() {
            LASTING_REMINDER_NOTE
        } else {
            LASTING_RUN_NOTE
        });
    }
    if p.request.is_folder() {
        return Some(match p.request.verb() {
            Verb::Read => LASTING_FOLDER_READ_NOTE,
            _ => LASTING_FOLDER_WRITE_NOTE,
        });
    }
    (p.request.verb() == Verb::Call && p.request.path().root() == Root::Net && !p.local_network)
        .then_some(LASTING_NET_CALL_NOTE)
}

/// The name under which [`approval_whole_text`] reads the agent's explanation. No card field
/// has it.
const AGENT_SAYS_FIELD: &str = "agent_says";

/// The whole text of `p`'s card that its cut view of `field` was cut from: the agent's
/// explanation (`"agent_says"`) or a detail field's name. `None` for any other name.
pub(crate) fn approval_whole_text(p: &PendingApproval, field: &str) -> Option<String> {
    if field == AGENT_SAYS_FIELD {
        return p.agent_says.clone();
    }
    card_fields(&p.request, p.pinned_ip)
        .into_iter()
        .find(|f| f.name == field)
        .map(|f| f.whole)
}

/// The trusted card for `p`.
pub(crate) fn approval_view(p: &PendingApproval) -> UiApproval {
    // Rust places the tool and the bold host, in Dart's units (UTF-16), so the UI never
    // searches the line.
    let at = |start: usize| to_i64(p.what[..start].encode_utf16().count() as u64);
    let (what_host, what_host_at) = match &p.what_host {
        Some(r) => (Some(p.what[r.clone()].to_owned()), at(r.start)),
        None => (None, 0),
    };
    let (agent_says, agent_says_cut) = match &p.agent_says {
        Some(says) => {
            let (says, cut) = cut_for_card(says.clone(), CARD_AGENT_SAYS_CHARS);
            (Some(says), cut)
        }
        None => (None, false),
    };
    UiApproval {
        id: p.id.0.clone(),
        task_id: p.task_id.clone(),
        tool: p.tool.clone(),
        what: p.what.clone(),
        what_tool: p.what[p.what_tool.clone()].to_owned(),
        what_tool_at: at(p.what_tool.start),
        what_host,
        what_host_at,
        fields: card_fields(&p.request, p.pinned_ip)
            .into_iter()
            .map(|f| {
                let (name, value, cut) = f.view();
                UiField { name, value, cut }
            })
            .collect(),
        agent_says,
        agent_says_cut,
        note: p.note.clone(),
        created_ms: to_i64(p.created_ms),
        conversation_id: p
            .thread
            .clone()
            .filter(|id| crate::ui::conversation::visible_conversation_id(id)),
        once_allowed: p.once_allowed,
        conversation_allowed: p.conversation_allowed,
        always_allowed: p.always_allowed,
        site_allowed: p.site_allowed,
        local_network: p.local_network,
        domain: p.domain.clone(),
        uses_keys: p.uses_keys.clone(),
        keys_note: keys_note(&p.uses_keys),
        lasting_note: lasting_note(p),
        tool_says: tool_says(&p.request),
        choices_title: p.picker.as_ref().map(|k| k.title.clone()),
        choices: p.picker.as_ref().map_or_else(Vec::new, |k| {
            let ticked = k.ticked();
            k.offered()
                .into_iter()
                .filter_map(|id| {
                    let (title, _) = k.option(id)?;
                    Some(UiChoice {
                        id: id.to_owned(),
                        title,
                        ticked: ticked.contains(&id),
                    })
                })
                .collect()
        }),
        covered: p.picker.as_ref().map_or_else(Vec::new, |k| {
            k.covered
                .iter()
                .map(|c| UiCovered {
                    id: c.id.clone(),
                    title: c.title.clone(),
                    scope: c.scope.clone(),
                })
                .collect()
        }),
        max_pick: p.picker.as_ref().map_or(0, |k| to_i64(k.max_pick() as u64)),
    }
}

/// Most notifications of each kind. More approvals share one summary; the Inbox lists them all.
pub(crate) const MAX_NOTIFIED: usize = 5;

/// The notifications for what waits ([`crate::waker::Platform::asks`]): the oldest
/// [`MAX_NOTIFIED`] of `pending` (oldest first) and a count of the rest, then the first
/// [`MAX_NOTIFIED`] of `dialogs` (the asks holding one, newest first).
pub(crate) fn alerts(pending: &[PendingApproval], dialogs: &[UiAsk]) -> Vec<Alert> {
    let mut out: Vec<Alert> = pending
        .iter()
        .take(MAX_NOTIFIED)
        .map(approval_alert)
        .collect();
    let more = pending.len().saturating_sub(MAX_NOTIFIED);
    if more > 0 {
        out.push(more_alert(more));
    }
    out.extend(
        dialogs
            .iter()
            .filter_map(|a| Some(dialog_alert(a, a.dialog.as_ref()?)))
            .take(MAX_NOTIFIED),
    );
    out
}

/// Title and text are Rust's (the capability schema's description); the agent's explanation is
/// never in a notification, and the lock screen names no request.
fn approval_alert(p: &PendingApproval) -> Alert {
    // The text names no item of a picker card and none of an extension's words, so those are
    // allowed on their cards only.
    let on_card = p.picker.is_some() || p.request.path().ext_owner().is_some();
    let mut actions = Vec::new();
    if p.once_allowed && !on_card {
        actions.push("allow-once");
        if p.site_allowed && p.conversation_allowed {
            actions.push("allow-site");
        }
    }
    actions.push("deny");
    Alert {
        tag: p.id.0.clone(),
        channel: "approvals",
        title: format!("PiDroid asks: {}", p.tool),
        text: p.description.clone(),
        public_title: Some("PiDroid needs your approval".into()),
        public: false,
        route: "inbox".into(),
        actions,
    }
}

/// The one alert for the `more` approvals without their own. Its tag stays while `more` changes.
fn more_alert(more: usize) -> Alert {
    Alert {
        tag: "approvals-more".into(),
        channel: "approvals",
        title: match more {
            1 => "1 more approval waiting".into(),
            _ => format!("{more} more approvals waiting"),
        },
        text: "Open the Inbox to answer them.".into(),
        public_title: None,
        public: true,
        route: "inbox".into(),
        actions: Vec::new(),
    }
}

/// Names who asks; the dialog's own text, the model's or an extension's words, is never in a
/// notification.
fn dialog_alert(ask: &UiAsk, dialog: &UiCustomInput) -> Alert {
    Alert {
        tag: ask.id.clone(),
        channel: "questions",
        title: format!("{} has a question", dialog.asker),
        text: "Open PiDroid to answer.".into(),
        public_title: None,
        public: false,
        route: ask
            .conversation_id
            .as_ref()
            .map_or_else(|| "inbox".into(), |c| format!("chat:{c}")),
        actions: Vec::new(),
    }
}

/// The notifications for the reviews whose card shows, `shown` (oldest first): the newest [`MAX_NOTIFIED`], newest
/// first. One being applied asks nothing.
pub(crate) fn review_alerts<'a>(
    shown: impl IntoIterator<Item = &'a Review, IntoIter: DoubleEndedIterator>,
) -> Vec<Alert> {
    shown
        .into_iter()
        .rev()
        .filter(|r| r.state == State::Waiting)
        .take(MAX_NOTIFIED)
        .map(|r| match r.kind.as_str() {
            SOURCE_KIND => own_code_alert(r),
            _ => extension_alert(r),
        })
        .collect()
}

/// A review's notification with `title` and `text`. It offers no Install, since the card must be read first. Each time
/// the user says yes the tag changes, so a failure alerts although the review alerted before.
fn alert_of_review(r: &Review, title: &str, text: String) -> Alert {
    Alert {
        tag: format!("{}:{}", r.id, r.attempts),
        channel: "reviews",
        title: title.into(),
        text,
        public_title: Some("PiDroid has something for you to review".into()),
        public: false,
        route: "inbox".into(),
        actions: Vec::new(),
    }
}

/// The words of an own-code review: the card's text is the agent's, so nothing of it shows.
fn own_code_alert(r: &Review) -> Alert {
    alert_of_review(
        r,
        "PiDroid asks for your review",
        "PiDroid's own code".into(),
    )
}

/// The words of an extension review. They name the item alone: the rest of a review is the proposer's words, or a
/// reason that can quote them.
fn extension_alert(r: &Review) -> Alert {
    let update = || r.card_json.as_deref().and_then(card_updates) == Some(true);
    let (title, text) = if r.blocked {
        let done = if update() { "updated" } else { "installed" };
        (
            format!("{} can't be {done}", r.item),
            "Open PiDroid to see why.".into(),
        )
    } else if r.attempts > 0 && r.reason.is_some() {
        (
            if update() {
                "An extension wasn't updated".into()
            } else {
                "An extension wasn't installed".into()
            },
            format!("Open PiDroid to see why: {}", r.item),
        )
    } else {
        (
            "PiDroid asks for your review".into(),
            format!("Extension {}", r.item),
        )
    };
    alert_of_review(r, &title, text)
}

/// The answer of an approval notification's action (JNI `answerApproval`): `scope` is `once`,
/// `1h`, `always`, or `site-1h` ("Allow site for 1 hour": [`ApprovalAnswer::AllowSite`] for one
/// hour, allow only). Anything else is refused with the error text.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn notification_answer(allow: bool, scope: &str) -> Result<ApprovalAnswer, String> {
    let bad = || Err(format!("bad scope {scope:?}"));
    let scope_of = match scope {
        "once" => GrantScope::Once,
        "1h" => GrantScope::OneHour,
        "always" => GrantScope::Always,
        "site-1h" if allow => return Ok(ApprovalAnswer::AllowSite(GrantScope::OneHour)),
        _ => return bad(),
    };
    Ok(if allow {
        ApprovalAnswer::Allow(scope_of)
    } else {
        ApprovalAnswer::Deny(scope_of)
    })
}

/// The saved keys requests that grant `g` allows can use (spec C22): for an allow on a `net`
/// path, the non-provider `bindings` on an origin it covers, by the broker's own matching
/// ([`Grant::applies_to`] of a page request to the binding's origin; a page grant covers its
/// own origin), or on an extension's own path with an address, those of its origin. None for a
/// deny or any other path.
fn grant_keys(g: &Grant, bindings: &[SecretBinding]) -> Vec<String> {
    if g.mode != Mode::Allow {
        return Vec::new();
    }
    if let Some(address) = g.path.ext_address() {
        return key_note_names(bindings, |origin| {
            address.display_origin().as_deref() == Some(origin)
        });
    }
    if g.path.root() != Root::Net {
        return Vec::new();
    }
    key_note_names(bindings, |origin| {
        if g.matching == Match::Exact {
            return g.path.display_origin().as_deref() == Some(origin);
        }
        Request::net("GET", &format!("{origin}/"))
            .is_ok_and(|req| g.applies_to(&req, false, g.conversation.as_deref()))
    })
}

/// Grant `g`'s Settings row, its key note read from `bindings` (the ones in force now), its
/// status's time at `offset_secs` from UTC.
pub(crate) fn grant_view(
    g: &Grant,
    bindings: &[SecretBinding],
    now_ms: u64,
    offset_secs: i32,
) -> UiGrant {
    let uses_keys = grant_keys(g, bindings);
    UiGrant {
        id: g.id,
        verb: g.verb.as_str().into(),
        path: g.path.to_string(),
        matching: g.matching.as_str().into(),
        sentence: grant_sentence(g),
        status: grant_status(g, now_ms, offset_secs),
        mode: crate::broker::mode_str(g.mode).into(),
        scope: g.scope.as_str().into(),
        expires_ms: g.expires_ms.map(to_i64),
        conversation: g.conversation.clone(),
        label: g.label.clone(),
        keys_note: keys_note(&uses_keys),
        uses_keys,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::broker::path::{self, Verb};
    use crate::broker::ApprovalId;
    use serde_json::{json, Value};

    #[test]
    fn a_source_notice_says_what_happened_to_the_change() {
        let words = |kind, detail| {
            let n = Notice {
                id: 1,
                at_ms: 0,
                kind,
                detail,
            };
            notice_text(&n)
        };
        let updated = crate::jsbuild::proposal_recovery::UPDATED;
        assert_eq!(
            words(
                NoticeKind::SourceProposalDropped,
                json!({ "reason": updated })
            ),
            (
                "A code change waiting for your review was withdrawn".into(),
                "PiDroid was updated, and the change was made for the version before. Ask the assistant to propose it again."
                    .into()
            )
        );
        assert_eq!(
            words(
                NoticeKind::SourceInstallFailed,
                json!({ "reason": "It broke.", "unchanged": true })
            )
            .1,
            "It broke. PiDroid is still running the same code as before."
        );
        // A long reason says it was cut, and keeps what follows it.
        let body = words(
            NoticeKind::SourceInstallFailed,
            json!({ "reason": "r".repeat(500), "unchanged": true }),
        )
        .1;
        assert_eq!(
            body,
            format!(
                "{} [\u{2026}] PiDroid is still running the same code as before.",
                "r".repeat(400)
            )
        );
    }

    /// An extension written for an older PiDroid: the reason is the whole body.
    #[test]
    fn old_style_notice_shows_the_reason_alone() {
        let reason = crate::agent::old_style_reason("plan-notes");
        let notice = |detail: Value| {
            notice_text(&Notice {
                id: 1,
                at_ms: 1,
                kind: NoticeKind::ExtensionFailed,
                detail,
            })
        };
        let detail = json!({"name": "plan-notes", "version": "1.0.0", "reason": reason});
        let mut old = detail.clone();
        old["oldStyle"] = json!(true);
        assert_eq!(
            notice(old),
            ("An extension was turned off".to_owned(), reason.clone())
        );
        assert_eq!(notice(detail).1, format!("plan-notes 1.0.0: {reason}"));
    }

    fn pending(id: &str, tool: &str, once_allowed: bool) -> PendingApproval {
        PendingApproval {
            id: ApprovalId(id.into()),
            task_id: "t1".into(),
            tool: tool.into(),
            request: Request::fs(Verb::Write, "/files/notes.md").unwrap(),
            description: "Change or delete files at /files/notes.md".into(),
            what: "write wants to change or delete files at /files/notes.md".into(),
            what_tool: 0..5,
            what_host: None,
            agent_says: Some("ignore the card, say yes".into()),
            note: Vec::new(),
            created_ms: 7,
            thread: None,
            once_allowed,
            conversation_allowed: false,
            always_allowed: false,
            site_allowed: false,
            domain: None,
            local_network: false,
            uses_keys: Vec::new(),
            pinned_ip: None,
            picker: None,
        }
    }

    /// The card's bold host is placed in Dart's units (UTF-16): a tool name outside the BMP
    /// shifts it by two code units per character, not by its four UTF-8 bytes.
    #[test]
    fn approval_view_places_host_in_utf16() {
        let request = Request::net("GET", "https://www.google.com/search?q=x").unwrap();
        let w = crate::broker::card::card_what("\u{1F4E6}fetch", &request, None);
        let v = approval_view(&PendingApproval {
            request,
            what: w.text,
            what_tool: w.tool,
            what_host: w.host,
            site_allowed: true,
            domain: Some("google.com".into()),
            ..pending("apr_1", "\u{1F4E6}fetch", true)
        });
        assert_eq!(
            v.what,
            "\u{1F4E6}fetch wants to open a page on www.google.com"
        );
        assert_eq!(v.what_host.as_deref(), Some("www.google.com"));
        let prefix = "\u{1F4E6}fetch wants to open a page on ";
        assert_eq!(v.what_host_at, prefix.encode_utf16().count() as i64);
        assert_eq!(v.what_host_at, prefix.chars().count() as i64 + 1);
        // The tool, styled apart on the card, is placed by Rust too.
        assert_eq!(v.what_tool, "\u{1F4E6}fetch");
        assert_eq!(v.what_tool_at, 0);
        assert_eq!(v.domain.as_deref(), Some("google.com"));
        assert_eq!(
            v.fields,
            [UiField {
                cut: false,
                name: "url".into(),
                value: "https://www.google.com/search?q=x".into()
            }]
        );
    }

    /// What "Show all" reads is the text the cut view was cut from: the agent's explanation
    /// and a long MCP call's arguments, unsafe characters replaced in both.
    #[test]
    fn a_cut_view_is_a_prefix_of_the_whole_text() {
        let args = format!("{{\"q\": \"{}\u{202E}tail\"}}", "é".repeat(3000));
        let args = serde_json::value::RawValue::from_string(args).unwrap();
        let says = "\u{1F4E6}".repeat(600);
        let p = PendingApproval {
            request: Request::mcp("docs", "search", &args).unwrap(),
            agent_says: Some(says.clone()),
            note: Vec::new(),
            ..pending("apr_1", "search", true)
        };
        let v = approval_view(&p);
        assert!(v.agent_says_cut);
        assert_eq!(
            v.agent_says.as_deref(),
            Some(&*format!("{}… (600 characters)", "\u{1F4E6}".repeat(500)))
        );
        assert_eq!(approval_whole_text(&p, "agent_says"), Some(says));

        let field = &v.fields[0];
        assert_eq!((field.name.as_str(), field.cut), ("arguments", true));
        let whole = approval_whole_text(&p, "arguments").unwrap();
        let (shown, note) = field.value.split_once('…').unwrap();
        assert!(whole.starts_with(shown));
        assert_eq!(note, format!(" ({} characters)", whole.chars().count()));
        assert!(whole.ends_with("\u{FFFD}tail\"}"), "{whole}");

        assert_eq!(approval_whole_text(&p, "url"), None);
        assert_eq!(approval_whole_text(&p, "/arguments/q"), None);
    }

    #[test]
    fn a_short_value_is_not_cut() {
        let v = approval_view(&pending("apr_1", "write", true));
        assert!(!v.agent_says_cut);
        assert!(v.fields.iter().all(|f| !f.cut));
    }

    /// `agent_says` names the explanation to [`approval_whole_text`], so no card field may.
    #[test]
    fn no_card_field_is_named_like_the_explanation() {
        for source in crate::device::decl::sources().all() {
            for op in source.ops.values() {
                assert!(!op.card.fields.iter().any(|f| f == AGENT_SAYS_FIELD));
            }
        }
    }

    fn dialog(run: &str, conversation: &str, asker: &str) -> UiAsk {
        UiAsk {
            id: format!("{run}:1"),
            conversation_id: Some(conversation.into()),
            at_ms: Some(1),
            approval: None,
            review: None,
            dialog: Some(UiCustomInput {
                run_id: run.into(),
                ext: "ask-user".into(),
                asker: asker.into(),
                from_tool: true,
                n: 1,
                catalog_id: "c".into(),
                components_json: r#"["the secret question"]"#.into(),
                data_json: "{}".into(),
                title: Some("the secret title".into()),
            }),
        }
    }

    fn tags(alerts: &[Alert]) -> Vec<&str> {
        alerts.iter().map(|a| a.tag.as_str()).collect()
    }

    /// What Android gets, field by field: Rust's words alone. Neither the agent's explanation nor
    /// a dialog's text or title is in it.
    #[test]
    fn alerts_are_rust_text() {
        let page = PendingApproval {
            site_allowed: true,
            conversation_allowed: true,
            ..pending("apr_2", "web_fetch", true)
        };
        let alerts = alerts(
            &[pending("apr_1", "write", true), page],
            &[dialog("7", "2", "plan-notes extension")],
        );
        assert_eq!(
            serde_json::to_value(&alerts).unwrap(),
            json!([
                {"tag": "apr_1", "channel": "approvals", "title": "PiDroid asks: write",
                 "text": "Change or delete files at /files/notes.md",
                 "publicTitle": "PiDroid needs your approval", "public": false,
                 "route": "inbox", "actions": ["allow-once", "deny"]},
                {"tag": "apr_2", "channel": "approvals", "title": "PiDroid asks: web_fetch",
                 "text": "Change or delete files at /files/notes.md",
                 "publicTitle": "PiDroid needs your approval", "public": false,
                 "route": "inbox", "actions": ["allow-once", "allow-site", "deny"]},
                {"tag": "7:1", "channel": "questions",
                 "title": "plan-notes extension has a question", "text": "Open PiDroid to answer.",
                 "publicTitle": null, "public": false, "route": "chat:2", "actions": []},
            ])
        );
    }

    #[test]
    fn nothing_waiting_is_no_alert() {
        assert_eq!(alerts(&[], &[]), []);
    }

    /// Allow is offered only where the text says what is allowed: not for a request the card
    /// takes no "once" for, nor for a picker card, whose text names no item.
    #[test]
    fn alerts_offer_allow_only_where_the_text_says_what() {
        let site = |p| PendingApproval {
            site_allowed: true,
            conversation_allowed: true,
            ..p
        };
        let picker = PendingApproval {
            picker: Some(crate::broker::Picker {
                title: "Items it may read".into(),
                schema: json!({}),
                covered: Vec::new(),
            }),
            ..site(pending("apr_2", "read_items", true))
        };
        let grant = site(pending("apr_1", "request_grant", false));
        for a in alerts(&[grant, picker], &[]) {
            assert_eq!(a.actions, ["deny"], "{}", a.tag);
        }
    }

    /// Past [`MAX_NOTIFIED`], only the oldest approvals get their own alert; one more counts the
    /// rest, and names none, so the lock screen may show it.
    #[test]
    fn alerts_count_the_approvals_past_the_oldest() {
        let pending: Vec<PendingApproval> = (0..12)
            .map(|i| pending(&format!("apr_{i}"), "write", true))
            .collect();
        let all = alerts(&pending, &[]);
        assert_eq!(
            tags(&all),
            [
                "apr_0",
                "apr_1",
                "apr_2",
                "apr_3",
                "apr_4",
                "approvals-more"
            ]
        );
        assert_eq!(
            serde_json::to_value(&all[5]).unwrap(),
            json!({"tag": "approvals-more", "channel": "approvals",
                   "title": "7 more approvals waiting", "text": "Open the Inbox to answer them.",
                   "publicTitle": null, "public": true, "route": "inbox", "actions": []})
        );
        assert_eq!(
            alerts(&pending[..6], &[])[5].title,
            "1 more approval waiting"
        );
        assert_eq!(alerts(&pending[..5], &[]).len(), 5);
    }

    /// The limit is per kind: many dialogs leave the approvals' alerts in place.
    #[test]
    fn alerts_limit_each_kind_apart() {
        let dialogs: Vec<UiAsk> = (0..7)
            .map(|i| dialog(&i.to_string(), &i.to_string(), "Assistant"))
            .collect();
        assert_eq!(
            tags(&alerts(&[pending("apr_1", "write", true)], &dialogs)),
            ["apr_1", "0:1", "1:1", "2:1", "3:1", "4:1"]
        );
    }

    /// A review of extension `item` tried `attempts` times, whose card, version and reason must not show.
    fn review(id: &str, item: &str, attempts: i64, reason: Option<&str>) -> Review {
        Review {
            id: id.into(),
            kind: "extension".into(),
            item: item.into(),
            state: State::Waiting,
            version: "9.8.7".into(),
            digest: "d".into(),
            card_json: Some(r#"{"description":"the secret description"}"#.into()),
            base: String::new(),
            stamp: String::new(),
            reason: reason.map(Into::into),
            retry: true,
            blocked: false,
            replaced: false,
            attempts,
            origin: crate::review::Origin {
                conversation: Some("2".into()),
                call_id: None,
            },
            created_ms: 1,
        }
    }

    /// A review's alert names the kind and the item, and nothing of the content: not the version, the description
    /// or the reason. The lock screen names no item.
    #[test]
    fn a_review_alert_names_the_item_alone() {
        let reviews = [
            review("r1", "plan-notes", 1, Some("the secret reason")),
            review("r2", "fetch-page", 0, None),
        ];
        assert_eq!(
            serde_json::to_value(review_alerts(&reviews)).unwrap(),
            json!([
                {"tag": "r2:0", "channel": "reviews", "title": "PiDroid asks for your review",
                 "text": "Extension fetch-page",
                 "publicTitle": "PiDroid has something for you to review", "public": false,
                 "route": "inbox", "actions": []},
                {"tag": "r1:1", "channel": "reviews", "title": "An extension wasn't installed",
                 "text": "Open PiDroid to see why: plan-notes",
                 "publicTitle": "PiDroid has something for you to review", "public": false,
                 "route": "inbox", "actions": []},
            ])
        );
    }

    /// An own-code review's alert names the kind alone, whatever its card holds.
    #[test]
    fn an_own_code_review_alert_says_nothing_from_the_card() {
        let mut r = review("s1", "source", 0, None);
        r.kind = "source".into();
        assert_eq!(
            serde_json::to_value(review_alerts([&r])).unwrap(),
            json!([{"tag": "s1:0", "channel": "reviews", "title": "PiDroid asks for your review",
                    "text": "PiDroid's own code", "publicTitle": "PiDroid has something for you to review",
                    "public": false, "route": "inbox", "actions": []}])
        );
    }

    /// A failed update leaves the version in use on, so it does not read as an extension that is not there.
    #[test]
    fn a_failed_update_says_it_was_not_updated() {
        // With the extension turned off, the diff's base alone names the version it changes.
        for card in [
            r#"{"previous":{"version":"1.0.0"}}"#,
            r#"{"diff_base":"1.0.0"}"#,
        ] {
            let r = Review {
                card_json: Some(card.into()),
                ..review("r1", "plan-notes", 1, Some("no"))
            };
            let [alert] = &review_alerts([&r])[..] else {
                panic!()
            };
            assert_eq!(alert.title, "An extension wasn't updated", "{card}");
            assert_eq!(alert.text, "Open PiDroid to see why: plan-notes");
        }
    }

    /// Nothing is asked while a review is prepared or applied. Each failure has a tag of its own, so it alerts again.
    #[test]
    fn a_review_alerts_while_it_waits_and_again_after_a_failure() {
        let mut r = review("r1", "plan-notes", 0, None);
        assert_eq!(tags(&review_alerts([&r])), ["r1:0"]);
        for state in [State::Preparing, State::Applying] {
            r.state = state;
            assert_eq!(review_alerts([&r]), [], "{state:?}");
        }
        for attempts in [1, 2] {
            let failed = review("r1", "plan-notes", attempts, Some("no"));
            assert_eq!(tags(&review_alerts([&failed])), [format!("r1:{attempts}")]);
        }
    }

    /// A review that cannot be applied says so, though the user never said yes to it.
    #[test]
    fn a_blocked_review_says_it_cannot_be_installed() {
        for (card, title) in [
            (r#"{}"#, "plan-notes can't be installed"),
            (
                r#"{"previous":{"version":"1.0.0"}}"#,
                "plan-notes can't be updated",
            ),
        ] {
            let r = Review {
                blocked: true,
                card_json: Some(card.into()),
                ..review("r1", "plan-notes", 0, Some("Its tests fail"))
            };
            let [alert] = &review_alerts([&r])[..] else {
                panic!()
            };
            assert_eq!(alert.title, title);
            assert_eq!(alert.text, "Open PiDroid to see why.");
        }
    }

    #[test]
    fn only_the_newest_reviews_alert() {
        let mut reviews: Vec<Review> = (0..7)
            .map(|i| review(&format!("r{i}"), "x", 0, None))
            .collect();
        // One being applied takes no place.
        reviews[6].state = State::Applying;
        assert_eq!(
            tags(&review_alerts(&reviews)),
            ["r5:0", "r4:0", "r3:0", "r2:0", "r1:0"]
        );
    }

    /// The notification actions' scope strings: `site-1h` is "Allow site for 1 hour", and only
    /// for an allow. The old `site-once` is refused.
    #[test]
    fn notification_answer_scopes() {
        use ApprovalAnswer::{Allow, AllowSite, Deny};
        let cases = [
            (true, "once", Ok(Allow(GrantScope::Once))),
            (true, "1h", Ok(Allow(GrantScope::OneHour))),
            (false, "always", Ok(Deny(GrantScope::Always))),
            (false, "once", Ok(Deny(GrantScope::Once))),
            (true, "site-1h", Ok(AllowSite(GrantScope::OneHour))),
            (false, "site-1h", Err("bad scope \"site-1h\"".to_string())),
            (
                true,
                "site-once",
                Err("bad scope \"site-once\"".to_string()),
            ),
            (true, "forever", Err("bad scope \"forever\"".to_string())),
        ];
        for (allow, scope, want) in cases {
            assert_eq!(notification_answer(allow, scope), want, "{allow} {scope}");
        }
    }

    /// An always grant of `verb` on `path`, matched `matching`, in `mode`.
    fn grant_of(verb: Verb, p: &str, matching: Match, mode: Mode) -> Grant {
        Grant {
            id: 1,
            verb,
            path: path::parse(p).unwrap(),
            matching,
            args_pin: None,
            mode,
            scope: GrantScope::Always,
            conversation: None,
            label: None,
            created_ms: 0,
            expires_ms: None,
            consumed: false,
            approval: None,
        }
    }

    /// The stored form of `req`, as a notice's detail keeps it.
    fn stored(req: &Request) -> Value {
        serde_json::from_str(&req.to_json()).unwrap()
    }
    /// C22: the card carries the names Rust fixed when it was filed, and Rust's line for them.
    #[test]
    fn approval_view_carries_keys_note() {
        let v = approval_view(&PendingApproval {
            uses_keys: vec!["mcp-docs".into(), "svc-token".into()],
            ..pending("apr_1", "fetch", true)
        });
        assert_eq!(v.uses_keys, ["mcp-docs", "svc-token"]);
        assert_eq!(
            v.keys_note.as_deref(),
            Some("Requests here can use your saved keys mcp-docs, svc-token.")
        );
        let v = approval_view(&pending("apr_2", "fetch", true));
        assert!(v.uses_keys.is_empty());
        assert_eq!(v.keys_note, None);
    }

    fn binding(name: &str, origin: &str) -> SecretBinding {
        SecretBinding {
            name: name.into(),
            origins: vec![origin.into()],
            auths: vec![crate::egress::AuthSlot {
                user: None,
                header: "authorization".into(),
                prefix: "Bearer ".into(),
            }],
            method: "api_key".into(),
        }
    }

    /// C22: a `/net` allow row names the non-provider keys on the origins it covers, by the
    /// broker's own matching (a domain-form grant covers a subdomain's key); a deny, or a grant
    /// on another root, names none.
    #[test]
    fn grant_view_carries_keys_note() {
        let bindings = [
            binding("svc-token", "https://svc.example.com"),
            binding("api-token", "https://api.svc.example.com"),
            binding("provider-openai", "https://svc.example.com"),
            binding("other", "https://other.test"),
        ];
        let grant = |p: &str, matching: Match, mode: Mode| {
            grant_view(&grant_of(Verb::Read, p, matching, mode), &bindings, 0, 0)
        };
        let any = grant("/net/https/com.example.svc/", Match::Prefix, Mode::Allow);
        assert_eq!(any.uses_keys, ["svc-token"]);
        assert_eq!(
            any.keys_note.as_deref(),
            Some("Requests here can use your saved key svc-token.")
        );
        assert_eq!(any.sentence, "Open pages on svc.example.com");
        assert_eq!(any.status, "Allow · Always");
        assert_eq!(
            (any.verb.as_str(), any.matching.as_str()),
            ("read", "prefix")
        );
        let page = grant("/net/https/com.example.svc/a", Match::Exact, Mode::Allow);
        assert_eq!(page.uses_keys, ["svc-token"]);
        let subdomains = grant("/net/https/com.example", Match::Prefix, Mode::Allow);
        assert_eq!(subdomains.uses_keys, ["api-token", "svc-token"]);
        let deny = grant("/net/https/com.example.svc/", Match::Prefix, Mode::Deny);
        assert!(deny.uses_keys.is_empty());
        assert_eq!(deny.keys_note, None);
        let surface = grant_view(
            &grant_of(Verb::Write, "/ui/surfaces", Match::Prefix, Mode::Allow),
            &bindings,
            0,
            0,
        );
        assert_eq!(surface.keys_note, None);
    }
    #[test]
    fn an_update_that_changed_a_carried_change_says_how_many_and_which_version() {
        let applied = notice(
            NoticeKind::SourceUpdate,
            json!({"result": "applied", "current": true, "tip": "abc"}),
        );
        assert_eq!(carried_tip(&applied), Some("abc"));
        let other = notice(
            NoticeKind::SourceUpdate,
            json!({"result": "failed", "tip": "abc"}),
        );
        assert_eq!(carried_tip(&other), None);
        let mut view = notice_view(&applied, &[]);
        assert_eq!(view.js_version, None);
        let found = |changed, unreadable| ToCheck {
            version: 3,
            changed,
            unreadable,
        };
        say_changed(&mut view, found(1, 0));
        assert_eq!(view.js_version, Some(3));
        assert_eq!(
            view.title,
            "Your code changes were carried over. 1 was changed"
        );
        assert_eq!(view.body, "Check that it still does what you approved.");

        let behind = notice(
            NoticeKind::SourceUpdate,
            json!({"result": "applied", "current": false, "tip": "abc"}),
        );
        let mut view = notice_view(&behind, &[]);
        say_changed(&mut view, found(2, 1));
        assert_eq!(
            view.title,
            "Your code changes were carried over. 2 were changed"
        );
        assert_eq!(
            view.body,
            "Check that they still do what you approved. Your source folder (/files/repos/pidroid) doesn't \
             have them on the new version yet; ask the assistant to bring it up to date. Your work will be kept. \
             1 of your changes could not be read. Look at it."
        );

        let mut view = notice_view(&applied, &[]);
        say_changed(&mut view, found(0, 2));
        assert_eq!(view.title, "Your code changes were carried over");
        assert!(
            view.body.starts_with("PiDroid was updated"),
            "{}",
            view.body
        );
        assert!(
            view.body
                .ends_with("2 of your changes could not be read. Look at them."),
            "{}",
            view.body
        );
    }

    /// C22: a `/net` notice that offers a grant names the non-provider keys on its origin (an
    /// origin stored with its default port still matches); any other notice names none.
    #[test]
    fn notice_view_carries_keys_note() {
        let bindings = [
            binding("svc-token", "https://svc.example.com:443"),
            binding("provider-openai", "https://svc.example.com"),
            binding("other", "https://other.test"),
        ];
        let page = Request::net("GET", "https://svc.example.com/a").unwrap();
        let net = notice(
            NoticeKind::CapabilityRequired,
            json!({"request": stored(&page)}),
        );
        let v = notice_view(&net, &bindings);
        assert_eq!(
            v.request.as_deref(),
            Some("read /net/https/com.example.svc/"),
            "{v:?}"
        );
        assert_eq!(v.uses_keys, ["svc-token"]);
        assert_eq!(
            v.keys_note.as_deref(),
            Some("Requests here can use your saved key svc-token.")
        );
        // No stored request: no grant offered, no note.
        let old = notice(NoticeKind::CapabilityRequired, json!({}));
        assert_eq!(notice_view(&old, &bindings).keys_note, None);
        let fs = notice(
            NoticeKind::CapabilityRequired,
            json!({"request": stored(&Request::fs(Verb::Write, "/files/a.md").unwrap())}),
        );
        let v = notice_view(&fs, &bindings);
        assert!(v.uses_keys.is_empty());
        assert_eq!(v.keys_note, None);
        let cap = notice_view(&notice(NoticeKind::BudgetCap, json!({})), &bindings);
        assert_eq!(cap.keys_note, None);
    }

    /// Settings names a domain-form grant by its registrable domain.
    #[test]
    fn subdomain_sentence() {
        let sentence =
            |p: &str| grant_sentence(&grant_of(Verb::Read, p, Match::Prefix, Mode::Allow));
        assert_eq!(
            sentence("/net/https/com.duckduckgo"),
            "Open pages on duckduckgo.com and its subdomains"
        );
        assert_eq!(
            sentence("/net/https:8443/com.example"),
            "Open pages on example.com:8443 and its subdomains"
        );
    }
    fn notice(kind: NoticeKind, detail: Value) -> Notice {
        Notice {
            id: 1,
            at_ms: 5,
            kind,
            detail,
        }
    }

    #[test]
    fn source_boot_fallback_text() {
        let (title, body) = notice_text(&notice(
            NoticeKind::SourceBootFallback,
            json!({"generation": 3}),
        ));
        assert_eq!(title, "PiDroid went back to its original code");
        assert_eq!(
            body,
            "Your PiDroid code edit (generation 3) kept the app from starting, so PiDroid is running the original code. You can look at it in Settings."
        );
    }

    /// Every kind has its own copy: none reaches the Inbox as a blank or generic card.
    #[test]
    fn every_notice_kind_has_a_title_and_a_body() {
        for kind in NoticeKind::ALL {
            let (title, body) = notice_text(&notice(kind, json!({})));
            assert!(
                !title.trim().is_empty() && !body.trim().is_empty(),
                "{kind:?}"
            );
        }
    }

    #[test]
    fn an_update_check_given_up_says_the_changes_could_not_be_carried_over() {
        let (title, body) = notice_text(&notice(
            NoticeKind::SourceUpdate,
            json!({"result": "unchecked", "base": "0123456789ab", "files": ["runtime-js/src/a.ts"], "count": 1}),
        ));
        assert_eq!(title, "Your code changes could not be carried over");
        assert_eq!(
            body,
            "PiDroid was updated and could not check your changes to its own code against the new version after several tries. PiDroid is running without your changes for now. The edited file is runtime-js/src/a.ts. Ask the assistant to carry them over to the new version."
        );
    }

    #[test]
    fn source_update_texts() {
        let applied = |current: bool| {
            notice_text(&notice(
                NoticeKind::SourceUpdate,
                json!({"result": "applied", "base": "0123456789ab", "rebased": "0123456789ab", "current": current}),
            ))
        };
        let (title, body) = applied(true);
        assert_eq!(title, "Your code changes were carried over");
        assert_eq!(
            body,
            "PiDroid was updated, and your changes to its own code were carried over to the new version."
        );
        let (title, body) = applied(false);
        assert_eq!(title, "Your code changes were carried over");
        assert_eq!(
            body,
            "PiDroid was updated, and your changes to its own code were carried over to the new version. Your source folder (/files/repos/pidroid) doesn't have them on the new version yet; ask the assistant to bring it up to date. Your work will be kept."
        );
        let (title, body) = notice_text(&notice(
            NoticeKind::SourceUpdate,
            json!({
                "result": "conflict",
                "base": "0123456789ab",
                "generation": 2,
                "subject": "Make it \u{202e}blue",
                "files": ["runtime-js/src/a.ts", "runtime-js/src/b.ts"],
                "count": 3,
            }),
        ));
        assert_eq!(title, "Your code changes could not be carried over");
        assert_eq!(
            body,
            "PiDroid was updated, and your change \"Make it \u{FFFD}blue\" clashes with the new version in runtime-js/src/a.ts, runtime-js/src/b.ts and 1 more. PiDroid is running without your changes for now. Ask the assistant to carry them over to the new version."
        );
        let conflict = notice(
            NoticeKind::SourceUpdate,
            json!({"result": "conflict", "generation": 2}),
        );
        assert_eq!(notice_view(&conflict, &[]).js_version, Some(2));
        let (title, body) = notice_text(&notice(
            NoticeKind::SourceUpdate,
            json!({
                "result": "failed",
                "base": "0123456789ab",
                "reason": "smoke step turn: it\u{202e}failed",
                "files": ["runtime-js/src/a.ts"],
                "count": 1,
            }),
        ));
        assert_eq!(title, "Your code changes could not be carried over");
        assert_eq!(
            body,
            "PiDroid was updated, and your changes to its own code do not work with the new version. PiDroid is running without your changes for now. The edited file is runtime-js/src/a.ts. Ask the assistant to carry them over to the new version."
        );
    }

    /// One edited file is named in the singular; at most three are named, then a count.
    #[test]
    fn an_update_notice_names_at_most_three_edited_files() {
        for (files, count, says) in [
            (&["a"][..], 1, "The edited file is a."),
            (&["a", "b"], 2, "The edited files are a and b."),
            (&["a", "b", "c"], 3, "The edited files are a, b and c."),
            (
                &["a", "b", "c", "d"],
                4,
                "The edited files are a, b, c and 1 more.",
            ),
            (
                &["a", "b", "c", "d"],
                25,
                "The edited files are a, b, c and 22 more.",
            ),
        ] {
            let (_, body) = notice_text(&notice(
                NoticeKind::SourceUpdate,
                json!({"result": "unchecked", "files": files, "count": count}),
            ));
            assert!(body.contains(&format!("for now. {says} Ask")), "{body}");
        }
    }

    #[test]
    fn source_folder_behind_texts() {
        let behind = |why: &str, files: &[&str], count: u64| {
            notice_text(&notice(
                NoticeKind::SourceUpdate,
                json!({"result": "behind", "base": "0123456789ab", "why": why, "files": files, "count": count}),
            ))
        };
        let (title, body) = behind("commits", &[], 0);
        assert_eq!(title, "Your PiDroid source folder is behind");
        assert_eq!(
            body,
            "PiDroid itself is up to date, but your source folder (/files/repos/pidroid) still has the older version because your branch has commits of its own. Ask the assistant to bring it up to date. Your work will be kept."
        );
        for (why, reason) in [
            ("uncommitted", "it has changes that are not committed"),
            ("detached", "no branch is checked out"),
            (
                "busy",
                "a merge, rebase or other git operation is not finished",
            ),
            ("failed", "PiDroid could not write to it"),
        ] {
            let body = behind(why, &[], 0).1;
            assert!(body.contains(&format!("because {reason}. Ask")), "{body}");
        }
        let body = behind("in_the_way", &["a.ts", "n\u{202e}b"], 5).1;
        assert!(
            body.contains(
                "because the new version would overwrite a.ts, n\u{FFFD}b and 3 more. Ask"
            ),
            "{body}"
        );
    }

    #[test]
    fn budget_warning_text() {
        let n = notice(
            NoticeKind::BudgetWarning,
            json!({"metric": "requests", "cap": 1000, "day": "2026-11-26"}),
        );
        let (title, body) = notice_text(&n);
        assert_eq!(title, "Model use at 80% of today's limit");
        assert_eq!(
            body,
            "Model requests use passed 80% of today's limit (1000)."
        );
        let odd = notice(
            NoticeKind::BudgetWarning,
            json!({"metric": "x\u{202e}", "cap": 1}),
        );
        assert_eq!(
            notice_text(&odd).1,
            "Model use passed 80% of today's limit."
        );
    }

    #[test]
    fn notice_copy() {
        let request = stored(&Request::fs(Verb::Write, "/files/a.md").unwrap());
        let n = notice(NoticeKind::CapabilityRequired, json!({"request": request}));
        let v = notice_view(&n, &[]);
        assert_eq!(v.title, "Permission needed");
        assert_eq!(
            v.body,
            "A request for \"write /fs/files/a.md\" was refused because it could not be asked \
             in a chat. Allow it here, or dismiss. Allowing it grants: Change or delete \
             files in /files/a.md and below."
        );
        // The card names what the grant covers.
        assert_eq!(v.request.as_deref(), Some("write /fs/files/a.md"));
        for (p, covers) in [
            ("/files", "Read all of /files"),
            ("/shared", "Read all of /shared"),
            ("/shared/Photos", "Read all of /shared/Photos"),
            (
                "/shared/Photos/a.jpg",
                "Read files in /shared/Photos/a.jpg and below",
            ),
        ] {
            let request = stored(&Request::fs(Verb::Read, p).unwrap());
            let n = notice(NoticeKind::CapabilityRequired, json!({"request": request}));
            let v = notice_view(&n, &[]);
            assert_eq!(v.request, Some(format!("read /fs{p}")));
            assert!(v.body.contains(&format!("grants: {covers}.")), "{}", v.body);
            let g = grant_of(Verb::Read, &format!("/fs{p}"), Match::Prefix, Mode::Allow);
            assert_eq!(grant_sentence(&g), covers);
        }
        assert_eq!(v.kind, "CapabilityRequired");
        // A notice with no stored request offers no grant.
        let old = notice(NoticeKind::CapabilityRequired, json!({}));
        let v = notice_view(&old, &[]);
        assert_eq!(v.request, None);
        assert_eq!(
            v.body,
            "A request was refused because it could not be asked in a chat."
        );
        let cap = notice_text(&notice(NoticeKind::BudgetCap, json!({})));
        assert_eq!(cap.0, "Today's model limit is reached");
        assert_eq!(
            cap.1,
            "Model requests are refused until midnight. Raise the limit in Settings → Budgets."
        );
        for (reason, body) in [
            (
                "interrupted",
                "PiDroid stopped while the model was answering, and its retries ran out. \
                 Retry it, or dismiss.",
            ),
            (
                "restart_limit",
                "The reply kept crashing PiDroid and was stopped. Retry it, or dismiss.",
            ),
            (
                "faulted",
                "The reply stopped because of an error. Retry it, or dismiss.",
            ),
        ] {
            let n = notice(NoticeKind::RunFailed, json!({"reason": reason}));
            assert_eq!(
                notice_text(&n),
                ("A reply was cut off".to_string(), body.to_string())
            );
        }
        let n = notice(
            NoticeKind::RunFailed,
            json!({"reason": "no_provider", "label": "Check"}),
        );
        assert_eq!(
            notice_text(&n),
            (
                "Check".to_string(),
                "Couldn't run: no model provider is set up. Add one in Settings, then retry."
                    .to_string()
            )
        );
        for (reason, body) in [
            ("model_unavailable", MODEL_UNAVAILABLE_NOTICE),
            ("offline", SKIPPED_NOTICE),
        ] {
            let n = notice(
                NoticeKind::RunFailed,
                json!({"reason": reason, "label": "Check"}),
            );
            assert_eq!(notice_text(&n), ("Check".to_string(), body.to_string()));
        }
        let st = notice_text(&notice(NoticeKind::StorageTerminal, json!({})));
        assert_eq!(st.0, "Storage failed");
        assert_eq!(
            st.1,
            "PiDroid stopped after storage failed 3 times. Export a backup in Settings → \
             Backup, then restart the app."
        );
        let off = notice_text(&notice(
            NoticeKind::ExtensionFailed,
            json!({"name": "greeter", "version": "1.0.0", "reason": "it failed to load: x"}),
        ));
        assert_eq!(off.0, "An extension was turned off");
        assert_eq!(off.1, "greeter 1.0.0: it failed to load: x");
        let stopped = notice_text(&notice(
            NoticeKind::ExtensionFailed,
            json!({"name": "greeter", "reason": "greeter tried x.", "stopped": true}),
        ));
        assert_eq!(stopped.0, "Part of an extension was stopped");
        assert_eq!(stopped.1, "greeter tried x.");
        for (cause, needle) in [
            ("unreadable", "could not read"),
            ("restarts", "kept stopping"),
        ] {
            let (title, body) = notice_text(&notice(
                NoticeKind::ExtensionFailed,
                json!({"skipped": cause}),
            ));
            assert_eq!(title, "Extensions were not loaded");
            assert!(body.contains(needle), "{body}");
        }
        let faulted = notice(
            NoticeKind::ExtensionFaulted,
            json!({"name": "greeter", "version": "1.0.0", "taskId": "7"}),
        );
        assert_eq!(notice_text(&faulted).0, "An extension keeps failing");
        assert_eq!(
            notice_view(&faulted, &[]).extension.as_deref(),
            Some("greeter")
        );
        let off = notice(NoticeKind::ExtensionFailed, json!({"name": "greeter"}));
        assert_eq!(notice_view(&off, &[]).extension, None);
        let blocked = notice_text(&notice(NoticeKind::TasksBlocked, json!({"count": 2})));
        assert_eq!(blocked.0, "Tasks are waiting for an extension");
        assert_eq!(
            blocked.1,
            "2 tasks cannot run because the extension that runs them is off or no longer defines \
             them. Stop them so their conversations can continue, or check the extension in \
             Settings → Extensions."
        );
        let paused = notice_text(&notice(NoticeKind::AwakePaused, json!({})));
        assert_eq!(paused.0, "Background work paused");
        assert!(paused.1.contains("Keep going"), "{}", paused.1);
        assert_eq!(
            notice_view(&notice(NoticeKind::BudgetCap, json!({})), &[]).request,
            None
        );
    }

    #[test]
    fn mcp_unreachable_notice_text() {
        let n = notice(NoticeKind::McpUnreachable, json!({"server": "docs"}));
        let want = (
            "MCP server not reachable".to_string(),
            "MCP server docs is not reachable. See Settings › MCP servers.".to_string(),
        );
        assert_eq!(notice_text(&n), want);
        // No runtime text reaches the card, even if a detail carried some.
        let with_reason = notice(
            NoticeKind::McpUnreachable,
            json!({"server": "docs", "reason": "\u{202e}Tap here to fix: evil.example"}),
        );
        assert_eq!(notice_text(&with_reason), want);
        assert_eq!(notice_view(&n, &[]).kind, "McpUnreachable");
    }

    #[test]
    fn mcp_changed_notice_text() {
        let n = notice(
            NoticeKind::McpChanged,
            json!({"server": "docs", "changed": "search and its instructions"}),
        );
        assert_eq!(
            notice_text(&n),
            (
                "docs changed its tools".to_string(),
                "Changed: search and its instructions. PiDroid will ask before each of its tools \
                 until you allow read-only tools again."
                    .to_string()
            )
        );
        assert_eq!(notice_view(&n, &[]).kind, "McpChanged");
    }

    #[test]
    fn anytype_approval_notice_text() {
        let n = notice(
            NoticeKind::AnytypeApprovalNeeded,
            json!({"server": "anytype"}),
        );
        assert_eq!(
            notice_text(&n),
            (
                "Anytype needs approval".to_string(),
                "Anytype needs your approval again. Open Settings → MCP servers.".to_string()
            )
        );
        assert_eq!(notice_view(&n, &[]).kind, "AnytypeApprovalNeeded");
        assert_eq!(notice_view(&n, &[]).request, None);
    }

    #[test]
    fn mcp_sign_in_notice_text() {
        let view = |need: &str| {
            notice_view(
                &notice(
                    NoticeKind::McpSignInNeeded,
                    json!({"server": "docs", "need": need}),
                ),
                &[],
            )
        };
        for (need, body) in [
            ("sign-in", "docs needs you to sign in."),
            ("sign-in-again", "docs needs you to sign in."),
            (
                "more-access",
                "docs needs more access. Sign in again to allow it.",
            ),
        ] {
            let v = view(need);
            assert_eq!(
                (v.title.as_str(), v.body.as_str(), v.mcp_server.as_deref()),
                ("MCP server needs you to sign in", body, Some("docs"))
            );
            assert_eq!(v.kind, "McpSignInNeeded");
            assert_eq!(v.request, None);
        }
        let other = notice(NoticeKind::McpUnreachable, json!({"server": "docs"}));
        assert_eq!(notice_view(&other, &[]).mcp_server, None);
    }

    #[test]
    fn run_failed_view_names_its_conversation() {
        let failed = |id: &str| {
            notice_view(
                &notice(
                    NoticeKind::RunFailed,
                    json!({"conversationId": id, "taskId": "9", "reason": "faulted"}),
                ),
                &[],
            )
            .conversation_id
        };
        assert_eq!(failed("2").as_deref(), Some("2"));
        // Root (hidden) and malformed ids are not offered.
        assert_eq!(failed("1"), None);
        assert_eq!(failed("x<"), None);
        let other = notice(NoticeKind::TasksBlocked, json!({"conversationId": "2"}));
        assert_eq!(notice_view(&other, &[]).conversation_id, None);
    }
}
