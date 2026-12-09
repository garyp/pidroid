//! The `mcp-http` built-in's host functions (plan 2e Task 6): `mcp_config`, the servers it
//! connects to, and `mcp_status`, how each connection is going, for Settings and the Inbox.
//!
//! The `ext: "mcp-http"` caller check is advisory, not a boundary (as for the skill host
//! functions, `skills.rs`): `ext` is the name JS reports. Neither function grants anything:
//! `mcp_config` returns no token, only its placeholder, and `mcp_status` is display only.
//! Egress checks every request to a server ([`crate::egress`]).

use std::path::PathBuf;
use std::sync::Arc;

use serde::Deserialize;
use serde_json::{json, Map, Value};

use super::{
    anytype_url, binding, secret_name, shown_reason, McpAuth, McpAuthState, McpState, McpStore,
    Reported, ServerStatus,
};
use crate::anytype::{AnytypeLink, AnytypeState};
use crate::egress::EgressSecrets;
use crate::ext::KnownExtensions;
use crate::policy::{NoticeKind, PolicyStore};
use crate::runtime::{json_host_fn, HostFn, HostTable};

/// The built-in these functions answer.
const MCP_EXT: &str = "mcp-http";

/// What the host functions read and write.
#[derive(Clone)]
pub(crate) struct McpHost {
    pub state: Arc<McpState>,
    pub policy: Arc<PolicyStore>,
    /// The secrets egress applies: a server's token is set when it is bound as the server is.
    pub secrets: EgressSecrets,
    /// The data directory's config directory, which holds `mcp.json`.
    pub config_dir: PathBuf,
    pub known: KnownExtensions,
    /// The Anytype server's link: its entry is listed only while `Ready`.
    pub anytype: Arc<AnytypeLink>,
}

/// `mcp_config` and `mcp_status`.
pub(crate) fn host_fns(h: McpHost) -> HostTable {
    let mut t = HostTable::new();
    t.insert("mcp_config".into(), config_fn(h.clone()));
    t.insert("mcp_status".into(), status_fn(h));
    t
}

/// `ext` checked as the `mcp-http` built-in.
fn check_ext(known: &KnownExtensions, ext: Option<&str>, name: &str) -> Result<(), String> {
    if known.check(ext)? != MCP_EXT {
        return Err(format!(
            "CapabilityDenied: {name} is only for the mcp-http built-in"
        ));
    }
    Ok(())
}

#[derive(Deserialize)]
struct ConfigArgs {
    #[serde(default, deserialize_with = "crate::host_args::lenient")]
    ext: Option<String>,
}

/// Host function `mcp_config` `{ext}` →
/// `{servers: [{name, url, description, headers, askAlways, localNetwork, kind,
/// sessionScoped, auth?, install?}]}`: the servers that are on and whose token, when they take one, is stored
/// and bound as the server is (not `token-needed`). `headers` holds
/// `{<header>: "<prefix>pidroid-secret:mcp-<name>"}` for a server with a token: egress puts the
/// token in its place, at the server's endpoint only.
///
/// Phase 5: a server in `NeedsSignIn` ([`McpState::auth_state`]) is left out, and so is an
/// `oauth` server without a usable sign-in (none stored, or the expired shape with no access
/// token). An `oauth` entry has `"auth": "oauth"` and `authorization: Bearer
/// pidroid-secret:mcp-<name>`.
///
/// The Anytype server is listed only while its link is `Ready`, at
/// `http://127.0.0.1:<port>/mcp/<tier>` with its key's placeholder in `authorization`
/// (`DESIGN` "Connection state machine"); `kind` and `sessionScoped` are non-secret hints
/// (`anytype` / `true`; `http` / `false` for the others). Its `install` numbers the link's key
/// install ([`crate::anytype::AnytypeLink::ticket`]): each install is a new entry, so the runtime
/// starts a new session even when it reads the configuration only after a drop and a reinstall
/// of the same URL (Task 5 fix round 1; a session kept across them would never report again).
/// Never waits for a connect.
fn config_fn(h: McpHost) -> HostFn {
    json_host_fn(move |json: String| {
        let h = h.clone();
        async move {
            let v: Value = serde_json::from_str(&json)
                .map_err(|e| format!("BadHandle: bad mcp_config arguments: {e}"))?;
            let args: ConfigArgs = crate::host_args::parse(&v)
                .map_err(|e| format!("BadHandle: bad mcp_config arguments: {e}"))?;
            check_ext(&h.known, args.ext.as_deref(), "mcp_config")?;
            let dir = h.config_dir.clone();
            let store = tokio::task::spawn_blocking(move || McpStore::open(&dir))
                .await
                .map_err(|e| format!("McpError: reading mcp.json panicked: {e}"))?
                .map_err(|e| format!("McpError: {e}"))?;
            let bound = h.secrets.bindings();
            let mut servers = Vec::new();
            for s in store.servers().iter().filter(|s| s.on) {
                if let Some(McpAuth::Anytype { .. }) = &s.auth {
                    let ready =
                        matches!(h.anytype.state(&s.name), Some(AnytypeState::Ready { .. }));
                    let Some((addr, tier)) = h.anytype.installed().filter(|_| ready) else {
                        continue;
                    };
                    let Some((_, install)) = h.anytype.ticket().filter(|(a, _)| *a == addr) else {
                        continue;
                    };
                    let placeholder = crate::anytype::secret_binding(&s.name, addr).placeholder();
                    servers.push(json!({
                        "name": s.name,
                        "url": anytype_url(addr, tier),
                        "description": s.description,
                        "headers": {"authorization": format!("Bearer {placeholder}")},
                        "askAlways": !s.read_only_auto,
                        "localNetwork": false,
                        "kind": "anytype",
                        "sessionScoped": true,
                        "install": install,
                    }));
                    continue;
                }
                let Some(url) = &s.url else { continue };
                // Phase 5: a server that needs a sign-in waits for it, as one waiting for a
                // token does.
                if matches!(
                    h.state.auth_state(&s.name),
                    Some(McpAuthState::NeedsSignIn(_))
                ) {
                    continue;
                }
                let mut headers = Map::new();
                if let Some(McpAuth::Token { .. } | McpAuth::OAuth { .. }) = &s.auth {
                    let secret = secret_name(&s.name);
                    let stored = bound.iter().find(|b| b.name == secret);
                    match (stored, binding(s)) {
                        // An `oauth` server needs a usable sign-in: an access token (the
                        // expired shape has none, D16).
                        (Some(b), Some(want))
                            if *b == want
                                && (matches!(s.auth, Some(McpAuth::Token { .. }))
                                    || h.secrets.has_value(&secret)) =>
                        {
                            for slot in &want.auths {
                                headers.insert(
                                    slot.header.clone(),
                                    json!(format!("{}{}", slot.prefix, want.placeholder())),
                                );
                            }
                        }
                        // `token-needed` or `sign-in-needed`: not connected until it is stored.
                        _ => continue,
                    }
                }
                let mut entry = json!({
                    "name": s.name,
                    "url": url,
                    "description": s.description,
                    "headers": headers,
                    // Hints only (egress enforces both), and part of the entry so that toggling
                    // either reconnects the server and it reports its state again (final
                    // review I1); `askAlways` also stops a read-only tool's replay (I2). Every
                    // tool asks unless read-only auto-allow is on (Phase 4 W3 C1).
                    "askAlways": !s.read_only_auto,
                    "localNetwork": s.local_network,
                    "kind": "http",
                    "sessionScoped": false,
                });
                if let Some(McpAuth::OAuth { .. }) = &s.auth {
                    // The runtime gives this entry an `AuthProvider` (Task 11).
                    entry["auth"] = json!("oauth");
                }
                servers.push(entry);
            }
            Ok(json!({ "servers": servers }).to_string())
        }
    })
}

#[derive(Deserialize)]
struct StatusArgs {
    #[serde(default, deserialize_with = "crate::host_args::lenient")]
    ext: Option<String>,
    server: String,
    state: String,
    #[serde(default, deserialize_with = "crate::host_args::lenient")]
    error: Option<String>,
    #[serde(default, deserialize_with = "crate::host_args::lenient")]
    skipped: Option<u32>,
}

/// Host function `mcp_status` `{ext, server, state, error?, tools, skipped?}` → `{}`: server
/// `server`'s connection is `connecting`, `connected` or `failed` (with why). Display only:
/// Settings shows it ([`crate::app::App::mcp_servers`]), and Rust's own observation of the
/// server's `tools/list` answer, not `tools`, lists its tools. The first `failed` after the
/// runtime started, after the server connected or after its configuration changed files one
/// `McpUnreachable` notice, unless one is open for it; `connected` dismisses the open ones.
/// A server that is not configured and on is `BadHandle`.
fn status_fn(h: McpHost) -> HostFn {
    json_host_fn(move |json: String| {
        let h = h.clone();
        async move {
            let v: Value = serde_json::from_str(&json)
                .map_err(|e| format!("BadHandle: bad mcp_status arguments: {e}"))?;
            let args: StatusArgs = crate::host_args::parse(&v)
                .map_err(|e| format!("BadHandle: bad mcp_status arguments: {e}"))?;
            check_ext(&h.known, args.ext.as_deref(), "mcp_status")?;
            let state = match args.state.as_str() {
                "connecting" => "connecting",
                "connected" => "connected",
                "failed" => "failed",
                _ => return Err("BadHandle: bad mcp_status state".into()),
            };
            let error = (state == "failed").then(|| {
                let e = shown_reason(args.error.as_deref().unwrap_or("").trim());
                if e.is_empty() {
                    "unknown error".to_string()
                } else {
                    e
                }
            });
            let status = ServerStatus {
                state,
                error,
                skipped: args.skipped.unwrap_or(0),
            };
            let reported = h
                .state
                .report(&args.server, status)
                .ok_or_else(|| "BadHandle: no MCP server by that name is on".to_string())?;
            let server = args.server;
            let policy = h.policy.clone();
            tokio::task::spawn_blocking(move || notices(&policy, &server, reported))
                .await
                .map_err(|e| format!("SqlError: mcp_status panicked: {e}"))?
                .map_err(|e| format!("SqlError: {e}"))?;
            Ok("{}".to_string())
        }
    })
}

/// Files or dismisses server `server`'s `McpUnreachable` notice as `reported` asks.
fn notices(
    policy: &PolicyStore,
    server: &str,
    reported: Reported,
) -> Result<(), crate::policy::PolicyError> {
    let open: Vec<i64> = match reported {
        Reported::Nothing => return Ok(()),
        _ => policy
            .notices()?
            .into_iter()
            .filter(|n| n.kind == NoticeKind::McpUnreachable && n.detail["server"] == server)
            .map(|n| n.id)
            .collect(),
    };
    match reported {
        // Only the server's name, a configured one (`report` refused any other): the reason
        // is the runtime's text, which no Inbox card shows (it stays in Settings' `error`).
        Reported::Unreachable if open.is_empty() => {
            policy.add_notice(NoticeKind::McpUnreachable, json!({ "server": server }))?;
        }
        Reported::Connected => {
            for id in open {
                policy.dismiss_notice(id)?;
            }
        }
        _ => {}
    }
    Ok(())
}
