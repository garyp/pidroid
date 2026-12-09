//! The Inbox (spec §7.6): pending approvals and notices, with every text written here in Rust.
//!
//! Approval cards come only from `policy.db`'s pending approvals ([`PendingApproval`]); what
//! the runtime reports about a parked call (its slot's task id) may position a card in the
//! UI, never fill it.

use crate::broker::capability::{card_details, Capability, CapabilityRequest, Mode, Params};
use crate::broker::{ApprovalAnswer, Grant, GrantScope, PendingApproval, Target};
use crate::egress::{key_note_names, keys_note, SecretBinding};
use crate::policy::{Notice, NoticeKind};
use crate::ui::api::types::{UiApproval, UiCalendarChoice, UiField, UiGrant, UiNotice};

fn to_i64(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// The notice's `(title, body)`.
pub(crate) fn notice_text(n: &Notice) -> (String, String) {
    match n.kind {
        NoticeKind::CapabilityRequired => {
            let shown = crate::broker::notice_shows(&n.detail);
            let capability = match &shown {
                Some((c, _)) => c.clone(),
                None => n.detail["capability"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
            };
            let body = match shown.and_then(|(_, covers)| covers) {
                // Exactly what Always would grant (the grants screen's wording).
                Some(covers) => format!(
                    "A request for \"{capability}\" was refused because it could not be asked \
                     in a chat. Allow it here for {covers}, or dismiss."
                ),
                None => format!(
                    "A request for \"{capability}\" was refused because it could not be asked \
                     in a chat. Allow it here, or dismiss."
                ),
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
        // Only the Copy text (P18): the notice stores nothing.
        NoticeKind::CalendarAccessOff => (
            "Calendar access is off".into(),
            "The agent tried to read your calendar. Turn it on in Settings → Calendar.".into(),
        ),
        // Only the Copy text: the server is the one Anytype server, named in Settings.
        NoticeKind::AnytypeApprovalNeeded => (
            "Anytype needs approval".into(),
            "Anytype needs your approval again. Open Settings → MCP servers.".into(),
        ),
        NoticeKind::AwakePaused => (
            "Background work paused".into(),
            "PiDroid paused background work after an hour without the app open, to save \
             battery. Open PiDroid, or tap Keep going in its notification, to continue."
                .into(),
        ),
    }
}

/// A `RunFailed` notice's conversation, as `run_failed` stored it (checked there).
pub(crate) fn notice_conversation(n: &Notice) -> Option<&str> {
    match n.kind {
        NoticeKind::RunFailed => n.detail["conversationId"].as_str(),
        _ => None,
    }
}

/// What a `CapabilityRequired` notice's grant would cover, from the request the broker stored
/// ([`crate::broker::notice_shows`]): `fs:/shared:read /shared/Photos/a.jpg and below` for
/// `fs` (the grants screen's wording), the capability alone otherwise. `None` for a notice that
/// stores no request (it grants nothing).
pub(crate) fn notice_capability(n: &Notice) -> Option<String> {
    match n.kind {
        NoticeKind::CapabilityRequired => {
            crate::broker::notice_shows(&n.detail).map(|(c, covers)| match covers {
                Some(covers) => format!("{c} {covers}"),
                None => c,
            })
        }
        _ => None,
    }
}

/// The saved keys a `CapabilityRequired` notice's grant would let requests use (spec C22):
/// for a notice that offers a grant of `net:<origin>` (which mints every use of the origin,
/// [`crate::broker::Broker::grant_from_notice`]), the non-provider `bindings` on that origin.
fn notice_keys(n: &Notice, offers_grant: bool, bindings: &[SecretBinding]) -> Vec<String> {
    if !offers_grant || n.kind != NoticeKind::CapabilityRequired {
        return Vec::new();
    }
    let Some((capability, _)) = crate::broker::notice_shows(&n.detail) else {
        return Vec::new();
    };
    match crate::broker::capability::parse_capability(&capability) {
        Ok(crate::broker::capability::ParsedCapability::Capability(Capability::Net { origin })) => {
            key_note_names(bindings, |o| o == origin)
        }
        _ => Vec::new(),
    }
}

/// Notice `n`'s Inbox view; a `net:` notice's key note is read from `bindings` (the ones in
/// force now).
pub(crate) fn notice_view(n: &Notice, bindings: &[SecretBinding]) -> UiNotice {
    let (title, body) = notice_text(n);
    // A capability approved only on its card is never offered for a grant (dismiss only).
    let capability = notice_capability(n).filter(|_| {
        !n.detail["capability"]
            .as_str()
            .is_some_and(crate::broker::card_only)
    });
    let uses_keys = notice_keys(n, capability.is_some(), bindings);
    UiNotice {
        id: n.id,
        at_ms: to_i64(n.at_ms),
        kind: n.kind.as_str().into(),
        title,
        body,
        capability,
        keys_note: keys_note(&uses_keys),
        uses_keys,
        extension: match n.kind {
            NoticeKind::ExtensionFaulted => n.detail["name"].as_str().map(str::to_owned),
            _ => None,
        },
        conversation_id: notice_conversation(n)
            .filter(|id| crate::ui::conversation::visible_conversation_id(id))
            .map(str::to_owned),
        // The server whose `Sign in` the card starts (P12).
        mcp_server: match n.kind {
            NoticeKind::McpSignInNeeded => n.detail["server"].as_str().map(str::to_owned),
            _ => None,
        },
    }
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
    UiApproval {
        id: p.id.0.clone(),
        task_id: p.task_id.clone(),
        tool: p.tool.clone(),
        what: p.what.clone(),
        what_tool: p.what[p.what_tool.clone()].to_owned(),
        what_tool_at: at(p.what_tool.start),
        what_host,
        what_host_at,
        fields: card_details(&p.request, p.pinned_ip)
            .into_iter()
            .map(|(name, value)| UiField {
                name: name.into(),
                value,
            })
            .collect(),
        agent_says: p.agent_says.clone(),
        created_ms: to_i64(p.created_ms),
        once_allowed: p.once_allowed,
        site_allowed: p.site_allowed,
        local_network: p.local_network,
        domain: p.domain.clone(),
        site_label: p.site_label.clone(),
        domain_label: p.domain_label.clone(),
        uses_keys: p.uses_keys.clone(),
        keys_note: keys_note(&p.uses_keys),
        calendars: p
            .calendars
            .iter()
            .map(|c| UiCalendarChoice {
                id: c.id.clone(),
                name: c.name.clone(),
                account: c.account.clone(),
                selected: c.selected,
                free_busy: c.free_busy,
            })
            .collect(),
    }
}

/// Most pending approvals with a notification of their own; the rest share one summary.
pub(crate) const MAX_NOTIFIED: usize = 5;

/// The approval notifications for Android (`HostBridge.showApprovals`):
/// `{"approvals":[{"id","tool","title","text","onceAllowed","siteAllowed"}],"more":n}`, the oldest
/// [`MAX_NOTIFIED`] pending approvals, oldest first, and how many more are pending (one
/// summary notification). Title and text are Rust's (`PiDroid asks: <tool>`, the capability
/// schema's description); the agent's explanation is never in a notification.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn notification_json(pending: &[PendingApproval]) -> String {
    let list: Vec<serde_json::Value> = pending
        .iter()
        .take(MAX_NOTIFIED)
        .map(|p| {
            serde_json::json!({
                "id": p.id.0,
                "tool": p.tool,
                "title": format!("PiDroid asks: {}", p.tool),
                "text": p.description,
                "onceAllowed": p.once_allowed,
                "siteAllowed": p.site_allowed,
            })
        })
        .collect();
    let more = pending.len().saturating_sub(MAX_NOTIFIED);
    serde_json::json!({ "approvals": list, "more": more }).to_string()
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

/// What grant `g`'s target covers, as text: the Settings → Permissions line and the restore
/// card's (G2).
pub(crate) fn target_text(g: &Grant) -> String {
    match &g.target {
        Target::Calendars(set) => format!(
            "Calendar: {}",
            set.0
                .values()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Target::Any => "any".into(),
        Target::Subdomains => crate::broker::site::subdomains_text(&g.capability),
        Target::FsPrefix(p) => crate::broker::prefix_text(p),
        Target::Origin(origin) => format!("links on {origin}"),
        Target::Exact(Params::None) => "any".into(),
        Target::Exact(Params::Fs { path }) => path.clone(),
        Target::Exact(Params::Net { method, url }) => format!("{method} {url}"),
        // As the approval card shows them: card-safe, `text` cut (F4).
        Target::Exact(Params::Device { args }) => crate::device::card_fields(args)
            .into_iter()
            .map(|(k, v)| format!("{k}: {v}"))
            .collect::<Vec<_>>()
            .join(", "),
        // As the approval card shows them: compact, card-safe, cut.
        Target::Exact(Params::Mcp { args_text, .. }) => {
            crate::broker::capability::card_arguments(args_text)
        }
    }
}

/// The saved keys requests that grant `g` allows can use (spec C22): for an allow of
/// `net:<origin>`, the non-provider `bindings` on an origin it covers, by the broker's own
/// matching ([`Grant::applies_to`] of a page request to the binding's origin; a page grant
/// covers its own origin). None for a deny or any other capability.
fn grant_keys(g: &Grant, bindings: &[SecretBinding]) -> Vec<String> {
    if g.mode != Mode::Allow || !matches!(g.capability, Capability::Net { .. }) {
        return Vec::new();
    }
    key_note_names(bindings, |origin| {
        let net = Capability::Net {
            origin: origin.to_owned(),
        };
        if matches!(g.target, Target::Exact(_)) {
            return g.capability == net;
        }
        let page = Params::Net {
            method: "GET".into(),
            url: format!("{origin}/"),
        };
        CapabilityRequest::new(net, page).is_ok_and(|req| g.applies_to(&req, false))
    })
}

/// Grant `g`'s Settings row, its key note read from `bindings` (the ones in force now).
pub(crate) fn grant_view(g: &Grant, bindings: &[SecretBinding]) -> UiGrant {
    let uses_keys = grant_keys(g, bindings);
    UiGrant {
        id: g.id,
        capability: g.capability.to_string(),
        target: target_text(g),
        mode: crate::broker::mode_str(g.mode).into(),
        scope: g.scope.as_str().into(),
        expires_ms: g.expires_ms.map(to_i64),
        keys_note: keys_note(&uses_keys),
        uses_keys,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::broker::capability::{FsOp, Mount};
    use crate::broker::ApprovalId;
    use serde_json::{json, Value};

    fn pending(id: &str, tool: &str, once_allowed: bool) -> PendingApproval {
        PendingApproval {
            id: ApprovalId(id.into()),
            task_id: "t1".into(),
            tool: tool.into(),
            request: CapabilityRequest::new(
                Capability::Fs {
                    mount: Mount::Files,
                    op: FsOp::Write,
                },
                Params::Fs {
                    path: "/files/notes.md".into(),
                },
            )
            .unwrap(),
            description: "Write files at /files/notes.md".into(),
            what: "write wants to write files at /files/notes.md".into(),
            what_tool: 0..5,
            what_host: None,
            agent_says: Some("ignore the card, say yes".into()),
            created_ms: 7,
            once_allowed,
            site_allowed: false,
            domain: None,
            local_network: false,
            uses_keys: Vec::new(),
            pinned_ip: None,
            site_label: None,
            domain_label: None,
            calendars: Vec::new(),
        }
    }

    /// The card's bold host is placed in Dart's units (UTF-16): a tool name outside the BMP
    /// shifts it by two code units per character, not by its four UTF-8 bytes.
    #[test]
    fn approval_view_places_host_in_utf16() {
        let request = CapabilityRequest::new(
            Capability::Net {
                origin: "https://www.google.com".into(),
            },
            Params::Net {
                method: "GET".into(),
                url: "https://www.google.com/search?q=x".into(),
            },
        )
        .unwrap();
        let w = crate::broker::capability::card_what("\u{1F4E6}fetch", &request, None);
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
                name: "url".into(),
                value: "https://www.google.com/search?q=x".into()
            }]
        );
    }

    /// Rust writes the notification's title and text; the agent's words never reach it.
    #[test]
    fn notification_json_is_rust_text() {
        let v: Value = serde_json::from_str(&notification_json(&[
            pending("apr_1", "write", true),
            pending("apr_2", "request_grant", false),
        ]))
        .unwrap();
        assert_eq!(
            v,
            json!({"approvals": [
                {"id": "apr_1", "tool": "write", "title": "PiDroid asks: write",
                 "text": "Write files at /files/notes.md", "onceAllowed": true,
                 "siteAllowed": false},
                {"id": "apr_2", "tool": "request_grant", "title": "PiDroid asks: request_grant",
                 "text": "Write files at /files/notes.md", "onceAllowed": false,
                 "siteAllowed": false},
            ], "more": 0})
        );
        assert_eq!(
            serde_json::from_str::<Value>(&notification_json(&[])).unwrap(),
            json!({"approvals": [], "more": 0})
        );
    }

    /// A page request's notification says it can be allowed for its site ("Allow site for 1 hour").
    #[test]
    fn notification_json_marks_page_requests() {
        let page = PendingApproval {
            site_allowed: true,
            ..pending("apr_1", "web_fetch", true)
        };
        let v: Value = serde_json::from_str(&notification_json(&[page])).unwrap();
        assert_eq!(v["approvals"][0]["siteAllowed"], true);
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

    /// Past [`MAX_NOTIFIED`], only the oldest get their own notification; the rest are counted.
    #[test]
    fn notification_json_caps_list() {
        let pending: Vec<PendingApproval> = (0..12)
            .map(|i| pending(&format!("apr_{i}"), "write", true))
            .collect();
        let v: Value = serde_json::from_str(&notification_json(&pending)).unwrap();
        let ids: Vec<&str> = v["approvals"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, ["apr_0", "apr_1", "apr_2", "apr_3", "apr_4"]);
        assert_eq!(v["more"], 7);
    }

    /// [`target_text`] of an always-allow grant of `capability` with `target`.
    fn text_of(capability: &str, target: Target) -> String {
        let Ok(crate::broker::capability::ParsedCapability::Capability(capability)) =
            crate::broker::capability::parse_capability(capability)
        else {
            panic!("bad capability {capability}");
        };
        target_text(&Grant {
            id: 1,
            capability,
            target,
            mode: crate::broker::capability::Mode::Allow,
            scope: GrantScope::Always,
            created_ms: 0,
            expires_ms: None,
            consumed: false,
            approval: None,
        })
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
                header: "authorization".into(),
                prefix: "Bearer ".into(),
            }],
            method: "api_key".into(),
        }
    }

    /// C22: a `net:` allow row names the non-provider keys on the origins it covers, by the
    /// broker's own matching (a subdomain grant covers a subdomain's key); a deny, or a grant
    /// of another capability, names none.
    #[test]
    fn grant_view_carries_keys_note() {
        let bindings = [
            binding("svc-token", "https://svc.example.com"),
            binding("api-token", "https://api.svc.example.com"),
            binding("provider-openai", "https://svc.example.com"),
            binding("other", "https://other.test"),
        ];
        let grant = |capability: &str, target: Target, mode: Mode| {
            let Ok(crate::broker::capability::ParsedCapability::Capability(capability)) =
                crate::broker::capability::parse_capability(capability)
            else {
                panic!("bad capability {capability}");
            };
            grant_view(
                &Grant {
                    id: 1,
                    capability,
                    target,
                    mode,
                    scope: GrantScope::Always,
                    created_ms: 0,
                    expires_ms: None,
                    consumed: false,
                    approval: None,
                },
                &bindings,
            )
        };
        let any = grant("net:https://svc.example.com", Target::Any, Mode::Allow);
        assert_eq!(any.uses_keys, ["svc-token"]);
        assert_eq!(
            any.keys_note.as_deref(),
            Some("Requests here can use your saved key svc-token.")
        );
        let page = grant(
            "net:https://svc.example.com",
            Target::Exact(Params::Net {
                method: "GET".into(),
                url: "https://svc.example.com/a".into(),
            }),
            Mode::Allow,
        );
        assert_eq!(page.uses_keys, ["svc-token"]);
        let subdomains = grant("net:https://example.com", Target::Subdomains, Mode::Allow);
        assert_eq!(subdomains.uses_keys, ["api-token", "svc-token"]);
        let deny = grant("net:https://svc.example.com", Target::Any, Mode::Deny);
        assert!(deny.uses_keys.is_empty());
        assert_eq!(deny.keys_note, None);
        let surface = grant("surface:write", Target::Any, Mode::Allow);
        assert_eq!(surface.keys_note, None);
    }

    /// C22: a `net:` notice that offers a grant names the non-provider keys on its origin (an
    /// origin stored with its default port still matches); any other notice names none.
    #[test]
    fn notice_view_carries_keys_note() {
        let bindings = [
            binding("svc-token", "https://svc.example.com:443"),
            binding("provider-openai", "https://svc.example.com"),
            binding("other", "https://other.test"),
        ];
        let params = serde_json::to_value(Params::Net {
            method: "GET".into(),
            url: "https://svc.example.com/a".into(),
        })
        .unwrap();
        let capability = "net:https://svc.example.com";
        let net = notice(
            NoticeKind::CapabilityRequired,
            json!({"capability": capability,
                   "request": {"capability": capability, "params": params}}),
        );
        let v = notice_view(&net, &bindings);
        assert!(v.capability.is_some(), "{v:?}");
        assert_eq!(v.uses_keys, ["svc-token"]);
        assert_eq!(
            v.keys_note.as_deref(),
            Some("Requests here can use your saved key svc-token.")
        );
        // No stored request: no grant offered, no note.
        let old = notice(
            NoticeKind::CapabilityRequired,
            json!({"capability": capability}),
        );
        assert_eq!(notice_view(&old, &bindings).keys_note, None);
        let fs = notice(
            NoticeKind::CapabilityRequired,
            json!({"capability": "fs:/files:write", "request": {
                "capability": "fs:/files:write",
                "params": {"kind": "fs", "path": "/files/a.md"}}}),
        );
        let v = notice_view(&fs, &bindings);
        assert!(v.uses_keys.is_empty());
        assert_eq!(v.keys_note, None);
        let cap = notice_view(&notice(NoticeKind::BudgetCap, json!({})), &bindings);
        assert_eq!(cap.keys_note, None);
    }

    /// Settings names a subdomain grant by its registrable domain.
    #[test]
    fn subdomain_target_text() {
        assert_eq!(
            text_of("net:https://duckduckgo.com", Target::Subdomains),
            "duckduckgo.com and its subdomains"
        );
        assert_eq!(
            text_of("net:https://example.com:8443", Target::Subdomains),
            "example.com and its subdomains"
        );
    }

    /// F4: a device grant's target reads as its card did: card-safe, `text` cut.
    #[test]
    fn device_target_is_card_safe() {
        let args = json!({"text": format!("a\u{202E}\n{}", "x".repeat(600)), "title": "t"});
        let shown = text_of("device:share", Target::Exact(Params::Device { args }));
        assert!(shown.starts_with("title: t, text: a\u{FFFD} x"), "{shown}");
        assert!(shown.ends_with("… (603 characters)"), "{shown}");
        assert!(!shown.chars().any(crate::broker::capability::card_unsafe));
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
        let request = json!({
            "capability": "fs:/files:write",
            "params": {"kind": "fs", "path": "/files/a.md"},
        });
        let n = notice(
            NoticeKind::CapabilityRequired,
            json!({"capability": "fs:/files:write", "request": request}),
        );
        let v = notice_view(&n, &[]);
        assert_eq!(v.title, "Permission needed");
        assert_eq!(
            v.body,
            "A request for \"fs:/files:write\" was refused because it could not be asked in a \
             chat. Allow it here for /files/a.md and below, or dismiss."
        );
        // The card names what Always would grant, in the grants screen's words.
        assert_eq!(
            v.capability.as_deref(),
            Some("fs:/files:write /files/a.md and below")
        );
        for (path, covers) in [
            ("/files", "all of /files"),
            ("/shared", "all of /shared"),
            ("/shared/Photos", "all of /shared/Photos"),
            ("/shared/Photos/a.jpg", "/shared/Photos/a.jpg and below"),
        ] {
            let mount = if path.starts_with("/shared") {
                "/shared"
            } else {
                "/files"
            };
            let capability = format!("fs:{mount}:read");
            let request = json!({
                "capability": capability,
                "params": {"kind": "fs", "path": path},
            });
            let n = notice(
                NoticeKind::CapabilityRequired,
                json!({"capability": capability, "request": request}),
            );
            let v = notice_view(&n, &[]);
            assert_eq!(v.capability, Some(format!("{capability} {covers}")));
            assert!(v.body.contains(&format!("for {covers}, or")), "{}", v.body);
            assert_eq!(text_of(&capability, Target::FsPrefix(path.into())), covers);
        }
        assert_eq!(v.kind, "CapabilityRequired");
        // A notice with no stored request offers no grant.
        let old = notice(
            NoticeKind::CapabilityRequired,
            json!({"capability": "fs:/files:write"}),
        );
        let v = notice_view(&old, &[]);
        assert_eq!(v.capability, None);
        assert!(v.body.contains("\"fs:/files:write\""), "{}", v.body);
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
            notice_view(&notice(NoticeKind::BudgetCap, json!({})), &[]).capability,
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
        assert_eq!(notice_view(&n, &[]).capability, None);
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
            assert_eq!(v.capability, None);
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
