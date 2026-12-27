//! The `mcp-http` built-in's host functions (plan 2e Task 6): `mcp_config`, the servers it
//! connects to, and `mcp_status`, how each connection is going, for Settings and the Inbox;
//! and (Phase 5 Task 11) `mcp_unauthorized`, which a signed-in server's 401 asks.
//!
//! The `ext: "mcp-http"` caller check is advisory, not a boundary (as for the skill host
//! functions, `skills.rs`): `ext` is the name JS reports. No function grants anything:
//! `mcp_config` returns no token, only its placeholder, `mcp_status` is display only, and
//! `mcp_unauthorized` answers only from what egress itself recorded, so JS can neither force a
//! renewal nor mark a server signed out (design Review focus 4). Egress checks every request to
//! a server ([`crate::egress`]).

use std::path::PathBuf;
use std::sync::Arc;

use serde::Deserialize;
use serde_json::{json, Map, Value};

use super::{
    anytype_url, binding, secret_name, shown_reason, EndpointKind, McpAuth, McpAuthState, McpNeed,
    McpState, McpStore, Reported, ServerStatus,
};
use crate::anytype::{AnytypeLink, AnytypeState};
use crate::broker::Clock;
use crate::egress::EgressSecrets;
use crate::ext::KnownExtensions;
use crate::policy::{NoticeKind, PolicyStore};
use crate::runtime::{json_host_fn, HostFn, HostTable};
use crate::signin::refresh::{ForceOutcome, Refresher};

/// How long a recorded 401 answers `mcp_unauthorized` (the plan's Values table).
const CHALLENGE_WINDOW_MS: i64 = 60_000;

/// The text a server that needs the user to sign in gives the agent: the `mcp_unauthorized`
/// answer's `text`, which the runtime's tool error and connect failure carry.
pub(crate) fn sign_in_text(server: &str) -> String {
    format!(
        "MCP server {server} needs the user to sign in. Ask them to open Settings → MCP servers → \
         {server} and tap Sign in."
    )
}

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
    /// The sign-in refresher: `mcp_unauthorized`'s forced renewal.
    pub tokens: Arc<Refresher>,
    /// The broker's clock, which stamps egress's recorded challenges.
    pub clock: Arc<dyn Clock>,
}

/// `mcp_config`, `mcp_status` and `mcp_unauthorized`.
pub(crate) fn host_fns(h: McpHost) -> HostTable {
    let mut t = HostTable::new();
    t.insert("mcp_config".into(), config_fn(h.clone()));
    t.insert("mcp_status".into(), status_fn(h.clone()));
    t.insert("mcp_unauthorized".into(), unauthorized_fn(h));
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
/// The Anytype server is listed only while its link is `Ready` and has published the endpoint, at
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
                    // The link is `Ready` before it publishes the endpoint, which egress checks
                    // and reports are recorded against: an entry listed in between would be
                    // refused, and the runtime keeps the failed session, the entry being the same.
                    // Publishing ends with `mcpChanged`, which reads this again.
                    let published = h.state.anytype_endpoint().is_some_and(|e| {
                        e.server == s.name && e.kind == EndpointKind::Anytype { addr }
                    });
                    if !published {
                        continue;
                    }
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

/// `mcp_unauthorized`'s answer when server `server` needs the user to sign in.
fn needs_user(server: &str) -> String {
    json!({ "retry": false, "text": sign_in_text(server) }).to_string()
}

#[derive(Deserialize)]
struct UnauthorizedArgs {
    #[serde(default, deserialize_with = "crate::host_args::lenient")]
    ext: Option<String>,
    server: String,
}

/// Host function `mcp_unauthorized` `{ext, server}` → `{retry, text?}` (Phase 5 design "After a
/// 401", D7): the runtime's `AuthProvider` got a 401 (or a 403 `insufficient_scope`) from
/// `oauth` server `server`. Rust answers from the challenge egress recorded itself
/// ([`McpState::challenge`]), never from anything JS says:
/// - no challenge recorded under the server's current generation in the last 60 s by the
///   broker's clock, or a server that is not `oauth` (Anytype's included), or a 401 that
///   carried no token: `{retry: false}`, nothing changes;
/// - a 403 `insufficient_scope`: `NeedsSignIn(MoreAccess)`, never a renewal;
/// - a 401 whose token is no longer the stored one (another request renewed it): `{retry:
///   true}`, nothing sent;
/// - a 401 on the stored token: a forced renewal ([`Refresher::force_mcp`]). `Renewed`:
///   `{retry: true}`. No refresh token, a refusal for good, or a 401 on the token an earlier
///   forced renewal stored: `NeedsSignIn(SignInAgain)`, and the stored refresh token is kept
///   (a refusal for good has already stored the expired shape).
///
/// Each `{retry: false}` that needs the user has `text` ([`sign_in_text`]). A renewal that
/// failed for now (network, 5xx, backing off) is the refusal's error, as egress words it. A
/// sign-in or sign-out that lands while the renewal is decided wins: `{retry: true}`, and the
/// state is left as it set it.
fn unauthorized_fn(h: McpHost) -> HostFn {
    json_host_fn(move |json: String| {
        let h = h.clone();
        async move {
            let v: Value = serde_json::from_str(&json)
                .map_err(|e| format!("BadHandle: bad mcp_unauthorized arguments: {e}"))?;
            let args: UnauthorizedArgs = crate::host_args::parse(&v)
                .map_err(|e| format!("BadHandle: bad mcp_unauthorized arguments: {e}"))?;
            check_ext(&h.known, args.ext.as_deref(), "mcp_unauthorized")?;
            let server = args.server;
            let no = || Ok(json!({ "retry": false }).to_string());
            // The Anytype amendment: only an `oauth` server has a sign-in to renew.
            if !h.state.is_oauth(&server) {
                return no();
            }
            let now = i64::try_from(h.clock.now_ms()).unwrap_or(i64::MAX);
            let generation = h.state.generation(&server);
            let Some(rec) = h.state.challenge(&server).filter(|r| {
                r.generation == generation && now.saturating_sub(r.at_ms) <= CHALLENGE_WINDOW_MS
            }) else {
                return no();
            };
            let need = if rec.status == 403 {
                McpNeed::MoreAccess
            } else {
                let Some(hash) = rec.token_hash else {
                    return no();
                };
                match h.tokens.force_mcp(&server, hash).await {
                    Ok(ForceOutcome::Renewed | ForceOutcome::AlreadyNewer) => {
                        return Ok(json!({ "retry": true }).to_string());
                    }
                    // The refresher stored the expired shape and set the state (Task 10).
                    Ok(ForceOutcome::Refused) => return Ok(needs_user(&server)),
                    Ok(ForceOutcome::NoRefresh | ForceOutcome::Repeated) => McpNeed::SignInAgain,
                    Err(e) => return Err(e.to_string()),
                }
            };
            let state = Some(McpAuthState::NeedsSignIn(need));
            if !h.state.set_auth_state_at(&server, generation, state) {
                // A sign-in or sign-out landed meanwhile: what is stored now stands.
                return Ok(json!({ "retry": true }).to_string());
            }
            Ok(needs_user(&server))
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
